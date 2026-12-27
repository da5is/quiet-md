//! The command palette (⌘P, Ctrl+P): a field over every command the window has, best match first,
//! each with its key; with nothing typed, those run last on top, then all by menu.
//!
//! The list is made from what is there already, each time it opens: the menu bar, the shortcuts of
//! 设置 › 快捷键 (`shortcuts::rows`) and the open page's 「…」 (`docmenu::commands`), so a command added to
//! one of them is here too. The window makes it (`app::command_palette`) and leaves out what does not
//! apply now: what no part of the page answers, and what [`applies`] says.
//!
//! The board's own palette (⌘/ or ⇧⌘P, `board::chrome::palette`) lists the board's tools and stays.
mod matching;
#[cfg(test)]
mod tests;

use crate::design::{self, Dialog, KbdGroup, MenuItem, MenuLabel, Separator, scrim};
use crate::input::{TextField, TextFieldEvent};
use crate::l10n::tr;
use gpui::{prelude::FluentBuilder, *};
use std::rc::Rc;

actions!(workspace, [OpenCommands]);
pub fn bind_keys(cx: &mut App) { cx.bind_keys([KeyBinding::new("cmd-p", OpenCommands, None)]); }

/// One command: `id` names it among the ones run last (an action's name, a menu row's id), `group` is
/// the menu it is in, `also` what else finds it (its English and Chinese names).
#[derive(Clone)]
pub(crate) struct Command { pub(crate) id: SharedString, pub(crate) label: SharedString, pub(crate) group: SharedString, pub(crate) also: Vec<String>, pub(crate) key: String, pub(crate) run: Run }
#[derive(Clone)]
pub(crate) enum Run { Action(Rc<dyn Action>), Call(Rc<dyn Fn(&mut Window, &mut App)>) }

/// What the window shows, for [`applies`].
#[derive(Clone, Default)]
pub(crate) struct Now {
    /// a document's text is in front, and it can be written in
    pub(crate) text: bool,
    pub(crate) writes: bool,
    pub(crate) reading: bool,
    pub(crate) markdown: bool,
    /// a page or a folder is in front, with a file
    pub(crate) page: bool,
    pub(crate) selection: bool,
    /// a page of an Obsidian vault; a vault with daily notes is open; a vault is in front
    pub(crate) vaulted: bool,
    pub(crate) days: bool,
    pub(crate) vault: bool,
    pub(crate) back: bool,
    pub(crate) forward: bool,
    pub(crate) up: bool,
    /// tabs in the pane in front; tabs are drawn; one was closed
    pub(crate) tabs: usize,
    pub(crate) splits: bool,
    pub(crate) closed: bool,
    /// what the menu bar leaves out for a Markdown file
    pub(crate) not_markdown: Vec<&'static str>,
}

/// Whether the action `name` does something now. Beside this the window asks whether anything listens
/// to it at all; an action not named here applies wherever it is listened to.
pub(crate) fn applies(name: &str, now: &Now) -> bool {
    let short = name.rsplit("::").next().unwrap_or(name);
    if now.markdown && (now.not_markdown.contains(&name) || matches!(short, "AlignJustify" | "ApplyLastColor") || short.starts_with("ApplyColorPreset")) { return false }
    match short {
        "OpenCommands" => false,
        "GoBack" => now.back,
        "GoForward" => now.forward,
        "GoUp" => now.up,
        "GoToday" | "GoPrevDay" | "GoNextDay" => now.days,
        "OpenGraph" | "OpenLocalGraph" => now.vault,
        "FindInDoc" => now.text,
        "ReplaceInDoc" | "Save" => now.text && now.writes,
        "EditMode" => now.text && now.reading,
        "ReadMode" => now.text && !now.reading,
        "LintNote" => now.vaulted && now.writes,
        "CopyPath" | "CopyRelativePath" | "RevealInSidebar" => now.page,
        "ReopenClosedTab" => now.closed,
        "NextTab" | "PreviousTab" | "SelectLastTab" => now.tabs > 1,
        "SplitRight" | "SplitDown" | "NewTab" | "CloseTab" => now.splits,
        "HideApp" | "HideOthers" | "ShowAll" => cfg!(target_os = "macos"),
        "Copy" => now.selection || !now.text,
        "Cut" => now.selection && now.writes || !now.text,
        "SelectAll" | "CopyMarkdown" | "AddComment" => true,
        s => match s.strip_prefix("SelectTab").and_then(|n| n.parse::<usize>().ok()) {
            Some(n) => now.tabs > 1 && n <= now.tabs,
            None => now.writes || !name.starts_with("editor::"),
        },
    }
}

/// `ToggleDarkMode` as words: "Toggle Dark Mode".
pub(crate) fn words(name: &str) -> String {
    let short = name.rsplit("::").next().unwrap_or(name);
    short.chars().enumerate().flat_map(|(i, c)| (i > 0 && c.is_uppercase()).then_some(' ').into_iter().chain([c])).collect()
}

