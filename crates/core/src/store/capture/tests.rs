use super::*;
use crate::vfs::TestDir;

const APP: &str = r#"{"attachmentFolderPath":"attachments","newLinkFormat":"shortest","newFileLocation":"folder","newFileFolderPath":"topics","openBehavior":"daily"}"#;

/// A vault as the fixture's, `files` in it.
struct Vault(TestDir);
impl Vault {
    fn new(name: &str, app: &str, files: &[(&str, &str)]) -> Vault {
        let v = Vault(TestDir::new(&format!("fdl-capture-{name}")).canonical());
        v.write(".obsidian/app.json", app);
        v.write(".obsidian/daily-notes.json", r#"{"folder":"dailynotes","format":"YYYY-MM/YYYY-MM-DD"}"#);
        for (p, t) in files { v.write(p, t); }
        v
    }
    fn write(&self, rel: &str, text: &str) { let p = self.0.join(rel); crate::vfs::create_dir_all(p.parent().unwrap()).unwrap(); crate::vfs::write(p, text).unwrap(); }
    fn read(&self, rel: &str) -> String { crate::vfs::read_to_string(self.0.join(rel)).unwrap() }
    fn open(&self) -> Store { let mut s = Store::open_at(self.0.to_path_buf()).unwrap(); s.list(); s }
    fn id(&self, s: &mut Store, rel: &str) -> String { s.list(); s.page_at(&self.0.join(rel)).unwrap_or_else(|| panic!("{rel}")) }
    /// Every file and folder in it, with what is in each file.
    fn all(&self) -> Vec<(String, Option<Vec<u8>>)> {
        fn walk(root: &Path, d: &Path, out: &mut Vec<(String, Option<Vec<u8>>)>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let rel = e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                if e.path().is_dir() { out.push((rel, None)); walk(root, &e.path(), out) } else { out.push((rel, Some(std::fs::read(e.path()).unwrap()))) }
            }
        }
        let mut out = vec![];
        walk(&self.0, &self.0, &mut out);
        out.sort();
        out
    }
    fn names(&self, dir: &str) -> Vec<String> { let mut v: Vec<String> = std::fs::read_dir(self.0.join(dir)).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(); v.sort(); v }
}
impl Drop for Vault { fn drop(&mut self) { if let Some(d) = crate::library_paths::apart(&self.0) { let _ = crate::vfs::remove_dir_all(d); } } }

fn day(year: i64, month: u32, day: u32) -> Day { Day { year, month, day } }
fn draft(text: &str) -> Document { crate::markdown::parse_file(text, "", None) }

/// A draft whose file was made but could not be opened then: tried again, it is that file's page, with what was typed since, once.
#[test]
fn a_draft_that_made_its_file_goes_on_in_it() {
    let v = Vault::new("made", APP, &[]);
    let mut s = v.open();
    let at = s.vault(None).unwrap().daily_path(day(2026, 2, 1)).unwrap();
    let first = draft("# 2026-02-01\n\nfirst");
    assert_eq!(s.make_page(&at, &first).unwrap(), Made::New(at.clone()));
    s.list();
    let id = s.page_at(&at).unwrap();
    s.load_for_edit(&id, false).unwrap();
    s.read_as_made(&id, &at, &first);
    assert!(!s.changed_outside(&id));
    s.save_editor(&id, &draft("# 2026-02-01\n\nfirst words")).unwrap();
    assert_eq!(v.read("dailynotes/2026-02/2026-02-01.md"), "# 2026-02-01\n\nfirst words\n");
    // written in outside before it was tried again: both
    v.write("dailynotes/2026-02/2026-02-01.md", "# 2026-02-01\n\nfirst\n\ntheirs\n");
    s.load_for_edit(&id, false).unwrap();
    s.read_as_made(&id, &at, &first);
    s.save_editor(&id, &draft("# 2026-02-01\n\nfirst words")).unwrap();
    assert_eq!(v.read("dailynotes/2026-02/2026-02-01.md"), "# 2026-02-01\n\nfirst words\n\ntheirs\n");
}

