use super::*;

/// `text` linted by one rule alone.
fn by(rule: Rule, text: &str) -> String { let l = lint(text, &Rules::only(&[rule]), Ask::default()); assert_eq!(l.refused, None, "{text}"); l.text }
fn table(rule: Rule, rows: &[(&str, &str)]) {
    for (was, want) in rows {
        assert_eq!(by(rule, was), *want, "{rule:?} of {was:?}");
        assert_eq!(by(rule, want), *want, "{rule:?} twice of {was:?}");
        // The same with Windows' line breaks.
        assert_eq!(by(rule, &was.replace('\n', "\r\n")), want.replace('\n', "\r\n"), "{rule:?} of {was:?} (CRLF)");
    }
}
fn stays(rule: Rule, all: &[&str]) { table(rule, &all.iter().map(|t| (*t, *t)).collect::<Vec<_>>()); }

#[test]
fn headings_have_blank_lines_round_them() {
    table(Rule::HeadingBlankLines, &[
        ("# A\nwords\n## B\n- x\n### C\n", "# A\n\nwords\n\n## B\n\n- x\n\n### C\n"),
        ("# A\n## B\n", "# A\n\n## B\n"),
        ("- x\n# A\n> q\n", "- x\n\n# A\n\n> q\n"),
        ("words\n# A %% a note %%\nmore\n", "words\n\n# A %% a note %%\n\nmore\n"),
    ]);
    stays(Rule::HeadingBlankLines, &["# A\n\nwords\n", "```\n# not one\nx\n```\n", "<div>\n# in html\n</div>\n", "%%\nx\n# hidden\ny\n%%\n", "#tag words\nmore\n", "- # in an item\n  words\n", "> # in a quote\n> words\n", "---\na: 1\n---\n# A\n",
        "# A\n^an-id\n", "$$\nx\n# y\n$$\n", "words $$\n# y\n$$\n", "Title\n===\nwords\n"]);
    let only_over = Rules { under_headings: false, ..Rules::only(&[Rule::HeadingBlankLines]) };
    assert_eq!(lint("a\n# A\nwords\n", &only_over, Ask::default()).text, "a\n\n# A\nwords\n");
}

#[test]
fn blocks_have_blank_lines_round_them() {
    table(Rule::EmptyLineAroundCodeFences, &[("a\n```sh\nx\n\n\ny\n```\nb\n", "a\n\n```sh\nx\n\n\ny\n```\n\nb\n"), ("# A\n~~~\nx\n~~~\n", "# A\n\n~~~\nx\n~~~\n")]);
    stays(Rule::EmptyLineAroundCodeFences, &["- a\n  ```\n  x\n  ```\n- b\n", "```\nx", "```\nx\n```\n^id\n"]);
    table(Rule::EmptyLineAroundTables, &[("a\n| a | b |\n|---|---|\n| 1 | 2 |\n# H\n", "a\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n# H\n")]);
    // (Obsidian takes the line under a table for a row of it)
    stays(Rule::EmptyLineAroundTables, &["| a |\n|---|\n| 1 |\nwords\n"]);
    table(Rule::EmptyLineAroundBlockquotes, &[("a\n> q\n> r\n- x\n", "a\n\n> q\n> r\n\n- x\n"), ("# A\n> [!note] T\n> b\n```\nx\n```\n", "# A\n\n> [!note] T\n> b\n\n```\nx\n```\n")]);
    // (the line under a quote's words is the quote's)
    stays(Rule::EmptyLineAroundBlockquotes, &["> q\nstill the quote's\n", "> a\n> > b\n> c\n"]);
    table(Rule::EmptyLineAroundHorizontalRules, &[("a\n***\nb\n", "a\n\n***\n\nb\n"), ("# A\n---\nb\n", "# A\n\n---\n\nb\n"),
        // Words over `---` are a heading in Obsidian: never set apart from it.
        ("Title\n---\nb\n", "Title\n---\n\nb\n")]);
    stays(Rule::EmptyLineAroundHorizontalRules, &["Title\n---\n", "- a\n---\n", "---\na: 1\n---\nwords\n"]);
}

