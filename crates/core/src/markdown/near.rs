//! A big Markdown page saved by the sections edited. Writing the whole file reads it twice and writes every
//! block of it as many times (`write_file_with`): 2.3 s for 50 MB, for one character typed. Here a save
//! writes only the sections round what changed, between two places where page and file can be cut alike, and
//! puts them back between the rest of the text, which is copied.
//!
//! It answers None whenever a part of the file may not mean alone what it means in the whole, and the caller
//! writes the whole file: the text on disk isn't the one the cuts are of, link definitions (they reach
//! everywhere), `$$` left open (it takes the next `$$`, however far), the front matter changed or a divider
//! come first (it would be front matter to the next one, however far), or the sections either side of the
//! edit not coming out as they were, to the byte.
use super::*;

/// Files smaller than this are written whole: 128 KB takes about 5 ms.
pub const NEAR_BYTES: usize = 128 << 10;

/// Where a page and the text it was last written as can be cut alike: (top-level block, byte) of each heading
/// at the left edge after a blank line, as the reader read it (so never in a fence, HTML, a list or a quote).
pub struct Near {
    cuts: Vec<(usize, usize)>,
    /// The text the cuts are of, by its hash.
    text: u64,
    /// It has a line of `BLANK`, which `grouped_lines` looks for in the whole file.
    blank: bool,
}

/// What of the page may have changed since it was written as that text.
pub enum Since {
    /// Only what these top-level blocks hold: typing.
    Blocks(Vec<usize>),
    /// Anything: the page as it was then.
    Page(Document),
}

#[cfg(test)]
thread_local! {
    /// Texts written by their sections on this thread.
    pub(crate) static PARTS_WRITTEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn hash(t: &str) -> u64 { use std::hash::Hasher; let mut h = rustc_hash::FxHasher::default(); h.write(t.as_bytes()); h.finish() }
fn has_blank(t: &str) -> bool { t.contains(BLANK) && t.lines().any(|l| l.trim() == BLANK) }

/// The cuts of `text`, which a page of `blocks` was written as.
fn cuts(text: &str, blocks: &[Block]) -> Option<Vec<(usize, usize)>> {
    if text.contains('\r') || (text.contains("]:") && text.lines().any(|l| crate::paste::link_def(l).is_some())) { return None }
    let head = |b: &Block| matches!(b.kind, BlockKind::Heading { .. });
    let here: Vec<usize> = blocks.iter().enumerate().filter(|(_, b)| head(b)).map(|(i, _)| i).collect();
    if here.is_empty() { return Some(vec![]) }
    let body = front_matter(text).1;
    let (read, spans) = file_blocks(body);
    if read.len() != spans.len() { return None }
    let front = text.len() - body.len();
    let starts: Vec<usize> = std::iter::once(front).chain(body.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| front + i + 1)).collect();
    let line = |l: usize| &text[starts[l]..starts.get(l + 1).copied().unwrap_or(text.len())];
    // A `$$` with none after it to close it is words: one typed further down, in another part, would.
    let open = |(b, s): (&Block, &(usize, usize))| b.kind == BlockKind::Text && line(s.0).trim().strip_prefix("$$").is_some_and(|r| !r.contains("$$"));
    if text.contains("$$") && read.iter().zip(&spans).any(|(b, s)| s.1 == s.0 + 1 && open((b, s))) { return None }
    let there: Vec<usize> = read.iter().zip(&spans).filter(|(b, _)| head(b)).map(|(_, s)| s.0).collect();
    if there.len() != here.len() { return None }
    Some(here.into_iter().zip(there).filter(|&(_, l)| l > 0 && line(l).starts_with('#') && line(l - 1).trim().is_empty()).map(|(b, l)| (b, starts[l])).collect())
}

