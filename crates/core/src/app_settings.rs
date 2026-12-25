//! This computer's Quiet: where its 应用级设置 are kept (`settings_dir`), which library a run opens
//! (`legacy_dir`, `active_dir`, `library.json`), and the settings' own shapes (`Settings`, a top-level
//! folder's `FolderLook`, `PageWidth`). Below the library's store, which reads and writes them
//! (`store` re-exports these and keeps its `Store::…` names), so what needs only these (the
//! interface's preferences) doesn't reach the whole store.
use crate::app_dirs::{library_key, local_base};
use crate::disk::{reread, write_atomic};
use crate::vfs::PathExt as _;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Three page widths: 默认 (820px column), 较宽 (1020px), 全宽.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PageWidth {
    #[default]
    Standard,
    Wide,
    Full,
}

impl PageWidth {
    /// Max width of the content column; `None` fills the page.
    pub fn max(self) -> Option<f32> {
        match self {
            PageWidth::Standard => Some(820.),
            PageWidth::Wide => Some(1020.),
            PageWidth::Full => None,
        }
    }
}

/// A top-level folder's own look (W21): its document theme and font, its themes
/// folder beside them. A field left out falls back to the top-level folder's
/// preferences of builds before top-level folders, then to the built-in default. Kept
/// behind `Store::look_at` so FORMAT 5 can store it per device.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FolderLook {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feishu: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc_family: Option<String>,
    /// 正文字号 ("" is the theme's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc_size: Option<String>,
}

/// A folder's own sort (文件夹级排序): the same field keys and direction keys as
/// `page_sort` / `page_sort_dir` ("title", "modified" …, "asc" / "desc"). A value this
/// build does not know is read as absent rather than guessed (`folder_page::parse_folder_sorts`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderSort {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
}

/// Window-level UI state: `.quiet/settings.json`, except the window sizes,
/// which belong to this computer.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Settings {
    /// The top-level folder's look (`Store::look_at`), kept through other writes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<FolderLook>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quick_note_size: Option<[f32; 2]>,
    /// A document's own window (a Markdown file opened from the Finder or Explorer) last resized
    /// to (#572); `None`: the main window's size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_window_size: Option<[f32; 2]>,
    /// Dragged sidebar width; `None` is the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar_width: Option<f32>,
    /// 隐藏引用列表's 不再提示.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refs_hide_no_ask: bool,
    /// Folder pages: list instead of grid, and the sort order ("visited" …); `home_*` on disk.
    #[serde(default, rename = "home_list", skip_serializing_if = "std::ops::Not::not")]
    pub page_list: bool,
    /// Before 0.2.11 a phone kept its own 宫格/列表; read once into `page_list` (a phone's list
    /// counts when the wide layout never asked for one) and written back false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub page_phone_list: bool,
    /// The list's time columns turned off (显示 › 列: "modified", "created", "visited"); 标题 always shows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub page_hidden_cols: Vec<String>,
    #[serde(default, rename = "home_sort", skip_serializing_if = "Option::is_none")]
    pub page_sort: Option<String>,
    /// 升序 / 降序 for `page_sort`; absent in settings from before it existed.
    #[serde(default, rename = "home_sort_dir", skip_serializing_if = "Option::is_none")]
    pub page_sort_dir: Option<String>,
    /// 文件夹优先: folders above files, each group in the order chosen. Never set: on (Windows'
    /// way); a library that turned it off says so and stays off. A key of its own since 0.2.11:
    /// up to 0.2.9 every write put `home_folders_first: false` here whether asked or not, which
    /// 0.2.10 then read as turned off (folders and files mixed for everyone who updated), so
    /// that key is no longer read.
    #[serde(default, rename = "folders_first", skip_serializing_if = "Option::is_none")]
    pub page_folders_first: Option<bool>,
    #[serde(default)]
    pub page_new_first: bool,
    #[serde(default, rename = "home_manual_initialized")]
    pub manual_initialized: bool,
    /// 文件夹级排序: a folder's own 排序方式和方向, by folder id; a folder set here — and
    /// everything in it — sorts by this, and one not set here follows its nearest set
    /// parent, else the global `page_sort`. Kept through writes of the other fields, and
    /// an id no folder has is left as it is and simply not used.
    #[serde(default, rename = "folder_sorts", skip_serializing_if = "HashMap::is_empty")]
    pub folder_sorts: HashMap<String, FolderSort>,
    /// Main window size, remembered like the quick note window's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_size: Option<[f32; 2]>,
    /// Main window position and the display it was on, so reopening returns
    /// to the same spot. The origin is in that display's top-left coordinates,
    /// and the display is named by its UUID — the one identifier that survives
    /// a restart; a display that is gone makes the window re-centre.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_origin: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_display: Option<String>,
    /// The main window was maximized when it closed (Windows, Linux): it opens
    /// so again, `window_size` / `window_origin` being where it restores to.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub window_maximized: bool,
    /// 阅读位置: the list offset each document was left at, so switching back
    /// returns to the same place. Kept out of `index.json`: it is window
    /// state, not document metadata.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub scroll_top: HashMap<String, [f32; 2]>,
    /// 版本历史: snapshots kept per document (1–30). None is the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_limit: Option<u32>,
    /// 保存本机历史版本 off (#611): no snapshot is written under `.quiet/history/` any more; those there stay
    /// until cleared. The cloud's history is its own. None is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_history: Option<bool>,
    /// 回收站's 自动删除: days a deleted page waits (1–`TRASH_DAYS`). None is `TRASH_DAYS`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trash_days: Option<u32>,
    /// 图片存放位置 (#833): new pictures and attachments go beside their page, in its own folder
    /// (`<name>.assets/`, store/doc_assets.rs); `Some(false)`: in the top-level folder's `.assets/`, as
    /// before. None is beside.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets_beside: Option<bool>,
    /// The main window's tabs and split panes, as the app writes them (`src/tabs.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tabs: Option<serde_json::Value>,
    /// The main window's sidebar as it was left: the folders open in it, the top-level folders and
    /// sections folded (`src/restore.rs`). `None`: never written, a first launch opens as it always has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar_tree: Option<serde_json::Value>,
    /// Where the caret was left in each page, the most recent first (`src/restore.rs`): the document
    /// id, then the anchor's and the head's selectable stop and offset in it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub carets: Vec<(String, [u32; 4])>,
}

