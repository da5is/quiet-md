use super::*;
use crate::vault::VaultProfile;
use std::path::Path;

const VAULT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/vault-routing");

fn days() -> DayFormat { DayFormat::new("daily", "YYYY-MM-DD") }
fn put_page(x: &mut LinkIndex, path: &str, text: &str) {
    x.add_file(path);
    x.set_page(path, crate::sections::read(text).into(), crate::markdown::parse_file(text, "", None).plain_text().into());
}
/// An index of `pages` (path, text), made afresh.
fn index<'a>(pages: impl IntoIterator<Item = (&'a str, &'a str)>) -> LinkIndex {
    let mut x = LinkIndex::new(days(), "homepc");
    for (p, t) in pages { put_page(&mut x, p, t); }
    x.settle();
    x
}
fn fixture() -> LinkIndex {
    let dir = Path::new(VAULT);
    let mut x = LinkIndex::new(VaultProfile::of(dir).days(), "homepc");
    let (files, hidden, whole) = crate::markdown::vault_files(dir);
    assert!(whole);
    x.set_files(files.clone(), hidden);
    for f in files.iter().filter(|f| is_page(f)) { put_page(&mut x, f, &std::fs::read_to_string(dir.join(f)).unwrap()); }
    x.settle();
    x
}
fn card(c: &Card) -> String {
    let role = match c.route.role { Role::Heading { level } => format!("h{level}"), Role::Item => "item".into(), Role::Mention => "mention".into(), Role::Embed => "embed".into() };
    let sure = if c.ambiguous.is_empty() { String::new() } else { format!(" ? {}", c.ambiguous.join(", ")) };
    let with = if c.with.is_empty() { String::new() } else { format!(" + {}", c.with.join(", ")) };
    format!("{} {role} {}-{}{with}{sure}", c.source, c.route.lines.0, c.route.lines.1)
}
fn cards(l: &[Card]) -> Vec<String> { l.iter().map(card).collect() }

