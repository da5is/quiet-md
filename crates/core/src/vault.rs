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
    /// A note's name shows above its text (`showInlineTitle`, on unless turned off).
    pub inline_title: bool,
    /// Obsidian's own Outline and Properties panels are on (`core-plugins.json`; both unless turned off there).
    pub outline: bool,
    pub properties: bool,
    attach: Attach,
}

/// Whether the core plugin `id` of the vault is on: said as `{"outline": false}`, by older versions as the list of those that are.
fn core_plugin(vault: &Path, id: &str) -> bool {
    let read = crate::vfs::read(vault.join(crate::library_paths::OBSIDIAN).join("core-plugins.json")).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    match read {
        Some(serde_json::Value::Object(o)) => o.get(id).and_then(|v| v.as_bool()).unwrap_or(true),
        Some(serde_json::Value::Array(l)) if !l.is_empty() => l.iter().any(|v| v.as_str() == Some(id)),
        _ => true,
    }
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
            inline_title: set("showInlineTitle").and_then(|v| v.as_bool()).unwrap_or(true),
            outline: core_plugin(vault, "outline"),
            properties: core_plugin(vault, "properties"),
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

    /// Where the daily note of `day` is or would be; None when its format says no day (a week's
    /// note), or no name Windows takes, too.
    pub fn daily_path(&self, day: Day) -> Option<PathBuf> { self.days().path_of(day).map(|p| crate::paths::resolve(&p, &self.root)) }

    /// How the daily notes' paths say their day.
    pub fn days(&self) -> DayFormat { DayFormat::new(&self.daily_folder, &self.daily_format) }
}

/// A calendar day; `2026-01-05` as text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day { pub year: i64, pub month: u32, pub day: u32 }

impl std::fmt::Display for Day { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day) } }

impl Day {
    /// The day it is at `secs` (unix time) on this computer's clock: one ends at local midnight.
    pub fn at(secs: u64) -> Day { Day::seen_from(secs, crate::time::offset_now()) }
    fn seen_from(secs: u64, offset: i64) -> Day { let (year, month, day, ..) = crate::time::civil_at(secs, offset); Day { year, month, day } }
    /// `days_from_civil`, back.
    fn from_count(days: i64) -> Day { let (year, month, day) = crate::time::from_days(days); Day { year, month, day } }
    pub fn today() -> Day { Day::at(crate::time::now()) }
}

