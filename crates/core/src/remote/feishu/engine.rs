//! Feishu sync itself (docs/design/feishu-sync.md §6): one document against its Feishu
//! counterpart ([`sync_doc`], §6.1) and a folder against a node tree ([`sync_tree`], §6.2).
//! The local file is the original; Feishu is another copy.
//!
//! One document: this device keeps a base, Feishu as the last sync left it (its revision and
//! XML with block ids). A sync merges base, the local file and Feishu now with [`merge3`],
//! writes the result here, then works out the fewest ops that make Feishu's blocks the merged
//! ones ([`diff`]): text-only changes as [`Op::EditText`] so Feishu keeps the block's id and
//! comments, neighbouring new blocks as one insert, a block moved as a move. Feishu does not
//! refuse edits made against an older revision (§8.2 #4), so the client's `apply` checks first
//! and refuses; refused, the round starts over, three times at most. Blocks both sides changed
//! stay ours here (the same bar as cloud sync's, from 飞书) and theirs on Feishu until the person
//! picks ([`super::state::Held`]). The ops go into a journal with a client token before they
//! are sent, so a crash or a lost answer replays them harmlessly.
//!
//! A tree: nodes and pages are paired by the link in the page's metadata (shared with the
//! other devices), each side's changes found against the node map of the last sync. New,
//! renamed, moved and removed pages go across; nothing is deleted for good on either side
//! (removed here: into the 「从 Quiet 删除」 node; removed on Feishu: into Quiet's trash), and
//! where one side removed what the other changed, the change wins. Only the device a page
//! first appeared on makes its node (§4.6).
//!
//! Images and attachments (§6.4, with [`Assets`]): Feishu's media tokens come down once into
//! the library's asset folder, named by content, and documents here name the files; a file
//! new here goes up into an empty block the write made for it ([`UPLOAD`]). The base keeps
//! token ⇄ file, so nothing goes twice.
//!
//! The lens is L2's ([`lens`], §5.2): Feishu's XML is read with [`lens::from_feishu`], what
//! goes is [`lens::down`] of the merged document in compact XML, and before merging, Feishu's
//! version and the base are [`lens::lift`]ed against the local file, so a block Feishu left as
//! pushed is the richer local one again and only real changes there count.

use super::{board, lens};
use crate::whiteboard::Board;
use std::sync::Arc;
use super::state::{Base, BoardLink, DocState, Held, Keep, NodeBase, PageLink, Pending, SavedOp, StateDir, TreeState};
use super::{Anchor, BlockId, Error, FeishuDoc, FeishuMedia, FeishuTree, Node, NodeKind, Op, Parent, Result, Revision};
use crate::docxml::{is_block_tag, parse, serialize};
use crate::merge::{self, Conflict, Merge, merge3};
use crate::merge_file::{self, Kind};
use crate::model::{Align, Block, BlockKind, ColorName, Cover, Document, RichText};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[path = "engine_links.rs"]
mod links;
pub use links::{LinkPage, PageMap, folder_losses, web_of};

#[cfg(not(target_family = "wasm"))]
#[path = "engine_tables.rs"]
mod tables;
#[cfg(target_family = "wasm")]
#[path = "engine_tables_wasm.rs"]
mod tables;
pub use tables::TableSync;
#[cfg(not(target_family = "wasm"))]
pub use tables::create_base_node;

/// What a round did with 数据表 (L7).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableTally {
    /// Apps gone round with their files.
    pub synced: usize,
    /// Cells both sides changed (each side keeps its own until resolved).
    pub conflicts: usize,
    /// What didn't cross, as "what: why".
    pub losses: BTreeSet<String>,
}

/// What a conflict record names as the other side.
pub const FEISHU: &str = "飞书";
/// The node removed pages go into on Feishu (decision §11.3).
pub const TRASH_TITLE: &str = "从 Quiet 删除";
/// Rounds of fetch, merge, apply before leaving it to the next sync when Feishu keeps changing.
pub const TRIES: usize = 3;

// ------------------------------------------------------------ block ids

/// Feishu's ids of a document's blocks, shaped as its block tree is; an empty id: a block
/// Feishu doesn't have (the empty paragraph a document with no blocks reads as).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ids { pub id: BlockId, pub children: Vec<Ids> }

/// A Feishu document read with its block ids.
#[derive(Clone, Debug, PartialEq)]
pub struct Tagged { pub doc_id: BlockId, pub doc: Document, pub ids: Vec<Ids> }

/// What a start tag is, by where it stands, as `docxml::parse` reads it.
#[derive(Clone, Copy, PartialEq)]
enum Fr {
    Top,
    /// `ul` / `ol`: its `li` are blocks.
    Wrap,
    /// A text block: its block-tag children are blocks, the rest inline. `li`: an empty item's
    /// first `<p>` is its text (`parse_li`); `inline`: text came before; `blocks`: a block did.
    Text { li: bool, inline: bool, blocks: bool },
    /// A quote, callout or column: block children.
    Box,
    Grid,
    /// Inside: nothing is a block (inline content, a table, code, a raw element …).
    Skip,
}

enum Class { Title, Block(Fr), Plain(Fr) }

fn frame_of(name: &str) -> Fr {
    match name {
        "p" | "checkbox" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "h7" | "h8" | "h9" => Fr::Text { li: false, inline: false, blocks: false },
        "li" => Fr::Text { li: true, inline: false, blocks: false },
        "blockquote" | "callout" | "column" => Fr::Box,
        "grid" => Fr::Grid,
        _ => Fr::Skip,
    }
}

fn classify(top: &mut Fr, name: &str) -> Class {
    match top {
        Fr::Top => match name { "title" => Class::Title, "properties" => Class::Plain(Fr::Skip), "ul" | "ol" => Class::Plain(Fr::Wrap), _ => Class::Block(frame_of(name)) },
        Fr::Wrap => Class::Block(frame_of(name)),
        Fr::Text { li, inline, blocks } => {
            if !is_block_tag(name) { *inline = true; return Class::Plain(Fr::Skip) }
            let first = !*blocks;
            *blocks = true;
            if *li && first && name == "p" && !*inline { Class::Plain(Fr::Skip) }
            else if matches!(name, "ul" | "ol") { Class::Plain(Fr::Wrap) }
            else { Class::Block(frame_of(name)) }
        }
        Fr::Box => if !is_block_tag(name) { Class::Plain(Fr::Skip) } else if matches!(name, "ul" | "ol") { Class::Plain(Fr::Wrap) } else { Class::Block(frame_of(name)) },
        Fr::Grid => if name == "column" { Class::Block(Fr::Box) } else { Class::Plain(Fr::Skip) },
        Fr::Skip => Class::Plain(Fr::Skip),
    }
}

fn bad(m: impl std::fmt::Display) -> Error { Error::Other(format!("飞书文档读不懂: {m}")) }

fn find(xml: &str, from: usize, what: &str) -> Result<usize> { xml[from..].find(what).map(|i| from + i).ok_or_else(|| bad(format!("没有 {what}"))) }

/// The `>` that ends the tag starting at `s`, past quoted attribute values.
fn tag_end(xml: &str, s: usize) -> Result<usize> {
    let mut quote = None;
    for (i, c) in xml[s..].char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return Ok(s + i),
            _ => {}
        }
    }
    Err(bad("标签没有结束"))
}

/// Walks the start tags of `xml`'s blocks (and its title) in the order `parse` makes the
/// blocks; `tag` gets each one's attribute text and whether it is the title, and gives back
/// the attribute text to write and the block's id. The XML with every tag so rewritten, the
/// title's id and the blocks' ids.
fn walk(xml: &str, tag: &mut dyn FnMut(&str, bool) -> (String, BlockId)) -> Result<(String, BlockId, Vec<Ids>)> {
    let mut out = String::with_capacity(xml.len() + xml.len() / 8);
    let mut frames: Vec<(Fr, bool)> = vec![(Fr::Top, false)];
    let mut trees: Vec<(Vec<Ids>, BlockId)> = vec![(vec![], String::new())];
    let mut doc_id = String::new();
    let mut i = 0;
    let inline = |frames: &mut Vec<(Fr, bool)>| if let Some((Fr::Text { inline, .. }, _)) = frames.last_mut() { *inline = true };
    while let Some(rel) = xml[i..].find('<') {
        let text = &xml[i..i + rel];
        out.push_str(text);
        if !text.trim().is_empty() { inline(&mut frames) }
        let s = i + rel;
        let rest = &xml[s..];
        let copy = |out: &mut String, e: usize| { out.push_str(&xml[s..e]); e };
        if rest.starts_with("<!--") { i = copy(&mut out, find(xml, s, "-->")? + 3); continue }
        if rest.starts_with("<![CDATA[") { i = copy(&mut out, find(xml, s, "]]>")? + 3); inline(&mut frames); continue }
        if rest.starts_with("<?") || rest.starts_with("<!") { i = copy(&mut out, tag_end(xml, s)? + 1); continue }
        if rest.starts_with("</") {
            i = copy(&mut out, tag_end(xml, s)? + 1);
            let Some((_, block)) = frames.pop() else { return Err(bad("多余的结束标签")) };
            if frames.is_empty() { return Err(bad("多余的结束标签")) }
            if block && let Some((children, id)) = trees.pop() && let Some(p) = trees.last_mut() { p.0.push(Ids { id, children }) }
            continue;
        }
        let end = tag_end(xml, s)?;
        let closed = xml[..end].ends_with('/');
        let inner = &xml[s + 1..if closed { end - 1 } else { end }];
        let n = inner.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(inner.len());
        let (name, attrs) = inner.split_at(n);
        let Some((top, _)) = frames.last_mut() else { return Err(bad("结构")) };
        let close = if closed { "/>" } else { ">" };
        match classify(top, name) {
            Class::Title => {
                let (a, id) = tag(attrs, true);
                doc_id = id;
                out.push_str(&format!("<{name}{a}{close}"));
                if !closed { frames.push((Fr::Skip, false)) }
            }
            Class::Block(fr) => {
                let (a, id) = tag(attrs, false);
                out.push_str(&format!("<{name}{a}{close}"));
                if closed { if let Some(p) = trees.last_mut() { p.0.push(Ids { id, children: vec![] }) } }
                else { frames.push((fr, true)); trees.push((vec![], id)) }
            }
            Class::Plain(fr) => {
                out.push_str(&xml[s..=end]);
                if !closed { frames.push((fr, false)) }
            }
        }
        i = end + 1;
    }
    out.push_str(&xml[i..]);
    if frames.len() != 1 || trees.len() != 1 { return Err(bad("标签没有闭合")) }
    Ok((out, doc_id, trees.pop().map(|t| t.0).unwrap_or_default()))
}

/// Feishu's XML with block ids read (L2's [`lens::from_feishu`]): the document as Quiet holds
/// it, its ids shaped as its block tree (table cells aren't addressed: a table is one block).
pub fn read_tagged(xml: &str) -> Result<Tagged> {
    let (doc, ids) = lens::from_feishu(xml).map_err(bad)?;
    let doc_id = ids.doc.unwrap_or_default();
    let map: HashMap<Vec<usize>, String> = ids.blocks.into_iter().collect();
    fn tree(bs: &[Block], at: &mut Vec<usize>, map: &HashMap<Vec<usize>, String>) -> Vec<Ids> {
        bs.iter().enumerate().map(|(i, b)| {
            at.push(i);
            let kids = if matches!(b.kind, BlockKind::Table(_)) { vec![] } else { tree(&b.children, at, map) };
            let n = Ids { id: map.get(at.as_slice()).cloned().unwrap_or_default(), children: kids };
            at.pop();
            n
        }).collect()
    }
    let ids = tree(&doc.blocks, &mut vec![], &map);
    Ok(Tagged { doc_id, doc, ids })
}

/// A document written with its block ids, as Feishu gives it (the in-memory Feishu's `fetch`).
pub fn write_tagged(t: &Tagged) -> String {
    fn flat(ids: &[Ids], out: &mut Vec<BlockId>) { for i in ids { out.push(i.id.clone()); flat(&i.children, out) } }
    let mut all = vec![];
    flat(&t.ids, &mut all);
    let mut next = all.into_iter();
    let put = |attrs: &str, id: &str| if id.is_empty() { attrs.to_string() } else { format!(" id=\"{id}\"{attrs}") };
    walk(&serialize(&t.doc), &mut |attrs, title| {
        let id = if title { t.doc_id.clone() } else { next.next().unwrap_or_default() };
        (put(attrs, &id), id)
    }).map(|w| w.0).unwrap_or_else(|_| serialize(&t.doc))
}

// ------------------------------------------------------------ the lens (§5.2, L2's)

/// Blocks of `want` that are what Feishu has, but for Feishu's own spellings
/// ([`lens::block_equivalent`]), become Feishu's: the diff then leaves them alone.
fn settle(theirs: &[Block], want: &mut [Block]) {
    let keys: Vec<String> = theirs.iter().map(lens::canon_block).collect();
    let mut used = vec![false; theirs.len()];
    let mut from = 0;
    for w in want.iter_mut() {
        let k = lens::canon_block(w);
        let hit = (from..theirs.len()).chain(0..from.min(theirs.len())).find(|&i| !used[i] && keys[i] == k);
        if let Some(i) = hit { used[i] = true; from = i + 1; if merge::key(w) != merge::key(&theirs[i]) { *w = theirs[i].clone() } continue }
        // The same block, changed inside: its children may still be Feishu's.
        if let Some(i) = (from..theirs.len()).find(|&i| !used[i] && merge::head(&theirs[i]) == merge::head(w)) { used[i] = true; from = i + 1; settle(&theirs[i].children, &mut w.children) }
    }
}

