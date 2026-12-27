//! A page written over its file with only the lines of what changed: every other line as it is there, byte
//! for byte, whatever its marks, line breaks and spacing. `write_file_with` keeps the blocks that did not
//! change too, but where what it writes would not read back it writes more of the file anew; a section edited
//! from another page (`editor::scope`) must leave the rest alone or not be written at all.
//!
//! The file's blocks and the page's are paired as written, and each run of them that differs takes the
//! place of the lines it had. A list item, a quote or a callout with its own line as it was is gone into:
//! only what changed under it is written.
use super::*;
use crate::paste::Lines;

/// Lines `from..to` of the file replaced by these.
struct Edit { from: usize, to: usize, lines: Vec<String> }

/// How the lines put in are set apart from what is around them.
#[derive(Clone, Copy, PartialEq)]
enum Apart { AsWritten, BlankAfter, BlankBefore, BlankAround, /** Without the blank lines the file has there, where one list goes on. */ Closer }

struct Narrow<'a> { lines: Vec<&'a str>, opts: &'a Options<'a>, strict: bool, least: bool, /** What changed as Quiet writes it, not as the file did. */ fresh: bool, apart: Apart }

/// `doc` in place of what `opts.original` holds (its front matter as it is), and the files to copy beside it.
/// None where it would not read back as `doc` with only the changed lines written.
pub fn write_narrow(doc: &Document, opts: &Options) -> Option<Export> {
    let original = opts.original?;
    let bom = original.len() - original.trim_start_matches('\u{feff}').len();
    let (front, body) = front_matter(&original[bom..]);
    let head = &original[..bom + front.len()];
    let refs = body.contains("]:").then(|| crate::paste::link_defs(&body.lines().collect::<Vec<_>>())).filter(|d| !d.is_empty());
    let opts = Options { in_place: true, file: true, library_dir: opts.library_dir, base: opts.base, name: opts.name, copied: opts.copied, original: opts.original, wiki: opts.wiki, dir: opts.dir, page: opts.page, mentions: opts.mentions, attach: opts.attach, refs: refs.as_ref(), tables: opts.tables, ..Default::default() };
    let norm = body.replace("\r\n", "\n");
    if norm.contains('\r') { return None }
    // (as over any file that is there: an escape its author wrote is one to keep)
    let _bare = BareHtml::set(false);
    let mut w = Writer { opts: &opts, files: vec![], generated: vec![], missing: 0, nest: None };
    let mut pieces = w.pieces(&doc.blocks);
    w.lines(&mut pieces);
    let blank = |p: &Piece| p.text.lines().all(|l| l.trim() == BLANK);
    let own = norm.lines().map(str::trim).filter(|l| !l.is_empty()).rev().take_while(|l| *l == BLANK).count();
    while pieces.iter().rev().take_while(|p| blank(p)).count() > own { pieces.pop(); }
    let canonical = joined(&pieces);
    let (mut old, spans) = match &refs { Some(r) => crate::paste::with_refs(r, || file_blocks_with_all_lines(&norm)), None => file_blocks_with_all_lines(&norm) };
    if old.len() != spans.len() { return None }
    if let Some(dir) = opts.base { resolve_images(&mut old, dir); }
    if let Some(dir) = opts.dir { resolve_present(&mut old, dir); }
    if let Some((dir, vault)) = opts.wiki { wiki_images(&mut old, dir, vault); }
    let was = { let mut p = w.probe(&old); w.lines(&mut p); p };
    let raw: Vec<&str> = body.split_inclusive('\n').collect();
    let eol = if body.contains("\r\n") { "\r\n" } else { "\n" };
    let lines: Vec<&str> = norm.split('\n').collect();
    for apart in [Apart::AsWritten, Apart::BlankAfter, Apart::BlankBefore, Apart::BlankAround, Apart::Closer] {
        for (strict, least, fresh) in [(false, true, false), (true, true, false), (false, false, false), (true, false, false), (true, false, true)] {
            let n = Narrow { lines: lines.clone(), opts: &opts, strict, least, fresh, apart };
            let mut edits = vec![];
            n.level(&old, &was, &spans, &doc.blocks, &pieces, "", (0, raw.len()), &mut edits)?;
            let out = put(&raw, edits, eol);
            if reads_as(&out, &canonical, &opts) && (!front.is_empty() || front_matter(&out).0.is_empty()) {
                return Some(Export { text: format!("{head}{out}"), files: w.files, generated: vec![], missing: 0 })
            }
        }
    }
    None
}

