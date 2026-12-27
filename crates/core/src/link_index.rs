//! Which page of an Obsidian vault each link means, and so what is sent to a page
//! (docs/design/obsidian-vault.md, 4.2): `sections` says what the links of one page do, this puts
//! those of every page together. Paths are from the vault's top, `/` between folders.
//!
//! A page is put in or taken out on its own (`set_page`, `remove_page`), and so is a file's name
//! (`add_file`, `remove_file`): a name that comes or goes can change what links of pages that did
//! not change mean, so resolving is a step of its own (`settle`), over the links that ask for one
//! of the names that did. The result is the same as an index made afresh.

pub mod graph;
pub mod layout;
pub mod unlinked;

use crate::sections::{Role, Route};
use crate::vault::{Day, DayFormat};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The file a link means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    One(String),
    /// Several files it may be, by path. Never one of them picked.
    Ambiguous(Vec<String>),
    Missing,
}

impl Resolved {
    fn pages(&self) -> &[String] { match self { Resolved::One(p) => std::slice::from_ref(p), Resolved::Ambiguous(l) => l, Resolved::Missing => &[] } }
}

/// One scope sent to a page, one mention of it, or one place that shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    /// The page it is in.
    pub source: String,
    /// The day of the daily note it is in; None in any other page.
    pub date: Option<Day>,
    /// The link, with the scope's key, headings and lines.
    pub route: Route,
    /// The files the link may mean, when it is not only this page: shown as such, never chosen.
    pub ambiguous: Vec<String>,
    /// The files it may mean by its name, of which the person chose this page (`LinkIndex::set_choices`); else empty.
    pub chosen: Vec<String>,
    /// The other pages linked from the same scope, in its order.
    pub with: Vec<String>,
}

/// What `LinkIndex::topic` gives of a page. Newest day first, then pages that are no daily note, by
/// path; those of one page in its order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Topic {
    pub routed: Vec<Card>,
    pub mentions: Vec<Card>,
    pub embeds: Vec<Card>,
    /// The conflict copies that link to it: what they send is not among these.
    pub left_out: Vec<String>,
}

/// A page named as OneDrive names the copy it makes of a page changed on two computers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copy {
    /// The page it is a copy of.
    pub of: String,
    /// It is one (`LinkIndex::is_copy`): left out of what is sent to a page. Otherwise only its name
    /// looks like one's, and it is shown as any page.
    pub sure: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Page { routes: Arc<[Route]>, body: Arc<str>, means: Vec<Resolved>, date: Option<Day> }

/// By lower-case file name, the paths that have it.
type Names = BTreeMap<String, BTreeSet<String>>;

#[derive(Clone, Debug, PartialEq)]
pub struct LinkIndex {
    days: DayFormat,
    /// This computer's name, in capitals.
    computer: String,
    /// Every file of the vault, its attachments too; then those in folders whose name starts with
    /// `.`, looked at only for a name no other file has, as a click does (`markdown::resolve_wiki`).
    files: BTreeSet<String>,
    names: Names,
    hidden: Names,
    pages: BTreeMap<String, Page>,
    /// The pages with a link that asks for a file name.
    wants: BTreeMap<String, BTreeSet<String>>,
    /// The pages with a link that means, or may mean, a file.
    to: BTreeMap<String, BTreeSet<String>>,
    /// Pages named `<another page>-<COMPUTER>`, and that page.
    twins: BTreeMap<String, String>,
    copies: BTreeMap<String, Copy>,
    /// Pages whose links are to be resolved again.
    due: BTreeSet<String>,
    choices: Choices,
}

/// The files the person chose for ambiguous links: by the page a link is in and the name it asks
/// for (`choice_key`), the file. Each holds in that page only, and only while the name may mean that file.
pub type Choices = BTreeMap<(String, String), String>;

/// The name a choice for a link to `target` goes by.
pub fn choice_key(target: &str) -> String { target.trim().trim_start_matches('/').to_lowercase() }

