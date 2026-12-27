//! Rendering of the document page: title, meta row and every block kind
//! (design-spec §2–§3). Floating panels are in `overlays.rs`.

use super::core::{self, Pos, TITLE, Unit};
use super::drag::{Flow, Shift};
use crate::rich_text::text::{LayoutCache, RichTextElement, TextSpec};
use super::view::{BoundsMap, Editor, Menu};
use crate::model::*;
use crate::editor_theme::{self as theme, Theme, craft};
use crate::editor_ui::{TipExt, icon};
use gpui::{prelude::FluentBuilder, *};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use rustc_hash::FxHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use crate::design::Pointer;

/// Per-frame render context shared by all blocks.
pub(super) struct R<'a> {
    pub ed: &'a Editor,
    /// The page's units, listed the first time a row asks (only a selection's rows do).
    pub units: Rc<std::cell::OnceCell<Vec<Unit>>>,
    /// Equation numbers before each block that has equations.
    pub eqnos: Rc<HashMap<BlockId, u32>>,
    pub focused: bool,
    pub selected: Rc<HashSet<BlockId>>,
    pub targets: RefCell<Vec<BlockId>>,
    /// A block whose children are list rows of their own (not drawn inside it).
    pub flat: Option<BlockId>,
    pub cache: LayoutCache,
    pub bounds: BoundsMap,
    /// Drawing the drag ghost: a static copy (no handle, selection or caret)
    /// laid out apart from the page.
    pub ghost: bool,
}

/// State computed once per frame and shared by every list item.
#[derive(Default)]
pub(super) struct Frame {
    /// `core.generation` that `units` / `eqnos` were computed at.
    generation: Option<u64>,
    units: Rc<std::cell::OnceCell<Vec<Unit>>>,
    pub eqnos: Rc<HashMap<BlockId, u32>>,
    selected: Rc<HashSet<BlockId>>,
    /// The block selection `selected` was computed for.
    sel: Option<core::BlockSel>,
    focused: bool,
}

/// The blocks whose words hold more than text for something worked out from the whole document:
/// an inline object (a formula, a mention, a reminder…), a link, a comment, a `[TOC]` line. With
/// the generation they were found at, and the last generation such a block was typed in.
#[derive(Default)]
pub(super) struct Rich { at: Option<u64>, ids: rustc_hash::FxHashSet<BlockId>, typed: u64 }

fn row_key(seed: u64, gap: f32, depth: usize, b: &Block, orders: &rustc_hash::FxHashMap<BlockId, String>) -> u64 {
    let mut h = FxHasher::default();
    seed.hash(&mut h);
    gap.to_bits().hash(&mut h);
    depth.hash(&mut h);
    hash_block(b, orders, &mut h);
    h.finish()
}

/// The rows of `list` (at `path`) and of the children with rows of their own, with their keys.
#[allow(clippy::too_many_arguments)]
fn rows(list: &[Block], orders: &rustc_hash::FxHashMap<BlockId, String>, path: &mut Vec<usize>, lead: f32, seed: u64, items: &mut Vec<Item>, keys: &mut Vec<u64>) {
    for (n, (ix, gap)) in visible_with_gaps(list, TOP).into_iter().enumerate() {
        // A nested column starts 8px below its parent (`children_of`).
        let gap = gap + if n == 0 { lead } else { 0. };
        path.push(ix);
        items.push(Item::Block { path: path.clone(), gap });
        keys.push(row_key(seed, gap, path.len(), &list[ix], orders));
        if flattens(&list[ix]) {
            rows(&list[ix].children, orders, path, if holds(&list[ix]).is_some() { 0. } else { 8. }, seed, items, keys);
        }
        path.pop();
    }
}

/// The rows after `c` (a change of the page's shape, the headings as they were) from the last ones
/// (`items`, their keys `base`, listed for the top-level blocks `tops`): those of the top-level
/// blocks it touched and of the first shown after them listed again, the others kept, their paths
/// moved along (a million characters' ~27,000 rows took ~3 ms to list again at each Enter): the rows
/// from `.0` to `.1` replaced by as many as from `.0` to `.2`. None, and nothing changed, when that
/// can't be told.
#[allow(clippy::too_many_arguments)]
pub(super) fn splice_rows(core: &core::Core, items: &mut Vec<Item>, base: &mut Vec<u64>, tops: &mut Vec<BlockId>, c: &core::Changes, orders: &rustc_hash::FxHashMap<BlockId, String>, seed: u64, head: u64, links: u64) -> Option<(usize, usize, usize)> {
    let blocks = &core.doc.blocks;
    let (n, w) = (blocks.len(), tops.len());
    if items.len() != base.len() || items.len() < 2 { return None }
    let told: rustc_hash::FxHashSet<BlockId> = c.ids.iter().chain(&c.moved).copied().filter(|id| *id != TITLE).collect();
    let gone: rustc_hash::FxHashSet<BlockId> = c.gone.iter().copied().collect();
    // the top-level blocks touched, where they were and where they are (looked up, not walked to: a
    // walk over the page's blocks took a millisecond or more, its memory cold)
    let (mut p, mut was_end, mut end) = (usize::MAX, 0, 0);
    for (i, id) in tops.iter().enumerate() {
        if told.contains(id) || gone.contains(id) { p = p.min(i); was_end = i + 1 }
    }
    for id in &told {
        let Some(core::Seg::Child(i)) = core.path(*id).and_then(|p| p.first().copied()) else { continue };
        p = p.min(i);
        end = end.max(i + 1);
    }
    if p == usize::MAX { return None }
    // before `p` and the last `same` as they were
    let same = (n - end.max(p)).min(w - was_end.max(p));
    let q = n - same;
    let delta = n as isize - w as isize;
    // whether the blocks from `p` on are under a folded heading: the headings before, back to one
    // of the first level
    let mut hide: Option<u8> = None;
    let mut stop = u8::MAX;
    for b in blocks[..p].iter().rev() {
        if let BlockKind::Heading { level, .. } = b.kind && level < stop {
            if b.folded { hide = Some(level) }
            stop = level;
            if stop <= 1 { break }
        }
    }
    let rows_from = |ix: usize| 1 + items[1..items.len() - 1].partition_point(|i| matches!(i, Item::Block { path, .. } if path[0] < ix));
    let ia = rows_from(p);
    let mut prev = items[1..ia].iter().rev().find_map(|i| match i { Item::Block { path, .. } if path.len() == 1 => Some(margins(&blocks[path[0]], TOP).1), _ => None });
    let (mut new, mut keys) = (vec![], vec![]);
    let mut ix = p;
    while ix < n {
        let b = &blocks[ix];
        ix += 1;
        if let Some(level) = hide {
            match b.kind {
                BlockKind::Heading { level: l, .. } if l <= level => hide = None,
                _ => continue,
            }
        }
        if let BlockKind::Heading { level, .. } = b.kind && b.folded { hide = Some(level) }
        let (mt, mb) = margins(b, TOP);
        let gap = prev.map(|p| p.max(mt)).unwrap_or(0.);
        prev = Some(mb);
        new.push(Item::Block { path: vec![ix - 1], gap });
        keys.push(row_key(seed, gap, 1, b, orders));
        if flattens(b) { rows(&b.children, orders, &mut vec![ix - 1], if holds(b).is_some() { 0. } else { 8. }, seed, &mut new, &mut keys) }
        // through the first shown after the blocks touched, whose margin above may have changed
        if ix > q { break }
    }
    let was = (ix as isize - delta) as usize;
    let ib = rows_from(was);
    let after = items.split_off(ib);
    items.truncate(ia);
    let made = new.len();
    items.extend(new);
    let from = items.len();
    items.extend(after);
    if delta != 0 { items[from..].iter_mut().for_each(|i| if let Item::Block { path, .. } = i { path[0] = (path[0] as isize + delta) as usize }) }
    base[0] = head;
    *base.last_mut().unwrap() = links;
    base.splice(ia..ib, keys);
    tops.splice(p..was, blocks[p..ix].iter().map(|b| b.id));
    Some((ia, ib, ia + made))
}

fn rich_words(t: &RichText) -> bool {
    t.runs.iter().any(|r| r.marks.inline.is_some() || r.marks.link.is_some() || !r.marks.comments.is_empty())
}

fn rich_block(b: &Block) -> bool {
    rich_words(&b.text) || !b.comments.is_empty() || b.is_toc()
}

impl Editor {
    /// Brings `rich` up to this generation: after typing or Enter, only the blocks changed are looked at.
    fn sync_rich(&mut self) {
        let now = self.core.generation;
        if self.rich.at == Some(now) { return }
        match self.rich.at.and_then(|g| self.core.changes_since(g)) {
            Some(c) => {
                for id in c.ids {
                    let is = if id == TITLE { rich_words(&self.core.doc.title) } else { self.core.block(id).is_some_and(rich_block) };
                    if is || self.rich.ids.contains(&id) { self.rich.typed = now }
                    if is { self.rich.ids.insert(id); } else { self.rich.ids.remove(&id); }
                }
                for id in c.gone { if self.rich.ids.remove(&id) { self.rich.typed = now } }
                // what is worked out from them follows the page's order
                if c.moved.iter().any(|id| self.rich.ids.contains(id)) { self.rich.typed = now }
            }
            None => {
                let mut ids = std::mem::take(&mut self.rich.ids);
                ids.clear();
                self.core.doc.for_each_block(|b| if rich_block(b) { ids.insert(b.id); });
                if rich_words(&self.core.doc.title) { ids.insert(TITLE); }
                self.rich = Rich { at: None, ids, typed: now };
            }
        }
        self.rich.at = Some(now);
    }

    /// Since generation `since`, only blocks holding nothing read from them (`Rich`) changed, were
    /// added or went (plain words typed, Enter in a paragraph), so what was worked out then from the
    /// document's links, comments, formulas and `[TOC]` lines still holds. False for `None`.
    pub(super) fn plain_since(&mut self, since: Option<u64>) -> bool {
        self.sync_rich();
        since.is_some_and(|g| self.rich.typed <= g && self.core.changes_since(g).is_some())
    }

    /// Since generation `since`, only text changed: the blocks, their order and kinds are as they were.
    pub(super) fn same_blocks_since(&self, since: Option<u64>) -> bool {
        since.is_some_and(|g| self.core.text_edits_since(g).is_some())
    }
}

/// One row of the virtualized page.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Item {
    /// Title and meta row.
    Header,
    /// A block (child indices from the top level) and the collapsed margin
    /// above it. The children of text, heading and list blocks get rows of
    /// their own, so a long nested list doesn't make one huge row.
    Block { path: Vec<usize>, gap: f32 },
    /// The click area below the last block.
    Below,
    /// Row n of what is sent to the page (topic.rs), after all of the page's own.
    Topic(usize),
    /// Row n of the older daily notes (days.rs), after those.
    Day(usize),
}

/// What to bring into view once the frame is laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Reveal {
    /// The caret (or the block-selection head), kept 40px from the edges.
    Caret,
    /// A find hit, centred when it isn't comfortably visible.
    Find(Pos),
    /// A block, put 24px below the top.
    Block(BlockId),
    /// The caret's line back at this many px below the page's top (a zoom
    /// keeps the line being read where it was).
    At(f32),
    /// This share of a block's height back at this many px below the page's top (a zoom
    /// with no caret on the page keeps the line in its middle where it was).
    Keep(BlockId, f32, f32),
}

/// How long 放大 / 缩小 takes to reach its size.
const ZOOM_SECS: f32 = 0.16;

/// 放大 / 缩小 on its way: the body size glides `from` → `to` (pt), easing out, `now` being
/// what the last frame drew, and the line being read held where it was each frame.
#[derive(Clone, Copy)]
pub(crate) struct ZoomAnim {
    from: f32, to: f32, now: f32, start: web_time::Instant, hold: Option<Reveal>,
    /// The held line as a row of the list, the share of its height and px below the page's top:
    /// the list puts it back while it lays the rows out (`ListState::keep_at`), so each frame draws
    /// it in place, `hold` mending what is left once they are drawn.
    pin: Option<(usize, f32, f32)>,
}

/// `box-shadow: 0 0 0 1px` around a radius-8 bordered box. (A GPUI shadow
/// fills its whole rect, which shows through a box without a fill.)
fn outer_ring(color: Hsla) -> Div {
    div().absolute().top(px(-2.)).left(px(-2.)).right(px(-2.)).bottom(px(-2.)).rounded(px(9.)).border_1().border_color(color)
}

impl Editor {
    /// Fill and radius of selected blocks: `.block.hovered` while the handle
    /// menu is open, else `.selected-mask`.
    pub(super) fn block_tint(&self) -> (Hsla, f32) {
        if matches!(self.menu, Some(Menu::Block { .. } | Menu::Add { .. })) { (Theme::block_hover(), 8.) } else { (Theme::block_selected(), 6.) }
    }
}

/// An item that is only a picture, a file or an embedded page (`- ![[Plan.docx]]`): what it holds is drawn on
/// its own line, beside its mark, not under an empty one. How far down the mark sits, to be level with a file's card.
pub(super) fn holds(b: &Block) -> Option<f32> {
    if !b.kind.is_list() || b.folded || !b.text.is_empty() { return None }
    let first = b.children.first()?;
    match &first.kind {
        BlockKind::Embed { .. } if first.file_embed().is_some() => Some(super::attach::CHIP_H / 2.),
        BlockKind::Image { .. } | BlockKind::Embed { .. } => Some(0.),
        _ => None,
    }
}

/// Text, heading and list blocks whose children are drawn as separate rows.
pub(super) fn flattens(b: &Block) -> bool {
    !b.children.is_empty()
        && !b.folded
        && b.kind.nests()
}

/// Changes whenever a block's subtree may lay out differently (its own row
/// only when its children are rows of their own).
///
/// Text is keyed by length only: the list re-measures every visible row each
/// frame anyway, so a same-length edit (⌘B on a whole paragraph) can at worst
/// leave an off-screen row's cached height stale until it scrolls into view.
/// Hashing the text itself costs ~3ms per keystroke on a 1M-character page
/// (73k blocks), measured with harness/perf/b1m.txt.
pub(super) fn hash_block(b: &Block, orders: &rustc_hash::FxHashMap<BlockId, String>, h: &mut impl Hasher) {
    b.id.hash(h);
    std::mem::discriminant(&b.kind).hash(h);
    b.text.text.len().hash(h);
    b.text.runs.len().hash(h);
    (b.folded, holds(b).map(f32::to_bits)).hash(h);
    match &b.kind {
        BlockKind::Heading { level, .. } => (level, orders.get(&b.id)).hash(h),
        BlockKind::Code { wrap, show_code, lines, .. } => (wrap, show_code, lines).hash(h),
        BlockKind::Image { src, width, height, caption, crop, .. } => {
            (src, width.map(f32::to_bits), height.map(f32::to_bits), caption.as_ref().map(String::len), crop.map(|c| c.map(f32::to_bits))).hash(h)
        }
        BlockKind::Column { ratio } => ratio.to_bits().hash(h),
        BlockKind::File(f) => (&f.src, &f.name, f.view).hash(h),
        BlockKind::Embed { view, height } => (view, height.map(f32::to_bits)).hash(h),
        BlockKind::Html(s) => (s.source.len(), &s.name, s.view).hash(h),
        BlockKind::Board(bd) => bd.height.to_bits().hash(h),
        BlockKind::DataTable(t) => (&t.src, t.height.to_bits()).hash(h),
        BlockKind::Table(t) => {
            t.col_widths.iter().for_each(|w| w.to_bits().hash(h));
            (t.header_rows, t.header_col, t.caption.as_ref().map(String::len), &t.nowrap).hash(h);
            for row in &t.rows {
                for cell in row {
                    (cell.colspan, cell.rowspan, &cell.bg, &cell.valign).hash(h);
                    cell.blocks.iter().for_each(|b| hash_block(b, orders, h));
                }
            }
        }
        _ => {}
    }
    b.children.len().hash(h);
    if !flattens(b) {
        b.children.iter().for_each(|c| hash_block(c, orders, h));
    }
}

/// Inherited per-subtree settings.
#[derive(Clone, Copy)]
pub(super) struct Env {
    /// List nesting depth (marker style cycles with it).
    pub depth: usize,
    /// Inside a table cell (14/22 text, no handles).
    pub cell: bool,
    /// Text color override from a quote or callout.
    pub color: Option<Hsla>,
    /// Inside a callout: its children show no handle of their own; hovering
    /// them targets the callout.
    pub in_callout: bool,
    /// A block of the page itself (not nested in another block).
    pub root: bool,
    /// Inside a grid column (no bottom margins).
    pub column: bool,
    /// In a row of pictures (`fdl_core::picture::picture_row`): a picture fills its column.
    pub row: bool,
    /// Inside a quote (marks dimmed, see `TextSpec::dim_marks`).
    pub quote: bool,
    /// Width of the text column this subtree lays out in (0 in table cells).
    pub width: f32,
    /// In a table column whose 自动换行 is off (and not being typed in): each line kept to one row,
    /// cut with an ellipsis.
    pub nowrap: bool,
}

const TEXT_PLACEHOLDER: &str = "输入“/”快速插入内容";
/// 打字机模式 holds the caret's line this far down the page (0.5: the middle).
pub(super) const TYPEWRITER_LINE: f32 = 0.5;
/// 段落聚焦: the other paragraphs' opacity, and how long a change of paragraph eases (s).
const FOCUS_DIM: f32 = 0.3;
const FOCUS_FADE: f32 = 0.15;

pub(super) fn margins(b: &Block, env: Env) -> (f32, f32) {
    if env.cell {
        return (0., 0.);
    }
    let g = gaps();
    let (mt, mb) = match &b.kind {
        BlockKind::Heading { level, .. } => g.heading[(*level).clamp(1, 9) as usize - 1],
        // Decorated blocks and code keep a little more air than text.
        BlockKind::Code { .. } | BlockKind::Callout { .. } => (16., 16.),
        // `.table`: 12 above and below.
        BlockKind::Table(_) => g.table,
        // `.paragraph` padding: one block every 35pt.
        _ => (g.text, g.text),
    };
    // Grid columns: no bottom margins inside a column.
    (mt, if env.column { 0. } else { mb })
}

/// The numbers `margins` gives, for the theme drawn now: they come from the theme's properties by
/// name, which cost more than walking a long document's blocks, so they are looked up once a
/// theme generation (it moves with the theme, 正文字号 and 段间距).
#[derive(Clone, Copy)]
struct Gaps { key: (u64, usize, bool), heading: [(f32, f32); 9], table: (f32, f32), text: f32 }

fn gaps() -> Gaps {
    thread_local! { static GAPS: std::cell::Cell<Option<Gaps>> = const { std::cell::Cell::new(None) }; }
    let key = (crate::themes::generation(), crate::themes::active() as *const _ as usize, crate::prefs::feishu());
    GAPS.with(|c| match c.get() {
        Some(g) if g.key == key => g,
        _ => {
            let g = Gaps {
                key,
                heading: std::array::from_fn(|i| { let m = theme::heading_metrics(i as u8 + 1); (m.mt, m.mb) }),
                table: if key.2 { (29.5, 22.) } else { (16., 16.) },
                text: theme::block_gap(),
            };
            c.set(Some(g));
            g
        }
    })
}

/// The space between `a` and `b` right under it, both at the top of a page.
pub(super) fn gap_between(a: &Block, b: &Block) -> f32 { let mut a = a.clone(); a.folded = false; visible_with_gaps(&[a, b.clone()], TOP).get(1).map_or(0., |g| g.1) }

/// Indices of the blocks shown in `list` (a folded heading hides what follows
/// it up to the next heading of the same or a higher level), each with the
/// collapsed margin above it.
pub(super) fn visible_with_gaps(list: &[Block], env: Env) -> Vec<(usize, f32)> {
    let mut out = vec![];
    let mut prev_mb: Option<f32> = None;
    let mut hide_below: Option<u8> = None;
    for (i, b) in list.iter().enumerate() {
        if let Some(level) = hide_below {
            match b.kind {
                BlockKind::Heading { level: l, .. } if l <= level => hide_below = None,
                _ => continue,
            }
        }
        if let BlockKind::Heading { level, .. } = b.kind
            && b.folded
        {
            hide_below = Some(level);
        }
        let (mt, mb) = margins(b, env);
        out.push((i, prev_mb.map(|p| p.max(mt)).unwrap_or(0.)));
        prev_mb = Some(mb);
    }
    out
}

