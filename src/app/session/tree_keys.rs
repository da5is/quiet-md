//! The window's side of the sidebar tree's keys (`tree_keys`): F6 into it, the cursor moved, a
//! folder folded, a row opened, renamed or its menu shown from the keys.
use crate::app::Workspace;
use gpui::*;
use crate::tree_keys::tree_step;

impl Workspace {
    /// The tree and a folder's background share the window focus. Fields and editors own theirs.
    pub(crate) fn select_list(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        use crate::shell::View;
        let page = self.page_nav.handle.is_focused(window);
        if (!page && !self.focus.is_focused(window)) || self.layer_open(window) || self.rename.is_some()
            || self.row_menu.is_some() || self.create.read(cx).open.is_some() || self.doc_menu || self.mode_menu
            || self.focus_mode.on() { return false }
        let tree = !page && self.sidebar_open && self.batch.read(cx).tree_focus;
        let ids = if tree {
            self.sidebar_scope(cx)
        } else if self.view == View::Folder && let Some(folder) = self.folder_current.clone() {
            let entries = self.level_entries(Some(&folder), cx);
            if !matches!(self.page_view(&folder, &entries, cx), Some(crate::masonry::PageView::Grid | crate::masonry::PageView::List)) { return false }
            self.folder_scope(&folder, cx)
        } else { return false };
        if ids.is_empty() { return false }
        self.batch.update(cx, |b, _| b.select(ids));
        cx.notify();
        true
    }

    /// The row the cursor is on, among `rows`: where it was, else the open page's or folder's, else none.
    fn tree_at(&self, rows: &[(String, usize)], cx: &App) -> Option<usize> { self.sidebar.read(cx).cursor_at(rows, &self.current, &self.folder_current) }

    /// F6 into the sidebar: the keys here, the cursor on the open page's row (or where it was).
    pub(crate) fn enter_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let rows = self.tree_rows(cx);
        let Some(i) = self.tree_at(&rows, cx).or((!rows.is_empty()).then_some(0)) else { return false };
        self.sidebar.update(cx, |s, _| s.cursor = Some(rows[i].0.clone()));
        self.tree_reveal(i, cx);
        self.batch.update(cx, |b, _| b.tree_focus = true);
        window.focus(&self.focus, cx);
        crate::design::focus::show(window);
        cx.notify();
        true
    }

    /// A key with the keys on the sidebar: true when the tree took it.
    pub(crate) fn tree_key(&mut self, k: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.sidebar_open || self.focus_mode.on() || self.rename.is_some() || self.row_menu.is_some() || self.create.read(cx).open.is_some() { return false }
        let m = &k.modifiers;
        let menu = (k.key == "f10" && m.shift && !m.platform && !m.control && !m.alt) || k.key == "menu";
        if !menu && (m.modified() && !(m.shift && k.key == "f10")) { return false }
        let rows = self.tree_rows(cx);
        let at = self.tree_at(&rows, cx);
        let id_at = |i: usize| rows[i].0.clone();
        match k.key.as_str() {
            "enter" | "space" | "f2" if at.is_some() => {
                let id = id_at(at.unwrap());
                match k.key.as_str() {
                    "f2" => self.start_rename(&id, window, cx),
                    "space" => { self.sidebar_click(&id, window, cx); window.focus(&self.focus, cx); }
                    _ => self.sidebar_click(&id, window, cx),
                }
                cx.notify();
                return true;
            }
            _ if menu => {
                let Some(i) = at else { return false };
                let Some(b) = self.tree_row_box(i, cx) else { return false };
                let pos = point(b.left() + px(24.), b.bottom());
                self.row_menu = Some(self.row_menu_at(id_at(i), pos, false, window));
                cx.notify();
                return true;
            }
            _ => {}
        }
        let depths: Vec<usize> = rows.iter().map(|r| r.1).collect();
        let Some(step) = tree_step(&depths, at, &k.key, |i| self.tree_opens(&rows[i].0, cx), |i| self.sidebar.read(cx).expanded.contains(&rows[i].0)) else { return false };
        self.batch.update(cx, |b, _| b.tree_focus = true);
        match step {
            Ok(i) => { self.sidebar.update(cx, |s, _| s.cursor = Some(id_at(i))); self.tree_reveal(i, cx); }
            Err(open) => {
                let id = id_at(at.unwrap());
                if open { crate::folder_page::release_visits(Some(&id)); self.sidebar.update(cx, |s, _| s.expanded.insert(id.clone())); } else { self.sidebar.update(cx, |s, _| s.expanded.remove(&id)); }
                self.sidebar.update(cx, |s, _| s.cursor = Some(id));
            }
        }
        cx.notify();
        true
    }

    /// The row the focus ring goes on this frame, if any.
    pub(crate) fn tree_ring(&self, window: &Window, cx: &App) -> Option<String> {
        (crate::design::focus::visible() && self.focus.is_focused(window)).then(|| self.sidebar.read(cx).cursor.clone()).flatten()
    }
}
