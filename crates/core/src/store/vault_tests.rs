//! A store on an Obsidian vault: Quiet's own files kept apart from it (docs/design/obsidian-vault.md, F2),
//! and what no change may lose (F3, F9, F10, F11).
use super::*;
use crate::model::Block;

/// A folder in the temporary one, `.obsidian/` in it; what this computer keeps about it goes with it.
struct Vault(crate::vfs::TestDir);
impl Vault {
    fn new(name: &str) -> Vault {
        let d = crate::vfs::TestDir::new(&format!("fdl-vault-{name}"));
        crate::vfs::create_dir_all(d.join(".obsidian")).unwrap();
        Vault(d)
    }
    fn write(&self, rel: &str, text: &str) { let p = self.0.join(rel); crate::vfs::create_dir_all(p.parent().unwrap()).unwrap(); crate::vfs::write(p, text).unwrap(); }
    fn read(&self, rel: &str) -> String { crate::vfs::read_to_string(self.0.join(rel)).unwrap() }
    fn open(&self) -> Store { let mut s = Store::open_at(self.0.to_path_buf()).unwrap(); s.list(); s }
    /// Every path in it, `.obsidian/` left out.
    fn all(&self) -> Vec<String> {
        fn walk(root: &Path, d: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let rel = e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                if rel == ".obsidian" { continue }
                if e.path().is_dir() { walk(root, &e.path(), out) } else { out.push(rel) }
            }
        }
        let mut out = vec![];
        walk(&self.0, &self.0, &mut out);
        out.sort();
        out
    }
}
impl Drop for Vault {
    fn drop(&mut self) { if let Some(d) = crate::library_paths::apart(&self.0) { let _ = crate::vfs::remove_dir_all(d); } }
}

fn id_of(s: &mut Store, rel: &str) -> String { s.list(); s.ids_at(rel).remove(0) }

#[test]
fn a_vaults_metadata_and_trash_are_kept_apart_and_a_page_comes_back_whole() {
    for other_disk in [false, true] {
        let v = Vault::new("trash");
        v.write("notes/One.md", "one\n\n![](One.assets/p.png)\n");
        v.write("notes/One.assets/p.png", "png");
        v.write("notes/deep/Two.md", "two\r\n");
        let before = v.all();
        let mut s = v.open();
        across::on_other_disk(other_disk);
        let one = id_of(&mut s, "notes/One.md");
        s.update_meta(&one, |m| m.pinned = true).unwrap();
        s.delete(&one, None).unwrap();
        assert_eq!(v.all(), ["notes/deep/Two.md"], "{other_disk}: {:?}", s.warnings);
        assert_eq!(s.list_trash().len(), 1);
        // the app closed and open again meanwhile
        drop(s);
        let mut s = v.open();
        s.restore(&one).unwrap();
        assert_eq!((v.all(), v.read("notes/One.md").as_str(), v.read("notes/One.assets/p.png").as_str()), (before.clone(), "one\n\n![](One.assets/p.png)\n", "png"));
        assert!(s.index[&one].pinned && s.list_trash().is_empty());
        let folder = id_of(&mut s, "notes");
        s.delete(&folder, None).unwrap();
        assert!(v.all().is_empty());
        s.restore(&folder).unwrap();
        assert_eq!((v.all(), v.read("notes/deep/Two.md").as_str()), (before, "two\r\n"));
        across::on_other_disk(false);
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    }
}

/// A `.quiet/` an earlier build left in a vault: what it says is taken over (a pin, the 回收站), and not a
/// file of it is changed or removed, whatever is done afterwards.
#[test]
fn a_vaults_older_quiet_folder_is_copied_and_left_alone() {
    let v = Vault::new("older");
    v.write("A.md", "a\n");
    v.write("B.md", "b\n");
    crate::vfs::rename(v.0.join(".obsidian"), v.0.join("aside")).unwrap();
    let mut s = v.open();
    assert!(v.0.join(".quiet/format.json").is_file(), "not a vault: kept in it, as ever");
    let (a, b) = (id_of(&mut s, "A.md"), id_of(&mut s, "B.md"));
    s.update_meta(&a, |m| m.pinned = true).unwrap();
    s.delete(&b, None).unwrap();
    // it becomes a vault: this run goes on where it began
    crate::vfs::rename(v.0.join("aside"), v.0.join(".obsidian")).unwrap();
    s.update_meta(&a, |m| m.reading = true).unwrap();
    drop(s);
    let old = |v: &Vault| v.all().into_iter().filter(|p| p.starts_with(".quiet/")).map(|p| { let b = crate::vfs::read(v.0.join(&p)).unwrap(); (p, b) }).collect::<Vec<_>>();
    let kept = old(&v);
    let mut s = v.open();
    assert!(!s.internal().starts_with(&v.0) && s.index[&a].pinned && s.index[&a].reading);
    s.restore(&b).unwrap();
    assert_eq!(v.read("B.md"), "b\n");
    s.delete(&a, None).unwrap();
    s.purge(&a).unwrap();
    drop(s);
    assert!(old(&v) == kept, "the vault's own `.quiet/` is as it was");
}

#[test]
fn a_vault_renamed_keeps_what_quiet_knows_of_it() {
    let v = Vault::new("renamed");
    let (first, second, third) = (v.0.join("Vault"), v.0.join("Renamed"), v.0.join("By hand"));
    crate::vfs::create_dir_all(first.join(".obsidian")).unwrap();
    crate::vfs::write(first.join("A.md"), "a\n").unwrap();
    let mut s = Store::open_at(first.clone()).unwrap();
    let a = id_of(&mut s, "A.md");
    s.update_meta(&a, |m| m.pinned = true).unwrap();
    // by Quiet, then by hand while it is closed
    crate::vfs::rename(&first, &second).unwrap();
    s.moved_to(second.clone());
    assert!(s.list().iter().any(|e| e.id == a && e.meta.pinned));
    drop(s);
    crate::vfs::rename(&second, &third).unwrap();
    let mut s = Store::open_at(third.clone()).unwrap();
    assert!(s.list().iter().any(|e| e.id == a && e.meta.pinned));
    assert!(!third.join(".quiet").exists());
    let _ = crate::vfs::remove_dir_all(s.internal());
}

