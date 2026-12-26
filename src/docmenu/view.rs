//! The header's 「…」 as the feature draws it: the menu off the button with its submenus, a phone's
//! sheet, and 页面设置's width cards. What a row does is the window's: it asks through [`Act`].
use super::{DocSub, Item, MENU_W, PAD, Page, divider, items, menu_item, sub_item, sub_items};
use crate::design::{Pointer, Popover};
use crate::store::PageWidth;
use gpui::{prelude::FluentBuilder, *};
use std::{cell::Cell, rc::Rc};

/// What the open page's 「…」 shows, as the window reads it when drawing.
#[derive(Clone)]
pub(crate) struct Shown {
    pub(crate) id: String,
    /// which list it shows (`items`)
    pub(crate) page: Page,
    pub(crate) title: SharedString,
    pub(crate) pinned: bool,
    pub(crate) width: PageWidth,
    pub(crate) refs_shown: bool,
    pub(crate) reading: bool,
    pub(crate) on_top: bool,
    /// in 专注模式
    pub(crate) focus: bool,
    /// the submenu open
    pub(crate) sub: Option<DocSub>,
    /// where the submenus were painted: a press there leaves the menu open
    pub(crate) sub_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// the 「…」 button as measured; none: not drawn yet
    pub(crate) more: Option<Bounds<Pixels>>,
    /// 新建子文档 (#357): under a document of the library
    pub(crate) takes_children: bool,
    /// an `.html` or a `.base` is read, never written
    pub(crate) read_only_file: bool,
    /// a page of an Obsidian vault (整理这篇笔记)
    pub(crate) vaulted: bool,
    pub(crate) store: crate::shared_store::SharedStore,
    pub(crate) window: AnyWindowHandle,
}

/// What a row asks the window to do; the open page's `id` where it names one.
#[derive(Clone)]
pub(crate) enum Act {
    Close,
    /// open this submenu (none: back to the menu)
    Sub(Option<DocSub>),
    Read(bool), FocusSwitch, Refs(bool), Mark, OnTop(bool), Find, Move(String), Pin(String), Lock(String),
    Child(String), Window(String), Copy(String), Template(String), UploadPictures, CopyMd, CopyPath { id: String, rel: bool },
    Print(String), Pdf(String), ExportMd(String), BoardFiles(bool), IndentAll, Lint, Info, PageComment,
    Comments, Delete(String), Shortcuts, Settings, Width(PageWidth),
}
pub(crate) type OnAct = Rc<dyn Fn(Act, &mut Window, &mut App)>;

fn ask(to: &OnAct, a: Act) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let to = to.clone();
    move |_, window, cx| to(a.clone(), window, cx)
}

