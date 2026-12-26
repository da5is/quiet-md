//! Files put in a page of an Obsidian vault, and how they show there (docs/design/obsidian-vault.md, 6.3).
//! Pasted, dropped or picked, a file is copied where the vault keeps attachments (`fdl_core::store::Attachments`),
//! named after the note, and linked as `![[…]]`: one alone on a line is a picture or a card that opens the
//! file in its own app, one among words reads as a link. Undo takes the link back and leaves the file.

use super::core::{Pos, Selection, TITLE, DropPlace};
use super::file::{format_size, type_icon};
use super::render::{Env, R};
use super::view::{Editor, EditorEvent};
use crate::design::{Pointer as _, color, text};
use crate::editor_theme::Theme;
use crate::editor_ui::{TipExt, ui_text};
use crate::l10n::tr;
use crate::model::*;
use crate::rich_text::file_kind::kind_of;
use crate::shell::OpenIn;
use fdl_core::store::Attachments;
use fdl_core::vault::VaultProfile;
use gpui::{prelude::FluentBuilder, *};
use std::path::PathBuf;

/// A link to a file, opened in its own app whatever Quiet could show of it (`Workspace::open_relative_from`).
pub(crate) const FILE: &str = "quiet-file:";

/// How high a file's card is.
pub(super) const CHIP_H: f32 = 36.;

