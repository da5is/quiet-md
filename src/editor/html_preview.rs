//! HTML files and self-contained HTML widgets. Source viewing is isolated from the library editor.
use super::{core::{Core, EditKind, Pos, Selection}, render::R, view::Editor};
use crate::model::{Block, BlockId, BlockKind, HtmlBlock, HtmlView, Document, RichText};
use crate::design::{Button, ButtonSize, ButtonGroupSeparator, Toggle, Toolbar, color};
use crate::design::toolbar::{TOOLBAR_H, toolbar_layout, w as tw};
use crate::editor_ui::TipExt;
use crate::editor_theme::Theme;
use crate::rich_text::file_kind::Kind;
use super::overlays::{Probe, at};
use crate::ui::TitleBarExt;
use crate::l10n::tr;
use gpui::{prelude::FluentBuilder, *};
use std::{path::{Path, PathBuf}, sync::Arc};

pub(super) fn html_path(p: &Path) -> bool {
    p.file_name().and_then(|n| n.to_str()).is_some_and(fdl_core::html_page::is_html_name)
}

// Only the plain text on the clipboard can request a widget. The HTML flavour of
// ordinary rich text stays on the normal paste path.
pub(super) fn markup(text: &str) -> bool {
    let s = text.trim().trim_start_matches('\u{feff}').trim_start();
    if !s.starts_with('<') || !s.ends_with('>') { return false }
    let Some(end) = s.find([' ', '\t', '\n', '\r', '>']) else { return false };
    let tag = s[1..end].to_ascii_lowercase();
    if tag == "!doctype" { return s[end..].trim_start().get(..4).is_some_and(|v| v.eq_ignore_ascii_case("html")) }
    matches!(tag.as_str(), "html" | "head" | "body" | "div" | "main" | "article" | "section" | "header" |
        "p" | "table" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "style" | "svg" | "figure" | "details" |
        "button" | "span" | "ul" | "ol" | "form" | "canvas" | "nav" | "footer") && s.to_ascii_lowercase().contains(&format!("</{tag}>"))
}

// Page the read-only source through the editor's existing virtual list. A data
// URI can occupy megabytes on one line. Bound both shaping and gutter work;
// page boundaries never enter the original text, clipboard or search index.
pub(super) struct Source {
    pub text: Arc<str>,
    pub lines: usize,
    pub pages: Vec<SourcePage>,
    tokens: Vec<fdl_core::highlight::Span>,
}

pub(super) struct SourcePage {
    pub start: usize,
    pub line: usize,
    pub continued: bool,
}

impl Source {
    fn new(text: Arc<str>) -> (Document, Box<Self>) {
        let mut doc = Document { blocks: vec![], ..Default::default() };
        let mut pages = Vec::new();
        let (mut start, mut line, mut continued) = (0, 1, false);
        loop {
            let limit = text.floor_char_boundary((start + 2304).min(text.len()));
            let part = &text[start..limit];
            let cut = part.match_indices('\n').nth(47).map(|(i, _)| i)
                .or_else(|| if limit < text.len() { part.rfind('\n') } else { None });
            let body = &part[..cut.unwrap_or(part.len())];
            pages.push(SourcePage { start, line, continued });
            doc.blocks.push(Block::new(BlockKind::code("HTML"), RichText::plain(body)));
            line += body.matches('\n').count();
            start += body.len();
            if start == text.len() { break }
            continued = cut.is_none();
            if !continued { start += 1; line += 1; }
        }
        let tokens = fdl_core::highlight::spans("HTML", &text);
        (doc, Box::new(Self { text, pages, lines: line, tokens }))
    }

    pub fn page(&self, core: &Core, id: BlockId) -> &SourcePage {
        let ix = match core.path(id).and_then(|p| p.first().copied()) {
            Some(super::core::Seg::Child(i)) => i,
            _ => 0,
        };
        &self.pages[ix]
    }

    pub fn offset(&self, core: &Core, p: Pos) -> usize {
        self.page(core, p.block).start + p.offset
    }

    pub fn pos(&self, core: &Core, offset: usize) -> Pos {
        let i = self.pages.partition_point(|p| p.start <= offset) - 1;
        Pos::new(core.doc.blocks[i].id, offset - self.pages[i].start)
    }

    pub fn colors(&self, start: usize, len: usize) -> Vec<crate::highlight::Span> {
        let first = self.tokens.partition_point(|(r, _)| r.end <= start);
        self.tokens[first..].iter().take_while(|(r, _)| r.start < start + len).map(|(r, t)| {
            (r.start.saturating_sub(start)..(r.end - start).min(len), crate::highlight::color(*t), *t == fdl_core::highlight::Tok::Comment)
        }).collect()
    }
}

impl Editor {
    pub fn refresh_html(&mut self, source: Option<Arc<str>>, cx: &mut Context<Self>) {
        if let (Some(code), Some(s)) = (&self.html_code, &source) {
            code.update(cx, |e, cx| {
                if e.source_index.as_ref().is_some_and(|index| index.text == *s) { return }
                let (doc, index) = Source::new(s.clone());
                e.source_index = Some(index);
                e.receive_markdown(&Core::new(doc), cx);
            });
        } else { self.html_code = None; }
        self.html_source = source;
    }

    pub(super) fn source_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Self>> {
        let source = self.html_source.as_ref()?;
        if let Some(code) = &self.html_code { return Some(code.clone()) }
        let code = cx.new(|cx| {
            let (doc, index) = Source::new(source.clone());
            let mut e = Editor::new(doc, self.modified, None, window, cx);
            e.source_index = Some(index);
            e.list.set_overdraw(px(super::scrollbar::SOURCE_OVERDRAW));
            e.html_file = self.html_file.clone();
            e.core.sel = Selection::caret(Pos::new(e.core.doc.blocks[0].id, 0));
            e.set_read_only(true, cx);
            e
        });
        self.html_code = Some(code.clone());
        cx.notify();
        Some(code)
    }

