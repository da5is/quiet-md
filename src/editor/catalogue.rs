//! 文档目录: the heading outline at the top left of the page (or the top right:
//! 外观 › 文档大纲, #518), and the page margins that make room for it.

use super::core::{SectionPlace, TITLE};
use super::render::{Item, flattens};
use super::view::{Editor, EditorEvent};
use crate::model::*;
use crate::feishu_theme::{self as theme, Theme};
use crate::editor_ui::{TipExt, TipSide, icon, ui_text};
use gpui::{prelude::FluentBuilder, *};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use crate::design::Pointer;

/// PAGE_MAIN_PADDING: the page's minimum side margin.
const PAD: f32 = 66.;
/// The side margins of a page shown in a 嵌入's preview.
const EMBED_PAD: f32 = 28.;
/// Kept between an outline in the margin and the text: foldable headings' handles (-62) fit in it,
/// and `start = w + GAP - PAD = w` centres the text column in the room beside the outline (#677).
const GAP: f32 = PAD;
/// The side margin on a phone (`theme::compact`).
const COMPACT_PAD: f32 = 20.;
/// CATALOGUE_MAX_UNFOLD_WIDTH: the widest outline; longer headings end in an ellipsis.
const UNFOLD: f32 = 236.5;
/// The narrowest outline (the 展开目录 button and a short heading).
const CAT_MIN: f32 = 88.;
/// The measured width is rounded up to this step, so typing in a heading seldom changes the layout.
const CAT_STEP: f32 = 20.;
/// EDITOR_MIN_EXTRUDING_WIDTH: the narrowest full-width text column beside a pinned catalogue.
const EDITOR_MIN: f32 = 520.;
/// RESPONSE_MAX.
const RESPONSE_MAX: f32 = 265.;
/// Catalogue padding-top; the pin row (PIN_HEIGHT 40) sits below it.
const CAT_TOP: f32 = 54.;
const PIN_H: f32 = 40.;
/// Item height: a 22px line plus 8px padding-bottom.
/// 36pt on touch: denser than a 44pt list, a long outline reads at a glance.
const ROW_H: f32 = if crate::design::touch() { 36. } else { 30. };
/// Indent per level.
const INDENT: f32 = 14.;
/// A heading this close below the viewport top already counts as current.
const ACTIVE_LINE: f32 = 90.;
/// The floating outline's inset from the pane's left edge.
const FLOAT_X: f32 = 8.;
/// On the right, the outline keeps clear of the page's scrollbar lane.
const BAR_LANE: f32 = 12.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum CatMode {
    /// No headings: no catalogue at all.
    #[default]
    None,
    /// The list is shown in the left margin, this wide.
    Pinned(f32),
    /// Only the 展开目录 button.
    Unpinned,
    /// The margin can't hold the opened list: it floats over the text as an opaque panel (飞书's narrow outline).
    Forced,
}

/// Side margins of the text column and the catalogue state for one pane width.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PageLayout {
    pub ml: f32,
    pub mr: f32,
    /// Width of the text column.
    pub content: f32,
    pub cat: CatMode,
    /// The outline sits in the right margin (外观 › 文档大纲 右侧).
    pub right: bool,
    /// 评论's column, included in `mr` (`update_catalogue`); 0 without it.
    pub column: f32,
}

/// How far a wide page-level table may reach past the text column on each side (`Editor::bleed`).
/// `column`: 评论's column, which `update_catalogue` adds to `l.mr` but which the table must not
/// run under: it did, so with the column open a wide table's last column sat behind it and its
/// scroller never brought it out (user report, 2026-12-16).
pub fn bleed(l: &PageLayout, column: f32) -> (f32, f32) {
    let outline = match l.cat { CatMode::Pinned(u) => u.min(RESPONSE_MAX), _ => 0. };
    let (left, right) = if l.right { (0., outline) } else { (outline, 0.) };
    ((l.ml - PAD - left).max(0.), (l.mr - column - PAD - right).max(0.))
}

/// `cat`: the outline's measured width, `None` when there's none to show.
/// An open outline takes its side of the pane and a centred column moves over,
/// centred in what is left (ChatGPT's way, #650), narrowing to no less than
/// `EDITOR_MIN`; a full-width column (no `max`) narrows for it. Where that
/// leaves too little, the outline floats over the text instead.
/// `right`: the outline's side is the right one.
pub fn page_layout(o: f32, max: Option<f32>, cat: Option<f32>, pinned: bool, right: bool) -> PageLayout {
    // A phone (iOS, narrow pane): the text takes the width, with the system's
    // usual side margin. The outline opens from the top bar's button instead, floating over the text.
    if crate::theme::compact(o) {
        let mode = if cat.is_some() && pinned { CatMode::Forced } else { CatMode::None };
        return PageLayout { ml: COMPACT_PAD, mr: COMPACT_PAD, content: o - 2. * COMPACT_PAD, cat: mode, right, column: 0. };
    }
    let centered = |cat| {
        let m = max.map_or(PAD, |w| ((o - w) / 2.).max(PAD));
        PageLayout { ml: m, mr: m, content: o - 2. * m, cat, right, column: 0. }
    };
    let Some(w) = cat else { return centered(CatMode::None) };
    if !pinned {
        return centered(CatMode::Unpinned);
    }
    match max {
        None if o - w - GAP - PAD >= EDITOR_MIN => {
            let (ml, mr) = if right { (PAD, w + GAP) } else { (w + GAP, PAD) };
            PageLayout { ml, mr, content: o - w - GAP - PAD, cat: CatMode::Pinned(w), right, column: 0. }
        }
        // what is left starts PAD short of GAP past the outline: the column's own margin makes up the rest
        Some(max) if o - (w + GAP - PAD) - 2. * PAD >= max.min(EDITOR_MIN) => {
            let start = w + GAP - PAD;
            let room = o - start;
            let content = max.min(room - 2. * PAD);
            let near = start + (room - content) / 2.;
            let (ml, mr) = if right { (o - near - content, near) } else { (near, o - near - content) };
            PageLayout { ml, mr, content, cat: CatMode::Pinned(w), right, column: 0. }
        }
        _ => centered(CatMode::Forced),
    }
}

/// An outline `w` wide (rows whole), clamped and rounded up to a step.
fn cat_width(w: f32) -> f32 {
    ((w / CAT_STEP).ceil() * CAT_STEP).clamp(CAT_MIN, UNFOLD)
}

/// One catalogue row.
#[derive(Clone, Debug)]
pub struct CatEntry {
    pub id: BlockId,
    /// The label as text: inline objects read as their words, formulas as
    /// `$source$` (the tooltip of a row that draws them).
    pub text: SharedString,
    /// Set when the label holds an inline formula: the row draws it with the
    /// editor's rich-text element, other inline objects as their words.
    pub rich: Option<RichText>,
    /// A rich label's drawn width, normal and semibold (`update_catalogue`).
    pub w: (f32, f32),
    /// 1 for the title and the top heading level present.
    pub level: usize,
    pub h1: bool,
    /// The page list item showing it (or the one hiding it).
    pub item: usize,
}

