//! What this device keeps for cloud sync, and one sync of a folder, shared by
//! the app (`src/cloud/runtime.rs`) and the CLI (`quiet sync`), which count as
//! one device (cloud-sync.md §8): the same session, the same links, the same
//! sync state, a lock per folder so the two never sync it at once.
//!
//! `<app data>/cloud/<api host>/`: `config.json` (the account, this device's
//! id, which top-level folders sync with which library), `folders/<key>/`
//! (the engine's [`State`], the last status), `objects/<user>/` (trees and
//! commits). The session token is in the system keychain, or in `session`
//! there for test runs (`QUIET_MD_HOME`, `QUIET_CLOUD_HOME`), which never
//! touch the real app data nor the keychain.

use crate::object_model::FileVersion;
use super::api::{self, Libraries, Library, Log, Me, NewLibrary, SignedIn, User};
use super::conflict;
use crate::app_url::{Connection, host, server_base};
use super::status::{Phase, Reason, SyncState};
use super::{QuietCloud, Session, now};
use super::super::engine::{self, Dir, First, Folder, Local, Options, Outcome, State};
use super::super::{Entry, Error, Http, Request, Result, SyncRemote, safe_path};
#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
use super::super::UreqHttp;
use crate::vfs::PathExt;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const DEFAULT_API: &str = "https://api.quiet.md";
/// A first upload commits this many files at most at a time (§6.4) …
pub const BATCH_FILES: usize = if cfg!(test) { 50 } else { 500 };
/// … or this many bytes.
pub const BATCH_BYTES: u64 = 200 * 1024 * 1024;
#[cfg(not(target_family = "wasm"))]
const KEYCHAIN_SERVICE: &str = "md.quiet.cloud";
/// A folder still end-to-end encrypted, on a device without the account's keys: the recovery code opens it, and it is made plaintext.
pub const LOCKED: &str = "this folder was encrypted by an older Quiet: update Quiet on the other devices, or enter the recovery code, to keep syncing it";
/// How long this device keeps the account's old keys once none of its folders is encrypted (the user, 2026-12-18): 35 days.
pub const KEYS_KEPT_FOR: u64 = 35 * 24 * 3600 * 1000;
/// Writes a secret file only this user can read, from the start (not chmod after the rename).
fn write_private(p: &Path, b: &[u8]) -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let tmp = p.with_extension("tmp");
        let _ = std::fs::remove_file(&tmp);
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).map_err(|e| local(&tmp, e))?;
        f.write_all(b).and_then(|_| f.sync_all()).map_err(|e| local(&tmp, e))?;
        std::fs::rename(&tmp, p).map_err(|e| local(p, e))
    }
    #[cfg(not(unix))]
    { crate::disk::write_atomic(p, b).map_err(|e| local(p, e)) }
}

/// Quiet's own service: `QUIET_CLOUD_API`, else the one the build was made for (`QUIET_CLOUD_API`
/// at compile time: a phone build for staging, which an app on a phone can't be told at launch),
/// else `https://api.quiet.md`; no trailing `/`.
pub fn official_base() -> String {
    let clean = |s: &str| Some(s.trim().trim_end_matches('/').to_string()).filter(|s| !s.is_empty());
    std::env::var("QUIET_CLOUD_API").ok().and_then(|s| clean(&s)).or_else(|| option_env!("QUIET_CLOUD_API").and_then(clean)).unwrap_or_else(|| DEFAULT_API.into())
}

/// The service this device syncs with: a server of the person's own when one is chosen
/// ([`select`], `<app data>/cloud/server.json`), else Quiet's ([`official_base`]).
pub fn api_base() -> String { selected(&data_dir().0).unwrap_or_else(official_base) }

/// The app data cloud state lives under, and whether its token goes in the keychain:
/// `QUIET_CLOUD_HOME` (each test device its own), else the app data (temporary for scripted runs).
fn data_dir() -> (PathBuf, bool) {
    match std::env::var_os("QUIET_CLOUD_HOME").filter(|v| !v.is_empty()) {
        Some(d) => (PathBuf::from(d), false),
        // portable (#565): the token in a file beside the rest, so the folder carries its sign-in
        None => (crate::app_dirs::local_data_dir(), !cfg!(test) && std::env::var_os("QUIET_MD_HOME").is_none() && crate::app_dirs::portable().is_none()),
    }
}

/// `<data>/cloud/server.json`: the person's own server, when they chose one (`base`), and the last one
/// they did (`own`, kept while they sync with Quiet's service again, to go back to).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Chosen { #[serde(default)] base: String, #[serde(default, skip_serializing_if = "Option::is_none")] own: Option<String> }

fn chosen_file(data: &Path) -> PathBuf { data.join("cloud").join("server.json") }

fn chosen(data: &Path) -> Chosen { crate::vfs::read(chosen_file(data)).ok().and_then(|b| serde_json::from_slice::<Chosen>(&b).ok()).unwrap_or_default() }

/// The server of their own the person chose on this device (cloud-self-host.md), if any.
pub fn selected(data: &Path) -> Option<String> { Some(chosen(data).base).filter(|b| !b.is_empty()) }

/// The last server of their own the person chose on this device, chosen now or not.
pub fn last_own(data: &Path) -> Option<String> { let c = chosen(data); Some(c.base).filter(|b| !b.is_empty()).or(c.own) }

/// Syncs with `base` from now on (None: Quiet's service). Each keeps its own sign-in and folders
/// (`<app data>/cloud/<host>/`), so switching back finds them as they were.
pub fn select(data: &Path, base: Option<&str>) -> Result<()> {
    let p = chosen_file(data);
    let own = base.map(|b| b.trim_end_matches('/').to_string()).or_else(|| last_own(data));
    let c = Chosen { base: base.map(|b| b.trim_end_matches('/').to_string()).unwrap_or_default(), own };
    if c == Chosen::default() { return match crate::vfs::remove_file(&p) { Ok(()) => Ok(()), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()), Err(e) => Err(local(&p, e)) } }
    if let Some(d) = p.parent() { crate::vfs::create_dir_all(d).map_err(|e| local(d, e))? }
    crate::disk::write_atomic(&p, &serde_json::to_vec_pretty(&c).expect("encodes")).map_err(|e| local(&p, e))
}

/// 设置 › 同步's 云同步 switch turned off on this device while signed in (12-14): no folder syncs, nothing
/// is asked of the service, the session and the links stay, so turning it on goes on where it stopped.
/// One file for the device, whichever server: there while off. Signed out, the switch is off anyway.
pub fn switch_file(data: &Path) -> PathBuf { data.join("cloud").join("sync-off") }
pub fn switched_off(data: &Path) -> bool { switch_file(data).exists() }
/// Turns the switch on (the file goes) or off; signing in or out turns it on, ready for the next sign-in.
pub fn set_switch(data: &Path, on: bool) -> std::io::Result<()> {
    let f = switch_file(data);
    if on { return match crate::vfs::remove_file(&f) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e), _ => Ok(()) } }
    if let Some(d) = f.parent() { crate::vfs::create_dir_all(d)? }
    crate::vfs::write(f, b"off\n")
}

/// The servers of their own this device was connected to (newest choice first): the one chosen, the
/// last one, and every other whose state is still here (`<data>/cloud/<host>/` with a device id), so a
/// connection that went missing is offered back by name, never asked for again from nothing.
pub fn known_servers(data: &Path) -> Vec<String> {
    let mut out: Vec<String> = last_own(data).into_iter().collect();
    let mut rest: Vec<(_, String)> = crate::vfs::read_dir(data.join("cloud")).map(|d| d.flatten().filter_map(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        let cfg = e.path().join("config.json");
        let at = crate::vfs::metadata(&cfg).ok()?.modified().ok()?;
        let local = name.starts_with("localhost") || name.starts_with("127.0.0.1");
        let base = format!("{}://{}", if local { "http" } else { "https" }, name.replace('_', ":"));
        (!is_official(&base) && name.contains('.')).then_some((at, base))
    }).collect()).unwrap_or_default();
    rest.sort_by_key(|x| std::cmp::Reverse(x.0));
    for (_, b) in rest { if !out.contains(&b) { out.push(b) } }
    out
}

/// Whether `base` is one of Quiet's own (not a server of the person's).
pub fn is_official(base: &str) -> bool { base == official_base() || base == DEFAULT_API || host(base).ends_with("quiet.md") }

// ------------------------------------------------------------ a server of one's own

/// A server's address pasted alone (`https://quiet-sync.x.workers.dev`, a domain, `…/pair` with
/// its `#…` lost), with no key: what to do next is said, not 「这不是链接」. None for anything with
/// a key ([`Connection::parse`]), with spaces, Quiet's own service, or no dot in its name.
pub fn address_only(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() || s.contains(char::is_whitespace) || Connection::parse(s).is_some() || s.contains('#') && !s.ends_with('#') { return None }
    let base = server_base(s)?;
    let name = host(&base);
    (name.contains('.') || name.starts_with("localhost")).then_some(base).filter(|b| !is_official(b))
}

/// The QR code of `text`, rows of dark modules, with no quiet zone (the one showing it adds its own margin).
pub fn qr(text: &str) -> Vec<Vec<bool>> {
    let Ok(c) = qrcode::QrCode::with_error_correction_level(text.as_bytes(), qrcode::EcLevel::M) else { return vec![] };
    let w = c.width();
    let dark = c.to_colors();
    (0..w).map(|y| (0..w).map(|x| dark[y * w + x] == qrcode::Color::Dark).collect()).collect()
}

/// [`qr`] in a terminal: two rows per line in half blocks, dark on light with a margin of two.
pub fn qr_text(text: &str) -> String {
    let m = qr(text);
    let n = m.len() as i64;
    let at = |x: i64, y: i64| x >= 0 && y >= 0 && x < n && y < n && m[y as usize][x as usize];
    let mut out = String::new();
    let mut y = -2;
    while y < n + 2 {
        for x in -2..n + 2 { out.push(match (at(x, y), at(x, y + 1)) { (false, false) => '█', (true, false) => '▄', (false, true) => '▀', (true, true) => ' ' }) }
        out.push('\n');
        y += 2;
    }
    out
}


/// The website beside the service: `app.quiet.md` for `api.quiet.md`, `staging.app…` for `staging.api…`.
pub fn web_base(base: &str) -> String {
    if base.contains("://api.") || base.contains(".api.") { base.replacen("api.", "app.", 1) } else { base.to_string() }
}

/// `macos`, `windows`, `linux`, `ios` or `android`; `web` in the browser.
pub fn platform() -> &'static str {
    if cfg!(target_family = "wasm") { return "web" }
    match std::env::consts::OS { "macos" => "macos", "windows" => "windows", "ios" => "ios", "android" => "android", _ => "linux" }
}

/// `Quiet-App`: `<version>/<platform>` (the CLI says `cli`).
pub fn app_header(platform: &str) -> String { format!("{}/{platform}", env!("CARGO_PKG_VERSION")) }

/// HTTP for `base`, through `proxy` (`http://host:port`, the system's) when given; plain `http://` only for a local `wrangler dev`.
/// iOS brings its own (NSURLSession, which follows the system's proxy and network settings by itself).
#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
pub fn http_for(base: &str, proxy: Option<&str>) -> Arc<dyn Http + Send + Sync> {
    if base.starts_with("http://") { Arc::new(UreqHttp::local()) } else { Arc::new(UreqHttp::new(proxy)) }
}

fn local(p: &Path, e: impl std::fmt::Display) -> Error { Error::Local(format!("{}: {e}", p.display())) }

// ------------------------------------------------------------ what this device keeps

/// One top-level folder synced with one library.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    /// The top-level folder's key (`folders.json`) and where it is.
    pub key: String,
    pub path: PathBuf,
    pub library: String,
    /// The person chose to put the folder and the library together (`First::Merge`) on the first sync.
    #[serde(default)]
    pub merge: bool,
    /// A first upload or download the person paused.
    #[serde(default)]
    pub paused: bool,
    /// Put together by 合并 from a folder made apart from the library ([`merge_into`]): on its first sync a file
    /// both had, differently, is kept twice (`Options::both_kept`), not settled by the later write.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub apart: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// The id the service knows this device by (FORMAT 6's, or a fresh one for a test home).
    #[serde(default)]
    pub device_id: String,
    /// Who is signed in; None signed out.
    #[serde(default)]
    pub user: Option<User>,
    /// The service refused the session: sign in again (folders stay linked).
    #[serde(default)]
    pub expired: bool,
    #[serde(default)]
    pub folders: Vec<Link>,
    /// The library each folder synced with before sync was turned off for it, by folder key:
    /// turning it back on joins that library again instead of making a second one.
    #[serde(default)]
    pub former: std::collections::BTreeMap<String, String>,
    /// The libraries this device knows are end-to-end encrypted (cloud-e2ee.md): synced with the account's keys.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub encrypted: std::collections::BTreeSet<String>,
    /// Since when (ms) none of the account's folders has been encrypted, while this device still has the old keys ([`Home::keys_no_longer_needed`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plaintext_since: Option<u64>,
    /// The Worker a server of the person's own runs as, when this device deployed it (for upgrading it
    /// where its address doesn't say: a domain of their own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
}

impl Config {
    pub fn link(&self, key: &str) -> Option<&Link> { self.folders.iter().find(|l| l.key == key) }
    /// Folder `key` stops syncing; its library is remembered in `former`.
    pub fn unlink(&mut self, key: &str) -> Option<Link> {
        let l = self.link(key).cloned();
        self.folders.retain(|x| x.key != key);
        if let Some(l) = &l { self.former.insert(key.into(), l.library.clone()); }
        l
    }
    pub fn link_mut(&mut self, key: &str) -> Option<&mut Link> { self.folders.iter_mut().find(|l| l.key == key) }
}

/// This device as the service and commits name it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device { pub id: String, pub name: String }

/// Where this device keeps its cloud state for one service.
#[derive(Clone, Debug)]
pub struct Home {
    /// The app data folder (`quiet-md/`): conflict records go in `roots/` there.
    pub data: PathBuf,
    pub base: String,
    /// The token goes in the system keychain (the real app data), else in a file here.
    keychain: bool,
    /// Contents the browser's worker fetched ahead for its libraries' first downloads ([`super::Ahead`]).
    pub ahead: super::Ahead,
    /// The account's keys once unlocked on this device (cloud-e2ee.md §6), for as long as the app runs.
    keys: KeyCache,
}

/// [`Home::unlocked`]'s keys, kept between syncs; whether they came from the recovery code typed in this run;
/// what the service said of apps that encrypt, and when ([`Home::may_convert`]).
#[derive(Clone, Default)]
pub struct KeyCache(Arc<std::sync::Mutex<Option<Arc<std::sync::Mutex<Unlocked>>>>>, Arc<std::sync::atomic::AtomicBool>, Arc<std::sync::Mutex<Option<(u64, Vec<api::OldApp>)>>>);
impl std::fmt::Debug for KeyCache { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("KeyCache") } }

use super::e2ee::account::{DeviceKeys, Unlocked};
use super::e2ee::recovery::RecoveryKey;

