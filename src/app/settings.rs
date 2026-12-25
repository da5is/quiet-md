//! The window's side of 设置: the window following preferences as they change (every window's
//! document, its menus, the look of the top-level folder in front), the 设置 view it switches to
//! (`settings::view::SettingsView`, its pages), the sidebar's list of pages beside it and the
//! buttons by the traffic lights, and what the pages ask of it.
use crate::settings::DOC_SIZE_GEN;
use crate::l10n::tr;
use crate::prefs::{Preferences, load, prefs};
use crate::{app::Workspace, shell::View, theme::{self, Theme}, themes, ui};
use crate::design::{Button, Pointer};
use crate::ui::{TitleBarExt, TipExt};
use crate::sidebar as sb;
use gpui::{prelude::FluentBuilder, *};
use crate::prefs::apply;
use crate::settings::{NAV, PENDING_DOC, Page, THEMES_DIR, apply_appearance, check_fonts, sync_dark};
use crate::settings::view::{SettingsAsk, SettingsView};

/// Another top-level folder came to the front: its own look (theme, document font,
/// themes folder) takes over in every window. Changing look between top-level folders is
/// meant (W21).
pub(crate) fn top_switched(cx: &mut App) {
    let before = prefs();
    load();
    let now = prefs();
    if (now.theme_id(), &now.doc_family) == (before.theme_id(), &before.doc_family) && themes::dir() == *THEMES_DIR.lock().unwrap() { return }
    *THEMES_DIR.lock().unwrap() = themes::dir();
    crate::disk_watch::look_again();
    themes::load(&now.theme_id(), themes::all_loaded(), || cx.text_system().all_font_names());
    check_fonts(cx);
    for w in cx.windows() {
        if let Some(h) = crate::app::Win::of(w, cx) { let _ = h.update(cx, |ws, _, cx| refresh_all(ws, cx)); }
    }
}
/// A downloadable font arrived or failed (`font_downloads::Changed`, every
/// window): a pending pick takes effect or is dropped with a toast (the font
/// in use stays); the document font in use starts drawing in it.
pub fn font_changed(cx: &mut App) {
    use crate::font_downloads as fd;
    let c = cx.global::<fd::Changed>().clone();
    let Some(e) = fd::entry(&c.id) else { return };
    let pending = { let mut p = PENDING_DOC.lock().unwrap(); if p.as_deref() == Some(c.id.as_str()) { p.take() } else { None } };
    let uses = prefs().doc_family.eq_ignore_ascii_case(&e.family);
    let ws = cx.active_window().or_else(|| cx.windows().first().copied()).and_then(|w| crate::app::Win::of(w, cx));
    // Picked from a cache that turned out damaged: download it after all.
    if !c.ok && c.error.is_none() && pending.is_some() {
        *PENDING_DOC.lock().unwrap() = pending;
        fd::want(&c.id, fd::Mode::Now);
        return;
    }
    if !c.ok {
        if pending.is_some() && let Some(w) = ws {
            let msg = crate::localized_format!("{} 下载失败，继续使用原来的字体：{}", "Downloading {} failed; the current font stays: {}", e.name(), c.error.clone().unwrap_or_default());
            let _ = w.update(cx, |ws, _, cx| ws.show_toast_kind(ui::ToastKind::Error, &msg, cx));
        }
        return;
    }
    if !(uses || pending.is_some()) { return }
    // Xiaolai registers when a board first needs it; as a document font, now.
    fd::register(&e.id, cx.text_system());
    crate::fonts::added(&e.family);
    let family = e.family.clone();
    match (pending, ws) {
        (Some(_), Some(w)) => { let _ = w.update(cx, |ws, _, cx| ws.set_pref(|p| p.doc_family = family, cx)); }
        _ => {
            crate::fonts::probe(&family, cx);
            themes::set_doc_font(&family);
            for w in cx.windows() {
                if let Some(h) = crate::app::Win::of(w, cx) { let _ = h.update(cx, |ws, _, cx| refresh_all(ws, cx)); }
            }
        }
    }
}
/// The app coming forward: preferences `quiet settings --set` wrote meanwhile take over (and
/// aren't overwritten by the next change made here).
pub(crate) fn reread(this: &mut Workspace, cx: &mut Context<Workspace>) {
    if !crate::prefs::written_elsewhere() { return }
    let old = prefs();
    load();
    let p = prefs();
    if (p.vim, p.vim_ime) != (old.vim, old.vim_ime) && let Some(ed) = &this.editor { ed.update(cx, |e, cx| e.vim_pref_changed(cx)); }
    if (p.spell_check, p.grammar_check, &p.spell_lang) != (old.spell_check, old.grammar_check, &old.spell_lang) { crate::spelling::bump(); }
    if p.typewriter != old.typewriter && let Some(ed) = &this.editor { ed.update(cx, |e, cx| e.typewriter_changed(cx)); }
    refresh_all(this, cx);
}
/// The preferences changed (`prefs::set`, observed from the start): the app follows, and each
/// window, its document in front.
pub(crate) fn prefs_changed(cx: &mut App) {
    let (old, p) = { let c = cx.global::<crate::prefs::Changed>(); (c.old.clone(), c.new.clone()) };
    // 匿名使用统计 off: forget the app's id and waiting days.
    if old.usage_stats() && !p.usage_stats() { crate::usage::forget(); }
    if p.appearance != old.appearance { apply_appearance(&p.appearance); }
    if p.close_to_tray != old.close_to_tray { crate::tray::sync(); }
    if p.doc_family != old.doc_family { crate::fonts::probe(&p.doc_family, cx); }
    if p.ui_family != old.ui_family { crate::fonts::probe(&p.ui_family, cx); }
    if p.code_family != old.code_family { crate::fonts::probe(&p.code_family, cx); }
    if p.fallback_family != old.fallback_family { crate::fonts::probe(&p.fallback_family, cx); }
    let spelling_changed = (p.spell_check, p.grammar_check, &p.spell_lang) != (old.spell_check, old.grammar_check, &old.spell_lang);
    if spelling_changed { crate::spelling::bump(); }
    let redraw = p.theme_id() != old.theme_id() || p.lang() != old.lang() || p.doc_family != old.doc_family || p.doc_size != old.doc_size || p.line_height != old.line_height || p.para_gap != old.para_gap || p.first_line_indent != old.first_line_indent || p.title_size != old.title_size || p.page_width != old.page_width || p.code_family != old.code_family || p.fallback_family != old.fallback_family || p.ui_family != old.ui_family || spelling_changed || sync_dark(cx);
    for w in cx.windows() {
        let Some(h) = crate::app::Win::of(w, cx) else { continue };
        let _ = h.update(cx, |ws, _, cx| {
            if let Some(ed) = ws.editor.clone() {
                if (p.vim, p.vim_ime) != (old.vim, old.vim_ime) { ed.update(cx, |e, cx| e.vim_pref_changed(cx)); }
                if p.typewriter != old.typewriter { ed.update(cx, |e, cx| e.typewriter_changed(cx)); }
                if p.paragraph_focus != old.paragraph_focus { ed.update(cx, |_, cx| cx.notify()); }
            }
            cx.notify();
        });
    }
    if redraw {
        for w in cx.windows() {
            if let Some(h) = crate::app::Win::of(w, cx) { let _ = h.update(cx, |ws, _, cx| refresh(ws, cx)); }
        }
        crate::app::set_menus(cx);
        cx.refresh_windows();
    }
}
/// Redraw every window's document after the theme or language changed.
fn refresh(ws: &mut Workspace, cx: &mut Context<Workspace>) {
    let filter = ws.settings.read(cx).settings_filter.clone();
    filter.update(cx, |f, cx| { f.placeholder_color = Theme::text_disabled(); f.set_placeholder(tr("搜索快捷键", "Search shortcuts"), cx) });
    ws.search.update(cx, |f, _| f.placeholder_color = Theme::text_disabled());
    if let Some(editor) = &ws.editor {
        editor.update(cx, |e, cx| { e.cache.borrow_mut().clear(); e.refresh_theme(); cx.notify(); });
    }
    cx.notify();
}
pub(crate) fn refresh_all(this: &mut Workspace, cx: &mut Context<Workspace>) {
    refresh(this, cx);
    // The other windows. Skip this workspace, and never read a window that is
    // mid-update (the one a click came from): GPUI panics on that, so ask
    // `is_active` first, which is None for a window on the update stack.
    let me = cx.entity_id();
    for w in cx.windows() {
        if let Some(h) = crate::app::Win::of(w, cx)
            && h.is_active(cx).is_some()
            && h.entity(cx).is_ok_and(|e| e.entity_id() != me)
        {
            let _ = h.update(cx, |ws, _, cx| refresh(ws, cx));
        }
    }
    crate::app::set_menus(cx);
    cx.refresh_windows();
}
/// Theme files are watched: saving one in an editor redraws at once. One watch for the app, every
/// window redrawn (#497: through `disk_watch`; where the system can't report changes, a look every
/// 0.8 s as before).
pub(crate) fn watch_themes(cx: &mut Context<Workspace>) {
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if STARTED.swap(true, std::sync::atomic::Ordering::Relaxed) { return }
    let mut last = themes::stamp();
    let mut watch = crate::disk_watch::Watch::default();
    cx.spawn(async move |_, cx| loop {
        // The folder may not be there yet (no theme of the user's): its parent says when it is.
        // It moves with the top-level folder in front, which wakes the loop (`disk_watch::look_again`).
        let dir = themes::dir();
        let target = if dir.exists() { Some(dir) } else { dir.parent().map(|p| p.to_path_buf()) };
        watch.follow(target.map(|path| crate::disk_watch::Target { path, deep: false }).into_iter().collect());
        watch.wait((!watch.covers()).then_some(std::time::Duration::from_millis(800)), cx.background_executor()).await;
        let now = cx.background_executor().spawn(async { themes::stamp() }).await;
        if now == last { continue }
        last = now;
        cx.update(|cx| for w in crate::app::workspaces(cx).into_iter() { let _ = w.update(cx, |w, _, cx| w.reload_themes(cx)); });
    }).detach();
}

