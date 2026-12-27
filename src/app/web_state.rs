//! The window's side of `web_state` (its `impl Workspace`): moved here from src/web_state.rs,
//! which keeps the feature's own types and logic.
use crate::app::Workspace; use crate::shell::View;
use gpui::App;
use crate::web_state::*;
use crate::settings::Page;

/// The settings pages by the names `Window::page` keeps.
pub(crate) const PAGES: [Page; 9] = [Page::General, Page::Appearance, Page::Editing, Page::Shortcuts, Page::Sync, Page::Privacy, Page::Agents, Page::Changelog, Page::About];

impl Window {
    fn of(w: &Workspace, cx: &App) -> Window {
        let mut expanded: Vec<String> = w.sidebar.read(cx).expanded.iter().cloned().collect();
        let mut folded_tops: Vec<String> = w.sidebar.read(cx).folded_tops.iter().cloned().collect();
        expanded.sort(); folded_tops.sort();
        let name = |v: View| match v { View::Doc => "doc", View::Folder => "folder", View::Settings => "settings", View::Trash => "trash", View::Graph => "graph", View::Default => "" }.to_string();
        let page = if w.view == View::Settings { format!("{:?}", w.settings.read(cx).settings_page) } else { String::new() };
        let from = if matches!(w.view, View::Settings | View::Trash) { name(w.settings_from) } else { String::new() };
        Window { expanded, folded_tops, folded: w.sidebar.read(cx).folded, sidebar_open: w.sidebar_open, view: name(w.view), page, from, current: w.current.clone(), folder: w.folder_current.clone() }
    }
}

/// What changed kept now, not at the next look (the page is going: a reload right after folding
/// a folder lost the fold).
pub fn save_now(cx: &mut App) {
    LAST_LOOK.with(|l| l.set(0.));
    tick(cx);
}

/// Every tick (src/web.rs), at most once a second: the window put back once its folders are
/// listed, then what changed kept.
pub fn tick(cx: &mut App) {
    let now = js_sys::Date::now();
    // Signing out cleared what is kept here: nothing goes back.
    if now - LAST_LOOK.with(|l| l.get()) < 1000. || crate::cloud::web::leaving() { return }
    LAST_LOOK.with(|l| l.set(now));
    let Some(s) = storage() else { return };
    let files = serde_json::to_string(&settings_files()).unwrap_or_default();
    let h = hash(&files);
    if h != SAVED.with(|c| c.get().0) && files.len() <= MOST && s.set_item(SETTINGS, &files).is_ok() { SAVED.with(|c| c.set((h, c.get().1))); }
    let Some(handle) = cx.windows().into_iter().find_map(|w| crate::app::Win::of(w, cx)) else { return };
    if !RESTORED.with(|r| r.get()) {
        let ready = handle.read(cx).is_ok_and(|w| !w.store.loading() && !w.entries.is_empty());
        if !ready { return }
        RESTORED.with(|r| r.set(true));
        if let Some(saved) = PENDING.with(|p| p.borrow_mut().take()) {
            let _ = handle.update(cx, |w, window, cx| {
                // as they were left, folded ones too: the first page shown (the default folder's)
                // unfolded its folder before this came back
                w.sidebar.update(cx, |s, _| s.expanded = saved.expanded.into_iter().collect());
                w.sidebar.update(cx, |s, _| s.folded_tops = saved.folded_tops.into_iter().collect());
                w.sidebar.update(cx, |s, _| s.folded = saved.folded);
                // a phone's browser opens on the page, its drawer shut (as app.rs starts a window)
                w.sidebar_open = saved.sidebar_open && !crate::theme::compact(f32::from(window.viewport_size().width));
                // the tabs and panes as they were left (tabs.rs; in the settings kept above): they hold the pages in front
                if w.restore_tabs(true, window, cx) { cx.notify(); return }
                let has = |id: &str| w.entries.iter().any(|e| e.id == id);
                let over = matches!(saved.view.as_str(), "settings" | "trash");
                // Settings and the trash open over the page 返回 goes back to.
                match (if over { saved.from.as_str() } else { saved.view.as_str() }, saved.current, saved.folder) {
                    ("doc", Some(id), _) if has(&id) && w.current.as_deref() != Some(&id) => { w.try_open(&id, window, cx); }
                    ("folder", _, Some(id)) if has(&id) && w.folder_current.as_deref() != Some(&id) => { w.open_folder(&id, window, cx); }
                    _ => {}
                }
                match saved.view.as_str() {
                    "settings" => w.open_settings(PAGES.iter().copied().find(|p| format!("{p:?}") == saved.page).unwrap_or_default(), cx),
                    "trash" => w.show_view(View::Trash, cx),
                    "graph" => w.show_view(View::Graph, cx),
                    _ => {}
                }
                cx.notify();
            });
        }
        return
    }
    let Ok(now) = handle.read(cx).map(|w| Window::of(w, cx)) else { return };
    let j = serde_json::to_string(&now).unwrap_or_default();
    let h = hash(&j);
    if h != SAVED.with(|c| c.get().1) && s.set_item(WINDOW, &j).is_ok() { SAVED.with(|c| c.set((c.get().0, h))); }
}
