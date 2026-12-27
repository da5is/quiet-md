//! The files of a library folder as sync and the local history see them: which are synced
//! ([`synced`]: documents, pictures and attachments, the shared parts of `.quiet/`), what stands for
//! an empty folder ([`FOLDER_MARK`]) or an iCloud placeholder ([`placeholder`]), and the listing
//! itself ([`list`]). Below the sync engine (`remote::engine`), which carries them to a remote.

use crate::library_paths::{INTERNAL, apart, assets_in, place};
use crate::vfs::{self, KindExt, PathExt};
use std::path::{Path, PathBuf};

/// A file beside a folder's documents that is none: its name, its size, nothing read of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtherFile { pub path: PathBuf, pub name: String, pub size: u64 }

/// The files right in `dir` that no list of documents or pictures has (Word, Excel, PowerPoint, PDF, …),
/// by name. Only the folder is read: a file still online stays there.
pub fn others_in(dir: &Path) -> Vec<OtherFile> {
    const LISTED: usize = 10_000;
    let Ok(all) = vfs::read_dir(dir) else { return vec![] };
    let mut out: Vec<OtherFile> = all.flatten().take(LISTED).filter_map(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        // `~$Plan.docx`: Word's own while the file is open
        if name.starts_with(['.', '~']) || !crate::doc_kind::names_other_file(&name) || !e.file_type().is_ok_and(|t| t.is_file()) { return None }
        Some(OtherFile { path: e.path(), size: e.metadata().map(|m| m.len()).unwrap_or(0), name })
    }).collect();
    out.sort_by(|a, b| crate::natural::cmp(&a.name, &b.name).then_with(|| a.name.cmp(&b.name)));
    out
}

/// The file an iCloud placeholder stands for: `.<name>.icloud` is `<name>`, its contents left in
/// iCloud ("Optimize Mac Storage", macOS 13 and earlier; later ones keep the name and fetch on read).
/// Never uploaded itself, and never taken as its file gone ([`scan`]).
pub fn placeholder(path: &str) -> Option<String> {
    let (dir, name) = path.rsplit_once('/').map_or(("", path), |(d, n)| (d, n));
    let real = name.strip_prefix('.')?.strip_suffix(".icloud").filter(|r| !r.is_empty())?;
    Some(if dir.is_empty() { real.to_string() } else { format!("{dir}/{real}") })
}

/// Whether `path` (relative to the library, with `/`) is a file Quiet
/// manages and so goes to the remote (D10): what a folder lists or a page shows,
/// by the app's one list of file types (`crate::shown`: documents, and the pictures
/// and PDFs pages show wherever they are, an Obsidian vault's `attachments/` as much
/// as `.assets/`), `.assets/` but its thumbnails, and the shared parts of `.quiet/`
/// (format, per-device metadata, trash, themes). Never the history (D3), locks,
/// temporary files, system litter, folders that never hold notes (`node_modules` …,
/// `shown::skips_name`) or anything in a folder of another app (`.git/`, `.obsidian/` …)
/// but an Obsidian vault's `.obsidian/app.json`: where the vault keeps attachments, and
/// what makes `![[…]]` look for them across the whole vault on the other device too.
pub fn synced(path: &str) -> bool {
    if placeholder(path).is_some() { return false }
    if let Some(dir) = marked_folder(path) { return !dir.split('/').any(|p| p.starts_with('.') || crate::shown::skips_name(p)) }
    let parts: Vec<&str> = path.split('/').collect();
    let name = parts[parts.len() - 1];
    if matches!(name, ".DS_Store" | "Thumbs.db" | "desktop.ini") || [".lock", ".tmp", ".sqlite-journal"].iter().any(|s| name.ends_with(s)) { return false }
    match parts[..] {
        [".gitignore"] => true,
        [".quiet", "format.json"] => true,
        // FORMAT 5's whole file per device; FORMAT 6's shards in a folder per
        // device. Not a conversion's `<id>.tmp/` or the `<id>.json.single` it keeps.
        [".quiet", "meta", file] => file.ends_with(".json"),
        [".quiet", "meta", dev, file] => !dev.ends_with(".tmp") && file.ends_with(".json"),
        // Markdown pages' 评论, a folder per device (comments.md 3).
        [".quiet", "comments", dev, file] => !dev.ends_with(".tmp") && file.ends_with(".json"),
        // FORMAT 5's shared trash index and the copy FORMAT 6 keeps of it are this computer's.
        [".quiet", "trash", "index.json" | "index.json.v5"] => false,
        [".quiet", "trash" | "themes", _, ..] => true,
        [".quiet", ..] => false,
        [".assets", "thumbs", ..] => false,
        [".assets", _, ..] => true,
        // A page's own pictures and attachments (`周报.assets/`, store/doc_assets.rs), all of them, as `.assets/`'s.
        _ if parts[..parts.len() - 1].iter().any(|p| crate::library_paths::is_assets_dir(p)) => !parts.iter().any(|p| p.starts_with('.') || crate::shown::skips_name(p)),
        [.., ".obsidian", "app.json"] => !parts[..parts.len() - 2].iter().any(|p| p.starts_with('.') || crate::shown::skips_name(p)),
        _ => !parts.iter().any(|p| p.starts_with('.') || crate::shown::skips_name(p)) && (is_document(name) || crate::shown::is_attachment(name)),
    }
}

