//! A section edited from another page, saved: what the file is then, byte for byte, whatever else writes to it.
use super::*;
use crate::editor::core::{Core, Pos, Selection};
use crate::sections::ScopeKey;
use crate::vfs::TestDir;

struct Open { dir: TestDir, s: Store, id: String, core: Core }

impl Open {
    /// `text` as `daily/Note.md` of a vault, an editor of the scope whose words are `scope` (the `nth` of those) open on it.
    fn new(name: &str, text: &str, scope: &str, nth: usize) -> Open {
        let dir = TestDir::new(&format!("fdl-within-{name}"));
        crate::vfs::create_dir_all(dir.join(".obsidian")).unwrap();
        crate::vfs::create_dir_all(dir.join("daily")).unwrap();
        crate::vfs::write(dir.join("daily/Note.md"), text).unwrap();
        crate::vfs::write(dir.join("Alpha.md"), "").unwrap();
        let mut s = Store::open_at(dir.to_path_buf()).unwrap();
        let id = s.list().into_iter().find(|e| e.meta.rel == "daily/Note.md").unwrap().id;
        let doc = s.load_for_edit(&id, false).unwrap();
        let mut core = Core::within(doc.clone(), &key(&doc, scope, nth), 0).unwrap();
        core.filed();
        Open { dir, s, id, core }
    }
    fn file(&self) -> String { crate::vfs::read_to_string(self.dir.join("daily/Note.md")).unwrap() }
    fn put(&self, text: &str) { crate::vfs::write(self.dir.join("daily/Note.md"), text).unwrap(); }
    /// The caret after `words`.
    fn at(&mut self, words: &str) -> &mut Core {
        let (id, i) = self.core.units().iter().find_map(|u| Some((u.id, self.core.text_of(u.id)?.text.find(words)?))).unwrap_or_else(|| panic!("{words} is not in {:?}", self.core.doc));
        self.core.sel = Selection::caret(Pos::new(id, i + words.len()));
        &mut self.core
    }
    fn save(&mut self) -> Result<()> {
        assert!(self.core.settle());
        self.save_with(vec![], None)
    }
    /// With the scopes `more` of other editors, `whole` being a view of the whole page.
    fn save_with(&mut self, more: Vec<Scope>, whole: Option<&Document>) -> Result<()> {
        let of: Vec<Scope> = self.core.scope_save().into_iter().chain(more).collect();
        let doc = self.core.whole().into_owned();
        let saved = self.s.save_scopes(&self.id, &of, whole)?;
        if let Some((why, _)) = &saved.not[0] { return Err(why.clone().into()) }
        // what the views do with it: a merge is taken in, the scope found in it
        let now = match self.s.take_outside_merge(&self.id) { Some(m) => m.doc.unwrap_or(doc), None => doc };
        self.core.filed();
        self.core.follow(std::sync::Arc::new(now), None);
        self.core.filed();
        assert_eq!(crate::vfs::read(self.dir.join("Alpha.md")).unwrap(), b"", "the topic stays empty");
        Ok(())
    }
    fn text(&self) -> String { self.core.doc.plain_text() }
    fn copies(&self) -> Vec<String> { crate::vfs::read_dir(self.s.copies_folder()).into_iter().flatten().flatten().map(|e| crate::vfs::read_to_string(e.path()).unwrap()).collect() }
}
impl Drop for Open { fn drop(&mut self) { if let Some(d) = crate::library_paths::apart(&self.dir) { let _ = crate::vfs::remove_dir_all(d); } } }

fn key(doc: &Document, words: &str, nth: usize) -> ScopeKey {
    fn walk(doc: &Document, bs: &[crate::model::Block], up: &mut Vec<u32>, out: &mut Vec<ScopeKey>) {
        for (i, b) in bs.iter().enumerate() {
            if let Some((k, _)) = crate::sections::scope_at(doc, up, i as u32) { out.push(k); }
            up.push(i as u32); walk(doc, &b.children, up, out); up.pop();
        }
    }
    let mut out = vec![];
    walk(doc, &doc.blocks, &mut vec![], &mut out);
    out.into_iter().filter(|k| k.text == words).nth(nth).unwrap_or_else(|| panic!("no {words}"))
}

