//! Linting a Markdown note as Obsidian's Linter does on a save (docs/design/obsidian-vault.md, 6.4), for the
//! lines asked for only. A pure function of the text: each rule is a function over the note's lines and the
//! blocks the reader makes of them (`Note`) that puts down what it would change (`Edits`).
//!
//! How a note is written may change, never what it says: the text before and after must read as the same blocks
//! and give the same routes (`sections`), or nothing is changed and `Linted::refused` says so. Front matter,
//! code, `%%` and HTML comments, equations, links, tags, block ids, task marks and indents are never touched.
//!
//! Heading levels are only reported (`Linted::jumps`); `fix_levels` is the fix, for a person to look at first.

use crate::model::{Block, BlockKind, Document};
use crate::paste::{BLANK, Lines, link_def, marks};
use crate::sections::Route;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

mod rules;
pub use rules::{Numbers, Rule, Rules, Settings, Style, Unread};

/// What to lint.
#[derive(Clone, Copy, Default)]
pub struct Ask<'a> {
    /// Only these lines (from 1, the last included), with the blank lines next to them. None: the whole note.
    pub lines: Option<&'a [(u32, u32)]>,
    /// Blank lines outside `lines` stay too: one section of a page, edited in a card, ends where its lines do.
    pub closed: bool,
    /// A new note's name (a daily note's date), for the heading it has none of (`Rule::FileNameHeading`).
    pub title: Option<&'a str>,
}

/// What a lint made of a note.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Linted {
    /// The note after it: as it was where nothing was to be changed, or it was refused.
    pub text: String,
    /// What changed, in the note's order.
    pub changes: Vec<Change>,
    /// Headings that go down more than one level at once.
    pub jumps: Vec<Jump>,
    /// Why what it came to was dropped.
    pub refused: Option<Refused>,
}

/// Lines `line..` of the note as it was (from 1) that were `old` and are `new` now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Change { pub line: u32, pub old: Vec<String>, pub new: Vec<String>, pub rules: Vec<Rule>, /** The last line gets its line break. */ pub ends: bool }

/// A heading of `level` under one it should be `to` under.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Jump { pub line: u32, pub level: u8, pub to: u8, pub text: String }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Refused { /** It would read as other blocks. */ Reads, /** Its links would send other sections, or send them elsewhere. */ Routes }

/// `text` linted by `rules`.
pub fn lint(text: &str, rules: &Rules, ask: Ask) -> Linted {
    let same = |jumps| Linted { text: text.to_string(), jumps, ..Default::default() };
    // An empty note stays empty, whatever is asked.
    let Some(note) = Note::of(text) else { return same(vec![]) };
    let jumps = if rules.has(Rule::HeaderIncrement) { note.jumps() } else { vec![] };
    let rules = rules.but(&note.off);
    let scope = note.scope(ask);
    let mut e = Edits::default();
    list_marks(&note, &rules, &scope, &mut e);
    words(&note, &rules, &scope, &mut e);
    gaps(&note, &rules, &scope, &mut e);
    trailing_spaces(&note, &rules, &scope, &mut e);
    let titled = ask.title.is_some_and(|t| rules.has(Rule::FileNameHeading) && title(&note, t, &mut e));
    let (out, changes) = e.made(&note);
    if changes.is_empty() { return same(jumps) }
    let out = format!("{}{out}", note.bom);
    match refused(&note, &out, titled) { Some(why) => Linted { refused: Some(why), ..same(jumps) }, None => Linted { text: out, changes, jumps, refused: None } }
}

/// `text` with no heading more than one level under the one it belongs to: only the levels `Linted::jumps` lists
/// change, each section holding what it held. For a person to ask for, never made by itself.
pub fn fix_levels(text: &str) -> Linted {
    let none = Linted { text: text.to_string(), ..Default::default() };
    let Some(note) = Note::of(text) else { return none };
    let jumps = note.jumps();
    let mut e = Edits::default();
    for j in &jumps {
        let l = note.lines[j.line as usize - 1];
        let at = l.len() - l.trim_start().len();
        e.write(j.line as usize - 1, format!("{}{}{}", &l[..at], "#".repeat(j.to.into()), &l[at + j.level as usize..]), Rule::HeaderIncrement);
    }
    let (out, changes) = e.made(&note);
    if changes.is_empty() { return none }
    let out = format!("{}{out}", note.bom);
    // The levels aside, the same links with the same sections.
    let bare = |r: &[Route]| r.iter().map(|r| (r.target.clone(), r.anchor.clone(), r.role.routes(), r.scope.text.clone(), r.scope.crumbs.clone(), r.at.clone(), r.lines)).collect::<Vec<_>>();
    if bare(&crate::sections::read(text)) != bare(&crate::sections::read(&out)) { return Linted { jumps, refused: Some(Refused::Routes), ..none } }
    Linted { text: out, changes, jumps, refused: None }
}