    pub fn toggle_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.html_code.take().is_some() {
            window.focus(&self.focus, cx);
        } else if let Some(code) = self.source_view(window, cx) {
            window.focus(&code.focus_handle(cx), cx);
        }
        cx.notify();
    }

    pub(super) fn html_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let full = self.html_full.and_then(|id| match self.core.kind_of(id) {
            Some(BlockKind::Html(source)) => Some((id.0, source.source.clone())),
            _ => None,
        });
        if full.is_none() {
            self.html_full = None;
            if let Some(code) = &self.html_code {
                if self.focus.is_focused(window) { window.focus(&code.focus_handle(cx), cx); }
                return Some(div().size_full().track_focus(&self.focus).child(code.clone()).into_any_element())
            }
            if !cfg!(target_os = "macos") { return None }
        }
        let widget = full.is_some();
        let title = self.html_full.and_then(|id| self.html_attachment(id)).map(|a| a.filename().to_owned()).unwrap_or_default();
        let (key, source) = match full { Some(pair) => pair, None => (cx.entity_id().as_u64(), self.html_source.clone()?) };
        Some(div().relative().size_full().track_focus(&self.focus).key_context("EditorRO")
            .on_action(cx.listener(|e, _: &super::keymap::Escape, window, cx| e.close_html(window, cx)))
            .flex().flex_col()
            .when(self.html_full.is_some(), |d| d.child(div().id("html-header").title_bar().flex_none().flex().items_center().gap(px(12.))
                .pl(px(crate::theme::traffic_lights_w() + 8.)).h(px(crate::design::HEADER_H)).border_b_1().border_color(color::border())
                .child(div().flex_1().min_w_0().flex().items_center().text_size(px(crate::ui::CRUMB_SIZE)).line_height(px(20.))
                    .child(crate::ui::document_crumb("crumb-html-doc", crate::l10n::display_title(&self.core.doc.title.text))
                        .on_click(cx.listener(|e, _, window, cx| e.close_html(window, cx))))
                    .child(div().mx(px(3.)).flex_none().child(crate::ui::icon("chevron-right", 12., crate::ui::crumb_ink())))
                    .child(div().min_w_0().truncate().text_color(crate::ui::crumb_page()).child(crate::ui::ui_text(title).optical()))
                    .child(div().ml(px(8.)).flex_none().text_size(px(12.)).text_color(color::muted_foreground()).child(super::file::format_size(source.len() as u64))))
                .pr(px(crate::ui::header_right_inset()))
                .child(crate::ui::header_icon("html-download", "download").tip(tr("下载", "Download"), None)
                    .on_click(cx.listener(|e, _, _, cx| {
                        if let Some(id) = e.html_full { e.download_html(id, cx); }
                    })))))
            .child(div().flex_1().min_h_0().w_full().child(Preview { key, source, inline: false, widget, views: self.html_views.clone(), owner: cx.entity().downgrade() }))
            .into_any_element())
    }

    pub(super) fn empty_html(&self) -> Option<BlockId> {
        let sel = self.core.block_sel.as_ref()?;
        (sel.anchor == sel.head && matches!(self.core.kind_of(sel.head), Some(BlockKind::Html(s)) if s.source.is_empty())).then_some(sel.head)
    }

    pub(super) fn embed_html(&mut self, source: HtmlBlock, slot: Option<BlockId>, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only || self.markdown { return }
        if let Some(id) = slot {
            if !matches!(self.core.kind_of(id), Some(BlockKind::Html(s)) if s.source.is_empty()) { return }
            self.core.checkpoint(EditKind::Other);
            if let Some(b) = self.core.block_mut(id) { b.kind = BlockKind::Html(source); }
            self.core.select_block(id);
        } else {
            let over_blocks = self.core.in_block_mode();
            if over_blocks {
                self.core.begin_group();
                self.core.paste_over_block_sel();
            }
            self.core.paste_blocks(vec![Block::new(BlockKind::Html(source), RichText::default()), Block::text("")]);
            if over_blocks { self.core.end_group(); }
        }
        self.slash = None;
        self.menu = None;
        window.focus(&self.focus, cx);
        self.changed(window, cx);
    }

    pub(super) fn load_html(&mut self, path: PathBuf, slot: Option<BlockId>, window: &mut Window, cx: &mut Context<Self>) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let task = cx.background_spawn(async move { std::fs::read_to_string(path) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |e, window, cx| match result {
                Ok(s) if !s.trim().is_empty() => e.embed_html(HtmlBlock { name, source: s.into(), ..Default::default() }, slot, window, cx),
                _ => e.toast(crate::l10n::text("文件读取失败"), cx),
            });
        }).detach();
    }

    fn pick_html(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only { return }
        self.core.select_block(id);
        self.close_menu_focus(window, cx);
        if let Some(mut paths) = crate::devtools::take_pick() {
            if let Some(path) = paths.pop() && html_path(&path) { self.load_html(path, Some(id), window, cx); }
            return
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true, directories: false, multiple: false, prompt: None,
            extensions: Some(vec!["html".into(), "htm".into()]),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = rx.await && let Some(path) = paths.pop() && html_path(&path) {
                let _ = this.update_in(cx, |e, window, cx| e.load_html(path, Some(id), window, cx));
            }
        }).detach();
    }
}