/// `doc` in place of what `opts.original` holds, after front matter `front`: in an Obsidian vault only the
/// lines of what changed (`write_narrow`), where that says it; the way `write_file_with` keeps lines elsewhere.
pub fn write_edited(doc: &Document, front: &str, opts: &Options) -> Export {
    let narrow = || {
        let o = opts.original.filter(|_| opts.attach.is_some())?;
        let o = o.trim_start_matches('\u{feff}');
        let (was, body) = front_matter(o);
        // (an empty note's first words are a file written afresh)
        if body.trim().is_empty() || front.is_empty() != was.is_empty() || !front.is_empty() && !front.ends_with('\n') { return None }
        let mut out = write_narrow(doc, &Options { original: Some(o), ..*opts })?;
        if front != was { out.text.replace_range(..was.len(), front); }
        Some(out)
    };
    narrow().unwrap_or_else(|| write_file_with(doc, front, opts))
}

/// The file's lines with `edits` made (in order, none over another).
fn put(raw: &[&str], edits: Vec<Edit>, eol: &str) -> String {
    let mut out = String::with_capacity(raw.iter().map(|l| l.len()).sum::<usize>() + 256);
    let mut at = 0;
    let open = raw.last().is_some_and(|l| !l.ends_with('\n'));
    let mut last_new = false;
    for e in edits {
        for l in &raw[at.min(raw.len())..e.from.min(raw.len())] { out.push_str(l); last_new = false; }
        for l in &e.lines {
            if !out.is_empty() && !out.ends_with('\n') { out.push_str(eol); }
            out.push_str(l);
            out.push_str(eol);
            last_new = true;
        }
        at = e.to.max(at);
    }
    for l in &raw[at.min(raw.len())..] { out.push_str(l); last_new = false; }
    // A file that did not end in a line break still does not.
    if open && last_new { let n = out.len() - eol.len(); out.truncate(n); }
    out
}

