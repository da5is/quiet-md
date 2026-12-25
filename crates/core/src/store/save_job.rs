//! An editor's save written off the window's thread. Serializing and writing a big page takes tens
//! of milliseconds (a million characters: 12 ms to serialize, 7 to write and sync, 4 to read it
//! back twice, 85 to keep the text it replaces in the object store), which typing feels.
//!
//! Three hops. The window's thread hands over what the save needs ([`Store::save_job`]: how to
//! make a copy of the page, what its file held when last read or written, where its versions go);
//! another thread makes the copy and finds what in it is to be looked up in the library
//! ([`SaveJob::prepare`]: its 数据表, the pages it mentions), which the window's thread looks up
//! ([`Store::save_job_ready`]: a few ids); another thread puts the page in the form its file takes,
//! reads, serializes, writes and keeps the text it replaces as a version, under the library's lock
//! ([`SaveJob::run`]); the window's thread takes the result back ([`Store::save_done`]: the index,
//! the baseline, the title's file name). Nothing walks or copies the page on the window's thread:
//! between two saves of steady typing its core is clocked down and its caches are cold, and there a
//! copy of a million characters took 16 ms, a walk of it 5.
//!
//! A DocxXML page of a library in folders goes this way, and a Markdown page of one once this
//! library wrote its file itself, or a big one opened (`ReadsAs`): whether a save changes the text
//! at all is then a comparison, not a parse of the file (`Store::wrote_last`, `Store::reads_as`). A
//! smaller Markdown page's first save after it was read, one
//! with 评论 (their sidecar), one whose pictures are to be copied beside it, a 本机文件, a page
//! with a 数据表 to bring up to date, the old layout, and anything [`SaveJob::run`] finds not as it
//! was (changed outside, moved, gone) are saved on the window's thread as before
//! (`save_editor_naming_later_since`), which merges a change made outside.
//!
//! A big Markdown page's second job on writes only the sections edited (`markdown::Near`): the first leaves
//! where its text can be cut (`Written::take_near`), which the window hands to the next with what was
//! typed since (`SaveJob::since`).
use super::*;
use crate::disk::{Changed, write_over};
use crate::markdown::{NEAR_BYTES, Near, Since};

/// What writing one page needs, taken on the window's thread (`Store::save_job`).
pub struct SaveJob {
    id: String,
    file: PathBuf,
    /// Makes the copy of the page (`prepare`).
    make: Option<Box<dyn FnOnce() -> Option<Document> + Send>>,
    /// The page as the editor has it (handed back as it is: `Written::take_doc`), what the lists
    /// take from it, and what in it is to be looked up first.
    doc: Option<Document>,
    row: Option<SavedRow>,
    found: Found,
    /// The library folders holding it, innermost first: its pictures and files in them are written relative (`portable_sources`).
    tops: Vec<PathBuf>,
    /// Its folder, and where each page it mentions is (`links_to_paths`).
    dir: String,
    links: HashMap<String, String>,
    /// What the file held when the editor last read or wrote it (`Store::loaded`).
    base: Option<String>,
    locks: Vec<PathBuf>,
    /// `.quiet/format.json`, and the layouts this library was opened as (`begin_write`'s checks).
    format: (PathBuf, bool, bool),
    noting: Option<PathBuf>,
    /// Where a conflict is recorded (the library's key, the page's path there), and what was last seen of it.
    key: String,
    rel: String,
    seen: Option<PathBuf>,
    history: Option<Keep>,
    /// A Markdown page: what its text is written with (`markdown_text`).
    md: Option<MdJob>,
    /// The cuts of the text it was last written as, and what may have changed since (`since`).
    last: Option<(Near, Since)>,
}

/// A Markdown page's `MdWrite`, owned: the library, its file, the copies made beside it, its folder
/// (which mentions are relative to) and where each page it mentions is (`Store::save_job_ready`).
struct MdJob { top: PathBuf, path: PathBuf, copied: Option<HashMap<PathBuf, String>>, mentions: HashMap<String, String>, reads_as: Option<std::sync::Arc<String>> }

/// Where the text a save replaces is kept, and whether it was this library's own last save.
struct Keep { quiet_dir: PathBuf, top: PathBuf, recording: bool, objects: Option<(crate::objects::Objects, String)>, limit: u32, ours: bool }

/// What `SaveJob::run` did, for `Store::save_done`.
pub struct Written { id: String, title: String, outcome: Outcome, row: Option<SavedRow>, doc: Option<Document>, md: Option<MarkdownMeta>, near: Option<Near> }

