//! What is sent to a page of an Obsidian vault and where it is mentioned (docs/design/obsidian-vault.md,
//! 4): the pages' links as `list` read them (`Parsed::routes`, kept between launches), put
//! together by `link_index`. Only pages of a vault have any of it.

use super::*;
use crate::link_index::{LinkIndex, Resolved, Topic};
use crate::sections::Route;
use std::collections::BTreeSet;
use std::sync::Arc;

/// A vault's files, by path from its top (`markdown::vault_files`).
pub(super) struct VaultFiles { root: PathBuf, seen: BTreeSet<String>, hidden: BTreeSet<String>, whole: bool }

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
pub(super) struct Links { vaults: Vec<Vault>, files: Option<Arc<Vec<VaultFiles>>> }

struct Vault {
    root: PathBuf,
    index: LinkIndex,
    /// Each page of the library in it, by its path there: its id, and its file as it was read (None: not read).
    pages: HashMap<String, (String, Option<(web_time::SystemTime, u64)>)>,
    whole: bool,
}

/// What `Store::topic` gives: paths are from the vault's top.
#[derive(Clone, Debug, Default)]
pub struct PageLinks {
    pub vault: PathBuf,
    /// The page's path there.
    pub path: String,
    pub topic: Topic,
    /// The ids of the pages `topic` names, by path. One it names without an id is not in this library.
    pub ids: HashMap<String, String>,
    /// Pages of the vault not read yet (still online only): what they say is not in it.
    pub unread: usize,
    /// Every file of the vault was seen. If not, a name taken for one file's may be another's too.
    pub whole: bool,
}

/// Pages saved since they were listed are read again when asked about; more than this many wait for the next `list`.
const READ_NOW: usize = 64;

impl Store {
    /// Everything sent to page `id` and where it is mentioned; None for a page that is not a
    /// Markdown page of an Obsidian vault. As of the last `list`, but for what this library saved,
    /// renamed or removed since, which is taken in now.
    pub fn topic(&mut self, id: &str) -> Option<PageLinks> {
        let (v, path) = self.linked(id)?;
        let topic = v.index.topic(&path);
        let mut ids = HashMap::new();
        for c in topic.routed.iter().chain(&topic.mentions).chain(&topic.embeds) {
            for p in std::iter::once(&c.source).chain(&c.ambiguous).chain(&c.with) {
                if let Some((id, _)) = v.pages.get(p) && !ids.contains_key(p) { ids.insert(p.clone(), id.clone()); }
            }
        }
        let unread = v.pages.keys().filter(|p| !v.index.has_page(p)).count();
        Some(PageLinks { vault: v.root.clone(), path, topic, ids, unread, whole: v.whole })
    }

    /// The links of page `id`, in its order, and what each means (`topic`'s other side).
    pub fn links_out(&mut self, id: &str) -> Vec<(Route, Resolved)> {
        self.linked(id).map(|(v, path)| v.index.links(&path).map(|(r, m)| (r.clone(), m.clone())).collect()).unwrap_or_default()
    }

    /// The index of the vault page `id` is in, brought up to date, and the page's path there.
    fn linked(&mut self, id: &str) -> Option<(&Vault, String)> {
        let m = self.index.get(id).filter(|m| m.markdown && m.kind == DocKind::Doc && !m.local() && m.folder.is_none())?;
        let (rel, file) = (m.rel.clone(), self.path(id));
        crate::library_paths::vault_of(file.parent()?)?;
        self.follow_links();
        self.links.vaults.iter().find_map(|v| { let p = from_vault(&v.root, &self.top_dir, &rel)?; v.pages.get(&p).is_some_and(|x| x.0 == id).then_some((v, p)) })
    }

