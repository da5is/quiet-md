//! The sidebar's foot and headings: 设置, who is signed in (shadcn's NavUser) and their menu, the
//! 批量操作 toolbar; 置顶's heading folding it, 批量操作's 已选 N 项 with 全选 and 退出. Each says what
//! it asks (`FootAct`, `HeadAct`, `row_menu::BatchAct`); the window does it.
use super::row_menu::{BatchAct, OnBatch};
use crate::design::{Button, ButtonSize, MenuItem, MenuSeparator, Popover};
use crate::sidebar::{ACCOUNT_AVATAR, ACCOUNT_GAP, ACCOUNT_H, ACCOUNT_LABEL_H, ACCOUNT_LEFT, ACCOUNT_SLOT, Check, LIBRARY_H, ROW_DIVIDER, ROW_GAP, ROW_ICON, ROW_ITEM, ROW_R, SB_X, SECTION_H, SECTION_TOP, account_who, checkbox, footer_pad, footer_row, footer_slot};
use crate::theme::{self, Theme};
use crate::design::Pointer;
use crate::ui::{TipExt, icon};
use gpui::{prelude::FluentBuilder, *};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Where the sidebar's buttons and rows were last painted, by slot.
pub(crate) type Slots = Rc<RefCell<HashMap<String, Bounds<Pixels>>>>;

/// What the sidebar's foot asks.
#[derive(Clone, Copy)]
pub(crate) enum FootAct {
    Settings,
    /// The account menu hung off these bounds (the row's), or shut.
    Account(Option<Bounds<Pixels>>),
    SignIn,
    /// From the account menu: 设置, 账号 (设置 › 同步), 退出登录.
    MenuSettings,
    MenuAccount,
    SignOut,
}
pub(crate) type OnFoot = Rc<dyn Fn(FootAct, &mut Window, &mut App)>;

/// Who is signed in: the name, the email, the picture.
pub(crate) type Who = (String, String, Option<String>);

/// What the foot shows, the window's answers.
pub(crate) struct Foot {
    /// In 批量操作, and whether any row is checked.
    pub batch: Option<bool>,
    /// The web client and iOS: who is signed in, shadcn's NavUser, 设置 in its menu.
    pub nav_user: bool,
    /// What the system keeps at the window's bottom (a phone's gesture bar).
    pub inset: f32,
    pub who: Option<Who>,
    /// The account menu, hung off the row's bounds.
    pub menu: Option<Bounds<Pixels>>,
}

fn ask<A: Copy + 'static>(to: &Rc<dyn Fn(A, &mut Window, &mut App)>, a: A) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let to = to.clone();
    move |_, window, cx| to(a, window, cx)
}

/// The foot: 设置 (in 设置 the same row reads 返回, `settings.rs`, so one spot toggles), who is
/// signed in, or the 批量操作 toolbar.
pub(crate) fn foot(f: Foot, slots: &Slots, to: &OnFoot, batch: &OnBatch) -> Div {
    let settings = || footer_row("ft-settings", "settings-gear", crate::l10n::tr("设置", "Settings")).on_click(ask(to, FootAct::Settings));
    // The 批量操作 toolbar: ghost icon buttons.
    let footer_btn = |id: &'static str, name: &'static str, tip: &'static str, enabled: bool, on: bool| {
        Button::ghost(id).w(px(36.)).h(px(32.)).icon(if on { format!("{name}-filled") } else { name.to_string() }).selected(on).disabled(!enabled).tip(tip, None)
    };
    let on = f.batch.is_some();
    let some = f.batch.unwrap_or(false);
    let menu = || f.menu.zip(f.who.clone()).map(|(b, who)| account_menu(b, who, to));
    div()
        .flex_none()
        .flex()
        .flex_col()
        // A phone's drawer has 设置 over who is signed in too: one tap rather than two through the menu
        // (#624). The two are rows of one list, as close as the tree's, down by the screen's end.
        .when(!on && cfg!(mobile), |d| {
            d.child(div().pt(px(6.)).pb(px(footer_pad(f.inset))).px(px(SB_X)).flex().flex_col().gap(px(ROW_GAP))
                .child(settings())
                .child(account_row(f.who.clone(), f.menu.is_some(), slots, to)))
                .children(menu())
        })
        .when(!on && !f.nav_user, |d| d.child(footer_slot(settings())))
        // The web client: who is signed in (设置 is in their menu), or 登录.
        .when(!on && f.nav_user && !cfg!(mobile), |d| d.child(footer_slot(account_row(f.who.clone(), f.menu.is_some(), slots, to))).children(menu()))
        // 批量操作 toolbar: 创建副本 | 移动到 | 删除, minus the cloud ones.
        .when(on, |d| {
            d.child(
                div().h(px(46.)).mx(px(SB_X + 6. + 10. - 18.)).flex().items_center().gap(px(4.))
                    .child(footer_btn("bt-copy", "copy", crate::l10n::text("创建副本"), some, false).on_click(ask(batch, BatchAct::Copy)))
                    .child(footer_btn("bt-move", "folder-input", crate::l10n::text("移动到"), some, false).on_click(ask(batch, BatchAct::Move)))
                    .child(footer_btn("bt-delete", "bin", crate::l10n::text("删除"), some, false).on_click(ask(batch, BatchAct::Delete))),
            )
        })
}