#[test]
fn a_daily_note_is_made_once_with_its_months_folder() {
    let v = Vault::new("daily", APP, &[("dailynotes/2026-01/2026-01-31.md", "# 2026-01-31\n\nold\n")]);
    let mut s = v.open();
    let before = v.all();
    let at = s.vault(None).unwrap().daily_path(day(2026, 2, 1)).unwrap();
    assert_eq!(at, v.0.join("dailynotes/2026-02/2026-02-01.md"));
    assert_eq!(v.all(), before, "asking where it is makes nothing");
    assert_eq!(s.make_page(&at, &draft("# 2026-02-01\n\nfirst")).unwrap(), Made::New(at.clone()));
    assert_eq!(v.read("dailynotes/2026-02/2026-02-01.md"), "# 2026-02-01\n\nfirst\n");
    // there by now: left as it is, and said
    assert_eq!(s.make_page(&at, &draft("# 2026-02-01\n\nsecond")).unwrap(), Made::There(at.clone()));
    assert_eq!(v.read("dailynotes/2026-02/2026-02-01.md"), "# 2026-02-01\n\nfirst\n");
    s.list();
    let days: Vec<String> = s.daily_notes(None).iter().map(|d| d.day.to_string()).collect();
    assert_eq!(days, ["2026-01-31", "2026-02-01"]);
    // one that can't be made leaves no folder behind
    v.write("blocked", "a file");
    assert!(make_new(&v.0.join("blocked/2026-03/x.md"), b"x").is_err());
    let before = v.all();
    assert!(make_new(&v.0.join("new/2026-03/a\0b.md"), b"x").is_err());
    assert_eq!(v.all(), before);
}

#[test]
fn of_many_who_make_a_file_at_once_one_does() {
    let v = Vault::new("race", APP, &[]);
    for round in 0..20 {
        let at = v.0.join(format!("dailynotes/{round}/note.md"));
        let made: Vec<bool> = std::thread::scope(|t| {
            let all: Vec<_> = (0..6).map(|i| { let at = &at; t.spawn(move || matches!(make_new(at, format!("by {i}").as_bytes()).unwrap(), Made::New(_)).then_some(i)) }).collect();
            all.into_iter().map(|h| h.join().unwrap()).map(|w| w.inspect(|i| assert_eq!(crate::vfs::read_to_string(&at).unwrap(), format!("by {i}"))).is_some()).collect()
        });
        assert_eq!(made.iter().filter(|m| **m).count(), 1, "round {round}");
    }
}

#[test]
fn a_draft_goes_after_what_came_meanwhile() {
    let text = |d: &Document| crate::markdown::write_file(d, "", None);
    let head = "2026-02-01";
    let merged = |there: &str, mine: &str| text(&merge_draft(&draft(there), &draft(mine), head));
    assert_eq!(merged("# 2026-02-01\n\ntheirs\n", "# 2026-02-01\n\nmine\n"), "# 2026-02-01\n\ntheirs\n\nmine\n");
    assert_eq!(merged("theirs, no heading\n", "# 2026-02-01\n\nmine\n"), "theirs, no heading\n\nmine\n");
    assert_eq!(merged("", "# 2026-02-01\n\nmine\n"), "# 2026-02-01\n\nmine\n");
    // the heading reworded is something written
    assert_eq!(merged("# 2026-02-01\n\ntheirs\n", "# 2026-02-01, a Sunday\n\nmine\n"), "# 2026-02-01\n\ntheirs\n\n# 2026-02-01, a Sunday\n\nmine\n");
}

