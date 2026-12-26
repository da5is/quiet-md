//! One sync of a folder with a remote branch (docs/design/sync.md §2.1, §2.3):
//! pull what the remote changed, merge where both sides changed a file, push
//! one commit whose parent is the remote's head. Nothing piles up here: an
//! offline device keeps its edits on disk and the next sync pushes them all.
//!
//! The base of a three-way merge is the file as it was at the last synced
//! commit, which the remote still has: its blob, by the id kept in [`State`]
//! (and cached next to it). So the base never depends on a snapshot this
//! device had to take, and a device that lost its cache just fetches it.
//!
//! Only the files Quiet manages are synced ([`synced`], D10); the rest of
//! the remote's tree is carried along untouched by each commit.

use super::{Error, Result, Sha, SyncRemote, blob_sha, safe_path};
use crate::merge_file::{FileMerge, Kind, merge_file};
pub use crate::library_files::{FOLDER_MARK, Local, marked_folder, placeholder, synced};
use crate::library_files::is_document;
use crate::library_paths::place;
use crate::vfs::{self, PathExt};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// GitHub refuses files past this (2.5): not uploaded, listed as unsyncable.
pub const TOO_LARGE: u64 = 100 * 1024 * 1024;
/// GitHub warns past this: listed so the interface can say so.
pub const LARGE: u64 = 50 * 1024 * 1024;
/// A first download's batches: files up to `BATCH_SMALL` come together, up to
/// `BATCH_BYTES` and `BATCH_COUNT` a request (and that much in memory); larger ones alone, in pieces.
pub const BATCH_SMALL: u64 = 8 << 20;
// The cloud fetches a batch in several requests side by side (`client::PARALLEL`), up to 32
// files and about 4 MB each: on a slow link (a phone at 50 KB/s) each still comes inside a
// request's time, and a batch cut short costs 16 MB, not the 64 MB that 0.2.1's phones fetched
// again and again and never got (stuck at 9%). A computer takes eight at once (32 MB in memory
// at most); a phone four; a browser six, where a batch is also one step of the page's sync and
// its pictures show once it is written: 12 MB (24 MB held a pictures library's first picture back ~25 s).
#[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
pub const BATCH_BYTES: u64 = 32 << 20;
#[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
pub const BATCH_COUNT: usize = 8 * 32;
#[cfg(any(target_os = "ios", target_os = "android"))]
pub const BATCH_BYTES: u64 = 16 << 20;
#[cfg(any(target_os = "ios", target_os = "android"))]
pub const BATCH_COUNT: usize = 200;
#[cfg(target_family = "wasm")]
pub const BATCH_BYTES: u64 = 12 << 20;
#[cfg(target_family = "wasm")]
pub const BATCH_COUNT: usize = 6 * 32;

// ------------------------------------------------------------ what is synced





/// Where `path` comes in a first download (`round`'s order, which the browser's fetching ahead
/// follows): the library's own records first, then pages and tables, pictures and attachments
/// ([`attachment`], in batches of their own) last, empty folders' marks after everything.
pub fn take_order(path: &str) -> (bool, bool, bool) { (marked_folder(path).is_some(), !path.starts_with(".quiet/"), attachment(path)) }



/// Quiet's own bookkeeping, there as soon as a device opens a library: its marker and the
/// devices' metadata (not the trash, nor themes: someone put those there).
fn own_only(path: &str) -> bool { path == FORMAT_FILE || path.starts_with(".quiet/meta/") }

/// The library's marker: its layout version and its id, one library-wide value each; the one file
/// of `.quiet/` every device has.
pub const FORMAT_FILE: &str = ".quiet/format.json";

/// Whether two sides' `path` come together on their own, never as a conflict: the marker
/// ([`merge_format`]). Records of one from builds before that are dropped (`conflict`).
pub fn merges_itself(path: &str) -> bool { path == FORMAT_FILE }

/// The marker both sides changed: always the library's id (a folder Quiet opened while it was
/// still coming down wrote one of its own, with a new id, and that is no reason to rewrite the
/// library's), with the newer layout of the two (a folder joining on its first sync may be laid
/// out newer than the library; its files are). Anything unreadable: the library's.
fn merge_format(ours: &[u8], theirs: &[u8]) -> Vec<u8> {
    use serde_json::Value;
    let (Ok(Value::Object(o)), Ok(Value::Object(mut t))) = (serde_json::from_slice::<Value>(ours), serde_json::from_slice::<Value>(theirs)) else { return theirs.to_vec() };
    let format = |m: &serde_json::Map<String, Value>| m.get("format").and_then(Value::as_u64).unwrap_or(0);
    if format(&o) <= format(&t) { return theirs.to_vec() }
    t.insert("format".into(), format(&o).into());
    if t.get("id").and_then(Value::as_str).is_none_or(str::is_empty) && let Some(id) = o.get("id") { t.insert("id".into(), id.clone()); }
    serde_json::to_vec_pretty(&Value::Object(t)).unwrap_or_else(|_| theirs.to_vec())
}


/// A picture or attachment, in `.assets/` or wherever a page keeps it (an Obsidian vault's `attachments/`):
/// a first download brings them after the pages.
pub fn attachment(path: &str) -> bool { path.starts_with(".assets/") || crate::shown::is_attachment(path.rsplit('/').next().unwrap_or(path)) }


/// The titles of the documents among `paths`, for a commit message
/// (`周报、提案 (MacBook)`): file names without extension, each once.
pub fn titles(paths: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for p in paths {
        let name = p.rsplit('/').next().unwrap_or(p);
        if p.split('/').any(|s| s.starts_with('.')) || !is_document(name) { continue }
        let title = name.rsplit_once('.').map_or(name, |(t, _)| t).to_string();
        if !out.contains(&title) { out.push(title) }
    }
    out
}

pub use crate::library_paths::{gitignore, quiet_gitignore};

// ------------------------------------------------------------ the local folder


/// The folder being synced, as sync sees it. Paths are relative, with `/`.
pub trait Folder {
    /// Every file that may be synced (it may list more; [`synced`] picks).
    fn list(&self) -> Result<Vec<Local>>;
    fn read(&self, path: &str) -> Result<Vec<u8>>;
    /// [`read`](Self::read), None when there is no such file. One that can't be read (locked, not downloaded, no
    /// permission) is an error: taken for none, it would be written over with nothing kept of it.
    fn read_if_there(&self, path: &str) -> Result<Option<Vec<u8>>>;
    /// Whole or not at all, making the folders it needs.
    fn write(&self, path: &str, bytes: &[u8]) -> Result<()>;
    /// [`write`](Self::write) over the file read as `was` (None: there was none), never over anything else: false when
    /// it isn't that any more, nothing written. `late` gets what another program wrote in the very moment, which the
    /// write replaced; its error is the write's. `batched`: one of a batch, not yet pushed to the disk, which
    /// [`settle`](Self::settle) does for the batch at once (a first download's).
    fn write_over(&self, path: &str, bytes: &[u8], was: Option<&[u8]>, batched: bool, late: &mut Late) -> Result<bool>;
    fn remove(&self, path: &str) -> Result<()>;
    fn exists(&self, path: &str) -> bool;
    /// Where it is on disk, if it is a folder there (`writers` names who wrote its files).
    fn root(&self) -> Option<&Path> { None }
    /// The files of a batch ([`write_over`](Self::write_over)) pushed to the disk together.
    fn settle(&self, _paths: &[String]) -> Result<()> { Ok(()) }
    /// The file or folder `from` spelled `to`, which the disk takes for the same name (`work` → `Work`), with all
    /// that is in it; only the last part differs. An error leaves it as it was ([`settle_spelling`] goes on without).
    fn respell(&self, from: &str, _to: &str) -> Result<()> { Err(Error::Local(format!("{from}: can't be respelled"))) }
    /// [`write_over`](Self::write_over) of contents that come in pieces: `fill` hands each to the
    /// writer it gets. A folder on disk writes them as they come (a large download).
    fn write_parts(&self, path: &str, fill: &mut Fill, was: Option<&[u8]>, late: &mut Late) -> Result<bool> {
        let mut all = vec![];
        fill(&mut |b| { all.extend_from_slice(b); Ok(()) })?;
        self.write_over(path, &all, was, false, late)
    }
}

/// Keeps what a write replaced unseen ([`Folder::write_over`]).
pub type Late<'a> = dyn FnMut(&[u8]) -> Result<()> + 'a;
/// Hands a file's contents, piece by piece, to what it gets ([`Folder::write_parts`]).
pub type Fill<'a> = dyn FnMut(&mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> + 'a;

/// A folder on disk. (The library's own writes go through `Store`; joining
/// that up is the next step.)
pub struct Dir(pub PathBuf);

fn local(path: &Path, e: std::io::Error) -> Error { Error::Local(format!("{}: {e}", path.display())) }