impl Workspace {
    /// Change preferences and refresh what depends on them.
    /// 正文字号's stepper moved to `pref`: the note and the sample redraw at once; the preferences and
    /// the folder's look are written when the steps stop for half a second, not at every step.
    pub(crate) fn set_doc_size_soon(&mut self, pref: String, cx: &mut Context<Self>) {
        let mut p = prefs();
        p.doc_size = pref.clone();
        apply(p);
        refresh_all(self, cx);
        cx.notify();
        let turn = DOC_SIZE_GEN.with(|g| { g.set(g.get() + 1); g.get() });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
            let _ = this.update(cx, |w, cx| if DOC_SIZE_GEN.with(|g| g.get()) == turn { w.set_pref(|p| p.doc_size = pref, cx) });
        }).detach();
    }

    pub(crate) fn set_pref(&mut self, f: impl FnOnce(&mut Preferences), cx: &mut Context<Self>) {
        if let Err(e) = crate::prefs::set(f, cx) { return self.show_toast_kind(ui::ToastKind::Error, &format!("{}: {e}", tr("设置保存失败", "Saving settings failed")), cx) }
        cx.notify();
    }

    pub(crate) fn reload_themes(&mut self, cx: &mut Context<Self>) {
        themes::load(&prefs().theme_id(), themes::all_loaded(), || cx.text_system().all_font_names());
        refresh_all(self, cx);
    }

    /// The 设置 view and what its pages ask of the window (`SettingsAsk`).
    pub(crate) fn settings_view(store: crate::shared_store::SharedStore, focus: FocusHandle, track: std::rc::Rc<dyn Fn(&'static str) -> AnyElement>, window: &mut Window, cx: &mut Context<Self>) -> (Entity<SettingsView>, Subscription) {
        let me = cx.entity().downgrade();
        let nav_ws = me.clone();
        let host = crate::settings::view::Host {
            nav: std::rc::Rc::new(move |_, cx| nav_ws.update(cx, |w, cx| w.tabs.corner.get().then(|| w.header_navigation(cx))).ok().flatten()),
            track,
            cloud: crate::cloud::ui::act::on(),
            sync_sections: std::rc::Rc::new(|_| vec![]),
        };
        let view = cx.new(|cx| SettingsView::new(store, focus, host, window, cx));
        let sub = cx.subscribe_in(&view, window, Self::settings_ask);
        (view, sub)
    }

    fn settings_ask(&mut self, _: &Entity<SettingsView>, ask: &SettingsAsk, window: &mut Window, cx: &mut Context<Self>) {
        match ask {
            SettingsAsk::Close => self.close_settings(cx),
            SettingsAsk::Open(p) => self.open_settings(*p, cx),
            SettingsAsk::Trash => { self.show_view(View::Trash, cx); self.trash_from_settings = true; }
            SettingsAsk::Rollback(v) => { self.confirm = Some(crate::app::Confirm::Rollback(v.clone())); cx.notify() }
            SettingsAsk::Hotkeys => { crate::app::quick_note::register(cx); }
            SettingsAsk::AddFolder => self.open_folder_dialog(window, cx),
            SettingsAsk::ImportGuides => self.import_guides(window, cx),
            SettingsAsk::DocSize(pref) => self.set_doc_size_soon(pref.clone(), cx),
            SettingsAsk::Refresh => refresh_all(self, cx),
        }
    }

    /// A shortcut being recorded is let go; the system-wide ones come back at once (the window may
    /// be closing).
    pub(crate) fn cancel_shortcut_recording(&mut self, cx: &mut Context<Self>) {
        if self.settings.read(cx).shortcut_recording.is_none() { return }
        self.settings.update(cx, |s, cx| s.cancel_shortcut_recording(cx));
        crate::app::quick_note::register(cx);
    }

    pub(crate) fn open_settings(&mut self, page: Page, cx: &mut Context<Self>) {
        // Coming into 设置 opens a phone's on its list (`show_view`); a page asked for opens on that page.
        let switching = self.view != View::Settings || self.settings.read(cx).settings_page != page;
        if self.view != View::Settings { self.show_view(View::Settings, cx); }
        self.settings.update(cx, |s, cx| s.open(page, switching, cx));
        cx.notify();
    }

    pub(crate) fn render_settings_sidebar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        crate::devtools::rows_begin(window);
        let current = (self.view == View::Settings).then_some(self.settings.read(cx).settings_page);
        let in_trash = self.view == View::Trash;
        let nav_row = |page: Option<Page>, cx: &mut Context<Self>| {
            let on = if page.is_some() { page == current } else { in_trash };
            let (title, icon) = page.map_or((tr("回收站", "Trash"), "bin"), |p| (p.title(), p.icon()));
            // one tab stop for the pages, ↑ ↓ moving through them (Radix's vertical Tabs, `focus::Roving`)
            crate::design::focus::focusable(div().id(SharedString::from(format!("settings-nav-{page:?}"))).h(px(sb::ROW_H)).flex().items_center().pl(px(6.)).pr(px(4.)).rounded(px(sb::ROW_R))
                .relative().children(crate::devtools::row_probe(title))
                .text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).cursor_default()
                .when(on, |d| d.bg(Theme::sidebar_selected()).text_color(Theme::text()))
                .when(!on, |d| d.text_color(Theme::sidebar_text()).hover(|s| s.bg(Theme::sidebar_hover())))
                .child(div().size(px(20.)).flex_none().flex().items_center().justify_center().mr(px(9.)).child(ui::icon(icon, sb::ROW_ICON, Theme::icon())))
                .child(title), sb::ROW_R).picked(on)
                .on_click(cx.listener(move |w, _, _, cx| match page { Some(p) => w.open_settings(p, cx), None => w.show_view(View::Trash, cx) }))
        };
        div().w(px(self.sidebar_w(window))).h_full().flex_none().flex().flex_col().text_color(Theme::text()).font_family(theme::ui_family())
            // The document sidebar's header, 返回 where 添加文件夹 is: the toggle doesn't move.
            .child(self.sidebar_header(Some(crate::ui::header_icon("settings-back", "arrow-left").relative().child(self.folder_page.read(cx).track("settings-back")).tip(tr("返回", "Back"), Some("Esc"))
                .on_click(cx.listener(|w, _, _, cx| w.close_settings(cx)))), cx))
            // The document sidebar's rhythm: 设置 sits where the first folder's heading does, a
            // row right under the bar, and the rows follow `ROW_GAP` apart.
            .child(div().px(px(sb::SB_X)).flex().flex_col().gap(px(sb::ROW_GAP))
                .child(div().h(px(sb::ROW_H)).flex().items_center().pl(px(4.))
                    .child(div().px(px(4.)).text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).font_weight(FontWeight::SEMIBOLD).text_color(Theme::sidebar_section()).child(tr("设置", "Settings"))))
                .child(crate::design::focus::Roving::new("settings-nav", div().flex().flex_col().gap(px(sb::ROW_GAP)).children(NAV.iter().filter(|p| !(cfg!(mobile) && **p == Some(Page::Agents))).map(|p| nav_row(*p, cx)).collect::<Vec<_>>())).picks()))
            .into_any_element()
    }

    /// With the sidebar hidden: 展开侧栏 where the document page's waits by the traffic lights,
    /// alone, as there.
    pub(crate) fn header_navigation(&self, cx: &mut Context<Self>) -> AnyElement {
        // A phone's 回收站 opened from 设置's list: 返回 to it, as 设置's own pages have.
        if crate::design::touch() && self.view == View::Trash && self.trash_from_settings {
            return div().flex().items_center().ml(px(sb::TOUCH_BUTTON_X - theme::traffic_lights_w()))
                .child(Button::ghost("trash-back").icon("arrow-left").no_drag().tip(tr("返回", "Back"), None)
                    .on_click(cx.listener(|w, _, _, cx| w.close_settings(cx))))
                .into_any_element();
        }
        let open = self.sidebar_open;
        // Touch: the button's glyph on the drawer's icon column, as on the document's bar.
        div().flex().items_center().ml(px(if crate::design::touch() { sb::TOUCH_BUTTON_X - theme::traffic_lights_w() } else { 4. })).gap(px(crate::design::HEADER_ACTIONS_GAP))
            .child(if crate::design::touch() { Button::ghost("settings-collapse").icon(sb::toggle_glyph(open)).no_drag() } else { crate::ui::sidebar_opener("settings-collapse") }
                .tip(if open { tr("收起侧栏", "Hide sidebar") } else { tr("展开侧栏", "Show sidebar") }, Some(crate::shortcuts::hint("workspace::ToggleSidebar", "⌘ + ⌥ + B")))
                .on_click(cx.listener(|w, _, _, cx| { let open = !w.sidebar_open; w.set_sidebar(open, cx); })))
            // no 返回 beside it: it sits where the document sidebar's 添加文件夹 does, and that hides
            // with the sidebar too, so the toggle stays the only thing by the traffic lights (Esc goes back)
            .into_any_element()
    }

    /// Back to where 设置 was opened from: the document, a folder's page or
    /// the default page (that one too when what it was is gone).
    pub(crate) fn close_settings(&mut self, cx: &mut Context<Self>) {
        // One of 同步's own pages (Esc, a phone's 返回): back to its home first.
        let (page, index, phone) = { let s = self.settings.read(cx); (s.settings_page, s.settings_index, s.settings_phone.get()) };
        if self.view == View::Settings && page == Page::Sync && crate::cloud::Cloud::view(cx).sub.is_some() {
            crate::cloud::Cloud::set_view(cx, |v| v.sub = None);
            self.settings.update(cx, |s, cx| { s.pref_menu = None; cx.notify() });
            return cx.notify();
        }
        // 回收站 opened from a phone's 设置 list: back to that list.
        if self.view == View::Trash && self.trash_from_settings { self.trash_from_settings = false; self.settings.update(cx, |s, _| s.settings_index = true); return self.show_view(View::Settings, cx) }
        // A phone's page: back to 设置's list first.
        if self.view == View::Settings && !index && phone {
            self.settings.update(cx, |s, cx| s.back_to_index(cx));
            cx.notify();
            return
        }
        let back = match self.settings_from {
            View::Doc if self.editor.is_some() && self.current.is_some() => View::Doc,
            View::Folder if self.folder_current.is_some() => View::Folder,
            _ => View::Default,
        };
        // back to an open 画板: the keys are its again (its tool letters waited for a click on it)
        if back == View::Doc && let Some(b) = self.editor.as_ref().and_then(|e| e.read(cx).board_view()) { b.update(cx, |b, cx| { b.refocus = true; cx.notify() }); }
        self.show_view(back, cx);
    }
}

