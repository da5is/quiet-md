//! What is sent to a page of an Obsidian vault, under its text (docs/design/obsidian-vault.md, 5.1):
//! the sections and list items whose links name it, each as a card with its heading trail, then where
//! it is mentioned. The page's own rows go on into it (`render::Item::Topic`), so only the cards near
//! the view are read and drawn, and it is no part of the document.
//!
//! What is there comes from the library's index (`Store::links_job`), asked on another thread
//! whenever the library moved since; its order, groups and filters are `topic_list`'s. A card's
//! section is read there too (`Store::sections_job`) and drawn by an `Editor` of its own that holds
//! just that section, read-only and at its whole height (`Flow`): the page's renderer, not another.
//! rows.rs draws the rest; edit.rs is a section edited in its card; loose.rs where the page is named without a link.

mod edit;
mod loose;
mod rows;
pub(super) use rows::copies_line;
#[cfg(test)]
pub(super) use rows::DRAWN;
#[cfg(test)]
mod tests;

use super::links::Tab;
use super::view::{Editor, EditorEvent};
use crate::design::Input;
use crate::input::TextFieldEvent;
use crate::model::Document;
use fdl_core::editor::core::Core;
use fdl_core::link_index::{Card, Resolved};
use fdl_core::store::{LinksJob, PageLinks, Section, Want};
use fdl_core::topic_list::{self as list, Filter, More, Row, View, What};
use fdl_core::vault::Day;
use gpui::*;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

/// An editor drawn whole inside another page, this wide; `more`: what its section leaves out.
pub(super) struct Flow { pub width: f32, pub more: Vec<More> }

/// Between the page's last line and what is sent to it: a click there goes on writing.
pub(super) const GAP: f32 = 40.;
/// Sections read are kept for this many cards, those of the last frame aside; editors for fewer.
const BODIES: usize = 160;
const LIVE: usize = 24;
/// How far past the view cards are read ahead, and how many at once.
const AHEAD: usize = 8;
const AT_ONCE: usize = 24;

/// A row of the pane.
#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Head,
    Filters,
    /// One quiet line.
    Say(Say),
    /// Of what is sent here: `Pane::cards`.
    Sent(Row),
    /// The mentions' heading, folded or not.
    Mentions,
    /// Of the mentions: `Pane::lines`.
    Line(Row),
    /// Where the page is named without a link: the heading, folded or not, and of the places (`Loose::cards`).
    Loose,
    Place(Row),
    /// The page's own link n (`Pane::out`), or a page under it.
    Out(usize),
    Child(usize),
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Hash)]
enum Say { Nothing, OnlyMentioned, Filtered, NoLinks, NotNamed, Unread(usize), /// Conflict copies that link here (`Topic::left_out`).
    Copies }

/// `id`: the same row after the list changed. `key`: moves with what its height depends on.
#[derive(Clone, Debug)]
struct Line { kind: Kind, id: u64, key: u64 }

/// A card's section as last read, of the content it was asked for by (`ScopeKey::hash`); None: not found in its page.
struct Body { hash: u64, section: Option<Rc<Section>>, used: u64 }
/// A card near the view, read-only. One that is edited has another editor (`edit::Edit`).
struct Live { editor: Entity<Editor>, hash: u64, opened: usize, used: u64, _sub: Subscription }

/// What stays of a page's pane when the page is left, until the app quits: what shows at once when it is opened again.
#[derive(Clone, Default)]
struct Session {
    links: Option<Rc<PageLinks>>,
    tab: Option<Tab>,
    older: bool,
    mentions: bool,
    /// The places that name the page without a link are listed.
    loose: bool,
    /// Sources folded, by id.
    folded: HashSet<String>,
    /// By card, the parts of its section asked for (`More::key`).
    opened: HashMap<u64, HashSet<u64>>,
}
thread_local! { static SESSIONS: std::cell::RefCell<Vec<(String, Session)>> = const { std::cell::RefCell::new(vec![]) }; }
const SESSIONS_KEPT: usize = 16;

/// The open menu of the pane.
#[derive(Clone, Debug, PartialEq)]
enum PaneMenu { View, Pages, /// The pages an ambiguous link of card `.0` may mean.
    Choose(u64) }

