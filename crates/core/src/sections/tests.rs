use super::*;

const VAULT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/vault-routing/");

fn page(rel: &str) -> String { std::fs::read_to_string(format!("{VAULT}{rel}")).unwrap() }

/// A link as the tables below write it: `target role first-last line`.
fn row(r: &Route) -> String {
    let role = match r.role { Role::Heading { level } => format!("h{level}"), Role::Item => "item".into(), Role::Mention => "mention".into(), Role::Embed => "embed".into() };
    format!("{} {role} {}-{}", r.target, r.lines.0, r.lines.1)
}
fn rows(text: &str) -> Vec<String> { read(text).iter().map(row).collect() }

/// Every link of each fixture page, with what it does and the exact lines it takes along. The rules
/// are those of docs/design/obsidian-vault.md, 4.1; 8 and 9 need the files (`link_index`).
#[test]
fn the_rules_over_the_fixture_vault() {
    let table: &[(&str, &[&str])] = &[
        // 1 and 2: a section to the next heading as high; both links of a heading; 6: embeds send nothing.
        ("dailynotes/2026-01/2026-01-05.md", &["Alpha h2 3-13", "2026-01-05-Plan.docx embed 7-7", "Alpha h2 15-19", "Beta Plan h2 15-19", "Pasted image 20260105080000.png embed 19-19"]),
        // 4: an item with its children; 5: body text; no heading in either kind of fence; CRLF, no last line break.
        ("dailynotes/2026-01/2026-01-06.md", &["Alpha item 12-14", "Beta Plan mention 17-17", "Gamma, Delta, and More mention 17-17"]),
        // 8 is the index's: all three are here.
        ("dailynotes/2026-01/2026-01-07.md", &["Alpha h2 3-9", "Alpha h3 7-9", "Alpha item 9-9"]),
        // 3: a linked H1 takes the page, or up to the next.
        ("pages/Reference.md", &["Alpha h1 1-7"]),
        ("pages/Two titles.md", &["Alpha h1 1-3"]),
        // 5 and 6: front matter, table cells, comments; 7: alias and anchors.
        ("pages/Syntax.md", &["Beta Plan mention 4-4", "Alpha h2 8-26", "Alpha mention 10-10", "Reference mention 10-10", "Beta Plan item 18-18", "Alpha mention 23-23", "Beta Plan mention 24-24",
            "SKILL mention 26-26", "Same mention 26-26", "twin.png embed 26-26"]),
        ("pages/Comments.md", &["Beta Plan mention 3-3", "Beta Plan mention 14-14", "Alpha h2 26-28", "Beta Plan mention 28-28", "Alpha mention 32-32"]),
        ("pages/Edges.md", &["Alpha mention 3-3", "Beta Plan mention 4-4", "Alpha mention 7-7", "Beta Plan h2 9-15", "Alpha h2 9-15", "Alpha h1 17-32", "Beta Plan mention 19-19",
            "Beta Plan mention 21-21", "Beta Plan item 23-24", "Alpha mention 26-26", "Beta Plan mention 27-27", "Beta Plan item 29-29", "Beta Plan mention 31-31",
            "Alpha item 36-40", "Beta Plan mention 38-38", "Beta Plan item 40-40", "Alpha mention 43-43", "Alpha item 44-45", "Beta Plan item 44-45", "Alpha item 45-45",
            "Alpha embed 46-46", "../topics/Alpha.md item 47-47", "Edges mention 49-49", "Edges mention 49-49"]),
        ("topics/Alpha.md", &[]),
    ];
    for (file, want) in table { assert_eq!(rows(&page(file)), *want, "{file}"); }
}

#[test]
fn a_target_is_apart_from_its_anchor_and_alias() {
    let of = |s: &str| { let r = read(s).pop().unwrap(); (r.target, r.anchor, r.alias, r.path) };
    let t = |a: &str, b: &str, c: Option<&str>, d| (a.to_string(), b.to_string(), c.map(str::to_string), d);
    assert_eq!(of("[[Alpha]]"), t("Alpha", "", None, false));
    assert_eq!(of("[[ topics/Alpha #Details|the first ]]"), t("topics/Alpha", "Details", Some("the first"), false));
    assert_eq!(of("[[Alpha#One#Two]]"), t("Alpha", "One#Two", None, false));
    assert_eq!(of("[[Alpha#^b1]]"), t("Alpha", "^b1", None, false));
    assert_eq!(of("[x **y**](My%20Note.md#A%20part)"), t("My Note.md", "A part", None, true));
    assert_eq!(of("| a |\n| - |\n| [[Alpha\\|cell]] |"), t("Alpha", "", Some("cell"), false));
    for none in ["[[#Here]]", "[x](#here)", "[x](https://a.b/c.md)", "[x](mailto:a@b.c)", "`[[A]]`", "[[]]", "$[[A]]$"] { assert_eq!(rows(none), [""; 0], "{none}"); }
}

