//! File access for the engine and the app. Desktop builds use the real file
//! system (`std::fs` re-exported as is); the web build (wasm32, the site's
//! live demo) keeps a library in memory, seeded from a bundle at startup, and
//! forgets edits on reload. In an agent's panel the memory is a mirror of the
//! user's real files behind a [`Backend`] (integrations/codex/PANEL.md): each
//! change under it is made there first, and a lock taken there.
//!
//! Path queries go through [`PathExt`] (`p.fs_exists()` for `p.exists()`, and
//! so on) and kinds through [`KindExt`], since `Path`'s own methods always ask
//! the real file system.

use std::io;
use std::path::{Path, PathBuf};

#[cfg(not(target_family = "wasm"))]
pub use std::fs::*;

// The calls that change a library tell `writers` who changed what (shadowing `std::fs`'s).
// A file with 锁定's mark (`lock_flag`) is Quiet's own to change: what decides whether it may
// is the library (`store::Locked`); here the mark is lifted for the change and put back after.
#[cfg(not(target_family = "wasm"))]
pub fn write<P: AsRef<Path>, C: AsRef<[u8]>>(p: P, contents: C) -> io::Result<()> {
    let p = p.as_ref();
    let marked = lock_flag(p);
    if marked { set_lock_flag(p, false)?; }
    let r = std::fs::write(p, contents);
    if marked { let _ = set_lock_flag(p, true); }
    r?;
    crate::journal::saw(crate::journal::Op::Write(p.to_path_buf()));
    Ok(())
}
/// A copy never carries the mark: a locked page's copy is a page of its own.
#[cfg(not(target_family = "wasm"))]
pub fn copy<P: AsRef<Path>, Q: AsRef<Path>>(from: P, to: Q) -> io::Result<u64> {
    if lock_flag(to.as_ref()) { set_lock_flag(to.as_ref(), false)?; }
    let n = std::fs::copy(from, to.as_ref())?;
    if lock_flag(to.as_ref()) { set_lock_flag(to.as_ref(), false)?; }
    crate::journal::saw(crate::journal::Op::Write(to.as_ref().to_path_buf()));
    Ok(n)
}
/// A marked file moved, or one written over a marked one (an atomic save), keeps the mark.
#[cfg(not(target_family = "wasm"))]
pub fn rename<P: AsRef<Path>, Q: AsRef<Path>>(from: P, to: Q) -> io::Result<()> {
    let (from, to) = (from.as_ref(), to.as_ref());
    let (a, b) = (lock_flag(from), lock_flag(to));
    if a { set_lock_flag(from, false)?; }
    if b && let Err(e) = set_lock_flag(to, false) { if a { let _ = set_lock_flag(from, true); } return Err(e) }
    let r = std::fs::rename(from, to);
    match &r {
        Ok(()) => if a || b { let _ = set_lock_flag(to, true); },
        Err(_) => { if a { let _ = set_lock_flag(from, true); }
            if b { let _ = set_lock_flag(to, true); } }
    }
    r?;
    crate::journal::saw(crate::journal::Op::Rename(from.to_path_buf(), to.to_path_buf()));
    Ok(())
}
/// `from` in the place of the file `to`, which is kept as `backup` (ReplaceFileW: `to` keeps its creation
/// time, permissions and streams). When it fails `to` is as it was, or the error says where it is (`put_back`).
#[cfg(windows)]
pub fn replace_file(from: &Path, to: &Path, backup: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;
    let (a, b, c) = (wide(from)?, wide(to)?, wide(backup)?);
    let marked = lock_flag(to);
    if marked { set_lock_flag(to, false)?; }
    // SAFETY: strings ending in a nul, alive for the call; the reserved arguments null.
    let r = if unsafe { ReplaceFileW(b.as_ptr(), a.as_ptr(), c.as_ptr(), 0, std::ptr::null(), std::ptr::null()) } != 0 { Ok(()) } else { Err(io::Error::last_os_error()) };
    let r = r.map_err(|e| put_back(e, to, backup, &mut |a, b| std::fs::rename(a, b), &mut |ms| std::thread::sleep(std::time::Duration::from_millis(ms))));
    if marked { let _ = set_lock_flag(to, true); }
    r?;
    crate::journal::saw(crate::journal::Op::Rename(from.to_path_buf(), to.to_path_buf()));
    Ok(())
}

/// ReplaceFileW failed with `e`. In a few of its failures (ERROR_UNABLE_TO_MOVE_REPLACEMENT_2, 1177, and it is not to be relied on that
/// 1176 is none of them) `to` has been moved to `backup` by then: it is moved back, tried as long as a virus scanner or a sync service may hold it.
/// What is to be told: `e` with `to` in its place, or else where what it held is.
#[cfg(any(windows, test))]
fn put_back(e: io::Error, to: &Path, backup: &Path, rename: &mut dyn FnMut(&Path, &Path) -> io::Result<()>, rest: &mut dyn FnMut(u64)) -> io::Error {
    if !backup.fs_exists() { return e }
    let mut why = None;
    // (never over what another program has put there since)
    for ms in [5, 10, 20, 40, 80, 160, 320, 400, 0] {
        if to.fs_exists() { break }
        match rename(backup, to) { Ok(()) => return e, Err(r) => why = Some(r) }
        if ms > 0 { rest(ms); }
    }
    let why = why.map(|r| format!("; {r}")).unwrap_or_default();
    io::Error::other(format!("没有保存，原来的文件也没能放回原处，它现在是 {}（{e}{why}）", backup.display()))
}

/// `path` as a Windows call takes it whatever its length, a nul after it. (`std::fs` does the same by itself.)
#[cfg(windows)]
fn wide(path: &Path) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    let mut w = verbatim(std::path::absolute(path)?.as_os_str().encode_wide().collect());
    w.push(0);
    Ok(w)
}

