//! Scripted UI driver for development: `FDL_SCRIPT=steps.txt` replays input
//! into the window and `shot <name>` saves PNGs of the window to `FDL_SHOTS`
//! (default /tmp). One step per line:
//!   wait <ms> | key <keystroke> | type <text> | type @<file> | move x y | click x y |
//!   dclick x y | rclick x y | drag x1 y1 x2 y2 | shot <name> | burst <name> n |
//!   nav back | nav forward (a mouse's back / forward side button) |
//!   rdown x y | rdragto x y | rup x y (the right button pressed, dragged, released) | mclick x y (the middle button) |
//!   clicktext / rclicktext / mclicktext <text> (click, right-click or middle-click the middle of that text in the
//!   open page; `@<title>` an @文档 so titled; not there: exit code 3) |
//!   pin (pins or unpins the tab in front) | tabbar <tabs> (the window's tabs, left to right, are these: each tab's
//!   title, `*` before the one in front, `^` before a pinned one, e.g. `tabbar ^Alpha *Bravo`; else exit code 3) |
//!   mods shift|cmd|alt|ctrl… (held for the mouse steps after it; `mods none` lets go) |
//!   mark <text> (IME composition) | commit <text> | nkey <keystroke> (a native
//!   key press through AppKit, so the active input method sees it) |
//!   activate (make the window key; takes focus) | quit |
//!   pick <path>[|<path>...] (answers the next file dialog instead of showing it)
//!   row <title> | rrow <title> | hoverrow <title> (click, right-click or hover the sidebar row
//!   with that title: 我的文档, a document or folder, 设置, a page in 设置's list…, or
//!   the menu item (`design::MenuItem`: the + menu's 画板, a board's right-click menu); the
//!   topmost if several; no row shown by that title ends the run with exit code 3) |
//!   anchor <name> (click the middle of a tracked control, e.g. `create-sidebar`: 我的文档's "+",
//!   `doc-font-picker` / `ui-font-picker`: 外观's font lists, `font-del-<id>`: a downloaded font's delete) |
//!   window <n> (the steps after it play in the n-th window, 0 the main one, in the order they opened) |
//!   windows <n> (that many windows are open; else the run ends with exit code 3) |
//!   caret (logs `caret <y> of <height> at <top>`: the caret line's middle on the page, the page's top in the window) |
//!   sel [label] (logs the caret's unit, offset, x/y on the page, goal column and the text after it) |
//!   selection <file> (write the editor's selected text to a file) |
//!   showing <title> (the document or folder page in front has that title; else the run ends with exit code 3) |
//!   frame (logs `frame <w> <h> sidebar <open> <width>`: the window's size and its sidebar) |
//!   url <quietmd://…> | url @<file> (a link handed over as `quiet open` hands one, or the one in that file; logs the block selected after it) |
//!   origin board | origin window (the points of the mouse and file steps after it count from the open
//!   画板's top-left corner, or again from the window's; no board open ends the run with exit code 3)
//!   board-state <label> (logs the open 画板's tool, viewport, selection, line editor and menu, and its canvas aids) |
//!   board-focus (logs the open 画板's tool, popup, dialogs and where the keys are) |
//!   filedrag x y <path>[|<path>...] / filedrop x y / fileleave (files dragged in from the Finder) |
//!   droptext <path>[|<path>...] <text> (files, no spaces in their paths, let go of on that line of the page) |
//!   downat / dragat / upat / moveat <name> [fx fy] (down, dragto, up or move at `fx fy` of a tracked
//!   control's or sidebar row's size from its top-left; default its middle)
//! For profiling: bench <n> <step> (runs the step n times, drawing a frame
//!   synchronously after each, and prints step / frame / editor-render times) |
//!   wheel x y dy [dx] (one scroll-wheel event; dx: sideways component).
//!   pinch x y delta (one trackpad pinch event; delta 0.1 zooms in 10%).
//! For demo videos: glide x y ms (eased pointer move from the last position) |
//!   scroll x y dy ms (eased wheel scroll) | record <file.mp4> | record stop |
//!   caption <text> (a timed note in the pointer track, for titles).
//!   A recording is 30 fps through ffmpeg (`FDL_RECORD_FPS` overrides). Frames are rendered offscreen, so
//!   they have no cursor, traffic lights or rounded corners; the pointer track
//!   goes to `<file>.cursor` for compositing those in afterwards.


use gpui::*;
use std::sync::Mutex;
use std::time::Duration;
use web_time::Instant;

pub(crate) fn fps() -> f64 {
    std::env::var("FDL_RECORD_FPS").ok().and_then(|v| v.parse().ok()).filter(|&f: &f64| f > 0.).unwrap_or(30.)
}

/// A script drives this run: other apps, dialogs and the updater stay out of it.
pub fn scripted() -> bool { std::env::var_os("FDL_SCRIPT").is_some() || selftest_phase().is_some() }

