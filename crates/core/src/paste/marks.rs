//! Where a line's words have their emphasis marks and addresses, as `md_inline` reads them: the same rules,
//! giving places instead of text (`crate::lint` changes a mark for another, or puts `<>` round an address).
//! What is in code, an equation, a link, an embed or an HTML tag is passed over whole.
use super::*;

/// `**words**`: `n` of `ch` at `open`, and again at `close` (the first byte of each).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Emphasis { pub open: usize, pub close: usize, pub n: usize, pub ch: u8 }

/// An address among the words (its `<>` not counted).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Address { pub at: std::ops::Range<usize>, pub angle: bool }

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Places { pub emphasis: Vec<Emphasis>, pub addresses: Vec<Address>, /** An HTML tag is among the words. */ pub html: bool }

/// The marks of `s`, a block's words in a Markdown file.
pub(crate) fn marks(s: &str) -> Places { let mut out = Places::default(); scan(s, 0, &mut out); out }

fn scan(s: &str, base: usize, out: &mut Places) {
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        let c = rest.chars().next().unwrap();
        let prev = s[..i].chars().next_back();
        if c == '\\' && let Some(next) = rest[1..].chars().next().filter(char::is_ascii_punctuation) { i += 1 + next.len_utf8(); continue }
        if let Some(url) = angle_address(rest) {
            out.addresses.push(Address { at: base + i + 1..base + i + 1 + url.len(), angle: true });
            i += url.len() + 2;
            continue;
        }
        if let Some(body) = rest.strip_prefix("<u>") && let Some(end) = find_u_close(body).filter(|&e| e > 0) {
            out.html = true;
            scan(&body[..end], base + i + 3, out);
            i += 3 + end + 4;
            continue;
        }
        if c == '<' && let Some(n) = inline_html(rest) { out.html = true; i += n; continue }
        if c == '`' {
            let n = rest.bytes().take_while(|&b| b == b'`').count();
            i += n + find_run(&rest[n..], &rest[..n], b'`').filter(|&e| e > 0).map_or(0, |e| e + n);
            continue;
        }
        if c == '$' && let Some((n, end)) = math_at(prev, rest) { i += n * 2 + end; continue }
        if let Some(body) = rest.strip_prefix("![[") && let Some((inner, _)) = body.split_once("]]") && !inner.contains(['[', ']', '\n']) { i += inner.len() + 5; continue }
        if c == '[' && prev != Some('!') && let Some((_, n)) = footnote_ref(rest) { i += n; continue }
        if c == '[' && let Some((inner, _)) = rest.strip_prefix("[[").and_then(|s| s.split_once("]]")) && !inner.contains(['[', ']', '\n']) { i += inner.len() + 4; continue }
        let at = if c == '!' { 1 } else { 0 };
        if rest[at..].starts_with('[') && let Some(used) = link_at(&rest[at..]).map(|l| l.2).or_else(|| ref_link_at(&rest[at..]).map(|l| l.2)) { i += at + used; continue }
        if c == '\u{3010}' && let Some((_, _, used)) = cjk_link_at(rest) { i += used; continue }
        if (c == 'h' || c == 'w') && !prev.is_some_and(|p| p.is_alphanumeric()) && let Some(n) = bare_url(rest) {
            out.addresses.push(Address { at: base + i..base + i + n, angle: false });
            i += n;
            continue;
        }
        if matches!(c, '*' | '_' | '~') {
            let n = rest.bytes().take_while(|&b| b == c as u8).count();
            let run = &rest[..n];
            if if c == '~' { n == 2 } else { n <= 3 }
                && (c != '_' || is_boundary(prev))
                && let Some(end) = if c == '_' { find_run(&rest[n..], run, c as u8) } else { find_closer(&rest[n..], run, c as u8) }
            {
                let inner = &rest[n..n + end];
                if !inner.starts_with(char::is_whitespace) && !inner.ends_with(char::is_whitespace) && (c != '_' || is_boundary(rest[n + end + n..].chars().next())) {
                    if c != '~' { out.emphasis.push(Emphasis { open: base + i, close: base + i + n + end, n, ch: c as u8 }); }
                    scan(inner, base + i + n, out);
                    i += n + end + n;
                    continue;
                }
            }
            i += n;
            continue;
        }
        i += c.len_utf8();
    }
}

/// The address of an autolink `s` starts with, `<https://…>`: one that would be a link without the `<>` too
/// (any other stays the words it is).
pub(crate) fn angle_address(s: &str) -> Option<&str> {
    let r = s.strip_prefix('<')?;
    let url = &r[..r.find(|c: char| c.is_whitespace() || c == '>' || c == '<').filter(|&k| r[k..].starts_with('>'))?];
    let l = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    ((l.starts_with("https://") || l.starts_with("http://")) && bare_url(url) == Some(url.len()) && link_ok(url)).then_some(url)
}

/// Words that are only `![[…]]`, of a file or a page: shown as a card or a picture when they are a line's, or an
/// item's, own (`markdown::wiki_file_embeds`, `wiki_page_embeds`, `wiki_images`).
pub fn lone_embed(s: &str) -> bool {
    let Some(inner) = s.trim().strip_prefix("![[").and_then(|r| r.strip_suffix("]]")) else { return false };
    let name = inner.split(['#', '|']).next().unwrap_or(inner).trim();
    if name.is_empty() || inner.contains(['[', ']', '\n']) || name.contains('^') { return false }
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    crate::doc_kind::names_file(name) || !inner.contains('#') && (ext.is_empty() || matches!(ext.as_str(), "md" | "excalidraw"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_are_where_the_reader_takes_them() {
        fn em(s: &str) -> Vec<(&str, &str)> { marks(s).emphasis.iter().map(|e| (&s[e.open..e.open + e.n], &s[e.open + e.n..e.close])).collect() }
        assert_eq!(em("a _b_ **c *d* e** ***f*** snake_case_word"), [("_", "b"), ("**", "c *d* e"), ("*", "d"), ("***", "f")]);
        for none in ["`_a_`", "$a_1 b_2$", "[_a_](https://x.y)", "[[_a_]]", "![[_a_]]", "\\_a\\_", "<b title=\"_a_\">", "[_a_][r] _", "https://x.y/_a_"] { assert!(em(none).is_empty(), "{none}"); }
        let urls = |s: &str| marks(s).addresses.iter().map(|a| (s[a.at.clone()].to_string(), a.angle)).collect::<Vec<_>>();
        assert_eq!(urls("see https://x.y/a_b, <https://e.com> and **https://z.zz**"), [("https://x.y/a_b".into(), false), ("https://e.com".into(), true), ("https://z.zz".into(), false)]);
        assert!(urls("`https://x.y` [a](https://x.y) <a href=\"https://x.y\"> [[https://x.y]]").is_empty());
    }

    #[test]
    fn an_autolink_in_a_file_is_a_link() {
        let _f = FileRules::set(true);
        let t = md_inline("see <https://e.com/a> now");
        assert_eq!(t.text, "see https://e.com/a now");
        for words in ["<https://e.com/a b>", "<https://e.com", "<mailto:a@b.c>", "<https://e.com/a_(b)>"] { assert_eq!(md_inline(words).text, words); }
    }
}
