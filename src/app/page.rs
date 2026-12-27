//! The open page as the window holds it: its mode (编辑 / 阅读), its 锁定 and the meta shown
//! with it. The features that change them (`modes`, `lock_ui`, the info row) ask the window here.
use crate::editor::view::Editor;
use crate::app::Workspace;
use crate::docmenu::{Act, Page, Shown};
use crate::store::PageWidth;
use crate::ui::ToastKind;
use gpui::*;

impl Workspace {
    /// The open document is in 阅读模式.
    pub fn reading(&self) -> bool {
        self.current.as_ref().and_then(|id| self.entries.iter().find(|e| &e.id == id)).is_some_and(|e| e.meta.reading || e.meta.html())
    }

    pub fn set_mode(&mut self, reading: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.mode_menu = false;
        cx.notify();
        let Some(id) = self.current.clone() else { return };
        // An HTML page is only read (#438).
        if !reading && self.entries.iter().any(|e| e.id == id && e.meta.html()) { self.show_toast_kind(ToastKind::Info, crate::l10n::tr("HTML 文件只能阅读", "HTML files are read-only"), cx); return }
        // 锁定: read-only until unlocked (lock_ui.rs)
        if !reading && crate::lock_ui::refuse(&self.store, &id, self.window, cx) { return }
        if self.reading() == reading {
            return;
        }
        // The snapshot reading mode keeps must be what is on disk.
        if !self.save_before(cx, move |w, window, cx| w.set_mode(reading, window, cx)) {
            return;
        }
        if let Some(e) = self.entries.edit().iter_mut().find(|e| e.id == id) {
            e.meta.reading = reading;
        }
        let _ = self.store.update_meta(&id, |m| m.reading = reading);
        if let Some(ed) = &self.editor {
            ed.update(cx, |e, cx| { let locked = e.locked; e.set_read_only(reading || locked, cx) });
            { let f = ed.read(cx).focus.clone(); window.focus(&f, cx); }
        }
        self.show_toast_kind(ToastKind::Info, if reading { crate::l10n::text("已切换为阅读模式") } else { crate::l10n::text("已切换为编辑模式") }, cx);
    }

    pub fn set_info_row(&mut self, info: crate::store::InfoRow) {
        let Some(id) = self.current.clone() else { return };
        if let Some(e) = self.entries.edit().iter_mut().find(|e| e.id == id) {
            e.meta.info = info;
        }
        let _ = self.store.update_meta(&id, |m| m.info = info);
    }

    /// The open page is locked, itself or by a folder it is in.
    pub(crate) fn current_locked(&self) -> bool { self.current.as_deref().is_some_and(|id| self.store.lock_of(id).is_some()) }

    /// 锁定 / 解锁 `id`. The open page's edits are written first: what is locked is what is on disk.
    pub(crate) fn set_locked(&mut self, id: &str, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.row_menu = None;
        self.doc_menu = false;
        self.doc_sub = None;
        self.phone.drop_held();
        let later = id.to_string();
        if on && self.current.is_some() && !self.save_before(cx, move |w, window, cx| w.set_locked(&later, on, window, cx)) { return }
        match self.store.set_locked(id, on) {
            Ok(()) => {
                if let Some(e) = self.entries.edit().iter_mut().find(|e| e.id == id) { e.meta.locked = on; }
                self.follow_lock(cx);
                crate::platform::haptic(crate::platform::Haptic::Selection);
                self.show_toast(if on { crate::l10n::tr("已锁定", "Locked") } else { crate::l10n::tr("已解锁", "Unlocked") }, cx);
            }
            Err(e) => self.show_toast_kind(ToastKind::Error, &crate::lock_ui::message(&e).unwrap_or_else(|| crate::l10n::diagnostic(&e.to_string())), cx),
        }
        let _ = window;
        cx.notify();
    }

    /// The open page as its lock says: read-only while locked (its board in view mode, its table
    /// taking no edits), as its mode says once unlocked.
    pub(crate) fn follow_lock(&mut self, cx: &mut Context<Self>) {
        let locked = self.current_locked();
        let reading = self.current.as_deref().and_then(|id| self.entries.iter().find(|e| e.id == id)).is_some_and(|e| e.meta.reading || e.meta.html());
        if let Some(ed) = &self.editor && ed.read(cx).locked != locked { ed.update(cx, |e, cx| e.set_locked(locked, reading, cx)); }
    }
}