impl Folder for Dir {
    fn root(&self) -> Option<&Path> { Some(&self.0) }
    fn list(&self) -> Result<Vec<Local>> { crate::library_files::list(&self.0).map_err(Error::Local) }

    fn read(&self, path: &str) -> Result<Vec<u8>> {
        let p = place(&self.0, path);
        if let Some(d) = marked_folder(path) && !p.fs_exists() && self.0.join(d).fs_is_dir() { return Ok(vec![]) }
        vfs::read(&p).map_err(|e| local(&p, e))
    }

    fn read_if_there(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let p = place(&self.0, path);
        if let Some(d) = marked_folder(path) && !p.fs_exists() && self.0.join(d).fs_is_dir() { return Ok(Some(vec![])) }
        match vfs::read(&p) { Ok(b) => Ok(Some(b)), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None), Err(e) => Err(local(&p, e)) }
    }

    fn write(&self, path: &str, bytes: &[u8]) -> Result<()> { crate::library_files::write(&self.0, path, bytes, false).map_err(Error::Local) }

    /// `batched`: ordered before its rename (a power cut leaves no file or the whole one, never a torn
    /// one), without waiting for the drive: that is `settle`'s, once for the batch.
    fn write_over(&self, path: &str, bytes: &[u8], was: Option<&[u8]>, batched: bool, late: &mut Late) -> Result<bool> {
        if crate::library_files::make_folder(&self.0, path, bytes).map_err(Error::Local)? { return Ok(true) }
        crate::library_files::put_over(&self.0, path, &mut |w| w.write_all(bytes), was, batched, &mut |l| late(l).map_err(|e| e.to_string())).map_err(Error::Local)
    }

    /// The batch's folders' entries ordered, then one full sync, which takes the drive's cache with it.
    /// Windows and the web have no folder sync (a folder doesn't open as a file there): each file
    /// was synced whole before its rename, and that is as far as it goes.
    #[cfg(not(unix))]
    fn settle(&self, _paths: &[String]) -> Result<()> { Ok(()) }
    #[cfg(unix)]
    fn settle(&self, paths: &[String]) -> Result<()> {
        let dirs: BTreeSet<PathBuf> = paths.iter().filter_map(|p| place(&self.0, p).parent().map(Path::to_path_buf)).filter(|d| d.fs_is_dir()).collect();
        let sync = |d: &Path, flush| vfs::File::open(d).and_then(|f| crate::disk::sync_file(&f, flush)).map_err(|e| local(d, e));
        for d in &dirs { sync(d, crate::disk::Flush::Ordered)? }
        sync(&self.0, crate::disk::Flush::Full)
    }

    fn write_parts(&self, path: &str, fill: &mut Fill, was: Option<&[u8]>, late: &mut Late) -> Result<bool> {
        if marked_folder(path).is_some() {
            let mut all = vec![];
            fill(&mut |b| { all.extend_from_slice(b); Ok(()) })?;
            return self.write_over(path, &all, was, false, late)
        }
        // The remote's error (a piece that didn't come) stops the write and is the one returned.
        let mut failed = None;
        let r = crate::library_files::put_over(&self.0, path, &mut |w| {
            match fill(&mut |b| w.write_all(b).map_err(|e| Error::Local(format!("{path}: {e}")))) {
                Ok(()) => Ok(()),
                Err(e) => { failed = Some(e); Err(std::io::Error::other("stopped")) }
            }
        }, was, false, &mut |l| late(l).map_err(|e| e.to_string()));
        if let Some(e) = failed { return Err(e) }
        r.map_err(Error::Local)
    }

    fn remove(&self, path: &str) -> Result<()> { crate::library_files::remove(&self.0, path).map_err(Error::Local) }

    fn respell(&self, from: &str, to: &str) -> Result<()> { crate::library_files::respell(&self.0, from, to).map_err(Error::Local) }

    fn exists(&self, path: &str) -> bool {
        place(&self.0, path).fs_exists() || place(&self.0, &crate::library_files::stub_of(path)).fs_is_file() || marked_folder(path).is_some_and(|d| self.0.join(d).fs_is_dir())
    }
}

// ------------------------------------------------------------ what this device remembers

/// What this device knows of the remote (`github.json` in the folder the
/// caller gives, later `quiet-md/sync/<root key>/`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// `owner/name`, for the caller; sync doesn't read it.
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub branch: String,
    /// The last commit this folder was synced with; None before the first sync.
    #[serde(default)]
    pub commit: Option<Sha>,
    /// The synced files at `commit` (path → blob): the base of the next merge.
    #[serde(default)]
    pub files: BTreeMap<String, Sha>,
    /// Conflict copies (theirs), kept off the remote until the person deals with them.
    #[serde(default)]
    pub held: BTreeSet<String>,
    /// File ids by size and time, so unchanged files aren't read again.
    #[serde(default)]
    pub seen: BTreeMap<String, Seen>,
    /// Files this device changed in its pushes (path → the version before, the
    /// version it pushed), while the remote still has its version: to notice
    /// another device overwriting the change in a conflict ([`KEPT_MINE`]).
    #[serde(default)]
    pub mine: BTreeMap<String, (Option<Sha>, Sha)>,
    /// A first download's batch being written and not yet settled on the disk: after a power cut
    /// these files are not trusted (taken from the remote again), the batches before them are.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub writing: BTreeSet<String>,
    /// Pushes whose answer never came (the connection cut, a server error), oldest first: each
    /// may have landed all the same. The next round asks the remote's head, and one that landed
    /// counts as pushed, so this device's own version never comes back to it as another's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sending: Vec<Sending>,
    /// Files the remote has that couldn't be taken (path → why): left out of `files`, so the next
    /// round doesn't take their absence for a removal here; tried again now and then ([`Missing::due`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub missing: BTreeMap<String, Missing>,
    /// Files whose download failed in a way that may pass (the service's trouble, a connection cut),
    /// by how many rounds in a row it stopped at them: at [`STRIKES`] the file is left out ([`State::missing`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub strikes: BTreeMap<String, u32>,
    /// Files here that couldn't be read or written over (another program has them, no permission, not downloaded):
    /// path → the remote's version not taken yet (None: removed there). `files` has what they were synced as,
    /// so the next round finds them as this one did.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub left: BTreeMap<String, Option<Sha>>,
}


/// Rounds in a row stopped at the same file before it is left out and the rest go on.
pub const STRIKES: u32 = 2;

/// A file the remote has and this device couldn't take ([`State::missing`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Missing {
    /// The remote's version of it.
    pub sha: Sha,
    pub why: Why,
    /// Rounds that tried it.
    #[serde(default)]
    pub tries: u32,
    /// When it was last tried (ms).
    #[serde(default)]
    pub at: u64,
}

impl Missing {
    /// Tried again a minute later, then two … at most hourly (a file that hangs costs its time-out each try).
    pub fn due(&self, now: u64) -> bool { now >= self.at + (60_000u64 << self.tries.min(6)).min(3_600_000) }
}

/// Why a file couldn't be taken.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "message")]
pub enum Why {
    /// The remote lists it and hasn't its contents.
    Gone,
    /// This device couldn't write it (a name its file system refuses, no permission, the disk full …).
    Unwritable(String),
    /// Its download failed again and again (the service's error, timed out).
    Failed(String),
}

/// A push that went out without an answer ([`State::sending`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sending {
    /// The commit it made, where the remote knows it before the answer ([`SyncRemote::tried`]).
    #[serde(default)]
    pub commit: Option<Sha>,
    /// The commit it went on top of.
    #[serde(default)]
    pub parent: Option<Sha>,
    /// What it put: path → blob, None where it removed the file.
    #[serde(default)]
    pub files: BTreeMap<String, Option<Sha>>,
}

/// A commit-message trailer naming a file whose conflict the committing
/// device settled by keeping its own blocks over the ones it pulled; the
/// device whose blocks lost is told (a reversed record) when it pulls.
pub const KEPT_MINE: &str = "Quiet-Kept-Mine: ";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen { pub size: u64, pub modified: u128, pub sha: Sha }

const STATE: &str = "github.json";
/// Bases of mergeable files, by blob id.
const BASES: &str = "base";

impl State {
    pub fn new(repo: &str, branch: &str) -> Self { State { repo: repo.into(), branch: branch.into(), ..Default::default() } }

    /// The state in `dir`; a fresh one for `branch` when there is none.
    pub fn load(dir: &Path) -> Result<State> {
        let p = dir.join(STATE);
        match vfs::read(&p) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| Error::Local(format!("{}: {e}", p.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(e) => Err(local(&p, e)),
        }
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        vfs::create_dir_all(dir).map_err(|e| local(dir, e))?;
        let p = dir.join(STATE);
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| Error::Local(e.to_string()))?;
        // A round that changed nothing (every focus pulls each folder) leaves the file as it is:
        // no rewrite, no full flush of the disk.
        if vfs::read(&p).is_ok_and(|b| b == bytes) { return Ok(()) }
        crate::disk::write_atomic(&p, &bytes).map_err(|e| Error::Local(format!("{}: {e}", p.display())))
    }
}