pub(super) fn record_bounds(id: BlockId, map: BoundsMap) -> impl IntoElement {
    canvas(
        move |b, _, _| {
            map.borrow_mut().insert(id, super::drag::undrawn(b));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The document-wide `katexEqnNo` counter at each block with equations.
pub(crate) fn equation_numbers(doc: &crate::model::Document) -> HashMap<BlockId, u32> {
    let mut out = HashMap::new();
    let mut n = 0;
    doc.for_each_block(|b| {
        if !b.text.text.contains('\u{fffc}') {
            return;
        }
        let mut here = 0;
        for (r, m) in b.text.spans() {
            if let Some(src) = m.inline.as_ref().and_then(crate::model::Inline::equation) {
                here += crate::rich_text::math::numbers_in(src) * (r.len() / 3) as u32;
            }
        }
        if here > 0 || n > 0 {
            out.insert(b.id, n);
        }
        n += here;
    });
    out
}

impl R<'_> {
    /// `units`, listed now if no row asked yet this frame.
    pub fn units(&self) -> &[Unit] { self.units.get_or_init(|| self.ed.core.units()) }

    fn text_el(&self, id: BlockId, text: &RichText, mut spec: TextSpec, align: Align, placeholder: Option<SharedString>) -> RichTextElement {
        let core = &self.ed.core;
        let bm = core.in_block_mode() || self.ghost;
        let sel = core.sel;
        spec.link_underline = !bm && self.focused && sel.head.block == id;
        spec.files = self.ed.in_vault();
        spec.tones = self.ed.tones_of(id);
        // Vim's Visual covers the character under the caret, and the caret stays shown in it.
        let visual = !bm && self.ed.vim_in_visual();
        let selection = if bm { None } else if visual { self.ed.vim_visual_range_in(id, self.units()) } else if sel.is_collapsed() { None }
            // within one block: no need of the page's units (listing them took a frame ~3 ms in a million characters)
            else if sel.anchor.block == sel.head.block { (sel.head.block == id).then(|| { let (s, e) = core.ordered(); s.offset..e.offset }) }
            else { core.range_in(id, self.units()) };
        let caret_here = !bm && core.cell_sel.is_none() && sel.head.block == id && (sel.is_collapsed() || visual);
        RichTextElement {
            id,
            text: text.clone(),
            spec,
            align,
            placeholder,
            placeholder_color: None,
            placeholder_dx: 0.,
            selection,
            secondary_ends: self.ed.multi_ends.iter().filter(|p| p.block == id).map(|p| p.offset).collect(),
            secondary: if bm || core.extra.is_empty() || !self.ed.multi_allowed() { Vec::new() } else {
                core.extra.iter().filter_map(|s| {
                    if s.is_collapsed() && !(self.focused && self.ed.caret_visible) { return None }
                    core.selection_range(*s, id, self.units()).filter(|r| !r.is_empty() || s.is_collapsed())
                }).collect()
            },
            caret: caret_here.then_some(sel.head.offset),
            caret_row_end: caret_here && self.ed.caret_row_end == Some((id, sel.head.offset)),
            marked: self.ed.marked.as_ref().filter(|(b, _)| *b == id && !self.ghost).map(|(_, r)| r.clone()),
            cache: self.cache.clone(),
            show_caret: caret_here && self.focused && self.ed.caret_visible && !self.ed.read_only,
            block_caret: !self.ghost && self.ed.vim_block_caret(),
            line_select: visual && self.ed.vim.is_visual_line(),
            highlight: None,
            found: if self.ghost { vec![] } else { self.ed.find_hits(id) },
            kept: if self.ghost || self.ed.attached.is_empty() { vec![] } else { self.ed.attached_in(id, self.units()) },
            spelling: if self.ghost { vec![] } else { self.ed.spell_marks(id, text) },
            comments: if self.ghost { vec![] } else { self.ed.comment_runs(id, text) },
            eq_counter: self.eqnos.get(&id).copied().unwrap_or(0),
            button_edit: if self.ghost { None } else { self.ed.button_preview(id) },
            scroll: None,
            fit_content: false,
            inert: false,
            glide: (caret_here && self.focused && !self.ghost && !self.ed.read_only && crate::prefs::smooth_caret()).then(|| self.ed.caret_glide.clone()),
        }
    }

    /// The code column. Unwrapped code scrolls sideways in it, with the wide
    /// table's thin scrollbar in the padding `below` the last line (#161).
    fn code_column(&self, id: BlockId, wrap: bool, el: RichTextElement, below: f32) -> AnyElement {
        if wrap {
            return div().flex_1().min_w_0().overflow_hidden().child(el).into_any_element();
        }
        let (scroll, bar) = self.ed.code_hscroll.borrow_mut().entry(id).or_insert_with(|| (ScrollHandle::new(), Default::default())).clone();
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .child(div().id(("code-scroll", id.0)).w_full().flex().overflow_x_scroll().track_scroll(&scroll).child(RichTextElement { fit_content: true, ..el }))
            .child(super::scrollbar::table_scrollbar(scroll, bar).absolute().left_0().right_0().bottom(px(-below)).h(px(12.)))
            .into_any_element()
    }

    fn caret_in_empty(&self, b: &Block) -> bool {
        let s = self.ed.core.sel;
        self.focused && !self.ed.core.in_block_mode() && s.is_collapsed() && s.head.block == b.id && b.text.is_empty()
    }

    /// An empty body (a single empty paragraph) keeps its hint even while the caret is in the title.
    fn only_empty_block(&self, b: &Block) -> bool {
        matches!(self.ed.core.doc.blocks.as_slice(), [only] if only.id == b.id && b.text.is_empty() && b.children.is_empty())
    }

    fn block_placeholder(&self, b: &Block, env: Env) -> Option<SharedString> {
        let show_text_hint = (self.caret_in_empty(b) || self.only_empty_block(b)) && self.ed.slash.is_none();
        block_placeholder(&b.kind, b.text.is_empty(), env.cell, self.ed.read_only, show_text_hint)
    }

    fn spec_for(&self, b: &Block, env: Env) -> TextSpec {
        if crate::prefs::feishu() { return self.spec_for_feishu(b, env); }

        let st = theme::style();
        let mut spec = TextSpec::body();
        if env.cell {
            spec.size = theme::doc_len(st.num("table.size"));
            spec.line_height = theme::doc_len(st.num("table.line-height"));
        }
        if env.nowrap { spec.wrap = false; spec.ellipsis = true; }
        if let BlockKind::Heading { level, .. } = b.kind {
            let m = theme::heading_metrics(level);
            spec.size = m.size;
            spec.line_height = m.line_height;
            spec.weight = theme::heading_weight(level);
            if let Some(c) = theme::heading_color(level) { spec.color = c; }
            let f = theme::heading_font(level);
            if f != theme::body_font() { spec.font = Some(f); }
        }
        spec.dim_marks = env.quote;
        if env.quote {
            if let Some(c) = st.color("quote.color") { spec.color = c; }
            spec.italic = st.flag("quote.italic");
        }
        if let Some(c) = env.color {
            spec.color = c;
        }
        if let BlockKind::Todo { done: true } = b.kind {
            spec.color = Theme::todo_done();
            spec.strike_all = st.flag("done.strike");
        }
        footnote_def_style(b, &mut spec, Theme::text_caption());
        spec
    }

    /// A column of sibling blocks with collapsed margins and heading folding.
    pub fn blocks(&self, list: &[Block], env: Env, cx: &mut Context<Editor>) -> Div {
        let mut col = div().flex().flex_col().w_full();
        // While blocks move: the container these are in, to make room in.
        let flow = list.first().filter(|_| !self.ghost && self.ed.drag_fx_live()).and_then(|b| self.ed.core.parent_of(b.id)).map(|p| Flow::In(p.id));
        let mut slot = flow.and_then(|f| self.ed.drag_slot_at(f));
        for (i, gap) in visible_with_gaps(list, env) {
            if slot.is_some_and(|at| at <= i) {
                slot = None;
                col = col.child(self.ed.slot_el());
            }
            // Nested rows are drawn here rather than by `render_item`, so a
            // block's fill has to be applied on this wrapper.
            let el = div()
                .mt(px(gap))
                .when_some(self.ed.mark_fill(list[i].id), |d, fill| d.rounded(px(3.)).bg(fill))
                .child(self.block(&list[i], list, i, Env { root: false, ..env }, cx));
            col = col.child(Shift::wrap(el, flow.and_then(|f| self.ed.drawn_shift(f, i, list[i].id))));
        }
        if slot.is_some() {
            col = col.child(self.ed.slot_el());
        }
        col
    }

    pub(super) fn block(&self, b: &Block, siblings: &[Block], idx: usize, env: Env, cx: &mut Context<Editor>) -> AnyElement {
        if crate::prefs::feishu() { return self.block_feishu(b, siblings, idx, env, cx); }

        if !env.cell && !env.in_callout && !matches!(b.kind, BlockKind::Column { .. }) && !self.ghost {
            self.targets.borrow_mut().push(b.id);
        }
        let content: AnyElement = match &b.kind {
            BlockKind::Text | BlockKind::Heading { .. } => self.text_block(b, env, cx),
            BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Todo { .. } => self.list_item(b, siblings, idx, env, cx),
            BlockKind::Code { lang, wrap, .. } => self.code_block(b, lang, *wrap, cx),
            // The focus decoration: a 4pt bar at the column edge, the text
            // 12pt after it and unchanged.
            BlockKind::Quote => {
                let (indent, bar) = (theme::style().num("quote.indent"), theme::style().num("quote.bar"));
                let rtl = block_rtl(b);
                div()
                    .relative()
                    .when(!rtl, |d| d.pl(px(indent)))
                    .when(rtl, |d| d.pr(px(indent)))
                    .child(div().absolute().when(!rtl, |d| d.left_0()).when(rtl, |d| d.right_0()).top_0().bottom_0().w(px(bar)).rounded(px((bar / 4.).min(1.))).bg(Theme::quote_bar()))
                    .child(self.blocks(&b.children, Env { quote: true, width: env.width - indent, ..env }, cx))
                    .into_any_element()
            }
            BlockKind::Callout { emoji, bg, border, text_color, .. } => {
                let bgc = bg.as_ref().and_then(|c| theme::callout_bg(&c.0)).unwrap_or(theme::c(craft::O50));
                let bc = border.as_ref().and_then(|c| theme::callout_border(&c.0)).unwrap_or(theme::c(craft::O200));
                let tc = text_color.as_ref().and_then(|c| theme::text_color(&c.0)).or(env.color);
                let id = b.id;
                let rtl = block_rtl(b);
                // `.docx-callout-block.hovered` (handle menu open): `--B200` ring;
                // `.selected`: `--text-link-hover` border. Both drop the fill
                // so the block tint shows.
                let menu_on = matches!(&self.ed.menu, Some(Menu::Block { block, .. }) | Some(Menu::Add { block, .. }) if *block == id);
                let selected = !menu_on && self.selected.contains(&id);
                // Block decoration: a tinted field, radius 3; the rim
                // is the chosen border colour, faint.
                let st = theme::style();
                div()
                    .relative()
                    .flex()
                    .when(rtl, |d| d.flex_row_reverse())
                    .px(px(st.num("callout.pad-x")))
                    .py(px(st.num("callout.pad-y")))
                    .rounded(px(st.num("callout.radius")))
                    .map(|d| match st.num("callout.border").round() as i32 { ..=0 => d, 1 => d.border_1(), _ => d.border_2() })
                    .border_color(if menu_on {
                        Theme::code_hover_ring()
                    } else if selected {
                        Theme::primary_500()
                    } else {
                        bc.opacity(0.45)
                    })
                    .when(!menu_on && !selected, |d| d.bg(bgc))
                    .when(menu_on, |d| {
                        d.child(outer_ring(Theme::code_hover_ring()))
                    })
                    .child(
                        div()
                            .id(("callout-emoji", id.0))
                            .flex_none()
                            .size(px(24.))
                            .mt(px((super::emoji_picker::callout_emoji_height(b.children.first().map(|c| &c.kind)) - 24.) / 2.))
                            .rounded(px(4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(20.))
                            .line_height(px(24.))
                            .cursor_control()
                            .hover(|s| s.bg(Theme::fill_hover()))
                            .tip_above(crate::l10n::text("点击更换图标"), None)
                            .child(emoji.clone())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |e, _, window, cx| {
                                    cx.stop_propagation();
                                    e.toggle_emoji_picker(super::emoji_picker::EmojiTarget::Callout(id), window, cx);
                                }),
                            ),
                    )
                    .child(div().flex_1().min_w_0().when(!rtl, |d| d.ml(px(10.))).when(rtl, |d| d.mr(px(10.))).child(self.blocks(&b.children, Env { color: tc, in_callout: true, width: env.width - 64., ..env }, cx)))
                    .into_any_element()
            }
            // The default separator ('light'): a dotted rule, 1.5pt dots
            // every 5pt at half the text colour.
            BlockKind::Divider => divider(20., Theme::separator_dots()),
            BlockKind::Image { .. } => self.image(b, env, cx),
            BlockKind::SubPageList => self.sub_page_list(b, cx),
            BlockKind::Html(source) => self.html_widget(b, source, cx),
            BlockKind::Countdown(c) => self.countdown(b, c, cx),
            BlockKind::Board(bd) => self.board_block(b, bd, cx),
            BlockKind::DataTable(t) => self.datatable_block(b, t, cx),
            BlockKind::File(f) => self.file(b, f, env, cx),
            BlockKind::Embed { view, height } => self.embed_block(b, *view, *height, env, cx),
            BlockKind::Table(t) if self.ghost => self.ghost_table(b, t, env.width, cx),
            BlockKind::Table(t) => self.table(b, t, env.root, env.width, cx),
            BlockKind::Grid => self.grid(b, env, cx),
            BlockKind::Column { .. } => self.blocks(&b.children, env, cx).into_any_element(),
            BlockKind::Raw { tag, .. } => div()
                .px(px(12.))
                .py(px(8.))
                .rounded(px(5.))
                .bg(Theme::bg_overlay())
                .text_size(px(13.))
                .line_height(px(20.))
                .text_color(Theme::text_caption())
                .child(crate::localized_format!("<{tag}> 本地版暂不支持编辑，已原样保留", "<{tag}> Editing is not supported; original content is preserved"))
                .into_any_element(),
        };
        let atomic_sel = !self.ghost
            && !b.kind.has_text()
            && !b.kind.is_container()
            && !self.ed.core.in_block_mode()
            && !self.ed.core.sel.is_collapsed()
            && self.ed.core.atomic_selected_by(b.id, || self.units());
        let atomic_caret = !self.ghost
            && !b.kind.has_text()
            && !b.kind.is_container()
            && !matches!(b.kind, BlockKind::Table(_) | BlockKind::Image { .. } | BlockKind::File(_) | BlockKind::Html(_) | BlockKind::Embed { .. })
            && self.ed.core.sel.is_collapsed()
            && self.ed.core.sel.head.block == b.id
            && !self.ed.core.in_block_mode();
        let selected = self.selected.contains(&b.id) || atomic_sel;
        let handle = (!env.cell && !env.in_callout && !self.ghost && self.ed.handle_block() == Some(b.id))
            .then(|| {
                let first_line = match &b.kind {
                    BlockKind::Text | BlockKind::Heading { .. } | BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Todo { .. } => {
                        self.spec_for(b, env).line_height
                    }
                    // Level with the toolbar row at the block top.
                    BlockKind::Code { .. } => 32.,
                    _ => 26.,
                };
                self.ed.handle(b.id, first_line, cx)
            })
            .flatten();
        // `.background-mask`: behind the block, inset like the selection
        // mask; a flattened subtree's rows continue it below.
        let bg = b.bg.as_ref().filter(|_| b.kind.takes_bg()).and_then(|c| theme::block_bg(&c.0)).map(|fill| {
            // Block decoration: 7pt past the column, 9pt above and
            // below (so neighbours with the same decoration merge), radius 3.
            let m = div().absolute().top(px(-9.)).left(px(-7.)).right(px(-7.)).bottom(px(-9.)).bg(fill);
            if self.flat == Some(b.id) { m.rounded_t(px(3.)) } else { m.rounded(px(3.)) }
        });
        div()
            .relative()
            .w_full()
            .children(bg)
            .child(content)
            .child(record_bounds(b.id, self.bounds.clone()))
            .children(block_probe(b, self.ghost))
            .children(handle)
            .children(self.fold_button(b, env, cx))
            .when(!self.ghost && self.ed.is_dragged(b.id), |d| d.opacity(0.))
            .children(self.ed.drop_flash_el(b.id).filter(|_| !self.ghost))
            .when(atomic_caret && self.focused, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .rounded(px(4.))
                        .border_2()
                        .border_color(Theme::primary_500()),
                )
            })
            // A table draws its own selection (tinted bars and cells).
            .when(selected && !matches!(b.kind, BlockKind::Table(_) | BlockKind::File(_) | BlockKind::Html(_) | BlockKind::Embed { .. }), |d| {
                // Rows of a flattened subtree continue the highlight below.
                let (tint, r) = self.ed.block_tint();
                let hl = div().absolute().top_0().left(px(-2.)).right(px(-2.)).bottom_0().bg(tint);
                d.child(if self.flat == Some(b.id) { hl.rounded_t(px(r)) } else { hl.rounded(px(r)) })
            })
            .into_any_element()
    }

    /// `.fold-handler`: an 18×16 box (2px left padding) 20px left of the
    /// block, shown while the block is hovered and always once folded. The
    /// triangle turns −90° over .2s ease-out.
    fn fold_button(&self, b: &Block, env: Env, cx: &mut Context<Editor>) -> Option<AnyElement> {
        if env.cell || env.in_callout || self.ghost || !self.ed.core.can_fold(b.id) {
            return None;
        }
        if !b.folded && self.ed.handle_block() != Some(b.id) {
            return None;
        }
        let top = (self.spec_for(b, env).line_height - 16.) / 2.;
        // Grid columns drop the padding; a quote's own children sit left of its bar.
        let (edge, pad) = match self.ed.core.parent_of(b.id).map(|p| &p.kind) {
            Some(BlockKind::Column { .. }) => (-20., 0.),
            Some(BlockKind::Quote) => (-34., 2.),
            _ => (-20., 2.),
        };
        let rtl = block_rtl(b);
        let k = match self.ed.fold_anim {
            Some((id, t0)) if id == b.id => (t0.elapsed().as_secs_f32() / 0.2).min(1.),
            _ => 1.,
        };
        let eased = 1. - (1. - k).powi(3);
        let turn = if b.folded { eased } else { 1. - eased };
        let id = b.id;
        Some(
            div()
                // A new id per state, so the open tooltip restarts with the new label.
                .id((if b.folded { "unfold" } else { "fold" }, id.0))
                .group("fold-handler")
                .absolute()
                .when(!rtl, |d| d.left(px(edge)).pl(px(pad)))
                .when(rtl, |d| d.right(px(edge)).pr(px(pad)))
                .top(px(top))
                .w(px(16. + pad))
                .h(px(16.))
                .cursor_control()
                .child(
                    icon("triangle-down", 16., Theme::icon())
                        .group_hover("fold-handler", |s| s.text_color(Theme::text()))
                        .with_transformation(Transformation::rotate(radians(if rtl { std::f32::consts::FRAC_PI_2 } else { -std::f32::consts::FRAC_PI_2 } * turn))),
                )
                .tip_above(if b.folded { crate::l10n::text("展开") } else { crate::l10n::text("收起") }, None)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |e, _, window, cx| {
                        cx.stop_propagation();
                        let selection = (e.core.sel, e.core.block_sel);
                        e.core.toggle_fold(id);
                        e.core.fix_selection();
                        e.keep_read_only_fold();
                        e.fold_anim = Some((id, web_time::Instant::now()));
                        if selection == (e.core.sel, e.core.block_sel) {
                            e.changed_preserving_viewport(window, cx);
                        } else {
                            // A caret hidden by the fold was moved to its heading.
                            e.changed(window, cx);
                        }
                    }),
                )
                .into_any_element(),
        )
    }

    fn text_block(&self, b: &Block, env: Env, cx: &mut Context<Editor>) -> AnyElement {
        if crate::prefs::feishu() { return self.text_block_feishu(b, env, cx); }

        let spec = self.spec_for(b, env);
        if !env.cell && self.ed.toc_shown(b, self.focused) { return self.toc(b, spec.size, spec.line_height, cx) }
        let placeholder = self.block_placeholder(b, env);
        let (lh, size, weight) = (spec.line_height, spec.size, spec.weight);
        let align = if b.align == Align::Justify && (env.cell || matches!(b.kind, BlockKind::Heading { .. })) { Align::Left } else { b.align };
        let mut el = self.text_el(b.id, &b.text, spec, align, placeholder);
        el.spec.first_line_indent = !env.cell && !env.quote && !env.in_callout && env.depth == 0 && self.ed.source_index.is_none() && crate::themes::indent_body(b);
        // A doc whose only block is empty shows the "first-line placeholder"
        // instead: #8f959e (measured) and 2px in from the content edge.
        if matches!(b.kind, BlockKind::Text) && self.only_empty_block(b) {
            el.placeholder_color = Some(Theme::text_placeholder());
            el.placeholder_dx = 2.;
        }
        let BlockKind::Heading { .. } = b.kind else {
            return div().child(el).child(self.children_of(b, env, cx)).into_any_element();
        };
        // `.heading-order`: a flex row of number + text, on one baseline.
        let rtl = block_rtl(b);
        let line = match self.ed.heading_orders.get(&b.id) {
            Some(order) => div()
                .flex()
                .when(rtl, |d| d.flex_row_reverse())
                .child(
                    div()
                        .flex_none()
                        .h(px(lh))
                        .px(px(2.))
                        .when(!rtl, |d| d.mr(px(6.)))
                        .when(rtl, |d| d.ml(px(6.)))
                        .rounded(px(2.))
                        .flex()
                        .items_center()
                        .whitespace_nowrap()
                        .font_family(theme::DOC_UI_FONT)
                        .font_weight(weight)
                        .text_size(px(size))
                        .text_color(Theme::text_caption())
                        .child(order.clone()),
                )
                .child(div().flex_1().min_w_0().child(el))
                .into_any_element(),
            None => el.into_any_element(),
        };
        div().child(line).child(self.children_of(b, env, cx)).into_any_element()
    }

    fn children_of(&self, b: &Block, env: Env, cx: &mut Context<Editor>) -> Div {
        if crate::prefs::feishu() { return self.children_of_feishu(b, env, cx); }

        let rtl = block_rtl(b);
        if b.children.is_empty() || b.folded || self.flat == Some(b.id) {
            // The first child about to be dropped in.
            if b.children.is_empty() && !self.ghost && self.ed.drag_slot_at(Flow::In(b.id)) == Some(0) {
                let indent = theme::style().num("list.indent");
                return div().when(!rtl, |d| d.pl(px(indent))).when(rtl, |d| d.pr(px(indent))).child(self.ed.slot_el());
            }
            return div();
        }
        let indent = theme::style().num("list.indent");
        div().when(!rtl, |d| d.pl(px(indent))).when(rtl, |d| d.pr(px(indent))).mt(px(if holds(b).is_some() { 0. } else { theme::block_gap() })).child(self.blocks(&b.children, Env { depth: env.depth + 1, width: env.width - indent, ..env }, cx))
    }

    fn list_item(&self, b: &Block, siblings: &[Block], idx: usize, env: Env, cx: &mut Context<Editor>) -> AnyElement {
        if crate::prefs::feishu() { return self.list_item_feishu(b, siblings, idx, env, cx); }

        let spec = self.spec_for(b, env);
        let lh = spec.line_height;
        let id = b.id;
        // An item that reads right to left (see `text::row_starts`) keeps its
        // marker on the right, beside the text.
        let rtl = b.align == crate::model::Align::Left && crate::bidi::rtl_line(b.text.text.split('\n').next().unwrap_or(""));
        let marker: AnyElement = match b.kind {
            // Drawn rather than typeset so the dot size (5.5) and its centring
            // on the line don't depend on how the font's bullet glyph renders.
            // Bullets: text-coloured dots (hollow on the second level).
            BlockKind::Bullet => {
                let c = theme::style().color("bullet.color").unwrap_or_else(Theme::text);
                let dot = div().size(px(5.)).flex_none();
                let dot = match env.depth % 3 {
                    0 => dot.rounded_full().bg(c),
                    1 => dot.rounded_full().border_1().border_color(c),
                    _ => dot.size(px(4.5)).rounded(px(1.)).bg(c),
                };
                div().w(px(18.)).when(!rtl, |d| d.pl(px(5.)).mr(px(6.))).when(rtl, |d| d.pr(px(5.)).ml(px(6.)).justify_end()).flex().child(dot).into_any_element()
            }
            BlockKind::Ordered { .. } => div()
                .id(("ordered-number", id.0))
                .rounded(px(3.))
                .when(!self.ed.read_only, |d| d.cursor_control().hover(|s| s.bg(Theme::fill_hover())))
                .on_mouse_down(MouseButton::Left, cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if !e.read_only { e.open_ordered_number(id, env.depth, ev.position, window, cx); }
                }))
                .min_w(px(18.))
                .px(px(1.))
                .when(!rtl, |d| d.mr(px(6.)))
                .when(rtl, |d| d.ml(px(6.)))
                .whitespace_nowrap()
                .font_family(theme::DOC_UI_FONT)
                .text_size(px(spec.size))
                .text_color(theme::style().color("number.color").unwrap_or_else(Theme::text))
                .child(core::ordered_marker(core::ordered_number(siblings, idx), env.depth))
                .into_any_element(),
            _ => {
                // The task box: a rounded square, hairline grey open,
                // accent-filled with a white check when done.
                let done = matches!(b.kind, BlockKind::Todo { done: true });
                let st = theme::style();
                let (box_size, fill) = (st.num("task.size"), st.color("task.checked").unwrap_or_else(Theme::primary));
                let check = st.color("task.check").unwrap_or_else(gpui::white);
                div()
                    .id(("todo", id.0))
                    .size(px(box_size))
                    .when(!rtl, |d| d.mr(px(8.)))
                    .when(rtl, |d| d.ml(px(8.)))
                    .rounded(px(st.num("task.radius")))
                    .border_1()
                    .when(!done, |d| d.border_color(crate::theme::lift(Theme::todo_box(), 3.)).bg(crate::theme::raised(Theme::bg_body())).hover(|s| s.border_color(Theme::primary())))
                    .when(done, |d| d.border_color(fill).bg(fill))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_control()
                    .when(done, |d| d.child(icon("todo-check", (box_size * 13. / 17.).round(), check)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, _, window, cx| {
                            cx.stop_propagation();
                            window.focus(&e.focus, cx);
                            e.core.toggle_todo(id);
                            e.changed_preserving_viewport(window, cx);
                        }),
                    )
                    .into_any_element()
            }
        };
        let el = self.text_el(b.id, &b.text, spec, b.align, None);
        // A to-do row has no fill of its own, hovered or holding the caret, as no other block does (#658).
        div()
            .child(
                div()
                    .id(("row", id.0))
                    .flex()
                    // (its line is the one of what it holds, drawn right after it)
                    .when_some(holds(b), |d, down| d.h_0().relative().top(px((down - lh / 2.).max(0.))))
                    .when(rtl, |d| d.flex_row_reverse())
                    .child(
                        div()
                            .flex_none()
                            .h(px(lh))
                            .flex()
                            .items_center()
                            .child(marker),
                    )
                    .child(div().flex_1().min_w_0().child(el)),
            )
            .child(self.children_of(b, env, cx))
            .into_any_element()
    }

    fn code_block(&self, b: &Block, lang: &str, wrap: bool, cx: &mut Context<Editor>) -> AnyElement {
        if self.ed.source_index.is_none() && crate::prefs::feishu() { return self.code_block_feishu(b, lang, wrap, cx); }

        let id = b.id;
        let g = SharedString::from(format!("code-{}", id.0));
        let st = theme::style();
        let (code_size, code_line, radius) = (theme::doc_len(st.num("pre.size")), theme::doc_len(st.num("pre.line")), st.num("pre.radius"));
        // 显示行号 off on this block: no gutter, the code at the plain padding.
        let gutter_w = if st.flag("pre.numbers") && code_lines(b) { GUTTER_W } else { 0. };
        // SF Mono 13 on a 20pt line.
        let spec = TextSpec {
            size: code_size,
            line_height: code_line,
            weight: FontWeight::NORMAL,
            color: Theme::code_text(),
            mono: true,
            strike_all: false,
            wrap,
            letter_spacing: 0.,
            first_line_indent: false,
            dim_marks: false,
            link_underline: false,
            tones: None,
            doc_font: true,
            font: None,
            italic: false,
            font_runs: None,
            metrics: None,
            breaks: None,
            shift: Point::default(),
            caption_math: false,
            ellipsis: false,
            files: false,
        };
        // Line numbers follow the wrapped rows of the last layout.
        let rows_per_line: Vec<usize> = {
            let hard = b.text.text.split('\n').count();
            let mut v = vec![1; hard];
            if wrap && let Some(rows) = self.ed.code_rows.get(&id) {
                for (n, r) in v.iter_mut().zip(rows) {
                    *n = (*r).max(1);
                }
            }
            v
        };
        let mut el = self.text_el(id, &b.text, spec, Align::Left, None);
        if let Some(src) = &self.ed.source_index {
            let part = src.page(&self.ed.core, id);
            let spans = src.colors(part.start, b.text.text.len());
            el.highlight = Some(Box::new(move |_| spans.clone()));
            let width = 22. + 8. * src.lines.to_string().len() as f32;
            return div().flex().w_full().pr(px(18.)).child(div().flex_none().w(px(width)).mr(px(16.))
                .flex().flex_col().items_end().font_family(theme::MONO_FONT).text_size(px(12.))
                .line_height(px(code_line)).text_color(Theme::code_line_number())
                .children(rows_per_line.iter().enumerate().map(|(i, n)| div().h(px(code_line * *n as f32)).child(if i == 0 && part.continued { String::new() } else { (part.line + i).to_string() }))))
                .child(self.code_column(id, true, el, 0.)).into_any_element();
        }
        let text = b.text.text.clone();
        if lang != "Plain Text" {
            let lang = lang.to_string();
            el.highlight = Some(Box::new(move |t| crate::highlight::spans(&lang, t)));
        }
        // Header: fold triangle, caption at x 29, then the toolbar (22 tall,
        // right-aligned), revealed on hover / while editing.
        let editing = self.focused && self.ed.core.sel.head.block == id;
        // Its language list open: the toolbar stays with the button it hangs from (#573).
        let lang_open = matches!(&self.ed.menu, Some(Menu::Lang { block, .. }) if *block == id);
        let folded = b.folded;
        let show_code = matches!(b.kind, BlockKind::Code { show_code: true, .. });
        let mermaid = !folded && lang == crate::mermaid::LANG;
        // A Mermaid block shows its diagram, under the code while the caret is in it.
        let reveal = editing && !self.ed.read_only;
        let diagram = if mermaid && !show_code { self.diagram(b, reveal, 36., 16., cx) } else { None };
        let (diagram, code_too) = diagram.map_or((None, false), |(d, c)| (Some(d), c));
        // Handle hovered / its menu open (`.hovered`): light blue ring
        // over a clear body so the block tint shows; block-selected: blue
        // border on the gray body.
        let menu_on = matches!(&self.ed.menu, Some(Menu::Block { block, .. }) | Some(Menu::Add { block, .. }) if *block == id);
        let selected = !menu_on && self.selected.contains(&id);
        // Toolbar items sit in a floating white pill (top right).
        let header_btn = |id_s: &'static str| {
            div()
                .id((id_s, id.0))
                .relative()
                .h(px(22.))
                .pl(px(2.))
                .pr(px(4.))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(4.))
                .text_size(px(14.))
                .line_height(px(22.))
                .text_color(Theme::text_caption())
                .cursor_control()
                .hover(|s| s.bg(Theme::fill_hover_strong()))
                .active(|s| s.bg(crate::theme::adapt(rgba(0x1f232933).into())))
        };
        // 1px divider centred in the 17px gap after a toolbar item.
        let sep = |right: f32| div().absolute().top(px(3.)).right(px(right)).w(px(1.)).h(px(16.)).bg(Theme::line_divider());
        let lang_btn = if folded {
            // Folded: the language is a plain label.
            div()
                .relative()
                .h(px(22.))
                .px(px(4.))
                .flex()
                .items_center()
                .text_size(px(14.))
                .text_color(Theme::text_caption())
                .child(SharedString::from(lang.to_string()))
                .child(sep(-8.))
                .into_any_element()
        } else {
            header_btn("code-lang")
                .px(px(0.))
                .gap(px(0.))
                .text_color(Theme::text())
                .child(div().px(px(4.)).child(SharedString::from(lang.to_string())))
                .child(icon("caret-down", 14., Theme::icon()))
                .child(sep(-8.))
                .child({
                    let m = self.ed.lang_btns.clone();
                    canvas(move |b, _, _| { m.borrow_mut().insert(id, b); }, |_, _, _, _| {}).absolute().inset_0()
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |e, _, window, cx| {
                        cx.stop_propagation();
                        e.open_lang_menu(id, window, cx);
                    }),
                )
                .into_any_element()
        };
        let caption = self.ed.caption_field(id).map(|f| {
            div()
                .id(("code-caption", id.0))
                .flex_1()
                .min_w(px(50.))
                // Without line numbers the fold button (its 16px mark at 10–26) sits
                // where the gutter would: the caption starts past it, 8px on.
                .ml(px(if gutter_w > 0. { gutter_w + 10. } else { 34. }))
                .mr(px(16.))
                .h(px(28.))
                .flex()
                .child(f)
                // The field takes the click; keep the page from moving the caret.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|e, _, _, cx| {
                        cx.stop_propagation();
                        e.core.clear_block_sel();
                        e.menu = None;
                        cx.notify();
                    }),
                )
        });
        let fold_btn = div()
            .id(("code-fold", id.0))
            .absolute()
            .left(px(6.))
            .top(px(7.))
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_control()
            .when(!folded, |d| d.opacity(0.).group_hover(g.clone(), |s| s.opacity(1.)))
            .child(
                div()
                    .size(px(16.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(Theme::fill_hover()))
                    .child(icon(if folded { "code-fold-right" } else { "code-fold-down" }, 12., Theme::icon())),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    // Saved with the document; a caret in the hidden code leaves for the
                    // block (it opens again if the caret comes back).
                    e.core.set_code_folded(id, !folded);
                    e.keep_read_only_fold();
                    e.changed_preserving_viewport(window, cx);
                }),
            );
        let border = if menu_on {
            Theme::code_hover_ring()
        } else if selected {
            Theme::primary_500()
        } else {
            Theme::code_border()
        };
        // The code block: #FBFBFB in a 1pt rim, radius 6, a #F8F8F8 line-number
        // gutter split off by a hairline.
        div()
            .relative()
            .group(g.clone())
            .rounded(px(radius))
            .border_1()
            .border_color(border)
            .when(!menu_on, |d| d.bg(Theme::code_bg()))
            .when(menu_on, |d| {
                d.child(outer_ring(Theme::code_hover_ring()))
            })
            // With a diagram the gutter runs beside the code only (below).
            .when(!folded && !menu_on && gutter_w > 0. && diagram.is_none(), |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(px(gutter_w))
                        .rounded_l(px(radius))
                        .bg(Theme::code_gutter())
                        .border_r_1()
                        .border_color(Theme::code_gutter_line()),
                )
            })
            // Pointer over the block: the rim darkens a step.
            .when(!folded && !menu_on && !selected, |d| d.hover(|s| s.border_color(theme::c(craft::N400))))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(32.))
                    .pt(px(6.))
                    .pr(px(6.))
                    .flex()
                    .items_center()
                    .font_family(theme::DOC_UI_FONT)
                    .children(caption)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(17.))
                            .when(!editing && !lang_open, |d| d.opacity(0.).group_hover(g.clone(), |s| s.opacity(1.)))
                            .child(lang_btn)
                            .when(!folded, |d| {
                                d.child(
                                    header_btn("code-wrap")
                                        .child(icon("wrap-text", 14., Theme::icon()))
                                        .child(if wrap { crate::l10n::text("取消换行") } else { crate::l10n::text("自动换行") })
                                        .child(sep(-3.))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |e, _, window, cx| {
                                                cx.stop_propagation();
                                                e.core.checkpoint(core::EditKind::Other);
                                                if let Some(b) = e.core.block_mut(id)
                                                    && let BlockKind::Code { wrap, .. } = &mut b.kind
                                                {
                                                    *wrap = !*wrap;
                                                }
                                                e.changed_preserving_viewport(window, cx);
                                            }),
                                        ),
                                )
                            })
                            .when(mermaid, |d| {
                                d.child(
                                    header_btn("code-view")
                                        .child(icon(if show_code { "view-preview" } else { "code" }, 14., Theme::icon()))
                                        .child(if show_code { crate::l10n::tr("显示图表", "Show diagram") } else { crate::l10n::tr("隐藏图表", "Hide diagram") })
                                        .child(sep(-3.))
                                        .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, window, cx| {
                                            cx.stop_propagation();
                                            e.toggle_diagram(id, window, cx);
                                        })),
                                )
                            })
                            .child(
                                header_btn("code-copy")
                                    .child(icon("copy", 14., Theme::icon()))
                                    .child(crate::l10n::tr("复制", "Copy"))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |_, _, _, cx| {
                                            cx.stop_propagation();
                                            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                                        }),
                                    ),
                            ),
                    ),
            )
            .child(fold_btn)
            .when(folded, |d| d.child(div().h(px(36.))))
            .when(!folded && (diagram.is_none() || reveal || code_too), |d| {
                d.child(
                    div()
                        .relative()
                        .pt(px(36.))
                        .pb(px(12.))
                        .pr(px(16.))
                        .flex()
                        .when(!menu_on && gutter_w > 0. && diagram.is_some(), |d| {
                            d.child(div().absolute().top_0().bottom_0().left_0().w(px(gutter_w)).rounded_tl(px(radius)).bg(Theme::code_gutter()).border_r_1().border_color(Theme::code_gutter_line()))
                        })
                        // Numbers turned off on this block: the code lines up with the caption.
                        .when(gutter_w == 0., |d| d.pl(px(if code_lines(b) { 16. } else { 34. })))
                        .when(gutter_w > 0., |d| d.child(
                            // Numbers right-aligned in the gutter, code 10pt past its hairline.
                            div()
                                .flex_none()
                                .w(px(gutter_w))
                                .pr(px(9.))
                                .mr(px(10.))
                                .flex()
                                .flex_col()
                                .items_end()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(12.))
                                .line_height(px(code_line))
                                .text_color(Theme::code_line_number())
                                .children(
                                    rows_per_line
                                        .iter()
                                        .enumerate()
                                        .map(|(i, n)| div().h(px(code_line * *n as f32)).child(format!("{}", i + 1))),
                                ),
                        ))
                        .child(self.code_column(id, wrap, el, 12.)),
                )
            })
            .children(diagram)
            .into_any_element()
    }
}