/// What a page holds that its save must look up in the library first: its 数据表 (a moved one's
/// reference is brought up to date on the window's thread) and the pages it mentions (written as paths).
#[derive(Default)]
struct Found { tables: Vec<crate::table_model::TableRef>, links: HashSet<String>, comments: bool }

impl Found {
    fn of(doc: &Document) -> Self {
        let mut f = Found::default();
        doc.for_each_block(|b| if let crate::model::BlockKind::DataTable(t) = &b.kind { f.tables.push(t.clone()) });
        layout::each_inline_ref(doc, &mut |i| if let Some(l) = i.doc_link() { f.links.insert(l.id.clone()); });
        f.comments = !doc.comments.is_empty();
        f
    }
}

/// What the lists take from the page saved, worked out on the job's thread too.
pub struct SavedRow {
    pub title: String,
    pub icon: Option<String>,
    pub body: String,
    pub reminders: Vec<crate::model::InlineReminder>,
    pub links: Vec<crate::model::DocLink>,
    pub tags: Vec<String>,
    pub aliases: Vec<String>,
}

impl SavedRow {
    pub fn of(doc: &Document) -> Self {
        SavedRow { title: doc.title.text.clone(), icon: doc.icon.clone(), body: doc.plain_text(), reminders: doc.reminders(), links: doc.doc_links(), tags: doc.tags(), aliases: doc.aliases() }
    }
}

enum Outcome {
    /// `xml` is on disk.
    Wrote { xml: String, warnings: Vec<String>, late: bool },
    /// A Markdown page read from elsewhere that the save doesn't change (`ReadsAs`): its file left alone.
    Same,
    /// Not as it was when handed over: saved on the window's thread instead.
    Again,
    Failed(anyhow::Error),
}

impl SaveJob {
    pub fn id(&self) -> &str { &self.id }

    /// What the page's last job left (`Written::take_near`) and what may have changed since: a big Markdown
    /// page is then written by the sections edited (`markdown::Near`).
    pub fn since(&mut self, near: Near, since: Since) { self.last = Some((near, since)); }

    /// The first hop, on any thread: the copy made, what the lists take from it, and what in it
    /// is to be looked up (`Store::save_job_ready`).
    pub fn prepare(&mut self) {
        let Some(make) = self.make.take() else { return };
        self.doc = make();
        if let Some(d) = &self.doc { self.row = Some(SavedRow::of(d)); self.found = Found::of(d); }
    }

    /// The last hop, on any thread: read, serialize, write. One job of a page at a time: the next
    /// is taken once this one's result is back (`save_done`), so the baseline it checks is current.
    pub fn run(mut self) -> Written {
        self.prepare();
        let title = self.row.as_ref().map(|r| r.title.trim().to_string()).unwrap_or_default();
        let (last, mut near) = (self.last.take(), None);
        let outcome = match &self.doc { Some(doc) => self.write(doc, last, &mut near), None => Outcome::Again };
        // what its editor holds that its text can't, for its `Meta` (`save_done`)
        let md = (self.md.is_some() && matches!(outcome, Outcome::Wrote { .. } | Outcome::Same)).then(|| self.doc.as_ref().map(|d| MarkdownMeta::of(&d.blocks))).flatten();
        Written { id: self.id, title, outcome, row: self.row, doc: self.doc, md, near }
    }