/// Files here that differ from what the folder was last synced with (changed or new; one
/// removed here leaves nothing to keep), without asking the remote: what would be lost with
/// the folder. `dir` holds the state, as for [`sync`].
pub fn unsynced(folder: &dyn Folder, dir: &Path) -> Result<Vec<String>> {
    let mut state = State::load(dir)?;
    let ours = scan(folder, &mut state)?;
    // Before anything went up, Quiet's bookkeeping alone is held back on purpose (`sync`): nothing lost.
    let first = state.commit.is_none();
    Ok(ours.into_iter().filter(|(p, s)| state.files.get(p) != Some(s) && !(first && own_only(p))).map(|(p, _)| p).collect())
}

/// The person dealt with a conflict copy by keeping it as a document of its
/// own: from the next sync on it is uploaded like any other.
pub fn release(dir: &Path, path: &str) -> Result<()> {
    let mut s = State::load(dir)?;
    if s.held.remove(path) { s.save(dir)? }
    Ok(())
}

// ------------------------------------------------------------ merging

pub enum Merged {
    Clean(Vec<u8>),
    /// `merged` (ours plus whatever merged on its own) goes in place, `theirs`
    /// becomes a conflict copy; `regions` is how many places kept ours over
    /// theirs (1 when the whole file did), for the interface to say.
    Conflict { merged: Vec<u8>, theirs: Vec<u8>, regions: usize, places: Vec<crate::merge::Conflict> },
}

/// A conflict as [`Options::record_conflict`] gets it.
pub struct Found<'a> {
    pub path: &'a str,
    /// What went in place: ours plus whatever merged on its own.
    pub merged: &'a [u8],
    pub theirs: &'a [u8],
    /// Where `merged` kept ours (empty: the whole file).
    pub places: &'a [crate::merge::Conflict],
    /// Reversed: another device overwrote this device's blocks in a conflict
    /// it settled; the file has theirs (`merged`), `theirs` is ours that lost.
    pub reverse: bool,
    /// The remote's head theirs came from (who made it names the other device).
    pub commit: Option<&'a str>,
}

/// How a file both sides changed comes together: [`DocMerger`] merges
/// documents block by block; [`KeepBoth`] merges nothing.
pub trait Merger {
    /// Whether `path` is merged by its contents (then `merge` gets the base).
    fn mergeable(&self, path: &str) -> bool;
    fn merge(&self, path: &str, base: Option<&[u8]>, ours: &[u8], theirs: &[u8]) -> Merged;
}

/// No merging: two different versions are a conflict.
pub struct KeepBoth;

impl Merger for KeepBoth {
    fn mergeable(&self, _: &str) -> bool { false }
    fn merge(&self, _: &str, _: Option<&[u8]>, ours: &[u8], theirs: &[u8]) -> Merged {
        if ours == theirs { Merged::Clean(ours.to_vec()) } else { Merged::Conflict { merged: ours.to_vec(), theirs: theirs.to_vec(), regions: 1, places: vec![] } }
    }
}

/// Documents (`.xml`, `.md`) merged by block (`merge_file`, sync.md 3.2);
/// anything else as [`KeepBoth`].
pub struct DocMerger;

impl Merger for DocMerger {
    fn mergeable(&self, path: &str) -> bool { Kind::of_name(path) != Kind::Other }
    fn merge(&self, path: &str, base: Option<&[u8]>, ours: &[u8], theirs: &[u8]) -> Merged {
        let kind = Kind::of_name(path);
        if kind == Kind::Other { return KeepBoth.merge(path, base, ours, theirs) }
        match merge_file(base, ours, theirs, kind) {
            FileMerge::Clean(b) => Merged::Clean(b),
            FileMerge::Conflicts { merged, regions, theirs } => Merged::Conflict { merged, theirs, regions: regions.len().max(1), places: regions },
        }
    }
}

// ------------------------------------------------------------ one sync

/// The first sync of a folder that has files, with a remote that has files too (2.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum First {
    /// Stop and say so ([`Outcome::needs_choice`]): the person picks between
    /// downloading into a new folder (sync that empty folder) and [`First::Merge`].
    Ask,
    /// Put the two together: a file both have, differently, keeps ours and gets theirs as a conflict copy.
    Merge,
}

pub struct Options<'a> {
    /// [`DocMerger`] unless set.
    pub merger: &'a dyn Merger,
    /// Where theirs goes when a file conflicts, e.g. `周报（冲突 · iPad · 11-22 14:30）.xml`
    /// for `周报.xml`; taken names get ` (2)`, ` (3)` …
    pub conflict_copy: &'a dyn Fn(&str) -> String,
    /// The commit message for the files a commit changes (see [`titles`]).
    pub message: &'a dyn Fn(&[String]) -> String,
    pub first: First,
    /// How many times to pull and merge again when another device pushed first.
    pub retries: usize,
    /// Files past this are not uploaded ([`TOO_LARGE`]).
    pub too_large: u64,
    /// Files past this are uploaded with a word ([`LARGE`]).
    pub large: u64,
    /// Where theirs goes when set (cloud sync, cloud-sync.md §6.5): a record
    /// kept off the folder, instead of a conflict copy next to the file.
    pub record_conflict: Option<&'a dyn Fn(&Found) -> Result<()>>,
    /// Told how many files, and bytes, this round has taken from the remote so far (a first download's progress).
    pub on_file: Option<&'a dyn Fn(u64, u64)>,
    /// Asked between a first download's batches: true ends the round there, what came settled
    /// and the rest left for the next sync ([`Outcome::stopped`]; the person paused, or the web
    /// worker taking a moment to keep what came).
    pub stop: Option<&'a dyn Fn() -> bool>,
    /// Set: the push goes in small requests, this told after each (a first upload's progress).
    pub on_sent: Option<&'a dyn Fn(super::Sent)>,
    /// This device's id: its own metadata (`.quiet/meta/<id>/`), which no other device writes,
    /// always goes up as it is here, never as a conflict with itself.
    pub own: Option<&'a str>,
    /// Set (cloud sync): keeps a copy of a page's text here that the round is about to take away (its path, the
    /// text): the other device removed the page or some of its text ([`keep_text`]). An error: nothing goes over it.
    pub keep_copy: Option<&'a dyn Fn(&str, &[u8]) -> Result<()>>,
    /// Set (cloud sync): keeps what another program wrote in the very moment a write replaced it (the file's path, what
    /// was written, what it replaced); else that is a conflict copy beside the file. An error: its backup stays.
    pub keep_late: Option<&'a dyn Fn(&str, &[u8], &[u8]) -> Result<()>>,
    /// Set: on the first sync of a folder put together with a library ([`First::Merge`]), a file both had apart (no
    /// common version), differently, isn't merged: the library's stays where it is and
    /// this one goes beside it, under the name this gives (`周报 (Windows).md`), so the two are there to compare.
    pub both_kept: Option<&'a dyn Fn(&str) -> String>,
}

/// `here`, the page `path`'s text on disk, about to go for `now` (None: removed): kept first when any of it is
/// lost with it, or when it was never synced (`unsynced`: saved a moment ago, after this round read the folder).
fn keep_text(o: &Options, path: &str, here: &[u8], now: Option<&[u8]>, unsynced: bool) -> Result<()> {
    let Some(keep) = o.keep_copy.filter(|_| o.merger.mergeable(path) && !path.starts_with(".quiet/")) else { return Ok(()) };
    if here.is_empty() || now == Some(here) { return Ok(()) }
    let text = |b| std::str::from_utf8(b).unwrap_or("");
    if unsynced || now.is_none_or(|now| crate::store::loses(text(here), text(now), Kind::of_name(path) == Kind::Markdown)) { keep(path, here)? }
    Ok(())
}

impl<'a> Options<'a> {
    /// Documents merged by block, asking on a first sync with files on both
    /// sides, three tries, GitHub's limits.
    pub fn new(conflict_copy: &'a dyn Fn(&str) -> String, message: &'a dyn Fn(&[String]) -> String) -> Self {
        Options { merger: &DocMerger, conflict_copy, message, first: First::Ask, retries: 3, too_large: TOO_LARGE, large: LARGE, record_conflict: None, on_file: None, stop: None, on_sent: None, own: None, keep_copy: None, keep_late: None, both_kept: None }
    }
}

