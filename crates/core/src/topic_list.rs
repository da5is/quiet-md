//! How a topic page lists what is sent to it (docs/design/obsidian-vault.md, 5.1): which cards pass
//! its filters, in what order, under which headings and how far back; and how much of a card's
//! section shows at first. What is sent there is `link_index`'s, drawing it the editor's. Nothing
//! here reads a file.

use crate::link_index::Card;
use crate::model::{Block, BlockId, BlockKind, Document, RichText};
use crate::sections::Role;
use crate::vault::Day;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    /// The newest daily note first; pages that are none after them.
    #[default] Newest,
    /// Headings before list items before mentions, then by how many other topics a section names, then the newest.
    Strongest,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    #[default] Source,
    /// By another topic the sections name.
    Topic,
}

/// What a filter looks for.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// In this page, or naming it. `path` from the vault's top; `id` the library's, by which it is found once renamed.
    Page { path: String, #[serde(default)] id: String },
    /// In a daily note.
    Daily,
    /// Every one of these words, in the section, the headings above it or its page's name.
    Words(String),
}

/// Only what `what` finds, or (`not`) only the rest.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Filter { pub what: What, #[serde(default)] pub not: bool }

/// How one topic page is listed: remembered for it on this computer, never in the note.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub order: Order,
    pub group: Group,
    pub filters: Vec<Filter>,
    /// The pane folded to its header.
    pub folded: bool,
}

impl View {
    /// Whether the filters ask what the sections say (`keeps`'s `text`).
    pub fn reads(&self) -> bool { self.filters.iter().any(|f| matches!(f.what, What::Words(_))) }

    /// The pages filtered by, where they are now (`ids`: `PageLinks::ids`). True when one was renamed.
    pub fn follow(&mut self, ids: &HashMap<String, String>) -> bool {
        let mut moved = false;
        for f in &mut self.filters {
            let What::Page { path, id } = &mut f.what else { continue };
            if id.is_empty() || ids.get(path) == Some(id) { continue }
            if let Some((now, _)) = ids.iter().find(|(_, i)| *i == id) { path.clone_from(now); moved = true; }
        }
        moved
    }
}

/// The page's name, as its links write it.
pub fn stem(path: &str) -> &str { let n = path.rsplit('/').next().unwrap_or(path); n.strip_suffix(".md").or_else(|| n.strip_suffix(".MD")).unwrap_or(n) }

/// Whether card `c` is what `what` looks for; `text` is what its section says, in lower case.
fn finds(what: &What, c: &Card, text: &str) -> bool {
    match what {
        What::Page { path, .. } => c.source == *path || c.with.contains(path),
        What::Daily => c.date.is_some(),
        What::Words(w) => {
            let around = [stem(&c.source).to_lowercase(), c.route.scope.crumbs.join("\n").to_lowercase(), c.route.scope.text.to_lowercase(), c.date.map(|d| d.to_string()).unwrap_or_default()];
            w.to_lowercase().split_whitespace().all(|w| text.contains(w) || around.iter().any(|a| a.contains(w)))
        }
    }
}

/// The one test of every filter, "only" and "not" alike: a card passes them all or is left out.
pub fn keeps(filters: &[Filter], c: &Card, text: &str) -> bool { filters.iter().all(|f| finds(&f.what, c, text) != f.not) }

/// The headings above a card, but one that only says its page's name again.
pub fn trail(c: &Card) -> &[String] {
    let t = &c.route.scope.crumbs[..];
    match t.first() { Some(f) if f.trim().eq_ignore_ascii_case(stem(&c.source)) => &t[1..], _ => t }
}

/// A row of the list. Cards are by their place among those `layout` was given.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Row {
    /// The sections that name this topic too; None: those that name none of the topics above.
    Topic { path: Option<String>, cards: usize },
    /// The page the next cards are in, by the first of them.
    Source { first: usize, cards: usize },
    /// `trail`: the headings above it show; not when the card before it is under the same.
    Card { card: usize, trail: bool },
    /// Cards further back than a year, which show here when asked for.
    Older(usize),
}

/// `layout`'s list, and its counts: `kept` pass the filters (older ones too), of `all`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout { pub rows: Vec<Row>, pub kept: usize, pub all: usize }

/// How many headings `Group::Topic` makes at most, the one for the rest among them.
pub const GROUPS: usize = 8;

fn rank(r: Role) -> u8 { match r { Role::Heading { .. } => 0, Role::Item => 1, Role::Mention | Role::Embed => 2 } }

/// The first day shown: a year before `today`, or before the newest of `days` when none is within it.
fn since(days: impl Iterator<Item = Day>, today: Day) -> Day {
    let back = |d: Day| Day { year: d.year - 1, ..d };
    match days.max() { Some(newest) if newest < back(today) => back(newest), _ => back(today) }
}