/// What each topic of the fixture vault shows: every section once (rule 8), the newest day first, the
/// conflict copy's sections not again.
#[test]
fn the_fixture_vaults_topics() {
    let x = fixture();
    let t = x.topic("topics/Alpha.md");
    let (day, beta) = (|d: &str| format!("dailynotes/2026-01/2026-01-{d}.md"), "topics/Beta Plan.md");
    assert_eq!(cards(&t.routed), [
        format!("{} h2 3-9", day("07")), format!("{} item 12-14", day("06")), format!("{} h2 3-13", day("05")), format!("{} h2 15-19 + {beta}", day("05")),
        format!("pages/Comments.md h2 26-28 + {beta}"), format!("pages/Edges.md h2 9-15 + {beta}"), format!("pages/Edges.md h1 17-32 + {beta}"),
        format!("pages/Edges.md item 36-40 + {beta}"), format!("pages/Edges.md item 44-45 + {beta}"), "pages/Edges.md item 47-47".into(),
        "pages/Plan-B.md h2 3-5".into(), "pages/Plan.md h2 3-5".into(), "pages/Reference.md h1 1-7".into(),
        format!("pages/Syntax.md h2 8-26 + pages/Reference.md, {beta}"), "pages/Two titles.md h1 1-3".into(),
    ]);
    assert_eq!(cards(&t.mentions), ["pages/Comments.md mention 32-32", "pages/Edges.md mention 3-3", "pages/Edges.md mention 7-7", "pages/Edges.md mention 43-43"]);
    assert_eq!(cards(&t.embeds), ["pages/Edges.md embed 46-46"]);
    assert_eq!((t.routed[0].date.unwrap().to_string(), t.routed[4].date), ("2026-01-07".to_string(), None));
    assert_eq!(t.routed[1].route.scope.crumbs, ["2026-01-06"]);
    let b = x.topic("topics/Beta Plan.md");
    assert_eq!(cards(&b.routed), [
        format!("{} h2 15-19 + topics/Alpha.md", day("05")), "pages/Edges.md h2 9-15 + topics/Alpha.md".into(), "pages/Edges.md item 23-24".into(), "pages/Edges.md item 29-29".into(),
        "pages/Edges.md item 40-40".into(), "pages/Edges.md item 44-45 + topics/Alpha.md".into(), "pages/Syntax.md item 18-18".into(),
    ]);
    assert_eq!(cards(&x.topic("topics/Gamma, Delta, and More.md").mentions), [format!("{} mention 17-17 + {beta}", day("06"))]);
    // An ambiguous link is shown at each page it may mean, and never as one of them.
    let same = "pages/Same.md, topics/Same.md";
    for p in ["pages/Same.md", "topics/Same.md"] { assert_eq!(cards(&x.topic(p).mentions), [format!("pages/Syntax.md mention 26-26 ? {same}")]); }
    assert_eq!(x.resolve("twin.png", "pages/Syntax.md"), Resolved::Ambiguous(vec!["attachments/twin.png".into(), "pages/attachments/twin.png".into()]));
    // 9: a page's links to itself.
    let own = x.topic("pages/Edges.md");
    assert!(own.routed.is_empty() && own.mentions.is_empty());
    assert_eq!(x.copies().iter().map(|(p, c)| (p.as_str(), c.of.as_str(), c.sure)).collect::<Vec<_>>(), [("dailynotes/2026-01/2026-01-05-LAPTOP.md", "dailynotes/2026-01/2026-01-05.md", true)]);
    // … said of both: the note it is a copy of, and each page that is sent something in it.
    let copy = "dailynotes/2026-01/2026-01-05-LAPTOP.md".to_string();
    assert_eq!((x.copies_of("dailynotes/2026-01/2026-01-05.md"), x.copies_of(&copy)), (vec![copy.clone()], vec![]));
    let sent: Vec<String> = x.links(&copy).filter_map(|(_, m)| if let Resolved::One(p) = m { Some(p.clone()) } else { None }).collect();
    assert!(!sent.is_empty() && sent.iter().all(|p| x.topic(p).left_out == [copy.clone()]), "{sent:?}");
    assert!(x.topic("pages/Same.md").left_out.is_empty());
}

#[test]
fn names_resolve_as_a_click_does_and_never_by_a_guess() {
    let one = |p: &str| Resolved::One(p.into());
    let many = |l: &[&str]| Resolved::Ambiguous(l.iter().map(|s| s.to_string()).collect());
    let x = index([("Top.md", ""), ("a/Same.md", ""), ("b/Same.md", ""), ("a/b/Same.md", ""), ("a/v1.2.md", ""), ("a/Only.md", ""), ("a/What：now.md", "")]);
    for (name, from, want) in [
        ("Only", "Top.md", one("a/Only.md")), ("only.MD", "Top.md", one("a/Only.md")), ("v1.2", "Top.md", one("a/v1.2.md")), ("What:now", "Top.md", one("a/What：now.md")),
        // A bare name is as good for each file that has it, one beside the page too.
        ("Same", "Top.md", many(&["a/Same.md", "a/b/Same.md", "b/Same.md"])), ("Same", "a/Only.md", many(&["a/Same.md", "a/b/Same.md", "b/Same.md"])),
        // The whole path is one file's, the end of a path may be several's.
        ("b/Same", "Top.md", one("b/Same.md")), ("a/Same", "Top.md", one("a/Same.md")), ("/a/Same.md", "Top.md", one("a/Same.md")), ("b/Same", "a/b/Same.md", many(&["a/b/Same.md", "b/Same.md"])),
        ("./Same", "a/Only.md", one("a/Same.md")), ("../b/Same", "a/Only.md", one("b/Same.md")), ("./Top", "a/Only.md", Resolved::Missing),
        ("Nowhere", "Top.md", Resolved::Missing), ("ame", "Top.md", Resolved::Missing), ("", "Top.md", one("Top.md")),
    ] { assert_eq!(x.resolve(name, from), want, "{name} in {from}"); }
    // Where there is one answer it is a click's.
    let dir = crate::vfs::TestDir::new("fdl-link-index");
    for f in x.files() { std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap(); std::fs::write(dir.join(f), "").unwrap(); }
    for name in ["Only", "v1.2", "What:now", "Same", "b/Same", "a/Same", "/a/Same.md", "./Same", "../b/Same", "./Top", "Nowhere", "a/b/Same", "x/Same"] {
        for from in x.files() {
            let click = crate::markdown::resolve_wiki(name, &dir.join(from), &dir).map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/"));
            match x.resolve(name, from) { Resolved::One(p) => assert_eq!(Some(p), click, "{name} in {from}"), Resolved::Missing => assert_eq!(click, None), Resolved::Ambiguous(l) => assert!(l.contains(&click.unwrap())) }
        }
    }
    // `[…](…)`: from the page's folder, else as Obsidian also reads it.
    let x = index([("a/Same.md", ""), ("b/Same.md", ""), ("a/n.md", "## [x](Same.md)\n\n## [y](b/Same.md)\n\n## [z](../b/Same.md#H)\n")]);
    assert_eq!(x.links("a/n.md").map(|l| l.1.clone()).collect::<Vec<_>>(), [one("a/Same.md"), one("b/Same.md"), one("b/Same.md")]);
}