/// `changes` as a unified diff, `around` lines of `text` (the note as it was) round each.
pub fn unified(text: &str, changes: &[Change], around: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::new();
    let (mut i, mut shift) = (0, 0isize);
    while i < changes.len() {
        let end = |c: &Change| c.line as usize - 1 + c.old.len();
        let mut j = i;
        while j + 1 < changes.len() && changes[j + 1].line as usize - 1 <= end(&changes[j]) + 2 * around { j += 1; }
        let (from, to) = ((changes[i].line as usize - 1).saturating_sub(around), (end(&changes[j]) + around).min(lines.len()));
        let grown: isize = changes[i..=j].iter().map(|c| c.new.len() as isize - c.old.len() as isize).sum();
        let n = to - from;
        let start = |at: usize, n: usize| if n == 0 { at } else { at + 1 };
        let m = (n as isize + grown) as usize;
        out += &format!("@@ -{},{n} +{},{m} @@\n", start(from, n), start((from as isize + shift) as usize, m));
        let mut at = from;
        for c in &changes[i..=j] {
            for l in &lines[at..c.line as usize - 1] { out += &format!(" {l}\n"); }
            for l in &c.old { out += &format!("-{l}\n"); }
            if c.ends { out += "\\ No newline at end of file\n"; }
            for l in &c.new { out += &format!("+{l}\n"); }
            at = end(c);
        }
        for l in &lines[at..to] { out += &format!(" {l}\n"); }
        shift += grown;
        i = j + 1;
    }
    out
}

/// `blocks`, a page read from `was` and perhaps edited since in its words only, as it is once its file is `now`
/// (`lint` of it): the same blocks, but for the empty lines a lint takes away, the heading it adds and the levels `fix_levels` gives. None where the two texts differ in more.
pub fn follow(blocks: &[Block], was: &str, now: &str) -> Option<Vec<Block>> {
    follow_blocks(blocks, &crate::markdown::parse_file(was, "", None).blocks, &crate::markdown::parse_file(now, "", None).blocks)
}

/// `follow` of one part of a page: `a` is what it was read as, `b` what it is once linted.
pub(crate) fn follow_blocks(blocks: &[Block], a: &[Block], b: &[Block]) -> Option<Vec<Block>> {
    // How many empty lines come before each block that is none.
    let empties = |l: &[Block]| { let mut out = vec![0isize]; for b in l { if empty(b) { *out.last_mut().unwrap() += 1 } else { out.push(0) } } out };
    let (x, mut y, own) = (empties(a), empties(b), empties(blocks));
    let mut out = vec![];
    if y.len() == x.len() + 1 { out.push(b.iter().find(|b| !empty(b))?.clone()); y.remove(0); }
    if x.len() != y.len() || own.len() != x.len() { return None }
    let levels: Vec<Option<u8>> = b.iter().filter(|b| !empty(b)).skip(empties(b).len() - y.len()).map(|b| match b.kind { BlockKind::Heading { level, .. } => Some(level), _ => None }).collect();
    let mut k = 0;
    let mut gone = x[0] - y[0];
    for b in blocks {
        if empty(b) { if gone > 0 { gone -= 1; continue } } else { k += 1; gone = x[k] - y[k]; }
        let mut b = b.clone();
        if !empty(&b) && let (BlockKind::Heading { level, .. }, Some(to)) = (&mut b.kind, levels[k - 1]) { *level = to }
        out.push(b);
    }
    Some(out)
}

pub(crate) fn empty(b: &Block) -> bool { b.kind == BlockKind::Text && b.text.is_empty() && b.children.is_empty() }

// ---------------------------------------------------------------- the note

struct Note<'a> {
    bom: &'a str,
    /// Its lines, without their line breaks; `raw` with them.
    lines: Vec<&'a str>,
    raw: Vec<&'a str>,
    /// How many of them are front matter.
    front: usize,
    doc: Document,
    spans: Vec<Lines>,
    /// Lines whose text stays as it is.
    still: Vec<bool>,
    /// Lines going on from the one above (in code, a comment, an equation): no blank line is put before or taken away there.
    inner: Vec<bool>,
    /// Rules the note itself turns off (`disabled rules:` in its front matter).
    off: Vec<Rule>,
}