/// The system's own end-to-end encrypted sync, holding the account's escrow key (not the recovery
/// key: one that signs only its own device in and is turned off when a device is removed,
/// cloud-sec-review 2026-12-10, finding 6), so a new device on the same Apple ID or Google account
/// gets the keys with nothing asked (cloud-e2ee.md §6.2): iCloud Keychain's synchronizable items on
/// iOS (built in here), Google Block Store on Android (set by the app; it says unavailable without
/// a screen lock, where Block Store isn't end-to-end encrypted). Kept per service and account.
pub trait Escrow: Send + Sync {
    fn get(&self, service: &str, account: &str) -> Option<String>;
    /// The copy let go of (the account's folders all plaintext, [`Home::keys_no_longer_needed`]).
    fn remove(&self, service: &str, account: &str);
    /// Whether the system's sync is there to read from.
    fn available(&self) -> bool { true }
}

static ESCROW: std::sync::OnceLock<Box<dyn Escrow>> = std::sync::OnceLock::new();

/// The platform's [`Escrow`] (the Android app sets Block Store's at start).
pub fn set_escrow(e: Box<dyn Escrow>) { let _ = ESCROW.set(e); }

fn escrow() -> Option<&'static dyn Escrow> {
    #[cfg(target_os = "ios")]
    { let _ = ESCROW.set(Box::new(ICloudKeychain)); }
    if cfg!(test) || std::env::var_os("QUIET_MD_HOME").is_some() || std::env::var_os("QUIET_CLOUD_HOME").is_some() { return ESCROW.get().map(|b| &**b).filter(|_| cfg!(test)) }
    ESCROW.get().map(|b| &**b).filter(|e| e.available())
}

/// iCloud Keychain: a synchronizable item, end-to-end encrypted by Apple, in the app's own access group.
#[cfg(target_os = "ios")]
struct ICloudKeychain;
#[cfg(target_os = "ios")]
impl ICloudKeychain {
    fn entry(service: &str, account: &str) -> Option<keyring_core::Entry> {
        static STORE: std::sync::OnceLock<Option<Arc<keyring_core::CredentialStore>>> = std::sync::OnceLock::new();
        let store = STORE.get_or_init(|| {
            let c = std::collections::HashMap::from([("cloud-sync", "true")]);
            apple_native_keyring_store::protected::Store::new_with_configuration(&c).ok().map(|s| s as Arc<keyring_core::CredentialStore>)
        });
        keyring_core::Entry::new_in_store(store.as_ref()?, KEYCHAIN_SERVICE, &format!("{}/{account}/e2ee-escrow", host(service))).ok()
    }
}
#[cfg(target_os = "ios")]
impl Escrow for ICloudKeychain {
    fn get(&self, service: &str, account: &str) -> Option<String> { Self::entry(service, account)?.get_password().ok().filter(|t| !t.is_empty()) }
    fn remove(&self, service: &str, account: &str) { if let Some(e) = Self::entry(service, account) { let _ = e.delete_credential(); } }
}

/// What the Keychain item keeps: this device's keys and the last device log entry it saw, together
/// (an anchor in the app's data alone would be gone after a reinstall, the keys not, finding 4).
#[derive(serde::Serialize, serde::Deserialize)]
struct KeptKeys { device: String, trusted: Option<(u64, String)> }

impl Home {
    /// This computer's, for the service it syncs with ([`api_base`]): in `QUIET_CLOUD_HOME`
    /// when set (each test device its own), else the app data (temporary for scripted runs).
    pub fn new() -> Home { Home::for_base(&api_base()) }

    /// This computer's, for the service at `base`.
    pub fn for_base(base: &str) -> Home { let (data, keychain) = data_dir(); Home { data, base: base.into(), keychain, ahead: Default::default(), keys: Default::default() } }

    /// A server of the person's own (not Quiet's service).
    pub fn self_hosted(&self) -> bool { !is_official(&self.base) }

    /// A home in `data` for `base`, the token kept in a file (tests).
    pub fn at(data: &Path, base: &str) -> Home { Home { data: data.into(), base: base.into(), keychain: false, ahead: Default::default(), keys: Default::default() } }

    pub fn dir(&self) -> PathBuf { self.data.join("cloud").join(host(&self.base)) }
    /// Whether secrets go to the system keychain (not under `QUIET_CLOUD_HOME`, in tests or scripted runs).
    pub fn keychain(&self) -> bool { self.keychain }
    fn config_file(&self) -> PathBuf { self.dir().join("config.json") }
    /// The engine's state and the last status of folder `key`.
    pub fn state_dir(&self, key: &str) -> PathBuf { self.dir().join("folders").join(key) }
    pub fn objects(&self, user: &str) -> PathBuf { self.dir().join("objects").join(user) }

    pub fn load(&self) -> Config {
        let mut c: Config = crate::vfs::read(self.config_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        for l in &mut c.folders { l.path = crate::paths::rehome(std::mem::take(&mut l.path)) }
        c
    }

    pub fn save(&self, c: &Config) -> Result<()> {
        let p = self.config_file();
        if let Some(d) = p.parent() { crate::vfs::create_dir_all(d).map_err(|e| local(d, e))? }
        crate::disk::write_atomic(&p, &serde_json::to_vec_pretty(c).expect("config encodes")).map_err(|e| local(&p, e))
    }

    /// `f` on the config, read and written under a lock (the app and the CLI may both change it).
    pub fn update<T>(&self, f: impl FnOnce(&mut Config) -> T) -> Result<T> {
        let _l = self.lock_file("config.lock", true)?;
        let mut c = self.load();
        let r = f(&mut c);
        self.save(&c)?;
        Ok(r)
    }

    fn lock_file(&self, name: &str, wait: bool) -> Result<Option<crate::vfs::File>> {
        let p = self.dir().join(name);
        if let Some(d) = p.parent() { crate::vfs::create_dir_all(d).map_err(|e| local(d, e))? }
        let f = crate::vfs::OpenOptions::new().create(true).truncate(false).write(true).open(&p).map_err(|e| local(&p, e))?;
        if wait { f.lock().map_err(|e| local(&p, e))?; return Ok(Some(f)) }
        match f.try_lock() { Ok(()) => Ok(Some(f)), Err(std::fs::TryLockError::WouldBlock) => Ok(None), Err(std::fs::TryLockError::Error(e)) => Err(local(&p, e)) }
    }

    /// Folder `key`'s sync lock, waiting (`wait`) or None when another process holds it.
    pub fn folder_lock(&self, key: &str, wait: bool) -> Result<Option<crate::vfs::File>> { self.lock_file(&format!("folders/{key}.lock"), wait) }

    /// This device: its id made once (FORMAT 6's own for the app data, the real one or a scripted
    /// run's; a home of its own, `QUIET_CLOUD_HOME`, is another device) and its name.
    pub fn device(&self) -> Result<Device> {
        let d = crate::device::device();
        let own = self.keychain || (!cfg!(test) && self.data == crate::app_dirs::local_data_dir());
        let id = self.update(|c| {
            if c.device_id.is_empty() { c.device_id = if own { d.id.clone() } else { uuid::Uuid::new_v4().to_string() } }
            c.device_id.clone()
        })?;
        Ok(Device { id, name: d.label() })
    }

    // ------------------------------------------------------------ the session

    fn token_file(&self) -> PathBuf { self.dir().join("session") }

    fn entry(&self) -> Option<KeychainEntry> { self.entry_for(&host(&self.base)) }

    #[cfg(target_os = "ios")]
    fn entry_for(&self, account: &str) -> Option<keyring_core::Entry> {
        static STORE: std::sync::OnceLock<Option<Arc<keyring_core::CredentialStore>>> = std::sync::OnceLock::new();
        if !self.keychain { return None }
        let store = STORE.get_or_init(|| apple_native_keyring_store::protected::Store::new().ok().map(|s| s as Arc<keyring_core::CredentialStore>));
        keyring_core::Entry::new_in_store(store.as_ref()?, KEYCHAIN_SERVICE, account).ok()
    }
    /// Android: the Keystore-backed store the app set as keyring-core's default (src/android.rs).
    #[cfg(target_os = "android")]
    fn entry_for(&self, account: &str) -> Option<keyring_core::Entry> { if self.keychain { keyring_core::Entry::new(KEYCHAIN_SERVICE, account).ok() } else { None } }
    #[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
    fn entry_for(&self, account: &str) -> Option<keyring::Entry> { if self.keychain { keyring::Entry::new(KEYCHAIN_SERVICE, account).ok() } else { None } }
    /// The browser keeps the session in an HttpOnly cookie: no token here at all; only this
    /// device's end-to-end keys (`<host>/<user id>/e2ee`), in the worker's memory once it has set
    /// [`set_web_keychain`] (see [`WebKeychain`]).
    #[cfg(target_family = "wasm")]
    fn entry_for(&self, account: &str) -> Option<WebKeychain> { (account.ends_with("/e2ee") && WEB_KEEP.with(|k| k.borrow().is_some())).then(|| WebKeychain(account.into())) }

    /// The Cloudflare API token the person's own server was deployed with (desktop), kept beside its
    /// session (keychain `cloudflare@<host>`, else the file `cloudflare`), for upgrading it later.
    #[cfg(not(target_family = "wasm"))]
    pub fn cloudflare_token(&self) -> Option<String> {
        if let Some(e) = self.entry_for(&format!("cloudflare@{}", host(&self.base))) && let Ok(t) = e.get_password() && !t.is_empty() { return Some(t) }
        crate::vfs::read_to_string(self.dir().join("cloudflare")).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn set_cloudflare_token(&self, token: &str) -> Result<()> {
        if let Some(e) = self.entry_for(&format!("cloudflare@{}", host(&self.base))) && e.set_password(token).is_ok() { return Ok(()) }
        let p = self.dir().join("cloudflare");
        if let Some(d) = p.parent() { crate::vfs::create_dir_all(d).map_err(|e| local(d, e))? }
        crate::disk::write_atomic(&p, token.as_bytes()).map_err(|e| local(&p, e))?;
        #[cfg(unix)]
        { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)); }
        Ok(())
    }

    /// The session token, telling a keychain that couldn't be read just now (locked while the computer
    /// logs in and Quiet starts with it, a prompt not answered) from one that has none: Err then, to try
    /// again later, never taken for being signed out.
    pub fn read_token(&self) -> std::result::Result<Option<String>, String> {
        let file = || crate::vfs::read_to_string(self.token_file()).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        if let Some(e) = self.entry() {
            match e.get_password() {
                Ok(t) if !t.is_empty() => return Ok(Some(t)),
                Ok(_) => {}
                Err(e) => { let what = format!("{e:?}"); if what != "NoEntry" && what != "()" { return file().map(Some).ok_or(what) } }
            }
        }
        Ok(file())
    }

    /// The session token, if signed in.
    pub fn token(&self) -> Option<String> {
        if let Some(e) = self.entry() && let Ok(t) = e.get_password() && !t.is_empty() { return Some(t) }
        crate::vfs::read_to_string(self.token_file()).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
    }

    /// Keeps the token in the keychain; where there is none (Linux without a
    /// Secret Service), in a file only this user can read.
    pub fn set_token(&self, token: &str) -> Result<()> {
        if let Some(e) = self.entry() && e.set_password(token).is_ok() { let _ = crate::vfs::remove_file(self.token_file()); return Ok(()) }
        let p = self.token_file();
        if let Some(d) = p.parent() { crate::vfs::create_dir_all(d).map_err(|e| local(d, e))? }
        write_private(&p, token.as_bytes())
    }

    pub fn forget_token(&self) {
        if let Some(e) = self.entry() { let _ = e.delete_credential(); }
        let _ = crate::vfs::remove_file(self.token_file());
    }

    // ------------------------------------------------------------ end-to-end encryption (cloud-e2ee.md §6.5)

    /// The signed-in account's id: keys are kept per account (two accounts on one device or one Apple ID).
    fn account_id(&self) -> String { self.load().user.map(|u| u.id).unwrap_or_default() }
    fn device_keys_file(&self) -> PathBuf { self.dir().join("e2ee").join(self.account_id()).join("device") }
    fn floor_file(&self, library: &str) -> PathBuf { self.dir().join("e2ee").join("floors").join(format!("{library}.json")) }
    fn keys_entry(&self) -> Option<KeychainEntry> { self.entry_for(&format!("{}/{}/e2ee", host(&self.base), self.account_id())) }

    fn kept(&self) -> Option<KeptKeys> {
        let text = zeroize::Zeroizing::new(self.keys_entry().and_then(|e| e.get_password().ok()).filter(|t| !t.is_empty())
            .or_else(|| crate::vfs::read_to_string(self.device_keys_file()).ok())?);
        serde_json::from_str(&text).ok()
    }

    fn keep(&self, k: &KeptKeys) -> Result<()> {
        let text = zeroize::Zeroizing::new(serde_json::to_string(k).expect("encodes"));
        if let Some(e) = self.keys_entry() && e.set_password(&text).is_ok() { let _ = crate::vfs::remove_file(self.device_keys_file()); return Ok(()) }
        let p = self.device_keys_file();
        if let Some(d) = p.parent() { crate::vfs::create_dir_all(d).map_err(|e| local(d, e))? }
        write_private(&p, text.as_bytes())
    }

    /// This device's own keys for end-to-end encryption, if it has any: in the Keychain or
    /// Keystore, else (no keychain: a test home, the preview) in a file only this user reads.
    pub fn device_keys(&self) -> Option<DeviceKeys> { self.kept().and_then(|k| DeviceKeys::decode(&zeroize::Zeroizing::new(k.device)).ok()) }

    /// Keeps this device's keys, with the device log entry they were checked against (the tests' devices).
    #[cfg(any(test, feature = "e2ee-fixtures"))]
    pub fn set_device_keys(&self, k: &DeviceKeys, trusted: &(u64, String)) -> Result<()> {
        self.keep(&KeptKeys { device: k.encode().to_string(), trusted: Some(trusted.clone()) })
    }

    /// Forgets this device's keys, its copy of the escrow key in the system's sync and the floors it
    /// kept (and what it unlocked): the account's folders are all plaintext and have been for
    /// [`KEYS_KEPT_FOR`] (cloud-e2ee-removal.md; the user, 2026-12-18).
    pub fn forget_device_keys(&self) {
        if let Some(e) = self.keys_entry() { let _ = e.delete_credential(); }
        let _ = crate::vfs::remove_file(self.device_keys_file());
        if let Some(e) = escrow() { e.remove(&self.base, &self.account_id()); }
        let _ = crate::vfs::remove_dir_all(self.dir().join("e2ee"));
        *self.keys.0.lock().unwrap() = None;
    }

    /// The account's folders as the service lists them: none encrypted since a while, this device's
    /// keys go ([`forget_device_keys`](Self::forget_device_keys)); one encrypted, the clock starts over.
    pub fn keys_no_longer_needed(&self, libs: &[Library]) {
        let encrypted = libs.iter().any(|l| l.encrypted());
        let since = self.load().plaintext_since;
        match (encrypted, since) {
            (true, Some(_)) => { let _ = self.update(|c| c.plaintext_since = None); }
            (false, None) if self.device_keys().is_some() || escrow().is_some_and(|e| e.get(&self.base, &self.account_id()).is_some()) => { let _ = self.update(|c| c.plaintext_since = Some(now())); }
            (false, Some(t)) if now().saturating_sub(t) >= KEYS_KEPT_FOR => { self.forget_device_keys(); let _ = self.update(|c| c.plaintext_since = None); }
            _ => {}
        }
    }

