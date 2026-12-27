//! What a note's Markdown marks and Quiet shows as it is written (docs/design/obsidian-vault.md, 6.9):
//! `%%comments%%` and `<!-- … -->`, `==highlights==`, and the `^id` at a block's end that links go
//! to. Where they are, for the page to draw them so; the text stays what it is.

use crate::model::{Block, BlockId, BlockKind, Document};
use std::collections::HashMap;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Comment,
    /// `==words==`, its signs with it.
    Highlight,
    /// The `==` at either end.
    Sign,
    /// ` ^id`.
    Id,
}

pub type Marks = HashMap<BlockId, Vec<(Range<usize>, Mark)>>;

/// Every mark of `doc`, by block, each block's in order; a highlight comes before its signs.
pub fn marks(doc: &Document) -> Marks {
    let mut out = Marks::new();
    comments(doc, &mut out);
    doc.for_each_block(|b| {
        if matches!(b.kind, BlockKind::Code { .. }) { return }
        let text = &b.text.text;
        if !text.contains("==") && !text.contains('^') { return }
        let mut own = highlights(b);
        own.extend(id_at_end(b).map(|r| (r, Mark::Id)));
        if own.is_empty() { return }
        let l = out.entry(b.id).or_default();
        // what a comment hides is a comment's words
        let hidden: Vec<Range<usize>> = l.iter().map(|m| m.0.clone()).collect();
        l.extend(own.into_iter().filter(|(r, _)| !hidden.iter().any(|h| h.start < r.end && r.start < h.end)));
    });
    out
}

/// Whether byte `at` of `b` is in code, or in what is no text (a formula, a mention).
fn apart(b: &Block, at: usize) -> bool { b.text.spans().any(|(r, m)| r.contains(&at) && (m.code || m.inline.is_some())) }

/// `==words==` as Obsidian reads it: in one line, no space inside its signs, no more than two `=` together.
fn highlights(b: &Block) -> Vec<(Range<usize>, Mark)> {
    let t = &b.text.text;
    let signs: Vec<usize> = t.match_indices("==").map(|(i, _)| i).filter(|&i| !t[..i].ends_with('=') && !t[i + 2..].starts_with('=') && !apart(b, i)).collect();
    let (mut out, mut k) = (vec![], 0);
    while k + 1 < signs.len() {
        let (a, z) = (signs[k], signs[k + 1]);
        let inside = &t[a + 2..z];
        if inside.starts_with(char::is_whitespace) || inside.is_empty() { k += 1; continue }
        if inside.ends_with(char::is_whitespace) || inside.contains('\n') { k += 1; continue }
        out.extend([(a..z + 2, Mark::Highlight), (a..a + 2, Mark::Sign), (z..z + 2, Mark::Sign)]);
        k += 2;
    }
    out
}

/// The ` ^id` that ends `b`'s words, the space before it too: letters, digits and `-`.
fn id_at_end(b: &Block) -> Option<Range<usize>> {
    let t = b.text.text.trim_end();
    let at = t.rfind('^')?;
    let (before, id) = (&t[..at], &t[at + 1..]);
    let ok = !id.is_empty() && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') && (before.is_empty() || before.ends_with(char::is_whitespace));
    (ok && !apart(b, at)).then(|| before.trim_end().len()..t.len())
}

/// The block `[[Note#^id]]` goes to, letter case aside: the one that ends with `^id`; with the id on a line of its own,
/// the block over that line (a table's, a quote's or a list's).
pub fn block_of_id(doc: &Document, id: &str) -> Option<BlockId> {
    fn walk(blocks: &[Block], up: Option<BlockId>, id: &str) -> Option<BlockId> {
        for (i, b) in blocks.iter().enumerate() {
            if !matches!(b.kind, BlockKind::Code { .. }) && let Some(r) = id_at_end(b) && b.text.text[r.clone()].trim().get(1..).is_some_and(|t| t.eq_ignore_ascii_case(id)) {
                return Some(if r.start > 0 { b.id } else { blocks[..i].iter().rev().find(|b| b.kind != BlockKind::Text || !b.text.is_empty()).map(|b| b.id).or(up).unwrap_or(b.id) });
            }
            if let Some(f) = walk(&b.children, Some(b.id), id) { return Some(f) }
        }
        None
    }
    let id = id.trim().trim_start_matches('^');
    if id.is_empty() { None } else { walk(&doc.blocks, None, id) }
}

