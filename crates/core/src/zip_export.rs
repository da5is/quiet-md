//! 导出为压缩包 (a folder's "…" menu): the folder as one `.zip` that opens anywhere with its
//! pictures. Everything the folder holds on disk goes in as it is (not `.quiet/`, an asset
//! folder kept hidden, the system's litter or a 数据表's journal), under a folder of its name;
//! so do the pictures and attachments its documents use from outside it (the top-level
//! folder's hidden `.assets/`, a folder above's `assets/`, a file elsewhere on the computer),
//! copied into a visible `assets/` of the zip, and the documents naming them are rewritten
//! there to point at the copy (docs/FORMAT.md, Links and images: DocxXML, a board and a
//! 数据表 relative to the folder, now the library's top; Markdown relative to the file). A
//! picture already in the folder keeps its place; a DocxXML page's paths are written again
//! from the folder, which is the top once unpacked. Nothing in the library is written.
//!
//! The zip is written here too (`write_zip`): deflate for what compresses, stored for what
//! doesn't, UTF-8 names (flag 0x0800, so Finder and Explorer read Chinese ones), ZIP64 when an
//! entry or the whole passes 4 GB. No dependency of its own: `flate2` deflates and sums.

use crate::doc_kind::DocKind;
use crate::vfs::{KindExt as _, PathExt as _};
use anyhow::{Context as _, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One file of the zip: `name` relative to the zip's folder, with `/`.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry { pub name: String, pub data: Data }

#[derive(Clone, Debug, PartialEq)]
pub enum Data {
    /// A file copied as it is.
    File(PathBuf),
    /// A document rewritten to point at the zip's own copies, or a 数据表 snapshot.
    Bytes(Vec<u8>),
}

/// What `plan` found: the files (in the order written), and what the documents name that isn't on this computer.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// The folder inside the zip: the exported folder's name.
    pub root: String,
    pub entries: Vec<Entry>,
    /// Pictures and attachments brought in from outside the folder.
    pub copied: usize,
    /// Sources a document names that aren't there (left as written).
    pub missing: Vec<String>,
}

/// Names a zip never takes from a folder.
fn litter(name: &str) -> bool {
    matches!(name, ".DS_Store" | "Thumbs.db" | "desktop.ini" | "Icon\r" | ".localized") || name.starts_with("._") || name.starts_with(".~lock.")
        || name.ends_with(".icloud") && name.starts_with('.')
        || [".sqlite-journal", ".sqlite-wal", ".sqlite-shm"].iter().any(|s| name.ends_with(s))
}

/// Folders a zip never takes: ours (`.quiet/`), the hidden asset folder (what of it is used goes to `assets/`),
/// version control's and the system's.
fn skipped_dir(name: &str) -> bool {
    matches!(name, ".quiet" | ".assets" | ".git" | ".hg" | ".svn" | ".Trash" | ".Trashes" | ".fseventsd" | ".Spotlight-V100" | ".TemporaryItems")
}

/// The files under `dir`, relative to `root`, sorted; links are not followed.
fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = crate::vfs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
        let Ok(t) = e.file_type() else { continue };
        if t.is_symlink() { continue }
        if t.fs_is_dir() {
            if !skipped_dir(&name) { walk(root, &e.path(), out) }
        } else if t.fs_is_file() && !litter(&name) && let Ok(rel) = e.path().strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"))
        }
    }
}

/// The libraries a document in `dir` reads its relative sources from, innermost first: each folder
/// from `dir` up to `top` that is one (`.quiet/format.json`), and `top` (as `Store::library_tops`).
fn tops(top: &Path, dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = dir.ancestors().take_while(|d| d.starts_with(top) && *d != top)
        .filter(|d| d.join(crate::library_paths::INTERNAL).join("format.json").fs_is_file()).map(Path::to_path_buf).collect();
    out.push(top.to_path_buf());
    out
}

