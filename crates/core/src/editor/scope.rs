//! One section, or one list item with what is under it, edited where a topic page shows it
//! (docs/design/obsidian-vault.md, 5.2). The `Core` has the whole page it is of (`Within::whole`), but
//! `doc` holds only the blocks of the scope: every edit, caret move and selection works on `doc`, so none
//! can reach, join with or move a neighbour, whatever it is. `Core::whole` gives the page back with
//! the scope's blocks in their place; the others go through it as they are.
//!
//! What sends the scope to a topic can't be changed here. A section's heading is not among its blocks. A list
//! item's own line is (its words can be), so an edit that leaves it another kind of line, without one of
//! its links or with one more, is taken back whole (`settle`), and so is one that puts something beside it.

use super::core::{Core, EditKind, Pos, Selection, Snapshot, TITLE, Unit};
use crate::model::{Block, BlockId, BlockKind, Document, each_block};
use crate::sections::{self, Found, Part, Place, ScopeKey};
use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

/// Where a `Core`'s `doc` belongs.
#[derive(Clone)]
pub struct Within {
    /// The page as it was when the two were last in step (`follow`): this scope's blocks in it are older than `doc`'s.
    whole: Arc<Document>,
    part: Part,
    /// The section's heading, or the item.
    head: BlockId,
    /// The blocks of `whole` that `doc`'s stand for: under the heading, or the item.
    at: Place,
    /// So many at the scope's end are not in `doc`: not shown, so not to be edited (`show_all`). Of the item, its children.
    hidden: usize,
    /// Empty paragraphs the scope itself ends with. More than these are only where the caret waits: not the page's.
    blanks: usize,
    /// Folded in the page, shown unfolded here.
    shut: HashSet<BlockId>,
    /// The item as it was after the last edit, to go back to.
    good: Option<Good>,
    /// The last edit recorded a step of the history.
    pub(super) pushed: bool,
    refused: bool,
    lost: Option<Found>,
    /// Edited here since it was opened.
    typed: bool,
    /// The scope as its file has it, by what finds it and its lines: since it was read or last saved (`filed`).
    filed: Option<(ScopeKey, Option<(u32, u32)>)>,
}

/// `Core::whole_shared` as of a generation (a copy of the `Core` keeps none).
#[derive(Default)]
pub struct Shared(std::cell::RefCell<Option<(u64, Arc<Document>)>>);
impl Clone for Shared { fn clone(&self) -> Self { Shared::default() } }

#[derive(Clone)]
struct Good { generation: u64, doc: Document, sel: Selection, redo: Vec<Arc<Snapshot>> }

fn blank(b: &Block) -> bool { b.kind == BlockKind::Text && b.text.is_empty() && b.children.is_empty() }
fn blanks(bs: &[Block]) -> usize { bs.iter().rev().take_while(|b| blank(b)).count() }
fn ids(bs: &[Block]) -> HashSet<BlockId> { let mut out = HashSet::new(); each_block(bs, &mut |b| { out.insert(b.id); }); out }
fn alike(a: &[Block], b: &[Block]) -> bool { a.len() == b.len() && a.iter().zip(b).all(|(a, b)| crate::model::same_but_ids(a, b)) }
/// The list the blocks at `at` are in.
fn list<'a>(doc: &'a Document, up: &[u32]) -> Option<&'a Vec<Block>> { let mut at = &doc.blocks; for &i in up { at = &at.get(i as usize)?.children; } Some(at) }
fn list_mut<'a>(doc: &'a mut Document, up: &[u32]) -> Option<&'a mut Vec<Block>> { let mut at = &mut doc.blocks; for &i in up { at = &mut at.get_mut(i as usize)?.children; } Some(at) }