impl Narrow<'_> {
    fn writer(&self) -> Writer<'_> { Writer { opts: self.opts, files: vec![], generated: vec![], missing: 0, nest: None } }

    /// The runs of `new` that differ from `old` (both also as written), each after `prefix` on its lines.
    /// `room`: the lines the blocks are among. None: these can't be told line from line.
    #[allow(clippy::too_many_arguments)]
    fn level(&self, old: &[Block], was: &[Piece], spans: &[Lines], new: &[Block], pieces: &[Piece], prefix: &str, room: (usize, usize), out: &mut Vec<Edit>) -> Option<()> {
        if old.len() != spans.len() { return None }
        let matched = match_pieces(&was.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), &pieces.iter().map(|p| p.text.as_str()).collect::<Vec<_>>());
        let span = |k: usize| { let l = &spans[was[k].at]; (l.from, l.to.min(room.1)) };
        let (mut i, mut j, mut done) = (0, 0, 0);
        loop {
            while j < pieces.len() && matched[j] == Some(i) { i += 1; j += 1; }
            if i == was.len() && j == pieces.len() { return Some(()) }
            let mut to_new = (j..pieces.len()).find(|&k| matched[k].is_some()).unwrap_or(pieces.len());
            let mut to_old = matched.get(to_new).copied().flatten().unwrap_or(was.len());
            // A blank line that reads as an empty paragraph between two groups of lines is one only while they
            // are groups: beside a change it is written again too.
            if self.strict {
                let gap = |k: usize| was[k].text == BLANK && self.lines[span(k).0].trim().is_empty();
                if let Some(n) = (1..=3).rev().find(|&n| i >= done + n && n <= j && gap(i - n) && (1..=n).all(|m| matched[j - m] == Some(i - m))) { (i, j) = (i - n, j - n); }
                if let Some(n) = (0..3).rev().find(|&n| to_old + n < was.len() && to_new + n < pieces.len() && gap(to_old + n) && (0..=n).all(|m| matched[to_new + m] == Some(to_old + m))) { (to_old, to_new) = (to_old + n + 1, to_new + n + 1); }
            }
            // As many of each: one for one where all of them are gone into, or each is the other's successor.
            let pairs = to_old - i == to_new - j && to_old > i;
            let n = out.len();
            let gone_into = pairs && (0..to_old - i).all(|k| {
                let (a, b, s) = (&old[was[i + k].at], &new[pieces[j + k].at], &spans[was[i + k].at]);
                // (what is on the item's own line, a picture or a file, is not under it)
                let own = usize::from(a.kind.is_list() && s.kids.first().is_some_and(|k| k.from <= s.from));
                self.inside(a, s, b, own) && self.under(s.kids[own].from, prefix, a).is_some_and(|mark| {
                    let mut w = self.writer();
                    let (x, y) = (w.pieces(&a.children[own..]), w.pieces(&b.children[own..]));
                    self.level(&a.children[own..], &x, &s.kids[own..], &b.children[own..], &y, &mark, (s.from, s.to), out).is_some()
                })
            });
            if !gone_into {
                out.truncate(n);
 self.run(&was[i..to_old], (i > 0).then(|| span(i - 1)), (i..to_old).map(span).collect(), (to_old < was.len()).then(|| span(to_old)), &pieces[j..to_new], pieces.get(to_new), prefix, room, out);
            }
            (i, j, done) = (to_old, to_new, to_old);
        }
    }

    /// Whether what changed from `a` to `b` is all under its own line (which its first `own` children are on), and those under it have lines of their own.
    fn inside(&self, a: &Block, s: &Lines, b: &Block, own: usize) -> bool {
        if std::mem::discriminant(&a.kind) != std::mem::discriminant(&b.kind) || a.children.is_empty() || b.children.is_empty() || s.kids.len() != a.children.len() { return false }
        if a.children.len() <= own || b.children.len() <= own || own > 0 && !crate::model::same_but_ids(&a.children[0], &b.children[0]) { return false }
        if a.kind.is_list() && s.kids[own..].iter().any(|k| k.from <= s.from) { return false }
        let quote = matches!(a.kind, BlockKind::Quote | BlockKind::Callout { .. });
        // A callout's title is the first of its children.
        if matches!(a.kind, BlockKind::Callout { .. }) && !crate::model::same_but_ids(&a.children[0], &b.children[0]) { return false }
        if !quote && !a.kind.is_list() { return false }
        let bare = |b: &Block| { let mut b = Block { children: vec![], ..b.clone() }; b.folded = false; b };
        crate::model::same_but_ids(&bare(a), &bare(b))
    }

    /// What stands before the blocks in `of` on line `l`, where `prefix` stands before `of` itself: an item's are set in, a quote's come after its `>`.
    fn under(&self, l: usize, prefix: &str, of: &Block) -> Option<String> {
        let rest = self.lines.get(l)?.strip_prefix(prefix)?;
        let mut n = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        if !of.kind.is_list() {
            if !rest[n..].starts_with('>') { return None }
            n += 1;
            if rest[n..].starts_with(' ') { n += 1 }
        } else if n == 0 { return None }
        Some(format!("{prefix}{}", &rest[..n]))
    }

    /// One run: `was` at `old`, now `new`, between the blocks at `before` and `after`.
    #[allow(clippy::too_many_arguments)]
    fn run(&self, was: &[Piece], before: Option<(usize, usize)>, old: Vec<(usize, usize)>, after: Option<(usize, usize)>, new: &[Piece], next: Option<&Piece>, prefix: &str, room: (usize, usize), out: &mut Vec<Edit>) {
        let bare = prefix.trim_end();
        let set = |l: &str| if l.is_empty() { bare.to_string() } else { format!("{prefix}{l}") };
        let def = |l: &str| crate::paste::link_def(l.trim_start_matches([' ', '\t', '>'])).is_some();
        if new.is_empty() {
            // The blank lines above go with it; those under it stay as they are. (A link's definition shows nothing, so nothing took it away.)
            let (a, b) = (old[0].0, old[old.len() - 1].1);
            let gap = |r: std::ops::Range<usize>| !self.lines[r].iter().any(|l| def(l));
            let (from, to) = match (before, after) {
                (Some(p), _) if self.apart != Apart::BlankBefore && gap(p.1..a) => (p.1, b),
                (None, Some(n)) if gap(b..n.0) => (a, n.0),
                _ => (a, b),
            };
            let mut lines: Vec<String> = self.lines[a..b].iter().filter(|l| def(l)).map(|l| l.to_string()).collect();
            if self.apart == Apart::BlankAfter || self.apart == Apart::BlankAround { lines.insert(0, bare.to_string()); }
            return out.push(Edit { from, to, lines })
        }
        let (from, to) = match (old.first(), old.last(), before, after) {
            (Some(a), Some(b), ..) => (a.0, b.1),
            (_, _, Some(p), _) => (p.1, p.1),
            (_, _, _, Some(n)) => (n.0, n.0),
            _ => (room.0, room.0),
        };
        let (from, to) = if self.apart == Apart::Closer {
            let tight = |a: usize, b: usize, p: &Piece| p.sep == "\n" && a < b && self.lines[a..b].iter().all(|l| l.trim() == bare.trim());
            (before.filter(|b| tight(b.1, from, &new[0])).map_or(from, |b| b.1), after.zip(next).filter(|(a, n)| tight(to, a.0, n)).map_or(to, |(a, _)| a.0))
        } else { (from, to) };
        // The lines they had, without what stands before them all.
        let region: Vec<&str> = self.lines[from..to].to_vec();
        let dedent = |l: &str| l.strip_prefix(prefix).map(str::to_string).or_else(|| (l.trim().is_empty() || l.trim_end() == bare).then(String::new));
        let had: Option<Vec<String>> = region.iter().enumerate().map(|(i, l)| if i == 0 && prefix.is_empty() { Some(l.to_string()) } else { dedent(l) }).collect();
        let text = match had.filter(|h| !h.is_empty() && !was.is_empty() && !self.fresh) {
            Some(h) => preserve_body(&(h.join("\n") + "\n"), new, self.opts, self.strict, self.least),
            None => joined_raw(new)[new[0].sep.len()..].to_string(),
        };
        // An item added to a list of the file's has the mark of those beside it.
        let beside = self.lines.get(if was.is_empty() { before.or(after).map_or(0, |s| s.0) } else { from }).and_then(|l| l.strip_prefix(prefix)).unwrap_or("");
        let digits = |l: &str| l.bytes().take_while(u8::is_ascii_digit).count();
        let mark = |l: &str| -> String {
            if self.fresh { return l.to_string() }
            if let Some(m) = beside.chars().next().filter(|c| matches!(c, '*' | '+')).filter(|_| beside[1..].starts_with(' ') && l.starts_with("- ")) { return format!("{m}{}", &l[1..]) }
            let (n, k) = (digits(l), digits(beside));
            if n > 0 && k > 0 && beside[k..].starts_with(") ") && l[n..].starts_with(". ") { return format!("{}){}", &l[..n], &l[n + 1..]) }
            l.to_string()
        };
        let mut lines: Vec<String> = text.trim_end_matches('\n').split('\n').map(|l| set(&mark(l))).collect();
        let lost: Vec<String> = region.iter().filter(|l| def(l)).map(|l| l.to_string()).filter(|l| !lines.contains(l)).collect();
        if !lost.is_empty() { lines.push(bare.to_string()); lines.extend(lost); }
        let (mut above, mut below) = (false, false);
        if old.is_empty() {
            if before.is_some() { above = new[0].sep == "\n\n" } else if let Some(n) = next { below = n.sep == "\n\n" }
        }
        if matches!(self.apart, Apart::BlankAfter | Apart::BlankAround) { below = true }
        if matches!(self.apart, Apart::BlankBefore | Apart::BlankAround) { above = true }
        if above { lines.insert(0, bare.to_string()); }
        if below { lines.push(bare.to_string()); }
        out.push(Edit { from, to, lines });
    }
}