#[test]
fn blank_lines_in_a_row_are_one() {
    table(Rule::ConsecutiveBlankLines, &[("a\n\n\n\nb\n", "a\n\nb\n"), ("a\n \n\t\n\nb\n", "a\n \nb\n"), ("- a\n\n\n- b\n", "- a\n\n- b\n"), ("a\nb\n\n\nc\nd\n", "a\nb\n\nc\nd\n"), ("a\n\n\n", "a\n\n")]);
    // (a Templater command is a program: its lines are)
    stays(Rule::ConsecutiveBlankLines, &["<%\nx\n\n\ny\n%>\n", "a <% tp.x\n\n\n %> b <%* y\n\n\n\nz %>\n", "- <%\n\n\n  x %>\n"]);
    table(Rule::ConsecutiveBlankLines, &[("<% x %>\n\n\n<% y\n\n\n%>\n\n\nb\n", "<% x %>\n\n<% y\n\n\n%>\n\nb\n"), ("<% never closed\n\n\nb\n", "<% never closed\n\nb\n")]);
    // (the blank lines under front matter are its own to the reader)
    stays(Rule::ConsecutiveBlankLines, &["---\na: 1\n---\n\n\n\nb\n", "```\na\n\n\nb\n```\n", "%%\na\n\n\nb\n%%\n", "<!--\na\n\n\nb\n-->\n", "$$\na\n\n\nb\n$$\n", "<details>\n\na\n</details>\n", "a\n&nbsp;\n&nbsp;\nb\n", "a\n\n\n^id\n", "- a\n\n  ```\n  x\n\n\n  y\n  ```\n"]);
}

#[test]
fn list_marks_follow_the_note() {
    table(Rule::UnorderedListStyle, &[
        ("* a\n* b\n", "* a\n* b\n"),
        ("- a\n- b\n\nwords\n\n* c\n\t+ d\n", "- a\n- b\n\nwords\n\n- c\n\t- d\n"),
        ("* a\n* b\n\nwords\n\n- c\n", "* a\n* b\n\nwords\n\n* c\n"),
        ("* a\n\nwords\n\n+ b\n", "- a\n\nwords\n\n- b\n".replace("- a", "* a").replace("- b", "* b").as_str()),
        ("* a\n\nwords\n\n- b\n", "- a\n\nwords\n\n- b\n"),
        ("- a\n- b\n\n> * [ ] c\n>     * [x] d\n", "- a\n- b\n\n> - [ ] c\n>     - [x] d\n"),
        ("- a\n- b\n- c\n* ---\n", "- a\n- b\n- c\n* ---\n"),
    ].map(|(a, b)| (a.to_string(), b.to_string())).iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>());
    // Two lists that only their marks and a blank line tell apart; a mark alone under words, a heading's line; not a list at all.
    stays(Rule::UnorderedListStyle, &["* a\n\n- b\n- c\n", "- a\n- b\n\nwords\n*\n", "- a\n- b\n\n```\n* x\n```\n", "- a\n- b\n\n%%\n* x\n%%\n", "- a\n- b\n\n**x** y\n"]);
    table(Rule::OrderedListStyle, &[("1. a\n2. b\n\nwords\n\n1) c\n2) d\n\nwords\n\n1. e\n", "1. a\n2. b\n\nwords\n\n1. c\n2. d\n\nwords\n\n1. e\n"), ("1. a\n2. b\n5. c\n9. d\n", "1. a\n2. b\n3. c\n4. d\n"), ("1. a\n1. b\n1. c\n", "1. a\n1. b\n1. c\n"),
        ("3. a\n5. b\n", "3. a\n4. b\n"), ("9. a\n11. b\n", "9. a\n10. b\n")]);
    // (a digit more moves the words, and what is under them would not be)
    stays(Rule::OrderedListStyle, &["9. a\n9. b\n   - under\n10. c\n", "1. a\n\nwords\n\n1. b\n", "1) a\n\n1. b\n", "1. a\n1) b\n"]);
    // Part of a list is written as the rest of it is.
    let rules = Rules::only(&[Rule::UnorderedListStyle]);
    let long = "- a\n- b\n- c\n\nwords\n\n* d\n* e\n+ f\n";
    assert_eq!(lint(long, &rules, Ask { lines: Some(&[(9, 9)]), ..Default::default() }).text, "- a\n- b\n- c\n\nwords\n\n* d\n* e\n* f\n");
    assert_eq!(lint(long, &rules, Ask { lines: Some(&[(7, 9)]), ..Default::default() }).text, "- a\n- b\n- c\n\nwords\n\n- d\n- e\n- f\n");
}