// ------------------------------------------------------------ pieces of XML

/// Rich text as DocxXML inline content: what goes between a block's tags (EditText's).
pub fn inline_xml(t: &RichText) -> String {
    let s = serialize(&Document { title: t.clone(), blocks: vec![], ..Default::default() });
    let s = s.strip_suffix("</title>\n").unwrap_or(&s);
    s.strip_prefix("<title>").unwrap_or(s).to_string()
}

pub fn parse_inline(xml: &str) -> Result<RichText> { parse(&format!("<title>{xml}</title>")).map(|d| d.title).map_err(bad) }

/// Blocks as DocxXML, without a title.
pub fn blocks_xml(blocks: &[Block]) -> String {
    let s = serialize(&Document { blocks: blocks.to_vec(), ..Default::default() });
    s.split_once('\n').map_or(String::new(), |(_, rest)| rest.to_string())
}

/// A fragment's blocks.
pub fn parse_blocks(xml: &str) -> Result<Vec<Block>> { parse(xml).map(|d| d.blocks).map_err(bad) }

/// The title line: title, icon and cover.
fn head_line(d: &Document) -> String { serialize(&Document { title: d.title.clone(), icon: d.icon.clone(), cover: d.cover.clone(), blocks: vec![], props: None, comments: vec![] }) }

// ------------------------------------------------------------ a document as Feishu holds it

/// A block and the blocks inside it, each with its Feishu id: what [`Op`]s act on.
#[derive(Clone, Debug)]
pub struct Live {
    pub doc_id: BlockId,
    /// Title, icon and cover; no blocks.
    pub head: Document,
    pub nodes: Vec<LiveBlock>,
}

#[derive(Clone, Debug)]
pub struct LiveBlock {
    pub id: BlockId,
    /// Without its children: they are `kids`.
    pub block: Block,
    pub kids: Vec<LiveBlock>,
}

fn live(blocks: Vec<Block>, ids: Vec<Ids>) -> Vec<LiveBlock> {
    blocks.into_iter().zip(ids).map(|(mut b, i)| { let kids = live(std::mem::take(&mut b.children), i.children); LiveBlock { id: i.id, block: b, kids } }).collect()
}

fn fresh(blocks: Vec<Block>, new_id: &mut dyn FnMut() -> BlockId) -> Vec<LiveBlock> {
    blocks.into_iter().map(|mut b| { let id = new_id(); let kids = fresh(std::mem::take(&mut b.children), new_id); LiveBlock { id, block: b, kids } }).collect()
}

fn dead(nodes: &[LiveBlock]) -> (Vec<Block>, Vec<Ids>) {
    nodes.iter().map(|n| { let (c, i) = dead(&n.kids); let mut b = n.block.clone(); b.children = c; (b, Ids { id: n.id.clone(), children: i }) }).unzip()
}

fn path_of(nodes: &[LiveBlock], id: &str) -> Option<Vec<usize>> {
    for (i, n) in nodes.iter().enumerate() {
        if n.id == id { return Some(vec![i]) }
        if let Some(mut p) = path_of(&n.kids, id) { p.insert(0, i); return Some(p) }
    }
    None
}

fn list_at<'a>(nodes: &'a mut Vec<LiveBlock>, parent: &[usize]) -> Option<&'a mut Vec<LiveBlock>> {
    match parent.split_first() { None => Some(nodes), Some((&i, rest)) => list_at(&mut nodes.get_mut(i)?.kids, rest) }
}

/// An op naming a block that isn't there (someone removed it since): the document moved on.
fn no_block(_id: &str) -> Error { Error::Rejected }

impl Live {
    pub fn new(t: Tagged) -> Live {
        let Tagged { doc_id, mut doc, ids } = t;
        let blocks = std::mem::take(&mut doc.blocks);
        let (blocks, ids): (Vec<Block>, Vec<Ids>) = blocks.into_iter().zip(ids).filter(|(_, i)| !i.id.is_empty()).unzip();
        Live { doc_id, head: doc, nodes: live(blocks, ids) }
    }

    /// The blocks made for [`UPLOAD`]s, by id with the upload's number, emptied as Feishu makes them.
    pub fn empty_uploads(&mut self) -> Vec<(BlockId, usize)> { let mut out = vec![]; uploads_in(&mut self.nodes, &mut out); out }

    /// The block with Feishu's id `id`, at any depth.
    pub fn block(&mut self, id: &str) -> Option<&mut Block> { self.block_mut(id).ok().map(|n| &mut n.block) }

    pub fn tagged(&self) -> Tagged {
        let (mut blocks, mut ids) = dead(&self.nodes);
        if blocks.is_empty() { blocks.push(Block::text("")); ids.push(Ids::default()) }
        Tagged { doc_id: self.doc_id.clone(), doc: Document { blocks, ..self.head.clone() }, ids }
    }

    pub fn xml(&self) -> String { write_tagged(&self.tagged()) }

    /// Where blocks put at `a` go: the list's parent path and the index in it.
    fn place(&self, a: &Anchor) -> Result<(Vec<usize>, usize)> {
        let inside = |id: &str| -> Result<(Vec<usize>, usize)> {
            if id == self.doc_id { return Ok((vec![], self.nodes.len())) }
            let p = path_of(&self.nodes, id).ok_or_else(|| no_block(id))?;
            let n = self.block_at(&p).map_or(0, |b| b.kids.len());
            Ok((p, n))
        };
        match a {
            Anchor::After(id) => { let mut p = path_of(&self.nodes, id).ok_or_else(|| no_block(id))?; let i = p.pop().unwrap_or(0); Ok((p, i + 1)) }
            Anchor::Start(id) => inside(id).map(|(p, _)| (p, 0)),
            Anchor::End(id) => inside(id),
        }
    }

    fn block_at(&self, p: &[usize]) -> Option<&LiveBlock> {
        let (first, rest) = p.split_first()?;
        let mut b = self.nodes.get(*first)?;
        for &i in rest { b = b.kids.get(i)? }
        Some(b)
    }

    fn block_mut(&mut self, id: &str) -> Result<&mut LiveBlock> {
        let p = path_of(&self.nodes, id).ok_or_else(|| no_block(id))?;
        let (last, parent) = p.split_last().ok_or_else(|| no_block(id))?;
        list_at(&mut self.nodes, parent).and_then(|l| l.get_mut(*last)).ok_or_else(|| no_block(id))
    }

    /// The siblings `first..=last`: their list's parent and the range.
    fn run(&self, first: &str, last: &str) -> Result<(Vec<usize>, std::ops::RangeInclusive<usize>)> {
        let (mut a, mut b) = (path_of(&self.nodes, first).ok_or_else(|| no_block(first))?, path_of(&self.nodes, last).ok_or_else(|| no_block(last))?);
        let (i, j) = (a.pop().unwrap_or(0), b.pop().unwrap_or(0));
        if a != b || j < i { return Err(Error::Other(format!("{first}..{last} 不是一串相邻的块"))) }
        Ok((a, i..=j))
    }

    fn insert(&mut self, (parent, at): (Vec<usize>, usize), new: Vec<LiveBlock>) -> Result<()> {
        let list = list_at(&mut self.nodes, &parent).ok_or_else(|| Error::Other("anchor".into()))?;
        let at = at.min(list.len());
        list.splice(at..at, new);
        Ok(())
    }

    /// `ops` done in order, as Feishu does them; for each insert or replace, the ids it gave.
    pub fn apply(&mut self, ops: &[Op], new_id: &mut dyn FnMut() -> BlockId) -> Result<Vec<Vec<BlockId>>> {
        let mut made = vec![];
        for op in ops {
            match op {
                Op::Insert { at, xml } => {
                    let new = fresh(parse_blocks(xml)?, new_id);
                    made.push(new.iter().map(|n| n.id.clone()).collect());
                    let place = self.place(at)?;
                    self.insert(place, new)?;
                }
                Op::Replace { first, last, xml } => {
                    let (parent, r) = self.run(first, last)?;
                    let new = fresh(parse_blocks(xml)?, new_id);
                    made.push(new.iter().map(|n| n.id.clone()).collect());
                    let at = *r.start();
                    list_at(&mut self.nodes, &parent).ok_or_else(|| no_block(first))?.drain(r);
                    self.insert((parent, at), new)?;
                }
                Op::EditText { block, xml } => {
                    let text = parse_inline(xml)?;
                    if *block == self.doc_id { self.head.title = RichText::plain(text.plain_text()) } else { self.block_mut(block)?.block.text = text }
                }
                Op::Move { to, blocks } => {
                    if let Anchor::After(a) = to && blocks.contains(a) { return Err(Error::Other("移到自己后面".into())) }
                    let mut moved = vec![];
                    for b in blocks {
                        let mut p = path_of(&self.nodes, b).ok_or_else(|| no_block(b))?;
                        let i = p.pop().unwrap_or(0);
                        moved.push(list_at(&mut self.nodes, &p).ok_or_else(|| no_block(b))?.remove(i));
                    }
                    let place = self.place(to)?;
                    self.insert(place, moved)?;
                }
                Op::Delete { first, last } => {
                    let (parent, r) = self.run(first, last)?;
                    list_at(&mut self.nodes, &parent).ok_or_else(|| no_block(first))?.drain(r);
                }
                Op::SetAttrs { block, attrs } => {
                    if *block == self.doc_id {
                        for (k, v) in attrs {
                            match k.as_str() {
                                "icon" => self.head.icon = (!v.is_empty()).then(|| v.clone()),
                                "cover" => self.head.cover = (!v.is_empty()).then(|| Cover { src: v.clone(), x: 0., y: 0. }),
                                _ => {}
                            }
                        }
                    } else {
                        let b = &mut self.block_mut(block)?.block;
                        for (k, v) in attrs { set_attr(b, k, v) }
                    }
                }
            }
        }
        Ok(made)
    }
}

/// The attributes [`Op::SetAttrs`] sets: alignment, background, folding, a to-do's tick.
fn set_attr(b: &mut Block, k: &str, v: &str) {
    match k {
        "align" => b.align = match v { "center" => Align::Center, "right" => Align::Right, "justify" => Align::Justify, _ => Align::Left },
        "background-color" => b.bg = (!v.is_empty()).then(|| ColorName(v.into())),
        "folded" => b.folded = v == "true",
        "done" => if let BlockKind::Todo { done } = &mut b.kind { *done = v == "true" },
        _ => {}
    }
}

fn align_name(a: Align) -> &'static str { match a { Align::Left => "left", Align::Center => "center", Align::Right => "right", Align::Justify => "justify" } }

// ------------------------------------------------------------ diff

/// The ops that make Feishu's `theirs` into `want`, keeping as many of its block ids as can be
/// kept: blocks matched as a merge matches them (unchanged, or edited in place), a block found
/// whole elsewhere among its siblings moved, the rest deleted or inserted. Per list: deletes,
/// then moves, then inserts (each after the nearest block before it whose id is known), then
/// the blocks matched, inside out; replaced blocks last, as their ids change.
pub fn diff(theirs: &Tagged, want: &Document) -> Vec<Op> {
    let mut ops = vec![];
    let (d, id) = (&theirs.doc, &theirs.doc_id);
    // A Feishu title is plain text.
    if d.title.plain_text() != want.title.plain_text() { ops.push(Op::EditText { block: id.clone(), xml: lens::text_xml(&RichText::plain(want.title.plain_text())) }) }
    let mut attrs = vec![];
    if d.icon != want.icon { attrs.push(("icon".to_string(), want.icon.clone().unwrap_or_default())) }
    if d.cover.as_ref().map(|c| &c.src) != want.cover.as_ref().map(|c| &c.src) { attrs.push(("cover".to_string(), want.cover.as_ref().map(|c| c.src.clone()).unwrap_or_default())) }
    if !attrs.is_empty() { ops.push(Op::SetAttrs { block: id.clone(), attrs }) }
    list(&d.blocks, &theirs.ids, &want.blocks, id, &mut ops);
    ops
}

