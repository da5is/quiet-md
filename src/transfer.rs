//! 导入 / 导出: 下载为 → PDF / Markdown (with the 导出 Markdown 设置
//! dialog), 打印, and 导入为文档 (the app menu): local Markdown
//! or DocxXML files picked straight away. The Word / PDF settings and
//! 打印选项 only choose what happens to comments, so they are left out.

use fdl_core::vfs::{PathExt as _, KindExt as _};
use crate::l10n::display_title;
use crate::model::{Block, BlockKind, Document, RichText};
use gpui::*;
use std::path::{Path, PathBuf};

const MARKDOWN_EXTS: [&str; 6] = ["md", "markdown", "mdown", "mdx", "mark", "txt"];

pub(crate) use crate::import_sources::ImportKind;

/// What a 导入 row does: a kind of file to pick, or the 从其他应用导入… panel.
#[derive(Clone, Copy)]
pub(crate) enum ImportPick { Kind(ImportKind), Apps }

/// The 导入 rows, in order: id, glyph, label, a second line, what it does.
pub(crate) fn import_list() -> Vec<(&'static str, &'static str, &'static str, Option<&'static str>, ImportPick)> {
    use crate::l10n::tr;
    vec![
        // Everything here copies in; only the header's 添加文件夹 uses a folder where it is.
        ("import-md", "doc-md", tr("导入 Markdown 文件…", "Import Markdown Files…"), None, ImportPick::Kind(ImportKind::Markdown)),
        // 导入 and 添加文件夹 are easily taken for each other: this one says it copies
        ("import-folder", "folder", tr("导入文件夹…", "Import Folder…"), Some(tr("复制一份进来，原文件夹保持原样", "Copies it in; the original stays put")), ImportPick::Kind(ImportKind::Folder)),
        ("import-apps", "import", tr("从其他应用导入…", "Import from Another App…"), None, ImportPick::Apps),
        ("import-xml", "doc", tr("导入 DocxXML…", "Import DocxXML…"), None, ImportPick::Kind(ImportKind::DocxXml)),
        ("import-csv", "table-import", tr("从 CSV 新建数据库…", "New Database from CSV…"), None, ImportPick::Kind(ImportKind::Csv)),
    ]
}

/// 导入文件夹 refuses folders with more documents than this.
pub(crate) const IMPORT_FOLDER_LIMIT: usize = 2000;
/// Bigger files are not documents.
const IMPORT_FILE_LIMIT: u64 = 32 * 1024 * 1024;

/// An Obsidian vault is still Obsidian's: the panel asks whether to use it where it is or copy it
/// (`Pick`: the vault is yet to be picked; `At`: this vault, found or picked through 导入文件夹…).
#[derive(Clone, PartialEq)]
pub(crate) enum Choice { Pick, At(PathBuf, String) }

/// What a background 导入文件夹 did.
/// `cloud`: what was skipped as only in iCloud (`Scanned::cloud`).
pub(crate) enum Imported { Empty { cloud: usize }, TooMany(usize), Done { top: Option<String>, failed: usize, cloud: usize, saved: anyhow::Result<()>, changes: Vec<crate::store::FileDelta>, listed: Listed } }

/// An import's writer once it is done, with its library listed there too (`Workspace::take_import`).
pub(crate) struct Listed { pub(crate) key: String, pub(crate) writer: crate::store::Store, pub(crate) entries: Vec<crate::store::Entry> }
impl Listed {
    pub(crate) fn of(key: String, mut writer: crate::store::Store) -> Self { let entries = writer.list(); Listed { key, writer, entries } }
}
pub(crate) struct ImportedFiles { pub(crate) brought: Brought, pub(crate) changes: Vec<crate::store::FileDelta> }

/// What `import_all` brought in: `made`, each file or folder made at the place, in order (`folder`:
/// made from a folder); `last`, the last document; `done`, documents in all; `bad`, a loose file
/// that could not be read; `failed`, documents inside folders that could not; `cloud`, those left
/// in iCloud; `empty`, folders with nothing to import; `too_many`, the documents when over the limit.
#[derive(Default)]
pub(crate) struct Brought { pub(crate) made: Vec<(String, bool)>, pub(crate) last: Option<String>, pub(crate) done: usize, pub(crate) bad: bool, pub(crate) failed: usize, pub(crate) cloud: usize, pub(crate) empty: usize, pub(crate) too_many: Option<usize> }

/// Files and folders dropped together into `parent`, as one import: a folder
/// with all it holds, as 导入文件夹 brings it (`scan_folder`), a file as
/// `import_file`. Imported one by one, the folders would wait behind the
/// files' file task and be lost, as was a level's contents dropped. Needs no window.
pub(crate) fn import_all(store: &mut crate::store::Store, paths: &[PathBuf], parent: Option<&str>) -> Brought {
    let mut b = Brought::default();
    let trees: Vec<Option<Option<Scanned>>> = paths.iter().map(|p| p.fs_is_dir().then(|| scan_folder(p, 0))).collect();
    let total = trees.iter().map(|t| match t { Some(t) => t.as_ref().map_or(0, |t| t.files), None => 1 }).sum::<usize>();
    if total > IMPORT_FOLDER_LIMIT { b.too_many = Some(total); return b; }
    for (p, t) in paths.iter().zip(trees) {
        match t {
            Some(Some(t)) if t.files > 0 => {
                b.cloud += t.cloud;
                let before = b.failed;
                if let Some(id) = import_tree(store, &t, parent, &mut b.failed) { b.made.push((id, true)); }
                b.done += t.files.saturating_sub(b.failed - before);
            }
            Some(t) => { b.cloud += t.map_or(0, |t| t.cloud); b.empty += 1; }
            None => match import_file(store, p, parent) { Ok(id) => { b.made.push((id.clone(), false)); b.last = Some(id); b.done += 1 } Err(_) => b.bad = true },
        }
    }
    b
}

/// A folder to import: its documents and the sub-folders that hold some;
/// `cloud`: the documents and folders under it left out as only in iCloud.
pub(crate) struct Scanned { pub(crate) name: String, dir: PathBuf, dirs: Vec<Scanned>, docs: Vec<PathBuf>, pub(crate) files: usize, pub(crate) cloud: usize }