#[test]
fn emphasis_follows_the_note() {
    table(Rule::EmphasisStyle, &[("*a* *b* _c_ d\n", "*a* *b* *c* d\n"), ("_a_ _b_ *c*\n", "_a_ _b_ _c_\n"), ("_a_ *b*\n", "*a* *b*\n"), ("*x* *y* *z* *w*\n\n## _In_ a heading\n\n> [!note] _T_\n> - _c_\n", "*x* *y* *z* *w*\n\n## *In* a heading\n\n> [!note] *T*\n> - *c*\n"),
        ("*x* *y* _[[A page]]_ _z_\n", "*x* *y* *[[A page]]* *z*\n"), ("*x* *y*\n\n| _a_ | b |\n|---|---|\n| 1 | _c_ |\n", "*x* *y*\n\n| *a* | b |\n|---|---|\n| 1 | *c* |\n")]);
    // What isn't emphasis, what it can't be said in, and what is not words.
    let many = "*x* *y* *z*\n\n";
    for t in ["snake_case_word", "`_a_`", "$_a_$ and $b_1 c_2$", "[_a_](https://e.com/_b_)", "https://e.com/_a_/b", "#my/_tag_ x", "x ^my-_id_", "%% _a_ %%", "<!-- _a_ -->", "<b title=\"_a_\">x</b>", "_a *b* c_", "    _code_", "[[_a_]]", "![[_a_.png]]", "[r]: https://e.com/_a_", "<% tp._a_ %>", "\\_a\\_"] {
        let t = format!("{many}{t}\n");
        assert_eq!(by(Rule::EmphasisStyle, &t), t);
    }
    // `_` inside a word is no mark.
    stays(Rule::EmphasisStyle, &["_x_ _y_ _z_ a*b*c\n"]);
    table(Rule::StrongStyle, &[("**a** __b__ x\n", "**a** **b** x\n"), ("__a__ __b__ **c**\n", "__a__ __b__ __c__\n")]);
    let is = Rules { emphasis: Style::Is('_'), strong: Style::Is('*'), ..Rules::only(&[Rule::EmphasisStyle, Rule::StrongStyle]) };
    assert_eq!(lint("*a* *b* __c__ ***d***\n", &is, Ask::default()).text, "_a_ _b_ **c** ***d***\n");
}

#[test]
fn bare_addresses_get_brackets() {
    table(Rule::NoBareUrls, &[("See https://e.com/a_b, and (http://e.com).\n", "See <https://e.com/a_b>, and (<http://e.com>).\n"), ("https://e.com\n", "<https://e.com>\n"), ("- [ ] https://e.com/?a=1&b=2#c\n", "- [ ] <https://e.com/?a=1&b=2#c>\n"), ("**https://e.com**\n", "**<https://e.com>**\n"),
        ("| a |\n|---|\n| https://e.com |\n", "| a |\n|---|\n| <https://e.com> |\n")]);
    stays(Rule::NoBareUrls, &["<https://e.com>\n", "[a](https://e.com) `https://e.com` \"https://e.com\"\n", "[r]: https://e.com\n", "<a href=\"https://e.com\">x</a> https://e.com\n", "```\nhttps://e.com\n```\n", "---\nurl: https://e.com\n---\n\nx\n", "%% https://e.com %%\n", "www.e.com\n",
        "https://e.com/a_(b)\n", "https://e.com/里\n", "[[https://e.com]]\n", "![](https://e.com/a.png)\n", "$https://e.com$\n", "[https://e.com](https://e.com)\n"]);
}