/// The web client's footer row (cloud-sync.md §12), shadcn's NavUser (sidebar-07): the avatar,
/// the name over the email and ChevronsUpDown, opening a menu with 设置, 账号 and 退出登录;
/// signed out, one 登录 row, which goes to Google.
fn account_row(who: Option<Who>, open: bool, slots: &Slots, to: &OnFoot) -> Stateful<Div> {
    let row = div().id("ft-account").pl(px(ACCOUNT_LEFT)).pr(px(4.)).flex().items_center().rounded(px(ROW_R)).cursor_default()
        .text_size(px(theme::ui_font())).text_color(Theme::sidebar_text()).hover(|s| s.bg(Theme::sidebar_hover()))
        .when(open, |d| d.bg(Theme::sidebar_hover()));
    match who {
        Some((name, email, picture)) => {
            let (record, lookup, to) = (slots.clone(), slots.clone(), to.clone());
            row.h(px(ACCOUNT_H)).relative()
                .child(account_who(&name, &email, picture, ACCOUNT_AVATAR, ACCOUNT_GAP))
                .child(icon("chevrons-up-down", 16., Theme::icon()).flex_none().ml(px(8.)))
                .child(canvas(move |b, _, _| { record.borrow_mut().insert(ACCOUNT_SLOT.into(), b); }, |_, _, _, _| {}).absolute().inset_0())
                // The menu's outside-press has closed it on this press already: a press on the row
                // closes it rather than reopening it. Where it opens comes from the row (`account_menu`).
                .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let at = if open { None } else { lookup.borrow().get(ACCOUNT_SLOT).copied() };
                    to(FootAct::Account(at), window, cx);
                })
        }
        // One action, as ChatGPT's or Linear's signed-out sidebars: the whole row is 登录, the
        // person in the avatar's place, so nothing moves when it turns into the account.
        None => row.h(px(ACCOUNT_H)).gap(px(ACCOUNT_GAP)).line_height(px(18.))
            .child(div().size(px(ACCOUNT_AVATAR)).flex_none().flex().items_center().justify_center().child(icon("ft-person", ROW_ICON, Theme::icon())))
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(crate::l10n::tr("登录", "Sign in")))
            .on_click(ask(to, FootAct::SignIn)),
    }
}

/// The account row's menu, hung off the row's measured bounds (side top, align start, sideOffset 4,
/// flipped and kept in the window as `hang` does), as wide as the row and no narrower than
/// shadcn's min-w-56; its label repeats who is signed in.
fn account_menu(b: Bounds<Pixels>, (name, email, picture): Who, to: &OnFoot) -> AnyElement {
    let item = |id: &'static str, label: &'static str| MenuItem::new(id).label(label);
    let menu_h = 2. * crate::design::menu::PAD + ACCOUNT_LABEL_H + 3. * ROW_ITEM + 2. * ROW_DIVIDER;
    let (pos, corner) = crate::design::hang(b, crate::design::Align::Start, Some(menu_h));
    let (modal, out) = (to.clone(), to.clone());
    let menu = Popover::new("account-menu").menu().w(px(f32::from(b.size.width).max(224.)))
        .modal(move |window, cx| modal(FootAct::Account(None), window, cx))
        .on_mouse_down_out(move |_, window, cx| out(FootAct::Account(None), window, cx))
        .child(div().h(px(ACCOUNT_LABEL_H)).px(px(4.)).flex().items_center().child(account_who(&name, &email, picture, 32., 8.)))
        .child(MenuSeparator::new())
        .child(item("am-settings", crate::l10n::tr("设置", "Settings")).on_click(ask(to, FootAct::MenuSettings)))
        .child(item("am-account", crate::l10n::tr("账号", "Account")).on_click(ask(to, FootAct::MenuAccount)))
        .child(MenuSeparator::new())
        .child(item("am-sign-out", crate::l10n::tr("退出登录", "Sign out")).on_click(ask(to, FootAct::SignOut)));
    deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(crate::design::menu::margin()).child(menu)).with_priority(crate::design::layer::MENU).into_any_element()
}