impl Near {
    /// Those of `text`, which `doc` was just written as whole (`write_file_with`); None where parts of it
    /// can't be written alone, or it has too few headings to be worth it. As long as reading the file.
    pub fn of(text: &str, doc: &Document) -> Option<Near> {
        if !doc.comments.is_empty() { return None }
        let cuts = cuts(text, &doc.blocks).filter(|c| c.len() > 2)?;
        Some(Near { cuts, text: hash(text), blank: has_blank(text) })
    }

    /// `write_file_with(doc, front, opts)` for a page changed as `since` says since it was written as
    /// `opts.original`: the text, and its own cuts for the next.
    pub fn write(self, since: &Since, doc: &Document, front: &str, opts: &Options) -> Option<(String, Near)> {
        let was = opts.original?;
        if hash(was) != self.text || front_matter(was).0 != front || !doc.comments.is_empty() { return None }
        let new = &doc.blocks;
        // The top-level blocks changed: `from..old_to` of the page as it was, `from..new_to` as it is.
        let (from, old_to, new_to) = match since {
            Since::Blocks(ks) => match (ks.iter().min(), ks.iter().max()) { (Some(a), Some(b)) => (*a, b + 1, b + 1), _ => return Some((was.to_string(), self)) },
            Since::Page(p) => {
                let old = &p.blocks;
                let same = old.iter().zip(new).take_while(|(a, b)| a == b).count();
                if same == old.len() && same == new.len() { return Some((was.to_string(), self)) }
                let tail = old[same..].iter().rev().zip(new[same..].iter().rev()).take_while(|(a, b)| a == b).count();
                (same, old.len() - tail, new.len() - tail)
            }
        };
        let moved = |b: usize| b + new_to - old_to;
        // From the heading of the section before the edit's to the end of the one after it.
        let first = self.cuts.partition_point(|c| c.0 < from).checked_sub(2);
        let after = self.cuts.partition_point(|c| c.0 < old_to);
        let last = Some(after + 1).filter(|&i| i < self.cuts.len());
        let (b0, t0) = first.map_or((0, 0), |i| self.cuts[i]);
        let (b1, t1) = last.map_or((new.len(), was.len()), |i| (moved(self.cuts[i].0), self.cuts[i].1));
        let part = Document { title: doc.title.clone(), icon: None, cover: None, blocks: new.get(b0..b1)?.to_vec(), props: None, comments: vec![] };
        let old = &was[t0..t1];
        let out = write_file_with(&part, if first.is_none() { front } else { "" }, &Options { original: Some(old), ..*opts });
        // (files to copy beside it are the whole save's to name)
        if !out.files.is_empty() { return None }
        let out = out.text;
        let blank = has_blank(&out);
        if blank && self.blank && !has_blank(old) { return None }
        if first.is_some_and(|i| !out.starts_with(&was[t0..self.cuts[i + 1].1])) || (last.is_some() && !out.ends_with(&was[self.cuts[after].1..t1])) { return None }
        let inner = cuts(&out, &part.blocks)?;
        let mut all = Vec::with_capacity(self.cuts.len() + inner.len());
        // (the part's own first heading starts it: no cut in the part, which has no blank line before it)
        all.extend_from_slice(&self.cuts[..first.map_or(0, |i| i + 1)]);
        all.extend(inner.iter().map(|&(b, t)| (b + b0, t + t0)));
        if let Some(i) = last { all.extend(self.cuts[i..].iter().map(|&(b, t)| (moved(b), t - t1 + t0 + out.len()))); }
        let mut text = String::with_capacity(was.len() - old.len() + out.len());
        for s in [&was[..t0], &out, &was[t1..]] { text.push_str(s); }
        // a divider come first would open front matter with one any way down (`not_front_matter`)
        if first.is_none() && front_matter(&text).0 != front { return None }
        #[cfg(test)]
        PARTS_WRITTEN.with(|n| n.set(n.get() + 1));
        let next = Near { cuts: all, text: hash(&text), blank: self.blank || blank };
        Some((text, next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(original: &str) -> Options<'_> { Options { in_place: true, original: Some(original), tables: None, ..Default::default() } }
    fn whole(d: &Document, was: &str) -> String { write_file_with(d, front_matter(was).0, &opts(was)).text }

    const PARTS: &[&str] = &["* star", "- dash\n    - under it\n\n      more of it", "+ plus", "1. one\n2. two", "3) three", "- [ ] todo", "- [x] done", "Setext\n===", "para <b>html</b> and $x$",
        "__under__ bold", "> quote\n> more\nlazy", "> [!note] Title\n> words", "```\nfence\n\n# not a heading\n\nblank\n```", "---", "| a | b |\n| - | - |\n| 1 | 2 |", "![alt](x.png)", "text\nlazy\\\nbroken",
        "$$\nx + y\n$$", "$$one$$", "<div>\n\n# in html\n\n</div>", "<!-- a\n\n# comment\n\n-->", "&nbsp;", "a\nb\n\nc\nd", "words with a [link](https://x.y)"];

    fn page(rand: &mut dyn FnMut(usize) -> usize) -> String {
        let mut src = if rand(3) == 0 { "---\ntags: [a]\n---\n\n".to_string() } else { String::new() };
        for s in 0..4 + rand(8) {
            src.push_str(&format!("{} Section {s}{}", "#".repeat(1 + rand(3)), ["\n", "\n\n"][rand(2)]));
            for _ in 0..rand(5) { src.push_str(PARTS[rand(PARTS.len())]); src.push_str(["\n", "\n\n", "\n\n", "\n\n\n"][rand(4)]); }
            if !src.ends_with("\n\n") && rand(5) > 0 { src.push('\n'); }
        }
        src
    }

    /// Typing (`Since::Blocks`) or anything (`Since::Page`); the top-level blocks typed in.
    fn edit(d: &mut Document, rand: &mut dyn FnMut(usize) -> usize) -> Option<Vec<usize>> {
        const TYPED: &[&str] = &[" x", "*", " # y", "[a]", "[a]: https://x.y", "`", "\\", "<b>", "<!--", "-->", " |", "$$", "$$", "$", "```", "\u{a0}"];
        const NEW: &[&str] = &["new", "- a", "# b", "1. c", "> q", "---", "```", "$$", "$$", "$$ a", "a $$", "", "", "<!--", "<div>", "[a]: https://x.y"];
        let (n, at) = (d.blocks.len(), rand(d.blocks.len()));
        match rand(10) {
            0..=3 => {
                let mut ks = vec![];
                for k in [at, rand(n)].into_iter().take(1 + rand(2)) {
                    let b = &mut d.blocks[k];
                    if b.kind.has_text() { if rand(2) == 0 { b.text = RichText::plain(TYPED[rand(TYPED.len())].trim()); } else { b.text.push(TYPED[rand(TYPED.len())], Default::default()); } ks.push(k); }
                }
                return Some(ks)
            }
            4 if n > 2 => { d.blocks.remove(at); }
            5 | 6 => d.blocks.insert(at, Block::text(NEW[rand(NEW.len())])),
            7 => d.blocks.insert(at, Block::new(BlockKind::Heading { level: 1 + rand(6) as u8, seq_auto: false }, RichText::plain("New"))),
            8 => if matches!(d.blocks[at].kind, BlockKind::Text | BlockKind::Heading { .. }) { d.blocks[at].kind = [BlockKind::Text, BlockKind::Bullet, BlockKind::Heading { level: 2, seq_auto: false }][rand(3)].clone(); },
            _ => { let k = rand(n); d.blocks.swap(at, k); }
        }
        None
    }

    /// Random edits saved one after another, each written by its sections and whole: the same bytes; or, where
    /// the whole file had to be written more strictly for a place elsewhere, a text that reads back as the page.
    /// `FDL_FUZZ_SEEDS` for more.
    #[test]
    fn random_edits_by_sections_are_the_whole_files() {
        let seeds: u64 = std::env::var("FDL_FUZZ_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(300);
        let (mut parts, mut differ, mut misread) = (0, 0, 0u64);
        let canonical = |b: &[Block]| write_file(&Document { blocks: b.to_vec(), ..Default::default() }, "", None);
        for s in 1..=seeds {
            let mut x = s.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let mut rand = |n: usize| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x % n as u64) as usize };
            let src = page(&mut rand);
            let mut d = parse_file(&src, "T", None);
            let mut text = whole(&d, &src);
            let mut near = Near::of(&text, &d);
            for step in 0..12 {
                let was = d.clone();
                let since = match edit(&mut d, &mut rand) { Some(ks) => Since::Blocks(ks), None => Since::Page(was) };
                let want = whole(&d, &text);
                // (a page the whole-file writer can't say: nothing to compare with)
                if canonical(&parse_file(&want, "T", None).blocks) != canonical(&d.blocks) { misread += 1; break }
                match near.take().and_then(|n| n.write(&since, &d, front_matter(&text).0, &opts(&text))) {
                    Some((got, n)) => {
                        parts += 1;
                        if got != want {
                            differ += 1;
                            let read = parse_file(&got, "T", None).blocks;
                            assert!(canonical(&read) == canonical(&d.blocks), "seed {s} step {step}\n--- was\n{text}\n--- by sections\n{got}\n--- whole\n{want}");
                        }
                        let again = cuts(&got, &d.blocks).expect("cut again");
                        assert_eq!(n.cuts, again, "seed {s} step {step}: the cuts kept are the text's\n{got}");
                        near = Some(n);
                        text = got;
                    }
                    None => { near = Near::of(&want, &d); text = want; }
                }
            }
        }
        println!("{parts} written by sections, {differ} not the whole file's bytes; {misread} of {seeds} pages given up");
        assert!(misread * 5 < seeds, "few pages are given up: {misread}");
        assert!(parts as u64 > seeds, "most are written by sections: {parts}");
        assert!(differ * 50 < parts, "nearly always the same bytes: {differ} of {parts}");
    }

    /// What a part can't tell alone is left to the whole file.
    #[test]
    fn what_reaches_across_sections_is_written_whole() {
        let body: String = (0..9).map(|i| format!("# S{i}\n\nwords {i}\n\n")).collect();
        let at = |src: &str| { let d = parse_file(src, "T", None); let t = whole(&d, src); (Near::of(&t, &d), d, t) };
        assert!(at(&body).0.is_some());
        assert!(at(&format!("{body}[a]: https://x.y\n")).0.is_none(), "a definition");
        assert!(at(&format!("$$ open\n\n{body}")).0.is_none(), "an equation left open");
        assert!(at("# One\n\nwords\n").0.is_none(), "nothing to gain");
        // `$$` typed above an equation: alone it would be words, in the file it opens one there
        let (near, mut d, text) = at(&format!("{body}$$\nx\n$$\n"));
        d.blocks[3].text = RichText::plain("$$");
        let got = near.unwrap().write(&Since::Blocks(vec![3]), &d, "", &opts(&text)).map(|r| r.0);
        assert!(got.is_none_or(|t| t == whole(&d, &text)));
        // a heading deleted leaves a divider first, and there is another far down
        let (near, mut d, text) = at(&format!("# Top\n\n---\n\n{body}---\n"));
        let was = d.clone();
        d.blocks.remove(0);
        assert!(near.unwrap().write(&Since::Page(was), &d, "", &opts(&text)).is_none());
        // another text on disk than the one the cuts are of
        let (near, d, text) = at(&body);
        assert!(near.unwrap().write(&Since::Blocks(vec![1]), &d, "", &opts(&text.replace("words 8", "theirs"))).is_none());
    }
}
