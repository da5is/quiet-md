//! What stands in for 版本历史 where a change could take text away (docs/design/obsidian-vault.md, 3.1):
//! the other side of a conflict is a conflict record, and a text about to be replaced a recovery copy
//! ([`Store::keep_copy`]), both in this computer's data and neither asking whether the library keeps a history.
//!
//! The shrink guard (F10): a page a program outside empties, or cuts down to a fraction of itself, is
//! most often one a sync service has half written. It isn't taken in: the editor keeps what it shows,
//! the text it had is copied aside, and the file is looked at again. One that stays that way is the
//! person's to decide on ([`Store::shrunk`], [`Store::settle_shrink`]). What was last seen of each page is kept
//! too ([`Store::remember_seen`]), so that one cut down while it was closed is noticed on opening.
use super::*;
use crate::disk::{Changed, Swapped, text_if_there, write_over};

/// A page of this many blocks or more that keeps less than a quarter of them is not taken in at once.
const MANY: usize = 20;
/// How long a file stays cut down before the person is asked: a sync service writing it is done by then.
pub const SHRUNK_WAIT: std::time::Duration = std::time::Duration::from_secs(3);
/// What was last seen of a page is kept up to this size; a bigger one is guarded while it is open only.
const SEEN_BYTES: usize = 4 << 20;
const SEEN_PAGES: usize = 2000;
/// Recovery copies go after this long.
const COPY_DAYS: u64 = 90;

/// The file of an open page was emptied or cut down outside, and is not taken in.
#[derive(Debug)]
pub struct Shrunk;
impl std::fmt::Display for Shrunk { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("文件在别处突然变空或少了大部分内容，为免丢失，没有载入也没有覆盖") } }
impl std::error::Error for Shrunk {}

/// A page's file held back ([`Shrunk`]).
#[derive(Clone, Debug)]
pub struct HeldBack {
    /// What the file holds.
    pub text: String,
    /// The recovery copy of what it held before.
    pub copy: PathBuf,
    since: web_time::Instant,
}
impl HeldBack {
    /// It has stayed that way: time to ask.
    pub fn stays(&self) -> bool { self.since.elapsed() >= SHRUNK_WAIT }
}

/// Whether `after` is what is left of `before` once most of it is gone: emptied, or fewer than a quarter of
/// many blocks.
pub(crate) fn shrinks(before: &str, after: &str, markdown: bool) -> bool {
    if before.trim().is_empty() || before == after { return false }
    if after.trim().is_empty() { return true }
    // (blocks are counted only of a shorter text)
    if after.len() >= before.len() { return false }
    let count = |t: &str| {
        let doc = if markdown { Some(crate::markdown::parse_file(t, "", None)) } else { docxml::parse(t).ok() };
        doc.map(|d| { let mut n = 0; d.for_each_block(|b| n += !(b.text.is_empty() && b.children.is_empty() && matches!(b.kind, crate::model::BlockKind::Text)) as usize); n })
    };
    let Some(had) = count(before).filter(|n| *n >= MANY) else { return false };
    count(after).is_some_and(|n| n * 4 < had)
}

impl Store {
    // ------------------------------------------------------------ recovery copies

    /// `text`, what page `id` held, as a recovery copy of its own: `<time>-<file name>`.
    pub(super) fn keep_copy(&self, id: &str, text: &str) -> Result<PathBuf> {
        let dir = self.copies_dir();
        crate::vfs::create_dir_all(&dir)?;
        let path = self.path(id);
        // (its end, with the extension: a name as long as a disk takes has no room for the time before it)
        let name: String = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut cut = name.len().saturating_sub(150);
        while !name.is_char_boundary(cut) { cut += 1; }
        let name = &name[cut..];
        let to = (crate::time::now_ms()..).map(|t| dir.join(format!("{t}-{name}"))).find(|p| p.fs_symlink_metadata().is_err()).expect("a free time");
        write_atomic(&to, text.as_bytes())?;
        Ok(to)
    }

