//! What a Markdown page's links do (docs/design/obsidian-vault.md, 4.1): a link in a heading sends
//! that heading's section to the page it names, one in a list item the item with what is under it;
//! any other is a mention. A pure function of the parsed page, so it agrees with the editor on what
//! a heading is. Which file a name means is `link_index`'s.

use crate::model::{Block, BlockKind, Document, RichText};
use crate::paste::Lines;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;

pub mod filed;

/// What a link does where it is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Role {
    /// In a top-level heading: its section goes to the target.
    Heading { level: u8 },
    /// In a list item's own words: the item and its children go there.
    Item,
    Mention,
    /// `![[…]]`: shows the file here, sends nothing.
    Embed,
}

impl Role {
    pub fn routes(self) -> bool { matches!(self, Role::Heading { .. } | Role::Item) }
}

/// What a `ScopeKey` names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Part {
    /// A top-level heading with all of its section.
    Section,
    /// A list item with its children.
    Item,
    /// Any other block with its children; a table's row.
    Block,
    /// A line of the front matter.
    Props,
}

/// Finds a scope again after the page changed (`find`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ScopeKey {
    pub part: Part,
    /// The heading's, item's or paragraph's words; a table row's cells, ` | ` between them.
    pub text: String,
    /// Which one (from 0) of those with this text under the same headings, and how many there were.
    pub nth: u32,
    pub of: u32,
    /// The headings above it, outermost first.
    pub crumbs: Vec<String>,
    /// What the scope held.
    pub hash: u64,
}

/// Where a scope is in the page as it was read: blocks `from..to` of the page, or of the block that
/// `up` leads to (an index at each level). For the front matter, its lines `from..to`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Place { pub up: Vec<u32>, pub from: u32, pub to: u32 }

impl Place {
    /// The blocks there; None where the page has no such place.
    pub fn blocks<'a>(&self, doc: &'a Document) -> Option<&'a [Block]> {
        let mut at = &doc.blocks;
        for &i in &self.up { at = &at.get(i as usize)?.children; }
        at.get(self.from as usize..self.to as usize)
    }

    /// Whether `o` is this place or inside it.
    pub fn holds(&self, o: &Place) -> bool {
        let n = self.up.len();
        if o.up.len() < n || o.up[..n] != self.up[..] { return false }
        match o.up.get(n) { Some(i) => (self.from..self.to).contains(i), None => self.from <= o.from && o.to <= self.to }
    }
}

/// A link of a page.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Route {
    /// What it names, as written: before any `#` and `|`, `%20` and friends decoded in a `[…](…)`.
    pub target: String,
    /// After the `#`: a heading, or `^` and a block's id. Empty: the page.
    pub anchor: String,
    pub alias: Option<String>,
    /// Written `[…](…)`: a path from the page's folder.
    pub path: bool,
    pub role: Role,
    pub scope: ScopeKey,
    pub at: Place,
    /// The scope's lines in the file, from 1, the last included; (0, 0) when the page came without its text.
    pub lines: (u32, u32),
}

impl Route {
    /// Whether this link is in the scope of `o`.
    pub fn inside(&self, o: &Route) -> bool { self.scope.part != Part::Props && o.scope.part != Part::Props && o.at.holds(&self.at) }
}

/// Every link of `doc` to a file, in the page's order (its front matter's first), but those to the
/// page itself, in code and in comments. Not which files they are.
pub fn routes(doc: &Document) -> Vec<Route> { routes_with(doc, None) }

/// `routes` of a Markdown file's `text`, each with its lines.
pub fn read(text: &str) -> Vec<Route> {
    let (doc, lines) = crate::markdown::parse_file_with_lines(text, "", None);
    routes_with(&doc, Some(&lines))
}

/// `routes`, `lines` as `markdown::parse_file_with_lines` gives them with `doc`.
pub fn routes_with(doc: &Document, lines: Option<&[Lines]>) -> Vec<Route> {
    let hides = hidden(doc);
    let walk = Walk::over(doc, lines, &hides);
    // Which of its like each is, over all of them: `find` counts the same ones.
    let mut like: HashMap<u64, u32> = HashMap::new();
    for u in &walk.units { *like.entry(u.same).or_default() += 1; }
    let mut before: HashMap<u64, u32> = HashMap::new();
    let mut out = vec![];
    for u in &walk.units {
        let nth = before.entry(u.same).or_default();
        let here = *nth;
        *nth += 1;
        let links = u.links(&hides);
        if links.is_empty() { continue }
        let key = ScopeKey { part: u.part, text: u.text.to_string(), nth: here, of: like[&u.same], crumbs: walk.crumbs[u.crumbs].clone(), hash: walk.hash(u) };
        let first = out.len();
        for l in links {
            let role = if l.embed { Role::Embed } else { u.role };
            let r = Route { target: l.target, anchor: l.anchor, alias: l.alias, path: l.path, role, scope: key.clone(), at: u.at.clone(), lines: u.lines };
            // The same link again in the same words says nothing more.
            if !out[first..].iter().any(|o: &Route| o.target == r.target && o.anchor == r.anchor && o.path == r.path && o.role == r.role) { out.push(r); }
        }
    }
    out
}