/// Code blocks: SF Mono 13 / 20, a 36pt line-number gutter.
const GUTTER_W: f32 = 36.;

/// A code block's 显示行号 (on unless turned off in its menu).
fn code_lines(b: &Block) -> bool {
    !matches!(b.kind, BlockKind::Code { lines: false, .. })
}

impl R<'_> {
    /// A Mermaid block's diagram (mermaid.rs) with its state: below the code
    /// (`below`) while the caret is in the block, else in its place (`top`
    /// clears the toolbar), where a click puts the caret in the code.
    /// The flag: the code shows too (an error with no earlier diagram to keep).
    fn diagram(&self, b: &Block, below: bool, top: f32, side: f32, cx: &mut Context<Editor>) -> Option<(AnyElement, bool)> {
        if b.text.text.trim().is_empty() { return None; }
        let id = b.id;
        // Shrunk to the text column (inside columns or cells it may still clip).
        let avail = (self.ed.content_width() - 2. * side - 2.).max(40.);
        let (shown, note, code_too) = match crate::mermaid::look(id.0, &b.text.text, avail, cx) {
            crate::mermaid::Look::Ready(d) => (Some(d), None, false),
            crate::mermaid::Look::Pending(d) => {
                let note = d.is_none().then(|| crate::l10n::tr("正在绘制图表…", "Drawing the diagram…").to_string());
                (d, note, false)
            }
            // With no earlier diagram to keep, the code shows above the error.
            crate::mermaid::Look::Failed(m, d) => {
                let m: Vec<&str> = m.lines().take(6).collect();
                let code_too = d.is_none();
                (d, Some(format!("{}{}", crate::l10n::tr("图表有误：", "Diagram error: "), m.join("\n"))), code_too)
            }
        };
        let below = below || code_too;
        // 放大查看 (#614): the viewer the images open in, to zoom and pan; in the
        // diagram's top right on hover, as a picture's toolbar shows.
        let g = SharedString::from(format!("code-{}", id.0));
        let button = |name: &'static str, right: f32| {
            div()
                .id((name, id.0))
                .absolute()
                .top(px(if below { 12. } else { top }))
                .right(px(right))
                .size(px(28.))
                .rounded(px(6.))
                .bg(Theme::bg_body())
                .border_1()
                .border_color(Theme::line_border())
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .opacity(0.)
                .group_hover(g.clone(), |s| s.opacity(1.))
                .hover(|s| s.bg(Theme::fill_hover()))
        };
        let copy = shown.clone().map(|d| {
            button("diagram-copy", side + 32.)
                .tip_above(crate::l10n::text("复制"), None)
                .child(icon("copy", 16., Theme::icon()))
                .on_mouse_down(MouseButton::Left, cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    let (diagram, renderer) = (d.clone(), cx.svg_renderer());
                    let png = cx.background_executor().spawn(async move { diagram.png(renderer) });
                    cx.spawn(async move |editor, cx| {
                        let image = png.await;
                        let _ = editor.update(cx, |e, cx| {
                            let Some(image) = image else { return e.toast(crate::l10n::text("无法读取这张图片"), cx) };
                            match crate::clipboard::FAKE_CLIPBOARD.lock().unwrap().as_mut() {
                                Some(f) => *f = crate::clipboard::FakeClipboard { images: vec![image], ..Default::default() },
                                None => cx.write_to_clipboard(ClipboardItem::new_image(&image)),
                            }
                            e.toast_kind(crate::editor_ui::ToastKind::Success, crate::l10n::text("已复制图片"), cx);
                        });
                    }).detach();
                }))
        });
        let expand = shown.clone().map(|d| {
            button("diagram-expand", side)
                .tip_above(crate::l10n::tr("放大查看", "View larger"), None)
                .child(icon("maximize", 16., Theme::icon()))
                .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    e.open_diagram(id, d.clone(), window, cx);
                }))
        });
        let pic = shown.map(|d| {
            let k = (avail / d.size.0).min(1.);
            div().w(px(d.size.0 * k)).h(px(d.size.1 * k)).max_w_full().child(img(d.source()).size_full().object_fit(ObjectFit::Contain))
        });
        Some((
            div()
                .id(("code-diagram", id.0))
                .relative()
                .when(below, |d| d.mt(px(-4.)).pt(px(12.)).border_t_1().border_color(Theme::line_divider()))
                .when(!below, |d| d.pt(px(top)))
                .pb(px(12.))
                .px(px(side))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .children(pic)
                .children(copy)
                .children(expand)
                .children(note.map(|n| {
                    div().w_full().font_family(theme::MONO_FONT).text_size(px(12.)).line_height(px(18.)).text_color(Theme::text_caption()).child(n)
                }))
                .when(!below && !self.ed.read_only, |d| {
                    d.cursor_text().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, _, window, cx| {
                            cx.stop_propagation();
                            e.core.clear_block_sel();
                            e.menu = None;
                            e.core.caret_to_end_of(id);
                            window.focus(&e.focus, cx);
                            cx.notify();
                        }),
                    )
                })
                .into_any_element(),
            code_too,
        ))
    }
}

