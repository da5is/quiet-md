//! Random edits in a random scope of random pages: nothing outside it changes by a byte.
use super::*;
use crate::editor::fuzz_tests::{Rng, check_blocks, report, run_seeds, seeds_from_env, step};
use crate::markdown::{Options, lines_at, only_within, parse_file, write_narrow};

const PARTS: &[&str] = &["words of a paragraph", "two lines\nof words", "- one\n- two\n    - under two\n    - and another\n- three", "* star\n\t* tab\n\t\t* tabs\n* last", "+ plus\n  + two in", "1. one\n2. two\n   - mixed\n3. three", "- [ ] to do\n- [X] done\n    - [ ] part",
    "> quoted\n> more", "> - quoted item\n>     - under it\n> - another", "> [!note] Title\n> words\n> - item", "```\n# no heading\n- no item\n```", "~~~sh\nls\n~~~", "| a | b |\n| :-- | - |\n| 1 | 2 |", "---", "$$\nx + y\n$$", "<div>\n<b>html</b>\n</div>", "![alt](picture.png)", "![[Some page]]",
    "%% a comment %%", "%% open\n\n## in a comment\n\nclosed %%", "text with a [link](https://example.org) and [a ref][r]", "[r]: https://example.org/r", "&nbsp;", "a\nb\n\nc\nd", "- item\n\n    its paragraph\n\n- next", "- item\n  wrapped on\n    - child", "\\* not an item", "*under* __way__ `code`", "Setext\n===", "- a\n\n\n- b"];
const LINKED: &[&str] = &["[[Alpha]]", "[[Alpha]] - [[Beta Plan]]", "[[Alpha|the first]] and more", "[[Alpha]] notes", "call [[Alpha]] today", "[Alpha](Alpha.md)"];

/// A page as a person, Obsidian or a sync left it.
fn page(rng: &mut Rng) -> String {
    let mut out = String::new();
    if rng.chance(25) { out.push_str("---\ntags: [a]\nup: \"[[Alpha]]\"\n---\n"); if rng.chance(50) { out.push('\n'); } }
    let part = |rng: &mut Rng, out: &mut String| {
        if rng.chance(35) {
            let l = *rng.pick(LINKED);
            let mark = *rng.pick(&["-", "*", "- [ ]", "1.", "- [x]"]);
            let pad = if rng.chance(30) { "    - before\n" } else { "" };
            out.push_str(&format!("- parent\n{pad}    {mark} {l}\n        - child\n            - grandchild\n    - sibling\n{mark} {l}\n    text under it\n"));
        } else { out.push_str(rng.pick(PARTS)); }
    };
    if rng.chance(40) { part(rng, &mut out); out.push_str("\n\n"); }
    for _ in 0..2 + rng.below(4) {
        let l = if rng.chance(60) { *rng.pick(LINKED) } else { *rng.pick(&["Plain", "Repeated", "Repeated"]) };
        out.push_str(&format!("{} {l}{}", "#".repeat(1 + rng.below(3)), rng.pick(&["\n", "\n\n", "\n\n", " ##\n", "\n\n\n"])));
        for _ in 0..rng.below(4) { part(rng, &mut out); out.push_str(rng.pick(&["\n\n", "\n\n", "\n\n", "\n", "\n\n\n", "  \n\n"])); }
    }
    match rng.below(4) { 0 => { out.truncate(out.trim_end().len()); } 1 => { out.truncate(out.trim_end().len()); out.push('\n'); } _ => {} }
    if rng.chance(30) { out = out.replace('\n', "\r\n"); }
    if rng.chance(8) { out.insert(0, '\u{feff}'); }
    out
}

/// As a save from a card writes it: only what changed, or as any page is where that leaves the rest too.
fn write(doc: &Document, was: &str, within: (u32, u32)) -> Option<String> {
    let opts = Options { original: Some(was), ..Default::default() };
    let front = crate::markdown::front_matter(was.trim_start_matches('\u{feff}')).0;
    write_narrow(doc, &opts).map(|e| e.text).or_else(|| Some(crate::markdown::write_file_with(doc, front, &opts).text)).filter(|t| only_within(was, t, &[within]).is_some())
}

