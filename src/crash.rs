//! 崩溃报告: when Quiet crashes, a small record of where (docs/design/TELEMETRY.md, 第 10 节).
//! Written always, into `<log dir>/crashes/` (logging::dir), so a user can attach it to an issue;
//! sent on the next launch, in the background, to telemetry.quiet.md/v1/crash unless
//! 设置 › 网络与隐私 › 发送崩溃报告 is off (or `DO_NOT_TRACK`, `QUIET_NO_TELEMETRY`,
//! `QUIET_NO_CRASH_REPORTS`). A record holds the version, the system and architecture, the thread,
//! the panic's message with anything that could be the user's taken out, the stack as
//! "module + offset" (the shipped build has no symbols: services/stats/symbolicate.mjs resolves
//! them with the release's debug files), and the last few things done (`crumb`: fixed names such
//! as `open.board`, never a document, title or file name). No path, no account, no content.
//!
//! Where a crash comes from: a Rust panic (the hook `install` adds); on macOS anything else
//! (an abort in an AppKit callback, a bad access) through the system's own report in
//! ~/Library/Logs/DiagnosticReports, read on the next launch; on Linux and Android a signal
//! handler; on Windows an unhandled exception filter. Those two write with no allocation they can
//! avoid and then let the crash go on as it would have.

#![cfg_attr(any(target_family = "wasm", target_os = "ios"), allow(dead_code))]

use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

const URL: &str = "https://telemetry.quiet.md/v1/crash";
/// Records kept on disk, sent or not; the oldest go.
const KEEP: usize = 30;

pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("QUIET_CRASH_DIR") { return PathBuf::from(d) }
    crate::logging::dir().join("crashes")
}

/// A run sending to a test server (`QUIET_CRASH_URL`) counts even when scripted or a dev build.
fn testing() -> bool { std::env::var_os("QUIET_CRASH_URL").is_some() }

fn url() -> String { std::env::var("QUIET_CRASH_URL").unwrap_or_else(|_| URL.to_string()) }

fn version() -> String {
    if testing() && let Ok(v) = std::env::var("QUIET_CRASH_VERSION") { return v }
    env!("CARGO_PKG_VERSION").to_string()
}

/// A build made to send nothing to Quiet's own servers (crash reports, usage, the daily ping): a fork's packages
/// (.github/workflows/windows.yml), whose crashes would be read against another build's symbols of the same version.
pub(crate) fn build_is_silent() -> bool { option_env!("QUIET_BUILD_NO_TELEMETRY").is_some_and(|v| !v.is_empty()) }

