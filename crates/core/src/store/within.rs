//! Saving a page from an editor that has only one section or list item of it (`editor::scope`;
//! docs/design/obsidian-vault.md, 5.2): the scope is looked for in the file as it is now before anything is
//! written, only what changed in it is written (`markdown::write_narrow`), and a text that would change a byte
//! outside it is not.

use super::*;
use crate::sections::{Found, Part, ScopeKey};

/// What a page's edits since it was last read or saved are in: each scope by what finds it in the file as that was
/// then, and its lines there (`Core::scope_filed`). `elsewhere`: other parts were edited too, by a view of the whole page.
#[derive(Clone, Debug)]
pub struct Within { pub scopes: Vec<(ScopeKey, Option<(u32, u32)>)>, pub elsewhere: bool }

/// The save going on.
pub(super) struct Saving { of: Within, /** A merge is what is being written. */ merged: bool, lines: Vec<Option<(u32, u32)>> }

/// Why a scope is not saved. What was typed stays in its editor.
#[derive(Debug)]
pub enum NotWithin {
    /// The file no longer has it, or has several that may be it.
    Lost(Found),
    /// Its text could not be written without changing other lines of the file.
    Reaches,
}
impl std::fmt::Display for NotWithin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NotWithin::Lost(Found::NotUnique) => "笔记里有几处可能是这一段，没有写入",
            NotWithin::Lost(_) => "这一段已不在它的笔记里，没有写入",
            NotWithin::Reaches => "写入会改动这一段以外的内容，没有写入",
        })
    }
}
impl std::error::Error for NotWithin {}

impl Store {
    /// `save_editor` of page `id`, changed only in the scopes `of` since it was read. Changed outside meanwhile, the
    /// two are merged as in any save, but only while the scope is still to be told in the file. With the lines each scope is on now, None where that is to be looked up (`lines_of`).
    pub fn save_within(&mut self, id: &str, doc: &Document, of: Within) -> Result<(Meta, Vec<Option<(u32, u32)>>)> {
        // (a page is named by its file: renamed meanwhile, it keeps its new name)
        let renamed = (self.named_by_file(id) && doc.title.text != self.markdown_title(id)).then(|| Document { title: crate::model::RichText::plain(self.markdown_title(id)), ..doc.clone() });
        *self.within.borrow_mut() = Some(Saving { of, merged: false, lines: vec![] });
        let done = self.save_editor(id, renamed.as_ref().unwrap_or(doc));
        let now = self.within.borrow_mut().take().map(|w| w.lines).unwrap_or_default();
        Ok((done?, now))
    }

    /// The lines of scope `key` in page `id`'s file as it was last read or saved.
    pub fn lines_of(&self, id: &str, key: &ScopeKey) -> Option<(u32, u32)> {
        let text = self.loaded.borrow().get(id)?.clone();
        let Found::One(at) = crate::sections::find(&crate::markdown::parse_file(&text, "", None), key) else { return None };
        let section = key.part != Part::Item;
        crate::markdown::lines_at(&text, &at.up, at.from + u32::from(section)..at.to, section)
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

    /// Tells whether page `id`'s file, as it was last read or saved, is another text than before; None when it was not read.
    pub fn read_stamp(&self, id: &str) -> Option<u64> { use std::hash::Hasher; let mut h = rustc_hash::FxHasher::default(); h.write(self.loaded.borrow().get(id)?.as_bytes()); Some(h.finish()) }

    /// The scopes being saved are still in the file, which holds `disk`; `base` is what the page was read from.
    pub(super) fn scope_there(&self, id: &str, disk: &str) -> Result<()> {
        let Some(Saving { of, .. }) = &*self.within.borrow() else { return Ok(()) };
        if self.loaded.borrow().get(id).is_none_or(|b| b == disk) { return Ok(()) }
        let now = self.parse_doc(id, disk)?;
        for (key, _) in &of.scopes { match crate::sections::find(&now, key) { Found::One(_) => {} e => return Err(NotWithin::Lost(e).into()) } }
        Ok(())
    }

    /// A merge is what is written: where the scope is in it is not known, only that no more than what differs is.
    pub(super) fn scope_merged(&self, on: bool) { if let Some(w) = &mut *self.within.borrow_mut() { w.merged = on; } }

    /// `text`, about to replace `disk`, changes only the lines of the scope saved.
    pub(super) fn only_scope(&self, disk: Option<&str>, text: &str) -> Result<()> {
        let mut within = self.within.borrow_mut();
        let (Some(w), Some(disk)) = (&mut *within, disk) else { return Ok(()) };
        w.lines = vec![None; w.of.scopes.len()];
        let lines: Option<Vec<_>> = w.of.scopes.iter().map(|s| s.1).collect();
        let Some(lines) = lines.filter(|_| !w.merged) else { return Ok(()) };
        match crate::markdown::only_within(disk, text, &lines) {
            Some(now) => w.lines = now.into_iter().map(Some).collect(),
            None if w.of.elsewhere => {}
            None => return Err(NotWithin::Reaches.into()),
        }
        Ok(())
    }

    pub(super) fn writes_narrow(&self) -> bool { self.within.borrow().is_some() }
}

#[cfg(test)]
mod tests;