/// What a sync did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Put on the remote (changed or removed there).
    pub uploaded: Vec<String>,
    /// Taken from the remote (written or removed here).
    pub downloaded: Vec<String>,
    /// Changed on both sides and merged.
    pub merged: Vec<String>,
    /// Changed on both sides and not wholly merged: (the file, with ours where
    /// they differ; the conflict copy, theirs, or "" when recorded; how many places differ).
    pub conflicts: Vec<(String, String, usize)>,
    /// Past [`Options::too_large`]: not uploaded (path, size).
    pub too_large: Vec<(String, u64)>,
    /// Past [`Options::large`]: uploaded, but worth a word (path, size).
    pub large: Vec<(String, u64)>,
    /// Under a name some system can't write (`a:b.xml` on Windows …), here or on the remote: not synced.
    pub skipped: Vec<String>,
    /// The commit pushed; None when there was nothing to push.
    pub commit: Option<Sha>,
    /// First sync, both sides have files: nothing was done, see [`First::Ask`].
    pub needs_choice: bool,
    /// A first download ended early by [`Options::stop`]: what came is settled, nothing went up.
    pub stopped: bool,
    /// Files the remote has that aren't here: their download failed (see [`State::missing`]); the rest went on.
    pub missing: Vec<(String, Why)>,
}

/// Pull, merge, push: one sync of `folder` with `remote`, remembering in `dir`.
pub fn sync(folder: &dyn Folder, remote: &dyn SyncRemote, dir: &Path, o: &Options) -> Result<Outcome> {
    // What sync writes is another device's: no one here wrote it (`writers`).
    crate::journal::unrecorded(|| sync_inner(folder, remote, dir, o))
}

fn sync_inner(folder: &dyn Folder, remote: &dyn SyncRemote, dir: &Path, o: &Options) -> Result<Outcome> {
    let mut state = State::load(dir)?;
    let mut out = Outcome::default();
    for _ in 0..=o.retries {
        match round(folder, remote, dir, &mut state, o, &mut out) {
            Err(Error::Rejected) => continue,
            r => {
                r?;
                for list in [&mut out.uploaded, &mut out.downloaded, &mut out.merged] { list.sort(); list.dedup() }
                return Ok(out);
            }
        }
    }
    Err(Error::Rejected)
}

/// An error taking one file that may be that file's alone (the rest can still come); the others
/// (signed out, the space, a newer protocol, paused …) stop the round.
fn per_file(e: &Error) -> bool {
    match e { Error::Offline(m) => m != super::PAUSED, Error::NotFound(_) | Error::Local(_) | Error::Other(_) => true, _ => false }
}

/// What a round does with one file.
#[derive(Clone)]
enum Act { Take(Option<Sha>), Push, Merge(Sha) }

/// What to do with file `p`, last synced as `b`, here `l` and there `r`; None: the two are the same.
fn decide(p: &str, b: Option<&Sha>, l: Option<&Sha>, r: Option<&Sha>, own: bool) -> Option<Act> {
    if l == r { return None }
    // Joining a library (nothing synced yet), its marker is the library's, not the one
    // Quiet just wrote in the folder it was downloaded into (a conflict nobody can act on).
    if l == b || (b.is_none() && r.is_some() && p == FORMAT_FILE) { return Some(Act::Take(r.cloned())) }
    // Unchanged there; or this device's own metadata, changed here: only it writes that, so ours is the latest.
    if r == b || (l.is_some() && own) { return Some(Act::Push) }
    match (l, r) {
        // Removed on one side, changed on the other: the change stays.
        (None, Some(_)) => Some(Act::Take(r.cloned())),
        (Some(_), None) => Some(Act::Push),
        (Some(_), Some(r)) => Some(Act::Merge(r.clone())),
        (None, None) => None,
    }
}

/// How often a file another program keeps writing is looked at again in one round, before it is left for the next.
const LOOKS: usize = 5;

