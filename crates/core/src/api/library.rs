//! A library on disk: documents and folders (`store`), top-level folders, pins, what a folder shows,
//! where pictures and attachments go, history versions, who wrote what, the guides. Item by item.

pub use crate::doc_kind::DocKind;
pub use crate::store::{Entry, InfoRow, Store};

pub mod doc_stats { pub use crate::doc_stats::{char_count, created, doc_text, word_count}; }
pub mod guides { pub use crate::guides::{files, folder_name}; }
pub mod library_paths { pub use crate::library_paths::{ASSETS, FORMAT, INTERNAL, apart, asset_path, assets_in, file_name_for, flat_at, format_file, is_assets_dir, place, quiet_dir, source_in}; }
pub mod pins { pub use crate::pins::{keys_for, sorted, top_key}; }
pub mod search { pub use crate::search::{Index, SearchOptions, pick_tag, tag_counts, tag_line, tag_prefix}; }
pub mod shown { pub use crate::shown::{Survey, skips_dir, survey}; }
pub mod store { pub use crate::store::{Entry, InfoRow, Locked, PageWidth, Place, Store, TRASH_DAYS, TrashEntry}; }
pub mod top_folders { pub use crate::top_folders::{AddError, RenameError, TopFolder, TopFolderEntry, TopFolders}; }
pub mod versions { pub use crate::versions::{Version, clamp_limit}; }
pub mod writers { pub use crate::writers::parse; }

use crate::search::{Index, SearchOptions};
use crate::vfs;
use std::ops::Range;
use std::path::{Path, PathBuf};

// ---- 搜索

/// Where the editor finds a body hit (`crate::search::hit_anchor`): the term, the line it is on, which of them.
#[derive(Clone, Debug, PartialEq)]
pub struct Anchor { pub term: String, pub line: String, pub nth: usize }

/// A further hit on a later line (#467): its line, what to mark (bytes), where it opens.
#[derive(Clone, Debug, PartialEq)]
pub struct HitLine { pub text: String, pub marks: Vec<Range<usize>>, pub anchor: Option<Anchor> }

/// A page `search` found: `in_body` (else its title), the summary and what to mark in it (bytes, "" for
/// none), up to three further lines, where it opens (its first body hit), the page's tags.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub id: String, pub title: String, pub icon: Option<String>, pub in_body: bool,
    pub snippet: String, pub marks: Vec<Range<usize>>, pub lines: Vec<HitLine>, pub anchor: Option<Anchor>, pub tags: Vec<String>,
}

fn anchor(a: Option<(String, String, usize)>) -> Option<Anchor> { a.map(|(term, line, nth)| Anchor { term, line, nth }) }

/// 搜索 as the desktop's dialog (src/search.rs over `search`): `raw` as typed, its terms each found in the
/// title (its 拼音, an alias) or the body, `tag:读书` / `#读书` and `key:value` (属性) narrowing; titles
/// first, then bodies, in list order; at most `limit`. `prop_keys`: every searched library's `prop_keys`
/// when several are searched as one (a `key:value` word is a filter where some page has that 属性).
pub fn search(store: &mut Store, index: &mut Index, raw: &str, limit: usize, opts: SearchOptions, prop_keys: Option<&[String]>) -> Vec<Hit> {
    use crate::search::{body_hit, hit_anchor, hit_line, snippet_folded};
    let q = if opts.case { raw.trim().to_string() } else { raw.trim().to_lowercase() };
    if q.is_empty() { return vec![] }
    let keys = prop_keys.map(|a| {
        let mut k: Vec<String> = a.iter().map(|s| s.to_lowercase()).collect();
        k.sort_unstable();
        k.dedup();
        std::rc::Rc::new(k)
    });
    let es = store.list();
    let hits = index.rows(&es, &q, opts, vec![], keys);
    let (rows, items) = (hits.rows.clone(), hits.items.clone());
    rows.iter().take(limit).map(|&i| {
        let (e, d) = (&es[i], &index.docs[i]);
        let in_body = body_hit(e, &q, opts);
        let (snippet, marks) = snippet_folded(&d.body, d.body_l(), &q, opts).unwrap_or_default();
        let lines = items.iter().filter_map(|&(j, at)| at.filter(|_| j == i)).map(|at| {
            let (text, marks) = hit_line(&e.body, at, &q, opts);
            HitLine { text, marks, anchor: anchor(hit_anchor(&e.body, at, &q, opts)) }
        }).collect();
        Hit { id: e.id.clone(), title: e.title.clone(), icon: e.icon.clone(), in_body, snippet, marks, lines,
            anchor: if in_body { anchor(hit_anchor(&e.body, 0, &q, opts)) } else { None }, tags: e.tags.clone() }
    }).collect()
}

