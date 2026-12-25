//! Conflict records (cloud-sync.md §6.5): where cloud sync puts "theirs"
//! when both devices changed the same blocks, instead of the conflict copy
//! GitHub sync writes next to the file. A record lives only on the device
//! that found the conflict, in the app's data (never in the folder, so it is
//! never synced); the editor shows a bar over each region it names and
//! [`apply`]s the person's pick, then the record goes.
//!
//! `<app data>/roots/<folder key>/conflicts/<path id>/<time>.json`, the path
//! id being a hash of the file's path in the folder.

use super::super::{Error, Result};
pub use crate::conflict_record::{Conflict, Pick, Region, apply, dir, from_found, settled};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The ids this device goes by in `app_data`: one per service it signed in to (`local::Config`), and
/// the one its metadata goes by (`meta::device`, `device.json`), which is all a browser's page has.
fn own_ids(app_data: &Path) -> Vec<String> {
    #[derive(Deserialize)]
    struct Config { #[serde(default, alias = "id")] device_id: String }
    let read = |p: PathBuf| serde_json::from_slice::<Config>(&crate::vfs::read(p).ok()?).ok();
    crate::vfs::read_dir(app_data.join("cloud")).into_iter().flatten().flatten().filter_map(|e| read(e.path().join("config.json")))
        .chain(read(app_data.join("device.json")))
        .map(|c| c.device_id).filter(|id| !id.is_empty()).collect()
}

/// Whether a record was never anything to decide, and goes as it is found:
/// - a file that now comes together on its own (`engine::merges_itself`: the library's marker,
///   which a web or desktop copy opened mid-download gave an id of its own);
/// - this device against itself (a push whose answer was lost, pulled back as another's by
///   builds before `engine::State::sending`), or this device's own metadata, which only it writes;
/// - another app on this computer (its name: a preview beside the installed app), whose edits and
///   this one's are one person's one after the other, the later's kept (`engine::Options::other`;
///   records made before 0.2.6 said otherwise). The file has this one's. Not a record `unkept`: the
///   other's version has nowhere else to be here.
fn moot(c: &Conflict, own: &[String]) -> bool {
    let own_meta = |id: &String| c.path.strip_prefix(".quiet/meta/").and_then(|r| r.strip_prefix(id.as_str())).is_some_and(|r| r.starts_with('/') || r == ".json")
        || c.path.strip_prefix(".quiet/comments/").and_then(|r| r.strip_prefix(id.as_str())).is_some_and(|r| r.starts_with('/'));
    crate::remote::engine::merges_itself(&c.path) || own.contains(&c.theirs_device_id) || own.iter().any(own_meta)
        || (!c.outside && !c.unkept && same_computer(&c.theirs_device, &crate::device::device().label(), cfg!(target_family = "wasm")))
}

/// Whether a device named `theirs` is another app on this computer, named `ours`, by name. Never in a
/// browser: its name is the browser's and the system's (`Chrome on macOS`), the same on every Mac with
/// Chrome, and two browsers of one account are two devices (SY-006 in a real browser, 12-17).
pub fn same_computer(theirs: &str, ours: &str, browser: bool) -> bool { !browser && !theirs.is_empty() && theirs == ours }

fn read_dir_records(d: &Path, own: &[String]) -> Vec<(PathBuf, Conflict)> {
    crate::vfs::read_dir(d).into_iter().flatten().flatten()
        .filter_map(|e| { let p = e.path(); let c: Conflict = serde_json::from_slice(&crate::vfs::read(&p).ok()?).ok()?; Some((p, c)) })
        .filter(|(p, c)| !moot(c, own) || resolve(p).is_err())
        .collect()
}

/// A file's records, oldest first.
pub fn load(app_data: &Path, root_key: &str, path: &str) -> Vec<(PathBuf, Conflict)> {
    let mut out = read_dir_records(&dir(app_data, root_key).join(path_id(path)), &own_ids(app_data));
    out.retain(|(_, c)| c.path == path);
    out.sort_by_key(|(_, c)| c.time);
    out
}

/// Every record of a top-level folder, oldest first.
pub fn all(app_data: &Path, root_key: &str) -> Vec<(PathBuf, Conflict)> {
    let own = own_ids(app_data);
    let mut out: Vec<_> = crate::vfs::read_dir(dir(app_data, root_key)).into_iter().flatten().flatten().flat_map(|e| read_dir_records(&e.path(), &own)).collect();
    out.sort_by_key(|(_, c)| c.time);
    out
}

/// How many records a top-level folder has, for its status.
pub fn count(app_data: &Path, root_key: &str) -> usize { all(app_data, root_key).len() }

/// A file was renamed: its records follow.
pub fn rename(app_data: &Path, root_key: &str, from: &str, to: &str) -> Result<()> {
    for (f, mut c) in load(app_data, root_key, from) { c.path = to.into(); save(app_data, root_key, &c)?; resolve(&f)? }
    Ok(())
}

/// The record is done with.
pub fn resolve(file: &Path) -> Result<()> {
    match crate::vfs::remove_file(file) {
        Ok(()) => { if let Some(d) = file.parent() { let _ = crate::vfs::remove_dir(d); } Ok(()) }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::Local(format!("{}: {e}", file.display()))),
    }
}

// ------------------------------------------------------------ the list

