#![recursion_limit = "512"]
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
// std calls that panic in a browser (clippy.toml); natively web_time is std, so only here.
#![cfg_attr(target_family = "wasm", deny(clippy::disallowed_methods))]

pub(crate) const APP_ID: &str = "com.s1dashu.quietmd";

/// The tests never reach the system keychain nor this computer's cloud sign-in: `fdl_core` is a plain
/// dependency here (its `cfg!(test)` is false), so without `QUIET_CLOUD_HOME` a test's cloud home is the
/// real one and its token goes to the keychain, which asks for the password each time the test binary
/// is rebuilt (signed anew). Set before `main`, while the process has one thread; so is what a change of
/// preferences does in the window (`settings::install`, as `main` does first).
#[cfg(test)]
#[used]
#[cfg_attr(target_vendor = "apple", unsafe(link_section = "__DATA,__mod_init_func"))]
#[cfg_attr(any(target_os = "linux", target_os = "android"), unsafe(link_section = ".init_array"))]
#[cfg_attr(windows, unsafe(link_section = ".CRT$XCU"))]
static TEST_CLOUD_HOME: extern "C" fn() = {
    extern "C" fn set() {
        if std::env::var_os("QUIET_CLOUD_HOME").is_none_or(|v| v.is_empty()) {
            let home = std::env::temp_dir().join(format!("quiet-test-cloud-{}", std::process::id()));
            unsafe { std::env::set_var("QUIET_CLOUD_HOME", home) }
        }
        settings::install();
    }
    set
};