/// The 属性 names this library's pages use (lowercase, sorted): `search`'s `prop_keys` when several
/// libraries are searched as one.
pub fn prop_keys(store: &mut Store, index: &mut Index) -> Vec<String> {
    let es = store.list();
    index.sync(&es);
    index.prop_keys.as_ref().clone()
}

/// Each page's tags (`#读书`, nested `读书/科幻`; a folder's 正文 is its folder's page), for the 标签 line
/// and `#…` completion over every top-level folder at once (`crate::search::tag_counts`, `crate::search::tag_line`).
pub fn page_tags(store: &mut Store) -> Vec<Vec<String>> {
    store.list().into_iter().filter(|e| e.note.is_none() && !e.tags.is_empty()).map(|e| e.tags).collect()
}

// ---- 反向引用

/// One line of a page that mentions another: its block (in `for_each_block` order, to open it there) and
/// its pieces, each a mention's target or none, the titles as the pages are named now.
#[derive(Clone, Debug, PartialEq)]
pub struct BacklinkLine { pub block: usize, pub parts: Vec<(String, Option<String>)> }
impl BacklinkLine { pub fn text(&self) -> String { self.parts.iter().map(|p| p.0.as_str()).collect() } }

/// A page pointing at another, with the lines that do.
#[derive(Clone, Debug, PartialEq)]
pub struct Backlink { pub id: String, pub title: String, pub icon: Option<String>, pub kind: DocKind, pub lines: Vec<BacklinkLine> }

/// 反向引用 (app.rs `sync_links`, editor/links.rs): the pages whose @文档 mentions, or whose 数据表 笔记
/// cells, point at `id`, in the library's order. Mentions are by id, so a renamed page is still found,
/// and the titles inside a line are the pages' titles now (what the mention saved when a page is gone).
pub fn backlinks(store: &mut Store, id: &str) -> Vec<Backlink> {
    let es = store.list();
    let titles: std::collections::HashMap<&str, &str> = es.iter().map(|e| (e.id.as_str(), e.title.as_str())).collect();
    es.iter().filter(|e| e.id != id).filter_map(|e| {
        let lines: Vec<BacklinkLine> = e.links.iter().filter(|l| l.target == id).map(|l| BacklinkLine { block: l.block,
            parts: l.line.iter().map(|(seg, link)| (link.as_deref().and_then(|t| titles.get(t)).map_or_else(|| seg.clone(), |t| t.to_string()), link.clone())).collect() }).collect();
        (!lines.is_empty()).then(|| Backlink { id: e.id.clone(), title: e.title.clone(), icon: e.icon.clone(), kind: store.kind(&e.id), lines })
    }).collect()
}

// ---- 新建

/// What `create` makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewKind { Doc, Markdown, Folder, Board, Table }