impl Editor {
    /// 隐藏图表 / 显示图表 on a Mermaid block: a saved property, like 自动换行.
    fn toggle_diagram(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        self.core.checkpoint(core::EditKind::Other);
        if let Some(b) = self.core.block_mut(id)
            && let BlockKind::Code { show_code, .. } = &mut b.kind
        {
            *show_code = !*show_code;
        }
        self.changed_preserving_viewport(window, cx);
    }

    /// The row of a Mermaid block the caret is in shows its code too.
    fn diagram_nonce(&self, focused: bool) -> Option<(BlockId, u64)> {
        let id = self.core.sel.head.block;
        let on = focused && !self.read_only
            && matches!(self.core.kind_of(id), Some(BlockKind::Code { lang, show_code: false, .. }) if lang == crate::mermaid::LANG);
        on.then(|| (id, 0x6d65_726d_u64.wrapping_mul(id.0 | 1)))
    }
}

pub(super) const TOP: Env = Env { depth: 0, cell: false, color: None, in_callout: false, root: true, column: false, row: false, quote: false, width: 0., nowrap: false };

impl Editor {
    /// Rebuilds the list items from the document and tells the list which of
    /// them changed (only those are re-measured; off-screen ones keep their
    /// heights).
    fn sync_items(&mut self, focused: bool, cover_h: f32) {
        let mut items = vec![Item::Header];
        let mut h = FxHasher::default();
        // Every row re-measures when the text column changes width.
        let seed = (self.layout.ml.to_bits(), self.layout.mr.to_bits(), self.column_max().map(f32::to_bits), self.img.generation, crate::themes::generation(), &self.sub_pages, self.links.generation, crate::mermaid::generation(), crate::rich_text::math::generation());
        seed.hash(&mut h);
        let seed = h.finish();
        self.core.doc.title.text.len().hash(&mut h);
        self.core.doc.icon.is_some().hash(&mut h);
        self.core.doc.cover.as_ref().map(|_| cover_h.to_bits()).hash(&mut h);
        (self.info, crate::prefs::doc_info()).hash(&mut h);
        (crate::prefs::title_mode(), self.title_hidden()).hash(&mut h);
        let mut keys = vec![h.finish()];
        // The space below the last block changes with 打字机模式 and the page's height.
        let links = self.links_key() ^ (self.below_h.to_bits() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ self.page_comments_key().rotate_left(17);
        // What is sent to the page comes after its own rows, which are listed without it.
        self.items.truncate(self.items.len() - std::mem::take(&mut self.items_topic) - self.items_days);
        // Rows whose look depends on editor state, not the document.
        let mut nonces = self.grid_overrides();
        // Snapshot before rendering any row: the list lends its state mutably during layout.
        self.html_viewport = (f32::from(self.list.viewport_bounds().size.height) - 64.).clamp(240., 4096.);
        nonces.extend(self.html_heights.iter().map(|(&id, &height)| {
            let h = if height == 0 { self.html_viewport.to_bits() } else { height };
            (id, u64::from(h).rotate_left(29))
        }));
        nonces.extend(self.image_nonces(focused).into_iter().chain(self.button_nonce()).chain(self.diagram_nonce(focused)).chain(self.toc_nonces(focused)));
        // Cloud sync's conflict bars ride on the rows they sit over (the title's on the header).
        let bars = self.place_cloud_bars();
        if bars != 0 {
            nonces.extend(self.cloud_place.at.keys().map(|id| (*id, bars)));
            if !self.cloud_place.head.is_empty() { keys[0] ^= bars; }
        }
        keys[0] ^= self.copies_key();
        // Walking a long document costs ~1.5ms (1M chars): skip it when
        // nothing the rows depend on changed, as on every scrolling frame.
        let mut fh = FxHasher::default();
        (self.core.generation, seed, keys[0], links, &nonces, self.topic_generation(), self.days_generation(), self.below_h.to_bits()).hash(&mut fh);
        let frame_key = fh.finish();
        if self.items_key == Some(frame_key) {
            self.list_topic_rows();
            self.list_day_rows();
            self.settle_cat_items(None);
            return;
        }
        let forced = self.items_key.is_none();
        self.items_key = Some(frame_key);
        // Only text typed since the rows were last listed (`Core::text_edits_since`): the same
        // rows, and only those holding the blocks typed in hash again.
        let mut spliced = None;
        let typed = self.items_base.0.filter(|(_, s)| *s == seed && !forced).and_then(|(g, _)| self.core.text_edits_since(g)).map(<[BlockId]>::to_vec);
        if let Some(ids) = typed {
            items = std::mem::take(&mut self.items);
            let mut base = std::mem::take(&mut self.items_base.1);
            base[0] = keys[0];
            *base.last_mut().unwrap() = links;
            for id in ids.into_iter().filter(|id| *id != TITLE) {
                let Some(ix) = super::grid::item_containing(&items, &self.core.doc.blocks, id) else { continue };
                let Item::Block { path, gap } = &items[ix] else { continue };
                if let Some(b) = row_block(&self.core.doc.blocks, path) { base[ix] = row_key(seed, *gap, path.len(), b, &self.heading_orders) }
            }
            keys = base;
        } else if let Some(c) = self.items_base.0.filter(|(_, s)| *s == seed && !forced).and_then(|(g, _)| self.core.changes_since(g)).filter(|c| !c.headings)
            && let Some(at) = splice_rows(&self.core, &mut self.items, &mut self.items_base.1, &mut self.items_tops, &c, &self.heading_orders, seed, keys[0], links)
        {
            spliced = Some(at);
            // a block split, pasted, deleted or moved, the headings as they were: the rows around it
            items = std::mem::take(&mut self.items);
            keys = std::mem::take(&mut self.items_base.1);
        } else {
            // the headings' numbers stay while no heading changed, came or went
            let headings = forced || self.items_base.0.and_then(|(g, _)| self.core.changes_since(g)).is_none_or(|c| c.headings);
            if headings { self.heading_orders = core::heading_orders(&self.core.doc.blocks) }
            rows(&self.core.doc.blocks, &self.heading_orders, &mut vec![], 0., seed, &mut items, &mut keys);
            items.push(Item::Below);
            keys.push(links);
            self.items_tops = self.core.doc.blocks.iter().map(|b| b.id).collect();
        }
        self.items_base = (Some((self.core.generation, seed)), keys.clone());
        for (id, nonce) in nonces {
            if let Some(ix) = super::grid::item_containing(&items, &self.core.doc.blocks, id) {
                keys[ix] ^= nonce;
            }
        }

        let own = keys.len();
        keys.extend(self.topic_row_keys(seed));
        keys.extend(self.day_row_keys(seed));
        let kept = self.topic_top();
        let old = &self.item_keys;
        let pre = old.iter().zip(&keys).take_while(|(a, b)| a == b).count();
        if pre < old.len() || old.len() != keys.len() {
            let room = old.len().min(keys.len()) - pre;
            let suf = old.iter().rev().zip(keys.iter().rev()).take(room).take_while(|(a, b)| a == b).count();
            let range = pre..old.len() - suf;
            let count = keys.len() - suf - pre;
            // Keep the page still while the item under the top edge changes
            // (the list would otherwise snap to its first line).
            let top = self.list.logical_scroll_top();
            self.list.splice(range.clone(), count);
            self.day_rows_spliced();
            if range.contains(&top.item_ix) {
                self.list.scroll_to(match count {
                    0 => ListOffset { item_ix: pre, offset_in_item: px(0.) },
                    _ => ListOffset { item_ix: top.item_ix.min(pre + count - 1), offset_in_item: top.offset_in_item },
                });
            }
        }
        // 阅读位置: the document reopens where it was left. Applied here, after
        // the rows are known, because the item count is what `scroll_to` clamps
        // against.
        if let Some((ix, y)) = self.restore_top.take() {
            // (left among what is sent to it, which is on its way)
            if ix < keys.len() { self.list.scroll_to(ListOffset { item_ix: ix, offset_in_item: px(y) }); } else if self.topic_waits() { self.restore_top = Some((ix, y)); }
        } else if let Some((ix, y)) = kept.and_then(|k| self.topic_put_back(k)) { self.list.scroll_to(ListOffset { item_ix: own + ix, offset_in_item: y }); }
        self.items = items;
        self.item_keys = keys;
        self.list_topic_rows();
        self.list_day_rows();
        self.settle_cat_items(spliced);
    }

    /// 外观 › 标题 隐藏 (#558) leaves the title out while it has text and the caret is elsewhere.
    pub(super) fn title_hidden(&self) -> bool {
        (self.title_off || crate::prefs::title_mode() == 2) && !self.core.doc.title.is_empty() && self.core.sel.head.block != TITLE
    }

    /// The list item showing `id` (the deepest row on its path).
    pub(super) fn item_of(&self, id: BlockId) -> Option<usize> {
        if id == TITLE {
            return Some(0);
        }
        super::grid::item_containing(&self.items, &self.core.doc.blocks, id)
    }

    pub(super) fn render_item(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(item) = self.items.get(ix).cloned() else { return div().into_any_element() };
        if let Item::Topic(n) = item { return self.topic_row(n, window, cx) }
        if let Item::Day(n) = item { return self.day_row(n, window, cx) }
        self.tables.row_at(ix);
        if let Item::Block { path, .. } = &item {
            let mut list = self.core.doc.blocks.as_slice();
            let mut b = None;
            for &i in path {
                b = list.get(i);
                list = b.map_or(&[][..], |b| b.children.as_slice());
            }
            if let Some(&top) = path.first() {
                let r = self.rendered_top.get().map_or((top, top), |(a, z)| (a.min(top), z.max(top)));
                self.rendered_top.set(Some(r));
            }
            let found = b.map(super::caption::captions_in).unwrap_or_default();
            if self.source_index.is_none() && !found.is_empty() {
                self.ensure_captions(found, window, cx);
            }
        }
        let mut r = R {
            ed: self,
            units: self.frame.units.clone(),
            eqnos: self.frame.eqnos.clone(),
            focused: self.frame.focused,
            selected: self.frame.selected.clone(),
            targets: RefCell::new(vec![]),
            flat: None,
            cache: self.cache.clone(),
            bounds: self.block_bounds.clone(),
            ghost: false,
        };
        if self.source_index.is_some() {
            return match item {
                Item::Block { path, .. } => r.code_block(&self.core.doc.blocks[path[0]], "HTML", true, cx),
                _ => div().h(px(14.)).into_any_element(),
            }
        }
        let mut cover = None;
        let content = match item {
            // a 嵌入's preview: its frame's header has the title
            Item::Header if self.embedded => div().pt(px(12.)).children(self.cloud_bars_el(None, false, cx)).into_any_element(),
            Item::Header => {
                // The page title above the document body.
                let mut spec = TextSpec::body();
                spec.size = theme::title().size;
                spec.line_height = theme::title().line_height;
                spec.weight = FontWeight(theme::style().num("title.weight"));
                if let Some(c) = theme::style().color("title.color") { spec.color = c; }
                let tf = theme::title_font();
                if tf != theme::body_font() { spec.font = Some(tf); }
                cover = self.cover_el(window, cx);
                let bars = match (self.cloud_bars_el(None, false, cx), self.copies_notice(cx)) { (None, None) => None, (a, b) => Some(div().children(a).children(b.map(|b| b.py(px(4.)))).into_any_element()) };
                // 外观 › 标题 隐藏 (#558): the page keeps its top margin and the icon; the title comes back with the caret.
                if self.title_hidden() {
                    div().relative().group("doc-header").children(bars.map(|b| div().pt(px(16.)).child(b))).pt(px(if crate::theme::compact(f32::from(window.viewport_size().width)) { 20. } else if crate::prefs::feishu() { 48. } else { 52. }))
                        .children(self.header_entries(window, cx)).children(self.doc_icon_el(cx).map(|ic| div().pb(px(8.)).child(ic)))
                        .children(self.props_el(cx))
                        .into_any_element()
                } else {
                    div()
                        .relative()
                        .group("doc-header")
                        .children(bars.map(|b| div().pt(px(16.)).child(b)))
                        // A phone's title sits just under the top bar.
                        .pt(px(if crate::theme::compact(f32::from(window.viewport_size().width)) { 20. } else if crate::prefs::feishu() { 48. } else { 52. }))
                        .pb(px(if crate::prefs::feishu() { 22. } else { 24. }))
                        .children(self.header_entries(window, cx))
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .children(self.doc_icon_el(cx))
                                .child(div().flex_1().min_w_0().child(r.text_el(TITLE, &self.core.doc.title, spec, Align::Left, Some(crate::l10n::text("请输入标题").into())))),
                        )
                        .children(self.info_row_el(cx))
                        .children(self.props_el(cx))
                        .into_any_element()
                }
            }
            Item::Block { path, gap } => {
                let Some((&bi, outer)) = path.split_last() else { return div().into_any_element() };
                let mut list = self.core.doc.blocks.as_slice();
                // Depth of the outermost selected ancestor, whose highlight
                // spans its children's rows too.
                let mut sel_depth = None;
                // Rows of a dragged block's subtree go with it.
                let mut dimmed = false;
                // A dropped block gliding in takes the rows under it along.
                let mut glide = None;
                // Ancestors whose background spans this row.
                let mut bgs = vec![];
                let mut indents = vec![(0usize, 0usize)];
                for (d, &i) in outer.iter().enumerate() {
                    let Some(b) = list.get(i) else { return div().into_any_element() };
                    let (l, rt) = *indents.last().unwrap();
                    indents.push(if block_rtl(b) { (l, rt + 1) } else { (l + 1, rt) });
                    if sel_depth.is_none() && r.selected.contains(&b.id) {
                        sel_depth = Some(d);
                    }
                    if let Some(fill) = b.bg.as_ref().filter(|_| b.kind.takes_bg()).and_then(|c| theme::block_bg(&c.0)) {
                        bgs.push((d, fill));
                    }
                    dimmed |= self.is_dragged(b.id);
                    if glide.is_none() && self.gliding(b.id) {
                        glide = Some(b.id);
                    }
                    list = &b.children;
                }
                let Some(b) = list.get(bi) else { return div().into_any_element() };
                let depth = outer.len();
                let (ltr_d, rtl_d) = indents[depth];
                if let Some(fill) = self.mark_fill(b.id) { bgs.push((depth, fill)) }
                r.flat = flattens(b).then_some(b.id);
                let ends = |d: usize| !matches!(self.items.get(ix + 1), Some(Item::Block { path: next, .. }) if next.starts_with(&path[..=d]));
                let last = sel_depth.is_some_and(ends);
                let shift = self.drawn_shift(Flow::Rows, ix, glide.unwrap_or(b.id));
                let row = div()
                    .relative()
                    .pt(px(gap))
                    .pl(px(25. * ltr_d as f32))
                    .when(rtl_d > 0, |d| d.pr(px(25. * rtl_d as f32)))
                    .when(dimmed, |d| d.opacity(0.))
                    .children(bgs.into_iter().map(|(d, fill)| {
                        let (bl, br) = indents[d];
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(25. * bl as f32 - 2.))
                            .right(px(25. * br as f32 - 2.))
                            .when(ends(d), |e| e.rounded_b(px(3.)))
                            .bg(fill)
                    }))
                    .child(r.block(b, list, bi, Env { depth, root: depth == 0, width: self.layout.content - 25. * depth as f32, ..TOP }, cx))
                    .when_some(sel_depth, |d, sd| {
                        let (sl, sr) = indents[sd];
                        d.child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(px(25. * sl as f32 - 2.))
                                .right(px(25. * sr as f32 - 2.))
                                .when(last, |d| d.rounded_b(px(self.block_tint().1)))
                                .bg(self.block_tint().0),
                        )
                    });
                if self.drag_fx_moving() {
                    window.request_animation_frame();
                }
                let (over, under) = (self.cloud_bars_el(Some(b.id), false, cx), self.cloud_bars_el(Some(b.id), true, cx));
                if over.is_none() && under.is_none() { Shift::wrap(row, shift) } else {
                    let left = 25. * depth as f32;
                    div().w_full().children(over.map(|o| div().pt(px(gap)).pl(px(left)).child(o))).child(Shift::wrap(row, shift)).children(under.map(|u| div().pl(px(left)).child(u))).into_any_element()
                }
            }
            Item::Below => div()
                .id("below")
                .w_full()
                .children(self.page_comments(window, cx))
                .children(self.refs_list(window, cx).filter(|_| !self.embedded && self.topic.is_none()))
                .child(div().h(px(if self.topic.is_some() || self.day_rows() > 0 { super::topic::GAP } else { self.below_h })).w_full().relative().child({ let end = self.cm.end.clone(); canvas(move |b, _, _| end.set(Some(b.top())), |_, _, _, _| {}).absolute().size_full() }))
                .on_mouse_down(MouseButton::Left, cx.listener(Self::on_click_below))
                .into_any_element(),
            Item::Topic(_) | Item::Day(_) => div().into_any_element(),
        };
        let targets = r.targets.into_inner();
        self.handle_targets.extend(targets);
        // the paragraphs this row asked to have checked
        self.spell_kick(cx);
        let a = self.item_opacity(ix);
        let top = self.tables.row_top.clone();
        // The column is `content` wide, not what the margins leave of the row: the margins come
        // from the pane's width as last drawn, so while the window is resized every other frame's
        // column was narrower by the step, and a paragraph that only just fits wrapped differently
        // in it, its second line flickering. A page narrower than the pane now keeps its width and
        // lags a frame behind by its centring alone (a pane's share of a resize is not known
        // before it is laid out: a split takes part of it).
        let padded = div().w_full().when(a < 1., |d| d.opacity(a))
            .when(matches!(self.items.get(ix), Some(Item::Block { .. })), |d| d.child(canvas(move |b, _, _| top.set(Some(b.top())), |_, _, _, _| {}).absolute().top_0().left_0()))
            .child(div().ml(px(self.layout.ml)).w(px(self.layout.content)).child(content));
        match cover {
            // The cover spans the whole pane, above the padded header.
            Some(c) => div().w_full().child(c).child(padded).into_any_element(),
            None => padded.into_any_element(),
        }
    }

    /// 打字机模式 applies: the caret is a caret in an editable page, not a
    /// selection, a word the input method is composing, or a mouse drag.
    pub(super) fn typewriter_on(&self) -> bool {
        crate::prefs::typewriter() && !self.read_only && self.marked.is_none() && !self.dragging
            && self.core.block_sel.is_none() && self.core.sel.is_collapsed()
    }

    /// 放大 / 缩小 from `pt` to `next`: the text glides there (`tick_zoom`) and the line being
    /// read stays where it is. A caret on the page keeps its height (in 打字机模式 the middle);
    /// otherwise the line in the page's middle does. A step taken while one glides goes on from
    /// where that one is, holding the same line.
    pub fn start_zoom(&mut self, pt: f32, next: f32) {
        let (hold, pin) = match self.zoom_anim { Some(a) => (a.hold, a.pin), None => (self.zoom_hold(), None) };
        let pin = pin.or_else(|| self.zoom_pin(hold?));
        let now = self.zoom_anim.map_or(pt, |a| a.now);
        self.zoom_anim = Some(ZoomAnim { from: now, to: next, now, start: web_time::Instant::now(), hold, pin });
    }

    fn zoom_hold(&self) -> Option<Reveal> {
        let view = self.list.viewport_bounds();
        let h = self.core.sel.head;
        let at = self.cache.borrow().get(&h.block).map(|l| l.position_for(h.offset).y);
        if let Some(y) = at.filter(|y| *y >= view.top() && *y < view.bottom()) && self.core.block_sel.is_none() {
            return Some(if self.typewriter_on() { Reveal::Caret } else { Reveal::At(f32::from(y - view.top())) });
        }
        // The innermost block across the middle, else the one nearest it.
        let mid = view.center().y;
        let bounds = self.block_bounds.borrow();
        let (id, b) = bounds.iter().filter(|(_, b)| b.top() <= mid && b.bottom() > mid).min_by(|a, b| f32::from(a.1.size.height).total_cmp(&f32::from(b.1.size.height)))
            .or_else(|| bounds.iter().min_by(|a, b| f32::from((a.1.center().y - mid).abs()).total_cmp(&f32::from((b.1.center().y - mid).abs()))))?;
        let share = if b.size.height > px(0.) { f32::from(mid - b.top()) / f32::from(b.size.height) } else { 0. };
        Some(Reveal::Keep(*id, share, f32::from(mid - view.top())))
    }

    /// `hold` as the list's row it falls in: the row, the share of its height (its gap above
    /// included) and px below the page's top.
    fn zoom_pin(&self, hold: Reveal) -> Option<(usize, f32, f32)> {
        let view = self.list.viewport_bounds();
        let (block, y) = match hold {
            Reveal::At(y) => (self.core.sel.head.block, y),
            Reveal::Keep(id, _, y) => (id, y),
            _ => return None,
        };
        let ix = self.item_of(block)?;
        let Some(Item::Block { path, gap }) = self.items.get(ix) else { return None };
        let mut list = self.core.doc.blocks.as_slice();
        let mut row = None;
        for &i in path { row = list.get(i); list = row.map_or(&[][..], |b| b.children.as_slice()); }
        let b = self.block_bounds.borrow().get(&row?.id).copied()?;
        let (top, h) = (f32::from(b.top() - view.top()) - gap, f32::from(b.size.height) + gap);
        (h > 0.).then(|| (ix, (y - top) / h, y))
    }

    /// A frame of 放大 / 缩小: the size this frame draws at, the top row scaled with it before the
    /// rows are laid out and the held line put back exactly once they are (`apply_reveal`).
    fn tick_zoom(&mut self, window: &mut Window) {
        let Some(mut a) = self.zoom_anim else { return };
        let t = (a.start.elapsed().as_secs_f32() / ZOOM_SECS).min(1.);
        let pt = if t >= 1. { a.to } else { a.from + (a.to - a.from) * (1. - (1. - t).powi(3)) };
        crate::themes::set_doc_live(if t >= 1. { 0. } else { pt });
        if pt != a.now {
            match a.pin {
                Some((ix, share, y)) => self.list.keep_at(ix, share, px(y)),
                // Nothing to hold on the page: the top row keeps its share scrolled past.
                None => {
                    let top = self.list.logical_scroll_top();
                    self.list.scroll_to(ListOffset { item_ix: top.item_ix, offset_in_item: top.offset_in_item * (pt / a.now) });
                }
            }
        }
        a.now = pt;
        if let Some(r) = a.hold {
            self.reveal = Some((r, 0));
            // 打字机模式: on the middle at once, not a glide.
            self.tw_snap = matches!(r, Reveal::Caret);
        }
        self.zoom_anim = (t < 1.).then_some(a);
        window.request_animation_frame();
    }

    /// 放大 / 缩小's percentage in the note's corner.
    /// A pinch over the note, as `amount` steps of 放大 (up) or 缩小: whole steps go to the window's ZoomInText / ZoomOutText, as ⌘+ and ⌘− do; a part
    /// waits for the rest of the gesture, and turning back starts afresh (group report).
    pub(super) fn zoom_gesture(&mut self, amount: f32, window: &mut Window, cx: &mut App) {
        if amount == 0. { return }
        if amount.signum() != self.zoom_acc.signum() { self.zoom_acc = 0. }
        self.zoom_acc += amount;
        while self.zoom_acc.abs() >= 1. {
            let up = self.zoom_acc > 0.;
            self.zoom_acc -= self.zoom_acc.signum();
            if up { window.dispatch_action(Box::new(crate::shell::ZoomInText), cx) } else { window.dispatch_action(Box::new(crate::shell::ZoomOutText), cx) }
        }
    }

    pub fn show_zoom_badge(&mut self, pct: u32, cx: &mut Context<Self>) {
        self.zoom_badge = Some((pct, web_time::Instant::now()));
        cx.notify();
    }

    /// For scripts (`caret`): the caret line's middle and the page's height,
    /// both from the page's top, and the page's top in the window, as last drawn.
    #[cfg(feature = "devtools")]
    pub fn caret_probe(&self) -> Option<(f32, f32, f32)> {
        let h = self.core.sel.head;
        let view = self.list.viewport_bounds();
        let y = self.cache.borrow().get(&h.block).map(|l| l.position_for(h.offset).y + l.line_height / 2.)?;
        Some((f32::from(y - view.top()), f32::from(view.size.height), f32::from(view.top())))
    }

    /// devtools `clicktext`: where `needle` is drawn in the page (window coordinates), as last laid
    /// out; `@<title>` an @文档 so titled.
    #[cfg(feature = "devtools")]
    pub fn text_probe(&self, needle: &str, cx: &App) -> Option<Bounds<Pixels>> {
        let cache = self.cache.borrow();
        for u in self.core.units() {
            let (Some(l), Some(t)) = (cache.get(&u.id), self.core.text_of(u.id)) else { continue };
            let range = match needle.strip_prefix('@') {
                Some(title) => t.text.char_indices().filter(|(_, c)| *c == '\u{fffc}').map(|(i, _)| i)
                    .find(|&i| self.core.doc_link_at(super::core::Pos::new(u.id, i)).is_some_and(|d| d.title == title)).map(|i| i..i + '\u{fffc}'.len_utf8()),
                None => t.text.find(needle).map(|i| i..i + needle.len()),
            };
            if let Some(r) = range && let Some(b) = l.rects_for(r).into_iter().next() { return Some(b) }
        }
        // or in a section shown under it
        self.topic_probe(needle, cx).or_else(|| self.day_probe(needle, cx))
    }

    /// devtools `sel`: the caret's unit (in document order), offset, x and y on the page, the
    /// text just after it, and the goal column `j`/`k` keep.
    #[cfg(feature = "devtools")]
    pub fn sel_probe(&self) -> String {
        let h = self.core.sel.head;
        let unit = self.core.units().iter().position(|u| u.id == h.block).map_or(-1, |i| i as i64);
        let at = self.cache.borrow().get(&h.block).map(|l| l.position_for(h.offset)).map_or((-1., -1.), |p| (f32::from(p.x), f32::from(p.y)));
        let next: String = self.core.text_of(h.block).map(|t| t.text[h.offset.min(t.len())..].chars().take(6).collect()).unwrap_or_default();
        format!("unit {unit} off {} x {:.1} y {:.1} goal {:?} next {next:?}", h.offset, at.0, at.1, self.goal_x.map(f32::from))
    }

    /// 段落聚焦: the rows that stay clear, first to last (the title is row 0):
    /// the caret's, or every one the selection spans. `None` dims nothing.
    fn lit_rows(&self) -> Option<(usize, usize)> {
        if !crate::prefs::paragraph_focus() || self.read_only { return None }
        let (a, b) = match self.core.block_sel {
            Some(s) => (s.anchor, s.head),
            None => (self.core.sel.anchor.block, self.core.sel.head.block),
        };
        let (a, b) = (self.item_of(a)?, self.item_of(b)?);
        Some((a.min(b), a.max(b)))
    }

    /// 段落聚焦's opacity for row `ix`, easing over `FOCUS_FADE` from the rows
    /// lit before (丰富 motion; 克制 switches at once).
    fn item_opacity(&self, ix: usize) -> f32 {
        let Some(now) = self.lit else { return 1. };
        let at = |r: (usize, usize)| if (r.0..=r.1).contains(&ix) { 1. } else { FOCUS_DIM };
        match self.lit_fade {
            Some((before, t0)) => {
                let k = (t0.elapsed().as_secs_f32() / FOCUS_FADE).min(1.);
                let (from, to) = (at(before), at(now));
                from + (to - from) * (1. - (1. - k).powi(3))
            }
            None => at(now),
        }
    }

    /// Follows the selection to the rows 段落聚焦 keeps clear (before the list
    /// draws). Turning it on or off eases too: off is every row lit.
    fn sync_lit(&mut self, window: &mut Window) {
        const ALL: (usize, usize) = (0, usize::MAX);
        let (to, from) = (self.lit_rows().unwrap_or(ALL), self.lit.unwrap_or(ALL));
        if to != from {
            self.lit_fade = crate::prefs::motion_high().then(|| (from, web_time::Instant::now()));
            self.lit = Some(to);
        }
        if let Some((_, t0)) = self.lit_fade {
            if t0.elapsed().as_secs_f32() < FOCUS_FADE { window.request_animation_frame(); return }
            self.lit_fade = None;
        }
        if self.lit == Some(ALL) { self.lit = None }
    }

    /// The space below the last block: 200px, or with 打字机模式 half the page,
    /// so the last line can come up to the middle too; more where the comment
    /// cards reach further down (`CommentUi::room`). Read before the list
    /// draws (its state is borrowed while it does) and kept in `below_h`.
    fn below_height(&self) -> f32 {
        // a 嵌入's preview ends a line or so after its text
        if self.embedded { return 40f32.max(self.cm.room) }
        let half = f32::from(self.list.viewport_bounds().size.height) * TYPEWRITER_LINE;
        if crate::prefs::typewriter() && !self.read_only { 200f32.max((half / 8.).ceil() * 8.) } else { 200. }.max(self.cm.room)
    }

    /// The block being scrolled to: drawn even where a long table leaves its row out.
    pub(super) fn reveal_block(&self) -> Option<BlockId> {
        match self.reveal?.0 {
            Reveal::Caret | Reveal::At(_) => Some(self.core.block_sel.map_or(self.core.sel.head.block, |b| b.head)),
            Reveal::Find(p) => Some(p.block),
            Reveal::Block(id) | Reveal::Keep(id, ..) => Some(id),
        }
    }

    /// What a block's height depends on besides itself and its width (`sync_items`).
    pub(super) fn height_seed(&self) -> impl Hash {
        (self.img.generation, crate::themes::generation(), self.links.generation, crate::mermaid::generation(), crate::rich_text::math::generation())
    }

    /// The pending scroll request of a section drawn whole in another page: that page scrolls (`EditorEvent::CaretAt`).
    fn reveal_in_page(&mut self, cx: &mut Context<Self>) {
        let Some((req, _)) = self.reveal.take() else { return };
        let line = |p: Pos| self.cache.borrow().get(&p.block).map(|l| Bounds::new(if self.caret_row_end == Some((p.block, p.offset)) { l.position_at_row_end(p.offset) } else { l.position_for(p.offset) }, size(px(2.), l.line_height)));
        let of = |id: BlockId| self.block_bounds.borrow().get(&id).copied();
        let h = self.core.sel.head;
        let at = match req {
            Reveal::Caret => match self.core.block_sel { Some(b) => of(b.head), None => line(h).or_else(|| of(h.block)) },
            Reveal::Find(p) => line(p),
            Reveal::Block(id) => of(id),
            Reveal::At(_) | Reveal::Keep(..) => None,
        };
        if let Some(at) = at { cx.emit(super::view::EditorEvent::CaretAt(at)); }
    }

    /// Applies the pending scroll request against this frame's layout. A
    /// target outside the rendered items is first brought on screen by its
    /// item and refined on the next frame.
    fn apply_reveal(&mut self, window: &mut Window) {
        let Some((req, tries)) = self.reveal.take() else { return };
        let mut view = self.list.viewport_bounds();
        // Touch: the keyboard bar covers the page's foot; the caret stays above it.
        if let Some(top) = self.key_bar_top(window) && top < view.bottom() { view.size.height = (top - view.top()).max(px(0.)); }
        let caret_rect = |p: Pos| {
            self.cache.borrow().get(&p.block).map(|l| {
                let at = if self.caret_row_end == Some((p.block, p.offset)) {
                    l.position_at_row_end(p.offset)
                } else {
                    l.position_for(p.offset)
                };
                Bounds::new(at, size(px(2.), l.line_height))
            })
        };
        let (block, target) = match req {
            Reveal::Caret | Reveal::At(_) => match self.core.block_sel {
                Some(b) => (b.head, self.block_bounds.borrow().get(&b.head).copied()),
                // A selected image has no text layout: keep its box in view.
                None => {
                    let h = self.core.sel.head;
                    (h.block, caret_rect(h).or_else(|| self.img.boxes.borrow().get(&h.block).copied()))
                }
            },
            Reveal::Find(p) => (p.block, caret_rect(p)),
            Reveal::Block(id) | Reveal::Keep(id, ..) => (id, self.block_bounds.borrow().get(&id).copied()),
        };
        let Some(t) = target else {
            if tries < 3
                && let Some(ix) = self.item_of(block)
            {
                // Coming from above (a big paste, ⌘↓): place `ix` near the bottom with the rows
                // before it in sight; `scroll_to(ix, 0)` puts it at the very top with only what
                // follows it below, and `scroll_by` can't walk back into unmeasured rows (#776).
                let margin = f32::from(view.size.height) - 40.;
                if ix > self.list.logical_scroll_top().item_ix && matches!(req, Reveal::Caret) && !self.typewriter_on() && margin > 40. {
                    self.list.keep_at(ix, 1., px(margin));
                } else {
                    self.list.scroll_to(ListOffset { item_ix: ix, offset_in_item: px(0.) });
                }
                self.reveal = Some((req, tries + 1));
                // A caret off the page lands in the middle in one go, not a glide from the top.
                self.tw_snap = true;
                // `refresh` is a no-op while drawing.
                window.request_animation_frame();
            }
            return;
        };
        let margin = px(40.);
        // 打字机模式: a caret (not a selection, nor a word being composed) keeps
        // its line in the middle; a line taller than the page reveals as usual.
        let tw = matches!(req, Reveal::Caret) && self.typewriter_on() && t.size.height <= view.size.height - margin * 2.;
        let d = match req {
            Reveal::Caret if tw => {
                let d = t.center().y - (view.top() + view.size.height * TYPEWRITER_LINE);
                if d.abs() < px(1.) { px(0.) } else { d }
            }
            Reveal::Caret if t.top() < view.top() + margin => t.top() - (view.top() + margin),
            Reveal::Caret if t.bottom() > view.bottom() - margin => {
                (t.bottom() - (view.bottom() - margin)).min(t.top() - view.top() - margin)
            }
            Reveal::Caret => px(0.),
            Reveal::At(y) => t.top() - (view.top() + px(y)),
            Reveal::Keep(_, share, y) => t.top() + t.size.height * share - (view.top() + px(y)),
            // The find box covers the top right of the page.
            // 打字机模式 brings a find hit to the middle too, where the caret will write.
            Reveal::Find(_) if crate::prefs::typewriter() && !self.read_only => t.center().y - (view.top() + view.size.height * TYPEWRITER_LINE),
            Reveal::Find(_) if t.top() >= view.top() + px(250.) && t.bottom() <= view.bottom() - margin => px(0.),
            Reveal::Find(_) => t.top() - (view.top() + view.size.height / 2.),
            Reveal::Block(_) => t.top() - view.top() - px(24.),
        };
        let at = self.list.scroll_px_offset_for_scrollbar().y;
        // The page's start or end held the last glide steps: the line goes no
        // further. (Some frames draw before a step lands: one still frame is no stop.)
        let still = self.glide.map_or(0, |(_, before, n)| if (at - before).abs() < px(0.25) { n + 1 } else { 0 });
        let held = tw && still >= 3;
        // The caret's line is (or is on its way to) the middle: a resize keeps it there.
        if matches!(req, Reveal::Caret) { self.tw_centred = tw; }
        // A window resize, the sidebar or 专注模式 reflowed the page: no glide.
        let snap = std::mem::take(&mut self.tw_snap);
        if d == px(0.) || held {
            self.glide = None;
        } else {
            // 丰富 glides there (the rest of the way shrinks by e^(−t/60ms),
            // re-aimed each frame as the text moves); 克制 jumps, and so does a
            // jump of more than a page (a big paste, undo far away).
            let step = match tw && crate::prefs::motion_high() && !snap && d.abs() <= view.size.height {
                true => {
                    let dt = self.glide.map_or(1. / 60., |(t, _, _)| t.elapsed().as_secs_f32().min(0.05));
                    let s = d * (1. - (-dt / 0.06).exp());
                    if s.abs() < px(1.) { d } else { s }
                }
                false => d,
            };
            self.list.scroll_by(step);
            self.glide = (step != d).then(|| (web_time::Instant::now(), at, still));
            if self.glide.is_some() { self.reveal = Some((req, 0)); }
            window.request_animation_frame();
        }
        // Unwrapped code scrolls sideways to keep the caret (or find hit) in view.
        if !matches!(req, Reveal::Block(_))
            && let Some((scroll, _)) = self.code_hscroll.borrow().get(&block)
        {
            let (b, off, max) = (scroll.bounds(), scroll.offset(), scroll.max_offset().x);
            let pad = px(16.);
            let dx = if t.left() < b.left() + pad { b.left() + pad - t.left() } else if t.right() > b.right() - pad { b.right() - pad - t.right() } else { px(0.) };
            let x = (off.x + dx).clamp(-max, px(0.));
            if dx != px(0.) && x != off.x {
                scroll.set_offset(point(x, off.y));
                window.request_animation_frame();
            }
        }
    }

    fn render_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_crop(window, cx);
        self.tick_image_ui(window, cx);
        self.tick_props_ui(window, cx);
        // Overlays are positioned from last frame's layout, so build them
        // before the caches are reset for this frame.
        let overlays = self.render_overlays(window, cx);
        let comments = self.comment_layer(window, cx);
        let lightbox = self.lightbox_el(window, cx);
        let board = self.board_el();
        self.sync_tables(window, cx);
        self.sync_attach(cx);
        self.sync_embeds(window, cx);
        let probes = std::mem::take(&mut *self.probes.borrow_mut());
        let origin0 = self.content_origin.get();
        let zoom_badge = self.zoom_badge_el(window);
        let place = self.place_el(cx);
        // 框选's box: the blocks' selected fill, edged.
        let marquee = self.marquee_box().map(|b| {
            let o = self.rel(b.origin);
            div().absolute().left(o.x).top(o.y).w(b.size.width).h(b.size.height).rounded(px(2.)).bg(Theme::block_selected().opacity(0.5)).border_1().border_color(Theme::block_selected())
        });
        let find_box = self.find_box(window, cx);
        self.tick_zoom(window);
        self.caret_glide.frame();
        if std::mem::take(&mut self.autoscroll) && self.reveal.is_none() {
            self.reveal = Some((Reveal::Caret, 0));
        }
        // 打字机模式: a page resized (the window, the sidebar, 专注模式) under a
        // centred caret keeps its line in the middle, at once.
        let size = window.viewport_size();
        if self.tw_size.replace(size).is_some_and(|was| was != size) && self.tw_centred && self.typewriter_on() && self.reveal.is_none() {
            self.reveal = Some((Reveal::Caret, 0));
            self.tw_snap = true;
        }
        // The handle floats above everything (deferred), so the page viewport
        // doesn't clip it: hide it once its block's top scrolls out of view.
        let viewport = self.list.viewport_bounds();
        self.hover_clipped = self.html_hover.or(self.hover)
            .and_then(|id| self.block_bounds.borrow().get(&id).copied())
            .is_some_and(|b| {
                // under the floating outline: the handle would be drawn over the panel
                let reach = Bounds::from_corners(point(b.left() - px(62.), b.top()), point(b.left(), b.top() + px(26.)));
                b.top() < viewport.top() || b.top() + px(26.) > viewport.bottom() || self.cat_rect.get().is_some_and(|c| c.intersects(&reach))
            });
        self.code_rows = code_rows(&self.cache.borrow());
        // Sets the margins `sync_items` keys on.
        if let Some(w) = self.flow.as_ref().map(|f| f.width) { self.layout = super::catalogue::PageLayout { content: w, ..Default::default() } } else { self.update_catalogue(window, cx); }
        let catalogue = self.render_catalogue(window, cx);
        // Reads last frame's bar segments.
        self.table_autoscroll(window);
        self.block_autoscroll(window);
        self.tick_drag_fx(window);
        self.text_autoscroll(window, cx);
        self.tick_drop_flash(window);
        if let Some((_, t0)) = self.fold_anim {
            if t0.elapsed().as_secs_f32() >= 0.2 {
                self.fold_anim = None;
            }
            window.request_animation_frame();
        }
        self.cache.borrow_mut().clear();
        self.block_bounds.borrow_mut().clear();
        self.cm.end.set(None);
        self.rendered_top.set(None);
        self.tables.geo.borrow_mut().clear();
        self.tables.page = (self.list.logical_scroll_top(), f32::from(self.list.viewport_bounds().size.height).max(f32::from(window.viewport_size().height)));
        self.tables.row_top.set(None);
        self.tables.stuck.borrow_mut().clear();
        self.img.boxes.borrow_mut().clear();

        if self.tick_grid_animations() {
            window.request_animation_frame();
        }
        let focused = self.focus.is_focused(window);
        // The which-key card goes when the note or the window loses the focus: it does not wait to come back.
        let active = window.is_window_active();
        if (!focused || (self.which_key.2 && !active)) && (self.which_key.0 || self.which_key.1.is_some()) { self.which_key.0 = false; self.which_key.1 = None; }
        self.which_key.2 = active;
        self.touch_frame(focused, window, cx);
        self.sync_topic(window, cx);
        self.sync_days(window, cx);
        self.below_h = self.below_height();
        self.sync_items(focused, super::cover::cover_height(window));
        self.hold_topic_row(cx);
        self.hold_day_row(cx);
        self.sync_lit(window);
        let generation = self.core.generation;
        // Typing keeps the units (the blocks are the same), and the formula numbers unless a formula's block was typed in.
        let same = self.same_blocks_since(self.frame.generation);
        let units = if same { self.frame.units.clone() } else { Rc::default() };
        let eqnos = if self.plain_since(self.frame.generation) { self.frame.eqnos.clone() } else { Rc::new(equation_numbers(&self.core.doc)) };
        // Walking a long document for the selected blocks costs ~10ms
        // (1M chars): only when the selection or the blocks changed.
        let selected = match same && self.frame.sel == self.core.block_sel {
            true => self.frame.selected.clone(),
            false => Rc::new(self.core.block_sel_ids().into_iter().collect()),
        };
        self.frame = Frame { generation: Some(generation), units, eqnos, selected, sel: self.core.block_sel, focused };
        // Filled in as the list renders its visible items.
        self.handle_targets.clear();

        let flow = self.flow.is_some().then(|| self.flow_column(window, cx));
        let topic_layer = self.topic_layer(window, cx);
        let day_bar = self.day_bar(cx);
        let entity = cx.entity();
        let focus = self.focus.clone();
        let dragging = self.dragging;
        let col_dragging = self.col_drag.is_some();
        let col_overlay = self.col_drag_overlay();
        let table_dragging = self.tables.drag.is_some();
        let table_overlay = self.table_drag_overlay();
        let block_dragging = self.block_drag.is_some();
        let block_overlay = self.block_drag_overlay(cx);
        let image_dragging = self.resizing_image() || self.crop_dragging();
        let cover_grab = self.cover_grabbed();
        let image_layer = self.image_drag_layer();
        let file_line = self.file_drop_line();
        let pointer_hidden = self.pointer_hidden;
        let read_only = self.read_only;
        let takes_text = !read_only && self.vim_accepts_text();
        let ime_off = focused && self.vim_wants_ime_off();
        let vim_keys = !read_only && !takes_text;
        let vim_corner = (focused && self.vim_enabled()).then(|| {
            div().absolute().bottom(px(12.)).right(px(34.)).flex().flex_col().items_end().gap(px(6.))
                .children(self.render_which_key()).children(self.render_vim_badge())
        });
        let flash = self.render_flash_overlay(cx);
        let origin = self.content_origin.clone();
        let pane0 = self.pane_size();
        let links = entity.clone();
        let (drawn, pages) = (self.cm.drawn.clone(), self.list.clone());
        let root_canvas = canvas(
            move |b, window, cx| {
                origin.set(b.origin);
                drawn.set(pages.scroll_px_offset_for_scrollbar().y.as_f32());
                // Only now have the page's text elements filled this frame's layout cache (#818).
                links.read(cx).pointer_rects().into_iter().map(|r| window.insert_hitbox(r, HitboxBehavior::Normal)).collect::<Vec<_>>()
            },
            move |bounds, link_hitboxes, window, cx| {
                if takes_text {
                    window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                }
                window.set_ime_active(!(ime_off && window.is_window_active()));
                // A pinch over the note zooms its text, as ⌘+ / ⌘− do, and never scrolls it: `PINCH_STEP`
                // of a pinch is one step (a board or a 数据库 in front keeps its own). ⌘-wheel only scrolls:
                // zooming on it surprised people (group report, 2026-12-04).
                const PINCH_STEP: f32 = 0.08;
                let e = entity.clone();
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || !bounds.contains(&ev.position) || e.read(cx).viewer_open() { return }
                    cx.stop_propagation();
                    e.update(cx, |ed, cx| ed.zoom_gesture(ev.delta / PINCH_STEP, window, cx));
                });
                // Links point (`cursor: pointer`).
                for h in &link_hitboxes {
                    window.set_cursor_style(CursorStyle::PointingHand, h);
                }
                {
                    let ed = entity.read(cx);
                    let stale = ed.content_origin.get() != origin0
                        || bounds.size != pane0
                        || probes.iter().any(|(p, v)| ed.probe(*p) != *v)
                        || code_rows(&ed.cache.borrow()) != ed.code_rows;
                    if stale {
                        // Painting: `refresh` would be dropped.
                        let e = entity.clone();
                        window.on_next_frame(move |_, cx| e.update(cx, |_, cx| cx.notify()));
                    }
                }
                if pointer_hidden {
                    crate::devtools::hide_cursor(cx);
                    let e = entity.clone();
                    window.on_mouse_event(move |_: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| {
                                ed.pointer_hidden = false;
                                cx.notify();
                            });
                        }
                    });
                }
                // Touch screens (iOS): long press to select, selection handles.
                {
                    let e = entity.clone();
                    window.on_mouse_event(move |ev: &LongPressEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble && (ev.phase != TouchPhase::Started || bounds.contains(&ev.start_position)) {
                            e.update(cx, |ed, cx| ed.on_long_press(ev, window, cx));
                        }
                    });
                    let e = entity.clone();
                    window.on_mouse_event(move |ev: &TouchDragEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble && (ev.phase != TouchPhase::Started || bounds.contains(&ev.start_position)) {
                            e.update(cx, |ed, cx| ed.on_touch_drag(ev, window, cx));
                        }
                    });
                }
                if dragging {
                    let e = entity.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| match ev.pressed_button {
                                Some(MouseButton::Left) => ed.drag_to(ev.position, cx),
                                // The button went up somewhere we didn't see.
                                _ => ed.end_drag(None, cx),
                            });
                        }
                    });
                    let e = entity.clone();
                    window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| ed.end_drag(Some(ev.position), cx));
                        }
                    });
                }
                if col_dragging {
                    let e = entity.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| match ev.pressed_button {
                                Some(MouseButton::Left) => ed.col_drag_to(ev.position.x, cx),
                                _ => ed.end_col_drag(window, cx),
                            });
                        }
                    });
                    let e = entity.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| ed.end_col_drag(window, cx));
                        }
                    });
                }
                if table_dragging {
                    let e = entity.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| ed.table_drag_move(ev.position, ev.pressed_button == Some(MouseButton::Left), window, cx));
                        }
                    });
                    let e = entity.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| ed.end_table_drag(window, cx));
                        }
                    });
                }
                if block_dragging {
                    let e = entity.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| ed.block_drag_move(ev.position, ev.pressed_button == Some(MouseButton::Left), window, cx));
                        }
                    });
                    let e = entity.clone();
                    window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| ed.end_block_drag(Some(ev.position), window, cx));
                        }
                    });
                }
                if cover_grab {
                    // 调整图片位置 follows the pointer outside the cover.
                    let e = entity.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| match ev.pressed_button {
                                Some(MouseButton::Left) => ed.cover_drag_to(ev.position, cx),
                                _ => ed.end_cover_grab(cx),
                            });
                        }
                    });
                    let e = entity.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| ed.end_cover_grab(cx));
                        }
                    });
                }
                if image_dragging {
                    // The handle or crop box keeps following the pointer
                    // outside the page.
                    let e = entity.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| match ev.pressed_button {
                                Some(MouseButton::Left) if ed.resizing_image() => ed.resize_to(ev.position.x, cx),
                                Some(MouseButton::Left) => ed.crop_drag_to(ev.position, ev.modifiers.shift, cx),
                                _ => {
                                    ed.end_resize(cx);
                                    ed.end_crop_drag(cx);
                                }
                            });
                        }
                    });
                    let e = entity.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| {
                                ed.end_resize(cx);
                                ed.end_crop_drag(cx);
                            });
                        }
                    });
                }
                entity.update(cx, |ed, cx| {
                    ed.start_downloads(cx);
                    ed.start_thumbs(cx);
                    // A notify during the draw is dropped (even a deferred
                    // one); send it from a task, after the frame.
                    if ed.update_active() {
                        cx.spawn(async |this, cx| this.update(cx, |_, cx| cx.notify())).detach();
                    }
                    if ed.flow.is_none() { ed.apply_reveal(window) } else { ed.reveal_in_page(cx) }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let whole = flow.is_none();
        let root = div()
            .key_context(if read_only { "EditorRO" } else if vim_keys { "EditorVim" } else { "Editor" })
            .on_key_down(cx.listener(|ed, ev: &KeyDownEvent, window, cx| {
                if ed.read_only {
                    if ed.focus.is_focused(window) && ed.flow.is_none() { ed.read_only_key(ev, cx); }
                } else if ed.html_focus.is_none() {
                    ed.handle_vim_key(ev, window, cx);
                }
            }))
            .track_focus(&self.focus)
            .w_full()
            .when(whole, |d| d.h_full())
            .relative()
            // No fill of its own: the note panel behind it is white and rounded.
            .font_family(theme::ui_family())
            .text_color(Theme::text())
            .on_mouse_move(cx.listener(Self::on_hover_move))
            .on_scroll(cx.listener(|ed, _: &ScrollEvent, _, _| ed.wheel_stops_glide()))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|ed, ev: &MouseUpEvent, window, cx| {
                    if ed.finish_multi() { return cx.notify() }
                    ed.end_resize(cx);
                    ed.end_crop_drag(cx);
                    ed.end_col_drag(window, cx);
                    ed.end_table_drag(window, cx);
                    ed.end_block_drag(Some(ev.position), window, cx);
                    ed.button_release(ev.position, cx);
                    ed.gap_release(ev.position, window, cx);
                    ed.end_drag(Some(ev.position), cx);
                    ed.brush_release(window, cx);
                    ed.touch_up(ev, window, cx)
                }),
            );
        // Give AXSelectedText only the focused selection, never the whole note (#845).
        let selection = if window.is_a11y_active() && focused && active {
            self.accessible_selection()
        } else { None };
        if whole || !read_only { self.register_actions(root, cx) } else { self.register_reading(root, cx) }
            .id("editor-document")
            .role(accesskit::Role::MultilineTextInput)
            .a11y_synthetic_children(move |tree| {
                if let Some(text) = selection { expose_selection(tree, text); }
            })
            .child(
                div()
                    .id("editor-page")
                    .w_full()
                    .when(whole, |d| d.h_full())
                    // The note's own labels (list numbers, captions) keep the
                    // platform face; the menus over it follow 界面字体.
                    .font_family(theme::DOC_UI_FONT)
                    .cursor(CursorStyle::IBeam)
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                    .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_click))
                    // a link to a page: a tab behind, as a browser's middle click
                    .on_mouse_down(MouseButton::Middle, cx.listener(Self::middle_down))
                    .on_mouse_up(MouseButton::Middle, cx.listener(|e, ev: &MouseUpEvent, _, cx| {
                        if e.finish_multi() { cx.notify(); } else { e.middle_click(ev.position, cx); }
                    }))
                    // Off the page (the sidebar, the 评论 pane, out of the window): no move
                    // reaches the editor, so the handle would stay where the pointer last was.
                    .on_hover(cx.listener(|ed, on: &bool, window, cx| if !*on { ed.hover_left(window.mouse_position(), cx) }))
                    // (over a section or a day drawn inside a page, that page says whose they are: `file_drag_over`)
                    .when(whole, |d| d.on_drag_move(cx.listener(Self::file_drag_move)).on_drop(cx.listener(Self::drop_files)))
                    .map(|d| match flow { Some(col) => d.child(col), None => d.child(list(self.list.clone(), cx.processor(Self::render_item)).size_full()) }),
            )
            // the page's scrollbar over the 评论 pane's right edge, at the window's (飞书)
            .children(comments)
            .when(whole, |d| d.child(self.page_scrollbar()))
            .children(topic_layer)
            .children(day_bar)
            .children(file_line)
            .children(catalogue)
            .children(overlays)
            .children(col_overlay)
            .children(table_overlay)
            .children(block_overlay)
            .children(image_layer)
            .children(flash)
            .children(if zoom_badge.is_some() { None } else { vim_corner })
            .children(zoom_badge)
            .children(place)
            .children(marquee)
            .children(find_box)
            .children(lightbox)
            .children(board)
            .child(root_canvas)
    }
}

