//! A page's own pictures and attachments beside it (#833, 图片存放位置 › 跟随文档): `周报.xml` keeps
//! them in `周报.assets/`, as Typora names a Markdown file's (`<file name>.assets`), so a page copied
//! with the folder beside it takes its pictures along. Where a page in the same folder has the
//! same name with another extension (`周报.md` beside `周报.xml`), each takes its full file name
//! (`周报.xml.assets/`); a `周报.assets/` such a pair already shares stays where it is. The folder
//! is the page's: it moves, is renamed and goes to the 回收站 with it (`relocate`, `trash_many`,
//! `untrash`, `purge_many`), and a copy of the page (创建副本, 从模板新建, a paste from another page)
//! takes copies of what it shows from another page's folder (`adopt_into`). Names inside are as in
//! the top-level folder's `.assets/` (`<uuid>.png`, `files/<uuid>/<name>`), and paths to them are
//! written as any other (docs/FORMAT.md): a DocxXML page's from the library, a Markdown file's from
//! its folder. Not shown in a folder (`library_paths::is_assets_dir`), always synced (`library_files::synced`).
//!
//! Only documents (DocxXML and Markdown) keep files beside them: a 画板's and a 数据表's are paths
//! a move does not rewrite, and stay in `.assets/`. The thumbnails and the copies of pictures from
//! the web stay in `.assets/` too, as caches.

use super::*;

impl Store {
    /// 图片存放位置 here: whether new pictures and attachments go beside their page (`Settings::assets_beside`).
    /// The old layout has no folders to put them in.
    pub fn assets_beside(&self) -> bool {
        if self.flat { return false }
        if self.v5 { return self.merged.borrow().get(meta::FOLDER_ITEM, "assets_beside").and_then(|v| v.as_bool()) != Some(false) }
        self.settings().assets_beside()
    }

    /// Whether page `id` keeps files of its own beside it (a document in the library's folders).
    fn keeps_own_files(&self, id: &str) -> bool {
        self.index.get(id).is_some_and(|m| !self.flat && !m.local() && m.folder.is_none() && m.kind.is_doc() && !m.rel.is_empty() && !m.obsidian_base() && !self.is_html(id))
    }

    /// The folder (relative to the library) the page whose file is at `rel` keeps its files in:
    /// `<stem>.assets` beside it, `<file name>.assets` when another page in its folder (not `own`)
    /// has the same stem.
    pub(super) fn own_dir_for(&self, rel: &str, own: Option<&str>) -> String {
        let (dir, name) = (parent_rel(rel), base_name(rel));
        let stem = stem_of(name);
        let shared = self.index.iter().any(|(k, m)| Some(k.as_str()) != own && !m.local() && m.folder.is_none() && parent_rel(&m.rel) == dir
            && !base_name(&m.rel).eq_ignore_ascii_case(name) && stem_of(base_name(&m.rel)).eq_ignore_ascii_case(stem));
        join_rel(dir, &format!("{}.assets", if shared { name } else { stem }))
    }

    /// Where new pictures and attachments of page `id` go (absolute; made when the first is
    /// written): its own folder when 图片存放位置 is 跟随文档 and it keeps one, else the top-level
    /// folder's `.assets/`. A page of an Obsidian vault has none beside it: what it shows waits there, and
    /// is copied where the vault keeps attachments when it is saved (`markdown::Attach`).
    pub fn assets_dir_for(&self, id: &str) -> PathBuf {
        if self.assets_beside() && self.keeps_own_files(id) && !self.in_vault(id) { return self.abs(&self.own_dir_of(id).unwrap_or_else(|| self.own_dir_for(&self.index[id].rel, Some(id)))) }
        crate::library_paths::assets_in(&self.top_dir)
    }

    /// Page `id`'s own folder as it is on disk (relative): the one beside it, by its name now or by
    /// its other name (`周报.assets`, `周报.md.assets`: which it is depends on the pages beside it,
    /// which come and go), that it shows something in. One it shows nothing from is not taken: it
    /// may be another page's of the same name.
    pub(super) fn own_dir_of(&self, id: &str) -> Option<String> {
        if !self.keeps_own_files(id) { return None }
        let rel = &self.index[id].rel;
        let (dir, name) = (parent_rel(rel), base_name(rel));
        let mut all = vec![self.own_dir_for(rel, Some(id))];
        for n in [stem_of(name), name] { let d = join_rel(dir, &format!("{n}.assets")); if !all.contains(&d) { all.push(d) } }
        all.into_iter().find(|d| self.abs(d).fs_is_dir() && self.shows_files_in(id, &format!("{d}/")))
    }

    /// The own folders of the pages in `moves` that go elsewhere with them: each (where it is, where
    /// it goes), relative. Nothing moves yet (`move_own_dirs`).
    pub(super) fn own_dir_moves(&self, moves: &[(String, String)]) -> Vec<(String, String)> {
        moves.iter().filter_map(|(id, to)| {
            let from = self.own_dir_of(id)?;
            let dest = self.own_dir_for(to, Some(id));
            (dest != from).then_some((from, dest))
        }).collect()
    }

    /// `own_dir_moves` done, once the pages and `folders` (each `<where it was>/` and where it is)
    /// have moved: a folder of pictures inside one of them is taken from where it is now. What fails
    /// to move stays, a warning.
    pub(super) fn move_own_dirs(&mut self, own: &[(String, String)], folders: &[(String, String)]) {
        for (from, dest) in own {
            let now = folders.iter().find_map(|(p, to)| format!("{from}/").strip_prefix(p.as_str()).map(|r| format!("{to}/{}", r.trim_end_matches('/')))).unwrap_or_else(|| from.clone());
            if now == *dest { continue }
            if let Err(e) = self.move_dir_into(&now, dest) { self.warnings.push(format!("未能移动文档的图片文件夹（{now}）：{e}")); }
        }
    }

