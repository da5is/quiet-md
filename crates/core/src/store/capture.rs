//! What is written down in an Obsidian vault goes where the vault says (docs/design/obsidian-vault.md, 6.2,
//! 6.3): the daily note, the page a link names that isn't there yet, and the files put in a page.
//! Nothing here writes over a file: each is made with create-new, and one that is there already is used.

use super::*;
use crate::model::{Block, BlockKind};
use crate::library_paths::{attachment_stem, clean};
use crate::vault::{Day, LinkPath, NewNotes, VaultProfile, takes_name};

/// A file asked for (`make_new`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Made { New(PathBuf), /// It was there already, by this name in any case; nothing was written.
    There(PathBuf) }
impl Made { pub fn path(&self) -> &Path { match self { Made::New(p) | Made::There(p) => p } } }

/// Why a link's page can't be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadName { /// Windows takes no such name, or takes it for a device's.
    Windows, /// It leads out of the vault.
    Outside, /// It starts with a dot: Obsidian doesn't show such a file.
    Hidden, /// OneDrive's name for a conflict copy of a page that is there: what is sent to it would never be shown.
    Copy }

/// The file in `dir` called `name` in any case, as it is written there; the one of that very name before others.
fn same_name(dir: &Path, name: &str) -> Option<PathBuf> {
    let low = name.to_lowercase();
    let mut like: Vec<_> = crate::vfs::read_dir(dir).ok()?.flatten().filter(|e| e.file_name().to_string_lossy().to_lowercase() == low).collect();
    let at = like.iter().position(|e| e.file_name() == *name).unwrap_or(0);
    (at < like.len()).then(|| like.swap_remove(at).path())
}

/// The file at `path`, by its name in any case, one only in the cloud too; what can't be looked at counts as there.
pub fn there(path: &Path) -> Option<PathBuf> {
    match path.fs_symlink_metadata() {
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory | std::io::ErrorKind::InvalidInput) => same_name(path.parent()?, &path.file_name()?.to_string_lossy()).or_else(|| crate::disk::placeholder(path).filter(|p| p.fs_exists()).map(|_| path.to_path_buf())),
        // (Windows finds it by a name in another case: the one it has is what the library knows it by)
        _ => path.parent().zip(path.file_name()).and_then(|(d, n)| same_name(d, &n.to_string_lossy())).or_else(|| Some(path.to_path_buf())),
    }
}

/// `path` with `text` in it, its folders with it, if there is no file of that name. Another program's (a sync
/// service's) made meanwhile stays as it is. A failure leaves no part of it, and none of the folders.
pub fn make_new(path: &Path, text: &[u8]) -> Result<Made> {
    let Some(dir) = path.parent() else { anyhow::bail!("{}", path.display()) };
    if let Some(p) = there(path) { return Ok(Made::There(p)) }
    let mut fresh: Vec<&Path> = dir.ancestors().take_while(|d| !d.fs_exists()).collect();
    let made = crate::vfs::create_dir_all(dir).map_err(anyhow::Error::from).and_then(|_| write_new(path, &mut |f| f.write_all(text)));
    if !matches!(made, Ok(true)) { for d in fresh.drain(..) { let _ = crate::vfs::remove_dir(d); } }
    made.map(|new| if new { Made::New(path.to_path_buf()) } else { Made::There(path.to_path_buf()) })
}

/// A new file at `path`, filled by `fill`; false: there is one. One not filled whole is taken away again.
fn write_new(path: &Path, fill: &mut dyn FnMut(&mut crate::vfs::File) -> std::io::Result<()>) -> Result<bool> {
    let mut f = match crate::vfs::OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    let r = fill(&mut f).and_then(|_| crate::vfs::sync_all(&f));
    drop(f);
    if let Err(e) = r { let _ = crate::vfs::remove_file(path); return Err(e.into()) }
    Ok(true)
}