    /// The last device log entry this device has seen (not secret, kept with its keys): the service can't roll it back.
    pub fn trusted(&self) -> Option<(u64, String)> { self.kept().and_then(|k| k.trusted) }
    fn set_trusted(&self, t: &(u64, String)) {
        let Some(mut k) = self.kept() else { return };
        if k.trusted.as_ref() == Some(t) { return }
        k.trusted = Some(t.clone());
        let _ = self.keep(&k);
    }

    /// The account's keys opened with the recovery code (the one way into an encrypted folder no device
    /// has the keys for): kept for as long as the app runs, nothing written (cloud-e2ee-removal.md).
    pub fn unlock_with_code(&self, api: &Api, code: &str) -> Result<()> {
        let rk = RecoveryKey::parse(code).map_err(|e| Error::Locked(e.0))?;
        let u = super::e2ee::account::open_held(api, &rk).map_err(|e| Error::Locked(e.0))?;
        *self.keys.0.lock().unwrap() = Some(Arc::new(std::sync::Mutex::new(u)));
        self.keys.1.store(true, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    /// Whether the keys here came from the recovery code typed in this run.
    pub fn typed_code(&self) -> bool { self.keys.1.load(std::sync::atomic::Ordering::Relaxed) }

    /// The account's apps that encrypt (0.2.7–0.2.13) that keep its libraries encrypted for now (cloud-e2ee-removal.md
    /// §2), asked at most every ten minutes; a service from before this says none could be made plaintext (one old app
    /// standing in). Empty: they may be.
    pub fn old_apps(&self, api: &Api) -> Result<Vec<api::OldApp>> {
        const EVERY: u64 = 10 * 60 * 1000;
        if let Some((at, o)) = self.keys.2.lock().unwrap().clone() && now().saturating_sub(at) < EVERY { return Ok(o) }
        let o = api.old_apps()?.unwrap_or_else(|| vec![api::OldApp { device_name: String::new(), platform: String::new(), app_version: String::new(), last_seen: 0 }]);
        *self.keys.2.lock().unwrap() = Some((now(), o.clone()));
        Ok(o)
    }
    /// Forgets what the service said of apps that encrypt (its refusal said otherwise).
    fn old_apps_changed(&self) { *self.keys.2.lock().unwrap() = None }

    /// Whether this device makes an encrypted library plaintext now: no app that encrypts syncs the account, or
    /// the person typed the recovery code here (their choice; an older device then asks to be updated).
    pub fn may_convert(&self, api: &Api) -> Result<bool> { Ok(self.typed_code() || self.old_apps(api)?.is_empty()) }

    /// The account's keys, open, kept for as long as the app runs (`None`: this device has none yet).
    /// This device's own, else the escrow key's from the system's sync (a new iPhone on the same Apple ID),
    /// opened with nothing written.
    pub fn unlocked(&self, api: &Api) -> Result<Option<Arc<std::sync::Mutex<Unlocked>>>> {
        if let Some(u) = self.keys.0.lock().unwrap().clone() { return Ok(Some(u)) }
        let own = match (self.device_keys(), self.trusted()) {
            (Some(dk), Some(t)) => Some(super::e2ee::account::unlock(api, dk, &t).map_err(|e| locked(api, e))),
            _ => None,
        };
        let u = match own {
            Some(Ok(u)) => u,
            own => {
                let escrowed = escrow().and_then(|e| e.get(&self.base, &self.account_id()));
                let held = escrowed.and_then(|t| super::e2ee::unhex(t.trim()).ok()).and_then(|b| <[u8; 32]>::try_from(b).ok()).map(RecoveryKey::from_bytes);
                match held.map(|k| super::e2ee::account::open_held(api, &k)) {
                    Some(Ok(u)) => u,
                    _ => match own { Some(Err(e)) => return Err(e), _ => return Ok(None) },
                }
            }
        };
        let u = Arc::new(std::sync::Mutex::new(u));
        *self.keys.0.lock().unwrap() = Some(u.clone());
        Ok(Some(u))
    }

    /// Keeps keys unlocked (the tests' devices): the device's own keys with the log entry they're checked against.
    #[cfg(any(test, feature = "e2ee-fixtures"))]
    pub fn keep_unlocked(&self, u: Unlocked) -> Arc<std::sync::Mutex<Unlocked>> {
        if self.device_keys().is_some_and(|d| d.sign_hex() == u.device.sign_hex()) { self.set_trusted(&u.trusted()) } else { let _ = self.set_device_keys(&u.device, &u.trusted()); }
        let u = Arc::new(std::sync::Mutex::new(u));
        *self.keys.0.lock().unwrap() = Some(u.clone());
        u
    }

    /// Reads the device list again (a device paired or removed elsewhere, the keys rotated).
    pub fn refresh_keys(&self, api: &Api) -> Result<()> {
        let Some(u) = self.unlocked(api)? else { return Ok(()) };
        let r = { let mut u = u.lock().unwrap(); u.refresh(api).map(|_| (!u.held()).then(|| u.trusted())).map_err(|e| Error::Locked(e.0)) };
        if let Some(t) = r? { self.set_trusted(&t) }
        Ok(())
    }

    /// The encrypted libraries' names opened (the service keeps them sealed, `meta`), each found in
    /// `known` first (library id → the sealed name and what it opened to) and put there; one this
    /// device has no keys for keeps an empty name: shown locked, never downloaded under a made-up one.
    pub fn open_names(&self, api: &Api, libs: &mut [Library], known: &mut std::collections::HashMap<String, (String, String)>) {
        let mut u = None;
        for l in libs.iter_mut().filter(|l| l.encrypted() && l.name.is_empty()) {
            let Some(meta) = l.meta.clone() else { continue };
            if let Some((m, n)) = known.get(&l.id) && *m == meta { l.name = n.clone(); continue }
            if u.is_none() { match self.unlocked(api) { Ok(Some(x)) => u = Some(x), _ => return } }
            let Ok(v) = self.vault(api, &l.id) else { continue };
            let Some(u) = &u else { return };
            let Ok(n) = u.lock().unwrap().open_name(&v, &meta) else { continue };
            known.insert(l.id.clone(), (meta, n.clone()));
            l.name = n;
        }
    }

    /// What a sync of encrypted `library` needs: its keys, read again once if this device's are behind (rotated since).
    pub fn vault(&self, api: &Api, library: &str) -> Result<Arc<super::e2ee::vault::Vault>> {
        let u = self.unlocked(api)?.ok_or_else(|| Error::Locked(LOCKED.into()))?;
        let mut u = u.lock().unwrap();
        let v = u.vault(api, library).or_else(|_| { u.refresh(api)?; if !u.held() { self.set_trusted(&u.trusted()) } u.vault(api, library) }).map_err(|e| locked(api, e));
        drop(u);
        Ok(Arc::new(v?))
    }

    pub fn floor(&self, library: &str) -> Option<(u64, String)> { crate::vfs::read(self.floor_file(library)).ok().and_then(|b| serde_json::from_slice(&b).ok()) }
    pub fn set_floor(&self, library: &str, f: &(u64, String)) {
        let p = self.floor_file(library);
        if let Some(d) = p.parent() && crate::vfs::create_dir_all(d).is_ok() { let _ = crate::disk::write_atomic(&p, &serde_json::to_vec(f).expect("encodes")); }
    }

    pub fn is_encrypted(&self, library: &str) -> bool { self.load().encrypted.contains(library) }

    /// The account calls with this home's session.
    pub fn api(&self, http: Arc<dyn Http + Send + Sync>, platform: &str) -> Api { Api { http, base: self.base.clone(), token: self.token(), app: app_header(platform) } }

    // ------------------------------------------------------------ status kept per folder

    /// The last status a sync left for folder `key` (the CLI shows what the app's runtime saw).
    pub fn last_state(&self, key: &str) -> Option<SyncState> {
        crate::vfs::read(self.state_dir(key).join("status.json")).ok().and_then(|b| serde_json::from_slice(&b).ok())
    }

    pub fn set_last_state(&self, key: &str, s: &SyncState) {
        let d = self.state_dir(key);
        // Only what the sidebar says (synced at …), written after every round: never torn, but not
        // worth a full flush of the disk each time.
        if crate::vfs::create_dir_all(&d).is_ok() { let _ = crate::disk::write_atomic_with(&d.join("status.json"), &serde_json::to_vec(s).expect("status encodes"), false, crate::disk::Flush::Ordered); }
    }

    /// Whether folder `key` also syncs with GitHub (`<app data>/sync/<key>/github.json`): one or the other (§6.6).
    pub fn other_sync(&self, key: &str) -> bool { crate::vfs::metadata(self.data.join("sync").join(key).join("github.json")).is_ok() }

    /// Conflict records waiting in folder `key`.
    pub fn conflicts(&self, key: &str) -> usize { conflict::count(&self.data, key) }
}

impl Default for Home { fn default() -> Self { Home::new() } }

#[cfg(any(target_os = "ios", target_os = "android"))]
type KeychainEntry = keyring_core::Entry;
#[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
type KeychainEntry = keyring::Entry;
#[cfg(target_family = "wasm")]
type KeychainEntry = WebKeychain;

/// The browser's stand-in for the Keychain, for this device's end-to-end keys only: held in the
/// sync worker's memory, filled from IndexedDB before the first sync ([`web_keychain_seed`], the
/// worker having opened them with a key WebCrypto won't export), each change handed back to be
/// sealed and kept there, a removal to be dropped ([`set_web_keychain`]). Never in the folders or OPFS.
#[cfg(target_family = "wasm")]
pub struct WebKeychain(String);
#[cfg(target_family = "wasm")]
thread_local! {
    static WEB_KEYS: std::cell::RefCell<BTreeMap<String, zeroize::Zeroizing<String>>> = const { std::cell::RefCell::new(BTreeMap::new()) };
    static WEB_KEEP: std::cell::RefCell<Option<Box<dyn Fn(&str, Option<&str>)>>> = const { std::cell::RefCell::new(None) };
}
/// What IndexedDB kept for `account`, before anything reads it.
#[cfg(target_family = "wasm")]
pub fn web_keychain_seed(account: &str, value: &str) { WEB_KEYS.with(|k| k.borrow_mut().insert(account.into(), zeroize::Zeroizing::new(value.into()))); }
/// Called with each change (`None`: removed, as on signing out), to keep it.
#[cfg(target_family = "wasm")]
pub fn set_web_keychain(keep: Box<dyn Fn(&str, Option<&str>)>) { WEB_KEEP.with(|k| *k.borrow_mut() = Some(keep)); }
#[cfg(target_family = "wasm")]
impl WebKeychain {
    fn get_password(&self) -> std::result::Result<String, ()> { WEB_KEYS.with(|k| k.borrow().get(&self.0).map(|v| v.to_string())).ok_or(()) }
    fn set_password(&self, v: &str) -> std::result::Result<(), ()> {
        WEB_KEYS.with(|k| k.borrow_mut().insert(self.0.clone(), zeroize::Zeroizing::new(v.into())));
        WEB_KEEP.with(|k| if let Some(f) = &*k.borrow() { f(&self.0, Some(v)) });
        Ok(())
    }
    fn delete_credential(&self) -> std::result::Result<(), ()> {
        WEB_KEYS.with(|k| k.borrow_mut().remove(&self.0));
        WEB_KEEP.with(|k| if let Some(f) = &*k.borrow() { f(&self.0, None) });
        Ok(())
    }
}

// ------------------------------------------------------------ the account

/// The account's keys through its session, read only (cloud-e2ee-removal.md; the writes for the tests' encrypted libraries).
impl super::e2ee::account::KeyService for Api {
    fn key_log(&self, after: u64) -> super::e2ee::Result<Vec<(u64, String)>> {
        let l: api::KeyLog = self.call("GET", &format!("/v1/keys/log?after={after}"), None).map_err(e2)?;
        Ok(l.records.into_iter().map(|r| (r.seq, r.body)).collect())
    }
    fn key_boxes(&self) -> super::e2ee::Result<Vec<api::KeyBox>> { self.call::<api::KeyBoxes>("GET", "/v1/keys/boxes", None).map(|b| b.boxes).map_err(e2) }
    fn library_keys(&self, library: &str) -> super::e2ee::Result<Vec<api::LibraryKey>> {
        self.call::<api::LibraryKeys>("GET", &format!("/v1/libraries/{library}/keys"), None).map(|k| k.keys).map_err(e2)
    }
    #[cfg(any(test, feature = "e2ee-fixtures"))]
    fn append_key(&self, seq: u64, body: &str) -> super::e2ee::Result<()> {
        self.call::<api::KeyLog>("POST", "/v1/keys/log", Some(serde_json::to_value(api::KeyRecord { seq, body: body.into() }).expect("encodes"))).map(|_| ()).map_err(e2)
    }
    #[cfg(any(test, feature = "e2ee-fixtures"))]
    fn put_key_boxes(&self, put: &[api::KeyBox], remove: &[api::BoxAt]) -> super::e2ee::Result<()> {
        let b = api::PutKeyBoxes { boxes: put.to_vec(), remove: remove.to_vec() };
        self.call::<api::KeyBoxes>("PUT", "/v1/keys/boxes", Some(serde_json::to_value(b).expect("encodes"))).map(|_| ()).map_err(e2)
    }
    #[cfg(any(test, feature = "e2ee-fixtures"))]
    fn put_library_keys(&self, library: &str, keys: &[api::LibraryKey]) -> super::e2ee::Result<()> {
        let b = api::LibraryKeys { keys: keys.to_vec() };
        self.call::<api::LibraryKeys>("PUT", &format!("/v1/libraries/{library}/keys"), Some(serde_json::to_value(b).expect("encodes"))).map(|_| ()).map_err(e2)
    }
}

fn e2(e: Error) -> super::e2ee::Error { super::e2ee::Error(e.to_string()) }

/// The keys couldn't be read: 已锁定 only when the service answers. A network gone (or a sign-in run out, an
/// update asked for) meanwhile is that, not "this device can't open it", which would send the person to the
/// recovery code over a dropped connection (seen on staging, 12-18: the network cut while a folder's keys were read).
fn locked(api: &Api, e: super::e2ee::Error) -> Error { match api.status() { Err(down) => down, Ok(_) => Error::Locked(e.0) } }

#[cfg(any(test, feature = "e2ee-fixtures"))]
impl Api {
    /// A new end-to-end encrypted library, as 0.2.8–0.2.13 made them (the tests').
    pub fn create_encrypted(&self, keys: &super::e2ee::account::Unlocked, name: &str) -> Result<(Library, super::e2ee::vault::Vault)> {
        let l: Library = self.call("POST", "/v1/libraries", Some(serde_json::to_value(NewLibrary { name: String::new(), format: api::FORMAT, enc: Some(api::ENC_E2EE.into()), ..Default::default() }).expect("encodes")))?;
        let v = keys.new_library(self, &l.id).map_err(|e| Error::Other(e.to_string()))?;
        let meta = keys.seal_name(&v, name);
        let l = self.call("PATCH", &format!("/v1/libraries/{}", l.id), Some(serde_json::to_value(api::RenameLibrary { name: String::new(), meta: Some(meta) }).expect("encodes")))?;
        Ok((l, v))
    }
}

/// The account's calls (QuietCloud does a library's).
pub struct Api { pub http: Arc<dyn Http + Send + Sync>, pub base: String, pub token: Option<String>, pub app: String }


impl Api {
    fn call<T: serde::de::DeserializeOwned>(&self, method: &str, path: &str, body: Option<serde_json::Value>) -> Result<T> {
        let mut headers = vec![(api::H_PROTOCOL.into(), api::PROTOCOL.to_string()), (api::H_APP.into(), self.app.clone())];
        if let Some(t) = &self.token && !t.is_empty() { headers.push(("Authorization".into(), format!("Bearer {t}"))) }
        if body.is_some() { headers.push(("Content-Type".into(), "application/json".into())) }
        let r = self.http.send(Request { method: method.into(), url: format!("{}{path}", self.base), headers, body: body.map(|b| b.to_string().into_bytes()) })?;
        if !(200..300).contains(&r.status) { return Err(api::error_from(r.status, &r.body, now() / 1000)) }
        let body = if r.body.is_empty() { b"null".to_vec() } else { r.body };
        serde_json::from_slice(&body).map_err(|e| Error::Other(format!("{path}: {e}")))
    }

    /// Google's id token (or a test one: `test:<secret>:<email>` on staging, `fake:<email>` with [`super::FakeCloud`]) for a session.
    pub fn sign_in(&self, id_token: &str, device: &Device, platform: &str) -> Result<SignedIn> {
        let b = api::GoogleSignIn { id_token: id_token.into(), code: None, device_id: device.id.clone(), device_name: device.name.clone(), platform: platform.into() };
        self.call("POST", "/v1/auth/google", Some(serde_json::to_value(b).expect("encodes")))
    }
    /// Signs in with the code from Google's page, for the service to trade ([`api::GoogleCode`]).
    pub fn sign_in_code(&self, code: &api::GoogleCode, device: &Device, platform: &str) -> Result<SignedIn> {
        let b = api::GoogleSignIn { id_token: String::new(), code: Some(code.clone()), device_id: device.id.clone(), device_name: device.name.clone(), platform: platform.into() };
        self.call("POST", "/v1/auth/google", Some(serde_json::to_value(b).expect("encodes")))
    }
    /// Sign in with Apple's answer (`fake:<email>` as the identity token with [`super::FakeCloud`]).
    pub fn sign_in_apple(&self, a: &Apple, device: &Device, platform: &str) -> Result<SignedIn> {
        let b = api::AppleSignIn { identity_token: a.identity_token.clone(), authorization_code: a.authorization_code.clone(), nonce: a.nonce.clone(), name: a.name.clone(), device_id: device.id.clone(), device_name: device.name.clone(), platform: platform.into() };
        self.call("POST", "/v1/auth/apple", Some(serde_json::to_value(b).expect("encodes")))
    }
    /// A self-hosted server's key or a pairing code for a session (cloud-self-host.md §2.4).
    pub fn pair(&self, secret: &str, device: &Device, platform: &str) -> Result<SignedIn> {
        let b = api::PairSignIn { secret: secret.into(), device_id: device.id.clone(), device_name: device.name.clone(), platform: platform.into() };
        self.call("POST", "/v1/auth/pair", Some(serde_json::to_value(b).expect("encodes")))
    }
    /// A one-time code another device connects with (self-hosted).
    pub fn pair_code(&self) -> Result<api::PairCode> { self.call("POST", "/v1/pair", None) }
    /// A new server key; the old one stops working (self-hosted).
    pub fn rotate_key(&self) -> Result<api::NewKey> { self.call("POST", "/v1/selfhost/key", None) }
    pub fn status(&self) -> Result<api::Status> { self.call("GET", "/v1/status", None) }
    /// Sends a sign-in code to `email` (`fake:` addresses with [`super::FakeCloud`] get `123456`).
    pub fn email_start(&self, email: &str) -> Result<api::EmailSent> {
        self.call("POST", "/v1/auth/email/start", Some(serde_json::to_value(api::EmailStart { email: email.into() }).expect("encodes")))
    }
    /// The code sent to `email`, for a session.
    pub fn sign_in_email(&self, email: &str, code: &str, device: &Device, platform: &str) -> Result<SignedIn> {
        let b = api::EmailSignIn { email: email.into(), code: code.into(), device_id: device.id.clone(), device_name: device.name.clone(), platform: platform.into() };
        self.call("POST", "/v1/auth/email/verify", Some(serde_json::to_value(b).expect("encodes")))
    }
    pub fn logout(&self) -> Result<()> { self.call::<serde_json::Value>("POST", "/v1/auth/logout", None).map(|_| ()) }
    pub fn me(&self) -> Result<Me> { self.call("GET", "/v1/me", None) }
    /// Adds a way to sign in to this account; the ways it has now.
    pub fn link(&self, b: &api::LinkSignIn) -> Result<Vec<api::SignInMethod>> {
        self.call::<api::SignIns>("POST", "/v1/me/sign-ins", Some(serde_json::to_value(b).expect("encodes"))).map(|s| s.sign_ins)
    }
    /// Takes a way to sign in away (`google`, `apple`); never the last one.
    pub fn unlink(&self, provider: &str) -> Result<Vec<api::SignInMethod>> { self.call::<api::SignIns>("DELETE", &format!("/v1/me/sign-ins/{provider}"), None).map(|s| s.sign_ins) }
    /// Where the account is signed in, most recently used first.
    /// The account's apps that encrypt seen lately ([`api::OldApps`]); a service from before has none to say.
    pub fn old_apps(&self) -> Result<Option<Vec<api::OldApp>>> {
        match self.call::<api::OldApps>("GET", "/v1/me/old-apps", None) { Ok(o) => Ok(Some(o.old)), Err(Error::NotFound(_)) => Ok(None), Err(e) => Err(e) }
    }
    pub fn sessions(&self) -> Result<Vec<api::Session>> { self.call::<api::Sessions>("GET", "/v1/sessions", None).map(|s| s.sessions) }
    /// Signs one device out (`id` from [`Self::sessions`]), or every one, this one too (None).
    pub fn revoke(&self, id: Option<&str>) -> Result<api::Revoked> {
        self.call("DELETE", &id.map_or_else(|| "/v1/sessions".into(), |i| format!("/v1/sessions/{i}")), None)
    }
    /// Ends the sessions of the device with this id on the end-to-end device log (removed there).
    pub fn revoke_device(&self, device: &str) -> Result<api::Revoked> { self.call("DELETE", &format!("/v1/sessions?device={device}"), None) }
    pub fn libraries(&self) -> Result<Vec<Library>> { self.call::<Libraries>("GET", "/v1/libraries", None).map(|l| l.libraries) }
    pub fn create(&self, name: &str) -> Result<Library> { self.call("POST", "/v1/libraries", Some(serde_json::to_value(NewLibrary { name: name.into(), format: api::FORMAT, ..Default::default() }).expect("encodes"))) }
    pub fn remove(&self, id: &str) -> Result<()> { self.call::<serde_json::Value>("DELETE", &format!("/v1/libraries/{id}"), None).map(|_| ()) }
    /// The library's name, on every device that names its folder after it (the web, a phone's first download).
    pub fn rename(&self, id: &str, name: &str) -> Result<Library> { self.call("PATCH", &format!("/v1/libraries/{id}"), Some(serde_json::to_value(api::RenameLibrary { name: name.into(), meta: None }).expect("encodes"))) }
    /// Libraries removed in the last 30 days, newest first.
    pub fn deleted(&self) -> Result<Vec<api::DeletedLibrary>> { self.call::<api::DeletedLibraries>("GET", "/v1/libraries?deleted=1", None).map(|l| l.libraries) }
    pub fn undelete(&self, id: &str) -> Result<Library> { self.call("POST", &format!("/v1/libraries/{id}/undelete"), None) }
    /// Where the account's space goes, by folder (管理空间).
    pub fn space(&self) -> Result<api::Space> { self.call("GET", "/v1/me/space", None) }
    /// 清除历史版本: only the folder's current files stay; the space is freed within minutes.
    pub fn clear_history(&self, id: &str) -> Result<api::Space> { self.clear(id, &api::ClearHistory::default()) }
    /// 清除历史版本 by time or by file ([`api::ClearHistory`]); the space as it is then.
    /// A service before these (no `types` in its space) would read any of them as clearing it all: refused here.
    pub fn clear(&self, id: &str, what: &api::ClearHistory) -> Result<api::Space> {
        if !what.all() && !self.space()?.libraries.iter().any(|l| l.id == id && l.types.known) {
            return Err(Error::NotFound(format!("no route POST /v1/libraries/{id}/history/clear with a body")))
        }
        self.call("POST", &format!("/v1/libraries/{id}/history/clear"), (!what.all()).then(|| serde_json::to_value(what).expect("encodes")))
    }
    /// 云端空间's list of one folder: `list` of `kind` (None: all), sorted, `limit` from `offset`.
    pub fn space_files(&self, id: &str, list: api::SpaceList, kind: Option<api::SpaceType>, sort: api::SpaceSort, offset: u64, limit: u64) -> Result<api::SpaceFiles> {
        self.call("GET", &format!("/v1/libraries/{id}/space/files?view={}&type={}&sort={}&offset={offset}&limit={limit}", list.key(), kind.map_or("all", |k| k.key()), sort.key()), None)
    }
    /// 永久删除 a folder removed from the cloud, not waiting for its 30 days.
    pub fn purge(&self, id: &str) -> Result<api::Space> { self.call("POST", &format!("/v1/libraries/{id}/purge"), None) }
    /// Starts an export of every folder (with every older version when `history`); one at a time.
    pub fn start_export(&self, history: bool) -> Result<api::Export> { self.call("POST", "/v1/me/export", Some(serde_json::to_value(api::NewExport { history }).expect("encodes"))) }
    /// The account's exports, newest first; a ready one's `url` comes from [`Api::export`].
    pub fn exports(&self) -> Result<Vec<api::Export>> { self.call::<api::Exports>("GET", "/v1/me/export", None).map(|e| e.exports) }
    pub fn export(&self, id: &str) -> Result<api::Export> { self.call("GET", &format!("/v1/me/export/{id}"), None) }
    /// Deletes the account and everything in the cloud (`confirm`: its email); the files on computers stay.
    pub fn delete_account(&self, confirm: &str) -> Result<()> { self.call::<serde_json::Value>("DELETE", "/v1/me", Some(serde_json::to_value(api::DeleteAccount { confirm: confirm.into() }).expect("encodes"))).map(|_| ()) }
    /// A file's versions, newest first.
    pub fn history(&self, library: &str, path: &str) -> Result<Vec<FileVersion>> {
        // In the body: addresses end up in the service's logs, file names mustn't.
        self.call::<api::History>("POST", &format!("/v1/libraries/{library}/history"), Some(serde_json::json!({ "path": path }))).map(|h| h.versions)
    }
    pub fn log(&self, library: &str, limit: usize) -> Result<Log> { self.call("GET", &format!("/v1/libraries/{library}/log?limit={limit}"), None) }
    /// The log before `before` (a seq; None: from the head), newest first, at most 500.
    /// Swaps an encrypted library for its plaintext copy ([`decrypt_folder`]).
    pub fn decrypt(&self, library: &str, b: &api::DecryptLibrary) -> Result<api::Head> {
        self.call("POST", &format!("/v1/libraries/{library}/decrypt"), Some(serde_json::to_value(b).expect("encodes")))
    }
    /// Swaps a plaintext library for its encrypted copy (cloud-e2ee.md §8; [`encrypt_folder`]).
    pub fn encrypt(&self, library: &str, b: &api::EncryptLibrary) -> Result<api::Head> {
        self.call("POST", &format!("/v1/libraries/{library}/encrypt"), Some(serde_json::to_value(b).expect("encodes")))
    }

    pub fn log_before(&self, library: &str, before: Option<u64>, limit: usize) -> Result<Log> {
        let b = before.map(|b| format!("&before={b}")).unwrap_or_default();
        self.call("GET", &format!("/v1/libraries/{library}/log?limit={limit}{b}"), None)
    }
}

/// What Sign in with Apple's sheet gave (the identity token and code as text, the raw nonce).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Apple { pub identity_token: String, pub authorization_code: String, pub nonce: String, pub name: Option<String> }

/// Signs in with `id_token` and keeps the session; returns who it is.
pub fn sign_in(home: &Home, http: Arc<dyn Http + Send + Sync>, id_token: &str, platform: &str) -> Result<User> {
    let device = home.device()?;
    let s = home.api(http, platform).sign_in(id_token, &device, platform)?;
    keep(home, s)
}

/// Signs in with the code from Google's desktop page and keeps the session; returns who it is.
/// The service trades the code (so this computer needn't reach Google, which a proxy may keep it
/// from); one that can't yet ([`traded_here`]) gets the id token traded here with `exchange`.
pub fn sign_in_code(home: &Home, http: Arc<dyn Http + Send + Sync>, code: &api::GoogleCode, exchange: &dyn Fn() -> Result<String>, platform: &str) -> Result<User> {
    let device = home.device()?;
    let api = home.api(http, platform);
    let s = match api.sign_in_code(code, &device, platform) {
        Err(e) if traded_here(&e) => api.sign_in(&exchange()?, &device, platform)?,
        r => r?,
    };
    keep(home, s)
}

/// Whether the service turned Google's code away for this computer to trade itself: an older
/// service asks for the id token, one without the desktop client's secret for no code.
pub fn traded_here(e: &Error) -> bool { matches!(e, Error::Other(m) if m == "id_token" || m == "code") }

/// Signs in with Sign in with Apple's answer and keeps the session; returns who it is.
pub fn sign_in_apple(home: &Home, http: Arc<dyn Http + Send + Sync>, a: &Apple, platform: &str) -> Result<User> {
    let device = home.device()?;
    let s = home.api(http, platform).sign_in_apple(a, &device, platform)?;
    keep(home, s)
}

/// Connects this device to a server of the person's own and syncs with it from now on: checks
/// it is one, pairs with the link's secret, keeps the session, chooses it ([`select`]).
pub fn connect(http: Arc<dyn Http + Send + Sync>, c: &Connection, platform: &str) -> Result<(Home, User)> {
    let home = Home::for_base(&c.base);
    connect_in(&home, http, c, platform)?;
    select(&home.data, Some(&c.base))?;
    Ok((home.clone(), home.load().user.expect("just connected")))
}

/// [`connect`] in `home` (for `c.base`), without choosing it.
pub fn connect_in(home: &Home, http: Arc<dyn Http + Send + Sync>, c: &Connection, platform: &str) -> Result<User> {
    let api = Api { http: http.clone(), base: c.base.clone(), token: None, app: app_header(platform) };
    let st = api.status().map_err(|e| match e { Error::Offline(m) => Error::Offline(m), _ => Error::Other(format!("{} isn't a Quiet sync server", c.base)) })?;
    if !st.self_hosted() { return Err(Error::Other(format!("{} is Quiet's own service: sign in instead", c.base))) }
    let device = home.device()?;
    // A server deployed a moment ago may still be setting up its database: a failure that isn't the key is tried again.
    let mut tries = 0;
    let s = loop {
        match api.pair(&c.secret, &device, platform) {
            Err(e) if !matches!(e, Error::Auth(_)) && tries < if cfg!(test) { 0 } else { 20 } => { tries += 1; std::thread::sleep(std::time::Duration::from_secs(3)) }
            r => break r?,
        }
    };
    keep(home, s)
}

/// Signs in with the code sent to `email` and keeps the session; returns who it is.
pub fn sign_in_email(home: &Home, http: Arc<dyn Http + Send + Sync>, email: &str, code: &str, platform: &str) -> Result<User> {
    let device = home.device()?;
    let s = home.api(http, platform).sign_in_email(email, code, &device, platform)?;
    keep(home, s)
}

/// What a person types for a code: full-width digits (a Chinese input method) as ASCII, spaces,
/// dashes and anything else that isn't a digit left out (as pasted from the email).
pub fn clean_code(s: &str) -> String {
    s.chars().filter_map(|c| match c { '0'..='9' => Some(c), '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32), _ => None }).collect()
}

fn keep(home: &Home, s: SignedIn) -> Result<User> {
    home.set_token(&s.token)?;
    let user = s.user.clone();
    home.update(|c| { c.user = Some(user); c.expired = false })?;
    // signing in is turning sync on (`switched_off`)
    let _ = set_switch(&home.data, true);
    Ok(s.user)
}

/// Signs out: the session ends at the service (when reachable) and leaves the keychain; folders stay on disk, unlinked.
pub fn sign_out(home: &Home, http: Arc<dyn Http + Send + Sync>, platform: &str) -> Result<()> {
    let api = home.api(http, platform);
    if api.token.is_some() { let _ = api.logout(); }
    home.forget_token();
    let _ = set_switch(&home.data, true);
    home.update(|c| { c.user = None; c.expired = false; c.folders.clear(); c.former.clear() })
}

// ------------------------------------------------------------ one sync of a folder

/// How a sync ended (an error aside).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
    Synced,
    /// The person paused a first upload after `done` of `total` files.
    Paused { done: u64, total: u64 },
    /// First sync with files on both sides: nothing was done (`Reason::FirstChoice`).
    NeedsChoice,
}

/// What a sync needs besides the folder: the service, the session, this device.
pub struct Run<'a> {
    pub home: &'a Home,
    pub http: Arc<dyn Http + Send + Sync>,
    pub token: String,
    pub user: String,
    pub device: Device,
    pub app: String,
    /// The person's pause: set, requests under way are given up at once (a first upload or download stops in a second).
    pub stop: Option<Arc<std::sync::atomic::AtomicBool>>,
}

impl Run<'_> {
    /// `library` as a remote; an end-to-end encrypted one with the account's keys and the highest
    /// commit seen before (`Err` when this device can't unlock it: [`LOCKED`]).
    pub fn remote(&self, library: &str) -> Result<QuietCloud> {
        let s = Session { base: self.home.base.clone(), token: self.token.clone(), device_id: self.device.id.clone(), device_name: self.device.name.clone(), app: self.app.clone() };
        let c = QuietCloud::new(self.http.clone(), s, library).with_cache(self.home.objects(&self.user)).with_stop(self.stop.clone());
        let c = if self.home.is_encrypted(library) { c.with_vault(self.home.vault(&self.api(), library)?).with_floor(self.home.floor(library)) } else { c };
        // Contents fetched ahead waiting (a browser's step): taken first, and nothing fetched ahead
        // here besides; none (a computer, a phone): the next batch is fetched while one is written.
        Ok(if self.home.ahead.bytes() > 0 { c.with_ahead(self.home.ahead.clone()) } else { c })
    }
    pub fn api(&self) -> Api { Api { http: self.http.clone(), base: self.home.base.clone(), token: Some(self.token.clone()), app: self.app.clone() } }
}

/// The folder as a first upload's batch sees it: the files not yet let in
/// are not there. Writing one of them (another device made a file of the same
/// name meanwhile) stops the batch, and the folder is synced whole instead.
struct Gate<'a> { inner: &'a dyn Folder, hidden: HashSet<String> }