/// Markdown and DocxXML files under `dir`, by name; hidden folders,
/// dependency folders and symlinks are skipped, and so is what is only in
/// iCloud (`cloud_only`), without starting its download.
pub(crate) fn scan_folder(dir: &Path, depth: usize) -> Option<Scanned> {
    let name = dir.file_name()?.to_string_lossy().into_owned();
    let mut t = Scanned { name, dir: dir.to_path_buf(), dirs: vec![], docs: vec![], files: 0, cloud: 0 };
    if cloud_only(dir) { t.cloud = 1; return Some(t); }
    if depth > 32 { return Some(t); }
    let mut items: Vec<_> = fdl_core::vfs::read_dir(dir).ok()?.flatten().collect();
    items.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
    for e in items {
        let p = e.path();
        let n = e.file_name().to_string_lossy().into_owned();
        let Ok(ft) = e.file_type() else { continue };
        if n.starts_with('.') || ft.is_symlink() {
            // An older macOS's stand-in for a note left in iCloud: `.Note.md.icloud`.
            if n.strip_prefix('.').and_then(|n| n.strip_suffix(".icloud")).is_some_and(|n| importable(Path::new(n))) { t.cloud += 1; }
            continue;
        }
        if ft.fs_is_dir() {
            if matches!(n.as_str(), "node_modules" | "target") { continue; }
            if let Some(sub) = scan_folder(&p, depth + 1) {
                t.cloud += sub.cloud;
                if sub.files > 0 { t.files += sub.files; t.dirs.push(sub); }
            }
        } else if importable(&p) {
            if cloud_only(&p) { t.cloud += 1; continue; }
            t.docs.push(p);
            t.files += 1;
        }
        if t.files > IMPORT_FOLDER_LIMIT { break; }
    }
    Some(t)
}

fn importable(p: &Path) -> bool { crate::local_files::is_markdown_path(p) || p.extension().is_some_and(|x| x.eq_ignore_ascii_case("xml")) }

/// Kept only in iCloud (or another File Provider): 优化存储 took the file or
/// folder off this Mac (#352) and reading it would start a download, which
/// can take hours. SF_DATALESS (<sys/stat.h>) says so without reading.
#[cfg(target_os = "macos")]
fn cloud_only(p: &Path) -> bool {
    use std::os::macos::fs::MetadataExt;
    std::fs::symlink_metadata(p).is_ok_and(|m| m.st_flags() & 0x4000_0000 != 0)
}
#[cfg(not(target_os = "macos"))]
fn cloud_only(_: &Path) -> bool { false }