fn list(t: &[Block], ids: &[Ids], n: &[Block], parent: &str, ops: &mut Vec<Op>) {
    // Blocks Feishu doesn't have aren't there to change.
    let (t, ids): (Vec<Block>, Vec<&Ids>) = t.iter().zip(ids).filter(|(_, i)| !i.id.is_empty()).map(|(b, i)| (b.clone(), i)).unzip();
    let map = merge::pair(&t, n);
    // For each wanted block: the block of theirs it is, and whether it moved there.
    let mut back: Vec<Option<(usize, bool)>> = vec![None; n.len()];
    for (i, j) in map.iter().enumerate() { if let Some(j) = j { back[*j] = Some((i, false)) } }
    let (tk, nk): (Vec<String>, Vec<String>) = (t.iter().map(merge::key).collect(), n.iter().map(merge::key).collect());
    let mut moved = vec![false; t.len()];
    for i in (0..t.len()).filter(|&i| map[i].is_none()) {
        if let Some(j) = (0..n.len()).find(|&j| back[j].is_none() && nk[j] == tk[i]) { back[j] = Some((i, true)); moved[i] = true }
    }
    let id = |i: usize| ids[i].id.clone();
    // Between two blocks kept in place, theirs all gone and ours all new: replaced at once.
    let mut replace: Vec<(usize, usize, Op)> = vec![];
    let (mut gone_t, mut new_n) = (vec![false; t.len()], vec![false; n.len()]);
    let mut from = (0, 0);
    let kept = back.iter().enumerate().filter_map(|(j, b)| match b { Some((i, false)) => Some((*i, j)), _ => None });
    for (i, j) in kept.chain(std::iter::once((t.len(), n.len()))) {
        let (tg, ng) = (from.0..i, from.1..j);
        if !tg.is_empty() && !ng.is_empty() && tg.clone().all(|x| map[x].is_none() && !moved[x]) && ng.clone().all(|y| back[y].is_none()) {
            tg.clone().for_each(|x| gone_t[x] = true);
            ng.clone().for_each(|y| new_n[y] = true);
            replace.push((usize::MAX, usize::MAX, Op::Replace { first: id(tg.start), last: id(tg.end - 1), xml: lens::blocks_xml(&n[ng]) }));
        }
        from = (i + 1, j + 1);
    }
    // Deletes: runs of theirs that went.
    let mut i = 0;
    while i < t.len() {
        if map[i].is_some() || moved[i] || gone_t[i] { i += 1; continue }
        let s = i;
        while i + 1 < t.len() && map[i + 1].is_none() && !moved[i + 1] && !gone_t[i + 1] { i += 1 }
        ops.push(Op::Delete { first: id(s), last: id(i) });
        i += 1;
    }
    let anchor = |known: &Option<BlockId>| known.clone().map_or_else(|| Anchor::Start(parent.into()), Anchor::After);
    // Moves, in the wanted order.
    let mut known: Option<BlockId> = None;
    let mut run: Option<(Anchor, Vec<BlockId>)> = None;
    let mut last_moved = false;
    for b in &back {
        match b {
            Some((i, true)) => {
                if last_moved && let Some((_, bl)) = &mut run { bl.push(id(*i)) }
                else { if let Some((to, blocks)) = run.take() { ops.push(Op::Move { to, blocks }) } run = Some((anchor(&known), vec![id(*i)])) }
                known = Some(id(*i));
                last_moved = true;
            }
            Some((i, false)) => { known = Some(id(*i)); last_moved = false }
            None => last_moved = false,
        }
    }
    if let Some((to, blocks)) = run { ops.push(Op::Move { to, blocks }) }
    // Inserts: each run of new blocks after the block before it.
    let mut known: Option<BlockId> = None;
    let mut j = 0;
    while j < n.len() {
        if let Some((i, _)) = back[j] { known = Some(id(i)); j += 1; continue }
        if new_n[j] { j += 1; continue }
        let s = j;
        while j + 1 < n.len() && back[j + 1].is_none() && !new_n[j + 1] { j += 1 }
        ops.push(Op::Insert { at: anchor(&known), xml: lens::blocks_xml(&n[s..=j]) });
        j += 1;
    }
    // The blocks matched: edited inside, or replaced (neighbours together, and last: the ids
    // above them must still be there when the others run).
    for (j, b) in back.iter().enumerate() {
        let Some((i, _)) = *b else { continue };
        if tk[i] == nk[j] { continue }
        let (x, y) = (&t[i], &n[j]);
        if merge::head(x) == merge::head(y) { list(&x.children, &ids[i].children, &y.children, &id(i), ops); continue }
        // Only the text and the attributes SetAttrs sets differ?
        let mut z = x.clone();
        z.children.clear();
        (z.text, z.align, z.bg, z.folded) = (y.text.clone(), y.align, y.bg.clone(), y.folded);
        if let (BlockKind::Todo { done }, BlockKind::Todo { done: d }) = (&mut z.kind, &y.kind) { *done = *d }
        if x.kind.nests() && merge::head(&z) == merge::head(y) {
            if inline_xml(&x.text) != inline_xml(&y.text) { ops.push(Op::EditText { block: id(i), xml: lens::text_xml(&y.text) }) }
            let mut attrs = vec![];
            if x.align != y.align { attrs.push(("align".to_string(), align_name(y.align).to_string())) }
            if x.bg != y.bg { attrs.push(("background-color".to_string(), y.bg.as_ref().map(|c| c.0.clone()).unwrap_or_default())) }
            if x.folded != y.folded { attrs.push(("folded".to_string(), y.folded.to_string())) }
            if let (BlockKind::Todo { done: a }, BlockKind::Todo { done: b }) = (&x.kind, &y.kind) && a != b { attrs.push(("done".to_string(), b.to_string())) }
            if !attrs.is_empty() { ops.push(Op::SetAttrs { block: id(i), attrs }) }
            list(&x.children, &ids[i].children, &y.children, &id(i), ops);
            continue;
        }
        match replace.last_mut() {
            Some((ri, rj, Op::Replace { last, xml, .. })) if ri.checked_add(1) == Some(i) && rj.checked_add(1) == Some(j) => { (*ri, *rj) = (i, j); *last = id(i); xml.push_str(&lens::blocks_xml(&n[j..=j])) }
            _ => replace.push((i, j, Op::Replace { first: id(i), last: id(i), xml: lens::blocks_xml(&n[j..=j]) })),
        }
    }
    ops.extend(replace.into_iter().map(|r| r.2));
}

// ------------------------------------------------------------ images and attachments (§6.4)

/// The source of an `<img>` / `<source>` in pushed XML that Quiet fills after the write: the
/// client makes an empty image or attachment block for it (the source dropped), and sync then
/// uploads the file into that block ([`FeishuMedia::put_image`] / [`FeishuMedia::put_file`]).
pub const UPLOAD: &str = "upload:";

/// The library's files that images and attachments are kept in.
pub trait LocalAssets {
    /// The bytes behind a source as a document writes it (`.assets/…`, relative to the library).
    fn read(&self, src: &str) -> Result<Vec<u8>>;
    /// `bytes` kept in the asset folder under a name made from the content (`name` suggests the
    /// rest: its extension, an attachment's own name); the source to write in documents. The
    /// same bytes again give the same source.
    fn save(&self, name: &str, bytes: &[u8]) -> Result<String>;
}

/// Feishu's media and this library's assets: with them, images and attachments go across as
/// files; without, their sources stay as they are.
#[derive(Clone, Copy)]
pub struct Assets<'a> { pub feishu: &'a dyn FeishuMedia, pub local: &'a dyn LocalAssets }

/// [`LocalAssets`] on disk: the library at `root`, its asset folder (`.assets`).
pub struct FolderAssets { pub root: std::path::PathBuf }

impl LocalAssets for FolderAssets {
    fn read(&self, src: &str) -> Result<Vec<u8>> {
        let p = crate::library_paths::source_in(&self.root, src);
        if !(p.starts_with(&self.root) || p.starts_with(crate::library_paths::assets_in(&self.root))) || src.split(['/', '\\']).any(|s| s == "..") { return Err(Error::Local(format!("不在文档库里: {src}"))) }
        crate::vfs::read(&p).map_err(|e| Error::Local(format!("{src}: {e}")))
    }
    fn save(&self, name: &str, bytes: &[u8]) -> Result<String> {
        let dir = crate::library_paths::assets_in(&self.root);
        let file = asset_name(name, bytes);
        let path = dir.join(&file);
        if !crate::vfs::PathExt::fs_is_file(path.as_path()) {
            crate::vfs::create_dir_all(&dir).map_err(|e| Error::Local(format!("{file}: {e}")))?;
            crate::disk::write_atomic(&path, bytes).map_err(|e| Error::Local(format!("{file}: {e}")))?;
        }
        Ok(format!("{}/{file}", dir.file_name().unwrap_or_default().to_string_lossy()))
    }
}

/// A content-made file name: 16 hex digits of the bytes' hash, then `name`'s extension (an
/// image) or `name` itself (an attachment, so it still reads as itself), made safe.
pub fn asset_name(name: &str, bytes: &[u8]) -> String {
    // FNV-1a, as `data_images` names its files (sha2 isn't in the browser build).
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes { h ^= u64::from(*b); h = h.wrapping_mul(0x0000_0100_0000_01b3) }
    let hex = format!("{:016x}", h ^ bytes.len() as u64);
    let safe: String = name.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let safe = safe.trim_matches(['.', ' ']);
    match safe.strip_prefix("image.") {
        Some(ext) => format!("{hex}.{ext}"),
        None if safe.is_empty() => hex,
        None => format!("{hex}-{safe}"),
    }
}