/// Whether Markdown can say the page at all: as any page is written over the file, whatever that changes, it reads back as it.
fn says(doc: &Document, was: &str) -> bool {
    let front = crate::markdown::front_matter(was.trim_start_matches('\u{feff}')).0;
    let text = crate::markdown::write_file_with(doc, front, &Options { original: Some(was), ..Default::default() }).text;
    let fresh = |d: &Document| crate::markdown::write_file(d, "", None);
    fresh(&parse_file(&text, "", None)) == fresh(doc)
}

static SAVES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static NOT_WRITTEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static UNSAYABLE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static TAKEN_BACK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The blocks as they are, but for a number an item now says itself (`number_on`).
fn said(d: &Document) -> String { let mut d = d.clone(); crate::model::each_block_mut(&mut d.blocks, &mut |b| if let BlockKind::Ordered { seq } = &mut b.kind { *seq = None }); format!("{:?}", d.blocks) }

fn scopes(doc: &Document) -> Vec<(Vec<u32>, u32)> {
    fn items(bs: &[Block], up: &mut Vec<u32>, out: &mut Vec<(Vec<u32>, u32)>) {
        for (i, b) in bs.iter().enumerate() {
            if b.kind.is_list() { out.push((up.clone(), i as u32)); }
            up.push(i as u32); items(&b.children, up, out); up.pop();
        }
    }
    let mut out: Vec<_> = doc.blocks.iter().enumerate().filter(|(_, b)| matches!(b.kind, BlockKind::Heading { .. })).flat_map(|(i, _)| [(vec![], i as u32), (vec![], i as u32)]).collect();
    items(&doc.blocks, &mut vec![], &mut out);
    out
}

