//! Where a note names a page without linking to it, and the edit that makes one such place a link
//! (docs/design/obsidian-vault.md, 6.6). Pure functions of the note's text: whole words, letter case
//! aside, in what the reader takes for words — not in links, code, equations, addresses, tags,
//! comments or front matter.

use crate::model::{Document, Marks};
use crate::sections::{Role, Route};
use std::ops::Range;

/// A place in a note: a line of its file (from 1) and the bytes of the line the name takes there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spot { pub line: u32, pub at: Range<usize>, /** The whole line. */ pub text: String }

/// A note's text with one place linked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Linked {
    pub text: String,
    /// The line as it was and as it is.
    pub before: String,
    pub after: String,
    /// What the link does where it is: in a heading or a list item it sends that section or item to the page.
    pub role: Role,
}

/// Whether two letters side by side are of one word. Chinese and the like have no spaces between words.
fn one_word(a: Option<char>, b: Option<char>) -> bool {
    let wide = |c: char| c >= '\u{2e80}';
    matches!((a, b), (Some(a), Some(b)) if (a.is_alphanumeric() || a == '_') && (b.is_alphanumeric() || b == '_') && !wide(a) && !wide(b))
}

/// Where `name` stands in `s` as whole words.
fn named(s: &str, name: &str) -> Vec<Range<usize>> {
    let want: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
    let (mut out, mut past) = (vec![], 0);
    if want.is_empty() { return out }
    for (i, first) in s.char_indices() {
        if i < past || one_word(s[..i].chars().next_back(), Some(first)) { continue }
        let (mut k, mut end) = (0, i);
        for c in s[i..].chars() {
            let low: Vec<char> = c.to_lowercase().collect();
            if !want[k..].starts_with(&low) { break }
            (k, end) = (k + low.len(), end + c.len_utf8());
            if k == want.len() { break }
        }
        if k < want.len() || one_word(s[..end].chars().next_back(), s[end..].chars().next()) { continue }
        // in a link or an `![[embed]]`
        if s[..i].rfind("[[").is_some_and(|o| s[o..i].find("]]").is_none()) && s[end..].contains("]]") { continue }
        // a word that is a tag, a block's id, an address
        let from = s[..i].rfind(char::is_whitespace).map_or(0, |w| w + s[w..].chars().next().map_or(1, char::len_utf8));
        let to = s[end..].find(char::is_whitespace).map_or(s.len(), |w| end + w);
        let word = &s[from..to];
        if word.starts_with(['#', '^']) || word.contains("://") || word.contains('@') || word.starts_with("www.") { continue }
        past = end;
        out.push(i..end);
    }
    out
}

/// The places of `text` that name `name` and are no link.
pub fn find(text: &str, name: &str) -> Vec<Spot> {
    let name = name.trim();
    let mut out: Vec<Spot> = vec![];
    crate::lint::prose(text, |i, line, part| {
        for r in named(&line[part.clone()], name) {
            // read alone, the words must come out a link and all else as it was: not in code, nor in a link's own words
            if as_link(&line[part.clone()], &r, "x").is_none() { continue }
            out.push(Spot { line: i as u32 + 1, at: part.start + r.start..part.start + r.end, text: line.to_string() });
        }
    });
    out
}

/// `s` with its bytes `at` linked to `target`, if the reader then finds that link there and everything else unchanged.
fn as_link(s: &str, at: &Range<usize>, target: &str) -> Option<String> {
    let new = format!("{}{}{}", &s[..at.start], written(&s[at.clone()], target, false), &s[at.end..]);
    let read = |t: &str| crate::markdown::parse_file(t, "", None);
    one_more(&read(s), &read(&new), target).then_some(new)
}

/// The link of `words` to `target`, the words kept as they are written.
fn written(words: &str, target: &str, table: bool) -> String {
    if words == target { format!("[[{target}]]") } else { format!("[[{target}{}|{words}]]", if table { "\\" } else { "" }) }
}

/// Whether `b` is `a` with one of its words a link to `target`: the same blocks, the same words marked the same.
fn one_more(a: &Document, b: &Document, target: &str) -> bool {
    let to_it = |l: &str| l.strip_prefix("quiet-wiki:").and_then(|l| l.strip_prefix(target)).is_some_and(|l| l.is_empty() || l.starts_with('|'));
    let list = |d: &Document| { let mut l = vec![]; d.for_each_block(|b| l.push((std::mem::discriminant(&b.kind), b.text.clone()))); l };
    let (a, b) = (list(a), list(b));
    if a.len() != b.len() { return false }
    let mut more = 0;
    for ((ka, ta), (kb, tb)) in a.iter().zip(&b) {
        if ka != kb || ta.text != tb.text { return false }
        // letter by letter: runs are cut where a mark starts
        let at = |t: &crate::model::RichText| t.spans().flat_map(|(r, m)| t.text[r].chars().map(|_| m.clone()).collect::<Vec<Marks>>()).collect::<Vec<_>>();
        let (ma, mb) = (at(ta), at(tb));
        let mut open = false;
        for (x, y) in ma.iter().zip(&mb) {
            let new = x.link.is_none() && !x.code && y.link.as_deref().is_some_and(to_it);
            if new && !open { more += 1 }
            open = new;
            if !(if new { Marks { link: None, ..y.clone() } == *x } else { x == y }) { return false }
        }
    }
    more == 1
}