/// Whether a source is a Feishu media token (not a path, nor a link).
fn is_token(s: &str) -> bool { !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-') }

/// Each image and attachment block's source, at every depth and in table cells, handed to `f`
/// as (image?, source kind, source, attachment name). Inline attachments are left alone.
fn each_media(blocks: &mut [Block], f: &mut dyn FnMut(bool, &mut String, &mut String, &str)) {
    for b in blocks {
        match &mut b.kind {
            BlockKind::Image { src_kind, src, .. } => f(true, src_kind, src, ""),
            BlockKind::File(file) => { let name = file.name.clone(); f(false, &mut file.src_kind, &mut file.src, &name) }
            BlockKind::Table(t) => for cell in t.rows.iter_mut().flatten() { each_media(&mut cell.blocks, f) },
            _ => {}
        }
        each_media(&mut b.children, f);
    }
}

/// Feishu's media tokens in `doc` turned into this library's files: by `table` (token → source),
/// else downloaded and kept (with `assets`), the table told. What couldn't come down stays a
/// token and is said in `warnings`; offline and the like stop the round.
fn localize(doc: &mut Document, table: &mut BTreeMap<String, String>, assets: Option<Assets>, warnings: &mut Vec<String>) -> Result<()> {
    let mut stop = None;
    each_media(&mut doc.blocks, &mut |image, kind, src, name| {
        let feishu = if image { kind == "src" } else { kind == "token" };
        if !feishu || !is_token(src) || stop.is_some() { return }
        let local = match (table.get(src.as_str()), assets) {
            (Some(l), _) => Some(l.clone()),
            (None, Some(a)) => match a.feishu.download(src) {
                Ok(bytes) => {
                    let name = if image { format!("image.{}", crate::image_bytes::image_mime(&bytes).and_then(|m| m.strip_prefix("image/")).map(|e| if e == "jpeg" { "jpg" } else { e }).unwrap_or("png")) } else { name.to_string() };
                    match a.local.save(&name, &bytes) { Ok(l) => Some(l), Err(e) => { warnings.push(e.to_string()); None } }
                }
                Err(e) if fatal(&e) => { stop = Some(e); None }
                Err(e) => { warnings.push(format!("没能下载飞书上的{}: {e}", if image { "图片" } else { "附件" })); None }
            },
            (None, None) => None,
        };
        if let Some(l) = local {
            table.insert(src.clone(), l.clone());
            *src = l;
            if !image { *kind = "path".into() }
        }
    });
    stop.map_or(Ok(()), Err)
}

/// A file of the document's that Feishu doesn't have yet, standing in the pushed XML as
/// [`UPLOAD`]`n`.
#[derive(Clone, Debug)]
struct Upload { image: bool, src: String, name: String }

/// `doc` as Feishu should hold it: local files by their tokens (`table`), new ones (with
/// `assets`) as uploads to come; in table cells, a new file stays a path (Feishu's cells are
/// blocks of their own, which the engine doesn't address).
fn tokenize(doc: &mut Document, table: &BTreeMap<String, String>, assets: bool, ups: &mut Vec<Upload>) {
    let back: HashMap<&str, &str> = table.iter().map(|(t, s)| (s.as_str(), t.as_str())).collect();
    fn walk(blocks: &mut [Block], back: &HashMap<&str, &str>, assets: bool, cell: bool, ups: &mut Vec<Upload>) {
        for b in blocks {
            let mut put = |image: bool, kind: &mut String, src: &mut String, name: &str| {
                let local = if image { !is_token(src) && !src.contains("://") && !src.starts_with("data:") && !src.is_empty() && !src.starts_with(UPLOAD) } else { kind == "path" && !src.is_empty() };
                if !local { return }
                let to = match back.get(src.as_str()) {
                    Some(t) => t.to_string(),
                    None if assets && !cell => { ups.push(Upload { image, src: src.clone(), name: name.to_string() }); format!("{UPLOAD}{}", ups.len() - 1) }
                    None => return,
                };
                *src = to;
                *kind = if image { "src".into() } else { "token".into() };
            };
            match &mut b.kind {
                BlockKind::Image { src_kind, src, .. } => put(true, src_kind, src, ""),
                BlockKind::File(f) => { let name = if f.name.is_empty() { f.src.rsplit('/').next().unwrap_or_default().to_string() } else { f.name.clone() }; put(false, &mut f.src_kind, &mut f.src, &name) }
                BlockKind::Table(t) => for c in t.rows.iter_mut().flatten() { walk(&mut c.blocks, back, assets, true, ups) },
                _ => {}
            }
            walk(&mut b.children, back, assets, cell, ups);
        }
    }
    walk(&mut doc.blocks, &back, assets, false, ups);
}

/// The blocks a write made for uploads, by id with the upload's number, their sources cleared
/// as Feishu has them (empty blocks).
fn uploads_in(nodes: &mut [LiveBlock], out: &mut Vec<(BlockId, usize)>) {
    for n in nodes {
        let src = match &mut n.block.kind { BlockKind::Image { src, .. } => Some(src), BlockKind::File(f) => Some(&mut f.src), _ => None };
        if let Some(src) = src && let Some(i) = src.strip_prefix(UPLOAD) {
            if let Ok(i) = i.parse() { out.push((n.id.clone(), i)) }
            src.clear();
        }
        uploads_in(&mut n.kids, out);
    }
}

/// The files of a write's uploads put into the blocks it made (three steps, §6.4), the table
/// and `made` told each token; whether all went. A file that won't go is said in `warnings`:
/// its block stays empty on Feishu and the next round tries again.
/// The blocks are the ids Feishu said it made for each upload (`at`, [`super::Applied::uploads`]),
/// else `made`'s, from the new blocks' order.
fn upload(doc: &str, made: &mut Live, at: &[(usize, BlockId)], ups: &[Upload], a: Assets, table: &mut BTreeMap<String, String>, warnings: &mut Vec<String>) -> bool {
    let mut all = true;
    for (here, i) in made.empty_uploads() {
        let Some(u) = ups.get(i) else { continue };
        // Feishu's word for the block, else where it stands among the new blocks.
        let Some(block) = at.iter().find(|x| x.0 == i).map(|x| x.1.clone()).or_else(|| (!here.starts_with('~')).then(|| here.clone())) else { all = false; continue };
        let bytes = match a.local.read(&u.src) { Ok(b) => b, Err(e) => { warnings.push(e.to_string()); all = false; continue } };
        let name = if u.image { u.src.rsplit('/').next().unwrap_or("image.png").to_string() } else { u.name.clone() };
        let put = if u.image { a.feishu.put_image(doc, &block, &name, &bytes) } else { a.feishu.put_file(doc, &block, &name, &bytes) };
        match put {
            Ok(token) => {
                table.insert(token.clone(), u.src.clone());
                if let Some(b) = made.block(&here) {
                    match &mut b.kind { BlockKind::Image { src_kind, src, .. } => (*src_kind, *src) = ("src".into(), token), BlockKind::File(f) => (f.src_kind, f.src) = ("token".into(), token), _ => {} }
                }
            }
            Err(e) => {
                warnings.push(format!("没能上传{} {name}: {e}", if u.image { "图片" } else { "附件" }));
                all = false;
                if fatal(&e) { break }
            }
        }
    }
    all
}

/// `d` written with its images at no size: Feishu gives a new image one of its own (a 1×1 picture
/// comes back 100×100), which isn't an edit to take back here.
/// `after` is `made` with some files' tokens changed (and sizes): those (old, new); None when
/// anything else differs.
fn rehosted(made: &Document, after: &Document) -> Option<Vec<(String, String)>> {
    // every image's and attachment block's source, in order, each handed to `f` (Feishu's are tokens)
    fn each(bs: &mut [Block], f: &mut dyn FnMut(&mut String)) {
        for b in bs {
            match &mut b.kind {
                BlockKind::Image { src, .. } => f(src),
                BlockKind::File(file) => f(&mut file.src),
                BlockKind::Table(t) => for c in t.rows.iter_mut().flatten() { each(&mut c.blocks, f) },
                _ => {}
            }
            each(&mut b.children, f);
        }
    }
    let sources = |d: &Document| { let mut v = vec![]; each(&mut d.clone().blocks, &mut |s| v.push(s.clone())); v };
    let (old, new) = (sources(made), sources(after));
    if old.len() != new.len() || old == new { return None }
    let mut d = made.clone();
    let mut it = new.iter();
    each(&mut d.blocks, &mut |s| if let Some(n) = it.next() { *s = n.clone() });
    (sizeless(&d) == sizeless(after)).then(|| old.into_iter().zip(new).filter(|(a, b)| a != b).collect())
}

fn sizeless(d: &Document) -> String {
    fn clear(bs: &mut [Block]) {
        for b in bs {
            match &mut b.kind {
                BlockKind::Image { width, height, .. } => (*width, *height) = (None, None),
                BlockKind::Table(t) => for c in t.rows.iter_mut().flatten() { clear(&mut c.blocks) },
                _ => {}
            }
            clear(&mut b.children);
        }
    }
    let mut d = d.clone();
    clear(&mut d.blocks);
    serialize(&d)
}

// ------------------------------------------------------------ boards (L6)

/// Feishu's whiteboards, for the document's boards: their content goes both ways through
/// [`board::sync`]; the document holds each as `<whiteboard token>`.
#[derive(Clone, Copy)]
pub struct BoardSync<'a> {
    pub feishu: &'a dyn board::FeishuBoard,
    /// The signed-in person's open_id (Feishu wants an author on every sticky note).
    pub user: &'a str,
}

/// A board's content as a key: its scene and height, hashed (FNV-1a).
pub fn board_key(b: &Board) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for c in b.scene_json().bytes().chain(b.height.to_bits().to_le_bytes()) { h ^= u64::from(c); h = h.wrapping_mul(0x0000_0100_0000_01b3) }
    format!("{h:016x}")
}

/// A board block's identity within a round: the scene it shares with every copy of the block.
fn board_at(b: &Arc<Board>) -> usize { Arc::as_ptr(b) as usize }

/// The boards of `blocks`, in order, at every depth.
fn boards_of(blocks: &[Block], out: &mut Vec<Arc<Board>>) {
    for b in blocks { if let BlockKind::Board(bd) = &b.kind { out.push(bd.clone()) } boards_of(&b.children, out) }
}

/// Each local board of `doc` paired with the whiteboard it synced with: by its content as the
/// last sync left it, then the rest in order.
fn pair_boards(doc: &Document, links: &[BoardLink]) -> HashMap<usize, String> {
    let mut all = vec![];
    boards_of(&doc.blocks, &mut all);
    let mut used = vec![false; links.len()];
    let mut out = HashMap::new();
    let mut rest = vec![];
    for b in &all {
        let k = board_key(b);
        match (0..links.len()).find(|&i| !used[i] && links[i].seen == k) { Some(i) => { used[i] = true; out.insert(board_at(b), links[i].token.clone()); } None => rest.push(b) }
    }
    for b in rest { if let Some(i) = (0..links.len()).find(|&i| !used[i]) { used[i] = true; out.insert(board_at(b), links[i].token.clone()); } }
    out
}

/// A whiteboard as Feishu's XML holds it.
fn whiteboard(token: Option<&str>) -> Block {
    let x = match token { Some(t) => format!("<whiteboard token=\"{}\"></whiteboard>", crate::docxml::esc_attr(t)), None => "<whiteboard type=\"blank\"></whiteboard>".into() };
    parse_blocks(&x).ok().and_then(|mut b| b.pop()).unwrap_or_else(|| Block::text(""))
}

/// The token of a `<whiteboard token>` block; "" for a blank one.
fn whiteboard_token(b: &Block) -> Option<String> {
    let BlockKind::Raw { tag, xml } = &b.kind else { return None };
    if tag != "whiteboard" { return None }
    Some(xml.split("token=\"").nth(1).and_then(|r| r.split('"').next()).unwrap_or("").to_string())
}

/// The lens with boards and 数据表: a board that syncs goes as its whiteboard (so a whiteboard
/// left as it was is the local board again), a new one as a blank whiteboard Feishu makes; a
/// 数据表 as its embedded base.
struct SyncEnv<'a> { boards: Option<&'a HashMap<usize, String>>, tables: Option<&'a tables::DocTables>, links: Option<Links<'a>> }
/// The folder's pages for a document's mentions and links: its path, what didn't map.
#[derive(Clone, Copy)]
struct Links<'a> { map: &'a PageMap<'a>, from: &'a str, missed: &'a std::cell::RefCell<BTreeSet<String>> }
impl lens::Env for SyncEnv<'_> {
    fn board(&self, b: &Board) -> Option<Block> { Some(whiteboard(self.boards?.get(&(b as *const Board as usize)).map(String::as_str))) }
    fn data_table(&self, r: &crate::table::TableRef) -> Option<Block> { self.tables?.block(r) }
    fn doc_link(&self, l: &crate::model::InlineDocLink, _: &str) -> Option<String> {
        let k = self.links?;
        let c = k.map.cite(k.from, l);
        if c.is_none() { k.missed.borrow_mut().insert(l.id.clone()); }
        c
    }
    fn link(&self, href: &str) -> Option<String> {
        let k = self.links?;
        let u = k.map.link_out(k.from, href);
        if u.is_none() && !href.contains("://") { k.missed.borrow_mut().insert(href.into()); }
        u
    }
}

/// The blank whiteboards a write made, given the tokens Feishu put on them (read back in
/// `after`): in `made`, and for the new boards of `merged` in order.
fn new_whiteboards(made: &mut Live, after: &Tagged, merged: &Document, tokens: &mut HashMap<usize, String>) {
    fn by_id(bs: &[Block], ids: &[Ids], out: &mut HashMap<String, String>) {
        for (b, i) in bs.iter().zip(ids) { if let Some(t) = whiteboard_token(b).filter(|t| !t.is_empty()) { out.insert(i.id.clone(), t); } by_id(&b.children, &i.children, out) }
    }
    fn blanks(nodes: &mut [LiveBlock], got: &HashMap<String, String>, out: &mut Vec<String>) {
        for n in nodes {
            if whiteboard_token(&n.block).is_some_and(|t| t.is_empty()) && let Some(t) = got.get(&n.id) { n.block = whiteboard(Some(t)); out.push(t.clone()) }
            blanks(&mut n.kids, got, out);
        }
    }
    let mut got = HashMap::new();
    by_id(&after.doc.blocks, &after.ids, &mut got);
    let mut made_tokens = vec![];
    blanks(&mut made.nodes, &got, &mut made_tokens);
    let mut all = vec![];
    boards_of(&merged.blocks, &mut all);
    let new: Vec<&Arc<Board>> = all.iter().filter(|b| !tokens.contains_key(&board_at(b))).collect();
    for (b, t) in new.into_iter().zip(made_tokens) { tokens.insert(board_at(b), t); }
}

/// Each board of `doc` that has its whiteboard synced with it ([`board::sync`]): what came
/// from Feishu put in `doc` (whether any did), the links kept in `st`.
fn sync_boards(bs: BoardSync, doc: &mut Document, tokens: &HashMap<usize, String>, st: &mut DocState, o: &DocOptions, out: &mut DocOutcome) -> Result<bool> {
    let mut links = vec![];
    let mut changed = false;
    fn walk(blocks: &mut [Block], f: &mut dyn FnMut(&mut Arc<Board>) -> Result<()>) -> Result<()> {
        for b in blocks { if let BlockKind::Board(bd) = &mut b.kind { f(bd)? } walk(&mut b.children, f)? }
        Ok(())
    }
    let old = std::mem::take(&mut st.boards);
    let r = walk(&mut doc.blocks, &mut |bd| {
        let Some(token) = tokens.get(&board_at(bd)) else { return Ok(()) };
        let state = old.iter().find(|l| &l.token == token).map(|l| l.state.clone()).unwrap_or_else(|| board::State::new(token));
        let batch = (o.token)();
        let opts = board::Options { user: bs.user, assets: o.assets.map(|a| a.local), now: o.now as i64, token: &batch };
        match board::sync(bs.feishu, bd, &state, &opts) {
            Ok(s) => {
                out.board_losses.extend(s.losses.iter().copied());
                out.conflicts_in_boards += s.conflicts;
                if s.changed { *bd = Arc::new(s.board); changed = true }
                links.push(BoardLink { token: token.clone(), seen: board_key(bd), state: s.state });
            }
            Err(e) if fatal(&e) => return Err(e),
            Err(e) => {
                out.warnings.push(format!("画板没能同步: {e}"));
                links.push(BoardLink { token: token.clone(), seen: board_key(bd), state });
            }
        }
        Ok(())
    });
    // Kept whatever happened: a board that failed keeps its old base.
    for l in old { if !links.iter().any(|x| x.token == l.token) && r.is_err() { links.push(l) } }
    st.boards = links;
    r.map(|_| changed)
}

// ------------------------------------------------------------ one document

/// A document on this device, as sync reads and writes it.
pub trait LocalDoc {
    /// Its contents; None when there is no file yet.
    fn read(&self) -> Result<Option<Vec<u8>>>;
    /// Whole or not at all (through the library's own saving, so it goes into the history).
    fn write(&self, bytes: &[u8]) -> Result<()>;
}

pub struct DocOptions<'a> {
    /// The file's path in its folder: its kind (DocxXML or Markdown) and the conflict record's.
    pub path: &'a str,
    /// Milliseconds since 1970.
    pub now: u64,
    /// A new client token (a UUID) for each write.
    pub token: &'a dyn Fn() -> String,
    /// Images and attachments as files (§6.4); None: their sources go as they are.
    pub assets: Option<Assets<'a>>,
    /// Boards as Feishu whiteboards (L6); None: a board goes as a line saying where to edit it.
    pub boards: Option<BoardSync<'a>>,
    /// 数据表 as Feishu's 多维表格 (L7); None: a line saying where to see it.
    pub tables: Option<TableSync<'a>>,
    /// The folder's pages (§5.2): @文档 and links to them as Feishu's; None: their titles as text.
    pub pages: Option<&'a PageMap<'a>>,
}