/// The open page's conflict bars (`editor::conflict_bar`, records from `cloud::ui::conflicts`), kept up to
/// date in every view of it: this tab, the tabs and panes behind, the other windows.
impl Workspace {
    /// Bring the open document's conflict bars up to date: when another document opens, or the
    /// folder's count of records changes.
    pub(crate) fn sync_conflicts(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = self.editor.clone() else { self.conflicts_for = None; return };
        let Some(id) = self.current.clone() else { return };
        let count = crate::cloud::ui::conflicts::count(&self.store, &id, cx);
        let now = Some((id.clone(), count));
        if self.conflicts_for == now { return }
        self.conflicts_for = now;
        let bars = self.bars_of(&id, count);
        ed.update(cx, |e, cx| e.set_cloud_bars(bars, cx));
    }

    /// Page `id`'s bars: its conflict records', and first the one over a file held back
    /// (`Store::shrunk`) once it has stayed that way.
    fn bars_of(&self, id: &str, count: usize) -> Vec<crate::editor::conflict_bar::Bar> {
        let held = self.store.shrunk(id).filter(|h| h.stays()).map(|h| crate::editor::conflict_bar::shrunk_bar(&h, &self.store.file_path(id).unwrap_or_default().to_string_lossy()));
        held.into_iter().chain(crate::editor::conflict_bar::bars(&crate::cloud::ui::conflicts::records(&self.store, id, count))).collect()
    }

    /// The bar over a file held back follows it: up once it has stayed cut down, gone once it is whole again.
    pub(crate) fn follow_shrunk(&mut self, id: &str, cx: &mut Context<Self>) {
        let up = self.editor.as_ref().is_some_and(|e| e.read(cx).cloud_bars.iter().any(|b| b.shrunk));
        if up != self.store.shrunk(id).is_some_and(|h| h.stays()) { self.refresh_conflict_bars(id, cx) }
    }

    /// The answer on that bar, given in `ed`: the file's text for the editors, or theirs for the file. The
    /// other is in a recovery copy, which the toast names.
    fn settle_shrunk(&mut self, id: &str, ed: &Entity<Editor>, use_file: bool, cx: &mut Context<Self>) {
        let here = self.current.as_deref() == Some(id);
        if here { self.finish_save_job(cx); self.take_rest(id, ed, true, cx); }
        let doc = ed.read(cx).core.whole().into_owned();
        let copy = self.store.shrunk(id).map(|h| h.copy);
        match self.store.with(Some(id), |s| s.settle_shrink(id, &doc, use_file)) {
            Ok(taken) => {
                match taken {
                    Some(doc) => self.take_in(id, doc, cx),
                    // written: nothing is left to save, in any view of it
                    None => for ws in std::iter::once(cx.entity()).chain(Self::other_workspaces(cx)) {
                        let settle = |w: &mut Self, cx: &mut Context<Self>| {
                            if w.current.as_deref().is_some_and(|c| w.store.same_file(c, id)) { (w.unsaved, w.dirty_since, w.save_task, w.status) = (false, None, None, crate::app::SaveStatus::Saved); }
                            w.parked_unsaved(id, &[], false);
                            cx.notify();
                        };
                        if ws == cx.entity() { settle(self, cx) } else { ws.update(cx, settle) }
                    },
                }
                if let Some(c) = copy.filter(|c| c.exists()) { self.show_copy(&c, cx); }
            }
            Err(e) => self.show_toast_kind(ToastKind::Error, &crate::l10n::diagnostic(&e.to_string()), cx),
        }
        self.refresh_conflict_bars(id, cx);
    }

