//! Preferences (`.quiet/preferences.json` in the library, the look in the top-level folder in front):
//! the data, reading and writing it, and the switches read on every key and frame. The bottom of
//! the app: what they change in the window is `settings::effects`, the page that sets them `settings`.

use fdl_core::vfs::PathExt as _;
use crate::l10n::{Lang, translate};
use serde::{Deserialize, Serialize};
use fdl_core::board::app_state::{AppState, BoxSelectionMode, InputDevice, STATS_ELEMENT_PROPERTIES, STATS_GENERAL};
use std::path::{Path, PathBuf};
use fdl_core::app_settings::{FolderLook, PageWidth};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::RwLock;

static FEISHU: AtomicBool = AtomicBool::new(false);
static MOTION_HIGH: AtomicBool = AtomicBool::new(false);
static SMOOTH_CARET: AtomicBool = AtomicBool::new(false);
static DAY_STREAM: AtomicBool = AtomicBool::new(true);
static LINT_ON_SAVE: AtomicBool = AtomicBool::new(true);
static LINT_WITHOUT_LINTER: AtomicBool = AtomicBool::new(false);
static LINT_OFF: RwLock<Vec<String>> = RwLock::new(vec![]);
static TYPEWRITER: AtomicBool = AtomicBool::new(false);
static DOC_INFO: AtomicBool = AtomicBool::new(false);
static DOC_PROPS: AtomicBool = AtomicBool::new(false);
static PARAGRAPH_FOCUS: AtomicBool = AtomicBool::new(false);
static INSERT_TILES: AtomicBool = AtomicBool::new(false);
static TITLE_MODE: AtomicU8 = AtomicU8::new(0);
static PAGE_WIDTH: AtomicU8 = AtomicU8::new(0);
static PREFS: RwLock<Option<Preferences>> = RwLock::new(None);

/// The active document theme draws blocks the 飞书 way (else Craft's).
pub fn feishu() -> bool {
    #[cfg(test)]
    if let Some(f) = TEST_BASE.with(|b| b.get()) { return f }
    FEISHU.load(Ordering::Relaxed)
}
// Tests: this thread's base, while `themes::with_style` draws with a style.
#[cfg(test)]
thread_local! { pub(crate) static TEST_BASE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) }; }
pub(crate) fn set_base(feishu: bool) { FEISHU.store(feishu, Ordering::Relaxed); }
/// 界面语言, in the order Settings lists them (English first, then the two Chinese).
/// 外观 › 动画 is 丰富: folding, the selection and hover animate too (else they answer at once).
pub fn motion_high() -> bool { MOTION_HIGH.load(Ordering::Relaxed) }
/// 编辑 › 平滑光标 is on, and the system doesn't ask for less motion.
/// ⌘S lints what was edited in a page of an Obsidian vault (`editor::lint`), but for the rules `lint_off`.
/// `linter`: the vault has settings of its Linter.
pub fn lint_on_save(linter: bool) -> bool {
    #[cfg(test)]
    if let Some((on, without)) = LINT_HERE.get() { return on && (linter || without) }
    LINT_ON_SAVE.load(Ordering::Relaxed) && (linter || LINT_WITHOUT_LINTER.load(Ordering::Relaxed))
}
// Tests: this thread's, and in a vault without a Linter.
#[cfg(test)]
thread_local! { static LINT_HERE: std::cell::Cell<Option<(bool, bool)>> = const { std::cell::Cell::new(None) }; }
#[cfg(test)]
pub fn set_lint_on_save(on: bool, without_linter: bool) { LINT_HERE.set(Some((on, without_linter))); }
pub fn lint_off() -> Vec<String> { LINT_OFF.read().unwrap_or_else(|e| e.into_inner()).clone() }
pub fn day_stream() -> bool {
    #[cfg(test)]
    if let Some(on) = DAY_STREAM_HERE.get() { return on }
    DAY_STREAM.load(Ordering::Relaxed)
}
// (a test's own, on its thread: others run beside it)
#[cfg(test)]
thread_local! { static DAY_STREAM_HERE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) }; }
#[cfg(test)]
pub fn set_day_stream(on: bool) { DAY_STREAM_HERE.set(Some(on)); }
pub fn smooth_caret() -> bool { SMOOTH_CARET.load(Ordering::Relaxed) && !crate::reduce_motion::on() }
/// 打字机模式 is on (typewriter.rs).
pub fn typewriter() -> bool { TYPEWRITER.load(Ordering::Relaxed) }
/// 外观 › 标题 (#558): 0 the theme's size, 1 small, 2 hidden (`Preferences::title_size`).
pub fn title_mode() -> u8 { TITLE_MODE.load(Ordering::Relaxed) }
pub(crate) fn title_mode_of(pref: &str) -> u8 { match pref { "small" => 1, "hidden" => 2, _ => 0 } }
/// 外观 › 默认页宽 (#585, #604): the width of a document that hasn't picked its own in 「…」.
pub fn page_width() -> PageWidth { [PageWidth::Standard, PageWidth::Wide, PageWidth::Full][PAGE_WIDTH.load(Ordering::Relaxed) as usize % 3] }
pub(crate) fn page_width_of(pref: &str) -> u8 { match pref { "wide" => 1, "full" => 2, _ => 0 } }
/// 外观 › 文档信息: the row under a title with when it was made and last changed (`editor/reading.rs`).
pub fn doc_info() -> bool { DOC_INFO.load(Ordering::Relaxed) }
/// 外观 › 文档属性: a document shows its properties (front matter) under the title (editor/props.rs).
pub fn doc_props() -> bool { DOC_PROPS.load(Ordering::Relaxed) }
/// 段落聚焦 is on (typewriter.rs).
pub fn paragraph_focus() -> bool { PARAGRAPH_FOCUS.load(Ordering::Relaxed) }
/// 编辑 › 插入菜单样式 › 平铺: the menus that list the blocks to insert (「/」, the "+" left of a
/// block and 在下方添加) lay every block out in columns by kind (`menus::TILES`) rather than a list.
pub fn insert_tiles() -> bool { INSERT_TILES.load(Ordering::Relaxed) }

/// Browsers 打开链接 can offer, by the name `open -a` takes. Only the ones
/// this Mac actually has are listed; anything else is the system default.
const BROWSERS: [&str; 8] = ["Safari", "Google Chrome", "Microsoft Edge", "Firefox", "Arc", "Brave Browser", "Vivaldi", "Opera"];

