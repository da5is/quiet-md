//! What an Obsidian vault's own settings say (docs/design/obsidian-vault.md, 6.1): where its daily
//! notes, new notes and attachments go and how it links. Read from `.obsidian/app.json` and
//! `daily-notes.json`, never written there; a setting that is missing, or of another shape than
//! Obsidian writes, and a file that doesn't read, are Obsidian's defaults.

use crate::markdown::{Attach, obsidian_setting, obsidian_setting_in};
use std::path::{Path, PathBuf};

/// What a vault opens with (`openBehavior`, 设置 › Default file to open).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum OpenWith { #[default] LastFiles, NewNote, DailyNote, /// This note, by its path in the vault.
    Note(String) }

/// Where a new note goes (`newFileLocation`).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum NewNotes { #[default] Top, BesideCurrent, /// A folder, by its path in the vault.
    Folder(String) }

/// How a link names its file (`newLinkFormat`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LinkPath { #[default] Shortest, Relative, Absolute }

/// The settings of the vault at `root`, as they are now.
pub struct VaultProfile {
    /// The folder holding `.obsidian/`.
    pub root: PathBuf,
    /// The daily notes' folder, as a path in the vault; empty: its top.
    pub daily_folder: String,
    /// Their names, in Moment.js's terms (`YYYY-MM/YYYY-MM-DD`: folders too), without `.md`.
    pub daily_format: String,
    pub new_notes: NewNotes,
    pub links: LinkPath,
    /// Links are `[[…]]`; false: `[…](…)`.
    pub wiki_links: bool,
    /// Links follow a renamed file without asking (`alwaysUpdateLinks`; Obsidian asks by default).
    pub always_update_links: bool,
    pub open_with: OpenWith,
    attach: Attach,
}

/// A folder setting as a path in the vault: no `/` at either end, `/` alone its top. None for one leading out of it.
fn folder(v: Option<serde_json::Value>) -> Option<String> {
    let v = v?;
    let f = v.as_str()?.trim().trim_matches('/');
    (!f.split(['/', '\\']).any(|p| p == "..") && !crate::paths::is_absolute_anywhere(f)).then(|| f.to_string())
}

impl VaultProfile {
    /// The profile of the vault `dir` (a folder, or a page's) is in: the nearest folder holding `.obsidian/`.
    pub fn find(dir: &Path) -> Option<VaultProfile> { crate::library_paths::vault_of(dir).map(|v| Self::of(&v)) }

    pub fn of(vault: &Path) -> VaultProfile {
        let set = |k: &str| obsidian_setting(vault, k);
        let text = |k: &str| set(k).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let daily = |k: &str| obsidian_setting_in(vault, "daily-notes.json", k);
        let attach = Attach::of(vault);
        VaultProfile {
            root: vault.to_path_buf(),
            daily_folder: folder(daily("folder")).unwrap_or_default(),
            daily_format: daily("format").and_then(|v| v.as_str().map(|f| f.trim().to_string())).filter(|f| !f.is_empty()).unwrap_or_else(|| "YYYY-MM-DD".into()),
            new_notes: match text("newFileLocation").as_str() {
                "current" => NewNotes::BesideCurrent,
                "folder" => folder(set("newFileFolderPath")).filter(|f| !f.is_empty()).map_or(NewNotes::Top, NewNotes::Folder),
                _ => NewNotes::Top,
            },
            links: match attach.format.as_str() { "relative" => LinkPath::Relative, "absolute" => LinkPath::Absolute, _ => LinkPath::Shortest },
            wiki_links: attach.wiki,
            always_update_links: set("alwaysUpdateLinks").and_then(|v| v.as_bool()).unwrap_or(false),
            open_with: match text("openBehavior").as_str() {
                "daily" => OpenWith::DailyNote,
                "new" => OpenWith::NewNote,
                f => match f.strip_prefix("file:") { Some(p) if !p.is_empty() => OpenWith::Note(p.to_string()), _ => OpenWith::LastFiles },
            },
            attach,
        }
    }

    /// Where a page in folder `dir` puts a new attachment.
    pub fn attachments(&self, dir: &Path) -> PathBuf { self.attach.folder(dir) }

    /// The folder a note made while a page in `current` is open goes in.
    pub fn new_note_dir(&self, current: &Path) -> PathBuf {
        match &self.new_notes { NewNotes::Top => self.root.clone(), NewNotes::BesideCurrent => current.to_path_buf(), NewNotes::Folder(f) => crate::paths::resolve(f, &self.root) }
    }

    /// The daily notes' folder on disk.
    pub fn daily_dir(&self) -> PathBuf { crate::paths::resolve(&self.daily_folder, &self.root) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_broken_settings_are_obsidians_defaults() {
        let d = crate::vfs::TestDir::new("fdl-vault-profile");
        assert!(VaultProfile::find(&d).is_none());
        let note = d.join("a/b");
        std::fs::create_dir_all(&note).unwrap();
        std::fs::create_dir_all(d.join(".obsidian")).unwrap();
        let defaults = || {
            let p = VaultProfile::find(&note).unwrap();
            assert_eq!(p.root, d.to_path_buf());
            assert_eq!((p.daily_folder.as_str(), p.daily_format.as_str(), &p.new_notes, p.links), ("", "YYYY-MM-DD", &NewNotes::Top, LinkPath::Shortest));
            assert!(p.wiki_links && !p.always_update_links && p.open_with == OpenWith::LastFiles);
            assert_eq!((p.attachments(&note), p.new_note_dir(&note), p.daily_dir()), (d.to_path_buf(), d.to_path_buf(), d.to_path_buf()));
        };
        defaults();
        for (app, daily) in [("{ half", "[]"), ("null", "\"x\""), (r#"{"newFileLocation":3,"newLinkFormat":{},"alwaysUpdateLinks":"yes","openBehavior":false,"attachmentFolderPath":null}"#, r#"{"folder":1,"format":""}"#),
            (r#"{"newFileLocation":"folder","newFileFolderPath":"../outside"}"#, r#"{"folder":"../../x"}"#)] {
            std::fs::write(d.join(".obsidian/app.json"), app).unwrap();
            std::fs::write(d.join(".obsidian/daily-notes.json"), daily).unwrap();
            defaults();
        }
        std::fs::write(d.join(".obsidian/app.json"), r#"{"newFileLocation":"current","newLinkFormat":"relative","useMarkdownLinks":true,"openBehavior":"file:pages/Home.md","attachmentFolderPath":"./files"}"#).unwrap();
        let p = VaultProfile::of(&d);
        assert_eq!((p.new_note_dir(&note), p.attachments(&note), p.links, p.wiki_links), (note.clone(), note.join("files"), LinkPath::Relative, false));
        assert_eq!(p.open_with, OpenWith::Note("pages/Home.md".into()));
    }
}
