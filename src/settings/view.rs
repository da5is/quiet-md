//! 设置's pages and their menus, an entity of its own: the window shows it while 设置 is in front
//! and keeps which view that is, the sidebar's list of pages beside it and the window's buttons
//! by the traffic lights (`Host`); what a page asks of the window comes back as `SettingsAsk`.
use crate::settings::{DOC_CUSTOM, GAP_CUSTOM, LINE_CUSTOM};
use crate::design::rows::NARROW;
use crate::l10n::{Lang, lang, tr, label, diagnostic};
use crate::prefs::{typewriter, paragraph_focus, browsers, Preferences, prefs};
use crate::{theme::{self, Theme}, themes, ui};
use crate::design::{Select, SelectEvent, SelectItem, SelectList, Button, ButtonSize, Field, FieldSize, MenuItem, MenuLabel, Popover, Segment, Segmented, menu};
use crate::ui::{TitleBarExt, TipExt};
use crate::input::TextFieldEvent;
use gpui::{prelude::FluentBuilder, *};
use crate::prefs::{page_width_of, title_mode_of};
use crate::settings::{Choice, DOWNLOAD, FontMenu, FontTarget, PAGE_S, PENDING_DOC, Page, REPO, SITE, THEME_CSS, about_icon, badge, button, folded, font_choices, font_info, font_sample, key_family, link_button, open_in_editor, phone, popup_button, pref_title, sample_page, sheet_rows};
use crate::design::rows::{COLUMN_W, desc, group, row, switch};
use std::rc::Rc;
use std::sync::atomic::AtomicU32;

/// 版本历史: snapshots kept per document (1–30), as the library says, for every window's page.
pub(crate) static HISTORY_LIMIT: AtomicU32 = AtomicU32::new(10);

/// What a page asks of the window it is in.
pub(crate) enum SettingsAsk {
    /// 返回: back to where 设置 was opened from (a phone's page: to its list).
    Close,
    /// A phone's list: this page, or 回收站.
    Open(Page),
    Trash,
    /// The window asks first: 保存本机历史版本 off, 清除本机历史版本 (how many, how big), 回到上一版.
    HistoryOff,
    ClearHistory(usize, u64),
    Rollback(String),
    /// The system-wide shortcuts registered again, as they are now.
    Hotkeys,
    /// 保存本机历史版本 on.
    KeepHistory,
    /// 添加文件夹 (设置 › 同步).
    AddFolder,
    /// 开始指南 › 重新导入.
    ImportGuides,
    /// 正文字号's − / +: the note redraws at once, the size is saved when the steps stop.
    DocSize(String),
    /// A look shown for now (a font under the pointer): every window's document redraws.
    Refresh,
}

/// What the window lends its 设置: drawn by it, or done by it.
pub(crate) struct Host {
    /// The window's own buttons by the traffic lights, when its header has that corner.
    pub nav: Rc<dyn Fn(&mut Window, &mut App) -> Option<AnyElement>>,
    /// Where an element was drawn, under this name, for scripts.
    pub track: Rc<dyn Fn(&'static str) -> AnyElement>,
    /// 同步's buttons and menus (`cloud::ui::Act`).
    pub cloud: crate::cloud::ui::OnAct,
    /// Sections other features add below 同步's own, on its home only (a service's own sync).
    pub sync_sections: Rc<dyn Fn(&mut App) -> Vec<AnyElement>>,
}

pub(crate) struct SettingsView {
    pub(crate) settings_page: Page,
    /// A phone's 设置 shows its list of sections (iOS's Settings) until one is picked.
    pub(crate) settings_index: bool,
    /// Whether 设置 was last drawn at a phone's width (its 返回 goes to the list first).
    pub(crate) settings_phone: std::cell::Cell<bool>,
    pub(crate) settings_scroll: ScrollHandle,
    /// 外观's theme dropdown while open: the theme its preview shows.
    pub(crate) theme_menu: Option<String>,
    /// 通用's language dropdown while open: the highlighted language.
    pub(crate) lang_menu: Option<Lang>,
    /// 通用's other dropdowns (快捷新建, 网页搜索, 打开链接) and 同步's ⋯: the open one, and where each
    /// button was drawn last frame.
    pub(crate) pref_menu: Option<PrefMenu>,
    pub(crate) pref_anchors: Rc<std::cell::RefCell<std::collections::HashMap<SharedString, Bounds<Pixels>>>>,
    /// 外观's font list while open (its search field lives in here), and where each of its
    /// buttons was drawn last frame.
    pub(crate) font_menu: Option<FontMenu>,
    pub(crate) font_anchors: Rc<std::cell::RefCell<std::collections::HashMap<&'static str, Bounds<Pixels>>>>,
    /// 快捷键's filter field.
    pub(crate) settings_filter: Entity<crate::design::Input>,
    /// 设置 › 快速笔记's 子文件夹 and 名称格式, saved as they are typed.
    pub(crate) quick_path_field: Entity<crate::design::Input>,
    pub(crate) quick_name_field: Entity<crate::design::Input>,
    /// 设置 › 网络与隐私 › 网络代理, saved as typed once it reads as a proxy's address.
    #[cfg(not(any(mobile, target_family = "wasm")))]
    picgo_field: Entity<crate::design::Input>,
    pub(crate) sync_proxy_field: Entity<crate::design::Input>,
    /// 你的资料 › 昵称.
    pub(crate) profile_name_field: Entity<crate::design::Input>,
    /// 你的资料 › 头像: the picture being cut (`profile_ui::AvatarCrop`).
    pub(crate) avatar_crop: Option<crate::profile_ui::AvatarCrop>,
    pub(crate) shortcut_recording: Option<String>,
    pub(crate) shortcut_strokes: Vec<String>,
    /// The failed change: (action, message); an empty action is page-wide.
    pub(crate) shortcut_error: Option<(String, String)>,
    pub(crate) store: crate::shared_store::SharedStore,
    /// The window's own keys, back to which a closed list or a recording goes.
    pub(crate) focus: FocusHandle,
    pub(crate) window: AnyWindowHandle,
    pub(crate) host: Host,
    pub(crate) _subs: Vec<Subscription>,
}

impl EventEmitter<SettingsAsk> for SettingsView {}

impl SettingsView {
    pub(crate) fn new(store: crate::shared_store::SharedStore, focus: FocusHandle, host: Host, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings_filter = cx.new(|cx| { let mut f = crate::design::Input::new(tr("搜索快捷键", "Search shortcuts"), window, cx); f.placeholder_color = Theme::text_disabled(); f });
        let mut quick_field = |placeholder: &'static str, text: &str, cx: &mut Context<Self>| cx.new(|cx| {
            let mut f = crate::design::Input::new(placeholder, window, cx);
            f.placeholder_color = Theme::text_disabled();
            f.set_text(text, cx);
            f
        });
        let p = prefs();
        let (quick_path_field, quick_name_field) = (quick_field("YYYY/MM", &p.quick_note_path, cx), quick_field("YYYYMMDD", &p.quick_note_name, cx));
        #[cfg(not(any(mobile, target_family = "wasm")))]
        let picgo_field = quick_field(crate::editor::picgo::DEFAULT, &p.picgo_endpoint, cx);
        let sync_proxy_field = quick_field(tr("跟随系统", "System"), &p.sync_proxy, cx);
        let profile_name_field = quick_field(Box::leak(fdl_core::comments::system_author().into_boxed_str()), &p.profile_name, cx);
        HISTORY_LIMIT.store(store.history_limit(), std::sync::atomic::Ordering::Relaxed);
        let _subs = vec![
            cx.subscribe(&settings_filter, |_, _, ev: &TextFieldEvent, cx| if matches!(ev, TextFieldEvent::Changed) { cx.notify(); }),
            cx.subscribe(&quick_path_field, |w, f, ev: &TextFieldEvent, cx| if matches!(ev, TextFieldEvent::Changed) { let t = f.read(cx).text.clone(); w.set_pref(|p| p.quick_note_path = t, cx); }),
            cx.subscribe(&quick_name_field, |w, f, ev: &TextFieldEvent, cx| if matches!(ev, TextFieldEvent::Changed) { let t = f.read(cx).text.clone(); w.set_pref(|p| p.quick_note_name = t, cx); }),
            cx.subscribe(&profile_name_field, |w, f, ev: &TextFieldEvent, cx| if matches!(ev, TextFieldEvent::Changed) { let t = f.read(cx).text.trim().to_string(); w.set_pref(|p| p.profile_name = t, cx); crate::profile::sync_person(); }),
            #[cfg(not(any(mobile, target_family = "wasm")))]
            cx.subscribe(&picgo_field, |w, f, ev: &TextFieldEvent, cx| if matches!(ev, TextFieldEvent::Changed) {
                let endpoint = f.read(cx).text.trim().to_string();
                w.set_pref(|p| p.picgo_endpoint = endpoint, cx);
            }),
            cx.subscribe(&sync_proxy_field, |w, f, ev: &TextFieldEvent, cx| if matches!(ev, TextFieldEvent::Changed) { w.proxy_typed(f.read(cx).text.trim().to_string(), cx) }),
            cx.observe_global::<crate::font_downloads::Tick>(|w, cx| if w.font_menu.is_some() { cx.notify() }),
        ];
        SettingsView {
            settings_page: Default::default(), settings_index: true, settings_phone: std::cell::Cell::new(false), settings_scroll: ScrollHandle::new(),
            theme_menu: None, lang_menu: None,
            pref_menu: None, pref_anchors: Default::default(), font_menu: None, font_anchors: Default::default(),
            #[cfg(not(any(mobile, target_family = "wasm")))]
            picgo_field,
            settings_filter, quick_path_field, quick_name_field, sync_proxy_field, profile_name_field, avatar_crop: None,
            shortcut_recording: None, shortcut_strokes: vec![], shortcut_error: None,
            store, focus, window: window.window_handle(), host, _subs,
        }
    }

    /// `page` opened (from the sidebar, a link, a phone's list): on its top, nothing open on it.
    pub(crate) fn open(&mut self, page: Page, switching: bool, cx: &mut Context<Self>) {
        self.cancel_shortcut_recording(cx);
        self.settings_page = page;
        self.settings_index = false;
        // 同步 opens on its home, not on the page it was left on
        if page == Page::Sync { crate::cloud::Cloud::set_view(cx, |v| v.sub = None); }
        if page == Page::Changelog && switching { crate::releases::reset_page(); }
        self.theme_menu = None;
        self.lang_menu = None;
        self.pref_menu = None;
        self.settings_scroll.set_offset(point(px(0.), px(0.)));
        self.shortcut_error = None;
        cx.notify();
    }

    /// Every dropdown and list on the pages closed.
    pub(crate) fn close_menus(&mut self, cx: &mut Context<Self>) {
        self.theme_menu = None;
        self.lang_menu = None;
        self.pref_menu = None;
        self.close_font_menu(cx);
    }

    /// A phone's page: back to 设置's list.
    pub(crate) fn back_to_index(&mut self, cx: &mut Context<Self>) {
        self.cancel_shortcut_recording(cx);
        self.close_menus(cx);
        self.settings_index = true;
        self.settings_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    /// Keys while a ⋯ actions menu is open: ↑ ↓, ↩ picks, Esc closes it; true when used. The
    /// dropdowns (`design::Select`) take their own on their trigger.
    pub(crate) fn menu_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        self.pref_menu.is_some() && self.pref_menu_key(key, cx)
    }

    pub(crate) fn set_pref(&mut self, f: impl FnOnce(&mut Preferences), cx: &mut Context<Self>) {
        if let Err(e) = crate::prefs::set(f, cx) { return self.show_toast_kind(ui::ToastKind::Error, &format!("{}: {e}", tr("设置保存失败", "Saving settings failed")), cx) }
        cx.notify();
    }

    pub(crate) fn show_toast_kind(&self, kind: ui::ToastKind, msg: &str, cx: &mut App) { self.show_toast_with(crate::design::Toast::new(kind, msg.to_string()), cx) }
    pub(crate) fn show_toast_with(&self, t: crate::design::Toast, cx: &mut App) { crate::design::toast::show(self.window, t, cx) }

    fn reload_themes(&mut self, cx: &mut Context<Self>) {
        themes::load(&prefs().theme_id(), themes::all_loaded(), || cx.text_system().all_font_names());
        cx.emit(SettingsAsk::Refresh);
    }
}

impl Render for SettingsView {
    /// The page, then its menus over it.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.render_settings(window, cx);
        let menus = [self.render_theme_menu(window, cx), self.render_lang_menu(window, cx), self.render_pref_menu(window, cx), self.render_font_menu(window, cx), self.render_avatar_crop(cx)];
        div().flex_1().min_w_0().h_full().flex().child(page).children(menus.into_iter().flatten())
    }
}

/// An open dropdown on 通用 (see `SettingsView::select`): its choices, which one
/// is picked and which is highlighted, and what picking one does.
pub struct PrefMenu {
    id: SharedString,
    labels: Vec<SharedString>,
    /// A list of actions (a folder's ⋯), not a choice: no checks, and this one in red.
    actions: Option<Option<usize>>,
    selected: usize,
    focused: usize,
    on: std::rc::Rc<dyn Fn(&mut SettingsView, usize, &mut Context<SettingsView>)>,
}

impl PrefMenu {
    /// A list of actions (a ⋯), `danger` in red; `on` gets the index picked.
    pub(crate) fn actions(id: SharedString, labels: Vec<SharedString>, danger: Option<usize>, on: std::rc::Rc<dyn Fn(&mut SettingsView, usize, &mut Context<SettingsView>)>) -> Self {
        PrefMenu { id, labels, actions: Some(danger), selected: usize::MAX, focused: 0, on }
    }
    pub(crate) fn id(&self) -> &SharedString { &self.id }
}