/// The page `[[name]]` in page `source` would be, once made: in the vault's folder for new notes, or where
/// its own path says (from the vault's top; `./` and `../` from the page). `name` is without `#…` and `|…`.
pub fn page_for_link(vault: &VaultProfile, source: &Path, name: &str) -> std::result::Result<PathBuf, BadName> {
    let name = name.trim();
    let beside = source.parent().unwrap_or(&vault.root);
    let mut parts: Vec<&str> = name.split('/').collect();
    let from = if matches!(parts[0], "." | "..") { beside.to_path_buf() } else if parts.len() == 1 { vault.new_note_dir(beside) } else { vault.root.clone() };
    if parts.len() > 1 && parts[0].is_empty() { parts.remove(0); }
    let mut at = crate::paths::lexical(&from);
    let last = parts.pop().unwrap_or_default();
    for p in parts {
        match p {
            "." => {}
            ".." => if at == vault.root || !at.pop() { return Err(BadName::Outside) },
            p if p.starts_with('.') => return Err(BadName::Hidden),
            p if !takes_name(p) => return Err(BadName::Windows),
            // (the folder there is, in its own case)
            p => at = same_name(&at, p).filter(|f| f.fs_is_dir()).unwrap_or_else(|| at.join(p)),
        }
    }
    if !at.starts_with(&vault.root) { return Err(BadName::Outside) }
    let stem = last.strip_suffix(".md").unwrap_or(last);
    if stem.starts_with('.') { return Err(BadName::Hidden) }
    // (`Etc.` is `Etc..md`, which Windows takes)
    if stem.trim_end_matches('.').is_empty() || !takes_name(stem.trim_end_matches('.')) || !takes_name(&format!("{stem}.md")) { return Err(BadName::Windows) }
    if crate::link_index::made_up_copy(stem).is_some_and(|of| same_name(&at, &format!("{of}.md")).is_some()) { return Err(BadName::Copy) }
    Ok(at.join(format!("{stem}.md")))
}

/// What was written in a daily note's draft, whose first line says `heading`, put into the note another
/// program made meanwhile: after what is there, the heading once.
pub fn merge_draft(there: &Document, draft: &Document, heading: &str) -> Document {
    let mut out = there.clone();
    let mut mine: Vec<Block> = draft.blocks.clone();
    let is_head = |b: &Block| matches!(b.kind, BlockKind::Heading { level: 1, .. }) && b.text.text.trim() == heading && b.children.is_empty();
    if mine.first().is_some_and(is_head) && !out.blocks.iter().all(blank) { mine.remove(0); }
    while out.blocks.last().is_some_and(blank) && !mine.is_empty() { out.blocks.pop(); }
    out.blocks.extend(mine);
    out
}
fn blank(b: &Block) -> bool { b.kind == BlockKind::Text && b.text.text.trim().is_empty() && b.children.is_empty() }

/// Where the files put in one page of a vault go, and how it links them. Made in the window, used on any thread.
#[derive(Clone, Debug)]
pub struct Attachments { vault: PathBuf, page: PathBuf, dir: PathBuf, links: LinkPath, wiki: bool }

impl Attachments {
    /// For the page at `page`, which need not be there yet.
    pub fn of(vault: &VaultProfile, page: &Path) -> Attachments {
        Attachments { vault: vault.root.clone(), page: page.to_path_buf(), dir: vault.attachments(page.parent().unwrap_or(&vault.root)), links: vault.links, wiki: vault.wiki_links }
    }

    /// File `src` as page's: one in the vault where it is, any other copied into the vault's folder as
    /// `<page>-<its name>`. The file to link to.
    pub fn take(&self, src: &Path) -> Result<PathBuf> {
        anyhow::ensure!(src.fs_is_file(), "文件不存在");
        if let Some(p) = self.own(src) { return Ok(p) }
        let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (stem, ext) = match name.rsplit_once('.') { Some((s, e)) if !s.is_empty() && !e.is_empty() && !e.contains(' ') => (s, e), _ => (name.as_str(), "") };
        self.put(stem, ext, &mut |f| { let mut from = crate::vfs::File::open(src)?; std::io::copy(&mut from, f).map(|_| ()) })
    }

