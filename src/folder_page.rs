//! A folder's page: the one-row header (`topbar`, folder_header.rs), then one level of the
//! tree as cards or a list, in the order 显示 picks. Dressed as 所有文档: a hairline list with quiet
//! hover fills, white cards and pills, native menus.

 
#[path = "thumb_style.rs"]
pub(crate) mod bs;
#[path = "thumb_text.rs"]
mod text_preview;
#[path = "folder_header.rs"]
pub(crate) mod header;
mod pictures;
mod masonry_page;
pub(crate) mod menus;
pub(crate) mod cards;
mod files;
use crate::l10n::display_title;
use crate::model::BlockKind;
use crate::search::doc_icon;
use crate::store::Entry;
use crate::pictures::picture;
use crate::theme::Theme;
use crate::ui::icon;
use gpui::{prelude::FluentBuilder, *};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
pub(crate) use crate::page_order::*;

/// A card's title steps this far right in 批量管理, past its checkbox (`geo.checkbox` and a gap).
pub(crate) const CHECK_ROOM: f32 = 24.;

/// The optional list columns (标题 is always shown).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Col {
    Modified,
    Created,
    Visited,
}

impl Col {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Col::Modified => "修改时间",
            Col::Created => "创建时间",
            Col::Visited => "最近访问",
        }
    }
    /// Its name in settings (`Settings::page_hidden_cols`).
    pub(crate) fn key(self) -> &'static str { match self { Col::Modified => "modified", Col::Created => "created", Col::Visited => "visited" } }
    /// The order this column sorts by.
    pub(crate) fn sort(self) -> Option<PageSort> {
        match self {
            Col::Modified => Some(PageSort::Modified),
            Col::Created => Some(PageSort::Created),
            Col::Visited => Some(PageSort::Visited),
        }
    }
}

/// The list's columns beside 标题.
pub(crate) const COLS: [Col; 3] = [Col::Modified, Col::Created, Col::Visited];

/// Bounded document trees retain formatting without retaining a whole long document.
type EquationNumbers = HashMap<crate::model::BlockId, u32>;
/// The 数据库 blocks' grids in miniature, by the preview block's id.
type Grids = HashMap<crate::model::BlockId, Rc<crate::table::still::Thumb>>;
/// `tables`: the 数据库 files the page shows (their rows drawn in the card), saved apart from the page.
/// `listed`: for a preview with a child-page list, the entries' generation and the card's own
/// stamp it was built against; the same pair needs no new look at the page's siblings.
pub(crate) struct ThumbContent { pub(crate) blocks: Vec<crate::model::Block>, pub(crate) eqnos: EquationNumbers, pub(crate) grids: Grids, pub(crate) has_subpages: bool, pub(crate) tables: Vec<String>, pub(crate) listed: (u64, u64) }
pub(crate) type Thumb = Rc<ThumbContent>;

/// The files of the 数据库 blocks in `blocks`, at any depth.
pub(crate) fn table_srcs(blocks: &[crate::model::Block], out: &mut Vec<String>) {
    for b in blocks {
        match &b.kind {
            BlockKind::DataTable(t) => out.push(t.src.clone()),
            BlockKind::Table(t) => for cell in t.rows.iter().flatten() { table_srcs(&cell.blocks, out) },
            _ => {}
        }
        table_srcs(&b.children, out);
    }
}

thread_local! {
    /// The top-level folder of the card being built: its 数据库 paths are relative to it, which on a
    /// phone holding several folders need not be the one of the document in front (`active_dir`).
    pub(crate) static CARD_ROOT: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
}
fn card_root() -> std::path::PathBuf { CARD_ROOT.with(|r| r.borrow().clone()).unwrap_or_else(crate::store::Store::active_dir) }

/// When the files in `srcs` (relative to the library) last changed, as one number; and
/// which of their card grids have come in (`card_grid`), so a preview drawn before its
/// grid was read is built again once it is.
pub(crate) fn tables_time(srcs: &[String]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = rustc_hash::FxHasher::default();
    if srcs.is_empty() { return h.finish() }
    let root = card_root();
    for s in srcs { modified(&root.join(s)).hash(&mut h); }
    GRIDS.with(|g| g.borrow().arrived).hash(&mut h);
    h.finish()
}

/// The 数据库 shown on cards, their grids' top-left (`Still`) read off the main thread: reading a
/// table of 30,000 records took 100-400 ms, in the frame that first drew its card. By file, table,
/// view and whether it sits in a page; kept while the file's time stays, with its laid-out marks.
pub(crate) type GridKey = (std::path::PathBuf, Option<String>, Option<String>, bool);
#[derive(Default)]
pub(crate) struct CardGrids {
    /// `None`: the file could not be read (asked again once its time changes); and when a card last
    /// asked for it: past `KEPT` grids the longest unasked goes.
    pub(crate) done: HashMap<GridKey, (Option<std::time::SystemTime>, Option<Rc<crate::table::still::Thumb>>, web_time::Instant)>,
    /// Asked for this frame, not yet being read.
    pub(crate) asked: Vec<(GridKey, fdl_core::table::TableRef, Option<std::time::SystemTime>, std::path::PathBuf)>,
    pub(crate) reading: std::collections::HashSet<GridKey>,
    /// Grids come in so far, for `tables_time`.
    pub(crate) arrived: u64,
}
thread_local! { pub(crate) static GRIDS: std::cell::RefCell<CardGrids> = Default::default(); }
pub(crate) const KEPT: usize = 128;

/// Reads the grids `card_grid` was asked for this frame on the background executor (the file, its
/// view run, cut to what a card shows), and draws `T` again as each comes in; the main thread only
/// lays the cut copy out.
pub(crate) fn fetch_card_grids<T: 'static>(cx: &mut Context<T>) {
    let asked = GRIDS.with(|g| { let mut g = g.borrow_mut(); let asked = std::mem::take(&mut g.asked); for (k, _, _, _) in &asked { g.reading.insert(k.clone()); } asked });
    let (rows, width) = crate::table::still::Thumb::room();
    for (key, r, time, root) in asked {
        let read = cx.background_executor().spawn({ let r = r.clone(); async move { let _s = crate::devtools::span("card-grid-read"); fdl_core::table::block_still(&root, &r, rows, width) } });
        cx.spawn(async move |this, cx| {
            let still = read.await;
            GRIDS.with(|g| {
                let mut g = g.borrow_mut();
                g.reading.remove(&key);
                let thumb = still.map(|s| crate::table::still::Thumb::new(s, &r, key.3));
                if g.done.len() >= KEPT && !g.done.contains_key(&key) && let Some(old) = g.done.iter().min_by_key(|(_, (_, _, used))| *used).map(|(k, _)| k.clone()) { g.done.remove(&old); }
                g.done.insert(key, (time, thumb, web_time::Instant::now()));
                g.arrived += 1;
            });
            let _ = this.update(cx, |_, cx| cx.notify());
        }).detach();
    }
}

/// A card's grid of the 数据库 `r` (`inline`: a block in a page), or none while it is read
/// (`fetch_card_grids`); a grid of an older file time stands in meanwhile.
pub(crate) fn card_grid(r: &fdl_core::table::TableRef, inline: bool) -> Option<Rc<crate::table::still::Thumb>> {
    let root = card_root();
    let path = fdl_core::library_paths::source_in(&root, &r.src);
    let time = modified(&path);
    let key = (path, r.table.clone(), r.view.clone(), inline);
    GRIDS.with(|g| {
        let mut g = g.borrow_mut();
        let have = g.done.get_mut(&key).map(|(t, grid, used)| { *used = web_time::Instant::now(); (*t == time, grid.clone()) });
        if have.as_ref().is_none_or(|(fresh, _)| !fresh) && !g.reading.contains(&key) && !g.asked.iter().any(|(k, _, _, _)| *k == key) {
            g.asked.push((key, r.clone(), time, root));
        }
        have.and_then(|(_, grid)| grid)
    })
}

/// When `path` last changed, asked of the disk at most every 2 s: every card is drawn each
/// frame (a folder card's hover, a scroll), and a frame waiting on the disk drops.
pub(crate) fn modified(path: &std::path::Path) -> Option<std::time::SystemTime> {
    thread_local! { static SEEN: std::cell::RefCell<HashMap<std::path::PathBuf, (web_time::Instant, Option<std::time::SystemTime>)>> = Default::default(); }
    SEEN.with(|seen| {
        let mut seen = seen.borrow_mut();
        let now = web_time::Instant::now();
        if let Some((at, t)) = seen.get(path) && now.duration_since(*at) < std::time::Duration::from_secs(2) { return *t }
        if seen.len() > 4096 { seen.retain(|_, (at, _)| now.duration_since(*at) < std::time::Duration::from_secs(2)); }
        let t = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        seen.insert(path.to_path_buf(), (now, t));
        t
    })
}

pub(crate) fn has_subpage_list(blocks: &[crate::model::Block]) -> bool {
    blocks.iter().any(|b| match &b.kind {
        BlockKind::SubPageList => true,
        BlockKind::Table(t) => t.rows.iter().any(|row| row.iter().any(|cell| has_subpage_list(&cell.blocks))),
        _ => has_subpage_list(&b.children),
    })
}