/// A picture pasted into a page waits outside the vault until the page is saved; then it is in the vault's
/// attachments folder, and nothing else is.
#[test]
fn a_pasted_picture_waits_outside_the_vault() {
    let v = Vault::new("staging");
    v.write(".obsidian/app.json", r#"{"attachmentFolderPath":"attachments"}"#);
    v.write("A.md", "a\n");
    let png = v.0.with_extension("png");
    crate::vfs::write(&png, b"png").unwrap();
    let mut s = v.open();
    let a = id_of(&mut s, "A.md");
    let mut doc = s.load_for_edit(&a, false).unwrap();
    let src = s.import_attachment(&png).unwrap();
    assert_eq!(v.all(), ["A.md"]);
    let at = image_path_in(&v.0, &src).unwrap();
    assert_eq!(crate::vfs::read(&at).unwrap(), b"png");
    assert_eq!(export_path_in(&v.0, &src).unwrap(), at.fs_canonicalize().unwrap());
    let mut b = Block::new(crate::model::BlockKind::Image { src_kind: "src".into(), src: at.to_string_lossy().into_owned(), width: None, height: None, caption: None, crop: None, share: None }, Default::default());
    b.align = crate::model::Align::Center;
    doc.blocks.push(b);
    s.save_editor(&a, &doc).unwrap();
    let all = v.all();
    assert!(all.len() == 2 && all[0] == "A.md" && all[1].starts_with("attachments/Pasted image "), "{all:?}");
    assert!(v.read("A.md").starts_with("a\n\n![[Pasted image "), "{}", v.read("A.md"));
    let _ = crate::vfs::remove_file(png);
}

// ------------------------------------------------------------ no text is lost, with no history to go back to

/// A vault holding `Note.md`, open in an editor.
fn open_note(name: &str, text: &str) -> (Vault, Store, String, Document) {
    let v = Vault::new(name);
    v.write("Note.md", text);
    let mut s = v.open();
    let id = id_of(&mut s, "Note.md");
    let doc = s.load_for_edit(&id, false).unwrap();
    (v, s, id, doc)
}

/// What the conflict records of `Note.md` keep of the other side.
fn recorded(s: &Store) -> Vec<String> { crate::remote::cloud::conflict::load(&local_data_dir(), s.key(), "Note.md").into_iter().map(|(_, c)| String::from_utf8(c.theirs).unwrap()).collect() }
/// Every recovery copy made of the vault's pages.
fn copies(s: &Store) -> Vec<String> {
    let mut out: Vec<_> = crate::vfs::read_dir(crate::app_dirs::kept_about(&s.top_dir).join("recovery").join(s.key()).join("copies")).into_iter().flatten().flatten().map(|e| crate::vfs::read_to_string(e.path()).unwrap()).collect();
    out.sort();
    out
}
fn none_kept_by_history(v: &Vault, s: &Store) {
    let has = |sub: &str| s.internal().join(sub).fs_exists();
    assert!(!has("history") && !has("objects") && !v.0.join(".quiet").exists());
}

/// A page edited inside another (`linked.rs`) saves through `save_editor`: the same paragraph changed
/// by Obsidian meanwhile is in a conflict record, never only gone (F3).
#[test]
fn an_edit_in_place_never_silently_wins_a_conflict() {
    use crate::remote::cloud::conflict::{self, Pick};
    let (v, mut s, id, mut doc) = open_note("in-place", "first\n\nsecond\n");
    v.write("Note.md", "first, as Obsidian has it\n\nsecond\n");
    doc.blocks[0].text = crate::model::RichText::plain("first, typed here");
    s.save_editor(&id, &doc).unwrap();
    assert_eq!(v.read("Note.md"), "first, typed here\n\nsecond\n");
    assert_eq!(recorded(&s), ["first, as Obsidian has it\n\nsecond\n"]);
    let (file, c) = conflict::load(&local_data_dir(), s.key(), "Note.md").remove(0);
    assert!(c.outside && c.regions.len() == 1);
    let taken = String::from_utf8(conflict::apply(v.read("Note.md").as_bytes(), &c, Pick::Theirs).unwrap()).unwrap();
    assert_eq!(taken, "first, as Obsidian has it\n\nsecond\n");
    assert_eq!(s.take_outside_merge(&id).unwrap().conflicts, 1, "the page is told to show its bar");
    none_kept_by_history(&v, &s);
    conflict::resolve(&file).unwrap();
}

fn long_note() -> String { (0..24).map(|i| format!("paragraph {i}\n\n")).collect::<String>() + "last\n" }

/// Emptied, or cut to a few of its paragraphs, a page's file is not what the editor goes on from (F10): not
/// while it is shown and unchanged, nor when it has edits to save.
#[test]
fn a_page_cut_short_outside_is_not_taken_in() {
    for cut in ["", "\n", "paragraph 0\n\npar"] {
        let long = long_note();
        let (v, mut s, id, mut doc) = open_note("cut", &long);
        v.write("Note.md", cut);
        assert!(s.refresh_external(&id).is_err(), "{cut:?}: taken in by a clean editor");
        doc.blocks[3].text = crate::model::RichText::plain("typed here");
        assert!(s.save_editor(&id, &doc).is_err(), "{cut:?}: merged into the edits");
        assert_eq!(v.read("Note.md"), cut);
        assert_eq!(copies(&s), vec![long.clone()], "{cut:?}: what it held is kept");
        // whole again: the edits are saved over it as ever, and nothing is left to ask
        v.write("Note.md", &long);
        s.save_editor(&id, &doc).unwrap();
        assert_eq!(v.read("Note.md"), long.replace("paragraph 3\n", "typed here\n"));
        assert!(copies(&s).is_empty());
        none_kept_by_history(&v, &s);
    }
}

/// Cut short while it was closed: opened, it shows what it was when last seen here.
#[test]
fn a_page_cut_short_while_closed_opens_as_it_was() {
    let long = long_note();
    let (v, s, id, _) = open_note("cut-closed", &long);
    s.forget_loaded(&id);
    drop(s);
    v.write("Note.md", "paragraph 0\n");
    let s = v.open();
    let doc = s.load_for_edit(&id, false).unwrap();
    assert_eq!(doc.blocks.iter().filter(|b| !b.text.is_empty()).count(), 25);
    assert_eq!((copies(&s), v.read("Note.md").as_str()), (vec![long], "paragraph 0\n"));
}

/// The longest name a page can have here still leaves room for its copy's.
#[test]
fn a_page_with_a_very_long_name_is_guarded_too() {
    let v = Vault::new("long-name");
    let name = format!("{}.md", "长".repeat(68));
    v.write(&name, &long_note());
    let mut s = v.open();
    let id = id_of(&mut s, &name);
    s.load_for_edit(&id, false).unwrap();
    v.write(&name, "");
    assert!(s.refresh_external(&id).unwrap_err().is::<Shrunk>());
    assert_eq!(copies(&s), [long_note()]);
}

/// What the owner deletes here is a deletion, however much: saved, and no question on the next opening. So is an
/// ordinary one outside (F10).
#[test]
fn deleting_most_of_a_page_is_the_owners_to_do() {
    let (v, mut s, id, mut doc) = open_note("deleted-here", &long_note());
    doc.blocks.truncate(1);
    s.save_editor(&id, &doc).unwrap();
    assert_eq!(v.read("Note.md"), "paragraph 0\n");
    assert!(s.refresh_external(&id).unwrap().is_none());
    s.forget_loaded(&id);
    drop(s);
    let mut s = v.open();
    let mut doc = s.load_for_edit(&id, false).unwrap();
    assert_eq!(doc.blocks[0].text.text, "paragraph 0");
    doc.blocks = vec![Block::text("")];
    s.save_editor(&id, &doc).unwrap();
    assert_eq!(v.read("Note.md").trim(), "");
    assert!(s.refresh_external(&id).unwrap().is_none() && copies(&s).is_empty());
    // outside: a section gone, taken in, what it was in a copy
    let (v, s, id, _) = open_note("deleted-outside", &long_note());
    v.write("Note.md", &(0..12).map(|i| format!("paragraph {i}\n\n")).collect::<String>());
    assert!(s.refresh_external(&id).unwrap().is_some() && s.shrunk(&id).is_none());
    assert_eq!(copies(&s), [long_note()]);
}

/// A file that is there and can't be read is never taken for none (F11): not by a page's save with nothing to
/// compare it with, not for its front matter, not by the metadata's own writes.
#[test]
fn a_file_that_cannot_be_read_is_not_written_over() {
    let v = Vault::new("unreadable");
    // (not text: as unreadable as a locked one, and so for root too)
    let bytes = b"---\ntags: [a]\n---\nas it was \xff\xfe\n";
    crate::vfs::write(v.0.join("Note.md"), bytes).unwrap();
    let mut s = v.open();
    let id = id_of(&mut s, "Note.md");
    let doc = Document { title: crate::model::RichText::plain("Note"), blocks: vec![Block::text("written blind")], ..Default::default() };
    assert!(s.save(&id, &doc).is_err());
    assert!(crate::vfs::read(v.0.join("Note.md")).unwrap() == bytes);
    // one there and unreadable (a folder of its name reads as an error on every system)
    let json = v.0.join("x.json");
    crate::vfs::create_dir_all(&json).unwrap();
    assert!(save_json(&json, &1).is_err() && json.fs_is_dir());
}

/// Another program writes just as a save is putting the file in place (F9). Before the last look: the two are
/// merged, or the clash recorded, from what it wrote. Between that and the swap (which keeps the file it
/// replaces, as ReplaceFileW does): what it wrote is a conflict record. In both, by the window's save and by a job's.
#[test]
fn a_write_landing_during_a_save_is_never_lost() {
    use crate::disk::{BEFORE_CHECK, BEFORE_SWAP};
    let outside = |text: &'static str| -> Box<dyn FnOnce(&Path)> { Box::new(move |p: &Path| std::fs::write(p, text).unwrap()) };
    let typed = |doc: &Document, i: usize, t: &str| { let mut d = doc.clone(); d.blocks[i].text = crate::model::RichText::plain(t); d };
    for job in [false, true] {
        let (v, mut s, id, doc) = open_note("late", "one\n\ntwo\n");
        // (a job takes a page this library wrote last)
        s.save_editor(&id, &typed(&doc, 0, "one here")).unwrap();
        let save = |s: &mut Store, d: Document| {
            if job {
                let e = d.clone();
                let mut j = s.save_job(&id, move || Some(e)).unwrap();
                j.prepare();
                assert!(s.save_job_ready(&mut j));
                if s.save_done(j.run()).unwrap().is_some() { return }
            }
            s.save_editor(&id, &d).unwrap();
        };
        // before the last look: another paragraph, merged
        BEFORE_CHECK.with(|h| *h.borrow_mut() = Some(outside("one here\n\ntwo, outside\n")));
        save(&mut s, typed(&doc, 0, "one again"));
        assert_eq!(v.read("Note.md"), "one again\n\ntwo, outside\n", "{job}");
        assert!(recorded(&s).is_empty());
        let merged = s.take_outside_merge(&id).unwrap();
        assert!(merged.conflicts == 0 && merged.doc.is_some());
        // … the same one, recorded
        let doc = s.load_for_edit(&id, false).unwrap();
        s.save_editor(&id, &typed(&doc, 0, "one more")).unwrap();
        BEFORE_CHECK.with(|h| *h.borrow_mut() = Some(outside("one outside\n\ntwo, outside\n")));
        save(&mut s, typed(&doc, 0, "one typed"));
        assert_eq!(v.read("Note.md"), "one typed\n\ntwo, outside\n");
        assert_eq!(recorded(&s), ["one outside\n\ntwo, outside\n"]);
        s.take_outside_merge(&id).unwrap();
        // after it: replaced, and in a record
        BEFORE_SWAP.with(|h| *h.borrow_mut() = Some(outside("written at the last moment\n")));
        save(&mut s, typed(&doc, 0, "one last"));
        assert_eq!(v.read("Note.md"), "one last\n\ntwo, outside\n");
        assert_eq!(recorded(&s), ["one outside\n\ntwo, outside\n", "written at the last moment\n"]);
        let told = s.take_outside_merge(&id).unwrap();
        assert!(told.conflicts == 1 && told.doc.is_none());
        // nothing written meanwhile: nothing recorded
        BEFORE_SWAP.with(|h| *h.borrow_mut() = Some(Box::new(|_| ())));
        save(&mut s, typed(&doc, 0, "one quiet"));
        assert!(recorded(&s).len() == 2 && s.take_outside_merge(&id).is_none());
        assert_eq!(v.all(), ["Note.md"], "no backup is left behind");
        none_kept_by_history(&v, &s);
    }
}

/// The file goes, or another program can't be told apart from none: the save fails and the edits stay the editor's.
#[test]
fn a_page_removed_during_a_save_is_not_made_again() {
    let (v, mut s, id, mut doc) = open_note("gone", "one\n");
    doc.blocks[0].text = crate::model::RichText::plain("typed");
    crate::disk::BEFORE_CHECK.with(|h| *h.borrow_mut() = Some(Box::new(|p: &Path| std::fs::remove_file(p).unwrap())));
    assert!(s.save_editor(&id, &doc).is_err());
    assert!(v.all().is_empty());
    s.keep_unsaved(&id, &doc).unwrap();
    assert_eq!(copies(&s), ["typed\n"]);
}

/// The file stays cut short, and the owner answers (F10). Either way both texts are there afterwards.
#[test]
fn a_page_held_back_is_settled_either_way_with_both_texts_kept() {
    let long = long_note();
    let short = "paragraph 0\n";
    for use_file in [true, false] {
        for edited in [false, true] {
            let (v, mut s, id, mut doc) = open_note("settle", &long);
            if edited { doc.blocks[5].text = crate::model::RichText::plain("typed here"); }
            let mine = if edited { long.replace("paragraph 5\n", "typed here\n") } else { long.clone() };
            v.write("Note.md", short);
            assert!(s.refresh_external(&id).unwrap_err().is::<Shrunk>());
            let held = s.shrunk(&id).unwrap();
            assert!(!held.stays() && held.text == short);
            // changed again meanwhile: asked about anew, nothing done
            v.write("Note.md", "");
            assert!(s.settle_shrink(&id, &doc, use_file).is_err() && v.read("Note.md").is_empty());
            v.write("Note.md", short);
            let taken = s.settle_shrink(&id, &doc, use_file).unwrap();
            assert_eq!(v.read("Note.md"), if use_file { short.to_string() } else { mine.clone() });
            let mut all = copies(&s);
            all.push(v.read("Note.md"));
            for t in [short.to_string(), mine, long.clone()] { assert!(all.contains(&t), "use_file {use_file}, edited {edited}: {t:?} is gone"); }
            assert_eq!(taken.is_some(), use_file);
            assert!(s.shrunk(&id).is_none() && s.refresh_external(&id).unwrap().is_none());
            // settled for good: the next opening shows the file
            s.forget_loaded(&id);
            drop(s);
            let s = v.open();
            assert_eq!(s.load_for_edit(&id, false).unwrap().blocks.len() > 5, !use_file);
            none_kept_by_history(&v, &s);
        }
    }
}

/// What a quitting app could not save waits in this computer's data for a vault: no page appears in it.
#[test]
fn an_unsaved_page_is_not_put_in_the_vault() {
    let (v, s, id, doc) = open_note("quit", "one\n");
    s.recover_later(&doc).unwrap();
    drop(s);
    let s = v.open();
    assert_eq!(v.all(), ["Note.md"]);
    assert!(s.warnings.len() == 1 && s.warnings[0].starts_with("上次退出时未保存的文档，副本在 "), "{:?}", s.warnings);
    assert!(copies(&s).len() == 1 && copies(&s)[0].contains("one"));
    drop(s);
    assert!(v.open().warnings.is_empty(), "said once");
    let _ = id;
}

// ------------------------------------------------------------ what the review of it found

fn typed(doc: &Document, i: usize, t: &str) -> Document { let mut d = doc.clone(); d.blocks[i].text = crate::model::RichText::plain(t); d }
fn paragraphs(n: usize) -> String { (0..n).map(|i| format!("paragraph {i}\n\n")).collect::<String>().trim_end().to_string() + "\n" }

/// The file is swapped, and a later step of the save fails: the other side's record is all that has its text.
#[test]
fn a_save_failing_after_the_swap_keeps_the_other_side() {
    let (v, mut s, id, doc) = open_note("after-swap", "first\n\nsecond\n");
    v.write("Note.md", "first, outside\n\nsecond\n");
    let doc = typed(&doc, 0, "first, here");
    INDEX_FAILS.with(|f| f.set(true));
    let r = s.save_editor(&id, &doc);
    assert!(r.is_err() && v.read("Note.md") == "first, here\n\nsecond\n");
    assert_eq!(recorded(&s), ["first, outside\n\nsecond\n"]);
    s.save_editor(&id, &doc).unwrap();
    assert_eq!((v.read("Note.md").as_str(), recorded(&s)), ("first, here\n\nsecond\n", vec!["first, outside\n\nsecond\n".to_string()]));
    assert_eq!(s.take_outside_merge(&id).unwrap().conflicts, 1, "and its bar comes up");
    // not swapped at all (a copy of the last save and the record are written): nothing to settle
    v.write("Note.md", "first, again\n\nsecond\n");
    crate::disk::set_crash_after(Some(2));
    let r = s.save_editor(&id, &typed(&doc, 0, "first, once more"));
    crate::disk::set_crash_after(None);
    assert!(r.is_err() && v.read("Note.md") == "first, again\n\nsecond\n" && recorded(&s).len() == 1);
    none_kept_by_history(&v, &s);
}

/// Another program writes after the save looked whether the file changed: what is written over is what was looked at.
#[test]
fn a_write_after_a_saves_look_is_merged() {
    let (v, mut s, id, doc) = open_note("after-look", "one\n\ntwo\n");
    let outside = |text: &'static str| crate::disk::AFTER_LOOK.with(|h| *h.borrow_mut() = Some(Box::new(move |p: &Path| std::fs::write(p, text).unwrap())));
    outside("one\n\ntwo, outside\n");
    s.save_editor(&id, &typed(&doc, 0, "one here")).unwrap();
    assert_eq!(v.read("Note.md"), "one here\n\ntwo, outside\n");
    let doc = s.load_for_edit(&id, false).unwrap();
    outside("one outside\n\ntwo, outside\n");
    s.save_editor(&id, &typed(&doc, 0, "one again")).unwrap();
    assert_eq!((v.read("Note.md").as_str(), recorded(&s)), ("one again\n\ntwo, outside\n", vec!["one outside\n\ntwo, outside\n".to_string()]));
}

/// Cut by less than the guard holds back, the file is taken in or merged at once: what it lost is in a copy.
#[test]
fn a_smaller_cut_is_taken_in_with_a_copy_of_what_it_lost() {
    for (had, left) in [(24, 12), (18, 1), (3, 2)] {
        let (long, short) = (paragraphs(had), paragraphs(left));
        // shown, unchanged
        let (v, s, id, _) = open_note("cut-less", &long);
        v.write("Note.md", &short);
        assert!(s.refresh_external(&id).unwrap().is_some());
        assert_eq!(copies(&s), std::slice::from_ref(&long), "{had} to {left}, shown");
        // with edits to save
        let (v, mut s, id, doc) = open_note("cut-less-merged", &long);
        v.write("Note.md", &short);
        s.save_editor(&id, &typed(&doc, 0, "typed here")).unwrap();
        assert_eq!(v.read("Note.md"), short.replacen("paragraph 0", "typed here", 1));
        assert_eq!(copies(&s), std::slice::from_ref(&long), "{had} to {left}, merged");
        // closed
        let (v, s, id, _) = open_note("cut-less-closed", &long);
        s.forget_loaded(&id);
        drop(s);
        v.write("Note.md", &short);
        let s = v.open();
        s.load_for_edit(&id, false).unwrap();
        assert_eq!(copies(&s), std::slice::from_ref(&long), "{had} to {left}, closed");
        assert!(s.shrunk(&id).is_none());
    }
    // within a paragraph: cut off partway, or a good part of it gone
    let one = "a paragraph of some length, with words at its start, words in its middle that say a good deal, and words at its end\n";
    for t in ["a paragraph of some length, with words at its start, words in its middle that say a good\n", "a paragraph of some length, with words at its start, and words at its end\n"] {
        let (v, s, id, _) = open_note("cut-within", one);
        v.write("Note.md", t);
        assert!(s.refresh_external(&id).unwrap().is_some());
        assert_eq!(copies(&s), [one]);
        assert!(s.take_copies(&id).len() == 1 && s.take_copies(&id).is_empty(), "told once");
    }
    // written on, or a paragraph reworded: nothing is lost, and no copy made
    let (v, s, id, _) = open_note("not-cut", "one\n\ntwo words here\n");
    for t in ["one\n\ntwo words here\n\nthree\n", "zero\n\none\n\ntwo words there\n\nthree\n"] { v.write("Note.md", t); assert!(s.refresh_external(&id).unwrap().is_some()); }
    assert!(copies(&s).is_empty());
}

/// A sync service puts an older version back over what was saved here last, of the same length or longer.
#[test]
fn an_older_version_put_back_leaves_the_last_save_in_a_copy() {
    let (old, new) = ("one\n\ntwo\n", "one\n\ntwo, written here\n");
    for case in ["shown", "shown, opened again since", "merged", "closed", "closed by a tool"] {
        let (v, mut s, id, doc) = open_note("older", old);
        s.save_editor(&id, &typed(&doc, 0, "first")).unwrap();
        s.save_editor(&id, &typed(&doc, 1, "two, written here")).unwrap();
        assert!(copies(&s).is_empty(), "none for a save of its own");
        match case {
            "shown" => { v.write("Note.md", old); assert!(s.refresh_external(&id).unwrap().is_some()); }
            "shown, opened again since" => {
                s.forget_loaded(&id);
                drop(s);
                s = v.open();
                s.load_for_edit(&id, false).unwrap();
                v.write("Note.md", old);
                assert!(s.refresh_external(&id).unwrap().is_some());
            }
            "merged" => { v.write("Note.md", old); s.save_editor(&id, &typed(&doc, 0, "typed since")).unwrap(); }
            _ => {
                s.forget_loaded(&id);
                // (opened and closed again as it is: still this library's last save)
                s.load_for_edit(&id, false).unwrap();
                s.forget_loaded(&id);
                assert!(copies(&s).is_empty());
                v.write("Note.md", old);
                drop(s);
                if case == "closed by a tool" { let mut t = Store::open_for_tools(v.0.to_path_buf()).unwrap(); t.list(); t.rewrite_text(&id, |t| Some(format!("---\na: 1\n---\n{t}"))).unwrap(); }
                s = v.open();
                s.load_for_edit(&id, false).unwrap();
            }
        }
        assert_eq!(copies(&s), [new], "{case}");
        none_kept_by_history(&v, &s);
    }
}

/// The command line reads and writes a note emptied while the app was closed: what the app last saw of it is
/// there still, or in a copy.
#[test]
fn a_tool_never_lowers_what_was_last_seen() {
    let long = long_note();
    let (v, s, id, _) = open_note("tool", &long);
    s.forget_loaded(&id);
    drop(s);
    v.write("Note.md", "");
    let tool = || { let mut t = Store::open_for_tools(v.0.to_path_buf()).unwrap(); t.list(); t };
    let t = tool();
    assert_eq!(t.load_for_edit(&id, false).unwrap().blocks.iter().filter(|b| !b.text.is_empty()).count(), 0, "a tool reads the file");
    t.forget_loaded(&id);
    drop(t);
    let s = v.open();
    assert!(s.load_for_edit(&id, false).unwrap().blocks.len() > 5 && s.shrunk(&id).is_some());
    assert_eq!(copies(&s), std::slice::from_ref(&long));
    drop(s);
    // written over by one: its properties, or a page
    for page in [false, true] {
        let (v, s, id, _) = open_note("tool-writes", &long);
        s.forget_loaded(&id);
        drop(s);
        v.write("Note.md", "");
        let mut t = Store::open_for_tools(v.0.to_path_buf()).unwrap();
        t.list();
        if page { let d = t.load_for_edit(&id, false).unwrap(); t.save_editor(&id, &typed(&d, 0, "from a tool")).unwrap(); }
        else { assert!(t.rewrite_text(&id, |_| Some("---\na: 1\n---\n".into())).unwrap()); }
        assert_eq!(copies(&t), std::slice::from_ref(&long), "{page}");
        none_kept_by_history(&v, &t);
    }
}

/// An empty file taken in on purpose once is no leave to empty what is written afterwards.
#[test]
fn accepting_an_empty_file_is_for_that_once() {
    let long = long_note();
    for written_here in [true, false] {
        let (v, mut s, id, doc) = open_note("once", &long);
        v.write("Note.md", "");
        assert!(s.refresh_external(&id).is_err());
        s.settle_shrink(&id, &doc, true).unwrap().unwrap();
        let new = paragraphs(30);
        if written_here { let d = s.parse_doc(&id, &new).unwrap(); s.save_editor(&id, &d).unwrap(); }
        else { v.write("Note.md", &new); s.refresh_external(&id).unwrap().unwrap(); }
        let new = v.read("Note.md");
        v.write("Note.md", "");
        assert!(s.refresh_external(&id).is_err_and(|e| e.is::<Shrunk>()), "written here: {written_here}");
        assert!(copies(&s).contains(&new));
    }
}

/// A pick on a conflict replaces the file: what it held is in a copy, and a write landing meanwhile stops it.
#[test]
fn a_pick_on_a_conflict_keeps_what_it_replaces() {
    use crate::remote::cloud::conflict::{self, Pick};
    let whole = |s: &Store| guard::keep_conflict_at(s.key(), "Note.md", b"mine\n", b"theirs\n", &[], "x").unwrap();
    let (v, s, _, _) = open_note("pick", "mine, and more since\n");
    let r = whole(&s);
    crate::disk::BEFORE_CHECK.with(|h| *h.borrow_mut() = Some(Box::new(|p: &Path| std::fs::write(p, "written meanwhile\n").unwrap())));
    let stopped = conflict::settle(&v.0, &r, Pick::Theirs).is_err();
    crate::disk::BEFORE_CHECK.with(|h| h.borrow_mut().take());
    assert!(stopped && v.read("Note.md") == "written meanwhile\n" && r.fs_exists(), "written over, or the record gone");
    v.write("Note.md", "mine, and more since\n");
    let had = copies(&s).len();
    conflict::settle(&v.0, &r, Pick::Theirs).unwrap();
    assert!(v.read("Note.md") == "theirs\n" && !r.fs_exists() && copies(&s).contains(&"mine, and more since\n".to_string()) && copies(&s).len() <= had + 1);
    // theirs let go: it was nowhere else either
    let r = whole(&s);
    v.write("Note.md", "mine\n");
    conflict::settle(&v.0, &r, Pick::Mine).unwrap();
    assert!(v.read("Note.md") == "mine\n" && copies(&s).contains(&"theirs\n".to_string()));
    // written at the very moment: a record of its own
    let r = whole(&s);
    crate::disk::BEFORE_SWAP.with(|h| *h.borrow_mut() = Some(Box::new(|p: &Path| std::fs::write(p, "at the last moment\n").unwrap())));
    conflict::settle(&v.0, &r, Pick::Theirs).unwrap();
    crate::disk::BEFORE_SWAP.with(|h| h.borrow_mut().take());
    assert_eq!((v.read("Note.md").as_str(), recorded(&s)), ("theirs\n", vec!["at the last moment\n".to_string()]));
    assert_eq!(v.all(), ["Note.md"]);
}

/// Conflict records follow their page: renamed, moved with its folder, renamed outside Quiet.
#[test]
fn a_conflicts_record_follows_its_page() {
    use crate::remote::cloud::conflict;
    let v = Vault::new("record-follows");
    v.write("notes/A.md", "a\n");
    v.write("notes/B.md", "b\n");
    let mut s = v.open();
    for n in ["A", "B"] { guard::keep_conflict_at(s.key(), &format!("notes/{n}.md"), b"", n.as_bytes(), &[], "x").unwrap(); }
    let of = |s: &Store, rel: &str| conflict::load(&local_data_dir(), s.key(), rel).into_iter().map(|(_, c)| String::from_utf8(c.theirs).unwrap()).collect::<Vec<_>>();
    let a = id_of(&mut s, "notes/A.md");
    s.follow_name(&a, "Renamed").unwrap();
    assert_eq!((v.read("notes/Renamed.md").as_str(), of(&s, "notes/Renamed.md")), ("a\n", vec!["A".to_string()]));
    let f = id_of(&mut s, "notes");
    s.rename(&f, "folder").unwrap();
    assert_eq!((of(&s, "folder/Renamed.md"), of(&s, "folder/B.md")), (vec!["A".to_string()], vec!["B".to_string()]));
    s.update_meta(&a, |m| m.pinned = true).unwrap();
    s.list();
    crate::vfs::rename(v.0.join("folder/Renamed.md"), v.0.join("By hand.md")).unwrap();
    assert!(s.list().iter().any(|e| e.id == a && e.meta.rel == "By hand.md"));
    assert_eq!(of(&s, "By hand.md"), ["A"]);
    // a page that takes the other format can't take the record's text: that is in a copy
    let b = id_of(&mut s, "folder/B.md");
    s.convert(&b, false).unwrap();
    assert!(of(&s, "folder/B.xml").is_empty() && of(&s, "folder/B.md").is_empty() && copies(&s) == ["B"]);
    // a file of its own, outside the vault
    let alone = crate::vfs::TestDir::new("fdl-vault-record-alone");
    crate::vfs::write(alone.join("Own.md"), "own\n").unwrap();
    let own = s.open_local(&alone.join("Own.md")).unwrap();
    let at = s.local_path(&own).unwrap();
    guard::keep_conflict_at(s.key(), &at.to_string_lossy(), b"", b"O", &[], "x").unwrap();
    s.follow_name(&own, "Renamed").unwrap();
    assert_eq!(of(&s, &at.with_file_name("Renamed.md").to_string_lossy()), ["O"]);
    let _ = crate::vfs::remove_dir_all(crate::conflict_record::dir(&local_data_dir(), s.key()));
}

/// What a save left beside a note (the text it replaced, not compared yet when the app died) is in a copy once
/// the vault is opened. No other program's `.tmp` is touched.
#[test]
fn a_backup_a_save_left_is_a_copy_on_the_next_opening() {
    let v = Vault::new("leftover");
    let (a, b, c) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    v.write("notes/Note.md", "as it is\n");
    let ours = [format!("notes/Note.md.{a}.tmp"), format!("notes/Note.md.{b}.tmp")];
    v.write(&ours[0], "replaced unseen\n");
    v.write(&ours[1], "as it is\n");
    let others = [format!("notes/Gone.md.{c}.tmp"), "notes/Note.md.tmp".into(), "notes/Note.md.1234.tmp".into(), format!("notes/Note.md.{}.tmp", c.simple()), format!("notes/Note.md.{}.tmp", c.to_string().to_uppercase()), format!("notes/{c}.tmp"), format!("notes/Note.md.{c}.tmp.bak"), format!("notes/x.docx.{c}.tmp")];
    v.write("notes/x.docx", "docx");
    for o in &others { v.write(o, "theirs"); }
    // a tool leaves them to the app
    let mut t = Store::open_for_tools(v.0.to_path_buf()).unwrap();
    t.list();
    assert!(v.0.join(&ours[0]).fs_exists());
    drop(t);
    let s = v.open();
    assert_eq!(copies(&s), ["replaced unseen\n"]);
    for o in &ours { assert!(!v.0.join(o).fs_exists(), "{o}"); }
    for o in &others { assert_eq!(v.read(o), "theirs", "{o}"); }
    assert!(s.warnings.len() == 1 && s.warnings[0].starts_with("上次保存时留下的内容，副本在 "), "{:?}", s.warnings);
}

/// 「保留我的」 on a page a picture was pasted into: the picture is in the vault, not only its link.
#[test]
fn keeping_mine_brings_the_pictures_along() {
    let (v, mut s, id, mut doc) = open_note("settle-picture", &long_note());
    v.write(".obsidian/app.json", r#"{"attachmentFolderPath":"attachments"}"#);
    let png = v.0.with_extension("settle.png");
    crate::vfs::write(&png, b"png").unwrap();
    let src = image_path_in(&v.0, &s.import_attachment(&png).unwrap()).unwrap();
    doc.blocks.push(Block::new(crate::model::BlockKind::Image { src_kind: "src".into(), src: src.to_string_lossy().into_owned(), width: None, height: None, caption: None, crop: None, share: None }, Default::default()));
    v.write("Note.md", "");
    assert!(s.save_editor(&id, &doc).is_err_and(|e| e.is::<Shrunk>()));
    s.settle_shrink(&id, &doc, false).unwrap();
    let all = v.all();
    let picture = all.iter().find(|p| p.starts_with("attachments/")).unwrap_or_else(|| panic!("{all:?}"));
    assert!(v.read("Note.md").contains(picture.rsplit('/').next().unwrap()), "{}", v.read("Note.md"));
    let _ = crate::vfs::remove_file(png);
}

/// What Quiet keeps of a vault is that vault's: not of another one made where it was, nor lost to a link left there.
#[test]
fn a_new_vault_at_a_renamed_ones_path_is_its_own() {
    let v = Vault::new("same-path");
    let (at, away) = (v.0.join("Vault"), v.0.join("Away"));
    let make = |text: &str| { crate::vfs::create_dir_all(at.join(".obsidian")).unwrap(); crate::vfs::write(at.join("A.md"), text).unwrap(); };
    let open = |p: &Path| { let mut s = Store::open_at(p.to_path_buf()).unwrap(); s.list(); s };
    make("first\n");
    let mut s = open(&at);
    let a = id_of(&mut s, "A.md");
    s.delete(&a, None).unwrap();
    let first = s.internal();
    drop(s);
    crate::vfs::rename(&at, &away).unwrap();
    make("second\n");
    let mut s = open(&at);
    let second = s.internal();
    assert!(second != first && s.list_trash().is_empty(), "the second vault has the first one's");
    drop(s);
    assert_eq!(open(&at).internal(), second, "found again");
    // the first, where it is now
    let mut s = open(&away);
    assert_eq!((s.internal(), s.list_trash().len()), (first.clone(), 1));
    s.restore(&a).unwrap();
    assert_eq!((crate::vfs::read_to_string(away.join("A.md")).unwrap().as_str(), crate::vfs::read_to_string(at.join("A.md")).unwrap().as_str()), ("first\n", "second\n"));
    s.delete(&a, None).unwrap();
    drop(s);
    // moved once more, a link left where it was: by either name the same
    #[cfg(unix)]
    {
        let further = v.0.join("Further");
        crate::vfs::rename(&away, &further).unwrap();
        std::os::unix::fs::symlink(&further, &away).unwrap();
        for p in [&further, &away] { let mut s = open(p); assert_eq!((s.internal(), s.list_trash().len()), (first.clone(), 1), "{}", p.display()); }
    }
    for d in [first, second] { let _ = crate::vfs::remove_dir_all(d); }
}

// ------------------------------------------------------------ what version history used to keep

/// A tool (the command line, an agent) takes text out of a page the app has never seen changed: nobody saw it
/// go, so what the page was is in a copy. One that only adds or rewords leaves none.
#[test]
fn a_tool_taking_text_out_of_a_page_leaves_a_copy() {
    let was = "one\n\ntwo\n\nthree\n";
    for seen in [false, true] {
        for props in [false, true] {
            let v = Vault::new("tool-cuts");
            v.write("Note.md", was);
            if seen { let mut s = v.open(); let id = id_of(&mut s, "Note.md"); s.load_for_edit(&id, false).unwrap(); s.forget_loaded(&id); }
            let mut t = Store::open_for_tools(v.0.to_path_buf()).unwrap();
            let id = id_of(&mut t, "Note.md");
            let mut doc = t.load_for_edit(&id, false).unwrap();
            doc.blocks.push(Block::text("four"));
            t.save_editor(&id, &doc).unwrap();
            assert!(copies(&t).is_empty(), "added to: nothing lost");
            let had = v.read("Note.md");
            if props { t.rewrite_text(&id, |_| Some("one\n".into())).unwrap(); }
            else { doc.blocks.truncate(1); t.save_editor(&id, &doc).unwrap(); }
            assert_eq!(v.read("Note.md"), "one\n");
            assert_eq!(copies(&t), [had], "seen {seen}, props {props}");
        }
    }
}

/// A 画板 or a 数据表 closed as it was saved here, then an older one put back by a sync service: that save is in a copy.
#[test]
fn an_older_board_or_table_put_back_leaves_the_last_save_in_a_copy() {
    let kept = |s: &Store| crate::vfs::read_dir(s.copies_folder()).into_iter().flatten().flatten().map(|e| crate::vfs::read(e.path()).unwrap()).collect::<Vec<_>>();
    let v = Vault::new("older-board");
    let mut s = v.open();
    let id = s.create_board_in("Plan", &Default::default(), None).unwrap();
    let old = crate::vfs::read(v.0.join("Plan.excalidraw")).unwrap();
    let mut doc = s.load_for_edit(&id, false).unwrap();
    let crate::model::BlockKind::Board(b) = &mut doc.blocks[0].kind else { panic!("a board's page") };
    std::sync::Arc::make_mut(b).app.view_background_color = "#ffc9c9".into();
    s.save_editor(&id, &doc).unwrap();
    let saved = crate::vfs::read(v.0.join("Plan.excalidraw")).unwrap();
    assert_ne!(old, saved);
    s.forget_loaded(&id);
    drop(s);
    crate::vfs::write(v.0.join("Plan.excalidraw"), &old).unwrap();
    let s = v.open();
    s.load_for_edit(&id, false).unwrap();
    assert_eq!(kept(&s), [saved]);

    if !crate::table::sqlite::available() { return }
    let v = Vault::new("older-table");
    let mut s = v.open();
    let id = s.create_table_in("Books", &crate::table::Base::blank_named(0, "Books", "Title"), None).unwrap();
    let path = v.0.join("Books.sqlite");
    let old = crate::vfs::read(&path).unwrap();
    s.table_opened(&id).unwrap();
    crate::vfs::write(&path, [&old[..], &[0; 512]].concat()).unwrap();   // (stands for an edit)
    let saved = crate::vfs::read(&path).unwrap();
    s.table_left(&id);
    drop(s);
    let s = v.open();
    s.table_opened(&id).unwrap();
    assert!(kept(&s).is_empty(), "as it was left");
    crate::vfs::write(&path, &old).unwrap();
    s.table_opened(&id).unwrap();
    assert_eq!(kept(&s), [saved]);
}

/// Nothing keeps earlier versions of a page, in a plain library or a vault: whatever is done to its pages, no
/// `history/` or `objects/` folder is made, in it or where Quiet keeps its own files about it.
#[test]
fn no_library_keeps_a_history() {
    for vault in [false, true] {
        let v = Vault::new("no-history");
        if !vault { crate::vfs::remove_dir_all(v.0.join(".obsidian")).unwrap(); }
        for (p, t) in [("Note.md", "one\n\ntwo\n"), ("In/Link.md", "[n](../Note.md) and [[Note]]\n"), ("Page.xml", "<title>Page</title>\n<p>one</p>\n<p>two</p>\n")] { v.write(p, t); }
        let mut s = v.open();
        assert_eq!(s.internal().starts_with(&*v.0), !vault);
        let none = |s: &Store, after: &str| for at in [s.internal(), v.0.join(".quiet"), v.0.to_path_buf()] {
            for d in ["history", "history-trash", "objects"] { assert!(!at.join(d).fs_exists(), "vault {vault}, after {after}: {d}"); }
        };
        none(&s, "opening");
        for rel in ["Note.md", "Page.xml"] {
            let id = id_of(&mut s, rel);
            let mut doc = s.load_for_edit(&id, false).unwrap();
            let edit = |doc: &mut Document, t: &str| doc.blocks[0].text = crate::model::RichText::plain(t);
            for t in ["edited", "edited again"] { edit(&mut doc, t); s.save_editor(&id, &doc).unwrap(); }
            none(&s, "saves");
            // off the window's thread
            edit(&mut doc, "a job's");
            let d = doc.clone();
            if let Some(mut job) = s.save_job(&id, move || Some(d)) { job.prepare(); assert!(s.save_job_ready(&mut job)); let w = job.run(); s.save_done(w).unwrap().unwrap(); }
            none(&s, "a save job");
            // taken in, then a conflict and its pick
            v.write(rel, &v.read(rel).replace("two", "two, outside"));
            doc = s.refresh_external(&id).unwrap().unwrap();
            v.write(rel, &v.read(rel).replace("a job's", "theirs"));
            edit(&mut doc, "mine");
            s.save_editor(&id, &doc).unwrap();
            let records = crate::remote::cloud::conflict::load(&local_data_dir(), s.key(), rel);
            assert_eq!(records.len(), 1, "{rel}");
            crate::remote::cloud::conflict::settle(&v.0, &records[0].0, crate::remote::cloud::conflict::Pick::Both).unwrap();
            s.refresh_external(&id).unwrap();
            s.keep_unsaved(&id, &doc).unwrap();
            s.forget_loaded(&id);
            none(&s, "a conflict");
        }
        let (note, page, folder) = (id_of(&mut s, "Note.md"), id_of(&mut s, "Page.xml"), id_of(&mut s, "In"));
        s.rename(&note, "Renamed").unwrap();
        s.rename(&page, "Page two").unwrap();
        s.set_parent(&note, Some(&folder)).unwrap();
        s.rename(&folder, "Within").unwrap();
        s.rewrite_text(&note, |t| Some(format!("---\na: 1\n---\n{t}"))).unwrap();
        s.convert(&page, true).unwrap();
        none(&s, "renames, moves and rewrites");
        for id in [&note, &folder] { s.delete(id, None).unwrap(); s.restore(id).unwrap(); s.delete(id, None).unwrap(); }
        s.purge(&folder).unwrap();
        none(&s, "the 回收站");
        s.create_board_in("Board", &Default::default(), None).unwrap();
        if crate::table::sqlite::available() {
            let t = s.create_table_in("Books", &crate::table::Base::blank_named(0, "Books", "Title"), None).unwrap();
            s.table_opened(&t).unwrap();
            s.table_left(&t);
        }
        let other = Vault::new("no-history-other");
        s.move_across(&mut other.open(), &page, None, Place::Before(None)).unwrap();
        drop(s);
        let mut t = Store::open_for_tools(v.0.to_path_buf()).unwrap();
        let made = t.create_from(&Document { title: crate::model::RichText::plain("A tool's"), ..Default::default() }).unwrap();
        t.delete(&made, None).unwrap();
        drop(t);
        none(&v.open(), "all of it");
    }
}

/// A note still online only is not downloaded to be indexed: it can be meant, what it says is not
/// known, and `unread` says so; once it is here the next listing reads it. An unchanged one is not read again.
#[test]
fn an_online_only_note_is_indexed_once_it_is_here() {
    let v = Vault::new("online-links");
    v.write("Alpha.md", "");
    v.write("here.md", "# [[Alpha]] [[Far]]\n");
    v.write("Far.md", "# [[Alpha]]\n");
    let far = v.0.join("Far.md");
    crate::vfs::set_dataless(&far, true);
    let reads = || DOC_READS.with(|n| n.get());
    let mut s = v.open();
    let (alpha, far_id) = (id_of(&mut s, "Alpha.md"), id_of(&mut s, "Far.md"));
    let was = reads();
    let t = s.topic(&alpha).unwrap();
    assert_eq!((t.topic.routed.len(), t.unread, t.topic.routed[0].with.clone()), (1, 1, vec!["Far.md".to_string()]));
    assert_eq!((s.topic(&far_id).unwrap().topic.routed.len(), reads()), (1, was));
    crate::vfs::set_dataless(&far, false);
    s.list();
    let t = s.topic(&alpha).unwrap();
    assert_eq!((t.topic.routed.len(), t.unread, reads()), (2, 0, was + 1));
    // The next launch goes by what was kept, and reads none.
    drop(s);
    let mut s = v.open();
    assert_eq!((s.topic(&alpha).unwrap().topic.routed.len(), reads()), (2, was + 1));
}

// ------------------------------------------------------------ what the second review of it found

/// `path` as last written `days` ago.
fn aged(path: &Path, days: u64) { std::fs::File::options().write(true).open(path).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86_400)).unwrap() }