/// The comments, as the links of a page are read (`sections`): one that starts a paragraph with `%%`
/// goes on to the next `%%`, over blank lines, headings and lists; one further in a line, and a
/// `<!--`, over the lines right under it. One never closed is none. Code neither opens nor closes one.
fn comments(doc: &Document, out: &mut Marks) {
    let mut any = false;
    doc.for_each_block(|b| any |= b.text.text.contains("%%") || b.text.text.contains("<!--"));
    if !any { return }
    fn leaves<'a>(blocks: &'a [Block], run: &mut u32, out: &mut Vec<(&'a Block, u32)>) {
        *run += 1;
        let mut was = false;
        for b in blocks {
            let line = b.kind == BlockKind::Text && b.children.is_empty();
            if !(line && was) { *run += 1 }
            was = line;
            if !matches!(b.kind, BlockKind::Code { .. }) { out.push((b, *run)); }
            if !b.children.is_empty() { leaves(&b.children, run, out); }
            if let BlockKind::Table(t) = &b.kind { for c in t.rows.iter().flatten() { leaves(&c.blocks, run, out); } }
        }
        *run += 1;
    }
    let mut all = vec![];
    leaves(&doc.blocks, &mut 0, &mut all);
    let seek = |b: &Block, from: usize, what: &str| -> Option<usize> {
        b.text.spans().filter(|(r, m)| r.end > from && !m.code && m.link.is_none() && m.inline.is_none()).find_map(|(r, _)| { let s = r.start.max(from); b.text.text[s..r.end].find(what).map(|k| s + k) })
    };
    let mut add = |b: &Block, r: Range<usize>| if !r.is_empty() { out.entry(b.id).or_default().push((r, Mark::Comment)) };
    let (mut i, mut p) = (0, 0);
    let mut endless = None;
    while let Some(&(b, run)) = all.get(i) {
        let note = seek(b, p, "%%").map(|k| (k, 2, "%%"));
        let html = seek(b, p, "<!--").filter(|_| endless != Some(run)).map(|k| (k, 4, "-->"));
        let Some((at, n, end)) = note.into_iter().chain(html).min() else { (i, p) = (i + 1, 0); continue };
        if let Some(e) = seek(b, at + n, end) { p = e + end.len(); add(b, at..p); continue }
        let far = n == 2 && b.kind == BlockKind::Text && b.text.text[..at].trim().is_empty();
        match (i + 1..all.len()).take_while(|&j| far || all[j].1 == run).find_map(|j| Some((j, seek(all[j].0, 0, end)?))) {
            Some((j, e)) => {
                add(b, at..b.text.text.len());
                for (m, _) in &all[i + 1..j] { add(m, 0..m.text.text.len()); }
                (i, p) = (j, e + end.len());
                add(all[j].0, 0..p);
            }
            None => { if n == 4 { endless = Some(run) } p = at + n; }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(t: &str) -> Document { crate::markdown::parse_file(t, "", None) }
    /// Each mark with its words, the page's order.
    fn seen(t: &str) -> Vec<String> {
        let d = read(t);
        let m = marks(&d);
        let mut out = vec![];
        d.for_each_block(|b| for (r, k) in m.get(&b.id).into_iter().flatten() { if *k != Mark::Sign { out.push(format!("{}:{}", match k { Mark::Comment => "c", Mark::Highlight => "h", _ => "id" }, &b.text.text[r.clone()])); } });
        out
    }

    #[test]
    fn what_is_marked() {
        assert_eq!(seen("One ==two three== four ==five=="), ["h:==two three==", "h:==five=="]);
        assert_eq!(seen("a == b == c, a==b, ==open, ==== and ===x==="), Vec::<String>::new());
        assert_eq!(seen("`==code==` and ==**bold** words=="), ["h:==bold words=="]);
        assert_eq!(seen("Keep %%not this%% and %% this %%"), ["c:%%not this%%", "c:%% this %%"]);
        assert_eq!(seen("%%\n# Hidden\n\n- ==x==\n%%\n\nseen"), ["c:%%", "c:Hidden", "c:==x==", "c:%%"]);
        assert_eq!(seen("5%% more\n\nof <!-- it --> all"), ["c:<!-- it -->"]);
        assert_eq!(seen("Words here ^plan-1\n\n- item ^i2\n\nx^2 and ^no! ^a_b"), ["id: ^plan-1", "id: ^i2"]);
        assert_eq!(seen("```\n%%x%% ==y== ^z\n```\n"), Vec::<String>::new());
    }

    #[test]
    fn a_blocks_id_leads_to_it() {
        let d = read("# Top\n\nFirst ^a1\n\n- item ^b\n    - under ^C3\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n^tab\n\n`x ^code`\n");
        let of = |id: &str| block_of_id(&d, id).and_then(|i| { let mut t = None; d.for_each_block(|b| if b.id == i { t = Some(if matches!(b.kind, BlockKind::Table(_)) { "table".to_string() } else { b.text.text.clone() }) }); t });
        assert_eq!(of("^a1").as_deref(), Some("First ^a1"));
        assert_eq!(of("b").as_deref(), Some("item ^b"));
        assert_eq!(of("^c3").as_deref(), Some("under ^C3"));
        assert_eq!(of("^tab").as_deref(), Some("table"));
        assert_eq!((of("^code"), of("^gone"), of("^")), (None, None, None));
        assert_eq!(crate::markdown::find_heading(&d, "#^a1"), block_of_id(&d, "a1"));
        assert_eq!(crate::markdown::find_heading(&d, "top"), Some(d.blocks[0].id));
    }

    /// The page and the links of it are read alike: a link stands in a comment here exactly when `sections` leaves it out.
    #[test]
    fn comments_agree_with_the_links_read() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vault-routing/pages");
        let mut hidden = 0;
        for f in std::fs::read_dir(dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "md")) {
            let d = read(&std::fs::read_to_string(f.path()).unwrap());
            let m = marks(&d);
            let (mut shown, mut out) = (0, 0);
            d.for_each_block(|b| {
                if matches!(b.kind, BlockKind::Code { .. }) { return }
                let over = |r: &Range<usize>| m.get(&b.id).is_some_and(|l| l.iter().any(|(c, k)| *k == Mark::Comment && c.contains(&r.start)));
                for (r, k) in b.text.spans() { if k.link.as_deref().is_some_and(|l| l.starts_with("quiet-wiki:") && !l.starts_with("quiet-wiki:#")) { if over(&r) { out += 1 } else { shown += 1 } } }
            });
            hidden += out;
            let listed = crate::sections::routes(&d).iter().filter(|r| r.role != crate::sections::Role::Embed && !r.path && r.scope.part != crate::sections::Part::Props).count();
            assert_eq!(listed, shown, "{:?}", f.path());
        }
        assert!(hidden > 3);
    }
}