fn dir_of(path: &str) -> &str { path.rsplit_once('/').map_or("", |p| p.0) }
fn name_of(path: &str) -> &str { path.rsplit('/').next().unwrap_or(path) }
fn is_page(path: &str) -> bool { path.len() > 3 && path.get(path.len() - 3..).is_some_and(|e| e.eq_ignore_ascii_case(".md")) }

/// `path` from folder `dir`, `.` and `..` followed, in lower case; empty when it leads out of the vault.
fn norm(dir: &str, path: &str) -> String {
    let mut out: Vec<String> = vec![];
    for p in dir.split('/').chain(path.split('/')) {
        match p { "" | "." => {} ".." => if out.pop().is_none() { return String::new() } p => out.push(p.to_lowercase()) }
    }
    out.join("/")
}

/// The ends of the paths `name` may mean in a page in folder `dir`, best first: `name.md`, and `name`
/// when it says its extension, each also as a file is named whose title has characters a name can't.
fn tails(name: &str, dir: &str) -> Vec<String> {
    let relative = name.starts_with("./") || name.starts_with("../");
    let mut out: Vec<String> = vec![];
    let mut wanted = vec![format!("{name}.md")];
    if std::path::Path::new(name).extension().is_some() { wanted.push(name.to_string()); }
    for w in wanted {
        let base = name_of(&w);
        let stem = base.strip_suffix(".md").unwrap_or(base);
        let safe = format!("{}{}{}", &w[..w.len() - base.len()], crate::library_paths::file_name_for(stem), &base[stem.len()..]);
        for k in [w.clone(), safe] {
            let t = norm(if relative { dir } else { "" }, &k);
            if !t.is_empty() && !out.contains(&t) { out.push(t); }
        }
    }
    out
}

impl LinkIndex {
    /// An empty index of a vault whose daily notes are named by `days`, on `computer`.
    pub fn new(days: DayFormat, computer: &str) -> LinkIndex {
        LinkIndex { days, computer: computer.trim().to_uppercase(), files: Default::default(), names: Default::default(), hidden: Default::default(), pages: Default::default(), wants: Default::default(),
            to: Default::default(), twins: Default::default(), copies: Default::default(), due: Default::default(), choices: Default::default() }
    }

    // ---- what is there

    /// The vault's files as they are now (`markdown::vault_files`): those that came and those that went.
    pub fn set_files(&mut self, files: BTreeSet<String>, hidden: BTreeSet<String>) {
        for p in self.files.difference(&files).cloned().collect::<Vec<_>>() { self.remove_file(&p); }
        for p in files.difference(&self.files).cloned().collect::<Vec<_>>() { self.add_file(&p); }
        let mut names = Names::new();
        for p in hidden { names.entry(name_of(&p).to_lowercase()).or_default().insert(p); }
        if names != self.hidden {
            let changed: Vec<String> = names.iter().filter(|(k, v)| self.hidden.get(*k) != Some(v)).chain(self.hidden.iter().filter(|(k, _)| !names.contains_key(*k))).map(|(k, _)| k.clone()).collect();
            self.hidden = names;
            for k in changed { self.name_changed(&k); }
        }
    }

    pub fn add_file(&mut self, path: &str) {
        if !self.files.insert(path.to_string()) { return }
        let name = name_of(path).to_lowercase();
        self.names.entry(name.clone()).or_default().insert(path.to_string());
        self.name_changed(&name);
        self.twins_about(path);
    }

    /// The page at `path` goes with it.
    pub fn remove_file(&mut self, path: &str) {
        self.remove_page(path);
        if !self.files.remove(path) { return }
        let name = name_of(path).to_lowercase();
        if let Some(s) = self.names.get_mut(&name) { s.remove(path); if s.is_empty() { self.names.remove(&name); } }
        self.name_changed(&name);
        self.twins_about(path);
    }

