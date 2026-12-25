//! Where things are in a library's folder, from its path alone: Quiet's own folder (`INTERNAL`), the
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

/// A library from before real folders (`format.json` at its top, or `index.json` and `docs/`).
pub fn legacy(root: &Path) -> bool {
    root.join("format.json").fs_is_file() || (root.join("index.json").fs_is_file() && root.join("docs").fs_is_dir())
}

/// Whether the library at `root` is still laid out as before real folders.
pub fn flat_at(root: &Path) -> bool { !root.join(INTERNAL).join("format.json").fs_is_file() && legacy(root) }

/// Whether folder `name` is a page's own pictures and attachments (`<name>.assets`, store/doc_assets.rs;
/// Typora names a Markdown file's so too): never shown in a folder, as `.assets` is not, and always
/// synced. Not `.assets` itself, the top-level folder's.
pub fn is_assets_dir(name: &str) -> bool { name.len() > 7 && !name.starts_with('.') && name.get(name.len() - 7..).is_some_and(|e| e.eq_ignore_ascii_case(".assets")) }

/// A file the asset sweep names (`Store::unused_assets_at`: `x.png` in `.assets/`, or `工作/周报.assets/x.png`
/// in a page's own folder) as its path from the top-level folder.
pub fn asset_path(name: &str) -> String {
    if name.split('/').rev().skip(1).any(is_assets_dir) { name.to_string() } else { format!("{ASSETS}/{name}") }
}

/// Where images and attachments are in library `root`.
pub fn assets_in(root: &Path) -> PathBuf { root.join(if flat_at(root) { "assets" } else { ASSETS }) }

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
    (!src.is_empty() && !src.contains(':') && src.contains(['/', '\\'])).then(|| crate::paths::resolve(src, root))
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
    let dir = assets_in(root);
    // The last folder so named that leads to a file; a file may be named `assets` itself.
    (0..parts.len()).rev().filter(|&i| matches!(parts[i], "assets" | ".assets")).find_map(|i| {
        let rest = &parts[i + 1..];
        if rest.is_empty() || rest.contains(&"..") { return None; }
        // On the web a picture not shown yet is still in OPFS (`vfs::lazy`): there all the same.
        Some(rest.iter().fold(dir.clone(), |p, s| p.join(s))).filter(|q| q.fs_exists() || crate::vfs::lazy(q))
    })
}

/// The file `src` names, when it is in library `root` (after links are followed): what an export may copy.
pub fn export_path_in(root: &std::path::Path, src: &str) -> Option<PathBuf> {
    crate::paths::allow_share(&root.to_string_lossy());
    if crate::paths::blocked_share(src) { return in_assets(root, src) }
    let root = root.fs_canonicalize().ok()?;
    let url = crate::paths::file_url(src);
    let raw = url.as_deref().unwrap_or(std::path::Path::new(src));
    let path = if raw.fs_is_absolute() { moved_asset(&root, raw).unwrap_or_else(|| raw.to_path_buf()) } else { root.join(raw) }.fs_canonicalize().ok()?;
    (path.starts_with(root) && path.fs_is_file()).then_some(path)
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
