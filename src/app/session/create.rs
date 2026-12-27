//! Pages, boards, databases and folders made from a 新建 menu (`folders::CreateMenu`) or a key: the
//! library session's, opened at once.
//!
//! In an Obsidian vault (docs/design/obsidian-vault.md, 6.2) also the page an unresolved link names, and the
//! daily notes: 今天, the day before and after, and what the window starts on when the vault says so. A day with
//! no note yet is a draft: a page with nothing on disk, whose file is made with the first thing written in it.
use crate::app::Workspace;
use crate::design::Toast;
use crate::editor::view::{Draft, Editor};
use crate::folders::{CreateAsk, CreateMenu, Make};
use crate::l10n::tr;
use crate::model::{Block, BlockKind, Document, RichText};
use crate::shell::{OpenIn, SaveStatus, View};
use crate::ui::ToastKind;
use fdl_core::store::Made;
use fdl_core::vault::{Day, OpenWith, VaultProfile};
use gpui::*;
use std::time::Duration;

/// A draft whose file could not be made is tried again after this long.
const AGAIN: Duration = Duration::from_secs(5);

/// The library a day's note is in, by its key, its vault's settings, and that day.
struct Daily { top: String, vault: VaultProfile }

/// Whether the sidebar shows 今天: as of this state of the list, which moves with the folders.
#[derive(Default)]
pub(crate) struct HasDaily(Option<(u64, usize, bool)>);

/// A new daily note: its heading, and a line to write on.
fn blank(day: Day, name: &str) -> Document {
    let head = Block::new(BlockKind::Heading { level: 1, seq_auto: false }, RichText::plain(day.to_string()));
    Document { title: RichText::plain(name), blocks: vec![head, Block::text("")], ..Default::default() }
}

impl Workspace {
    pub(crate) fn create_menu(store: crate::shared_store::SharedStore, anchors: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<&'static str, Bounds<Pixels>>>>, window: &mut Window, cx: &mut Context<Self>) -> (Entity<CreateMenu>, [Subscription; 2]) {
        let ws = cx.entity().downgrade();
        let imports = std::rc::Rc::new(move |parent, close: std::rc::Rc<dyn Fn(&mut App)>| {
            let ws = ws.clone();
            crate::transfer::items(parent, std::rc::Rc::new(move |pick, parent, window, cx| { close(cx); let _ = ws.update(cx, |w, cx| w.run_import(pick, parent, window, cx)); }))
        });
        let host = crate::folders::CreateHost { imports, import_count: crate::transfer::import_list().len() };
        let menu = cx.new(|_| CreateMenu::new(store, anchors, host, window));
        let subs = [cx.observe(&menu, |_, _, cx| cx.notify()), cx.subscribe_in(&menu, window, Self::create_ask)];
        (menu, subs)
    }

    fn create_ask(&mut self, _: &Entity<CreateMenu>, ask: &CreateAsk, window: &mut Window, cx: &mut Context<Self>) {
        match ask {
            CreateAsk::Make(make, parent) => self.make(*make, parent.clone(), window, cx),
            CreateAsk::NewTab => { self.new_tab(None, true, window, cx); }
            CreateAsk::Import(i, parent) => self.run_import(crate::transfer::import_list()[*i].4, parent.clone(), window, cx),
            CreateAsk::Picked => self.row_menu = None,
        }
        cx.notify();
    }

    /// Opens the 新建 menu at `at` (None shuts it).
    pub(crate) fn set_create_menu(&mut self, at: Option<crate::folders::CreateAt>, window: &mut Window, cx: &mut Context<Self>) {
        self.create.update(cx, |m, cx| m.set(at, window, cx));
    }

    /// The 新建 menu is shut (a page made, the window's menus closed).
    pub(crate) fn shut_create_menu(&self, cx: &mut Context<Self>) { self.create.update(cx, |m, _| m.open = None); }