    /// What page `path` says now: its links (`sections`) and its words, which tell a copy.
    pub fn set_page(&mut self, path: &str, routes: Arc<[Route]>, body: Arc<str>) {
        if let Some(p) = self.pages.get_mut(path) {
            p.body = body.clone();
            if p.routes == routes { return }
        }
        self.remove_page(path);
        for r in routes.iter() { for k in Self::asks(r, path) { self.wants.entry(k).or_default().insert(path.to_string()); } }
        self.pages.insert(path.to_string(), Page { routes, body, means: vec![], date: self.days.day_of(path) });
        self.due.insert(path.to_string());
    }

    /// Page `path` is gone, or can't be read now.
    pub fn remove_page(&mut self, path: &str) {
        let Some(p) = self.pages.remove(path) else { return };
        for r in p.routes.iter() { for k in Self::asks(r, path) { drop_from(&mut self.wants, &k, path); } }
        for t in p.means.iter().flat_map(Resolved::pages) { drop_from(&mut self.to, t, path); }
        self.due.remove(path);
    }

    /// Resolves the links that what changed since the last time may have given another meaning.
    /// Asking comes after it.
    pub fn settle(&mut self) {
        for path in std::mem::take(&mut self.due) {
            let Some(p) = self.pages.get(&path) else { continue };
            let means: Vec<Resolved> = p.routes.iter().map(|r| self.means(r, &path)).collect();
            let p = self.pages.get_mut(&path).unwrap();
            for t in std::mem::take(&mut p.means).iter().flat_map(Resolved::pages) { drop_from(&mut self.to, t, &path); }
            for t in means.iter().flat_map(Resolved::pages) { self.to.entry(t.clone()).or_default().insert(path.clone()); }
            p.means = means;
        }
        self.tell_copies();
    }

    fn name_changed(&mut self, name: &str) { if let Some(w) = self.wants.get(name) { self.due.extend(w.iter().cloned()); } }

    /// The file names whose coming or going can change what `r` means in page `from`.
    fn asks(r: &Route, from: &str) -> Vec<String> {
        let mut out: Vec<String> = tails(r.target.trim_start_matches('/'), dir_of(from)).iter().map(|t| name_of(t).to_string()).collect();
        if r.path { out.push(name_of(&norm(dir_of(from), &r.target)).to_string()); }
        out
    }

    /// What was chosen for ambiguous links, all of it: the pages where that changed are resolved again.
    pub fn set_choices(&mut self, choices: Choices) {
        if choices == self.choices { return }
        let changed = choices.iter().filter(|(k, v)| self.choices.get(*k) != Some(v)).chain(self.choices.iter().filter(|(k, _)| !choices.contains_key(*k)));
        let pages: Vec<String> = changed.map(|(k, _)| k.0.clone()).filter(|p| self.pages.contains_key(p)).collect();
        self.due.extend(pages);
        self.choices = choices;
    }

    // ---- what a name means

    fn means(&self, r: &Route, from: &str) -> Resolved {
        let m = self.by_name(r, from);
        let Resolved::Ambiguous(all) = &m else { return m };
        match self.choice(r, from) { Some(p) if all.contains(p) => Resolved::One(p.clone()), _ => m }
    }
    fn choice(&self, r: &Route, from: &str) -> Option<&String> { if self.choices.is_empty() { None } else { self.choices.get(&(from.to_string(), choice_key(&r.target))) } }

    fn by_name(&self, r: &Route, from: &str) -> Resolved {
        // `[…](…)` is a path from the page's folder first; Obsidian also takes one from the vault's top, or a name.
        if r.path {
            let p = norm(dir_of(from), &r.target);
            let at: Vec<&String> = self.names.get(name_of(&p)).into_iter().flatten().filter(|f| f.to_lowercase() == p).collect();
            if let [one] = at[..] { return Resolved::One(one.clone()) }
        }
        self.resolve(&r.target, from)
    }