fn expose_selection(tree: &mut gpui::A11ySubtreeBuilder, text: String) {
    use accesskit::{Node, Role, TextPosition, TextSelection};
    use unicode_segmentation::UnicodeSegmentation;
    if text.is_empty() { return }
    let node = tree.synthetic_node_id("selection");
    let mut run = Node::new(Role::TextRun);
    let mut lengths = Vec::new();
    for g in text.graphemes(true) {
        if let Ok(len) = u8::try_from(g.len()) { lengths.push(len); }
        else { lengths.extend(g.chars().map(|c| c.len_utf8() as u8)); }
    }
    let count = lengths.len();
    run.set_character_lengths(lengths);
    run.set_value(text);
    if tree.push_child(node, run) {
        tree.parent_node().set_text_selection(TextSelection {
            anchor: TextPosition { node, character_index: 0 },
            focus: TextPosition { node, character_index: count },
        });
    }
}

/// Wrapped rows per hard line of every laid-out code block.
fn code_rows(cache: &HashMap<BlockId, crate::rich_text::text::TextLayout>) -> HashMap<BlockId, Vec<usize>> {
    cache.iter().filter(|(_, l)| l.mono).map(|(id, l)| (*id, l.rows_per_line())).collect()
}

/// Scripts find a block by its first words (`bounds block <words>`; devtools builds only).
fn block_probe(b: &Block, ghost: bool) -> Option<AnyElement> {
    if ghost || crate::devtools::anchor_probe("").is_none() { return None }
    crate::devtools::anchor_probe(format!("block {}", b.text.text.chars().take(12).collect::<String>()))
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { crate::hotpatch::call(|| self.render_whole(window, cx)) }
}