/// What [`sync_doc`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DocOutcome {
    /// The local file took Feishu's changes.
    pub wrote: bool,
    /// Ops Feishu took.
    pub pushed: usize,
    /// Blocks both sides changed: the record for the bar (save it with `cloud::conflict::save`).
    pub conflict: Option<super::super::cloud::conflict::Conflict>,
    /// Feishu kept changing under each try: the next round takes it up.
    pub busy: bool,
    /// What Feishu said it kept out.
    pub warnings: Vec<String>,
    /// What the document loses on Feishu (§5.2: listed once, when it is first linked).
    pub losses: Vec<lens::Loss>,
    /// What its boards lose on Feishu.
    pub board_losses: BTreeSet<board::Loss>,
    /// Board elements both sides changed (the local ones kept).
    pub conflicts_in_boards: usize,
    /// Its 数据表.
    pub tables: TableTally,
}

/// The file written as `d` (through the library's saving), `original` told.
fn put_local(local: &dyn LocalDoc, original: &mut Option<Vec<u8>>, d: &Document, kind: Kind) -> Result<()> {
    let text = original.as_deref().map(String::from_utf8_lossy).unwrap_or_default();
    let bytes = merge_file::write_doc(d, &text, kind);
    local.write(bytes.as_bytes())?;
    *original = Some(bytes.into_bytes());
    Ok(())
}

/// The boards' own round, once the document's is done: what came from Feishu's whiteboards
/// written here too.
#[allow(clippy::too_many_arguments)]
fn boards_round(local: &dyn LocalDoc, original: &mut Option<Vec<u8>>, kind: Kind, doc: &Document, tokens: &HashMap<usize, String>, st: &mut DocState, o: &DocOptions, out: &mut DocOutcome) -> Result<()> {
    let Some(bs) = o.boards else { return Ok(()) };
    let mut d = doc.clone();
    if sync_boards(bs, &mut d, tokens, st, o, out)? {
        put_local(local, original, &d, kind)?;
        out.wrote = true;
        if st.local.is_some() { st.local = Some(serialize(&d)) }
    }
    Ok(())
}

/// A page's file as a document. A Markdown file holds no title: its name is its title (as the
/// node's was made), so a round never takes the missing title for one cleared here and sends
/// Feishu an empty one (99992402); a title changed there comes as the node's rename.
fn read_local(bytes: &[u8], kind: Kind, path: &str) -> Result<Document> {
    let mut d = merge_file::parse_doc(bytes, kind).ok_or_else(|| Error::Local("不是能同步的文档".into()))?;
    if kind == Kind::Markdown && d.title.plain_text().is_empty() {
        let name = path.rsplit('/').next().unwrap_or(path);
        d.title = RichText::plain(name.rsplit_once('.').map_or(name, |(stem, _)| stem));
    }
    Ok(d)
}

/// A base where there is none (§4.6: a node another device linked, met here for the first
/// time): what both versions already hold, in Feishu's order. Feishu's comes lifted against the
/// local file, so blocks the same under the lens are the same here; a container both have
/// stands in with what both have inside it. So the merge keeps a block both have once, and
/// only what really differs twice (nothing is lost). The title and the rest are Feishu's: the
/// local file's win where they differ.
fn common_base(ours: &Document, theirs: &Document) -> Document {
    fn common(ours: &[Block], theirs: &[Block]) -> Vec<Block> {
        let mut left: Vec<Option<&Block>> = ours.iter().map(Some).collect();
        let mut out = vec![];
        for b in theirs {
            let k = merge::key(b);
            if let Some(slot) = left.iter_mut().find(|o| o.is_some_and(|o| merge::key(o) == k)) { *slot = None; out.push(b.clone()); continue }
            if b.children.is_empty() { continue }
            let h = merge::head(b);
            if let Some(slot) = left.iter_mut().find(|o| o.is_some_and(|o| !o.children.is_empty() && merge::head(o) == h)) {
                let Some(o) = slot.take() else { continue };
                out.push(Block { children: common(&o.children, &b.children), ..b.clone() });
            }
        }
        out
    }
    Document { blocks: common(&ours.blocks, &theirs.blocks), ..theirs.clone() }
}

/// Nothing but empty paragraphs: a document just made.
fn blank(d: &Document) -> bool { d.blocks.iter().all(|b| matches!(b.kind, BlockKind::Text) && b.text.is_empty() && b.children.is_empty()) }

/// The record of conflicts as holds: where the merged file kept ours.
fn holds(merged: &Document, theirs: &Document, places: &[Conflict]) -> Vec<Held> {
    places.iter().filter_map(|p| match p {
        Conflict::Blocks { parent, start, len, theirs: t } => {
            let list = siblings(&merged.blocks, parent)?;
            let ours = list.get(*start..*start + *len)?;
            // Ours removed what theirs changed: found by the block before and the parent.
            let (after, up) = if ours.is_empty() {
                let up = if parent.is_empty() { None } else { Some(merge::head(block_at(&merged.blocks, parent)?)) };
                (start.checked_sub(1).and_then(|i| list.get(i)).map(merge::key), up)
            } else { (None, None) };
            Some(Held { ours: blocks_xml(ours), theirs: blocks_xml(t), head: false, after, parent: up })
        }
        Conflict::Title | Conflict::Icon | Conflict::Cover => Some(Held { ours: head_line(merged), theirs: head_line(theirs), head: true, ..Default::default() }),
        Conflict::Props => None,
    }).collect()
}

fn block_at<'a>(blocks: &'a [Block], path: &[usize]) -> Option<&'a Block> {
    let (first, rest) = path.split_first()?;
    let b = blocks.get(*first)?;
    if rest.is_empty() { Some(b) } else { block_at(&b.children, rest) }
}

/// Puts `with` back where ours removed it: after the block written `after` (none: first) among
/// the children of the block whose own content is `parent` (none: these blocks).
fn put_back(blocks: &mut Vec<Block>, parent: Option<&str>, after: Option<&str>, with: &[Block]) -> bool {
    if parent.is_none() {
        let at = match after { None => Some(0), Some(a) => blocks.iter().position(|b| merge::key(b) == a).map(|i| i + 1) };
        if let Some(at) = at { blocks.splice(at..at, with.iter().cloned()); return true }
        return false;
    }
    for b in blocks.iter_mut() {
        if parent == Some(merge::head(b).as_str()) && put_back(&mut b.children, None, after, with) { return true }
        if put_back(&mut b.children, parent, after, with) { return true }
    }
    false
}

fn siblings<'a>(blocks: &'a [Block], parent: &[usize]) -> Option<&'a [Block]> {
    match parent.split_first() { None => Some(blocks), Some((&i, rest)) => siblings(&blocks.get(i)?.children, rest) }
}

/// Finds a run of siblings written as `xml` and puts `with` in its place.
fn swap(blocks: &mut Vec<Block>, xml: &str, with: &[Block]) -> bool {
    let keys: Vec<String> = blocks.iter().map(|b| blocks_xml(std::slice::from_ref(b))).collect();
    for s in 0..blocks.len() {
        let mut acc = String::new();
        for e in s..blocks.len() {
            acc.push_str(&keys[e]);
            if acc.len() > xml.len() || !xml.starts_with(&acc) { break }
            if acc == xml { blocks.splice(s..=e, with.iter().cloned()); return true }
        }
    }
    blocks.iter_mut().any(|b| swap(&mut b.children, xml, with))
}

/// What goes to Feishu of `merged`: held blocks as Feishu has them. Holds whose blocks the
/// file no longer has are let go.
fn hold_back(merged: &Document, held: &mut Vec<Held>) -> Document {
    let mut d = merged.clone();
    held.retain(|h| {
        if h.head {
            if head_line(&d) != h.ours { return false }
            let Ok(t) = parse(&h.theirs) else { return false };
            (d.title, d.icon, d.cover) = (t.title, t.icon, t.cover);
            return true;
        }
        let Ok(t) = parse_blocks(&h.theirs) else { return false };
        let t = if h.theirs.trim().is_empty() { vec![] } else { t };
        if h.ours.is_empty() { return put_back(&mut d.blocks, h.parent.as_deref(), h.after.as_deref(), &t) }
        swap(&mut d.blocks, &h.ours, &t)
    });
    if d.blocks.is_empty() { d.blocks.push(Block::text("")) }
    d
}

/// A write that went out without an answer (a crash, a lost reply). Feishu unchanged since:
/// sent again, with its token. Changed: did it land? It did if Feishu's document already holds
/// all it changed (the docs_ai client can't tell a repeat token after a restart). Landed, the
/// base becomes what the write made, so a merge doesn't take its blocks for another's; not
/// landed, the merge after takes it from there.
fn replay(feishu: &dyn FeishuDoc, keep: &dyn Keep, st: &mut DocState) -> Result<()> {
    let Some(p) = st.pending.clone() else { return Ok(()) };
    let ops: Vec<Op> = p.ops.iter().map(Op::from).collect();
    // Uploads it would have made stay empty blocks: the next merge sends their files again.
    let made = read_tagged(&p.theirs).ok().and_then(|t| { let mut l = Live::new(t); let mut n = 0; l.apply(&ops, &mut || { n += 1; format!("~{n}") }).ok()?; l.empty_uploads(); Some(l) });
    let sent = if feishu.revision(&st.doc)? == p.base {
        match feishu.apply(&st.doc, p.base, &ops, &p.token) { Ok(a) => Some(a.revision), Err(Error::Rejected) => None, Err(e) => return Err(e) }
    } else { None };
    let assets = st.base.as_ref().map(|b| b.assets.clone()).unwrap_or_default();
    match (sent, made) {
        // a first write that broke off: the next round sends the file again over what landed
        _ if st.fresh => {}
        (Some(revision), Some(m)) => st.base = Some(Base { revision, xml: m.xml(), assets }),
        (None, Some(m)) => {
            let now = read_tagged(&feishu.fetch(&st.doc)?.xml)?.doc;
            let (then, mine) = (read_tagged(&p.theirs)?.doc, m.tagged().doc);
            // An older revision than Feishu's: the next merge takes in what came since.
            if landed(&then, &mine, &now) { st.base = Some(Base { revision: p.base, xml: m.xml(), assets }) }
        }
        _ => {}
    }
    st.pending = None;
    keep.save_doc(st)
}

/// Every block's content, at every depth, counted.
fn keys(d: &Document) -> BTreeMap<String, usize> {
    fn walk(bs: &[Block], out: &mut BTreeMap<String, usize>) { for b in bs { *out.entry(merge::key(b)).or_default() += 1; walk(&b.children, out) } }
    let mut out = BTreeMap::new();
    walk(&d.blocks, &mut out);
    out
}

/// Whether `now` holds the write that made `mine` of `then`: most blocks it made are there and
/// most it took away are gone (others may have edited some since). A write that only moved
/// blocks or set attributes counts as not landed; sending it again changes nothing.
fn landed(then: &Document, mine: &Document, now: &Document) -> bool {
    let (t, m, n) = (keys(then), keys(mine), keys(now));
    let (mut yes, mut all) = (0, 0);
    for (k, &c) in &m { let add = c.saturating_sub(t.get(k).copied().unwrap_or(0)); all += add; yes += add.min(n.get(k).copied().unwrap_or(0).saturating_sub(t.get(k).copied().unwrap_or(0).min(c))) }
    for (k, &c) in &t { let gone = c.saturating_sub(m.get(k).copied().unwrap_or(0)); all += gone; yes += gone.min(c.saturating_sub(n.get(k).copied().unwrap_or(0))) }
    all > 0 && yes * 2 > all
}

/// One sync of a document with Feishu's `doc` (§6.1). The state is `keep`'s, saved as it goes
/// (before every write to Feishu); an error leaves it so the next round carries on.
pub fn sync_doc(feishu: &dyn FeishuDoc, local: &dyn LocalDoc, keep: &dyn Keep, doc: &str, o: &DocOptions) -> Result<DocOutcome> {
    sync_doc_in(feishu, local, keep, doc, o, &Default::default())
}

