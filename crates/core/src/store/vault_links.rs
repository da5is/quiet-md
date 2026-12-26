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
    /// The ids of the pages `topic` and `out` name, by path. One they name without an id is not in this library.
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

    /// `topic` of page `id`, to run off the library's thread.
    pub fn links_job(&self, id: &str) -> Option<LinksJob> {
        if !self.in_vault(id) { return None }
        let pages = self.index.iter().filter(|(_, m)| is_page(m)).map(|(id, m)| Listed {
            id: id.clone(), rel: m.rel.clone(), read: self.parsed.get(id).and_then(|c| Some(((c.0, c.1), c.2.routes.clone()?, c.2.body.clone()))),
        }).collect();
        let asked = self.links.asked.fetch_add(1, Ordering::Relaxed) + 1;
        Some(LinksJob { shared: self.links.clone(), asked, top: self.top_dir.clone(), id: id.to_string(), rel: self.index[id].rel.clone(), files: self.vault_files.clone(), pages, kept: self.topics_file() })
    }

    /// The page `![[name]]` in page `source` shows, by its id, as the index has it.
    pub(super) fn page_meant(&self, source: &str, name: &str) -> Option<String> {
        let links = self.links.links.lock().ok()?;
        let (v, at) = links.vaults.iter().find_map(|v| Some((v, v.pages.iter().find(|p| p.1.0 == source)?.0)))?;
        match v.index.resolve(name, at) { Resolved::One(p) => v.pages.get(&p).map(|p| p.0.clone()), _ => None }
    }
}

impl LinksJob {
    /// None when the page is not in the library any more, or in no vault.
    pub fn run(self) -> Option<PageLinks> {
        let shared = self.shared.clone();
        // (one that panicked midway leaves an index that can't be trusted: made afresh)
        let mut links = shared.links.lock().unwrap_or_else(|e| { let mut l = e.into_inner(); *l = Links::default(); shared.links.clear_poison(); l });
        // Asked before the state the index is at: that one answers, and isn't put back to this one's.
        if self.asked > links.asked { self.follow(&mut links); links.asked = self.asked; }
        let (v, path) = links.vaults.iter().find_map(|v| { let p = from_vault(&v.root, &self.top, &self.rel)?; v.pages.get(&p).is_some_and(|x| x.0 == self.id).then_some((v, p)) })?;
        let topic = v.index.topic(&path);
        let out: Vec<(Route, Resolved)> = v.index.links(&path).map(|(r, m)| (r.clone(), m.clone())).collect();
        let mut ids = HashMap::new();
        let mut name = |p: &String| if let Some((id, _)) = v.pages.get(p) && !ids.contains_key(p) { ids.insert(p.clone(), id.clone()); };
        for c in topic.routed.iter().chain(&topic.mentions).chain(&topic.embeds) { std::iter::once(&c.source).chain(&c.ambiguous).chain(&c.chosen).chain(&c.with).for_each(&mut name); }
        for (_, m) in &out { match m { Resolved::One(p) => name(p), Resolved::Ambiguous(l) => l.iter().for_each(&mut name), Resolved::Missing => {} } }
        let unread = v.pages.keys().filter(|p| !v.index.has_page(p)).count();
        Some(PageLinks { vault: v.root.clone(), day: v.index.day_of(&path), path, topic, out, ids, unread, whole: v.whole })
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