    /// A recovery copy just made: where it is, and the way there.
    pub(crate) fn show_copy(&mut self, copy: &std::path::Path, cx: &mut Context<Self>) {
        let mut t = crate::design::Toast::new(ToastKind::Info, crate::localized_format!("之前的内容有一份副本在 {}", "A copy of the earlier text is kept at {}", copy.display()));
        if crate::local_files::can_reveal() {
            let copy = copy.to_path_buf();
            t = t.action(crate::local_files::show_in_files(), move |_, cx| if crate::devtools::scripted() { eprintln!("devtools: reveal {}", copy.display()) } else { cx.reveal_path(&copy) });
        }
        self.show_toast_with(t, cx);
    }

    /// `show_copy` of each made of page `id`'s text that nothing told of yet (`Store::take_copies`): asked after every
    /// opening, save and change made outside.
    pub(crate) fn show_copy_of(&mut self, id: &str, cx: &mut Context<Self>) {
        for c in self.store.with(Some(id), |s| Ok(s.take_copies(id))).unwrap_or_default() { self.show_copy(&c, cx); }
    }

    /// A pick on a conflict that couldn't be written: the bar stays, and why.
    fn not_settled(&mut self, e: &anyhow::Error, cx: &mut Context<Self>) { self.show_toast_with(crate::cloud::ui::not_settled(e), cx); }

    /// Page `id` as its file is now, `doc`, in every view of it: the windows' pages, or only the
    /// views inside other pages.
    fn take_in(&mut self, id: &str, doc: crate::model::Document, cx: &mut Context<Self>) {
        let shows = |w: &Self| w.current.as_deref().is_some_and(|c| w.store.same_file(c, id));
        if shows(self) { return self.adopt_external(id, doc, cx) }
        if let Some(w) = Self::other_workspaces(cx).into_iter().find(|w| shows(w.read(cx))) { return w.update(cx, |w, cx| w.adopt_external(id, doc, cx)) }
        let core = fdl_core::editor::core::Core::new(doc);
        for ed in self.parked_editors(id).into_iter().chain(crate::editor::linked::editors(id, None)) { ed.update(cx, |e, cx| e.receive_markdown(&core, cx)); }
        self.parked_unsaved(id, &[], false);
    }

    /// What the views inside other pages ask of the windows about page `id`'s bars (`editor::linked::Host`):
    /// answered by the first window, for all of them.
    pub(crate) fn for_linked(cx: &mut App, f: impl FnOnce(&mut Self, &mut Context<Self>)) {
        let Some(h) = crate::app::workspaces(cx).into_iter().next() else { return };
        let _ = h.update(cx, |w, _, cx| f(w, cx));
    }

    /// A save merged the editor's text with a change made outside (`Store::save_editor_since`):
    /// every view of the page takes the merge as one undo step, the bars come up for the places
    /// both changed, and a toast says whose change came in.
    pub(crate) fn take_outside_merge(&mut self, id: &str, cx: &mut Context<Self>) {
        let Ok(Some(m)) = self.store.with(Some(id), |s| Ok(s.take_outside_merge(id))) else { return };
        self.show_outside_merge(id, m, cx);
    }

    /// `take_outside_merge` of `m`, from whichever view of page `id` saved it.
    pub(crate) fn show_outside_merge(&mut self, id: &str, m: crate::store::OutsideMerge, cx: &mut Context<Self>) {
        // (None: the file is as the editors have it, the other side only in the record)
        let take = |ed: &Entity<Editor>, cx: &mut App| if let Some(d) = &m.doc { ed.update(cx, |e, cx| e.receive_external(d, cx)); };
        let install = |w: &mut Self, cx: &mut Context<Self>| if let Some(ed) = &w.editor { take(ed, cx) };
        if self.current.as_deref().is_some_and(|c| self.store.same_file(c, id)) { install(self, cx); }
        // the same page in another pane or tab, here or in another window (tabs.rs), takes it too
        let mut parked = self.parked_editors(id);
        for peer in Self::other_workspaces(cx) {
            parked.extend(peer.read(cx).parked_editors(id));
            if peer.read(cx).current.as_deref().is_some_and(|c| self.store.same_file(c, id)) { peer.update(cx, install); }
        }
        for ed in parked.into_iter().chain(crate::editor::linked::editors(id, None)) { take(&ed, cx); }
        self.refresh_conflict_bars(id, cx);
        let by = crate::editor::conflict_bar::outside_name(&m.by);
        let t = if m.conflicts == 0 { crate::localized_format!("已合并{}的改动", "Merged the change from {}", by) }
            else { crate::localized_format!("已合并{}的改动，有 {} 处两边都改了", "Merged the change from {}; {} places changed on both sides", by, m.conflicts) };
        self.show_toast_kind(ToastKind::Info, &t, cx);
        self.show_copy_of(id, cx);
    }

