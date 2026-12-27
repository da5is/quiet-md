//! A scope of a page as an editor of it takes it (`editor::scope`) and a save puts it back (`Store::save_scopes`):
//! what finds it in the page's file, and where it ends there.

use super::{Found, Part, Place, ScopeKey};
use crate::model::{Block, BlockId, BlockKind, Document};
use std::sync::Arc;

/// What finds a scope in its page's file, as that was when the two were last in step. Never what it is called
/// half typed: with two headings of the same words that may be the other one's.
#[derive(Clone, Debug, PartialEq)]
pub struct Filed {
    pub key: ScopeKey,
    /// The section holds a heading that ends it: it goes on to what follows it.
    pub(crate) split: bool,
    pub(crate) next: Next,
    /// All its blocks as they were then, a section's without its heading.
    pub was: Arc<Vec<Block>>,
}

/// A scope to be saved (`Store::save_scopes`).
#[derive(Clone, Debug)]
pub struct Scope {
    pub filed: Filed,
    /// The heading, or the item: it goes by this in the page a merge makes, for its editor to know it by.
    pub head: BlockId,
    /// All of its blocks as they are to be, those the card doesn't show too.
    pub now: Vec<Block>,
    /// So many at their end are those: what is typed in them is another view's.
    pub hidden: usize,
    /// What they are an edit of, when that is not what its file was last read or saved with.
    pub base: Option<Vec<Block>>,
    /// The lines to write it as, after a lint of it or one undone: what differs from what they say is written over these, not over the file's.
    pub spelled: Option<String>,
}

/// What follows a section in its page.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Next {
    /// A heading: its level and words, how many like it are in the section, and how many from it on.
    Heading { words: (u8, String), inside: usize, on: usize },
    /// The page ends there.
    End,
    /// Something that is no heading: where the section ends is not to be found by it.
    Other,
}

impl Next {
    /// What follows a section of `of` with `rest` after it.
    pub(crate) fn after(of: &[Block], rest: &[Block]) -> Next {
        let Some(b) = rest.first() else { return Next::End };
        let Some(words) = heading(b) else { return Next::Other };
        let count = |bs: &[Block]| bs.iter().filter(|b| is_heading(b, &words)).count();
        Next::Heading { inside: count(of), on: count(rest), words }
    }

    /// How far a section goes among `blocks`, all taken for its own: to the heading that followed it in its file, if that is one of them by now.
    pub(crate) fn cut(&self, blocks: &[Block]) -> usize {
        let Next::Heading { words, inside, .. } = self else { return blocks.len() };
        (0..blocks.len()).filter(|&i| is_heading(&blocks[i], words)).nth(*inside).unwrap_or(blocks.len())
    }

    /// Where it is among `blocks`, those from the section's heading on. Err: it is not there, or there are more or fewer like it than were.
    pub(crate) fn find(&self, blocks: &[Block]) -> Result<usize, Found> {
        match self {
            Next::End => Ok(blocks.len()),
            Next::Other => Err(Found::NotUnique),
            Next::Heading { words, inside, on } => {
                let like: Vec<usize> = (0..blocks.len()).filter(|&i| is_heading(&blocks[i], words)).collect();
                like.get(*inside).filter(|_| like.len() == inside + on).copied().ok_or(if like.is_empty() { Found::Missing } else { Found::NotUnique })
            }
        }
    }
}

impl Filed {
    /// The scope `key` names, all of it at `at` in `doc` (a section without its heading), which is what the file has.
    pub(crate) fn of(doc: &Document, key: ScopeKey, at: &Place) -> Filed {
        let (was, item) = (Arc::new(at.blocks(doc).unwrap_or_default().to_vec()), key.part == Part::Item);
        let next = if item { Next::Other } else { Next::after(&was, doc.blocks.get(at.to as usize..).unwrap_or_default()) };
        // (what ends it may be among what is not shown, where a comment that hid it was opened up)
        Filed { split: !item && super::section_end(doc, at.from as usize - 1) < at.to as usize, key, next, was }
    }