    /// The file `[[name]]` means in page `from` (`#…` and `|…` off). As a click does: a bare name
    /// means any file of that name, so two of them are ambiguous wherever they are; with a folder,
    /// any file whose path ends so, and of several the one that is that path from the vault's top.
    /// Not by a page's `aliases`, which Obsidian does not go by either.
    pub fn resolve(&self, name: &str, from: &str) -> Resolved {
        let name = name.trim();
        let bare = !name.contains('/');
        let relative = name.starts_with("./") || name.starts_with("../");
        let name = name.trim_start_matches('/');
        if name.is_empty() { return Resolved::One(from.to_string()) }
        let dir = dir_of(from);
        for names in [&self.names, &self.hidden] {
            let mut found: BTreeSet<&String> = BTreeSet::new();
            let mut whole: Vec<&String> = vec![];
            for tail in tails(name, dir) {
                for f in names.get(name_of(&tail)).into_iter().flatten() {
                    let low = f.to_lowercase();
                    let is = low == tail;
                    if is { whole.push(f); }
                    if is || !relative && low.strip_suffix(tail.as_str()).is_some_and(|b| b.ends_with('/')) { found.insert(f); }
                }
                if !bare && !found.is_empty() { break }
            }
            if found.is_empty() { continue }
            if found.len() == 1 { return Resolved::One(found.into_iter().next().unwrap().clone()) }
            // (a click would take one beside the page first: then it is not sure)
            if !bare && let [one] = whole[..] && !found.iter().any(|f| *f != one && dir_of(f) == dir) { return Resolved::One(one.clone()) }
            return Resolved::Ambiguous(found.into_iter().cloned().collect())
        }
        Resolved::Missing
    }

    // ---- asking

    pub fn days(&self) -> &DayFormat { &self.days }
    pub fn files(&self) -> &BTreeSet<String> { &self.files }
    /// The pages read, by path.
    pub fn pages(&self) -> impl Iterator<Item = &str> { self.pages.keys().map(String::as_str) }
    pub fn has_page(&self, path: &str) -> bool { self.pages.contains_key(path) }
    /// The day page `path` is the daily note of.
    pub fn day_of(&self, path: &str) -> Option<Day> { self.pages.get(path).map_or_else(|| self.days.day_of(path), |p| p.date) }

    /// Page `path`'s links, in its order, and what each means.
    pub fn links(&self, path: &str) -> impl Iterator<Item = (&Route, &Resolved)> { self.pages.get(path).into_iter().flat_map(|p| p.routes.iter().zip(&p.means)) }