/// An absolute path without `.`, `..` or `/` in it, as Windows takes it past 260 characters: `\\?\C:\…`, `\\?\UNC\server\share\…`.
#[cfg(any(windows, test))]
fn verbatim(path: Vec<u16>) -> Vec<u16> {
    let is = |s: &str| path.iter().copied().take(s.len()).eq(s.encode_utf16());
    let with = |s: &str, from: usize| s.encode_utf16().chain(path[from..].iter().copied()).collect();
    // (`\\?\…` is that already, `\\.\…` names a device)
    if is(r"\\?\") || is(r"\\.\") { path } else if is(r"\\") { with(r"\\?\UNC\", 2) } else if path.get(1) == Some(&(b':' as u16)) { with(r"\\?\", 0) } else { path }
}

#[cfg(test)]
mod replace_tests {
    use super::*;

    #[test]
    fn a_long_path_is_given_verbatim() {
        let of = |p: &str| String::from_utf16(&verbatim(p.encode_utf16().collect())).unwrap();
        assert_eq!(of(r"C:\Users\x\OneDrive - Contoso, Inc\a b.md"), r"\\?\C:\Users\x\OneDrive - Contoso, Inc\a b.md");
        assert_eq!(of(r"\\server\share\a.md"), r"\\?\UNC\server\share\a.md");
        for as_is in [r"\\?\C:\a.md", r"\\?\UNC\server\share\a.md", r"\\.\NUL", "a.md", ""] { assert_eq!(of(as_is), as_is); }
    }

    /// The failure that has moved the file away: moved back as soon as whoever holds it lets go, or the error says where it is.
    #[test]
    fn a_file_moved_away_by_a_failed_replace_comes_back() {
        for code in [1176, 1177] {
            let d = TestDir::new("quiet-put-back");
            create_dir_all(&d).unwrap();
            let (to, backup) = (d.join("n.md"), d.join("n.md.x.tmp"));
            let gone = || { write(&backup, "the note").unwrap(); let _ = remove_file(&to); };
            let fail = |rename: &mut dyn FnMut(&Path, &Path) -> io::Result<()>| { let mut waited = 0; (put_back(io::Error::from_raw_os_error(code), &to, &backup, rename, &mut |ms| waited += ms), waited) };
            gone();
            let mut busy = 3;
            let (e, waited) = fail(&mut |a, b| if busy > 0 { busy -= 1; Err(io::Error::from_raw_os_error(5)) } else { std::fs::rename(a, b) });
            assert_eq!((e.raw_os_error(), waited), (Some(code), 35));
            assert!(read_to_string(&to).unwrap() == "the note" && !backup.fs_exists());
            // held for good: nothing is lost sight of
            gone();
            let (e, _) = fail(&mut |_, _| Err(io::Error::from_raw_os_error(5)));
            assert!(e.raw_os_error().is_none() && e.to_string().contains("n.md.x.tmp"), "{e}");
            assert_eq!(read_to_string(&backup).unwrap(), "the note");
            // another program's file there by now is not written over
            let (e, _) = fail(&mut |_, _| { write(&to, "theirs").unwrap(); Err(io::Error::from_raw_os_error(5)) });
            assert!(e.to_string().contains("n.md.x.tmp") && read_to_string(&to).unwrap() == "theirs");
            // where nothing was moved, there is nothing to do
            remove_file(&backup).unwrap();
            assert_eq!(fail(&mut |_, _| panic!("moved")).0.raw_os_error(), Some(code));
        }
    }

    /// OneDrive's folders make long paths: the three names given to the system may each be past 260 characters.
    #[cfg(windows)]
    #[test]
    fn a_file_with_a_long_path_is_replaced_and_kept() {
        let d = TestDir::new("quiet-long-path");
        let mut dir = d.join("OneDrive - Contoso, Inc");
        while dir.as_os_str().len() < 300 { dir = dir.join("a folder, with spaces and a comma in its name"); }
        create_dir_all(&dir).unwrap();
        let (to, from, backup) = (dir.join("Some note, of a long name.md"), dir.join("Some note, of a long name.md.a.tmp"), dir.join("Some note, of a long name.md.b.tmp"));
        write(&to, "before").unwrap();
        write(&from, "after").unwrap();
        replace_file(&from, &to, &backup).unwrap();
        assert_eq!((read_to_string(&to).unwrap(), read_to_string(&backup).unwrap(), from.fs_exists()), ("after".into(), "before".into(), false));
        // only the backup's name is past it, as with a path of 219 characters and more
        let mut dir = d.join("b");
        create_dir_all(&dir).unwrap();
        let more = 235 - dir.as_os_str().len().min(200);
        dir = dir.join("c".repeat(more.saturating_sub(8).max(1)));
        create_dir_all(&dir).unwrap();
        let to = dir.join("n.md");
        write(&to, "before").unwrap();
        let mut backup = to.clone().into_os_string();
        backup.push(".0d1f2a3b-0000-0000-0000-000000000000.tmp");
        write(dir.join("t"), "after").unwrap();
        replace_file(&dir.join("t"), &to, Path::new(&backup)).unwrap();
        assert_eq!((read_to_string(&to).unwrap(), read_to_string(&backup).unwrap()), ("after".into(), "before".into()));
        // asked for its attributes as its folder lists them
        assert!(!is_dataless(&to) && listed_attributes(&to) != 0);
    }
}
#[cfg(not(target_family = "wasm"))]
pub fn remove_file<P: AsRef<Path>>(p: P) -> io::Result<()> {
    let p = p.as_ref();
    let marked = lock_flag(p);
    if marked { set_lock_flag(p, false)?; }
    if let Err(e) = std::fs::remove_file(p) { if marked { let _ = set_lock_flag(p, true); } return Err(e) }
    crate::journal::saw(crate::journal::Op::Remove(p.to_path_buf()));
    Ok(())
}
#[cfg(not(target_family = "wasm"))]
pub fn remove_dir_all<P: AsRef<Path>>(p: P) -> io::Result<()> {
    let p = p.as_ref();
    if let Err(e) = std::fs::remove_dir_all(p) {
        // Marked files inside (macOS refuses to remove those): unmarked, then once more.
        if !unmark_under(p) { return Err(e) }
        std::fs::remove_dir_all(p)?;
    }
    crate::journal::saw(crate::journal::Op::Remove(p.to_path_buf()));
    Ok(())
}

/// Takes 锁定's mark off every file under `dir`; whether there was one.
#[cfg(not(target_family = "wasm"))]
fn unmark_under(dir: &Path) -> bool {
    let mut any = false;
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    for e in rd.flatten() {
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() { any |= unmark_under(&e.path()); }
        else if t.is_file() && lock_flag(&e.path()) { any |= set_lock_flag(&e.path(), false).is_ok(); }
    }
    any
}

/// 锁定's mark on a file as the system keeps it, the one other programs go by: macOS's
/// user-immutable flag (`chflags uchg`, the Finder's 已锁定, which also refuses renaming and
/// deleting it); Windows' read-only attribute; elsewhere no write permission at all. Folders
/// never carry it here (a locked folder is the library's to keep, `store::Locked`). The web
/// build has none.
#[cfg(not(target_family = "wasm"))]
pub fn lock_flag_of(m: &Metadata) -> bool {
    if !m.is_file() { return false }
    #[cfg(target_os = "macos")]
    { use std::os::macos::fs::MetadataExt; m.st_flags() & UF_IMMUTABLE != 0 }
    #[cfg(windows)]
    { m.permissions().readonly() }
    #[cfg(all(unix, not(target_os = "macos")))]
    { use std::os::unix::fs::PermissionsExt; m.permissions().mode() & 0o222 == 0 }
}
#[cfg(target_os = "macos")]
const UF_IMMUTABLE: u32 = 0x2;

/// Whether the file at `path` carries 锁定's mark (`lock_flag_of`).
#[cfg(not(target_family = "wasm"))]
pub fn lock_flag(path: &Path) -> bool { std::fs::symlink_metadata(path).is_ok_and(|m| lock_flag_of(&m)) }

/// Puts 锁定's mark on the file at `path`, or takes it off.
#[cfg(not(target_family = "wasm"))]
pub fn set_lock_flag(path: &Path, on: bool) -> io::Result<()> {
    let m = std::fs::symlink_metadata(path)?;
    if !m.is_file() || lock_flag_of(&m) == on { return Ok(()) }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        use std::os::unix::ffi::OsStrExt;
        unsafe extern "C" { fn chflags(path: *const std::ffi::c_char, flags: u32) -> i32; }
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let flags = if on { m.st_flags() | UF_IMMUTABLE } else { m.st_flags() & !UF_IMMUTABLE };
        // SAFETY: `c` is a NUL-terminated path that outlives the call.
        if unsafe { chflags(c.as_ptr(), flags) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }
    #[cfg(windows)]
    {
        let mut p = m.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(on);
        std::fs::set_permissions(path, p)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = m.permissions().mode();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(if on { mode & !0o222 } else { mode | 0o200 }))
    }
}

/// A symbolic link at `link` to `target` (`store::links`: a link in the library, moved). The
/// web build has none.
#[cfg(not(target_family = "wasm"))]
pub fn symlink(target: &Path, link: &Path) -> io::Result<()> {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link)?;
    #[cfg(windows)]
    if metadata(target).is_ok_and(|m| m.is_dir()) { std::os::windows::fs::symlink_dir(target, link)? } else { std::os::windows::fs::symlink_file(target, link)? }
    crate::journal::saw(crate::journal::Op::Write(link.to_path_buf()));
    Ok(())
}
#[cfg(target_family = "wasm")]
pub fn symlink(_: &Path, _: &Path) -> io::Result<()> { Err(io::Error::from(io::ErrorKind::Unsupported)) }

#[cfg(target_family = "wasm")]
pub fn lock_flag_of(_: &Metadata) -> bool { false }
#[cfg(target_family = "wasm")]
pub fn lock_flag(_: &Path) -> bool { false }
#[cfg(target_family = "wasm")]
pub fn set_lock_flag(_: &Path, _: bool) -> io::Result<()> { Ok(()) }

#[cfg(target_family = "wasm")]
pub use mem::*;

/// The first `n` bytes of the file at `path` (fewer when it is shorter): a picture's header, its
/// size read without the pixels. The web build reads a file not held through the head loader
/// (`mem::set_head_loader`), never the whole of it.
#[cfg(not(target_family = "wasm"))]
pub fn read_head<P: AsRef<Path>>(path: P, n: usize) -> io::Result<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::with_capacity(n.min(1 << 20));
    std::fs::File::open(path)?.take(n as u64).read_to_end(&mut out)?;
    Ok(out)
}

/// `file.sync_all()`, which on Apple systems is F_FULLFSYNC: it waits for the drive's own cache and
/// queues behind every other writer on the device, tens of milliseconds a call when tests run side by
/// side (it was most of core's test time). Core's own tests simulate crashes rather than cut the power,
/// so there it stops at fsync(2), which still reports the errors a real sync would.
pub fn sync_all(file: &File) -> io::Result<()> {
    #[cfg(all(test, target_vendor = "apple"))]
    {
        use std::os::fd::AsRawFd;
        unsafe extern "C" { fn fsync(fd: i32) -> i32; }
        // SAFETY: the descriptor is `file`'s own and open.
        if unsafe { fsync(file.as_raw_fd()) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }
    #[cfg(not(all(test, target_vendor = "apple")))]
    file.sync_all()
}

/// Whether `path` is a placeholder whose contents are still only in the
/// cloud (iCloud's optimized storage, #406): reading it blocks until it is
/// downloaded, so nothing reads one on the main thread or in a background
/// scan; stat and listing a folder don't download. macOS: the stat flag
/// `SF_DATALESS`; Windows: OneDrive's online-only files and the like, by the
/// attributes their folder lists them with (`recalled`), the file itself not opened; false
/// elsewhere. The one place that decides it (sync 1d may ask the file provider instead).
pub fn is_dataless(path: &Path) -> bool {
    #[cfg(test)]
    if DATALESS.with(|d| d.borrow().iter().any(|p| p == path)) { return true }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        const SF_DATALESS: u32 = 0x4000_0000;
        std::fs::symlink_metadata(path).is_ok_and(|m| m.st_flags() & SF_DATALESS != 0)
    }
    #[cfg(windows)]
    { recalled(listed_attributes(path)) }
    #[cfg(not(any(target_os = "macos", windows)))]
    { let _ = path; false }
}