/// A font row: its name (the interface's face), a sample in its own face
/// (下载后可预览 for a download not here yet), what it is (西文, 繁体为主 …,
/// 试用), then a check when in use, a download's size or progress, its
/// delete button, and the star that keeps it in 收藏.
/// `key` / `row` / `target`: what hovering previews and a click picks.
#[allow(clippy::too_many_arguments)]
fn font_row(family: &str, dl: Option<&'static str>, flat: bool, g: SharedString, focused: bool, current: &str, (key, row, target): (String, usize, FontTarget), cx: &mut Context<SettingsView>) -> Div {
    use crate::font_downloads as fd;
    let e = dl.and_then(fd::entry);
    let zh = matches!(lang(), Lang::Zh | Lang::ZhTw);
    let info = font_info(family, e);
    let small = |t: String| div().flex_none().text_size(px(crate::design::geo().text_xs)).text_color(crate::design::color::muted_foreground()).child(t);
    let tag = |t: &str| crate::design::Badge::secondary(t.to_string());
    let here = e.is_none_or(|e| fd::on_disk(&e.id) || crate::fonts::installed(&e.family, cx) && !fd::registered(&e.id));
    let drawable = e.is_none_or(|e| crate::fonts::installed(&e.family, cx) || fd::fonts(&e.id).is_some() && fd::register(&e.id, cx.text_system()));
    let mut tags: Vec<&str> = vec![];
    if zh && !info.class.cjk() && info.han < 0.2 && !folded(&info, lang()) && (flat || info.class == crate::font_classes::Class::Mono) { tags.push(tr("西文", "Latin")); }
    if lang() == Lang::Zh && info.partial_han() { tags.push(if info.trad { tr("繁体为主", "Traditional") } else { tr("部分中文", "Partial Chinese") }); }
    if e.is_some_and(|e| e.trial) { tags.push(tr("试用", "Trial")); }
    let picked = family.eq_ignore_ascii_case(current);
    let status = match e {
        Some(e) if fd::pending(&e.id) => small(format!("{:.0}%", fd::progress(&e.id) * 100.)).into_any_element(),
        Some(e) if !here => {
            let mb = e.size() as f64 / 1e6;
            div().flex_none().flex().items_center().gap(px(4.)).child(small(if mb < 10. { format!("{mb:.1} MB") } else { format!("{mb:.0} MB") }))
                .child(crate::design::icon("download", 14., crate::design::color::muted_foreground())).into_any_element()
        }
        _ => div().flex_none().w(px(16.)).flex().justify_center().when(picked, |d| d.child(crate::design::icon("check", 14., crate::design::color::foreground()))).into_any_element(),
    };
    let fav = prefs().font_favorites.iter().any(|f| f.eq_ignore_ascii_case(family));
    let label: SharedString = e.map_or_else(|| family.to_string(), |e| e.name().to_string()).into();
    let sample = if drawable { div().font_family(SharedString::from(family.to_string())).text_color(crate::design::color::muted_foreground()).child(font_sample()) }
        else { div().text_color(crate::design::color::disabled()).child(tr("下载后可预览", "Preview after download")) };
    let (del, star) = (dl.map(str::to_string), family.to_string());
    let hover_key = key.clone();
    div().w_full().flex().flex_col().relative().children(crate::devtools::row_probe(label.clone())).child(MenuItem::new(g.clone()).selected(focused)
        // Touch: a tap's pointer would preview the font under it; a tap picks.
        .on_hover(cx.listener(move |w, hovered: &bool, _, cx| if *hovered && !crate::design::touch() { w.preview_font(hover_key.clone(), row, cx) }))
        .on_click(cx.listener(move |w, _, window, cx| w.pick_font(key.clone(), target, window, cx)))
        .child(div().flex_none().w(px(if crate::design::touch() { 120. } else { 150. })).overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui::ui_text(label)))
        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_size(px(theme::ui_font())).child(sample))
        .children(tags.into_iter().map(tag))
        .child(status)
        .when(e.is_some_and(|e| fd::on_disk(&e.id) && !fd::pending(&e.id)), |d| d.child(div().relative().children(crate::devtools::anchor_probe(format!("font-del-{}", del.clone().unwrap_or_default())))
            .child(Button::ghost(SharedString::from(format!("font-del-{}", del.clone().unwrap_or_default()))).sized(ButtonSize::Xs).icon("bin")
            .on_click(cx.listener(move |w, _, _, cx| { cx.stop_propagation(); if let Some(id) = &del { w.delete_download(id, cx) } })))))
        .child(Button::ghost(SharedString::from(format!("{g}-star"))).sized(ButtonSize::Xs)
            .child(crate::design::icon("star", 14., if fav { crate::design::color::primary() } else { crate::design::color::disabled() }))
            .on_click(cx.listener(move |w, _, _, cx| { cx.stop_propagation(); w.toggle_favorite(&star, cx) }))))
}

/// A segmented control, each segment `(id, i)`.
fn segmented(id: &'static str, labels: &[&'static str], selected: usize, on: impl Fn(&mut SettingsView, usize, &mut Context<SettingsView>) + Clone + 'static, cx: &mut Context<SettingsView>) -> Segmented {
    Segmented::new(id).children(labels.iter().enumerate().map(|(i, label)| {
        let on = on.clone();
        Segment::new((id, i), *label).selected(i == selected).on_click(cx.listener(move |w, _, _, cx| on(w, i, cx)))
    }))
}

fn apply_theme(w: &mut SettingsView, id: String, cx: &mut Context<SettingsView>) {
    let feishu = themes::themes().iter().find(|t| t.id == id).is_some_and(|t| t.style.feishu);
    w.theme_menu = None;
    w.set_pref(move |p| { p.theme = id; p.feishu = feishu; }, cx)
}

