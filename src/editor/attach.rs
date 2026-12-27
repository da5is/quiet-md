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
use crate::rich_text::text::Tone;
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

/// What is under a page that takes files: a card by its key, a day by its page.
enum Under { Card(u64), Day(String) }
/// Where in it they go: beside a block, or at either end.
#[derive(Clone, Debug)]
pub(super) enum Spot { At(Vec<super::core::Seg>, DropPlace), Start, End }

#[derive(Default)]
pub(super) struct AttachUi {
    /// The page `on` was asked for, and whether it is in a vault.
    of: Option<(String, bool)>,
    /// The vault has Obsidian's outline, or its properties, turned off: not shown here either.
    outline_off: bool,
    props_off: bool,
    /// By name in `![[…]]`, as of this state of the library (`SharedStore::moved`).
    meant: std::cell::RefCell<std::collections::HashMap<String, Meant>>,
    seen: std::cell::Cell<Option<(u64, u64)>>,
    /// The words its Markdown marks (`==…==`, `%%…%%`, `^id`), as of this state of the page.
    tones: std::cell::RefCell<Option<(u64, Tones)>>,
}
type Tones = std::collections::HashMap<BlockId, std::rc::Rc<[(std::ops::Range<usize>, Tone)]>>;

fn store(cx: &App) -> Option<crate::shared_store::SharedStore> { cx.try_global::<crate::shared_store::SharedStore>().cloned() }

impl Editor {
    /// Each frame: whether this is a page of a vault (asked once for each page), and what its files are looked at again
    /// for when the library moved.
    pub(super) fn sync_attach(&mut self, cx: &App) {
        let Some(s) = store(cx) else { return };
        if self.attach.of.as_ref().is_none_or(|o| o.0 != self.doc_id) {
            let on = self.markdown && match &self.draft { Some(_) => true, None => !self.doc_id.is_empty() && s.with(Some(&self.doc_id), |s| Ok(s.in_vault(&self.doc_id))).unwrap_or(false) };
            // (asked of the vault's settings once a page, as whether it is in one)
            let v = if on { match &self.draft { Some(d) => d.path.parent().and_then(VaultProfile::find), None => s.with(Some(&self.doc_id), |s| Ok(s.vault(Some(&self.doc_id)))).ok().flatten() } } else { None };
            (self.attach.outline_off, self.attach.props_off) = v.map_or((false, false), |v| (!v.outline, !v.properties));
            self.attach.of = Some((self.doc_id.clone(), on));
        }
        if !self.in_vault() { return }
        let now = Some(if self.doc_id.is_empty() { (0, 0) } else { s.moved(&self.doc_id) });
        if self.attach.seen.replace(now) != now { self.attach.meant.borrow_mut().clear(); }
    }

    /// A Markdown page of an Obsidian vault, or one about to be.
    pub(super) fn in_vault(&self) -> bool { self.attach.of.as_ref().is_some_and(|o| o.1) }

    /// How the marked words of block `id` are drawn; only in a vault, where Obsidian shows them so.
    pub(super) fn tones_of(&self, id: BlockId) -> Option<std::rc::Rc<[(std::ops::Range<usize>, Tone)]>> {
        use fdl_core::markdown::marks::{Mark, marks};
        if !self.in_vault() { return None }
        let mut t = self.attach.tones.borrow_mut();
        if t.as_ref().is_none_or(|t| t.0 != self.core.generation) {
            let all = marks(&self.core.doc).into_iter().map(|(id, l)| (id, l.into_iter().map(|(r, m)| (r, if m == Mark::Highlight { Tone::Marked } else { Tone::Faint })).collect())).collect();
            *t = Some((self.core.generation, all));
        }
        t.as_ref()?.1.get(&id).cloned()
    }

    pub(super) fn outline_off(&self) -> bool { self.attach.outline_off }
    pub(super) fn props_off(&self) -> bool { self.attach.props_off }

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
        // (nothing goes beside the item a card is of: under it)
        // (an empty line dropped on is where they go, not one more above them)
        let target = target.map(|(t, place)| if c.scope_item() == Some(t) { (t, DropPlace::FirstChild) } else { (t, place) });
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

    /// Files dragged over point `p`, which is over what is under the page: the section or the day there shows where they
    /// would go, and the one they left no longer does.
    pub(super) fn file_drag_under(&mut self, p: Option<Point<Pixels>>, paths: &[PathBuf], cx: &mut Context<Self>) {
        let over = p.map(|p| (p, self.under_at(p).and_then(|u| self.under_editor(&u))));
        let was = std::mem::replace(&mut self.img.file_under, over.clone()).and_then(|w| w.1);
        let now = over.and_then(|o| o.1);
        if let Some(e) = was.filter(|w| now.as_ref() != Some(w)) { e.update(cx, |e, cx| if e.img.file_drop.take().is_some() { cx.notify() }); }
        if let Some((p, e)) = p.zip(now) { e.update(cx, |e, cx| e.file_drag_over(p, paths, true, cx)); }
    }