/// A new page in folder `parent` (None: the top), titled `title`. A 数据库 is the desktop's blank table
/// (`table::blank_base`): five 「文本 n」 columns, named in the interface's language, which the title is in
/// (「未命名数据库」, "Untitled database").
pub fn create(store: &mut Store, kind: NewKind, title: &str, parent: Option<&str>) -> anyhow::Result<String> {
    use crate::model::{Document, RichText};
    let doc = Document { title: RichText::plain(title), ..Default::default() };
    match kind {
        NewKind::Markdown => store.create_markdown_in(&Document { props: Some(String::new()), ..doc }, "", parent),
        NewKind::Folder => store.create_folder(title, parent),
        NewKind::Board => store.create_board_in(title, &Default::default(), parent),
        NewKind::Table => {
            let column = if title.is_ascii() { "Text" } else { "文本" };
            store.create_table_in(title, &crate::table_model::Base::blank_named(crate::time::now_ms() as i64, title, column), parent)
        }
        NewKind::Doc => store.create_from_in(&doc, parent),
    }
}

/// 斜杠菜单 › 数据库 (the desktop's editor/view.rs `new_table_file`): a blank table (`name`, five `column n`
/// columns) as `<uuid>.sqlite` in the library's assets; the src a 数据表 block names it by (from the
/// library's top, as the desktop's: `.assets/<uuid>.sqlite`).
pub fn new_table_asset(store: &Store, name: &str, column: &str) -> anyhow::Result<String> {
    let dir = crate::library_paths::assets_in(store.top_dir());
    vfs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.sqlite", uuid::Uuid::new_v4()));
    crate::table::sqlite::create(&path, &crate::table_model::Base::blank_named(crate::time::now_ms() as i64, name, column))?;
    crate::library_paths::name_in(&path, store.top_dir()).ok_or_else(|| anyhow::anyhow!("the assets are outside the library"))
}

/// The key that puts a new pin on top of 置顶 (app.rs `toggle_pin`): `keys`, the pins' `pin_order` in
/// 置顶's order (nones too), the first valid one the key goes before.
pub fn pin_top_key(keys: &[Option<String>]) -> String {
    use crate::order_key::{generate_key_between, validate_order_key};
    let first = keys.iter().flatten().find(|k| validate_order_key(k).is_ok()).map(String::as_str);
    generate_key_between(None, first).or_else(|_| generate_key_between(None, None)).unwrap_or_else(|_| "a0".into())
}

// ---- 瀑布流

/// A picture in a folder: from the top-level folder, its name, its size in pixels from its header (0
/// when unread), its times in seconds as `Meta`'s.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture { pub path: String, pub name: String, pub w: u32, pub h: u32, pub modified: u64, pub created: u64 }

/// More pictures than this in one listing stop the walk.
pub const PICTURES_AT_MOST: usize = 20_000;

/// 瀑布流's pictures: those in folder `folder` (None: the top-level folder) and, `deep` (显示子文件夹里的图片),
/// in the folders under it a library scan goes into (`crate::shown::skips_dir`, 12 deep, none starting with `.`),
/// at most `PICTURES_AT_MOST`; less those a page shows (its own, `Store::pictures_used`). In no order.
pub fn pictures(store: &mut Store, folder: Option<&str>, deep: bool) -> anyhow::Result<Vec<Picture>> {
    let dir = store.folder_dir(folder).ok_or_else(|| anyhow::anyhow!("not a folder"))?;
    let top = store.top_dir().to_path_buf();
    // a page's pictures are its own, not the folder's (the list read first: what the pages show)
    store.list();
    let used: std::collections::HashSet<PathBuf> = store.pictures_used().into_iter().map(|r| top.join(r)).collect();
    let mut out = vec![];
    walk_pictures(&dir, deep, 0, &mut out);
    Ok(out.into_iter().filter(|p| !used.contains(&p.0)).map(|(path, name, (w, h), modified, created)| {
        Picture { path: path.strip_prefix(&top).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default(), name, w, h, modified, created }
    }).collect())
}

type Size = (u32, u32);
/// Sizes read before, by file, with the length and time they were read at.
static SIZES: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, (u64, u64, Size)>>> = std::sync::Mutex::new(None);