#[test]
fn a_name_that_comes_or_goes_changes_what_other_pages_say() {
    let mut x = index([("n.md", "## [[Topic]]\n\nwords\n"), ("a/Topic.md", "")]);
    assert_eq!(x.topic("a/Topic.md").routed.len(), 1);
    put_page(&mut x, "b/Topic.md", "");
    x.settle();
    for p in ["a/Topic.md", "b/Topic.md"] { assert_eq!(x.topic(p).routed[0].ambiguous, ["a/Topic.md", "b/Topic.md"]); }
    x.remove_file("a/Topic.md");
    x.settle();
    assert!(x.topic("b/Topic.md").routed[0].ambiguous.is_empty() && x.topic("a/Topic.md").routed.is_empty());
    x.remove_file("b/Topic.md");
    x.settle();
    assert_eq!(x.links("n.md").next().unwrap().1, &Resolved::Missing);
    // A name only a hidden folder has is taken from there, while no other file has it.
    let files = x.files().clone();
    x.set_files(files.clone(), [".kept/Topic.md".to_string()].into());
    x.settle();
    assert_eq!(x.links("n.md").next().unwrap().1, &Resolved::One(".kept/Topic.md".into()));
    x.set_files(files.into_iter().chain(["c/topic.md".to_string()]).collect(), [".kept/Topic.md".to_string()].into());
    x.settle();
    assert_eq!(x.links("n.md").next().unwrap().1, &Resolved::One("c/topic.md".into()));
}

/// An ambiguous scope hides no sure one inside it, and a sure one hides both.
#[test]
fn what_may_be_another_pages_hides_nothing() {
    let text = "## [[T]]\n\n- [[a/T]] sure\n- [[T]] not\n\n# [[a/T]]\n\n## [[T]]\n\nwords [[T]]\n\n# [[T]] [[a/T]]\n\n[[T]] [[a/T]]\n";
    let x = index([("n.md", text), ("a/T.md", ""), ("b/T.md", "")]);
    assert_eq!(cards(&x.topic("a/T.md").routed), ["n.md h2 1-4 ? a/T.md, b/T.md", "n.md item 3-3", "n.md h1 6-10", "n.md h1 12-14"]);
    assert_eq!(cards(&x.topic("b/T.md").routed), ["n.md h2 1-4 + a/T.md ? a/T.md, b/T.md", "n.md h2 8-10 ? a/T.md, b/T.md", "n.md h1 12-14 + a/T.md ? a/T.md, b/T.md"]);
    assert!(x.topic("a/T.md").mentions.is_empty() && x.topic("b/T.md").mentions.is_empty());
}