/// What the daily notes' row asks: today's note, the one before or after the page in front.
#[derive(Clone, Copy)]
pub(crate) enum DayAct { Today, Prev, Next }
pub(crate) type OnDay = Rc<dyn Fn(DayAct, &mut Window, &mut App)>;

/// 今天 above the folders, for an Obsidian vault with daily notes, its neighbours at the row's end;
/// `here`: today's note is the page in front.
pub(crate) fn days(here: bool, to: &OnDay) -> crate::design::focus::Focusable {
    let step = |id: &'static str, glyph: &'static str, tip: &'static str, key: &'static str, keys: &'static str, a: DayAct| Button::ghost(id).sized(ButtonSize::Xs).on_wash().icon(glyph)
        .tip(tip, Some(crate::shortcuts::hint(key, keys))).children(crate::devtools::anchor_probe(id)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click({ let to = to.clone(); move |_, window, cx| { cx.stop_propagation(); to(a, window, cx) } });
    footer_row("sb-today", "ft-date", crate::l10n::tr("今天", "Today")).when(here, |d| d.bg(Theme::sidebar_selected()))
        .child(div().flex_1())
        .child(step("sb-day-prev", "chevron-left", crate::l10n::tr("前一篇日记", "Previous daily note"), "daily::GoPrevDay", "⌥ + PageUp", DayAct::Prev))
        .child(step("sb-day-next", "chevron-right", crate::l10n::tr("后一篇日记", "Next daily note"), "daily::GoNextDay", "⌥ + PageDown", DayAct::Next))
        .children(crate::devtools::anchor_probe("sb-today"))
        .on_click(ask(to, DayAct::Today))
}

/// What a section heading asks: fold it; in 批量操作, check every row in scope (or none), or leave.
#[derive(Clone, Copy)]
pub(crate) enum HeadAct { Fold, All, Exit }
pub(crate) type OnHead = Rc<dyn Fn(HeadAct, &mut Window, &mut App)>;

/// A section heading: the title folds the list (an arrow appears on hover). In 批量操作, 我的文档's
/// (`idx` 1) is 已选 N 项 (`checked` of them) with 全选 (`all` already) and 退出.
pub(crate) fn section(idx: usize, title: impl AsRef<str>, folded: bool, checked: Option<(usize, bool)>, to: &OnHead) -> Div {
    let title = crate::l10n::label(title);
    let group = SharedString::from(format!("section-{idx}"));
    let trigger = |id: &'static str, name: &'static str| Button::ghost(id).sized(ButtonSize::Xs).on_wash().icon(name);
    let row = div().h(px(if idx == 1 { LIBRARY_H } else { SECTION_H })).pl(px(4.)).pt(px(SECTION_TOP)).flex().items_center().group(group.clone());
    if let (1, Some((n, all))) = (idx, checked) {
        return row
            .child(
                div()
                    .id("batch-all")
                    .ml(px(6.))
                    .size(px(14.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_control()
                    .group("batch-all")
                    .child(checkbox(if all { Check::On } else if n > 0 { Check::Partial } else { Check::Off }, false))
                    .on_click(ask(to, HeadAct::All)),
            )
            .child(div().flex_1().min_w_0().ml(px(8.)).text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).text_color(Theme::text()).child(crate::localized_format!("已选 {n} 项", "Selected: {n}")))
            .child(
                trigger("batch-exit", "x").ml(px(8.)).mr(px(4.))
                    .tip(crate::l10n::text("退出批量操作"), None)
                    .on_click(ask(to, HeadAct::Exit)),
            );
    }
    row.child(
        div()
            // Keyed by state so the tooltip is rebuilt after a toggle.
            .id(SharedString::from(format!("section-title-{idx}-{folded}")))
            .relative().children(crate::devtools::row_probe(title.clone()))
            .px(px(4.))
            .h(px(22.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .cursor_control()
            .hover(|s| s.bg(Theme::sidebar_hover()))
            .tip(if folded { crate::l10n::text("点击展开") } else { crate::l10n::text("点击折叠") }, None)
            .child(div().pr(px(4.)).text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).font_weight(FontWeight::SEMIBOLD).text_color(Theme::sidebar_section()).child(title))
            .child(
                div()
                    .when(!folded, |d| d.opacity(0.).group_hover(group, |s| s.opacity(1.)))
                    .child(icon(if folded { "chevron-right" } else { "chevron-down" }, 10., Theme::icon())),
            )
            .on_click(ask(to, HeadAct::Fold)),
    )
}