fn round(folder: &dyn Folder, remote: &dyn SyncRemote, dir: &Path, state: &mut State, o: &Options, out: &mut Outcome) -> Result<()> {
    let started = crate::time::now_ms();
    let mut ours = scan(folder, state)?;
    // A batch a power cut may have left unsettled: as if not here yet, so it comes again.
    let torn = state.writing.clone();
    for p in &torn { ours.remove(p); }
    let head = remote.head(&state.branch)?;
    // The branch is gone (or the repository emptied) after syncing with it:
    // start over as on a first sync with an empty remote, uploading all.
    if head.is_none() { state.commit = None; state.files.clear(); state.sending.clear(); state.missing.clear(); state.strikes.clear(); state.left.clear() }
    // A push whose answer was lost and which landed after all (the head is it, or came after it):
    // as if the answer had come.
    if let Some(h) = &head && !state.sending.is_empty() {
        let mut landed = None;
        for (i, s) in state.sending.iter().enumerate().rev() {
            let Some(c) = s.commit.as_deref().filter(|c| s.parent == state.commit && s.parent.as_deref() != Some(*c)) else { continue };
            if c == h || remote.descends(h, c, state.commit.as_deref())? { landed = Some(i); break }
        }
        if let Some(i) = landed {
            let s = state.sending.remove(i);
            for (p, sha) in s.files {
                state.left.remove(&p);
                match sha {
                    Some(sha) => { let before = state.files.insert(p.clone(), sha.clone()); if o.record_conflict.is_some() { state.mine.insert(p, (before, sha)); } }
                    None => { state.files.remove(&p); state.mine.remove(&p); }
                }
            }
            state.commit = s.commit;
            state.sending.clear();
            state.save(dir)?;
        }
    }
    let base = state.files.clone();
    // The remote as last seen: the base, the files left out of it ([`State::missing`]) and those not taken yet ([`State::left`]).
    let seen_there = {
        let mut t = base.clone();
        for (p, m) in &state.missing { t.insert(p.clone(), m.sha.clone()); }
        for (p, r) in &state.left { match r { Some(r) => { t.insert(p.clone(), r.clone()); } None => { t.remove(p); } } }
        t
    };
    // Contents already in hand (a batch just fetched), by blob id.
    let mut known: HashMap<Sha, Vec<u8>> = HashMap::new();
    // The remote's file sizes by blob id, where its tree was read (a first sync).
    let mut sizes: HashMap<Sha, u64> = HashMap::new();
    let mut theirs: BTreeMap<String, Sha> = BTreeMap::new();
    match (&state.commit, &head) {
        (_, None) => {}
        (None, Some(h)) => {
            let tree = remote.tree(h)?;
            // Only Quiet's own bookkeeping (another device opened the library before any file reached it,
            // e.g. the web while this one's first upload was going): nothing to choose between.
            if !ours.is_empty() && o.first == First::Ask && tree.iter().any(|e| synced(&e.path) && !own_only(&e.path)) { out.needs_choice = true; return Ok(()) }
            // The list first, the contents as they are written (below).
            for e in tree {
                if !synced(&e.path) { continue }
                sizes.insert(e.sha.clone(), e.size);
                theirs.insert(e.path, e.sha);
            }
        }
        (Some(c), Some(h)) if c == h => theirs = seen_there,
        (Some(c), Some(h)) => {
            theirs = seen_there;
            match remote.changed(c, h) {
                Ok(changes) => for ch in changes {
                    if let Some(p) = &ch.previous { theirs.remove(p); }
                    match ch.sha { Some(s) => { theirs.insert(ch.path, s); } None => { theirs.remove(&ch.path); } }
                },
                // The last synced commit is gone (history rewritten elsewhere): the head's tree.
                Err(Error::NotFound(_)) => theirs = remote.tree(h)?.into_iter().map(|e| (e.path, e.sha)).collect(),
                Err(e) => return Err(e),
            }
        }
    }
    theirs.retain(|p, _| synced(p));
    out.skipped = theirs.keys().filter(|p| !safe_path(p)).cloned().collect();
    theirs.retain(|p, _| safe_path(p));
    // Never our own version as theirs: a file the remote has just as a push whose answer was lost
    // put it (a remote that can't say whether that push landed) is where this device left it.
    let mut base = base;
    for s in &state.sending {
        for (p, sha) in &s.files {
            if theirs.get(p) != sha.as_ref() { continue }
            match sha { Some(x) => { base.insert(p.clone(), x.clone()); } None => { base.remove(p); } }
        }
    }
    let (mut ours, mut base) = (ours, base);
    // A name some system can't write (`a:b.xml` on Windows) stays here and is
    // listed, everywhere alike, so every device syncs the same files; the rest go on.
    let bad: Vec<String> = ours.keys().filter(|p| !safe_path(p)).cloned().collect();
    ours.retain(|p, _| safe_path(p));
    out.skipped.extend(bad);
    // The remote as it is, for the base from here on (`theirs` is rewritten with the moves still to make there).
    let remote_files = theirs.clone();
    // Files left out before: dropped once the remote changed or removed them, or one is here now
    // (tried as anything new); the rest tried again when due, otherwise left alone this round.
    let now = crate::time::now_ms();
    state.missing.retain(|p, m| remote_files.get(p) == Some(&m.sha) && !ours.contains_key(p));
    state.strikes.retain(|p, _| remote_files.contains_key(p));
    for (p, m) in &state.missing { if !m.due(now) { theirs.remove(p); } }
    let mut remote_moves = settle_spelling(folder, state, &mut base, &mut ours, &mut theirs, out);
    remote_moves.extend(follow_moves(folder, &mut base, &mut ours, &mut theirs, out)?);

    let first = state.commit.is_none();
    let paths: BTreeSet<&String> = base.keys().chain(ours.keys()).chain(theirs.keys()).collect();
    let own = |p: &str| o.own.is_some_and(|id| !id.is_empty() && (p.strip_prefix(".quiet/meta/").and_then(|r| r.strip_prefix(id)).is_some_and(|r| r.starts_with('/') || r == ".json")
        || p.strip_prefix(".quiet/comments/").and_then(|r| r.strip_prefix(id)).is_some_and(|r| r.starts_with('/'))));
    let mut acts = vec![];
    for p in paths {
        if let Some(act) = decide(p, base.get(p), ours.get(p), theirs.get(p), own(p)) { acts.push((p.clone(), act)) }
    }
    // The library's own records first (the marker, metadata): a first download stopped early has
    // them, so a folder shown while the rest comes is the library's from the start. Then the
    // pages and tables, the pictures and attachments last: a phone with 450 MB of pictures to
    // come has every page to read in the first seconds, not once the pictures are all there.
    // Empty folders' marks after everything: a removal tidying away the folder it left empty
    // doesn't take one that is to stay.
    acts.sort_by_key(|(p, _)| take_order(p));

    // A first download takes small files in batches, each written as soon as its batch is
    // here, and large ones a piece at a time: the folder is never in memory at once (a phone
    // with 450 MB to come), and what arrived is on disk as the library has it, so a download
    // cut short (no network, the app stopped) goes on from there without fetching it again.
    // Each batch is written, then settled on the disk at once (not file by file: a thousand full
    // syncs cost a phone many seconds); its paths are noted as being written until it has settled.
    let mut batches: HashMap<usize, (Vec<Sha>, Vec<String>)> = HashMap::new();
    {
        let (mut start, mut cur, mut paths, mut size, mut queued) = (0, Vec::<Sha>::new(), Vec::<String>::new(), 0u64, HashSet::new());
        // The pages in batches of their own: on disk before the first pictures come.
        let picture = attachment;
        for (i, (p, act)) in acts.iter().enumerate() {
            let Act::Take(Some(sha)) = act else { continue };
            let Some(&n) = sizes.get(sha) else { continue };
            if n > BATCH_SMALL || !queued.insert(sha.clone()) { continue }
            let turn = paths.last().is_some_and(|q: &String| picture(q) != picture(p));
            if !cur.is_empty() && (turn || cur.len() == BATCH_COUNT || size + n > BATCH_BYTES) { batches.insert(start, (std::mem::take(&mut cur), std::mem::take(&mut paths))); size = 0 }
            if cur.is_empty() { start = i }
            cur.push(sha.clone());
            paths.push(p.clone());
            size += n;
        }
        if !cur.is_empty() { batches.insert(start, (cur, paths)); }
    }
    // The batch written so far: settled, then no longer noted (in that order, so a power cut costs it alone).
    let settle = |state: &mut State| -> Result<()> {
        if state.writing.is_empty() { return Ok(()) }
        folder.settle(&state.writing.iter().cloned().collect::<Vec<_>>())?;
        state.writing.clear();
        state.save(dir)
    };
    let fetch = |sha: &str, known: &mut HashMap<Sha, Vec<u8>>| -> Result<Vec<u8>> {
        match known.remove(sha) { Some(b) => Ok(b), None => remote.blob(sha) }
    };
    // What goes up: path → new contents (None: removed).
    let mut push: BTreeMap<String, Option<Vec<u8>>> = BTreeMap::new();
    let mut taken_copies = HashSet::new();
    // Files whose conflict this round settled by keeping ours (for the commit's trailers).
    let mut kept: Vec<String> = vec![];
    let overwritten = std::cell::OnceCell::new();
    let (mut written, mut written_bytes) = (0u64, 0u64);
    // Files here that can't be read or written over, with the remote's version and why ([`State::left`]).
    let mut left: BTreeMap<String, (Option<Sha>, String)> = BTreeMap::new();
    // What another program wrote in the very moment of a write (`Folder::write_over`): kept as asked, else beside the file.
    let beside = std::cell::RefCell::new(vec![]);
    let keep_late = |p: &str, now: &[u8], late: &[u8]| -> Result<()> {
        if late == now || merges_itself(p) || own(p) { return Ok(()) }
        if let Some(keep) = o.keep_late { return keep(p, now, late) }
        let copy = free_name(folder, &(o.conflict_copy)(p), &HashSet::new());
        folder.write(&copy, late)?;
        beside.borrow_mut().push((p.to_string(), copy));
        Ok(())
    };
    // The names more than one of the remote's files has where case doesn't count (`Todo.md`, `todo.md`), for a disk
    // that keeps one of them.
    let twins = std::cell::LazyCell::new(|| {
        let (mut seen, mut twice) = (HashSet::new(), HashSet::new());
        for p in theirs.keys() { let f = folded(p); if !seen.insert(f.clone()) { twice.insert(f); } }
        twice
    });
    for (i, (p, act)) in acts.into_iter().enumerate() {
        // Between batches (none in hand), with something taken: stop here if asked, the next sync goes on.
        if written > 0 && known.is_empty() && matches!(act, Act::Take(Some(_))) && o.stop.is_some_and(|f| f()) {
            settle(state)?;
            out.stopped = true;
            return Ok(())
        }
        if let Some((shas, paths)) = batches.remove(&i) {
            settle(state)?;
            // A batch that won't come: its files one by one, so the one at fault is known (below).
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| remote.blobs(&shas))).unwrap_or_else(|_| Err(Error::Other("a batch panicked".into()))) {
                Ok(b) => known.extend(b),
                Err(e) if !per_file(&e) => return Err(e),
                Err(_) => {}
            }
            // The next batch fetched while this one is written (on a computer one is ~1.5 s each way).
            if let Some(next) = batches.keys().filter(|&&k| k > i).min() { remote.prefetch(&batches[next].0) }
            state.writing = paths.into_iter().collect();
            state.save(dir)?;
        }
        let mut act = act;
        let mut looks = 0;
        // Again for a file another program wrote since it was read: what is done with it is decided from what it is now.
        loop {
            if looks == LOOKS { left.insert(p.clone(), (theirs.get(&p).cloned(), "it keeps changing".into())); break }
            looks += 1;
            match act.clone() {
            // Another of the remote's files has this name on this disk (`Todo.md` is here, `todo.md` comes): writing it
            // would put its contents in the other's place. It stays on the remote, left out here and named.
            Act::Take(Some(sha)) if !ours.contains_key(&p) && twins.contains(&folded(&p)) && folder.exists(&p) => { known.remove(&sha); leave_out(state, p.clone(), sha) }
            Act::Take(Some(sha)) => {
                if looks == 1 {
                    written += 1;
                    written_bytes += sizes.get(&sha).copied().unwrap_or(0);
                    if let Some(f) = o.on_file { f(written, written_bytes) }
                }
                // Here for the moment it can't be read, it isn't known what would go: left as it is ([`State::left`]).
                let here = match folder.read_if_there(&p) { Err(Error::Local(m)) => { left.insert(p.clone(), (Some(sha), m)); break } r => r? };
                let is = here.as_deref().map(blob_sha);
                // (one an unsettled batch left is no one's change; one left in iCloud is as it was synced)
                if !torn.contains(&p) && is.as_ref() != ours.get(&p) && !(is.is_none() && folder.exists(&p)) {
                    match is { Some(is) => { ours.insert(p.clone(), is); } None => { ours.remove(&p); } }
                    match decide(&p, base.get(&p), ours.get(&p), theirs.get(&p), own(&p)) { Some(a) => { act = a; continue } None => break }
                }
                // One file that won't come (gone from the service, a name this system refuses, a download
                // failing round after round) is left out and named; the rest go on ([`State::missing`]).
                let took = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<bool> {
                    // Not kept as a base nor compared: straight to the file, as it comes.
                    if !known.contains_key(&sha) && !o.merger.mergeable(&p) && !(o.record_conflict.is_some() && state.mine.contains_key(&p)) {
                        return folder.write_parts(&p, &mut |put| remote.blob_parts(&sha, put), here.as_deref(), &mut |l| keep_late(&p, &[], l))
                    }
                    let batched = known.contains_key(&sha) && state.writing.contains(&p);
                    let bytes = fetch(&sha, &mut known)?;
                    if let Some(here) = &here { keep_text(o, &p, here, Some(&bytes), torn.contains(&p) && base.get(&p) != is.as_ref())? }
                    if !folder.write_over(&p, &bytes, here.as_deref(), batched, &mut |l| keep_late(&p, &bytes, l))? { known.insert(sha.clone(), bytes); return Ok(false) }
                    if batched { keep_base_batched(dir, o, &p, &sha, &bytes) } else { keep_base(dir, o, &p, &sha, &bytes) }
                    // Our change, overwritten by another device that kept its own in a conflict: say so.
                    if let (Some(record), Some((before, pushed))) = (o.record_conflict, state.mine.remove(&p))
                        && base.get(&p) == Some(&pushed) && !merges_itself(&p) && overwritten.get_or_init(|| kept_mine(remote, state.commit.as_deref(), head.as_deref())).contains(&p) {
                        let ours = base_blob(dir, remote, &pushed)?;
                        let before = match &before { Some(b) if o.merger.mergeable(&p) => Some(base_blob(dir, remote, b)?), _ => None };
                        let (merged, places) = match o.merger.merge(&p, before.as_deref(), &bytes, &ours) {
                            Merged::Conflict { merged, places, .. } => (merged, places),
                            Merged::Clean(_) => (vec![], vec![]),
                        };
                        if !merged.is_empty() { record(&Found { path: &p, merged: &merged, theirs: &ours, places: &places, reverse: true, commit: head.as_deref() })? }
                    }
                    Ok(true)
                }));
                let why = match took {
                    Ok(Ok(true)) => { state.strikes.remove(&p); state.missing.remove(&p); out.downloaded.push(p.clone()); break }
                    Ok(Ok(false)) => continue,
                    Ok(Err(Error::NotFound(_))) => Why::Gone,
                    // There is a file here, and it stays: still what it was synced as.
                    Ok(Err(Error::Local(m))) if here.is_some() && !torn.contains(&p) => { left.insert(p.clone(), (Some(sha), m)); break }
                    Ok(Err(Error::Local(m))) => Why::Unwritable(m),
                    Ok(Err(e @ (Error::Other(_) | Error::Offline(_)))) if per_file(&e) && !o.stop.is_some_and(|f| f()) => {
                        let n = state.strikes.entry(p.clone()).or_default();
                        *n += 1;
                        // Tried before and still failing, or the same file again and again: left out.
                        if *n < STRIKES && !state.missing.contains_key(&p) { state.save(dir)?; return Err(e) }
                        let (Error::Other(m) | Error::Offline(m)) = e else { unreachable!() };
                        Why::Failed(m)
                    }
                    Ok(Err(e)) => return Err(e),
                    Err(panic) => Why::Failed(format!("panic: {}", panic.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_default())),
                };
                let tries = state.missing.get(&p).map_or(0, |m| m.tries) + 1;
                state.strikes.remove(&p);
                state.missing.insert(p.clone(), Missing { sha, why, tries, at: crate::time::now_ms() });
            }
            // (moved, to the 回收站 or elsewhere: its text comes along)
            Act::Take(None) => {
                let gone = (|| -> Result<Option<Sha>> {
                    let Some(here) = folder.read_if_there(&p)? else { folder.remove(&p)?; return Ok(None) };
                    let is = blob_sha(&here);
                    if ours.get(&p) != Some(&is) { return Ok(Some(is)) }
                    if o.keep_copy.is_some() && o.merger.mergeable(&p) && !theirs.values().any(|t| *t == is) {
                        keep_text(o, &p, &here, None, false)?;
                        if let Some(now) = folder.read_if_there(&p)?.filter(|now| *now != here) { return Ok(Some(blob_sha(&now))) }
                    }
                    folder.remove(&p).map(|_| None)
                })();
                match gone {
                    Ok(None) => out.downloaded.push(p.clone()),
                    // Written since: it stays, a change of ours.
                    Ok(Some(is)) => { ours.insert(p.clone(), is); match decide(&p, base.get(&p), ours.get(&p), None, own(&p)) { Some(a) => { act = a; continue } None => break } }
                    Err(Error::Local(m)) => { left.insert(p.clone(), (None, m)); }
                    Err(e) => return Err(e),
                }
            }
            Act::Push => { let bytes = if ours.contains_key(&p) { Some(folder.read(&p)?) } else { None }; push.insert(p.clone(), bytes); }
            Act::Merge(sha) => {
                let done = (|| -> Result<bool> {
                    // (removed since: the change there stays)
                    let Some(mine) = folder.read_if_there(&p)? else {
                        if folder.exists(&p) { return Err(Error::Local(format!("{p}: not downloaded"))) }
                        ours.remove(&p);
                        act = Act::Take(Some(sha.clone()));
                        return Ok(false)
                    };
                    let other = fetch(&sha, &mut known)?;
                    keep_base(dir, o, &p, &sha, &other);
                    let put = |m: &[u8]| folder.write_over(&p, m, Some(&mine), false, &mut |l| keep_late(&p, m, l));
                    // Two folders put together: one file each, made apart. Both kept, the library's in its place.
                    if let Some(name) = o.both_kept && first && !base.contains_key(&p) && !p.starts_with(".quiet/") && !merges_itself(&p) {
                        let copy = free_name(folder, &name(&p), &taken_copies);
                        folder.write(&copy, &mine)?;
                        if !put(&other)? { folder.remove(&copy)?; known.insert(sha.clone(), other); return Ok(false) }
                        taken_copies.insert(copy.clone());
                        push.insert(copy.clone(), Some(mine));
                        out.merged.push(p.clone());
                        return Ok(true)
                    }
                    if merges_itself(&p) {
                        let m = merge_format(&mine, &other);
                        if m != mine && !put(&m)? { known.insert(sha.clone(), other); return Ok(false) }
                        if m != other { push.insert(p.clone(), Some(m)); }
                        out.merged.push(p.clone());
                        return Ok(true)
                    }
                    let b = match base.get(&p) { Some(s) if o.merger.mergeable(&p) => Some(base_blob(dir, remote, s)?), _ => None };
                    let merged = o.merger.merge(&p, b.as_deref(), &mine, &other);
                    let (Merged::Clean(m) | Merged::Conflict { merged: m, .. }) = &merged;
                    if *m != mine {
                        keep_text(o, &p, &mine, Some(m), false)?;
                        // Saved while the other's version came: merged again, from what it is now.
                        if !put(m)? { known.insert(sha.clone(), other); return Ok(false) }
                    }
                    match merged {
                        Merged::Clean(m) => {
                            if m != other { push.insert(p.clone(), Some(m)); }
                            out.merged.push(p.clone());
                        }
                        // The person's to settle, never the later write's: nothing else here would have the side that lost.
                        Merged::Conflict { merged: m, theirs: t, regions, places } => {
                            // A record (cloud), or a copy next to the file (GitHub).
                            let copy = match o.record_conflict {
                                Some(record) => { record(&Found { path: &p, merged: &m, theirs: &t, places: &places, reverse: false, commit: head.as_deref() })?; kept.push(p.clone()); String::new() }
                                None => {
                                    let copy = free_name(folder, &(o.conflict_copy)(&p), &taken_copies);
                                    folder.write(&copy, &t)?;
                                    taken_copies.insert(copy.clone());
                                    state.held.insert(copy.clone());
                                    copy
                                }
                            };
                            if m != other { push.insert(p.clone(), Some(m)); }
                            out.conflicts.push((p.clone(), copy, regions));
                        }
                    }
                    Ok(true)
                })();
                match done {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(Error::Local(m)) => { left.insert(p.clone(), (theirs.get(&p).cloned(), m)); }
                    Err(e) => return Err(e),
                }
            }
            }
            break
        }
    }
    for (p, copy) in beside.into_inner() { state.held.insert(copy.clone()); out.conflicts.push((p, copy, 1)); }

    settle(state)?;

    // Moved here, changed there: the remote gets the move too, with the result.
    for (from, to) in remote_moves {
        // (its change there isn't taken yet: the move waits with it)
        if let Some((_, why)) = left.get(&to) { return Err(Error::Local(why.clone())) }
        push.insert(from, None);
        if folder.exists(&to) { push.insert(to.clone(), Some(folder.read(&to)?)); }
    }

    // Pulled and merged: the remote's head is the base from here on, also if
    // the push below is refused (then the next round merges from it).
    state.commit = head.clone();
    state.files = remote_files;
    for p in state.missing.keys() { state.files.remove(p); }
    for p in left.keys() { match base.get(p) { Some(b) => { state.files.insert(p.clone(), b.clone()); } None => { state.files.remove(p); } } }
    out.missing = state.missing.iter().map(|(p, m)| (p.clone(), m.why.clone())).chain(left.iter().map(|(p, (_, m))| (p.clone(), Why::Unwritable(m.clone())))).collect();
    state.left = left.into_iter().map(|(p, (there, _))| (p, there)).collect();
    let mut changes = vec![];
    for (p, bytes) in push {
        let size = bytes.as_ref().map_or(0, |b| b.len() as u64);
        if size > o.too_large { out.too_large.push((p, size)); continue }
        if size > o.large { out.large.push((p.clone(), size)) }
        changes.push((p, bytes));
    }
    out.too_large.dedup();
    out.large.dedup();
    // A library's first commit never of Quiet's bookkeeping alone: a device that only opened an empty
    // library would otherwise put it there first, and the device whose upload is under way
    // would find files on both sides.
    if changes.is_empty() || head.is_none() && changes.iter().all(|(p, _)| own_only(p)) { state.sending.clear(); return finish(dir, state) }
    // Noted before it goes, with the bases kept: if no answer comes, the next round finds out
    // whether it landed (attempts on an older head were settled when this round read the head).
    state.sending.retain(|s| s.parent == head);
    state.sending.push(Sending { commit: None, parent: head.clone(), files: changes.iter().map(|(p, b)| (p.clone(), b.as_deref().map(blob_sha))).collect() });
    if state.sending.len() > 8 { state.sending.remove(0); }
    // One file (an edit): its base synced. Many (a first upload's 500): ordered, not each pushed through
    // the drive's cache (two full syncs a file cost 4–20 s a thousand); state.save's full sync follows,
    // and a base a power cut still lost is fetched again (`base_blob`).
    let many = changes.len() > 1;
    for (p, b) in &changes { if let Some(b) = b { if many { keep_base_batched(dir, o, p, &blob_sha(b), b) } else { keep_base(dir, o, p, &blob_sha(b), b) } } }
    state.save(dir)?;
    let paths: Vec<String> = changes.iter().map(|(p, _)| p.clone()).collect();
    let mut message = (o.message)(&paths);
    let kept: Vec<&String> = kept.iter().filter(|k| paths.contains(k)).collect();
    if o.record_conflict.is_some() && !kept.is_empty() {
        message += "\n";
        for k in kept { message += &format!("\n{KEPT_MINE}{k}") }
    }
    // Who wrote what (an agent's files): `Quiet-By:` lines.
    let by = folder.root().map(|r| crate::writers::trailer_for(r, &paths)).unwrap_or_default();
    if !by.is_empty() { message = format!("{}\n\n{}", message.trim_end(), by.trim_end()); }
    let sent = match o.on_sent { Some(f) => remote.commit_sent(&state.branch, head.as_deref(), &changes, &message, f), None => remote.commit(&state.branch, head.as_deref(), &changes, &message) };
    let commit = match sent {
        Ok(c) => c,
        Err(e) => {
            // Refused: it never landed. Otherwise it may have: which commit it made, for the next round.
            if e == Error::Rejected { state.sending.pop(); } else if let Some(s) = state.sending.last_mut() { s.commit = remote.tried(); }
            let _ = state.save(dir);
            return Err(e)
        }
    };
    state.sending.clear();
    for (p, bytes) in changes {
        match bytes {
            Some(b) => {
                let sha = blob_sha(&b);
                if !many { keep_base(dir, o, &p, &sha, &b) }
                let before = state.files.insert(p.clone(), sha.clone());
                if o.record_conflict.is_some() { state.mine.insert(p, (before, sha)); }
            }
            None => { state.files.remove(&p); state.mine.remove(&p); }
        }
    }
    state.commit = Some(commit.clone());
    out.commit = Some(commit);
    if !by.is_empty() && let Some(r) = folder.root() { crate::writers::committed(r, &paths, started); }
    out.uploaded.extend(paths);
    finish(dir, state)
}

