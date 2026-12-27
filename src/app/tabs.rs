//! The window's side of `tabs` (its `impl Workspace`): moved here from src/tabs.rs,
//! which keeps the feature's own types and logic.
use crate::tabs::{DRAGGING, OpenIn};
use crate::app::Workspace; use crate::shell::{SaveStatus, View};
use crate::editor::view::Editor;
use crate::theme::{self, Theme};
use crate::ui::{TipExt, TitleBarExt, icon, ui_text};
use gpui::{prelude::FluentBuilder, *};
use crate::tabs::{Anchors, Axis, CARD_BAND, CLOSED_MAX, Closed, DIVIDER_GRAB, DividerDrag, DocAt, DocDrop, DraggedTab, EDGE, EDGE_STEP, FLARE, FOOT, Glyph, Landing, Layout, Node, OVERLAP, PANE_MIN_H, PANE_MIN_W, Pane, Places, GRAPH, SETTINGS, STRIP_H, STRIP_TOP, SavedNode, SavedTab, TAB_MAX_W, TAB_MIN_W, TITLE_W, TRASH, Tab, TabState, Zone, drop_bar, drop_shade, landing, non_settings, saved_target_of, scroll_by, strip_bar, tab_face, target_of, zone_at};

impl Workspace {
    fn swap_tab(&mut self, t: &mut TabState, cx: &mut App) {
        use std::mem::swap as s;
        s(&mut self.current, &mut t.current);
        s(&mut self.editor, &mut t.editor);
        s(&mut self.editor_sub, &mut t.editor_sub);
        s(&mut self.view, &mut t.view);
        s(&mut self.folder_current, &mut t.folder_current);
        s(&mut self.status, &mut t.status);
        s(&mut self.save_task, &mut t.save_task);
        s(&mut self.dirty_since, &mut t.dirty_since);
        s(&mut self.unsaved, &mut t.unsaved);
        s(&mut self.conflicts_for, &mut t.conflicts_for);
        s(&mut self.nav, &mut t.nav);
        self.folder_page.update(cx, |p, _| s(p, &mut t.folder_page));
        s(&mut self.page_nav, &mut t.page_nav);
        s(&mut self.settings_from, &mut t.settings_from);
    }

    fn swap_anchors(&mut self, pi: usize) {
        let a = &mut self.tabs.panes[pi].anchors;
        std::mem::swap(&mut self.more_btn_bounds, &mut a.more);
        std::mem::swap(&mut self.mode_btn_bounds, &mut a.mode);
    }

    /// What the tab in front shows, as `open_target` takes it back.
    pub(crate) fn target_now(&self) -> Option<String> { target_of(self.view, &self.current, &self.folder_current) }

