//! @文档 and links between the pages of a synced folder (docs/design/feishu-sync.md §5.2).
//!
//! - Up: an @文档 of a page that has its node becomes Feishu's `<cite type="doc" doc-id>`; a
//!   link to such a page (a relative path, `[[page]]`, with a heading or not) becomes its web
//!   address, a heading as the block's anchor (`#<block id>`, found in that page's base here).
//! - Down: a cite of a page of the folder is its @文档 again; of a document elsewhere, a link to
//!   its address (the lens takes the two for one, so neither goes back changed); a link to a
//!   page of the folder its path from this page again, the anchor its heading.
//!
//! Links to files and other places stay lost, as before.

use super::*;
use crate::model::{Inline, InlineDocLink, InlineKind, Marks};
use std::cell::RefCell;

/// A page of the folder others may point at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkPage {
    /// Its id here (an @文档's).
    pub id: String,
    /// Its path in the folder, as `DocOptions::path` gives a page's.
    pub path: String,
    pub title: String,
    /// Its document on Feishu (a cite's `doc-id`), its node and web address.
    pub obj: String,
    pub node: String,
    pub url: String,
}

/// The pages of a synced folder that have their nodes: what mentions and links can point at.
#[derive(Default)]
pub struct PageMap<'a> {
    pub pages: Vec<LinkPage>,
    /// Feishu's web address (`https://feishu.cn`): a document outside the folder opens under it.
    pub web: String,
    /// Where the documents' bases are kept: a heading ⇄ its block's id on Feishu.
    pub dir: Option<&'a StateDir>,
    heads: RefCell<HashMap<String, Vec<(String, String)>>>,
}