const CRLF: &str = "# 2026-01-06\r\n\r\n* odd marker\r\n\r\n## [[Alpha]]\r\n\r\nfirst   \r\n* item\r\n\r\n\r\n## Next ##\r\nright under it\r\n\r\n- [X] done\r\nlast line without a newline";

#[test]
fn a_section_in_the_middle_of_a_crlf_file_without_a_last_newline() {
    let mut o = Open::new("crlf", CRLF, "Alpha", 0);
    o.at("first").insert_text(" typed");
    o.save().unwrap();
    assert_eq!(o.file(), CRLF.replace("first   \r\n", "first typed\r\n"));
    o.at("item").enter();
    o.core.insert_text("another");
    o.save().unwrap();
    assert_eq!(o.file(), CRLF.replace("first   \r\n", "first typed\r\n").replace("* item\r\n", "* item\r\n* another\r\n"));
    while o.core.undo() {}
    o.save().unwrap();
    assert!(o.file().starts_with(CRLF.split("first").next().unwrap()) && o.file().ends_with(CRLF.split("* item").nth(1).unwrap()), "{:?}", o.file());
}

#[test]
fn an_item_deep_in_a_list_and_its_neighbours() {
    let text = "- before\n\t* one\n\t* call [[Alpha]] today\n\t\t+ child\n\t* after\n1) numbered\n2) more\n";
    let mut o = Open::new("item", text, "call Alpha today", 0);
    o.at("today").insert_text(" at nine");
    o.at("child").insert_text("ren");
    o.save().unwrap();
    assert_eq!(o.file(), text.replace("today", "today at nine").replace("child", "children"));
    // Enter in its own line goes on under it, never beside it
    o.at("at nine").enter();
    o.core.insert_text("new");
    o.save().unwrap();
    assert_eq!(o.file(), "- before\n\t* one\n\t* call [[Alpha]] today at nine\n\t\t+ new\n\t\t+ children\n\t* after\n1) numbered\n2) more\n");
    let now = o.file();
    // nothing of this leaves it or its line
    let edits: Vec<(&str, &str, fn(&mut Core))> = vec![
        ("outdent", "new", |c| c.outdent()), ("outdent itself", "nine", |c| c.outdent()), ("indent itself", "nine", |c| c.indent()),
        ("backspace in the link", "Alpha", |c| c.backspace()), ("enter at its start", "", |c| c.enter()), ("backspace at its start", "", |c| c.backspace()),
        ("a heading of it", "nine", |c| { let id = c.sel.head.block; c.turn_into(&[id], crate::model::BlockKind::Heading { level: 2, seq_auto: false }) }),
        ("deleted", "nine", |c| { let id = c.sel.head.block; c.delete_block(id) }), ("moved after its child", "nine", |c| { let id = c.sel.head.block; let k = c.doc.blocks[0].children[0].id; c.move_blocks(&[id], k, crate::editor::core::DropPlace::After); }),
        ("delete at its end", "children", |c| c.delete_forward()),
    ];
    for (name, at, f) in edits {
        if at.is_empty() { let id = o.core.doc.blocks[0].id; o.core.sel = Selection::caret(Pos::new(id, 0)); } else { o.at(at); }
        f(&mut o.core);
        o.core.settle();
        o.save().unwrap();
        assert_eq!(o.file(), now, "{name}");
    }
    // but a to-do of it, ticked
    let id = o.core.doc.blocks[0].id;
    o.core.turn_into(&[id], crate::model::BlockKind::Todo { done: false });
    o.core.toggle_todo(id);
    o.save().unwrap();
    assert_eq!(o.file(), now.replace("* call", "* [x] call"));
}