    /// A picture with no name of its own (pasted), `made` when (unix time): `<page>-<its time>`.
    pub fn picture(&self, bytes: &[u8], ext: &str, made: u64) -> Result<PathBuf> {
        let off = crate::time::offset_now();
        let (y, mo, d, h, mi) = crate::time::civil_at(made, off);
        let s = (made as i64 + off).rem_euclid(60);
        self.put(&format!("{y:04}{mo:02}{d:02}{h:02}{mi:02}{s:02}"), ext, &mut |f| f.write_all(bytes))
    }

    /// `src`, when it is a file people see in this vault, by its path from the vault's top.
    fn own(&self, src: &Path) -> Option<PathBuf> {
        let (at, root) = (crate::vfs::plain(src.fs_canonicalize().ok()?), crate::vfs::plain(self.vault.fs_canonicalize().ok()?));
        let rel = at.strip_prefix(root).ok()?;
        (!rel.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'))).then(|| self.vault.join(rel))
    }

    /// A new file named after the page and `stem`, numbered while there is one of that name, filled by `fill`.
    fn put(&self, stem: &str, ext: &str, fill: &mut dyn FnMut(&mut crate::vfs::File) -> std::io::Result<()>) -> Result<PathBuf> {
        let note = self.page.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let (base, ext) = (attachment_stem(&note, stem), if ext.is_empty() { String::new() } else { format!(".{}", clean(ext)) });
        crate::vfs::create_dir_all(&self.dir)?;
        // (one that differs in case only is the same file on Windows, where this vault is synced to)
        let mut taken: HashSet<String> = crate::vfs::read_dir(&self.dir)?.flatten().map(|e| e.file_name().to_string_lossy().to_lowercase()).collect();
        for n in 0u32.. {
            let name = if n == 0 { format!("{base}{ext}") } else { format!("{base}-{n}{ext}") };
            if !taken.insert(name.to_lowercase()) { continue }
            let to = self.dir.join(&name);
            if crate::disk::placeholder(&to).is_some_and(|p| p.fs_exists()) { continue }
            if write_new(&to, fill)? { return Ok(to) }
        }
        unreachable!()
    }

    /// The line that shows `file` in the page: `![[name.ext]]`, or with its path where the vault says so or
    /// another file has the name; a page's is `[[name]]`. What `[[…]]` can't say is `[name](path)`.
    pub fn link(&self, file: &Path) -> String {
        let rel = |from: &Path| crate::paths::portable(file, from).unwrap_or_else(|| file.to_string_lossy().replace('\\', "/"));
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let near = self.page.parent().unwrap_or(&self.vault);
        let twins = || crate::markdown::link_files(&name, &self.vault, false).is_none_or(|all| all.iter().any(|p| p != file));
        let path = match self.links { LinkPath::Absolute => rel(&self.vault), LinkPath::Relative => rel(near), LinkPath::Shortest => if twins() { rel(&self.vault) } else { name.clone() } };
        let ext = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if self.wiki && !ext.is_empty() && !path.contains(['[', ']', '#', '|', '^']) {
            return if ext == "md" { format!("[[{}]]", &path[..path.len() - 3]) } else { format!("![[{path}]]") }
        }
        let to = rel(near).replace('%', "%25").replace(' ', "%20").replace('(', "%28").replace(')', "%29").replace('#', "%23");
        if crate::markdown::shows_picture(&ext) { format!("![]({to})") } else { format!("[{}]({to})", name.replace(['[', ']'], " ")) }
    }

    /// `files` as the page reads their links: a picture shown, another file as a card.
    pub fn blocks(&self, files: &[PathBuf]) -> Vec<Block> {
        if files.is_empty() { return vec![] }
        crate::markdown::forget_names();
        let text: Vec<String> = files.iter().map(|f| self.link(f)).collect();
        let dir = self.page.parent().unwrap_or(&self.vault);
        let mut blocks = crate::markdown::parse_file(&text.join("\n\n"), "", None).blocks;
        crate::markdown::resolve_present(&mut blocks, dir);
        crate::markdown::wiki_images(&mut blocks, dir, Some(&self.vault));
        crate::markdown::wiki_page_embeds(&mut blocks);
        crate::markdown::wiki_file_embeds(&mut blocks);
        blocks
    }
}

/// A day's note, by its page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayPage { pub day: Day, pub id: String }

/// A day's note read to be looked at.
#[derive(Clone, Debug)]
pub enum DayRead { Page(Section), /// Online only: not fetched for this.
    Online, /// Its file can't be read just now, or is gone.
    Unread }

/// Notes read whole on another thread, to be shown: nothing is written, and none becomes a page being edited.
pub struct DaysJob { store: Store, ids: Vec<String> }
impl DaysJob {
    pub fn run(self) -> Vec<DayRead> {
        self.ids.iter().map(|id| {
            if self.store.cloud_only(id).is_some() { return DayRead::Online }
            self.store.load(id).map_or(DayRead::Unread, |doc| DayRead::Page(self.store.shown_apart(id, Document { blocks: doc.blocks, ..Default::default() })))
        }).collect()
    }
}

impl Store {
    /// The settings of the vault page `near` is in, else the one this library is (in); None: neither is in one.
    pub fn vault(&self, near: Option<&str>) -> Option<VaultProfile> {
        near.and_then(|id| self.vault_file(id)).and_then(|p| VaultProfile::find(p.parent()?)).or_else(|| VaultProfile::find(&self.top_dir))
    }
    /// Page `id`'s file, when it is a page of this library.
    fn vault_file(&self, id: &str) -> Option<PathBuf> { self.index.get(id).filter(|m| m.folder.is_none()).map(|_| self.path(id)) }