/// Whether a file with these Windows attributes is fetched from the cloud by reading it
/// (FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS) or already by opening it (…_RECALL_ON_OPEN). One kept
/// on this computer, or fetched since, has neither; FILE_ATTRIBUTE_OFFLINE alone is an archive's, not a cloud's.
#[cfg(any(windows, test))]
fn recalled(attributes: u32) -> bool { attributes & (0x0040_0000 | 0x0004_0000) != 0 }

/// `path`'s attributes as its folder lists them: RECALL_ON_OPEN is only given there, and asking the file
/// itself would open it. 0 when there is none.
#[cfg(windows)]
fn listed_attributes(path: &Path) -> u32 {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};
    let Ok(wide) = wide(path) else { return 0 };
    // SAFETY: a plain C struct of integers, for which all zeroes is a value.
    let mut found: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    // SAFETY: a string ending in a nul, and a struct of the right size, both alive for the call.
    let h = unsafe { FindFirstFileW(wide.as_ptr(), &mut found) };
    if h == INVALID_HANDLE_VALUE {
        // (not listed, or not to be: what the file says, opened for its attributes alone)
        return std::fs::symlink_metadata(path).map_or(0, |m| m.file_attributes());
    }
    // SAFETY: the handle just made, closed once.
    unsafe { FindClose(h); }
    found.dwFileAttributes
}

#[cfg(test)]
#[test]
fn online_only_files_are_told_by_their_attributes() {
    let [archive, readonly, offline, sparse, reparse, pinned, unpinned] = [0x20, 0x1, 0x1000, 0x200, 0x400, 0x8_0000, 0x10_0000];
    // as OneDrive marks an online-only file, and one it would fetch on opening
    assert!(recalled(archive | sparse | reparse | offline | unpinned | 0x0040_0000) && recalled(archive | 0x0004_0000));
    // on this computer: an ordinary file, one fetched since, one always kept, a tape archive's
    for here in [0, archive, archive | readonly, archive | reparse, archive | reparse | pinned, archive | offline] { assert!(!recalled(here), "{here:#x}"); }
}

#[cfg(test)]
thread_local! {
    /// Files this test treats as cloud-only placeholders.
    static DATALESS: std::cell::RefCell<Vec<std::path::PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Treat `path` as a cloud-only placeholder in this test thread (or no longer).
#[cfg(test)]
pub fn set_dataless(path: &Path, on: bool) {
    DATALESS.with(|d| { let mut d = d.borrow_mut(); d.retain(|p| p != path); if on { d.push(path.to_path_buf()); } });
}

pub trait PathExt {
    fn fs_exists(&self) -> bool;
    fn fs_try_exists(&self) -> io::Result<bool>;
    fn fs_is_dir(&self) -> bool;
    fn fs_is_file(&self) -> bool;
    fn fs_metadata(&self) -> io::Result<Metadata>;
    fn fs_symlink_metadata(&self) -> io::Result<Metadata>;
    fn fs_canonicalize(&self) -> io::Result<PathBuf>;
    fn fs_read_dir(&self) -> io::Result<ReadDir>;
    /// `is_absolute()`, which is false for every path on wasm32-unknown-unknown.
    fn fs_is_absolute(&self) -> bool;
}

impl PathExt for Path {
    fn fs_exists(&self) -> bool { metadata(self).is_ok() }
    fn fs_try_exists(&self) -> io::Result<bool> {
        match metadata(self) { Ok(_) => Ok(true), Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false), Err(e) => Err(e) }
    }
    fn fs_is_dir(&self) -> bool { metadata(self).map(|m| m.is_dir()).unwrap_or(false) }
    fn fs_is_file(&self) -> bool { metadata(self).map(|m| m.is_file()).unwrap_or(false) }
    fn fs_metadata(&self) -> io::Result<Metadata> { metadata(self) }
    fn fs_symlink_metadata(&self) -> io::Result<Metadata> { symlink_metadata(self) }
    fn fs_canonicalize(&self) -> io::Result<PathBuf> { canonicalize(self) }
    fn fs_read_dir(&self) -> io::Result<ReadDir> { read_dir(self) }
    fn fs_is_absolute(&self) -> bool { if cfg!(target_family = "wasm") { self.has_root() } else { self.is_absolute() } }
}

/// `is_dir` / `is_file` on metadata and entry kinds, named like [`PathExt`]'s
/// so one rename covers both.
pub trait KindExt {
    fn fs_is_dir(&self) -> bool;
    fn fs_is_file(&self) -> bool;
}
impl KindExt for Metadata {
    fn fs_is_dir(&self) -> bool { self.is_dir() }
    fn fs_is_file(&self) -> bool { self.is_file() }
}
impl KindExt for FileType {
    fn fs_is_dir(&self) -> bool { self.is_dir() }
    fn fs_is_file(&self) -> bool { self.is_file() }
}

/// `std::env::temp_dir()`; the web build has `/tmp` in memory (std panics there).
pub fn temp_dir() -> PathBuf {
    #[cfg(not(target_family = "wasm"))] { std::env::temp_dir() }
    #[cfg(target_family = "wasm")] { PathBuf::from("/tmp") }
}

pub const EXPORT_FILE_LIMIT: u64 = 256 * 1024 * 1024;

/// Bound the actual read as well as metadata: files can grow after inspection.
pub fn read_bounded(path: &Path, limit: u64) -> anyhow::Result<Vec<u8>> {
    use std::io::Read;
    let file = File::open(path)?;
    anyhow::ensure!(file.metadata()?.len() <= limit, "文件超过导出大小限制");
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() as u64 <= limit, "文件超过导出大小限制");
    Ok(bytes)
}

/// A test's own folder under [`temp_dir`], removed with everything in it when the guard drops (a
/// failed test's too: unwinding drops it). Derefs to its path. `QUIET_KEEP_TEST_DIRS=1` keeps it and
/// prints where it is. Tests run all day on a shared machine, so none may leave its folder behind.
pub struct TestDir { root: PathBuf, path: PathBuf, owned: bool }
impl TestDir {
    /// `<temp>/<prefix>-<uuid>`, created.
    pub fn new(prefix: &str) -> TestDir {
        let root = temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4().simple()));
        create_dir_all(&root).expect("test folder");
        TestDir { path: root.clone(), root, owned: true }
    }
    /// `name` inside a fresh [`TestDir::new`], not created: what's put beside it
    /// (`with_extension`, a sibling) goes when the guard does.
    pub fn inside(prefix: &str, name: &str) -> TestDir { let mut d = TestDir::new(prefix); d.path = d.root.join(name); d }
    /// Takes over a folder made elsewhere (removed whole on drop).
    pub fn adopt(path: impl Into<PathBuf>) -> TestDir { let root = path.into(); TestDir { path: root.clone(), root, owned: true } }
    /// Another guard's folder (or one inside it), left for that guard to remove.
    pub fn alias(path: impl Into<PathBuf>) -> TestDir { let root = path.into(); TestDir { path: root.clone(), root, owned: false } }
    /// The same folder by its resolved path (`/private/var` for `/var`; on Windows in its ordinary form, not
    /// `\\?\C:\…`, as the app's own `top_folders::canonical` gives it), still removed on drop.
    #[cfg_attr(target_family = "wasm", allow(unused_mut))]
    pub fn canonical(mut self) -> TestDir {
        #[cfg(not(target_family = "wasm"))] if let Ok(p) = std::fs::canonicalize(&self.path) { self.path = plain(p); }
        self
    }
    pub fn path(&self) -> &Path { &self.path }
}
impl std::ops::Deref for TestDir { type Target = Path; fn deref(&self) -> &Path { &self.path } }
impl AsRef<Path> for TestDir { fn as_ref(&self) -> &Path { &self.path } }
impl AsRef<std::ffi::OsStr> for TestDir { fn as_ref(&self) -> &std::ffi::OsStr { self.path.as_os_str() } }
impl Drop for TestDir {
    fn drop(&mut self) {
        if !self.owned { return }
        if std::env::var_os("QUIET_KEEP_TEST_DIRS").is_some_and(|v| v == "1") { eprintln!("kept test folder {}", self.root.display()); return }
        // not `writers`' copy: nobody watches a test's end; a locked page's mark lifted when it is in the way
        #[cfg(not(target_family = "wasm"))] if std::fs::remove_dir_all(&self.root).is_err() && unmark_under(&self.root) { let _ = std::fs::remove_dir_all(&self.root); }
        #[cfg(target_family = "wasm")] let _ = remove_dir_all(&self.root);
    }
}