/// Where the lines `within` of `old` (from 1, the last included; the first after the last for none) are in `new`, which has
/// every other line byte for byte and in its place. None where it has not. Of lines that are among others of them too, only
/// the outermost are told of: where the ones inside are now is to be looked up (`lines_at`).
pub fn only_within(old: &str, new: &str, within: &[(u32, u32)]) -> Option<Vec<Option<(u32, u32)>>> {
    let lines: Vec<&str> = old.split_inclusive('\n').collect();
    let mut order: Vec<usize> = (0..within.len()).collect();
    order.sort_by_key(|&i| (within[i].0, std::cmp::Reverse(within[i].1)));
    // The ranges with none in or over another, each with the one it is the lines of, where it is only that one's.
    let mut spans: Vec<((usize, usize), Option<usize>)> = vec![];
    for &i in &order {
        let from = (within[i].0 as usize).saturating_sub(1).min(lines.len());
        let to = (within[i].1 as usize).clamp(from, lines.len());
        match spans.last_mut() {
            Some((s, of)) if from < s.1 || (from, to) == *s => if to > s.1 { (s.1, *of) = (to, None) },
            _ => spans.push(((from, to), Some(i))),
        }
    }
    // What is kept before each, and after the last.
    let (mut kept, mut at): (Vec<String>, usize) = (vec![], 0);
    for ((from, to), _) in &spans { kept.push(lines[at..*from].concat()); at = *to; }
    let last = lines[at..].concat();
    let end = new.len().checked_sub(last.len()).filter(|_| new.ends_with(last.as_str()))?;
    let mut now = vec![(0, 0); spans.len()];
    let mut pos = 0;
    for (n, k) in kept.iter().enumerate() {
        // (the first is where the file starts, the others wherever the scope before ends now)
        let i = if n == 0 { new[..end].starts_with(k.as_str()).then_some(0)? } else { new.get(pos..end)?.find(k.as_str())? };
        if n > 0 { let a: u32 = now[n - 1].0; now[n - 1] = (a, a + counted(&new[pos..pos + i]) - 1); }
        pos += i + k.len();
        // (a file's last line with no line break gets one when a line follows it)
        let broken = !k.is_empty() && !k.ends_with('\n');
        now[n] = (counted(&new[..pos]) + 1, 0);
        if broken && let Some(r) = new[pos..end].strip_prefix("\r\n").or_else(|| new[pos..end].strip_prefix('\n')) { pos = end - r.len(); }
    }
    if let Some(l) = now.last_mut() { l.1 = l.0 + counted(&new[pos..end]) - 1; } else if new != old { return None }
    let mut out = vec![None; within.len()];
    for (l, (_, of)) in now.into_iter().zip(&spans) { if let Some(i) = of { out[*i] = Some(l); } }
    Some(out)
}
fn counted(t: &str) -> u32 { t.split_inclusive('\n').count() as u32 }

