use super::*;
use crate::sections::{Part, Place, Route, ScopeKey};

fn day(s: &str) -> Day { let v: Vec<i64> = s.split('-').map(|p| p.parse().unwrap()).collect(); Day { year: v[0], month: v[1] as u32, day: v[2] as u32 } }

/// A card of `source`: its role (`h`, `i`, `m`), the headings above it (` › ` between), the other topics it names.
fn card(source: &str, date: Option<&str>, role: &str, above: &str, with: &[&str], n: u32) -> Card {
    let role = match role { "h" => Role::Heading { level: 2 }, "i" => Role::Item, _ => Role::Mention };
    let crumbs = above.split(" › ").filter(|s| !s.is_empty()).map(str::to_string).collect();
    let scope = ScopeKey { part: Part::Section, text: format!("part {n}"), nth: n, of: 1, crumbs, hash: n as u64 };
    Card { source: source.into(), date: date.map(day), ambiguous: vec![], chosen: vec![], with: with.iter().map(|s| s.to_string()).collect(),
        route: Route { target: "T".into(), anchor: String::new(), alias: None, path: false, role, scope, at: Place::default(), lines: (n, n) } }
}

fn cards() -> Vec<Card> {
    vec![
        card("d/2026-03-02.md", Some("2026-03-02"), "i", "2026-03-02 › Tasks", &["t/B.md"], 0),
        card("d/2026-03-02.md", Some("2026-03-02"), "i", "2026-03-02 › Tasks", &[], 1),
        card("d/2026-03-02.md", Some("2026-03-02"), "h", "2026-03-02", &["t/B.md", "t/C.md"], 2),
        card("d/2026-02-01.md", Some("2026-02-01"), "h", "", &["t/C.md"], 3),
        card("d/2024-12-31.md", Some("2024-12-31"), "h", "", &["t/B.md"], 4),
        card("p/Ref.md", None, "h", "", &["t/B.md", "t/C.md", "t/D.md"], 5),
    ]
}

fn show(cards: &[Card], view: &View, older: bool) -> Vec<String> {
    let texts: Vec<String> = (0..cards.len()).map(|i| format!("the words of part {i}, {}", if i % 2 == 0 { "even" } else { "odd" })).collect();
    layout(cards, view, &|i| &texts[i], day("2026-03-10"), older, &|s| s == "folded.md").rows.into_iter().map(|r| match r {
        Row::Topic { path, cards } => format!("# {} {cards}", path.as_deref().map_or("the rest", stem)),
        Row::Source { first, cards: n } => format!("{} {n}", stem(&cards[first].source)),
        Row::Card { card, trail } => format!("- {card}{}", if trail { format!(" [{}]", super::trail(&cards[card]).join(" › ")) } else { String::new() }),
        Row::Older(n) => format!("older {n}"),
    }).collect()
}

#[test]
fn newest_first_each_page_whole_with_a_year_shown() {
    let c = cards();
    // The date's own heading is not said again; two cards under one heading say it once.
    assert_eq!(show(&c, &View::default(), false), ["2026-03-02 3", "- 0 [Tasks]", "- 1", "- 2", "2026-02-01 1", "- 3", "older 1", "Ref 1", "- 5"]);
    assert_eq!(show(&c, &View::default(), true), ["2026-03-02 3", "- 0 [Tasks]", "- 1", "- 2", "2026-02-01 1", "- 3", "2024-12-31 1", "- 4", "Ref 1", "- 5"]);
    assert_eq!(show(&c, &View { order: Order::Strongest, ..Default::default() }, false).last().unwrap(), "older 1");
    // Nothing within the year: the year ends with the newest there is.
    let old = [card("a.md", Some("2023-06-01"), "h", "", &[], 0), card("b.md", Some("2022-07-01"), "h", "", &[], 1), card("c.md", Some("2022-05-01"), "h", "", &[], 2)];
    assert_eq!(show(&old, &View::default(), false), ["a 1", "- 0", "b 1", "- 1", "older 1"]);
}

