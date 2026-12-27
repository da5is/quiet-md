//! Where a change could take text away, with no earlier versions to go back to (docs/design/obsidian-vault.md, 3.1):
//! the other side of a conflict is a conflict record, and a text about to be replaced a recovery copy
//! (`crate::recovery`), both in this computer's data.
//!
//! The shrink guard (F10): a page a program outside empties, or cuts down to a fraction of itself, is
//! most often one a sync service has half written. It isn't taken in: the editor keeps what it shows,
//! the text it had is copied aside, and the file is looked at again. One that stays that way is the
//! person's to decide on ([`Store::shrunk`], [`Store::settle_shrink`]). What was last seen of each page is kept
//! too ([`Store::note_read`]), so that one cut down while it was closed is noticed on opening. A smaller loss,
//! or an older version a sync service put back, is taken in, with a copy of what it replaces
//! ([`Store::keep_replaced_text`]).
use super::*;
use crate::disk::{Changed, Swapped, text_if_there, write_over};

/// A page of this many blocks or more that keeps less than a quarter of them is not taken in at once.
const MANY: usize = 20;
/// How long a file stays cut down before the person is asked: a sync service writing it is done by then.
pub const SHRUNK_WAIT: std::time::Duration = std::time::Duration::from_secs(3);
/// What was last seen of a page is kept up to this size; a bigger one is guarded while it is open only.
const SEEN_BYTES: usize = 16 << 20;
const SEEN_PAGES: usize = 2000;
/// A line with no more than this many characters replaced in one place was reworded; with more, it lost some.
const REWORDED: usize = 40;
/// Changes made outside to an open page within this long of a copy of it are one run: another program saving as
/// someone types there. What little each takes away is not one more copy.
pub(super) const RUN: std::time::Duration = std::time::Duration::from_secs(5 * 60);
/// Little: no more lines than this lost, and no more characters.
const FEW_LINES: usize = 5;
const FEW_CHARS: usize = 200;
/// The recovery copies of a library take up to this much, the oldest going first; the newest few stay whatever their size.
const COPIES_BYTES: u64 = 256 << 20;
const COPIES_KEPT: usize = 50;
/// A backup beside no note is a write on its way until it is this old.
const LEFT_ALONE: std::time::Duration = std::time::Duration::from_secs(10 * 60);
/// When a page's text was last copied in this run.
pub(super) struct Run { pub at: web_time::Instant }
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

/// Whether `after` lost any of `before`: a line (`lines`; else a DocxXML page's block) that isn't in it, nor
/// reworded there. Written on, moved or with words changed, it lost nothing; cut off partway, it did.
pub(crate) fn loses(before: &str, after: &str, lines: bool) -> bool { loss(before, after, lines).0 > 0 }

/// What `after` lost of `before`, as [`loses`] says: how many lines (or blocks), and how many of their characters.
fn loss(before: &str, after: &str, lines: bool) -> (usize, usize) {
    let units = |t: &str| -> Option<Vec<String>> {
        if lines { return Some(t.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()) }
        let (d, mut out) = (docxml::parse(t).ok()?, vec![]);
        if !d.title.text.is_empty() { out.push(d.title.text.clone()); }
        d.for_each_block(|b| if !b.text.is_empty() { out.push(b.text.text.clone()) } else if !matches!(b.kind, crate::model::BlockKind::Text) { out.push(format!("{:?}", b.kind)) });
        Some(out)
    };
    let (Some(had), Some(has)) = (units(before), units(after)) else { return (usize::MAX, usize::MAX) };
    let mut left: HashMap<&str, usize> = HashMap::new();
    for u in &has { *left.entry(u).or_default() += 1; }
    let gone: Vec<&str> = had.iter().map(String::as_str).filter(|u| match left.get_mut(u) { Some(n) if *n > 0 => { *n -= 1; false } _ => true }).collect();
    // What is new, in order (the last of each repeated line).
    let mut new: Vec<&str> = has.iter().rev().map(String::as_str).filter(|u| match left.get_mut(u) { Some(n) if *n > 0 => { *n -= 1; true } _ => false }).collect();
    new.reverse();
    // What of `g` isn't in `n`, in one place: how much, and whether that is `g` reworded.
    let against = |g: &str, n: &str| {
        let start = g.chars().zip(n.chars()).take_while(|(a, b)| a == b).count();
        let (g_len, n_len) = (g.chars().count(), n.chars().count());
        let end = g.chars().rev().zip(n.chars().rev()).take(g_len.min(n_len) - start).take_while(|(a, b)| a == b).count();
        let went = g_len - start - end;
        (went, went * 2 <= g_len && went <= REWORDED && !(n_len < g_len && start == n_len))
    };
    // each of those gone reworded as one of the new, in the same order
    let mut rest = new.iter();
    if gone.iter().all(|g| rest.any(|n| against(g, n).1)) { return (0, 0) }
    if gone.len() * new.len() > 4096 { return (gone.len(), usize::MAX) }
    let chars = gone.iter().map(|g| new.iter().map(|n| against(g, n).0).min().unwrap_or(usize::MAX).min(g.chars().count())).sum();
    (gone.len(), chars)
}

