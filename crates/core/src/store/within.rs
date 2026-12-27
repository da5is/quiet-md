//! Saving a page from an editor that has only one section or list item of it (`editor::scope`;
//! docs/design/obsidian-vault.md, 5.2): the scope is looked for in the file as it is now, its blocks are put there, only what
//! changed in it is written (`markdown::write_narrow`), and a text that would change a byte outside it is not. The page
//! written is the file's own with the scopes in it, not the editor's: what that has of the rest never matters.

use super::*;
use crate::sections::filed::Scope;
use crate::merge::{Conflict, Merge, merge3};
use crate::model::Block;
use crate::sections::{Found, Part, Place};

/// The save going on: what is written is only the lines that changed.
#[derive(Default)]
pub(super) struct Saving { /** `serialize_with_copies` of what is about to be written, looked at already. */ ready: Option<(String, Vec<(PathBuf, String)>)>, /** What is written is a lint of it, or one undone. */ relined: bool }

/// Why a scope is not saved. What was typed stays in its editor.
#[derive(Clone, Debug, PartialEq)]
pub enum NotWithin {
    /// The file no longer has it, or has several that may be it.
    Lost(Found),
    /// Its text could not be written without changing other lines of the file.
    Reaches,
    /// A `%%` in it would make a comment with one outside it, or show what one hid.
    Comment,
}
impl std::fmt::Display for NotWithin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NotWithin::Lost(Found::NotUnique) => "笔记里有几处可能是这一段，没有写入",
            NotWithin::Lost(_) => "这一段已不在它的笔记里，没有写入",
            NotWithin::Reaches => "写入会改动这一段以外的内容，没有写入",
            NotWithin::Comment => "这里的 %% 会和这一段以外的 %% 连成注释，没有写入",
        })
    }
}
impl std::error::Error for NotWithin {}

/// What `save_scopes` did.
pub struct Saved {
    /// The page's row. None: nothing was written, as every scope was refused.
    pub meta: Option<Meta>,
    /// Of each scope, why it is not in the file, and what the file it was read from had of it (None: not to be told).
    pub not: Vec<Option<(NotWithin, Option<Vec<Block>>)>>,
    /// Of each, what it is in the file where that has more than was asked, from a change made outside in it.
    pub merged: Vec<Option<Vec<Block>>>,
}

/// The page saved to: its file's text and what that reads as, what it was read as before where that is another, and the two with what a view of all of it has more.
struct Page<'a> { id: &'a str, disk: &'a str, there: &'a Document, was: Option<&'a Document>, tab: Option<&'a (Document, Vec<Conflict>)> }

/// The file's page with scopes in it.
struct Laid { doc: Document, regions: Vec<Conflict>, merged: Vec<Option<Vec<Block>>> }

impl Store {
    /// The scopes `of` of page `id` in its file, each on its own: one that is not there any more, or can't be written without
    /// changing something else, is left out, and the others are saved. Changed outside meanwhile, a scope is
    /// merged with what the file has of it now, as a page is in any save.
    ///
    /// `whole`: the page as a view of all of it has it, which may have more that is not saved yet. That is left to its own
    /// save, but where the file changed outside it is merged and saved too, so that the view can take the merge.
    pub fn save_scopes(&mut self, id: &str, of: &[Scope], whole: Option<&Document>) -> Result<Saved> {
        let _lock = self.begin_write()?;
        self.ensure_unlocked(id)?;
        let mut tries = 0;
        loop {
            *self.within.borrow_mut() = Some(Saving::default());
            let r = self.save_scopes_once(id, of, whole);
            *self.within.borrow_mut() = None;
            match r {
                Err(e) if e.is::<crate::disk::Changed>() && tries < 4 => tries += 1,
                r => return r,
            }
        }
    }