const GATED: &str = "a held-back file changed remotely";

impl Folder for Gate<'_> {
    fn root(&self) -> Option<&Path> { self.inner.root() }
    fn list(&self) -> Result<Vec<Local>> { Ok(self.inner.list()?.into_iter().filter(|f| !self.hidden.contains(&f.path)).collect()) }
    fn read(&self, path: &str) -> Result<Vec<u8>> { self.inner.read(path) }
    fn read_if_there(&self, path: &str) -> Result<Option<Vec<u8>>> { if self.hidden.contains(path) { return Err(Error::Other(GATED.into())) } self.inner.read_if_there(path) }
    fn write(&self, path: &str, bytes: &[u8]) -> Result<()> { if self.hidden.contains(path) { return Err(Error::Other(GATED.into())) } self.inner.write(path, bytes) }
    fn write_over(&self, path: &str, bytes: &[u8], was: Option<&[u8]>, batched: bool, late: &mut engine::Late) -> Result<bool> {
        if self.hidden.contains(path) { return Err(Error::Other(GATED.into())) }
        self.inner.write_over(path, bytes, was, batched, late)
    }
    fn remove(&self, path: &str) -> Result<()> { if self.hidden.contains(path) { return Err(Error::Other(GATED.into())) } self.inner.remove(path) }
    fn exists(&self, path: &str) -> bool { self.inner.exists(path) }
    fn respell(&self, from: &str, to: &str) -> Result<()> {
        if self.hidden.iter().any(|h| h.strip_prefix(from).is_some_and(|r| r.is_empty() || r.starts_with('/'))) { return Err(Error::Other(GATED.into())) }
        self.inner.respell(from, to)
    }
}