/// A picture's pixel size from its header (`crate::picture::pixel_size`), more of it read for a JPEG whose frame
/// comes later; (0, 0) when unread. Remembered by its length and time.
pub fn picture_size(path: &Path, len: u64, modified: u64) -> Size {
    let seen = |s: &mut Option<std::collections::HashMap<PathBuf, (u64, u64, Size)>>| s.get_or_insert_with(Default::default).get(path).filter(|(l, t, _)| (*l, *t) == (len, modified)).map(|e| e.2);
    if let Some(size) = SIZES.lock().ok().and_then(|mut s| seen(&mut s)) { return size }
    let mut n = crate::picture::HEAD;
    let size = loop {
        let Ok(head) = vfs::read_head(path, n) else { break (0, 0) };
        match crate::picture::pixel_size(&head) {
            Some(size) => break size,
            None if head.len() == n && head.starts_with(&[0xff, 0xd8]) && n < 16 << 20 => n *= 8,
            None => break (0, 0),
        }
    };
    if let Ok(mut s) = SIZES.lock() { s.get_or_insert_with(Default::default).insert(path.to_path_buf(), (len, modified, size)); }
    size
}

/// (path, name, size, modified, created) of each picture in `dir`, then under it.
fn walk_pictures(dir: &Path, deep: bool, depth: usize, out: &mut Vec<(PathBuf, String, Size, u64, u64)>) {
    let Ok(rd) = vfs::read_dir(dir) else { return };
    let items: Vec<(String, vfs::DirEntry)> = rd.flatten().filter_map(|e| Some((e.file_name().into_string().ok()?, e))).collect();
    let names: Vec<String> = items.iter().map(|(n, _)| n.clone()).collect();
    let parent = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let mut subdirs = vec![];
    for (name, e) in &items {
        if name.starts_with('.') || out.len() >= PICTURES_AT_MOST { continue }
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            if deep && depth < 12 && !crate::shown::skips_dir(name, parent, &names) { subdirs.push(e.path()); }
        } else if crate::shown::is_picture(name) && let Ok(meta) = e.metadata() {
            let path = e.path();
            let modified = vfs::modified_secs(&meta);
            // made where the system keeps it (none in the browser: its change), never after its change
            let created = vfs::file_times(&path).map_or(modified, |(made, _)| made).min(modified.max(1));
            let size = picture_size(&path, meta.len(), modified);
            out.push((path, name.clone(), size, modified, created));
        }
    }
    for d in subdirs { walk_pictures(&d, deep, depth + 1, out); }
}

// ---- 文档信息

/// 文档信息 (docinfo.rs `open_doc_info`): times in seconds, 字数 and 字符数, its size in bytes with the
/// pictures and attachments it shows, its row's settings.
#[derive(Clone, Debug, PartialEq)]
pub struct DocInfo { pub created: u64, pub modified: u64, pub words: usize, pub chars: usize, pub size: u64, pub row: crate::store::InfoRow }

/// When it was made (its front matter's date first, as the row under the title says it), last changed,
/// its counts (`doc_stats`, as `quiet info`), its size (`Store::size_of`'s way).
pub fn doc_info(store: &mut Store, id: &str) -> anyhow::Result<DocInfo> {
    let meta = store.list().into_iter().find(|e| e.id == id).map(|e| e.meta).ok_or_else(|| anyhow::anyhow!("no page {id}"))?;
    let doc = store.load(id)?;
    let text = crate::doc_stats::doc_text(&doc);
    let top = store.top_dir().to_path_buf();
    let len = |p: &Path| vfs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let size = store.file_path(id).map_or(0, |p| len(&p)) + doc.asset_sources().iter().filter_map(|s| crate::library_paths::image_path_in(&top, s)).map(|p| len(&p)).sum::<u64>();
    Ok(DocInfo { created: crate::doc_stats::created(meta.created, doc.props.as_deref()), modified: meta.modified,
        words: crate::doc_stats::word_count(&text), chars: crate::doc_stats::char_count(&text), size, row: meta.info })
}

// ---- 版本历史

/// The file at `path` is about to be written over by sync: its text now, `previous`, kept as a version
/// first, as the desktop's sync does (`objects::before_sync`, `Store::keep_replaced`). A file that isn't
/// one of this folder's pages is let be. True when `path` is a page's.
pub fn keep_replaced_at(store: &mut Store, path: &Path, previous: &str) -> bool {
    let Some(id) = store.list().into_iter().map(|e| e.id).find(|id| store.file_path(id).as_deref() == Some(path)) else { return false };
    store.keep_replaced(&id, previous);
    true
}