    /// `last`: what `since` was given; `near`: the cuts of the text written, for the next.
    fn write(&self, doc: &Document, last: Option<(Near, Since)>, near: &mut Option<Near>) -> Outcome {
        let mut held = vec![];
        for p in &self.locks { match lock_file(p) { Ok(f) => held.push(f), Err(e) => return Outcome::Failed(e) } }
        let _lock = WriteLock(held, self.noting.clone());
        // As `begin_write`: a library a newer Quiet changed meanwhile isn't written to here.
        let (format, v5, v6) = &self.format;
        let Some(marker) = crate::vfs::read(format).ok().and_then(|b| serde_json::from_slice::<FormatMarker>(&b).ok()) else { return Outcome::Again };
        if marker.format > FORMAT || (!v5 && marker.format >= 5) || (!v6 && marker.format >= 6) { return Outcome::Again }
        // Moved or gone meanwhile (a rename, the 回收站): saved where it is now, or not at all.
        let Ok(disk) = crate::vfs::read_to_string(&self.file) else { return Outcome::Again };
        // Changed outside since it was read: the window's thread merges the two.
        if self.base.as_ref().is_some_and(|b| *b != disk) { return Outcome::Again }
        // (an empty DocxXML file is a writer between truncating and writing: not written over here)
        if disk.trim().is_empty() { return Outcome::Again }
        // As its file takes it (`serialize_with_copies`, `write_doc_against`), on a copy of its own.
        let plain = self.md.is_some() || self.links.is_empty() && doc.comments.is_empty() && portable_sources_in(&self.tops, doc).is_none();
        let xml = if let Some(m) = &self.md {
            let mention = |to: &str| m.mentions.get(to).cloned();
            let w = MdWrite { top: &m.top, file: &m.path, base: None, name: None, copied: m.copied.as_ref(), mentions: Some(&mention) };
            let (text, files) = markdown_text_by(Some(&disk), doc.props.as_deref(), &w, |front, opts| {
                if let Some((text, n)) = last.and_then(|(n, since)| n.write(&since, doc, front, opts)) {
                    *near = Some(n);
                    return crate::markdown::Export { text, ..Default::default() };
                }
                let out = crate::markdown::write_file_with(doc, front, opts);
                // (a byte order mark is put back outside: the text read next is never this one)
                if out.text.len() >= NEAR_BYTES && out.files.is_empty() && !disk.starts_with('\u{feff}') { *near = Near::of(&out.text, doc); }
                out
            });
            // pictures to copy beside it first (an Obsidian vault's attachment folder): the window's thread
            if !files.is_empty() { return Outcome::Again }
            // as the file read writes itself: unchanged, its formatting the user's (`write_doc_against`)
            if disk != text && m.reads_as.as_ref().is_some_and(|r| **r == text) { *near = None; return Outcome::Same }
            text
        } else if plain { docxml::serialize(doc) } else {
            let mut doc = doc.clone();
            if !doc.comments.is_empty() { crate::comments::refresh_quotes(&mut doc); }
            let mut doc = portable_sources_in(&self.tops, &doc).unwrap_or(doc);
            if !self.links.is_empty() { links_to_paths_by(&self.dir, &mut doc, &|id| self.links.get(id).cloned()); }
            docxml::serialize(&doc)
        };
        let (mut warnings, mut late) = (vec![], false);
        if disk != xml {
            // Over what was just read and nothing else; what another program wrote at the very moment is kept (`write_text_over`).
            match write_over(&self.file, xml.as_bytes(), Some(disk.as_bytes()), true, Flush::Full).and_then(|done| guard::keep_late(done, &self.key, &self.rel, &xml, "另一个程序")) {
                Ok(l) => late = l,
                Err(e) if e.is::<Changed>() => return Outcome::Again,
                Err(e) => return Outcome::Failed(e),
            }
            if let Some(p) = &self.seen { guard::note_seen(p, &xml); }
            // As `write_doc_against`: best-effort, never failing the save.
            if let Some(k) = &self.history {
                let ours = k.ours;
                if k.recording { if ours { crate::objects::keep(&k.top, k.objects.as_ref().map_or("", |(_, rel)| rel), disk.as_bytes()) } else if let Some((o, rel)) = &k.objects { record_previous_in(o, &k.top, rel, disk.as_bytes(), true) } }
                else if let Err(e) = crate::versions::snapshot(&k.quiet_dir, &self.id, if self.md.is_some() { "md" } else { "xml" }, &disk, crate::time::now_ms(), k.limit, !ours) {
                    warnings.push(format!("保存版本历史失败：{e}"));
                }
            }
        }
        Outcome::Wrote { xml, warnings, late }
    }
}

impl Written {
    pub fn id(&self) -> &str { &self.id }
    /// The copy of the page the job wrote, as the editor had it: what the next copy can start from.
    pub fn take_doc(&mut self) -> Option<Document> { self.doc.take() }
    /// Where the text the job wrote can be cut, for the next job of the page (`SaveJob::since`).
    pub fn take_near(&mut self) -> Option<Near> { self.near.take() }
    /// What the lists take from the page saved.
    pub fn take_row(&mut self) -> Option<SavedRow> { self.row.take() }
}