    /// Show a target in the tab in front: a page's id, 回收站 or 设置; nothing for one gone.
    pub(crate) fn open_target(&mut self, target: &str, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            TRASH => self.show_view(View::Trash, cx),
            SETTINGS => self.show_view(View::Settings, cx),
            GRAPH => self.show_view(View::Graph, cx),
            id if self.entries.iter().any(|e| e.id == id) => { self.try_open(id, window, cx); }
            _ => {}
        }
    }

    /// devtools `tabbar`: each tab's title left to right, `*` before the one in front, `^` before a pinned one.
    #[cfg(feature = "devtools")]
    pub(crate) fn tabbar_probe(&self) -> String {
        let front = self.tabs.front();
        let title = |t: Option<String>| t.and_then(|id| self.entries.iter().find(|e| e.id == id).map(|e| e.title.trim().to_string())).unwrap_or_else(|| "-".into());
        self.tabs.panes.iter().flat_map(|p| p.tabs.iter()).map(|t| {
            let target = if t.id == front { self.target_now() } else { t.state.as_ref().and_then(|s| s.target()) };
            format!("{}{}{}", if t.pinned { "^" } else { "" }, if t.id == front { "*" } else { "" }, title(target))
        }).collect::<Vec<_>>().join(" ")
    }

    /// The tabs are drawn and worked here (not a phone's width).
    pub(crate) fn tabs_on(&self) -> bool { !self.tabs.compact.get() }

    /// The one way a page asked for is shown (`OpenIn`): every link, row, card, result and menu
    /// item that opens a page comes here, so a pinned tab is never replaced. True when that page
    /// is in front now (what follows, a heading or a block to reach, acts on it).
    pub(crate) fn open_in(&mut self, id: &str, how: OpenIn, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let id = self.note_or(id);
        let now = self.target_now();
        // History belongs to this tab, even when another tab shows its destination.
        let history = how == OpenIn::Here && self.nav.going.as_ref().is_some_and(|(_, to)| to == &id);
        let keeps = self.tabs.front_pinned() || (!history && crate::prefs::prefs().new_tab
            && self.entries.iter().any(|e| e.id == id && e.meta.folder.is_none()));
        let to = landing(how, self.tabs_on(), keeps, now.as_deref(), self.tab_showing(&id), &id);
        match to {
            Landing::Front => {
                crate::crash::crumb("open", match self.store.kind(&id) { crate::doc_kind::DocKind::Board => "board", crate::doc_kind::DocKind::Table => "table", crate::doc_kind::DocKind::Doc => "doc" });
                self.try_open(&id, window, cx)
            }
            Landing::Showing(t) => self.activate_tab(t, window, cx),
            Landing::NewTab { front } => { self.new_tab(Some(id.clone()), front, window, cx); front && self.target_now().as_deref() == Some(id.as_str()) }
            Landing::Side => { self.open_to_side(&id, window, cx); false }
            Landing::Window => { self.open_in_new_window(id, window, cx); false }
        }
    }

    /// The tab showing page `id`, in front or behind (or about to: restored, opened in the background).
    pub(crate) fn tab_showing(&self, id: &str) -> Option<u64> {
        let front = self.tabs.front();
        if self.target_now().or_else(|| self.tab_pending.clone()).as_deref() == Some(id) { return Some(front) }
        self.tabs.panes.iter().flat_map(|p| p.tabs.iter()).find(|t| t.id != front && t.state.as_ref().and_then(|s| s.target()).as_deref() == Some(id)).map(|t| t.id)
    }

    /// The keyboard to the page in front: its document's text, else the window.
    pub(crate) fn focus_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.editor {
            Some(ed) if self.view == View::Doc && !cfg!(mobile) => { let f = ed.read(cx).focus.clone(); window.focus(&f, cx); }
            _ => window.focus(&self.focus, cx),
        }
    }

    /// A new tab after the one in front (after the pinned ones), showing `target` (the default
    /// page when none) once it comes forward.
    pub(crate) fn new_tab(&mut self, target: Option<String>, front: bool, window: &mut Window, cx: &mut Context<Self>) -> u64 {
        let id = self.tabs.id();
        let pi = self.tabs.focused();
        let at = (self.tabs.panes[pi].active + 1).max(self.tabs.panes[pi].pinned());
        let st = TabState::new(target, cx);
        self.tabs.panes[pi].tabs.insert(at, Tab { id, pinned: false, state: Some(Box::new(st)) });
        if front { self.activate_tab(id, window, cx); }
        self.tabs_changed(cx);
        id
    }

    /// Bring tab `tab` forward, in front of its pane and its pane in front of the window. False
    /// when the page in front could not be saved first (its dialog asks, then does it).
    pub(crate) fn activate_tab(&mut self, tab: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((pi, ti)) = self.tabs.find(tab) else { return false };
        if self.tabs.front() == tab { return true }
        if !self.save_before(cx, move |w, window, cx| { w.activate_tab(tab, window, cx); }) { return false }
        let st = self.tabs.panes[pi].tabs[ti].state.take().unwrap_or_else(|| Box::new(TabState::new(None, cx)));
        let left = self.install(st, cx);
        let fp = self.tabs.focused();
        let fa = self.tabs.panes[fp].active;
        self.tabs.panes[fp].tabs[fa].state = Some(left);
        if fp != pi { self.swap_anchors(fp); self.swap_anchors(pi); }
        self.tabs.focus = self.tabs.panes[pi].id;
        self.tabs.panes[pi].active = ti;
        self.came_forward(window, cx);
        true
    }

    /// `st` into the `Workspace`'s fields; what was there comes back, parked. A page still being
    /// read for the one leaving is opened when it comes back.
    fn install(&mut self, mut st: Box<TabState>, cx: &mut Context<Self>) -> Box<TabState> {
        self.remember_scroll(cx);
        let reading = self.opening.take().or_else(|| self.downloading.take());
        self.preloaded = None;
        let pending = st.pending.take();
        self.folder_page.update(cx, |p, _| {
            // The worker writes to the front page. Requeue visible cards when this tab returns.
            p.thumb_task = None;
            p.thumb_queue.borrow_mut().clear();
        });
        self.swap_tab(&mut st, cx);
        st.pending = reading;
        self.tab_pending = pending;
        st
    }

    /// A tab just came forward: what it waits to open, the keys, the top-level folder in front.
    fn came_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.row_menu = None; self.doc_menu = false; self.doc_sub = None; self.mode_menu = false; self.shut_create_menu(cx);
        self.crumb_menu = None; self.doc_info = None; self.trash_page.update(cx, |p, _| p.close_menus()); self.tabs.menu = None;
        // a folder page's view and order are the window's preferences, changed meanwhile maybe in another tab
        self.load_page_view(cx);
        // its page went away while it waited behind
        if self.view == View::Doc && self.current.as_ref().is_some_and(|c| !self.entries.iter().any(|e| &e.id == c)) {
            self.current = None; self.editor = None; self.editor_sub = None; self.view = View::Default;
        }
        if let Some(t) = self.tab_pending.take() { self.open_target(&t, window, cx); }
        if self.view == View::Doc && let Some(ed) = &self.editor {
            if !cfg!(mobile) && let Some(pinned) = crate::prefs::prefs().outline_pinned && ed.read(cx).cat_pinned != pinned {
                ed.update(cx, |e, cx| { e.cat_pinned = pinned; cx.notify(); });
            }
            if !cfg!(mobile) { let f = ed.read(cx).focus.clone(); window.focus(&f, cx); }
        } else { window.focus(&self.focus, cx); }
        let shown = if self.view == View::Doc { self.current.clone() } else { self.folder_current.clone() };
        if let Some(id) = shown && self.store.set_active(&id) { cx.defer(crate::app::settings::top_switched); }
        // the disk may have moved on while it waited (#497)
        crate::disk_watch::look_again();
        // a sibling tab or window on its page edited it meanwhile, and saved or not
        if self.unsaved { self.schedule_save(window, cx); }
        self.tabs_changed(cx);
        cx.notify();
    }

    /// ⌘W: the tab in front. A pinned one stays (the next tab comes forward, or a new one); the
    /// last one closes the window.
    pub(crate) fn close_front_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tabs_on() || self.tabs.count() == 1 { self.close_window(window, cx); return }
        if self.tabs.front_pinned() {
            let pi = self.tabs.focused();
            let next = self.tabs.panes[pi].tabs.iter().find(|t| !t.pinned).map(|t| t.id);
            match next { Some(t) => { self.activate_tab(t, window, cx); } None => { self.new_tab(None, true, window, cx); } }
            return;
        }
        let tab = self.tabs.front();
        self.close_tab(tab, window, cx);
    }

    /// Close tab `tab`, saving it first when it is in front; its pane goes with its last tab.
    pub(crate) fn close_tab(&mut self, tab: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.tabs.find(tab) else { return };
        if self.tabs.count() == 1 { self.close_window(window, cx); return }
        let front = self.tabs.front() == tab;
        if front {
            if !self.save_before(cx, move |w, window, cx| w.close_tab(tab, window, cx)) { return }
            let pane = &self.tabs.panes[pi];
            // the one after it, else before it; with none, the pane in front of the others
            let next = if pane.tabs.len() > 1 { pane.tabs[if ti + 1 < pane.tabs.len() { ti + 1 } else { ti - 1 }].id }
                else {
                    let leaves = self.tabs.leaves();
                    let at = leaves.iter().position(|p| *p == pane.id).unwrap_or(0);
                    let other = leaves.get(at + 1).or_else(|| at.checked_sub(1).and_then(|i| leaves.get(i))).copied().unwrap_or(pane.id);
                    let o = &self.tabs.panes[self.tabs.pane_ix(other).unwrap_or(0)];
                    o.tabs[o.active].id
                };
            if !self.activate_tab(next, window, cx) { return }
        }
        let (pi, ti) = self.tabs.find(tab).unwrap_or((pi, ti));
        let pane = &mut self.tabs.panes[pi];
        let t = pane.tabs.remove(ti);
        if pane.active > ti || pane.active >= pane.tabs.len() { pane.active = pane.active.saturating_sub(1); }
        let pane_id = pane.id;
        let target = t.state.as_ref().and_then(|s| s.target());
        self.tabs.closed.push(Closed { target, pane: pane_id, index: ti, pinned: t.pinned });
        if self.tabs.closed.len() > CLOSED_MAX { self.tabs.closed.remove(0); }
        if self.tabs.panes[pi].tabs.is_empty() { self.tabs.panes.remove(pi); self.tabs.root.remove(pane_id); }
        if let Some(st) = t.state { self.drop_tab(*st, window, cx); }
        self.tabs.menu = None;
        self.tabs_changed(cx);
        cx.notify();
    }

    /// A closed tab's state goes: its document is let go when nothing else shows it.
    fn drop_tab(&mut self, st: TabState, window: &mut Window, cx: &mut Context<Self>) {
        let id = st.current.clone();
        drop(st);
        if let Some(id) = id && self.document_peers(&id, window, cx).is_empty() && self.current.as_deref() != Some(id.as_str()) { self.store.forget_loaded(&id); }
    }

    /// 关闭其他标签页 / 关闭右侧标签页: pinned ones stay.
    pub(crate) fn close_tabs_but(&mut self, keep: u64, right_only: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.tabs.find(keep) else { return };
        if !self.activate_tab(keep, window, cx) { return }
        let ids: Vec<u64> = self.tabs.panes[pi].tabs.iter().enumerate().filter(|(i, t)| *i != ti && !t.pinned && (!right_only || *i > ti)).map(|(_, t)| t.id).collect();
        for id in ids { self.close_tab(id, window, cx); }
    }

    /// ⇧⌘T: the tab closed last, back in its pane and place when they are still there.
    pub(crate) fn reopen_closed_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.tabs.closed.pop() else { return };
        let id = self.tabs.id();
        let pi = self.tabs.pane_ix(c.pane).unwrap_or_else(|| self.tabs.focused());
        let pane = &mut self.tabs.panes[pi];
        let pinned = pane.pinned();
        let at = if c.pinned { c.index.min(pinned) } else { c.index.clamp(pinned, pane.tabs.len()) };
        pane.tabs.insert(at, Tab { id, pinned: c.pinned, state: Some(Box::new(TabState::new(c.target, cx))) });
        if pane.active >= at { pane.active += 1; }
        self.activate_tab(id, window, cx);
    }

    /// ⌘1–8: the pane's tab at `n`; ⌘9 (`None`): its last.
    pub(crate) fn select_tab(&mut self, n: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let p = &self.tabs.panes[self.tabs.focused()];
        let i = match n { Some(n) if n < p.tabs.len() => n, Some(_) => return, None => p.tabs.len() - 1 };
        let t = p.tabs[i].id;
        self.activate_tab(t, window, cx);
    }

    /// ⌃Tab / ⌃⇧Tab: the next or previous tab of the pane, round.
    pub(crate) fn step_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let p = &self.tabs.panes[self.tabs.focused()];
        let n = p.tabs.len();
        if n < 2 { return }
        let i = if forward { (p.active + 1) % n } else { (p.active + n - 1) % n };
        let t = p.tabs[i].id;
        self.activate_tab(t, window, cx);
    }

    /// 固定 / 取消固定: a pinned tab goes to the end of the pinned ones, an unpinned one right after them.
    pub(crate) fn toggle_tab_pin(&mut self, tab: u64, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.tabs.find(tab) else { return };
        let pane = &mut self.tabs.panes[pi];
        let active = pane.tabs[pane.active].id;
        let mut t = pane.tabs.remove(ti);
        t.pinned = !t.pinned;
        let at = pane.pinned();
        pane.tabs.insert(at, t);
        pane.active = pane.tabs.iter().position(|t| t.id == active).unwrap_or(0);
        self.tabs.menu = None;
        self.tabs_changed(cx);
        cx.notify();
    }

    /// A tab dragged onto another's place in a strip (`before`: in front of it); `to_pane` with
    /// `at == None`: the end of that pane's tabs.
    pub(crate) fn move_tab(&mut self, tab: u64, to_pane: u64, at: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.tabs.find(tab) else { return };
        if at == Some(tab) { return }
        let from_pane = self.tabs.panes[pi].id;
        let was_front = self.tabs.front() == tab;
        // the pane left behind keeps a tab in front of it (the one in front of the window can't leave its pane empty-handed)
        if from_pane != to_pane && was_front && !self.activate_tab(self.pane_front_after(pi, tab), window, cx) { return }
        let (pi, ti) = self.tabs.find(tab).unwrap_or((pi, ti));
        let src = &mut self.tabs.panes[pi];
        let src_active = src.tabs[src.active].id;
        let t = src.tabs.remove(ti);
        if src.tabs.is_empty() { let id = src.id; self.tabs.panes.remove(pi); self.tabs.root.remove(id); }
        else { src.active = src.tabs.iter().position(|t| t.id == src_active).unwrap_or(src.active.min(src.tabs.len() - 1)); }
        let Some(di) = self.tabs.pane_ix(to_pane) else { return };
        let dst = &mut self.tabs.panes[di];
        let dst_active = dst.tabs.get(dst.active).map(|t| t.id);
        let pinned = dst.pinned();
        let mut at = at.and_then(|a| dst.tabs.iter().position(|t| t.id == a)).unwrap_or(dst.tabs.len());
        let mut t = t;
        // a tab lands among its own kind: dropped among the pinned ones it pins
        t.pinned = if at < pinned { true } else if at > pinned { false } else { t.pinned };
        if !t.pinned { at = at.max(pinned) }
        let moved = t.id;
        dst.tabs.insert(at, t);
        dst.active = dst_active.and_then(|a| dst.tabs.iter().position(|t| t.id == a)).unwrap_or(at);
        // dropped in another pane: it comes forward there
        if from_pane != to_pane { self.activate_tab(moved, window, cx); }
        self.tabs_changed(cx);
        cx.notify();
    }

    /// The tab of pane `pi` to bring forward when `leaving` leaves it, or another pane's.
    fn pane_front_after(&self, pi: usize, leaving: u64) -> u64 {
        let p = &self.tabs.panes[pi];
        if let Some(t) = p.tabs.iter().rev().find(|t| t.id != leaving) { return t.id }
        let o = self.tabs.panes.iter().find(|o| o.id != p.id).unwrap_or(p);
        o.tabs[o.active].id
    }

    /// 向右分屏 / 向下分屏, and a tab let go at a pane's edge: `tab` (a copy of the page in front
    /// when `None`) in a new pane at that side of `pane`.
    pub(crate) fn split_pane(&mut self, pane: u64, zone: Zone, tab: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tabs_on() { return }
        let (axis, before) = match zone { Zone::Left => (Axis::Row, true), Zone::Right => (Axis::Row, false), Zone::Top => (Axis::Column, true), Zone::Bottom => (Axis::Column, false), Zone::Center => return };
        let new = self.tabs.id();
        // a pane of its own tab alone, split by itself: nothing to split
        if let Some(t) = tab && let Some((pi, _)) = self.tabs.find(t) && self.tabs.panes[pi].id == pane && self.tabs.panes[pi].tabs.len() == 1 { return }
        if !self.tabs.root.split(pane, new, axis, before) { return }
        match tab {
            Some(t) => {
                // an empty pane holds its place until the tab is moved in
                let id = self.tabs.id();
                self.tabs.panes.push(Pane { id: new, tabs: vec![Tab { id, pinned: false, state: Some(Box::new(TabState::new(None, cx))) }], active: 0, anchors: Anchors::default() });
                self.move_tab(t, new, None, window, cx);
                if let Some(pi) = self.tabs.pane_ix(new) { self.tabs.panes[pi].tabs.retain(|t| t.id != id); self.tabs.panes[pi].active = 0; }
                self.activate_tab(t, window, cx);
            }
            None => {
                let target = self.target_now();
                let id = self.tabs.id();
                self.tabs.panes.push(Pane { id: new, tabs: vec![Tab { id, pinned: false, state: Some(Box::new(TabState::new(target, cx))) }], active: 0, anchors: Anchors::default() });
                self.activate_tab(id, window, cx);
            }
        }
        self.tabs_changed(cx);
        cx.notify();
    }

    /// 在右侧打开: `id` in a pane to the right of the one in front.
    fn open_to_side(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.new_tab(Some(id.to_string()), false, window, cx);
        let pane = self.tabs.focus;
        self.split_pane(pane, Zone::Right, Some(tab), window, cx);
    }

    /// The layout changed: written down shortly (the main window's alone).
    pub(crate) fn tabs_changed(&mut self, cx: &mut Context<Self>) {
        if self.frame != crate::quick_note::Frame::Main || self.tabs.window_closed || self.starting() { return }
        self.tabs.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(600)).await;
            let _ = this.update(cx, |w, _| w.save_tabs());
        }));
    }

    /// Each frame: another page in the same tab is written down too (#692) — only the tabs' own changes were,
    /// so a Quiet ended without 退出 came back on the page the tab had first shown.
    pub(crate) fn note_shown(&mut self, cx: &mut Context<Self>) {
        if self.tabs.window_closed || self.starting() { return }
        let now = self.saved_target_now();
        if self.tabs.moved(now) { self.tabs_changed(cx); }
    }

    /// The layout into `Settings::tabs`. Not before the last one is back (`open_start`): it would be lost.
    pub(crate) fn save_tabs(&mut self) {
        if self.frame != crate::quick_note::Frame::Main || self.starting() { return }
        self.tabs.save_task = None;
        let front = self.saved_target_now();
        let Some(saved) = self.tabs.saved(&front) else { return };
        let mut s = self.store.settings();
        let tabs = serde_json::to_value(saved).ok();
        if s.tabs == tabs { return }
        s.tabs = tabs;
        if let Err(e) = self.store.save_settings(&s) { crate::logging::write(&format!("Could not save the tabs: {e:#}")); }
    }

    fn saved_target_now(&self) -> Option<String> {
        if self.view == View::Doc && let Some(id) = self.opening.as_ref().or(self.downloading.as_ref()) { return Some(id.clone()) }
        saved_target_of(self.view, self.settings_from, &self.current, &self.folder_current).or_else(|| non_settings(self.tab_pending.clone()))
    }

    /// The layout written down last time, back: each pane's tab in front opened (it is drawn), the
    /// others when they come forward. False when there was none, or nothing of it is still there.
    pub(crate) fn restore_tabs(&mut self, reveal: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.frame != crate::quick_note::Frame::Main { return false }
        let Some(saved) = self.store.settings().tabs.and_then(|v| serde_json::from_value::<SavedNode>(v).ok()) else { return false };
        let mut panes = vec![];
        let mut focus = None;
        let Some(root) = self.restored_node(saved, &mut panes, &mut focus, cx) else { return false };
        if panes.iter().map(|p: &Pane| p.tabs.len()).sum::<usize>() < 2 && panes.first().is_some_and(|p| p.tabs[0].state.as_ref().is_some_and(|s| s.pending.is_none())) { return false }
        let focus = focus.unwrap_or(panes[0].id);
        // the tab in front now (nothing open yet) goes; each pane's own comes forward, the focused one last
        let order: Vec<u64> = { let mut v = vec![]; root.leaves(&mut v); v.retain(|p| *p != focus); v.push(focus); v };
        let first = &mut panes[0];
        let st = first.tabs[first.active].state.take().unwrap_or_else(|| Box::new(TabState::new(None, cx)));
        let blank = self.install(st, cx);
        drop(blank);
        let pane0 = panes[0].id;
        self.tabs = Layout { panes, root, focus: pane0, next: self.tabs.next + 1000, ..Default::default() };
        self.tabs.next = self.tabs.panes.iter().flat_map(|p| p.tabs.iter().map(|t| t.id).chain([p.id])).max().unwrap_or(0) + 1;
        self.came_forward(window, cx);
        for p in order {
            let Some(pi) = self.tabs.pane_ix(p) else { continue };
            let t = self.tabs.panes[pi].tabs[self.tabs.panes[pi].active].id;
            self.activate_tab(t, window, cx);
        }
        // with no sidebar kept (restore.rs): the way to the page in front unfolds, as `open_start` does
        if reveal && let Some(id) = self.current.clone() { self.reveal_in_tree(&id, cx); }
        true
    }

    fn restored_node(&mut self, n: SavedNode, panes: &mut Vec<Pane>, focus: &mut Option<u64>, cx: &mut Context<Self>) -> Option<Node> {
        match n {
            SavedNode::Pane { tabs, active, focus: f } => {
                let known = |w: &Self, t: &Option<String>| t.as_deref().is_none_or(|t| t == TRASH || t == GRAPH || w.entries.iter().any(|e| e.id == t));
                let tabs: Vec<SavedTab> = tabs.into_iter().map(|mut t| { t.target = non_settings(t.target); t }).collect();
                let active_target = tabs.get(active).map(|t| t.target.clone());
                let tabs: Vec<SavedTab> = tabs.into_iter().filter(|t| known(self, &t.target)).collect();
                if tabs.is_empty() { return None }
                let base = panes.iter().flat_map(|p| p.tabs.iter().map(|t| t.id).chain([p.id])).max().unwrap_or(10) + 1;
                let id = base;
                let active = active_target.and_then(|a| tabs.iter().position(|t| t.target == a)).unwrap_or(0);
                let tabs = tabs.into_iter().enumerate().map(|(i, t)| Tab { id: base + 1 + i as u64, pinned: t.pinned, state: Some(Box::new(TabState::new(t.target, cx))) }).collect();
                if f { *focus = Some(id) }
                panes.push(Pane { id, tabs, active, anchors: Anchors::default() });
                Some(Node::Leaf(id))
            }
            SavedNode::Split { axis, ratio, a, b } => {
                let a = self.restored_node(*a, panes, focus, cx);
                let b = self.restored_node(*b, panes, focus, cx);
                match (a, b) {
                    (Some(a), Some(b)) => Some(Node::Split { axis, ratio: ratio.clamp(0.15, 0.85), a: Box::new(a), b: Box::new(b) }),
                    (a, b) => a.or(b),
                }
            }
        }
    }

    /// Editors of this window's tabs behind (not the one in front) on `id`'s file.
    pub(crate) fn parked_editors(&self, id: &str) -> Vec<Entity<Editor>> {
        self.tabs.panes.iter().flat_map(|p| p.tabs.iter()).filter_map(|t| t.state.as_ref())
            .filter(|s| s.current.as_deref().is_some_and(|c| self.store.same_file(c, id)))
            .filter_map(|s| s.editor.clone()).collect()
    }

    /// The pages open in the tabs behind, each with its editor.
    pub(crate) fn parked_pages_open(&self) -> Vec<(String, Entity<Editor>)> {
        self.tabs.panes.iter().flat_map(|p| p.tabs.iter()).filter_map(|t| { let s = t.state.as_ref()?; Some((s.current.clone()?, s.editor.clone()?)) }).collect()
    }

    /// Every page this window shows, in front and in the tabs behind.
    pub(crate) fn all_editors(&self) -> Vec<Entity<Editor>> {
        self.editor.iter().cloned().chain(self.tabs.panes.iter().flat_map(|p| p.tabs.iter()).filter_map(|t| t.state.as_ref()?.editor.clone())).collect()
    }

    /// The tabs behind on `id`'s file (or one of its twins) take note that their page has edits
    /// not yet on disk (`saved`: they are on disk now, and the copy they hold is that one).
    pub(crate) fn parked_unsaved(&mut self, id: &str, twins: &[String], unsaved: bool) {
        for s in self.tabs.panes.iter_mut().flat_map(|p| p.tabs.iter_mut()).filter_map(|t| t.state.as_mut()) {
            if s.current.as_ref().is_some_and(|c| c == id || twins.contains(c)) { s.unsaved = unsaved; if !unsaved { s.dirty_since = None; s.status = SaveStatus::Saved; } }
        }
    }

    /// A tab's title and glyph, from what it shows.
    fn tab_face(&self, view: View, current: &Option<String>, folder: &Option<String>, pending: &Option<String>) -> (SharedString, Glyph) {
        use crate::l10n::tr;
        let entry = |id: &str| self.entries.iter().find(|e| e.id == id);
        let page = |id: &str| -> (SharedString, Glyph) {
            match entry(id) {
                Some(e) if e.meta.folder.is_some() || crate::shared_store::top_of_row(id).is_some() => (crate::l10n::display_title(&e.title).into(), Glyph::Icon("folder")),
                Some(e) => {
                    let glyph = match &e.icon { Some(em) if !e.meta.named_by_file() => Glyph::Emoji(em.clone()), _ => Glyph::Icon(crate::search::file_glyph(&e.meta)) };
                    (crate::l10n::display_title(&e.title).into(), glyph)
                }
                None => (tr("未找到", "Not found").into(), Glyph::Icon("doc")),
            }
        };
        match (view, pending.as_deref()) {
            (View::Default, Some(TRASH)) | (View::Trash, _) => (tr("回收站", "Trash").into(), Glyph::Icon("bin")),
            (View::Default, Some(SETTINGS)) | (View::Settings, _) => (tr("设置", "Settings").into(), Glyph::Icon("settings-gear")),
            (View::Default, Some(GRAPH)) | (View::Graph, _) => (tr("关系图", "Graph").into(), Glyph::Icon("graph")),
            (View::Default, Some(id)) => page(id),
            (View::Doc, _) => current.as_deref().map(page).unwrap_or_else(|| (tr("正在打开…", "Opening…").into(), Glyph::Icon("doc"))),
            (View::Folder, _) => folder.as_deref().map(page).unwrap_or_else(|| (tr("新标签页", "New Tab").into(), Glyph::Icon("folder"))),
            (View::Default, None) => (tr("新标签页", "New Tab").into(), Glyph::Icon("folder")),
        }
    }

    fn face_of(&self, t: &Tab, cx: &App) -> (SharedString, Glyph) {
        // a day's note that has no file yet: by the name it will have
        let (view, current, editor) = match &t.state { Some(s) => (s.view, &s.current, &s.editor), None => (self.view, &self.current, &self.editor) };
        if view == View::Doc && current.is_none() && let Some(e) = editor.as_ref().map(|e| e.read(cx)).filter(|e| e.draft.is_some()) { return (e.core.doc.title.text.clone().into(), Glyph::Icon("doc")) }
        match &t.state {
            Some(s) => self.tab_face(s.view, &s.current, &s.folder_current, &s.pending),
            None => self.tab_face(self.view, &self.current, &self.folder_current, &self.tab_pending),
        }
    }

    /// Pane `pane`'s strip: its tabs, then "+"; `corner`: it sits in the window's top-left corner
    /// with the sidebar closed, so it keeps clear of the traffic lights and holds the sidebar's button.
    /// The tabs shrink together to `TAB_MIN_W` and past that scroll sideways (Chrome's), under an
    /// overlay scrollbar along the strip's foot.
    pub(crate) fn render_strip(&self, pane: u64, corner: bool, cx: &mut Context<Self>) -> AnyElement {
        // under the caption buttons (Windows, Linux) the strip keeps their room: the tabs and "+" end before them
        let right = if self.tabs.top_right() == pane { crate::ui::WINDOW_CONTROLS_W.max(8.) } else { 8. };
        let left = if corner { theme::traffic_lights_w() + 4. + 28. } else { 0. };
        let Some(p) = self.tabs.pane_ix(pane).map(|i| &self.tabs.panes[i]) else { return div().into_any_element() };
        let focused = pane == self.tabs.focus;
        let page = if p.tabs.get(p.active).is_some_and(|t| t.state.is_none() && self.view == View::Doc) { crate::editor_theme::Theme::bg_body() } else { Theme::bg_body() };
        let strip_bg = Theme::bg_overlay();
        let sc = self.tabs.strip_of(pane);
        // a new tab, or another brought forward: scrolled fully into view
        let front = p.tabs.get(p.active).map_or(0, |t| t.id);
        // (or the strip resized, a narrower window scrolling it away)
        let strip_w = sc.width.get() as i32;
        if sc.seen.get() != (front, p.tabs.len(), strip_w) {
            sc.seen.set((front, p.tabs.len(), strip_w));
            sc.handle.scroll_to_item(p.active);
            sc.settle.set(2);
        }
        let hovered = self.tabs.hovered;
        // how wide the unpinned tabs come out in last frame's strip (less "+" and the insets): narrow
        // ones show their icon and close button only
        // (a pinned tab is as wide as the rest and keeps its title, Obsidian's and VS Code's way: the
        // user, 2026-12-18, over Chrome's icon alone, which left two pinned pages looking the same)
        let n = p.tabs.len().max(1);
        let titled = sc.width.get() == 0. || {
            let room = sc.width.get() - left - right - 34. + OVERLAP * p.tabs.len().saturating_sub(1) as f32;
            room / n as f32 >= TITLE_W
        };
        let tabs = p.tabs.iter().enumerate().map(|(i, t)| {
            let (title, glyph) = self.face_of(t, cx);
            let active = i == p.active;
            let id = t.id;
            let pinned = t.pinned;
            let dragged = DraggedTab { tab: id, title: title.clone(), glyph: glyph.clone() };
            // the line on this tab's left, between it and the one before: not beside the tab in front
            // or the one under the pointer
            let prev = i.checked_sub(1).map(|j| (j == p.active, p.tabs[j].id));
            let divider = prev.is_some_and(|(prev_active, prev_id)| !active && !prev_active && hovered != Some(id) && hovered != Some(prev_id));
            // the face of the tab in front, one surface with the page: rounded at the top, flaring out at
            // the foot by an inward arc either side; one path, so its feet cover nothing of a neighbour's
            let face = active.then(|| canvas(|_, _, _| {}, move |b, _, window, _| if let Some(p) = tab_face(b) { window.paint_path(p, page) }).absolute().inset_0());
            // under the pointer, a tab behind lights a rounded field inside its face, in the strip's middle
            let lit = (!active).then(|| div().absolute().top_0().bottom(px(FOOT)).left(px(FLARE)).right(px(FLARE)).rounded(px(8.))
                .group_hover("tab", |s| s.bg(Theme::fill_hover())));
            let rec = self.tabs.places.clone();
            div()
                .id(("tab", id))
                .child(canvas(move |b, _, _| { rec.borrow_mut().tabs.insert(id, b); }, |_, _, _, _| {}).absolute().inset_0())
                .group("tab")
                .relative()
                .h_full()
                .flex_none()
                .flex_1().min_w(px(TAB_MIN_W)).max_w(px(TAB_MAX_W))
                .when(i > 0, |d| d.ml(px(-OVERLAP)))
                .no_drag()
                .children(face)
                .children(lit)
                .when(divider, |d| d.child(div().absolute().left(px(OVERLAP / 2. - 1.)).top(px((STRIP_H - STRIP_TOP - FOOT - 16.) / 2.)).h(px(16.)).w(px(1.)).bg(Theme::line_sheet())))
                .child(div().relative().size_full().flex().items_center().gap(px(6.)).pb(px(FOOT))
                    // Chrome's contents inset (20 from the slot); the close button clear of the next tab's overlap
                    .pl(px(FLARE + 8.)).pr(px(FLARE + 6.))
                    .text_size(px(13.))
                    .text_color(if active { Theme::text() } else { Theme::text_caption() })
                    .when(active && !focused, |d| d.opacity(0.85))
                    .child(glyph.el())
                    .when(titled, |d| d
                        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(title.clone()))))
                    .when(!titled, |d| d.justify_between())
                    // a pinned tab's close button is a pin, always shown, that unpins it
                    .when(pinned, |d| d
                        .child(div().flex_none().size(px(20.)).flex().items_center().justify_center().rounded(px(4.))
                            .id(("tab-pin", id))
                            .hover(|s| s.bg(Theme::fill_hover_strong()))
                            .child(icon("pin", 12., Theme::icon()))
                            .tip_label(crate::l10n::tr("取消固定", "Unpin").to_string(), crate::ui::TipSide::Below)
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |w, _, _, cx| { cx.stop_propagation(); w.toggle_tab_pin(id, cx) }))))
                    .when(!pinned, |d| d
                        .child(div().flex_none().size(px(20.)).flex().items_center().justify_center().rounded(px(4.))
                            .id(("tab-x", id))
                            .when(!active, |d| d.invisible().group_hover("tab", |s| s.visible()))
                            .hover(|s| s.bg(Theme::fill_hover_strong()))
                            .child(icon("x", 12., Theme::icon()))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |w, _, window, cx| { cx.stop_propagation(); w.close_tab(id, window, cx) })))))
                .on_hover(cx.listener(move |w, on: &bool, _, cx| {
                    let next = if *on { Some(id) } else if w.tabs.hovered == Some(id) { None } else { w.tabs.hovered };
                    if next != w.tabs.hovered { w.tabs.hovered = next; cx.notify(); }
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(move |w, _, window, cx| { w.activate_tab(id, window, cx); }))
                .on_mouse_up(MouseButton::Middle, cx.listener(move |w, _, window, cx| w.close_tab(id, window, cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(move |w, ev: &MouseDownEvent, _, cx| { w.tabs.menu = Some((id, crate::design::menu::at_pointer(ev.position))); cx.notify(); }))
                .on_drag(dragged, |d, _, _, cx| { DRAGGING.with(|g| g.set(Some(d.tab))); cx.new(|_| d.clone()) })
                .drag_over::<DraggedTab>(|s, _, _, _| s.border_l_2().border_color(drop_bar()))
                .on_drop(cx.listener(move |w, d: &DraggedTab, window, cx| { cx.stop_propagation(); w.tabs.drop = None; w.move_tab(d.tab, pane, Some(id), window, cx) }))
                .into_any_element()
        }).collect::<Vec<_>>();
        let handle = sc.handle.clone();
        // as wide as the tabs at their widest (overlapping), so "+" follows the last tab; narrower when
        // the strip has less room, the tabs giving way together and then scrolling
        let want = TAB_MAX_W * p.tabs.len() as f32 - OVERLAP * p.tabs.len().saturating_sub(1) as f32;
        let row = div()
            .id(("strip-tabs", pane))
            .size_full()
            .flex()
            .items_end()
            .overflow_x_scroll()
            .track_scroll(&handle)
            .children(tabs)
            // let go past the last tab: the end of this pane's tabs
            .on_drop(cx.listener(move |w, d: &DraggedTab, window, cx| { cx.stop_propagation(); w.tabs.drop = None; w.tabs.edge = None; w.move_tab(d.tab, pane, None, window, cx) }))
            // a mouse wheel turned, or turned with ⇧ held, scrolls the tabs sideways (a trackpad's
            // sideways swipe already does, and its swipe up or down leaves them be)
            .on_scroll({
                let h = handle.clone();
                cx.listener(move |_, ev: &ScrollEvent, window, cx| {
                    let d = ev.delta.pixel_delta(window.line_height());
                    if !d.x.is_zero() || d.y.is_zero() || !(ev.modifiers.shift || !ev.delta.precise()) { return }
                    if scroll_by(&h, d.y) { cx.notify(); }
                })
            })
            // a tab dragged near either end scrolls them that way
            .on_drag_move(cx.listener(move |w, ev: &DragMoveEvent<DraggedTab>, window, cx| {
                let (b, at) = (ev.bounds, ev.event.position);
                let dir = if !b.contains(&at) { None }
                    else if at.x < b.left() + px(EDGE) { Some(-1.) } else if at.x > b.right() - px(EDGE) { Some(1.) } else { None };
                let next = dir.map(|d| (pane, d)).or_else(|| w.tabs.edge.filter(|(q, _)| *q != pane));
                if next == w.tabs.edge { return }
                w.tabs.edge = next;
                if next.is_some() && w.tabs.edge_task.is_none() {
                    w.tabs.edge_task = Some(cx.spawn_in(window, async move |this, cx| loop {
                        cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
                        if !this.update(cx, |w, cx| w.edge_step(cx)).unwrap_or(false) { let _ = this.update(cx, |w, _| w.tabs.edge_task = None); break }
                    }));
                }
            }))
            ;
        div()
            .id(("strip", pane))
            .child({ let (rec, sc) = (self.tabs.places.clone(), sc.clone()); canvas(move |b, window, _| {
                rec.borrow_mut().strips.insert(pane, b);
                // a new width: one more frame, which scrolls the tab in front back into view and drops
                // or brings back the titles
                if sc.width.replace(f32::from(b.size.width)) != f32::from(b.size.width) { window.request_animation_frame(); }
            }, |_, _, _, _| {}).absolute().inset_0() })
            .relative()
            .h(px(STRIP_H))
            .flex_none()
            .flex()
            .items_end()
            .gap(px(2.))
            .pr(px(right))
            .pt(px(STRIP_TOP))
            .pl(px(if corner { theme::traffic_lights_w() } else { 0. }))
            // a step under the page, which the tab in front joins
            .bg(strip_bg)
            .title_bar()
            .when(corner, |d| d.child(div().self_start().flex_none().h(px(crate::design::HEADER_H - 2. * STRIP_TOP)).flex().items_center().child(
                crate::ui::sidebar_opener("open-sidebar-tabs").ml(px(4.)).icon(crate::sidebar::toggle_glyph(false))
                    .on_click(cx.listener(|w, _, _, cx| w.set_sidebar(true, cx))))))
            // the tabs take what they want up to the room there is, then scroll; "+" right after the last
            // (Chrome's: 6 from its face, as two faces stand), so it stays at the right end once they scroll
            .child(div().relative().flex_1().min_w_0().max_w(px(want)).h_full().child(row).child(strip_bar(sc)))
            .child(div().self_start().flex_none().h(px(crate::design::HEADER_H - 2. * STRIP_TOP)).flex().items_center().ml(px(6. - FLARE - 2.)).child(
                crate::design::Button::ghost(("tab-new", pane)).no_drag().icon("plus")
                    .tip(crate::l10n::tr("新建标签页", "New Tab"), Some(crate::shortcuts::hint("tabs::NewTab", "⌘ + T")))
                    .on_click(cx.listener(move |w, _, window, cx| {
                        if w.tabs.focus != pane { let p = &w.tabs.panes[w.tabs.pane_ix(pane).unwrap_or(0)]; let t = p.tabs[p.active].id; if !w.activate_tab(t, window, cx) { return } }
                        w.new_tab(None, true, window, cx);
                    }))))
            // the rest of the strip, past "+" (the window's title bar): the end of this pane's tabs for a drop
            .on_drop(cx.listener(move |w, d: &DraggedTab, window, cx| { cx.stop_propagation(); w.tabs.drop = None; w.tabs.edge = None; w.move_tab(d.tab, pane, None, window, cx) }))
            .into_any_element()
    }

    /// The tab's right-click menu.
    pub(crate) fn render_tab_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::design::{MenuItem, MenuSeparator, Popover};
        use crate::l10n::tr;
        let (tab, pos) = self.tabs.menu?;
        let (pi, ti) = self.tabs.find(tab)?;
        let pane = &self.tabs.panes[pi];
        let pinned = pane.tabs[ti].pinned;
        let pane_id = pane.id;
        let others = pane.tabs.iter().enumerate().any(|(i, t)| i != ti && !t.pinned);
        let right = pane.tabs.iter().enumerate().any(|(i, t)| i > ti && !t.pinned);
        let target = match &pane.tabs[ti].state { Some(s) => s.target(), None => self.target_now() };
        let doc = target.as_deref().is_some_and(|t| !t.starts_with("view:"));
        let close = |w: &mut Workspace| w.tabs.menu = None;
        let menu = Popover::new("tab-menu").menu().w(px(220.))
            .on_mouse_down_out(cx.listener(move |w, _, _, cx| { close(w); cx.notify(); }))
            .keyboard(crate::app::docmenu::on_ws(cx, move |w, cx| { close(w); cx.notify(); }))
            .child(MenuItem::new("tab-close").label(tr("关闭", "Close")).shortcut(crate::shortcuts::hint("tabs::CloseTab", "⌘ + W"))
                .on_click(cx.listener(move |w, _, window, cx| w.close_tab(tab, window, cx))))
            .child(MenuItem::new("tab-close-others").label(tr("关闭其他标签页", "Close Other Tabs")).disabled(!others)
                .on_click(cx.listener(move |w, _, window, cx| { close(w); w.close_tabs_but(tab, false, window, cx) })))
            .child(MenuItem::new("tab-close-right").label(tr("关闭右侧标签页", "Close Tabs to the Right")).disabled(!right)
                .on_click(cx.listener(move |w, _, window, cx| { close(w); w.close_tabs_but(tab, true, window, cx) })))
            .child(MenuSeparator::new())
            .child(MenuItem::new("tab-pin").icon(if pinned { "pin-off" } else { "pin" }).label(if pinned { tr("取消固定", "Unpin") } else { tr("固定", "Pin") })
                .on_click(cx.listener(move |w, _, _, cx| w.toggle_tab_pin(tab, cx))))
            .child(MenuSeparator::new())
            .child(MenuItem::new("tab-split-right").label(tr("向右分屏", "Split Right"))
                .on_click(cx.listener(move |w, _, window, cx| { close(w); w.split_tab(tab, pane_id, Zone::Right, window, cx) })))
            .child(MenuItem::new("tab-split-down").label(tr("向下分屏", "Split Down"))
                .on_click(cx.listener(move |w, _, window, cx| { close(w); w.split_tab(tab, pane_id, Zone::Bottom, window, cx) })))
            .when(doc && !cfg!(any(target_family = "wasm", mobile)), |m| m.child(MenuItem::new("tab-window").label(tr("在新窗口中打开", "Open in New Window"))
                .on_click(cx.listener(move |w, _, window, cx| { close(w); w.tab_to_window(tab, None, window, cx) }))));
        Some(deferred(anchored().anchor(Anchor::TopLeft).position(pos).snap_to_window_with_margin(crate::design::menu::margin()).child(menu.fit(crate::design::room(pos, Anchor::TopLeft)))).with_priority(crate::design::layer::MENU).into_any_element())
    }

    /// 向右分屏 / 向下分屏 from a tab's menu: a copy of its page beside it (the tab itself when its
    /// pane has others to keep).
    fn split_tab(&mut self, tab: u64, pane: u64, zone: Zone, window: &mut Window, cx: &mut Context<Self>) {
        if !self.activate_tab(tab, window, cx) { return }
        self.split_pane(pane, zone, None, window, cx);
    }

    /// A tab to a window of its own (在新窗口中打开, or let go outside every window), or into
    /// `into`'s window: saved here first, then opened there, and closed here.
    pub(crate) fn tab_to_window(&mut self, tab: u64, into: Option<(AnyWindowHandle, u64, Zone)>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.tabs.find(tab) else { return };
        let front = self.tabs.front() == tab;
        if front && !self.save_before(cx, move |w, window, cx| w.tab_to_window(tab, into, window, cx)) { return }
        let target = if front { self.target_now() } else { self.tabs.panes[pi].tabs[ti].state.as_ref().and_then(|s| s.target()) };
        let Some(target) = target else { return };
        match into {
            Some((h, pane, zone)) => {
                let t = target.clone();
                let _ = crate::app::Win::of(h, cx).map(|h| h.update(cx, move |ws, window, cx| ws.take_tab(t, pane, zone, window, cx)));
            }
            None if !target.starts_with("view:") => self.open_in_new_window(target.clone(), window, cx),
            None => return,
        }
        if self.tabs.count() == 1 { self.close_window(window, cx) } else { self.close_tab(tab, window, cx) }
    }

    /// A tab from another window, dropped on pane `pane` at `zone`.
    pub(crate) fn take_tab(&mut self, target: String, pane: u64, zone: Zone, window: &mut Window, cx: &mut Context<Self>) {
        let pane = if pane == 0 { self.tabs.focus } else { pane };
        if self.tabs.pane_ix(pane).is_none() { return }
        let fp = self.tabs.panes[self.tabs.pane_ix(pane).unwrap_or(0)].clone_front();
        if self.tabs.focus != pane && !self.activate_tab(fp, window, cx) { return }
        let tab = self.new_tab(Some(target), zone == Zone::Center, window, cx);
        if zone != Zone::Center { self.split_pane(pane, zone, Some(tab), window, cx); }
        window.activate_window();
    }
}