    /// The pages with `name` somewhere in their words, letter case aside: where to look for it. No conflict copies.
    pub fn naming<'a>(&'a self, name: &str) -> impl Iterator<Item = &'a str> {
        let name = name.trim().to_lowercase();
        self.pages.iter().filter(move |(path, p)| !name.is_empty() && !self.copies.get(*path).is_some_and(|c| c.sure) && p.body.to_lowercase().contains(&name)).map(|(p, _)| p.as_str())
    }

    /// Pages named as a conflict copy of another, those that are none too (`Copy::sure`).
    pub fn copies(&self) -> &BTreeMap<String, Copy> { &self.copies }

    /// The conflict copies of page `page`.
    pub fn copies_of(&self, page: &str) -> Vec<String> { self.copies.iter().filter(|(_, c)| c.sure && c.of == page).map(|(p, _)| p.clone()).collect() }

    /// Everything sent to page `page`, and its mentions. A scope inside another one that comes here,
    /// and a mention inside one, is left out: it is shown there. A link that may mean another page
    /// takes none away from one that is sure. Those in a conflict copy are left out
    /// (`Topic::left_out` says which copies).
    pub fn topic(&self, page: &str) -> Topic {
        debug_assert!(self.due.is_empty(), "settle first");
        let mut out = Topic::default();
        let mut sources: Vec<(&String, &Page)> = self.to.get(page).into_iter().flatten().filter(|s| *s != page && !self.copies.get(*s).is_some_and(|c| c.sure)).filter_map(|s| self.pages.get_key_value(s)).collect();
        sources.sort_by(|a, b| b.1.date.cmp(&a.1.date).then_with(|| a.0.cmp(b.0)));
        out.left_out = self.to.get(page).into_iter().flatten().filter(|s| *s != page && self.copies.get(*s).is_some_and(|c| c.sure)).cloned().collect();
        for (source, p) in sources {
            let sure = |i: usize| matches!(p.means[i], Resolved::One(_));
            let mut here: Vec<usize> = (0..p.routes.len()).filter(|&i| p.means[i].pages().iter().any(|t| t == page)).collect();
            // (the links of one place are side by side: the sure ones first)
            let mut i = 0;
            while i < here.len() {
                let mut j = i + 1;
                while j < here.len() && p.routes[here[j]].scope == p.routes[here[i]].scope { j += 1; }
                here[i..j].sort_by_key(|&k| !sure(k));
                i = j;
            }
            // The scopes taken that the links looked at now may still be in: they nest, in the page's order.
            let mut open: Vec<usize> = vec![];
            let mut last: [Option<usize>; 2] = [None; 2];
            for i in here {
                let r = &p.routes[i];
                while open.last().is_some_and(|&o| !r.inside(&p.routes[o])) { open.pop(); }
                if open.iter().any(|&o| sure(o) || !sure(i)) { continue }
                let list = match r.role {
                    Role::Heading { .. } | Role::Item => { open.push(i); &mut out.routed }
                    // One entry a paragraph, however often it says the name.
                    role => {
                        let k = usize::from(role == Role::Embed);
                        if last[k].replace(i).is_some_and(|l| p.routes[l].scope == r.scope) { continue }
                        if k == 0 { &mut out.mentions } else { &mut out.embeds }
                    }
                };
                let ambiguous = if let Resolved::Ambiguous(l) = &p.means[i] { l.clone() } else { vec![] };
                let chosen = if self.choice(r, source).is_some_and(|c| c == page) && let Resolved::Ambiguous(l) = self.by_name(r, source) { l } else { vec![] };
                list.push(Card { source: source.clone(), date: p.date, route: r.clone(), ambiguous, chosen, with: Self::with(p, i, page, source) });
            }
        }
        out
    }

    /// The pages linked from the scope of route `i` of `p`, but `page` and `source`.
    fn with(p: &Page, i: usize, page: &str, source: &str) -> Vec<String> {
        let r = &p.routes[i];
        let same = |o: &Route| if r.role.routes() { o.inside(r) } else { o.scope == r.scope };
        // What a scope holds comes right after it, the other links of its own line right around it.
        let first = p.routes[..i].iter().rposition(|o| o.scope != r.scope).map_or(0, |k| k + 1);
        let mut out: Vec<String> = vec![];
        for (o, m) in p.routes[first..].iter().zip(&p.means[first..]).take_while(|(o, _)| same(o)) {
            if let Resolved::One(t) = m && o.role != Role::Embed && is_page(t) && t != page && t != source && !out.contains(t) { out.push(t.clone()); }
        }
        out
    }

    // ---- conflict copies

    /// `twins` for the page at `path` and those that may be its copies, after it came or went.
    fn twins_about(&mut self, path: &str) {
        if !is_page(path) { return }
        let stem = &path[..path.len() - 3];
        let from = format!("{stem}-");
        let near: Vec<String> = self.files.range(from.clone()..).take_while(|p| p.starts_with(&from)).filter(|p| is_page(p) && !p[from.len()..].contains('/')).cloned().collect();
        for p in near.into_iter().chain([path.to_string()]) {
            match self.files.contains(&p).then(|| self.twin_of(&p)).flatten() { Some(of) => { self.twins.insert(p, of); } None => { self.twins.remove(&p); } }
        }
    }

    /// The page beside `path` that its name says it is a copy of: `<that page>-<COMPUTER>`.
    fn twin_of(&self, path: &str) -> Option<String> {
        let (stem, ext) = path.split_at(path.len() - 3);
        let name = stem.len() - name_of(stem).len();
        stem[name..].rmatch_indices('-').filter(|(i, _)| *i > 0).find_map(|(i, _)| {
            let of = format!("{}{ext}", &stem[..name + i]);
            (self.computer_in(&stem[name + i + 1..]).is_some() && self.files.contains(&of)).then_some(of)
        })
    }

    /// The computer's name in what follows the `-`, OneDrive's number off (`LAPTOP-2`), in capitals:
    /// this one's, or 3 to 15 capitals, digits and `-` with a letter among them, as Windows names one.
    fn computer_in(&self, s: &str) -> Option<String> {
        let shaped = |s: &str| (3..=15).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-') && s.bytes().any(|b| b.is_ascii_uppercase()) && !s.starts_with('-') && !s.ends_with('-');
        let own = |s: &str| !self.computer.is_empty() && s.to_uppercase() == self.computer;
        let short = s.rsplit_once('-').filter(|(a, n)| !a.is_empty() && n.len() <= 2 && n.bytes().all(|b| b.is_ascii_digit())).map(|(a, _)| a);
        [Some(s), short].into_iter().flatten().find(|s| own(s)).or_else(|| [short, Some(s)].into_iter().flatten().find(|s| shaped(s))).map(str::to_uppercase)
    }

    /// Which of `twins` are copies. A name alone is not enough (`Setup-LAPTOP.md` beside `Setup.md`,
    /// `Plan-B.md` beside `Plan.md`), but for the ones Windows makes up; and what is unsure is shown:
    /// 1. the computer's name is one Windows gives by itself (`DESKTOP-` or `LAPTOP-` and 7 letters or digits);
    /// 2. the other is a daily note, and half of this page's lines or more are in it;
    /// 3. the computer is this one, or one 1 or 2 gave away elsewhere in the vault, and half of the lines are;
    /// 4. all of its lines, 5 or more, are in the other: leaving it out hides nothing.
    fn tell_copies(&mut self) {
        self.copies.clear();
        if self.twins.is_empty() { return }
        let made_up = |n: &str| ["DESKTOP-", "LAPTOP-"].iter().any(|p| n.strip_prefix(p).is_some_and(|r| r.len() == 7 && r.bytes().all(|b| b.is_ascii_alphanumeric())));
        let mut known: BTreeSet<String> = [self.computer.clone()].into();
        let mut rest = vec![];
        for (path, of) in &self.twins {
            let Some(name) = self.computer_in(&path[of.len() - 2..path.len() - 3]) else { continue };
            let (same, all) = self.pages.get(path).zip(self.pages.get(of)).map_or((0, 0), |(a, b)| shared(&a.body, &b.body));
            let half = all > 0 && same * 2 >= all;
            let sure = made_up(&name) || half && self.days.day_of(of).is_some();
            if sure { known.insert(name.clone()); }
            rest.push((path, of, name, sure, half, all >= 5 && same == all));
        }
        self.copies = rest.into_iter().map(|(path, of, name, sure, half, within)| (path.clone(), Copy { of: of.clone(), sure: sure || within || half && known.contains(&name) })).collect();
    }
}

