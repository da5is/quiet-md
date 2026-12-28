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
use crate::sections::{self, Found, Part, Place, ScopeKey, filed::{Filed, Next, Scope, heading, own_end, rest_from}};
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
    /// Edited here since it was opened, or last saved.
    typed: bool,
    /// The scope as its file has it, since that was read or last saved (`filed`).
    filed: Option<Filed>,
    /// What is typed here is not in the page the other views have, as it could not be saved (`set_apart`): what the file had in its place.
    apart: Option<Vec<Block>>,
    /// The block that followed the section in its file, a heading made a line of text in another view: from it on the blocks are the section's by
    /// the rules, but not what its file has of it.
    beyond: Option<BlockId>,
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

/// What is in the heading at `i`, a list item with others under it once, comes under it: so the file has it, and it is the section's.
fn take_under(doc: &mut Document, i: usize) { if let Some(h) = doc.blocks.get_mut(i) { let kids = std::mem::take(&mut h.children); doc.blocks.splice(i + 1..i + 1, kids); } }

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
    pub fn within(mut whole: Document, key: &ScopeKey, hidden: usize) -> Result<Core, Found> {
        let at = match sections::find(&whole, key) { Found::One(at) => at, e => return Err(e) };
        if key.part != Part::Item { take_under(&mut whole, at.from as usize); }
        let Found::One(at) = sections::find(&whole, key) else { return Err(Found::NotUnique) };
        let mut core = Core::new(Document::default());
        let head = at.blocks(&whole).and_then(|b| b.first()).map(|b| b.id).ok_or(Found::Missing)?;
        core.within = Some(Box::new(Within { whole: Arc::new(Document::default()), part: key.part, head, at: Place::default(), hidden, blanks: 0, shut: HashSet::new(), good: None, pushed: false, refused: false, lost: None, typed: false, filed: None, apart: None, beyond: None }));
        let whole = Arc::new(whole);
        let (at, _) = core.place_in(&whole).ok_or(Found::Missing)?;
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

    /// The page's file has the scope as it is here: it was read, or saved, just now.
    pub fn filed(&mut self) {
        // (as a lint has its lines, if it was linted)
        self.take_respell();
        let now = self.filed_now();
        let was = if now.is_none() { Some(Arc::new(self.scope_all())) } else { None };
        let Some(w) = &mut self.within else { return };
        // (None: a comment hides its heading. It is not to be found then, nor taken for another)
        match (now, was, &mut w.filed) { (None, Some(was), Some(f)) => f.was = was, (now, ..) => w.filed = now }
        (w.typed, w.apart, w.beyond) = (false, None, None);
    }

    /// `filed` of an editor made of a page with edits not saved yet: `file` is what that was read from. False: it is not
    /// to be told which part of the file this is.
    pub fn filed_in(&mut self, file: &Document) -> bool {
        let Some(now) = self.filed_now() else { return false };
        let Ok(at) = now.place(file) else { return false };
        let (item, mine) = (now.key.part == Part::Item, now.was.len() as u32);
        let Some((key, _)) = sections::scope_at(file, &at.up, if item { at.from } else { at.from - 1 }) else { return false };
        // (of several, the same one: the words of one may by now be another's)
        if (key.of > 1 || now.key.of > 1) && (key.of, key.nth) != (now.key.of, now.key.nth) { return false }
        if let Some(w) = &mut self.within { (w.filed, w.beyond) = (Some(Filed::of(file, key, &at)), w.beyond.filter(|_| at.to - at.from < mine)); }
        true
    }

    /// `filed` where the file has this page as it was a moment ago, `saved`: a save of it on another thread, with what is typed since not in it.
    pub fn filed_as(&mut self, saved: &Document) -> bool {
        let Some((mut at, hidden)) = self.place_in(saved) else { return false };
        let item = self.within.as_ref().is_some_and(|w| w.part == Part::Item);
        if !item { at.to += hidden as u32; }
        let Some((key, _)) = sections::scope_at(saved, &at.up, if item { at.from } else { at.from - 1 }) else { return false };
        if let Some(w) = &mut self.within { (w.filed, w.beyond) = (Some(Filed::of(saved, key, &at)), None); }
        true
    }

    fn filed_now(&self) -> Option<Filed> {
        let key = self.scope_now()?.0;
        let w = self.within.as_ref()?;
        Some(Filed::of(&self.whole_shared(), key, &Place { to: w.at.from + self.scope_all().len() as u32, ..w.at.clone() }))
    }

    /// A heading typed in the section ends it, and what is under that is still here (`end_scope`).
    pub fn scope_split(&self) -> bool { self.within.as_ref().is_some_and(|w| self.doc.blocks.iter().any(|b| w.ends(b))) }

    /// What finds the scope in its file.
    pub fn scope_filed(&self) -> Option<&Filed> { self.within.as_ref()?.filed.as_ref() }

    /// What a save of the scope takes (`Store::save_scopes`). None: it is lost, or its file was never known.
    pub fn scope_save(&self) -> Option<Scope> {
        let w = self.within.as_ref().filter(|w| w.lost.is_none())?;
        Some(Scope { filed: w.filed.clone()?, head: w.head, now: self.scope_filed_all(), hidden: if w.part == Part::Item || self.cut_off() > 0 { 0 } else { w.hidden }, base: w.apart.clone(), spelled: self.respelled() })
    }

    /// The scope's blocks with those not shown at its end.
    fn scope_all(&self) -> Vec<Block> {
        let Some(w) = &self.within else { return vec![] };
        let (whole, n) = (self.whole_shared(), self.standing().len());
        let n = if w.part == Part::Item { n } else { n + w.left_out().len() };
        let from = w.at.from as usize;
        list(&whole, &w.at.up).and_then(|l| l.get(from..from + n)).unwrap_or_default().to_vec()
    }

    /// So many blocks after the scope are its file's scope's still: a heading typed in another view ends the section before them, which the file
    /// doesn't have yet. Put in the file's place without them, the section would take them out of it.
    fn cut_off(&self) -> usize {
        let Some((w, filed)) = self.within.as_ref().filter(|w| w.part != Part::Item).and_then(|w| Some((w, w.filed.as_ref()?))) else { return 0 };
        let mine = self.scope_all();
        if mine.len() >= filed.was.len() && filed.was.iter().zip(&mine).all(|(a, b)| crate::model::same_but_ids(a, b)) { return 0 }
        let (whole, from) = (self.whole_shared(), w.at.from as usize);
        let Some(more) = filed.next.find(whole.blocks.get(from..).unwrap_or_default()).ok().and_then(|k| whole.blocks.get(from + mine.len()..from + k)) else { return 0 };
        // (what another view put after it is not)
        if more.iter().any(|b| !blank(b) && filed.was.iter().any(|f| crate::model::same_but_ids(f, b)) && !mine.iter().any(|m| crate::model::same_but_ids(m, b))) { more.len() } else { 0 }
    }

    /// The scope's blocks here that stand for what its file has of it (`cut_off`).
    fn scope_filed_all(&self) -> Vec<Block> {
        let mut all = self.scope_all();
        if let (Some(w), n @ 1..) = (&self.within, self.cut_off()) { let at = w.at.from as usize + all.len(); all.extend_from_slice(&self.whole_shared().blocks[at..at + n]); }
        all
    }

    /// What is typed here could not be saved: it stays here, the other views' page goes on without it, and what their
    /// page becomes is not put in its place. `base`: what the file had of the scope, which this is an edit of.
    pub fn set_apart(&mut self, base: Vec<Block>) { if let Some(w) = &mut self.within { w.apart = Some(base); } }
    pub fn scope_apart(&self) -> bool { self.within.as_ref().is_some_and(|w| w.apart.is_some()) }

    /// The page here is the one the other views have: neither lost nor set apart.
    pub fn in_step(&self) -> bool { self.within.as_ref().is_none_or(|w| w.lost.is_none() && w.apart.is_none()) }

    /// What is typed here is nowhere else: not in the file, nor in another view of the page.
    pub fn only_here(&self) -> bool { !self.in_step() && self.scope_typed() }

    /// The page the scopes `out` are in, all one page's, without what is typed in them: each as its file last had it. What is typed in the
    /// scopes `keep` stays, those that are in one of them where that had them. What such a scope has that isn't shown stays the page's own,
    /// but for the lost ones: another view may have typed there.
    pub fn page_without(out: &[&Core], lost: &[bool], keep: &[Scope]) -> Option<Arc<Document>> {
        let mut whole = out.first()?.whole().into_owned();
        let head = |c: &Core| c.within.as_ref().map(|w| w.head);
        for (i, c) in out.iter().enumerate() {
            // (one in another goes with it; of two of one section, the one that is longer by a heading typed in it)
            let long = |c: &Core| (c.scope_filed_all().len(), c.scope_filed().map_or(0, |f| f.was.len()));
            if out.iter().enumerate().any(|(j, o)| j != i && if head(o) == head(c) { (long(o), i) > (long(c), j) } else { o.scope_holds(c) }) { continue }
            let (Some(w), Some(filed)) = (&c.within, c.scope_filed()) else { continue };
            let mut up = vec![];
            let Some(at) = find_id(&whole.blocks, w.head, &mut up) else { continue };
            let (from, n) = (at as usize + usize::from(w.part != Part::Item), c.scope_filed_all().len());
            // (what followed it in the file is no more its own to take out)
            let n = w.beyond.and_then(|b| whole.blocks.get(from..from + n)?.iter().position(|x| x.id == b)).filter(|_| up.is_empty()).unwrap_or(n);
            // (nor the sections of others that a comment opened in it hides: they would go out of the page with it, and out of the file with that)
            let n = if up.is_empty() { whole.blocks.get(from..from + n).map_or(n, |b| filed.next.cut(b)) } else { n };
            let stay = if lost.get(i) == Some(&true) || w.part == Part::Item || c.cut_off() > 0 { 0 } else { w.hidden.min(n).min(filed.was.len()) };
            // (nor does what another view of it that is out too has of that part)
            let stay = out.iter().filter(|o| head(o) == head(c)).map(|o| o.scope_hidden()).fold(stay, usize::min);
            if let Some(l) = list_mut(&mut whole, &up).filter(|l| from + n <= l.len()) {
                let k = if stay == 0 { filed.was.len() } else { rest_from(&filed.was, &l[from..from + n - stay], &l[from + n - stay..from + n]) };
                l.splice(from..from + n - stay, filed.was[..k].iter().cloned());
            }
        }
        for s in keep {
            let Ok(p) = s.filed.place(&whole) else { continue };
            if let Some(l) = list_mut(&mut whole, &p.up) { l.splice(p.from as usize..p.to as usize, s.now.iter().cloned()); }
        }
        Some(Arc::new(whole))
    }

    /// What the scope has that isn't shown here is not as its file had it: another view typed there.
    pub fn hidden_changed(&self) -> bool {
        let (Some(w), Some(filed)) = (&self.within, self.scope_filed()) else { return false };
        let kids = |bs: &[Block]| if w.part == Part::Item { bs.first().map(|b| b.children.clone()).unwrap_or_default() } else { bs.to_vec() };
        let tail = |bs: Vec<Block>| { let n = bs.len().saturating_sub(w.hidden); bs[n..].to_vec() };
        self.cut_off() > 0 || w.hidden > 0 && !alike(&tail(kids(&self.scope_all())), &tail(kids(&filed.was)))
    }

    /// What stands after the scope under a heading typed in another view goes out of the page with it (`page_without`).
    pub fn takes_along(&self) -> bool { self.cut_off() > 0 }

    /// Of several scopes of the same words, whether the one its `file` has for this is the one it is in `page`, the other views'. If
    /// not, a save would put it in one of them there and in another here.
    pub fn same_of_twins(&self, page: &Document, file: &Document) -> bool {
        let Some((w, f)) = self.within.as_ref().and_then(|w| Some((w, w.filed.as_ref()?))) else { return true };
        let from = |at: Place| if w.part == Part::Item { at } else { Place { from: at.from - 1, ..at } };
        let Some(there) = f.place(file).ok().and_then(|at| Some(from(at).blocks(file)?.first()?.id)) else { return true };
        // (which of those of its words it is, whatever a comment hides: hidden, it has no name to be found by)
        let which = |d: &Document, id: BlockId| {
            let (mut n, mut at) = (0, None);
            d.for_each_block(|b| if b.text.text.trim() == f.key.text.trim() { if b.id == id { at = Some(n) } n += 1; });
            (at, n)
        };
        let (a, b) = (which(page, w.head), which(file, there));
        a.0.is_none() || a.1.max(b.1) < 2 || a == b
    }

    /// The scope was saved merged with a change made outside, as `blocks`: they are taken in. `file`: the page as that is now.
    pub fn take_saved(&mut self, blocks: &[Block], file: Option<&Document>) {
        let (mut whole, mut n) = (self.whole().into_owned(), self.scope_filed_all().len());
        // What another view split off this and saved is the file's own section by now, not a part of what was saved here.
        if self.scope_apart() && let (Some(w), over @ 1..) = (&self.within, self.cut_off()) {
            let next = whole.blocks.get(w.at.from as usize + n - over).and_then(heading);
            if next.is_some() && file.zip(self.scope_filed()).and_then(|(d, f)| d.blocks.get(f.place(d).ok()?.to as usize)).and_then(heading) == next { n -= over; }
        }
        let Some(w) = &mut self.within else { return };
        if let Some(l) = list_mut(&mut whole, &w.at.up) { let from = w.at.from as usize; l.splice(from..from + n, blocks.iter().cloned()); }
        (w.apart, w.typed) = (None, false);
        self.follow(Arc::new(whole), None);
        self.filed();
    }

    /// What the page last followed has where this scope's blocks go (`whole`), those not shown here too.
    pub fn scope_replaces(&self) -> Vec<Block> {
        let Some(w) = &self.within else { return vec![] };
        let more = if w.part == Part::Item { 0 } else { w.hidden };
        list(&w.whole, &w.at.up).and_then(|l| l.get(w.at.from as usize..w.at.to as usize + more)).unwrap_or_default().to_vec()
    }

    /// Whether `o` is an editor of something in this scope, or of the same.
    pub fn scope_holds(&self, o: &Core) -> bool { self.within.as_ref().zip(o.within.as_ref()).is_some_and(|(a, b)| a.head == b.head || ids(&self.scope_filed_all()).contains(&b.head)) }

    /// Whether all that is in the scope of `o`, an editor of the same page, is in this one too.
    pub fn scope_has_all(&self, o: &Core) -> bool { self.in_step() && o.in_step() && ids(&o.scope_all()).is_subset(&ids(&self.scope_filed_all())) }

    /// The scope's blocks as they are written, a section's without its heading: what there is to keep of it when it is lost.
    pub fn scope_blocks(&self) -> Vec<Block> { self.standing() }

    /// The section's heading, which is not among the blocks edited.
    pub fn scope_heading(&self) -> Option<&Block> { let w = self.within.as_ref().filter(|w| w.part != Part::Item)?; w.whole.blocks.get(w.at.from.checked_sub(1)? as usize) }

    /// How many blocks at its end are not shown, so not edited.
    pub fn scope_hidden(&self) -> usize { self.within.as_ref().map_or(0, |w| w.hidden) }

    /// Why the scope is no longer to be found in its page (`follow`); its blocks are as they were then.
    pub fn scope_lost(&self) -> Option<&Found> { self.within.as_ref()?.lost.as_ref() }

    /// Edited here since it was opened, or since its page was last seen to have it all (`filed`).
    pub fn scope_typed(&self) -> bool { self.within.as_ref().is_some_and(|w| w.typed) }

    /// `base`: what its file had of it, to know it by should it come back.
    pub fn lose_scope(&mut self, why: Found, base: Option<Vec<Block>>) {
        let base = base.or_else(|| Some(self.scope_filed()?.was.to_vec()));
        if let Some(w) = &mut self.within { w.lost = Some(why); if w.typed && w.apart.is_none() { w.apart = base; } } }

    /// What is typed here is in a copy of its own; there is something typed here.
    pub fn scope_edited(&mut self) { if let Some(w) = &mut self.within { w.typed = true; } }
    pub fn scope_kept(&mut self) { if let Some(w) = &mut self.within { w.typed = false; } }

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
    pub fn follow(&mut self, mut whole: Arc<Document>, typed: Option<EditKind>) -> bool {
        self.settle();
        if let Some(w) = self.within.as_ref().filter(|w| w.part != Part::Item) && let Some(i) = whole.blocks.iter().position(|b| b.id == w.head && !b.children.is_empty()) { take_under(Arc::make_mut(&mut whole), i); }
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
        let typed_here = w.typed;
        let Some((at, hidden)) = self.place_in(&whole) else {
            let key = if self.in_step() { self.scope_was_now() } else { w.filed.as_ref().map(|f| f.key.clone()) };
            let why = key.map_or(Found::Missing, |k| match sections::find(&whole, &k) { Found::One(_) => Found::Missing, e => e });
            self.lose_scope(why, None);
            return false
        };
        if w.part != Part::Item && w.beyond.is_none() && let Some(n) = w.whole.blocks.get(w.at.to as usize + w.hidden).filter(|b| heading(b).is_some()).map(|b| b.id)
            && whole.blocks.get(at.from as usize..at.to as usize + hidden).is_some_and(|bs| bs.iter().any(|b| b.id == n)) { self.within.as_mut().unwrap().beyond = Some(n); }
        let Some(w) = &self.within else { return false };
        let new = at.blocks(&whole).unwrap_or_default();
        let old = self.standing();
        // What is typed is only here: what is there now does not replace it. One that was lost is there again only as it was.
        if w.apart.is_some() || w.lost.is_some() && w.typed {
            let all = Place { to: at.to + if w.part == Part::Item { 0 } else { hidden as u32 }, ..at.clone() };
            if w.lost.is_some() && !w.apart.as_ref().is_some_and(|b| alike(b, all.blocks(&whole).unwrap_or_default())) { return false }
            // (what isn't shown starts where it did: something put at the end since is not in the place of what was there)
            let bs = all.blocks(&whole).unwrap_or_default();
            let hidden = w.rest_in(if w.part == Part::Item { bs.first().map_or(&[][..], |b| &b.children[..]) } else { bs });
            let at = if w.part == Part::Item { at } else { Place { to: all.to - hidden as u32, ..at } };
            let w = self.within.as_mut().unwrap();
            // (read anew, the heading has another id)
            if w.part != Part::Item && let Some(h) = whole.blocks.get((at.from as usize).wrapping_sub(1)) { w.head = h.id; }
            (w.whole, w.at, w.hidden, w.lost) = (whole, at, hidden, None);
            self.shared = Shared::default();
            return true
        }
        if self.doc.comments != whole.comments { self.generation += 1; self.doc.comments.clone_from(&whole.comments); }
        if new == &old[..] {
            let w = self.within.as_mut().unwrap();
            // (read anew, the heading has another id)
            if w.part != Part::Item && let Some(h) = whole.blocks.get((at.from as usize).wrapping_sub(1)) { w.head = h.id; }
            (w.whole, w.at, w.hidden, w.lost) = (whole, at, hidden, None);
            self.shared = Shared::default();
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
        self.within.as_mut().unwrap().hidden = hidden;
        self.stand_for(whole, at);
        // (typed in another view: that one's to save)
        self.within.as_mut().unwrap().typed = typed_here;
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
        if !self.in_step() { return }
        let Some(w) = self.within.as_ref() else { return };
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
        if self.within.as_ref().is_some_and(|w| !w.typed && w.filed.is_some()) { self.filed(); }
    }

    /// Where the scope's blocks are in `whole`, those hidden at its end left out, and how many these are: by its heading's or item's
    /// id in a page this one was made of, by its words in one read anew. Never past what followed it: a comment opened in it
    /// that ends further down hides the headings between, but what they have is not this section's.
    fn place_in(&self, whole: &Document) -> Option<(Place, usize)> {
        let w = self.within.as_ref()?;
        let mut up = vec![];
        let i = match find_id(&whole.blocks, w.head, &mut up).filter(|_| w.part == Part::Item || up.is_empty()) {
            Some(i) => i,
            // (half typed, it may be called what another one is in the file)
            None if !self.in_step() => { let at = w.filed.as_ref()?.place(whole).ok()?; up = at.up; if w.part == Part::Item { at.from } else { at.from - 1 } }
            None => { let Found::One(at) = sections::find(whole, &self.scope_was_now()?) else { return None }; up = at.up; at.from }
        };
        let b = &list(whole, &up)?[i as usize];
        if w.part == Part::Item { return b.kind.is_list().then(|| (Place { up, from: i, to: i + 1 }, w.hidden)) }
        if !matches!(b.kind, BlockKind::Heading { .. }) { return None }
        let from = i as usize + 1;
        let end = sections::section_end(whole, i as usize);
        // Longer here than the rules say while a heading typed in it waits for the caret to leave: as far as what followed it.
        // (out of step, the page has it as its file did: what was written after it is no part of it)
        let split = if self.in_step() { self.doc.blocks.iter().any(|b| w.ends(b)) } else { w.filed.as_ref().is_some_and(|f| f.split) };
        let after = &w.whole.blocks[(w.at.to as usize + w.hidden).min(w.whole.blocks.len())..];
        // (made a line of text in another view, it ends nothing any more)
        let by_id = after.first().and_then(|n| (from..whole.blocks.len()).find(|&k| whole.blocks[k].id == n.id)).filter(|&k| heading(&whole.blocks[k]).is_some());
        let stop = by_id.or_else(|| Next::after(&self.scope_all(), after).find(&whole.blocks[from..]).ok().map(|k| from + k))
            .or_else(|| if self.in_step() { None } else { w.filed.as_ref()?.next.find(&whole.blocks[from..]).ok().map(|k| from + k) });
        let end = match stop {
            Some(k) if split => k,
            Some(k) => end.min(k),
            None if split => { let mine = self.scope_all(); if whole.blocks.get(from..from + mine.len()).is_some_and(|b| alike(b, &mine)) { from + mine.len() } else { end } }
            None => end,
        };
        // A heading typed in another view, or here where what follows it is not to be told by any more, ends it before what is typed here: that stays this one's until it is saved, or it would be no one's.
        // (out of step it takes nothing of the page: sections written between its blocks meanwhile would go with them)
        let end = if w.typed && self.in_step() {
            let mine = ids(&self.scope_all());
            (end..stop.unwrap_or(whole.blocks.len())).rev().find(|&k| mine.contains(&whole.blocks[k].id)).map_or(end, |k| stop.unwrap_or(k + 1))
        } else { end };
        // Out of step, what is typed here is to take the place of all that is found. Not of sections of others that a comment open in it hides,
        // what followed it being called otherwise by now: no more than its file had, or it is not to be told.
        let end = if let Some(f) = w.filed.as_ref().filter(|f| !self.in_step() && !f.split) {
            from + own_end(Some(b), &whole.blocks[from..end], &f.was)?
        } else { end };
        let hidden = w.hidden.min(end - from);
        let to = end - hidden;
        Some((Place { up, from: from as u32, to: to as u32 }, hidden))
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
        if let Some(w) = &mut self.within { w.typed = true; }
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
        // (an edit made of others may go on after the last of these was looked at, at one generation with it: what it put in then is no less the item's)
        let Some(good) = w.good.as_ref().filter(|g| g.generation != self.generation || g.doc != self.doc) else { return true };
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

    /// How many at the end of `now`, what the page has of the scope by now (of an item, under it), are what `doc` has not: from the first of those it had
    /// not until now, or after the last of the others.
    fn rest_in(&self, now: &[Block]) -> usize {
        if self.hidden == 0 { return 0 }
        let rest = self.left_out();
        let all = if self.part != Part::Item { self.whole.blocks.get(self.at.from as usize..self.at.to as usize + rest.len()) } else { self.at.blocks(&self.whole).and_then(|b| b.first()).map(|b| &b.children[..]) }.unwrap_or_default();
        let shown = &all[..all.len().saturating_sub(rest.len())];
        // (read anew no block has its id: by its words then, of several the nearest to where it was)
        let find = |b: &Block, i: usize| now.iter().position(|x| x.id == b.id).or_else(|| (0..now.len()).filter(|&k| !blank(b) && crate::model::same_but_ids(&now[k], b)).min_by_key(|k| k.abs_diff(i)));
        let from = rest.iter().enumerate().find_map(|(j, b)| find(b, shown.len() + j)).or_else(|| shown.iter().enumerate().rev().find_map(|(i, b)| find(b, i)).map(|k| k + 1));
        from.map_or(self.hidden.min(now.len()), |k| now.len() - k)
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
