//! 专注模式: the open document alone in its window. The sidebar folds away and the header's
//! crumbs and buttons go; on macOS the traffic lights go too (Windows: the caption buttons).
//! A strip along the window's top brings them back while the pointer is on it, with 退出 where
//! the header's buttons were. That button, ⌘. (Ctrl+Shift+Enter on Windows) or Esc leave it, and the
//! sidebar comes back as it was. Page width, size and 阅读模式 are the document's, untouched.
//! Not remembered, like 窗口保持在最前 and iA Writer's or Typora's own: a reopened window shows
//! everything. See docs/design/FOCUS_MODE.md.
 use crate::design::HEADER_H;
use gpui::*;
use std::time::Duration;
use web_time::Instant;

actions!(workspace, [ToggleFocus]);

/// ⌘. on macOS, Ulysses' 隐藏界面 and Craft's Focus Mode. Windows takes Ctrl+Shift+Enter:
/// Ctrl+. is Microsoft Pinyin's 中英文标点 switch, and F11 is already full screen there.
pub const KEY: &str = if cfg!(target_os = "macos") { "cmd-." } else { "ctrl-shift-enter" };
/// The key as the UI writes it.
/// Its action and built-in keys, as the menus write them.
pub const KEYS: (&str, &str) = ("workspace::ToggleFocus", if cfg!(target_os = "macos") { "⌘ + ." } else { "Ctrl + Shift + Enter" });
pub fn hint() -> &'static str { crate::shortcuts::hint(KEYS.0, KEYS.1) }

pub fn bind_keys(cx: &mut App) {
    // Bound as written on each platform (`pc_binding` would read ctrl-shift-enter as Cocoa's).
    cx.bind_keys([KeyBinding::new(KEY, ToggleFocus, None)]);
}

/// The menu row's glyph: the four corners of a page filling its frame (Nucleo expand).
pub const ICON: &str = "expand";
/// How long the pointer may be off the strip before its controls fade: crossing it on the
/// way to the menu bar, or overshooting the button, leaves them.
const LINGER: Duration = Duration::from_millis(400);
const FADE_IN: f32 = 0.15;
const FADE_OUT: f32 = 0.15;
/// The 「…」 menu's switch slides on (`design::Switch`, 150ms) before the window empties.
pub(crate) const SLIDE: Duration = Duration::from_millis(150);

/// What the window showed before, to put back on leaving.
pub(crate) struct Saved { pub(crate) sidebar_open: bool, pub(crate) sidebar_auto_hidden: bool }

/// A window's 专注模式 and its top strip's fade.
pub struct Focus {
    pub(crate) saved: Option<Saved>,
    /// The menu's switch was clicked and is sliding on; 专注模式 starts when it is there.
    pub(crate) pending: bool,
    pub(crate) reveal: bool,
    /// The strip's opacity when `reveal` last changed, and when its fade starts.
    pub(crate) from: f32,
    since: Instant,
    /// The traffic lights' alpha last given to AppKit.
    pub(crate) lights: std::cell::Cell<f32>,
}
impl Default for Focus {
    fn default() -> Self { Focus { saved: None, pending: false, reveal: false, from: 0., since: Instant::now(), lights: std::cell::Cell::new(1.) } }
}
impl Focus {
    pub fn on(&self) -> bool { self.saved.is_some() }
    /// In 专注模式: whether the sidebar was there before (or only away while the window was narrow).
    pub fn sidebar_before(&self) -> Option<bool> { self.saved.as_ref().map(|s| s.sidebar_open || s.sidebar_auto_hidden) }
    /// What the 「…」 menu's switch shows: on, or sliding there.
    pub fn switch(&self) -> bool { self.on() || self.pending }
    /// The strip's controls, 0 (gone) to 1. 动画 › 丰富 fades them; 克制 shows and hides at once.
    pub fn opacity(&self) -> f32 {
        let target = if self.reveal { 1. } else { 0. };
        let now = Instant::now();
        if now < self.since { return self.from }
        if !crate::prefs::motion_high() { return target }
        let t = ((now - self.since).as_secs_f32() / if self.reveal { FADE_IN } else { FADE_OUT }).min(1.);
        let e = 1. - (1. - t) * (1. - t);
        self.from + (target - self.from) * e
    }
    pub(crate) fn moving(&self) -> bool {
        let fade = if crate::prefs::motion_high() { if self.reveal { FADE_IN } else { FADE_OUT } } else { 0. };
        Instant::now() < self.since + Duration::from_secs_f32(fade)
    }
    pub fn set_reveal(&mut self, on: bool) {
        if on == self.reveal { return }
        self.from = self.opacity();
        self.reveal = on;
        self.since = if on { Instant::now() } else { Instant::now() + LINGER };
    }
}

/// Where the traffic lights sit: the middle of the header row (`HEADER_H`), 20pt in.
pub fn lights_at() -> Point<Pixels> { point(px(20.), px(HEADER_H / 2. - 7.)) }

/// Give the traffic lights `alpha` (macOS; elsewhere the app draws its own controls). At 0
/// they are hidden as well, so an unseen 关闭 takes no click. Showing or hiding them has AppKit
/// lay out its title bar again, at its own height: they are put back on the header's middle.
pub(crate) fn lights(window: &Window, alpha: f32) {
    #[cfg(target_os = "macos")]
    unsafe {
        use objc::runtime::{NO, Object, YES};
        use objc::{msg_send, sel, sel_impl};
        let handle = crate::platform::handle_of(window);
        if handle == 0 { return }
        let win: *mut Object = msg_send![handle as *mut Object, window];
        if win.is_null() { return }
        // NSWindowCloseButton, NSWindowMiniaturizeButton, NSWindowZoomButton
        for kind in 0..3usize {
            let b: *mut Object = msg_send![win, standardWindowButton: kind];
            if b.is_null() { continue }
            let _: () = msg_send![b, setHidden: if alpha <= 0. { YES } else { NO }];
            let _: () = msg_send![b, setAlphaValue: alpha as f64];
        }
        window.set_traffic_light_position(lights_at());
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (window, alpha);
}

/// ✕ 退出: the button the strip shows at the right, on the header row's line (a ghost, as the
/// header's buttons).
pub fn exit_button(id: impl Into<ElementId>) -> crate::design::Button {
    crate::design::Button::ghost(id).sized(crate::design::ButtonSize::Sm).optical().icon("x").label(crate::l10n::text("退出"))
}
