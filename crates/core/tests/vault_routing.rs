//! An Obsidian vault opened in place (docs/design/obsidian-vault.md): a made-up one
//! (`fixtures/vault-routing`), copied to a temporary folder for each test.

use fdl_core::store::Store;
use fdl_core::vault::{LinkPath, NewNotes, OpenWith, VaultProfile};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/vault-routing");

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() { copy(&src, &dst) } else { std::fs::copy(&src, &dst).unwrap(); }
    }
}

/// Every file and folder under `dir`, hidden ones too, with what each file holds.
fn tree(dir: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Option<Vec<u8>>>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            if p.is_dir() { out.insert(rel, None); walk(root, &p, out) } else { out.insert(rel, Some(std::fs::read(&p).unwrap())); }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// A copy of the fixture, and this computer's data apart from everyone's (`QUIET_MD_HOME`: one for
/// all of this file's tests, set before any store opens; each vault's data is by its path).
fn vault(name: &str) -> fdl_core::vfs::TestDir {
    static HOME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    HOME.get_or_init(|| {
        let home = std::env::temp_dir().join(format!("quiet-vault-routing-home-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        // SAFETY: once, before anything here reads the environment.
        unsafe { std::env::set_var("QUIET_MD_HOME", &home) };
        home
    });
    let dir = fdl_core::vfs::TestDir::new(&format!("fdl-vault-{name}"));
    copy(Path::new(FIXTURE), &dir);
    dir
}

#[test]
fn the_vaults_own_settings_are_read() {
    let dir = vault("profile");
    let before = tree(&dir);
    let p = VaultProfile::find(&dir.join("dailynotes/2026-01")).unwrap();
    assert_eq!(p.root, dir.to_path_buf());
    assert_eq!((p.daily_folder.as_str(), p.daily_format.as_str()), ("dailynotes", "YYYY-MM/YYYY-MM-DD"));
    assert_eq!((p.new_notes.clone(), p.links, p.wiki_links, p.always_update_links), (NewNotes::Folder("topics".into()), LinkPath::Shortest, true, true));
    assert_eq!(p.open_with, OpenWith::DailyNote);
    assert_eq!((p.attachments(&dir.join("pages")), p.new_note_dir(&dir.join("pages")), p.daily_dir()), (dir.join("attachments"), dir.join("topics"), dir.join("dailynotes")));
    assert_eq!(before, tree(&dir));
}

/// Opened, listed, searched, every page read and a page shown in an editor, then closed: not a file
/// more, not a byte changed. Quiet's own files about the vault are in this computer's data (F2).
#[test]
fn browsing_a_vault_adds_and_changes_nothing() {
    let dir = vault("browse");
    let before = tree(&dir);
    for round in 0..2 {
        let mut s = Store::open_at(dir.to_path_buf()).unwrap();
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
        let list = s.list();
        let found: Vec<&str> = list.iter().filter(|e| e.meta.folder.is_none()).map(|e| e.meta.rel.as_str()).collect();
        assert_eq!(found.iter().filter(|r| r.ends_with(".md")).count(), 16, "{found:?}");
        assert!(!found.iter().any(|r| r.contains(".github") || r.contains(".trash") || r.contains(".obsidian")), "{found:?}");
        assert!(list.iter().any(|e| e.body.contains("Kick-off")) && !list.iter().any(|e| e.body.contains("Instructions for a tool") || e.body.contains("Obsidian put this away")));
        let hits = |q: &str| list.iter().filter(|e| fdl_core::search::has_all(&e.body, &e.body.to_lowercase(), q, Default::default())).count();
        assert_eq!((hits("second point"), hits("instructions")), (1, 0));
        for e in list.iter().filter(|e| e.meta.folder.is_none()) {
            s.load(&e.id).unwrap();
            s.load_for_edit(&e.id, false).unwrap();
            assert!(s.refresh_external(&e.id).unwrap().is_none());
            s.remember_scroll(&e.id, Some((1, 2.)));
            s.forget_loaded(&e.id);
        }
        assert!(s.list_trash().is_empty() && s.commented().is_empty());
        s.flush_view_state().unwrap();
        Store::unused_assets_at(dir.to_path_buf(), vec![], vec![]).unwrap();
        Store::prune_backups(&dir);
        drop(s);
        assert_eq!(before.keys().collect::<Vec<_>>(), tree(&dir).keys().collect::<Vec<_>>(), "round {round}");
        assert!(before == tree(&dir), "round {round}: a file's bytes changed");
    }
}

/// `[[SKILL]]` names nothing a person wrote: `.github/` and `.trash/` are never looked in, neither
/// where the visible folders have the name nor where they have not (F5).
#[test]
fn a_tools_folders_are_never_resolved_into() {
    use fdl_core::markdown::{link_files, resolve_wiki};
    let dir = vault("hidden");
    let page = dir.join("pages/Syntax.md");
    for name in ["SKILL", "SKILL.md", "Discarded", "skills/SKILL"] {
        assert_eq!(resolve_wiki(name, &page, &dir), None, "{name}");
        assert_eq!(link_files(name, &dir, true), Some(vec![]), "{name}");
    }
    // under another hidden folder too, which is looked in when nothing visible has the name
    copy(&dir.join(".github"), &dir.join(".kept/.github"));
    std::fs::write(dir.join(".kept/Aside.md"), "aside").unwrap();
    assert_eq!(resolve_wiki("SKILL", &page, &dir), None);
    assert_eq!(resolve_wiki("Aside", &page, &dir), Some(dir.join(".kept/Aside.md")));
    assert_eq!(link_files("Same", &dir, true).unwrap().len(), 2, "an ambiguous name keeps every candidate");
}

fn rel(s: &Store, id: &str) -> String { s.file_path(id).unwrap().strip_prefix(s.top_dir()).unwrap().to_string_lossy().replace('\\', "/") }
fn id_of(list: &[fdl_core::store::Entry], rel: &str) -> String { list.iter().find(|e| e.meta.rel == rel).unwrap_or_else(|| panic!("{rel}")).id.clone() }

/// What a topic page is told, through the library: kept between launches, right after a save, a
/// rename and a removal here, and after a change outside once the library is listed again; the vault as it was.
#[test]
fn a_topic_shows_what_is_sent_to_it() {
    let dir = vault("topic");
    let before = tree(&dir);
    for _ in 0..2 {
        let mut s = Store::open_at(dir.to_path_buf()).unwrap();
        let list = s.list();
        let t = s.topic(&id_of(&list, "topics/Alpha.md")).unwrap();
        assert_eq!((t.vault.as_path(), t.path.as_str(), t.whole, t.unread), (dir.path(), "topics/Alpha.md", true, 0));
        assert_eq!((t.topic.routed.len(), t.topic.mentions.len(), t.topic.embeds.len()), (15, 4, 1));
        let first = &t.topic.routed[0];
        assert_eq!((rel(&s, &t.ids[&first.source]), first.date.unwrap().to_string()), ("dailynotes/2026-01/2026-01-07.md".into(), "2026-01-07".into()));
        assert!(t.topic.routed.iter().flat_map(|c| &c.with).all(|p| t.ids.contains_key(p)));
        // The page as the editor has it (pictures and embeds in place) has each scope where it says.
        for c in t.topic.routed.iter().chain(&t.topic.mentions) {
            let doc = s.load(&t.ids[&c.source]).unwrap();
            if c.route.scope.part != fdl_core::sections::Part::Props { assert_eq!(fdl_core::sections::find(&doc, &c.route.scope), fdl_core::sections::Found::One(c.route.at.clone()), "{c:?}"); }
        }
        assert_eq!(s.links_out(&id_of(&list, "pages/Two titles.md")).len(), 1);
        drop(s);
        assert!(before == tree(&dir));
    }
    let mut s = Store::open_at(dir.to_path_buf()).unwrap();
    let list = s.list();
    let (alpha, page) = (id_of(&list, "topics/Alpha.md"), id_of(&list, "pages/Two titles.md"));
    let count = |s: &mut Store, id: &str| s.topic(id).unwrap().topic.routed.len();
    assert_eq!(count(&mut s, &alpha), 15);
    // Saved here: known at once.
    let mut doc = s.load_for_edit(&page, false).unwrap();
    doc.blocks.remove(0);
    s.save(&page, &doc).unwrap();
    assert_eq!(count(&mut s, &alpha), 14);
    // Changed outside: once listed.
    std::fs::write(dir.join("pages/Two titles.md"), "## [[Alpha]]\n\none\n\n## [[Alpha]]\n\ntwo\n").unwrap();
    s.list();
    assert_eq!(count(&mut s, &alpha), 16);
    // The topic renamed: the links follow, and so does what they mean.
    s.rename(&alpha, "Omega").unwrap();
    assert_eq!((rel(&s, &alpha), count(&mut s, &alpha)), ("topics/Omega.md".into(), 16));
    s.list();
    assert_eq!(count(&mut s, &alpha), 16);
    s.delete(&page, None).unwrap();
    assert_eq!(count(&mut s, &alpha), 14);
}

/// A folder that is no vault has none of it; a vault in a library, or a library in one, has.
#[test]
fn only_a_vaults_pages_have_topics() {
    let dir = vault("nested");
    let top = fdl_core::vfs::TestDir::new("fdl-vault-around");
    std::fs::write(top.join("Alpha.md"), "").unwrap();
    std::fs::write(top.join("n.md"), "# [[Alpha]]\n").unwrap();
    copy(&dir, &top.join("sub/vault"));
    let mut s = Store::open_at(top.to_path_buf()).unwrap();
    let list = s.list();
    assert!(s.topic(&id_of(&list, "Alpha.md")).is_none());
    let t = s.topic(&id_of(&list, "sub/vault/topics/Alpha.md")).unwrap();
    assert_eq!((t.path.as_str(), t.topic.routed.len()), ("topics/Alpha.md", 15));
    // Only the topics open: the rest of the vault is not in the library, and says so by having no source.
    std::fs::write(dir.join("topics/Beta Plan.md"), "## [[Alpha]]\n").unwrap();
    let mut s = Store::open_at(dir.join("topics")).unwrap();
    let list = s.list();
    let t = s.topic(&id_of(&list, "Alpha.md")).unwrap();
    assert_eq!((t.path.as_str(), t.topic.routed.len(), t.topic.routed[0].source.as_str()), ("topics/Alpha.md", 1, "topics/Beta Plan.md"));
}

#[test]
fn the_check_reports_and_changes_nothing() {
    use fdl_core::store::vault_check::{Code, check};
    let dir = vault("check");
    std::fs::write(dir.join("pages/Setup.md"), "one\n").unwrap();
    std::fs::write(dir.join("pages/Setup-LAPTOP.md"), "two\n").unwrap();
    std::fs::write(dir.join("pages/Broken.md"), [0xff, 0xfe, 0x00]).unwrap();
    let before = tree(&dir);
    let r = check(&dir);
    assert!(before == tree(&dir));
    let of = |c: Code| r.issues.iter().filter(|i| i.code == c).map(|i| (i.path.as_str(), i.line, i.what.as_str())).collect::<Vec<_>>();
    assert_eq!(of(Code::ConflictCopy), [("dailynotes/2026-01/2026-01-05-LAPTOP.md", 0, "")]);
    assert_eq!(of(Code::MaybeCopy), [("pages/Setup-LAPTOP.md", 0, "")]);
    assert_eq!(of(Code::AmbiguousLink), [("pages/Syntax.md", 26, "Same"), ("pages/Syntax.md", 26, "twin.png")]);
    assert_eq!(of(Code::UnresolvedLink), [("pages/Syntax.md", 26, "SKILL")]);
    assert_eq!(of(Code::SameName), [("pages/Same.md", 0, "")]);
    assert_eq!(of(Code::Unreadable).iter().map(|i| i.0).collect::<Vec<_>>(), ["pages/Broken.md"]);
    assert_eq!((of(Code::NotByteForByte), of(Code::OnlineOnly), of(Code::Incomplete)), (vec![], vec![], vec![]));
    assert_eq!((r.notes, r.problems()), (19, 4));
}

/// 5,000 notes: reading and indexing them all, one of them changed, and asking. Printed with `--nocapture`.
#[test]
fn five_thousand_notes_are_indexed() {
    let dir = vault("many");
    for d in ["topics", "dailynotes", "pages"] { std::fs::remove_dir_all(dir.join(d)).unwrap(); }
    for d in ["topics", "pages"] { std::fs::create_dir_all(dir.join(d)).unwrap(); }
    for t in 0..400 { std::fs::write(dir.join(format!("topics/Topic {t}.md")), "").unwrap(); }
    let note = |n: usize| {
        let mut s = format!("# Note {n}\n\n");
        for h in 0..5 { s += &format!("## [[Topic {}]] - [[Topic {}]]\n\nSome words of note {n}, about [[Topic {}]].\n\n- [ ] A task for [[Topic {}]]\n    - with a child\n- An item\n\n### Details\n\nMore words, and more, so that it is about as long as a note is.\n\n", (n + h) % 400, (n * 7 + h) % 400, (n * 3 + h) % 400, (n * 5 + h) % 400); }
        s
    };
    let at = |n: usize| if n < 2000 { format!("dailynotes/{:04}-{:02}/{:04}-{:02}-{:02}.md", 2020 + n / 336, n / 28 % 12 + 1, 2020 + n / 336, n / 28 % 12 + 1, n % 28 + 1) } else { format!("pages/Note {n}.md") };
    for n in 0..4600 { let p = dir.join(at(n)); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, note(n)).unwrap(); }
    let mut s = Store::open_at(dir.to_path_buf()).unwrap();
    let took = |what: &str, t: std::time::Instant| eprintln!("{what}: {:.1} ms", t.elapsed().as_secs_f64() * 1000.);
    let t = std::time::Instant::now();
    let list = s.list();
    took("listed, every note read", t);
    let topic = id_of(&list, "topics/Topic 7.md");
    let t = std::time::Instant::now();
    let first = s.topic(&topic).unwrap().topic;
    took("index built, asked once", t);
    let t = std::time::Instant::now();
    s.topic(&topic).unwrap();
    took("asked again", t);
    let t = std::time::Instant::now();
    let job = s.links_job(&topic).unwrap();
    took("made ready to ask on another thread", t);
    job.run().unwrap();
    let page = id_of(&list, &at(2500));
    let mut doc = s.load_for_edit(&page, false).unwrap();
    doc.blocks.extend(fdl_core::markdown::parse_file("## [[Topic 7]]\n\nNew.\n", "", None).blocks);
    s.save(&page, &doc).unwrap();
    let t = std::time::Instant::now();
    let then = s.topic(&topic).unwrap().topic;
    took("one note saved, asked", t);
    assert_eq!(then.routed.len(), first.routed.len() + 1);
    let t = std::time::Instant::now();
    s.list();
    took("listed again", t);
    let t = std::time::Instant::now();
    s.topic(&topic).unwrap();
    took("asked after it", t);
    drop(s);
    let mut s = Store::open_at(dir.to_path_buf()).unwrap();
    let t = std::time::Instant::now();
    s.list();
    took("next launch, listed from the cache", t);
    let t = std::time::Instant::now();
    assert_eq!(s.topic(&topic).unwrap().topic, then);
    took("index built from it, asked", t);
}

/// The page an ambiguous link was said to mean, and how a topic is listed: kept on this computer by
/// the pages' ids, through a rename and another launch, with the vault as it was.
#[test]
fn what_a_link_was_said_to_mean_is_remembered() {
    use fdl_core::topic_list::{Filter, Order, View, What};
    let dir = vault("choices");
    std::fs::write(dir.join("pages/Asks.md"), "## [[Same]]\n\nWhich?\n").unwrap();
    std::fs::write(dir.join("pages/Too.md"), "## [[Same]]\n\nHere too.\n").unwrap();
    let before = tree(&dir);
    let mut s = Store::open_at(dir.to_path_buf()).unwrap();
    let list = s.list();
    let (a, b, asks) = (id_of(&list, "topics/Same.md"), id_of(&list, "pages/Same.md"), id_of(&list, "pages/Asks.md"));
    let of = |s: &mut Store, id: &str| s.topic(id).unwrap().topic.routed.iter().map(|c| (c.source.clone(), c.ambiguous.len(), c.chosen.len())).collect::<Vec<_>>();
    let both = [("pages/Asks.md".to_string(), 2, 0), ("pages/Too.md".to_string(), 2, 0)];
    assert!(of(&mut s, &a) == both && of(&mut s, &b) == both);
    s.choose_link(&asks, "Same", Some(&a)).unwrap();
    // For that page's link only.
    let after = |s: &mut Store| assert_eq!((of(s, &a), of(s, &b)), (vec![("pages/Asks.md".into(), 0, 2), both[1].clone()], vec![both[1].clone()]));
    after(&mut s);
    let v = View { order: Order::Strongest, filters: vec![Filter { what: What::Daily, not: true }], ..Default::default() };
    s.set_topic_view(&a, &v).unwrap();
    drop(s);
    assert!(before == tree(&dir));
    let mut s = Store::open_at(dir.to_path_buf()).unwrap();
    s.list();
    after(&mut s);
    assert_eq!((s.topic_view(&a), s.topic_view(&b)), (v, View::default()));
    s.choose_link(&asks, "same", None).unwrap();
    s.set_topic_view(&a, &View::default()).unwrap();
    assert!(of(&mut s, &a) == both && of(&mut s, &b) == both);
    s.choose_link(&asks, "Same", Some(&b)).unwrap();
    s.rename(&b, "Other").unwrap();
    assert_eq!(of(&mut s, &b).len(), 2, "both links follow the renamed page's name");
    assert!(before.iter().filter(|(p, _)| p.starts_with("topics/")).all(|(p, v)| tree(&dir).get(p) == Some(v)));
}

/// A topic's sections as their pages have them, read on another thread; and an answer asked for
/// before the last save doesn't put the index back.
#[test]
fn a_topics_sections_are_read_elsewhere() {
    use fdl_core::store::Want;
    let dir = vault("sections");
    std::fs::write(dir.join("pages/Shows.md"), "## [[Alpha]]\n\n![[Plan]]\n\n![[twin.png]]\n\n- one\n    - two\n").unwrap();
    let before = tree(&dir);
    let mut s = Store::open_at(dir.to_path_buf()).unwrap();
    let list = s.list();
    let (alpha, page) = (id_of(&list, "topics/Alpha.md"), id_of(&list, "pages/Shows.md"));
    let t = s.topic(&alpha).unwrap();
    let mut wants: Vec<Want> = vec![];
    for c in &t.topic.routed {
        let id = &t.ids[&c.source];
        match wants.iter_mut().find(|w| w.page == *id) { Some(w) => w.keys.push(c.route.scope.clone()), None => wants.push(Want { page: id.clone(), keys: vec![c.route.scope.clone()] }) }
    }
    let job = s.sections_job(wants.clone());
    let got = std::thread::spawn(move || job.run()).join().unwrap();
    assert!(got.iter().flatten().all(Option::is_some) && got.iter().flatten().count() == 16);
    let shows = got[wants.iter().position(|w| w.page == page).unwrap()][0].as_ref().unwrap();
    assert_eq!((shows.blocks.len(), &*shows.text), (4, "alpha\n![[plan]]\none\ntwo"));
    assert_eq!(shows.embeds["Plan"].as_deref(), Some(id_of(&list, "pages/Plan.md").as_str()));
    assert!(matches!(&shows.blocks[2].kind, fdl_core::model::BlockKind::Image { src, .. } if src.ends_with("twin.png")));
    assert!(before == tree(&dir));
    // Changed since: not guessed at. A page that is gone: none of it.
    std::fs::write(dir.join("pages/Shows.md"), "## [[Alpha]] now\n").unwrap();
    std::fs::remove_file(dir.join("dailynotes/2026-01/2026-01-07.md")).unwrap();
    let got = s.sections_job(wants.clone()).run();
    let at = |rel: &str| &got[wants.iter().position(|w| w.page == id_of(&list, rel)).unwrap()];
    assert!(at("pages/Shows.md")[0].is_none() && at("dailynotes/2026-01/2026-01-07.md").iter().all(Option::is_none));
    // Asked before a save and run after an answer that has it.
    s.list();
    let old = s.links_job(&alpha).unwrap();
    let mut doc = s.load_for_edit(&page, false).unwrap();
    doc.blocks.extend(fdl_core::markdown::parse_file("## [[Alpha]]\n\nNew.\n", "", None).blocks);
    s.save(&page, &doc).unwrap();
    let now = s.topic(&alpha).unwrap().topic;
    assert_eq!(old.run().unwrap().topic, now);
    assert_eq!(s.topic(&alpha).unwrap().topic, now);
}