    fn save_scopes_once(&mut self, id: &str, of: &[Scope], whole: Option<&Document>) -> Result<Saved> {
        let disk = self.read_doc_text(id)?;
        let base = self.loaded.borrow().get(id).cloned();
        let outside = base.as_ref().is_some_and(|b| *b != disk);
        // Cut down, the file would take from the merge all it lost: neither is touched until that is settled.
        match &base { Some(b) if outside => self.guard_shrink(id, b, &disk)?, _ => self.not_shrunk(id) }
        let there = self.parse_doc(id, &disk)?;
        // What each was read from; without a text the page was read from nothing says the file is that still.
        let was = match &base { Some(b) if outside => Some(self.parse_doc(id, b)?), _ => None };
        let from = |s: &Scope, d: &Document| s.filed.place(d).ok().and_then(|p| Some(p.blocks(d)?.to_vec()));
        let had = |s: &Scope| s.base.clone().or_else(|| from(s, was.as_ref().unwrap_or(&there)));
        let mut not: Vec<Option<NotWithin>> = of.iter().map(|s| match s.filed.place(&there) {
            Err(e) => Some(NotWithin::Lost(e)),
            // Nothing says what it was read from but the editor itself.
            Ok(_) if base.is_none() && from(s, &there).is_none_or(|b| !alike(&b, &s.filed.was)) => Some(NotWithin::Lost(Found::NotUnique)),
            Ok(_) => None,
        }).collect();
        let done = |meta, not: Vec<Option<NotWithin>>, merged: Vec<Option<Vec<Block>>>| Saved { meta, merged, not: not.into_iter().zip(of).map(|(n, s)| n.map(|n| (n, had(s)))).collect() };
        // What a view of the whole page has more than the scopes, merged with the file: they go into that.
        let tab = whole.filter(|_| outside).zip(was.as_ref()).and_then(|(whole, was)| merged_with(whole, &there, was, of));
        let laid = loop {
            // One in another goes with it: the two are one page's.
            let places: Vec<Option<Place>> = of.iter().zip(&not).map(|(s, n)| if n.is_none() { Some(span(s, &s.filed.place(&there).ok()?)) } else { None }).collect();
            // Two of what is not in the page of the others, or one and one of theirs, are two texts of one place: one at a time.
            let over = |a: usize, b: usize| places[a].as_ref().zip(places[b].as_ref()).is_some_and(|(p, q)| starts_in(p, q) || starts_in(q, p));
            if let Some(i) = (0..of.len()).find(|&i| of[i].base.is_some() && (0..of.len()).any(|j| j != i && over(i, j) && (of[j].base.is_none() || j < i))) { not[i] = Some(NotWithin::Reaches); continue }
            let tops: Vec<usize> = (0..of.len()).filter(|&i| places[i].as_ref().is_some_and(|p| !places.iter().enumerate().any(|(j, o)| j != i && o.as_ref().is_some_and(|o| starts_in(o, p) && (!starts_in(p, o) || j < i))))).collect();
            if tops.is_empty() { return Ok(done(None, not, vec![])) }
            let inner: Vec<usize> = (0..of.len()).filter(|i| not[*i].is_none() && !tops.contains(i)).collect();
            let page = Page { id, disk: &disk, there: &there, was: was.as_ref(), tab: tab.as_ref() };
            match self.lay(&page, of, &tops, &inner) {
                Ok(l) => break l,
                Err((Some(i), e)) => not[i] = Some(e),
                // Together they can't be written: as many as can.
                Err((None, _)) => {
                    let mut good = vec![];
                    for &i in &tops { good.push(i); if let Err((_, e)) = self.lay(&page, of, &good, &inner) { good.pop(); not[i] = Some(e); } }
                }
            }
        };
        let by = if outside || !laid.regions.is_empty() { self.outside_author(id) } else { String::new() };
        // What the file lost, or what was saved here last, is in a recovery copy.
        if let Some(b) = base.as_ref().filter(|_| outside) { self.keep_replaced_text(id, b, &disk, self.own_save(id, b))?; }
        // (what a view of the whole page has that a scope takes the place of is in no file and no other view)
        if let Some((t, _)) = tab.as_ref().filter(|(_, f)| laid.regions.len() > f.len()) { let text = self.serialize_doc(id, t, Some(&disk)); self.keep_copy(id, &text)?; }
        let kept = if laid.regions.is_empty() || cfg!(target_family = "wasm") { None } else {
            let written = self.within.borrow().as_ref().and_then(|w| Some(w.ready.as_ref()?.0.clone())).unwrap_or_default();
            Some(self.keep_conflict(id, written.as_bytes(), disk.as_bytes(), &laid.regions, &by)?)
        };
        #[cfg(test)]
        if let Some(f) = crate::disk::AFTER_LOOK.with(|h| h.borrow_mut().take()) { f(&self.path(id)) }
        self.follow_edits(id, &disk, false);
        self.loaded.borrow_mut().insert(id.to_string(), disk.clone());
        let written = outside.then(|| self.written.borrow_mut().insert(id.to_string(), false));
        match self.write_doc_against(id, &laid.doc, Some(disk.clone()), true) {
            Ok(m) => {
                if outside || !laid.regions.is_empty() {
                    let late = self.outside.borrow().get(id).map_or(0, |m| m.conflicts);
                    self.outside.borrow_mut().insert(id.to_string(), OutsideMerge { doc: outside.then_some(laid.doc), conflicts: laid.regions.len() + late, by });
                }
                Ok(done(Some(m), not, laid.merged))
            }
            Err(e) => {
                // A retry still has to merge against what the page was read from.
                match &base { Some(b) => self.loaded.borrow_mut().insert(id.to_string(), b.clone()), None => self.loaded.borrow_mut().remove(id) };
                if let Some(w) = written { match w { Some(w) => self.written.borrow_mut().insert(id.to_string(), w), None => self.written.borrow_mut().remove(id) }; }
                // (as in `merge_outside`)
                if let Some(k) = kept {
                    if self.read_doc_text(id).is_ok_and(|now| now == disk) { let _ = crate::vfs::remove_file(k); }
                    else { self.outside.borrow_mut().entry(id.to_string()).or_insert(OutsideMerge { doc: None, conflicts: 0, by }).conflicts += laid.regions.len(); }
                }
                Err(e)
            }
        }
    }

