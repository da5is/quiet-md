//! A section edited in its card (docs/design/obsidian-vault.md, 5.2): an `Editor` of just that scope of its page's
//! document (`linked::open_scope`, `fdl_core::editor::scope`), drawn where the read-only one was. What is
//! typed goes to the page it is in and nowhere else; the card stays as it is until the caret leaves it.

use super::*;
use crate::design::{Button, ButtonSize, StatusDot, color, text};
use crate::editor::core::{Pos, Seg, Selection, block_at};
use crate::editor::attach::Spot;
use crate::editor::linked;
use crate::editor_ui::{TipExt, ui_text};
use crate::ui::icon;
use crate::l10n::tr;
use crate::model::{Block, BlockKind};
use crate::shell::OpenIn;
use fdl_core::sections::{Part, Place, ScopeKey};
use gpui::prelude::FluentBuilder;
use std::cell::Cell;
use std::time::Duration;

/// Cards edited and left are kept as they are, their history with them, for this many.
const LEFT: usize = 8;
/// A save comes this long after the last letter, and no later than so many times that after the first: that of a page
/// of a million characters takes some 100 ms, which is not to be in the middle of a word.
const SAVE_AFTER: Duration = Duration::from_millis(800);
const SAVE_BY: u32 = 6;

pub(super) struct Edit {
    pub editor: Entity<Editor>,
    /// The section's heading, which is not edited here.
    head: Option<Entity<Editor>>,
    /// The page it is in, by id.
    source: String,
    /// The card as it was listed when the caret came: how it is listed until it leaves.
    card: Card,
    /// What finds the scope, and where it is, in its page as it is now.
    now: Option<(ScopeKey, Place)>,
    /// A save is on its way.
    pending: Rc<Cell<bool>>,
    /// Said why the heading, or the item's link, can't be changed here.
    hint: bool,
    used: u64,
    _subs: Vec<Subscription>,
}

/// Where in a card's section the caret goes: the block's place, and how far in it; the other end of a selection.
#[derive(Clone, Debug)]
pub(super) struct At { head: (Vec<Seg>, usize), anchor: (Vec<Seg>, usize) }

/// What opening a card is for.
#[derive(Clone, Debug)]
pub(super) enum For { /// The caret at a place, or at its start.
    Caret(Option<At>), /// The task at this place ticked, or not any more; the keys stay where they are.
    Tick(Vec<Seg>), /// Files dropped on it, to be put there.
    Files(Vec<std::path::PathBuf>, Spot) }

impl Pane {
    /// The card stays where it is and as it is: the caret is in it, or it has what its page has not taken.
    fn holds(&self, key: u64, cx: &App) -> bool { self.active == Some(key) || self.edits.get(&key).is_some_and(|e| e.kept(cx)) }

    /// The cards of `links` as they are listed while some are edited: those the caret is in as they were, where they were; the
    /// parts of one that would be cards of their own not yet. The ones left go by what they are called now, or with their card.
    pub(super) fn pin(&mut self, cards: &mut Vec<Card>, ids: &mut HashMap<String, String>) {
        let mut was: Vec<(usize, u64)> = self.keys.iter().filter(|(_, i)| **i < self.cards.len()).map(|(k, i)| (*i, *k)).collect();
        was.sort();
        let was: Vec<u64> = was.into_iter().map(|x| x.1).collect();
        let held: Vec<u64> = self.edits.keys().copied().filter(|k| self.held.contains(k)).collect();
        for key in held {
            let e = self.edits.get_mut(&key).unwrap();
            let of = |c: &Card, ids: &HashMap<String, String>| ids.get(&c.source) == Some(&e.source);
            let same = |c: &Card| e.now.as_ref().is_some_and(|(k, _)| { let s = &c.route.scope; s.part == k.part && s.text == k.text && s.nth == k.nth && s.crumbs == k.crumbs });
            let at = cards.iter().position(|c| of(c, ids) && same(c));
            // (its page renamed: under its new name)
            if let Some(c) = at.map(|i| &cards[i]).or_else(|| cards.iter().find(|c| of(c, ids))) { e.card.source.clone_from(&c.source); e.card.date = c.date; }
            else if let Some((path, _)) = ids.iter().find(|(_, id)| **id == e.source) { e.card.source.clone_from(path); }
            ids.entry(e.card.source.clone()).or_insert_with(|| e.source.clone());
            let card = e.card.clone();
            match at {
                Some(i) => cards[i] = card,
                None => {
                    let old = was.iter().position(|k| *k == key).unwrap_or(0);
                    let i = was[..old].iter().rev().find_map(|k| cards.iter().position(|c| list::key(c, ids.get(&c.source)) == *k)).map_or(0, |i| i + 1);
                    cards.insert(i, card);
                }
            }
            if let Some((_, place)) = &e.now {
                let source = e.source.clone();
                cards.retain(|c| ids.get(&c.source) != Some(&source) || list::key(c, ids.get(&c.source)) == key || c.route.at == *place || !place.holds(&c.route.at));
            }
        }
        // The others: a card of what each is called now.
        for key in self.edits.keys().copied().filter(|k| !self.held.contains(k)).collect::<Vec<_>>() {
            let e = self.edits.remove(&key).unwrap();
            let to = cards.iter().find(|c| ids.get(&c.source) == Some(&e.source) && e.now.as_ref().is_some_and(|(k, _)| { let s = &c.route.scope; s.part == k.part && s.text == k.text && s.nth == k.nth && s.crumbs == k.crumbs }));
            match to.map(|c| (list::key(c, ids.get(&c.source)), c.clone())) {
                Some((to, card)) if !self.edits.contains_key(&to) => { if self.cursor == Some(key) { self.cursor = Some(to); } self.edits.insert(to, Edit { card, ..e }); }
                _ => self.gone.push(e),
            }
        }
    }
}

