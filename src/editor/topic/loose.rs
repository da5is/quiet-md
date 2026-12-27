//! Where notes name the page without linking to it (docs/design/obsidian-vault.md, 6.6): a group after the mentions,
//! folded and not looked for until it is opened, as the notes that have the name are read for it (on another thread,
//! `LinksJob::unlinked`). A place is linked one at a time, its line shown as it is and as it would be first.

use super::*;
use crate::design::{self as design, Button, color, text};
use crate::editor::linked;
use crate::editor_ui::ToastKind;
use crate::l10n::tr;
use crate::localized_format;
use fdl_core::link_index::unlinked::Linked;
use fdl_core::sections::Role;
use fdl_core::store::{Unlinked, UnlinkedMentions};

/// What was found, of the library as it was at `of`, and the place whose link is asked about.
#[derive(Default)]
pub(super) struct Loose {
    pub found: Option<Rc<UnlinkedMentions>>,
    /// Its places, for the list (`topic_list::layout`).
    pub cards: Rc<Vec<Card>>,
    of: Option<(u64, u64)>,
    asking: bool,
    asked: Option<(Unlinked, Linked)>,
    focus: Option<design::DialogFocus>,
}

impl Loose {
    pub(super) fn reading(&self) -> bool { self.asking }
    #[cfg(test)]
    pub(super) fn of(&self) -> Option<(u64, u64)> { self.of }
    #[cfg(test)]
    pub(super) fn asked(&self) -> Option<&(Unlinked, Linked)> { self.asked.as_ref() }
}

/// Of a long line the words round the place, and where it is in them.
pub(super) fn excerpt(line: &str, at: &std::ops::Range<usize>) -> (String, std::ops::Range<usize>) {
    let lead = line.len() - line.trim_start().len();
    // (a line of the list is three rows: what is further in than the first of them is brought there)
    let far = line[..at.start].char_indices().rev().nth(60).map_or(0, |(i, _)| i);
    let from = if far <= lead + 40 { lead.min(at.start) } else { line[far..at.start].char_indices().find(|(_, c)| c.is_whitespace()).map_or(far, |(i, c)| far + i + c.len_utf8()) };
    let cut = if from > lead { "…" } else { "" };
    let start = cut.len() + at.start - from;
    (format!("{cut}{}", line[from..].trim_end()), start..start + at.len())
}

impl Pane {
    /// Whether the places are listed: asked for by the person, where there is a list.
    fn wants_loose(&self) -> bool { self.s.loose && self.rows.iter().any(|r| r.kind == Kind::Loose) }

    /// The group's rows: what it is, how it is known, and what its height depends on.
    pub(super) fn loose_rows(&self) -> Vec<(Kind, u64, u64)> {
        let mut out = vec![(Kind::Loose, 11, 0)];
        let Some(found) = self.loose.found.as_ref().filter(|_| self.s.loose) else { return out };
        let v = View { filters: self.view.filters.clone(), ..Default::default() };
        let rows = list::layout(&self.loose.cards, &v, &|_| "", today(), self.s.older, &|_| false).rows;
        if rows.is_empty() { out.push((Kind::Say(if found.places.is_empty() { Say::NotNamed } else { Say::Filtered }), 12, 0)); }
        for r in rows {
            let id = match &r {
                Row::Source { first, .. } => hash_of(("named in", &found.places[*first].id)),
                Row::Card { card, .. } => { let (p, c) = (&found.places[*card], &self.loose.cards[*card]); hash_of(("named", &p.id, &p.spot.text, c.route.scope.nth)) }
                _ => 13,
            };
            let key = hash_of(&r);
            out.push((Kind::Place(r), id, key));
        }
        out
    }
}

impl Editor {
    /// Whether the keys are the preview's.
    pub(in crate::editor) fn link_asks(&self) -> bool { self.topic.as_ref().is_some_and(|p| p.loose.asked.is_some()) }

