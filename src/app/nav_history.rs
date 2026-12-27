//! The window's side of `nav_history` (its `impl Workspace`): moved here from src/nav_history.rs,
//! which keeps the feature's own types and logic.
use crate::app::Workspace;
use gpui::*;
use crate::nav_history::{Dir, LAYERS, MAX, NavHistory};
use crate::shell::{GoBack, GoForward, GoUp, View};
use crate::phone_nav::{self, Here, Place, Progress};

// ---- a phone's page stack (`phone_nav`): the window says where it is, goes where the stack says
// and draws the page under a back swipe; the stack and the swipe are `PhoneNav`'s.
impl Workspace {
    fn place(&self) -> Option<Place> {
        match self.view {
            View::Folder => self.folder_current.clone().map(Place::Folder),
            View::Doc => self.current.clone().map(Place::Doc),
            View::Default if crate::cloud::sync_first() => Some(Place::Home),
            _ => None,
        }
    }

    /// Where 「‹」 and the edge swipe go (`PhoneNav::back_target`).
    pub(crate) fn back_target(&self) -> Option<Place> {
        self.phone_nav.back_target(&Here { now: self.place(), entries: &self.entries, row_of: &|id| self.row_of(id) })
    }

    pub(crate) fn track_place(&mut self) { let now = self.place(); self.phone_nav.track(now); }

    /// 「‹」 goes back to `folder`'s page (a carried card held on it goes back the same way).
    pub(crate) fn phone_nav_back_to(&self, folder: &str) -> bool {
        matches!(self.back_target(), Some(Place::Folder(id)) if id == folder)
    }

    pub(crate) fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.back_target() else { return };
        self.phone_nav.going_back(&t);
        if let Some(e) = self.editor.clone() { e.update(cx, |e, cx| e.step_aside(window, cx)); }
        match t {
            Place::Folder(id) => { self.open_folder(&id, window, cx); }
            Place::Doc(id) => self.open(&id, window, cx),
            Place::Home => { self.folder_current = None; self.show_view(View::Default, cx); }
        }
        cx.notify();
    }

    /// The system's back on a phone's browser (Android's back, Safari's edge swipe: both reach the
    /// page as the browser's 后退, `web` below), as the native app's goes: the open drawer shuts,
    /// a 设置 page goes back to the list and the list to the page it was opened over, a pushed page to
    /// the one under it. False when there is nothing to go back to here (the browser may leave).
    #[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
    pub(crate) fn phone_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // a layer over the page: the ones a phone's back closes natively; the rest hold the page still
        if self.search_open { self.close_search(window, cx); return true }
        if self.move_dlg.is_some() { self.close_move(window, cx); return true }
        if self.confirm.is_some() { self.dismiss_confirm(cx); return true }
        if self.folder_page.read(cx).sort_sheet.is_some() { return self.close_list_menus(window, cx) }
        if self.layer_open(window) { return true }
        if self.sidebar_open { self.slide_drawer(false, window, cx); return true }
        if matches!(self.view, View::Settings | View::Trash) { self.close_settings(cx); return true }
        if self.back_target().is_some() { self.go_back(window, cx); return true }
        false
    }

    /// 「‹ 上一级」 (`phone_nav::back_button`), to the page `back_target` names.
    pub(crate) fn back_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let target = self.back_target()?;
        // Touch: a carried card held on it goes back a level (a folder's page only, never a document or the home page).
        let up = match &target { Place::Folder(id) if crate::design::touch() => Some(id.clone()), _ => None };
        let lit = up.as_ref().is_some_and(|id| self.up_lit(id, cx));
        let up = up.map(|id| self.up_target(&id, cx).into_any_element());
        Some(phone_nav::back_button(phone_nav::name(&target, &self.entries), lit, up, cx.listener(|w, _, window, cx| w.go_back(window, cx))))
    }

    pub(crate) fn back_gesture(&mut self, ev: &BackGestureEvent, window: &mut Window, cx: &mut Context<Self>) {
        let can = self.back_target().is_some();
        if self.phone_nav.gesture(ev, can) && let Some(e) = self.editor.clone() { e.update(cx, |e, cx| e.step_aside(window, cx)); }
        cx.notify();
    }

    /// How far the page is pushed aside this frame (None: in place); gone off the screen, it goes back.
    pub(crate) fn swipe_progress(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<f32> {
        match self.phone_nav.progress() {
            Progress::Still => None,
            Progress::Aside { by, moving } => { if moving { window.request_animation_frame(); } Some(by) }
            Progress::Gone => { cx.defer_in(window, |w, window, cx| w.go_back(window, cx)); Some(1.) }
        }
    }

    /// The page gone back to, under the one sliding away (`phone_nav::back_layer`).
    pub(crate) fn render_back_layer(&mut self, progress: f32, top: f32, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let target = self.back_target()?;
        let vw = f32::from(window.viewport_size().width);
        self.phone_nav.under = Some(target.clone());
        let page = match &target {
            Place::Folder(id) => {
                let shown = self.folder_current.replace(id.clone());
                let el = if self.phone_pages(window, cx) { self.render_phone_list(window, cx) } else { self.render_folder(window, cx) };
                self.folder_current = shown;
                Some(el)
            }
            Place::Home => Some(self.cloud_home(window, cx)),
            Place::Doc(_) => None,
        };
        self.phone_nav.under = None;
        Some(phone_nav::back_layer(page, phone_nav::name(&target, &self.entries), progress, top, vw))
    }
}