/// While alive, files only in iCloud fail to read on this thread instead of
/// downloading: around reading what a folder import brings in (a note's
/// pictures, the vault's settings), never around the library's own files.
struct NoCloudDownloads { #[cfg(target_os = "macos")] was: i32 }

// <sys/resource.h>: IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES, IOPOL_SCOPE_THREAD, IOPOL_MATERIALIZE_DATALESS_FILES_OFF.
#[cfg(target_os = "macos")]
const DATALESS: i32 = 3;
#[cfg(target_os = "macos")]
const THREAD: i32 = 1;
#[cfg(target_os = "macos")]
const OFF: i32 = 1;
#[cfg(target_os = "macos")]
unsafe extern "C" { fn getiopolicy_np(iotype: i32, scope: i32) -> i32; fn setiopolicy_np(iotype: i32, scope: i32, policy: i32) -> i32; }

impl NoCloudDownloads {
    #[cfg(target_os = "macos")]
    fn new() -> Self {
        let was = unsafe { getiopolicy_np(DATALESS, THREAD) };
        unsafe { setiopolicy_np(DATALESS, THREAD, OFF) };
        Self { was }
    }
    #[cfg(not(target_os = "macos"))]
    fn new() -> Self { Self {} }
}

#[cfg(target_os = "macos")]
impl Drop for NoCloudDownloads {
    fn drop(&mut self) { if self.was >= 0 { unsafe { setiopolicy_np(DATALESS, THREAD, self.was) }; } }
}

/// A Markdown file as a new Markdown document inside `parent`; `root`: the
/// folder being imported, where `![[picture.png]]` embeds are also looked up.
pub(crate) fn import_markdown(store: &mut crate::store::Store, path: &Path, root: Option<&Path>, parent: Option<&str>) -> anyhow::Result<String> {
    let (doc, front) = read_markdown(path, root, &fdl_core::library_paths::assets_in(store.top_dir()))?;
    let id = store.create_markdown_in(&doc, &front, parent)?;
    settle(store, &id, &doc);
    Ok(id)
}

/// The pictures an import copied into the library's `.assets/` for page `id` (`doc`, as made), beside
/// it when its pictures go there (`Store::settle_files`; `localize_images_in` names each copy anew).
fn settle(store: &mut crate::store::Store, id: &str, doc: &Document) {
    let assets = fdl_core::library_paths::assets_in(store.top_dir());
    let copied: Vec<std::path::PathBuf> = doc.asset_sources().iter().map(std::path::PathBuf::from).filter(|p| p.starts_with(&assets) && p.fs_is_file()).collect();
    if let Err(e) = store.settle_files(id, &copied).map(drop) { store.warnings.push(format!("未能把图片放到文档旁：{e}")); }
}

/// `import_markdown`'s document and front matter, its pictures copied into
/// `assets` (the importing library's: not whichever is in front meanwhile).
fn read_markdown(path: &Path, root: Option<&Path>, assets: &Path) -> anyhow::Result<(Document, String)> {
    let bytes = fdl_core::vfs::read_bounded(path, IMPORT_FILE_LIMIT)?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    // Markdown 思源 exported: its attribute lists, references, tags and embeds become plain Markdown.
    let siyuan = fdl_core::siyuan::markdown_text(text);
    let text = siyuan.as_deref().unwrap_or(text);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().trim().to_string();
    let mut doc = crate::markdown::parse_file(text, &stem, path.parent());
    if let Some(dir) = path.parent() { crate::markdown::wiki_images(&mut doc.blocks, dir, root); assets_above(&mut doc.blocks, dir, root); }
    crate::editor::image::localize_images_in(assets, &mut doc.blocks);
    if doc.blocks.is_empty() { doc.blocks.push(Block::text("")); }
    Ok((doc, crate::markdown::front_matter(text).0.to_string()))
}

/// Pictures at `assets/…` that are not beside the file: 思源 exports a
/// notebook's pages in folders and its pictures once, in `assets/` at the
/// top. Looked up in the folders above, up to `root` (the folder being
/// imported; one level for a lone file).
fn assets_above(blocks: &mut [Block], dir: &Path, root: Option<&Path>) {
    for b in blocks.iter_mut() {
        assets_above(&mut b.children, dir, root);
        if let BlockKind::Table(t) = &mut b.kind { for c in t.rows.iter_mut().flatten() { assets_above(&mut c.blocks, dir, root); } }
        let BlockKind::Image { src, .. } = &mut b.kind else { continue };
        let Some(rest) = Path::new(src.as_str()).strip_prefix(dir.join("assets")).ok().map(Path::to_path_buf) else { continue };
        if Path::new(src.as_str()).fs_exists() { continue }
        let top = root.unwrap_or_else(|| dir.parent().unwrap_or(dir));
        if let Some(found) = dir.ancestors().skip(1).take_while(|d| d.starts_with(top)).map(|d| d.join("assets").join(&rest)).find(|p| p.fs_is_file()) {
            *src = found.to_string_lossy().to_string();
        }
    }
}

/// One scanned folder as a library folder under `parent`; its id. Needs no
/// window, so it can run on a background thread.
pub(crate) fn import_tree(store: &mut crate::store::Store, t: &Scanned, parent: Option<&str>, failed: &mut usize) -> Option<String> {
    tree(store, t, &t.dir, parent, failed)
}

pub(crate) fn tree(store: &mut crate::store::Store, t: &Scanned, root: &Path, parent: Option<&str>, failed: &mut usize) -> Option<String> {
    let id = match store.create_folder(&t.name, parent) {
        Ok(id) => id,
        Err(_) => { *failed += t.files; return None; }
    };
    // In the folder's order, as its documents are: made together, unplaced
    // folders would fall back to random ids.
    if parent.is_some() { let _ = store.set_parent(&id, parent); }
    // Made when the folder was, else when the first file in it was.
    if let Some(made) = fdl_core::vfs::made_time(&t.dir).or_else(|| first_made(t)) { let _ = store.update_meta(&id, |m| m.created = made); }
    for sub in &t.dirs { tree(store, sub, root, Some(&id), failed); }
    for p in &t.docs {
        let made = if crate::local_files::is_markdown_path(p) {
            let read = { let _local = NoCloudDownloads::new(); read_markdown(p, Some(root), &fdl_core::library_paths::assets_in(store.top_dir())) };
            read.and_then(|(doc, front)| { let made = store.create_markdown_in(&doc, &front, Some(&id))?; settle(store, &made, &doc); Ok(made) })
        } else { store.import_into(p, Some(&id)) };
        match made { Ok(doc) => keep_times(store, &doc, p), Err(_) => *failed += 1 }
    }
    Some(id)
}

/// One file (导入, a drop) as a new document in folder `parent`, with the file's times.
pub(crate) fn import_file(store: &mut crate::store::Store, p: &Path, parent: Option<&str>) -> anyhow::Result<String> {
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
    let id = match ext.as_str() {
        _ if crate::local_files::is_markdown_path(p) => import_markdown(store, p, None, parent),
        e if MARKDOWN_EXTS.contains(&e) => markdown_document(p, &fdl_core::library_paths::assets_in(store.top_dir())).map_err(anyhow::Error::from).and_then(|doc| { let made = store.create_from_in(&doc, parent)?; settle(store, &made, &doc); Ok(made) }),
        "xml" => store.import_into(p, parent),
        "csv" | "tsv" => import_csv(store, p, parent),
        _ => Err(anyhow::anyhow!("文件格式不支持")),
    }?;
    keep_times(store, &id, p);
    Ok(id)
}

/// The document `id` just made from file `src` keeps its times: those its
/// Markdown front matter gives (`markdown::front_matter_times`), else the
/// file's (`vfs::file_times`); its own file is changed then too. With
/// neither it keeps the import's time.
pub(crate) fn keep_times(store: &mut crate::store::Store, id: &str, src: &Path) {
    let front = if store.is_markdown(id) { crate::markdown::front_matter_times(&store.front_matter_of(id).unwrap_or_default()) } else { (None, None) };
    // A page 思源 exported keeps its times in its own attribute list, which the import took out.
    let front = match front {
        (None, None) if crate::local_files::is_markdown_path(src) => fdl_core::vfs::read_bounded(src, IMPORT_FILE_LIMIT).map(|b| fdl_core::siyuan::markdown_times(&String::from_utf8_lossy(&b))).unwrap_or_default(),
        f => f,
    };
    let Some((made, changed)) = times(fdl_core::vfs::file_times(src), front) else { return };
    if let Some(p) = store.file_path(id) { let _ = fdl_core::vfs::set_modified(&p, changed); }
    let _ = store.update_meta(id, |m| { m.created = made; m.modified = changed; });
}

/// Made and changed from the file's times and the front matter's, which
/// win where they parse. Never changed before made: a file made after its
/// last change (a copy) was made then; a page whose front matter says it
/// was made later than its file or front matter says it changed, changed then.
fn times(file: Option<(u64, u64)>, (made, changed): (Option<u64>, Option<u64>)) -> Option<(u64, u64)> {
    if file.is_none() && made.is_none() && changed.is_none() { return None; }
    let now = fdl_core::time::now();
    let (file_made, file_changed) = file.unwrap_or((now, now));
    let changed = changed.unwrap_or(file_changed);
    let made = made.unwrap_or(file_made.min(changed));
    Some((made, changed.max(made)))
}

/// When the first file a scanned folder holds was made, at any depth.
fn first_made(t: &Scanned) -> Option<u64> {
    t.docs.iter().filter_map(|p| fdl_core::vfs::file_times(p).map(|(made, _)| made)).chain(t.dirs.iter().filter_map(first_made)).min()
}

/// What a folder import left behind, for its toast.
pub(crate) fn import_problems(failed: usize, cloud: usize) -> Option<String> {
    let failed = (failed > 0).then(|| crate::localized_count!(failed, "{failed} 个文件导入失败", "{failed} file failed to import", "{failed} files failed to import"));
    let parts: Vec<String> = failed.into_iter().chain((cloud > 0).then(|| cloud_skipped(cloud))).collect();
    (!parts.is_empty()).then(|| parts.join(crate::l10n::tr("；", "; ")))
}

pub(crate) fn cloud_skipped(cloud: usize) -> String {
    crate::localized_count!(cloud, "已跳过 {cloud} 个仅在 iCloud 中的项目，在访达中下载后可再导入",
        "Skipped {cloud} item kept only in iCloud; download it in Finder to import it",
        "Skipped {cloud} items kept only in iCloud; download them in Finder to import them")
}

fn downloads() -> PathBuf {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Downloads")).unwrap_or_default()
}

/// Where to save `name`: the system save panel (Downloads first), or a
/// scripted answer.
pub(crate) fn save_path(name: &str, cx: &mut App) -> impl std::future::Future<Output = Option<PathBuf>> + use<> {
    let picked = crate::devtools::take_pick().and_then(|p| p.into_iter().next());
    let prompt = picked.is_none().then(|| cx.prompt_for_new_path(&downloads(), Some(name)));
    async move {
        match prompt {
            Some(p) => p.await.ok().and_then(Result::ok).flatten(),
            None => picked,
        }
    }
}

/// Markdown and DocxXML files to import: the system open panel, or a
/// scripted answer.
pub(crate) fn open_paths(cx: &mut App) -> impl std::future::Future<Output = Option<Vec<PathBuf>>> + use<> {
    let picked = crate::devtools::take_pick();
    let extensions = Some(MARKDOWN_EXTS.iter().chain(&["xml", "csv", "tsv"]).map(|e| SharedString::from(*e)).collect());
    let prompt = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(crate::l10n::text("导入").into()), extensions }));
    async move {
        match prompt {
            Some(p) => p.await.ok().and_then(Result::ok).flatten(),
            None => picked,
        }
    }
}

