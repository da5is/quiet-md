//! 嵌入 (#831): another page of the library in this one, as a card (its icon, title and first
//! lines) or as a preview, the page itself edited where it is (`linked.rs`: one document with
//! the windows showing it) in a frame whose height is dragged at its bottom edge, up to `MAX_H`,
//! the rest scrolled inside. A mention (链接视图) turns into either and back, as Feishu's doc links
//! do (`Core::inline_to_embed`, `embed_to_inline`). The block holds the mention; in a Markdown
//! file, the words `![[page]]` (`markdown::wiki_page_embeds`). A preview inside a preview is a card.

use super::core::Pos;
use super::render::{Env, R};
use super::view::{Editor, EditorEvent};
use crate::design::{Button, ButtonSize, Toggle, Toolbar};
use crate::design::toolbar::{toolbar_layout, w as tw};
use crate::editor_theme::Theme;
use crate::editor_ui::{TipExt, icon, ui_text};
use crate::model::*;
use gpui::{prelude::FluentBuilder, *};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

/// A preview as tall as this until dragged, and dragged no shorter or taller.
const START_H: f32 = 400.;
const MIN_H: f32 = 160.;
const MAX_H: f32 = 800.;
const RADIUS: f32 = 6.;
const HEADER_H: f32 = 36.;

/// A preview's page, edited where it is.
struct Preview {
    doc: String,
    editor: Entity<Editor>,
    /// A save is on its way; the task holding the other count saves and lets go of it.
    pending: Rc<Cell<bool>>,
    _sub: Subscription,
}

#[derive(Default)]
pub struct EmbedUi {
    previews: HashMap<BlockId, Preview>,
    /// The bottom edge dragged: the block, where the press was, the height then, the height now.
    resize: Option<(BlockId, f32, f32, f32)>,
    /// `![[name]]`s looked up across the vault, by name.
    wiki: HashMap<String, Option<String>>,
    /// Cards' first lines, by page, as the library lists them.
    excerpts: HashMap<String, String>,
    /// The blocks found at `core.generation`.
    seen: Option<u64>,
}

fn store(cx: &App) -> Option<crate::shared_store::SharedStore> { cx.has_global::<crate::shared_store::SharedStore>().then(|| cx.global::<crate::shared_store::SharedStore>().clone()) }

fn live(id: &str) -> Option<(String, Option<String>)> { crate::rich_text::text::DOC_TITLES.with(|t| t.borrow().get(id).cloned()) }

/// 16px page glyph, or the page's emoji icon.
fn page_icon(emoji: &Option<String>, board: bool, size: f32) -> AnyElement {
    match emoji {
        Some(e) => div().text_size(px(size)).line_height(px(size + 2.)).child(e.clone()).into_any_element(),
        None => icon(if board { "board" } else { "doc" }, size, Theme::icon()).into_any_element(),
    }
}

impl EmbedUi {
    /// The pages `![[name]]`s mean, worked out on another thread already (a section on a topic page).
    pub(super) fn know(&mut self, wiki: &HashMap<String, Option<String>>) { self.wiki.clone_from(wiki); self.seen = None; }
}

impl Editor {
    /// The library page block `id` shows.
    pub(super) fn embed_doc(&self, b: &Block) -> Option<String> {
        match b.embed_target()? {
            EmbedTarget::Doc(l) => Some(l.id.clone()),
            EmbedTarget::Wiki(name) => self.embeds.wiki.get(name).cloned().flatten(),
        }
    }