fn absorb(all: &mut Outcome, o: Outcome) {
    all.uploaded.extend(o.uploaded); all.downloaded.extend(o.downloaded); all.merged.extend(o.merged); all.conflicts.extend(o.conflicts);
    all.too_large.extend(o.too_large); all.large.extend(o.large); all.skipped = o.skipped; all.missing = o.missing;
    if o.commit.is_some() { all.commit = o.commit }
}

/// One sync of `link`'s folder (§6.3, §6.4): under the folder's lock; a big
/// first upload in batches with progress, stopping between batches when
/// `paused()` says so; conflicts become records (§6.5). `progress(phase, done, total, bytes)`: files, and bytes (done, all) where known.
/// The head is asked together with what changed since the last sync (one request).
pub fn sync_folder(run: &Run, link: &Link, paused: &dyn Fn() -> bool, progress: &dyn Fn(Phase, u64, u64, Option<(u64, u64)>)) -> Result<(Done, Outcome)> {
    sync_in(run, link, &Dir(link.path.clone()), false, paused, progress)
}

/// [`sync_folder`] after an edit here: the head is taken to be where the
/// last sync left it, so the edit goes up in one request. Safe when it has
/// moved: the push is refused with the head and the sync goes on from there.
/// When there turns out to be nothing to push, the head is asked after all.
pub fn sync_edit(run: &Run, link: &Link, paused: &dyn Fn() -> bool, progress: &dyn Fn(Phase, u64, u64, Option<(u64, u64)>)) -> Result<(Done, Outcome)> {
    sync_in(run, link, &Dir(link.path.clone()), true, paused, progress)
}

/// [`sync_folder`] (or [`sync_edit`], `assume`) through `folder`, which
/// stands for the link's folder: the web client's notes what each write replaces.
pub fn sync_in(run: &Run, link: &Link, folder: &dyn Folder, assume: bool, paused: &dyn Fn() -> bool, progress: &dyn Fn(Phase, u64, u64, Option<(u64, u64)>)) -> Result<(Done, Outcome)> {
    // Paused in the middle of a request (given up, `Run::stop`): paused where the progress was, not a failure.
    let at = std::cell::Cell::new((0u64, 0u64));
    // The bar never goes back: files added meanwhile grow the total, not shrink what's done.
    let shown = std::cell::Cell::new((Phase::Checking, 0f64));
    let told = |p: Phase, done: u64, total: u64, bytes: Option<(u64, u64)>| {
        let first = matches!(p, Phase::FirstUpload | Phase::FirstDownload);
        if first { at.set((done, total)) }
        let bytes = bytes.map(|(b, all)| {
            if !first || all == 0 { return (b, all) }
            let (q, f) = shown.get();
            let f = if q == p { f.max(b as f64 / all as f64) } else { b as f64 / all as f64 };
            shown.set((p, f.min(1.)));
            (((f.min(1.)) * all as f64) as u64, all)
        });
        progress(p, done, total, bytes)
    };
    // End-to-end encryption is gone (cloud-e2ee-removal.md): an encrypted library is made plaintext before
    // anything of this folder goes up, by this device if it has the keys, once no app that encrypts (0.2.7–0.2.13)
    // syncs the account; until then it syncs encrypted as before, nothing said. One without the keys syncs it
    // once another has made it plaintext (until then 需要处理, with the recovery code).
    let listed = || run.api().libraries().ok().and_then(|ls| ls.into_iter().find(|l| l.id == link.library));
    let decrypt = || {
        if !run.home.may_convert(&run.api())? { return Ok(()) }
        match decrypt_folder(run, link, &|d, t| progress(Phase::Converting, d, t, None)) {
            // No keys here: synced encrypted if it can be, else 需要处理.
            Ok(()) | Err(Error::Locked(_)) => Ok(()),
            // An app that encrypts came back meanwhile: encrypted for now.
            Err(Error::Other(m)) if m == api::OLD_APPS => { run.home.old_apps_changed(); Ok(()) }
            Err(e) => Err(e),
        }
    };
    if run.home.is_encrypted(&link.library) { decrypt()? }
    let mut r = sync_inner(run, link, folder, assume, paused, &told);
    // Encrypted, this device didn't know (joined it so, or synced last before it was): marked, made plaintext, synced again.
    if let Err(e) = &r && encrypted_now(e) && !run.home.is_encrypted(&link.library) && listed().is_some_and(|l| l.encrypted()) {
        run.home.update(|c| c.encrypted.insert(link.library.clone()))?;
        decrypt()?;
        r = sync_inner(run, link, folder, assume, paused, &told);
    }
    // Made plaintext on another device meanwhile: marked, synced again in the clear.
    if r.is_err() && run.home.is_encrypted(&link.library) && listed().is_some_and(|l| !l.encrypted()) {
        run.home.update(|c| c.encrypted.remove(&link.library))?;
        r = sync_inner(run, link, folder, assume, paused, &told);
    }
    // A device added since this one read the device list: read it again, once.
    if let Err(Error::Other(m)) = &r && (m.contains(super::e2ee::vault::UNKNOWN_SIGNER) || m.contains("no key for epoch")) && run.home.refresh_keys(&run.api()).is_ok() {
        r = sync_inner(run, link, folder, assume, paused, &told);
    }
    match r {
        Err(_) if paused() => { let (done, total) = at.get(); Ok((Done::Paused { done, total }, Outcome::default())) }
        r => { if r.is_ok() { settle_reversed(run, link, folder) } r }
    }
}

/// Whether `e` says the library is end-to-end encrypted (read without keys, or a plaintext push refused).
fn encrypted_now(e: &Error) -> bool { matches!(e, Error::Other(m) if m.contains("end-to-end encrypted")) }

/// Library `id` is called `name` now. One still encrypted (no device has made it plaintext yet) keeps its
/// sealed name until then: nothing here seals any more.
pub fn rename_library(home: &Home, api: &Api, id: &str, name: &str) -> Result<Library> {
    if home.is_encrypted(id) { return Err(Error::Locked(LOCKED.into())) }
    api.rename(id, name)
}

/// A new library named `name` (always plaintext: end-to-end encryption is gone, cloud-e2ee-removal.md).
pub fn create_library(api: &Api, name: &str) -> Result<Library> { api.create(name) }