/// A source as written, as a file here: relative to each of `from` (the first that has it), or
/// absolute (moved with the library: `export_path_in`); None for a link, data, or nothing there.
fn find(src: &str, from: &[PathBuf], top: &Path) -> Option<PathBuf> {
    let src = src.trim();
    if src.is_empty() || src.starts_with("data:") || src.starts_with('#') || crate::paths::blocked_share(src) { return None }
    if let Some(p) = crate::paths::file_url(src) { return p.fs_is_file().then_some(p) }
    if src.contains("://") || src.starts_with("mailto:") { return None }
    if crate::paths::is_absolute_anywhere(src) {
        let p = PathBuf::from(src);
        if p.fs_is_absolute() && p.fs_is_file() { return Some(p) }
        return from.iter().chain(std::iter::once(&top.to_path_buf())).find_map(|t| crate::library_paths::export_path_in(t, src));
    }
    let decoded = crate::paths::percent_decode(src);
    from.iter().flat_map(|d| [crate::paths::resolve(src, d), crate::paths::resolve(&decoded, d)]).find(|p| p.fs_is_file())
}

/// Whether `src` is a reference that `find` would look for (not a link or data).
fn is_file_ref(src: &str) -> bool {
    let s = src.trim();
    !(s.is_empty() || s.starts_with("data:") || s.starts_with('#') || s.starts_with("mailto:") || (s.contains("://") && !s.starts_with("file://")))
}

struct Planner {
    /// The exported folder, canonical.
    folder: PathBuf,
    top: PathBuf,
    /// Names the zip holds already (the folder's own files and the copies), for the copies' names.
    taken: BTreeSet<String>,
    /// The folder's own files, relative to it.
    own: BTreeSet<String>,
    /// A file from outside, by its canonical path: its name in the zip.
    copies: BTreeMap<PathBuf, String>,
    /// Copies still to look into (a 数据表 named by a page: its attachments).
    tables: Vec<(String, PathBuf)>,
    missing: BTreeSet<String>,
}

impl Planner {
    /// `abs` as the zip names it (relative to its folder): the folder's own file where it is, or a copy in `assets/`.
    fn place(&mut self, abs: &Path) -> Option<String> {
        let abs = abs.fs_canonicalize().ok()?;
        if let Ok(rel) = abs.strip_prefix(&self.folder) {
            let rel = rel.to_string_lossy().replace('\\', "/");
            if self.own.contains(&rel) { return Some(rel) }
        }
        if let Some(n) = self.copies.get(&abs) { return Some(n.clone()) }
        // the part after the asset folder it was in (`files/<id>/a.pdf`), else its name
        let parts: Vec<String> = abs.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let tail = parts.iter().rposition(|p| p == ".assets" || p == "assets").filter(|&i| i + 1 < parts.len())
            .map(|i| parts[i + 1..].join("/")).unwrap_or_else(|| parts.last().cloned().unwrap_or_default());
        let mut name = format!("assets/{tail}");
        let mut n = 2;
        while self.taken.contains(&name) {
            let (dir, file) = tail.rsplit_once('/').map_or(("", tail.as_str()), |(d, f)| (d, f));
            let (stem, ext) = file.rsplit_once('.').filter(|(s, _)| !s.is_empty()).map_or((file, String::new()), |(s, e)| (s, format!(".{e}")));
            name = format!("assets/{}{stem} ({n}){ext}", if dir.is_empty() { String::new() } else { format!("{dir}/") });
            n += 1;
        }
        self.taken.insert(name.clone());
        self.copies.insert(abs.clone(), name.clone());
        if abs.extension().is_some_and(|e| e.eq_ignore_ascii_case("sqlite")) { self.tables.push((name.clone(), abs)) }
        Some(name)
    }

    /// The zip's name for a source a document at `doc` (relative to the folder) writes
    /// relative to the library (DocxXML, a board, a 数据表): None to leave it as written.
    fn library_src(&mut self, src: &str, doc: &str) -> Option<String> {
        if !is_file_ref(src) { return None }
        let dir = self.folder.join(doc).parent().map(Path::to_path_buf).unwrap_or_else(|| self.folder.clone());
        let tops = tops(&self.top, &dir);
        let Some(abs) = find(src, &tops, &self.top) else { self.missing.insert(src.to_string()); return None };
        self.place(&abs).filter(|n| n != src)
    }