    /// Every page showing `id` takes its bars afresh: this tab, the tabs and panes behind (a
    /// document open in two panes has the bars in both) and the other windows.
    pub(crate) fn refresh_conflict_bars(&mut self, id: &str, cx: &mut Context<Self>) {
        self.conflicts_for = None;
        self.sync_conflicts(cx);
        let count = crate::cloud::ui::conflicts::count(&self.store, id, cx);
        let bars = self.bars_of(id, count);
        let mut parked = self.parked_editors(id);
        for peer in Self::other_workspaces(cx) {
            parked.extend(peer.read(cx).parked_editors(id));
            if peer.read(cx).current.as_deref().is_some_and(|c| self.store.same_file(c, id)) { peer.update(cx, |w, cx| { w.conflicts_for = None; w.sync_conflicts(cx) }) }
        }
        for ed in parked.into_iter().chain(crate::editor::linked::editors(id, None)) { ed.update(cx, |e, cx| e.set_cloud_bars(bars.clone(), cx)) }
    }

    /// A pick on a bar: what is typed is written first, then the pick goes to the file (a save's merge
    /// with a change made outside, settled here) or to the sync's runtime.
    pub(crate) fn resolve_conflict(&mut self, record: std::path::PathBuf, keep: crate::cloud::Keep, cx: &mut Context<Self>) {
        // a file held back: answered as it is, a save would only be refused again
        if let (Some(id), Some(ed)) = (self.current.clone(), self.editor.clone()) && self.store.shrunk(&id).is_some_and(|h| h.copy == record) { return self.settle_shrunk(&id, &ed, keep == crate::cloud::Keep::Theirs, cx) }
        if !self.flush(cx) { self.confirm = Some(crate::app::Confirm::SaveFailed); cx.notify(); return }
        if let Some(done) = crate::cloud::ui::conflicts::resolve_local(&self.store, &record, keep) {
            if let Some(id) = self.current.clone() { self.picked(&id, done, cx); self.refresh_conflict_bars(&id, cx) }
            cx.notify();
            return
        }
        match crate::cloud::Cloud::resolve(&record, keep, cx) {
            Ok(copy) => if let Some(c) = copy { self.show_copy(&c, cx) },
            Err(e) => self.not_settled(&e, cx),
        }
        self.conflicts_for = None;
        cx.notify();
    }

    /// What a pick on page `id`'s conflict did: however little of the page it leaves, it was asked for; what
    /// it replaced is told of.
    fn picked(&mut self, id: &str, done: anyhow::Result<fdl_core::remote::cloud::conflict::Settled>, cx: &mut Context<Self>) {
        match done {
            Ok(s) => {
                if let Some(t) = s.written.and_then(|b| String::from_utf8(b).ok()) { let _ = self.store.with(Some(id), |s| { s.accept_text(id, &t); Ok(()) }); }
                if let Some(c) = s.copy { self.show_copy(&c, cx) }
            }
            Err(e) => self.not_settled(&e, cx),
        }
    }

    /// `resolve_conflict` from `ed`, a view of page `id` inside another page: what is typed there is written
    /// first, and every view takes the file in at once (no window may be looking at it).
    pub(crate) fn resolve_linked(&mut self, id: &str, ed: &Entity<Editor>, record: std::path::PathBuf, keep: crate::cloud::Keep, cx: &mut Context<Self>) {
        if self.store.shrunk(id).is_some_and(|h| h.copy == record) { return self.settle_shrunk(id, ed, keep == crate::cloud::Keep::Theirs, cx) }
        if crate::editor::linked::save(id, ed, cx).is_none() { return self.show_toast_kind(ToastKind::Error, crate::l10n::text("文档保存失败"), cx) }
        let Some(done) = crate::cloud::ui::conflicts::resolve_local(&self.store, &record, keep) else {
            match crate::cloud::Cloud::resolve(&record, keep, cx) { Ok(copy) => if let Some(c) = copy { self.show_copy(&c, cx) }, Err(e) => self.not_settled(&e, cx) }
            return
        };
        self.picked(id, done, cx);
        let fresh = self.store.with(Some(id), |s| s.refresh_external(id));
        if let Ok(Some(doc)) = fresh { self.take_in(id, doc, cx) }
        self.refresh_conflict_bars(id, cx);
    }