#[test]
fn by_strength_headings_lead_then_shared_topics_then_the_date() {
    let v = View { order: Order::Strongest, ..Default::default() };
    assert_eq!(show(&cards(), &v, true), ["Ref 1", "- 5", "2026-03-02 3", "- 0 [Tasks]", "- 1", "- 2", "2026-02-01 1", "- 3", "2024-12-31 1", "- 4"]);
    let c = [card("a.md", Some("2026-03-01"), "m", "", &["x.md", "y.md"], 0), card("b.md", Some("2026-02-01"), "i", "", &[], 1), card("c.md", Some("2026-01-01"), "h", "", &[], 2), card("d.md", Some("2026-01-02"), "h", "", &[], 3)];
    assert_eq!(show(&[c[0].clone(), c[1].clone(), c[3].clone(), c[2].clone()], &v, false).iter().filter(|r| !r.starts_with('-')).cloned().collect::<Vec<_>>(), ["d 1", "c 1", "b 1", "a 1"]);
}

#[test]
fn grouped_by_topic_a_card_shows_once_and_the_groups_are_few() {
    let v = View { group: Group::Topic, ..Default::default() };
    // B and C are named by three each: a card naming both goes under the first.
    assert_eq!(show(&cards(), &v, true), ["# B 4", "2026-03-02 2", "- 0 [Tasks]", "- 2", "2024-12-31 1", "- 4", "Ref 1", "- 5", "# C 1", "2026-02-01 1", "- 3", "# the rest 1", "2026-03-02 1", "- 1 [Tasks]"]);
    let topics: Vec<String> = (0..20).map(|i| format!("t/T{i:02}.md")).collect();
    let many: Vec<Card> = (0..40).map(|i| card(&format!("{i:02}.md"), None, "h", "", &[&topics[i % 20]], i as u32)).collect();
    let l = layout(&many, &v, &|_| "", day("2026-03-10"), false, &|_| false);
    assert_eq!(l.rows.iter().filter(|r| matches!(r, Row::Topic { .. })).count(), GROUPS);
    let mut seen: Vec<usize> = l.rows.iter().filter_map(|r| if let Row::Card { card, .. } = r { Some(*card) } else { None }).collect();
    seen.sort();
    assert_eq!(seen, (0..40).collect::<Vec<_>>());
    // Exactly eight, and nothing left over: none is called the rest.
    let l = layout(&many[..8], &v, &|_| "", day("2026-03-10"), false, &|_| false);
    assert!(l.rows.iter().filter(|r| matches!(r, Row::Topic { .. })).count() == 8 && !l.rows.contains(&Row::Topic { path: None, cards: 1 }));
}

/// "Only" and "not" are the two sides of one test: every card is on exactly one of them.
#[test]
fn a_filter_and_its_opposite_part_the_cards() {
    let c = cards();
    let page = |p: &str| What::Page { path: p.into(), id: String::new() };
    let whats = [page("t/B.md"), page("t/C.md"), page("d/2026-03-02.md"), page("nowhere.md"), What::Daily, What::Words("EVEN".into()), What::Words("part 3".into()), What::Words("tasks".into()), What::Words("2024 even".into()), What::Words("".into())];
    let kept = |f: &[Filter]| c.iter().enumerate().filter(|(i, c)| keeps(f, c, &format!("part {i} {}", if i % 2 == 0 { "even" } else { "odd" }))).map(|(i, _)| i).collect::<Vec<_>>();
    for w in &whats {
        let (only, not) = (kept(&[Filter { what: w.clone(), not: false }]), kept(&[Filter { what: w.clone(), not: true }]));
        let mut both: Vec<usize> = only.iter().chain(&not).copied().collect();
        both.sort();
        assert_eq!(both, (0..c.len()).collect::<Vec<_>>(), "{w:?}");
    }
    assert_eq!(kept(&[Filter { what: whats[0].clone(), not: false }]), [0, 2, 4, 5]);
    assert_eq!(kept(&[Filter { what: What::Daily, not: true }]), [5]);
    assert_eq!(kept(&[Filter { what: What::Words("tasks".into()), not: false }]), [0, 1]);
    // Several: all of them hold.
    assert_eq!(kept(&[Filter { what: whats[0].clone(), not: false }, Filter { what: whats[1].clone(), not: true }]), [0, 4]);
    let l = layout(&c, &View { filters: vec![Filter { what: What::Daily, not: false }], ..Default::default() }, &|_| "", day("2026-03-10"), false, &|_| false);
    assert_eq!((l.kept, l.all), (5, 6), "those further back are counted");
}