/// What `find` found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    One(Place),
    Missing,
    /// Several may be it, or one that may be another of the same words: never guessed.
    NotUnique,
}

/// The scope `key` names in `doc`, which may have changed since:
/// - its words under the same headings, once then and once now: that one, whatever it holds now;
/// - several of those words: the one that still holds what it did, or by its number when as many
///   hold the same and none came or went;
/// - its words under other headings only (one above was renamed, or it was moved): the one that
///   still holds what it did.
pub fn find(doc: &Document, key: &ScopeKey) -> Found {
    let hides = hidden(doc);
    let walk = Walk::over(doc, None, &hides);
    let same = same_of(key.part, &key.text, trail_hash(&key.crumbs));
    let all: Vec<&Unit> = walk.units.iter().filter(|u| u.part == key.part && u.text == key.text).collect();
    let here: Vec<&Unit> = all.iter().copied().filter(|u| u.same == same).collect();
    let one = |u: &Unit| Found::One(u.at.clone());
    if here.len() == 1 && key.of == 1 { return one(here[0]) }
    let pool = if here.is_empty() { &all } else { &here };
    let as_it_was: Vec<&&Unit> = pool.iter().filter(|u| walk.hash(u) == key.hash).collect();
    match as_it_was.len() {
        1 => one(as_it_was[0]),
        0 if here.is_empty() => Found::Missing,
        n if n > 1 && here.len() == key.of as usize => here.get(key.nth as usize).filter(|u| walk.hash(u) == key.hash).map_or(Found::NotUnique, |u| one(u)),
        _ => Found::NotUnique,
    }
}

/// What block `i` of those `up` leads to is called in `doc` as it is now, and where its scope is:
/// a top-level heading's with all of its section, a list item's with its children.
pub fn scope_at(doc: &Document, up: &[u32], i: u32) -> Option<(ScopeKey, Place)> {
    let hides = hidden(doc);
    let walk = Walk::over(doc, None, &hides);
    let u = walk.units.iter().find(|u| matches!(u.part, Part::Section | Part::Item) && u.at.up == up && u.at.from == i)?;
    let like = || walk.units.iter().filter(|x| x.same == u.same);
    let nth = like().position(|x| std::ptr::eq(x, u))? as u32;
    let key = ScopeKey { part: u.part, text: u.text.to_string(), nth, of: like().count() as u32, crumbs: walk.crumbs[u.crumbs].clone(), hash: walk.hash(u) };
    Some((key, u.at.clone()))
}

/// Where the section of the top-level heading at `i` ends: the next one as high or higher, or the page's end.
pub fn section_end(doc: &Document, i: usize) -> usize {
    let Some(BlockKind::Heading { level, .. }) = doc.blocks.get(i).map(|b| &b.kind) else { return (i + 1).min(doc.blocks.len()) };
    let ends = |b: &Block| matches!(b.kind, BlockKind::Heading { level: l, .. } if l <= *level);
    let rest = || (i + 1..doc.blocks.len()).filter(|&k| ends(&doc.blocks[k]));
    if rest().next().is_none() { return doc.blocks.len() }
    let hides = hidden(doc);
    rest().find(|&k| !hides.starts_in(&doc.blocks[k])).unwrap_or(doc.blocks.len())
}