pub struct Pane {
    page: String,
    s: Session,
    view: View,
    /// `s.links`' sections, mentions (the places showing the page among them) and own links, each target once.
    cards: Rc<Vec<Card>>,
    lines: Rc<Vec<Card>>,
    loose: loose::Loose,
    out: Rc<Vec<(fdl_core::sections::Route, Resolved)>>,
    keys: HashMap<u64, usize>,
    /// What is listed, and how many of it pass the filters.
    rows: Vec<Line>,
    kept: (usize, usize),
    /// The page has no text of its own; how many pages are under it; its links are hidden (隐藏引用列表).
    page_is: (bool, usize, bool),
    /// Moves with `rows`.
    generation: u64,
    /// The rows' ids as the page's list has them.
    drawn: Vec<u64>,

    /// The question on its way, and the one to ask after it: an answer is dropped when there is one.
    asking: bool,
    next: Option<LinksJob>,
    /// Sections on their way, by card: the content asked for.
    reading: HashMap<u64, u64>,
    bodies: HashMap<u64, Body>,
    live: HashMap<u64, Live>,
    /// The cards edited, or left with their history, and the one the caret is in.
    edits: HashMap<u64, edit::Edit>,
    active: Option<u64>,
    /// Those that stay as they are listed (`Pane::holds`), and those let go of, to be closed.
    held: HashSet<u64>,
    gone: Vec<edit::Edit>,
    /// The read-only card pressed. The list's row with the caret: its place and what it was then.
    pressed: Option<u64>,
    held_row: Option<(usize, u64)>,
    /// What each card's section says, for a filter's words, of the content by its side.
    texts: HashMap<u64, (u64, Arc<str>)>,
    texts_on_way: bool,
    frame: u64,

    focus: FocusHandle,
    /// The row the keys are on, by id.
    cursor: Option<u64>,
    menu: Option<PaneMenu>,
    /// The filters' row is open.
    filtering: bool,
    field: Entity<Input>,
    lit: usize,
    at: rows::Spots,
    _subs: Vec<Subscription>,
}

fn store(cx: &App) -> Option<crate::shared_store::SharedStore> { cx.try_global::<crate::shared_store::SharedStore>().cloned() }
fn hash_of(x: impl Hash) -> u64 { let mut h = std::hash::DefaultHasher::new(); x.hash(&mut h); h.finish() }
fn today() -> Day { let (year, month, day) = crate::design::calendar::today(); Day { year, month, day } }

impl Pane {
    fn id_of(&self, path: &str) -> Option<&String> { self.s.links.as_ref()?.ids.get(path) }
    fn source_key(&self, path: &str) -> String { self.id_of(path).cloned().unwrap_or_else(|| path.to_string()) }
    fn card_key(&self, c: &Card) -> u64 { list::key(c, self.id_of(&c.source)) }
    /// The card named `key`, among the sections or the mentions.
    fn card(&self, key: u64) -> Option<&Card> { self.keys.get(&key).and_then(|&i| self.cards.get(i).or_else(|| self.lines.get(i - self.cards.len()))) }