pub(crate) fn thumb_blocks(blocks: &[crate::model::Block], budget: &mut usize, depth: usize, numbers: &EquationNumbers, eqnos: &mut EquationNumbers, grids: &mut Grids) -> Vec<crate::model::Block> {
    if depth > 8 { return vec![]; }
    let mut out = vec![];
    let mut sequence = 0;
    for b in blocks {
        if *budget == 0 { break; }
        *budget -= 1;
        let end = b.text.text.char_indices().nth(600).map_or(b.text.text.len(), |(i, _)| i);
        // A table owns its cell trees inside the kind, so bound those before cloning.
        let kind = match &b.kind {
            BlockKind::Table(t) => {
                let nr = t.rows.len().min(6); let nc = t.col_widths.len().min(6);
                let rows = t.rows.iter().take(nr).enumerate().map(|(r, row)| row.iter().take(nc).enumerate().map(|(c, cell)| {
                    crate::model::TableCell { blocks: thumb_blocks(&cell.blocks, budget, depth + 1, numbers, eqnos, grids), bg: cell.bg.clone(), valign: cell.valign.clone(),
                        colspan: cell.colspan.min((nc - c) as u32), rowspan: cell.rowspan.min((nr - r) as u32) }
                }).collect()).collect();
                BlockKind::Table(crate::model::Table { col_widths: t.col_widths.iter().take(nc).copied().collect(), header_rows: t.header_rows.min(nr), header_col: t.header_col, caption: t.caption.clone(), rows, nowrap: (0..nc).map(|c| t.nowrap(c)).collect() })
            }
            BlockKind::Image { src, width, height, .. } => {
                let mut kind = b.kind.clone();
                // The file and missing dimensions found once per cached thumbnail, not each frame:
                // finding the file asks the disk (`moved_asset`), which a frame must not wait on.
                let path = fdl_core::library_paths::image_path_in(&card_root(), src);
                let dimensions = path.as_deref().and_then(crate::pictures::shown_dims);
                let (iw, ih) = dimensions.map(|(w, h)| (w.max(1) as f32, h.max(1) as f32)).unwrap_or((690., 460.));
                let w = width.unwrap_or_else(|| height.map(|h| h * iw / ih).unwrap_or(iw)).max(1.);
                let h = height.unwrap_or(w * ih / iw).max(1.);
                // No wider than the page: a 1536 px picture would otherwise reserve its full height below a narrower drawing.
                let (w, h) = if w > 690. { (690., h * 690. / w) } else { (w, h) };
                if let BlockKind::Image { src, width, height, .. } = &mut kind {
                    *src = path.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(); *width = Some(w); *height = Some(h);
                }
                kind
            }
            BlockKind::Raw { tag, .. } => BlockKind::Raw { tag: tag.clone(), xml: String::new() },
            // A 画板's pictures, found in the card's top-level folder now: drawn later, they were
            // looked for in the one in front (`active_dir`) and stayed placeholders.
            BlockKind::Board(bd) if bd.files.values().any(|f| f.path.is_some()) => {
                let root = card_root();
                let mut board = (**bd).clone();
                for f in board.files.values_mut() {
                    if let Some(p) = f.path.as_deref().and_then(|s| fdl_core::library_paths::image_path_in(&root, s)) { f.path = Some(p.to_string_lossy().into_owned()); }
                }
                BlockKind::Board(std::sync::Arc::new(board))
            }
            kind => kind.clone(),
        };
        let text = b.text.slice(0..end);
        let mut preview = crate::model::RichText::default();
        for (range, marks) in text.spans() {
            let mut marks = marks.clone();
            if marks.inline.as_ref().is_some_and(|i| i.equation().is_some()) {
                preview.push(&text.text[range], marks);
                continue;
            }
            let label = marks.inline.as_ref().map(|inline| match &inline.kind {
                crate::model::InlineKind::Equation(_) => unreachable!(),
                crate::model::InlineKind::File(file) => file.name.clone(),
                crate::model::InlineKind::Button(button) => button.text.clone(),
                crate::model::InlineKind::Reminder(reminder) => crate::editor::reminder::reminder_label(reminder, " "),
                crate::model::InlineKind::DocLink(doc) => display_title(&doc.title).to_string(),
                crate::model::InlineKind::Footnote(id) => format!("[{id}]"),
                crate::model::InlineKind::Other { tag } => tag.clone(),
            }).map(|label| label.chars().take(160).collect::<String>());
            if let Some(inline) = &marks.inline { match &inline.kind {
                crate::model::InlineKind::Equation(_) => {},
                crate::model::InlineKind::Button(_) => marks.bold = true,
                crate::model::InlineKind::DocLink(_) | crate::model::InlineKind::File(_) => marks.link = Some(String::new()),
                _ => {},
            } }
            marks.inline = None;
            preview.push(&text.text[range].replace('\u{fffc}', label.as_deref().unwrap_or("")), marks);
        }
        let mut copy = crate::model::Block::new(kind, preview);
        if let Some(n) = numbers.get(&b.id) { eqnos.insert(copy.id, *n); }
        // a 数据库 in a page: the top-left of its grid, once read (the card is built again when it comes in or its file changes)
        if let BlockKind::DataTable(r) = &b.kind && let Some(g) = card_grid(r, true) { grids.insert(copy.id, g); }
        if let BlockKind::Ordered { seq } = &mut copy.kind { sequence = seq.unwrap_or(sequence + 1); *seq = Some(sequence); } else { sequence = 0; }
        copy.bg = b.bg.clone(); copy.align = b.align;
        copy.children = thumb_blocks(&b.children, budget, depth + 1, numbers, eqnos, grids);
        out.push(copy);
    }
    out
}

/// A 数据库 in a page's card is drawn no taller than the tallest card (`render_page_grid`).
pub(crate) const GRID_ROOM: f32 = 420.;

/// Folder page cards decode pictures at this share of the size they are drawn:
/// a card is small and glanced at, so a softer picture costs nothing.
const THUMB: f32 = 0.75;

/// Long edge drawn for a picture `w` wide with this width / height `ratio`.
fn thumb_long(w: f32, ratio: f32) -> f32 { (if ratio >= 1. { w } else { w / ratio }) * THUMB }

pub(crate) fn thumb_block(b: &crate::model::Block, depth: usize, ink: Option<Hsla>, quote: bool, th: &ThumbContent) -> AnyElement {
    thumb_block_in(b, depth, ink, quote, false, 0, th)
}

/// The text colour of block `b` as the editor gives it (`spec_for`): the body ink, a heading's or a
/// quote's own colour from the theme, a callout's text colour (`ink`) over them, a done to-do's last.
fn thumb_spec(b: &crate::model::Block, ink: Option<Hsla>, quote: bool) -> crate::rich_text::text::TextSpec {
    use crate::editor_theme::{self as theme, Theme};
    let mut spec = crate::rich_text::text::TextSpec::body();
    if let BlockKind::Heading { level, .. } = b.kind && let Some(c) = theme::heading_color(level) { spec.color = c; }
    spec.dim_marks = quote;
    if quote && !crate::prefs::feishu() {
        if let Some(c) = theme::style().color("quote.color") { spec.color = c; }
        spec.italic = theme::style().flag("quote.italic");
    }
    if let Some(c) = ink { spec.color = c; }
    if let BlockKind::Todo { done: true } = b.kind { spec.color = Theme::todo_done(); spec.strike_all = crate::prefs::feishu() || theme::style().flag("done.strike"); }
    spec
}

/// A card's text runs, coloured by the editor's own rule (`text::run_colors`): a note reads in the
/// same colours in its card as open, whatever the theme, light or dark; the card only draws it smaller.
fn thumb_runs(b: &crate::model::Block, spec: &crate::rich_text::text::TextSpec) -> Vec<TextRun> {
    use crate::editor_theme as theme;
    let s = bs::scale();
    b.text.runs.iter().map(|r| {
        let mut f = font(if r.marks.code { theme::MONO_FONT } else { theme::ui_family() });
        f.weight = if r.marks.bold { FontWeight::BOLD } else { bs::weight(&b.kind) };
        if r.marks.italic || spec.italic { f.style = FontStyle::Italic; }
        let (ink, mark) = crate::rich_text::text::run_colors(spec, &r.marks);
        TextRun { len: r.len, font: f, color: ink,
            background_color: mark.or_else(|| r.marks.code.then(bs::code_surface)),
            underline: (r.marks.underline || r.marks.link.is_some()).then_some(UnderlineStyle { thickness: px(s), color: None, wavy: false }),
            strikethrough: (r.marks.strike || spec.strike_all).then_some(StrikethroughStyle { thickness: px(s), color: None }) }
    }).collect()
}

