//! Linting a vault's page (`crate::lint`; docs/design/obsidian-vault.md, 6.4): which of its lines were edited here since
//! it was opened or last linted, and a save that writes its lines as another text spells them.
//!
//! A lint changes how a page's file is written, which the editor's page mostly doesn't hold (`_a_` or `*a*`, a blank
//! line). So the editor tells what text to write its page as (`respell`), and the next save goes by that text's lines instead of the
//! file's: the linted one after a lint, the one before when that is undone.

use super::*;
use crate::vault::VaultProfile;
use crate::lint::{Ask, Linted, Rule, Rules, Settings, Unread};
use crate::model::Block;
use crate::sections::{Part, filed::Filed};
use std::collections::BTreeSet;

/// A file as `Lints::made` has it: the same whichever separators its path was put together with.
fn by_file(path: &Path) -> String { path.components().collect::<PathBuf>().to_string_lossy().into_owned() }

#[derive(Default)]
pub(super) struct Lints {
    /// Lines (from 1) of a page's file, as last read or saved here, that saves here changed.
    edited: std::cell::RefCell<HashMap<String, BTreeSet<u32>>>,
    /// The text whose lines the page's next save writes.
    spelled: std::cell::RefCell<HashMap<String, std::sync::Arc<str>>>,
    /// Notes made here since the library was opened, by id or by file: `file-name-heading` is for them only.
    made: std::cell::RefCell<HashSet<String>>,
}

/// A lint to run on another thread.
pub struct LintJob { text: String, rules: Rules, lines: Option<Vec<(u32, u32)>>, title: Option<String>, section: Option<Section> }

/// A section or list item linted in its card: where it is in the page, so many blocks at its end not shown there, and the lines of those that are.
struct Section { filed: Filed, hidden: usize, lines: (u32, u32) }

/// A section as linted: its blocks, and its lines before and after.
pub struct LintedSection { pub blocks: Vec<Block>, pub was: String, pub now: String }

impl LintJob {
    /// The page's file as it was asked for.
    pub fn text(&self) -> &str { &self.text }
    pub fn rules(&self) -> &Rules { &self.rules }
    pub fn run(&self) -> Linted { crate::lint::lint(&self.text, &self.rules, Ask { lines: self.lines.as_deref(), closed: self.section.is_some(), title: self.title.as_deref() }) }
    /// `linted` for the card it was asked by, which shows `blocks`. None: more would change than the section, or it is not told where.
    pub fn section(&self, linted: &Linted, blocks: &[Block]) -> Option<LintedSection> {
        let s = self.section.as_ref()?;
        let cut = |t: &str, lines: u32| t.split_inclusive('\n').take(lines as usize).map(str::len).sum::<usize>();
        let (from, to) = (cut(&self.text, s.lines.0 - 1), cut(&self.text, s.lines.1));
        let (head, tail) = (&self.text[..from], &self.text[to..]);
        if linted.text.len() < head.len() + tail.len() || !linted.text.starts_with(head) || !linted.text.ends_with(tail) { return None }
        let (a, b) = (crate::markdown::parse_file(&self.text, "", None), crate::markdown::parse_file(&linted.text, "", None));
        let p = s.filed.place(&a).ok()?;
        let blocks = if s.filed.key.part == Part::Item {
            // (only empty lines between the blocks at the page's top go with a lint: an item is what it was)
            blocks.to_vec()
        } else {
            // The same blocks but for the empty ones: so many of the others come before it, and are in it.
            let solid = |bs: &[Block]| bs.iter().filter(|b| !crate::lint::empty(b)).count();
            let nth = |n: usize| b.blocks.iter().enumerate().filter(|(_, b)| !crate::lint::empty(b)).nth(n).map_or(b.blocks.len(), |x| x.0);
            let (before, within) = (solid(&a.blocks[..p.from as usize]), solid(p.blocks(&a)?));
            let (from, to) = (nth(before - 1) + 1, nth(before + within));
            let shown = |bs: &[Block]| bs[..bs.len().saturating_sub(s.hidden)].to_vec();
            crate::lint::follow_blocks(blocks, &shown(p.blocks(&a)?), &shown(b.blocks.get(from..to)?))?
        };
        Some(LintedSection { blocks, was: self.text[from..to].to_string(), now: linted.text[from..linted.text.len() - tail.len()].to_string() })
    }
    /// The lines of the page the section has.
    pub fn section_lines(&self) -> Option<(u32, u32)> { self.section.as_ref().map(|s| s.lines) }
}