/// The header's 「…」 for the open page as `m` describes it: the menu off the button and its
/// submenus. A phone's is a sheet (`sheet`).
pub(crate) fn menu(m: &Shown, to: &OnAct) -> Vec<AnyElement> {
    let Shown { id, page, pinned, width, refs_shown, reading, on_top, focus, sub, .. } = m.clone();
    let (id, page, pinned, width, refs_shown, reading, on_top, focus, sub) = (id.clone(), page, pinned, width, refs_shown, reading, on_top, focus, sub);
    let typewriter = crate::prefs::typewriter();
    let hover_sub = |s: Option<DocSub>| {
        let to = to.clone();
        crate::design::sub_hover(move |hovered: &bool, window, cx| if *hovered && sub != s { to(Act::Sub(s), window, cx) })
    };
    let sub_bounds = m.sub_bounds.clone();
    let child = matches!(page, Page::Doc | Page::Board) && !cfg!(mobile) && m.takes_children;
    let read_only_file = m.read_only_file;
    let list: Vec<Item> = items(page, child).into_iter().filter(|i| !(read_only_file && matches!(page, Page::Doc) && matches!(i, Item::View)) && !((read_only_file || reading) && matches!(i, Item::UploadPictures)) && !(matches!(i, Item::Lint) && (!m.vaulted || read_only_file || reading))).collect();
    // → opens a row's submenu from the keyboard, as the pointer resting on it does
    let open_sub = |s: DocSub| { let to = to.clone(); move |window: &mut Window, cx: &mut App| to(Act::Sub(Some(s)), window, cx) };
    let mut menu = Popover::new("doc-menu")
        .menu()
        .keyboard({ let to = to.clone(); move |window, cx| to(Act::Close, window, cx) })
        .w(px(MENU_W))
        .on_mouse_down_out({ let to = to.clone(); move |ev: &MouseDownEvent, window, cx| {
            if sub_bounds.get().is_none_or(|b| !b.contains(&ev.position)) {
                to(Act::Close, window, cx);
            }
        } });
    let paragraph = crate::prefs::paragraph_focus();
    // A row, in the menu or in one of its submenus; `stay`: the submenu its pointer keeps open
    // (none in the menu itself).
    let make = |item: Item, stay: Option<DocSub>| -> AnyElement {
        let (pin_id, mv_id, del_id, dup_id, print_id, child_id, window_id) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
        let tpl_id = dup_id.clone();
        // a row that opens a submenu: lit while it is open, levelled with by its submenu (`record_row`)
        let opener = |key: &'static str, glyph: &'static str, label: &'static str, s: DocSub| {
            let open = sub == Some(s);
            menu_item(key, glyph, label, true, open).child(crate::design::record_row(key)).opens(open_sub(s)).on_hover(hover_sub(Some(s))).into_any_element()
        };
        let k = crate::shortcuts::hint;
        match item {
            Item::Rule => divider().into_any_element(),
            Item::Setup => opener("dm-width", "page-width", crate::l10n::tr("页面设置", "Page Setup"), DocSub::Width),
            Item::View => opener("dm-view", "eye", crate::l10n::tr("视图", "View"), DocSub::View),
            Item::CopyMenu => opener("dm-copy-menu", "copy", crate::l10n::text("复制"), DocSub::Copy),
            Item::Export => opener("dm-export", "export", crate::l10n::tr("导出", "Export"), DocSub::Export),
            // switch rows keep the menu open (`MenuItem::switch`): the click flips, nothing else
            Item::Read => menu_item("dm-read", "eye-open", crate::l10n::text("阅读模式"), false, false)
                .switch(reading)
                .shortcut(k("workspace::ReadMode", "⌃ + ⌥ + V"))
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::Read(!reading))).into_any_element(),
            Item::Typewriter => menu_item("dm-typewriter", crate::typewriter::ICON, crate::l10n::tr("打字机模式", "Typewriter Mode"), false, false)
                .switch(typewriter)
                .shortcut(k("workspace::ToggleTypewriter", if cfg!(target_os = "macos") { "⌘ + Control + T" } else { "Alt + Shift + T" }))
                .on_hover(hover_sub(stay))
                .on_click(move |_, window, cx| crate::typewriter::set(!typewriter, false, window, cx)).into_any_element(),
            // 段落聚焦: its own switch, in 专注模式 or out of it (typewriter.rs)
            Item::Paragraph => menu_item("dm-paragraph-focus", "pen-line", crate::l10n::tr("段落聚焦", "Paragraph Focus"), false, false)
                .switch(paragraph)
                .shortcut(k("workspace::ToggleParagraphFocus", "⌘ + ⇧ + F"))
                .on_hover(hover_sub(stay))
                .on_click(move |_, window, cx| crate::typewriter::set_paragraph_focus(!paragraph, false, window, cx)).into_any_element(),
            Item::FocusToggle => menu_item("dm-focus-toggle", crate::focus::ICON, if focus { crate::l10n::tr("退出专注模式", "Exit Focus Mode") } else { crate::l10n::tr("进入专注模式", "Enter Focus Mode") }, false, false)
                .shortcut(crate::focus::hint())
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::FocusSwitch)).into_any_element(),
            Item::Refs => menu_item("dm-refs", "list", crate::l10n::text("显示引用列表"), false, false)
                .switch(refs_shown)
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::Refs(!refs_shown))).into_any_element(),
            // 阅读位置标记 (#710): the page's own button goes back (`editor::place`)
            Item::Mark => menu_item("dm-mark", "pin", crate::l10n::tr("标记阅读位置", "Mark Place"), false, false)
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::Mark)).into_any_element(),
            Item::OnTop => menu_item("dm-on-top", crate::on_top::ICON, crate::l10n::tr("窗口保持在最前", "Keep Window on Top"), false, false)
                .switch(on_top)
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::OnTop(!on_top))).into_any_element(),
            Item::Find => menu_item("dm-find", "text-search", crate::l10n::text("查找和替换"), false, false)
                .shortcut(k("workspace::FindInDoc", "⌘ + F"))
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::Find)).into_any_element(),
            Item::Move => menu_item("dm-move", "folder-input", crate::l10n::text("移动到"), false, false)
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::Move(mv_id))).into_any_element(),
            Item::Pin => menu_item("dm-pin", if pinned { "pin-off" } else { "pin" }, if pinned { crate::l10n::text("从“置顶”移除") } else { crate::l10n::text("添加到“置顶”") }, false, false)
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::Pin(pin_id))).into_any_element(),
            // 锁定 / 解锁 (lock_ui.rs)
            Item::Lock => crate::lock_ui::lock_row("dm-lock", &id, &m.store, m.window).on_hover(hover_sub(stay)).into_any_element(),
            Item::Child => menu_item("dm-child", "plus", crate::l10n::tr("新建子文档", "New child page"), false, false)
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::Child(child_id))).into_any_element(),
            // as the sidebar row's: from a main window a window of its own, sized and with the sidebar as
            // this one; from a document's own window, the window showing it comes forward (`show_document`)
            Item::Window => menu_item("dm-window", "copy", crate::l10n::text("在新窗口中打开"), false, false)
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::Window(window_id))).into_any_element(),
            Item::Copy => menu_item("dm-copy", "copy", crate::l10n::text("创建副本"), false, false)
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::Copy(dup_id))).into_any_element(),
            // 存为模板 (#603): a copy in the top-level folder's templates folder, for 新建 › 从模板新建
            Item::Template => menu_item("dm-template", "template", crate::l10n::tr("存为模板", "Save as Template"), false, false)
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::Template(tpl_id))).into_any_element(),
            Item::UploadPictures => menu_item("dm-picgo", "export", crate::l10n::tr("上传本文全部本地图片", "Upload All Local Images"), false, false)
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::UploadPictures)).into_any_element(),
            Item::CopyMd => menu_item("dm-copy-md", "doc-md", crate::l10n::text("复制为 Markdown"), false, false)
                .shortcut(k("editor::CopyMarkdown", "⌘ + ⇧ + C"))
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::CopyMd)).into_any_element(),
            // 复制路径 / 复制相对路径 (#549), as the sidebar row's: the file, for an AI tool to open
            Item::CopyPath | Item::CopyRel => {
                let rel = item == Item::CopyRel;
                let (key, label, action, keys) = if rel { ("dm-copy-rel", crate::l10n::tr("复制相对路径", "Copy Relative Path"), "workspace::CopyRelativePath", "⌘ + ⌥ + ⇧ + R") } else { ("dm-copy-path", crate::l10n::tr("复制路径", "Copy Path"), "workspace::CopyPath", "⌘ + ⌥ + ⇧ + C") };
                menu_item(key, "copy", label, false, false)
                    .shortcut(k(action, keys))
                    .on_hover(hover_sub(stay))
                    .on_click(ask(to, Act::CopyPath { id: print_id, rel })).into_any_element()
            }
            Item::Print => menu_item("dm-print", "printer", crate::l10n::text("打印"), false, false)
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::Print(print_id))).into_any_element(),
            Item::Lint => menu_item("dm-lint", "text-search", crate::l10n::tr("整理这篇笔记", "Lint This Note"), false, false)
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::Lint)).into_any_element(),
            Item::IndentAll => menu_item("dm-indent-all", "indent-increase", crate::l10n::text("全文首行缩进"), false, false)
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::IndentAll)).into_any_element(),
            Item::Info => menu_item("dm-info", "info", crate::l10n::text("文档信息"), false, false)
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::Info)).into_any_element(),
            // 全文评论: a comment on the whole page, in the box at its end (the top bar has no 评论: the
            // floating tab shows only on a page with comments, 飞书's)
            Item::PageComment => menu_item("dm-page-comment", "comment", crate::l10n::tr("全文评论", "Comment on page"), false, false)
                .children(crate::devtools::anchor_probe("dm-page-comment"))
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::PageComment)).into_any_element(),
            // 历史评论 (飞书's): the page's solved comments
            Item::Comments => menu_item("dm-comments", "comment", crate::l10n::tr("历史评论", "Comment history"), false, false)
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::Comments)).into_any_element(),
            Item::Delete => menu_item("dm-delete", "bin", crate::l10n::text("删除"), false, false)
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::Delete(del_id))).into_any_element(),
            // in no other menu (the menu bar has none): here, with its key
            Item::Shortcuts => menu_item("dm-shortcuts", "keyboard", crate::l10n::text("快捷键"), false, false)
                .shortcut(k("workspace::ToggleShortcuts", "⌘ + /"))
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::Shortcuts)).into_any_element(),
            Item::Settings => menu_item("dm-settings", "settings-gear", crate::l10n::text("设置"), false, false)
                .shortcut(k("workspace::OpenSettings", "⌘ + ,"))
                .on_hover(hover_sub(stay))
                .on_click(ask(to, Act::Settings)).into_any_element(),
        }
    };
    for item in &list { menu = menu.child(make(*item, None)); }
    // hung from the measured button; not yet measured: not drawn yet
    let Some(b) = m.more else { return vec![] };
    let (at, _) = crate::design::hang(b, crate::design::Align::End, None);
    let (right, menu_top) = (at.x, at.y);
    let mut out = vec![
        deferred(anchored().anchor(Anchor::TopRight).position(point(right, menu_top)).child(menu.fit(crate::design::room(point(right, menu_top), Anchor::TopRight))))
            .with_priority(crate::design::layer::MENU)
            .into_any_element(),
    ];
    // Submenus open to the left, 4px from their row's menu, level with their row; on the right when
    // the left has no room (`design::beside`). The outside press leaves the menu open on any of them.
    let record = m.sub_bounds.clone();
    record.set(None);
    let recorder = move || {
        let record = record.clone();
        canvas(move |b, _, _| record.set(Some(record.get().map_or(b, |r| r.union(&b)))), |_, _, _, _| {}).absolute().inset_0()
    };
    // Esc or ← in a submenu shuts it, back to the menu it came from
    let shut_to = |back: Option<DocSub>| { let to = to.clone(); move |window: &mut Window, cx: &mut App| to(Act::Sub(back), window, cx) };
    // `w`: one of the menu widths, wide enough for a label beside its keys and its switch
    let sub_menu = |key: &'static str, rows: Vec<Item>, stay: DocSub, back: Option<DocSub>, w: f32| {
        rows.into_iter().fold(Popover::new(key).menu().submenu().keyboard(shut_to(back)).w(px(w)).child(recorder()), |m, i| m.child(make(i, Some(stay)))).into_any_element()
    };
    let lists = sub_items(page);
    // a submenu beside its row as last painted (shadcn's `DropdownMenuSubContent`): off the row's
    // edge, its top `SUB_RISE` above the row's
    let beside_row = |key: &'static str, el: AnyElement| crate::design::painted_row(key)
        .map(|row| deferred(crate::design::beside_row(row, true).child(el)).with_priority(crate::design::layer::MENU).into_any_element());
    let view = || sub_menu("dm-view-menu", lists.view.clone(), DocSub::View, None, crate::design::menu_w::LG);
    let subs: Vec<(&'static str, AnyElement)> = match sub {
        Some(DocSub::View) => vec![("dm-view", view())],
        Some(DocSub::Copy) => vec![("dm-copy-menu", sub_menu("dm-copy-sub", lists.copy.clone(), DocSub::Copy, None, crate::design::menu_w::LG))],
        Some(DocSub::Export) => {
            let (pdf, md) = (id.clone(), id.clone());
            let mut m = Popover::new("dm-export-menu").menu().submenu().keyboard(shut_to(None)).w(px(crate::design::menu_w::SM)).child(recorder())
                .when(crate::printing::SUPPORTED, |d| d.child(sub_item("dm-pdf", "PDF").on_click(ask(to, Act::Pdf(pdf)))))
                // a board file has no Markdown; a board (open or a file) has its picture and its `.excalidraw`
                .when(page != Page::BoardFile, |d| d.child(sub_item("dm-md", "Markdown").on_click(ask(to, Act::ExportMd(md)))))
                .when(matches!(page, Page::Board | Page::BoardFile), |d| d
                    .child(sub_item("dm-board-image", "PNG / SVG…").on_click(ask(to, Act::BoardFiles(false))))
                    .child(sub_item("dm-board-scene", "Excalidraw").on_click(ask(to, Act::BoardFiles(true)))));
            if crate::printing::SUPPORTED { m = m.child(divider()).child(make(Item::Print, Some(DocSub::Export))); }
            vec![("dm-export", m.into_any_element())]
        }
        Some(DocSub::Width) | None => vec![],
    };
    out.extend(subs.into_iter().filter_map(|(key, el)| beside_row(key, el)));
    if sub == Some(DocSub::Width) {
        let indent = (page == Page::Doc).then(|| make(Item::IndentAll, Some(DocSub::Width)));
        let panel = width_panel(width, indent, to).submenu().keyboard(shut_to(None)).child(recorder()).into_any_element();
        out.extend(beside_row("dm-width", panel));
    }
    out
}