    /// Files let go of over what is under the page: into the section or the day there, whether the caret is in it or not, `at` being where
    /// its editor said. Between them nothing is taken, as a topic's own text is empty on purpose.
    pub(super) fn drop_under(&mut self, p: Point<Pixels>, at: Option<(BlockId, DropPlace)>, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let at = |e: &Editor| match at.and_then(|(b, place)| Some((e.core.path(b)?, place))) {
            Some((path, place)) => Spot::At(path, place),
            // (the space around its text)
            None => if p.y < e.content_origin.get().y { Spot::Start } else { Spot::End },
        };
        match self.under_at(p) {
            Some(Under::Card(key)) => self.card_dropped(key, paths, &at, window, cx),
            Some(Under::Day(id)) => self.day_dropped(&id, paths, &at, window, cx),
            None => self.toast_kind(crate::editor_ui::ToastKind::Info, tr("把文件放在正文、某张卡片或某一天上", "Drop files on the page’s text, on a card or on a day"), cx),
        }
    }

    /// What of that is at point `p` and takes files.
    fn under_at(&self, p: Point<Pixels>) -> Option<Under> {
        let own = self.items.len().checked_sub(self.items_topic + self.items_days)?;
        let n = (own..self.items.len()).find(|&ix| self.list.bounds_for_item(ix).is_some_and(|b| b.contains(&p)))? - own;
        if n < self.items_topic { self.card_at_row(n).map(Under::Card) } else { self.day_at_row(n - self.items_topic).map(Under::Day) }
    }
    fn under_editor(&self, u: &Under) -> Option<Entity<Editor>> { match u { Under::Card(k) => self.card_editor(*k), Under::Day(id) => self.day_editor(id) } }

    /// Files put in this section or day at `spot`.
    pub(super) fn take_files(&mut self, paths: &[PathBuf], spot: &Spot, window: &mut Window, cx: &mut Context<Self>) {
        let blocks = &self.core.doc.blocks;
        let target = match spot {
            Spot::At(path, place) => super::core::block_at(blocks, path).map(|b| (b.id, *place)),
            Spot::Start => blocks.first().map(|b| (b.id, DropPlace::Before)),
            Spot::End => blocks.last().map(|b| (b.id, DropPlace::After)),
        };
        self.insert_files(paths, target, None, window, cx);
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

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use crate::shared_store::SharedStore;
    use fdl_core::top_folders::TopFolders;

    /// In a vault's page a highlight, a comment and a block's id are drawn so, the text as it is; elsewhere nothing
    /// is. A link to the id goes to its block. A vault with its outline off shows none.
    #[gpui::test]
    fn marked_words_and_a_blocks_id(cx: &mut gpui::TestAppContext) {
        let text = "# Garden\n\nThe ==north bed== first %%ask%%\n\nLast words ^end\n";
        for vault in [true, false] {
            let dir = fdl_core::vfs::TestDir::new("quiet-marked").canonical();
            if vault { std::fs::create_dir_all(dir.join(".obsidian")).unwrap(); std::fs::write(dir.join(".obsidian/core-plugins.json"), r#"{"outline": false}"#).unwrap(); }
            std::fs::write(dir.join("Garden.md"), text).unwrap();
            let mut tops = TopFolders::transient();
            tops.add(&dir).unwrap();
            let mut store = SharedStore::with_top_folders(tops);
            let id = store.list().iter().find(|e| e.meta.rel == "Garden.md").unwrap().id.clone();
            cx.update(|cx| cx.set_global(store.clone()));
            let (s, i) = (store.clone(), id.clone());
            let (editor, mut cx) = crate::design::kit::test_window(cx, move |window, cx| cx.new(|cx| {
                let mut e = Editor::new(s.load_for_edit(&i, false).unwrap(), 0, None, window, cx);
                (e.markdown, e.core.markdown, e.doc_id) = (true, true, i);
                e
            }));
            cx.update(|window, cx| { window.draw(cx).clear(cx); });
            cx.update(|_, cx| editor.update(cx, |e, cx| {
                let block = |e: &Editor, t: &str| { let mut at = None; e.core.doc.for_each_block(|b| if b.text.text.starts_with(t) { at = Some(b.id) }); at.unwrap() };
                let (bed, last) = (block(e, "The"), block(e, "Last"));
                let tones = |e: &Editor, id| { let t = e.core.text_of(id).unwrap().text.clone(); e.tones_of(id).map(|l| l.iter().map(|(r, k)| (t[r.clone()].to_string(), *k)).collect::<Vec<_>>()).unwrap_or_default() };
                if vault {
                    assert_eq!(tones(e, bed), [("%%ask%%".to_string(), Tone::Faint), ("==north bed==".into(), Tone::Marked), ("==".into(), Tone::Faint), ("==".into(), Tone::Faint)]);
                    assert_eq!(tones(e, last), [(" ^end".to_string(), Tone::Faint)]);
                } else { assert!(tones(e, bed).is_empty() && tones(e, last).is_empty()); }
                assert_eq!((e.outline_off(), e.props_off()), (vault, false));
                e.link_ui.click = Some("#^end".into());
                e.link_release(cx);
                assert_eq!(e.core.sel.head.block, last);
            }));
            assert_eq!(std::fs::read_to_string(dir.join("Garden.md")).unwrap(), text);
        }
    }
}