impl<'a> PageMap<'a> {
    pub fn new(pages: Vec<LinkPage>, web: &str, dir: Option<&'a StateDir>) -> Self { PageMap { pages, web: web.trim_end_matches('/').into(), dir, heads: Default::default() } }

    /// The folder's pages as listed, those linked to a document.
    pub fn of(pages: &[Page], web: &str, dir: Option<&'a StateDir>) -> Self {
        let list = pages.iter().filter(|p| !p.external && p.table.is_none()).filter_map(|p| {
            let l = p.link.as_ref().filter(|l| !l.obj.is_empty())?;
            Some(LinkPage { id: p.id.clone(), path: p.path.clone(), title: p.title.clone(), obj: l.obj.clone(), node: l.node.clone(), url: l.url.clone() })
        }).collect();
        Self::new(list, web, dir)
    }

    fn by_id(&self, id: &str) -> Option<&LinkPage> { self.pages.iter().find(|p| p.id == id) }
    fn by_token(&self, t: &str) -> Option<&LinkPage> { self.pages.iter().find(|p| p.obj == t || !p.node.is_empty() && p.node == t) }

    /// A document's address on Feishu.
    fn doc_url(&self, obj: &str) -> String { format!("{}/docx/{obj}", self.web) }
    fn url_of(&self, p: &LinkPage) -> String { if p.url.is_empty() { self.doc_url(&p.obj) } else { p.url.clone() } }

    /// The page a link from the page at `from` names, and the heading after `#` ("" none).
    fn resolve(&self, from: &str, href: &str) -> Option<(&LinkPage, String)> {
        if let Some(raw) = href.strip_prefix("quiet-wiki:") {
            let (name, anchor) = crate::markdown::wiki_parts(raw);
            let name = name.to_lowercase();
            let p = self.pages.iter().find(|p| stem(&p.path).to_lowercase() == name).or_else(|| self.pages.iter().find(|p| p.title.to_lowercase() == name))?;
            // (a block's id, `^…`, is no heading)
            return Some((p, if anchor.starts_with('^') { String::new() } else { anchor.to_string() }));
        }
        if href.contains("://") || href.starts_with("mailto:") || href.starts_with("quietmd:") { return None }
        let (name, anchor) = href.split_once('#').unwrap_or((href, ""));
        let name = crate::paths::percent_decode(name);
        let anchor = crate::paths::percent_decode(anchor);
        let target = if name.is_empty() { norm(from) } else { norm(&format!("{}/{name}", parent(from))) };
        let p = self.pages.iter().find(|p| norm(&p.path) == target)?;
        Some((p, anchor))
    }

    /// Each heading of `obj`'s base: (its block's id on Feishu, its anchor here).
    fn headings(&self, obj: &str) -> Vec<(String, String)> {
        if let Some(h) = self.heads.borrow().get(obj) { return h.clone() }
        let found = (|| {
            let base = self.dir?.doc(obj).ok()?.base?;
            let t = read_tagged(&base.xml).ok()?;
            let mut ids = HashMap::new();
            fn walk(bs: &[Block], is: &[Ids], out: &mut HashMap<crate::model::BlockId, String>) { for (b, i) in bs.iter().zip(is) { out.insert(b.id, i.id.clone()); walk(&b.children, &i.children, out) } }
            walk(&t.doc.blocks, &t.ids, &mut ids);
            Some(crate::markdown::heading_anchors(&t.doc).into_iter().filter_map(|(b, _, a)| Some((ids.get(&b)?.clone(), a))).collect::<Vec<_>>())
        })().unwrap_or_default();
        self.heads.borrow_mut().insert(obj.into(), found.clone());
        found
    }

    /// Where a link goes on Feishu: the page's address, the heading's block as its anchor.
    pub(super) fn link_out(&self, from: &str, href: &str) -> Option<String> {
        let (p, anchor) = self.resolve(from, href)?;
        let url = self.url_of(p);
        if anchor.is_empty() { return Some(url) }
        let key = crate::markdown::heading_slug(&anchor);
        let hs = self.headings(&p.obj);
        let hit = hs.iter().find(|(_, a)| *a == key || *a == anchor.to_lowercase()).map(|(id, _)| id.clone());
        Some(match hit { Some(id) => format!("{url}#{id}"), None => url })
    }

    /// A mention (a page id) or a link the last push couldn't point at Feishu now can.
    pub fn would_map(&self, from: &str, s: &str) -> bool { self.by_id(s).is_some() || self.resolve(from, s).is_some() }

    /// An @文档 of a page with its node as Feishu writes it.
    pub(super) fn cite(&self, from: &str, l: &InlineDocLink) -> Option<String> {
        let p = self.by_id(&l.id).or_else(|| self.resolve(from, &l.id).map(|(p, _)| p))?;
        // Its title as Feishu reads it back (the document's own, whatever the mention says).
        let title = if p.title.is_empty() { l.title.clone() } else { p.title.clone() };
        Some(crate::docxml::to_inline(InlineKind::DocLink(InlineDocLink { id: p.obj.clone(), title })).xml)
    }

    /// Feishu's mentions and links in `d` (what didn't lift back to the local ones) as this
    /// folder writes them, for the page at `from`.
    pub(super) fn bring_in(&self, from: &str, d: &mut Document) {
        fn walk(bs: &mut [Block], f: &dyn Fn(&RichText) -> Option<RichText>) {
            for b in bs {
                if let Some(t) = f(&b.text) { b.text = t }
                if let BlockKind::Table(t) = &mut b.kind { for c in t.rows.iter_mut().flatten() { walk(&mut c.blocks, f) } }
                walk(&mut b.children, f);
            }
        }
        walk(&mut d.blocks, &|t| self.rich_in(from, t));
    }

    fn rich_in(&self, from: &str, t: &RichText) -> Option<RichText> {
        let feishu = |m: &Marks| m.link.as_deref().is_some_and(|l| lens::feishu_doc(l).is_some()) || matches!(m.inline.as_ref().map(|i| &i.kind), Some(InlineKind::DocLink(_)));
        if !t.runs.iter().any(|r| feishu(&r.marks)) { return None }
        let mut out = RichText::default();
        for (r, m) in t.spans() {
            let mut m = m.clone();
            if let Some(l) = m.link.clone() && let Some(local) = self.link_in(from, &l) { m.link = Some(local) }
            let Some(Inline { kind: InlineKind::DocLink(l), .. }) = &m.inline else { out.push(&t.text[r], m); continue };
            let l = l.clone();
            for _ in t.text[r].chars() {
                match self.by_token(&l.id) {
                    Some(p) => out.push("\u{fffc}", Marks { inline: Some(crate::docxml::to_inline(InlineKind::DocLink(InlineDocLink { id: p.id.clone(), title: l.title.clone() }))), ..m.clone() }),
                    // Already a page's (it lifted back as it was), or a document elsewhere: its address.
                    None if self.by_id(&l.id).is_some() => out.push("\u{fffc}", m.clone()),
                    None => out.push(&l.title, Marks { inline: None, link: Some(self.doc_url(&l.id)), ..m.clone() }),
                }
            }
        }
        Some(out)
    }

    /// A Feishu address of a page here as the link from `from` to it (and its heading).
    fn link_in(&self, from: &str, url: &str) -> Option<String> {
        let key = lens::feishu_doc(url)?;
        let key = key.strip_prefix("feishu-doc:")?;
        let (token, block) = key.split_once('#').unwrap_or((key, ""));
        let p = self.by_token(token)?;
        let anchor = if block.is_empty() { None } else { self.headings(&p.obj).into_iter().find(|(id, _)| id == block).map(|(_, a)| a) };
        let rel = relative(parent(from), &p.path);
        Some(match anchor { Some(a) => format!("{}#{}", escape(&rel), a), None => escape(&rel) })
    }
}

/// What the page at `from` will lose once its folder syncs, for the list shown before it does
/// ([`lens::losses`], less @文档 and links to the folder's pages: they all get documents there).
pub fn folder_losses(doc: &Document, from: &str, pages: &[Page]) -> Vec<lens::Loss> {
    let list = pages.iter().filter(|p| !p.external && p.table.is_none()).map(|p| LinkPage { id: p.id.clone(), path: p.path.clone(), title: p.title.clone(), obj: p.id.clone(), node: String::new(), url: String::new() }).collect();
    let map = PageMap::new(list, "https://feishu.cn", None);
    struct E<'a> { map: &'a PageMap<'a>, from: &'a str }
    impl lens::Env for E<'_> {
        fn doc_link(&self, l: &InlineDocLink, _: &str) -> Option<String> { self.map.cite(self.from, l) }
        fn link(&self, href: &str) -> Option<String> { self.map.link_out(self.from, href) }
    }
    let (_, mut l) = lens::down_with(doc, &E { map: &map, from });
    l.retain(|x| !matches!(x, lens::Loss::Board | lens::Loss::DataTable));
    l.sort();
    l.dedup();
    l
}