/// A heading's outline label: newlines become spaces, a file, button,
/// reminder, mention or footnote its words, and an inline formula stays a
/// formula in the rich label (`None` when there is none).
fn label(text: &RichText) -> (String, Option<RichText>) {
    let (mut plain, mut rich, mut math) = (String::new(), RichText::default(), false);
    for (range, marks) in text.spans() {
        let Some(obj) = marks.inline.as_ref() else {
            let s = text.text[range].replace('\n', " ");
            plain.push_str(&s);
            rich.push(&s, Marks::default());
            continue;
        };
        if let Some(src) = obj.equation() {
            math = true;
            plain.push_str(&format!("${src}$"));
            rich.push(&text.text[range], Marks { inline: Some(obj.clone()), ..Marks::default() });
            continue;
        }
        let words = match &obj.kind {
            InlineKind::File(f) => f.name.clone(),
            InlineKind::Button(b) => b.text.clone(),
            InlineKind::Reminder(r) => r.label(" "),
            InlineKind::DocLink(l) => l.title.clone(),
            InlineKind::Footnote(id) => format!("[^{id}]"),
            InlineKind::Equation(_) | InlineKind::Other { .. } => crate::docxml::raw_summary(&obj.xml).0.replace('\n', " "),
        };
        plain.push_str(&words);
        rich.push(&words, Marks::default());
    }
    (plain, math.then_some(rich))
}

/// The title plus every heading outside tables and callouts, in page order.
/// Levels are ranks among the heading levels present, so a document of h2
/// and h4 indents only once.
pub fn entries(doc: &Document) -> Vec<CatEntry> {
    let raw = headings(doc);
    if raw.is_empty() {
        return vec![];
    }
    // Numbered headings read "1.2 Title".
    let orders = super::core::heading_orders(&doc.blocks);
    let mut levels: Vec<u8> = raw.iter().map(|r| r.2).collect();
    levels.sort();
    levels.dedup();
    let (text, rich) = title_label(doc);
    let mut out = vec![CatEntry { id: TITLE, text: text.into(), rich, w: (0., 0.), level: 1, h1: false, item: 0 }];
    out.extend(raw.into_iter().map(|(id, text, l, item)| {
        let (text, rich) = lead(orders.get(&id).map(|o| o.to_string()), label(text));
        CatEntry { id, text: text.into(), rich, w: (0., 0.), level: levels.iter().position(|x| *x == l).unwrap_or(0) + 1, h1: l == 1, item }
    }));
    out
}

/// The headings `entries` lists: id, text, level and the page list item showing it (or hiding it).
fn headings(doc: &Document) -> Vec<(BlockId, &RichText, u8, usize)> {
    // which blocks are rows as `visible_with_gaps` has them, without their gaps (half the time, in a million characters)
    fn walk<'a>(list: &'a [Block], item: &mut usize, shown: bool, raw: &mut Vec<(BlockId, &'a RichText, u8, usize)>) {
        let mut hide_below: Option<u8> = None;
        for b in list {
            let hidden = hide_below.is_some_and(|level| !matches!(b.kind, BlockKind::Heading { level: l, .. } if l <= level));
            if !hidden {
                hide_below = match b.kind { BlockKind::Heading { level, .. } if b.folded => Some(level), _ => None };
            }
            let row = shown && !hidden;
            if row {
                *item += 1;
            }
            if let BlockKind::Heading { level, .. } = b.kind {
                raw.push((b.id, &b.text, level, *item));
            }
            match b.kind {
                BlockKind::Table(_) | BlockKind::Callout { .. } => {}
                _ => walk(&b.children, item, row && flattens(b), raw),
            }
        }
    }
    let mut raw = vec![];
    walk(&doc.blocks, &mut 0, true, &mut raw);
    raw
}

/// A number or the 文档图标 before a label.
fn lead(s: Option<String>, (text, rich): (String, Option<RichText>)) -> (String, Option<RichText>) {
    match s {
        Some(s) => (format!("{s} {text}"), rich.map(|r| { let mut t = RichText::plain(format!("{s} ")); t.append(&r); t })),
        None => (text, rich),
    }
}

/// The title entry's label: the 文档图标 leads it.
fn title_label(doc: &Document) -> (String, Option<RichText>) {
    let (text, rich) = match label(&doc.title) {
        (t, None) => (crate::l10n::display_title(&t), None),
        l => l,
    };
    lead(doc.icon.clone(), (text, rich))
}

/// `entries` after only the text of `ids` changed since they were listed, or blocks other than headings
/// (`Core::changes_since`): the same headings, these relabelled.
fn relabel(entries: &mut [CatEntry], doc: &Document, blocks: &[Block], ids: &[BlockId], heading: impl Fn(BlockId) -> Option<RichText>) {
    let mut orders = None;
    for id in ids {
        let Some(e) = entries.iter_mut().find(|e| e.id == *id) else { continue };
        let (text, rich) = if *id == TITLE { title_label(doc) } else {
            let Some(t) = heading(*id) else { continue };
            let orders = orders.get_or_insert_with(|| super::core::heading_orders(blocks));
            lead(orders.get(id).map(|o| o.to_string()), label(&t))
        };
        if e.text.as_ref() != text || e.rich != rich { (e.text, e.rich, e.w) = (text.into(), rich, (0., 0.)) }
    }
}

/// A heading held in the outline (#582): moved past a few points it is dragged, and
/// drops before a row (its top or the bottom of the one above), or inside one (its
/// middle) as its last subsection.
#[derive(Clone)]
pub struct CatDrag {
    id: BlockId,
    from: Point<Pixels>,
    started: bool,
    drop: Option<(BlockId, SectionPlace)>,
}