/// A phone's "…", the body of the sheet the window puts it in (`settings::phone_sheet`): as iOS presents more actions, a sheet up from the
/// bottom edge (it scrolls on a short screen) instead of a tall menu off
/// the button. The everyday four (置顶, 收藏, 查找, 移动到) are tiles on top,
/// the rest grouped rows, 删除 red and last; 页宽设置 (a phone's page is
/// its width), 打印 and 快捷键 (no keyboard) aren't offered.
pub(crate) fn sheet(m: &Shown, to: &OnAct) -> AnyElement {
    let (id, pinned, refs_shown, reading) = (m.id.as_str(), m.pinned, m.refs_shown, m.reading);
    let (board, board_file) = (m.page != Page::Doc, matches!(m.page, Page::BoardFile | Page::Table));
    // first shut, then `a` (the sheet goes as it acts)
    let shut = |a: Act| { let to = to.clone(); move |_: &ClickEvent, window: &mut Window, cx: &mut App| { to(Act::Close, window, cx); to(a.clone(), window, cx) } };
    use crate::design::{color, icon, R};
    let t = crate::l10n::text;
    let tile = |tid: &'static str, glyph: &'static str, label: SharedString, on: bool| {
        div().id(tid).flex_1().min_w_0().h(px(72.)).flex().flex_col().items_center().justify_center().gap(px(6.))
            .rounded(px(R)).bg(color::muted()).cursor_pointer().active(|s| s.bg(color::accent()))
            .child(icon(glyph, 22., if on { color::primary() } else { color::foreground() }))
            .child(div().max_w_full().px(px(4.)).truncate().text_size(px(13.)).text_color(color::foreground()).child(label))
    };
    let row = |rid: &'static str, glyph: &'static str, label: SharedString, danger: bool| {
        let fg = if danger { color::destructive() } else { color::foreground() };
        div().id(rid).h(px(48.)).px(px(16.)).flex().items_center().gap(px(12.)).cursor_pointer().active(|s| s.bg(color::accent()))
            .child(icon(glyph, 22., fg))
            .child(div().flex_1().min_w_0().truncate().text_size(px(17.)).text_color(fg).child(label))
    };
    let card = |rows: Vec<AnyElement>| {
        let n = rows.len();
        div().w_full().flex_none().flex().flex_col().rounded(px(R)).overflow_hidden().bg(color::muted())
            .children(rows.into_iter().enumerate().flat_map(move |(i, r)| {
                let sep = (i + 1 < n).then(|| div().ml(px(50.)).h(px(0.5)).bg(color::border()).into_any_element());
                std::iter::once(r).chain(sep)
            }))
            .into_any_element()
    };
    let (pin_id, mv_id, del_id, dup_id, child_id, md_id) = (id.to_string(), id.to_string(), id.to_string(), id.to_string(), id.to_string(), id.to_string());
    let mut tiles = vec![
        tile("ds-pin", if pinned { "pin-off" } else { "pin" }, if pinned { t("从“置顶”移除") } else { crate::l10n::tr("置顶", "Pin") }.into(), pinned)
            .on_click(ask(to, Act::Pin(pin_id))).into_any_element(),
    ];
    // 锁定 / 解锁 (lock_ui.rs); locked through its folder: says so, and unlocks that
    let (lock_id, locked) = (id.to_string(), m.store.lock_of(id));
    tiles.push(tile("ds-lock", "lock", if locked.is_some() { crate::l10n::tr("解锁", "Unlock") } else { crate::l10n::tr("锁定", "Lock") }.into(), locked.is_some())
        .on_click(ask(to, Act::Lock(lock_id))).into_any_element());
    if !board { tiles.push(tile("ds-find", "text-search", crate::l10n::tr("查找", "Find").into(), false)
        .on_click(ask(to, Act::Find)).into_any_element()); }
    tiles.push(tile("ds-move", "folder-input", t("移动到").into(), false)
        .on_click(ask(to, Act::Move(mv_id))).into_any_element());
    let mut make = vec![];
    // 新建子文档 is the desktop's (child pages kept low-key, for Feishu's documents)
    if !board_file && !cfg!(mobile) && m.takes_children {
        make.push(row("ds-child", "plus", crate::l10n::tr("新建子文档", "New child page").into(), false)
            .on_click(ask(to, Act::Child(child_id))).into_any_element());
    }
    make.push(row("ds-copy", "copy", t("创建副本").into(), false)
        .on_click(ask(to, Act::Copy(dup_id))).into_any_element());
    let tpl_id = id.to_string();
    make.push(row("ds-template", "template", crate::l10n::tr("存为模板", "Save as Template").into(), false)
        .on_click(ask(to, Act::Template(tpl_id))).into_any_element());
    if !board_file {
        make.push(row("ds-copy-md", "doc-md", t("复制为 Markdown").into(), false)
            .on_click(ask(to, Act::CopyMd)).into_any_element());
    }
    if !cfg!(any(mobile, target_family = "wasm")) && !board && !m.read_only_file && !reading {
        make.push(row("ds-picgo", "export", crate::l10n::tr("上传本文全部本地图片", "Upload All Local Images").into(), false)
            .on_click(ask(to, Act::UploadPictures)).into_any_element());
    }
    make.push(row("ds-export-md", "export", crate::l10n::tr("导出 Markdown", "Export Markdown").into(), false)
        .on_click(shut(Act::ExportMd(md_id))).into_any_element());
    // Phones and tablets: the document's file to the share sheet (AirDrop, Messages, another app).
    if cfg!(mobile) && let Some(path) = m.store.file_path(id) {
        make.push(row("ds-share", "share", crate::l10n::tr("分享…", "Share…").into(), false)
            .on_click({ let to = to.clone(); move |_, window, cx| { to(Act::Close, window, cx); cx.open_with_system(&path); } }).into_any_element());
    }
    let about = vec![
        row("ds-info", "info", t("文档信息").into(), false)
            .on_click(ask(to, Act::Info)).into_any_element(),
    ];
    let switches = (!board_file && !(m.read_only_file && matches!(m.page, Page::Doc))).then(|| vec![
        row("ds-read", "eye-open", t("阅读模式").into(), false).child(crate::design::Switch::new("ds-read-switch", reading))
            .on_click({ let shut = shut(Act::Read(!reading)); move |e, window, cx| { crate::platform::haptic(crate::platform::Haptic::Selection); shut(e, window, cx) } }).into_any_element(),
        row("ds-refs", "list", t("显示引用列表").into(), false).child(crate::design::Switch::new("ds-refs-switch", refs_shown))
            .on_click({ let shut = shut(Act::Refs(!refs_shown)); move |e, window, cx| { crate::platform::haptic(crate::platform::Haptic::Selection); shut(e, window, cx) } }).into_any_element(),
    ]);
    let delete = vec![row("ds-delete", "bin", t("删除").into(), true)
        .on_click(shut(Act::Delete(del_id))).into_any_element()];
    div().id("doc-sheet-body").min_h_0().overflow_y_scroll().px(px(16.)).pb(px(16.)).flex().flex_col().gap(px(16.))
        .child(div().w_full().flex_none().flex().gap(px(8.)).children(tiles))
        .child(card(make))
        .child(card(about))
        .children(switches.map(card))
        .child(card(delete))
        .into_any_element()
}

