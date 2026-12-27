//! The day stream (docs/design/obsidian-vault.md, 6.2): the older daily notes of a vault, under today's in one
//! scroll. They are rows of the page's list after its own (`render::Item::Day`), no part of its document. A day
//! near the view is read on another thread and drawn by a read-only editor at its whole height, as a
//! topic's card is (topic.rs); one pressed is that note itself, edited in its place (`linked`), one at a time:
//! the day the caret is in. Its name stays at the page's top while it is, scrolling never changes which it is,
//! and it has a history and a save of its own. Nothing here makes a file, or writes one nobody typed in.

use super::core::{Pos, Seg, Selection, block_at};
use super::attach::Spot;
use super::linked;
use super::topic::Flow;
use super::view::{Editor, EditorEvent};
use crate::design::{Button, ButtonSize, color, text};
use crate::editor_theme::Theme;
use crate::editor_ui::{TipExt, ui_text};
use crate::l10n::tr;
use crate::model::{Block, BlockKind, Document};
use crate::shell::OpenIn;
use fdl_core::editor::core::Core;
use fdl_core::store::{DayPage, DayRead, Section};
use fdl_core::vault::Day;
use gpui::{prelude::FluentBuilder, *};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

/// Days read ahead of the one drawn.
const AHEAD: usize = 2;
/// Kept besides those in view: notes read, their editors, days edited and left with their history.
const BODIES: usize = 40;
const LIVE: usize = 8;
const LEFT: usize = 4;
/// How tall a day not read yet is taken for.
const ROOM: f32 = 160.;
/// A save comes this long after the last letter, and no later than so many times that after the first (as a card's).
const SAVE_AFTER: Duration = Duration::from_millis(800);
const SAVE_BY: u32 = 6;
/// The line saying which day is written in.
const BAR_H: f32 = 36.;

struct Body { read: DayRead, version: u64, used: u64, /// The library moved since it was read.
    old: bool }
struct Live { editor: Entity<Editor>, version: u64, used: u64, _sub: Subscription }
struct Edit { editor: Entity<Editor>, day: DayPage, pending: Rc<Cell<bool>>, used: u64, _sub: Subscription }

/// Where in a day the caret goes: a block's place and how far in it, and the other end of a selection.
#[derive(Clone)]
struct At { head: (Vec<Seg>, usize), anchor: (Vec<Seg>, usize) }
#[derive(Clone)]
enum For { Caret(Option<At>), /// The task at this place ticked, or not any more.
    Tick(Vec<Seg>), /// Files dropped on it, to be put there.
    Files(Vec<std::path::PathBuf>, Spot) }

pub struct Days {
    /// The page's own day: those here are before it.
    day: Day,
    rows: Rc<Vec<DayPage>>,
    /// The listing they are of.
    seen: Option<u64>,
    generation: u64,
    bodies: HashMap<String, Body>,
    reading: HashSet<String>,
    live: HashMap<String, Live>,
    edits: HashMap<String, Edit>,
    /// The day the caret is in, by its page. None: the page's own.
    active: Option<String>,
    pressed: Option<String>,
    /// How tall each was when last drawn: the room it is given until it is read again.
    tall: Rc<RefCell<HashMap<String, Pixels>>>,
    /// The list's row with the caret: its place, and its page.
    held: Option<(usize, String)>,
    frame: u64,
    versions: u64,
    /// Conflict copies of the days, by page, as last asked for (`LinksJob::copies`).
    copies: HashMap<String, Vec<(String, Option<String>)>>,
}

fn store(cx: &App) -> Option<crate::shared_store::SharedStore> { cx.try_global::<crate::shared_store::SharedStore>().cloned() }

/// The day in words, beside its note's name.
fn weekday(d: Day) -> &'static str {
    let w = fdl_core::time::weekday(d.year, d.month, d.day) as usize;
    tr(["星期一", "星期二", "星期三", "星期四", "星期五", "星期六", "星期日"][w], ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"][w])
}