impl Editor {
    fn render_whole(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if !self.core.extra.is_empty() && !self.multi_allowed() { self.core.extra.clear(); }
        let t0 = web_time::Instant::now();
        if self.html_focus.as_ref().is_some_and(|f| !f.is_focused(window)) { self.html_focus = None; }
        if let Some(page) = self.html_page(window, cx) { return page }
        // A board open over the whole window covers the note: only the board
        // renders (the note would otherwise be laid out again on every frame
        // the board draws, and its keys and pointer handlers sit under it).
        // Focus given to the editor (its tab or window coming back, its row clicked again, a dialog
        // closed) goes on to the board: the editor isn't drawn, so the keys went nowhere and the
        // tool letters waited for a click on the canvas.
        if self.board_open() {
            if self.focus.is_focused(window) && let Some(b) = self.board_view() { b.update(cx, |b, cx| b.focus(window, cx)); }
            return div().size_full().children(self.board_el()).into_any_element();
        }
        // The 自定义 picker goes with the colour panel it opened in.
        if self.custom_pick.is_some() && !matches!(self.menu, Some(Menu::Color | Menu::Block { sub: Some(super::view::BlockSub::Color), .. })) {
            self.custom_pick = None;
            if self.color_field.focus_handle(cx).is_focused(window) { window.focus(&self.focus, cx); }
        }
        if self.table_open() { return div().size_full().children(self.table_el()).into_any_element(); }
        // Which caption (if any) is being typed in this frame. Captions that
        // are not focused render their inline formulas instead of the source.
        let editing = self.captions.iter()
            .find(|(_, (f, _))| f.read(cx).focus_handle(cx).is_focused(window))
            .map(|(id, _)| *id);
        self.caption_editing = (!self.read_only).then_some(editing).flatten();
        // 添加标题's line closes once its field has had the caret and lost it (empty: it takes no room again).
        if let Some((o, seen)) = self.tables.caption_open {
            if editing == Some(o) { self.tables.caption_open = Some((o, true)) } else if seen { self.tables.caption_open = None }
        }
        let el = self.render_editor(window, cx).into_any_element();
        // tools/perf: the first document drawn, and the first with the caret in it (ready to type)
        if fdl_core::perf::on() { fdl_core::perf::first("editor.drawn"); if self.focus.is_focused(window) { fdl_core::perf::first("editor.typeable") } }
        crate::devtools::RENDER_NS.fetch_add(t0.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
        el
    }
}

impl Editor {
    /// The fill an embedding app put behind a block (`set_block_fills`). None for most blocks.
    pub(super) fn mark_fill(&self, id: BlockId) -> Option<Hsla> { self.block_fills.get(&id).copied() }