/// Text taken out in another program that saves every couple of seconds, the page open in both: one copy, of the
/// text before, not one a save. A good deal gone at once, or what was saved here last, is a copy whenever it is.
#[test]
fn a_run_of_small_losses_outside_leaves_one_copy() {
    let (v, mut s, id, _) = open_note("backspace", "one\n\nsome words typed in the other program, one after another\n");
    let full = v.read("Note.md");
    let mut text = full.trim_end().to_string();
    let (mut told, mut backspace) = (0, |s: &mut Store, v: &Vault| { text.truncate(text.len() - 2); v.write("Note.md", &format!("{text}\n")); assert!(s.refresh_external(&id).unwrap().is_some()); s.take_copies(&id).len() });
    for _ in 0..20 { told += backspace(&mut s, &v); }
    assert_eq!((copies(&s), told), (vec![full.clone()], 1));
    // a while later: one more
    s.runs.borrow_mut().values_mut().for_each(|r| r.at -= guard::RUN);
    let before = v.read("Note.md");
    for _ in 0..3 { backspace(&mut s, &v); }
    assert!(copies(&s).len() == 2 && copies(&s).contains(&before));
    // much of it at once, in the middle of a run
    let long = format!("{}\n{}", v.read("Note.md"), (0..12).map(|i| format!("\na line of the page, number {i}\n")).collect::<String>());
    v.write("Note.md", &long);
    assert!(s.refresh_external(&id).unwrap().is_some());
    v.write("Note.md", &long[..long.len() / 2]);
    assert!(s.refresh_external(&id).unwrap().is_some());
    assert!(copies(&s).contains(&long));
    // and what was saved here last, however little goes
    let doc = s.load_for_edit(&id, true).unwrap();
    s.save_editor(&id, &typed(&doc, 0, "one, said here")).unwrap();
    let ours = v.read("Note.md");
    v.write("Note.md", &ours.replace("one, said here", "one, said"));
    assert!(s.refresh_external(&id).unwrap().is_some());
    assert!(copies(&s).contains(&ours));
    // closed and opened again: what went meanwhile was no part of a run seen here
    let ours = v.read("Note.md");
    s.forget_loaded(&id);
    v.write("Note.md", &ours.replace("one, said", "one"));
    s.load_for_edit(&id, false).unwrap();
    assert!(copies(&s).contains(&ours));
}