/// A CSV or TSV file, imported as a 数据库 (only while they are offered).
/// A 思源笔记 export (`.sy.zip`): a drop brings it in through `import_siyuan`, as a workspace or notebook folder.
pub(crate) fn is_siyuan_zip(p: &Path) -> bool { p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_lowercase().ends_with(".sy.zip")) }

pub(crate) fn is_csv_path(p: &Path) -> bool { p.extension().is_some_and(|x| x.eq_ignore_ascii_case("csv") || x.eq_ignore_ascii_case("tsv")) }

/// A CSV or TSV file as a new 数据库 file named after it: the first row
/// names the columns, each column's type is guessed from its cells.
pub(crate) fn import_csv(store: &mut crate::store::Store, path: &Path, parent: Option<&str>) -> anyhow::Result<String> {
    let bytes = fdl_core::vfs::read_bounded(path, IMPORT_FILE_LIMIT)?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    let name = path.file_stem().and_then(|s| s.to_str()).filter(|s| !s.trim().is_empty()).unwrap_or(crate::l10n::text("未命名数据库"));
    let mut base = fdl_core::table::Base::default();
    let t = crate::table::csv::import(&mut base, name, text);
    base.tables.push(t);
    // The web build has no 数据表 (no SQLite) but in an agent's panel, whose server has.
    anyhow::ensure!(crate::table::sqlite::available(), "数据表 isn't available here");
    store.create_table_in(name, &base, parent)
}

/// The page title as a file name.
pub(crate) fn file_name(doc: &Document) -> String {
    display_title(&doc.title.text).replace(['/', ':', '\\'], "_")
}

/// The radio: `design::Radio`.
pub(crate) fn radio(on: bool) -> crate::design::Radio { crate::design::Radio::new(on) }

/// Percent-escapes in a Markdown link (`%20` and friends).
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// Relative and `file://` image links of an imported file, made absolute.
fn resolve_images(blocks: &mut [Block], base: &Path) {
    for b in blocks.iter_mut() {
        resolve_images(&mut b.children, base);
        if let BlockKind::Table(t) = &mut b.kind {
            for cell in t.rows.iter_mut().flatten() {
                resolve_images(&mut cell.blocks, base);
            }
        }
        let BlockKind::Image { src, .. } = &mut b.kind else { continue };
        if src.starts_with("http://") || src.starts_with("https://") || src.starts_with("data:") {
            continue;
        }
        let path = match fdl_core::paths::file_url(src) {
            Some(p) => p,
            None => { fdl_core::paths::allow_share(&base.to_string_lossy()); fdl_core::paths::found_source(src, |s| base.join(percent_decode(s))) }
        };
        *src = path.to_string_lossy().to_string();
    }
}

/// A Markdown / TXT file as a page: titled after the file, its leading
/// `# 标题` dropped when it repeats the name; its pictures copied into `assets`.
pub fn markdown_document(path: &Path, assets: &Path) -> std::io::Result<Document> {
    let bytes = fdl_core::vfs::read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().trim().to_string();
    let off = crate::paste::Off { file: true, ..Default::default() };
    let mut blocks = crate::paste::markdown_to_blocks(text, off);
    if blocks.first().is_some_and(|b| matches!(b.kind, BlockKind::Heading { level: 1, .. }) && b.text.text.trim() == stem) {
        blocks.remove(0);
    }
    if let Some(dir) = path.parent() {
        resolve_images(&mut blocks, dir);
        crate::markdown::wiki_images(&mut blocks, dir, None);
    }
    crate::editor::image::localize_images_in(assets, &mut blocks);
    if blocks.is_empty() {
        blocks.push(Block::text(""));
    }
    Ok(Document { title: RichText::plain(stem), icon: None, cover: None, blocks, props: None, comments: vec![] })
}