    /// The scopes `which` of `of`, none in another, in the file's page, with those of `inner` that are in them. Err: the one that
    /// can't be, or None where it is not to be told which. What would be written is left in `Saving::ready`.
    fn lay(&self, page: &Page, of: &[Scope], which: &[usize], inner: &[usize]) -> std::result::Result<Laid, (Option<usize>, NotWithin)> {
        let &Page { id, disk, there, was, tab } = page;
        let (tab, found) = tab.map_or((None, vec![]), |t| (Some(&t.0), t.1.clone()));
        let onto = tab.unwrap_or(there);
        let alone = (which.len() == 1).then(|| which[0]);
        let mut at: Vec<(usize, Place)> = vec![];
        for &i in which { at.push((i, all_of(there, of, i, inner).map_err(|(i, e)| (Some(i), e))?.0)); }
        let places: Vec<_> = at.iter().map(|(i, p)| (&p.up[..], p.from..p.to, of[*i].filed.key.part != Part::Item)).collect();
        let mut lines = crate::markdown::lines_of_all(disk, there, &places).ok_or((alone, NotWithin::Reaches))?;
        if tab.is_some() { for (i, p) in &mut at { *p = all_of(onto, of, *i, inner).map_err(|(i, e)| (Some(i), e))?.0; } }
        // As a lint of one has its lines, or as they were before that: over the file with those in place of its own. Not where the file is another by now.
        let mut over = None;
        if was.is_none() && at.iter().any(|(i, _)| of[*i].spelled.is_some()) {
            let own: Vec<_> = at.iter().map(|(i, _)| of[*i].filed.place(there).ok()).collect();
            let mut raw: Vec<&str> = disk.split_inclusive('\n').collect();
            let mut by: Vec<usize> = (0..at.len()).filter(|&k| own[k].as_ref() == Some(&at[k].1)).collect();
            by.sort_by_key(|&k| std::cmp::Reverse(lines[k].0));
            for k in by { if let Some(t) = &of[at[k].0].spelled { raw.splice((lines[k].0 as usize - 1).min(raw.len())..(lines[k].1 as usize).min(raw.len()), [t.as_str()]); } }
            over = Some(raw.concat());
        }
        // (the view of all of it may have one where another is by now)
        if let Some((i, _)) = at.iter().find(|(i, p)| at.iter().any(|(j, q)| j != i && { let (p, q) = (span(&of[*i], p), span(&of[*j], q)); starts_in(&p, &q) || starts_in(&q, &p) } && (of[*i].base.is_some(), *i) > (of[*j].base.is_some(), *j))) { return Err((Some(*i), NotWithin::Reaches)) }
        // From the page's end, so that the places before stay where they are.
        at.sort_by_key(|x| std::cmp::Reverse(order(&x.1)));
        let (mut doc, mut regions, mut now, mut merged) = (onto.clone(), found, vec![], vec![None; of.len()]);
        for (i, p) in &at {
            let (s, theirs, from_here) = (&of[*i], p.blocks(onto).unwrap_or_default(), regions.len());
            let base = match (&s.base, was) { (Some(b), _) => Some(b.clone()), (None, Some(w)) => Some(all_of(w, of, *i, inner).ok().and_then(|(p, _)| Some(p.blocks(w)?.to_vec())).unwrap_or_else(|| s.filed.was.to_vec())), _ => None };
            let mine = all_of(onto, of, *i, inner).map_err(|(i, e)| (Some(i), e))?.1;
            let blocks = match base {
                Some(b) if !alike(&b, theirs) => {
                    let page = |b: &[Block]| Document { blocks: b.to_vec(), comments: onto.comments.clone(), ..Default::default() };
                    let (all, more) = match merge3(&page(&b), &page(&mine), &page(theirs)) { Merge::Clean(d) => (d, vec![]), Merge::Conflicts { merged, regions } => (merged, regions) };
                    regions.extend(more.into_iter().map(|c| in_page(c, p)));
                    // (a document is never empty, a section may be)
                    let blocks = if (mine.is_empty() || theirs.is_empty()) && matches!(&all.blocks[..], [b] if b.kind == crate::model::BlockKind::Text && b.text.is_empty()) { vec![] } else { all.blocks };
                    merged[*i] = Some(blocks.clone());
                    blocks
                }
                _ => mine,
            };
            if s.filed.key.part == Part::Item && blocks.len() != 1 { return Err((Some(*i), NotWithin::Reaches)) }
            let mut blocks = blocks;
            let mut list = &mut doc.blocks;
            for &u in &p.up { list = &mut list[u as usize].children; }
            if s.filed.key.part == Part::Item { blocks[0].id = s.head } else { list[p.from as usize - 1].id = s.head }
            let by = blocks.len() as i64 - (p.to - p.from) as i64;
            list.splice(p.from as usize..p.to as usize, blocks);
            // (those after it on this level have moved, and the conflicts found in them)
            for c in regions.iter_mut().take(from_here) { shift_conflict(c, p, by); }
            for q in &mut now { shift(q, p, by); }
            now.push(Place { to: (p.to as i64 + by) as u32, ..p.clone() });
        }
        let before: Vec<Place> = at.iter().map(|x| x.1.clone()).collect();
        if crate::sections::hidden_outside(onto, &before) != crate::sections::hidden_outside(&doc, &now) { return Err((alone, NotWithin::Comment)) }
        if let Some(t) = tab { lines.extend(crate::markdown::lines_changed(disk, there, t).ok_or((alone, NotWithin::Reaches))?); }
        let fits = |t: &str| crate::markdown::only_within(disk, t, &lines).is_some();
        let relined = over.map(|o| self.serialize_with_copies(id, &doc, Some(&o))).filter(|(t, _)| fits(t) && keeps_defs(disk, t));
        let is = relined.is_some();
        let (text, copies) = relined.unwrap_or_else(|| self.serialize_with_copies(id, &doc, Some(disk)));
        if !fits(&text) { return Err((alone, NotWithin::Reaches)) }
        if let Some(w) = &mut *self.within.borrow_mut() { (w.ready, w.relined) = (Some((text, copies)), is); }
        Ok(Laid { doc, regions, merged })
    }