fn thumb_block_in(b: &crate::model::Block, depth: usize, ink: Option<Hsla>, quote: bool, cell: bool, list_depth: usize, th: &ThumbContent) -> AnyElement {
    // The note's colours are the document theme's, as in the editor, not the window chrome's.
    use crate::editor_theme::{self as theme, Theme, craft};
    let s = bs::scale();
    let metrics = bs::typography(&b.kind);
    let (font_size, line_height) = if cell && !matches!(b.kind, BlockKind::Heading { .. } | BlockKind::Code { .. }) { (14., 22.) } else { (metrics.size, metrics.line_height) };
    // A heading no bigger than the card's title: its line shrinks with it.
    let shrink = if matches!(b.kind, BlockKind::Heading { .. }) { (bs::HEADING_MAX / (font_size * s)).min(1.) } else { 1. };
    let spec = thumb_spec(b, ink, quote);
    let color = spec.color;
    let mut node = div().w_full().min_w_0().flex_none().flex().flex_col()
        .text_size(px(font_size * s * shrink)).line_height(px(line_height * s * shrink)).text_color(color)
        .when(b.kind.has_text(), |d| d.min_h(px(line_height * s * shrink)));
    if let Some(bg) = b.bg.as_ref().and_then(|c| theme::block_bg(&c.0)) { node = node.rounded(px(6. * s)).bg(bs::display_fill(bg)); }
    match &b.kind {
        BlockKind::Image { src, width, height, caption, .. } => {
            // `thumb_blocks` put the file found in `src` ("" when there is none).
            let path = (!src.is_empty()).then(|| std::path::PathBuf::from(src.to_string()));
            let ratio = width.unwrap_or(690.).max(1.) / height.unwrap_or(460.).max(1.);
            node = match b.align { crate::model::Align::Left | crate::model::Align::Justify => node.items_start(), crate::model::Align::Center => node.items_center(), crate::model::Align::Right => node.items_end() };
            // Reserve the proportional height at the available width before loading.
            let media = div().relative().flex_none().w_full().max_w_full().overflow_hidden().when_some(*width, |d, w| d.w(px(w * s)))
                .map(|mut d| { d.style().aspect_ratio = Some(ratio); d });
            node = node.child(if let Some(path) = path {
                // The web demo fetches pictures on first use: an empty frame until then.
                if fdl_core::vfs::pending(&path) { media.into_any_element() } else {
                media.child(picture(&path, thumb_long(width.unwrap_or(690.).min(690.), ratio) * s).absolute().inset_0().size_full().min_w_0().min_h_0().rounded(px(bs::RADIUS * s)).object_fit(ObjectFit::Contain)).into_any_element() }
            } else {
                media.rounded(px(bs::RADIUS * s)).bg(bs::code_surface()).flex().items_center().justify_center().child(icon("image-broken", 24. * s, Theme::text_disabled())).into_any_element()
            });
            return node.when_some(caption.as_ref().filter(|c| !c.is_empty()), |d, caption| d.child(div().w_full().max_w_full().when_some(*width, |d, w| d.w(px(w * s))).mt(px(6. * s)).text_size(px(13. * s)).line_height(px(20. * s)).text_color(Theme::text_caption()).text_center().child(caption.clone()))).into_any_element();
        }
        BlockKind::Divider => return node.h(px(25. * s)).justify_center().child(div().h(px(s)).w_full().bg(Theme::line_divider())).into_any_element(),
        BlockKind::Grid => node = node.flex_row().gap(px(20. * s)),
        BlockKind::Column { .. } => node = node.flex_1(),
        BlockKind::Quote => node = node.relative().py(px(bs::QUOTE_PAD * s)).pl(px(bs::QUOTE_INSET * s))
            .child(div().absolute().left_0().top_0().bottom_0().w(px(bs::QUOTE_BAR * s)).rounded_full().bg(Theme::quote_bar())),
        BlockKind::Callout { emoji, bg, border, text_color, .. } => {
            let tc = text_color.as_ref().and_then(|c| theme::text_color(&c.0)).or(ink);
            let mut body = div().flex_1().min_w_0().flex().flex_col();
            if depth < 8 { for (i, child) in b.children.iter().enumerate() {
                let gap = if i == 0 { 0. } else { bs::gap(&b.children[i - 1].kind).1.max(bs::gap(&child.kind).0) };
                body = body.child(div().mt(px(gap * s)).child(thumb_block_in(child, depth + 1, tc, quote, cell, list_depth, th)));
            } }
            let first_line = b.children.first().map(|b| bs::typography(&b.kind).line_height).unwrap_or(theme::body_line());
            // the editor's fill and rim when the callout names none (render.rs)
            let fill = bg.as_ref().and_then(|c| theme::callout_bg(&c.0)).unwrap_or(theme::c(craft::O50));
            let rim = border.as_ref().and_then(|c| theme::callout_border(&c.0)).unwrap_or(theme::c(craft::O200));
            return node.relative().p(px(bs::INSET * s)).rounded(px(bs::CALLOUT_RADIUS * s)).border(px(s)).border_color(rim).bg(fill)
                .child(div().flex().gap(px(bs::ICON_GAP * s)).child(div().size(px(bs::ICON * s)).mt(px((first_line - bs::ICON) / 2. * s)).text_size(px(20. * s)).line_height(px(22. * s)).flex_none().child(emoji.clone())).child(body)).into_any_element();
        }
        BlockKind::Code { lang, caption, wrap, .. } => {
            node = node.rounded(px(bs::RADIUS * s)).border(px(s)).border_color(Theme::line_border()).bg(bs::code_surface()).font_family(theme::MONO_FONT)
                .child(div().h(px(bs::CODE_HEADER * s)).pl(px(28. * s)).pr(px(8. * s)).rounded_t(px((bs::RADIUS - 1.) * s)).bg(bs::code_header()).flex().items_center().font_family(theme::ui_family()).text_size(px(13. * s)).text_color(Theme::text_caption()).child(crate::editor::code_name(caption.as_deref(), lang)));
            let spans = crate::highlight::spans(lang, &b.text.text);
            let mut body = div().pt(px(14. * s)).pb(px(18. * s)).pr(px(20. * s)).flex().flex_col();
            let mut off = 0;
            for (i, line) in b.text.text.split('\n').enumerate() {
                let end = off + line.len();
                let mut cuts = vec![off, end];
                for (r, _, _) in &spans {
                    if r.start > off && r.start < end { cuts.push(r.start); }
                    if r.end > off && r.end < end { cuts.push(r.end); }
                }
                cuts.sort_unstable(); cuts.dedup();
                let runs = cuts.windows(2).map(|r| {
                    let h = spans.iter().find(|(h, _, _)| h.start <= r[0] && r[1] <= h.end);
                    let mut f = font(theme::MONO_FONT); if h.is_some_and(|(_, _, it)| *it) { f.style = FontStyle::Italic; }
                    TextRun { len: r[1] - r[0], font: f, color: h.map_or(Theme::text_code(), |(_, c, _)| *c), background_color: None, underline: None, strikethrough: None }
                }).collect::<Vec<_>>();
                body = body.child(div().flex().items_start()
                    .child(div().w(px(bs::CODE_GUTTER * s)).mr(px(bs::CODE_GAP * s)).flex_none().text_right().text_color(Theme::text_caption()).child((i + 1).to_string()))
                    .child(div().min_w_0().flex_1().overflow_hidden().when(!*wrap, |d| d.whitespace_nowrap()).child(if line.is_empty() { StyledText::new(" ") } else { StyledText::new(line.to_string()).with_runs(runs) })));
                off = end + 1;
            }
            return node.child(body).into_any_element();
        }
        BlockKind::Table(table) => {
            let widths: Vec<f32> = table.col_widths.iter().map(|w| w * s).collect();
            let mut table_el = div().grid().grid_col_widths(widths.clone()).w(px(widths.iter().sum())).max_w_full();
            for (r, c, value) in table.cells() {
                let (rs, cs) = (value.rowspan as usize, value.colspan as usize);
                let header = r < table.header_rows || (table.header_col && c == 0);
                let mut col = div().min_w_0().flex().flex_col().row_start(r as i16 + 1).row_end((r + rs) as i16 + 1).col_start(c as i16 + 1).col_end((c + cs) as i16 + 1)
                    .p(px(8. * s)).border_r(px(s)).border_b(px(s)).when(r == 0, |d| d.border_t(px(s))).when(c == 0, |d| d.border_l(px(s))).border_color(bs::table_line())
                    .when(header, |d| d.bg(Theme::table_header())).when_some(value.bg.as_ref().and_then(|c| theme::block_bg(&c.0)), |d, c| d.bg(bs::display_fill(c)))
                    .map(|d| match value.valign.as_deref() { Some("middle") => d.justify_center(), Some("bottom") => d.justify_end(), _ => d });
                for (i, child) in value.blocks.iter().enumerate() {
                    let gap = if i == 0 { 0. } else { bs::gap(&value.blocks[i - 1].kind).1.min(6.).max(bs::gap(&child.kind).0.min(8.)) };
                    col = col.child(div().mt(px(gap * s)).child(thumb_block_in(child, depth + 1, ink, quote, true, 0, th)));
                }
                table_el = table_el.child(col);
            }
            return node.child(table_el).into_any_element();
        }
        BlockKind::File(f) => return node.p(px(12. * s)).rounded(px(bs::RADIUS * s)).border(px(s)).border_color(Theme::line_border()).bg(bs::code_surface()).flex_row().items_center().gap(px(12. * s))
            .child(icon("file-text", 30. * s, Theme::icon())).child(div().flex_1().min_w_0().text_size(px(15. * s)).font_weight(FontWeight::MEDIUM).child(f.name.clone())).into_any_element(),
        BlockKind::Html(_) => return node.child(icon("code", 18. * s, Theme::icon())).into_any_element(),
        BlockKind::Countdown(c) => {
            let left = c.remaining(crate::time::now_ms());
            let color = u32::from_str_radix(c.color.trim_start_matches('#'), 16).map(theme::c).unwrap_or(Theme::primary_500());
            let mut ink = bs::display_ink(color); ink.l = ink.l.min(0.38);
            let mut row = div().flex().justify_center().gap(px(16. * s));
            for (i, value) in [left / 86400, left / 3600 % 24, left / 60 % 60, left % 60].into_iter().enumerate() {
                row = row.child(div().flex().flex_col().items_center().child(div().size(px(52. * s)).rounded(px(8. * s)).bg(bs::highlight(color)).flex().items_center().justify_center().font_family(theme::MONO_FONT).font_weight(FontWeight::MEDIUM).text_size(px(26. * s)).text_color(ink).child(format!("{value:02}")))
                    .child(div().mt(px(4. * s)).text_size(px(14. * s)).line_height(px(20. * s)).text_color(Theme::text_caption()).child([crate::l10n::text("天"), crate::l10n::text("时"), crate::l10n::text("分"), crate::l10n::text("秒")][i])));
            }
            return node.py(px(18. * s)).rounded(px(bs::RADIUS * s)).border(px(s)).border_color(Theme::line_border()).bg(bs::code_surface()).child(row).into_any_element();
        }
        BlockKind::SubPageList => {
            node = node.p(px(8. * s)).rounded(px(bs::RADIUS * s)).border(px(s)).border_color(Theme::line_border()).bg(Theme::bg_overlay());
            if b.children.is_empty() { return node.h(px(96. * s)).justify_center().text_center().text_color(Theme::text_caption()).child(crate::l10n::text("目录下暂无子页面")).into_any_element(); }
            for child in &b.children { node = node.child(div().py(px(9. * s)).px(px(6. * s)).flex().items_start().gap(px(6. * s)).child(icon("doc", 16. * s, Theme::icon())).child(div().flex_1().min_w_0().font_weight(FontWeight::MEDIUM).child(child.text.text.clone()))); }
            return node.into_any_element();
        }
        // a 画板 block: its board fit into the block's box (painters cached by board version)
        BlockKind::Board(bd) => {
            let board = bd.clone();
            return node.h(px(bd.height * s)).rounded(px(8. * s)).border(px(s)).border_color(Theme::line_border()).bg(crate::board::render::canvas_color(bd)).overflow_hidden()
                .child(canvas(|_, _, _| {}, move |bounds, _, window, cx| crate::board::render::paint_card(&board, bounds, window, cx)).size_full()).into_any_element();
        }
        // a 数据库: its grid as it shows, cut at the tallest card
        BlockKind::DataTable(_) => return node.children(th.grids.get(&b.id).map(|g| g.element(s, GRID_ROOM))).into_any_element(),
        BlockKind::Raw { tag, .. } => return node.p(px(8. * s)).rounded(px(8. * s)).bg(Theme::bg_overlay()).text_color(Theme::text_caption()).child(crate::localized_format!("<{tag}> 已保留的内容", "<{tag}> Preserved content")).into_any_element(),
        _ => {}
    }
    if b.kind.has_text() {
        let runs = thumb_runs(b, &spec);
        let marker = match b.kind {
            BlockKind::Bullet => Some(div().w(px(24. * s)).h(px(line_height * s)).pl(px(4. * s)).flex_none().flex().items_center().child(match list_depth % 3 {
                0 => div().size(px(5.5 * s)).rounded_full().bg(Theme::text_caption()),
                1 => div().size(px(5.5 * s)).rounded_full().border(px(s)).border_color(Theme::text_caption()),
                _ => div().size(px(5. * s)).bg(Theme::text_caption()),
            }).into_any_element()),
            BlockKind::Ordered { seq } => Some(div().min_w(px(18. * s)).mr(px(6. * s)).flex_none().text_color(Theme::text_caption()).child(fdl_core::editor::core::ordered_marker(seq.unwrap_or(1), list_depth)).into_any_element()),
            BlockKind::Todo { done } => Some(div().w(px(24. * s)).h(px(line_height * s)).flex_none().flex().items_center().child(div().size(px(16. * s)).rounded(px(4. * s)).border(px(s)).border_color(if done { Theme::primary_500() } else { Theme::text_disabled() }).bg(if done { Theme::primary_500() } else { Theme::bg_body() }).flex().items_center().justify_center().when(done, |d| d.child(icon("todo-check", 12. * s, gpui::white())))).into_any_element()),
            _ => None,
        };
        let text = if b.text.runs.iter().any(|r| r.marks.inline.as_ref().is_some_and(|i| i.equation().is_some())) {
            text_preview::PreviewText { text: b.text.clone(), runs, size: font_size * s, line_height: line_height * s, align: b.align, eq_counter: th.eqnos.get(&b.id).copied().unwrap_or(0) }.into_any_element()
        } else { StyledText::new(b.text.text.clone()).with_runs(runs).into_any_element() };
        node = node.child(div().flex().items_start().children(marker).child(div().min_w_0().flex_1().map(|d| match b.align { crate::model::Align::Center => d.text_center(), crate::model::Align::Right => d.text_right(), _ => d }).child(text)));
    }
    if depth < 8 { for (i, child) in b.children.iter().enumerate() {
        let nested = b.kind.nests();
        let gap = if i == 0 { if nested { 8. } else { 0. } } else { bs::gap(&b.children[i - 1].kind).1.max(bs::gap(&child.kind).0) };
        node = node.child(div().min_w_0().when(!matches!(b.kind, BlockKind::Grid), |d| d.mt(px(gap * s)))
            .when(nested, |d| d.pl(px(25. * s)))
            .when(matches!(b.kind, BlockKind::Grid), |d| d.flex().w_0().map(|mut d| { d.style().flex_grow = Some(match child.kind { BlockKind::Column { ratio } => ratio, _ => 1. }); d }))
            .child(thumb_block_in(child, depth + 1, ink, quote || matches!(b.kind, BlockKind::Quote), cell, list_depth + usize::from(nested), th)));
    } }
    node.into_any_element()
}