impl Store {
    /// The save of the page `make` makes a copy of, as a job for other threads, or None when it
    /// is saved on this one as before (see the module). Until `save_done` (or a `save_job_ready`
    /// that says no), the page's file is the job's: `refresh_external` doesn't take what it
    /// writes for a change made outside.
    pub fn save_job(&mut self, id: &str, make: impl FnOnce() -> Option<Document> + Send + 'static) -> Option<SaveJob> {
        if self.flat || self.batch.lock.is_some() || self.kind(id) != DocKind::Doc { return None }
        let markdown = self.is_markdown(id);
        // (a Markdown page: once this library wrote it, and without 评论: see the module)
        let ours = self.written.borrow().get(id) == Some(&true);
        let reads_as = (markdown && !ours).then(|| self.loaded.borrow().get(id).and_then(|l| self.reads_as(id, l))).flatten();
        if markdown && ((!ours && reads_as.is_none()) || self.comment_seen.borrow().get(id).is_some_and(|c| !c.is_empty())) { return None }
        let m = self.index.get(id)?;
        if m.local() || m.read_only_file() || self.ensure_unlocked(id).is_err() { return None }
        // (what another copy changed in the library meanwhile is read once the job is back: `save_done`)
        let file = self.doc_file(id).ok()?;
        let base = self.loaded.borrow().get(id).cloned();
        let (keeps, limit) = self.history_setting();
        let history = keeps.then(|| Keep {
            quiet_dir: self.history_base(), top: self.top_dir.clone(), recording: self.recording(), objects: self.objects().zip(self.rel_of(id)), limit,
            ours: base.is_some() && self.written.borrow().get(id) == Some(&true),
        });
        let mut locks = vec![self.lock_path()];
        if !self.v5 { locks.push(self.internal().join(".lock")); }
        *self.saving.borrow_mut().entry(id.to_string()).or_default() += 1;
        Some(SaveJob {
            id: id.to_string(), file, make: Some(Box::new(make)), doc: None, row: None, found: Found::default(), tops: self.library_tops(id), dir: self.doc_dir(id), links: HashMap::new(),
            base, locks, format: (self.internal().join("format.json"), self.v5, self.v6), noting: self.noting(), key: self.key.clone(), rel: self.index[id].rel.clone(), seen: self.seen_file(id), history,
            md: markdown.then(|| MdJob { top: self.top_dir.clone(), path: self.path(id), copied: self.copied.borrow().get(id).cloned(), mentions: HashMap::new(), reads_as }),
            last: None,
        })
    }

    /// Between the hops (`SaveJob::prepare`, `SaveJob::run`): where the pages it mentions are, and
    /// whether its 数据表 are where it says. False when it is saved here instead (a copy not made,
    /// a 数据表 reference to bring up to date, as the file is written: `serialize_with_copies`).
    pub fn save_job_ready(&mut self, job: &mut SaveJob) -> bool {
        let ready = job.doc.is_some() && !job.found.tables.iter().any(|t| self.updated_table_ref(t).is_some()) && !(job.md.is_some() && job.found.comments);
        if ready && let Some(md) = &mut job.md {
            md.mentions = self.mention_paths(&job.id, &job.found.links);
        } else if ready { job.links = job.found.links.iter().filter_map(|l| Some((l.clone(), self.link_path(l)?))).collect(); }
        else { self.job_gone(&job.id); }
        ready
    }

    fn job_gone(&self, id: &str) { let mut s = self.saving.borrow_mut(); if let Some(n) = s.get_mut(id) { *n -= 1; if *n == 0 { s.remove(id); } } }

    /// A job's result taken back: what `save_editor_naming_later_since` returns (the page's
    /// metadata, whether its file name is due to follow its title), or None when the job left it
    /// to this thread (`save_editor_naming_later_since` then).
    pub fn save_done(&mut self, w: Written) -> Result<Option<(Meta, bool)>> {
        let id = w.id.as_str();
        self.job_gone(id);
        let (xml, warnings) = match w.outcome {
            Outcome::Again => return Ok(None),
            Outcome::Failed(e) => return Err(e),
            Outcome::Wrote { xml, warnings, late } => {
                if late { self.outside.borrow_mut().insert(id.to_string(), OutsideMerge { doc: None, conflicts: 1, by: "另一个程序".into() }); }
                (Some(xml), warnings)
            }
            Outcome::Same => (None, vec![]),
        };
        let _lock = self.begin_write()?;
        self.warnings.extend(warnings);
        // As `write_doc_against` under `save_editor_naming_later`: a move the title asks for is left to `follow_name`.
        // (a Markdown page is named by its file: renamed when its title isn't the file's name, never to nothing)
        let named = self.named_by_file(id);
        let renamed = named || self.parsed.get(id).is_some_and(|p| p.2.title != w.title);
        let changed = !named || (w.title != self.markdown_title(id) && !w.title.is_empty());
        let due = changed && self.title_moves(id, &w.title, renamed);
        if changed && !due && let Err(e) = self.follow_title(id, &w.title, renamed) { self.warnings.push(format!("未能按标题重命名文件：{e}")); }
        let m = self.index.get_mut(id).ok_or_else(|| anyhow::anyhow!("文档不存在"))?;
        m.modified = now();
        if let Some(md) = w.md { md.put(m) }
        let m = m.clone();
        self.save_index()?;
        // left alone, as the window's save leaves a page it doesn't change: the text it read stays the baseline
        let Some(xml) = xml else { self.written.borrow_mut().remove(id); return Ok(Some((m, due))) };
        self.parsed.remove(id);
        self.note_file(id);
        self.reads_as_gone(id);
        self.loaded.borrow_mut().insert(id.to_string(), xml);
        self.written.borrow_mut().insert(id.to_string(), true);
        Ok(Some((m, due)))
    }

