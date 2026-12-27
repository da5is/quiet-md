//! 设置 › 更新日志: every version's notes, newest first, and 回滚 to the version before this one
//! (one, the user's call of 2026-12-16; it offered the two before). The notes are compiled in (`assets/releases/<version>.md`, the 中文 and English halves of
//! the release's `dist/notes-<version>.md` with its date), so the page reads offline; a Chinese
//! interface reads the Chinese half, every other the English one.
//!
//! 回滚 stands first, a group of one row. The look of the list follows a changelog's quiet form (shadcn's, Linear's): a version and its date as a
//! small heading, a muted outline badge on the current one, the points as a list. The newest
//! stands open (its notes are long: the rollback row stays in sight above it), the rest fold
//! to one line each and open on a click. Only the newest `PAGE_SIZE` versions show at first;
//! 「更早的版本」 loads the next page of `PAGE_SIZE` below them.

use std::collections::{HashMap, HashSet};

use gpui::*;

use crate::design::color;
use crate::l10n::tr;
use crate::design::{Badge, Button, ButtonSize, Card, Pointer, Separator};
use crate::theme;
use gpui::prelude::FluentBuilder;
use std::rc::Rc;

pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Versions shown initially and added per click on 「更早的版本」.
const PAGE_SIZE: usize = 5;

/// One release: its version, date (yyyy-mm-dd, may be empty), the library layout it writes
/// (`library_paths::FORMAT` at its tag; 0 when not given) and notes in the reader's language.
pub struct Release { pub version: &'static str, pub date: &'static str, pub format: u32, pub intro: Vec<&'static str>, pub items: Vec<Item>, pub outro: Vec<&'static str> }

/// A point, the points under it, and the one line the update card shows for it (`card`, written
/// under the point as `<!-- card: … -->`: hidden on the page and on GitHub).
pub struct Item { pub text: &'static str, pub sub: Vec<&'static str>, pub card: Option<&'static str> }

/// `assets/releases/<version>.md`: front matter (`version`, `date`, `format`), then `## 中文` and `## English`.
/// Read line by line, so a checkout with CRLF endings reads the same.
fn parse(text: &'static str, zh: bool) -> Option<Release> {
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" { return None }
    let front: Vec<&str> = lines.by_ref().take_while(|l| l.trim_end() != "---").collect();
    let field = |k: &str| front.iter().find_map(|l| l.strip_prefix(k).and_then(|v| v.strip_prefix(':')).map(str::trim)).unwrap_or("");
    let version = field("version");
    if version.is_empty() { return None }
    let rest: Vec<&str> = lines.collect();
    let half = |head: &str| rest.iter().position(|l| l.trim_end() == head).map(|i| rest[i + 1..].iter().take_while(|l| !l.starts_with("## ")).copied().collect::<Vec<_>>());
    let section = if zh { half("## 中文").or_else(|| half("## English")) } else { half("## English").or_else(|| half("## 中文")) }?;
    let (mut intro, mut items, mut outro) = (vec![], Vec::<Item>::new(), vec![]);
    for line in section {
        if let Some(c) = card_line(line) { if let Some(i) = items.last_mut() { i.card = Some(c) } }
        else if let Some(t) = line.strip_prefix("- ") { items.push(Item { text: t.trim(), sub: vec![], card: None }) }
        else if let Some(t) = line.trim_start().strip_prefix("- ").filter(|_| line.starts_with(' ')) {
            match items.last_mut() { Some(i) => i.sub.push(t.trim()), None => items.push(Item { text: t.trim(), sub: vec![], card: None }) }
        }
        else if !line.trim().is_empty() {
            if items.is_empty() { intro.push(line.trim()) } else { outro.push(line.trim()) }
        }
    }
    Some(Release { version, date: field("date"), format: field("format").parse().unwrap_or(0), intro, items, outro })
}

/// `<!-- card: … -->`: a point's line on the update card.
fn card_line(line: &'static str) -> Option<&'static str> {
    line.trim().strip_prefix("<!--")?.strip_suffix("-->")?.trim().strip_prefix("card:").map(str::trim).filter(|c| !c.is_empty())
}

/// Every release up to this one, newest first: read once per language (the page drew every frame
/// it scrolled, and read all the notes again each time). On the web `releases/` arrives in the late
/// asset bundle, so an empty read is not cached.
pub fn all() -> &'static [Release] {
    static READ: [std::sync::OnceLock<Vec<Release>>; 2] = [std::sync::OnceLock::new(), std::sync::OnceLock::new()];
    let zh = matches!(crate::l10n::lang(), crate::l10n::Lang::Zh | crate::l10n::Lang::ZhTw);
    let slot = &READ[zh as usize];
    if let Some(cached) = slot.get() { return cached }
    let mut out: Vec<Release> = crate::assets::all()
        .filter(|(p, _)| p.starts_with("releases/") && p.ends_with(".md"))
        .filter_map(|(_, b)| std::str::from_utf8(b).ok().and_then(|t| parse(t, zh)))
        .filter(|r| !crate::update::newer(r.version, VERSION))
        .collect();
    if out.is_empty() { return &[] }
    out.sort_by(|a, b| if crate::update::newer(a.version, b.version) { std::cmp::Ordering::Less } else if crate::update::newer(b.version, a.version) { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Equal });
    let _ = slot.set(out);
    slot.get().map(Vec::as_slice).unwrap_or(&[])
}

/// This version's notes, if they are there.
pub fn current() -> Option<&'static Release> { all().iter().find(|r| r.version == VERSION) }

/// The one version 回滚 offers: the newest older than `running` (`releases` newest first), none
/// when there is none. Never another: going back is to the version before, not any.
pub(crate) fn previous<'a>(releases: &'a [Release], running: &str) -> Option<&'a Release> { releases.iter().find(|r| crate::update::newer(running, r.version)) }