/// The copies take so much of the disk and no more, the oldest going first; the newest stay whatever their size.
#[test]
fn recovery_copies_are_kept_within_a_size() {
    let d = crate::vfs::TestDir::new("fdl-copies-cap");
    crate::vfs::create_dir_all(&d).unwrap();
    let made = |t: u64, n: usize| crate::vfs::write(d.join(format!("{t}-Note.md")), "x".repeat(n)).unwrap();
    for t in 0..30 { made(1_000 + t, 100); }
    let left = |max: u64, newest: usize| { crate::recovery::trim(&d, max, newest); let mut v: Vec<u64> = crate::vfs::read_dir(&d).unwrap().flatten().filter_map(|e| e.file_name().to_str()?.split_once('-')?.0.parse().ok()).collect(); v.sort(); v };
    assert_eq!(left(3_000, 5).len(), 30);
    assert_eq!(left(1_000, 5), (1_020..1_030).collect::<Vec<_>>());
    assert_eq!(left(10, 5), (1_025..1_030).collect::<Vec<_>>(), "the newest stay");
}

/// A page left unsaved long ago is a copy from the day it is found: not pruned in the opening that tells of it.
#[test]
fn an_unsaved_page_found_late_is_dated_now() {
    let (v, s, _, doc) = open_note("quit-late", "one\n");
    s.recover_later(&doc).unwrap();
    let left = crate::vfs::read_dir(s.recovery_dir()).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "xml")).unwrap();
    aged(&left, 100);
    drop(s);
    let s = v.open();
    assert!(s.warnings.len() == 1 && s.warnings[0].starts_with("上次退出时未保存的文档，副本在 "), "{:?}", s.warnings);
    assert!(copies(&s).len() == 1 && copies(&s)[0].contains("one"), "told of, and gone");
    assert!(PathBuf::from(s.warnings[0].strip_prefix("上次退出时未保存的文档，副本在 ").unwrap()).is_file() && !left.exists());
    drop(s);
    let s = v.open();
    assert!(copies(&s).len() == 1 && s.warnings.is_empty());
}