/// A sort as `Settings::folder_sorts` saves it.
fn saved_sort(spec: SortSpec) -> crate::store::FolderSort {
    crate::store::FolderSort { sort: Some(spec.field.key().to_string()), dir: Some(spec.dir.key().to_string()) }
}

thread_local! {
    /// Where a folder menu's 排序 row (文件夹级排序) and its submenu were last painted: the submenu
    /// levels with the row, and a click in the submenu is not one outside the menu.
    pub(crate) static SORT_ROW: std::cell::Cell<Option<Bounds<Pixels>>> = const { std::cell::Cell::new(None) };
    pub(crate) static SORT_SUB: std::cell::Cell<Option<Bounds<Pixels>>> = const { std::cell::Cell::new(None) };
}

/// A click at `p` lands in the open 排序 submenu: its menu's `on_mouse_down_out` leaves the menu open.
pub(crate) fn in_sort_sub(p: Point<Pixels>) -> bool { SORT_SUB.with(|s| s.get()).is_some_and(|b| b.contains(&p)) }

type UsedPictures = HashMap<Vec<std::path::PathBuf>, std::sync::Arc<std::collections::HashSet<std::path::PathBuf>>>;

pub struct FolderPage {
    picture_refs: Rc<RefCell<UsedPictures>>,
    pub grid: bool,
    /// The list's time columns turned off (#536: a list of titles alone).
    pub hidden_cols: Vec<Col>,
    /// The grid and phone cards: a preview not built yet is queued here and built between frames
    /// (`pump_thumbs`), not in the frame that scrolls it into view.
    pub(crate) thumb_queue: RefCell<Vec<(Entry, u64)>>,
    pub(crate) thumb_deferred: std::cell::Cell<bool>,
    /// Documents that could not be read (still in iCloud, mid-write) and when: asked for again a little later, not every frame.
    pub(crate) thumb_failed: RefCell<HashMap<String, web_time::Instant>>,
    pub(crate) thumb_task: Option<Task<()>>,
    pub(crate) folder_grid_scroll: UniformListScrollHandle,
    pub(crate) folder_list_scroll: UniformListScrollHandle,

    pub(crate) grid_scrollbar: Rc<crate::design::ScrollBar>,
    pub(crate) list_scrollbar: Rc<crate::design::ScrollBar>,
    pub(crate) sort: PageSort,
    pub(crate) sort_dir: SortDir,
    pub(crate) folders_first: bool,
    pub(crate) new_first: bool,
    /// 文件夹级排序 (from `settings.folder_sorts`): a folder's own field and direction.
    /// A new map on every change, so the sidebar's row cache can tell by the `Rc` alone.
    pub(crate) overrides: Rc<FolderSorts>,
    /// `settings.folder_sorts` as saved, written back as it is but for the folders set here: an
    /// entry a newer build wrote (an order this one does not know) stays.
    pub(crate) saved_sorts: HashMap<String, crate::store::FolderSort>,
    /// 显示's 仅此文件夹 submenu is open.
    pub sort_sub: bool,
    /// A phone: the folder whose own sort is in a sheet (`folder_sort_sheet`).
    pub(crate) sort_sheet: Option<String>,
    /// The header's 显示 menu (view and sort) is open.
    pub view_menu: bool,
    /// The sidebar header's 排序 menu (the global order), open: its button's bounds (`hang`).
    pub(crate) sort_menu: Option<Bounds<Pixels>>,
    pub(crate) thumbs: RefCell<HashMap<String, (u64, Thumb, web_time::Instant)>>,
    /// Last-frame bounds of the controls the popovers hang from.
    anchors: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    /// Folder cards and dragging into them (`folder_card.rs`).
    pub(crate) folders: crate::folder_card::FolderCards,
    /// The level last shown, kept while the entries (`Level::key`: their
    /// `generation`) and the order stay as they were:
    /// copying and sorting a folder of 3,000 notes took most of a frame.
    pub(crate) level: RefCell<Option<Level>>,
    /// The list row under the pointer (its element id), so the hairlines on
    /// both sides of it hide (`ui::row_line`); the trash list shares it.
    pub(crate) list_hover: Option<SharedString>,
    /// 瀑布流 (`masonry`): its scroll, springs, pictures and viewer.
    pub(crate) masonry: Rc<crate::masonry::Masonry>,
    /// The Word, Excel and other files of the folder shown (`files`).
    files: RefCell<files::Files>,
}

pub(crate) struct Level { pub(crate) key: (u64, u64), pub(crate) parent: Option<String>, pub(crate) order: Order, pub(crate) entries: Rc<Vec<Entry>> }

impl Default for FolderPage {
    fn default() -> Self {
        FolderPage {
            grid: true,
            hidden_cols: vec![],
            picture_refs: Default::default(),
            thumb_queue: Default::default(),
            thumb_deferred: Default::default(),
            thumb_failed: Default::default(),
            thumb_task: None,
            folder_grid_scroll: Default::default(),
            folder_list_scroll: Default::default(),
            // both run down to the window's bottom corner
            grid_scrollbar: Rc::new(crate::design::ScrollBar::corners(0., crate::design::scroll::WINDOW_R)),
            list_scrollbar: Rc::new(crate::design::ScrollBar::corners(0., crate::design::scroll::WINDOW_R)),
            // Manual: the sidebar's order (`Meta::place`), so both lists read the same.
            sort: PageSort::Manual,
            sort_dir: SortDir::Desc,
            // 文件夹优先 by default, as Windows lists them; `load_page_view` reads what was saved.
            folders_first: true,
            new_first: false,
            overrides: Default::default(),
            saved_sorts: Default::default(),
            sort_sub: false,
            sort_sheet: None,
            view_menu: false,
            sort_menu: None,
            thumbs: Default::default(),
            anchors: Default::default(),
            folders: Default::default(),
            level: Default::default(),
            list_hover: None,
            masonry: Default::default(),
            files: Default::default(),
        }
    }
}

impl FolderPage {
    /// One level of the tree as a folder's page shows it, from the window's rows: the level last
    /// shown while the rows, the visits held and the order stay as they were.
    /// Cards show no body, links or reminders: the entries come without them (`tree::face`).
    pub(crate) fn level_entries(&self, entries: &crate::entries::Entries, parent: Option<&str>) -> Rc<Vec<Entry>> {
        let (key, order) = ((entries.generation(), held_generation()), self.effective_order(parent, entries));
        let mut level = self.level.borrow_mut();
        if let Some(l) = level.as_ref().filter(|l| l.key == key && l.order == order && l.parent.as_deref() == parent) { return l.entries.clone(); }
        let rows = shared_level(&entries.shared(), parent, order);
        *level = Some(Level { key, parent: parent.map(str::to_string), order, entries: rows.clone() });
        rows
    }

    /// 手动排序: the sidebar's own order, one for every folder.
    pub(crate) fn manual(&self) -> bool { self.sort == PageSort::Manual }

    /// The page back at its top: the grid, the list and the 瀑布流.
    pub(crate) fn reset_scroll(&self) {
        self.folder_grid_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.folder_list_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.masonry.scroll.set_offset(point(px(0.), px(0.)));
    }

    /// The view and sort order as remembered (`settings.json`).
    pub(crate) fn load_view(&mut self, s: crate::store::Settings) {
        self.grid = grid_of(&s);
        self.hidden_cols = COLS.into_iter().filter(|c| s.page_hidden_cols.iter().any(|k| k == c.key())).collect();
        self.folders_first = s.page_folders_first.unwrap_or(true);
        self.new_first = s.page_new_first;
        // Never set: 手动排序, the sidebar's own order; one picked stays as it was saved.
        self.sort = s.page_sort.as_deref().map(PageSort::of).unwrap_or(PageSort::Manual);
        release_visits(None);
        // Settings from before directions existed keep the order they used to show.
        self.sort_dir = s.page_sort_dir.as_deref().map(SortDir::of).unwrap_or_else(|| self.sort.default_dir());
        // 文件夹级排序: unknown orders are not used, and they and stale folder ids are saved back as they were.
        self.overrides = Rc::new(parse_folder_sorts(&s.folder_sorts));
        self.saved_sorts = s.folder_sorts;
    }

    /// The view and sort order written into `s`, to remember.
    pub(crate) fn save_view(&self, s: &mut crate::store::Settings) {
        s.page_folders_first = Some(self.folders_first);
        s.page_new_first = self.new_first;
        s.page_phone_list = false;
        s.page_hidden_cols = self.hidden_cols.iter().map(|c| c.key().to_string()).collect();
        (s.page_list, s.page_sort) = (!self.grid, Some(self.sort.key().to_string()));
        s.page_sort_dir = Some(self.sort_dir.key().to_string());
        s.folder_sorts = self.saved_sorts.clone();
    }

