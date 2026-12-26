use super::{AT_ONCE, BODIES, Editor, EditorEvent, Filter, Kind, LIVE, Pane, Row, What, list};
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