/// The list of `cards` (`Topic::routed`, or its mentions: newest first, each page's in its order).
/// Each card that passes is in it once, but for the older ones, which a row counts until
/// `older`. `text` gives what a card's section says, in lower case; `folded` the sources folded.
/// Cards of one page stay together, in the page's order (under each topic, by topic).
pub fn layout<'t>(cards: &[Card], view: &View, text: &dyn Fn(usize) -> &'t str, today: Day, older: bool, folded: &dyn Fn(&str) -> bool) -> Layout {
    let kept: Vec<usize> = (0..cards.len()).filter(|&i| keeps(&view.filters, &cards[i], if view.reads() { text(i) } else { "" })).collect();
    let mut out = Layout { rows: vec![], kept: kept.len(), all: cards.len() };
    let from = since(kept.iter().filter_map(|&i| cards[i].date), today);
    let (shown, past): (Vec<usize>, Vec<usize>) = kept.into_iter().partition(|&i| older || cards[i].date.is_none_or(|d| d >= from));
    match view.group {
        Group::Source => sources(cards, &shown, view.order, folded, &mut out.rows),
        Group::Topic => {
            let mut n: BTreeMap<&str, usize> = BTreeMap::new();
            for &i in &shown { for w in &cards[i].with { *n.entry(w).or_default() += 1; } }
            let mut top: Vec<(&str, usize)> = n.into_iter().collect();
            top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| stem(a.0).to_lowercase().cmp(&stem(b.0).to_lowercase())));
            // (the rest has a heading of its own only when there is one)
            let named = |k: usize| shown.iter().all(|&i| cards[i].with.iter().any(|w| top[..k].iter().any(|t| t.0 == w)));
            top.truncate(if top.len() <= GROUPS && named(top.len()) { GROUPS } else { GROUPS - 1 });
            // Each under the first of them it names: a card shows once.
            let of = |i: usize| top.iter().position(|t| cards[i].with.iter().any(|w| w == t.0)).unwrap_or(top.len());
            for g in 0..=top.len() {
                let here: Vec<usize> = shown.iter().copied().filter(|&i| of(i) == g).collect();
                if here.is_empty() { continue }
                out.rows.push(Row::Topic { path: top.get(g).map(|t| t.0.to_string()), cards: here.len() });
                sources(cards, &here, view.order, folded, &mut out.rows);
            }
        }
    }
    if !past.is_empty() {
        // Where they come in: newest first they go before the pages with no day, else anywhere, so last.
        let undated = |r: &Row| matches!(r, Row::Source { first, .. } if cards[*first].date.is_none());
        let at = if view.order == Order::Newest && view.group == Group::Source { out.rows.iter().position(undated) } else { None };
        out.rows.insert(at.unwrap_or(out.rows.len()), Row::Older(past.len()));
    }
    out
}

/// `cards` at `at`, page by page.
fn sources(cards: &[Card], at: &[usize], order: Order, folded: &dyn Fn(&str) -> bool, rows: &mut Vec<Row>) {
    let mut runs: Vec<&[usize]> = at.chunk_by(|&a, &b| cards[a].source == cards[b].source).collect();
    if order == Order::Strongest {
        let best = |r: &[usize]| r.iter().map(|&i| (rank(cards[i].route.role), std::cmp::Reverse(cards[i].with.len()))).min();
        // (those alike stay as they came: newest first)
        runs.sort_by_key(|r| best(r));
    }
    for r in runs {
        rows.push(Row::Source { first: r[0], cards: r.len() });
        if folded(&cards[r[0]].source) { continue }
        for (k, &i) in r.iter().enumerate() {
            let t = trail(&cards[i]);
            rows.push(Row::Card { card: i, trail: !t.is_empty() && (k == 0 || trail(&cards[r[k - 1]]) != t) });
        }
    }
}

/// The pages the filter menu offers, each with how many of `cards` it finds: most first.
pub fn pages(cards: &[Card]) -> Vec<(String, usize)> {
    let mut n: BTreeMap<&str, usize> = BTreeMap::new();
    for c in cards {
        *n.entry(&c.source).or_default() += 1;
        for w in &c.with { *n.entry(w).or_default() += 1; }
    }
    let mut out: Vec<(String, usize)> = n.into_iter().map(|(p, n)| (p.to_string(), n)).collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| stem(&a.0).to_lowercase().cmp(&stem(&b.0).to_lowercase())));
    out
}

