//! Linting a vault's page (`crate::lint`; docs/design/obsidian-vault.md, 6.4): which of its lines were edited here since
//! it was opened or last linted, and a save that writes its lines as another text spells them.
//!
//! A lint changes how a page's file is written, which the editor's page mostly doesn't hold (`_a_` or `*a*`, a blank
//! line). So the editor tells what text to write its page as (`respell`), and the next save goes by that text's lines instead of the
//! file's: the linted one after a lint, the one before when that is undone.

use super::*;
use crate::vault::VaultProfile;
use crate::lint::{Ask, Linted, Rule, Rules};
use std::collections::BTreeSet;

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
pub struct LintJob { text: String, rules: Rules, lines: Option<Vec<(u32, u32)>>, title: Option<String> }

impl LintJob {
    /// The page's file as it was asked for.
    pub fn text(&self) -> &str { &self.text }
    pub fn rules(&self) -> &Rules { &self.rules }
    pub fn run(&self) -> Linted { crate::lint::lint(&self.text, &self.rules, Ask { lines: self.lines.as_deref(), closed: false, title: self.title.as_deref() }) }
}

impl Store {
    /// The rules of the vault page `id` is in; None for a page of no vault, or in a folder the vault's Linter leaves alone.
    pub fn lint_rules(&self, id: &str) -> Option<Rules> {
        if !self.in_vault(id) || self.is_read_only_file(id) { return None }
        let path = self.path(id);
        let root = crate::library_paths::vault_of(path.parent()?)?;
        let rel = path.strip_prefix(&root).ok()?.to_string_lossy().replace('\\', "/");
        (!Rules::left_out(&root).iter().any(|f| rel.starts_with(&format!("{f}/")))).then(|| Rules::of(&root))
    }

    /// A lint of page `id` as its file was last read or saved here, but for the rules `off`: `whole`, or of the lines edited here.
    /// None where there is nothing to lint by or in.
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
        Some(LintJob { text, rules, lines, title })
    }

    /// The heading a note made here just now would get: its name, a daily note's day. None for any other, and for a
    /// topic: a page in the folder new notes go in, or that something is sent to.
    fn new_name(&mut self, id: &str) -> Option<String> {
        let path = self.path(id);
        if !{ let m = self.lints.made.borrow(); m.contains(id) || m.contains(&*path.to_string_lossy()) } { return None }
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
