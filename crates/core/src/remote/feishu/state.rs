//! What sync keeps of Feishu (docs/design/feishu-sync.md §4.6, §6): this device's own
//! (bases, the node map, the journal of a write under way) in `.quiet/local/<device id>/feishu/`
//! of the library, never synced; what every device needs to agree on (which folder goes with
//! which node, which file with which document) in the library's metadata ([`PageLink`],
//! [`Connection`]: the caller keeps them in Meta, every field `#[serde(default)]`); and what the
//! interface shows ([`FeishuStatus`]).
//!
//! On disk, one folder per connection: `<key>/tree.json` (the node map) and `<key>/docs/<doc
//! id>.json` (one document's base and journal), each written whole through a temporary file.

pub use crate::feishu_link::{Connection, PageLink, SavedParent};
use super::{Anchor, BlockId, Error, NodeKind, Op, Parent, Result, Revision};
use crate::vfs::{self, PathExt};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

// ------------------------------------------------------------ one document

/// Feishu as it was at the last sync that went through.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Base {
    pub revision: Revision,
    /// Feishu's XML with its block ids, as fetched after the last write.
    pub xml: String,
    /// Media token → the local file it came down as or went up from (§6.4).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub assets: BTreeMap<String, String>,
}

/// One document's sync state on this device.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DocState {
    /// The Feishu document (docx id).
    pub doc: String,
    #[serde(default)]
    pub base: Option<Base>,
    /// The local file as the last sync left it (DocxXML): unchanged here and on Feishu, nothing to do.
    #[serde(default)]
    pub local: Option<String>,
    /// Blocks that conflicted, held back from Feishu until the person picks on the bar (§6.5).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<Held>,
    /// A write sent and not yet known to have landed: replayed with its token first thing.
    #[serde(default)]
    pub pending: Option<Pending>,
    /// A conflict found by a round that didn't finish: handed over by the next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<super::super::cloud::conflict::Conflict>,
    /// When it last synced (milliseconds since 1970).
    #[serde(default)]
    pub synced_at: u64,
    /// The document's boards on Feishu (L6), in the order the last sync met them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub boards: Vec<BoardLink>,
    /// @文档 and links the last push couldn't point at a Feishu document (a page without its
    /// node yet): the document goes again once one of them has its node.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unmapped: Vec<String>,
    /// Feishu's document was made here for the page and no round has settled it yet: what it holds
    /// is (some of) this device's own first write, never someone's edit, so the file goes as it is
    /// and nothing of Feishu's copy (images as Feishu stores them, what the lens can't hold) comes back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fresh: bool,
}

/// A board of the document and the Feishu whiteboard it syncs with.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BoardLink {
    /// The whiteboard's token (as in `<whiteboard token>`).
    pub token: String,
    /// The board sync's base ([`super::board::State`]).
    #[serde(default)]
    pub state: super::board::State,
    /// The local board as the last sync left it ([`super::engine::board_key`]): found again by it.
    #[serde(default)]
    pub seen: String,
}

impl DocState {
    pub fn new(doc: &str) -> Self { DocState { doc: doc.into(), ..Default::default() } }
}

/// A conflict whose blocks stay ours here and theirs on Feishu: `ours` is what the local file
/// has there (DocxXML blocks, or the title line when `head`), `theirs` what Feishu has.
/// While the file still has `ours`, each push puts `theirs` in its place; once it doesn't (the
/// person picked, or edited it), the hold goes. Where ours removed what theirs changed, `ours`
/// is empty and the place is the block before it (`after`, none: the first) among the children
/// of the block whose own content is `parent` (none: the document's own blocks).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub ours: String,
    pub theirs: String,
    #[serde(default)]
    pub head: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

/// A write under way ([`DocState::pending`]): the ops worked out against `base`, the token
/// that makes sending them again harmless, and the document they make.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    pub token: String,
    pub base: Revision,
    pub ops: Vec<SavedOp>,
    /// Feishu's XML with ids at `base`: what the ops make of it is the base once they land.
    #[serde(default)]
    pub theirs: String,
}

/// [`Anchor`] as saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "at", content = "block", rename_all = "lowercase")]
pub enum SavedAnchor { After(BlockId), Start(BlockId), End(BlockId) }

/// [`Op`] as saved in the journal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SavedOp {
    Insert { at: SavedAnchor, xml: String },
    Replace { first: BlockId, last: BlockId, xml: String },
    EditText { block: BlockId, xml: String },
    Move { to: SavedAnchor, blocks: Vec<BlockId> },
    Delete { first: BlockId, last: BlockId },
    SetAttrs { block: BlockId, attrs: Vec<(String, String)> },
}