/// The files the commits after `from` up to `to` name in [`KEPT_MINE`] trailers.
fn kept_mine(remote: &dyn SyncRemote, from: Option<&str>, to: Option<&str>) -> HashSet<String> {
    let (Some(from), Some(to)) = (from, to) else { return HashSet::new() };
    remote.messages(from, to).unwrap_or_default().iter()
        .flat_map(|m| m.lines().filter_map(|l| l.strip_prefix(KEPT_MINE)).map(str::to_string).collect::<Vec<_>>())
        .collect()
}

/// The state saved, and bases no longer needed dropped.
fn finish(dir: &Path, state: &State) -> Result<()> {
    state.save(dir)?;
    let mut wanted: HashSet<&str> = state.files.values().map(String::as_str).collect();
    for (before, pushed) in state.mine.values() { wanted.extend(before.as_deref()); wanted.insert(pushed); }
    if let Ok(rd) = vfs::read_dir(dir.join(BASES)) {
        for e in rd.flatten() {
            if !e.file_name().to_str().is_some_and(|n| wanted.contains(n)) { let _ = vfs::remove_file(e.path()); }
        }
    }
    Ok(())
}

/// `path` as a disk that ignores case (Windows', the Mac's) compares names; NFC and NFD alike too, as the Mac's does.
fn folded(path: &str) -> String { use unicode_normalization::UnicodeNormalization; path.nfc().collect::<String>().to_lowercase() }