/// Why `version` can't be gone back to, if it can't. A release opens a library only of its own
/// layout (`format` in its notes, `library_paths::FORMAT` at its tag) or an older one: one in a newer
/// layout it would misread (an empty library, pins lost) or write over. A release whose layout
/// isn't known isn't offered either.
pub fn blocked(format: u32, library: u32) -> Option<&'static str> {
    if format == 0 { Some(tr("无法确认这个版本能否打开当前文档库", "Can't tell whether this version can open your library")) }
    else if format < library { Some(tr("这个版本无法打开当前文档库", "This version can't open your current library")) }
    else { None }
}

thread_local! {
    /// Releases opened by a click past the newest, and the newest if folded.
    pub(crate) static TOGGLED: std::cell::RefCell<HashSet<String>> = std::cell::RefCell::new(HashSet::new());
    /// How many releases are shown on the page (starts at `PAGE_SIZE`, grows by `PAGE_SIZE`).
    pub(crate) static SHOWN: std::cell::Cell<usize> = const { std::cell::Cell::new(PAGE_SIZE) };
    /// Where each release's block was last laid out, by version: its top in the page's content and
    /// its height, with what the height depends on (open, language, text size, width).
    pub(crate) static PLACED: std::cell::RefCell<HashMap<&'static str, Placed>> = std::cell::RefCell::new(HashMap::new());
}

/// Resets pagination to the newest `PAGE_SIZE` versions when opening 设置 › 更新日志.
pub(crate) fn reset_page() { SHOWN.with(|s| s.set(PAGE_SIZE)); }

/// How many of `total` releases are visible for `shown`, and whether older ones remain.
pub(crate) fn page_slice(total: usize, shown: usize) -> (usize, bool) {
    let n = shown.min(total);
    (n, n < total)
}

