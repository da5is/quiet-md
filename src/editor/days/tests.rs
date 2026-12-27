use super::*;
// (not GPUI's, which the line above brings too)
use core::prelude::v1::test;
use crate::shared_store::SharedStore;
use fdl_core::top_folders::TopFolders;
use gpui::{TestAppContext, VisualTestContext, px, size};
use std::collections::BTreeMap;
use std::path::Path;

fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, d: &Path, out: &mut BTreeMap<String, Vec<u8>>) { for e in std::fs::read_dir(d).unwrap().flatten() { let p = e.path(); if p.is_dir() { walk(root, &p, out) } else { out.insert(p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read(&p).unwrap()); } } }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}
/// The day so many before today.
fn ago(n: i64) -> Day { let t = Day::today(); let (year, month, day) = fdl_core::time::from_days(fdl_core::time::days_from_civil(t.year, t.month, t.day) - n); Day { year, month, day } }
fn rel(n: i64) -> String { let d = ago(n); format!("dailynotes/{:04}-{:02}/{d}.md", d.year, d.month) }
fn note(n: i64) -> String { format!("# {}\n\nNote {n}.\n\n- [ ] task {n}\n", ago(n)) }

struct Shown { dir: fdl_core::vfs::TestDir, store: SharedStore, editor: Entity<Editor>, cx: VisualTestContext }

