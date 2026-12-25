//! 数据表 in sync (L7, docs/design/feishu-sync.md §5.3): the content goes both ways through
//! [`table_sync`], the documents and the tree only say which file goes with which 多维表格.
//!
//! - A page's `<datatable src>` and a Feishu document's embedded `<bitable token table-id>`: a
//!   file new to Feishu gets a base embedded at the end of the document (`TableSync::embed`),
//!   put in the document's base there too, so the merge after sees ours moved it where the page
//!   has it; Feishu's form of a linked one lifts back to the local block (the lens's
//!   `Env::data_table`), a new one comes down as a file in `.assets/` and a 数据表 block on it.
//! - A table file of the folder and a 多维表格 node: made on the other side when new
//!   ([`create_base_node`], or a file through `Pages::create_table`), synced when either changed.
//!
//! Which file goes with which app is kept in `<dir>/tables/links.json` (embedded ones, by
//! `src`) and in the tree's node map (table pages); each app's own state beside it
//! (`table_sync::load_state`).

use super::*;
use super::super::bitable::{self, FeishuBase};
use super::super::table_sync::{self, BaseState};
use crate::table::{Base as Tables, TableRef};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

/// Feishu's 多维表格, for the library's 数据表.
#[derive(Clone, Copy)]
pub struct TableSync<'a> {
    pub feishu: &'a dyn FeishuBase,
    /// The library's folder: a 数据表 block's `src` is relative to it.
    pub root: &'a Path,
    /// Where this device keeps what it knows of each app.
    pub dir: &'a Path,
    /// A new base embedded at the end of document `doc`: (block, app, table) (`bitable::embed(api, doc, doc, -1)`).
    pub embed: &'a dyn Fn(&str) -> Result<(String, String, String)>,
    /// A new 多维表格 node under `parent` titled `title` ([`create_base_node`]).
    pub create: &'a dyn Fn(&Parent, &str, &str) -> Result<Node>,
    pub options: table_sync::Options,
}

/// A new 多维表格 node under `parent` ("" = the top of `root`) titled `title`: a wiki node, or an
/// app in the drive folder.
pub fn create_base_node(api: &super::super::api::Api, root: &Parent, parent: &str, title: &str) -> Result<Node> {
    let web = api.brand.open().replace("open.", "");
    let edited = api.clock.unix();
    match root {
        Parent::Wiki { space, node } => {
            let (token, app) = bitable::create_in_wiki(api, space, if parent.is_empty() { node } else { parent }, title)?;
            Ok(Node { url: format!("{web}/wiki/{token}"), token, obj: app, kind: NodeKind::Bitable, title: title.into(), parent: parent.into(), has_child: false, edited })
        }
        Parent::Folder(f) => {
            let app = bitable::create_app(api, if parent.is_empty() { f } else { parent }, title)?;
            Ok(Node { url: format!("{web}/base/{app}"), token: app.clone(), obj: app, kind: NodeKind::Bitable, title: title.into(), parent: parent.into(), has_child: false, edited })
        }
    }
}

fn links_path(dir: &Path) -> PathBuf { dir.join("tables").join("links.json") }

