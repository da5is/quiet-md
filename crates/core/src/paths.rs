//! The paths a document keeps (a picture's or attachment's source, a cover,
//! a board's images): written relative to a folder (the library's, or the
//! document's own) and with `/` on every system, so the same file reads the
//! same wherever the folder is and whichever system opens it; read back with
//! either separator, and absolute ones as they were written. docs/FORMAT.md.

use crate::vfs::PathExt;
use std::path::{Component, Path, PathBuf};

/// `path` (absolute) as a document writes it from the folder `from`: `/` between
/// parts and `../` up to where the two part. None when no relative path reaches
/// it: another drive, or either not absolute.
pub fn portable(path: &Path, from: &Path) -> Option<String> {
    if !path.fs_is_absolute() || !from.fs_is_absolute() { return None }
    let (a, b) = (lexical(path), lexical(from));
    let (a, b): (Vec<Component>, Vec<Component>) = (a.components().collect(), b.components().collect());
    let same = a.iter().zip(&b).take_while(|(x, y)| same_part(x, y)).count();
    // Different drives (`C:` and `D:`), or one on a share: nothing relative reaches.
    if same == 0 { return None }
    let up = b.len() - same;
    let down = a[same..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned());
    let parts: Vec<String> = std::iter::repeat_n("..".to_string(), up).chain(down).collect();
    Some(if parts.is_empty() { ".".into() } else { parts.join("/") })
}

/// `portable` for a path inside the folder `dir` only (never `../`): what a
/// library writes for its own files. None for anything outside it.
pub fn portable_in(path: &Path, dir: &Path) -> Option<String> {
    portable(path, dir).filter(|p| p != "." && !p.starts_with("../") && p != "..")
}

/// What a document wrote, as a path on this system: a relative one from the
/// folder `from`, either separator taken; an absolute one (this system's or
/// another's) as it was written.
pub fn resolve(written: &str, from: &Path) -> PathBuf {
    if is_absolute_anywhere(written) { return PathBuf::from(written) }
    lexical(&parts(written).fold(from.to_path_buf(), |p, s| p.join(s)))
}

/// Whether `written` is an absolute path on some system: `/…`, `\\server…`,
/// `C:\…` or `C:/…`.
pub fn is_absolute_anywhere(written: &str) -> bool {
    let b = written.as_bytes();
    written.starts_with('/') || written.starts_with('\\') || (b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\'))
}

/// `written`'s parts, split at either separator, empty ones and `.` left out.
pub fn parts(written: &str) -> impl Iterator<Item = &str> {
    written.split(['/', '\\']).filter(|s| !s.is_empty() && *s != ".")
}

/// `path` with its `.` and `..` folded away, without asking the disk.
pub fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => { if !matches!(out.components().next_back(), Some(Component::Normal(_))) || !out.pop() { out.push(".."); } }
            c => out.push(c),
        }
    }
    out
}

/// Two parts of a path name the same thing: a drive letter in either case.
fn same_part(a: &Component, b: &Component) -> bool {
    match (a, b) {
        (Component::Prefix(x), Component::Prefix(y)) => x.as_os_str().eq_ignore_ascii_case(y.as_os_str()),
        _ => a == b,
    }
}

/// `to` (relative to the library) as written in a file in folder `from`.
pub fn relative(from: &str, to: &str) -> String {
    let a: Vec<&str> = from.split('/').filter(|s| !s.is_empty()).collect();
    let b: Vec<&str> = to.split('/').filter(|s| !s.is_empty()).collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<&str> = std::iter::repeat_n("..", a.len() - common).collect();
    parts.extend(&b[common..]);
    parts.join("/")
}