    /// The same for a Markdown file at `doc`: looked for beside it first, then in the library; written relative to it.
    fn markdown_src(&mut self, src: &str, doc: &str) -> Option<String> {
        if !is_file_ref(src) { return None }
        let dir = self.folder.join(doc).parent().map(Path::to_path_buf).unwrap_or_else(|| self.folder.clone());
        let mut from = vec![dir.clone()];
        from.extend(tops(&self.top, &dir));
        let Some(abs) = find(src, &from, &self.top) else { self.missing.insert(src.to_string()); return None };
        let name = self.place(&abs)?;
        let rel = crate::paths::portable(&self.folder.join(&name), &dir)?;
        // as written already (perhaps percent-encoded): left alone
        (crate::paths::resolve(&crate::paths::percent_decode(src), &dir) != crate::paths::resolve(&rel, &dir)).then_some(rel)
    }
}

/// The plan for exporting `folder` (in the top-level folder `top`, or `top` itself) as a zip. Nothing is written.
pub fn plan(top: &Path, folder: &Path) -> Result<Plan> {
    let top = top.fs_canonicalize().with_context(|| format!("{}", top.display()))?;
    let folder = folder.fs_canonicalize().with_context(|| format!("{}", folder.display()))?;
    anyhow::ensure!(folder.fs_is_dir(), "not a folder: {}", folder.display());
    let top = if folder.starts_with(&top) { top } else { folder.clone() };
    let mut files = vec![];
    walk(&folder, &folder, &mut files);
    let own: BTreeSet<String> = files.iter().cloned().collect();
    let mut p = Planner { taken: own.clone(), own, folder: folder.clone(), top, copies: BTreeMap::new(), tables: vec![], missing: BTreeSet::new() };
    let mut entries = vec![];
    for rel in &files {
        let abs = folder.join(rel);
        let name = rel.rsplit('/').next().unwrap_or(rel);
        let data = match crate::doc_kind::kind_of_name(name) {
            Some((DocKind::Doc, true)) => markdown(&mut p, &abs, rel),
            Some((DocKind::Doc, false)) if name.to_ascii_lowercase().ends_with(".xml") => docxml(&mut p, &abs, rel),
            Some((DocKind::Board, _)) => board(&mut p, &abs, rel),
            Some((DocKind::Table, _)) => table(&mut p, &abs, rel),
            _ => None,
        };
        entries.push(Entry { name: rel.clone(), data: data.unwrap_or(Data::File(abs)) });
    }
    // the copies, and a copied 数据表's own attachments (which may bring more)
    let mut done = BTreeSet::new();
    while let Some((name, abs)) = p.tables.pop() {
        if !done.insert(name.clone()) { continue }
        let data = table(&mut p, &abs, &name).unwrap_or(Data::File(abs));
        entries.push(Entry { name, data });
    }
    let copied = p.copies.len();
    for (abs, name) in &p.copies {
        if !done.contains(name) { entries.push(Entry { name: name.clone(), data: Data::File(abs.clone()) }) }
    }
    let root = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Quiet".into());
    Ok(Plan { root, entries, copied, missing: p.missing.into_iter().collect() })
}

fn read_text(abs: &Path) -> Option<String> { crate::vfs::read(abs).ok().and_then(|b| String::from_utf8(b).ok()) }

/// A DocxXML page with its sources (pictures, attachments, the cover, a board's pictures, a 数据表's file) named from the folder.
fn docxml(p: &mut Planner, abs: &Path, rel: &str) -> Option<Data> {
    let text = read_text(abs)?;
    let mut doc = crate::docxml::parse(&text).ok()?;
    let mut changed = false;
    doc.map_sources(|s| { let n = p.library_src(s, rel); changed |= n.is_some(); n });
    fn walk(blocks: &mut [crate::model::Block], f: &mut dyn FnMut(&str) -> Option<String>, changed: &mut bool) {
        use crate::model::BlockKind;
        for b in blocks {
            match &mut b.kind {
                BlockKind::Board(bd) => {
                    let news: Vec<(String, String)> = bd.files.iter().filter_map(|(k, fl)| fl.path.as_deref().and_then(&mut *f).map(|n| (k.clone(), n))).collect();
                    if !news.is_empty() {
                        let bd = std::sync::Arc::make_mut(bd);
                        for (k, n) in news { if let Some(fl) = bd.files.get_mut(&k) { fl.path = Some(n) } }
                        *changed = true;
                    }
                }
                BlockKind::DataTable(t) => if let Some(n) = f(&t.src) { t.src = n; *changed = true },
                BlockKind::Table(t) => for cell in t.rows.iter_mut().flatten() { walk(&mut cell.blocks, f, changed) },
                _ => {}
            }
            walk(&mut b.children, f, changed);
        }
    }
    walk(&mut doc.blocks, &mut |s| p.library_src(s, rel), &mut changed);
    changed.then(|| Data::Bytes(crate::docxml::serialize(&doc).into_bytes()))
}