mod app;
mod agent_connect;
mod agent_context;
mod agent_panel;
#[cfg(unix)]
mod big_alloc;
#[cfg(not(target_family = "wasm"))]
mod render;
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
mod window_control;
mod bidi;
mod board;
#[cfg(unix)]
#[global_allocator]
static ALLOC: big_alloc::Alloc = big_alloc::Alloc;
mod shared_store;
mod quick_note;
mod assets;
mod changelog;
mod releases;
mod guides;
mod graph;
mod clipboard;
mod hotpatch;
mod cloud;
#[cfg(feature = "devtools")]
mod devtools;
/// Without the `devtools` feature (release builds) nothing reads FDL_SCRIPT;
/// only the built-in release self-test (`selftest.rs`) runs unattended.
#[cfg(not(feature = "devtools"))]
mod devtools {
    pub static RENDER_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    pub fn scripted() -> bool { selftest_phase().is_some() }
    pub const SELFTEST_PHASE_ENV: &str = "QUIET_MD_SELF_TEST";
    pub fn selftest_phase() -> Option<u8> {
        static PHASE: std::sync::OnceLock<Option<u8>> = std::sync::OnceLock::new();
        *PHASE.get_or_init(|| std::env::var(SELFTEST_PHASE_ENV).ok().and_then(|p| p.parse().ok()).filter(|p| (1..=2).contains(p)))
    }
    pub fn mark(_: &str) {}
    pub fn set_driver(_: fn(&mut gpui::Window, &mut gpui::App)) {}
    pub fn start(_: &mut gpui::Window, _: &mut gpui::App) {}
    pub fn parked(options: gpui::WindowOptions, _: &gpui::App) -> gpui::WindowOptions { options }
    pub fn take_pick() -> Option<Vec<std::path::PathBuf>> { None }
    pub fn file_drag() -> bool { false }
    pub fn rows_begin(_: &gpui::Window) {}
    pub fn row_probe(_: impl Into<gpui::SharedString>) -> Option<gpui::AnyElement> { None }
    pub fn anchor_probe(_: impl Into<gpui::SharedString>) -> Option<gpui::AnyElement> { None }
    pub fn frame_begin() {}
    pub fn span(_: &'static str) -> Option<()> { None }
    pub fn parks() -> bool { false }
    pub fn hide_cursor(cx: &mut gpui::App) { cx.hide_cursor_until_mouse_moves(); }
    pub fn before_windows() {}
}
mod design;
mod disk_watch;
mod disk_poll;
mod docinfo;
mod copy_path;
mod command_palette;
mod docmenu;
mod editor;
mod rich_text;
mod emoji_style;
mod highlight;
#[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
mod mirror_settings;
mod folder_page;
mod folder_table;
mod masonry;
mod html;
mod input;
mod logging;
mod crash;
mod modes;
mod spelling;
mod typewriter;
mod zoom;
mod import_sources;
mod nav_history;
#[cfg(target_os = "macos")]
mod native_header;
#[cfg(not(target_os = "macos"))]
#[path = "native_header_fallback.rs"]
mod native_header;
mod mermaid;
#[cfg(test)]
mod installer_tests;
mod on_top;
mod focus;
mod regions;
mod reminders;
mod tree_keys;
mod page_keys;
mod printing;
mod reduce_motion;
mod search;
mod comments_page;
mod assets_page;
mod phone;
mod platform;
mod curl;
mod phone_nav;
mod siyuan;
#[cfg(not(target_family = "wasm"))]
mod selftest;
#[cfg(target_family = "wasm")]
mod selftest {
    pub fn start(_: &mut gpui::Window, _: &mut gpui::App) {}
}
mod sidebar;
mod sidebar_batch;
mod sidebar_slide;
mod local_files;
mod show_aside;
mod loading;
mod local_folders;
mod folder_zip;
mod lock_ui;
mod external_link;
#[cfg(any(windows, target_os = "linux", test))]
mod single_instance;
mod tray;
#[cfg(windows)]
mod toast;
mod autostart;
mod sidebar_drag;
mod sidebar_tree;
mod sidebar_drop;
mod folder_card;
mod folders;
mod folder_tops;
mod file_history;
mod pin_drag;
mod profile;
mod profile_ui;
mod settings;
mod shell;
mod prefs;
mod table;
mod tabs;
mod restore;
mod templates;
mod l10n;
mod themes;
mod fonts;
mod font_classes;
mod font_downloads;
#[cfg(target_os = "ios")]
mod url_session;
#[cfg(target_os = "ios")]
mod ios_auth;
#[cfg(target_os = "ios")]
mod ios_apple;
#[cfg(target_os = "android")]
mod android;
#[cfg(not(target_family = "wasm"))]
mod gallery;
mod home_shortcuts;
mod shortcuts;
#[allow(dead_code, unused_imports)]
mod feishu_theme;
#[allow(dead_code, unused_imports)]
mod editor_theme;
#[allow(dead_code, unused_imports)]
mod editor_ui;
mod theme;
mod transfer;
mod export;
mod import_apps;
mod move_dialog;
mod trash;
mod tree;
mod entries;
mod tree_writes;
mod ui;
mod update;
mod page_order;
mod pictures;
mod urls;
mod usage;
#[cfg(target_family = "wasm")]
mod web;
#[cfg(target_family = "wasm")]
mod web_boot;
#[cfg(target_family = "wasm")]
mod web_parts;
#[cfg(target_family = "wasm")]
mod web_state;
#[cfg(target_family = "wasm")]
mod web_panel;

use fdl_core::{device, doc_kind, docxml, lang, markdown, model, palette, paste, store, time, whiteboard};

use gpui::*;

#[cfg(target_os = "macos")]
fn set_app_icon() {
    use objc::{class, msg_send, sel, sel_impl};
    use objc::runtime::Object;
    // scripts/hot.sh's instance: dx bundles no icon file (its Info.plist names one all the same), so it
    // takes the preview's, with the dev ribbon, from the binary; only a hot build carries it.
    #[cfg(feature = "hotpatch")]
    let png: &[u8] = include_bytes!("../assets/branding/app-icon-dev.png");
    #[cfg(not(feature = "hotpatch"))]
    let Some(png) = crate::assets::get("branding/app-icon-352.png") else { return };
    unsafe {
        // A bundle with its own icon keeps it (the preview's has a dev ribbon);
        // only a bare binary (`cargo run`) borrows the app icon.
        #[cfg(not(feature = "hotpatch"))]
        {
            let bundle: *mut Object = msg_send![class!(NSBundle), mainBundle];
            let key: *mut Object = msg_send![class!(NSString), stringWithUTF8String: c"CFBundleIconFile".as_ptr()];
            let own: *mut Object = msg_send![bundle, objectForInfoDictionaryKey: key];
            if !own.is_null() { return }
        }
        let data: *mut Object = msg_send![class!(NSData), dataWithBytes:png.as_ptr() length:png.len()];
        let image: *mut Object = msg_send![class!(NSImage), alloc];
        let image: *mut Object = msg_send![image, initWithData:data];
        if !image.is_null() {
            // AppKit draws the icon into a bitmap at the image's size in points
            // and keeps it: the 1024 px PNG reads as 1024 pt, 2048² px (32 MB)
            // on a Retina screen. The Dock shows at most 256 pt.
            let _: () = msg_send![image, setSize: core_graphics::geometry::CGSize::new(256., 256.)];
            let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
            let _: () = msg_send![app, setApplicationIconImage:image];
            let _: () = msg_send![image, release];
        }
    }
}

/// The main window's options: at `at`, else at the remembered spot on its own
/// display, clamped into the work area.
pub(crate) fn main_window_options(scripted: bool, at: Option<Bounds<Pixels>>, cx: &mut App) -> WindowOptions {
    // Scripted dev runs must not steal keyboard focus from whatever the
    // user is typing into.
    let (display_id, mut bounds) = match at { Some(at) => (None, at), None => quick_note::main_window_bounds(cx) };
    let maximized = at.is_none() && quick_note::main_window_maximized(cx);
    // A half-point origin (an odd leftover height) makes AppKit grow the
    // window by a point when it aligns the frame to pixels.
    bounds.origin = bounds.origin.map(|v| v.round());
    WindowOptions {
        window_bounds: Some(if maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) }),
        // The frame is measured from that display's own top-left corner, so the
        // window has to be opened on it: anywhere else that number means
        // somewhere on another screen (#253).
        display_id,
        window_background: crate::theme::window_background(),
        app_id: Some(crate::APP_ID.into()),
        window_decorations: if cfg!(target_os = "linux") { Some(WindowDecorations::Client) } else { None },
        titlebar: Some(TitlebarOptions {
            title: Some("Quiet".into()),
            appears_transparent: cfg!(any(target_os = "macos", target_os = "windows")),
            traffic_light_position: Some(crate::focus::lights_at()),
        }),
        window_min_size: Some(size(px(crate::design::DOC_MIN_W), px(480.))),
        // AppKit does not drag from the transparent title bar: the app marks its
        // own drag areas (ui::TitleBarExt) and moves the window itself.
        app_owns_titlebar_drag: true,
        // GPUI caps a window at 30 frames a second in Low Power Mode by default, and scrolling
        // stutters (#655). Frames are drawn only when something changes, so this costs nothing
        // while idle; the cap for inactive windows and the one under thermal pressure stay.
        low_power_frame_interval: None,
        focus: !scripted,
        ..Default::default()
    }
}