/// Every copy made of a page before anything could tell of it is told of; an older version put back over the last
/// save here too, though it lost nothing. What nothing told of before quitting is told of the next time.
#[test]
fn no_copy_goes_untold() {
    let (v, mut s, id, doc) = open_note("told", "one\n\ntwo\n\nthree\n");
    v.write("Note.md", "one\n\ntwo\n");
    assert!(s.refresh_external(&id).unwrap().is_some());
    s.keep_unsaved(&id, &typed(&doc, 0, "typed, and not saved")).unwrap();
    assert_eq!(s.take_copies(&id).len(), 2);
    assert!(s.take_copies(&id).is_empty(), "once");
    // three paragraphs were taken out here; an older version with them is put back while the page is closed
    let longer = "one\n\ntwo\n\nthree, from before\n";
    let doc = s.load_for_edit(&id, false).unwrap();
    s.save_editor(&id, &typed(&doc, 0, "one")).unwrap();
    s.save_editor(&id, &typed(&doc, 1, "two")).unwrap();
    s.wrote(&id, "one\n\ntwo\n");
    s.forget_loaded(&id);
    v.write("Note.md", longer);
    s.load_for_edit(&id, false).unwrap();
    assert_eq!(s.take_copies(&id).len(), 1, "what was saved here last is replaced: told");
    // quitting
    s.keep_unsaved(&id, &typed(&doc, 0, "typed as it quit")).unwrap();
    s.tell_later();
    drop(s);
    let s = v.open();
    assert!(s.warnings.len() == 1 && s.warnings[0].contains("副本在 "), "{:?}", s.warnings);
    drop(s);
    assert!(v.open().warnings.is_empty(), "once");
}

