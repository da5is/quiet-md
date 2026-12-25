//! Cloud sync on the desktop (docs/design/cloud-sync.md §6.3, §7, §8): one
//! [`Cloud`] global that the interface reads and asks things of. The runtime
//! behind it (a sync loop per folder, file watching, the live feed) is
//! [`runtime`], its glue to the app `desktop`, the browser sign-in [`auth`];
//! what it shares with `quiet sync` (the session in the keychain, the links,
//! one sync of a folder) is `fdl_core::remote::cloud::local`.
//!
//! The interface never talks to the service: it reads [`Cloud::status`]
//! (re-rendering on `cx.observe_global::<Cloud>`) and calls the actions
//! below, which return at once and report through the status.
//!
//! `QUIET_CLOUD_FAKE=<state>` fills the status with a made-up one and makes
//! the actions play along without a network, for building and checking the
//! interface: `signed-out`, `signing-in`, `synced`, `syncing`, `attention`,
//! `offline`, `expired`, `full`. `QUIET_CLOUD_API` points the runtime at another
//! service (staging: `https://staging.api.quiet.md`).


#[cfg(not(target_family = "wasm"))]
mod auth;
#[cfg(not(target_family = "wasm"))]
mod desktop;
#[cfg(not(target_family = "wasm"))]
mod runtime;
#[cfg(not(target_family = "wasm"))]
mod twins;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod e2ee;
#[cfg(target_family = "wasm")]
pub mod web;
#[cfg(not(target_family = "wasm"))]
use desktop as backend;
#[cfg(target_family = "wasm")]
use web as backend;

pub mod ui;

/// Who vouches for the person when signing in: Google, Apple, or a code sent to their email
/// (asked for and typed in the app, `ui::email`; the web client's own pages on app.quiet.md).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider { Google, Apple, Email }

impl Provider {
    pub fn parse(s: &str) -> Option<Provider> { match s { "google" => Some(Provider::Google), "apple" => Some(Provider::Apple), "email" => Some(Provider::Email), _ => None } }
    pub fn id(self) -> &'static str { match self { Provider::Google => "google", Provider::Apple => "apple", Provider::Email => "email" } }
}

use fdl_core::object_model::FileVersion;
use fdl_core::remote::cloud::api::{Library, Usage};
use fdl_core::remote::cloud::conflict::Conflict;
use fdl_core::remote::cloud::status::*;
use gpui::{App, AppContext as _, BorrowAppContext as _, Global, Task};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// What is left of end-to-end encryption to do (cloud-e2ee-removal.md): 输入恢复码 for a folder still encrypted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum E2eeAct {
    /// The account's recovery code, typed: the keys open for this run, and the folders are made plaintext.
    Recover(String),
}

pub use crate::editor::conflict_bar::Keep;

pub struct Cloud {
    status: CloudStatus,
    pub(crate) fake: bool,
    /// Conflict records per folder, read when a sync settles or a pick is made (reading them each time
    /// would be slow), and the files they are on, for the sidebar's dot.
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    conflicts: HashMap<String, Vec<fdl_core::remote::cloud::conflict::Pending>>,
    conflicted: std::collections::HashSet<PathBuf>,
    /// The site's demo (wasm, not the web client): nothing behind the interface.
    off: bool,
    /// Where 设置 › 同步 is: its home or one of its pages, and which of the home's folded rows are open.
    view: ui::page::View,
    /// Folders here not syncing that are one of the cloud's (key → library, `local::pair`), and what they
    /// were found from (asked again only when that changes).
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pairs: (String, std::collections::BTreeMap<String, String>),
    /// The sidebar's explanation open: in which window, for which top-level folder, hung where.
    pop: Option<(gpui::AnyWindowHandle, String, gpui::Point<gpui::Pixels>)>,
}

impl Global for Cloud {}

/// What sync asks of the windows, which it doesn't hold: the window's side does it
/// (`app::cloud::answer`, given at the start). Each answers whether a window took it.
// some from the desktop's sync alone, some from the web client's
#[allow(dead_code)]
pub enum Ask {
    /// Whether a window is open to show things in.
    Open,
    /// Said in the front window.
    Toast(crate::design::Toast),
    /// Every window saves what it holds; `in_use`: sync is about to look at the files, and a
    /// 数据库 cell being typed in stays open.
    Flush { in_use: bool },
    /// A phone's folder that left the cloud leaves the sidebar.
    DropRemoved(String),
    /// A library downloaded into this folder goes in the sidebar, as one picked in 添加文件夹.
    AddDownload(PathBuf),
    /// Folder `key` took the name `name` (a twin put away for it).
    RenameTop { key: String, name: String },
    /// Every window lists folder `key` again where it now is.
    TopRenamed(String),
    /// 设置 › 同步 in front.
    OpenSync,
    /// The web client's session ended with these files not synced: clear them, or not.
    ClearBrowser(Vec<String>),
    /// The first download is listed: every window takes it.
    Loaded(crate::shared_store::Rows),
    /// The folder made opens.
    OpenFolder(String),
    /// Asked of this window rather than the one in front (`ui::act`), once what is under way there is done.
    In(gpui::AnyWindowHandle, Box<Ask>),
    /// Something was picked in sync's interface: the row's menu it came from goes, and the window is drawn again.
    Acted,
    /// 用邮箱登录 (`link`: 添加邮箱), its dialog.
    SignInEmail { link: bool },
    /// 输入恢复码, its dialog.
    RecoverWords,
    /// A confirm over the window.
    Confirm(Confirm),
    /// 设置 › 同步 (`open`: brought in front, else as it is) on page `sub`, at its top; 云端空间 counts its
    /// space as it opens, and what this device has unused.
    ShowSync { open: bool, sub: Option<ui::page::Sub> },
    /// 设置 › 关于, after an update was asked for.
    Update,
    /// A ⋯ menu of 设置 › 同步 hung at `at` (toggled by `id`): its rows' acts, the last red when `danger`.
    Menu { id: gpui::SharedString, at: gpui::Bounds<gpui::Pixels>, items: Vec<(String, ui::Act)>, danger: bool },
    /// The file at `path` in top-level folder `key` opens (its row of that folder's).
    OpenFile { key: String, path: String },
    /// That file opens with its conflict bars up, the first in view.
    OpenConflict { key: String, path: String },
    /// A conflict was settled: the open page's bars are read again.
    Settled,
    /// 镜像 of folder `key`, its form.
    Mirror(String),
    /// 检查未使用资源 of the folder at this path.
    CheckUnused(PathBuf),
}