    /// Keep a preview's editor for every 嵌入 shown as one; let go of the rest, saved first.
    pub(super) fn sync_embeds(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.embeds.seen == Some(self.core.generation) { return }
        self.embeds.seen = Some(self.core.generation);
        let mut blocks: Vec<(BlockId, FileView, Block)> = vec![];
        self.core.doc.for_each_block(|b| if let BlockKind::Embed { view, .. } = &b.kind { blocks.push((b.id, *view, b.clone())) });
        if blocks.is_empty() && self.embeds.previews.is_empty() { return }
        // (a file's card finds its file itself: attach.rs)
        blocks.retain(|(_, _, b)| b.file_embed().is_none());
        // `![[name]]`: the page Obsidian would show, found once
        let names: Vec<String> = blocks.iter().filter_map(|(_, _, b)| match b.embed_target() { Some(EmbedTarget::Wiki(n)) => Some(n.to_string()), _ => None }).filter(|n| !self.embeds.wiki.contains_key(n)).collect();
        if !names.is_empty() && let Some(store) = store(cx) {
            let source = store.file_path(&self.doc_id);
            for n in names {
                let found = source.as_ref().and_then(|src| {
                    let vault = crate::markdown::wiki_vault(src, store.folder_dir(None).as_deref(), &store.top_dirs());
                    let path = crate::markdown::resolve_wiki_page(&n, src, &vault)?;
                    let path = std::fs::canonicalize(&path).unwrap_or(path);
                    store.listed(|tops| tops.iter().flat_map(|r| &r.1).map(|e| e.id.clone()).collect::<Vec<_>>()).into_iter()
                        .find(|id| store.file_path(id).is_some_and(|p| p.file_name() == path.file_name() && std::fs::canonicalize(&p).is_ok_and(|p| p == path)))
                });
                self.embeds.wiki.insert(n, found);
            }
        }
        let want: Vec<(BlockId, String)> = blocks.iter().filter(|(_, v, _)| *v == FileView::Preview && !self.embedded)
            .filter_map(|(id, _, b)| Some((*id, self.embed_doc(b)?))).filter(|(_, d)| *d != self.doc_id).collect();
        // the cards' lines
        if let Some(store) = store(cx) {
            let docs: Vec<String> = blocks.iter().filter_map(|(_, _, b)| self.embed_doc(b)).collect();
            self.embeds.excerpts = store.listed(|tops| tops.iter().flat_map(|r| &r.1).filter(|e| docs.contains(&e.id)).map(|e| (e.id.clone(), e.body.chars().take(240).collect())).collect());
        }
        let gone: Vec<BlockId> = self.embeds.previews.iter().filter(|(id, p)| !want.iter().any(|(w, d)| w == *id && *d == p.doc)).map(|(id, _)| *id).collect();
        for id in gone { if let Some(p) = self.embeds.previews.remove(&id) { retire(p, cx) } }
        for (id, doc) in want {
            if self.embeds.previews.contains_key(&id) { continue }
            let editor = match super::linked::open(&doc, window, cx) {
                Ok(e) => e,
                Err(e) => { log::error!("嵌入打不开 {doc}: {e:#}"); continue }
            };
            let ro = self.read_only || self.locked;
            editor.update(cx, |e, cx| { e.embedded = true; if ro { e.set_read_only(true, cx) } });
            let pending = Rc::new(Cell::new(false));
            let (d, p) = (doc.clone(), pending.clone());
            let sub = cx.subscribe_in(&editor, window, move |_, ed, ev: &EditorEvent, _, cx| match ev {
                EditorEvent::Changed => {
                    super::linked::mirror(&d, ed, cx);
                    if !p.replace(true) { save_soon(d.clone(), ed.clone(), p.clone(), cx) }
                }
                EditorEvent::Save => { p.set(false); if let Some(s) = super::linked::save(&d, ed, cx) { cx.emit(EditorEvent::NoteSaved(Box::new(s))) } }
                EditorEvent::OpenDoc(d, how) => cx.emit(EditorEvent::OpenDoc(d.clone(), *how)),
                EditorEvent::OpenDocAt(d, at, how) => cx.emit(EditorEvent::OpenDocAt(d.clone(), *at, *how)),
                EditorEvent::OpenPath(p) => cx.emit(EditorEvent::OpenPath(p.clone())),
                EditorEvent::LibraryChanged => cx.emit(EditorEvent::LibraryChanged),
                EditorEvent::CloudPick(record, keep) => super::linked::pick(&d, ed, record.clone(), *keep, cx),
                EditorEvent::NoteSaved(n) => cx.emit(EditorEvent::NoteSaved(n.clone())),
                _ => {}
            });
            self.embeds.previews.insert(id, Preview { doc, editor, pending, _sub: sub });
        }
    }

