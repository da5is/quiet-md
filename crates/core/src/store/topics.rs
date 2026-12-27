//! A topic page's own data (docs/design/obsidian-vault.md, 5.1): what this computer remembers of how
//! each is listed and of the page an ambiguous link was said to mean (`topics.json`, with Quiet's
//! files about the vault, never in a note), and the sections it shows, read on another thread.

use super::*;
use crate::model::{Block, BlockKind, EmbedTarget};
use crate::sections::{Found, ScopeKey};
use crate::topic_list::View;
use std::sync::Arc;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Kept {
    /// By topic page.
    views: BTreeMap<String, View>,
    /// By the page a link is in, then its name (`link_index::choice_key`): the page meant. All by id.
    pub(super) links: BTreeMap<String, BTreeMap<String, String>>,
    /// What a newer build keeps here.
    #[serde(flatten)]
    rest: serde_json::Map<String, serde_json::Value>,
}

pub(super) fn read(file: &Path) -> Kept { reread(file).unwrap_or_default() }

/// Sections of one page, asked for by what `sections` calls them.
#[derive(Clone, Debug)]
pub struct Want { pub page: String, pub keys: Vec<ScopeKey> }

/// A section as its page has it.
#[derive(Clone, Debug)]
pub struct Section {
    pub blocks: Vec<Block>,
    /// What it says, in lower case, for a filter's words.
    pub text: Arc<str>,
    /// The pages its `![[…]]`s show, by name: their ids.
    pub embeds: HashMap<String, Option<String>>,
}

/// `Want`s read and cut out of their pages, on another thread.
pub struct SectionsJob { store: Store, wants: Vec<Want> }

impl SectionsJob {
    /// For each `Want`, its sections in the order asked: None for one that is not to be told in the
    /// page as it is now (changed since the index was made; the page gone or not to be read).
    pub fn run(self) -> Vec<Vec<Option<Section>>> {
        self.wants.iter().map(|w| {
            let Ok(doc) = self.store.load(&w.page) else { return vec![None; w.keys.len()] };
            w.keys.iter().map(|k| {
                let Found::One(at) = crate::sections::find(&doc, k) else { return None };
                let part = Document { blocks: at.blocks(&doc)?.to_vec(), ..Default::default() };
                Some(self.store.shown_apart(&w.page, part))
            }).collect()
        }).collect()
    }
}

impl Store {
    /// `part` of page `page` as it shows outside it: what the page keeps folded unfolded, and the comments' marks left
    /// there with the comments.
    pub(super) fn shown_apart(&self, page: &str, mut part: Document) -> Section {
        part.for_each_block_mut(|b| b.folded = false);
        crate::comments::strip(&mut part, |_| true);
        let mut embeds = HashMap::new();
        part.for_each_block(|b| if matches!(b.kind, BlockKind::Embed { .. }) && let Some(EmbedTarget::Wiki(n)) = b.embed_target() {
            embeds.entry(n.to_string()).or_insert_with(|| self.page_meant(page, n));
        });
        Section { text: part.plain_text().to_lowercase().into(), blocks: part.blocks, embeds }
    }

    pub(super) fn topics_file(&self) -> PathBuf { self.internal().join("topics.json") }

    /// How topic page `id` is listed; the default for one never set otherwise.
    pub fn topic_view(&self, id: &str) -> View { read(&self.topics_file()).views.remove(id).unwrap_or_default() }

    pub fn set_topic_view(&self, id: &str, view: &View) -> Result<()> {
        self.edit_topics(|k| if *view == View::default() { k.views.remove(id); } else { k.views.insert(id.to_string(), view.clone()); })
    }

    /// The page the ambiguous link `target` in page `source` means from now on (`to`, by id), or
    /// None: it is asked about again. Nothing is written in the vault.
    pub fn choose_link(&self, source: &str, target: &str, to: Option<&str>) -> Result<()> {
        let name = crate::link_index::choice_key(target);
        self.edit_topics(|k| {
            let of = k.links.entry(source.to_string()).or_default();
            match to { Some(t) => { of.insert(name, t.to_string()); } None => { of.remove(&name); } }
            if of.is_empty() { k.links.remove(source); }
        })
    }

    fn edit_topics(&self, f: impl FnOnce(&mut Kept)) -> Result<()> {
        let file = self.topics_file();
        // (a file that can't be read is not taken for none, nor one that isn't ours to read written over)
        let mut k: Kept = match crate::disk::text_if_there(&file)? { Some(t) => serde_json::from_str(&t)?, None => Kept::default() };
        f(&mut k);
        write_atomic(&file, &serde_json::to_vec_pretty(&k)?)
    }

    /// Everything sent to page `id`, newest first, and its sections to read on another thread, in that order (`Want` by `Want`).
    pub fn sent_job(&mut self, id: &str) -> Option<(Vec<crate::link_index::Card>, SectionsJob)> {
        let t = self.topic(id)?;
        let mut wants: Vec<Want> = vec![];
        let cards: Vec<_> = t.topic.routed.into_iter().filter(|c| {
            let Some(page) = t.ids.get(&c.source) else { return false };
            match wants.last_mut() { Some(w) if w.page == *page => w.keys.push(c.route.scope.clone()), _ => wants.push(Want { page: page.clone(), keys: vec![c.route.scope.clone()] }) }
            true
        }).collect();
        Some((cards, self.sections_job(wants)))
    }

    /// `wants`, to read on another thread. Only what these pages are goes along, not the whole library.
    pub fn sections_job(&self, wants: Vec<Want>) -> SectionsJob {
        SectionsJob { store: self.only(wants.iter().map(|w| w.page.as_str())), wants }
    }

    /// This library with only pages `ids` in it, to read them on another thread.
    pub(super) fn only<'a>(&self, ids: impl Iterator<Item = &'a str>) -> Store {
        let mut store = self.bare();
        store.index = ids.filter_map(|id| Some((id.to_string(), self.index.get(id)?.clone()))).collect();
        store.links = self.links.clone();
        store
    }
}
