use super::*;
use core::prelude::v1::test;
use fdl_core::top_folders::TopFolders;
use gpui::{TestAppContext, VisualTestContext};
use std::cell::RefCell;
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

struct Window1 { dir: fdl_core::vfs::TestDir, store: SharedStore, view: Entity<GraphView>, cx: VisualTestContext, asked: Rc<RefCell<Vec<String>>>, _sub: Subscription }

/// The graph of a vault made by `make`, opened from page `rel`.
fn open(name: &str, make: impl FnOnce(&Path), rel: &str, cx: &mut TestAppContext) -> Window1 {
    let dir = fdl_core::vfs::TestDir::new(&format!("quiet-graph-{name}"));
    make(&dir);
    let mut tops = TopFolders::transient();
    tops.add(&dir).unwrap();
    let mut store = SharedStore::with_top_folders(tops);
    let id = store.list().iter().find(|e| e.meta.rel == rel).unwrap().id.clone();
    let s = store.clone();
    let (view, mut cx) = crate::design::kit::test_window(cx, move |_, cx| cx.new(|cx| { let mut g = GraphView::new(s, cx); g.open(id.clone(), Some(id), None, cx); g }));
    cx.simulate_resize(size(px(1000.), px(800.)));
    let asked = Rc::new(RefCell::new(vec![]));
    let to = asked.clone();
    let _sub = cx.update(|_, cx| cx.subscribe(&view, move |_, a: &GraphAsk, _| to.borrow_mut().push(match a { GraphAsk::Open { how, .. } => format!("open {how:?}"), GraphAsk::Missing { name, from } => format!("missing {name} in {}", from.file_name().unwrap().to_string_lossy()) })));
    let mut w = Window1 { dir, store, view, cx, asked, _sub };
    w.settle();
    w
}

impl Window1 {
    fn settle(&mut self) { for _ in 0..5 { self.cx.update(|window, cx| { window.refresh(); window.draw(cx).clear(cx); }); self.cx.run_until_parked(); } }
    fn see<R>(&mut self, f: impl FnOnce(&mut GraphView, &mut Context<GraphView>) -> R) -> R { let v = self.view.clone(); let r = self.cx.update(|_, cx| v.update(cx, f)); self.settle(); r }
    fn names(&mut self) -> Vec<String> { self.see(|g, _| g.shown.graph.nodes.iter().map(|n| n.path.clone()).collect()) }
    fn of(&mut self, name: &str) -> usize { self.names().iter().position(|n| n == name).unwrap_or_else(|| panic!("{name}")) }
    fn place(&mut self, name: &str) -> Point<Pixels> { let i = self.of(name); self.see(|g, _| g.place(i)) }
}

/// The fixture vault's notes and missing names; the pointer lights one, a click opens it, a drag
/// moves it and opens nothing; no file is touched.
#[gpui::test]
fn the_graph_of_a_vault(cx: &mut TestAppContext) {
    let mut w = open("whole", |d| copy(Path::new(FIXTURE), d), "topics/Alpha.md", cx);
    let before = tree(&w.dir);
    let names = w.names();
    assert!(names.contains(&"topics/Alpha.md".to_string()) && names.contains(&"dailynotes/2026-01/2026-01-05.md".to_string()));
    assert!(!names.iter().any(|n| n.contains("LAPTOP") || n.ends_with("SKILL.md") || n.contains("Discarded") || n.ends_with(".docx") || n.ends_with(".png")), "{names:?}");
    // everything is in view
    let (n, all) = w.see(|g, _| { let b = g.bounds.get(); (g.shown.at.len(), (0..g.shown.at.len()).all(|i| b.contains(&g.place(i)))) });
    assert!(n > 10 && all);
    let (alpha, at) = (w.of("topics/Alpha.md"), w.place("topics/Alpha.md"));
    w.cx.simulate_mouse_move(at, None, Modifiers::default());
    assert_eq!(w.see(|g, _| g.hover), Some(alpha));
    w.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    w.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    assert_eq!(*w.asked.borrow(), ["open Here"]);
    let to = at + point(px(60.), px(-40.));
    w.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    w.cx.simulate_mouse_move(at + point(px(20.), px(0.)), Some(MouseButton::Left), Modifiers::default());
    w.cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
    w.cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    let moved = w.place("topics/Alpha.md");
    assert!((moved.x - to.x).abs() < px(1.) && (moved.y - to.y).abs() < px(1.), "{moved:?} {to:?}");
    assert_eq!(w.asked.borrow().len(), 1);
    // zoomed, what is under the pointer stays there
    w.see(|g, _| g.zoom_by(1.7, Some(to)));
    let still = w.place("topics/Alpha.md");
    assert!((still.x - to.x).abs() < px(1.) && (still.y - to.y).abs() < px(1.));
    assert_eq!(tree(&w.dir), before);
}

fn small(d: &Path) {
    for (p, t) in [(".obsidian/app.json", "{}"), ("Garden.md", "## [[Beds]]\n\nx\n\n[[Fence]] [[Later]]"), ("Beds.md", ""), ("Fence.md", "[[Gate]]"), ("Gate.md", ""), ("Alone.md", "word")] { let p = d.join(p); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, t).unwrap(); }
}