/// What sync's interface asks the person to confirm (`Ask::Confirm`).
#[derive(Clone, Debug)]
pub enum Confirm {
    /// A 云端空间 confirm.
    Space(ui::space::Ask),
    /// 删除账号 of this address.
    DeleteAccount(String),
    /// 从云端删除 folder `key` named `name`.
    RemoveFromCloud(String, String),
    /// 从这台电脑移除 folder `key` named `name`.
    RemoveHere(String, String),
    /// 更换密钥 of one's own server.
    RotateKey,
    /// 清空回收站 of folder `key` named `name`.
    EmptyTrashOf(String, String),
}
static ANSWER: std::sync::OnceLock<fn(Ask, &mut App) -> bool> = std::sync::OnceLock::new();
/// What follows a folder's finished sync (`mirror_settings::synced`: its mirror pushed), given at
/// the start.
#[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
pub static SYNCED: std::sync::OnceLock<fn(&str, &mut App)> = std::sync::OnceLock::new();
/// The window's side, given once at the start.
pub fn on_ask(answer: fn(Ask, &mut App) -> bool) { let _ = ANSWER.set(answer); }
/// `a` done by the windows: false with none open (or nobody answering, as in a test).
pub fn ask(a: Ask, cx: &mut App) -> bool { ANSWER.get().is_some_and(|f| f(a, cx)) }

pub fn init(cx: &mut App) {
    let fake = std::env::var("QUIET_CLOUD_FAKE").ok();
    let status = fake.as_deref().map(fake_status).unwrap_or_default();
    let off = cfg!(target_family = "wasm") && !crate::platform::web_client();
    cx.set_global(Cloud { status, fake: fake.is_some(), conflicts: HashMap::new(), conflicted: Default::default(), off, view: Default::default(), pairs: Default::default(), pop: None });
    if fake.is_none() && !off { backend::init(cx) }
}

/// Nothing works without sync here (iOS, as the web client): the app opens on signing in, then on
/// the account's folders (`ui::mobile`), and holds only folders from the cloud.
pub fn sync_first() -> bool { cfg!(mobile) }

/// The phone apps are offered (12-14, the user: 「下个版本帮我把移动端的入口暂时隐藏掉吧，我们再迭代迭代再放出来」):
/// off, the desktop and the web send no one to a phone — no QR codes to scan, no 「在电脑或手机上」; 添加设备
/// adds a computer. The phone apps themselves are as they were ([`phones_shown`]).
pub const MOBILE_PUBLIC: bool = false;
/// What 设置 › 同步 says about phones shows: the phone apps offered, or this is one.
pub fn phones_shown() -> bool { MOBILE_PUBLIC || cfg!(mobile) }

/// Whether the ways to start using a server of one's own show (cloud-self-host.md): deploying, connecting,
/// a scanned 添加设备 code or `quietmd://` link, 添加设备 itself. On since 0.2.8; `QUIET_SELFHOST=0` hides
/// them (in the web client `?selfhost=0` once, kept in localStorage; `?selfhost=1` shows them again).
/// A device already on its own server keeps it, and can go back to Quiet's.
pub fn selfhost_entries() -> bool {
    #[cfg(not(target_family = "wasm"))]
    { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var("QUIET_SELFHOST").map_or(true, |v| v != "0")) }
    #[cfg(target_family = "wasm")]
    {
        let Some(w) = web_sys::window() else { return true };
        let Some(s) = w.local_storage().ok().flatten() else { return true };
        let q = w.location().search().unwrap_or_default();
        if q.contains("selfhost=0") { let _ = s.set_item("quiet.selfhost", "0"); }
        if q.contains("selfhost=1") { let _ = s.remove_item("quiet.selfhost"); }
        s.get_item("quiet.selfhost").ok().flatten().as_deref() != Some("0")
    }
}

/// Runs the backend's action (the desktop's runtime, or the web client's worker) unless the
/// status is made up or nothing is behind it (the site's demo).
macro_rules! real {
    ($cx:expr, $body:expr) => {{
        if !$cx.global::<Cloud>().fake && !$cx.global::<Cloud>().off { $body; }
    }};
}

// The interface (src/cloud/ui, its own line of work) is what calls most of these.
#[allow(dead_code)]
impl Cloud {
    pub fn status(cx: &App) -> &CloudStatus { &cx.global::<Cloud>().status }

    /// 设置 › 同步's page and folds (`ui::page::View`).
    pub fn view(cx: &App) -> ui::page::View { cx.global::<Cloud>().view }
    pub fn set_view(cx: &mut App, f: impl FnOnce(&mut ui::page::View)) { cx.update_global::<Cloud, _>(|c, _| f(&mut c.view)) }
    /// The sidebar's explanation open (`ui::sidebar`): its window, folder and place.
    pub fn pop(cx: &App) -> Option<&(gpui::AnyWindowHandle, String, gpui::Point<gpui::Pixels>)> { cx.try_global::<Cloud>()?.pop.as_ref() }
    pub fn set_pop(pop: Option<(gpui::AnyWindowHandle, String, gpui::Point<gpui::Pixels>)>, cx: &mut App) { if cx.has_global::<Cloud>() { cx.update_global::<Cloud, _>(|c, _| c.pop = pop) } }