impl Workspace {
    /// Where a page dragged out of a list and held at `at` would open (`DocDrop`); `card`: from a
    /// folder page, whose middle stays the page's own, so only a band along each pane's edge splits.
    pub(crate) fn doc_drop_at(&self, at: Point<Pixels>, card: bool) -> Option<DocDrop> {
        if !self.tabs_on() { return None }
        let pl = self.tabs.places.borrow();
        // on a strip: in front of the first tab whose middle is past the pointer
        if let Some((&pane, sb)) = pl.strips.iter().find(|(_, b)| b.contains(&at)) {
            let p = &self.tabs.panes[self.tabs.pane_ix(pane)?];
            let slots: Vec<(u64, Bounds<Pixels>)> = p.tabs.iter().filter_map(|t| pl.tabs.get(&t.id).map(|b| (t.id, *b))).collect();
            let before = slots.iter().find(|(_, b)| b.center().x > at.x).map(|(t, _)| *t);
            // the bar between two faces (the middle of their overlap), or after the last
            let x = match before.and_then(|t| slots.iter().find(|(s, _)| *s == t)) {
                Some((_, b)) => b.left() + px(OVERLAP / 2.),
                None => slots.last().map_or(sb.left() + px(8.), |(_, b)| b.right() - px(FLARE - 3.)),
            };
            let shade = Bounds::new(point(x - px(1.), sb.top() + px(STRIP_TOP + 4.)), size(px(2.), px(STRIP_H - STRIP_TOP - FOOT - 8.)));
            return Some(DocDrop { pane, at: DocAt::Strip(before), shade });
        }
        let (pane, b) = match pl.bodies.iter().find(|(_, b)| b.contains(&at)) {
            Some((&p, b)) => (p, *b),
            None if pl.bodies.is_empty() && !self.tabs.strip() && !self.tabs.split() => (self.tabs.focus, pl.whole.filter(|b| b.contains(&at))?),
            None => return None,
        };
        let zone = if card {
            let band = px(CARD_BAND);
            let d = [(at.x - b.left(), Zone::Left), (b.right() - at.x, Zone::Right), (at.y - b.top(), Zone::Top), (b.bottom() - at.y, Zone::Bottom)];
            let (dd, z) = d.into_iter().fold((px(f32::MAX), Zone::Center), |m, e| if e.0 < m.0 { e } else { m });
            if dd < band { z } else { return None }
        } else { zone_at(b, at) };
        let half = |w: Pixels| w * 0.5;
        let shade = match zone {
            Zone::Left => Bounds::new(b.origin, size(half(b.size.width), b.size.height)),
            Zone::Right => Bounds::new(point(b.left() + half(b.size.width), b.top()), size(half(b.size.width), b.size.height)),
            Zone::Top => Bounds::new(b.origin, size(b.size.width, half(b.size.height))),
            Zone::Bottom => Bounds::new(point(b.left(), b.top() + half(b.size.height)), size(b.size.width, half(b.size.height))),
            Zone::Center => b,
        };
        Some(DocDrop { pane, at: DocAt::Zone(zone), shade })
    }