/// What is shown: the unresolved and the orphans, or not; around the note, one step or two; what is
/// typed is found; a missing name asks for its note.
#[gpui::test]
fn narrowed_and_searched(cx: &mut TestAppContext) {
    let mut w = open("small", small, "Garden.md", cx);
    assert_eq!(w.names(), ["Alone.md", "Beds.md", "Fence.md", "Garden.md", "Gate.md", "Later"]);
    w.see(|g, cx| g.set(|g| { g.missing = Some(false); g.orphans = Some(false) }, cx));
    assert_eq!(w.names(), ["Beds.md", "Fence.md", "Garden.md", "Gate.md"]);
    w.see(|g, cx| g.set(|g| { g.missing = Some(true); g.local = true }, cx));
    assert_eq!(w.names(), ["Beds.md", "Fence.md", "Garden.md", "Later"]);
    assert!(w.see(|g, _| g.shown.centre.is_some_and(|c| g.shown.graph.nodes[c as usize].name == "Garden")));
    w.see(|g, cx| g.set(|g| g.depth = 2, cx));
    assert_eq!(w.names(), ["Beds.md", "Fence.md", "Garden.md", "Gate.md", "Later"]);
    w.see(|g, cx| { g.field.update(cx, |f, cx| f.set_text("ga", cx)); g.find(cx); });
    assert_eq!(w.see(|g, _| g.found.iter().map(|i| g.shown.graph.nodes[*i as usize].name.clone()).collect::<Vec<_>>()), ["Gate", "Garden"]);
    w.see(|g, _| g.next_found(1));
    assert!(w.see(|g, _| g.hover.is_some_and(|i| g.shown.graph.nodes[i].name == "Gate")));
    let i = w.of("Later");
    w.see(|g, cx| g.pick(i, OpenIn::Here, cx));
    assert_eq!(*w.asked.borrow(), ["missing Later in Garden.md"]);
    // another note in front: the graph goes with it
    let alone = w.store.list().iter().find(|e| e.meta.rel == "Alone.md").unwrap().id.clone();
    w.see(|g, cx| g.follow(&alone, cx));
    assert_eq!(w.names(), ["Alone.md"]);
}

/// A note changed outside is taken in, and the others stay where they were; the same vault opened
/// afresh comes out the same.
#[gpui::test]
fn a_change_moves_nothing_else(cx: &mut TestAppContext) {
    let make = |d: &Path| { small(d); for i in 0..30 { std::fs::write(d.join(format!("n{i:02}.md")), format!("[[n{:02}]]", (i + 1) % 30)).unwrap(); } };
    let mut w = open("change", make, "Garden.md", cx);
    let places = |w: &mut Window1| w.see(|g, _| g.shown.graph.nodes.iter().zip(&g.shown.at).map(|(n, p)| (n.path.clone(), *p)).collect::<BTreeMap<_, _>>());
    let was = places(&mut w);
    std::fs::write(w.dir.join("New.md"), "[[Garden]]").unwrap();
    w.store.list();
    w.settle();
    let now = places(&mut w);
    assert!(now.contains_key("New.md") && now.len() == was.len() + 1);
    assert!(was.iter().all(|(n, p)| now[n] == *p));
    assert_eq!(places(&mut open("again", make, "Garden.md", cx)), was);
    // nothing asked again while nothing moved
    let turn = w.see(|g, _| g.turn);
    w.settle();
    assert_eq!(w.see(|g, _| g.turn), turn);
}

/// Prints how long a frame of 2,000 and 5,000 notes takes on the window's thread.
#[gpui::test]
fn frames_of_thousands(cx: &mut TestAppContext) {
    for n in [2000usize, 5000] {
        let make = move |d: &Path| {
            std::fs::create_dir_all(d.join(".obsidian")).unwrap();
            for i in 0..n { let h = |k: u32| (i as u32).wrapping_mul(2_654_435_761).rotate_left(k) as usize % (n / 8); std::fs::write(d.join(format!("n{i:05}.md")), format!("[[n{:05}]] [[n{:05}]] [[n{:05}]]", h(7), h(13), i / 2)).unwrap(); }
        };
        let mut w = open(&format!("many-{n}"), make, "n00000.md", cx);
        let mut times = vec![];
        for i in 0..24 {
            let v = w.view.clone();
            w.cx.update(|window, cx| {
                v.update(cx, |g, cx| { g.pan.0 += if i % 2 == 0 { 7. } else { -7. }; if i > 11 { g.hover = Some(i * 3) } cx.notify() });
                let t = web_time::Instant::now();
                window.draw(cx).clear(cx);
                times.push(t.elapsed());
            });
        }
        let (mut pan, mut lit) = (times[2..12].to_vec(), times[14..].to_vec());
        pan.sort(); lit.sort();
        println!("{n} notes, {} lines: a frame while panning {:?} (worst {:?}), with one lit {:?}", w.see(|g, _| g.shown.graph.edges.len()), pan[5], pan[9], lit[5]);
    }
}