/// What is put in a page: a file, or a picture with no name.
pub(super) enum Given { File(PathBuf), Picture(Vec<u8>, &'static str) }

/// The files a name in the page may mean, as last looked: how many, and the one's size.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Meant { n: usize, size: Option<u64> }

#[derive(Default)]
pub(super) struct AttachUi {
    /// The page `on` was asked for, and whether it is in a vault.
    of: Option<(String, bool)>,
    /// By name in `![[…]]`, as of this state of the library (`SharedStore::moved`).
    meant: std::cell::RefCell<std::collections::HashMap<String, Meant>>,
    seen: std::cell::Cell<Option<(u64, u64)>>,
}

fn store(cx: &App) -> Option<crate::shared_store::SharedStore> { cx.try_global::<crate::shared_store::SharedStore>().cloned() }

impl Editor {
    /// Each frame: whether this is a page of a vault (asked once for each page), and what its files are looked at again
    /// for when the library moved.
    pub(super) fn sync_attach(&mut self, cx: &App) {
        let Some(s) = store(cx) else { return };
        if self.attach.of.as_ref().is_none_or(|o| o.0 != self.doc_id) {
            let on = self.markdown && match &self.draft { Some(_) => true, None => !self.doc_id.is_empty() && s.with(Some(&self.doc_id), |s| Ok(s.in_vault(&self.doc_id))).unwrap_or(false) };
            self.attach.of = Some((self.doc_id.clone(), on));
        }
        if !self.in_vault() { return }
        let now = Some(if self.doc_id.is_empty() { (0, 0) } else { s.moved(&self.doc_id) });
        if self.attach.seen.replace(now) != now { self.attach.meant.borrow_mut().clear(); }
    }

    /// A Markdown page of an Obsidian vault, or one about to be.
    pub(super) fn in_vault(&self) -> bool { self.attach.of.as_ref().is_some_and(|o| o.1) }

    /// Where files put in this page go; None: not a vault's page, whose files are as ever.
    pub(super) fn attachments(&self, cx: &App) -> Option<Attachments> {
        if !self.markdown { return None }
        match &self.draft {
            Some(d) => Some(Attachments::of(&VaultProfile::find(d.path.parent()?)?, &d.path)),
            None => store(cx)?.with(Some(&self.doc_id), |s| Ok(s.attachments(&self.doc_id))).ok().flatten(),
        }
    }

    /// `given` put in the page at `target`, or at the caret: copied on another thread, then linked, one undo step.
    pub(super) fn attach(&mut self, to: Attachments, given: Vec<Given>, target: Option<(BlockId, DropPlace)>, window: &mut Window, cx: &mut Context<Self>) {
        // (nothing is copied for a page that takes no link)
        if self.read_only || self.locked { return self.read_only_toast(cx) }
        if given.is_empty() { return }
        let now = crate::time::now();
        let task = cx.background_executor().spawn(async move {
            let (mut files, mut failed) = (vec![], None);
            for g in given {
                match match &g { Given::File(p) => to.take(p), Given::Picture(bytes, ext) => to.picture(bytes, ext, now) } {
                    Ok(f) => files.push(f),
                    Err(e) => { failed.get_or_insert(format!("{e:#}")); }
                }
            }
            (to.blocks(&files), failed)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (blocks, failed) = task.await;
            let _ = this.update_in(cx, |e, window, cx| {
                if let Some(why) = failed { e.toast_with(crate::design::Toast::new(crate::editor_ui::ToastKind::Error, tr("有文件没能放进仓库", "A file could not be put in the vault")).description(crate::l10n::diagnostic(&why)), cx); }
                if blocks.is_empty() { return }
                e.attach.meant.borrow_mut().clear();
                e.put_files(blocks, target, window, cx);
            });
        }).detach();
    }

    /// The links made, in the page: at `target`, else at the caret. Under a list item they are the item's; in a
    /// table's cell, words.
    fn put_files(&mut self, blocks: Vec<Block>, target: Option<(BlockId, DropPlace)>, window: &mut Window, cx: &mut Context<Self>) {
        let c = &mut self.core;
        c.begin_group();
        c.clear_block_sel();
        c.cell_sel = None;
        let item = |c: &super::core::Core, id: BlockId| c.kind_of(id).is_some_and(BlockKind::is_list);
        let target = target.filter(|(t, _)| c.block(*t).is_some());
        // (an empty line dropped on is where they go, not one more above them)
        let blank = |c: &super::core::Core, id: BlockId| c.block(id).is_some_and(|b| b.kind == BlockKind::Text && b.text.is_empty() && b.children.is_empty()) && c.cell_of(id).is_none();
        let target = target.filter(|(t, _)| { let on = blank(c, *t); if on { c.sel = Selection::caret(Pos::new(*t, 0)); } !on });
        let head = c.sel.head.block;
        let caret_item = target.is_none() && item(c, head);
        let at = match target {
            // (a line dropped on: what is dropped after an item goes under it)
            Some((t, DropPlace::After)) if item(c, t) => Some((t, DropPlace::FirstChild)),
            Some(t) => Some(t),
            None if head == TITLE => c.doc.blocks.first().map(|b| (b.id, DropPlace::Before)),
            None if caret_item => Some((head, DropPlace::FirstChild)),
            None => None,
        };
        if at.is_none() && c.cell_of(head).is_some() {
            let words: Vec<String> = blocks.iter().map(|b| if b.kind == BlockKind::Text || b.file_embed().is_some() { b.text.plain_text() } else { picture_words(b) }).collect();
            c.paste_text(&words.join(" "));
        } else {
            let last = match at {
                Some((t, place)) => { let last = blocks.last().map(|b| b.id); c.insert_blocks_at(blocks, t, place); last }
                None => { c.paste_blocks(blocks); Some(c.sel.head.block) }
            };
            // The caret goes on after them: on a line of its own at the page's end, never one more in its middle.
            if let Some(last) = last.filter(|_| !caret_item) && c.block(last).is_some() {
                let end = c.doc.blocks.last().is_some_and(|b| b.id == last);
                let to = if end { c.ensure_paragraph_after(last) } else { last };
                c.sel = Selection::caret(Pos::new(to, c.text_of(to).filter(|_| to != last || c.kind_of(to) == Some(&BlockKind::Text)).map_or(0, |t| t.text.len())));
            }
        }
        c.fix_selection();
        c.end_group();
        window.focus(&self.focus, cx);
        self.changed(window, cx);
    }

    /// What `name` in the page may mean.
    fn file_meant(&self, name: &str, cx: &App) -> Meant {
        if let Some(m) = self.attach.meant.borrow().get(name) { return *m }
        let all = store(cx).filter(|_| !self.doc_id.is_empty()).and_then(|s| s.with(Some(&self.doc_id), |s| Ok(s.files_meant(&self.doc_id, name))).ok());
        // (a draft's page isn't there to ask from)
        let Some(all) = all else { return Meant { n: 1, size: None } };
        let m = Meant { n: all.len(), size: if let [one] = &all[..] { fdl_core::vfs::metadata(one).ok().map(|m| m.len()) } else { None } };
        self.attach.meant.borrow_mut().insert(name.to_string(), m);
        m
    }

    /// The `![[file]]` among a line's words at window point `p`: the file's name.
    pub(super) fn file_under(&self, p: Point<Pixels>) -> Option<String> {
        if !self.in_vault() { return None }
        let cache = self.cache.borrow();
        cache.iter().filter(|(id, l)| **id != TITLE && l.bounds.contains(&p)).find_map(|(id, l)| {
            if self.core.is_code(*id) { return None }
            let t = self.core.text_of(*id)?;
            fdl_core::props::file_spans(&t.text).into_iter().find(|(r, _)| !t.spans().any(|(s, m)| s.start < r.end && r.start < s.end && (m.code || m.link.is_some())) && l.rects_for(r.clone()).iter().any(|b| b.contains(&p))).map(|(_, n)| n.to_string())
        })
    }
}

/// A picture as the words that show it, where no picture fits.
fn picture_words(b: &Block) -> String {
    match &b.kind { BlockKind::Image { src, .. } => format!("![[{}]]", std::path::Path::new(src).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()), _ => String::new() }
}

impl R<'_> {
    /// `![[file.docx]]`: its kind, its name, its size; missing, or several of its name, said there. A click opens it.
    pub(super) fn file_chip(&self, b: &Block, name: &str, env: Env, cx: &mut Context<Editor>) -> AnyElement {
        let (ed, id) = (self.ed, b.id);
        let selected = !self.ghost && (self.selected.contains(&id) || ed.core.sel.is_collapsed() && ed.core.sel.head.block == id && self.focused && !ed.core.in_block_mode());
        let Meant { n, size } = ed.file_meant(name, cx);
        let said = b.text.text.trim().trim_end_matches("]]").split_once('|').map(|x| x.1.trim().to_string()).filter(|s| !s.is_empty() && !s.chars().all(|c| c.is_ascii_digit() || c == 'x'));
        let label = said.unwrap_or_else(|| name.rsplit('/').next().unwrap_or(name).to_string());
        let (beside, tone) = match (n, size) {
            (0, _) => (Some(tr("找不到文件", "Missing file").to_string()), color::destructive()),
            (1, s) => (s.map(format_size), color::muted_foreground()),
            _ => (Some(crate::localized_format!("{n} 个文件叫这个名字", "{n} files have this name")), color::warning_foreground()),
        };
        let width = if env.width > 0. { env.width } else { ed.content_width() };
        let url = format!("{FILE}{name}");
        let group: SharedString = format!("file-chip-{}", id.0).into();
        let tip = match n { 0 => tr("仓库里没有这个文件", "There is no such file in the vault"), 1 => tr("用默认应用打开", "Open in its own app"), _ => tr("选择要打开的文件", "Choose a file to open") };
        let chip = div().id(("file-chip", id.0 as usize)).group(group).max_w(px(width)).h(px(CHIP_H)).px(px(10.)).flex().items_center().gap(px(8.)).rounded(px(crate::design::geo().button_r))
            .border_1().border_color(if selected { Theme::primary() } else { color::border() }).bg(Theme::bg_body())
            .font_family(crate::theme::ui_family()).text_size(px(text::SM)).line_height(px(text::SM_LINE))
            .child(if n == 0 { crate::ui::icon("file-text", 18., color::muted_foreground()).into_any_element() } else { type_icon(kind_of(name), 20.).into_any_element() })
            .child(div().min_w_0().truncate().text_color(if n == 0 { color::muted_foreground() } else { color::foreground() }).child(ui_text(label)))
            .children(beside.map(|s| div().flex_none().text_size(px(text::XS)).text_color(tone).child(ui_text(s))))
            .when(!self.ghost, |d| d.cursor_control().hover(|s| s.bg(color::muted())).tip_above(tip, None)
                .children(crate::devtools::anchor_probe(format!("file-chip {name}")))
                // A press here is the file's: the caret, and in a card the card, stay as they are.
                .on_mouse_down(MouseButton::Left, cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                    if ev.modifiers.shift { return }
                    cx.stop_propagation();
                    window.prevent_default();
                    // (the caret comes to it where it can be edited, so that ⌫ or an arrow goes on from it)
                    if !e.read_only { e.core.clear_block_sel(); e.core.sel = Selection::caret(Pos::new(id, 0)); window.focus(&e.focus, cx); cx.notify(); }
                }))
                .on_click(cx.listener(move |_, ev: &ClickEvent, _, cx| if !ev.modifiers().shift { cx.emit(EditorEvent::OpenRelative(url.clone(), OpenIn::Here)) })));
        div().w(px(width)).flex().child(chip).into_any_element()
    }
}