impl Store {
    /// What the vault page `id` is in says of linting it; None for a page of no vault, or in a folder the vault's Linter leaves alone. Err: that
    /// can't be read, and no page of it is to be linted.
    pub fn lint_settings(&self, id: &str) -> std::result::Result<Option<Settings>, Unread> {
        if !self.in_vault(id) || self.is_read_only_file(id) { return Ok(None) }
        let path = self.path(id);
        let Some((root, rel)) = path.parent().and_then(crate::library_paths::vault_of).and_then(|r| { let rel = path.strip_prefix(&r).ok()?.to_string_lossy().replace('\\', "/"); Some((r, rel)) }) else { return Ok(None) };
        let s = Settings::of(&root)?;
        Ok(if s.left_out.iter().any(|f| rel.starts_with(&format!("{f}/"))) { None } else { Some(s) })
    }

    fn lint_rules(&self, id: &str) -> Option<Rules> { self.lint_settings(id).ok().flatten().map(|s| s.rules) }

    /// A lint of page `id` as its file was last read or saved here, but for the rules `off`: `whole`, or of the lines edited here.
    /// None where there is nothing to lint by (`lint_settings`) or in.
    pub fn lint_job(&mut self, id: &str, whole: bool, off: &[Rule]) -> Option<LintJob> {
        let rules = self.lint_rules(id)?.but(off);
        let text = match self.loaded.borrow().get(id) { Some(t) => t.clone(), None => self.read_doc_text(id).ok()? };
        let lines = if whole { None } else {
            let edited = self.lints.edited.borrow();
            let mut runs: Vec<(u32, u32)> = vec![];
            for &l in edited.get(id)? { match runs.last_mut() { Some(r) if r.1 + 1 == l => r.1 = l, _ => runs.push((l, l)) } }
            if runs.is_empty() { return None }
            Some(runs)
        };
        let title = if rules.has(Rule::FileNameHeading) { self.new_name(id) } else { None };
        Some(LintJob { text, rules, lines, title, section: None })
    }

    /// `lint_job` of the lines edited here in one section or list item of page `id`, `hidden` of its last blocks not shown where it is edited
    /// (`Core::scope_filed`, `scope_hidden`): nothing outside it is changed, nor what is not seen.
    pub fn lint_section(&self, id: &str, filed: &Filed, hidden: usize, off: &[Rule]) -> Option<LintJob> {
        let rules = self.lint_rules(id)?.but(off);
        let text = self.loaded.borrow().get(id)?.clone();
        let (doc, item) = (crate::markdown::parse_file(&text, "", None), filed.key.part == Part::Item);
        let p = filed.place(&doc).ok()?;
        let mut parts = vec![(&p.up[..], p.from..p.to, !item)];
        // (an item's are among its children)
        let up: Vec<u32> = p.up.iter().copied().chain([p.from]).collect();
        let kids = p.blocks(&doc)?.first().map_or(0, |b| b.children.len()) as u32;
        if hidden > 0 { if item { parts.push((&up, kids.checked_sub(hidden as u32)?..kids, false)); } else { parts[0].1.end = p.to.checked_sub(hidden as u32).filter(|t| *t >= p.from)?; } }
        let at = crate::markdown::lines_of_all(&text, &doc, &parts)?;
        let (from, to) = (at[0].0, at.get(1).map_or(at[0].1, |h| h.0 - 1));
        let all: Vec<&str> = text.lines().collect();
        let blank = |l: u32| l >= from && l <= to && all.get(l as usize - 1).is_some_and(|l| l.trim().is_empty());
        // The lines edited, with the blank ones next to them that are the section's too.
        let mut may: BTreeSet<u32> = self.lints.edited.borrow().get(id)?.range(from..=to.max(from)).copied().filter(|l| *l <= to).collect();
        for l in may.clone() {
            let (mut a, mut b) = (l - 1, l + 1);
            while blank(a) { may.insert(a); a -= 1; }
            while blank(b) { may.insert(b); b += 1; }
        }
        if may.is_empty() { return None }
        let lines = Some(may.into_iter().map(|l| (l, l)).collect());
        Some(LintJob { text, rules, lines, title: None, section: Some(Section { filed: filed.clone(), hidden, lines: (from, to) }) })
    }

    /// Page `id`, as last read or saved here, is `text`.
    pub fn reads_as_text(&self, id: &str, text: &str) -> bool { self.loaded.borrow().get(id).is_some_and(|t| t == text) }

    /// `linted` of these lines of page `id` only.
    pub fn linted_in(&self, id: &str, lines: (u32, u32)) { if let Some(e) = self.lints.edited.borrow_mut().get_mut(id) { e.retain(|l| *l < lines.0 || *l > lines.1); } }

