//! 搜索 from the library session's side: the dialog (`search::SearchDialog`) opened over the rows
//! as they are, the unsaved text of open pages in them, and the page it picks opened.
use crate::app::Workspace;
use crate::search::{SearchAsk, SearchDialog};
use gpui::*;

impl Workspace {
    /// The dialog, answered here.
    pub(crate) fn search_dialog(field: Entity<crate::input::TextField>, store: crate::shared_store::SharedStore, window: &mut Window, cx: &mut Context<Self>) -> (Entity<SearchDialog>, Subscription) {
        let dialog = cx.new(|cx| SearchDialog::new(field, store, window, cx));
        let sub = cx.subscribe_in(&dialog, window, Self::search_ask);
        (dialog, sub)
    }

    fn search_ask(&mut self, _: &Entity<SearchDialog>, ask: &SearchAsk, window: &mut Window, cx: &mut Context<Self>) {
        match ask {
            SearchAsk::Close => self.close_search(window, cx),
            // a ⌘ or middle click: in a tab behind, the search left open for the next (a browser's way)
            SearchAsk::Open { id, how: how @ crate::shell::OpenIn::Behind, .. } => {
                self.open_in(id, *how, window, cx);
                window.focus(&self.search.focus_handle(cx), cx);
                cx.notify();
            }
            SearchAsk::Open { id, how, anchor } => {
                self.close_search(window, cx);
                let opened = self.open_in(id, *how, window, cx);
                let target = self.note_or(id);
                if opened || self.opening.as_ref() == Some(&target) || self.downloading.as_ref() == Some(&target) {
                    self.reveal_sidebar_row(self.row_of(&target), window, cx);
                }
                if let Some(ed) = &self.editor {
                    if let Some((term, line, nth)) = anchor && self.current.as_deref() == Some(id.as_str()) {
                        ed.update(cx, |e, cx| e.reveal_body_hit(term, Some((line, *nth)), window, cx));
                    }
                    { let f = ed.read(cx).focus.clone(); window.focus(&f, cx); }
                }
            }
        }
    }

    pub(crate) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.still_loading(cx) { return }
        self.sync_open_entries(cx);
        self.search_open = true;
        self.row_menu = None;
        self.doc_menu = false;
        self.doc_sub = None;
        self.search_dlg.update(cx, |d, cx| d.opened(window, cx));
        cx.notify();
    }

    pub(crate) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.search_open {
            return;
        }
        self.search_open = false;
        self.search_dlg.update(cx, |d, _| d.closed());
        if let Some(ed) = &self.editor {
            { let f = ed.read(cx).focus.clone(); window.focus(&f, cx); }
        }
        cx.notify();
    }

    /// The dialog over the window while it is open, listing the rows as they are now.
    pub(crate) fn render_search(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.search_open { return None }
        let rows = self.entries.clone();
        self.search_dlg.update(cx, |d, _| d.entries = rows);
        Some(self.search_dlg.clone().into_any_element())
    }

    /// Push unsaved edits from open editors into `self.entries` so 搜索 finds
    /// text typed or pasted before autosave lands (#770).
    fn sync_open_entries(&mut self, cx: &App) {
        let mut live = vec![];
        if self.unsaved
            && let (Some(id), Some(ed)) = (&self.current, &self.editor) {
            live.push((id.clone(), ed.clone()));
        }
        for s in self.tabs.panes.iter().flat_map(|p| p.tabs.iter()).filter_map(|t| t.state.as_ref()) {
            if s.unsaved
                && let (Some(id), Some(ed)) = (&s.current, &s.editor) {
                live.push((id.clone(), ed.clone()));
            }
        }
        for (id, ed) in live {
            let doc = &ed.read(cx).core.doc;
            let (title, body, tags, aliases, props) = (doc.title.text.clone(), doc.plain_text(), doc.tags(), doc.aliases(), doc.props.clone());
            let twins = self.store.twin_ids(&id);
            for e in self.entries.edit().iter_mut().filter(|e| e.id == id || twins.contains(&e.id)) {
                e.title = title.clone();
                e.body = body.clone().into();
                e.tags = tags.clone();
                e.aliases = aliases.clone();
                e.props = props.clone().map(Into::into);
            }
        }
    }
}