    /// Sort by `field` (手动排序 once its order is ready): picking the current one flips 升序 / 降序.
    /// A sort picked shows everything in it, the latest visits too, from the top.
    pub(crate) fn pick_sort(&mut self, field: PageSort) {
        if field == PageSort::Manual { self.sort = PageSort::Manual; }
        else if self.sort == field { self.sort_dir = self.sort_dir.flip(); }
        else { self.sort = field; self.sort_dir = field.default_dir(); }
        release_visits(None);
        self.folder_grid_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.folder_list_scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    /// Pick or clear (`None`: 跟随全局) `folder`'s own sort (文件夹级排序): what it shows, from the top.
    pub(crate) fn pick_folder_sort(&mut self, folder: &str, spec: Option<SortSpec>) {
        self.set_override(folder, spec);
        release_visits(None);
        self.folder_grid_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.folder_list_scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    pub(crate) fn thumb(&self, e: &Entry, store: &crate::shared_store::SharedStore, entries: &crate::entries::Entries) -> Thumb {
        self.thumb_with(e, store, entries, None)
    }

    pub(crate) fn thumb_with(&self, e: &Entry, store: &crate::shared_store::SharedStore, entries: &crate::entries::Entries, preview: Option<crate::model::Document>) -> Thumb {
        let root = store.top_of(&e.id).and_then(|k| store.top_path(&k));
        let was = CARD_ROOT.with(|r| r.replace(root));
        let t = self.thumb_in(e, store, entries, preview);
        CARD_ROOT.with(|r| *r.borrow_mut() = was);
        t
    }

    fn thumb_in(&self, e: &Entry, store: &crate::shared_store::SharedStore, entries: &crate::entries::Entries, preview: Option<crate::model::Document>) -> Thumb {
        use std::hash::{Hash, Hasher};
        let mut stamp = rustc_hash::FxHasher::default();
        e.meta.modified.hash(&mut stamp);
        crate::prefs::feishu().hash(&mut stamp);
        // a 数据库's rows live in its file, saved apart from the index: its time is the card's too
        let file_time = (e.meta.kind == crate::doc_kind::DocKind::Table).then(|| store.file_path(&e.id).and_then(|p| modified(&p))).flatten();
        file_time.hash(&mut stamp);
        // and a page's embedded tables: a row changed there redraws the card
        let cached_tables = self.thumbs.borrow().get(&e.id).map(|(_, t, _)| tables_time(&t.tables)).unwrap_or(0);
        let page_stamp = stamp.clone();
        cached_tables.hash(&mut stamp);
        let base_stamp = stamp.finish();
        // If the preview contains no sibling subpages, modified + settings uniquely
        // identifies it without rebuilding the whole tree on every frame.
        let listed = (entries.generation(), base_stamp);
        if let Some((m, t, used)) = self.thumbs.borrow_mut().get_mut(&e.id)
            && (if t.has_subpages { t.listed == listed } else { *m == base_stamp }) { *used = web_time::Instant::now(); return t.clone(); }
        // Grid cards: not read and laid out in the frame that scrolls the card in. What
        // it showed last (or its title alone) stands in until `pump_thumbs` has built it.
        if self.thumb_deferred.get() {
            let mut q = self.thumb_queue.borrow_mut();
            let waits = self.thumb_failed.borrow().get(&e.id).is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2));
            if !waits && !q.iter().any(|(card, g)| card.id == e.id && *g == entries.generation()) {
                if q.len() >= 128 { q.remove(0); }
                q.push((e.clone(), entries.generation()));
            }
            return self.thumbs.borrow().get(&e.id).map(|(_, t, _)| t.clone()).unwrap_or_else(|| Rc::new(ThumbContent { blocks: vec![], eqnos: HashMap::new(), grids: HashMap::new(), has_subpages: false, tables: vec![], listed: (0, 0) }));
        }
        // Building the whole library tree for each new card stalls a grid. Only a child-page
        // list needs it, either to check a cached list or to fill one just read.
        let load_children = || {
            let tree = crate::tree::Tree::new(entries);
            let level = if e.note.is_some() { Some(e.id.as_str()) } else { e.meta.parent.as_deref() };
            let children: Vec<&Entry> = tree.children(level).iter().copied().filter(|p| p.id != e.id).collect();
            let mut stamp = page_stamp.clone();
            for child in &children { (&child.id, &child.title, &child.icon).hash(&mut stamp); }
            (children, stamp)
        };
        let mut list = None;
        if let Some((m, t, used)) = self.thumbs.borrow_mut().get_mut(&e.id) && t.has_subpages {
            let (children, children_stamp) = load_children();
            let mut full_stamp = children_stamp.clone();
            cached_tables.hash(&mut full_stamp);
            if *m == full_stamp.finish() {
                *used = web_time::Instant::now();
                *t = Rc::new(ThumbContent { blocks: t.blocks.clone(), eqnos: t.eqnos.clone(), grids: t.grids.clone(), has_subpages: true, tables: t.tables.clone(), listed });
                return t.clone();
            }
            list = Some((children, children_stamp));
        }
        let _s = crate::devtools::span("thumb-miss");
        // The derived rows exist only in this preview tree and never enter the editor/store.
        fn subpages(blocks: &mut [crate::model::Block], entries: &[&Entry], budget: &mut usize) {
            for b in blocks {
                if matches!(b.kind, BlockKind::SubPageList) {
                    b.children = entries.iter().take(*budget).map(|e| crate::model::Block::text(&format!("{}{}", e.icon.as_ref().map(|i| format!("{i} ")).unwrap_or_default(), display_title(&e.title)))).collect();
                    *budget -= b.children.len();
                } else {
                    subpages(&mut b.children, entries, budget);
                    if let BlockKind::Table(t) = &mut b.kind { for row in &mut t.rows { for cell in row { subpages(&mut cell.blocks, entries, budget); } } }
                }
            }
        }
        // A phone's card is half a desktop one: what fits on it is all that is laid out.
        let mut budget = if crate::design::touch() { 8 } else { 32 };
        let (mut eqnos, mut grids) = (HashMap::new(), HashMap::new());
        let doc = { let _s = crate::devtools::span("thumb-load"); preview.map_or_else(|| store.load(e.note.as_deref().unwrap_or(&e.id)), Ok) };
        let loaded = doc.as_ref().map(|doc| {
            // a table file: its grid, the card's whole face (its title is the card's)
            if e.meta.kind == crate::doc_kind::DocKind::Table {
                return doc.blocks.iter().filter_map(|b| match &b.kind {
                    BlockKind::DataTable(r) => { let g = card_grid(r, false)?; let copy = b.clone(); grids.insert(copy.id, g); Some(copy) }
                    _ => None,
                }).collect();
            }
            let numbers = crate::editor::equation_numbers(doc);
            thumb_blocks(&doc.blocks, &mut budget, 0, &numbers, &mut eqnos, &mut grids)
        });
        let read = loaded.is_ok();
        let mut blocks = loaded.unwrap_or_default();
        let has_subpages = has_subpage_list(&blocks);
        let mut content_stamp = if has_subpages {
            let (children, children_stamp) = list.unwrap_or_else(load_children);
            subpages(&mut blocks, &children, &mut budget);
            children_stamp
        } else { page_stamp.clone() };
        let mut tables = vec![];
        if let Ok(doc) = &doc { table_srcs(&doc.blocks, &mut tables); }
        // stamped with the tables just found, so the next frame finds it
        let tt = tables_time(&tables);
        tt.hash(&mut content_stamp);
        let stamp = content_stamp.finish();
        let listed = if has_subpages && tt != cached_tables {
            let mut base = page_stamp;
            tt.hash(&mut base);
            (entries.generation(), base.finish())
        } else { listed };
        let t: Thumb = Rc::new(ThumbContent { blocks, eqnos, grids, has_subpages, tables, listed });
        // A failed read (mid-write by another process, still in iCloud) is not
        // remembered: the card would stay blank until the document changes.
        if !read { return t; }
        let mut thumbs = self.thumbs.borrow_mut();
        // Keep recent previews warm without retaining every document ever visited.
        if thumbs.len() >= 128 && !thumbs.contains_key(&e.id) {
            let oldest = thumbs.iter().min_by_key(|(_, (_, _, used))| *used).map(|(id, _)| id.clone());
            if let Some(id) = oldest { thumbs.remove(&id); }
        }
        thumbs.insert(e.id.clone(), (stamp, t.clone(), web_time::Instant::now()));
        t
    }

    /// The page list's current order, for anything else that lists pages
    /// (the sidebar's tree).
    pub(crate) fn order(&self) -> Order {
        Order { field: self.sort, dir: self.sort_dir, folders_first: self.folders_first }
    }

    /// 文件夹级排序 as loaded, and saved again as it is (`save_page_view`).
    pub(crate) fn overrides(&self) -> &Rc<FolderSorts> { &self.overrides }

    /// The folders in `entries` that sort on their own (文件夹级排序), for the sidebar's 排序 menu.
    pub(crate) fn own_sorted(&self, entries: &[Entry]) -> Vec<String> {
        if self.overrides.is_empty() { return vec![] }
        entries.iter().filter(|e| e.meta.folder.is_some() && self.overrides.contains_key(&e.id)).map(|e| e.id.clone()).collect()
    }

    /// The sort `folder` set for itself, if it set one.
    pub(crate) fn own_sort(&self, folder: &str) -> Option<SortSpec> { self.overrides.get(folder).copied() }

    /// Sets `folder`'s own sort; `None` makes it follow its nearest set parent, else
    /// the global one. The map is replaced, never edited, so caches keyed by the `Rc`
    /// see the change.
    pub(crate) fn set_override(&mut self, folder: &str, spec: Option<SortSpec>) {
        let mut m: FolderSorts = (*self.overrides).clone();
        match spec {
            Some(s) => { m.insert(folder.to_string(), s); self.saved_sorts.insert(folder.to_string(), saved_sort(s)); }
            None => { m.remove(folder); self.saved_sorts.remove(folder); }
        }
        self.overrides = Rc::new(m);
    }

    /// The order the rows under `parent` show in: the nearest folder that set its own
    /// sort (`parent` itself or an ancestor of it) wins, else the global order. Under
    /// 手动排序 too: a folder sorted on its own (审核 by 最近修改时间) sorts so, the rest keep
    /// the order they were arranged in.
    pub(crate) fn effective_order(&self, parent: Option<&str>, entries: &[Entry]) -> Order {
        let base = self.order();
        match self.sort_owner(parent, entries).and_then(|id| self.overrides.get(id)) {
            Some(s) => Order { field: s.field, dir: s.dir, folders_first: base.folders_first },
            None => base,
        }
    }

    /// The folder whose own sort the rows under `parent` show (`parent` itself or the nearest
    /// ancestor set on its own); None: they follow the global order.
    pub(crate) fn sort_owner<'a>(&self, parent: Option<&'a str>, entries: &'a [Entry]) -> Option<&'a str> {
        crate::page_order::sort_owner(&self.overrides, parent, entries)
    }

    /// Tracks the hovered list row; true when it changed.
    pub(crate) fn hover_row(&mut self, key: &SharedString, on: bool) -> bool {
        let was = self.list_hover.clone();
        if on { self.list_hover = Some(key.clone()) } else if self.list_hover.as_ref() == Some(key) { self.list_hover = None }
        was != self.list_hover
    }

    pub(crate) fn anchor(&self, key: &str) -> Option<Bounds<Pixels>> {
        self.anchors.borrow().get(key).copied()
    }

    /// Where the buttons recorded here are, for another view that records its own (`tracker`) and
    /// hangs its menus from them.
    pub(crate) fn anchors(&self) -> Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>> { self.anchors.clone() }

