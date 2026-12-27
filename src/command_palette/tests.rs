use super::*;
use core::prelude::v1::test;

fn cmd(id: &str, label: &str, group: &str) -> Command { Command { id: id.to_string().into(), label: label.to_string().into(), group: group.to_string().into(), also: vec![words(id)], key: String::new(), run: Run::Call(Rc::new(|_, _| {})) } }
fn names(commands: &[Command], q: &str, recent: &[&str]) -> Vec<String> { listed(commands, q, &recent.iter().map(|s| s.to_string()).collect::<Vec<_>>()).0.into_iter().map(|i| commands[i].label.to_string()).collect() }

fn some() -> Vec<Command> {
    vec![cmd("workspace::NewDoc", "New Document", "File"), cmd("tabs::NewTab", "New Tab", "File"), cmd("tabs::CloseTab", "Close Tab", "File"), cmd("editor::Bold", "Bold", "Format"), cmd("editor::Strike", "Strikethrough", "Format"),
        cmd("workspace::ToggleDarkMode", "Toggle Dark Mode", "View"), cmd("editor::TurnTodo", "Task", "Format › Turn into"), cmd("daily::GoToday", "今天的日记", "前往")]
}

#[test]
fn letters_find_commands_best_first() {
    let c = some();
    assert_eq!(names(&c, "dark", &[]), ["Toggle Dark Mode"]);
    assert_eq!(names(&c, "tdm", &[]), ["Toggle Dark Mode"]);
    // the words in any order, the menu's name too
    assert_eq!(names(&c, "tab new", &[])[0], "New Tab");
    assert_eq!(names(&c, "format task", &[]), ["Task"]);
    // a prefix before the middle of a word; both kinds of tab before scattered letters
    assert_eq!(names(&c, "ta", &[])[0], "Task");
    assert!(names(&c, "tab", &[]).iter().position(|n| n == "New Tab").unwrap() < 2);
    // by the action's name, whatever the interface's language
    assert_eq!(names(&c, "today", &[]), ["今天的日记"]);
    assert_eq!(names(&c, "日记", &[]), ["今天的日记"]);
    assert_eq!(names(&c, "zzz", &[]), Vec::<String>::new());
    assert_eq!(names(&c, "new zzz", &[]), Vec::<String>::new());
}

#[test]
fn those_run_last_come_first() {
    let c = some();
    assert_eq!(names(&c, "", &["tabs::CloseTab", "gone::Away", "editor::Bold"])[..3], ["Close Tab", "Bold", "New Document"]);
    assert_eq!(names(&c, "", &["editor::Bold"]).len(), c.len());
    // of two that fit alike, the one run lately
    let c = [cmd("a::One", "Move left", "Edit"), cmd("a::Two", "Move down", "Edit")];
    assert_eq!(names(&c, "move", &[])[0], "Move left");
    assert_eq!(names(&c, "move", &["a::Two"])[0], "Move down");
}

#[test]
fn only_what_applies_now() {
    let none = Now::default();
    for a in ["nav_history::GoBack", "daily::GoToday", "workspace::FindInDoc", "tabs::NextTab", "tabs::ReopenClosedTab", "editor::Bold", "editor::LintNote", "workspace::EditMode", "workspace::ReadMode", "tabs::SelectTab1", "workspace::OpenCommands", "graph::OpenGraph"] { assert!(!applies(a, &none), "{a}"); }
    for a in ["workspace::NewDoc", "workspace::OpenSettings", "workspace::ToggleDarkMode"] { assert!(applies(a, &none), "{a}"); }
    let page = Now { text: true, writes: true, page: true, tabs: 2, back: true, ..Default::default() };
    for a in ["editor::Bold", "workspace::FindInDoc", "workspace::ReplaceInDoc", "workspace::ReadMode", "tabs::SelectTab2", "nav_history::GoBack", "editor::Underline"] { assert!(applies(a, &page), "{a}"); }
    for a in ["workspace::EditMode", "tabs::SelectTab3", "editor::Copy", "editor::LintNote", "daily::GoToday"] { assert!(!applies(a, &page), "{a}"); }
    // read only: what changes the text goes, what reads it stays
    let read = Now { writes: false, reading: true, selection: true, ..page.clone() };
    for a in ["editor::Bold", "editor::Cut", "workspace::ReplaceInDoc", "workspace::ReadMode"] { assert!(!applies(a, &read), "{a}"); }
    for a in ["editor::Copy", "workspace::EditMode", "editor::SelectAll", "workspace::FindInDoc"] { assert!(applies(a, &read), "{a}"); }
    // a Markdown file: what the menu bar leaves out for one
    let md = Now { markdown: true, not_markdown: vec!["editor::Underline"], ..page };
    assert!(!applies("editor::Underline", &md) && applies("editor::Bold", &md));
}