/// The header's update button, only once a new version has downloaded and
/// verified in the background (update.rs): a small green disc with a white
/// arrow, the size of the header's icon buttons, and one click restarts into
/// it. Over the sidebar, beside its buttons; with the sidebar hidden, by the
/// button that shows it again. While the helper waits for Quiet to quit, the
/// arrow turns into a spinner. The download itself stays out of sight.
pub(crate) fn update_pill(cx: &mut Context<Workspace>) -> Option<AnyElement> {
    use crate::design::{color, Spinner};
    use crate::update::State;
    // iOS and Android update through their stores
    if cfg!(mobile) { return None }
    let state = crate::update::state(cx);
    let tip = match &state {
        State::Ready(m, _) => crate::localized_format!("重启以升级到 {}", "Restart to update to {}", m.version),
        State::Installing(m) => crate::localized_format!("Quiet 退出后安装 {}", "{} installs when Quiet quits", m.version),
        _ => return None,
    };
    let busy = matches!(state, State::Installing(_));
    let disc = div().size(px(20.)).flex_none().rounded_full().flex().items_center().justify_center().bg(color::success())
        .when(busy, |d| d.opacity(0.6).child(Spinner::new(14.).color(color::success_foreground()).id("update-busy")))
        .when(!busy, |d| d.child(crate::ui::icon("update-arrow", 12., color::success_foreground())));
    Some(div().id("update-pill").no_drag().size(px(crate::design::HEADER_ACTIONS_H)).flex_none().flex().items_center().justify_center()
        .when(!busy, |d| d.cursor_control().hover(|s| s.opacity(0.9)))
        .child(disc)
        .children(crate::devtools::anchor_probe("update-pill"))
        .tip(&tip, None)
        .on_click(move |_, _, cx| if let State::Ready(..) = &state { crate::update::install(cx) })
        .into_any_element())
}