#[test]
fn the_first_and_the_last_section_and_headings_with_no_blank_line() {
    let text = "## [[Alpha]]\nA\n## Mid\nM\n## [[Alpha]] end\nZ\n";
    let mut o = Open::new("first", text, "Alpha", 0);
    o.at("A").enter();
    o.core.insert_text("B");
    o.save().unwrap();
    assert!(o.file().ends_with("\n## Mid\nM\n## [[Alpha]] end\nZ\n") && o.file().starts_with("## [[Alpha]]\nA\n"), "{:?}", o.file());
    let rest = o.file();
    let mut o = Open::new("last", &rest, "Alpha end", 0);
    o.core.select_all();
    o.core.backspace();
    o.save().unwrap();
    assert_eq!(o.file(), rest.replace("\nZ\n", "\n"));
    // and written in again: under its heading
    o.core.insert_text("back");
    o.save().unwrap();
    assert!(o.file().starts_with(rest.strip_suffix("Z\n").unwrap()) && o.file().ends_with("back\n"), "{:?}", o.file());
}

#[test]
fn one_of_two_sections_of_the_same_words() {
    let text = "## [[Alpha]]\n\nsame\n\n## [[Alpha]]\n\nsame\n";
    let mut o = Open::new("twins", text, "Alpha", 1);
    o.at("same").insert_text(" second");
    o.save().unwrap();
    assert_eq!(o.file(), "## [[Alpha]]\n\nsame\n\n## [[Alpha]]\n\nsame second\n");
    // the other one changed outside: this one is still told by what it holds
    o.put("## [[Alpha]]\n\nsame but theirs\n\n## [[Alpha]]\n\nsame second\n");
    o.at("second").insert_text(" more");
    o.save().unwrap();
    assert_eq!(o.file(), "## [[Alpha]]\n\nsame but theirs\n\n## [[Alpha]]\n\nsame second more\n");
    // both changed: which is which is anyone's guess, so nothing is written
    let theirs = "## [[Alpha]]\n\nx\n\n## [[Alpha]]\n\ny\n";
    o.put(theirs);
    o.at("more").insert_text(" kept here");
    let e = o.save().unwrap_err();
    assert!(matches!(e.downcast_ref(), Some(NotWithin::Lost(Found::NotUnique))), "{e:#}");
    assert!(o.file() == theirs && o.text().contains("second more kept here"));
}

#[test]
fn a_change_outside_in_another_section_and_in_the_same() {
    let text = "# Day\n\n## [[Alpha]]\n\none\n\ntwo\n\n## Other\n\nelse\n";
    let mut o = Open::new("outside", text, "Alpha", 0);
    o.at("one").insert_text(" mine");
    o.put(&text.replace("else", "else theirs").replace("# Day\n", "# Day\n\nintro\n"));
    o.save().unwrap();
    assert_eq!(o.file(), text.replace("else", "else theirs").replace("# Day\n", "# Day\n\nintro\n").replace("one", "one mine"));
    // the same section, another paragraph
    o.put(&o.file().replace("two", "two theirs"));
    o.at("one").insert_text(" again");
    // (the caret is after "one")
    o.save().unwrap();
    assert!(o.file().contains("one again mine\n\ntwo theirs\n") && o.text().contains("two theirs"), "{}", o.file());
    // the same paragraph: mine stays, theirs is in a conflict record
    o.put(&o.file().replace("one again mine", "one of theirs"));
    o.at("one").insert_text(" third");
    o.save().unwrap();
    assert!(o.file().contains("one third again mine"), "{}", o.file());
    let kept = crate::remote::cloud::conflict::load(&local_data_dir(), o.s.key(), "daily/Note.md");
    assert!(kept.iter().any(|(_, c)| format!("{c:?}").contains("one of theirs") || String::from_utf8_lossy(&c.theirs).contains("one of theirs")));
}

#[test]
fn a_section_gone_from_its_page_is_not_written_anywhere() {
    let text = "## [[Alpha]]\n\none\n\n## Other\n\nelse\n";
    for (name, theirs) in [("removed", "## Other\n\nelse\n"), ("renamed", "## Alpha no more\n\nhis\n\n## Other\n\nelse\n")] {
        let mut o = Open::new(name, text, "Alpha", 0);
        o.at("one").insert_text(" typed");
        o.put(theirs);
        let e = o.save().unwrap_err();
        assert!(matches!(e.downcast_ref(), Some(NotWithin::Lost(Found::Missing))), "{name}: {e:#}");
        assert!(o.file() == theirs && o.text() == "one typed", "{name}");
        // as it goes away it is a copy, not a page
        let doc = o.core.whole().into_owned();
        o.s.keep_unsaved(&o.id, &doc).unwrap();
        assert!(o.copies().iter().any(|c| c.contains("one typed")) && o.file() == theirs);
        // the same section back as it was read: written after all
        o.put(text);
        o.save().unwrap();
        assert_eq!(o.file(), text.replace("one", "one typed"));
    }
}

