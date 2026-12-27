//! Writing the library's files so that a crash leaves the old contents or the new, never torn ones
//! (`write_atomic`), and iCloud's files still only in the cloud, which are never written over (`HELD`).

use crate::vfs::PathExt;
use anyhow::{Context, Result};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Rename `tmp` over `path`. On Windows a file another program has just
/// opened (the virus scanner or the search indexer looking at what was
/// written a moment ago) refuses to be replaced for a few milliseconds:
/// `ERROR_ACCESS_DENIED` (5) or `ERROR_SHARING_VIOLATION` (32). Try again
/// for up to about a second before giving up.
fn replace(tmp: &Path, path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    for wait in [5, 10, 20, 40, 80, 160, 320, 400] {
        match crate::vfs::rename(tmp, path) {
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32)) => std::thread::sleep(std::time::Duration::from_millis(wait)),
            r => return r,
        }
    }
    crate::vfs::rename(tmp, path)
}

/// Write `bytes` to `path` through a temporary file, so a crash leaves
/// either the old or the new contents.
pub(crate) fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> Result<()> { write_atomic_then(path, bytes, true) }

/// How far a file is pushed to the disk before it replaces the old one.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Flush {
    /// Into the drive's own storage (F_FULLFSYNC on Apple systems): once written it survives a
    /// power cut. Documents, the 回收站, history, the FORMAT marker and migration plans.
    Full,
    /// Ordered before the rename that follows (F_BARRIERFSYNC on Apple systems): a power cut leaves
    /// the old file or the new one, never a torn one, without waiting for the drive's cache. The
    /// metadata shards (`meta::put_shard`); a write of many ends with one `Full` sync of their
    /// folder, which flushes the drive's cache for all of them. Elsewhere the same as `Full`.
    Ordered,
}

/// `file.sync_all()`, or with `Flush::Ordered` the barrier where the system has one.
pub(crate) fn sync_file(file: &crate::vfs::File, flush: Flush) -> std::io::Result<()> {
    #[cfg(all(target_vendor = "apple", not(test)))]
    if flush == Flush::Ordered {
        use std::os::fd::AsRawFd;
        unsafe extern "C" { fn fcntl(fd: i32, cmd: i32, ...) -> i32; }
        const F_BARRIERFSYNC: i32 = 85;
        // SAFETY: the descriptor is `file`'s own and open; F_BARRIERFSYNC takes no argument.
        if unsafe { fcntl(file.as_raw_fd(), F_BARRIERFSYNC) } == 0 { return Ok(()) }
        // A file system without barriers: the full sync below.
    }
    #[cfg(any(not(target_vendor = "apple"), test))]
    let _ = flush;
    crate::vfs::sync_all(file)
}

/// `write_atomic`; without `sync_dir` the folder's entry is left for the
/// caller to sync (a batch syncs each folder once, before its index).
pub(crate) fn write_atomic_then(path: &std::path::Path, bytes: &[u8], sync_dir: bool) -> Result<()> { write_atomic_with(path, bytes, sync_dir, Flush::Full) }

/// `write_atomic_then` with the file synced as far as `flush` says before its rename.
pub(crate) fn write_atomic_with(path: &std::path::Path, bytes: &[u8], sync_dir: bool, flush: Flush) -> Result<()> {
    write_atomic_fill(path, sync_dir, flush, &mut |f| f.write_all(bytes))
}

fn write_atomic_fill(path: &std::path::Path, sync_dir: bool, flush: Flush, fill: &mut dyn FnMut(&mut dyn Write) -> std::io::Result<()>) -> Result<()> {
    write_atomic_by(path, sync_dir, flush, fill, &mut |tmp| Ok(replace(tmp, path)?))
}