/// Whether records may be sent: the switch on, and a real copy in real use.
pub(crate) fn on() -> bool {
    if cfg!(any(target_family = "wasm", target_os = "ios")) || build_is_silent() { return false }
    let set = |k: &str| std::env::var(k).is_ok_and(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"));
    if set("DO_NOT_TRACK") || set("QUIET_NO_TELEMETRY") || set("QUIET_NO_CRASH_REPORTS") || set("CI") { return false }
    if !testing() {
        if std::env::var_os("FDL_SCRIPT").is_some() || std::env::var_os("QUIET_MD_HOME").is_some() || cfg!(debug_assertions) || cfg!(feature = "devtools") { return false }
        if std::env::current_exe().is_ok_and(|e| e.to_string_lossy().contains("dist-preview")) { return false }
    }
    crate::prefs::prefs().crash_reports
}

// ---- 面包屑 ----

/// The last things done, newest last: interned (`what`, `which`) pairs of fixed names, read by
/// the crash handlers without a lock (one pointer per slot, so no torn reads).
const CRUMBS: usize = 40;
static RING: [AtomicPtr<(&'static str, &'static str)>; CRUMBS] = [const { AtomicPtr::new(std::ptr::null_mut()) }; CRUMBS];
static NEXT: AtomicUsize = AtomicUsize::new(0);
static INTERNED: std::sync::Mutex<Vec<&'static (&'static str, &'static str)>> = std::sync::Mutex::new(Vec::new());

/// Something done, by fixed names only (`crumb("open", "board")`): never a title, a path or text.
pub fn crumb(what: &'static str, which: &'static str) {
    let Ok(mut known) = INTERNED.lock() else { return };
    let p = match known.iter().find(|c| c.0 == what && c.1 == which) {
        Some(c) => *c,
        None => { let c: &'static (&'static str, &'static str) = Box::leak(Box::new((what, which))); known.push(c); c }
    };
    drop(known);
    let i = NEXT.fetch_add(1, Ordering::Relaxed) % CRUMBS;
    RING[i].store(p as *const _ as *mut _, Ordering::Release);
}

/// The crumbs, oldest first.
fn crumbs() -> Vec<String> {
    let n = NEXT.load(Ordering::Acquire);
    (n.saturating_sub(CRUMBS)..n).filter_map(|i| {
        let p = RING[i % CRUMBS].load(Ordering::Acquire);
        (!p.is_null()).then(|| { let (a, b) = unsafe { *p }; if b.is_empty() { a.to_string() } else { format!("{a}.{b}") } })
    }).collect()
}

// ---- 记录 ----

/// `YYYY-MM-DD` (UTC) of `secs`.
fn day(secs: u64) -> String {
    let z = (secs / 86400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}

/// The system's major version: macOS `26`, Windows `10` / `11`; empty elsewhere.
fn os_major() -> String {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" { fn sysctlbyname(name: *const std::ffi::c_char, old: *mut std::ffi::c_void, len: *mut usize, new: *const std::ffi::c_void, newlen: usize) -> i32; }
        let mut buf = [0u8; 32];
        let mut len = buf.len();
        if unsafe { sysctlbyname(c"kern.osproductversion".as_ptr(), buf.as_mut_ptr().cast(), &mut len, std::ptr::null(), 0) } == 0 {
            return String::from_utf8_lossy(&buf[..len]).split(['.', '\0']).next().unwrap_or("").to_string();
        }
    }
    #[cfg(windows)]
    {
        #[repr(C)] struct Info { size: u32, major: u32, minor: u32, build: u32, platform: u32, csd: [u16; 128] }
        #[link(name = "ntdll")]
        unsafe extern "system" { fn RtlGetVersion(info: *mut Info) -> i32; }
        let mut i = Info { size: std::mem::size_of::<Info>() as u32, major: 0, minor: 0, build: 0, platform: 0, csd: [0; 128] };
        if unsafe { RtlGetVersion(&mut i) } == 0 { return if i.major == 10 && i.build >= 22000 { "11".into() } else { i.major.to_string() } }
    }
    String::new()
}

/// A panic's message with what could be the user's taken out: anything quoted, numbers longer than
/// a few digits and every run of non-ASCII text (a title, a word typed) become `…`; so does all of it from
/// the first path on, as nothing tells where one with spaces in it ends.
pub(crate) fn scrub(msg: &str) -> String {
    let path = msg.split_whitespace().find(|w| w.contains(['/', '\\'])).map(|w| w.as_ptr() as usize - msg.as_ptr() as usize);
    let msg = path.map_or(msg.to_string(), |i| format!("{}…", &msg[..i]));
    let mut out = String::new();
    let mut quote: Option<char> = None;
    for c in msg.chars() {
        match quote {
            Some(q) => { if c == q { quote = None } continue }
            None if matches!(c, '"' | '`') || (c == '\'' && !out.ends_with(|p: char| p.is_ascii_alphanumeric())) => { quote = Some(c); out.push('…'); continue }
            None => {}
        }
        if !c.is_ascii() || c.is_ascii_control() { if !out.ends_with('…') { out.push('…') } continue }
        out.push(c);
    }
    let words: Vec<String> = out.split(' ').map(|w| {
        let digits = w.chars().filter(char::is_ascii_digit).count();
        if w.contains('@') || digits > 4 { "…".to_string() } else { w.to_string() }
    }).collect();
    let s = words.join(" ");
    s.chars().take(300).collect()
}

/// `src/board/mod.rs:12:5` as the panic gives it; only paths inside this repository's sources
/// (or a dependency's, by its crate directory), never one from the user's machine.
fn location(file: &str, line: u32, col: u32) -> String {
    let f = file.replace('\\', "/");
    let f = match f.find("/src/").or_else(|| f.find("/vendor/")) { Some(i) if f.starts_with('/') || f.contains(":/") => f[i + 1..].to_string(), _ => f };
    let keep = f.split('/').rev().take(4).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("/");
    format!("{keep}:{line}:{col}")
}

/// The module and offset of each return address (dladdr / GetModuleHandleEx): the base name of
/// the library, never its folder.
#[cfg(not(target_family = "wasm"))]
fn frames() -> Vec<(String, u64)> {
    #[cfg(unix)]
    {
        use std::ffi::c_void;
        let mut ips = [std::ptr::null_mut::<c_void>(); 64];
        let n = crate::logging::stack(&mut ips);
        ips[..n].iter().map(|&ip| match unsafe { module_of(ip) } { Some((name, base)) => (name, (ip as u64).wrapping_sub(base as u64)), None => ("?".into(), ip as u64) }).collect()
    }
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        let mut ips = [std::ptr::null_mut::<c_void>(); 64];
        #[link(name = "kernel32")]
        unsafe extern "system" { fn RtlCaptureStackBackTrace(skip: u32, n: u32, buf: *mut *mut c_void, hash: *mut u32) -> u16; }
        let n = unsafe { RtlCaptureStackBackTrace(0, 64, ips.as_mut_ptr(), std::ptr::null_mut()) } as usize;
        ips[..n].iter().map(|&ip| { let mut name = [0u8; 64]; let (len, base) = unsafe { win::module_of(ip, &mut name) }; (clean_module(&String::from_utf8_lossy(&name[..len])), (ip as u64).wrapping_sub(base as u64)) }).collect()
    }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
#[repr(C)]
struct DlInfo { dli_fname: *const std::ffi::c_char, dli_fbase: *mut std::ffi::c_void, dli_sname: *const std::ffi::c_char, dli_saddr: *mut std::ffi::c_void }
#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
unsafe extern "C" { fn dladdr(addr: *const std::ffi::c_void, info: *mut DlInfo) -> i32; }
// libc's there, as logging.rs declares its own and the two must agree.
#[cfg(any(target_os = "linux", target_os = "android"))]
use libc::{Dl_info as DlInfo, dladdr};

/// The base name and load address of the image holding `ip`.
#[cfg(unix)]
unsafe fn module_of(ip: *mut std::ffi::c_void) -> Option<(String, usize)> {
    let mut info: DlInfo = unsafe { std::mem::zeroed() };
    if unsafe { dladdr(ip as *const _, &mut info) } == 0 || info.dli_fname.is_null() { return None }
    let path = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) }.to_string_lossy();
    Some((clean_module(path.rsplit(['/', '\\']).next().unwrap_or("?")), info.dli_fbase as usize))
}