#[test]
fn the_page_renamed_or_deleted_during_an_edit() {
    let text = "## [[Alpha]]\n\none\n";
    let mut o = Open::new("moved", text, "Alpha", 0);
    o.at("one").insert_text(" typed");
    // by hand, or a sync, while Quiet runs
    crate::vfs::rename(o.dir.join("daily/Note.md"), o.dir.join("daily/Renamed.md")).unwrap();
    o.s.list();
    let done = o.save();
    let there = crate::vfs::read_to_string(o.dir.join("daily/Renamed.md")).unwrap();
    assert!(!o.dir.join("daily/Note.md").exists(), "it is not made again under the old name");
    match done { Ok(()) => assert_eq!(there, "## [[Alpha]]\n\none typed\n"), Err(_) => assert!(there == text && o.text() == "one typed") }
    let mut o = Open::new("deleted", text, "Alpha", 0);
    o.at("one").insert_text(" typed");
    crate::vfs::remove_file(o.dir.join("daily/Note.md")).unwrap();
    assert!(o.save().is_err() && o.text() == "one typed" && !o.dir.join("daily/Note.md").exists());
    let doc = o.core.whole().into_owned();
    o.s.keep_unsaved(&o.id, &doc).unwrap();
    assert!(o.copies().iter().any(|c| c.contains("one typed")) && !o.dir.join("daily/Note.md").exists());
}

/// A heading typed that ends the section stays with it until the caret leaves; then it is a section of its own.
#[test]
fn a_heading_typed_splits_the_section() {
    let text = "## [[Alpha]]\n\none\n\ntwo\n\n## Other\n\nelse\n";
    let mut o = Open::new("split", text, "Alpha", 0);
    o.at("one").enter();
    o.core.insert_text("# ");
    assert!(o.core.markdown_block_shortcut());
    o.core.insert_text("New");
    o.save().unwrap();
    assert_eq!(o.file(), text.replace("one\n", "one\n\n# New\n"));
    assert!(o.text().contains("two"), "still shown whole: {}", o.text());
    o.at("two").insert_text(" more");
    o.save().unwrap();
    assert_eq!(o.file(), text.replace("one\n", "one\n\n# New\n").replace("two", "two more"));
    o.core.end_scope();
    assert_eq!(o.text(), "one");
    assert!(!o.core.undo(), "a step back would have the new section in both");
    o.at("one").insert_text(" last");
    o.save().unwrap();
    assert_eq!(o.file(), text.replace("one\n", "one last\n\n# New\n").replace("two", "two more"));
}

/// Undo goes back to where the card was opened, in the scope alone: what another view or program changed elsewhere stays.
#[test]
fn undo_stops_where_the_card_was_opened() {
    let text = "## [[Alpha]]\n\none\n\n## Other\n\nelse\n";
    let mut o = Open::new("undo", text, "Alpha", 0);
    assert!(!o.core.undo());
    o.at("one").insert_text(" typed");
    o.save().unwrap();
    // elsewhere, in a window showing the page
    let mut page = Core::new(o.core.whole().into_owned());
    let id = page.units().iter().find(|u| page.text_of(u.id).is_some_and(|t| t.text == "else")).unwrap().id;
    page.sel = Selection::caret(Pos::new(id, 4));
    page.insert_text(" too");
    assert!(o.core.follow(std::sync::Arc::new(page.doc.clone()), None));
    assert!(o.core.undo() && !o.core.undo());
    // (the window saves what is typed in it)
    let whole = o.core.whole().into_owned();
    o.s.save_editor(&o.id, &whole).unwrap();
    o.core.filed();
    assert_eq!(o.file(), text.replace("else", "else too"));
    assert!(o.core.redo());
    o.save().unwrap();
    assert_eq!(o.file(), text.replace("else", "else too").replace("one", "one typed"));
    // a block of the section moved out of it there: no step back brings it here a second time
    let mut page = Core::new(o.core.whole().into_owned());
    let (a, b) = (page.doc.blocks[1].id, page.doc.blocks[3].id);
    page.move_blocks(&[a], b, crate::editor::core::DropPlace::After);
    assert!(o.core.follow(std::sync::Arc::new(page.doc.clone()), None));
    assert!(!o.core.undo() && o.text().is_empty());
}

