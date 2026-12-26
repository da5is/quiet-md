//! FORMAT 4 layout: the folders on disk are the library's folders, a
//! document's file name is its title, and links are paths relative to the
//! file. Names, relative paths and the directory scan live here.

use super::*;

/// Whether `stem` is `base`, or `base` numbered because the name was taken:
/// `base (2)`, `base (3)` … as made now, or `base 2` as older versions did.
pub(super) fn name_fits(stem: &str, base: &str) -> bool {
    let number = |n: &str| !n.starts_with('0') && n.parse::<u32>().is_ok_and(|n| n >= 2);
    stem == base || stem.strip_prefix(base).and_then(|r| r.strip_prefix(' '))
        .is_some_and(|r| number(r) || r.strip_prefix('(').and_then(|r| r.strip_suffix(')')).is_some_and(number))
}

/// `base` numbered for the `n`th clash (`n` ≥ 2).
pub(super) fn numbered(base: &str, n: u32) -> String { format!("{base} ({n})") }

/// `stem` without the ` (2)` (or older ` 2`) a clash gave it.
pub(super) fn unnumbered(stem: &str) -> &str {
    match stem.rsplit_once(' ') {
        Some((head, n)) if !head.is_empty() && name_fits(stem, head) && !n.is_empty() => head,
        _ => stem,
    }
}

/// The folder part of a relative path ("" at the top).
pub(super) fn parent_rel(rel: &str) -> &str { rel.rsplit_once('/').map_or("", |(d, _)| d) }
/// The last part of a relative path.
pub(super) fn base_name(rel: &str) -> &str { rel.rsplit_once('/').map_or(rel, |(_, n)| n) }
/// A file name without its extension.
pub(super) fn stem_of(name: &str) -> &str { name.rsplit_once('.').filter(|(s, _)| !s.is_empty()).map_or(name, |(s, _)| s) }
pub(super) fn join_rel(dir: &str, name: &str) -> String { if dir.is_empty() { name.to_string() } else { format!("{dir}/{name}") } }

/// A plain link to a file beside the document (`[报告](附件/报告.pdf)`,
/// `[周报](../工作/周报.md)`): not a place on the page, a web address or a `[[wiki]]` link.
pub fn file_link(url: &str) -> bool {
    !url.starts_with(['#', '?']) && !url.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("www.")) && crate::paste::relative_link(url)
}

/// `href`, written in a file in folder `from`, as a path from the library's
/// top (`%20` and friends decoded, `#…` dropped); it starts with `..` when it
/// leaves the library. `None`: not a file link, or the folder itself.
pub fn link_path(from: &str, href: &str) -> Option<String> {
    if !file_link(href) { return None; }
    let path = crate::paths::percent_decode(href.split(['#', '?']).next().unwrap_or(""));
    let mut parts: Vec<&str> = from.split('/').filter(|s| !s.is_empty()).collect();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." if parts.last().is_some_and(|l| *l != "..") => { parts.pop(); }
            p => parts.push(p),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// `href` from a file that was in folder `from` and is now in `to`, its
/// target moved as `moved` says (a path from the library's top to where it
/// went). `None`: written the same as before.
pub(super) fn rebase_link(from: &str, to: &str, href: &str, moved: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let path = link_path(from, href)?;
    let target = moved(&path).unwrap_or(path);
    let at = href.find(['#', '?']).unwrap_or(href.len());
    let mut new = crate::paths::relative(to, &target);
    if new.is_empty() { return None; }
    // Written the way it was: `./` kept, escaped when it was.
    if href.starts_with("./") && !new.starts_with("../") { new.insert_str(0, "./"); }
    if href[..at].contains('%') { new = new.replace('%', "%25").replace(' ', "%20").replace('(', "%28").replace(')', "%29"); }
    new.push_str(&href[at..]);
    (new != href).then_some(new)
}

/// What a scan found: the folders and documents, relative to the library.
#[derive(Default)]
pub(super) struct Scan {
    /// What a save of Quiet's that never finished left beside a document (`recovery::leftover`), which may be gone.
    pub leftovers: Vec<String>,
    /// Folders with something listed in them (at any depth), after their contents.
    pub dirs: Vec<String>,
    pub docs: Vec<String>,
    /// iCloud placeholders (`.<name>.icloud`), by the path the file will have.
    pub pending: Vec<String>,
    /// A folder could not be read: what is missing may just be unreadable.
    pub partial: bool,
    /// Folders gone into that hold nothing listed, though something is in them: not shown unless the user made them.
    pub empty: Vec<String>,
    /// Folders not gone into (`shown::skips_dir`, `.gitignore`): what is in them is not looked at.
    pub skipped: Vec<String>,
    /// Library files left out: ignored, or not ours inside (`shown::ours`).
    pub left: Vec<String>,
    /// Of `empty`, the folders with pictures (`shown::PICTURES`) in them, at any depth, and those
    /// directly in each (files relative to the library): a folder of pictures shows unless every
    /// picture in it is a document's (`Store::list_with`).
    pub pictured: Vec<(String, Vec<String>)>,
}

impl Scan {
    /// Whether an entry with `key` (a folder's ends in `/`) is still there on disk
    /// but not shown: in a folder not gone into, an empty folder, a file left out.
    pub fn hider(&self) -> impl Fn(&str) -> bool + '_ {
        let skipped: HashSet<&str> = self.skipped.iter().map(String::as_str).collect();
        let empty: HashSet<&str> = self.empty.iter().map(String::as_str).collect();
        let left: HashSet<&str> = self.left.iter().map(String::as_str).collect();
        move |key: &str| {
            let rel = key.trim_end_matches('/');
            let mut up = rel;
            while let Some((dir, _)) = up.rsplit_once('/') { if skipped.contains(dir) { return true } up = dir; }
            if key.ends_with('/') { skipped.contains(rel) || empty.contains(rel) } else { left.contains(rel) }
        }
    }
}