/// Encrypts the plaintext library folder `link` syncs with, as 0.2.8–0.2.13 did (cloud-e2ee.md §8): the tests' encrypted libraries: every commit the
/// service keeps, oldest first, copied encrypted (their time, device and message as they were),
/// then the head swapped for the copy in one step, and the service lets go of the plaintext. Cut
/// short, it goes on where it was (the same contents under the same key give the same ids, and
/// what is up already isn't sent again); another device syncing meanwhile: the new commits too, and
/// the swap tried again. `progress(done, total)` by commits.
#[cfg(any(test, feature = "e2ee-fixtures"))]
pub fn encrypt_folder(run: &Run, link: &Link, name: &str, progress: &dyn Fn(u64, u64)) -> Result<()> {
    let api = run.api();
    let u = run.home.unlocked(&api)?.ok_or_else(|| Error::Locked(LOCKED.into()))?;
    let lib = &link.library;
    if run.home.is_encrypted(lib) { return Ok(()) }
    let s = Session { base: run.home.base.clone(), token: run.token.clone(), device_id: run.device.id.clone(), device_name: run.device.name.clone(), app: run.app.clone() };
    let plain = QuietCloud::new(run.http.clone(), s.clone(), lib).with_cache(run.home.objects(&run.user));
    let (vault, keys) = {
        let u = u.lock().unwrap();
        // A migration cut short left its key: the same one, so what went up already is found again.
        let v = if super::e2ee::account::KeyService::library_keys(&api, lib).map_err(|e| Error::Other(e.0))?.is_empty() { u.new_library(&api, lib) } else { u.vault(&api, lib) };
        let v = Arc::new(v.map_err(|e| Error::Locked(e.0))?);
        let keys = super::e2ee::account::KeyService::library_keys(&api, lib).map_err(|e| Error::Other(e.0))?;
        (v, keys)
    };
    let meta = u.lock().unwrap().seal_name(&vault, name);
    let sealed = QuietCloud::new(run.http.clone(), s, lib).with_vault(vault);
    // Where a migration cut short got to: the copies it uploaded, in order (a restart goes on from
    // the last; the service is asked again only for what the next ones need).
    let dir = run.home.state_dir(&link.key);
    let saved = dir.join("encrypting.json");
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Saved { library: String, copied: Vec<(String, String)> }
    let mut copied: Vec<(String, String)> = crate::vfs::read(&saved).ok().and_then(|b| serde_json::from_slice::<Saved>(&b).ok()).filter(|s| s.library == *lib).map(|s| s.copied).unwrap_or_default(); // (plaintext, encrypted)
    let keep = |copied: &[(String, String)]| -> Result<()> {
        crate::vfs::create_dir_all(&dir).map_err(|e| Error::Local(e.to_string()))?;
        crate::disk::write_atomic(&saved, &serde_json::to_vec(&Saved { library: lib.clone(), copied: copied.to_vec() }).expect("encodes")).map_err(|e| Error::Local(e.to_string()))
    };
    let forget = || { let _ = crate::vfs::remove_file(&saved); };
    for _ in 0..5 {
        // The log, oldest first.
        let mut log: Vec<api::LogEntry> = vec![];
        let mut before = None;
        loop {
            let page = api.log_before(lib, before, 500)?.commits;
            let Some(last) = page.last() else { break };
            before = Some(last.seq);
            log.extend(page);
        }
        log.reverse();
        // What was copied is the log's beginning; anything else (the history cleared since) starts over.
        if !copied.iter().zip(&log).all(|((p, _), e)| *p == e.commit) || copied.len() > log.len() { copied.clear() }
        let expect = log.last().map(|e| e.commit.clone());
        let total = log.len() as u64;
        let files_of = |c: &str| -> Result<std::collections::BTreeMap<String, (String, u64)>> { Ok(plain.files(c)?.into_iter().map(|(p, i)| (p, (i.sha, i.size.unwrap_or(0)))).collect()) };
        let mut prev_files = match copied.last() { Some((p, _)) => { plain.prefetch_commits(std::slice::from_ref(p)); files_of(p)? } None => Default::default() };
        progress(copied.len() as u64, total);
        // A window of commits at a time: their commits and folders fetched together, then the files
        // they change in groups of about GROUP bytes (fetched side by side), each group's copies
        // sealed and uploaded together, and where it got to kept.
        const WINDOW: usize = 200;
        const GROUP: u64 = 16 * 1024 * 1024;
        let todo = log[copied.len()..].to_vec();
        for window in todo.chunks(WINDOW) {
            let ids: Vec<String> = window.iter().map(|e| e.commit.clone()).collect();
            plain.prefetch_commits(&ids);
            let mut lists = vec![];
            for e in window { lists.push(files_of(&e.commit)?) }
            let mut at = 0;
            while at < window.len() {
                // A group: commits until the files they change come to GROUP bytes (at least one).
                let (mut end, mut bytes, mut want) = (at, 0u64, vec![]);
                let mut before = prev_files.clone();
                while end < window.len() && (end == at || bytes < GROUP) {
                    for (p, (sha, size)) in &lists[end] { if before.get(p).map(|x| &x.0) != Some(sha) { want.push(sha.clone()); bytes += size } }
                    before = lists[end].clone();
                    end += 1;
                }
                plain.prefetch_blobs(&want)?;
                let mut pending = vec![];
                let mut made = vec![];
                for (e, files) in window[at..end].iter().zip(&lists[at..end]) {
                    let c = plain.commit_obj(&e.commit)?;
                    let mut changes: Vec<(String, Option<Vec<u8>>)> = vec![];
                    for (p, (sha, _)) in files { if prev_files.get(p).map(|x| &x.0) != Some(sha) { changes.push((p.clone(), Some(plain.blob(sha)?))) } }
                    for p in prev_files.keys() { if !files.contains_key(p) { changes.push((p.clone(), None)) } }
                    let parent = made.last().map(|(_, s): &(String, String)| s.clone()).or_else(|| copied.last().map(|(_, s)| s.clone()));
                    let id = sealed.seal_copy_pending(parent.as_deref(), &c, &e.commit, &changes, &mut pending)?;
                    made.push((e.commit.clone(), id));
                    prev_files = files.clone();
                }
                sealed.upload_pending(&pending)?;
                plain.forget_blobs();
                copied.extend(made);
                keep(&copied)?;
                progress(copied.len() as u64, total);
                at = end;
            }
        }
        let by: std::collections::HashMap<&str, &str> = copied.iter().map(|(p, s)| (p.as_str(), s.as_str())).collect();
        let commits: Vec<String> = log.iter().filter_map(|e| by.get(e.commit.as_str()).map(|s| s.to_string())).collect();
        let times: Vec<u64> = log.iter().map(|e| e.time).collect();
        // Nothing in the cloud yet: switched with no history (a device with the keys joining an empty library).
        let body = api::EncryptLibrary { expect, commits, times, meta: meta.clone(), keys: keys.clone() };
        // The answer lost (the connection cut, a server error): asked again, the service says it was
        // switched already, or switches it now.
        let mut r = api.encrypt(lib, &body);
        for wait in [2, 10, 30] {
            if !matches!(r, Err(Error::Offline(_))) { break }
            std::thread::sleep(std::time::Duration::from_secs(if cfg!(test) { 0 } else { wait }));
            r = api.encrypt(lib, &body);
        }
        match r {
            Ok(head) => {
                run.home.update(|c| c.encrypted.insert(lib.clone()))?;
                forget();
                // This device's sync state moves to the copy of where it was.
                if let Ok(mut st) = State::load(&dir) && let Some(c) = st.commit.clone() && let Some(s) = by.get(c.as_str()) { st.commit = Some(s.to_string()); st.save(&dir)?; }
                if let Some(h) = head.commit { run.home.set_floor(lib, &(copied.len() as u64, h)) }
                return Ok(())
            }
            Err(Error::Rejected) => continue,   // another device synced meanwhile: its commits too
            Err(Error::Offline(m)) => return Err(Error::Offline(m)),
            // Refused (copies the service no longer has, say): the next try copies all of it again.
            Err(e) => { forget(); return Err(e) }
        }
    }
    Err(Error::Rejected)
}

/// Makes the end-to-end encrypted library folder `link` syncs with plaintext (cloud-e2ee-removal.md):
/// every commit the service keeps, oldest first, opened and copied in the clear (their time, device and
/// message as they were, `migrated_from` naming the original), checked against the original, then the
/// head swapped for the copy in one step. Cut short, it goes on where it was (the same contents give
/// the same ids, and what is up already isn't sent again); another device syncing meanwhile: the new
/// commits too, and the swap tried again. Needs the keys here (`Error::Locked` without).
/// `progress(done, total)` by commits.
///
/// Part of the E2EE compatibility layer, cleared with it in a version the user picks (cloud-e2ee-removal.md §4).
pub fn decrypt_folder(run: &Run, link: &Link, progress: &dyn Fn(u64, u64)) -> Result<()> {
    let api = run.api();
    let lib = &link.library;
    if !run.home.is_encrypted(lib) { return Ok(()) }
    let mut libs = api.libraries()?;
    let Some(listed) = libs.iter().position(|l| l.id == *lib) else { return Err(Error::NotFound("the folder's library is gone from the cloud".into())) };
    // Plaintext already (another device made it so): marked, and synced as such.
    if !libs[listed].encrypted() { run.home.update(|c| c.encrypted.remove(lib))?; return Ok(()) }
    run.home.open_names(&api, &mut libs, &mut Default::default());
    let name = Some(libs[listed].name.clone()).filter(|n| !n.is_empty()).or_else(|| link.path.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| "Quiet".into());
    // The device list as it is now: every commit's signer on it (one added since this device last read it).
    let _ = run.home.refresh_keys(&api);
    let sealed = run.remote(lib)?;
    if !sealed.sealed() { return Err(Error::Locked(LOCKED.into())) }
    let s = Session { base: run.home.base.clone(), token: run.token.clone(), device_id: run.device.id.clone(), device_name: run.device.name.clone(), app: run.app.clone() };
    let plain = QuietCloud::new(run.http.clone(), s, lib).with_cache(run.home.objects(&run.user));
    let dir = run.home.state_dir(&link.key);
    let saved = dir.join("decrypting.json");
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Saved { library: String, copied: Vec<(String, String)> }
    let mut copied: Vec<(String, String)> = crate::vfs::read(&saved).ok().and_then(|b| serde_json::from_slice::<Saved>(&b).ok()).filter(|s| s.library == *lib).map(|s| s.copied).unwrap_or_default(); // (encrypted, plaintext)
    let keep = |copied: &[(String, String)]| -> Result<()> {
        crate::vfs::create_dir_all(&dir).map_err(|e| Error::Local(e.to_string()))?;
        crate::disk::write_atomic(&saved, &serde_json::to_vec(&Saved { library: lib.clone(), copied: copied.to_vec() }).expect("encodes")).map_err(|e| Error::Local(e.to_string()))
    };
    let forget = || { let _ = crate::vfs::remove_file(&saved); };
    type Files = std::collections::BTreeMap<String, (String, u64)>;
    for _ in 0..5 {
        let mut log: Vec<api::LogEntry> = vec![];
        let mut before = None;
        loop {
            let page = api.log_before(lib, before, 500)?.commits;
            let Some(last) = page.last() else { break };
            before = Some(last.seq);
            log.extend(page);
        }
        log.reverse();
        if !copied.iter().zip(&log).all(|((e, _), l)| *e == l.commit) || copied.len() > log.len() { copied.clear() }
        let expect = log.last().map(|e| e.commit.clone());
        let total = log.len() as u64;
        let files_of = |from: &QuietCloud, c: &str| -> Result<Files> { Ok(from.files(c)?.into_iter().map(|(p, i)| (p, (i.sha, i.size.unwrap_or(0)))).collect()) };
        let mut prev_files: Files = match copied.last() { Some((_, p)) => files_of(&plain, p)?, None => Default::default() };
        progress(copied.len() as u64, total);
        const WINDOW: usize = 200;
        const GROUP: u64 = 16 * 1024 * 1024;
        let todo = log[copied.len()..].to_vec();
        for window in todo.chunks(WINDOW) {
            let ids: Vec<String> = window.iter().map(|e| e.commit.clone()).collect();
            sealed.prefetch_commits(&ids);
            let mut lists = vec![];
            for e in window { lists.push(files_of(&sealed, &e.commit)?) }
            let mut at = 0;
            while at < window.len() {
                let (mut end, mut bytes, mut want) = (at, 0u64, vec![]);
                let mut before = prev_files.clone();
                while end < window.len() && (end == at || bytes < GROUP) {
                    for (p, (sha, size)) in &lists[end] { if before.get(p).map(|x| &x.0) != Some(sha) { want.push(sha.clone()); bytes += size } }
                    before = lists[end].clone();
                    end += 1;
                }
                sealed.prefetch_blobs(&want)?;
                let mut pending = vec![];
                let mut made = vec![];
                for (e, files) in window[at..end].iter().zip(&lists[at..end]) {
                    let c = sealed.commit_obj(&e.commit)?;
                    let mut changes: Vec<(String, Option<Vec<u8>>)> = vec![];
                    for (p, (sha, _)) in files { if prev_files.get(p).map(|x| &x.0) != Some(sha) { changes.push((p.clone(), Some(sealed.blob(sha)?))) } }
                    for p in prev_files.keys() { if !files.contains_key(p) { changes.push((p.clone(), None)) } }
                    let parent = made.last().map(|(_, s): &(String, String)| s.clone()).or_else(|| copied.last().map(|(_, s)| s.clone()));
                    let id = plain.plain_copy_pending(parent.as_deref(), &c, &e.commit, &changes, &mut pending)?;
                    // The copy holds what the original does, file for file, or nothing is switched.
                    if files_of(&plain, &id)?.into_iter().map(|(p, (s, _))| (p, s)).ne(files.iter().map(|(p, (s, _))| (p.clone(), s.clone()))) {
                        return Err(Error::Other(format!("the plaintext copy of {} doesn't match it", e.commit)))
                    }
                    made.push((e.commit.clone(), id));
                    prev_files = files.clone();
                }
                plain.upload_pending(&pending)?;
                sealed.forget_blobs();
                copied.extend(made);
                keep(&copied)?;
                progress(copied.len() as u64, total);
                at = end;
            }
        }
        let by: std::collections::HashMap<&str, &str> = copied.iter().map(|(e, p)| (e.as_str(), p.as_str())).collect();
        let commits: Vec<String> = log.iter().filter_map(|e| by.get(e.commit.as_str()).map(|s| s.to_string())).collect();
        let times: Vec<u64> = log.iter().map(|e| e.time).collect();
        let body = api::DecryptLibrary { expect, commits, times, name: name.clone(), force: run.home.typed_code() };
        let mut r = api.decrypt(lib, &body);
        for wait in [2, 10, 30] {
            if !matches!(r, Err(Error::Offline(_))) { break }
            std::thread::sleep(std::time::Duration::from_secs(if cfg!(test) { 0 } else { wait }));
            r = api.decrypt(lib, &body);
        }
        match r {
            Ok(_) => {
                run.home.update(|c| c.encrypted.remove(lib))?;
                forget();
                // This device's sync state moves to the copy of where it was.
                if let Ok(mut st) = State::load(&dir) && let Some(c) = st.commit.clone() && let Some(p) = by.get(c.as_str()) { st.commit = Some(p.to_string()); st.save(&dir)?; }
                return Ok(())
            }
            Err(Error::Rejected) => continue,   // another device synced meanwhile: its commits too
            Err(Error::Offline(m)) => return Err(Error::Offline(m)),
            Err(e) => { forget(); return Err(e) }
        }
    }
    Err(Error::Rejected)
}

/// This device's reversed records whose blocks are back in the file (`conflict::settled`: the
/// device that kept its own over them picked 都保留 since) go: else the folder kept saying a
/// change of its waited to be looked at, the other way round from what happened.
fn settle_reversed(run: &Run, link: &Link, folder: &dyn Folder) {
    for (f, c) in conflict::all(&run.home.data, &link.key) {
        if c.reverse && folder.read(&c.path).is_ok_and(|b| conflict::settled(&c, &b)) { let _ = conflict::resolve(&f); }
    }
}