impl Edit {
    /// Where `needle` is drawn in it, for scripts.
    #[cfg(feature = "devtools")]
    pub(super) fn probe(&self, needle: &str, frame: u64, cx: &App) -> Option<Bounds<Pixels>> { if self.used + 1 < frame { return None } self.head.iter().chain([&self.editor]).find_map(|e| e.read(cx).text_probe(needle, cx)) }
    fn lost(&self, cx: &App) -> bool { self.editor.read(cx).core.scope_lost().is_some() }
    /// What is typed is only here: its page has not taken it.
    fn kept(&self, cx: &App) -> bool { if self.lost(cx) { self.editor.read(cx).core.scope_typed() } else { self.pending.get() || linked::why_not(&self.source, self.editor.read(cx)).is_some() } }
}

/// Where `p` is in `e`, a card's read-only editor, as the editor of the scope has it. None: in the section's heading.
fn place(e: &Editor, part: Part, p: Pos) -> Option<(Vec<Seg>, usize)> {
    let mut path = e.core.path(p.block)?;
    if part != Part::Item { let Some(Seg::Child(i @ 1..)) = path.first_mut() else { return None }; *i -= 1; }
    Some((path, p.offset))
}

/// The save of page `id` from `editor`, and what the card shows after it.
fn save(id: &str, editor: &Entity<Editor>, page: &WeakEntity<Editor>, cx: &mut App) {
    let saved = linked::save(id, editor, cx);
    let _ = page.update(cx, |e, cx| {
        e.end_split_cards(cx);
        e.sync_topic_edits(cx);
        if let Some(s) = saved { cx.emit(EditorEvent::NoteSaved(Box::new(s))); }
        cx.notify();
    });
}

/// A card's editor that is not shown any more: written if it is not, then forgotten.
fn retire(e: Edit, page: WeakEntity<Editor>, cx: &mut App) {
    cx.defer(move |cx| {
        if e.pending.replace(false) { save(&e.source, &e.editor, &page, cx); }
        linked::close(&e.source, &e.editor, cx);
    });
}

impl Editor {
    /// Card `key` edited, or a task in it ticked: at once when it was edited before, else once its page is read.
    pub(super) fn edit_card(&mut self, key: u64, what: For, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.topic else { return };
        if p.edits.contains_key(&key) { return self.enter_card(key, what, window, cx) }
        let Some(card) = p.card(key).cloned() else { return };
        let Some(source) = p.id_of(&card.source).cloned() else { return };
        let locked = store(cx).is_none_or(|s| s.listed(|tops| tops.iter().flat_map(|r| &r.1).any(|e| e.id == source && (e.meta.locked || e.meta.reading || e.meta.read_only_file()))));
        if locked { if let Some(l) = p.live.get(&key) { l.editor.clone().update(cx, |e, cx| e.read_only_toast(cx)); } return }
        // Another view of the page may be in this window, which can't be asked while it is handling this.
        let (me, window) = (cx.weak_entity(), window.window_handle());
        cx.defer(move |cx| {
            // (what is typed in another card of it, left by this press, is saved, or is that card's alone: a `%%` open there hides the headings below)
            linked::settle(&source, cx);
            let peer = linked::peer(&source, cx);
            let _ = window.update(cx, |_, window, cx| me.update(cx, |e, cx| if e.begin_edit(key, &card, &source, peer, window, cx) { e.enter_card(key, what, window, cx) }));
        });
    }