impl NavHistory {
    /// `id` is on screen now: after a 后退 / 前进 to it, that step; else a new
    /// page, which drops what was ahead.
    pub fn visit(&mut self, id: &str) {
        match self.going.take().filter(|(_, to)| to == id) {
            Some((dir, _)) => {
                let (from, to) = match dir { Dir::Back => (&mut self.back, &mut self.forward), Dir::Forward => (&mut self.forward, &mut self.back) };
                while from.pop().is_some_and(|x| x != id) {}
                to.extend(self.at.take());
            }
            None if self.at.as_deref() == Some(id) => {}
            None => {
                #[cfg(target_family = "wasm")]
                if self.at.is_some() { web::push() }
                self.back.extend(self.at.take());
                if self.back.len() > MAX { self.back.remove(0); }
                self.forward.clear();
            }
        }
        self.at = Some(id.to_string());
    }

    /// The document 后退 / 前进 opens: the nearest one `exists` still knows
    /// (the ones gone since are dropped). It counts once `visit` sees it open.
    pub fn target(&mut self, dir: Dir, exists: impl Fn(&str) -> bool) -> Option<String> {
        let at = self.at.clone();
        let list = match dir { Dir::Back => &mut self.back, Dir::Forward => &mut self.forward };
        while list.last().is_some_and(|x| !exists(x) || Some(x) == at.as_ref()) { list.pop(); }
        let to = list.last().cloned()?;
        self.going = Some((dir, to.clone()));
        Some(to)
    }

    #[cfg(test)]
    pub fn can_go(&self, dir: Dir) -> bool {
        !match dir { Dir::Back => &self.back, Dir::Forward => &self.forward }.is_empty()
    }
}

/// ⌘[ / ⌘] (Ctrl+[ / Ctrl+] on Windows and Linux, where Alt+← / Alt+→ work
/// too, kept as written by `shortcuts::pc_binding`). In a board ⌘[ / ⌘] stay
/// 下移一层 / 上移一层: its context is deeper.
/// 上层文件夹: ⌘↑ as in the Finder, Alt+↑ as in Explorer (#641). Typing in a page, ⌘↑ stays the
/// editor's 移到文首 (its context is deeper); the 前往 menu's item works there too.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("cmd-[", GoBack, None), KeyBinding::new("cmd-]", GoForward, None)]);
    cx.bind_keys([KeyBinding::new("cmd-shift-y", crate::shell::GoToday, None), KeyBinding::new("alt-pageup", crate::shell::GoPrevDay, None), KeyBinding::new("alt-pagedown", crate::shell::GoNextDay, None)]);
    #[cfg(target_family = "wasm")]
    { web::listen(cx); crate::web_parts::init(cx); }
    if crate::shortcuts::mac() { cx.bind_keys([KeyBinding::new("cmd-up", GoUp, None)]); }
    else { cx.bind_keys([KeyBinding::new("alt-left", GoBack, None), KeyBinding::new("alt-right", GoForward, None), KeyBinding::new("alt-up", GoUp, None)]); }
}

impl Workspace {
    /// A dialog is open, or a layer holds the keyboard: 后退 / 前进 (keys, menu or mouse) leave the
    /// page behind it alone.
    pub(crate) fn layer_open(&self, window: &Window) -> bool {
        self.search_open || self.palette.is_some() || self.move_dlg.is_some() || self.confirm.is_some() || self.dialog_focus.is_open()
            || window.context_stack().iter().any(|c| LAYERS.iter().any(|l| c.contains(l)))
    }

