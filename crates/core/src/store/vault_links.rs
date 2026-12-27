//! What is sent to a page of an Obsidian vault and where it is mentioned (docs/design/obsidian-vault.md,
//! 4): the pages' links as `list` read them (`Parsed::routes`, kept between launches), put
//! together by `link_index`. Only pages of a vault have any of it.

use super::*;
use crate::link_index::{LinkIndex, Resolved, Topic};
use crate::sections::Route;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}};

/// A vault's files, by path from its top (`markdown::vault_files`).
pub(super) struct VaultFiles { root: PathBuf, seen: BTreeSet<String>, hidden: BTreeSet<String>, whole: bool }

impl VaultFiles {
    pub(super) fn root(&self) -> &Path { &self.root }
    pub(super) fn seen(&self) -> &BTreeSet<String> { &self.seen }
    pub(super) fn hidden(&self) -> &BTreeSet<String> { &self.hidden }
}

/// The vaults a listing came across, by the folders asked about.
#[derive(Default)]
pub(super) struct Vaults(HashMap<PathBuf, Option<PathBuf>>);

impl Vaults {
    /// The vault folder `dir` is in.
    pub(super) fn of(&mut self, dir: &Path) -> Option<&PathBuf> {
        if !self.0.contains_key(dir) { self.0.insert(dir.to_path_buf(), crate::library_paths::vault_of(dir)); }
        self.0[dir].as_ref()
    }
    pub(super) fn files(&self) -> Vec<VaultFiles> {
        self.0.values().flatten().collect::<BTreeSet<_>>().into_iter().map(|root| {
            let (seen, hidden, whole) = crate::markdown::vault_files(root);
            VaultFiles { root: root.clone(), seen, hidden, whole }
        }).collect()
    }
}

/// The index of each vault, and what of this library it was made from.
#[derive(Default)]
pub(super) struct Links {
    vaults: Vec<Vault>,
    files: Option<Arc<Vec<VaultFiles>>>,
    /// The state of the library it was last brought up to (`LinksJob::asked`).
    asked: u64,
}

/// The index, shared with the threads that ask it (`LinksJob`); the library's own never waits for one.
#[derive(Clone, Default)]
pub(super) struct SharedLinks { links: Arc<Mutex<Links>>, asked: Arc<AtomicU64> }

struct Vault {
    root: PathBuf,
    index: LinkIndex,
    /// Each page of the library in it, by its path there: its id, and its file as it was read (None: not read).
    pages: HashMap<String, (String, Option<Stamp>)>,
    whole: bool,
}

type Stamp = (web_time::SystemTime, u64);

/// What `Store::topic` gives: paths are from the vault's top.
#[derive(Clone, Debug, Default)]
pub struct PageLinks {
    pub vault: PathBuf,
    /// The page's path there.
    pub path: String,
    /// The day it is the daily note of.
    pub day: Option<crate::vault::Day>,
    pub topic: Topic,
    /// The page's own links, in its order, and what each means (`topic`'s other side).
    pub out: Vec<(Route, Resolved)>,
    /// The conflict copies of the page, by path: what is in them is in no topic, nor in the day stream.
    pub copies: Vec<String>,
    /// The ids of the pages `topic`, `out` and `copies` name, by path. One they name without an id is not in this library.
    pub ids: HashMap<String, String>,
    /// Pages of the vault not read yet (still online only): what they say is not in it.
    pub unread: usize,
    /// Every file of the vault was seen. If not, a name taken for one file's may be another's too.
    pub whole: bool,
}

/// A page of the library that may be in a vault, as `list` read it.
struct Listed { id: String, rel: String, read: Option<(Stamp, Arc<[Route]>, Arc<str>)> }

/// `Store::topic`, ready to be asked on another thread: the library as it is now, but for the index
/// itself, which they share. Making it takes a millisecond or two in a vault of thousands of notes;
/// the first answer after a launch takes a few hundred.
pub struct LinksJob { shared: SharedLinks, asked: u64, top: PathBuf, id: String, rel: String, files: Option<Arc<Vec<VaultFiles>>>, pages: Vec<Listed>, kept: PathBuf }

/// Pages saved since they were listed are read again when asked about; more than this many wait for the next `list`.
const READ_NOW: usize = 64;