/// Walk the library: its files (`DocKind::of_name`, and `ours` for what is inside
/// one) and the folders holding them, not going into those `shown` skips; names
/// starting with `.` (`.quiet`, `.assets`, `.git` …) are not the user's notes.
/// `ours` is asked about a `.xml` and a `.sqlite` by path relative to the library
/// and on disk; a caller that keeps no memory of it answers `shown::ours`.
pub(super) fn scan(root: &Path, ours: &mut dyn FnMut(&str, &Path, DocKind, bool) -> bool) -> Scan {
    scan_observing(root, ours, &mut |_| {})
}

/// Observe each input before reading it, so a change during the walk invalidates the next poll.
pub(super) fn scan_observing(root: &Path, ours: &mut dyn FnMut(&str, &Path, DocKind, bool) -> bool, observe: &mut impl FnMut(&Path)) -> Scan {
    /// Whether something under `rel` is listed, and whether a picture is under it. In an Obsidian vault (`vault`) a
    /// folder of Word, PDF and other files shows too: its page lists them (`library_files::others_in`).
    fn walk(root: &Path, rel: &str, vault: bool, rules: &mut Vec<crate::shown::Ignore>, ours: &mut dyn FnMut(&str, &Path, DocKind, bool) -> bool, out: &mut Scan, observe: &mut impl FnMut(&Path)) -> (bool, bool) {
        let dir = if rel.is_empty() { root.to_path_buf() } else { root.join(rel) };
        observe(&dir);
        let Ok(rd) = crate::vfs::read_dir(&dir) else { out.partial = true; return (false, false) };
        let mut entries = vec![];
        for e in rd {
            let Ok(e) = e else { out.partial = true; continue };
            let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
            let Ok(kind) = e.file_type() else { out.partial = true; continue };
            entries.push((name, kind));
        }
        let names: Vec<String> = entries.iter().map(|(n, _)| n.clone()).collect();
        // a repository's own `.git` folder, or a worktree's `.git` file
        let git = entries.iter().any(|(n, k)| n == ".git" && (k.fs_is_dir() || k.fs_is_file()));
        let ignore = entries.iter().any(|(n, k)| n == ".gitignore" && k.fs_is_file());
        let vault = vault || entries.iter().any(|(n, k)| n == crate::library_paths::OBSIDIAN && k.fs_is_dir());
        if git && let Some(x) = crate::shown::exclude_of(&dir.join(".git")) { observe(&x); }
        if ignore { observe(&dir.join(".gitignore")); }
        let pushed = crate::shown::Ignore::read(&dir, rel, git, ignore);
        let n_rules = pushed.len();
        rules.extend(pushed);
        let (mut shows, mut pictured, mut pics) = (false, false, vec![]);
        for (name, kind) in entries {
            if let Some(real) = name.strip_prefix('.').and_then(|n| n.strip_suffix(".icloud")) {
                // Not downloaded: taken by its name, as reading it would download it.
                let child = join_rel(rel, real);
                if crate::doc_kind::DocKind::of_name(real).is_some() && !crate::shown::ignored(rules, &child, false) { out.pending.push(child); shows = true; }
                continue;
            }
            if name.starts_with('.') { continue; }
            // A page's own pictures (`周报.assets/`), as `.assets/` is: not a folder of notes.
            if crate::library_paths::is_assets_dir(&name) && kind.fs_is_dir() { continue; }
            // Links to folders are not followed: a link to a parent would never end.
            let child = join_rel(rel, &name);
            if kind.fs_is_dir() {
                if crate::shown::skips_folder(&dir.join(&name), &name, base_name(rel), &names) || crate::shown::ignored(rules, &child, true) { out.skipped.push(child); continue; }
                match walk(root, &child, vault, rules, ours, out, observe) {
                    (true, _) => { out.dirs.push(child); shows = true; }
                    (false, p) => { pictured |= p; out.empty.push(child); }
                }
            } else if kind.fs_is_file() && let Some((k, md)) = crate::doc_kind::DocKind::of_name(&name) && !stem_of(&name).is_empty() {
                if crate::shown::ignored(rules, &child, false) || !ours(&child, &dir.join(&name), k, md) { out.left.push(child); }
                else { out.docs.push(child); shows = true; }
            } else if kind.is_symlink() && let Some((k, md)) = crate::doc_kind::DocKind::of_name(&name) && !stem_of(&name).is_empty() && !dir.join(&name).fs_is_dir() {
                // A link to a file (`links`): listed as that file, and still when the file is gone.
                let path = dir.join(&name);
                if crate::shown::ignored(rules, &child, false) || path.fs_exists() && !ours(&child, &path, k, md) { out.left.push(child); }
                else { out.docs.push(child); shows = true; }
            } else if kind.fs_is_file() && let Some(of) = crate::recovery::leftover(&name) {
                if matches!(crate::doc_kind::DocKind::of_name(of), Some((DocKind::Doc | DocKind::Board, _))) { out.leftovers.push(child); }
            } else if kind.fs_is_file() && crate::shown::is_picture(&name) && !crate::shown::ignored(rules, &child, false) { pics.push(child); }
            else if vault && kind.fs_is_file() && !name.starts_with('~') && crate::doc_kind::names_other_file(&name) && !crate::shown::ignored(rules, &child, false) { shows = true; }
        }
        rules.truncate(rules.len() - n_rules);
        pictured |= !pics.is_empty();
        // a folder with documents shows anyway: its pictures are not looked at again
        if !shows && pictured && !rel.is_empty() { out.pictured.push((rel.to_string(), pics)); }
        // Nothing in it at all (a `.DS_Store` aside): a folder just made in the Finder, or emptied
        // there, shows as the Finder shows it (#493). One holding only files that are not notes
        // (a code checkout's `src`) stays out.
        (shows || (!rel.is_empty() && names.iter().all(|n| n.starts_with('.') && !n.ends_with(".icloud"))), pictured)
    }
    let mut out = Scan::default();
    walk(root, "", crate::library_paths::vault_of(root).is_some(), &mut vec![], ours, &mut out, observe);
    out
}

