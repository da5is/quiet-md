//! Where things are in a library's folder, from its path alone: Quiet's own folder (`quiet_dir`:
//! `INTERNAL` in the library, or an Obsidian vault's in this computer's data), the
//! pictures' and attachments' (`ASSETS`, or `assets/` in a library from before real folders), the
//! file an image or a link names (`image_path_in`, `export_path_in`), and the library this run is on
//! (`active`, set by the store). What the formats need of a library, below the store that keeps it.

use crate::vfs::PathExt as _;
use std::path::{Path, PathBuf};

/// The hidden folder holding the library's own data.
pub const INTERNAL: &str = ".quiet";
/// The hidden folder holding pasted and inserted images and attachments.
pub const ASSETS: &str = ".assets";

/// The folder an Obsidian vault keeps its settings in: what makes a folder a vault.
pub const OBSIDIAN: &str = ".obsidian";

/// The Obsidian vault `dir` is in: the nearest folder, itself or above, holding `.obsidian/`.
pub fn vault_of(dir: &Path) -> Option<PathBuf> { dir.ancestors().find(|d| d.join(OBSIDIAN).fs_is_dir()).map(Path::to_path_buf) }

/// The library this run uses once first launch has picked it.
static ROOT: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// The library this run is on (`store::Store::set_active_dir`); None before one is open.
pub fn active() -> Option<PathBuf> { ROOT.read().unwrap().clone() }

/// `active`, or no folder (an empty path) before a library is open: what an export given no library
/// reads pictures and boards from.
pub fn active_or_none() -> PathBuf { active().unwrap_or_default() }

/// Make `root` the library this run is on.
pub fn set_active(root: &Path) {
    crate::paths::allow_share(&root.to_string_lossy());
    let mut r = ROOT.write().unwrap();
    if r.as_deref() != Some(root) { *r = Some(root.to_path_buf()); }
}

// ------------------------------------------------------------ Quiet's own files about a library

/// Where the libraries opened in this run keep Quiet's own files (`settle`): None in the library, in
/// `INTERNAL`. What was found on opening holds until it is opened again: a folder that becomes a
/// vault meanwhile doesn't have its metadata change places under a store in use.
static KEPT: std::sync::RwLock<std::collections::BTreeMap<PathBuf, Option<PathBuf>>> = std::sync::RwLock::new(std::collections::BTreeMap::new());

/// Quiet's own files about the library at `root` (metadata, the 回收站, history, themes): its
/// `.quiet/`, or for one in an Obsidian vault a folder of its own in this computer's data, so that
/// opening the vault puts nothing in it (docs/design/obsidian-vault.md, D1). Every path to them comes
/// from here. (A library in the layout before real folders keeps them at its top: `flat_at`.)
pub fn quiet_dir(root: &Path) -> PathBuf { apart(root).unwrap_or_else(|| root.join(INTERNAL)) }

/// `quiet_dir` when it is outside the library: an Obsidian vault's.
pub fn apart(root: &Path) -> Option<PathBuf> {
    if let Some(d) = KEPT.read().unwrap().get(root) { return d.clone() }
    find_apart(root)
}

/// `quiet_dir` as the disk has it now, whatever this run found on opening a library there before.
pub(crate) fn kept_at(root: &Path) -> PathBuf { find_apart(root).unwrap_or_else(|| root.join(INTERNAL)) }

/// The library's marker, `format.json`.
pub fn format_file(root: &Path) -> PathBuf { quiet_dir(root).join("format.json") }

/// Whether folder `dir` is there and a library of its own.
pub fn is_library(dir: &Path) -> bool { format_file(dir).fs_is_file() && dir.fs_is_dir() }

/// Whether folder `dir`, found inside or above another library, is one too, as its `.quiet/` says (or this
/// run has it open): asked of every folder on the way, so no more is looked up.
pub fn nested(dir: &Path) -> bool {
    let kept = KEPT.read().unwrap().get(dir).cloned().flatten();
    kept.unwrap_or_else(|| dir.join(INTERNAL)).join("format.json").fs_is_file()
}