/// A module's name as sent: letters, digits and `._+-` only.
fn clean_module(name: &str) -> String { name.chars().filter(|c| c.is_ascii_alphanumeric() || "._+-".contains(*c)).take(64).collect() }

/// The thread's name when it is one of ours or GPUI's (`main`, `quiet-…`), else `other`.
fn thread_name() -> String {
    let t = std::thread::current();
    match t.name() { Some(n) if n.len() <= 40 && n.chars().all(|c| c.is_ascii_alphanumeric() || " _.:-".contains(c)) => n.to_string(), _ => "other".into() }
}

/// This process's id (none on the web, where nothing here runs).
fn pid() -> u32 {
    #[cfg(target_family = "wasm")] { 0 }
    #[cfg(not(target_family = "wasm"))] { std::process::id() }
}

/// A new record's file name: when, this process and what.
fn new_path(kind: &str) -> PathBuf {
    dir().join(format!("{}-{}-{kind}.json", fdl_core::time::now(), pid()))
}

fn base(kind: &str) -> serde_json::Map<String, Value> {
    let v = json!({
        "v": 1, "rid": uuid::Uuid::new_v4().to_string(), "kind": kind, "version": version(), "commit": option_env!("QUIET_COMMIT").unwrap_or(""),
        "os": std::env::consts::OS, "os_major": os_major(), "arch": std::env::consts::ARCH, "day": day(fdl_core::time::now()), "pid": pid(),
    });
    v.as_object().cloned().unwrap_or_default()
}

fn save(path: &std::path::Path, v: &Value) {
    if let Some(d) = path.parent() { let _ = std::fs::create_dir_all(d); }
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, serde_json::to_vec_pretty(v).unwrap_or_default()).is_ok() { let _ = std::fs::rename(&tmp, path); }
}