/// `std::process::id()`, which panics in the browser.
pub fn process_id() -> u32 {
    #[cfg(not(target_family = "wasm"))] { std::process::id() }
    #[cfg(target_family = "wasm")] { 1 }
}

/// When the file at `path` was made and last changed, in unix seconds, for
/// an import to keep. Made: its creation time where the system keeps one
/// (macOS, Windows; Linux on file systems with statx), else the change time,
/// and never later than that (a copied file is made after its last change).
/// None in the web build, or when neither can be read.
pub fn file_times(path: &Path) -> Option<(u64, u64)> {
    #[cfg(not(target_family = "wasm"))] {
        let m = std::fs::metadata(path).ok()?;
        let secs = |t: std::time::SystemTime| t.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs());
        let modified = m.modified().ok().and_then(secs)?;
        let made = m.created().ok().and_then(secs).unwrap_or(modified).min(modified);
        Some((made, modified))
    }
    #[cfg(target_family = "wasm")] { let _ = path; None }
}

/// A file's change time in unix seconds from its metadata (0 when unknown), on either file system.
pub fn modified_secs(m: &Metadata) -> u64 {
    #[cfg(not(target_family = "wasm"))] { m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs()) }
    #[cfg(target_family = "wasm")] { m.modified().ok().and_then(|t| t.duration_since(web_time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs()) }
}

/// When the file or folder at `path` was made, in unix seconds, where the
/// system keeps that (macOS, Windows; Linux on file systems with statx).
pub fn made_time(path: &Path) -> Option<u64> {
    #[cfg(not(target_family = "wasm"))] { std::fs::metadata(path).ok()?.created().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs()) }
    #[cfg(target_family = "wasm")] { let _ = path; None }
}

/// Set the change time of the file at `path` to unix second `secs`, as a
/// copy that keeps it (the web build: as its copy elsewhere had it, so a sync
/// knows the file unchanged without reading it again).
pub fn set_modified(path: &Path, secs: u64) -> io::Result<()> {
    #[cfg(not(target_family = "wasm"))] {
        std::fs::File::options().write(true).open(path)?.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
    }
    #[cfg(target_family = "wasm")] { mem::set_time(path, web_time::UNIX_EPOCH + std::time::Duration::from_secs(secs)) }
}

/// Whether `path` is a lazy file still being fetched (web build): the UI shows
/// it as loading, not missing. Always false on the desktop.
pub fn pending(path: &Path) -> bool {
    #[cfg(target_family = "wasm")] { mem::pending(path) }
    #[cfg(not(target_family = "wasm"))] { let _ = path; false }
}

/// A lazy file's pixel size, when whoever added it knew it (`mem::add_lazy_sized`): a picture is
/// laid out at it before it comes. None natively.
pub fn lazy_size(path: &Path) -> Option<(f32, f32)> {
    #[cfg(target_family = "wasm")] { mem::lazy_size(path) }
    #[cfg(not(target_family = "wasm"))] { let _ = path; None }
}

/// Whether `path` is a lazy file not fetched yet (web build), without starting
/// the fetch: a file that will be there once something shows it. Always false
/// on the desktop.
pub fn lazy(path: &Path) -> bool {
    #[cfg(target_family = "wasm")] { mem::lazy(path) }
    #[cfg(not(target_family = "wasm"))] { let _ = path; false }
}

/// Natively nothing is noted: `f` as it is (the web build's [`mem::unjournaled`]).
#[cfg(not(target_family = "wasm"))]
pub fn unjournaled<R>(f: impl FnOnce() -> R) -> R { f() }

#[cfg(target_family = "wasm")]
pub use mem::{add_lazy, finish_lazy, set_fetcher, lazy_under, lazy_url, journal, take_journal, unjournaled, set_loader, set_head_loader, seed_backed, evict, Backend, set_backend, mirrored, seed_remote, apply_quietly};

/// Puts a file into the in-memory library (web build), creating its folders.
#[cfg(target_family = "wasm")]
pub fn seed(path: &Path, bytes: Vec<u8>) {
    if let Some(dir) = path.parent() { let _ = create_dir_all(dir); }
    let _ = write(path, bytes);
}

// Also built for the tests on the desktop, which try it directly (`mem::tests`).
#[cfg(any(target_family = "wasm", test))]
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
mod mem {
        use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::io::{self, Read, Seek, SeekFrom, Write};
    use std::path::{Component, Path, PathBuf};
    use std::sync::{Arc, LazyLock, Mutex};
    use web_time::SystemTime;

    /// `Backed`: a file whose bytes stay where the loader reads them (the sync worker's OPFS
    /// copy), `key` there, `len` long; read each time it's asked for, held only once written to.
    /// In an agent's panel the backend's files not read yet are `Backed` too, keyed by their own path.
    enum Node { Dir(SystemTime), File(Arc<Mutex<Vec<u8>>>, SystemTime), Backed { key: PathBuf, len: u64, at: SystemTime } }

    /// The real files behind the memory (an agent's panel): a change to a path it covers is made
    /// there first and fails as it fails there; a read-only path changes in memory only.
    #[derive(Clone, Copy)]
    pub struct Backend {
        /// Whether `path` is the backend's: Some(writable).
        pub covers: fn(&Path) -> Option<bool>,
        pub put: fn(&Path, &[u8]) -> io::Result<()>,
        pub mkdir: fn(&Path) -> io::Result<()>,
        pub remove: fn(&Path) -> io::Result<()>,
        pub rmdir: fn(&Path, bool) -> io::Result<()>,
        pub rename: fn(&Path, &Path, bool) -> io::Result<()>,
        /// A file's bytes not read yet (`seed_remote`).
        pub read: fn(&Path) -> io::Result<Vec<u8>>,
        /// The real lock on a lock file; what changed meanwhile is applied before it returns.
        pub lock: fn(&Path) -> io::Result<()>,
        pub unlock: fn(&Path),
    }
    static BACKEND: Mutex<Option<Backend>> = Mutex::new(None);
    /// Set while the backend's own changes are applied: they are not sent back.
    static FROM_BACKEND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    pub fn set_backend(b: Backend) { *BACKEND.lock().unwrap() = Some(b); }
    /// Whether the memory mirrors real files (an agent's panel).
    pub fn mirrored() -> bool { BACKEND.lock().unwrap().is_some() }
    /// The backend, for a change at `p` it takes (writable and covered).
    fn backend_for(p: &Path) -> Option<Backend> {
        if FROM_BACKEND.load(std::sync::atomic::Ordering::Relaxed) { return None }
        let b = (*BACKEND.lock().unwrap())?;
        ((b.covers)(p) == Some(true)).then_some(b)
    }
    /// Apply what the backend says changed without sending it back.
    pub fn apply_quietly<R>(f: impl FnOnce() -> R) -> R {
        let was = FROM_BACKEND.swap(true, std::sync::atomic::Ordering::Relaxed);
        let r = f();
        FROM_BACKEND.store(was, std::sync::atomic::Ordering::Relaxed);
        r
    }
    /// A backend file known by its size and time, read on first use.
    pub fn seed_remote(path: &Path, len: u64, modified: SystemTime) {
        let p = norm(path);
        apply_quietly(|| { if let Some(d) = p.parent() { let _ = create_dir_all(d); } });
        with(|m| { if !matches!(m.get(&p), Some(Node::Dir(_))) { m.insert(p.clone(), Node::Backed { key: p, len, at: modified }); } });
    }

    static NODES: LazyLock<Mutex<BTreeMap<PathBuf, Node>>> = LazyLock::new(|| Mutex::new(BTreeMap::from([(PathBuf::from("/"), Node::Dir(SystemTime::now()))])));