    /// 打开: the embedded page, as a page.
    fn open_embed(&mut self, id: BlockId, cx: &mut Context<Self>) {
        let Some(doc) = self.core.block(id).and_then(|b| self.embed_doc(b)) else { return };
        if let Some(p) = self.embeds.previews.get(&id) { let (d, e) = (p.doc.clone(), p.editor.clone()); p.pending.set(false); super::linked::save(&d, &e, cx); }
        cx.emit(EditorEvent::OpenDoc(doc, crate::shell::OpenIn::Here));
    }

    /// 链接视图 / 卡片视图 / 预览视图 of block `id`.
    fn set_embed_view(&mut self, id: BlockId, view: Option<FileView>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(BlockKind::Embed { height, .. }) = self.core.kind_of(id).cloned() else { return };
        match view {
            Some(v) => self.core.set_embed(id, v, height),
            None => self.core.embed_to_inline(id),
        }
        self.changed_preserving_viewport(window, cx);
    }

    /// 卡片视图 / 预览视图 of the mention at `p`.
    pub(super) fn mention_to_embed(&mut self, p: Pos, view: FileView, window: &mut Window, cx: &mut Context<Self>) {
        if self.core.inline_to_embed(p, view).is_some() {
            self.hide_button_card(cx);
            window.focus(&self.focus, cx);
            self.changed(window, cx);
        }
    }

    /// The hover card of a mention (链接视图): 链接视图 · 卡片视图 · 预览视图, centred 4px above it.
    pub(super) fn mention_card(&self, p: Pos, cx: &mut Context<Self>) -> Option<AnyElement> {
        let r = self.probed(super::overlays::Probe::Button(p))?;
        let (_, w) = toolbar_layout(&[tw::TOGGLE; 3]);
        let mut bar = Toolbar::new("mention-card-pop").child(Toggle::tool("mcard-link").editor_icon("view-text").pressed(true).tip_above(crate::l10n::text("链接视图"), None));
        for (key, ic, tip, v) in [("mcard-card", "view-card", "卡片视图", FileView::Card), ("mcard-preview", "view-preview", "预览视图", FileView::Preview)] {
            bar = bar.child(Toggle::tool(key).editor_icon(ic).tip_above(crate::l10n::text(tip), None).on_mouse_down(MouseButton::Left, cx.listener(move |e, _, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
                e.mention_to_embed(p, v, window, cx);
            })));
        }
        let el = bar
            .on_hover(cx.listener(|e, h: &bool, _, cx| { e.btn.card_over = *h; e.sync_button_card(cx); }))
            .on_mouse_down(MouseButton::Left, |_, window, cx| { cx.stop_propagation(); window.prevent_default(); });
        Some(super::overlays::at(self.rel(point(r.center().x - px(w / 2.), r.top() - px(4.))), Anchor::BottomLeft, el))
    }

    fn drag_embed(&mut self, y: f32, cx: &mut Context<Self>) {
        let Some((id, y0, h0, _)) = self.embeds.resize else { return };
        let h = (h0 + y - y0).clamp(MIN_H, MAX_H);
        self.embeds.resize = Some((id, y0, h0, h));
        cx.notify();
    }

    fn end_embed_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, _, h0, h)) = self.embeds.resize.take() else { return };
        if (h - h0).abs() >= 1. { self.core.set_embed(id, FileView::Preview, Some(h.round())); self.changed_preserving_viewport(window, cx); }
        cx.notify();
    }

    /// The views' switch: 链接视图 · 卡片视图 · 预览视图, this one pressed, and 打开.
    fn embed_switch(&self, id: BlockId, view: FileView, cx: &mut Context<Self>) -> Div {
        let toggle = |key: &'static str, ic: &'static str, tip: &'static str, v: Option<FileView>| {
            Toggle::tool((key, id.0 as usize)).editor_icon(ic).pressed(v == Some(view)).tip_above(crate::l10n::text(tip), None)
                .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, window, cx| { cx.stop_propagation(); window.prevent_default(); e.set_embed_view(id, v, window, cx) }))
        };
        div().flex().items_center().gap(px(2.))
            .when(!self.read_only, |d| d
                .child(toggle("emb-link", "view-text", "链接视图", None))
                .child(toggle("emb-card", "view-card", "卡片视图", Some(FileView::Card)))
                .child(toggle("emb-preview", "view-preview", "预览视图", Some(FileView::Preview)))
                .child(div().w(px(1.)).h(px(16.)).mx(px(4.)).bg(Theme::line_border())))
            .child(Button::ghost(("emb-open", id.0 as usize)).sized(ButtonSize::Sm).editor_icon("maximize").tip_above(crate::l10n::text("打开"), None)
                .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, window, cx| { cx.stop_propagation(); window.prevent_default(); e.open_embed(id, cx) })))
    }
}