impl<'a> Note<'a> {
    /// None: nothing in it to lint.
    fn of(text: &'a str) -> Option<Note<'a>> {
        let body = text.trim_start_matches('\u{feff}');
        let bom = &text[..text.len() - body.len()];
        // (old Mac line breaks: not lines to every reader)
        if body.replace("\r\n", "").contains('\r') { return None }
        let (front, rest) = crate::markdown::front_matter(body);
        if rest.trim().is_empty() { return None }
        let raw: Vec<&str> = body.split_inclusive('\n').collect();
        let lines: Vec<&str> = raw.iter().map(|l| l.strip_suffix('\n').map_or(*l, |l| l.strip_suffix('\r').unwrap_or(l))).collect();
        let (doc, spans) = crate::markdown::parse_file_with_lines(body, "", None);
        if doc.blocks.len() != spans.len() { return None }
        let n = lines.len();
        let mut note = Note { bom, front: front.matches('\n').count(), off: rules::disabled_in(front), lines, raw, doc, spans, still: vec![false; n], inner: vec![false; n] };
        note.guard();
        Some(note)
    }

    fn hold(&mut self, from: usize, to: usize) {
        for i in from..to.min(self.lines.len()) { self.still[i] = true; if i > from { self.inner[i] = true } }
    }

    fn guard(&mut self) {
        self.hold(0, self.front);
        let mut code = vec![false; self.lines.len()];
        let mut held = vec![];
        each(&self.doc.blocks, &self.spans, &mut |b, s| match &b.kind {
            BlockKind::Code { raw, .. } => held.push((s.from, s.to, !raw)),
            // `$$` lines, one equation alone on a line
            BlockKind::Text if b.align == crate::model::Align::Center => held.push((s.from, s.to, true)),
            // Four spaces in, other readers take it for code.
            BlockKind::Text if b.text.text.starts_with("    ") || b.text.text.starts_with('\t') => held.push((s.from, s.from + 1, false)),
            _ => {}
        });
        for (a, b, c) in held { self.hold(a, b); if c { code[a..b.min(self.lines.len())].iter_mut().for_each(|c| *c = true); } }
        // Comments and equations over several lines, wherever they start; what is between two of the Linter's own marks.
        let count = |l: &str, what: &str| l.matches(what).count();
        let n = self.lines.len();
        let mut i = self.front;
        while i < n {
            let l = self.lines[i];
            if code[i] { i += 1; continue }
            if l.contains("%%") || l.contains("<!--") || l.contains("<%") || link_def(l).is_some() { self.hold(i, i + 1); }
            if l.contains("linter-disable") && (l.contains("<!--") || l.contains("%%")) {
                let to = (i + 1..n).find(|&k| self.lines[k].contains("linter-enable")).map_or(n, |k| k + 1);
                self.hold(i, to);
                i = to;
                continue;
            }
            let below = |far: bool, what: &str| (i + 1..n).take_while(|&k| far || !self.lines[k].trim().is_empty()).filter(|&k| !code[k]).find(|&k| self.lines[k].contains(what));
            let opens = |l: &str| { let t = l.trim_start_matches([' ', '\t', '>']); t.trim_start_matches(['-', '*', '+', ' ']).starts_with("%%") };
            let end = if count(l, "%%") % 2 == 1 { below(opens(l), "%%") } else { None }
                .or_else(|| l.rfind("<!--").filter(|&k| !l[k..].contains("-->")).and_then(|_| below(true, "-->")))
                .or_else(|| if count(l, "$$") % 2 == 1 { below(true, "$$") } else { None })
                // (a Templater command, over any number of lines: what is in it is a program)
                .or_else(|| l.rfind("<%").filter(|&k| !l[k..].contains("%>")).and_then(|_| (i + 1..n).find(|&k| self.lines[k].contains("%>"))));
            // (its last line is looked at again: another may open there)
            match end { Some(k) => { self.hold(i, k + 1); let l = self.lines[k]; i = if count(l, "%%") > 1 || count(l, "$$") > 1 || l.contains("<!--") || l.contains("<%") { k.max(i + 1) } else { k + 1 }; } None => i += 1 }
        }
    }

    fn blank(&self, i: usize) -> bool { self.lines[i].trim().is_empty() }

    fn scope(&self, ask: Ask) -> Scope {
        let mut may = vec![ask.lines.is_none(); self.lines.len()];
        for (a, b) in ask.lines.unwrap_or_default() { for i in (*a as usize).max(1)..=(*b as usize).min(self.lines.len()) { may[i - 1] = true; } }
        Scope { may, closed: ask.closed && ask.lines.is_some() }
    }

    /// The headings that go down more than one level, from what each is under.
    fn jumps(&self) -> Vec<Jump> {
        let mut out = vec![];
        // The headings open here: the level each has, and the one it should.
        let mut open: Vec<(u8, u8)> = vec![];
        for (b, s) in self.doc.blocks.iter().zip(&self.spans) {
            let BlockKind::Heading { level, .. } = b.kind else { continue };
            // (one in a comment is none)
            if self.still[s.from] && self.inner[s.from] { continue }
            while open.pop_if(|o| o.0 >= level).is_some() {}
            let to = open.last().map_or(level, |o| level.min(o.1 + 1));
            open.push((level, to));
            if to != level && !self.lines[s.from].contains('＃') { out.push(Jump { line: s.from as u32 + 1, level, to, text: b.text.plain_text() }); }
        }
        out
    }
}

/// Every block with its lines, those inside others too (a table's cells aside).
fn each<'b>(blocks: &'b [Block], spans: &'b [Lines], f: &mut dyn FnMut(&'b Block, &'b Lines)) {
    for (b, s) in blocks.iter().zip(spans) {
        f(b, s);
        if b.children.len() == s.kids.len() { each(&b.children, &s.kids, f); }
    }
}

/// Which lines may change.
struct Scope { may: Vec<bool>, closed: bool }

impl Scope {
    fn line(&self, note: &Note, i: usize) -> bool { self.may[i] && !note.still[i] }

    /// The blank lines between line `a` and line `b` (the note's end: its length), or one to put there.
    fn gap(&self, note: &Note, a: Option<usize>, b: usize) -> bool {
        let from = a.map_or(note.front, |a| a + 1);
        if (from..b).any(|i| note.inner[i]) || b < note.lines.len() && note.inner[b] { return false }
        let at = |i: usize| self.may.get(i).copied().unwrap_or(false);
        if self.closed { return if from < b { (from..b).all(at) } else if b == note.lines.len() { at(b - 1) } else { at(b) } }
        a.is_some_and(at) || at(b) || (from..b).any(at)
    }
}