    /// Folder `from` moved to `to` (both relative): renamed when `to` is free (or the same but for
    /// case), else what is in it moved in beside what is there, a name already there left where it was.
    pub(super) fn move_dir_into(&self, from: &str, to: &str) -> Result<()> {
        let (a, b) = (self.abs(from), self.abs(to));
        if let Some(p) = b.parent() { crate::vfs::create_dir_all(p)?; }
        if from.eq_ignore_ascii_case(to) || b.fs_symlink_metadata().is_err() { return Ok(crate::vfs::rename(&a, &b)?) }
        for e in crate::vfs::read_dir(&a)?.flatten() {
            let to = b.join(e.file_name());
            if to.fs_symlink_metadata().is_err() { crate::vfs::rename(e.path(), &to)?; }
        }
        // (emptied: gone; something left, as a name was taken, stays)
        let _ = crate::vfs::remove_dir(&a);
        Ok(())
    }

    /// The trashed page `id`'s own folder in the 回收站 (`.quiet/trash/<id>.assets`).
    pub(super) fn trashed_own_dir(&self, id: &str) -> PathBuf { self.internal().join("trash").join(format!("{id}.assets")) }

    /// Page `id`, gone to the 回收站, takes its own folder `own` (`own_dir_of` before it went) along:
    /// moved there, or copied when another page still shows something in it (that one keeps the original).
    pub(super) fn trash_own_dir(&mut self, id: &str, own: &str, going: &HashSet<&str>) {
        let (from, to) = (self.abs(own), self.trashed_own_dir(id));
        let prefix = format!("{own}/");
        let used = self.index.keys().filter(|k| k.as_str() != id && !going.contains(k.as_str())).any(|k| self.shows_files_in(k, &prefix));
        let r = if used { copy_tree(&from, &to) } else { across::move_entry(&from, &to).map_err(anyhow::Error::from) };
        if let Err(e) = r { self.warnings.push(format!("未能把文档的图片文件夹移入回收站（{own}）：{e}")); }
    }

    /// Folder `own` (relative), page `id`'s own folder, removed after the page left with copies of it,
    /// unless another page still shows something in it.
    pub(super) fn drop_own_dir(&mut self, id: &str, own: &str) {
        let prefix = format!("{own}/");
        if self.index.keys().any(|k| k != id && self.shows_files_in(k, &prefix)) { return }
        if let Err(e) = crate::vfs::remove_dir_all(self.abs(own)) { self.warnings.push(format!("未能删除文档原来的图片文件夹（{own}）：{e}")); }
    }

    /// Whether page `k`, as `list` last read it, shows or links to a file in folder `prefix`
    /// (relative to the library, ending in `/`).
    fn shows_files_in(&self, k: &str, prefix: &str) -> bool {
        let Some(m) = self.index.get(k).filter(|m| m.folder.is_none() && !m.local()) else { return false };
        let dir = parent_rel(&m.rel);
        let stamp = crate::vfs::metadata(self.path(k)).ok().and_then(|md| Some((md.modified().ok()?, md.len())));
        if let Some(p) = self.parsed.get(k).filter(|p| stamp == Some((p.0, p.1))) { return p.2.files.iter().any(|h| layout::link_path(dir, h).is_some_and(|t| t.starts_with(prefix))) }
        // Not listed yet: its file naming the folder is taken as showing something in it (a file that
        // can't be read, as showing it too, to be safe).
        let name = base_name(prefix.trim_end_matches('/'));
        crate::vfs::read(self.path(k)).map_or_else(|e| e.kind() != std::io::ErrorKind::NotFound, |b| {
            let t = String::from_utf8_lossy(&b);
            t.contains(name) || t.contains(&name.replace(' ', "%20"))
        })
    }

    /// Page `id`, back from the 回收站 at its place now, takes its own folder back beside it. What it
    /// shows from there is then found there (`own_file_instead`) and written for where that is, if
    /// it came back elsewhere or under another name.
    pub(super) fn untrash_own_dir(&mut self, id: &str) {
        let from = self.trashed_own_dir(id);
        if !from.fs_is_dir() || !self.keeps_own_files(id) { return }
        let dest = self.own_dir_for(&self.index[id].rel, Some(id));
        let r = (|| -> Result<()> {
            let to = self.abs(&dest);
            if let Some(p) = to.parent() { crate::vfs::create_dir_all(p)?; }
            if to.fs_symlink_metadata().is_err() { return Ok(across::move_entry(&from, &to)?) }
            for e in crate::vfs::read_dir(&from)?.flatten() {
                let t = to.join(e.file_name());
                if t.fs_symlink_metadata().is_err() { across::move_entry(&e.path(), &t)?; }
            }
            let _ = crate::vfs::remove_dir_all(&from);
            Ok(())
        })();
        if let Err(e) = r { self.warnings.push(format!("未能恢复文档的图片文件夹：{e}")); return }
        let Ok(text) = crate::vfs::read_to_string(self.path(id)) else { return };
        let Ok(doc) = self.parse_doc(id, &text) else { return };
        let out = self.serialize_doc(id, &doc, self.is_markdown(id).then_some(text.as_str()));
        if out != text && let Err(e) = self.doc_file(id).and_then(|p| write_atomic(&p, out.as_bytes())) { self.warnings.push(format!("未能更新恢复文档中的图片：{e}")); }
        self.parsed.remove(id);
    }