#[test]
fn the_order_of_links_in_a_heading_makes_no_difference() {
    let set = |s: &str| { let mut v = rows(s); v.sort(); v };
    let body = "\n\nWords.\n\n### Deeper\n\nMore.\n\n## Next\n\nOther.\n";
    let want = set(&format!("## [[A]] - [[B]] / [[C]]{body}"));
    assert_eq!(want, ["A h2 1-7", "B h2 1-7", "C h2 1-7"]);
    for h in ["[[C]] [[B]] [[A]]", "**[[B]]**: [[A]], *[[C]]*", "[[B|b]][[C]][[A#x]]"] { assert_eq!(set(&format!("## {h}{body}")), want, "{h}"); }
}

/// The scopes go by the parser's headings and by nothing else: a `#` line in a fence of either kind,
/// closed or not, is none.
#[test]
fn a_heading_in_a_fence_is_none() {
    for (open, close) in [("```", "```"), ("~~~", "~~~"), ("````", "````"), ("~~~ sh", "~~~~")] {
        for nl in ["\n", "\r\n"] {
            let text = ["## [[A]]", "", open, "# not one [[B]]", "~~", "``", close, "", "end", "# Next"].join(nl);
            assert_eq!(rows(&text), ["A h2 1-9"], "{open} {nl:?}");
            let doc = crate::markdown::parse_file(&text, "", None);
            let headings = doc.blocks.iter().filter(|b| matches!(b.kind, BlockKind::Heading { .. })).count();
            assert_eq!(headings, 2);
        }
    }
    assert_eq!(rows("# [[A]]\n\n```\n# [[B]]\n\n# [[C]]"), ["A h1 1-6"], "a fence that never closes");
}

/// What `at` leads to is what the lines say, nested blocks too, whatever the page.
#[test]
fn places_and_lines_agree() {
    let mut pages = vec![];
    let mut dirs = vec![std::path::PathBuf::from(VAULT), std::path::PathBuf::from(VAULT).join("../compat")];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.path().is_dir() { dirs.push(e.path()) } else if e.path().extension().is_some_and(|x| x == "md") { pages.push(std::fs::read_to_string(e.path()).unwrap()) }
        }
    }
    pages.push("> 1. a [[A]]\n>\n>    b\n> 2. c\n>    - d [[B]]\n>\n> > e [[C]]\n\n- x\n\n\n    ```\n    code\n\n    ```\n    - [[D]]\n\n- ![p](a.png)\n  - [[E]]\n".into());
    pages.push("> [!tip]\n> - a [[A]]\n>\n> b [[B]]\n\n> 💡 one\n> - [[C]]\n\none\ntwo\n\nthree\nfour [[D]]\n".into());
    fn shape(blocks: &[Block], lines: &[Lines], within: (usize, usize)) {
        assert_eq!(blocks.len(), lines.len());
        for (b, l) in blocks.iter().zip(lines) {
            assert!(within.0 <= l.from && l.from < l.to && l.to <= within.1, "{l:?} in {within:?}");
            shape(&b.children, &l.kids, (l.from, l.to));
        }
    }
    assert!(pages.len() > 20);
    for text in &pages {
        let (doc, lines) = crate::markdown::parse_file_with_lines(text, "", None);
        shape(&doc.blocks, &lines, (0, usize::MAX));
        let all: Vec<&str> = text.lines().collect();
        for r in read(text) {
            let first = all[r.lines.0 as usize - 1];
            assert!(first.contains(&format!("[[{}", r.target)) || r.path, "{} in {first:?}", r.target);
            if r.scope.part != Part::Props { assert_eq!(find(&doc, &r.scope), Found::One(r.at.clone()), "{r:?}"); assert!(r.at.blocks(&doc).is_some()); }
        }
    }
}