fn sync_inner(run: &Run, link: &Link, folder: &dyn Folder, assume: bool, paused: &dyn Fn() -> bool, progress: &dyn Fn(Phase, u64, u64, Option<(u64, u64)>)) -> Result<(Done, Outcome)> {
    let _lock = run.home.folder_lock(&link.key, true)?;
    if !link.path.fs_is_dir() { return Err(Error::Local(format!("{} is not there", link.path.display()))) }
    // A folder inside another library: what its pages take from that one's pictures goes along.
    let lent = Borrowing { inner: folder, extra: borrowed(&link.path, folder)? };
    let folder: &dyn Folder = if lent.extra.is_empty() { folder } else { &lent };
    let dir = run.home.state_dir(&link.key);
    let mut state = State::load(&dir)?;
    // A new link (or the folder linked to another library): start over.
    if state.repo != link.library { state = State::new(&link.library, "main"); state.save(&dir)? }
    let remote = run.remote(&link.library)?;
    // Synced while the library was encrypted, or before it was (cloud-e2ee-removal.md): where it was is
    // the plaintext copy of its last commit; none found (history cleared since), compared afresh. Only when
    // the commit is gone or can't be read in the clear: a request the network lost isn't that, and taking it
    // for it left a device with no base, asking the first sync's question of a folder it had synced.
    if !remote.sealed() && let Some(c) = state.commit.clone() && remote.commit_obj(&c).is_err_and(|e| matches!(e, Error::NotFound(_) | Error::Other(_) | Error::Locked(_)))
        && let Some(h) = remote.head_seq()?.commit {
        state.commit = remote.find_unsealed(&h, &c)?;
        state.save(&dir)?;
    }
    // The highest commit seen of an encrypted library outlives the sync, however it ends (§5.2).
    struct KeepFloor<'a>(&'a Home, &'a QuietCloud);
    impl Drop for KeepFloor<'_> { fn drop(&mut self) { if let Some(f) = self.1.floor() { self.0.set_floor(self.1.library(), &f) } } }
    let _floor = KeepFloor(run.home, &remote);
    let api = run.api();
    let theirs_device = std::cell::OnceCell::new();
    // Conflicts become records here, not copies in the folder. The other side is whoever made the
    // head theirs came from; when that is this device (its own push pulled back), nothing to decide.
    let record = |f: &engine::Found| {
        let (id, name): &(String, String) = theirs_device.get_or_init(|| f.commit.and_then(|c| remote.author(c).ok())
            .unwrap_or_else(|| (String::new(), api.log(&link.library, 1).ok().and_then(|l| l.commits.into_iter().next()).map(|c| c.device_name).unwrap_or_default())));
        if *id == run.device.id { return Ok(()) }
        // (`unkept`: the side that lost is nowhere else here, whichever computer it is from)
        conflict::save(&run.home.data, &link.key, &conflict::Conflict { reverse: f.reverse, theirs_device_id: id.clone(), unkept: !f.reverse, ..conflict::from_found(f.path, f.merged, f.theirs, f.places, name, now()) }).map(|_| ())
    };
    let copy = |p: &str| format!("{p}.conflict");
    let message = |paths: &[String]| engine::titles(paths).join("、");
    // A first upload, the push under way: the files and bytes before it, its bytes, all the files and bytes.
    // Each of its requests moves the progress on (files counted, the bar by bytes).
    let window = std::cell::Cell::new((0u64, 0u64, 0u64, 0u64, 0u64));
    let on_sent = |s: crate::remote::Sent| {
        let (files, bytes, these, all_files, all_bytes) = window.get();
        let part = if s.bytes.1 == 0 { these } else { (these as u128 * s.bytes.0.min(s.bytes.1) as u128 / s.bytes.1 as u128) as u64 };
        progress(Phase::FirstUpload, (files + s.files.0).min(all_files), all_files, Some(((bytes + part).min(all_bytes), all_bytes)));
    };
    // A page's text the round takes away without a conflict: a recovery copy, as the library's own reads of
    // the file keep (`Store::keep_replaced_text`). The browser has nowhere to look for one.
    #[cfg(not(target_family = "wasm"))]
    let keep = |p: &str, text: &[u8]| crate::recovery::keep_once(&crate::recovery::copies_in(&run.home.data, &link.key), p.rsplit('/').next().unwrap_or(p), text).map(|_| ()).map_err(|e| Error::Local(format!("{p}: {e}")));
    // Written by another program here in the very moment this round wrote the file: as a save's (`store::keep_late`).
    let late = |p: &str, now_there: &[u8], text: &[u8]| conflict::save(&run.home.data, &link.key, &conflict::Conflict { outside: true, ..conflict::from_found(p, now_there, text, &[], "另一个程序", now()) }).map(|_| ());
    let mut o = Options::new(&copy, &message);
    o.record_conflict = Some(&record);
    o.keep_late = Some(&late);
    #[cfg(not(target_family = "wasm"))]
    { o.keep_copy = Some(&keep); }
    // 合并 two folders: a file each had apart, differently, both kept — this device's beside the cloud's, by its name.
    let kept = |p: &str| {
        let who = if run.device.name.trim().is_empty() { "this device".to_string() } else { run.device.name.trim().replace(['/', '\\', ':'], " ") };
        match p.rsplit_once('.') { Some((s, e)) if !s.is_empty() && !s.ends_with('/') && !e.contains('/') => format!("{s} ({who}).{e}"), _ => format!("{p} ({who})") }
    };
    if link.apart { o.both_kept = Some(&kept); }
    // This device's own metadata, by the id its library files go by (FORMAT 6's).
    let own = crate::device::device().id;
    o.own = Some(&own);
    o.first = if link.merge { First::Merge } else { First::Ask };
    o.retries = 5;
    o.too_large = api::MAX_FILE_BYTES;
    o.large = api::MAX_FILE_BYTES;

    progress(Phase::Checking, 0, 0, None);
    let mut pending: Vec<Local> = folder.list()?.into_iter().filter(|f| engine::synced(&f.path) && !state.files.contains_key(&f.path)).collect();
    pending.sort_by(|a, b| a.path.cmp(&b.path));
    let bytes: u64 = pending.iter().map(|f| f.size).sum();
    let small = pending.len() <= BATCH_FILES && bytes <= BATCH_BYTES;
    let assumed = assume && small && state.commit.is_some();
    let head = if assumed { state.commit.clone() } else { remote.head_since(state.commit.as_deref())? };
    remote.prime_head(head.clone());
    // A first download (or one cut short, its files here already): how much is coming, for the progress,
    // which each file taken moves on.
    // The bar goes by bytes, the words by files.
    let first_total = match &head {
        Some(h) if state.commit.is_none() && (pending.is_empty() || link.merge) => {
            let tree: Vec<_> = remote.tree(h)?.into_iter().filter(|e| engine::synced(&e.path)).collect();
            let (total, all) = (tree.len() as u64, tree.iter().map(|e| e.size).sum::<u64>());
            progress(Phase::FirstDownload, (pending.len() as u64).min(total), total, Some((bytes.min(all), all)));
            Some((total, all))
        }
        _ => None,
    };
    let here = pending.len() as u64;
    let on_file = |n: u64, b: u64| if let Some((total, all)) = first_total { progress(Phase::FirstDownload, (here + n).min(total), total, Some(((bytes + b).min(all), all))) };
    if first_total.is_some() { o.on_file = Some(&on_file) }
    o.stop = Some(paused);
    // Batches only up to an empty or known remote: a first sync into files already there merges in one go.
    let batched = !small && (head.is_none() || state.commit.is_some());
    let mut all = Outcome::default();
    if batched {
        // The plan follows the folder: before each batch, what is still to go is read again, so a
        // file removed meanwhile drops out (and the total with it), one added or changed goes up as
        // it is now; the commit is always of the folder as it is.
        let mut given: HashSet<String> = HashSet::new();
        let (mut done, mut sent) = (0u64, 0u64);
        o.on_sent = Some(&on_sent);
        progress(Phase::FirstUpload, 0, pending.len() as u64, Some((0, bytes)));
        loop {
            let st = State::load(&dir)?;
            let mut rest: Vec<Local> = folder.list()?.into_iter().filter(|f| engine::synced(&f.path) && !st.files.contains_key(&f.path) && !given.contains(&f.path)).collect();
            rest.sort_by(|a, b| a.path.cmp(&b.path));
            let (total, all_bytes) = (done + rest.len() as u64, sent + rest.iter().map(|f| f.size).sum::<u64>());
            if paused() { return Ok((Done::Paused { done, total }, all)) }
            if rest.is_empty() { break }
            let (mut n, mut size) = (0, 0u64);
            while n < rest.len() && n < BATCH_FILES && (n == 0 || size + rest[n].size <= BATCH_BYTES) { size += rest[n].size; n += 1 }
            let gate = Gate { inner: folder, hidden: rest[n..].iter().map(|f| f.path.clone()).collect() };
            window.set((done, sent, size, total, all_bytes));
            match engine::sync(&gate, &remote, &dir, &o) {
                Ok(out) if out.needs_choice => return Ok((Done::NeedsChoice, out)),
                Ok(out) => absorb(&mut all, out),
                Err(Error::Other(m)) if m == GATED => break,
                Err(e) => return Err(e),
            }
            given.extend(rest[..n].iter().map(|f| f.path.clone()));
            (done, sent) = (done + n as u64, sent + size);
            progress(Phase::FirstUpload, done, total, Some((sent, all_bytes)));
        }
        // What changed in files already sent, or was removed, meanwhile: one more pass, as the folder is now.
        if !paused() {
            o.on_sent = None;
            let out = engine::sync(folder, &remote, &dir, &o)?;
            if out.needs_choice { return Ok((Done::NeedsChoice, out)) }
            absorb(&mut all, out);
            return Ok((Done::Synced, all))
        }
    }
    if state.commit.is_none() && first_total.is_none() && !pending.is_empty() {
        window.set((0, 0, bytes, here, bytes));
        o.on_sent = Some(&on_sent);
        progress(Phase::FirstUpload, 0, here, Some((0, bytes)));
    }
    let mut out = engine::sync(folder, &remote, &dir, &o)?;
    if out.stopped { return Ok((Done::Paused { done: here + out.downloaded.len() as u64, total: first_total.map_or(0, |t| t.0) }, out)) }
    // Nothing went up, so the assumed head was never checked: ask, and sync from it
    // (that first pass changed nothing here: with the head where it was, there is nothing to take).
    if assumed && out.commit.is_none() && !out.needs_choice {
        let h = remote.head_since(State::load(&dir)?.commit.as_deref())?;
        remote.prime_head(h);
        out = engine::sync(folder, &remote, &dir, &o)?;
    }
    if out.needs_choice { return Ok((Done::NeedsChoice, out)) }
    absorb(&mut all, out);
    Ok((Done::Synced, all))
}

/// A folder inside another library goes to the cloud whole (`Store::borrowed_assets_at`): the
/// pictures and attachments its pages take from that library's asset folder are, to sync, its own
/// `.assets/<name>`, read from where they are. Nothing is added here:
/// - one coming down as it is there (the same bytes) is taken as here, not written;
/// - with other bytes (changed elsewhere) it is written, and from then on is this folder's own;
/// - one removed elsewhere stays where it is, and goes up again while a page names it;
/// - changed or removed in the outer library, or no page naming it any more, the cloud follows
///   at the next sync (its size and time are the outer file's; gone, it is gone from the list).
///
/// A file of the folder's own by that name always wins. The outer library is never touched.
struct Borrowing<'a> { inner: &'a dyn Folder, extra: BTreeMap<String, PathBuf> }

impl Folder for Borrowing<'_> {
    fn root(&self) -> Option<&Path> { self.inner.root() }
    fn list(&self) -> Result<Vec<Local>> {
        let mut out = self.inner.list()?;
        let own: HashSet<String> = out.iter().map(|f| f.path.clone()).collect();
        for (path, from) in &self.extra {
            if own.contains(path) { continue }
            let Ok(m) = crate::vfs::metadata(from) else { continue };
            let modified = m.modified().ok().and_then(|t| t.duration_since(web_time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
            out.push(Local { path: path.clone(), size: m.len(), modified });
        }
        Ok(out)
    }
    fn read(&self, path: &str) -> Result<Vec<u8>> {
        match self.borrowed(path) {
            Some(from) => crate::vfs::read(from).map_err(|e| Error::Local(format!("{}: {e}", from.display()))),
            None => self.inner.read(path),
        }
    }
    fn read_if_there(&self, path: &str) -> Result<Option<Vec<u8>>> { if self.borrowed(path).is_some() { self.read(path).map(Some) } else { self.inner.read_if_there(path) } }
    fn write_over(&self, path: &str, bytes: &[u8], was: Option<&[u8]>, batched: bool, late: &mut engine::Late) -> Result<bool> {
        let Some(from) = self.borrowed(path) else { return self.inner.write_over(path, bytes, was, batched, late) };
        if crate::vfs::read(from).is_ok_and(|b| b == bytes) { return Ok(true) }
        self.inner.write_over(path, bytes, None, batched, late)
    }
    fn write(&self, path: &str, bytes: &[u8]) -> Result<()> {
        if let Some(from) = self.borrowed(path) && crate::vfs::read(from).is_ok_and(|b| b == bytes) { return Ok(()) }
        self.inner.write(path, bytes)
    }
    fn remove(&self, path: &str) -> Result<()> {
        if self.borrowed(path).is_some() { return Ok(()) }
        self.inner.remove(path)
    }
    fn exists(&self, path: &str) -> bool { self.borrowed(path).is_some() || self.inner.exists(path) }
    fn respell(&self, from: &str, to: &str) -> Result<()> { self.inner.respell(from, to) }
}

impl Borrowing<'_> {
    /// Where `path` is read from when it is borrowed: not the folder's own, and still there.
    fn borrowed(&self, path: &str) -> Option<&PathBuf> {
        self.extra.get(path).filter(|from| !self.inner.exists(path) && from.fs_is_file())
    }
}

/// What `root`'s pages borrow from an outer library (`Borrowing`), as `.assets/<name>`: looked up
/// again only when the folder's files or the outer asset folders have changed (names, sizes, times).
fn borrowed(root: &Path, folder: &dyn Folder) -> Result<BTreeMap<String, PathBuf>> {
    static LAST: std::sync::Mutex<Vec<(PathBuf, u64, BTreeMap<String, PathBuf>)>> = std::sync::Mutex::new(Vec::new());
    let library = |d: &Path| crate::library_paths::nested(d);
    let outer: Vec<&Path> = root.ancestors().skip(1).filter(|d| library(d)).collect();
    if outer.is_empty() { return Ok(BTreeMap::new()) }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for f in folder.list()? { std::hash::Hash::hash(&(&f.path, f.size, f.modified), &mut h) }
    for d in &outer {
        let dir = crate::library_paths::assets_in(d);
        for f in Dir(dir).list().unwrap_or_default() { std::hash::Hash::hash(&(&f.path, f.size, f.modified), &mut h) }
    }
    let print = std::hash::Hasher::finish(&h);
    if let Some((_, _, b)) = LAST.lock().unwrap().iter().find(|(p, v, _)| p == root && *v == print) { return Ok(b.clone()) }
    let assets = crate::library_paths::assets_in(root);
    let base = crate::paths::portable_in(&assets, root).unwrap_or_else(|| crate::library_paths::ASSETS.into());
    let found: BTreeMap<String, PathBuf> = crate::store::Store::borrowed_assets_at(root).map_err(|e| Error::Local(format!("{e:#}")))?
        .into_iter().map(|(n, from)| (format!("{base}/{n}"), from)).collect();
    let mut last = LAST.lock().unwrap();
    last.retain(|(p, _, _)| p != root);
    last.push((root.to_path_buf(), print, found.clone()));
    Ok(found)
}

/// What a folder shows after a sync (`prev` while it only waits to try again).
pub fn folder_state(prev: &SyncState, r: &Result<(Done, Outcome)>) -> SyncState {
    match r {
        Ok((Done::Paused { done, total }, _)) => SyncState::Paused { done: *done, total: *total },
        Ok((Done::NeedsChoice, _)) => SyncState::Attention(Reason::FirstChoice),
        Ok((Done::Synced, o)) if !o.missing.is_empty() => SyncState::Attention(Reason::Missing { files: o.missing.iter().map(|(p, w)| (p.clone(), w.clone())).collect() }),
        Ok((Done::Synced, o)) if !o.too_large.is_empty() => SyncState::Attention(Reason::TooLarge { files: o.too_large.clone() }),
        Ok((Done::Synced, o)) if !o.skipped.is_empty() => SyncState::Attention(Reason::BadNames { files: o.skipped.clone() }),
        Ok((Done::Synced, _)) => SyncState::Synced { at: now() },
        Err(e) => match e {
            Error::Offline(_) => SyncState::Offline,
            Error::RateLimited { .. } | Error::Rejected => match prev { SyncState::Syncing { .. } | SyncState::Off => SyncState::Offline, p => p.clone() },
            Error::Quota(_) => SyncState::Attention(Reason::QuotaFull),
            Error::Upgrade => SyncState::Attention(Reason::Upgrade),
            Error::Auth(_) => SyncState::Attention(Reason::SignIn),
            Error::Locked(_) => SyncState::Attention(Reason::Locked),
            Error::NotFound(_) => SyncState::Attention(Reason::LibraryGone),
            Error::Local(m) => SyncState::Attention(Reason::Local { message: m.clone() }),
            Error::Other(m) => SyncState::Attention(Reason::Other { message: m.clone() }),
        },
    }
}