    /// 后退 / 前进: a document gone from the library (or now a folder) is skipped. On the web the
    /// browser takes the step and its `popstate` comes back here (`go_now`), so the two stay in step.
    pub(crate) fn go(&mut self, dir: Dir, window: &mut Window, cx: &mut Context<Self>) {
        if self.layer_open(window) || (self.tabs_on() && self.tabs.front_pinned()) { return }
        #[cfg(target_family = "wasm")]
        if web::step(dir) { return }
        self.go_now(dir, window, cx);
    }

    /// 上层文件夹: a page's folder, a folder's own folder; a top-level folder (or a file opened from
    /// outside) has none above it.
    pub(crate) fn go_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.layer_open(window) { return }
        let at = match self.view {
            crate::shell::View::Doc => self.current.clone(),
            crate::shell::View::Folder => self.folder_current.clone(),
            _ => None,
        };
        let Some(up) = at.and_then(|id| self.ancestors(&id).last().map(|e| e.id.clone())) else { return };
        self.open(&up, window, cx);
    }

    pub(crate) fn go_now(&mut self, dir: Dir, window: &mut Window, cx: &mut Context<Self>) {
        if self.layer_open(window) || (self.tabs_on() && self.tabs.front_pinned()) { return }
        let entries = &self.entries;
        let Some(id) = self.nav.target(dir, |id| entries.iter().any(|e| e.id == id && e.meta.folder.is_none())) else { return };
        self.open(&id, window, cx);
    }
}

/// The browser's history on the web: the app's entry is numbered by `history.state.quiet`, one more
/// for each new page (`push`); a `popstate` to a lower number is 后退, to a higher one 前进.
#[cfg(target_family = "wasm")]
mod web {
    use crate::nav_history::Dir;
    use std::cell::Cell;
    use wasm_bindgen::{JsCast, JsValue, closure::Closure};
    thread_local! { static AT: Cell<f64> = const { Cell::new(0.) }; static LISTENING: Cell<bool> = const { Cell::new(false) }; }

    fn history() -> Option<web_sys::History> { web_sys::window()?.history().ok() }
    fn state(n: f64) -> JsValue { let o = js_sys::Object::new(); let _ = js_sys::Reflect::set(&o, &"quiet".into(), &n.into()); o.into() }

    pub fn push() {
        let n = AT.get() + 1.;
        if history().is_some_and(|h| h.push_state(&state(n), "").is_ok()) { AT.set(n) }
    }

    /// The browser takes 后退 / 前进 (true): its back only while the app's entries are behind, or it
    /// would leave the app.
    pub fn step(dir: Dir) -> bool {
        let Some(h) = history() else { return false };
        match dir { Dir::Back if AT.get() > 0. => h.back().is_ok(), Dir::Back => true, Dir::Forward => h.forward().is_ok() }
    }

    /// A phone's browser (`theme::compact`): its back is the native app's (`phone_back`).
    fn phone() -> bool { web_sys::window().and_then(|w| w.inner_width().ok()).and_then(|v| v.as_f64()).is_some_and(|w| crate::theme::compact(w as f32)) }

    pub fn listen(cx: &mut gpui::App) {
        if LISTENING.replace(true) { return }
        let (Some(w), Some(h)) = (web_sys::window(), history()) else { return };
        let _ = h.replace_state(&state(0.), "");
        // On a phone an entry of the app's own is always there to take the first back (Android's
        // button, Safari's edge swipe), so it shuts the drawer or goes up rather than leaving.
        if phone() { push() }
        let app = cx.to_async();
        let on = Closure::<dyn FnMut(web_sys::PopStateEvent)>::new(move |e: web_sys::PopStateEvent| {
            let n = js_sys::Reflect::get(&e.state(), &"quiet".into()).ok().and_then(|v| v.as_f64()).unwrap_or(0.);
            let dir = if n < AT.get() { Dir::Back } else if n > AT.get() { Dir::Forward } else { return };
            AT.set(n);
            if phone() {
                if dir == Dir::Forward { return }
                let mut took = false;
                app.update(|cx| for h in crate::app::workspaces(cx).into_iter() {
                    let _ = h.update(cx, |ws, window, cx| took |= ws.phone_back(window, cx));
                });
                // Gone back here: the next back finds the app's entry again. Nothing to go back to
                // at the first entry: the browser leaves, as Android's back leaves an app at its root.
                if took { if AT.get() == 0. { push() } } else if AT.get() == 0. && let Some(h) = history() { let _ = h.back(); }
                return
            }
            app.update(|cx| for h in crate::app::workspaces(cx).into_iter() {
                let _ = h.update(cx, |ws, window, cx| ws.go_now(dir, window, cx));
            });
        });
        let _ = w.add_event_listener_with_callback("popstate", on.as_ref().unchecked_ref());
        on.forget();
    }
}