/// Two cards of one page, and one scope shown twice, stay in step.
#[test]
fn two_editors_of_one_page() {
    let text = "## [[Alpha]]\n\none\n\n## [[Alpha]] too\n\n- two\n";
    let mut o = Open::new("two", text, "Alpha", 0);
    let doc = o.core.whole().into_owned();
    let (mut twin, mut other) = (Core::within(doc.clone(), &key(&doc, "Alpha", 0), 0).unwrap(), Core::within(doc.clone(), &key(&doc, "Alpha too", 0), 0).unwrap());
    o.at("one").insert_text(" typed");
    let now = std::sync::Arc::new(o.core.whole().into_owned());
    assert!(twin.follow(now.clone(), None) && other.follow(now, None));
    assert_eq!(twin.doc.plain_text(), "one typed");
    let id = other.units()[0].id;
    other.sel = Selection::caret(Pos::new(id, 3));
    other.insert_text("!");
    let now = std::sync::Arc::new(other.whole().into_owned());
    assert!(twin.follow(now.clone(), None) && o.core.follow(now, None));
    // one of the two alone: only its own part of the page
    other.filed();
    let (mine, whole) = (o.core.clone(), o.core.whole().into_owned());
    o.save().unwrap();
    assert_eq!(o.file(), text.replace("one", "one typed"));
    o.core = mine;
    let of = Scope { filed: { let mut c = Core::within(doc.clone(), &key(&doc, "Alpha too", 0), 0).unwrap(); c.filed(); c.scope_filed().unwrap().clone() }, ..other.scope_save().unwrap() };
    o.save_with(vec![of], Some(&whole)).unwrap();
    assert_eq!(o.file(), "## [[Alpha]]\n\none typed\n\n## [[Alpha]] too\n\n- two!\n");
}

/// Another card of the page: of the section `words`.
fn card(o: &Open, words: &str) -> Core { let doc = o.core.whole().into_owned(); let mut c = Core::within(doc.clone(), &key(&doc, words, 0), 0).unwrap(); c.filed(); c.markdown = true; c }
fn typed(c: &mut Core, after: &str, words: &str) { let (id, i) = c.units().iter().find_map(|u| Some((u.id, c.text_of(u.id)?.text.find(after)?))).unwrap(); c.sel = Selection::caret(Pos::new(id, i + after.len())); c.insert_text(words); c.settle(); }

/// Of two sections of the same words, one typed in until it reads as the other: it is still the one it was, saved by another view or not.
#[test]
fn a_twin_half_typed_as_the_other() {
    let text = "## [[Alpha]]\n\nx\n\n## [[Alpha]]\n\ny\n";
    let mut o = Open::new("halftyped", text, "Alpha", 0);
    o.core.select_all();
    o.core.insert_text("y");
    o.save().unwrap();
    assert_eq!(o.file(), text.replace('x', "y"));
    o.core.insert_text("1");
    o.save().unwrap();
    assert_eq!(o.file(), text.replace('x', "y1"));
    // made while another view has it half typed already: not told from the other, not made
    let mut c = o.core.clone();
    c.select_all();
    c.insert_text("y");
    let half = c.whole().into_owned();
    let mut late = Core::within(half.clone(), &key(&half, "Alpha", 0), 0).unwrap();
    assert!(!late.filed_in(&o.s.as_read(&o.id).unwrap()));
    // and lost, it is never taken for the other
    assert!(!o.core.follow(std::sync::Arc::new(crate::markdown::parse_file("## [[Alpha]]\n\nz\n\n## [[Alpha]]\n\nw\n", "Note", None)), None));
}