impl From<&Anchor> for SavedAnchor {
    fn from(a: &Anchor) -> Self { match a { Anchor::After(b) => SavedAnchor::After(b.clone()), Anchor::Start(b) => SavedAnchor::Start(b.clone()), Anchor::End(b) => SavedAnchor::End(b.clone()) } }
}
impl From<&SavedAnchor> for Anchor {
    fn from(a: &SavedAnchor) -> Self { match a { SavedAnchor::After(b) => Anchor::After(b.clone()), SavedAnchor::Start(b) => Anchor::Start(b.clone()), SavedAnchor::End(b) => Anchor::End(b.clone()) } }
}
impl From<&Op> for SavedOp {
    fn from(o: &Op) -> Self {
        match o {
            Op::Insert { at, xml } => SavedOp::Insert { at: at.into(), xml: xml.clone() },
            Op::Replace { first, last, xml } => SavedOp::Replace { first: first.clone(), last: last.clone(), xml: xml.clone() },
            Op::EditText { block, xml } => SavedOp::EditText { block: block.clone(), xml: xml.clone() },
            Op::Move { to, blocks } => SavedOp::Move { to: to.into(), blocks: blocks.clone() },
            Op::Delete { first, last } => SavedOp::Delete { first: first.clone(), last: last.clone() },
            Op::SetAttrs { block, attrs } => SavedOp::SetAttrs { block: block.clone(), attrs: attrs.clone() },
        }
    }
}
impl From<&SavedOp> for Op {
    fn from(o: &SavedOp) -> Self {
        match o {
            SavedOp::Insert { at, xml } => Op::Insert { at: at.into(), xml: xml.clone() },
            SavedOp::Replace { first, last, xml } => Op::Replace { first: first.clone(), last: last.clone(), xml: xml.clone() },
            SavedOp::EditText { block, xml } => Op::EditText { block: block.clone(), xml: xml.clone() },
            SavedOp::Move { to, blocks } => Op::Move { to: to.into(), blocks: blocks.clone() },
            SavedOp::Delete { first, last } => Op::Delete { first: first.clone(), last: last.clone() },
            SavedOp::SetAttrs { block, attrs } => Op::SetAttrs { block: block.clone(), attrs: attrs.clone() },
        }
    }
}

// ------------------------------------------------------------ a tree


impl From<&Parent> for SavedParent {
    fn from(p: &Parent) -> Self { match p { Parent::Folder(t) => SavedParent::Folder { token: t.clone() }, Parent::Wiki { space, node } => SavedParent::Wiki { space: space.clone(), node: node.clone() } } }
}
impl From<&SavedParent> for Parent {
    fn from(p: &SavedParent) -> Self { match p { SavedParent::Folder { token } => Parent::Folder(token.clone()), SavedParent::Wiki { space, node } => Parent::Wiki { space: space.clone(), node: node.clone() } } }
}

/// One node as both sides had it at the last sync of the tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeBase {
    /// The document behind it.
    pub obj: String,
    pub kind: NodeKind,
    pub title: String,
    /// Its parent node ("" = the top of the connection).
    pub parent: String,
    /// Feishu's `obj_edit_time` then.
    pub edited: u64,
    /// The local page's id ([`super::engine::Page::id`]).
    pub page: String,
    /// The local page's parent page then ("" = the folder itself).
    #[serde(default)]
    pub page_parent: String,
    #[serde(default)]
    pub page_title: String,
    /// The local page's modification stamp then.
    #[serde(default)]
    pub modified: u128,
}

/// A folder's sync with a node tree, on this device.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeState {
    /// The 「从 Quiet 删除」 node, once made.
    #[serde(default)]
    pub trash: Option<String>,
    /// Node token → what both sides had.
    #[serde(default)]
    pub nodes: BTreeMap<String, NodeBase>,
    #[serde(default)]
    pub synced_at: u64,
}

// ------------------------------------------------------------ shared with the other devices



// ------------------------------------------------------------ on disk

/// Where this device keeps a connection's state: `<library>/.quiet/local/<device>/feishu/<key>/`.
#[derive(Clone, Debug)]
pub struct StateDir(pub PathBuf);

fn local(p: &Path, e: impl std::fmt::Display) -> Error { Error::Local(format!("{}: {e}", p.display())) }

fn load<T: Default + for<'a> Deserialize<'a>>(p: &Path) -> Result<T> {
    match vfs::read(p) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| local(p, e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(local(p, e)),
    }
}

fn save<T: Serialize>(p: &Path, v: &T) -> Result<()> {
    if let Some(d) = p.parent() { vfs::create_dir_all(d).map_err(|e| local(d, e))? }
    let bytes = serde_json::to_vec_pretty(v).map_err(|e| local(p, e))?;
    if vfs::read(p).is_ok_and(|b| b == bytes) { return Ok(()) }
    crate::disk::write_atomic(p, &bytes).map_err(|e| local(p, e))
}

/// A file name for an id from Feishu or a connection key: what can't be in a name goes.
fn name(id: &str) -> String { id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect() }