    /// 新建文档/Markdown under `parent` (None = top level), opened and focused.
    /// `markdown` picks the on-disk format; the choice is remembered for ⌘N.
    pub(crate) fn create_doc(&mut self, markdown: bool, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.create_titled(markdown, parent, String::new(), window, cx);
    }

    /// ⌘N in an Obsidian vault: the folder its settings say new notes go in, made if it isn't there. None: not in
    /// one, or beside a page and none is in front.
    pub(crate) fn vault_new_folder(&mut self) -> Option<String> {
        let near = self.page_in_front().and_then(|id| self.store.top_of(&id).map(|top| (top, id)));
        let top = near.as_ref().map(|n| n.0.clone()).or_else(|| self.store.active_top())?;
        let page = near.map(|n| n.1).filter(|_| self.view == View::Doc);
        let path = self.store.in_top(&top, |s| Ok(s.new_note_path(page.as_deref()))).ok().flatten()?;
        let row = crate::shared_store::top_row(&top);
        if path.is_empty() { return Some(row) }
        self.store.folder_at(Some(&row), &path.iter().map(String::as_str).collect::<Vec<_>>()).inspect_err(|e| log::warn!("{path:?}: {e:#}")).ok().flatten()
    }

    /// A `[[link]]` to a page that isn't there, clicked: an empty file, where the vault puts new notes, opened
    /// where `how` says. One made in the meantime is opened as it is.
    pub(crate) fn make_linked_page(&mut self, source: &std::path::Path, name: &str, how: OpenIn, window: &mut Window, cx: &mut Context<Self>) {
        use fdl_core::store::BadName;
        let Some(vault) = source.parent().and_then(fdl_core::vault::VaultProfile::find) else { return };
        let fail = |w: &mut Self, why: String, cx: &mut Context<Self>| { let t = crate::localized_format!("没有新建「{name}」", "“{name}” was not created"); w.show_toast_with(Toast::new(ToastKind::Error, t).description(why), cx); };
        let path = match fdl_core::store::page_for_link(&vault, source, name) {
            Ok(p) => p,
            Err(why) => return fail(self, match why {
                BadName::Windows => tr("文件名在 Windows 上不能用：不能有 \\ / : * ? \" < > |，也不能以点或空格结尾", "Windows can’t have a file of this name: no \\ / : * ? \" < > |, and no dot or space at its end"),
                BadName::Outside => tr("链接指到了仓库外面", "The link leads out of the vault"),
                BadName::Hidden => tr("以点开头的文件，Obsidian 不会显示", "Obsidian doesn’t show a file whose name starts with a dot"),
                BadName::Copy => tr("这是 OneDrive 给冲突副本起的名字，那样的页面不会列出链接到它的内容", "This is how OneDrive names a conflict copy, and what links to one is never listed"),
            }.to_string(), cx),
        };
        let Some(top) = self.store.folder_of_path(&path) else { return fail(self, tr("它要放的文件夹不在侧栏里", "The folder it goes in isn’t in the sidebar").to_string(), cx) };
        let parent = path.parent().and_then(|d| self.store.in_top(&top, |s| Ok(s.page_at(d))).ok().flatten());
        if crate::lock_ui::refuse_folder(&self.store, parent.as_deref(), self.window, cx) { return cx.notify() }
        let (s, n) = (source.to_path_buf(), name.to_string());
        if !self.save_before(cx, move |w, window, cx| w.make_linked_page(&s, &n, how, window, cx)) { return }
        let files = self.store.track_file_changes();
        let made = match self.store.in_top(&top, |s| s.make_page(&path, &Default::default())) { Ok(m) => m, Err(e) => return fail(self, crate::l10n::diagnostic(&format!("{e:#}")), cx) };
        let Some(id) = self.page_of_file(&top, made.path(), cx) else { return };
        if let Made::New(p) = &made {
            let _ = self.store.in_top(&top, |s| { s.note_made(&id); Ok(()) });
            let token = self.remember_files(files, tr("新建笔记", "New note"));
            let at = p.strip_prefix(&vault.root).unwrap_or(p).to_string_lossy().replace('\\', "/");
            let (ws, made_id) = (cx.entity().downgrade(), id.clone());
            self.show_toast_with(Toast::new(ToastKind::Success, crate::localized_format!("已新建 {at}", "Created {at}"))
                .action(tr("撤销", "Undo"), move |window, cx| { let _ = ws.update(cx, |w, cx| w.undo_making(token, &made_id, window, cx)); }), cx);
        }
        self.open_in(&id, how, window, cx);
    }

