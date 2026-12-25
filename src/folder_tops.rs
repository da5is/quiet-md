//! The top-level folders as the sidebar draws them: a top-level folder's row menu (its "…" or a
//! right-click), the sidebar and the main area with none open. What a row does is the window's:
//! it asks through [`Act`] (`app/session/top_folders.rs`). See docs/design/workspaces.md.
use crate::design::{MenuItem, MenuSeparator, Popover};
use crate::l10n::tr;
use crate::shell::OpenIn;
use crate::theme::Theme;
use gpui::{prelude::FluentBuilder, *};
use std::path::PathBuf;
use std::rc::Rc;

/// A top-level folder's row menu as the window reads it when drawing.
pub(crate) struct Menu {
    /// the top-level folder's key
    pub(crate) key: String,
    /// its row's id
    pub(crate) id: String,
    /// its folder's name, for 从侧栏移除's question
    pub(crate) name: String,
    pub(crate) path: PathBuf,
    /// not where it was (`retry_folder`)
    pub(crate) missing: bool,
    /// a right-click: 新建 straight from the menu (a "…" only manages it)
    pub(crate) create: bool,
    /// from its page's header "…"
    pub(crate) page: bool,
    /// a folder open inside it: 全部折叠
    pub(crate) open_inside: bool,
    pub(crate) can_rename: bool,
    pub(crate) keeps_name: bool,
    /// 排序 (none from its page's "…") and what else the window puts in: 复制路径, 锁定, cloud sync's rows
    pub(crate) sort_row: Option<MenuItem>,
    pub(crate) copy: Vec<MenuItem>,
    pub(crate) lock: MenuItem,
    pub(crate) cloud: Vec<MenuItem>,
    /// the rule above 从侧栏移除
    pub(crate) rule: bool,
    /// a phone's synced folder leaves only by 从云端删除
    pub(crate) held: bool,
    pub(crate) pos: Point<Pixels>,
    pub(crate) corner: Anchor,
}

/// What a row asks the window to do.
#[derive(Clone)]
pub(crate) enum Act {
    /// the menu closed (a press outside it, not on its 排序 submenu; a key)
    Close,
    /// 重新查找 a folder that isn't where it was
    Retry(String),
    NewDoc(String),
    NewFolder(String),
    /// 批量管理 over the top-level folder `row` (its rows checked, `top`; none: over its page)
    Batch { row: String, top: Option<String> },
    /// 全部折叠: every folder open in top-level folder `key` but its own row
    CollapseAll { key: String, row: String },
    Open(String, OpenIn),
    Comments(String),
    Assets(String),
    Rename(String),
    Reveal(PathBuf),
    Zip(PathBuf),
    /// 从侧栏移除 (asked first): its key and name
    Remove(String, String),
    /// 添加文件夹… with none open
    AddFolder,
    /// a phone's 新建文件夹 with none open
    CloudNewFolder,
}
pub(crate) type OnAct = Rc<dyn Fn(Act, &mut Window, &mut App)>;

fn ask(to: &OnAct, a: Act) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let to = to.clone();
    move |_, window, cx| to(a.clone(), window, cx)
}