/// 为当前窗口选择合适页宽: 标准 / 较宽 / 全宽 cards (标准, not 默认: 设置 › 默认页宽 may be another). The panel takes its width from its
/// contents (the caption, or three equal cards each as wide as the longest label) so no
/// language wraps or runs into a card's edge; the cards share it equally.
/// `indent`: 全文首行缩进's row, under the cards, page setup's other half.
fn width_panel(current: PageWidth, indent: Option<AnyElement>, to: &OnAct) -> Popover {
    use crate::design::{color, geo};
    // A choice card: the focus ring round the picked one, `accent` under the pointer.
    let card = |id: &'static str, label: &'static str, w: PageWidth, line: f32| {
        let on = w == current;
        let line_color = if on { color::foreground() } else { color::muted_foreground() };
        div()
            .id(id)
            .min_w(px(64.))
            .h(px(66.))
            .px(px(8.))
            .pt(px(4.))
            .flex()
            .flex_col()
            .items_center()
            .rounded(px(geo().button_r))
            .border_1()
            // the picked card wears the focus ring (shadcn: a `ring` edge and a 3pt `ring/50`
            // halo), as a field with the keyboard in it does; not a thin near-black line
            .border_color(if on { color::ring() } else { color::border() })
            .when(on, |d| d.shadow(vec![crate::design::shadow::ring(color::focus_ring(), 3.)]))
            .bg(color::popover())
            .cursor_control()
            .when(!on, |d| d.hover(|s| s.bg(color::accent())))
            .child(
                div()
                    .w(px(46.))
                    .h(px(28.))
                    .pt(px(7.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(2.))
                    .rounded(px(2.))
                    .bg(color::muted())
                    .children((0..4).map(move |_| div().w(px(line)).h(px(2.)).flex_none().bg(line_color))),
            )
            .child(
                div()
                    .mt(px(6.))
                    .whitespace_nowrap()
                    .text_size(px(geo().text_xs))
                    .line_height(px(18.))
                    .text_color(if on { color::foreground() } else { color::muted_foreground() })
                    .child(crate::l10n::label(label)),
            )
            .on_click(ask(to, Act::Width(w)))
    };
    // ← → pick the width before or after (a radio group's arrows: the pick follows the keys)
    let order = [PageWidth::Standard, PageWidth::Wide, PageWidth::Full];
    let at = order.iter().position(|w| *w == current).unwrap_or(0);
    Popover::new("dm-width-panel")
        .on_key_down({ let to = to.clone(); move |ev: &KeyDownEvent, window, cx| {
            let pick = match ev.keystroke.key.as_str() { "left" | "up" => at.checked_sub(1), "right" | "down" => (at + 1 < order.len()).then_some(at + 1), _ => return };
            if let Some(i) = pick { to(Act::Width(order[i]), window, cx); }
            cx.stop_propagation();
        } })
        .relative()
        .min_w(px(238.))
        .p(px(16.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(
            div()
                .whitespace_nowrap()
                .text_size(px(geo().text_xs))
                .line_height(px(18.))
                .text_color(color::muted_foreground())
                .child(crate::l10n::text("为当前窗口选择合适页宽")),
        )
        .child(
            // three equal columns, each at least as wide as the longest label (CSS: an `fr`
            // track sized without room to fill takes its widest item's max-content)
            div()
                .w_full()
                .grid()
                .grid_cols_min_content(3)
                .gap(px(12.))
                .child(card("pw-standard", crate::l10n::text("标准"), PageWidth::Standard, 20.))
                .child(card("pw-wide", crate::l10n::text("较宽"), PageWidth::Wide, 28.))
                .child(card("pw-full", crate::l10n::text("全宽"), PageWidth::Full, 38.)),
        )
        // a menu's rows, out to the menu's own inset: the panel's padding is a card's
        .when_some(indent, |d, row| d.child(div().mx(px(PAD - 16.)).mb(px(PAD - 16.)).flex().flex_col().child(divider()).child(row)))
}