    /// Where the files put in page `id` go; None for one that is no Markdown page of a vault.
    pub fn attachments(&self, id: &str) -> Option<Attachments> {
        let page = self.vault_file(id).filter(|_| self.in_vault(id))?;
        Some(Attachments::of(&VaultProfile::find(page.parent()?)?, &page))
    }

    /// The daily notes of the vault page `near` is in (or this library's) that are here, the oldest first.
    pub fn daily_notes(&self, near: Option<&str>) -> Vec<DayPage> {
        let Some(v) = self.vault(near) else { return vec![] };
        let days = v.days();
        let mut all: Vec<DayPage> = self.index.iter().filter(|(_, m)| m.markdown && !m.local() && m.folder.is_none())
            .filter_map(|(id, m)| Some(DayPage { day: days.day_of(&vault_links::from_vault(&v.root, &self.top_dir, &m.rel)?)?, id: id.clone() })).collect();
        all.sort_by(|a, b| (a.day, &a.id).cmp(&(b.day, &b.id)));
        all.dedup_by_key(|d| d.day);
        all
    }

    /// Pages `ids`, to read on another thread.
    pub fn days_job(&self, ids: Vec<String>) -> DaysJob { DaysJob { store: self.only(ids.iter().map(String::as_str)), ids } }

    /// The day page `id` is the daily note of, in its vault.
    pub fn day_of(&self, id: &str) -> Option<Day> {
        let v = VaultProfile::find(self.vault_file(id)?.parent()?)?;
        v.days().day_of(&vault_links::from_vault(&v.root, &self.top_dir, &self.index[id].rel)?)
    }

    /// The page of this library whose file is at `path`.
    pub fn page_at(&self, path: &Path) -> Option<String> {
        let rel = path.strip_prefix(&self.top_dir).ok()?.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
        self.ids_at(&rel).pop()
    }