impl Days {
    fn trim(&mut self) -> Vec<Edit> {
        let frame = self.frame;
        fn oldest<T>(m: &HashMap<String, T>, most: usize, frame: u64, used: impl Fn(&T) -> u64) -> Vec<String> {
            let mut by: Vec<(u64, String)> = m.iter().map(|(k, v)| (used(v), k.clone())).filter(|(u, _)| *u + 1 < frame).collect();
            by.sort();
            let over = m.len().saturating_sub(most).min(by.len());
            by.into_iter().take(over).map(|x| x.1).collect()
        }
        for k in oldest(&self.bodies, BODIES, frame, |b| b.used) { self.bodies.remove(&k); }
        for k in oldest(&self.live, LIVE, frame, |l| l.used) { self.live.remove(&k); }
        let left: Vec<String> = oldest(&self.edits, LEFT, frame, |e| e.used).into_iter().filter(|k| self.active.as_ref() != Some(k) && self.edits.get(k).is_some_and(|e| !e.pending.get() && linked::trouble(k).is_none())).collect();
        left.into_iter().filter_map(|k| self.edits.remove(&k)).collect()
    }
}

/// The save of day `id` from `editor`, and the lists after it.
fn save(id: &str, editor: &Entity<Editor>, page: &WeakEntity<Editor>, cx: &mut App) {
    let saved = linked::save(id, editor, cx);
    let _ = page.update(cx, |_, cx| { if let Some(s) = saved { cx.emit(EditorEvent::NoteSaved(Box::new(s))); } cx.notify(); });
}

fn retire(e: Edit, page: WeakEntity<Editor>, cx: &mut App) {
    cx.defer(move |cx| {
        if e.pending.replace(false) { save(&e.day.id, &e.editor, &page, cx); }
        linked::close(&e.day.id, &e.editor, cx);
    });
}

impl Editor {
    /// Each frame: whether this page has the days before it under it, which they are, and the one the caret is in.
    /// A page has them when it is today's as it opens, and keeps them past midnight.
    pub(super) fn sync_days(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = self.flow.is_none() && !self.embedded && self.in_vault() && crate::prefs::day_stream();
        if !on {
            self.days_for = None;
            if let Some(d) = self.days.take() { let me = cx.weak_entity(); for (_, e) in d.edits { retire(e, me.clone(), cx); } }
            return
        }
        let Some(store) = store(cx).filter(|s| !s.loading()) else { return };
        if self.days_for.as_ref() != Some(&self.doc_id) {
            let day = match &self.draft { Some(d) => Some(d.day), None => store.with(Some(&self.doc_id), |s| Ok(s.day_of(&self.doc_id))).ok().flatten() };
            // (a draft that got its file is the same page)
            if self.days.as_ref().is_none_or(|d| Some(d.day) != day) {
                self.days = day.filter(|d| *d == Day::today()).map(|day| Box::new(Days { day, rows: Rc::default(), seen: None, generation: 1, bodies: HashMap::new(), reading: HashSet::new(), live: HashMap::new(), edits: HashMap::new(),
                    active: None, pressed: None, tall: Rc::default(), held: None, frame: 0, versions: 0, copies: HashMap::new() }));
            }
            self.days_for = Some(self.doc_id.clone());
        }
        let Some(d) = &mut self.days else { return };
        d.frame += 1;
        let gone = d.trim();
        let now = store.listing();
        if d.seen != Some(now) {
            let all = match &self.draft { Some(x) => store.in_top(&x.top, |s| Ok(s.daily_notes(None))), None => store.with(Some(&self.doc_id), |s| Ok(s.daily_notes(Some(&self.doc_id)))) }.unwrap_or_default();
            let mut rows: Vec<DayPage> = all.into_iter().rev().filter(|x| x.day < d.day).collect();
            // (one that is written in stays, whatever became of its file)
            for e in d.edits.values() { if !rows.iter().any(|r| r.id == e.day.id) { let at = rows.partition_point(|r| r.day > e.day.day); rows.insert(at, e.day.clone()); } }
            if *d.rows != rows { d.rows = Rc::new(rows); d.generation += 1; }
            for b in d.bodies.values_mut() { b.old = true; }
            let edited: Vec<String> = if d.seen.is_some() { d.edits.keys().cloned().collect() } else { vec![] };
            d.seen = Some(now);
            if !edited.is_empty() { cx.defer(move |cx| for id in edited { linked::look(&id, cx); }); }
        }
        let me = cx.weak_entity();
        for e in gone { retire(e, me.clone(), cx); }
        self.follow_day_caret(window, cx);
    }