    /// 放大 / 缩小's percentage at the note's bottom right (shadcn's `Badge`), a
    /// second, then it fades.
    fn zoom_badge_el(&self, window: &mut Window) -> Option<AnyElement> {
        let (pct, t0) = self.zoom_badge.as_ref()?;
        let e = t0.elapsed().as_secs_f32();
        if e >= ZOOM_BADGE + 0.2 { return None }
        window.request_animation_frame();
        let a = if e > ZOOM_BADGE { (ZOOM_BADGE + 0.2 - e) / 0.2 } else { 1. };
        Some(div().absolute().bottom(px(12.)).right(px(34.)).opacity(a).child(crate::design::Badge::secondary(format!("{pct}%"))).into_any_element())
    }
}

/// A divider (`hr`) in the theme's line style and width, centred in `height`.
fn divider(height: f32, color: Hsla) -> AnyElement {
    div()
        .h(px(height))
        .w_full()
        .child(
            canvas(
                |_, _, _| {},
                move |b, _, window, _| {
                    let y = b.center().y;
                    let st = theme::style();
                    let w = st.num("hr.width");
                    match st.line("hr.style") {
                        crate::themes::LineStyle::Dotted => {
                            let n = (f32::from(b.size.width) / 5.).floor() as usize;
                            let left = b.left() + (b.size.width - px(5. * n as f32 - 3.5)) / 2.;
                            for i in 0..n {
                                let x = left + px(5. * i as f32);
                                window.paint_quad(fill(Bounds::new(point(x, y - px(w / 2.)), size(px(w), px(w))), color).corner_radii(px(w / 2.)));
                            }
                        }
                        crate::themes::LineStyle::Solid => window.paint_quad(fill(Bounds::new(point(b.left(), y - px(w / 2.)), size(b.size.width, px(w))), color)),
                        crate::themes::LineStyle::Dashed => {
                            let mut x = b.left();
                            while x < b.right() {
                                window.paint_quad(fill(Bounds::new(point(x, y - px(w / 2.)), size(px(6.).min(b.right() - x), px(w))), color));
                                x += px(10.);
                            }
                        }
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

/// How long 放大 / 缩小's percentage stays before it fades (s).
const ZOOM_BADGE: f32 = 1.;

impl R<'_> {
fn spec_for_feishu(&self, b: &Block, env: Env) -> TextSpec {
        // The feishu base only supplies defaults: whatever the theme sets wins, as on craft.
        let st = theme::style();
        let mut spec = TextSpec::body();
        if env.cell {
            spec.size = theme::doc_len(st.num("table.size"));
            spec.line_height = theme::doc_len(st.num("table.line-height"));
        }
        if env.nowrap { spec.wrap = false; spec.ellipsis = true; }
        if let BlockKind::Heading { level, .. } = b.kind {
            let m = theme::heading_metrics(level);
            spec.size = m.size;
            spec.line_height = m.line_height;
            spec.weight = theme::heading_weight(level);
            spec.letter_spacing = spec.size * -0.02;
            if let Some(c) = theme::heading_color(level) { spec.color = c; }
            let f = theme::heading_font(level);
            if f != theme::body_font() { spec.font = Some(f); }
        }
        spec.dim_marks = env.quote;
        if env.quote {
            spec.italic = st.flag("quote.italic");
        }
        if let Some(c) = env.color {
            spec.color = c;
        }
        if let BlockKind::Todo { done: true } = b.kind {
            spec.color = Theme::todo_done();
            spec.strike_all = st.flag("done.strike");
        }
        footnote_def_style(b, &mut spec, Theme::text_caption());
        spec
    }
}

/// A Markdown footnote's `[^id]: …` line: as footnotes are set, smaller (.875em) and in the caption colour.
fn footnote_def_style(b: &Block, spec: &mut TextSpec, caption: Hsla) {
    if b.kind != BlockKind::Text || fdl_core::paste::footnote_def(&b.text.text).is_none() { return }
    spec.size *= 0.875;
    spec.line_height *= 0.875;
    spec.color = caption;
}

impl R<'_> {
pub(super) fn block_feishu(&self, b: &Block, siblings: &[Block], idx: usize, env: Env, cx: &mut Context<Editor>) -> AnyElement {
        if !env.cell && !env.in_callout && !matches!(b.kind, BlockKind::Column { .. }) && !self.ghost {
            self.targets.borrow_mut().push(b.id);
        }
        let content: AnyElement = match &b.kind {
            BlockKind::Text | BlockKind::Heading { .. } => self.text_block(b, env, cx),
            BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Todo { .. } => self.list_item(b, siblings, idx, env, cx),
            BlockKind::Code { lang, wrap, .. } => self.code_block(b, lang, *wrap, cx),
            BlockKind::Quote => {
                let st = theme::style();
                let (indent, bar) = (st.num("quote.indent"), st.num("quote.bar"));
                let rtl = block_rtl(b);
                div()
                    .relative()
                    .when(!rtl, |d| d.pl(px(indent)))
                    .when(rtl, |d| d.pr(px(indent)))
                    .child(div().absolute().when(!rtl, |d| d.left_0()).when(rtl, |d| d.right_0()).top_0().bottom_0().w(px(bar)).rounded(px((bar / 2.).min(1.))).bg(Theme::quote_bar()))
                    .child(self.blocks(&b.children, Env { color: st.color("quote.color").or(env.color), quote: true, width: env.width - indent, ..env }, cx))
                    .into_any_element()
            }
            BlockKind::Callout { emoji, bg, border, text_color, .. } => {
                // No colour of its own: the base's light orange, or the theme's.
                let bgc = bg.as_ref().and_then(|c| theme::callout_bg(&c.0)).or_else(|| theme::callout_bg("light-orange")).unwrap_or(theme::c(0xfff5eb));
                let bc = border.as_ref().and_then(|c| theme::callout_border(&c.0)).or_else(|| theme::callout_border("orange")).unwrap_or(theme::c(0xfed4a4));
                let tc = text_color.as_ref().and_then(|c| theme::text_color(&c.0)).or(env.color);
                let id = b.id;
                let rtl = block_rtl(b);
                // `.docx-callout-block.hovered` (handle menu open): `--B200` ring;
                // `.selected`: `--text-link-hover` border. Both drop the fill
                // so the block tint shows.
                let menu_on = matches!(&self.ed.menu, Some(Menu::Block { block, .. }) | Some(Menu::Add { block, .. }) if *block == id);
                let selected = !menu_on && self.selected.contains(&id);
                let st = theme::style();
                div()
                    .relative()
                    .flex()
                    .when(rtl, |d| d.flex_row_reverse())
                    .px(px(st.num("callout.pad-x")))
                    .py(px(st.num("callout.pad-y")))
                    .rounded(px(st.num("callout.radius")))
                    .map(|d| match st.num("callout.border").round() as i32 { ..=0 => d, 1 => d.border_1(), _ => d.border_2() })
                    .border_color(if menu_on {
                        Theme::code_hover_ring()
                    } else if selected {
                        Theme::primary_500()
                    } else {
                        bc
                    })
                    .when(!menu_on && !selected, |d| d.bg(bgc))
                    .when(menu_on, |d| {
                        d.child(outer_ring(Theme::code_hover_ring()))
                    })
                    .child(
                        div()
                            .id(("callout-emoji", id.0))
                            .flex_none()
                            .size(px(24.))
                            .mt(px((super::emoji_picker::callout_emoji_height(b.children.first().map(|c| &c.kind)) - 24.) / 2.))
                            .rounded(px(4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(20.))
                            .line_height(px(24.))
                            .cursor_control()
                            .hover(|s| s.bg(Theme::fill_hover()))
                            .tip_above(crate::l10n::text("点击更换图标"), None)
                            .child(SharedString::from(emoji.clone()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |e, _, window, cx| {
                                    cx.stop_propagation();
                                    e.toggle_emoji_picker(super::emoji_picker::EmojiTarget::Callout(id), window, cx);
                                }),
                            ),
                    )
                    .child(div().flex_1().min_w_0().when(!rtl, |d| d.ml(px(8.))).when(rtl, |d| d.mr(px(8.))).child(self.blocks(&b.children, Env { color: tc, in_callout: true, width: env.width - (2. * st.num("callout.pad-x") + 32. + 2. * st.num("callout.border").round().clamp(0., 2.)), ..env }, cx)))
                    .into_any_element()
            }
            BlockKind::Divider => divider(25., theme::style().color("hr.color").unwrap_or_else(Theme::line_divider)),
            BlockKind::Image { .. } => self.image(b, env, cx),
            BlockKind::SubPageList => self.sub_page_list(b, cx),
            BlockKind::Html(source) => self.html_widget(b, source, cx),
            BlockKind::Countdown(c) => self.countdown(b, c, cx),
            BlockKind::Board(bd) => self.board_block(b, bd, cx),
            BlockKind::DataTable(t) => self.datatable_block(b, t, cx),
            BlockKind::File(f) => self.file(b, f, env, cx),
            BlockKind::Embed { view, height } => self.embed_block(b, *view, *height, env, cx),
            BlockKind::Table(t) if self.ghost => self.ghost_table(b, t, env.width, cx),
            BlockKind::Table(t) => self.table(b, t, env.root, env.width, cx),
            BlockKind::Grid => self.grid(b, env, cx),
            BlockKind::Column { .. } => self.blocks(&b.children, env, cx).into_any_element(),
            BlockKind::Raw { tag, .. } => div()
                .px(px(12.))
                .py(px(8.))
                .rounded(px(8.))
                .bg(Theme::bg_overlay())
                .text_size(px(14.))
                .line_height(px(22.))
                .text_color(Theme::text_caption())
                .child(crate::localized_format!("<{tag}> 本地版暂不支持编辑，已原样保留", "<{tag}> Editing is not supported; original content is preserved"))
                .into_any_element(),
        };
        let atomic_sel = !self.ghost
            && !b.kind.has_text()
            && !b.kind.is_container()
            && !self.ed.core.in_block_mode()
            && !self.ed.core.sel.is_collapsed()
            && self.ed.core.atomic_selected_by(b.id, || self.units());
        let atomic_caret = !self.ghost
            && !b.kind.has_text()
            && !b.kind.is_container()
            && !matches!(b.kind, BlockKind::Table(_) | BlockKind::Image { .. } | BlockKind::File(_) | BlockKind::Html(_) | BlockKind::Embed { .. })
            && self.ed.core.sel.is_collapsed()
            && self.ed.core.sel.head.block == b.id
            && !self.ed.core.in_block_mode();
        let selected = self.selected.contains(&b.id) || atomic_sel;
        let handle = (!env.cell && !env.in_callout && !self.ghost && self.ed.handle_block() == Some(b.id))
            .then(|| {
                let first_line = match &b.kind {
                    BlockKind::Text | BlockKind::Heading { .. } | BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Todo { .. } => {
                        self.spec_for(b, env).line_height
                    }
                    // Centered on the first code line (3px below the block top).
                    BlockKind::Code { .. } => 32.,
                    _ => 26.,
                };
                self.ed.handle(b.id, first_line, cx)
            })
            .flatten();
        // `.background-mask`: behind the block, inset like the selection
        // mask; a flattened subtree's rows continue it below.
        let bg = b.bg.as_ref().filter(|_| b.kind.takes_bg()).and_then(|c| theme::block_bg(&c.0)).map(|fill| {
            let m = div().absolute().top_0().left(px(-2.)).right(px(-2.)).bottom_0().bg(fill);
            if self.flat == Some(b.id) { m.rounded_t(px(6.)) } else { m.rounded(px(6.)) }
        });
        div()
            .relative()
            .w_full()
            .children(bg)
            .child(content)
            .child(record_bounds(b.id, self.bounds.clone()))
            .children(block_probe(b, self.ghost))
            .children(handle)
            .children(self.fold_button(b, env, cx))
            .when(!self.ghost && self.ed.is_dragged(b.id), |d| d.opacity(0.))
            .children(self.ed.drop_flash_el(b.id).filter(|_| !self.ghost))
            .when(atomic_caret && self.focused, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .rounded(px(4.))
                        .border_2()
                        .border_color(Theme::primary_500()),
                )
            })
            // A table draws its own selection (tinted bars and cells).
            .when(selected && !matches!(b.kind, BlockKind::Table(_) | BlockKind::File(_) | BlockKind::Html(_) | BlockKind::Embed { .. }), |d| {
                // Rows of a flattened subtree continue the highlight below.
                let (tint, r) = self.ed.block_tint();
                let hl = div().absolute().top_0().left(px(-2.)).right(px(-2.)).bottom_0().bg(tint);
                d.child(if self.flat == Some(b.id) { hl.rounded_t(px(r)) } else { hl.rounded(px(r)) })
            })
            .into_any_element()
    }
}

impl R<'_> {
fn text_block_feishu(&self, b: &Block, env: Env, cx: &mut Context<Editor>) -> AnyElement {
        let spec = self.spec_for(b, env);
        if !env.cell && self.ed.toc_shown(b, self.focused) { return self.toc(b, spec.size, spec.line_height, cx) }
        let placeholder = self.block_placeholder(b, env);
        let (lh, size, weight) = (spec.line_height, spec.size, spec.weight);
        let align = if b.align == Align::Justify && (env.cell || matches!(b.kind, BlockKind::Heading { .. })) { Align::Left } else { b.align };
        let mut el = self.text_el(b.id, &b.text, spec, align, placeholder);
        el.spec.first_line_indent = !env.cell && !env.quote && !env.in_callout && env.depth == 0 && self.ed.source_index.is_none() && crate::themes::indent_body(b);
        // A doc whose only block is empty shows the "first-line placeholder"
        // instead: #8f959e (measured) and 2px in from the content edge.
        if matches!(b.kind, BlockKind::Text) && self.only_empty_block(b) {
            el.placeholder_color = Some(Theme::text_placeholder());
            el.placeholder_dx = 2.;
        }
        let BlockKind::Heading { .. } = b.kind else {
            return div().child(el).child(self.children_of(b, env, cx)).into_any_element();
        };
        // `.heading-order`: a flex row of number + text, on one baseline.
        let rtl = block_rtl(b);
        let line = match self.ed.heading_orders.get(&b.id) {
            Some(order) => div()
                .flex()
                .when(rtl, |d| d.flex_row_reverse())
                .child(
                    div()
                        .flex_none()
                        .h(px(lh))
                        .px(px(2.))
                        .when(!rtl, |d| d.mr(px(6.)))
                        .when(rtl, |d| d.ml(px(6.)))
                        .rounded(px(2.))
                        .flex()
                        .items_center()
                        .whitespace_nowrap()
                        .font_family(crate::theme::NUMERAL_FONT)
                        .font_weight(weight)
                        .text_size(px(size))
                        .text_color(Theme::primary())
                        .child(order.clone()),
                )
                .child(div().flex_1().min_w_0().child(el))
                .into_any_element(),
            None => el.into_any_element(),
        };
        div().child(line).child(self.children_of(b, env, cx)).into_any_element()
    }
}

impl R<'_> {
fn list_item_feishu(&self, b: &Block, siblings: &[Block], idx: usize, env: Env, cx: &mut Context<Editor>) -> AnyElement {
        let spec = self.spec_for(b, env);
        let lh = spec.line_height;
        let id = b.id;
        // An item that reads right to left (see `text::row_starts`) keeps its
        // marker on the right, beside the text.
        let rtl = b.align == crate::model::Align::Left && crate::bidi::rtl_line(b.text.text.split('\n').next().unwrap_or(""));
        let marker: AnyElement = match b.kind {
            // Drawn rather than typeset so the dot size (5.5) and its centring
            // on the line don't depend on how the font's bullet glyph renders.
            BlockKind::Bullet => {
                let c = theme::style().color("bullet.color").unwrap_or_else(Theme::primary);
                let dot = div().size(px(5.5)).flex_none();
                let dot = match env.depth % 3 {
                    0 => dot.rounded_full().bg(c),
                    1 => dot.rounded_full().border_1().border_color(c),
                    _ => dot.size(px(5.)).bg(c),
                };
                div().w(px(18.)).when(!rtl, |d| d.pl(px(4.)).mr(px(6.))).when(rtl, |d| d.pr(px(4.)).ml(px(6.)).justify_end()).flex().child(dot).into_any_element()
            }
            BlockKind::Ordered { .. } => div()
                .id(("ordered-number", id.0))
                .rounded(px(3.))
                .when(!self.ed.read_only, |d| d.cursor_control().hover(|s| s.bg(Theme::fill_hover())))
                .on_mouse_down(MouseButton::Left, cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if !e.read_only { e.open_ordered_number(id, env.depth, ev.position, window, cx); }
                }))
                .min_w(px(18.))
                .px(px(2.))
                .when(!rtl, |d| d.mr(px(6.)))
                .when(rtl, |d| d.ml(px(6.)))
                .whitespace_nowrap()
                .font_family(crate::theme::NUMERAL_FONT)
                .text_size(px(spec.size))
                .text_color(theme::style().color("number.color").unwrap_or_else(Theme::primary))
                .child(core::ordered_marker(core::ordered_number(siblings, idx), env.depth))
                .into_any_element(),
            _ => {
                let done = matches!(b.kind, BlockKind::Todo { done: true });
                let st = theme::style();
                let box_size = st.num("task.size");
                let check = st.color("task.check").unwrap_or_else(Theme::primary_500);
                div()
                    .id(("todo", id.0))
                    .size(px(box_size))
                    .when(!rtl, |d| d.mr(px(8.)))
                    .when(rtl, |d| d.ml(px(8.)))
                    .rounded(px(st.num("task.radius")))
                    .border_1()
                    .border_color(st.color("task.border").unwrap_or_else(Theme::text))
                    .hover(|s| s.border_color(Theme::primary()))
                    .bg(crate::theme::raised(Theme::bg_body()))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_control()
                    .when(done, |d| d.child(icon("todo-check", box_size * 0.875, check)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, _, window, cx| {
                            cx.stop_propagation();
                            window.focus(&e.focus, cx);
                            e.core.toggle_todo(id);
                            e.changed_preserving_viewport(window, cx);
                        }),
                    )
                    .into_any_element()
            }
        };
        let el = self.text_el(b.id, &b.text, spec, b.align, None);
        // A to-do row has no fill of its own, hovered or holding the caret, as no other block does (#658).
        div()
            .child(
                div()
                    .id(("row", id.0))
                    .flex()
                    // (its line is the one of what it holds, drawn right after it)
                    .when_some(holds(b), |d, down| d.h_0().relative().top(px((down - lh / 2.).max(0.))))
                    .when(rtl, |d| d.flex_row_reverse())
                    .child(
                        div()
                            .flex_none()
                            .h(px(lh))
                            .flex()
                            .items_center()
                            .child(marker),
                    )
                    .child(div().flex_1().min_w_0().child(el)),
            )
            .child(self.children_of(b, env, cx))
            .into_any_element()
    }
}