/// A page edited inside another whose save is refused as the app goes: in a copy, or an error when not even that can be.
#[test]
fn a_page_that_cant_be_saved_on_quitting_is_kept() {
    let long = long_note();
    let (v, mut s, id, doc) = open_note("quit-refused", &long);
    let mine = typed(&doc, 3, "typed here");
    assert!(s.save_or_keep(&id, &mine).unwrap().is_some());
    v.write("Note.md", "paragraph 0\n");
    assert!(s.save_or_keep(&id, &typed(&doc, 4, "typed here, and refused")).unwrap().is_none());
    assert_eq!(v.read("Note.md"), "paragraph 0\n");
    assert!(copies(&s).iter().any(|c| c.contains("typed here, and refused")), "{:?}", copies(&s));
    let dir = s.copies_dir();
    let n = copies(&s).len();
    s.save_or_keep(&id, &typed(&doc, 4, "typed here, and refused")).unwrap();
    assert_eq!(copies(&s).len(), n, "the same text once");
    crate::vfs::remove_dir_all(&dir).unwrap();
    crate::vfs::write(&dir, "in the way").unwrap();
    assert!(s.save_or_keep(&id, &typed(&doc, 4, "typed again")).is_err());
    crate::vfs::remove_file(&dir).unwrap();
}

