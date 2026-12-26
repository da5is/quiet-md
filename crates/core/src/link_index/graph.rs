//! The vault as a graph (docs/design/obsidian-vault.md, 6.8): its notes and the names links ask for
//! that no file has, joined where one links the other. Tags and attachments are not in it, nor are
//! conflict copies and what is in folders whose name starts with a `.` (`.obsidian`, `.github`).

use super::{LinkIndex, Resolved, is_page, name_of};
use std::collections::{BTreeMap, HashMap, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Note,
    /// The daily note of a day.
    Day,
    /// A name no file has.
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    /// The note's path from the vault's top; of a missing one, the name as first written.
    pub path: String,
    /// Its file's name without `.md`.
    pub name: String,
    /// Its id in the library; none for a missing one.
    pub id: Option<String>,
    pub kind: Kind,
    /// Something is sent to it: it is a topic.
    pub topic: bool,
    /// The page the first link to a missing one is in.
    pub asked_in: Option<String>,
}

/// Two nodes joined, however many links there are between them and whichever way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge {
    pub a: u32,
    pub b: u32,
    /// One of them sends a section or an item to the other; else they only mention or show each other.
    pub route: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Graph {
    /// By path, the missing ones after the notes.
    pub nodes: Vec<Node>,
    /// By node, `a` before `b`.
    pub edges: Vec<Edge>,
}

impl LinkIndex {
    /// The graph of the vault, the same for the same files. A link that may mean several notes joins
    /// each of them: it is listed under each (4.2).
    pub fn graph(&self, id_of: impl Fn(&str) -> Option<String>) -> Graph {
        let copy = |p: &str| self.copies.get(p).is_some_and(|c| c.sure);
        let mut nodes: Vec<Node> = self.files.iter().filter(|p| is_page(p) && !copy(p)).map(|p| Node {
            path: p.clone(), name: name_of(p)[..name_of(p).len() - 3].to_string(), id: id_of(p),
            kind: if self.day_of(p).is_some() { Kind::Day } else { Kind::Note }, topic: false, asked_in: None,
        }).collect();
        let at: HashMap<String, u32> = nodes.iter().enumerate().map(|(i, n)| (n.path.clone(), i as u32)).collect();
        let mut missing: BTreeMap<String, u32> = BTreeMap::new();
        let mut edges: BTreeMap<(u32, u32), bool> = BTreeMap::new();
        for (source, page) in &self.pages {
            let Some(&from) = at.get(source) else { continue };
            for (r, means) in page.routes.iter().zip(&page.means) {
                let lone;
                let to: &[u32] = match means {
                    Resolved::Missing => {
                        let name = r.target.trim().trim_matches('/');
                        if name.is_empty() || crate::doc_kind::names_file(name) { continue }
                        let name = name.strip_suffix(".md").unwrap_or(name);
                        lone = [*missing.entry(name.to_lowercase()).or_insert_with(|| {
                            nodes.push(Node { path: name.to_string(), name: name_of(name).to_string(), id: None, kind: Kind::Missing, topic: false, asked_in: Some(source.clone()) });
                            nodes.len() as u32 - 1
                        })];
                        &lone
                    }
                    m => &m.pages().iter().filter_map(|p| at.get(p).copied()).collect::<Vec<_>>(),
                };
                for &to in to.iter().filter(|t| **t != from) {
                    if r.role.routes() { nodes[to as usize].topic = true; }
                    *edges.entry((from.min(to), from.max(to))).or_default() |= r.role.routes();
                }
            }
        }
        Graph { nodes, edges: edges.into_iter().map(|((a, b), route)| Edge { a, b, route }).collect() }
    }
}

impl Graph {
    /// How many others each node is joined to.
    pub fn degrees(&self) -> Vec<u32> {
        let mut d = vec![0; self.nodes.len()];
        for e in &self.edges { d[e.a as usize] += 1; d[e.b as usize] += 1; }
        d
    }

    /// The nodes `keep` keeps, and what joins them.
    fn only(&self, keep: &[bool]) -> Graph {
        let mut to = vec![u32::MAX; self.nodes.len()];
        let mut nodes = vec![];
        for (i, n) in self.nodes.iter().enumerate() { if keep[i] { to[i] = nodes.len() as u32; nodes.push(n.clone()); } }
        let edges = self.edges.iter().filter(|e| keep[e.a as usize] && keep[e.b as usize]).map(|e| Edge { a: to[e.a as usize], b: to[e.b as usize], route: e.route }).collect();
        Graph { nodes, edges }
    }

    /// Without the names no file has, or without the notes nothing is joined to (as it then is).
    pub fn shown(&self, missing: bool, orphans: bool) -> Graph {
        let g = if missing { self.clone() } else { self.only(&self.nodes.iter().map(|n| n.kind != Kind::Missing).collect::<Vec<_>>()) };
        if orphans { return g }
        let keep: Vec<bool> = g.degrees().iter().map(|d| *d > 0).collect();
        g.only(&keep)
    }

    /// The notes `depth` steps from the note at `path` or nearer, it among them.
    pub fn near(&self, path: &str, depth: usize) -> Graph {
        let Some(start) = self.nodes.iter().position(|n| n.kind != Kind::Missing && n.path == path) else { return Graph::default() };
        let mut beside: Vec<Vec<u32>> = vec![vec![]; self.nodes.len()];
        for e in &self.edges { beside[e.a as usize].push(e.b); beside[e.b as usize].push(e.a); }
        let mut keep = vec![false; self.nodes.len()];
        let mut todo = VecDeque::from([(start, 0)]);
        keep[start] = true;
        while let Some((i, d)) = todo.pop_front() {
            if d == depth { continue }
            for &j in &beside[i] { let j = j as usize; if !keep[j] { keep[j] = true; todo.push_back((j, d + 1)); } }
        }
        self.only(&keep)
    }
}