/// At most this many besides 系统默认, so the row stays one line.
const BROWSERS_SHOWN: usize = 3;

/// The browsers installed here, in [`BROWSERS`] order (empty off macOS).
pub fn browsers() -> Vec<&'static str> {
    if !cfg!(target_os = "macos") {
        return vec![];
    }
    let user = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Applications"));
    BROWSERS
        .into_iter()
        .filter(|name| {
            let app = format!("{name}.app");
            Path::new("/Applications").join(&app).fs_exists() || user.as_ref().is_some_and(|u| u.join(&app).fs_exists())
        })
        .take(BROWSERS_SHOWN)
        .collect()
}

/// The browser a 打开链接 segment stands for (`0`: the system default, "").
pub fn browser_at(i: usize) -> String {
    i.checked_sub(1).and_then(|i| browsers().get(i).copied()).unwrap_or_default().to_string()
}
/// Whether ⌘N should make a Markdown file: the preferred 快捷新建 type; when
/// none is fixed, Markdown in a folder where it is at home (an Obsidian vault,
/// mostly `.md` files), else the last type created from the 新建 menu.
pub fn quick_new_markdown_in(markdown_folder: bool) -> bool { quick_new_markdown(&prefs(), markdown_folder) }

fn quick_new_markdown(p: &Preferences, markdown_folder: bool) -> bool {
    match p.new_default.as_str() { "markdown" => true, "doc" => false, _ => markdown_folder || p.last_new == "markdown" }
}

/// The board's preferences (`board::prefs`: what they are and when they are read and written).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoardPrefs {
    /// Off by default (the user's call, board-parity.md §六).
    pub show_hints: bool,
    /// `boxSelectionMode`: "contain" or "overlap".
    pub box_selection: String,
    /// `inputDevice`: "auto", "trackpad" or "mouse".
    pub input_device: String,
    pub zen_mode: bool,
    pub stats: bool,
    /// `stats.panels` (`STATS_PANELS` bits).
    pub stats_panels: u8,
    pub snap_to_objects: bool,
    /// `bindingPreference == "enabled"`.
    pub arrow_binding: bool,
    pub midpoint_snapping: bool,
}

impl Default for BoardPrefs {
    fn default() -> Self { BoardPrefs::of(&AppState::default()) }
}

impl BoardPrefs {
    /// What `a` has of them.
    pub fn of(a: &AppState) -> BoardPrefs {
        BoardPrefs {
            show_hints: a.show_hints, box_selection: a.box_selection_mode.as_str().into(), input_device: a.input_device.as_str().into(),
            zen_mode: a.zen_mode_enabled, stats: a.stats.open, stats_panels: a.stats.panels, snap_to_objects: a.objects_snap_mode_enabled,
            arrow_binding: a.binding_preference, midpoint_snapping: a.is_midpoint_snapping_enabled,
        }
    }