/// Where block `id` is.
fn find_id(blocks: &[Block], id: BlockId, up: &mut Vec<u32>) -> Option<u32> {
    if let Some(i) = blocks.iter().position(|b| b.id == id) { return Some(i as u32) }
    for (i, b) in blocks.iter().enumerate().filter(|(_, b)| !b.children.is_empty()) {
        up.push(i as u32);
        if let Some(i) = find_id(&b.children, id, up) { return Some(i) }
        up.pop();
    }
    None
}

/// The number block `i` of `list` shows, one that counts on from the item before it.
fn number(list: &[Block], i: usize) -> Option<u32> {
    if !matches!(list.get(i)?.kind, BlockKind::Ordered { seq: None }) { return None }
    let mut n = 1;
    for b in list[..i].iter().rev() { match b.kind { BlockKind::Ordered { seq: None } => n += 1, BlockKind::Ordered { seq: Some(s) } => return Some(s + n), _ => break } }
    Some(n)
}

/// What comes after the part shown goes on being numbered as it was (`n`), whatever became of the items before it.
fn number_on(list: &mut [Block], i: usize, n: Option<u32>) { if n.is_some() && number(list, i) != n { list[i].kind = BlockKind::Ordered { seq: n }; } }

/// Two kinds of line that are one list in the file: a bullet and a to-do, ticked or not.
fn same_line(a: &BlockKind, b: &BlockKind) -> bool {
    let dash = |k: &BlockKind| matches!(k, BlockKind::Bullet | BlockKind::Todo { .. });
    a == b || dash(a) && dash(b)
}

impl Core {
    /// An editor of the scope `key` names in `whole`, the last `hidden` blocks of the section (or children of
    /// the item) left out of it. Err: it is not to be told which that is, or is not there.
    pub fn within(whole: Document, key: &ScopeKey, hidden: usize) -> Result<Core, Found> {
        let at = match sections::find(&whole, key) { Found::One(at) => at, e => return Err(e) };
        let mut core = Core::new(Document::default());
        let head = at.blocks(&whole).and_then(|b| b.first()).map(|b| b.id).ok_or(Found::Missing)?;
        core.within = Some(Box::new(Within { whole: Arc::new(Document::default()), part: key.part, head, at: Place::default(), hidden, blanks: 0, shut: HashSet::new(), good: None, pushed: false, refused: false, lost: None, typed: false, filed: None }));
        let whole = Arc::new(whole);
        let at = core.place_in(&whole).ok_or(Found::Missing)?;
        core.stand_for(whole, at);
        core.sel = Selection::caret(Pos::new(TITLE, 0));
        core.fix_selection();
        core.keep_good();
        Ok(core)
    }

    pub fn is_within(&self) -> bool { self.within.is_some() }

    /// Makes this the editor of another document, or of a scope of one, with nothing of what was in it but how one types.
    pub fn take_over(&mut self, mut other: Core) {
        (other.markdown, other.typing, other.backspace_to_title) = (self.markdown, self.typing, self.backspace_to_title);
        other.generation = self.generation.wrapping_add(1);
        *self = other;
        self.keep_good();
    }