/// 恢复 a version: the present kept as a version first, then saved; the page as it is now.
pub fn restore_version(store: &mut Store, id: &str, name: &str) -> anyhow::Result<crate::model::Document> {
    let doc = store.restore_version(id, name)?;
    store.save(id, &doc)?;
    Ok(doc)
}

/// 保留份数, clamped to 1–30. Fewer: each page's versions past it go now (`Store::trim_history`; the
/// desktop's 空间回收 does it in the background), the newest kept. The number kept.
pub fn set_history_limit(store: &mut Store, n: u32) -> anyhow::Result<u32> {
    let mut s = store.settings();
    let fewer = crate::versions::clamp_limit(n) < s.history_limit();
    s.set_history_limit(n);
    store.save_settings(&s)?;
    if fewer { store.trim_history()?; }
    Ok(s.history_limit())
}

// ---- 导入

/// 导入最新的开始指南 (`Store::import_guides`): `bundle` (a u32 LE length, a JSON list of [path, size], the
/// bytes: the web's /guides/{lang}.bin) as a new folder `title` first at the library's top. Its id.
pub fn import_guides(store: &mut Store, bundle: &[u8], title: &str) -> anyhow::Result<String> {
    let bad = || anyhow::anyhow!("not a guides bundle");
    let n = u32::from_le_bytes(bundle.get(..4).ok_or_else(bad)?.try_into().map_err(|_| bad())?) as usize;
    let list: Vec<(String, usize)> = serde_json::from_slice(bundle.get(4..4 + n).ok_or_else(bad)?).map_err(|_| bad())?;
    let mut at = 4 + n;
    let mut files: Vec<(&str, std::borrow::Cow<'_, [u8]>)> = vec![];
    for (p, size) in &list {
        files.push((p.as_str(), std::borrow::Cow::Borrowed(bundle.get(at..at + size).ok_or_else(bad)?)));
        at += size;
    }
    store.import_guides(&files, title)
}

/// 导入思源笔记 (the app's `crate::siyuan::import`): the `.sy.zip` export `zip`, named `name`, under `parent`; one
/// notebook a folder, several in one `wrap` folder (思源笔记). The folder to show, and the report.
pub fn import_siyuan(store: &mut Store, zip: &[u8], name: &str, parent: Option<&str>, labels: &crate::siyuan::Labels, wrap: &str) -> anyhow::Result<(Option<String>, crate::siyuan::Report)> {
    // the export as a file where `crate::siyuan::open` reads it, gone again after
    // (in a browser the in-memory file system, which has no temporary folder)
    #[cfg(target_family = "wasm")]
    let dir = PathBuf::from(format!("/tmp/quiet-siyuan-{}", uuid::Uuid::new_v4()));
    #[cfg(not(target_family = "wasm"))]
    let dir = std::env::temp_dir().join(format!("quiet-siyuan-{}", uuid::Uuid::new_v4()));
    vfs::create_dir_all(&dir)?;
    let file = dir.join(if name.ends_with(".zip") { name.to_string() } else { format!("{name}.sy.zip") });
    let out = (|| {
        vfs::write(&file, zip)?;
        let src = crate::siyuan::open(&file)?;
        let wrapped = src.notebooks.len() > 1;
        let parent = if wrapped {
            let id = store.create_folder(wrap, parent)?;
            if parent.is_some() { let _ = store.set_parent(&id, parent); }
            Some(id)
        } else { parent.map(str::to_string) };
        let r = store.batch(|s| crate::siyuan::import(s, &src, parent.as_deref(), labels, &mut crate::siyuan::DataTables))??;
        Ok((if wrapped { parent } else { r.folders.first().cloned() }, r))
    })();
    let _ = vfs::remove_dir_all(&dir);
    out
}