/// How many of `a`'s lines with words `b` has too, and how many `a` has.
fn shared(a: &str, b: &str) -> (usize, usize) {
    let lines = |s: &'_ str| s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect::<Vec<_>>();
    let mut has: BTreeMap<String, usize> = BTreeMap::new();
    for l in lines(b) { *has.entry(l).or_default() += 1; }
    let a = lines(a);
    let same = a.iter().filter(|l| has.get_mut(*l).is_some_and(|n| { let some = *n > 0; *n = n.saturating_sub(1); some })).count();
    (same, a.len())
}

/// The page a name says it is a conflict copy of, when Windows made it up (`Note-DESKTOP-AB12CD3`).
pub fn made_up_copy(stem: &str) -> Option<&str> { ["-DESKTOP-", "-LAPTOP-"].iter().find_map(|p| stem.rsplit_once(p).filter(|(of, r)| !of.is_empty() && r.len() == 7 && r.bytes().all(|b| b.is_ascii_alphanumeric())).map(|(of, _)| of)) }

fn drop_from(m: &mut BTreeMap<String, BTreeSet<String>>, key: &str, v: &str) {
    if let Some(s) = m.get_mut(key) { s.remove(v); if s.is_empty() { m.remove(key); } }
}

#[cfg(test)]
mod tests;