fn is_page(m: &Meta) -> bool { m.markdown && m.kind == DocKind::Doc && !m.local() && m.folder.is_none() }

impl Store {
    /// Everything sent to page `id` and where it is mentioned; None for a page that is not a
    /// Markdown page of an Obsidian vault. As of the last `list`, but for what this library saved,
    /// renamed or removed since, which is taken in now.
    pub fn topic(&mut self, id: &str) -> Option<PageLinks> { self.links_job(id)?.run() }

    /// The links of page `id`, in its order, and what each means (`topic`'s other side).
    pub fn links_out(&mut self, id: &str) -> Vec<(Route, Resolved)> { self.topic(id).map(|t| t.out).unwrap_or_default() }

    /// Whether page `id` has a topic at all: a Markdown page of an Obsidian vault.
    pub fn in_vault(&self, id: &str) -> bool {
        self.index.get(id).is_some_and(is_page) && self.path(id).parent().is_some_and(|d| crate::library_paths::vault_of(d).is_some())
    }

    /// `topic` of page `id`, to run off the library's thread. Its `graph` is of the vault `id` is in.
    pub fn links_job(&self, id: &str) -> Option<LinksJob> {
        if !self.in_vault(id) { return None }
        let pages = self.index.iter().filter(|(_, m)| is_page(m)).map(|(id, m)| Listed {
            id: id.clone(), rel: m.rel.clone(), read: self.parsed.get(id).and_then(|c| Some(((c.0, c.1), c.2.routes.clone()?, c.2.body.clone()))),
        }).collect();
        let asked = self.links.asked.fetch_add(1, Ordering::Relaxed) + 1;
        Some(LinksJob { shared: self.links.clone(), asked, top: self.top_dir.clone(), id: id.to_string(), rel: self.index[id].rel.clone(), files: self.vault_files.clone(), pages, kept: self.topics_file() })
    }

    /// A page of a vault in this library, for `links_job` when none in particular is asked about.
    pub fn any_vault_page(&self) -> Option<String> {
        // (the folders are few beside the pages: each is looked at once)
        let mut vaults = Vaults::default();
        self.index.iter().filter(|(_, m)| is_page(m)).filter(|(id, _)| self.path(id).parent().is_some_and(|d| vaults.of(d).is_some())).map(|(id, _)| id).min().cloned()
    }

    /// The note of `m` with that one place linked to page `page`, as it would be: nothing is written. None when the
    /// note changed since, or can't take the link there without reading differently.
    pub fn preview_link(&mut self, page: &str, m: &Unlinked) -> Option<crate::link_index::unlinked::Linked> {
        let text = self.read_doc_text(&m.id).ok()?;
        crate::link_index::unlinked::link(&text, &m.spot, &self.name_from(&m.id, page)?)
    }

    /// Links that place (`preview_link`) in the note's file: that line and no other, over the text just read. An editor
    /// that has the note open takes it in as a change from outside. False when there is nothing to link there any more.
    pub fn link_mention(&mut self, page: &str, m: &Unlinked) -> Result<bool> {
        let Some(name) = self.name_from(&m.id, page) else { return Ok(false) };
        self.rewrite_text(&m.id, |text| crate::link_index::unlinked::link(text, &m.spot, &name).map(|l| l.text))
    }

    /// Takes the link `linked` made at that place back: that line as it was, wherever it is by now. False when it
    /// isn't there any more, or several are like it.
    pub fn unlink_mention(&mut self, m: &Unlinked, linked: &crate::link_index::unlinked::Linked) -> Result<bool> {
        self.rewrite_text(&m.id, |text| crate::link_index::unlinked::unlink(text, m.spot.line, linked))
    }

    /// How a link in page `from` names page `to`: by its name, by its path where several have the name.
    fn name_from(&self, from: &str, to: &str) -> Option<String> {
        let links = self.links.links.lock().ok()?;
        let at = |id: &str| links.vaults.iter().find_map(|v| Some((v, v.pages.iter().find(|p| p.1.0 == id)?.0)));
        let ((v, from), (_, to)) = (at(from)?, at(to)?);
        let whole = to.strip_suffix(".md")?;
        let name = whole.rsplit('/').next().unwrap_or(whole);
        Some(if v.index.resolve(name, from) == Resolved::One(to.clone()) { name.to_string() } else { whole.to_string() })
    }