/// Ask iCloud to download a placeholder, once per run.
pub(super) fn download(path: &Path) {
    static ASKED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
    let mut asked = ASKED.lock().unwrap();
    if asked.iter().any(|p| p == path) { return; }
    asked.push(path.to_path_buf());
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("/usr/bin/brctl").arg("download").arg(path).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
}


/// Visit every inline object of a document, titles of tables' cells included.
pub(super) fn each_inline(doc: &mut Document, f: &mut dyn FnMut(&mut crate::model::Inline)) {
    fn walk(blocks: &mut [crate::model::Block], f: &mut dyn FnMut(&mut crate::model::Inline)) {
        for b in blocks {
            for r in &mut b.text.runs { if let Some(i) = r.marks.inline.as_mut() { f(i); } }
            walk(&mut b.children, f);
            if let crate::model::BlockKind::Table(t) = &mut b.kind {
                for row in &mut t.rows { for cell in row { walk(&mut cell.blocks, f); } }
            }
        }
    }
    walk(&mut doc.blocks, f);
}

/// `each_inline`, looking only.
pub(super) fn each_inline_ref(doc: &Document, f: &mut dyn FnMut(&crate::model::Inline)) {
    fn walk(blocks: &[crate::model::Block], f: &mut dyn FnMut(&crate::model::Inline)) {
        for b in blocks {
            for r in &b.text.runs { if let Some(i) = r.marks.inline.as_ref() { f(i); } }
            walk(&b.children, f);
            if let crate::model::BlockKind::Table(t) = &b.kind {
                for row in &t.rows { for cell in row { walk(&cell.blocks, f); } }
            }
        }
    }
    walk(&doc.blocks, f);
}

