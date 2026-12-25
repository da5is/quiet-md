//! The conflict records a page's bars show (`editor::conflict_bar`), read for the window: the sync's, of
//! every top-level folder holding the page's file, and this computer's, from saves that merged a change made
//! outside (`Store::save_editor_since`); and a pick on a bar for one of the latter, applied here.

use crate::cloud::{Cloud, Keep};
use crate::shared_store::SharedStore;
use fdl_core::remote::cloud::conflict::{self, Conflict};
use gpui::App;
use std::path::{Path, PathBuf};

/// Every top-level folder holding `id`'s file, with its path there: the one it was opened from and
/// any it is inside of too (Quiet Notes holds Quiet Notes/Han Meimei, added on its own), whose
/// records name it by another path.
fn roots(store: &SharedStore, id: &str) -> Vec<(String, String)> {
    let Some(file) = store.file_path(id) else { return vec![] };
    // a 本机文件's records are its library's, by its own path
    let alone = store.local_path(id).and_then(|p| Some((store.with(Some(id), |s| Ok(s.key().to_string())).ok()?, p.to_string_lossy().into_owned())));
    alone.into_iter().chain(store.top_keys_dirs().into_iter().filter_map(|(k, dir)| file.strip_prefix(&dir).ok().map(|r| (k, r.to_string_lossy().replace('\\', "/"))))).collect()
}

/// How many records the folders holding `id`'s file have: the bars are read again when it moves.
pub fn count(store: &SharedStore, id: &str, cx: &App) -> usize {
    roots(store, id).iter().map(|(k, _)| Cloud::folder(k, cx).map_or(0, |f| f.conflicts)).sum()
}

/// `id`'s conflict records: the sync's (of every folder holding it with any, `count` of them) and this
/// computer's from saves that merged a change made outside.
pub fn records(store: &SharedStore, id: &str, count: usize) -> Vec<(PathBuf, Conflict)> {
    let mut records = vec![];
    for (key, rel) in roots(store, id) {
        if count > 0 { for r in Cloud::conflicts(&key, &rel) { if !records.iter().any(|(f, _)| *f == r.0) { records.push(r) } } }
        // A save that merged a change made outside keeps its records in this computer's data, synced or
        // not (`Store::save_editor_since`).
        for r in fdl_core::remote::cloud::conflict::load(&fdl_core::app_dirs::local_data_dir(), &key, &rel) {
            if !records.iter().any(|(f, _)| *f == r.0) { records.push(r) }
        }
    }
    records
}

/// A record of a save's merge with a change made outside (`Store::save_editor_since`), in this
/// computer's data rather than the sync's: the pick goes to the file here, the record goes, and
/// the page takes the file in as any outside change (`conflict::settle`). None: not one of those (the
/// sync's own). An error: nothing was changed, and the record is there still.
pub fn resolve_local(store: &SharedStore, record: &Path, keep: Keep) -> Option<anyhow::Result<conflict::Settled>> {
    use fdl_core::remote::cloud::conflict::Pick;
    if !record.starts_with(fdl_core::app_dirs::local_data_dir().join("roots")) { return None }
    // `<data>/roots/<key>/conflicts/<id>/<time>.json`
    let key = record.ancestors().nth(3).and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned())?;
    let dir = store.top_keys_dirs().into_iter().find(|(k, _)| *k == key).map(|(_, d)| d)?;
    let c = serde_json::from_slice::<Conflict>(&std::fs::read(record).ok()?).ok()?;
    // the sync's and Feishu's own records may sit in the same data: those go to their runtime
    if !c.outside { return None }
    let pick = match keep { Keep::Mine => Pick::Mine, Keep::Theirs => Pick::Theirs, Keep::Both => Pick::Both };
    Some(conflict::settle(&dir, record, pick).map_err(|e| { crate::logging::write(&format!("conflict: writing {}: {e}", c.path)); anyhow::Error::from(e) }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fdl_core::model::RichText;

    /// A vault's page edited inside another one (`editor::linked` saves so), against the same words changed by
    /// another program: its bar is there, and a pick takes the other text. A file that can't be read at the
    /// moment of the pick is left as it is, its record too.
    #[test]
    fn an_edit_in_places_conflict_has_a_bar_and_its_pick_is_careful() {
        let d = fdl_core::vfs::TestDir::new("quiet-bars").canonical();
        fdl_core::vfs::create_dir_all(d.join(".obsidian")).unwrap();
        let file = d.join("Note.md");
        fdl_core::vfs::write(&file, "one\n").unwrap();
        let mut tops = fdl_core::top_folders::TopFolders::transient();
        tops.add(&d).unwrap();
        let mut store = SharedStore::with_top_folders(tops);
        let id = store.list().iter().find(|e| e.meta.rel == "Note.md").unwrap().id.clone();
        let mut doc = store.load_for_edit(&id, false).unwrap();
        fdl_core::vfs::write(&file, "one, outside\n").unwrap();
        doc.blocks[0].text = RichText::plain("one, here");
        store.with(Some(&id), |s| s.save_editor(&id, &doc)).unwrap();
        let bars = crate::editor::conflict_bar::bars(&records(&store, &id, 0));
        assert_eq!((bars.len(), bars[0].theirs.as_str(), bars[0].outside), (1, "one, outside", true));
        // not text, not a file: read as an error
        fdl_core::vfs::rename(&file, d.join("aside")).unwrap();
        fdl_core::vfs::create_dir_all(&file).unwrap();
        assert!(resolve_local(&store, &bars[0].record, Keep::Theirs).unwrap().is_err() && file.is_dir() && bars[0].record.exists());
        fdl_core::vfs::remove_dir_all(&file).unwrap();
        fdl_core::vfs::rename(d.join("aside"), &file).unwrap();
        let done = resolve_local(&store, &bars[0].record, Keep::Theirs).unwrap().unwrap();
        assert!(!bars[0].record.exists() && done.written.as_deref() == Some(b"one, outside\n"));
        assert_eq!(fdl_core::vfs::read_to_string(done.copy.unwrap()).unwrap(), "one, here\n");
        assert_eq!(fdl_core::vfs::read_to_string(&file).unwrap(), "one, outside\n");
        assert!(!d.join(".quiet").exists());
        let _ = fdl_core::vfs::remove_dir_all(fdl_core::library_paths::quiet_dir(&d));
        let _ = fdl_core::vfs::remove_dir_all(bars[0].record.ancestors().nth(3).unwrap());
    }
}