/// The self-test's launches (`selftest`): which one this is (1 or 2), when it is one.
pub const SELFTEST_PHASE_ENV: &str = "QUIET_MD_SELF_TEST";
pub fn selftest_phase() -> Option<u8> {
    static PHASE: std::sync::OnceLock<Option<u8>> = std::sync::OnceLock::new();
    *PHASE.get_or_init(|| std::env::var(SELFTEST_PHASE_ENV).ok().and_then(|p| p.parse().ok()).filter(|p| (1..=2).contains(p)))
}

/// Before any window opens in a script: windows stay off screen where they open (`native`).
pub fn before_windows() {
    #[cfg(target_os = "macos")]
    if std::env::var_os("FDL_SCRIPT").is_some() && std::env::var_os("FDL_NOPARK").is_none() { native::keep_windows_off_screen(); }
}

/// Hide the pointer until it moves, as typing does, except in a script: that pointer is the user's,
/// on whatever they are doing (`setHiddenUntilMouseMoves` is the whole system's).
pub fn hide_cursor(cx: &mut App) { if !scripted() { cx.hide_cursor_until_mouse_moves(); } }

/// A scripted window opens parked (`parked`): what it would be fitted to or cascaded from
/// (another display's size) doesn't apply.
pub fn parks() -> bool { std::env::var_os("FDL_SCRIPT").is_some() && std::env::var_os("FDL_NOPARK").is_none() }

/// Time spent in the editor's `render` during the last benched frame.
pub static RENDER_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Last pointer position, and the cursor log of the running recording.
pub(crate) static POINTER: Mutex<(f32, f32)> = Mutex::new((640., 400.));
pub(crate) static CURSOR_LOG: Mutex<Option<(Instant, std::fs::File)>> = Mutex::new(None);
pub(crate) static PICK: Mutex<Option<Vec<std::path::PathBuf>>> = Mutex::new(None);
/// Inside a `bench` step: the window is borrowed, so native NSEvents sent to
/// the view would be dropped; pointer moves go to `Window::dispatch_event`.
pub(crate) static BENCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Where the scripted drag is (`down`, `dragto`, `dragby`).
pub(crate) static DRAG_AT: Mutex<(f32, f32)> = Mutex::new((0., 0.));
/// Where the points of later steps count from (`origin board`), in window coordinates.
pub(crate) static ORIGIN: Mutex<(f32, f32)> = Mutex::new((0., 0.));
/// Modifier keys held for the mouse steps that follow (`mods shift cmd` / `mods none`), as NSEvent flags.
pub(crate) static MODS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// `mods` as GPUI's modifiers, for the steps dispatched as GPUI events (`wheel`, `pinch`).
pub(crate) fn held() -> Modifiers {
    let m = MODS.load(std::sync::atomic::Ordering::Relaxed);
    Modifiers { shift: m & 1 << 17 != 0, control: m & 1 << 18 != 0, alt: m & 1 << 19 != 0, platform: m & 1 << 20 != 0, function: false }
}

/// The scripted answer to the next open / save dialog, if any.
/// Files a script is dragging over the window (`filedrag`), as the Finder would.
pub(crate) static FILE_DRAG: std::sync::Mutex<Option<Vec<std::path::PathBuf>>> = std::sync::Mutex::new(None);

pub fn file_drag() -> bool { FILE_DRAG.lock().unwrap().is_some() }

pub fn take_pick() -> Option<Vec<std::path::PathBuf>> {
    PICK.lock().unwrap().take()
}

pub(crate) fn ease(t: f32) -> f32 {
    if t < 0.5 { 4. * t * t * t } else { 1. - (-2. * t + 2.).powi(3) / 2. }
}

thread_local! { pub(crate) static CURRENT: std::cell::Cell<Option<(AnyWindowHandle, usize)>> = const { std::cell::Cell::new(None) }; }
// The main window (`window 0`).
thread_local! { pub(crate) static MAIN: std::cell::Cell<Option<(AnyWindowHandle, usize)>> = const { std::cell::Cell::new(None) }; }
/// The recording under way: its start, and where its frames go.
pub(crate) type Frames = std::sync::mpsc::Sender<(f64, usize, usize, Vec<u8>)>;
thread_local! { pub(crate) static RECORDING: std::cell::RefCell<Option<(Instant, Frames)>> = const { std::cell::RefCell::new(None) }; }
pub(crate) static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A scripted window's options with it opening where `park` puts it first: past the right
/// edge of the rightmost display, a sliver showing. It never shows at the remembered spot
/// (mid-screen) while it waits to be parked. `park` still tries the other spots after.
#[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
pub fn parked(mut options: WindowOptions, cx: &App) -> WindowOptions {
    let _ = cx;
    if std::env::var_os("FDL_SCRIPT").is_none() || std::env::var_os("FDL_NOPARK").is_some() { return options }
    #[cfg(target_os = "macos")]
    {
        let size = match options.window_bounds { Some(WindowBounds::Windowed(b)) => b.size, _ => gpui::size(px(1280.), px(800.)) };
        // GPUI's displays all start at 0,0: the screens' own frames say which edge is outer.
        if let Some((display, x, y)) = native::open_spot(f32::from(size.width) as f64, f32::from(size.height) as f64) {
            // Measured from that display's own top-left corner (main_window_options).
            options.window_bounds = Some(WindowBounds::Windowed(Bounds { origin: point(px(x as f32), px(y as f32)), size }));
            options.display_id = Some(DisplayId::new(display));
        }
    }
    options
}

