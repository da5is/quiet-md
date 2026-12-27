use super::{AT_ONCE, BODIES, Editor, EditorEvent, Filter, Kind, LIVE, Pane, Row, Say, What, list};
use gpui::{AppContext as _, Context, Entity, TestAppContext, VisualTestContext, Window, px, size};
use crate::shared_store::SharedStore;
use fdl_core::store::Store;
use fdl_core::top_folders::TopFolders;
use std::collections::BTreeMap;
use std::path::Path;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/crates/core/tests/fixtures/vault-routing");

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() { let (a, b) = (e.path(), to.join(e.file_name())); if a.is_dir() { copy(&a, &b) } else { std::fs::copy(&a, &b).unwrap(); } }
}
fn tree(dir: &Path) -> BTreeMap<std::path::PathBuf, Vec<u8>> {
    fn walk(d: &Path, out: &mut BTreeMap<std::path::PathBuf, Vec<u8>>) { for e in std::fs::read_dir(d).unwrap().flatten() { let p = e.path(); if p.is_dir() { walk(&p, out) } else { let b = std::fs::read(&p).unwrap(); out.insert(p, b); } } }
    let mut out = BTreeMap::new();
    walk(dir, &mut out);
    out
}

struct Shown { dir: fdl_core::vfs::TestDir, store: SharedStore, editor: Entity<Editor>, cx: VisualTestContext }

/// Page `rel` of a vault made by `make`, open in a window.
fn open(name: &str, make: impl FnOnce(&Path), rel: &str, cx: &mut TestAppContext) -> Shown {
    let dir = fdl_core::vfs::TestDir::new(&format!("quiet-topic-{name}"));
    make(&dir);
    let mut tops = TopFolders::transient();
    tops.add(&dir).unwrap();
    let mut store = SharedStore::with_top_folders(tops);
    let id = id_of(&mut store, rel);
    cx.update(|cx| cx.set_global(store.clone()));
    let (s, i) = (store.clone(), id.clone());
    let (editor, cx) = crate::design::kit::test_window(cx, move |window, cx| cx.new(|cx| {
        let mut e = Editor::new(s.load(&i).unwrap(), 0, None, window, cx);
        (e.markdown, e.core.markdown, e.doc_id) = (true, true, i.clone());
        e
    }));
    cx.simulate_resize(size(px(1000.), px(900.)));
    let mut v = Shown { dir, store, editor, cx };
    v.settle();
    v
}
fn id_of(store: &mut SharedStore, rel: &str) -> String { store.list().iter().find(|e| e.meta.rel == rel).unwrap_or_else(|| panic!("{rel}")).id.clone() }

impl Shown {
    fn draw(&mut self) { self.cx.update(|window, cx| { window.refresh(); window.draw(cx).clear(cx); }); }
    /// Frames until what was asked for on other threads is here and drawn.
    fn settle(&mut self) { for _ in 0..6 { self.draw(); self.cx.run_until_parked(); } self.draw(); }
    fn pane<R>(&mut self, f: impl FnOnce(&Pane) -> R) -> R { let e = self.editor.clone(); self.cx.update(|_, cx| f(e.read(cx).topic.as_ref().expect("a topic"))) }
    fn edit(&mut self, f: impl FnOnce(&mut Editor, &mut Window, &mut Context<Editor>)) { let e = self.editor.clone(); self.cx.update(|window, cx| e.update(cx, |e, cx| f(e, window, cx))); self.settle(); }
    /// Every card listed, by its page and heading or item.
    fn cards(&mut self) -> Vec<String> { self.pane(|p| p.rows.iter().filter_map(|r| if let Kind::Sent(Row::Card { card, .. }) = r.kind { let c = &p.cards[card]; Some(format!("{}: {}", list::stem(&c.source), c.route.scope.text)) } else { None }).collect()) }
    /// What the cards drawn now show, by the same.
    fn drawn(&mut self) -> Vec<(String, String)> {
        let e = self.editor.clone();
        self.cx.update(|_, cx| {
            let p = e.read(cx).topic.as_ref().unwrap();
            p.rows.iter().filter_map(|r| { let l = p.live.get(&r.id).filter(|l| l.used == p.frame)?; let c = p.card(r.id)?; Some((format!("{}: {}", list::stem(&c.source), c.route.scope.text), l.editor.read(cx).core.doc.plain_text())) }).collect()
        })
    }
    fn write(&mut self, rel: &str, text: &str) { std::fs::create_dir_all(self.dir.join(rel).parent().unwrap()).unwrap(); std::fs::write(self.dir.join(rel), text).unwrap(); self.store.list(); self.settle(); }
}

/// An empty topic shows every section once, each drawn from its page by the page's own renderer; it
/// is filtered, follows a change made outside and one made here, and stays the empty file it was.
#[gpui::test]
fn an_empty_topic_shows_its_sections_and_stays_empty(cx: &mut TestAppContext) {
    let mut v = open("alpha", |d| copy(Path::new(FIXTURE), d), "topics/Alpha.md", cx);
    let before = tree(&v.dir);
    let all = v.cards();
    assert_eq!((all.len(), v.pane(|p| p.keys.len())), (15, 20), "{all:?}");
    assert_eq!(&all[..3], ["2026-01-07: Alpha", "2026-01-06: Alpha in a list item", "2026-01-05: Alpha"]);
    // Only those near the view are read and drawn.
    let drawn = v.drawn();
    assert!(drawn.len() >= 3 && drawn.len() < 15, "{}", drawn.len());
    assert_eq!(drawn[1].1, "Alpha in a list item\nits first child\nits second child");
    assert!(drawn[2].1.contains("Kick-off with the made-up team.") && drawn[2].1.contains("Book the room") && !drawn[2].1.contains("Both topics share"));
    // The document has none of it, and nothing was changed.
    let e = v.editor.clone();
    v.cx.update(|_, cx| assert!(e.read(cx).core.doc.plain_text().is_empty() && !e.read(cx).core.dirty && e.read(cx).items.len() > 15));

    // Filters: a page, then words of the sections, both sides.
    let beta = What::Page { path: "topics/Beta Plan.md".into(), id: String::new() };
    v.edit(|e, _, cx| e.add_topic_filter(beta.clone(), false, cx));
    let only = v.cards();
    v.edit(|e, _, cx| e.set_topic_view(|v| v.filters[0].not = true, cx));
    let not = v.cards();
    assert!(!only.is_empty() && only.contains(&"2026-01-05: Alpha - Beta Plan".to_string()) && only.iter().all(|c| !not.contains(c)));
    assert_eq!((only.len() + not.len(), v.pane(|p| p.kept)), (15, (not.len(), 15)));
    v.edit(|e, _, cx| e.set_topic_view(|v| v.filters = vec![Filter { what: What::Words("made-UP team".into()), not: false }], cx));
    assert_eq!(v.cards(), ["2026-01-05: Alpha"], "words of the section, not of its heading");
    // Remembered on this computer, by the page.
    let id = v.editor.read_with(&v.cx, |e, _| e.doc_id.clone());
    assert_eq!(v.store.with(Some(&id), |s: &mut Store| Ok(s.topic_view(&id).filters.len())).unwrap(), 1);
    v.edit(|e, _, cx| e.set_topic_view(|v| v.filters.clear(), cx));

    // Written outside: the new section leads, the one changed shows its new words.
    v.write("dailynotes/2026-02/2026-02-01.md", "## [[Alpha]] later\n\nFrom another program.\n");
    let six = std::fs::read_to_string(v.dir.join("dailynotes/2026-01/2026-01-06.md")).unwrap();
    v.write("dailynotes/2026-01/2026-01-06.md", &six.replace("its first child", "its changed child"));
    assert_eq!((v.cards().len(), v.cards()[0].as_str()), (16, "2026-02-01: Alpha later"));
    let drawn = v.drawn();
    assert_eq!((drawn[0].1.as_str(), drawn[2].1.as_str()), ("Alpha later\nFrom another program.", "Alpha in a list item\nits changed child\nits second child"));
    // Saved here: at once, with no listing.
    let two = id_of(&mut v.store, "pages/Two titles.md");
    let mut doc = v.store.load_for_edit(&two, false).unwrap();
    doc.blocks.remove(0);
    v.store.save(&two, &doc).unwrap();
    v.settle();
    assert_eq!(v.cards().len(), 15);

    let after = tree(&v.dir);
    assert_eq!(after[&v.dir.join("topics/Alpha.md")], b"");
    let changed = after.iter().filter(|(p, b)| before.get(*p) != Some(b)).map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned()).collect::<std::collections::BTreeSet<_>>();
    assert_eq!((changed, before.keys().all(|p| after.contains_key(p))), (["2026-01-06.md".to_string(), "Two titles.md".into(), "2026-02-01.md".into()].into(), true));
}