    /// `track` for another view: a page drawn by it records its buttons here.
    pub(crate) fn tracker(&self) -> Rc<dyn Fn(&'static str) -> AnyElement> {
        let rec = self.anchors.clone();
        Rc::new(move |key| { let rec = rec.clone(); canvas(move |b, _, _| { rec.borrow_mut().insert(key, b); }, |_, _, _, _| {}).absolute().inset_0().into_any_element() })
    }

    /// Records the element's bounds under `key` each frame.
    pub(crate) fn track(&self, key: &'static str) -> impl IntoElement {
        let rec = self.anchors.clone();
        canvas(move |b, _, _| {
            rec.borrow_mut().insert(key, b);
        }, |_, _, _, _| {})
        .absolute()
        .inset_0()
    }
}

/// The column drawn as sorted; 标题 and 手动排序 mark their own header.
pub(crate) fn sort_col(order: Order) -> Option<Col> {
    match order.field {
        PageSort::Visited => Some(Col::Visited),
        PageSort::Modified => Some(Col::Modified),
        PageSort::Created => Some(Col::Created),
        PageSort::Title | PageSort::Kind | PageSort::Manual => None,
    }
}

/// The arrow on a sorted column: down for 降序, up for 升序. A chevron turned
/// over, rather than a second icon, so both directions share one glyph.
pub(crate) fn sort_glyph(dir: SortDir, size: f32) -> Svg {
    let g = icon("chevron-down", size, Theme::icon_muted());
    if dir == SortDir::Asc { g.with_transformation(Transformation::rotate(radians(std::f32::consts::PI))) } else { g }
}

/// Sort a folder's page. 手动排序 is the sidebar's order; the
/// automatic ones never write it, and fall back to it (then the id) for equal
/// values, so equal pages keep the order the user arranged by hand.
pub(crate) fn sort_entries(v: &mut [Entry], order: Order) {
    v.sort_by(|a, b| order.cmp(a, b));
}

/// What a folder's page shows of `parent` (`None`: the top level), in `order`: the sidebar's
/// `Tree::with_order` sorts the same rows with the same `Order`, so the two agree (#479).
/// A folder's 正文 is the folder's own card, not one inside it.
pub(crate) fn level_of(entries: &[Entry], parent: Option<&str>, order: Order) -> Vec<Entry> {
    let notes: std::collections::HashSet<&str> = entries.iter().filter_map(|e| e.note.as_deref()).collect();
    let mut v: Vec<Entry> = entries.iter().filter(|e| e.meta.parent.as_deref() == parent && !notes.contains(e.id.as_str())).map(crate::tree::face).collect();
    sort_entries(&mut v, order);
    v
}

/// Folders never given a view open as cards unless a list was picked: one choice for both
/// layouts, a phone's old one (`page_phone_list`, before 0.2.11) when the wide layout kept none.
pub(crate) fn grid_of(s: &crate::store::Settings) -> bool { !(s.page_list || s.page_phone_list) }

/// `level_of`, made once for the windows that show the same rows (entries.rs): a folder of
/// 15,000 pages is a dozen MB of cards a window. Held while some window holds it.
pub(crate) fn shared_level(rows: &std::sync::Arc<Vec<Entry>>, parent: Option<&str>, order: Order) -> Rc<Vec<Entry>> {
    type Made = (std::sync::Weak<Vec<Entry>>, u64, Option<String>, Order, std::rc::Weak<Vec<Entry>>);
    thread_local! { static LEVELS: std::cell::RefCell<Vec<Made>> = const { std::cell::RefCell::new(vec![]) }; }
    let held = held_generation();
    LEVELS.with_borrow_mut(|made| {
        made.retain(|m| m.0.strong_count() > 0 && m.4.strong_count() > 0);
        let same = |m: &&Made| m.1 == held && m.3 == order && m.2.as_deref() == parent && std::ptr::eq(m.0.as_ptr(), std::sync::Arc::as_ptr(rows));
        if let Some(level) = made.iter().find(same).and_then(|m| m.4.upgrade()) { return level }
        let level = Rc::new(level_of(rows, parent, order));
        made.push((std::sync::Arc::downgrade(rows), held, parent.map(str::to_string), order, Rc::downgrade(&level)));
        level
    })
}

pub(crate) fn cell_text(e: &Entry, c: Col) -> String {
    match c {
        Col::Modified => crate::ui::format_visit(e.meta.modified),
        Col::Created => crate::ui::format_visit(e.meta.created),
        Col::Visited => crate::ui::format_visit(visited(e)),
    }
}

/// The title column grows three times as fast as the others.
pub(crate) fn weight3(mut d: Div) -> Div {
    d.style().flex_grow = Some(3.);
    d
}

/// A document's icon: its emoji, or the monochrome page glyph.
pub(crate) fn entry_icon(e: &Entry) -> AnyElement {
    if e.meta.folder.is_some() && e.note.is_none() { return icon("folder", 22., Theme::icon()).mr(px(13.)).into_any_element(); }
    match &e.icon {
        _ if e.meta.named_by_file() => crate::search::doc_icon_named(crate::search::file_glyph(&e.meta)).mr(px(12.)).into_any_element(),
        Some(em) => div().size(px(24.)).mr(px(12.)).flex_none().flex().items_center().justify_center().text_size(px(18.)).child(em.clone()).into_any_element(),
        None => doc_icon().mr(px(12.)).into_any_element(),
    }
}

#[cfg(test)]
mod sort_tests {
    // Not `use super::*`: it would bring in gpui's `test` attribute macro.
    use super::{FolderPage, Order, PageSort, SortDir, SortSpec, level_of, parse_folder_sorts, sort_entries, hold, release_visits, held_generation};
    use crate::store::Entry;

    fn page(id: &str, title: &str, modified: u64, created: u64, order: u64, folder: bool) -> Entry {
        Entry {
            id: id.into(),
            meta: crate::store::Meta {
                modified,
                created,
                order,
                // A page inside a folder: its hand order is `order`, not
                // `top_order` (which is only for the top level).
                parent: Some("p".into()),
                folder: folder.then(|| format!("{id}-dir")),
                ..Default::default()
            },
            title: title.into(),
            icon: None,
            body: "".into(),
            props: None,
            reminders: vec![],
            links: vec![],
            note: None,
            top: String::new(), tags: vec![], aliases: vec![],
        }
    }

    fn ids(v: &[Entry]) -> Vec<&str> { v.iter().map(|e| e.id.as_str()).collect() }