/// The main window, at `at` or else the remembered spot.
pub(crate) fn open_main_window(scripted: bool, at: Option<Bounds<Pixels>>, cx: &mut App) {
    let mut options = main_window_options(scripted, at, cx);
    // Opened for a link that asks to stay behind (`quiet open`): no keyboard, not in front on Windows.
    if local_files::opening_behind() { options.focus = false }
    let options = devtools::parked(options, cx);
    let open = app::open_workspace(options, |window, cx| {
        devtools::start(window, cx);
        selftest::start(window, cx);
        cx.new(|cx| app::Workspace::new(window, cx))
    }, cx);
    cx.spawn(async move |_| { open.await.expect("open window"); }).detach();
}

/// Everything that needs the library, then the main window.
/// `opening` hands over the top-level folders: the desktop's waits for its thread.
fn start(existed: bool, scripted: bool, background: bool, opening: impl FnOnce() -> (fdl_core::top_folders::TopFolders, Option<(std::path::PathBuf, anyhow::Error)>), incoming: local_files::Incoming, cx: &mut App) {
    use fdl_core::perf;
    perf::mark("start");
    changelog::startup(existed);
    perf::timed("shortcuts", || shortcuts::init(cx));
    // No top-level folder is fatal: one that can't be opened shows as such in the sidebar.
    let (tops, failed) = perf::timed("opening.wait", opening);
    perf::timed("store", || cx.set_global(shared_store::SharedStore::with_top_folders(tops)));
    let mut moved = vec![];
    cx.global::<shared_store::SharedStore>().each(|s| moved.extend(s.migrated.take()));
    for r in moved { changelog::migrated(&r); }
    // The top-level folder in front brings its own look (W21).
    perf::timed("top_switched", || app::settings::top_switched(cx));
    // The web build has no global shortcut to register; a scripted run takes ⌘⇧N but registers none.
    if !cfg!(target_family = "wasm") { perf::timed("quick_note", || app::quick_note::install(cx, !scripted)); }
    perf::timed("menus", || app::set_menus(cx));
    app::update::host();
    perf::timed("update.init", || update::init(cx));
    cloud::on_ask(app::cloud::answer);
    #[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
    let _ = cloud::SYNCED.set(mirror_settings::synced);
    external_link::on_follow(app::local_files::follow);
    app::Workspace::host_views();
    perf::timed("cloud.init", || cloud::init(cx));
    perf::timed("usage.init", || usage::init(cx));
    perf::timed("crash.init", || crash::init(cx));
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    if !scripted { agent_connect::prefetch_panel_web(); }
    devtools::set_driver(app::devtools::start);
    devtools::before_windows();
    // Started at login (autostart, #486): no window, only the tray icon or the Dock, unless something
    // needs saying (the library couldn't be made) or there is nowhere else to find it (no tray).
    let quiet = background && failed.is_none() && (cfg!(target_os = "macos") || tray::keeps_running());
    if quiet { logging::write("started at login: no window") }
    // Started to open files too: they come in its tabs once it has listed its folders (`Incoming::deliver`).
    else { perf::timed("window.open", || open_main_window(scripted, None, cx)) }
    // A synced library (or one used elsewhere) moves to real folders only once the user agrees.
    if let store::MigrationState::NeedsConsent(r) = store::Store::migration_state(&store::Store::active_dir()) && crate::prefs::migrate_ask_due()
        && let Some(ws) = cx.windows().into_iter().find_map(|w| crate::app::Win::of(w, cx)) {
        let _ = ws.update(cx, |w, _, cx| { w.confirm = Some(app::Confirm::Migrate(r)); cx.notify(); });
    }
    if let Some((at, err)) = failed && let Some(ws) = cx.windows().into_iter().find_map(|w| crate::app::Win::of(w, cx)) {
        let _ = ws.update(cx, |w, _, cx| { w.confirm = Some(app::session::top_folders::library_failed(at, &err)); cx.notify(); });
    }
    perf::timed("incoming", || incoming.deliver(cx));
    app::session::top_folders::follow_folder_list(cx);
    perf::mark("started");
    // In an agent's panel: what the page asks for and what the host is told (agent_panel.rs).
    #[cfg(target_family = "wasm")]
    if platform::embedded() { app::agent_panel::start(cx); }
}