/// An empty folder goes to the remote as this file in it (`<folder>/.quiet-folder`, empty), so the
/// folder is there on every device: git and the cloud keep files, not folders. On disk there is
/// no such file ([`Dir`] lists one for each empty folder, writing it makes the folder, removing it
/// takes the folder away if it is still empty); builds before it skip the name (a dot), leaving
/// the remote's as it is.
pub const FOLDER_MARK: &str = ".quiet-folder";

/// The folder `path` marks ([`FOLDER_MARK`]), if it is one's mark.
pub fn marked_folder(path: &str) -> Option<&str> { path.strip_suffix(FOLDER_MARK)?.strip_suffix('/').filter(|d| !d.is_empty()) }

/// What a folder may hold and still be empty: what the system leaves (Finder's, Explorer's).
pub(crate) fn litter(name: &str) -> bool { matches!(name, ".DS_Store" | "Thumbs.db" | "desktop.ini") }

/// A folder nothing under which is synced, so a scan need not go in.
pub(crate) fn skipped_dir(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    match parts[..] {
        [".quiet", "meta", dev, ..] if dev.ends_with(".tmp") => true,
        [".quiet"] | [".assets"] | [".quiet", "meta" | "trash" | "themes" | "comments", ..] => false,
        [".assets", "thumbs", ..] => true,
        [".assets", ..] => false,
        // An Obsidian vault's settings, for its `app.json` alone.
        [.., ".obsidian"] => parts[..parts.len() - 1].iter().any(|p| p.starts_with('.') || crate::shown::skips_name(p)),
        _ => parts.iter().any(|p| p.starts_with('.') || crate::shown::skips_name(p)),
    }
}

/// A document a folder lists (`doc_kind::LIBRARY_FILES`, `.markdown` and `.mdown` too).
pub(crate) fn is_document(name: &str) -> bool { crate::doc_kind::kind_of_name(name).is_some() }

/// A file in the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Local {
    pub path: String,
    pub size: u64,
    /// Last modified, in nanoseconds since 1970; 0 when unknown.
    pub modified: u128,
}