thread_local! {
    /// Last pane size any editor was laid out at, so a newly opened document
    /// gets its margins right on the first frame.
    static PANE: Cell<Size<Pixels>> = const { Cell::new(size(px(1012.), px(736.))) };
    /// Rich labels' drawn widths by label, size and fonts, so typing measures
    /// only a formula row that changed.
    static RICH_W: RefCell<HashMap<(SharedString, bool, &'static str, u32), (f32, f32)>> = RefCell::default();
    /// Where a cut rich label ends, by label, weight, room and fonts (`rich_cut`).
    static RICH_CUT: RefCell<HashMap<(SharedString, bool, u32, &'static str, u32), usize>> = RefCell::default();
}

/// A rich label: the row's size and weight, inline formulas sized to the
/// text and kept in the 22px line (as captions), drawn only (`inert`).
fn rich_label(id: BlockId, text: &RichText, color: Hsla, strong: bool) -> crate::rich_text::text::RichTextElement {
    let mut spec = crate::rich_text::text::TextSpec::body();
    spec.size = if id == TITLE { 14. } else { 13. };
    spec.line_height = ROW_H - 8.;
    spec.wrap = false;
    spec.doc_font = false;
    spec.caption_math = true;
    spec.color = color;
    spec.weight = if strong { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
    crate::rich_text::text::RichTextElement {
        id,
        text: text.clone(),
        spec,
        align: Align::Left,
        placeholder: None,
        placeholder_color: None,
        placeholder_dx: 0.,
        selection: None,
        caret: None,
        caret_row_end: false,
        marked: None,
        cache: Default::default(),
        secondary: Vec::new(),
        secondary_ends: Vec::new(),
        show_caret: false,
        block_caret: false,
        line_select: false,
        highlight: None,
        found: vec![],
        kept: vec![],
        spelling: vec![],
        comments: vec![],
        eq_counter: 0,
        button_edit: None,
        scroll: None,
        fit_content: true,
        inert: true,
        glide: None,
    }
}

/// Every rich label's drawn width, measured once per label, size and fonts
/// (`RICH_W`), so typing in a heading costs a lookup per formula row.
fn rich_widths(entries: &[CatEntry], window: &mut Window, cx: &mut App) -> Vec<(f32, f32)> {
    let fonts = (theme::ui_family(), crate::editor_theme::body_size().to_bits());
    RICH_W.with_borrow_mut(|known| {
        if known.len() > 512 {
            known.clear();
        }
        entries.iter().filter_map(|e| {
            let rich = e.rich.as_ref()?;
            Some(*known.entry((e.text.clone(), e.id == TITLE, fonts.0, fonts.1)).or_insert_with(|| {
                let mut w = |strong| {
                    let mut el = rich_label(e.id, rich, Theme::text(), strong).into_any_element();
                    f32::from(el.layout_as_root(size(AvailableSpace::MaxContent, AvailableSpace::MaxContent), window, cx).width)
                };
                (w(false), w(true))
            }))
        }).collect()
    })
}

/// A rich label too wide for `avail`: as much of it as fits whole, then "…", so the cut falls between
/// characters (a formula stays whole or goes) rather than through one, as a plain row's ellipsis does.
fn rich_cut(e: &CatEntry, rich: &RichText, strong: bool, avail: f32, window: &mut Window, cx: &mut App) -> RichText {
    let fonts = (theme::ui_family(), crate::editor_theme::body_size().to_bits());
    let key = (e.text.clone(), strong, avail.to_bits(), fonts.0, fonts.1);
    let end = RICH_CUT.with_borrow(|known| known.get(&key).copied()).unwrap_or_else(|| {
        let with_dots = |end: usize| { let mut r = rich.slice(0..end); r.push("…", Marks::default()); r };
        let mut w = |end: usize| {
            let mut el = rich_label(e.id, &with_dots(end), Theme::text(), strong).into_any_element();
            f32::from(el.layout_as_root(size(AvailableSpace::MaxContent, AvailableSpace::MaxContent), window, cx).width)
        };
        // the longest prefix that fits with its "…": widths grow with the prefix, so halve the boundaries
        let ends: Vec<usize> = rich.text.char_indices().map(|(i, _)| i).skip(1).collect();
        let (mut lo, mut hi) = (0, ends.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if w(ends[mid - 1]) <= avail { lo = mid } else { hi = mid - 1 }
        }
        let end = if lo == 0 { 0 } else { ends[lo - 1] };
        RICH_CUT.with_borrow_mut(|known| { if known.len() > 512 { known.clear() } known.insert(key, end); });
        end
    });
    let mut r = rich.slice(0..end);
    r.push("…", Marks::default());
    r
}

impl Editor {
    /// The text column's max width: a theme sets 标准 (max-width); 较宽 / 全宽 stay.
    pub(super) fn column_max(&self) -> Option<f32> {
        match self.page_width.unwrap_or_else(crate::prefs::page_width) {
            crate::store::PageWidth::Standard => Some(crate::editor_theme::style().num("page.width")),
            w => w.max(),
        }
    }

    /// Pane size for this frame's layout (last frame's list viewport).
    pub(super) fn pane_size(&self) -> Size<Pixels> {
        let v = self.list.viewport_bounds().size;
        if v.width > px(0.) {
            PANE.with(|p| p.set(v));
            v
        } else {
            PANE.with(|p| p.get())
        }
    }

    /// Width of the text column.
    pub(super) fn content_width(&self) -> f32 {
        self.layout.content
    }

    /// How far a wide page-level table may reach past the text column on
    /// each side: to the page's minimum margin, as in Feishu, but not over
    /// a pinned catalogue (nor nearer to it than that margin), nor under 评论's column.
    pub(super) fn bleed(&self) -> (f32, f32) {
        bleed(&self.layout, self.layout.column)
    }

    /// After a change of the page's shape (`update_catalogue`), the rows the headings are on, as the
    /// rows were listed this frame (`spliced`: `render::splice_rows`): those after the rows listed
    /// again moved along, without a walk over the page (~2.5 ms in a million characters).
    pub(super) fn settle_cat_items(&mut self, spliced: Option<(usize, usize, usize)>) {
        if !std::mem::take(&mut self.cat_stale) || self.cat_entries.is_empty() { return }
        let es = Rc::make_mut(&mut self.cat_entries);
        if let Some((a, b, made)) = spliced {
            // those on the rows listed again found among the new ones (in the same order: the
            // headings' order is the same), the rows after moved along
            let blocks = &self.core.doc.blocks;
            let id_of = |i: usize| match self.items.get(i) {
                Some(Item::Block { path, .. }) => path[1..].iter().try_fold(blocks.get(path[0])?, |b, k| b.children.get(*k)).map(|b| b.id),
                _ => None,
            };
            let mut j = a;
            let found = es[1..].iter_mut().all(|e| {
                if e.item >= b { e.item = e.item + made - b; return true }
                if e.item < a { return true }
                while j < a + made && id_of(j) != Some(e.id) { j += 1 }
                if j == a + made { return false }
                e.item = j;
                true
            });
            if found { return }
        }
        let hs = headings(&self.core.doc);
        if hs.len() + 1 == es.len() { es[1..].iter_mut().zip(hs).for_each(|(e, h)| e.item = h.3) } else { *es = entries(&self.core.doc); self.cat_width.0 = None }
    }

    /// Recomputes the outline and the page margins for this frame.
    pub(super) fn update_catalogue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cat_generation != Some(self.core.generation) {
            match self.cat_generation.and_then(|g| self.core.changes_since(g)) {
                // Typed in: the same headings, those typed in relabelled (`relabel`). Enter, a paste, blocks
                // deleted, no heading among them: the same, at the rows they are on now.
                Some(c) if !c.shape || !c.headings => if !self.cat_entries.is_empty() {
                    let core = &self.core;
                    let es = Rc::make_mut(&mut self.cat_entries);
                    // no heading among them: the title at most
                    let ids = if !c.shape { &c.ids[..] } else if c.ids.contains(&TITLE) { &[TITLE][..] } else { &[] };
                    // labels typed in: measured again (`measure_catalogue`)
                    if !ids.is_empty() { self.cat_width.0 = None }
                    relabel(es.as_mut_slice(), &core.doc, &core.doc.blocks, ids, |id| core.block(id).map(|b| b.text.clone()));
                    // the rows they are on: once the rows are listed (`settle_cat_items`)
                    if c.shape { self.cat_stale = true }
                },
                _ => { self.cat_entries = Rc::new(entries(&self.core.doc)); self.cat_width.0 = None }
            }
            self.cat_generation = Some(self.core.generation);
        }
        // Formula rows: their drawn width, for the outline's width and the ellipsis.
        if self.cat_entries.iter().any(|e| e.rich.is_some()) {
            let ws = rich_widths(&self.cat_entries, window, cx);
            if self.cat_entries.iter().filter(|e| e.rich.is_some()).zip(&ws).any(|(e, w)| e.w != *w) {
                let entries = Rc::make_mut(&mut self.cat_entries);
                entries.iter_mut().filter(|e| e.rich.is_some()).zip(ws).for_each(|(e, w)| e.w = w);
                self.cat_width.0 = None;
            }
        }
        // measured again when the labels or the font change (every label's width looked up took a
        // frame ~2.5 ms with a million characters' 2,000 headings)
        let key = theme::ui_family();
        if self.cat_width.0 != Some(key) {
            self.cat_width = (Some(key), self.measure_catalogue(window));
        }
        // 评论's column takes its room from the right of the page first.
        let column = if self.comment_column() { super::comments::COLUMN } else { 0. };
        let o = f32::from(self.pane_size().width) - column;
        // 外观 › 文档大纲 off, or 专注模式: as a document without headings, no outline and no button
        let p = crate::prefs::prefs();
        let shown = !p.hide_outline && !self.outline_off() && !self.focus_mode && !self.embedded && !self.cat_entries.is_empty();
        let pinned = if crate::theme::compact(o) { self.cat_float } else { self.cat_pinned };
        self.layout = page_layout(o, self.column_max(), shown.then_some(self.cat_width.1), pinned, p.outline_right && column == 0.);
        self.layout.mr += column;
        self.layout.column = column;
        // a 嵌入's preview: the text near the frame's sides, as a card's
        if self.embedded { let m = EMBED_PAD + column; self.layout = PageLayout { ml: EMBED_PAD, mr: m, content: (o + column - EMBED_PAD - m).max(0.), ..self.layout } }
    }

    /// The outline's width with every row whole (semibold, as the current row
    /// is drawn), between `CAT_MIN` and `UNFOLD`, rounded up to `CAT_STEP`.
    fn measure_catalogue(&mut self, window: &mut Window) -> f32 {
        let mut style = window.text_style();
        let family = theme::ui_family();
        style.font_family = family.into();
        style.font_weight = FontWeight::SEMIBOLD;
        // Labels measured before (the same text, size and font) keep their width; the map is
        // rebuilt from this outline's labels, so it holds no more than they are.
        let mut was = std::mem::take(&mut self.cat_text_w.1);
        if self.cat_text_w.0 != family { was.clear() }
        let mut now = rustc_hash::FxHashMap::default();
        // Rows longest first, by what they could be at most (no glyph is wider than 3 em, ﷽ included):
        // once the widest row measured fills the outline, or none left could be wider, the rest
        // can't change its width (a 50 MB page's 22,000 headings took ~300 ms to measure).
        let size_of = |e: &CatEntry| if e.id == TITLE { 14. } else { 13. };
        let most = |e: &CatEntry| INDENT * (e.level - 1) as f32 + if e.rich.is_some() { e.w.1 } else { 3. * size_of(e) * e.text.chars().count() as f32 };
        let mut order: Vec<(f32, &CatEntry)> = self.cat_entries.iter().map(|e| (most(e), e)).collect();
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut widest = 0f32;
        for (most, e) in order {
            if most <= widest || cat_width(widest + 33.) >= UNFOLD { break }
            let size = size_of(e);
            let w = if e.rich.is_some() { e.w.1 } else {
                let key = (e.text.clone(), f32::to_bits(size));
                let w = was.get(&key).or_else(|| now.get(&key)).copied().unwrap_or_else(|| {
                    let runs = crate::editor_ui::ui_runs(&e.text, &TextStyle { font_size: px(size).into(), ..style.clone() }, &[], style.color);
                    f32::from(window.text_system().shape_line(e.text.clone(), px(size), &runs, None).width)
                });
                now.insert(key, w);
                w
            };
            widest = widest.max(INDENT * (e.level - 1) as f32 + w);
        }
        self.cat_text_w = (family, now);
        // the 4 inset, the 16 fold arrow, the list's 11 trailing, and 2 to spare the ellipsis
        cat_width(widest + 33.)
    }

    /// Scroll-spy: the last heading at most 90px below the viewport top. A
    /// caret move without scrolling selects the heading above the caret.
    /// Runs at paint time, once this frame's block bounds are known; returns
    /// whether the active row changed.
    pub(super) fn update_active(&mut self) -> bool {
        let before = self.cat_active;
        self.spy();
        self.cat_active != before
    }

    fn spy(&mut self) {
        let top = self.list.logical_scroll_top();
        let scroll = (top.item_ix, f32::from(top.offset_in_item).to_bits());
        let head = self.core.sel.head.block;
        let entries = self.cat_entries.clone();
        if entries.is_empty() {
            self.cat_active = None;
            return;
        }
        let scrolled = self.cat_seen.0 != scroll;
        let moved = self.cat_seen.1 != head;
        self.cat_seen = (scroll, head);
        // A clicked entry stays active through its jump (even when the page
        // can't scroll it up to the top).
        if let Some(id) = self.cat_jump
            && entries.iter().any(|e| e.id == id)
            && !moved
        {
            if self.reveal.is_none() {
                self.cat_jump = None;
            }
            return;
        }
        self.cat_jump = None;
        if moved && !scrolled {
            let at = self.item_of_block(head);
            self.cat_active = entries.iter().rev().find(|e| e.item <= at).map(|e| e.id);
        } else if scrolled || self.cat_active.is_none_or(|id| !entries.iter().any(|e| e.id == id)) {
            let view = self.list.viewport_bounds();
            let bounds = self.block_bounds.borrow();
            self.cat_active = entries
                .iter()
                .rev()
                .find(|e| {
                    e.id == TITLE
                        || e.item < top.item_ix
                        || bounds.get(&e.id).is_some_and(|b| b.top() - view.top() <= px(ACTIVE_LINE))
                })
                .map(|e| e.id);
        }
    }

    fn item_of_block(&self, id: BlockId) -> usize {
        self.item_of(id).unwrap_or(0)
    }

    /// A phone (`theme::compact`): the top bar's outline button, shown when
    /// the document has headings, and whether the outline is open.
    /// It has its own state, never saved: the document's pinned outline is the desktop's.
    pub fn outline(&self) -> Option<bool> { (!self.cat_entries.is_empty()).then_some(self.cat_float) }

    pub fn toggle_outline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cat_float = !self.cat_float;
        // Opened over the note: its keyboard, edit menu and handles step aside.
        if self.cat_float { self.step_aside(window, cx); }
        cx.notify();
    }

    /// Something opens over the note (a drawer, the outline): the keyboard
    /// goes with the focus, and with it the touch edit menu, the selection's
    /// handles and the format toolbar (all drawn only while focused).
    pub fn step_aside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.touch.menu = false;
        self.touch.handle = None;
        self.touch.format = false;
        if self.focus.is_focused(window) { window.blur(cx); }
        cx.notify();
    }

    pub(super) fn set_cat_pinned(&mut self, pinned: bool, cx: &mut Context<Self>) {

        self.cat_pinned = pinned;
        // The pointer is on the button: the block it last hovered loses its handle, which would
        // otherwise sit on the panel that now opens over it.
        self.hover = None;
        cx.emit(EditorEvent::Catalogue(pinned));
        cx.notify();
    }

    fn jump_to_heading(&mut self, id: BlockId, cx: &mut Context<Self>) {
        // A phone's outline floats over the text: it closes once used.
        if self.cat_float { self.cat_float = false; cx.notify(); }
        self.cat_active = Some(id);
        self.cat_jump = Some(id);
        if id == TITLE {
            self.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
        } else {
            self.core.unfold_to(id);
            if self.core.dirty {
                self.core.dirty = false;
                cx.emit(super::view::EditorEvent::Changed);
            }
            self.reveal = Some((super::render::Reveal::Block(id), 0));
        }
        cx.notify();
    }

    /// A `#heading` link: the outline's jump, with the caret at the heading.
    pub(super) fn go_to_heading(&mut self, id: BlockId, cx: &mut Context<Self>) {
        self.jump_to_heading(id, cx);
        self.core.sel = super::core::Selection::caret(super::core::Pos::new(id, 0));
    }

    pub(super) fn render_catalogue(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mode = self.layout.cat;
        self.cat_rect.set(None);
        self.cat_pin_rect.set(None);
        if mode == CatMode::None {
            return None;
        }
        // Touch: a tapped block's handle sits where the folded outline's
        // button does (the first paragraph on screen); the button steps aside
        // while it shows. On desktop (#781), when a narrow-margin block handle
        // overlaps the button, hide the button's visual while hovering the text
        // or grip, but keep its rect tracked so moving onto the button's spot
        // clears `hover` and brings the button right back.
        if self.touch.on && mode == CatMode::Unpinned && self.handle_block().is_some() {
            return None;
        }
        let compact = crate::theme::compact(f32::from(self.pane_size().width));
        if compact { return Some(self.render_outline_drawer(window, cx)); }
        // Below the cover while it is in view.
        let top = CAT_TOP + self.core.doc.cover.as_ref().map_or(0., |_| {
            let at = self.list.logical_scroll_top();
            if at.item_ix == 0 { (super::cover::cover_height(window) - f32::from(at.offset_in_item)).max(0.) } else { 0. }
        });
        let overlapped = !self.touch.on && mode == CatMode::Unpinned
            && self.handle_block().is_some_and(|hb| {
                let pr = unpinned_button_bounds(self.content_origin.get(), self.pane_size(), top, self.layout.right);
                self.handle_rect(hb, self.is_empty_line(hb)).is_some_and(|hr| hr.intersects(&pr))
            });
        let floating = mode == CatMode::Forced;
        let pinned = self.cat_pinned;
        let right = self.layout.right;
        // where it is in the margin, as the panel floats out of it; on the right, mirrored
        let pin_x = px(if floating { 14. - FLOAT_X } else { 14. });
        let pin = crate::design::Button::ghost(SharedString::from(format!("cat-pin-{pinned}")))
            .sized(crate::design::ButtonSize::Xs)
            .absolute()
            .map(|b| if right { b.right(pin_x) } else { b.left(pin_x) })
            .top(px(10.))
            .when(overlapped, |b| b.opacity(0.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // a move, not `on_hover`: the tooltip below takes the element's one hover listener
            .when(mode == CatMode::Unpinned, |b| b.on_mouse_move(cx.listener(|ed, _: &MouseMoveEvent, _, cx| {
                if ed.hover.take().is_some() { cx.notify(); }
            })))
            .child(icon(if pinned { "catalogue-collapse" } else { "catalogue-list" }, 16., crate::design::color::muted_foreground()))
            .tip_label(if pinned { crate::l10n::text("收起目录") } else { crate::l10n::text("展开目录") }.into(), TipSide::Above)
            .on_click(cx.listener(move |ed, _, _, cx| ed.set_cat_pinned(!pinned, cx)));
        // When unpinned, wrap the toggle in `deferred` with priority 2 (above block handles at 1)
        // so a handle on a narrow margin never covers or blocks the 展开目录 button (#781).
        let pin: AnyElement = if mode == CatMode::Unpinned {
            deferred(pin).with_priority(crate::design::layer::MENU).into_any_element()
        } else {
            pin.into_any_element()
        };

        let pane = self.pane_size();
        let list_w = match mode {
            CatMode::Pinned(u) => Some(u.min(RESPONSE_MAX) - 4.),
            CatMode::Forced => Some(self.cat_width.1.min(f32::from(pane.width) - 2. * FLOAT_X) - 4.),
            _ => None,
        };
        let body = list_w.map(|w| self.catalogue_list(w, f32::from(pane.height) - top - PIN_H - 40., window, cx));
        let edge = px(if floating { FLOAT_X } else { 0. });
        let pin_rect = self.cat_pin_rect.clone();
        Some(
            div()
                .id("catalogue")
                .absolute()
                .map(|d| if right { d.right(edge).when(!floating, |d| d.pr(px(BAR_LANE))) } else { d.left(edge) })
                .top(px(top))
                .pl(px(4.))
                .pt(px(PIN_H))
                .when(list_w.is_some(), |d| d.block_mouse_except_scroll().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()))
                .cursor(CursorStyle::Arrow)
                .when(list_w.is_none(), |d| d.w(px(42.)).h(px(PIN_H)).pt_0()
                    .child(canvas(move |b, _, _| pin_rect.set(Some(Bounds::new(
                        point(if right { b.right() - px(14. + 28.) } else { b.left() + px(14.) }, b.top() + px(10.)),
                        size(px(28.), px(24.)),
                    ))), |_, _, _, _| {}).absolute().inset_0()))
                // Glass over the text: the popover's face, translucent, with its ring and drop, so
                // the list reads as a layer above the page, not as text over text.
                // Opaque (飞书's): text showing through at 5% read as text over text in the dark.
                // The ring at least one device pixel, which 0.5pt is not on a 1x screen.
                .when(floating, |d| {
                    let mut sh = crate::design::shadow::popover();
                    if let Some(r) = sh.first_mut() { r.spread_radius = r.spread_radius.max(px(1. / window.scale_factor())); }
                    let rect = self.cat_rect.clone();
                    d.bg(crate::design::color::popover()).rounded(px(crate::design::R)).shadow(sh)
                        .child(canvas(move |b, _, _| rect.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
                })
                .when(!compact, |d| d.child(pin))
                .when(compact, |d| d.pt(px(8.)).bg(Theme::bg_body()).shadow(crate::design::shadow::popover()))
                .children(body)
                .into_any_element(),
        )
    }

    /// A phone's outline: a drawer from the right over the whole window, as
    /// the sidebar's is from the left; tapping the scrim or a heading closes it.
    fn render_outline_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let size = window.viewport_size();
        let (vw, vh) = (f32::from(size.width), f32::from(size.height));
        let insets = window.insets();
        let (top, bottom) = (f32::from(insets.safe_area.top), f32::from(insets.safe_area.bottom));
        let w = (vw * 0.8).min(300.);
        let body = self.catalogue_list(w - 16., vh - top - bottom - 24. - 44., window, cx);
        deferred(anchored().position(point(px(0.), px(0.))).child(
            div().id("outline-drawer").relative().w(px(vw)).h(px(vh))
                .child(div().id("outline-scrim").absolute().inset_0().bg(crate::design::color::overlay()).occlude()
                    .on_mouse_down(MouseButton::Left, cx.listener(|ed, _, _, cx| { cx.stop_propagation(); ed.cat_float = false; cx.notify(); })))
                .child(div().id("outline-panel").absolute().top_0().right_0().h_full().w(px(w)).pt(px(top + 12.)).pb(px(bottom)).pl(px(8.))
                    .bg(Theme::bg_body()).shadow(crate::design::shadow::dialog()).occlude().cursor(CursorStyle::Arrow)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // Named, as a panel is: 目录.
                    .child(div().h(px(44.)).pl(px(24.)).flex().items_center().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(Theme::text())
                        .child(crate::l10n::tr("目录", "Outline")))
                    // Clipped under the header: a scrolled row doesn't show above it.
                    .child(div().overflow_hidden().child(body))),
        )).with_priority(crate::design::layer::DIALOG).into_any_element()
    }

    fn catalogue_list(&mut self, width: f32, max_h: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // Catalogue-only folding: hide everything deeper below a folded row.
        let entries = self.cat_entries.clone();
        let mut rows: Vec<(CatEntry, bool)> = vec![];
        let mut hide_below: Option<usize> = None;
        for (i, e) in entries.iter().enumerate() {
            if let Some(l) = hide_below {
                if e.level > l {
                    continue;
                }
                hide_below = None;
            }
            let parent = e.id != TITLE && entries.get(i + 1).is_some_and(|n| n.level > e.level);
            if parent && self.cat_collapsed.contains(&e.id) {
                hide_below = Some(e.level);
            }
            rows.push((e.clone(), parent));
        }
        let active = self.cat_active;
        if active != self.cat_shown_active {
            self.cat_shown_active = active;
            if let Some(ix) = rows.iter().position(|(e, _)| Some(e.id) == active) {
                self.cat_scroll.scroll_to_item(ix, ScrollStrategy::Top);
            }
        }
        self.cat_rows = rows.iter().map(|(e, _)| (e.id, e.level)).collect();
        let collapsed = self.cat_collapsed.clone();
        let mut style = window.text_style();
        style.font_family = theme::ui_family().into();
        let entity = cx.entity();
        let right = self.layout.right;
        let hover = self.cat_hover;
        let n = rows.len();
        let rows = Rc::new(rows);
        let h = (n as f32 * ROW_H + 22.).min(max_h.max(ROW_H));
        let scrolls = n as f32 * ROW_H + 22. > h;
        // a list that scrolls runs out to the side, its rows `room_for` clear of the shared scrollbar's lane
        let text_w = if scrolls { width - crate::design::scroll::room_for(0.) } else { width - 11. };
        let list = uniform_list("catalogue-list", n, move |range, window, cx| {
            range
                .map(|ix| {
                    let (e, parent) = &rows[ix];
                    let folded = collapsed.contains(&e.id);
                    let title = e.id == TITLE;
                    // Touch: an iOS list's density, body-size text centred in
                    // its 44pt row, the deeper levels a step smaller.
                    let touch = crate::design::touch();
                    let size = match (touch, title || e.level <= 2) { (true, true) => 17., (true, false) => 15., (false, _) => if title { 14. } else { 13. } };
                    let fold_w = if touch { 24. } else { 16. };
                    let indent = if touch { 16. } else { INDENT } * (e.level - 1) as f32;
                    let avail = text_w - indent - fold_w;
                    // The outline: quiet secondary rows, the current one in full text colour.
                    let on = Some(e.id) == active;
                    let strong = title || e.h1 || on;
                    let full_w = match &e.rich {
                        Some(_) => if strong { e.w.1 } else { e.w.0 },
                        None => {
                            let runs = crate::editor_ui::ui_runs(&e.text, &TextStyle { font_size: px(size).into(), ..style.clone() }, &[], style.color);
                            f32::from(window.text_system().shape_line(e.text.clone(), px(size), &runs, None).width)
                        }
                    };
                    let color = if on { Theme::text() } else { Theme::text_caption() };
                    let (id, ent, ent2, ent3) = (e.id, entity.clone(), entity.clone(), entity.clone());
                    let group = SharedString::from(format!("cat-row-{ix}"));
                    let row = div()
                        .id(("cat-row", ix))
                        .relative()
                        .children(crate::devtools::anchor_probe("").and_then(|_| crate::devtools::anchor_probe(format!("cat {}", e.text))))
                        .group(group.clone())
                        .w(px(text_w))
                        .h(px(ROW_H))
                        .when(!touch, |d| d.pb(px(8.)))
                        .when(touch, |d| d.items_center())
                        .pl(px(indent))
                        .flex()
                        .cursor_control()
                        .child(
                            div()
                                .id(("cat-fold", ix))
                                .flex_none()
                                .w(px(fold_w))
                                .h(px(if touch { ROW_H } else { 22. }))
                                .when(!touch, |d| d.px(px(3.)).py(px(6.)))
                                .when(touch, |d| d.flex().items_center().justify_center())
                                // Touch has no hover: the triangles always show.
                                .when(*parent, |d| {
                                    d.child(
                                        div()
                                            .size(px(if touch { 12. } else { 10. }))
                                            .when(!folded && !touch, |d| d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)))
                                            .child(
                                                icon(if folded { "triangle-right" } else { "triangle-down" }, if touch { 12. } else { 10. }, Theme::icon())
                                                    .hover(|s| s.text_color(Theme::text())),
                                            ),
                                    )
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        ent2.update(cx, |ed, cx| {
                                            if !ed.cat_collapsed.remove(&id) {
                                                ed.cat_collapsed.insert(id);
                                            }
                                            cx.notify();
                                        });
                                    })
                                }),
                        )
                        .child(
                            div()
                                .id(("cat-label", ix))
                                .flex_1()
                                .min_w_0()
                                .h(px(22.))
                                .text_size(px(size))
                                .line_height(px(22.))
                                .when(strong, |d| d.font_weight(FontWeight::SEMIBOLD))
                                .text_color(color)
                                .hover(|s| s.text_color(Theme::text()))
                                .whitespace_nowrap()
                                .map(|d| match &e.rich {
                                    None => d.overflow_hidden().text_ellipsis().child(ui_text(e.text.clone())),
                                    // A formula row: the label drawn rich, clipped, and an ellipsis when it is cut,
                                    // in the colour a plain row's hover gives it.
                                    Some(rich) => {
                                        let ent = entity.clone();
                                        let hot = if hover == Some(id) { Theme::text() } else { color };
                                        d.flex()
                                            .on_hover(move |h, _, cx| ent.update(cx, |ed, cx| {
                                                let next = if *h { Some(id) } else { ed.cat_hover.filter(|x| *x != id) };
                                                if ed.cat_hover != next {
                                                    ed.cat_hover = next;
                                                    cx.notify();
                                                }
                                            }))
                                            // clipped in a box 6 taller each way than the row, so a fraction, taller than
                                            // the 22pt line, is drawn whole into the gap between rows (GPUI's x-only
                                            // overflow still clips y at the bounds)
                                            .relative()
                                            .child(
                                                div().absolute().left_0().right_0().top(px(-6.)).h(px(34.)).flex().items_center().overflow_hidden()
                                                    .child(rich_label(id, &if full_w > avail { rich_cut(e, rich, strong, avail, window, cx) } else { rich.clone() }, hot, strong)),
                                            )
                                    }
                                }),
                        )
                        // Held, a heading can be dragged to another place in the outline.
                        .when(!touch && !title, |d| d.on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                            let from = ev.position;
                            ent3.update(cx, |ed, _| ed.cat_drag = Some(CatDrag { id, from, started: false, drop: None }));
                        }))
                        .on_click(move |_, _, cx| ent.update(cx, |ed, cx| {
                            // A drag let go on its own row isn't a click.
                            if !ed.cat_drag.as_ref().is_some_and(|d| d.started) { ed.jump_to_heading(id, cx) }
                        }));
                    if !touch && full_w > avail { row.tip_label(e.text.to_string(), if right { TipSide::Below } else { TipSide::Right }) } else { row }
                })
                .collect()
        })
        .track_scroll(&self.cat_scroll)
        .w(px(if scrolls { width } else { width - 11. }))
        .h(px(h))
        // A list that scrolls ends 44 below its last row: GPUI 0.2's
        // uniform_list counted the bottom padding twice.
        .pb(px(if scrolls { 44. } else { 22. }));
        // A list that scrolls keeps the wheel: the page under it stays put.
        let handle = self.cat_scroll.0.borrow().base_handle.clone();
        let top = self.cat_list_top.clone();
        let mark = self.cat_drop_mark(width);
        let dragging = self.cat_drag.as_ref().is_some_and(|d| d.started);
        div().id("cat-list-box").relative().w(px(width)).when(scrolls, |d| d.on_scroll(|_, _, cx| cx.stop_propagation()))
            .child(canvas(move |b, _, _| top.set(b.top()), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .child(list).child(self.cat_bar.render(&handle))
            .children(mark)
            .when(dragging, |d| d.cursor(CursorStyle::ClosedHand))
            .on_mouse_move(cx.listener(|ed, ev: &MouseMoveEvent, _, cx| ed.cat_drag_move(ev.position, ev.pressed_button == Some(MouseButton::Left), cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|ed, _, window, cx| ed.cat_drag_end(window, cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|ed, _, _, cx| { ed.cat_drag = None; cx.notify() }))
            .on_hover(cx.listener(|ed, h: &bool, _, cx| {
                // Out of the outline, nowhere to drop.
                if !*h && let Some(d) = &mut ed.cat_drag { d.drop = None; cx.notify() }
            }))
            .into_any_element()
    }

    /// The drop under the pointer at `at`, against the rows as drawn.
    fn cat_drop_at(&self, id: BlockId, at: Point<Pixels>) -> Option<(BlockId, SectionPlace)> {
        let off = self.cat_scroll.0.borrow().base_handle.offset().y;
        let y = f32::from(at.y - self.cat_list_top.get() - off);
        if y < 0. { return None; }
        let ix = (y / ROW_H) as usize;
        let f = y / ROW_H - ix as f32;
        let rows = &self.cat_rows;
        let &(row, _) = rows.get(ix)?;
        let (target, place) = if f < 0.3 {
            (row, SectionPlace::Before)
        } else if f > 0.7 {
            match rows.get(ix + 1) { Some(&(next, _)) => (next, SectionPlace::Before), None => (row, SectionPlace::After) }
        } else {
            (row, SectionPlace::Inside)
        };
        let section = self.core.section_ids(id);
        (target != TITLE && !section.contains(&target)).then_some((target, place))
    }

    fn cat_drag_move(&mut self, at: Point<Pixels>, pressed: bool, cx: &mut Context<Self>) {
        let Some(d) = &self.cat_drag else { return };
        if !pressed { self.cat_drag = None; cx.notify(); return; }
        let started = d.started || f32::from(at.x - d.from.x).hypot(f32::from(at.y - d.from.y)) > 4.;
        if !started { return; }
        let drop = self.cat_drop_at(d.id, at);
        if let Some(d) = &mut self.cat_drag && (!d.started || d.drop != drop) {
            d.started = true;
            d.drop = drop;
            cx.notify();
        }
    }

    fn cat_drag_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.cat_drag.take() else { return };
        if let (true, Some((target, place))) = (d.started, d.drop)
            && self.core.move_section(d.id, target, place)
        {
            self.changed(window, cx);
        }
        cx.notify();
    }

    /// Where the dragged heading would go: a 2pt line between rows at the target's indent,
    /// or the row it would go inside tinted.
    fn cat_drop_mark(&self, width: f32) -> Option<Div> {
        let (target, place) = self.cat_drag.as_ref().filter(|d| d.started)?.drop?;
        let ix = self.cat_rows.iter().position(|r| r.0 == target)?;
        let level = self.cat_rows[ix].1;
        let off = f32::from(self.cat_scroll.0.borrow().base_handle.offset().y);
        let left = INDENT * (level - 1) as f32 + 16.;
        let row_top = ix as f32 * ROW_H + off;
        Some(match place {
            SectionPlace::Inside => div().absolute().left(px(left - 4.)).w(px(width - left - 8.)).top(px(row_top - 4.)).h(px(30.))
                .rounded(px(4.)).bg(Theme::primary().opacity(0.12)),
            _ => {
                let y = if place == SectionPlace::Before { row_top } else { row_top + ROW_H } - 5.;
                div().absolute().left(px(left)).w(px(width - left - 8.)).top(px(y)).h(px(2.)).rounded(px(1.)).bg(Theme::primary())
            }
        })
    }
}

/// The unpinned 展开目录 button's bounds in window coordinates, for a pane at `origin` of `pane`
/// size with the catalogue container at `top` (#781).
fn unpinned_button_bounds(origin: Point<Pixels>, pane: Size<Pixels>, top: f32, right: bool) -> Bounds<Pixels> {
    let left = if right { origin.x + pane.width - px(BAR_LANE + 14. + 28.) } else { origin.x + px(4. + 14.) };
    Bounds::new(point(left, origin.y + px(top + 10.)), size(px(28.), px(24.)))
}

#[cfg(test)]
mod tests {
    use super::{CAT_MIN, CAT_TOP, CatMode, EDITOR_MIN, GAP, PAD, UNFOLD, bleed, cat_width, entries, page_layout, unpinned_button_bounds};
    use crate::model::*;
    use gpui::{Bounds, point, px, size};

    #[test]
    fn a_table_bleeds_into_the_margin_but_not_under_the_comment_column() {
        let column = 300.;
        // as update_catalogue lays out a wide pane with 评论's column open: the page in what is left
        let mut l = page_layout(1400. - column, Some(720.), None, false, false);
        let open = l.mr;
        l.mr += column;
        let (left, right) = bleed(&l, column);
        assert_eq!(right, (open - PAD).max(0.));
        assert_eq!(left, (l.ml - PAD).max(0.));
        // the table's right edge stays left of the column
        assert!(l.ml + l.content + right <= 1400. - column);
        // and without the column, the whole margin as before
        let l = page_layout(1400., Some(720.), None, false, false);
        assert_eq!(bleed(&l, 0.).1, (l.mr - PAD).max(0.));
    }

    #[test]
    fn outline_labels_keep_inline_formulas() {
        let mut heading = RichText::plain("Energy ");
        heading.push(
            "\u{fffc}",
            Marks {
                inline: Some(Inline { kind: InlineKind::Equation("E=mc^2".into()), xml: "E=mc^2".into() }),
                ..Marks::default()
            },
        );
        heading.push(" flow", Marks::default());
        let mut doc = Document::default();
        doc.title = RichText::plain("Doc");
        doc.blocks = vec![Block::new(BlockKind::Heading { level: 1, seq_auto: false }, heading)];
        let rows = entries(&doc);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].text, "Energy $E=mc^2$ flow");
        let rich = rows[1].rich.as_ref().unwrap();
        assert_eq!(rich.text, "Energy \u{fffc} flow");
        assert!(rich.runs.iter().any(|r| r.marks.inline.as_ref().and_then(Inline::equation) == Some("E=mc^2")));
        assert!(rows[0].rich.is_none());
    }

    #[test]
    fn kept_inline_objects_show_their_words() {
        let mut heading = RichText::plain("By ");
        heading.push(
            "\u{fffc}",
            Marks {
                inline: Some(Inline {
                    kind: InlineKind::Other { tag: "cite".into() },
                    xml: "<cite type=\"user\">R&amp;D <b>张三</b></cite>".into(),
                }),
                ..Marks::default()
            },
        );
        let mut doc = Document::default();
        doc.title = RichText::plain("Doc");
        doc.blocks = vec![Block::new(BlockKind::Heading { level: 1, seq_auto: false }, heading)];
        let rows = entries(&doc);
        // Words only: a plain row, with its ellipsis and tooltip.
        assert_eq!(rows[1].text, "By R&D 张三");
        assert!(rows[1].rich.is_none());
    }

    #[test]
    fn a_plain_title_with_icon_and_spaces_stays_plain() {
        let mut doc = Document::default();
        doc.title = RichText::plain("  Doc  ");
        doc.icon = Some("📄".into());
        doc.blocks = vec![Block::new(BlockKind::Heading { level: 1, seq_auto: false }, RichText::plain("Body"))];
        let rows = entries(&doc);
        assert_eq!(rows[0].text, "📄 Doc");
        assert!(rows[0].rich.is_none());
    }

    /// #650: an open outline takes its side, and the column is centred in what is left.
    #[test]
    fn the_column_is_centred_beside_the_outline() {
        let l = page_layout(1380., Some(820.), Some(140.), true, false);
        let start = 140. + GAP - PAD;
        assert_eq!((l.ml - start, l.mr, l.content, l.cat), (l.mr, (1380. - start - 820.) / 2., 820., CatMode::Pinned(140.)));
        assert!(l.ml >= 140. + GAP);
        // folded, the column is centred in the whole pane
        let f = page_layout(1380., Some(820.), Some(140.), false, false);
        assert_eq!((f.ml, f.mr), (280., 280.));
        // too little room beside it: the column narrows, never below EDITOR_MIN, then the outline floats
        let n = page_layout(900., Some(820.), Some(140.), true, false);
        assert_eq!((n.cat, n.mr), (CatMode::Pinned(140.), PAD));
        assert!(n.content < 820. && n.content >= EDITOR_MIN && n.ml >= 140. + GAP);
        for o in [500., 700., 770.] { assert_eq!(page_layout(o, Some(820.), Some(140.), true, false).cat, CatMode::Forced, "{o}"); }
    }

    #[test]
    fn the_column_never_jumps_while_resizing() {
        // The margins follow the pane smoothly, the outline open or not; only floating the outline
        // (too narrow beside it) lets the column back to the whole pane.
        for w in [CAT_MIN, 180., UNFOLD] {
            for pinned in [false, true] {
                let mut o = 400.;
                let mut last = page_layout(o, Some(820.), Some(w), pinned, false);
                while o < 2400. {
                    o += 0.5;
                    let l = page_layout(o, Some(820.), Some(w), pinned, false);
                    if l.cat == last.cat { assert!((l.ml - last.ml).abs() <= 0.5 && (l.mr - last.mr).abs() <= 0.5, "{w} {o}: {last:?} → {l:?}"); }
                    last = l;
                }
            }
        }
    }

    #[test]
    fn scaled_displays_centre_the_column_with_a_fixed_outline() {
        // Windows at 125% / 150% / 175%: panes of fractional logical width. The column stays
        // centred (beside the outline) and the outline keeps its own width, whatever share of the window that is.
        for scale in [1.25f32, 1.5, 1.75] {
            for phys in [1366., 1600., 1920., 2560., 3840.] {
                let o = phys / scale - 280.;
                for (max, w) in [(820., 140.), (1020., 236.5)] {
                    let l = page_layout(o, Some(max), Some(w), true, false);
                    let start = if matches!(l.cat, CatMode::Pinned(_)) { w + GAP - PAD } else { 0. };
                    assert!((l.ml - start - l.mr).abs() < 1e-3, "{scale} {phys}: {l:?}");
                    assert!(matches!(l.cat, CatMode::Pinned(x) if x == w) || l.cat == CatMode::Forced, "{scale} {phys}: {l:?}");
                }
            }
        }
    }

    #[test]
    fn full_width_narrows_for_the_outline_while_readable() {
        let l = page_layout(1200., None, Some(160.), true, false);
        assert_eq!((l.ml, l.mr, l.cat), (226., 66., CatMode::Pinned(160.)));
        assert_eq!(page_layout(700., None, Some(160.), true, false).cat, CatMode::Forced);
    }

    #[test]
    fn pinned_outline_clears_foldable_heading_handles_and_centres_column() {
        // Foldable heading handles reach 62pt left of the text column (`handle_dx`: -48 - 14).
        for (o, max) in [(1380., Some(820.)), (900., Some(820.)), (1200., None)] {
            let l = page_layout(o, max, Some(160.), true, false);
            assert_eq!(l.cat, CatMode::Pinned(160.));
            assert!(l.ml - 62. >= 160., "o={o} max={max:?}: handle at {} overlaps outline [0, 160]", l.ml - 62.);
            assert!((l.ml - 160. - l.mr).abs() < 1e-3, "o={o} max={max:?}: column not centred in [160, {o}]: {l:?}");
        }
    }

    #[test]
    fn widths_round_up_within_bounds() {
        assert_eq!(cat_width(30.), CAT_MIN);
        assert_eq!(cat_width(90.), 100.);
        assert_eq!(cat_width(141.), 160.);
        assert_eq!(cat_width(400.), UNFOLD);
    }

    /// #518: on the right, a full-width column gives up its right margin instead; a centred one stays.
    #[test]
    fn the_outline_can_sit_on_the_right() {
        let l = page_layout(1200., None, Some(160.), true, true);
        assert_eq!((l.ml, l.mr, l.content, l.cat), (66., 226., 908., CatMode::Pinned(160.)));
        let (a, b) = (page_layout(1380., Some(820.), Some(140.), true, true), page_layout(1380., Some(820.), Some(140.), true, false));
        assert_eq!((a.ml, a.mr, a.content, a.cat, a.right), (b.mr, b.ml, b.content, b.cat, true));
    }

    /// #781: in a narrow margin (`ml == PAD == 66`), a block handle (`-48..0` from `ml`, i.e. `[18, 60]`)
    /// overlaps the unpinned left outline button (`[18, 46]`), leaving the grip on `[46, 60]` clear;
    /// in a wide centred column (`ml == 280`) the two are far apart.
    #[test]
    fn unpinned_outline_button_detects_narrow_margin_handle_overlap() {
        let btn = unpinned_button_bounds(point(px(280.), px(48.)), size(px(620.), px(652.)), CAT_TOP, false);
        assert_eq!(btn, Bounds::new(point(px(298.), px(112.)), size(px(28.), px(24.))));
        let narrow = page_layout(620., None, Some(140.), false, false);
        let narrow_handle = Bounds::new(point(px(280. + narrow.ml - 48.), px(110.)), size(px(42.), px(26.)));
        assert!(narrow_handle.intersects(&btn));
        assert!(narrow_handle.right() >= btn.right() + px(12.), "grip side stays reachable");
        let wide = page_layout(1380., Some(820.), Some(140.), false, false);
        let wide_handle = Bounds::new(point(px(280. + wide.ml - 48.), px(110.)), size(px(42.), px(26.)));
        assert!(!wide_handle.intersects(&btn));
    }
}

