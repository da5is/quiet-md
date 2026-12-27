//! The other files of a folder in an Obsidian vault (docs/design/obsidian-vault.md, 6.3): Word, Excel,
//! PowerPoint, PDF and the like, listed under what the folder's page shows. They are no documents: only
//! their names and sizes are known, search does not have them, and a click opens one in its own app.
//! Renaming and deleting are left to the system's file manager or Obsidian, which its menu leads to.
use super::FolderPage;
use crate::design::{MenuItem, Popover, color, icon};
use crate::l10n::tr;
use crate::rich_text::file_kind::kind_of;
use crate::shared_store::SharedStore;
use fdl_core::library_files::{OtherFile, others_in};
use gpui::{prelude::FluentBuilder, *};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use web_time::Instant;

const ROW: f32 = 32.;
/// Under the pages of a folder that has some, it shows this many files before it scrolls.
const SHOWN: usize = 6;

#[derive(Default)]
pub(crate) struct Files { of: Option<Listing>, /// folders whose list was opened or folded by hand
    folded: std::collections::HashMap<PathBuf, bool>, menu: Option<(PathBuf, Point<Pixels>)>, scroll: UniformListScrollHandle }
struct Listing { dir: PathBuf, files: Rc<Vec<OtherFile>>, checked: Instant, generation: u64, reading: bool }

/// Opens the file with the system's app for it; shows it in its folder when opening it would run something.
fn open(p: &Path, cx: &mut App) {
    if crate::devtools::scripted() { return eprintln!("open outside: {}", p.display()) }
    if crate::local_files::runs_program(p) { cx.reveal_path(p) } else { cx.open_with_system(p) }
}

impl FolderPage {
    /// The other files of folder page `folder`, read on another thread; read again when the library was
    /// listed anew, and now and then.
    fn others(&self, folder: &str, store: &SharedStore, cx: &mut Context<Self>) -> Option<(PathBuf, Rc<Vec<OtherFile>>)> {
        if cfg!(target_family = "wasm") { return None }
        let dir = Self::picture_dir(store, folder)?;
        let generation = store.listing();
        let mut f = self.files.borrow_mut();
        let known = f.of.as_ref().filter(|l| l.dir == dir);
        if known.is_none_or(|l| !l.reading && (l.generation != generation || l.checked.elapsed().as_secs() >= 5)) {
            let files = known.map(|l| l.files.clone()).unwrap_or_default();
            f.of = Some(Listing { dir: dir.clone(), files, checked: Instant::now(), generation, reading: true });
            let at = dir.clone();
            let read = cx.background_executor().spawn(async move { if fdl_core::library_paths::vault_of(&at).is_some() { others_in(&at) } else { vec![] } });
            let at = dir.clone();
            cx.spawn(async move |this, cx| {
                let files = read.await;
                let _ = this.update(cx, |p, cx| {
                    let mut f = p.files.borrow_mut();
                    let Some(l) = f.of.as_mut().filter(|l| l.dir == at) else { return };
                    l.reading = false;
                    if *l.files != files { l.files = Rc::new(files); drop(f); cx.notify(); }
                });
            }).detach();
        }
        let l = f.of.as_ref()?;
        (!l.files.is_empty()).then(|| (dir, l.files.clone()))
    }

    /// The files under folder page `folder`; none where it has none. `alone`: the folder shows no pages,
    /// so they are open and take the page.
    pub(crate) fn other_files(&self, folder: &str, alone: bool, store: &SharedStore, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (dir, files) = self.others(folder, store, cx)?;
        let (open_now, scroll, menu) = { let f = self.files.borrow(); (f.folded.get(&dir).map_or(alone, |folded| !folded), f.scroll.clone(), f.menu.clone()) };
        let n = files.len();
        let fold = cx.listener(move |p, _, _, cx| { p.files.borrow_mut().folded.insert(dir.clone(), open_now); cx.notify(); });
        let head = crate::design::focus::focusable(div().id("folder-files").h(px(40.)).px(px(24.)).flex().flex_none().items_center().gap(px(6.)).cursor_pointer()
            .text_size(px(12.)).text_color(color::muted_foreground()).hover(|s| s.text_color(color::foreground()))
            .child(icon(if open_now { "chevron-down" } else { "chevron-right" }, 12., color::muted_foreground()))
            .child(crate::localized_count!(n as u64, "{} 个其他文件", "{} other file", "{} other files", n)), 8.).on_click(fold);
        let rows = open_now.then(|| {
            let files = files.clone();
            let list = uniform_list("folder-file-rows", n, cx.processor(move |_, range: std::ops::Range<usize>, _, cx| range.map(|i| {
                let f = &files[i];
                let (path, held) = (f.path.clone(), f.path.clone());
                div().w_full().px(px(16.)).child(div().id(("folder-file", i)).w_full().max_w(px(760.)).h(px(ROW)).px(px(8.)).flex().items_center().gap(px(10.)).rounded(px(8.)).hover(|s| s.bg(color::accent_hover()))
                    .on_click(move |_, _, cx| open(&path, cx))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |p, ev: &MouseDownEvent, _, cx| { cx.stop_propagation(); p.files.borrow_mut().menu = Some((held.clone(), ev.position)); cx.notify(); }))
                    .child(crate::editor::type_icon(kind_of(&f.name), 18.))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).text_color(color::foreground()).child(crate::ui::ui_text(f.name.clone())))
                    .child(div().flex_none().text_size(px(12.)).text_color(color::muted_foreground()).child(crate::editor::format_size(f.size))))
                    .into_any_element()
            }).collect::<Vec<_>>())).track_scroll(&scroll);
            if alone { list.flex_1().min_h_0().pb(px(12.)).into_any_element() } else { list.h(px(n.min(SHOWN) as f32 * ROW)).mb(px(12.)).into_any_element() }
        });
        let menu = menu.map(|(path, at)| {
            let shut = cx.listener(|p, _: &MouseDownEvent, _, cx| { p.files.borrow_mut().menu = None; cx.notify(); });
            let page = cx.entity().downgrade();
            let done = |f: fn(&Path, &mut App)| { let (path, page) = (path.clone(), page.clone()); move |_: &ClickEvent, _: &mut Window, cx: &mut App| { let _ = page.update(cx, |p, cx| { p.files.borrow_mut().menu = None; cx.notify(); }); f(&path, cx); } };
            let menu = Popover::new("folder-file-menu").menu().w(px(crate::design::menu_w::SM)).on_mouse_down_out(shut)
                .child(MenuItem::new("ff-open").icon("share").label(tr("用默认应用打开", "Open in default app")).on_click(done(open)))
                .when(crate::local_files::can_reveal(), |m| m.child(MenuItem::new("ff-show").icon("folder-open").label(crate::local_files::show_in_files())
                    .on_click(done(|p, cx| if crate::devtools::scripted() { eprintln!("show: {}", p.display()) } else { cx.reveal_path(p) }))));
            deferred(anchored().position(crate::design::menu::at_pointer(at)).snap_to_window_with_margin(crate::design::menu::margin()).child(menu)).with_priority(crate::design::layer::MENU)
        });
        Some(div().flex().flex_col().when(alone, |d| d.flex_1().min_h_0()).when(!alone, |d| d.flex_none().border_t_1().border_color(color::border()))
            .child(head).children(rows).children(menu).into_any_element())
    }
}
