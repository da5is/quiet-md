//! The window's side of `regions` (its `impl Workspace`): moved here from src/regions.rs,
//! which keeps the feature's own types and logic.
use crate::app::Workspace; use crate::shell::View;
use gpui::{prelude::FluentBuilder, *};
use crate::design::Button;
use crate::theme;
use crate::ui::{TipExt, TitleBarExt};
use crate::regions::{Part, next_part};

/// A part's container: its focus handle, never taken by a click (a press on its blank space does what
/// the window's does: the caret stays in the document, else the window has the keys).
pub fn part<E: InteractiveElement>(e: E, handle: &FocusHandle, root: &FocusHandle) -> E {
    let root = root.clone();
    e.track_focus(handle).on_mouse_down(MouseButton::Left, move |_, window, cx| {
        if window.default_prevented() { return }
        // the window's own press: it takes the keys unless a page has the caret (`Workspace::render`)
        let typing = window.context_stack().iter().any(|c| c.contains("Editor"));
        if !typing { window.focus(&root, cx); }
        window.prevent_default();
    })
}

impl Workspace {
    fn parts_shown(&self) -> Vec<Part> {
        let mut v = vec![];
        if self.sidebar_open && !self.focus_mode.on() { v.push(Part::Sidebar); }
        if self.view == View::Doc && !self.focus_mode.on() { v.push(Part::Header); }
        v.push(Part::Page);
        v
    }

    /// The part the keys are in.
    fn part_at(&self, window: &Window, cx: &App) -> Option<Part> {
        let p = &self.parts;
        if p.header.contains_focused(window, cx) { Some(Part::Header) }
        // the window's own keys are the sidebar's (its tree, `tree_keys`)
        else if p.sidebar.contains_focused(window, cx) || (self.focus.is_focused(window) && self.parts_shown().contains(&Part::Sidebar)) { Some(Part::Sidebar) }
        else if p.page.contains_focused(window, cx) || self.editor.as_ref().is_some_and(|e| e.read(cx).focus.contains_focused(window, cx)) { Some(Part::Page) }
        else { None }
    }

    /// F6 / ⇧F6.
    pub(crate) fn focus_part(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        // what is sent to a page comes after its text, within the page's part
        if self.view == View::Doc && let Some(ed) = self.editor.clone() && ed.update(cx, |e, cx| e.step_topic(forward, window, cx)) { return }
        let Some(to) = next_part(&self.parts_shown(), self.part_at(window, cx), forward) else { return };
        self.enter_part(to, window, cx);
    }

    fn enter_part(&mut self, to: Part, window: &mut Window, cx: &mut Context<Self>) {
        let handle = match to { Part::Sidebar => self.parts.sidebar.clone(), Part::Header => self.parts.header.clone(), Part::Page => self.parts.page.clone() };
        // a document's part is its caret, where it was
        if to == Part::Page && self.view == View::Doc && let Some(ed) = &self.editor {
            let f = ed.read(cx).focus.clone();
            window.focus(&f, cx);
            return;
        }
        // the sidebar's part is its tree, the cursor on the open page's row
        if to == Part::Sidebar && self.enter_tree(window, cx) { return }
        // a folder's page: its items (`page_keys`)
        if to == Part::Page && self.view != View::Doc && self.page_nav.handle.is_rendered(window) {
            window.focus(&self.page_nav.handle, cx);
            crate::design::focus::show(window);
            cx.notify();
            return;
        }
        let first = crate::design::focus::stops(Some(&handle), window).into_iter().next();
        match first {
            Some(f) => { window.focus(&f, cx); crate::design::focus::show(window); }
            // nothing to Tab to there: the window's keys (the sidebar's rows)
            None => window.focus(&self.focus, cx),
        }
        cx.notify();
    }

    /// Esc in the sidebar or the header: back to the document's caret. False when it isn't for here.
    pub(crate) fn escape_to_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.view != View::Doc || self.editor.is_none() { return false }
        let at = self.part_at(window, cx);
        if !matches!(at, Some(Part::Sidebar | Part::Header)) { return false }
        self.enter_part(Part::Page, window, cx);
        true
    }
}


/// The page header, as tall as the document's so the header pills sit in
/// the same place: a 17pt semibold view title, and the open-sidebar
/// button (and a downloaded update's) when the sidebar is hidden.
pub(crate) fn page_header(ws: &Workspace, title: &'static str, left: f32, cx: &mut Context<Workspace>) -> Stateful<Div> {
    page_header_with(ws, div().text_size(px(17.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).child(crate::l10n::label(title)), left, cx)
}

/// `page_header` with any title element (a folder page puts its breadcrumbs there).
pub(crate) fn page_header_with(ws: &Workspace, title: impl IntoElement, left: f32, cx: &mut Context<Workspace>) -> Stateful<Div> {
    // iOS: the drawer's button on its icon column (回收站's 展开侧栏 places its own)
    let ios = cfg!(mobile);
    div()
        .id("page-header")
        .h(px(crate::design::HEADER_H))
        .flex_none()
        .flex()
        .items_center()
        // Clear of the traffic lights, like the document header.
        .pl(if !ws.tabs.corner.get() { px(left) } else if ios && ws.view != crate::shell::View::Trash { px(crate::sidebar::TOUCH_BUTTON_X) } else { px(theme::traffic_lights_w()) })
        .pr(if ios && ws.view != crate::shell::View::Trash && ws.tabs.corner.get() { px(crate::sidebar::TOUCH_BUTTON_X) } else { px(crate::ui::header_right_inset()) })
        .title_bar()
        // 回收站 (设置's sidebar): 展开侧栏, as 设置's own header; a folder's page: the toggle. Either
        // way then the document header's rule, so the text after it starts where a document's
        // path does (a plain title 4 further in: a path's links carry 4 of padding).
        .when(ws.tabs.corner.get() && ws.view == crate::shell::View::Trash, |d| d.child(ws.header_navigation(cx))
            .child(div().ml(px(12.)).mr(px(16.)).child(crate::design::Separator::new().vertical().h(px(18.)))))
        .when(ws.tabs.corner.get() && ws.view != crate::shell::View::Trash, |d| {
            d.child(
                if ios { Button::ghost("open-sidebar").no_drag().icon(crate::sidebar::toggle_glyph(false)) } else { crate::ui::sidebar_opener("open-sidebar").ml(px(4.)) }
                    .tip(crate::l10n::tr("展开侧栏", "Show sidebar"), Some(crate::shortcuts::hint("workspace::ToggleSidebar", "⌘ + ⌥ + B")))
                    .on_click(cx.listener(|w, _, _, cx| w.set_sidebar(true, cx))),
            )
            // the sidebar's update button (a downloaded update), by its button while it is hidden, as on a document's header
            .children(if ios { None } else { crate::app::settings::update_pill(cx) }.map(|p| div().ml(px(crate::design::HEADER_ACTIONS_GAP)).flex().child(p)))
            .child(div().mx(px(12.)).child(crate::design::Separator::new().vertical().h(px(18.))))
        })
        .child(title)
        .child(div().flex_1())
}