    /// The page `![[name]]` in page `source` shows, by its id, as the index has it.
    pub(super) fn page_meant(&self, source: &str, name: &str) -> Option<String> {
        let links = self.links.links.lock().ok()?;
        let (v, at) = links.vaults.iter().find_map(|v| Some((v, v.pages.iter().find(|p| p.1.0 == source)?.0)))?;
        match v.index.resolve(name, at) { Resolved::One(p) => v.pages.get(&p).map(|p| p.0.clone()), _ => None }
    }
}

/// Where a page's name stands in another note without a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unlinked {
    /// The note, by its path from the vault's top and its id, and the day it is the daily note of.
    pub source: String,
    pub id: String,
    pub date: Option<crate::vault::Day>,
    pub spot: crate::link_index::unlinked::Spot,
    /// The block it is in: the nth of the page (`Document::for_each_block`).
    pub block: usize,
}

/// What `LinksJob::unlinked` gives: the newest daily note's places first, then by path.
#[derive(Clone, Debug, Default)]
pub struct UnlinkedMentions { pub path: String, /** The name looked for, and what a link to the page is written with. */ pub name: String, pub places: Vec<Unlinked>, /** Notes not read, being online only. */ pub unread: usize }

impl UnlinkedMentions {
    /// The places as cards, one each in their order, for a topic's list (`topic_list::layout`): mentions that link nothing.
    pub fn cards(&self) -> Vec<crate::link_index::Card> {
        use crate::sections::{Part, Place, Role, ScopeKey};
        let mut same: HashMap<(&str, &str), u32> = HashMap::new();
        self.places.iter().map(|p| {
            let n = same.entry((&p.id, &p.spot.text)).or_default();
            *n += 1;
            let scope = ScopeKey { part: Part::Block, text: p.spot.text.clone(), nth: *n - 1, of: 0, crumbs: vec![], hash: 0 };
            let route = Route { target: self.name.clone(), anchor: String::new(), alias: None, path: false, role: Role::Mention, scope, at: Place::default(), lines: (p.spot.line, p.spot.line) };
            crate::link_index::Card { source: p.source.clone(), date: p.date, route, ambiguous: vec![], chosen: vec![], with: vec![] }
        }).collect()
    }
}

/// What `LinksJob::graph` gives.
pub struct VaultGraph {
    pub vault: PathBuf,
    pub graph: crate::link_index::graph::Graph,
    /// Obsidian's own graph settings (`.obsidian/graph.json`), read only: missing notes and notes nothing links are shown.
    pub missing: bool,
    pub orphans: bool,
}

impl LinksJob {
    /// None when the page is not in the library any more, or in no vault.
    pub fn run(self) -> Option<PageLinks> { self.asked(|v, path| Some(Self::page(v, path))) }

    /// The conflict copies of the vault's pages: each one's page, its name and its own page's id, by the id of the page it is a copy of.
    pub fn copies(self) -> Option<HashMap<String, Vec<(String, Option<String>)>>> {
        self.asked(|v, _| {
            let id = |p: &str| v.pages.get(p).map(|x| x.0.clone());
            let mut out: HashMap<String, Vec<(String, Option<String>)>> = HashMap::new();
            for (p, c) in v.index.copies().iter().filter(|(_, c)| c.sure) { if let Some(of) = id(&c.of) { out.entry(of).or_default().push((p.clone(), id(p))); } }
            Some(out)
        })
    }

    /// The graph of the vault the page is in.
    pub fn graph(self) -> Option<VaultGraph> {
        self.asked(|v, _| {
            let set = |k: &str| crate::markdown::obsidian_setting_in(&v.root, "graph.json", k).and_then(|v| v.as_bool());
            Some(VaultGraph { vault: v.root.clone(), graph: v.index.graph(|p| v.pages.get(p).map(|p| p.0.clone())), missing: !set("hideUnresolved").unwrap_or(false), orphans: set("showOrphans").unwrap_or(true) })
        })
    }

