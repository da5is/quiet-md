//! Opening files and links in the window (its routing): Markdown files picked or handed over by the
//! system, a page's own link, and a file's or another app's link (`external_link`, asking first where
//! it should). `local_files` and `external_link` keep the features' own types and logic.
use crate::local_files::DELIVERING;
#[cfg(not(target_family = "wasm"))]
use crate::local_files::{BEHIND, arrived, is_link};
use fdl_core::vfs::PathExt as _;
use crate::app::{Confirm, Workspace};
use crate::external_link::{Kind, kind, launch, opens_paths};
use std::path::Path;
use crate::l10n::tr;
use crate::ui::ToastKind;
use gpui::*;
use std::path::PathBuf;
use crate::local_files::{Incoming, Landing, bring_forward, is_markdown_path, next_arrival, open_behind, pick};

/// The front window's workspace, which shows the asks.
fn front(cx: &mut App) -> Option<crate::app::Win> {
    cx.active_window().and_then(|w| crate::app::Win::of(w, cx)).or_else(|| cx.windows().into_iter().find_map(|w| crate::app::Win::of(w, cx)))
}

/// Opens a link from anywhere (a note, a table cell, a button): a web page at once (`link::open`);
/// a path or another app through the front window, asking first where it should. False when it is
/// not a link that opens (the caller says so with `link::not_opened`).
pub(crate) fn follow(cx: &mut App, url: &str) -> bool {
    match kind(url) {
        Kind::Web => crate::urls::open(cx, url),
        Kind::Refused => false,
        Kind::Path(_) if !opens_paths() => false,
        Kind::Path(_) | Kind::App(_) => {
            let Some(h) = front(cx) else { return false };
            let url = url.to_string();
            // The caller may be updating that window (a click in it): after it is done.
            cx.defer(move |cx| { let _ = h.update(cx, |w, window, cx| w.follow_link(&url, crate::shell::OpenIn::Here, window, cx)); });
            true
        }
    }
}

