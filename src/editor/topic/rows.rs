//! The rows of what is sent to a page (topic.rs), its menus and its keys.

use super::{Kind, Line, PaneMenu, Say, list};
use crate::design::{Pointer as _, Align, Button, ButtonGroup, ButtonSize, Field, FieldSize, MenuItem, MenuLabel, MenuSeparator, Popover, Spinner, color, focus, geo, hang, text};
use crate::editor::link::{LinkTo, page_link};
use crate::editor::links::{Glyph, Tab};
use crate::editor::view::{Editor, EditorEvent};
use crate::editor_theme::Theme;
use crate::editor_ui::{TipExt, ui_text};
use crate::l10n::{text as t, tr};
use crate::localized_format;
use crate::shell::OpenIn;
use crate::ui::icon;
use fdl_core::link_index::{Card, Resolved};
use fdl_core::sections::Role;
use fdl_core::topic_list::{Group, Order, Row, What};
use fdl_core::vault::Day;
use gpui::{prelude::FluentBuilder, *};
use std::cell::Cell;
use std::rc::Rc;

type Spot = Rc<Cell<Option<Bounds<Pixels>>>>;
/// Where the pane's menus hang from, as last drawn.
#[derive(Default)]
pub(super) struct Spots { view: Spot, field: Spot, choose: Spot }

fn spot(s: &Spot) -> impl IntoElement { let s = s.clone(); canvas(move |b, _, _| s.set(Some(b)), |_, _, _, _| {}).absolute().inset_0() }

/// A card's padding across, in a wide page and a narrow one.
const PAD: (f32, f32) = (20., 14.);
const NARROW: f32 = 480.;
/// A line of a section not read yet.
const LINE: f32 = 26.;

/// The day of a daily note, beside its name: the weekday when the name says the date already.
fn day_label(d: Day, name: &str) -> String {
    let w = fdl_core::time::weekday(d.year, d.month, d.day) as usize;
    let (zh, en) = (["星期一", "星期二", "星期三", "星期四", "星期五", "星期六", "星期日"][w], ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"][w]);
    let week = tr(zh, en);
    if name.contains(&d.to_string()) { return week.to_string() }
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][d.month.clamp(1, 12) as usize - 1];
    let (y, m, day) = (d.year, d.month, d.day);
    localized_format!("{week}，{y}年{m}月{day}日", "{week}, {month} {day}, {y}")
}

fn may_be(c: &Card) -> String {
    let (target, n) = (&c.route.target, c.ambiguous.len());
    localized_format!("[[{target}]] 可能是 {n} 篇笔记中的一篇", "[[{target}]] may be any of {n} notes")
}

// Tests: where each of those buttons was last drawn.
#[cfg(test)]
thread_local! { pub(in crate::editor) static DRAWN: std::cell::RefCell<std::collections::HashMap<String, Bounds<Pixels>>> = Default::default(); }
#[cfg(test)]
fn drawn(name: String) -> Option<AnyElement> { Some(canvas(move |b, _, _| DRAWN.with(|d| { d.borrow_mut().insert(name, b); }), |_, _, _, _| {}).absolute().inset_0().into_any_element()) }
#[cfg(not(test))]
fn drawn(_: String) -> Option<AnyElement> { None }

/// `say` of some conflict copies, each named with a button that opens it.
pub(in crate::editor) fn copies_line(id: &'static str, say: &str, of: Vec<(String, Option<String>)>, cx: &mut Context<Editor>) -> Div {
    let mut row = div().flex().flex_wrap().items_center().gap(px(8.)).font_family(crate::theme::ui_family()).cursor_default().child(quiet(say.to_string()));
    for (i, (path, page)) in of.into_iter().enumerate() {
        let name = list::stem(&path).to_string();
        row = row.child(match page {
            Some(page) => Button::outline((id, i)).sized(ButtonSize::Xs).label(name).max_w(px(280.)).tip_above(tr("打开这个副本", "Open this copy"), None)
                .on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| cx.emit(EditorEvent::OpenDoc(page.clone(), OpenIn::click(&ev.modifiers(), cx)))))
                .children(crate::devtools::anchor_probe(format!("{id} {i}"))).children(drawn(format!("{id} {i}"))).into_any_element(),
            None => quiet(name).into_any_element(),
        });
    }
    row
}

fn quiet(s: impl Into<SharedString>) -> Div { div().text_size(px(text::SM)).line_height(px(text::SM_LINE)).text_color(color::muted_foreground()).child(ui_text(s)) }