    // The header's 「…」 (`docmenu`): drawn by the feature from what the window holds, its rows asking here.
    pub(crate) fn close_doc_menu(&mut self, cx: &mut Context<Self>) {
        self.doc_menu = false;
        self.doc_sub = None;
        cx.notify();
    }

    /// 下载为 › PNG / SVG… (the board's image export dialog) or Excalidraw (its 另存为…), for the open board.
    fn board_files(&mut self, scene: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.close_doc_menu(cx);
        let Some(view) = self.editor.as_ref().and_then(|e| e.read(cx).board_view()) else { return };
        view.update(cx, |v, cx| if scene { crate::board::chrome::export::save_scene(v, window, cx) } else { crate::board::chrome::export::open(v, window, cx) });
        cx.notify();
    }

    pub fn set_page_width(&mut self, width: PageWidth, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else { return };
        if let Some(e) = self.entries.edit().iter_mut().find(|e| e.id == id) {
            e.meta.width = Some(width);
        }
        let _ = self.store.set_width(&id, width);
        if let Some(ed) = &self.editor {
            ed.update(cx, |e, cx| {
                e.page_width = Some(width);
                cx.notify();
            });
        }
        cx.notify();
    }

    /// 查找和替换 (also ⌘F / ⌘⇧H).
    pub fn find_in_doc(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.close_doc_menu(cx);
        // the document's text is hidden under an open board
        if self.editor.as_ref().is_some_and(|e| e.read(cx).board_open()) { return; }
        if let Some(ed) = &self.editor {
            ed.update(cx, |e, cx| e.open_find(replace, window, cx));
        }
    }

    /// The page in front as its 「…」 describes it; none without one.
    pub(crate) fn doc_shown(&self, cx: &App) -> Option<Shown> {
        if self.view != crate::shell::View::Doc { return None }
        let id = self.current.clone()?;
        let entry = self.entries.iter().find(|e| e.id == id);
        let page = self.editor.as_ref().map_or(Page::Doc, |e| { let e = e.read(cx); if e.table_file { Page::Table } else if e.board_file { Page::BoardFile } else if e.board_open() { Page::Board } else { Page::Doc } });
        Some(Shown {
            title: entry.map(|e| crate::l10n::display_title(&e.title).to_string()).unwrap_or_default().into(),
            pinned: entry.is_some_and(|e| e.meta.pinned),
            width: entry.and_then(|e| e.meta.width).unwrap_or_else(crate::prefs::page_width),
            refs_shown: !entry.is_some_and(|e| e.meta.refs_hidden),
            read_only_file: entry.is_some_and(|e| e.meta.read_only_file()),
            takes_children: self.takes_children(&id),
            vaulted: page == Page::Doc && self.store.with(Some(&id), |s| Ok(s.in_vault(&id))).unwrap_or(false),
            reading: self.reading(),
            on_top: self.on_top,
            focus: self.focus_mode.switch(),
            sub: self.doc_sub,
            sub_bounds: self.doc_sub_bounds.clone(),
            more: self.more_btn_bounds.get(),
            store: self.store.clone(),
            window: self.window,
            page,
            id,
        })
    }