impl Workspace {
    /// 打开文件…: pick Markdown files and open them in place, each in a tab.
    pub fn open_file_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.row_menu = None;
        let paths = pick(cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(paths) = paths.await else { return };
            let _ = this.update_in(cx, |w, window, cx| w.open_paths(&paths, Landing::Tab, window, cx));
        })
        .detach();
    }

    /// Open Markdown files and folders where they are: each file where `to` says, brought forward
    /// (the tab already showing it, in this window or another, comes forward instead); a file
    /// outside the top-level folders is edited in place, never listed in the sidebar; anything else
    /// is imported as before.
    pub fn open_paths(&mut self, paths: &[PathBuf], to: Landing, window: &mut Window, cx: &mut Context<Self>) {
        let (dirs, files): (Vec<PathBuf>, Vec<PathBuf>) = paths.iter().cloned().partition(|p| p.fs_is_dir());
        let (md, other): (Vec<PathBuf>, Vec<PathBuf>) = files.into_iter().partition(|p| is_markdown_path(p));
        if !other.is_empty() { self.import_paths(&other, None, true, window, cx); }
        if !dirs.is_empty() { self.add_folders(&dirs, window, cx); }
        let mut opened = vec![];
        for p in &md {
            match self.store.open_local(p) {
                Ok(id) => if !opened.contains(&id) { opened.push(id) },
                Err(e) => self.show_toast_with(crate::design::Toast::new(ToastKind::Error, tr("打开文件失败", "Opening the file failed")).description(crate::l10n::diagnostic(&e.to_string())), cx),
            }
        }
        self.entries.set(self.store.list());
        self.sort(cx);
        if !opened.is_empty() {
            // This window is being updated: the others are looked through once it is done.
            let here = window.window_handle();
            cx.defer(move |cx| for id in opened { show_opened(id, here, to, cx) });
        }
        cx.notify();
    }

    /// An attachment Quiet edits (`opens_here`): opened where it is like 打开文件…, in a new tab
    /// here, or the tab already showing it brought forward.
    pub(crate) fn open_attachment(&mut self, path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        match self.store.open_local(path) {
            Ok(id) => {
                self.entries.set(self.store.list());
                self.sort(cx);
                // This window is being updated: the others are looked through once it is done.
                let here = window.window_handle();
                cx.defer(move |cx| show_opened(id, here, Landing::Tab, cx));
            }
            Err(e) => self.show_toast_with(crate::design::Toast::new(ToastKind::Error, tr("打开文件失败", "Opening the file failed")).description(crate::l10n::diagnostic(&e.to_string())), cx),
        }
        cx.notify();
    }

    /// A `quietmd://` link another program handed over (`quiet open`): what it names is
    /// shown here, or a toast says why not. Links only navigate (`fdl_core::app_url`).
    pub(crate) fn open_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) { self.open_link_in(url, crate::shell::OpenIn::Here, window, cx) }

    /// `open_link`, the page it names where `how` says (a link in a note ⌘-clicked: a tab behind).
    pub(crate) fn open_link_in(&mut self, url: &str, how: crate::shell::OpenIn, window: &mut Window, cx: &mut Context<Self>) {
        use fdl_core::app_url::Target;
        crate::logging::write(&format!("link {url}"));
        // The Home Screen's long-press menu (`home_shortcuts`), which no link can name.
        if let Some(kind) = url.strip_prefix(crate::home_shortcuts::PREFIX) { return self.home_shortcut(kind, window, cx) }
        let missing = |w: &mut Self, msg: &str, cx: &mut Context<Self>| { w.show_toast_kind(ToastKind::Error, msg, cx); cx.notify(); };
        match Target::parse(url) {
            Err(e) => missing(self, &crate::localized_format!("无法打开链接：{}", "Could not open the link: {}", e), cx),
            Ok(Target::Doc { doc, block, comment, element, .. }) => {
                // By id, which is unique across the top-level folders (W14).
                if !self.entries.iter().any(|e| e.id == doc && e.meta.folder.is_none()) { return missing(self, tr("找不到这篇文档：它可能已被移走或删除，或者所在的文件夹不在侧栏里", "Document not found: it may have been moved or deleted, or its folder isn't in the sidebar"), cx) }
                if !self.open_in(&doc, how, window, cx) { return }
                // 评论's 复制链接: the thread picked in the pane, or 历史评论 opened on a solved one
                if let Some(c) = comment {
                    let found = self.editor.clone().is_some_and(|ed| ed.update(cx, |e, cx| e.show_comment_link(&c, cx)));
                    if !found { missing(self, tr("已打开文档，但找不到那条评论：它可能已被删除", "Opened the document, but the comment wasn't found: it may have been deleted"), cx) }
                    return;
                }
                // an element of one of its boards (`board::element_link`)
                if let Some(element) = element {
                    let found = self.editor.clone().is_some_and(|ed| ed.update(cx, |e, cx| e.show_board_element(block.as_deref(), &element, window, cx)));
                    if !found { missing(self, tr("已打开文档，但找不到链接的对象：它可能已被删除", "Opened the document, but the linked object wasn't found: it may have been deleted"), cx) }
                    return;
                }
                let Some(block) = block else { return };
                let found = self.editor.clone().and_then(|ed| ed.update(cx, |e, cx| {
                    let id = fdl_core::block_ref::locate(&e.core.doc, &block)?;
                    e.scroll_to_block(id, cx);
                    e.core.select_block(id);
                    Some(())
                }));
                if found.is_none() { missing(self, tr("已打开文档，但找不到那个块：文档可能已经改过", "Opened the document, but the block wasn't found: the document may have changed"), cx) }
            }
            Ok(Target::Folder { top, folder }) => {
                if !self.store.shown_tops().iter().any(|r| r.0 == top) { return missing(self, tr("找不到这个文件夹：它不在侧栏里", "Folder not found: it isn't in the sidebar"), cx) }
                let id = match folder {
                    Some(id) if self.entries.iter().any(|e| e.id == id && e.meta.folder.is_some() && e.top == top) => id,
                    Some(_) => return missing(self, tr("找不到这个文件夹：它可能已被移走或删除", "Folder not found: it may have been moved or deleted"), cx),
                    None => crate::shared_store::top_row(&top),
                };
                self.open_in(&id, how, window, cx);
            }
            Ok(Target::Trash) => self.show_view(crate::shell::View::Trash, cx),
            // A connection link (a QR code scanned): Settings › Sync asks before connecting.
            Ok(Target::Sync { connect }) => {
                if let Some(link) = connect { crate::cloud::Cloud::offer(&link, cx) }
                // A phone signed out asks on its sign-in screen; signed in (or on a computer), on 设置 › 同步.
                let signed_in = matches!(crate::cloud::Cloud::status(cx).account, fdl_core::remote::cloud::status::AccountState::SignedIn { .. });
                if !crate::cloud::sync_first() || signed_in { self.open_settings(crate::settings::Page::Sync, cx) }
            }
            // The system brought the app forward to hand it over: that was all.
            Ok(Target::App) => {}
        }
    }

    /// An item of the Home Screen's long-press menu: 新建文档 opens a new document where 新建
    /// (⌘N) puts it, its title taking the keyboard. Nothing without a folder to write in (a
    /// phone not signed in shows the sign-in page).
    fn home_shortcut(&mut self, kind: &str, window: &mut Window, cx: &mut Context<Self>) {
        if kind != crate::home_shortcuts::NEW || self.store.shown_tops().is_empty() { return }
        self.new_doc(window, cx);
        window.request_virtual_keyboard();
    }

    /// A bare name from another library: resolve at click time without rewriting the note.
    fn open_named_file(&mut self, source: PathBuf, name: String, wiki: bool, own: bool, anchor: String, how: crate::shell::OpenIn, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else { return };
        let vault = crate::markdown::wiki_vault(&source, self.store.folder_dir(None).as_deref(), &self.store.top_dirs());
        let scan = cx.background_spawn(async move {
            let files = crate::markdown::link_files(&name, &vault, wiki);
            (files, name, vault)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (files, name, vault) = scan.await;
            let _ = this.update_in(cx, |w, window, cx| {
                if w.current.as_ref() != Some(&id) || w.view != crate::shell::View::Doc || w.confirm.is_some() { return }
                let Some(mut paths) = files else {
                    return w.show_toast_kind(ToastKind::Error, tr("无法检查全部文件，请在链接中指定路径", "Couldn't check all files. Specify the path in the link."), cx)
                };
                if wiki && paths.is_empty() {
                    let key = name.to_lowercase();
                    paths = w.entries.iter().filter(|e| e.aliases.iter().any(|a| a.to_lowercase() == key))
                        .filter_map(|e| w.store.file_path(&e.id)).filter(|p| p.starts_with(&vault)).collect();
                    paths.sort();
                    paths.dedup();
                }
                match paths.as_slice() {
                    // an Obsidian vault: the page is made, as Obsidian does (a file that is no page is only missing)
                    [] if wiki && fdl_core::library_paths::vault_of(&vault).is_some() && !fdl_core::doc_kind::names_file(&name) => w.make_linked_page(&source, &name, how, window, cx),
                    [] => w.show_toast_kind(ToastKind::Error, tr("文件已移走或删除", "The file was moved or deleted"), cx),
                    [path] if own => w.open_in_its_app(path, cx),
                    [path] => w.open_local_path(path, &anchor, how, window, cx),
                    _ => {
                        w.confirm = Some(Confirm::ChooseLink { vault, paths, anchor, how, own });
                        cx.notify();
                    }
                }
            });
        }).detach();
    }

    /// A relative link (`[周报](../工作/周报.md)`, `[报告](附件/报告.pdf)`,
    /// `[[page]]`): a document of the library, or a Markdown file, opens
    /// here; any other file opens in its app, a folder in the system's file
    /// manager, and a file that would run a program asks first (`external_link`).
    pub(crate) fn open_relative(&mut self, url: &str, how: crate::shell::OpenIn, window: &mut Window, cx: &mut Context<Self>) {
        // A move may have just rewritten the link on disk.
        let url = &self.follow_moved_links(cx).and_then(|m| m.get(url).cloned()).unwrap_or_else(|| url.to_string());
        if let Some(id) = self.current.clone() { self.open_relative_from(&id, url, how, window, cx) }
    }

    /// `open_relative` of a link in page `from`, which may be shown inside the page in front (`editor::topic`).
    pub(crate) fn open_relative_from(&mut self, from: &str, url: &str, how: crate::shell::OpenIn, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.store.file_path(from) else { return };
        let bare = |name: &str| !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\']);
        // (a file `![[…]]` shows opens in its own app, also one Quiet lists as a page, an `.html`)
        let file = url.strip_prefix(crate::editor::attach::FILE);
        let wiki = url.strip_prefix("quiet-wiki:").or(file);
        let (path, anchor) = match wiki {
            // `[[page]]`, looked up across the vault the way Obsidian does.
            Some(raw) => {
                let (name, anchor) = crate::markdown::wiki_parts(raw);
                if bare(name) { return self.open_named_file(source, name.into(), true, file.is_some(), anchor.into(), how, window, cx) }
                let vault = crate::markdown::wiki_vault(&source, self.store.folder_dir(None).as_deref(), &self.store.top_dirs());
                let found = crate::markdown::resolve_wiki(name, &source, &vault);
                if found.is_none() && fdl_core::library_paths::vault_of(&vault).is_some() && !fdl_core::doc_kind::names_file(name) { return self.make_linked_page(&source, name, how, window, cx) }
                if let Some(p) = found.as_ref().filter(|_| file.is_some()) { return self.open_in_its_app(p, cx) }
                (found.unwrap_or_default(), anchor.to_string())
            }
            None => {
                let (name, anchor) = url.split_once('#').unwrap_or((url, ""));
                let name = fdl_core::paths::percent_decode(name);
                let Some(dir) = source.parent() else { return };
                let path = if name.is_empty() { source.clone() } else { dir.join(&name) };
                let anchor = fdl_core::paths::percent_decode(anchor);
                if bare(&name) && !path.fs_exists() { return self.open_named_file(source, name, false, false, anchor, how, window, cx) }
                (path, anchor)
            }
        };
        self.open_local_path(&path, &anchor, how, window, cx);
    }


    // Links (`external_link`): what a file's or another app's link names, opened here or asked about first.
    /// A path or another app's link (`follow`): what it names opens, or the ask comes up.
    pub(crate) fn follow_link(&mut self, url: &str, how: crate::shell::OpenIn, window: &mut Window, cx: &mut Context<Self>) {
        // a page's own link (复制链接), straight to it: where `how` says, not through the system
        if crate::local_files::is_link(url) { return self.open_link_in(url, how, window, cx) }
        match kind(url) {
            Kind::Path(p) => self.open_local_path(&p, "", how, window, cx),
            Kind::App(scheme) => {
                if crate::prefs::prefs().link_schemes.contains(&scheme) { self.open_app_link(url, &scheme, cx) }
                else { self.confirm = Some(Confirm::OpenApp { url: url.to_string(), scheme, always: false }); cx.notify(); }
            }
            Kind::Web => { crate::urls::open(cx, url); }
            Kind::Refused => self.show_toast_kind(ToastKind::Info, crate::urls::not_opened(), cx),
        }
    }

    /// A file or folder a link names, by its full path (a relative link's, resolved, too): a page
    /// of the library opens as that page, a Markdown file here, a folder in the system's file
    /// manager, a file that would run a program asks first, any other file in its app.
    pub(crate) fn open_local_path(&mut self, path: &Path, anchor: &str, how: crate::shell::OpenIn, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = path.fs_canonicalize().ok().filter(|p| p.fs_exists()) else {
            return self.show_toast_kind(ToastKind::Error, tr("文件已移走或删除", "The file was moved or deleted"), cx);
        };
        // A folder of the library (a Markdown page's `@` mention of one, #471) opens as its page.
        let folder = path.fs_is_dir().then(|| self.entries.iter().find(|e| e.meta.folder.is_some()
            && self.store.folder_dir(Some(&e.id)).and_then(|d| d.fs_canonicalize().ok()).is_some_and(|d| d == path)).map(|e| e.id.clone())).flatten();
        if let Some(id) = folder { self.open_in(&id, how, window, cx); return; }
        let existing = self.entries.iter().find(|e| self.store.file_path(&e.id)
            .is_some_and(|p| p.file_name() == path.file_name() && p.fs_canonicalize().is_ok_and(|p| p == path))).map(|e| e.id.clone());
        if existing.is_none() && !(crate::local_files::is_markdown_path(&path) && path.fs_is_file()) {
            if !path.fs_is_dir() && crate::local_files::runs_program(&path) { self.confirm = Some(Confirm::RunFile(path)); cx.notify(); }
            else if crate::devtools::scripted() { eprintln!("devtools: open {}", path.display()) }
            else { cx.open_with_system(&path) }
            return;
        }
        let id = existing.or_else(|| self.store.open_local(&path).ok());
        let Some(id) = id else { return };
        self.entries.set(self.store.list());
        self.sort(cx);
        if self.open_in(&id, how, window, cx) && !anchor.is_empty() && let Some(ed) = &self.editor {
            ed.update(cx, |e, cx| {
                if let Some(id) = crate::markdown::find_heading(&e.core.doc, anchor) { e.scroll_to_block(id, cx); }
            });
        }
    }

    /// A file in the app the system has for it; one that would run a program asks first.
    pub(crate) fn open_in_its_app(&mut self, path: &Path, cx: &mut Context<Self>) {
        if crate::local_files::runs_program(path) { self.confirm = Some(Confirm::RunFile(path.to_path_buf())); cx.notify(); }
        else if crate::devtools::scripted() { eprintln!("devtools: open {}", path.display()) }
        else { cx.open_with_system(path) }
    }

    /// Another app's link, allowed: handed to the system; a toast when nothing took it.
    pub(crate) fn open_app_link(&mut self, url: &str, scheme: &str, cx: &mut Context<Self>) {
        if cfg!(target_os = "macos") || crate::devtools::scripted() {
            if !launch(url) { self.show_toast_kind(ToastKind::Error, &crate::localized_format!("没有能打开 {}: 链接的应用", "No app can open {}: links", scheme), cx) }
        } else { cx.open_url(url) }
    }

    /// 运行 in the ask for a file that would run a program: opened as the system opens it.
    pub(crate) fn run_file(&mut self, path: &Path, cx: &mut Context<Self>) {
        if crate::devtools::scripted() { eprintln!("devtools: run {}", path.display()); return }
        cx.open_with_system(path);
    }

    /// 打开 in the ask for another app's link, with 始终允许 kept for its scheme.
    pub(crate) fn allow_app_link(&mut self, url: &str, scheme: &str, always: bool, cx: &mut Context<Self>) {
        if always { self.set_pref(|p| if !p.link_schemes.iter().any(|s| s == scheme) { p.link_schemes.push(scheme.to_string()) }, cx) }
        self.open_app_link(url, scheme, cx);
    }
}

