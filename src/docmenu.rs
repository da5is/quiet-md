//! The header "…" menu, grouped into submenus (the group report, 2026-12-11): 页面设置 › (page width,
//! 全文首行缩进), 视图 › (阅读模式, 打字机模式, 专注模式 › with 段落聚焦, 显示引用列表, 窗口保持在最前),
//! find & replace; move, pin, 新建子文档; 在新窗口中打开, duplicate, 存为模板; 复制 › and 导出 ›
//! (PDF, Markdown…, 打印); document info, 历史评论; delete; 快捷键.

use crate::design::{MenuItem, MenuSeparator, menu};
use gpui::*;

mod view;
pub(crate) use view::{Act, OnAct, Shown, commands, menu, sheet};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DocSub {
    /// 页面设置 ›: the page width, 全文首行缩进
    Width,
    /// 视图 ›: how the page is seen, 专注模式's rows in it (no third level: the user, 2026-12-13)
    View,
    /// 复制 ›
    Copy,
    /// 导出 ›: the formats, 打印
    Export,
}

pub(crate) const MENU_W: f32 = crate::design::menu_w::MD;
/// The menu's padding (`design::menu`): a submenu's first item sits this far below its top.
pub(crate) const PAD: f32 = menu::PAD;

/// What a page's 「…」 holds, by what the page is: each kind its own list, nothing in it that the
/// page can't do. How the page is seen comes first (页宽, then the 阅读模式, 显示引用列表 and
/// 窗口保持在最前 switches: the user's order, 2026-11-25; 打字机模式, 段落聚焦 and 专注模式, a document's only, after 阅读模式;
/// 2026-12-13: two levels at most, 窗口保持在最前 in the menu itself),
/// then what is done to it.
/// (`Lint`: a note of an Obsidian vault's only, `Shown::vaulted`)
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Item { Setup, View, Read, Typewriter, Paragraph, FocusToggle, Refs, Mark, OnTop, Find, Lint, IndentAll, Move, Pin, Lock, Child, Window, Copy, Template, CopyMenu, Export, UploadPictures, CopyMd, CopyPath, CopyRel, Print, Info, PageComment, Comments, Delete, Shortcuts, Settings, Rule }

/// The page open: a document, one with a 画板 opened in its place, a 画板 file, a 数据库 file.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Page { Doc, Board, BoardFile, Table }

pub(crate) fn items(page: Page, child: bool) -> Vec<Item> {
    use Item::*;
    let child: &[Item] = if child { &[Child] } else { &[] };
    let top_rule: &[Item] = if crate::on_top::SUPPORTED { &[OnTop, Rule] } else { &[] };
    // 窗口保持在最前 in the menu itself, not in 视图 › (the user, 2026-12-13)
    let top: &[Item] = if crate::on_top::SUPPORTED { &[OnTop] } else { &[] };
    let list: Vec<&[Item]> = match page {
        // 在新窗口中打开 where the sidebar row's menu has it: after 新建子文档, before 创建副本
        Page::Doc => vec![&[Setup, View], top, &[Find, Lint, Rule, Move, Pin, Lock], child, &[Rule, Window, Copy, Template, Rule, CopyMenu, Export, UploadPictures, Rule, Info, PageComment, Comments, Rule, Delete, Rule, Shortcuts, Settings]],
        // a board isn't the page: no page setup, no find in its text, its own shortcut help (`?`)
        Page::Board => vec![&[View], top, &[Rule, Move, Pin, Lock], child, &[Rule, Window, Copy, Template, Rule, CopyMenu, Export, Rule, Info, Rule, Delete, Rule, Settings]],
        // a board file: no Markdown, no reading mode or references either
        Page::BoardFile => vec![top_rule, &[Move, Pin, Lock, Rule, Window, Copy, Template, Rule, CopyMenu, Export, Rule, Info, Rule, Delete, Rule, Settings]],
        // a 数据库 file: the file's own things; finding, exporting and copying are the table's (its bar)
        Page::Table => vec![top_rule, &[Move, Pin, Lock, Rule, Window, Copy, Template, Rule, CopyMenu, Rule, Delete, Rule, Settings]],
    };
    // the web and a phone have one window: no 在新窗口中打开; 复制 › only when it holds something; 设置 last
    // (#832: with the sidebar closed it was out of reach), not on a phone, whose pages list it
    let copy = !sub_items(page).copy.is_empty();
    let list: Vec<Item> = list.concat().into_iter().filter(|i| !(cfg!(any(target_family = "wasm", mobile)) && matches!(i, Window | UploadPictures)) && !(cfg!(mobile) && *i == Settings) && (copy || *i != CopyMenu)).collect();
    tidy(list)
}

