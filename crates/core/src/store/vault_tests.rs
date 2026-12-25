//! A store on an Obsidian vault: Quiet's own files kept apart from it (docs/design/obsidian-vault.md, F2).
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
    fn drop(&mut self) { if let Some(d) = crate::library_paths::apart(&self.0) { crate::vfs::settle(&self.0); let _ = crate::vfs::remove_dir_all(d); } }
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