/// The row menu of `m`, at its place; `on_move` shuts its 排序 submenu when the pointer leaves for elsewhere.
pub(crate) fn menu(m: Menu, on_move: impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static, to: &OnAct) -> AnyElement {
    let row = |id: &'static str, glyph: &'static str, label: &'static str| MenuItem::new(id).icon(glyph).label(label);
    let Menu { key, id, name, path, missing, create, page, open_inside, can_rename, keeps_name, sort_row, copy, lock, cloud, rule, held, pos, corner } = m;
    let (out, keys) = (to.clone(), to.clone());
    let mut menu = Popover::new("top-row-menu").menu().w(px(crate::design::menu_w::SM))
        .on_mouse_down_out(move |ev: &MouseDownEvent, window, cx| { if crate::folder_page::in_sort_sub(ev.position) { return } out(Act::Close, window, cx); })
        .on_mouse_move(on_move)
        .keyboard(move |window, cx| keys(Act::Close, window, cx));
    if missing {
        menu = menu.child(row("rr-retry", "folder", tr("重新查找", "Look again")).on_click(ask(to, Act::Retry(key.clone()))));
    } else {
        // As a folder's: its "…" (the sidebar row's, its page's) only manages it, 新建 is its "+"; a
        // right-click still creates straight from the menu, the 快捷新建 type as ⌘N does (a Markdown
        // default made 文档 here before, a report from 小红书, 2026-12-03).
        menu = menu.when(create, |menu| menu
            .child(row("rr-new-doc", "doc", tr("新建文档", "New document")).on_click(ask(to, Act::NewDoc(id.clone()))))
            .child(row("rr-new-folder", "folder", tr("新建文件夹", "New folder")).on_click(ask(to, Act::NewFolder(id.clone())))))
            // 批量管理 lives here, one top-level folder at a time: its rows check, the others don't.
            .child(row("rr-batch", "batch", crate::l10n::text("批量管理")).on_click(ask(to, Act::Batch { row: id.clone(), top: (!page).then(|| key.clone()) })))
            // every folder open in it folds, at once; the top-level folder itself stays open
            .when(open_inside, |m| m.child(row("rr-collapse", "chevrons-down-up", tr("全部折叠", "Collapse all")).on_click(ask(to, Act::CollapseAll { key: key.clone(), row: id.clone() }))))
            // as a folder's: its page in a window of its own
            .child(row("rr-tab", "plus", tr("在新标签页中打开", "Open in New Tab")).on_click(ask(to, Act::Open(id.clone(), OpenIn::Tab))))
            .child(row("rr-side", "page-width", tr("在右侧打开", "Open to the Side")).on_click(ask(to, Act::Open(id.clone(), OpenIn::Side))))
            .when(!cfg!(any(target_family = "wasm", mobile)), |m| m.child(row("rr-window", "copy", crate::l10n::text("在新窗口中打开")).on_click(ask(to, Act::Open(id.clone(), OpenIn::Window)))))
            // 所有评论 in it (comments.md 6)
            .child(row("rr-comments", "comment", tr("查看评论", "Comments")).on_click(ask(to, Act::Comments(id.clone()))))
            // its pictures and attachments, the documents using them and what nothing uses (#586)
            .child(row("rr-assets", "image", tr("图片与附件", "Pictures & files")).on_click(ask(to, Act::Assets(key.clone()))))
            // A top-level folder is the folder on disk, not a name for it (#561).
            .when(can_rename, |m| m.child(row("rr-rename", "pen-line", tr("重命名", "Rename")).description(tr("改的是磁盘上的文件夹", "Renames the folder on disk")).on_click(ask(to, Act::Rename(id.clone())))))
            // A folder the system names, or a preview's own: in sight, greyed, saying why.
            .when(keeps_name, |m| m.child(row("rr-rename", "pen-line", tr("重命名", "Rename")).disabled(true).description(tr("这个文件夹保持原名", "This folder keeps its name"))))
            // 文件夹级排序: how its top level sorts, as a folder's row has it; not in its page's "…",
            // where 显示 › 仅此文件夹 is the same thing
            .children(sort_row)
            .when(crate::local_files::can_reveal(), |m| m.child(row("rr-reveal", "folder", crate::local_files::show_in_files()).on_click(ask(to, Act::Reveal(path.clone())))))
            // the folder as one .zip, its pictures inside wherever the library keeps them (folder_zip)
            .when(crate::folder_zip::offered(), |m| m.child(row("rr-zip", "export", crate::folder_zip::label()).on_click(ask(to, Act::Zip(path.clone())))))
            // the top-level folder itself: no path from it to copy
            .children(copy)
            // 锁定 / 解锁 the whole top-level folder (lock_ui.rs)
            .child(lock)
            .child(MenuSeparator::new())
            // cloud sync: on, off (the files stay), or the cloud's copy removed (asked first)
            .children(cloud);
    }
    // the rule above 从侧栏移除, none under the menu's last row when it isn't there (a phone's synced folder)
    menu = menu.when(rule && !held, |m| m.child(MenuSeparator::new()));
    menu = menu.when(!held, |menu| menu.child(row("rr-remove", "x", tr("从侧栏移除", "Remove from sidebar")).on_click(ask(to, Act::Remove(key.clone(), name.clone())))));
    deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(crate::design::menu::margin()).child(menu.fit(crate::design::room(pos, corner)))).with_priority(crate::design::layer::MENU).into_any_element()
}

/// The sidebar with no top-level folder open: a way to open one (a new one is made in the open
/// panel). `cloud`: a phone's note, its folders coming from the account (none: a computer's).
pub(crate) fn empty_sidebar(cloud: Option<&'static str>, to: &OnAct) -> Div {
    let button = |id: &'static str, label: &'static str| MenuItem::new(id).label(label);
    let note = |s: &'static str| div().px(px(8.)).pb(px(6.)).text_size(px(crate::theme::ui_font())).line_height(px(crate::theme::ui_font() + 7.)).text_color(Theme::text_caption()).child(s);
    // iOS holds the account's cloud folders: they come down by themselves, not from a folder picked here.
    if let Some(s) = cloud {
        return div().flex().flex_col().gap(px(2.)).px(px(4.)).pt(px(12.))
            .child(note(s))
            .child(button("empty-cloud-new", tr("新建文件夹", "New Folder")).on_click(ask(to, Act::CloudNewFolder)));
    }
    div().flex().flex_col().gap(px(2.)).px(px(4.)).pt(px(12.))
        .child(note(tr("还没有打开任何文件夹。笔记就是文件夹里的文件。", "No folder is open yet. Your notes are the files in a folder.")))
        .child(button("empty-open", crate::local_folders::add_folder_label()).on_click(ask(to, Act::AddFolder)))
}

/// The main area with no top-level folder open (2.8), centred: what to do first.
pub(crate) fn empty_main(to: &OnAct) -> Div {
    div().flex_1().flex().flex_col().items_center().justify_center().pb(px(64.)).px(px(16.))
        .child(img(crate::trash::illus_for("illus/empty-list.svg")).size(px(120.)))
        .child(div().mt(px(16.)).text_size(px(13.)).line_height(px(20.)).text_color(Theme::text_caption()).child(tr("还没有打开任何文件夹。笔记就是文件夹里的文件。", "No folder is open yet. Your notes are the files in a folder.")))
        .child(div().mt(px(20.)).flex().gap(px(8.))
            .child(crate::design::Button::primary("empty-main-open").label(crate::local_folders::add_folder_label()).on_click(ask(to, Act::AddFolder))))
}