/// What comments hide of each block outside `scopes` (of which none is in another; a section's without its heading), in order: whether one was open where it
/// starts, and which of its words. The same before and after an edit of the scopes, or that hid or showed something of the rest.
pub fn hidden_outside(doc: &Document, scopes: &[Place]) -> Vec<(bool, Vec<Range<usize>>)> {
    let hides = hidden(doc);
    if hides.0.is_empty() { return vec![] }
    fn walk(blocks: &[Block], up: &mut Vec<u32>, scopes: &[Place], hides: &Hides, out: &mut Vec<(bool, Vec<Range<usize>>)>) {
        for (i, b) in blocks.iter().enumerate() {
            if scopes.iter().any(|s| s.up == *up && (s.from..s.to).contains(&(i as u32))) { continue }
            out.push(hides.0.get(&key(b)).cloned().unwrap_or_default());
            up.push(i as u32);
            walk(&b.children, up, scopes, hides, out);
            up.pop();
            if let BlockKind::Table(t) = &b.kind { for c in t.rows.iter().flatten() { for b in &c.blocks { out.push(hides.0.get(&key(b)).cloned().unwrap_or_default()); } } }
        }
    }
    let mut out = vec![];
    walk(&doc.blocks, &mut vec![], scopes, &hides, &mut out);
    // (nothing hidden out here is as no comment at all)
    if out.iter().all(|h| !h.0 && h.1.is_empty()) { out.clear(); }
    out
}

/// The links to files in a block's own words, each as it is written (`quiet-wiki:…`, or a path) and as it shows.
pub fn own_links(b: &Block) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    let mut end = usize::MAX;
    for (r, m) in b.text.spans() {
        let link = m.link.as_deref().filter(|l| !m.code && match l.strip_prefix("quiet-wiki:") { Some(raw) => wiki(raw, false).is_some(), None => file(l).is_some() });
        if let Some(l) = link {
            let words = &b.text.text[r.clone()];
            match out.last_mut() { Some(o) if o.0 == l && end == r.start => o.1.push_str(words), _ => out.push((l.to_string(), words.to_string())) }
            end = r.end;
        }
    }
    out
}

// ---------------------------------------------------------------- the page, scope by scope

struct Unit<'a> {
    part: Part,
    role: Role,
    text: Cow<'a, str>,
    /// Its headings, in `Walk::crumbs`.
    crumbs: usize,
    at: Place,
    /// The same for units of one kind and text under the same headings.
    same: u64,
    lines: (u32, u32),
    from: From<'a>,
}

/// What a unit's links are read from.
enum From<'a> { Block(&'a Block), Row(&'a [crate::model::TableCell]), Yaml(&'a str) }

struct Link { target: String, anchor: String, alias: Option<String>, path: bool, embed: bool }

struct Walk<'a> { doc: &'a Document, units: Vec<Unit<'a>>, crumbs: Vec<Vec<String>>, trails: Vec<u64>, /// Each top-level block's `content`, for the sections (made when first asked for).
    tops: std::cell::OnceCell<Vec<u64>> }

fn hasher() -> Fnv { Fnv(0xcbf2_9ce4_8422_2325) }
/// FNV-1a: the same on every computer and in every build, as what the parse cache keeps must be.
struct Fnv(u64);
impl Hasher for Fnv {
    fn finish(&self) -> u64 { self.0 }
    fn write(&mut self, bytes: &[u8]) { for b in bytes { self.0 = (self.0 ^ *b as u64).wrapping_mul(0x100_0000_01b3); } }
}
fn put(h: &mut Fnv, s: &str) { h.write(s.as_bytes()); h.write(&[0xff]); }
fn trail_hash(crumbs: &[String]) -> u64 { let mut h = hasher(); for c in crumbs { put(&mut h, c); } h.finish() }
fn same_of(part: Part, text: &str, trail: u64) -> u64 { let mut h = hasher(); h.write(&[part as u8]); put(&mut h, text); h.write(&trail.to_le_bytes()); h.finish() }

/// A block's words as a key holds them.
fn words(t: &RichText) -> Cow<'_, str> { if t.text.contains('\u{fffc}') { Cow::Owned(t.plain_text().trim().to_string()) } else { Cow::Borrowed(t.text.trim()) } }

fn row_words(row: &[crate::model::TableCell]) -> String {
    let cell = |c: &crate::model::TableCell| { let mut s = String::new(); crate::model::each_block(&c.blocks, &mut |b| { if !s.is_empty() { s.push(' ') } s.push_str(&words(&b.text)); }); s };
    row.iter().map(cell).collect::<Vec<_>>().join(" | ")
}

