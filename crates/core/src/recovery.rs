//! Recovery copies (docs/design/obsidian-vault.md, 3.1): a text about to be replaced, or given up, that
//! nothing else would have, as a file of its own in this computer's data: never in the library.
//! `<app data>/quiet-md/recovery/<folder key>/copies/<milliseconds>-<file name>`.
//! Also what a save that never finished left beside a file ([`leftover`]).

use crate::vfs::PathExt as _;
use anyhow::Result;
use std::path::{Path, PathBuf};

/// A copy of the same text made this lately isn't made again.
const LATELY_MS: u64 = 24 * 3_600_000;

/// What this computer keeps to recover of the library at `root`, whose key is `key`.
pub(crate) fn dir(root: &Path, key: &str) -> PathBuf { crate::app_dirs::kept_about(root).join("recovery").join(key) }

/// Where its copies are.
pub fn copies(root: &Path, key: &str) -> PathBuf { dir(root, key).join("copies") }

/// [`copies`] of folder `key` in the app's data `data`, for cloud sync, which knows it by that.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn copies_in(data: &Path, key: &str) -> PathBuf { data.join("recovery").join(key).join("copies") }

/// The end of `name`, with its extension: one as long as a disk takes has no room for the time before it.
fn ending(name: &str) -> &str {
    let mut cut = name.len().saturating_sub(150);
    while !name.is_char_boundary(cut) { cut += 1; }
    &name[cut..]
}

/// `bytes`, what the file named `name` held or was to hold, as a copy of its own in `dir` ([`copies`]).
pub(crate) fn keep(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf> {
    crate::vfs::create_dir_all(dir)?;
    let name = ending(name);
    let to = (crate::time::now_ms()..).map(|t| dir.join(format!("{t}-{name}"))).find(|p| p.fs_symlink_metadata().is_err()).expect("a free time");
    crate::disk::write_atomic(&to, bytes)?;
    Ok(to)
}

/// [`keep`], or the copy made of the very same lately (one text replaced is come upon from more than one place);
/// whether it is a new one.
pub(crate) fn keep_once(dir: &Path, name: &str, bytes: &[u8]) -> Result<(PathBuf, bool)> {
    let since = crate::time::now_ms().saturating_sub(LATELY_MS);
    let of = |p: &Path| p.file_name()?.to_str()?.split_once('-').filter(|(_, n)| *n == ending(name))?.0.parse::<u64>().ok().filter(|t| *t >= since);
    let mut same: Vec<_> = crate::vfs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| Some((of(&e.path())?, e.path()))).collect();
    same.sort();
    if let Some((_, p)) = same.into_iter().rev().find(|(_, p)| crate::vfs::metadata(p).is_ok_and(|m| m.len() == bytes.len() as u64) && crate::vfs::read(p).is_ok_and(|b| b == bytes)) { return Ok((p, false)) }
    Ok((keep(dir, name, bytes)?, true))
}

/// The oldest copies in `dir` gone until the rest take no more than `max` bytes; the `newest` stay, however big.
pub(crate) fn trim(dir: &Path, max: u64, newest: usize) {
    let at = |p: &Path| p.file_name()?.to_str()?.split_once('-')?.0.parse::<u64>().ok();
    let mut all: Vec<(u64, PathBuf, u64)> = crate::vfs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| Some((at(&e.path())?, e.path(), e.metadata().ok()?.len()))).collect();
    all.sort_by(|a, b| b.cmp(a));
    let mut size = 0u64;
    for (i, (_, p, n)) in all.into_iter().enumerate() {
        size += n;
        if i >= newest && size > max { let _ = crate::vfs::remove_file(p); }
    }
}

/// The file `name` was written for, when it is one a write of Quiet's left beside it (`disk::write_over`,
/// `write_atomic`): `<file name>.<uuid>.tmp`, the uuid just as it writes one. None for any other name.
pub(crate) fn leftover(name: &str) -> Option<&str> {
    let (of, id) = name.strip_suffix(".tmp")?.rsplit_once('.')?;
    let ours = uuid::Uuid::try_parse(id).is_ok_and(|u| u.get_version_num() == 4 && u.hyphenated().to_string() == id);
    (ours && !of.is_empty()).then_some(of)
}