#[test]
fn a_links_page_goes_where_the_vault_says() {
    let v = Vault::new("links", APP, &[("topics/Alpha.md", ""), ("Projects/One.md", "")]);
    let set = VaultProfile::of(&v.0);
    let from = v.0.join("dailynotes/2026-01/2026-01-05.md");
    let page = |name: &str| page_for_link(&set, &from, name).map(|p| p.strip_prefix(&*v.0).unwrap().to_string_lossy().replace('\\', "/"));
    for (name, want) in [("New topic", "topics/New topic.md"), ("Gamma, Delta, and More", "topics/Gamma, Delta, and More.md"), ("New.md", "topics/New.md"), ("v1.2", "topics/v1.2.md"), ("Etc.", "topics/Etc..md"), ("名字", "topics/名字.md"),
        ("projects/Two", "Projects/Two.md"), ("/Top/Two", "Top/Two.md"), ("./Beside", "dailynotes/2026-01/Beside.md"), ("../Up", "dailynotes/Up.md"), ("Alpha-LAPTOP", "topics/Alpha-LAPTOP.md"), ("Other-DESKTOP-AB12CD3", "topics/Other-DESKTOP-AB12CD3.md")] {
        assert_eq!(page(name).as_deref(), Ok(want), "{name}");
    }
    for (name, why) in [("a:b", BadName::Windows), ("What?", BadName::Windows), ("a\\b", BadName::Windows), ("CON", BadName::Windows), ("x/nul/y", BadName::Windows), ("x /y", BadName::Windows), ("a/", BadName::Windows), ("", BadName::Windows), (&"x".repeat(300), BadName::Windows),
        ("../../../out", BadName::Outside), ("x/../../out", BadName::Outside), (".obsidian/x", BadName::Hidden), (".x", BadName::Hidden), ("Alpha-DESKTOP-AB12CD3", BadName::Copy)] {
        assert_eq!(page(name), Err(why), "{name}");
    }
    // made empty, and one that differs in case only is that one
    let at = page_for_link(&set, &from, "New topic").unwrap();
    assert!(matches!(make_new(&at, b"").unwrap(), Made::New(_)));
    assert_eq!(v.read("topics/New topic.md"), "");
    assert_eq!(make_new(&v.0.join("topics/ALPHA.md"), b"").unwrap(), Made::There(v.0.join("topics/Alpha.md")));
    assert_eq!(v.names("topics"), ["Alpha.md", "New topic.md"]);
    // beside the page, when the vault says so
    let mut beside = VaultProfile::of(&v.0);
    beside.new_notes = NewNotes::BesideCurrent;
    assert_eq!(page_for_link(&beside, &from, "Near").unwrap(), v.0.join("dailynotes/2026-01/Near.md"));
}

#[test]
fn files_are_named_after_their_page_and_never_written_over() {
    let v = Vault::new("files", APP, &[("dailynotes/2026-01/2026-01-05.md", "# 2026-01-05\n"), ("pages/Plan.md", ""), ("attachments/old.pdf", "old"), ("attachments/twin.png", "a"), ("pages/attachments/twin.png", "b")]);
    let mut s = v.open();
    let id = v.id(&mut s, "dailynotes/2026-01/2026-01-05.md");
    let to = s.attachments(&id).unwrap();
    let out = TestDir::new("fdl-capture-from").canonical();
    let file = |name: &str, text: &str| { let p = out.join(name); crate::vfs::write(&p, text).unwrap(); p };
    let took = |src: &Path| to.take(src).unwrap().strip_prefix(&*v.0).unwrap().to_string_lossy().replace('\\', "/");
    assert_eq!(took(&file("Plan.docx", "one")), "attachments/2026-01-05-Plan.docx");
    assert_eq!(took(&file("Plan.docx", "two")), "attachments/2026-01-05-Plan-1.docx");
    assert_eq!(took(&file("plan.DOCX", "three")), "attachments/2026-01-05-plan-2.DOCX", "the same name on Windows");
    assert_eq!(["2026-01-05-Plan.docx", "2026-01-05-Plan-1.docx", "2026-01-05-plan-2.DOCX"].map(|n| v.read(&format!("attachments/{n}"))), ["one", "two", "three"]);
    // what Windows or a link can't hold
    if cfg!(not(windows)) { assert_eq!(took(&file("a:b? [x] #2|c.tar.gz", "z")), "attachments/2026-01-05-a-b- -x- -2-c.tar.gz"); }
    assert_eq!(took(&file("README", "r")), "attachments/2026-01-05-README");
    assert_eq!(took(&v.0.join("attachments/old.pdf")), "attachments/old.pdf", "in the vault already");
    assert_eq!(took(&v.0.join("pages/attachments/twin.png")), "pages/attachments/twin.png");
    let made = crate::time::local_to_unix(2026, 1, 5, 9, 7) as u64;
    let pasted = [to.picture(b"p", "png", made).unwrap(), to.picture(b"q", "png", made).unwrap()].map(|p| p.file_name().unwrap().to_string_lossy().into_owned());
    assert_eq!(pasted, ["2026-01-05-20260105090700.png", "2026-01-05-20260105090700-1.png"]);
    assert!(to.take(&out).is_err(), "a folder");
    // the links, each read back as it is meant
    let link = |rel: &str| to.link(&v.0.join(rel));
    assert_eq!(link("attachments/2026-01-05-Plan.docx"), "![[2026-01-05-Plan.docx]]");
    assert_eq!([link("attachments/twin.png"), link("pages/attachments/twin.png")], ["![[attachments/twin.png]]", "![[pages/attachments/twin.png]]"]);
    assert_eq!(link("pages/Plan.md"), "[[Plan]]");
    assert_eq!(link("attachments/2026-01-05-README"), "[2026-01-05-README](../../attachments/2026-01-05-README)");
    let md = Attachments { wiki: false, ..to.clone() };
    assert_eq!([md.link(&v.0.join("attachments/twin.png")), md.link(&v.0.join("attachments/old.pdf"))], ["![](../../attachments/twin.png)", "[old.pdf](../../attachments/old.pdf)"]);
    let kinds: Vec<bool> = to.blocks(&[v.0.join("attachments/2026-01-05-Plan.docx"), v.0.join("attachments/twin.png")]).iter().map(|b| b.file_embed().is_some()).collect();
    assert_eq!(kinds, [true, false]);
    // no folder beside the page, whatever a page elsewhere has
    assert!(!v.all().iter().any(|f| f.0.contains(".assets")), "{:?}", v.names("dailynotes/2026-01"));
    // a page in a plain folder has none of this
    let plain = TestDir::new("fdl-capture-plain");
    crate::vfs::write(plain.join("A.md"), "a\n").unwrap();
    let mut p = Store::open_at(plain.to_path_buf()).unwrap();
    p.list();
    let a = p.page_at(&plain.join("A.md")).unwrap();
    assert!(p.attachments(&a).is_none() && p.vault(Some(&a)).is_none() && p.assets_dir_for(&a).ends_with("A.assets"));
}