/// What a block and those in it say, as a number: not ids, folds, widths or where a picture's file
/// is. A line that is only `![[…]]` reads as a picture or an embedded page when its file is there,
/// as words when not: all the same here.
fn content(b: &Block, h: &mut Fnv) {
    let kind = match &b.kind {
        BlockKind::Heading { level, .. } => 10 + *level, BlockKind::Bullet => 2, BlockKind::Ordered { .. } => 3, BlockKind::Todo { done } => 4 + *done as u8,
        BlockKind::Code { .. } => 6, BlockKind::Quote => 7, BlockKind::Callout { .. } => 8, BlockKind::Table(_) => 9, BlockKind::Divider => 1, _ => 0,
    };
    h.write(&[kind]);
    let lone = |t: &str| t.starts_with("![[") && t.ends_with("]]");
    match &b.kind {
        BlockKind::Image { .. } | BlockKind::Embed { .. } => put(h, "![["),
        BlockKind::Text if lone(b.text.text.trim()) => put(h, "![["),
        _ => {
            put(h, &words(&b.text));
            for r in &b.text.runs { if let Some(l) = &r.marks.link { put(h, l); } }
        }
    }
    if let BlockKind::Table(t) = &b.kind { for c in t.rows.iter().flatten() { h.write(&[0xfc]); c.blocks.iter().for_each(|b| content(b, h)); } }
    h.write(&[0xfe]);
    b.children.iter().for_each(|c| content(c, h));
    h.write(&[0xfd]);
}
fn content_of(b: &Block) -> u64 { let mut h = hasher(); content(b, &mut h); h.finish() }