/// `p` left out here and named ([`State::missing`]): this disk has another of the remote's files under its name.
fn leave_out(state: &mut State, p: String, sha: Sha) {
    let tries = state.missing.get(&p).map_or(0, |m| m.tries) + 1;
    let why = Why::Unwritable("another file has this name in other letter case".into());
    state.missing.insert(p, Missing { sha, why, tries, at: crate::time::now_ms() });
}

/// Names that differ only in letter case, on a disk where they are one file (Windows, the Mac): without this a page
/// the remote renamed `todo.md` → `Todo.md` was written under its new name, then removed under the old, the same
/// file, and the next round took it as deleted here and deleted it everywhere. `exists` tells whether the disk takes
/// two spellings for one, so elsewhere nothing changes. For each of the remote's files here under another spelling:
///
/// - two of the remote's share the name: the one here stays, the other is left out ([`leave_out`]);
/// - spelled anew there (the base hasn't that spelling): the same here, folders too, whatever is in them;
/// - spelled anew here, or a folder that can't be respelled (the remote has files under both spellings, or the disk
///   refuses): the remote's file moves to the spelling here. Those moves are returned, from → to.
fn settle_spelling(folder: &dyn Folder, state: &mut State, base: &mut BTreeMap<String, Sha>, ours: &mut BTreeMap<String, Sha>, theirs: &mut BTreeMap<String, Sha>, out: &mut Outcome) -> Vec<(String, String)> {
    let odd: Vec<String> = theirs.keys().filter(|p| !ours.contains_key(*p)).cloned().collect();
    let mut remote = vec![];
    if odd.is_empty() || ours.is_empty() { return remote }
    let mut here: HashMap<String, String> = ours.keys().map(|p| (folded(p), p.clone())).collect();
    let old = std::cell::OnceCell::new();
    for t in odd {
        let f = folded(&t);
        let Some(o) = here.get(&f).cloned().filter(|_| folder.exists(&t)) else { continue };
        let mut at = o.clone();
        if !theirs.contains_key(&o) && !base.contains_key(&t) {
            let want: Vec<&str> = t.split('/').collect();
            for k in 0..want.len() {
                let is: Vec<&str> = at.split('/').collect();
                if is.len() != want.len() || is[k] == want[k] { continue }
                let (from, to) = (is[..=k].join("/"), want[..=k].join("/"));
                let inside = format!("{from}/");
                if theirs.contains_key(&from) || theirs.keys().any(|p| p.starts_with(&inside)) || folder.respell(&from, &to).is_err() { break }
                let new = |p: &str| if p == from { Some(to.clone()) } else { p.strip_prefix(&inside).map(|r| format!("{to}/{r}")) };
                for (p, n) in ours.keys().filter_map(|p| Some((p.clone(), new(p)?))).collect::<Vec<_>>() {
                    if let Some(sha) = ours.remove(&p) { ours.insert(n.clone(), sha); }
                    if let Some(m) = state.mine.remove(&p) { state.mine.insert(n.clone(), m); }
                    here.insert(folded(&n), n.clone());
                    out.downloaded.extend([p, n]);
                }
                at = here[&f].clone();
            }
        }
        // What was last synced under this name, in whichever spelling the remote no longer has.
        let old: &HashMap<String, String> = old.get_or_init(|| base.keys().filter(|p| !theirs.contains_key(*p)).map(|p| (folded(p), p.clone())).collect());
        if at != t && theirs.contains_key(&at) {
            base.remove(&t);
            if let Some(sha) = theirs.remove(&t) { leave_out(state, t, sha); }
            continue
        }
        if at != t {
            if let Some(sha) = theirs.remove(&t) { theirs.insert(at.clone(), sha); }
            if let Some(m) = state.mine.remove(&t) { state.mine.insert(at.clone(), m); }
            remote.push((t.clone(), at.clone()));
        }
        if !base.contains_key(&at) && let Some(b) = base.remove(&t).or_else(|| old.get(&f).and_then(|p| base.remove(p))) { base.insert(at, b); }
    }
    remote
}