/// The panic hook's part: a record beside the log's lines.
#[cfg(not(target_family = "wasm"))]
fn panicked(info: &std::panic::PanicHookInfo) {
    let msg = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
    let mut r = base("panic");
    r.insert("code".into(), json!("panic"));
    r.insert("thread".into(), json!(thread_name()));
    r.insert("message".into(), json!(scrub(&msg)));
    r.insert("location".into(), json!(info.location().map(|l| location(l.file(), l.line(), l.column())).unwrap_or_default()));
    r.insert("frames".into(), json!(frames().into_iter().map(|(m, o)| json!([m, o])).collect::<Vec<_>>()));
    r.insert("crumbs".into(), json!(crumbs()));
    save(&new_path("panic"), &Value::Object(r));
}

/// Before anything else runs (logging::init): the panic hook's record, and the handlers for the
/// crashes that are not panics.
pub fn install() {
    #[cfg(not(target_family = "wasm"))]
    {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| { panicked(info); before(info) }));
        crumb("launch", "");
        #[cfg(any(target_os = "linux", target_os = "android"))]
        signals::install(&base("signal"), &new_path("signal"));
        #[cfg(windows)]
        win::install(&base("exception"), &new_path("exception"));
    }
}

/// The header a native handler writes first, as JSON object members ending in a comma.
#[cfg(any(target_os = "linux", target_os = "android", windows))]
fn head(base: &serde_json::Map<String, Value>) -> Vec<u8> {
    let s = Value::Object(base.clone()).to_string();
    let mut b = s.as_bytes()[..s.len() - 1].to_vec();
    b.push(b',');
    b
}

/// A buffer the handlers fill without allocating.
#[cfg(any(target_os = "linux", target_os = "android", windows))]
struct Out { buf: [u8; 8192], n: usize }
#[cfg(any(target_os = "linux", target_os = "android", windows))]
impl Out {
    fn put(&mut self, b: &[u8]) { let k = b.len().min(self.buf.len() - self.n); self.buf[self.n..self.n + k].copy_from_slice(&b[..k]); self.n += k; }
    fn num(&mut self, mut v: u64) { let mut d = [0u8; 20]; let mut i = d.len(); loop { i -= 1; d[i] = b'0' + (v % 10) as u8; v /= 10; if v == 0 { break } } self.put(&d[i..]); }
    fn name(&mut self, s: &[u8]) { self.put(b"\""); for &c in s.iter().take(64) { if c.is_ascii_alphanumeric() || b"._+-".contains(&c) { self.put(&[c]) } } self.put(b"\""); }
    /// `"crumbs":[…]}` and the end.
    fn crumbs_end(&mut self) {
        self.put(b"\"crumbs\":[");
        let n = NEXT.load(Ordering::Acquire);
        let mut first = true;
        for i in n.saturating_sub(CRUMBS)..n {
            let p = RING[i % CRUMBS].load(Ordering::Acquire);
            if p.is_null() { continue }
            let (a, b) = unsafe { *p };
            if !first { self.put(b",") }
            first = false;
            self.put(b"\""); self.put(a.as_bytes()); if !b.is_empty() { self.put(b"."); self.put(b.as_bytes()); } self.put(b"\"");
        }
        self.put(b"]}\n");
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
mod signals {
    use super::*;
    use std::ffi::c_void;
    use std::sync::OnceLock;

    struct Ready { path: std::ffi::CString, head: Vec<u8> }
    static READY: OnceLock<Ready> = OnceLock::new();
    const SIGNALS: [(i32, &str); 5] = [(libc::SIGSEGV, "SIGSEGV"), (libc::SIGBUS, "SIGBUS"), (libc::SIGILL, "SIGILL"), (libc::SIGFPE, "SIGFPE"), (libc::SIGABRT, "SIGABRT")];
    static mut BEFORE: [std::mem::MaybeUninit<libc::sigaction>; 5] = [const { std::mem::MaybeUninit::uninit() }; 5];

    pub(super) fn install(base: &serde_json::Map<String, Value>, path: &std::path::Path) {
        let Ok(p) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else { return };
        let _ = std::fs::create_dir_all(dir());
        if READY.set(Ready { path: p, head: head(base) }).is_err() { return }
        for (i, (sig, _)) in SIGNALS.iter().enumerate() {
            unsafe {
                let mut sa: libc::sigaction = std::mem::zeroed();
                sa.sa_sigaction = handler as *const () as usize;
                sa.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
                libc::sigemptyset(&mut sa.sa_mask);
                let before = &raw mut BEFORE;
                libc::sigaction(*sig, &sa, (*before)[i].as_mut_ptr());
            }
        }
    }

    /// Writes the record, puts back what was there before (Rust's stack overflow report, the
    /// default) and lets the signal happen again: the faulting instruction runs again on return.
    extern "C" fn handler(sig: i32, _info: *mut libc::siginfo_t, _ctx: *mut c_void) {
        let Some(r) = READY.get() else { return };
        let mut o = Out { buf: [0; 8192], n: 0 };
        o.put(&r.head);
        let name = SIGNALS.iter().find(|s| s.0 == sig).map_or("SIGNAL", |s| s.1);
        o.put(b"\"code\":\""); o.put(name.as_bytes()); o.put(b"\",\"frames\":[");
        let mut ips = [std::ptr::null_mut::<c_void>(); 64];
        let n = crate::logging::stack(&mut ips);
        for (k, &ip) in ips[..n].iter().enumerate() {
            if k > 0 { o.put(b",") }
            let mut info: DlInfo = unsafe { std::mem::zeroed() };
            o.put(b"[");
            if unsafe { dladdr(ip as *const _, &mut info) } != 0 && !info.dli_fname.is_null() {
                let full = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) }.to_bytes();
                o.name(full.rsplit(|&c| c == b'/').next().unwrap_or(b"?"));
                o.put(b","); o.num((ip as u64).wrapping_sub(info.dli_fbase as u64));
            } else { o.put(b"\"?\","); o.num(ip as u64); }
            o.put(b"]");
        }
        o.put(b"],");
        o.crumbs_end();
        unsafe {
            let fd = libc::open(r.path.as_ptr(), libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC, 0o600);
            if fd >= 0 { libc::write(fd, o.buf.as_ptr().cast(), o.n); libc::close(fd); }
            if let Some(i) = SIGNALS.iter().position(|s| s.0 == sig) { let before = &raw const BEFORE; libc::sigaction(sig, (*before)[i].as_ptr(), std::ptr::null_mut()); }
            if sig == libc::SIGABRT { libc::raise(sig); }
        }
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::sync::OnceLock;

    #[repr(C)] struct ExceptionRecord { code: u32, flags: u32, next: *mut ExceptionRecord, address: *mut c_void }
    #[repr(C)] struct Pointers { record: *mut ExceptionRecord, context: *mut c_void }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetUnhandledExceptionFilter(f: Option<unsafe extern "system" fn(*const Pointers) -> i32>) -> Option<unsafe extern "system" fn(*const Pointers) -> i32>;
        fn GetModuleHandleExW(flags: u32, addr: *const c_void, module: *mut *mut c_void) -> i32;
        fn GetModuleFileNameW(module: *mut c_void, buf: *mut u16, len: u32) -> u32;
        fn RtlCaptureStackBackTrace(skip: u32, n: u32, buf: *mut *mut c_void, hash: *mut u32) -> u16;
    }