/// What a vault's folder in this computer's data says about it: where the vault is, and which folder on the
/// disk, by which one renamed or moved outside Quiet is known again.
#[derive(serde::Serialize, serde::Deserialize)]
struct Whose { path: PathBuf, #[serde(default)] id: Option<crate::file_ids::FileId> }
const WHOSE: &str = "vault.json";

fn real(root: &Path) -> PathBuf { crate::vfs::plain(root.fs_canonicalize().unwrap_or_else(|_| root.to_path_buf())) }
fn file_id(root: &Path) -> Option<crate::file_ids::FileId> { crate::file_ids::of(root, &crate::vfs::metadata(root).ok()?) }
fn vaults(root: &Path) -> PathBuf { crate::app_dirs::kept_about(root).join("vaults") }
fn whose(dir: &Path) -> Option<Whose> { serde_json::from_slice(&crate::vfs::read(dir.join(WHOSE)).ok()?).ok() }

/// Whether the folder `dir` says it is about the vault at `at` (its real path, `id` the folder on the disk
/// there). The same folder on the disk is the vault wherever it was; else the one at the path it names, by any
/// spelling of it or a link left there, unless that is seen to be another folder now: a new vault where a
/// renamed one was. None: it doesn't say (its note never written, or torn).
fn about(dir: &Path, at: &Path, id: Option<&crate::file_ids::FileId>) -> Option<bool> {
    let w = whose(dir)?;
    let known = w.id.as_ref().zip(id);
    if known.is_some_and(|(a, b)| a.same_file(b)) { return Some(true) }
    // (a disk may come back under another number: then only when it was made tells)
    let other = known.is_some_and(|(a, b)| (a.dev == b.dev && a.ino != b.ino) || a.born.zip(b.born).is_some_and(|(a, b)| a != b));
    Some(!other && (w.path == at || real(&w.path) == at))
}

/// `apart`, from the disk. One a vault has had stays its own if `.obsidian/` goes (moved away by a sync for
/// a moment): it never starts a `.quiet/` in the vault instead. The web keeps everything in the library,
/// the only place there that lasts, and so does the layout before real folders.
fn find_apart(root: &Path) -> Option<PathBuf> {
    if cfg!(target_family = "wasm") || (legacy(root) && !root.join(INTERNAL).join("format.json").fs_is_file()) { return None }
    let (all, at) = (vaults(root), real(root));
    let id = file_id(&at);
    let name = crate::hash::blob_sha(at.to_string_lossy().as_bytes())[..16].to_string();
    let own = all.join(&name);
    // One named by this path that doesn't say whose it is can only be this path's.
    if own.join("format.json").fs_is_file() && about(&own, &at, id.as_ref()).unwrap_or(true) { return Some(own) }
    // Under another name: the vault was at another path when it was made, or another vault's has this one's.
    let known = crate::vfs::read_dir(&all).into_iter().flatten().flatten().map(|e| e.path())
        .find(|d| d.extension().is_none() && d.join("format.json").fs_is_file() && about(d, &at, id.as_ref()) == Some(true));
    if known.is_some() { return known }
    vault_of(&at)?;
    // (a name of its own, the same each time it is asked for until it is made)
    let free = |d: &PathBuf| !d.fs_exists() || about(d, &at, id.as_ref()).unwrap_or(!d.join("format.json").fs_is_file());
    std::iter::once(own).chain((2..).map(|n| all.join(format!("{name}-{n}")))).find(free)
}

/// The library at `root` is being opened: where Quiet's own files about it are, from now on. A
/// vault's folder is made, with a copy of what a `.quiet/` in the vault held (an earlier build's:
/// ids, pins, the 回收站; not its history). The vault's own is left as it is, every file of it, and
/// not read again. Warnings for what could not be copied.
pub(crate) fn settle(root: &Path, warnings: &mut Vec<String>) -> std::io::Result<PathBuf> {
    let found = find_apart(root);
    KEPT.write().unwrap().insert(root.to_path_buf(), found.clone());
    let Some(dir) = found else { return Ok(root.join(INTERNAL)) };
    let at = real(root);
    if !dir.join("format.json").fs_is_file() {
        let old = root.join(INTERNAL);
        crate::vfs::create_dir_all(dir.parent().unwrap_or(&dir))?;
        if old.join("format.json").fs_is_file() && !crate::vfs::is_dataless(&old.join("format.json")) {
            // Whole or not at all: a crash midway copies it again.
            let staged = dir.with_extension("tmp");
            let _ = crate::vfs::remove_dir_all(&staged);
            copy_kept(&old, &staged, true, warnings)?;
            note_whose(&staged, at.clone())?;
            let _ = crate::vfs::remove_dir_all(&dir);
            crate::vfs::rename(&staged, &dir)?;
        }
        crate::vfs::create_dir_all(&dir)?;
    }
    if whose(&dir).is_none_or(|w| w.path != at || file_id(&at).is_some_and(|now| !w.id.is_some_and(|was| was.same_file(&now)))) { note_whose(&dir, at)?; }
    Ok(dir)
}

fn note_whose(dir: &Path, at: PathBuf) -> std::io::Result<()> {
    let w = Whose { id: file_id(&at), path: at };
    crate::disk::write_atomic(&dir.join(WHOSE), &serde_json::to_vec_pretty(&w)?).map_err(std::io::Error::other)
}

/// A vault's `.quiet/` as `settle` takes it over: not history, locks and leftovers, nor links.
fn copy_kept(from: &Path, to: &Path, top: bool, warnings: &mut Vec<String>) -> std::io::Result<()> {
    crate::vfs::create_dir_all(to)?;
    for e in crate::vfs::read_dir(from)? {
        let e = e?;
        let (name, kind) = (e.file_name(), e.file_type()?);
        if top && matches!(name.to_str(), Some("history" | "history-trash" | "objects" | "moving" | ".lock" | ".gitignore")) || name.to_string_lossy().starts_with("before-folders") { continue }
        let (a, b) = (e.path(), to.join(&name));
        if kind.is_dir() { copy_kept(&a, &b, false, warnings)?; continue }
        if !kind.is_file() { continue }
        let r = if crate::vfs::is_dataless(&a) { Err(std::io::Error::other("not downloaded")) } else { crate::vfs::copy(&a, &b).map(|_| ()) };
        if let Err(e) = r { warnings.push(format!("{}: {e}", a.display())); }
    }
    Ok(())
}

/// The library opened at `from` is at `to` now (renamed by Quiet): a vault's folder goes by its new
/// path. Where it can't be moved it stays, and is found by what it says (`Whose`).
pub(crate) fn moved(from: &Path, to: &Path) {
    let Some(was) = KEPT.write().unwrap().remove(from) else { return };
    let now = was.map(|dir| {
        let at = real(to);
        let own = vaults(to).join(&crate::hash::blob_sha(at.to_string_lossy().as_bytes())[..16]);
        let dir = if !own.fs_exists() && crate::vfs::rename(&dir, &own).is_ok() { own } else { dir };
        let _ = note_whose(&dir, at);
        dir
    });
    KEPT.write().unwrap().insert(to.to_path_buf(), now);
}

/// The file at `rel` (as the library names it, with `/`) in the library at `root`: Quiet's own files and
/// what waits in `.assets/` where they are kept, everything else in the folder.
pub fn place(root: &Path, rel: &str) -> PathBuf {
    let (first, rest) = rel.split_once('/').unwrap_or((rel, ""));
    let base = match first {
        INTERNAL => apart(root),
        // (pictures an earlier build, or a vault of Quiet's own pages, keeps in the vault are read there)
        ASSETS => apart(root).map(|d| d.join(ASSETS)).filter(|d| rest.is_empty() || d.join(rest).fs_exists() || !root.join(rel).fs_exists()),
        _ => None,
    };
    match base { Some(d) if rest.is_empty() => d, Some(d) => d.join(rest), None => root.join(rel) }
}

/// A relative source as a page wrote it (either separator) as the file it names in library `root` (`place`).
pub fn source_in(root: &Path, src: &str) -> PathBuf {
    if crate::paths::is_absolute_anywhere(src) || crate::paths::parts(src).next() != Some(ASSETS) { return crate::paths::resolve(src, root) }
    crate::paths::lexical(&place(root, &crate::paths::parts(src).collect::<Vec<_>>().join("/")))
}

/// `place`'s other way: a file of the library at `root` as it names it (`paths::portable_in`), None outside it.
pub fn name_in(path: &Path, root: &Path) -> Option<String> {
    crate::paths::portable_in(path, root).or_else(|| crate::paths::portable_in(path, &apart(root)?.join(ASSETS)).map(|r| format!("{ASSETS}/{r}")))
}

/// A library from before real folders (`format.json` at its top, or `index.json` and `docs/`).
pub fn legacy(root: &Path) -> bool {
    root.join("format.json").fs_is_file() || (root.join("index.json").fs_is_file() && root.join("docs").fs_is_dir())
}

/// Whether the library at `root` is still laid out as before real folders.
pub fn flat_at(root: &Path) -> bool { legacy(root) && !format_file(root).fs_is_file() }

/// Whether folder `name` is a page's own pictures and attachments (`<name>.assets`, store/doc_assets.rs;
/// Typora names a Markdown file's so too): never shown in a folder, as `.assets` is not, and always
/// synced. Not `.assets` itself, the top-level folder's.
pub fn is_assets_dir(name: &str) -> bool { name.len() > 7 && !name.starts_with('.') && name.get(name.len() - 7..).is_some_and(|e| e.eq_ignore_ascii_case(".assets")) }

/// A file the asset sweep names (`Store::unused_assets_at`: `x.png` in `.assets/`, or `工作/周报.assets/x.png`
/// in a page's own folder) as its path from the top-level folder.
pub fn asset_path(name: &str) -> String {
    if name.split('/').rev().skip(1).any(is_assets_dir) { name.to_string() } else { format!("{ASSETS}/{name}") }
}

/// Where new images and attachments go in library `root`: for a vault, a place to wait in until a page
/// showing them is saved (they are copied to its attachments folder then), and what is only a cache.
pub fn assets_in(root: &Path) -> PathBuf { if flat_at(root) { root.join("assets") } else { apart(root).unwrap_or_else(|| root.to_path_buf()).join(ASSETS) } }

/// The file an image block's source names in library `root`.
pub fn image_path_in(root: &Path, src: &str) -> Option<PathBuf> {
    crate::paths::allow_share(&root.to_string_lossy());
    // On a server not asked for: only the library's own copy, if it moved here from there.
    if crate::paths::blocked_share(src) { return in_assets(root, src) }
    // `file://` decoded, without the `?lastModify=…` Obsidian adds (`markdown::file_url`).
    let p = crate::paths::file_url(src).unwrap_or_else(|| PathBuf::from(src));
    if p.fs_is_absolute() {
        return Some(moved_asset(root, &p).unwrap_or(p));
    }
    // Another system's absolute path: the same file in this library's images folder.
    if crate::paths::is_absolute_anywhere(src) { return in_assets(root, src) }
    // Relative to the library (`.assets/…`, either separator); not a URI or a cloud token.
    (!src.is_empty() && !src.contains(':') && src.contains(['/', '\\'])).then(|| source_in(root, src))
}

/// Pages from before docs/FORMAT.md's path rule keep images and attachments by
/// absolute path (pasted ones too), so one that is gone may just have moved with the library: `assets/` became
/// `.assets/` in the move to real folders (#213), or the library itself was
/// moved. The same file in this library's images folder, when it is there.
pub fn moved_asset(root: &Path, p: &Path) -> Option<PathBuf> {
    if p.fs_exists() { return None; }
    in_assets(root, &p.to_string_lossy())
}

/// The file an absolute path `written` names (this system's or another's: either
/// separator) as it is in the library at `root`'s images folder, when it is there:
/// the part after its last `assets` / `.assets` folder.
pub fn in_assets(root: &Path, written: &str) -> Option<PathBuf> {
    let parts: Vec<&str> = crate::paths::parts(written).collect();
    let dirs = [Some(assets_in(root)), apart(root).map(|_| root.join(ASSETS))];
    // The last folder so named that leads to a file; a file may be named `assets` itself.
    (0..parts.len()).rev().filter(|&i| matches!(parts[i], "assets" | ".assets")).find_map(|i| {
        let rest = &parts[i + 1..];
        if rest.is_empty() || rest.contains(&"..") { return None; }
        // On the web a picture not shown yet is still in OPFS (`vfs::lazy`): there all the same.
        dirs.iter().flatten().map(|d| rest.iter().fold(d.clone(), |p, s| p.join(s))).find(|q| q.fs_exists() || crate::vfs::lazy(q))
    })
}

/// The file `src` names, when it is in library `root` (after links are followed): what an export may copy.
pub fn export_path_in(root: &std::path::Path, src: &str) -> Option<PathBuf> {
    crate::paths::allow_share(&root.to_string_lossy());
    if crate::paths::blocked_share(src) { return in_assets(root, src) }
    let waiting = apart(root).and_then(|d| d.join(ASSETS).fs_canonicalize().ok());
    let place = source_in(root, src);
    let root = root.fs_canonicalize().ok()?;
    let url = crate::paths::file_url(src);
    let raw = url.as_deref().unwrap_or(std::path::Path::new(src));
    let path = if raw.fs_is_absolute() { moved_asset(&root, raw).unwrap_or_else(|| raw.to_path_buf()) } else if url.is_none() && waiting.is_some() { place } else { root.join(raw) }.fs_canonicalize().ok()?;
    ((path.starts_with(root) || waiting.is_some_and(|w| path.starts_with(w))) && path.fs_is_file()).then_some(path)
}

/// Characters no file name may hold on macOS or Windows, and what stands in for them.
const ILLEGAL: [(char, char); 9] = [('/', '／'), ('\\', '＼'), (':', '：'), ('*', '＊'), ('?', '？'), ('"', '＂'), ('<', '＜'), ('>', '＞'), ('|', '｜')];
/// Longest name kept, in bytes, before the ` (2)` suffix and the extension.
const NAME_BYTES: usize = 120;

/// A title as a file or folder name (no extension): illegal characters become
/// their full-width forms, control characters spaces; no leading `.`, no
/// trailing dot or space (Windows drops them), Windows device names get a
/// `_`, and at most 120 bytes. Empty: `model::untitled()`.
pub fn file_name_for(title: &str) -> String {
    let mut s: String = title.chars().map(|c| match ILLEGAL.iter().find(|(a, _)| *a == c) {
        Some((_, b)) => *b,
        None if c.is_control() => ' ',
        None => c,
    }).collect();
    s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let s = s.trim_start_matches(['.', ' ']).trim_end_matches(['.', ' ']);
    let mut s = if s.is_empty() { crate::model::untitled().to_string() } else { s.to_string() };
    if s.len() > NAME_BYTES {
        let mut end = NAME_BYTES;
        while !s.is_char_boundary(end) { end -= 1; }
        s.truncate(end);
        s = s.trim_end_matches(['.', ' ']).to_string();
    }
    if device_name(&s) { s.insert(s.find('.').unwrap_or(s.len()), '_'); }
    s
}

/// A file or folder name Windows keeps for a device, whatever its extension: `CON`, `nul.md`, `Com1.txt`.
pub fn device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit() && stem.as_bytes()[3] != b'0')
}