#[test]
fn spaces_at_line_ends_go() {
    table(Rule::TrailingSpaces, &[("a \nb  \nc\t\n", "a\nb\nc\n"), ("- a  \n- [ ] b \n", "- a\n- [ ] b\n"), ("# A \n\n> q  \n> \n> r\n", "# A\n\n> q\n>\n> r\n"), ("a\n  \nb\n", "a\n\nb\n"), ("| a | \n|---|\n| 1 | \n", "| a |\n|---|\n| 1 |\n")]);
    stays(Rule::TrailingSpaces, &["- \n- a\n", "- [ ] \n", "1. \n", "# \n", "```\na  \n```\n", "a\\ \nb\n", "<div>  \nx\n</div>\n", "%% a \nb %%\n"]);
    let kept = Rules { two_spaces: true, ..Rules::only(&[Rule::TrailingSpaces]) };
    assert_eq!(lint("a  \nb    \nc \nd  \n\ne\n", &kept, Ask::default()).text, "a  \nb  \nc\nd\n\ne\n");
}

#[test]
fn a_note_ends_with_one_line_break() {
    table(Rule::LineBreakAtDocumentEnd, &[("a\n\n\n", "a\n"), ("a\n\n  \n", "a\n")]);
    assert_eq!(by(Rule::LineBreakAtDocumentEnd, "a"), "a\n");
    assert_eq!(by(Rule::LineBreakAtDocumentEnd, "a\r\nb"), "a\r\nb\r\n");
    for t in ["", "\n", " \n\n", "---\na: 1\n---\n", "```\nx"] { assert_eq!(by(Rule::LineBreakAtDocumentEnd, t).trim_end(), t.trim_end()); }
}

#[test]
fn a_new_note_gets_its_name() {
    let named = |t: &str| lint(t, &Rules::only(&[Rule::FileNameHeading]), Ask { title: Some("2026-01-05"), ..Default::default() }).text;
    assert_eq!(named("words\n"), "# 2026-01-05\n\nwords\n");
    assert_eq!(named("---\na: 1\n---\n\n## [[Alpha]]\n\nx\n"), "---\na: 1\n---\n\n# 2026-01-05\n\n## [[Alpha]]\n\nx\n");
    assert_eq!(named("\u{feff}words\r\n"), "\u{feff}# 2026-01-05\r\n\r\nwords\r\n");
    for t in ["", "\n\n", "# One\n\nwords\n", "words\n\n# Later\n", "Title\n===\n", "---\na: 1\n---\n"] { assert_eq!(named(t), t); }
    let odd = lint("x\n", &Rules::only(&[Rule::FileNameHeading]), Ask { title: Some("a_b *c* #"), ..Default::default() });
    assert_eq!(crate::markdown::parse_file(&odd.text, "", None).blocks[0].text.text, "a_b *c* #");
    // Never without being asked for a name.
    assert_eq!(lint("words\n", &Rules::default(), Ask::default()).text, "words\n");
}

#[test]
fn heading_levels_are_reported_and_fixed_apart() {
    let t = "## A\n\n#### [[B]]\n\nx\n\n##### C\n\n### D\n\n## E\n\n```\n###### no\n```\n";
    let l = lint(t, &Rules::default(), Ask::default());
    assert_eq!((l.text.as_str(), l.jumps.iter().map(|j| (j.line, j.level, j.to)).collect::<Vec<_>>()), (t, vec![(3, 4, 3), (7, 5, 4)]));
    let f = fix_levels(t);
    assert_eq!(f.text, "## A\n\n### [[B]]\n\nx\n\n#### C\n\n### D\n\n## E\n\n```\n###### no\n```\n");
    assert!(fix_levels(&f.text).changes.is_empty() && lint(&f.text, &Rules::default(), Ask::default()).jumps.is_empty());
}

#[test]
fn an_empty_note_stays_empty() {
    for t in ["", "\u{feff}", "\n", "---\na: 1\n---\n"] { let l = lint(t, &Rules::default(), Ask { title: Some("Alpha"), ..Default::default() }); assert!(l.text == t && l.changes.is_empty()); }
}