    /// `create_doc` with `title` already written in (a 快速笔记's 名称格式).
    pub(crate) fn create_titled(&mut self, markdown: bool, parent: Option<String>, title: String, window: &mut Window, cx: &mut Context<Self>) {
        self.shut_create_menu(cx);
        // A 快速笔记 window's own note is written as always; it needs no list.
        if !self.quick_note && self.still_loading(cx) { return }
        if crate::lock_ui::refuse_folder(&self.store, parent.as_deref(), self.window, cx) { return cx.notify() }
        let (m, p, t) = (markdown, parent.clone(), title.clone());
        if !self.save_before(cx, move |w, window, cx| w.create_titled(m, p.clone(), t.clone(), window, cx)) { return; }
        let file_before = self.store.track_file_changes();
        let doc = crate::model::Document { title: crate::model::RichText::plain(title), ..Default::default() };
        let made = if parent.is_some() {
            // In a folder: written into that folder's top-level folder at once.
            if markdown { self.store.create_markdown_in(&doc, "", parent.as_deref()) } else { self.store.create_from_in(&doc, parent.as_deref()) }
        } else if markdown {
            self.store.create_markdown(&doc, "")
        } else if doc.title.is_empty() {
            self.store.create().map(|(id, _)| id)
        } else {
            self.store.create_from(&doc)
        };
        match made {
            Ok(id) => {
                self.search_open = false;
                self.doc_info = None;
                self.entries.set(self.store.list());
                self.sort(cx);
                self.reveal_in_tree(&id, cx);
                self.search.update(cx, |s, cx| s.set_text("", cx));
                self.open(&id, window, cx);
                if let Some(ed) = &self.editor { { let f = ed.read(cx).focus.clone(); window.focus(&f, cx); } }
            }
            Err(e) => self.status = crate::shell::SaveStatus::Failed(crate::localized_format!("新建失败：{}", "Could not create document: {}", crate::l10n::diagnostic(&e.to_string()))),
        }
        self.set_pref(|p| p.last_new = if markdown { "markdown" } else { "doc" }.into(), cx);
        self.remember_files(file_before, crate::l10n::tr(if markdown { "新建 Markdown" } else { "新建文档" }, if markdown { "New Markdown" } else { "New document" }));
        cx.notify();
    }

    /// 新建 › 画板: a standalone `.excalidraw` file in `parent`, opened at once.
    pub(crate) fn create_board(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.shut_create_menu(cx);
        let p = parent.clone();
        if !self.save_before(cx, move |w, window, cx| w.create_board(p.clone(), window, cx)) { return; }
        let file_before = self.store.track_file_changes();
        match self.store.create_board_in(crate::l10n::text("未命名画板"), &crate::whiteboard::Board::default(), parent.as_deref()) {
            Ok(id) => {
                self.search_open = false;
                self.doc_info = None;
                self.entries.set(self.store.list());
                self.sort(cx);
                self.reveal_in_tree(&id, cx);
                self.search.update(cx, |s, cx| s.set_text("", cx));
                self.open(&id, window, cx);
            }
            Err(e) => self.status = crate::shell::SaveStatus::Failed(crate::localized_format!("新建失败：{}", "Could not create document: {}", crate::l10n::diagnostic(&e.to_string()))),
        }
        self.remember_files(file_before, tr("新建画板", "New board"));
        cx.notify();
    }