/// Fonts, keys, preferences and theme: the same for the desktop and the web build.
pub(crate) fn init_app(cx: &mut App) {
    // The editor and fields hide the pointer themselves while typing
    // (`pointer_hidden`); GPUI would also hide it for shortcuts.
    cx.set_cursor_hide_mode(CursorHideMode::Never);
    // GPUI Kit's globals and keys before ours (theirs live in their own key contexts)
    use fdl_core::perf;
    perf::timed("kit", || design::kit::init(cx));
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    editor::emoji::load_font(cx);
    perf::timed("fonts.math", || rich_text::math::load_fonts(cx));
    perf::timed("fonts.downloads", || font_downloads::init(cx));
    perf::timed("fonts.board", || board::fonts::load(cx));
    editor::image::init_pictures(cx);
    let keys = perf::span("keys");
    input::bind_keys(cx);
    editor::keymap::bind_keys(cx);
    editor::image::bind_keys(cx);
    app::bind_keys(cx);
    // after the window's keys, which have no context (they match as deep as anything; the later
    // binding wins a tie): on a board ⌘[ ⌘] are its layers, not 后退 / 前进, ⌘↑ a flowchart node,
    // not 上层文件夹, ⌘+ ⌘− ⌘0 its zoom, and off the Mac Alt+arrows walk its nodes, not the history
    board::bind_keys(cx);
    board::bind_late_keys(cx);
    regions::bind_keys(cx);
    command_palette::bind_keys(cx);
    graph::bind_keys(cx);
    drop(keys);
    perf::timed("prefs", crate::prefs::load);
    settings::apply_appearance(&crate::prefs::prefs().appearance);
    settings::sync_dark(cx);
    perf::timed("theme", || themes::load(&crate::prefs::prefs().theme_id(), false, || cx.text_system().all_font_names()));
    perf::timed("emoji_style", || emoji_style::init(cx));
    perf::timed("check_fonts", || settings::check_fonts(cx));
    cx.observe_global::<font_downloads::Changed>(app::settings::font_changed).detach();
    cx.observe_global::<crate::prefs::Changed>(app::settings::prefs_changed).detach();
    shell::set_asker(|h, ask, cx| if let Some(h) = crate::app::Win::of(h, cx) { let _ = h.update(cx, |w, window, cx| w.ask(&ask, window, cx)); });
}