/// The web address a Feishu address is under (`https://x.feishu.cn`).
pub fn web_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split('/').next().filter(|h| !h.is_empty())?;
    Some(format!("{scheme}://{host}"))
}

fn stem(path: &str) -> &str { let f = path.rsplit('/').next().unwrap_or(path); f.rsplit_once('.').map_or(f, |(s, _)| s) }
fn parent(path: &str) -> &str { path.rsplit_once('/').map_or("", |(d, _)| d) }

/// `a/./b/../c` as `a/c`.
fn norm(p: &str) -> String {
    let mut out: Vec<&str> = vec![];
    for c in p.split('/') { match c { "" | "." => {} ".." => { out.pop(); } c => out.push(c) } }
    out.join("/")
}

/// The path from folder `dir` to `to` (both in the same folder tree).
fn relative(dir: &str, to: &str) -> String {
    let (d, t) = (norm(dir), norm(to));
    let d: Vec<&str> = d.split('/').filter(|c| !c.is_empty()).collect();
    let t: Vec<&str> = t.split('/').filter(|c| !c.is_empty()).collect();
    let common = d.iter().zip(&t).take_while(|(a, b)| a == b).count();
    let mut out: Vec<&str> = vec![".."; d.len() - common];
    out.extend(&t[common..]);
    out.join("/")
}

/// A path as a link writes it: spaces, `#`, `%`, `?` and `(` `)` escaped.
fn escape(p: &str) -> String {
    p.chars().map(|c| match c { ' ' => "%20".into(), '#' => "%23".into(), '%' => "%25".into(), '?' => "%3F".into(), '(' => "%28".into(), ')' => "%29".into(), c => c.to_string() }).collect()
}