    /// The name of page `id`'s file, for a copy of what is typed in it should it be gone by then (`keep_gone`).
    pub fn file_name(&self, id: &str) -> Option<String> { if !self.index.contains_key(id) { return None } Some(self.path(id).file_name()?.to_string_lossy().into_owned()) }

    /// `keep_unsaved` of a page that is in the library no more, its file having been `name`: where the copy is.
    pub fn keep_gone(&self, name: &str, doc: &Document) -> Result<PathBuf> {
        let front = doc.props.as_deref().filter(|p| !p.trim().is_empty()).map(|p| crate::markdown::framed_front(p, "")).unwrap_or_default();
        Ok(crate::recovery::keep_once(&self.copies_dir(), name, crate::markdown::write_file(doc, &front, None).as_bytes())?.0)
    }

    /// Page `id` as its file was when it was last read or saved.
    pub fn as_read(&self, id: &str) -> Option<Document> { let text = self.loaded.borrow().get(id)?.clone(); self.parse_doc(id, &text).ok() }

    /// Tells what page `id`'s file holds from what it held before; None when it can't be read.
    pub fn file_stamp(&self, id: &str) -> Option<u64> { self.read_doc_text(id).ok().map(|t| text_hash(&t)) }

    /// Page `id`'s file is not what it was last read or saved as.
    pub fn changed_outside(&self, id: &str) -> bool { self.loaded.borrow().get(id).is_some_and(|b| self.read_doc_text(id).is_ok_and(|d| d != *b)) }