/// F7: what is waiting to be saved goes where the vault keeps attachments, named after its page, in one save.
#[test]
fn a_picture_waiting_goes_to_the_vaults_folder() {
    let v = Vault::new("f7", APP, &[("pages/Trip.md", "one\n")]);
    let mut s = v.open();
    let id = v.id(&mut s, "pages/Trip.md");
    let dir = s.assets_dir_for(&id);
    assert!(!dir.starts_with(&*v.0), "{}", dir.display());
    crate::vfs::create_dir_all(&dir).unwrap();
    crate::vfs::write(dir.join("0a1b2c3d-map.png"), "map").unwrap();
    let mut doc = s.load_for_edit(&id, false).unwrap();
    let src = dir.join("0a1b2c3d-map.png").to_string_lossy().into_owned();
    doc.blocks.push(Block::new(BlockKind::Image { src_kind: "src".into(), src, width: None, height: None, caption: None, crop: None, share: None }, crate::model::RichText::default()));
    doc.blocks.last_mut().unwrap().align = crate::model::Align::Center;
    s.save_editor(&id, &doc).unwrap();
    assert_eq!((v.names("attachments"), v.read("pages/Trip.md").as_str()), (vec!["Trip-map.png".to_string()], "one\n\n![[Trip-map.png]]\n"));
}

/// A page's cards for files change nothing of it: read and written back, and with a line typed beside one.
#[test]
fn a_page_with_files_is_written_back_byte_for_byte() {
    let text = "# 2026-01-05\nsee\n![[2026-01-05-Plan.docx]]\nafter it\n\n![[a.pdf#page=3]]\n\n- ![[b.xlsx]]\n- [ ] two ![[c.pptx]] here\n\n\n![[gone.html|its name]]\n![[p.png]]\n\n![[Dr. No]]\n";
    for (eol, end) in [("\n", "\n"), ("\r\n", "\r\n"), ("\n", "")] {
        let text = format!("{}{end}", text.trim_end()).replace("\r\n", "\n").replace('\n', eol);
        let v = Vault::new("bytes", APP, &[("A.md", &text), ("attachments/2026-01-05-Plan.docx", "d"), ("attachments/p.png", "p")]);
        let mut s = v.open();
        let id = v.id(&mut s, "A.md");
        let mut doc = s.load_for_edit(&id, false).unwrap();
        let files: Vec<&str> = doc.blocks.iter().filter_map(Block::file_embed).collect();
        assert_eq!(files, ["2026-01-05-Plan.docx", "a.pdf", "gone.html"]);
        s.save_editor(&id, &doc).unwrap();
        assert_eq!(v.read("A.md"), text);
        let at = doc.blocks.iter().position(|b| b.text.text == "after it").unwrap();
        doc.blocks[at].text = crate::model::RichText::plain("after it all");
        s.save_editor(&id, &doc).unwrap();
        assert_eq!(v.read("A.md"), text.replace("after it", "after it all"));
        // a file put in after it, as the window does
        doc.blocks.splice(at + 1..at + 1, s.attachments(&id).unwrap().blocks(&[v.0.join("attachments/2026-01-05-Plan.docx")]));
        s.save_editor(&id, &doc).unwrap();
        let now = v.read("A.md");
        assert!(now.starts_with(&text[..text.find("after it").unwrap()]) && now.ends_with(&text[text.find("![[a.pdf").unwrap()..]) && now.matches("![[2026-01-05-Plan.docx]]").count() == 2, "{now}");
    }
}