/// A Markdown file with its pictures (`![](…)`, `<img src>`) and attachments (a link to a file that
/// isn't a note) named relative to it; the rest of the text, code included, exactly as written.
fn markdown(p: &mut Planner, abs: &Path, rel: &str) -> Option<Data> {
    let text = read_text(abs)?;
    let out = markdown_text(p, &text, rel);
    (out != text).then(|| Data::Bytes(out.into_bytes()))
}

fn markdown_text(p: &mut Planner, text: &str, rel: &str) -> String {
    static LINK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"(!?)\[(?:[^\]\\]|\\.)*\]\(\s*(<[^>\n]*>|[^)\s]+(?:\([^)\s]*\)[^)\s]*)*)"#).unwrap());
    static IMG: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"<img\s[^>]*?\bsrc\s*=\s*["']([^"']+)["']"#).unwrap());
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<String> = None;
    for line in text.split_inclusive('\n') {
        let t = line.trim_start();
        let mark: String = t.chars().take_while(|&c| c == '`' || c == '~').collect();
        if let Some(f) = &fence {
            if mark.len() >= f.len() && mark.starts_with(&f[..1]) && t[mark.len()..].trim().is_empty() { fence = None }
            out.push_str(line);
            continue;
        }
        if mark.len() >= 3 && (mark.chars().all(|c| c == '`') || mark.chars().all(|c| c == '~')) { fence = Some(mark); out.push_str(line); continue }
        let mut edits: Vec<(std::ops::Range<usize>, String)> = vec![];
        for c in LINK.captures_iter(line) {
            let m = c.get(2).unwrap();
            let raw = m.as_str();
            let dest = raw.strip_prefix('<').and_then(|d| d.strip_suffix('>')).unwrap_or(raw);
            // a link to a note stays a link; only a picture or another file is carried along
            let image = !c[1].is_empty();
            if !image && (crate::doc_kind::kind_of_name(&crate::paths::percent_decode(dest)).is_some() || dest.ends_with('/')) { continue }
            if let Some(new) = p.markdown_src(dest, rel) { edits.push((m.range(), encode(&new))) }
        }
        for c in IMG.captures_iter(line) {
            let m = c.get(1).unwrap();
            if let Some(new) = p.markdown_src(m.as_str(), rel) { edits.push((m.range(), encode(&new).replace('"', "%22"))) }
        }
        edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
        let mut line = line.to_string();
        for (r, new) in edits { line.replace_range(r, &new) }
        out.push_str(&line);
    }
    out
}

/// A path as a Markdown link's destination: what would end it or be read as encoded, percent-encoded.
fn encode(path: &str) -> String {
    let mut s = String::with_capacity(path.len());
    for c in path.chars() {
        match c { '%' => s.push_str("%25"), ' ' => s.push_str("%20"), '(' => s.push_str("%28"), ')' => s.push_str("%29"), '<' => s.push_str("%3C"), '>' => s.push_str("%3E"), c => s.push(c) }
    }
    s
}