/// `text` with `spot` linked to `target` (a page's name, or its path without `.md` where the name alone is not
/// enough). None when the note is not as `spot` was found in, or would read differently in anything else.
pub fn link(text: &str, spot: &Spot, target: &str) -> Option<Linked> {
    let body = text.trim_start_matches('\u{feff}');
    let from = text.len() - body.len() + body.split_inclusive('\n').take(spot.line as usize - 1).map(str::len).sum::<usize>();
    let line = text.get(from..)?.split(['\n', '\r']).next()?;
    if line != spot.text { return None }
    let words = line.get(spot.at.clone())?;
    let (a, b) = (from + spot.at.start, from + spot.at.end);
    let was = crate::sections::read(text);
    let read = |t: &str| crate::markdown::parse_file(t, "", None);
    let before = read(text);
    // (in a table a `|` would end the cell)
    [false, true].into_iter().find_map(|table| {
        let new = format!("{}{}{}", &text[..a], written(words, target, table), &text[b..]);
        if !one_more(&before, &read(&new), target) { return None }
        let now = crate::sections::read(&new);
        // every scope still goes where it went, and at most this one also to the page (a paragraph that has the link already says nothing new)
        let sends = |l: &[Route]| l.iter().map(|r| (r.target.clone(), r.anchor.clone(), r.role, r.lines)).collect::<Vec<_>>();
        let (old, mut more) = (sends(&was), sends(&now));
        for o in &old { let i = more.iter().position(|m| m == o)?; more.remove(i); }
        if more.len() > 1 || more.iter().any(|m| m.0 != target) { return None }
        let role = now.iter().filter(|r| r.target == target && r.lines.0 <= spot.line && spot.line <= r.lines.1).min_by_key(|r| r.lines.1 - r.lines.0)?.role;
        Some(Linked { before: line.to_string(), after: new[from..].split(['\n', '\r']).next().unwrap_or("").to_string(), role, text: new.clone() })
    })
}

/// `text` with the line `linked` changed (the one at `line`, from 1, or the only one like it) as it was before. None
/// when there is none, or no telling which.
pub fn unlink(text: &str, line: u32, linked: &Linked) -> Option<String> {
    let body = text.trim_start_matches('\u{feff}');
    let mut at = text.len() - body.len();
    let mut like = vec![];
    for (i, l) in body.split_inclusive('\n').enumerate() {
        if l.trim_end_matches(['\n', '\r']) == linked.after { like.push((i + 1 == line as usize, at)); }
        at += l.len();
    }
    let from = like.iter().find(|l| l.0).or(if like.len() == 1 { like.first() } else { None })?.1;
    Some(format!("{}{}{}", &text[..from], linked.before, &text[from + linked.after.len()..]))
}