#[test]
fn a_notes_own_word_on_rules() {
    let off = "---\ndisabled rules:\n  - trailing-spaces\n---\na \n\n\n\nb\n";
    assert_eq!(lint(off, &Rules::default(), Ask::default()).text, "---\ndisabled rules:\n  - trailing-spaces\n---\na \n\nb\n");
    let all = "---\ndisabled rules: [all]\n---\na \n\n\n\nb\n";
    assert_eq!(lint(all, &Rules::default(), Ask::default()).text, all);
    let part = "a \n<!-- linter-disable -->\nb \n\n\n<!-- linter-enable -->\nc \n";
    assert_eq!(lint(part, &Rules::default(), Ask::default()).text, "a\n<!-- linter-disable -->\nb \n\n\n<!-- linter-enable -->\nc\n");
}

#[test]
fn the_linters_settings_are_read() {
    let r = Rules::read(r#"{"ruleConfigs":{"trailing-spaces":{"enabled":true,"two-space-line-break":true},"unordered-list-style":{"enabled":true,"list-style":"*"},"emphasis-style":{"enabled":true,"style":"consistent"},"strong-style":{"enabled":false},"yaml-title":{"enabled":true},"made-up":{"enabled":true}},"lintOnSave":true}"#).unwrap();
    assert_eq!((r.on(), r.two_spaces, r.bullet, r.emphasis), (vec![Rule::UnorderedListStyle, Rule::EmphasisStyle, Rule::TrailingSpaces], true, Style::Is('*'), Style::Own('*')));
    let old = Rules::read(r#"{"ruleConfigs":{"Trailing spaces":{"Enabled":true,"Two Space Linebreak":true},"Ordered List Style":{"Enabled":true,"Number Style":"lazy","Ordered List Indicator End Style":")"}}}"#).unwrap();
    assert_eq!((old.on(), old.two_spaces, old.numbers), (vec![Rule::OrderedListStyle, Rule::TrailingSpaces], true, Numbers::Alike));
    for t in ["", "[]", "{", "{\"ruleConfigs\": 3}", "{\"x\":1}"] { assert_eq!(Rules::read(t), None, "{t}"); }
    assert_eq!(Rules::read(r#"{"ruleConfigs":{"trailing-spaces":7}}"#).unwrap().on(), vec![]);
    for r in Rule::ALL { assert!(Rule::named(r.id()) == Some(r) && serde_json::to_value(r).unwrap() == r.id()); }
}

#[test]
fn only_the_lines_asked_for_change() {
    let t = "# A\nfirst \n\n\n\n* x \n* y \n## B\nlast ";
    let at = |lines: &[(u32, u32)], closed| lint(t, &Rules::default(), Ask { lines: Some(lines), closed, ..Default::default() }).text;
    assert_eq!(at(&[(2, 2)], false), "# A\n\nfirst\n\n* x \n* y \n## B\nlast ");
    assert_eq!(at(&[(7, 7)], false), "# A\nfirst \n\n\n\n* x \n* y\n\n## B\nlast ");
    assert_eq!(at(&[(9, 9)], false), "# A\nfirst \n\n\n\n* x \n* y \n## B\n\nlast\n");
    assert_eq!(at(&[], false), t);
    // One section in a card: nothing past its own lines, the blank ones too.
    assert_eq!(at(&[(2, 7)], true), "# A\n\nfirst\n\n* x\n* y\n## B\nlast ");
    assert_eq!(at(&[(2, 2)], true), "# A\n\nfirst\n\n\n\n* x \n* y \n## B\nlast ");
}

#[test]
fn a_diff_says_what_changed() {
    let t = "a \nb\nc\nd\ne\nf\n\n\n\ng\nh\ni";
    let l = lint(t, &Rules::default(), Ask::default());
    assert_eq!(unified(t, &l.changes, 1), "@@ -1,2 +1,2 @@\n-a \n+a\n b\n@@ -7,6 +7,4 @@\n \n-\n-\n g\n h\n-i\n\\ No newline at end of file\n+i\n");
    assert_eq!(l.changes.iter().map(|c| (c.line, c.rules.clone())).collect::<Vec<_>>(), [(1, vec![Rule::TrailingSpaces]), (8, vec![Rule::ConsecutiveBlankLines]), (12, vec![Rule::LineBreakAtDocumentEnd])]);
    let n = "x\n";
    assert_eq!(unified(n, &lint(n, &Rules::default(), Ask { title: Some("N"), ..Default::default() }).changes, 3), "@@ -1,1 +1,3 @@\n+# N\n+\n x\n");
}

/// The page in the editor after a lint: the blocks it had, but for the empty lines gone and the heading come.
#[test]
fn the_editors_blocks_follow() {
    let was = "a\nb\n\n\n\nc\nd\n";
    let l = lint(was, &Rules::default(), Ask { title: Some("N"), ..Default::default() });
    let mut now = crate::markdown::parse_file(was, "", None).blocks;
    now.push(Block::text(""));
    let next = follow(&now, was, &l.text).unwrap();
    let texts = |b: &[Block]| b.iter().map(|b| b.text.text.clone()).collect::<Vec<_>>();
    assert_eq!((texts(&now), texts(&next)), (vec!["a", "b", "", "", "", "c", "d", ""].into_iter().map(String::from).collect(), vec!["N", "a", "b", "", "c", "d", ""].into_iter().map(String::from).collect()));
    for b in &next[1..] { assert!(now.iter().any(|n| n.id == b.id)); }
    assert!(follow(&now, was, "a\n").is_none());
}

struct Rng(u64);
impl Rng {
    fn next(&mut self, n: usize) -> usize { self.0 = self.0.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f); let x = self.0 ^ (self.0 >> 33); (x >> 16) as usize % n.max(1) }
    fn one<'a>(&mut self, of: &[&'a str]) -> &'a str { of[self.next(of.len())] }
}

const WORDS: &[&str] = &["words", "more words", "[[Alpha]]", "[[Beta Plan|the plan]]", "![[Plan.docx]]", "![[pic.png|300]]", "*a*", "_b_", "**c**", "__d__", "***e***", "___f___", "_a *b* c_", "`_x_`", "$a_1 b_2$", "$5 and $6", "https://e.com/a_b", "https://e.com/x_(y)", "<https://e.com>", "[t](https://e.com/_z_)",
    "[p](../topics/Alpha.md)", "#tag/_x_", "snake_case_word", "%% _n_ %%", "%%", "5%%", "<!-- c -->", "<!--", "-->", "$$", "<b>", "</b>", "<u>x</u>", "\\*", "\\", "|", "^id-1", "[^1]", "[^1]: note", "==h==", "~~s~~", "中文", "*中*文", "_中_", "\"https://e.com\"", "(https://e.com)", "key:: v", "[r]", "<% tp.x_y_ %>", "&nbsp;"];

fn random_note(r: &mut Rng) -> String {
    let mut out = String::new();
    if r.next(5) == 0 { out += "---\ntags: [a_b_]\nrelated: \"[[Beta Plan]]\"\n---\n"; }
    let words = |r: &mut Rng| { let n = 1 + r.next(4); (0..n).map(|_| r.one(WORDS)).collect::<Vec<_>>().join(r.one(&[" ", " ", " ", "", "  "])) };
    for _ in 0..1 + r.next(14) {
        let indent = r.one(&["", "", "", "", "\t", "  ", "    ", "> ", "> ", "  > ", "      "]).to_string();
        let end = r.one(&["", "", "", " ", "  ", "\t", "   "]);
        let line = match r.next(22) {
            0..=2 => format!("{} {}", "#".repeat(1 + r.next(6)), words(r)),
            3..=6 => format!("{} {}", r.one(&["-", "*", "+", "-", "*"]), words(r)),
            7..=8 => format!("{}{} {}", 1 + r.next(12), r.one(&[".", ")"]), words(r)),
            9 => format!("{} {} {}", r.one(&["-", "*"]), r.one(&["[ ]", "[x]", "[/]", "[X]"]), words(r)),
            10 => r.one(&["---", "***", "___", "- - -", "===", "* * *", "-----"]).into(),
            11 => format!("```{}\n{}\n\n\n* x \n```", r.one(&["", "sh", "js title=\"x\""]), words(r)),
            12 => format!("| {} | b |\n|---|:-:|\n| {} | _c_ | ", words(r), words(r)),
            13 => format!("> [!note]{} {}\n> {}", r.one(&["", "+", "-"]), words(r), words(r)),
            14 => r.one(&["- ", "*", "1.", "- [ ] ", "#", ">", "```", "~~~", "$$", "%%", "[r]: https://e.com/_q_", "<div>", "</div>", "<details>", "^list-id", "&nbsp;", "<%*", "_x_ %>"]).into(),
            _ => words(r),
        };
        out += &line.split('\n').map(|l| format!("{indent}{l}")).collect::<Vec<_>>().join("\n");
        out += end;
        for _ in 0..r.one(&["1", "1", "1", "2", "2", "3", "5"]).parse::<usize>().unwrap() { out += "\n"; if r.next(9) == 0 { out += r.one(&[" ", "\t"]); } }
    }
    if r.next(3) == 0 { out = out.trim_end_matches('\n').into(); }
    if r.next(6) == 0 { out = out.replace('\n', "\r\n"); }
    out
}

/// Every property a lint must have, of `text` linted in `lines`.
fn holds(text: &str, rules: &Rules, lines: Option<&[(u32, u32)]>, closed: bool, title: Option<&str>, what: &str) -> bool {
    let ask = Ask { lines, closed, title };
    let l = lint(text, rules, ask);
    if l.refused.is_some() { assert!(l.text == text && l.changes.is_empty()); return false }
    let say = || format!("{what}\n--- was\n{text}\n--- now\n{}\n--- lines {lines:?} {closed}", l.text);
    // The changes are what makes the one of the other.
    let split = |t: &str| t.trim_start_matches('\u{feff}').split_inclusive('\n').map(|l| l.trim_end_matches('\n').trim_end_matches('\r').to_string()).collect::<Vec<_>>();
    let was = split(text);
    let mut made = vec![];
    let mut at = 0;
    for c in &l.changes {
        let i = c.line as usize - 1;
        made.extend_from_slice(&was[at..i]);
        assert_eq!(c.old, was[i..i + c.old.len()], "{}", say());
        // Only lines asked for, and blank ones by them.
        if let Some(lines) = lines {
            let near = |k: usize| lines.iter().any(|&(a, b)| k + 1 >= a as usize && k < b as usize);
            for (n, o) in c.old.iter().enumerate() { assert!(near(i + n) || !closed && o.trim().is_empty(), "line {} changed: {}", i + n + 1, say()); }
            if closed && c.old.is_empty() && !c.rules.contains(&Rule::FileNameHeading) { assert!(near(i), "{}", say()); }
        }
        made.extend(c.new.iter().cloned());
        at = i + c.old.len();
    }
    made.extend_from_slice(&was[at..]);
    assert_eq!(made, split(&l.text), "{}", say());
    // Twice is once. (Which lines are asked for moves with them: the whole note, and lines that kept their number.)
    if lines.is_none() || l.changes.iter().all(|c| c.old.len() == c.new.len()) { let again = lint(&l.text, rules, ask); assert!(again.text == l.text, "twice:\n{}\n--- twice\n{}", say(), again.text); }
    // The routes, read again from the files (the numbers of lines, and empty ones among what a scope holds, aside).
    let routes = |t: &str| crate::sections::read(t).into_iter().map(|r| (r.target, r.anchor, r.alias, r.path, r.role, r.scope.part, r.scope.text, r.scope.nth, r.scope.of, if title.is_some() { vec![] } else { r.scope.crumbs })).collect::<Vec<_>>();
    assert_eq!(routes(text), routes(&l.text), "{}", say());
    // Never a character of the words, but the marks: what is left with marks, spaces and numbers taken out is the same.
    let bare = |t: &str| t.chars().filter(|c| !c.is_whitespace() && !c.is_ascii_digit() && !"*_-+<>.)".contains(*c)).collect::<String>();
    if title.is_none() { assert_eq!(bare(text), bare(&l.text), "{}", say()); }
    if text.trim().is_empty() { assert!(l.text == text); }
    let blocks = crate::markdown::parse_file(text, "", None).blocks;
    assert!(follow(&blocks, text, &l.text).is_some(), "{}", say());
    let f = fix_levels(&l.text);
    if f.refused.is_none() { assert!(fix_levels(&f.text).changes.is_empty(), "{}", say()); }
    true
}

#[test]
fn random_notes_say_the_same() {
    let seeds: u64 = std::env::var("FDL_FUZZ_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(400);
    let (mut tried, mut refused) = (0, 0);
    for seed in 0..seeds {
        let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let text = random_note(&mut r);
        let n = text.lines().count().max(1);
        let rules = match r.next(4) {
            0 => Rules::only(&[Rule::ALL[r.next(Rule::ALL.len())]]),
            1 => Rules { bullet: Style::Is(['-', '*', '+'][r.next(3)]), end: Style::Is(['.', ')'][r.next(2)]), numbers: [Numbers::Counting, Numbers::Alike, Numbers::AsWritten][r.next(3)], emphasis: Style::Is(['*', '_'][r.next(2)]), strong: Style::Is(['*', '_'][r.next(2)]), two_spaces: r.next(2) == 0, under_headings: r.next(2) == 0, ..Default::default() },
            _ => Rules::default(),
        };
        let a = r.next(n) as u32 + 1;
        let some = [(a, a + r.next(4) as u32), (r.next(n) as u32 + 1, 0)].map(|(a, b)| (a, b.max(a)));
        for (lines, closed) in [(None, false), (Some(&some[..]), false), (Some(&some[..1]), true)] {
            tried += 1;
            let title = (r.next(4) == 0).then_some("A name");
            if std::env::var_os("FDL_FUZZ_TRACE").is_some() && std::panic::catch_unwind(|| holds(&text, &rules, lines, closed, title, &format!("seed {seed} {rules:?}"))).is_err() { continue }
            if !holds(&text, &rules, lines, closed, title, &format!("seed {seed}")) { refused += 1; if std::env::var_os("FDL_FUZZ_TRACE").is_some() { eprintln!("refused, seed {seed}: {lines:?}\n{text}\n----"); } }
        }
    }
    eprintln!("{tried} lints, {refused} refused");
    assert!(refused * 50 < tried, "{refused} of {tried} refused");
}

/// Every note of the fixture vaults, whole and a line at a time.
#[test]
fn the_fixture_vaults_say_the_same() {
    fn notes(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) { for e in std::fs::read_dir(d).unwrap().flatten() { let p = e.path(); if p.is_dir() { notes(&p, out) } else if p.extension().is_some_and(|x| x == "md") { out.push(p) } } }
    let mut all = vec![];
    for d in ["vault-routing", "compat/obsidian/vault"] { notes(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(d), &mut all); }
    assert!(all.len() > 20);
    for p in all {
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(holds(&text, &Rules::default(), None, false, None, &p.display().to_string()), "{} refused", p.display());
        for i in 1..=text.lines().count() as u32 { for closed in [false, true] { assert!(holds(&text, &Rules::default(), Some(&[(i, i)]), closed, None, &p.display().to_string()), "{}:{i} refused", p.display()); } }
    }
}

/// A million characters linted, printed with `--nocapture`.
#[test]
fn a_long_note_is_linted_soon() {
    let part = "## Week\nSome words with a [[Link]] and **more** of them, _on_ a line of their own. \n- an item\n- [ ] a task\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n";
    let long = part.repeat(1_000_000 / part.len());
    let t = web_time::Instant::now();
    let l = lint(&long, &Rules::default(), Ask { lines: Some(&[(2, 2)]), ..Default::default() });
    let one = t.elapsed();
    assert!(l.changes.len() == 1, "{:?}", l.changes);
    let t = web_time::Instant::now();
    assert!(lint(&long, &Rules::default(), Ask::default()).refused.is_none());
    eprintln!("a million characters linted: one line {one:?}, all of it {:?}", t.elapsed());
}