fn run(seed: u64, steps: usize) {
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let text = page(&mut rng);
    let doc = parse_file(&text, "Note", None);
    let all = scopes(&doc);
    if all.is_empty() { return }
    let (up, i) = rng.pick(&all).clone();
    let Some((key, _)) = sections::scope_at(&doc, &up, i) else { return };
    let of = if key.part == Part::Item { sections::Place { up: up.clone(), from: i, to: i + 1 }.blocks(&doc).unwrap()[0].children.len() } else { sections::section_end(&doc, i as usize) - i as usize - 1 };
    let hidden = if rng.chance(25) { rng.below(of + 1) } else { 0 };
    let Ok(mut c) = Core::within(doc.clone(), &key, hidden) else { return };
    assert!(*c.whole() == doc, "seed {seed}: opening changes nothing");
    c.markdown = true;
    let within = { let at = c.scope_place().unwrap(); lines_at(&text, &at.up, at.from..at.to, key.part == Part::Section) }.unwrap();
    // the blocks outside: those before the scope and after it, at its level and above
    let outside = |d: &Document, c: &Core| -> String {
        let (mut d, w) = (d.clone(), c.within.as_ref().unwrap());
        let n = c.standing().len();
        let l = list_mut(&mut d, &w.at.up).unwrap();
        l.splice(w.at.from as usize..w.at.from as usize + n, []);
        said(&d)
    };
    let before = { let mut d = doc.clone(); let w = c.within.as_ref().unwrap(); list_mut(&mut d, &w.at.up).unwrap().splice(w.at.from as usize..w.at.to as usize, []); said(&d) };
    c.filed();
    let mut now = within;
    let own = c.doc.blocks.first().map(sections::own_links);
    let (mut vim, mut base) = (crate::editor::vim::VimState::default(), Core::new(c.doc.clone()));
    let mut log: Vec<String> = vec![];
    let mut disk = text.clone();
    for n in 0..steps {
        let fail = |c: &Core, log: &[String], e: String| -> ! { panic!("scope seed {seed}, step {n}: {e}\nscope {key:?} hidden {hidden} lines {within:?}\nlast steps:\n  {}\nfile:\n{disk}\n---- doc\n{}", log.iter().rev().take(6).rev().cloned().collect::<Vec<_>>().join("\n  "), crate::docxml::serialize(&c.doc)) };
        log.push(step(&mut c, &mut rng, &mut vim, &mut base));
        if !c.settle() { c.take_refused(); TAKEN_BACK.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
        c.reveal_caret();
        if c.sel.head.block == TITLE || c.sel.anchor.block == TITLE { fail(&c, &log, "the caret is in the page's title".into()) }
        let stops: HashSet<BlockId> = c.units().iter().map(|u| u.id).collect();
        for p in [c.sel.head, c.sel.anchor] { if !stops.contains(&p.block) && c.block(p.block).is_none() { fail(&c, &log, format!("the selection {p:?} is outside")) } }
        if let Err(e) = check_blocks(&c.doc.blocks, None, &mut HashSet::new()) { fail(&c, &log, e) }
        let whole = c.whole().into_owned();
        if outside(&whole, &c) != before { fail(&c, &log, "a block outside changed".into()) }
        if key.part == Part::Item && (c.doc.blocks.len() != 1 || c.doc.blocks.first().map(sections::own_links) != own) { fail(&c, &log, "the item is not what it was".into()) }
        // saved now and then, over what was saved before, as the file is
        if rng.chance(25) || n + 1 == steps {
            SAVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if !says(&whole, &disk) { UNSAYABLE.fetch_add(1, std::sync::atomic::Ordering::Relaxed); continue }
            match write(&whole, &disk, now) {
                Some(new) => {
                    if only_within(&text, &new, &[within]).is_none() { fail(&c, &log, format!("bytes outside changed: {:?}\n---- first\n{text}", new)) }
                    disk = new;
                    now = only_within(&text, &disk, &[within]).unwrap()[0].unwrap();
                    c.filed();
                    let f = c.scope_filed().unwrap();
                    if !f.place(&whole).is_ok_and(|p| p.blocks(&whole).unwrap() == &f.was[..]) { panic!("scope seed {seed}: not found where it is {log:?}: {:?} {:?}\n{:?}", f.place(&whole), c.scope_place(), f.place(&whole).ok().map(|p| (p.blocks(&whole).unwrap().to_vec(), f.was.clone()))) }
                }
                None => { NOT_WRITTEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed); if std::env::var_os("FDL_FUZZ_TRACE").is_some() { eprintln!("seed {seed} step {n}: not written, {key:?} {up:?} {i} {:?} lines {now:?}\n{disk}\n-----\n{}\n---- only\n{}", c.scope_place(), crate::markdown::write_file(&whole, "", None), write_narrow(&whole, &Options { original: Some(&disk), ..Default::default() }).map(|e| e.text).unwrap_or_default()); } }
            }
        }
    }
    let same = |d: &Document| { let mut d = d.clone(); d.comments.clear(); crate::model::each_block_mut(&mut d.blocks, &mut |b| { b.folded = false; b.comments.clear(); let n = b.text.len(); b.text.update_marks(0..n, |m| m.comments.clear()); }); format!("{:?}", d.blocks) };
    while c.redo() {}
    let end = same(&c.doc);
    let mut undone = 0;
    while c.undo() { undone += 1; assert!(outside(&c.whole(), &c) == before, "scope seed {seed}: undo reaches outside"); }
    // (what came in outside the history, as a big page's second part does, is in every step)
    let start = base.doc.clone();
    let loaded = key.part == Part::Item && log.iter().any(|l| l.starts_with("append_loaded"));
    if undone < 500 && !loaded { assert!(same(&c.doc) == same(&start), "scope seed {seed}: undoing everything is not the start\n{}\n----\n{}\nsteps {log:?}", same(&c.doc), same(&start)); }
    while c.redo() {}
    assert!(same(&c.doc) == end, "scope seed {seed}: redoing everything is not the end");
}