    /// `doc` (page `id`'s, or what goes into it) showing files from another page's own folder:
    /// those copied into `id`'s (or `.assets/`, `assets_dir_for`), and `doc` pointing at the
    /// copies; the same file copied once (`made`). Whether anything changed. The top-level
    /// folder's `.assets/` is everyone's and stays as it is.
    pub fn adopt_into(&self, id: &str, doc: &mut Document, made: &mut HashMap<PathBuf, PathBuf>) -> bool {
        if self.flat { return false }
        let mine = self.assets_dir_for(id);
        let mut changed = false;
        doc.map_sources(|src| {
            let at = Path::new(src);
            if !at.fs_is_absolute() || at.starts_with(&mine) { return None }
            let rel = crate::paths::portable_in(at, &self.top_dir)?;
            // the part of the path in a page's own folder (`工作/周报.assets/` + rest)
            let parts: Vec<&str> = rel.split('/').collect();
            let k = parts[..parts.len() - 1].iter().rposition(|p| crate::library_paths::is_assets_dir(p))?;
            let rest = parts[k + 1..].join("/");
            let to = self.copy_file_into(at, &mine, &rest, made)?;
            changed = true;
            Some(to.to_string_lossy().into_owned())
        });
        changed
    }

    /// `adopt_into` for page `id` as it is on disk: written when anything changed.
    pub(super) fn adopt_files(&mut self, id: &str) -> Result<()> {
        if self.flat || !self.index.get(id).is_some_and(|m| m.kind.is_doc()) { return Ok(()) }
        let text = crate::vfs::read_to_string(self.path(id))?;
        let mut doc = self.parse_doc(id, &text)?;
        if !self.adopt_into(id, &mut doc, &mut HashMap::new()) { return Ok(()) }
        let out = self.serialize_doc(id, &doc, self.is_markdown(id).then_some(text.as_str()));
        if out != text { self.write_text_over(id, &out, Some(&text))?; }
        self.parsed.remove(id);
        Ok(())
    }

    /// `files`, just put in the top-level folder's `.assets/` for page `id` (by the command line, an
    /// import), moved into its own folder when its new files go there (`assets_dir_for`), and the
    /// page written to show them there. What else it shows is left as it is. Each file moved, and where to.
    pub fn settle_files(&mut self, id: &str, files: &[PathBuf]) -> Result<Vec<(PathBuf, PathBuf)>> {
        let (mine, shared) = (self.assets_dir_for(id), crate::library_paths::assets_in(&self.top_dir));
        if files.is_empty() || mine == shared || !self.index.get(id).is_some_and(|m| m.kind.is_doc()) { return Ok(vec![]) }
        let text = crate::vfs::read_to_string(self.path(id))?;
        let mut doc = self.parse_doc(id, &text)?;
        let mut failed = None;
        let mut moved: HashMap<PathBuf, PathBuf> = HashMap::new();
        doc.map_sources(|src| {
            let at = Path::new(src);
            if let Some(to) = moved.get(at) { return Some(to.to_string_lossy().into_owned()) }
            if !files.iter().any(|f| f == at) || !at.starts_with(&shared) { return None }
            let rest = at.strip_prefix(&shared).ok()?;
            let to = mine.join(rest);
            let r = to.parent().map_or(Ok(()), crate::vfs::create_dir_all).and_then(|_| if to.fs_exists() { Err(std::io::ErrorKind::AlreadyExists.into()) } else { crate::vfs::rename(at, &to) });
            if let Err(e) = r { failed.get_or_insert(e); return None }
            // an attachment's own folder (`files/<uuid>/`), emptied
            if let Some(p) = at.parent().filter(|p| *p != shared) { let _ = crate::vfs::remove_dir(p); }
            moved.insert(at.to_path_buf(), to.clone());
            Some(to.to_string_lossy().into_owned())
        });
        if !moved.is_empty() { self.save_editor(id, &doc)?; }
        match failed { Some(e) => Err(e.into()), None => Ok(moved.into_iter().collect()) }
    }

    /// File `from` copied into folder `dir` as `rest` (a path in it, with `/`): under that name, or a
    /// new one when it holds something else. The copy, once per file (`made`).
    pub(super) fn copy_file_into(&self, from: &Path, dir: &Path, rest: &str, made: &mut HashMap<PathBuf, PathBuf>) -> Option<PathBuf> {
        if let Some(p) = made.get(from) { return Some(p.clone()) }
        if !from.fs_is_file() && !crate::vfs::lazy(from) { return None }
        let mut to = rest.split('/').fold(dir.to_path_buf(), |p, s| p.join(s));
        let same = || crate::vfs::read(from).ok().zip(crate::vfs::read(&to).ok()).is_some_and(|(a, b)| a == b);
        if to.fs_exists() && !same() {
            let ext = from.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            to = dir.join(format!("{}{ext}", uuid::Uuid::new_v4()));
        }
        if !to.fs_exists() {
            crate::vfs::create_dir_all(to.parent()?).ok()?;
            crate::vfs::copy(from, &to).ok()?;
        }
        made.insert(from.to_path_buf(), to.clone());
        Some(to)
    }