/// `name` as one part of a file's path: whether Windows takes it, as OneDrive takes it to one.
pub fn takes_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']) && !name.chars().any(char::is_control)
        && !name.ends_with(['.', ' ']) && !name.starts_with(' ') && !crate::library_paths::device_name(name) && name.encode_utf16().count() <= 240 && name.len() <= 250
}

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

    /// The daily note of `day`, by its path from the vault's top: what `day_of` reads back. Moment.js's
    /// words as it writes them in English. None when the format doesn't say one day of its own (a
    /// week's note, one that asks for the hour), or says a name no file may have.
    pub fn path_of(&self, day: Day) -> Option<String> {
        const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
        const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
        const WORDS: [&str; 37] = ["YYYY", "YY", "MMMM", "MMM", "MM", "Mo", "M", "DDDD", "DDDo", "DDD", "DD", "Do", "D", "dddd", "ddd", "dd", "do", "d", "GGGG", "GG", "gggg", "gg", "WW", "Wo", "W", "ww", "wo", "w", "E", "e", "Qo", "Q", "HH", "H", "hh", "h", "m"];
        let (y, m, d) = (day.year, day.month, day.day);
        let th = |n: i64| format!("{n}{}", match (n % 100, n % 10) { (11..=13, _) => "th", (_, 1) => "st", (_, 2) => "nd", (_, 3) => "rd", _ => "th" });
        let count = crate::time::days_from_civil(y, m, d);
        let of_year = count - crate::time::days_from_civil(y, 1, 1) + 1;
        // (Sunday first; 1970-01-01 was a Thursday)
        let week = (count + 4).rem_euclid(7);
        // A week is of the year its Thursday is in (ISO, Monday first), or its Saturday (as English counts, Sunday first).
        let week_of = |last: i64, first: i64| { let end = Day::from_count(count - (week - first).rem_euclid(7) + last); (end.year, (crate::time::days_from_civil(end.year, end.month, end.day) - crate::time::days_from_civil(end.year, 1, 1)) / 7 + 1) };
        let (iso, en) = (week_of(3, 1), week_of(6, 0));
        let mut out = String::new();
        let mut rest = self.format.trim_matches('/');
        while let Some(c) = rest.chars().next() {
            if let Some((said, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) { out += said; rest = after; continue }
            if let Some(after) = rest.strip_prefix('\\').and_then(|r| Some(&r[r.chars().next()?.len_utf8()..])) { out += &rest[1..rest.len() - after.len()]; rest = after; continue }
            let Some(w) = WORDS.iter().find(|w| rest.starts_with(**w)) else { out.push(c); rest = &rest[c.len_utf8()..]; continue };
            out += &match *w {
                "YYYY" => format!("{y:04}"), "YY" => format!("{:02}", y.rem_euclid(100)),
                "MMMM" => MONTHS[m as usize - 1].into(), "MMM" => MONTHS[m as usize - 1][..3].into(), "MM" => format!("{m:02}"), "Mo" => th(m.into()), "M" => m.to_string(),
                "DDDD" => format!("{of_year:03}"), "DDDo" => th(of_year), "DDD" => of_year.to_string(), "DD" => format!("{d:02}"), "Do" => th(d.into()), "D" => d.to_string(),
                "dddd" => DAYS[week as usize].into(), "ddd" => DAYS[week as usize][..3].into(), "dd" => DAYS[week as usize][..2].into(), "do" => th(week), "d" | "e" => week.to_string(),
                "GGGG" => format!("{:04}", iso.0), "GG" => format!("{:02}", iso.0.rem_euclid(100)), "WW" => format!("{:02}", iso.1), "Wo" => th(iso.1), "W" => iso.1.to_string(),
                "gggg" => format!("{:04}", en.0), "gg" => format!("{:02}", en.0.rem_euclid(100)), "ww" => format!("{:02}", en.1), "wo" => th(en.1), "w" => en.1.to_string(),
                "E" => if week == 0 { 7 } else { week }.to_string(), "Qo" => th(m.div_ceil(3).into()), "Q" => m.div_ceil(3).to_string(),
                _ => return None,
            };
            rest = &rest[w.len()..];
        }
        let path = if self.folder.is_empty() { format!("{out}.md") } else { format!("{}/{out}.md", self.folder) };
        (path.split('/').all(takes_name) && self.day_of(&path) == Some(day)).then_some(path)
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

    /// Obsidian's Outline and Properties panels, as either form of `core-plugins.json` says; both on when it says nothing.
    #[test]
    fn core_plugins_turned_off() {
        let d = crate::vfs::TestDir::new("quiet-core-plugins");
        std::fs::create_dir_all(d.join(".obsidian")).unwrap();
        let of = |t: Option<&str>| { if let Some(t) = t { std::fs::write(d.join(".obsidian/core-plugins.json"), t).unwrap(); } let v = VaultProfile::of(&d); (v.outline, v.properties) };
        assert_eq!(of(None), (true, true));
        assert_eq!(of(Some(r#"{"outline": false, "graph": true}"#)), (false, true));
        assert_eq!(of(Some(r#"["graph", "properties"]"#)), (false, true));
        assert_eq!(of(Some("not json")), (true, true));
    }

    #[test]
    fn a_day_says_its_daily_notes_path() {
        let day = |s: &str| { let v: Vec<i64> = s.split('-').map(|p| p.parse().unwrap()).collect(); Day { year: v[0], month: v[1] as u32, day: v[2] as u32 } };
        let path = |folder: &str, format: &str, d: &str| DayFormat::new(folder, format).path_of(day(d));
        for (folder, format, d, want) in [
            ("dailynotes", "YYYY-MM/YYYY-MM-DD", "2026-01-05", "dailynotes/2026-01/2026-01-05.md"),
            ("dailynotes", "YYYY-MM/YYYY-MM-DD", "2026-12-31", "dailynotes/2026-12/2026-12-31.md"),
            ("", "YYYY-MM-DD", "2024-02-29", "2024-02-29.md"),
            ("a b", "[Day] D. MMMM YYYY, dddd", "2026-03-05", "a b/Day 5. March 2026, Thursday.md"),
            ("", "ddd MMM Do YY", "2026-01-21", "Wed Jan 21st 26.md"),
            ("", "M-D-YYYY dd", "2026-11-03", "11-3-2026 Tu.md"),
            ("", "YYYY/[Q]Q/MM-DD", "2026-08-09", "2026/Q3/08-09.md"),
            // the year and week around a new year: ISO's, and as English counts them
            ("", "GGGG-[W]WW/YYYY-MM-DD", "2027-01-01", "2026-W53/2027-01-01.md"),
            ("", "gggg-[w]w/YYYY-MM-DD E", "2025-12-28", "2026-w1/2025-12-28 7.md"),
            ("", "YYYY DDDD MM-DD", "2024-12-31", "2024 366 12-31.md"),
        ] { assert_eq!(path(folder, format, d).as_deref(), Some(want), "{format}"); }
        for (f, d) in [("GGGG-[W]WW", "2026-01-05"), ("YYYY-MM-DD HH", "2026-01-05"), ("YYYY:MM:DD", "2026-01-05"), ("[CON]/YYYY-MM-DD", "2026-01-05"), ("../YYYY-MM-DD", "2026-01-05"), ("[x]", "2026-01-05")] { assert_eq!(path("", f, d), None, "{f}"); }
        // every day of a few years, there and back
        for f in ["YYYY-MM/YYYY-MM-DD", "D MMMM YYYY dddd", "gggg-ww GGGG-WW YYYY-M-D"] {
            let of = DayFormat::new("d", f);
            for n in 19_700..21_600 { let d = Day::from_count(n); assert_eq!(of.path_of(d).and_then(|p| of.day_of(&p)), Some(d), "{f}"); }
        }
    }

    #[test]
    fn a_day_ends_at_local_midnight() {
        let at = |h, m| crate::time::local_to_unix(2026, 1, 31, h, m) as u64;
        assert_eq!((Day::at(at(0, 0)).to_string(), Day::at(at(23, 59)).to_string(), Day::at(at(23, 59) + 60).to_string()), ("2026-01-31".into(), "2026-01-31".into(), "2026-02-01".into()));
        // the same moment where it is still the day before, and where it is the next one already
        let noon = 1_767_614_400; // 2026-01-05T12:00:00Z
        assert_eq!([-13, 0, 13].map(|h| Day::seen_from(noon, h * 3600).to_string()), ["2026-01-04", "2026-01-05", "2026-01-06"]);
    }

    #[test]
    fn names_windows_takes() {
        for n in ["Alpha", "v1.2", "a, b & c", "COM", "名字", ".x"] { assert!(takes_name(n), "{n}"); }
        for n in ["", "a:b", "a?", "a/b", "a\\b", "CON", "nul.md", "a.", "a ", " a", "a\tb", &"x".repeat(251)] { assert!(!takes_name(n), "{n}"); }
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