    /// Recovery copies older than `COPY_DAYS` gone, and what was seen of the pages longest not seen.
    pub(super) fn prune_copies(&self) {
        let list = |dir: PathBuf| -> Vec<(u64, PathBuf)> { crate::vfs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs(), e.path()))).collect() };
        for (t, p) in list(self.copies_dir()) { if t + COPY_DAYS * 86_400 < now() { let _ = crate::vfs::remove_file(p); } }
        let mut seen = list(self.seen_dir());
        if seen.len() > SEEN_PAGES {
            seen.sort();
            for (_, p) in &seen[..seen.len() - SEEN_PAGES] { let _ = crate::vfs::remove_file(p); }
        }
    }

    // ------------------------------------------------------------ what was last seen

    fn seen_dir(&self) -> PathBuf { crate::app_dirs::kept_about(&self.top_dir).join("last-seen").join(&self.key) }

    /// Where what was last seen of page `id` is kept, for one the guard is for.
    pub(super) fn seen_file(&self, id: &str) -> Option<PathBuf> { (self.guarded(id) && safe_entry_id(id)).then(|| self.seen_dir().join(id)) }

    /// Page `id` as its file is now, read or written here: what the next opening compares it with.
    pub(super) fn remember_seen(&self, id: &str, text: &str) { if let Some(p) = self.seen_file(id) { note_seen(&p, text) } }

    /// What page `id` was when last seen here, when its file as it is now is only what is left of that. The app
    /// alone looks: a tool reads what it was asked to.
    fn cut_since_seen(&self, id: &str, disk: &str) -> Option<String> {
        if self.tools || self.accepted(id, disk) { return None }
        let was = crate::vfs::read_to_string(self.seen_file(id)?).ok()?;
        shrinks(&was, disk, self.is_markdown(id)).then_some(was)
    }

    // ------------------------------------------------------------ the shrink guard

    fn guarded(&self, id: &str) -> bool { self.kind(id) == DocKind::Doc && !self.is_read_only_file(id) }

    fn accepted(&self, id: &str, disk: &str) -> bool { self.shrunk_ok.borrow().get(id).is_some_and(|h| *h == text_hash(disk)) }

    /// `disk`, what page `id`'s file holds now, to go in place of `base`: an error, and `base` in a
    /// recovery copy, when most of it is gone ([`Shrunk`]) and nobody said that is right.
    pub(super) fn guard_shrink(&self, id: &str, base: &str, disk: &str) -> Result<()> {
        // (looked at every couple of seconds until it is settled)
        if self.shrunk.borrow().get(id).is_some_and(|h| h.text == disk) { return Err(Shrunk.into()) }
        if !self.guarded(id) || self.accepted(id, disk) || !shrinks(base, disk, self.is_markdown(id)) { self.not_shrunk(id); return Ok(()) }
        let mut held = self.shrunk.borrow_mut();
        match held.get_mut(id) {
            // Still being written: looked at from the start.
            Some(h) => if h.text != disk { h.text = disk.to_string(); h.since = web_time::Instant::now(); },
            None => { let copy = self.keep_copy(id, base)?; held.insert(id.to_string(), HeldBack { text: disk.to_string(), copy, since: web_time::Instant::now() }); }
        }
        Err(Shrunk.into())
    }

    /// Page `id`'s file is whole again: nothing to ask, and its copy only says what the file does.
    pub(super) fn not_shrunk(&self, id: &str) { if let Some(h) = self.shrunk.borrow_mut().remove(id) { let _ = crate::vfs::remove_file(h.copy); } }

    /// Page `id`'s file as held back now.
    pub fn shrunk(&self, id: &str) -> Option<HeldBack> { self.shrunk.borrow().get(id).cloned() }

    /// What page `id`'s file holds now was put there on purpose (a pick on a conflict's bar, 重新载入), however
    /// little is left: it is taken in.
    pub fn accept_file(&self, id: &str) { if let Ok(t) = self.read_doc_text(id) { self.shrunk_ok.borrow_mut().insert(id.to_string(), text_hash(&t)); self.shrunk.borrow_mut().remove(id); } }

    /// The person's answer on page `id`'s file held back, `doc` being what the editor shows. `use_file`: the file's
    /// text, returned for the editor; else what the editor shows, written to the file. The other
    /// side is a recovery copy either way, made first. An error (the file changed again meanwhile,
    /// or a copy couldn't be made) changes nothing.
    pub fn settle_shrink(&mut self, id: &str, doc: &Document, use_file: bool) -> Result<Option<Document>> {
        let _lock = self.begin_write()?;
        let held = self.shrunk(id).ok_or(Changed)?;
        let base = self.loaded.borrow().get(id).cloned().unwrap_or_default();
        let disk = self.read_doc_text(id)?;
        if disk != held.text { return Err(Changed.into()) }
        // What the editor shows, as its file was written: `base` itself, untouched.
        let mine = { let t = self.serialize_doc(id, doc, Some(&base)); if self.parse_doc(id, &base).is_ok_and(|b| self.serialize_doc(id, &b, Some(&base)) == t) { base.clone() } else { t } };
        if use_file {
            if mine != base { self.keep_copy(id, &mine)?; }
            let doc = self.parse_doc(id, &disk)?;
            self.shrunk_ok.borrow_mut().insert(id.to_string(), text_hash(&disk));
            self.remember_seen(id, &disk);
            self.loaded.borrow_mut().insert(id.to_string(), disk);
            self.written.borrow_mut().remove(id);
            self.shrunk.borrow_mut().remove(id);
            return Ok(Some(doc))
        }
        self.ensure_unlocked(id)?;
        if !disk.trim().is_empty() { self.keep_copy(id, &disk)?; }
        self.write_text_over(id, &mine, Some(&disk))?;
        self.shrunk.borrow_mut().remove(id);
        self.parsed.remove(id);
        self.note_file(id);
        self.reads_as_gone(id);
        self.loaded.borrow_mut().insert(id.to_string(), mine);
        self.written.borrow_mut().insert(id.to_string(), true);
        let t = now();
        if let Some(m) = self.index.get_mut(id) { m.modified = t; }
        self.save_index()?;
        Ok(None)
    }

    /// What an editor opening page `id` shows, its file holding `disk`: that, or, when the file was cut
    /// down since it was last seen, what it was then, the file held back as for an open page.
    pub(super) fn text_to_open(&self, id: &str, disk: String) -> String {
        match self.cut_since_seen(id, &disk) {
            // (not even a copy could be made: what was seen stays kept as it is, for the next time)
            Some(was) => if self.guard_shrink(id, &was, &disk).is_err_and(|e| e.is::<Shrunk>()) { was } else { disk },
            None => { self.remember_seen(id, &disk); disk }
        }
    }

    // ------------------------------------------------------------ conflicts

    /// Page `id`'s path in a conflict record: in the library, or a 本机文件's own.
    pub(super) fn record_path(&self, id: &str) -> String { self.index.get(id).map(|m| m.path.clone().unwrap_or_else(|| m.rel.clone())).unwrap_or_default() }

    /// `theirs`, a text `written` goes over, as a conflict record for the page's bar: at `regions`, or the
    /// whole file. Its file. Not kept, nothing may be written over it: an error.
    #[cfg_attr(target_family = "wasm", allow(unused_variables))]
    pub(super) fn keep_conflict(&self, id: &str, written: &[u8], theirs: &[u8], regions: &[crate::merge::Conflict], by: &str) -> Result<PathBuf> {
        keep_conflict_at(&self.key, &self.record_path(id), written, theirs, regions, by)
    }

    /// What page `id`'s file holds, to write over it: None when there is none, an error when it can't be told.
    pub(super) fn text_to_replace(&self, id: &str) -> Result<Option<String>> { text_if_there(&self.path(id)) }

    /// `text` over page `id`'s file, read as `was`: never over anything else (`disk::write_over`). What another
    /// program wrote at the very moment is a conflict record, told to the editor (`take_outside_merge`).
    pub(super) fn write_text_over(&self, id: &str, text: &str, was: Option<&str>) -> Result<()> {
        let path = self.doc_file(id)?;
        let batch = self.batch.lock.is_some();
        let done = write_over(&path, text.as_bytes(), was.map(str::as_bytes), !batch, if batch { Flush::Ordered } else { Flush::Full })?;
        if batch && let Some(dir) = path.parent() { let mut dirs = self.batch.dirs.borrow_mut(); if !dirs.iter().any(|d| d == dir) { dirs.push(dir.to_path_buf()); } }
        let by = self.outside_author(id);
        if keep_late(done, &self.key, &self.record_path(id), text, &by)? { self.outside.borrow_mut().insert(id.to_string(), OutsideMerge { doc: None, conflicts: 1, by }); }
        self.remember_seen(id, text);
        Ok(())
    }
}