    /// 新建 › 数据库: a standalone `.sqlite` file in `parent`, opened at once.
    pub(crate) fn create_table(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.shut_create_menu(cx);
        let p = parent.clone();
        if !self.save_before(cx, move |w, window, cx| w.create_table(p.clone(), window, cx)) { return; }
        let file_before = self.store.track_file_changes();
        match self.store.create_table_in(crate::l10n::text("未命名数据库"), &crate::table::blank_base(), parent.as_deref()) {
            Ok(id) => {
                self.search_open = false;
                self.doc_info = None;
                self.entries.set(self.store.list());
                self.sort(cx);
                self.reveal_in_tree(&id, cx);
                self.search.update(cx, |s, cx| s.set_text("", cx));
                self.open(&id, window, cx);
            }
            Err(e) => self.status = crate::shell::SaveStatus::Failed(crate::localized_format!("新建失败：{}", "Could not create document: {}", crate::l10n::diagnostic(&e.to_string()))),
        }
        self.remember_files(file_before, tr("新建数据库", "New database"));
        cx.notify();
    }

    pub(crate) fn new_folder(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.still_loading(cx) { return }
        if crate::lock_ui::refuse_folder(&self.store, parent.as_deref(), self.window, cx) { self.shut_create_menu(cx); return cx.notify() }
        let file_before = self.store.track_file_changes();
        self.shut_create_menu(cx);
        match self.store.create_folder(tr("未命名文件夹", "Untitled folder"), parent.as_deref()) {
            Ok(id) => {
                self.entries.set(self.store.list()); self.sort(cx);
                if let Some(p) = parent { self.sidebar.update(cx, |s, _| s.expanded.insert(p)); }
                // Select and open the new folder (like 新建文档), then focus its name
                // field. open_folder focuses the pane, so start_rename must follow it.
                if self.open_in(&id, crate::shell::OpenIn::Here, window, cx) {
                    self.start_rename(&id, window, cx);
                }
            }
            Err(e) => self.show_toast_kind(crate::ui::ToastKind::Error, &e.to_string(), cx),
        }
        self.remember_files(file_before, crate::l10n::tr("新建文件夹", "New folder"));
        cx.notify();
    }

    /// Makes `make` in `parent` (from a click or the keyboard).
    fn make(&mut self, make: Make, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.row_menu = None; self.shut_create_menu(cx);
        match make {
            Make::Doc => self.create_doc(false, parent, window, cx),
            Make::Markdown => self.create_doc(true, parent, window, cx),
            Make::Table => self.create_table(parent, window, cx),
            Make::Board => self.create_board(parent, window, cx),
            Make::Folder => self.new_folder(parent, window, cx),
        }
    }

    // ---- an Obsidian vault's daily notes

    /// The vault 今天 is about: the page's in front, else the first folder's that has daily notes, the one in front before the others.
    fn daily(&self) -> Option<Daily> {
        let near = self.editor.as_ref().filter(|_| self.view == View::Doc).and(self.current.as_deref());
        let front = near.and_then(|id| self.store.top_of(id)).or_else(|| self.store.active_top());
        let mut keys: Vec<String> = self.store.shown_tops().into_iter().map(|t| t.0).collect();
        keys.sort_by_key(|k| Some(k) != front.as_ref());
        keys.into_iter().enumerate().find_map(|(i, top)| {
            let near = near.filter(|_| i == 0 && front.as_ref() == Some(&top));
            let vault = self.store.in_top(&top, |s| Ok(s.vault(near))).ok().flatten()?;
            vault.daily_path(Day::today()).is_some().then_some(Daily { top, vault })
        })
    }