/// The default library's folder, in the user's Documents (`Store::default_in`).
pub const DEFAULT_NAME: &str = "Quiet Notes";
/// What builds before 2026-11-26 named it; a library by that name stays the default.
pub const OLD_DEFAULT_NAME: &str = "Quiet.md";

/// `library.json`: where the library is when it isn't the default.
#[derive(Serialize, Deserialize)]
pub(crate) struct Location { pub(crate) path: PathBuf }

/// The web build in an agent's panel: where its server shows Quiet's preferences (read only).
#[cfg(target_family = "wasm")]
static WEB_SETTINGS: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// What `settings_dir` takes over from the library's local file the first time: the windows'
/// places (that file, `store::Local`, holds more, read there).
#[derive(Default, Deserialize)]
struct Local {
    #[serde(default)]
    quick_note_size: Option<[f32; 2]>,
    #[serde(default)]
    window_size: Option<[f32; 2]>,
    #[serde(default)]
    window_origin: Option<[f32; 2]>,
    #[serde(default)]
    window_display: Option<String>,
}

fn local_file_for(root: &Path, key: &str) -> PathBuf { local_base(root).join("libraries").join(format!("{key}.json")) }

/// The top-level folder being worked in (`Store::active_dir`).
pub fn active_dir() -> PathBuf {
    crate::library_paths::active().unwrap_or_else(legacy_dir)
}

#[cfg(target_family = "wasm")]
pub fn set_web_settings_dir(d: PathBuf) { *WEB_SETTINGS.write().unwrap() = Some(d); }

/// The one library of builds before top-level folders (`Store::legacy_dir`).
pub fn legacy_dir() -> PathBuf {
    std::env::var_os("QUIET_MD_HOME").map(PathBuf::from)
        .unwrap_or_else(|| chosen(crate::vfs::read(location_file()).ok().and_then(|b| serde_json::from_slice::<Location>(&b).ok()).map(|l| crate::paths::rehome(l.path)), default_dir))
}

pub fn chosen(remembered: Option<PathBuf>, default: impl FnOnce() -> PathBuf) -> PathBuf {
    remembered.filter(|p| p.fs_is_absolute()).unwrap_or_else(default)
}

pub fn default_dir() -> PathBuf {
    // The web build's library lives in memory (vfs).
    if cfg!(target_family = "wasm") { return PathBuf::from("/").join(DEFAULT_NAME) }
    default_in(&documents())
}

pub fn documents() -> PathBuf { dirs::document_dir().or_else(|| dirs::home_dir().map(|h| h.join("Documents"))).unwrap_or_else(|| PathBuf::from(".")) }

pub fn default_in(docs: &Path) -> PathBuf {
    let old = docs.join(OLD_DEFAULT_NAME);
    if old.fs_is_dir() { old } else { docs.join(DEFAULT_NAME) }
}

/// 应用级设置, this computer's (`Store::settings_dir`); the first run after top-level folders copies them
/// from the library that held them.
pub fn settings_dir() -> PathBuf {
    let legacy = || { let root = legacy_dir(); if crate::library_paths::flat_at(&root) { root } else { crate::library_paths::quiet_dir(&root) } };
    #[cfg(target_family = "wasm")]
    if let Some(d) = WEB_SETTINGS.read().unwrap().clone() { return d }
    if std::env::var_os("QUIET_MD_HOME").is_some() || cfg!(target_family = "wasm") {
        let d = legacy();
        let _ = crate::vfs::create_dir_all(&d);
        return d;
    }
    let d = crate::app_dirs::data_local().unwrap_or_else(crate::vfs::temp_dir).join("quiet-md").join("settings");
    if !d.fs_is_dir() { take_over(&legacy(), &d, &legacy_dir()); }
    d
}