/// Files one side moved unchanged since `base` (by contents: a file gone
/// from its path whose exact bytes turned up at one new path), from → to.
fn moves(base: &BTreeMap<String, Sha>, side: &BTreeMap<String, Sha>) -> BTreeMap<String, String> {
    let mut gone: HashMap<&Sha, Vec<&String>> = HashMap::new();
    let mut new: HashMap<&Sha, Vec<&String>> = HashMap::new();
    for (p, s) in base { if !side.contains_key(p) { gone.entry(s).or_default().push(p) } }
    for (p, s) in side { if !base.contains_key(p) { new.entry(s).or_default().push(p) } }
    gone.iter().filter_map(|(s, from)| match (from.as_slice(), new.get(s)?.as_slice()) { ([f], [t]) => Some(((*f).clone(), (*t).clone())), _ => None }).collect()
}

/// Folders a side moved whole (every file in it under its old path moved to
/// the same place under one new path, and nothing left there), old → new.
fn folder_moves(base: &BTreeMap<String, Sha>, side: &BTreeMap<String, Sha>, moved: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for (from, to) in moved {
        let (f, t): (Vec<&str>, Vec<&str>) = (from.split('/').collect(), to.split('/').collect());
        let k = f.iter().rev().zip(t.iter().rev()).take_while(|(a, b)| a == b).count();
        if k == 0 || k >= f.len() || k >= t.len() { continue }
        let (d, d2) = (f[..f.len() - k].join("/"), t[..t.len() - k].join("/"));
        if out.iter().any(|(a, _)| *a == d) { continue }
        let pre = format!("{d}/");
        let whole = base.keys().filter(|p| p.starts_with(&pre)).all(|p| moved.get(p).is_some_and(|q| *q == format!("{d2}/{}", &p[pre.len()..])));
        if whole && !side.keys().any(|p| p.starts_with(&pre)) { out.push((d, d2)) }
    }
    out
}

/// Renames (cloud-sync.md §6.2): a file one side moved and the other changed
/// ends up once, at the new path, with the change, instead of twice. When
/// both moved it, this side's name wins (the later). A file the other side
/// added to a folder one side moved lands in the moved folder. Moves made
/// here are done to the folder now; moves to make on the remote are
/// returned (from → to) and `theirs` is rewritten as if they were made.
/// `base` follows so the file still merges three ways.
fn follow_moves(folder: &dyn Folder, base: &mut BTreeMap<String, Sha>, ours: &mut BTreeMap<String, Sha>, theirs: &mut BTreeMap<String, Sha>, out: &mut Outcome) -> Result<Vec<(String, String)>> {
    let (mine, other) = (moves(base, ours), moves(base, theirs));
    let (mine_dirs, other_dirs) = (folder_moves(base, ours, &mine), folder_moves(base, theirs, &other));
    let mut remote = vec![];
    let mut local = vec![];
    for (from, to) in &other {
        // Moved there, changed (and not moved) here: move it here too.
        if mine.contains_key(from) || ours.contains_key(to) { continue }
        if let Some(l) = ours.get(from) && Some(l) != base.get(from) { local.push((from.clone(), to.clone())) }
    }
    for (d, d2) in &other_dirs {
        let pre = format!("{d}/");
        for p in ours.keys().filter(|p| p.starts_with(&pre) && !base.contains_key(*p) && !theirs.contains_key(*p)) {
            let to = format!("{d2}/{}", &p[pre.len()..]);
            if !ours.contains_key(&to) && !theirs.contains_key(&to) { local.push((p.clone(), to)) }
        }
    }
    for (from, to) in local {
        let Some(sha) = ours.get(&from).cloned() else { continue };
        // Saved while it moves: moved again, as it is now. Another file there by now: each stays where it is.
        let mut was = None;
        let moved = loop {
            let text = folder.read(&from)?;
            if was.as_ref() == Some(&text) { break true }
            if !folder.write_over(&to, &text, was.as_deref(), false, &mut |l| folder.write(&free_name(folder, &to, &HashSet::new()), l))? { break false }
            was = Some(text);
        };
        if !moved { continue }
        folder.remove(&from)?;
        ours.remove(&from);
        ours.insert(to.clone(), sha);
        if let Some(b) = base.remove(&from) { base.insert(to.clone(), b); }
        out.downloaded.extend([from, to]);
    }
    for (from, to) in &mine {
        if theirs.contains_key(to) { continue }
        // Moved here; there changed, or moved elsewhere: theirs comes here.
        let at = match other.get(from) { Some(t) if t != to && !ours.contains_key(t) => t.clone(), Some(_) => continue, None => from.clone() };
        let Some(r) = theirs.get(&at) else { continue };
        if at == *from && Some(r) == base.get(from) { continue }
        let r = r.clone();
        theirs.remove(&at);
        theirs.insert(to.clone(), r);
        if let Some(b) = base.remove(from) { base.insert(to.clone(), b); }
        remote.push((at, to.clone()));
    }
    for (d, d2) in &mine_dirs {
        let pre = format!("{d}/");
        let added: Vec<String> = theirs.keys().filter(|p| p.starts_with(&pre) && !base.contains_key(*p) && !ours.contains_key(*p)).cloned().collect();
        for p in added {
            let to = format!("{d2}/{}", &p[pre.len()..]);
            if ours.contains_key(&to) || theirs.contains_key(&to) { continue }
            let r = theirs.remove(&p).expect("listed");
            theirs.insert(to.clone(), r);
            remote.push((p, to));
        }
    }
    Ok(remote)
}

/// The folder's synced files by id, reading only those whose size or time changed.
fn scan(folder: &dyn Folder, state: &mut State) -> Result<BTreeMap<String, Sha>> {
    let files = folder.list()?;
    let present: HashSet<&str> = files.iter().map(|f| f.path.as_str()).collect();
    // A conflict copy the person removed is dealt with.
    state.held.retain(|p| present.contains(p.as_str()));
    // A file changed within the last two seconds may change again without its
    // time moving (coarse clocks): read it next time too.
    let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mut out = BTreeMap::new();
    let mut seen = BTreeMap::new();
    // A file left in iCloud (its placeholder here) is as it was last synced: not gone, not changed.
    // One never synced waits until it is downloaded.
    for real in files.iter().filter_map(|f| placeholder(&f.path)) {
        if present.contains(real.as_str()) || !synced(&real) { continue }
        if let Some(sha) = state.files.get(&real) { out.insert(real, sha.clone()); }
    }
    for f in files {
        if !synced(&f.path) || state.held.contains(&f.path) { continue }
        let sha = match state.seen.get(&f.path) {
            Some(s) if f.modified != 0 && s.size == f.size && s.modified == f.modified => s.sha.clone(),
            _ => blob_sha(&folder.read(&f.path)?),
        };
        if f.modified != 0 && now.saturating_sub(f.modified) > 2_000_000_000 {
            seen.insert(f.path.clone(), Seen { size: f.size, modified: f.modified, sha: sha.clone() });
        }
        out.insert(f.path, sha);
    }
    state.seen = seen;
    Ok(out)
}

/// The base of a merge: cached, or fetched by its id.
fn base_blob(dir: &Path, remote: &dyn SyncRemote, sha: &str) -> Result<Vec<u8>> {
    if let Ok(b) = vfs::read(dir.join(BASES).join(sha)) && blob_sha(&b) == sha { return Ok(b) }
    remote.blob(sha)
}

/// [`keep_base`] in a first download's batch: ordered, not synced (a base lost to a power cut is fetched again).
fn keep_base_batched(dir: &Path, o: &Options, path: &str, sha: &str, bytes: &[u8]) {
    if !o.merger.mergeable(path) { return }
    let d = dir.join(BASES);
    if vfs::create_dir_all(&d).is_ok() && !d.join(sha).fs_is_file() { let _ = crate::disk::write_atomic_with(&d.join(sha), bytes, false, crate::disk::Flush::Ordered); }
}

/// A mergeable file's contents kept as a future base.
fn keep_base(dir: &Path, o: &Options, path: &str, sha: &str, bytes: &[u8]) {
    if !o.merger.mergeable(path) { return }
    let d = dir.join(BASES);
    if vfs::create_dir_all(&d).is_ok() && !d.join(sha).fs_is_file() { let _ = crate::disk::write_atomic(&d.join(sha), bytes); }
}

/// `name`, or `name (2)`, `name (3)` … before the extension, whichever is free.
fn free_name(folder: &dyn Folder, name: &str, taken: &HashSet<String>) -> String {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !s.ends_with('/') && !e.contains('/') => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    let free = |n: &str| !folder.exists(n) && !taken.contains(n);
    if free(name) { return name.to_string() }
    (2..).map(|i| format!("{stem} ({i}){ext}")).find(|n| free(n)).expect("a free name")
}

#[cfg(test)]
mod tests;