    /// The day the page in front is the daily note of is looked up once for each page (`on_today`).
    pub(crate) fn note_day(&mut self) {
        let Some(id) = &self.current else { return };
        if self.day_seen.as_ref().is_some_and(|d| d.0 == *id) { return }
        let day = self.store.with(Some(id), |s| Ok(s.day_of(id))).ok().flatten();
        self.day_seen = Some((id.clone(), day));
    }

    /// Whether there is a 今天 to go to (the sidebar's row, looked at once for each listing).
    pub(crate) fn has_daily(&mut self) -> bool {
        let now = (self.entries.generation(), self.store.shown_tops().len());
        match self.has_daily.0 { Some((g, n, on)) if (g, n) == now => on, _ => { let on = self.daily().is_some(); self.has_daily = HasDaily(Some((now.0, now.1, on))); on } }
    }

    /// Today's note, or its draft, is the page in front.
    pub(crate) fn on_today(&self, cx: &App) -> bool {
        if self.view != View::Doc { return false }
        if let Some(d) = self.editor.as_ref().filter(|_| self.current.is_none()).and_then(|e| e.read(cx).draft.as_ref()) { return d.day == Day::today() }
        self.day_seen.as_ref().zip(self.current.as_ref()).is_some_and(|((id, day), now)| id == now && *day == Some(Day::today()))
    }

    /// The window starts on today's note, when the vault opens with it. False: it starts as ever.
    pub(crate) fn start_daily(&mut self, tree: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(d) = self.daily().filter(|d| d.vault.open_with == OpenWith::DailyNote) else { return false };
        // The tabs as they were, today's in front of them: in the tab that shows it, or the daily note in front was in, or one of its own.
        self.restore_tabs(!tree, window, cx);
        // (the default folder's page stood there while the vault was listed: it is no page anyone opened)
        if self.tabs.count() == 1 && self.editor.is_none() && self.current.is_none() { (self.view, self.folder_current) = (View::Default, None); }
        let day = Day::today();
        let Some(path) = d.vault.daily_path(day) else { return false };
        let shown = self.store.in_top(&d.top, |s| Ok(s.page_at(&path))).ok().flatten().and_then(|id| self.tab_showing(&id));
        let front = self.current.as_ref().or(self.tab_pending.as_ref()).cloned();
        let daily = front.as_ref().is_none_or(|id| self.store.with(Some(id), |s| Ok(s.day_of(id))).ok().flatten().is_some());
        if shown.is_none() && !daily && self.tabs.count() > 1 { self.new_tab(None, true, window, cx); }
        self.open_day(d, day, window, cx)
    }

    /// 今天: its note, or the draft of it.
    pub(crate) fn open_today(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.still_loading(cx) { return }
        let Some(d) = self.daily() else {
            return self.show_toast_kind(ToastKind::Info, tr("没有用到日记的 Obsidian 仓库", "No Obsidian vault with daily notes is open"), cx)
        };
        if self.on_today(cx) && let Some(ed) = self.editor.clone() && ed.update(cx, |e, cx| e.stream_home(window, cx)) { return }
        self.open_day(d, Day::today(), window, cx);
    }

    /// The daily note before (`back`) or after the one in front, or before today: of those that are there.
    pub(crate) fn step_day(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.still_loading(cx) { return }
        // The days under today's note: the caret goes to the next one there, in this page.
        if self.view == View::Doc && let Some(ed) = self.editor.clone().filter(|e| e.read(cx).has_stream()) {
            if !ed.update(cx, |e, cx| e.step_stream(back, window, cx)) { self.no_day(back, cx); }
            return
        }
        let Some(d) = self.daily() else { return self.open_today(window, cx) };
        let at = match (&self.current, &self.editor) {
            _ if self.view != View::Doc => None,
            (Some(id), _) => self.store.with(Some(id), |s| Ok(s.day_of(id))).ok().flatten(),
            (None, ed) => ed.as_ref().and_then(|e| e.read(cx).draft.as_ref().map(|d| d.day)),
        }.unwrap_or_else(Day::today);
        let all = self.store.in_top(&d.top, |s| Ok(s.daily_notes(None))).unwrap_or_default();
        let to = if back { all.iter().rev().find(|x| x.day < at) } else { all.iter().find(|x| x.day > at) };
        match to {
            Some(x) => { self.open_day_page(&x.id, window, cx); }
            // past the last one there is today, which may have none yet
            None if !back && at < Day::today() => { self.open_day(d, Day::today(), window, cx); }
            None => self.no_day(back, cx),
        }
    }