    /// `doc` as a new page at `path`, which nothing of the library has, unless a file is there already.
    pub fn make_page(&mut self, path: &Path, doc: &Document) -> Result<Made> {
        let (text, files) = self.text_of_new(path, doc);
        self.writes.set(self.writes.get() + 1);
        let made = make_new(path, text.as_bytes())?;
        // (one made empty is a topic)
        if matches!(made, Made::New(_)) && !text.is_empty() { self.made_here_at(path); }
        if let (Made::New(p), Some(dir)) = (&made, path.parent()) {
            for (src, rel) in files { let to = crate::paths::resolve(&rel, dir); if let Err(e) = crate::vfs::create_dir_all(to.parent().unwrap_or(dir)).and_then(|_| crate::vfs::copy(&src, &to).map(|_| ())) { self.warnings.push(format!("{}: {e}", p.display())); } }
        }
        Ok(made)
    }

    fn text_of_new(&self, path: &Path, doc: &Document) -> (String, Vec<(PathBuf, String)>) {
        let (text, files) = markdown_text(doc, None, &MdWrite { top: &self.top_dir, file: path, base: None, name: None, copied: None, mentions: None });
        (if doc.blocks.is_empty() { String::new() } else { text }, files)
    }

    /// Page `id`, opened now, is the file `make_page` made of `doc` before: its next save is an edit of that, whatever is in the file by now.
    pub fn read_as_made(&self, id: &str, path: &Path, doc: &Document) { let text = self.text_of_new(path, doc).0; self.loaded.borrow_mut().remove(id); self.set_loaded(id, text); }

    /// A page `make_page` made, once listed, is one of those a change of the library's files is taken back by.
    pub fn note_made(&self, id: &str) { self.record_file_change(id, None); }

    /// The folder new notes go in when they are made with no other said, from the library's top, by names: what
    /// `folder_at` finds or makes. None: not a vault's library, or the folder is not in this library.
    pub fn new_note_path(&self, near: Option<&str>) -> Option<Vec<String>> {
        let v = self.vault(near)?;
        // (beside the page in front, which only the window knows)
        if v.new_notes == NewNotes::BesideCurrent && near.is_none() { return None }
        let beside = near.and_then(|id| self.vault_file(id)).and_then(|p| Some(p.parent()?.to_path_buf())).unwrap_or_else(|| v.root.clone());
        let dir = v.new_note_dir(&beside);
        let rel = dir.strip_prefix(&self.top_dir).ok()?;
        Some(rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect())
    }

    /// The files `![[name]]` in page `id` may mean, as last listed or found beside it, at the vault's top or
    /// where it keeps attachments: none, one, or several that only a person can choose from.
    pub fn files_meant(&self, id: &str, name: &str) -> Vec<PathBuf> {
        let Some(page) = self.vault_file(id) else { return vec![] };
        let (Some(dir), Some(v)) = (page.parent(), page.parent().and_then(VaultProfile::find)) else { return vec![] };
        let name = name.trim().trim_start_matches('/');
        if name.is_empty() || crate::paths::blocked_share(name) { return vec![] }
        let mut out: Vec<PathBuf> = vec![];
        if name.starts_with("./") || name.starts_with("../") { return Some(crate::paths::resolve(name, dir)).filter(|p| p.fs_is_file()).into_iter().collect() }
        let low = name.to_lowercase();
        let ends = format!("/{low}");
        if let Some(f) = self.vault_files.as_ref().and_then(|f| f.iter().find(|f| f.root() == v.root)) {
            let of = |s: &std::collections::BTreeSet<String>| s.iter().filter(|p| { let p = p.to_lowercase(); p == low || p.ends_with(&ends) }).map(|p| crate::paths::resolve(p, &v.root)).collect::<Vec<_>>();
            out = of(f.seen());
            if out.is_empty() { out = of(f.hidden()); }
        }
        // (one listed is not found again by a name in another case, as Windows would)
        let listed: Vec<String> = out.iter().map(|p| p.to_string_lossy().to_lowercase()).collect();
        for d in [dir.to_path_buf(), v.attachments(dir), v.root.clone()] { let p = crate::paths::resolve(name, &d); if !out.contains(&p) && !listed.contains(&p.to_string_lossy().to_lowercase()) && p.fs_is_file() { out.push(p) } }
        out.retain(|p| p.fs_exists());
        out.sort();
        out
    }
}

#[cfg(test)]
mod tests;