    /// The page: itself, or with this scope's blocks in their place in the page it is of.
    pub fn whole(&self) -> Cow<'_, Document> {
        let Some(w) = &self.within else { return Cow::Borrowed(&self.doc) };
        let mut out = (*w.whole).clone();
        let blocks = self.standing();
        if let Some(l) = list_mut(&mut out, &w.at.up) && w.at.to as usize <= l.len() {
            let (from, to, n) = (w.at.from as usize, w.at.to as usize, blocks.len());
            let next = number(l, to).filter(|_| w.hidden > 0);
            l.splice(from..to, blocks);
            number_on(l, from + n, next);
        }
        out.comments = self.doc.comments.clone();
        Cow::Owned(out)
    }

    /// `whole`, copied once for all the views that `follow` it.
    pub fn whole_shared(&self) -> Arc<Document> {
        let mut memo = self.shared.0.borrow_mut();
        if let Some((g, d)) = &*memo && *g == self.generation { return d.clone() }
        let d = Arc::new(self.whole().into_owned());
        *memo = Some((self.generation, d.clone()));
        d
    }

    /// The scope's blocks as the page has them: without the empty lines the caret waits in, folded as there.
    fn standing(&self) -> Vec<Block> {
        let Some(w) = &self.within else { return self.doc.blocks.clone() };
        let cut = |bs: &mut Vec<Block>| { let n = blanks(bs).saturating_sub(w.blanks); bs.truncate(bs.len() - n); };
        let mut blocks = self.doc.blocks.clone();
        if w.part == Part::Item {
            blocks.truncate(1);
            if let Some(b) = blocks.first_mut() {
                cut(&mut b.children);
                let (n, more) = (b.children.len(), w.left_out());
                let next = w.at.blocks(&w.whole).and_then(|b| b.first()).and_then(|b| number(&b.children, b.children.len() - more.len()));
                b.children.extend(more.iter().cloned());
                number_on(&mut b.children, n, next);
            }
        } else { cut(&mut blocks); }
        if !w.shut.is_empty() { crate::model::each_block_mut(&mut blocks, &mut |b| if w.shut.contains(&b.id) { b.folded = true }); }
        blocks
    }

    /// The scope as it is now: what finds it again in another version of the page, and its heading or item with the rest.
    pub fn scope_now(&self) -> Option<(ScopeKey, Place)> {
        let w = self.within.as_ref()?;
        let doc = self.whole();
        match w.part { Part::Item => sections::scope_at(&doc, &w.at.up, w.at.from), _ => sections::scope_at(&doc, &[], w.at.from.checked_sub(1)?) }
    }

    /// Where the scope's blocks are in `whole`, those not shown left out: all that is written of the page from here.
    pub fn scope_place(&self) -> Option<Place> {
        let w = self.within.as_ref()?;
        Some(Place { up: w.at.up.clone(), from: w.at.from, to: w.at.from + self.standing().len() as u32 })
    }

    /// The page's file has the page as it is here, the scope's blocks on `lines` of it (None: not known where): it was read, or saved, just now.
    pub fn filed(&mut self, lines: Option<(u32, u32)>) {
        self.found_on(lines);
        if let Some(w) = &mut self.within { w.typed = false; }
    }

    /// The same where the file was read or saved without what is typed here since.
    pub fn found_on(&mut self, lines: Option<(u32, u32)>) {
        let now = self.scope_now().map(|s| (s.0, lines));
        if let Some(w) = &mut self.within { w.filed = now; }
    }

    /// A heading typed in the section ends it, and what is under that is still here (`end_scope`).
    pub fn scope_split(&self) -> bool { self.within.as_ref().is_some_and(|w| self.doc.blocks.iter().any(|b| w.ends(b))) }

    /// What the scope is in the file, for a save (`Store::save_within`).
    pub fn scope_filed(&self) -> Option<&(ScopeKey, Option<(u32, u32)>)> { self.within.as_ref()?.filed.as_ref() }

    /// The scope's blocks as they are written, a section's without its heading: what there is to keep of it when it is lost.
    pub fn scope_blocks(&self) -> Vec<Block> { self.standing() }

    /// Puts the scope's blocks where the file had them, in the page `was` read from it. False where that is not to be told.
    pub fn put_in(&self, was: &mut Document) -> bool {
        let Some((w, (key, _))) = self.within.as_ref().zip(self.scope_filed()).filter(|_| !self.scope_split()) else { return false };
        let Found::One(at) = sections::find(was, key) else { return false };
        let (from, to) = (at.from as usize + usize::from(w.part != Part::Item), at.to as usize - if w.part == Part::Item { 0 } else { w.hidden.min((at.to - at.from) as usize - 1) });
        let Some(l) = list_mut(was, &at.up).filter(|l| to <= l.len() && from <= to) else { return false };
        l.splice(from..to, self.standing());
        true
    }

    /// The section's heading, which is not among the blocks edited.
    pub fn scope_heading(&self) -> Option<&Block> { let w = self.within.as_ref().filter(|w| w.part != Part::Item)?; w.whole.blocks.get(w.at.from.checked_sub(1)? as usize) }

    /// How many blocks at its end are not shown, so not edited.
    pub fn scope_hidden(&self) -> usize { self.within.as_ref().map_or(0, |w| w.hidden) }

    /// Why the scope is no longer to be found in its page (`follow`); its blocks are as they were then.
    pub fn scope_lost(&self) -> Option<&Found> { self.within.as_ref()?.lost.as_ref() }

    /// Edited here since it was opened, or since its page was last seen to have it all (`filed`).
    pub fn scope_typed(&self) -> bool { self.within.as_ref().is_some_and(|w| w.typed) }

    pub fn lose_scope(&mut self, why: Found) { if let Some(w) = &mut self.within { w.lost = Some(why); } }

    /// Whether an edit was taken back since the last time this was asked: it would have changed what sends the item somewhere, or left it.
    pub fn take_refused(&mut self) -> bool { self.within.as_mut().is_some_and(|w| std::mem::take(&mut w.refused)) }

    /// The item this is of, whose own line is locked to what it is.
    pub fn scope_item(&self) -> Option<BlockId> { self.within.as_ref().filter(|w| w.part == Part::Item).map(|w| w.head) }

    /// What was left out at the scope's end is edited too.
    pub fn show_all(&mut self) {
        let Some(w) = self.within.as_ref().filter(|w| w.hidden > 0) else { return };
        if w.part == Part::Item {
            let more = w.left_out().to_vec();
            // (a step from before would take them out of the page)
            self.forget_history();
            self.generation += 1;
            if let Some(b) = self.doc.blocks.first_mut() { b.children.extend(more); }
            self.within.as_mut().unwrap().hidden = 0;
        } else {
            let more = w.left_out().to_vec();
            let n = more.len() as u32;
            self.append_loaded(more);
            let w = self.within.as_mut().unwrap();
            (w.at.to, w.hidden) = (w.at.to + n, 0);
        }
        self.unfold_scope();
        self.keep_good();
    }

    /// The page changed elsewhere: another view of it, or its file. This scope is found in it and what is
    /// there taken, the caret staying with its words. A change to other parts leaves the blocks and the
    /// history here alone. `typed`: one more letter, a step with those before it. False: it is not to be
    /// told where the scope is now; the blocks stay as they are, and nothing is to be written from them (`scope_lost`).
    /// (An editor of the whole page takes it as one step of its own.)
    pub fn follow(&mut self, whole: Arc<Document>, typed: Option<EditKind>) -> bool {
        self.settle();
        if self.within.is_none() {
            if self.doc == *whole { return true }
            self.checkpoint(typed.unwrap_or(EditKind::Other));
            self.doc = (*whole).clone();
            (self.block_sel, self.cell_sel, self.pending_marks) = (None, None, None);
            self.fix_selection();
            self.dirty = false;
            return true
        }
        let Some(w) = &self.within else { return false };
        let Some(at) = self.place_in(&whole) else {
            let why = self.scope_was_now().map_or(Found::Missing, |k| match sections::find(&whole, &k) { Found::One(_) => Found::Missing, e => e });
            self.lose_scope(why);
            return false
        };
        let new = at.blocks(&whole).unwrap_or_default();
        let old = self.standing();
        // (typed in since, and lost: what is there now is not to replace it)
        if w.lost.is_some() && !alike(&old, new) { return false }
        if self.doc.comments != whole.comments { self.generation += 1; self.doc.comments.clone_from(&whole.comments); }
        if new == &old[..] {
            let w = self.within.as_mut().unwrap();
            (w.whole, w.at, w.lost) = (whole, at, None);
            self.keep_good();
            return true
        }
        self.generation += 1;
        let (same, us) = (alike(&old, new), self.units());
        // Blocks that went from here to another part of the page, or came from there: a step back would have
        // them twice, or in neither. (Read from the file anew, no block is known by its id.)
        let (was, is) = (ids(&old), ids(new));
        let known = was.iter().any(|i| is.contains(i));
        let moved = !known && !same || {
            let left: HashSet<BlockId> = was.difference(&is).copied().collect();
            let came: HashSet<BlockId> = is.difference(&was).copied().collect();
            let holds = |d: &Document, some: &HashSet<BlockId>| { let mut n = false; if !some.is_empty() { d.for_each_block(|b| n |= some.contains(&b.id)); } n };
            !same && (holds(&whole, &left) || holds(&w.whole, &came))
        };
        let (sel, words): (Selection, Vec<Option<String>>) = (self.sel, us.iter().map(|u| self.text_of(u.id).map(|t| t.text.clone())).collect());
        if moved { self.forget_history() } else if !same { self.checkpoint(typed.unwrap_or(EditKind::Other)); }
        self.stand_for(whole, at);
        let now = self.units();
        let put = |p: Pos| Pos::new(moved_to(p.block, &us, &words, &now, self, same).unwrap_or(TITLE), p.offset);
        self.sel = Selection { anchor: put(sel.anchor), head: put(sel.head) };
        (self.block_sel, self.cell_sel, self.pending_marks) = (None, None, None);
        self.extra.clear();
        self.fix_selection();
        self.dirty = false;
        self.keep_good();
        true
    }

    /// `scope_now`'s key, the scope as `find` should look for it: as it is here.
    fn scope_was_now(&self) -> Option<ScopeKey> { self.scope_now().map(|s| s.0) }

    /// Follows the rules again, once the caret has left: a heading typed that ends the section leaves what is
    /// under it to the section it starts. The history starts over then, as its steps hold that part too.
    pub fn end_scope(&mut self) {
        self.settle();
        let Some(w) = self.within.as_ref().filter(|w| w.lost.is_none()) else { return };
        let whole = Arc::new(self.whole().into_owned());
        if w.part == Part::Item || !self.doc.blocks.iter().any(|b| w.ends(b)) {
            let mut at = w.at.clone();
            at.to = at.from + self.standing().len() as u32;
            let w = self.within.as_mut().unwrap();
            (w.whole, w.at) = (whole, at);
            return
        }
        let h = w.at.from as usize - 1;
        let end = sections::section_end(&whole, h);
        let end = if end < h + 1 + self.standing().len() { self.within.as_mut().unwrap().hidden = 0; end } else { h + 1 + self.standing().len() };
        self.forget_history();
        self.generation += 1;
        self.stand_for(whole, Place { up: vec![], from: h as u32 + 1, to: end as u32 });
        self.fix_selection();
    }

    /// Where the scope's blocks are in `whole`, those hidden at its end left out: by its heading's or item's
    /// id in a page this one was made of, by its words in one read anew.
    fn place_in(&self, whole: &Document) -> Option<Place> {
        let w = self.within.as_ref()?;
        let mut up = vec![];
        let i = match find_id(&whole.blocks, w.head, &mut up).filter(|_| w.part == Part::Item || up.is_empty()) {
            Some(i) => i,
            None => { let Found::One(at) = sections::find(whole, &self.scope_was_now()?) else { return None }; up = at.up; at.from }
        };
        let b = &list(whole, &up)?[i as usize];
        if w.part == Part::Item { return b.kind.is_list().then(|| Place { up, from: i, to: i + 1 }) }
        if !matches!(b.kind, BlockKind::Heading { .. }) { return None }
        let from = i as usize + 1;
        let end = sections::section_end(whole, i as usize);
        // Longer here than the rules say while a heading typed in it waits for the caret to leave: as far as what followed it.
        let kept = self.doc.blocks.iter().any(|b| w.ends(b)).then(|| self.standing()).and_then(|mine| {
            let there = |n: usize| whole.blocks.get(from..from + n).is_some_and(|b| alike(b, &mine));
            if there(mine.len()) { return Some(from + mine.len()) }
            match w.whole.blocks.get(w.at.to as usize) { Some(next) => whole.blocks.iter().position(|b| b.id == next.id).filter(|&k| k >= from), None => Some(whole.blocks.len()) }
        });
        let to = kept.unwrap_or_else(|| end.saturating_sub(w.hidden).max(from));
        Some(Place { up, from: from as u32, to: to as u32 })
    }

    /// `doc` holds the blocks of `whole` at `at` from now on.
    fn stand_for(&mut self, whole: Arc<Document>, at: Place) {
        let Some(w) = &mut self.within else { return };
        let mut blocks = at.blocks(&whole).unwrap_or_default().to_vec();
        if w.part == Part::Item {
            if let Some(b) = blocks.first_mut() {
                w.head = b.id;
                w.hidden = w.hidden.min(b.children.len());
                let n = b.children.len() - w.hidden;
                b.children.truncate(n);
                w.blanks = blanks(&b.children);
            }
        } else {
            if let Some(h) = whole.blocks.get((at.from as usize).wrapping_sub(1)) { w.head = h.id; }
            w.blanks = blanks(&blocks);
        }
        (w.whole, w.at, w.lost) = (whole, at, None);
        w.shut.clear();
        self.doc.comments.clone_from(&w.whole.comments);
        self.doc.blocks = blocks;
        self.generation += 1;
        self.unfold_scope();
        self.keep_a_stop();
    }

    /// A section with no place for the caret (nothing under its heading, or a table without a cell): a line for it, which is not the page's.
    fn keep_a_stop(&mut self) {
        if self.within.as_ref().is_none_or(|w| w.part == Part::Item) || !self.units().is_empty() { return }
        self.doc.blocks.push(Block::text(""));
        self.generation += 1;
        self.fix_selection();
    }

    /// Undo or redo of a scope. Not to where a block was in it that is elsewhere in the page by now (moved there in
    /// another view): the history ends there, as the page would have it twice.
    pub(super) fn step_within(&mut self, forward: bool) -> bool {
        self.settle();
        let had = ids(&self.doc.blocks);
        if !(if forward { self.redo_here() } else { self.undo_here() }) { return false }
        let back: HashSet<BlockId> = ids(&self.doc.blocks).difference(&had).copied().collect();
        let twice = !back.is_empty() && self.within.as_ref().is_some_and(|w| {
            let own = w.at.blocks(&w.whole).map(ids).unwrap_or_default();
            let mut n = false;
            w.whole.for_each_block(|b| n |= back.contains(&b.id) && !own.contains(&b.id));
            n
        });
        if twice { if forward { self.undo_here(); } else { self.redo_here(); } self.forget_history(); self.dirty = false; }
        !twice
    }

    fn unfold_scope(&mut self) {
        let Some(w) = &mut self.within else { return };
        crate::model::each_block_mut(&mut self.doc.blocks, &mut |b| if b.folded { b.folded = false; w.shut.insert(b.id); });
    }

    // ---- the item's own line

    fn keep_good(&mut self) {
        let (generation, sel, redo) = (self.generation, self.sel, self.undone());
        let Some(w) = self.within.as_mut().filter(|w| w.part == Part::Item) else { return };
        w.good = Some(Good { generation, doc: self.doc.clone(), sel, redo });
        w.pushed = false;
    }

    /// Before an edit: the one before it is settled, and this is what to go back to from here.
    pub(super) fn before_edit(&mut self) {
        self.settle();
        let (sel, redo) = (self.sel, self.undone());
        if let Some(w) = &mut self.within { if let Some(g) = &mut w.good { (g.sel, g.redo) = (sel, redo); } w.pushed = false; w.typed = true; }
    }

    /// After an edit (`Editor::changed`, and before the next one): of a list item, one that changed what sends it
    /// to its topic or left it is taken back, and lines added right after its own go under it. False: taken back.
    pub fn settle(&mut self) -> bool {
        self.keep_a_stop();
        // (a caret put in what an edit made, which was taken back meanwhile)
        if self.within.is_some() && [self.sel.head, self.sel.anchor].iter().any(|p| p.block == TITLE || self.block(p.block).is_none()) { self.fix_selection(); }
        let Some(w) = &self.within else { return true };
        let Some(good) = w.good.as_ref().filter(|g| g.generation != self.generation) else { return true };
        let blocks = &self.doc.blocks;
        let line = |bs: &[Block]| bs.first().map(sections::own_links);
        let ok = blocks.first().zip(good.doc.blocks.first()).is_some_and(|(b, was)| b.id == w.head && same_line(&b.kind, &was.kind)) && line(blocks) == line(&good.doc.blocks) && {
            // (something of the item's that would be beside it now: it left)
            blocks.len() == 1 || { let (had, out) = (ids(&good.doc.blocks), ids(&blocks[1..])); out.is_disjoint(&had) }
        };
        if !ok {
            let w = self.within.as_mut().unwrap();
            w.refused = true;
            let (g, pushed) = (w.good.take().unwrap(), w.pushed);
            self.take_back(g.doc, g.sel, g.redo, pushed);
            self.keep_good();
            return false
        }
        if self.doc.blocks.len() > 1 {
            let more = self.doc.blocks.split_off(1);
            self.doc.blocks[0].children.splice(0..0, more);
            self.doc.blocks[0].folded = false;
            self.generation += 1;
        }
        self.keep_good();
        true
    }

    /// `trailing_line` of an item: the last line under it.
    pub(super) fn line_in_item(&mut self) -> Option<BlockId> {
        self.within.as_ref().filter(|w| w.part == Part::Item)?;
        if let Some(b) = self.doc.blocks.first()?.children.last().filter(|b| blank(b)) { return Some(b.id) }
        self.checkpoint(EditKind::Other);
        let b = Block::text("");
        let id = b.id;
        self.doc.blocks.first_mut()?.children.push(b);
        Some(id)
    }
}