impl Store {
    // ------------------------------------------------------------ recovery copies

    /// `text`, what page `id` held, as a recovery copy of its own.
    pub(super) fn keep_copy(&self, id: &str, text: &str) -> Result<PathBuf> { crate::recovery::keep(&self.copies_dir(), &self.copy_name(id), text.as_bytes()) }

    pub(super) fn copy_name(&self, id: &str) -> String { self.path(id).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }

    /// `was`, page `id`'s text as last read or written here, about to be replaced by `now`, which came from
    /// outside (or goes over what did): a recovery copy first when `now` has lost any of it, or when it is
    /// this library's own last save (`own`), which a sync service putting an older version back
    /// replaces, the same length or longer. An error: no copy, so nothing may replace it.
    ///
    /// A page open here and typed in elsewhere changes every couple of seconds: of such a run the copy made first has
    /// the text there was, and what little goes in the next minutes ([`RUN`]) is no copy of its own.
    pub(super) fn keep_replaced_text(&self, id: &str, was: &str, now: &str, own: bool) -> Result<()> {
        if was == now || was.trim().is_empty() || self.is_read_only_file(id) || self.kind(id) == DocKind::Table { return Ok(()) }
        let (lines, chars) = loss(was, now, self.is_markdown(id) || self.kind(id) == DocKind::Board);
        if lines == 0 && !own { return Ok(()) }
        // (a tool's every run is its own)
        let running = !self.tools && self.runs.borrow().get(id).is_some_and(|r| r.at.elapsed() < RUN);
        if running && !own && lines <= FEW_LINES && chars <= FEW_CHARS { return Ok(()) }
        let (copy, new) = crate::recovery::keep_once(&self.copies_dir(), &self.copy_name(id), was.as_bytes())?;
        if new { crate::recovery::trim(&self.copies_dir(), COPIES_BYTES, COPIES_KEPT); }
        if !self.tools { self.runs.borrow_mut().insert(id.to_string(), Run { at: web_time::Instant::now() }); }
        // Told of (a window tells of each once; a tool of the one there is). Where nothing was lost the last save here was
        // replaced all the same, perhaps by an older version: of that once a run, or two programs taking turns would never stop telling.
        if if lines > 0 { new || self.tools } else { new && !running } { self.tell(id, copy); }
        Ok(())
    }

    pub(super) fn tell(&self, id: &str, copy: PathBuf) {
        let mut aside = self.aside.borrow_mut();
        let list = aside.entry(id.to_string()).or_default();
        if !list.contains(&copy) { list.push(copy); }
    }

    /// The recovery copies made of page `id`'s text that nothing told of yet (its file lost some of it, or an older
    /// version took its place), oldest first, for the window to tell of. Once each.
    pub fn take_copies(&self, id: &str) -> Vec<PathBuf> { self.aside.borrow_mut().remove(id).unwrap_or_default() }

    fn untold(&self) -> PathBuf { self.recovery_dir().join("untold.json") }

    /// The app is going: the copies nothing told of are told of when the library is opened next.
    pub fn tell_later(&self) {
        let mut all = reread::<Vec<PathBuf>>(&self.untold()).unwrap_or_default();
        let new: Vec<PathBuf> = self.aside.borrow_mut().drain().flat_map(|(_, c)| c).collect();
        if new.is_empty() { return }
        all.extend(new);
        if let Some(d) = self.untold().parent() { let _ = crate::vfs::create_dir_all(d); }
        if let Ok(b) = serde_json::to_vec(&all) { let _ = write_atomic(&self.untold(), &b); }
    }