/// The innermost block of `doc` read from `line` (from 1), as the nth `Document::for_each_block` visits; `lines` as
/// `parse_file_with_lines` gives them.
pub(crate) fn block_at(doc: &Document, lines: &[crate::paste::Lines], line: u32) -> usize {
    use crate::model::Block;
    fn size(b: &Block) -> usize { let mut n = 0; crate::model::each_block(std::slice::from_ref(b), &mut |_| n += 1); n }
    let (line, mut n) = ((line as usize).saturating_sub(1), 0);
    let (mut blocks, mut lines) = (&doc.blocks[..], lines);
    while let Some(i) = lines.iter().take(blocks.len()).position(|l| l.from <= line && line < l.to) {
        n += blocks[..i].iter().map(size).sum::<usize>();
        (blocks, lines) = (&blocks[i].children, &lines[i].kids);
        if !lines.iter().any(|l| l.from <= line && line < l.to) { break }
        n += 1;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(t: &str, name: &str) -> Vec<(u32, String)> { find(t, name).into_iter().map(|s| (s.line, s.text[s.at].to_string())).collect() }
    fn linked(t: &str, name: &str) -> Vec<String> { find(t, name).iter().map(|s| link(t, s, name).map_or("-".into(), |l| l.after)).collect() }

    #[test]
    fn whole_words_whatever_their_case() {
        assert_eq!(found("Alpha and ALPHA, alphabet, Alpha2, (alpha) pre-alpha_x\n", "Alpha"), [(1, "Alpha".into()), (1, "ALPHA".into()), (1, "alpha".into())]);
        assert_eq!(found("The beta plan is Beta  Plan? A Beta Plan.", "Beta Plan"), [(1, "beta plan".into()), (1, "Beta Plan".into())]);
        assert_eq!(found("去年的预算很紧，预算表在这里", "预算").len(), 2);
        assert_eq!(found("ÉTÉ à la mer, été", "Été").len(), 2);
        assert!(found("nothing", "").is_empty());
    }

    /// Not in links, code, addresses, tags, comments, front matter or equations.
    #[test]
    fn only_in_words() {
        let t = "---\ntitle: Alpha\n---\n# About Alpha\n\n[[Alpha]] [[x|alpha]] [alpha](y.md) ![[Alpha.png]] `alpha` https://a.b/alpha #alpha alpha@b.c\n\n```\nalpha\n```\n\n%% alpha %%\n\n<!-- alpha -->\n\n$$\nalpha\n$$\n\nx ^alpha\n\n- **alpha** in a list\n> alpha quoted\n\n| alpha | b |\n|---|---|\n| c | alpha |\n";
        assert_eq!(found(t, "alpha").iter().map(|f| f.0).collect::<Vec<_>>(), [4, 22, 23, 25, 27]);
    }

    #[test]
    fn one_place_becomes_a_link_and_nothing_else_changes() {
        let t = "# Day\r\n\r\nAlpha met alpha. [[Beta]]\r\n\r\n## alpha\r\n\r\n- ask **alpha**\r\n\r\n| a | alpha |\r\n|---|---|\r\n| Alpha | c |\r\nlast";
        assert_eq!(linked(t, "Alpha"), ["[[Alpha]] met alpha. [[Beta]]", "Alpha met [[Alpha|alpha]]. [[Beta]]", "## [[Alpha|alpha]]", "- ask **[[Alpha|alpha]]**", "| a | [[Alpha\\|alpha]] |", "| [[Alpha]] | c |"]);
        let spots = find(t, "Alpha");
        for s in &spots {
            let l = link(t, s, "Alpha").unwrap();
            let (a, b): (Vec<&str>, Vec<&str>) = (t.split('\n').collect(), l.text.split('\n').collect());
            assert_eq!(a.len(), b.len());
            assert!(a.iter().zip(&b).enumerate().all(|(i, (a, b))| (i + 1 == s.line as usize) != (a == b)), "{s:?}");
        }
        let role = |i: usize| link(t, &spots[i], "Alpha").unwrap().role;
        assert_eq!((role(0), role(2), role(3)), (Role::Mention, Role::Heading { level: 2 }, Role::Item));
        // the note went on without us
        assert_eq!(link("# Day\n\nAlpha left", &spots[0], "Alpha"), None);
        // beside a link to the page already
        assert_eq!(linked("ALPHA, not [[Alpha]] or `Alpha`, nor Alpha.\n", "Alpha"), ["[[Alpha|ALPHA]], not [[Alpha]] or `Alpha`, nor Alpha.", "ALPHA, not [[Alpha]] or `Alpha`, nor [[Alpha]]."]);
        assert_eq!(link(t, &spots[0], "topics/Alpha").unwrap().after, "[[topics/Alpha|Alpha]] met alpha. [[Beta]]");
    }

    /// A link is taken back wherever its line is by now, but not by a guess.
    #[test]
    fn a_link_is_taken_back() {
        let t = "\u{feff}one\r\n\r\nAlpha here\r\n";
        let l = link(t, &find(t, "Alpha")[0], "Alpha").unwrap();
        assert_eq!(unlink(&l.text, 3, &l).as_deref(), Some(t));
        assert_eq!(unlink("new\n[[Alpha]] here", 3, &l).as_deref(), Some("new\nAlpha here"));
        assert_eq!((unlink("[[Alpha]] here\n[[Alpha]] here\n", 3, &l), unlink("[[Alpha]] here!\n", 1, &l)), (None, None));
    }

    /// The block a place is in is found again by its number in the page.
    #[test]
    fn a_place_is_in_a_block() {
        let t = "---\na: 1\n---\n# H\n\n- one\n    - two\n        - Alpha\n- three\n\n> quoted\n>\n> Alpha too\n\n| a |\n|---|\n| b |\n\nAlpha last\n";
        let (doc, lines) = crate::markdown::parse_file_with_lines(t, "", None);
        let mut words = vec![];
        doc.for_each_block(|b| words.push(b.text.text.clone()));
        assert_eq!(find(t, "Alpha").iter().map(|s| words[block_at(&doc, &lines, s.line)].as_str()).collect::<Vec<_>>(), ["Alpha", "Alpha too", "Alpha last"]);
    }

    #[test]
    fn every_place_of_the_fixture_vault_can_be_linked_or_is_left() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vault-routing");
        let mut n = 0;
        for f in crate::markdown::vault_files(&dir).0.iter().filter(|f| f.ends_with(".md")) {
            let t = std::fs::read_to_string(dir.join(f)).unwrap();
            for name in ["Alpha", "Beta Plan", "Plan", "a", "the", "item"] {
                for s in find(&t, name) { if let Some(l) = link(&t, &s, name) { n += 1; assert!(crate::sections::read(&l.text).len() >= crate::sections::read(&t).len()); assert_eq!(t.lines().count(), l.text.lines().count()); } }
            }
        }
        assert!(n > 10, "{n}");
    }
}