impl R<'_> {
    pub(super) fn html_widget(&self, b: &Block, html: &HtmlBlock, cx: &mut Context<Editor>) -> AnyElement {
        let id = b.id;
        let selected = self.selected.contains(&id);
        let source = &html.source;
        let interactive = html.view == HtmlView::Interactive && !source.is_empty();
        let frame = div().id(("html", id.0)).relative().overflow_hidden().max_w_full()
            .when(source.is_empty() || html.view.embeds_page(), |d| d.w_full())
            .when(source.is_empty() || html.view != HtmlView::Link, |d| d.rounded(px(crate::design::R)).border_1()
                .border_color(if selected || self.ed.html_hover == Some(id) { Theme::code_hover_ring() } else if interactive { gpui::transparent_black() } else { Theme::button_border() }));
        if source.is_empty() {
            return frame.p(px(24.)).flex().flex_col().gap(px(16.)).bg(color::muted())
                .when(!self.ed.read_only && !self.ghost, |d| d.cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |e, _, w, cx| e.pick_html(id, w, cx))))
                .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(color::foreground()).child(tr("HTML 块", "HTML block")))
                .child(div().w_full().h(px(236.)).rounded(px(crate::design::R)).border_1().border_dashed()
                    .border_color(if self.ed.img.html_drop == Some(id) { color::primary() } else { color::border() }).bg(color::background()).flex().flex_col().justify_center().items_center().gap(px(24.))
                    .child(crate::design::icon(if self.ed.read_only { "code" } else { "plus" }, 36., color::muted_foreground()))
                    .when(!self.ed.read_only, |d| d.child(div().text_size(px(15.)).text_color(color::muted_foreground())
                        .child(tr("拖入 HTML 文件，或点击上传", "Drop an HTML file or click to upload")))))
                .into_any_element()
        }
        let name = html.filename().to_owned();
        let size = super::file::format_size(source.len() as u64);
        let preview = html.view == HtmlView::Preview;
        let link = html.view == HtmlView::Link;
        // Zero denotes an explicit viewport layout. Keep the uncapped measurement
        // when switching views so the same WebKit page can keep playing.
        let height = match (interactive, self.ed.html_heights.get(&id).copied()) {
            (true, Some(0)) => self.ed.html_viewport,
            (true, Some(h)) => h as f32,
            (false, Some(h)) if h > 0 => h.min(409) as f32,
            _ => 409.,
        };
        let card = html.view == HtmlView::Card;
        let label = if link {
            div().min_w_0().text_size(px(crate::editor_theme::body_size())).line_height(px(crate::editor_theme::body_line()))
                .text_color(Theme::link()).hover(|s| s.text_color(Theme::link_hover()))
                .text_ellipsis().whitespace_nowrap().overflow_hidden().child(name)
        } else {
            div().flex().items_center().gap(px(if card { 12. } else { 8. })).min_w_0().overflow_hidden()
            .child(super::file::type_icon(Kind::Code, if card { 48. } else { 20. }))
            .child(div().min_w_0().flex().flex_col()
                .child(div().text_size(px(if card { 16. } else { 14. }))
                    .text_color(Theme::text()).overflow_hidden()
                    .map(|d| if card { d.line_height(px(22.)).max_h(px(44.)).line_clamp(2) } else { d.text_ellipsis().whitespace_nowrap() }).child(name))
                .when(card, |d| d.child(div().text_size(px(12.)).line_height(px(17.)).text_color(Theme::text_caption()).child(size.clone()))))
            .when(preview, |d| d.child(div().id(("html-info", id.0)).tip_above(&size, None)
                .child(crate::design::icon("info", 14., color::muted_foreground()))))
        };
        let footer = div().id(("html-label", id.0)).flex().items_center().justify_between().gap(px(8.)).min_w_0()
            .when(preview, |d| d.border_t_1().border_color(color::border()).h(px(42.)).px(px(12.)))
            .when(card, |d| d.h(px(64.)).pl(px(8.)).pr(px(20.)))
            .when(cfg!(target_os = "macos"), |d| d.cursor_pointer())
            .child(label)
            .when(card && cfg!(target_os = "macos"), |d| d.child(div().size(px(34.)).flex_none().flex().items_center().justify_center()
                .child(crate::design::icon("eye-open", 18., Theme::icon()))))
            .on_mouse_move(cx.listener(move |e, _, _, cx| e.hover_html(id, true, cx)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |e, _, w, cx| {
                cx.stop_propagation();
                e.click_html(id, w, cx);
            }));
        let boxes = self.ed.file.boxes.clone();
        let frame = frame.when(card, |d| d.w(px(400.)).bg(Theme::bg_body()).shadow(crate::design::shadow::rest()))
            .when(!self.ghost, |d| d.child(canvas(move |bounds, _, _| { boxes.borrow_mut().insert(id, bounds); }, |_, _, _, _| {}).absolute().inset_0()))
            .when(html.view.embeds_page(), |d| {
                if !cfg!(target_os = "macos") || self.ghost {
                    return d.child(div().p(px(12.)).text_size(px(13.)).font_family(crate::editor_theme::MONO_FONT).child(source.to_string()))
                }
                d.child(div().relative().w_full().h(px(height)).overflow_hidden()
                    .child(Preview { key: id.0, source: source.clone(), inline: true, widget: true, views: self.ed.html_views.clone(), owner: cx.entity().downgrade() }))
            })
            .when(!interactive, |d| d.child(footer));
        div().flex().w_full().child(frame).into_any_element()
    }
}

impl Editor {
    fn html_attachment(&self, id: BlockId) -> Option<&HtmlBlock> {
        match self.core.kind_of(id) { Some(BlockKind::Html(a)) if !a.source.is_empty() => Some(a), _ => None }
    }