    fn norm(p: &Path) -> PathBuf {
        let mut out = PathBuf::from("/");
        for c in p.components() {
            match c {
                Component::Normal(s) => out.push(s),
                Component::ParentDir => { out.pop(); }
                _ => {}
            }
        }
        out
    }
    fn not_found(p: &Path) -> io::Error { io::Error::new(io::ErrorKind::NotFound, format!("{}: not found", p.display())) }
    fn with<R>(f: impl FnOnce(&mut BTreeMap<PathBuf, Node>) -> R) -> R { f(&mut NODES.lock().unwrap()) }
    static LOADER: Mutex<Option<fn(&Path) -> Option<Vec<u8>>>> = Mutex::new(None);
    /// Reads a backed file's bytes by its key, synchronously.
    pub fn set_loader(f: fn(&Path) -> Option<Vec<u8>>) { *LOADER.lock().unwrap() = Some(f); }
    fn load(key: &Path) -> io::Result<Vec<u8>> {
        if let Some(b) = *BACKEND.lock().unwrap() { return (b.read)(key) }
        let f = *LOADER.lock().unwrap();
        f.and_then(|f| f(key)).ok_or_else(|| io::Error::other(format!("{}: couldn't be read", key.display())))
    }
    /// A file left where the loader reads it (`key`, `len` bytes, changed at `ms` since 1970), unnoted.
    pub fn seed_backed(path: &Path, key: &Path, len: u64, ms: u64) {
        let p = norm(path);
        let at = web_time::UNIX_EPOCH + std::time::Duration::from_millis(ms);
        if let Some(d) = p.parent() { let _ = unjournaled(|| create_dir_all(d)); }
        with(|m| { m.insert(p.clone(), Node::Backed { key: key.to_path_buf(), len, at }); });
        arrived(&p);
    }
    /// A file held in memory, `len` long, now kept by the loader as `path`: let go of its bytes.
    /// Not if it changed meanwhile (another length) or is open. One backed already (moved here)
    /// is read from here from now on.
    pub fn evict(path: &Path, len: u64) -> bool {
        let p = norm(path);
        with(|m| {
            if let Some(Node::Backed { key, len: l, .. }) = m.get_mut(&p) { if *l != len { return false } *key = p.clone(); return true }
            let Some(Node::File(d, at)) = m.get(&p) else { return false };
            if Arc::strong_count(d) > 1 || d.lock().unwrap().len() as u64 != len { return false }
            let at = *at;
            m.insert(p.clone(), Node::Backed { key: p, len, at });
            true
        })
    }
    /// Where a file not read into memory yet is kept by the loader (its key), if it is such a file:
    /// a rename or move carries the key along, so the backer can be told where it went.
    pub fn backing_key(path: &Path) -> Option<PathBuf> {
        with(|m| match m.get(&norm(path)) { Some(Node::Backed { key, .. }) => Some(key.clone()), _ => None })
    }
    fn parent_is_dir(m: &BTreeMap<PathBuf, Node>, p: &Path) -> bool {
        p.parent().is_none_or(|d| matches!(m.get(d), Some(Node::Dir(_))))
    }
    fn children<'a>(m: &'a BTreeMap<PathBuf, Node>, dir: &'a Path) -> impl Iterator<Item = &'a PathBuf> + 'a {
        m.range(dir.to_path_buf()..).skip(1).take_while(move |(k, _)| k.starts_with(dir)).map(|(k, _)| k)
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct FileType { dir: bool }
    impl FileType {
        pub fn is_dir(&self) -> bool { self.dir }
        pub fn is_file(&self) -> bool { !self.dir }
        pub fn is_symlink(&self) -> bool { false }
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Permissions { readonly: bool }
    impl Permissions {
        pub fn readonly(&self) -> bool { self.readonly }
        pub fn set_readonly(&mut self, readonly: bool) { self.readonly = readonly }
    }

    #[derive(Clone, Debug)]
    pub struct Metadata { kind: FileType, len: u64, modified: SystemTime }
    impl Metadata {
        pub fn is_dir(&self) -> bool { self.kind.dir }
        pub fn is_file(&self) -> bool { !self.kind.dir }
        pub fn is_symlink(&self) -> bool { false }
        pub fn file_type(&self) -> FileType { self.kind }
        pub fn len(&self) -> u64 { self.len }
        pub fn is_empty(&self) -> bool { self.len == 0 }
        pub fn modified(&self) -> io::Result<SystemTime> { Ok(self.modified) }
        pub fn created(&self) -> io::Result<SystemTime> { Ok(self.modified) }
        pub fn accessed(&self) -> io::Result<SystemTime> { Ok(self.modified) }
        pub fn permissions(&self) -> Permissions { Permissions { readonly: false } }
    }

    // Lazy files (pictures): known by path, fetched the first time something
    // asks about them. Until they arrive they don't exist (`pending` is true).
    enum Lazy { Remote(String), Loading(String) }
    static LAZY: LazyLock<Mutex<BTreeMap<PathBuf, Lazy>>> = LazyLock::new(Default::default);
    static FETCHER: Mutex<Option<fn(PathBuf, String)>> = Mutex::new(None);

    /// `path` will be fetched from `url` on first use, by the fetcher.
    pub fn add_lazy(path: &Path, url: String) { LAZY.lock().unwrap().insert(norm(path), Lazy::Remote(url)); }
    static SIZES: LazyLock<Mutex<BTreeMap<PathBuf, (f32, f32)>>> = LazyLock::new(Default::default);
    /// `add_lazy`, with the picture's pixel size known beforehand (`lazy_size`).
    pub fn add_lazy_sized(path: &Path, url: String, size: Option<(f32, f32)>) {
        if let Some(s) = size { SIZES.lock().unwrap().insert(norm(path), s); }
        add_lazy(path, url);
    }
    pub(super) fn lazy_size(p: &Path) -> Option<(f32, f32)> { let p = norm(p); if !LAZY.lock().unwrap().contains_key(&p) { return None } SIZES.lock().unwrap().get(&p).copied() }
    /// Fetches a lazy file, then calls `finish_lazy` with what came (or didn't).
    pub fn set_fetcher(f: fn(PathBuf, String)) { *FETCHER.lock().unwrap() = Some(f); }
    pub(super) fn pending(p: &Path) -> bool {
        let p = norm(p);
        let mut lazy = LAZY.lock().unwrap();
        let start = match lazy.get_mut(&p) {
            Some(l @ Lazy::Remote(_)) => { let Lazy::Remote(url) = l else { unreachable!() }; let url = url.clone(); *l = Lazy::Loading(url.clone()); Some(url) }
            Some(Lazy::Loading(_)) => None,
            None => return false,
        };
        drop(lazy);
        if let (Some(url), Some(fetch)) = (start, *FETCHER.lock().unwrap()) { fetch(p, url) }
        true
    }
    pub(super) fn set_time(p: &Path, at: SystemTime) -> io::Result<()> {
        let p = norm(p);
        with(|m| match m.get_mut(&p) { Some(Node::File(_, t) | Node::Dir(t) | Node::Backed { at: t, .. }) => { *t = at; Ok(()) } None => Err(not_found(&p)) })
    }
    pub(super) fn lazy(p: &Path) -> bool { LAZY.lock().unwrap().contains_key(&norm(p)) }
    /// Where a lazy file not here yet is fetched from.
    pub fn lazy_url(p: &Path) -> Option<String> { LAZY.lock().unwrap().get(&norm(p)).map(|(Lazy::Remote(u) | Lazy::Loading(u))| u.clone()) }
    fn arrived(p: &Path) { LAZY.lock().unwrap().remove(p); }
    /// A fetch of lazy file `path` from `url` settled, with its bytes or none when the browser couldn't get
    /// them: the picture then shows as missing instead of loading for good. A file written meanwhile, or the
    /// entry moved or fetched again from elsewhere, wins: false, and nothing changes.
    pub fn finish_lazy(path: &Path, url: &str, bytes: Option<Vec<u8>>) -> bool {
        let p = norm(path);
        if !matches!(LAZY.lock().unwrap().get(&p), Some(Lazy::Loading(u)) if u == url) { return false }
        match bytes {
            Some(b) => { if let Some(d) = p.parent() { let _ = create_dir_all(d); } let _ = write(&p, b); }
            None => { LAZY.lock().unwrap().remove(&p); }
        }
        true
    }
    /// The lazy files under `dir` (itself included), not fetched yet.
    pub fn lazy_under(dir: &Path) -> Vec<PathBuf> { let d = norm(dir); LAZY.lock().unwrap().keys().filter(|k| k.starts_with(&d)).cloned().collect() }