    /// Whether a job (`save_job`) is writing `id` now.
    pub fn saving(&self, id: &str) -> bool { self.saving.borrow().contains_key(id) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib(name: &str) -> (crate::vfs::TestDir, Store) {
        let d = crate::vfs::TestDir::new(&format!("fdl-test-savejob-{name}"));
        let s = Store::open_at(d.to_path_buf()).unwrap();
        (d, s)
    }

    fn page(title: &str, text: &str) -> Document {
        let mut d = Document { title: crate::model::RichText::plain(title), ..Default::default() };
        d.blocks[0].text = crate::model::RichText::plain(text);
        d
    }

    /// `d`'s save as the window takes it through: made and looked through on another thread,
    /// looked up here, then written on another thread (`Written`, for `save_done`).
    fn through(s: &mut Store, id: &str, d: Document) -> Written {
        let mut job = s.save_job(id, move || Some(d)).expect("a DocxXML page goes off the thread");
        assert!(s.saving(id));
        let mut job = std::thread::spawn(move || { job.prepare(); job }).join().unwrap();
        assert!(s.save_job_ready(&mut job));
        std::thread::spawn(move || job.run()).join().unwrap()
    }

    /// Off the window's thread the file is what the window's own save writes, byte for byte
    /// (every block kind: all-blocks.xml; a mention, written as a path), and the history and
    /// baseline follow as they do.
    #[test]
    fn a_job_writes_what_the_window_would() {
        let fixture = crate::vfs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/all-blocks.xml")).unwrap();
        let mut all = docxml::parse(&fixture).unwrap();
        assert!(docxml::serialize(&all) == fixture, "all-blocks.xml round-trips byte for byte");
        let (_a, mut a) = lib("same-a");
        let (_b, mut b) = lib("same-b");
        let (ia, ib) = (a.create_from(&page("Same", "one")).unwrap(), b.create_from(&page("Same", "one")).unwrap());
        // a mention of another page, as the editor has it (by id)
        let ta = a.create_from(&page("Other", "x")).unwrap();
        let tb = b.create_from_in(&page("Other", "x"), None).unwrap();
        let mention = |to: &str| {
            let mut b = crate::model::Block::text("见 ");
            b.text.push("\u{fffc}", crate::model::Marks { inline: Some(docxml::to_inline(crate::model::InlineKind::DocLink(crate::model::InlineDocLink { id: to.into(), title: "Other".into() }))), ..Default::default() });
            b
        };
        a.load_for_edit(&ia, false).unwrap();
        b.load_for_edit(&ib, false).unwrap();
        all.blocks.push(mention(&ta));
        let (_, due_a) = a.save_editor_naming_later(&ia, &all).unwrap();
        all.blocks.pop();
        all.blocks.push(mention(&tb));
        let w = through(&mut b, &ib, all.clone());
        let (_, due) = b.save_done(w).unwrap().expect("written");
        assert!(due == due_a && !b.saving(&ib));
        let (fa, fb) = (crate::vfs::read_to_string(a.path(&ia)).unwrap(), crate::vfs::read_to_string(b.path(&ib)).unwrap());
        assert!(fa == fb, "the same bytes as the window's save");
        assert!(fb.contains("Other.xml"), "the mention written as a path");
        assert!(b.refresh_external(&ib).unwrap().is_none(), "its own write is no change made outside");
        // the title's file name is left to `follow_name`, as the window's save leaves it
        let w = through(&mut b, &ib, page("Renamed", "two"));
        let (_, due) = b.save_done(w).unwrap().unwrap();
        assert!(due);
        assert_eq!(a.versions(&ia).len(), b.versions(&ib).len(), "versions kept as the window's save keeps them");
    }

    /// While a job writes, the file holding its text is not taken for a change made outside.
    #[test]
    fn its_own_write_is_never_a_change_from_outside() {
        let (_d, mut s) = lib("ours");
        let id = s.create_from(&page("Ours", "one")).unwrap();
        s.load_for_edit(&id, false).unwrap();
        let w = through(&mut s, &id, page("Ours", "two"));
        // written, not yet taken back: the window's look at the disk passes it by
        assert!(s.refresh_external(&id).unwrap().is_none());
        s.save_done(w).unwrap().unwrap();
        assert!(s.refresh_external(&id).unwrap().is_none());
        // a change made outside after it is taken in
        crate::vfs::write(s.path(&id), docxml::serialize(&page("Ours", "three"))).unwrap();
        assert_eq!(s.refresh_external(&id).unwrap().unwrap().blocks[0].text.text, "three");
    }

    /// A change made outside while a job waited: nothing written over, the window's thread saves (and merges).
    #[test]
    fn a_change_from_outside_meanwhile_goes_back_to_the_window() {
        let (_d, mut s) = lib("outside");
        let id = s.create_from(&page("Out", "one")).unwrap();
        s.load_for_edit(&id, false).unwrap();
        let job = s.save_job(&id, || Some(page("Out", "mine"))).unwrap();
        let theirs = docxml::serialize(&page("Out", "theirs"));
        crate::vfs::write(s.path(&id), &theirs).unwrap();
        assert!(s.save_done(job.run()).unwrap().is_none(), "left to the window's thread");
        assert_eq!(crate::vfs::read_to_string(s.path(&id)).unwrap(), theirs);
        assert!(!s.saving(&id));
        // gone meanwhile (the 回收站, a move): the same
        let job = s.save_job(&id, || Some(page("Out", "mine"))).unwrap();
        crate::vfs::remove_file(s.path(&id)).unwrap();
        assert!(s.save_done(job.run()).unwrap().is_none());
        // no copy made: the same, nothing written
        crate::vfs::write(s.path(&id), &theirs).unwrap();
        s.load_for_edit(&id, false).unwrap();
        let mut job = s.save_job(&id, || None).unwrap();
        job.prepare();
        assert!(!s.save_job_ready(&mut job) && !s.saving(&id));
        assert_eq!(crate::vfs::read_to_string(s.path(&id)).unwrap(), theirs);
    }

    /// A write that fails is reported as the window's save reports it.
    #[cfg(unix)]
    #[test]
    fn a_failed_write_is_an_error() {
        use std::os::unix::fs::PermissionsExt;
        let (d, mut s) = lib("fails");
        let id = s.create_from(&page("Fails", "one")).unwrap();
        s.load_for_edit(&id, false).unwrap();
        let job = s.save_job(&id, || Some(page("Fails", "two"))).unwrap();
        let dir = s.path(&id).parent().unwrap().to_path_buf();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let r = s.save_done(job.run());
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(r.is_err());
        assert!(!s.saving(&id));
        drop(d);
    }

    /// A Markdown page goes off the thread once this library wrote its file: not its first save after
    /// it was read (whether the text changed at all takes a parse then), not with 评论.
    #[test]
    fn a_markdown_page_goes_once_written_here() {
        let (d, mut s) = lib("which");
        crate::vfs::write(d.join("note.md"), "# Note\n\ntext\n").unwrap();
        let md = s.list().into_iter().find(|e| s.is_markdown(&e.id)).unwrap().id;
        let mut doc = s.load_for_edit(&md, false).unwrap();
        assert!(s.save_job(&md, || Some(page("Note", "x"))).is_none(), "read, not written here yet");
        doc.blocks[0].text.push(" more", Default::default());
        s.save_editor_naming_later(&md, &doc).unwrap();
        let job = s.save_job(&md, || Some(page("Note", "x"))).expect("written here: off the thread");
        drop(job);
        s.job_gone(&md);
        // with a 评论 the window's thread writes its sidecar
        let mut with = doc.clone();
        with.comments.push(crate::model::Thread { id: "c000000000001".into(), quote: String::new(), whole: true, solved: None, replies: vec![] });
        let mut job = s.save_job(&md, move || Some(with)).unwrap();
        job.prepare();
        assert!(!s.save_job_ready(&mut job) && !s.saving(&md));
    }

    /// Off the window's thread a Markdown page is written as the window writes it, byte for byte
    /// (formatting kept where blocks didn't change, front matter, a mention as a path, a folded
    /// heading in its `Meta`), versions kept alike.
    #[test]
    fn a_markdown_job_writes_what_the_window_would() {
        let text = "---\ntags: [a]\n---\n\n# Head\n\nkept  *as*   typed\n\n* one\n* two\n\n## Fold\n\nunder it\n";
        let (da, mut a) = lib("md-a");
        let (db, mut b) = lib("md-b");
        for d in [&da, &db] { crate::vfs::write(d.join("Note.md"), text).unwrap(); crate::vfs::write(d.join("Other.md"), "x\n").unwrap(); }
        let ids = |s: &mut Store| { let l = s.list(); let f = |t: &str| l.iter().find(|e| e.title == t).unwrap().id.clone(); (f("Note"), f("Other")) };
        let ((na, oa), (nb, ob)) = (ids(&mut a), ids(&mut b));
        let (mut pa, mut pb) = (a.load_for_edit(&na, false).unwrap(), b.load_for_edit(&nb, false).unwrap());
        // the first save on the window's thread in both
        pa.blocks.last_mut().unwrap().text.push(" one", Default::default());
        pb.blocks.last_mut().unwrap().text.push(" one", Default::default());
        a.save_editor_naming_later(&na, &pa).unwrap();
        b.save_editor_naming_later(&nb, &pb).unwrap();
        // then a mention, a fold, more text: the window's save in a, a job in b
        let mention = |to: &str| {
            let mut k = crate::model::Block::text("见 ");
            k.text.push("\u{fffc}", crate::model::Marks { inline: Some(docxml::to_inline(crate::model::InlineKind::DocLink(crate::model::InlineDocLink { id: to.into(), title: "Other".into() }))), ..Default::default() });
            k
        };
        let edit = |p: &mut Document, to: &str| {
            p.blocks.push(mention(to));
            if let Some(h) = p.blocks.iter_mut().find(|k| k.text.text == "Fold") { h.folded = true; }
            p.blocks[1].text.push(" two", Default::default());
        };
        edit(&mut pa, &oa);
        edit(&mut pb, &ob);
        let (_, due_a) = a.save_editor_naming_later(&na, &pa).unwrap();
        let w = through(&mut b, &nb, pb.clone());
        let (mb, due) = b.save_done(w).unwrap().expect("written off the thread");
        assert!(due == due_a && !b.saving(&nb));
        let (fa, fb) = (crate::vfs::read_to_string(a.path(&na)).unwrap(), crate::vfs::read_to_string(b.path(&nb)).unwrap());
        assert!(fa == fb, "the same bytes as the window's save:\n{fa}\n---\n{fb}");
        assert!(fb.contains("kept  *as*   typed") && fb.starts_with("---\ntags: [a]"), "unchanged blocks and front matter as typed");
        assert!(fb.contains("Other.md"), "the mention written as a path");
        assert_eq!(mb.folds, a.index[&na].folds);
        assert!(!mb.folds.is_empty(), "the fold kept in its Meta");
        assert!(b.refresh_external(&nb).unwrap().is_none(), "its own write is no change made outside");
        assert_eq!(a.versions(&na).len(), b.versions(&nb).len(), "versions kept alike");
        // and the next one goes off the thread again
        assert!(b.save_job(&nb, || None).is_some());
    }

    /// A big Markdown page opened goes off the thread from its first save, once what its file reads
    /// as is known (`ReadsAs`): unchanged, its file is left alone as the window's save leaves it (a
    /// picture it carries inline opens as an asset, which only a change writes); changed, it is
    /// written as the window writes it, the text it replaces kept as a version (one read, not this
    /// library's own).
    #[test]
    fn a_big_markdown_pages_first_save_goes_off_the_thread() {
        let text = "# Head\n\n![](data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==)\n\nkept  *as*   typed\n";
        let (da, mut a) = lib("reads-a");
        let (db, mut b) = lib("reads-b");
        for d in [&da, &db] { crate::vfs::write(d.join("Note.md"), text).unwrap(); }
        let id = |s: &mut Store| s.list().into_iter().find(|e| e.title == "Note").unwrap().id;
        let (na, nb) = (id(&mut a), id(&mut b));
        let (mut pa, mut pb) = (a.load_for_edit(&na, false).unwrap(), b.load_for_edit(&nb, false).unwrap());
        assert!(b.save_job(&nb, || None).is_none(), "not known yet: the window's thread");
        b.reads_as_job(&nb, text, &pb).expect("a page of the library")();
        // unchanged
        a.save_editor_naming_later(&na, &pa).unwrap();
        let w = through(&mut b, &nb, pb.clone());
        b.save_done(w).unwrap().expect("taken off the thread");
        assert_eq!(crate::vfs::read_to_string(b.path(&nb)).unwrap(), text, "left alone");
        assert_eq!(crate::vfs::read_to_string(a.path(&na)).unwrap(), text, "as the window leaves it");
        assert!(b.written.borrow().get(&nb).is_none() && b.versions(&nb).is_empty());
        // changed
        pa.blocks.last_mut().unwrap().text.push(" more", Default::default());
        pb.blocks.last_mut().unwrap().text.push(" more", Default::default());
        a.save_editor_naming_later(&na, &pa).unwrap();
        let w = through(&mut b, &nb, pb.clone());
        b.save_done(w).unwrap().expect("written off the thread");
        let (fa, fb) = (crate::vfs::read_to_string(a.path(&na)).unwrap(), crate::vfs::read_to_string(b.path(&nb)).unwrap());
        assert!(fa == fb && fb.contains(".assets/") && fb.contains("kept  *as*   typed more"), "the same bytes as the window's save:\n{fa}\n---\n{fb}");
        assert_eq!(a.versions(&na).len(), b.versions(&nb).len(), "the text read kept alike");
        assert!(!b.versions(&nb).is_empty());
        // from now on its own: off the thread as before, with nothing left of what it read as
        assert!(b.reads_as.lock().unwrap().is_empty() && b.save_job(&nb, || None).is_some());
    }

    /// A big Markdown page's jobs after the first are written by the sections edited (`SaveJob::since`):
    /// typed in, then a block added, the file is what the window writes. A text changed meanwhile by
    /// the window's own save is written whole again.
    #[test]
    fn a_big_markdown_page_is_written_by_its_sections() {
        let text: String = (0..3000).map(|i| format!("## Part {i}\n\nkept  *as*   typed {i}\n\n* one\n* two\n\n")).collect();
        assert!(text.len() > NEAR_BYTES);
        let (da, mut a) = lib("near-a");
        let (db, mut b) = lib("near-b");
        for d in [&da, &db] { crate::vfs::write(d.join("Big.md"), &text).unwrap(); }
        let id = |s: &mut Store| s.list().into_iter().find(|e| e.title == "Big").unwrap().id;
        let (na, nb) = (id(&mut a), id(&mut b));
        let mut p = a.load_for_edit(&na, false).unwrap();
        b.load_for_edit(&nb, false).unwrap();
        p.blocks[1].text.push(" first", Default::default());
        a.save_editor_naming_later(&na, &p).unwrap();
        b.save_editor_naming_later(&nb, &p).unwrap();
        let same = |a: &Store, b: &Store| assert!(crate::vfs::read_to_string(a.path(&na)).unwrap() == crate::vfs::read_to_string(b.path(&nb)).unwrap(), "the same bytes as the window's save");
        let by_sections = || crate::markdown::PARTS_WRITTEN.with(|n| n.get());
        let save = |b: &mut Store, p: &Document, last: Option<(Near, Since)>| {
            let d = p.clone();
            let mut job = b.save_job(&nb, move || Some(d)).expect("off the thread");
            if let Some((n, s)) = last { job.since(n, s); }
            job.prepare();
            assert!(b.save_job_ready(&mut job));
            let mut w = job.run();
            let near = w.take_near();
            b.save_done(w).unwrap().expect("written");
            near.expect("a page to be cut")
        };
        p.blocks[5].text.push(" second", Default::default());
        a.save_editor_naming_later(&na, &p).unwrap();
        let near = save(&mut b, &p, None);
        same(&a, &b);
        assert_eq!(by_sections(), 0, "the first job writes it whole");
        let at = p.blocks.len() / 2;
        p.blocks[at].text.push(" third", Default::default());
        a.save_editor_naming_later(&na, &p).unwrap();
        let near = save(&mut b, &p, Some((near, Since::Blocks(vec![at]))));
        same(&a, &b);
        let was = p.clone();
        p.blocks.insert(at + 1, crate::model::Block::text("a line put in"));
        a.save_editor_naming_later(&na, &p).unwrap();
        let near = save(&mut b, &p, Some((near, Since::Page(was))));
        same(&a, &b);
        assert_eq!(by_sections(), 2, "both by their sections");
        // the window saves in between: what the last job left is no longer of the file
        p.blocks[1].text.push(" fourth", Default::default());
        a.save_editor_naming_later(&na, &p).unwrap();
        b.save_editor_naming_later(&nb, &p).unwrap();
        p.blocks[at].text.push(" fifth", Default::default());
        a.save_editor_naming_later(&na, &p).unwrap();
        save(&mut b, &p, Some((near, Since::Blocks(vec![at]))));
        same(&a, &b);
        assert!(by_sections() == 2 && crate::vfs::read_to_string(b.path(&nb)).unwrap().contains("fourth"), "whole again");
        assert_eq!(a.versions(&na).len(), b.versions(&nb).len(), "versions kept alike");
    }
}