#[test]
fn a_scope_is_found_again_or_said_to_be_lost() {
    let doc = |s: &str| crate::markdown::parse_file(s, "", None);
    let was = "# Day\n\n## [[A]]\n\nOne.\n\n- [[A]] item\n\n## Repeated [[B]]\n\nFirst.\n\n## Repeated [[B]]\n\nSecond.\n";
    let keys = read(was);
    let (section, item, first, second) = (&keys[0].scope, &keys[1].scope, &keys[2].scope, &keys[3].scope);
    assert_eq!((section.nth, section.of, second.nth, second.of), (0, 1, 1, 2));
    assert_eq!(item.crumbs, ["Day", "A"]);
    let at = |s: &str, k: &ScopeKey| match find(&doc(s), k) { Found::One(p) => format!("{}-{}", p.from, p.to), f => format!("{f:?}") };
    // Edited inside, and pushed down by what came before.
    let edited = was.replace("One.", "One, and more.\n\nA new paragraph.").replace("# Day", "Above.\n\n# Day");
    assert_eq!((at(&edited, section), at(&edited, item)), ("2-6".into(), "5-6".into()));
    // Of two with the same words the untouched one is still known, wherever it went; the edited one is not guessed.
    let swapped = was.replace("First.", "X").replace("Second.", "First.");
    assert_eq!((at(&swapped, first), at(&swapped, second)), ("6-8".into(), "NotUnique".into()));
    // One went: the other is not taken for it.
    let one = was.replace("\n## Repeated [[B]]\n\nSecond.\n", "");
    assert_eq!((at(&one, first), at(&one, second)), ("4-6".into(), "NotUnique".into()));
    // A second one came: known while it holds what it did.
    let two = format!("{was}\n## [[A]]\n\nAnother.\n");
    assert_eq!((at(&two, section), at(&two.replace("One.", "1."), section)), ("1-4".into(), "NotUnique".into()));
    // The same words and the same content, as many as before: by number.
    let twins = "## T [[A]]\n\nx\n\n## T [[A]]\n\nx\n";
    let k = read(twins);
    assert_eq!((at(twins, &k[0].scope), at(twins, &k[1].scope)), ("0-2".into(), "2-4".into()));
    assert_eq!(at(&format!("{twins}\n## T [[A]]\n\nx\n"), &k[1].scope), "NotUnique");
    // Under a heading that was renamed: while it holds what it did.
    let renamed = was.replace("# Day", "# Evening");
    assert_eq!((at(&renamed, section), at(&renamed.replace("One.", "1."), section)), ("1-4".into(), "Missing".into()));
    assert_eq!(at("# Day\n", section), "Missing");
}

/// A picture is words where its file is not there and a picture where it is: the same scope.
#[test]
fn a_scope_is_the_same_whether_its_pictures_are_there() {
    let text = "## [[A]]\n\n![[a.png]]\n\n![[Page]]\n\n- x\n";
    let key = &read(text)[0].scope;
    let mut doc = crate::markdown::parse_file(text, "", None);
    doc.blocks[1] = Block::new(BlockKind::Image { src_kind: "src".into(), src: "/x/a.png".into(), width: None, height: None, caption: None, crop: None, share: None }, RichText::default());
    crate::markdown::wiki_page_embeds(&mut doc.blocks);
    doc.blocks[0].folded = true;
    let walk = Walk::over(&doc, None, &Hides::default());
    assert_eq!(walk.hash(&walk.units[0]), key.hash);
}

/// A comment left open in a section hides the headings after it: what they have is not the section's, whatever they are called by now.
#[test]
fn an_open_comment_takes_no_section_of_others() {
    use super::filed::{Filed, rest_from};
    let doc = |t: &str| crate::markdown::parse_file(t, "", None);
    let text = "## A [[T]]\n\nx\n\n%% y\n\n## B\n\nz %% w\n";
    let (page, key) = (doc(text), read("## A [[T]]\n\nx\n")[0].scope.clone());
    let filed = Filed::of(&page, key, &Place { up: vec![], from: 1, to: 3 });
    let end = |t: &str| filed.place(&doc(t)).map(|p| (p.from, p.to));
    assert_eq!(end(text), Ok((1, 3)));
    // what follows it renamed: no more than it had, and where that is another by now, not to be told
    assert_eq!(end(&text.replace("## B", "## C")), Ok((1, 3)));
    assert_eq!(end(&text.replace("## B", "## C").replace("x\n", "x2\n")), Err(Found::NotUnique));
    // What a card doesn't show is told by what it says, not counted from the end.
    let of = |t: &str| doc(t).blocks;
    let was = of("a\n\nb\n");
    let k = |shown: &str, rest: &str| rest_from(&was, &if shown.is_empty() { vec![] } else { of(shown) }, &of(rest));
    assert_eq!((k("a\n", "b\n"), k("a2\n", "b2\n"), k("a\n\nb\n", "new\n"), k("", "a\n")), (1, 1, 2, 0));
}