impl R<'_> {
fn code_block_feishu(&self, b: &Block, lang: &str, wrap: bool, cx: &mut Context<Editor>) -> AnyElement {
        let st = theme::style();
        let id = b.id;
        let g = SharedString::from(format!("code-{}", id.0));
        let line = theme::doc_len(st.num("pre.line"));
        let spec = TextSpec {
            size: theme::doc_len(st.num("pre.size")),
            line_height: line,
            weight: FontWeight::NORMAL,
            color: st.color("pre.color").unwrap_or_else(Theme::text_code),
            mono: true,
            strike_all: false,
            wrap,
            letter_spacing: 0.,
            first_line_indent: false,
            dim_marks: false,
            link_underline: false,
            tones: None,
            doc_font: true,
            font: None,
            italic: false,
            font_runs: None,
            metrics: None,
            breaks: None,
            shift: Point::default(),
            caption_math: false,
            ellipsis: false,
            files: false,
        };
        // Line numbers follow the wrapped rows of the last layout.
        let rows_per_line: Vec<usize> = {
            let hard = b.text.text.split('\n').count();
            let mut v = vec![1; hard];
            if wrap && let Some(rows) = self.ed.code_rows.get(&id) {
                for (n, r) in v.iter_mut().zip(rows) {
                    *n = (*r).max(1);
                }
            }
            v
        };
        let text = b.text.text.clone();
        let mut el = self.text_el(id, &b.text, spec, Align::Left, None);
        if lang != "Plain Text" {
            let lang = lang.to_string();
            el.highlight = Some(Box::new(move |t| crate::highlight::spans(&lang, t)));
        }
        // Header: fold triangle, caption at x 29, then the toolbar (22 tall,
        // right-aligned), revealed on hover / while editing.
        let editing = self.focused && self.ed.core.sel.head.block == id;
        // Its language list open: the toolbar stays with the button it hangs from (#573).
        let lang_open = matches!(&self.ed.menu, Some(Menu::Lang { block, .. }) if *block == id);
        let folded = b.folded;
        let show_code = matches!(b.kind, BlockKind::Code { show_code: true, .. });
        let mermaid = !folded && lang == crate::mermaid::LANG;
        // A Mermaid block shows its diagram, under the code while the caret is in it.
        let reveal = editing && !self.ed.read_only;
        let diagram = if mermaid && !show_code { self.diagram(b, reveal, 40., 20., cx) } else { None };
        let (diagram, code_too) = diagram.map_or((None, false), |(d, c)| (Some(d), c));
        // Handle hovered / its menu open (`.hovered`): light blue ring
        // over a clear body so the block tint shows; block-selected: blue
        // border on the gray body.
        let menu_on = matches!(&self.ed.menu, Some(Menu::Block { block, .. }) | Some(Menu::Add { block, .. }) if *block == id);
        let selected = !menu_on && self.selected.contains(&id);
        let header_btn = |id_s: &'static str| {
            div()
                .id((id_s, id.0))
                .relative()
                .h(px(22.))
                .pl(px(2.))
                .pr(px(4.))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(4.))
                .text_size(px(14.))
                .line_height(px(22.))
                .text_color(Theme::text_caption())
                .cursor_control()
                .hover(|s| s.bg(Theme::fill_hover_strong()))
                .active(|s| s.bg(crate::theme::adapt(rgba(0x1f232933).into())))
        };
        // 1px divider centred in the 17px gap after a toolbar item.
        let sep = |right: f32| div().absolute().top(px(3.)).right(px(right)).w(px(1.)).h(px(16.)).bg(Theme::line_divider());
        let lang_btn = if folded {
            // Folded: the language is a plain label.
            div()
                .relative()
                .h(px(22.))
                .px(px(4.))
                .flex()
                .items_center()
                .text_size(px(14.))
                .text_color(Theme::text_caption())
                .child(SharedString::from(lang.to_string()))
                .child(sep(-8.))
                .into_any_element()
        } else {
            header_btn("code-lang")
                .px(px(0.))
                .gap(px(0.))
                .text_color(Theme::text())
                .child(div().px(px(4.)).child(SharedString::from(lang.to_string())))
                .child(icon("caret-down", 14., Theme::icon()))
                .child(sep(-8.))
                .child({
                    let m = self.ed.lang_btns.clone();
                    canvas(move |b, _, _| { m.borrow_mut().insert(id, b); }, |_, _, _, _| {}).absolute().inset_0()
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |e, _, window, cx| {
                        cx.stop_propagation();
                        e.open_lang_menu(id, window, cx);
                    }),
                )
                .into_any_element()
        };
        let caption = self.ed.caption_field(id).map(|f| {
            div()
                .id(("code-caption", id.0))
                .flex_1()
                .min_w(px(50.))
                .ml(px(28.))
                .mr(px(16.))
                .h(px(30.))
                .flex()
                .child(f)
                // The field takes the click; keep the page from moving the caret.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|e, _, _, cx| {
                        cx.stop_propagation();
                        e.core.clear_block_sel();
                        e.menu = None;
                        cx.notify();
                    }),
                )
        });
        let fold_btn = div()
            .id(("code-fold", id.0))
            .absolute()
            .left(px(3.))
            .top(px(7.))
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_control()
            .when(!folded, |d| d.opacity(0.).group_hover(g.clone(), |s| s.opacity(1.)))
            .child(
                div()
                    .size(px(16.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(Theme::fill_hover()))
                    .child(icon(if folded { "code-fold-right" } else { "code-fold-down" }, 12., Theme::icon())),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    // Saved with the document; a caret in the hidden code leaves for the
                    // block (it opens again if the caret comes back).
                    e.core.set_code_folded(id, !folded);
                    e.keep_read_only_fold();
                    e.changed_preserving_viewport(window, cx);
                }),
            );
        let border = if menu_on {
            Theme::code_hover_ring()
        } else if selected {
            Theme::primary_500()
        } else {
            st.color("pre.border").unwrap_or_else(Theme::line_border)
        };
        div()
            .relative()
            .group(g.clone())
            .rounded(px(st.num("pre.radius")))
            .border_1()
            .border_color(border)
            .when(!menu_on, |d| d.bg(st.color("pre.bg").unwrap_or_else(Theme::bg_overlay)))
            .when(menu_on, |d| {
                d.child(outer_ring(Theme::code_hover_ring()))
            })
            // Pointer over the block: the 1px primary outline of the resizable box.
            // (A group can't group-hover itself; its own hover is the same thing.)
            .when(!folded && !menu_on && !selected, |d| d.hover(|s| s.border_color(Theme::primary_500())))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(32.))
                    .pt(px(8.))
                    .pr(px(8.))
                    .flex()
                    .items_center()
                    .font_family(theme::DOC_UI_FONT)
                    .children(caption)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(17.))
                            .when(!editing && !lang_open, |d| d.opacity(0.).group_hover(g.clone(), |s| s.opacity(1.)))
                            .child(lang_btn)
                            .when(!folded, |d| {
                                d.child(
                                    header_btn("code-wrap")
                                        .child(icon("wrap-text", 16., Theme::icon()))
                                        .child(if wrap { crate::l10n::text("取消换行") } else { crate::l10n::text("自动换行") })
                                        .child(sep(-9.))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |e, _, window, cx| {
                                                cx.stop_propagation();
                                                e.core.checkpoint(core::EditKind::Other);
                                                if let Some(b) = e.core.block_mut(id)
                                                    && let BlockKind::Code { wrap, .. } = &mut b.kind
                                                {
                                                    *wrap = !*wrap;
                                                }
                                                e.changed_preserving_viewport(window, cx);
                                            }),
                                        ),
                                )
                            })
                            .when(mermaid, |d| {
                                d.child(
                                    header_btn("code-view")
                                        .child(icon(if show_code { "view-preview" } else { "code" }, 16., Theme::icon()))
                                        .child(if show_code { crate::l10n::tr("显示图表", "Show diagram") } else { crate::l10n::tr("隐藏图表", "Hide diagram") })
                                        .child(sep(-9.))
                                        .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, window, cx| {
                                            cx.stop_propagation();
                                            e.toggle_diagram(id, window, cx);
                                        })),
                                )
                            })
                            .child(
                                header_btn("code-copy")
                                    .child(icon("copy", 16., Theme::icon()))
                                    .child(crate::l10n::tr("复制", "Copy"))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |_, _, _, cx| {
                                            cx.stop_propagation();
                                            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                                        }),
                                    ),
                            ),
                    ),
            )
            .child(fold_btn)
            .when(folded, |d| d.child(div().h(px(38.))))
            .when(!folded && (diagram.is_none() || reveal || code_too), |d| {
                d.child(
                    div()
                        .pt(px(40.))
                        .pb(px(26.))
                        .pr(px(20.))
                        .flex()
                        // Without line numbers the text keeps the right edge's 20px inset; turned
                        // off on this block, it lines up with the caption (ml 28) instead.
                        .when(!(st.flag("pre.numbers") && code_lines(b)), |d| d.pl(px(if code_lines(b) { 20. } else { 28. })))
                        .when(st.flag("pre.numbers") && code_lines(b), |d| d.child(
                            // Number box spans x 0..36 of the outer block, text starts at 60.
                            div()
                                .flex_none()
                                .w(px(35.))
                                .mr(px(24.))
                                .flex()
                                .flex_col()
                                .items_end()
                                .font_family(theme::mono_font())
                                .text_size(px(14.))
                                .line_height(px(line))
                                .text_color(st.color("pre.number-color").unwrap_or_else(Theme::text_caption))
                                .children(
                                    rows_per_line
                                        .iter()
                                        .enumerate()
                                        .map(|(i, n)| div().h(px(line * *n as f32)).child(format!("{}", i + 1))),
                                ),
                        ))
                        .child(self.code_column(id, wrap, el, 14.)),
                )
            })
            .children(diagram)
            .into_any_element()
    }
}

impl R<'_> {
fn children_of_feishu(&self, b: &Block, env: Env, cx: &mut Context<Editor>) -> Div {
        let rtl = block_rtl(b);
        if b.children.is_empty() || b.folded || self.flat == Some(b.id) {
            if b.children.is_empty() && !self.ghost && self.ed.drag_slot_at(Flow::In(b.id)) == Some(0) {
                let indent = theme::style().num("list.indent");
                return div().when(!rtl, |d| d.pl(px(indent))).when(rtl, |d| d.pr(px(indent))).child(self.ed.slot_el());
            }
            return div();
        }
        let indent = theme::style().num("list.indent");
        div().when(!rtl, |d| d.pl(px(indent))).when(rtl, |d| d.pr(px(indent))).mt(px(if holds(b).is_some() { 0. } else { theme::block_gap() })).child(self.blocks(&b.children, Env { depth: env.depth + 1, width: env.width - indent, ..env }, cx))
    }
}

/// Whether a block's decorations (quote bar, callout icon, heading number,
/// fold chevron, child indentation) belong on the right edge.
fn block_rtl(b: &Block) -> bool {
    match &b.kind {
        BlockKind::Quote | BlockKind::Callout { .. } => b.children.first().is_some_and(block_rtl),
        _ => b.align == Align::Left && crate::bidi::rtl_line(b.text.text.split('\n').next().unwrap_or("")),
    }
}

fn block_placeholder(kind: &BlockKind, empty: bool, cell: bool, read_only: bool, show_text_hint: bool) -> Option<SharedString> {
    match *kind {
        // Table cells never show the hint (only the caret does); read-only views cannot insert.
        BlockKind::Text if !cell && !read_only && show_text_hint => {
            Some(crate::l10n::text(TEXT_PLACEHOLDER).into())
        }
        // Empty headings always show "H1"…"H9", focused or not.
        BlockKind::Heading { level, .. } if empty => Some(format!("H{level}").into()),
        _ => None,
    }
}

/// The block an item's path leads to (each step a child of the last).
fn row_block<'a>(blocks: &'a [Block], path: &[usize]) -> Option<&'a Block> {
    let (first, rest) = path.split_first()?;
    rest.iter().try_fold(blocks.get(*first)?, |b, i| b.children.get(*i))
}

#[cfg(test)]
mod rtl_tests {
    use super::{block_placeholder, block_rtl, TEXT_PLACEHOLDER};
    use crate::model::{Align, Block, BlockKind, RichText};

    #[test]
    fn text_placeholder_hidden_when_read_only() {
        assert_eq!(block_placeholder(&BlockKind::Text, true, false, false, true).as_deref(), Some(crate::l10n::text(TEXT_PLACEHOLDER)));
        assert_eq!(block_placeholder(&BlockKind::Text, true, false, true, true), None);
        assert_eq!(block_placeholder(&BlockKind::Text, true, true, false, true), None);
        assert_eq!(block_placeholder(&BlockKind::Text, true, false, false, false), None);
        assert_eq!(block_placeholder(&BlockKind::Heading { level: 2, seq_auto: false }, true, false, true, true).as_deref(), Some("H2"));
    }

    #[test]
    fn block_rtl_detects_rtl_text_and_containers() {
        let ar = Block::new(BlockKind::Text, RichText::plain("مرحبا بالعالم"));
        let en = Block::new(BlockKind::Text, RichText::plain("Hello world"));
        assert!(block_rtl(&ar));
        assert!(!block_rtl(&en));
        let mut centered = ar.clone();
        centered.align = Align::Center;
        assert!(!block_rtl(&centered));
        let mut quote = Block::new(BlockKind::Quote, RichText::default());
        quote.children.push(ar.clone());
        assert!(block_rtl(&quote));
        let mut callout = Block::new(BlockKind::Callout { emoji: "💡".into(), bg: None, border: None, text_color: None, md: None }, RichText::default());
        callout.children.push(en);
        assert!(!block_rtl(&callout));
    }
}

#[cfg(test)]
mod splice_tests {
    use super::{Item, TOP, rows, splice_rows};
    use crate::model::*;
    use fdl_core::editor::core::{Core, Pos, Selection};

    fn listed(c: &Core, orders: &rustc_hash::FxHashMap<BlockId, String>) -> (Vec<Item>, Vec<u64>) {
        let (mut items, mut keys) = (vec![Item::Header], vec![1]);
        rows(&c.doc.blocks, orders, &mut vec![], 0., 7, &mut items, &mut keys);
        items.push(Item::Below);
        keys.push(2);
        (items, keys)
    }

    fn same(a: &[Item], b: &[Item]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| match (a, b) {
            (Item::Block { path: p, gap: g }, Item::Block { path: q, gap: h }) => p == q && g == h,
            (Item::Header, Item::Header) | (Item::Below, Item::Below) => true,
            _ => false,
        })
    }

    #[test]
    fn rows_spliced_after_an_edit_are_the_rows_listed_again() {
        let _ = TOP;
        let one = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/crates/core/tests/fixtures/all-blocks.xml")).unwrap();
        let body = one.split_once("</title>").map_or(one.as_str(), |(_, b)| b);
        let page = format!("<title>t</title>{body}<h2 folded=\"true\">折叠</h2><p>藏</p><ul><li>一<ul><li>二</li></ul></li></ul><h2>再</h2>{body}");
        let mut spliced = 0;
        for seed in 0..std::env::var("FDL_FUZZ_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(40u64) {
            let mut c = Core::new(fdl_core::docxml::parse(&page).unwrap());
            let mut rng = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: usize| { rng ^= rng << 13; rng ^= rng >> 7; rng ^= rng << 17; (rng % n.max(1) as u64) as usize };
            let orders = fdl_core::editor::core::heading_orders(&c.doc.blocks).into_iter().collect::<rustc_hash::FxHashMap<_, _>>();
            let (mut items, mut base) = listed(&c, &orders);
            let mut tops: Vec<BlockId> = c.doc.blocks.iter().map(|b| b.id).collect();
            for step in 0..60 {
                let g = c.generation;
                let us: Vec<BlockId> = c.units().iter().filter(|u| u.text && u.id != fdl_core::editor::core::TITLE).map(|u| u.id).collect();
                let at = |i: usize, c: &Core| {
                    let t = c.text_of(us[i]).map(|t| t.text.clone()).unwrap_or_default();
                    let mut o = t.len() / 2;
                    while !t.is_char_boundary(o) { o -= 1 }
                    Pos::new(us[i], o)
                };
                let (a, b) = (next(us.len()), next(us.len()));
                c.sel = Selection { anchor: at(a, &c), head: at(a, &c) };
                match next(11) {
                    9 => c.toggle_fold(us[a]),
                    10 => { c.sel = Selection { anchor: at(a, &c), head: at(b, &c) }; c.delete_selection() }
                    0 => c.enter(),
                    1 => c.paste_markdown("一\n\n- 二\n- 三\n\n四"),
                    2 => { c.sel = Selection { anchor: at(a, &c), head: at(b, &c) }; c.backspace() }
                    3 => c.move_block(us[a], us[b], next(2) == 0),
                    4 => c.indent(),
                    5 => c.outdent(),
                    6 => { c.undo(); }
                    7 => { c.redo(); }
                    _ => c.insert_text("x"),
                }
                c.fix_selection();
                let orders = fdl_core::editor::core::heading_orders(&c.doc.blocks).into_iter().collect::<rustc_hash::FxHashMap<_, _>>();
                let want = listed(&c, &orders);
                if let Some(ch) = c.changes_since(g).filter(|ch| ch.shape && !ch.headings)
                    && splice_rows(&c, &mut items, &mut base, &mut tops, &ch, &orders, 7, 1, 2).is_some()
                {
                    spliced += 1;
                    assert!(same(&items, &want.0) && base == want.1, "seed {seed}, step {step}: the rows spliced after {ch:?} aren't the rows");
                    assert_eq!(tops, c.doc.blocks.iter().map(|b| b.id).collect::<Vec<_>>(), "seed {seed}, step {step}: tops");
                }
                (items, base) = want;
                tops = c.doc.blocks.iter().map(|b| b.id).collect();
            }
        }
        assert!(spliced > 200, "only {spliced} edits spliced");
    }
}

#[cfg(test)]
mod resize_tests {
    use crate::editor::view::Editor;
    use crate::model::*;
    use gpui::{px, size, AppContext, TestAppContext};

    /// While the window is resized a point at a time, a paragraph in a page narrower than the pane
    /// keeps the page's width in every frame drawn, the first one after each step included: its rows
    /// break where they did, so none of them flickers (user report, 2026-12-21: a paragraph's second
    /// line flickered while the window was dragged wider or narrower; the column took its margins from
    /// the pane as last drawn, a frame late, and was the step narrower or wider in every frame a step drew first).
    #[gpui::test]
    fn a_page_keeps_its_width_in_every_frame_while_the_window_is_resized(cx: &mut TestAppContext) {
        let p = Block::new(BlockKind::Text, RichText::plain("你也可以把值设置为 space-between，把元素排列好之后的剩余空间拿出来，平均分配到元素之间，所以元素之间间隔相等。"));
        let id = p.id;
        let doc = Document { title: RichText::plain("flex"), blocks: vec![p], ..Default::default() };
        let (editor, mut vcx) = crate::design::kit::test_window(cx, move |window, cx| cx.new(|cx| Editor::new(doc, 0, None, window, cx)));
        vcx.simulate_resize(size(px(1300.), px(900.)));
        vcx.run_until_parked();
        let drawn = |vcx: &mut gpui::VisualTestContext| vcx.update(|_, cx| { let e = editor.read(cx); (e.cache.borrow().get(&id).map(|l| (f32::from(l.bounds.size.width), f32::from(l.bounds.left()))), e.content_width()) });
        let (p, page) = drawn(&mut vcx);
        assert_eq!(p.map(|p| p.0), Some(page), "the paragraph is the page's width");
        assert!(page < 1000., "a page narrower than the pane: {page}");
        for step in (1..=40).map(|i| if i <= 20 { 1300. - i as f32 } else { 1280. + (i - 20) as f32 * 1.5 }) {
            vcx.simulate_resize(size(px(step), px(900.)));
            vcx.update(|window, cx| { window.refresh(); let a = window.draw(cx); a.clear(cx); });
            assert_eq!(drawn(&mut vcx).0.map(|p| p.0), Some(page), "the first frame at a window {step} wide");
            vcx.run_until_parked();
            vcx.update(|window, cx| { window.refresh(); let a = window.draw(cx); a.clear(cx); });
            let left = drawn(&mut vcx).0.map_or(0., |p| p.1);
            assert!((left - (step - page) / 2.).abs() <= 0.5, "centred in a window {step} wide: {left}");
        }
    }
}