    /// A source of page `id` not found where it is written that goes through a page's own folder
    /// (`<name>.assets/…`): the same file in `id`'s own folder, as after the page was copied to
    /// another library or folder, renamed in the Finder, or an older version of it restored.
    pub(super) fn own_file_instead(&self, id: &str, written: &Path) -> Option<PathBuf> {
        if !self.keeps_own_files(id) { return None }
        let parts: Vec<String> = written.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let k = parts[..parts.len().saturating_sub(1)].iter().rposition(|p| crate::library_paths::is_assets_dir(p))?;
        let rest = &parts[k + 1..];
        if rest.is_empty() || rest.iter().any(|p| p == "..") { return None }
        let rel = &self.index[id].rel;
        // its own folder now, and one of that name beside it (copied with it from elsewhere)
        [self.own_dir_for(rel, Some(id)), join_rel(parent_rel(rel), &parts[k])].into_iter()
            .map(|d| rest.iter().fold(self.abs(&d), |p, s| p.join(s)))
            .find(|p| p.fs_exists() || crate::vfs::lazy(p))
    }
}

/// Folder `from` copied to `to`, all it holds.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    crate::vfs::create_dir_all(to)?;
    for e in crate::vfs::read_dir(from)?.flatten() {
        let (a, b) = (e.path(), to.join(e.file_name()));
        if a.fs_is_dir() { copy_tree(&a, &b)?; } else { crate::vfs::copy(&a, &b)?; }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Block, BlockKind, RichText};

    fn image(src: &Path) -> Block { Block::new(BlockKind::Image { src_kind: "src".into(), src: src.to_string_lossy().into_owned(), width: None, height: None, caption: None, crop: None, share: None }, RichText::default()) }
    fn page(title: &str, blocks: Vec<Block>) -> Document { Document { title: RichText::plain(title), blocks, ..Default::default() } }
    /// A picture put in page `id`'s own folder, as the editor puts one, and shown in it.
    fn picture(s: &mut Store, id: &str, name: &str) -> PathBuf {
        let p = s.assets_dir_for(id).join(name);
        crate::vfs::create_dir_all(p.parent().unwrap()).unwrap();
        crate::vfs::write(&p, name.as_bytes()).unwrap();
        let mut doc = s.load(id).unwrap();
        doc.blocks.push(image(&p));
        s.save_editor(id, &doc).unwrap();
        p
    }
    fn shown(s: &Store, id: &str) -> Vec<PathBuf> { s.load(id).unwrap().asset_sources().iter().map(PathBuf::from).collect() }
    fn text(s: &Store, id: &str) -> String { crate::vfs::read_to_string(s.path(id)).unwrap() }
    /// Whether page `id`'s file names picture `src` (absolute) where it is, as its format writes a
    /// path (a Quiet document from the library, Markdown from itself): not found only by looking
    /// in its own folder instead (`own_file_instead`).
    fn names_it(s: &Store, id: &str, src: &Path) -> bool {
        let Ok(rel) = src.strip_prefix(&s.top_dir) else { return false };
        let rel = rel.to_string_lossy().replace('\\', "/");
        let from = if s.is_markdown(id) { parent_rel(&s.index[id].rel) } else { "" };
        let t = text(s, id);
        // each path written: `src="…"` and `](…)` (`<…>` and `%20` as Markdown writes them)
        let hrefs = t.split("src=\"").skip(1).filter_map(|r| r.split('"').next())
            .chain(t.split("](").skip(1).filter_map(|r| r.split(')').next()).map(|h| h.trim_start_matches('<').trim_end_matches('>')));
        hrefs.into_iter().any(|h| layout::link_path(from, h).is_some_and(|r| r == rel))
    }

    /// A Markdown file's picture written through its own folder's name (`../生活/x.png`, in 生活):
    /// right until that folder is renamed, so it is written again then (seed 174).
    #[test]
    fn a_path_through_a_renamed_folder_is_written_again() {
        let d = crate::vfs::TestDir::new("fdl-own-through");
        let mut s = Store::open_at(d.to_path_buf()).unwrap();
        let f = s.create_folder("生活", None).unwrap();
        crate::vfs::create_dir_all(d.join("生活/图")).unwrap();
        crate::vfs::write(d.join("生活/图/x.png"), b"x").unwrap();
        crate::vfs::write(d.join("生活/记.md"), "![](../生活/图/x.png)\n").unwrap();
        let _ = s.list();
        let id = s.index.iter().find(|(_, m)| m.rel == "生活/记.md").map(|(k, _)| k.clone()).unwrap();
        s.rename(&f, "工作").unwrap();
        assert!(names_it(&s, &id, &d.join("工作/图/x.png")), "{}", text(&s, &id));
    }

    /// The window's way, as found on 0.2.14's release run: a page's picture saved after a listing
    /// was cached, Quiet opened again (that cache read back), listed on a writer and taken over
    /// (`adopt`), and each sidebar change made by a writer of its own and taken over too. The
    /// own folder goes along each time: renamed, moved into a folder, into another top-level
    /// folder, to the 回收站 and back, and gone when the 回收站 is emptied.
    #[test]
    fn the_windows_writers_take_the_folder_along() {
        let d = crate::vfs::TestDir::new("fdl-own-window");
        let open = |d: &Path| { let mut s = Store::open_at(d.to_path_buf()).unwrap(); let mut w = s.tree_writer(); w.list_with(None, true); s.adopt(w); s };
        let with = |s: &mut Store, f: &mut dyn FnMut(&mut Store) -> Result<()>| { let mut w = s.tree_writer(); f(&mut w).unwrap(); w.list(); s.adopt(w); };
        let mut s = Store::open_at(d.to_path_buf()).unwrap();
        let id = s.create_from_in(&page("图文", vec![Block::text("x")]), None).unwrap();
        let folder = s.create_folder("乙", None).unwrap();
        let _ = s.list();
        picture(&mut s, &id, "a.png");
        drop(s);
        let mut s = open(&d);
        with(&mut s, &mut |w| w.rename(&id, "图文改").map(|_| ()));
        assert!(d.join("图文改.assets/a.png").fs_is_file() && !d.join("图文.assets").fs_exists(), "renamed, its folder stayed");
        assert_eq!(shown(&s, &id), vec![d.join("图文改.assets/a.png")]);
        assert!(text(&s, &id).contains("src=\"图文改.assets/a.png"), "{}", text(&s, &id));
        with(&mut s, &mut |w| w.move_in_tree(&id, Some(&folder), None));
        assert!(d.join("乙/图文改.assets/a.png").fs_is_file() && !d.join("图文改.assets").fs_exists(), "moved, its folder stayed");
        assert!(names_it(&s, &id, &d.join("乙/图文改.assets/a.png")), "{}", text(&s, &id));
        with(&mut s, &mut |w| w.delete(&id, None));
        assert!(!d.join("乙/图文改.assets").fs_exists(), "deleted, its folder stayed");
        with(&mut s, &mut |w| w.restore(&id).map(|_| ()));
        assert_eq!(shown(&s, &id), vec![d.join("乙/图文改.assets/a.png")]);
        assert!(shown(&s, &id)[0].fs_is_file() && names_it(&s, &id, &d.join("乙/图文改.assets/a.png")), "{}", text(&s, &id));
        // into another top-level folder, from the window's writers of both
        let e = crate::vfs::TestDir::new("fdl-own-window-to");
        drop(Store::open_at(e.to_path_buf()).unwrap());
        let mut s = open(&d);
        let mut t = open(&e);
        let (mut a, mut b) = (s.tree_writer(), t.tree_writer());
        a.move_across(&mut b, &id, None, super::super::Place::Before(None)).unwrap();
        a.list(); b.list(); s.adopt(a); t.adopt(b);
        assert!(e.join("图文改.assets/a.png").fs_is_file() && !d.join("乙/图文改.assets").fs_exists(), "across, its folder stayed");
        assert_eq!(shown(&t, &id), vec![e.join("图文改.assets/a.png")]);
        assert!(names_it(&t, &id, &e.join("图文改.assets/a.png")), "{}", text(&t, &id));
        // to the 回收站 and emptied from there
        with(&mut t, &mut |w| w.delete(&id, None));
        assert!(!e.join("图文改.assets").fs_exists() && t.trashed_own_dir(&id).fs_is_dir());
        with(&mut t, &mut |w| w.purge(&id));
        assert!(!t.trashed_own_dir(&id).fs_exists(), "emptied, its folder stayed in the 回收站");
    }

    /// #833: a page's pictures go beside it, named after it, written from the top-level folder, and
    /// its folder is no folder of notes; they move, are renamed and come back with it.
    #[test]
    fn a_pages_pictures_live_beside_it_and_go_where_it_goes() {
        let d = crate::vfs::TestDir::new("fdl-own-assets");
        let mut s = Store::open_at(d.to_path_buf()).unwrap();
        let work = s.create_folder("工作", None).unwrap();
        let id = s.create_from_in(&page("周报", vec![Block::text("x")]), Some(&work)).unwrap();
        assert_eq!(s.assets_dir_for(&id), d.join("工作/周报.assets"));
        let p = picture(&mut s, &id, "a.png");
        assert!(text(&s, &id).contains("工作/周报.assets/a.png"), "{}", text(&s, &id));
        // another page showing it
        let other = s.create_from_in(&page("别处", vec![image(&p)]), None).unwrap();
        let mut again = Store::open_at(d.to_path_buf()).unwrap();
        assert!(again.index.values().all(|m| !m.rel.contains(".assets")), "an own folder is listed");
        assert_eq!(shown(&again, &id), vec![p.clone()]);
        // renamed: the folder too, and both pages point there
        again.rename(&id, "月报").unwrap();
        let q = d.join("工作/月报.assets/a.png");
        assert!(q.fs_is_file() && !d.join("工作/周报.assets").fs_exists());
        assert_eq!(shown(&again, &id), vec![q.clone()]);
        assert_eq!(shown(&again, &other), vec![q.clone()]);
        // moved to the top
        again.move_in_tree(&id, None, None).unwrap();
        let r = d.join("月报.assets/a.png");
        assert!(r.fs_is_file() && !d.join("工作/月报.assets").fs_exists());
        assert_eq!(shown(&again, &id), vec![r.clone()]);
        assert_eq!(shown(&again, &other), vec![r.clone()]);
        // to the 回收站: copied while another page still shows it; alone, moved
        crate::vfs::remove_file(again.path(&other)).ok();
        let mut s = Store::open_at(d.to_path_buf()).unwrap();
        s.delete(&id, None).unwrap();
        assert!(!d.join("月报.assets").fs_exists() && s.trashed_own_dir(&id).join("a.png").fs_is_file());
        s.restore(&id).unwrap();
        assert!(r.fs_is_file() && !s.trashed_own_dir(&id).fs_exists());
        assert_eq!(shown(&s, &id), vec![r.clone()]);
        s.delete(&id, None).unwrap();
        s.purge(&id).unwrap();
        assert!(!s.trashed_own_dir(&id).fs_exists() && !r.fs_exists());
    }

    /// A folder renamed takes its pages' own folders along; a page given a child page (its folder and
    /// 正文 made) takes its own into the folder, beside the 正文.
    #[test]
    fn folders_and_child_pages_take_them_along() {
        let d = crate::vfs::TestDir::new("fdl-own-assets-folders");
        let mut s = Store::open_at(d.to_path_buf()).unwrap();
        let work = s.create_folder("工作", None).unwrap();
        let id = s.create_from_in(&page("周报", vec![Block::text("x")]), Some(&work)).unwrap();
        picture(&mut s, &id, "a.png");
        let other = s.create_from_in(&page("别处", vec![image(&d.join("工作/周报.assets/a.png"))]), None).unwrap();
        s.rename(&work, "项目").unwrap();
        let p = d.join("项目/周报.assets/a.png");
        assert!(p.fs_is_file());
        assert_eq!(shown(&s, &id), vec![p.clone()]);
        assert_eq!(shown(&s, &other), vec![p.clone()]);
        s.create_child(&id, &page("子页", vec![Block::text("y")])).unwrap();
        let q = d.join("项目/周报/周报.assets/a.png");
        assert!(q.fs_is_file() && !d.join("项目/周报.assets").fs_exists(), "{:?}", s.index[&id].rel);
        assert_eq!(shown(&s, &id), vec![q.clone()]);
        assert_eq!(shown(&s, &other), vec![q]);
        // the folder, with its 正文, renamed as one
        let folder = s.index[&id].parent.clone().unwrap();
        s.rename(&folder, "周记").unwrap();
        let r = d.join("项目/周记/周记.assets/a.png");
        assert!(r.fs_is_file(), "{:?}", s.index[&id].rel);
        assert_eq!(shown(&s, &id), vec![r.clone()]);
        assert_eq!(shown(&s, &other), vec![r]);
    }

    /// Moved to another top-level folder, a page takes its pictures into its own folder there.
    #[test]
    fn across_libraries_too() {
        let (a, b) = (crate::vfs::TestDir::new("fdl-own-assets-a"), crate::vfs::TestDir::new("fdl-own-assets-b"));
        let (mut s, mut t) = (Store::open_at(a.to_path_buf()).unwrap(), Store::open_at(b.to_path_buf()).unwrap());
        let id = s.create_from_in(&page("周报", vec![Block::text("x")]), None).unwrap();
        picture(&mut s, &id, "a.png");
        s.move_across(&mut t, &id, None, super::super::Place::Before(None)).unwrap();
        assert!(!a.join("周报.assets").fs_exists());
        assert_eq!(shown(&t, &id), vec![b.join("周报.assets/a.png")]);
    }

    /// Trashed while another page shows its picture, the other keeps it.
    #[test]
    fn a_picture_another_page_shows_stays_when_its_page_is_trashed() {
        let d = crate::vfs::TestDir::new("fdl-own-assets-shared");
        let mut s = Store::open_at(d.to_path_buf()).unwrap();
        let id = s.create_from_in(&page("周报", vec![Block::text("x")]), None).unwrap();
        let p = picture(&mut s, &id, "a.png");
        let other = s.create_from_in(&page("别处", vec![image(&p)]), None).unwrap();
        let mut s = Store::open_at(d.to_path_buf()).unwrap();
        s.delete(&id, None).unwrap();
        assert!(p.fs_is_file() && s.trashed_own_dir(&id).join("a.png").fs_is_file());
        assert_eq!(shown(&s, &other), vec![p]);
    }

    /// 创建副本 and a paste from another page take copies of what they show from its own folder;
    /// the top-level folder's `.assets/` stays everyone's.
    #[test]
    fn a_copy_takes_copies_of_its_pictures() {
        let d = crate::vfs::TestDir::new("fdl-own-assets-copy");
        let mut s = Store::open_at(d.to_path_buf()).unwrap();
        let id = s.create_from_in(&page("周报", vec![Block::text("x")]), None).unwrap();
        let p = picture(&mut s, &id, "a.png");
        let shared = crate::library_paths::assets_in(&d).join("s.png");
        crate::vfs::create_dir_all(shared.parent().unwrap()).unwrap();
        crate::vfs::write(&shared, b"s").unwrap();
        let mut doc = s.load(&id).unwrap();
        doc.blocks.push(image(&shared));
        s.save_editor(&id, &doc).unwrap();
        let copy = s.duplicate(&id, "周报 副本").unwrap();
        let q = d.join("周报 副本.assets/a.png");
        assert_eq!(shown(&s, &copy), vec![q.clone(), shared.clone()]);
        assert_eq!(crate::vfs::read(&q).unwrap(), b"a.png");
        assert!(p.fs_is_file());
        // a paste into a third page
        let third = s.create_from_in(&page("第三", vec![Block::text("")]), None).unwrap();
        let mut pasted = s.load(&id).unwrap();
        assert!(s.adopt_into(&third, &mut pasted, &mut HashMap::new()));
        assert_eq!(pasted.asset_sources().iter().map(PathBuf::from).collect::<Vec<_>>(), vec![d.join("第三.assets/a.png"), shared.clone()]);
    }

    /// A Markdown file names its pictures from itself, as Typora does (`周报.assets/a.png`); a page
    /// beside one of the same name takes its full file name.
    #[test]
    fn markdown_and_pages_of_the_same_name() {
        let d = crate::vfs::TestDir::new("fdl-own-assets-md");
        let mut s = Store::open_at(d.to_path_buf()).unwrap();
        let work = s.create_folder("工作", None).unwrap();
        let md = s.create_markdown_in(&page("周报", vec![Block::text("x")]), "", Some(&work)).unwrap();
        assert_eq!(s.index[&md].rel, "工作/周报.md");
        assert_eq!(s.assets_dir_for(&md), d.join("工作/周报.assets"));
        picture(&mut s, &md, "a.png");
        assert!(text(&s, &md).contains("](周报.assets/a.png)") || text(&s, &md).contains("src=\"周报.assets/a.png\""), "{}", text(&s, &md));
        let xml = s.create_from_in(&page("周报", vec![Block::text("y")]), Some(&work)).unwrap();
        assert_eq!(s.index[&xml].rel, "工作/周报.xml");
        assert_eq!(s.assets_dir_for(&xml), d.join("工作/周报.xml.assets"));
        // the Markdown file's folder is now named by its full name too, and found there all the same
        assert_eq!(shown(&s, &md), vec![d.join("工作/周报.assets/a.png")]);
    }

    /// 图片存放位置 › 顶层文件夹: the top-level folder's `.assets/`, as before.
    #[test]
    fn the_setting_puts_them_in_the_top_level_folder() {
        let d = crate::vfs::TestDir::new("fdl-own-assets-off");
        let mut s = Store::open_at(d.to_path_buf()).unwrap();
        let id = s.create_from_in(&page("周报", vec![Block::text("x")]), None).unwrap();
        assert!(s.assets_beside());
        let mut v = s.settings();
        v.set_assets_beside(false);
        s.save_settings(&v).unwrap();
        assert!(!s.assets_beside() && !Store::open_at(d.to_path_buf()).unwrap().assets_beside());
        assert_eq!(s.assets_dir_for(&id), crate::library_paths::assets_in(&d));
        // what the command line copied in stays there
        let p = crate::library_paths::assets_in(&d).join("c.png");
        crate::vfs::create_dir_all(p.parent().unwrap()).unwrap();
        crate::vfs::write(&p, b"c").unwrap();
        s.settle_files(&id, std::slice::from_ref(&p)).unwrap();
        assert!(p.fs_is_file());
    }

    /// The command line and an import copy into `.assets/`, then beside the page that shows them.
    #[test]
    fn copied_in_pictures_settle_beside_their_page() {
        let d = crate::vfs::TestDir::new("fdl-own-assets-settle");
        let mut s = Store::open_at(d.to_path_buf()).unwrap();
        let assets = crate::library_paths::assets_in(&d);
        crate::vfs::create_dir_all(assets.join("files/u")).unwrap();
        let (p, f, old) = (assets.join("c.png"), assets.join("files/u/r.pdf"), assets.join("old.png"));
        for x in [&p, &f, &old] { crate::vfs::write(x, b"c").unwrap(); }
        let id = s.create_from_in(&page("周报", vec![image(&p), image(&old)]), None).unwrap();
        assert_eq!(s.settle_files(&id, &[p.clone(), f.clone()]).unwrap(), vec![(p.clone(), d.join("周报.assets/c.png"))]);
        assert_eq!(shown(&s, &id), vec![d.join("周报.assets/c.png"), old.clone()]);
        assert!(!p.fs_exists() && f.fs_is_file() && old.fs_is_file());
    }

    /// A picture not where the page says, as after a copy from another library or a rename in
    /// the Finder: found in the page's own folder.
    #[test]
    fn a_picture_is_found_in_the_pages_own_folder() {
        let d = crate::vfs::TestDir::new("fdl-own-assets-found");
        let mut s = Store::open_at(d.to_path_buf()).unwrap();
        let work = s.create_folder("工作", None).unwrap();
        let id = s.create_from_in(&page("周报", vec![Block::text("x")]), Some(&work)).unwrap();
        crate::vfs::create_dir_all(d.join("工作/周报.assets")).unwrap();
        crate::vfs::write(d.join("工作/周报.assets/a.png"), b"a").unwrap();
        let file = s.path(&id);
        let t = text(&s, &id).replace("<p>x</p>", "<img src=\"别的/旧名.assets/a.png\"/>");
        assert!(t.contains("旧名.assets"), "{t}");
        crate::vfs::write(&file, t).unwrap();
        let s = Store::open_at(d.to_path_buf()).unwrap();
        assert_eq!(shown(&s, &id), vec![d.join("工作/周报.assets/a.png")]);
    }

    /// 检查未使用资源 looks in the pages' own folders too, and takes from there.
    #[test]
    fn the_sweep_looks_in_own_folders() {
        let d = crate::vfs::TestDir::new("fdl-own-assets-sweep");
        let mut s = Store::open_at(d.to_path_buf()).unwrap();
        let id = s.create_from_in(&page("周报", vec![Block::text("x")]), None).unwrap();
        picture(&mut s, &id, "used.png");
        crate::vfs::write(d.join("周报.assets/spare.png"), b"s").unwrap();
        let unused = Store::unused_assets_at(d.to_path_buf(), vec![], vec![]).unwrap();
        assert_eq!(unused, vec![("周报.assets/spare.png".to_string(), 1)]);
        let files: Vec<String> = crate::asset_users::asset_files(&d).into_iter().map(|f| f.name).collect();
        assert!(files.contains(&"周报.assets/spare.png".to_string()) && files.contains(&"周报.assets/used.png".to_string()));
        assert_eq!(Store::remove_unused_assets(&d, &["周报.assets/spare.png".into(), "../x.assets/y.png".into()]), 1);
        assert!(!d.join("周报.assets/spare.png").fs_exists() && d.join("周报.assets/used.png").fs_is_file());
    }

    #[test]
    fn own_folders_sync_whole_and_never_show() {
        for p in ["周报.assets/a.png", "工作/周报.assets/files/u/r.zip", "工作/周报.xml.assets/a.heic"] { assert!(crate::library_files::synced(p), "{p}"); }
        for p in ["工作/周报.assets/.DS_Store", "周报.assets/node_modules/x.png"] { assert!(!crate::library_files::synced(p), "{p}"); }
        assert!(crate::library_paths::is_assets_dir("周报.assets") && crate::library_paths::is_assets_dir("A.XML.Assets"));
        assert!(!crate::library_paths::is_assets_dir(".assets") && !crate::library_paths::is_assets_dir("assets") && !crate::library_paths::is_assets_dir("周报"));
    }

    /// Random moves, renames, copies, child pages and trips to the 回收站 and back, pages showing each
    /// other's pictures: every picture a page shows stays where it says, and no own folder is listed.
    /// (A page in the 回收站 is not rewritten when what it shows from another page moves, as its links
    /// are not: back, it finds its own pictures, not necessarily those, which are let be from then on,
    /// in its copies too.) `FDL_FUZZ_SEEDS` runs more seeds.
    #[test]
    fn random_library_moves_keep_every_picture() {
        for seed in crate::editor::fuzz_tests::seeds_from_env(6) { random_run(seed) }
    }

    fn random_run(seed: u64) {
        let mut state = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let mut rand = |n: usize| { state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); ((state >> 33) as usize) % n.max(1) };
        let d = crate::vfs::TestDir::new(&format!("fdl-own-assets-fuzz-{seed}"));
        let mut s = Store::open_at(d.to_path_buf()).unwrap();
        let names = ["周报", "月报", "Plan", "a b", "周报 (2)"];
        let mut folders = vec![s.create_folder("工作", None).unwrap(), s.create_folder("生活", None).unwrap()];
        let mut pages: Vec<String> = vec![];
        let mut trashed: Vec<String> = vec![];
        let mut stale: HashSet<(String, String)> = HashSet::new();
        let file = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        for step in 0..30 {
            let live: Vec<String> = pages.iter().filter(|p| s.index.contains_key(*p)).cloned().collect();
            let pick = |r: usize, v: &[String]| v.get(r % v.len().max(1)).cloned();
            let op = rand(9);
            let what = format!("seed {seed} step {step} op {op}");
            let r: Result<()> = match op {
                0 | 1 => {
                    let parent = if rand(3) == 0 { None } else { pick(rand(99), &folders) };
                    let id = if rand(2) == 0 { s.create_from_in(&page(names[rand(names.len())], vec![Block::text("x")]), parent.as_deref()) }
                        else { s.create_markdown_in(&page(names[rand(names.len())], vec![Block::text("x")]), "", parent.as_deref()) }.unwrap();
                    picture(&mut s, &id, &format!("p{step}.png"));
                    // and one of another page's
                    if let Some(o) = pick(rand(99), &live) && let Some(src) = shown(&s, &o).first().cloned() {
                        let mut doc = s.load(&id).unwrap();
                        doc.blocks.push(image(&src));
                        s.save_editor(&id, &doc).unwrap();
                    }
                    pages.push(id);
                    Ok(())
                }
                2 => match pick(rand(99), &live) { Some(id) => s.rename(&id, names[rand(names.len())]).map(|_| ()), None => Ok(()) },
                3 => match pick(rand(99), &live) {
                    Some(id) => { let to = if rand(3) == 0 { None } else { pick(rand(99), &folders) }; s.move_in_tree(&id, to.as_deref(), None) }
                    None => Ok(()),
                },
                4 => match pick(rand(99), &folders) { Some(f) => s.rename(&f, ["工作", "项目", "生活 2"][rand(3)]).map(|_| ()), None => Ok(()) },
                5 => match pick(rand(99), &live) { Some(id) => s.duplicate(&id, &format!("副本 {step}")).map(|c| {
                    let gone: Vec<(String, String)> = stale.iter().filter(|(k, _)| *k == id).map(|(_, n)| (c.clone(), n.clone())).collect();
                    stale.extend(gone);
                    pages.push(c)
                }), None => Ok(()) },
                6 => match pick(rand(99), &live) {
                    Some(id) if s.index[&id].kind.is_doc() && !s.index[&id].markdown => s.create_child(&id, &page("子页", vec![Block::text("y")])).map(|c| {
                        pages.push(c);
                        if let Some(f) = s.index[&id].parent.clone() { folders.push(f) }
                    }),
                    _ => Ok(()),
                },
                7 => match pick(rand(99), &live) { Some(id) => { trashed.push(id.clone()); s.delete(&id, None) } None => Ok(()) },
                _ => match trashed.pop() { Some(id) => s.restore(&id).map(|_| for p in shown(&s, &id) { if !p.fs_is_file() { stale.insert((id.clone(), file(&p))); } }), None => Ok(()) },
            };
            // a refusal (a name taken, a folder into itself) is fine; what was done must hold
            if let Err(e) = r { let _ = e; }
            folders.retain(|f| s.index.contains_key(f));
            assert!(s.index.values().all(|m| !m.rel.split('/').any(crate::library_paths::is_assets_dir)), "{what}: an own folder is listed");
            let mut again = Store::open_at(d.to_path_buf()).unwrap();
            let _ = again.list();
            for id in pages.iter().filter(|p| again.index.contains_key(*p)) {
                for src in shown(&again, id).into_iter().filter(|p| !stale.contains(&(id.clone(), file(p)))) {
                    assert!(src.fs_is_file(), "{what}: {} shows {} ({:?})", again.index[id].rel, src.display(), crate::vfs::read_to_string(again.path(id)).ok());
                    assert!(names_it(&again, id, &src), "{what}: {} shows {} only by looking in its own folder ({:?})", again.index[id].rel, src.display(), crate::vfs::read_to_string(again.path(id)).ok());
                }
            }
            s = again;
        }
    }
}
