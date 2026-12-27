//! The sidebar as the window draws it: its header, 置顶, the tree, the changelog card and the foot,
//! and each row's face (`doc_row`) built from the window's state: its name or the rename field, its
//! icon, the cloud's marks, its checkbox in 批量操作, its "…" and "+".
use crate::app::Workspace; use crate::shell::{RowMenu, View};
use crate::l10n::display_title;
use crate::store::Entry;
use crate::theme::{self, Theme};
use crate::design::{Button, ButtonSize, Pointer};
use crate::ui::{TipExt, icon, ui_text};
use crate::sidebar_tree::footer::{DayAct, Foot, FootAct, HeadAct, OnFoot, OnHead, days, foot, section};
use crate::sidebar_tree::row_menu::OnBatch;
use gpui::{prelude::FluentBuilder, *};
use std::rc::Rc;
use crate::sidebar::{Check, DOC_ROW_H, GROUP_GAP, INDENT, ROW_GAP, ROW_ICON, ROW_ITEMS, ROW_DIVIDERS, ROW_R, SB_X, SECTION_TOP, checkbox, row_menu_height};

/// The sidebar header's 排序 button's slot in `more_bounds`.
const SORT_SLOT: &str = "sidebar-sort";

impl Workspace {
    /// Estimate the open menu the same way for the pointer, the keyboard and both ⋯ buttons.
    pub(crate) fn row_menu_h(&self, id: &str) -> f32 {
        let in_folder = self.entries.iter().any(|e| e.id == id && e.meta.parent.is_some());
        let paths = if cfg!(any(target_family = "wasm", mobile)) { 0 } else { 2 };
        row_menu_height(ROW_ITEMS + paths + usize::from(self.takes_children(id)) + usize::from(in_folder), ROW_DIVIDERS)
    }

    pub(crate) fn row_menu_at(&self, id: String, at: Point<Pixels>, batch: bool, window: &Window) -> RowMenu {
        crate::design::menu::set_viewport(window);
        // A context menu hangs from a point, with the same gap on whichever side fits.
        let h = if batch { row_menu_height(6, 0) } else { self.row_menu_h(&id) };
        let (pos, corner) = crate::design::hang(Bounds::new(at, size(px(0.), px(0.))), crate::design::Align::Start, Some(h));
        RowMenu { id, pos, corner, sub: false, batch, from: None }
    }