/// A conflict copy is in no topic, and that is said: on the page something in it is sent to, and on the note it is a copy of.
#[gpui::test]
fn conflict_copies_left_out_are_told_of(cx: &mut TestAppContext) {
    let copy = "dailynotes/2026-01/2026-01-05-LAPTOP.md";
    let mut v = open("copies", |d| copy_all(d), "topics/Alpha.md", cx);
    assert!(v.pane(|p| p.rows.iter().any(|r| r.kind == Kind::Say(Say::Copies))));
    let id = id_of(&mut v.store, copy);
    assert_eq!(v.pane(|p| { let l = p.s.links.as_ref().unwrap(); (l.topic.left_out.clone(), l.ids.get(copy).cloned(), l.copies.clone()) }), (vec![copy.to_string()], Some(id.clone()), vec![]));
    v.edit(|e, _, _| assert!(e.page_copies().is_empty() && e.copies_key() == 0));
    // gone, there is nothing to say
    std::fs::remove_file(v.dir.join(copy)).unwrap();
    v.store.list();
    v.settle();
    assert!(!v.pane(|p| p.rows.iter().any(|r| r.kind == Kind::Say(Say::Copies))));
}

#[gpui::test]
fn a_note_says_it_has_a_conflict_copy(cx: &mut TestAppContext) {
    let copy = "dailynotes/2026-01/2026-01-05-LAPTOP.md";
    let mut v = open("copy-of", |d| copy_all(d), "dailynotes/2026-01/2026-01-05.md", cx);
    let id = id_of(&mut v.store, copy);
    v.edit(|e, _, _| assert!(e.page_copies() == [(copy.to_string(), Some(id.clone()))] && e.copies_key() != 0));
    // its button opens it
    let opened = std::rc::Rc::new(std::cell::RefCell::new(None));
    let (o, e) = (opened.clone(), v.editor.clone());
    let _sub = v.cx.update(|_, cx| cx.subscribe(&e, move |_, ev: &EditorEvent, _| if let EditorEvent::OpenDoc(id, _) = ev { *o.borrow_mut() = Some(id.clone()) }));
    let at = super::DRAWN.with(|d| d.borrow().get("page-copy 0").copied()).expect("a button").center();
    v.cx.simulate_click(at, Default::default());
    assert_eq!(*opened.borrow(), Some(id));
}
fn copy_all(d: &Path) { copy(Path::new(FIXTURE), d) }