    pub(crate) fn render_doc_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.doc_menu { return vec![]; }
        let Some(shown) = self.doc_shown(cx) else { return vec![] };
        let ws = cx.entity().downgrade();
        let to: crate::docmenu::OnAct = std::rc::Rc::new(move |a, window, cx| { let _ = ws.update(cx, |w, cx| w.doc_act(a, window, cx)); });
        if crate::theme::compact(f32::from(window.viewport_size().width)) {
            let title = shown.title.clone();
            return vec![crate::settings::phone_sheet("doc-sheet", title, false, crate::docmenu::sheet(&shown, &to), |w, _, cx| w.close_doc_menu(cx), window, cx)];
        }
        crate::docmenu::menu(&shown, &to)
    }

    /// What a row of the 「…」 asks.
    pub(crate) fn doc_act(&mut self, a: Act, window: &mut Window, cx: &mut Context<Self>) {
        match a {
            Act::Close => self.close_doc_menu(cx),
            Act::Sub(s) => if self.doc_sub != s { self.doc_sub = s; cx.notify(); },
            Act::Read(on) => self.set_mode(on, window, cx),
            Act::FocusSwitch => { self.close_doc_menu(cx); self.focus_switch(cx) }
            Act::Refs(on) => self.ask_refs(on, cx),
            Act::Mark => { self.close_doc_menu(cx); if let Some(e) = self.editor.clone() { e.update(cx, |e, cx| e.mark_place(cx)) } }
            Act::OnTop(on) => self.set_on_top(on, window, cx),
            Act::Find => self.find_in_doc(false, window, cx),
            Act::Move(id) => { self.close_doc_menu(cx); self.open_move(vec![id], window, cx); }
            Act::Pin(id) => { self.toggle_pin(&id, cx); self.close_doc_menu(cx); }
            // locked through its folder: says so, and unlocks that
            Act::Lock(id) => {
                self.close_doc_menu(cx);
                match self.store.lock_of(&id) { None => self.set_locked(&id, true, window, cx), Some(crate::store::LockedBy::Own) => self.set_locked(&id, false, window, cx), Some(_) => { crate::lock_ui::refuse(&self.store, &id, self.window, cx); } }
            }
            Act::Child(id) => { self.close_doc_menu(cx); self.new_child(&id, window, cx); }
            // as the sidebar row's: from a main window a window of its own, sized and with the sidebar as
            // this one; from a document's own window, the window showing it comes forward (`show_document`)
            Act::Window(id) => {
                self.close_doc_menu(cx);
                let (opener, main) = (self.opener(window), self.frame == crate::quick_note::Frame::Main);
                cx.defer(move |cx| if main { crate::app::quick_note::open_document(Some(id), opener, cx) } else { crate::app::quick_note::show_document(id, None, cx) });
            }
            Act::Copy(id) => self.duplicate_doc(&id, window, cx),
            // 存为模板 (#603): a copy in the top-level folder's templates folder, for 新建 › 从模板新建
            Act::Template(id) => { self.close_doc_menu(cx); self.row_menu = None; crate::templates::save_as(&self.store, &id, self.window, cx) }
            Act::UploadPictures => {
                self.close_doc_menu(cx);
                #[cfg(not(any(mobile, target_family = "wasm")))]
                if let Some(ed) = self.editor.clone() {
                    ed.update(cx, |e, cx| e.upload_pictures(None, window, cx));
                }
            }
            Act::CopyMd => {
                self.close_doc_menu(cx);
                if let Some(ed) = self.editor.clone() {
                    ed.update(cx, |e, cx| e.copy_markdown(cx));
                    self.show_toast(crate::l10n::text("已复制为 Markdown"), cx);
                }
            }
            Act::CopyPath { id, rel } => { self.close_doc_menu(cx); crate::copy_path::copy(&id, rel, window, cx); }
            Act::Print(id) => { self.close_menus(); let d = self.page_now(&id, cx); crate::export::print(d, window, cx) }
            Act::Pdf(id) => { self.close_menus(); cx.notify(); let d = self.page_now(&id, cx); crate::export::pdf(d, window, cx) }
            Act::PdfSent(id) => {
                self.close_menus();
                cx.notify();
                // the notes as they are on disk: what is typed here goes there first
                self.flush(cx);
                let Some((doc, subs)) = self.page_now(&id, cx) else { return };
                let Some((cards, job)) = self.store.with(Some(&id), |s| Ok(s.sent_job(&id))).ok().flatten() else { return crate::export::pdf(Some((doc, subs)), window, cx) };
                cx.spawn_in(window, async move |_, cx| {
                    let missing = crate::l10n::tr("（这一段刚刚改过，没能读到）", "(This section was just changed and could not be read)");
                    let doc = cx.background_executor().spawn(async move { let sections = job.run().into_iter().flatten().map(|s| s.map(|s| s.blocks)).collect(); fdl_core::topic_list::on_paper(doc, &cards, sections, missing) }).await;
                    let _ = cx.update(|window, cx| crate::export::pdf(Some((doc, subs)), window, cx));
                }).detach();
            }
            Act::ExportMd(id) => self.open_export_md(&id, window, cx),
            Act::BoardFiles(scene) => self.board_files(scene, window, cx),
            Act::IndentAll => {
                self.close_doc_menu(cx);
                if let Some(ed) = self.editor.clone() { ed.update(cx, |e, cx| e.indent_all_paragraphs(window, cx)); }
            }
            Act::Lint => {
                self.close_doc_menu(cx);
                if let Some(ed) = self.editor.clone() { ed.update(cx, |e, cx| e.lint_note(window, cx)); }
            }
            Act::Info => self.open_doc_info(window, cx),
            Act::PageComment => {
                self.close_doc_menu(cx);
                if let Some(ed) = self.editor.clone() { ed.update(cx, |e, cx| e.start_page_comment(window, cx)); }
            }
            Act::Comments => {
                self.close_doc_menu(cx);
                if let Some(ed) = self.editor.clone() { ed.update(cx, |e, cx| e.toggle_history(cx)); }
            }
            Act::Delete(id) => self.ask_delete(&id, window, cx),
            Act::Shortcuts => { self.close_doc_menu(cx); self.shortcuts = true; cx.notify(); }
            Act::Settings => { self.close_doc_menu(cx); self.show_view(crate::shell::View::Settings, cx); }
            Act::Width(w) => self.set_page_width(w, cx),
        }
    }
}

