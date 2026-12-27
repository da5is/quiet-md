use super::*;
use crate::model::Block;

/// A made-up vault with these files, and the ids of its pages by path.
fn vault(name: &str, files: &[(&str, &str)]) -> (crate::vfs::TestDir, Store) {
    let d = crate::vfs::TestDir::new(&format!("fdl-lint-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    let app = (".obsidian/app.json", r#"{"newFileLocation":"folder","newFileFolderPath":"topics"}"#);
    let daily = (".obsidian/daily-notes.json", r#"{"folder":"daily","format":"YYYY-MM-DD"}"#);
    for (p, t) in files.iter().chain([&app, &daily]) { let p = d.join(p); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, t).unwrap(); }
    let mut s = Store::open_at(d.to_path_buf()).unwrap();
    s.list();
    (d, s)
}
fn id(s: &mut Store, rel: &str) -> String { s.list().into_iter().find(|e| s.path(&e.id).ends_with(rel)).unwrap_or_else(|| panic!("{rel}")).id }
fn file(s: &Store, id: &str) -> String { std::fs::read_to_string(s.path(id)).unwrap() }
fn typed(d: &mut Document, words: &str, more: &str) {
    fn find<'a>(l: &'a mut [Block], w: &str) -> Option<&'a mut Block> { l.iter_mut().find_map(|b| if b.text.text.contains(w) { Some(b) } else { find(&mut b.children, w) }) }
    find(&mut d.blocks, words).unwrap_or_else(|| panic!("{words}")).text.push(more, Default::default());
}

/// What Ctrl+S does: the page saved, then linted where it was edited, and saved as that spells it.
fn save_and_lint(s: &mut Store, id: &str, doc: &mut Document) -> Option<Linted> {
    s.save_editor(id, doc).unwrap();
    let job = s.lint_job(id, false, &[])?;
    let l = job.run();
    assert_eq!(l.refused, None);
    s.linted(id);
    if l.changes.is_empty() { return Some(l) }
    doc.blocks = crate::lint::follow(&doc.blocks, job.text(), &l.text).unwrap();
    s.respell(id, &l.text);
    s.save_editor(id, doc).unwrap();
    assert_eq!(file(s, id), l.text);
    Some(l)
}

const NOTE: &str = "# Note\nfirst line \n## [[Alpha]]\n* one \n* two \n\n\n\n_x_ last ";

#[test]
fn a_save_lints_the_blocks_edited_and_no_other() {
    let (_d, mut s) = vault("edited", &[("pages/Note.md", NOTE)]);
    let id = id(&mut s, "Note.md");
    let mut doc = s.load_for_edit(&id, false).unwrap();
    // Nothing edited, nothing linted.
    assert!(save_and_lint(&mut s, &id, &mut doc).is_none());
    assert_eq!(file(&s, &id), NOTE);
    typed(&mut doc, "two", "!");
    save_and_lint(&mut s, &id, &mut doc).unwrap();
    assert_eq!(file(&s, &id), "# Note\nfirst line \n## [[Alpha]]\n* one \n* two!\n\n_x_ last ");
    // That done, a save has nothing more to lint; an autosave never had.
    assert!(save_and_lint(&mut s, &id, &mut doc).is_none());
    typed(&mut doc, "last", "!");
    s.save_editor(&id, &doc).unwrap();
    assert_eq!(file(&s, &id), "# Note\nfirst line \n## [[Alpha]]\n* one \n* two!\n\n_x_ last!");
    save_and_lint(&mut s, &id, &mut doc).unwrap();
    assert_eq!(file(&s, &id), "# Note\nfirst line \n## [[Alpha]]\n* one \n* two!\n\n_x_ last!\n");
}

/// Undone, the file is as it was before the lint, to the byte; redone, as after. What another program writes meanwhile is no edit of ours.
#[test]
fn a_lint_is_taken_back_whole() {
    let crlf = NOTE.replace('\n', "\r\n");
    let (_d, mut s) = vault("back", &[("pages/Note.md", &crlf)]);
    let id = id(&mut s, "Note.md");
    let mut doc = s.load_for_edit(&id, false).unwrap();
    typed(&mut doc, "first", "!");
    s.save_editor(&id, &doc).unwrap();
    let (before, as_it_was) = (file(&s, &id), doc.clone());
    let l = save_and_lint(&mut s, &id, &mut doc).unwrap();
    assert!(l.text.starts_with("# Note\r\n\r\nfirst line!\r\n\r\n## [[Alpha]]\r\n* one \r\n"), "{:?}", l.text);
    s.respell(&id, &before);
    s.save_editor(&id, &as_it_was).unwrap();
    assert_eq!(file(&s, &id), before);
    s.respell(&id, &l.text);
    s.save_editor(&id, &doc).unwrap();
    assert_eq!(file(&s, &id), l.text);
    // Typed since: that and the old spelling.
    typed(&mut doc, "two", "?");
    s.save_editor(&id, &doc).unwrap();
    s.respell(&id, &before);
    s.save_editor(&id, &doc).unwrap();
    assert_eq!(file(&s, &id), before.replace("two ", "two?"));

    let outside = file(&s, &id).replace("one ", "one, from outside ");
    s.linted(&id);
    std::fs::write(s.path(&id), &outside).unwrap();
    doc = s.refresh_external(&id).unwrap().unwrap();
    assert!(s.lint_job(&id, false, &[]).is_none());
    typed(&mut doc, "last", "!");
    s.save_editor(&id, &doc).unwrap();
    assert_eq!(s.lint_job(&id, false, &[]).unwrap().lines, Some(vec![(9, 9)]));
    // A merge: ours are ours, theirs theirs.
    std::fs::write(s.path(&id), file(&s, &id).replacen("# Note\r\n", "# Note\r\nabove\r\nabove\r\n", 1)).unwrap();
    typed(&mut doc, "first", "?");
    s.save_editor(&id, &doc).unwrap();
    assert_eq!(s.lint_job(&id, false, &[]).unwrap().lines, Some(vec![(4, 4), (11, 11)]));
}

#[test]
fn only_new_notes_that_are_no_topics_get_their_name() {
    let (d, mut s) = vault("new", &[("topics/Alpha.md", ""), ("pages/Old.md", "words\n")]);
    let text = |t: &str| Document { blocks: vec![Block::text(t)], ..Default::default() };
    // An empty topic stays at zero bytes, whatever is pressed.
    let alpha = id(&mut s, "Alpha.md");
    let mut doc = s.load_for_edit(&alpha, false).unwrap();
    assert!(save_and_lint(&mut s, &alpha, &mut doc).is_none_or(|l| l.changes.is_empty()));
    assert!(s.lint_job(&alpha, true, &[]).unwrap().run().changes.is_empty());
    assert_eq!(std::fs::metadata(s.path(&alpha)).unwrap().len(), 0);
    let titled = |s: &mut Store, id: &str| { let mut doc = s.load_for_edit(id, false).unwrap(); typed(&mut doc, "words", "!"); save_and_lint(s, id, &mut doc); file(s, id) };
    let old = id(&mut s, "Old.md");
    assert_eq!(titled(&mut s, &old), "words!\n");
    // Made here: a daily note gets its day, another its name, one among the topics nothing.
    s.make_page(&d.join("daily/2026-01-05.md"), &text("words")).unwrap();
    let day = id(&mut s, "2026-01-05.md");
    assert_eq!(titled(&mut s, &day), "# 2026-01-05\n\nwords!\n");
    let folder = |s: &mut Store, n: &str| s.list().into_iter().find(|e| s.path(&e.id).ends_with(n) && s.path(&e.id).is_dir()).map(|e| e.id);
    let pages = folder(&mut s, "pages");
    let new = s.create_markdown_in(&Document { title: crate::model::RichText::plain("Seed swap"), ..text("words") }, "", pages.as_deref()).unwrap();
    assert_eq!(titled(&mut s, &new), "# Seed swap\n\nwords!\n");
    let topics = folder(&mut s, "topics");
    let topic = s.create_markdown_in(&Document { title: crate::model::RichText::plain("Beta"), ..text("words") }, "", topics.as_deref()).unwrap();
    assert_eq!(titled(&mut s, &topic), "words!\n");
}

#[test]
fn the_vaults_linter_says_which_rules() {
    let data = r#"{"ruleConfigs":{"trailing-spaces":{"enabled":true}},"foldersToIgnore":["pages/raw"]}"#;
    let (d, mut s) = vault("rules", &[("pages/Note.md", NOTE), ("pages/raw/Note 2.md", NOTE), (".obsidian/plugins/obsidian-linter/data.json", data)]);
    let (a, b) = (id(&mut s, "Note.md"), id(&mut s, "Note 2.md"));
    assert_eq!(s.lint_job(&a, true, &[]).unwrap().rules().on(), [Rule::TrailingSpaces]);
    assert!(s.lint_job(&a, true, &[Rule::TrailingSpaces]).unwrap().run().changes.is_empty());
    assert!(s.lint_job(&b, true, &[]).is_none());
    assert_eq!(std::fs::read_to_string(d.join(".obsidian/plugins/obsidian-linter/data.json")).unwrap(), data);
    assert!(s.lint_settings(&a).unwrap().unwrap().own);
    // Not all of it there, or nothing (a sync halfway through it): which rules, and which folders not, is not known. Nothing is linted.
    let file = d.join(".obsidian/plugins/obsidian-linter/data.json");
    for half in [&data[..40], "", "{}"] {
        std::fs::write(&file, half).unwrap();
        for p in [&a, &b] { assert_eq!(s.lint_settings(p), Err(crate::lint::Unread), "{half}"); assert!(s.lint_job(p, true, &[]).is_none(), "{half}"); }
    }
    // None at all: Quiet's rules, for who asks.
    std::fs::remove_file(&file).unwrap();
    let bare = s.lint_settings(&b).unwrap().unwrap();
    assert!(!bare.own && bare.rules == Rules::default());
    // How the vault shows a single line break is not known either: those written are kept.
    std::fs::write(d.join(".obsidian/app.json"), "{\"strictLi").unwrap();
    assert!(s.lint_settings(&b).unwrap().unwrap().rules.two_spaces);
    // No vault, no lint.
    let plain = crate::vfs::TestDir::new("fdl-lint-plain");
    std::fs::write(plain.join("Note.md"), NOTE).unwrap();
    let mut p = Store::open_at(plain.to_path_buf()).unwrap();
    let n = id(&mut p, "Note.md");
    assert!(p.lint_job(&n, true, &[]).is_none());
}

#[test]
fn edited_lines_are_told() {
    let at = |a: &str, b: &str| { let (n, m) = changed_lines(a, b); (n, (1..=a.lines().count() as u32).map(m).collect::<Vec<_>>()) };
    assert_eq!(at("a\nb\nc\n", "a\nB\nc\n"), (vec![2], vec![Some(1), None, Some(3)]));
    assert_eq!(at("a\nb\nc\n", "x\na\nb\nc"), (vec![1], vec![Some(2), Some(3), Some(4)]));
    assert_eq!(at("a\nb\nc\nd\ne\n", "A\nb\nc\nd\nE\n"), (vec![1, 5], vec![None, Some(2), Some(3), Some(4), None]));
    assert_eq!(at("", "a\n"), (vec![1], vec![]));
    assert_eq!(at("a\nb\nb\n", "a\nb\n"), (vec![], vec![Some(1), Some(2), None]));
}