    /// What `tell_later` left.
    pub(super) fn tell_now(&mut self) {
        let Some(all) = reread::<Vec<PathBuf>>(&self.untold()) else { return };
        if crate::vfs::remove_file(self.untold()).is_err() { return }
        self.warnings.extend(all.iter().filter(|c| c.fs_is_file()).map(|c| format!("之前的内容有一份副本在 {}", c.display())));
    }

    /// `save_editor` of a page about to be let go of (the app quits, its window closes): None when it can't be written
    /// and is a recovery copy instead. An error when it can be neither: it must not be let go of.
    pub fn save_or_keep(&mut self, id: &str, doc: &Document) -> Result<Option<Meta>> {
        match self.save_editor(id, doc) {
            Ok(m) => Ok(Some(m)),
            Err(_) => self.keep_unsaved(id, doc).map(|_| None),
        }
    }

    /// The folders that hold texts of this library's pages kept for the person (recovery copies, conflict records): what
    /// they show is in use (`unused_assets_at`'s `outside`).
    pub fn kept_texts(&self) -> Vec<PathBuf> { [self.copies_dir(), crate::conflict_record::dir(&crate::app_dirs::local_data_dir(), &self.key)].into_iter().filter(|d| d.fs_is_dir()).collect() }

    /// Where this library's recovery copies are.
    pub fn copies_folder(&self) -> PathBuf { self.copies_dir() }

    /// What a save that never finished left beside a note (`recovery::leftover`: the text it replaced, not
    /// compared yet; or the one it was writing), each path in the library: a recovery copy, unless the
    /// note holds the same, and then gone. Under the write lock: no save here is on its way. (Sync's writes
    /// take no lock: beside no note, one is left alone while it is new.)
    pub(super) fn take_leftovers(&mut self, found: &[String]) {
        for rel in found {
            let (p, Some(of)) = (self.abs(rel), crate::recovery::leftover(base_name(rel))) else { continue };
            if crate::vfs::is_dataless(&p) { continue }
            let on_its_way = || crate::vfs::metadata(&p).ok().and_then(|m| web_time::SystemTime::now().duration_since(m.modified().ok()?).ok()).is_none_or(|age| age < LEFT_ALONE);
            if p.with_file_name(of).fs_symlink_metadata().is_err() && on_its_way() { continue }
            let Ok(had) = crate::vfs::read(&p) else { continue };
            if !had.is_empty() && !crate::vfs::read(p.with_file_name(of)).is_ok_and(|now| now == had) {
                match crate::recovery::keep_once(&self.copies_dir(), of, &had) {
                    Ok((copy, _)) => self.warnings.push(format!("上次保存时留下的内容，副本在 {}", copy.display())),
                    Err(_) => continue,
                }
            }
            let _ = crate::vfs::remove_file(&p);
        }
    }