    // Allow crossing from the native view to the floating toolbar and footer.
    fn hover_html(&mut self, id: BlockId, inside: bool, cx: &mut Context<Self>) {
        if inside {
            self.html_leave = None;
            if self.html_hover != Some(id) { self.html_hover = Some(id); cx.notify(); }
        } else if self.html_hover == Some(id) {
            self.html_leave = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
                let _ = this.update(cx, |e, cx| {
                    if e.html_hover == Some(id) { e.html_hover = None; cx.notify(); }
                });
            }));
        }
    }

    fn selected_html(&self) -> Option<BlockId> {
        self.core.block_sel.as_ref().filter(|s| s.anchor == s.head).map(|s| s.head)
    }

    fn click_html(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        if self.html_full.is_some() || self.html_attachment(id).is_none() { return }
        if cfg!(target_os = "macos") && self.html_armed == Some(id) && self.selected_html() == Some(id) {
            self.expand_html(id, window, cx);
            return
        }
        self.html_armed = Some(id);
        self.core.select_block(id);
        self.close_menu_focus(window, cx);
    }

    fn close_html(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.html_full.take().is_some() { self.core.clear_block_sel(); }
        window.refresh();
        self.close_menu_focus(window, cx);
    }

    fn expand_html(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        self.html_hover = None;
        self.html_armed = None;
        self.html_full = Some(id);
        window.refresh();
        self.close_menu_focus(window, cx);
    }

    fn download_html(&mut self, id: BlockId, cx: &mut Context<Self>) {
        let Some(a) = self.html_attachment(id) else { return };
        let source = a.source.clone();
        let picked = crate::devtools::take_pick().and_then(|v| v.into_iter().next());
        let dir = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
        let rx = picked.is_none().then(|| cx.prompt_for_new_path(&dir, Some(a.filename())));
        cx.spawn(async move |this, cx| {
            let Some(path) = (match rx { Some(rx) => rx.await.ok().and_then(Result::ok).flatten(), None => picked }) else { return };
            if cx.background_spawn(async move { std::fs::write(path, source.as_bytes()) }).await.is_err() {
                let _ = this.update(cx, |e, cx| e.toast(tr("下载失败", "Download failed"), cx));
            }
        }).detach();
    }

    #[cfg(target_os = "macos")]
    fn share_html(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self.html_attachment(id).cloned() else { return };
        let pos = window.mouse_position();
        let file = cx.background_spawn(async move { native::ShareFile::write(&a) });
        cx.spawn_in(window, async move |this, cx| {
            let result = file.await;
            let _ = this.update_in(cx, |e, w, cx| {
                let Ok(file) = result else { return e.toast(tr("分享失败", "Sharing failed"), cx) };
                if e.html_attachment(id).is_none() { return }
                file.show(w, pos);
                e.html_views.shares.borrow_mut().push(file);
            });
        }).detach();
    }

    pub(super) fn html_toolbar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.menu.is_some() || self.slash.is_some() || self.dragging || self.block_drag.is_some() { return None }
        let id = self.selected_html()?;
        let a = self.html_attachment(id)?;
        let rect = self.probed(Probe::File(id)).or_else(|| self.probed(Probe::Block(id)))?;
        let vp = self.list.viewport_bounds();
        if !rect.intersects(&vp) || (a.view == HtmlView::Interactive && rect.top() < vp.top()) { return None }
        let act = |f: fn(&mut Editor, BlockId, &mut Window, &mut Context<Editor>)| {
            cx.listener(move |e, _: &MouseDownEvent, w, cx| {
                cx.stop_propagation();
                w.prevent_default();
                f(e, id, w, cx);
            })
        };
        let btn = |key: &'static str, icon: &'static str, tip: &'static str| {
            Button::ghost(key).sized(ButtonSize::Sm).editor_icon(icon).tip_above(crate::l10n::text(tip), None)
        };
        let mut bar = Toolbar::new("html-toolbar").on_mouse_move(cx.listener(move |e, _, _, cx| e.hover_html(id, true, cx))).on_mouse_down(MouseButton::Left, |_, w, cx| {
            cx.stop_propagation();
            w.prevent_default();
        });
        let mut widths = vec![];
        if cfg!(target_os = "macos") {
            bar = bar.child(btn("ht-full", "maximize", "全屏").on_mouse_down(MouseButton::Left, act(Editor::expand_html)));
            widths.push(tw::BUTTON);
        }
        bar = bar.child(btn("ht-save", "download", "下载").on_mouse_down(MouseButton::Left, act(|e,id,_,cx| e.download_html(id,cx))));
        widths.push(tw::BUTTON);
        if !self.read_only {
            bar = bar.child(ButtonGroupSeparator::new());
            widths.push(tw::SEPARATOR);
            for (key, icon, tip, view) in [("ht-link-view", "link", "链接视图", HtmlView::Link),
                ("ht-card", "view-card", "卡片视图", HtmlView::Card), ("ht-preview", "eye-open", "预览视图", HtmlView::Preview),
                ("ht-interactive", "pointer", "交互视图", HtmlView::Interactive)] {
                if view == HtmlView::Interactive && !cfg!(target_os = "macos") { continue }
                let toggle = Toggle::tool(key).pressed(a.view == view);
                let toggle = if view == HtmlView::Card {
                    toggle.child(div().size(px(16.)).flex().items_center().justify_center()
                        .child(div().w(px(15.)).h(px(11.)).rounded(px(2.5)).border(px(1.5)).border_color(color::foreground())
                            .child(div().mt(px(2.)).h(px(1.5)).w_full().bg(color::foreground()))))
                } else { toggle.icon(icon) };
                bar = bar.child(toggle.tip_above(crate::l10n::text(tip), None)
                    .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, w, cx| {
                        cx.stop_propagation();
                        w.prevent_default();
                        if e.html_attachment(id).is_none_or(|a| a.view == view) { return }
                        e.html_armed = None;
                        e.core.set_html_view(id, view);
                        e.core.select_block(id);
                        e.changed_preserving_viewport(w, cx);
                    })));
                widths.push(tw::TOGGLE);
            }
        }
        bar = bar.child(ButtonGroupSeparator::new());
        widths.push(tw::SEPARATOR);
        if !self.links.me.is_empty() {
            bar = bar.child(btn("ht-link", "copy", "复制链接").on_mouse_down(MouseButton::Left, act(|e,id,_,cx| {
                let block = fdl_core::block_ref::pin_of(&e.core.doc, id);
                let url = fdl_core::app_url::Target::Doc { top: None, doc: e.links.me.clone(), block, comment: None, element: None }.to_url();
                crate::clipboard::write_text(url, cx);
                e.toast(tr("链接已复制", "Link copied"), cx);
            })));
            widths.push(tw::BUTTON);
        }
        #[cfg(target_os = "macos")]
        {
            bar = bar.child(Button::ghost("ht-share").sized(ButtonSize::Sm).icon("share").tip_above(tr("分享", "Share"), None)
                .on_click(cx.listener(move |e, _, w, cx| e.share_html(id, w, cx))));
        }
        #[cfg(not(target_os = "macos"))]
        {
            bar = bar.child(btn("ht-copy", "copy", "复制").on_mouse_down(MouseButton::Left, act(|e,id,_,cx| {
                if e.copy_single_block(id, cx) { e.toast(tr("已复制", "Copied"), cx); }
            })));
        }
        widths.push(tw::BUTTON);
        if !self.read_only {
            bar = bar.child(ButtonGroupSeparator::new()).child(btn("ht-comment", "comment", "评论")
                .on_mouse_down(MouseButton::Left, act(|e,id,w,cx| e.block_menu_action(id, super::view::BlockAct::Comment, w, cx))));
            widths.extend([tw::SEPARATOR, tw::BUTTON]);
        }
        let (_, width) = toolbar_layout(&widths);
        let left = f32::from(vp.left()) + 8.;
        let x = (f32::from(rect.center().x) - width / 2.).clamp(left, (f32::from(vp.right()) - width - 8.).max(left));
        let y = (rect.top() - px(TOOLBAR_H + 8.)).max(vp.top() + px(4.));
        Some(at(self.rel(point(px(x), y)), Anchor::TopLeft, bar))
    }
}