/// The library's images and attachments moved from `assets/` to `.assets/`:
/// `="assets/…"` inside a tag of a DocxXML file.
pub(super) fn hide_assets_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if in_tag && rest.starts_with("=\"assets/") {
            out.push_str("=\".assets/");
            rest = &rest["=\"assets/".len()..];
            continue;
        }
        match c { '<' => in_tag = true, '>' => in_tag = false, _ => {} }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// The same for a Markdown file: `](assets/…` and `src="assets/…"`.
pub(super) fn hide_assets_md(text: &str) -> String {
    text.replace("](assets/", "](.assets/").replace("src=\"assets/", "src=\".assets/").replace("](<assets/", "](<.assets/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_become_file_names() {
        assert_eq!(file_name_for("周报"), "周报");
        assert_eq!(file_name_for("a/b\\c:d*e?f\"g<h>i|j"), "a／b＼c：d＊e？f＂g＜h＞i｜j");
        assert_eq!(file_name_for("  ..隐藏. "), "隐藏");
        assert_eq!(file_name_for(""), crate::model::UNTITLED);
        assert_eq!(file_name_for("..."), crate::model::UNTITLED);
        assert_eq!(file_name_for("一\n二\t三"), "一 二 三");
        assert_eq!(file_name_for("con"), "con_");
        assert_eq!(file_name_for("COM3.txt"), "COM3_.txt");
        assert_eq!(file_name_for("COM0"), "COM0");
        assert_eq!(file_name_for("console"), "console");
        let long = file_name_for(&"字".repeat(100));
        assert!(long.len() <= 120 && long.chars().all(|c| c == '字'));
    }

    #[test]
    fn numbered_names() {
        assert!(name_fits("周报", "周报") && name_fits("周报 2", "周报") && name_fits("周报 12", "周报"));
        assert!(name_fits("周报 (2)", "周报") && name_fits("周报 (12)", "周报"));
        assert!(!name_fits("周报 (1)", "周报") && !name_fits("周报 (02)", "周报") && !name_fits("周报 (2", "周报") && !name_fits("周报 2)", "周报") && !name_fits("周报(2)", "周报"));
        assert_eq!((unnumbered("周报 (2)"), unnumbered("周报 2"), unnumbered("周报 (x)"), unnumbered("(2)")), ("周报", "周报", "周报 (x)", "(2)"));
        assert!(!name_fits("周报 1", "周报") && !name_fits("周报 02", "周报") && !name_fits("周报2", "周报") && !name_fits("周", "周报"));
        assert_eq!(unnumbered("周报 3"), "周报");
        assert_eq!(unnumbered("周报"), "周报");
        assert_eq!(unnumbered("Q 1"), "Q 1");
    }

    #[test]
    fn assets_hidden_only_in_tags() {
        let x = "<title cover=\"assets/c.png\">T</title>\n<p>=\"assets/x\"</p>\n<img src=\"assets/i.png\"/>";
        assert_eq!(hide_assets_xml(x), "<title cover=\".assets/c.png\">T</title>\n<p>=\"assets/x\"</p>\n<img src=\".assets/i.png\"/>");
    }
}