    /// Where the scope is in `doc`, read from the page's file: all of it, a section without its heading.
    pub fn place(&self, doc: &Document) -> Result<Place, Found> {
        let mut at = match super::find(doc, &self.key) { Found::One(at) => at, e => return Err(e) };
        if self.key.part == Part::Item { return Ok(at) }
        at.from += 1;
        let from = at.from as usize;
        let next = self.next.find(doc.blocks.get(from..).unwrap_or_default()).map(|i| (from + i) as u32);
        // (hidden by a comment that starts in the section, it still ends it here)
        if self.split {
            at.to = next?;
            // (a section put between, or one of its own gone from there or called otherwise: which are its own is not to be told)
            let level = doc.blocks.get(from - 1).and_then(heading).map_or(0, |h| h.0);
            let ends = |bs: &[Block]| bs.iter().filter_map(heading).filter(|h| h.0 <= level).collect::<Vec<_>>();
            if ends(doc.blocks.get(from..at.to as usize).unwrap_or_default()) != ends(&self.was) { return Err(Found::NotUnique) }
        } else if self.next == Next::Other { at.to = next?; } else {
            // (a heading under what is no list any more is written set in, and read as one that ends the section: what follows is its own still, or
            // each save would put it there once more)
            if let Ok(i) = next.clone().map(|i| i as usize) && i > at.to as usize && doc.blocks.get(from..i).is_some_and(|b| lines(b) == lines(&self.was)) { at.to = i as u32; return Ok(at) }
            if let Ok(i) = next { at.to = at.to.min(i); }
            at.to = from as u32 + own_end(doc.blocks.get(from - 1), doc.blocks.get(from..at.to as usize).unwrap_or_default(), &self.was).ok_or(Found::NotUnique)? as u32;
        }
        Ok(at)
    }
}
/// What `bs` say, block by block, whatever is under what.
fn lines(bs: &[Block]) -> Vec<String> {
    let mut out = vec![];
    crate::model::each_block(bs, &mut |b| if !b.text.text.trim().is_empty() { out.push(b.text.text.trim().to_string()) });
    out
}

/// So many of `blocks`, what a section under `head` goes to by the rules, are its own, when it was `was`. A comment left open in it hides the headings
/// after it: what followed it may be called otherwise by now, and the sections of others would be taken for a part of it, and be written over
/// with it. Then no more than it had, or None: not to be told.
pub(crate) fn own_end(head: Option<&Block>, blocks: &[Block], was: &[Block]) -> Option<usize> {
    let level = head.and_then(heading).map_or(0, |h| h.0);
    let ends = |bs: &[Block]| bs.iter().filter_map(heading).filter(|h| h.0 <= level).count();
    if ends(blocks) <= ends(was) { return Some(blocks.len()) }
    blocks.get(..was.len()).filter(|b| b.iter().zip(was).all(|(a, b)| crate::model::same_but_ids(a, b))).map(|b| b.len())
}

/// Where what a card doesn't show starts in `was`, the scope as its file had it, when the page has `shown` and then `rest` of it now. Counted from
/// the end it would be another place where a view that shows all of it has put a block at its end, or taken one from there: one of
/// `shown` would be taken for one of `rest`, and be in the page twice or not at all.
pub(crate) fn rest_from(was: &[Block], shown: &[Block], rest: &[Block]) -> usize {
    let said = |b: &Block| b.kind != BlockKind::Text || !b.text.is_empty() || !b.children.is_empty();
    let of = |bs: &[Block], b: &Block| said(b) && bs.iter().any(|x| crate::model::same_but_ids(x, b));
    let mut k = was.len().saturating_sub(rest.len());
    while k > 0 && of(rest, &was[k - 1]) && !of(shown, &was[k - 1]) { k -= 1; }
    while k < was.len() && of(shown, &was[k]) && !of(rest, &was[k]) { k += 1; }
    k
}

fn is_heading(b: &Block, h: &(u8, String)) -> bool { matches!(b.kind, BlockKind::Heading { level, .. } if level == h.0) && b.text.text.trim() == h.1 }
pub(crate) fn heading(b: &Block) -> Option<(u8, String)> { if let BlockKind::Heading { level, .. } = b.kind { Some((level, b.text.text.trim().to_string())) } else { None } }
