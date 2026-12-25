//! An Obsidian vault opened in place (docs/design/obsidian-vault.md): a made-up one
//! (`fixtures/vault-routing`), copied to a temporary folder for each test.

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