/// The editor's page is not the file's outside the scope, for whatever reason: none of that is written.
#[test]
fn only_the_scope_is_ever_written() {
    let text = "## [[Alpha]]\n\none\n\n## Other\n\nelse\n\n## Rest\n\nthe rest of the page\n";
    let mut o = Open::new("onlyscope", text, "Alpha", 0);
    // the page as a view had it that was opened from its first part
    let mut part = o.core.whole().into_owned();
    part.blocks.truncate(4);
    let filed = o.core.scope_filed().unwrap().clone();
    o.core = Core::within(part.clone(), &filed.key, 0).unwrap();
    typed(&mut o.core, "one", " typed");
    let of = Scope { filed, base: None, ..{ o.core.filed(); o.core.scope_save().unwrap() } };
    let id = o.id.clone();
    for whole in [None, Some(&part)] { assert!(o.s.save_scopes(&id, std::slice::from_ref(&of), whole).unwrap().not[0].is_none()); }
    assert_eq!(o.file(), text.replace("one", "one typed"));
    // The library knows no text the page was read from: only over the scope as it was read.
    o.s.forget_loaded(&id);
    o.put(&text.replace("one", "theirs"));
    assert!(o.s.save_scopes(&id, &[of], None).unwrap().not[0].is_some());
    assert_eq!(o.file(), text.replace("one", "theirs"));
}

/// Beside a view of the whole page: what was changed there is saved with a merge, and nothing neither of them changed.
#[test]
fn a_merge_with_a_view_of_the_whole_page_is_checked() {
    let text = "## [[Alpha]]\n\none\n\n## Mid\n\n*  odd   item\n\n## Other\n\nelse\n";
    let mut o = Open::new("union", text, "Alpha", 0);
    o.at("one").insert_text(" typed");
    let mut tab = Core::new(o.core.whole().into_owned());
    typed(&mut tab, "else", " in the tab");
    o.put(&text.replace("one\n", "one\n\ntheirs\n"));
    let of = o.core.scope_save().unwrap();
    let id = o.id.clone();
    assert!(o.s.save_scopes(&id, std::slice::from_ref(&of), Some(&tab.doc)).unwrap().not[0].is_none());
    assert_eq!(o.file(), text.replace("one\n", "one typed\n\ntheirs\n").replace("else", "else in the tab"));
    let was = o.s.as_read(&id).unwrap();
    let lines = |d: &Document| crate::markdown::lines_changed(&o.file(), &was, d).unwrap();
    assert!(lines(&was).is_empty());
    let mut d = was.clone();
    d.blocks.pop();
    let n = o.file().lines().count() as u32;
    assert_eq!(lines(&d), [(n - 1, n)], "the last paragraph, and the blank line above it");
}

/// A section deleted outside does not come back with the save of another card, whatever that one is typed into.
#[test]
fn a_section_deleted_outside_stays_deleted() {
    let text = "## [[Alpha]]\n\none\n\n## [[Alpha]] too\n\ntwo\n";
    let mut o = Open::new("staysdeleted", text, "Alpha", 0);
    let mut b = card(&o, "Alpha too");
    o.at("one").insert_text(" typed");
    assert!(b.follow(o.core.whole_shared(), None));
    typed(&mut b, "two", "");
    b.enter();
    b.insert_text("# ");
    assert!(b.markdown_block_shortcut());
    b.insert_text("New");
    o.put("## [[Alpha]] too\n\ntwo\n");
    let id = o.id.clone();
    let saved = o.s.save_scopes(&id, &[o.core.scope_save().unwrap(), b.scope_save().unwrap()], None).unwrap();
    assert_eq!(saved.not[0].as_ref().map(|n| n.0.clone()), Some(NotWithin::Lost(Found::Missing)));
    assert!(saved.not[1].is_none());
    assert_eq!(o.file(), "## [[Alpha]] too\n\ntwo\n\n# New\n");
    // Beside a view of the whole page: none is written until what was typed there is out of it.
    let mut o = Open::new("staysdeleted2", text, "Alpha", 0);
    o.at("one").insert_text(" typed");
    let theirs = "## [[Alpha]] too\n\ntwo\n";
    o.put(theirs);
    let whole = o.core.whole().into_owned();
    let id = o.id.clone();
    let saved = o.s.save_scopes(&id, &[o.core.scope_save().unwrap()], Some(&whole)).unwrap();
    assert!(saved.meta.is_none() && saved.not[0].is_some() && o.file() == theirs);
    assert_eq!(Core::page_without(&[&o.core], &[], &[]).unwrap().plain_text(), crate::markdown::parse_file(text, "Note", None).plain_text());
}

