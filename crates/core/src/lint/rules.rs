//! The rules, by the names Obsidian's Linter gives them, and which a vault has on: as its own settings say
//! (`.obsidian/plugins/obsidian-linter/data.json`, only ever read), or `Rules::default` where it has none.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rule {
    /// A new note with words and no first-level heading gets its name as one.
    FileNameHeading,
    /// Headings go down one level at a time: only reported.
    HeaderIncrement,
    HeadingBlankLines,
    EmptyLineAroundCodeFences,
    EmptyLineAroundTables,
    EmptyLineAroundBlockquotes,
    EmptyLineAroundHorizontalRules,
    ConsecutiveBlankLines,
    UnorderedListStyle,
    OrderedListStyle,
    EmphasisStyle,
    StrongStyle,
    NoBareUrls,
    TrailingSpaces,
    LineBreakAtDocumentEnd,
}

impl Rule {
    pub const ALL: [Rule; 15] = [Rule::FileNameHeading, Rule::HeaderIncrement, Rule::HeadingBlankLines, Rule::EmptyLineAroundCodeFences, Rule::EmptyLineAroundTables, Rule::EmptyLineAroundBlockquotes, Rule::EmptyLineAroundHorizontalRules,
        Rule::ConsecutiveBlankLines, Rule::UnorderedListStyle, Rule::OrderedListStyle, Rule::EmphasisStyle, Rule::StrongStyle, Rule::NoBareUrls, Rule::TrailingSpaces, Rule::LineBreakAtDocumentEnd];

    /// Its name in the Linter's settings.
    pub fn id(self) -> &'static str {
        match self {
            Rule::FileNameHeading => "file-name-heading", Rule::HeaderIncrement => "header-increment", Rule::HeadingBlankLines => "heading-blank-lines",
            Rule::EmptyLineAroundCodeFences => "empty-line-around-code-fences", Rule::EmptyLineAroundTables => "empty-line-around-tables",
            Rule::EmptyLineAroundBlockquotes => "empty-line-around-blockquotes", Rule::EmptyLineAroundHorizontalRules => "empty-line-around-horizontal-rules",
            Rule::ConsecutiveBlankLines => "consecutive-blank-lines", Rule::UnorderedListStyle => "unordered-list-style", Rule::OrderedListStyle => "ordered-list-style",
            Rule::EmphasisStyle => "emphasis-style", Rule::StrongStyle => "strong-style", Rule::NoBareUrls => "no-bare-urls", Rule::TrailingSpaces => "trailing-spaces",
            Rule::LineBreakAtDocumentEnd => "line-break-at-document-end",
        }
    }
    pub fn named(id: &str) -> Option<Rule> { Rule::ALL.into_iter().find(|r| r.id() == id) }
}

/// Which of the ways to write a thing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style { /** The one the note uses most; this where two are used alike. */ Own(char), Is(char) }

/// A numbered list's numbers. The first is always as it is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Numbers { /** Counting, or all alike, as most of the note's lists do. */ Own, Counting, Alike, AsWritten }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rules {
    pub(super) on: Vec<Rule>,
    pub bullet: Style,
    pub end: Style,
    pub numbers: Numbers,
    pub emphasis: Style,
    pub strong: Style,
    /// A blank line under a heading too, not only over it.
    pub under_headings: bool,
    /// Two spaces at a line's end, more words under it, are a line break and stay.
    pub two_spaces: bool,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules { on: Rule::ALL.to_vec(), bullet: Style::Own('-'), end: Style::Own('.'), numbers: Numbers::Own, emphasis: Style::Own('*'), strong: Style::Own('*'), under_headings: true, two_spaces: false }
    }
}

impl Rules {
    pub fn has(&self, r: Rule) -> bool { self.on.contains(&r) }
    /// Those on, in `Rule::ALL`'s order.
    pub fn on(&self) -> Vec<Rule> { Rule::ALL.into_iter().filter(|r| self.has(*r)).collect() }
    pub fn only(on: &[Rule]) -> Rules { Rules { on: on.to_vec(), ..Default::default() } }
    pub fn but(&self, off: &[Rule]) -> Rules { Rules { on: self.on.iter().copied().filter(|r| !off.contains(r)).collect(), ..self.clone() } }