    /// Recovery copies older than `COPY_DAYS` gone, the oldest of too many, and what was seen of the pages longest not seen.
    pub(super) fn prune_copies(&self) {
        let list = |dir: PathBuf| -> Vec<(u64, PathBuf)> { crate::vfs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs(), e.path()))).collect() };
        for (t, p) in list(self.copies_dir()) { if t + COPY_DAYS * 86_400 < now() { let _ = crate::vfs::remove_file(p); } }
        crate::recovery::trim(&self.copies_dir(), COPIES_BYTES, COPIES_KEPT);
        let mut seen = list(self.seen_dir());
        seen.retain(|(_, p)| p.extension().is_none());
        if seen.len() > SEEN_PAGES {
            seen.sort();
            for (_, p) in &seen[..seen.len() - SEEN_PAGES] { let _ = crate::vfs::remove_file(p); let _ = crate::vfs::remove_file(own_mark(p)); }
        }
    }

    // ------------------------------------------------------------ what was last seen

    fn seen_dir(&self) -> PathBuf { crate::app_dirs::kept_about(&self.top_dir).join("last-seen").join(&self.key) }

    /// Where what was last seen of page `id` is kept: one the guard is for, or a 画板 (a 数据表's: `table_seen`).
    pub(super) fn seen_file(&self, id: &str) -> Option<PathBuf> { ((self.guarded(id) || self.kind(id) == DocKind::Board) && safe_entry_id(id)).then(|| self.seen_dir().join(id)) }

    /// Page `id` as its file is now, read here: what the next opening compares it with. The app alone keeps it:
    /// a tool that reads a page cut short leaves what the app last saw of it.
    pub(super) fn note_read(&self, id: &str, text: &str) { if !self.tools && let Some(p) = self.seen_file(id) { note_seen(&p, text.as_bytes(), false) } }

    /// Page `id` as last seen here, and whether that is as this library wrote it.
    fn last_seen(&self, id: &str) -> Option<(String, bool)> {
        let p = self.seen_file(id)?;
        Some((crate::vfs::read_to_string(&p).ok()?, own_mark(&p).fs_exists()))
    }

    /// Whether `text` is page `id`'s file as this library last saved it, in this run or an earlier one.
    pub(super) fn own_save(&self, id: &str, text: &str) -> bool { self.wrote_last(id, text) || self.last_seen(id).is_some_and(|(t, own)| own && t == text) }

    /// `text` goes over page `id`'s file, read as `was`: when that isn't what was last seen of it (it changed
    /// while nothing here had it open), what was is kept first, as `keep_replaced_text` would have.
    pub(super) fn keep_unseen(&self, id: &str, was: Option<&str>, text: &str) -> Result<()> {
        match self.last_seen(id) { Some((seen, own)) if was != Some(seen.as_str()) => self.keep_replaced_text(id, &seen, text, own), _ => Ok(()) }
    }

    /// Page `id`'s file as just written here.
    pub(super) fn wrote(&self, id: &str, text: &str) { if let Some(p) = self.seen_file(id) { note_seen(&p, text.as_bytes(), true) } }

    /// `wrote`, of a page that may never have been opened (a link in it follows a move).
    pub(super) fn rewrote(&self, id: &str, text: &str) { if self.seen_file(id).is_some_and(|p| p.fs_exists()) { self.wrote(id, text) } }

    /// What was last seen of page `old` goes by its new id.
    pub(super) fn carry_seen(&self, old: &str, new: &str) {
        if !safe_entry_id(old) || !safe_entry_id(new) { return }
        let (a, b) = (self.seen_dir().join(old), self.seen_dir().join(new));
        if crate::vfs::rename(&a, &b).is_ok() { let _ = crate::vfs::rename(own_mark(&a), own_mark(&b)); }
    }

    /// `text` is what page `id`'s editor goes on from. A text accepted however little is left of it (`accepted`)
    /// was accepted over what there was then: of any other, the guard asks again.
    pub(super) fn set_loaded(&self, id: &str, text: String) {
        self.follow_edits(id, &text, false);
        if !self.accepted(id, &text) { self.shrunk_ok.borrow_mut().remove(id); }
        self.loaded.borrow_mut().insert(id.to_string(), text);
    }

    // ------------------------------------------------------------ 数据表 files

    /// A 数据表 is written as it is edited, past any save here: its file as it is left (closed, another page
    /// opened) is this library's last save of it.
    pub fn table_left(&self, id: &str) { let _ = self.table_seen(id, true); }

    /// 数据表 `id` is about to be shown: when its file isn't as it was left here (a sync service put another in its
    /// place), what it was is a recovery copy first. An error: it couldn't be, and what was seen stays as it was.
    pub fn table_opened(&self, id: &str) -> Result<()> { self.table_seen(id, false) }

    fn table_seen(&self, id: &str, own: bool) -> Result<()> {
        if self.tools || self.kind(id) != DocKind::Table || !safe_entry_id(id) { return Ok(()) }
        let (path, seen) = (self.path(id), self.seen_dir().join(id));
        // Neither has changed since they were last found the same: nothing to read.
        if self.tables_seen.borrow().get(id).is_some_and(|s| meta::still(&path, &Some(s.clone()))) { return Ok(()) }
        let at = meta::seen_now(&path);
        if crate::vfs::metadata(&path)?.len() > SEEN_BYTES as u64 { let _ = crate::vfs::remove_file(&seen); return Ok(()) }
        let now = crate::vfs::read(&path)?;
        let was = crate::vfs::read(&seen).ok();
        if was.as_ref() != Some(&now) {
            if !own && own_mark(&seen).fs_exists() && let Some(was) = &was {
                let (copy, new) = crate::recovery::keep_once(&self.copies_dir(), &self.copy_name(id), was)?;
                if new { self.tell(id, copy); }
            }
            note_seen(&seen, &now, own);
        } else { seen_today(&seen) }
        if let Some(at) = at { self.tables_seen.borrow_mut().insert(id.to_string(), at); }
        Ok(())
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
    pub fn accept_file(&self, id: &str) { if let Ok(t) = self.read_doc_text(id) { self.accept_text(id, &t) } }

    /// `accept_file` of `text`, put there just now: not of whatever came after it.
    pub fn accept_text(&self, id: &str, text: &str) { self.shrunk_ok.borrow_mut().insert(id.to_string(), text_hash(text)); self.shrunk.borrow_mut().remove(id); }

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
        let (t, copies) = self.serialize_with_copies(id, doc, Some(&base));
        let (mine, copies) = if self.parse_doc(id, &base).is_ok_and(|b| self.serialize_doc(id, &b, Some(&base)) == t) { (base.clone(), vec![]) } else { (t, copies) };
        if use_file {
            if mine != base { self.keep_copy(id, &mine)?; }
            let doc = self.parse_doc(id, &disk)?;
            self.shrunk_ok.borrow_mut().insert(id.to_string(), text_hash(&disk));
            self.note_read(id, &disk);
            self.set_loaded(id, disk);
            self.written.borrow_mut().remove(id);
            self.shrunk.borrow_mut().remove(id);
            return Ok(Some(doc))
        }
        self.ensure_unlocked(id)?;
        if !disk.trim().is_empty() { self.keep_copy(id, &disk)?; }
        // Pasted since, a picture goes in with the text that shows it.
        self.copy_files(id, &copies)?;
        self.write_text_over(id, &mine, Some(&disk))?;
        self.shrunk.borrow_mut().remove(id);
        self.parsed.remove(id);
        self.note_file(id);
        self.reads_as_gone(id);
        self.set_loaded(id, mine);
        self.written.borrow_mut().insert(id.to_string(), true);
        let t = now();
        if let Some(m) = self.index.get_mut(id) { m.modified = t; }
        self.save_index()?;
        Ok(None)
    }

    /// What an editor opening page `id` shows, its file holding `disk`: that, or, when the file was cut
    /// down since it was last seen, what it was then, the file held back as for an open page. A file that lost
    /// less, or that was put back over the last save here, is shown, what was seen in a recovery copy.
    pub(super) fn text_to_open(&self, id: &str, disk: String) -> String {
        // (a tool reads what it was asked to)
        if self.tools { return disk }
        if let Some((was, own)) = self.last_seen(id) {
            match self.guard_shrink(id, &was, &disk) {
                Err(e) if e.is::<Shrunk>() => return was,
                // (not even a copy could be made: what was seen stays kept as it is, for the next time)
                r => if r.and_then(|_| self.keep_replaced_text(id, &was, &disk, own)).is_err() { return disk },
            }
        }
        self.note_read(id, &disk);
        disk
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

    /// `write_file` over the file at `path`, read as `was` (`disk::write_over`).
    pub(super) fn write_file_over(&self, path: &Path, bytes: &[u8], was: Option<&[u8]>) -> Result<Swapped> {
        let batch = self.batch.lock.is_some();
        let done = write_over(path, bytes, was, !batch, if batch { Flush::Ordered } else { Flush::Full })?;
        if batch && let Some(dir) = path.parent() { let mut dirs = self.batch.dirs.borrow_mut(); if !dirs.iter().any(|d| d == dir) { dirs.push(dir.to_path_buf()); } }
        Ok(done)
    }

    /// `text` over page `id`'s file, read as `was`: never over anything else (`disk::write_over`). What another
    /// program wrote at the very moment is a conflict record, told to the editor (`take_outside_merge`).
    pub(super) fn write_text_over(&self, id: &str, text: &str, was: Option<&str>) -> Result<()> {
        self.keep_unseen(id, was, text)?;
        // Taken out by a tool, text goes with no one watching, and no undo to bring it back.
        if self.tools && let Some(was) = was { self.keep_replaced_text(id, was, text, false)?; }
        let done = self.write_file_over(&self.doc_file(id)?, text.as_bytes(), was.map(str::as_bytes))?;
        let by = self.outside_author(id);
        if keep_late(done, &self.key, &self.record_path(id), text, &by)? { self.outside.borrow_mut().insert(id.to_string(), OutsideMerge { doc: None, conflicts: 1, by }); }
        self.wrote(id, text);
        Ok(())
    }

    /// What is recorded of conflicts on files that moved follows them (`moved`: a path of this library to where it
    /// is now, in the library whose key is `key`), so a page's bars go with it. One whose page took the other
    /// format can't be put to it: its text is a recovery copy instead.
    pub(super) fn records_follow(&self, key: &str, moved: &dyn Fn(&str) -> Option<String>) {
        let data = crate::app_dirs::local_data_dir();
        // (all read before any is written: two pages may have changed places)
        let found: Vec<_> = crate::conflict_record::read_all(&data, &self.key).into_iter().filter_map(|(f, c)| { let to = moved(&c.path)?; (to != c.path).then_some((f, c, to)) }).collect();
        for (file, mut c, to) in found {
            use crate::merge_file::Kind;
            let done = if Kind::of_name(&c.path) != Kind::of_name(&to) { crate::recovery::keep_once(&self.copies_dir(), base_name(&c.path), &c.theirs).is_ok() }
                else { c.path = to; crate::conflict_record::save(&data, key, &c).is_ok() };
            if done { let _ = crate::vfs::remove_file(&file); if let Some(d) = file.parent() { let _ = crate::vfs::remove_dir(d); } }
        }
    }
}

