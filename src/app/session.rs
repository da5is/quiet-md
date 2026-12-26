//! The window's library session: what it holds of the library (its rows, sorted, the sidebar's
//! folders open) following the changes features make, through `shell::Ask::WhenSaved`, and the
//! changes it makes itself: files brought in (`import`), pages made and moved (`tree`), written in the
//! background one after another (`tree_writes`), and kept for 撤销 (`file_history`).
mod copies;
mod entries;
mod create;
pub(crate) use create::HasDaily;
mod file_history;
mod folder_tables;
mod folder_view;
mod folder_menus;
mod folder_header;
mod card_drag;
mod folder_nav;
mod sidebar_rows;
mod pin_rows;
mod sidebar_drop;
mod tree_keys;
mod row_menus;
mod sidebar_view;
mod folder_cards;
pub(crate) use card_drag::card_hold;
mod import;
pub(crate) mod top_folders;
mod search;
mod trash;
mod tree;
mod tree_writes;
pub(crate) use entries::share_with_all;
pub(crate) use tree_writes::TreeWrites;
pub(crate) use folder_menus::row_sort_sub;

use crate::app::Workspace;
use crate::shell::{Changed, Then};
use gpui::*;

impl Workspace {
    /// Page `id` as it is now (the open one with its edits), with its child pages' titles.
    pub(crate) fn page_now(&mut self, id: &str, cx: &mut Context<Self>) -> Option<(crate::model::Document, Vec<String>)> {
        let doc = self.doc_of(id, cx)?;
        Some((doc, crate::tree::Tree::new(&self.entries).children(Some(id)).iter().map(|e| e.title.clone()).collect()))
    }

    /// `then` once the open page is written (and the library loaded, when `loaded`): now, or when
    /// the write is done.
    pub(crate) fn when_saved(&mut self, loaded: bool, track: &'static str, then: Then, window: &mut Window, cx: &mut Context<Self>) {
        if loaded && self.still_loading(cx) { return }
        let later = then.clone();
        if self.save_before(cx, move |w, window, cx| { w.tracking = Some((w.store.track_file_changes(), track)); let c = (later.0)(window, cx); w.library_changed(&c, window, cx) }) {
            self.tracking = Some((self.store.track_file_changes(), track));
            let c = (then.0)(window, cx);
            self.library_changed(&c, window, cx)
        }
    }

    /// A change a feature made: the rows listed again, the page it made shown and opened, the
    /// library's warnings said, the files kept for 撤销.
    pub(crate) fn library_changed(&mut self, c: &Changed, window: &mut Window, cx: &mut Context<Self>) {
        if c.made { self.search_open = false; self.doc_info = None; }
        if c.list { self.entries.set(self.store.list()); self.sort(cx); }
        if let Some(p) = &c.expand { self.sidebar.update(cx, |s, _| s.expanded.insert(p.clone())); }
        if let Some(id) = &c.open {
            self.reveal_in_tree(id, cx);
            self.open(id, window, cx);
            let folder = self.entries.iter().any(|e| &e.id == id && e.meta.folder.is_some() && e.note.is_none());
            if c.made && !folder && let Some(ed) = &self.editor { let f = ed.read(cx).focus.clone(); window.focus(&f, cx); }
        }
        for w in self.store.take_warnings() { self.show_toast_kind(crate::ui::ToastKind::Error, &crate::l10n::diagnostic(&w), cx); }
        if let Some((files, label)) = self.tracking.take() && c.remember { self.remember_files(files, label); }
        cx.notify();
    }
}