    // What changed, for a copy kept elsewhere (the web client: the sync worker's copy and its
    // OPFS files): every path written, made, removed or renamed while the journal is on. Only
    // paths are kept; what each is now is read when the journal is taken.
    static JOURNAL: Mutex<Option<std::collections::BTreeSet<PathBuf>>> = Mutex::new(None);
    thread_local! { static QUIET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
    fn note(p: &Path) {
        if QUIET.with(|q| q.get()) { return }
        if let Some(j) = JOURNAL.lock().unwrap().as_mut() { j.insert(p.to_path_buf()); }
    }
    /// Starts (or stops and forgets) noting changes.
    pub fn journal(on: bool) { *JOURNAL.lock().unwrap() = on.then(Default::default); }
    /// The paths changed since the last take, sorted (a folder before what is in it).
    pub fn take_journal() -> Vec<PathBuf> { JOURNAL.lock().unwrap().as_mut().map(|j| std::mem::take(j).into_iter().collect()).unwrap_or_default() }
    /// `f` without noting what it changes: files that came from the copy elsewhere.
    pub fn unjournaled<R>(f: impl FnOnce() -> R) -> R {
        let was = QUIET.with(|q| q.replace(true));
        let r = f();
        QUIET.with(|q| q.set(was));
        r
    }

    pub fn metadata<P: AsRef<Path>>(p: P) -> io::Result<Metadata> {
        let p = norm(p.as_ref());
        with(|m| match m.get(&p) {
            Some(Node::Dir(t)) => Ok(Metadata { kind: FileType { dir: true }, len: 0, modified: *t }),
            Some(Node::File(d, t)) => Ok(Metadata { kind: FileType { dir: false }, len: d.lock().unwrap().len() as u64, modified: *t }),
            Some(Node::Backed { len, at, .. }) => Ok(Metadata { kind: FileType { dir: false }, len: *len, modified: *at }),
            None => Err(not_found(&p)),
        })
    }
    pub fn symlink_metadata<P: AsRef<Path>>(p: P) -> io::Result<Metadata> { metadata(p) }
    /// Memory holds no links.
    pub fn read_link<P: AsRef<Path>>(p: P) -> io::Result<PathBuf> { metadata(p.as_ref()).and_then(|_| Err(io::Error::from(io::ErrorKind::InvalidInput))) }
    pub fn exists<P: AsRef<Path>>(p: P) -> io::Result<bool> { Ok(metadata(p).is_ok()) }
    pub fn canonicalize<P: AsRef<Path>>(p: P) -> io::Result<PathBuf> {
        let p = norm(p.as_ref());
        metadata(&p).map(|_| p)
    }

    pub fn read<P: AsRef<Path>>(p: P) -> io::Result<Vec<u8>> {
        let p = norm(p.as_ref());
        let key = with(|m| match m.get(&p) {
            Some(Node::File(d, _)) => Err(Ok(d.lock().unwrap().clone())),
            Some(Node::Backed { key, .. }) => Ok(key.clone()),
            Some(Node::Dir(_)) => Err(Err(io::Error::new(io::ErrorKind::IsADirectory, "is a directory"))),
            None => Err(Err(not_found(&p))),
        });
        match key {
            // In an agent's panel each read of a file not held was a request to the disk's server, made while the
            // page waits (a picture drawn twice, read twice): held from the first one, as an opened file is.
            Ok(k) if BACKEND.lock().unwrap().is_some() => {
                let bytes = load(&k)?;
                with(|m| { if let Some(Node::Backed { key, at, .. }) = m.get(&p) && *key == k { let at = *at; m.insert(p.clone(), Node::File(Arc::new(Mutex::new(bytes.clone())), at)); } });
                Ok(bytes)
            }
            Ok(k) => load(&k),
            Err(r) => r,
        }
    }
    static HEAD_LOADER: Mutex<Option<fn(&Path, usize) -> Option<Vec<u8>>>> = Mutex::new(None);
    /// Reads the first bytes of a backed file by its key (a picture's header), synchronously.
    pub fn set_head_loader(f: fn(&Path, usize) -> Option<Vec<u8>>) { *HEAD_LOADER.lock().unwrap() = Some(f); }
    /// The first `n` bytes of the file at `p`: one held, cut; one backed, through the head loader
    /// (the whole of it through the loader when there is none), kept as it was, not read in.
    pub fn read_head<P: AsRef<Path>>(p: P, n: usize) -> io::Result<Vec<u8>> {
        let p = norm(p.as_ref());
        let key = with(|m| match m.get(&p) {
            Some(Node::File(d, _)) => { let d = d.lock().unwrap(); Err(Ok(d[..n.min(d.len())].to_vec())) }
            Some(Node::Backed { key, .. }) => Ok(key.clone()),
            Some(Node::Dir(_)) => Err(Err(io::Error::new(io::ErrorKind::IsADirectory, "is a directory"))),
            None => Err(Err(not_found(&p))),
        });
        match key {
            Ok(k) => {
                let head = *HEAD_LOADER.lock().unwrap();
                if BACKEND.lock().unwrap().is_none() && let Some(b) = head.and_then(|f| f(&k, n)) { return Ok(b) }
                let mut b = load(&k)?;
                b.truncate(n);
                Ok(b)
            }
            Err(r) => r,
        }
    }
    pub fn read_to_string<P: AsRef<Path>>(p: P) -> io::Result<String> {
        String::from_utf8(read(p)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }
    pub fn write<P: AsRef<Path>, C: AsRef<[u8]>>(p: P, contents: C) -> io::Result<()> {
        let p = norm(p.as_ref());
        with(|m| {
            if !parent_is_dir(m, &p) { return Err(not_found(p.parent().unwrap_or(&p))) }
            if matches!(m.get(&p), Some(Node::Dir(_))) { return Err(io::Error::new(io::ErrorKind::IsADirectory, "is a directory")) }
            Ok(())
        })?;
        if let Some(b) = backend_for(&p) { (b.put)(&p, contents.as_ref())? }
        with(|m| {
            m.insert(p.clone(), Node::File(Arc::new(Mutex::new(contents.as_ref().to_vec())), SystemTime::now()));
            arrived(&p);
            note(&p);
            Ok(())
        })
    }
    pub fn create_dir<P: AsRef<Path>>(p: P) -> io::Result<()> {
        let p = norm(p.as_ref());
        with(|m| {
            if m.contains_key(&p) { return Err(io::Error::new(io::ErrorKind::AlreadyExists, "exists")) }
            if !parent_is_dir(m, &p) { return Err(not_found(&p)) }
            Ok(())
        })?;
        if let Some(b) = backend_for(&p) { (b.mkdir)(&p)? }
        with(|m| { note(&p); m.insert(p, Node::Dir(SystemTime::now())); });
        Ok(())
    }
    pub fn create_dir_all<P: AsRef<Path>>(p: P) -> io::Result<()> {
        let p = norm(p.as_ref());
        for a in p.ancestors().collect::<Vec<_>>().into_iter().rev() {
            match with(|m| m.get(a).map(|n| matches!(n, Node::Dir(_)))) {
                Some(true) => {}
                Some(false) => return Err(io::Error::new(io::ErrorKind::NotADirectory, "not a directory")),
                None => {
                    if let Some(b) = backend_for(a) { (b.mkdir)(a)? }
                    with(|m| { note(a); m.insert(a.to_path_buf(), Node::Dir(SystemTime::now())); });
                }
            }
        }
        Ok(())
    }
    pub fn remove_file<P: AsRef<Path>>(p: P) -> io::Result<()> {
        let p = norm(p.as_ref());
        // One not fetched yet is gone too (and so goes from the copy elsewhere).
        if with(|m| matches!(m.get(&p), Some(Node::File(..) | Node::Backed { .. }))) && let Some(b) = backend_for(&p) { (b.remove)(&p)? }
        let was_lazy = LAZY.lock().unwrap().remove(&p).is_some();
        with(|m| match m.get(&p) {
            Some(Node::File(..) | Node::Backed { .. }) => { m.remove(&p); note(&p); Ok(()) }
            None if was_lazy => { note(&p); Ok(()) }
            Some(Node::Dir(_)) => Err(io::Error::new(io::ErrorKind::IsADirectory, "is a directory")),
            None => Err(not_found(&p)),
        })
    }
    pub fn remove_dir<P: AsRef<Path>>(p: P) -> io::Result<()> {
        let p = norm(p.as_ref());
        with(|m| {
            if !matches!(m.get(&p), Some(Node::Dir(_))) { return Err(not_found(&p)) }
            if children(m, &p).next().is_some() { return Err(io::Error::new(io::ErrorKind::DirectoryNotEmpty, "not empty")) }
            Ok(())
        })?;
        if let Some(b) = backend_for(&p) { (b.rmdir)(&p, false)? }
        with(|m| { m.remove(&p); note(&p); });
        Ok(())
    }
    pub fn remove_dir_all<P: AsRef<Path>>(p: P) -> io::Result<()> {
        let p = norm(p.as_ref());
        if !with(|m| m.contains_key(&p)) { return Err(not_found(&p)) }
        if let Some(b) = backend_for(&p) { (b.rmdir)(&p, true)? }
        with(|m| {
            let gone: Vec<PathBuf> = children(m, &p).cloned().collect();
            for k in gone { m.remove(&k); }
            m.remove(&p);
            note(&p);
            LAZY.lock().unwrap().retain(|k, _| !k.starts_with(&p));
            Ok(())
        })
    }
    pub fn rename<P: AsRef<Path>, Q: AsRef<Path>>(from: P, to: Q) -> io::Result<()> {
        let (from, to) = (norm(from.as_ref()), norm(to.as_ref()));
        if from == to { return metadata(&from).map(|_| ()) }
        // Both ends the backend's: renamed there. From memory only into it (a read-only place to a
        // writable one): written there. Out of it: removed there.
        if let Some(dir) = with(|m| m.get(&from).map(|n| matches!(n, Node::Dir(_)))) && with(|m| parent_is_dir(m, &to)) {
            match (backend_for(&from), backend_for(&to)) {
                (Some(b), Some(_)) => (b.rename)(&from, &to, dir)?,
                (None, Some(b)) if !dir => (b.put)(&to, &read(&from)?)?,
                (Some(b), None) if !dir => (b.remove)(&from)?,
                _ => {}
            }
        }
        with(|m| {
            if !parent_is_dir(m, &to) { return Err(not_found(&to)) }
            // A file not fetched yet: it is fetched from where it was until the copy elsewhere has it here.
            if !m.contains_key(&from) {
                let mut lazy = LAZY.lock().unwrap();
                let Some(l) = lazy.remove(&from) else { return Err(not_found(&from)) };
                let url = match l { Lazy::Remote(u) | Lazy::Loading(u) => u };
                m.remove(&to);
                lazy.insert(to.clone(), Lazy::Remote(url));
                drop(lazy);
                note(&from);
                note(&to);
                return Ok(())
            }
            let mut moved: Vec<(PathBuf, Node)> = Vec::new();
            let keys: Vec<PathBuf> = std::iter::once(from.clone()).chain(children(m, &from).cloned()).collect();
            for k in keys {
                let node = m.remove(&k).unwrap();
                let rest = k.strip_prefix(&from).unwrap();
                moved.push((if rest.as_os_str().is_empty() { to.clone() } else { to.join(rest) }, node));
            }
            if let Some(Node::Dir(_)) = m.get(&to) {
                let gone: Vec<PathBuf> = children(m, &to).cloned().collect();
                for k in gone { m.remove(&k); }
            }
            for (k, n) in moved { m.insert(k, n); }
            // Lazy files go along, still fetched from where they were (`lazy_url`: the copy
            // elsewhere is told to take them from there, and then they are fetched from here).
            let mut lazy = LAZY.lock().unwrap();
            let keys: Vec<PathBuf> = lazy.keys().filter(|k| k.starts_with(&from)).cloned().collect();
            for k in keys {
                let rest = k.strip_prefix(&from).unwrap();
                let at = if rest.as_os_str().is_empty() { to.clone() } else { to.join(rest) };
                let url = match lazy.remove(&k).unwrap() { Lazy::Remote(u) | Lazy::Loading(u) => u };
                lazy.insert(at, Lazy::Remote(url));
            }
            drop(lazy);
            note(&from);
            note(&to);
            Ok(())
        })
    }
    pub fn copy<P: AsRef<Path>, Q: AsRef<Path>>(from: P, to: Q) -> io::Result<u64> {
        // A file not fetched yet: the copy is one too, from the same place (nothing read here).
        let (f, t) = (norm(from.as_ref()), norm(to.as_ref()));
        if !with(|m| m.contains_key(&f)) && let Some(url) = lazy_url(&f) {
            with(|m| { if !parent_is_dir(m, &t) { return Err(not_found(&t)) } m.remove(&t); Ok(()) })?;
            LAZY.lock().unwrap().insert(t.clone(), Lazy::Remote(url));
            note(&t);
            return Ok(0)
        }
        let data = read(from)?;
        let n = data.len() as u64;
        write(to, data)?;
        Ok(n)
    }
    pub fn hard_link<P: AsRef<Path>, Q: AsRef<Path>>(from: P, to: Q) -> io::Result<()> { copy(from, to).map(|_| ()) }
    pub fn set_permissions<P: AsRef<Path>>(p: P, _: Permissions) -> io::Result<()> { metadata(p).map(|_| ()) }

    pub struct DirEntry { path: PathBuf, kind: FileType }
    impl DirEntry {
        pub fn path(&self) -> PathBuf { self.path.clone() }
        pub fn file_name(&self) -> OsString { self.path.file_name().unwrap_or_default().to_owned() }
        pub fn file_type(&self) -> io::Result<FileType> { Ok(self.kind) }
        pub fn metadata(&self) -> io::Result<Metadata> { metadata(&self.path) }
    }
    pub struct ReadDir(std::vec::IntoIter<DirEntry>);
    impl Iterator for ReadDir {
        type Item = io::Result<DirEntry>;
        fn next(&mut self) -> Option<Self::Item> { self.0.next().map(Ok) }
    }
    pub fn read_dir<P: AsRef<Path>>(p: P) -> io::Result<ReadDir> {
        let p = norm(p.as_ref());
        with(|m| {
            if !matches!(m.get(&p), Some(Node::Dir(_))) { return Err(not_found(&p)) }
            let depth = p.components().count() + 1;
            let list = children(m, &p).filter(|k| k.components().count() == depth)
                .map(|k| DirEntry { path: k.clone(), kind: FileType { dir: matches!(m.get(k), Some(Node::Dir(_))) } })
                .collect::<Vec<_>>();
            Ok(ReadDir(list.into_iter()))
        })
    }

    #[derive(Clone, Debug, Default)]
    pub struct OpenOptions { read: bool, write: bool, append: bool, truncate: bool, create: bool, create_new: bool }
    impl OpenOptions {
        pub fn new() -> Self { Self::default() }
        pub fn read(&mut self, v: bool) -> &mut Self { self.read = v; self }
        pub fn write(&mut self, v: bool) -> &mut Self { self.write = v; self }
        pub fn append(&mut self, v: bool) -> &mut Self { self.append = v; self }
        pub fn truncate(&mut self, v: bool) -> &mut Self { self.truncate = v; self }
        pub fn create(&mut self, v: bool) -> &mut Self { self.create = v; self }
        pub fn create_new(&mut self, v: bool) -> &mut Self { self.create_new = v; self }
        pub fn open<P: AsRef<Path>>(&self, p: P) -> io::Result<File> {
            let p = norm(p.as_ref());
            // A backed file opened: held from now on (it may be written to).
            if let Some((key, at)) = with(|m| match m.get(&p) { Some(Node::Backed { key, at, .. }) => Some((key.clone(), *at)), _ => None }) {
                let bytes = if self.truncate { Vec::new() } else { load(&key)? };
                with(|m| { if matches!(m.get(&p), Some(Node::Backed { .. })) { m.insert(p.clone(), Node::File(Arc::new(Mutex::new(bytes)), at)); } });
            }
            let data = with(|m| -> io::Result<Arc<Mutex<Vec<u8>>>> {
                match m.get(&p) {
                    Some(Node::File(d, _)) => {
                        if self.create_new { return Err(io::Error::new(io::ErrorKind::AlreadyExists, "exists")) }
                        if self.truncate { d.lock().unwrap().clear() }
                        Ok(d.clone())
                    }
                    Some(Node::Dir(_)) => Err(io::Error::new(io::ErrorKind::IsADirectory, "is a directory")),
                    Some(Node::Backed { .. }) => Err(io::Error::other("changed while opening")),
                    None if (self.create || self.create_new) && parent_is_dir(m, &p) => {
                        let d = Arc::new(Mutex::new(Vec::new()));
                        m.insert(p.clone(), Node::File(d.clone(), SystemTime::now()));
                        Ok(d)
                    }
                    None => Err(not_found(&p)),
                }
            })?;
            let pos = if self.append { data.lock().unwrap().len() as u64 } else { 0 };
            let writes = self.write || self.append || self.truncate || self.create || self.create_new;
            if writes { note(&p) }
            // A truncated file is written out even if nothing more is.
            Ok(File { data, pos, append: self.append, path: writes.then(|| p.clone()), dirty: std::cell::Cell::new(self.truncate && self.write), at: p })
        }
    }

    /// `path`: set when opened to write, noted again when dropped (what was written by then).
    /// In an agent's panel a file written to goes to the backend when synced or dropped.
    pub struct File { data: Arc<Mutex<Vec<u8>>>, pos: u64, append: bool, path: Option<PathBuf>, dirty: std::cell::Cell<bool>, at: PathBuf }
    impl File {
        fn flush_back(&self) -> io::Result<()> {
            if !self.dirty.take() { return Ok(()) }
            let Some(b) = backend_for(&self.at) else { return Ok(()) };
            let bytes = self.data.lock().unwrap().clone();
            (b.put)(&self.at, &bytes)
        }
    }
    impl Drop for File { fn drop(&mut self) { let _ = self.flush_back(); if let Some(p) = &self.path { note(p) } } }
    impl File {
        pub fn open<P: AsRef<Path>>(p: P) -> io::Result<File> { OpenOptions::new().read(true).open(p) }
        pub fn create<P: AsRef<Path>>(p: P) -> io::Result<File> { OpenOptions::new().write(true).create(true).truncate(true).open(p) }
        pub fn options() -> OpenOptions { OpenOptions::new() }
        /// The backend's lock, for a lock file it covers.
        pub fn lock(&self) -> io::Result<()> { match backend_for(&self.at) { Some(b) => (b.lock)(&self.at), None => Ok(()) } }
        pub fn lock_shared(&self) -> io::Result<()> { self.lock() }
        pub fn try_lock(&self) -> Result<(), std::fs::TryLockError> { self.lock().map_err(std::fs::TryLockError::Error) }
        pub fn unlock(&self) -> io::Result<()> { if let Some(b) = backend_for(&self.at) { (b.unlock)(&self.at) } Ok(()) }
        pub fn sync_all(&self) -> io::Result<()> { self.flush_back() }
        pub fn sync_data(&self) -> io::Result<()> { self.flush_back() }
        pub fn set_len(&self, n: u64) -> io::Result<()> { self.data.lock().unwrap().resize(n as usize, 0); self.dirty.set(true); Ok(()) }
        pub fn metadata(&self) -> io::Result<Metadata> {
            Ok(Metadata { kind: FileType { dir: false }, len: self.data.lock().unwrap().len() as u64, modified: SystemTime::now() })
        }
    }
    impl Read for File {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let d = self.data.lock().unwrap();
            let start = (self.pos as usize).min(d.len());
            let n = buf.len().min(d.len() - start);
            buf[..n].copy_from_slice(&d[start..start + n]);
            self.pos += n as u64;
            Ok(n)
        }
    }
    impl Write for File {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut d = self.data.lock().unwrap();
            if self.append { self.pos = d.len() as u64 }
            let start = self.pos as usize;
            if d.len() < start + buf.len() { d.resize(start + buf.len(), 0) }
            d[start..start + buf.len()].copy_from_slice(buf);
            self.pos += buf.len() as u64;
            self.dirty.set(true);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> { Ok(()) }
    }
    impl Seek for File {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            let len = self.data.lock().unwrap().len() as i64;
            let at = match to { SeekFrom::Start(n) => n as i64, SeekFrom::End(n) => len + n, SeekFrom::Current(n) => self.pos as i64 + n };
            if at < 0 { return Err(io::Error::new(io::ErrorKind::InvalidInput, "seek before start")) }
            self.pos = at as u64;
            Ok(self.pos)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        // The web's paths use `/`; joined on Windows here they come with `\`.
        fn loader(key: &Path) -> Option<Vec<u8>> { key.starts_with("/opfs-test").then(|| key.to_string_lossy().replace('\\', "/").into_bytes()) }

        /// A lazy fetch that failed settles (the picture is missing, not loading), a late answer doesn't
        /// overwrite a file written meanwhile, and one for an entry fetched from elsewhere since is ignored.
        #[test]
        fn lazy_fetches_settle() {
            let r = Path::new("/lazy-settle-test");
            create_dir_all(r).unwrap();
            let (gone, ok, mine) = (r.join("gone.png"), r.join("ok.png"), r.join("mine.png"));
            for (p, u) in [(&gone, "u/gone"), (&ok, "u/ok"), (&mine, "u/mine")] { add_lazy(p, u.into()) }
            assert!(pending(&gone) && pending(&ok) && pending(&mine));
            assert!(!finish_lazy(&ok, "u/elsewhere", Some(b"x".to_vec())) && pending(&ok));
            assert!(finish_lazy(&gone, "u/gone", None) && !pending(&gone) && metadata(&gone).is_err());
            assert!(finish_lazy(&ok, "u/ok", Some(b"ok".to_vec())) && read(&ok).unwrap() == b"ok");
            write(&mine, b"mine").unwrap();
            assert!(!finish_lazy(&mine, "u/mine", Some(b"late".to_vec())) && read(&mine).unwrap() == b"mine");
        }

        /// The web client's two kinds of files not held: backed (the worker's, read through the
        /// loader) and lazy (the page's, fetched when shown), through the moves the page makes.
        #[test]
        fn backed_and_lazy_files_move_without_being_read() {
            set_loader(loader);
            let r = Path::new("/opfs-test");
            create_dir_all(r.join("a/.assets")).unwrap();
            // Backed: its size and time without reading, its bytes from the loader each time.
            seed_backed(&r.join("a/.assets/p.png"), &r.join("a/.assets/p.png"), 20, 1_700_000_000_000);
            let m = metadata(r.join("a/.assets/p.png")).unwrap();
            assert_eq!((m.len(), m.modified().unwrap()), (20, web_time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000)));
            assert_eq!(read(r.join("a/.assets/p.png")).unwrap(), b"/opfs-test/a/.assets/p.png");
            // its head, through the loader when there is no head loader, left backed
            assert_eq!(read_head(r.join("a/.assets/p.png"), 5).unwrap(), b"/opfs");
            assert!(backing_key(&r.join("a/.assets/p.png")).is_some());
            // Moved: still read from where it was kept, until kept here (`evict` with its length).
            rename(r.join("a/.assets/p.png"), r.join("a/.assets/q.png")).unwrap();
            assert_eq!(read(r.join("a/.assets/q.png")).unwrap(), b"/opfs-test/a/.assets/p.png");
            assert!(!evict(&r.join("a/.assets/q.png"), 3));
            assert!(evict(&r.join("a/.assets/q.png"), 20));
            assert_eq!(read(r.join("a/.assets/q.png")).unwrap(), b"/opfs-test/a/.assets/q.png");
            // Written: held, then let go of once kept; open for writing: held again.
            write(r.join("a/n.bin"), b"12345").unwrap();
            assert!(evict(&r.join("a/n.bin"), 5));
            assert_eq!(read(r.join("a/n.bin")).unwrap(), b"/opfs-test/a/n.bin");
            { let mut f = OpenOptions::new().append(true).open(r.join("a/n.bin")).unwrap(); f.write_all(b"!").unwrap(); }
            assert_eq!(read(r.join("a/n.bin")).unwrap(), b"/opfs-test/a/n.bin!");
            assert!(!evict(&r.join("a/n.bin"), 5));
            // Lazy: copied and moved without the bytes, each still fetched from where it is now.
            journal(true);
            add_lazy(&r.join("a/.assets/l.png"), "/opfs-test/a/.assets/l.png".into());
            assert!(!exists(r.join("a/.assets/l.png")).unwrap() && lazy(&r.join("a/.assets/l.png")));
            create_dir_all(r.join("b/.assets")).unwrap();
            copy(r.join("a/.assets/l.png"), r.join("b/.assets/l.png")).unwrap();
            assert_eq!(lazy_url(&r.join("b/.assets/l.png")).as_deref(), Some("/opfs-test/a/.assets/l.png"));
            rename(r.join("a"), r.join("c")).unwrap();
            assert_eq!(lazy_url(&r.join("c/.assets/l.png")).as_deref(), Some("/opfs-test/a/.assets/l.png"));
            assert_eq!(lazy_under(&r.join("c")), vec![r.join("c/.assets/l.png")]);
            rename(r.join("c/.assets/l.png"), r.join("c/.assets/m.png")).unwrap();
            assert_eq!(lazy_url(&r.join("c/.assets/m.png")).as_deref(), Some("/opfs-test/a/.assets/l.png"));
            // Removed before it was fetched: gone, and noted (the copy elsewhere removes it too).
            take_journal();
            remove_file(r.join("b/.assets/l.png")).unwrap();
            assert!(!lazy(&r.join("b/.assets/l.png")));
            assert_eq!(take_journal(), vec![r.join("b/.assets/l.png")]);
            // Fetched while loading: still where it is fetched from.
            assert!(pending(&r.join("c/.assets/m.png")));
            assert_eq!(lazy_url(&r.join("c/.assets/m.png")).as_deref(), Some("/opfs-test/a/.assets/l.png"));
            journal(false);
            remove_dir_all(r).unwrap();
        }
    }
}

/// A canonical path in its ordinary form: Windows' are `\\?\C:\…`.
pub fn plain(path: std::path::PathBuf) -> std::path::PathBuf {
    match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")).filter(|p| !p.starts_with("UNC\\")) { Some(p) => std::path::PathBuf::from(p), None => path }
}