    /// What lights up while a dragged page is held over a place it would open (`doc_drop_at`): the
    /// half of the pane a split gives it, the whole pane for a tab, a bar where it joins a strip.
    /// `bar`: the strip's bar (drawn over the carried row, which would hide it), else a pane's shade
    /// (under it).
    pub(crate) fn render_doc_drop(&self, bar: bool, window: &Window) -> Option<AnyElement> {
        let d = self.tabs.doc_drop.filter(|d| matches!(d.at, DocAt::Strip(_)) == bar)?;
        let b = d.shade;
        let el = div().absolute().left(b.left()).top(b.top()).w(b.size.width).h(b.size.height);
        Some(match d.at {
            DocAt::Strip(_) => el.rounded(px(1.)).bg(drop_bar()),
            DocAt::Zone(_) => drop_shade(el, crate::design::window_corners(b, 6., window)),
        }.into_any_element())
    }

    /// `ids` (pages dragged out of a list) opened where `d` says, each in a tab of its own: in pane
    /// `d.pane`'s middle or on its strip, or split off by its edge (the first; the rest join it there).
    pub(crate) fn open_dropped(&mut self, ids: Vec<String>, d: DocDrop, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pi) = self.tabs.pane_ix(d.pane) else { return };
        let front = self.tabs.panes[pi].clone_front();
        if self.tabs.focus != d.pane && !self.activate_tab(front, window, cx) { return }
        let mut placed: Option<u64> = None;
        for id in ids {
            match (d.at, placed) {
                (DocAt::Zone(z), None) if z != Zone::Center => {
                    let t = self.new_tab(Some(id), false, window, cx);
                    self.split_pane(d.pane, z, Some(t), window, cx);
                    placed = Some(t);
                }
                // the first in front of `before`; each after it comes in behind the one before (a new tab
                // goes right after the one in front)
                // one a tab already shows: that tab, moved there
                (DocAt::Strip(before), None) => {
                    let t = match self.tab_showing(&id) { Some(t) => { self.activate_tab(t, window, cx); t } None => self.new_tab(Some(id), true, window, cx) };
                    self.move_tab(t, d.pane, before, window, cx);
                    placed = Some(t);
                }
                _ => match self.tab_showing(&id) {
                    Some(t) => { self.activate_tab(t, window, cx); placed = Some(t); }
                    None => placed = Some(self.new_tab(Some(id), true, window, cx)),
                },
            }
        }
        self.tabs.doc_drop = None;
        cx.notify();
    }
}