    /// What `links` say, taken in: the cards by key, those of the past forgotten.
    fn take(&mut self, mut links: PageLinks) {
        let mut lines: Vec<Card> = links.topic.mentions.iter().chain(&links.topic.embeds).cloned().collect();
        lines.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.source.cmp(&b.source)).then(a.route.lines.0.cmp(&b.route.lines.0)));
        let mut seen = HashSet::new();
        self.out = Rc::new(links.out.iter().filter(|(r, m)| seen.insert(match m { Resolved::One(p) => p.clone(), _ => r.target.to_lowercase() })).cloned().collect());
        let mut cards = links.topic.routed.clone();
        self.pin(&mut cards, &mut links.ids);
        (self.cards, self.lines) = (Rc::new(cards), Rc::new(lines));
        self.s.links = Some(Rc::new(links));
        self.keys = self.cards.iter().chain(self.lines.iter()).enumerate().map(|(i, c)| (self.card_key(c), i)).collect();
        let keys = &self.keys;
        self.bodies.retain(|k, b| keys.contains_key(k) && b.section.is_some());
        self.live.retain(|k, _| keys.contains_key(k));
        self.texts.retain(|k, _| keys.contains_key(k));
    }

    /// The cards whose words a filter asks for and that are not read yet.
    fn unread(&self) -> Vec<usize> {
        if !self.view.reads() { return vec![] }
        let of = |i: usize, c: &Card| { let k = self.card_key(c); (self.texts.get(&k).map(|t| t.0) != Some(c.route.scope.hash)).then_some(i) };
        self.cards.iter().enumerate().filter_map(|(i, c)| of(i, c)).collect()
    }

    fn tab(&self, children: usize) -> Option<Tab> { Tab::shown(self.s.tab, children, self.cards.len() + self.lines.len(), self.out.len()) }

    /// Lists the rows again.
    fn build(&mut self) {
        self.generation += 1;
        let (blank, children, hidden) = self.page_is;
        let loose = self.loose_rows();
        let mut rows: Vec<Line> = vec![];
        let mut put = |kind: Kind, id: u64, key: u64| rows.push(Line { kind, id, key: hash_of((id, key)) });
        let links = self.s.links.clone();
        let tab = self.tab(children);
        let all = self.cards.len();
        self.kept = (all, all);
        // A page with nothing either way: said of one that is empty, which is there to be linked to.
        let daily = links.as_ref().is_some_and(|l| l.day.is_some());
        let left_out = links.as_ref().map(|l| l.topic.left_out.clone()).unwrap_or_default();
        match (&links, tab) {
            _ if hidden => {}
            (Some(_), None) => {
                if blank && !daily {
                    put(Kind::Say(Say::Nothing), 1, 0);
                    for (kind, id, key) in loose { put(kind, id, key) }
                }
                if !left_out.is_empty() { put(Kind::Say(Say::Copies), 13, hash_of(&left_out)) }
            }
            (Some(l), Some(tab)) => {
                put(Kind::Head, 2, 0);
                match tab {
                    _ if self.view.folded => {}
                    Tab::Children => for i in 0..children { put(Kind::Child(i), hash_of(("child", i)), 0) },
                    Tab::Refs => {
                        for i in 0..self.out.len() { put(Kind::Out(i), hash_of(("out", i)), 0) }
                        if self.out.is_empty() { put(Kind::Say(Say::NoLinks), 3, 0) }
                    }
                    Tab::Back => {
                        if self.filtering || !self.view.filters.is_empty() { put(Kind::Filters, 4, hash_of(&self.view.filters)) }
                        let texts: Vec<Arc<str>> = if self.view.reads() { self.cards.iter().map(|c| self.texts.get(&self.card_key(c)).map(|t| t.1.clone()).unwrap_or_default()).collect() } else { vec![] };
                        let folded = |p: &str| self.s.folded.contains(&self.source_key(p));
                        let sent = list::layout(&self.cards, &self.view, &|i| &texts[i], today(), self.s.older, &folded);
                        self.kept = (sent.kept, sent.all);
                        if all == 0 { put(Kind::Say(if self.lines.is_empty() { Say::Nothing } else { Say::OnlyMentioned }), 5, 0) } else if sent.kept == 0 && self.unread().is_empty() { put(Kind::Say(Say::Filtered), 5, 1) }
                        let mut under: Option<String> = None;
                        for r in sent.rows {
                            let (id, key) = match &r {
                                Row::Topic { path, .. } => { under.clone_from(path); (hash_of(("topic", path)), 0) }
                                Row::Source { first, .. } => (hash_of(("source", self.source_key(&self.cards[*first].source), &under)), 0),
                                Row::Card { card, trail } => { let (c, k) = (&self.cards[*card], self.card_key(&self.cards[*card])); (k, hash_of((c.route.scope.hash, trail, c.ambiguous.len(), self.s.opened.get(&k).map(HashSet::len)))) }
                                Row::Older(_) => (6, 0),
                            };
                            put(Kind::Sent(r), id, key);
                        }
                        if !self.lines.is_empty() {
                            put(Kind::Mentions, 7, 0);
                            if self.s.mentions {
                                let v = View { filters: self.view.filters.clone(), ..Default::default() };
                                for r in list::layout(&self.lines, &v, &|_| "", today(), self.s.older, &|_| false).rows {
                                    let id = match &r {
                                        Row::Source { first, .. } => hash_of(("line of", self.source_key(&self.lines[*first].source))),
                                        Row::Card { card, .. } => hash_of(("line", self.card_key(&self.lines[*card]))),
                                        _ => 8,
                                    };
                                    let key = hash_of(&r);
                                    put(Kind::Line(r), id, key);
                                }
                            }
                        }
                        // (a day is named all over, and is no topic)
                        if !daily { for (kind, id, key) in loose { put(kind, id, key) } }
                        if l.unread > 0 { put(Kind::Say(Say::Unread(l.unread)), 9, 0) }
                        if !left_out.is_empty() { put(Kind::Say(Say::Copies), 13, hash_of(&left_out)) }
                    }
                }
            }
            (None, _) => {}
        }
        put(Kind::End, 10, 0);
        self.rows = rows;
        if self.cursor.is_some_and(|c| !self.rows.iter().any(|r| r.id == c)) { self.cursor = None }
    }

    /// The bodies and editors not drawn for the longest go, those of the last frame never.
    fn trim(&mut self) {
        fn oldest<T>(m: &mut HashMap<u64, T>, most: usize, frame: u64, used: impl Fn(&T) -> u64) {
            if m.len() <= most { return }
            let mut by: Vec<(u64, u64)> = m.iter().map(|(k, v)| (used(v), *k)).filter(|(u, _)| *u + 1 < frame).collect();
            by.sort();
            for (_, k) in by.into_iter().take(m.len() - most) { m.remove(&k); }
        }
        let frame = self.frame;
        oldest(&mut self.bodies, BODIES, frame, |b| b.used);
        oldest(&mut self.live, LIVE, frame, |l| l.used);
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        let (page, s) = (std::mem::take(&mut self.page), std::mem::take(&mut self.s));
        SESSIONS.with(|m| { let mut m = m.borrow_mut(); m.retain(|x| x.0 != page); m.push((page, s)); if m.len() > SESSIONS_KEPT { m.remove(0); } });
    }
}