    /// Where notes name the page without linking to it. The notes are read here: for a thread of its own.
    pub fn unlinked(self) -> Option<UnlinkedMentions> {
        let (path, name, notes) = self.asked(|v, path| {
            let name = path.rsplit('/').next().unwrap_or(&path).strip_suffix(".md")?.to_string();
            let notes: Vec<(String, String, PathBuf, Option<crate::vault::Day>)> = v.index.naming(&name).filter(|p| *p != path)
                .filter_map(|p| Some((p.to_string(), v.pages.get(p)?.0.clone(), v.root.join(p.split('/').collect::<PathBuf>()), v.index.day_of(p)))).collect();
            Some((path, name, notes))
        })?;
        let mut out = UnlinkedMentions { path, name, ..Default::default() };
        for (source, id, file, date) in notes {
            if crate::vfs::is_dataless(&file) { out.unread += 1; continue }
            let Ok(text) = crate::vfs::read_to_string(&file) else { out.unread += 1; continue };
            let spots = crate::link_index::unlinked::find(&text, &out.name);
            if spots.is_empty() { continue }
            let (doc, lines) = crate::markdown::parse_file_with_lines(&text, "", None);
            out.places.extend(spots.into_iter().map(|spot| Unlinked { source: source.clone(), id: id.clone(), date, block: crate::link_index::unlinked::block_at(&doc, &lines, spot.line), spot }));
        }
        out.places.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.source.cmp(&b.source)));
        Some(out)
    }

    /// `with` the page's vault, brought up to date, and its path there.
    fn asked<R>(self, with: impl FnOnce(&Vault, String) -> Option<R>) -> Option<R> {
        let shared = self.shared.clone();
        // (one that panicked midway leaves an index that can't be trusted: made afresh)
        let mut links = shared.links.lock().unwrap_or_else(|e| { let mut l = e.into_inner(); *l = Links::default(); shared.links.clear_poison(); l });
        // Asked before the state the index is at: that one answers, and isn't put back to this one's.
        if self.asked > links.asked { self.follow(&mut links); links.asked = self.asked; }
        let (v, path) = links.vaults.iter().find_map(|v| { let p = from_vault(&v.root, &self.top, &self.rel)?; v.pages.get(&p).is_some_and(|x| x.0 == self.id).then_some((v, p)) })?;
        with(v, path)
    }

    fn page(v: &Vault, path: String) -> PageLinks {
        let topic = v.index.topic(&path);
        let out: Vec<(Route, Resolved)> = v.index.links(&path).map(|(r, m)| (r.clone(), m.clone())).collect();
        let mut ids = HashMap::new();
        let mut name = |p: &String| if let Some((id, _)) = v.pages.get(p) && !ids.contains_key(p) { ids.insert(p.clone(), id.clone()); };
        for c in topic.routed.iter().chain(&topic.mentions).chain(&topic.embeds) { std::iter::once(&c.source).chain(&c.ambiguous).chain(&c.chosen).chain(&c.with).for_each(&mut name); }
        for (_, m) in &out { match m { Resolved::One(p) => name(p), Resolved::Ambiguous(l) => l.iter().for_each(&mut name), Resolved::Missing => {} } }
        let copies = v.index.copies_of(&path);
        copies.iter().chain(&topic.left_out).for_each(&mut name);
        let unread = v.pages.keys().filter(|p| !v.index.has_page(p)).count();
        PageLinks { vault: v.root.clone(), day: v.index.day_of(&path), path, topic, out, copies, ids, unread, whole: v.whole }
    }

    fn abs(&self, rel: &str) -> PathBuf { let mut p = self.top.clone(); p.extend(rel.split('/').filter(|s| !s.is_empty())); p }

    fn follow(&self, links: &mut Links) {
        let files = self.files.clone().unwrap_or_else(|| {
            let mut all = Vaults::default();
            for p in &self.pages { if let Some(d) = self.abs(&p.rel).parent() { all.of(d); } }
            Arc::new(all.files())
        });
        let fresh = !links.files.as_ref().is_some_and(|f| Arc::ptr_eq(f, &files));
        if fresh {
            links.vaults.retain(|v| files.iter().any(|f| f.root == v.root));
            for f in files.iter() {
                // (its daily notes' folder can have been changed in Obsidian)
                let days = crate::vault::VaultProfile::of(&f.root).days();
                let kept = links.vaults.iter().position(|v| v.root == f.root);
                if kept.is_some_and(|i| links.vaults[i].index.days() == &days) { continue }
                if let Some(i) = kept { links.vaults.remove(i); }
                links.vaults.push(Vault { root: f.root.clone(), index: LinkIndex::new(days, &crate::device::device_name()), pages: HashMap::new(), whole: f.whole });
            }
            // The innermost first: a page is its nearest vault's.
            links.vaults.sort_by_key(|v| std::cmp::Reverse(v.root.components().count()));
        }
        let mut now: Vec<HashMap<String, &Listed>> = links.vaults.iter().map(|_| HashMap::new()).collect();
        for l in &self.pages {
            if let Some((i, p)) = links.vaults.iter().enumerate().find_map(|(i, v)| Some((i, from_vault(&v.root, &self.top, &l.rel)?))) { now[i].insert(p, l); }
        }
        let mut late: Vec<(usize, String, &Listed)> = vec![];
        for (i, (v, now)) in links.vaults.iter_mut().zip(&now).enumerate() {
            for p in v.pages.keys().filter(|p| !now.contains_key(*p)).cloned().collect::<Vec<_>>() { v.pages.remove(&p); v.index.remove_file(&p); }
            if fresh && let Some(f) = files.iter().find(|f| f.root == v.root) {
                v.whole = f.whole;
                v.index.set_files(f.seen.iter().cloned().chain(now.keys().cloned()).collect(), f.hidden.clone());
                // (one that went meanwhile was taken out with its page)
                v.pages.retain(|p, _| v.index.files().contains(p));
            }
            for (p, l) in now {
                let was = v.pages.get(p).filter(|w| w.0 == l.id);
                match &l.read {
                    Some((stamp, routes, body)) => {
                        if was.is_some_and(|w| w.1 == Some(*stamp)) { continue }
                        v.index.add_file(p);
                        v.index.set_page(p, routes.clone(), body.clone());
                        v.pages.insert(p.clone(), (l.id.clone(), Some(*stamp)));
                    }
                    None => {
                        v.index.add_file(p);
                        let (new, read) = (was.is_none(), was.is_some_and(|w| w.1.is_some()));
                        if new { v.index.remove_page(p); v.pages.insert(p.clone(), (l.id.clone(), None)); }
                        // (one that could not be read before waits for `list`, which looks whether it is here)
                        if new || read { late.push((i, p.clone(), l)); }
                    }
                }
            }
        }
        // Not as read any more: saved here since. What is known of it stands until it is read.
        if late.len() <= READ_NOW {
            for (i, p, l) in late {
                let file = self.abs(&l.rel);
                if crate::vfs::is_dataless(&file) { continue }
                let v = &mut links.vaults[i];
                let stamp = crate::vfs::metadata(&file).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
                // (asked again since it was saved)
                if stamp.is_some() && v.pages.get(&p).is_some_and(|w| w.1 == stamp) { continue }
                let Some((stamp, text)) = stamp.zip(crate::vfs::read_to_string(&file).ok()) else { v.index.remove_page(&p); v.pages.insert(p, (l.id.clone(), None)); continue };
                let (doc, lines) = crate::markdown::parse_file_with_lines(&text, "", None);
                v.index.set_page(&p, crate::sections::routes_with(&doc, Some(&lines)).into(), doc.plain_text().into());
                v.pages.insert(p, (l.id.clone(), Some(stamp)));
            }
        }
        let choices = topics::read(&self.kept).links;
        for v in &mut links.vaults {
            let at: HashMap<&str, &String> = if choices.is_empty() { HashMap::new() } else { v.pages.iter().map(|(p, (id, _))| (id.as_str(), p)).collect() };
            v.index.set_choices(choices.iter().filter_map(|(source, names)| Some((at.get(source.as_str())?, names)))
                .flat_map(|(source, names)| names.iter().map(|(n, to)| ((source.to_string(), n.clone()), at.get(to.as_str()).map(|p| p.to_string())))).filter_map(|(k, to)| Some((k, to?))).collect());
            v.index.settle();
        }
        links.files = Some(files);
    }
}

/// The page at `rel` in the library at `top` as a path in the vault at `root` (which may be in the
/// library, be it, or hold it).
pub(super) fn from_vault(root: &Path, top: &Path, rel: &str) -> Option<String> {
    if root == top { return Some(rel.to_string()) }
    let plain = |p: &Path| p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
    if let Ok(above) = top.strip_prefix(root) { return Some(format!("{}/{rel}", plain(above))) }
    rel.strip_prefix(&format!("{}/", plain(root.strip_prefix(top).ok()?))).map(str::to_string)
}