/// [`sync_doc`], the apps of `done` synced already this round.
fn sync_doc_in(feishu: &dyn FeishuDoc, local: &dyn LocalDoc, keep: &dyn Keep, doc: &str, o: &DocOptions, done: &tables::Done) -> Result<DocOutcome> {
    let mut st = keep.doc(doc)?;
    let mut out = DocOutcome::default();
    replay(feishu, keep, &mut st)?;
    let mut table = st.base.as_ref().map(|b| b.assets.clone()).unwrap_or_default();
    let kind = Kind::of_name(o.path);
    let mut original = local.read()?;
    let mut ours = original.as_deref().map(|b| read_local(b, kind, o.path)).transpose()?;
    // Each local board and its whiteboard, for this round (new boards get theirs when pushed).
    let mut tokens = ours.as_ref().map(|d| pair_boards(d, &st.boards)).unwrap_or_default();
    // Its 数据表 synced with their apps, those new to Feishu embedded.
    let local_assets = o.assets.map(|a| a.local);
    let mut dt = tables::DocTables::default();
    if let Some(ts) = &o.tables {
        let (d, embedded) = tables::prepare(ts, local_assets, doc, ours.as_ref(), &mut st, done, &mut out.tables, &mut out.warnings)?;
        dt = d;
        if embedded { keep.save_doc(&st)? }
    }
    // (Unless a mention or link the last push couldn't point at Feishu now can.)
    let remap = o.pages.is_some_and(|m| st.unmapped.iter().any(|u| m.would_map(o.path, u)));
    if let (Some(b), Some(d)) = (&st.base, &ours) && !remap && st.local.as_deref() == Some(serialize(d).as_str()) && feishu.revision(doc)? == b.revision {
        if let Some(c) = st.found.take() { out.conflict = Some(c) }
        // The document as it was; its whiteboards change on their own.
        let r = boards_round(local, &mut original, kind, d, &tokens, &mut st, o, &mut out);
        keep.save_doc(&st)?;
        r?;
        return Ok(out);
    }
    // Mentions and links the push couldn't point at Feishu (kept in the state: §5.2).
    let missed = std::cell::RefCell::new(BTreeSet::new());
    for _ in 0..TRIES {
        let fetched = feishu.fetch(doc)?;
        let theirs = read_tagged(&fetched.xml)?;
        // Merged with media as this library's files; pushed (and based) with Feishu's tokens.
        let mut here = theirs.doc.clone();
        localize(&mut here, &mut table, o.assets, &mut out.warnings)?;
        let base = st.base.as_ref().map(|b| read_tagged(&b.xml)).transpose()?.map(|t| { let mut d = t.doc; let _ = localize(&mut d, &mut table, None, &mut vec![]); d });
        // Feishu's versions with what it left as pushed the local originals again (§5.2), so the
        // merge sees only what was changed there.
        if o.tables.is_some() { dt.saw(&theirs.doc) }
        let mut base = {
            let env = SyncEnv { boards: o.boards.is_some().then_some(&tokens), tables: o.tables.is_some().then_some(&dt), links: o.pages.map(|map| Links { map, from: o.path, missed: &missed }) };
            if let Some(o) = &ours { here = lens::lift_with(&here, o, &env) }
            base.map(|b| match &ours { Some(o) => lens::lift_with(&b, o, &env), None => b })
        };
        // Embedded bases that aren't a local block as they are: on their files, new ones pulled.
        if let Some(ts) = &o.tables {
            tables::lift(ts, local_assets, &mut here, &mut dt, true, done, &mut out.tables, &mut out.warnings)?;
            if let Some(b) = &mut base { tables::lift(ts, local_assets, b, &mut dt, false, done, &mut out.tables, &mut out.warnings)? }
        }
        // Feishu's mentions and links that didn't lift back: the folder's pages, or addresses.
        if let Some(m) = o.pages {
            m.bring_in(o.path, &mut here);
            if let Some(b) = &mut base { m.bring_in(o.path, b) }
        }
        let (merged, places) = match (&ours, &base) {
            (None, _) => (here.clone(), vec![]),
            (Some(o), None) if st.fresh || blank(&here) => (Document { title: if o.title.is_empty() { here.title.clone() } else { o.title.clone() }, ..o.clone() }, vec![]),
            (Some(o), None) if blank(o) => (here.clone(), vec![]),
            (Some(o), b) => {
                let b = b.clone().unwrap_or_else(|| common_base(o, &here));
                match merge3(&b, o, &here) { Merge::Clean(d) => (d, vec![]), Merge::Conflicts { merged, regions } => (merged, regions) }
            }
        };
        let merged_xml = serialize(&merged);
        if ours.as_ref().map(serialize).as_deref() != Some(merged_xml.as_str()) {
            put_local(local, &mut original, &merged, kind)?;
            out.wrote = true;
        }
        if !places.is_empty() {
            let theirs_bytes = serialize(&here);
            st.found = Some(super::super::cloud::conflict::from_found(o.path, merged_xml.as_bytes(), theirs_bytes.as_bytes(), &places, FEISHU, o.now));
            for h in holds(&merged, &here, &places) {
                st.held.retain(|x| x.ours != h.ours || x.head != h.head);
                st.held.push(h);
            }
        }
        missed.borrow_mut().clear();
        let env = SyncEnv { boards: o.boards.is_some().then_some(&tokens), tables: o.tables.is_some().then_some(&dt), links: o.pages.map(|map| Links { map, from: o.path, missed: &missed }) };
        let (mut want, losses) = lens::down_with(&hold_back(&merged, &mut st.held), &env);
        if o.pages.is_some() { st.unmapped = missed.borrow().iter().cloned().collect() }
        out.losses = losses.into_iter().filter(|l| !(o.tables.is_some() && *l == lens::Loss::DataTable || o.boards.is_some() && *l == lens::Loss::Board)).collect();
        let mut ups = vec![];
        tokenize(&mut want, &table, o.assets.is_some(), &mut ups);
        settle(&theirs.doc.blocks, &mut want.blocks);
        let ops = diff(&theirs, &want);
        if ops.is_empty() {
            st.base = Some(Base { revision: fetched.revision, xml: fetched.xml, assets: table.clone() });
            st.fresh = false;
            (st.local, st.synced_at) = (Some(merged_xml), o.now);
            out.conflict = st.found.take();
            let r = boards_round(local, &mut original, kind, &merged, &tokens, &mut st, o, &mut out);
            keep.save_doc(&st)?;
            r?;
            return Ok(out);
        }
        // The journal first: the ops, their token, and what they were worked out against.
        let token = (o.token)();
        st.pending = Some(Pending { token: token.clone(), base: fetched.revision, ops: ops.iter().map(SavedOp::from).collect(), theirs: fetched.xml.clone() });
        keep.save_doc(&st)?;
        match feishu.apply(doc, fetched.revision, &ops, &token) {
            Ok(a) => {
                out.pushed += ops.len();
                out.warnings.extend(a.warnings);
                let uploads = a.uploads;
                st.pending = None;
                // The base is what our write made of what we fetched. Read back: the same (but
                // for ids), and that is the base as Feishu has it; else someone's edit came in
                // around ours (§8.2 #4), and the next round, seeing an older revision, merges it.
                let mut made = Live::new(theirs);
                let mut news = a.new_blocks.iter().flatten().cloned();
                let mut n = 0;
                made.apply(&ops, &mut || news.next().unwrap_or_else(|| { n += 1; format!("~{n}") }))?;
                // A file that didn't go: the round isn't settled, so the next one looks again.
                let sent = match o.assets { Some(a) => upload(doc, &mut made, &uploads, &ups, a, &mut table, &mut out.warnings), None => { made.empty_uploads(); true } };
                let after = feishu.fetch(doc)?;
                let after_t = read_tagged(&after.xml).ok();
                // New boards: the whiteboards Feishu made for them.
                if let Some(t) = &after_t && o.boards.is_some() { new_whiteboards(&mut made, t, &merged, &mut tokens) }
                let mut same = after_t.as_ref().is_some_and(|t| sizeless(&t.doc) == sizeless(&made.tagged().doc));
                // Feishu hosts an image put in again anew (another token, its size its own): the
                // same document but for those, and the new tokens the same files here. Else the
                // next round would take them for images changed on Feishu.
                if !same && let Some(t) = &after_t && let Some(pairs) = rehosted(&made.tagged().doc, &t.doc) {
                    for (old, new) in pairs { if let Some(path) = table.get(&old).cloned() { table.insert(new, path); } }
                    same = true;
                }
                let (revision, xml) = if same { (after.revision, after.xml) } else { (fetched.revision, made.xml()) };
                st.base = Some(Base { revision, xml, assets: table.clone() });
                st.fresh = false;
                (st.local, st.synced_at) = (sent.then_some(merged_xml), o.now);
                out.conflict = st.found.take();
                let r = boards_round(local, &mut original, kind, &merged, &tokens, &mut st, o, &mut out);
                keep.save_doc(&st)?;
                r?;
                return Ok(out);
            }
            Err(Error::Rejected) => {
                st.pending = None;
                keep.save_doc(&st)?;
                ours = Some(merged);
            }
            Err(e) => return Err(e),
        }
    }
    out.busy = true;
    out.conflict = st.found.take();
    keep.save_doc(&st)?;
    Ok(out)
}

/// The person picked on a conflict bar: what was held back of the document goes as the file now has it.
pub fn release(keep: &dyn Keep, doc: &str) -> Result<()> {
    let mut st = keep.doc(doc)?;
    if st.held.is_empty() { return Ok(()) }
    st.held.clear();
    st.local = None;
    keep.save_doc(&st)
}

// ------------------------------------------------------------ a tree

/// A page of the connected folder: a document, or a folder (a node on Feishu too, §6.2).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    /// The same across renames and moves (the metadata's item id).
    pub id: String,
    /// The parent page's id; "" = the connected folder itself.
    pub parent: String,
    pub title: String,
    /// Its path in the folder, for conflict records.
    pub path: String,
    /// Changes whenever its own document does (modification time, or a hash); 0 for a folder without one.
    pub modified: u128,
    /// Feishu's node for it, from the metadata (any device's).
    pub link: Option<PageLink>,
    /// It first appeared on this device: only this device makes its node (§4.6).
    pub mine: bool,
    /// A read-only entry for a node Quiet doesn't sync (a sheet, a mind map …).
    pub external: bool,
    /// A 数据表 file (this its path): a 多维表格 node on Feishu, synced through `table_sync`.
    pub table: Option<std::path::PathBuf>,
}

/// The connected folder, as tree sync sees it. The desktop's goes through the store (L5):
/// new pages named as `layout::file_name_for` names them, so two devices pulling the same new
/// node make the same file and their copies come together; moves through `Store::relocate`.
pub trait Pages {
    /// Every page, parents before their children.
    fn list(&self) -> Result<Vec<Page>>;
    /// A page's own document; None: a folder without one.
    fn read(&self, id: &str) -> Result<Option<Vec<u8>>>;
    fn write(&self, id: &str, bytes: &[u8]) -> Result<()>;
    /// A new page `title` under `parent` ("" = the top) with `bytes` as its document; its id.
    fn create(&self, parent: &str, title: &str, bytes: &[u8]) -> Result<String>;
    /// A read-only entry for a node Quiet doesn't sync, opening `url` on Feishu; its id.
    fn create_external(&self, parent: &str, title: &str, kind: &NodeKind, url: &str) -> Result<String>;
    /// A folder `title` under `parent` for a drive folder on Feishu; its id. By default a page
    /// with an empty document (its children become its sub-pages).
    fn create_folder(&self, parent: &str, title: &str) -> Result<String> { self.create(parent, title, format!("<title>{}</title>", crate::docxml::esc_attr(title)).as_bytes()) }
    /// A new table page `title` under `parent` holding `base`: its id and file. None: this folder
    /// keeps no table pages (a 多维表格 node is then a read-only entry).
    fn create_table(&self, _parent: &str, _title: &str, _base: &crate::table::Base) -> Result<Option<(String, std::path::PathBuf)>> { Ok(None) }
    fn rename(&self, id: &str, title: &str) -> Result<()>;
    fn move_to(&self, id: &str, parent: &str) -> Result<()>;
    /// Into Quiet's trash, marked 已在飞书删除 (its children have gone elsewhere first).
    fn trash(&self, id: &str) -> Result<()>;
    /// The page's link in the metadata, shared with the other devices.
    fn set_link(&self, id: &str, link: Option<&PageLink>) -> Result<()>;
}

struct PageDoc<'a> { pages: &'a dyn Pages, id: String }

impl LocalDoc for PageDoc<'_> {
    fn read(&self) -> Result<Option<Vec<u8>>> { self.pages.read(&self.id) }
    fn write(&self, bytes: &[u8]) -> Result<()> { self.pages.write(&self.id, bytes) }
}

pub struct TreeOptions<'a> {
    pub now: u64,
    pub token: &'a dyn Fn() -> String,
    /// Documents done of all to look at, as it goes.
    pub progress: &'a dyn Fn(u64, u64),
    /// 「也在飞书删除」: a page removed here deletes its node instead of moving it to the trash node.
    pub delete_on_feishu: bool,
    /// Images and attachments as files (§6.4).
    pub assets: Option<Assets<'a>>,
    /// Boards as Feishu whiteboards (L6).
    pub boards: Option<BoardSync<'a>>,
    /// 数据表 as 多维表格 (L7): table pages as nodes, embedded ones in documents.
    pub tables: Option<TableSync<'a>>,
    /// Feishu's web address for the folder (`https://x.feishu.cn`, [`web_of`] the connection's):
    /// @文档 and links between its pages as Feishu's mentions and addresses (§5.2); None: as text.
    pub web: Option<&'a str>,
}