/// Save `editor`'s page a moment after its first change since the last save. The task keeps the
/// editor: a preview let go of meanwhile is still written, and then forgotten.
fn save_soon(doc: String, editor: Entity<Editor>, pending: Rc<Cell<bool>>, cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(800)).await;
        cx.update(|cx| {
            if pending.replace(false) { super::linked::save(&doc, &editor, cx); }
            if Rc::strong_count(&pending) == 1 { super::linked::close(&doc, &editor, cx) }
        });
    }).detach();
}

/// A preview no longer shown: written if it changed, then forgotten.
fn retire(p: Preview, cx: &mut App) {
    if p.pending.get() { return }
    super::linked::close(&p.doc, &p.editor, cx);
}

impl R<'_> {
    pub(super) fn embed_block(&self, b: &Block, view: FileView, height: Option<f32>, env: Env, cx: &mut Context<Editor>) -> AnyElement {
        if let Some(name) = b.file_embed() { return self.file_chip(b, name, env, cx) }
        let ed = self.ed;
        let id = b.id;
        let doc = ed.embed_doc(b);
        let info = doc.as_deref().and_then(live);
        let width = if env.width > 0. { env.width } else { ed.content_width() };
        let selected = !self.ghost && (self.selected.contains(&id) || ed.core.sel.is_collapsed() && ed.core.sel.head.block == id && self.focused && !ed.core.in_block_mode());
        let group: SharedString = format!("embed-{}", id.0).into();
        let (title, emoji) = match &info {
            Some((t, e)) => (crate::l10n::display_title(t).to_string(), e.clone()),
            None => (match b.embed_target() { Some(EmbedTarget::Wiki(n)) if doc.is_none() => n.to_string(), _ => crate::l10n::text("此文档已被删除").to_string() }, None),
        };
        let gone = info.is_none();
        let board = doc.as_deref().zip(store(cx)).is_some_and(|(d, s)| s.kind(d) == crate::doc_kind::DocKind::Board);
        let rim = if selected { Theme::primary() } else { Theme::button_border() };
        let switch = (!self.ghost).then(|| div().invisible().group_hover(group.clone(), |s| s.visible()).when(selected, |d| d.visible()).child(ed.embed_switch(id, view, cx)));
        let open = move |e: &mut Editor, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Editor>| {
            if ev.modifiers.shift || ev.click_count > 1 { return }
            cx.stop_propagation();
            window.prevent_default();
            e.open_embed(id, cx);
        };
        let header = |big: bool| div().h(px(if big { HEADER_H } else { 24. })).flex().items_center().gap(px(8.))
            .child(div().size(px(20.)).flex_none().flex().items_center().justify_center().child(page_icon(&emoji, board, 16.)))
            .child(div().id(("emb-title", id.0 as usize)).flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap()
                .text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(if gone { Theme::text_disabled() } else { Theme::text() })
                .when(!gone, |d| d.cursor_pointer().on_mouse_down(MouseButton::Left, cx.listener(open)))
                .child(ui_text(title.clone())));
        let preview = ed.embeds.previews.get(&id).map(|p| p.editor.clone()).filter(|_| view == FileView::Preview && !self.ghost);
        let frame = div().id(("embed", id.0 as usize)).group(group.clone()).relative().w(px(width)).rounded(px(RADIUS)).border_1().border_color(rim).bg(Theme::bg_body());
        match preview {
            // 预览视图: the page itself
            Some(editor) => {
                let dragging = ed.embeds.resize.filter(|r| r.0 == id).map(|r| r.3);
                let h = dragging.or(height).unwrap_or(START_H).clamp(MIN_H, MAX_H);
                let grip = div().id(("emb-grip", id.0 as usize)).absolute().left_0().right_0().bottom(px(-5.)).h(px(10.)).flex().justify_center().items_center()
                    .cursor(CursorStyle::ResizeUpDown)
                    .child(div().w(px(36.)).h(px(4.)).rounded_full().when(dragging.is_some(), |d| d.bg(Theme::primary())).when(dragging.is_none(), |d| d.group_hover(group.clone(), |s| s.bg(Theme::line_border()))))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        window.prevent_default();
                        // a double click puts it back to its first height
                        if ev.click_count >= 2 { if let Some(BlockKind::Embed { height: Some(_), .. }) = e.core.kind_of(id) { e.core.set_embed(id, FileView::Preview, None); e.changed_preserving_viewport(window, cx); } return }
                        e.embeds.resize = Some((id, f32::from(ev.position.y), h, h));
                        cx.notify();
                    }));
                frame.h(px(h)).flex().flex_col()
                    .child(div().flex_none().px(px(12.)).border_b_1().border_color(Theme::line_border()).flex().items_center().child(div().flex_1().min_w_0().child(header(true))).children(switch))
                    // clicks inside belong to the page shown, not to this one's caret
                    .child(div().flex_1().min_h_0().overflow_hidden().rounded_b(px(RADIUS))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .child(editor))
                    .when(!ed.read_only, |d| d.child(grip))
                    .when(dragging.is_some(), |d| {
                        let (a, b) = (cx.weak_entity(), cx.weak_entity());
                        d.child(canvas(|_, _, _| {}, move |_, _, window, _| {
                            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| if phase == DispatchPhase::Capture { let _ = a.update(cx, |e, cx| e.drag_embed(f32::from(ev.position.y), cx)); });
                            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| if phase == DispatchPhase::Capture { let _ = b.update(cx, |e, cx| e.end_embed_drag(window, cx)); });
                        }).absolute().size_full())
                    })
                    .into_any_element()
            }
            // 卡片视图 (and a preview in a preview, or before its page is read): icon, title, first lines
            None => {
                let excerpt = doc.as_ref().and_then(|d| ed.embeds.excerpts.get(d)).map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|s| !s.is_empty());
                frame.px(px(14.)).py(px(10.)).flex().items_start().gap(px(8.))
                    .when(!gone && !self.ghost, |d| d.cursor_pointer().on_mouse_down(MouseButton::Left, cx.listener(move |e, ev: &MouseDownEvent, window, cx| if ev.click_count == 2 || e.read_only { open(e, &MouseDownEvent { click_count: 1, ..ev.clone() }, window, cx) })))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                        .child(header(false))
                        .children(excerpt.map(|s| div().pl(px(28.)).text_size(px(13.)).line_height(px(20.)).text_color(Theme::text_caption()).line_clamp(2).child(s))))
                    .children(switch)
                    .into_any_element()
            }
        }
    }
}