#[test]
fn a_conflict_copy_is_told_from_a_page_that_is_named_like_one() {
    let body = "# [[T]]\n\none\n\ntwo\n\nthree\n\nfour\n";
    let other = "# [[T]]\n\na\n\nb\n\nc\n\nd\n";
    let half = "# [[T]]\n\none\n\ntwo\n\nx\n\ny\n";
    let copy = |pages: &[(&str, &str)], path: &str| { let x = index(pages.iter().copied().chain([("T.md", "")])); (x.copies().get(path).map(|c| c.sure), x.topic("T.md").routed.iter().any(|c| c.source == path)) };
    let (yes, no, maybe) = ((Some(true), false), (None, true), (Some(false), true));
    // Names nobody gives a note.
    assert_eq!(copy(&[("Note.md", body), ("Note-DESKTOP-4F6G7H8.md", other)], "Note-DESKTOP-4F6G7H8.md"), yes);
    assert_eq!(copy(&[("Note.md", body), ("Note-LAPTOP-4F6G7H8-2.md", other)], "Note-LAPTOP-4F6G7H8-2.md"), yes);
    // Named like one: only what it holds can tell.
    assert_eq!(copy(&[("Setup.md", body), ("Setup-LAPTOP.md", other)], "Setup-LAPTOP.md"), maybe);
    assert_eq!(copy(&[("Setup.md", body), ("Setup-LAPTOP.md", half)], "Setup-LAPTOP.md"), maybe);
    assert_eq!(copy(&[("Setup.md", body), ("Setup-LAPTOP.md", body)], "Setup-LAPTOP.md"), yes);
    assert_eq!(copy(&[("Setup.md", body), ("Setup-LAPTOP.md", "# [[T]]\n\none\n")], "Setup-LAPTOP.md"), maybe);
    // This computer, a daily note, and a computer a daily note gave away.
    assert_eq!(copy(&[("Setup.md", body), ("Setup-HomePC.md", half)], "Setup-HomePC.md"), yes);
    assert_eq!(copy(&[("Setup.md", body), ("Setup-HomePC.md", other)], "Setup-HomePC.md"), maybe);
    let day = [("daily/2026-01-05.md", body), ("daily/2026-01-05-WORKBOX.md", half), ("Setup.md", body), ("Setup-WORKBOX.md", half)];
    assert_eq!((copy(&day, "daily/2026-01-05-WORKBOX.md"), copy(&day, "Setup-WORKBOX.md")), (yes, yes));
    // Ordinary notes.
    for p in ["Plan-B.md", "Plan-draft.md", "Plan-2.md", "Plan-UK.md", "Plan-2026.md"] { assert_eq!(copy(&[("Plan.md", body), (p, body)], p), no, "{p}"); }
    assert_eq!(copy(&[("Plan-WORKBOX.md", body)], "Plan-WORKBOX.md"), no, "nothing it would be a copy of");
    assert_eq!(copy(&[("a/Plan.md", body), ("Plan-WORKBOX.md", body)], "Plan-WORKBOX.md"), no, "in another folder");
    // The page it was a copy of goes: shown again.
    let mut x = index([("T.md", ""), ("Note.md", body), ("Note-DESKTOP-4F6G7H8.md", body)]);
    x.remove_file("Note.md");
    x.settle();
    assert_eq!((x.copies().len(), x.topic("T.md").routed.len()), (0, 1));
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 }
    fn below(&mut self, n: usize) -> usize { (self.next() % n as u64) as usize }
    fn pick<'a>(&mut self, l: &[&'a str]) -> &'a str { l[self.below(l.len())] }
}

const NAMES: &[&str] = &["Alpha", "Beta", "Gamma, D", "v1.2", "daily/2026-01-05", "daily/2026-01-06", "Alpha-BOX", "Alpha-HOMEPC", "Beta-LAPTOP-1A2B3C4", "daily/2026-01-05-BOX", "Alpha-B", "alpha"];
fn path(r: &mut Rng) -> String { format!("{}{}.md", r.pick(&["", "", "a/", "a/b/", "b/"]), r.pick(NAMES)) }