// Element IDs change when the page takes over the window. Reuse its WebKit instance
// across that move, while letting offscreen list rows release theirs.
#[derive(Clone, Default)]
pub(super) struct Views {
    #[cfg(target_os = "macos")]
    shares: std::rc::Rc<std::cell::RefCell<Vec<native::ShareFile>>>,
    #[cfg(target_os = "macos")]
    pages: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<BlockId, WeakEntity<Option<native::Page>>>>>,
}

#[derive(IntoElement)]
struct Preview {
    views: Views,
    owner: WeakEntity<Editor>,
    key: u64,
    source: Arc<str>,
    inline: bool,
    widget: bool,
}

impl RenderOnce for Preview {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        #[cfg(target_os = "macos")]
        {
            let id = BlockId(self.key);
            let state = if self.widget {
                let entry = window.use_keyed_state(("html-widget", self.key), cx, |window, cx| {
                    let mut pages = self.views.pages.borrow_mut();
                    if let Some(page) = pages.get(&id).and_then(|w| w.upgrade()) { return page }
                    pages.retain(|_, w| w.upgrade().is_some());
                    let page = cx.new(|cx| native::Page::new(window, cx, Some(self.owner.clone()), id));
                    pages.insert(id, page.downgrade());
                    page
                });
                entry.read(cx).clone()
            } else {
                window.use_keyed_state(("html-page", self.key), cx, |window, cx| native::Page::new(window, cx, None, id))
            };
            if let Some(view) = state.update(cx, |page, cx| page.as_mut().map(|p| p.show(self.source, cx))) {
                if !self.inline { return view.into_any_element() }
                let editor = self.owner;
                return div().size_full().child(view)
                    .on_action(move |_: &super::keymap::Escape, window, cx| {
                        let _ = editor.update(cx, |e, cx| e.close_menu_focus(window, cx));
                    })
                    .into_any_element()
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (self.key, self.source, self.inline, self.widget, self.owner, self.views, window, cx);
        div().text_color(color::muted_foreground()).child(tr("无法显示 HTML 预览", "HTML preview unavailable")).into_any_element()
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::*;
    use crate::printing::native::ns_string;
    use core_graphics::geometry::{CGPoint, CGRect, CGSize};
    use objc::{class, msg_send, sel, sel_impl, declare::ClassDecl, rc::StrongPtr, runtime::{Class, NO, Object, Sel}};
    use std::ptr::{NonNull, null_mut};

    // The share service may read the URL after its menu closes. Keep the copy
    // private and alive for the lifetime of the editor.
    pub(super) struct ShareFile(PathBuf);

    impl ShareFile {
        pub(super) fn write(a: &HtmlBlock) -> std::io::Result<Self> {
            use std::os::unix::fs::DirBuilderExt;
            let dir = std::env::temp_dir().join(format!("quiet-html-{}", uuid::Uuid::new_v4()));
            std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
            let file = Self(dir.join(a.filename()));
            std::fs::write(&file.0, a.source.as_bytes())?;
            Ok(file)
        }

        pub(super) fn show(&self, window: &Window, pos: Point<Pixels>) {
            let view = crate::platform::handle_of(window) as *mut Object;
            if view.is_null() { return }
            unsafe {
                let url: *mut Object = msg_send![class!(NSURL), fileURLWithPath: ns_string(&self.0.to_string_lossy())];
                let items: *mut Object = msg_send![class!(NSArray), arrayWithObject: url];
                let picker: *mut Object = msg_send![class!(NSSharingServicePicker), alloc];
                let picker = StrongPtr::new(msg_send![picker, initWithItems: items]);
                let bounds: CGRect = msg_send![view, bounds];
                let flipped: objc::runtime::BOOL = msg_send![view, isFlipped];
                let y = f32::from(pos.y) as f64;
                let point = CGPoint::new(f32::from(pos.x) as f64, if flipped == NO { bounds.size.height - y } else { y });
                let rect = CGRect::new(&point, &CGSize::new(1., 1.));
                let _: () = msg_send![*picker, showRelativeToRect: rect ofView: view preferredEdge: 1usize];
            }
        }
    }

    impl Drop for ShareFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
            if let Some(dir) = self.0.parent() { let _ = std::fs::remove_dir(dir); }
        }
    }

    // CSP does not restrict top-level navigation. Only permit the in-memory page and its sandboxed child.
    extern "C" fn decide(_: &Object, _: Sel, _: *mut Object, action: *mut Object, reply: *mut Object) {
        unsafe {
            let request: *mut Object = msg_send![action, request];
            let url: *mut Object = msg_send![request, URL];
            let absolute: *mut Object = msg_send![url, absoluteString];
            let blank: objc::runtime::BOOL = msg_send![absolute, isEqualToString: ns_string("about:blank")];
            let child: objc::runtime::BOOL = msg_send![absolute, isEqualToString: ns_string("about:srcdoc")];
            let handler = &*reply.cast::<block2::Block<dyn Fn(isize)>>();
            handler.call(((blank != NO || child != NO) as isize,));
        }
    }

