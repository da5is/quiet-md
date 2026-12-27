//! `quiet vault check` (docs/design/obsidian-vault.md, 6.5): an Obsidian vault read through, and what
//! in it stands in the way of using it. It reads and reports; it opens no library, repairs nothing
//! and writes nothing, in the vault or elsewhere.

use super::*;
use crate::link_index::{LinkIndex, Resolved};
use crate::sections::Role;

/// What an `Issue` is about. The first six are problems, the others only worth knowing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    /// A copy OneDrive made of a note changed on two computers.
    ConflictCopy,
    /// A link that several files have the name of.
    AmbiguousLink,
    Unreadable,
    /// Not on this computer: reading it would download it, so what it says is not in the report.
    OnlineOnly,
    /// Saving it unchanged would write other bytes than it has.
    NotByteForByte,
    /// A folder could not be read, or the vault has more files than are looked at.
    Incomplete,
    /// Named as a conflict copy, but what it holds does not say it is one.
    MaybeCopy,
    /// Notes with one name: a link by it alone would be ambiguous.
    SameName,
    UnresolvedLink,
}

impl Code { pub fn is_problem(self) -> bool { self <= Code::Incomplete } }

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Issue {
    pub code: Code,
    /// The file, by its path in the vault; empty: the vault.
    pub path: String,
    /// Where in it, from 1; 0: all of it.
    pub line: u32,
    /// The link's target as written, or what went wrong.
    pub what: String,
    /// The files a link may mean, the note this is a copy of, the notes of the same name.
    pub others: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report { pub vault: PathBuf, pub notes: usize, pub files: usize, /// Links that send a section or an item somewhere, and mentions, that mean one file.
    pub routes: usize, pub mentions: usize, pub issues: Vec<Issue> }

impl Report {
    pub fn problems(&self) -> usize { self.issues.iter().filter(|i| i.code.is_problem()).count() }
}

/// The vault at `root`, looked through.
pub fn check(root: &Path) -> Report {
    let mut issues = vec![];
    let mut add = |code, path: &str, line, what: &str, others: Vec<String>| issues.push(Issue { code, path: path.into(), line, what: what.into(), others });
    let (files, hidden, whole) = crate::markdown::vault_files(root);
    if !whole { add(Code::Incomplete, "", 0, "not every folder could be read", vec![]); }
    let mut index = LinkIndex::new(crate::vault::VaultProfile::of(root).days(), &crate::device::device_name());
    index.set_files(files.clone(), hidden);
    let notes: Vec<&String> = files.iter().filter(|f| f.to_lowercase().ends_with(".md")).collect();
    let mut named: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for &n in &notes {
        named.entry(base_name(n).to_lowercase()).or_default().push(n.clone());
        let file = crate::paths::resolve(n, root);
        if crate::vfs::is_dataless(&file) { add(Code::OnlineOnly, n, 0, "", vec![]); continue }
        let text = match crate::vfs::read_to_string(&file) { Ok(t) => t, Err(e) => { add(Code::Unreadable, n, 0, &e.to_string(), vec![]); continue } };
        let (doc, lines) = crate::markdown::parse_file_with_lines(&text, stem_of(base_name(n)), None);
        index.set_page(n, crate::sections::routes_with(&doc, Some(&lines)).into(), doc.plain_text().into());
        if !writes_back(root, &file, &text, doc) { add(Code::NotByteForByte, n, 0, "", vec![]); }
    }
    index.settle();
    for (path, c) in index.copies() { add(if c.sure { Code::ConflictCopy } else { Code::MaybeCopy }, path, 0, "", vec![c.of.clone()]); }
    let (mut routes, mut mentions) = (0, 0);
    for n in &notes {
        // (its links are the other note's again)
        if index.copies().get(*n).is_some_and(|c| c.sure) { continue }
        for (r, m) in index.links(n) {
            match m {
                Resolved::One(_) => match r.role { Role::Mention => mentions += 1, Role::Embed => {} _ => routes += 1 },
                Resolved::Ambiguous(l) => add(Code::AmbiguousLink, n, r.lines.0, &r.target, l.clone()),
                Resolved::Missing => add(Code::UnresolvedLink, n, r.lines.0, &r.target, vec![]),
            }
        }
    }
    for l in named.into_values().filter(|l| l.len() > 1) { add(Code::SameName, &l[0], 0, "", l[1..].to_vec()); }
    issues.sort_by_key(|i| i.code);
    Report { vault: root.to_path_buf(), notes: notes.len(), files: files.len(), routes, mentions, issues }
}

/// Whether `doc`, read from `text`, is written as `text` again, taken and written as a page of a
/// library at `root` is (`markdown_after_parse`, `serialize_with_copies`).
fn writes_back(root: &Path, file: &Path, text: &str, mut doc: Document) -> bool {
    if let Some(dir) = file.parent() {
        crate::markdown::resolve_present(&mut doc.blocks, dir);
        if text.contains("![[") { crate::markdown::wiki_images(&mut doc.blocks, dir, Some(root)); }
    }
    if text.contains("![[") { crate::markdown::wiki_page_embeds(&mut doc.blocks); crate::markdown::wiki_file_embeds(&mut doc.blocks); }
    markdown_text_edited(&doc, Some(text), &MdWrite { top: root, file, base: None, name: None, copied: None, mentions: None }).0 == text
}