/// `write_atomic_fill`, `put` putting the temporary file in `path`'s place.
fn write_atomic_by(path: &std::path::Path, sync_dir: bool, flush: Flush, fill: &mut dyn FnMut(&mut dyn Write) -> std::io::Result<()>, put: &mut dyn FnMut(&Path) -> Result<()>) -> Result<()> {
    if held(path) { return Err(not_written(path)) }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let tmp = PathBuf::from(tmp);
    #[cfg(test)]
    SYNCED_WRITES.with(|n| n.set(n.get() + 1));
    let result = (|| -> Result<()> {
        let mut file = crate::vfs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        fill(&mut file)?;
        sync_file(&file, flush)?;
        drop(file);
        #[cfg(test)]
        if crash_point() { anyhow::bail!("simulated crash before replacing {}", path.display()) }
        put(&tmp).with_context(|| format!("replacing {}", path.display()))?;
        #[cfg(unix)]
        if sync_dir && let Some(parent) = path.parent() { sync_file(&crate::vfs::File::open(parent)?, flush)?; }
        // Windows has no directory fsync; the rename is as far as it goes.
        #[cfg(not(unix))]
        let _ = sync_dir;
        Ok(())
    })();
    if result.is_err() { let _ = crate::vfs::remove_file(&tmp); }
    result
}

/// The file is not as it was read (another program wrote it, removed it, or made one where there was
/// none): nothing was written. The caller reads it again.
#[derive(Debug)]
pub(crate) struct Changed;
impl std::fmt::Display for Changed { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("文件已在别处被修改，未覆盖磁盘内容。请另存副本或重新打开文件") } }
impl std::error::Error for Changed {}

/// A file replaced (`write_over`): `late`, what another program wrote in the moment between the last look
/// and the swap, which the write replaced and only the backup still has. `forget` once it is kept elsewhere.
#[must_use]
pub(crate) struct Swapped { pub late: Option<Vec<u8>>, pub backup: Option<PathBuf> }
impl Swapped {
    pub fn forget(self) { if let Some(b) = self.backup { let _ = crate::vfs::remove_file(b); } }
}

/// `write_atomic_with` over a file read as `was` (None: there was none), never over anything else. It is read once
/// more just before the swap (`Changed` when it differs), and where the system can keep the file it
/// replaces (Windows' ReplaceFileW), that one is compared too: the two together leave no moment in
/// which another program's write goes unseen there. Elsewhere the moment between look and rename is left.
pub(crate) fn write_over(path: &Path, bytes: &[u8], was: Option<&[u8]>, sync_dir: bool, flush: Flush) -> Result<Swapped> {
    write_over_stream(path, &mut |f| f.write_all(bytes), was, sync_dir, flush)
}

/// [`write_over`] of contents that come in pieces (a large download, chunk by chunk): `fill` writes them
/// into the temporary file, so they are never all in memory.
pub(crate) fn write_over_stream(path: &Path, fill: &mut dyn FnMut(&mut dyn Write) -> std::io::Result<()>, was: Option<&[u8]>, sync_dir: bool, flush: Flush) -> Result<Swapped> {
    let mut done = Swapped { late: None, backup: None };
    write_atomic_by(path, sync_dir, flush, fill, &mut |tmp| {
        #[cfg(test)]
        if let Some(f) = BEFORE_CHECK.with(|h| h.borrow_mut().take()) { f(path) }
        match (crate::vfs::read(path), was) {
            (Ok(now), Some(was)) if now == was => {}
            (Err(e), None) if e.kind() == std::io::ErrorKind::NotFound => return Ok(replace(tmp, path)?),
            (Err(e), _) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => return Err(Changed.into()),
        }
        // Named as a temporary file: neither listed, nor synced (OneDrive leaves `.tmp` alone).
        let mut backup = path.as_os_str().to_owned();
        backup.push(format!(".{}.tmp", uuid::Uuid::new_v4()));
        let backup = PathBuf::from(backup);
        if swap(tmp, path, &backup)? {
            // One that can't be read is left where it is: it may be the only copy of what was there.
            let had = crate::vfs::read(&backup).with_context(|| format!("reading {}", backup.display()));
            done.backup = Some(backup);
            match had { Ok(had) => done.late = Some(had).filter(|h| Some(h.as_slice()) != was), Err(e) => { done.backup = None; log_kept(&e) } }
        }
        Ok(())
    })?;
    Ok(done)
}

fn log_kept(e: &anyhow::Error) { eprintln!("a replaced file could not be compared: {e:#}"); }