/// A board's pictures (`files[].path`), named from the folder; the rest of the file as written.
fn board(p: &mut Planner, abs: &Path, rel: &str) -> Option<Data> {
    let text = read_text(abs)?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let mut out = text.clone();
    for f in v.get("files").and_then(|f| f.as_object()).into_iter().flat_map(|m| m.values()) {
        let Some(src) = f.get("path").and_then(|s| s.as_str()) else { continue };
        let Some(new) = p.library_src(src, rel) else { continue };
        // the path as JSON writes it, wherever it is the value of a `"path"`
        let (old, new) = (serde_json::to_string(src).ok()?, serde_json::to_string(&new).ok()?);
        let re = regex::Regex::new(&format!(r#""path"\s*:\s*{}"#, regex::escape(&old))).ok()?;
        out = re.replace_all(&out, |_: &regex::Captures| format!("\"path\":{new}")).into_owned();
    }
    (out != text).then(|| Data::Bytes(out.into_bytes()))
}

/// A 数据表 file as it is now (a snapshot, SQLite's own), its attachments (`{"path": …}`) named from the folder.
fn table(p: &mut Planner, abs: &Path, rel: &str) -> Option<Data> {
    let text = crate::table::sqlite::all_text(abs).ok()?;
    let re = regex::Regex::new(r#""path"\s*:\s*("(?:[^"\\]|\\.)*")"#).ok()?;
    let mut swaps = vec![];
    for c in re.captures_iter(&text) {
        let Ok(src) = serde_json::from_str::<String>(&c[1]) else { continue };
        if let Some(new) = p.library_src(&src, rel) && !swaps.iter().any(|(o, _)| *o == src) { swaps.push((src, new)) }
    }
    if swaps.is_empty() { return None }
    let tmp = crate::vfs::temp_dir().join(format!("quiet-zip-{}-{}.sqlite", crate::vfs::process_id(), uuid::Uuid::new_v4()));
    let snap = (|| -> Result<Vec<u8>> {
        let conn = rusqlite::Connection::open_with_flags(abs, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.execute("VACUUM INTO ?1", [tmp.to_string_lossy().as_ref()])?;
        drop(conn);
        // as JSON writes both (a `/` is not escaped; a `"` or `\` is)
        for (old, new) in &swaps {
            let (o, n) = (serde_json::to_string(old)?, serde_json::to_string(new)?);
            crate::table::sqlite::replace_text(&tmp, &o, &n)?;
        }
        Ok(std::fs::read(&tmp)?)
    })();
    let _ = std::fs::remove_file(&tmp);
    snap.ok().map(Data::Bytes)
}

// ---------------------------------------------------------------- the zip

/// What `export` did: the zip, how many files went in, the copies brought in, and the sources not found.
#[derive(Clone, Debug)]
pub struct Exported { pub zip: PathBuf, pub files: usize, pub copied: usize, pub missing: Vec<String> }

/// `folder` (in top-level folder `top`) as the zip `out`: `plan`, then `write_zip`.
pub fn export(top: &Path, folder: &Path, out: &Path) -> Result<Exported> {
    let plan = plan(top, folder)?;
    write_zip(&plan, out)?;
    Ok(Exported { zip: out.to_path_buf(), files: plan.entries.len(), copied: plan.copied, missing: plan.missing })
}

/// Already compressed: stored as it is.
fn packed(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "avif" | "zip" | "gz" | "xz" | "bz2" | "7z" | "rar" | "mp3" | "m4a" | "aac" | "mp4" | "mov" | "m4v" | "webm" | "docx" | "xlsx" | "pptx" | "epub" | "woff" | "woff2")
}

/// MS-DOS date and time (local), as zip keeps them.
fn dos_time(secs: u64) -> (u16, u16) {
    let secs = secs.max(315_532_800); // 1980-01-01, the earliest it holds
    let (y, mo, d, h, mi) = crate::time::civil(secs);
    let s = ((secs as i64 + crate::time::local_offset()).rem_euclid(60)) as u16;
    let date = (((y - 1980).clamp(0, 127) as u16) << 9) | ((mo as u16) << 5) | d as u16;
    (((h as u16) << 11) | ((mi as u16) << 5) | (s / 2), date)
}

struct Written { name: Vec<u8>, method: u16, crc: u32, size: u64, packed: u64, offset: u64, time: (u16, u16), dir: bool }

const BIG: u64 = 0xFFFF_FFFF;

/// The zip of `plan`, written to a file beside `out` and moved into place once whole.
pub fn write_zip(plan: &Plan, out: &Path) -> Result<()> {
    use std::io::{Seek, Write};
    let part = out.with_file_name(format!(".{}.part", out.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    let result = (|| -> Result<()> {
        let file = std::fs::File::create(&part).with_context(|| format!("{}", part.display()))?;
        let mut w = std::io::BufWriter::with_capacity(1 << 20, file);
        let mut done: Vec<Written> = vec![];
        let now = crate::time::now();
        // the folders, each once, before what is in them
        let mut dirs = BTreeSet::new();
        dirs.insert(String::new());
        for e in &plan.entries {
            let mut at = String::new();
            for part in e.name.split('/').collect::<Vec<_>>().split_last().map(|(_, d)| d.to_vec()).unwrap_or_default() {
                at = if at.is_empty() { part.to_string() } else { format!("{at}/{part}") };
                dirs.insert(at.clone());
            }
        }
        for d in &dirs {
            let name = if d.is_empty() { format!("{}/", plan.root) } else { format!("{}/{d}/", plan.root) };
            let offset = w.stream_position()?;
            let rec = Written { name: name.into_bytes(), method: 0, crc: 0, size: 0, packed: 0, offset, time: dos_time(now), dir: true };
            local_header(&mut w, &rec, false)?;
            done.push(rec);
        }
        for e in &plan.entries {
            let (len, modified) = match &e.data {
                Data::File(p) => { let m = std::fs::metadata(p).with_context(|| format!("{}", p.display()))?; (m.len(), crate::vfs::file_times(p).map_or(now, |(_, c)| c)) }
                Data::Bytes(b) => (b.len() as u64, now),
            };
            let deflate = !packed(&e.name) && len > 64;
            let zip64 = len >= BIG - (BIG >> 4);
            let offset = w.stream_position()?;
            let mut rec = Written { name: format!("{}/{}", plan.root, e.name).into_bytes(), method: if deflate { 8 } else { 0 }, crc: 0, size: 0, packed: 0, offset, time: dos_time(modified), dir: false };
            local_header(&mut w, &rec, zip64)?;
            let start = w.stream_position()?;
            let mut crc = flate2::Crc::new();
            let mut size = 0u64;
            let mut feed = |r: &mut dyn std::io::Read, sink: &mut dyn Write| -> Result<()> {
                let mut buf = vec![0u8; 1 << 16];
                loop {
                    let n = r.read(&mut buf)?;
                    if n == 0 { return Ok(()) }
                    crc.update(&buf[..n]);
                    size += n as u64;
                    sink.write_all(&buf[..n])?;
                }
            };
            let mut reader: Box<dyn std::io::Read> = match &e.data {
                Data::File(p) => Box::new(std::fs::File::open(p).with_context(|| format!("{}", p.display()))?),
                Data::Bytes(b) => Box::new(std::io::Cursor::new(b.as_slice())),
            };
            if deflate {
                let mut z = flate2::write::DeflateEncoder::new(&mut w, flate2::Compression::default());
                feed(&mut reader, &mut z)?;
                z.finish()?;
            } else {
                feed(&mut reader, &mut w)?;
            }
            let end = w.stream_position()?;
            rec.crc = crc.sum();
            rec.size = size;
            rec.packed = end - start;
            anyhow::ensure!(zip64 || (rec.size < BIG && rec.packed < BIG), "{} grew past 4 GB while it was zipped", e.name);
            // the sizes, now known, into the local header
            w.seek(std::io::SeekFrom::Start(offset + 14))?;
            w.write_all(&rec.crc.to_le_bytes())?;
            if zip64 {
                w.seek(std::io::SeekFrom::Start(offset + 30 + rec.name.len() as u64 + 4))?;
                w.write_all(&rec.size.to_le_bytes())?;
                w.write_all(&rec.packed.to_le_bytes())?;
            } else {
                w.write_all(&(rec.packed as u32).to_le_bytes())?;
                w.write_all(&(rec.size as u32).to_le_bytes())?;
            }
            w.seek(std::io::SeekFrom::Start(end))?;
            done.push(rec);
        }
        central(&mut w, &done)?;
        w.flush()?;
        let file = w.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(e) = result { let _ = std::fs::remove_file(&part); return Err(e) }
    std::fs::rename(&part, out).with_context(|| format!("{}", out.display()))?;
    Ok(())
}

fn local_header(w: &mut impl std::io::Write, r: &Written, zip64: bool) -> Result<()> {
    let mut h = Vec::with_capacity(30 + r.name.len() + 20);
    h.extend(0x0403_4b50u32.to_le_bytes());
    h.extend((if zip64 { 45u16 } else { 20 }).to_le_bytes());
    h.extend(0x0800u16.to_le_bytes()); // UTF-8 names
    h.extend(r.method.to_le_bytes());
    h.extend(r.time.0.to_le_bytes());
    h.extend(r.time.1.to_le_bytes());
    h.extend(r.crc.to_le_bytes());
    let sizes: u32 = if zip64 { u32::MAX } else { 0 };
    h.extend(sizes.to_le_bytes());
    h.extend(sizes.to_le_bytes());
    h.extend((r.name.len() as u16).to_le_bytes());
    h.extend((if zip64 { 20u16 } else { 0 }).to_le_bytes());
    h.extend(&r.name);
    if zip64 { h.extend(1u16.to_le_bytes()); h.extend(16u16.to_le_bytes()); h.extend([0u8; 16]); }
    w.write_all(&h)?;
    Ok(())
}

/// The central directory and its end (ZIP64's too, when anything passes the old limits).
fn central(w: &mut (impl std::io::Write + std::io::Seek), done: &[Written]) -> Result<()> {
    let start = w.stream_position()?;
    for r in done {
        let mut extra = vec![];
        if r.size >= BIG { extra.extend(r.size.to_le_bytes()) }
        if r.packed >= BIG { extra.extend(r.packed.to_le_bytes()) }
        if r.offset >= BIG { extra.extend(r.offset.to_le_bytes()) }
        let mut h = Vec::with_capacity(46 + r.name.len() + 20);
        h.extend(0x0201_4b50u32.to_le_bytes());
        h.extend((0x0300u16 | 45).to_le_bytes()); // made by: Unix, 4.5
        h.extend((if extra.is_empty() { 20u16 } else { 45 }).to_le_bytes());
        h.extend(0x0800u16.to_le_bytes());
        h.extend(r.method.to_le_bytes());
        h.extend(r.time.0.to_le_bytes());
        h.extend(r.time.1.to_le_bytes());
        h.extend(r.crc.to_le_bytes());
        h.extend((r.packed.min(BIG) as u32).to_le_bytes());
        h.extend((r.size.min(BIG) as u32).to_le_bytes());
        h.extend((r.name.len() as u16).to_le_bytes());
        h.extend((if extra.is_empty() { 0u16 } else { extra.len() as u16 + 4 }).to_le_bytes());
        h.extend(0u16.to_le_bytes()); // comment
        h.extend(0u16.to_le_bytes()); // disk
        h.extend(0u16.to_le_bytes()); // internal attributes
        let mode: u32 = if r.dir { 0o040755 } else { 0o100644 };
        h.extend((mode << 16 | if r.dir { 0x10 } else { 0 }).to_le_bytes());
        h.extend((r.offset.min(BIG) as u32).to_le_bytes());
        h.extend(&r.name);
        if !extra.is_empty() { h.extend(1u16.to_le_bytes()); h.extend((extra.len() as u16).to_le_bytes()); h.extend(extra); }
        w.write_all(&h)?;
    }
    let end = w.stream_position()?;
    let (count, size) = (done.len() as u64, end - start);
    if count >= 0xFFFF || size >= BIG || start >= BIG {
        let mut z = vec![];
        z.extend(0x0606_4b50u32.to_le_bytes());
        z.extend(44u64.to_le_bytes());
        z.extend(45u16.to_le_bytes());
        z.extend(45u16.to_le_bytes());
        z.extend(0u32.to_le_bytes());
        z.extend(0u32.to_le_bytes());
        z.extend(count.to_le_bytes());
        z.extend(count.to_le_bytes());
        z.extend(size.to_le_bytes());
        z.extend(start.to_le_bytes());
        z.extend(0x0706_4b50u32.to_le_bytes());
        z.extend(0u32.to_le_bytes());
        z.extend(end.to_le_bytes());
        z.extend(1u32.to_le_bytes());
        w.write_all(&z)?;
    }
    let mut e = vec![];
    e.extend(0x0605_4b50u32.to_le_bytes());
    e.extend([0u8; 4]);
    e.extend((count.min(0xFFFF) as u16).to_le_bytes());
    e.extend((count.min(0xFFFF) as u16).to_le_bytes());
    e.extend((size.min(BIG) as u32).to_le_bytes());
    e.extend((start.min(BIG) as u32).to_le_bytes());
    e.extend(0u16.to_le_bytes());
    w.write_all(&e)?;
    Ok(())
}

#[cfg(test)]
mod tests;