#[test]
fn random_edits_in_a_scope_leave_the_rest() {
    let steps = std::env::var("FDL_FUZZ_STEPS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let fails = run_seeds(seeds_from_env(150), |seed| run(seed, steps));
    let n = |a: &std::sync::atomic::AtomicU64| a.load(std::sync::atomic::Ordering::Relaxed);
    println!("{} saves, {} not written, {} not to be said in Markdown, {} edits taken back", n(&SAVES), n(&NOT_WRITTEN), n(&UNSAYABLE), n(&TAKEN_BACK));
    assert!(fails.is_empty(), "{}", report(&fails));
}

/// Two scopes of a page and the page itself edited in turn, each followed by the others at once: one page, no block twice or lost.
fn run_views(seed: u64, steps: usize) {
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let doc = parse_file(&page(&mut rng), "Note", None);
    let all = scopes(&doc);
    if all.is_empty() { return }
    let mut views = vec![Core::new(doc.clone())];
    for _ in 0..3 {
        let (up, i) = rng.pick(&all).clone();
        if let Some((k, _)) = sections::scope_at(&doc, &up, i) && let Ok(c) = Core::within(doc.clone(), &k, 0) { views.push(c); }
    }
    let mut vims: Vec<_> = views.iter().map(|_| crate::editor::vim::VimState::default()).collect();
    let mut log: Vec<String> = vec![];
    for n in 0..steps {
        let k = rng.below(views.len());
        if views[k].scope_lost().is_some() { continue }
        let before = views[k].whole().into_owned();
        let what = if rng.chance(25) { if rng.chance(70) { views[k].undo(); "undo".into() } else { views[k].redo(); "redo".into() } } else if rng.chance(8) { views[k].end_scope(); "end_scope".into() } else {
            // (its other half of what a big page's second part adds has no part here)
            let mut base = Core::new(Document::default());
            step(&mut views[k], &mut rng, &mut vims[k], &mut base)
        };
        views[k].settle();
        log.push(format!("{k}: {what}"));
        let whole = views[k].whole().into_owned();
        let tail = || log.iter().rev().take(8).rev().cloned().collect::<Vec<_>>().join("\n  ");
        let mut seen = HashSet::new();
        if let Err(e) = check_blocks(&whole.blocks, None, &mut seen) { panic!("views seed {seed}, step {n}: {e}\nlast steps:\n  {}", tail()) }
        let now = Arc::new(whole.clone());
        for j in (0..views.len()).filter(|j| *j != k) {
            if views[j].scope_lost().is_some() { continue }
            let kind = views[k].last_kind();
            // (what is in a view's own heading comes under it there, as the file has it)
            let flat = |d: &Document| { let mut d = d.clone(); while let Some(i) = d.blocks.iter().position(|b| matches!(b.kind, BlockKind::Heading { .. }) && !b.children.is_empty()) { take_under(&mut d, i); } d };
            if views[j].follow(now.clone(), kind) && *views[j].whole() != whole && flat(&views[j].whole()) != flat(&whole) { panic!("views seed {seed}, step {n}: view {j} has another page\nlast steps:\n  {}\n{}\n----\n{}\n---- before\n{}", tail(), crate::docxml::serialize(&whole), crate::docxml::serialize(&views[j].whole()), crate::docxml::serialize(&before)) }
        }
    }
}

#[test]
fn views_of_one_page_stay_one_page() {
    let fails = run_seeds(seeds_from_env(150), |seed| run_views(seed, 60));
    assert!(fails.is_empty(), "{}", report(&fails));
}

/// A `%%` typed in a section pairs with one further down the page: what is between is hidden, not the section's.
#[test]
fn a_comment_mark_typed_takes_in_no_section_below() {
    let text = "## [[Alpha]]\n\none\n\n## [[Beta]]\n\nbeta text\n\n%% note %%\n\n## Rest\n\nz\n";
    let doc = parse_file(text, "", None);
    let key = sections::scope_at(&doc, &[], 0).unwrap().0;
    let (mut a, mut b) = (Core::within(doc.clone(), &key, 0).unwrap(), Core::within(doc, &key, 0).unwrap());
    let id = a.units()[0].id;
    a.sel = Selection::caret(Pos::new(id, 3));
    a.enter();
    a.insert_text("%% to do");
    assert!(b.follow(a.whole_shared(), None));
    assert_eq!(b.doc.plain_text(), "one\n%% to do");
    // read anew, no block known by its id
    let mut c = b.clone();
    assert!(c.follow(Arc::new(parse_file(&crate::markdown::write_file(&a.whole(), "", None), "", None)), None));
    assert_eq!(c.doc.plain_text(), "one\n%% to do");
    for v in [&mut b, &mut c] {
        v.select_all();
        v.backspace();
        assert!(v.whole().plain_text().ends_with("Beta\nbeta text\n%% note %%\nRest\nz"), "{:?}", v.whole().plain_text());
    }
}

/// Lines within lines: an item in a section that is edited too.
#[test]
fn the_lines_of_a_scope_in_another() {
    let old = "## A\n\none\n\n- item\n  - kid\n\nend\n\n## B\n\nz\n";
    for (new, to) in [(old.replace("one", "one typed"), 8), (old.replace("kid", "kid\n  - kid2"), 9)] {
        assert_eq!(only_within(old, &new, &[(2, 8), (5, 6)]), Some(vec![Some((2, to)), None]), "the one inside is looked up again");
        assert_eq!(only_within(old, &new, &[(5, 6), (2, 8)]), Some(vec![None, Some((2, to))]));
    }
    assert_eq!(only_within(old, &old.replace("z", "y"), &[(2, 8), (5, 6)]), None);
}

/// Several blocks put in under an item at once (files dropped on it), then an edit of its own line that is taken back: that one alone, not what was put in before it.
#[test]
fn an_edit_taken_back_leaves_the_one_before() {
    let doc = parse_file("- call [[Alpha]] today\n    - child\n", "", None);
    let key = sections::scope_at(&doc, &[], 0).unwrap().0;
    let mut c = Core::within(doc, &key, 0).unwrap();
    let (item, child) = (c.doc.blocks[0].id, c.doc.blocks[0].children[0].id);
    c.sel = Selection::caret(Pos::new(child, 5));
    let two: Vec<Block> = [BlockKind::Divider, BlockKind::Divider].map(|k| Block::new(k, Default::default())).to_vec();
    c.insert_blocks(two);
    c.settle();
    let was = c.doc.clone();
    assert_eq!(was.blocks[0].children.len(), 3);
    c.sel = Selection::caret(Pos::new(item, 8));
    c.backspace();
    c.settle();
    assert!(c.take_refused(), "the link stays");
    assert_eq!(c.doc.blocks, was.blocks);
    assert!(c.undo() && c.doc.blocks[0].children.len() == 1);
}

/// A heading typed in a section inside this one ends this one before what the file has in it still: a save of this one leaves that where it is.
#[test]
fn a_heading_typed_inside_takes_nothing_from_the_section_around() {
    let doc = parse_file("# Day\n\n## [[Alpha]] a\n\nwords\n\n### [[Beta]]\n\none\n\ntwo\n\n### [[Gamma]]\n\nlast\n\n## After\n\nend\n", "n", None);
    let at = |t: &str| crate::sections::scope_at(&doc, &[], doc.blocks.iter().position(|b| b.text.text.contains(t)).unwrap() as u32).unwrap().0;
    let (mut a, mut b) = (Core::within(doc.clone(), &at("Alpha"), 0).unwrap(), Core::within(doc.clone(), &at("Beta"), 0).unwrap());
    a.filed();
    b.filed();
    b.checkpoint(EditKind::Other);
    let one = b.doc.blocks[0].id;
    b.sel = Selection::caret(Pos::new(one, 3));
    b.enter();
    b.insert_text("## ");
    b.markdown_block_shortcut();
    b.insert_text("New");
    b.scope_edited();
    assert!(a.follow(b.whole_shared(), None));
    let words = |bs: &[Block]| bs.iter().map(|b| b.text.text.clone()).collect::<Vec<_>>().join("|");
    assert_eq!(words(&a.doc.blocks), "words|[[Beta]]|one".replace("[[Beta]]", &words(&doc.blocks[3..4])));
    let now = words(&a.scope_save().unwrap().now);
    assert!(now.contains("one|New|two") && now.ends_with("last"), "{now}");
}

/// A page read anew has other ids: two editors of one section are still known for that once both have it, also one that was out of step.
#[test]
fn two_of_one_section_are_told_after_the_page_was_read_anew() {
    let read = || parse_file("# Day\n\n## [[Alpha]]\n\none\n\n## After\n\nend\n", "n", None);
    let doc = read();
    let key = crate::sections::scope_at(&doc, &[], 1).unwrap().0;
    let (mut a, mut b) = (Core::within(doc.clone(), &key, 0).unwrap(), Core::within(doc, &key, 0).unwrap());
    a.filed();
    b.filed();
    a.set_apart(a.scope_blocks());
    let page = Arc::new(read());
    assert!(a.follow(page.clone(), None) && b.follow(page, None));
    assert!(a.scope_holds(&b) && b.scope_holds(&a));
}

/// Set apart with a heading typed at its end, the last section of its page: one written after it meanwhile is not taken for its own.
#[test]
fn a_section_set_apart_takes_no_new_one_after_it() {
    let doc = parse_file("# Day\n\n## [[Alpha]]\n\none\n", "n", None);
    let mut a = Core::within(doc.clone(), &crate::sections::scope_at(&doc, &[], 1).unwrap().0, 0).unwrap();
    a.filed();
    let base = a.scope_blocks();
    a.checkpoint(EditKind::Other);
    a.sel = Selection::caret(Pos::new(a.doc.blocks[0].id, 3));
    a.enter();
    a.insert_text("## ");
    a.markdown_block_shortcut();
    a.insert_text("New");
    a.scope_edited();
    a.set_apart(base);
    let mut page = doc;
    page.blocks.extend(parse_file("## Theirs\n\nwords\n", "n", None).blocks);
    assert!(a.follow(Arc::new(page), None));
    let t = a.whole().plain_text();
    assert!(t.contains("New") && t.contains("Theirs") && t.contains("words"), "{t}");
}

/// The heading after a section made words in another view, what is under it is the section's by the rules; lost, it takes none of that out of the page.
#[test]
fn a_lost_section_leaves_what_followed_it() {
    let doc = parse_file("# Day\n\n## [[Alpha]]\n\none\n\n## After\n\nend\n", "n", None);
    let mut a = Core::within(doc.clone(), &crate::sections::scope_at(&doc, &[], 1).unwrap().0, 0).unwrap();
    a.filed();
    a.checkpoint(EditKind::Other);
    a.sel = Selection::caret(Pos::new(a.doc.blocks[0].id, 3));
    a.insert_text(" typed");
    a.scope_edited();
    let mut page = a.whole().into_owned();
    page.blocks.iter_mut().find(|b| b.text.text == "After").unwrap().kind = BlockKind::Text;
    assert!(a.follow(Arc::new(page), None));
    assert!(a.doc.plain_text().contains("end"));
    let t = Core::page_without(&[&a], &[true], &[]).unwrap().plain_text();
    assert!(t.contains("one") && !t.contains("typed") && t.contains("After") && t.contains("end"), "{t}");
}

/// Set apart, with a section written meanwhile in the middle of it: that is not taken for its own, whose blocks are on both sides.
#[test]
fn a_section_set_apart_takes_none_written_into_it() {
    let doc = parse_file("# Day\n\n## [[Alpha]]\n\none\n\n### Under\n\ntwo\n\n## After\n\nend\n", "n", None);
    let mut a = Core::within(doc.clone(), &crate::sections::scope_at(&doc, &[], 1).unwrap().0, 0).unwrap();
    a.filed();
    let base = a.scope_blocks();
    a.checkpoint(EditKind::Other);
    a.sel = Selection::caret(Pos::new(a.doc.blocks[0].id, 3));
    a.insert_text(" typed");
    a.scope_edited();
    a.set_apart(base);
    let mut page = doc;
    let i = page.blocks.iter().position(|b| b.text.text == "Under").unwrap();
    page.blocks.splice(i..i, parse_file("## Theirs\n\nwords\n", "n", None).blocks);
    assert!(a.follow(Arc::new(page), None));
    let t = a.whole().plain_text();
    assert!(t.contains("one typed") && t.contains("Theirs") && t.contains("words"), "{t}");
}

/// Set apart with its last block not shown, and another written after that one meanwhile: both are there still, whether the page was read anew or not.
#[test]
fn what_a_scope_set_apart_does_not_show_stays_when_more_comes_after_it() {
    for (was, now) in [("## [[Alpha]]\n\none\n\ntwo\n\nrest\n", "## [[Alpha]]\n\none\n\ntwo\n\nrest\n\nmore\n"), ("- on [[Alpha]]\n    - one\n    - two\n    - rest\n", "- on [[Alpha]]\n    - one\n    - two\n    - rest\n    - more\n")] {
        let read = |t: &str| parse_file(&format!("# Day\n\n{t}\n## After\n\nend\n"), "n", None);
        let (doc, mut same) = (read(was), read(was));
        same.blocks.clone_from(&doc.blocks);
        let more = read(now);
        if was.starts_with('#') { same.blocks.insert(5, more.blocks[5].clone()); } else { let kids = &more.blocks[1].children; same.blocks[1].children.push(kids[3].clone()); }
        for page in [more, same] {
            let mut a = Core::within(doc.clone(), &crate::sections::scope_at(&doc, &[], 1).unwrap().0, 1).unwrap();
            a.filed();
            let base = a.scope_filed().unwrap().was.to_vec();
            let u = a.units().into_iter().find(|u| a.text_of(u.id).is_some_and(|t| t.text == "one")).unwrap();
            a.checkpoint(EditKind::Other);
            a.sel = Selection::caret(Pos::new(u.id, 3));
            a.insert_text(" typed");
            a.scope_edited();
            a.set_apart(base);
            assert!(a.follow(Arc::new(page), None));
            let t = a.whole().plain_text();
            assert!(["one typed", "two", "rest", "more", "end"].iter().all(|w| t.matches(w).count() == 1), "{t}");
            assert_eq!(a.scope_hidden(), 2);
        }
    }
}