    struct Ready { path: PathBuf, head: Vec<u8> }
    static READY: OnceLock<Ready> = OnceLock::new();

    /// The base name (ASCII, into `out`) and the load address of the module holding `ip`.
    pub(super) unsafe fn module_of(ip: *mut c_void, out: &mut [u8; 64]) -> (usize, usize) {
        let mut m = std::ptr::null_mut();
        // FROM_ADDRESS | UNCHANGED_REFCOUNT
        if unsafe { GetModuleHandleExW(0x4 | 0x2, ip, &mut m) } == 0 { return (0, 0) }
        let mut w = [0u16; 260];
        let n = unsafe { GetModuleFileNameW(m, w.as_mut_ptr(), w.len() as u32) } as usize;
        let start = w[..n].iter().rposition(|&c| c == b'\\' as u16 || c == b'/' as u16).map_or(0, |i| i + 1);
        let mut k = 0;
        for &c in &w[start..n] { if k < out.len() && c < 128 { out[k] = c as u8; k += 1; } }
        (k, m as usize)
    }

    pub(super) fn install(base: &serde_json::Map<String, Value>, path: &std::path::Path) {
        let _ = std::fs::create_dir_all(dir());
        if READY.set(Ready { path: path.to_path_buf(), head: head(base) }).is_err() { return }
        unsafe { SetUnhandledExceptionFilter(Some(filter)); }
    }