/// Move a scripted window off screen where it still renders (unless `FDL_NOPARK`).
pub(crate) async fn park(ns_view: usize, cx: &mut AsyncApp) {
    let _ = ns_view;
    cx.background_executor().timer(Duration::from_millis(800)).await;
    #[cfg(target_os = "macos")]
    if std::env::var_os("FDL_NOPARK").is_none() {
        // Opened parked already (`parked`): kept where it is when it renders there. Moving it
        // again had AppKit pull it onto the screen's edge, over the user's windows, for a moment.
        native::float(ns_view);
        cx.background_executor().timer(Duration::from_millis(250)).await;
        if native::is_visible(ns_view) && native::off_screen(ns_view) { return }
        for origin in native::park_candidates(ns_view) {
            native::place(ns_view, origin);
            cx.background_executor().timer(Duration::from_millis(250)).await;
            if native::is_visible(ns_view) { return }
        }
        eprintln!("devtools: no visible off-screen spot; window may stop rendering");
    }
}

thread_local! { pub(crate) static WINDOWS: std::cell::RefCell<Vec<(AnyWindowHandle, usize)>> = const { std::cell::RefCell::new(Vec::new()) }; }

/// The windows a script can play in, those closed since left out: the main one first.
pub(crate) fn script_windows(main: (AnyWindowHandle, usize), cx: &mut AsyncApp) -> Vec<(AnyWindowHandle, usize)> {
    let open: Vec<AnyWindowHandle> = cx.update(|cx| cx.windows());
    WINDOWS.with(|w| {
        w.borrow_mut().retain(|(h, _)| open.contains(h));
        std::iter::once(main).chain(w.borrow().iter().copied().filter(|(h, _)| *h != main.0)).collect()
    })
}

type Drawn = std::cell::RefCell<std::collections::HashMap<WindowId, Vec<(String, Bounds<Pixels>)>>>;

thread_local! {
    /// The sidebar rows drawn in each window's last frame: title, and the part of the row on screen.
    static ROWS: Drawn = Default::default();
    /// Controls that `anchor_probe` named, the same way (the app's own anchors are `FolderPage::anchor`).
    static ANCHORS: Drawn = Default::default();
}

/// The sidebar is being built for a new frame: forget the last one's rows.
pub fn rows_begin(window: &Window) {
    let id = window.window_handle().window_id();
    ROWS.with(|r| r.borrow_mut().insert(id, vec![]));
    ANCHORS.with(|r| r.borrow_mut().insert(id, vec![]));
}

fn probe(list: &'static std::thread::LocalKey<Drawn>, title: SharedString) -> Option<AnyElement> {
    Some(canvas(move |b, window, _| {
        let shown = window.content_mask().bounds.intersect(&b);
        if shown.size.width > px(2.) && shown.size.height > px(2.) {
            list.with(|r| r.borrow_mut().entry(window.window_handle().window_id()).or_default().push((title.to_string(), shown)));
        }
    }, |_, _, _, _| {}).absolute().inset_0().into_any_element())
}

/// Put inside a (relative) sidebar row or menu item (`design::MenuItem` does): records where
/// `title`'s row is drawn, for `row` and friends.
pub fn row_probe(title: impl Into<SharedString>) -> Option<AnyElement> { probe(&ROWS, title.into()) }

/// `FDL_FRAMES`: every frame of a window logs when it began (seconds since launch), how long it
/// took from the root's render to its last paint, and the gap since the frame before:
/// `devtools: frame-time <t> draw <ms> gap <ms>`. With it, `span` logs main-thread work over 1 ms
/// (`devtools: busy <what> at <t> <ms>`), so a dropped frame can be lined up with what ran then.
pub(crate) fn frames_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var_os("FDL_FRAMES").is_some();
        #[cfg(target_os = "macos")]
        if on { native::no_nap(); }
        on
    })
}
pub(crate) fn since_launch(t: Instant) -> f64 {
    static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    t.duration_since(*T0.get_or_init(Instant::now)).as_secs_f64()
}
thread_local! { pub(crate) static FRAME: std::cell::Cell<(Option<Instant>, Option<Instant>)> = const { std::cell::Cell::new((None, None)) }; }
thread_local! { pub(crate) static FRAME_INSTR: std::cell::Cell<u64> = const { std::cell::Cell::new(0) }; }
/// Instructions this process has retired (macOS; 0 elsewhere): a frame's cost that, unlike its
/// time, does not depend on the core it ran on or on what else the machine is doing.
pub(crate) fn instructions() -> u64 {
    #[cfg(target_os = "macos")]
    unsafe {
        unsafe extern "C" { fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32; }
        // rusage_info_v4: a 16-byte uuid, then u64s; ri_instructions is the 30th.
        let mut buf = [0u64; 64];
        if proc_pid_rusage(std::process::id() as i32, 4, buf.as_mut_ptr()) == 0 { return buf[2 + 29] }
    }
    0
}
/// The lines are kept and written out between frames (`flush_frames`): writing to the log as each
/// frame ends took about a millisecond of the frame.
static FRAME_LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());
pub(crate) fn frame_log(line: String) { FRAME_LOG.lock().unwrap().push(line); }
pub(crate) fn flush_frames() {
    let lines = std::mem::take(&mut *FRAME_LOG.lock().unwrap());
    if !lines.is_empty() { use std::io::Write; let _ = std::io::stderr().write_all((lines.join("\n") + "\n").as_bytes()); }
}