impl<'a> Walk<'a> {
    fn over(doc: &'a Document, lines: Option<&[Lines]>, hides: &Hides) -> Walk<'a> {
        let mut w = Walk { doc, units: vec![], crumbs: vec![vec![]], trails: vec![trail_hash(&[])], tops: Default::default() };
        // The front matter's lines; its first is the file's second.
        for (i, l) in doc.props.iter().flat_map(|p| p.lines()).enumerate() {
            if l.trim_start().starts_with('#') || !l.contains("[[") { continue }
            let n = if lines.is_some() { i as u32 + 2 } else { 0 };
            w.push(Part::Props, Role::Mention, Cow::Borrowed(l.trim()), 0, Place { up: vec![], from: i as u32, to: i as u32 + 1 }, (n, n), From::Yaml(l));
        }
        let level = |b: &Block| match b.kind { BlockKind::Heading { level, .. } if !hides.starts_in(b) => Some(level), _ => None };
        let blocks = &doc.blocks;
        // Where each heading's section ends: the next one as high or higher.
        let mut ends = vec![blocks.len(); blocks.len()];
        let mut open: Vec<(usize, u8)> = vec![];
        for (i, b) in blocks.iter().enumerate() {
            let Some(l) = level(b) else { continue };
            while let Some((o, _)) = open.pop_if(|o| o.1 >= l) { ends[o] = i; }
            open.push((i, l));
        }
        let mut above: Vec<(u8, String)> = vec![];
        let mut crumbs = 0;
        for (i, b) in blocks.iter().enumerate() {
            let at = lines.and_then(|l| l.get(i));
            let Some(l) = level(b) else { w.block(b, &[], i, crumbs, at); continue };
            while above.pop_if(|a| a.0 >= l).is_some() {}
            let trail = w.trail(above.iter().map(|a| a.1.clone()).collect());
            let end = ends[i];
            let span = lines.and_then(|l| Some((l.get(i)?.from as u32 + 1, l.get(end - 1)?.to as u32))).unwrap_or_default();
            w.push(Part::Section, Role::Heading { level: l }, words(&b.text), trail, Place { up: vec![], from: i as u32, to: end as u32 }, span, From::Block(b));
            above.push((l, words(&b.text).into_owned()));
            crumbs = w.trail(above.iter().map(|a| a.1.clone()).collect());
            w.under(b, &[], i, crumbs, at);
        }
        w
    }

    fn trail(&mut self, crumbs: Vec<String>) -> usize { self.trails.push(trail_hash(&crumbs)); self.crumbs.push(crumbs); self.crumbs.len() - 1 }

    #[allow(clippy::too_many_arguments)]
    fn push(&mut self, part: Part, role: Role, text: Cow<'a, str>, crumbs: usize, at: Place, lines: (u32, u32), from: From<'a>) {
        let same = same_of(part, &text, self.trails[crumbs]);
        self.units.push(Unit { part, role, text, crumbs, at, same, lines, from });
    }

    /// Block `i` of those `up` leads to, then what it holds.
    fn block(&mut self, b: &'a Block, up: &[u32], i: usize, crumbs: usize, lines: Option<&Lines>) {
        let at = Place { up: up.to_vec(), from: i as u32, to: i as u32 + 1 };
        let span = lines.map_or((0, 0), |l| (l.from as u32 + 1, l.to as u32));
        match &b.kind {
            BlockKind::Code { .. } => return,
            BlockKind::Table(t) => {
                for (r, row) in t.rows.iter().enumerate() {
                    // (the line of dashes is under the first row)
                    let line = span.0 + r as u32 + u32::from(r > 0);
                    let line = if span == (0, 0) { span } else if line <= span.1 { (line, line) } else { span };
                    self.push(Part::Block, Role::Mention, Cow::Owned(row_words(row)), crumbs, at.clone(), line, From::Row(row));
                }
            }
            k if k.is_list() => self.push(Part::Item, Role::Item, words(&b.text), crumbs, at, span, From::Block(b)),
            _ if !b.text.is_empty() => self.push(Part::Block, Role::Mention, words(&b.text), crumbs, at, span, From::Block(b)),
            _ => {}
        }
        self.under(b, up, i, crumbs, lines);
    }

    fn under(&mut self, b: &'a Block, up: &[u32], i: usize, crumbs: usize, lines: Option<&Lines>) {
        if b.children.is_empty() { return }
        let mut up = up.to_vec();
        up.push(i as u32);
        for (j, c) in b.children.iter().enumerate() { self.block(c, &up, j, crumbs, lines.and_then(|l| l.kids.get(j))); }
    }

    /// What `u`'s scope holds, as `content`.
    fn hash(&self, u: &Unit) -> u64 {
        match u.from {
            From::Yaml(l) => { let mut h = hasher(); put(&mut h, l.trim()); h.finish() }
            From::Row(row) => { let mut h = hasher(); row.iter().flat_map(|c| &c.blocks).for_each(|b| content(b, &mut h)); h.finish() }
            From::Block(_) if u.part == Part::Section => {
                let tops = self.tops.get_or_init(|| self.doc.blocks.iter().map(content_of).collect());
                let mut h = hasher();
                for t in &tops[u.at.from as usize..u.at.to as usize] { h.write(&t.to_le_bytes()); }
                h.finish()
            }
            From::Block(b) => content_of(b),
        }
    }
}

// ---------------------------------------------------------------- links

static BRACKETS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(!?)\[\[([^\[\]\r\n]+)\]\]").unwrap());

/// `page#heading|alias` as written in `[[…]]`; None for a place on the page itself.
fn wiki(raw: &str, embed: bool) -> Option<Link> {
    let (to, alias) = raw.split_once('|').map_or((raw, None), |(t, a)| (t, Some(a.trim().to_string())));
    let (target, anchor) = to.split_once('#').unwrap_or((to, ""));
    let target = target.trim();
    (!target.is_empty()).then(|| Link { target: target.into(), anchor: anchor.trim().into(), alias, path: false, embed })
}

/// A `[…](…)` to a file.
fn file(url: &str) -> Option<Link> {
    if url.starts_with(['#', '?']) || url.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("www.")) || !crate::paste::relative_link(url) { return None }
    let (to, anchor) = url.split_once('#').unwrap_or((url, ""));
    let target = crate::paths::percent_decode(to.split('?').next().unwrap_or(to));
    (!target.trim().is_empty()).then(|| Link { target: target.trim().into(), anchor: crate::paths::percent_decode(anchor), alias: None, path: true, embed: false })
}

fn links_in(b: &Block, hides: &Hides, out: &mut Vec<Link>) {
    if matches!(b.kind, BlockKind::Code { .. }) { return }
    let mut last: Option<&str> = None;
    for (r, m) in b.text.spans() {
        let link = m.link.as_deref().filter(|_| !m.code);
        // (a link partly bold is several runs)
        if link.is_some() && link == last { continue }
        last = link;
        if hides.over(b, r.start) { continue }
        match link {
            Some(l) => out.extend(match l.strip_prefix("quiet-wiki:") { Some(raw) => wiki(raw, false), None => file(l) }),
            None if !m.code && m.inline.is_none() && b.text.text[r.clone()].contains("![[") => {
                out.extend(BRACKETS.captures_iter(&b.text.text[r.clone()]).filter(|c| !c[1].is_empty() && !hides.over(b, r.start + c.get(0).unwrap().start())).filter_map(|c| wiki(&c[2], true)));
            }
            None => {}
        }
    }
}

