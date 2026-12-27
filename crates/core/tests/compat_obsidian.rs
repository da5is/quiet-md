//! Obsidian compatibility (docs/compat/obsidian.md): a synthetic vault
//! (`fixtures/compat/obsidian/vault`) opened in place through `Store`, in a
//! temporary copy. Opening and saving what did not change leaves every byte
//! as it was; an edit to every block leaves the file as `expected/` says
//! (each difference there is listed in the matrix). `FDL_BLESS=1` rewrites `expected/`.

use fdl_core::model::*;
use fdl_core::store::Store;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/compat/obsidian");

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() { copy(&src, &dst) } else { std::fs::copy(&src, &dst).unwrap(); }
    }
}

/// Every file under `dir`, by path relative to it.
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            if p.is_dir() { walk(root, &p, out) } else { out.insert(rel, std::fs::read(&p).unwrap()); }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn vault(name: &str) -> fdl_core::vfs::TestDir {
    let dir = fdl_core::vfs::TestDir::new(&format!("fdl-compat-obsidian-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    copy(&Path::new(FIXTURE).join("vault"), &dir);
    dir
}

/// The Markdown pages the store lists, with their files.
fn pages(s: &mut Store) -> Vec<(String, PathBuf)> {
    let mut out: Vec<_> = s.list().into_iter().filter_map(|e| s.file_path(&e.id).filter(|p| p.extension().is_some_and(|x| x == "md")).map(|p| (e.id, p))).collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

#[test]
fn opening_and_saving_unchanged_pages_changes_no_byte() {
    let dir = vault("untouched");
    let before = files(&dir);
    let mut s = Store::open_at(dir.to_path_buf()).unwrap();
    let pages = pages(&mut s);
    assert_eq!(pages.len(), 9, "{pages:?}");
    for (id, _) in &pages {
        let doc = s.load_for_edit(id, false).unwrap();
        s.save(id, &doc).unwrap();
    }
    drop(s);
    let after = files(&dir);
    assert_eq!(before.keys().collect::<Vec<_>>(), after.keys().collect::<Vec<_>>());
    for (k, v) in &before { assert!(after[k] == *v, "{k} changed:\n{}", String::from_utf8_lossy(&after[k])); }
    // Quiet adds nothing to the vault, its own folder included.
    let mut top: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with('.')).collect();
    top.sort();
    assert_eq!(top, [".obsidian"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Words typed at the end of every block that has any, as the editor types
/// them (with the marks there).
fn type_everywhere(bs: &mut [Block]) {
    for b in bs {
        type_everywhere(&mut b.children);
        if let BlockKind::Table(t) = &mut b.kind { for c in t.rows.iter_mut().flatten() { type_everywhere(&mut c.blocks); } }
        // A display equation is a block of its own in the editor: nothing is typed beside it.
        if !b.kind.has_text() || b.text.is_empty() || b.text.text.chars().count() == 1 && b.text.runs.iter().any(|r| r.marks.inline.is_some()) { continue }
        // Typed after a link, code or an equation, the words are not part of it.
        let m = b.text.spans().last().map(|(_, m)| Marks { link: None, code: false, inline: None, ..m.clone() }).unwrap_or_default();
        b.text.push(" Z", m);
    }
}

#[test]
fn an_edit_to_every_block_changes_only_what_the_matrix_lists() {
    let dir = vault("edited");
    let before = files(&dir);
    let mut s = Store::open_at(dir.to_path_buf()).unwrap();
    for (id, _) in pages(&mut s) {
        let mut doc = s.load_for_edit(&id, false).unwrap();
        type_everywhere(&mut doc.blocks);
        s.save(&id, &doc).unwrap();
    }
    drop(s);
    let after = files(&dir);
    let expected = Path::new(FIXTURE).join("expected");
    let bless = std::env::var_os("FDL_BLESS").is_some();
    for (k, v) in &after {
        // Not a page: as it was.
        if !k.ends_with(".md") { assert!(before.get(k) == Some(v), "{k} changed"); continue }
        let want = expected.join(k);
        if bless { std::fs::create_dir_all(want.parent().unwrap()).unwrap(); std::fs::write(&want, v).unwrap(); continue }
        let want = std::fs::read(&want).unwrap_or_else(|_| panic!("no expected/{k}: run with FDL_BLESS=1"));
        assert!(*v == want, "{k}:\n{}", String::from_utf8_lossy(v));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// One block after another typed in, each alone, in both fixture vaults: only that block's own lines differ
/// from the file as it was (a table's: its row), the lines beside it with no blank one put between.
#[test]
fn an_edit_to_each_block_changes_its_own_lines_only() {
    fn count(bs: &[Block]) -> usize { bs.iter().map(|b| 1 + count(&b.children)).sum() }
    fn nth<'a>(bs: &'a mut [Block], n: &mut usize) -> Option<&'a mut Block> {
        for b in bs { if *n == 0 { return Some(b) } *n -= 1; if let Some(f) = nth(&mut b.children, n) { return Some(f) } }
        None
    }
    let mut tried = 0;
    for (name, from) in [("compat", Path::new(FIXTURE).join("vault")), ("routing", Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vault-routing"))] {
        let dir = fdl_core::vfs::TestDir::new(&format!("fdl-compat-each-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        copy(&from, &dir);
        let mut s = Store::open_at(dir.to_path_buf()).unwrap();
        for (id, path) in pages(&mut s) {
            let was = std::fs::read_to_string(&path).unwrap();
            let mut doc = s.load_for_edit(&id, false).unwrap();
            for i in 0..count(&doc.blocks) {
                let mut edited = doc.clone();
                let b = nth(&mut edited.blocks, &mut i.clone()).unwrap();
                let before = b.clone();
                let mut own = std::mem::take(&mut b.children);
                if let BlockKind::Table(t) = &mut b.kind { type_everywhere(&mut t.rows[0][0].blocks) } else { type_everywhere(std::slice::from_mut(b)); }
                b.children.append(&mut own);
                if *b == before { continue }
                s.save(&id, &edited).unwrap();
                let now = std::fs::read_to_string(&path).unwrap();
                let (a, z): (Vec<&str>, Vec<&str>) = (was.split_inclusive('\n').collect(), now.split_inclusive('\n').collect());
                let head = a.iter().zip(&z).take_while(|(x, y)| x == y).count();
                let tail = a[head..].iter().rev().zip(z[head..].iter().rev()).take_while(|(x, y)| x == y).count();
                assert!(a.len() == z.len() && a.len() - tail - head <= 1, "{} block {i} {:?}:\n-{}\n+{}", path.display(), before.text.text, a[head..a.len() - tail].concat(), z[head..z.len() - tail].concat());
                tried += 1;
                std::fs::write(&path, &was).unwrap();
                s.forget_loaded(&id);
                doc = s.load_for_edit(&id, false).unwrap();
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert!(tried > 150, "{tried}");
}
