//! The window's shared words: what the main pane shows, the save state, a row's menu, a drop to
//! import, and the commands (GPUI actions) a feature sends the window instead of calling it. At the
//! bottom of the app, beside `l10n` and `prefs`: the features use these, `app` acts on them.
use gpui::{actions, Anchor, AnyWindowHandle, App, Pixels, Point};

actions!(workspace, [NewDoc, OpenFile, OpenFolder, ImportDoc, ImportFolder, ImportFromApps, ToggleSidebar, RevealInSidebar, FocusSearch, FindInDoc, ReplaceInDoc, OpenSettings, OpenAbout, CheckForUpdates, CloseWindow, Quit,
    HideApp, HideOthers, ShowAll, Minimize, Zoom, ToggleFullScreen, ToggleDarkMode]);
// 前往 › 后退 / 前进 / 上层文件夹 (`nav_history`), 放大 / 缩小 / 实际大小 (`zoom`), 编辑 / 阅读 and the
// 快捷键 drawer (`modes`): pages and boards bind them in their own key contexts too.
actions!(nav_history, [GoBack, GoForward, GoUp]);
// 前往 › 今天 / 前一篇日记 / 后一篇日记, of an Obsidian vault with daily notes (`app::session::create`).
actions!(daily, [GoToday, GoPrevDay, GoNextDay]);
// 前往 › 关系图, 当前笔记的关系图, of an Obsidian vault (`graph`).
actions!(graph, [OpenGraph, OpenLocalGraph]);
actions!(workspace, [ZoomInText, ZoomOutText, ResetTextZoom, EditMode, ReadMode, ToggleShortcuts]);
// 复制路径 / 复制相对路径 of the page in front (`copy_path`).
actions!(workspace, [CopyPath, CopyRelativePath]);
/// ⌥⇧⌘C / ⌥⇧⌘R (bound in `app`): ⌥⌘C is 代码块 in documents and 复制样式 on boards.
/// On PCs Shift+Alt+C / Shift+Alt+R, as VS Code's Windows Copy Path (`shortcuts::pc_binding`;
/// never Ctrl+Alt, which Windows reads as AltGr).
pub const COPY_PATH_KEYS: [&str; 2] = ["cmd-alt-shift-c", "cmd-alt-shift-r"];
// A confirmation dialog's keys, in its own key context: ↩ is the action button, Esc 取消.
actions!(confirm, [ConfirmOk, ConfirmCancel]);

#[derive(Clone, Debug, PartialEq)]
pub enum SaveStatus {
    /// Freshly opened, nothing saved this session: show the modification time.
    Idle,
    Saved,
    Saving,
    Failed(String),
}

/// Right-click / "…" menu on a sidebar row.
#[derive(Clone, Debug)]
pub struct RowMenu {
    pub id: String,
    pub pos: Point<Pixels>,
    /// Which corner of the menu sits at `pos`.
    pub corner: Anchor,
    /// 下载 submenu open.
    pub sub: bool,
    /// The 批量操作 menu for the checked rows.
    pub batch: bool,
    /// The "…" button it hangs from (`design::hang`), by its bounds' slot; None: a right-click, at the pointer.
    pub from: Option<String>,
}

/// What the main pane shows: the open document, a folder's page, 回收站 or 设置.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Doc,
    /// No page picked (a start, what was open went away): the default folder's page
    /// (`Workspace::default_folder`), or the empty state when no folder is open.
    Default,
    Folder,
    Trash,
    Settings,
    /// The graph of an Obsidian vault (`graph`).
    Graph,
}

/// What a feature's entity asks the window it is drawn in (`Workspace::ask`): the window's own
/// vocabulary, so the feature holds its state and never reaches into the window. A dialog over the
/// window goes with whatever it asks (`Workspace::layer`): `Close` when it asks nothing else.
#[derive(Clone, Debug)]
pub enum Ask {
    /// The layer asking is done: the window lets it go.
    Close,
    /// Open this page in the tab in front.
    Open(String),
    /// Open this page with this comment thread picked in its column.
    ShowComment { doc: String, thread: String },
    /// 移出未被引用的文件 of the folder at this path: its confirm, for these files (name, bytes).
    RemoveUnused(std::path::PathBuf, Vec<(String, u64)>),
    /// 锁定 (`on`) or 解锁 this page or folder row.
    SetLocked { id: String, on: bool },
    /// Run `then` once the open page's edits are on disk (`Workspace::save_before`), and the
    /// library has loaded when `loaded` — a change to the library a feature makes, the files it
    /// writes kept from then on for 撤销 under `track` (`Changed::remember`); what it changed,
    /// the window then follows.
    WhenSaved { loaded: bool, track: &'static str, then: Then },
}

/// A feature's change to the library, for later (`Ask::WhenSaved`): what it changed.
#[derive(Clone)]
pub struct Then(pub std::rc::Rc<dyn Fn(&mut gpui::Window, &mut App) -> Changed>);
impl std::fmt::Debug for Then { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("Then") } }

/// What a feature changed in the library, for the window to follow (`Ask::WhenSaved`).
#[derive(Clone, Debug, Default)]
pub struct Changed {
    /// The files it wrote since `Ask::WhenSaved` are kept for 撤销.
    pub remember: bool,
    /// The library is listed again (its rows changed).
    pub list: bool,
    /// A folder to unfold, then a page to show in the sidebar and open.
    pub expand: Option<String>,
    pub open: Option<String>,
    /// `open` was just made: search and 文档信息 close, and a page takes the keyboard.
    pub made: bool,
}


/// How the window takes an `Ask` sent by `ask`, set once at the start (`app`).
static ASKER: std::sync::OnceLock<fn(AnyWindowHandle, Ask, &mut App)> = std::sync::OnceLock::new();
pub fn set_asker(f: fn(AnyWindowHandle, Ask, &mut App)) { let _ = ASKER.set(f); }

/// `ask` the window `window` from a feature that is no entity of its own (a menu row, a toast's
/// button): once the update under way is done, as the window may be the one updating.
pub fn ask(window: AnyWindowHandle, ask: Ask, cx: &mut App) {
    if let Some(f) = ASKER.get().copied() { cx.defer(move |cx| f(window, ask, cx)) }
}

/// What a sidebar drop would import: files and folders from the Finder.
#[derive(Clone, Debug)]
pub enum DropImport { Files(Vec<std::path::PathBuf>) }

/// Where a page asked for goes (`Workspace::open_in`): a plain click's, a held key's, a menu item's.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum OpenIn {
    /// The tab in front; a pinned one keeps its page, and this one opens in a new tab beside it
    /// (Obsidian's way).
    #[default]
    Here,
    /// 在新标签页中打开: a new tab, brought forward.
    Tab,
    /// ⌘-click (Ctrl-click on Windows and Linux) or a middle click: a new tab left behind, as a
    /// browser does.
    Behind,
    /// 在右侧打开: a new pane to the right.
    Side,
    /// 在新窗口中打开.
    Window,
}

impl OpenIn {
    /// A click with these keys held: ⌘ (Ctrl on Windows and Linux), a tab behind.
    pub fn click(m: &gpui::Modifiers, cx: &gpui::App) -> Self { Self::held(m.secondary(cx)) }
    pub fn held(secondary: bool) -> Self { if secondary { OpenIn::Behind } else { OpenIn::Here } }
}