/// What the rules would change: lines written anew, taken away, or put before another.
#[derive(Default)]
struct Edits { lines: BTreeMap<usize, (Option<String>, Vec<Rule>)>, before: BTreeMap<usize, Vec<(String, Rule)>>, /** The last line gets a line break. */ ends: bool }

impl Edits {
    fn text<'t>(&'t self, note: &Note<'t>, i: usize) -> &'t str { match self.lines.get(&i) { Some((Some(l), _)) => l, _ => note.lines[i] } }
    fn write(&mut self, i: usize, line: String, rule: Rule) { let e = self.lines.entry(i).or_default(); e.0 = Some(line); if !e.1.contains(&rule) { e.1.push(rule) } }
    fn drop(&mut self, i: usize, rule: Rule) { self.lines.insert(i, (None, vec![rule])); }

    fn made(self, note: &Note) -> (String, Vec<Change>) {
        let mut out = String::with_capacity(note.raw.iter().map(|l| l.len()).sum::<usize>() + 64);
        let mut changes: Vec<Change> = vec![];
        let eol = |i: usize| { let r: &str = note.raw[i]; let b = &r[note.lines[i].len()..]; if !b.is_empty() { b } else if note.raw[0].ends_with("\r\n") { "\r\n" } else { "\n" } };
        // Changes next to each other are one.
        let mut add = |i: usize, old: Option<&str>, new: Option<&str>, rules: &[Rule], ends: bool| {
            let at = i as u32 + 1;
            if !changes.last().is_some_and(|c: &Change| c.line + c.old.len() as u32 == at) { changes.push(Change { line: at, old: vec![], new: vec![], rules: vec![], ends: false }); }
            let c = changes.last_mut().unwrap();
            c.old.extend(old.map(str::to_string));
            c.new.extend(new.map(str::to_string));
            c.ends |= ends;
            for r in rules { if !c.rules.contains(r) { c.rules.push(*r) } }
        };
        for i in 0..note.lines.len() {
            for (l, r) in self.before.get(&i).into_iter().flatten() { out.push_str(l); out.push_str(eol(i.saturating_sub(1))); add(i, None, Some(l), &[*r], false); }
            let ends = self.ends && i + 1 == note.lines.len();
            match self.lines.get(&i) {
                Some((None, r)) => add(i, Some(note.lines[i]), None, r, false),
                Some((Some(l), r)) if l != note.lines[i] => {
                    let mut r = r.clone();
                    if ends { r.push(Rule::LineBreakAtDocumentEnd) }
                    out.push_str(l);
                    out.push_str(&note.raw[i][note.lines[i].len()..]);
                    add(i, Some(note.lines[i]), Some(l), &r, ends);
                }
                _ => { out.push_str(note.raw[i]); if ends { add(i, Some(note.lines[i]), Some(note.lines[i]), &[Rule::LineBreakAtDocumentEnd], true) } }
            }
            if ends { out.push_str(eol(i)); }
        }
        (out, changes)
    }
}

// ---------------------------------------------------------------- what a lint must not change

/// Whether `now` says something other than `note`; `titled`: it has a heading of its name more.
fn refused(note: &Note, now: &str, titled: bool) -> Option<Refused> {
    let mut then = crate::markdown::parse_file(now, "", None);
    // An empty line is one or none by the spacing of those around it (`markdown::file_blocks`): only the ones written as `&nbsp;` are the note's words.
    let blanks = |t: &mut dyn Iterator<Item = &str>| t.filter(|l| l.trim() == BLANK).count();
    if blanks(&mut note.lines.iter().copied()) != blanks(&mut now.lines()) { return Some(Refused::Reads) }
    then.blocks.retain(|b| !empty(b));
    if titled { if !matches!(then.blocks.first().map(|b| &b.kind), Some(BlockKind::Heading { level: 1, .. })) { return Some(Refused::Reads) } then.blocks.remove(0); }
    let was = Document { blocks: note.doc.blocks.iter().filter(|b| !empty(b)).cloned().collect(), props: note.doc.props.clone(), ..Default::default() };
    if was.props != then.props || was.blocks.len() != then.blocks.len() || !was.blocks.iter().zip(&then.blocks).all(|(a, b)| crate::model::same_but_ids(a, b)) { return Some(Refused::Reads) }
    (crate::sections::routes(&was) != crate::sections::routes(&then)).then_some(Refused::Routes)
}

// ---------------------------------------------------------------- the rules

/// `Rule::FileNameHeading`: whether `note`, which has no first-level heading, got `name` as one.
fn title(note: &Note, name: &str, e: &mut Edits) -> bool {
    let setext = |i: usize| i > 0 && !note.still[i] && !note.still[i - 1] && !note.blank(i - 1) && { let t = note.lines[i].trim(); !t.is_empty() && t.bytes().all(|c| c == b'=') };
    if note.lines.iter().any(|l| l.trim_start().starts_with("# ")) || (note.front..note.lines.len()).any(setext) { return false }
    let head = Block::new(BlockKind::Heading { level: 1, seq_auto: false }, crate::model::RichText::plain(name));
    let line = crate::markdown::write_file(&Document { blocks: vec![head], ..Default::default() }, "", None);
    let Some(at) = (note.front..note.lines.len()).find(|&i| !note.blank(i)) else { return false };
    let before = e.before.entry(at).or_default();
    before.splice(0..0, [(line.trim_end().to_string(), Rule::FileNameHeading), (String::new(), Rule::FileNameHeading)]);
    true
}