/// `Store::remember_seen` at `path`: a cache, not synced to the disk.
pub(super) fn note_seen(path: &Path, text: &str) {
    if text.len() > SEEN_BYTES { let _ = crate::vfs::remove_file(path); return }
    if crate::vfs::read(path).is_ok_and(|b| b == text.as_bytes()) { return }
    if let Some(d) = path.parent() { let _ = crate::vfs::create_dir_all(d); }
    let _ = write_cache(path, text.as_bytes());
}

/// `Store::keep_conflict` for library `key`'s file `path`, on any thread.
pub(super) fn keep_conflict_at(key: &str, path: &str, written: &[u8], theirs: &[u8], regions: &[crate::merge::Conflict], by: &str) -> Result<PathBuf> {
    let mut c = crate::conflict_record::from_found(path, written, theirs, regions, by, crate::time::now_ms());
    c.outside = true;
    crate::conflict_record::save(&local_data_dir(), key, &c).map_err(|e| anyhow::anyhow!("无法保存另一个程序写入的内容，没有覆盖文件：{e}"))
}

/// What a write found it had replaced (`Swapped::late`) as a conflict record of the whole file; whether
/// there was any. The backup goes only once the record is there; without one it stays, and the error says where.
pub(super) fn keep_late(done: Swapped, key: &str, path: &str, written: &str, by: &str) -> Result<bool> {
    let Some(late) = done.late.as_deref().filter(|l| *l != written.as_bytes()) else { done.forget(); return Ok(false) };
    if let Err(e) = keep_conflict_at(key, path, written.as_bytes(), late, &[], by) {
        anyhow::bail!("{e}（{}）", done.backup.as_deref().map(|b| b.display().to_string()).unwrap_or_default())
    }
    done.forget();
    Ok(true)
}