/// A click or key just sent (`FDL_FRAMES`): the next frame logs how long after it it was
/// painted (`devtools: step <step> to frame <ms>`), the handler's work included.
pub(crate) static STEP: Mutex<Option<(String, Instant)>> = Mutex::new(None);
/// The wall clock in ms since 1970, for lining up what several processes log.
pub fn epoch_ms() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0., |d| d.as_secs_f64() * 1e3) }

/// With `FDL_FRAMES`: `<what> epoch-ms <ms>`, for timing what happens across processes.
pub fn mark(what: &str) {
    if what == "listed" { LISTED.store(true, std::sync::atomic::Ordering::Relaxed) }
    if frames_on() { emit(format!("devtools: {what} epoch-ms {:.1}", epoch_ms())) }
}
/// The library's listing is in (the step `listed` waits for it).
pub(crate) static LISTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A timing line on stderr, and appended to `FDL_MARKS` when set: a copy started by the update's helper
/// (Windows) has no stderr anyone reads.
pub(crate) fn emit(line: String) {
    eprintln!("{line}");
    if let Some(path) = std::env::var_os("FDL_MARKS") && let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        use std::io::Write;
        let _ = writeln!(f, "{line}");
    }
}

/// When the kernel started this process (macOS; 0 elsewhere), on [`epoch_ms`]'s clock.
pub(crate) fn exec_epoch_ms() -> f64 {
    #[cfg(target_os = "macos")]
    {
        // proc_bsdinfo (sys/proc_info.h, 136 bytes): pbi_start_tvsec and _tvusec end it.
        unsafe extern "C" { fn proc_pidinfo(pid: i32, flavor: i32, arg: u64, buffer: *mut u8, size: i32) -> i32; }
        let mut info = [0u8; 136];
        if unsafe { proc_pidinfo(std::process::id() as i32, 3, 0, info.as_mut_ptr(), 136) } == 136 {
            let at = |o: usize| u64::from_ne_bytes(info[o..o + 8].try_into().unwrap_or_default()) as f64;
            return at(120) * 1e3 + at(128) / 1e3;
        }
    }
    0.
}

pub(crate) static FIRST_FRAME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Called first thing in the root's render.
pub fn frame_begin() {
    if frames_on() { FRAME_INSTR.with(|i| i.set(instructions())); FRAME.with(|f| f.set((Some(Instant::now()), f.get().1))); }
}