    /// What `save_scopes` looked at already of what is written now.
    pub(super) fn ready_text(&self) -> Option<(String, Vec<(PathBuf, String)>)> { self.within.borrow_mut().as_mut()?.ready.take() }

    /// The save going on writes sections as a lint of them has their lines.
    pub(super) fn relines(&self) -> bool { self.within.borrow().as_ref().is_some_and(|w| w.relined) }

    pub(super) fn writes_narrow(&self) -> bool { self.within.borrow().is_some() }
}

/// Where scope `s` is in `doc`, by its head's id too: a view of the whole page may call it something else by now.
fn place_in(doc: &Document, s: &Scope) -> std::result::Result<Place, Found> {
    s.filed.place(doc).or_else(|e| {
        let i = doc.blocks.iter().position(|b| b.id == s.head).filter(|_| s.filed.key.part != Part::Item).ok_or(e)?;
        Ok(Place { up: vec![], from: i as u32 + 1, to: crate::sections::section_end(doc, i) as u32 })
    })
}

/// `there`, the file's page, with what `whole` has more than `was`, what it was read from before, and the scopes typed in: that
/// is what is typed in a view of all of it. None where there is nothing.
fn merged_with(whole: &Document, there: &Document, was: &Document, of: &[Scope]) -> Option<(Document, Vec<Conflict>)> {
    let mut own = was.clone();
    // (those not in its page left out)
    let mut typed: Vec<(usize, Place)> = (0..of.len()).filter(|&i| of[i].base.is_none()).filter_map(|i| Some((i, of[i].filed.place(was).ok()?))).collect();
    typed.sort_by_key(|x| std::cmp::Reverse(order(&x.1)));
    let spans: Vec<(usize, Place)> = typed.iter().map(|(i, p)| (*i, span(&of[*i], p))).collect();
    let all: Vec<usize> = typed.iter().map(|t| t.0).collect();
    for (i, p) in &spans {
        if spans.iter().any(|(j, o)| j != i && starts_in(o, p) && (!starts_in(p, o) || j < i)) { continue }
        let Ok((p, mut now)) = all_of(was, of, *i, &all) else { continue };
        // (what a card doesn't show is not its own, whoever typed there)
        let (n, had) = (of[*i].hidden, p.blocks(was).unwrap_or_default());
        if n > 0 && n <= had.len().min(now.len()) { let rest = now.split_off(now.len() - n); let k = crate::sections::filed::rest_from(had, &now, &rest); now.extend_from_slice(&had[k..]); }
        let mut list = &mut own.blocks;
        for &u in &p.up { list = &mut list[u as usize].children; }
        list.splice(p.from as usize..p.to as usize, now);
    }
    // (as they are written: a blank line more is no edit)
    let said = |d: &Document| crate::markdown::write_file(&Document { blocks: d.blocks.clone(), ..Default::default() }, "", None);
    if own.props == whole.props && (alike(&own.blocks, &whole.blocks) || said(&own) == said(whole)) { return None }
    let bare = |d: &Document| Document { title: there.title.clone(), icon: there.icon.clone(), cover: there.cover.clone(), ..d.clone() };
    Some(match merge3(&bare(&own), &bare(whole), there) { Merge::Clean(d) => (d, vec![]), Merge::Conflicts { merged, regions } => (merged, regions) })
}