/// When to try again after `e` (milliseconds since 1970); None: not until something changes (the person acts, a sign-in).
pub fn retry_at(e: &Error, failures: u32) -> Option<u64> {
    let backoff = |base: u64| now() + (base << failures.min(6)).min(300_000);
    match e {
        Error::RateLimited { reset: Some(t) } => Some((t * 1000).max(now() + 1000)),
        Error::RateLimited { reset: None } | Error::Rejected => Some(backoff(5_000)),
        Error::Offline(_) => Some(backoff(5_000)),
        // The service's own trouble passes; a few tries before bothering the person.
        Error::Other(_) => Some(backoff(10_000)),
        Error::Quota(_) => Some(now() + 600_000),
        Error::Auth(_) | Error::Locked(_) | Error::Upgrade | Error::NotFound(_) | Error::Local(_) => None,
    }
}

// ------------------------------------------------------------ turning sync on and off

/// Links folder `key` at `path` with `join` (an existing library, chosen by
/// the person; prefixed `+`, what both have put together at once, not asked again; `Some("")`, a new library,
/// chosen too: 和云端那个分开), else the library it synced with before sync was turned off
/// for it (if that is still in the cloud: put together with what the folder
/// has now), else one the folder is recognized as ([`recognize`]: put together), else a new library named
/// `name` (`name (2)` when the cloud has one of that name). Nobody is asked (docs/design/cloud-sync.md).
pub fn turn_on(home: &Home, api: &Api, key: &str, path: &Path, name: &str, join: Option<&str>) -> Result<Link> {
    if home.other_sync(key) { return Err(Error::Local("this folder already syncs with GitHub".into())) }
    let c = home.load();
    if let Some(l) = c.link(key) { return Ok(l.clone()) }
    let mut libraries = api.libraries()?;
    // An encrypted folder's name is sealed: opened (keys at hand), so it is known by name here as it is in the app.
    home.open_names(api, &mut libraries, &mut Default::default());
    let free = |l: &&Library| !c.folders.iter().any(|x| x.library == l.id);
    // The library this folder last synced with here: its sync state outlives signing out (and the
    // account must still have it, a folder of nobody else's here).
    let last = State::load(&home.state_dir(key)).ok().map(|s| s.repo).filter(|r| !r.is_empty());
    let last = last.and_then(|r| libraries.iter().find(|l| l.id == r)).filter(free);
    let (library, merge) = match (join, c.former.get(key)) {
        (Some(""), _) => (create_library(api, &fresh_name(name, &libraries))?.id, false),
        (Some(id), _) => {
            let (id, merge) = id.strip_prefix('+').map_or((id, false), |i| (i, true));
            (libraries.iter().find(|l| l.id == id || l.name == id).ok_or_else(|| Error::NotFound(format!("no library {id}")))?.id.clone(), merge)
        }
        (None, Some(id)) if libraries.iter().any(|l| &l.id == id) => (id.clone(), true),
        (None, _) if let Some(l) = last => (l.id.clone(), true),
        (None, _) => match recognize(api, path, name, &libraries.iter().filter(free).collect::<Vec<_>>()) {
            Some(id) => (id, true),
            None => (create_library(api, &fresh_name(name, &libraries))?.id, false),
        },
    };
    if libraries.iter().any(|l| l.id == library && l.encrypted()) { home.update(|c| c.encrypted.insert(library.clone()))?; }
    let link = Link { key: key.into(), path: path.into(), library, merge, paused: false, apart: false };
    let l = link.clone();
    home.update(|c| { c.folders.retain(|x| x.key != key); c.former.remove(key); c.folders.push(l) })?;
    Ok(link)
}

/// The cloud folder (of `free`, none synced with here) that the folder at `path` is, if any — joined then,
/// not uploaded as a second ([`pair`] for one folder).
pub fn recognize(api: &Api, path: &Path, name: &str, free: &[&Library]) -> Option<String> {
    pair(api, &[(String::new(), path.to_path_buf(), name.to_string())], free).remove("")
}

/// Which of `free` (cloud folders none synced with here) each of `folders` (key, where, name; folders here
/// not syncing) is, each cloud folder to one folder at most — the same folder whether or not it syncs yet, so
/// 设置 › 同步 shows it once, and 同步 joins it:
/// - one of the same name, the folder having nothing of its own yet (Quiet's `.quiet/` aside);
/// - one whose marker (`.quiet/format.json`) has the folder's id: synced with it before, on this computer or
///   another, whatever either is called now (each cloud folder's tree read once, [`LOOK_AT`] at most, the
///   folders' names first);
/// - one of the same name that holds mostly the same files ([`alike`]): a copy, or the folder made again.
pub fn pair(api: &Api, folders: &[(String, std::path::PathBuf, String)], free: &[&Library]) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    let mut taken: std::collections::HashSet<String> = Default::default();
    let id = |b: &[u8]| serde_json::from_slice::<serde_json::Value>(b).ok().and_then(|v| v.get("id")?.as_str().map(str::to_string)).filter(|s| !s.is_empty());
    struct Here { key: String, path: std::path::PathBuf, name: String, files: Vec<engine::Local>, marker: Option<String> }
    let mut here: Vec<Here> = folders.iter().filter_map(|(key, path, name)| {
        let files: Vec<engine::Local> = crate::remote::engine::Dir(path.clone()).list().ok()?.into_iter().filter(|f| !f.path.starts_with(".quiet/")).collect();
        Some(Here { key: key.clone(), path: path.clone(), name: name.clone(), files, marker: crate::vfs::read(path.join(engine::FORMAT_FILE)).ok().and_then(|b| id(&b)) })
    }).collect();
    // empty folders: the cloud's of their name
    here.retain(|h| {
        if !h.files.is_empty() { return true }
        match free.iter().find(|l| l.name == h.name && !taken.contains(&l.id)) { Some(l) => { taken.insert(l.id.clone()); out.insert(h.key.clone(), l.id.clone()); false } None => true }
    });
    if here.is_empty() { return out }
    let mut order: Vec<&Library> = free.iter().copied().filter(|l| !taken.contains(&l.id) && here.iter().any(|h| h.name == l.name)).collect();
    order.extend(free.iter().copied().filter(|l| !taken.contains(&l.id) && !here.iter().any(|h| h.name == l.name)));
    let s = Session { base: api.base.clone(), token: api.token.clone().unwrap_or_default(), device_id: String::new(), device_name: String::new(), app: api.app.clone() };
    for l in order.into_iter().take(LOOK_AT) {
        if here.is_empty() { break }
        let Some(head) = &l.head else { continue };
        let remote = QuietCloud::new(api.http.clone(), s.clone(), &l.id);
        let Ok(tree) = remote.tree(head) else { continue };
        let marker = tree.iter().find(|e| e.path == engine::FORMAT_FILE).and_then(|e| remote.blob(&e.sha).ok()).and_then(|b| id(&b));
        let hit = here.iter().position(|h| h.marker.is_some() && h.marker == marker)
            .or_else(|| here.iter().position(|h| h.name == l.name && alike(&h.path, &h.files.iter().collect::<Vec<_>>(), &tree)));
        if let Some(i) = hit { let h = here.remove(i); out.insert(h.key, l.id.clone()); }
    }
    out
}

/// How many cloud folders [`pair`] looks into (a tree each).
const LOOK_AT: usize = 12;

/// Whether a folder and a cloud folder hold mostly the same files: the same path with the same contents for at
/// least 60% of the larger side's files (`.quiet/` aside), and at least 3 of them (or all, when there are fewer).
/// A copy or a folder made again from one passes; two folders that share only a few files (the guides a new
/// folder starts with, a subset) don't. Contents are compared by hash where the sizes agree; a file over
/// 32 MB by its size.
pub fn alike(path: &Path, own: &[&engine::Local], tree: &[Entry]) -> bool {
    let theirs: std::collections::HashMap<&str, &Entry> = tree.iter().filter(|e| !e.path.starts_with(".quiet/")).map(|e| (e.path.as_str(), e)).collect();
    let larger = own.len().max(theirs.len());
    if larger == 0 { return false }
    let same = own.iter().filter(|f| theirs.get(f.path.as_str()).is_some_and(|e| e.size == f.size
        && (f.size > 32 << 20 || crate::vfs::read(path.join(&f.path)).is_ok_and(|b| crate::hash::blob_sha(&b) == e.sha)))).count();
    same * 5 >= larger * 3 && same >= larger.min(3)
}

/// A new cloud folder's name: `name`, or `name (2)`, `name (3)`… when the cloud has one so called.
pub fn fresh_name(name: &str, libraries: &[Library]) -> String {
    if !libraries.iter().any(|l| l.name == name) { return name.into() }
    (2..).map(|n| format!("{name} ({n})")).find(|c| !libraries.iter().any(|l| &l.name == c)).unwrap_or_else(|| name.into())
}

/// 合并: folder `key` at `path` syncs with `library` from now on, what both hold put together (a file both have,
/// differently, keeps this one's and gets the cloud's as a conflict copy); syncing with another library before,
/// it lets go of that one (left in the cloud as it is). A snapshot of the folder is taken first ([`snapshot`]):
/// where it went, for 撤销.
pub fn merge_into(home: &Home, api: &Api, key: &str, path: &Path, name: &str, library: &str) -> Result<(Link, PathBuf)> {
    let shot = snapshot(home, path).map_err(|e| Error::Local(format!("couldn't keep a copy of {} first: {e}", path.display())))?;
    if home.load().link(key).is_some_and(|l| l.library != library) { turn_off(home, key)?; }
    let mut link = turn_on(home, api, key, path, name, Some(&format!("+{library}")))?;
    home.update(|c| if let Some(l) = c.link_mut(key) { l.apart = true })?;
    link.apart = true;
    Ok((link, shot))
}

/// A copy of the folder at `path` as it is now, for a merge to be undone ([`undo_merge`]): under the app data's
/// `before-merge/<time> <name>` (a clone where the disk can, so no second copy of the bytes on a Mac). Its
/// thumbnails and sync records are left out.
pub fn snapshot(home: &Home, path: &Path) -> std::io::Result<PathBuf> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "folder".into());
    let dir = home.data.join("before-merge");
    let stamp = now();
    let to = (0..).map(|i| dir.join(if i == 0 { format!("{stamp} {name}") } else { format!("{stamp}-{i} {name}") })).find(|p| !p.fs_exists()).expect("a free name");
    fn copy(from: &Path, to: &Path, rel: &str) -> std::io::Result<()> {
        crate::vfs::create_dir_all(to)?;
        for e in crate::vfs::read_dir(from)? {
            let e = e?;
            let n = e.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() { n.clone() } else { format!("{rel}/{n}") };
            if r == ".assets/thumbs" || n == ".DS_Store" { continue }
            let p = e.path();
            if e.file_type()?.is_symlink() { continue }
            if p.fs_is_dir() { copy(&p, &to.join(&n), &r)? } else { crate::vfs::copy(&p, to.join(&n))?; }
        }
        Ok(())
    }
    copy(path, &to, "").inspect_err(|_| { let _ = crate::vfs::remove_dir_all(&to); })?;
    Ok(to)
}

/// 撤销合并: folder `key` stops syncing and is put back as the snapshot has it (`shot`, from [`merge_into`]); what it
/// is now goes to `aside` first (the Trash, the app's `removed/`: the caller's), so nothing is lost either way. The
/// cloud folder keeps what the merge put in it (its history has it as it was before).
pub fn undo_merge(home: &Home, key: &str, path: &Path, shot: &Path, aside: impl FnOnce(&Path) -> std::io::Result<()>) -> Result<()> {
    if !shot.fs_is_dir() { return Err(Error::Local(format!("the copy taken before the merge is gone ({})", shot.display()))) }
    turn_off(home, key)?;
    let _ = home.update(|c| { c.former.remove(key); });
    aside(path).map_err(|e| Error::Local(format!("couldn't move {} aside: {e}", path.display())))?;
    if crate::vfs::rename(shot, path).is_err() {
        fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
            crate::vfs::create_dir_all(to)?;
            for e in crate::vfs::read_dir(from)? { let e = e?; let p = e.path(); if p.fs_is_dir() { copy(&p, &to.join(e.file_name()))? } else { crate::vfs::copy(&p, to.join(e.file_name()))?; } }
            Ok(())
        }
        copy(shot, path).map_err(|e| Error::Local(format!("couldn't put {} back: {e}", path.display())))?;
        let _ = crate::vfs::remove_dir_all(shot);
    }
    Ok(())
}

/// Stops syncing folder `key`: its files stay, what this device knew of the library goes.
pub fn turn_off(home: &Home, key: &str) -> Result<Option<Link>> {
    let _lock = home.folder_lock(key, true)?;
    let link = home.update(|c| c.unlink(key))?;
    let _ = crate::vfs::remove_dir_all(home.state_dir(key));
    Ok(link)
}

/// A library's contents at `commit` (its head when None) into `dest`, which
/// must be new or empty: a download that keeps no link (export).
pub fn download_to(run: &Run, library: &str, commit: Option<&str>, dest: &Path) -> Result<usize> {
    let remote = run.remote(library)?;
    let head = match commit { Some(c) => Some(c.to_string()), None => remote.head("main")? };
    let Some(head) = head else { return Ok(0) };
    let folder = Dir(dest.to_path_buf());
    let files: Vec<Entry> = remote.tree(&head)?.into_iter().filter(|e| safe_path(&e.path)).collect();
    // Small files a batch at a time, large ones in pieces: never the whole library in memory.
    let mut i = 0;
    while i < files.len() {
        let (mut j, mut size) = (i, 0u64);
        while j < files.len() && files[j].size <= 4 << 20 && j - i < 200 && (j == i || size + files[j].size <= 16 << 20) { size += files[j].size; j += 1 }
        if j == i {
            if !folder.write_parts(&files[i].path, &mut |put| remote.blob_parts(&files[i].sha, put), None, &mut |_| Ok(()))? { return Err(Error::Local(format!("{} is already there", files[i].path))) }
            i += 1;
            continue;
        }
        let shas: Vec<String> = files[i..j].iter().map(|e| e.sha.clone()).collect();
        let got = remote.blobs(&shas)?;
        for e in &files[i..j] {
            match got.get(&e.sha) { Some(b) => folder.write(&e.path, b)?, None => folder.write(&e.path, &remote.blob(&e.sha)?)? }
        }
        i = j;
    }
    Ok(files.len())
}

/// `dest` is new or an empty folder.
pub fn empty_dest(dest: &Path) -> Result<()> {
    match crate::vfs::read_dir(dest) {
        Ok(mut rd) => if rd.next().is_some() { return Err(Error::Local(format!("{} is not empty", dest.display()))) },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => crate::vfs::create_dir_all(dest).map_err(|e| local(dest, e))?,
        Err(e) => return Err(local(dest, e)),
    }
    Ok(())
}

#[cfg(test)]
#[path = "local_tests.rs"]
mod tests;
