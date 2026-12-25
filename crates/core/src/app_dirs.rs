//! Where Quiet keeps its own files on this computer: settings, the folder list, logs, caches,
//! cloud sync's state. The system's app-data and cache folders, unless the program is portable
//! (#565): a `portable.txt` beside it (Windows' ZIP, a Scoop install) keeps all of that in a
//! `data` folder beside it instead, and nothing in %APPDATA% / %LOCALAPPDATA%.

use crate::vfs::PathExt;
use std::path::{Path, PathBuf};

/// The marker beside the program that makes it portable.
pub const MARKER: &str = "portable.txt";

/// `<program folder>/data` when the program is portable.
pub fn portable() -> Option<PathBuf> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        if cfg!(test) { return None }
        let exe = std::env::current_exe().ok()?;
        let dir = exe.parent()?;
        dir.join(MARKER).is_file().then(|| dir.join("data"))
    }).clone()
}

/// The system's local app data (`dirs::data_local_dir`), or the portable `data`.
pub fn data_local() -> Option<PathBuf> { portable().or_else(dirs::data_local_dir) }

/// The system's cache folder (`dirs::cache_dir`), or the portable `data/cache`.
pub fn cache() -> Option<PathBuf> { portable().map(|d| d.join("cache")).or_else(dirs::cache_dir) }

/// A short stable name for a library folder, for data kept about it elsewhere:
/// a lone `Store`'s (tests, `QUIET_MD_HOME`). A top-level folder's is its key in
/// `folders.json` instead, which a rename leaves alone (`Store::open_at_as`).
pub fn library_key(root: &Path) -> String {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    root.hash(&mut hash);
    format!("{:016x}", hash.finish())
}

/// The application data folder `local_file_for` uses; `root` empty: this
/// computer's. A scripted run with `QUIET_MD_HOME` gets a temporary one of
/// its own, by that home: its own device (`meta::device`), cloud session and
/// sync state, so a scratch home (the app's or the CLI's) is never this
/// computer, nor the same device as another scratch home.
pub(crate) fn local_base(root: &Path) -> PathBuf {
    let tmp = crate::vfs::temp_dir();
    if root.as_os_str().is_empty() && let Some(home) = std::env::var_os("QUIET_MD_HOME").filter(|h| !h.is_empty()) {
        let home = PathBuf::from(home);
        return tmp.join("quiet-md-local").join("homes").join(library_key(&home.fs_canonicalize().unwrap_or(home)));
    }
    if cfg!(test) || in_temp(root) { tmp.join("quiet-md-local") }
    else { data_local().unwrap_or_else(crate::vfs::temp_dir).join("quiet-md") }
}

/// The application data folder for what this computer keeps about the library at `root` that nothing else
/// holds (a vault's metadata, recovery copies): `local_base`, and a run with `QUIET_MD_HOME` keeps to its own.
pub(crate) fn kept_about(root: &Path) -> PathBuf {
    if std::env::var_os("QUIET_MD_HOME").is_some_and(|h| !h.is_empty()) { local_data_dir() } else { local_base(root) }
}

/// A library in the temporary folder (a test's, a script's): what this computer keeps about it
/// stays there too. Both sides canonical: on macOS the library is often reached through
/// /private/var/folders and the temporary folder named as /var/folders, and every such library
/// left a file in the cache folder (fifteen thousand, 3 GB, by 12-19).
pub(crate) fn in_temp(root: &Path) -> bool {
    if root.as_os_str().is_empty() { return false; }
    let tmp = crate::vfs::temp_dir();
    let canon = |p: &Path| p.fs_canonicalize().unwrap_or_else(|_| p.to_path_buf());
    root.starts_with(&tmp) || canon(root).starts_with(canon(&tmp))
}

/// The cache folder (`quiet-md/`) for what this computer keeps about `root`: a temporary one for
/// tests and temporary libraries.
pub(crate) fn cache_base(root: &Path) -> PathBuf {
    let tmp = crate::vfs::temp_dir();
    if cfg!(test) || in_temp(root) { tmp.join("quiet-md-local") } else { cache().unwrap_or(tmp).join("quiet-md") }
}

/// This computer's application data folder (`quiet-md/`), a temporary one
/// for tests and each scripted run's home (`QUIET_MD_HOME`): cloud sync keeps its state there.
pub fn local_data_dir() -> PathBuf { local_base(Path::new("")) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_in_the_temporary_folder_by_either_name_is_temporary() {
        let tmp = crate::vfs::temp_dir();
        let lib = tmp.join(format!("in-temp-{}", std::process::id()));
        crate::vfs::create_dir_all(&lib).unwrap();
        let real = lib.fs_canonicalize().unwrap();
        assert!(in_temp(&lib) && in_temp(&real), "{} / {}", lib.display(), real.display());
        assert!(!in_temp(Path::new("")) && !in_temp(Path::new("/Users/nobody/Documents/Quiet Notes")));
        let _ = crate::vfs::remove_dir_all(&lib);
    }
}