/// A part of an attachment's name: what Windows doesn't take, and what a `[[…]]` would read as its end, a `-`.
pub(crate) fn clean(s: &str) -> String { s.chars().map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '[' | ']' | '#' | '^') || c.is_control() { '-' } else { c }).collect() }

/// `<note>-<stem>`, the vault's template, no longer than a file's name may be.
pub(crate) fn attachment_stem(note: &str, stem: &str) -> String {
    let mut s = format!("{}-{}", clean(note).trim(), clean(stem).trim()).trim_start_matches('.').trim_end_matches(['.', ' ']).to_string();
    while s.len() > 200 { s.pop(); }
    s.trim_end_matches(['.', ' ']).to_string()
}

const GITIGNORE_START: &str = "# >>> Quiet.md（自动生成，请勿修改这一段）";
const GITIGNORE_END: &str = "# <<< Quiet.md";
/// What a clone of the repository should leave alone (2.4); mostly older
/// layouts' local files, since FORMAT 5 keeps them outside the library.
const GITIGNORE: &[&str] = &[
    ".quiet/.lock", ".quiet/index.json", ".quiet/index.json.bak", ".quiet/*.corrupt-*", ".quiet/settings.json",
    ".quiet/history/", ".quiet/history-trash/", ".quiet/before-folders-*/", ".quiet/trash/index.json", ".quiet/trash/index.json.v5", ".assets/thumbs/",
    ".quiet/meta/*.json.single", ".quiet/meta/*.tmp/", ".quiet/moving/", ".quiet/removed-assets/", ".quiet/migration.json", ".quiet/migration.json.rejected",
    "*.sqlite-journal", "*.tmp", ".DS_Store", "Thumbs.db",
];