impl Editor {
    /// The page's topic follows the library: asked for again when anything there moved since the last
    /// time (a save here, a listing after a change outside), whatever window did it.
    pub(super) fn sync_topic(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.topic { p.frame += 1; p.trim(); }
        // The caret back in the page's text: nothing stays selected in a card.
        if self.focus.is_focused(window) { self.topic_unselect(None, cx); }
        self.follow_topic_caret(window, cx);
        if self.embedded || self.flow.is_some() || self.doc_id.is_empty() || !self.markdown { return }
        let Some(store) = store(cx).filter(|s| !s.loading()) else { return };
        let blank = match &self.core.doc.blocks[..] { [] => true, [b] => b.text.is_empty() && b.children.is_empty() && b.kind == crate::model::BlockKind::Text, _ => false };
        let page_is = (blank, self.links.children.len(), self.links.hidden);
        if let Some(p) = &mut self.topic && p.page_is != page_is { p.page_is = page_is; p.build(); }
        let now = (self.doc_id.clone(), store.moved(&self.doc_id));
        if self.topic.as_ref().is_some_and(|p| p.page == now.0) { self.sync_loose(now.1, cx); }
        if self.topic_seen.as_ref() == Some(&now) { return }
        self.topic_seen = Some(now);
        let id = self.doc_id.clone();
        let Some(job) = store.with(Some(&id), |s| Ok(s.links_job(&id))).ok().flatten() else { self.topic = None; return };
        if self.topic.as_ref().is_none_or(|p| p.page != id) {
            let view = store.with(Some(&id), |s| Ok(s.topic_view(&id))).unwrap_or_default();
            self.topic = Some(Box::new(self.new_pane(id, view, page_is, window, cx)));
        }
        let Some(p) = &mut self.topic else { return };
        if p.asking { p.next = Some(job); return }
        p.asking = true;
        self.ask_topic(job, cx);
    }

    fn new_pane(&self, page: String, view: View, page_is: (bool, usize, bool), window: &mut Window, cx: &mut Context<Self>) -> Pane {
        let field = cx.new(|cx| Input::new(crate::l10n::tr("筛选：页面或文字", "Filter by page or words"), window, cx));
        let subs = vec![cx.subscribe_in(&field, window, |e, _, ev: &TextFieldEvent, window, cx| e.topic_field(ev, window, cx)), cx.observe(&field, |_, _, cx| cx.notify())];
        let s = SESSIONS.with(|m| m.borrow().iter().find(|x| x.0 == page).map(|x| x.1.clone())).unwrap_or_default();
        let mut p = Pane { page, s, view, cards: Rc::default(), lines: Rc::default(), loose: Default::default(), out: Rc::default(), keys: HashMap::new(), rows: vec![], kept: (0, 0), page_is, generation: 0, drawn: vec![], asking: false, next: None,
            reading: HashMap::new(), bodies: HashMap::new(), live: HashMap::new(), edits: HashMap::new(), active: None, held: HashSet::new(), gone: vec![], pressed: None, held_row: None, texts: HashMap::new(), texts_on_way: false, frame: 0, focus: cx.focus_handle().tab_stop(true), cursor: None, menu: None, filtering: false, field, lit: 0, at: Default::default(), _subs: subs };
        // As it was left, at once; what changed since follows.
        if let Some(l) = p.s.links.take() { p.take((*l).clone()); }
        p.build();
        p
    }