/// The menus' commands and then the shortcuts' (`(name, label, key)`) that no menu has, each named once.
/// `find` makes a shortcut's action from its name; `keep` leaves out what does not apply.
pub(crate) fn collect(menus: Vec<Menu>, shortcuts: Vec<(String, String, String)>, find: impl Fn(&str) -> Option<Box<dyn Action>>, keep: impl Fn(&dyn Action) -> bool) -> Vec<Command> {
    fn walk(menu: Menu, group: &SharedString, keys: &[(String, String, String)], keep: &dyn Fn(&dyn Action) -> bool, out: &mut Vec<Command>) {
        for item in menu.items {
            match item {
                gpui::MenuItem::Submenu(m) => { let g = SharedString::from(format!("{group} › {}", m.name)); walk(m, &g, keys, keep, out) }
                gpui::MenuItem::Action { name, action, disabled: false, .. } if keep(&*action) => out.push(command(&*action, name, group.clone(), keys)),
                _ => {}
            }
        }
    }
    let mut out: Vec<Command> = vec![];
    for m in menus { let g = m.name.clone(); walk(m, &g, &shortcuts, &keep, &mut out); }
    for (name, label, _) in &shortcuts {
        let Some(a) = find(name).filter(|a| keep(&**a)) else { continue };
        if out.iter().any(|c| c.id == name.as_str()) { continue }
        let group = crate::shortcuts::info(name).map_or("", |i| { let g = crate::shortcuts::GROUPS[i.0]; tr(g.0, g.1) });
        out.push(command(&*a, label.clone().into(), group.into(), &shortcuts));
    }
    out
}

fn command(a: &dyn Action, label: SharedString, group: SharedString, keys: &[(String, String, String)]) -> Command {
    let name = a.name();
    let mut also = vec![words(name)];
    if let Some((_, zh, en)) = crate::shortcuts::info(name) { also.extend([en.to_string(), zh.to_string()]); }
    Command { id: name.into(), label, group, also, key: keys.iter().find(|k| k.0 == name).map(|k| k.2.clone()).unwrap_or_default(), run: Run::Action(a.boxed_clone().into()) }
}

/// The commands to show for `q`, best first; with nothing typed the ones run last (`recent`, newest
/// first), then all in their order. The number is how many of them are the recent ones.
pub(crate) fn listed(commands: &[Command], q: &str, recent: &[String]) -> (Vec<usize>, usize) {
    let place = |c: &Command| recent.iter().position(|r| *r == *c.id);
    if q.trim().is_empty() {
        let mut last: Vec<usize> = (0..commands.len()).filter(|&i| place(&commands[i]).is_some()).collect();
        last.sort_by_key(|&i| place(&commands[i]));
        last.truncate(RECENT_SHOWN);
        let n = last.len();
        let rest: Vec<usize> = (0..commands.len()).filter(|i| !last.contains(i)).collect();
        return (last.into_iter().chain(rest).collect(), n);
    }
    let mut hits: Vec<(i32, usize)> = commands.iter().enumerate().filter_map(|(i, c)| {
        let s = matching::score(q, &c.label, &c.group, &c.also)?;
        // of two alike, the one run lately
        Some((s + place(c).map_or(0, |p| 6 - p.min(6) as i32), i))
    }).collect();
    hits.sort_by_key(|&(s, i)| (-s, i));
    (hits.into_iter().map(|h| h.1).collect(), 0)
}

const RECENT_SHOWN: usize = 5;
const RECENT_KEPT: usize = 20;