impl Incoming {
    /// Markdown files, folders and links named on the command line (Windows and Linux
    /// "Open with", and a link the system starts the app with there; the Linux desktop
    /// entry's `%U` hands files over as `file://` links).
    #[cfg(not(target_family = "wasm"))]
    pub fn from_args() -> Self {
        let me = Self::default();
        me.push_args(std::env::args_os().skip(1).filter_map(|a| a.into_string().ok()).collect());
        me
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn push_args(&self, args: Vec<String>) {
        let (links, paths): (Vec<String>, Vec<String>) = args.into_iter().partition(|a| is_link(a) || a.starts_with("file://"));
        let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).filter(|p| (is_markdown_path(p) && p.fs_is_file()) || p.fs_is_dir()).collect();
        let any = !paths.is_empty();
        self.push_urls(links);
        self.0.borrow_mut().0.extend(paths);
        if any { BEHIND.set(false) }
    }

    /// What a copy running opens instead (`single_instance`): the files, by full paths (its
    /// working folder is another), and the links.
    #[cfg(any(windows, target_os = "linux"))]
    pub fn handoff(&self) -> Vec<String> {
        let q = self.0.borrow();
        q.0.iter().filter_map(|p| std::path::absolute(p).ok()?.into_os_string().into_string().ok()).chain(q.1.iter().cloned()).collect()
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn push_urls(&self, urls: Vec<String>) {
        // `deliver` hands over what a copy sent (often nothing) on each pass: only news wakes it.
        if urls.is_empty() { return }
        let (links, files): (Vec<String>, Vec<String>) = urls.into_iter().partition(|u| is_link(u) || crate::home_shortcuts::is_shortcut(u));
        let paths = files.iter().filter_map(|u| u.strip_prefix("file://")).map(|p| PathBuf::from(fdl_core::paths::percent_decode(p.trim_end_matches('/'))));
        let mut q = self.0.borrow_mut();
        let paths: Vec<PathBuf> = paths.filter(|p| is_markdown_path(p) || p.fs_is_dir()).collect();
        if !paths.is_empty() || !links.is_empty() { BEHIND.set(paths.is_empty() && links.iter().all(|l| fdl_core::app_url::background(l))); }
        q.0.extend(paths);
        q.1.extend(links);
        drop(q);
        arrived();
    }

    /// Everything waiting is a link that asks to stay behind (`fdl_core::app_url::background`).
    pub(crate) fn behind(&self) -> bool { let q = self.0.borrow(); q.0.is_empty() && !q.1.is_empty() && q.1.iter().all(|l| fdl_core::app_url::background(l)) }

    /// Hand waiting files and links to the window in front (a main or a document window, not a
    /// quick note's), now and whenever more arrive, once it has listed its folders.
    pub fn deliver(self, cx: &mut App) {
        DELIVERING.with(|d| *d.borrow_mut() = Some(self.clone()));
        // No window was up and ready when these files came (the app launching, or its last window
        // closed): the one that starts takes them itself. Files the system hands over in the launch's
        // first seconds count as the launch's.
        let born = web_time::Instant::now();
        let cold = std::rc::Rc::new(std::cell::Cell::new(false));
        cx.spawn(async move |cx| loop {
            #[cfg(any(windows, target_os = "linux"))]
            {
                let (show, args): (Vec<String>, Vec<String>) = crate::single_instance::take().into_iter().filter(|a| a != crate::single_instance::HERE).partition(|a| a == crate::single_instance::SHOW);
                self.push_args(args);
                if !show.is_empty() { cx.update(show_app); }
            }
            let waiting = { let q = self.0.borrow(); !q.0.is_empty() || !q.1.is_empty() };
            if waiting {
                cx.update(|cx| {
                    let target = front_window(cx);
                    let behind = self.behind();
                    // No window at all (each closed, the app still running): the main window, which
                    // takes them once it has listed its folders; behind the user's, for a link that asks so.
                    let Some(target) = target else { cold.set(true); if behind { open_behind() } crate::open_main_window(crate::devtools::scripted(), None, cx); return };
                    let _ = target.update(cx, |w, window, cx| {
                        // Files and links wait for the folders to be listed: what they name may be in one,
                        // and the tabs the window had come back first (`open_start`), the files' beside them.
                        if w.starting() { cold.set(true); return }
                        // `quiet open` without --focus: shown where the user can see it, the keyboard left
                        // where it is (they may be typing in another app; `show_aside`).
                        if behind { if !crate::devtools::scripted() { crate::show_aside::present(window, crate::show_aside::On::from_pref(&crate::prefs::prefs().agent_open_on), cx) } } else { bring_forward(window, cx) }
                        let paths = std::mem::take(&mut self.0.borrow_mut().0);
                        // Quiet already running: each file a window of its own (browser-like, the user's
                        // call, 2026-12-15); the window just started for them (the app launched, or its
                        // last window closed): there, in place of its page.
                        let here = cold.replace(false) || born.elapsed() < std::time::Duration::from_secs(3);
                        if !paths.is_empty() { w.open_paths(&paths, if here { Landing::Here } else { Landing::Window }, window, cx); }
                        for link in std::mem::take(&mut self.0.borrow_mut().1) { w.open_link(&link, window, cx); }
                    });
                });
            }
            // Still waiting (no window yet, or its folders still being listed): look again
            // shortly. Otherwise sleep until something arrives (#497: no timer at rest).
            let waiting = { let q = self.0.borrow(); !q.0.is_empty() || !q.1.is_empty() };
            if waiting { cx.background_executor().timer(std::time::Duration::from_millis(250)).await; } else { next_arrival().await; }
        })
        .detach();
    }
}

/// The window files opened from outside go to: the frontmost one that isn't a quick note's, else any.
pub(crate) fn front_window(cx: &mut App) -> Option<crate::app::Win> {
    let stack = cx.window_stack().unwrap_or_else(|| cx.windows());
    let order: Vec<crate::app::Win> = cx.active_window().into_iter().chain(stack).filter_map(|w| crate::app::Win::of(w, cx)).collect();
    order.iter().copied().find(|h| h.read_with(cx, |w, _| w.frame != crate::quick_note::Frame::Quick).unwrap_or(false)).or_else(|| order.first().copied())
}

/// Quiet's window forward (the tray's icon clicked, the program started again): the one in front,
/// else a new main window.
pub(crate) fn show_app(cx: &mut App) {
    let Some(w) = front_window(cx) else { return crate::open_main_window(crate::devtools::scripted(), None, cx) };
    let _ = w.update(cx, |_, window, cx| bring_forward(window, cx));
}

/// A file just opened (`open_paths`), as an id: the tab already showing it comes forward, in
/// whichever window, that window in front; else it opens where `to` says, from `here`.
fn show_opened(id: String, here: AnyWindowHandle, to: Landing, cx: &mut App) {
    let windows: Vec<crate::app::Win> = std::iter::once(here).chain(cx.windows()).filter_map(|w| crate::app::Win::of(w, cx)).collect();
    for h in windows {
        let shown = h.update(cx, |w, window, cx| {
            let Some(tab) = w.tab_showing(&id) else { return false };
            w.activate_tab(tab, window, cx);
            w.focus_page(window, cx);
            bring_forward(window, cx);
            true
        });
        if shown.unwrap_or(false) { return }
    }
    let Some(h) = crate::app::Win::of(here, cx) else { return };
    let _ = h.update(cx, |w, window, cx| match to {
        Landing::Tab => { w.open_in(&id, crate::shell::OpenIn::Tab, window, cx); bring_forward(window, cx); }
        Landing::Here => { if w.open_in(&id, crate::shell::OpenIn::Here, window, cx) { w.focus_page(window, cx); } bring_forward(window, cx); }
        Landing::Window => cx.defer(move |cx| { let opener = main_opener(here, cx); crate::app::quick_note::open_document(Some(id), opener, cx) }),
    });
}

/// What a window opened for a file from outside takes its size and sidebar from: `here` if it is a
/// main window, else the main window in front (a file's own window lends none), so each such window
/// opens alike.
fn main_opener(here: AnyWindowHandle, cx: &mut App) -> Option<crate::quick_note::Opener> {
    let stack = cx.window_stack().unwrap_or_else(|| cx.windows());
    std::iter::once(here).chain(stack).filter_map(|w| crate::app::Win::of(w, cx)).collect::<Vec<_>>().into_iter()
        .find_map(|h| h.update(cx, |w, window, _| w.opener(window)).ok().flatten())
}