    /// The folder's sync, if sync is on for it.
    pub fn folder<'a>(key: &str, cx: &'a App) -> Option<&'a FolderSync> { Self::status(cx).folders.iter().find(|f| f.key == key && f.library.is_some()) }

    /// A made-up status (`QUIET_CLOUD_FAKE`) lends its folders' states to the sidebar's top-level
    /// folders `tops` (key, name), in order, as 设置 › 同步 does, so a harness run shows each mark.
    pub fn is_fake(cx: &App) -> bool { cx.global::<Cloud>().fake }
    pub fn lend_fake(tops: &[(String, String, PathBuf, Option<String>)], cx: &mut App) {
        let c = cx.global::<Cloud>();
        if !c.fake || c.status.folders.iter().zip(tops).all(|(f, t)| f.key == t.0) { return }
        let tops: Vec<(String, String)> = tops.iter().map(|t| (t.0.clone(), t.1.clone())).collect();
        Self::set(cx, |s| for (f, t) in s.folders.iter_mut().zip(&tops) {
            let old = f.library.take();
            (f.key, f.name) = t.clone();
            f.library = old.map(|_| format!("lib-{}", f.key));
        });
    }

    fn set(cx: &mut App, f: impl FnOnce(&mut CloudStatus)) { cx.update_global::<Cloud, _>(|c, _| f(&mut c.status)) }

    /// Opens Google's page in the browser; the status goes SigningIn, then SignedIn
    /// (or back to SignedOut with [`Cloud::sign_in_error`] saying why).
    pub fn sign_in(cx: &mut App) { Self::sign_in_with(Provider::Google, cx) }
    /// Sign in with Apple (iOS: the system's sheet; elsewhere app.quiet.md's page in the browser);
    /// the status goes as with [`Cloud::sign_in`].
    pub fn sign_in_apple(cx: &mut App) { Self::sign_in_with(Provider::Apple, cx) }
    pub fn sign_in_with(provider: Provider, cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| *s = fake_status("synced")); return }
        real!(cx, backend::sign_in(provider, cx));
    }
    /// Adds a way to sign in to the account signed in (Settings › Sync › 登录方式); the status's
    /// `adding` says so while its page or sheet is open, then `sign_ins` has it.
    pub fn add_sign_in(provider: Provider, cx: &mut App) {
        if cx.global::<Cloud>().fake {
            Self::set(cx, |s| if !s.sign_ins.iter().any(|m| m.provider == provider.id()) { s.sign_ins.push(fdl_core::remote::cloud::api::SignInMethod { provider: provider.id().into(), email: "hanmeimei@privaterelay.appleid.com".into() }) });
            return
        }
        real!(cx, backend::add_sign_in(provider, cx));
    }
    pub fn cancel_add(cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.adding = None); return }
        real!(cx, backend::cancel_add(cx));
    }
    /// Takes a way to sign in away; never the last one.
    pub fn remove_sign_in(provider: &str, cx: &mut App) {
        if cx.global::<Cloud>().fake { let p = provider.to_string(); Self::set(cx, |s| if s.sign_ins.len() > 1 { s.sign_ins.retain(|m| m.provider != p) }); return }
        real!(cx, backend::remove_sign_in(provider, cx));
    }
    /// Sends a sign-in code to `email`: the seconds until another may be asked for, or why not
    /// (`bad_email`, `rate_limited`, or words to show). The made-up states take any address.
    pub fn email_send(email: String, cx: &mut App) -> Task<Result<u64, String>> {
        if cx.global::<Cloud>().fake { return Task::ready(if email.contains('@') { Ok(60) } else { Err("bad_email".into()) }) }
        #[cfg(not(target_family = "wasm"))]
        return desktop::email_send(email, cx);
        #[cfg(target_family = "wasm")]
        { let _ = email; Task::ready(Err("unavailable".into())) }
    }
    /// The code sent to `email`: signs in (the status goes SignedIn), or with `link` adds the address
    /// to the account signed in (as [`Cloud::add_sign_in`] does). Err: `wrong` (try again), `expired`
    /// (send a new one), `rate_limited`, or words to show. The made-up states take 123456.
    pub fn email_verify(email: String, code: String, link: bool, cx: &mut App) -> Task<Result<(), String>> {
        if cx.global::<Cloud>().fake {
            if code != "123456" { return Task::ready(Err("wrong".into())) }
            if link { Self::set(cx, |s| if !s.sign_ins.iter().any(|m| m.provider == "email") { s.sign_ins.push(fdl_core::remote::cloud::api::SignInMethod { provider: "email".into(), email }) }) }
            else { Self::set(cx, |s| *s = fake_status("synced")) }
            return Task::ready(Ok(()));
        }
        #[cfg(not(target_family = "wasm"))]
        return desktop::email_verify(email, code, link, cx);
        #[cfg(target_family = "wasm")]
        { let _ = (email, code, link); Task::ready(Err("unavailable".into())) }
    }
    /// The runtime knows whether someone is signed in (it has read the keychain); made-up states always do.
    pub fn ready(cx: &App) -> bool {
        let c = cx.global::<Cloud>();
        if c.fake || c.off { return true }
        #[cfg(not(target_family = "wasm"))]
        return desktop::ready(cx);
        #[cfg(target_family = "wasm")]
        true
    }
    /// Why the last sign-in didn't work (sign-in not set up in this build, cancelled in the browser, offline …).
    pub fn sign_in_error(cx: &App) -> Option<String> { if cx.global::<Cloud>().off { None } else { backend::sign_in_error(cx) } }
    pub fn cancel_sign_in(cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| { s.account = AccountState::SignedOut; s.sync_off = true }); return }
        real!(cx, backend::cancel_sign_in(cx));
    }
    /// Forgets the session here; folders stay as they are on disk.
    pub fn sign_out(cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| { *s = CloudStatus { folders: s.folders.iter().cloned().map(|mut f| { f.library = None; f.state = SyncState::Off; f }).collect(), ..Default::default() } }); return }
        real!(cx, backend::sign_out(false, cx));
    }
    /// Signs every device of the account out, this one too; folders stay on each.
    pub fn sign_out_everywhere(cx: &mut App) {
        if cx.global::<Cloud>().fake { return Self::sign_out(cx) }
        real!(cx, backend::sign_out(true, cx));
    }
    /// The web client, its session over: the files that hadn't reached the cloud, downloaded as a zip.
    pub fn export_unsynced(_cx: &mut App) {
        #[cfg(target_family = "wasm")] web::export_unsynced();
    }
    /// The web client, its session over: this browser's copies go, then it starts over signed out.
    pub fn forget_browser(_cx: &mut App) {
        #[cfg(target_family = "wasm")] web::sign_out(false, _cx);
    }
    /// 输入恢复码 for a folder still end-to-end encrypted.
    pub fn e2ee(act: E2eeAct, cx: &mut App) {
        if cx.global::<Cloud>().fake {
            Self::set(cx, |s| match act { E2eeAct::Recover(_) => for f in &mut s.folders { if f.state == SyncState::Attention(Reason::Locked) { f.state = SyncState::Synced { at: 0 } } } });
            return
        }
        real!(cx, backend::e2ee(act, cx));
    }

    /// Signs another device out (Settings › Sync's list of where the account is signed in).
    pub fn revoke_session(id: &str, cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.devices.retain(|d| d.id != id)); return }
        real!(cx, backend::revoke_session(id, cx));
    }

    /// 设置 › 同步's 云同步 switch (`desktop::set_sync`).
    pub fn set_sync(on: bool, cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.sync_off = !on); return }
        #[cfg(not(target_family = "wasm"))]
        real!(cx, desktop::set_sync(on, cx));
        #[cfg(target_family = "wasm")]
        let _ = on;
    }

    /// Turns sync on (a first upload into a new library named like the folder) or off (files stay).
    pub fn set_folder(key: &str, on: bool, cx: &mut App) {
        if cx.global::<Cloud>().fake {
            let key = key.to_string();
            Self::set(cx, |s| if let Some(f) = s.folders.iter_mut().find(|f| f.key == key) {
                f.library = on.then(|| format!("fake-{key}"));
                f.state = if on { SyncState::Syncing { phase: Phase::FirstUpload, done: 0, total: 1, bytes: None } } else { SyncState::Off };
            });
            return
        }
        real!(cx, backend::set_folder(key, on, None, cx));
    }
    /// Turns sync on by joining `library`, one already in the cloud (the person chose it, e.g. one of the same name).
    pub fn join(key: &str, library: &str, cx: &mut App) {
        if cx.global::<Cloud>().fake { return Self::set_folder(key, true, cx) }
        real!(cx, backend::set_folder(key, true, Some(library.to_string()), cx));
    }
    /// 和云端那个分开: folder `key` goes up as a new cloud folder, the one it synced with left as it is.
    pub fn separate(key: &str, cx: &mut App) {
        if cx.global::<Cloud>().fake { return }
        real!(cx, backend::separate(key, cx));
    }
    /// A folder's 复制同步日志: the app and service, the folder's state and what its sync remembers
    /// (paths, never contents), and the sync lines of the log.
    pub fn sync_log(key: &str, cx: &App) -> String {
        let c = cx.global::<Cloud>();
        let f = c.status.folders.iter().find(|f| f.key == key);
        let mut out = format!("Quiet {} · {} {} · {}\n", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH, fdl_core::time::now_ms());
        if let Some(f) = f { out += &format!("folder: {} ({})\nstate: {:?}\n", f.name, f.key, f.state); }
        if c.fake || c.off { return out }
        out += &backend::sync_log(key, cx);
        out
    }
    /// Syncs now (one folder, or all).
    pub fn sync_now(key: Option<&str>, cx: &mut App) { real!(cx, backend::sync_now(key, cx)); }
    /// Pauses or resumes a first upload or download.
    pub fn pause(key: &str, paused: bool, cx: &mut App) { real!(cx, backend::pause(key, paused, cx)); }
    /// A library from the cloud into a new folder at `into`, added as a top-level folder.
    pub fn download(library: &str, into: PathBuf, cx: &mut App) { real!(cx, backend::download(library, into, cx)); }
    /// Settings › Sync's account pieces (the desktop's runtime; the web client asks the service from the page).
    pub fn restore(library: &str, cx: &mut App) { real!(cx, backend::restore(library, cx)); }
    pub fn start_export(history: bool, cx: &mut App) { real!(cx, backend::start_export(history, cx)); }
    pub fn download_export(id: &str, cx: &mut App) { real!(cx, backend::download_export(id, cx)); }
    pub fn delete_account(cx: &mut App) { real!(cx, backend::delete_account(cx)); }
    /// 管理空间: where the account's space goes, and letting some of it go.
    pub fn load_space(cx: &mut App) { real!(cx, backend::load_space(cx)); }
    pub fn clear_history(library: &str, cx: &mut App) { real!(cx, backend::clear_history(library, cx)); }
    pub fn purge_library(library: &str, cx: &mut App) { real!(cx, backend::purge_library(library, cx)); }
    /// 清除历史版本 by time or by file (docs/design/cloud-space.md).
    pub fn clear_space(library: &str, what: fdl_core::remote::cloud::api::ClearHistory, cx: &mut App) { real!(cx, backend::clear_space(library, what, cx)); }
    /// 云端空间's list of one folder (`all`: 查看全部, a page more each time it is asked again).
    pub fn space_list(library: &str, list: fdl_core::remote::cloud::api::SpaceList, kind: Option<fdl_core::remote::cloud::api::SpaceType>, sort: fdl_core::remote::cloud::api::SpaceSort, all: bool, cx: &mut App) {
        real!(cx, backend::space_list(library, list, kind, sort, all, cx));
    }
    pub fn close_space_list(cx: &mut App) { real!(cx, backend::close_space_list(cx)); }
    /// What this device found unused in folder `key` (library `library`).
    pub fn note_unused(library: &str, key: &str, files: Vec<(String, u64)>, cx: &mut App) { real!(cx, backend::note_unused(library, key, files, cx)); }
    /// 从云端删除 a folder of the account by its library (one not on this device): restorable for 30 days.
    pub fn remove_library(library: &str, cx: &mut App) { real!(cx, backend::remove_library(library, cx)); }
    /// A deleted file brought back from its last version in the cloud, to where it was in the folder here.
    pub fn restore_file(library: &str, path: &str, cx: &mut App) -> Task<anyhow::Result<()>> {
        if cx.global::<Cloud>().fake || cx.global::<Cloud>().off { return Task::ready(Ok(())) }
        backend::restore_file(library, path, cx)
    }
    /// Removes the folder's library from the cloud (restorable for 30 days from the account page); the folder stays here.
    pub fn remove_from_cloud(key: &str, cx: &mut App) {
        if cx.global::<Cloud>().fake { return Self::set_folder(key, false, cx) }
        real!(cx, backend::remove_from_cloud(key, cx));
    }
    /// For a folder in `Attention(FirstChoice)`: put the two together.
    pub fn merge_first(key: &str, cx: &mut App) { real!(cx, backend::merge_first(key, cx)); }
    /// The top-level folder `key` is at `path` now (renamed in the app): its sync goes on there.
    pub fn moved(key: &str, path: &std::path::Path, cx: &mut App) { real!(cx, backend::moved(key, path, cx)); }
    /// A window came forward: every synced library checks its head.
    pub fn focused(cx: &mut App) { real!(cx, backend::focused(cx)); }
    /// Quiet saved `file`: a synced folder holding it pushes it at once (not after the watcher's quiet spell).
    pub fn saved(file: &Path, cx: &mut App) { if cx.has_global::<Cloud>() { real!(cx, backend::saved(file, cx)); } }
    /// `file` is synced and another device has its library open: the editor saves sooner (0.3 s, not 0.5).
    pub fn watched(file: &Path, cx: &mut App) -> bool { cx.has_global::<Cloud>() && !cx.global::<Cloud>().fake && !cx.global::<Cloud>().off && backend::watched(file, cx) }

    /// Whether `file` (on disk) has edits from another device waiting for a pick: the sidebar's dot.
    pub fn has_conflict(file: &Path, cx: &App) -> bool { cx.try_global::<Cloud>().is_some_and(|c| c.conflicted.contains(file)) }
    /// Whether any such file is under `dir` (a folder's row, a top-level folder's heading).
    pub fn conflict_under(dir: &Path, cx: &App) -> bool { cx.try_global::<Cloud>().is_some_and(|c| c.conflicted.iter().any(|f| f.starts_with(dir))) }
    /// Whether any file has (the sidebar asks each row only then).
    pub fn any_conflict(cx: &App) -> bool { cx.try_global::<Cloud>().is_some_and(|c| !c.conflicted.is_empty()) }

    /// A file's conflict records (by its path in top-level folder `key`), oldest first.
    pub fn conflicts(key: &str, path: &str) -> Vec<(PathBuf, Conflict)> { backend::conflicts(key, path) }
    /// The person picked on a conflict bar: the file gets the pick, the record goes, and the folder syncs.
    /// The recovery copy of what the file held; an error: nothing was changed, and the record stays.
    pub fn resolve(record: &Path, keep: Keep, cx: &mut App) -> anyhow::Result<Option<PathBuf>> {
        real!(cx, return backend::resolve(record, keep, cx).inspect_err(|e| crate::logging::write(&format!("cloud: resolving a conflict: {e:#}"))));
        Ok(None)
    }

    /// A file's versions in the cloud, newest first.
    pub fn history(key: &str, path: &str, cx: &mut App) -> Task<anyhow::Result<Vec<FileVersion>>> {
        if !cx.global::<Cloud>().fake && !cx.global::<Cloud>().off { return backend::history(key, path, cx) }
        let _ = (key, path);
        cx.background_spawn(async { Ok(vec![]) })
    }
    /// A version's contents, for previewing.
    /// Folder `key`'s history (at `root` on disk); the desktop only for now.
    #[cfg(not(target_family = "wasm"))]
    pub fn folder_history(key: &str, root: PathBuf, cx: &mut App) -> Task<anyhow::Result<fdl_core::history_ops::Hist>> {
        if !cx.global::<Cloud>().fake && !cx.global::<Cloud>().off { return backend::folder_history(key, root, cx) }
        let _ = (key, root);
        cx.background_spawn(async { Err(anyhow::anyhow!("no history here")) })
    }

    /// Where the folders' Git mirrors are kept (Settings › Sync, `mirror_settings`); None signed out or made up.
    #[cfg(not(target_family = "wasm"))]
    pub fn mirror_place(cx: &mut App) -> Option<fdl_core::mirror::Place> {
        if cx.global::<Cloud>().fake || cx.global::<Cloud>().off { return None }
        backend::mirror_place(cx)
    }
    /// The cloud commit folder `key` last synced to.
    #[cfg(not(target_family = "wasm"))]
    pub fn synced_commit(key: &str, cx: &mut App) -> Option<String> { backend::synced_commit(key, cx) }
    /// Push folder `key` (at `root`)'s Git mirror now; `force` overwrites a remote branch someone else moved.
    #[cfg(not(target_family = "wasm"))]
    pub fn mirror_push(key: &str, root: PathBuf, force: bool, cx: &mut App) -> Task<anyhow::Result<fdl_core::mirror::Report>> {
        backend::mirror_push(key, root, force, cx)
    }

    pub fn version(key: &str, sha: &str, cx: &mut App) -> Task<anyhow::Result<Vec<u8>>> {
        if !cx.global::<Cloud>().fake && !cx.global::<Cloud>().off { return backend::version(key, sha, cx) }
        let _ = (key, sha);
        cx.background_spawn(async { Ok(vec![]) })
    }
    /// A version by its commit and path ([`FileVersion::commit`]): large files too.
    pub fn version_at(key: &str, commit: &str, path: &str, cx: &mut App) -> Task<anyhow::Result<Vec<u8>>> {
        if !cx.global::<Cloud>().fake && !cx.global::<Cloud>().off { return backend::version_at(key, commit, path, cx) }
        let _ = (key, commit, path);
        cx.background_spawn(async { Ok(vec![]) })
    }

    // ---- a server of one's own (docs/design/cloud-self-host.md); the desktop's (the web client and phones connect with a link)

    /// 重新连接 a server of one's own connected before: back to it when its session is still here, else
    /// what's needed to connect (its key: 添加设备 elsewhere, or 用 Cloudflare 找回).
    pub fn reconnect(base: &str, cx: &mut App) {
        if cx.global::<Cloud>().fake { let base = base.to_string(); Self::set(cx, |s| s.setup = Some(Setup::Address { base: base.clone(), cloudflare: false })); return }
        real!(cx, backend::reconnect(base, cx));
    }
    /// Shows connecting to or deploying a server of one's own (Settings › Sync › 自己的服务器); one connected before is gone back to.
    pub fn use_own(cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.setup = Some(Setup::Choose)); return }
        real!(cx, backend::use_own(cx));
    }
    /// Back to Quiet's service (its sign-in and folders as they were).
    pub fn use_official(cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| { s.setup = None; s.server = None }); return }
        real!(cx, backend::use_server(None, cx));
    }
    /// A connection link from outside (a scanned QR code, a `quietmd://` link): the Sync page (a phone's
    /// sign-in screen) asks whether to connect to its server.
    pub fn offer(link: &str, cx: &mut App) {
        if !selfhost_entries() { return }
        let link = link.to_string();
        Self::set(cx, |s| s.setup = Some(Setup::Offer { link: link.clone() }));
        real!(cx, backend::offer(link, cx));
    }
    /// Cloudflare's token page opened: the Sync page waits for the token (`Setup::Token`).
    pub fn await_token(cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.setup = Some(Setup::Token { china: false, recover: None })); return }
        real!(cx, backend::await_token(None, cx));
    }
    /// 用 Cloudflare 找回: a new key for the server at `base`, made with a Cloudflare token (`token`, one
    /// pasted; None: the one kept here at deploying, else Cloudflare's page opens for one), then connects.
    pub fn recover(token: Option<&str>, base: &str, cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.setup = Some(Setup::Connecting)); return }
        real!(cx, backend::recover(token, base, cx));
    }
    /// Connects with a connection link (or address and key), as pasted.
    pub fn connect(text: &str, cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.setup = Some(Setup::Connecting)); return }
        real!(cx, backend::connect(text, cx));
    }
    /// Deploys the server to the Cloudflare account of `token` (on `domain` too, when given), then connects.
    pub fn deploy(token: &str, domain: Option<String>, cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.setup = Some(Setup::Deploying { step: 2, of: 6 })); return }
        #[cfg(not(target_family = "wasm"))]
        real!(cx, backend::deploy(token, domain, cx));
        #[cfg(target_family = "wasm")]
        let _ = (token, domain);
    }
    /// A one-time link (and its QR code) to add another device.
    pub fn pair_device(cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.setup = Some(Setup::Link { link: "https://quiet-sync.han.workers.dev/pair#qp_fake000000000000000000000".into(), app_link: "quietmd://open?view=sync&connect=https%3A%2F%2Fquiet-sync.han.workers.dev%2Fpair%23qp_fake000000000000000000000".into(), expires: Some(fdl_core::remote::cloud::now() + 600_000), key: false })); return }
        real!(cx, backend::pair_device(cx));
    }
    /// A new server key; the old link stops working.
    pub fn rotate_key(cx: &mut App) { real!(cx, backend::rotate_key(cx)); }
    /// Brings the server to this version of Quiet.
    pub fn upgrade_server(cx: &mut App) {
        #[cfg(not(target_family = "wasm"))]
        real!(cx, backend::upgrade_server(cx));
        #[cfg(target_family = "wasm")]
        let _ = cx;
    }
    /// Closes a link shown or a failure.
    pub fn dismiss_setup(cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.setup = None); return }
        real!(cx, backend::dismiss_setup(cx));
    }

    /// One of `QUIET_CLOUD_FAKE`'s made-up states, for the 组件库 panel.
    pub fn sample(state: &str) -> CloudStatus { fake_status(state) }
}

