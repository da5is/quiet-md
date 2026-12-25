//! What this process wrote into each watched folder (a library's top folder), as `vfs` reports it:
//! the writes, renames and removals since `writers` last took them (`take`), sync's own left out
//! (`unrecorded`). The foundation of `writers` (who wrote each file), kept here so that `vfs` and
//! the 数据表 engine report down, not up to the store.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op { Write(PathBuf), Remove(PathBuf), Rename(PathBuf, PathBuf) }

struct Root { dir: PathBuf, library: String, pending: Vec<Op> }

static ON: AtomicBool = AtomicBool::new(false);
static ROOTS: Mutex<Vec<Root>> = Mutex::new(Vec::new());

thread_local! { static QUIET: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }; }

/// `dir`'s writes are noted from now on, as library `library`'s.
pub fn watch(dir: &Path, library: &str) {
    if library.is_empty() { return }
    let mut roots = ROOTS.lock().unwrap();
    if let Some(r) = roots.iter_mut().find(|r| r.dir == dir) { r.library = library.to_string(); return }
    roots.push(Root { dir: dir.to_path_buf(), library: library.to_string(), pending: vec![] });
    ON.store(true, Ordering::Relaxed);
}

pub fn watching(dir: &Path) -> bool { on() && ROOTS.lock().unwrap().iter().any(|r| r.dir == dir) }

/// Whether any folder is watched.
pub fn on() -> bool { ON.load(Ordering::Relaxed) }

/// Run `f` without noting its writes (sync taking in another device's changes).
pub fn unrecorded<R>(f: impl FnOnce() -> R) -> R {
    QUIET.with(|q| q.set(q.get() + 1));
    struct Back;
    impl Drop for Back { fn drop(&mut self) { QUIET.with(|q| q.set(q.get().saturating_sub(1))) } }
    let _back = Back;
    f()
}

/// From `vfs` (and the 数据表 engine's SQLite): a write that succeeded.
pub fn saw(op: Op) {
    if !on() || QUIET.with(|q| q.get()) > 0 { return }
    let mut roots = ROOTS.lock().unwrap();
    let path = match &op { Op::Write(p) | Op::Remove(p) => p, Op::Rename(a, b) => if roots.iter().any(|r| a.starts_with(&r.dir)) { a } else { b } };
    if let Some(r) = roots.iter_mut().find(|r| path.starts_with(&r.dir)) { r.pending.push(op) }
}

/// What `dir` saw since last asked: its library and its writes; None when it isn't watched or saw nothing.
pub fn take(dir: &Path) -> Option<(String, Vec<Op>)> {
    let mut roots = ROOTS.lock().unwrap();
    let r = roots.iter_mut().find(|r| r.dir == dir)?;
    if r.pending.is_empty() { return None }
    Some((r.library.clone(), std::mem::take(&mut r.pending)))
}

/// `dir` is no longer watched (a test's folder, gone).
#[cfg(test)]
pub fn forget(dir: &Path) { ROOTS.lock().unwrap().retain(|r| r.dir != dir); }