    /// Gives them to a board's app state (after its file's grid: snapping to
    /// objects and the grid exclude each other, the file's grid wins).
    pub fn apply(&self, a: &mut AppState) {
        a.show_hints = self.show_hints;
        a.box_selection_mode = BoxSelectionMode::parse(&self.box_selection).unwrap_or(BoxSelectionMode::Contain);
        a.input_device = InputDevice::parse(&self.input_device).unwrap_or(InputDevice::Auto);
        a.zen_mode_enabled = self.zen_mode;
        a.stats.open = self.stats;
        a.stats.panels = self.stats_panels & (STATS_GENERAL | STATS_ELEMENT_PROPERTIES);
        a.objects_snap_mode_enabled = self.snap_to_objects && !a.grid_mode_enabled;
        a.binding_preference = self.arrow_binding;
        a.is_binding_enabled = self.arrow_binding;
        a.is_midpoint_snapping_enabled = self.midpoint_snapping;
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Document theme id (themes.rs); empty in files from before themes, see `feishu`.
    pub theme: String,
    /// The old two-way switch, still written so older builds keep the base style.
    pub feishu: bool,
    /// Still written (true unless Chinese) so older builds show English for a language they lack.
    pub english: bool,
    /// `Lang::code`; empty in files from before it, where `english` decides.
    #[serde(default)]
    pub language: String,
    /// Fetch `http(s)` images referenced by documents.
    pub remote_images: bool,
    /// Older builds' 快速新建笔记 switch. Read once: off clears that shortcut's key instead
    /// (`shortcuts::init`), and it is written back on; a cleared key is off now.
    pub quick_hotkey: bool,
    /// Look for a new version now and then (update.rs). Off until turned on: the update channel is
    /// upstream's, whose version would replace this fork's build.
    pub auto_update: bool,
    /// 匿名使用统计 (usage.rs; the `quiet` command line tool's crates/cli/src/usage.rs reads it too):
    /// its own switch, on in a new install. None only in a file from before it stood alone (#771),
    /// where it followed 自动检查更新 until touched: `load` fixes it once to that and writes it back.
    /// Missing reads None (the field's own default), not the new install's Some(true).
    #[serde(default)]
    pub usage_stats: Option<bool>,
    /// 发送崩溃报告 (crash.rs): on by default, missing from older files means on (the struct's
    /// `serde(default)`; a field-level one would read false). Off sends nothing; the records stay.
    pub crash_reports: bool,
    /// Light or dark look: "light", "dark", or empty to follow the system.
    pub appearance: String,
    /// The last version that opened this library (changelog.rs).
    pub seen_version: String,
    /// The last version whose ready package a toast offered (update.rs): once per version.
    pub update_offered: String,
    /// 关闭窗口后在系统托盘中继续运行 (Windows, Linux; tray.rs).
    pub close_to_tray: bool,
    /// The notice that Quiet went on running in the tray was shown (once).
    pub tray_hinted: bool,
    /// 动画: "high" animates folding, the selection and hover; empty keeps them instant.
    pub motion: String,
    /// 快捷新建 (⌘N) 的默认类型: "doc", "markdown", or empty to repeat the last one.
    pub new_default: String,
    /// The type last created from the 新建 menu: "doc" or "markdown" (empty before any).
    pub last_new: String,
    /// 网页搜索 engine: "baidu", "bing", "duckduckgo"; empty is Google.
    pub search_engine: String,
    /// 启动时打开: true shows the default folder's page; false returns to the
    /// document read last (#234). Named `start_home` in older files.
    #[serde(alias = "start_home")]
    pub start_folder: bool,
    /// 点击文件夹名时展开 (#736): a click on a sidebar folder's name folds or unfolds it as well as
    /// opening its page (the default since #623 was undone); off, only its chevron folds.
    pub folder_name_unfolds: bool,
    /// 总是在新标签页打开文档 (#795): a page opened with a plain click comes up in a new tab (or the
    /// tab already showing it), as a pinned tab does, instead of replacing the one in front.
    pub new_tab: bool,
    /// Last explicit outline choice. Until then respect the page's saved state.
    pub outline_pinned: Option<bool>,
    /// 打开链接: the browser a link opens in ("Safari", "Microsoft Edge"…),
    /// empty for the system default.
    pub browser: String,
    /// 外观 › 窗口背景: paint the window opaque instead of letting the desktop
    /// show through the sidebar material.
    pub opaque_window: bool,
    /// 表情样式: "" Fluent Emoji (src/emoji_style.rs), "system" the system's.
    #[serde(default)]
    pub emoji_style: String,
    /// 外观 › 文档大纲 off: no heading outline (nor its button) beside the page.
    #[serde(default)]
    pub hide_outline: bool,
    /// 外观 › 文档大纲 右侧 (#518): the outline in the right margin instead of the left.
    #[serde(default)]
    pub outline_right: bool,
    /// 你的资料 › 昵称 (`profile`): the name comments from this computer carry;
    /// empty: the cloud account's, else the system account's. Read from the old 评论署名 too.
    #[serde(default, alias = "comment_author")]
    pub profile_name: String,
    /// 你的资料 › 头像: the picture's file in the settings folder (`profile::save_avatar`); empty: none.
    #[serde(default)]
    pub profile_avatar: String,
    /// 编辑 › 评论栏: "demand" (需要时打开: a page opens with the pane folded, no marks in the
    /// margin) or empty (始终显示).
    #[serde(default)]
    pub comment_pane: String,
    /// The sidebar hidden by hand (⌘\\ or its button): new main windows open with it hidden (#510).
    #[serde(default)]
    pub sidebar_closed: bool,
    /// 外观 › 界面字号: "small" or "large"; empty is the 13pt standard.
    pub ui_font: String,
    /// 外观 › 界面字体: the family the sidebar, menus and settings are drawn in
    /// (a system family name); empty is the platform's own sans.
    pub ui_family: String,
    /// 外观 › 文档字体: the family the note's body text and headings are drawn
    /// in (a system family name); empty follows the document theme.
    pub doc_family: String,
    /// 外观 › 代码字体 (#495): the family inline code and code blocks are drawn in
    /// (a system family name); empty follows the document theme's monospace face.
    #[serde(default)]
    pub code_family: String,
    /// 外观 › 第二字体: the family a character the document or code font lacks is drawn in
    /// before the platform's own fallbacks (a system family name); empty leaves them to the platform.
    #[serde(default)]
    pub fallback_family: String,
    /// 外观 › 正文字号: "small", "large" or "xlarge"; empty follows the
    /// document theme. Headings, tables and code keep the theme's ratio (themes::doc_len).
    #[serde(default)]
    pub doc_size: String,
    /// 外观 › 行高 (#591): "compact", "loose" or a multiple of the body size ("1.7"); empty
    /// follows the document theme (themes::line_factor). Every note alike.
    #[serde(default)]
    pub line_height: String,
    /// 外观 › 段间距 (#591): "compact", "loose" or a gap in pt ("12"); empty follows the theme.
    #[serde(default)]
    pub para_gap: String,
    #[serde(default)]
    pub first_line_indent: bool,
    /// 外观 › 标题 (#558): the page title above the note, "small" (a first heading's size) or
    /// "hidden" (drawn only while the caret is in it or it is empty); empty is the theme's size.
    #[serde(default)]
    pub title_size: String,
    /// 外观 › 默认页宽: "wide" or "full"; empty is 标准. A document's own width wins.
    #[serde(default)]
    pub page_width: String,
    /// When 稍后 put off moving the library to real folders (Unix seconds; 0 never).
    pub migrate_later: u64,
    /// 查找 › `.*`: the find box takes regular expressions.
    pub find_regex: bool,
    /// 退格键回到标题: Backspace at the start of the body merges the first
    /// paragraph into the title (the default); off keeps the caret in the body.
    pub backspace_to_title: bool,
    /// 中英文之间自动加空格 (#293): typing puts a space between 汉字 and Latin
    /// letters or digits. Off by default.
    #[serde(default)]
    pub cjk_spacing: bool,
    /// 外观's font lists: 收藏 (both lists share it) and the last families
    /// picked for each, newest first.
    #[serde(default)]
    pub font_favorites: Vec<String>,
    #[serde(default)]
    pub recent_doc_fonts: Vec<String>,
    #[serde(default)]
    pub recent_ui_fonts: Vec<String>,
    #[serde(default)]
    pub recent_code_fonts: Vec<String>,
    #[serde(default)]
    pub recent_fallback_fonts: Vec<String>,
    /// 文档库 › 快速笔记保存到: the folder key quick notes go to; empty,
    /// or a top-level folder that is gone, is the first open top-level folder (2.8).
    #[serde(default, alias = "quick_note_root")]
    pub quick_note_folder: String,
    /// 文档库 › 快速笔记 › 子文件夹: folders inside that one, `/`-separated, made when missing; empty: its top.
    #[serde(default)]
    pub quick_note_path: String,
    /// 快速笔记 › 名称格式: the title a new quick note gets (`time::expand_date`); empty: untitled.
    #[serde(default)]
    pub quick_note_name: String,
    /// 网络与隐私 › 网络代理: the proxy sync, its sign-in and downloads go through (`127.0.0.1:7890`,
    /// `socks5://…`); empty follows the system's (`remote::proxy`).
    #[serde(default)]
    pub sync_proxy: String,
    #[serde(default)]
    pub picgo_endpoint: String,
    #[serde(default)]
    pub picgo_auto: bool,
    /// 快速笔记 › 关闭时删除空白笔记: a quick note closed as it was made goes to the 回收站.
    #[serde(default)]
    pub quick_note_drop_empty: bool,
    /// 打字机模式 (typewriter.rs): the caret's line stays in the middle of the page.
    pub typewriter: bool,
    /// 段落聚焦 (typewriter.rs): the paragraph being written stays clear, the others fade.
    pub paragraph_focus: bool,
    /// 插入菜单样式 (`insert_tiles`): "" the list, "tiles" every block at once in columns.
    #[serde(default)]
    pub insert_menu: String,
    /// Other apps' link schemes (`whatsapp`, `obsidian` …) opened without asking: 始终允许 in the ask
    /// (`external_link`). This computer's, never the library's, which a shared folder could carry.
    #[serde(default)]
    pub link_schemes: Vec<String>,
    /// Vim 编辑模式 (src/editor/vim.rs, from #286): the editor takes Vim's keys. Off by default.
    pub vim: bool,
    /// Vim 编辑模式 › 自动切换输入法: outside Insert the system input method steps aside
    /// (macOS, Windows). On by default (the struct's `serde(default)`).
    pub vim_ime: bool,
    /// 拼写和语法 › 输入时检查拼写 (src/spelling/): misspelled words get a red wavy line. Off until
    /// turned on (the user's call, 2026-12-12: pages full of red lines). Kept under a key of its own,
    /// `check_spelling`: 0.2.4 to 0.2.10 wrote `spell_check: true` on every save without anyone
    /// choosing it, so that key is no longer read.
    #[serde(rename = "check_spelling")]
    pub spell_check: bool,
    /// 编辑 › 划选自动作为上下文 (only in an agent's panel, agent_panel.rs): what is selected goes to
    /// the agent as context. On by default.
    pub live_context: bool,
    /// The panel has said once that the selection goes along (`live_context`).
    pub live_context_hinted: bool,
    /// 设置 › Agent › 打开文档时显示在 (`show_aside::On`): "" another screen (the default), "here" the one in
    /// use, "behind" switched in the background.
    pub agent_open_on: String,
    /// 拼写和语法 › 检查语法 (macOS): grammar issues get a green one. Off by default, as TextEdit's
    /// 同时检查语法 is.
    pub grammar_check: bool,
    /// 拼写和语法 › 语言: a dictionary as the system names it (`en_GB`), or empty: each paragraph's own.
    pub spell_lang: String,
    /// 外观 › 文档信息: the row under the title (创建时间, 最近修改), off unless turned on; each document
    /// picks its items or hides it (`store::InfoRow`). Saved as `doc_info_row`: until 0.2.5 every
    /// preferences file wrote `doc_info: true` (then the default), so that key is left unread.
    #[serde(rename = "doc_info_row")]
    pub doc_info: bool,
    /// 外观 › 文档属性: the properties panel under the title and the header's 添加属性, off unless
    /// turned on (2026-12-13). Off, a page's front matter is kept and read as before (search,
    /// 数据表, `quiet props`); only the panel is gone.
    pub doc_props: bool,
    /// 编辑 › 插入图片的默认宽度: "" a new picture keeps its own size (no wider than the page),
    /// "25", "half" (50), "75" or "fit" (100): that share of the page's width.
    pub image_width: String,
    /// 编辑 › 插入图片的对齐方式 (#606): "" a new picture is centred, "left" it sits at the left.
    pub image_align: String,
    /// 编辑 › 平滑光标 (#672): the caret slides to its new place (editor/caret_glide.rs).
    pub smooth_caret: bool,
    /// 今天的日记下面接着显示更早的日记 (`editor::days`), in an Obsidian vault.
    pub day_stream: bool,
    /// 保存时整理改过的地方 (`editor::lint`), in an Obsidian vault, and the rules of the vault's Linter not gone by here (`Rule::id`).
    pub lint_on_save: bool,
    /// The same in a vault without settings of a Linter, where nobody has said that notes are to be linted: off unless it is switched on.
    pub lint_without_linter: bool,
    pub lint_off: Vec<String>,
    /// 编辑 › 页码 (#689): printed pages and exported PDFs carry their number at the bottom.
    pub page_numbers: bool,
    /// 编辑 › 代码块自动换行 (@zhijunio on X): a new or pasted code block wraps its long lines, and a
    /// Markdown file's (the file can't say) open so; one a document keeps says for itself.
    pub code_wrap: bool,
    /// 编辑 › 代码缩进: what Tab puts in a code block, "" 4 spaces, "2" two, "tab" a tab.
    pub code_indent: String,
    /// 编辑 › Markdown 快捷输入: `# `, `- `, `> `, ```` ``` ````, `**x**` … typed turn into blocks
    /// and marks. On by default.
    pub md_shortcuts: bool,
    /// 编辑 › 自动配对括号和引号: an opening one typed brings its closing one. Off by default.
    pub auto_pair: bool,
    /// 编辑 › 智能标点: "" → “”, ' → ’, -- → —, ... → …. Off by default (Pages', Bear's).
    pub smart_punct: bool,
    /// `=` typed after a sum brings its answer (#570).
    pub calc: bool,
    /// 编辑 › 粘贴其他应用的内容: off keeps its formatting (the default), on pastes only its text,
    /// as ⌘⇧V does; copies from Quiet and pictures paste as they are either way.
    pub paste_plain: bool,
    /// Colours of one's own (`#rrggbb`, #606) picked for text, highlights and block fills,
    /// the latest first: the colour panels' 最近使用 row.
    pub custom_colors: Vec<String>,
    /// The text colour and highlight last applied, in any note (⌘⌥H and the toolbar's A put them on
    /// again); None until one is, which means a yellow highlight. Colour names or `#rrggbb`.
    pub last_colors: Option<(Option<String>, Option<String>)>,
    /// 我的配色: text colour and highlight pairs kept to put on together (⌃⌥1…8), in order.
    pub color_presets: Vec<ColorPreset>,
    /// 画板: the color pickers' top picks pinned by dragging (upstream's per-browser
    /// `appState.colorTopPicks`), by slot (`elementStroke`, `elementBackground`, `stickyNoteBackground`).
    pub board_top_picks: std::collections::BTreeMap<String, Vec<String>>,
    /// 画板 › 偏好设置 and the other switches upstream keeps per browser (`src/board/prefs.rs`).
    pub board: BoardPrefs,
}

/// The most colours of one's own the panels remember.
pub const CUSTOM_COLORS: usize = 8;

/// A colour of one's own picked: first in 最近使用, once.
pub fn remember_color(hex: &str) {
    let mut p = prefs();
    p.custom_colors.retain(|c| c != hex);
    p.custom_colors.insert(0, hex.into());
    p.custom_colors.truncate(CUSTOM_COLORS);
    let _ = save(&p);
}

/// One of 我的配色: a text colour, a highlight or both (colour names or `#rrggbb`).
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorPreset { pub text: Option<String>, pub bg: Option<String> }

/// The most of 我的配色, one shortcut each.
pub const COLOR_PRESETS: usize = 8;

/// The colours last applied (a yellow highlight before any).
pub fn last_colors() -> (Option<String>, Option<String>) {
    prefs().last_colors.unwrap_or((None, Some("light-yellow".into())))
}

/// Colours applied: ⌘⌥H's from now on, in every note. `None` leaves that half as it was.
pub fn remember_last_colors(text: Option<Option<String>>, bg: Option<Option<String>>) {
    let mut p = prefs();
    let (mut t, mut b) = p.last_colors.clone().unwrap_or((None, Some("light-yellow".into())));
    if let Some(x) = text { t = x; }
    if let Some(x) = bg { b = x; }
    if p.last_colors.as_ref() == Some(&(t.clone(), b.clone())) { return; }
    p.last_colors = Some((t, b));
    let _ = save(&p);
}

/// Keeps a pair in 我的配色, at the end; false when it's there already, empty or the row is full.
pub fn add_color_preset(c: ColorPreset) -> bool {
    let mut p = prefs();
    if (c.text.is_none() && c.bg.is_none()) || p.color_presets.contains(&c) || p.color_presets.len() >= COLOR_PRESETS { return false; }
    p.color_presets.push(c);
    save(&p).is_ok()
}

pub fn remove_color_preset(i: usize) {
    let mut p = prefs();
    if i < p.color_presets.len() { p.color_presets.remove(i); let _ = save(&p); }
}

/// A week between asks to move the library to real folders.
const MIGRATE_ASK_EVERY: u64 = 7 * 24 * 3600;
fn unix_now() -> u64 { web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

/// 稍后 on the move to real folders: remember when.
pub fn migrate_later() {
    let mut p = prefs();
    p.migrate_later = unix_now();
    let _ = save(&p);
}

/// Whether to ask about the move now: never put off, or a week since.
pub fn migrate_ask_due() -> bool { unix_now().saturating_sub(prefs().migrate_later) >= MIGRATE_ASK_EVERY }

impl Default for Preferences {
    fn default() -> Self {
        let lang = crate::l10n::system_lang();
        Preferences { theme: String::new(), feishu: true, english: lang != Lang::Zh, language: lang.code().into(), remote_images: true, quick_hotkey: true, auto_update: false, usage_stats: Some(true), crash_reports: true, appearance: String::new(), seen_version: String::new(), update_offered: String::new(), close_to_tray: true, tray_hinted: false, motion: String::new(), new_default: String::new(), last_new: String::new(), search_engine: String::new(), start_folder: false, folder_name_unfolds: true, new_tab: true, outline_pinned: None, browser: String::new(), opaque_window: false, emoji_style: String::new(), hide_outline: false, outline_right: false, profile_name: String::new(), profile_avatar: String::new(), comment_pane: String::new(), sidebar_closed: false, ui_font: String::new(), ui_family: String::new(), doc_family: String::new(), code_family: String::new(), fallback_family: String::new(), doc_size: String::new(), line_height: String::new(), para_gap: String::new(), first_line_indent: false, title_size: String::new(), page_width: String::new(), migrate_later: 0, find_regex: false, backspace_to_title: true, cjk_spacing: false, font_favorites: vec![], recent_doc_fonts: vec![], recent_ui_fonts: vec![], recent_code_fonts: vec![], recent_fallback_fonts: vec![], quick_note_folder: String::new(), quick_note_path: String::new(), quick_note_name: String::new(), quick_note_drop_empty: false, sync_proxy: String::new(), picgo_endpoint: String::new(), picgo_auto: false, typewriter: false, paragraph_focus: false, insert_menu: String::new(), link_schemes: vec![], vim: false, vim_ime: true, spell_check: false, live_context: true, live_context_hinted: false, agent_open_on: String::new(), grammar_check: false, spell_lang: String::new(), doc_info: false, doc_props: false, smooth_caret: false, day_stream: true, lint_on_save: true, lint_without_linter: false, lint_off: vec![], page_numbers: false, image_width: String::new(), image_align: String::new(), code_wrap: false, code_indent: String::new(), md_shortcuts: true, auto_pair: false, smart_punct: false, calc: false, paste_plain: false, custom_colors: vec![], last_colors: None, color_presets: vec![], board_top_picks: Default::default(), board: Default::default() }
    }
}

impl Preferences {
    /// 匿名使用统计 on: its own switch, whatever 自动检查更新 says (#771; `settle_usage_stats`).
    pub fn usage_stats(&self) -> bool { self.usage_stats.unwrap_or(true) }
    pub fn theme_id(&self) -> String {
        if !self.theme.is_empty() { self.theme.clone() } else if self.feishu { "feishu".into() } else { "craft".into() }
    }
    pub fn lang(&self) -> Lang {
        if matches!(self.language.as_str(), "zh-TW" | "zh-Hant") { return Lang::ZhTw; }
        Lang::ALL.into_iter().find(|l| l.code() == self.language).unwrap_or(if self.english { Lang::En } else { Lang::Zh })
    }
    pub fn set_lang(&mut self, lang: Lang) {
        self.language = lang.code().into();
        self.english = lang != Lang::Zh;
    }
}

fn path() -> std::path::PathBuf { fdl_core::app_settings::settings_dir().join("preferences.json") }

/// Show the interface in `lang` without saving it (first launch, before the library exists).
#[cfg(not(target_family = "wasm"))]
pub(crate) fn show_lang(lang: Lang) {
    let mut p = prefs();
    p.set_lang(lang);
    apply(p);
}

/// The preferences: this computer's (应用级), the document theme, font and
/// 正文字号 the top-level folder in front's own (W21: they go with its folder).
pub fn load() {
    *STAMP.lock().unwrap() = stamp();
    let mut p = fdl_core::vfs::read(path()).ok().and_then(|b| serde_json::from_slice::<Preferences>(&b).ok()).unwrap_or_default();
    if settle_usage_stats(&mut p) { keep_usage_stats(p.usage_stats.unwrap_or(true)); }
    if let Some(root) = look_dir() && let Some(io) = looks() {
        let look = (io.read)(&root);
        let d = Preferences::default();
        p.theme = look.theme.unwrap_or(d.theme);
        p.feishu = look.feishu.unwrap_or(d.feishu);
        p.doc_family = look.doc_family.unwrap_or(d.doc_family);
        p.doc_size = look.doc_size.unwrap_or(d.doc_size);
    }
    // Tests read the interface in English, whatever the machine's language or
    // the preferences a `QUIET_MD_HOME` holds; one that needs another language says so.
    #[cfg(test)]
    p.set_lang(Lang::En);
    apply(p);
}

/// #771: 匿名使用统计 untouched in an older file followed 自动检查更新; from now on it is its own
/// switch, fixed once to what it was then, so whoever had turned updates off stays uncounted.
fn settle_usage_stats(p: &mut Preferences) -> bool {
    if p.usage_stats.is_some() { return false }
    p.usage_stats = Some(p.auto_update);
    true
}

/// Writes the settled 匿名使用统计 into preferences.json, touching nothing else in it.
fn keep_usage_stats(on: bool) {
    let Some(mut v) = fdl_core::vfs::read(path()).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { return };
    let Some(o) = v.as_object_mut() else { return };
    o.insert("usage_stats".into(), on.into());
    if let Ok(b) = serde_json::to_vec_pretty(&v) { let _ = fdl_core::vfs::write(path(), b); }
}

/// The top-level folder whose look is in use: the one in front, when a top-level folder is open.
fn look_dir() -> Option<std::path::PathBuf> {
    let root = fdl_core::app_settings::active_dir();
    (has_folders() && looks().is_some() && fdl_core::library_paths::quiet_dir(&root).exists()).then_some(root)
}

/// A top-level folder's look read and written (`Store::{look_at, save_look_at}`): kept in the
/// library's own format, given with the folders (`set_has_folders`) so the preferences, which
/// every part of the interface reads, don't reach the whole store.
pub(crate) struct Looks {
    pub(crate) read: fn(&Path) -> FolderLook,
    pub(crate) write: fn(&Path, &FolderLook) -> anyhow::Result<()>,
}
static LOOKS: std::sync::OnceLock<Looks> = std::sync::OnceLock::new();
fn looks() -> Option<&'static Looks> { LOOKS.get() }

/// Whether any top-level folder is open (none before first launch picks one).
fn has_folders() -> bool { HAS_FOLDERS.load(Ordering::Relaxed) }
static HAS_FOLDERS: AtomicBool = AtomicBool::new(false);
pub(crate) fn set_has_folders(on: bool, looks: Looks) { let _ = LOOKS.set(looks); HAS_FOLDERS.store(on, Ordering::Relaxed); }

/// What a change of preferences does above this layer: the document theme and fonts, names sorted
/// again, the phone's shortcuts (`settings::effects`). Set before anything reads the preferences
/// (`settings::install`, first thing in `main` and in tests); `resorted` when the names' order changed.
static EFFECTS: std::sync::OnceLock<fn(&Preferences, bool)> = std::sync::OnceLock::new();
pub(crate) fn on_apply(effects: fn(&Preferences, bool)) { let _ = EFFECTS.set(effects); }

/// The preferences in use from now on: the switches read on every frame, then what they change above.
pub(crate) fn apply(p: Preferences) {
    FEISHU.store(p.feishu, Ordering::Relaxed);
    crate::l10n::set_lang(p.lang());
    // Names sort as the Finder lists them in this language (拼音 in 简体中文…).
    let resorted = fdl_core::natural::collation() != fdl_core::natural::Collation::of(p.lang().code());
    if resorted { fdl_core::natural::set_language(p.lang().code()); }
    crate::model::set_untitled(translate(crate::model::UNTITLED, p.lang()));
    MOTION_HIGH.store(p.motion == "high", Ordering::Relaxed);
    SMOOTH_CARET.store(p.smooth_caret, Ordering::Relaxed);
    DAY_STREAM.store(p.day_stream, Ordering::Relaxed);
    LINT_ON_SAVE.store(p.lint_on_save, Ordering::Relaxed);
    LINT_WITHOUT_LINTER.store(p.lint_without_linter, Ordering::Relaxed);
    *LINT_OFF.write().unwrap_or_else(|e| e.into_inner()) = p.lint_off.clone();
    TYPEWRITER.store(p.typewriter, Ordering::Relaxed);
    fdl_core::model::set_code_wrap(p.code_wrap);
    DOC_INFO.store(p.doc_info, Ordering::Relaxed);
    DOC_PROPS.store(p.doc_props, Ordering::Relaxed);
    PARAGRAPH_FOCUS.store(p.paragraph_focus, Ordering::Relaxed);
    INSERT_TILES.store(p.insert_menu == "tiles", Ordering::Relaxed);
    TITLE_MODE.store(title_mode_of(&p.title_size), Ordering::Relaxed);
    PAGE_WIDTH.store(page_width_of(&p.page_width), Ordering::Relaxed);
    VIM.store(p.vim, Ordering::Relaxed);
    VIM_IME.store(p.vim_ime, Ordering::Relaxed);
    SPELL_CHECK.store(p.spell_check, Ordering::Relaxed);
    GRAMMAR_CHECK.store(p.grammar_check, Ordering::Relaxed);
    *SPELL_LANG.write().unwrap_or_else(|e| e.into_inner()) = p.spell_lang.clone();
    if let Some(effects) = EFFECTS.get() { effects(&p, resorted) }
    *PREFS.write().unwrap() = Some(p);
}

/// The current preferences (loaded on first use).
static VIM: AtomicBool = AtomicBool::new(false);
static VIM_IME: AtomicBool = AtomicBool::new(true);
/// Vim 编辑模式 is on (read on every key and frame, so not through `prefs()`).
pub fn vim() -> bool { VIM.load(Ordering::Relaxed) }
/// Vim 编辑模式 › 自动切换输入法.
pub fn vim_ime() -> bool { VIM_IME.load(Ordering::Relaxed) }
static SPELL_CHECK: AtomicBool = AtomicBool::new(true);
static GRAMMAR_CHECK: AtomicBool = AtomicBool::new(false);
static SPELL_LANG: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());
/// 输入时检查拼写 (read on every frame and from the checking thread, so not through `prefs()`).
pub fn spell_check() -> bool { SPELL_CHECK.load(Ordering::Relaxed) }
/// 检查语法.
pub fn grammar_check() -> bool { GRAMMAR_CHECK.load(Ordering::Relaxed) }
/// 拼写和语法 › 语言: empty for each paragraph's own.
pub fn spell_lang() -> String { SPELL_LANG.read().unwrap_or_else(|e| e.into_inner()).clone() }

pub fn prefs() -> Preferences {
    if PREFS.read().unwrap().is_none() { load(); }
    PREFS.read().unwrap().clone().unwrap_or_default()
}

/// The preferences changed here (`set`): what they were and are. The window side
/// (`app::settings::prefs_changed`, observing it) brings the app and every window along.
pub struct Changed { pub old: Preferences, pub new: Preferences }
impl gpui::Global for Changed {}

/// Change the preferences: saved, then `Changed` set, so whatever shows them follows.
pub fn set(f: impl FnOnce(&mut Preferences), cx: &mut gpui::App) -> anyhow::Result<()> {
    let old = prefs();
    let mut new = old.clone();
    f(&mut new);
    save(&new)?;
    cx.set_global(Changed { old, new });
    Ok(())
}

pub(crate) fn save(p: &Preferences) -> anyhow::Result<()> {
    use std::io::Write;
    let root = fdl_core::app_settings::settings_dir();
    fdl_core::vfs::create_dir_all(&root)?;
    let tmp = root.join("preferences.json.tmp");
    let mut f = fdl_core::vfs::File::create(&tmp)?;
    f.write_all(&serde_json::to_vec_pretty(p)?)?;
    f.sync_all()?;
    fdl_core::vfs::rename(tmp, path())?;
    *STAMP.lock().unwrap() = stamp();
    // The document theme, font and 正文字号 are the top-level folder in front's (W21).
    if let Some(root) = look_dir() && let Some(io) = looks() {
        let look = FolderLook { theme: Some(p.theme.clone()), feishu: Some(p.feishu), doc_family: Some(p.doc_family.clone()), doc_size: Some(p.doc_size.clone()) };
        if (io.read)(&root) != look { (io.write)(&root, &look)?; }
    }
    apply(p.clone());
    Ok(())
}

/// When preferences.json was last read or written here.
static STAMP: std::sync::Mutex<Option<std::time::SystemTime>> = std::sync::Mutex::new(None);
fn stamp() -> Option<std::time::SystemTime> {
    #[cfg(not(target_family = "wasm"))]
    return std::fs::metadata(path()).and_then(|m| m.modified()).ok();
    #[cfg(target_family = "wasm")]
    None
}

/// Whether preferences.json changed since it was last read or written here (`quiet settings --set`).
pub(crate) fn written_elsewhere() -> bool {
    let now = stamp();
    now.is_some() && *STAMP.lock().unwrap() != now
}

#[cfg(test)]
mod preference_tests {
    use super::Preferences;