/// The blank lines: one round headings, fences, tables, quotes and rules, never two in a row, and the note's last line break.
fn gaps(note: &Note, rules: &Rules, scope: &Scope, e: &mut Edits) {
    let n = note.lines.len();
    // The top-level block starting on a line, and the one ending before it.
    let mut starts: HashMap<usize, &Block> = HashMap::new();
    let mut ends: HashMap<usize, &Block> = HashMap::new();
    for (b, s) in note.doc.blocks.iter().zip(&note.spans).filter(|(b, _)| !empty(b)) { starts.insert(s.from, b); ends.insert(s.to, b); }
    let words = |b: Option<&&Block>| b.is_some_and(|b| b.kind == BlockKind::Text);
    let mut last: Option<usize> = None;
    for i in note.front..=n {
        if i < n && note.blank(i) && !note.inner[i] { continue }
        let from = last.map_or(note.front, |a| a + 1);
        if scope.gap(note, last, i) {
            let blank = i - from;
            if i == n {
                if rules.has(Rule::LineBreakAtDocumentEnd) {
                    for k in from..n { e.drop(k, Rule::LineBreakAtDocumentEnd); }
                    if blank == 0 && !note.raw[n - 1].ends_with('\n') { e.ends = true; }
                } else if rules.has(Rule::ConsecutiveBlankLines) { for k in from + 1..n { e.drop(k, Rule::ConsecutiveBlankLines); } }
            } else if blank > 0 {
                let id = block_id(note.lines[i]);
                if rules.has(Rule::ConsecutiveBlankLines) && !id { for k in from + 1..i { e.drop(k, Rule::ConsecutiveBlankLines); } }
                if rules.has(Rule::TrailingSpaces) { for k in from..i { if !note.lines[k].is_empty() && !e.lines.contains_key(&k) { e.write(k, String::new(), Rule::TrailingSpaces); } } }
            } else if last.is_some() && !block_id(note.lines[i]) {
                let (a, b) = (ends.get(&i), starts.get(&i));
                let dashes = note.lines[i].trim_start().starts_with('-');
                let any = |f: &dyn Fn(&Block) -> bool| (a.is_some_and(|b| f(b)), b.is_some_and(|b| f(b)));
                let heading = any(&|b| matches!(b.kind, BlockKind::Heading { .. }));
                let quote = any(&|b| matches!(b.kind, BlockKind::Quote | BlockKind::Callout { .. }));
                let table = any(&|b| matches!(b.kind, BlockKind::Table(_)));
                let rule = any(&|b| b.kind == BlockKind::Divider);
                let code = any(&|b| matches!(b.kind, BlockKind::Code { raw: false, .. }));
                // Words over `---` are a heading to Obsidian, and a line right under a table one of its rows: a blank line would say otherwise.
                let setext = rule.1 && dashes && !a.is_some_and(|b| matches!(b.kind, BlockKind::Heading { .. } | BlockKind::Code { .. } | BlockKind::Table(_) | BlockKind::Divider));
                let row = table.0 && words(b) || quote.0 && words(b);
                // (the start of a block, or right under one: not inside)
                if (a.is_some() || b.is_some()) && !setext && !row {
                    let why = [(Rule::HeadingBlankLines, heading.1 || heading.0 && rules.under_headings), (Rule::EmptyLineAroundCodeFences, code.0 || code.1), (Rule::EmptyLineAroundTables, table.0 || table.1),
                        (Rule::EmptyLineAroundBlockquotes, quote.0 || quote.1), (Rule::EmptyLineAroundHorizontalRules, rule.0 || rule.1)];
                    if let Some((r, _)) = why.into_iter().find(|(r, on)| *on && rules.has(*r)) { e.before.entry(i).or_default().push((String::new(), r)); }
                }
            }
        }
        last = Some(i);
    }
}