    fn no_day(&mut self, back: bool, cx: &mut Context<Self>) { self.show_toast_kind(ToastKind::Info, if back { tr("前面没有日记了", "No earlier daily note") } else { tr("后面没有日记了", "No later daily note") }, cx) }

    /// The note of `day`: opened when its file is there, one only in the cloud too; else its draft.
    fn open_day(&mut self, d: Daily, day: Day, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(path) = d.vault.daily_path(day) else { return false };
        // (what can't be looked at is not taken for missing)
        if let Some(path) = fdl_core::store::there(&path) {
            let front = self.current.clone();
            let shown = self.open_file_of(&d.top, &path, window, cx);
            // the day goes on where it was left, or after what is there: never in its heading
            if shown && let (Some(id), Some(ed)) = (&self.current, &self.editor) && front.as_ref() != Some(id) && self.saved_caret(id).is_none() { ed.update(cx, |e, _| e.caret_to_end()); }
            return shown
        }
        self.show_draft(d, day, path, window, cx)
    }

    /// The page whose file is at `path`, listed first if it is not yet.
    fn open_file_of(&mut self, top: &str, path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.page_of_file(top, path, cx) else { return false };
        self.open_day_page(&id, window, cx)
    }

    /// A day's page from another day's takes its place, whatever 总是在新标签页打开文档 says: going back a week leaves no
    /// seven tabs. A tab that has it already comes forward.
    fn open_day_page(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let day = self.view == View::Doc && match &self.current { Some(c) => self.store.with(Some(c), |s| Ok(s.day_of(c))).ok().flatten().is_some(), None => self.editor.as_ref().is_some_and(|e| e.read(cx).draft.is_some()) };
        if day && !self.tabs.front_pinned() && self.tab_showing(id).is_none() { return self.try_open(id, window, cx) }
        self.open_in(id, OpenIn::Here, window, cx)
    }

    pub(crate) fn page_of_file(&mut self, top: &str, path: &std::path::Path, cx: &mut Context<Self>) -> Option<String> {
        let at = |w: &Self| w.store.in_top(top, |s| Ok(s.page_at(path))).ok().flatten();
        if at(self).is_none() { self.entries.set(self.store.list()); self.sort(cx); }
        // (one in a part of the vault that is not in this library is opened where it is)
        match at(self).map(Ok).unwrap_or_else(|| self.store.open_local(path)) {
            Ok(id) => { if !self.entries.iter().any(|e| e.id == id) { self.entries.set(self.store.list()); self.sort(cx); } Some(id) }
            Err(e) => { self.show_toast_with(Toast::new(ToastKind::Error, tr("打开文档失败", "Opening the document failed")).description(crate::l10n::diagnostic(&format!("{e:#}"))), cx); None }
        }
    }