/// What [`sync_tree`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TreeOutcome {
    /// Pages made here for new nodes, and nodes made on Feishu for new pages.
    pub pulled: usize,
    pub pushed: usize,
    pub renamed: usize,
    pub moved: usize,
    /// Pages put in Quiet's trash (removed on Feishu), and nodes moved into the trash node.
    pub trashed_here: usize,
    pub trashed_there: usize,
    /// Documents whose contents changed on either side.
    pub docs: usize,
    pub conflicts: Vec<super::super::cloud::conflict::Conflict>,
    /// Left for the next round: a page whose node another device makes, a parent not across yet.
    pub waiting: usize,
    /// Pages Feishu wouldn't take or give, with why.
    pub failed: Vec<(String, String)>,
    /// The 数据表, table pages and embedded ones.
    pub tables: TableTally,
    /// What Feishu kept out, each once.
    pub warnings: Vec<String>,
}

/// Fails the round (the network, the sign-in, the rate limit); anything else fails one page.
fn fatal(e: &Error) -> bool { matches!(e, Error::Offline(_) | Error::Auth(_) | Error::RateLimited { .. } | Error::Upgrade | Error::Local(_)) }

/// Every node under `root`, parents before children, leaving out the trash node and all in it.
fn listing(tree: &dyn FeishuTree, root: &Parent, trash: &mut Option<String>) -> Result<Vec<Node>> {
    let mut out: Vec<Node> = vec![];
    let mut queue = vec![String::new()];
    while let Some(p) = queue.pop() {
        for n in tree.children(root, &p)? {
            if p.is_empty() && trash.is_none() && n.title == TRASH_TITLE { *trash = Some(n.token.clone()) }
            if trash.as_deref() == Some(n.token.as_str()) { continue }
            if n.has_child { queue.insert(0, n.token.clone()) }
            out.push(n);
        }
    }
    Ok(out)
}

fn link_of(n: &Node) -> PageLink { PageLink { node: n.token.clone(), obj: n.obj.clone(), url: n.url.clone() } }

/// Synced as a document (the others are link entries).
fn is_doc(k: &NodeKind) -> bool { matches!(k, NodeKind::Docx) }

/// One sync of a folder with a node tree (§6.2), then of each document that changed on either
/// side. The node map is saved as it goes; an error that stops the round leaves the rest for the next.
pub fn sync_tree(tree: &dyn FeishuTree, docs: &dyn FeishuDoc, pages: &dyn Pages, dir: &StateDir, root: &Parent, o: &TreeOptions) -> Result<TreeOutcome> {
    let mut st = dir.tree()?;
    let mut out = TreeOutcome::default();
    let r = run_tree(tree, docs, pages, dir, root, o, &mut st, &mut out);
    st.synced_at = if r.is_ok() { o.now } else { st.synced_at };
    dir.save_tree(&st)?;
    r.map(|_| out)
}

#[allow(clippy::too_many_arguments)]
fn run_tree(tree: &dyn FeishuTree, docs: &dyn FeishuDoc, pages: &dyn Pages, dir: &StateDir, root: &Parent, o: &TreeOptions, st: &mut TreeState, out: &mut TreeOutcome) -> Result<()> {
    let remote = listing(tree, root, &mut st.trash)?;
    let by_token: HashMap<String, Node> = remote.iter().map(|n| (n.token.clone(), n.clone())).collect();
    let mut local = pages.list()?;
    // token → page id, as linked now (updated as pages and nodes are made).
    let mut linked: HashMap<String, String> = local.iter().filter_map(|p| Some((p.link.as_ref()?.node.clone(), p.id.clone()))).filter(|(t, _)| !t.is_empty()).collect();
    let page = |local: &[Page], id: &str| local.iter().find(|p| p.id == id).cloned();
    let parent_token = |linked: &HashMap<String, String>, page_parent: &str| -> Option<String> {
        if page_parent.is_empty() { return Some(String::new()) }
        linked.iter().find(|(_, p)| p.as_str() == page_parent).map(|(t, _)| t.clone())
    };
    let parent_page = |linked: &HashMap<String, String>, node_parent: &str| -> Option<String> { if node_parent.is_empty() { Some(String::new()) } else { linked.get(node_parent).cloned() } };
    let mut touched: BTreeSet<String> = BTreeSet::new();
    // Apps synced this round (a 数据表 shown in several documents goes round once).
    let round = Round::default();
    let done = &round.done;
    let assets = o.assets.map(|a| a.local);
    // Nodes made on either side this round: up to date already.
    let mut made_now: BTreeSet<String> = BTreeSet::new();

    // Progress over the three steps: a first sync is all step 1 (§6.3: 首次连接 shows it).
    let fresh = remote.iter().filter(|n| !st.nodes.contains_key(&n.token)).count() as u64;
    let unlinked = local.iter().filter(|p| p.link.is_none()).count() as u64;
    let all = fresh + unlinked + st.nodes.len() as u64;
    let mut step = 0u64;

    // 1. New on Feishu: pages here, parents first.
    let mut pulling = dir.pulling()?;
    for n in &remote {
        if st.nodes.contains_key(&n.token) { continue }
        (o.progress)(step, all);
        step += 1;
        // Stopped last time between making its page and linking it: that page, taken back.
        if !linked.contains_key(&n.token) && let Some((pp, title)) = pulling.remove(&n.token)
            && let Some(p) = local.iter_mut().find(|p| p.link.is_none() && p.parent == pp && p.title == title) {
            pages.set_link(&p.id, Some(&link_of(n)))?;
            p.link = Some(link_of(n));
            linked.insert(n.token.clone(), p.id.clone());
        }
        // Linked by another device that made or pulled it: taken on with Feishu's name and
        // place, and its contents merged (no base: what differs, both kept).
        if let Some(p) = linked.get(&n.token).and_then(|id| page(&local, id)) {
            let pp = parent_token(&linked, &p.parent).unwrap_or_default();
            st.nodes.insert(n.token.clone(), NodeBase { obj: n.obj.clone(), kind: n.kind.clone(), title: p.title.clone(), parent: pp, edited: 0, page: p.id.clone(), page_parent: p.parent.clone(), page_title: p.title.clone(), modified: p.modified });
            continue;
        }
        let Some(parent) = parent_page(&linked, &n.parent) else { out.waiting += 1; continue };
        pulling.insert(n.token.clone(), (parent.clone(), n.title.clone()));
        dir.save_pulling(&pulling)?;
        let made = match make_page(docs, pages, dir, n, &parent, o, &round, out) { Ok(id) => id, Err(e) if fatal(&e) => return Err(e), Err(e) => { out.failed.push((n.title.clone(), e.to_string())); continue } };
        pages.set_link(&made, Some(&link_of(n)))?;
        pulling.remove(&n.token);
        dir.save_pulling(&pulling)?;
        linked.insert(n.token.clone(), made.clone());
        st.nodes.insert(n.token.clone(), NodeBase { obj: n.obj.clone(), kind: n.kind.clone(), title: n.title.clone(), parent: n.parent.clone(), edited: n.edited, page: made.clone(), page_parent: parent, page_title: n.title.clone(), modified: 0 });
        touched.insert(made);
        made_now.insert(n.token.clone());
        out.pulled += 1;
        dir.save_tree(st)?;
    }

    dir.save_pulling(&pulling)?;

    // Mentions and links in what came down: the folder's pages once all have come (below).
    let pulled_now: Vec<String> = made_now.iter().filter(|t| by_token.get(*t).is_some_and(|n| is_doc(&n.kind))).cloned().collect();
    round.remap(o, pages, dir)?;

    // 2. New here: nodes on Feishu, made only by the device the page first appeared on.
    let mut i = 0;
    while i < local.len() {
        let p = local[i].clone();
        i += 1;
        if p.link.is_none() { (o.progress)(step.min(all), all); step += 1 }
        if p.external || p.table.is_some() && o.tables.is_none() || p.link.as_ref().is_some_and(|l| !l.node.is_empty() && (by_token.contains_key(&l.node) || st.nodes.contains_key(&l.node))) { continue }
        if !p.mine { out.waiting += 1; continue }
        let Some(parent) = parent_token(&linked, &p.parent) else { out.waiting += 1; continue };
        match push_new(tree, docs, pages, dir, root, &p, &parent, o, &round, out) {
            Ok((node, outcome)) => {
                linked.insert(node.token.clone(), p.id.clone());
                if let Some(c) = outcome.conflict { out.conflicts.push(c) }
                st.nodes.insert(node.token.clone(), NodeBase { obj: node.obj.clone(), kind: node.kind.clone(), title: node.title.clone(), parent: parent.clone(), edited: node.edited, page: p.id.clone(), page_parent: p.parent.clone(), page_title: p.title.clone(), modified: p.modified });
                touched.insert(p.id.clone());
                made_now.insert(node.token.clone());
                out.pushed += 1;
                dir.save_tree(st)?;
            }
            Err(e) if fatal(&e) => return Err(e),
            Err(e) => out.failed.push((p.path.clone(), e.to_string())),
        }
    }

    // Now every page made this round has its node: what came down points at the folder's pages,
    // and what went up and named a page that had none goes again.
    round.remap(o, pages, dir)?;
    if let Some(map) = round.map() {
        local = pages.list()?;
        for t in &made_now {
            let Some(id) = linked.get(t) else { continue };
            let Some(p) = page(&local, id) else { continue };
            let Some(b) = st.nodes.get(t).cloned() else { continue };
            if pulled_now.contains(t) {
                if relink(pages, dir, &map, &p, &b.obj)? { touched.insert(p.id.clone()); }
            } else if is_doc(&b.kind) && p.table.is_none() && dir.doc(&b.obj).is_ok_and(|d| d.unmapped.iter().any(|u| map.would_map(&p.path, u))) {
                match sync_page(docs, pages, dir, &b.obj, &p, o, &round) {
                    Ok(d) => { if d.wrote { touched.insert(p.id.clone()); } add_tally(&mut out.tables, d.tables); out.warnings.extend(d.warnings) }
                    Err(e) if fatal(&e) => { dir.save_tree(st)?; return Err(e) }
                    Err(e) => out.failed.push((p.path.clone(), e.to_string())),
                }
            }
        }
    }

    // 3. On both sides: names and places, then removals, then contents.
    let tokens: Vec<String> = st.nodes.keys().filter(|t| !made_now.contains(*t)).cloned().collect();
    let mut gone_here: Vec<String> = vec![];
    let mut gone_there: Vec<String> = vec![];
    let (first, total) = (step.min(all), (step + tokens.len() as u64).max(all));
    for (k, t) in tokens.iter().enumerate() {
        (o.progress)(first + k as u64, total);
        let Some(b) = st.nodes.get(t).cloned() else { continue };
        let (r, pid) = (by_token.get(t), linked.get(t).cloned());
        let p = pid.as_deref().and_then(|id| page(&local, id));
        match (r, p) {
            (Some(r), Some(p)) => {
                let mut nb = b.clone();
                // Names: the side that changed it; both: this one.
                // (One Feishu won't rename, as a base in a drive folder: that page fails, not the
                // round, and its name stays apart until either side renames it again.)
                let mut apart = None;
                if p.title != b.page_title {
                    match if r.title != p.title { tree.rename(root, r, &p.title).map(|_| out.renamed += 1) } else { Ok(()) } {
                        Ok(()) => nb.title = p.title.clone(),
                        Err(e) if fatal(&e) => { dir.save_tree(st)?; return Err(e) }
                        Err(e) => { out.failed.push((p.path.clone(), e.to_string())); apart = Some(p.title.clone()) }
                    }
                }
                else if r.title != b.title { pages.rename(&p.id, &r.title)?; out.renamed += 1; nb.title = r.title.clone(); touched.insert(p.id.clone()); }
                nb.page_title = apart.unwrap_or_else(|| nb.title.clone());
                // Places.
                let lp = parent_token(&linked, &p.parent);
                if p.parent != b.page_parent && let Some(lp) = lp {
                    if lp != r.parent { tree.move_to(root, r, &lp)?; out.moved += 1 }
                    (nb.parent, nb.page_parent) = (lp, p.parent.clone());
                } else if r.parent != b.parent && let Some(pp) = parent_page(&linked, &r.parent) {
                    if pp != p.parent { pages.move_to(&p.id, &pp)?; out.moved += 1; touched.insert(p.id.clone()); }
                    (nb.parent, nb.page_parent) = (r.parent.clone(), pp);
                }
                nb.edited = r.edited;
                // A whiteboard's edits leave its document's time as it was: a page with boards
                // goes every round (a revision read, and each board's nodes).
                let changed = r.edited != b.edited || p.modified != b.modified || o.boards.is_some() && dir.doc(&r.obj).is_ok_and(|d| !d.boards.is_empty())
                    // a mention or link the last push couldn't point at Feishu now can
                    || round.map().is_some_and(|m| dir.doc(&r.obj).is_ok_and(|d| d.unmapped.iter().any(|u| m.would_map(&p.path, u))));
                if is_doc(&r.kind) && !p.external && p.table.is_none() && changed {
                    match sync_page(docs, pages, dir, &r.obj, &p, o, &round) {
                        Ok(d) => {
                            if d.wrote || d.pushed > 0 { out.docs += 1; touched.insert(p.id.clone()); }
                            if let Some(c) = d.conflict { out.conflicts.push(c) }
                            add_tally(&mut out.tables, d.tables);
                            out.warnings.extend(d.warnings);
                        }
                        Err(e) if fatal(&e) => { dir.save_tree(st)?; return Err(e) }
                        Err(e) => out.failed.push((p.path.clone(), e.to_string())),
                    }
                } else if r.kind == NodeKind::Bitable && let (Some(path), Some(ts)) = (&p.table, &o.tables) {
                    // Every round: a record's edit may leave the node's time as it was, and an app
                    // whose tables didn't change costs one read.
                    match tables::sync_app(ts, assets, path, &r.obj, done, &mut out.tables) {
                        Ok(c) => if c { out.docs += 1; touched.insert(p.id.clone()); },
                        Err(e) if fatal(&e) => { dir.save_tree(st)?; return Err(e) }
                        Err(e) => out.failed.push((p.path.clone(), e.to_string())),
                    }
                }
                nb.modified = p.modified;
                st.nodes.insert(t.clone(), nb);
                dir.save_tree(st)?;
            }
            (Some(_), None) => gone_here.push(t.clone()),
            (None, Some(_)) => gone_there.push(t.clone()),
            (None, None) => { st.nodes.remove(t); dir.forget_doc(&b.obj)?; }
        }
    }

    (o.progress)(total, total);

    // Removed on Feishu: into Quiet's trash, unless changed here since (then it goes back up).
    for t in &gone_there {
        let Some(b) = st.nodes.get(t).cloned() else { continue };
        let Some(p) = linked.get(t).and_then(|id| page(&local, id)) else { continue };
        if p.modified != b.modified && !p.external && (p.table.is_none() || o.tables.is_some()) {
            let parent = parent_token(&linked, &p.parent).unwrap_or_default();
            dir.forget_doc(&b.obj)?;
            st.nodes.remove(t);
            match push_new(tree, docs, pages, dir, root, &p, &parent, o, &round, out) {
                Ok((node, _)) => {
                    linked.remove(t);
                    linked.insert(node.token.clone(), p.id.clone());
                    st.nodes.insert(node.token.clone(), NodeBase { obj: node.obj.clone(), kind: node.kind.clone(), title: node.title.clone(), parent, edited: node.edited, page: p.id.clone(), page_parent: p.parent.clone(), page_title: p.title.clone(), modified: p.modified });
                    out.pushed += 1;
                }
                Err(e) if fatal(&e) => { dir.save_tree(st)?; return Err(e) }
                Err(e) => out.failed.push((p.path.clone(), e.to_string())),
            }
        } else {
            pages.set_link(&p.id, None)?;
            pages.trash(&p.id)?;
            linked.remove(t);
            st.nodes.remove(t);
            dir.forget_doc(&b.obj)?;
            out.trashed_here += 1;
        }
        dir.save_tree(st)?;
    }

    // Removed here: the node into the trash node (or deleted), unless changed on Feishu since
    // (then it comes back here). A node whose parent goes too goes with it.
    // A node's time moves with this device's own writes too (a rename, a push, made last round),
    // so a moved time with the title as left and the document at the revision of its base is
    // still unchanged there.
    let unchanged = |r: &Node, b: &NodeBase| r.edited == b.edited || r.title == b.title && r.kind == NodeKind::Folder || r.title == b.title && is_doc(&r.kind)
        && dir.doc(&b.obj).ok().and_then(|d| d.base).zip(docs.revision(&r.obj).ok()).is_some_and(|(base, rev)| base.revision == rev);
    let leaving: BTreeSet<String> = gone_here.iter().filter(|t| by_token.get(*t).zip(st.nodes.get(*t)).is_some_and(|(r, b)| unchanged(r, b))).cloned().collect();
    let staying = |mut p: String| { while leaving.contains(&p) { p = by_token.get(&p).map(|n| n.parent.clone()).unwrap_or_default() } p };
    let mut order: Vec<&String> = gone_here.iter().filter(|t| !leaving.contains(*t)).collect();
    order.extend(gone_here.iter().filter(|t| leaving.contains(*t)));
    for t in order {
        let (Some(b), Some(r)) = (st.nodes.get(t).cloned(), by_token.get(t)) else { continue };
        if leaving.contains(t) {
            if !leaving.contains(&r.parent) {
                if o.delete_on_feishu { delete_down(tree, root, r, &leaving, &staying(r.parent.clone()))? }
                else {
                    let bin = match &st.trash { Some(t) => t.clone(), None => { let n = tree.make_folder(root, "", TRASH_TITLE)?; st.trash = Some(n.token.clone()); n.token } };
                    tree.move_to(root, r, &bin)?;
                }
                out.trashed_there += 1;
            }
            st.nodes.remove(t);
            dir.forget_doc(&b.obj)?;
        } else {
            // Its parent leaves: it stays, a level up.
            let up = staying(r.parent.clone());
            if up != r.parent { tree.move_to(root, r, &up)? }
            let parent = parent_page(&linked, &up).unwrap_or_default();
            dir.forget_doc(&b.obj)?;
            let made = make_page(docs, pages, dir, r, &parent, o, &round, out)?;
            pages.set_link(&made, Some(&link_of(r)))?;
            linked.insert(t.clone(), made.clone());
            st.nodes.insert(t.clone(), NodeBase { obj: r.obj.clone(), kind: r.kind.clone(), title: r.title.clone(), parent: up, edited: r.edited, page: made.clone(), page_parent: parent, page_title: r.title.clone(), modified: 0 });
            touched.insert(made);
            out.pulled += 1;
        }
        dir.save_tree(st)?;
    }

    // The embedded bases no document took round.
    if let Some(ts) = &o.tables { tables::sync_rest(ts, assets, done, &mut out.tables, &mut out.warnings)? }

    // What this round changed here, as the folder now has it: not taken for the person's edits next round.
    if !touched.is_empty() {
        local = pages.list()?;
        for b in st.nodes.values_mut() {
            if !touched.contains(&b.page) { continue }
            if let Some(p) = page(&local, &b.page) { (b.modified, b.page_title, b.page_parent) = (p.modified, p.title.clone(), p.parent.clone()) }
        }
    }
    Ok(())
}