/// The lines of file `text` (from 1, the last included; the first after the last where there are none) of blocks `blocks`
/// of the page, or of the block that `up` leads to (`sections::Place`). A `section`'s are from the line under its heading: the blank ones there may go with what it held.
pub fn lines_at(text: &str, up: &[u32], blocks: std::ops::Range<u32>, section: bool) -> Option<(u32, u32)> {
    let (doc, spans) = parse_file_with_lines(text, "", None);
    lines_in(&doc, &spans, up, blocks, section)
}

fn lines_in(doc: &Document, spans: &[Lines], up: &[u32], blocks: std::ops::Range<u32>, section: bool) -> Option<(u32, u32)> {
    let (mut list, mut lines) = (&doc.blocks[..], spans);
    for &u in up { (list, lines) = (&list.get(u as usize)?.children, &lines.get(u as usize)?.kids); }
    let (from, to) = (blocks.start as usize, blocks.end as usize);
    if lines.len() != list.len() || to > lines.len() || from > to { return None }
    let start = if section { lines.get(from.checked_sub(1)?)?.to } else { lines.get(from)?.from };
    Some((start as u32 + 1, if to > from { lines[to - 1].to } else { start } as u32))
}

/// `lines_at` of several scopes of the page `text` reads as, `doc`: of each what `lines_at` takes.
pub fn lines_of_all(text: &str, doc: &Document, scopes: &[(&[u32], std::ops::Range<u32>, bool)]) -> Option<Vec<(u32, u32)>> {
    let (read, spans) = parse_file_with_lines(text, "", None);
    if read.blocks.len() != doc.blocks.len() { return None }
    scopes.iter().map(|(up, blocks, section)| lines_in(&read, &spans, up, blocks.clone(), *section)).collect()
}