impl Unit<'_> {
    fn links(&self, hides: &Hides) -> Vec<Link> {
        let mut out = vec![];
        match self.from {
            From::Block(b) => links_in(b, hides, &mut out),
            From::Row(row) => row.iter().for_each(|c| crate::model::each_block(&c.blocks, &mut |b| links_in(b, hides, &mut out))),
            From::Yaml(l) => out.extend(BRACKETS.captures_iter(l).filter_map(|c| wiki(&c[2], !c[1].is_empty()))),
        }
        out
    }
}

// ---------------------------------------------------------------- comments

/// The parts of each block that `%% … %%` and `<!-- … -->` hide, by the block's address; whether a
/// comment was open already where the block starts.
#[derive(Default)]
struct Hides(HashMap<usize, (bool, Vec<Range<usize>>)>);

fn key(b: &Block) -> usize { std::ptr::from_ref(b) as usize }

impl Hides {
    fn over(&self, b: &Block, at: usize) -> bool { !self.0.is_empty() && self.0.get(&key(b)).is_some_and(|h| h.1.iter().any(|r| r.contains(&at))) }
    /// A heading in a comment is none.
    fn starts_in(&self, b: &Block) -> bool { !self.0.is_empty() && self.0.get(&key(b)).is_some_and(|h| h.0) }
    fn add(&mut self, b: &Block, r: Range<usize>, open: bool) { let h = self.0.entry(key(b)).or_default(); h.0 |= open; h.1.push(r); }
}

/// The comments of a page. One that starts a paragraph with `%%` goes on to the next `%%`, over blank
/// lines, headings and lists; one that starts further in a line, and a `<!--`, over the lines right
/// under it. One that is never closed hides nothing. Code neither opens nor closes one. (A line that
/// starts with `<!--` is a block of HTML, which the parser keeps whole.)
fn hidden(doc: &Document) -> Hides {
    let mut out = Hides::default();
    let mut any = false;
    doc.for_each_block(|b| any |= b.text.text.contains("%%") || b.text.text.contains("<!--"));
    if !any { return out }
    // Every block with words, and which paragraph's worth of lines it is in.
    fn leaves<'a>(blocks: &'a [Block], run: &mut u32, out: &mut Vec<(&'a Block, u32)>) {
        *run += 1;
        let mut was = false;
        for b in blocks {
            let line = b.kind == BlockKind::Text && b.children.is_empty();
            if !(line && was) { *run += 1 }
            was = line;
            if !matches!(b.kind, BlockKind::Code { .. }) { out.push((b, *run)); }
            if !b.children.is_empty() { leaves(&b.children, run, out); }
            if let BlockKind::Table(t) = &b.kind { for c in t.rows.iter().flatten() { leaves(&c.blocks, run, out); } }
        }
        *run += 1;
    }
    let mut all = vec![];
    leaves(&doc.blocks, &mut 0, &mut all);
    let seek = |b: &Block, from: usize, what: &str| -> Option<usize> {
        b.text.spans().filter(|(r, m)| r.end > from && !m.code && m.link.is_none() && m.inline.is_none()).find_map(|(r, _)| { let s = r.start.max(from); b.text.text[s..r.end].find(what).map(|k| s + k) })
    };
    let (mut i, mut p) = (0, 0);
    // A paragraph whose `<!--` has no end: the next ones in it have none either.
    let mut endless = None;
    while let Some(&(b, run)) = all.get(i) {
        let note = seek(b, p, "%%").map(|k| (k, 2, "%%"));
        let html = seek(b, p, "<!--").filter(|_| endless != Some(run)).map(|k| (k, 4, "-->"));
        let Some((at, n, end)) = note.into_iter().chain(html).min() else { (i, p) = (i + 1, 0); continue };
        if let Some(e) = seek(b, at + n, end) { p = e + end.len(); out.add(b, at..p, false); continue }
        let far = n == 2 && b.kind == BlockKind::Text && b.text.text[..at].trim().is_empty();
        match (i + 1..all.len()).take_while(|&j| far || all[j].1 == run).find_map(|j| Some((j, seek(all[j].0, 0, end)?))) {
            Some((j, e)) => {
                out.add(b, at..b.text.text.len(), false);
                for (m, _) in &all[i + 1..j] { out.add(m, 0..m.text.text.len(), true); }
                (i, p) = (j, e + end.len());
                out.add(all[j].0, 0..p, true);
            }
            None => { if n == 4 { endless = Some(run) } p = at + n; }
        }
    }
    out
}

#[cfg(test)]
mod tests;