    /// The heading a note made here just now would get: its name, a daily note's day. None for any other, and for a
    /// topic: a page in the folder new notes go in, or that something is sent to.
    fn new_name(&mut self, id: &str) -> Option<String> {
        let path = self.path(id);
        if !{ let m = self.lints.made.borrow(); m.contains(id) || m.contains(&by_file(&path)) } { return None }
        let v = VaultProfile::find(path.parent()?)?;
        let rel = path.strip_prefix(&v.root).ok()?.to_string_lossy().replace('\\', "/");
        if let Some(day) = v.days().day_of(&rel) { return Some(day.to_string()) }
        if matches!(v.new_notes, crate::vault::NewNotes::Folder(_)) && path.starts_with(v.new_note_dir(&v.root)) { return None }
        if self.topic(id).is_some_and(|t| !t.topic.routed.is_empty()) { return None }
        Some(self.markdown_title(id)).filter(|t| !t.trim().is_empty() && !t.starts_with(crate::model::untitled()))
    }

    /// The next save of page `id` writes its blocks as `text` spells them, not as its file does.
    pub fn respell(&self, id: &str, text: &str) { self.lints.spelled.borrow_mut().insert(id.to_string(), text.into()); }
    pub(super) fn spelled(&self, id: &str) -> Option<std::sync::Arc<str>> { self.lints.spelled.borrow().get(id).cloned() }
    pub(super) fn spelled_out(&self, id: &str) { self.lints.spelled.borrow_mut().remove(id); }

    /// Page `id` was linted: what is edited from now on is what the next lint is of.
    pub fn linted(&self, id: &str) { self.lints.edited.borrow_mut().remove(id); }

    pub(super) fn made_here_at(&self, path: &Path) { self.made_here(&by_file(path)); }
    pub(super) fn made_here(&self, what: &str) { self.lints.made.borrow_mut().insert(what.to_string()); }

    pub(super) fn lints_forget(&self, id: &str) { self.linted(id); self.spelled_out(id); }

    /// `set_loaded` of what a save of page `id` wrote; `own`: what was typed in it, not only another spelling.
    pub(super) fn set_saved(&self, id: &str, text: String, own: bool) {
        self.follow_edits(id, &text, own);
        self.loaded.borrow_mut().remove(id);
        self.set_loaded(id, text);
    }

    /// Page `id`'s file, which held what was last loaded, now holds `now`: written by a save of what was typed here (`own`), or by someone else.
    pub(super) fn follow_edits(&self, id: &str, now: &str, own: bool) {
        let loaded = self.loaded.borrow();
        let Some(was) = loaded.get(id).filter(|w| *w != now) else { return };
        let mut all = self.lints.edited.borrow_mut();
        if !own && !all.contains_key(id) || !self.in_vault(id) { return }
        let (lines, map) = changed_lines(was, now);
        let before = all.remove(id).unwrap_or_default();
        let mut after: BTreeSet<u32> = before.iter().filter_map(|l| map(*l)).collect();
        if own { after.extend(lines); }
        all.insert(id.to_string(), after);
    }
}

/// The lines of `now` that `was` has not (from 1), and where a line of `was` is in `now`.
fn changed_lines(was: &str, now: &str) -> (Vec<u32>, impl Fn(u32) -> Option<u32>) {
    let count = |t: &str| t.bytes().filter(|b| *b == b'\n').count();
    let same = was.bytes().zip(now.bytes()).take_while(|(a, b)| a == b).count();
    let from = was.as_bytes()[..same].iter().rposition(|b| *b == b'\n').map_or(0, |k| k + 1);
    let tail = was.as_bytes()[from..].iter().rev().zip(now.as_bytes()[from..].iter().rev()).take_while(|(a, b)| a == b).count();
    // (what is the same after starts at a line's start)
    let tail = was.as_bytes()[was.len() - tail..].iter().position(|b| *b == b'\n').map_or(0, |k| tail - k - 1);
    let head = count(&was[..from]) as u32;
    let split = |t: &str| t.split_inclusive('\n').map(str::to_string).collect::<Vec<_>>();
    let (a, b) = (split(&was[from..was.len() - tail]), split(&now[from..now.len() - tail]));
    let of = |l: &[String]| l.iter().map(|l| l.trim_end_matches(['\n', '\r']).to_string()).collect::<Vec<_>>();
    let (a, b) = (of(&a), of(&b));
    let matched = crate::markdown::match_pieces(&a.iter().map(String::as_str).collect::<Vec<_>>(), &b.iter().map(String::as_str).collect::<Vec<_>>());
    let new = matched.iter().enumerate().filter(|(_, m)| m.is_none()).map(|(i, _)| head + i as u32 + 1).collect();
    let (n, m) = (a.len() as u32, b.len() as u32);
    (new, move |l| if l <= head { Some(l) } else if l > head + n { Some(l - n + m) } else { matched.iter().position(|k| *k == Some((l - head - 1) as usize)).map(|j| head + j as u32 + 1) })
}

#[cfg(test)]
mod tests;