impl SettingsView {
    /// A compact theme list; applying a choice updates the page preview below.
    pub(crate) fn render_theme_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let focused = self.theme_menu.as_ref()?;
        if self.settings_page != Page::Appearance { return None }
        let current = prefs().theme_id();
        let list = themes::themes();
        let rows: Vec<AnyElement> = list.iter().map(|t| {
            let g = SharedString::from(format!("theme-opt-{}", t.id));
            let (id, hover_id) = (t.id.clone(), t.id.clone());
            MenuItem::new(g).label(t.name().to_string()).selected(&t.id == focused)
                .children(badge(t).map(|b| crate::design::Badge::secondary(label(b))))
                .checked(t.id == current)
                .on_hover(cx.listener(move |w, hovered: &bool, _, cx| if *hovered && w.theme_menu.as_ref() != Some(&hover_id) { w.theme_menu = Some(hover_id.clone()); cx.notify(); }))
                .on_click(cx.listener(move |w, _, _, cx| apply_theme(w, id.clone(), cx)))
                .into_any_element()
        }).collect();
        drop(list);
        if phone(window) { return Some(crate::settings::phone_sheet("theme-menu", tr("文档主题", "Document theme").into(), false, sheet_rows("theme-menu-list", rows), |w, _, cx| { w.theme_menu = None; cx.notify(); }, window, cx)) }
        // the desktop's list is the `Select`'s (`theme_select`)
        None
    }

    /// 文档主题's dropdown (`design::Select`): every theme, a long list scrolling; the first open
    /// loads the themes not loaded yet.
    fn theme_select(&self, current: &str, name: String, open_id: String, cx: &mut Context<Self>) -> Select {
        let list = themes::themes();
        let ids: Vec<String> = list.iter().map(|t| t.id.clone()).collect();
        let open = self.theme_menu.is_some();
        // the rows only while open
        let items = if open { list.iter().map(|t| SelectItem::new(format!("theme-opt-{}", t.id), t.name().to_string()).badge(badge(t).map(Into::into))).collect() } else { vec![] };
        drop(list);
        let (picked, lit) = (ids.iter().position(|id| id == current), self.theme_menu.as_ref().and_then(|m| ids.iter().position(|id| id == m)));
        let me = cx.entity().downgrade();
        Select::new("theme-picker", name, move |e, _, cx| { let _ = me.update(cx, |w, cx| {
            match e {
                SelectEvent::Open => {
                    if !themes::all_loaded() { themes::load(&prefs().theme_id(), true, || cx.text_system().all_font_names()); }
                    w.theme_menu = Some(open_id.clone())
                }
                SelectEvent::Close => w.theme_menu = None,
                SelectEvent::Highlight(i) => if let Some(id) = ids.get(i) { w.theme_menu = Some(id.clone()) },
                SelectEvent::Pick(i) => if let Some(id) = ids.get(i) { return apply_theme(w, id.clone(), cx) },
            }
            cx.notify();
        }); })
        .items(items).picked(picked).open(open).lit(lit).list_id("theme-menu").list(SelectList::Scroll { w: 220., max_h: 302., key: "theme-menu-list" }).sheet(self.settings_phone.get())
    }

    /// A choice as a dropdown (`design::Select`), like 界面语言's: the picked label, a menu of them all.
    pub(crate) fn select<L: Into<SharedString>>(&self, id: &'static str, labels: Vec<L>, selected: usize, on: impl Fn(&mut SettingsView, usize, &mut Context<SettingsView>) + 'static, cx: &mut Context<Self>) -> Select {
        let labels: Vec<SharedString> = labels.into_iter().map(Into::into).collect();
        let lit = self.pref_menu.as_ref().filter(|m| m.id == id && m.actions.is_none()).map(|m| m.focused);
        let items = labels.iter().enumerate().map(|(i, l)| SelectItem::new(format!("{id}-opt-{i}"), crate::l10n::label(l))).collect();
        let value = labels.get(selected).cloned().unwrap_or_default();
        let on: std::rc::Rc<dyn Fn(&mut SettingsView, usize, &mut Context<SettingsView>)> = std::rc::Rc::new(on);
        let me = cx.entity().downgrade();
        Select::new(id, value, move |e, _, cx| { let _ = me.update(cx, |w, cx| {
            match e {
                SelectEvent::Open => { w.lang_menu = None; w.pref_menu = Some(PrefMenu { id: id.into(), labels: labels.clone(), actions: None, selected, focused: selected, on: on.clone() }) }
                SelectEvent::Close => w.pref_menu = None,
                SelectEvent::Highlight(i) => if let Some(m) = &mut w.pref_menu { m.focused = i },
                SelectEvent::Pick(i) => w.pick_pref(i, cx),
            }
            cx.notify();
        }); })
        .items(items).picked(Some(selected)).open(lit.is_some()).lit(lit).list_id("pref-menu").sheet(self.settings_phone.get())
    }

    pub(crate) fn render_pref_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.pref_menu.as_ref()?;
        if !matches!(self.settings_page, Page::General | Page::Editing | Page::Sync) { return None }
        let rows = m.labels.iter().enumerate().map(|(i, label)| {
            let g = SharedString::from(format!("{}-opt-{i}", m.id));
            let item = MenuItem::new(g).label(crate::l10n::label(label)).selected(i == m.focused);
            match m.actions { Some(danger) => item.destructive(danger == Some(i)), None => item.checked(i == m.selected) }
                .on_hover(cx.listener(move |w, hovered: &bool, _, cx| if *hovered && let Some(m) = &mut w.pref_menu && m.focused != i { m.focused = i; cx.notify(); }))
                .on_click(cx.listener(move |w, _, _, cx| w.pick_pref(i, cx)))
        }).collect::<Vec<_>>();
        if phone(window) {
            let rows = rows.into_iter().map(|r| r.into_any_element()).collect();
            // a folder's ⋯ is titled with the folder's name
            let title: SharedString = match m.id.strip_prefix("folder-more-") {
                Some(key) => self.store.top_folders().into_iter().find(|f| f.0 == key).map(|f| f.1.into()).unwrap_or_else(|| tr("更多", "More").into()),
                None => pref_title(&m.id).into(),
            };
            return Some(crate::settings::phone_sheet("pref-menu", title, false, sheet_rows("pref-menu-list", rows), |w, _, cx| { w.pref_menu = None; cx.notify(); }, window, cx))
        }
        // a choice's list is its `Select`'s; only a ⋯'s actions hang from here
        m.actions?;
        let b = *self.pref_anchors.borrow().get(&m.id)?;
        let anchors = self.pref_anchors.clone();
        let id = m.id.clone();
        let menu = Popover::new("pref-menu").menu().w(px(crate::design::menu_w::SM))
            .modal({ let me = cx.entity().downgrade(); move |_: &mut Window, cx: &mut App| { let _ = me.update(cx, |w, cx| { w.pref_menu = None; cx.notify(); }); } })
            .on_mouse_down_out(cx.listener(move |w, ev: &MouseDownEvent, _, cx| {
                if anchors.borrow().get(&id).is_some_and(|b| b.contains(&ev.position)) { return }
                w.pref_menu = None;
                cx.notify();
            }))
            .children(rows);
        { let (pos, corner) = crate::design::hang(b, crate::design::Align::End, None); Some(deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(crate::design::menu::margin()).child(menu.fit(crate::design::room(pos, corner)))).with_priority(crate::design::layer::MENU).into_any_element()) }
    }

    fn pick_pref(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(m) = self.pref_menu.take() else { return };
        (m.on)(self, i, cx);
        cx.notify();
    }

    /// 外观 › 文档字体 / 界面字体: open (or close) the font list, its search
    /// field focused.
    pub(crate) fn toggle_font_menu(&mut self, target: FontTarget, window: &mut Window, cx: &mut Context<Self>) {
        if self.font_menu.is_some() {
            self.close_font_menu(cx);
            window.focus(&self.focus, cx);
            return;
        }
        crate::font_classes::scan(cx);
        // downloaded fonts this run hasn't loaded: their samples need them
        if target == FontTarget::Doc {
            for e in crate::font_downloads::listed() {
                if crate::font_downloads::on_disk(&e.id) && crate::font_downloads::fonts(&e.id).is_none() { crate::font_downloads::want(&e.id, crate::font_downloads::Mode::Cache); }
            }
        }
        let field = cx.new(|cx| { let mut f = crate::design::Input::new(tr("搜索字体", "Search fonts"), window, cx); f.placeholder_color = Theme::text_disabled(); f });
        // Typing re-filters the list; the keys walk it (the field stops the
        // window's own key handling, so the events come from here).
        let sub = cx.subscribe_in(&field, window, |w, _, ev: &TextFieldEvent, window, cx| {
            match ev {
                TextFieldEvent::Changed => if let Some(m) = &mut w.font_menu { m.focused = None; m.scroll.scroll_to_item(0, ScrollStrategy::Top); },
                TextFieldEvent::Down | TextFieldEvent::Up => w.move_font_focus(*ev == TextFieldEvent::Down, cx),
                TextFieldEvent::Submit => w.pick_focused_font(window, cx),
                TextFieldEvent::Cancel => { w.close_font_menu(cx); window.focus(&w.focus, cx); }
                _ => {}
            }
            cx.notify();
        });
        let focus = field.focus_handle(cx);
        // Open on the family in use.
        let scroll = UniformListScrollHandle::new();
        let current = target.current();
        if let Some(i) = font_choices("", target, false, cx).iter().position(|c| matches!(c, Choice::Font { family, flat: false, .. } if family.eq_ignore_ascii_case(&current))) { scroll.scroll_to_item(i, ScrollStrategy::Center); }
        self.font_menu = Some(FontMenu { field, target, focused: None, others: false, previewing: None, preview_task: None, scroll, _sub: sub });
        // A phone's sheet keeps the keyboard down until the search box is tapped.
        if phone(window) { window.blur(cx) } else { window.focus(&focus, cx) }
        cx.notify();
    }

    /// Closes the font list without picking: a font shown for the moment
    /// gives way to the saved one again.
    pub(crate) fn close_font_menu(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.font_menu.take() else { return };
        if m.previewing.is_some() { self.show_font(m.target, None, cx); }
        cx.notify();
    }

    /// The page in `family` for now (None: the saved choice again), without
    /// saving it.
    fn show_font(&mut self, target: FontTarget, family: Option<&str>, cx: &mut Context<Self>) {
        let saved = target.current();
        let family = family.unwrap_or(&saved);
        crate::fonts::probe(family, cx);
        target.show(family);
        cx.emit(SettingsAsk::Refresh);
    }

    /// The pointer or the arrows on a row: the page takes that font after a
    /// short pause (walking the list doesn't relayout the note at every row);
    /// a download not here yet isn't previewed.
    fn preview_font(&mut self, key: String, row: usize, cx: &mut Context<Self>) {
        let Some(m) = &mut self.font_menu else { return };
        if m.focused == Some(row) && m.preview_task.is_some() { return }
        m.focused = Some(row);
        let target = m.target;
        m.preview_task = Some(cx.spawn(async move |w, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(140)).await;
            let _ = w.update(cx, |w, cx| {
                let Some(family) = key_family(&key, cx) else { return };
                let Some(m) = &mut w.font_menu else { return };
                if m.previewing.as_deref() == Some(family.as_str()) { return }
                m.previewing = Some(family.clone());
                w.show_font(target, Some(&family), cx);
            });
        }));
        cx.notify();
    }

    /// The font list under its button: a search field, then the rows
    /// (`font_choices`), each font drawing a sample in its own face.
    pub(crate) fn render_font_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.font_menu.as_ref()?;
        if self.settings_page != Page::Appearance { return None }
        let target = menu.target;
        // A phone's sheet: the list fills what the title and search leave.
        let phone = phone(window);
        let list_h = if phone {
            let insets = window.insets();
            let (top, bottom, ime) = (f32::from(insets.safe_area.top), f32::from(insets.safe_area.bottom), f32::from(insets.ime.bottom));
            f32::from(window.viewport_size().height) - top - 12. - ime - 56. - (crate::design::geo().field_sm_h + 2. * menu::PAD) - menu::PAD - if ime > 0. { 0. } else { bottom }
        } else { 420. };
        let current = target.current();
        let choices = std::rc::Rc::new(font_choices(&menu.field.read(cx).query(), target, menu.others, cx));
        let n = choices.len();
        let focused = menu.focused;
        let list = if n == 0 {
            div().px(px(10.)).py(px(6.)).text_size(px(theme::ui_font_small())).line_height(px(theme::ui_font_small() + 5.))
                .text_color(Theme::text_caption()).child(tr("没有匹配的字体", "No matching font")).into_any_element()
        } else {
            // the rows keep the menu's 4 from the side: while the list scrolls, the shared scrollbar's lane beside them
            crate::design::scroll::make_room(uniform_list("font-list", n, cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                range.map(|i| {
                    let g = SharedString::from(format!("font-{}-{i}", target.key()));
                    match &choices[i] {
                        // a virtual list's rows are all one height
                        Choice::Header(label) => MenuLabel::new(label.clone()).h(px(menu::ROW_H)).into_any_element(),
                        Choice::Others(count, open) => {
                            let open = *open;
                            div().w_full().flex().flex_col().child(MenuItem::new(g.clone()).icon(if open { "chevron-down" } else { "chevron-right" })
                                .child(div().flex_1().text_color(crate::design::color::muted_foreground()).child(crate::localized_format!("其他语言和符号（{}）", "Other scripts and symbols ({})", count)))
                                .on_click(cx.listener(move |w, _, _, cx| { if let Some(m) = &mut w.font_menu { m.others = !open; m.focused = None; } cx.notify(); }))).into_any_element()
                        }
                        Choice::Reset => {
                            let picked = current.is_empty();
                            // A virtual list's rows don't stretch on their own.
                            div().w_full().flex().flex_col().child(MenuItem::new(g.clone()).selected(focused == Some(i)).label(target.reset_label()).checked(picked)
                                .on_hover(cx.listener(move |w, hovered: &bool, _, cx| if *hovered && !crate::design::touch() { w.preview_font(String::new(), i, cx) }))
                                .on_click(cx.listener(move |w, _, window, cx| w.pick_font(String::new(), target, window, cx)))).into_any_element()
                        }
                        c @ Choice::Font { family, dl, flat } => font_row(family, *dl, *flat, g, focused == Some(i), &current, (c.key().unwrap_or_default(), i, target), cx).into_any_element(),
                    }
                }).collect()
            }))
            .track_scroll(&menu.scroll)
            .h(px(if phone { list_h.max(menu::ROW_H) } else { (n as f32 * menu::ROW_H).min(420.) })), "font-list", menu::PAD)
            .into_any_element()
        };
        let search = div().p(px(menu::PAD))
            .child(Field::new("font-search").sized(FieldSize::Sm)
                .child(crate::design::icon("search", 14., crate::design::color::muted_foreground()))
                .child(div().flex_1().min_w_0().child(menu.field.clone())));
        if phone {
            let title = match target { FontTarget::Doc => tr("文档字体", "Document font"), FontTarget::Code => tr("代码字体", "Code font"), FontTarget::Fallback => tr("第二字体", "Fallback font"), FontTarget::Ui => tr("界面字体", "Interface font") };
            let body = div().flex().flex_col().child(search).child(div().px(px(menu::PAD)).pb(px(menu::PAD)).child(list)).into_any_element();
            return Some(crate::settings::phone_sheet("font-menu", title.into(), true, body, |w, window, cx| { w.close_font_menu(cx); window.focus(&w.focus, cx); }, window, cx))
        }
        let b = *self.font_anchors.borrow().get(target.key())?;
        let bar_handle = menu.scroll.0.borrow().base_handle.clone();
        let anchors = self.font_anchors.clone();
        let key = target.key();
        let popup = Popover::new("font-menu").flex()
            .on_mouse_down_out(cx.listener(move |w, ev: &MouseDownEvent, window, cx| {
                // A press on the button itself: its click closes the list.
                if anchors.borrow().get(key).is_some_and(|b| b.contains(&ev.position)) { return }
                w.close_font_menu(cx);
                window.focus(&w.focus, cx);
            }))
            .child(div().w(px(460.)).flex().flex_col()
                .child(search)
                .child(div().relative().pb(px(menu::PAD)).child(list)
                    // its bottom end clear of the popover's corner, which is the menu's padding below it
                    .when(n > 0, |d| d.child(crate::design::scroll::bar_corners("font-list", &bar_handle, 0., (crate::design::geo().menu_r - menu::PAD).max(0.))))));
        Some(deferred({ let (pos, corner) = crate::design::hang(b, crate::design::Align::End, None); anchored().anchor(corner).position(pos) }.snap_to_window_with_margin(crate::design::menu::margin()).child(popup)).with_priority(crate::design::layer::MENU).into_any_element())
    }

    /// A row picked (its key): saved, and kept in 最近使用.
    fn pick_font(&mut self, family: String, target: FontTarget, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = family.strip_prefix(DOWNLOAD) { return self.pick_download(id, window, cx) }
        let previewed = self.font_menu.take().is_some_and(|m| m.previewing.is_some());
        window.focus(&self.focus, cx);
        let recent = family.clone();
        self.set_pref(move |p| {
            let list = match target { FontTarget::Doc => &mut p.recent_doc_fonts, FontTarget::Code => &mut p.recent_code_fonts, FontTarget::Fallback => &mut p.recent_fallback_fonts, FontTarget::Ui => &mut p.recent_ui_fonts };
            if !recent.is_empty() {
                list.retain(|f| !f.eq_ignore_ascii_case(&recent));
                list.insert(0, recent.clone());
                list.truncate(5);
            }
            match target {
                FontTarget::Doc => p.doc_family = family,
                FontTarget::Code => p.code_family = family,
                FontTarget::Fallback => p.fallback_family = family,
                FontTarget::Ui => p.ui_family = family,
            }
        }, cx);
        // a preview of another family than the one saved now
        if previewed { self.show_font(target, None, cx); }
    }

    /// A row's star: in or out of 收藏 (both lists share it).
    fn toggle_favorite(&mut self, family: &str, cx: &mut Context<Self>) {
        let family = family.to_string();
        self.set_pref(move |p| {
            if p.font_favorites.iter().any(|f| f.eq_ignore_ascii_case(&family)) { p.font_favorites.retain(|f| !f.eq_ignore_ascii_case(&family)); }
            else { p.font_favorites.insert(0, family); }
        }, cx);
    }

    /// ↑ / ↓ in the font list: from the row in focus (first press: the
    /// family in use) to the next row that is a choice; the page previews it.
    fn move_font_focus(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(menu) = &self.font_menu else { return };
        let choices = font_choices(&menu.field.read(cx).query(), menu.target, menu.others, cx);
        let rows: Vec<(usize, String)> = choices.iter().enumerate().filter_map(|(i, c)| c.key().map(|k| (i, k))).collect();
        if rows.is_empty() { return }
        let current = menu.target.current();
        let at = match menu.focused {
            Some(r) => rows.iter().position(|(i, _)| *i == r),
            None => rows.iter().position(|(i, k)| !k.is_empty() && k.eq_ignore_ascii_case(&current) && matches!(choices[*i], Choice::Font { flat: false, .. })),
        };
        let next = match (at, down) {
            (None, true) => 0,
            (None, false) => rows.len() - 1,
            (Some(i), true) => (i + 1).min(rows.len() - 1),
            (Some(i), false) => i.saturating_sub(1),
        };
        let (row, key) = rows[next].clone();
        if let Some(m) = &mut self.font_menu { m.scroll.scroll_to_item(row, ScrollStrategy::Nearest); }
        self.preview_font(key, row, cx);
    }

    /// ↩ in the font list: the row in focus, else the first choice.
    fn pick_focused_font(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = self.font_menu.as_ref().and_then(|m| {
            let choices = font_choices(&m.field.read(cx).query(), m.target, m.others, cx);
            let key = match m.focused { Some(r) => choices.get(r).and_then(Choice::key), None => choices.iter().find_map(Choice::key) };
            key.map(|k| (k, m.target))
        });
        if let Some((key, target)) = picked { self.pick_font(key, target, window, cx); }
    }

    /// A download row picked: a font this run has (or the system's own copy)
    /// becomes the document font at once; else it is read from the cache or
    /// downloaded, the list staying open on its progress, and becomes the
    /// document font when it arrives (`font_changed`).
    fn pick_download(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        use crate::font_downloads as fd;
        let Some(e) = fd::entry(id) else { return };
        if fd::fonts(id).is_some() && fd::register(id, cx.text_system()) || crate::fonts::installed(&e.family, cx) && !fd::registered(id) {
            crate::fonts::added(&e.family);
            let family = e.family.clone();
            return self.pick_font(family, FontTarget::Doc, window, cx);
        }
        *PENDING_DOC.lock().unwrap() = Some(id.to_string());
        fd::want(id, if fd::on_disk(id) { fd::Mode::Cache } else { fd::Mode::Now });
        cx.notify();
    }

    /// The trash button of a downloaded font: its files go; the document
    /// font goes back to 跟随主题 if it was this one. Xiaolai stays loaded
    /// for the boards open now and is fetched again when a board next needs it.
    fn delete_download(&mut self, id: &str, cx: &mut Context<Self>) {
        use crate::font_downloads as fd;
        let Some(e) = fd::entry(id) else { return };
        if let Err(err) = fd::delete(id) {
            return self.show_toast_kind(ui::ToastKind::Error, &format!("{}: {err}", tr("删除失败", "Deleting failed")), cx);
        }
        if prefs().doc_family.eq_ignore_ascii_case(&e.family) { self.set_pref(|p| p.doc_family.clear(), cx); }
        let t = if id == fd::XIAOLAI { crate::design::Toast::new(ui::ToastKind::Success, tr("已删除", "Deleted")).description(tr("画板需要中文手写字体时会重新下载", "Boards download the handwriting font again when they need it")) }
            else { crate::design::Toast::new(ui::ToastKind::Success, crate::localized_format!("已删除 {}", "Deleted {}", e.name())) };
        self.show_toast_with(t, cx);
    }

    /// Keys while a 通用 dropdown is open; true when used.
    pub(crate) fn pref_menu_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(m) = &mut self.pref_menu else { return false };
        // a choice's keys are its `Select`'s (on its trigger)
        if m.actions.is_none() { return false }
        match key {
            "escape" => self.pref_menu = None,
            "up" => m.focused = m.focused.saturating_sub(1),
            "down" => m.focused = (m.focused + 1).min(m.labels.len().saturating_sub(1)),
            "enter" | "space" => { let i = m.focused; self.pick_pref(i, cx); return true }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// 界面语言's dropdown, each language in its own name.
    pub(crate) fn render_lang_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let focused = self.lang_menu?;
        if self.settings_page != Page::General { return None }
        let current = prefs().lang();
        let rows = Lang::ALL.map(|l| {
            let g = SharedString::from(format!("lang-opt-{}", l.code()));
            MenuItem::new(g).label(l.name()).selected(l == focused).checked(l == current)
                .on_hover(cx.listener(move |w, hovered: &bool, _, cx| if *hovered && w.lang_menu != Some(l) { w.lang_menu = Some(l); cx.notify(); }))
                .on_click(cx.listener(move |w, _, _, cx| w.pick_lang(l, cx)))
        });
        if phone(window) {
            let rows = rows.into_iter().map(|r| r.into_any_element()).collect();
            return Some(crate::settings::phone_sheet("lang-menu", tr("界面语言", "Interface language").into(), false, sheet_rows("lang-menu-list", rows), |w, _, cx| { w.lang_menu = None; cx.notify(); }, window, cx))
        }
        // the desktop's list is the `Select`'s (`lang_select`)
        None
    }

    /// 界面语言's dropdown (`design::Select`), each language in its own name.
    fn lang_select(&self, current: Lang, cx: &mut Context<Self>) -> Select {
        let items = Lang::ALL.map(|l| SelectItem::new(format!("lang-opt-{}", l.code()), l.name())).into_iter().collect();
        let me = cx.entity().downgrade();
        Select::new("lang-picker", current.name(), move |e, _, cx| { let _ = me.update(cx, |w, cx| {
            match e {
                SelectEvent::Open => { w.pref_menu = None; w.lang_menu = Some(current) }
                SelectEvent::Close => w.lang_menu = None,
                SelectEvent::Highlight(i) => w.lang_menu = Some(Lang::ALL[i]),
                SelectEvent::Pick(i) => w.pick_lang(Lang::ALL[i], cx),
            }
            cx.notify();
        }); })
        .items(items).picked(Some(current as usize)).open(self.lang_menu.is_some()).lit(self.lang_menu.map(|l| l as usize)).list_id("lang-menu").sheet(self.settings_phone.get())
    }

}