    #[test]
    fn manual_unless_picked() {
        assert!(crate::page_order::sorts_by_hand(&crate::store::Settings::default()), "never set: 手动排序");
        let s: crate::store::Settings = serde_json::from_str(r#"{"home_sort":"visited","home_sort_dir":"asc"}"#).unwrap();
        assert!(!crate::page_order::sorts_by_hand(&s), "a 最近访问时间 picked stays");
        assert_eq!((s.page_sort.as_deref(), s.page_sort_dir.as_deref()), (Some("visited"), Some("asc")));
        for (key, sort) in [("manual", PageSort::Manual), ("visited", PageSort::Visited), ("modified", PageSort::Modified), ("created", PageSort::Created), ("title", PageSort::Title)] {
            assert_eq!(PageSort::of(key), sort);
            assert_eq!(sort.key(), key, "saved back as it was read");
        }
        assert_eq!(PageSort::of("something newer"), PageSort::Manual);
    }

    #[test]
    fn an_opened_page_keeps_its_place_until_shown_again() {
        let visited = Order { field: PageSort::Visited, dir: SortDir::Desc, folders_first: false };
        let mut v = vec![page("a", "A", 0, 0, 1, false), page("b", "B", 0, 0, 2, false), page("c", "C", 0, 0, 3, false)];
        for (e, t) in v.iter_mut().zip([30, 20, 10]) { e.meta.opened = t; }
        let mut other = page("x", "X", 0, 0, 1, false);
        other.meta.parent = Some("q".into());
        sort_entries(&mut v, visited);
        assert_eq!(ids(&v), ["a", "b", "c"]);
        // c is opened: held at 10 while its list is on screen.
        let g = held_generation();
        hold(&v[2]);
        hold(&other);
        assert!(held_generation() > g, "the cached orders are redone");
        v[2].meta.opened = 99;
        hold(&v[2]);
        sort_entries(&mut v, visited);
        assert_eq!(ids(&v), ["a", "b", "c"], "no reordering on the spot, nor after a second open");
        // Another folder shown again leaves this one as it is.
        release_visits(Some("q"));
        sort_entries(&mut v, visited);
        assert_eq!(ids(&v), ["a", "b", "c"]);
        // Its own folder shown again (or unfolded): the latest visit.
        release_visits(Some("p"));
        sort_entries(&mut v, visited);
        assert_eq!(ids(&v), ["c", "a", "b"]);
        release_visits(None);
    }

    #[test]
    fn directions_apply_to_every_field() {
        let mut v = vec![
            page("a", "Banana", 20, 200, 3, false),
            page("b", "Apple", 10, 100, 2, false),
            page("c", "Cherry", 30, 300, 1, false),
        ];
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["c", "a", "b"]);
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["b", "a", "c"]);
        sort_entries(&mut v, Order { field: PageSort::Created, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["c", "a", "b"]);
        sort_entries(&mut v, Order { field: PageSort::Title, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["b", "a", "c"]);
        sort_entries(&mut v, Order { field: PageSort::Title, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["c", "a", "b"]);
        // By title as the Finder lists names: numbers by value, any case.
        let mut v = vec![page("a", "第10章", 1, 1, 1, false), page("b", "第2章", 1, 1, 2, false), page("c", "banana", 1, 1, 3, false), page("d", "Apple", 1, 1, 4, false)];
        sort_entries(&mut v, Order { field: PageSort::Title, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["d", "c", "b", "a"]);
        sort_entries(&mut v, Order { field: PageSort::Title, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["a", "b", "c", "d"]);
    }

    #[test]
    fn kinds_group_then_sort_names() {
        use crate::doc_kind::DocKind;
        let mut folder = page("folder", "Same", 0, 0, 1, true);
        let doc = page("doc", "Same", 0, 0, 2, false);
        let mut md = page("md", "Same", 0, 0, 3, false);
        let mut board = page("board", "Same", 0, 0, 4, false);
        let mut table = page("table", "Same", 0, 0, 5, false);
        md.meta.markdown = true;
        board.meta.kind = DocKind::Board;
        table.meta.kind = DocKind::Table;
        // A folder's 正文 belongs with its folder, not with Markdown pages.
        folder.meta.markdown = true;
        let mut v = vec![table, board.clone(), md, doc, folder];
        sort_entries(&mut v, Order { field: PageSort::Kind, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["folder", "doc", "md", "board", "table"]);
        sort_entries(&mut v, Order { field: PageSort::Kind, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["table", "board", "md", "doc", "folder"]);
        // The same kind is alphabetical, not its hand order.
        let other = page("board2", "图2", 0, 0, 0, false);
        board.title = "图10".into();
        let mut v = vec![board, other];
        sort_entries(&mut v, Order { field: PageSort::Kind, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["board2", "board"]);
        assert_eq!(PageSort::of(PageSort::Kind.key()), PageSort::Kind);
        assert_eq!(PageSort::Kind.default_dir(), SortDir::Asc);
        assert!(PageSort::Kind.directional());
    }

    #[test]
    fn manual_order_is_the_sidebar_order() {
        let mut v = vec![
            page("a", "A", 10, 10, 2, false),
            page("b", "B", 99, 99, 1, false),
            // Never placed by hand: above the placed ones, newest first.
            page("c", "C", 50, 50, 0, false),
        ];
        sort_entries(&mut v, Order { field: PageSort::Manual, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["c", "b", "a"]);
    }

    #[test]
    fn equal_values_keep_the_hand_order_reversed_going_down() {
        // Same modification time: the hand order going up, reversed coming down (降序 turns 升序
        // over whole, as the Finder does, so switching direction always shows).
        let mut v = vec![page("a", "A", 10, 10, 2, false), page("b", "B", 10, 10, 1, false)];
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["a", "b"]);
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["b", "a"]);
        // Title has no eponymous column, but sorts the same way.
        let mut v = vec![page("a", "Same", 10, 10, 2, false), page("b", "Same", 20, 20, 1, false)];
        sort_entries(&mut v, Order { field: PageSort::Title, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["b", "a"]);
    }

    #[test]
    fn folders_first_groups_only_when_asked() {
        let mut v = vec![page("d", "Doc", 30, 30, 2, false), page("f", "Folder", 20, 20, 3, true)];
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["d", "f"]);
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Desc, folders_first: true });
        assert_eq!(ids(&v), ["f", "d"]);
        // 手动排序 never groups: it is the order the sidebar shows.
        sort_entries(&mut v, Order { field: PageSort::Manual, dir: SortDir::Desc, folders_first: true });
        assert_eq!(ids(&v), ["d", "f"]);
    }

    /// 0.2.9 and before wrote `home_folders_first: false` on every save; that is not a choice,
    /// and 文件夹优先 is on after the update (0.2.10 read it as turned off, mixing everyone's lists).
    #[test]
    fn folders_first_is_on_after_updating_from_before_its_default() {
        let old: crate::store::Settings = serde_json::from_str(r#"{"home_sort":"title","home_folders_first":false}"#).unwrap();
        assert_eq!(old.page_folders_first, None);
        let off: crate::store::Settings = serde_json::from_str(r#"{"folders_first":false}"#).unwrap();
        assert_eq!(off.page_folders_first, Some(false));
        assert!(serde_json::to_string(&crate::store::Settings { page_folders_first: Some(true), ..Default::default() }).unwrap().contains(r#""folders_first":true"#));
    }

    #[test]
    fn top_rows_sort_with_the_rest_of_the_root() {
        // 多个顶层文件夹: their rows are rows of the root like any other and sort by the order
        // picked; 手动排序 alone keeps folders.json's order (`top_order`). Their times come from
        // what is in them (`with_top_rows`; a_top_row_carries_the_times_of_what_is_in_it), here 0.
        let row = |key: &str, title: &str, at: u64, modified: u64| {
            let mut e = page(&crate::shared_store::top_row(key), title, modified, 0, 0, true);
            (e.meta.parent, e.meta.top_order) = (None, Some(at));
            e
        };
        let mut v = vec![row("b", "Alpha", 2, 0), row("a", "Zulu", 1, 0), page("x", "Middle", 5, 5, 0, false)];
        // 手动排序: nothing placed by hand comes first, then folders.json's order.
        sort_entries(&mut v, Order { field: PageSort::Manual, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["x", "top:a", "top:b"]);
        // 标题: the rows' names order them among the loose document.
        sort_entries(&mut v, Order { field: PageSort::Title, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["top:b", "x", "top:a"], "Alpha, Middle, Zulu");
        sort_entries(&mut v, Order { field: PageSort::Title, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["top:a", "x", "top:b"]);
        // 最近修改时间, no row carrying one yet: x (5) first, the two rows tie at 0 and take
        // folders.json's order turned over, as 降序 turns everything over.
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["x", "top:b", "top:a"]);
        // 最近修改时间, with times in them: each row sorts among the others by the time it carries.
        for (id, t) in [("top:b", 30), ("top:a", 9)] { v.iter_mut().find(|e| e.id == id).unwrap().meta.modified = t; }
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Desc, folders_first: false });
        assert_eq!(ids(&v), ["top:b", "top:a", "x"], "30, 9, 5");
        sort_entries(&mut v, Order { field: PageSort::Modified, dir: SortDir::Asc, folders_first: false });
        assert_eq!(ids(&v), ["x", "top:a", "top:b"], "5, 9, 30");
    }

    /// An entry with a real parent (the `page` helper puts everyone in `p`).
    fn child(id: &str, title: &str, parent: Option<&str>, folder: bool, modified: u64, created: u64, place: u64) -> Entry {
        let mut e = page(id, title, modified, created, place, folder);
        e.meta.parent = parent.map(str::to_string);
        e
    }

    /// Global 标题·降序; a sets 创建时间·升序 for its subtree, b (inside a) sets 类型·降序:
    /// the nearest folder wins, and a folder that set nothing between them inherits.
    fn tree_fixture() -> (Vec<Entry>, FolderPage) {
        let entries = vec![
            child("a", "A", None, true, 0, 50, 0),
            child("b", "B", Some("a"), true, 0, 50, 0),
            child("c", "C", Some("b"), true, 0, 50, 0),
            child("n1", "Banana", Some("a"), false, 0, 10, 1),
            child("n2", "Apple", Some("a"), false, 0, 60, 2),
            child("n3", "Zulu", Some("b"), false, 0, 30, 1),
            child("n4", "Alpha", Some("c"), false, 0, 40, 1),
            child("d", "D", None, true, 0, 50, 0),
            child("n5", "Cherry", Some("d"), false, 0, 20, 1),
            child("n6", "Apricot", None, false, 0, 10, 1),
        ];
        let mut fp = FolderPage::default();
        fp.sort = PageSort::Title;
        fp.sort_dir = SortDir::Desc;
        // These read the orders themselves, so they leave 文件夹优先 off whatever the default is.
        fp.folders_first = false;
        fp.set_override("a", Some(SortSpec { field: PageSort::Created, dir: SortDir::Asc }));
        fp.set_override("b", Some(SortSpec { field: PageSort::Kind, dir: SortDir::Desc }));
        (entries, fp)
    }

    #[test]
    fn folder_sorts_resolve_by_nearest_folder() {
        let (entries, fp) = tree_fixture();
        let order = |parent| fp.effective_order(parent, &entries);
        // The top level has no folder over it: the global order.
        assert_eq!(order(None), Order { field: PageSort::Title, dir: SortDir::Desc, folders_first: false });
        // a set its own; b set another; c, below b, inherits the nearer one; d follows the global.
        assert_eq!(order(Some("a")), Order { field: PageSort::Created, dir: SortDir::Asc, folders_first: false });
        assert_eq!(order(Some("b")), Order { field: PageSort::Kind, dir: SortDir::Desc, folders_first: false });
        assert_eq!(order(Some("c")), Order { field: PageSort::Kind, dir: SortDir::Desc, folders_first: false });
        assert_eq!(order(Some("d")), Order { field: PageSort::Title, dir: SortDir::Desc, folders_first: false });
        // What a column header edits: the folder set on its own nearest up, else (None) the global.
        assert_eq!(fp.sort_owner(Some("c"), &entries), Some("b"));
        assert_eq!(fp.sort_owner(Some("a"), &entries), Some("a"));
        assert_eq!(fp.sort_owner(Some("d"), &entries), None);
        // 文件夹优先 stays the global switch: an override changes only field and direction.
        let mut fp = fp;
        fp.folders_first = true;
        assert!(fp.effective_order(Some("a"), &entries).folders_first);
    }

    #[test]
    fn folder_sorts_hold_under_manual_order() {
        let (entries, mut fp) = tree_fixture();
        fp.sort = PageSort::Manual;
        // A folder sorted on its own keeps its sort while 手动排序 is global; the rest keep the hand order.
        assert_eq!(fp.effective_order(Some("a"), &entries).field, PageSort::Created);
        assert_eq!(fp.effective_order(Some("c"), &entries).field, PageSort::Kind, "c, below b, sorts as b");
        for parent in [None, Some("d")] {
            assert_eq!(fp.effective_order(parent, &entries).field, PageSort::Manual, "a folder following the global order is arranged by hand");
        }
        assert_eq!(fp.sort_owner(Some("c"), &entries), Some("b"));
        // 跟随全局 again: the hand order, as it was arranged (nothing was written while it sorted)
        fp.set_override("a", None);
        assert_eq!(fp.effective_order(Some("a"), &entries).field, PageSort::Manual);
    }

    #[test]
    fn the_sidebar_sort_menu_counts_and_hands_back_folder_sorts() {
        let (entries, mut fp) = tree_fixture();
        // A sort saved for a folder no longer in the library is not counted (nor dropped).
        fp.set_override("gone", Some(SortSpec { field: PageSort::Title, dir: SortDir::Asc }));
        let own = fp.own_sorted(&entries);
        assert_eq!(own, ["a", "b"], "the folders here that sort on their own, in the library's order");
        // 全部改回跟随全局: each follows the global order again, which stays as it was
        let global = fp.order();
        for f in &own { fp.set_override(f, None); }
        assert!(fp.own_sorted(&entries).is_empty());
        assert_eq!(fp.order(), global);
        for parent in [Some("a"), Some("c")] { assert_eq!(fp.effective_order(parent, &entries), global); }
        assert!(fp.saved_sorts.contains_key("gone"), "another library's folder keeps its sort");
    }

    #[test]
    fn following_global_again_drops_the_folder_sort() {
        let (entries, mut fp) = tree_fixture();
        fp.set_override("a", None);
        assert_eq!(fp.effective_order(Some("a"), &entries).field, PageSort::Title, "a follows the global setting again");
        assert_eq!(fp.effective_order(Some("b"), &entries).field, PageSort::Kind, "b keeps its own");
        // A cycle in the parent chain ends at the cap and falls back, rather than hanging.
        let cyc = vec![child("x", "X", Some("y"), true, 0, 0, 0), child("y", "Y", Some("x"), true, 0, 0, 0)];
        assert_eq!(fp.effective_order(Some("x"), &cyc).field, PageSort::Title);
    }

    #[test]
    fn a_folder_sort_survives_a_restart_and_ignores_junk() {
        use crate::store::{FolderSort, Settings};
        let (entries, fp) = tree_fixture();
        // What `save_page_view` writes and `load_page_view` reads back.
        let s = Settings { folder_sorts: fp.saved_sorts.clone(), ..Default::default() };
        assert_eq!(parse_folder_sorts(&s.folder_sorts), *fp.overrides, "every field and direction comes back");
        // Older settings (no `folder_sorts`) load as none; an unknown field or folder id is ignored.
        let old: Settings = serde_json::from_str(r#"{"home_sort":"title","home_sort_dir":"desc"}"#).unwrap();
        // One view for both layouts: the wide layout's list, else a phone's old one, else cards.
        for (json, grid) in [(r#"{}"#, true), (r#"{"home_list":true}"#, false), (r#"{"page_phone_list":true}"#, false), (r#"{"home_list":true,"page_phone_list":true}"#, false)] {
            assert_eq!(super::grid_of(&serde_json::from_str(json).unwrap()), grid, "{json}");
        }
        assert!(old.folder_sorts.is_empty());
        let mut junk = Settings::default();
        junk.folder_sorts.insert("gone".into(), FolderSort { sort: Some("title".into()), dir: Some("asc".into()) });
        junk.folder_sorts.insert("odd".into(), FolderSort { sort: Some("by-magic".into()), dir: Some("asc".into()) });
        junk.folder_sorts.insert("sideways".into(), FolderSort { sort: Some("created".into()), dir: Some("up".into()) });
        let parsed = parse_folder_sorts(&junk.folder_sorts);
        assert_eq!(parsed.get("odd"), None, "an unknown field is not a sort");
        assert_eq!(parsed.get("sideways"), Some(&SortSpec { field: PageSort::Created, dir: SortDir::Desc }), "an unknown direction is the field's first");
        // What a newer build wrote stays through a save here; a folder set here replaces its entry.
        let mut fp = fp;
        fp.saved_sorts = junk.folder_sorts.clone();
        fp.overrides = std::rc::Rc::new(parsed);
        fp.set_override("sideways", Some(SortSpec { field: PageSort::Title, dir: SortDir::Asc }));
        fp.set_override("gone", None);
        assert_eq!(fp.saved_sorts.get("odd"), junk.folder_sorts.get("odd"), "an order this build does not know is saved back");
        assert_eq!(fp.saved_sorts.get("sideways").and_then(|s| s.sort.as_deref()), Some("title"));
        assert!(!fp.saved_sorts.contains_key("gone"));
        // A stale id is kept in the map (so its folder gets it back) and used by no level with these entries.
        fp.set_override("stale-folder", Some(SortSpec { field: PageSort::Modified, dir: SortDir::Asc }));
        for parent in [None, Some("a"), Some("b"), Some("c"), Some("d")] {
            assert_ne!(fp.effective_order(parent, &entries).field, PageSort::Modified, "a folder not in the library changes nothing");
        }
    }

    #[test]
    fn the_sidebar_and_the_page_sort_a_folder_alike() {
        let (entries, fp) = tree_fixture();
        let order = fp.order();
        let tree = crate::tree::Tree::with_overrides(&entries, Some(order), Some(&fp.overrides));
        for parent in [Some("a"), Some("b"), Some("c"), Some("d")] {
            let level = level_of(&entries, parent, fp.effective_order(parent, &entries));
            let page: Vec<&str> = level.iter().map(|e| e.id.as_str()).collect();
            let sidebar: Vec<&str> = tree.children(parent).iter().map(|e| e.id.as_str()).collect();
            assert_eq!(page, sidebar, "same rows, same order under {parent:?}");
        }
        // The top level too (a, d and the loose n6).
        let top = level_of(&entries, None, fp.effective_order(None, &entries));
        let page: Vec<&str> = top.iter().map(|e| e.id.as_str()).collect();
        let sidebar: Vec<&str> = tree.children(None).iter().map(|e| e.id.as_str()).collect();
        assert_eq!(page, sidebar);
        // And the orders themselves do what the example says: a 内 ascending by 创建时间 …
        let under_a = tree.children(Some("a")).iter().map(|e| e.id.as_str()).collect::<Vec<_>>();
        assert_eq!(under_a, ["n1", "b", "n2"], "创建时间 ascending: n1 10, folder b 50, n2 60");
    }

    #[test]
    fn automatic_folder_sort_writes_no_hand_order() {
        let (entries, fp) = tree_fixture();
        let before: Vec<(Option<u64>, Option<u64>, (bool, u64, std::cmp::Reverse<u64>))> =
            entries.iter().map(|e| (e.meta.order.into(), e.meta.top_order, e.meta.place())).collect();
        let order = fp.effective_order(Some("a"), &entries);
        let sorted = level_of(&entries, Some("a"), order);
        assert_eq!(sorted.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["n1", "b", "n2"]);
        // Sorting reads the entries; it neither renumbers `order`/`top_order` nor moves anything in place.
        let after: Vec<(Option<u64>, Option<u64>, (bool, u64, std::cmp::Reverse<u64>))> =
            entries.iter().map(|e| (e.meta.order.into(), e.meta.top_order, e.meta.place())).collect();
        assert_eq!(before, after, "the hand order on disk is untouched by an automatic sort");
    }
}

#[cfg(test)]
mod thumb_color_tests {
    use super::{thumb_runs, thumb_spec};
    use crate::model::{Block, BlockKind, ColorName, Marks, RichText};
    use gpui::{Hsla, TextRun};

    const HUES: [&str; 7] = ["gray", "red", "orange", "yellow", "green", "blue", "purple"];

    /// Every mark a note can colour text with, one span each.
    fn sample() -> RichText {
        let mut t = RichText::default();
        let mut add = |m: Marks| t.push("Ab", m);
        add(Marks::default());
        for h in HUES {
            add(Marks { text_color: Some(ColorName(h.into())), ..Default::default() });
            for bg in [format!("light-{h}"), h.to_string()] {
                add(Marks { bg_color: Some(ColorName(bg.clone())), ..Default::default() });
                add(Marks { text_color: Some(ColorName(h.into())), bg_color: Some(ColorName(bg)), ..Default::default() });
            }
        }
        add(Marks { link: Some("https://quiet.md".into()), ..Default::default() });
        for m in [Marks { bold: true, ..Default::default() }, Marks { italic: true, ..Default::default() }, Marks { code: true, ..Default::default() }, Marks { strike: true, ..Default::default() }] { add(m); }
        t
    }

    /// Each byte's ink and highlight.
    fn per_byte(runs: &[TextRun]) -> Vec<(Hsla, Option<Hsla>)> {
        runs.iter().flat_map(|r| std::iter::repeat_n((r.color, r.background_color), r.len)).collect()
    }

    /// A card colours a note's text exactly as the editor does, under every bundled theme, light and dark (the
    /// cards once took the window's palette, so a theme's own colours — Craft's yellow, Feishu's hues — differed).
    #[test]
    fn cards_colour_text_as_the_editor() {
        let text = sample();
        for (id, css) in crate::themes::BUNDLED {
            let st: &'static _ = Box::leak(Box::new(crate::themes::parse(css, &[]).unwrap().0));
            for dark in [false, true] { crate::themes::with_style(st, || crate::theme::with_dark(dark, || {
                for kind in [BlockKind::Text, BlockKind::Heading { level: 2, seq_auto: false }, BlockKind::Todo { done: true }] {
                    for quote in [false, true] {
                        let block = Block::new(kind.clone(), text.clone());
                        let spec = thumb_spec(&block, None, quote);
                        let card = per_byte(&thumb_runs(&block, &spec));
                        let page = per_byte(&crate::rich_text::text::build_runs(&text, &spec, None, None));
                        assert_eq!(card.len(), page.len());
                        for (i, (c, p)) in card.iter().zip(&page).enumerate() {
                            // inline code keeps the card's chip behind it; the editor paints its chip apart
                            let code = text.spans().any(|(r, m)| m.code && r.contains(&i));
                            assert_eq!(c.0, p.0, "{id} dark={dark} {kind:?} quote={quote}: ink at byte {i}");
                            if !code { assert_eq!(c.1, p.1, "{id} dark={dark} {kind:?} quote={quote}: highlight at byte {i}"); }
                        }
                    }
                }
                // plain body text is the theme's ink, and a named colour is the theme's own
                let plain = thumb_spec(&Block::new(BlockKind::Text, text.clone()), None, false);
                assert_eq!(plain.color, crate::editor_theme::Theme::text(), "{id} dark={dark}");
                for h in HUES {
                    let m = Marks { text_color: Some(ColorName(h.into())), ..Default::default() };
                    assert_eq!(crate::rich_text::text::run_colors(&plain, &m).0, crate::editor_theme::text_color(h).unwrap(), "{id} dark={dark} {h}");
                    if let Some(own) = st.palette("color", h) { assert_eq!(crate::editor_theme::text_color(h), Some(own), "{id} {h}"); }
                }
            })); }
        }
    }
}

/// `indent`: room before the title for 批量管理's checkbox; `h`: the card's height (a table file's grid is drawn to it).
pub(crate) fn thumb_page_with(e: &Entry, thumb: &Thumb, pad: f32, indent: f32, h: f32) -> Div {
    if thumb.blocks.is_empty() && e.title.trim().is_empty() {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(img(crate::trash::illus_for("illus/blank-doc.svg")).size(px(64.)))
                .child(div().mt(px(4.)).text_size(px(14.)).line_height(px(22.)).text_color(Theme::text_placeholder()).child(crate::l10n::text("空白文档")))
        } else {
            let mut p = div().size_full().p(px(pad)).overflow_hidden().flex().flex_col();
            p = p.child(div().flex_none().flex().items_start().gap(px(6.)).mb(px(8.)).pl(px(indent))
                .when_some(e.icon.as_ref(), |d, emoji| d.child(div().flex_none().text_size(px(14.)).line_height(px(20.)).child(emoji.clone())))
                .child(div().min_w_0().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::BOLD).child(e.title.clone())));
            // A 画板: its board, drawn to fit the rest of the card.
            if e.meta.kind == crate::doc_kind::DocKind::Board {
                let board = thumb.blocks.iter().find_map(|b| match &b.kind { BlockKind::Board(bd) => Some(bd.clone()), _ => None }).unwrap_or_default();
                return p.child(canvas(|_, _, _| {}, move |bounds, _, window, cx| crate::board::render::paint_card(&board, bounds, window, cx)).flex_1().w_full());
            }
            // A 数据库: its grid's top-left, the rows the card has room for.
            if e.meta.kind == crate::doc_kind::DocKind::Table {
                return p.children(thumb.blocks.first().and_then(|b| thumb.grids.get(&b.id)).map(|g| g.element(bs::scale(), h - pad - 28.)));
            }
            for (i, block) in thumb.blocks.iter().enumerate() {
                let (mt, _) = bs::gap(&block.kind);
                let prev = if i == 0 { 0. } else { bs::gap(&thumb.blocks[i - 1].kind).1 };
                p = p.child(div().flex_none().mt(px(mt.max(prev) * bs::scale())).child(thumb_block(block, 0, None, false, thumb)));
            }
            p
        }
}