fn fake_status(state: &str) -> CloudStatus {
    let account = AccountState::SignedIn { email: "han.meimei@example.com".into(), name: "Han Meimei".into(), picture: None };
    let usage = Some(Usage { current: 312 << 20, history: 41 << 20, quota: 2 << 30, pending: 0 });
    let folder = |key: &str, name: &str, state: SyncState, on: bool| FolderSync { key: key.into(), name: name.into(), library: on.then(|| format!("lib-{key}")), state, conflicts: 0 };
    let now = fdl_core::remote::cloud::now();
    let device = |id: &str, kind: &str, name: &str, version: &str, last_seen: u64, current: bool| fdl_core::remote::cloud::api::Session { id: id.into(), kind: kind.into(), device_name: name.into(), platform: String::new(), app_version: version.into(), created: last_seen, last_seen, current };
    let elsewhere = vec![Library { id: "lib-x".into(), name: "Work".into(), format: 6, head: None, created: now, updated: now - 3_600_000, bytes: 120 << 20, files: 860 , ..Default::default() }];
    match state {
        "signed-out" => CloudStatus::default(),
        // 云同步 off (12-14): the page is the switch alone
        "sync-off" => CloudStatus { sync_off: true, ..Default::default() },
        // off while signed in (a phone signed out shows its sign-in page instead)
        "sync-off-in" => { let mut s = fake_status("synced"); s.sync_off = true; for f in &mut s.folders { (f.library, f.state) = (None, SyncState::Off) } s.elsewhere.clear(); s }
        "closed-beta" => CloudStatus { sign_in_error: Some(fdl_core::remote::cloud::api::CLOSED_BETA.into()), ..Default::default() },
        "signing-in" => CloudStatus { account: AccountState::SigningIn, ..Default::default() },
        "syncing" => CloudStatus { account, usage, folders: vec![
            folder("k1", "Quiet.md", SyncState::Syncing { phase: Phase::FirstUpload, done: 312, total: 2048, bytes: None }, true),
            folder("k2", "Notes", SyncState::Synced { at: now - 120_000 }, true),
        ], elsewhere,
            export: Some(fdl_core::remote::cloud::api::Export { id: "x2".into(), status: "running".into(), history: true, created: now - 20_000, ready: None, expires: None, bytes: 0, files: 0, url: None }),
            ..Default::default() },
        "attention" => CloudStatus { account, usage, folders: vec![
            folder("k1", "Quiet.md", SyncState::Attention(Reason::TooLarge { files: vec![("videos/demo.mov".into(), 3 << 30)] }), true),
            folder("k2", "Notes", SyncState::Attention(Reason::FirstChoice), true),
            folder("k3", "Archive", SyncState::Off, false),
        ], elsewhere, ..Default::default() },
        // a first download that left one file out (12-13: stopped at 744 of 1,460 every time)
        "missing" => CloudStatus { account, usage, folders: vec![
            folder("k1", "Quiet.md", SyncState::Attention(Reason::Missing { files: vec![("pictures/IMG_0745.heic".into(), fdl_core::remote::engine::Why::Failed("timed out".into()))] }), true),
            folder("k2", "Notes", SyncState::Synced { at: now - 120_000 }, true),
        ], elsewhere, ..Default::default() },
        // a folder still end-to-end encrypted that no device here can open: 输入恢复码… in its row
        "locked" => CloudStatus { account, usage, folders: vec![
            folder("k1", "Quiet.md", SyncState::Attention(Reason::Locked), true),
            folder("k2", "Notes", SyncState::Synced { at: now - 120_000 }, true),
        ], elsewhere, ..Default::default() },
        "offline" => CloudStatus { account, usage, folders: vec![folder("k1", "Quiet.md", SyncState::Offline, true)], elsewhere: vec![], ..Default::default() },
        // the sign-in ran out: the folders keep working, a phone's drawer says 登录 where the account was
        "expired" => CloudStatus { account: AccountState::Expired { email: "han.meimei@example.com".into() }, usage, folders: vec![folder("k1", "Quiet.md", SyncState::Attention(Reason::SignIn), true)], elsewhere: vec![], ..Default::default() },
        "full" => {
            // 管理空间 open: a folder whose deleted pages left their pictures behind, and one removed from the cloud
            use fdl_core::remote::cloud::api::{Ages, Amount, Duplicates, Kept, Kinds, LibrarySpace, Sized, Space, SpaceFile, Types};
            let am = |mb: u64, files: u64| Amount { bytes: mb << 20, files };
            let notes = LibrarySpace { id: "lib-k1".into(), name: "Quiet.md".into(), deleted: None, current: am(1900, 1331),
                kinds: Kinds { documents: am(1, 8), attachments: am(1897, 655), trash: am(2, 602), other: Amount { bytes: 40 << 10, files: 66 } },
                history: am(148, 37),
                largest: vec![Sized { path: ".assets/旅行视频.mov".into(), size: 210 << 20 }, Sized { path: ".assets/IMG_2041.HEIC".into(), size: 18 << 20 }, Sized { path: ".assets/扫描件.pdf".into(), size: 12 << 20 }],
                largest_history: vec![Kept { path: ".assets/旧封面.png".into(), bytes: 96 << 20, versions: 1, deleted: true }, Kept { path: "周报.md".into(), bytes: 2 << 20, versions: 14, deleted: false }],
                types: Types { known: true, documents: am(1, 8), pictures: am(1610, 540), files: am(287, 115), tables: Amount { bytes: 300 << 10, files: 3 }, internal: Amount { bytes: 40 << 10, files: 66 }, trash: am(2, 602) },
                history_deleted: am(97, 3), history_internal: Amount { bytes: 12 << 10, files: 9 }, history_age: Ages { d7: 140 << 20, d30: 112 << 20, d90: 20 << 20 },
                duplicates: Duplicates { groups: 2, files: 5, bytes: 24 << 20 } };
            let old = LibrarySpace { id: "lib-old".into(), name: "Old drafts".into(), deleted: Some(now - 2 * 86_400_000), current: am(3, 214), ..Default::default() };
            let usage = Usage { current: 1100 << 20, history: 660 << 20, quota: 2 << 30, pending: 650 << 20 };
            let file = |path: &str, mb: f64, versions: u64, history: u64| SpaceFile { path: path.into(), size: (mb * 1048576.) as u64, sha: Some("s".into()), time: now - 3 * 86_400_000, versions, history_bytes: history, deleted: false, copies: 1, group: None };
            let open = fdl_core::remote::cloud::status::SpaceOpen { library: "lib-k1".into(), total: 655,
                items: vec![file(".assets/9a1c04e2-旅行视频.mov", 210., 1, 0), file(".assets/IMG_2041.HEIC", 18.4, 2, 16 << 20), file(".assets/files/7c21e9/扫描件.pdf", 12.3, 1, 0), file(".assets/6191bdf9-研究地图.png", 4.3, 3, 9 << 20)],
                users: [(".assets/IMG_2041.HEIC".to_string(), vec!["旅行/京都.md".to_string()]), (".assets/files/7c21e9/扫描件.pdf".to_string(), vec!["合同.xml".to_string()]), (".assets/6191bdf9-研究地图.png".to_string(), vec!["研究地图.xml".to_string(), "周报.md".to_string()])].into(),
                ..Default::default() };
            let unused = [("lib-k1".to_string(), ("k1".to_string(), vec![("旧封面.png".to_string(), 6 << 20), ("截图 3.png".to_string(), 2 << 20)]))].into();
            CloudStatus { account, usage: Some(usage), folders: vec![folder("k1", "Quiet.md", SyncState::Attention(Reason::QuotaFull), true)], elsewhere: vec![],
                space: Some(SpaceView { space: Some(Space { usage, libraries: vec![notes], deleted: vec![old] }), open: Some(open), unused, ..Default::default() }), ..Default::default() }
        }
        _ => CloudStatus { account, usage, folders: vec![
            folder("k1", "Quiet.md", SyncState::Synced { at: now - 120_000 }, true),
            folder("k2", "Notes", SyncState::Off, false),
        ], elsewhere, devices: vec![
            device("d1", "app", "Han’s MacBook Pro", "0.2.1", now - 60_000, true),
            device("d2", "app", "Office PC", "0.2.1", now - 26 * 3_600_000, false),
            device("d3", "web", "Chrome on macOS", "", now - 3 * 86_400_000, false),
        ],
            deleted: vec![fdl_core::remote::cloud::api::DeletedLibrary {
                library: Library { id: "lib-old".into(), name: "Old drafts".into(), format: 6, head: None, created: now - 90 * 86_400_000, updated: now - 3 * 86_400_000, bytes: 3 << 20, files: 214 , ..Default::default() },
                deleted: now - 2 * 86_400_000, purge_at: now + 28 * 86_400_000 }],
            export: Some(fdl_core::remote::cloud::api::Export { id: "x1".into(), status: "ready".into(), history: false, created: now - 600_000, ready: Some(now - 300_000), expires: Some(now + 86_400_000 - 300_000), bytes: 48 << 20, files: 2310, url: None }),
            sign_ins: vec![fdl_core::remote::cloud::api::SignInMethod { provider: "google".into(), email: "han.meimei@example.com".into() }],
            ..Default::default() },
    }
}