impl SettingsView {
    /// 设置 › 语言: on the web the language's strings come first (`l10n::load`), so the window
    /// switches once, straight to it, rather than to English meanwhile; the menu closes at once.
    fn pick_lang(&mut self, l: Lang, cx: &mut Context<Self>) {
        self.lang_menu = None;
        if crate::l10n::ready(l) { return self.set_pref(|p| p.set_lang(l), cx) }
        cx.notify();
        cx.spawn(async move |w, cx| { if crate::l10n::load(l).await { let _ = w.update(cx, |w, cx| w.set_pref(|p| p.set_lang(l), cx)); } }).detach();
    }

    /// Open the theme's stylesheet in the user's editor; a built-in theme is
    /// first copied in full into the themes folder (the copy replaces it).
    fn edit_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        match themes::editable_file(id) {
            Ok(p) => {
                self.reload_themes(cx);
                open_in_editor(&p, cx);
            }
            Err(e) => self.show_toast_kind(ui::ToastKind::Error, &e.to_string(), cx),
        }
    }

    fn duplicate_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        match themes::duplicate(id) {
            Ok((new_id, p)) => {
                themes::load(&new_id, themes::all_loaded(), || cx.text_system().all_font_names());
                let feishu = themes::themes().iter().find(|t| t.id == new_id).is_some_and(|t| t.style.feishu);
                self.set_pref(move |pr| { pr.theme = new_id; pr.feishu = feishu; }, cx);
                open_in_editor(&p, cx);
            }
            Err(e) => self.show_toast_kind(ui::ToastKind::Error, &e.to_string(), cx),
        }
    }

    fn remove_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Err(e) = themes::remove(id) { return self.show_toast_kind(ui::ToastKind::Error, &e.to_string(), cx) }
        self.reload_themes(cx);
        // A deleted theme of the user's own: back to Craft.
        if !themes::themes().iter().any(|t| t.id == id) { self.set_pref(|p| { p.theme = "craft".into(); p.feishu = false; }, cx); }
    }


    /// A phone's 设置, as iOS's Settings opens: the sections as a grouped
    /// list, each pushing its page (the page's 返回 comes back here). 快捷键
    /// needs a keyboard a phone hasn't, so it isn't listed.
    fn render_settings_index(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let item = |page: Option<Page>, cx: &mut Context<Self>| {
            let (title, glyph) = page.map_or((tr("回收站", "Trash"), "bin"), |p| (p.title(), p.icon()));
            div().id(SharedString::from(format!("settings-index-{page:?}"))).h(px(48.)).px(px(16.)).flex().items_center().gap(px(12.)).cursor_pointer()
                .active(|s| s.bg(crate::design::color::accent()))
                .child(crate::design::icon(glyph, 22., crate::design::color::foreground()))
                .child(div().flex_1().min_w_0().text_size(px(17.)).child(title))
                .child(crate::design::icon("chevron-right", 18., crate::design::color::muted_foreground()))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(match page { Some(p) => SettingsAsk::Open(p), None => SettingsAsk::Trash })))
                .into_any_element()
        };
        let card = |rows: Vec<AnyElement>| {
            let n = rows.len();
            div().w_full().flex().flex_col().rounded(px(crate::design::R)).overflow_hidden().bg(crate::design::color::muted())
                .children(rows.into_iter().enumerate().flat_map(move |(i, r)| {
                    let sep = (i + 1 < n).then(|| div().ml(px(50.)).h(px(0.5)).bg(crate::design::color::border()).into_any_element());
                    std::iter::once(r).chain(sep)
                }))
        };
        let mut main = vec![item(Some(Page::General), cx), item(Some(Page::Appearance), cx), item(Some(Page::Editing), cx)];
        // iOS: the account (space, sign out) has its page here too, besides the sidebar's account row.
        // A phone's browser: 同步 is where it signs in (src/sidebar.rs), and 网络与隐私 is the web's too.
        if crate::cloud::sync_first() || crate::platform::web_client() { main.push(item(Some(Page::Sync), cx)); }
        if crate::platform::web_client() { main.push(item(Some(Page::Privacy), cx)); }
        let more = vec![item(None, cx), item(Some(Page::Changelog), cx), item(Some(Page::About), cx)];
        div().flex_1().min_w_0().h_full().flex().flex_col().bg(Theme::bg_body()).text_color(Theme::text()).font_family(theme::ui_family())
            .child(div().h(px(crate::design::HEADER_H)).flex_none().flex().items_center().title_bar()
                .when_some((self.host.nav)(window, cx), |d, nav| d.pl(px(theme::traffic_lights_w())).child(nav)))
            .child(div().id("settings-index").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.settings_scroll)
                .child(div().w_full().px(px(16.)).pb(px(64.)).flex().flex_col().gap(px(24.))
                    .child(div().px(px(4.)).text_size(px(28.)).line_height(px(34.)).font_weight(FontWeight::BOLD).child(tr("设置", "Settings")))
                    .child(card(main))
                    .child(card(more))))
            .into_any_element()
    }

    fn render_settings(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let phone = phone(window);
        self.settings_phone.set(phone);
        NARROW.set(phone);
        if phone && self.settings_index { return self.render_settings_index(window, cx) }
        let page = self.settings_page;
        let sync_sub = if page == Page::Sync { crate::cloud::Cloud::view(cx).sub } else { None };
        let body = match page {
            Page::General => self.general_page(cx),
            Page::Appearance => self.appearance_page(cx),
            Page::Editing => self.editing_page(window, cx),
            Page::Privacy => self.privacy_page(cx),
            Page::Shortcuts => self.shortcut_settings(cx),
            Page::Sync => self.sync_page(cx),
            Page::Agents => super::agent::page(cx),
            Page::Changelog => crate::releases::page(self.store.library_format(), &self.settings_scroll, { let me = cx.entity().downgrade(); std::rc::Rc::new(move |v, _, cx| { let _ = me.update(cx, |_, cx| cx.emit(SettingsAsk::Rollback(v.to_string()))); }) }, cx),
            Page::About => self.about_page(cx),
        };
        // A phone's bar takes the page's title over as it scrolls under it, with a hairline below, as
        // its folder pages' bar does (#624: the title was cut in half under the bar instead).
        let title = sync_sub.map_or(page.title(), |s| s.title());
        let shown = if phone { ((-f32::from(self.settings_scroll.offset().y) - 18.) / 10.).clamp(0., 1.) } else { 0. };
        div().flex_1().min_w_0().h_full().flex().flex_col().bg(Theme::bg_body()).text_color(Theme::text()).font_family(theme::ui_family())
            // The bar only drags the window; the page title heads the centred column.
            .child(div().relative().h(px(crate::design::HEADER_H)).flex_none().flex().items_center().title_bar()
                .when(phone, |d| d
                    .child(div().absolute().top_0().bottom_0().left(px(96.)).right(px(96.)).flex().items_center().justify_center().opacity(shown)
                        .child(div().truncate().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(Theme::text()).child(crate::ui::ui_text(title))))
                    .child(div().absolute().left_0().right_0().bottom_0().h(px(0.5)).bg(crate::ui::list_line()).opacity(shown)))
                // A phone's page goes back to 设置's list, as iOS pushes one (the drawer holds the documents' sidebar).
                .when(phone, |d| d.pl(px(crate::sidebar::TOUCH_BUTTON_X)).child(crate::ui::header_icon("settings-back", "arrow-left").tip(tr("返回", "Back"), None)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsAsk::Close)))))
                .when_some((!phone).then(|| (self.host.nav)(window, cx)).flatten(), |d, nav| d.pl(px(theme::traffic_lights_w())).child(nav)))
            .child(div().id("settings-content").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.settings_scroll)
                .when(phone, |d| d.on_scroll(cx.listener(|_, _: &ScrollEvent, _, cx| cx.notify())))
                .child(crate::design::scroll::bar_corners("settings-content", &self.settings_scroll, 0., crate::design::scroll::WINDOW_R))
                .child(div().w_full().flex().flex_col().items_center().px(px(if phone { 16. } else { 32. })).pb(px(64.))
                    .child(div().w_full().max_w(px(COLUMN_W)).flex().flex_col().gap(px(28.))
                        .child(div().flex().items_center().gap(px(16.))
                            // one of 同步's own pages: 返回 to its home, then its title (a phone's header ← does that
                            // already, `close_settings`: one arrow, not two)
                            .child(div().flex_1().min_w_0().flex().items_center().gap(px(4.))
                                .when_some(sync_sub.filter(|_| !phone), |d, _| d.child(div().ml(px(-6.)).child(crate::design::Button::ghost("sync-back").icon("arrow-left").tip(tr("返回", "Back"), Some("Esc"))
                                    .relative().child((self.host.track)("sync-back"))
                                    .on_click({ let on = self.host.cloud.clone(); move |_, window, cx| on(crate::cloud::ui::Act::Go(None), window, cx) }))))
                                .child(div().flex_1().min_w_0().px(px(if sync_sub.is_some() && !phone { 0. } else { 4. })).text_size(px(22.)).line_height(px(28.)).font_weight(FontWeight::SEMIBOLD).child(title)))
                            .when(page == Page::Shortcuts, |d| d.child(self.shortcut_actions(cx))))
                        .child(body))))
            .into_any_element()
    }

    fn general_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = prefs();
        // 打开链接: which browser a clicked link (and 网页搜索) opens in. The
        // list is what this Mac has, so the row is only there when there is a
        // choice to make.
        let browsers = browsers();
        let links = if browsers.is_empty() {
            vec![]
        } else {
            let sel = browsers.iter().position(|b| *b == p.browser).map_or(0, |i| i + 1);
            let labels: Vec<&'static str> = std::iter::once(tr("系统默认", "Default")).chain(browsers.iter().copied()).collect();
            vec![row(tr("打开链接", "Open links"), desc(tr("点击链接时用哪个浏览器打开；网页搜索也用它。", "Which browser a link opens in; “Web search” uses it too.")), {
                self.select("browser", labels, sel, |w, i, cx| {
                    let app = crate::prefs::browser_at(i);
                    w.set_pref(|p| p.browser = app.clone(), cx)
                }, cx)
            }).into_any_element()]
        };
        let g = crate::design::geo();
        div().w_full().flex().flex_col().gap(px(g.section_gap))
            // who you are here, signed in or not: comments and the version history go by it
            .child(group("group-profile", Some(tr("你的资料", "Profile")), self.profile_rows(cx)))
            // On the web a visit always opens on its folder's page and has no files opened alone.
            .child(group("group-general", Some(tr("基本", "Basics")), [
                Some(row(tr("界面语言", "Interface language"), None, self.lang_select(p.lang(), cx)).into_any_element()),
                (!cfg!(target_family = "wasm")).then(|| row(tr("启动时打开", "On launch"), desc(tr("上次阅读的文档，或文档文件夹。", "The document read last, or the documents folder.")),
                    segmented("pref-start", &[tr("上次文档", "Last document"), tr("文档文件夹", "Documents folder")], p.start_folder as usize,
                        |w, i, cx| w.set_pref(|p| p.start_folder = i == 1, cx), cx)).into_any_element()),
                Some(row(tr("点击文件夹名时展开", "Clicking a folder's name unfolds it"), desc(tr("关闭后，点文件夹名只打开文件夹页，点左侧箭头才展开或收起。", "Off, the name only opens the folder's page; its arrow unfolds and folds it.")),
                    switch("pref-folder-name-unfolds", p.folder_name_unfolds).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.folder_name_unfolds = !p.folder_name_unfolds, cx)))).into_any_element()),
                (!cfg!(mobile)).then(|| row(tr("总是在新标签页打开文档", "Always open documents in a new tab"), desc(tr("从侧栏、链接或搜索打开的文档开在新标签页，不替换当前标签页。", "Documents opened from the sidebar, links or search come up in a new tab instead of replacing the current one.")),
                    switch("pref-new-tab", p.new_tab).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.new_tab = !p.new_tab, cx)))).into_any_element()),
                // macOS keeps running after the last window closes anyway
                crate::tray::SUPPORTED.then(|| row(tr("关闭窗口后在系统托盘中继续运行", "Keep running in the system tray when windows close"), desc(tr("同步、检查更新照常进行；从托盘菜单或按 Ctrl+Q 退出。", "Sync and update checks go on; quit from the tray menu or with Ctrl+Q.")),
                    switch("pref-tray", p.close_to_tray).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.close_to_tray = !p.close_to_tray, cx)))).into_any_element()),
                (!cfg!(target_family = "wasm") && crate::autostart::supported()).then(|| row(tr("登录时启动 Quiet", "Open Quiet at login"),
                    desc(if cfg!(target_os = "macos") { tr("登录后在后台运行，不打开窗口。", "It runs in the background after you log in, with no window open.") }
                        else { tr("登录后在系统托盘中运行，不打开窗口。", "It runs in the system tray after you log in, with no window open.") }),
                    switch("pref-autostart", crate::autostart::enabled()).on_click(cx.listener(|w, _, _, cx| {
                        if let Err(e) = crate::autostart::set(!crate::autostart::enabled()) {
                            w.show_toast_kind(crate::ui::ToastKind::Error, &crate::localized_format!("无法更改登录时启动：{}", "Couldn't change opening at login: {}", e), cx);
                        }
                        cx.notify();
                    }))).into_any_element()),
            ].into_iter().flatten().collect()))
            .child(group("group-links", Some(tr("链接与搜索", "Links and search")), links.into_iter().chain([
                // 网页搜索 opens the selection in the browser; which site is the
                // user's habit, so it is a preference rather than a constant.
                row(tr("网页搜索", "Web search"), desc(tr("选中文字后「网页搜索」用哪个网站。", "Which site “Web search” opens the selected text in.")), {
                    let sel = match p.search_engine.as_str() { "baidu" => 1, "bing" => 2, "duckduckgo" => 3, _ => 0 };
                    self.select("search-engine", vec!["Google", tr("百度", "Baidu"), "Bing", "DuckDuckGo"], sel,
                        |w, i, cx| w.set_pref(|p| p.search_engine = ["", "baidu", "bing", "duckduckgo"][i].into(), cx), cx)
                }).into_any_element(),
            ]).collect()))
            .into_any_element()
    }

    /// 网络与隐私: everything that may go over the network on its own (split off 通用, 2026-12-04).
    fn privacy_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = prefs();
        div().w_full().flex().flex_col().gap(px(crate::design::geo().section_gap))
            .child(group("group-privacy", None, [
                Some(row(tr("自动下载网络图片", "Download web images"), desc(tr("关闭后不联网，网络图片显示为占位，点击单独加载。", "When off the app stays offline; web images show a placeholder you can click to load.")),
                    switch("pref-remote", p.remote_images).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.remote_images = !p.remote_images, cx)))).into_any_element()),
                // the web is always the latest build
                (!cfg!(target_family = "wasm")).then(|| row(tr("自动检查更新", "Check for updates automatically"), desc(tr("只读取一份版本信息，不发送任何数据；新版本由你决定何时下载安装。", "Reads a version file and sends nothing about you; you decide when to download and install.")),
                    switch("pref-update", p.auto_update).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.auto_update = !p.auto_update, cx)))).into_any_element()),
                Some(row(tr("匿名使用统计", "Anonymous usage statistics"), desc(tr("Quiet 和命令行工具 quiet 每天发送一次匿名的使用次数，例如应用打开了几次、各命令运行了几次。只有计数，不含任何个人信息、文档内容或文件名。", "Quiet and the quiet command line tool send anonymous usage counts once a day, such as how often the app was opened and each command ran. Only counts: no personal information, documents or file names.")),
                    switch("pref-usage-stats", p.usage_stats()).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.usage_stats = Some(!p.usage_stats()), cx)))).into_any_element()),
                // the web reports nothing (crash.rs)
                (!cfg!(target_family = "wasm")).then(|| row(tr("发送崩溃报告", "Send crash reports"), desc(tr("Quiet 出错退出后，下次打开时发送一份报告，只包含出错位置和版本，不含文档内容。", "After Quiet quits on an error, it sends a report the next time it opens: only where it went wrong and the version, never your documents.")),
                    switch("pref-crash-reports", p.crash_reports).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.crash_reports = !p.crash_reports, cx)))).into_any_element()),
            ].into_iter().flatten().collect()))
            // 网络代理: every request Quiet makes on its own goes through it (moved here from 同步, 2026-12-08)
            .when(!cfg!(target_family = "wasm") && !cfg!(target_os = "ios"), |d| d.child(self.proxy_group(cx)))
            .into_any_element()
    }

    /// 编辑: how typing behaves, what ⌘N makes, quick notes and the snapshots kept (split off 通用,
    /// 2026-12-04).
    fn editing_page(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = prefs();
        let new_key = crate::shortcuts::hint("workspace::NewDoc", "⌘N");
        let vim_key = crate::shortcuts::hint("workspace::ToggleVim", "⌘ + Shift + J");
        let g = crate::design::geo();
        // A phone has no keys for Vim or ⌘N, and no quick-note window: its page is the typing itself.
        let ios = cfg!(mobile);
        let cjk = if ios { tr("输入时在汉字和英文字母、数字之间自动加一个空格，代码、链接和公式里不加。", "While typing, adds a space between Chinese characters and Latin letters or digits, except in code, links and formulas.") }
            else { tr("输入时在汉字和英文字母、数字之间自动加一个空格，代码、链接和公式里不加。已有的文字可用「编辑 › 整理本文空格」。", "While typing, adds a space between Chinese characters and Latin letters or digits, except in code, links and formulas. For existing text use Edit › Add Spaces Between Chinese and English.") };
        div().w_full().flex().flex_col().gap(px(g.section_gap))
            .child(group("group-editing", None, vec![
                row(tr("退格键回到标题", "Backspace returns to title"), desc(tr("在正文开头按退格键时回到标题，第一段文字并入标题。关闭后光标留在正文。", "Backspace at the start of the body moves to the title, joining the first paragraph to it. When off the caret stays in the body.")),
                    switch("pref-backspace-title", p.backspace_to_title).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.backspace_to_title = !p.backspace_to_title, cx)))).into_any_element(),
                row(tr("中英文之间自动加空格", "Space between Chinese and English"), desc(cjk),
                    switch("pref-cjk-spacing", p.cjk_spacing).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.cjk_spacing = !p.cjk_spacing, cx)))).into_any_element(),
                // 2026-12-12, from X feedback: the typing options Obsidian, Typora and Bear offer.
                row(tr("Markdown 快捷输入", "Markdown shortcuts"), desc(tr("输入 #、-、>、``` 加空格变成标题、列表、引用、代码块，**粗体**、`代码` 等变成对应样式。", "Typing #, -, >, ``` and a space makes a heading, list, quote or code block; **bold**, `code` and the like take their style.")),
                    switch("pref-md-shortcuts", p.md_shortcuts).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.md_shortcuts = !p.md_shortcuts, cx)))).into_any_element(),
                row(tr("自动配对括号和引号", "Auto-pair brackets and quotes"), desc(tr("输入左括号或引号时补上右边的；选中文字时输入，会把它括起来。", "Typing an opening bracket or quote adds the closing one; with text selected, it wraps the text.")),
                    switch("pref-auto-pair", p.auto_pair).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.auto_pair = !p.auto_pair, cx)))).into_any_element(),
                row(tr("智能标点", "Smart punctuation"), desc(tr("直引号变成弯引号，-- 变成破折号 —，... 变成省略号 …，代码里保持原样。", "Straight quotes become curly ones, -- an em dash —, ... an ellipsis …; code stays as typed.")),
                    switch("pref-smart-punct", p.smart_punct).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.smart_punct = !p.smart_punct, cx)))).into_any_element(),
                row(tr("输入算式得出结果", "Work out sums"), desc(tr("在算式后面输入 = 时补上结果，如 3.14*2.5+144^0.5=。支持加减乘除、乘方（开方写 ^0.5 或 √）和括号，代码里不算。", "Typing = after a sum adds its answer, as in 3.14*2.5+144^0.5=. Takes + - * /, powers (a root is ^0.5 or √) and brackets; not in code.")),
                    switch("pref-calc", p.calc).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.calc = !p.calc, cx)))).into_any_element(),
            ].into_iter().chain(crate::agent_panel::live_context_setting(cx.platform_info().is_mac()).map(|(name, says)| row(name, Some(says),
                switch("pref-live-context", p.live_context).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.live_context = !p.live_context, cx)))).into_any_element())).chain((!ios).then(|| {
                // The "/" and "+" menus as a list or every block at once in columns (2026-12-11, from X feedback).
                row(tr("插入菜单样式", "Insert menu style"), desc(tr("输入「/」或点块左侧的「+」时，可插入的块按列表显示，或按类别分列平铺、一屏看全。平铺时接着输入文字仍是单列筛选结果。", "How the blocks you can insert show after “/” or the “+” beside a block: a list, or tiled in columns by kind, all at once. Typing to filter still gives one list.")),
                    segmented("pref-insert-menu", &[tr("列表", "List"), tr("平铺", "Tiles")], usize::from(p.insert_menu == "tiles"),
                        |w, i, cx| w.set_pref(|p| p.insert_menu = ["", "tiles"][i].into(), cx), cx)).into_any_element()
            })).chain((!ios).then(|| {
                row(tr("Vim 编辑模式", "Vim mode"), Some(tr("在正文里使用 Vim 的按键：普通、插入和可视模式，按 Esc 回到普通模式。按 ⌘⇧J 随时开关。", "Use Vim keys in the document: Normal, Insert and Visual modes; Esc returns to Normal. ⌘⇧J turns it on and off.").replace("⌘⇧J", vim_key).into()),
                    switch("pref-vim", p.vim).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.vim = !p.vim, cx)))).into_any_element()
            })).chain((p.vim && !ios && !cfg!(target_os = "linux")).then(|| {
                row(tr("自动切换输入法", "Switch input method automatically"), desc(tr("离开插入模式时切到英文输入，回到插入模式时切回来。", "Switches to English input outside Insert mode and back when you insert.")),
                    switch("pref-vim-ime", p.vim_ime).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.vim_ime = !p.vim_ime, cx)))).into_any_element()
            })).collect()))
            .when(!ios, |d| d.child(group("group-new", Some(tr("新建", "New")), vec![
                // The key as bound (Ctrl+N off macOS, or the user's own), in every language's text.
                row(tr("快捷新建默认类型", "Quick new (⌘N)").replace("⌘N", new_key), Some(tr("⌘N 新建时创建的类型；「记住上次」沿用你上次从新建菜单选的类型。", "What ⌘N creates; “Last used” repeats the type you last picked from the New menu.").replace("⌘N", new_key).into()), {
                    let sel = match p.new_default.as_str() { "doc" => 1, "markdown" => 2, _ => 0 };
                    self.select("quick-new", vec![tr("记住上次", "Last used"), tr("文档", "Document"), "Markdown"], sel,
                        |w, i, cx| w.set_pref(|p| p.new_default = ["", "doc", "markdown"][i].into(), cx), cx)
                }).into_any_element(),
            ]))
            // the web has no note windows and no global shortcut
            .when(!cfg!(target_family = "wasm"), |d| d.child(group("group-quick-notes", Some(tr("快速笔记", "Quick notes")), self.quick_notes(cx)))))
            .child(group("group-code", Some(tr("代码块", "Code blocks")), vec![
                // @zhijunio on X, 2026-12-12.
                row(tr("代码块自动换行", "Wrap code blocks"), desc(tr("新建和粘贴的代码块把长行折到下一行显示，Markdown 文件里的代码块也是。单个代码块仍可在它的菜单里改。", "New and pasted code blocks show long lines wrapped, as do those in Markdown files. Each block can still change it from its menu.")),
                    switch("pref-code-wrap", p.code_wrap).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.code_wrap = !p.code_wrap, cx)))).into_any_element(),
                row(tr("代码缩进", "Code indent"), desc(tr("在代码块里按 Tab 插入的内容。", "What Tab puts in a code block.")),
                    segmented("pref-code-indent", &[tr("4 个空格", "4 spaces"), tr("2 个空格", "2 spaces"), tr("制表符", "Tab")], match p.code_indent.as_str() { "2" => 1, "tab" => 2, _ => 0 },
                        |w, i, cx| w.set_pref(|p| p.code_indent = ["", "2", "tab"][i].into(), cx), cx)).into_any_element(),
            ]))
            .child(group("group-paste", Some(tr("粘贴", "Paste")), vec![
                row(tr("粘贴其他应用的内容", "Pasting from other apps"), desc(tr("从网页和其他应用复制的内容，保留标题、列表、粗体等格式，或只粘贴文字。从 Quiet 复制的和图片照原样粘贴。", "Content copied from web pages and other apps keeps its headings, lists, bold and so on, or comes in as text only. Copies from Quiet and pictures paste as they are.")),
                    segmented("pref-paste-plain", &[tr("保留格式", "Keep formatting"), tr("只粘贴文字", "Text only")], usize::from(p.paste_plain),
                        |w, i, cx| w.set_pref(|p| p.paste_plain = i == 1, cx), cx)).into_any_element(),
            ]))
            .when(crate::printing::SUPPORTED, |d| d.child(group("group-print", Some(tr("打印和 PDF", "Printing and PDF")), vec![
                row(tr("页码", "Page numbers"), desc(tr("打印和导出 PDF 时，在每页底部中间写上页码。", "Printed pages and exported PDFs have their number at the bottom centre.")),
                    switch("pref-page-numbers", p.page_numbers).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.page_numbers = !p.page_numbers, cx)))).into_any_element(),
            ])))
            .child(group("group-focus", Some(tr("专注写作", "Focused writing")), vec![
                row(tr("平滑光标", "Smooth caret"), desc(tr("光标移动时滑到新位置，不直接跳过去。系统开启“减弱动态效果”时不滑动。", "The caret slides to where it goes instead of jumping there. Not while the system is set to reduce motion.")),
                    switch("pref-smooth-caret", p.smooth_caret).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.smooth_caret = !p.smooth_caret, cx)))).into_any_element(),
                row(tr("打字机模式", "Typewriter mode"), desc(tr("正在输入的一行始终停在页面中间。", "The line you’re typing stays in the middle of the page.")),
                    switch("pref-typewriter", p.typewriter).on_click(|_, window, cx| crate::typewriter::set(!typewriter(), false, window, cx))).into_any_element(),
                row(tr("段落聚焦", "Paragraph focus"), desc(tr("正在写的段落保持清晰，其余变淡。", "The paragraph you’re writing stays clear; the rest fade.")),
                    switch("pref-paragraph-focus", p.paragraph_focus).on_click(|_, window, cx| crate::typewriter::set_paragraph_focus(!paragraph_focus(), false, window, cx))).into_any_element(),
            ]))
            .child(group("group-images", Some(tr("图片", "Pictures")), vec![
                #[cfg(not(any(mobile, target_family = "wasm")))]
                row(tr("自动上传图片", "Upload images automatically"), desc(tr("默认保存在本地。开启后，新粘贴的截图和拖入的图片会交给本机的 PicGo 或 PicList 上传。", "Images stay local by default. Turn on to upload new pasted screenshots and dropped images via PicGo or PicList on this computer.")),
                    switch("pref-picgo", p.picgo_auto).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.picgo_auto = !p.picgo_auto, cx)))).into_any_element(),
                #[cfg(not(any(mobile, target_family = "wasm")))]
                row(tr("图床接口", "Upload URL"), desc(tr("仅限本机，留空使用默认地址。", "Loopback only. Leave blank for the default.")),
                    Field::new("picgo-url").sized(FieldSize::Sm).w(px(252.)).child(div().flex_1().min_w_0().child(self.picgo_field.clone()))).into_any_element(),
                #[cfg(not(any(mobile, target_family = "wasm")))]
                row("PicGo / PicList", desc(tr("仅检测连接，不上传图片。", "Checks the connection without uploading an image.")),
                    Button::outline("picgo-check").sized(ButtonSize::Sm).label(tr("检测连接", "Check connection")).on_click(cx.listener(|_, _, _, cx| {
                        let raw = prefs().picgo_endpoint;
                        cx.spawn(async move |this, cx| {
                            let ok = cx.background_spawn(async move { crate::editor::picgo::reachable(&raw) }).await;
                            let _ = this.update(cx, |w, cx| {
                                if ok { w.show_toast_kind(ui::ToastKind::Success, tr("图床服务已连接", "Image server connected"), cx) }
                                else { w.show_toast_kind(ui::ToastKind::Error, tr("请检查图床的本机接口地址", "Check the local image server URL"), cx) }
                            });
                        }).detach();
                    }))).into_any_element(),
                row(tr("插入图片的默认宽度", "Width of new pictures"), desc(tr("拖入、粘贴或选取的图片插入时的宽度。之后仍可拖动图片边缘调整；把图片拖到另一张图片的左右两侧，可以并排放在一行。", "How wide a dropped, pasted or picked picture comes in. You can still drag its edges later; drag a picture to the left or right of another to put them side by side.")), {
                    // the toolbar's steps (#639, #640); "fit" and "half" are 100% and 50% as they were
                    let sel = match p.image_width.as_str() { "25" => 1, "half" | "50" => 2, "75" => 3, "fit" | "100" => 4, _ => 0 };
                    self.select("image-width", vec![tr("原始大小", "Original size"), tr("页宽的 25%", "25% of the page"), tr("页宽的 50%", "50% of the page"), tr("页宽的 75%", "75% of the page"), tr("页宽的 100%", "100% of the page")], sel,
                        |w, i, cx| w.set_pref(|p| p.image_width = ["", "25", "half", "75", "fit"][i].into(), cx), cx)
                }).into_any_element(),
                row(tr("插入图片的对齐方式", "Alignment of new pictures"), desc(tr("拖入、粘贴或选取的图片插入时的位置。之后仍可在图片工具条上改。", "Where a dropped, pasted or picked picture sits. You can still change it from the picture's toolbar.")),
                    segmented("pref-image-align", &[tr("居中", "Center"), tr("靠左", "Left")], usize::from(p.image_align == "left"),
                        |w, i, cx| w.set_pref(|p| p.image_align = if i == 1 { "left".into() } else { String::new() }, cx), cx)).into_any_element(),
                // #833: each top-level folder keeps it (merged meta), set on all at once
                row(tr("图片存放位置", "Where pictures are kept"), desc(tr("新插入的图片和附件放在文档旁的「文档名.assets」文件夹里，随文档移动、复制和删除；或统一放在顶层文件夹的 .assets 里。已有的图片不搬动。", "New pictures and attachments go in a “name.assets” folder beside their document, and move, copy and get deleted with it; or all in the top-level folder’s .assets. Pictures already there stay where they are.")),
                    segmented("pref-assets-beside", &[tr("跟随文档", "With the document"), tr("顶层文件夹", "Top-level folder")], usize::from(!self.store.assets_beside()),
                        |w, i, cx| { if let Err(e) = w.store.set_assets_beside(i == 0) { log::warn!("图片存放位置: {e}"); } cx.notify(); }, cx)).into_any_element(),
            ]))
            .child(group("group-comments", Some(tr("评论", "Comments")), vec![
                row(tr("评论栏", "Comments pane"), desc(tr("需要时打开：文档不再自动展开评论栏，点顶栏的评论按钮打开；鼠标停在评论的文字上可以快速查看。", "When needed: documents don’t open the pane on their own; the Comments button in the top bar opens it. Rest the pointer on commented text for a quick look.")),
                    segmented("pref-comment-pane", &[tr("始终显示", "Always"), tr("需要时打开", "When needed")], usize::from(p.comment_pane == "demand"),
                        |w, i, cx| w.set_pref(|p| p.comment_pane = if i == 1 { "demand".into() } else { String::new() }, cx), cx)).into_any_element(),
            ]))
            .child(group("group-history", Some(tr("版本历史", "Version history")), self.history_rows(cx)))
            .when(crate::local_files::can_reveal(), |d| d.child(group("group-recovery", None, vec![row(tr("恢复副本", "Recovery copies"),
                desc(tr("文件在别处少了内容，或选择了冲突的另一个版本时，被替换的内容会存一份在这台电脑上，保留 90 天。", "When a file loses text elsewhere, or you pick a side of a conflict, what was replaced is kept on this computer for 90 days.")),
                button("open-recovery", tr("打开文件夹", "Open folder")).on_click(cx.listener(|w, _, _, cx| {
                    let Some(dir) = w.store.copies_folder() else { return };
                    let _ = std::fs::create_dir_all(&dir);
                    if crate::devtools::scripted() { eprintln!("devtools: open {}", dir.display()) } else { cx.open_with_system(&dir) }
                }))).into_any_element()])))
            .child(self.spelling_group(window, cx))
            .into_any_element()
    }

    /// 外观's two font rows (界面字体, 文档字体): the family in use and a list of
    /// every family the system has. `about` describes the row; a family that
    /// was uninstalled since it was picked says so instead.
    fn font_row(&self, target: FontTarget, title: &'static str, about: &'static str, cx: &mut Context<Self>) -> Div {
        let family = target.current();
        let description = if family.is_empty() || crate::fonts::installed(&family, cx) {
            desc(about)
        } else if let Some(e) = crate::font_downloads::by_family(&family) {
            Some(if crate::font_downloads::pending(&e.id) { tr("正在载入这个字体…", "Loading that font…").into() }
                else { tr("这个字体还没下载（或已被删除），暂时用默认字体显示。打开列表可以重新下载。", "That font isn't downloaded (or was deleted); the default face stands in. Open the list to download it again.").into() })
        } else {
            Some(tr("这个字体没有安装，暂时用默认字体显示。", "That font isn't installed; the default face stands in for now.").into())
        };
        row(title, description, {
            let anchors = self.font_anchors.clone();
            let key = target.key();
            let label: SharedString = if family.is_empty() { target.reset_label().into() }
                else { crate::font_downloads::by_family(&family).map_or_else(|| family.clone(), |e| e.name().to_string()).into() };
            let open = self.font_menu.as_ref().is_some_and(|m| m.target == target);
            popup_button(format!("{}-font-picker", target.key()), label, open)
                .child(canvas(move |b, _, _| { anchors.borrow_mut().insert(key, b); }, |_, _, _, _| {}).absolute().inset_0())
                .children(crate::devtools::anchor_probe(format!("{}-font-picker", target.key())))
                .relative()
                .on_click(cx.listener(move |w, _, window, cx| w.toggle_font_menu(target, window, cx)))
        })
    }

    fn appearance_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = prefs().theme_id();
        let list = themes::themes();
        let sel = list.iter().find(|t| t.id == current).or_else(|| list.first());
        let (sel_id, sel_name, sel_path, customized, own, warnings) = match sel {
            Some(t) => (t.id.clone(), t.name().to_string(), t.path.clone(), t.customized(), t.bundled.is_none(), t.warnings.clone()),
            None => ("craft".into(), "Craft".into(), None, false, false, vec![]),
        };
        drop(list);
        let errors = themes::errors();
        let where_: SharedString = match &sel_path {
            // Inside the library: the short path (the full one wraps on narrow windows).
            Some(p) => p.strip_prefix(crate::store::Store::active_dir()).unwrap_or(p).display().to_string().into(),
            None => tr("内置主题", "Built in").into(),
        };
        let (edit_id, dup_id, rm_id, open_id) = (sel_id.clone(), sel_id.clone(), sel_id.clone(), sel_id);
        let picker = self.theme_select(&current, sel_name, open_id, cx);
        // One group, top to bottom: the choice, how it looks, its stylesheet.
        // The preview is a page of the theme on a quiet band, like a sheet on a desk.
        // The page itself, the group's last row: no frame around it.
        let shown = { let list = themes::themes(); list.iter().find(|t| t.id == current).or_else(|| list.first()).map(|t| sample_page(t, PAGE_S)) };
        let sample = div().w_full().h(px(640.)).children(shown);
        div().w_full().flex().flex_col().gap(px(crate::design::geo().section_gap))
            .child(div().w_full().flex().flex_col().gap(px(crate::design::geo().section_gap))
                .child(group("group-appearance", None, [
                    Some(row(tr("外观", "Appearance"), None, {
                        let at = match prefs().appearance.as_str() { "light" => 1, "dark" => 2, _ => 0 };
                        segmented("appearance", &[tr("跟随系统", "System"), tr("浅色", "Light"), tr("深色", "Dark")], at,
                            |w, i, cx| w.set_pref(|p| p.appearance = ["", "light", "dark"][i].into(), cx), cx)
                    }).into_any_element()),
                    Some(row(tr("动画", "Animation"), Some(tr("克制：切换即时，只有拖拽带动画。丰富：侧栏开合、展开收起、选中和悬停也带动画。", "Low: switching is instant, only dragging animates. High: showing the sidebar, folding, selection and hover animate too.").into()),
                        segmented("motion", &[tr("克制", "Low"), tr("丰富", "High")], usize::from(prefs().motion == "high"),
                            |w, i, cx| w.set_pref(|p| p.motion = ["", "high"][i].into(), cx), cx)).into_any_element()),
                    // 表情样式: Fluent Emoji's pictures, the same on every desktop, or the system's
                    crate::emoji_style::available().then(|| row(tr("表情样式", "Emoji style"), Some(tr("Fluent：最常用的表情在 macOS、Windows 和 Linux 上画得一样，其余仍用系统的。", "Fluent: the most used emoji look the same on macOS, Windows and Linux; the rest stay the system's.").into()),
                        segmented("emoji-style", &["Fluent", tr("系统", "System")], usize::from(prefs().emoji_style == "system"),
                            |w, i, cx| { w.set_pref(|p| p.emoji_style = ["", "system"][i].into(), cx); crate::emoji_style::apply(cx); cx.refresh_windows(); }, cx)).into_any_element()),
                    // 窗口背景: the sidebar sits on the desktop material by
                    // default; a busy wallpaper behind it can be distracting. (A browser has none; iOS neither.)
                    (!cfg!(target_family = "wasm") && !cfg!(mobile)).then(|| row(tr("窗口背景", "Window background"), Some(tr("默认让侧栏透出桌面的毛玻璃。开启后整个窗口不透明，背景里动的东西不会透进来。", "By default the sidebar shows the desktop through a frosted surface. Turn this on for an opaque window.").into()),
                        switch("pref-opaque", prefs().opaque_window).on_click(cx.listener(|w, _, window, cx| {
                            w.set_pref(|p| p.opaque_window = !p.opaque_window, cx);
                            window.refresh();
                        }))).into_any_element()),
                ].into_iter().flatten().collect()))
                // 界面, then 文档: each font before its size, and the document theme last, right above
                // the sample it shapes (the user's order, 2026-11-25)
                .child(group("group-interface", Some(tr("界面", "Interface")), vec![
                    // 界面字体: the chrome — sidebar, menus, this page.
                    self.font_row(FontTarget::Ui, tr("界面字体", "Interface font"),
                        tr("侧栏、菜单和设置页用这个字体；文档用下面的「文档字体」。", "The sidebar, menus and settings use it; the note has its own below."), cx).into_any_element(),
                    // 界面字号: the sidebar and this page together, so the pairs
                    // (label, description) stay in proportion.
                    row(tr("界面字号", "Interface size"), None, {
                        let sel = match prefs().ui_font.as_str() { "small" => 0, "large" => 2, _ => 1 };
                        segmented("ui-font", &[tr("小", "Small"), tr("标准", "Default"), tr("大", "Large")], sel,
                            |w, i, cx| w.set_pref(|p| p.ui_font = ["small", "", "large"][i].into(), cx), cx)
                    }).into_any_element(),
                ]))
                .child(group("group-document", Some(tr("文档", "Document")), vec![
                    // 文档字体: every family the system has, for the note's
                    // body text and headings (code keeps the theme's).
                    self.font_row(FontTarget::Doc, tr("文档字体", "Document font"),
                        tr("正文和标题用这个字体；代码用下面的「代码字体」。", "Body text and headings use it; code has its own below."), cx).into_any_element(),
                    // 代码字体 (#495): inline code and code blocks; the theme's monospace face until one is picked.
                    self.font_row(FontTarget::Code, tr("代码字体", "Code font"),
                        tr("行内代码和代码块用这个字体，建议选等宽字体。", "Inline code and code blocks use it; a monospace face suits best."), cx).into_any_element(),
                    // 第二字体: what the two above lack (a Latin face's Chinese, rare symbols) comes from it
                    // before the system's own fallbacks.
                    self.font_row(FontTarget::Fallback, tr("第二字体", "Fallback font"),
                        tr("文档字体或代码字体缺字时，先用这个字体显示，再交给系统。", "Characters the document or code font lacks use it before the system's own."), cx).into_any_element(),
                    // 正文字号: the note's text, headings and code together (themes::doc_len).
                    // Presets and 自定义: a custom size (12–28pt) steps by 1 under the presets; a size that
                    // is a preset's lights that preset unless 自定义 was picked this time.
                    row(tr("正文字号", "Text size"), None, {
                        let body = themes::active().num("page.size");
                        let pref = prefs().doc_size.clone();
                        let pt = themes::doc_size_pt(&pref, body);
                        let preset = themes::DOC_PRESETS.iter().position(|n| themes::doc_size_pt(n, body) == pt);
                        let custom = DOC_CUSTOM.with(|c| c.get()) || preset.is_none();
                        let sel = if custom { 4 } else { preset.unwrap_or(1) };
                        let step = move |d: f32| move |_: &mut SettingsView, _: &ClickEvent, _: &mut Window, cx: &mut Context<SettingsView>| {
                            let next = (pt + d).clamp(themes::DOC_MIN, themes::DOC_MAX);
                            if next != pt { cx.emit(SettingsAsk::DocSize(format!("{next}"))) }
                        };
                        // five choices are wider than a phone: there they wrap to a second line rather than run off the card
                        div().flex_none().max_w_full().flex().flex_col().when(cfg!(mobile), |d| d.items_start()).when(!cfg!(mobile), |d| d.items_end()).gap(px(10.))
                            .child(segmented("doc-size", &[tr("小", "Small"), tr("标准", "Default"), tr("大", "Large"), tr("特大", "Extra large"), tr("自定义", "Custom")], sel,
                                move |w, i, cx| {
                                    DOC_CUSTOM.with(|c| c.set(i == 4));
                                    // 自定义 starts at the size in force; a preset brings its own
                                    w.set_pref(|p| p.doc_size = if i == 4 { format!("{pt}") } else { themes::DOC_PRESETS[i].into() }, cx)
                                }, cx).when(cfg!(mobile), |s| s.max_w_full().flex_wrap().h_auto()))
                            .when(custom, |d| d.child(div().flex_none().flex().items_center().gap(px(12.))
                                .child(button("doc-size-minus", "−").on_click(cx.listener(step(-1.))))
                                .child(div().w(px(56.)).flex().items_center().justify_center().text_size(px(theme::ui_font())).text_color(Theme::text()).child(format!("{pt} pt")))
                                .child(button("doc-size-plus", "+").on_click(cx.listener(step(1.))))))
                    }).into_any_element(),
                    // 行高 / 段间距 (#591): presets and 自定义 like 正文字号, every note alike; the sample
                    // page above follows as it changes. 标准 is the document theme's own.
                    row(tr("行高", "Line height"), desc(tr("正文行与行之间的距离，所有文档统一生效。", "Space between lines of body text, in every note.")), {
                        let st = themes::active();
                        let pref = prefs().line_height.clone();
                        let theme_f = st.num("page.line") / st.num("page.size").max(1.);
                        let f = themes::line_factor(&pref).unwrap_or((theme_f * 10.).round() / 10.);
                        let preset = themes::LINE_PRESETS.iter().position(|n| *n == pref.trim());
                        let custom = LINE_CUSTOM.with(|c| c.get()) || preset.is_none();
                        let sel = if custom { 3 } else { preset.unwrap_or(1) };
                        let step = move |d: f32| move |w: &mut SettingsView, _: &ClickEvent, _: &mut Window, cx: &mut Context<SettingsView>| {
                            let next = ((f + d) * 10.).round() / 10.;
                            let next = next.clamp(themes::LINE_MIN, themes::LINE_MAX);
                            if next != f { w.set_pref(|p| p.line_height = format!("{next}"), cx) }
                        };
                        div().flex_none().max_w_full().flex().flex_col().when(cfg!(mobile), |d| d.items_start()).when(!cfg!(mobile), |d| d.items_end()).gap(px(10.))
                            .child(segmented("line-height", &[tr("紧凑", "Compact"), tr("标准", "Default"), tr("宽松", "Relaxed"), tr("自定义", "Custom")], sel,
                                move |w, i, cx| {
                                    LINE_CUSTOM.with(|c| c.set(i == 3));
                                    w.set_pref(|p| p.line_height = if i == 3 { format!("{f}") } else { themes::LINE_PRESETS[i].into() }, cx)
                                }, cx).when(cfg!(mobile), |s| s.max_w_full().flex_wrap().h_auto()))
                            .when(custom, |d| d.child(div().flex_none().flex().items_center().gap(px(12.))
                                .child(button("line-height-minus", "−").on_click(cx.listener(step(-0.1))))
                                .child(div().w(px(56.)).flex().items_center().justify_center().text_size(px(theme::ui_font())).text_color(Theme::text()).child(format!("{f:.1}")))
                                .child(button("line-height-plus", "+").on_click(cx.listener(step(0.1))))))
                    }).into_any_element(),
                    row(tr("段间距", "Paragraph spacing"), desc(tr("段落、列表项之间的距离，所有文档统一生效。", "Space between paragraphs and list items, in every note.")), {
                        let st = themes::active();
                        let pref = prefs().para_gap.clone();
                        let body = themes::doc_len(st.num("page.size"));
                        let g = themes::gap_for(&pref, st.num("p.gap"), body);
                        let preset = themes::GAP_PRESETS.iter().position(|n| *n == pref.trim());
                        let custom = GAP_CUSTOM.with(|c| c.get()) || preset.is_none();
                        let sel = if custom { 3 } else { preset.unwrap_or(1) };
                        let step = move |d: f32| move |w: &mut SettingsView, _: &ClickEvent, _: &mut Window, cx: &mut Context<SettingsView>| {
                            let next = (g + d).clamp(themes::GAP_MIN, themes::GAP_MAX);
                            if next != g { w.set_pref(|p| p.para_gap = format!("{next}"), cx) }
                        };
                        div().flex_none().max_w_full().flex().flex_col().when(cfg!(mobile), |d| d.items_start()).when(!cfg!(mobile), |d| d.items_end()).gap(px(10.))
                            .child(segmented("para-gap", &[tr("紧凑", "Compact"), tr("标准", "Default"), tr("宽松", "Relaxed"), tr("自定义", "Custom")], sel,
                                move |w, i, cx| {
                                    GAP_CUSTOM.with(|c| c.set(i == 3));
                                    w.set_pref(|p| p.para_gap = if i == 3 { format!("{g}") } else { themes::GAP_PRESETS[i].into() }, cx)
                                }, cx).when(cfg!(mobile), |s| s.max_w_full().flex_wrap().h_auto()))
                            .when(custom, |d| d.child(div().flex_none().flex().items_center().gap(px(12.))
                                .child(button("para-gap-minus", "−").on_click(cx.listener(step(-2.))))
                                .child(div().w(px(56.)).flex().items_center().justify_center().text_size(px(theme::ui_font())).text_color(Theme::text()).child(format!("{g} pt")))
                                .child(button("para-gap-plus", "+").on_click(cx.listener(step(2.))))))
                    }).into_any_element(),
                    row(tr("首行缩进", "First-line indent"), desc(tr("正文首行缩进两个字。只影响显示和打印，保留原文。", "Indent the first line of body paragraphs by two ems on screen and in print. The text stays unchanged.")),
                        switch("pref-first-line-indent", prefs().first_line_indent).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.first_line_indent = !p.first_line_indent, cx)))).into_any_element(),
                    // 默认页宽 (#585, #604): what a document takes until its 「…」 › 页宽 picks one.
                    row(tr("默认页宽", "Default page width"), desc(tr("文档的正文宽度。在单篇文档的「…」菜单里选过页宽的，按它自己的。", "How wide a note's text runs. A note given its own width in its ··· menu keeps it.")), {
                        let sel = page_width_of(&prefs().page_width) as usize;
                        segmented("page-width", &[tr("标准", "Standard"), tr("较宽", "Wide"), tr("全宽", "Full width")], sel,
                            |w, i, cx| w.set_pref(|p| p.page_width = ["", "wide", "full"][i].into(), cx), cx)
                    }).into_any_element(),
                    // 标题 (#558): the page title's size, or none above the text until the caret goes to it.
                    row(tr("标题", "Title"), desc(tr("文档顶部的大标题。隐藏后只在光标移到标题时显示，标题和文件名不受影响。", "The large title at the top of a note. When hidden it shows only while the caret is in it; the title and file name stay.")), {
                        let sel = title_mode_of(&prefs().title_size) as usize;
                        segmented("title-size", &[tr("标准", "Default"), tr("小", "Small"), tr("隐藏", "Hidden")], sel,
                            |w, i, cx| w.set_pref(|p| p.title_size = ["", "small", "hidden"][i].into(), cx), cx)
                    }).into_any_element(),
                    // 文档信息: the row under the title, off by default (each document can still hide it or pick its items).
                    row(tr("文档信息", "Document info"), desc(tr("在标题下方显示创建时间和最近修改时间。", "Shows when a note was created and last modified, under its title.")),
                        switch("pref-doc-info", prefs().doc_info).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.doc_info = !p.doc_info, cx)))).into_any_element(),
                    // 文档属性: the properties panel under the title, off by default; on, a document still shows it
                    // only when it has some or one is added from the title's 添加属性.
                    row(tr("文档属性", "Document properties"), desc(tr("在标题下方显示文档的属性，可以从标题的「添加属性」添加。关闭后属性仍保留在文件里。", "Shows a note's properties under its title; add them from Add property by the title. Off, they stay in the file.")),
                        switch("pref-doc-props", prefs().doc_props).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.doc_props = !p.doc_props, cx)))).into_any_element(),
                    // 文档大纲 (#518): which margin the outline takes, or none (`hide_outline` stays the off switch).
                    row(tr("文档大纲", "Outline"), desc(tr("在正文旁显示标题目录。", "Shows the headings beside the text.")), {
                        let p = prefs();
                        let sel = if p.hide_outline { 2 } else { usize::from(p.outline_right) };
                        segmented("pref-outline", &[tr("左侧", "Left"), tr("右侧", "Right"), tr("关闭", "Off")], sel,
                            |w, i, cx| w.set_pref(|p| { p.hide_outline = i == 2; if i < 2 { p.outline_right = i == 1 } }, cx), cx)
                    }).into_any_element(),
                    row(tr("文档主题", "Document theme"), None, picker).into_any_element(),
                    sample.into_any_element(),
                ].into_iter().chain(THEME_CSS.then(|| {
                    row(tr("主题 CSS", "Theme CSS"), Some(where_),
                        div().flex().items_center().gap(px(8.))
                            .when(customized || own, |d| d.child(link_button("theme-remove", if customized { tr("恢复默认", "Restore") } else { tr("删除", "Delete") })
                                .on_click(cx.listener(move |w, _, _, cx| w.remove_theme(&rm_id, cx)))))
                            .child(button("theme-duplicate", tr("复制为新主题", "Duplicate")).on_click(cx.listener(move |w, _, _, cx| w.duplicate_theme(&dup_id, cx))))
                            .child(button("theme-edit", tr("编辑 CSS", "Edit CSS")).on_click(cx.listener(move |w, _, _, cx| w.edit_theme(&edit_id, cx))))).into_any_element()
                })).collect()))
                .children(errors.into_iter().chain(warnings.into_iter().take(8).map(|w| format!("{}：{w}", tr("未生效", "Ignored")))).map(|e| div().px(px(4.)).text_size(px(theme::ui_font_small())).line_height(px(theme::ui_font_small() + 6.)).text_color(Theme::danger()).child(e)))
                )
            .into_any_element()
    }

    /// 版本历史: the retention count is stored in the library, so every
    /// window sees it; the cached copy only avoids reading a file per frame.
    fn change_history_limit(&mut self, delta: i32, cx: &mut Context<Self>) {
        let next = (self.store.history_limit() as i32 + delta).clamp(1, 30) as u32;
        if self.store.set_history_limit(next).is_err() { return }
        // Every window's settings page shows the number as cached (`HISTORY_LIMIT`); saving
        // always reads the library, so this is display-only.
        HISTORY_LIMIT.store(next, std::sync::atomic::Ordering::Relaxed);
        cx.refresh_windows();
    }

    /// 设置 › 同步's part that only this computer has: each top-level folder's place and 添加文件夹. Every top-level folder alike, each with
    /// its own 回收站 and history.
    pub(crate) fn local_folders(&self, cx: &mut Context<Self>) -> crate::cloud::ui::page::Local {
        let short = |root: &std::path::Path| if cfg!(target_os = "windows") { root.display().to_string() } else if cfg!(target_os = "android") { crate::ui::tilde(root) } else {
            dirs::home_dir().and_then(|h| root.strip_prefix(h).ok().map(|r| format!("~/{}", r.display()))).unwrap_or_else(|| root.display().to_string())
        };
        let mut drives = std::collections::HashMap::new();
        let rows = self.store.top_folders().into_iter().map(|(key, _, path, error)| {
            if let Some(d) = fdl_core::store::sync_drive(&path) { drives.insert(key.clone(), d); }
            let place = match &error { Some(e) => format!("{} · {}", short(&path), diagnostic(e)), None => short(&path) };
            (key, place)
        }).collect();
        // A new folder is made in the system's own open panel (its 新建文件夹 button), not here.
        // one light row at the list's foot; what it does is its hover text
        let g = crate::design::geo();
        let add = div().w_full().px(px(g.item_px - 8.)).py(px(g.item_py - 6.)).flex()
            .child(Button::ghost("open-folder").icon("plus").label(if cfg!(target_os = "android") { tr("导入文件夹副本…", "Import a folder copy…") } else { tr("添加文件夹", "Add a folder") })
                .tip(tr("原位使用电脑上的文件夹，直接编辑里面的文件，显示在侧栏里；要新的文件夹，在选择窗口里新建。", "Uses a folder on your computer where it is, editing its files directly, and shows it in the sidebar; for a new one, make it in the picker."), None)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsAsk::AddFolder))))
            .into_any_element();
        #[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
        let under = self.mirror_rows(cx);
        #[cfg(any(target_family = "wasm", target_os = "ios", target_os = "android"))]
        let under = Default::default();
        crate::cloud::ui::page::Local { rows, add, drives, under }
    }

    /// A synced folder's ⋯ › 镜像到 Git 仓库… in Settings › Sync (`Act::Mirror`).
    pub(crate) fn open_mirror(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
        self.open_mirror_form(key, window, cx);
        #[cfg(any(target_family = "wasm", target_os = "ios", target_os = "android"))]
        let _ = (key, window, cx);
    }

    /// 通用 › 快速笔记: where 新建笔记窗口 and the global shortcut put a note, and how it is named.
    fn quick_notes(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![];
        // 快速笔记保存到 (2.8): a choice once there is one to make.
        let open: Vec<(String, String)> = self.store.top_folders().into_iter().filter(|r| r.3.is_none()).map(|r| (r.0, r.1)).collect();
        if open.len() > 1 {
            let at = self.store.quick_note_folder().and_then(|k| open.iter().position(|r| r.0 == k)).unwrap_or(0);
            let keys: Vec<String> = open.iter().map(|r| r.0.clone()).collect();
            rows.push(row(tr("快速笔记保存到", "Quick notes go to"), desc(tr("「新建笔记窗口」和全局快捷键记下的笔记放在这个文件夹里。", "Notes from New Note Window and the global shortcut are saved in this folder.")),
                self.select("quick-note-folder", open.into_iter().map(|r| r.1).collect(), at, move |w, i, cx| { let k = keys[i].clone(); w.set_pref(|p| p.quick_note_folder = k, cx) }, cx)).into_any_element());
        }
        let field = |id: &'static str, f: &Entity<crate::design::Input>| Field::new(id).sized(FieldSize::Sm).w(px(200.)).child(div().flex_1().min_w_0().child(f.clone()));
        let drop_empty = prefs().quick_note_drop_empty;
        rows.extend([
            row(tr("子文件夹", "Subfolder"), desc(tr("放在快速笔记文件夹里的哪个文件夹，用 / 分隔，没有就新建。也可以用下面的日期代码。", "Where in the quick notes folder they go, separated by /; missing folders are made. The date codes below work here too.")),
                field("quick-note-path", &self.quick_path_field)).into_any_element(),
            row(tr("名称格式", "Name format"), desc(tr("新快速笔记的标题：YYYY 年、MM 月、DD 日、HH 时、mm 分、ss 秒，方括号里的文字原样保留。留空则不命名。", "The title a new quick note gets: YYYY year, MM month, DD day, HH hour, mm minute, ss second; text in [brackets] stays as written. Empty: untitled.")),
                field("quick-note-name", &self.quick_name_field)).into_any_element(),
            row(tr("关闭时删除空白笔记", "Remove empty notes on close"), desc(tr("什么都没写就关掉的快速笔记移到回收站。", "A quick note closed with nothing written in it goes to the Trash.")),
                switch("pref-quick-drop-empty", drop_empty).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.quick_note_drop_empty = !p.quick_note_drop_empty, cx)))).into_any_element(),
        ]);
        rows
    }

    /// 通用 › 版本历史: whether this computer keeps versions of each document (#611), how many, and clearing them.
    fn history_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let on = self.store.keeps_history();
        // a phone is no computer (on Chinese 本机 says either)
        let phone = cfg!(mobile);
        let mut rows = vec![row(if phone { tr("在这台设备上保存历史版本", "Keep versions on this device") } else { tr("保存本机历史版本", "Keep versions on this computer") },
            desc(tr("每篇文档的旧版本存在文件夹的 .quiet 里。云同步的历史版本另外保存，不受影响。", "Each document's earlier versions are kept in its folder's .quiet. Cloud sync keeps its own history, which this doesn't change.")),
            switch("pref-local-history", on).on_click(cx.listener(move |_, _, _, cx| {
                // Off asks first; on is at once.
                cx.emit(if on { SettingsAsk::HistoryOff } else { SettingsAsk::KeepHistory })
            }))).into_any_element()];
        if on {
            rows.push(row(tr("保留份数", "Versions kept"),
                desc(tr("每篇文档保留的历史版本数（1–30 份）", "Snapshots kept for each document (1–30)")),
                // narrower on iOS, where a phone's row leaves the description little room
                div().flex_none().flex().items_center().gap(px(if cfg!(mobile) { 4. } else { 12. }))
                    .child(button("history-minus", "−").on_click(cx.listener(|w, _, _, cx| w.change_history_limit(-1, cx))))
                    .child(div().w(px(if cfg!(mobile) { 28. } else { 40. })).flex().items_center().justify_center().text_size(px(theme::ui_font())).text_color(Theme::text()).child(HISTORY_LIMIT.load(std::sync::atomic::Ordering::Relaxed).to_string()))
                    .child(button("history-plus", "+").on_click(cx.listener(|w, _, _, cx| w.change_history_limit(1, cx))))).into_any_element());
        }
        rows.push(row(if phone { tr("清除这台设备上的历史版本", "Clear versions on this device") } else { tr("清除本机历史版本", "Clear versions on this computer") },
            desc(if phone { tr("删除这台设备上保存的所有版本，包括命名的版本。文档本身和云端历史不变。", "Deletes every version kept on this device, named ones too. Your documents and the cloud's history stay.") }
                else { tr("删除已经保存的所有本机版本，包括命名的版本。文档本身和云端历史不变。", "Deletes every version kept on this computer, named ones too. Your documents and the cloud's history stay.") }),
            button("history-clear", tr("清除…", "Clear…")).on_click(cx.listener(|w, _, _, cx| {
                let (n, bytes) = w.store.history_usage();
                cx.emit(SettingsAsk::ClearHistory(n, bytes))
            }))).into_any_element());
        rows
    }

    fn about_page(&self, cx: &mut Context<Self>) -> AnyElement {
        div().w_full().flex().flex_col().gap(px(crate::design::geo().section_gap)).child(div().w_full().pt(px(24.)).flex().flex_col().items_center().gap(px(10.))
            .child(img(about_icon()).size(px(88.)))
            .child(div().text_size(px(20.)).line_height(px(26.)).font_weight(FontWeight::SEMIBOLD).child("Quiet"))
            .child(div().text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 5.)).text_color(Theme::text_caption()).child(format!("{} {}", tr("版本", "Version"), env!("CARGO_PKG_VERSION"))))
            .child(div().text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).text_color(Theme::text_caption()).text_center()
                // the same line on every platform (the user, 2026-12-18)
                .child(tr("轻量、美观、高性能的本地笔记，为人与 Agent 协作而生。", "Beautiful, lightweight, high-performance local notes, made for people and agents to work together."))))
            // the web is always the latest build, iOS updates through the App Store / TestFlight: nothing to update here
            .when(!cfg!(any(target_family = "wasm", target_os = "ios")), |d| d.child(group("group-update", None, vec![update_row(cx).into_any_element()])))
            // The guides of this version beside the ones there are (a first launch's, maybe older).
            .child(group("group-guide", None, vec![row(tr("开始指南", "Getting started"), desc(tr("把这个版本的开始指南放进一个新文件夹，已有的指南和文档不变。", "Puts this version’s guide in a new folder; your existing guides and documents stay as they are.")),
                button("import-guide", tr("重新导入", "Re-import")).on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsAsk::ImportGuides)))).into_any_element()]))
            .child(group("group-repo", None, vec![
                row(tr("官网", "Website"), Some(SITE.trim_start_matches("https://").into()),
                    button("open-site", tr("打开", "Open")).on_click(|_, _, cx| { crate::urls::open(cx, SITE); })).into_any_element(),
                row(tr("项目主页", "Project page"), Some(REPO.trim_start_matches("https://").into()),
                    button("open-repo", tr("打开", "Open")).on_click(|_, _, cx| { crate::urls::open(cx, REPO); })).into_any_element()]))
            .into_any_element()
    }
}