/// `.quiet/.gitignore`, written once when a library is made: `GITIGNORE`'s
/// rules for `.quiet/` and for any folder, so a vault already in git (an
/// Obsidian one) keeps Quiet's local files out without a rule of its own.
pub fn quiet_gitignore() -> String {
    let rules = GITIGNORE.iter().filter_map(|r| r.strip_prefix(".quiet/").or((!r.contains('/')).then_some(*r)));
    format!("# Quiet.md：本机文件，不进 git\n{}\n", rules.collect::<Vec<_>>().join("\n"))
}

/// `.gitignore` with Quiet's marked part put in or brought up to date;
/// everything outside the markers stays as the person wrote it.
pub fn gitignore(existing: &str) -> String {
    let block = format!("{GITIGNORE_START}\n{}\n{GITIGNORE_END}\n", GITIGNORE.join("\n"));
    let lines: Vec<&str> = existing.split_inclusive('\n').collect();
    let start = lines.iter().position(|l| l.trim_end().starts_with("# >>> Quiet.md"));
    let Some(start) = start else {
        if existing.is_empty() { return block }
        let sep = if existing.ends_with("\n\n") { "" } else if existing.ends_with('\n') { "\n" } else { "\n\n" };
        return format!("{existing}{sep}{block}");
    };
    // No end marker: the part runs to the end.
    let end = lines[start..].iter().position(|l| l.trim_end().starts_with(GITIGNORE_END)).map_or(lines.len(), |i| start + i + 1);
    format!("{}{block}{}", lines[..start].concat(), lines[end..].concat())
}

/// Version of the on-disk layout, kept in `.quiet/format.json`. Bump it when
/// a change would make older builds misread the library. 4: real folders,
/// files named by title, internal data in `.quiet/`. 5: what the files
/// cannot say split by device, `.quiet/meta/<device id>.json` (`meta.rs`).
pub const FORMAT: u32 = 6;