    /// Writes the record and lets Windows go on (its own report, the process ends).
    unsafe extern "system" fn filter(p: *const Pointers) -> i32 {
        let Some(r) = READY.get() else { return 0 };
        let mut o = Out { buf: [0; 8192], n: 0 };
        o.put(&r.head);
        let (code, at) = unsafe { if p.is_null() || (*p).record.is_null() { (0, std::ptr::null_mut()) } else { ((*(*p).record).code, (*(*p).record).address) } };
        o.put(b"\"code\":\"0x");
        for i in (0..8).rev() { o.put(&[b"0123456789ABCDEF"[((code >> (i * 4)) & 0xf) as usize]]) }
        o.put(b"\",\"frames\":[");
        let mut ips = [std::ptr::null_mut::<c_void>(); 64];
        ips[0] = at;
        let n = 1 + unsafe { RtlCaptureStackBackTrace(0, 63, ips[1..].as_mut_ptr(), std::ptr::null_mut()) } as usize;
        for (k, &ip) in ips[..n].iter().enumerate() {
            if k > 0 { o.put(b",") }
            let mut name = [0u8; 64];
            let (len, base) = unsafe { module_of(ip, &mut name) };
            o.put(b"["); o.name(if len > 0 { &name[..len] } else { b"?" }); o.put(b","); o.num((ip as u64).wrapping_sub(base as u64)); o.put(b"]");
        }
        o.put(b"],");
        o.crumbs_end();
        let _ = std::fs::write(&r.path, &o.buf[..o.n]);
        0 // EXCEPTION_CONTINUE_SEARCH
    }
}

// ---- macOS: the system's crash reports ----

/// The system's reports of this app's crashes not read yet, as records (none for a pid a panic
/// record already covers). Only Quiet's own bundle, on macOS (not the iOS simulator's).
#[cfg(target_os = "macos")]
fn import_ips() {
    let from = std::env::var_os("QUIET_CRASH_IPS_DIR").map(PathBuf::from).or_else(|| dirs::home_dir().map(|h| h.join("Library/Logs/DiagnosticReports")));
    let Some(from) = from else { return };
    let Ok(list) = std::fs::read_dir(&from) else { return };
    let mine = dir();
    let have: Vec<String> = std::fs::read_dir(&mine).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    let panicked_pids: Vec<String> = have.iter().filter(|n| n.contains("-panic")).filter_map(|n| n.split('-').nth(1).map(str::to_string)).collect();
    let month = fdl_core::time::now().saturating_sub(30 * 86400);
    for e in list.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.starts_with("quiet_md") || !name.ends_with(".ips") { continue }
        if e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).is_some_and(|d| d.as_secs() < month) { continue }
        let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
        let Some(r) = from_ips(&text) else { continue };
        let incident = r.get("rid").and_then(Value::as_str).unwrap_or("").to_string();
        if have.iter().any(|h| h.contains(&incident)) { continue }
        if r.get("pid").and_then(Value::as_u64).is_some_and(|p| panicked_pids.contains(&p.to_string())) { continue }
        save(&mine.join(format!("{}-{}-ips-{incident}.json", fdl_core::time::now(), r.get("pid").and_then(Value::as_u64).unwrap_or(0))), &Value::Object(r));
    }
}