/// 软件更新: where the updater stands and the one next step.
fn update_row(cx: &App) -> Div {
    use crate::update::State;
    let state = crate::update::state(cx);
    let (title, detail): (SharedString, Option<SharedString>) = match &state {
        State::Idle => (tr("软件更新", "Software update").into(), None),
        State::Unsupported => (tr("软件更新", "Software update").into(), desc(tr("这个版本不能自动更新，请从网站下载新版本。", "This copy cannot update itself. Download new versions from the website."))),
        State::Checking => (tr("正在检查更新…", "Checking for updates…").into(), None),
        State::Current => (tr("已是最新版本", "Quiet is up to date").into(), None),
        State::Available(m) => (crate::localized_format!("新版本 {} 可用", "Version {} is available", m.version).into(), None),
        State::Downloading(m) => (crate::localized_format!("正在后台下载 {}（{:.0}%）", "Downloading {} in the background ({:.0}%)", m.version, crate::update::progress(m) * 100.).into(), desc(tr("下载完成后会提示你重启。", "Quiet asks you to restart once it has downloaded."))),
        State::Ready(m, _) => (crate::localized_format!("{} 已准备好", "{} is ready to install", m.version).into(), desc(tr("重启后完成更新，打开的文档会先保存。", "Quiet restarts to finish; open documents are saved first."))),
        State::Installing(m) => (crate::localized_format!("{} 将在退出后安装", "{} installs when Quiet quits", m.version).into(), None),
        State::Failed(e) => (tr("更新失败", "Update failed").into(), Some(e.clone().into())),
    };
    let control = match &state {
        State::Checking | State::Downloading(_) | State::Installing(_) => None,
        State::Available(_) => Some(button("update-download", tr("下载更新", "Download")).on_click(|_, _, cx| crate::update::download(cx))),
        State::Ready(..) => Some(button("update-install", tr("重启以更新", "Restart to Update")).on_click(|_, _, cx| crate::update::install(cx))),
        _ => Some(button("update-check", tr("检查更新", "Check Now")).on_click(|_, _, cx| crate::update::check(true, cx))),
    };
    row(title, detail, div().children(control))
}