/// A 数据表 let go of without another page opened (its tab or window closed, the app quit) is as it was left.
#[test]
fn a_table_let_go_of_is_remembered_as_it_was_left() {
    if !crate::table::sqlite::available() { return }
    let v = Vault::new("table-closed");
    let mut s = v.open();
    let id = s.create_table_in("Books", &crate::table::Base::blank_named(0, "Books", "Title"), None).unwrap();
    let path = v.0.join("Books.sqlite");
    let old = crate::vfs::read(&path).unwrap();
    s.table_opened(&id).unwrap();
    crate::vfs::write(&path, [&old[..], &[0; 512]].concat()).unwrap();   // (stands for an edit)
    let saved = crate::vfs::read(&path).unwrap();
    s.forget_loaded(&id);
    crate::vfs::write(&path, &old).unwrap();
    s.table_opened(&id).unwrap();
    let kept: Vec<_> = crate::vfs::read_dir(s.copies_folder()).into_iter().flatten().flatten().map(|e| crate::vfs::read(e.path()).unwrap()).collect();
    assert_eq!(kept, [saved]);
}

/// Another program writes a page as it is converted: what it wrote is in the converted page, or kept.
#[test]
fn a_write_as_a_page_is_converted_is_never_lost() {
    for when in ["moved", "look", "swap", "old name"] {
        let (v, mut s, id, _) = open_note("convert", "one\n\ntwo\n");
        let write = |text: &'static str| -> Box<dyn FnOnce(&Path)> { Box::new(move |p: &Path| std::fs::write(p, text).unwrap()) };
        let old = v.0.join("Note.md");
        match when {
            "moved" => crate::disk::AFTER_LOOK.with(|h| *h.borrow_mut() = Some(write("one\n\ntwo\n\nwritten meanwhile\n"))),
            "look" => crate::disk::BEFORE_CHECK.with(|h| *h.borrow_mut() = Some(write("one\n\ntwo\n\nwritten meanwhile\n"))),
            "swap" => crate::disk::BEFORE_SWAP.with(|h| *h.borrow_mut() = Some(write("one\n\ntwo\n\nwritten meanwhile\n"))),
            _ => crate::disk::BEFORE_CHECK.with(|h| *h.borrow_mut() = Some(Box::new(move |_: &Path| std::fs::write(old, "written meanwhile\n").unwrap()))),
        }
        s.convert(&id, false).unwrap();
        let there = v.all().iter().map(|p| v.read(p)).collect::<String>();
        let records = crate::conflict_record::read_all(&local_data_dir(), s.key()).into_iter().map(|(_, c)| String::from_utf8(c.theirs).unwrap()).collect::<String>() + &copies(&s).concat();
        assert!(there.contains("written meanwhile") || records.contains("written meanwhile"), "{when}: {there}");
        assert!(there.contains("<p>two</p>"), "{when}: {there}");
        let _ = crate::vfs::remove_dir_all(crate::conflict_record::dir(&local_data_dir(), s.key()));
        for f in [&crate::disk::AFTER_LOOK, &crate::disk::BEFORE_CHECK, &crate::disk::BEFORE_SWAP] { f.with(|h| h.borrow_mut().take()); }
    }
}