    fn begin_edit(&mut self, key: u64, card: &Card, source: &str, peer: Option<Entity<Editor>>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(p) = &self.topic else { return false };
        if p.edits.contains_key(&key) { return true }
        let none = HashSet::new();
        // What the card leaves out at its end stays out: nothing that is not seen is edited.
        let section = p.bodies.get(&key).and_then(|b| b.section.clone());
        let (hidden, more) = section.as_ref().map_or((0, vec![]), |s| {
            let mut blocks = s.blocks.clone();
            let all = list::fold(&mut blocks, p.s.opened.get(&key).unwrap_or(&none));
            let item = (card.route.scope.part == Part::Item).then(|| blocks.first().map(|b| b.id)).flatten();
            all.into_iter().find(|m| m.of == item).map_or((0, vec![]), |m| (m.hidden, vec![m]))
        });
        let width = p.live.get(&key).and_then(|l| l.editor.read(cx).flow.as_ref().map(|f| f.width)).unwrap_or(600.);
        let editor = match linked::open_scope(source, &card.route.scope, hidden, peer, window, cx) {
            Ok(e) => e,
            Err(e) => {
                // The list is behind its page: it is asked for again.
                log::info!("{source}: {e:#}");
                self.topic_seen = None;
                self.toast_kind(crate::editor_ui::ToastKind::Info, tr("这一段在笔记里变了，正在重新读取", "This section changed in its note and is being read again"), cx);
                cx.notify();
                return false
            }
        };
        let head = editor.read(cx).core.scope_heading().cloned().map(|b| cx.new(|cx| {
            let mut e = Editor::new(Document { blocks: vec![Block { folded: false, ..b.fresh_ids() }], ..Default::default() }, 0, None, window, cx);
            (e.markdown, e.core.markdown, e.embedded) = (true, true, true);
            e.doc_id = source.to_string();
            e.focus = cx.focus_handle().tab_stop(false);
            e.flow = Some(Flow { width, more: vec![] });
            e.set_read_only(true, cx);
            e
        }));
        editor.update(cx, |e, cx| {
            e.embedded = true;
            e.focus = cx.focus_handle().tab_stop(false);
            if let Some(s) = &section { e.embeds.know(&s.embeds); }
            let of = e.core.scope_item();
            e.flow = Some(Flow { width, more: more.into_iter().map(|m| More { of, ..m }).collect() });
        });
        let pending = Rc::new(Cell::new(false));
        let mut subs = vec![{
            let (id, pending, me) = (source.to_string(), pending.clone(), cx.weak_entity());
            let edits = Rc::new(Cell::new(0u32));
            cx.subscribe_in(&editor, window, move |e, ed, ev: &EditorEvent, _, cx| match ev {
                EditorEvent::Changed => {
                    if let Some(x) = e.edit_of(ed.entity_id()) { x.hint = false; }
                    let (id, ed, pending, me) = (id.clone(), ed.clone(), pending.clone(), me.clone());
                    // (the page may be open in this window too, which is being updated now)
                    let due = !pending.replace(true);
                    edits.set(edits.get().wrapping_add(1));
                    let edits = edits.clone();
                    cx.defer(move |cx| {
                        linked::mirror(&id, &ed, cx);
                        if due { cx.spawn(async move |cx| {
                            for _ in 0..SAVE_BY {
                                let n = edits.get();
                                cx.background_executor().timer(SAVE_AFTER).await;
                                if n == edits.get() || !pending.get() { break }
                            }
                            cx.update(|cx| if pending.replace(false) { save(&id, &ed, &me, cx) });
                        }).detach(); }
                    });
                    cx.notify();
                }
                EditorEvent::Save => { let (id, ed, pending, me) = (id.clone(), ed.clone(), pending.clone(), me.clone()); cx.defer(move |cx| { pending.set(false); save(&id, &ed, &me, cx) }); }
                EditorEvent::Refused => { if let Some(x) = e.edit_of(ed.entity_id()) { x.hint = true; } cx.notify(); }
                EditorEvent::CaretAt(at) => e.show_card_caret(ed, *at, cx),
                EditorEvent::ShowMore(part) => {
                    let part = *part;
                    ed.update(cx, |e, cx| { e.core.show_all(); if let Some(f) = &mut e.flow { f.more.clear(); } cx.notify(); });
                    e.topic_session(|s| { s.opened.entry(key).or_default().insert(part); }, cx);
                }
                EditorEvent::CloudPick(record, keep) => linked::pick(&id, ed, record.clone(), *keep, cx),
                ev => e.pass_on(&id, ev, cx),
            })
        }];
        if let Some(h) = &head {
            let id = source.to_string();
            subs.push(cx.subscribe_in(h, window, move |e, _, ev: &EditorEvent, _, cx| e.pass_on(&id, ev, cx)));
        }
        let now = editor.read(cx).core.scope_now();
        let Some(p) = &mut self.topic else { return false };
        let frame = p.frame;
        p.edits.insert(key, Edit { editor, head, source: source.to_string(), card: card.clone(), now, pending, hint: false, used: frame, _subs: subs });
        p.live.remove(&key);
        true
    }