/// `tmp` in `path`'s place, what was there kept as `backup`; false where it can't be kept (it is replaced).
fn swap(tmp: &Path, path: &Path, backup: &Path) -> std::io::Result<bool> {
    // Tests: another program's write lands here, and the system keeps what it replaces, as Windows does.
    #[cfg(test)]
    if let Some(f) = BEFORE_SWAP.with(|h| h.borrow_mut().take()) {
        f(path);
        crate::vfs::rename(path, backup)?;
        return crate::vfs::rename(tmp, path).map(|_| true)
    }
    #[cfg(windows)]
    if swap_by(path, &mut || crate::vfs::replace_file(tmp, path, backup), &mut |ms| std::thread::sleep(std::time::Duration::from_millis(ms)))? { return Ok(true) }
    #[cfg(not(windows))]
    let _ = backup;
    replace(tmp, path).map(|_| false)
}

/// `replace`, ReplaceFileW's, tried again while another program has the file open for a moment. False: it is to be renamed over instead.
#[cfg(any(windows, test))]
fn swap_by(path: &Path, replace: &mut dyn FnMut() -> std::io::Result<()>, rest: &mut dyn FnMut(u64)) -> std::io::Result<bool> {
    for wait in [5, 10, 20, 40, 80, 160, 320, 400, 0] {
        let Err(e) = replace() else { return Ok(true) };
        match e.raw_os_error() {
            // A disk or share without it (FAT, some network drives), one a filter won't have it on, or a name it finds too long though the disk has it.
            Some(1 | 3 | 50 | 87 | 206) => return Ok(false),
            // (neither the file nor what replaced it is there: only the new one)
            Some(1176 | 1177) if !path.fs_exists() => return Ok(false),
            // (as `replace`: a file the virus scanner or OneDrive has open for a moment. By 1176 and 1177 it is in its place again: `vfs::put_back`)
            Some(5 | 32 | 1175 | 1176 | 1177) if wait > 0 => rest(wait),
            _ => return Err(e),
        }
    }
    unreachable!("the last wait is none")
}

pub(crate) fn not_written(path: &Path) -> anyhow::Error {
    let name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    if cfg!(windows) { return anyhow::anyhow!("{name}只在云端，这次没能下载回来；为免覆盖其他设备的内容，没有保存。请确认已联网、云盘正常，稍后再试") }
    anyhow::anyhow!("{name}被 iCloud 移到了云端（优化 Mac 储存空间），这次没能下载回来；为免覆盖其他设备的内容，没有保存。请确认已联网、iCloud 云盘正常，稍后再试")
}

/// Replace a cache file through a temporary file, without syncing it to
/// the disk (a sync costs up to a good part of a second on a busy disk): a
/// crash can leave an old, empty or torn copy, which its reader discards.
pub(crate) fn write_cache(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let tmp = PathBuf::from(tmp);
    let r = crate::vfs::write(&tmp, bytes).and_then(|_| replace(&tmp, path));
    if r.is_err() { let _ = crate::vfs::remove_file(&tmp); }
    Ok(r?)
}

/// The library's own files passed over this run because they were still only
/// in iCloud (#406): read as missing, and never written, so this device's
/// empty stand-in can't replace what another device wrote.
pub(crate) static HELD: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Whether `path` is a cloud-only placeholder; if so it is held (see `HELD`).
pub(crate) fn hold_dataless(path: &Path) -> bool {
    if !crate::vfs::is_dataless(path) { return false }
    let mut h = HELD.lock().unwrap();
    if !h.iter().any(|p| p == path) { h.push(path.to_path_buf()); }
    true
}

pub(crate) fn held(path: &Path) -> bool { HELD.lock().unwrap().iter().any(|p| p == path) }

/// `path` read after all: no longer held (see `HELD`). Only for a file whose
/// reader goes on from what it read, as this device's metadata does.
pub(crate) fn unhold(path: &Path) { HELD.lock().unwrap().retain(|p| p != path); }

/// Whether only iCloud's placeholder (`.<name>.icloud`, macOS before 14)
/// stands where `path` will be.
pub(crate) fn placeholder_only(path: &Path) -> bool { !path.fs_exists() && placeholder(path).is_some_and(|p| p.fs_exists()) }