/// One record as 设置 › 同步 › 待确认的改动 and `quiet sync conflicts` list it: the file it is about
/// now (followed when it moved), who changed it, and whether the file is still there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub record: PathBuf,
    pub path: String,
    pub device: String,
    pub time: u64,
    /// How many places it names (a pick settles them all); 1 for a whole file.
    pub places: usize,
    pub reverse: bool,
    pub outside: bool,
    /// The file is no longer at `path` and wasn't found elsewhere in the folder (deleted, or moved
    /// to a name of its own): only their version can come back, or the record go.
    pub gone: bool,
}

/// Every record of a top-level folder at `root`, oldest first, each on its file as it is now. A
/// record whose file is gone follows it when the folder has exactly one file of the same name
/// elsewhere (moved outside Quiet, which would have [`rename`]d it); otherwise it says `gone`.
pub fn pending(app_data: &Path, root_key: &str, root: &Path) -> Vec<Pending> {
    use crate::remote::engine::{Dir, Folder};
    let folder = Dir(root.to_path_buf());
    let mut files: Option<Vec<String>> = None;
    all(app_data, root_key).into_iter().map(|(mut record, c)| {
        let mut path = c.path.clone();
        let mut gone = !folder.exists(&path);
        if gone {
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            let files = files.get_or_insert_with(|| folder.list().map(|l| l.into_iter().map(|f| f.path).collect()).unwrap_or_default());
            let same: Vec<&String> = files.iter().filter(|f| !f.starts_with(".quiet/") && f.rsplit('/').next() == Some(name.as_str())).collect();
            if let [to] = same[..] {
                let moved = Conflict { path: to.clone(), ..c.clone() };
                if let Ok(p) = save(app_data, root_key, &moved) { let _ = resolve(&record); record = p; path = to.clone(); gone = false; }
            }
        }
        Pending { record, path, device: c.theirs_device.clone(), time: c.time, places: c.regions.len().max(1), reverse: c.reverse, outside: c.outside, gone }
    }).collect()
}

/// What a pick did ([`settle`]).
#[derive(Debug, Default)]
pub struct Settled {
    /// What the file holds now, when the pick changed it.
    pub written: Option<Vec<u8>>,
    /// The recovery copy of what it held before.
    pub copy: Option<PathBuf>,
}

/// A pick on `record` (a page's bar, the list's buttons, `quiet sync resolve`): applied to the file
/// in the top-level folder at `root`, then the record goes. With the file gone, Theirs and Both bring their
/// version back and Mine lets the record go. What the pick takes away, the file's text or the
/// record's, is a recovery copy first (`crate::recovery`). An error (the file changed as it was
/// written, it can't be read, no copy could be made) changes nothing, and the record stays.
pub fn settle(root: &Path, record: &Path, pick: Pick) -> Result<Settled> {
    use crate::vfs::PathExt as _;
    let at = |e: &dyn std::fmt::Display| Error::Local(format!("{}: {e}", record.display()));
    let bytes = crate::vfs::read(record).map_err(|e| at(&e))?;
    let c: Conflict = serde_json::from_slice(&bytes).map_err(|e| at(&e))?;
    // `<data>/roots/<key>/conflicts/<path id>/<time>.json`
    let (Some(key), Some(data)) = (record.ancestors().nth(3).and_then(|p| p.file_name()).and_then(|k| k.to_str()), record.ancestors().nth(5)) else { return Err(at(&"not a conflict record")) };
    // (a 本机文件's path is its own)
    let own = Path::new(&c.path);
    let (dir, name) = if own.fs_is_absolute() { (own.parent().map(Path::to_path_buf).unwrap_or_default(), own.file_name().unwrap_or_default().to_string_lossy().into_owned()) } else { (root.to_path_buf(), c.path.clone()) };
    let file = crate::library_paths::place(&dir, &name);
    if crate::disk::placeholder_only(&file) { return Err(Error::Local(crate::disk::not_written(&file).to_string())) }
    let current = match crate::vfs::read(&file) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        // there and not to be read for the moment (locked, not downloaded): nothing is written
        Err(e) => return Err(Error::Local(format!("{}: {e}", file.display()))),
    };
    let new = match &current { Some(b) => apply(b, &c, pick), None => (pick != Pick::Mine).then(|| c.theirs.clone()) }.filter(|n| current.as_ref() != Some(n));
    let keep = |b: &[u8]| crate::recovery::keep_once(&crate::recovery::copies(root, key), name.rsplit('/').next().unwrap_or(&name), b).map(|(p, _)| p).map_err(|e| Error::Local(e.to_string()));
    let mut done = Settled::default();
    match (&new, &current) {
        (Some(_), Some(had)) => done.copy = Some(keep(had)?),
        // the record is all that has theirs, and goes
        (None, had) if had.as_ref() != Some(&c.theirs) => { keep(&c.theirs)?; }
        _ => {}
    }
    if let Some(new) = new {
        let swapped = crate::library_files::write_over(&dir, &name, &new, current.as_deref()).map_err(|e| Error::Local(e.to_string()))?;
        // written by another program at the very moment: a record of its own
        if let Some(late) = swapped.late.as_deref().filter(|l| *l != new.as_slice()) {
            save(data, key, &Conflict { outside: true, ..from_found(&c.path, &new, late, &[], "另一个程序", crate::time::now_ms()) })?;
        }
        swapped.forget();
        done.written = Some(new);
    }
    resolve(record)?;
    Ok(done)
}

/// Writes a record; returns its file.
pub fn save(app_data: &Path, root_key: &str, c: &Conflict) -> Result<PathBuf> { crate::conflict_record::save(app_data, root_key, c).map_err(Error::Local) }

fn path_id(path: &str) -> String { crate::conflict_record::path_id(path) }