/// What was last seen of a page opened every day and never changed isn't the oldest there is.
#[test]
fn a_page_seen_again_is_seen_today() {
    let (_v, s, id, _) = open_note("seen", "one\n");
    let p = s.seen_file(&id).unwrap();
    aged(&p, 200);
    s.forget_loaded(&id);
    s.load_for_edit(&id, false).unwrap();
    assert!(std::fs::metadata(&p).unwrap().modified().unwrap().elapsed().unwrap().as_secs() < 3600);
}

/// A backup whose note is gone: a copy, once it is no write on its way; nothing that isn't exactly Quiet's name is touched.
#[test]
fn a_backup_whose_note_is_gone_is_a_copy_too() {
    let v = Vault::new("leftover-gone");
    let (a, b) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let (old, fresh) = (format!("notes/Gone.md.{a}.tmp"), format!("notes/New.md.{b}.tmp"));
    let others = [format!("notes/Gone.md.{}.tmp", b.simple()), format!("notes/Gone.docx.{b}.tmp"), "notes/Gone.md.tmp".to_string(), format!("notes/Gone.md.{b}.tmp.bak")];
    v.write("notes/Note.md", "a note\n");
    for (p, t) in std::iter::once((&old, "what is left of it\n")).chain(others.iter().map(|o| (o, "theirs"))) { v.write(p, t); aged(&v.0.join(p), 1); }
    v.write(&fresh, "being written");
    let s = v.open();
    assert_eq!(copies(&s), ["what is left of it\n"]);
    assert!(!v.0.join(&old).exists() && s.warnings.len() == 1 && s.warnings[0].starts_with("上次保存时留下的内容，副本在 "), "{:?}", s.warnings);
    assert_eq!(v.read(&fresh), "being written");
    for o in &others { assert_eq!(v.read(o), "theirs", "{o}"); }
}

/// A picture only the other side of a conflict shows is in use: picking that side must bring it back.
#[test]
fn a_picture_only_a_conflict_shows_is_in_use() {
    let v = Vault::new("record-picture");
    v.write("Note.md", "one\n");
    let s = v.open();
    let assets = crate::library_paths::assets_in(&v.0);
    crate::vfs::create_dir_all(&assets).unwrap();
    for n in ["shown.png", "stray.png"] { crate::vfs::write(assets.join(n), "png").unwrap(); }
    let unused = |s: &Store| Store::unused_assets_at(v.0.to_path_buf(), vec![], s.kept_texts()).unwrap().into_iter().map(|(n, _)| n).collect::<Vec<_>>();
    assert_eq!(unused(&s), ["shown.png", "stray.png"]);
    let file = guard::keep_conflict_at(s.key(), "Note.md", b"one\n", b"one\n\n![](.assets/shown.png)\n", &[], "").unwrap();
    assert_eq!(unused(&s), ["stray.png"]);
    // one that can't be read: nothing is offered
    crate::vfs::write(&file, "torn").unwrap();
    assert!(Store::unused_assets_at(v.0.to_path_buf(), vec![], s.kept_texts()).is_err());
    crate::vfs::remove_dir_all(crate::conflict_record::dir(&local_data_dir(), s.key())).unwrap();
}