/// Whether `path` is still only in iCloud: a dataless file, or a placeholder.
pub(crate) fn in_cloud(path: &Path) -> bool { crate::vfs::is_dataless(path) || placeholder_only(path) }

/// iCloud's placeholder for `path` (`.<name>.icloud`, macOS before 14).
pub(crate) fn placeholder(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    Some(path.with_file_name(format!(".{name}.icloud")))
}

pub(crate) fn reread<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> Option<T> {
    if hold_dataless(path) { return None }
    serde_json::from_slice(&crate::vfs::read(path).ok()?).ok()
}

/// `path`'s text, None when there is no such file. Any other failure (another program has it locked, no
/// permission, not downloaded, not text) is an error: taken for no file, it would be written over.
pub(crate) fn text_if_there(path: &Path) -> Result<Option<String>> {
    match if in_cloud(path) { Err(std::io::Error::other(not_written(path).to_string())) } else { crate::vfs::read_to_string(path) } {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow::anyhow!("无法读取文件，没有覆盖：{e}")),
    }
}

#[cfg(test)]
#[test]
fn a_replace_that_fails_is_tried_again_or_done_by_a_rename() {
    let d = crate::vfs::TestDir::new("quiet-swap-by");
    crate::vfs::create_dir_all(&d).unwrap();
    let path = d.join("n.md");
    crate::vfs::write(&path, "n").unwrap();
    let go = |codes: &[i32]| { let (mut n, mut waited) = (0, 0); let r = swap_by(&path, &mut || { n += 1; codes.get(n - 1).map_or(Ok(()), |c| Err(std::io::Error::from_raw_os_error(*c))) }, &mut |ms| waited += ms); (r.map_err(|e| e.raw_os_error()), n, waited) };
    assert_eq!(go(&[]), (Ok(true), 1, 0));
    assert_eq!(go(&[5, 32, 1175, 1176, 1177]), (Ok(true), 6, 155));
    assert_eq!(go(&[5; 20]), (Err(Some(5)), 9, 1035));
    for c in [1, 3, 50, 87, 206] { assert_eq!(go(&[c]), (Ok(false), 1, 0)); }
    assert_eq!(go(&[2]), (Err(Some(2)), 1, 0));
    // (an error of `put_back`'s, which says where the note is, has no number: told at once)
    assert!(swap_by(&path, &mut || Err(std::io::Error::other("moved")), &mut |_| panic!("tried again")).is_err());
    crate::vfs::remove_file(&path).unwrap();
    assert_eq!(go(&[1176]), (Ok(false), 1, 0));
}

#[cfg(test)]
type Meanwhile = Box<dyn FnOnce(&Path)>;
#[cfg(test)]
thread_local! {
    /// Another program at work during `write_over` (tests): before its last look at the file, or between
    /// that and the swap (the replaced file is then kept, as on Windows). Once each.
    pub(crate) static BEFORE_CHECK: std::cell::RefCell<Option<Meanwhile>> = const { std::cell::RefCell::new(None) };
    pub(crate) static BEFORE_SWAP: std::cell::RefCell<Option<Meanwhile>> = const { std::cell::RefCell::new(None) };
    /// … or before that, when a save has looked at its file and is about to write (`Store::save_editor_once`).
    pub(crate) static AFTER_LOOK: std::cell::RefCell<Option<Meanwhile>> = const { std::cell::RefCell::new(None) };
    /// Atomic writes synced to the disk (each one or two full syncs).
    pub(crate) static SYNCED_WRITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static CRASH_AFTER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}
// Tests: the writes from now on fail before replacing their file once `n` have been
// made (`set_crash_after`), as a crash there would leave them.
#[cfg(test)]
pub(crate) fn set_crash_after(n: Option<usize>) { CRASH_AFTER.with(|c| c.set(n)); }
#[cfg(test)]
pub(crate) fn crash_point() -> bool {
    CRASH_AFTER.with(|c| match c.get() { Some(0) => true, Some(n) => { c.set(Some(n - 1)); false } None => false })
}