/// A card that can't be written holds up no other: they are saved without it, and it goes on being an edit of what the file has.
#[test]
fn a_refused_card_holds_up_no_other() {
    let text = "## [[Alpha]]\n\none\n\n## [[Alpha]] too\n\ntwo\n\n%% c %%\n";
    let mut o = Open::new("refused", text, "Alpha", 0);
    let mut b = card(&o, "Alpha too");
    o.at("one").enter();
    o.core.insert_text("%% odd");
    assert!(b.follow(o.core.whole_shared(), None));
    typed(&mut b, "two", " typed");
    let id = o.id.clone();
    let saved = o.s.save_scopes(&id, &[o.core.scope_save().unwrap(), b.scope_save().unwrap()], None).unwrap();
    let (why, base) = saved.not[0].clone().unwrap();
    assert_eq!((why, saved.not[1].is_none(), o.file()), (NotWithin::Comment, true, text.replace("two", "two typed")));
    o.core.set_apart(base.unwrap());
    b.filed();
    assert!(o.core.follow(std::sync::Arc::new(o.s.as_read(&id).unwrap()), None) && o.text() == "one\n%% odd", "it keeps what is typed");
    // closed, it is a comment of its own; changed outside meanwhile, the two are merged
    typed(&mut o.core, "%% odd", " %%");
    o.put(&o.file().replace("one\n", "one\n\ntheirs\n"));
    o.save().unwrap();
    assert_eq!(o.file(), text.replace("two", "two typed").replace("one\n", "one\n%% odd %%\n\ntheirs\n"));
    assert!(o.text().contains("theirs"));
}

/// A section edited here and other parts of the page outside: the merge changes no byte that neither did, link definitions in it or not.
#[test]
fn merges_change_no_byte_outside() {
    use crate::editor::fuzz_tests::{Rng, report, run_seeds, seeds_from_env, step};
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static MERGES: AtomicU64 = AtomicU64::new(0);
    static REFUSED: AtomicU64 = AtomicU64::new(0);
    const P: &[&str] = &["para", "- a\n- b\n    - c", "* s\n* t", "1) x\n2) y", "line\nline two", "> q\n> - i", "```\ncode\n```", "| a | b |\n|---|---|\n| 1 | 2 |", "- [ ] t\n\n- [X] u", "Set\n---", "text  \nbreak", "***", "[r]: https://e.org\n\nsee [r]", "+ p\n\n  under", "%% c %%", "<div>\nh\n</div>", "__b__ *i*"];
    let fails = run_seeds(seeds_from_env(150), |seed| {
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let sec = |rng: &mut Rng, h: &str| { let mut s = format!("## {h}{}", rng.pick(&["\n", "\n\n", " ##\n\n"])); for k in 0..1 + rng.below(3) { s.push_str(rng.pick(P)); if k == 0 { s.push_str(&format!("\n\nw{}", rng.below(1000))); } s.push_str(rng.pick(&["\n\n", "\n\n\n", "\n\n"])); } s };
        let (a, b, c) = (sec(&mut rng, "Before"), sec(&mut rng, "[[Alpha]]"), sec(&mut rng, "After"));
        let crlf = rng.chance(30);
        let fix = |t: String| if crlf { t.replace('\n', "\r\n") } else { t };
        let text = fix(format!("{a}{b}{c}"));
        let mut o = Open::new(&format!("merge{seed}"), &text, "Alpha", 0);
        o.core.markdown = true;
        let (mut vim, mut base) = (crate::editor::vim::VimState::default(), Core::new(o.core.doc.clone()));
        for _ in 0..1 + rng.below(4) { step(&mut o.core, &mut rng, &mut vim, &mut base); o.core.settle(); }
        let (a2, c2) = (if rng.chance(70) { a.replacen("\n\nw", "\n\ntheirs w", 1) } else { a.clone() }, if rng.chance(70) { format!("{}\n\ntheir end\n", c.trim_end()) } else { c.clone() });
        let theirs = fix(format!("{a2}{b}{c2}"));
        if theirs == text { return }
        o.put(&theirs);
        MERGES.fetch_add(1, Relaxed);
        let id = o.id.clone();
        let saved = o.s.save_scopes(&id, &[o.core.scope_save().unwrap()], None).unwrap();
        let new = o.file();
        if saved.not[0].is_some() { REFUSED.fetch_add(1, Relaxed); assert!(new == theirs); return }
        let (head, tail) = (fix(format!("{a2}{}", b.lines().next().unwrap())), fix(c2.clone()));
        assert!(new.starts_with(&head) && new.ends_with(&tail), "seed {seed}\n{theirs:?}\n{new:?}");
    });
    println!("{} merges, {} refused", MERGES.load(Relaxed), REFUSED.load(Relaxed));
    assert!(fails.is_empty(), "{} fail: {}", fails.len(), report(&fails));
}