/// A line that is only a block's id: where it stands says whose it is.
fn block_id(l: &str) -> bool { l.trim().strip_prefix('^').is_some_and(|r| !r.is_empty() && r.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')) }

/// Where `l`'s words start past the `>`s and indents before them.
fn lead(l: &str) -> usize {
    let mut n = 0;
    loop {
        let t = l[n..].trim_start_matches([' ', '\t']);
        n = l.len() - t.len();
        if !t.starts_with('>') { return n }
        n += 1;
    }
}

/// An item's mark on its line: where it is, how long, and whether words follow it.
fn mark_at(l: &str) -> Option<(usize, usize, bool)> {
    let at = lead(l);
    let t = &l[at..];
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    let n = if t.starts_with(['-', '*', '+']) { 1 } else if (1..=9).contains(&digits) && t[digits..].starts_with(['.', ')']) { digits + 1 } else { return None };
    (t.len() == n || t[n..].starts_with([' ', '\t'])).then(|| (at, n, !t[n..].trim().is_empty()))
}

/// Where the words a block's line says start: past its `>`s, indent, item mark, task box, `#`s or callout type.
fn words_at(l: &str, b: &Block) -> usize {
    let skip = |at: usize| l.len() - l[at..].trim_start_matches([' ', '\t']).len();
    let mut at = lead(l);
    match &b.kind {
        k if k.is_list() => {
            if let Some((a, n, _)) = mark_at(l) { at = skip(a + n); }
            if matches!(b.kind, BlockKind::Todo { .. }) && let Some(k) = l[at..].find(']') { at = skip(at + k + 1); }
        }
        BlockKind::Heading { .. } => at = skip(at + l[at..].len() - l[at..].trim_start_matches(['#', '＃']).len()),
        _ => if l[at..].starts_with("[!") && let Some(k) = l[at..].find(']') { at = skip(at + k + 1); },
    }
    at
}

/// A list's items one right after another, with nothing between: a mark or number may be told from the others'.
struct Run { items: Vec<Item>, numbered: bool, /** Set apart from the list next to it only by its marks: they stay. */ held: bool }
struct Item { line: usize, at: usize, n: usize, ch: char, num: u32, /** Lines of its own under it. */ under: bool, may: bool }

fn runs(note: &Note, scope: &Scope) -> Vec<Run> {
    fn walk(note: &Note, scope: &Scope, blocks: &[Block], spans: &[Lines], out: &mut Vec<Run>) {
        let mut prev: Option<(usize, bool)> = None;
        // (the run before is this one's neighbour among the same blocks)
        let mut beside = false;
        for (b, s) in blocks.iter().zip(spans) {
            if b.children.len() == s.kids.len() {
                let first = out.len();
                let mut inner = vec![];
                walk(note, scope, &b.children, &s.kids, &mut inner);
                // (put before the run this item is in, which stays the last)
                let at = if prev.is_some() && first > 0 { first - 1 } else { first };
                out.splice(at..at, inner);
            }
            let item = b.kind.is_list().then(|| mark_at(note.lines[s.from])).flatten();
            let Some((at, n, some)) = item else { prev = None; beside = false; continue };
            let l = note.lines[s.from];
            let numbered = matches!(b.kind, BlockKind::Ordered { .. });
            let mark = &l[at..at + n];
            let ch = mark.chars().last().unwrap();
            let numbered = numbered || mark.len() > 1;
            // An empty item starting a list: right under words, written `-`, it would be a heading's line.
            let bare = !some && prev.is_none();
            let item = Item { line: s.from, at, n, ch, num: mark[..n - 1].parse().unwrap_or(0), under: s.to > s.from + 1, may: scope.line(note, s.from) && !bare };
            let goes_on = prev.is_some_and(|(to, was)| to == s.from && was == numbered);
            if goes_on { out.last_mut().unwrap().items.push(item); }
            else {
                // Two lists that only their marks and a blank line tell apart are one to Obsidian with the same mark.
                let apart = prev.is_some() && beside && out.last().is_some_and(|r| r.numbered == numbered && r.items.last().is_some_and(|i| i.ch != item.ch));
                if apart { out.last_mut().unwrap().held = true; }
                out.push(Run { items: vec![item], numbered, held: apart });
            }
            prev = Some((s.to, numbered));
            beside = true;
        }
    }
    let mut out = vec![];
    walk(note, scope, &note.doc.blocks, &note.spans, &mut out);
    out
}

/// The one there is most of; `first` when as many are of it.
fn most(first: char, all: impl Iterator<Item = char>) -> char {
    let mut n: BTreeMap<char, usize> = BTreeMap::new();
    for c in all { *n.entry(c).or_default() += 1; }
    let top = n.values().max().copied().unwrap_or(0);
    if n.get(&first).copied().unwrap_or(0) == top { return first }
    n.into_iter().find(|(_, k)| *k == top).map_or(first, |(c, _)| c)
}

/// `Rule::UnorderedListStyle` and `Rule::OrderedListStyle`.
fn list_marks(note: &Note, rules: &Rules, scope: &Scope, e: &mut Edits) {
    let (bullets, numbers) = (rules.has(Rule::UnorderedListStyle), rules.has(Rule::OrderedListStyle));
    if !bullets && !numbers { return }
    let runs = runs(note, scope);
    let counts = |r: &Run| r.items.windows(2).all(|w| w[1].num == w[0].num + 1);
    let alike = |r: &Run| r.items.windows(2).all(|w| w[1].num == w[0].num);
    // Items that stay as they are say how the rest of their list is written: half a list in another mark is two lists.
    let kept_mark = |r: &Run| { let mut k = r.items.iter().filter(|i| !i.may).map(|i| i.ch); k.next().map(|c| k.all(|x| x == c).then_some(c)) };
    let kept_alike = |r: &Run| { let k: Vec<u32> = r.items.iter().filter(|i| !i.may).map(|i| i.num).collect(); (k.len() > 1).then(|| k.windows(2).all(|w| w[0] == w[1])) };
    // (numbered lists right under each other, told apart by their marks alone)
    let several = |r: &Run| r.numbered && r.items.windows(2).any(|w| w[0].ch != w[1].ch) && !counts(r);
    // What the note uses most, those lists as they will be.
    let own = |numbered: bool| runs.iter().filter(move |r| r.numbered == numbered).flat_map(|r| { let to = kept_mark(r).flatten().filter(|_| !r.held && !several(r)); r.items.iter().filter(|i| !note.still[i.line]).map(move |i| to.unwrap_or(i.ch)) });
    let bullet = match rules.bullet { Style::Own(d) => most(d, own(false)), Style::Is(c) => c };
    let end = match rules.end { Style::Own(d) => most(d, own(true)), Style::Is(c) => c };
    let lazy = match rules.numbers {
        Numbers::Own => {
            let long = || runs.iter().filter(|r| r.numbered && r.items.len() > 1);
            long().filter(|r| kept_alike(r).unwrap_or_else(|| alike(r))).count() > long().filter(|r| kept_alike(r).map_or_else(|| counts(r), |a| !a)).count()
        }
        Numbers::Alike => true,
        _ => false,
    };
    for r in &runs {
        let (on, rule, style) = if r.numbered { (numbers, Rule::OrderedListStyle, end) } else { (bullets, Rule::UnorderedListStyle, bullet) };
        if !on { continue }
        if several(r) { continue }
        let style = if r.held { None } else { kept_mark(r).unwrap_or(Some(style)) };
        let lazy = kept_alike(r).filter(|_| rules.numbers == Numbers::Own).unwrap_or(lazy);
        let mut num = r.items[0].num;
        let mut count = r.numbered && rules.numbers != Numbers::AsWritten && !r.held;
        for (k, i) in r.items.iter().enumerate() {
            if k > 0 && count { num = if lazy { num } else { num + 1 }; }
            if !i.may { if count { num = i.num; } continue }
            let l = note.lines[i.line];
            // One more digit moves the words, and what is set in under them would be under them no more.
            if count && i.under && num.to_string().len() != i.n - 1 { count = false; }
            let digits = if !r.numbered { String::new() } else if count && num != i.num { num.to_string() } else { l[i.at..i.at + i.n - 1].to_string() };
            let mark = format!("{digits}{}", style.unwrap_or(i.ch));
            if mark == l[i.at..i.at + i.n] { continue }
            let new = format!("{}{mark}{}", &l[..i.at], &l[i.at + i.n..]);
            // (`* ---` as `- ---` is a rule)
            if mark_at(&new).is_some() && reads_alike(&l[i.at..], &new[i.at..]) { e.write(i.line, new, rule); }
        }
    }
}

/// Whether two lines read as the same block (a number aside: it is the list's).
fn reads_alike(a: &str, b: &str) -> bool {
    let read = |l: &str| { let mut d = crate::markdown::parse_file(l, "", None).blocks; for b in &mut d { if let BlockKind::Ordered { seq } = &mut b.kind { *seq = None; } } d };
    let (a, b) = (read(a), read(b));
    a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| crate::model::same_but_ids(x, y))
}

/// The parts of a note's lines that are words, which a rule may look into: (line, from, to).
fn word_parts(note: &Note) -> Vec<(usize, usize, usize)> {
    let mut parts: Vec<(usize, usize, usize)> = vec![];
    each(&note.doc.blocks, &note.spans, &mut |b, s| {
        let i = s.from;
        match &b.kind {
            // Each row but the dashes, a cell at a time.
            BlockKind::Table(_) => for i in (s.from..s.to).filter(|&i| i != s.from + 1) {
                let l = note.lines[i];
                let mut from = lead(l);
                let bars = l.char_indices().filter(|&(k, c)| c == '|' && l[..k].bytes().rev().take_while(|&c| c == b'\\').count() % 2 == 0).map(|(k, _)| k);
                for k in bars.chain([l.len()]) { if k > from { parts.push((i, from, k)); } from = k + 1; }
            },
            k if k.has_text() && !b.text.is_empty() && i < note.lines.len() => parts.push((i, words_at(note.lines[i], b), note.lines[i].len())),
            _ => {}
        }
    });
    parts.retain(|&(i, a, b)| !note.still[i] && a <= b);
    // (a callout's title is read with its first line, and a line is looked at once)
    parts.sort();
    parts.dedup();
    parts
}

/// Each part of `text`'s lines that is words and no code, comment, equation or front matter: its line (from 0,
/// after any byte order mark), the whole line, and where in it. Links and code among the words are in it.
pub(crate) fn prose(text: &str, mut f: impl FnMut(usize, &str, std::ops::Range<usize>)) {
    let Some(note) = Note::of(text) else { return };
    for (i, a, b) in word_parts(&note) { f(i, note.lines[i], a..b); }
}

/// `Rule::EmphasisStyle`, `Rule::StrongStyle` and `Rule::NoBareUrls`.
fn words(note: &Note, rules: &Rules, scope: &Scope, e: &mut Edits) {
    let (em, strong, urls) = (rules.has(Rule::EmphasisStyle), rules.has(Rule::StrongStyle), rules.has(Rule::NoBareUrls));
    if !em && !strong && !urls { return }
    let parts = word_parts(note);
    let found: Vec<marks::Places> = parts.iter().map(|&(i, a, b)| marks::marks(&note.lines[i][a..b])).collect();
    let all = |n: usize| found.iter().flat_map(|f| &f.emphasis).filter(move |m| m.n == n || m.n == 3).map(|m| m.ch as char);
    let style = |s: Style, n: usize| match s { Style::Own(d) => most(d, all(n)), Style::Is(c) => c };
    let (one, two) = (style(rules.emphasis, 1), style(rules.strong, 2));
    // (a number written longer moved the words after it; each line's last part goes first, so the ones before stay where they are)
    let moved: HashMap<usize, isize> = e.lines.iter().filter_map(|(&i, (l, _))| Some((i, l.as_ref()?.len() as isize - note.lines[i].len() as isize))).collect();
    for (&(i, a, b), f) in parts.iter().zip(&found).rev() {
        if !scope.line(note, i) { continue }
        let mut l = e.text(note, i).to_string();
        let by = moved.get(&i).copied().unwrap_or(0);
        let (a, b) = ((a as isize + by) as usize, (b as isize + by) as usize);
        let was = l[a..b].to_string();
        let mut t = was.clone();
        let math = { let mut d = t.match_indices('$').map(|(k, _)| k); d.next().map(|x| (x, d.next_back().unwrap_or(x))) };
        let mut did = vec![];
        for m in &f.emphasis {
            let want = match m.n { 1 if em => one, 2 if strong => two, 3 if em && strong && one == two => one, _ => continue };
            if m.ch as char == want || math.is_some_and(|(x, y)| m.open < y && m.close > x) { continue }
            let (open, inner, close) = (m.open, &t[m.open + m.n..m.close], m.close + m.n);
            let (before, after) = (t[..open].chars().next_back(), t[close..].chars().next());
            // A tag's or a block id's own characters.
            let word = t[..open].rfind(char::is_whitespace).map_or(0, |k| k + 1);
            let tagged = |at: usize| t[at..].starts_with(['#', '^']) && at < open;
            let set_off = |c: Option<char>| c.is_none_or(|c| c.is_whitespace() || c.is_ascii_punctuation() && !matches!(c, '_' | '*'));
            if inner.contains(want) || tagged(word) || before == Some(want) || after == Some(want) || want == '_' && !(set_off(before) && set_off(after)) { continue }
            let mut new = t.clone();
            let marks = want.to_string().repeat(m.n);
            new.replace_range(m.open..m.open + m.n, &marks);
            new.replace_range(m.close..m.close + m.n, &marks);
            if says_same(&t, &new) { t = new; did.push(if m.n == 1 { Rule::EmphasisStyle } else { Rule::StrongStyle }); }
        }
        if urls && !f.html { for u in f.addresses.iter().rev().filter(|u| !u.angle) {
            let url = t[u.at.clone()].to_string();
            let (before, rest) = (t[..u.at.start].chars().next_back(), &t[u.at.end..]);
            let after = rest.chars().next();
            // Where it ends must be plain to every reader: brackets of its own, or letters right after it, are not.
            let end = |r: &str| r.chars().next().is_none_or(char::is_whitespace);
            let closed = match before {
                None => true,
                Some(c) if c.is_whitespace() => true,
                Some('(') => after == Some(')'),
                Some(c @ ('*' | '_')) => after == Some(c),
                _ => false,
            } && (end(rest) || end(rest.trim_start_matches(['.', ',', ';', ':', '!', '?'])) || matches!(before, Some('(' | '*' | '_')));
            if !url.to_ascii_lowercase().starts_with("http") || !closed || url.contains(['(', ')', '\\', '|']) || math.is_some_and(|(x, y)| u.at.start < y && u.at.end > x) { continue }
            let new = format!("{}<{url}>{}", &t[..u.at.start], &t[u.at.end..]);
            if says_same(&t, &new) { t = new; did.push(Rule::NoBareUrls); }
        } }
        if t != was { l.replace_range(a..b, &t); for r in did { e.write(i, l.clone(), r); } }
    }
}

/// Whether two ways of writing a line's words are the same words.
fn says_same(a: &str, b: &str) -> bool {
    let words = |s: &str| crate::markdown::parse_file(&format!("- {s}\n"), "", None).blocks;
    let (a, b) = (words(a), words(b));
    a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| crate::model::same_but_ids(x, y))
}