/// Page `page` of a vault with today's note and those of `days` before it, in a window; None: today's draft.
fn open(name: &str, days: &[i64], page: Option<&str>, more: &[(&str, &str)], cx: &mut TestAppContext) -> Shown {
    let dir = fdl_core::vfs::TestDir::new(&format!("quiet-days-{name}")).canonical();
    let write = |rel: &str, text: &str| { let p = dir.join(rel); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, text).unwrap(); };
    write(".obsidian/app.json", r#"{"attachmentFolderPath":"attachments","newFileLocation":"folder","newFileFolderPath":"topics","openBehavior":"daily"}"#);
    write(".obsidian/daily-notes.json", r#"{"folder":"dailynotes","format":"YYYY-MM/YYYY-MM-DD"}"#);
    for n in days { write(&rel(*n), &note(*n)); }
    for (p, t) in more { write(p, t); }
    let mut tops = TopFolders::transient();
    let top = tops.add(&dir).unwrap();
    let mut store = SharedStore::with_top_folders(tops);
    let rows = store.list();
    let id = page.map(|p| rows.iter().find(|e| e.meta.rel == p).unwrap_or_else(|| panic!("{p}")).id.clone());
    cx.update(|cx| cx.set_global(store.clone()));
    let (s, path) = (store.clone(), dir.join(rel(0)));
    let (editor, cx) = crate::design::kit::test_window(cx, move |window, cx| cx.new(|cx| {
        let doc = match &id { Some(i) => s.load_for_edit(i, false).unwrap(), None => fdl_core::markdown::parse_file(&format!("# {}\n", ago(0)), &ago(0).to_string(), None) };
        let mut e = Editor::new(doc.clone(), 0, None, window, cx);
        (e.markdown, e.core.markdown) = (true, true);
        match id { Some(i) => e.doc_id = i, None => e.draft = Some(crate::editor::view::Draft { day: ago(0), path, top, was: doc }) }
        e
    }));
    cx.simulate_resize(size(px(900.), px(700.)));
    let mut v = Shown { dir, store, editor, cx };
    v.settle();
    v
}

impl Shown {
    fn draw(&mut self) { self.cx.update(|window, cx| { window.refresh(); window.draw(cx).clear(cx); }); }
    fn settle(&mut self) { for _ in 0..6 { self.draw(); self.cx.run_until_parked(); } self.draw(); }
    fn edit<R>(&mut self, f: impl FnOnce(&mut Editor, &mut Window, &mut Context<Editor>) -> R) -> R { let e = self.editor.clone(); let r = self.cx.update(|window, cx| e.update(cx, |e, cx| f(e, window, cx))); self.settle(); r }
    fn days(&mut self) -> Vec<String> { self.edit(|e, _, _| e.days.as_ref().map(|d| d.rows.iter().map(|r| r.day.to_string()).collect()).unwrap_or_default()) }
    fn active(&mut self) -> Option<String> { self.edit(|e, _, _| e.day_active().map(|x| x.day.day.to_string())) }
    fn id(&mut self, n: i64) -> String { self.edit(move |e, _, _| e.days.as_ref().unwrap().rows.iter().find(|r| r.day == ago(n)).unwrap().id.clone()) }
    fn click_day(&mut self, n: i64) -> Entity<Editor> { let id = self.id(n); self.edit(|e, window, cx| e.edit_day(&id, For::Caret(None), window, cx)); self.edit(|e, _, _| e.days.as_ref().unwrap().edits[&id].editor.clone()) }
    fn types(&mut self, ed: &Entity<Editor>, text: &str) { self.cx.update(|window, cx| ed.update(cx, |e, cx| { e.core.insert_text(text); e.changed(window, cx) })); self.settle(); }
    fn wait(&mut self, secs: u64) { self.cx.executor().advance_clock(Duration::from_secs(secs)); self.settle(); }
    fn file(&self, rel: &str) -> String { std::fs::read_to_string(self.dir.join(rel)).unwrap() }
}

/// The older days are under today's, the newest first, those without a note left out; only those near the view are
/// read, and showing and scrolling them changes no file, makes none, and leaves the caret in today's.
#[gpui::test]
fn older_days_go_on_under_todays(cx: &mut TestAppContext) {
    let days: Vec<i64> = (0..40).filter(|n| n % 3 != 1).collect();
    let mut v = open("under", &days, Some(&rel(0)), &[("pages/A.md", "a\n"), ("dailynotes/notes.md", "no day\n")], cx);
    let before = tree(&v.dir);
    let want: Vec<String> = days[1..].iter().map(|n| ago(*n).to_string()).collect();
    assert_eq!(v.days(), want);
    let read = v.edit(|e, _, _| e.days.as_ref().unwrap().bodies.len());
    assert!((2..15).contains(&read), "{read} read");
    v.edit(|e, window, cx| window.focus(&e.focus, cx));
    for _ in 0..30 { v.edit(|e, _, cx| { e.list.scroll_by(px(400.)); cx.notify() }); assert_eq!(v.active(), None, "scrolling chooses no day"); }
    let last = v.edit(|e, _, _| { let d = e.days.as_ref().unwrap(); (d.bodies.len(), d.live.len(), d.live.contains_key(&d.rows.last().unwrap().id)) });
    assert!(last.0 == want.len() && last.1 <= LIVE + 4 && last.2, "{last:?}");
    let e = v.editor.clone();
    v.cx.update(|window, cx| { assert!(e.read(cx).focus.is_focused(window)); assert!(!e.read(cx).core.doc.plain_text().contains("Note 2")); });
    v.wait(3);
    assert_eq!(tree(&v.dir), before);
}

/// One day at a time is written in, chosen by a press or a key and by nothing else; each is saved to its own file and
/// undone in its own history.
#[gpui::test]
fn a_day_pressed_is_the_one_written_in(cx: &mut TestAppContext) {
    let mut v = open("one", &[0, 1, 2, 5], Some(&rel(0)), &[], cx);
    let two = v.click_day(2);
    assert_eq!(v.active(), Some(ago(2).to_string()));
    v.types(&two, " typed");
    v.wait(1);
    assert_eq!(v.file(&rel(2)), note(2).replace("task 2", "task 2 typed"));
    // away from it: it stays the one, and the keys still reach it
    v.edit(|e, _, cx| { e.list.scroll_by(px(900.)); cx.notify() });
    assert_eq!(v.active(), Some(ago(2).to_string()));
    v.types(&two, "!");
    // another: the first is saved at once, and is not written in any more
    let one = v.click_day(1);
    assert_eq!((v.active(), v.file(&rel(2))), (Some(ago(1).to_string()), note(2).replace("task 2", "task 2 typed!")));
    v.types(&one, " too");
    v.edit(|e, window, cx| e.leave_days(window, cx));
    assert_eq!((v.active(), v.file(&rel(1))), (None, note(1).replace("task 1", "task 1 too")));
    // undone in one, the others stay
    v.click_day(2);
    v.cx.update(|window, cx| two.update(cx, |e, cx| { while e.core.undo() {} e.changed(window, cx) }));
    v.wait(1);
    assert_eq!((v.file(&rel(2)), v.file(&rel(1)), v.file(&rel(0)), v.file(&rel(5))), (note(2), note(1).replace("task 1", "task 1 too"), note(0), note(5)));
    // by the keys: older, older, back up to today's
    v.edit(|e, window, cx| e.leave_days(window, cx));
    let mut went = vec![];
    for back in [true, true, true, true, false, false, false, false] { let moved = v.edit(|e, window, cx| e.step_stream(back, window, cx)); went.push((moved, v.active())); }
    let at = |n: i64| Some(ago(n).to_string());
    assert_eq!(went, [(true, at(1)), (true, at(2)), (true, at(5)), (false, at(5)), (true, at(2)), (true, at(1)), (true, None), (false, None)]);
}

/// The caret has no title to go to in a day: at its start ↑ stays, and ⌘A and Delete leave the file its name.
#[gpui::test]
fn a_days_name_is_out_of_reach(cx: &mut TestAppContext) {
    let mut v = open("name", &[0, 1], Some(&rel(0)), &[], cx);
    let ed = v.click_day(1);
    let title = v.cx.update(|_, cx| { let e = ed.read(cx); (e.core.units()[0].id == crate::editor::core::TITLE, e.core.doc.title.text.clone()) });
    assert_eq!(title, (false, ago(1).to_string()));
    v.cx.update(|window, cx| ed.update(cx, |e, cx| { e.core.sel.head = Pos::new(crate::editor::core::TITLE, 0); e.core.sel.anchor = e.core.sel.head; e.core.fix_selection(); e.core.insert_text("x"); e.changed(window, cx) }));
    v.wait(1);
    assert_eq!((v.file(&rel(1)), v.days()), (note(1).replacen("# ", "# x", 1), vec![ago(1).to_string()]));
}

/// A task ticked in a day only shown is ticked in its note, and the caret stays in today's.
#[gpui::test]
fn a_task_is_ticked_in_its_day(cx: &mut TestAppContext) {
    let mut v = open("tick", &[0, 1], Some(&rel(0)), &[], cx);
    let id = v.id(1);
    v.edit(|e, window, cx| { let ed = e.days.as_ref().unwrap().live[&id].editor.clone(); ed.update(cx, |e, cx| { let b = e.core.doc.blocks.last().unwrap().id; e.core.toggle_todo(b); e.changed_preserving_viewport(window, cx) }) });
    v.wait(1);
    assert_eq!((v.file(&rel(1)), v.active()), (note(1).replace("[ ]", "[x]"), None));
}

/// Another program's change shows in a day read already; one made while the day is written in is merged; a day that
/// comes or goes does so where it belongs.
#[gpui::test]
fn days_follow_the_disk(cx: &mut TestAppContext) {
    let mut v = open("follow", &[0, 1, 4], Some(&rel(0)), &[], cx);
    let write = |v: &mut Shown, n: i64, t: &str| { std::fs::write(v.dir.join(rel(n)), t).unwrap(); v.store.list(); v.settle(); };
    write(&mut v, 1, &note(1).replace("Note 1.", "Note 1, theirs."));
    let id = v.id(1);
    let shown = v.edit(|e, _, cx| e.days.as_ref().unwrap().live[&id].editor.read(cx).core.doc.plain_text());
    assert!(shown.contains("Note 1, theirs."), "{shown}");
    let ed = v.click_day(1);
    v.types(&ed, " mine");
    write(&mut v, 1, &note(1).replace("Note 1.", "Note 1, theirs again."));
    v.wait(2);
    assert_eq!(v.file(&rel(1)), note(1).replace("Note 1.", "Note 1, theirs again.").replace("task 1", "task 1 mine"));
    let at = ago(3);
    std::fs::create_dir_all(v.dir.join(rel(3)).parent().unwrap()).unwrap();
    write(&mut v, 3, "");
    std::fs::remove_file(v.dir.join(rel(4))).unwrap();
    v.store.list();
    v.settle();
    assert_eq!((v.days(), v.active()), (vec![ago(1).to_string(), at.to_string()], Some(ago(1).to_string())));
    // an empty note is written in too
    let ed = v.click_day(3);
    v.types(&ed, "first");
    v.wait(1);
    assert_eq!(v.file(&rel(3)), "first\n");
}

/// The draft of today has them too, and nothing is written for it; another page, a day opened by itself and the
/// setting off have none.
#[gpui::test]
fn only_todays_page_has_them(cx: &mut TestAppContext) {
    let mut v = open("draft", &[1, 2], None, &[("topics/A.md", "")], cx);
    let before = tree(&v.dir);
    assert_eq!(v.days(), [ago(1).to_string(), ago(2).to_string()]);
    v.wait(3);
    assert_eq!(tree(&v.dir), before);
    crate::prefs::set_day_stream(false);
    v.settle();
    assert!(v.days().is_empty());
    crate::prefs::set_day_stream(true);
    let mut v = open("other", &[0, 1, 2], Some("topics/A.md"), &[("topics/A.md", "")], cx);
    assert!(v.days().is_empty());
    let mut v = open("yesterday", &[0, 1, 2], Some(&rel(1)), &[], cx);
    assert!(v.days().is_empty());
}

/// Files dropped on a vault's page: any kind, copied to its folder under the note's name, linked after the line they
/// were dropped on; undo takes the links and leaves the files. In an older day they get that day's name.
#[gpui::test]
fn files_dropped_go_to_the_vaults_folder(cx: &mut TestAppContext) {
    let mut v = open("drop", &[0, 1], Some(&rel(0)), &[("attachments/here.pdf", "here"), ("pages/Plain.md", "- item\n")], cx);
    let out = fdl_core::vfs::TestDir::new("quiet-days-from");
    let file = |n: &str, b: &[u8]| { std::fs::write(out.join(n), b).unwrap(); out.join(n) };
    let mut png = std::io::Cursor::new(vec![]);
    image::RgbaImage::new(2, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let drop = [file("Plan.docx", b"docx"), file("Numbers.xlsx", b"xlsx"), file("shot.png", png.get_ref()), v.dir.join("attachments/here.pdf")];
    let (d, before) = (ago(0), tree(&v.dir));
    v.edit(|e, window, cx| { e.core.sel = Selection::caret(Pos::new(e.core.doc.blocks[1].id, 7)); e.drop_file_paths(&drop, window, cx) });
    assert!(tree(&v.dir).keys().filter(|k| !before.contains_key(*k)).eq([format!("attachments/{d}-Numbers.xlsx"), format!("attachments/{d}-Plan.docx"), format!("attachments/{d}-shot.png")].iter()));
    let text = |v: &mut Shown| { let id = v.editor.read_with(&v.cx, |e, _| e.doc_id.clone()); let doc = v.editor.read_with(&v.cx, |e, _| e.core.doc.clone()); v.store.save(&id, &doc).unwrap(); v.file(&rel(0)) };
    let links = format!("![[{d}-Plan.docx]]\n\n![[{d}-Numbers.xlsx]]\n\n![[{d}-shot.png]]\n\n![[here.pdf]]\n");
    let now = text(&mut v);
    assert_eq!(now.replace("\n\n", "\n"), note(0).replace("Note 0.\n", &format!("Note 0.\n\n{links}")).replace("\n\n", "\n"), "{now}");
    let kinds: Vec<_> = v.editor.read_with(&v.cx, |e, _| e.core.doc.blocks[2..6].iter().map(|b| (b.file_embed().is_some(), matches!(b.kind, BlockKind::Image { .. }))).collect());
    assert_eq!(kinds, [(true, false), (true, false), (false, true), (true, false)]);
    v.edit(|e, window, cx| { e.core.undo(); e.changed(window, cx) });
    assert!(!text(&mut v).contains("![[") && v.dir.join(format!("attachments/{d}-Plan.docx")).is_file());
    // on an empty line, at the end or as the whole of a page: in its place
    v.edit(|e, window, cx| { let last = e.core.doc.blocks.last().unwrap().id; let line = e.core.ensure_paragraph_after(last); e.core.sel = Selection::caret(Pos::new(line, 0)); e.changed(window, cx); e.drop_file_paths(&drop[3..], window, cx) });
    assert_eq!(text(&mut v), format!("{}\n![[here.pdf]]\n", note(0)));
    v.edit(|e, window, cx| { let one = Document { blocks: vec![Block::text("")], ..e.core.doc.clone() }; e.receive_document(&Core::new(one), cx); let at = e.core.doc.blocks[0].id; e.attach(e.attachments(cx).unwrap(), vec![super::super::attach::Given::File(drop[3].clone())], Some((at, super::super::core::DropPlace::After)), window, cx) });
    assert_eq!(text(&mut v), "![[here.pdf]]\n");
    // in the day before, at its caret, under its task
    let ed = v.click_day(1);
    v.cx.update(|window, cx| ed.update(cx, |e, cx| { let to = e.attachments(cx).unwrap(); e.attach(to, vec![super::super::attach::Given::File(out.join("Plan.docx"))], None, window, cx) }));
    v.wait(2);
    assert_eq!(v.file(&rel(1)), format!("{}    ![[{}-Plan.docx]]\n", note(1), ago(1)));
    let id = v.id(1);
    assert_eq!(v.store.load(&id).unwrap().blocks.last().unwrap().children[0].file_embed(), Some(format!("{}-Plan.docx", ago(1)).as_str()), "read back under the task");
    assert!(!tree(&v.dir).keys().any(|k| k.contains(".assets")));
}