/// A link written in a file in folder `from`, relative to the library;
/// `None` when it is not a relative path or leaves the library.
pub fn resolve_href(from: &str, href: &str) -> Option<String> {
    if href.is_empty() || href.starts_with('/') || href.starts_with('\\') || href.contains("://") || href.starts_with('#') { return None; }
    let href = href.split(['#', '?']).next().unwrap_or("");
    let mut parts: Vec<&str> = from.split('/').filter(|s| !s.is_empty()).collect();
    for p in href.split(['/', '\\']) {
        match p {
            "" | "." => {}
            ".." => { parts.pop()?; }
            p => parts.push(p),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// `%20` and friends in a link.
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len()
            && let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// The server a Windows network path written in a document names (`\\server\share\a.png`, `//server/…`,
/// `file:////server/…`, `\\?\UNC\server\…`, percent-encoded too), lowercase. None for a path on this computer,
/// WSL's folders among them. Only opening such a path signs in to the server, with this person's login.
fn share_server(src: &str) -> Option<String> {
    let src = percent_decode(src.trim());
    let src = src.get(..7).filter(|p| p.eq_ignore_ascii_case("file://")).map_or(&src[..], |_| &src[7..]);
    let sep = |c: char| c == '/' || c == '\\';
    let mut parts = src.strip_prefix(sep)?.strip_prefix(sep)?.split(sep).filter(|p| !p.is_empty());
    let mut server = parts.next()?;
    if server == "?" || server == "." {
        server = parts.next()?;
        // `\\?\C:\…`, a volume by its id: here. Anything else but a share is no picture's path.
        if server.as_bytes().get(1) == Some(&b':') || server.get(..7).is_some_and(|v| v.eq_ignore_ascii_case("Volume{")) { return None }
        if server.eq_ignore_ascii_case("UNC") { server = parts.next()?; }
    }
    let server = server.to_lowercase();
    (!matches!(server.as_str(), "wsl$" | "wsl.localhost")).then_some(server)
}

/// The servers whose files a document may show: where a library or a page opened from is, and those the
/// person asked for (`allow_share`). For this run.
static SHARES: std::sync::RwLock<std::collections::BTreeSet<String>> = std::sync::RwLock::new(std::collections::BTreeSet::new());

/// Files on the server `src` names may be shown from here on (点击加载; a folder opened there).
pub fn allow_share(src: &str) {
    if !cfg!(windows) { return }
    if let Some(s) = share_server(src) && !SHARES.read().unwrap().contains(&s) { SHARES.write().unwrap().insert(s); }
}

/// Whether `src`, a source written in a document, is on a server not to be asked unasked: on Windows a note
/// with a picture at `\\anyone\x.png` would otherwise sign in there as soon as it is shown. Checked before
/// anything looks at the path.
pub fn blocked_share(src: &str) -> bool { cfg!(windows) && share_server(src).is_some_and(|s| !SHARES.read().unwrap().contains(&s)) }

/// `src` read as a path by `path`, or with the `?lastModify=…` / `#…` that Obsidian and
/// Typora add to a link taken off, when only the name without it is a file.
pub fn found_source(src: &str, path: impl Fn(&str) -> PathBuf) -> PathBuf {
    if blocked_share(src) { return PathBuf::from(src) }
    let p = path(src);
    match src.find(['?', '#']).map(|i| &src[..i]).filter(|s| !s.is_empty()) {
        Some(s) if !p.fs_exists() && path(s).fs_exists() => path(s),
        _ => p,
    }
}

/// A `file://` source as the file it names: percent-decoded (Windows' `/C:/…` as `C:/…`),
/// its query off when only that names a file (`found_source`).
pub fn file_url(src: &str) -> Option<PathBuf> {
    let rest = src.strip_prefix("file://")?;
    Some(found_source(rest, |s| {
        let d = percent_decode(s);
        let drive = cfg!(windows) && d.starts_with('/') && d.as_bytes().get(2) == Some(&b':');
        PathBuf::from(if drive { &d[1..] } else { &d[..] })
    }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_network_path_names_its_server() {
        for s in [r"\\Evil.example\share\a.png", "//evil.example/share/a.png", "file:////evil.example/a.png", r"file://\\evil.example\a.png", r"\\?\UNC\evil.example\a.png",
            "%5C%5Cevil.example%5Cshare%5Ca.png", r"/\evil.example\a.png", r" \\evil.example\a.png"] { assert_eq!(share_server(s).as_deref(), Some("evil.example"), "{s}"); }
        assert_eq!(share_server(r"\\1.2.3.4@8080\x\a.png").as_deref(), Some("1.2.3.4@8080"));
        for s in ["", "a.png", ".assets/a.png", "/Users/me/a.png", r"C:\a.png", "file:///C:/a.png", "file:///tmp/a.png", "https://e.com//a.png", r"\\?\C:\a.png", r"\\wsl$\Ubuntu\a.png",
            r"\\wsl.localhost\Ubuntu\a.png", "https:%2F%2Fe.com/a.png"] { assert_eq!(share_server(s), None, "{s}"); }
    }

    /// Windows only signs in to a server a document names once the person asks for it; elsewhere such a path is a file's.
    #[test]
    fn a_server_is_asked_only_when_allowed() {
        let src = r"\\quiet-test.invalid\share\a.png";
        assert_eq!(blocked_share(src), cfg!(windows));
        if cfg!(windows) {
            assert_eq!(crate::library_paths::image_path_in(Path::new(r"C:\lib"), src), None);
            assert_eq!(file_url("file:////quiet-test.invalid/share/a.png?x=1"), Some(PathBuf::from("//quiet-test.invalid/share/a.png?x=1")));
        }
        allow_share(r"\\quiet-test.invalid\share");
        assert!(!blocked_share(src));
    }

    #[test]
    fn relative_paths() {
        assert_eq!(relative("", "a.xml"), "a.xml");
        assert_eq!(relative("工作", "工作/周报.xml"), "周报.xml");
        assert_eq!(relative("工作/子", "随手记.md"), "../../随手记.md");
        assert_eq!(relative("工作/子", "工作/其他/b.xml"), "../其他/b.xml");
        for (from, to) in [("", "a/b.xml"), ("a/b", "a/c/d.xml"), ("x", "y.md")] {
            assert_eq!(resolve_href(from, &relative(from, to)).as_deref(), Some(to));
        }
        assert_eq!(resolve_href("", "../a.xml"), None);
        assert_eq!(resolve_href("a", "https://x/y"), None);
        assert_eq!(resolve_href("a", "./b/../c.xml#x"), Some("a/c.xml".into()));
    }

    use super::*;

    /// A folder on this system, absolute here.
    fn here(rest: &str) -> PathBuf {
        let base = if cfg!(windows) { PathBuf::from("C:\\lib") } else { PathBuf::from("/lib") };
        parts(rest).fold(base, |p, s| p.join(s))
    }

    #[test]
    fn written_paths_are_relative_with_slashes() {
        let lib = here("");
        assert_eq!(portable(&here(".assets/a b.png"), &lib).as_deref(), Some(".assets/a b.png"));
        assert_eq!(portable(&here(".assets/files/u/说明.pdf"), &lib).as_deref(), Some(".assets/files/u/说明.pdf"));
        // From a document's own folder: up to where they part.
        assert_eq!(portable(&here(".assets/x.png"), &here("工作/周报")).as_deref(), Some("../../.assets/x.png"));
        assert_eq!(portable(&here("工作/./pics/../图.png"), &here("工作")).as_deref(), Some("图.png"));
        assert_eq!(portable(&lib, &lib).as_deref(), Some("."));
        // Only inside the library for its own files.
        assert_eq!(portable_in(&here(".assets/x.png"), &lib).as_deref(), Some(".assets/x.png"));
        assert_eq!(portable_in(&here("../elsewhere/x.png"), &lib), None);
        assert_eq!(portable_in(&lib, &lib), None);
        assert_eq!(portable(Path::new("relative/x.png"), &lib), None);
        if cfg!(windows) {
            assert_eq!(portable(Path::new("D:\\other\\x.png"), &lib), None);
            assert_eq!(portable(Path::new("c:\\lib\\.assets\\x.png"), &lib).as_deref(), Some(".assets/x.png"));
        }
    }

    #[test]
    fn written_paths_read_back_with_either_separator() {
        let lib = here("");
        for w in [".assets/a b.png", ".assets\\a b.png", "./.assets/a b.png"] { assert_eq!(resolve(w, &lib), here(".assets/a b.png"), "{w}"); }
        assert_eq!(resolve("../.assets/x.png", &here("工作")), here(".assets/x.png"));
        // Absolute ones, this system's or another's, stay as written.
        for w in ["/Users/me/Quiet.md/.assets/x.png", "C:\\Users\\me\\Quiet.md\\.assets\\x.png", "C:/x.png", "\\\\server\\share\\x.png"] {
            assert!(is_absolute_anywhere(w), "{w}");
            assert_eq!(resolve(w, &lib), PathBuf::from(w));
        }
        for w in [".assets/x.png", "x.png", "C:x.png", "http://a/b.png"] { assert!(!is_absolute_anywhere(w) || w.starts_with("http"), "{w}"); }
        assert_eq!(parts("C:\\Users\\me/.assets//x.png").collect::<Vec<_>>(), ["C:", "Users", "me", ".assets", "x.png"]);
        // Written and read back, the same file.
        for p in [here(".assets/x.png"), here("a/b/c.pdf")] { assert_eq!(resolve(&portable(&p, &here("a")).unwrap(), &here("a")), p); }
    }
}

/// A path kept on disk from an earlier run, onto this run's app container. iOS gives
/// an app's data container a new name (`…/Containers/Data/Application/<id>/`) when the
/// app is installed again or updated, so what was written down points into the old one;
/// the rest of the path is the same under the new `HOME`. Other systems: as it is.
pub fn rehome(path: PathBuf) -> PathBuf {
    if !cfg!(target_os = "ios") { return path }
    rehome_onto(path, &std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default())
}

fn rehome_onto(path: PathBuf, home: &Path) -> PathBuf {
    const MARK: &str = "/Containers/Data/Application/";
    let (Some(p), Some(h)) = (path.to_str(), home.to_str()) else { return path };
    let (Some(i), Some(_)) = (p.find(MARK), h.find(MARK)) else { return path };
    let after = &p[i + MARK.len()..];
    let rest = after.find('/').map(|j| &after[j + 1..]).unwrap_or("");
    let moved = if rest.is_empty() { home.to_path_buf() } else { home.join(rest) };
    if moved.as_path() == path.as_path() { path } else { moved }
}

#[cfg(test)]
mod rehome_tests {
    use super::*;
    #[test]
    fn rehome_moves_into_this_container() {
        let home = Path::new("/Users/a/Library/Developer/CoreSimulator/Devices/D/data/Containers/Data/Application/NEW");
        assert_eq!(rehome_onto(PathBuf::from("/Users/a/Library/Developer/CoreSimulator/Devices/D/data/Containers/Data/Application/OLD/Documents/notes"), home), home.join("Documents/notes"));
        assert_eq!(rehome_onto(PathBuf::from("/private/var/mobile/Containers/Data/Application/OLD/Documents"), Path::new("/private/var/mobile/Containers/Data/Application/NEW")), PathBuf::from("/private/var/mobile/Containers/Data/Application/NEW/Documents"));
        assert_eq!(rehome_onto(PathBuf::from("/Users/a/notes"), home), PathBuf::from("/Users/a/notes"), "outside a container: as it is");
        assert_eq!(rehome_onto(PathBuf::from("/x/Containers/Data/Application/OLD/Documents"), Path::new("/Users/a")), PathBuf::from("/x/Containers/Data/Application/OLD/Documents"), "not running in one: as it is");
    }
}