#[cfg(target_family = "wasm")]
fn main() { web::main() }

/// The `quiet` command line when this binary runs as it: the app ships one binary, not two
/// (docs/performance/size-2026-12-10.md). macOS: `Contents/MacOS/quiet` is a link to this one,
/// so the name it was started by says so. Windows: quiet.exe (crates/cli-shim), a console
/// program, starts this one with `--cli` first and hands it its console.
#[cfg(any(target_os = "macos", windows))]
fn cli_args() -> Option<Vec<String>> {
    let mut args = std::env::args_os();
    let named = args.next().and_then(|a| std::path::Path::new(&a).file_stem().map(|s| s.eq_ignore_ascii_case("quiet"))).unwrap_or(false);
    let rest: Vec<String> = args.map(|a| a.to_string_lossy().into_owned()).collect();
    (named || rest.first().is_some_and(|a| a == "--cli")).then_some(rest)
}

#[cfg(not(target_family = "wasm"))]
fn main() {
    fdl_core::perf::mark("main");
    settings::install();
    // The restart into an update's helper (Windows), started by the copy that quits.
    #[cfg(windows)]
    if let Some(rest) = std::env::args_os().nth(1).filter(|a| a == "--update-swap").map(|_| std::env::args_os().skip(2).collect::<Vec<_>>()) { std::process::exit(update::swap_main(&rest)) }
    #[cfg(any(target_os = "macos", windows))]
    if let Some(args) = cli_args() { quiet_cli::main(args) }
    // 打印 and 下载为 › PDF's helper on Linux (printing/webkit.rs), started by the app.
    #[cfg(target_os = "linux")]
    if std::env::args().nth(1).is_some_and(|a| a == printing::webkit::FLAG) { std::process::exit(printing::webkit::helper_main(&std::env::args().skip(2).collect::<Vec<_>>())) }
    // `--self-test`: runs the built-in release checks in launches of its own.
    if let Some(code) = selftest::command() { std::process::exit(code) }
    fdl_core::perf::timed("logging", logging::init);
    // A structured record of a panic too (and the handlers for crashes that are not panics).
    crash::install();
    hotpatch::start();
    // the design system's 组件库 panel alone: no library, no main window (src/gallery)
    if gallery::wanted() { devtools::set_driver(app::devtools::start); return gallery::run(); }
    // `quiet render`: one document drawn into a PNG, nothing on screen, then quit (src/render.rs)
    if let Some(r) = render::wanted() { return render::run(r); }
    let scripted = devtools::scripted();
    // Markdown files opened from the Finder or the command line are edited in place.
    let incoming = local_files::Incoming::from_args();
    // Windows and Linux start a copy for each file opened: the one running takes them (#436).
    #[cfg(any(windows, target_os = "linux"))]
    if !scripted {
        // Started with nothing (the Start menu, a second launch), it brings the running copy's window forward,
        // which may be only an icon in the tray.
        let handoff = incoming.handoff();
        // Started at login while one runs (it was started by hand first): nothing to show.
        let nothing = if autostart::at_login() { single_instance::HERE } else { single_instance::SHOW };
        if single_instance::hand_over(&if handoff.is_empty() { vec![nothing.into()] } else { handoff }) { return }
        single_instance::listen();
    }
    // No single-instance guard: copies may share a library (builds tested
    // side by side; only files opened go to one running, `single_instance`).
    // `Store` rereads an index another copy rewrote before writing its own,
    // and `guides` seeds a new library only once.
    // The store asks the system whether a library is in iCloud through this.
    #[cfg(target_os = "macos")]
    store::set_ubiquity_probe(import_sources::ubiquitous);
    // Other devices' conflict notes name this one "iPhone" / "iPad", not "iOS 15df".
    #[cfg(target_os = "ios")]
    if let Some(m) = ios_auth::device_model() { device::set_device_name(&m) }
    let root = store::Store::legacy_dir();
    let fixed = std::env::var_os("QUIET_MD_HOME").is_some();
    logging::write(&format!("library {}", root.display()));
    // The top-level folders: a folders.json (even an empty one: every folder removed) or the
    // library builds before it used means this computer has been here
    // before, and can show 更新日志.
    let existed = (!fixed && fdl_core::vfs::PathExt::fs_exists(fdl_core::top_folders::TopFolders::list_file().as_path())) || guides::seeded(&root).unwrap_or(false);
    // A first launch goes straight in: the default library (an old `Quiet.md`
    // is kept, `Store::default_in`) gets the guides and becomes a top-level
    // folder; the window opens on its first guide (`open_start`). That and
    // opening the top-level folders (the guides come in the current format,
    // so a new library has nothing to upgrade) run beside GPUI's own
    // start-up, which takes longer; `start` waits for them.
    // iOS holds only the account's cloud folders (`cloud::sync_first`): no library of its own, no guides.
    let local = !cloud::sync_first() || fixed;
    // FDL_SEED: a script on an empty library starts as a first launch does (tools/harness/sidebar_open.py)
    let seed = local && (fixed || !existed) && (!scripted || selftest::active() || (cfg!(feature = "devtools") && std::env::var_os("FDL_SEED").is_some()));
    let first = local && !existed && !scripted && !fixed;
    let chinese = seed && crate::prefs::prefs().lang() == crate::l10n::Lang::Zh;
    fdl_core::perf::mark("opening");
    let opening = std::thread::Builder::new().name("opening".into()).spawn(move || {
        let mut failed = None;
        if seed && let Err(err) = fdl_core::perf::timed("opening.guides", || guides::initialize(&root, chinese)) {
            // First launch refused in Documents (#660: Windows' 受控文件夹访问, an antivirus) opens anyway and
            // asks where else (`Confirm::LibraryFailed`); nothing is written down, so the next launch tries again.
            if !first { logging::fatal(&format!("无法初始化文档库 / Could not set up the library at {}", root.display()), &err) }
            logging::write(&format!("ERROR could not set up the library at {}: {err:#}", root.display()));
            failed = Some((root.clone(), err));
        }
        let mut tops = fdl_core::perf::timed("opening.tops", fdl_core::top_folders::TopFolders::load);
        // First launch's library is a top-level folder even beside a list older builds left.
        if first && failed.is_none() { let _ = tops.add(&root); }
        (tops, failed)
    }).expect("start the library's thread");
    // Whether closing the last window quits is decided below (on_window_closed: macOS and the tray keep running).
    let app = fdl_core::perf::timed("gpui.app", || platform_application().with_assets(assets::Assets).with_quit_mode(gpui::QuitMode::Explicit));
    let urls = incoming.clone();
    app.on_open_urls(move |u| urls.push_urls(u));
    // macOS keeps running after ⌘W closes the last window (quick notes stay
    // available); clicking the Dock icon then brings the main window back.
    // A file opened from the Finder may come with the reopen: `Incoming::deliver` opens the window then.
    app.on_reopen(|cx| {
        cx.spawn(async |cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
            cx.update(|cx| if cx.windows().is_empty() { open_main_window(false, None, cx) });
        }).detach();
    });
    let launch = move |cx: &mut App| {
        fdl_core::perf::mark("launch");
        #[cfg(target_os = "macos")]
        fdl_core::perf::timed("app_icon", set_app_icon);
        fdl_core::perf::timed("init_app", || init_app(cx));
        hotpatch::watch(cx);
        // `quiet window`: the CLI's own channel to the windows
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        window_control::listen(cx);
        // The settings may have been read before the system could take the long-press items.
        home_shortcuts::install();
        #[cfg(target_os = "android")]
        app::android::install_back();
        let quick_enabled = !scripted;
        // macOS says so in the launch event, read now while the app finishes launching.
        let background = !scripted && autostart::at_login();
        // Started for `quiet open` without --focus (links asking to stay behind, on the command line on
        // Windows and Linux): the window opens without the keyboard and the app is not activated.
        if local_files::came_behind() { local_files::open_behind() }
        // Before `start`: whether there is a tray decides whether a login start opens a window.
        let _ = tray::HANDLE.set(app::tray::handle);
        fdl_core::perf::timed("tray", || tray::init(cx));
        start(existed, scripted, background, move || opening.join().unwrap_or_else(|e| std::panic::resume_unwind(e)), incoming, cx);
        cx.on_window_closed(move |cx, _| {
            if !cx.windows().is_empty() || quick_enabled && cfg!(target_os = "macos") { return }
            // Windows and Linux: on in the tray, unless switched off or there is no tray (tray.rs).
            if quick_enabled && tray::keeps_running() { tray::left_running(cx) } else { cx.quit() }
        })
        .detach();
        // macOS hands a link over as the run loop starts, maybe after this: look once it has.
        if !scripted && !background {
            cx.spawn(async |cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
                cx.update(|cx| if !local_files::came_behind() { cx.activate(true) });
            }).detach();
        }
    };
    // Android's Activity owns the run loop: the app is kept and entered on each frame (src/android.rs).
    #[cfg(target_os = "android")]
    gpui_android::run_with(app, launch);
    #[cfg(not(target_os = "android"))]
    app.run(launch);
    devtools::mark("ran");
}

/// This system's GPUI application.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn platform_application() -> Application {
    #[cfg(target_os = "android")]
    return gpui_android::application();
    #[cfg(not(target_os = "android"))]
    gpui_platform::application()
}