    /// The places as the library is `now`, looked for when they are listed and it moved since the last time. An answer it has moved past is
    /// dropped, and asked for again; what was found before stays listed meanwhile.
    pub(super) fn sync_loose(&mut self, now: (u64, u64), cx: &mut Context<Self>) {
        let Some(p) = &mut self.topic else { return };
        if p.loose.asking || p.loose.of == Some(now) || !p.wants_loose() { return }
        let Some(store) = store(cx) else { return };
        let page = p.page.clone();
        let Some(job) = store.with(Some(&page), |s| Ok(s.links_job(&page))).ok().flatten() else { return };
        p.loose.asking = true;
        cx.spawn(async move |this, cx| {
            let got = cx.background_executor().spawn(async move { job.unlinked() }).await;
            let _ = this.update(cx, |e, cx| {
                let Some(p) = e.topic.as_mut().filter(|p| p.page == page) else { return };
                p.loose.asking = false;
                cx.notify();
                if store.moved(&page) != now { return }
                p.loose.of = Some(now);
                let found = got.unwrap_or_default();
                p.loose.cards = Rc::new(found.cards());
                p.loose.found = Some(Rc::new(found));
                p.build();
            });
        }).detach();
    }

    /// The link of place `i` as it would be made, asked about. What is typed in its note and not saved is saved first: it is the file that is linked in.
    pub(super) fn ask_link(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(place) = self.topic.as_ref().and_then(|p| p.loose.found.as_ref()?.places.get(i)).cloned() else { return };
        let me = cx.entity().downgrade();
        // (the windows are asked, and one is being updated now)
        cx.defer(move |cx| { let why = unsaved(&place.id, cx); let _ = me.update(cx, |e, cx| match why { Some(why) => e.toast_kind(ToastKind::Info, &why, cx), None => { if !e.show_link(place, cx) { e.link_moved(cx) } } }); });
    }

    /// True when there is something to ask: the note is as the place was found in, and can take the link.
    fn show_link(&mut self, place: Unlinked, cx: &mut Context<Self>) -> bool {
        let (Some(p), Some(store)) = (&mut self.topic, store(cx)) else { return true };
        let Some(linked) = store.with(Some(&p.page), |s| Ok(s.preview_link(&p.page, &place))).ok().flatten() else { return false };
        p.loose.asked = Some((place, linked));
        cx.notify();
        true
    }

    /// The place is not as it was found: said, and all of them looked for again.
    fn link_moved(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.topic { p.loose.of = None; }
        self.toast_kind(ToastKind::Info, tr("没有链接：那一行刚才变了，或者加上链接会改变笔记的内容", "Not linked: that line changed meanwhile, or a link there would make the note read differently"), cx);
        cx.notify();
    }

    fn close_link(&mut self, cx: &mut Context<Self>) { if let Some(p) = &mut self.topic { p.loose.asked = None; } cx.notify(); }

    pub(super) fn apply_link(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.topic else { return };
        let Some((place, shown)) = p.loose.asked.take() else { return };
        cx.notify();
        let (me, page) = (cx.entity().downgrade(), p.page.clone());
        cx.defer(move |cx| {
            let Some(store) = store(cx) else { return };
            if let Some(why) = unsaved(&place.id, cx) { let _ = me.update(cx, |e, cx| e.toast_kind(ToastKind::Info, &why, cx)); return }
            // (only the line that was shown, as it was shown)
            let done = store.with(Some(&page), |s| if s.preview_link(&page, &place).is_some_and(|l| (&l.after, l.role) == (&shown.after, shown.role)) { s.link_mention(&page, &place) } else { Ok(false) });
            if let Ok(true) = done { linked::look(&place.id, cx); }
            let _ = me.update(cx, |e, cx| match done {
                Ok(true) => {
                    let name = list::stem(&place.source).to_string();
                    let me = cx.entity().downgrade();
                    e.toast_with(design::Toast::new(ToastKind::Success, localized_format!("已在「{name}」里加上链接", "Linked in {name}")).action(tr("撤销", "Undo"), move |_, cx| take_back(me.clone(), place.clone(), shown.clone(), cx)), cx);
                    cx.notify();
                }
                Ok(false) => { e.link_moved(cx); e.show_link(place, cx); }
                Err(why) => e.toast_kind(ToastKind::Error, &crate::l10n::diagnostic(&format!("{why:#}")), cx),
            });
        });
    }