/// `Rule::TrailingSpaces`, of lines with words (`gaps` has the others).
fn trailing_spaces(note: &Note, rules: &Rules, scope: &Scope, e: &mut Edits) {
    if !rules.has(Rule::TrailingSpaces) { return }
    for i in (note.front..note.lines.len()).filter(|&i| scope.line(note, i) && !note.blank(i)) {
        let l = e.text(note, i);
        let words = l.trim_end_matches([' ', '\t']);
        if words.len() == l.len() { continue }
        // A mark alone says it is one by the space after it, and a `\` at a line's end is a break.
        let t = &words[lead(words)..];
        let marks = t.trim_start_matches(['-', '*', '+', '#']);
        let digits = t.trim_start_matches(|c: char| c.is_ascii_digit());
        let bare = marks.is_empty() && !t.is_empty() || digits.len() < t.len() && matches!(digits, "." | ")") || mark_at(words).is_some_and(|(a, n, _)| { let b = words[a + n..].trim(); b.len() <= 4 && b.starts_with('[') && b.ends_with(']') });
        if bare || words.ends_with('\\') { continue }
        let end = &l[words.len()..];
        let new = if rules.two_spaces && end.len() > 1 && end.bytes().all(|c| c == b' ') && i + 1 < note.lines.len() && !note.blank(i + 1) && !e.before.contains_key(&(i + 1)) { format!("{words}  ") } else { words.to_string() };
        if new != l { e.write(i, new, Rule::TrailingSpaces); }
    }
}

#[cfg(test)]
mod tests;