    fn enter_card(&mut self, key: u64, what: For, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.topic.as_ref().and_then(|p| p.edits.get(&key)) else { return };
        let ed = e.editor.clone();
        match what {
            For::Caret(at) => {
                if let Some(p) = &mut self.topic { p.cursor = Some(key); p.menu = None; }
                self.topic_unselect(Some(key), cx);
                ed.update(cx, |e, cx| {
                    if let Some(at) = at {
                        let pos = |(path, offset): (Vec<Seg>, usize)| Some(Pos::new(block_at(&e.core.doc.blocks, &path)?.id, offset));
                        if let (Some(anchor), Some(head)) = (pos(at.anchor), pos(at.head)) { e.core.sel = Selection { anchor, head }; e.core.fix_selection(); }
                    }
                    window.focus(&e.focus, cx);
                    e.restart_blink(window, cx);
                    // (all it shows may be a little lower than it was: a list cut short is whole now)
                    e.autoscroll = true;
                    cx.notify();
                });
            }
            For::Files(paths, spot) => ed.update(cx, |e, cx| e.take_files(&paths, &spot, window, cx)),
            For::Tick(path) => {
                ed.update(cx, |e, cx| if let Some(b) = block_at(&e.core.doc.blocks, &path).filter(|b| matches!(b.kind, BlockKind::Todo { .. })).map(|b| b.id) {
                    e.core.toggle_todo(b);
                    e.changed_preserving_viewport(window, cx);
                    // in the page at once
                    cx.emit(EditorEvent::Save);
                });
            }
        }
        cx.notify();
    }

    /// The card listed at row `n`, and its editor, whichever it has.
    pub(in crate::editor) fn card_at_row(&self, n: usize) -> Option<u64> { self.topic.as_ref()?.rows.get(n).filter(|r| matches!(r.kind, Kind::Sent(Row::Card { .. }))).map(|r| r.id) }
    pub(in crate::editor) fn card_editor(&self, key: u64) -> Option<Entity<Editor>> { let p = self.topic.as_ref()?; p.edits.get(&key).map(|e| &e.editor).or(p.live.get(&key).map(|l| &l.editor)).cloned() }