    /// The preview, over the window.
    pub(in crate::editor) fn link_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = &mut self.topic.as_mut()?.loose;
        let open = l.asked.is_some();
        if !open && l.focus.is_none() { return None }
        l.focus.get_or_insert_with(|| design::DialogFocus::new(cx)).sync(open, window, cx);
        let ((place, linked), focus) = (l.asked.as_ref()?, l.focus.as_ref()?);
        let vp = window.viewport_size();
        let name = list::stem(&place.source);
        // A heading or a list item is not only linked by it: it takes all it holds along.
        let does = match linked.role {
            Role::Heading { .. } => tr("这一行是标题：加上链接后，整个章节都会显示在这个页面里。", "This line is a heading: once linked, its whole section shows on this page."),
            Role::Item => tr("这一行是列表项：加上链接后，它和它下面的内容都会显示在这个页面里。", "This line is a list item: once linked, it and everything under it show on this page."),
            _ => tr("加上链接后，这一行会列在「提及」里。", "Once linked, this line is listed under Mentions."),
        };
        let line = place.spot.line;
        let about = localized_format!("「{name}」第 {line} 行。只改这一处，可以撤销。", "Line {line} of {name}. Only this place changes, and you can undo it.");
        let me = cx.entity().downgrade();
        let (no, yes) = (me.clone(), me);
        let dialog = design::Dialog::new("link-dialog").w(px(560.)).title(tr("加上链接", "Link this mention")).description(about)
            .closable(cx.listener(|e, _, _, cx| e.close_link(cx)))
            .keys(focus, move |_, cx| { let _ = no.update(cx, |e, cx| e.close_link(cx)); }, Some(move |_: &mut Window, cx: &mut App| { let _ = yes.update(cx, |e, cx| e.apply_link(cx)); }))
            .child(div().id("link-diff").max_h(px((f32::from(vp.height) - 320.).clamp(100., 320.))).overflow_y_scroll().rounded(px(design::R - 2.)).border_1().border_color(color::border()).py(px(4.))
                .font_family(crate::editor_theme::mono_font()).text_size(px(12.)).line_height(px(18.))
                .child(crate::editor::lint::diff_row("-", &linked.before, color::destructive())).child(crate::editor::lint::diff_row("+", &linked.after, color::success())))
            .child(div().text_size(px(text::SM)).line_height(px(text::SM_LINE)).child(does))
            .footer(design::dialog::footer_buttons(window, false, [
                Button::outline("link-no").label(crate::l10n::text("取消")).on_click(cx.listener(|e, _, _, cx| e.close_link(cx))).into_any_element(),
                Button::primary("link-yes").relative().children(crate::devtools::anchor_probe("link-yes")).label(tr("加上链接", "Link")).autofocus().on_click(cx.listener(|e, _, _, cx| e.apply_link(cx))).into_any_element(),
            ]));
        // (a press or key in it is none of the page's)
        let layer = div().relative().w(vp.width).h(vp.height).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(design::scrim().child(dialog));
        Some(deferred(anchored().position_mode(AnchoredPositionMode::Window).position(point(px(0.), px(0.))).child(layer)).with_priority(design::layer::VIEWER).into_any_element())
    }
}

/// Note `id`'s edits written, wherever they are typed. Some: why they are not.
fn unsaved(id: &str, cx: &mut App) -> Option<String> {
    if linked::save_now(id, cx) { return None }
    Some(linked::trouble(id).map_or_else(|| tr("那篇笔记正在保存，请稍后再试", "That note is still being saved: try again in a moment").to_string(), |w| crate::l10n::diagnostic(&w).to_string()))
}

/// The link made at `place` taken out again.
pub(super) fn take_back(me: WeakEntity<Editor>, place: Unlinked, shown: Linked, cx: &mut App) {
    cx.defer(move |cx| {
        let Some(store) = store(cx) else { return };
        let why = unsaved(&place.id, cx).or_else(|| match store.with(Some(&place.id), |s| s.unlink_mention(&place, &shown)) {
            Ok(true) => { linked::look(&place.id, cx); None }
            Ok(false) => Some(tr("没有撤销：那一行后来又改过", "Not undone: that line was changed since").to_string()),
            Err(e) => Some(crate::l10n::diagnostic(&format!("{e:#}")).to_string()),
        });
        let _ = me.update(cx, |e, cx| { if let Some(why) = why { e.toast_kind(ToastKind::Error, &why, cx); } cx.notify(); });
    });
}