    fn ask_topic(&mut self, job: LinksJob, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut job = Some(job);
            while let Some(j) = job.take() {
                let got = cx.background_executor().spawn(async move { j.run() }).await;
                let Ok(next) = this.update(cx, |e, cx| e.topic_answered(got, cx)) else { break };
                job = next;
            }
        }).detach();
    }

    /// An answer: dropped when the library moved since it was asked for, and what to ask then returned.
    fn topic_answered(&mut self, got: Option<PageLinks>, cx: &mut Context<Self>) -> Option<LinksJob> {
        let p = self.topic.as_mut()?;
        if let Some(next) = p.next.take() { return Some(next) }
        p.asking = false;
        let links = got?;
        let moved = p.view.follow(&links.ids);
        p.take(links);
        p.build();
        self.look_at_edited(cx);
        if moved { self.keep_topic_view(cx); }
        self.read_topic_words(cx);
        cx.notify();
        None
    }

    fn keep_topic_view(&mut self, cx: &mut Context<Self>) {
        let (Some(p), Some(store)) = (&self.topic, store(cx)) else { return };
        if let Err(e) = store.with(Some(&p.page), |s| s.set_topic_view(&p.page, &p.view)) { log::warn!("{}: {e:#}", p.page); }
    }

    /// The list by another view: at once, or when the words it asks for have been read.
    fn set_topic_view(&mut self, f: impl FnOnce(&mut View), cx: &mut Context<Self>) {
        let Some(p) = &mut self.topic else { return };
        f(&mut p.view);
        if p.unread().is_empty() { p.build(); } else { p.generation += 1; }
        self.keep_topic_view(cx);
        self.read_topic_words(cx);
        cx.notify();
    }
    /// The same of what is only for this session.
    fn topic_session(&mut self, f: impl FnOnce(&mut Session), cx: &mut Context<Self>) {
        let Some(p) = &mut self.topic else { return };
        f(&mut p.s);
        p.build();
        cx.notify();
    }

    /// What every section says, read for a filter's words.
    fn read_topic_words(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.topic else { return };
        let of = p.unread();
        if of.is_empty() || p.texts_on_way { return }
        let (wants, keys) = wants(p, &of);
        let Some(job) = store(cx).and_then(|s| s.with(Some(&p.page), |s| Ok(s.sections_job(wants))).ok()) else { return };
        p.texts_on_way = true;
        cx.spawn(async move |this, cx| {
            let got: Vec<Vec<Arc<str>>> = cx.background_executor().spawn(async move { job.run().into_iter().map(|v| v.into_iter().map(|s| s.map(|s| s.text).unwrap_or_default()).collect()).collect() }).await;
            let _ = this.update(cx, |e, cx| {
                let Some(p) = &mut e.topic else { return };
                p.texts_on_way = false;
                for ((k, hash), t) in keys.into_iter().flatten().zip(got.into_iter().flatten()) { p.texts.insert(k, (hash, t)); }
                if p.unread().is_empty() { p.build(); } else { e.read_topic_words(cx); }
                cx.notify();
            });
        }).detach();
    }

    /// The section of the card at row `n` as last read, its page's others and the cards further on
    /// asked for with it when it, or one a few rows on, is not here as it is now.
    fn topic_body(&mut self, n: usize, key: u64, cx: &mut Context<Self>) -> Option<Option<Rc<Section>>> {
        let p = self.topic.as_mut()?;
        let due = |p: &Pane, i: usize| {
            let Some(Line { kind: Kind::Sent(Row::Card { card, .. }), id, .. }) = p.rows.get(i) else { return None };
            let hash = p.cards[*card].route.scope.hash;
            (p.bodies.get(id).is_none_or(|b| b.hash != hash) && p.reading.get(id) != Some(&hash)).then_some(*card)
        };
        let of: Vec<usize> = if (n..=n + AHEAD).any(|i| due(p, i).is_some()) { (n.saturating_sub(AHEAD)..p.rows.len()).filter_map(|i| due(p, i)).take(AT_ONCE).collect() } else { vec![] };
        let frame = p.frame;
        let had = p.bodies.get_mut(&key).map(|b| { b.used = frame; b.section.clone() });
        if of.is_empty() { return had }
        let (wants, keys) = wants(p, &of);
        let Some(job) = store(cx).and_then(|s| s.with(Some(&p.page), |s| Ok(s.sections_job(wants))).ok()) else { return had };
        for (k, h) in keys.iter().flatten() { p.reading.insert(*k, *h); }
        cx.spawn(async move |this, cx| {
            let got = cx.background_executor().spawn(async move { job.run() }).await;
            let _ = this.update(cx, |e, cx| {
                let Some(p) = &mut e.topic else { return };
                for ((k, hash), s) in keys.into_iter().flatten().zip(got.into_iter().flatten()) {
                    if p.reading.get(&k) == Some(&hash) { p.reading.remove(&k); }
                    if p.keys.contains_key(&k) { p.bodies.insert(k, Body { hash, section: s.map(Rc::new), used: p.frame }); }
                }
                cx.notify();
            });
        }).detach();
        had
    }

    /// The editor drawing card `key`, `width` wide: made when it comes near, given the section as it
    /// is now, let go of when it has been away for long.
    fn topic_live(&mut self, key: u64, section: &Rc<Section>, width: f32, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Editor>> {
        let p = self.topic.as_mut()?;
        let hash = p.bodies.get(&key)?.hash;
        let source = p.id_of(&p.card(key)?.source)?.clone();
        let none = HashSet::new();
        let opened = p.s.opened.get(&key).unwrap_or(&none);
        let frame = p.frame;
        let page = |opened: &HashSet<u64>| { let mut blocks = section.blocks.clone(); let more = list::fold(&mut blocks, opened); (Document { blocks, ..Default::default() }, more) };
        if let Some(l) = p.live.get_mut(&key) {
            l.used = frame;
            let changed = l.hash != hash || l.opened != opened.len();
            (l.hash, l.opened) = (hash, opened.len());
            let of = changed.then(|| page(opened));
            l.editor.update(cx, |e, cx| {
                if let Some((doc, more)) = of { e.embeds.know(&section.embeds); e.receive_markdown(&Core::new(doc), cx); if let Some(f) = &mut e.flow { f.more = more; } }
                if let Some(f) = &mut e.flow { f.width = width; }
            });
            return Some(l.editor.clone())
        }
        let (doc, more) = page(opened);
        let n = opened.len();
        let editor = cx.new(|cx| {
            let mut e = Editor::new(doc, 0, None, window, cx);
            (e.markdown, e.core.markdown, e.embedded) = (true, true, true);
            e.doc_id = source;
            e.focus = cx.focus_handle().tab_stop(false);
            e.flow = Some(Flow { width, more });
            e.embeds.know(&section.embeds);
            e.set_read_only(true, cx);
            e
        });
        let sub = cx.subscribe_in(&editor, window, move |e, ed, ev: &EditorEvent, window, cx| match ev {
            EditorEvent::ShowMore(part) => { let part = *part; e.topic_session(|s| { s.opened.entry(key).or_default().insert(part); }, cx) }
            EditorEvent::Changed => e.card_ticked(key, ed, window, cx),
            ev => { let from = ed.read(cx).doc_id.clone(); e.pass_on(&from, ev, cx) }
        });
        self.topic.as_mut()?.live.insert(key, Live { editor: editor.clone(), hash, opened: n, used: frame, _sub: sub });
        Some(editor)
    }

    /// The page the link of card `key` was said to mean (None: none, it is asked again): this computer's
    /// to remember. The card goes where it belongs, which a toast says.
    fn choose_topic(&mut self, key: u64, to: Option<String>, cx: &mut Context<Self>) {
        let (Some(p), Some(store)) = (&self.topic, store(cx)) else { return };
        let Some(c) = p.card(key).cloned() else { return };
        let Some(source) = p.id_of(&c.source).cloned() else { return };
        let page = p.page.clone();
        let id = to.as_ref().and_then(|t| p.id_of(t)).cloned();
        if to.is_some() && id.is_none() { return }
        if let Err(e) = store.with(Some(&page), |s| s.choose_link(&source, &c.route.target, id.as_deref())) { return self.toast(&crate::l10n::diagnostic(&format!("{e:#}")), cx) }
        self.topic_seen = None;
        if let Some(to) = to.filter(|_| id.as_ref() != Some(&page)) {
            let me = cx.entity().downgrade();
            let (name, target, to) = (list::stem(&c.source), &c.route.target, to.strip_suffix(".md").unwrap_or(&to));
            let t = crate::localized_format!("「{name}」里的 [[{target}]] 现在指向 {to}", "[[{target}]] in {name} now means {to}");
            self.toast_with(crate::design::Toast::new(crate::editor_ui::ToastKind::Success, t).action(crate::l10n::tr("撤销", "Undo"), move |_, cx| { let _ = me.update(cx, |e, cx| {
                if let Some(s) = self::store(cx) && s.with(Some(&page), |s| s.choose_link(&source, &c.route.target, None)).is_ok() { e.topic_seen = None; cx.notify(); }
            }); }), cx);
        }
        cx.notify();
    }

    // ---- filters

    /// What the filter's field offers: its words, the daily notes, then the pages it matches, each with how many sections.
    fn topic_offers(&self, cx: &App) -> Vec<(What, usize)> {
        let Some(p) = &self.topic else { return vec![] };
        let q = p.field.read(cx).query().trim().to_lowercase();
        let mut out = vec![];
        if !q.is_empty() { out.push((What::Words(q.clone()), 0)); }
        let had = |w: &What| p.view.filters.iter().any(|f| f.what == *w);
        let days = p.cards.iter().filter(|c| c.date.is_some()).count();
        if days > 0 && days < p.cards.len() && (q.is_empty() || crate::l10n::tr("日记", "Daily notes").to_lowercase().contains(&q)) { out.push((What::Daily, days)); }
        for (path, n) in list::pages(&p.cards) {
            // (most pages are a daily note with a section or two: found by typing)
            if q.is_empty() && !p.cards.iter().any(|c| c.with.contains(&path)) || !q.is_empty() && !list::stem(&path).to_lowercase().contains(&q) { continue }
            out.push((What::Page { id: p.id_of(&path).cloned().unwrap_or_default(), path }, n));
            if out.len() >= 40 { break }
        }
        out.retain(|(w, _)| !had(w));
        out
    }

    fn add_topic_filter(&mut self, what: What, not: bool, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.topic { p.lit = 0; p.field.update(cx, |f, cx| f.set_text("", cx)); }
        self.set_topic_view(|v| v.filters.push(Filter { what, not }), cx);
    }

    fn topic_field(&mut self, ev: &TextFieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.topic_offers(cx).len();
        let Some(p) = &mut self.topic else { return };
        match ev {
            TextFieldEvent::Changed => { p.lit = 0; p.menu = Some(PaneMenu::Pages); }
            TextFieldEvent::Up | TextFieldEvent::Down if p.menu.is_none() => p.menu = Some(PaneMenu::Pages),
            TextFieldEvent::Up if n > 0 => p.lit = (p.lit + n - 1) % n,
            TextFieldEvent::Down if n > 0 => p.lit = (p.lit + 1) % n,
            TextFieldEvent::Submit | TextFieldEvent::ShiftSubmit => {
                let lit = p.lit;
                if let Some((w, _)) = self.topic_offers(cx).into_iter().nth(lit) { self.add_topic_filter(w, matches!(ev, TextFieldEvent::ShiftSubmit), cx); }
            }
            TextFieldEvent::Cancel => { let had = p.menu.take().is_some(); if !had { return self.show_topic_filters(false, window, cx) } }
            _ => {}
        }
        cx.notify();
    }

    /// The filters' row opened, its field taking the keys, or closed (it stays while there are filters).
    fn show_topic_filters(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.topic else { return };
        (p.filtering, p.menu) = (on, on.then_some(PaneMenu::Pages));
        p.build();
        if on { let f = p.field.read(cx).focus_handle(cx); window.focus(&f, cx); } else { window.focus(&p.focus.clone(), cx); }
        cx.notify();
    }

    /// Esc with a menu of the pane open and the caret in the page. True: there was one.
    pub(super) fn close_topic_menu(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let had = self.topic.as_mut().is_some_and(|p| p.menu.take().is_some());
        if had { cx.notify(); }
        had
    }

    #[cfg(feature = "devtools")]
    pub(super) fn topic_probe(&self, needle: &str, cx: &App) -> Option<Bounds<Pixels>> {
        let p = self.topic.as_ref()?;
        p.edits.values().filter_map(|e| e.probe(needle, p.frame, cx)).next().or_else(|| p.live.values().filter(|l| l.used + 1 >= p.frame).find_map(|l| l.editor.read(cx).text_probe(needle, cx)))
    }

    // ---- as rows of the page

    /// The conflict copies of the page here, by name, and the id each has in the library.
    fn page_copies(&self) -> Vec<(String, Option<String>)> {
        let Some(l) = self.topic.as_ref().filter(|p| p.page == self.doc_id).and_then(|p| p.s.links.as_ref()) else { return vec![] };
        l.copies.iter().map(|c| (c.clone(), l.ids.get(c).cloned())).collect()
    }
    /// Moves with what is said of them over the page.
    pub(super) fn copies_key(&self) -> u64 { let c = self.page_copies(); if c.is_empty() { 0 } else { hash_of(c) } }
    /// Said over the page: OneDrive kept another version of it beside it, and what is only in that shows nowhere else.
    pub(super) fn copies_notice(&self, cx: &mut Context<Self>) -> Option<Div> {
        let of = self.page_copies();
        (!of.is_empty()).then(|| copies_line("page-copy", crate::l10n::tr("OneDrive 给这篇笔记另存了冲突副本，里面的内容不会出现在主题页和日记流里：", "OneDrive kept a conflict copy of this note. What is in it shows in no topic and not among the days:"), of, cx))
    }

    pub(super) fn topic_generation(&self) -> u64 { self.topic.as_ref().map_or(0, |p| p.generation | 1 << 63) }
    pub(super) fn topic_row_keys(&self, seed: u64) -> Vec<u64> { self.topic.iter().flat_map(|p| p.rows.iter().map(|r| hash_of((seed, r.key)))).collect() }
    pub(super) fn list_topic_rows(&mut self) {
        let Some(p) = &mut self.topic else { return };
        self.items_topic = p.rows.len();
        self.items.extend((0..p.rows.len()).map(super::render::Item::Topic));
        if p.drawn.len() != p.rows.len() || p.drawn.iter().zip(&p.rows).any(|(a, b)| *a != b.id) { p.drawn = p.rows.iter().map(|r| r.id).collect(); }
    }
    /// What is sent to the page is on its way: a place among it is to be waited for.
    pub(super) fn topic_waits(&self) -> bool { self.topic.as_ref().is_some_and(|p| p.asking) || self.topic_seen.is_none() && self.markdown && self.flow.is_none() }

    /// The row at the view's top, when it is one of the topic's, and those after it, by id; how far into it the view starts.
    pub(super) fn topic_top(&self) -> Option<(Vec<u64>, Pixels)> {
        let p = self.topic.as_ref()?;
        let top = self.list.logical_scroll_top();
        let n = top.item_ix.checked_sub(self.item_keys.len().checked_sub(p.drawn.len() + self.items_days)?)?;
        (n < p.drawn.len()).then(|| (p.drawn[n..].to_vec(), top.offset_in_item))
    }
    /// Where that row is now, or the first after it that is still there.
    pub(super) fn topic_put_back(&self, (ids, into): (Vec<u64>, Pixels)) -> Option<(usize, Pixels)> {
        let at: HashMap<u64, usize> = self.topic.as_ref()?.rows.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
        ids.iter().enumerate().find_map(|(k, id)| Some((*at.get(id)?, if k == 0 { into } else { px(0.) })))
    }
}

/// The sections of the cards at `of`, by the page they are in, and each one's key and content asked for.
#[allow(clippy::type_complexity)]
fn wants(p: &Pane, of: &[usize]) -> (Vec<Want>, Vec<Vec<(u64, u64)>>) {
    let (mut wants, mut keys): (Vec<Want>, Vec<Vec<(u64, u64)>>) = (vec![], vec![]);
    for &i in of {
        let c = &p.cards[i];
        let page = p.source_key(&c.source);
        let at = wants.iter().position(|w| w.page == page).unwrap_or_else(|| { wants.push(Want { page, keys: vec![] }); keys.push(vec![]); wants.len() - 1 });
        wants[at].keys.push(c.route.scope.clone());
        keys[at].push((p.card_key(c), c.route.scope.hash));
    }
    (wants, keys)
}