    // Only Quiet's isolated WebKit world can reach this handler. The widget cannot invoke it from its own world.
    use futures::{StreamExt, channel::mpsc::{UnboundedSender, unbounded}};
    enum Event { Height(u32), Wheel(f32), Hover(bool), Click { control: bool } }
    thread_local! {
        static WIDGETS: std::cell::RefCell<std::collections::HashMap<usize, UnboundedSender<Event>>> = Default::default();
    }

    extern "C" fn measured(this: &Object, _: Sel, _: *mut Object, message: *mut Object) {
        unsafe {
            let body: *mut Object = msg_send![message, body];
            let name: *mut Object = msg_send![message, name];
            let numeric: objc::runtime::BOOL = msg_send![body, isKindOfClass: class!(NSNumber)];
            if numeric == NO { return }
            let height: objc::runtime::BOOL = msg_send![name, isEqualToString: ns_string("size")];
            let value: f64 = msg_send![body, doubleValue];
            if !value.is_finite() { return }
            let hover: objc::runtime::BOOL = msg_send![name, isEqualToString: ns_string("hover")];
            let click: objc::runtime::BOOL = msg_send![name, isEqualToString: ns_string("click")];
            let event = if click != NO { Event::Click { control: value == 2. } }
                else if height != NO { Event::Height(if value == 0. { 0 } else { value.clamp(80., 16384.) as u32 }) }
                else if hover != NO { Event::Hover(value != 0.) } else { Event::Wheel(value as f32) };
            WIDGETS.with(|views| {
                if let Some(tx) = views.borrow().get(&(this as *const _ as usize)) {
                    let _ = tx.unbounded_send(event);
                }
            });
        }
    }

    const MEASURE: &str = r#"
        (() => {
        if (window === top || window.parent !== top || !document.body) return;
        const bridge = window.webkit.messageHandlers;
        const root = document.documentElement;
        let inside = false;
        const enter = () => { if (!inside) bridge.hover.postMessage(1); inside = true };
        window.addEventListener("pointermove", enter, true);
        root.addEventListener("pointerenter", enter);
        root.addEventListener("pointerleave", () => { inside = false; bridge.hover.postMessage(0) });
        window.addEventListener("pointerdown", e => {
            if (!e.isTrusted || e.button !== 0) return;
            bridge.hover.postMessage(1);
            // Even a full-bleed canvas needs a way to switch views. Let WebKit
            // keep focus and deliver the gesture to the page.
            bridge.click.postMessage(2);
        }, true);
        // Only a real click on passive content belongs to the attachment.
        window.addEventListener("click", e => {
            if (!e.isTrusted || e.defaultPrevented || e.button !== 0 || !getSelection()?.isCollapsed) return;
            for (const node of e.composedPath()) {
                if (!(node instanceof Element)) continue;
                if (node.matches("a,button,input,label,select,textarea,summary,audio,video,canvas,[role=button],[role=link],[tabindex],[onclick]") ||
                    getComputedStyle(node).cursor === "pointer") return;
            }
            bridge.click.postMessage(1);
        });
        const body = document.body;
        const viewport = document.querySelector('meta[name="html-box-height-mode" i]')?.content === 'viewport';
        let last = -1;
        const resize = () => {
            const r = body.getBoundingClientRect();
            const margin = parseFloat(getComputedStyle(body).marginBottom) || 0;
            const h = viewport ? 0 : Math.max(80, Math.ceil(r.bottom + scrollY + margin));
            if (h !== last) bridge.size.postMessage(last = h);
        };
        new ResizeObserver(resize).observe(body);
        resize();
        window.addEventListener("wheel", e => {
            if (e.ctrlKey || !e.deltaY) return;
            for (let node = e.target; node instanceof Element; node = node.parentElement) {
                if (node.scrollHeight > node.clientHeight && /auto|scroll/.test(getComputedStyle(node).overflowY)
                    && (e.deltaY < 0 ? node.scrollTop > 0 : node.scrollTop + node.clientHeight < node.scrollHeight - 1)) return;
            }
            if (document.documentElement.scrollHeight > innerHeight + 1 && (e.deltaY < 0 ? scrollY > 0 : scrollY + innerHeight < document.documentElement.scrollHeight - 1)) return;
            e.preventDefault();
            bridge.wheel.postMessage(e.deltaY * (e.deltaMode === 1 ? 20 : 1));
        }, { passive: false });
        })();
    "#;

    impl Drop for Page {
        fn drop(&mut self) {
            WIDGETS.with(|views| { views.borrow_mut().remove(&(*self._delegate as usize)); });
        }
    }