/// A card's name while the page is open: the same after its section, its page or the list changed,
/// so that what was folded or in focus still is. Its page by id (`PageLinks::ids`), else by path.
pub fn key(c: &Card, id: Option<&String>) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    let s = &c.route.scope;
    (id.unwrap_or(&c.source), s.part, &s.text, s.nth, &s.crumbs).hash(&mut h);
    h.finish()
}

// ---------------------------------------------------------------- how much of a section shows

/// A list item shows this many of the items under it until asked for the rest.
pub const CHILDREN: usize = 6;
/// A section shows this many blocks at first, those in its list items among them.
pub const BLOCKS: usize = 40;

/// Something left out by `fold`: `hidden` blocks after those shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct More {
    /// The list item whose children they are; None: of the section itself.
    pub of: Option<BlockId>,
    /// What `opened` takes to show them.
    pub key: u64,
    pub hidden: usize,
}

/// `More::key` of the section itself.
pub const WHOLE: u64 = 0;

fn item_key(b: &Block) -> u64 { let mut h = std::hash::DefaultHasher::new(); b.text.text.hash(&mut h); h.finish() | 1 }
fn count(b: &Block) -> usize { 1 + if b.kind.nests() { b.children.iter().map(count).sum() } else { 0 } }

/// Cuts `blocks` (a section's) to what shows at first, but for what is in `opened`. A cut is never
/// for one block alone: its row would take the room of what it hides.
pub fn fold(blocks: &mut Vec<Block>, opened: &HashSet<u64>) -> Vec<More> {
    fn items(blocks: &mut [Block], opened: &HashSet<u64>, out: &mut Vec<More>) {
        for b in blocks.iter_mut().filter(|b| b.kind.nests() && !b.children.is_empty()) {
            let key = item_key(b);
            if b.kind.is_list() && b.children.len() > CHILDREN + 1 && !opened.contains(&key) {
                out.push(More { of: Some(b.id), key, hidden: b.children.len() - CHILDREN });
                b.children.truncate(CHILDREN);
            }
            items(&mut b.children, opened, out);
        }
    }
    let mut out = vec![];
    items(blocks, opened, &mut out);
    if !opened.contains(&WHOLE) {
        let (mut n, mut at) = (0, blocks.len());
        for (i, b) in blocks.iter().enumerate() { if n >= BLOCKS { at = i; break } n += count(b); }
        // Not right after a heading, which would stand over nothing.
        while at < blocks.len() && at > 1 && matches!(blocks[at - 1].kind, BlockKind::Heading { .. }) { at -= 1; }
        if blocks.len() - at > 1 {
            out.push(More { of: None, key: WHOLE, hidden: blocks.len() - at });
            let gone: HashSet<BlockId> = { let mut s = HashSet::new(); for b in &blocks[at..] { ids(b, &mut s); } s };
            out.retain(|m| m.of.is_none_or(|b| !gone.contains(&b)));
            blocks.truncate(at);
        }
    }
    out
}
fn ids(b: &Block, out: &mut HashSet<BlockId>) { out.insert(b.id); b.children.iter().for_each(|c| ids(c, out)); }

/// A topic page for paper (docs/design/obsidian-vault.md, 6.10): `doc`, then each section and list item sent to
/// it as it is in its note, under that note's name and day and the headings above it. The order is `cards`'; a
/// section that could not be read is left out, and said to be.
pub fn on_paper(mut doc: Document, cards: &[Card], sections: Vec<Option<Vec<Block>>>, missing: &str) -> Document {
    if cards.is_empty() { return doc }
    let line = |kind: BlockKind, text: String| Block::new(kind, RichText::plain(text));
    while doc.blocks.last().is_some_and(|b| b.kind == BlockKind::Text && b.text.is_empty() && b.children.is_empty()) { doc.blocks.pop(); }
    let mut source = None;
    let mut under: &[String] = &[];
    for (c, blocks) in cards.iter().zip(sections) {
        if source != Some(&c.source) {
            if !doc.blocks.is_empty() { doc.blocks.push(Block::new(BlockKind::Divider, RichText::default())); }
            let name = stem(&c.source);
            let day = c.date.map(|d| d.to_string()).filter(|d| *d != name);
            doc.blocks.push(line(BlockKind::Heading { level: 3, seq_auto: false }, day.map_or_else(|| name.to_string(), |d| format!("{name} · {d}"))));
            (source, under) = (Some(&c.source), &[]);
        }
        if trail(c) != under { under = trail(c); if !under.is_empty() { doc.blocks.push(line(BlockKind::Quote, under.join(" › "))); } }
        match blocks { Some(b) => doc.blocks.extend(b), None => doc.blocks.push(line(BlockKind::Text, missing.to_string())) }
    }
    doc
}

#[cfg(test)]
mod tests;