impl Within {
    /// The blocks at the scope's end that `doc` has not.
    fn left_out(&self) -> &[Block] {
        if self.hidden == 0 { return &[] }
        if self.part != Part::Item { return self.whole.blocks.get(self.at.to as usize..self.at.to as usize + self.hidden).unwrap_or_default() }
        let kids = self.at.blocks(&self.whole).and_then(|b| b.first()).map_or(&[][..], |b| &b.children[..]);
        &kids[kids.len().saturating_sub(self.hidden)..]
    }

    /// Whether `b`, typed in the section, is a heading that ends it.
    fn ends(&self, b: &Block) -> bool {
        let Some(BlockKind::Heading { level, .. }) = self.whole.blocks.get((self.at.from as usize).wrapping_sub(1)).map(|h| &h.kind) else { return false };
        self.part != Part::Item && matches!(b.kind, BlockKind::Heading { level: l, .. } if l <= *level)
    }
}

/// The stop that is now what `id` was: itself, the one in its place when all is as it was, the nearest with its words, or the one in its place.
fn moved_to(id: BlockId, us: &[Unit], words: &[Option<String>], now: &[Unit], core: &Core, same: bool) -> Option<BlockId> {
    if now.iter().any(|u| u.id == id) { return Some(id) }
    let i = us.iter().position(|u| u.id == id)?;
    if same && us.len() == now.len() { return now.get(i).map(|u| u.id) }
    let t = words[i].as_ref();
    now.iter().enumerate().filter(|(_, u)| t.is_some() && core.text_of(u.id).map(|x| &x.text) == t).min_by_key(|(j, _)| j.abs_diff(i)).map(|(_, u)| u.id)
        .or_else(|| now.get(i).or(now.last()).map(|u| u.id))
}


#[cfg(test)]
mod tests;