    // A click returning to a note should also operate the control under the pointer.
    fn widget_class() -> &'static Class {
        if let Some(c) = Class::get("QuietHTMLWidgetView") { return c }
        extern "C" fn accepts(_: &Object, _: Sel, _: *mut Object) -> objc::runtime::BOOL { objc::runtime::YES }
        // WebKit may consume movement without sending a DOM pointerenter, especially
        // when reattaching a live page after fullscreen. Keep normal WebKit dispatch.
        extern "C" fn moved(this: &Object, _: Sel, event: *mut Object) {
            unsafe {
                let delegate: *mut Object = msg_send![this, navigationDelegate];
                if let Some(owner) = delegate.as_ref() { track(owner, sel!(mouseMoved:), event); }
                let _: () = msg_send![super(this, class!(WKWebView)), mouseMoved: event];
            }
        }
        let mut c = ClassDecl::new("QuietHTMLWidgetView", class!(WKWebView)).expect("HTML widget");
        unsafe {
            c.add_method(sel!(mouseMoved:), moved as extern "C" fn(&Object, Sel, *mut Object));
            c.add_method(sel!(acceptsFirstMouse:), accepts as extern "C" fn(&Object, Sel, *mut Object) -> objc::runtime::BOOL);
        }
        c.register()
    }

    extern "C" fn track(this: &Object, sel: Sel, _: *mut Object) {
        WIDGETS.with(|views| {
            if let Some(tx) = views.borrow().get(&(this as *const _ as usize)) {
                let _ = tx.unbounded_send(Event::Hover(sel != sel!(mouseExited:)));
            }
        });
    }

    fn delegate() -> &'static Class {
        if let Some(c) = Class::get("QuietHTMLPreviewDelegate") { return c }
        let mut c = ClassDecl::new("QuietHTMLPreviewDelegate", class!(NSObject)).expect("HTML delegate");
        unsafe {
            for selector in [sel!(mouseEntered:), sel!(mouseExited:)] {
                c.add_method(selector, track as extern "C" fn(&Object, Sel, *mut Object));
            }
            c.add_method(sel!(userContentController:didReceiveScriptMessage:),
                measured as extern "C" fn(&Object, Sel, *mut Object, *mut Object));
            c.add_method(sel!(webView:decidePolicyForNavigationAction:decisionHandler:),
                decide as extern "C" fn(&Object, Sel, *mut Object, *mut Object, *mut Object));
        }
        c.register()
    }

    pub(super) struct Page {
        widget: bool,
        view: NativeView,
        web: StrongPtr,
        _delegate: StrongPtr,
        _focus: Option<Subscription>,
        source: Option<Arc<str>>,
        pending: Option<Task<()>>,
    }

    impl Page {
        pub(super) fn new(window: &mut Window, cx: &mut Context<Option<Self>>, inline: Option<WeakEntity<Editor>>, id: BlockId) -> Option<Self> {
            let widget = inline.is_some();
            // GPUI owns placement and clipping. WKWebView keeps only a weak navigation delegate.
            unsafe {
                let config = StrongPtr::new(msg_send![class!(WKWebViewConfiguration), new]);
                let _: () = msg_send![*config, setAllowsAirPlayForMediaPlayback: NO];
                let store: *mut Object = msg_send![class!(WKWebsiteDataStore), nonPersistentDataStore];
                let _: () = msg_send![*config, setWebsiteDataStore: store];
                let options: *mut Object = msg_send![*config, preferences];
                let _: () = msg_send![options, setJavaScriptCanOpenWindowsAutomatically: NO];
                let preferences: *mut Object = msg_send![*config, defaultWebpagePreferences];
                let _: () = msg_send![preferences, setAllowsContentJavaScript: if widget { objc::runtime::YES } else { NO }];
                let policy = StrongPtr::new(msg_send![delegate(), new]);
                if inline.is_some() {
                    let controller: *mut Object = msg_send![*config, userContentController];
                    let world: *mut Object = msg_send![class!(WKContentWorld), defaultClientWorld];
                    for name in ["size", "wheel", "hover", "click"] {
                        let _: () = msg_send![controller, addScriptMessageHandler: *policy contentWorld: world name: ns_string(name)];
                    }
                    let script: *mut Object = msg_send![class!(WKUserScript), alloc];
                    let script = StrongPtr::new(msg_send![script, initWithSource: ns_string(MEASURE)
                        injectionTime: 1isize forMainFrameOnly: NO inContentWorld: world]);
                    let _: () = msg_send![controller, addUserScript: *script];
                }
                let frame = CGRect::new(&CGPoint::new(0., 0.), &CGSize::new(1., 1.));
                let web: *mut Object = msg_send![widget_class(), alloc];
                let web = StrongPtr::new(msg_send![web, initWithFrame: frame configuration: *config]);
                let _: () = msg_send![*web, setNavigationDelegate: *policy];
                let view = NativeView::new(NonNull::new((*web).cast())?, window, cx).ok()?;
                let mut subscription = None;
                if let Some(editor) = inline {
                    // Track the whole view, including transparent margins and inactive windows.
                    let area: *mut Object = msg_send![class!(NSTrackingArea), alloc];
                    // MouseEnteredAndExited | ActiveAlways | InVisibleRect
                    let area = StrongPtr::new(msg_send![area, initWithRect: frame options: 0x281usize
                        owner: *policy userInfo: null_mut::<Object>()]);
                    let _: () = msg_send![*web, addTrackingArea: *area];
                    let focus = view.focus_handle(cx);
                    let weak = editor.clone();
                    subscription = Some(cx.on_focus(&focus.clone(), window, move |_, _, cx| {
                        let _ = weak.update(cx, |e, cx| {
                            e.menu = None;
                            e.html_focus = Some(focus.clone());
                            cx.notify();
                        });
                    }));
                    let (tx, mut rx) = unbounded();
                    WIDGETS.with(|views| { views.borrow_mut().insert(*policy as usize, tx); });
                    cx.spawn_in(window, async move |_, cx| {
                        while let Some(event) = rx.next().await {
                            if editor.update_in(cx, |e, window, cx| {
                                if e.html_full.is_some() { return }
                                match event {
                                    Event::Click { control } => {
                                        match e.html_attachment(id).map(|a| a.view) {
                                            Some(HtmlView::Preview) if !control => e.click_html(id, window, cx),
                                            Some(HtmlView::Interactive) if control && e.selected_html() != Some(id) => {
                                                e.core.select_block(id);
                                                cx.notify();
                                            }
                                            _ => {}
                                        }
                                        return
                                    }
                                    Event::Height(h) => if e.html_heights.insert(id, h) == Some(h) { return },
                                    Event::Hover(on) => return e.hover_html(id, on, cx),
                                    Event::Wheel(y) => {
                                        e.wheel_stops_glide();
                                        e.list.scroll_by(px(y));
                                    }
                                }
                                cx.notify();
                            }).is_err() { break }
                        }
                    }).detach();
                }
                view.reserve_action::<crate::shell::FindInDoc>();
                view.reserve_action::<crate::shell::ReplaceInDoc>();
                view.reserve_action::<crate::editor::keymap::Escape>();
                Some(Self { widget, view, web, _delegate: policy, _focus: subscription, source: None, pending: None })
            }
        }

        pub(super) fn show(&mut self, source: Arc<str>, cx: &mut Context<Option<Self>>) -> NativeView {
            if self.source.as_ref() != Some(&source) {
                let widget = self.widget;
                let editing = self.source.is_some();
                self.source = Some(source.clone());
                // Replacing the task cancels a pending reload. Parsing never holds up typing.
                self.pending = Some(cx.spawn(async move |this, cx| {
                    if editing { cx.background_executor().timer(std::time::Duration::from_millis(180)).await; }
                    let html = cx.background_spawn(async move { preview_page(&source, widget) }).await;
                    let _ = this.update(cx, |page, _| {
                        if let Some(page) = page {
                            unsafe {
                                let _: *mut Object = msg_send![*page.web, loadHTMLString: ns_string(&html) baseURL: null_mut::<Object>()];
                            }
                        }
                    });
                }));
            }
            self.view.set_background(color::background(), cx);
            self.view.clone()
        }
    }

    fn preview_page(source: &str, widget: bool) -> String {
        use html5ever::{serialize, tendril::TendrilSink};
        use markup5ever_rcdom::{NodeData, RcDom, SerializableHandle};
        let dom = html5ever::parse_document(RcDom::default(), Default::default()).one(source);
        // Drop resource hints, refresh, embedded browsing contexts and file pickers before WebKit
        // sees them. Keep inline CSS, SVG and data images. Never pass the file's directory as a URL.
        let mut stack = vec![dom.document.clone()];
        while let Some(n) = stack.pop() {
            n.children.borrow_mut().retain(|child| {
                if let NodeData::Element { name, attrs, .. } = &child.data {
                    let tag: &str = name.local.as_ref();
                    if widget && tag == "meta" && attrs.borrow().iter().any(|a| a.name.local.as_ref() == "name"
                        && a.value.eq_ignore_ascii_case("html-box-height-mode")) {
                        attrs.borrow_mut().retain(|a| matches!(a.name.local.as_ref(), "name" | "content"));
                        return true
                    }
                    if !widget && matches!(tag, "script" | "input" | "template") { return false }
                    if tag == "input" && attrs.borrow().iter().any(|a| a.name.local.as_ref() == "type" && a.value.eq_ignore_ascii_case("file")) { return false }
                    if matches!(tag, "noscript" | "link" | "meta" | "base" |
                        "iframe" | "frame" | "frameset" | "object" | "embed" | "applet" | "portal") { return false }
                    attrs.borrow_mut().retain(|a| {
                        let attr: &str = a.name.local.as_ref();
                        match attr {
                            "href" => a.value.starts_with('#') || tag == "image" && a.value.starts_with("data:image/"),
                            "src" => tag == "img" && a.value.starts_with("data:image/")
                                || matches!(tag, "audio" | "source") && a.value.starts_with("data:audio/"),
                            "srcset" | "srcdoc" | "poster" | "background" | "ping" | "autofocus" | "contenteditable" |
                            "download" | "action" | "formaction" | "target" | "formtarget" | "autoplay" | "manifest" => false,
                            _ => widget || !attr.starts_with("on"),
                        }
                    });
                }
                stack.push(child.clone());
                true
            });
        }
        let scripts = if widget { "'unsafe-inline'" } else { "'none'" };
        let policy = format!("default-src 'none'; script-src {scripts}; connect-src 'none'; frame-src 'none'; worker-src 'none'; style-src 'unsafe-inline'; img-src data:; media-src data:; font-src data:; base-uri 'none'; form-action 'none'");
        let head = format!(r#"<!doctype html><meta http-equiv="Content-Security-Policy" content="{policy}"><meta name="referrer" content="no-referrer">"#);
        let mut bytes = format!("{head}<style>body{{font-family:system-ui}}</style>").into_bytes();
        serialize(&mut bytes, &SerializableHandle::from(dom.document.clone()), Default::default()).expect("serialize into memory");
        let html = String::from_utf8(bytes).expect("HTML is UTF-8");
        if !widget { return html }
        // No same-origin, navigation, popup, form or download privileges. Only the child
        // receives document markup. Attribute quoting must survive a literal </iframe>.
        let src = html.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;");
        format!(r#"{head}<style>body{{margin:0}}iframe{{display:block;width:100%;height:100vh;border:0}}</style><iframe sandbox="allow-scripts" referrerpolicy="no-referrer" srcdoc="{src}"></iframe>"#)
    }

    #[::core::prelude::v1::test]
    fn preview_isolates_document_markup() {
        let source = r#"<meta http-equiv="refresh" content="0"><script>count()</script><iframe src="https://example.org"></iframe><img src="file:///tmp/a"><button onclick="count()">ok</button>"#;
        let preview = preview_page(source, false);
        assert!(preview.contains("<button>ok</button>"));
        assert!(!preview.contains("count()") && !preview.contains("refresh") && !preview.contains("file:///") && !preview.contains("https://"));
        let widget = preview_page(source, true);
        assert!(widget.contains(r#"<iframe sandbox="allow-scripts""#) && widget.contains("count()"));
        assert!(widget.contains("connect-src 'none'") && !widget.contains("allow-same-origin") && !widget.contains("https://"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn source_offsets_survive_long_lines_and_utf8_page_boundaries() {
        let text = format!("{}中文\n{}\n", "x".repeat(2303), "行\n".repeat(99));
        let (doc, source) = Source::new(text.clone().into());
        let core = Core::new(doc);
        assert!(source.pages[1].continued);
        for offset in text.char_indices().map(|(i, _)| i).chain([text.len()]) {
            let pos = source.pos(&core, offset);
            assert!(pos.offset <= core.len_of(pos.block));
            assert_eq!(source.offset(&core, pos), offset);
        }
    }
}