#[test]
fn a_folded_page_keeps_its_row_and_count() {
    let c = [card("folded.md", None, "h", "", &[], 0), card("folded.md", None, "h", "", &[], 1), card("z.md", None, "h", "", &[], 2)];
    assert_eq!(show(&c, &View::default(), false), ["folded 2", "z 1", "- 2"]);
}

#[test]
fn a_renamed_page_is_still_filtered_by() {
    let mut v = View { filters: vec![Filter { what: What::Page { path: "t/B.md".into(), id: "b".into() }, not: true }], ..Default::default() };
    assert!(!v.follow(&[("t/B.md".to_string(), "b".to_string())].into()));
    assert!(v.follow(&[("t/New.md".to_string(), "b".to_string())].into()));
    assert_eq!(v.filters[0].what, What::Page { path: "t/New.md".into(), id: "b".into() });
    assert!(!v.follow(&HashMap::new()), "one this topic doesn't name now");
    let kept: View = serde_json::from_str(&serde_json::to_string(&v).unwrap()).unwrap();
    assert_eq!(kept, v);
}

#[test]
fn a_cards_key_holds_through_a_change_of_what_it_says() {
    let mut c = cards().remove(0);
    let k = key(&c, Some(&"id".to_string()));
    c.source = "d/renamed.md".into();
    (c.route.scope.hash, c.route.scope.of) = (99, 3);
    c.route.lines = (40, 50);
    assert_eq!(key(&c, Some(&"id".to_string())), k);
    c.route.scope.nth = 1;
    assert_ne!(key(&c, Some(&"id".to_string())), k);
}

#[test]
fn long_lists_and_sections_are_cut_with_what_is_hidden_counted() {
    let doc = |s: &str| crate::markdown::parse_file(s, "", None).blocks;
    let list = |n: usize| std::iter::once("- top\n".to_string()).chain((0..n).map(|i| format!("    - child {i}\n        - under {i}\n"))).collect::<String>();
    let mut b = doc(&list(CHILDREN + 1));
    assert!(fold(&mut b, &HashSet::new()).is_empty() && b[0].children.len() == CHILDREN + 1, "one more is shown rather than counted");
    let mut b = doc(&list(10));
    let m = fold(&mut b, &HashSet::new());
    assert_eq!((m.len(), m[0].of, m[0].hidden, b[0].children.len()), (1, Some(b[0].id), 4, CHILDREN));
    let mut b = doc(&list(10));
    assert!(fold(&mut b, &[m[0].key].into()).is_empty() && b[0].children.len() == 10);
    // A long section: not cut right under a heading, and what is cut from the part left out isn't counted.
    let text = format!("## Head\n\n{}### Later\n\n{}\nend\n", (0..BLOCKS - 2).map(|i| format!("line {i}\n\n")).collect::<String>(), list(12));
    let mut b = doc(&text);
    let all = b.len();
    let m = fold(&mut b, &HashSet::new());
    assert_eq!((b.len(), m.len(), m[0].of, m[0].hidden), (BLOCKS - 1, 1, None, all - BLOCKS + 1));
    let mut b = doc(&text);
    let m = fold(&mut b, &[WHOLE].into());
    assert_eq!((b.len(), m.len(), m[0].hidden), (all, 1, 12 - CHILDREN));
}

/// On paper: the page's own words, then each note once with its day, the headings above a section said once.
#[test]
fn a_topic_on_paper() {
    let c = cards();
    let words = |t: &str| Some(vec![Block::new(BlockKind::Text, RichText::plain(t))]);
    let own = Document { blocks: vec![Block::new(BlockKind::Text, RichText::plain("own")), Block::new(BlockKind::Text, RichText::default())], ..Default::default() };
    let d = on_paper(own.clone(), &c, vec![words("a"), words("b"), None, words("d"), words("e"), words("f")], "gone");
    let said: Vec<String> = d.blocks.iter().map(|b| match b.kind { BlockKind::Divider => "--".into(), BlockKind::Heading { .. } => format!("# {}", b.text.text), BlockKind::Quote => format!("> {}", b.text.text), _ => b.text.text.clone() }).collect();
    assert_eq!(said, ["own", "--", "# 2026-03-02", "> Tasks", "a", "b", "gone", "--", "# 2026-02-01", "d", "--", "# 2024-12-31", "e", "--", "# Ref", "f"]);
    assert_eq!(on_paper(own.clone(), &[], vec![], "gone").blocks.len(), 2);
}
