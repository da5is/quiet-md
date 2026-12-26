//! A conflict record (cloud-sync.md §6.5), what it holds and how a pick is applied: kept in the app's
//! data, never in the folder. Cloud sync writes one for each conflict it finds, and so does a save over
//! a change made outside (`store::Store::save_editor_since`); `remote::cloud::conflict` lists and settles them.

use crate::merge::Conflict as Place;
use crate::merge_file::{self, Kind};
use crate::model::{Block, Document};
use crate::vfs::PathExt as _;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    /// The file's path in the folder when the conflict was found.
    pub path: String,
    /// The other device's whole file, as it was.
    #[serde(with = "b64")]
    pub theirs: Vec<u8>,
    pub theirs_device: String,
    /// That device's id, where known (records from before it was kept have none).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub theirs_device_id: String,
    /// Where ours was kept over theirs; empty: the whole file (not a document, or no common base).
    pub regions: Vec<Region>,
    /// Milliseconds since 1970.
    pub time: u64,
    /// Reversed (`engine::Found::reverse`): the file took the other device's
    /// blocks, which it kept over ours in a conflict; `theirs` holds ours that
    /// lost. Picks keep their meaning on the file: Mine leaves it, Theirs puts
    /// ours back, Both keeps both.
    #[serde(default)]
    pub reverse: bool,
    /// Not another device's: a program on this computer (an agent, a script) changed the file
    /// while it was edited here, and the editor's save merged the two (`Store::save_editor_since`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outside: bool,
    /// The side that lost is nowhere else here: kept even against another app on this computer
    /// (`moot`). Every record sync makes now, but the reversed; older ones without it went to the later write.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unkept: bool,
}

/// One place where ours was kept: `len` blocks from `start` among the
/// children of the block at `parent` (indices; empty: the document's own
/// blocks), as the merged file had them, with both sides' blocks as DocxXML.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    pub parent: Vec<usize>,
    pub start: usize,
    pub len: usize,
    /// Our blocks there (what the file had), to find them again after edits.
    pub ours: String,
    /// Their blocks there, which lost.
    pub theirs: String,
    /// The document's title, icon or cover conflicted instead of blocks.
    #[serde(default)]
    pub head: bool,
}

/// What the person picked on a bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick { Mine, Theirs, Both }

fn fragment(blocks: &[Block]) -> String {
    crate::docxml::serialize(&Document { title: Default::default(), icon: None, cover: None, blocks: blocks.to_vec(), props: None, comments: vec![] })
}

/// The record for a conflict sync just found (`engine::Found`).
pub fn from_found(path: &str, merged: &[u8], theirs: &[u8], places: &[Place], device: &str, time: u64) -> Conflict {
    let doc = merge_file::parse_doc(merged, Kind::of_name(path));
    let regions = places.iter().filter_map(|p| match p {
        Place::Blocks { parent, start, len, theirs } => {
            let list = siblings(doc.as_ref()?, parent)?;
            let ours = list.get(*start..*start + *len)?;
            Some(Region { parent: parent.clone(), start: *start, len: *len, ours: fragment(ours), theirs: fragment(theirs), head: false })
        }
        _ => Some(Region { parent: vec![], start: 0, len: 0, ours: String::new(), theirs: String::new(), head: true }),
    }).collect();
    Conflict { path: path.into(), theirs: theirs.to_vec(), theirs_device: device.into(), theirs_device_id: String::new(), regions, time, reverse: false, outside: false, unkept: false }
}

fn siblings<'a>(doc: &'a Document, parent: &[usize]) -> Option<&'a Vec<Block>> {
    let mut list = &doc.blocks;
    for &i in parent { list = &list.get(i)?.children }
    Some(list)
}

fn siblings_mut<'a>(doc: &'a mut Document, parent: &[usize]) -> Option<&'a mut Vec<Block>> {
    let mut list = &mut doc.blocks;
    for &i in parent { list = &mut list.get_mut(i)?.children }
    Some(list)
}

fn blocks_of(xml: &str) -> Vec<Block> { if xml.is_empty() { vec![] } else { crate::docxml::parse(xml).map(|d| d.blocks).unwrap_or_default() } }