/// The first run after top-level folders: this computer's settings `d` copied from `from`, where
/// the library `legacy` kept them, with the windows' places from what this computer kept about it.
fn take_over(from: &Path, d: &Path, legacy: &Path) {
    let _ = crate::vfs::create_dir_all(d);
    for name in ["preferences.json", "shortcuts.json", "emoji.json", "settings.json"] {
        if from.join(name).fs_is_file() { let _ = crate::vfs::copy(from.join(name), d.join(name)); }
    }
    if let Ok(rd) = crate::vfs::read_dir(from.join("themes")) {
        let _ = crate::vfs::create_dir_all(d.join("themes"));
        for e in rd.flatten() { if e.path().fs_is_file() { let _ = crate::vfs::copy(e.path(), d.join("themes").join(e.file_name())); } }
    }
    // The window's place was this computer's state about that library.
    let local: Local = reread(&local_file_for(legacy, &library_key(legacy))).unwrap_or_default();
    let mut s: Settings = reread(&d.join("settings.json")).unwrap_or_default();
    (s.window_size, s.window_origin, s.window_display, s.quick_note_size) = (local.window_size, local.window_origin, local.window_display, local.quick_note_size.or(s.quick_note_size));
    if let Ok(b) = serde_json::to_vec_pretty(&s) { let _ = write_atomic(&d.join("settings.json"), &b); }
}

/// The pointer to a library outside Documents (`Store::location_file`).
pub fn location_file() -> PathBuf {
    crate::app_dirs::data_local().unwrap_or_else(crate::vfs::temp_dir).join("quiet-md").join("library.json")
}

/// Top-level folder `root`'s own themes folder (`Store::themes_dir_of`).
pub fn themes_dir_of(root: &Path) -> PathBuf { if crate::library_paths::flat_at(root) { root.join("themes") } else { crate::library_paths::quiet_dir(root).join("themes") } }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library_paths::INTERNAL;

    fn scratch(what: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("quiet-app-settings-{what}-{}-{}", std::process::id(), crate::time::now()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The first run after top-level folders: the old settings folder's files (a flat library's,
    /// kept beside its documents) come over as they were, themes too, and the windows' places
    /// from this computer's file about that library; settings.json keeps what else it said.
    #[test]
    fn takes_over_the_old_settings_folder() {
        let lib = scratch("old");
        std::fs::create_dir_all(lib.join("docs")).unwrap();
        std::fs::write(lib.join("index.json"), "{}").unwrap();
        assert!(crate::library_paths::flat_at(&lib));
        std::fs::write(lib.join("preferences.json"), r#"{"theme":"craft"}"#).unwrap();
        std::fs::write(lib.join("shortcuts.json"), r#"{"bold":"cmd-b"}"#).unwrap();
        std::fs::write(lib.join("settings.json"), r#"{"sidebar_width":250.0,"quick_note_size":[300.0,200.0]}"#).unwrap();
        std::fs::create_dir_all(lib.join("themes")).unwrap();
        std::fs::write(lib.join("themes").join("dusk.json"), "{}").unwrap();
        let local = local_file_for(&lib, &library_key(&lib));
        std::fs::create_dir_all(local.parent().unwrap()).unwrap();
        std::fs::write(&local, r#"{"window_size":[1200.0,800.0],"window_origin":[10.0,20.0],"window_display":"A"}"#).unwrap();
        let d = scratch("new").join("settings");
        take_over(&lib, &d, &lib);
        for f in ["preferences.json", "shortcuts.json"] { assert_eq!(std::fs::read(d.join(f)).unwrap(), std::fs::read(lib.join(f)).unwrap(), "{f}"); }
        assert!(d.join("themes").join("dusk.json").is_file());
        assert!(!d.join("emoji.json").exists());
        let s: Settings = reread(&d.join("settings.json")).unwrap();
        assert_eq!((s.sidebar_width, s.window_size, s.window_origin, s.window_display.as_deref(), s.quick_note_size), (Some(250.), Some([1200., 800.]), Some([10., 20.]), Some("A"), Some([300., 200.])));
        let _ = std::fs::remove_file(local);
    }

    #[test]
    fn chosen_and_default() {
        let docs = scratch("docs");
        assert_eq!(default_in(&docs), docs.join(DEFAULT_NAME));
        std::fs::create_dir_all(docs.join(OLD_DEFAULT_NAME)).unwrap();
        assert_eq!(default_in(&docs), docs.join(OLD_DEFAULT_NAME));
        assert_eq!(chosen(Some(PathBuf::from("relative")), || docs.clone()), docs);
        assert_eq!(chosen(Some(docs.join("x")), PathBuf::new), docs.join("x"));
        let flat = scratch("flat");
        assert_eq!(themes_dir_of(&flat), flat.join(INTERNAL).join("themes"));
    }
}