impl Editor {
    /// Row `n` of what is sent to the page, in its text column.
    pub(in crate::editor) fn topic_row(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (ml, w) = (self.layout.ml, self.content_width());
        let Some(p) = &self.topic else { return div().into_any_element() };
        let Some(Line { kind, id, .. }) = p.rows.get(n).cloned() else { return div().into_any_element() };
        // the keys are on this row
        let on = focus::visible() && p.cursor == Some(id) && p.focus.is_focused(window);
        let ring = |r: f32| on.then(|| focus::ring(r));
        let el = match kind {
            Kind::End => return div().h(px(if self.day_rows() > 0 { 0. } else { self.below_h })).w_full().into_any_element(),
            Kind::Head => self.topic_head(w, cx).into_any_element(),
            Kind::Filters => self.topic_filters(cx).into_any_element(),
            Kind::Say(Say::Copies) => {
                let of = p.s.links.as_ref().map(|l| l.topic.left_out.iter().map(|c| (c.clone(), l.ids.get(c).cloned())).collect()).unwrap_or_default();
                copies_line("topic-copy", tr("OneDrive 的冲突副本也链接到这里，它们的内容没有列出：", "Conflict copies OneDrive made link here too. What they say is not listed:"), of, cx).pt(px(16.)).into_any_element()
            }
            Kind::Say(s) => {
                let line = match s {
                    Say::Nothing => tr("还没有内容链接到这里。标题里链接了这个页面的段落会显示在这里。", "Nothing links here yet. Sections whose heading links to this page will show here.").to_string(),
                    Say::OnlyMentioned => tr("还没有标题或列表项链接到这里", "No heading or list item links here yet").to_string(),
                    Say::Filtered => tr("没有符合筛选条件的内容", "Nothing passes the filters").to_string(),
                    Say::NotNamed => tr("没有笔记只提到这个页面的名字而没有链接", "No note names this page without linking to it").to_string(),
                    Say::NoLinks => t("本文暂未引用其它文档").to_string(),
                    Say::Copies => String::new(),
                    Say::Unread(n) => localized_format!("{n} 篇笔记还没有下载，这里没有它们的内容", "{n} notes are not downloaded yet: what they send here is not shown"),
                };
                quiet(line).pt(px(if s == Say::Nothing { 0. } else { 16. })).into_any_element()
            }
            Kind::Sent(Row::Topic { path, cards }) => {
                let page = path.as_ref().and_then(|x| p.id_of(x)).cloned();
                div().pt(px(28.)).flex().items_center().gap(px(8.)).child(
                    div().id(("topic-group", n)).min_w_0().px(px(4.)).mx(px(-4.)).rounded(px(6.)).truncate().text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(color::foreground())
                        .child(ui_text(path.as_deref().map_or_else(|| tr("其他", "Everything else").to_string(), |p| list::stem(p).to_string())))
                        .when_some(page, |d, page| {
                            let to = page.clone();
                            page_link(d.cursor_control().hover(|s| s.bg(color::muted())).on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| cx.emit(EditorEvent::OpenDoc(page.clone(), OpenIn::click(&ev.modifiers(), cx))))), LinkTo::Doc(to), cx)
                        }),
                ).child(count(cards)).into_any_element()
            }
            Kind::Sent(Row::Source { first, cards }) => { let c = p.cards[first].clone(); let page = p.id_of(&c.source).cloned(); self.topic_source(&c, page, Some(cards), ring(6.), n, cx) }
            Kind::Line(Row::Source { first, cards: _ }) => { let c = p.lines[first].clone(); let page = p.id_of(&c.source).cloned(); self.topic_source(&c, page, None, None, n, cx) }
            Kind::Place(Row::Source { first, cards: _ }) => { let c = p.loose.cards[first].clone(); let page = p.loose.found.as_ref().map(|f| f.places[first].id.clone()); self.topic_source(&c, page, None, None, n, cx) }
            Kind::Place(Row::Card { card, .. }) => self.topic_place(card, ring(6.), n, cx),
            Kind::Sent(Row::Card { card, trail }) => { let c = p.cards[card].clone(); self.topic_card(&c, trail, id, ring(geo().card_r), n, w, window, cx) }
            Kind::Line(Row::Card { card, trail }) => { let c = p.lines[card].clone(); self.topic_mention(&c, trail, ring(6.), n, cx) }
            Kind::Sent(Row::Older(k)) | Kind::Line(Row::Older(k)) | Kind::Place(Row::Older(k)) => div().pt(px(16.)).flex().child(
                Button::outline(("topic-older", n)).sized(ButtonSize::Sm).label(localized_format!("显示更早的 {k} 条", "Show {k} older"))
                    .on_click(cx.listener(|e, _, _, cx| e.topic_session(|s| s.older = true, cx)))
                    .children(ring(geo().button_r)).children(crate::devtools::anchor_probe("topic-older"))).into_any_element(),
            Kind::Mentions => self.topic_mentions(ring(geo().button_r), n, cx),
            Kind::Loose => self.topic_loose(ring(geo().button_r), n, cx),
            Kind::Out(i) => self.topic_out(i, n, cx),
            Kind::Child(i) => self.topic_child(i, n, cx),
            Kind::Line(Row::Topic { .. }) | Kind::Place(Row::Topic { .. }) => div().into_any_element(),
        };
        div().w_full().child(
            div().ml(px(ml)).w(px(w)).relative().font_family(crate::theme::ui_family()).cursor_default()
                // What is here is not the page's text: a press leaves its caret alone, but the keys go to the cards, not to
                // a text that may be far up the page, or that of a topic, which is empty on purpose.
                .on_mouse_down(MouseButton::Left, cx.listener(|e, _, window, cx| {
                    cx.stop_propagation();
                    if e.topic.as_mut().is_some_and(|p| p.menu.take().is_some()) { cx.notify(); }
                    e.keys_to_topic(window, cx);
                }))
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                .child(el),
        ).into_any_element()
    }

    /// The tabs with their counts, the filters' and the view's buttons, and the fold.
    fn topic_head(&self, w: f32, cx: &mut Context<Self>) -> Div {
        let Some(p) = &self.topic else { return div() };
        let children = self.links.children.len();
        let shown = p.tab(children);
        let folded = p.view.folded;
        let (a, b) = p.kept;
        let sent = if a == b { b.to_string() } else { localized_format!("{a} / {b}", "{a} of {b}") };
        let tab = |id: &'static str, name: &str, n: String, to: Tab| {
            let on = shown == Some(to);
            focus::focusable(div().id(id).relative().py(px(8.)).flex().items_center().gap(px(6.)).text_size(px(text::SM)).line_height(px(text::SM_LINE)).cursor_control()
                .text_color(if on { color::foreground() } else { color::muted_foreground() }).when(on, |d| d.font_weight(FontWeight::SEMIBOLD)).when(!on, |d| d.hover(|s| s.text_color(color::foreground())))
                .child(ui_text(name.to_string()))
                .child(div().text_size(px(text::XS)).font_weight(FontWeight::NORMAL).text_color(color::muted_foreground()).child(ui_text(n)))
                .when(on && !folded, |d| d.child(div().absolute().left_0().right_0().bottom(px(-1.)).h(px(2.)).bg(color::foreground()))), 4.)
                .picked(on)
                .on_click(cx.listener(move |e, _, _, cx| {
                    if let Some(p) = &mut e.topic { p.s.tab = Some(to); }
                    e.set_topic_view(|v| v.folded = false, cx);
                }))
        };
        let back = shown == Some(Tab::Back) && !folded;
        let wide = w >= 360.;
        let reading = !p.unread().is_empty();
        div().flex().items_center().justify_between().border_b_1().border_color(color::border())
            .child(focus::Roving::new("topic-tabs", div().min_w_0().overflow_hidden().flex().items_center().gap(px(if wide { 24. } else { 14. }))
                .when(children > 0, |d| d.child(tab("topic-tab-children", t("子文档"), children.to_string(), Tab::Children)))
                .child(tab("topic-tab-back", t("反向引用"), sent, Tab::Back))
                .child(tab("topic-tab-out", tr("本文引用", "Links"), p.out.len().to_string(), Tab::Refs))).across())
            .child(div().flex_none().flex().items_center().gap(px(2.))
                .when(reading, |d| d.child(div().px(px(6.)).child(Spinner::new(14.).id("topic-reading"))))
                .when(back && !p.cards.is_empty(), |d| d
                    .child(Button::ghost("topic-filter").icon("filter").selected(p.filtering || !p.view.filters.is_empty())
                        .on_mouse_down(MouseButton::Left, |_, window, cx| { cx.stop_propagation(); window.prevent_default(); })
                        .on_click(cx.listener(|e, _, window, cx| { let on = !e.topic.as_ref().is_some_and(|p| p.filtering); e.show_topic_filters(on, window, cx) }))
                        .tip_above(tr("筛选", "Filter"), None).children(crate::devtools::anchor_probe("topic-filter")))
                    .child(Button::ghost("topic-view").icon("view-settings").has_popup().selected(p.menu == Some(PaneMenu::View))
                        .on_mouse_down(MouseButton::Left, |_, window, cx| { cx.stop_propagation(); window.prevent_default(); })
                        .on_click(cx.listener(|e, _, _, cx| { if let Some(p) = &mut e.topic { p.menu = if p.menu == Some(PaneMenu::View) { None } else { Some(PaneMenu::View) }; } cx.notify() }))
                        .tip_above(tr("排序和分组", "Sort and group"), None).child(spot(&p.at.view)).children(crate::devtools::anchor_probe("topic-view"))))
                .child(Button::ghost("topic-fold").icon(if folded { "chevron-right" } else { "chevron-down" })
                    .on_click(cx.listener(|e, _, _, cx| e.set_topic_view(|v| v.folded = !v.folded, cx)))
                    .tip_above(if folded { t("展开") } else { t("收起") }, None).children(crate::devtools::anchor_probe("topic-fold"))))
    }

    fn topic_filters(&self, cx: &mut Context<Self>) -> Div {
        let Some(p) = &self.topic else { return div() };
        let mut row = div().pt(px(12.)).flex().flex_wrap().items_center().gap(px(8.));
        for (i, f) in p.view.filters.iter().enumerate() {
            let what = match &f.what { What::Page { path, .. } => list::stem(path).to_string(), What::Daily => tr("日记", "Daily notes").to_string(), What::Words(w) => format!("“{w}”") };
            let label = if f.not { localized_format!("排除 {what}", "Not {what}") } else { localized_format!("只看 {what}", "Only {what}") };
            row = row.child(ButtonGroup::new()
                .child(Button::outline(("topic-flip", i)).sized(ButtonSize::Xs).label(label).max_w(px(260.))
                    .on_click(cx.listener(move |e, _, _, cx| e.set_topic_view(|v| if let Some(f) = v.filters.get_mut(i) { f.not = !f.not }, cx)))
                    .tip_above(if f.not { tr("改为只看", "Show only these instead") } else { tr("改为排除", "Leave these out instead") }, None))
                .child(Button::outline(("topic-drop", i)).sized(ButtonSize::Xs).icon("x")
                    .on_click(cx.listener(move |e, _, _, cx| e.set_topic_view(|v| if i < v.filters.len() { v.filters.remove(i); }, cx)))
                    .tip_above(tr("去掉这个筛选", "Remove this filter"), None)));
        }
        let field = p.field.clone();
        row.child(Field::new("topic-field").sized(FieldSize::Sm).w(px(240.)).child(field)
            .on_mouse_down(MouseButton::Left, cx.listener(|e, _, _, cx| { cx.stop_propagation(); if let Some(p) = &mut e.topic { p.menu = Some(PaneMenu::Pages); } cx.notify(); }))
            .child(spot(&p.at.field)).children(crate::devtools::anchor_probe("topic-field")))
    }

    /// The page the next cards are in: its name opens it, the fold keeps its count (`cards`; None: of the mentions).
    fn topic_source(&self, c: &Card, page: Option<String>, cards: Option<usize>, ring: Option<Div>, n: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(p) = &self.topic else { return div().into_any_element() };
        let key = p.source_key(&c.source);
        let folded = p.s.folded.contains(&key);
        let name = list::stem(&c.source).to_string();
        let beside = match c.date { Some(d) => day_label(d, &name), None => c.source.rsplit_once('/').map(|x| x.0.replace('/', " › ")).unwrap_or_default() };
        let link = div().id(("topic-page", n)).relative().min_w_0().flex().items_center().px(px(4.)).mx(px(-4.)).rounded(px(6.)).h(px(24.))
            .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).text_color(color::foreground()).child(ui_text(name))).children(ring)
            .when_some(page, |d, page| {
                let to = page.clone();
                let d = d.cursor_control().hover(|s| s.bg(color::muted())).on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| cx.emit(EditorEvent::OpenDoc(page.clone(), OpenIn::click(&ev.modifiers(), cx)))));
                page_link(d, LinkTo::Doc(to), cx)
            });
        div().pt(px(if cards.is_some() { 24. } else { 12. })).flex().items_center().gap(px(8.)).text_size(px(text::SM)).line_height(px(text::SM_LINE))
            .when(cards.is_some(), |d| {
                let of = key.clone();
                d.child(Button::ghost(("topic-page-fold", n)).sized(ButtonSize::Xs).icon(if folded { "chevron-right" } else { "chevron-down" }).ml(px(-4.)).mr(px(-4.))
                    .on_click(cx.listener(move |e, _, _, cx| { let of = of.clone(); e.topic_session(move |s| if !s.folded.remove(&of) { s.folded.insert(of); }, cx) }))
                    .tip_above(if folded { t("展开") } else { t("收起") }, None))
            })
            .child(link)
            .child(div().flex_none().text_size(px(text::XS)).text_color(color::muted_foreground()).child(ui_text(beside)))
            .children(cards.filter(|n| *n > 1 || folded).map(count))
            .into_any_element()
    }

    /// The headings above a card: a click opens its page there.
    fn topic_trail(&self, c: &Card, n: usize, cx: &mut Context<Self>) -> AnyElement {
        let page = self.topic.as_ref().and_then(|p| p.id_of(&c.source)).cloned();
        let key = Box::new(c.route.scope.clone());
        let words = list::trail(c).join(" › ");
        let d = div().id(("topic-trail", n)).min_w_0().px(px(4.)).mx(px(-4.)).rounded(px(4.)).truncate().text_size(px(text::XS)).line_height(px(20.)).text_color(color::muted_foreground()).child(ui_text(words));
        match page {
            Some(page) => {
                let to = LinkTo::Scope(page, key);
                let open = to.clone();
                page_link(d.cursor_control().hover(|s| s.text_color(color::foreground()).bg(color::muted())).on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| cx.emit(open.event(OpenIn::click(&ev.modifiers(), cx))))), to, cx)
            }
            None => d,
        }.into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn topic_card(&mut self, c: &Card, trail: bool, key: u64, ring: Option<Div>, n: usize, w: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let pad = if w < NARROW { PAD.1 } else { PAD.0 };
        let edited = self.topic_edited(key, w - 2. * pad - 2., cx);
        let body: AnyElement = if let Some(e) = edited { e } else { match self.topic_body(n, key, cx) {
            Some(Some(s)) => match self.topic_live(key, &s, w - 2. * pad - 2., window, cx) {
                // A press in it, let go of where it was, brings the caret.
                Some(ed) => div().on_mouse_down(MouseButton::Left, cx.listener(move |e, _, _, _| if let Some(p) = &mut e.topic { p.pressed = Some(key) }))
                    .on_mouse_up(MouseButton::Left, cx.listener(move |e, ev: &MouseUpEvent, window, cx| e.card_released(key, ev.position, window, cx))).child(ed).into_any_element(),
                None => div().into_any_element(),
            },
            Some(None) => quiet(tr("这一段在笔记里变了，还没有重新读到", "This section changed in its note and has not been read again yet")).into_any_element(),
            // About as tall as it will be, so that the page hardly moves when it is here.
            None => div().h(px(LINE * (c.route.lines.1.saturating_sub(c.route.lines.0) + 1).clamp(1, 30) as f32)).into_any_element(),
        } };
        let Some(p) = &self.topic else { return div().into_any_element() };
        let page = p.id_of(&c.source).cloned();
        let group: SharedString = format!("topic-card-{n}").into();
        let to = page.map(|page| LinkTo::Scope(page, Box::new(c.route.scope.clone())));
        let open = to.map(|to| {
            div().absolute().top(px(6.)).right(px(6.)).rounded(px(geo().tool_r)).bg(color::background()).opacity(0.).group_hover(group.clone(), |s| s.opacity(1.))
                .when(ring.is_some(), |d| d.opacity(1.))
                .child(focus::skip(Button::ghost(("topic-open", n)).editor_icon("maximize").on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| cx.emit(to.event(OpenIn::click(&ev.modifiers(), cx)))))).tip_above(tr("在笔记里打开", "Open in its note"), None))
        });
        let several = !c.ambiguous.is_empty();
        let heading = format!("{}: {}", list::stem(&c.source), c.route.scope.text);
        let ask = (several || !c.chosen.is_empty()).then(|| {
            let target = &c.route.target;
            let line = if several { may_be(c) } else { localized_format!("[[{target}]] 按你的选择指向这里", "[[{target}]] means this page, as you chose") };
            div().mb(px(10.)).flex().flex_wrap().items_center().gap(px(8.)).text_size(px(text::XS)).line_height(px(20.)).text_color(if several { color::warning_foreground() } else { color::muted_foreground() })
                .when(several, |d| d.child(crate::design::StatusDot::new().size(px(6.))))
                .child(ui_text(line))
                .child(self.topic_choose(c, key, n, cx))
        });
        div().pt(px(if trail { 10. } else { 8. }))
            .when(trail, |d| d.child(div().pb(px(4.)).flex().child(self.topic_trail(c, n, cx))))
            .child(div().id(("topic-card", n)).group(group).relative().w_full().px(px(pad)).py(px(14.)).rounded(px(geo().card_r)).border_1().border_color(color::border())
                .role(accesskit::Role::Article).aria_label(heading).when(ring.is_some(), |d| d.aria_active_descendant())
                // Clicks in it are the section's, not the page's; the keys come to the card with them.
                .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    e.keys_to_topic(window, cx);
                    e.topic_pressed(key, cx);
                }))
                .on_action(cx.listener(move |e, _: &crate::editor::keymap::Escape, window, cx| {
                    let Some(p) = &mut e.topic else { return };
                    if p.live.get(&key).map(|l| &l.editor).or(p.edits.get(&key).map(|e| &e.editor)).is_some_and(|e| e.read(cx).focus.is_focused(window)) { p.cursor = Some(key); window.focus(&p.focus.clone(), cx); cx.notify(); } else { cx.propagate() }
                }))
                .children(ask)
                .child(body)
                .children(open)
                .children(ring)
                .children(crate::devtools::anchor_probe(format!("topic-card {} {}", list::stem(&c.source), c.route.scope.text))))
            .into_any_element()
    }

    /// Asks which of the notes that have the name the link of card `key` means.
    fn topic_choose(&self, c: &Card, key: u64, n: usize, cx: &mut Context<Self>) -> Button {
        let here = self.topic.as_ref().filter(|p| p.menu == Some(PaneMenu::Choose(key)));
        Button::outline(("topic-choose", n)).sized(ButtonSize::Xs).label(if c.chosen.is_empty() { tr("选择…", "Choose…") } else { tr("更改…", "Change…") }).has_popup()
            .on_mouse_down(MouseButton::Left, |_, window, cx| { cx.stop_propagation(); window.prevent_default(); })
            .on_click(cx.listener(move |e, _, _, cx| {
                cx.stop_propagation();
                if let Some(p) = &mut e.topic { p.menu = if p.menu == Some(PaneMenu::Choose(key)) { None } else { Some(PaneMenu::Choose(key)) }; }
                cx.notify()
            }))
            .when_some(here, |d, p| d.selected(true).child(spot(&p.at.choose)))
            .children(crate::devtools::anchor_probe(format!("topic-choose {}", list::stem(&c.source))))
    }

    /// The keys leave the page's own text for what is sent to it; the caret in a card stays there.
    fn keys_to_topic(&self, window: &mut Window, cx: &mut Context<Self>) {
        if (self.focus.is_focused(window) || !self.focus.contains_focused(window, cx)) && let Some(p) = &self.topic { window.focus(&p.focus.clone(), cx); }
    }

    /// One card pressed: what was selected in the others no longer is.
    fn topic_pressed(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(p) = &mut self.topic else { return };
        p.cursor = Some(key);
        if p.menu.take().is_some() { cx.notify(); }
        self.topic_unselect(Some(key), cx);
    }

    /// Nothing selected in any card but `but`.
    pub(super) fn topic_unselect(&self, but: Option<u64>, cx: &mut Context<Self>) {
        for l in self.topic.iter().flat_map(|p| p.live.iter()).filter(|(k, _)| Some(**k) != but).map(|(_, l)| l) {
            if l.editor.read(cx).core.sel.is_collapsed() && !l.editor.read(cx).core.in_block_mode() { continue }
            l.editor.update(cx, |e, cx| { e.core.clear_block_sel(); e.core.sel = crate::editor::core::Selection::caret(e.core.sel.head); cx.notify(); });
        }
    }

    fn topic_mentions(&self, ring: Option<Div>, n: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(p) = &self.topic else { return div().into_any_element() };
        let on = p.s.mentions;
        let all = p.lines.len();
        div().pt(px(28.)).flex().child(Button::ghost(("topic-mentions", n)).sized(ButtonSize::Sm).ml(px(-8.)).icon(if on { "chevron-down" } else { "chevron-right" })
            .label(localized_format!("提及 {all}", "Mentions {all}"))
            .on_click(cx.listener(|e, _, _, cx| e.topic_session(|s| s.mentions = !s.mentions, cx)))
            .children(ring).children(crate::devtools::anchor_probe("topic-mentions"))).into_any_element()
    }

    /// A mention: its line, the link in the link's colour; a click opens its page there.
    fn topic_mention(&self, c: &Card, trail: bool, ring: Option<Div>, n: usize, cx: &mut Context<Self>) -> AnyElement {
        let page = self.topic.as_ref().and_then(|p| p.id_of(&c.source)).cloned();
        let line: String = c.route.scope.text.split_whitespace().collect::<Vec<_>>().join(" ");
        let said = c.route.alias.clone().unwrap_or_else(|| c.route.target.clone());
        // (`![[…]]` alone reads as nothing once the page is shown in its place)
        let line = if line.is_empty() { format!("![[{said}]]") } else { line };
        let at = line.find(said.as_str()).map(|i| i..i + said.len());
        let hl = at.map(|r| (r, HighlightStyle { color: Some(Theme::link()), ..Default::default() }));
        let what = match c.route.role { Role::Embed => Some(tr("嵌入", "Embedded")), _ => None };
        let row = div().id(("topic-line", n)).relative().children(ring).px(px(8.)).mx(px(-8.)).py(px(4.)).rounded(px(6.)).text_size(px(text::SM)).line_height(px(22.)).text_color(color::foreground())
            .child(div().line_clamp(3).child(StyledText::new(line).with_highlights(hl)))
            .when_some(what, |d, w| d.child(div().text_size(px(text::XS)).line_height(px(16.)).text_color(color::muted_foreground()).child(ui_text(w))))
            .when(!c.ambiguous.is_empty() || !c.chosen.is_empty(), |d| {
                let key = self.topic.as_ref().map_or(0, |p| p.card_key(c));
                d.child(div().py(px(2.)).flex().items_center().gap(px(8.)).text_size(px(text::XS)).line_height(px(16.)).text_color(color::warning_foreground())
                    .children((!c.ambiguous.is_empty()).then(|| ui_text(may_be(c)))).child(self.topic_choose(c, key, n, cx)))
            });
        let row = match page {
            Some(page) => {
                let to = LinkTo::Scope(page, Box::new(c.route.scope.clone()));
                let open = to.clone();
                page_link(row.cursor_control().hover(|s| s.bg(color::muted())).on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| cx.emit(open.event(OpenIn::click(&ev.modifiers(), cx))))), to, cx)
            }
            None => row,
        };
        div().when(trail, |d| d.child(div().pt(px(4.)).flex().child(self.topic_trail(c, n, cx)))).child(row).into_any_element()
    }

    /// Where the page is named without a link: its count comes once it is opened.
    fn topic_loose(&self, ring: Option<Div>, n: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(p) = &self.topic else { return div().into_any_element() };
        let on = p.s.loose;
        let label = match p.loose.found.as_ref().filter(|_| on) { Some(f) => { let all = f.places.len(); localized_format!("未链接的提及 {all}", "Unlinked mentions {all}") } None => tr("未链接的提及", "Unlinked mentions").to_string() };
        div().pt(px(if p.s.mentions || p.lines.is_empty() { 28. } else { 4. })).flex().items_center().child(Button::ghost(("topic-loose", n)).sized(ButtonSize::Sm).ml(px(-8.)).icon(if on { "chevron-down" } else { "chevron-right" })
            .label(label)
            .on_click(cx.listener(|e, _, _, cx| e.topic_session(|s| s.loose = !s.loose, cx)))
            .children(ring).children(crate::devtools::anchor_probe("topic-loose")))
            .when(on && p.loose.found.is_none() && p.loose.reading(), |d| d.child(div().px(px(6.)).child(Spinner::new(14.).id("topic-loose-reading"))))
            .into_any_element()
    }

    /// A place that names the page: its line, the name in it marked; a click opens its note there, the button asks to link it.
    fn topic_place(&self, i: usize, ring: Option<Div>, n: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(place) = self.topic.as_ref().and_then(|p| p.loose.found.as_ref()?.places.get(i)) else { return div().into_any_element() };
        let (line, at) = super::loose::excerpt(&place.spot.text, &place.spot.at);
        let hl = [(at, HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), background_color: Some(color::muted()), ..Default::default() })];
        let to = LinkTo::DocAt(place.id.clone(), place.block);
        let open = to.clone();
        let words = div().id(("topic-place", n)).relative().children(ring).flex_1().min_w_0().px(px(8.)).ml(px(-8.)).py(px(4.)).rounded(px(6.)).text_size(px(text::SM)).line_height(px(22.)).text_color(color::foreground())
            .cursor_control().hover(|s| s.bg(color::muted())).on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| cx.emit(open.event(OpenIn::click(&ev.modifiers(), cx)))))
            .child(div().line_clamp(3).child(StyledText::new(line).with_highlights(hl)));
        div().flex().items_start().gap(px(8.)).child(page_link(words, to, cx))
            .child(div().flex_none().pt(px(3.)).child(focus::skip(Button::outline(("topic-link", n)).sized(ButtonSize::Xs).label(tr("链接…", "Link…"))
                .on_click(cx.listener(move |e, _, _, cx| e.ask_link(i, cx))).children(crate::devtools::anchor_probe(format!("topic-link {} {}", list::stem(&place.source), place.spot.line))))))
            .into_any_element()
    }

    /// One of the page's own links: a name several notes have asks which on a click, as in the text.
    fn topic_out(&self, i: usize, n: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some((r, m)) = self.topic.as_ref().and_then(|p| p.out.get(i)).cloned() else { return div().into_any_element() };
        let page = if let Resolved::One(p) = &m { self.topic.as_ref().and_then(|t| t.id_of(p)).cloned() } else { None };
        let (name, beside) = match &m {
            Resolved::One(p) => (list::stem(p).to_string(), p.rsplit_once('/').map(|x| x.0.replace('/', " › ")).unwrap_or_default()),
            Resolved::Ambiguous(l) => (r.target.clone(), { let n = l.len(); localized_format!("{n} 篇笔记叫这个名字", "{n} notes have this name") }),
            Resolved::Missing => (r.target.clone(), tr("还没有这个页面", "No page yet").to_string()),
        };
        let to = match page { Some(id) => LinkTo::Doc(id), None if r.path => LinkTo::Url(r.target.clone()), None => LinkTo::Url(format!("quiet-wiki:{}", r.target)) };
        self.topic_page_row(n, i == 0, icon("doc", 16., color::muted_foreground()).into_any_element(), name, beside, Some(to), cx)
    }

    fn topic_child(&self, i: usize, n: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(c) = self.links.children.get(i) else { return div().into_any_element() };
        let grey = color::muted_foreground();
        let glyph = match &c.glyph { Glyph::Folder => icon("folder", 16., grey).into_any_element(), Glyph::File(g) => icon(g, 16., grey).into_any_element(), Glyph::Emoji(e) => div().text_size(px(14.)).child(e.clone()).into_any_element(), Glyph::Doc => icon("doc", 16., grey).into_any_element() };
        self.topic_page_row(n, i == 0, glyph, crate::l10n::display_title(&c.title).to_string(), String::new(), Some(LinkTo::Doc(c.id.clone())), cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn topic_page_row(&self, n: usize, first: bool, glyph: AnyElement, name: String, beside: String, to: Option<LinkTo>, cx: &mut Context<Self>) -> AnyElement {
        let row = div().id(("topic-link", n)).h(px(32.)).px(px(8.)).mx(px(-8.)).rounded(px(6.)).flex().items_center().gap(px(8.)).text_size(px(text::SM)).line_height(px(text::SM_LINE))
            .child(div().flex_none().size(px(16.)).flex().items_center().justify_center().child(glyph))
            .child(div().min_w_0().truncate().text_color(if to.is_some() { color::foreground() } else { color::muted_foreground() }).child(ui_text(name)))
            .child(div().flex_1().min_w_0().truncate().text_size(px(text::XS)).text_color(color::muted_foreground()).child(ui_text(beside)));
        let row = match to {
            Some(to) => { let open = to.clone(); page_link(row.cursor_control().hover(|s| s.bg(color::muted())).on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| cx.emit(open.event(OpenIn::click(&ev.modifiers(), cx))))), to, cx) }
            None => row,
        };
        div().when(first, |d| d.pt(px(10.))).child(row).into_any_element()
    }

    // ---- menus and keys

    /// What floats over the pane, and what holds its keys.
    pub(in crate::editor) fn topic_layer(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(p) = &self.topic else { return vec![] };
        let mut out = vec![div().absolute().size_0().id("topic-keys").role(accesskit::Role::List).aria_label(t("反向引用")).track_focus(&p.focus).key_context("Topic").on_key_down(cx.listener(Self::topic_key)).into_any_element()];
        let me = cx.entity().downgrade();
        let close = move |_: &mut Window, cx: &mut App| { let _ = me.update(cx, |e, cx| if let Some(p) = &mut e.topic { p.menu = None; cx.notify() }); };
        let stop = |i: MenuItem| i.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let (menu, at, align) = match &p.menu {
            None => return out,
            Some(PaneMenu::View) => {
                let order = |id: &'static str, label: &'static str, o: Order| stop(MenuItem::new(id).label(label).checked(p.view.order == o)).on_click(cx.listener(move |e, _, _, cx| e.set_topic_view(|v| v.order = o, cx)));
                let group = |id: &'static str, label: &'static str, g: Group| stop(MenuItem::new(id).label(label).checked(p.view.group == g)).on_click(cx.listener(move |e, _, _, cx| e.set_topic_view(|v| v.group = g, cx)));
                (Popover::new("topic-view-menu").menu().keyboard(close).w(px(crate::design::menu_w::SM))
                    .child(MenuLabel::new(tr("排序", "Sort by")))
                    .child(order("topic-newest", tr("最新的在前", "Newest first"), Order::Newest))
                    .child(order("topic-strongest", tr("关联最强的在前", "Strongest link first"), Order::Strongest))
                    .child(MenuSeparator::new())
                    .child(MenuLabel::new(tr("分组", "Group by")))
                    .child(group("topic-by-source", tr("所在的笔记", "Note"), Group::Source))
                    .child(group("topic-by-topic", tr("相关主题", "Related topic"), Group::Topic)), p.at.view.get(), Align::End)
            }
            Some(PaneMenu::Choose(key)) => {
                let key = *key;
                let Some(c) = p.card(key) else { return out };
                let target = &c.route.target;
                let mut m = Popover::new("topic-choose-menu").menu().keyboard(close).w(px(crate::design::menu_w::LG)).child(MenuLabel::new(localized_format!("[[{target}]] 指的是", "[[{target}]] means")));
                for (i, f) in (if c.ambiguous.is_empty() { &c.chosen } else { &c.ambiguous }).iter().enumerate() {
                    let here = p.s.links.as_ref().is_some_and(|l| l.path == *f);
                    let to = f.clone();
                    m = m.child(stop(MenuItem::new(("topic-means", i)).label(list::stem(f).to_string()).description(if here { localized_format!("{f}（这个页面）", "{f} (this page)") } else { f.clone() }).checked(here && !c.chosen.is_empty()).disabled(p.id_of(f).is_none()))
                        .on_click(cx.listener(move |e, _, _, cx| { if let Some(p) = &mut e.topic { p.menu = None; } e.choose_topic(key, Some(to.clone()), cx) })));
                }
                if !c.chosen.is_empty() { m = m.child(MenuSeparator::new()).child(stop(MenuItem::new("topic-means-none").label(tr("不再指定", "Leave it open"))).on_click(cx.listener(move |e, _, _, cx| { if let Some(p) = &mut e.topic { p.menu = None; } e.choose_topic(key, None, cx) }))); }
                (m, p.at.choose.get(), Align::Start)
            }
            Some(PaneMenu::Pages) => {
                if !p.field.read(cx).focus_handle(cx).is_focused(window) { return out }
                let offers = self.topic_offers(cx);
                if offers.is_empty() { return out }
                let mut m = Popover::new("topic-pages").menu().w(px(crate::design::menu_w::LG)).fit(320.).child(MenuLabel::new(tr("只看", "Show only")))
                    .on_mouse_down_out(cx.listener(|e, ev: &MouseDownEvent, _, cx| if let Some(p) = &mut e.topic && !p.at.field.get().is_some_and(|b| b.contains(&ev.position)) { p.menu = None; cx.notify() }));
                for (i, (w, n)) in offers.into_iter().enumerate() {
                    let (glyph, name) = match &w { What::Page { path, .. } => ("doc", list::stem(path).to_string()), What::Daily => ("ft-date", tr("日记", "Daily notes").to_string()), What::Words(q) => ("search", format!("“{q}”")) };
                    let (only, not) = (w.clone(), w);
                    m = m.child(stop(MenuItem::new(("topic-offer", i)).icon(glyph).label(name).selected(i == p.lit).when(n > 0, |m| m.shortcut(n.to_string())))
                        .on_mouse_move(cx.listener(move |e, _: &MouseMoveEvent, _, cx| if let Some(p) = &mut e.topic && p.lit != i { p.lit = i; cx.notify() }))
                        .on_click(cx.listener(move |e, ev: &ClickEvent, _, cx| e.add_topic_filter(only.clone(), ev.modifiers().shift, cx)))
                        .when(i == p.lit, |m| m.child(focus::skip(Button::ghost(("topic-offer-not", i)).sized(ButtonSize::Xs).label(tr("排除", "Not")).ml_auto().tip_above(tr("排除（⇧↩）", "Leave out (⇧↩)"), None)
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |e, _, _, cx| { cx.stop_propagation(); e.add_topic_filter(not.clone(), true, cx) }))))));
                }
                (m, p.at.field.get(), Align::Start)
            }
        };
        let Some(b) = at else { window.request_animation_frame(); return out };
        let (pos, corner) = hang(b, align, None);
        out.push(crate::editor::overlays::at(self.rel(pos), corner, menu.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())));
        out
    }

    /// F6 past the page's text, or ⇧F6 back into it: true when the keys went from one to the other (docs/design/FOCUS.md).
    pub fn step_topic(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(p) = &mut self.topic else { return false };
        let inside = p.focus.is_focused(window) || p.field.read(cx).focus_handle(cx).is_focused(window) || p.live.values().map(|l| &l.editor).chain(p.edits.values().map(|e| &e.editor)).any(|e| e.read(cx).focus.is_focused(window));
        if forward && self.focus.is_focused(window) && p.rows.len() > 1 {
            if p.cursor.is_none() { p.cursor = p.rows.iter().find(|r| stops(&r.kind)).map(|r| r.id); }
            if p.cursor.is_none() { return false }
            window.focus(&p.focus.clone(), cx);
            self.show_topic_cursor(cx);
            return true
        }
        if !forward && inside { window.focus(&self.focus.clone(), cx); cx.notify(); return true }
        false
    }

    fn show_topic_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.topic else { return };
        if let Some(i) = p.rows.iter().position(|r| Some(r.id) == p.cursor) { self.list.scroll_to_reveal_item(self.items.len() - self.items_days - p.rows.len() + i); }
        cx.notify();
    }

    /// One stop for the Tab key, a cursor in it: ↑ ↓ Home End go from row to row, ↩ edits a card where it is, space opens its note (both show
    /// the older ones, the mentions), ← → fold and unfold, Esc goes back to the text.
    fn topic_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        let Some(p) = &mut self.topic else { return };
        if !p.focus.is_focused(window) || m.control || m.alt || m.platform { return }
        let rows: Vec<usize> = (0..p.rows.len()).filter(|&i| stops(&p.rows[i].kind)).collect();
        let at = rows.iter().position(|&i| Some(p.rows[i].id) == p.cursor);
        let go = |k: usize| rows.get(k).map(|&i| p.rows[i].id);
        let last = rows.len().saturating_sub(1);
        let to = match ev.keystroke.key.as_str() {
            "up" => go(at.map_or(0, |a| a.saturating_sub(1))),
            "down" => go(at.map_or(0, |a| (a + 1).min(last))),
            "home" => go(0),
            "end" => go(last),
            "pageup" => go(at.map_or(0, |a| a.saturating_sub(5))),
            "pagedown" => go(at.map_or(0, |a| (a + 5).min(last))),
            "escape" => { cx.stop_propagation(); window.focus(&self.focus.clone(), cx); return cx.notify() }
            k @ ("enter" | "space" | "left" | "right") => {
                let Some(row) = at.map(|a| p.rows[rows[a]].clone()) else { return };
                cx.stop_propagation();
                return self.topic_act(&row, k, window, cx)
            }
            _ => return,
        };
        cx.stop_propagation();
        p.cursor = to;
        self.show_topic_cursor(cx);
    }

    fn topic_act(&mut self, row: &Line, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let kind = &row.kind;
        let Some(p) = &self.topic else { return };
        let open = |c: &Card| p.id_of(&c.source).cloned().map(|page| EditorEvent::OpenScope(page, Box::new(c.route.scope.clone()), OpenIn::Here));
        let enter = matches!(key, "enter" | "space");
        match kind {
            Kind::Sent(Row::Source { first, .. }) => {
                let of = p.source_key(&p.cards[*first].source);
                if key == "enter" { if let Some(page) = p.id_of(&p.cards[*first].source).cloned() { cx.emit(EditorEvent::OpenDoc(page, OpenIn::Here)); } return }
                let on = match key { "left" => true, "right" => false, _ => !p.s.folded.contains(&of) };
                self.topic_session(move |s| { if on { s.folded.insert(of); } else { s.folded.remove(&of); } }, cx);
                self.show_topic_cursor(cx);
            }
            Kind::Sent(Row::Card { .. }) if key == "enter" => self.edit_card(row.id, super::edit::For::Caret(None), window, cx),
            Kind::Sent(Row::Card { card, .. }) if enter => if let Some(ev) = open(&p.cards[*card]) { cx.emit(ev) },
            Kind::Line(Row::Card { card, .. }) if enter => if let Some(ev) = open(&p.lines[*card]) { cx.emit(ev) },
            Kind::Place(Row::Card { card, .. }) if key == "enter" => self.ask_link(*card, cx),
            Kind::Place(Row::Card { card, .. }) if enter => if let Some(m) = p.loose.found.as_ref().and_then(|f| f.places.get(*card)) { cx.emit(EditorEvent::OpenDocAt(m.id.clone(), m.block, OpenIn::Here)) },
            Kind::Loose => { let on = match key { "left" => false, "right" => true, _ => !p.s.loose }; self.topic_session(move |s| s.loose = on, cx) }
            Kind::Sent(Row::Older(_)) | Kind::Line(Row::Older(_)) | Kind::Place(Row::Older(_)) if enter => self.topic_session(|s| s.older = true, cx),
            Kind::Mentions => { let on = match key { "left" => false, "right" => true, _ => !p.s.mentions }; self.topic_session(move |s| s.mentions = on, cx) }
            _ => {}
        }
    }

    // ---- a section in a card

    /// The section whole, row under row as the page has them, each cut marked where it was made.
    pub(in crate::editor) fn flow_column(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let more = self.flow.as_ref().map(|f| f.more.clone()).unwrap_or_default();
        // (the first row is the title's, the last the space under the text)
        let paths: Vec<Vec<usize>> = self.items.iter().filter_map(|i| if let crate::editor::render::Item::Block { path, .. } = i { Some(path.clone()) } else { None }).collect();
        let mut cuts: Vec<(usize, usize, u64, usize)> = more.iter().filter_map(|m| {
            let Some(of) = m.of else { return Some((paths.len(), 0, m.key, m.hidden)) };
            let at = self.item_of(of)?.checked_sub(1)?;
            let last = paths.iter().rposition(|p| p.starts_with(&paths[at]))?;
            Some((last + 1, paths[at].len(), m.key, m.hidden))
        }).collect();
        // Those that end on one row: the innermost first.
        cuts.sort_by_key(|c| (c.0, std::cmp::Reverse(c.1)));
        let mut cuts = cuts.into_iter().peekable();
        // (the conflict bars about no block here)
        let mut col = div().w_full().flex().flex_col().children(self.cloud_bars_el(None, false, cx));
        for i in 0..=paths.len() {
            while let Some((_, depth, key, hidden)) = cuts.next_if(|c| c.0 == i) {
                col = col.child(div().pt(px(6.)).pl(px(if depth == 0 { 0. } else { 25. * depth as f32 + 18. })).flex().child(
                    Button::ghost(("flow-more", key)).sized(ButtonSize::Xs).ml(px(-6.)).icon("chevron-down").label(localized_format!("再显示 {hidden} 项", "Show {hidden} more"))
                        .font_family(crate::theme::ui_family()).text_color(color::muted_foreground())
                        .on_mouse_down(MouseButton::Left, |_, window, cx| { cx.stop_propagation(); window.prevent_default(); })
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(EditorEvent::ShowMore(key))))
                        .children(crate::devtools::anchor_probe("flow-more"))));
            }
            if i < paths.len() { col = col.child(self.render_item(i + 1, window, cx)); }
        }
        col
    }
}

fn count(n: usize) -> Div { div().flex_none().text_size(px(text::XS)).line_height(px(16.)).text_color(color::muted_foreground()).child(ui_text(n.to_string())) }
/// The rows the cursor stops at.
fn stops(k: &Kind) -> bool { matches!(k, Kind::Sent(Row::Source { .. } | Row::Card { .. } | Row::Older(_)) | Kind::Line(Row::Card { .. } | Row::Older(_)) | Kind::Place(Row::Card { .. } | Row::Older(_)) | Kind::Mentions | Kind::Loose) }