    #[test]
    fn new_preferences_use_feishu_without_overriding_saved_themes() {
        assert_eq!(Preferences::default().theme_id(), "feishu");
        for (json, expected) in [
            (r#"{}"#, "feishu"),
            (r#"{"feishu":false}"#, "craft"),
            (r#"{"feishu":true}"#, "feishu"),
            (r#"{"theme":"notion","feishu":false}"#, "notion"),
            (r#"{"theme":"craft","feishu":true}"#, "craft"),
            (r#"{"theme":"my-theme"}"#, "my-theme"),
        ] {
            let saved: Preferences = serde_json::from_str(json).unwrap();
            assert_eq!(saved.theme_id(), expected);
            let round_trip: Preferences = serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
            assert_eq!(round_trip.theme_id(), expected);
        }
    }

    #[test]
    fn language_comes_from_older_files_english_switch() {
        use super::Lang;
        for (json, expected) in [
            (r#"{"english":false}"#, Lang::Zh),
            (r#"{"english":true}"#, Lang::En),
            (r#"{"english":true,"language":"zh-TW"}"#, Lang::ZhTw),
            (r#"{"english":true,"language":"zh-Hant"}"#, Lang::ZhTw),
            (r#"{"english":true,"language":"ko"}"#, Lang::Ko),
            (r#"{"english":true,"language":"ar"}"#, Lang::Ar),
            (r#"{"english":true,"language":"tr"}"#, Lang::Tr),
            (r#"{"english":true,"language":"xx"}"#, Lang::En),
        ] {
            let saved: Preferences = serde_json::from_str(json).unwrap();
            assert_eq!(saved.lang(), expected, "{json}");
        }
        let mut p: Preferences = serde_json::from_str(r#"{"english":false}"#).unwrap();
        p.set_lang(Lang::Ko);
        let json = serde_json::to_value(&p).unwrap();
        assert_eq!((json["language"].as_str(), json["english"].as_bool()), (Some("ko"), Some(true)), "older builds read English");
        p.set_lang(Lang::ZhTw);
        assert_eq!((p.language.as_str(), p.english), ("zh-TW", true));
        p.set_lang(Lang::Zh);
        assert!(!p.english);
    }

    #[test]
    fn system_locale_distinguishes_traditional_and_simplified_chinese() {
        use crate::l10n::{Lang, lang_for_locale};
        for tag in ["zh-TW", "zh_TW.UTF-8", "zh-Hant", "zh-Hant-TW", "zh-Hant-HK", "zh-HK", "zh-MO"] {
            assert_eq!(lang_for_locale(tag), Some(Lang::ZhTw), "{tag}");
        }
        for tag in ["zh", "zh-CN", "zh_CN.UTF-8", "zh-Hans", "zh-Hans-CN", "zh-SG", "zh-Hans-HK"] {
            assert_eq!(lang_for_locale(tag), Some(Lang::Zh), "{tag}");
        }
        assert_eq!(lang_for_locale("fr_FR.UTF-8"), Some(Lang::Fr));
        assert_eq!(lang_for_locale("tr-TR"), Some(Lang::Tr));
        assert_eq!(lang_for_locale("C.UTF-8"), None);
    }

    /// `lang()` reads the stored discriminant back by its position in `ALL`.
    #[test]
    fn languages_are_listed_in_declaration_order() {
        use super::Lang;
        for (i, l) in Lang::ALL.into_iter().enumerate() { assert_eq!(l as usize, i, "{l:?}"); }
    }
}

#[cfg(test)]
mod prefs_tests {
    use super::Preferences;

    /// 快捷新建默认类型 decides what ⌘N and a folder's right-click 新建文档 make, after a restart too.
    #[test]
    fn quick_new_type_survives_a_restart() {
        let saved: Preferences = serde_json::from_str("{\"new_default\":\"markdown\",\"last_new\":\"doc\"}").unwrap();
        let back: Preferences = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(super::quick_new_markdown(&back, false), "a fixed Markdown default wins over the last one made");
        let doc: Preferences = serde_json::from_str("{\"new_default\":\"doc\"}").unwrap();
        assert!(!super::quick_new_markdown(&doc, true), "a fixed 文档 default holds even in a Markdown folder");
        let last: Preferences = serde_json::from_str("{\"last_new\":\"markdown\"}").unwrap();
        assert!(super::quick_new_markdown(&last, false), "no fixed type: the last one made");
        assert!(super::quick_new_markdown(&Preferences::default(), true), "no fixed type: Markdown in a Markdown folder");
        assert!(!super::quick_new_markdown(&Preferences::default(), false));
    }

    /// 默认页宽 (#585, #604): older preferences are 标准; a document's own width is in the
    /// index as before, and a document that never picked one has none and follows this.
    #[test]
    fn default_page_width() {
        use crate::store::{Meta, PageWidth};
        let old: Preferences = serde_json::from_str("{\"theme\":\"craft\"}").unwrap();
        assert_eq!(super::page_width_of(&old.page_width), 0);
        assert_eq!(["", "wide", "full"].map(super::page_width_of), [0, 1, 2]);
        let none = Meta::default();
        assert_eq!(none.width, None);
        let json = serde_json::to_string(&none).unwrap();
        assert!(!json.contains("width"));
        let wide: Meta = serde_json::from_str(&json.replacen('{', "{\"width\":\"wide\",", 1)).unwrap();
        assert_eq!(wide.width, Some(PageWidth::Wide));
        // 标准 picked on purpose is written, so 较宽 as the default doesn't widen it.
        let std = Meta { width: Some(PageWidth::Standard), ..none.clone() };
        assert!(serde_json::to_string(&std).unwrap().contains("\"width\":\"standard\""));
    }

    /// #510: preferences from before the sidebar was remembered open it; a hidden one is read back.
    #[test]
    fn sidebar_closed_is_remembered() {
        let old: Preferences = serde_json::from_str("{\"theme\":\"craft\"}").unwrap();
        assert!(!old.sidebar_closed);
        let mut p = old.clone();
        p.sidebar_closed = true;
        let back: Preferences = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert!(back.sidebar_closed);
    }

    /// #558: older preferences keep the theme's title; the three choices read back.
    #[test]
    fn title_size_choices() {
        let old: Preferences = serde_json::from_str("{\"theme\":\"craft\"}").unwrap();
        assert_eq!(super::title_mode_of(&old.title_size), 0);
        assert_eq!(["", "small", "hidden", "huge"].map(super::title_mode_of), [0, 1, 2, 0]);
    }
}

#[cfg(test)]
mod tests {
    use super::Preferences;

    #[test]
    fn usage_stats_stands_apart_from_automatic_updates() {
        use super::settle_usage_stats;
        let old = |json: &str| { let mut p: Preferences = serde_json::from_str(json).unwrap(); let settled = settle_usage_stats(&mut p); (p, settled) };
        // #771: an older file's untouched switch is fixed once to what it followed then.
        let (p, settled) = old(r#"{"auto_update": false}"#);
        assert!(settled && p.usage_stats == Some(false) && !p.usage_stats());
        let (p, settled) = old(r#"{"auto_update": true}"#);
        assert!(settled && p.usage_stats == Some(true) && p.usage_stats());
        // Touched before: kept as it is, either way round.
        let (p, settled) = old(r#"{"auto_update": false, "usage_stats": true}"#);
        assert!(!settled && p.usage_stats());
        let (p, settled) = old(r#"{"auto_update": true, "usage_stats": false}"#);
        assert!(!settled && !p.usage_stats());
        // A new install counts, and saves the switch.
        let mut p = Preferences::default();
        assert!(!settle_usage_stats(&mut p) && p.usage_stats());
        assert_eq!(serde_json::to_value(&p).unwrap()["usage_stats"], true);
        // 自动检查更新, off in a new install, leaves it alone, and so does turning it on and off.
        assert!(!p.auto_update);
        p.auto_update = true;
        assert!(p.usage_stats());
        p.auto_update = false;
        let back: Preferences = serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
        assert!(back.usage_stats() && p.usage_stats());
    }

    /// Spell checking is off until turned on, also for settings from 0.2.4–0.2.10, which wrote
    /// `spell_check: true` on every save; turned on, it stays on.
    #[test]
    fn spell_checking_is_off_until_turned_on() {
        assert!(!Preferences::default().spell_check);
        let old: Preferences = serde_json::from_str(r#"{"spell_check":true,"grammar_check":false}"#).unwrap();
        assert!(!old.spell_check);
        let on = Preferences { spell_check: true, ..Preferences::default() };
        let saved = serde_json::to_string(&on).unwrap();
        assert!(saved.contains(r#""check_spelling":true"#) && !saved.contains(r#""spell_check""#), "{saved}");
        assert!(serde_json::from_str::<Preferences>(&saved).unwrap().spell_check);
    }

    /// A preferences.json from before the font settings reads with both
    /// empty: the theme's and the platform's faces.
    #[test]
    fn old_preferences_have_no_fonts() {
        let p: Preferences = serde_json::from_str(r#"{"theme":"craft","ui_font":"large"}"#).unwrap();
        assert_eq!((p.ui_family.as_str(), p.doc_family.as_str(), p.ui_font.as_str()), ("", "", "large"));
        // …and 正文字号 follows the theme.
        assert_eq!(p.doc_size, "");
    }
}