/// What a page's submenus hold: 视图 ›'s rows, 复制 ›'s.
pub(crate) struct SubItems { pub(crate) view: Vec<Item>, pub(crate) copy: Vec<Item> }

pub(crate) fn sub_items(page: Page) -> SubItems {
    use Item::*;
    let view: Vec<Item> = match page {
        Page::Doc => vec![Read, Typewriter, Paragraph, FocusToggle, Rule, Refs, Mark],
        Page::Board => vec![Read, Rule, Refs],
        Page::BoardFile | Page::Table => vec![],
    };
    let copy: &[Item] = if matches!(page, Page::Doc | Page::Board) { &[CopyMd, CopyPath, CopyRel] } else { &[CopyPath, CopyRel] };
    // nor a path another program can open on the web or a phone (copy_path; a phone's are inside the app)
    let copy = copy.iter().copied().filter(|i| !(cfg!(any(target_family = "wasm", mobile)) && matches!(i, CopyPath | CopyRel))).collect();
    SubItems { view, copy }
}

/// No rule first, last or after another.
fn tidy(list: Vec<Item>) -> Vec<Item> {
    let mut out: Vec<Item> = vec![];
    for i in list { if i != Item::Rule || out.last().is_some_and(|l| *l != Item::Rule) { out.push(i) } }
    while out.last() == Some(&Item::Rule) { out.pop(); }
    out
}

/// A row; one whose submenu is open stays lit (`open`).
pub(crate) fn menu_item(id: &'static str, ic: &'static str, label: impl Into<SharedString>, sub: bool, open: bool) -> MenuItem {
    MenuItem::new(id).icon(ic).label(crate::l10n::label(label.into())).submenu(sub).open(open)
}

/// 下载为's text-only items.
pub(crate) fn sub_item(id: &'static str, label: &'static str) -> MenuItem {
    MenuItem::new(id).label(crate::l10n::label(label))
}

pub(crate) fn divider() -> MenuSeparator { MenuSeparator::new() }

/// What 转换为 Markdown would drop, as the confirmation lists it.
pub(crate) fn loss_label(l: crate::markdown::Loss) -> &'static str {
    use crate::markdown::Loss::*;
    use crate::l10n::tr;
    match l {
        IconCover => tr("文档图标和封面", "document icon and cover"),
        Colors => tr("文字颜色和背景色", "text and background colors"),
        LineBreaks => tr("段内换行", "line breaks within a paragraph"),
        Align => tr("对齐方式", "alignment"),
        Indent => tr("缩进", "indentation"),
        HeadingNumbers => tr("标题自动编号", "heading numbering"),
        DeepHeadings => tr("七到九级标题", "headings below level 6"),
        CodeOptions => tr("代码块名称和自动换行", "code block names and wrapping"),
        Callout => tr("高亮块", "callouts"),
        Grid => tr("分栏", "columns"),
        Table => tr("表格的合并单元格、单元格背景和格内排版", "merged cells, cell colors and layout inside table cells"),
        ImageSize => tr("图片尺寸和裁剪", "image sizes and cropping"),
        Files => tr("文件和视频卡片", "file and video cards"),
        Embeds => tr("嵌入文档的卡片视图和高度", "embedded pages' card view and height"),
        Objects => tr("提及、日期提醒和按钮", "mentions, date reminders and buttons"),
        Board => tr("画板", "whiteboards"),
        DataTable => tr("数据表", "data tables"),
        Countdown => tr("倒计时", "countdowns"),
        SubPages => tr("子页面列表", "subpage lists"),
        Unknown => tr("无法识别的内容（如书签、电子表格）", "content Quiet doesn't recognize (bookmarks, sheets …)"),
        FrontMatter => tr("文件开头的 YAML 信息（front matter）", "the YAML front matter at the top of the file"),
    }
}