    /// Files dropped on card `key`, `at` in the editor drawn there: into its section, in the note it is in.
    pub(in crate::editor) fn card_dropped(&mut self, key: u64, paths: &[std::path::PathBuf], at: &dyn Fn(&Editor) -> Spot, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(ed), Some(p)) = (self.card_editor(key), &self.topic) else { return };
        let mut spot = at(ed.read(cx));
        // (the read-only one has the section's heading too, which the one edited has not)
        if !p.edits.contains_key(&key) && p.card(key).is_some_and(|c| c.route.scope.part != Part::Item) && let Spot::At(path, _) = &mut spot {
            match path.first_mut() { Some(Seg::Child(i @ 1..)) => *i -= 1, _ => spot = Spot::Start }
        }
        self.edit_card(key, For::Files(paths.to_vec(), spot), window, cx);
    }

    /// The editor of the card the caret is in.
    pub(in crate::editor) fn card_edited(&self) -> Option<Entity<Editor>> { let p = self.topic.as_ref()?; Some(p.edits.get(&p.active?)?.editor.clone()) }

    /// What a section's editor asks that is the page's to ask, from page `id`, which it is in.
    pub(in crate::editor) fn pass_on(&mut self, id: &str, ev: &EditorEvent, cx: &mut Context<Self>) {
        cx.emit(match ev {
            EditorEvent::OpenRelative(url, how) => EditorEvent::OpenRelativeFrom(id.to_string(), url.clone(), *how),
            EditorEvent::FollowLink(url, how) => EditorEvent::FollowLink(url.clone(), *how),
            EditorEvent::OpenDoc(id, how) => EditorEvent::OpenDoc(id.clone(), *how),
            EditorEvent::OpenDocAt(id, at, how) => EditorEvent::OpenDocAt(id.clone(), *at, *how),
            EditorEvent::OpenPath(p) => EditorEvent::OpenPath(p.clone()),
            EditorEvent::OpenFile(p) => EditorEvent::OpenFile(p.clone()),
            EditorEvent::Search(q) => EditorEvent::Search(q.clone()),
            EditorEvent::LibraryChanged => EditorEvent::LibraryChanged,
            EditorEvent::NoteSaved(n) => EditorEvent::NoteSaved(n.clone()),
            _ => return,
        });
    }

    fn edit_of(&mut self, id: EntityId) -> Option<&mut Edit> { self.topic.as_mut()?.edits.values_mut().find(|e| e.editor.entity_id() == id) }

    /// A press in card `key`'s read-only section let go of: the caret goes there, in the page's own text. A link followed is only that.
    pub(super) fn card_released(&mut self, key: u64, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.topic else { return };
        if p.pressed.take() != Some(key) || p.edits.contains_key(&key) { return }
        let (Some(l), Some(c)) = (p.live.get(&key), p.card(key)) else { return };
        let (e, part) = (l.editor.read(cx), c.route.scope.part);
        if !e.sel_in_text() || e.link_under(at).is_some() || e.tag_under(at).is_some() { return }
        let (head, anchor) = (place(e, part, e.core.sel.head), place(e, part, e.core.sel.anchor));
        // (words of the heading selected are for copying)
        if head.is_none() && !e.core.sel.is_collapsed() { return }
        let hint = head.is_none();
        let at = head.zip(anchor).map(|(head, anchor)| At { head, anchor });
        self.edit_card(key, For::Caret(at), window, cx);
        if hint { self.hint_soon(key, window, cx); }
    }

    /// The heading pressed: what it is said, once the card is edited.
    fn hint_soon(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        let (me, window) = (cx.weak_entity(), window.window_handle());
        cx.defer(move |cx| { let _ = window.update(cx, |_, _, cx| me.update(cx, |e, cx| if let Some(x) = e.topic.as_mut().and_then(|p| p.edits.get_mut(&key)) { x.hint = true; cx.notify() })); });
    }

    /// A read-only section changed all the same: a task's box pressed ticks it in its page.
    pub(super) fn card_ticked(&mut self, key: u64, ed: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        let part = self.topic.as_ref().and_then(|p| p.card(key)).map(|c| c.route.scope.part);
        let e = ed.read(cx);
        let mut at = None;
        if let Some(was) = &e.ro_doc { e.core.doc.for_each_block(|b| if let BlockKind::Todo { done } = b.kind && crate::editor::core::find_path(&was.blocks, b.id).and_then(|p| block_at(&was.blocks, &p)).is_some_and(|w| w.kind == BlockKind::Todo { done: !done }) { at = Some(Pos::new(b.id, 0)); }); }
        let at = at.zip(part).and_then(|(p, part)| place(e, part, p));
        let Some((path, _)) = at else { ed.update(cx, |e, cx| { e.reject_read_only_edit(cx); }); return };
        ed.update(cx, |e, _| if let Some(doc) = e.ro_doc.clone() { e.core.restore(doc) });
        self.edit_card(key, For::Tick(path), window, cx);
    }

    /// What each card edited is called now, where it is and whether it holds; those that have nothing to show for are let go of.
    pub(super) fn sync_topic_edits(&mut self, cx: &mut Context<Self>) {
        let me = cx.weak_entity();
        let Some(p) = &mut self.topic else { return };
        for e in p.edits.values_mut() { let c = &e.editor.read(cx).core; if c.scope_lost().is_none() { e.now = c.scope_now().map(|(k, _)| k).zip(whole_place(c)); } }
        p.held = p.edits.keys().copied().filter(|k| p.holds(*k, cx)).collect();
        // One whose section is gone, with nothing typed in it since: as the list has it.
        let bare: Vec<u64> = p.edits.iter().filter(|(k, e)| !p.held.contains(k) && e.lost(cx)).map(|(k, _)| *k).collect();
        let mut gone: Vec<Edit> = bare.iter().filter_map(|k| p.edits.remove(k)).collect();
        gone.append(&mut p.gone);
        // Those left the longest ago, out of view.
        let mut left: Vec<(u64, u64)> = p.edits.iter().filter(|(k, e)| !p.held.contains(k) && e.used + 1 < p.frame).map(|(k, e)| (e.used, *k)).collect();
        left.sort();
        let most = left.len().saturating_sub(LEFT);
        gone.extend(left.into_iter().take(most).filter_map(|(_, k)| p.edits.remove(&k)));
        for e in gone { retire(e, me.clone(), cx); }
    }

    /// Follows the caret from card to card, each frame: one it left is saved, and listed by the rules again.
    pub(super) fn follow_topic_caret(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.topic else { return };
        if p.edits.is_empty() && p.active.is_none() { return }
        let now = p.edits.iter().find(|(_, e)| e.editor.read(cx).focus.contains_focused(window, cx)).map(|(k, _)| *k);
        if now == p.active { return }
        let left = std::mem::replace(&mut p.active, now);
        p.held = p.edits.keys().copied().filter(|k| p.holds(*k, cx)).collect();
        // (the card the caret comes to is held as it is listed now)
        let card = now.and_then(|k| p.card(k).cloned());
        if let Some(c) = card && let Some(e) = now.and_then(|k| p.edits.get_mut(&k)) { e.card = c; }
        let Some(key) = left else { return };
        let me = cx.weak_entity();
        cx.defer(move |cx| {
            let Ok(Some((id, ed, pending))) = me.update(cx, |e, _| { let x = e.topic.as_mut()?.edits.get_mut(&key)?; x.hint = false; Some((x.source.clone(), x.editor.clone(), x.pending.clone())) }) else { return };
            if pending.replace(false) { save(&id, &ed, &me, cx); }
            ed.update(cx, |e, cx| { e.core.clear_block_sel(); e.core.sel = Selection::caret(e.core.sel.head); cx.notify(); });
            let _ = me.update(cx, |e, cx| { e.end_split_cards(cx); e.sync_topic_edits(cx); e.list_topic_again(cx); });
        });
    }

    /// A card the caret has left follows the rules again: one split by a heading typed in it shows only its own part, once the other is in the file too.
    fn end_split_cards(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.topic else { return };
        for (_, x) in p.edits.iter().filter(|(k, _)| p.active != Some(**k)) {
            let c = &x.editor.read(cx).core;
            if !c.scope_split() || c.scope_typed() { continue }
            x.editor.update(cx, |e, cx| { e.core.end_scope(); e.vim.reset_for_document(); cx.notify(); });
        }
    }

    /// The list again from what the index said last, those left where they belong.
    fn list_topic_again(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.topic else { return };
        if let Some(l) = p.s.links.take() { p.take((*l).clone()); p.build(); }
        self.sync_topic_edits(cx);
        cx.notify();
    }

    /// The library moved: the pages of the cards edited are looked at, then the list may be taken in.
    pub(super) fn look_at_edited(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.topic else { return };
        let mut of: Vec<String> = p.edits.values().map(|e| e.source.clone()).collect();
        of.sort(); of.dedup();
        if of.is_empty() { return }
        let me = cx.weak_entity();
        cx.defer(move |cx| {
            for id in of { linked::look(&id, cx); }
            let _ = me.update(cx, |e, cx| { e.sync_topic_edits(cx); e.list_topic_again(cx); });
        });
    }

    /// The row the caret is in is drawn wherever the page is scrolled to, so the keys still reach it (`ListState::splice_focusable`).
    pub(in crate::editor) fn hold_topic_row(&mut self, cx: &App) {
        let Some(p) = &mut self.topic else { return };
        let row = p.active.and_then(|k| Some((p.rows.iter().position(|r| r.id == k)?, p.edits.get(&k)?.editor.read(cx).focus.clone())));
        let Some((i, focus)) = row else { p.held_row = None; return };
        let Some(ix) = (self.item_keys.len()).checked_sub(p.rows.len() + self.items_days).map(|n| n + i) else { return };
        let now = Some((ix, self.item_keys.get(ix).copied().unwrap_or(0)));
        if p.held_row == now { return }
        p.held_row = now;
        let top = self.list.logical_scroll_top();
        self.list.splice_focusable(ix..ix + 1, [Some(focus)]);
        if top.item_ix == ix { self.list.scroll_to(top); }
    }

    /// The caret of the section drawn by `ed` brought into view; its card first, when the page is scrolled away from it.
    fn show_card_caret(&mut self, ed: &Entity<Editor>, at: Bounds<Pixels>, cx: &mut Context<Self>) {
        let Some(p) = &self.topic else { return };
        let Some(key) = p.edits.iter().find(|(_, e)| e.editor == *ed).map(|(k, _)| *k) else { return };
        let Some(ix) = p.rows.iter().position(|r| r.id == key).map(|i| self.items.len() - self.items_days - p.rows.len() + i) else { return };
        let view = self.list.viewport_bounds();
        let margin = px(40.);
        if self.list.bounds_for_item(ix).is_none_or(|b| !b.intersects(&view)) {
            // drawn out of its place: how far down its card is known, not where that is
            let down = at.top() - ed.read(cx).content_origin.get().y - view.size.height / 3.;
            self.list.scroll_to(ListOffset { item_ix: ix, offset_in_item: down.max(px(0.)) });
            ed.update(cx, |e, cx| { e.autoscroll = true; cx.notify() });
            return cx.notify()
        }
        let d = if at.top() < view.top() + margin { at.top() - view.top() - margin } else if at.bottom() > view.bottom() - margin { (at.bottom() - view.bottom() + margin).min(at.top() - view.top() - margin) } else { px(0.) };
        if d != px(0.) { self.list.scroll_by(d); cx.notify(); }
    }

    /// Card `key`'s section while it is edited, `width` wide; None: it is not.
    pub(super) fn topic_edited(&mut self, key: u64, width: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.topic.as_mut()?;
        let (frame, active) = (p.frame, p.active == Some(key));
        let e = p.edits.get_mut(&key)?;
        e.used = frame;
        let (editor, head, hint, source) = (e.editor.clone(), e.head.clone(), e.hint, e.source.clone());
        for ed in head.iter().chain([&editor]) { ed.update(cx, |e, _| if let Some(f) = &mut e.flow { f.width = width; }); }
        let core = &editor.read(cx).core;
        let (lost, item, empty) = (core.scope_lost().cloned(), core.scope_item().is_some(), core.scope_blocks().is_empty());
        // (as far below its heading as in its page)
        let gap = core.scope_heading().zip(core.doc.blocks.first()).map_or(0., |(h, b)| crate::editor::render::gap_between(h, b));
        let note = |d: Div| d.font_family(crate::theme::ui_family()).text_size(px(text::XS)).line_height(px(20.)).flex().flex_wrap().items_center().gap(px(8.));
        let open = |id: &'static str, cx: &mut Context<Self>| { let source = source.clone(); let key = p_key(self, key); Button::outline(id).sized(ButtonSize::Xs).label(tr("在笔记里打开", "Open in its note"))
            .on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| { let how = OpenIn::click(&ev.modifiers(), cx); cx.emit(match &key { Some(k) => EditorEvent::OpenScope(source.clone(), Box::new(k.clone()), how), None => EditorEvent::OpenDoc(source.clone(), how) }) })) };
        let press = |d: Div| d.on_mouse_down(MouseButton::Left, |_, window, cx| { cx.stop_propagation(); window.prevent_default(); });
        let gone = store(cx).is_some_and(|s| !s.listed(|tops| tops.iter().flat_map(|r| &r.1).any(|e| e.id == source)));
        let why = match &lost {
            Some(_) if gone => Some(tr("这一段所在的笔记不在了，所以没有写进去。你写的内容还在这里", "The note this was in is gone, so nothing was written. What you typed is still here").to_string()),
            Some(fdl_core::sections::Found::NotUnique) => Some(tr("笔记里现在有几处可能是这一段，所以没有写进去。你写的内容还在这里", "Its note now has several sections this may be, so nothing was written to it. What you typed is still here").to_string()),
            Some(_) => Some(tr("这一段已不在它的笔记里，所以没有写进去。你写的内容还在这里", "This section is no longer in its note, so nothing was written to it. What you typed is still here").to_string()),
            None => linked::why_not(&source, editor.read(cx)).map(|e| { let e = crate::l10n::diagnostic(&e); crate::localized_format!("还没有保存：{e}", "Not saved yet: {e}") }),
        };
        // (one that can't be saved is let go of as one that is lost)
        let held = core.only_here();
        let trouble = why.map(|why| {
            let copy = editor.clone();
            press(note(div())).mb(px(10.)).text_color(color::warning_foreground()).child(StatusDot::new().size(px(6.))).child(div().min_w_0().child(ui_text(why)))
                .child(Button::outline("topic-kept-copy").sized(ButtonSize::Xs).label(tr("复制内容", "Copy text")).on_click(move |_, _, cx| copy.update(cx, |e, cx| e.copy_section(cx))).children(crate::devtools::anchor_probe("topic-kept-copy")))
                .when(!gone, |d| d.child(open("topic-kept-open", cx)))
                .when(lost.is_some() || held, |d| d.child(Button::ghost("topic-kept-drop").sized(ButtonSize::Xs).label(tr("收起", "Dismiss")).on_click(cx.listener(move |e, _, window, cx| e.drop_edit(key, window, cx))).children(crate::devtools::anchor_probe("topic-kept-drop"))))
        });
        let tip = if item { tr("链接和这一行的类型决定它去哪里，只能在笔记里改", "The link and the kind of this line decide where it goes, so they are changed in its note") } else { tr("标题决定这一段去哪里，只能在笔记里改", "The heading decides where this section goes, so it is changed in its note") };
        let said = (hint && lost.is_none()).then(|| press(note(div())).py(px(4.)).text_color(color::muted_foreground()).child(icon("lock", 14., color::muted_foreground())).child(div().min_w_0().child(ui_text(tip))).child(open("topic-locked-open", cx)).children(crate::devtools::anchor_probe("topic-locked")));
        let head = head.map(|h| div().id("topic-locked-head").relative().cursor_default().child(h)
            .when(active && !hint && lost.is_none(), |d| d.child(div().id("topic-lock").absolute().top(px(8.)).right(px(28.)).child(icon("lock", 14., color::muted_foreground())).tip_above(tip, None)))
            .on_mouse_up(MouseButton::Left, cx.listener(move |e, ev: &MouseUpEvent, window, cx| {
                let Some(x) = e.topic.as_mut().and_then(|p| p.edits.get_mut(&key)) else { return };
                let Some(h) = &x.head else { return };
                if h.read(cx).link_under(ev.position).is_some() || !h.read(cx).core.sel.is_collapsed() { return }
                x.hint = true;
                let f = x.editor.read(cx).focus.clone();
                window.focus(&f, cx);
                cx.notify();
            })));
        // (under what it is about)
        let (under, last) = if item { (None, said) } else { (said, None) };
        // A section with nothing under its heading: somewhere to press, and what for, while the caret is not in it.
        let line = empty && !active && lost.is_none();
        Some(div().w_full().flex().flex_col().children(trouble).children(head).children(under).child(div().pt(px(gap)).when(line, |d| d.opacity(0.6)).child(editor)).children(last).into_any_element())
    }

    /// Everything the section has, as Markdown on the clipboard.
    fn copy_section(&mut self, cx: &mut Context<Self>) {
        let text = crate::markdown::clipboard(None, &self.core.scope_blocks(), &crate::store::Store::active_dir(), Some(fdl_core::table::block_markdown));
        crate::clipboard::write_text(text, cx);
        self.toast_kind(crate::editor_ui::ToastKind::Success, tr("已复制", "Copied"), cx);
    }

    /// What a card kept is let go of (a recovery copy of it is made as its editor goes): the card is as its page has it.
    pub(super) fn drop_edit(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.topic else { return };
        let Some(e) = p.edits.remove(&key) else { return };
        if p.active == Some(key) { p.active = None; }
        p.held.remove(&key);
        window.focus(&p.focus.clone(), cx);
        retire(e, cx.weak_entity(), cx);
        self.topic_seen = None;
        self.list_topic_again(cx);
    }

    /// The caret is in text, or on a block of its own: not a table's cells or blocks selected.
    fn sel_in_text(&self) -> bool { self.core.cell_sel.is_none() && !self.core.in_block_mode() }
}

/// The scope of card `key` as its page has it now.
fn p_key(e: &Editor, key: u64) -> Option<ScopeKey> { e.topic.as_ref()?.edits.get(&key)?.now.as_ref().map(|n| n.0.clone()) }
/// Where the scope is, a section with its heading, and all that is shown of it.
fn whole_place(c: &Core) -> Option<Place> { let at = c.scope_place()?; Some(Place { from: at.from - u32::from(c.scope_item().is_none()), ..at }) }