    /// The draft of `day`'s note in the tab in front: nothing is written until something is typed in it.
    fn show_draft(&mut self, d: Daily, day: Day, path: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.view == View::Doc && self.current.is_none() && self.editor.as_ref().is_some_and(|e| e.read(cx).draft.as_ref().is_some_and(|x| x.path == path)) { self.focus_page(window, cx); return true }
        if let Some(t) = self.tab_with_draft(&path, cx) { return self.activate_tab(t, window, cx) }
        let (later, top) = (path.clone(), d.top.clone());
        if !self.save_before(cx, move |w, window, cx| { if let Some(d) = w.daily().filter(|d| d.top == top && d.vault.daily_path(day).as_ref() == Some(&later)) { w.open_day(d, day, window, cx); } }) { return false }
        if self.tabs_on() && self.tabs.front_pinned() { self.new_tab(None, true, window, cx); }
        self.remember_scroll(cx);
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let doc = blank(day, &name);
        let title_off = !d.vault.inline_title;
        let editor = cx.new(|cx| {
            let mut e = Editor::new(doc.clone(), crate::time::now(), None, window, cx);
            (e.markdown, e.core.markdown) = (true, true);
            e.title_off = title_off;
            let at = e.core.doc.blocks[1].id;
            e.core.sel = crate::editor::core::Selection::caret(crate::editor::core::Pos::new(at, 0));
            e.draft = Some(Draft { day, path, top: d.top.clone(), was: e.core.doc.clone(), made: None });
            e
        });
        if let Some(previous) = self.current.take() && self.document_peers(&previous, window, cx).is_empty() { self.store.forget_loaded(&previous); }
        (self.opening, self.preloaded, self.downloading) = (None, None, None);
        self.editor_sub = Some(self.page_events(&editor, window, cx));
        self.editor = Some(editor.clone());
        self.view = View::Doc;
        (self.status, self.unsaved, self.save_task, self.dirty_since) = (SaveStatus::Idle, false, None, None);
        if self.store.set_active_top(&d.top) { cx.defer(crate::app::settings::top_switched); }
        if !self.search_open && !cfg!(mobile) { let f = editor.read(cx).focus.clone(); window.focus(&f, cx); }
        self.close_menus();
        // (its file may come from the sync in the meantime: `look_at_draft`)
        crate::disk_watch::look_again();
        cx.notify();
        true
    }