    /// Follows the caret from day to day: the one it left is saved.
    fn follow_day_caret(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &mut self.days else { return };
        if d.edits.is_empty() && d.active.is_none() { return }
        let now = d.edits.iter().find(|(_, e)| e.editor.read(cx).focus.contains_focused(window, cx)).map(|(k, _)| k.clone());
        // (the keys in another part of the window: the day stays the one written in until another is)
        if now == d.active || now.is_none() && !self.focus.contains_focused(window, cx) { return }
        let left = std::mem::replace(&mut d.active, now);
        let Some(e) = left.and_then(|k| d.edits.get(&k)) else { return };
        let (id, ed, pending, me) = (e.day.id.clone(), e.editor.clone(), e.pending.clone(), cx.weak_entity());
        cx.defer(move |cx| {
            if pending.replace(false) { save(&id, &ed, &me, cx); }
            ed.update(cx, |e, cx| { e.core.clear_block_sel(); e.core.sel = Selection::caret(e.core.sel.head); cx.notify(); });
        });
    }

    /// The day written in, when it is not the page's own.
    fn day_active(&self) -> Option<&Edit> { let d = self.days.as_ref()?; d.edits.get(d.active.as_ref()?) }

    // ---- rows

    pub(super) fn days_generation(&self) -> u64 { self.days.as_ref().map_or(0, |d| d.generation | 1 << 62) }
    /// So many rows at the list's end: the days, and the space under them.
    pub(super) fn day_rows(&self) -> usize { self.days.as_ref().filter(|d| !d.rows.is_empty()).map_or(0, |d| d.rows.len() + 1) }
    pub(super) fn day_row_keys(&self, seed: u64) -> Vec<u64> {
        use std::hash::{Hash, Hasher};
        let of = |x: &str| { let mut h = std::hash::DefaultHasher::new(); (seed, x).hash(&mut h); h.finish() };
        match &self.days { Some(d) if !d.rows.is_empty() => d.rows.iter().map(|r| of(&r.id) ^ d.copies.get(&r.id).map_or(0, |c| { let mut h = std::hash::DefaultHasher::new(); c.hash(&mut h); h.finish() })).chain([of("end") ^ u64::from(self.below_h.to_bits())]).collect(), _ => vec![] }
    }

    pub(super) fn list_day_rows(&mut self) {
        self.items_days = self.day_rows();
        self.items.extend((0..self.items_days).map(super::render::Item::Day));
    }