    /// The sidebar header's 排序 button: opens the global order's menu (`sidebar_sort_menu`) under it.
    fn sidebar_sort_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.folder_page.read(cx).sort_menu.is_some();
        let (record, lookup) = (self.more_bounds.clone(), self.more_bounds.clone());
        crate::ui::header_icon("sidebar-sort", "sort-down").relative().selected(open)
            .tip(crate::l10n::tr("排序", "Sort by"), None)
            .children(crate::devtools::anchor_probe(SORT_SLOT))
            .child(canvas(move |b, _, _| { record.borrow_mut().insert(SORT_SLOT.into(), b); }, |_, _, _, _| {}).absolute().inset_0())
            .on_mouse_down(MouseButton::Left, cx.listener(move |w, _: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let b = if open { None } else { lookup.borrow().get(SORT_SLOT).copied() };
                w.folder_page.update(cx, |p, _| p.sort_menu = b);
                cx.notify();
            }))
    }

    pub(crate) fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let lit = self.tree_ring(window, cx);
        self.sidebar.update(cx, |s, _| s.lit = lit);
        self.more_bounds.borrow_mut().clear();
        self.settle_sidebar_drop(cx);
        crate::devtools::rows_begin(window);

        // Not in a phone's drawer: folders aren't added there.
        let add = (!self.drawer(window) && !crate::cloud::sync_first()).then(|| crate::ui::header_icon("section-add", "folder-plus").tip(if cfg!(target_family = "wasm") { crate::l10n::tr("新建文件夹", "New Folder") } else { crate::l10n::tr("添加文件夹", "Add Folder") }, Some(crate::shortcuts::hint("workspace::OpenFolder", "⌘ + ⇧ + O")))
            .on_click(cx.listener(|w, _: &ClickEvent, window, cx| w.open_folder_dialog(window, cx))));
        // 排序 beside it: the global order (显示 › 排序 on a top-level folder's page, one setting). Not in a phone's drawer.
        let sort = (!self.drawer(window)).then(|| self.sidebar_sort_button(cx));
        let header = self.sidebar_header(Some(div().flex().items_center().gap(px(crate::design::HEADER_ACTIONS_GAP)).children(sort).children(add)), cx);

        // An Obsidian vault with daily notes: today's a click away.
        self.note_day();
        let days = (self.has_daily() && !self.batch.read(cx).on()).then(|| {
            let ws = cx.entity().downgrade();
            let to: crate::sidebar_tree::footer::OnDay = Rc::new(move |a, window, cx| { let _ = ws.update(cx, |w, cx| match a {
                DayAct::Today => w.open_today(window, cx),
                DayAct::Prev => w.step_day(true, window, cx),
                DayAct::Next => w.step_day(false, window, cx),
            }); });
            div().px(px(SB_X)).pb(px(6.)).child(days(self.on_today(cx), &to))
        });
        let nav = div().flex_none().children(days);

        // 置顶 and 我的文档's heading stand still above the list, as 我的文档's own header (the
        // maintainer, 2026-11-25): the rows scroll under it, and so does the scrollbar's track.
        let mut fixed = div().flex_none().flex().flex_col().px(px(SB_X));
        let mut list = div().flex().flex_col().px(px(SB_X)).pb(px(8.));
        // Pinned docs are shortcuts: they stay in 我的文档 too.
        // 置顶 has an order of its own, dragged by hand (`fdl_core::pins`, `pin_drag`), whatever
        // the lists below are sorted by. Only the pinned are sorted: copying and sorting every
        // entry each frame cost 3 ms in a big library.
        let pinned: Vec<Entry> = fdl_core::pins::sorted(self.entries.iter()).into_iter().cloned().collect();
        if !pinned.is_empty() {
            fixed = fixed.child(self.sidebar_section(0, crate::l10n::text("置顶"), cx));
            if !self.sidebar.read(cx).folded[0] {
                let ids: Vec<String> = pinned.iter().map(|e| e.id.clone()).collect();
                let (offsets, moving) = self.sidebar.update(cx, |s, _| s.drag.pins.offsets(&ids));
                if moving { window.request_animation_frame(); }
                let mut rows = div().flex().flex_col()
                    .on_mouse_move(cx.listener(|w, ev: &MouseMoveEvent, window, cx| {
                        if w.sidebar.read(cx).drag.pins.active.as_ref().is_some() { w.move_pin_drag(ev.position, ev.pressed_button == Some(MouseButton::Left), window, cx); }
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(|w, _, window, cx| w.finish_pin_click(window, cx)));
                for (e, off) in pinned.iter().zip(offsets) {
                    let row = self.doc_row(e, "pinned", 0, false, cx).into_any_element();
                    rows = rows.child(self.sidebar.read(cx).drag.pins.row(&e.id, off, row));
                }
                // Keep the shortcuts above the main list, with room for the main rows
                // and the footer even when there are more pins than fit in the window.
                let scroll = window.use_keyed_state("sidebar-pinned-scroll", cx, |_, _| ScrollHandle::new()).read(cx).clone();
                fixed = fixed.child(div().id("sidebar-pinned").max_h(window.viewport_size().height / 3.)
                    .overflow_y_scroll().track_scroll(&scroll).child(rows)
                    .child(crate::design::scroll::bar("sidebar-pinned", &scroll, 0.)));
            }
            fixed = fixed.child(div().h(px(GROUP_GAP - SECTION_TOP)));
        }
        // Every top-level folder a group heading under 我的文档; none: a way to open one.
        // of the tree there; none, a way to open one.
        let tops = self.store.shown_tops();
        if tops.is_empty() {
            list = list.child(self.empty_sidebar(cx));
        } else {
            // No 我的文档 heading: the first folder's heading is the sidebar's first row, right under
            // the window's header where 我的文档's was. 批量操作's 已选 N 项 takes the top.
            let first = pinned.is_empty();
            let in_batch = self.batch.read(cx).on();
            if in_batch { fixed = fixed.child(div().when(first, |d| d.mt(px(-SECTION_TOP))).child(self.sidebar_section(1, crate::l10n::text("我的文档"), cx))); }
            list = list.child(self.render_folder_rows(window, cx));
        }
        // An embedding app's rows (`sidebar_tree::host_rows`, agent-im's 与我共享), after the folders under
        // a heading of their own, folded as 置顶's is (the third fold).
        if let Some(host) = crate::sidebar_tree::host_rows::get(cx) {
            list = list.child(div().h(px(GROUP_GAP - SECTION_TOP))).child(self.sidebar_section(2, &host.title, cx));
            if !self.sidebar.read(cx).folded[2] {
                let open = host.open.clone();
                let to: crate::sidebar_tree::host_rows::OnHost = Rc::new(move |a, window, cx| match a {
                    crate::sidebar_tree::host_rows::HostAct::Open(id) => open(&id, window, cx),
                });
                list = list.child(crate::sidebar_tree::host_rows::rows(&host, &to));
            }
        }
        // The first listing still running: grey rows in place of the tree, fading out over it once it is here.
        let load = if crate::loading::adding(cx) { crate::loading::Phase::Gone } else { crate::loading::phase(cx) };
        if load.loading() { list = div().flex().flex_col().px(px(SB_X)).pb(px(8.)).child(crate::loading::sidebar_rows(load, crate::loading::t(cx))); }
        // The sidebar sits on the window's glass: nothing can cover the rows, so they fade in as the grey ones fade out.
        else if load.moving() { list = div().relative().child(list.opacity(1. - load.cover())).child(crate::loading::sidebar_rows(load, crate::loading::t(cx)).absolute().top_0().left(px(SB_X)).right(px(SB_X))); }
        let foot = self.sidebar_foot(window, cx);

        div()
            .w(px(self.sidebar_w(window)))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .child(header)
            .children(self.sidebar_sort_menu(cx))
            .child(nav)
            .child(fixed)
            .child(self.sidebar_drop_zone(div().id("doc-list")
                .on_mouse_down(MouseButton::Left, cx.listener(|w, _, window, cx| {
                    if w.rename.is_none() && !window.default_prevented() && !w.drawer(window) {
                        w.batch.update(cx, |b, _| b.tree_focus = true);
                        window.focus(&w.focus, cx);
                    }
                })).flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.sidebar.read(cx).list_scroll).child(list).child(crate::design::scroll::bar("doc-list", &self.sidebar.read(cx).list_scroll, 0.)), cx))
            // A phone's drawer leaves the notes out: iOS tells what is new on the App Store.
            .when(!self.drawer(window), |d| d.children(crate::changelog::card(cx.listener(|_, _, _, cx| cx.notify()), cx.listener(|w, _, _, cx| w.open_settings(crate::settings::Page::Changelog, cx)))))
            .child(foot)
            .into_any_element()
    }

    /// The sidebar's foot (`sidebar_tree::footer::foot`), from the window's state.
    fn sidebar_foot(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        use fdl_core::remote::cloud::status::AccountState;
        let batch = self.batch.read(cx).ids.as_ref().map(|b| !b.is_empty());
        let nav_user = crate::platform::web_client() || crate::cloud::sync_first();
        let who = match &crate::cloud::Cloud::status(cx).account {
            AccountState::SignedIn { email, name, picture } => Some((name.clone(), email.clone(), picture.clone())),
            _ => None,
        };
        let f = Foot { batch, nav_user, inset: f32::from(window.insets().safe_area.bottom), who, menu: self.account_menu };
        let ws = cx.entity().downgrade();
        let to: OnFoot = Rc::new({ let ws = ws.clone(); move |a, _, cx| { let _ = ws.update(cx, |w, cx| w.foot_act(a, cx)); } });
        let batch: OnBatch = Rc::new(move |a, window, cx| { let _ = ws.update(cx, |w, cx| w.batch_act(a, window, cx)); });
        foot(f, &self.more_bounds, &to, &batch)
    }

    /// What the sidebar's foot asks.
    fn foot_act(&mut self, a: FootAct, cx: &mut Context<Self>) {
        match a {
            FootAct::Settings => self.show_view(View::Settings, cx),
            FootAct::Account(at) => { self.account_menu = at; cx.notify(); }
            // In a browser, the ways to sign in (设置 › 同步) rather than Google at once: where
            // accounts.google.com doesn't load (mainland China), 用邮箱登录 is right there.
            FootAct::SignIn => if crate::platform::web_client() { self.open_settings(crate::settings::Page::Sync, cx); cx.notify() } else { crate::cloud::Cloud::sign_in(cx) },
            FootAct::MenuSettings => { self.account_menu = None; self.show_view(View::Settings, cx); }
            FootAct::MenuAccount => { self.account_menu = None; self.open_settings(crate::settings::Page::Sync, cx); cx.notify(); }
            FootAct::SignOut => { self.account_menu = None; crate::cloud::Cloud::sign_out(cx); cx.notify(); }
        }
    }

    /// A section heading (`sidebar_tree::footer::section`): 置顶's, or in 批量操作 我的文档's.
    fn sidebar_section(&self, idx: usize, title: impl AsRef<str>, cx: &mut Context<Self>) -> Div {
        let folded = self.sidebar.read(cx).folded[idx];
        // the tree's rows, in its order: a folder's 正文 is its row, a 本机文件 is not in it
        let batch = idx == 1 && self.batch.read(cx).on();
        let all = batch && self.sidebar_all_checked(cx);
        let checked = batch.then(|| (self.batch.read(cx).len(), all));
        let ws = cx.entity().downgrade();
        let to: OnHead = Rc::new(move |a, window, cx| { let _ = ws.update(cx, |w, cx| match a {
            HeadAct::Fold => { w.sidebar.update(cx, |s, _| s.folded[idx] = !s.folded[idx]); cx.notify(); }
            HeadAct::All => { let ids = if all { vec![] } else { w.sidebar_scope(cx) }; window.focus(&w.focus, cx); w.batch.update(cx, |b, _| { b.tree_focus = true; b.select(ids); }); cx.notify(); }
            HeadAct::Exit => { w.batch.update(cx, |b, _| b.ids = None); w.row_menu = None; cx.notify(); }
        }); });
        section(idx, title, folded, checked, &to)
    }

    fn row_base(&self, e: &Entry, key: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = e.id.clone();
        let id2 = e.id.clone();
        let (in_lib, pinned) = (key == "doc", key == "pinned");
        div()
            .id(SharedString::from(format!("{key}-{}", e.id)))
            .group("doc-row")
            .mb(px(ROW_GAP))
            .rounded(px(ROW_R))
            .cursor_default()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |w, ev: &MouseDownEvent, window, cx| {
                    if w.rename.as_ref().is_some_and(|r| r.id == id) {
                        return;
                    }
                    w.row_menu = None;
                    if in_lib && w.in_batch_scope(&id, cx) { w.sidebar.update(cx, |s, _| s.cursor = Some(id.clone())); }
                    if in_lib && !w.drawer(window) {
                        w.batch.update(cx, |b, _| b.tree_focus = true);
                        window.focus(&w.focus, cx);
                    }
                    // In 批量操作 a click checks the row; Shift-click enters it.
                    // A checked row pressed in 批量操作 is dragged with the other checked ones (手动排序);
                    // let go where it was, it is unchecked (`sidebar_click`).
                    if in_lib && !ev.modifiers.shift && w.batch.read(cx).has(&id) {
                        w.sidebar.update(cx, |s, _| s.drag.batch_press = true);
                        w.arm_folder_drag(&id, ev.position, cx);
                        return;
                    }
                    if in_lib && (w.batch.read(cx).on() || ev.modifiers.shift) && w.in_batch_scope(&id, cx) {
                        w.toggle_check(&id, cx);
                        cx.notify();
                        return;
                    }
                    let tab = ev.modifiers.secondary(cx);
                    w.sidebar.update(cx, |s, _| s.drag.tab_press = tab);
                    if in_lib { w.arm_folder_drag(&id, ev.position, cx); }
                    // A 置顶 row opens when let go without moving, else it is dragged (`pin_drag`).
                    else if pinned { w.arm_pin_drag(&id, ev.position, cx); }
                }),
            )
            // a middle click: in a tab of its own, behind (tabs.rs)
            .on_mouse_up(MouseButton::Middle, cx.listener({ let id = id2.clone(); move |w, _, window, cx| { let to = w.note_or(&id); w.open_in(&to, crate::shell::OpenIn::Behind, window, cx); } }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |w, ev: &MouseDownEvent, window, cx| {
                    let batch = in_lib && w.batch.read(cx).on();
                    if batch && !w.in_batch_scope(&id2, cx) { return }
                    if in_lib { w.sidebar.update(cx, |s, _| s.cursor = Some(id2.clone())); }
                    if batch && !w.batch.read(cx).has(&id2) && !w.toggle_check(&id2, cx) {
                        return;
                    }
                    w.row_menu = Some(w.row_menu_at(id2.clone(), ev.position, batch, window));
                    // the keys go to the sidebar: ⌘Z after what the menu does undoes that, not the page's typing
                    window.focus(&w.focus, cx);
                    cx.notify();
                }),
            )
    }

    fn more_button(&self, e: &Entry, key: &str, cx: &mut Context<Self>) -> Button {
        let id = e.id.clone();
        let slot = format!("{key}-{}", e.id);
        let slot2 = slot.clone();
        let record = self.more_bounds.clone();
        let lookup = self.more_bounds.clone();
        let from = format!("sidebar:{slot}");
        let open = self.row_menu.as_ref().is_some_and(|m| m.id == e.id && m.from.as_ref() == Some(&from));
        let (kid, kslot, klookup, kfrom) = (id.clone(), slot.clone(), self.more_bounds.clone(), from.clone());
        // 我的文档 rows fade their buttons in with the hover wash.
        let reveal = (key == "doc").then(|| self.sidebar.read(cx).drag.reveal(&e.id));
        Button::ghost(SharedString::from(format!("more-{slot}")))
            .sized(ButtonSize::Xs)
            .on_wash()
            .relative()
            .mr(px(4.))
            .icon("ellipsis")
            .when(!open, |d| match reveal { Some(a) => d.opacity(a), None => d.opacity(0.).group_hover("doc-row", |s| s.opacity(1.)) })
            .has_popup().selected(open)
            .child(canvas(move |b, _, _| record.borrow_mut().insert(slot.clone(), b), |_, _, _, _| {}).absolute().inset_0())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |w, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    // The row menu's outside-click handler has already closed it on this press, so
                    // a press on its own button closes it rather than reopening it (see `open`).
                    if open { w.row_menu = None; cx.notify(); return; }
                    // Hung from the measured button, never the pointer; above it when there's no room below.
                    let Some(b) = lookup.borrow().get(&slot2).copied() else { return };
                    crate::design::menu::set_viewport(window);
                    let menu_h = w.row_menu_h(&id);
                    let (pos, corner) = crate::design::hang(b, crate::design::Align::Start, Some(menu_h));
                    w.row_menu = Some(RowMenu { id: id.clone(), pos, corner, sub: false, batch: false, from: Some(from.clone()) });
                    window.focus(&w.focus, cx);
                    cx.notify();
                }),
            )
            // ↩ or Space on the focused button: the same menu, the keys in it (`Popover::keyboard`)
            .on_click(crate::design::focus::keyboard_click(cx.listener(move |w, _, window, cx| {
                if open { w.row_menu = None; cx.notify(); return; }
                let Some(b) = klookup.borrow().get(&kslot).copied() else { return };
                crate::design::menu::set_viewport(window);
                let menu_h = w.row_menu_h(&kid);
                let (pos, corner) = crate::design::hang(b, crate::design::Align::Start, Some(menu_h));
                w.row_menu = Some(RowMenu { id: kid.clone(), pos, corner, sub: false, batch: false, from: Some(kfrom.clone()) });
                cx.notify();
            })))
    }

    /// Creation inside a folder: "+" opens the same 新建 menu as 我的文档's, hung
    /// from the button; 文件夹 is its last entry, so a folder needs no own button.
    fn add_button(&self, e: &Entry, key: &str, cx: &mut Context<Self>) -> Button {
        let id = e.id.clone();
        let slot = format!("add-{key}-{}", e.id);
        let (record, lookup) = (self.more_bounds.clone(), self.more_bounds.clone());
        let anchor = |b: Bounds<Pixels>| crate::design::hang(b, crate::design::Align::Start, None).0;
        let open = self.create.read(cx).open_from(&slot);
        Button::ghost(SharedString::from(format!("add-{key}-{}", e.id)))
            .sized(ButtonSize::Xs)
            .on_wash()
            .relative()
            .opacity(if open { 1. } else { self.sidebar.read(cx).drag.reveal(&e.id) })
            .has_popup().selected(open)
            .icon("plus")
            .child({ let slot = slot.clone(); canvas(move |b, _, _| { record.borrow_mut().insert(slot.clone(), b); }, |_, _, _, _| {}).absolute().inset_0() })
            .tip(crate::l10n::tr("新建", "New"), None)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |w, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                w.row_menu = None;
                let Some(pos) = lookup.borrow().get(&slot).copied().map(anchor) else { return };
                w.set_create_menu(if open { None } else { Some((Some(id.clone()), pos, slot.clone().into())) }, window, cx);
            }))
    }

    pub(crate) fn doc_row(&self, e: &Entry, key: &str, depth: usize, _kids: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let drop_target = self.folder_drop_target(&e.id, cx);
        // 我的文档 rows float their buttons over the row's right end instead of reserving
        // the room: at rest the name runs to the edge, and it gives way as they fade in.
        // A folder with a 正文 is that document with child pages (#357): a page's face and buttons.
        // A document row has no "+": 新建子文档 is only in its "…" menu, so child pages stay a
        // side feature rather than the habit for making pages.
        let note = e.note.as_deref();
        let folder = e.meta.folder.is_some() && note.is_none();
        // A top-level folder's row is a group heading (VS Code's roots of a multi-folder workspace):
        // no folder glyph, its chevron always shown, its name as the sidebar's headings are set.
        let heading = key == "doc" && crate::shared_store::top_of_row(&e.id).is_some();
        let lib_batch = self.batch.read(cx).on() && key == "doc";
        let float = key == "doc" && !lib_batch && self.rename.as_ref().is_none_or(|r| r.id != e.id);
        let menu_open = self.row_menu.as_ref().is_some_and(|m| m.id == e.id && !m.batch && m.from.as_deref().is_some_and(|f| f.starts_with("sidebar:"))) || (folder && self.create.read(cx).open.as_ref().is_some_and(|(p, _, _)| p.as_deref() == Some(e.id.as_str())));
        // Touch: a long press is the row's menu (`phone.rs`), so "…" goes; a folder keeps its "+".
        let touch = crate::design::touch();
        let pulled = if touch && key == "doc" { self.swiped(&e.id, true) } else { 0. };
        // a synced top-level folder that is up to date: hovered, a cloud beside its "…" (cloud/ui/sidebar.rs)
        let cloud = (float && heading && !touch).then(|| crate::shared_store::top_of_row(&e.id)).flatten()
            .and_then(|k| crate::cloud::ui::sidebar::hover_of(k, if menu_open { 1. } else { self.sidebar.read(cx).drag.reveal(&e.id) }, cx));
        let give = if float { (if folder && !touch { 52. } else if touch && !folder { 0. } else { 28. } + if cloud.is_some() { crate::cloud::ui::sidebar::CLOUD_W } else { 0. }) * if menu_open { 1. } else { self.sidebar.read(cx).drag.reveal(&e.id) } } else { 0. };
        let selected = (self.view == View::Doc && (self.current.as_deref() == Some(e.id.as_str()) || (note.is_some() && self.current.as_deref() == note))) || (self.view == View::Folder && self.folder_current.as_deref() == Some(e.id.as_str()))
            // the open page is inside this folded folder (`here_row`, #556)
            || (key == "doc" && self.sidebar.read(cx).here.as_deref() == Some(e.id.as_str()));
        let renaming = self.rename.as_ref().filter(|r| r.id == e.id).map(|r| r.field.clone());
        let title = match renaming {
            // The field opens with the text exactly where the name was (2 + 1 + 6 = the
            // label's 9): a white well with a thin edge, wrapped in a soft focus ring.
            // The ring is its own 3px band, not a box-shadow, so its corner is drawn at
            // the well's radius + 3 — inner 圆角 + padding = outer 圆角, corners parallel.
            // Both layers overflow without taking layout space, and fade in together.
            Some(field) => {
                let a = self.sidebar.read(cx).drag.rename_in(&e.id);
                let r = ROW_R - 2.;
                div()
                    // a heading's name starts 8 in, with no icon before it
                    .ml(px(if heading { -4. } else { 2. }))
                    .mr(px(4.))
                    .flex_1()
                    .min_w_0()
                    .h(px(26.))
                    .relative()
                    .child(div().absolute().inset(px(-3.)).rounded(px(r + 3.)).bg(Theme::sidebar_field_ring().opacity(a)))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .px(px(6.))
                            .flex()
                            .items_center()
                            .rounded(px(r))
                            .bg(crate::theme::raised(Theme::bg_body()).opacity(a))
                            .border_1()
                            .border_color(Theme::sidebar_field_edge().opacity(a))
                            .text_size(px(theme::ui_font()))
                            .child(field),
                    )
                    .into_any_element()
            }
            None => div()
                .pl(px(9.))
                .flex_1()
                .min_w_0()
                .text_size(px(theme::ui_font()))
                .line_height(px(DOC_ROW_H))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .mr(px(give))
                .text_color(if heading { Theme::sidebar_section() } else if drop_target || selected { Theme::sidebar_text_on() } else { Theme::sidebar_text() })
                .when(heading, |d| d.font_weight(FontWeight::SEMIBOLD))
                // 在文件夹内置顶 (#735): a small pin after the name, in the tree (置顶's own list has none)
                // On the name's own font's baseline (`strut`): GPUI's follows the tallest font in the part
                // shown, so a name cut just before or after a full-width bracket (PingFang) or a Latin
                // letter jumped half a point up or down as a hover moved the cut (the user, 2026-12-16).
                .when(key == "doc" && e.meta.folder_pinned, |d| d.flex().items_center().gap(px(4.))
                    .child(div().min_w_0().overflow_hidden().text_ellipsis().child(ui_text(display_title(&e.title)).strut()))
                    .child(icon("pin", 12., Theme::icon_muted()).flex_none()))
                .when(!(key == "doc" && e.meta.folder_pinned), |d| d.child(ui_text(display_title(&e.title)).strut()))
                .into_any_element(),
        };
        // A group heading stands out to the left of its rows (Codex's Projects): its name starts
        // where 我的文档's does, left of every row's icon, with a small chevron right after it
        // that only folds (the name opens the folder's page).
        if heading && crate::cloud::Cloud::is_fake(cx) { crate::cloud::Cloud::lend_fake(&self.store.top_folders(), cx) }
        let title = if heading && self.rename.as_ref().is_none_or(|r| r.id != e.id) {
            let open = self.sidebar.read(cx).expanded.contains(&e.id);
            // cloud sync: the name says where the folder's sync stands; a mark after the chevron only when it wants a look
            let top = crate::shared_store::top_of_row(&e.id).map(str::to_string);
            let sync_tip = top.as_deref().and_then(|k| crate::cloud::Cloud::folder(k, cx)).and_then(crate::cloud::ui::sidebar::tip);
            let mark = top.as_deref().and_then(|k| crate::cloud::ui::sidebar::mark_of(k, self.window, cx));
            // on its first download: the name shimmers as the page's skeleton cards do, until it is here
            let coming = top.as_deref().and_then(|k| crate::cloud::Cloud::folder(k, cx))
                .is_some_and(|f| matches!(f.state, fdl_core::remote::cloud::status::SyncState::Syncing { phase: fdl_core::remote::cloud::status::Phase::FirstDownload, .. }));
            let name = div().pl(px(2.)).min_w_0().flex_shrink(1.).text_size(px(theme::ui_font())).line_height(px(DOC_ROW_H))
                .overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(Theme::sidebar_section()).font_weight(FontWeight::SEMIBOLD)
                .when(coming, |d| d.opacity(0.35 + 0.5 * crate::cloud::ui::mobile::shimmer(0.))
                    .child(canvas(|_, _, _| {}, |_, _, window, _| window.request_animation_frame()).absolute().size_0()))
                .child(ui_text(display_title(&e.title)).strut());
            div().flex_1().min_w_0().mr(px(give)).flex().items_center()
                .child(match sync_tip { Some(t) => name.id(SharedString::from(format!("sync-name-{}", e.id))).tip(&t, None).into_any_element(), None => name.into_any_element() })
                // Others of the same name (several `Notes`): where each is, faint, after the name (#561).
                .children(crate::shared_store::top_of_row(&e.id).and_then(|k| self.store.top_hint(k)).map(|hint| div().pl(px(6.)).min_w_0().flex_shrink(2.).text_size(px(theme::ui_font() - 1.)).line_height(px(DOC_ROW_H))
                    .overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(Theme::text_placeholder()).child(ui_text(hint))))
                .child(div().id(SharedString::from(format!("fold-{}", e.id))).ml(px(2.)).size(px(18.)).flex_none().flex().items_center().justify_center()
                    .rounded(px(5.)).cursor_control().hover(|s| s.bg(Theme::sidebar_hover()))
                    .on_mouse_down(MouseButton::Left, cx.listener(|w, ev: &MouseDownEvent, _, cx| {
                        let alt = ev.modifiers.alt;
                        w.sidebar.update(cx, |s, _| (s.drag.icon_press, s.drag.icon_alt) = (true, alt));
                    }))
                    .child(icon(if open { "chevron-down" } else { "chevron-right" }, 12., Theme::sidebar_chevron())))
                .children(mark)
                .into_any_element()
        } else { title };
        let renaming = self.rename.as_ref().is_some_and(|r| r.id == e.id);
        // 批量操作: 我的文档 rows get a checkbox and lose "…"; checked rows are tinted.
        let batch = self.batch.read(cx).ids.as_ref().filter(|_| key == "doc" && self.batch.read(cx).accepts(e)).map(|b| b.contains(&e.id));
        let checked = batch.unwrap_or(false);
        // Touch: a long press lifts a 我的文档 row, as a press and a move does with the mouse.
        let hold = (key == "doc" && batch.is_none() && !renaming).then(|| self.sidebar_row_hold(&e.id, cx));
        // Touch: pulled left, the row gives up its right end to 置顶 / 删除 (glyphs alone), its icon
        // and name staying where they are, as a list's row does (`phone.rs`).
        let swipe = (touch && hold.is_some()).then(|| self.drawer_row_swipe(&e.id, cx));
        let strip = (pulled > 0.).then(|| self.swipe_strip(e, pulled, cx));
        self.row_base(e, key, cx)
            .h(px(DOC_ROW_H))
            .w_full()
            .relative()
            // the keyboard's cursor row (`tree_keys`)
            .when(key == "doc" && self.sidebar.read(cx).lit.as_deref() == Some(e.id.as_str()), |d| d.child(crate::design::focus::ring(ROW_R)))
            .children(hold)
            .children(swipe)
            .when(pulled > 0., |d| d.pr(px(pulled)))

            .children(crate::devtools::row_probe(display_title(&e.title)))
            .flex()
            .items_center()
            // In 我的文档 the selection pill and the hover wash are drawn under the row (`sidebar_tree/rows.rs`).
            .when(checked || (selected && key != "doc"), |d| d.bg(Theme::sidebar_selected()))
            .when(!selected && !checked && !drop_target && key != "doc", |d| d.hover(|s| s.bg(Theme::sidebar_hover())))
            .pl(px(6. + INDENT * depth as f32))
            .when(batch.is_some(), |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("check-{}", e.id)))
                        .size(px(20.))
                        .mr(px(4.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(checkbox(if checked { Check::On } else { Check::Off }, false)),
                )
            })
            .when(!heading, |d| d.child({
                // A folder with something in it folds from its icon, the way Notion's
                // pages do: hovering the row turns the icon into a chevron (pointing
                // down when open), and a press on it folds instead of opening the page.
                let toggle = e.meta.folder.is_some() && key == "doc" && !drop_target && (heading || self.sidebar.read(cx).drag.has_children(&e.id));
                let chevron = if heading { 1. } else if toggle { self.sidebar.read(cx).drag.reveal(&e.id) } else { 0. };
                let open = self.sidebar.read(cx).expanded.contains(&e.id);
                div().size(px(20.)).flex_none().flex().items_center().justify_center().relative()
                    .when(toggle, |d| d.rounded(px(5.)).hover(|s| s.bg(Theme::sidebar_hover()))
                        .on_mouse_down(MouseButton::Left, cx.listener(|w, ev: &MouseDownEvent, _, cx| {
                            let alt = ev.modifiers.alt;
                            w.sidebar.update(cx, |s, _| (s.drag.icon_press, s.drag.icon_alt) = (true, alt));
                        })))
                    .map(|d| match &e.icon {
                    _ if folder => {
                        let s = if key == "doc" { self.sidebar.read(cx).drag.pop(&e.id) } else { 1. };
                        // Open, the open folder's icon, crossfading with the closed one as it opens and closes (#750).
                        let o = if drop_target || !toggle { 0. } else if key == "doc" { self.sidebar.read(cx).drag.open_icon(&e.id, open) } else if open { 1. } else { 0. };
                        let face = |name: &'static str, a: f32| div().absolute().inset_0().flex().items_center().justify_center().opacity((1. - chevron) * a)
                            .child(icon(name, ROW_ICON, Theme::icon()).with_transformation(Transformation::scale(size(s, s))));
                        d.when(o < 0.995, |d| d.child(face(if drop_target { "folder-input" } else { "folder" }, 1. - o)))
                            .when(o > 0.005, |d| d.child(face("folder-open", o)))
                        .when(chevron > 0.005, |d| d.child(div().absolute().inset_0().flex().items_center().justify_center().opacity(chevron)
                            .child(icon("disclosure", ROW_ICON, Theme::icon())
                                .with_transformation(Transformation::rotate(radians(if open { std::f32::consts::FRAC_PI_2 } else { 0. }))))))
                    }
                    // A document with children: its own icon, turning into the chevron on hover like a folder's.
                    _ if note.is_some() => {
                        let face = div().absolute().inset_0().flex().items_center().justify_center().opacity(1. - chevron);
                        d.child(match &e.icon {
                            Some(em) if !e.meta.markdown => face.text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).child(em.clone()),
                            _ => face.child(icon(crate::search::file_glyph(&e.meta), ROW_ICON, Theme::icon())),
                        })
                        .when(chevron > 0.005, |d| d.child(div().absolute().inset_0().flex().items_center().justify_center().opacity(chevron)
                            .child(icon("disclosure", ROW_ICON, Theme::icon())
                                .with_transformation(Transformation::rotate(radians(if open { std::f32::consts::FRAC_PI_2 } else { 0. }))))))
                    }
                    _ if e.meta.named_by_file() => d.child(icon(crate::search::file_glyph(&e.meta), ROW_ICON, Theme::icon())),
                    Some(em) => d.text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).child(em.clone()),
                    None => d.child(icon("doc", ROW_ICON, Theme::icon())),
                })
            }))
            .child(title)
            // edits from another device wait for a pick here (设置 › 同步 › 待确认的改动): the sync status's warning dot
            // on the folders on the way too, and the top-level folder's heading, so one deep in a folded folder shows
            .children((crate::cloud::Cloud::any_conflict(cx) && if heading { crate::shared_store::top_of_row(&e.id).and_then(|k| self.store.top_path(k)).is_some_and(|d| crate::cloud::Cloud::conflict_under(&d, cx)) }
                    else if folder { self.store.folder_dir(Some(&e.id)).is_some_and(|d| crate::cloud::Cloud::conflict_under(&d, cx)) }
                    else { self.store.file_path(note.unwrap_or(&e.id)).is_some_and(|p| crate::cloud::Cloud::has_conflict(&p, cx)) })
                .then(|| div().id(SharedString::from(format!("conflict-dot-{}", e.id))).flex_none().mr(px(10. + give)).flex().items_center()
                    .tip(crate::l10n::tr("有改动待确认", "Edits to review"), None)
                    .child(crate::design::StatusDot::new().color(crate::design::color::warning()))))
            // A folder's "…" and "+" sit in the same columns as the header's 批量操作
            // and 新建: "…" manages the folder, "+" makes things in it (文件夹 is the
            // menu's last entry, so a separate new-folder button would be a third entry).
            .when(float, |d| {
                let end = div().absolute().top_0().bottom_0().right_0().flex().items_center().children(cloud);
                d.child(if folder && touch { end.child(self.add_button(e, key, cx).mr(px(4.))) }
                    else if folder { end.child(self.more_button(e, key, cx).mr(px(0.))).child(self.add_button(e, key, cx).ml(px(2.)).mr(px(4.))) }
                    else if touch { end }
                    else { end.child(self.more_button(e, key, cx)) })
            })
            .children(strip)
            .when(!renaming && key != "doc" && batch.is_none(), |d| d.child(self.more_button(e, key, cx)))
    }
}