/// Times main-thread work for `FDL_FRAMES` until dropped.
pub struct Span(&'static str, Instant);
impl Drop for Span {
    fn drop(&mut self) {
        let ms = self.1.elapsed().as_secs_f64() * 1e3;
        if ms > 1. { frame_log(format!("devtools: busy {} at {:.4} {ms:.2}", self.0, since_launch(self.1))); }
    }
}
pub fn span(what: &'static str) -> Option<Span> { frames_on().then(|| Span(what, Instant::now())) }

/// Put inside a (relative) control to click by `anchor <name>`, where the app keeps no anchor
/// of its own (外观's font pickers, a downloaded font's delete button).
pub fn anchor_probe(name: impl Into<SharedString>) -> Option<AnyElement> { probe(&ANCHORS, name.into()) }

/// The middle of the control `anchor_probe` named `name` in this frame.
pub(crate) fn probed_anchor(window: &Window, name: &str) -> Option<Bounds<Pixels>> {
    ANCHORS.with(|r| r.borrow().get(&window.window_handle().window_id()).and_then(|v| v.iter().find(|(t, _)| t == name).map(|(_, b)| *b)))
}

/// The middle of the topmost sidebar row titled `title` in the window's last frame.
pub(crate) fn row_center(window: &Window, title: &str) -> Result<(f32, f32), String> {
    row_bounds(window, title).map(|b| (f32::from(b.center().x).round(), f32::from(b.center().y).round()))
}

/// The topmost sidebar row titled `title` in the window's last frame.
pub(crate) fn row_bounds(window: &Window, title: &str) -> Result<Bounds<Pixels>, String> {
    ROWS.with(|r| {
        let r = r.borrow();
        let rows = r.get(&window.window_handle().window_id()).map_or(&[][..], |v| &v[..]);
        rows.iter().filter(|(t, _)| t == title).min_by(|a, b| a.1.origin.y.partial_cmp(&b.1.origin.y).unwrap()).map(|(_, b)| *b)
            .ok_or_else(|| format!("no sidebar row or menu item titled {title:?}; shown: {:?}", rows.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>()))
    })
}

/// `rest` of a step with its points moved by `ORIGIN`: the first point of the pointer and file steps,
/// both of `drag`'s, the inner step of `bench`. Offsets (`dragby`, wheel deltas) stay as written.
pub(crate) fn shifted(cmd: &str, rest: &str) -> String {
    let (ox, oy) = *ORIGIN.lock().unwrap();
    if (ox, oy) == (0., 0.) { return rest.to_string() }
    let points = match cmd {
        "move" | "click" | "dclick" | "rclick" | "down" | "dragto" | "up" | "mdown" | "mdragto" | "mup" | "rdown" | "rdragto" | "rup" | "wheel" | "pinch" | "glide" | "scroll" | "filedrag" | "filedrop" => 1,
        "drag" => 2,
        "bench" => {
            let (n, step) = rest.trim().split_once(' ').unwrap_or((rest.trim(), ""));
            let (scmd, srest) = step.split_once(' ').unwrap_or((step, ""));
            return format!("{n} {scmd} {}", shifted(scmd, srest));
        }
        _ => 0,
    };
    if points == 0 { return rest.to_string() }
    let mut out = vec![];
    let mut tail = rest.trim_start();
    for i in 0..points * 2 {
        let (v, t) = tail.split_once(' ').unwrap_or((tail, ""));
        let Ok(v) = v.parse::<f32>() else { break };
        out.push((v + if i % 2 == 0 { ox } else { oy }).to_string());
        tail = t.trim_start();
    }
    if !tail.is_empty() { out.push(tail.to_string()); }
    out.join(" ")
}

pub(crate) fn nums(s: &str) -> Vec<f32> {
    s.split_whitespace().filter_map(|n| n.parse().ok()).collect()
}

/// Mouse input goes through AppKit (the GPUI view's NSResponder methods) so
/// it takes the same path as real events; it must run outside of any `App` borrow.
#[cfg(target_os = "macos")]
pub(crate) mod native {
    use core_graphics::geometry::{CGPoint, CGRect};
    use objc::runtime::Object;
    use objc::{class, msg_send, sel, sel_impl};

    /// Scripted windows stay where they are put: AppKit pulls a titled window ordered in mostly off
    /// screen back onto the nearest display, with its opening animation, so each launch showed over
    /// the user's windows until `park` moved it out again. GPUI's window class gets
    /// `constrainFrameRect:toScreen:` that keeps the frame, and no animation. Scripts only.
    pub fn keep_windows_off_screen() {
        use objc::runtime::{Class, Sel, class_addMethod};
        extern "C" fn keep(_: &Object, _: Sel, frame: CGRect, _: *mut Object) -> CGRect { frame }
        extern "C" fn no_animation(_: &Object, _: Sel) -> isize { 2 } // NSWindowAnimationBehaviorNone
        unsafe {
            for name in ["GPUIWindow", "GPUIPanel"] {
                let Some(cls) = Class::get(name) else { continue };
                let cls = cls as *const Class as *mut Class;
                type Keep = extern "C" fn(&Object, Sel, CGRect, *mut Object) -> CGRect;
                type NoAnimation = extern "C" fn(&Object, Sel) -> isize;
                class_addMethod(cls, sel!(constrainFrameRect:toScreen:), std::mem::transmute::<Keep, objc::runtime::Imp>(keep), c"{CGRect={CGPoint=dd}{CGSize=dd}}@:{CGRect={CGPoint=dd}{CGSize=dd}}@".as_ptr());
                class_addMethod(cls, sel!(animationBehavior), std::mem::transmute::<NoAnimation, objc::runtime::Imp>(no_animation), c"q@:".as_ptr());
            }
        }
    }

    pub const MOVED: u64 = 5;

    /// `FDL_FRAMES`: keeps App Nap off the scripted (never active) app, as the user's own use
    /// does for the app in front, so its timers keep their time and frames come when asked.
    pub fn no_nap() {
        // NSActivityUserInitiated | NSActivityLatencyCritical
        let options: u64 = 0x00FFFFFF | 0xFF00000000;
        unsafe {
            let info: *mut Object = msg_send![class!(NSProcessInfo), processInfo];
            let reason: *mut Object = msg_send![class!(NSString), stringWithUTF8String: c"frame timing".as_ptr()];
            let token: *mut Object = msg_send![info, beginActivityWithOptions: options reason: reason];
            let _: *mut Object = msg_send![token, retain];
        }
    }
    pub const LEFT_DOWN: u64 = 1;
    pub const LEFT_UP: u64 = 2;
    pub const RIGHT_DOWN: u64 = 3;
    pub const RIGHT_UP: u64 = 4;
    pub const LEFT_DRAGGED: u64 = 6;
    pub const RIGHT_DRAGGED: u64 = 7;
    pub const OTHER_DOWN: u64 = 25;
    pub const OTHER_UP: u64 = 26;
    pub const OTHER_DRAGGED: u64 = 27;

    /// Places scripted windows almost entirely past a screen edge that has no
    /// neighbouring display, so they neither cover the user's windows nor get
    /// covered (fully occluded windows stop rendering). Returns the candidate
    /// origins, best first: the rightmost spot first, so with several displays
    /// the sliver sits on the outer edge of the rightmost one rather than under
    /// the windows on the main display. The caller tries them until one stays
    /// visible (a sliver behind the Dock counts as occluded).
    pub fn park_candidates(ns_view: usize) -> Vec<CGPoint> {
        let w: CGRect = unsafe { let win: *mut Object = msg_send![ns_view as *mut Object, window]; msg_send![win, frame] };
        spots(w.size.width, w.size.height).into_iter().map(|(_, o)| o).collect()
    }

    /// Where a scripted window of this size opens (the first of `park_candidates`):
    /// the display's id and the top-left corner measured from that display's top-left.
    pub fn open_spot(ww: f64, wh: f64) -> Option<(u64, f64, f64)> {
        let (screen, o) = spots(ww, wh).into_iter().next()?;
        unsafe {
            let list: *mut Object = msg_send![class!(NSScreen), screens];
            let sc: *mut Object = msg_send![list, objectAtIndex: screen];
            let f: CGRect = msg_send![sc, frame];
            let info: *mut Object = msg_send![sc, deviceDescription];
            let key: *mut Object = msg_send![class!(NSString), stringWithUTF8String: c"NSScreenNumber".as_ptr()];
            let number: *mut Object = msg_send![info, objectForKey: key];
            if number.is_null() { return None }
            let id: u32 = msg_send![number, unsignedIntValue];
            // AppKit's y runs up from the main display's bottom; GPUI's down from the display's top.
            Some((id as u64, o.x - f.origin.x, f.origin.y + f.size.height - (o.y + wh)))
        }
    }

    /// `park_candidates` for a window of `ww` × `wh`, each with the index of its screen.
    fn spots(ww: f64, wh: f64) -> Vec<(usize, CGPoint)> {
        use core_graphics::geometry::CGSize;
        const SLIVER: f64 = 24.;
        fn intersects(a: &CGRect, b: &CGRect) -> bool {
            a.origin.x < b.origin.x + b.size.width
                && b.origin.x < a.origin.x + a.size.width
                && a.origin.y < b.origin.y + b.size.height
                && b.origin.y < a.origin.y + a.size.height
        }
        unsafe {
            let list: *mut Object = msg_send![class!(NSScreen), screens];
            let n: usize = msg_send![list, count];
            let screens: Vec<CGRect> = (0..n)
                .map(|i| {
                    let sc: *mut Object = msg_send![list, objectAtIndex: i];
                    let f: CGRect = msg_send![sc, frame];
                    f
                })
                .collect();
            let mut out = vec![];
            for (i, s) in screens.iter().enumerate() {
                let (sx, sy, sw, sh) = (s.origin.x, s.origin.y, s.size.width, s.size.height);
                let mid_y = sy + (sh - wh) / 2.;
                for o in [
                    CGPoint::new(sx + sw - SLIVER, mid_y),
                    CGPoint::new(sx - ww + SLIVER, mid_y),
                    // Bottom corners first: a centred Dock hides the middle.
                    CGPoint::new(sx, sy - wh + SLIVER),
                    CGPoint::new(sx + sw - ww, sy - wh + SLIVER),
                    CGPoint::new(sx + (sw - ww) / 2., sy - wh + SLIVER),
                ] {
                    let r = CGRect::new(&o, &CGSize::new(ww, wh));
                    if !screens.iter().enumerate().any(|(j, f)| j != i && intersects(&r, f)) {
                        out.push((i, o));
                    }
                }
            }
            out.sort_by(|a, b| b.1.x.total_cmp(&a.1.x));
            out
        }
    }

    /// `place` with the origin given as the top-left corner in screen
    /// coordinates (y down from the main display's top).
    pub fn place_top_left(ns_view: usize, x: f64, y: f64) {
        unsafe {
            let win: *mut Object = msg_send![ns_view as *mut Object, window];
            let frame: CGRect = msg_send![win, frame];
            let list: *mut Object = msg_send![class!(NSScreen), screens];
            let main: *mut Object = msg_send![list, objectAtIndex: 0usize];
            let screen: CGRect = msg_send![main, frame];
            place(ns_view, CGPoint::new(x, screen.size.height - y - frame.size.height));
        }
    }

    pub fn place(ns_view: usize, origin: CGPoint) {
        float(ns_view);
        unsafe {
            let win: *mut Object = msg_send![ns_view as *mut Object, window];
            let _: () = msg_send![win, setFrameOrigin: origin];
        }
    }

    /// Floating, on every Space, out of the window cycle: a parked window keeps rendering when the
    /// user is in another Space or a full-screen app.
    pub fn float(ns_view: usize) {
        unsafe {
            let win: *mut Object = msg_send![ns_view as *mut Object, window];
            let _: () = msg_send![win, setLevel: 3isize]; // NSFloatingWindowLevel
            // canJoinAllSpaces | stationary | ignoresCycle | fullScreenAuxiliary
            let _: () = msg_send![win, setCollectionBehavior: (1usize | 1 << 4 | 1 << 6 | 1 << 8)];
        }
    }

    /// Most of the window is past every display's edge (a sliver at most shows).
    pub fn off_screen(ns_view: usize) -> bool {
        unsafe {
            let win: *mut Object = msg_send![ns_view as *mut Object, window];
            let w: CGRect = msg_send![win, frame];
            let list: *mut Object = msg_send![class!(NSScreen), screens];
            let n: usize = msg_send![list, count];
            let shown: f64 = (0..n).map(|i| {
                let sc: *mut Object = msg_send![list, objectAtIndex: i];
                let f: CGRect = msg_send![sc, frame];
                let x = (w.origin.x + w.size.width).min(f.origin.x + f.size.width) - w.origin.x.max(f.origin.x);
                let y = (w.origin.y + w.size.height).min(f.origin.y + f.size.height) - w.origin.y.max(f.origin.y);
                x.max(0.) * y.max(0.)
            }).sum();
            shown < 0.1 * w.size.width * w.size.height
        }
    }

    /// Opts out of App Nap, which otherwise stretches timers to ~1s while
    /// the (unfocused, mostly off-screen) window is scripted.
    pub fn no_app_nap() {
        unsafe {
            let info: *mut Object = msg_send![class!(NSProcessInfo), processInfo];
            let reason: *mut Object = msg_send![class!(NSString), alloc];
            let text = "scripted UI run";
            let reason: *mut Object = msg_send![reason, initWithBytes: text.as_ptr() length: text.len() encoding: 4usize];
            // NSActivityUserInitiatedAllowingIdleSystemSleep | NSActivityLatencyCritical
            let activity: *mut Object = msg_send![info, beginActivityWithOptions: 0x00EF_FFFFu64 | 0xFF_0000_0000u64 reason: reason];
            let _: *mut Object = msg_send![activity, retain]; // held for the process lifetime
        }
    }

    pub fn is_visible(ns_view: usize) -> bool {
        const NS_WINDOW_OCCLUSION_STATE_VISIBLE: u64 = 1 << 1;
        unsafe {
            let win: *mut Object = msg_send![ns_view as *mut Object, window];
            let state: u64 = msg_send![win, occlusionState];
            state & NS_WINDOW_OCCLUSION_STATE_VISIBLE != 0
        }
    }

    /// IME composition through the view's NSTextInputClient methods:
    /// `mark` = setMarkedText (pinyin in progress), `commit` = insertText.
    pub fn ime(ns_view: usize, commit: bool, text: &str) {
        #[repr(C)]
        struct NSRange {
            location: usize,
            length: usize,
        }
        unsafe impl objc::Encode for NSRange {
            fn encode() -> objc::Encoding {
                unsafe { objc::Encoding::from_str("{_NSRange=QQ}") }
            }
        }
        unsafe {
            let view = ns_view as *mut Object;
            let s: *mut Object = msg_send![class!(NSString), alloc];
            let s: *mut Object = msg_send![s,
                initWithBytes: text.as_ptr()
                length: text.len()
                encoding: 4usize]; // NSUTF8StringEncoding
            let none = NSRange { location: isize::MAX as usize, length: 0 }; // NSNotFound (NSIntegerMax)
            if commit {
                let _: () = msg_send![view, insertText: s replacementRange: none];
            } else {
                let n = text.encode_utf16().count();
                let sel = NSRange { location: n, length: 0 };
                let _: () = msg_send![view, setMarkedText: s selectedRange: sel replacementRange: none];
            }
        }
    }

    /// Makes the window key in the active app, so the input method serves it.
    /// Only for IME checks: it takes focus from whatever the user is doing.
    pub fn activate(ns_view: usize) {
        unsafe {
            let win: *mut Object = msg_send![ns_view as *mut Object, window];
            let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
            let _: () = msg_send![app, activateIgnoringOtherApps: true];
            let nil: *mut Object = std::ptr::null_mut();
            let _: () = msg_send![win, makeKeyAndOrderFront: nil];
        }
    }

    /// Send a native key event to this test window without taking focus.
    pub fn key(ns_view: usize, key: gpui::Keystroke) {
        const CODES: &str = "asdfhgzxcv_bqweryt123465=97-80]ou[ip_lj'k;\\,/nm.";
        let Some(code) = CODES.find(key.key.as_str()).filter(|_| key.key.len() == 1 && key.key != "_") else { return };
        let m = key.modifiers;
        // NSEventModifierFlags for Shift, Control, Option, Command and Fn.
        let flags = (u64::from(m.shift) << 17) | (u64::from(m.control) << 18) | (u64::from(m.alt) << 19)
            | (u64::from(m.platform) << 20) | (u64::from(m.function) << 23);
        unsafe {
            let view = ns_view as *mut Object;
            let win: *mut Object = msg_send![view, window];
            let number: isize = msg_send![win, windowNumber];
            let nil: *mut Object = std::ptr::null_mut();
            let ns_string = |text: &str| -> *mut Object {
                let s: *mut Object = msg_send![class!(NSString), alloc];
                let s: *mut Object = msg_send![s, initWithBytes: text.as_ptr() length: text.len() encoding: 4usize];
                msg_send![s, autorelease]
            };
            let letter = ns_string(&key.key);
            let characters = ns_string(key.key_char.as_deref().unwrap_or(&key.key));
            for (kind, sel) in [(10u64, true), (11u64, false)] {
                let ev: *mut Object = msg_send![class!(NSEvent),
                    keyEventWithType: kind
                    location: CGPoint::new(0., 0.)
                    modifierFlags: flags
                    timestamp: 0f64
                    windowNumber: number
                    context: nil
                    characters: characters
                    charactersIgnoringModifiers: letter
                    isARepeat: false
                    keyCode: code as u16];
                if sel {
                    // Command shortcuts normally reach the view as key equivalents.
                    let handled: objc::runtime::BOOL = if m.platform { msg_send![view, performKeyEquivalent: ev] } else { objc::runtime::NO };
                    if handled == objc::runtime::NO {
                        let _: () = msg_send![view, keyDown: ev];
                    }
                } else {
                    let _: () = msg_send![view, keyUp: ev];
                }
            }
        }
    }

    pub fn send(ns_view: usize, kind: u64, x: f32, y: f32, clicks: i64) {
        unsafe {
            let view = ns_view as *mut Object;
            let win: *mut Object = msg_send![view, window];
            let frame: CGRect = msg_send![view, frame];
            let loc = CGPoint::new(x as f64, frame.size.height - y as f64);
            let number: isize = msg_send![win, windowNumber];
            let nil: *mut Object = std::ptr::null_mut();
            let ev: *mut Object = msg_send![class!(NSEvent),
                mouseEventWithType: kind
                location: loc
                modifierFlags: super::MODS.load(std::sync::atomic::Ordering::Relaxed)
                timestamp: 0f64
                windowNumber: number
                context: nil
                eventNumber: 0isize
                clickCount: clicks
                pressure: 1.0f32];
            // the middle and right buttons: `mouseEventWithType` leaves the button
            // number 0 (left); set it on the CGEvent and rebuild the NSEvent
            let button = match kind { OTHER_DOWN | OTHER_UP | OTHER_DRAGGED => 2, RIGHT_DOWN | RIGHT_UP | RIGHT_DRAGGED => 1, _ => 0 };
            let ev: *mut Object = if button != 0 {
                unsafe extern "C" { fn CGEventSetIntegerValueField(event: *mut std::ffi::c_void, field: u32, value: i64); }
                let cg: *mut std::ffi::c_void = msg_send![ev, CGEvent];
                CGEventSetIntegerValueField(cg, 3, button); // kCGMouseEventButtonNumber
                msg_send![class!(NSEvent), eventWithCGEvent: cg]
            } else { ev };
            // Deliver straight to the view: going through `-[NSWindow sendEvent:]`
            // would require the window to be key, i.e. steal focus from the user.
            match kind {
                LEFT_DOWN => msg_send![view, mouseDown: ev],
                LEFT_UP => msg_send![view, mouseUp: ev],
                RIGHT_DOWN => msg_send![view, rightMouseDown: ev],
                RIGHT_UP => msg_send![view, rightMouseUp: ev],
                LEFT_DRAGGED => msg_send![view, mouseDragged: ev],
                RIGHT_DRAGGED => msg_send![view, rightMouseDragged: ev],
                OTHER_DOWN => msg_send![view, otherMouseDown: ev],
                OTHER_UP => msg_send![view, otherMouseUp: ev],
                OTHER_DRAGGED => msg_send![view, otherMouseDragged: ev],
                _ => msg_send![view, mouseMoved: ev],
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn ns_view_of(window: &Window) -> Option<usize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::AppKit(h) = HasWindowHandle::window_handle(window).ok()?.as_raw() else { return None };
    Some(h.ns_view.as_ptr() as usize)
}

/// The script driver (`app::devtools::start`), handed over at launch: a window opened below the shell
/// (the component gallery's) starts the script through here.
static DRIVER: std::sync::OnceLock<fn(&mut Window, &mut App)> = std::sync::OnceLock::new();
pub fn set_driver(start: fn(&mut Window, &mut App)) { let _ = DRIVER.set(start); }
pub fn start(window: &mut Window, cx: &mut App) { if let Some(start) = DRIVER.get() { start(window, cx) } }