/// What a tree's round shares among its pages: the apps synced, the folder's pages for mentions.
#[derive(Default)]
struct Round<'a> { done: tables::Done, map: std::cell::RefCell<Option<std::rc::Rc<PageMap<'a>>>> }

impl<'a> Round<'a> {
    fn map(&self) -> Option<std::rc::Rc<PageMap<'a>>> { self.map.borrow().clone() }
    /// The folder's pages as they are now.
    fn remap(&self, o: &TreeOptions, pages: &dyn Pages, dir: &'a StateDir) -> Result<()> {
        let Some(web) = o.web else { return Ok(()) };
        *self.map.borrow_mut() = Some(std::rc::Rc::new(PageMap::of(&pages.list()?, web, Some(dir))));
        Ok(())
    }
}

fn add_tally(t: &mut TableTally, d: TableTally) { t.synced += d.synced; t.conflicts += d.conflicts; t.losses.extend(d.losses) }

fn sync_page(docs: &dyn FeishuDoc, pages: &dyn Pages, dir: &StateDir, obj: &str, p: &Page, o: &TreeOptions, round: &Round) -> Result<DocOutcome> {
    let map = round.map();
    let path = if p.path.is_empty() { format!("{}.xml", p.title) } else { p.path.clone() };
    sync_doc_in(docs, &PageDoc { pages, id: p.id.clone() }, dir, obj, &DocOptions { path: &path, now: o.now, token: o.token, assets: o.assets, boards: o.boards, tables: o.tables, pages: map.as_deref() }, &round.done)
}

/// A page that came down this round with its mentions and links pointing at the folder's pages
/// (all here now) and Feishu's documents elsewhere; whether it changed.
fn relink(pages: &dyn Pages, dir: &StateDir, map: &PageMap, p: &Page, obj: &str) -> Result<bool> {
    let Some(bytes) = pages.read(&p.id)? else { return Ok(false) };
    let kind = Kind::of_name(&p.path);
    let Ok(mut d) = read_local(&bytes, kind, &p.path) else { return Ok(false) };
    let before = serialize(&d);
    map.bring_in(&p.path, &mut d);
    if serialize(&d) == before { return Ok(false) }
    pages.write(&p.id, merge_file::write_doc(&d, &String::from_utf8_lossy(&bytes), kind).as_bytes())?;
    let mut st = dir.doc(obj)?;
    if st.local.is_some() && let Some(now) = pages.read(&p.id)? { st.local = read_local(&now, kind, &p.path).ok().map(|d| serialize(&d)) }
    dir.save_doc(&st)?;
    Ok(true)
}

/// A page made here for Feishu's new node `n`: a document, a table page, or (what Quiet doesn't
/// sync) a link entry; its id.
#[allow(clippy::too_many_arguments)]
fn make_page(docs: &dyn FeishuDoc, pages: &dyn Pages, dir: &StateDir, n: &Node, parent: &str, o: &TreeOptions, round: &Round, out: &mut TreeOutcome) -> Result<String> {
    let done = &round.done;
    if is_doc(&n.kind) { return pull_new(docs, pages, dir, n, parent, o, round, out) }
    if n.kind == NodeKind::Folder { return pages.create_folder(parent, &n.title) }
    if n.kind == NodeKind::Bitable && let Some(ts) = &o.tables && let Some(id) = tables::pull_node(ts, o.assets.map(|a| a.local), pages, n, parent, done, &mut out.tables)? { return Ok(id) }
    pages.create_external(parent, &n.title, &n.kind, &n.url)
}

/// A page made here for Feishu's new node `n`, with its document; its id.
#[allow(clippy::too_many_arguments)]
fn pull_new(docs: &dyn FeishuDoc, pages: &dyn Pages, dir: &StateDir, n: &Node, parent: &str, o: &TreeOptions, round: &Round, out: &mut TreeOutcome) -> Result<String> {
    let done = &round.done;
    let f = docs.fetch(&n.obj)?;
    let mut d = read_tagged(&f.xml)?.doc;
    let mut assets = BTreeMap::new();
    localize(&mut d, &mut assets, o.assets, &mut vec![])?;
    if let Some(ts) = &o.tables {
        let mut dt = tables::doc_tables(ts)?;
        tables::lift(ts, o.assets.map(|a| a.local), &mut d, &mut dt, true, done, &mut out.tables, &mut out.warnings)?;
    }
    let xml = serialize(&d);
    let id = pages.create(parent, &n.title, xml.as_bytes())?;
    dir.save_doc(&DocState { doc: n.obj.clone(), base: Some(Base { revision: f.revision, xml: f.xml, assets }), local: Some(xml), synced_at: o.now, ..Default::default() })?;
    Ok(id)
}

/// A node made on Feishu for the page `p`, its link saved at once (another device then uses it),
/// and the page's document pushed into it.
#[allow(clippy::too_many_arguments)]
fn push_new(tree: &dyn FeishuTree, docs: &dyn FeishuDoc, pages: &dyn Pages, dir: &StateDir, root: &Parent, p: &Page, parent: &str, o: &TreeOptions, round: &Round, out: &mut TreeOutcome) -> Result<(Node, DocOutcome)> {
    let done = &round.done;
    if let (Some(path), Some(ts)) = (&p.table, &o.tables) { return Ok((tables::push_page(ts, o.assets.map(|a| a.local), pages, root, p, path, parent, done, &mut out.tables)?, DocOutcome::default())) }
    // A folder without a document of its own is a folder in a drive folder (a docx node in a wiki).
    let node = if pages.read(&p.id)?.is_none() { tree.make_folder(root, parent, &p.title)? } else { tree.create(root, parent, &p.title)? };
    pages.set_link(&p.id, Some(&link_of(&node)))?;
    dir.forget_doc(&node.obj)?;
    if pages.read(&p.id)?.is_some() { let mut s = dir.doc(&node.obj)?; s.fresh = true; dir.save_doc(&s)? }
    let d = if pages.read(&p.id)?.is_some() { sync_page(docs, pages, dir, &node.obj, p, o, round)? } else { DocOutcome::default() };
    add_tally(&mut out.tables, d.tables.clone());
    Ok((node, d))
}

/// `node` deleted on Feishu with what's under it: Feishu lifts a deleted document's children a
/// level and finishes deletes later, so children go first (those not leaving move up to `up`)
/// and the node only once nothing is left under it.
fn delete_down(tree: &dyn FeishuTree, root: &Parent, node: &Node, leaving: &BTreeSet<String>, up: &str) -> Result<()> {
    for _ in 0..30 {
        // Gone already: deleted a moment ago and still listed under its parent.
        let kids = match tree.children(root, &node.token) { Err(Error::NotFound(_)) => return Ok(()), r => r? };
        if kids.is_empty() { return tree.delete(node) }
        for k in &kids { if leaving.contains(&k.token) { delete_down(tree, root, k, leaving, up)? } else { tree.move_to(root, k, up)? } }
        tree.settle();
    }
    Err(Error::Other(format!("Feishu is still deleting what's under 「{}」; trying again next round", node.title)))
}

/// The revision of a document's base, for the interface's 「上次同步」.
pub fn base_revision(keep: &dyn Keep, doc: &str) -> Option<Revision> { keep.doc(doc).ok()?.base.map(|b| b.revision) }

/// Every document's state this device keeps for a tree, by document id.
pub fn doc_states(dir: &StateDir) -> Result<BTreeMap<String, DocState>> {
    let st = dir.tree()?;
    st.nodes.values().map(|b| Ok((b.obj.clone(), dir.doc(&b.obj)?))).collect()
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
