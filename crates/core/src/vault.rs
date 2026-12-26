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

    /// How the daily notes' paths say their day.
    pub fn days(&self) -> DayFormat { DayFormat::new(&self.daily_folder, &self.daily_format) }
}

/// A calendar day; `2026-01-05` as text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day { pub year: i64, pub month: u32, pub day: u32 }

impl std::fmt::Display for Day { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day) } }

/// The daily notes' names, read backwards: the day a note's path says it is of. Moment.js's words for
/// a year, a month (its name in English) and a day of the month say it; its others are only skipped
/// over, so a format without those three (a week's note) has no days.
#[derive(Clone, Debug)]
pub struct DayFormat { folder: String, format: String, path: Option<(regex::Regex, Vec<char>)> }

impl PartialEq for DayFormat { fn eq(&self, o: &Self) -> bool { self.folder == o.folder && self.format == o.format } }

impl DayFormat {
    /// `folder` in the vault (empty: its top), `format` in Moment.js's words.
    pub fn new(folder: &str, format: &str) -> DayFormat {
        // Longest first; what each reads: a year, a month, a day (`y`, `m`, `d`; `n`: a month's name) or nothing.
        const WORDS: &[(&str, char, &str)] = &[("YYYY", 'y', r"\d{4}"), ("YY", 'y', r"\d{2}"), ("MMMM", 'n', r"\p{L}+"), ("MMM", 'n', r"\p{L}+\.?"), ("MM", 'm', r"\d{2}"), ("Mo", 'm', r"\d{1,2}(?:st|nd|rd|th)"), ("M", 'm', r"\d{1,2}"),
            ("DDDD", ' ', r"\d{3}"), ("DDD", ' ', r"\d{1,3}"), ("DD", 'd', r"\d{2}"), ("Do", 'd', r"\d{1,2}(?:st|nd|rd|th)"), ("D", 'd', r"\d{1,2}"), ("dddd", ' ', r"\p{L}+"), ("ddd", ' ', r"\p{L}+\.?"), ("dd", ' ', r"\p{L}+\.?"), ("d", ' ', r"\d"),
            ("GGGG", ' ', r"\d{4}"), ("gggg", ' ', r"\d{4}"), ("WW", ' ', r"\d{2}"), ("ww", ' ', r"\d{2}"), ("W", ' ', r"\d{1,2}"), ("w", ' ', r"\d{1,2}"), ("E", ' ', r"\d"), ("e", ' ', r"\d"), ("Q", ' ', r"\d"),
            ("HH", ' ', r"\d{2}"), ("H", ' ', r"\d{1,2}"), ("hh", ' ', r"\d{2}"), ("h", ' ', r"\d{1,2}"), ("mm", ' ', r"\d{2}"), ("m", ' ', r"\d{1,2}"), ("ss", ' ', r"\d{2}"), ("s", ' ', r"\d{1,2}"), ("A", ' ', "[AP]M"), ("a", ' ', "[ap]m")];
        let (mut re, mut parts) = (String::from("^"), vec![]);
        if !folder.is_empty() { re += &format!("{}/", regex::escape(folder)); }
        let mut rest = format.trim_matches('/');
        while let Some(c) = rest.chars().next() {
            if let Some((said, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) { re += &regex::escape(said); rest = after; continue }
            match WORDS.iter().find(|w| rest.starts_with(w.0)) {
                Some((w, part, is)) => {
                    if *part == ' ' { re += &format!("(?:{is})"); } else { re += &format!("({is})"); parts.push(*part); }
                    rest = &rest[w.len()..];
                }
                None => { re += &regex::escape(&rest[..c.len_utf8()]); rest = &rest[c.len_utf8()..]; }
            }
        }
        re += r"\.[mM][dD]$";
        let whole = parts.contains(&'y') && (parts.contains(&'m') || parts.contains(&'n')) && parts.contains(&'d');
        DayFormat { folder: folder.into(), format: format.into(), path: whole.then(|| regex::Regex::new(&re).ok()).flatten().map(|r| (r, parts)) }
    }

    /// The day the page at `path` (from the vault's top) is the daily note of; None for any other page.
    pub fn day_of(&self, path: &str) -> Option<Day> {
        let (re, parts) = self.path.as_ref()?;
        let c = re.captures(path)?;
        let (mut y, mut m, mut d) = (None, None, None);
        for (i, part) in parts.iter().enumerate() {
            let t = &c[i + 1];
            let digits = t.trim_end_matches(|c: char| !c.is_ascii_digit()).parse::<i64>().ok();
            let (of, n) = match part {
                'y' => (&mut y, digits.map(|n| if t.len() == 2 { 2000 + n } else { n })),
                'n' => {
                    let t = t.trim_end_matches('.').to_lowercase();
                    let names = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
                    (&mut m, names.iter().position(|n| *n == t || t.len() >= 3 && n[..3] == t).map(|i| i as i64 + 1))
                }
                'm' => (&mut m, digits),
                _ => (&mut d, digits),
            };
            // Said twice (`YYYY/YYYY-MM-DD`), the same both times.
            let n = n?;
            if of.is_some_and(|was| was != n) { return None }
            *of = Some(n);
        }
        let (year, month, day) = (y?, m? as u32, d? as u32);
        ((1..=12).contains(&month) && (1..=crate::time::days_in_month(year, month)).contains(&day)).then_some(Day { year, month, day })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_daily_notes_path_says_its_day() {
        let day = |folder: &str, format: &str, path: &str| DayFormat::new(folder, format).day_of(path).map(|d| d.to_string());
        let some = |s: &str| Some(s.to_string());
        assert_eq!(day("dailynotes", "YYYY-MM/YYYY-MM-DD", "dailynotes/2026-01/2026-01-05.md"), some("2026-01-05"));
        assert_eq!(day("", "YYYY-MM-DD", "2024-02-29.md"), some("2024-02-29"));
        assert_eq!(day("a.b", "[Day] D. MMMM YYYY, dddd", "a.b/Day 5. March 2026, Thursday.md"), some("2026-03-05"));
        assert_eq!(day("", "MMM Do YY", "Jan 21st 26.md"), some("2026-01-21"));
        for none in ["dailynotes/2026-02/2026-01-05.md", "dailynotes/2026-01/2026-01-05-LAPTOP.md", "dailynotes/2026-02/2026-02-30.md", "pages/2026-01/2026-01-05.md", "2026-01-05.md", "dailynotes/2026-01/2026-01-05.txt"] {
            assert_eq!(day("dailynotes", "YYYY-MM/YYYY-MM-DD", none), None, "{none}");
        }
        assert_eq!(day("", "GGGG-[W]WW", "2026-W02.md"), None, "a week's note is of no one day");
    }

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