fn page(r: &mut Rng) -> String {
    let mut out = String::new();
    if r.below(6) == 0 { out += "---\nup: \"[[Alpha]]\"\n---\n"; }
    for _ in 0..r.below(8) {
        let link = |r: &mut Rng| {
            let n = r.pick(NAMES);
            match r.below(8) { 0 => format!("[[a/{n}]]"), 1 => format!("[[./{n}]]"), 2 => format!("[[{n}#H|x]]"), 3 => format!("[x](<{n}.md>)"), 4 => format!("![[{n}]]"), 5 => format!("[[{n}.md]]"), _ => format!("[[{n}]]") }
        };
        let (l, m) = (link(r), link(r));
        out += &match r.below(9) { 0 => format!("# {l}\n\n"), 1 => format!("## {l} - {m}\n\n"), 2 => format!("### {l}\n\n"), 3 => format!("- {l}\n    - {m}\n- x\n\n"), 4 => format!("> {l}\n\n"), 5 => format!("```\n# {l}\n```\n\n"), 6 => format!("%%\n{l}\n%%\n\n"), 7 => format!("| {} |\n| - |\n| w |\n\n", l.replace('|', "\\|")), _ => format!("Words {l} and {m}\n\n") };
    }
    out
}

/// Random changes, a few at a time, leave the index as one made afresh of what is there then: every
/// table of it, so every answer.
#[test]
fn changes_one_by_one_make_the_index_of_the_whole() {
    let seeds = std::env::var("FDL_FUZZ_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(60u64);
    for seed in 1..=seeds {
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut now: BTreeMap<String, Option<String>> = BTreeMap::new();
        let mut hidden = BTreeSet::new();
        let mut x = index([]);
        for step in 0..40 {
            for _ in 0..1 + r.below(3) {
                let p = path(&mut r);
                let some = (!now.is_empty()).then(|| now.keys().nth(r.below(now.len())).unwrap().clone());
                match (r.below(8), some) {
                    // Edited, or new.
                    (0..=3, _) => { let t = page(&mut r); put_page(&mut x, &p, &t); now.insert(p, Some(t)); }
                    (4, Some(q)) => { x.remove_file(&q); now.remove(&q); }
                    // Renamed, over another or not.
                    (5, Some(q)) => { let t = now.remove(&q).unwrap(); x.remove_file(&q); if let Some(t) = &t { put_page(&mut x, &p, t); } else { x.remove_file(&p); x.add_file(&p); } now.insert(p, t); }
                    // There, but not read: still online only.
                    (6, _) => { x.remove_page(&p); x.add_file(&p); now.insert(p, None); }
                    _ => { hidden = if r.below(2) == 0 { BTreeSet::new() } else { [format!(".k/{}.md", r.pick(NAMES))].into() }; x.set_files(now.keys().cloned().collect(), hidden.clone()); }
                }
            }
            x.settle();
            let mut whole = LinkIndex::new(days(), "homepc");
            whole.set_files(now.keys().cloned().collect(), hidden.clone());
            for (p, t) in &now { if let Some(t) = t { put_page(&mut whole, p, t); } }
            whole.settle();
            assert!(x == whole, "seed {seed}, step {step}:\n{x:#?}\n{whole:#?}");
            for p in now.keys() { assert_eq!(x.topic(p), whole.topic(p)); }
        }
    }
}

fn joined(g: &graph::Graph) -> Vec<String> {
    let n = |i: u32| { let n = &g.nodes[i as usize]; if n.kind == graph::Kind::Missing { format!("?{}", n.path) } else { n.path.clone() } };
    g.edges.iter().map(|e| format!("{} {} {}", n(e.a), if e.route { "=" } else { "-" }, n(e.b))).collect()
}

/// Notes and missing names, a pair joined once however often it is linked, a route over a mention;
/// no attachment, no conflict copy, nothing hidden; an ambiguous link joins each note it may mean.
#[test]
fn a_graph_of_notes_and_missing_names() {
    let x = index([
        ("a.md", "[[b]] and [[b]]\n\n![[Plan.docx]] [[Later]] [[a]]"), ("b.md", "## [[a]]\n\nx"), ("alone.md", "word"), ("daily/2026-01-05.md", "- [[a]]\n\n[[later]] ![[b]]"),
        ("x/same.md", ""), ("y/same.md", ""), ("c.md", "[[same]]"), ("b-LAPTOP-AB12CD3.md", "## [[alone]]\n\nx"),
    ]);
    let g = x.graph(|p| Some(format!("id {p}")));
    assert_eq!(g.nodes.iter().map(|n| n.path.as_str()).collect::<Vec<_>>(), ["a.md", "alone.md", "b.md", "c.md", "daily/2026-01-05.md", "x/same.md", "y/same.md", "Later"]);
    assert_eq!(joined(&g), ["a.md = b.md", "a.md = daily/2026-01-05.md", "a.md - ?Later", "b.md - daily/2026-01-05.md", "c.md - x/same.md", "c.md - y/same.md", "daily/2026-01-05.md - ?Later"]);
    let n = |p: &str| g.nodes.iter().find(|n| n.path == p).unwrap();
    assert!(n("a.md").topic && !n("b.md").topic && !n("Later").topic);
    assert_eq!((n("Later").kind, n("Later").asked_in.as_deref(), n("Later").id.as_deref()), (graph::Kind::Missing, Some("a.md"), None));
    assert_eq!((n("daily/2026-01-05.md").kind, n("daily/2026-01-05.md").name.as_str(), n("a.md").id.as_deref()), (graph::Kind::Day, "2026-01-05", Some("id a.md")));
    let left = |g: graph::Graph| g.nodes.into_iter().map(|n| n.path).collect::<Vec<_>>();
    assert_eq!(left(g.shown(false, false)), ["a.md", "b.md", "c.md", "daily/2026-01-05.md", "x/same.md", "y/same.md"]);
    assert_eq!(left(g.shown(true, false)).len(), 7);
    assert_eq!(left(g.near("b.md", 1)), ["a.md", "b.md", "daily/2026-01-05.md"]);
    assert_eq!(joined(&g.near("b.md", 1)).len(), 3);
    assert_eq!(left(g.near("b.md", 2)), ["a.md", "b.md", "daily/2026-01-05.md", "Later"]);
    assert!(left(g.near("Later", 1)).is_empty());
}

/// The fixture vault's: what each page is joined to is what its topic and its own links say.
#[test]
fn the_fixture_vaults_graph() {
    let x = fixture();
    let g = x.graph(|_| None);
    let copy = "dailynotes/2026-01/2026-01-05-LAPTOP.md";
    assert!(x.copies()[copy].sure);
    let notes: Vec<&String> = x.files().iter().filter(|p| is_page(p) && *p != copy).collect();
    assert_eq!(g.nodes.iter().filter(|n| n.kind != graph::Kind::Missing).map(|n| &n.path).collect::<Vec<_>>(), notes);
    assert!(g.nodes.iter().all(|n| !n.path.contains(".obsidian") && !n.path.contains(".github") && !n.path.contains(".trash") && !crate::doc_kind::names_file(&n.path)));
    let routed = |a: &str, b: &str| g.edges.iter().any(|e| { let p = |i: u32| g.nodes[i as usize].path.as_str(); e.route && ((p(e.a), p(e.b)) == (a, b) || (p(e.a), p(e.b)) == (b, a)) });
    for t in ["topics/Alpha.md", "topics/Beta Plan.md"] {
        for c in x.topic(t).routed { assert!(routed(t, &c.source), "{t} {}", c.source); }
        assert!(g.nodes.iter().any(|n| n.path == t && n.topic));
    }
    let d = g.degrees();
    let same = g.nodes.iter().position(|n| n.path == "topics/Alpha.md").unwrap();
    let around: std::collections::BTreeSet<String> = { let t = x.topic("topics/Alpha.md"); t.routed.iter().chain(&t.mentions).chain(&t.embeds).map(|c| c.source.clone()).chain(x.links("topics/Alpha.md").flat_map(|(_, m)| m.pages().to_vec())).collect() };
    assert_eq!(d[same] as usize, around.len());
    assert_eq!(x.graph(|_| None), g);
}