#[cfg(target_os = "macos")]
/// One `.ips` (a JSON header line, then the report) as a record; None when it is not Quiet's.
pub(crate) fn from_ips(text: &str) -> Option<serde_json::Map<String, Value>> {
    let (h, body) = text.split_once('\n')?;
    let h: Value = serde_json::from_str(h).ok()?;
    let d: Value = serde_json::from_str(body).ok()?;
    let bundle = h["bundleID"].as_str().unwrap_or("");
    if !(bundle == "com.s1dashu.quietmd" && h["platform"].as_u64() == Some(1)) && !(testing() && d["procName"].as_str() == Some("quiet_md")) { return None }
    let images = d["usedImages"].as_array()?;
    let t = d["threads"].get(d["faultingThread"].as_u64()? as usize)?;
    let frames: Vec<Value> = t["frames"].as_array()?.iter().take(64).map(|f| {
        let m = f["imageIndex"].as_u64().and_then(|i| images.get(i as usize)).and_then(|i| i["name"].as_str()).unwrap_or("?");
        json!([clean_module(m), f["imageOffset"].as_u64().unwrap_or(0)])
    }).collect();
    let ex = &d["exception"];
    let code = [ex["type"].as_str(), ex["signal"].as_str()].into_iter().flatten().collect::<Vec<_>>().join("/");
    let arch = match d["cpuType"].as_str() { Some("ARM-64") => "aarch64", Some("X86-64") => "x86_64", _ => std::env::consts::ARCH };
    let thread = t["name"].as_str().or(t["queue"].as_str()).filter(|n| n.len() <= 40 && n.chars().all(|c| c.is_ascii_alphanumeric() || " _.:-".contains(c))).unwrap_or("other");
    let secs = d["captureTime"].as_str().and_then(|s| s.get(..10)).map(str::to_string);
    let mut r = base("ips");
    r.insert("rid".into(), json!(h["incident_id"].as_str().map(str::to_lowercase).unwrap_or_else(|| uuid::Uuid::new_v4().to_string())));
    if let Some(v) = h["app_version"].as_str() && !testing() { r.insert("version".into(), json!(v)); }
    r.insert("commit".into(), json!(""));
    r.insert("arch".into(), json!(arch));
    r.insert("os_major".into(), json!(d["osVersion"]["train"].as_str().and_then(|t| t.split(' ').nth(1)).and_then(|v| v.split('.').next()).unwrap_or("")));
    if let Some(s) = secs { r.insert("day".into(), json!(s)); }
    r.insert("pid".into(), json!(d["pid"].as_u64().unwrap_or(0)));
    r.insert("code".into(), json!(clean_code(&code)));
    r.insert("message".into(), json!(scrub(d["termination"]["indicator"].as_str().unwrap_or(""))));
    r.insert("thread".into(), json!(thread));
    r.insert("frames".into(), json!(frames));
    r.insert("crumbs".into(), json!([]));
    Some(r)
}

#[cfg(target_os = "macos")]
fn clean_code(c: &str) -> String { c.chars().filter(|c| c.is_ascii_alphanumeric() || "_/: ".contains(*c)).take(40).collect() }

// ---- 上报 ----

/// This computer's random id for crash reports (not the usage statistics' one).
fn install_id() -> String {
    let f = dir().join(".id");
    if let Ok(s) = std::fs::read_to_string(&f) && uuid::Uuid::parse_str(s.trim()).is_ok() { return s.trim().to_string() }
    let id = uuid::Uuid::new_v4().to_string();
    let _ = std::fs::create_dir_all(dir());
    let _ = std::fs::write(&f, &id);
    id
}

/// What goes over the network: the record without its pid.
pub(crate) fn payload(record: &Value, id: &str) -> Value {
    let mut r = record.clone();
    if let Some(o) = r.as_object_mut() { o.remove("pid"); o.insert("id".into(), json!(id)); }
    r
}

/// Reads the system's reports, sends what is not sent yet (renamed `….sent.json` once accepted),
/// and keeps the newest `KEEP` records. Off the main thread.
#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
fn send_all() {
    #[cfg(target_os = "macos")]
    import_ips();
    let d = dir();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&d).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect()).unwrap_or_default();
    files.sort();
    for old in files.iter().take(files.len().saturating_sub(KEEP)) { let _ = std::fs::remove_file(old); }
    if !on() { return }
    let id = install_id();
    for f in files.iter().rev().take(KEEP) {
        if f.to_string_lossy().ends_with(".sent.json") { continue }
        let Some(rec) = std::fs::read(f).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { continue };
        let body = payload(&rec, &id);
        let mut c = crate::curl::curl_command(testing());
        c.args(["--max-time", "20", "-X", "POST", "-H", "content-type: application/json", "--data-binary", "@-", &url()])
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        let Ok(mut child) = c.spawn() else { return };
        if let Some(mut stdin) = child.stdin.take() { use std::io::Write; let _ = stdin.write_all(body.to_string().as_bytes()); }
        if !child.wait().is_ok_and(|s| s.success()) { return }
        let _ = std::fs::rename(f, f.with_extension("sent.json"));
        crate::logging::write(&format!("crash report sent: {}", f.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()));
    }
}

/// Twenty seconds after launch: the crashes of earlier runs go out.
pub fn init(cx: &mut gpui::App) {
    #[cfg(not(any(target_family = "wasm", target_os = "ios")))]
    cx.spawn(async |cx| {
        cx.background_executor().timer(std::time::Duration::from_secs(if testing() { 3 } else { 20 })).await;
        let _ = cx.background_executor().spawn(async { send_all() }).await;
    }).detach();
    #[cfg(feature = "devtools")]
    test_crash(cx);
    let _ = cx;
}

