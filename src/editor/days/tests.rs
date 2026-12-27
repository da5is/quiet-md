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
        match id { Some(i) => e.doc_id = i, None => e.draft = Some(crate::editor::view::Draft { day: ago(0), path, top, was: doc, made: None }) }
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

/// A day OneDrive made a conflict copy of says so, and the copy is no day of its own.
#[gpui::test]
fn a_day_says_it_has_a_conflict_copy(cx: &mut TestAppContext) {
    let copy = rel(2).replace(".md", "-LAPTOP.md");
    let mut v = open("copy", &[0, 1, 2], Some(&rel(0)), &[(&copy, &format!("{}only there\n", note(2)))], cx);
    assert_eq!(v.days(), [ago(1).to_string(), ago(2).to_string()]);
    let two = v.id(2);
    let of = v.store.list().iter().find(|e| e.meta.rel == copy).unwrap().id.clone();
    v.edit(|e, _, _| assert_eq!(e.days.as_ref().unwrap().copies, HashMap::from([(two.clone(), vec![(copy.clone(), Some(of.clone()))])])));
    assert!(crate::editor::topic::DRAWN.with(|d| d.borrow().contains_key("day-copy 0")));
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

thread_local! { static TAB: std::cell::RefCell<Option<Entity<Editor>>> = const { std::cell::RefCell::new(None) }; }
/// Files dropped on an older day that is only shown go into its note, where they land.
#[gpui::test]
fn files_dropped_on_an_older_day_are_its_own(cx: &mut TestAppContext) {
    let mut v = open("dropday", &[0, 1], Some(&rel(0)), &[], cx);
    let out = fdl_core::vfs::TestDir::new("quiet-days-from-out");
    std::fs::write(out.join("Plan.docx"), "docx").unwrap();
    let (e, id) = (v.editor.clone(), v.id(1));
    let p = v.cx.update(|_, cx| { let ed = e.read(cx).day_editor(&id).unwrap(); let e = ed.read(cx); let id = e.core.units().iter().find(|u| e.core.text_of(u.id).is_some_and(|t| t.text.contains("Note 1."))).unwrap().id; let b = e.block_bounds.borrow()[&id]; gpui::point(b.left() + px(20.), b.bottom() - px(3.)) });
    v.cx.simulate_event(gpui::FileDropEvent::Entered { position: p, paths: gpui::ExternalPaths([out.join("Plan.docx")].into_iter().collect()) });
    v.cx.simulate_event(gpui::FileDropEvent::Submit { position: p });
    v.settle();
    v.wait(2);
    assert_eq!((v.file(&rel(1)), v.file(&rel(0))), (note(1).replace("Note 1.\n", &format!("Note 1.\n![[{}-Plan.docx]]\n", ago(1))), note(0)));
}

/// The day's own page in a tab, as `Workspace` answers for it.
struct Tab;
impl Tab {
    fn set(tab: &Entity<Editor>) -> Tab {
        fn it(id: &str, cx: &App) -> Vec<Entity<Editor>> { TAB.with(|t| t.borrow().clone()).into_iter().filter(|e| e.read(cx).doc_id == id).collect() }
        static HOST: linked::Host = linked::Host {
            // (behind another: the one in front looks at its file itself)
            showing: |_, _| vec![], behind: |id, cx| it(id, cx),
            mirror: |id, c, cx| for e in it(id, cx) { e.update(cx, |e, cx| e.receive_document(c, cx)) },
            merged: |id, m, cx| if let Some(d) = &m.doc { for e in it(id, cx).into_iter().chain(linked::editors(id, None)) { e.update(cx, |e, cx| e.receive_external(d, cx)) } },
            bars: |_, _| {}, save: |_, _| true, pick: |_, _, _, _, _| {}, copies: |_, _| {}, kept: |_, _| {},
        };
        TAB.with(|t| *t.borrow_mut() = Some(tab.clone()));
        linked::TEST_HOST.set(Some(&HOST));
        Tab
    }
}
impl Drop for Tab { fn drop(&mut self) { linked::TEST_HOST.set(None); TAB.with(|t| *t.borrow_mut() = None); } }

/// One day in the stream, as a card and in a tab is one document: each has what is typed in the others, a change made
/// outside reaches all three, and a card whose section is deleted there takes nothing of the day with it.
#[gpui::test]
fn a_day_in_the_stream_a_card_and_a_tab_is_one(cx: &mut TestAppContext) {
    let page = "Before.\n## [[Plan]] talk\nsaid *this*\n\n\n## Other\n* one\n";
    let mut v = open("three", &[0, 1], Some(&rel(0)), &[], cx);
    std::fs::write(v.dir.join(rel(1)), page).unwrap();
    v.store.list();
    v.settle();
    let id = v.id(1);
    let (s, i) = (v.store.clone(), id.clone());
    let tab = v.cx.update(|window, cx| { let doc = s.load_for_edit(&i, false).unwrap(); cx.new(|cx| { let mut e = Editor::new(doc, 0, None, window, cx); (e.markdown, e.core.markdown, e.doc_id) = (true, true, i); e }) });
    let _tab = Tab::set(&tab);
    let day = v.click_day(1);
    let key = { let doc = day.read_with(&v.cx, |e, _| e.core.doc.clone()); let at = doc.blocks.iter().position(|b| b.text.text.contains("talk")).unwrap(); fdl_core::sections::scope_at(&doc, &[], at as u32).unwrap().0 };
    let i = id.clone();
    let card = v.cx.update(|window, cx| { let peer = Some(day.clone()); linked::open_scope(&i, &key, 0, peer, window, cx).unwrap() });
    let text = |v: &Shown, e: &Entity<Editor>| e.read_with(&v.cx, |e, _| e.core.whole().plain_text());
    let put = |v: &mut Shown, e: &Entity<Editor>, after: &str, t: &str| {
        let i = id.clone();
        v.cx.update(|window, cx| { e.update(cx, |e, cx| { let (b, n) = e.core.doc.blocks.iter().find_map(|b| Some((b.id, b.text.text.find(after)? + after.len()))).unwrap(); e.core.sel = Selection::caret(Pos::new(b, n)); e.core.insert_text(t); e.changed(window, cx) }); });
        // (the stream's day tells the others itself)
        if *e != day { let e = e.clone(); v.cx.update(|_, cx| linked::mirror(&i, &e, cx)); }
        v.settle();
    };
    put(&mut v, &card, "said ", "at noon ");
    put(&mut v, &day, "Before", " all");
    for e in [&tab, &day, &card] { let t = text(&v, e); assert!(t.contains("Before all.") && t.contains("said at noon this"), "{t}"); }
    v.wait(1);
    let now = page.replace("Before", "Before all").replace("said ", "said at noon ");
    assert_eq!(v.file(&rel(1)), now);
    // outside, while something is typed in the card
    put(&mut v, &card, "noon", " sharp");
    std::fs::write(v.dir.join(rel(1)), now.replace("* one", "* one, theirs")).unwrap();
    let i = id.clone();
    v.cx.update(|_, cx| linked::look(&i, cx));
    v.settle();
    let now = now.replace("noon", "noon sharp").replace("* one", "* one, theirs");
    assert_eq!(v.file(&rel(1)), now);
    for e in [&tab, &day, &card] { let t = text(&v, e); assert!(t.contains("noon sharp") && t.contains("one, theirs"), "{t}"); }
    // the section goes outside, with something typed in it and in the day
    put(&mut v, &card, "sharp", " mine");
    put(&mut v, &day, "Before all", " day");
    std::fs::write(v.dir.join(rel(1)), "Before all.\n## Other\n* one, theirs\n").unwrap();
    v.wait(2);
    let i = id.clone();
    v.cx.update(|_, cx| linked::look(&i, cx));
    v.settle();
    assert_eq!(v.file(&rel(1)), "Before all day.\n## Other\n* one, theirs\n");
    card.read_with(&v.cx, |e, _| assert!(e.core.scope_lost().is_some() && e.core.only_here() && e.core.doc.plain_text().contains("sharp mine")));
    for e in [&tab, &day] { let t = text(&v, e); assert!(t.contains("Before all day.") && !t.contains("mine"), "{t}"); }
    // the views go one by one: the page is let go of with the last
    v.edit(|e, window, cx| e.leave_days(window, cx));
    let i = id.clone();
    v.cx.update(|_, cx| linked::close(&i, &card, cx));
    std::fs::write(v.dir.join(rel(1)), "Before all day.\n## Other\n* two\n").unwrap();
    assert!(v.store.with(Some(&id), |s| Ok(s.changed_outside(&id))).unwrap(), "still known for the tab and the day");
}

/// A day whose note is deleted while something typed there is not saved: that is in a recovery copy, or comes back as the note.
#[gpui::test]
fn a_day_deleted_while_typed_in_loses_nothing(cx: &mut TestAppContext) {
    let mut v = open("deleted", &[0, 1, 2], Some(&rel(0)), &[], cx);
    let id = v.id(1);
    let ed = v.click_day(1);
    v.types(&ed, " mine");
    std::fs::remove_file(v.dir.join(rel(1))).unwrap();
    v.store.list();
    v.wait(3);
    v.edit(|e, window, cx| e.leave_days(window, cx));
    v.wait(3);
    let file = std::fs::read_to_string(v.dir.join(rel(1))).unwrap_or_default();
    let mut copies = vec![];
    v.store.each(|s| copies.extend(fdl_core::vfs::read_dir(s.copies_folder()).into_iter().flatten().flatten().map(|e| fdl_core::vfs::read_to_string(e.path()).unwrap())));
    let kept = copies.iter().any(|t| t.contains("task 1 mine"));
    let shown = v.edit(|e, _, cx| e.days.as_ref().unwrap().edits.get(&id).is_some_and(|d| d.editor.read(cx).core.doc.plain_text().contains("task 1 mine")));
    assert!(file.contains("task 1 mine") || kept || shown, "file {file:?}");
    assert_eq!(v.file(&rel(2)), note(2));
}

/// A day of more than 4 MB open in a tab that has only its first part yet: the stream's editor has all of it, and saving cuts nothing off.
#[gpui::test]
fn a_long_day_beside_a_tab_with_only_its_first_part(cx: &mut TestAppContext) {
    let long: String = (0..3000).map(|i| format!("## Part {i}\n\n{}\n\n", "Some words of a paragraph that goes on for a while. ".repeat(28))).collect();
    let page = format!("Short one.\n\n{long}## The end\n\nlast words\n");
    assert!(page.len() > 4 << 20);
    let mut v = open("long", &[0, 1], Some(&rel(0)), &[], cx);
    std::fs::write(v.dir.join(rel(1)), &page).unwrap();
    v.store.list();
    let id = v.store.list().iter().find(|e| e.meta.rel == rel(1)).unwrap().id.clone();
    let read = v.store.markdown_load(&id).unwrap().run().unwrap();
    let (doc, rest) = v.store.finish_markdown_load(&id, read, false, false).unwrap();
    let (rest, first) = (rest.expect("in two parts"), doc.blocks.clone());
    let i = id.clone();
    let tab = v.cx.update(|window, cx| cx.new(|cx| { let mut e = Editor::new(doc, 0, None, window, cx); (e.markdown, e.core.markdown, e.doc_id, e.rest) = (true, true, i, Some((rest, first))); e }));
    let _tab = Tab::set(&tab);
    let i = id.clone();
    let day = v.cx.update(|window, cx| { let peer = linked::peer(&i, cx); linked::open_beside(&i, peer, window, cx).unwrap() });
    v.cx.update(|window, cx| { day.update(cx, |e, cx| { let b = e.core.doc.blocks[0].id; e.core.sel = Selection::caret(Pos::new(b, 5)); e.core.insert_text(" and typed"); e.changed(window, cx) }); linked::mirror(&id, &day, cx); assert!(linked::save(&id, &day, cx).is_some()); });
    assert!(v.file(&rel(1)) == page.replacen("Short one", "Short and typed one", 1), "{} bytes of {}", v.file(&rel(1)).len(), page.len());
    v.cx.update(|_, cx| for e in [&tab, &day] { assert!(e.read(cx).core.doc.plain_text().ends_with("last words")); });
}

/// What was typed in a view of all of the page that is gone before its save is the tab's behind: a look at the file saves it, and doesn't put the file's text in its place.
#[gpui::test]
fn what_a_closed_day_left_to_a_tab_behind_is_saved(cx: &mut TestAppContext) {
    let mut v = open("left", &[0, 1], Some(&rel(0)), &[], cx);
    let id = v.id(1);
    let (s, i) = (v.store.clone(), id.clone());
    let tab = v.cx.update(|window, cx| { let doc = s.load_for_edit(&i, false).unwrap(); cx.new(|cx| { let mut e = Editor::new(doc, 0, None, window, cx); (e.markdown, e.core.markdown, e.doc_id) = (true, true, i); e }) });
    let _tab = Tab::set(&tab);
    let peer = Some(tab.clone());
    let (day, other) = v.cx.update(|window, cx| (linked::open_beside(&id, peer.clone(), window, cx).unwrap(), linked::open_beside(&id, peer, window, cx).unwrap()));
    v.cx.update(|window, cx| {
        linked::close(&id, &other, cx);
        day.update(cx, |e, cx| { let b = e.core.doc.blocks.iter().find(|b| b.text.text.starts_with("Note")).unwrap(); e.core.sel = Selection::caret(Pos::new(b.id, 4)); e.core.insert_text(" typed"); e.changed(window, cx) });
        linked::mirror(&id, &day, cx);
        linked::close(&id, &day, cx);
        // (a card of the page is there still, which is who looks)
        let doc = tab.read(cx).core.doc.clone();
        let at = doc.blocks.iter().position(|b| matches!(b.kind, BlockKind::Heading { .. })).unwrap();
        let card = linked::open_scope(&id, &fdl_core::sections::scope_at(&doc, &[], at as u32).unwrap().0, 0, Some(tab.clone()), window, cx).unwrap();
        std::fs::write(v.dir.join(rel(1)), format!("{}\nand theirs\n", note(1))).unwrap();
        linked::look(&id, cx);
        assert!(tab.read(cx).core.doc.plain_text().contains("Note typed 1."));
        linked::close(&id, &card, cx);
    });
    assert_eq!(v.file(&rel(1)), format!("{}\nand theirs\n", note(1).replace("Note", "Note typed")));
}