#[test]
fn the_files_an_embed_may_mean() {
    let v = Vault::new("meant", APP, &[("pages/A.md", ""), ("attachments/one.docx", ""), ("attachments/twin.pdf", ""), ("pages/attachments/twin.pdf", ""), ("pages/attachments/old.xlsx", ""), (".trash/gone.docx", "")]);
    let mut s = v.open();
    let id = v.id(&mut s, "pages/A.md");
    let meant = |s: &Store, n: &str| s.files_meant(&id, n).iter().map(|p| p.strip_prefix(&*v.0).unwrap().to_string_lossy().replace('\\', "/")).collect::<Vec<_>>();
    assert_eq!(meant(&s, "one.docx"), ["attachments/one.docx"]);
    assert_eq!(meant(&s, "ONE.docx"), ["attachments/one.docx"]);
    assert_eq!(meant(&s, "old.xlsx"), ["pages/attachments/old.xlsx"]);
    assert_eq!(meant(&s, "twin.pdf"), ["attachments/twin.pdf", "pages/attachments/twin.pdf"]);
    assert_eq!(meant(&s, "pages/attachments/twin.pdf"), ["pages/attachments/twin.pdf"]);
    assert!(meant(&s, "gone.docx").is_empty() && meant(&s, "../../x.docx").is_empty());
    // one just put there, before the next listing; one gone since
    v.write("attachments/new.docx", "n");
    crate::vfs::remove_file(v.0.join("attachments/one.docx")).unwrap();
    assert_eq!((meant(&s, "new.docx"), meant(&s, "one.docx")), (vec!["attachments/new.docx".to_string()], vec![]));
}

#[test]
fn new_notes_go_to_the_vaults_folder() {
    let v = Vault::new("folder", APP, &[("pages/A.md", "")]);
    let mut s = v.open();
    let id = v.id(&mut s, "pages/A.md");
    assert_eq!(s.new_note_path(Some(&id)), Some(vec!["topics".to_string()]));
    v.write(".obsidian/app.json", r#"{"newFileLocation":"current"}"#);
    assert_eq!((s.new_note_path(Some(&id)), s.new_note_path(None)), (Some(vec!["pages".to_string()]), None));
    v.write(".obsidian/app.json", "{}");
    assert_eq!(s.new_note_path(Some(&id)), Some(vec![]));
}

/// Notes only online are there, are listed among the days, and are neither fetched to be shown nor taken for missing.
#[test]
fn an_online_only_note_is_there() {
    let v = Vault::new("online", APP, &[("dailynotes/2026-01/2026-01-05.md", "# 2026-01-05\n\nhere\n"), ("dailynotes/2026-01/2026-01-06.md", "# 2026-01-06\n")]);
    let mut s = v.open();
    let far = v.0.join("dailynotes/2026-01/2026-01-06.md");
    crate::vfs::set_dataless(&far, true);
    assert_eq!((there(&far), there(&v.0.join("dailynotes/2026-01/2026-01-07.md"))), (Some(far.clone()), None));
    assert_eq!(s.make_page(&far, &draft("mine")).unwrap(), Made::There(far.clone()));
    let days = s.daily_notes(None);
    let read = s.days_job(days.iter().map(|d| d.id.clone()).chain(["gone".into()]).collect()).run();
    assert!(matches!(&read[..], [DayRead::Page(p), DayRead::Online, DayRead::Unread] if p.blocks.len() == 2), "{read:?}");
    crate::vfs::set_dataless(&far, false);
}

/// Cut and pasted, or copied to another page, a file's card is its words again.
#[test]
fn a_files_card_goes_through_the_clipboard() {
    let v = Vault::new("clip", APP, &[("A.md", "![[x.docx]]\n")]);
    let mut s = v.open();
    let id = v.id(&mut s, "A.md");
    let doc = s.load(&id).unwrap();
    assert!(doc.blocks[0].file_embed().is_some());
    let mut back = crate::docxml::parse(&crate::docxml::serialize(&doc)).unwrap();
    crate::markdown::wiki_file_embeds(&mut back.blocks);
    assert_eq!(back.blocks[0].file_embed(), Some("x.docx"));
}