/// The 导入 rows, bringing things into `parent` (None: the top-level folder in front): the 导入 submenu
/// of every 新建 menu. `pick` runs the one picked.
pub(crate) fn items(parent: Option<String>, pick: std::rc::Rc<dyn Fn(ImportPick, Option<String>, &mut Window, &mut App)>) -> Vec<crate::design::MenuItem> {
    import_list().into_iter().map(|(id, glyph, label, desc, what)| {
        let (parent, pick) = (parent.clone(), pick.clone());
        let row = crate::design::MenuItem::new(id).icon(glyph).label(label);
        match desc { Some(d) => row.description(d), None => row }.on_click(move |_, window, cx| pick(what, parent.clone(), window, cx))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::{BlockKind, markdown_document, percent_decode};

    #[test]
    fn importing_many_small_notes_preserves_the_tree() {
        let tmp = fdl_core::vfs::TestDir::new("quiet-many-notes");
        let source = tmp.join("input");
        for n in 0..600 {
            let dir = source.join(format!("dir-{}", n % 253));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(format!("note-{n}.md")), format!("body {n}")).unwrap();
        }
        let mut store = crate::store::Store::open_at(tmp.join("library")).unwrap();
        let tree = super::scan_folder(&source, 0).unwrap();
        let mut failed = 0;
        store.batch(|s| super::import_tree(s, &tree, None, &mut failed)).unwrap().unwrap();
        assert_eq!(failed, 0);
        let entries = store.list();
        for n in 0..600 {
            let title = format!("note-{n}");
            let entry = entries.iter().find(|e| e.title == title).unwrap();
            let path = store.file_path(&entry.id).unwrap();
            assert!(path.ends_with(std::path::Path::new(&format!("dir-{}", n % 253)).join(format!("{title}.md"))));
            assert_eq!(std::fs::read_to_string(path).unwrap().trim(), format!("body {n}"));
        }
    }

    /// #469 / #464: a Markdown file's pictures however it names them — relative, absolute, with
    /// Windows' `\\` (alone or mixed with `/`), percent-encoded, `file://`, `![[…]]`, `<img>` — are
    /// copied into the library and written relative to the note with `/`; none keeps a path to
    /// where it came from. The same, imported as part of a folder one level down.
    #[test]
    fn imported_pictures_are_copied_in_and_written_relative() {
        let tmp = fdl_core::vfs::TestDir::new("quiet-import-pics");
        let src = tmp.join("from");
        for d in ["pics/sub", "my pics"] { std::fs::create_dir_all(src.join(d)).unwrap(); }
        let names = ["pics/a.png", "pics/b.png", "pics/c.png", "pics/sub/d.png", "my pics/e f.png", "pics/g.png", "w.png", "pics/h.png", "pics/i.png"];
        for (i, f) in names.iter().enumerate() { image::RgbImage::from_pixel(2, 2, image::Rgb([i as u8 * 20, 0, 0])).save(src.join(f)).unwrap(); }
        let abs = |f: &str| src.join(f).to_string_lossy().into_owned();
        let md = format!("![a](pics/a.png)\n\n![b]({})\n\n![c](pics\\c.png)\n\n![d](pics\\sub/d.png)\n\n![e](my%20pics/e%20f.png)\n\n![g](file://{})\n\n![[w.png]]\n\n<img src=\"pics/h.png\" width=\"120\">\n\n![i](<pics/i.png>)\n",
            abs("pics/b.png"), abs("pics/g.png"));
        std::fs::write(src.join("Note.md"), &md).unwrap();
        let mut store = crate::store::Store::open_at(tmp.join("library")).unwrap();
        let check = |store: &mut crate::store::Store, id: &str| {
            let path = store.file_path(id).unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            // Beside the page, in its own folder, written from the file (图片存放位置 › 跟随文档).
            assert_eq!(text.matches("](Note.assets/").count() + text.matches("\"Note.assets/").count(), names.len(), "{text}");
            assert!(!text.contains('\\') && !text.contains(&*tmp.to_string_lossy()) && !text.contains("file:") && !text.contains("pics"), "{text}");
            let doc = store.load(id).unwrap();
            let assets = path.parent().unwrap().join("Note.assets");
            let pics: Vec<std::path::PathBuf> = doc.blocks.iter().filter_map(|b| match &b.kind { BlockKind::Image { src, .. } => Some(src.into()), _ => None }).collect();
            assert_eq!(pics.len(), names.len(), "{text}");
            assert!(pics.iter().all(|p| p.starts_with(&assets) && p.is_file()), "{pics:?}");
            // Each its own picture, in order.
            let px: Vec<u8> = pics.iter().map(|p| image::open(p).unwrap().to_rgb8().get_pixel(0, 0)[0]).collect();
            assert_eq!(px, (0..names.len() as u8).map(|i| i * 20).collect::<Vec<_>>());
        };
        let one = super::import_file(&mut store, &src.join("Note.md"), None).unwrap();
        check(&mut store, &one);
        let tree = super::scan_folder(&src, 0).unwrap();
        let mut failed = 0;
        let folder = store.batch(|s| super::import_tree(s, &tree, None, &mut failed)).unwrap().unwrap();
        assert_eq!(failed, 0);
        let inner = store.list().iter().find(|e| e.title == "Note" && e.meta.parent.as_deref() == Some(folder.as_str())).cloned().unwrap();
        check(&mut store, &inner.id);
    }

    /// An Obsidian vault imported: its `![[picture.png]]` embeds — in the
    /// attachment folder, by a path, by a name only, with a width — are pictures
    /// copied into the library, written as Markdown writes one; `![[Note]]` stays.
    #[test]
    fn imported_vault_embeds_become_library_pictures() {
        let tmp = fdl_core::vfs::TestDir::new("quiet-vault-embeds");
        let v = tmp.join("vault");
        for d in [".obsidian", "attachments", "pics", "notes/deep"] { std::fs::create_dir_all(v.join(d)).unwrap(); }
        std::fs::write(v.join(".obsidian/app.json"), r#"{"attachmentFolderPath":"attachments"}"#).unwrap();
        for f in ["attachments/red.png", "pics/green.png", "notes/deep/blue.png"] { image::RgbImage::new(2, 2).save(v.join(f)).unwrap(); }
        std::fs::write(v.join("notes/Embeds.md"), "![[red.png]]\n\n![[red.png|300]]\n\n![[pics/green.png]]\n\n![[blue.png]]\n\n![[Other]]\n").unwrap();
        // Its pictures go to the library it imports into, whichever is in front (none here).
        let mut store = crate::store::Store::open_at(tmp.join("library")).unwrap();
        let tree = super::scan_folder(&v, 0).unwrap();
        let mut failed = 0;
        store.batch(|s| super::import_tree(s, &tree, None, &mut failed)).unwrap().unwrap();
        assert_eq!(failed, 0);
        let e = store.list().iter().find(|e| e.title == "Embeds").cloned().unwrap();
        let text = std::fs::read_to_string(store.file_path(&e.id).unwrap()).unwrap();
        let assets = store.file_path(&e.id).unwrap().parent().unwrap().join("Embeds.assets");
        let doc = store.load(&e.id).unwrap();
        let pics: Vec<(std::path::PathBuf, Option<f32>)> = doc.blocks.iter().filter_map(|b| match &b.kind {
            BlockKind::Image { src, width, .. } => Some((std::path::PathBuf::from(src), *width)),
            _ => None,
        }).collect();
        assert_eq!(pics.iter().map(|p| p.1).collect::<Vec<_>>(), [None, Some(300.), None, None], "{text}");
        assert!(pics.iter().all(|(p, _)| p.starts_with(&assets) && p.is_file()), "{text}");
        assert!(text.contains("width=\"300\"") && text.trim_end().ends_with("![[Other]]") && !text.contains("![[red"), "{text}");
        // Relative to the file, so the library can move: in the page's own folder beside it.
        assert!(!text.contains(&*tmp.to_string_lossy()) && text.matches("(Embeds.assets/").count() == 3 && text.contains("src=\"Embeds.assets/"), "{text}");
    }

    #[test]
    fn notes_left_in_icloud_are_counted_not_read() {
        let tmp = fdl_core::vfs::TestDir::new("quiet-icloud");
        let source = tmp.join("vault");
        std::fs::create_dir_all(source.join("journals")).unwrap();
        std::fs::write(source.join("here.md"), "here").unwrap();
        // An older macOS's stand-ins for notes iCloud kept: a few bytes of plist, not the note.
        std::fs::write(source.join(".gone.md.icloud"), "bplist").unwrap();
        std::fs::write(source.join("journals/.2021_03_01.md.icloud"), "bplist").unwrap();
        std::fs::write(source.join(".photo.png.icloud"), "bplist").unwrap();
        std::fs::write(source.join(".hidden.md"), "hidden").unwrap();
        let tree = super::scan_folder(&source, 0).unwrap();
        assert_eq!((tree.files, tree.cloud), (1, 2));
        // A folder with only such notes adds nothing to import but still counts them.
        let journals = super::scan_folder(&source.join("journals"), 0).unwrap();
        assert_eq!((journals.files, journals.cloud), (0, 1));
        assert!(super::import_problems(0, 0).is_none());
        assert!(super::import_problems(0, 2).is_some_and(|m| m.contains('2')));
        assert!(super::import_problems(3, 2).is_some_and(|m| m.contains('3') && m.contains('2')));
    }

    /// The guard turns iCloud downloads off for its thread only while it lives.
    #[cfg(target_os = "macos")]
    #[test]
    fn reads_skip_icloud_downloads_while_guarded() {
        use super::{getiopolicy_np, DATALESS, OFF, THREAD};
        let before = unsafe { getiopolicy_np(DATALESS, THREAD) };
        assert_ne!(before, OFF);
        {
            let _local = super::NoCloudDownloads::new();
            assert_eq!(unsafe { getiopolicy_np(DATALESS, THREAD) }, OFF);
            std::thread::spawn(move || assert_eq!(unsafe { getiopolicy_np(DATALESS, THREAD) }, before)).join().unwrap();
        }
        assert_eq!(unsafe { getiopolicy_np(DATALESS, THREAD) }, before);
    }

    #[test]
    fn imports_markdown_file() {
        let dir = fdl_core::vfs::TestDir::new("fdl-import");
        fdl_core::vfs::create_dir_all(&dir).unwrap();
        let path = dir.join("周报.md");
        fdl_core::vfs::write(&path, "\u{feff}# 周报\n\n第一段\n\n- a\n- b\n\n![图](https://e.com/a.png)\n\n## 小结\n").unwrap();
        let doc = markdown_document(&path, &dir.join("assets")).unwrap();
        assert_eq!(doc.title.text, "周报");
        let kinds: Vec<_> = doc.blocks.iter().map(|b| std::mem::discriminant(&b.kind)).collect();
        assert_eq!(kinds.len(), 5);
        assert_eq!(doc.blocks[0].text.text, "第一段");
        assert!(matches!(doc.blocks[1].kind, BlockKind::Bullet));
        assert!(matches!(&doc.blocks[3].kind, BlockKind::Image { src, .. } if src == "https://e.com/a.png"));
        assert!(matches!(doc.blocks[4].kind, BlockKind::Heading { level: 2, .. }));
        assert_eq!(percent_decode("a%20b%E5%9B%BE.png"), "a b图.png");
        let _ = fdl_core::vfs::remove_dir_all(dir);
    }

    /// A three-level folder like the one a user's report described: notes at every level, a level
    /// with only folders in it, `.MD` and `.markdown`, names with spaces and Chinese; relative links
    /// and pictures between the levels.
    fn nested(from: &std::path::Path) -> std::path::PathBuf {
        let n = from.join("Notes");
        for d in ["Top note/层二 文件夹/Level 3", "Only folders/Middle/Deep", "pics"] { std::fs::create_dir_all(n.join(d)).unwrap(); }
        image::RgbImage::new(2, 2).save(n.join("pics/dot.png")).unwrap();
        std::fs::write(n.join("Root.md"), "See [leaf](Top%20note/%E5%B1%82%E4%BA%8C%20%E6%96%87%E4%BB%B6%E5%A4%B9/Level%203/Leaf.md)\n\n![dot](pics/dot.png)\n").unwrap();
        std::fs::write(n.join("Top note/UPPER.MD"), "upper").unwrap();
        std::fs::write(n.join("Top note/层二 文件夹/中文 笔记.markdown"), "中").unwrap();
        std::fs::write(n.join("Top note/层二 文件夹/Level 3/Leaf.md"), "Back to [root](../../../Root.md)\n\n![dot](../../../pics/dot.png)\n").unwrap();
        std::fs::write(n.join("Only folders/Middle/Deep/Deepest.md"), "deep").unwrap();
        n
    }

    /// Each document of `nested` where it went, relative to the folder it was imported into.
    fn landed(store: &mut crate::store::Store, into: &std::path::Path) -> Vec<String> {
        let list = store.list();
        let mut got: Vec<String> = list.iter().filter_map(|e| store.file_path(&e.id)).filter(|p| p.is_file()).filter_map(|p| p.strip_prefix(into).ok().map(|p| p.to_string_lossy().replace('\\', "/"))).collect();
        got.sort();
        got
    }

    const NESTED: [&str; 5] = ["Notes/Only folders/Middle/Deep/Deepest.md", "Notes/Root.md", "Notes/Top note/UPPER.md", "Notes/Top note/层二 文件夹/Level 3/Leaf.md", "Notes/Top note/层二 文件夹/中文 笔记.md"];

    /// 导入文件夹 (and 从其他应用导入, a folder dropped: all `scan_folder` and `import_tree`) keeps
    /// every level, a level holding only folders too; links between the levels still lead to their
    /// notes and pictures are copied in, written relative to each note.
    #[test]
    fn a_nested_folder_keeps_every_level() {
        let (tmp, from, mut store) = places("nested");
        let notes = nested(&from);
        let tree = super::scan_folder(&notes, 0).unwrap();
        assert_eq!(tree.files, 5);
        let only = tree.dirs.iter().find(|d| d.name == "Only folders").unwrap();
        assert!(only.docs.is_empty() && only.dirs[0].docs.is_empty() && only.dirs[0].dirs[0].docs.len() == 1);
        let mut failed = 0;
        store.batch(|s| super::import_tree(s, &tree, None, &mut failed)).unwrap().unwrap();
        assert_eq!(failed, 0);
        let lib = tmp.join("library");
        assert_eq!(landed(&mut store, &lib), NESTED);
        // The folders are in the library's tree as on disk, the one with only folders in it too.
        let folders: Vec<String> = store.list().iter().filter(|e| store.file_path(&e.id).is_none()).map(|e| e.title.clone()).collect();
        assert_eq!(folders.len(), 7, "{folders:?}");
        for f in ["Notes", "Top note", "层二 文件夹", "Level 3", "Only folders", "Middle", "Deep"] { assert!(folders.contains(&f.to_string()), "{f}: {folders:?}"); }
        for (note, target) in [("Notes/Root.md", "Notes/Top note/层二 文件夹/Level 3/Leaf.md"), ("Notes/Top note/层二 文件夹/Level 3/Leaf.md", "Notes/Root.md")] {
            let file = lib.join(note);
            let text = std::fs::read_to_string(&file).unwrap();
            let link = text.split("](").nth(1).unwrap().split(')').next().unwrap();
            assert_eq!(file.parent().unwrap().join(super::percent_decode(link)).canonicalize().unwrap(), lib.join(target).canonicalize().unwrap(), "{text}");
            let pic = text.rsplit("](").next().unwrap().split(')').next().unwrap();
            assert!(pic.contains(".assets/") && file.parent().unwrap().join(pic).is_file(), "{text}");
        }
    }

    /// A level's contents dropped together, files and folders: every folder comes in with all its
    /// levels beside the files (one import; the folders were lost behind the files' import), a folder
    /// with nothing to import is counted, not made.
    #[test]
    fn files_and_folders_dropped_together_keep_their_levels() {
        let (tmp, from, mut store) = places("dropped");
        let notes = nested(&from);
        let paths: Vec<_> = ["Root.md", "Top note", "Only folders", "pics"].iter().map(|n| notes.join(n)).collect();
        let b = store.batch(|s| super::import_all(s, &paths, None)).unwrap();
        assert_eq!((b.done, b.failed, b.bad, b.empty, b.too_many), (5, 0, false, 1, None));
        assert_eq!(b.made.iter().map(|(_, folder)| *folder).collect::<Vec<_>>(), [false, true, true]);
        assert_eq!(b.last.as_ref(), Some(&b.made[0].0));
        let got = landed(&mut store, &tmp.join("library"));
        assert_eq!(got, NESTED.iter().map(|p| p.strip_prefix("Notes/").unwrap()).collect::<Vec<_>>());
    }

    /// A temporary library and a folder of files to import.
    fn places(name: &str) -> (fdl_core::vfs::TestDir, std::path::PathBuf, crate::store::Store) {
        let tmp = fdl_core::vfs::TestDir::new(&format!("quiet-times-{name}"));
        std::fs::create_dir_all(tmp.join("from")).unwrap();
        let store = crate::store::Store::open_at(tmp.join("library")).unwrap();
        let from = tmp.join("from");
        (tmp, from, store)
    }

    /// `text` written at `path`, last changed at unix second `t`.
    fn aged(path: &std::path::Path, text: &str, t: u64) {
        if let Some(d) = path.parent() { std::fs::create_dir_all(d).unwrap(); }
        std::fs::write(path, text).unwrap();
        fdl_core::vfs::set_modified(path, t).unwrap();
    }

    fn mtime(p: &std::path::Path) -> u64 { std::fs::metadata(p).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() }

    const THEN: u64 = 1_600_000_000;

    #[test]
    fn imported_files_keep_their_times() {
        let (tmp, from, mut store) = places("files");
        let mut files = vec![("周报.md", "# 周报\n\nbody\n"), ("notes.markdown", "body"), ("plain.txt", "body"), ("page.xml", "<doc><title>page</title><body><p>body</p></body></doc>")];
        files.push(("rows.csv", "name,n\na,1\n"));
        for (k, (name, text)) in files.iter().enumerate() {
            let src = from.join(name);
            let t = THEN + k as u64 * 1000;
            aged(&src, text, t);
            let id = super::import_file(&mut store, &src, None).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            let entry = store.list().iter().find(|e| e.id == id).cloned().unwrap();
            // Made before its last change here: the change time is both.
            assert_eq!((entry.meta.created, entry.meta.modified), (t, t), "{name}");
            assert_eq!(mtime(&store.file_path(&id).unwrap()), t, "{name}: its file too");
        }
        // Read again from disk, as the next launch does.
        let mut again = crate::store::Store::open_at(tmp.join("library")).unwrap();
        assert!(again.list().iter().all(|e| e.meta.folder.is_some() || (THEN..THEN + 5000).contains(&e.meta.created)));
    }

    #[test]
    fn made_is_the_creation_time_where_the_system_keeps_one() {
        let (_tmp, from, mut store) = places("created");
        let src = from.join("later.md");
        let later = fdl_core::time::now() + 86_400;
        aged(&src, "body", later);
        // macOS and Windows keep when a file was made; Linux may not (statx).
        let made = std::fs::metadata(&src).unwrap().created().ok().map(|t| t.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
        let id = super::import_file(&mut store, &src, None).unwrap();
        let m = store.list().iter().find(|e| e.id == id).cloned().unwrap().meta;
        assert_eq!((m.created, m.modified), (made.unwrap_or(later), later));
        if cfg!(any(target_os = "macos", windows)) { assert!(made.is_some() && m.created < later); }
    }

    #[test]
    fn a_folder_import_keeps_each_files_times() {
        // 导入文件夹, a dropped folder, and 从其他应用导入's Obsidian / Typora import (import_tree).
        let (_tmp, from, mut store) = places("folder");
        aged(&from.join("vault/a.md"), "a", THEN);
        aged(&from.join("vault/sub/b.md"), "b", THEN + 60);
        aged(&from.join("vault/sub/c.xml"), "<doc><title>c</title><body><p>c</p></body></doc>", THEN + 120);
        let tree = super::scan_folder(&from.join("vault"), 0).unwrap();
        let mut failed = 0;
        store.batch(|s| super::import_tree(s, &tree, None, &mut failed)).unwrap().unwrap();
        assert_eq!(failed, 0);
        let entries = store.list();
        for (title, t) in [("a", THEN), ("b", THEN + 60), ("c", THEN + 120)] {
            let e = entries.iter().find(|e| e.title == title).unwrap();
            assert_eq!((e.meta.created, e.meta.modified), (t, t), "{title}");
            assert_eq!(mtime(&store.file_path(&e.id).unwrap()), t);
        }
    }

    #[test]
    fn a_copy_of_a_local_file_keeps_its_times() {
        // 导入到文档库 and a 本机文件 row dropped on the tree: a Markdown copy.
        let (_tmp, from, mut store) = places("local");
        let src = from.join("本机.md");
        aged(&src, "# 本机\n\nbody\n", THEN);
        let local = store.open_local(&src).unwrap();
        let doc = store.load(&local).unwrap();
        let copy = store.create_markdown(&doc, &store.front_matter_of(&local).unwrap()).unwrap();
        let path = store.local_path(&local).unwrap();
        super::keep_times(&mut store, &copy, &path);
        let m = store.list().iter().find(|e| e.id == copy).cloned().unwrap().meta;
        assert_eq!((m.created, m.modified), (THEN, THEN));
        assert_eq!(mtime(&src), THEN, "the original is left alone");
    }

    #[test]
    fn without_the_files_times_an_import_keeps_its_own() {
        let (tmp, _, mut store) = places("gone");
        let before = fdl_core::time::now();
        let id = store.create_from(&fdl_core::model::Document::default()).unwrap();
        super::keep_times(&mut store, &id, &tmp.join("no such file.md"));
        let m = store.list().iter().find(|e| e.id == id).cloned().unwrap().meta;
        assert!(m.created >= before && m.modified >= before);
    }

    #[test]
    fn front_matter_times_come_first() {
        let (_tmp, from, mut store) = places("front");
        let t = |s| fdl_core::time::parse_date(s).unwrap();
        let import = |store: &mut crate::store::Store, name: &str, text: &str, changed: u64| {
            let src = from.join(name);
            aged(&src, text, changed);
            let id = super::import_file(store, &src, None).unwrap();
            let e = store.list().iter().find(|e| e.id == id).cloned().unwrap();
            let file = store.file_path(&id).unwrap();
            ((e.meta.created, e.meta.modified), mtime(&file), std::fs::read_to_string(file).unwrap())
        };
        // Both given: both used, the library's file changed then too, the front matter kept as written.
        let front = "---\ncreated: 2024-03-05\nupdated: \"2024-03-06T10:00:00+08:00\"\ntags: [a]\n---\n";
        let (times, file_time, text) = import(&mut store, "both.md", &format!("{front}\nbody\n"), THEN);
        assert_eq!(times, (t("2024-03-05"), t("2024-03-06T10:00:00+08:00")));
        assert_eq!(file_time, t("2024-03-06T10:00:00+08:00"));
        assert!(text.starts_with(front), "{text}");
        // Only `date`: made then, changed when the file was …
        let later = t("2025-01-01T00:00:00Z");
        assert_eq!(import(&mut store, "dated.md", "---\ndate: 2024-03-05 14:30\n---\nbody\n", later).0, (t("2024-03-05 14:30"), later));
        // … but not before it was made.
        assert_eq!(import(&mut store, "early.md", "---\ndate: 2024-03-05\n---\nbody\n", THEN).0, (t("2024-03-05"), t("2024-03-05")));
        // Only `lastmod`: made as the file was, no later than that.
        assert_eq!(import(&mut store, "lastmod.md", "---\nlastmod: 2024-03-07\n---\nbody\n", THEN).0, (THEN, t("2024-03-07")));
        // Nothing that parses: the file's times, as before.
        assert_eq!(import(&mut store, "bad.md", "---\ndate: someday\ncreated: {{date}}\n---\nbody\n", THEN).0, (THEN, THEN));
        assert_eq!(import(&mut store, "none.md", "body\n", THEN).0, (THEN, THEN));
        // Not Markdown: no front matter is read.
        assert_eq!(import(&mut store, "plain.txt", "---\ndate: 2024-03-05\n---\nbody\n", THEN).0, (THEN, THEN));
    }

    #[test]
    fn a_folder_import_keeps_when_its_folders_were_made() {
        let (tmp, from, mut store) = places("folders");
        aged(&from.join("vault/a.md"), "a", THEN + 500);
        aged(&from.join("vault/sub/b.md"), "b", THEN);
        aged(&from.join("vault/sub/deep/c.md"), "c", THEN + 900);
        // Imported a second later than the folders were made, so the two differ.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let tree = super::scan_folder(&from.join("vault"), 0).unwrap();
        let mut failed = 0;
        store.batch(|s| super::import_tree(s, &tree, None, &mut failed)).unwrap().unwrap();
        let entries = store.list();
        for (name, dir, earliest) in [("vault", "vault", THEN), ("sub", "vault/sub", THEN), ("deep", "vault/sub/deep", THEN + 900)] {
            let e = entries.iter().find(|e| e.meta.folder.is_some() && e.title == name).unwrap();
            // Where the system keeps when a folder was made, that; else its first file's time.
            let want = fdl_core::vfs::made_time(&from.join(dir)).unwrap_or(earliest);
            assert_eq!(e.meta.created, want, "{name}");
            if cfg!(any(target_os = "macos", windows)) { assert!(e.meta.created > earliest, "{name}: the folder was made now"); }
        }
        assert_eq!(super::first_made(&tree), Some(THEN), "the fallback: the first file in it, at any depth");
        assert_eq!(super::first_made(&tree.dirs[0].dirs[0]), Some(THEN + 900));
        // Kept: the next look finds the same.
        let again = crate::store::Store::open_at(tmp.join("library")).unwrap().list();
        let vault = |l: &[crate::store::Entry]| l.iter().find(|e| e.meta.folder.is_some() && e.title == "vault").unwrap().meta.created;
        assert_eq!(vault(&again), vault(&entries));
    }

    #[test]
    fn pictures_copied_in_keep_their_change_time() {
        let (tmp, from, _store) = places("pictures");
        // Into this library's assets, never the real library's (nor the global one in front).
        let assets = fdl_core::library_paths::assets_in(&tmp.join("library"));
        let pic = from.join("photo.png");
        image::RgbImage::new(2, 2).save(&pic).unwrap();
        fdl_core::vfs::set_modified(&pic, THEN).unwrap();
        let b = crate::editor::image::image_block_from_file_in(&assets, &pic).unwrap();
        let BlockKind::Image { src, .. } = &b.kind else { panic!() };
        let copy = std::path::Path::new(src);
        assert!(copy.starts_with(&assets) && copy != pic, "{src}");
        assert_eq!((mtime(copy), mtime(&pic)), (THEN, THEN));
        // A Markdown file's picture, imported with it.
        aged(&from.join("page.md"), "![](photo.png)\n", THEN + 60);
        let (doc, _) = super::read_markdown(&from.join("page.md"), None, &assets).unwrap();
        let BlockKind::Image { src, .. } = &doc.blocks[0].kind else { panic!("{:?}", doc.blocks[0].kind) };
        assert_eq!(mtime(std::path::Path::new(src)), THEN);
    }

    #[test]
    fn siyuan_markdown_comes_in_as_plain_markdown_with_its_times() {
        let (_tmp, from, mut store) = places("siyuan-md");
        // 思源's 导出 Markdown of a notebook: pages in folders, pictures once in `assets/` at the top.
        let nb = from.join("笔记本");
        std::fs::create_dir_all(nb.join("assets")).unwrap();
        image::RgbImage::new(2, 2).save(nb.join("assets").join("图-20240101120000-abcdefg.png")).unwrap();
        aged(&nb.join("文档").join("页.md"), "# 标题\n{: id=\"20240101120000-aaaaaaa\"}\n\n见 ((20240101120000-bbbbbbb \"另一篇\"))，#读书#。\n\n![图](assets/图-20240101120000-abcdefg.png)\n\n{{SELECT * FROM blocks WHERE content LIKE '%x%'}}\n\n{: id=\"20240101120000-ccccccc\" title=\"页\" type=\"doc\" updated=\"20240305081500\"}\n", THEN);
        let t = super::scan_folder(&nb, 0).unwrap();
        let mut failed = 0;
        super::import_tree(&mut store, &t, None, &mut failed);
        assert_eq!(failed, 0);
        let page = store.list().iter().find(|e| e.title == "页").cloned().unwrap();
        assert_eq!((page.meta.created, page.meta.modified), (fdl_core::siyuan::time("20240101120000").unwrap(), fdl_core::siyuan::time("20240305081500").unwrap()));
        let doc = store.load(&page.id).unwrap();
        let texts: Vec<&str> = doc.blocks.iter().map(|b| b.text.text.as_str()).collect();
        assert_eq!(&texts[..2], ["标题", "见 另一篇，#读书。"]);
        let BlockKind::Image { src, .. } = &doc.blocks[2].kind else { panic!("{:?}", doc.blocks[2].kind) };
        assert!(std::path::Path::new(src).is_file() && !std::path::Path::new(src).starts_with(&nb) && src.contains("页.assets"), "{src}");
        assert!(matches!(&doc.blocks[3].kind, BlockKind::Code { lang, .. } if lang == "SQL"), "{:?}", doc.blocks[3].kind);
    }

    #[test]
    fn other_markdown_reads_as_before() {
        let (tmp, from, _store) = places("plain-md");
        for (k, text) in ["# Heading\n\n## Two #\n\nC# and F#; issue #12 and #34.\n", "A [link](http://x/#a#b), {curly}, {: not an attribute list}, ((parens)).\n\n- [ ] task\n\n```\n{: id=\"20240101120000-aaaaaaa\"}\n#code#\n```\n", "Text#with#hashes and ![pic](assets/none.png)\n"].iter().enumerate() {
            let path = from.join(format!("{k}.md"));
            aged(&path, text, THEN);
            let (doc, _) = super::read_markdown(&path, None, &fdl_core::library_paths::assets_in(&tmp.join("library"))).unwrap();
            let plain = crate::markdown::parse_file(text, &k.to_string(), Some(&from));
            assert_eq!(crate::docxml::serialize(&doc), crate::docxml::serialize(&plain), "{text}");
        }
    }
}