impl Workspace {
    /// A frame of a dragged tab held near an end of its strip: the tabs scroll on that way. Says
    /// whether to keep going (no longer once the drag ends or leaves the end).
    fn edge_step(&mut self, cx: &mut Context<Self>) -> bool {
        if DRAGGING.with(|d| d.get()).is_none() { self.tabs.edge = None; }
        let Some((p, dir)) = self.tabs.edge else { return false };
        if scroll_by(&self.tabs.strip_of(p).handle, px(-dir * EDGE_STEP)) { cx.notify(); }
        true
    }
}

impl Workspace {
    /// A tab let go outside the window: into the window under the pointer (its pane in front), or a
    /// window of its own where there is none.
    pub(crate) fn tab_drag_watch(&self) -> impl IntoElement {
        canvas(|_, _, _| {}, move |_, _, window, _| {
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture { return }
                let Some(tab) = DRAGGING.with(|d| d.take()) else { return };
                // The web has one window: a tab let go outside it stays where it was.
                if cfg!(target_family = "wasm") { return }
                let (vs, p) = (window.viewport_size(), ev.position);
                if p.x >= px(0.) && p.y >= px(0.) && p.x < vs.width && p.y < vs.height { return }
                let o = window.bounds().origin;
                let screen = point(o.x + p.x, o.y + p.y);
                let mine = window.window_handle();
                let into = crate::app::workspaces(cx).into_iter().map(|h| h.handle()).filter(|h| h.window_id() != mine.window_id())
                    .find(|h| h.update(cx, |_, w, _| w.bounds().contains(&screen)).unwrap_or(false));
                cx.defer(move |cx| {
                    let _ = mine.update(cx, |root, window, cx| if let Ok(ws) = crate::app::ws_in(&root, cx) {
                        ws.update(cx, |w, cx| w.tab_to_window(tab, into.map(|h| (h, 0, Zone::Center)), window, cx));
                    });
                });
            });
        }).absolute().size_0()
    }

    /// The width the page being drawn has: its pane's, else the window's beside the sidebar.
    pub(crate) fn pane_w(&self, window: &Window) -> f32 {
        let w = self.tabs.pane_w.get();
        if w > 0. { w } else { f32::from(window.viewport_size().width) - self.sidebar_room(window) }
    }

    /// Before the page in front is drawn: whether the strip and the panes show (`tiled`: not a
    /// phone, not 专注模式), and the panes behind it, drawn now with their own state swapped in.
    pub(crate) fn begin_panes(&mut self, tiled: bool, window: &mut Window, cx: &mut Context<Self>) -> Vec<(u64, AnyElement)> {
        self.tabs.compact.set(!tiled);
        let total = f32::from(window.viewport_size().width) - self.sidebar_room(window);
        // measured afresh as this frame draws them
        { let vs = window.viewport_size(); let room = px(self.sidebar_room(window));
          *self.tabs.places.borrow_mut() = Places { whole: Some(Bounds::new(point(room, px(0.)), size(vs.width - room, vs.height))), ..Default::default() }; }
        let (strip, split, tl) = (self.tabs.strip(), self.tabs.split(), self.tabs.top_left());
        let widths = if split { self.tabs.widths(total) } else { Default::default() };
        let mut behind = vec![];
        if split {
            let f = self.tabs.focus;
            for p in self.tabs.leaves().into_iter().filter(|p| *p != f) {
                if let Some(el) = self.render_parked_pane(p, strip, tl, widths.get(&p).copied().unwrap_or(total), window, cx) { behind.push((p, el)) }
            }
        }
        let f = self.tabs.focus;
        self.tabs.corner.set(!self.sidebar_open && !strip && (!split || tl == f));
        self.tabs.pane_w.set(widths.get(&f).copied().unwrap_or(total));
        behind
    }

    fn render_parked_pane(&mut self, p: u64, strip: bool, tl: u64, w: f32, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pi = self.tabs.pane_ix(p)?;
        let ai = self.tabs.panes[pi].active;
        let mut st = self.tabs.panes[pi].tabs[ai].state.take()?;
        self.swap_tab(&mut st, cx);
        self.swap_anchors(pi);
        self.tabs.corner.set(!self.sidebar_open && !strip && tl == p);
        self.tabs.pane_w.set(w);
        self.settle_default(cx);
        let main = self.render_main(window, cx);
        let el = self.pane_shell(p, main, strip, tl, window, cx);
        self.swap_anchors(pi);
        self.swap_tab(&mut st, cx);
        self.tabs.panes[pi].tabs[ai].state = Some(st);
        Some(el)
    }

    /// The page in front, in its pane among the others (or under the strip, with one pane).
    pub(crate) fn end_panes(&mut self, main: AnyElement, behind: Vec<(u64, AnyElement)>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (strip, split) = (self.tabs.strip(), self.tabs.split());
        if !strip && !split { return main }
        let tl = self.tabs.top_left();
        let front = self.pane_shell(self.tabs.focus, main, strip, tl, window, cx);
        if !split { return front }
        let mut els: std::collections::HashMap<u64, AnyElement> = behind.into_iter().collect();
        els.insert(self.tabs.focus, front);
        let root = std::mem::replace(&mut self.tabs.root, Node::Leaf(0));
        let el = self.tree_el(&root, vec![], &mut els, cx);
        self.tabs.root = root;
        el
    }

    fn tree_el(&self, n: &Node, path: Vec<bool>, els: &mut std::collections::HashMap<u64, AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        match n {
            Node::Leaf(p) => els.remove(p).unwrap_or_else(|| div().into_any_element()),
            Node::Split { axis, ratio, a, b } => {
                let row = *axis == Axis::Row;
                let (mut pa, mut pb) = (path.clone(), path.clone());
                pa.push(false); pb.push(true);
                let (ea, eb) = (self.tree_el(a, pa, els, cx), self.tree_el(b, pb, els, cx));
                let measure = { let (m, path) = (self.tabs.split_bounds.clone(), path.clone()); canvas(move |b, _, _| { m.borrow_mut().insert(path, b); }, |_, _, _, _| {}).absolute().size_full() };
                let grab = {
                    let (bounds, axis, path2) = (self.tabs.split_bounds.clone(), *axis, path.clone());
                    let id = path.iter().fold(1u64, |h, b| h * 2 + *b as u64);
                    div().id(("divider", id)).absolute()
                        .when(row, |d| d.top_0().bottom_0().left(relative(*ratio)).ml(px(-DIVIDER_GRAB)).w(px(2. * DIVIDER_GRAB + 1.)).cursor_col_resize())
                        .when(!row, |d| d.left_0().right_0().top(relative(*ratio)).mt(px(-DIVIDER_GRAB)).h(px(2. * DIVIDER_GRAB + 1.)).cursor_row_resize())
                        .on_mouse_down(MouseButton::Left, cx.listener(move |w, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if ev.click_count == 2 { if let Some(Node::Split { ratio, .. }) = w.tabs.root.at(&path2) { *ratio = 0.5 } w.tabs_changed(cx); cx.notify(); return }
                            if let Some(b) = bounds.borrow().get(&path2).copied() { w.tabs.divider = Some(DividerDrag { path: path2.clone(), axis, bounds: b }); cx.notify(); }
                        }))
                };
                let line = div().flex_none().bg(Theme::line_border()).when(row, |d| d.w(px(1.)).h_full()).when(!row, |d| d.h(px(1.)).w_full());
                div().relative().size_full().min_w_0().min_h_0().flex().when(!row, |d| d.flex_col())
                    .child(measure)
                    .child(div().flex_none().overflow_hidden().flex().when(row, |d| d.w(relative(*ratio)).h_full()).when(!row, |d| d.h(relative(*ratio)).w_full()).child(ea))
                    .child(line)
                    .child(div().flex_1().min_w_0().min_h_0().overflow_hidden().flex().child(eb))
                    .child(grab)
                    .into_any_element()
            }
        }
    }

    /// Pane `p`: its strip, its page, and where a dragged tab would land on it.
    fn pane_shell(&self, p: u64, main: AnyElement, strip: bool, tl: u64, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let focused = p == self.tabs.focus;
        let drop = self.tabs.drop.filter(|(q, _)| *q == p).map(|(_, z)| z);
        // its corners from where it lands in the window (the body as last laid out)
        let body_b = self.tabs.places.borrow().bodies.get(&p).copied();
        let shade = drop.map(|z| {
            let half = |b: Bounds<Pixels>| match z {
                Zone::Left => Bounds::new(b.origin, size(b.size.width * 0.5, b.size.height)),
                Zone::Right => Bounds::new(point(b.left() + b.size.width * 0.5, b.top()), size(b.size.width * 0.5, b.size.height)),
                Zone::Top => Bounds::new(b.origin, size(b.size.width, b.size.height * 0.5)),
                Zone::Bottom => Bounds::new(point(b.left(), b.top() + b.size.height * 0.5), size(b.size.width, b.size.height * 0.5)),
                Zone::Center => b,
            };
            let corners = body_b.map_or(Corners::all(px(6.)), |b| crate::design::window_corners(half(b), 6., window));
            let d = drop_shade(div().absolute(), corners);
            match z {
                Zone::Left => d.top_0().bottom_0().left_0().w(relative(0.5)),
                Zone::Right => d.top_0().bottom_0().right_0().w(relative(0.5)),
                Zone::Top => d.left_0().right_0().top_0().h(relative(0.5)),
                Zone::Bottom => d.left_0().right_0().bottom_0().h(relative(0.5)),
                Zone::Center => d.inset_0(),
            }
        });
        let rec = self.tabs.places.clone();
        let body = div().id(("pane-body", p)).relative().flex_1().min_h_0().min_w_0().flex().child(main)
            .child(canvas(move |b, _, _| { rec.borrow_mut().bodies.insert(p, b); }, |_, _, _, _| {}).absolute().inset_0())
            .on_drag_move(cx.listener(move |w, ev: &DragMoveEvent<DraggedTab>, _, cx| {
                let here = ev.bounds.contains(&ev.event.position).then(|| (p, zone_at(ev.bounds, ev.event.position)));
                let next = here.or_else(|| w.tabs.drop.filter(|(q, _)| *q != p));
                if next != w.tabs.drop { w.tabs.drop = next; cx.notify(); }
            }))
            .on_drop(cx.listener(move |w, d: &DraggedTab, window, cx| {
                cx.stop_propagation();
                let z = w.tabs.drop.take().filter(|(q, _)| *q == p).map(|(_, z)| z).unwrap_or(Zone::Center);
                match z { Zone::Center => w.move_tab(d.tab, p, None, window, cx), z => w.split_pane(p, z, Some(d.tab), window, cx) }
            }))
            .children(shade);
        div().id(("pane", p)).relative().size_full().min_w_0().min_h_0().flex().flex_col().bg(self.page_color())
            // a press anywhere in a pane behind brings it forward first, so what it presses acts on its page
            .when(!focused, |d| d.capture_any_mouse_down(cx.listener(move |w, _, window, cx| {
                let Some(pi) = w.tabs.pane_ix(p) else { return };
                let t = w.tabs.panes[pi].clone_front();
                if !w.activate_tab(t, window, cx) { cx.stop_propagation(); window.prevent_default(); }
            })))
            .when(strip, |d| d.child(self.render_strip(p, !self.sidebar_open && tl == p, cx)))
            .child(body)
            .into_any_element()
    }

    /// A divider being dragged: a layer over the window with its cursor, following the pointer.
    pub(crate) fn render_divider_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.tabs.divider.clone()?;
        Some(div().id("divider-drag").absolute().inset_0()
            .when(d.axis == Axis::Row, |e| e.cursor_col_resize()).when(d.axis == Axis::Column, |e| e.cursor_row_resize())
            .on_mouse_move(cx.listener(move |w, ev: &MouseMoveEvent, _, cx| {
                let (pos, len, min) = match d.axis {
                    Axis::Row => (f32::from(ev.position.x - d.bounds.origin.x), f32::from(d.bounds.size.width), PANE_MIN_W),
                    Axis::Column => (f32::from(ev.position.y - d.bounds.origin.y), f32::from(d.bounds.size.height), PANE_MIN_H),
                };
                let lo = (min / len.max(1.)).max(0.15);
                let r = if lo >= 0.5 { 0.5 } else { (pos / len.max(1.)).clamp(lo, 1. - lo) };
                if let Some(Node::Split { ratio, .. }) = w.tabs.root.at(&d.path) { *ratio = r; }
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|w, _, _, cx| { w.tabs.divider = None; w.tabs_changed(cx); cx.notify(); }))
            .into_any_element())
    }
}