/// Where a path of the library is after `moves` (from, to: a page's or a folder's, and what is in it).
pub(super) fn after_moves(moves: &[(String, String)]) -> impl Fn(&str) -> Option<String> + '_ {
    move |p| moves.iter().find_map(|(a, b)| {
        let (a, b) = (a.trim_end_matches('/'), b.trim_end_matches('/'));
        if p == a { return Some(b.to_string()) }
        p.strip_prefix(a)?.strip_prefix('/').map(|rest| format!("{b}/{rest}"))
    })
}

/// Beside what was last seen of a page: that is as this library wrote it.
fn own_mark(seen: &Path) -> PathBuf { seen.with_extension("own") }

/// `text` as what was last seen at `path`, `own` when written here: a cache, not synced to the disk. The same
/// text read again is still the save it was.
pub(super) fn note_seen(path: &Path, text: &[u8], own: bool) {
    let mark = own_mark(path);
    if text.len() > SEEN_BYTES { let _ = crate::vfs::remove_file(path); let _ = crate::vfs::remove_file(mark); return }
    if !crate::vfs::read(path).is_ok_and(|b| b == text) {
        if let Some(d) = path.parent() { let _ = crate::vfs::create_dir_all(d); }
        if write_cache(path, text).is_err() { return }
        if !own { let _ = crate::vfs::remove_file(&mark); }
    } else { seen_today(path) }
    if own && !mark.fs_exists() { let _ = crate::vfs::write(&mark, b""); }
}

/// What was last seen at `path` was seen again as it is: dated so (once a day is enough), or a page opened every day
/// and never changed would be the first to go (`prune_copies`).
fn seen_today(path: &Path) {
    let old = crate::vfs::metadata(path).ok().and_then(|m| web_time::SystemTime::now().duration_since(m.modified().ok()?).ok()).is_some_and(|age| age.as_secs() > 86_400);
    if old { let _ = crate::vfs::set_modified(path, now()); }
}

/// `Store::keep_conflict` for library `key`'s file `path`, on any thread.
pub(super) fn keep_conflict_at(key: &str, path: &str, written: &[u8], theirs: &[u8], regions: &[crate::merge::Conflict], by: &str) -> Result<PathBuf> {
    let mut c = crate::conflict_record::from_found(path, written, theirs, regions, by, crate::time::now_ms());
    c.outside = true;
    crate::conflict_record::save(&crate::app_dirs::local_data_dir(), key, &c).map_err(|e| anyhow::anyhow!("无法保存另一个程序写入的内容，没有覆盖文件：{e}"))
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