/// Next page count after clicking 「更早的版本」.
pub(crate) fn next_shown(shown: usize, total: usize) -> usize {
    shown.saturating_add(PAGE_SIZE).min(total)
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Shape { pub(crate) open: bool, pub(crate) lang: crate::l10n::Lang, pub(crate) size: f32, width: f32 }

#[derive(Clone, Copy)]
pub(crate) struct Placed { pub(crate) shape: Shape, pub(crate) top: f32, pub(crate) height: f32 }

/// Space kept built above and below the page's view, so a fast flick doesn't show a gap.
pub(crate) const OVERDRAW: f32 = 800.;

/// Records where a release's block is laid out, in the page's content (`handle`, settings' scroll).
/// A stand-in (the block not built, its last height kept) checks it still may be: at another width
/// its height is stale, and moved into the view (what's above it changed) it would show as a gap.
/// Either way it's forgotten and the page drawn again, building the block.
pub(crate) fn place(version: &'static str, open: bool, lang: crate::l10n::Lang, size: f32, stand_in: bool, handle: &ScrollHandle) -> impl IntoElement {
    let handle = handle.clone();
    canvas(move |b, window, _| {
        let (area, offset) = (handle.bounds(), f32::from(handle.offset().y));
        let top = f32::from(b.top() - area.top()) - offset;
        let (width, height) = (f32::from(b.size.width), f32::from(b.size.height));
        if stand_in {
            let view = (-offset - OVERDRAW / 2., -offset + f32::from(area.size.height) + OVERDRAW / 2.);
            let stale = PLACED.with(|p| p.borrow().get(version).is_none_or(|p| p.shape.width != width));
            if stale || (top + height >= view.0 && top <= view.1) {
                PLACED.with(|p| p.borrow_mut().remove(version));
                window.refresh();
                return;
            }
            PLACED.with(|p| if let Some(p) = p.borrow_mut().get_mut(version) { p.top = top });
            return;
        }
        PLACED.with(|p| p.borrow_mut().insert(version, Placed { shape: Shape { open, lang, size, width }, top, height }));
    }, |_, _, _, _| {}).absolute().inset_0()
}

/// Words with `**bold**` and `` `code` `` marks, as one styled run.
pub(crate) fn rich(s: &str) -> StyledText {
    let (mut text, mut marks) = (String::new(), vec![]);
    let (mut bold, mut code) = (None::<usize>, None::<usize>);
    let mut rest = s;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("**") {
            match bold.take() { Some(at) => marks.push((at..text.len(), HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() })), None => bold = Some(text.len()) }
            rest = r;
        } else if let Some(r) = rest.strip_prefix('`') {
            match code.take() { Some(at) => marks.push((at..text.len(), HighlightStyle { background_color: Some(color::muted()), ..Default::default() })), None => code = Some(text.len()) }
            rest = r;
        } else {
            let c = rest.chars().next().unwrap_or(' ');
            text.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    marks.sort_by_key(|(r, _)| r.start);
    StyledText::new(text).with_highlights(marks)
}

/// 设置 › 更新日志: 回滚 (the two versions before this one) over the notes of every version.
/// `library`: the library's format; `scroll`: the settings page's; `rollback`: 回到上一版 asked for a version.
pub(crate) fn page(library: u32, scroll: &ScrollHandle, rollback: Rc<dyn Fn(&'static str, &mut Window, &mut App)>, cx: &mut App) -> AnyElement {
    let releases = all();
    let busy = crate::update::rollback_state(cx);
    let size = theme::ui_font();
    // 回滚: one way back, to the version before this one (the user, 2026-12-16: the list is only
    // the changelog, 「还是保留一个回滚」): its row above the list, the version and its date, the
    // button or why not; none when there is no earlier version; offered where an update is
    // (not the web, not iOS)
    let back: Vec<AnyElement> = if cfg!(any(target_family = "wasm", target_os = "ios")) { vec![] } else {
        previous(releases, VERSION).into_iter().map(|r| {
            let desc = match blocked(r.format, library) {
                Some(why) => why.into(),
                None => format!("{} {}", tr("文档、文件夹和设置都会保留。", "Your documents, folders and settings stay."), tr("上一版是原版 Quiet，没有这个版本为 Obsidian 仓库加的功能。", "The previous version is the original Quiet, without what this copy adds for Obsidian vaults.")).into(),
            };
            crate::design::rows::row(crate::localized_format!("Quiet {}（{}）", "Quiet {} ({})", r.version, r.date), Some(desc), rollback_control(r.version, r.format, library, &busy, rollback.clone())).into_any_element()
        }).collect()
    };
    let mut card = Card::new("changelog").w_full().overflow_hidden();
    let total = releases.len();
    let (n, has_more) = page_slice(total, SHOWN.with(|s| s.get()));
    // Only the releases in and near the view are built; the rest stand as their last measured
    // height (the page redraws every frame it scrolls, and laying out every version's notes made
    // it stutter). One not measured yet, or whose shape changed, is built and measured.
    let lang = crate::l10n::lang();
    let (from, to) = { let top = -f32::from(scroll.offset().y); (top - OVERDRAW, top + f32::from(scroll.bounds().size.height) + OVERDRAW) };
    for (i, r) in releases[..n].iter().enumerate() {
        let v = r.version.to_string();
        let open = (i == 0) != TOGGLED.with(|t| t.borrow().contains(&v));
        let away = PLACED.with(|p| p.borrow().get(r.version).copied()).filter(|p| p.shape.open == open && p.shape.lang == lang && p.shape.size == size && (p.top + p.height < from || p.top > to));
        if let Some(p) = away {
            card = card.child(div().w_full().h(px(p.height)).relative().child(place(r.version, open, lang, size, true, scroll)));
            if i + 1 < n { card = card.child(Separator::new()); }
            continue;
        }
        let toggle = { let v = v.clone(); move |_: &ClickEvent, window: &mut Window, _: &mut App| { TOGGLED.with(|t| { let mut t = t.borrow_mut(); if !t.remove(&v) { t.insert(v.clone()); } }); window.refresh() } };
        let head = div().id(SharedString::from(format!("release-{v}"))).w_full().flex().items_center().gap(px(8.)).cursor_control().on_click(toggle)
            .child(crate::ui::icon(if open { "chevron-down" } else { "chevron-right" }, 14., color::muted_foreground()))
            .child(div().text_size(px(size + 1.)).line_height(px(size + 7.)).font_weight(FontWeight::SEMIBOLD).text_color(color::foreground()).child(v.clone()))
            .when(!r.date.is_empty(), |d| d.child(div().text_size(px(size)).text_color(color::muted_foreground()).child(r.date)))
            .when(r.version == VERSION, |d| d.child(Badge::outline(tr("当前版本", "Current")).text_color(color::muted_foreground())));
        let body = open.then(|| {
            div().pl(px(22.)).pt(px(8.)).flex().flex_col().gap(px(6.)).text_size(px(size)).line_height(px(size + 8.)).text_color(color::foreground())
                .children(r.intro.iter().map(|p| div().text_color(color::muted_foreground()).child(rich(p))))
                .children(r.items.iter().map(|it| div().flex().flex_col().gap(px(4.))
                    .child(div().flex().gap(px(8.)).child(div().flex_none().text_color(color::muted_foreground()).child("•")).child(div().flex_1().min_w_0().child(rich(it.text))))
                    .children(it.sub.iter().map(|s| div().pl(px(16.)).flex().gap(px(8.)).child(div().flex_none().text_color(color::muted_foreground()).child("–")).child(div().flex_1().min_w_0().text_color(color::muted_foreground()).child(rich(s)))))))
                .children(r.outro.iter().map(|p| div().text_color(color::muted_foreground()).child(rich(p))))
        });
        card = card.child(div().w_full().px(px(16.)).py(px(12.)).flex().flex_col().relative().child(head).children(body).child(place(r.version, open, lang, size, false, scroll)));
        if i + 1 < n { card = card.child(Separator::new()); }
    }
    let g = crate::design::geo();
    div().w_full().flex().flex_col().gap(px(g.section_gap))
        .when(!back.is_empty(), |d| d.child(crate::design::rows::group("group-rollback", Some(tr("回到上一版", "Previous version")), back)
            .when_some(busy.error.clone(), |d, e| d.child(div().px(px(4.)).text_size(px(theme::ui_font_small())).text_color(color::destructive()).child(e)))))
        .child(div().w_full().flex().flex_col().gap(px(g.label_gap))
            .child(crate::design::rows::caption(tr("所有版本", "All versions")))
            .child(card)
            .when(has_more, |d| d.child(div().w_full().pt(px(4.)).flex().justify_center()
                .child(Button::outline("changelog-older").sized(ButtonSize::Sm).label(tr("更早的版本", "Older versions"))
                    .relative().children(crate::devtools::anchor_probe("changelog-older"))
                    .on_click(move |_, window, _| {
                        SHOWN.with(|s| s.set(next_shown(s.get(), total)));
                        window.refresh();
                    })))))
        .into_any_element()
}

/// 回滚 for `version`: the button, its progress while the package comes down, off when the
/// version can't open this library; a copy that can't replace itself gets the version's page.
fn rollback_control(version: &'static str, format: u32, library: u32, busy: &crate::update::RollbackState, rollback: Rc<dyn Fn(&'static str, &mut Window, &mut App)>) -> AnyElement {
    let id = SharedString::from(format!("rollback-{version}"));
    if busy.version.as_deref() == Some(version) {
        return div().text_size(px(theme::ui_font_small())).text_color(color::muted_foreground())
            .child(crate::localized_format!("正在下载 {}…", "Downloading {}…", version)).into_any_element();
    }
    if !crate::update::can_replace_itself() {
        let url = format!("https://github.com/s1dashu/quiet-md/releases/tag/v{version}");
        return Button::outline(id).sized(ButtonSize::Sm).label(crate::localized_format!("下载上一版（{}）", "Download {}", version))
            .on_click(move |_, _, cx| { crate::urls::open(cx, &url); }).into_any_element();
    }
    let off = blocked(format, library).is_some() || busy.version.is_some();
    Button::outline(id.clone()).sized(ButtonSize::Sm).label(crate::localized_format!("回到上一版（{}）", "Go back to {}", version)).disabled(off)
        .relative().children(crate::devtools::anchor_probe(id))
        .when(!off, |b| b.on_click(move |_, window, cx| rollback(version, window, cx)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{blocked, next_shown, page_slice, parse, previous, Release, PAGE_SIZE};

    #[test]
    fn pagination_starts_at_five_and_loads_five_more() {
        assert_eq!(PAGE_SIZE, 5);
        assert_eq!(page_slice(0, PAGE_SIZE), (0, false));
        assert_eq!(page_slice(3, PAGE_SIZE), (3, false));
        assert_eq!(page_slice(5, PAGE_SIZE), (5, false));
        assert_eq!(page_slice(6, PAGE_SIZE), (5, true));
        // step through 12 versions: 5 -> 10 -> 12
        let mut shown = PAGE_SIZE;
        assert_eq!(page_slice(12, shown), (5, true));
        shown = next_shown(shown, 12);
        assert_eq!(page_slice(12, shown), (10, true));
        shown = next_shown(shown, 12);
        assert_eq!(page_slice(12, shown), (12, false));
        // clicking again stays clamped at total
        assert_eq!(next_shown(shown, 12), 12);
    }

    #[test]
    fn every_release_note_reads_in_both_languages() {
        for zh in [true, false] {
            let rs = all_with(zh);
            assert!(rs.len() >= 10, "{}", rs.len());
            for r in &rs {
                assert!(!r.items.is_empty(), "{} has no points", r.version);
                assert!(r.date.len() == 10, "{} has no date", r.version);
                assert!(r.format > 0, "{} has no library format", r.version);
            }
        }
    }

    fn all_with(zh: bool) -> Vec<Release> {
        crate::assets::all().filter(|(p, _)| p.starts_with("releases/")).filter_map(|(_, b)| parse(std::str::from_utf8(b).unwrap(), zh)).collect()
    }

    #[test]
    fn notes_parse_points_and_sub_points() {
        let t: &'static str = "---\nversion: 9.9.9\ndate: 2026-12-10\n---\n\n## 中文\n\n引言\n\n- **甲**：一\n  <!-- card: 甲的一句 -->\n  - 子\n- 乙\n\n感谢贡献者。\n\n## English\n\nIntro\n\n- **A**: one\n\nThanks.\n";
        let r = parse(t, true).unwrap();
        assert_eq!((r.version, r.date, r.intro.len(), r.items.len(), r.items[0].sub.len(), r.outro.len()), ("9.9.9", "2026-12-10", 1, 2, 1, 1));
        assert_eq!(r.outro[0], "感谢贡献者。");
        assert_eq!((r.items[0].card, r.items[1].card), (Some("甲的一句"), None));
        let r = parse(t, false).unwrap();
        assert_eq!((r.intro[0], r.items.len(), r.outro[0]), ("Intro", 1, "Thanks."));
        // a Windows checkout with CRLF endings reads the same
        let crlf: &'static str = Box::leak(t.replace('\n', "\r\n").into_boxed_str());
        let w = parse(crlf, true).unwrap();
        assert_eq!((w.version, w.date, w.intro, w.items.len(), w.items[0].text, w.items[0].sub.clone(), w.outro), ("9.9.9", "2026-12-10", vec!["引言"], 2, "**甲**：一", vec!["子"], vec!["感谢贡献者。"]));
    }

    #[test]
    fn only_the_version_before_is_offered() {
        let r = |v: &'static str| Release { version: v, date: "", format: 6, intro: vec![], items: vec![], outro: vec![] };
        let rs = [r("0.2.13"), r("0.2.12"), r("0.2.11")];
        assert_eq!(previous(&rs, "0.2.13").map(|r| r.version), Some("0.2.12"));
        assert_eq!(previous(&rs, "0.2.12").map(|r| r.version), Some("0.2.11"));
        // the oldest, or the only one, has nothing to go back to
        assert!(previous(&rs, "0.2.11").is_none());
        assert!(previous(&rs[..1], "0.2.13").is_none());
        // a build ahead of its notes goes back to the newest released one
        assert_eq!(previous(&rs, "0.2.14").map(|r| r.version), Some("0.2.13"));
    }

    #[test]
    fn a_library_newer_than_the_release_blocks_it() {
        assert!(blocked(6, 6).is_none());
        assert!(blocked(6, 5).is_none());
        assert!(blocked(6, 7).is_some());
        assert!(blocked(0, 6).is_some());
    }

    #[test]
    fn this_release_has_notes_in_its_own_format() {
        let here = all_with(false).into_iter().find(|r| r.version == env!("CARGO_PKG_VERSION"));
        let here = here.expect("assets/releases has no notes for this version (scripts/release-notes.py)");
        assert_eq!(here.format, fdl_core::library_paths::FORMAT);
        // the update card shows each point by its one line: written in both languages (dist/notes-<version>.md)
        for zh in [true, false] {
            let here = all_with(zh).into_iter().find(|r| r.version == env!("CARGO_PKG_VERSION")).unwrap();
            for i in here.items.iter().filter(|i| !crate::changelog::catch_all(i.text)) {
                assert!(i.card.is_some(), "{} ({}): `{}` has no `<!-- card: … -->` line for the update card", here.version, if zh { "中文" } else { "English" }, i.text);
            }
        }
    }
}