/// The lines of file `text`, which reads as `was`, that a save of `doc` over it is about: of the blocks at the top that
/// changed, with the blank ones beside them; where some come in, those between their neighbours.
pub fn lines_changed(text: &str, was: &Document, doc: &Document) -> Option<Vec<(u32, u32)>> {
    let (read, spans) = parse_file_with_lines(text, "", None);
    if read.blocks.len() != was.blocks.len() || spans.len() != read.blocks.len() { return None }
    let said = |d: &Document| -> Vec<String> { d.blocks.iter().map(|b| write_file(&Document { blocks: vec![b.clone()], ..Default::default() }, "", None)).collect() };
    let (a, b) = (said(was), said(doc));
    let matched = match_pieces(&a.iter().map(String::as_str).collect::<Vec<_>>(), &b.iter().map(String::as_str).collect::<Vec<_>>());
    let empty = |i: usize| { let b = &was.blocks[i]; b.kind == BlockKind::Text && b.text.is_empty() && b.children.is_empty() };
    let mut out = vec![];
    if was.props != doc.props { out.push((1, spans.first().map_or(0, |l| l.from) as u32)); }
    let total = text.trim_start_matches('\u{feff}').split_inclusive('\n').count();
    let mut run = |mut from: usize, mut to: usize| {
        while from > 0 && empty(from - 1) { from -= 1; }
        while to < a.len() && empty(to) { to += 1; }
        let start = if from > 0 { spans[from - 1].to } else { spans.first().map_or(0, |l| l.from) };
        out.push((start as u32 + 1, spans.get(to).map_or(total, |l| l.from).max(start) as u32));
    };
    let (mut i, mut fresh) = (0, false);
    for m in &matched {
        match m { None => fresh = true, Some(o) => { if fresh || *o > i { run(i, *o); } (i, fresh) = (o + 1, false); } }
    }
    if fresh || i < a.len() { run(i, a.len()); }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of a vault is written with what was edited and nothing else (`write_edited`); a million characters of
    /// one, printed with `--nocapture`, in the time the whole way takes.
    #[test]
    fn an_edited_paragraph_keeps_its_heading_close() {
        let vault = Attach { vault: "/v".into(), folder: String::new(), wiki: true, format: "shortest".into(), lines: true };
        fn opts<'a>(was: &'a str, vault: &'a Attach) -> Options<'a> { Options { original: Some(was), attach: Some(vault), ..Default::default() } }
        let edit = |was: &str, f: &dyn Fn(&mut Document)| { let mut d = parse_file(was, "t", None); f(&mut d); write_edited(&d, front_matter(was).0, &opts(was, &vault)).text };
        let push = |k: usize| move |d: &mut Document| d.blocks[k].text.push("!", Marks::default());
        assert_eq!(edit("# A\nwords\n## B\n- x\n", &push(1)), "# A\nwords!\n## B\n- x\n");
        assert_eq!(edit("# A\nwords\n## B\n- x\n", &push(0)), "# A!\nwords\n## B\n- x\n");
        assert_eq!(edit("---\na: 1\n---\n# A\nwords\n", &|d| { d.blocks[1].text.push("!", Marks::default()); d.props = None; }), "---\na: 1\n---\n# A\nwords!\n");
        assert_eq!(edit("# A\r\nwords\r\n```js title=\"x\"\r\n1\r\n```", &push(1)), "# A\r\nwords!\r\n```js title=\"x\"\r\n1\r\n```");
        assert_eq!(edit("# A\nwords\n```js title=\"x\"\n1\n```\n", &push(2)), "# A\nwords\n```js title=\"x\"\n1!\n```\n");
        // Its own lines gone, those beside it stay.
        assert_eq!(edit("# A\nwords\nmore\n## B\n", &|d| { d.blocks.remove(1); }), "# A\nmore\n## B\n");
        // An empty note's first words, and other folders, as ever.
        assert_eq!(edit("", &|d| d.blocks = vec![Block::new(BlockKind::Heading { level: 1, seq_auto: false }, RichText::plain("A")), Block::text("b")]), "# A\n\nb\n");

        let part = "## Week\nSome words with a [[Link]] and **more** of them, on a line of their own.\n- an item\n- [ ] a task\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n";
        let long = part.repeat(1_000_000 / part.len());
        let mut d = parse_file(&long, "t", None);
        let k = d.blocks.len() / 2;
        let k = (k..).find(|&k| d.blocks[k].kind == BlockKind::Text).unwrap();
        d.blocks[k].text.push("!", Marks::default());
        let t = web_time::Instant::now();
        let _ = write_file_with(&d, "", &opts(&long, &vault)).text;
        let whole = t.elapsed();
        let t = web_time::Instant::now();
        let out = write_edited(&d, "", &opts(&long, &vault)).text;
        eprintln!("a million characters written: whole {whole:?}, only what changed {:?}", t.elapsed());
        assert_eq!(out.len(), long.len() + 1);
    }
}