    pub(super) fn day_row(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (ml, w) = (self.layout.ml, self.content_width());
        let Some(row) = self.days.as_ref().and_then(|d| d.rows.get(n)).cloned() else { return div().h(px(self.below_h)).w_full().into_any_element() };
        let body = self.day_body(n, &row, w, window, cx);
        let Some(d) = &self.days else { return div().into_any_element() };
        let active = d.active.as_ref() == Some(&row.id);
        let name = self.day_name(&row, cx);
        // Its own first heading says the day: not said twice.
        let titled = d.edits.get(&row.id).map(|e| e.editor.read(cx).core.doc.blocks.first().is_some_and(|b| names(b, &row, &name)))
            .or_else(|| match d.bodies.get(&row.id).map(|b| &b.read) { Some(DayRead::Page(s)) => Some(s.blocks.first().is_some_and(|b| names(b, &row, &name))), _ => None }).unwrap_or(false);
        let copies = d.copies.get(&row.id).cloned().map(|of| super::topic::copies_line("day-copy", tr("OneDrive 给这一天另存了冲突副本，里面的内容没有列在这里：", "OneDrive kept a conflict copy of this day. What is in it is not listed here:"), of, cx));
        let group: SharedString = format!("day-{n}").into();
        let (tall, id) = (d.tall.clone(), row.id.clone());
        let head = div().h(px(24.)).flex().items_center().gap(px(8.)).font_family(crate::theme::ui_family()).text_size(px(text::SM)).line_height(px(text::SM_LINE)).text_color(color::muted_foreground())
            .when(!titled, |d| d.child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).text_color(color::foreground()).child(ui_text(name.clone()))))
            .child(div().flex_none().child(ui_text(weekday(row.day))))
            .child(div().flex_1())
            .child(div().flex_none().opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)).when(active, |d| d.opacity(1.)).child(
                Button::ghost(("day-open", n)).sized(ButtonSize::Xs).editor_icon("maximize").tip_above(tr("打开这一天的笔记和反向引用", "Open this day’s note, with its backlinks"), None)
                    .on_click(cx.listener({ let id = row.id.clone(); move |_, ev: &ClickEvent, _, cx| cx.emit(EditorEvent::OpenDoc(id.clone(), OpenIn::click(&ev.modifiers(), cx))) }))));
        div().w_full().child(
            div().ml(px(ml)).w(px(w)).relative().group(group).pt(px(40.)).pb(px(8.)).cursor_default()
                // What is here is not the page's text: a press leaves its caret alone.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                .on_action(cx.listener(move |e, _: &super::keymap::Escape, window, cx| { if e.day_active().is_some() { e.leave_days(window, cx) } else { cx.propagate() } }))
                .child(div().border_t_1().border_color(color::border()).pt(px(14.)).child(head).children(copies.map(|c| c.py(px(4.)))).child(body))
                .child(canvas(move |b, _, _| { tall.borrow_mut().insert(id, b.size.height); }, |_, _, _, _| {}).absolute().inset_0())
                .children(crate::devtools::anchor_probe(format!("day {}", row.day))),
        ).into_any_element()
    }

    fn day_name(&self, row: &DayPage, cx: &App) -> String {
        store(cx).and_then(|s| s.listed(|tops| tops.iter().flat_map(|r| &r.1).find(|e| e.id == row.id).map(|e| e.title.clone()))).filter(|t| !t.is_empty()).unwrap_or_else(|| row.day.to_string())
    }

    fn day_body(&mut self, n: usize, row: &DayPage, w: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let id = row.id.clone();
        self.read_days(n, cx);
        let Some(d) = self.days.as_mut() else { return div().into_any_element() };
        let frame = d.frame;
        if let Some(e) = d.edits.get_mut(&id) {
            e.used = frame;
            let ed = e.editor.clone();
            ed.update(cx, |e, _| if let Some(f) = &mut e.flow { f.width = w; });
            let trouble = linked::trouble(&id).map(|e| { let e = crate::l10n::diagnostic(&e); crate::localized_format!("还没有保存：{e}", "Not saved yet: {e}") });
            return div().children(trouble.map(|t| div().py(px(4.)).font_family(crate::theme::ui_family()).text_size(px(text::XS)).line_height(px(20.)).text_color(color::warning_foreground()).child(ui_text(t))))
                .child(ed).into_any_element()
        }
        if let Some(b) = d.bodies.get_mut(&id) { b.used = frame; }
        let quiet = |s: &'static str| div().py(px(8.)).font_family(crate::theme::ui_family()).text_size(px(text::SM)).line_height(px(text::SM_LINE)).text_color(color::muted_foreground()).child(ui_text(s));
        let (section, version) = match d.bodies.get(&id).map(|b| (&b.read, b.version)) {
            // About as tall as it was, so that the page hardly moves when it is here.
            None => return div().h((d.tall.borrow().get(&id).copied().unwrap_or(px(ROOM)) - px(87.)).max(px(24.))).into_any_element(),
            Some((DayRead::Online, _)) => return div().flex().items_center().gap(px(12.)).child(quiet(tr("这篇日记还在云端，没有下载", "This note is still online only")))
                .child(Button::outline(("day-get", n)).sized(ButtonSize::Xs).label(tr("下载并打开", "Download and open")).on_click(cx.listener(move |_, _, _, cx| cx.emit(EditorEvent::OpenDoc(id.clone(), OpenIn::Here))))).into_any_element(),
            Some((DayRead::Unread, _)) => return quiet(tr("现在读不到这篇日记的文件", "This note’s file can’t be read just now")).into_any_element(),
            Some((DayRead::Page(s), v)) => (s.clone(), v),
        };
        let empty = section.blocks.is_empty();
        let ed = self.day_live(&id, section, version, w, window, cx);
        // A press in it, let go of where it was, brings the caret.
        let (down, up) = (id.clone(), id);
        div().when(empty, |d| d.min_h(px(30.)))
            .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, _, _| if let Some(d) = &mut e.days { d.pressed = Some(down.clone()) }))
            .on_mouse_up(MouseButton::Left, cx.listener(move |e, ev: &MouseUpEvent, window, cx| e.day_released(&up, ev.position, window, cx)))
            .children(ed).into_any_element()
    }

    /// The day at row `n` and the next few, read on another thread when they are not here as they are now. A
    /// file only online is not fetched for it.
    fn read_days(&mut self, n: usize, cx: &mut Context<Self>) {
        let Some(d) = &mut self.days else { return };
        let of: Vec<String> = d.rows.iter().skip(n).take(AHEAD + 1).map(|r| r.id.clone())
            .filter(|id| !d.edits.contains_key(id) && !d.reading.contains(id) && d.bodies.get(id).is_none_or(|b| b.old)).collect();
        if of.is_empty() { return }
        let Some(job) = store(cx).and_then(|s| s.with(Some(&of[0]), |s| Ok(s.days_job(of.clone()))).ok()) else { return };
        let links = store(cx).and_then(|s| s.with(Some(&of[0]), |s| Ok(s.links_job(&of[0]))).ok()).flatten();
        d.reading.extend(of.iter().cloned());
        cx.spawn(async move |this, cx| {
            let (got, copies) = cx.background_executor().spawn(async move { (job.run(), links.and_then(|l| l.copies())) }).await;
            let _ = this.update(cx, |e, cx| {
                let Some(d) = &mut e.days else { return };
                if let Some(c) = copies && c != d.copies { d.copies = c; d.generation += 1; }
                for (id, read) in of.into_iter().zip(got) {
                    d.reading.remove(&id);
                    let was = d.bodies.remove(&id);
                    // (read again and the same: its editor stays as it is, with what is selected in it)
                    let version = match (&read, &was) { (DayRead::Page(a), Some(Body { read: DayRead::Page(b), version, .. })) if alike(a, b) => *version, _ => { d.versions += 1; d.versions } };
                    d.bodies.insert(id, Body { read, version, used: d.frame, old: false });
                }
                cx.notify();
            });
        }).detach();
    }

    /// The editor drawing day `id`, `width` wide, read-only: made when it comes near, given the note as it is now.
    fn day_live(&mut self, id: &str, section: Section, version: u64, width: f32, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Editor>> {
        let d = self.days.as_mut()?;
        let frame = d.frame;
        if let Some(l) = d.live.get_mut(id) {
            l.used = frame;
            let changed = std::mem::replace(&mut l.version, version) != version;
            l.editor.update(cx, |e, cx| {
                if changed { e.embeds.know(&section.embeds); e.receive_markdown(&Core::new(Document { blocks: section.blocks, ..Default::default() }), cx); }
                if let Some(f) = &mut e.flow { f.width = width; }
            });
            return Some(l.editor.clone())
        }
        let of = id.to_string();
        let editor = cx.new(|cx| {
            let mut e = Editor::new(Document { blocks: section.blocks, ..Default::default() }, 0, None, window, cx);
            (e.markdown, e.core.markdown, e.embedded, e.core.untitled) = (true, true, true, true);
            e.doc_id = of.clone();
            e.focus = cx.focus_handle().tab_stop(false);
            e.flow = Some(Flow { width, more: vec![] });
            e.embeds.know(&section.embeds);
            e.set_read_only(true, cx);
            e
        });
        let sub = cx.subscribe_in(&editor, window, move |e, ed, ev: &EditorEvent, window, cx| match ev {
            EditorEvent::Changed => e.day_ticked(&of, ed, window, cx),
            ev => e.pass_on(&of, ev, cx),
        });
        self.days.as_mut()?.live.insert(id.to_string(), Live { editor: editor.clone(), version, used: frame, _sub: sub });
        Some(editor)
    }

    // ---- the day written in

    /// A press in day `id` let go of: the caret goes there, in the note itself. A link followed is only that.
    fn day_released(&mut self, id: &str, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &mut self.days else { return };
        if d.pressed.take().as_deref() != Some(id) || d.edits.contains_key(id) { return }
        let Some(l) = d.live.get(id) else { return };
        let e = l.editor.read(cx);
        if e.link_under(at).is_some() || e.tag_under(at).is_some() || e.file_under(at).is_some() || e.core.cell_sel.is_some() || e.core.in_block_mode() { return }
        let place = |p: Pos| Some((e.core.path(p.block)?, p.offset));
        let at = place(e.core.sel.head).zip(place(e.core.sel.anchor)).map(|(head, anchor)| At { head, anchor });
        self.edit_day(id, For::Caret(at), window, cx);
    }

    /// A task's box pressed in a day that is only shown: ticked in the note.
    fn day_ticked(&mut self, id: &str, ed: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        let e = ed.read(cx);
        let mut at = None;
        if let Some(was) = &e.ro_doc { e.core.doc.for_each_block(|b| if let BlockKind::Todo { done } = b.kind && let Some(p) = super::core::find_path(&was.blocks, b.id) && block_at(&was.blocks, &p).is_some_and(|w| w.kind == BlockKind::Todo { done: !done }) { at = Some(p); }); }
        ed.update(cx, |e, _| if let Some(doc) = e.ro_doc.clone() { e.core.restore(doc) });
        if let Some(p) = at { self.edit_day(id, For::Tick(p), window, cx); }
    }

    fn edit_day(&mut self, id: &str, what: For, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &self.days else { return };
        if d.edits.contains_key(id) { return self.enter_day(id, what, window, cx) }
        let Some(row) = d.rows.iter().find(|r| r.id == id).cloned() else { return };
        let locked = store(cx).is_none_or(|s| s.lock_of(id).is_some() || s.cloud_only(id).is_some() || s.listed(|tops| tops.iter().flat_map(|r| &r.1).any(|e| e.id == id && (e.meta.reading || e.meta.read_only_file()))));
        if locked { if let Some(l) = d.live.get(id) { l.editor.clone().update(cx, |e, cx| e.read_only_toast(cx)); } return }
        // Another view of the note may be in this window, which can't be asked while it is handling this.
        let (me, window) = (cx.weak_entity(), window.window_handle());
        cx.defer(move |cx| {
            let peer = linked::peer(&row.id, cx);
            let _ = window.update(cx, |_, window, cx| me.update(cx, |e, cx| { let id = row.id.clone(); if e.begin_day(row, peer, window, cx) { e.enter_day(&id, what, window, cx) } }));
        });
    }

    fn begin_day(&mut self, row: DayPage, peer: Option<Entity<Editor>>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(d) = &self.days else { return false };
        if d.edits.contains_key(&row.id) { return true }
        let width = d.live.get(&row.id).and_then(|l| l.editor.read(cx).flow.as_ref().map(|f| f.width)).unwrap_or(self.content_width());
        let embeds = match d.bodies.get(&row.id).map(|b| &b.read) { Some(DayRead::Page(s)) => s.embeds.clone(), _ => HashMap::new() };
        let editor = match linked::open_beside(&row.id, peer, window, cx) {
            Ok(e) => e,
            Err(e) => { self.toast_with(crate::design::Toast::new(crate::editor_ui::ToastKind::Error, tr("打开文档失败", "Opening the document failed")).description(crate::l10n::diagnostic(&format!("{e:#}"))), cx); return false }
        };
        editor.update(cx, |e, cx| {
            (e.embedded, e.core.untitled) = (true, true);
            e.focus = cx.focus_handle().tab_stop(false);
            e.embeds.know(&embeds);
            e.flow = Some(Flow { width, more: vec![] });
            // (an empty note has a line to write on, which is not written until something is on it)
            if e.core.doc.blocks.is_empty() { let line = Block::text(""); e.core.sel = Selection::caret(Pos::new(line.id, 0)); e.core.doc.blocks.push(line); }
            e.core.fix_selection();
        });
        let pending = Rc::new(Cell::new(false));
        let sub = {
            let (id, pending, me, edits) = (row.id.clone(), pending.clone(), cx.weak_entity(), Rc::new(Cell::new(0u32)));
            cx.subscribe_in(&editor, window, move |e, ed, ev: &EditorEvent, _, cx| match ev {
                EditorEvent::Changed => {
                    let (id, ed, pending, me) = (id.clone(), ed.clone(), pending.clone(), me.clone());
                    let due = !pending.replace(true);
                    edits.set(edits.get().wrapping_add(1));
                    let edits = edits.clone();
                    // (the note may be open in this window too, which is being updated now)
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
                EditorEvent::CaretAt(at) => e.show_day_caret(&id, *at, cx),
                EditorEvent::CloudPick(record, keep) => linked::pick(&id, ed, record.clone(), *keep, cx),
                ev => e.pass_on(&id, ev, cx),
            })
        };
        let Some(d) = &mut self.days else { return false };
        let id = row.id.clone();
        d.live.remove(&id);
        d.edits.insert(id, Edit { editor, day: row, pending, used: d.frame, _sub: sub });
        true
    }

    fn enter_day(&mut self, id: &str, what: For, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ed) = self.days.as_ref().and_then(|d| d.edits.get(id)).map(|e| e.editor.clone()) else { return };
        match what {
            For::Caret(at) => {
                if let Some(d) = &self.days { for l in d.live.values() { l.editor.update(cx, |e, cx| if !e.core.sel.is_collapsed() { e.core.sel = Selection::caret(e.core.sel.head); cx.notify() }); } }
                ed.update(cx, |e, cx| {
                    let pos = |(path, offset): (Vec<Seg>, usize)| Some(Pos::new(block_at(&e.core.doc.blocks, &path)?.id, offset));
                    match at { Some(at) => if let (Some(anchor), Some(head)) = (pos(at.anchor), pos(at.head)) { e.core.sel = Selection { anchor, head }; e.core.fix_selection(); }, None => e.caret_to_end() }
                    window.focus(&e.focus, cx);
                    e.restart_blink(window, cx);
                    e.autoscroll = true;
                    cx.notify();
                });
            }
            For::Files(paths, spot) => ed.update(cx, |e, cx| e.take_files(&paths, &spot, window, cx)),
            For::Tick(path) => ed.update(cx, |e, cx| if let Some(b) = block_at(&e.core.doc.blocks, &path).filter(|b| matches!(b.kind, BlockKind::Todo { .. })).map(|b| b.id) {
                e.core.toggle_todo(b);
                e.changed_preserving_viewport(window, cx);
                cx.emit(EditorEvent::Save);
            }),
        }
        cx.notify();
    }

    /// The caret back in the page's own text, where it was, and in view.
    fn leave_days(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.autoscroll = true;
        cx.notify();
    }

    /// 前一篇日记 (`back`) / 后一篇日记 while the days are under this page: the caret goes to that day, here. False:
    /// there is none that way.
    pub fn step_stream(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(d) = &self.days else { return false };
        let at = d.active.as_ref().and_then(|a| d.rows.iter().position(|r| r.id == *a));
        let to = match (at, back) { (None, true) => Some(0), (None, false) => return false, (Some(i), true) => Some(i + 1), (Some(0), false) => None, (Some(i), false) => Some(i - 1) };
        let Some(to) = to else { self.leave_days(window, cx); return true };
        let Some(id) = d.rows.get(to).map(|r| r.id.clone()) else { return false };
        let first = self.item_keys.len().saturating_sub(self.items_days);
        self.list.scroll_to(ListOffset { item_ix: first + to, offset_in_item: px(0.) });
        self.edit_day(&id, For::Caret(None), window, cx);
        cx.notify();
        true
    }
    /// The days are under this page.
    pub fn has_stream(&self) -> bool { self.days.as_ref().is_some_and(|d| !d.rows.is_empty()) }
    /// 今天 with this page in front: the caret back in it. False: it was there.
    pub fn stream_home(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.day_active().is_none() { return false }
        self.leave_days(window, cx);
        true
    }

    /// Point `p` of the window is over what is under the page: what is sent to it, the days before it.
    pub(super) fn under_page(&self, p: Point<Pixels>) -> bool {
        let own = self.items.len().saturating_sub(self.items_topic + self.items_days);
        // (only the space at the page's end is its own)
        self.items_topic.max(1) + self.items_days > 1 && (own..self.items.len()).filter_map(|ix| self.list.bounds_for_item(ix)).any(|b| b.contains(&p))
    }

    /// The row the caret is in is drawn wherever the page is scrolled to, so the keys still reach it (as `hold_topic_row`).
    pub(super) fn hold_day_row(&mut self, cx: &App) {
        let rows = self.items_days;
        let first = self.item_keys.len().saturating_sub(rows);
        let Some(d) = &mut self.days else { return };
        let row = d.active.as_ref().and_then(|k| Some((d.rows.iter().position(|r| r.id == *k)?, k.clone(), d.edits.get(k)?.editor.read(cx).focus.clone())));
        let Some((i, id, focus)) = row else { d.held = None; return };
        let ix = first + i;
        if rows == 0 || d.held.as_ref().is_some_and(|h| h.0 == ix && h.1 == id) { return }
        d.held = Some((ix, id));
        let top = self.list.logical_scroll_top();
        self.list.splice_focusable(ix..ix + 1, [Some(focus)]);
        if top.item_ix == ix { self.list.scroll_to(top); }
    }
    /// The list's rows changed: the one held is put in again.
    pub(super) fn day_rows_spliced(&mut self) { if let Some(d) = &mut self.days { d.held = None; } }

    /// The caret of the day written in brought into view, under the line with its name; its day first, when the page is
    /// scrolled away from it.
    fn show_day_caret(&mut self, id: &str, at: Bounds<Pixels>, cx: &mut Context<Self>) {
        let first = self.item_keys.len().saturating_sub(self.items_days);
        let Some(d) = &self.days else { return };
        let (Some(i), Some(e)) = (d.rows.iter().position(|r| r.id == id), d.edits.get(id)) else { return };
        let (ix, ed) = (first + i, e.editor.clone());
        let view = self.list.viewport_bounds();
        let (above, below) = (px(BAR_H + 24.), px(40.));
        if self.list.bounds_for_item(ix).is_none_or(|b| !b.intersects(&view)) {
            // drawn out of its place: how far down its day is known, not where that is
            let down = at.top() - ed.read(cx).content_origin.get().y - view.size.height / 3.;
            self.list.scroll_to(ListOffset { item_ix: ix, offset_in_item: down.max(px(0.)) });
            ed.update(cx, |e, cx| { e.autoscroll = true; cx.notify() });
            return cx.notify()
        }
        let d = if at.top() < view.top() + above { at.top() - view.top() - above } else if at.bottom() > view.bottom() - below { (at.bottom() - view.bottom() + below).min(at.top() - view.top() - above) } else { px(0.) };
        if d != px(0.) { self.list.scroll_by(d); cx.notify(); }
    }

    #[cfg(feature = "devtools")]
    pub(super) fn day_probe(&self, needle: &str, cx: &App) -> Option<Bounds<Pixels>> {
        let d = self.days.as_ref()?;
        d.edits.values().map(|e| (&e.editor, e.used)).chain(d.live.values().map(|l| (&l.editor, l.used))).filter(|(_, used)| used + 1 >= d.frame).find_map(|(e, _)| e.read(cx).text_probe(needle, cx))
    }

    /// The day at row `n`, and its editor, whichever it has.
    pub(super) fn day_at_row(&self, n: usize) -> Option<String> { self.days.as_ref()?.rows.get(n).map(|r| r.id.clone()) }
    pub(super) fn day_editor(&self, id: &str) -> Option<Entity<Editor>> { let d = self.days.as_ref()?; d.edits.get(id).map(|e| &e.editor).or(d.live.get(id).map(|l| &l.editor)).cloned() }

    /// Files dropped on day `id`, `at` in the editor drawn there: into its note.
    pub(super) fn day_dropped(&mut self, id: &str, paths: &[std::path::PathBuf], at: &dyn Fn(&Editor) -> Spot, window: &mut Window, cx: &mut Context<Self>) {
        let spot = self.day_editor(id).map_or(Spot::End, |e| at(e.read(cx)));
        self.edit_day(id, For::Files(paths.to_vec(), spot), window, cx);
    }

    /// Which day is written in, over the page's top while it is an older one: the page's own name is in the window's header.
    pub(super) fn day_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let e = self.day_active()?;
        let (name, id) = (self.day_name(&e.day, cx), e.day.id.clone());
        let press = |b: Button| b.on_mouse_down(MouseButton::Left, |_, window, cx| { cx.stop_propagation(); window.prevent_default(); });
        let what = weekday(e.day.day);
        Some(div().id("day-bar").absolute().top_0().left_0().right_0().h(px(BAR_H)).bg(Theme::bg_body()).border_b_1().border_color(color::border()).cursor_default()
            .on_mouse_down(MouseButton::Left, |_, window, cx| { cx.stop_propagation(); window.prevent_default(); })
            .child(div().ml(px(self.layout.ml)).w(px(self.content_width())).h_full().flex().items_center().gap(px(8.)).font_family(crate::theme::ui_family()).text_size(px(text::SM)).line_height(px(text::SM_LINE))
                .child(crate::editor_ui::icon("pen-line", 14., color::muted_foreground()))
                .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).text_color(color::foreground()).child(ui_text(name)))
                .child(div().flex_none().text_color(color::muted_foreground()).child(ui_text(what)))
                .child(div().flex_1())
                .child(press(Button::ghost("day-links").sized(ButtonSize::Xs).label(crate::l10n::text("反向引用"))).tip_above(tr("打开这一天的笔记和反向引用", "Open this day’s note, with its backlinks"), None)
                    .on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| cx.emit(EditorEvent::OpenDoc(id.clone(), OpenIn::click(&ev.modifiers(), cx))))).children(crate::devtools::anchor_probe("day-links")))
                .child(press(Button::ghost("day-home").sized(ButtonSize::Xs).label(tr("回到今天", "Back to today"))).on_click(cx.listener(|e, _, window, cx| e.leave_days(window, cx))).children(crate::devtools::anchor_probe("day-home"))))
            .into_any_element())
    }
}

/// The first line of day `row`'s note is its name, or its day.
fn names(b: &Block, row: &DayPage, name: &str) -> bool { matches!(b.kind, BlockKind::Heading { .. }) && { let t = b.text.text.trim(); t == name || t.contains(&row.day.to_string()) } }

fn alike(a: &Section, b: &Section) -> bool { a.embeds == b.embeds && a.blocks.len() == b.blocks.len() && a.blocks.iter().zip(&b.blocks).all(|(a, b)| crate::model::same_but_ids(a, b)) }

#[cfg(test)]
mod tests;
