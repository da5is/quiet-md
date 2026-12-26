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