    /// From the Linter's `data.json`, of any version: a rule it doesn't list is off, one not known here passed over. None: no settings of its.
    pub fn read(json: &str) -> Option<Rules> {
        let v: Value = serde_json::from_str(json.trim_start_matches('\u{feff}')).ok()?;
        let all = v.get("ruleConfigs")?.as_object()?;
        // (older versions wrote names, `Trailing spaces` and `Enabled`, for what are ids now)
        let id = |s: &str| s.trim().to_lowercase().replace(' ', "-");
        let of = |r: &str| all.iter().find(|(k, _)| id(k) == r).and_then(|(_, v)| v.as_object());
        let get = |r: &str, names: &[&str]| of(r)?.iter().find(|(k, _)| names.contains(&id(k).as_str())).map(|(_, v)| v.clone());
        let on = |r: &str, names: &[&str], or: bool| get(r, names).and_then(|v| v.as_bool()).unwrap_or(or);
        let word = |r: &str, name: &str| get(r, &[name]).and_then(|v| v.as_str().map(str::to_lowercase)).unwrap_or_default();
        let mark = |r: &str| match word(r, "style").as_str() { "asterisk" => Style::Is('*'), "underscore" => Style::Is('_'), _ => Style::Own('*') };
        Some(Rules {
            on: Rule::ALL.into_iter().filter(|r| on(r.id(), &["enabled"], false)).collect(),
            bullet: match word("unordered-list-style", "list-style").as_str() { "-" => Style::Is('-'), "*" => Style::Is('*'), "+" => Style::Is('+'), _ => Style::Own('-') },
            end: match word("ordered-list-style", "list-end-style").as_str() { "." => Style::Is('.'), ")" => Style::Is(')'), _ => Style::Own('.') },
            numbers: match word("ordered-list-style", "number-style").as_str() { "ascending" => Numbers::Counting, "lazy" => Numbers::Alike, "preserve" => Numbers::AsWritten, _ => Numbers::Own },
            emphasis: mark("emphasis-style"),
            strong: mark("strong-style"),
            under_headings: on("heading-blank-lines", &["bottom"], true),
            two_spaces: on("trailing-spaces", &["two-space-line-break", "twp-space-line-break", "two-space-linebreak"], false),
        })
    }
}

/// What the vault at `root` says of linting: its Linter's settings, or that it has none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub rules: Rules,
    /// The folders its Linter leaves alone, as paths in it.
    pub left_out: Vec<String>,
    /// They are the vault's own. If not, it has no Linter, or one never set up: nobody has said there that notes are to be linted, and these are Quiet's rules.
    pub own: bool,
}

/// The vault has settings of a Linter that can't be read (cut short by a sync, empty, locked): which rules it has on, and which folders it leaves
/// alone, is not known, so nothing is to be linted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unread;
impl std::fmt::Display for Unread { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("the settings of the vault's Linter (.obsidian/plugins/obsidian-linter/data.json) can't be read") } }
impl std::error::Error for Unread {}

/// `file` of the vault's settings; None where there is none.
fn setting(root: &Path, file: &str) -> Result<Option<String>, Unread> {
    match crate::vfs::read_to_string(root.join(".obsidian").join(file)) { Ok(t) => Ok(Some(t)), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None), Err(_) => Err(Unread) }
}

impl Settings {
    pub fn of(root: &Path) -> Result<Settings, Unread> {
        let mut s = match setting(root, "plugins/obsidian-linter/data.json")? { Some(t) => Self::read(&t).ok_or(Unread)?, None => Settings { rules: Rules::default(), left_out: vec![], own: false } };
        // A vault that shows lines run together unless one ends so keeps its breaks, and one that can't be asked.
        let strict = setting(root, "app.json").map(|t| t.map_or(Ok(false), |t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).map(|v| v.get("strictLineBreaks").and_then(|v| v.as_bool()).unwrap_or(false))));
        s.rules.two_spaces |= !matches!(strict, Ok(Ok(false)));
        Ok(s)
    }

    /// From the Linter's `data.json`. None: not all of it is there, or it is none of its.
    fn read(json: &str) -> Option<Settings> {
        let v: Value = serde_json::from_str(json.trim_start_matches('\u{feff}')).ok()?;
        let left_out = match v.get("foldersToIgnore") { None | Some(Value::Null) => vec![], Some(f) => f.as_array()?.iter().filter_map(|f| f.as_str()).map(|f| f.trim_matches('/').to_string()).filter(|f| !f.is_empty()).collect() };
        Some(Settings { rules: Rules::read(json)?, left_out, own: true })
    }
}

/// The rules a note's front matter turns off for it, as the Linter reads it: `disabled rules: [a, b]`, one a line, or `all`.
pub(super) fn disabled_in(front: &str) -> Vec<Rule> {
    let mut lines = front.lines().skip_while(|l| !l.starts_with("disabled rules:"));
    let Some(first) = lines.next() else { return vec![] };
    let rest = lines.take_while(|l| l.trim_start().starts_with('-') && !l.starts_with("---")).map(|l| l.trim().trim_start_matches('-'));
    let names: Vec<String> = first["disabled rules:".len()..].split(',').chain(rest).map(|n| n.trim().trim_matches(['[', ']', '"', '\'', ' ']).to_lowercase()).collect();
    Rule::ALL.into_iter().filter(|r| names.iter().any(|n| n == "all" || n == r.id())).collect()
}