#[cfg(test)]
mod unpinned_tests {
    use super::CatMode;
    use crate::editor::view::Editor;
    use crate::model::*;
    use gpui::{px, size, AppContext, Modifiers, TestAppContext};

    /// The folded outline's button draws, and the pointer on it shows its tooltip: it took two hover
    /// listeners (its own, clearing the block's handle, and its tooltip's), which GPUI refuses, so a
    /// build with debug assertions panicked on opening any page with headings and the outline folded
    /// (user report, 2026-12-21, in 三栏); a release build dropped the first.
    #[gpui::test]
    fn the_folded_outline_draws_and_its_button_takes_the_pointer(cx: &mut TestAppContext) {
        let blocks = vec![Block::new(BlockKind::Heading { level: 1, seq_auto: false }, RichText::plain("One")), Block::new(BlockKind::Text, RichText::plain("text")), Block::new(BlockKind::Heading { level: 2, seq_auto: false }, RichText::plain("Two"))];
        let doc = Document { title: RichText::plain("outline"), blocks, ..Default::default() };
        let (editor, mut vcx) = crate::design::kit::test_window(cx, move |window, cx| cx.new(|cx| Editor::new(doc, 0, None, window, cx)));
        vcx.simulate_resize(size(px(1300.), px(900.)));
        editor.update(&mut vcx, |ed, cx| ed.set_cat_pinned(false, cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| { window.refresh(); let a = window.draw(cx); a.clear(cx); });
        let pin = vcx.update(|_, cx| { let e = editor.read(cx); assert_eq!(e.layout.cat, CatMode::Unpinned); e.cat_pin_rect.get() });
        let pin = pin.expect("the folded outline's button is drawn");
        vcx.simulate_mouse_move(pin.center(), None, Modifiers::default());
        vcx.run_until_parked();
        assert!(vcx.update(|_, cx| editor.read(cx).hover.is_none()), "no block's handle under the button");
    }
}