/// The rows keep their place, folds and the row the keys are on while sections come above them; an
/// answer the library has moved past is never shown.
#[gpui::test]
fn a_live_change_keeps_the_place(cx: &mut TestAppContext) {
    let mut v = open("place", |d| {
        std::fs::create_dir_all(d.join(".obsidian")).unwrap();
        std::fs::write(d.join(".obsidian/daily-notes.json"), r#"{"folder":"days"}"#).unwrap();
        std::fs::write(d.join("T.md"), "").unwrap();
        std::fs::create_dir_all(d.join("days")).unwrap();
        for i in 1..=28 { std::fs::write(d.join(format!("days/2026-03-{i:02}.md")), format!("## [[T]] of {i}\n\nLine one.\n\nLine two.\n\n- a\n- b\n")).unwrap(); }
    }, "T.md", cx);
    v.edit(|e, _, cx| { e.list.scroll_by(px(1500.)); cx.notify() });
    let top = |v: &mut Shown| { let e = v.editor.clone(); v.cx.update(|_, cx| { let e = e.read(cx); let t = e.list.logical_scroll_top(); let p = e.topic.as_ref().unwrap(); (p.rows[t.item_ix - (e.items.len() - p.rows.len())].id, t.offset_in_item) }) };
    let was = top(&mut v);
    let far = v.pane(|p| p.rows[p.rows.len() - 3].id);
    let id = id_of(&mut v.store, "days/2026-03-01.md");
    v.edit(|e, _, _| { let p = e.topic.as_mut().unwrap(); p.cursor = Some(far); p.s.folded.insert(id.clone()); });
    v.write("days/2026-03-29.md", "## [[T]] new\n\nOn top.\n");
    v.write("days/2026-03-27.md", "No longer.\n");
    assert_eq!(v.cards()[..2], ["2026-03-29: T new", "2026-03-28: T of 28"]);
    assert_eq!((top(&mut v), v.pane(|p| p.s.folded.contains(&id))), (was, true));
    // Two changes, the second before the first is answered: one list, the later.
    std::fs::write(v.dir.join("days/2026-03-30.md"), "## [[T]] first\n").unwrap();
    v.store.list();
    v.draw();
    assert!(v.pane(|p| p.asking && p.next.is_none()));
    std::fs::write(v.dir.join("days/2026-03-30.md"), "## [[T]] second time\n").unwrap();
    v.store.list();
    v.draw();
    assert!(v.pane(|p| p.asking && p.next.is_some()));
    let generation = v.pane(|p| p.generation);
    v.cx.run_until_parked();
    assert_eq!((v.pane(|p| p.generation), v.cards()[0].clone()), (generation + 1, "2026-03-30: T second time".into()), "the first answer was dropped");
}

/// A long list in a section is cut with a count, and shown whole when asked.
#[gpui::test]
fn a_long_list_shows_the_rest_when_asked(cx: &mut TestAppContext) {
    let mut v = open("more", |d| {
        std::fs::create_dir_all(d.join(".obsidian")).unwrap();
        std::fs::write(d.join("T.md"), "").unwrap();
        std::fs::write(d.join("n.md"), format!("- [[T]] list\n{}", (0..12).map(|i| format!("    - item {i}\n")).collect::<String>())).unwrap();
    }, "T.md", cx);
    let shown = v.drawn();
    assert!(shown[0].1.ends_with("item 5") && !shown[0].1.contains("item 6"));
    let (card, part) = { let e = v.editor.clone(); v.cx.update(|_, cx| { let p = e.read(cx).topic.as_ref().unwrap(); let (k, l) = p.live.iter().next().unwrap(); let m = &l.editor.read(cx).flow.as_ref().unwrap().more; assert_eq!((m.len(), m[0].hidden), (1, 6)); (*k, m[0].key) }) };
    v.edit(|e, _, cx| { let ed = e.topic.as_ref().unwrap().live[&card].editor.clone(); ed.update(cx, |_, cx| cx.emit(EditorEvent::ShowMore(part))); });
    assert!(v.drawn()[0].1.ends_with("item 11"));
    // A task in it is not ticked here: the note is where it is edited.
    v.edit(|e, _, cx| { let ed = e.topic.as_ref().unwrap().live[&card].editor.clone(); ed.update(cx, |e, cx| { let b = e.core.doc.blocks[0].id; e.core.block_mut(b).unwrap().text.text.push('!'); cx.emit(EditorEvent::Changed); }); });
    assert!(!v.drawn()[0].1.contains('!'));
}

/// 330 sections: how long until they are listed and the first ones drawn, and a frame while they are
/// scrolled through. Printed with `--nocapture`.
#[gpui::test]
fn three_hundred_cards(cx: &mut TestAppContext) {
    let mut v = open("many", |d| {
        std::fs::create_dir_all(d.join(".obsidian")).unwrap();
        std::fs::write(d.join("T.md"), "").unwrap();
        for i in 0..330 { std::fs::write(d.join(format!("n{i:03}.md")), format!("## [[T]] - [[O{}]]\n\nSome words of note {i}, enough of them that the line is wrapped once or twice in the column.\n\n- one\n    - two\n- three\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```sh\necho {i}\n```\n", i % 9)).unwrap(); }
    }, "T.md", cx);
    assert_eq!(v.cards().len(), 330);
    let mut frames = vec![];
    for _ in 0..240 {
        v.edit_quiet(|e, cx| { e.list.scroll_by(px(300.)); cx.notify() });
        let t = std::time::Instant::now();
        v.draw();
        frames.push(t.elapsed().as_secs_f64() * 1000.);
        v.cx.run_until_parked();
        let (live, bodies) = v.pane(|p| (p.live.len(), p.bodies.len()));
        assert!(live <= LIVE + 16 && bodies <= BODIES + AT_ONCE * 2, "{live} editors, {bodies} sections kept");
    }
    frames.sort_by(f64::total_cmp);
    eprintln!("a frame of 240, 300px on each: median {:.1} ms, 95% {:.1} ms, most {:.1} ms", frames[120], frames[228], frames[239]);
    let t = std::time::Instant::now();
    v.edit(|e, _, cx| e.set_topic_view(|v| v.filters = vec![Filter { what: What::Words("note 32".into()), not: false }], cx));
    eprintln!("every section read for a filter's words, and listed: {:.0} ms", t.elapsed().as_secs_f64() * 1000.);
    assert_eq!(v.cards().len(), 13, "32, 132, 232 and 320 to 329");
}
impl Shown { fn edit_quiet(&mut self, f: impl FnOnce(&mut Editor, &mut Context<Editor>)) { let e = self.editor.clone(); self.cx.update(|_, cx| e.update(cx, |e, cx| f(e, cx))); } }

// ---- a section edited in its card (5.2)

use super::edit::For;
use crate::editor::core::{Pos, Selection};
use crate::editor::linked;

impl Shown {
    fn key(&mut self, card: &str) -> u64 { self.pane(|p| p.rows.iter().find(|r| p.card(r.id).is_some_and(|c| format!("{}: {}", list::stem(&c.source), c.route.scope.text) == card)).unwrap_or_else(|| panic!("no {card}")).id) }
    /// Card `card` with the caret in it.
    fn begin(&mut self, card: &str) -> (u64, Entity<Editor>) {
        let k = self.key(card);
        self.edit(|e, window, cx| e.edit_card(k, For::Caret(None), window, cx));
        let ed = self.pane(|p| { assert_eq!(p.active, Some(k), "the caret is in {card}"); p.edits[&k].editor.clone() });
        (k, ed)
    }
    /// Words typed after `after` in a card's editor.
    fn typed(&mut self, ed: &Entity<Editor>, after: &str, words: &str) {
        self.cx.update(|window, cx| ed.update(cx, |e, cx| {
            let (b, i) = e.core.units().iter().find_map(|u| Some((u.id, e.core.text_of(u.id)?.text.find(after)?))).unwrap_or_else(|| panic!("no {after} in {}", e.core.doc.plain_text()));
            e.core.sel = Selection::caret(Pos::new(b, i + after.len()));
            e.core.insert_text(words);
            e.changed(window, cx);
        }));
        self.draw();
        self.cx.run_until_parked();
    }
    /// The moment before a save passes.
    fn saved(&mut self) { for _ in 0..2 { self.cx.executor().advance_clock(std::time::Duration::from_secs(1)); self.cx.run_until_parked(); } self.settle(); }
    fn leave(&mut self) { self.edit(|e, window, cx| window.focus(&e.focus, cx)); }
    fn file(&self, rel: &str) -> String { std::fs::read_to_string(self.dir.join(rel)).unwrap() }
    fn text(&mut self, ed: &Entity<Editor>) -> String { self.cx.update(|_, cx| ed.read(cx).core.doc.plain_text()) }
    fn days(name: &str, n: u8, cx: &mut TestAppContext) -> Shown {
        open(name, |d| {
            std::fs::create_dir_all(d.join(".obsidian")).unwrap();
            std::fs::write(d.join(".obsidian/daily-notes.json"), r#"{"folder":"days"}"#).unwrap();
            std::fs::write(d.join("T.md"), "").unwrap();
            std::fs::create_dir_all(d.join("days")).unwrap();
            for i in 1..=n { std::fs::write(d.join(format!("days/2026-03-{i:02}.md")), day(i)).unwrap(); }
        }, "T.md", cx)
    }
}
fn day(i: u8) -> String { format!("# Day {i}\n\n## [[T]] of {i}\n\nLine one.\n\n- [ ] task\n\n## Other\n\nElse.\n") }

/// Typed in a card: in its page and nowhere else; the card stays where it is while others come and go, and is
/// the read-only one's place again once left. The topic stays the empty file it was.
#[gpui::test]
fn a_card_is_edited_in_its_page(cx: &mut TestAppContext) {
    let mut v = Shown::days("edit", 6, cx);
    let before = tree(&v.dir);
    let (k, ed) = v.begin("2026-03-05: T of 5");
    assert_eq!(v.text(&ed), "Line one.\ntask", "without its heading");
    v.typed(&ed, "one", " typed");
    assert_eq!(v.file("days/2026-03-05.md"), day(5), "a moment later");
    v.saved();
    assert_eq!(v.file("days/2026-03-05.md"), day(5).replace("one", "one typed"));
    // Another program writes a newer day, and in this one, elsewhere; the caret stays, the card too.
    let at = v.cx.update(|_, cx| ed.read(cx).core.sel);
    v.write("days/2026-03-09.md", "## [[T]] new\n\nOn top.\n");
    v.write("days/2026-03-05.md", &day(5).replace("one", "one typed").replace("Else.", "Else, theirs."));
    assert_eq!(v.cards()[..3], ["2026-03-09: T new", "2026-03-06: T of 6", "2026-03-05: T of 5"]);
    assert!(v.pane(|p| p.active == Some(k) && p.edits[&k].editor == ed));
    v.typed(&ed, "one", ", again");
    v.saved();
    assert_eq!(v.file("days/2026-03-05.md"), day(5).replace("one", "one, again typed").replace("Else.", "Else, theirs."));
    assert_ne!(at, v.cx.update(|_, cx| ed.read(cx).core.sel));
    // Left at once after a letter: saved then, not after its moment.
    v.typed(&ed, "again", "!");
    v.leave();
    assert!(v.file("days/2026-03-05.md").contains("again! typed") && v.pane(|p| p.active.is_none()));
    // Every other file as it was.
    let after = tree(&v.dir);
    let changed: Vec<_> = after.iter().filter(|(p, b)| before.get(*p) != Some(b)).map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(changed, ["2026-03-05.md", "2026-03-09.md"]);
    assert_eq!(after[&v.dir.join("T.md")], b"");
}

/// A task's box pressed in a card nobody edits ticks it in its page at once, and the keys stay where they were.
#[gpui::test]
fn a_task_is_ticked_from_its_card(cx: &mut TestAppContext) {
    let mut v = Shown::days("tick", 3, cx);
    let k = v.key("2026-03-02: T of 2");
    v.edit(|e, window, cx| {
        let ed = e.topic.as_ref().unwrap().live[&k].editor.clone();
        ed.update(cx, |e, cx| { let b = e.core.units().iter().find(|u| e.core.text_of(u.id).is_some_and(|t| t.text == "task")).unwrap().id; e.core.toggle_todo(b); e.changed_preserving_viewport(window, cx); });
    });
    assert_eq!(v.file("days/2026-03-02.md"), day(2).replace("[ ]", "[x]"));
    assert!(v.pane(|p| p.active.is_none()));
}

/// The section gone from its page during an edit: nothing is written, what was typed stays to be copied, and is a
/// recovery copy when the card lets go of it. With two of its words: not guessed either.
#[gpui::test]
fn a_card_whose_section_is_gone_keeps_what_was_typed(cx: &mut TestAppContext) {
    for (name, theirs) in [("gone", "# Day 2\n\n## Other\n\nElse.\n".to_string()), ("twice", day(2).replace("Line one", "Line 1") + "\n## [[T]] of 2\n\nAnother.\n"), ("deleted", String::new())] {
        let mut v = Shown::days(name, 3, cx);
        let (k, ed) = v.begin("2026-03-02: T of 2");
        v.typed(&ed, "one", " typed here");
        let path = v.dir.join("days/2026-03-02.md");
        if theirs.is_empty() { std::fs::remove_file(&path).unwrap(); } else { std::fs::write(&path, &theirs).unwrap(); }
        v.store.list();
        v.settle();
        v.saved();
        assert_eq!(std::fs::read_to_string(&path).ok(), Some(theirs.clone()).filter(|t| !t.is_empty()), "{name}: as they left it");
        assert!(v.text(&ed).contains("one typed here"), "{name}");
        v.cx.update(|_, cx| { let e = ed.read(cx); assert!(e.read_only || linked::trouble(&e.doc_id).is_some(), "{name}: said"); });
        v.leave();
        assert!(v.cards().contains(&"2026-03-02: T of 2".to_string()) && v.pane(|p| p.edits.contains_key(&k)), "{name}: it stays, {:?}", v.cards());
        v.edit(|e, window, cx| e.drop_edit(k, window, cx));
        drop(ed);
        v.settle();
        let mut copies = vec![];
        v.store.each(|s| copies.extend(fdl_core::vfs::read_dir(s.copies_folder()).into_iter().flatten().flatten().map(|e| fdl_core::vfs::read_to_string(e.path()).unwrap())));
        assert!(copies.iter().any(|c| c.contains("one typed here")), "{name}: {copies:?}");
        assert_eq!(std::fs::read_to_string(&path).ok(), Some(theirs).filter(|t| !t.is_empty()), "{name}: still as they left it");
        cx.update(|cx| linked::save_open(cx).unwrap());
    }
}

/// A heading typed splits the section: the card has both parts until the caret leaves, then each is where the rules say.
#[gpui::test]
fn a_heading_typed_in_a_card_waits_for_the_caret_to_leave(cx: &mut TestAppContext) {
    let mut v = Shown::days("split", 3, cx);
    let (_, ed) = v.begin("2026-03-02: T of 2");
    v.cx.update(|window, cx| ed.update(cx, |e, cx| {
        let b = e.core.units()[0].id;
        e.core.sel = Selection::caret(Pos::new(b, "Line one.".len()));
        e.core.enter();
        e.core.insert_text("## ");
        assert!(e.core.markdown_block_shortcut());
        e.core.insert_text("Mine");
        e.changed(window, cx);
    }));
    v.saved();
    assert_eq!(v.file("days/2026-03-02.md"), day(2).replace("one.\n", "one.\n\n## Mine\n"));
    assert_eq!((v.text(&ed), v.cards().len()), ("Line one.\nMine\ntask".into(), 3));
    v.leave();
    assert_eq!((v.text(&ed), v.cards().len()), ("Line one.".into(), 3));
    assert_eq!(v.file("days/2026-03-02.md"), day(2).replace("one.\n", "one.\n\n## Mine\n"));
}

/// An item's link stays from its card, its words do not have to; two cards of one page are one document.
#[gpui::test]
fn an_item_and_a_section_of_one_page(cx: &mut TestAppContext) {
    let page = "## [[T]] section\n\nSome.\n\n## Other\n\n- before\n    - ask [[T]] today\n        - child\n- after\n";
    let mut v = open("one", |d| { std::fs::create_dir_all(d.join(".obsidian")).unwrap(); std::fs::write(d.join("T.md"), "").unwrap(); std::fs::write(d.join("n.md"), page).unwrap(); }, "T.md", cx);
    let (a, section) = v.begin("n: T section");
    v.typed(&section, "Some", " more");
    let (b, item) = v.begin("n: ask T today");
    assert_eq!(v.file("n.md"), page.replace("Some", "Some more"), "saved as the caret left");
    v.typed(&item, "today", " or not");
    v.saved();
    assert_eq!(v.file("n.md"), page.replace("Some", "Some more").replace("today", "today or not"));
    assert_eq!(v.cards(), ["n: T section", "n: ask T today"], "listed as it was while the caret is in it");
    // Backspace in the link: taken back, and said.
    v.cx.update(|window, cx| item.update(cx, |e, cx| { let id = e.core.doc.blocks[0].id; e.core.sel = Selection::caret(Pos::new(id, 5)); e.core.backspace(); e.changed(window, cx); }));
    v.saved();
    assert!(v.text(&item).starts_with("ask T today or not") && v.pane(|p| p.edits[&b].editor == item));
    assert_eq!(v.file("n.md"), page.replace("Some", "Some more").replace("today", "today or not"));
    v.leave();
    assert_eq!(v.cards(), ["n: T section", "n: ask T today or not"]);
    // Undo in the first card is of that card alone.
    v.cx.update(|window, cx| section.update(cx, |e, cx| { assert!(e.core.undo()); e.changed(window, cx); }));
    v.saved();
    assert_eq!(v.file("n.md"), page.replace("today", "today or not"));
    assert!(v.pane(|p| p.edits.contains_key(&a)));
}

/// The app quits, or the page is left, right after a letter: it is in its page. Scrolled away, a card edited goes on being it.
#[gpui::test]
fn a_card_edited_and_left_in_any_way_is_saved(cx: &mut TestAppContext) {
    let mut v = Shown::days("quit", 28, cx);
    let (k, ed) = v.begin("2026-03-27: T of 27");
    v.typed(&ed, "one", " first");
    v.cx.update(|_, cx| linked::save_open(cx).unwrap());
    assert!(v.file("days/2026-03-27.md").contains("one first."));
    // far down the page: its editor stays, and the keys reach it
    v.edit(|e, _, cx| { e.list.scroll_by(px(6000.)); cx.notify() });
    assert!(v.pane(|p| p.active == Some(k)));
    v.typed(&ed, "first", " second");
    v.saved();
    assert!(v.file("days/2026-03-27.md").contains("one first second."));
    let far = v.cx.update(|_, cx| { let e = ed.read(cx); e.focus.clone() });
    v.cx.update(|window, _| assert!(far.is_focused(window)));
    v.typed(&ed, "second", " third");
    drop(ed);
    let Shown { dir, store, editor, cx: mut w } = v;
    // the page goes with its window
    w.update(|window, _| window.remove_window());
    drop(editor);
    for _ in 0..4 { cx.update(|_| ()); cx.run_until_parked(); }
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    for _ in 0..2 { cx.update(|_| ()); cx.run_until_parked(); }
    assert!(std::fs::read_to_string(dir.join("days/2026-03-27.md")).unwrap().contains("one first second third."));
    drop(store);
}

/// Typing in a card of a page of a million characters: a letter and its frame, with another card of the page
/// following, and the save. Printed with `--nocapture`.
#[gpui::test]
fn a_card_of_a_long_page(cx: &mut TestAppContext) {
    let long: String = (0..700).map(|i| format!("## Part {i}\n\n{}\n\n- one\n- two\n\n", "Some words of a paragraph that goes on for a while. ".repeat(27))).collect();
    let page = format!("## [[T]] first\n\nShort one.\n\n{long}## [[T]] last\n\nShort two.\n");
    assert!(page.len() > 990_000, "{}", page.len());
    let mut v = open("long", |d| { std::fs::create_dir_all(d.join(".obsidian")).unwrap(); std::fs::write(d.join("T.md"), "").unwrap(); std::fs::write(d.join("n.md"), &page).unwrap(); }, "T.md", cx);
    let t = std::time::Instant::now();
    let (_, a) = v.begin("n: T first");
    eprintln!("a card opened, with its frames: {:.0} ms", t.elapsed().as_secs_f64() * 1000.);
    let time = |v: &mut Shown, what: &str| {
        let mut all = vec![];
        for i in 0..60 {
            let t = std::time::Instant::now();
            v.cx.update(|window, cx| a.update(cx, |e, cx| { if i == 0 { let b = e.core.units()[0].id; e.core.sel = Selection::caret(Pos::new(b, 5)); } e.core.insert_text("x"); e.changed(window, cx); }));
            v.draw();
            all.push(t.elapsed().as_secs_f64() * 1000.);
        }
        all.sort_by(f64::total_cmp);
        eprintln!("{what}: a letter and its frame, median {:.1} ms, 95% {:.1} ms, most {:.1} ms", all[30], all[57], all[59]);
    };
    time(&mut v, "one card");
    let t = std::time::Instant::now();
    v.cx.update(|_, cx| linked::save_open(cx).unwrap());
    eprintln!("its save: {:.0} ms", t.elapsed().as_secs_f64() * 1000.);
    // (the same of a page shown whole inside another, as a 嵌入 is)
    let id = id_of(&mut v.store, "n.md");
    let whole = v.cx.update(|window, cx| linked::open(&id, window, cx).unwrap());
    for i in 0..3 {
        if i % 2 == 1 { v.cx.update(|_, cx| a.update(cx, |e, _| { e.core.insert_text("x"); e.core.backspace(); })); }
        else { v.cx.update(|window, cx| whole.update(cx, |e, cx| { let b = e.core.units()[2].id; e.core.sel = Selection::caret(Pos::new(b, 5)); e.core.insert_text("x"); e.core.backspace(); e.changed(window, cx); })); }
        let t = std::time::Instant::now();
        v.cx.update(|_, cx| if i % 2 == 0 { linked::save(&id, &whole, cx) } else { linked::save(&id, &a, cx) });
        eprintln!("save from {}: {:.0} ms", if i % 2 == 0 { "a view of all of it" } else { "the card" }, t.elapsed().as_secs_f64() * 1000.);
    }
    drop(whole);
    let (_, b) = v.begin("n: T last");
    time(&mut v, "with a second card of the page");
    v.saved();
    assert_eq!(v.text(&b), "Short two.");
    assert_eq!(v.file("n.md"), page.replace("Short one", &format!("Short{} one", "x".repeat(120))));
}

// ---- the note open in tabs too, and what is lost

thread_local! { static SHOWN: std::cell::RefCell<(Vec<Entity<Editor>>, Vec<Entity<Editor>>)> = Default::default(); }
/// Tabs as `Workspace` answers for them: those in front, and those behind.
struct Tabs;
impl Tabs {
    fn set(front: Vec<Entity<Editor>>, behind: Vec<Entity<Editor>>) -> Tabs {
        fn all() -> Vec<Entity<Editor>> { SHOWN.with(|s| { let s = s.borrow(); s.0.iter().chain(&s.1).cloned().collect() }) }
        static HOST: linked::Host = linked::Host {
            showing: |id, cx| SHOWN.with(|s| s.borrow().0.clone()).into_iter().filter(|e| e.read(cx).doc_id == id).collect(),
            behind: |id, cx| SHOWN.with(|s| s.borrow().1.clone()).into_iter().filter(|e| e.read(cx).doc_id == id).collect(),
            mirror: |id, c, cx| for e in all() { if e.read(cx).doc_id == id { e.update(cx, |e, cx| e.receive_document(c, cx)) } },
            merged: |id, m, cx| if let Some(d) = &m.doc { for e in all().into_iter().filter(|e| e.read(cx).doc_id == id).collect::<Vec<_>>().into_iter().chain(linked::editors(id, None)) { e.update(cx, |e, cx| e.receive_external(d, cx)) } },
            bars: |_, _| {}, save: |_, _| true, pick: |_, _, _, _, _| {}, copies: |_, _| {}, kept: |_, _| {},
        };
        SHOWN.with(|s| *s.borrow_mut() = (front, behind));
        linked::TEST_HOST.set(Some(&HOST));
        Tabs
    }
}
impl Drop for Tabs { fn drop(&mut self) { linked::TEST_HOST.set(None); SHOWN.with(|s| *s.borrow_mut() = Default::default()); } }

impl Shown {
    fn note(name: &str, page: &str, cx: &mut TestAppContext) -> Shown {
        open(name, |d| { std::fs::create_dir_all(d.join(".obsidian")).unwrap(); std::fs::write(d.join("T.md"), "").unwrap(); std::fs::write(d.join("n.md"), page).unwrap(); }, "T.md", cx)
    }
    fn tab(&mut self, id: &str, doc: crate::model::Document) -> Entity<Editor> {
        let id = id.to_string();
        self.cx.update(|window, cx| cx.new(|cx| { let mut e = Editor::new(doc, 0, None, window, cx); (e.markdown, e.core.markdown, e.doc_id) = (true, true, id); e }))
    }
}

/// A section renamed outside with nothing typed in its card: what was read before is never written again, from it or another card.
#[gpui::test]
fn a_card_whose_section_went_gives_nothing_to_the_others(cx: &mut TestAppContext) {
    let mut v = Shown::note("lostuntyped", "## [[T]] a\n\none\n\n## [[T]] b\n\ntwo\n\n## Other\n\nelse\n", cx);
    let (_, b) = v.begin("n: T b");
    let (_, a) = v.begin("n: T a");
    let theirs = "## [[T]] a renamed\n\none\n\n## [[T]] b\n\ntwo\n\n## Other\n\nelse, an hour of their work\n";
    v.write("n.md", theirs);
    let ro = v.cx.update(|_, cx| (a.read(cx).core.scope_lost().is_some(), a.read(cx).read_only));
    v.typed(&a, "one", " typed");
    v.saved();
    v.leave();
    v.typed(&b, "two", " typed in b");
    v.saved();
    v.cx.update(|_, cx| linked::save_open(cx).unwrap());
    assert_eq!(v.file("n.md"), theirs.replace("two", "two typed in b"));
    assert_eq!(ro, (true, true), "it can't be typed in");
}

/// The last card of a note closed while a tab behind has the note: the tab still hears of what another program writes.
#[gpui::test]
fn a_card_closed_leaves_a_tab_behind_its_file(cx: &mut TestAppContext) {
    let mut v = Shown::note("closebehind", "## [[T]] a\n\none\n\n## Other\n\nelse\n", cx);
    let id = id_of(&mut v.store, "n.md");
    let doc = v.store.load_for_edit(&id, false).unwrap();
    let tab = v.tab(&id, doc);
    let _tabs = Tabs::set(vec![], vec![tab.clone()]);
    for drop_only in [false, true] {
        let (k, a) = v.begin("n: T a");
        v.typed(&a, "one", " typed");
        if !drop_only { v.saved(); }
        drop(a);
        if drop_only { v.quietly(|e| e.topic.as_mut().unwrap().edits.clear()); v.saved(); } else { v.edit(|e, window, cx| e.drop_edit(k, window, cx)); }
        assert!(v.store.with(Some(&id), |s| Ok(s.as_read(&id).is_some())).unwrap(), "{drop_only}: the library knows what the tab was read from");
        v.write("n.md", &v.file("n.md").replace("else", "else, theirs"));
        assert!(v.store.with(Some(&id), |s| s.refresh_external(&id)).unwrap().is_some(), "{drop_only}: the tab is told");
    }
}

/// The caret in the topic's own text, a press beside a card or between two: what is typed then does not go into the topic, an empty file on purpose.
#[gpui::test]
fn a_press_beside_the_cards_takes_the_keys_from_the_topics_text(cx: &mut TestAppContext) {
    let mut v = Shown::note("beside", "## [[T]] a\n\none\n\n## [[T]] b\n\ntwo\n", cx);
    let k = v.key("n: T b");
    for on_card in [false, true] {
        v.edit(|e, window, cx| window.focus(&e.focus, cx));
        let at = { let e = v.editor.clone(); v.cx.update(|_, cx| { let e = e.read(cx); let p = e.topic.as_ref().unwrap(); let i = e.items.len() - p.rows.len() + p.rows.iter().position(|r| r.id == k).unwrap(); let b = e.list.bounds_for_item(i).unwrap(); gpui::point(b.origin.x + px(e.layout.ml + 60.), b.origin.y + px(if on_card { 12. } else { 2. })) }) };
        v.cx.simulate_click(at, Default::default());
        v.settle();
        v.cx.simulate_input("x");
        v.settle();
        let e = v.editor.clone();
        v.cx.update(|window, cx| { let e = e.read(cx); assert_eq!((e.core.doc.plain_text().as_str(), e.focus.is_focused(window)), ("", false), "on the card: {on_card}"); });
    }
}

/// A note of more than 4 MB in a tab that has only its first part yet: a card of it has the whole, and saving cuts nothing off.
#[gpui::test]
fn a_card_beside_a_tab_with_only_the_first_part(cx: &mut TestAppContext) {
    let long: String = (0..3000).map(|i| format!("## Part {i}\n\n{}\n\n", "Some words of a paragraph that goes on for a while. ".repeat(28))).collect();
    let page = format!("## [[T]] first\n\nShort one.\n\n{long}## The end\n\nlast words\n");
    assert!(page.len() > 4 << 20);
    let mut v = Shown::note("firstpart", &page, cx);
    let id = id_of(&mut v.store, "n.md");
    let read = v.store.markdown_load(&id).unwrap().run().unwrap();
    let (doc, rest) = v.store.finish_markdown_load(&id, read, false, false).unwrap();
    let (rest, first) = (rest.expect("in two parts"), doc.blocks.clone());
    let tab = v.tab(&id, doc);
    v.cx.update(|_, cx| tab.update(cx, |e, _| e.rest = Some((rest, first))));
    let _tabs = Tabs::set(vec![tab.clone()], vec![]);
    let (_, a) = v.begin("n: T first");
    v.typed(&a, "Short", " and typed");
    v.saved();
    assert!(v.file("n.md") == page.replace("Short one", "Short and typed one"), "{} bytes of {}", v.file("n.md").len(), page.len());
    // The same of a whole view inside another page, as a 嵌入 is.
    let whole = v.cx.update(|window, cx| linked::open(&id, window, cx).unwrap());
    v.cx.update(|_, cx| { assert!(whole.read(cx).core.doc.plain_text().ends_with("last words")); assert!(tab.read(cx).core.doc.plain_text().ends_with("last words")); });
}
/// A card that can't be saved: the other card of the note is, it says why, and lets go of with a copy left. Its comment closed, it is saved.
/// (What a window's list shows of the note is its title, which a section has not: `linked::title_of`.)
#[gpui::test]
fn a_refused_card_says_why_and_is_saved_later(cx: &mut TestAppContext) { refused(false, cx) }
#[gpui::test]
fn a_refused_card_can_be_dismissed(cx: &mut TestAppContext) { refused(true, cx) }
fn refused(dismiss: bool, cx: &mut TestAppContext) {
    let page = "## [[T]] a\n\none\n\n## [[T]] b\n\ntwo\n\n%% note %%\n";
    let mut v = Shown::note("refused", page, cx);
    let (_, b) = v.begin("n: T b");
    let (k, a) = v.begin("n: T a");
    v.cx.update(|_, cx| { let c = &a.read(cx).core; assert_eq!((c.doc.title.text.as_str(), linked::title_of(c).0.as_str()), ("", "n")); });
    v.typed(&b, "two", " typed");
    v.typed(&a, "one", "\u{a0}");
    v.cx.update(|window, cx| a.update(cx, |e, cx| { e.core.backspace(); e.core.enter(); e.core.insert_text("%% open"); e.changed(window, cx); }));
    v.saved();
    assert_eq!(v.file("n.md"), page.replace("two", "two typed"), "the other is saved");
    let id = id_of(&mut v.store, "n.md");
    v.cx.update(|_, cx| { let e = a.read(cx); assert!(!e.read_only && e.core.only_here() && linked::why_not(&id, e).is_some_and(|w| w.contains("%%")) && linked::why_not(&id, b.read(cx)).is_none()); });
    assert_eq!(v.text(&b), "two typed\n%% note %%");
    if dismiss {
        v.edit(|e, window, cx| e.drop_edit(k, window, cx));
        drop(a);
        v.settle();
        assert!(v.copies().iter().any(|c| c.contains("%% open")), "{:?}", v.copies());
        assert_eq!(v.file("n.md"), page.replace("two", "two typed"));
        assert!(v.cards().contains(&"n: T a".to_string()));
    } else {
        v.typed(&a, "%% open", " %%");
        v.saved();
        assert_eq!(v.file("n.md"), page.replace("two", "two typed").replace("one\n", "one\n%% open %%\n"));
        v.cx.update(|_, cx| assert!(linked::why_not(&id, a.read(cx)).is_none()));
    }
    cx.update(|cx| linked::save_open(cx).unwrap());
}

/// Typed in, its section gone and there again as it was: it can be typed in again, and what was typed is saved.
#[gpui::test]
fn a_lost_card_goes_on_when_its_section_is_back(cx: &mut TestAppContext) {
    let page = "## [[T]] a\n\none\n\n## Other\n\nelse\n";
    let mut v = Shown::note("back", page, cx);
    let (_, a) = v.begin("n: T a");
    v.typed(&a, "one", " typed");
    v.write("n.md", &page.replace("T]] a", "T]] renamed"));
    v.saved();
    v.cx.update(|_, cx| assert!(a.read(cx).read_only && a.read(cx).core.scope_lost().is_some()));
    v.write("n.md", &page.replace("else", "else, theirs"));
    v.saved();
    v.cx.update(|_, cx| assert!(!a.read(cx).read_only && a.read(cx).core.in_step()));
    assert_eq!(v.file("n.md"), page.replace("else", "else, theirs").replace("one", "one typed"));
}

/// With the note in a tab too, a section deleted outside is not brought back by the card of another, nor by the tab.
#[gpui::test]
fn a_section_deleted_outside_stays_deleted_with_a_tab_open(cx: &mut TestAppContext) {
    for tab_first in [false, true] {
        let page = "## [[T]] a\n\none\n\n## [[T]] b\n\ntwo\n\n## Other\n\nelse\n";
        let mut v = Shown::note("tabdeleted", page, cx);
        let id = id_of(&mut v.store, "n.md");
        let doc = v.store.load_for_edit(&id, false).unwrap();
        let tab = v.tab(&id, doc);
        let _tabs = Tabs::set(vec![tab.clone()], vec![]);
        let (_, a) = v.begin("n: T a");
        let (_, b) = v.begin("n: T b");
        v.typed(&a, "one", " typed");
        v.typed(&b, "two", " typed");
        let theirs = page.replace("## [[T]] a\n\none\n\n", "");
        std::fs::write(v.dir.join("n.md"), &theirs).unwrap();
        if tab_first { v.cx.update(|_, cx| {
            linked::before_saving(&id, std::slice::from_ref(&tab), cx);
            let doc = tab.read(cx).core.doc.clone();
            v.store.with(Some(&id), |s| s.save_editor(&id, &doc)).unwrap();
            linked::page_saved(&id, true, cx);
            let m = v.store.with(Some(&id), |s| Ok(s.take_outside_merge(&id))).unwrap().unwrap();
            tab.update(cx, |e, cx| e.receive_external(m.doc.as_ref().unwrap(), cx));
        }); } else { v.saved(); }
        assert_eq!(v.file("n.md"), theirs.replace("two", "two typed"), "the tab first: {tab_first}");
        v.cx.update(|_, cx| { let c = &a.read(cx).core; assert_eq!((c.only_here(), c.scope_lost().is_some(), a.read(cx).read_only, tab.read(cx).core.doc.plain_text().as_str()), (true, true, true, "T b\ntwo typed\nOther\nelse"), "the tab first: {tab_first}"); });
        v.cx.update(|_, cx| linked::save_open(cx).unwrap());
        assert!(v.copies().iter().any(|c| c.contains("one typed")));
        SHOWN.with(|s| *s.borrow_mut() = Default::default());
    }
}
/// A comment opened in one card and the caret put in the next at once: that one opens, though the comment hides its heading while it is in the page.
#[gpui::test]
fn a_card_below_an_open_comment_is_edited(cx: &mut TestAppContext) {
    let page = "## [[T]] a\n\none\n\n## [[T]] b\n\ntwo\n\n%% note %%\n";
    let mut v = Shown::note("below", page, cx);
    let (_, a) = v.begin("n: T a");
    v.typed(&a, "one", " %");
    v.cx.update(|window, cx| a.update(cx, |e, cx| { e.core.backspace(); e.core.backspace(); e.core.enter(); e.core.insert_text("%% open"); e.changed(window, cx); }));
    let (_, b) = v.begin("n: T b");
    v.typed(&b, "two", " typed");
    v.saved();
    assert_eq!(v.file("n.md"), page.replace("two", "two typed"));
    assert_eq!(v.text(&a), "one\n%% open");
    v.cx.update(|_, cx| linked::save_open(cx).unwrap());
}

/// The app quits a moment after a letter, from within a window's own update, when that window can't be asked what it shows: saved all the same.
#[gpui::test]
fn quitting_asks_no_window(cx: &mut TestAppContext) {
    let page = "## [[T]] a\n\none\n\n## Other\n\nelse\n";
    let mut v = Shown::note("quitting", page, cx);
    let (_, a) = v.begin("n: T a");
    static BUSY: linked::Host = linked::Host {
        showing: |_, _| panic!("a window is being updated"), behind: |_, _| panic!("a window is being updated"),
        mirror: |_, _, _| {}, merged: |_, _, _| {}, bars: |_, _| {}, save: |_, _| true, pick: |_, _, _, _, _| {}, copies: |_, _| {}, kept: |_, _| {},
    };
    linked::TEST_HOST.set(Some(&BUSY));
    v.typed(&a, "one", " typed");
    v.cx.update(|_, cx| linked::save_quitting(cx).unwrap());
    linked::TEST_HOST.set(None);
    assert_eq!(v.file("n.md"), page.replace("one", "one typed"));
}
impl Shown { fn copies(&self) -> Vec<String> { let mut v = vec![]; self.store.each(|s| v.extend(fdl_core::vfs::read_dir(s.copies_folder()).into_iter().flatten().flatten().map(|e| fdl_core::vfs::read_to_string(e.path()).unwrap()))); v } }
impl Shown { fn quietly(&mut self, f: impl FnOnce(&mut Editor)) { let e = self.editor.clone(); self.cx.update(|_, cx| e.update(cx, |e, _| f(e))); self.settle(); } }

// ---- Ctrl+S lints a card (6.4)

impl Shown {
    /// Ctrl+S in a card.
    fn ctrl_s(&mut self, ed: &Entity<Editor>) { self.cx.update(|window, cx| ed.update(cx, |e, cx| { cx.emit(EditorEvent::Save); e.lint_edited(window, cx) })); self.cx.run_until_parked(); self.settle(); }
    fn undone(&mut self, ed: &Entity<Editor>) { self.cx.update(|window, cx| ed.update(cx, |e, cx| { assert!(e.core.undo()); e.changed(window, cx); })); self.cx.run_until_parked(); self.saved(); }
}
const UNTIDY: &str = "# Top \n\n\n\n*  outside \n\n## [[T]] a\nfirst \n* one \n\n\n\n_x_ last \n\n\n\n## Other\n*  else \n\n\n\n- before \n    * ask [[T]] now \n        * kid \n    * after \n\n\n\nend ";

/// Ctrl+S in a card lints the lines typed in, in its section and nowhere else, as one step of the card's; undone, the file is back to the byte.
#[gpui::test]
fn ctrl_s_in_a_card_lints_what_was_typed_there(cx: &mut TestAppContext) {
    crate::prefs::set_lint_on_save(true, true);
    let mut v = Shown::note("cardlint", UNTIDY, cx);
    let (_, a) = v.begin("n: T a");
    // nothing typed: nothing linted
    v.ctrl_s(&a);
    assert_eq!(v.file("n.md"), UNTIDY);
    v.typed(&a, "one", "!");
    let caret = v.cx.update(|_, cx| a.read(cx).core.sel);
    v.ctrl_s(&a);
    let typed = UNTIDY.replace("* one \n", "* one!\n");
    let linted = typed.replace("* one!\n\n\n\n", "* one!\n\n");
    assert_eq!(v.file("n.md"), linted, "that line and the blank ones beside it");
    assert_eq!(v.cx.update(|_, cx| a.read(cx).core.sel), caret);
    v.ctrl_s(&a);
    assert_eq!(v.file("n.md"), linted);
    v.undone(&a);
    assert_eq!(v.file("n.md"), typed, "the lint alone");
    v.cx.update(|window, cx| a.update(cx, |e, cx| { assert!(e.core.redo()); e.changed(window, cx); }));
    v.saved();
    assert_eq!(v.file("n.md"), linted);
    // The section's last line: the blank ones after it are not the section's.
    v.typed(&a, "last", " y");
    v.ctrl_s(&a);
    assert_eq!(v.file("n.md"), linted.replace("_x_ last \n", "_x_ last y\n"));
    v.leave();
    // An item's card: its own lines.
    let was = v.file("n.md");
    let (_, item) = v.begin("n: ask T now");
    v.typed(&item, "kid", " <b>");
    v.typed(&item, "kid", " https://example.org");
    v.ctrl_s(&item);
    let file = v.file("n.md");
    let (head, tail) = (was.split("* kid").next().unwrap(), was.split("* kid \n").nth(1).unwrap());
    assert!(file.starts_with(head) && file.ends_with(tail), "{file}");
}

/// Nothing is linted from a card whose section is lost, or whose save was refused; nor what another program wrote in the section.
#[gpui::test]
fn a_card_out_of_its_note_is_not_linted(cx: &mut TestAppContext) {
    crate::prefs::set_lint_on_save(true, true);
    let page = "## [[T]] a\n\none \n\n\n\nmore \n\n## [[T]] b\n\ntwo \n\n%% note %%\n";
    let mut v = Shown::note("cardlintnot", page, cx);
    let (_, a) = v.begin("n: T a");
    v.typed(&a, "one", "!");
    v.cx.update(|window, cx| a.update(cx, |e, cx| { e.core.enter(); e.core.insert_text("%% open"); e.changed(window, cx); }));
    v.ctrl_s(&a);
    assert_eq!(v.file("n.md"), page, "refused");
    v.typed(&a, "%% open", " %%");
    v.saved();
    let saved = v.file("n.md");
    assert!(saved.contains("%% open %%"));
    let theirs = saved.replace("T]] a", "T]] renamed").replace("more \n", "more \n\n\n\nof theirs \n");
    v.typed(&a, "one", "?");
    v.write("n.md", &theirs);
    v.ctrl_s(&a);
    assert_eq!(v.file("n.md"), theirs, "lost");
    v.cx.update(|_, cx| linked::save_open(cx).unwrap());
}

// ---- where the page is named without a link (6.6)

impl Shown {
    /// The places listed, by their note, line and words.
    fn places(&mut self) -> Vec<String> { self.pane(|p| p.rows.iter().filter_map(|r| if let Kind::Place(Row::Card { card, .. }) = r.kind { let m = &p.loose.found.as_ref().unwrap().places[card]; Some(format!("{}:{} {}", list::stem(&m.source), m.spot.line, m.spot.text)) } else { None }).collect()) }
    fn ask(&mut self, i: usize) -> Option<(String, String)> { self.edit(|e, _, cx| e.ask_link(i, cx)); self.pane(|p| p.loose.asked().map(|a| (a.1.before.clone(), a.1.after.clone()))) }
}
const NAMED: &str = "Alpha is late.\r\n\r\n## About alpha\r\n\r\nWords.\r\n\r\n- ask Alpha\r\n    - below\r\n";

/// The list is looked for only once it is opened, follows the library, and an answer the library has moved past is dropped. One place is linked
/// after it was shown: that line of the note's file and no other byte; the section comes to the page, and goes when the link is taken back.
#[gpui::test]
fn a_name_without_a_link_is_linked_one_at_a_time(cx: &mut TestAppContext) {
    let mut v = open("loose", |d| {
        std::fs::create_dir_all(d.join(".obsidian")).unwrap();
        std::fs::write(d.join("Alpha.md"), "").unwrap();
        std::fs::write(d.join("n.md"), NAMED).unwrap();
        std::fs::write(d.join("o.md"), "[[Alpha]] and `Alpha`, an alphabet\n").unwrap();
    }, "Alpha.md", cx);
    assert!(v.pane(|p| p.rows.iter().any(|r| r.kind == Kind::Loose) && p.loose.found.is_none()));
    let before = tree(&v.dir);
    v.edit(|e, _, cx| e.topic_session(|s| s.loose = true, cx));
    assert_eq!(v.places(), ["n:1 Alpha is late.", "n:3 ## About alpha", "n:7 - ask Alpha"]);

    // Moved on while it is looked for: what was found of the older state is not shown.
    std::fs::write(v.dir.join("p.md"), "Alpha one\n").unwrap();
    v.store.list();
    v.draw();
    assert!(v.pane(|p| p.loose.reading()));
    std::fs::write(v.dir.join("p.md"), "Alpha, the second time\n").unwrap();
    v.store.list();
    let (was, id) = (v.pane(|p| p.loose.of()), id_of(&mut v.store, "Alpha.md"));
    let now = Some(v.store.moved(&id));
    while v.cx.executor().tick() { let of = v.pane(|p| p.loose.of()); assert!(of == was || of == now, "an answer of an older state was shown"); }
    v.settle();
    assert_eq!(v.places().last().unwrap(), "p:1 Alpha, the second time");

    // Shown, and nothing written; closed again.
    assert_eq!(v.ask(1), Some(("## About alpha".into(), "## About [[Alpha|alpha]]".into())));
    assert!(v.pane(|p| matches!(p.loose.asked().unwrap().1.role, fdl_core::sections::Role::Heading { .. })));
    v.cx.simulate_keystrokes("escape");
    v.settle();
    assert_eq!((v.pane(|p| p.loose.asked().is_none()), v.file("n.md")), (true, NAMED.to_string()));

    // Linked with Enter: the section is a card now.
    v.ask(1);
    let shown = v.pane(|p| p.loose.asked().unwrap().clone());
    v.cx.simulate_keystrokes("enter");
    v.settle();
    assert_eq!(v.file("n.md"), NAMED.replace("About alpha", "About [[Alpha|alpha]]"));
    assert_eq!((v.cards(), v.places().len()), (vec!["n: About alpha".to_string()], 3), "{:?}", v.places());
    // Taken back: every byte as before.
    let me = v.editor.downgrade();
    v.cx.update(|_, cx| super::loose::take_back(me, shown.0, shown.1, cx));
    v.settle();
    let mut now = tree(&v.dir);
    now.remove(&v.dir.join("p.md"));
    assert_eq!((now == before, v.cards().len(), v.places().len()), (true, 0, 4));
}

/// What is typed in the note is saved before it is linked in; a line that changed since it was shown is not linked, and asked about anew.
#[gpui::test]
fn a_link_is_made_in_the_note_as_it_is(cx: &mut TestAppContext) {
    let mut v = Shown::note("looseedited", "## [[T]] a\n\none\n\n## Other\n\nT is here.\n", cx);
    v.edit(|e, _, cx| e.topic_session(|s| s.loose = true, cx));
    assert_eq!(v.places(), ["n:7 T is here."]);
    let (_, a) = v.begin("n: T a");
    v.typed(&a, "one", " typed");
    assert_eq!(v.ask(0), Some(("T is here.".into(), "[[T]] is here.".into())));
    assert_eq!(v.file("n.md"), "## [[T]] a\n\none typed\n\n## Other\n\nT is here.\n");
    v.typed(&a, "one typed", " more");
    v.edit(|e, _, cx| e.apply_link(cx));
    assert_eq!(v.file("n.md"), "## [[T]] a\n\none typed more\n\n## Other\n\n[[T]] is here.\n");
    v.typed(&a, "one typed more", ", and on");
    v.saved();
    assert_eq!(v.file("n.md"), "## [[T]] a\n\none typed more, and on\n\n## Other\n\n[[T]] is here.\n");

    // Another program is there first.
    v.write("m.md", "So T it is\n");
    assert_eq!(v.places(), ["m:1 So T it is"]);
    assert!(v.ask(0).is_some());
    v.write("m.md", "So T it was\n");
    v.edit(|e, _, cx| e.apply_link(cx));
    assert_eq!((v.file("m.md"), v.pane(|p| p.loose.asked().is_none()), v.places()), ("So T it was\n".into(), true, vec!["m:1 So T it was".to_string()]));
}

#[test]
fn a_long_line_is_shown_round_the_name() {
    let far = format!("  {}Alpha at last", "some words ".repeat(20));
    let at = far.find("Alpha").unwrap();
    let (s, r) = super::loose::excerpt(&far, &(at..at + 5));
    assert!(s.starts_with("…") && s.len() < 90 && &s[r] == "Alpha", "{s}");
    let wide = format!("{}　{}预算", "很".repeat(80), "长".repeat(50));
    let at = wide.find("预算").unwrap();
    let (s, r) = super::loose::excerpt(&wide, &(at..at + 6));
    assert_eq!((&s[r], s.chars().count()), ("预算", 53));
    assert_eq!(super::loose::excerpt("  - Alpha ", &(4..9)), ("- Alpha".to_string(), 2..7));
}

// ---- files dropped on a card (6.3)

impl Shown {
    /// Files dragged from outside over point `p` of the window and let go of there, as the system says it.
    fn drop_at(&mut self, p: gpui::Point<gpui::Pixels>, files: &[std::path::PathBuf]) {
        use gpui::FileDropEvent as F;
        self.cx.simulate_event(F::Entered { position: p, paths: gpui::ExternalPaths(files.iter().cloned().collect()) });
        self.cx.simulate_event(F::Pending { position: p });
        self.draw();
        self.cx.simulate_event(F::Submit { position: p });
        self.settle();
        self.cx.simulate_event(F::Exited);
        self.settle();
    }
    /// Where `words` are drawn in card `card`.
    fn at_words(&mut self, card: &str, words: &str) -> gpui::Point<gpui::Pixels> {
        let k = self.key(card);
        let e = self.editor.clone();
        self.cx.update(|_, cx| { let ed = e.read(cx).card_editor(k).unwrap(); let e = ed.read(cx); let id = e.core.units().iter().find(|u| e.core.text_of(u.id).is_some_and(|t| t.text.contains(words))).unwrap_or_else(|| panic!("no {words}")).id; let b = e.block_bounds.borrow()[&id]; gpui::point(b.left() + px(20.), b.bottom() - px(3.)) })
    }
}

/// Files dropped on a card go into its section where they land, named after its note, whether the caret was in it or not; beside the cards nothing
/// is taken, and the topic's own file stays empty.
#[gpui::test]
fn files_dropped_on_a_card_go_to_its_note(cx: &mut TestAppContext) {
    let page = "## [[T]] a\n\none\n\ntwo\n\n## Between\n\n- [[T]] item\n    - under\n\n## [[T]] b\n\nlast\n";
    let mut v = open("dropcard", |d| { std::fs::create_dir_all(d.join(".obsidian")).unwrap(); std::fs::write(d.join(".obsidian/app.json"), r#"{"attachmentFolderPath":"files"}"#).unwrap(); std::fs::write(d.join("T.md"), "").unwrap(); std::fs::write(d.join("n.md"), page).unwrap(); }, "T.md", cx);
    let out = fdl_core::vfs::TestDir::new("quiet-topic-from");
    let file = |n: &str| { std::fs::write(out.join(n), n).unwrap(); out.join(n) };
    // (whether a blank line comes between is the writer's to say)
    let said = |v: &Shown| v.file("n.md").replace("\n\n", "\n");
    let as_said = |s: &str| s.replace("\n\n", "\n");
    let (plan, costs) = (file("Plan.docx"), file("Costs.xlsx"));
    // under the line it was let go of on, and the line is shown there first
    let p = v.at_words("n: T a", "one");
    v.cx.simulate_event(gpui::FileDropEvent::Entered { position: p, paths: gpui::ExternalPaths([plan.clone()].into_iter().collect()) });
    v.draw();
    let k = v.key("n: T a");
    assert!(v.pane(|p| p.live[&k].editor.clone()).read_with(&v.cx, |e, _| e.img.file_drop.is_some()));
    v.cx.simulate_event(gpui::FileDropEvent::Exited);
    assert_eq!(v.file("n.md"), page);
    v.drop_at(p, std::slice::from_ref(&plan));
    v.saved();
    let one = page.replace("one\n", "one\n\n![[n-Plan.docx]]\n");
    assert_eq!((said(&v), v.dir.join("files/n-Plan.docx").is_file()), (as_said(&one), true));
    // edited before, the caret elsewhere now; on its heading
    v.leave();
    let p = { let q = v.at_words("n: T a", "one"); gpui::point(q.x, q.y - px(45.)) };
    v.drop_at(p, std::slice::from_ref(&costs));
    v.saved();
    let two = one.replace("a\n\none", "a\n\n![[n-Costs.xlsx]]\n\none");
    assert_eq!(said(&v), as_said(&two));
    // a list item takes them under it
    v.leave();
    let p = v.at_words("n: T item", "T item");
    v.drop_at(p, std::slice::from_ref(&plan));
    v.saved();
    let three = two.replace("- [[T]] item\n", "- [[T]] item\n    ![[n-Plan-1.docx]]\n");
    assert_eq!(said(&v), as_said(&three));
    // the padding under the last line of a card
    v.leave();
    let p = { let q = v.at_words("n: T b", "last"); gpui::point(q.x, q.y + px(12.)) };
    v.drop_at(p, std::slice::from_ref(&plan));
    v.saved();
    let four = format!("{three}\n![[n-Plan-2.docx]]\n");
    assert_eq!(said(&v), as_said(&four));
    // on the pane's tabs: nowhere
    v.leave();
    let e = v.editor.clone();
    let head = v.cx.update(|_, cx| { let e = e.read(cx); let p = e.topic.as_ref().unwrap(); e.list.bounds_for_item(e.items.len() - p.rows.len()).unwrap().center() });
    let before = tree(&v.dir);
    v.drop_at(head, std::slice::from_ref(&plan));
    v.saved();
    assert!(tree(&v.dir) == before && v.file("T.md").is_empty());
}