/// Embedded bases: the file (`src`) → its app.
pub(super) fn links(dir: &Path) -> Result<BTreeMap<String, String>> {
    let p = links_path(dir);
    match crate::vfs::read(&p) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| Error::Local(format!("{}: {e}", p.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(Error::Local(format!("{}: {e}", p.display()))),
    }
}

fn save_links(dir: &Path, l: &BTreeMap<String, String>) -> Result<()> {
    let p = links_path(dir);
    let local = |e: &dyn std::fmt::Display| Error::Local(format!("{}: {e}", p.display()));
    if let Some(d) = p.parent() { crate::vfs::create_dir_all(d).map_err(|e| local(&e))? }
    crate::disk::write_atomic(&p, &serde_json::to_vec_pretty(l).map_err(|e| local(&e))?).map_err(|e| local(&e))
}

/// The apps synced already this round (a tree's documents share one).
pub(super) type Done = RefCell<BTreeSet<String>>;

/// One round of the file at `path` with `app`, once a round; whether the file changed.
pub(super) fn sync_app(ts: &TableSync, assets: Option<&dyn LocalAssets>, path: &Path, app: &str, done: &Done, tally: &mut TableTally) -> Result<bool> {
    if !done.borrow_mut().insert(app.to_string()) { return Ok(false) }
    if let Some(d) = path.parent() { crate::vfs::create_dir_all(d).map_err(|e| Error::Local(format!("{}: {e}", d.display())))? }
    let o = table_sync::sync_file(ts.feishu, assets, path, ts.dir, app, &ts.options)?;
    tally.synced += 1;
    tally.conflicts += o.conflicts.len();
    tally.losses.extend(o.losses.iter().map(|l| format!("{}: {}", l.what, l.why)));
    Ok(o.changed())
}

/// [`sync_app`], an error that isn't the round's a warning.
fn sync_or_warn(ts: &TableSync, assets: Option<&dyn LocalAssets>, path: &Path, app: &str, done: &Done, tally: &mut TableTally, warnings: &mut Vec<String>) -> Result<bool> {
    match sync_app(ts, assets, path, app, done, tally) {
        Ok(c) => Ok(c),
        Err(e) if fatal(&e) => Err(e),
        Err(e) => { warnings.push(format!("数据表没能同步: {e}")); Ok(false) }
    }
}

fn load(ts: &TableSync, src: &str, app: &str) -> Option<(BaseState, Tables)> {
    let st = table_sync::load_state(ts.dir, app).ok()?;
    let base = crate::table::sqlite::load(&crate::library_paths::source_in(&ts.root, src)).ok()?;
    Some((st, base))
}

/// A document's 数据表 this round: which app and table each shows, and Feishu's own form of
/// each embedded base it holds.
#[derive(Default)]
pub(super) struct DocTables {
    links: BTreeMap<String, String>,
    /// (src, table shown) → (app, Feishu's table).
    refs: HashMap<(String, Option<String>), (String, String)>,
    /// (app, table) → the block as Feishu's XML has it.
    feishu: HashMap<(String, String), Block>,
}

/// The `<bitable>` block Feishu writes for `table` of `app` (its attributes in its order).
fn bitable_block(app: &str, table: &str) -> Block {
    let xml = format!("<bitable table-id=\"{}\" token=\"{}\"></bitable>", crate::docxml::esc_attr(table), crate::docxml::esc_attr(app));
    Block::new(BlockKind::Raw { tag: "bitable".into(), xml }, RichText::default())
}

fn embedded_in(b: &Block) -> Option<(String, String)> {
    match &b.kind { BlockKind::Raw { tag, xml } if tag == "bitable" => bitable::embedded(xml), _ => None }
}

fn each_table(blocks: &[Block], f: &mut dyn FnMut(&TableRef)) {
    for b in blocks { if let BlockKind::DataTable(r) = &b.kind { f(r) } each_table(&b.children, f) }
}

/// A document's 数据表 before the round has looked at it: the links only.
pub(super) fn doc_tables(ts: &TableSync) -> Result<DocTables> { Ok(DocTables { links: links(ts.dir)?, ..Default::default() }) }

impl DocTables {
    /// The block a 数据表 is on Feishu: Feishu's own when the document holds it.
    pub(super) fn block(&self, r: &TableRef) -> Option<Block> {
        let k = self.refs.get(&(r.src.clone(), r.table.clone()))?;
        Some(self.feishu.get(k).cloned().unwrap_or_else(|| bitable_block(&k.0, &k.1)))
    }

    /// Feishu's embedded bases in `doc`, as it writes them.
    pub(super) fn saw(&mut self, doc: &Document) {
        fn walk(bs: &[Block], out: &mut HashMap<(String, String), Block>) { for b in bs { if let Some(k) = embedded_in(b) { out.entry(k).or_insert_with(|| b.clone()); } walk(&b.children, out) } }
        walk(&doc.blocks, &mut self.feishu);
    }

    fn note(&mut self, ts: &TableSync, r: &TableRef, app: &str) {
        let Some((st, base)) = load(ts, &r.src, app) else { return };
        if let Some(k) = table_sync::block_for(&st, &base, r).and_then(|b| embedded_in(&b)) { self.refs.insert((r.src.clone(), r.table.clone()), k); }
    }
}

/// Before a document's round: each 数据表 of `ours` synced with its app, those new to Feishu
/// embedded at the end of `doc` (and in the base there: whether any was).
#[allow(clippy::too_many_arguments)]
pub(super) fn prepare(ts: &TableSync, assets: Option<&dyn LocalAssets>, doc: &str, ours: Option<&Document>, st: &mut DocState, done: &Done, tally: &mut TableTally, warnings: &mut Vec<String>) -> Result<(DocTables, bool)> {
    let mut dt = doc_tables(ts)?;
    let mut refs = vec![];
    if let Some(d) = ours { each_table(&d.blocks, &mut |r| refs.push(r.clone())) }
    let mut embedded = false;
    for r in refs {
        let path = crate::library_paths::source_in(&ts.root, &r.src);
        if !path.exists() { continue }
        let app = match dt.links.get(&r.src) {
            Some(a) => a.clone(),
            None => {
                let (block, app, table) = match (ts.embed)(doc) { Ok(x) => x, Err(e) if fatal(&e) => return Err(e), Err(e) => { warnings.push(format!("数据表没能放进飞书文档: {e}")); continue } };
                dt.links.insert(r.src.clone(), app.clone());
                save_links(ts.dir, &dt.links)?;
                if let Some(b) = &mut st.base && let Ok(t) = read_tagged(&b.xml) {
                    let mut l = Live::new(t);
                    let BlockKind::Raw { xml, .. } = bitable_block(&app, &table).kind else { unreachable!() };
                    if l.apply(&[Op::Insert { at: Anchor::End(l.doc_id.clone()), xml }], &mut || block.clone()).is_ok() { b.xml = l.xml(); embedded = true }
                }
                app
            }
        };
        sync_or_warn(ts, assets, &path, &app, done, tally, warnings)?;
        dt.note(ts, &r, &app);
    }
    Ok((dt, embedded))
}

/// Feishu's embedded bases in `doc` that didn't lift back to a local block, as 数据表 blocks:
/// a linked app on its file; a new one (`pull`) first comes down as `.assets/<app>.sqlite`.
#[allow(clippy::too_many_arguments)]
pub(super) fn lift(ts: &TableSync, assets: Option<&dyn LocalAssets>, doc: &mut Document, dt: &mut DocTables, pull: bool, done: &Done, tally: &mut TableTally, warnings: &mut Vec<String>) -> Result<()> {
    fn walk(bs: &mut [Block], f: &mut dyn FnMut(&mut Block) -> Result<()>) -> Result<()> { for b in bs { f(b)?; walk(&mut b.children, f)? } Ok(()) }
    walk(&mut doc.blocks, &mut |b| {
        let Some((app, table)) = embedded_in(b) else { return Ok(()) };
        let src = match dt.links.iter().find(|(_, a)| **a == app) {
            Some((s, _)) => s.clone(),
            None if pull => {
                let src = format!(".assets/feishu-{}.sqlite", app.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect::<String>());
                let path = crate::library_paths::source_in(&ts.root, &src);
                if path.exists() { sync_or_warn(ts, assets, &path, &app, done, tally, warnings)?; }
                else {
                    if let Some(d) = path.parent() { crate::vfs::create_dir_all(d).map_err(|e| Error::Local(format!("{}: {e}", d.display())))? }
                    match table_sync::pull_new(ts.feishu, assets, &path, ts.dir, &app, &ts.options) {
                        Ok(o) => { done.borrow_mut().insert(app.clone()); tally.synced += 1; tally.losses.extend(o.losses.iter().map(|l| format!("{}: {}", l.what, l.why))) }
                        Err(e) if fatal(&e) => return Err(e),
                        Err(e) => { warnings.push(format!("飞书的多维表格没能拉下来: {e}")); return Ok(()) }
                    }
                }
                dt.links.insert(src.clone(), app.clone());
                save_links(ts.dir, &dt.links)?;
                src
            }
            None => return Ok(()),
        };
        let Some((st, base)) = load(ts, &src, &app) else { return Ok(()) };
        let r = table_sync::table_ref_for(&st, &base, &src, &table);
        dt.refs.insert((r.src.clone(), r.table.clone()), (app, table));
        b.kind = BlockKind::DataTable(r);
        Ok(())
    })
}

/// After a tree's round: every embedded base not synced yet.
pub(super) fn sync_rest(ts: &TableSync, assets: Option<&dyn LocalAssets>, done: &Done, tally: &mut TableTally, warnings: &mut Vec<String>) -> Result<()> {
    for (src, app) in links(ts.dir)? {
        let path = crate::library_paths::source_in(&ts.root, &src);
        if path.exists() { sync_or_warn(ts, assets, &path, &app, done, tally, warnings)?; }
    }
    Ok(())
}

/// A table page made here for Feishu's new 多维表格 node `n`; None: the folder has no table pages.
pub(super) fn pull_node(ts: &TableSync, assets: Option<&dyn LocalAssets>, pages: &dyn Pages, n: &Node, parent: &str, done: &Done, tally: &mut TableTally) -> Result<Option<String>> {
    let mut st = BaseState::new(&n.obj);
    let mut base = Tables::default();
    let o = table_sync::sync_base(ts.feishu, assets, &mut base, &mut st, &ts.options)?;
    let Some((id, _)) = pages.create_table(parent, &n.title, &base)? else { return Ok(None) };
    table_sync::save_state(ts.dir, &st)?;
    done.borrow_mut().insert(n.obj.clone());
    tally.synced += 1;
    tally.losses.extend(o.losses.iter().map(|l| format!("{}: {}", l.what, l.why)));
    Ok(Some(id))
}

/// A 多维表格 node made on Feishu for the table page `p`, its link saved at once, the file pushed.
#[allow(clippy::too_many_arguments)]
pub(super) fn push_page(ts: &TableSync, assets: Option<&dyn LocalAssets>, pages: &dyn Pages, root: &Parent, p: &Page, path: &Path, parent: &str, done: &Done, tally: &mut TableTally) -> Result<Node> {
    let node = (ts.create)(root, parent, &p.title)?;
    pages.set_link(&p.id, Some(&link_of(&node)))?;
    let _ = std::fs::remove_file(table_sync::state_path(ts.dir, &node.obj));
    sync_app(ts, assets, path, &node.obj, done, tally)?;
    Ok(node)
}