#[cfg(target_family = "wasm")]
impl Workspace {
    /// In an agent's panel: another program (the agent, through the `quiet` CLI) changed the open
    /// document and the editor took it in. 撤销 writes back what the editor held before.
    pub(crate) fn offer_undo_external(&mut self, id: &str, before: crate::model::Document, cx: &mut gpui::Context<Self>) {
        if !fdl_core::vfs::mirrored() { return }
        let (id, ws) = (id.to_string(), cx.entity().downgrade());
        self.show_toast_with(crate::design::Toast::new(crate::editor_ui::ToastKind::Info, crate::l10n::tr("这篇在别处改过，已载入", "Changed elsewhere, reloaded"))
            .action(crate::l10n::tr("撤销", "Undo"), move |window, cx| { let _ = ws.update(cx, |w, cx| if w.current.as_deref() == Some(id.as_str()) { w.put_back(&id, before.clone(), window, cx) }); }), cx);
    }

    /// `doc` as `id`'s text, saved and shown.
    fn put_back(&mut self, id: &str, doc: crate::model::Document, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        let table = self.entries.iter().any(|e| e.id == id && e.meta.kind == crate::doc_kind::DocKind::Table);
        if self.store.save(id, &doc).is_err() {
            self.show_toast_with(crate::design::Toast::new(crate::editor_ui::ToastKind::Error, crate::l10n::tr("恢复失败", "Restore failed"))
                .description(crate::l10n::tr("当前版本保持原样", "The current version stays as it was")), cx);
            return;
        }
        if table && let Some(p) = self.store.file_path(id) { crate::table::reload(&p, cx); }
        if let Some(ed) = &self.editor {
            ed.update(cx, |e, cx| { if e.table_file { e.reset_tables(); } e.receive_document(&fdl_core::editor::core::Core::new(doc), cx) });
        }
        self.unsaved = false;
        self.status = crate::shell::SaveStatus::Saved;
        self.sync_document(window, cx);
        self.entries.set(self.store.list());
        self.sort(cx);
        self.show_toast_kind(crate::editor_ui::ToastKind::Success, crate::l10n::tr("已撤销那次改动", "Undid that change"), cx);
    }
}