/// Every file of the folder at `root` that sync may take (it lists more; [`synced`] picks), and a
/// [`FOLDER_MARK`] for each empty folder; an error names the folder that could not be read. A vault's
/// `.quiet/` is the one kept apart from it (`library_paths::quiet_dir`), under the same names.
pub fn list(root: &Path) -> Result<Vec<Local>, String> {
    fn local(dir: &Path, e: std::io::Error) -> String { format!("{}: {e}", dir.display()) }
    fn walk(dir: &Path, rel: &str, apart: bool, out: &mut Vec<Local>) -> Result<(), String> {
        let mut empty = !rel.is_empty();
        for e in vfs::read_dir(dir).map_err(|e| local(dir, e))? {
            let e = e.map_err(|e| local(dir, e))?;
            if !e.file_name().to_str().is_some_and(litter) { empty = false }
            let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
            let path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let kind = e.file_type().map_err(|e| local(dir, e))?;
            // A link the user made to a document's file (`store::links`) goes as that file; one
            // to a folder, to nothing or to a file the library doesn't list is left.
            if kind.is_symlink() {
                // Not in `.quiet`, `.assets` and the like: a link there is not one the user made.
                let user = !path.split('/').any(|p| p.starts_with('.'));
                if user && crate::doc_kind::DocKind::of_name(&path).is_some() && let Ok(m) = vfs::metadata(e.path()) && m.is_file() {
                    let modified = m.modified().ok().and_then(|t| t.duration_since(web_time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
                    out.push(Local { path, size: m.len(), modified });
                }
                continue
            }
            if kind.fs_is_dir() {
                if !skipped_dir(&path) && !(apart && path == INTERNAL) { walk(&e.path(), &path, apart, out)? }
            } else if let Ok(m) = e.metadata() {
                let modified = m.modified().ok().and_then(|t| t.duration_since(web_time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
                out.push(Local { path, size: m.len(), modified });
            }
        }
        // An empty folder: its mark, read every time (it is nothing to read).
        if empty { out.push(Local { path: format!("{rel}/{FOLDER_MARK}"), size: 0, modified: 0 }) }
        Ok(())
    }
    let mut out = vec![];
    let own = apart(root);
    walk(root, "", own.is_some(), &mut out)?;
    if let Some(d) = own {
        if d.fs_is_dir() { walk(&d, INTERNAL, false, &mut out)? }
        // (what waits in its `.assets/`, beside any the vault has: one of a name is the one read, `place`)
        let assets = assets_in(root);
        let mut waiting = vec![];
        if assets.fs_is_dir() { walk(&assets, crate::library_paths::ASSETS, false, &mut waiting)? }
        out.retain(|l| !waiting.iter().any(|w| w.path == l.path));
        out.extend(waiting);
    }
    Ok(out)
}

// ------------------------------------------------------------ writing into the folder

pub(crate) fn stub_of(path: &str) -> String {
    let (dir, name) = path.rsplit_once('/').map_or(("", path), |(d, n)| (d, n));
    if dir.is_empty() { format!(".{name}.icloud") } else { format!("{dir}/.{name}.icloud") }
}

fn local(path: &Path, e: impl std::fmt::Display) -> String { format!("{}: {e}", path.display()) }

/// An empty folder's mark coming in ([`FOLDER_MARK`]): the folder, and no file. False for
/// anything else (a mark with something in it is a file someone put there, kept as it is).
pub(crate) fn make_folder(root: &Path, path: &str, bytes: &[u8]) -> Result<bool, String> {
    let Some(d) = marked_folder(path).filter(|_| bytes.is_empty()) else { return Ok(false) };
    let d = root.join(d);
    vfs::create_dir_all(&d).map_err(|e| local(&d, e))?;
    Ok(true)
}

/// Where the file at `path` is written: its folders made, an iCloud placeholder standing for it
/// gone first (or iCloud keeps both, `name 2`; its file was unchanged here, so what iCloud held is
/// what replaces it), and for a link the file it leads to, the link staying (`links`).
pub fn landing(root: &Path, path: &str) -> Result<PathBuf, String> {
    let p = place(root, path);
    if let Some(dir) = p.parent() { vfs::create_dir_all(dir).map_err(|e| local(dir, e))? }
    let stub = place(root, &stub_of(path));
    if stub.fs_is_file() { let _ = vfs::remove_file(&stub); }
    crate::links::contents(&p).map_err(|e| local(&p, e))
}

/// `bytes` written at `path`, whole or not at all, making the folders it needs (a [`FOLDER_MARK`]:
/// the folder). `batched`: ordered before its rename (a power cut leaves no file or the whole one,
/// never a torn one) without waiting for the drive, which the batch's settle does once.
pub fn write(root: &Path, path: &str, bytes: &[u8], batched: bool) -> Result<(), String> {
    if make_folder(root, path, bytes)? { return Ok(()) }
    let p = landing(root, path)?;
    if batched { crate::disk::write_atomic_with(&p, bytes, false, crate::disk::Flush::Ordered) } else { crate::disk::write_atomic(&p, bytes) }.map_err(|e| local(&p, e))
}

/// `bytes` over the file at `path`, read as `was` (None: there was none), never over anything else: an error
/// (`disk::Changed`), nothing written. What it replaced unseen is in what comes back (`disk::write_over`).
pub(crate) fn write_over(root: &Path, path: &str, bytes: &[u8], was: Option<&[u8]>) -> anyhow::Result<crate::disk::Swapped> {
    let p = landing(root, path).map_err(anyhow::Error::msg)?;
    crate::disk::write_over(&p, bytes, was, true, crate::disk::Flush::Full)
}

/// [`write_over`] for sync: false when the file isn't as it was read (`was`). What it replaced unseen goes to `late`,
/// and its backup goes once that kept it. `batched`: as [`write`]; `fill` hands on the contents, in pieces.
pub(crate) fn put_over(root: &Path, path: &str, fill: &mut dyn FnMut(&mut dyn std::io::Write) -> std::io::Result<()>, was: Option<&[u8]>, batched: bool, late: &mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<bool, String> {
    let p = landing(root, path)?;
    let flush = if batched { crate::disk::Flush::Ordered } else { crate::disk::Flush::Full };
    let done = match crate::disk::write_over_stream(&p, fill, was, !batched, flush) {
        Err(e) if e.is::<crate::disk::Changed>() => return Ok(false),
        r => r.map_err(|e| local(&p, format!("{e:#}")))?,
    };
    if let Some(l) = &done.late { late(l).map_err(|e| format!("{e} ({})", done.backup.as_deref().unwrap_or(&p).display()))?; }
    done.forget();
    Ok(true)
}

/// The file or folder `from` spelled `to`, on a disk that takes both for one name. Refused where they are two
/// (a folder listing both), or when the disk keeps the old spelling.
pub fn respell(root: &Path, from: &str, to: &str) -> Result<(), String> {
    let (a, b) = (place(root, from), place(root, to));
    let named = |p: &Path| vfs::read_dir(p.parent().unwrap_or(root)).into_iter().flatten().flatten().any(|e| Some(e.file_name().as_os_str()) == p.file_name());
    if a.parent() != b.parent() || !named(&a) || named(&b) { return Err(local(&b, "not another spelling of it")) }
    vfs::rename(&a, &b).map_err(|e| local(&a, e))?;
    if named(&b) { Ok(()) } else { Err(local(&b, "kept its spelling")) }
}

/// The file at `path` gone, and folders left empty with it, unless they are to stay ([`FOLDER_MARK`]:
/// written after the round's removals). A mark removed takes its folder if nothing but litter is left in it.
pub fn remove(root: &Path, path: &str) -> Result<(), String> {
    let p = place(root, path);
    if let Some(d) = marked_folder(path) && !p.fs_exists() {
        let d = root.join(d);
        let left: Vec<_> = vfs::read_dir(&d).into_iter().flatten().flatten().collect();
        if !left.iter().all(|e| e.file_name().to_str().is_some_and(litter)) { return Ok(()) }
        for e in left { let _ = vfs::remove_file(e.path()); }
    }
    let stub = place(root, &stub_of(path));
    if stub.fs_is_file() { let _ = vfs::remove_file(&stub); }
    match vfs::remove_file(&p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(local(&p, e)),
        _ => {}
    }
    let mut dir = p.parent();
    while let Some(d) = dir && d != root && vfs::remove_dir(d).is_ok() { dir = d.parent() }
    Ok(())
}

#[cfg(test)]
mod other_file_tests {
    use super::*;
    /// Office files and PDFs by name, with their sizes; no page, picture, folder or lock file of Word's.
    #[test]
    fn the_files_that_are_no_documents() {
        let d = crate::vfs::TestDir::new("quiet-others");
        for (n, t) in [("Plan 10.docx", "1234"), ("Plan 2.DOCX", "12"), ("Costs.xlsx", ""), ("Talk.pptx", "x"), ("Scan.pdf", "x"), ("Note.md", "x"), ("Page.html", "x"), ("photo.png", "x"), ("~$Plan 2.docx", "x"), (".hidden.docx", "x"), ("v1.2", "x")] { std::fs::write(d.join(n), t).unwrap(); }
        std::fs::create_dir(d.join("Old.docx")).unwrap();
        let got: Vec<(String, u64)> = others_in(&d).into_iter().map(|f| (f.name, f.size)).collect();
        assert_eq!(got, [("Costs.xlsx".to_string(), 0), ("Plan 2.DOCX".into(), 2), ("Plan 10.docx".into(), 4), ("Scan.pdf".into(), 1), ("Talk.pptx".into(), 1)]);
        assert!(others_in(&d.join("gone")).is_empty());
    }
}