/// An end-to-end encrypted cloud folder this device can't name yet (no keys here): shown locked, never
/// downloaded (under a made-up name it would come down as an empty 「Quiet」, then 「Quiet (2)」…).
pub fn locked(l: &fdl_core::remote::cloud::api::Library) -> bool { l.encrypted() && l.name.is_empty() }

/// Where a cloud folder named `name` goes by default: 文稿/<name>, or `<name> (2)`… when that is taken.
/// A folder of that name holding only the guides as seeded (`guides::pristine`), synced with
/// nothing, is not taken where it can be put away to be had back (`guides::put_away`): it makes way
/// for the cloud folder (a phone an older build gave a 「Quiet Notes」 of guides showed the
/// account's 「Quiet Notes」 as 「Quiet Notes (2)」).
pub(crate) fn default_place(name: &str, cx: &App) -> PathBuf {
    let docs = dirs::document_dir().or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Documents"))).unwrap_or_default();
    let clean: String = name.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c }).collect();
    let clean = if clean.trim().is_empty() { "Quiet".to_string() } else { clean.trim().to_string() };
    let first = docs.join(&clean);
    let synced = |p: &std::path::Path| {
        let store = cx.global::<crate::shared_store::SharedStore>();
        Cloud::status(cx).folders.iter().any(|f| f.library.is_some() && store.top_keys_dirs().iter().any(|(k, d)| *k == f.key && d == p))
    };
    if first.is_dir() && !synced(&first) && crate::guides::pristine(&first) {
        match crate::guides::put_away(&first) {
            Ok(()) => return first,
            Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {}
            Err(e) => crate::logging::write(&format!("cloud: {}: {e}", first.display())),
        }
    }
    (1..).map(|n| docs.join(if n == 1 { clean.clone() } else { format!("{clean} ({n})") }))
        .find(|p| !p.exists() || std::fs::read_dir(p).is_ok_and(|mut d| d.next().is_none())).unwrap()
}