#[test]
fn commands_come_from_the_menus_then_the_shortcuts() {
    use crate::shell::{NewDoc, OpenSettings, ToggleSidebar};
    let menus = || vec![Menu { name: "File".into(), items: vec![gpui::MenuItem::action("New Document", NewDoc), gpui::MenuItem::separator(), gpui::MenuItem::submenu(Menu { name: "More".into(), items: vec![gpui::MenuItem::action("Settings…", OpenSettings)], disabled: false })], disabled: false }];
    let keys = vec![("workspace::NewDoc".to_string(), "New".to_string(), "ctrl-n".to_string()), ("workspace::ToggleSidebar".into(), "Sidebar".into(), "ctrl-b".into()), ("global".into(), "Anywhere".into(), "alt-space".into())];
    let find = |n: &str| -> Option<Box<dyn Action>> { match n { "workspace::NewDoc" => Some(Box::new(NewDoc)), "workspace::ToggleSidebar" => Some(Box::new(ToggleSidebar)), _ => None } };
    let got = |keep: &dyn Fn(&dyn Action) -> bool| collect(menus(), keys.clone(), find, keep).iter().map(|c| (c.label.to_string(), c.group.to_string(), c.key.clone())).collect::<Vec<_>>();
    let all = got(&|_| true);
    assert_eq!(all.iter().map(|c| (c.0.as_str(), c.2.as_str())).collect::<Vec<_>>(), [("New Document", "ctrl-n"), ("Settings…", ""), ("Sidebar", "ctrl-b")]);
    assert_eq!(all[1].1, "File › More");
    assert_eq!(got(&|a| a.name() != "workspace::NewDoc").len(), 2);
}

/// Every shortcut 设置 lists and every command of the menu bar has a name to find it by in English.
#[test]
fn an_action_reads_as_words() {
    assert_eq!(words("workspace::ToggleDarkMode"), "Toggle Dark Mode");
    assert_eq!(words("tabs::NewTab"), "New Tab");
}

/// Typed in, moved through and run from the keyboard.
#[gpui::test]
fn picked_from_the_keyboard(cx: &mut gpui::TestAppContext) {
    let (view, mut cx) = crate::design::kit::test_window(cx, |window, cx| cx.new(|cx| CommandPalette::new(some(), window, cx)));
    let ran = Rc::new(std::cell::RefCell::new(vec![]));
    let _sub = cx.update(|_, cx| { let ran = ran.clone(); cx.subscribe(&view, move |_, ask: &PaletteAsk, _| ran.borrow_mut().push(matches!(ask, PaletteAsk::Run(_)))) });
    cx.update(|window, cx| { window.draw(cx).clear(cx); });
    let field = cx.read(|cx| view.read(cx).field.clone());
    cx.update(|_, cx| field.update(cx, |f, cx| { f.set_text("tab", cx); cx.emit(TextFieldEvent::Changed); }));
    let shown = |cx: &gpui::VisualTestContext| cx.read(|cx| { let v = view.read(cx); (v.rows(cx).0.into_iter().map(|i| v.commands[i].label.to_string()).collect::<Vec<_>>(), v.sel) });
    let (rows, sel) = shown(&cx);
    assert!(rows.len() >= 2 && sel == 0, "{rows:?}");
    let mut send = |ev| { cx.update(|_, cx| field.update(cx, |_, cx| cx.emit(ev))); cx.run_until_parked(); cx.update(|window, cx| { window.draw(cx).clear(cx); }); shown(&cx).1 };
    assert_eq!(send(TextFieldEvent::Down), 1);
    assert_eq!(send(TextFieldEvent::Up), 0);
    assert_eq!(send(TextFieldEvent::Up), rows.len() - 1);
    send(TextFieldEvent::Submit);
    send(TextFieldEvent::Cancel);
    assert_eq!(*ran.borrow(), [true, false]);
}