/// `QUIET_CRASH_TEST=panic|thread|abort|segv` (devtools builds): crashes on purpose a few
/// seconds after launch, for the crash report's tests.
#[cfg(feature = "devtools")]
fn test_crash(cx: &mut gpui::App) {
    let Ok(what) = std::env::var("QUIET_CRASH_TEST") else { return };
    cx.spawn(async move |cx| {
        cx.background_executor().timer(std::time::Duration::from_secs(5)).await;
        cx.update(|_| {
            crumb("test", "crash");
            match what.as_str() {
                "thread" => { let _ = std::thread::Builder::new().name("crash-test".into()).spawn(|| panic!("crash test on a thread, file /Users/someone/私人笔记.md")).map(|h| h.join()); }
                "abort" => std::process::abort(),
                "segv" => unsafe { std::ptr::write_volatile(std::ptr::null_mut::<u64>(), 1) },
                _ => panic!("crash test: index 123456 out of range in \"我的日记\" at /Users/someone/Notes/a.md"),
            }
        });
    }).detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrubbing_takes_out_what_could_be_the_users() {
        let s = scrub("called `Result::unwrap()` on an `Err` value: Os { code: 2, message: \"No such file\" } at /Users/me/Notes/日记.md line 123456");
        assert!(!s.contains("Users") && !s.contains("日记") && !s.contains("No such") && !s.contains("123456"), "{s}");
        assert!(s.contains("called") && s.contains("code: 2"), "{s}");
        // a path goes whole, with the spaces in it and whatever stands round it
        let path = r"C:\Users\x\OneDrive - Contoso\Documents\root\pages\Some private title.md";
        for m in [format!("cannot open {path}: denied"), format!("cannot open '{path}'"), format!("cannot open \"{path}\" twice"), format!("cannot open {}", path.replace('\\', "/")), format!("cannot open {}", path.replace("private", "x's private"))] {
            let s = scrub(&m);
            assert!(s.starts_with("cannot open") && ["Contoso", "Users", "Some", "private", "title", ".md", "denied"].iter().all(|w| !s.contains(w)), "{s}");
        }
        assert_eq!(scrub("index out of bounds: the len is 3 but the index is 7"), "index out of bounds: the len is 3 but the index is 7");
        assert_eq!(location("/Users/me/quiet-md/src/board/mod.rs", 12, 5), "src/board/mod.rs:12:5");
        assert_eq!(location("C:\\b\\quiet\\src\\app.rs", 1, 2), "src/app.rs:1:2");
    }

    #[test]
    fn crumbs_keep_the_last_forty_in_order() {
        for _ in 0..50 { crumb("open", "doc"); }
        crumb("open", "board");
        crumb("board.tool", "rectangle");
        let c = crumbs();
        assert_eq!(c.len(), CRUMBS);
        assert_eq!(c[CRUMBS - 2..], ["open.board".to_string(), "board.tool.rectangle".to_string()]);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_system_report_becomes_a_record_without_paths() {
        let ips = r#"{"app_name":"quiet_md","app_version":"0.2.9","bundleID":"com.s1dashu.quietmd","platform":1,"incident_id":"ABCD-1"}
{"procName":"quiet_md","pid":42,"cpuType":"ARM-64","captureTime":"2026-12-12 10:00:00.0000 +0800","osVersion":{"train":"macOS 26.1"},"exception":{"type":"EXC_BAD_ACCESS","signal":"SIGSEGV"},"termination":{"indicator":"Segmentation fault: 11"},"faultingThread":0,
 "threads":[{"name":"main","frames":[{"imageOffset":100,"imageIndex":0},{"imageOffset":200,"imageIndex":1}]}],
 "usedImages":[{"name":"quiet_md","path":"/Users/me/Applications/Quiet.app/Contents/MacOS/quiet_md"},{"name":"AppKit"}]}"#;
        let r = Value::Object(from_ips(ips).unwrap());
        assert_eq!(r["code"], "EXC_BAD_ACCESS/SIGSEGV");
        assert_eq!(r["frames"], json!([["quiet_md", 100], ["AppKit", 200]]));
        assert_eq!(r["os_major"], "26");
        assert_eq!(r["day"], "2026-12-12");
        assert!(!r.to_string().contains("/Users"));
        assert!(from_ips(&ips.replace("\"platform\":1", "\"platform\":7")).is_none(), "the iOS simulator's are not ours");
    }
}