impl StateDir {
    /// The connection `key`'s folder in `library` for device `device`.
    pub fn new(library: &Path, device: &str, key: &str) -> Self { StateDir(crate::library_paths::quiet_dir(library).join("local").join(name(device)).join("feishu").join(name(key))) }
    pub fn tree(&self) -> Result<TreeState> { load(&self.0.join("tree.json")) }
    pub fn save_tree(&self, t: &TreeState) -> Result<()> { save(&self.0.join("tree.json"), t) }
    fn doc_path(&self, doc: &str) -> PathBuf { self.0.join("docs").join(format!("{}.json", name(doc))) }
    /// A document's state, a fresh one when there is none.
    pub fn doc(&self, doc: &str) -> Result<DocState> {
        let mut s: DocState = load(&self.doc_path(doc))?;
        if s.doc.is_empty() { s.doc = doc.into() }
        Ok(s)
    }
    pub fn save_doc(&self, s: &DocState) -> Result<()> { save(&self.doc_path(&s.doc), s) }
    /// Nodes being pulled (token → parent page, title) until their page is linked: stopped in
    /// between (quit, a crash), the page is there unlinked, to take back rather than push as new.
    pub fn pulling(&self) -> Result<BTreeMap<String, (String, String)>> { load(&self.0.join("pulling.json")) }
    pub fn save_pulling(&self, m: &BTreeMap<String, (String, String)>) -> Result<()> {
        let p = self.0.join("pulling.json");
        if !m.is_empty() { return save(&p, m) }
        if p.fs_exists() { vfs::remove_file(&p).map_err(|e| local(&p, e))? }
        Ok(())
    }
    pub fn forget_doc(&self, doc: &str) -> Result<()> {
        let p = self.doc_path(doc);
        if p.fs_exists() { vfs::remove_file(&p).map_err(|e| local(&p, e))? }
        Ok(())
    }
    /// Everything this device kept of the connection (unlinking).
    pub fn forget(&self) -> Result<()> {
        if self.0.fs_exists() { vfs::remove_dir_all(&self.0).map_err(|e| local(&self.0, e))? }
        Ok(())
    }
}

/// Where sync keeps a document's state: [`StateDir`] on disk, or anything a test gives.
pub trait Keep {
    fn doc(&self, doc: &str) -> Result<DocState>;
    fn save_doc(&self, s: &DocState) -> Result<()>;
}

impl Keep for StateDir {
    fn doc(&self, doc: &str) -> Result<DocState> { StateDir::doc(self, doc) }
    fn save_doc(&self, s: &DocState) -> Result<()> { StateDir::save_doc(self, s) }
}

// ------------------------------------------------------------ what the interface shows

/// What Feishu sync tells the interface (L5): one [`FeishuStatus`], replaced whole whenever
/// something changes, as [`super::super::cloud::status::CloudStatus`] is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeishuStatus {
    /// Signed in as whom; None: not connected.
    #[serde(default)]
    pub account: Option<super::Link>,
    pub connections: Vec<ConnectionStatus>,
}

/// One folder or document connected to Feishu.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionStatus {
    /// The connection's key and what it is called here (the folder's or document's name).
    pub key: String,
    pub name: String,
    /// Where it is on Feishu, to open it there.
    #[serde(default)]
    pub url: String,
    pub state: SyncState,
    /// Conflict records waiting for the person (the same bars as cloud sync's, from 飞书).
    #[serde(default)]
    pub conflicts: usize,
    /// What Feishu can't hold of the documents (the lens's losses and Feishu's own warnings), listed once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub losses: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SyncState {
    /// Not connected.
    #[default]
    Off,
    /// Up to date as of `at` (milliseconds since 1970).
    Synced { at: u64 },
    /// `done` of `total` documents; `wait`: held back by Feishu's rate limit until then (Unix seconds).
    Syncing { done: u64, total: u64, #[serde(default)] wait: Option<u64> },
    /// No network: edits stay here and go up when it's back.
    Offline,
    /// Stopped until the person does something.
    Attention(Reason),
}

/// Why a connection needs the person: one sentence and one button each.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Reason {
    /// The sign-in ran out or was revoked (§4.5): 重新连接飞书. Edits here are kept and go up after.
    SignIn,
    /// The account may read but not edit it: syncs one way, Feishu → here.
    ReadOnly,
    /// The document or node is gone or hidden from this account.
    Gone,
    /// Feishu refused what was sent (too large, too deep): those blocks are listed, the rest synced.
    Unsyncable { items: Vec<String> },
    /// Feishu speaks a newer protocol: update Quiet.
    Upgrade,
    /// The folder can't be read or written here.
    Local { message: String },
    Other { message: String },
}

impl SyncState {
    /// What a failed round leaves the connection showing.
    pub fn of_error(e: &Error) -> SyncState {
        match e {
            Error::Offline(_) => SyncState::Offline,
            Error::Auth(_) => SyncState::Attention(Reason::SignIn),
            Error::NotFound(_) => SyncState::Attention(Reason::Gone),
            Error::RateLimited { reset } => SyncState::Syncing { done: 0, total: 0, wait: Some(reset.unwrap_or(0)) },
            Error::Upgrade => SyncState::Attention(Reason::Upgrade),
            Error::Local(m) => SyncState::Attention(Reason::Local { message: m.clone() }),
            Error::Quota(m) => SyncState::Attention(Reason::Unsyncable { items: vec![m.clone()] }),
            Error::Rejected => SyncState::Syncing { done: 0, total: 0, wait: None },
            Error::Other(m) | Error::Locked(m) => SyncState::Attention(Reason::Other { message: m.clone() }),
        }
    }
}
