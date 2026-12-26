//! This computer as a device: its id, made once and kept with its other local data (the same for
//! every top-level folder, sync.md 3.6), its name and its system.

use crate::disk::{reread, write_atomic};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub platform: String,
}

impl Device {
    /// What to show for this device: its name, else its platform and the
    /// start of its id ("macOS 9b2f"), so two unnamed ones stay apart.
    pub fn label(&self) -> String {
        if !self.name.trim().is_empty() { return self.name.trim().to_string() }
        let platform = match self.platform.as_str() {
            "macos" => "macOS", "ios" => "iOS", "web" => "Web", "windows" => "Windows", "linux" => "Linux", "android" => "Android",
            "" => "?", p => p,
        };
        format!("{platform} {}", self.id.chars().take(4).collect::<String>())
    }
}

impl crate::provenance::Actor {
    /// The app on this device, named after it.
    pub fn app() -> crate::provenance::Actor { crate::provenance::Actor::new(crate::provenance::ActorKind::App, device().name) }
}

/// This computer's id, made once and kept with its other local data; the
/// same for every top-level folder (sync.md 3.6).
pub fn device() -> Device {
    static DEVICE: std::sync::OnceLock<Device> = std::sync::OnceLock::new();
    let mut d = DEVICE.get_or_init(|| {
        let path = crate::app_dirs::local_data_dir().join("device.json");
        let mut d: Device = reread(&path).unwrap_or_default();
        if d.id.is_empty() {
            d.id = uuid::Uuid::new_v4().to_string();
            if let Some(p) = path.parent() { let _ = crate::vfs::create_dir_all(p); }
            let _ = write_atomic(&path, &serde_json::to_vec_pretty(&d).unwrap_or_default());
        }
        // In a browser (the web client, which writes this file for itself): `web`.
        d.platform = if cfg!(target_family = "wasm") { "web".into() } else { std::env::consts::OS.to_string() };
        if d.name.is_empty() { d.name = whoami_host(); }
        d
    }).clone();
    let named = NAME.read().unwrap_or_else(|e| e.into_inner());
    if !named.is_empty() { d.name = named.clone(); }
    let on = PLATFORM.read().unwrap_or_else(|e| e.into_inner());
    if !on.is_empty() { d.platform = on.clone(); }
    d
}

/// This computer's name alone, for what must write nothing: `device` makes the id the first time.
pub fn device_name() -> String {
    let named = NAME.read().unwrap_or_else(|e| e.into_inner()).clone();
    if !named.is_empty() { return named }
    reread::<Device>(&crate::app_dirs::local_data_dir().join("device.json")).map(|d| d.name).filter(|n| !n.is_empty()).unwrap_or_else(whoami_host)
}

/// The system this device is, for a build that runs elsewhere than it (the web build in an agent's
/// panel: the computer whose files it writes, as its server says).
pub fn set_device_platform(os: &str) { *PLATFORM.write().unwrap_or_else(|e| e.into_inner()) = os.trim().to_string(); }
static PLATFORM: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());
/// A name handed in by the app at launch (an iPhone's model, the browser's
/// "Chrome on macOS"), over the system's (`whoami_host`). Set it before the
/// first top-level folder opens; an empty name keeps the system's.
pub fn set_device_name(name: &str) { *NAME.write().unwrap_or_else(|e| e.into_inner()) = name.trim().to_string(); }
static NAME: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

/// A name for this computer, for 移除已停用的设备 later and the cloud's list of
/// devices: the same for the app and `quiet` (one device). macOS's 电脑名称
/// ("Sida's MacBook Pro"), Windows' computer name, else the host name.
fn whoami_host() -> String {
    let env = std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_default();
    if !env.trim().is_empty() || cfg!(any(target_family = "wasm", mobile)) { return env.trim().to_string() }
    #[cfg(target_os = "macos")]
    for args in [["--get", "ComputerName"], ["--get", "LocalHostName"]] {
        let out = std::process::Command::new("/usr/sbin/scutil").args(args).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output();
        if let Ok(o) = out && o.status.success() && let Ok(s) = String::from_utf8(o.stdout) && !s.trim().is_empty() { return s.trim().to_string() }
    }
    ["/proc/sys/kernel/hostname", "/etc/hostname"].iter().find_map(|f| std::fs::read_to_string(f).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())).unwrap_or_default()
}