    /// The draft in front was typed in: its file is made now, or what came meanwhile taken in.
    pub(crate) fn draft_edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft_untouched(cx) { return }
        if self.make_draft(cx) { self.sync_document(window, cx); self.schedule_save(window, cx); }
    }

    /// The tab behind that has the draft of this file.
    fn tab_with_draft(&self, path: &std::path::Path, cx: &App) -> Option<u64> {
        self.tabs.panes.iter().flat_map(|p| p.tabs.iter()).find(|t| t.state.as_ref().and_then(|s| s.editor.as_ref()).is_some_and(|e| e.read(cx).draft.as_ref().is_some_and(|d| d.path == path))).map(|t| t.id)
    }

    fn draft_untouched(&self, cx: &App) -> bool {
        self.editor.as_ref().is_none_or(|e| { let e = e.read(cx); e.draft.as_ref().is_none_or(|d| d.same(&e.core.doc)) })
    }

    /// Whether the page in front is a draft something was written in that has no file still.
    pub(crate) fn draft_waits(&self, cx: &App) -> bool { self.current.is_none() && self.editor.as_ref().is_some_and(|e| e.read(cx).draft.is_some()) && !self.draft_untouched(cx) }

    /// The draft in front as a page of its own; false, and why in the top bar, when it can't be: it is tried again.
    pub(crate) fn make_draft(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((ed, d, doc)) = self.editor.clone().and_then(|ed| { let e = ed.read(cx); let (d, doc) = (e.draft.clone()?, e.core.doc.clone()); Some((ed, d, doc)) }) else { return false };
        let ours = d.made.clone().filter(|(p, _)| fdl_core::store::there(p).is_some());
        let made = ours.clone().map_or_else(|| self.store.in_top(&d.top, |s| s.make_page(&d.path, &doc)), |(p, _)| Ok(Made::New(p))).and_then(|m| {
            // (from here on the file is this draft's, whatever comes of opening it)
            if let (Made::New(p), None) = (&m, &ours) { let made = Some((p.clone(), doc.clone())); ed.update(cx, |e, _| if let Some(d) = &mut e.draft { d.made = made; }); }
            let id = self.page_of_file(&d.top, m.path(), cx).ok_or_else(|| anyhow::anyhow!("{}", d.path.display()))?;
            let there = self.store.load_for_edit(&id, false)?;
            // What is typed since is saved over what was made: another program's words in it by now are merged with, as in any save.
            if let Some((p, was)) = &ours { self.store.with(Some(&id), |s| { s.read_as_made(&id, p, was); Ok(()) })?; }
            Ok((id, matches!(m, Made::There(_)).then_some(there)))
        });
        let (id, there) = match made {
            Ok(m) => m,
            Err(e) => {
                self.status = SaveStatus::Failed(crate::localized_format!("保存失败：{}", "Could not save: {}", crate::l10n::diagnostic(&format!("{e:#}"))));
                self.unsaved = true;
                self.dirty_since.get_or_insert_with(web_time::Instant::now);
                self.save_task = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(AGAIN).await;
                    let _ = this.update(cx, |w, cx| if w.draft_waits(cx) { w.flush(cx); });
                }));
                cx.notify();
                return false
            }
        };
        let (made, modified) = self.entries.iter().find(|e| e.id == id).map_or((0, crate::time::now()), |e| (e.meta.created, e.meta.modified));
        ed.update(cx, |e, cx| {
            e.draft = None;
            e.doc_id = id.clone();
            (e.created, e.modified) = (made, modified);
            // Another program's note of the day: what was typed goes after it, the caret where it was.
            if let Some(there) = &there {
                let sel = e.core.sel;
                let merged = fdl_core::store::merge_draft(there, &doc, &d.day.to_string());
                e.receive_document(&fdl_core::editor::core::Core::new(merged), cx);
                e.core.sel = sel;
                e.core.fix_selection();
                e.autoscroll = true;
            }
        });
        self.current = Some(id.clone());
        self.unsaved = there.is_some() || ours.is_some();
        if !self.unsaved { self.status = SaveStatus::Saved; }
        if there.is_some() { self.show_toast_kind(ToastKind::Info, tr("今天的日记刚从别处同步过来，已把你写的内容加在后面", "The note of this day had just arrived from elsewhere; what you wrote was added after it"), cx); }
        self.nav.visit(&id);
        self.hold_visit(&id, cx);
        self.store.touch(&id);
        self.schedule_view_state(cx);
        self.sync_sub_pages(cx);
        self.sync_links(cx);
        crate::disk_watch::look_again();
        crate::quick_note::used(&id, cx);
        self.sync_peers(cx, &self.entries.shared(), None);
        self.tabs_changed(cx);
        cx.notify();
        true
    }

    /// The file a draft in front would make is there now (synced, or made in another window): opened in the
    /// draft's place while nothing is written in it.
    pub(crate) fn look_at_draft(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.editor.as_ref().filter(|_| self.current.is_none()).and_then(|e| e.read(cx).draft.clone()) else { return };
        let Some(path) = fdl_core::store::there(&d.path).filter(|_| self.draft_untouched(cx)) else { return };
        let (me, window) = (cx.weak_entity(), self.window);
        cx.defer(move |cx| { let _ = window.update(cx, |_, window, cx| me.update(cx, |w, cx| {
            if w.current.is_some() || w.view != View::Doc || !w.open_file_of(&d.top, &path, window, cx) { return }
            if let Some(ed) = &w.editor { ed.update(cx, |e, _| e.caret_to_end()); }
        })); });
    }

    /// The file the page in front is, or would be once something is written in it.
    pub(crate) fn file_in_front(&self, cx: &App) -> Option<std::path::PathBuf> {
        match &self.current { Some(id) => self.store.file_path(id), None => self.editor.as_ref()?.read(cx).draft.as_ref().map(|d| d.path.clone()) }
    }
}