/// The file `current` with `pick` applied to every region of `c`; None
/// when nothing changes (Mine). A region whose blocks were edited since and
/// aren't found takes theirs where ours was, Theirs as Both.
/// A whole-file conflict with Theirs takes their file; with Both, their
/// blocks go after ours. Regions whose blocks were changed since are left.
pub fn apply(current: &[u8], c: &Conflict, pick: Pick) -> Option<Vec<u8>> {
    if pick == Pick::Mine { return None }
    let kind = Kind::of_name(&c.path);
    let whole = c.regions.is_empty() || c.regions.iter().all(|r| r.head);
    if whole && pick == Pick::Theirs { return Some(c.theirs.clone()) }
    let mut doc = merge_file::parse_doc(current, kind)?;
    if whole {
        doc.blocks.extend(merge_file::parse_doc(&c.theirs, kind)?.blocks);
    } else {
        let mut regions: Vec<&Region> = c.regions.iter().filter(|r| !r.head).collect();
        // Last first, so earlier positions stay right.
        regions.sort_by(|a, b| [&b.parent[..], &[b.start]].concat().cmp(&[&a.parent[..], &[a.start]].concat()));
        let mut changed = false;
        for r in regions {
            let Some(list) = siblings_mut(&mut doc, &r.parent) else { continue };
            let key = |bs: &[Block]| fragment(bs);
            // Where ours is now: where it was, or the nearest run equal to it.
            let at = if list.get(r.start..r.start + r.len).is_some_and(|bs| key(bs) == r.ours) { Some(r.start) }
                else if r.len == 0 { Some(r.start.min(list.len())) }
                else { (0..=list.len().saturating_sub(r.len)).filter(|&i| key(&list[i..i + r.len]) == r.ours).min_by_key(|&i| i.abs_diff(r.start)) };
            let theirs = blocks_of(&r.theirs);
            // ours edited since and not found: theirs goes where ours was, for either pick (the bar said so)
            let Some(at) = at else { if theirs.is_empty() { continue } let at = r.start.min(list.len()); list.splice(at..at, theirs); changed = true; continue };
            match pick {
                Pick::Theirs => { list.splice(at..at + r.len, theirs); }
                _ => { let end = at + r.len; list.splice(end..end, theirs); }
            }
            changed = true;
        }
        if !changed { return None }
    }
    Some(merge_file::write_doc(&doc, std::str::from_utf8(current).unwrap_or(""), kind).into_bytes())
}

/// Whether a reversed record has nothing left to tell: the blocks of ours it says lost are in
/// `current` again, every one (the device that kept its own over them then picked 都保留, or
/// took them). A whole-file one when the file is ours again. Other records are the person's to pick.
pub fn settled(c: &Conflict, current: &[u8]) -> bool {
    if !c.reverse { return false }
    let regions: Vec<&Region> = c.regions.iter().filter(|r| !r.head).collect();
    if regions.is_empty() { return current == c.theirs.as_slice() }
    let Some(doc) = merge_file::parse_doc(current, Kind::of_name(&c.path)) else { return false };
    fn holds(list: &[Block], run: &str, n: usize) -> bool {
        (n <= list.len() && (0..=list.len() - n).any(|i| fragment(&list[i..i + n]) == run)) || list.iter().any(|b| holds(&b.children, run, n))
    }
    regions.iter().all(|r| {
        let lost = blocks_of(&r.theirs);
        !lost.is_empty() && holds(&doc.blocks, &fragment(&lost), lost.len())
    })
}

// ------------------------------------------------------------ on disk

/// The folder that holds one top-level folder's records.
pub fn dir(app_data: &Path, root_key: &str) -> PathBuf { app_data.join("roots").join(root_key).join("conflicts") }

pub fn path_id(path: &str) -> String { let mut h = sha1_smol::Sha1::new(); h.update(path.as_bytes()); h.digest().to_string()[..16].to_string() }

/// Writes a record; returns its file.
pub fn save(app_data: &Path, root_key: &str, c: &Conflict) -> Result<PathBuf, String> {
    let d = dir(app_data, root_key).join(path_id(&c.path));
    crate::vfs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    // (two found in one millisecond: the later one a file of its own)
    let p = (c.time..).map(|t| d.join(format!("{t}.json"))).find(|p| !p.fs_exists()).expect("a free time");
    let bytes = serde_json::to_vec_pretty(c).map_err(|e| e.to_string())?;
    crate::disk::write_atomic(&p, &bytes).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(p)
}

/// Every record of a top-level folder, as it is on disk.
pub(crate) fn read_all(app_data: &Path, root_key: &str) -> Vec<(PathBuf, Conflict)> {
    let files = |d: PathBuf| crate::vfs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path());
    files(dir(app_data, root_key)).flat_map(files).filter_map(|p| { let c = serde_json::from_slice(&crate::vfs::read(&p).ok()?).ok()?; Some((p, c)) }).collect()
}

/// Whether `dir` is where one top-level folder's records are.
pub(crate) fn is_dir(dir: &Path) -> bool { dir.ends_with("conflicts") && dir.starts_with(crate::app_dirs::local_data_dir().join("roots")) }

/// What the records in `dir` ([`dir`]) keep of either side, a text each. One that can't be read is an error.
pub(crate) fn texts(dir: &Path) -> anyhow::Result<Vec<String>> {
    let mut out = vec![];
    for d in crate::vfs::read_dir(dir)?.flatten() {
        for f in crate::vfs::read_dir(d.path())?.flatten().filter(|f| f.path().extension().is_some_and(|x| x == "json")) {
            let c: Conflict = serde_json::from_slice(&crate::vfs::read(f.path())?).map_err(|e| anyhow::anyhow!("{}: {e}", f.path().display()))?;
            out.push(String::from_utf8_lossy(&c.theirs).into_owned());
            out.extend(c.regions.into_iter().flat_map(|r| [r.ours, r.theirs]));
        }
    }
    Ok(out)
}

mod b64 {
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(b: &[u8], s: S) -> Result<S::Ok, S::Error> { s.serialize_str(&base64::engine::general_purpose::STANDARD.encode(b)) }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        base64::engine::general_purpose::STANDARD.decode(s).map_err(serde::de::Error::custom)
    }
}