    fn follow_links(&mut self) {
        let is_page = |m: &Meta| m.markdown && m.kind == DocKind::Doc && !m.local() && m.folder.is_none();
        if self.vault_files.is_none() {
            let mut all = Vaults::default();
            for m in self.index.values().filter(|m| is_page(m)) { if let Some(d) = self.abs(&m.rel).parent() { all.of(d); } }
            self.vault_files = Some(Arc::new(all.files()));
        }
        let files = self.vault_files.clone().unwrap();
        let mut links = std::mem::take(&mut self.links);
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
        let mut now: Vec<HashMap<String, &String>> = links.vaults.iter().map(|_| HashMap::new()).collect();
        for (id, m) in self.index.iter().filter(|(_, m)| is_page(m)) {
            if let Some((i, p)) = links.vaults.iter().enumerate().find_map(|(i, v)| Some((i, from_vault(&v.root, &self.top_dir, &m.rel)?))) { now[i].insert(p, id); }
        }
        let mut late: Vec<(usize, String, String)> = vec![];
        for (i, (v, now)) in links.vaults.iter_mut().zip(&now).enumerate() {
            for p in v.pages.keys().filter(|p| !now.contains_key(*p)).cloned().collect::<Vec<_>>() { v.pages.remove(&p); v.index.remove_file(&p); }
            if fresh && let Some(f) = files.iter().find(|f| f.root == v.root) {
                v.whole = f.whole;
                v.index.set_files(f.seen.iter().cloned().chain(now.keys().cloned()).collect(), f.hidden.clone());
                // (one that went meanwhile was taken out with its page)
                v.pages.retain(|p, _| v.index.files().contains(p));
            }
            for (p, id) in now {
                let was = v.pages.get(p).filter(|w| w.0 == **id);
                match self.parsed.get(*id).and_then(|c| Some((c, c.2.routes.clone()?))) {
                    Some((c, routes)) => {
                        let stamp = Some((c.0, c.1));
                        if was.is_some_and(|w| w.1 == stamp) { continue }
                        v.index.add_file(p);
                        v.index.set_page(p, routes, c.2.body.clone());
                        v.pages.insert(p.clone(), ((*id).clone(), stamp));
                    }
                    None => {
                        v.index.add_file(p);
                        let (new, read) = (was.is_none(), was.is_some_and(|w| w.1.is_some()));
                        if new { v.index.remove_page(p); v.pages.insert(p.clone(), ((*id).clone(), None)); }
                        // (one that could not be read before waits for `list`, which looks whether it is here)
                        if new || read { late.push((i, p.clone(), (*id).clone())); }
                    }
                }
            }
        }
        // Not as read any more: saved here since. What is known of it stands until it is read.
        if late.len() <= READ_NOW {
            for (i, p, id) in late {
                if crate::vfs::is_dataless(&self.path(&id)) { continue }
                let file = self.path(&id);
                let stamp = crate::vfs::metadata(&file).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
                let v = &mut links.vaults[i];
                let Some((stamp, parsed)) = stamp.zip(self.parse_listed(&id, &file, true)) else { v.index.remove_page(&p); v.pages.insert(p, (id, None)); continue };
                v.index.set_page(&p, parsed.routes.clone().unwrap_or_else(|| Arc::from([])), parsed.body.clone());
                v.pages.insert(p, (id.clone(), Some(stamp)));
                self.parsed.insert(id, (stamp.0, stamp.1, parsed));
            }
        }
        for v in &mut links.vaults { v.index.settle(); }
        links.files = Some(files);
        self.links = links;
    }
}

/// The page at `rel` in the library at `top` as a path in the vault at `root` (which may be in the
/// library, be it, or hold it).
fn from_vault(root: &Path, top: &Path, rel: &str) -> Option<String> {
    if root == top { return Some(rel.to_string()) }
    let plain = |p: &Path| p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
    if let Ok(above) = top.strip_prefix(root) { return Some(format!("{}/{rel}", plain(above))) }
    rel.strip_prefix(&format!("{}/", plain(root.strip_prefix(top).ok()?))).map(str::to_string)
}