/// A heading typed that ends the section, saved, and then something written outside under it, at the end of what the card shows: the
/// card's next save leaves that and what follows it.
#[test]
fn a_split_section_ends_where_the_next_one_starts() {
    let text = "## [[Alpha]]\n\none\n\n## Other\n\nelse\n\n## Rest\n\nz\n";
    let mut o = Open::new("splitend", text, "Alpha", 0);
    o.at("one").enter();
    o.core.insert_text("## ");
    assert!(o.core.markdown_block_shortcut());
    o.core.insert_text("New");
    o.save().unwrap();
    o.put(&o.file().replace("## New\n", "## New\n\ntheirs\n"));
    let id = o.id.clone();
    let now = o.s.refresh_external(&id).unwrap().unwrap();
    assert!(o.core.follow(std::sync::Arc::new(now), None));
    o.core.filed();
    assert!(o.text().contains("theirs"));
    o.at("one").insert_text(" typed");
    o.save().unwrap();
    assert_eq!(o.file(), text.replace("one\n", "one typed\n\n## New\n\ntheirs\n"));
    // the one after it renamed outside: where it ends is not to be told, so nothing is written
    let theirs = o.file().replace("## Other", "## Another");
    o.put(&theirs);
    o.at("typed").insert_text(" more");
    assert!(o.save().is_err() && o.file() == theirs);
}

/// An item's or a section's card inside another one's, with a heading typed in the one inside that ends the one around it: both are written, once.
#[test]
fn a_section_split_inside_another_one() {
    let text = "## [[Alpha]]\n\none\n\n### [[Alpha]] in it\n\ntwo\n\nthree\n\n## Other\n\nelse\n";
    let mut o = Open::new("splitinside", text, "Alpha", 0);
    let mut b = card(&o, "Alpha in it");
    o.at("one").insert_text(" typed");
    assert!(b.follow(o.core.whole_shared(), None));
    typed(&mut b, "two", "");
    b.enter();
    b.insert_text("## ");
    assert!(b.markdown_block_shortcut());
    b.insert_text("New");
    assert!(o.core.follow(b.whole_shared(), None));
    typed(&mut b, "three", " typed");
    assert!(o.core.follow(b.whole_shared(), None));
    let id = o.id.clone();
    let mut want = text.replace("one", "one typed").replace("two\n", "two\n\n## New\n").replace("three", "three typed");
    // (then again, the file having both by now, in either order)
    for turn in 0..3 {
        let mut of = vec![o.core.scope_save().unwrap(), b.scope_save().unwrap()];
        if turn == 2 { of.reverse(); }
        let saved = o.s.save_scopes(&id, &of, None).unwrap();
        assert!(saved.not.iter().all(Option::is_none), "{turn}");
        assert_eq!(o.file(), want, "{turn}");
        o.core.filed();
        b.filed();
        typed(&mut b, "typed", "!");
        assert!(o.core.follow(b.whole_shared(), None));
        want = want.replace("three typed", "three typed!");
    }
}