/// The commands run last, newest first: this computer's, beside its shortcuts (none kept by tests).
fn recent_file() -> std::path::PathBuf { fdl_core::app_settings::settings_dir().join("recent-commands.json") }
fn recent() -> Vec<String> { if cfg!(test) { return vec![] } fdl_core::vfs::read(recent_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
fn ran(id: &str) {
    if cfg!(test) { return }
    let mut r = recent();
    r.retain(|x| x != id);
    r.insert(0, id.into());
    r.truncate(RECENT_KEPT);
    if let Ok(b) = serde_json::to_vec(&r) { let _ = fdl_core::vfs::write(recent_file(), b); }
}

/// What the palette asks the window: each ends it.
pub(crate) enum PaletteAsk { Close, Run(Run) }

pub(crate) struct CommandPalette {
    pub(crate) commands: Vec<Command>,
    recent: Vec<String>,
    pub(crate) field: Entity<TextField>,
    pub(crate) sel: usize,
    scroll: ScrollHandle,
    scrollbar: Rc<design::ScrollBar>,
    _sub: Subscription,
}
impl EventEmitter<PaletteAsk> for CommandPalette {}

impl CommandPalette {
    /// Its field takes the keys.
    pub(crate) fn new(commands: Vec<Command>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| {
            let mut f = TextField::new(tr("输入命令", "Type a command"), cx);
            (f.size, f.line_height) = (15., 22.);
            f.placeholder_color = design::color::placeholder();
            f
        });
        let _sub = cx.subscribe(&field, |this, _, ev: &TextFieldEvent, cx| {
            match ev {
                TextFieldEvent::Changed => { this.sel = 0; this.scroll.set_offset(point(px(0.), px(0.))); }
                TextFieldEvent::Up => this.step(-1, cx),
                TextFieldEvent::Down => this.step(1, cx),
                TextFieldEvent::Submit => this.run(this.sel, cx),
                TextFieldEvent::Cancel => cx.emit(PaletteAsk::Close),
                _ => {}
            }
            cx.notify();
        });
        window.focus(&field.focus_handle(cx), cx);
        CommandPalette { commands, recent: recent(), field, sel: 0, scroll: ScrollHandle::new(), scrollbar: Default::default(), _sub }
    }

    /// The commands listed now, and how many of them are the recent ones.
    pub(crate) fn rows(&self, cx: &App) -> (Vec<usize>, usize) { listed(&self.commands, &self.field.read(cx).query(), &self.recent) }

    fn step(&mut self, by: isize, cx: &App) {
        let (rows, recent) = self.rows(cx);
        if rows.is_empty() { return }
        self.sel = (self.sel as isize + by).rem_euclid(rows.len() as isize) as usize;
        // the headings above it are children of the list too
        self.scroll.scroll_to_item(self.sel + self.heads(&rows, recent, cx).iter().filter(|(at, _)| *at <= self.sel).count());
    }

    fn run(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(c) = self.rows(cx).0.get(row).map(|&i| self.commands[i].clone()) else { return };
        ran(&c.id);
        cx.emit(PaletteAsk::Run(c.run));
    }

    /// Where a heading stands, with nothing typed: before the recent ones and before each menu's.
    fn heads(&self, rows: &[usize], recent: usize, cx: &App) -> Vec<(usize, SharedString)> {
        if !self.field.read(cx).query().trim().is_empty() { return vec![] }
        let menu = |i: usize| -> SharedString { let g = &self.commands[rows[i]].group; g.split(" › ").next().unwrap_or(g).to_string().into() };
        (0..rows.len()).filter_map(|i| if i < recent { (i == 0).then(|| (0, tr("最近使用", "Recently used").into())) } else { (i == recent || menu(i) != menu(i - 1)).then(|| (i, menu(i))) }).collect()
    }
}

impl Render for CommandPalette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let g = design::geo();
        let (rows, recent) = self.rows(cx);
        self.sel = self.sel.min(rows.len().saturating_sub(1));
        let heads = self.heads(&rows, recent, cx);
        let typed = heads.is_empty();
        let muted = design::color::muted_foreground;
        let input = div().flex_none().h(px(46.)).px(px(16.)).flex().items_center().gap(px(10.))
            .child(design::icon("search", 16., muted()))
            .child(div().flex_1().min_w_0().flex().child(self.field.clone()));
        let mut list = div().id("command-list").flex_1().min_h_0().py(px(4.)).flex().flex_col().overflow_y_scroll().track_scroll(&self.scroll);
        list = self.scrollbar.make_room(list, 0.);
        if rows.is_empty() {
            list = list.child(div().py(px(24.)).flex().justify_center().text_size(px(g.text)).text_color(muted()).child(tr("没有匹配的命令", "No matching command")));
        }
        let mut heads = heads.into_iter().peekable();
        for (row, &i) in rows.iter().enumerate() {
            if let Some((_, h)) = heads.next_if(|h| h.0 == row) { list = list.child(MenuLabel::new(h)); }
            let c = &self.commands[i];
            // which menu it is in: said by the heading until something is typed
            let place = if typed || row < recent { Some(c.group.clone()) } else { c.group.split_once(" › ").map(|g| g.1.to_string().into()) };
            list = list.child(MenuItem::new(("command", row)).label(c.label.clone()).selected(row == self.sel)
                .when_some(place, |d, p| d.child(div().flex_none().text_size(px(g.text_xs)).text_color(muted()).child(p)))
                .when(!c.key.is_empty(), |d| d.child(KbdGroup::new(crate::shortcuts::strokes(&c.key))))
                .on_mouse_move(cx.listener(move |w, _: &MouseMoveEvent, _, cx| if w.sel != row { w.sel = row; cx.notify(); }))
                .on_click(cx.listener(move |w, _, _, cx| w.run(row, cx))));
        }
        let h = 460f32.min(f32::from(window.viewport_size().height) - 80.).max(160.);
        let dialog = Dialog::new("command-palette").w(px(540.)).h(px(h)).p_0().gap_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(input).child(Separator::new())
            .child(div().flex_1().min_h_0().relative().flex().flex_col().child(list).child(self.scrollbar.render(&self.scroll)));
        deferred(scrim().id("command-mask").on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.emit(PaletteAsk::Close))).child(dialog))
            .with_priority(design::layer::DIALOG)
    }
}