/// Scope `i` of `of` with those of `inner` that start in it, which are of the same page: where they are in `doc`, and what they are to be.
/// Not all of one is in the other where a heading was typed in it: that ends the one around it, which has what comes after no more.
fn all_of(doc: &Document, of: &[Scope], i: usize, inner: &[usize]) -> std::result::Result<(Place, Vec<Block>), (usize, NotWithin)> {
    let place = |i: usize| place_in(doc, &of[i]).map_err(|e| (i, NotWithin::Lost(e)));
    let (mut p, mut now) = (place(i)?, of[i].now.clone());
    if of[i].base.is_some() { return Ok((p, now)) }
    let mut inside = vec![];
    for &j in inner.iter().filter(|&&j| j != i && of[j].base.is_none()) { inside.push((place(j)?, j)); }
    inside.sort_by_key(|x| order(&x.0));
    for (q, j) in inside {
        if !starts_in(&span(&of[i], &p), &span(&of[j], &q)) { continue }
        if !take_in(&mut now, &of[i], &of[j]) { return Err((j, NotWithin::Reaches)) }
        if q.up == p.up { p.to = p.to.max(q.to); }
    }
    Ok((p, now))
}

/// Whether every link definition of `was` is in `now`: they show nothing, so no page says that one is missing.
pub(super) fn keeps_defs(was: &str, now: &str) -> bool {
    let has: std::collections::HashSet<&str> = now.lines().filter(|l| crate::paste::link_def(l).is_some()).collect();
    was.lines().filter(|l| crate::paste::link_def(l).is_some()).all(|l| has.contains(l))
}

/// `p`, where scope `s` is, with its heading.
fn span(s: &Scope, p: &Place) -> Place { Place { from: p.from - u32::from(s.filed.key.part != Part::Item), ..p.clone() } }
/// Whether what is at `b` starts in what is at `a`, or is the same (both as `span` gives them).
fn starts_in(a: &Place, b: &Place) -> bool { if a.up == b.up { (a.from..a.to).contains(&b.from) } else { a.holds(b) } }
/// `inner`, a scope in `outer` or the same one, in `blocks`, which are to be `outer`'s: the two are one page's, so all it can have that is not
/// there is at its end. False: it is not there, or is not what it is to be (a step of another card's history put an older one back beside it).
fn take_in(blocks: &mut Vec<Block>, outer: &Scope, inner: &Scope) -> bool {
    if inner.filed.key.part == Part::Item { let mut found = false; crate::model::each_block(blocks, &mut |b| found |= b.id == inner.head && alike(std::slice::from_ref(b), &inner.now)); return found }
    let from = if inner.head == outer.head { 0 } else { match blocks.iter().position(|b| b.id == inner.head) { Some(i) => i + 1, None => return false } };
    let n = blocks[from..].iter().zip(&inner.now).take_while(|(a, b)| a.id == b.id).count();
    if n < inner.now.len() { blocks.splice(from..from + n, inner.now.iter().cloned()); }
    true
}
fn alike(a: &[Block], b: &[Block]) -> bool { a.len() == b.len() && a.iter().zip(b).all(|(a, b)| crate::merge::key(a) == crate::merge::key(b)) }
fn order(p: &Place) -> Vec<u32> { p.up.iter().copied().chain([p.from]).collect() }
/// `q`, after the splice of `p` (by so many more blocks) that came before it in the page.
fn shift(q: &mut Place, p: &Place, by: i64) {
    let n = p.up.len();
    if q.up.len() < n || q.up[..n] != p.up[..] { return }
    let add = |x: &mut u32| if *x >= p.to { *x = (*x as i64 + by) as u32 };
    if q.up.len() > n { add(&mut q.up[n]) } else { add(&mut q.from); add(&mut q.to); }
}
fn shift_conflict(c: &mut Conflict, p: &Place, by: i64) {
    let Conflict::Blocks { parent, start, .. } = c else { return };
    let mut q = Place { up: parent.iter().map(|&u| u as u32).collect(), from: *start as u32, to: *start as u32 };
    shift(&mut q, p, by);
    (*parent, *start) = (q.up.iter().map(|&u| u as usize).collect(), q.from as usize);
}
/// A conflict in the blocks at `p`, told as one in the page.
fn in_page(c: Conflict, p: &Place) -> Conflict {
    match c {
        Conflict::Blocks { parent, start, len, theirs } => {
            let up = p.up.iter().map(|&u| u as usize);
            match parent.split_first() {
                None => Conflict::Blocks { parent: up.collect(), start: start + p.from as usize, len, theirs },
                Some((first, rest)) => Conflict::Blocks { parent: up.chain([first + p.from as usize]).chain(rest.iter().copied()).collect(), start, len, theirs },
            }
        }
        c => c,
    }
}

#[cfg(test)]
mod tests;
