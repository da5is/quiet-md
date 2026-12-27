//! Image blocks: sizing, the corner resize handles, the crop tool, the image
//! toolbar, the lightbox viewer, dropped / pasted files, remote sources
//! (downloaded to a local cache) and the error toasts (image-spec,
//! crop-spec).

use fdl_core::vfs::PathExt as _;
use super::core::{DropPlace, EditKind, Pos, Selection, TITLE};
use super::overlays::{Probe, at};
use super::render::{Env, R};
use super::view::{Editor, EditorEvent};
use crate::store::image_path;
use crate::model::*;
use crate::store::Store;
use crate::editor_theme::{self as theme, Theme, craft};
use crate::editor_ui::{ROW_RADIUS, TipExt, ToastKind, icon};
use crate::design::toolbar::{TOOLBAR_H, toolbar_layout, w as tw};
use crate::design::{Button, ButtonGroupSeparator, ButtonSize, Toggle, Toolbar};
use gpui::{prelude::FluentBuilder, *};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;
use crate::design::Pointer;
pub(crate) use crate::pictures::*;

/// Smallest image width and crop box side (`ZM`).
pub(super) const MIN: f32 = 32.;
/// Size of an image whose pixels can't be measured.
const FALLBACK: (f32, f32) = (480., 270.);

/// The extensions 插入图片's picker offers: `FORMATS` and SVG.
pub(super) const PICKABLE: [&str; 7] = ["jpeg", "jpg", "png", "gif", "webp", "bmp", "svg"];

/// A file a picture block can be made of, by its extension.
fn is_image_name(p: &Path) -> bool {
    p.extension().and_then(|s| s.to_str()).is_some_and(|e| takes(&e.to_ascii_lowercase()))
}

/// Text that is one SVG document and nothing else (ChatGPT's 复制 on an SVG code block).
pub(super) fn is_svg_text(t: &str) -> bool {
    let t = t.trim();
    let body = t.strip_prefix("<?xml").and_then(|r| r.split_once("?>")).map_or(t, |(_, r)| r.trim_start());
    body.starts_with("<svg") && t.ends_with("</svg>") && svg_size(t.as_bytes()).is_some()
}

const FULL: [f32; 4] = [0., 0., 1., 1.];
const FADE: f32 = 0.2;
/// Media in the page stays crisp: image corners round at 5 (an image
/// shown cropped keeps square corners — GPUI can only round a whole image).
const RADIUS: f32 = 5.;

/// `f32::clamp` without the panic when `lo > hi`.
fn clampf(v: f32, lo: f32, hi: f32) -> f32 {
    v.max(lo).min(hi)
}

/// `cubic-bezier(.34,.69,.1,1)`, roughly.
fn ease_out(k: f32) -> f32 {
    1. - (1. - k).powi(3)
}

actions!(image_viewer, [LbClose, LbPrev, LbNext, LbZoomIn, LbZoomOut, LbToggle, LbFit, LbRotate]);

/// The lightbox keys (viewer ~1195, ~4505).
pub fn bind_keys(cx: &mut App) {
    let c = Some("Lightbox");
    cx.bind_keys([
        KeyBinding::new("escape", LbClose, c),
        KeyBinding::new("left", LbPrev, c),
        KeyBinding::new("right", LbNext, c),
        KeyBinding::new("up", LbZoomIn, c),
        KeyBinding::new("cmd-=", LbZoomIn, c),
        KeyBinding::new("cmd-+", LbZoomIn, c),
        KeyBinding::new("down", LbZoomOut, c),
        KeyBinding::new("cmd--", LbZoomOut, c),
        KeyBinding::new("cmd-0", LbToggle, c),
        KeyBinding::new("cmd-1", LbToggle, c),
        KeyBinding::new("space", LbFit, c),
        KeyBinding::new("r", LbRotate, c),
    ]);
}

#[derive(Clone, Copy, PartialEq)]
enum Remote {
    Queued,
    Pending,
    Failed,
}

/// Where an image's pixels come from this frame.
enum Src {
    Local(PathBuf),
    /// A local path that doesn't exist (`文件不存在`).
    Missing,
    /// A remote image still downloading.
    Pending,
    /// A remote image that couldn't be fetched, or a cloud token.
    Failed,
    /// A remote image not fetched: 设置 turned downloads off.
    Blocked,
}

struct Resize {
    id: BlockId,
    from_x: Pixels,
    start_w: f32,
    /// −1 for the left handles.
    dir: f32,
    /// A centred image grows on both sides.
    mul: f32,
    max: f32,
    aspect: f32,
    changed: bool,
    cursor: CursorStyle,
}

struct CropDrag {
    /// The edge dragged on each axis (−1 left/top, 1 right/bottom, 0 none).
    hx: i8,
    hy: i8,
    moving: bool,
    from: Point<Pixels>,
    /// x, y, w, h in displayed px at the start.
    start: [f32; 4],
    /// Displayed size of the whole image.
    size: (f32, f32),
    cursor: CursorStyle,
}

struct CropEdit {
    id: BlockId,
    /// Live box: left, top, right, bottom fractions of the whole image.
    rect: [f32; 4],
    drag: Option<CropDrag>,
}

struct Lightbox {
    ids: Vec<BlockId>,
    ix: usize,
    scale: f32,
    tx: f32,
    ty: f32,
    vp: (f32, f32),
    need_fit: bool,
    /// Quarter turns counter-clockwise.
    rot: u8,
    /// The last toggle went to 原始尺寸.
    orig: bool,
    opened: Instant,
    closing: Option<Instant>,
    chrome: bool,
    chrome_t: Instant,
    last_move: Instant,
    press: Option<(Point<Pixels>, f32, f32)>,
    moved: bool,
    /// The decoded, rotated (and cropped) pixels for (rot, image).
    rotated: Option<(u8, BlockId, Option<Arc<RenderImage>>)>,
    /// The photos' own small copies (`camera_thumb`), looked for once each, when one is shown
    /// before it has decoded.
    thumbs: RefCell<HashMap<PathBuf, Option<Arc<RenderImage>>>>,
    /// Touch: the scale that fits the screen (a pinch does not go below it).
    fit: f32,
    /// Touch: how far a finger has dragged a picture that fits the screen, sideways
    /// (to the next one) or down (to put the viewer away), and which of the two.
    pull: (f32, f32),
    pull_side: bool,
    /// The note had the keyboard's focus when the viewer opened, and takes it back.
    refocus: bool,
    /// A Mermaid block's diagram shown instead of the images (`ids` is that block
    /// alone): no turning, no other pictures, 下载 saves the SVG.
    diagram: Option<crate::mermaid::Diagram>,
    diagram_full: Option<(Arc<RenderImage>, Subscription)>,
}

/// `blocks` with each picture from the web named by its copy downloaded into `remote_dir`, where it is
/// there (#849): its address alone left other apps an HTML picture to fetch, which WPS never showed.
pub(crate) fn with_local_copies(blocks: &[Block], remote_dir: &Path) -> Vec<Block> {
    fn walk(dir: &Path, b: &mut Block) {
        if let BlockKind::Image { src, .. } = &mut b.kind
            && (src.starts_with("http://") || src.starts_with("https://"))
            && let p = dir.join(remote_name(src)) && p.fs_is_file() { *src = p.to_string_lossy().into_owned(); }
        for c in &mut b.children { walk(dir, c) }
    }
    let mut out = blocks.to_vec();
    for b in &mut out { walk(remote_dir, b) }
    out
}

pub struct ImageUi {
    dims: RefCell<HashMap<PathBuf, Option<(f32, f32)>>>,
    /// Box of every image drawn this frame (window coordinates).
    pub(super) boxes: Rc<RefCell<HashMap<BlockId, Bounds<Pixels>>>>,
    /// Width of the column each image was last laid out in.
    containers: RefCell<HashMap<BlockId, f32>>,
    /// The viewer closed without giving the note its keys back (`quiet_blur`).
    quiet: Cell<bool>,
    pub(super) hover: Option<BlockId>,
    /// The image whose description is being typed.
    pub(super) caption_focus: Option<BlockId>,
    resize: Option<Resize>,
    crop: Option<CropEdit>,
    lightbox: Option<Lightbox>,
    /// The selected picture pressed: its viewer opens on release unless the press drags it.
    press_open: Option<BlockId>,
    lb_focus: FocusHandle,
    chrome_task: Option<Task<()>>,
    /// The window its toasts go to (`design::toast`).
    window: AnyWindowHandle,
    remote: RefCell<HashMap<String, Remote>>,
    remote_dir: PathBuf,
    /// Bumped when remote images arrive or are retried (every row re-measures).
    pub(super) generation: u64,
    retried: HashMap<String, Instant>,
    /// Where dragged-in files would land, and the drop line.
    /// Where dragged files would land, its line, and the side of a picture they'd go beside.
    pub(super) html_drop: Option<BlockId>,
    pub(super) file_drop: Option<(BlockId, DropPlace, Bounds<Pixels>, Option<bool>)>,
    /// Files are over what is under the page, here, and the section or day there that shows where they would go.
    pub(super) file_under: Option<(Point<Pixels>, Option<Entity<Editor>>)>,
}

impl ImageUi {
    pub fn new(window: AnyWindowHandle, cx: &mut App) -> Self {
        ImageUi {
            dims: RefCell::default(),
            boxes: Rc::default(),
            containers: RefCell::default(),
            quiet: Cell::new(false),
            hover: None,
            caption_focus: None,
            resize: None,
            crop: None,
            lightbox: None,
            press_open: None,
            lb_focus: cx.focus_handle(),
            chrome_task: None,
            window,
            remote: RefCell::default(),
            remote_dir: Store::assets_dir().join("remote"),
            generation: 0,
            retried: HashMap::new(),
            html_drop: None,
            file_drop: None,
            file_under: None,
        }
    }

    fn remote_path(&self, url: &str) -> PathBuf {
        self.remote_dir.join(remote_name(url))
    }

    /// `blocks` for the clipboard, a picture from the web as the copy of it already downloaded (#849).
    pub(super) fn with_local_copies(&self, blocks: &[Block]) -> Vec<Block> { with_local_copies(blocks, &self.remote_dir) }

    fn resolve(&self, src: &str) -> Src {
        if src.starts_with("http://") || src.starts_with("https://") {
            if self.remote.borrow().get(src) == Some(&Remote::Failed) {
                return Src::Failed;
            }
            let p = self.remote_path(src);
            if self.dims.borrow().contains_key(&p) || p.fs_exists() {
                return Src::Local(p);
            }
            // 设置 › 网络与隐私: with downloads off, only an image the user
            // retried is fetched.
            if !crate::prefs::prefs().remote_images && !self.retried.contains_key(src) {
                return Src::Blocked;
            }
            self.remote.borrow_mut().entry(src.to_string()).or_insert(Remote::Queued);
            return Src::Pending;
        }
        match image_path(src) {
            Some(p) if self.dims.borrow().contains_key(&p) || p.fs_exists() => Src::Local(p),
            // The web demo fetches pictures on first use.
            Some(p) if fdl_core::vfs::pending(&p) => Src::Pending,
            Some(_) => Src::Missing,
            // On a server the note names (Windows): asked only once the person says so (`retry_image`).
            None if fdl_core::paths::blocked_share(src) => Src::Blocked,
            None => Src::Failed,
        }
    }

    /// Pixel size from the file header (cached).
    pub(super) fn dims(&self, p: &Path) -> Option<(f32, f32)> {
        if let Some(d) = self.dims.borrow().get(p) {
            return *d;
        }
        // The web client's pictures come on first use (a cover asks only this): not known yet, not
        // remembered as missing; the window draws again when it comes.
        if !p.fs_exists() && fdl_core::vfs::pending(p) { return None }
        let d = shown_dims(p).map(|(w, h)| (w as f32, h as f32));
        self.dims.borrow_mut().insert(p.to_path_buf(), d);
        d
    }

    fn local(&self, src: &str) -> Option<PathBuf> {
        match self.resolve(src) {
            Src::Local(p) => Some(p),
            _ => None,
        }
    }

    /// The file a local image is (or, missing, where it was looked for) and
    /// whether it is there, read from the source each time (#544); not for a
    /// web image, whose copy in the cache isn't the user's file.
    fn on_disk(&self, src: &str) -> Option<(PathBuf, bool)> {
        if src.starts_with("http://") || src.starts_with("https://") { return None }
        match self.resolve(src) {
            Src::Local(p) => Some((p, true)),
            Src::Missing => image_path(src).map(|p| (p, false)),
            _ => None,
        }
    }
}


/// `s` with its middle cut to "…" so `keep` characters remain, half from
/// either end (the folder it starts in and the file name both stay).
fn cut_middle(s: &str, keep: usize) -> String {
    let n = s.chars().count();
    if n <= keep { return s.to_string() }
    let tail = keep / 2;
    let head = keep - tail;
    let mut out: String = s.chars().take(head).collect();
    out.push('…');
    out.extend(s.chars().skip(n - tail));
    out
}

/// The nearest folder of `p` that is there: what 在访达中显示 opens for an
/// image that is missing.
fn nearest_dir(p: &Path) -> Option<PathBuf> {
    p.ancestors().skip(1).find(|d| !d.as_os_str().is_empty() && d.fs_is_dir()).map(Path::to_path_buf)
}

/// Laid-out size of an image.
#[derive(Clone, Copy)]
pub(super) struct Geo {
    /// The visible (cropped) part as shown.
    pub w: f32,
    pub h: f32,
    /// The whole image at the same zoom.
    pub fw: f32,
    pub fh: f32,
    pub crop: [f32; 4],
}

/// A crop that is in range, ordered and not the whole image.
fn valid_crop(c: Option<[f32; 4]>) -> Option<[f32; 4]> {
    c.filter(|c| c.iter().all(|v| (0. ..=1.).contains(v)) && c[0] < c[2] && c[1] < c[3] && *c != FULL)
}

/// `width`/`height` are the shown size of the visible part; without them the image shows at its
/// pixel size. How wide it shows is `fdl_core::picture`'s rule (a row's column, a share of the
/// column, the width set or its own), capped to the column (min 32 wide).
fn geometry(width: Option<f32>, height: Option<f32>, crop: Option<[f32; 4]>, share: Option<f32>, in_row: bool, natural: Option<(f32, f32)>, container: f32) -> Geo {
    let c = valid_crop(crop).unwrap_or(FULL);
    let (frw, frh) = (c[2] - c[0], c[3] - c[1]);
    let (w, h) = match (width, height, natural) {
        (Some(w), Some(h), _) if w > 0. && h > 0. => (w, h),
        (Some(w), _, Some((nw, nh))) if w > 0. && nw > 0. => (w, w * (nh * frh) / (nw * frw)),
        (_, _, Some((nw, nh))) if nw > 0. && nh > 0. => (nw * frw, nh * frh),
        _ => FALLBACK,
    };
    // A share short of the whole column ends where 分栏's columns do (#737), not a gap's width past them.
    let share = share.map(|s| if !in_row && s > 0. && s < 1. && container > 0. { (super::grid::column_span(s, container) / container).max(s * 0.5) } else { s });
    let dw = fdl_core::picture::shown_width(Some(w), share, None, container, in_row).unwrap_or(w);
    let dh = h * dw / w;
    Geo { w: dw, h: dh, fw: dw / frw, fh: dh / frh, crop: c }
}

/// The viewer's first zoom of a `w`×`h` picture in a `vw`×`vh` window (viewer `_` ~3809): a tall
/// strip at a column's width from its top, anything else whole, small ones enlarged up to a cap.
fn fit_scale(w: f32, h: f32, vw: f32, vh: f32) -> f32 {
    if h / w > 2.4 && h >= vh && w > 400. { return (520f32).min(0.95 * vw) / w }
    let cap: f32 = if w < 400. || h < 400. { 2.55 } else if w < 800. || h < 800. { 2. } else { 1. };
    cap.min(0.95 * vw / w).min(0.9 * vh / h)
}

/// The whole image while cropping: same zoom, capped to the column.
fn crop_display(g: &Geo, container: f32) -> (f32, f32) {
    let s = (container.max(MIN) / g.fw).min(1.);
    (g.fw * s, g.fh * s)
}

pub(super) fn spinning(id: &'static str, size: f32, color: Hsla, period: f32) -> AnyElement {
    svg()
        .path("editor-icons/spinner.svg")
        .size(px(size))
        .flex_none()
        .text_color(color)
        .with_animation(id, Animation::new(Duration::from_secs_f32(period)).repeat(), |s, t| {
            s.with_transformation(Transformation::rotate(percentage(t)))
        })
        .into_any_element()
}

/// `.loading`: the 50px grey spinner in the image's box.
fn loading_el() -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(spinning("img-loading", 50., theme::c(craft::N400), 2.))
        .into_any_element()
}

/// The error box: its content depends on the box size. A quiet fill in a
/// hairline, crisp corners, 13pt secondary text and a link-coloured 点击重试.
/// `missing`: the file a missing image was looked for at, shown under 文件不存在
/// when there is room (#544).
fn error_el(w: f32, h: f32, missing: Option<&Path>, blocked: bool, border: Hsla, retry: Option<Rc<dyn Fn(&mut App)>>) -> AnyElement {
    let text = |s: &'static str| div().text_size(px(13.)).line_height(px(24.)).my(px(4.)).child(s);
    let link = |s: &'static str| {
        let r = retry.clone();
        div()
            .id("img-retry")
            .text_color(Theme::link())
            .cursor_control()
            .child(s)
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                if let Some(r) = &r {
                    r(cx);
                }
            })
    };
    // 12pt UI text runs about 7pt a character; the box keeps 15 either side
    let path = missing.filter(|_| w > 120. && h > 96.).map(|p| {
        div().text_size(px(12.)).line_height(px(16.)).whitespace_nowrap().child(cut_middle(&crate::platform::shown_path(p), ((w - 30.) / 7.) as usize))
    });
    let body = if missing.is_some() {
        (w > 58. && h > 58.).then(|| text(crate::l10n::text("文件不存在")).into_any_element())
    } else if blocked && w > 220. && h > 58. {
        Some(text("").flex().child(crate::l10n::tr("未自动下载网络图片，", "Web image not downloaded. ")).child(link(crate::l10n::tr("点击加载", "Load"))).into_any_element())
    } else if w > 162. && h > 58. {
        Some(text("").flex().child(crate::l10n::text("加载失败，")).child(link(crate::l10n::text("点击重试"))).into_any_element())
    } else if w > 58. && h > 58. {
        Some(text("").child(link(crate::l10n::text("点击重试"))).into_any_element())
    } else {
        None
    };
    div()
        .absolute()
        .inset_0()
        .rounded(px(RADIUS))
        .border_1()
        .border_color(border)
        .bg(Theme::bg_overlay())
        .px(px(15.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .text_color(Theme::text_caption())
        .font_family(theme::DOC_UI_FONT)
        .when(w > 120. && h > 162., |d| d.child(icon("image-broken", 56., Theme::icon()).mb(px(8.))))
        .children(body)
        .children(path)
        .into_any_element()
}

impl R<'_> {
    pub(super) fn image(&self, b: &Block, env: Env, cx: &mut Context<Editor>) -> AnyElement {
        let BlockKind::Image { src, width, height, caption, crop, share, .. } = &b.kind else { return div().into_any_element() };
        let ed = self.ed;
        let ui = &ed.img;
        let id = b.id;
        let container = if env.width > 0. { env.width } else { ed.content_width() };
        if !self.ghost {
            ui.containers.borrow_mut().insert(id, container);
        }
        let source = ui.resolve(src);
        let natural = match &source {
            Src::Local(p) => ui.dims(p),
            // the web client's picture not here yet, at the size it will have (`vfs::lazy_size`)
            Src::Pending => image_path(src).and_then(|p| fdl_core::vfs::lazy_size(&p)),
            _ => None,
        };
        let g = geometry(*width, *height, *crop, *share, env.row, natural, container);
        let cropping = !self.ghost && ui.crop.as_ref().is_some_and(|c| c.id == id);
        let (bw, bh) = if cropping { crop_display(&g, container) } else { (g.w, g.h) };
        let active = !self.ghost && ed.image_active(id, self.focused);
        let hovered = !self.ghost && ui.hover == Some(id);
        let show_caption = caption.as_ref().is_some_and(|c| !c.is_empty() || (active && !ed.read_only));
        let ok = matches!(source, Src::Local(_));
        // The accent marks only the selection; the pointer gets a
        // quiet darker hairline.
        let ring = if active {
            Theme::primary()
        } else if hovered {
            theme::ca(craft::N1000, 0.16)
        } else {
            Theme::line_border()
        };
        // Whole images round their corners; a crop (or the crop tool) shows square ones.
        let radius = if cropping || g.crop != FULL { 0. } else { RADIUS };

        let weak = cx.weak_entity();
        let src_s = src.clone();
        let retry: Rc<dyn Fn(&mut App)> = Rc::new(move |cx: &mut App| {
            let _ = weak.update(cx, |e, cx| e.retry_image(&src_s, cx));
        });
        let content = match source {
            Src::Local(p) => {
                let (iw, ih, ix, iy) = if g.crop != FULL && !cropping {
                    (g.fw, g.fh, -g.crop[0] * g.fw, -g.crop[1] * g.fh)
                } else {
                    (bw, bh, 0., 0.)
                };
                let r = retry.clone();
                div()
                    .absolute()
                    .inset_0()
                    .overflow_hidden()
                    .child(
                        picture(&p, iw.max(ih))
                            .absolute()
                            .left(px(ix))
                            .top(px(iy))
                            .w(px(iw))
                            .h(px(ih))
                            .rounded(px(radius))
                            .object_fit(ObjectFit::Fill)
                            .with_loading(loading_el)
                            .with_fallback(move || error_el(bw, bh, None, false, ring, Some(r.clone())))
                            .id(("img", id.0)),
                    )
                    .into_any_element()
            }
            Src::Pending => loading_el(),
            Src::Missing => error_el(bw, bh, image_path(src).as_deref(), false, ring, None),
            Src::Failed => error_el(bw, bh, None, false, ring, Some(retry)),
            Src::Blocked => error_el(bw, bh, None, true, ring, Some(retry)),
        };
        // `.img:after`: drawn inside the image — a 2pt accent ring when
        // selected, the quiet hairline under the pointer.
        let outline = (ok && !cropping && (active || hovered)).then(|| {
            let d = div().absolute().inset_0().rounded(px(radius));
            if active { d.border_2().border_color(Theme::primary()) } else { d.border_1().border_color(ring) }
        });
        // Resize handles: white dots with a soft drop, the accent rim once selected. None in a row
        // of pictures: each fills its column, the columns' gaps size them.
        let handles = (ok && !self.ghost && !cropping && !ed.read_only && !env.row && (active || hovered)).then(|| {
            [(true, true), (false, true), (true, false), (false, false)].map(|(left, top)| {
                let cursor = if left == top { CursorStyle::ResizeUpLeftDownRight } else { CursorStyle::ResizeUpRightDownLeft };
                div()
                    .id(("img-handle", id.0 * 4 + left as u64 * 2 + top as u64))
                    .absolute()
                    .size(px(20.))
                    .map(|d| if left { d.left(px(-9.)) } else { d.right(px(-9.)) })
                    .map(|d| if top { d.top(px(-9.)) } else { d.bottom(px(-9.)) })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(cursor)
                    .child(
                        div()
                            .size(px(10.))
                            .rounded_full()
                            .bg(gpui::white())
                            .border_1()
                            .border_color(if active { Theme::primary() } else { theme::ca(craft::N1000, 0.24) })
                            .shadow(vec![BoxShadow { color: Theme::shadow(), offset: point(px(0.), px(1.)), blur_radius: px(2.), spread_radius: px(0.), inset: false }]),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            e.start_resize(id, left, cursor, ev.position.x, window, cx);
                        }),
                    )
            })
        });
        let overlay = cropping.then(|| ui.crop.as_ref().map(|c| self.crop_overlay(c, bw, bh, cx))).flatten();
        let boxes = ui.boxes.clone();
        let recorder = (!self.ghost).then(|| {
            canvas(move |bounds, _, _| { boxes.borrow_mut().insert(id, bounds); }, |_, _, _, _| {})
                .absolute()
                .inset_0()
        });
        let image_box = div()
            .id(("image-box", id.0))
            .relative()
            .flex_none()
            .w(px(bw))
            .h(px(bh))
            .cursor(CursorStyle::Arrow)
            .child(content)
            .children(outline)
            .when_some(handles, |d, hs| d.children(hs))
            .children(overlay)
            .children(recorder)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                    // A click on the selected image opens the viewer (on release, so that a press can
                    // drag it), and so does the second click of a double click (the first selected it;
                    // as in Feishu). Touch: the first tap does, as in Photos (a long press selects the
                    // image, for its toolbar).
                    e.img.press_open = None;
                    let can_open = e.img.lightbox.is_none() && !ev.modifiers.shift && e.img.crop.is_none();
                    let touch = crate::design::touch();
                    let active = e.image_active(id, e.focus.is_focused(window));
                    let draggable = !ev.modifiers.platform && !e.read_only && !touch;
                    if can_open && (touch && ev.click_count == 1 || ev.click_count == 2 && (active || touch)) {
                        cx.stop_propagation();
                        window.prevent_default();
                        e.open_lightbox(id, window, cx);
                    } else if can_open && ev.click_count == 1 && active {
                        cx.stop_propagation();
                        window.prevent_default();
                        e.img.press_open = Some(id);
                        if draggable { e.press_handle(id, ev.position); }
                        cx.notify();
                    } else if ev.click_count == 1 && !ev.modifiers.shift && e.img.crop.is_none() && draggable {
                        // Pressed on the picture itself, it can be dragged as its handle is: beside
                        // another picture for a row, or anywhere in the page. The click still selects it.
                        e.press_handle(id, ev.position);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |e, _: &MouseUpEvent, window, cx| {
                    // Released without dragging it: the viewer.
                    let dragged = e.block_drag.as_ref().is_some_and(|d| d.started);
                    if e.img.press_open.take() == Some(id) && !dragged && e.img.lightbox.is_none() {
                        e.open_lightbox(id, window, cx);
                    }
                }),
            );
        // `.caption-editor-area`: 6px below, as wide as the image; the block
        // keeps 4px below it (`.with-caption`). The caption: 13pt, light,
        // the caption grey, centred.
        let caption_el = show_caption.then(|| {
            let wrap = div().id(("image-caption", id.0)).mt(px(6.)).w_full().flex().font_family(theme::DOC_UI_FONT);
            if self.ghost {
                return wrap
                    .justify_center()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .font_weight(FontWeight::LIGHT)
                    .text_color(Theme::caption())
                    .child(caption.clone().unwrap_or_default())
                    .into_any_element();
            }
            wrap
                .child(ed.caption_view(id, super::caption::CaptionKind::Image, bw, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|e, _, _, cx| {
                        // Keep the image selected while its caption field is
                        // clicked: an empty caption is only drawn while the
                        // image is active, so clearing it would remove the
                        // field before the click can focus it.
                        cx.stop_propagation();
                        e.menu = None;
                        cx.notify();
                    }),
                )
                .into_any_element()
        });
        div()
            .w_full()
            .flex()
            .map(|d| match b.align {
                Align::Left | Align::Justify => d.justify_start(),
                Align::Center => d.justify_center(),
                Align::Right => d.justify_end(),
            })
            .when(show_caption, |d| d.pb(px(4.)))
            .child(div().flex().flex_col().w(px(bw)).child(image_box).children(caption_el))
            .into_any_element()
    }

    /// `.image-cropper`: the dimmed outside, the dashed box, its brackets and
    /// the 8 grab zones (crop-spec §2).
    fn crop_overlay(&self, c: &CropEdit, fw: f32, fh: f32, cx: &mut Context<Editor>) -> AnyElement {
        let id = c.id;
        let [l, t, r, b] = c.rect;
        let (x, y, w, h) = (l * fw, t * fh, (r - l) * fw, (b - t) * fh);
        let mask = |n: u64, x: f32, y: f32, w: f32, h: f32| {
            div()
                .id(("crop-mask", n))
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w.max(0.)))
                .h(px(h.max(0.)))
                .bg(theme::rgbaf(0, 0, 0, 0.3))
                .cursor(CursorStyle::Arrow)
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                })
        };
        // Brackets: 6px bars, dark #2b2f36 inside a 1px white edge, 1px
        // outside the box.
        let k = |d: f32| ((d - 4.) / 2.).min(24.);
        let v = |d: f32| (d - 52.).min(24.);
        let (kw, kh) = (k(w), k(h));
        let mut bars: Vec<(f32, f32, f32, f32)> = vec![
            (-1., -1., kw, 6.),
            (-1., -1., 6., kh),
            (w + 1. - kw, -1., kw, 6.),
            (w + 1. - 6., -1., 6., kh),
            (-1., h + 1. - 6., kw, 6.),
            (-1., h + 1. - kh, 6., kh),
            (w + 1. - kw, h + 1. - 6., kw, 6.),
            (w + 1. - 6., h + 1. - kh, 6., kh),
        ];
        if w > 52. {
            let vw = v(w);
            bars.push(((w - vw) / 2., -1., vw, 6.));
            bars.push(((w - vw) / 2., h + 1. - 6., vw, 6.));
        }
        if h > 52. {
            let vh = v(h);
            bars.push((-1., (h - vh) / 2., 6., vh));
            bars.push((w + 1. - 6., (h - vh) / 2., 6., vh));
        }
        let bar = |(x, y, w, h): (f32, f32, f32, f32), inset: f32, color: Hsla| {
            div().absolute().left(px(x + inset)).top(px(y + inset)).w(px((w - 2. * inset).max(0.))).h(px((h - 2. * inset).max(0.))).bg(color)
        };
        let grab = |n: u64, hx: i8, hy: i8, moving: bool, cursor: CursorStyle| {
            div().id(("crop-grab", id.0 * 16 + n)).absolute().cursor(cursor).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    if moving && ev.click_count == 2 {
                        return e.save_crop(true, window, cx);
                    }
                    e.start_crop_drag(hx, hy, moving, cursor, ev.position, cx);
                }),
            )
        };
        let corner = |hx: i8, hy: i8| if hx == hy { CursorStyle::ResizeUpLeftDownRight } else { CursorStyle::ResizeUpRightDownLeft };
        let mut area = div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .child(div().absolute().inset_0().border_1().border_dashed().border_color(theme::rgbaf(255, 255, 255, 0.8)))
            .child(grab(0, 0, 0, true, CursorStyle::OpenHand).inset_0());
        for bb in &bars {
            area = area.child(bar(*bb, 0., gpui::white()));
        }
        for bb in &bars {
            area = area.child(bar(*bb, 1., theme::c(craft::N800)));
        }
        let s = 24.;
        area = area
            .child(grab(1, -1, -1, false, corner(-1, -1)).left_0().top_0().size(px(s)))
            .child(grab(2, 1, -1, false, corner(1, -1)).right_0().top_0().size(px(s)))
            .child(grab(3, -1, 1, false, corner(-1, 1)).left_0().bottom_0().size(px(s)))
            .child(grab(4, 1, 1, false, corner(1, 1)).right_0().bottom_0().size(px(s)))
            .child(grab(5, -1, 0, false, CursorStyle::ResizeLeftRight).left_0().top(px(h / 2. - 12.)).size(px(s)))
            .child(grab(6, 1, 0, false, CursorStyle::ResizeLeftRight).right_0().top(px(h / 2. - 12.)).size(px(s)))
            .child(grab(7, 0, -1, false, CursorStyle::ResizeUpDown).top_0().left(px(w / 2. - 12.)).size(px(s)))
            .child(grab(8, 0, 1, false, CursorStyle::ResizeUpDown).bottom_0().left(px(w / 2. - 12.)).size(px(s)))
            .child(grab(9, 0, 0, true, CursorStyle::OpenHand).left(px(12.)).top(px(12.)).w(px((w - 24.).max(0.))).h(px((h - 24.).max(0.))));
        div()
            .absolute()
            .inset_0()
            .child(mask(id.0 * 4, 0., 0., fw, y))
            .child(mask(id.0 * 4 + 1, 0., y + h, fw, fh - y - h))
            .child(mask(id.0 * 4 + 2, 0., y, x, h))
            .child(mask(id.0 * 4 + 3, x + w, y, fw - x - w, h))
            .child(area)
            .into_any_element()
    }
}

impl Editor {
    /// The image showing as selected (toolbar, handles, accent ring).
    pub(super) fn active_image(&self, focused: bool) -> Option<BlockId> {
        if let Some(id) = self.img.caption_focus {
            return Some(id);
        }
        let h = self.core.sel.head.block;
        (focused
            && !self.core.in_block_mode()
            && self.core.cell_sel.is_none()
            && self.core.sel.is_collapsed()
            && matches!(self.core.kind_of(h), Some(BlockKind::Image { .. })))
        .then_some(h)
    }

    pub(super) fn image_active(&self, id: BlockId, focused: bool) -> bool {
        self.active_image(focused) == Some(id)
    }

    /// Geometry and column width of an image as last laid out.
    fn image_geo(&self, id: BlockId) -> Option<(Geo, f32)> {
        let BlockKind::Image { src, width, height, crop, share, .. } = self.core.kind_of(id)? else { return None };
        let container = self.img.containers.borrow().get(&id).copied().unwrap_or(self.content_width());
        let natural = self.img.local(src).and_then(|p| self.img.dims(&p));
        Some((geometry(*width, *height, *crop, *share, self.core.in_picture_row(id), natural, container), container))
    }

    /// Row keys that change with the image UI: the empty description shown
    /// while its image is active, and the uncropped image while cropping.
    pub(super) fn image_nonces(&self, focused: bool) -> Vec<(BlockId, u64)> {
        let mut out = vec![];
        if let Some(id) = self.active_image(focused)
            && matches!(self.core.kind_of(id), Some(BlockKind::Image { caption: Some(c), .. }) if c.is_empty())
        {
            out.push((id, 0x5bd1_e995_u64.wrapping_mul(id.0 | 1)));
        }
        if let Some(c) = &self.img.crop {
            out.push((c.id, 0x9e37_79b9_u64.wrapping_mul(c.id.0 | 1) ^ 0xc0ff_ee));
        }
        out
    }

    pub(super) fn image_hover(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        let prev = self.img.hover;
        // The handles reach 9px outside the image.
        let hit = self
            .img
            .boxes
            .borrow()
            .iter()
            .find(|(id, b)| b.contains(&p) || (prev == Some(**id) && b.dilate(px(9.)).contains(&p)))
            .map(|(id, _)| *id);
        if hit != prev {
            self.img.hover = hit;
            cx.notify();
        }
    }

    fn retry_image(&mut self, src: &str, cx: &mut Context<Self>) {
        if self.img.retried.get(src).is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
            return;
        }
        self.img.retried.insert(src.to_string(), Instant::now());
        self.img.remote.borrow_mut().remove(src);
        fdl_core::paths::allow_share(src);
        let p = if src.starts_with("http://") || src.starts_with("https://") { Some(self.img.remote_path(src)) } else { image_path(src) };
        if let Some(p) = p {
            self.img.dims.borrow_mut().remove(&p);
            DocImages::remove(&p, cx);
        }
        self.img.generation += 1;
        cx.notify();
    }

    // ---- resize

    fn start_resize(&mut self, id: BlockId, left: bool, cursor: CursorStyle, x: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        let Some((g, container)) = self.image_geo(id) else { return };
        let center = self.core.block(id).is_some_and(|b| b.align == Align::Center);
        window.focus(&self.focus, cx);
        self.menu = None;
        self.slash = None;
        self.core.clear_block_sel();
        self.core.cell_sel = None;
        self.core.sel = Selection::caret(Pos::new(id, 0));
        self.img.resize = Some(Resize {
            id,
            from_x: x,
            start_w: g.w,
            dir: if left { -1. } else { 1. },
            mul: if center { 2. } else { 1. },
            max: container.max(MIN),
            aspect: g.h / g.w,
            changed: false,
            cursor,
        });
        cx.notify();
    }

    pub(super) fn resizing_image(&self) -> bool {
        self.img.resize.is_some()
    }

    /// `width = start + round(dx)·dir·(2 if centred)`, 32 … column.
    pub(super) fn resize_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(r) = &self.img.resize else { return };
        let dx = f32::from(x - r.from_x).round();
        let w = clampf(r.start_w + dx * r.dir * r.mul, MIN, r.max);
        let (id, h) = (r.id, w * r.aspect);
        let same = matches!(self.core.kind_of(id), Some(BlockKind::Image { width: Some(cw), .. }) if (*cw - w).abs() < 0.01);
        if same || (!r.changed && (w - r.start_w).abs() < 0.01) {
            return;
        }
        if !r.changed {
            self.core.checkpoint(EditKind::Other);
        }
        if let Some(r) = &mut self.img.resize {
            r.changed = true;
        }
        // Dragged to a width: that width, no longer a share of the page.
        if let Some(BlockKind::Image { width, height, share, .. }) = self.core.block_mut(id).map(|b| &mut b.kind) {
            *width = Some(w);
            *height = Some(h);
            *share = None;
        }
        cx.notify();
    }

    /// #639: the picture `frac` of the room it has (the page, or its column), keeping its shape; one undo step.
    pub(super) fn set_image_fraction(&mut self, id: BlockId, frac: f32, window: &mut Window, cx: &mut Context<Self>) {
        let Some((g, container)) = self.image_geo(id) else { return };
        let w = clampf(super::grid::column_span(frac, container).round(), MIN, container.max(MIN));
        let kept = matches!(self.core.kind_of(id), Some(BlockKind::Image { share: Some(s), .. }) if (s - frac).abs() < 1e-4);
        if kept || g.w <= 0. { return }
        let h = w * g.h / g.w;
        self.core.checkpoint(EditKind::Other);
        // Kept as the share (it follows the window, and shows so on a phone), with the size it
        // has here for what reads only pixels.
        if let Some(BlockKind::Image { width, height, share, .. }) = self.core.block_mut(id).map(|b| &mut b.kind) {
            *width = Some(w);
            *height = Some(h);
            *share = Some(frac);
        }
        self.changed_preserving_viewport(window, cx);
    }

    pub(super) fn end_resize(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = self.img.resize.take() {
            if r.changed {
                self.core.dirty = false;
                cx.emit(EditorEvent::Changed);
            }
            cx.notify();
        }
    }

    // ---- crop

    pub(super) fn cropping(&self) -> bool {
        self.img.crop.is_some()
    }

    fn start_crop(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        if self.img.crop.as_ref().is_some_and(|c| c.id != id) {
            self.save_crop(false, window, cx);
        }
        let Some((g, _)) = self.image_geo(id) else { return };
        if g.w < MIN || g.h < MIN {
            return;
        }
        self.img.crop = Some(CropEdit { id, rect: g.crop, drag: None });
        cx.notify();
    }

    /// Writes the live box (4 decimals) as one undo step; the shown size
    /// keeps the zoom the whole image had while cropping.
    pub(super) fn save_crop(&mut self, reselect: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.img.crop.take() else { return };
        let round = |v: f32| (v * 10000.).round() / 10000.;
        let rect = c.rect.map(|v| clampf(round(v), 0., 1.));
        let new = valid_crop(Some(rect));
        if let Some((g, container)) = self.image_geo(c.id)
            && new.unwrap_or(FULL) != g.crop
        {
            let (fw, fh) = crop_display(&g, container);
            let r = new.unwrap_or(FULL);
            self.core.checkpoint(EditKind::Other);
            if let Some(BlockKind::Image { width, height, crop, .. }) = self.core.block_mut(c.id).map(|b| &mut b.kind) {
                *crop = new;
                *width = Some(fw * (r[2] - r[0]));
                *height = Some(fh * (r[3] - r[1]));
            }
            self.core.dirty = false;
            cx.emit(EditorEvent::Changed);
        }
        if reselect {
            window.focus(&self.focus, cx);
            self.core.clear_block_sel();
            self.core.cell_sel = None;
            self.core.sel = Selection::caret(Pos::new(c.id, 0));
        }
        cx.notify();
    }

    pub(super) fn cancel_crop(&mut self, cx: &mut Context<Self>) {
        if self.img.crop.take().is_some() {
            cx.notify();
        }
    }

    /// 重置图片: back to the whole image at the same zoom.
    fn reset_crop(&mut self, id: BlockId, cx: &mut Context<Self>) {
        self.img.crop = None;
        let Some(BlockKind::Image { crop, .. }) = self.core.kind_of(id) else { return };
        let Some(c) = valid_crop(*crop) else { return cx.notify() };
        self.core.checkpoint(EditKind::Other);
        if let Some(BlockKind::Image { width, height, crop, .. }) = self.core.block_mut(id).map(|b| &mut b.kind) {
            *crop = None;
            *width = width.map(|w| w / (c[2] - c[0]));
            *height = height.map(|h| h / (c[3] - c[1]));
        }
        self.core.dirty = false;
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    /// Saves the crop once its image stops being the selection; drops it
    /// when the image is gone.
    pub(super) fn sync_crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = &self.img.crop else { return };
        let id = c.id;
        if !matches!(self.core.kind_of(id), Some(BlockKind::Image { .. })) {
            self.img.crop = None;
            return;
        }
        if c.drag.is_some() {
            return;
        }
        let caret = !self.core.in_block_mode() && self.core.sel.is_collapsed() && self.core.sel.head.block == id;
        let owner = caret || self.core.block_sel_ids() == [id] || self.img.caption_focus == Some(id);
        if !owner {
            self.save_crop(false, window, cx);
        }
    }

    fn start_crop_drag(&mut self, hx: i8, hy: i8, moving: bool, cursor: CursorStyle, from: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(id) = self.img.crop.as_ref().map(|c| c.id) else { return };
        let Some((g, container)) = self.image_geo(id) else { return };
        let (fw, fh) = crop_display(&g, container);
        let Some(c) = &mut self.img.crop else { return };
        let [l, t, r, b] = c.rect;
        c.drag = Some(CropDrag {
            hx,
            hy,
            moving,
            from,
            start: [l * fw, t * fh, (r - l) * fw, (b - t) * fh],
            size: (fw, fh),
            cursor: if moving { CursorStyle::ClosedHand } else { cursor },
        });
        cx.notify();
    }

    pub(super) fn crop_dragging(&self) -> bool {
        self.img.crop.as_ref().is_some_and(|c| c.drag.is_some())
    }

    /// Moves or resizes the box from where the drag started (min 32, inside
    /// the image); Shift keeps its aspect.
    pub(super) fn crop_drag_to(&mut self, p: Point<Pixels>, shift: bool, cx: &mut Context<Self>) {
        let Some(c) = &mut self.img.crop else { return };
        let Some(d) = &c.drag else { return };
        let (dx, dy) = (f32::from(p.x - d.from.x), f32::from(p.y - d.from.y));
        let (fw, fh) = d.size;
        let [x, y, w, h] = d.start;
        let next = if d.moving {
            Some([clampf(x + dx, 0., fw - w), clampf(y + dy, 0., fh - h), w, h])
        } else {
            let axis = |e: i8, x: f32, w: f32, dx: f32, max: f32| match e {
                -1 => {
                    let nx = clampf(x + dx, 0., x + w - MIN);
                    (nx, x + w - nx)
                }
                1 => (x, clampf(w + dx, MIN, max - x)),
                _ => (x, w),
            };
            let (nx, nw) = axis(d.hx, x, w, dx, fw);
            let (ny, nh) = axis(d.hy, y, h, dy, fh);
            if !shift {
                Some([nx, ny, nw, nh])
            } else {
                let a = w / h;
                let r = match (d.hx, d.hy) {
                    (_, 0) => [nx, y + (h - nw / a) / 2., nw, nw / a],
                    (0, _) => [x + (w - nh * a) / 2., ny, nh * a, nh],
                    (_, hy) if w <= h => {
                        let nh = nw / a;
                        [nx, if hy < 0 { y + h - nh } else { y }, nw, nh]
                    }
                    (hx, _) => {
                        let nw = nh * a;
                        [if hx < 0 { x + w - nw } else { x }, ny, nw, nh]
                    }
                };
                let ok = r[2] >= MIN - 0.01 && r[3] >= MIN - 0.01 && r[0] >= -0.01 && r[1] >= -0.01 && r[0] + r[2] <= fw + 0.01 && r[1] + r[3] <= fh + 0.01;
                ok.then_some(r)
            }
        };
        let Some([nx, ny, nw, nh]) = next else { return };
        let rect = [nx / fw, ny / fh, (nx + nw) / fw, (ny + nh) / fh].map(|v| clampf(v, 0., 1.));
        if rect != c.rect {
            c.rect = rect;
            cx.notify();
        }
    }

    pub(super) fn end_crop_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = &mut self.img.crop
            && c.drag.take().is_some()
        {
            cx.notify();
        }
    }

    /// The layer over the page while a handle or the crop box is dragged:
    /// keeps the cursor and the events with the drag.
    pub(super) fn image_drag_layer(&self) -> Option<AnyElement> {
        let cursor = match (&self.img.resize, &self.img.crop) {
            (Some(r), _) => r.cursor,
            (_, Some(CropEdit { drag: Some(d), .. })) => d.cursor,
            _ => return None,
        };
        Some(div().id("image-drag-layer").absolute().inset_0().occlude().cursor(cursor).into_any_element())
    }

    // ---- toolbar

    /// 裁剪 · 重置图片 | 添加描述 | 左 · 中 · 右 | 复制 above the selected image.
    pub(super) fn image_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let focused = self.focus.is_focused(window);
        let id = match &self.img.crop {
            Some(c) => c.id,
            None => self.active_image(focused)?,
        };
        if self.menu.is_some()
            || self.slash.is_some()
            || self.img.resize.is_some()
            || self.img.lightbox.is_some()
            || self.dragging
            || self.block_drag.is_some()
            || self.crop_dragging()
        {
            return None;
        }
        let rect = self.probed(Probe::Image(id))?;
        let viewport = self.list.viewport_bounds();
        if !rect.intersects(&viewport) {
            return None;
        }
        let b = self.core.block(id)?;
        let BlockKind::Image { src, caption, crop, .. } = &b.kind else { return None };
        let ok = self.img.local(src).is_some();
        let cropping = self.img.crop.as_ref().is_some_and(|c| c.id == id);
        let reset = match &self.img.crop {
            Some(c) if cropping => c.rect != FULL,
            _ => valid_crop(*crop).is_some(),
        };
        let small = !cropping && self.image_geo(id).is_some_and(|(g, _)| g.w.round() < MIN || g.h.round() < MIN);
        let has_caption = caption.as_ref().is_some_and(|c| !c.is_empty());
        let align = b.align;

        // A toolbar (design::toolbar): ghost icon-sm actions, toggles for
        // crop and the alignment.
        let btn = |id: &'static str, ic: &'static str| Button::ghost(id).sized(ButtonSize::Sm).editor_icon(ic);
        let sep = ButtonGroupSeparator::new;
        let act = |f: fn(&mut Editor, BlockId, &mut Window, &mut Context<Editor>)| {
            cx.listener(move |e: &mut Editor, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
                f(e, id, window, cx);
            })
        };
        let mut bar = Toolbar::new("image-toolbar").on_mouse_down(MouseButton::Left, |_, window, cx| {
            cx.stop_propagation();
            window.prevent_default();
        });
        let mut widths = vec![];
        if ok {
            let crop_btn = if small {
                Toggle::tool("itb-crop")
                    .editor_icon("crop")
                    .disabled(true)
                    .tip_above(crate::l10n::text("图片过小，请放大后重试"), None)
            } else {
                Toggle::tool("itb-crop")
                    .editor_icon("crop")
                    .pressed(cropping)
                    .tip_above(if cropping { crate::l10n::text("保存裁剪") } else { crate::l10n::text("裁剪") }, None)
                    .on_mouse_down(
                        MouseButton::Left,
                        act(|e, id, window, cx| {
                            if e.img.crop.as_ref().is_some_and(|c| c.id == id) {
                                e.save_crop(true, window, cx);
                            } else {
                                e.start_crop(id, window, cx);
                            }
                        }),
                    )
            };
            bar = bar.child(crop_btn);
            widths.push(tw::TOGGLE);
            if reset {
                bar = bar.child(
                    btn("itb-reset", "image-reset")
                        .tip_above(crate::l10n::text("重置图片"), None)
                        .on_mouse_down(MouseButton::Left, act(|e, id, _, cx| e.reset_crop(id, cx))),
                );
                widths.push(tw::BUTTON);
            }
            bar = bar.child(sep());
            widths.push(tw::SEPARATOR);
        }
        bar = bar.child(
            btn("itb-caption", "caption")
                .tip_above(if has_caption { crate::l10n::text("编辑描述") } else { crate::l10n::text("添加描述") }, None)
                .on_mouse_down(MouseButton::Left, act(|e, id, window, cx| e.edit_caption(id, window, cx))),
        );
        widths.push(tw::BUTTON);
        // In a row of pictures each fills its column: neither its side nor its share of it has a say.
        let row = self.core.in_picture_row(id);
        if !row {
            bar = bar.child(sep());
            widths.push(tw::SEPARATOR);
        }
        let sides = [
            ("itb-left", "align-left", crate::l10n::text("左对齐"), Align::Left),
            ("itb-center", "align-center", crate::l10n::text("居中对齐"), Align::Center),
            ("itb-right", "align-right", crate::l10n::text("右对齐"), Align::Right),
        ];
        // A phone held upright has no room for all three beside the sizes: one button showing the side
        // it is on, each press the next (左 → 中 → 右); the sizes leave out 25%, and 在文件中显示 goes.
        let tight = !row && !cropping && f32::from(viewport.size.width) < 480.;
        if tight {
            let at = sides.iter().position(|s| s.3 == align).unwrap_or(1);
            let (_, ic, tip, _) = sides[at];
            let next = sides[(at + 1) % 3].3;
            bar = bar.child(
                Toggle::tool("itb-side").editor_icon(ic).tip_above(tip, None).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |e, _, window, cx| {
                        cx.stop_propagation();
                        window.prevent_default();
                        e.core.set_align(&[id], next);
                        e.changed_preserving_viewport(window, cx);
                    }),
                ),
            );
            widths.push(tw::TOGGLE);
        }
        for (key, ic, tip, a) in sides.into_iter().filter(|_| !row && !tight) {
            let on = align == a;
            bar = bar.child(
                Toggle::tool(key)
                    .editor_icon(ic)
                    .pressed(on)
                    .tip_above(tip, None)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, _, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            e.core.set_align(&[id], a);
                            e.changed_preserving_viewport(window, cx);
                        }),
                    ),
            );
            widths.push(tw::TOGGLE);
        }
        if !cropping && ok && !row {
            // #639: 25 / 50 / 75 / 100% of the room the picture has (the page, or its column), one undo step each.
            let now = self.image_geo(id).map(|(g, c)| g.w / c.max(1.));
            let g = crate::design::geo();
            let mut style = window.text_style();
            style.font_family = crate::theme::ui_family().into();
            bar = bar.child(sep());
            widths.push(tw::SEPARATOR);
            // (upright on a phone, 25% — under a hundred points there — makes room for the rest of the bar)
            for (key, pct) in [("itb-w25", 25u8), ("itb-w50", 50), ("itb-w75", 75), ("itb-w100", 100)].into_iter().filter(|p| !tight || p.1 != 25) {
                let text = format!("{pct}%");
                let lw = f32::from(window.text_system().shape_line(text.clone().into(), px(g.text), &[style.to_run(text.len())], None).width);
                let on = now.is_some_and(|f| (f * 100. - pct as f32).abs() < 0.5);
                bar = bar.child(
                    Toggle::tool(key).label(text).pressed(on)
                        .tip_above(match pct { 25 => crate::l10n::tr("页宽的 25%", "25% of the page"), 50 => crate::l10n::tr("页宽的 50%", "50% of the page"), 75 => crate::l10n::tr("页宽的 75%", "75% of the page"), _ => crate::l10n::tr("页宽的 100%", "100% of the page") }, None)
                        .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            e.set_image_fraction(id, pct as f32 / 100., window, cx);
                        })),
                );
                widths.push((lw + 20.).max(32.));
            }
        }
        if !cropping {
            bar = bar.child(sep()).child(
                btn("itb-copy", "copy")
                    .tip_above(crate::l10n::text("复制"), None)
                    .on_mouse_down(MouseButton::Left, act(|e, id, _, cx| {
                        if e.copy_single_block(id, cx) { e.toast_kind(ToastKind::Success, crate::l10n::text("已复制图片"), cx); }
                    })),
            );
            widths.extend([tw::SEPARATOR, tw::BUTTON]);
        }
        // #544: where the file is — 复制图片路径 (the whole path in its tip, a press copies it) and
        // 在访达中显示, two icons (晚茶与夏: the path written out was the widest thing on the bar for
        // an action seldom used); for a missing image, where it was looked for and the nearest
        // folder that is there. A web picture: 复制链接 only.
        let copy_btn = |id: &'static str, text: String, tip: String, done: &'static str| {
            btn(id, "link").tip_label(tip, crate::ui::TipSide::Above)
                .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    match crate::clipboard::FAKE_CLIPBOARD.lock().unwrap().as_mut() {
                        Some(f) => *f = crate::clipboard::FakeClipboard { text: text.clone(), ..Default::default() },
                        None => cx.write_to_clipboard(ClipboardItem::new_string(text.clone())),
                    }
                    e.toast_kind(ToastKind::Success, done, cx);
                }))
        };
        // (a tip at most 480 wide and inside the window: a long path or address loses its middle)
        let fit = |full: &str| {
            let mut style = window.text_style();
            style.font_family = crate::theme::ui_family().into();
            let line_w = |t: &str| f32::from(window.text_system().shape_line(t.to_string().into(), px(12.), &[style.to_run(t.len())], None).width);
            let room = (480_f32).min(f32::from(viewport.size.width) - 32.) - 2. * crate::design::geo().tip_px;
            let (mut shown, mut keep) = (full.to_string(), full.chars().count());
            let mut lw = line_w(&shown);
            while lw > room && keep > 8 {
                keep = (keep as f32 * room / lw).floor().min(keep as f32 - 1.) as usize;
                shown = cut_middle(full, keep);
                lw = line_w(&shown);
            }
            shown
        };
        if (src.starts_with("http://") || src.starts_with("https://")) && !cropping {
            bar = bar.child(sep()).child(copy_btn("itb-link", src.to_string(), format!("{}\n{}", fit(src), crate::l10n::tr("复制链接", "Copy Link")), crate::l10n::tr("已复制链接", "Link copied")));
            widths.extend([tw::SEPARATOR, tw::BUTTON]);
        } else if let Some((path, there)) = self.img.on_disk(src).filter(|_| !cropping) {
            let target = if there { Some(path.clone()) } else { nearest_dir(&path) };
            // (a phone has no path to give: its pictures are the app's own)
            let shows = !crate::design::touch();
            // (upright on a phone the bar has no room for it either)
            let target = target.filter(|_| crate::local_files::can_reveal() && !tight);
            if shows || target.is_some() {
                bar = bar.child(sep());
                widths.push(tw::SEPARATOR);
            }
            if shows {
                let abs = crate::platform::shown_path(&path);
                bar = bar.child(copy_btn("itb-path", abs.clone(), format!("{}\n{}", fit(&abs), crate::l10n::tr("复制图片路径", "Copy Image Path")), crate::l10n::tr("已复制", "Copied")));
                widths.push(tw::BUTTON);
            }
            if let Some(target) = target {
                bar = bar.child(
                    Button::ghost("itb-reveal").sized(ButtonSize::Sm).icon("folder")
                        .tip_above(crate::local_files::show_in_files(), None)
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            // a folder opens as itself; a file is shown selected in its folder
                            if target.fs_is_dir() { cx.open_with_system(&target) } else { cx.reveal_path(&target) }
                        }),
                );
                widths.push(tw::BUTTON);
            }
        }
        let (_, w) = toolbar_layout(&widths);
        let x = clampf(f32::from(rect.center().x) - w / 2., f32::from(viewport.left()) + 8., f32::from(viewport.right()) - w - 8.);
        // Above the picture, else below it; a picture taller than the view keeps it in sight at the
        // view's top (and clear of the keyboard's bar), as the system's own menus stay on screen.
        let above = f32::from(rect.top()) - 8. - TOOLBAR_H;
        let bottom = self.key_bar_top(window).map_or(f32::from(viewport.bottom()), f32::from) - 8. - TOOLBAR_H;
        let y = if above >= f32::from(viewport.top()) { above } else { f32::from(rect.bottom()) + 8. };
        let y = if y > bottom { (f32::from(viewport.top()) + 8.).min(bottom) } else { y };
        Some(at(self.rel(point(px(x), px(y))), Anchor::TopLeft, bar))
    }

    /// 添加描述 / 编辑描述: shows the description and puts the caret in it.
    pub(super) fn edit_caption(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        if self.img.crop.is_some() {
            self.save_crop(false, window, cx);
        }
        // An empty description is only shown while it's being typed (it's
        // dropped again on blur), so this isn't an undo step.
        if let Some(BlockKind::Image { caption, .. }) = self.core.block_mut(id).map(|b| &mut b.kind)
            && caption.is_none()
        {
            *caption = Some(String::new());
        }
        self.img.caption_focus = Some(id);
        if let Some(f) = self.caption_field(id) {
            window.focus(&f.read(cx).focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// The description field lost focus: an empty one goes away.
    pub(super) fn caption_blurred(&mut self, id: BlockId, cx: &mut Context<Self>) {
        if self.img.caption_focus == Some(id) {
            self.img.caption_focus = None;
        }
        if let Some(BlockKind::Image { caption, .. }) = self.core.block_mut(id).map(|b| &mut b.kind)
            && caption.as_deref() == Some("")
        {
            *caption = None;
        }
        cx.notify();
    }

    // ---- lightbox

    /// The viewer is up (iOS: its black room wants the status bar's light text).
    pub fn viewer_open(&self) -> bool { self.img.lightbox.as_ref().is_some_and(|l| l.closing.is_none()) }

    fn open_lightbox(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        let mut ids = vec![];
        self.core.doc.for_each_block(&mut |b: &Block| {
            if matches!(b.kind, BlockKind::Image { .. }) {
                ids.push(b.id);
            }
        });
        let ix = ids.iter().position(|i| *i == id).unwrap_or(0);
        self.open_viewer(ids, ix, None, window, cx);
    }

    /// A Mermaid block's diagram in the viewer, to zoom and pan (#614).
    pub(super) fn open_diagram(&mut self, id: BlockId, d: crate::mermaid::Diagram, window: &mut Window, cx: &mut Context<Self>) {
        let task = d.viewer(window, cx);
        self.open_viewer(vec![id], 0, Some(d), window, cx);
        let Some(task) = task else { return };
        let opened = self.img.lightbox.as_ref().unwrap().opened;
        cx.spawn(async move |this, cx| {
            let Some(image) = task.await else { return };
            let _ = this.update(cx, |e, cx| {
                let Some(lb) = &mut e.img.lightbox else { return };
                if lb.opened != opened || lb.closing.is_some() || lb.diagram.is_none() { return; }
                // The tab can close while the viewer is still up.
                let release = cx.on_release(|e, cx| {
                    if let Some((im, _)) = e.img.lightbox.as_mut().and_then(|lb| lb.diagram_full.take()) {
                        cx.defer(move |cx| cx.drop_image(im, None));
                    }
                });
                lb.diagram_full = Some((image, release));
                cx.notify();
            });
        }).detach();
    }

    fn open_viewer(&mut self, ids: Vec<BlockId>, ix: usize, diagram: Option<crate::mermaid::Diagram>, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let vp = window.viewport_size();
        if let Some((old, _)) = self.img.lightbox.as_mut().and_then(|lb| lb.diagram_full.take()) {
            let _ = window.drop_image(old);
        }
        self.img.lightbox = Some(Lightbox {
            ids,
            ix,
            scale: 1.,
            tx: 0.,
            ty: 0.,
            vp: (f32::from(vp.width), f32::from(vp.height)),
            need_fit: true,
            rot: 0,
            orig: false,
            opened: now,
            closing: None,
            chrome: false,
            // a second ago, or the start of a browser's clock (it starts at 0)
            chrome_t: now.checked_sub(Duration::from_secs(1)).unwrap_or(now),
            last_move: now,
            press: None,
            moved: false,
            rotated: None,
            thumbs: RefCell::default(),
            fit: 0.,
            pull: (0., 0.),
            pull_side: false,
            // Touch: back to the note as it was, the keyboard up only if it was (focusing the note
            // brings the keyboard up: a picture tapped while reading, or with the keyboard put
            // away, left it popping up on the way back).
            refocus: !crate::design::touch() || self.focus.is_focused(window) && window.insets().ime.bottom > px(0.),
            diagram,
            diagram_full: None,
        });
        // (a picture has nothing to type into: the keyboard goes while it shows, back after if it was up)
        if crate::design::touch() { window.dismiss_virtual_keyboard(); }
        window.focus(&self.img.lb_focus, cx);
        cx.notify();
    }

    /// The note's keys were let go on purpose (the viewer closed over a note that had no keyboard
    /// up): the window's own keys take them, not the note, which would bring the keyboard up as it
    /// took them back (the window gives keys let go to what held them before). Once.
    pub fn quiet_blur(&self) -> bool { self.img.quiet.replace(false) }

    fn close_lightbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lb) = &mut self.img.lightbox else { return };
        if lb.closing.is_none() {
            lb.closing = Some(Instant::now());
            if lb.refocus { window.focus(&self.focus, cx); } else { self.img.quiet.set(true); window.blur(cx); }
            cx.notify();
        }
    }

    fn lb_pending(&self, id: BlockId) -> bool {
        matches!(self.core.kind_of(id), Some(BlockKind::Image { src, .. }) if matches!(self.img.resolve(src), Src::Pending))
    }

    /// Path, crop and pixel size of the visible part of image `id`.
    fn lb_source(&self, id: BlockId) -> Option<(PathBuf, [f32; 4], f32, f32)> {
        let BlockKind::Image { src, crop, .. } = self.core.kind_of(id)? else { return None };
        let p = self.img.local(src)?;
        let c = valid_crop(*crop).unwrap_or(FULL);
        let (w, h) = match self.img.dims(&p) {
            Some((w, h)) => (w * (c[2] - c[0]), h * (c[3] - c[1])),
            None => self.image_geo(id).map(|(g, _)| (g.w, g.h))?,
        };
        Some((p, c, w, h))
    }

    /// Rotated pixel size of the current image.
    fn lb_size(&self) -> Option<(f32, f32)> {
        let lb = self.img.lightbox.as_ref()?;
        if let Some(d) = &lb.diagram { return Some(d.size) }
        let (_, _, w, h) = self.lb_source(*lb.ids.get(lb.ix)?)?;
        Some(if lb.rot % 2 == 1 { (h, w) } else { (w, h) })
    }

    /// The initial fit (viewer `_` ~3809).
    fn lb_fit(&mut self) {
        let Some((w, h)) = self.lb_size() else { return };
        let Some(lb) = &mut self.img.lightbox else { return };
        let (vw, vh) = lb.vp;
        if lb.diagram.is_some() {
            // Drawn at twice its size: sharp up to 200%.
            lb.scale = 2f32.min(0.95 * vw / w).min(0.9 * vh / h);
            (lb.tx, lb.ty) = (0., 0.);
        } else {
            lb.scale = fit_scale(w, h, vw, vh);
            lb.tx = 0.;
            lb.ty = if h / w > 2.4 && h >= vh && w > 400. { (h * lb.scale - vh) / 2. } else { 0. };
        }
        lb.need_fit = false;
    }

    /// Keeps the image edges outside the viewport; an axis that fits is centred.
    fn lb_clamp(&mut self) {
        let Some((w, h)) = self.lb_size() else { return };
        let Some(lb) = &mut self.img.lightbox else { return };
        let fix = |t: f32, size: f32, vp: f32| if size <= vp { 0. } else { clampf(t, -(size - vp) / 2., (size - vp) / 2.) };
        lb.tx = fix(lb.tx, w * lb.scale, lb.vp.0);
        lb.ty = fix(lb.ty, h * lb.scale, lb.vp.1);
    }

    fn lb_zoom(&mut self, factor: f32, cx: &mut Context<Self>) {
        let Some(lb) = &mut self.img.lightbox else { return };
        let s = clampf(lb.scale * factor, 0.1, 5.);
        let k = s / lb.scale;
        lb.scale = s;
        lb.tx *= k;
        lb.ty *= k;
        lb.orig = false;
        self.lb_clamp();
        cx.notify();
    }

    /// `lb_zoom` keeping the picture's point under `at` (window coordinates; the viewer fills the
    /// window) where it is.
    fn lb_zoom_at(&mut self, factor: f32, at: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let Some(lb) = &self.img.lightbox else { return };
        let (old, (tx, ty)) = (lb.scale, (lb.tx, lb.ty));
        let vp = window.viewport_size();
        let (px_, py_) = (f32::from(at.x) - f32::from(vp.width) / 2., f32::from(at.y) - f32::from(vp.height) / 2.);
        self.lb_zoom(factor, cx);
        let Some(lb) = &mut self.img.lightbox else { return };
        let k = lb.scale / old;
        (lb.tx, lb.ty) = (px_ - (px_ - tx) * k, py_ - (py_ - ty) * k);
        self.lb_clamp();
    }

    /// Touch: a finger panning in the viewer. Zoomed in, it moves the picture; a picture
    /// that fits follows the finger sideways to the next one, or down to close.
    fn lb_touch_pan(&mut self, ev: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let d = ev.delta.pixel_delta(px(20.));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        let zoomed = self.lb_size().zip(self.img.lightbox.as_ref()).is_some_and(|((w, h), lb)| w * lb.scale > lb.vp.0 + 0.5 || h * lb.scale > lb.vp.1 + 0.5);
        let Some(lb) = &mut self.img.lightbox else { return };
        if lb.closing.is_some() { return }
        if zoomed && lb.pull == (0., 0.) {
            lb.tx += dx;
            lb.ty += dy;
            self.lb_clamp();
            return cx.notify();
        }
        if ev.touch_phase == TouchPhase::Started { lb.pull = (0., 0.); lb.pull_side = dx.abs() > dy.abs(); }
        if lb.pull_side { lb.pull.0 += dx } else { lb.pull.1 += dy }
        if matches!(ev.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            let (x, y) = lb.pull;
            let side = lb.pull_side;
            lb.pull = (0., 0.);
            if !side && y > 90. {
                // It fades out from where the finger left it.
                lb.pull = (0., y);
                crate::platform::haptic(crate::platform::Haptic::Light);
                self.close_lightbox(window, cx);
            } else if side && x.abs() > 70. {
                self.lb_go(if x < 0. { 1 } else { -1 }, cx);
            }
        }
        cx.notify();
    }

    /// Touch: a pinch zooms, down to the size that fits and no further once let go.
    fn lb_pinch(&mut self, ev: &PinchEvent, cx: &mut Context<Self>) {
        self.lb_zoom(1. + ev.delta, cx);
        if matches!(ev.phase, TouchPhase::Ended | TouchPhase::Cancelled) && let Some(lb) = &mut self.img.lightbox && lb.fit > 0. && lb.scale < lb.fit {
            (lb.scale, lb.tx, lb.ty) = (lb.fit, 0., 0.);
            cx.notify();
        }
    }

    fn lb_go(&mut self, d: isize, cx: &mut Context<Self>) {
        let Some(lb) = &mut self.img.lightbox else { return };
        let ix = lb.ix as isize + d;
        if ix < 0 || ix as usize >= lb.ids.len() {
            return;
        }
        lb.ix = ix as usize;
        lb.rot = 0;
        lb.need_fit = true;
        lb.orig = false;
        cx.notify();
    }

    fn lb_toggle(&mut self, cx: &mut Context<Self>) {
        let Some(lb) = &mut self.img.lightbox else { return };
        if lb.orig && (lb.scale - 1.).abs() < 0.01 {
            self.lb_fit();
        } else {
            lb.scale = 1.;
            lb.tx = 0.;
            lb.ty = 0.;
            lb.orig = true;
            self.lb_clamp();
        }
        cx.notify();
    }

    fn lb_rotate(&mut self, cx: &mut Context<Self>) {
        let Some(lb) = &mut self.img.lightbox else { return };
        if lb.diagram.is_some() { return }
        lb.rot = (lb.rot + 1) % 4;
        lb.tx = 0.;
        lb.ty = 0.;
        self.lb_clamp();
        cx.notify();
    }

    fn lb_show_chrome(&mut self, cx: &mut Context<Self>) {
        let Some(lb) = &mut self.img.lightbox else { return };
        lb.last_move = Instant::now();
        if !lb.chrome {
            lb.chrome = true;
            lb.chrome_t = Instant::now();
            cx.notify();
        }
        self.img.chrome_task = Some(cx.spawn(async |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = this.update(cx, |e, cx| {
                if let Some(lb) = &mut e.img.lightbox
                    && lb.chrome
                    && lb.last_move.elapsed() >= Duration::from_millis(4990)
                {
                    lb.chrome = false;
                    lb.chrome_t = Instant::now();
                    cx.notify();
                }
            });
        }));
    }

    /// 下载: saves the shown (cropped) image.
    fn lb_download(&mut self, cx: &mut Context<Self>) {
        let Some(lb) = &self.img.lightbox else { return };
        if let Some(d) = &lb.diagram {
            let bytes = d.image.bytes.clone();
            let dir = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
            let rx = cx.prompt_for_new_path(&dir, Some("diagram.svg"));
            cx.spawn(async move |_, _| {
                if let Ok(Ok(Some(dest))) = rx.await { let _ = fdl_core::vfs::write(&dest, &bytes); }
            })
            .detach();
            return;
        }
        let Some((path, crop, _, _)) = lb.ids.get(lb.ix).and_then(|id| self.lb_source(*id)) else { return };
        let fmt = image::ImageReader::open(&path).ok().and_then(|r| r.with_guessed_format().ok()).and_then(|r| r.format());
        let ext = fmt.and_then(|f| f.extensions_str().first().copied()).unwrap_or("png");
        let dir = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
        let rx = cx.prompt_for_new_path(&dir, Some(&format!("image.{ext}")));
        let bg = cx.background_executor().clone();
        cx.spawn(async move |_, _| {
            let Ok(Ok(Some(dest))) = rx.await else { return };
            bg.spawn(async move {
                if crop == FULL {
                    let _ = fdl_core::vfs::copy(&path, &dest);
                } else if let Some(im) = decode_shown(&path) {
                    let (w, h) = (im.width() as f32, im.height() as f32);
                    let (x, y) = ((crop[0] * w).round() as u32, (crop[1] * h).round() as u32);
                    let (cw, ch) = (((crop[2] - crop[0]) * w).round().max(1.) as u32, ((crop[3] - crop[1]) * h).round().max(1.) as u32);
                    let _ = im.crop_imm(x, y, cw, ch).save(&dest);
                }
            })
            .await;
        })
        .detach();
    }

    /// Decodes the rotated pixels of the current image off the main thread.
    fn lb_ensure_rotated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lb) = &mut self.img.lightbox else { return };
        let Some(&id) = lb.ids.get(lb.ix) else { return };
        let rot = lb.rot;
        if rot == 0 || lb.rotated.as_ref().is_some_and(|(r, i, _)| *r == rot && *i == id) {
            return;
        }
        if let Some((_, _, Some(old))) = lb.rotated.take() {
            let _ = window.drop_image(old);
        }
        lb.rotated = Some((rot, id, None));
        let Some((path, crop, _, _)) = self.lb_source(id) else { return };
        let task = cx.background_executor().spawn(async move { decode_rotated(&path, crop, rot) });
        cx.spawn_in(window, async move |this, cx| {
            let Some(im) = task.await else { return };
            let _ = this.update_in(cx, |e, window, cx| match &mut e.img.lightbox {
                Some(lb) if matches!(lb.rotated, Some((r, i, None)) if r == rot && i == id) => {
                    lb.rotated = Some((rot, id, Some(im)));
                    cx.notify();
                }
                _ => {
                    let _ = window.drop_image(im);
                }
            });
        })
        .detach();
    }

    /// Animations, the fit and the end of the closing fade.
    pub(super) fn tick_image_ui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.has_active_drag() {
            self.img.file_drop = None;
            self.img.file_under = None;
            self.img.html_drop = None;
        }
        // The image stays selected (toolbar, outline) while its description
        // is typed in. gpui's focus listeners don't see fields inside list
        // rows, so this follows the focus here instead.
        let typing = self
            .captions
            .iter()
            .find(|(id, (f, _))| f.read(cx).focus_handle(cx).is_focused(window) && matches!(self.core.kind_of(**id), Some(BlockKind::Image { .. })))
            .map(|(id, _)| *id);
        if let Some(id) = self.img.caption_focus
            && typing != Some(id)
        {
            self.caption_blurred(id, cx);
        }
        self.img.caption_focus = typing;
        let Some(lb) = &mut self.img.lightbox else { return };
        if lb.closing.is_some_and(|t| t.elapsed().as_secs_f32() >= FADE) {
            if let Some((_, _, Some(im))) = lb.rotated.take() {
                let _ = window.drop_image(im);
            }
            for im in lb.thumbs.take().into_values().flatten() { let _ = window.drop_image(im); }
            if let Some((im, _)) = lb.diagram_full.take() { let _ = window.drop_image(im); }
            self.img.lightbox = None;
            self.img.chrome_task = None;
            return;
        }
        let vp = window.viewport_size();
        let vp = (f32::from(vp.width), f32::from(vp.height));
        if lb.vp != vp {
            lb.vp = vp;
            lb.need_fit = true;
        }
        let animating = lb.opened.elapsed().as_secs_f32() < FADE || lb.closing.is_some() || lb.chrome_t.elapsed().as_secs_f32() < FADE;
        let cur = lb.ids.get(lb.ix).copied();
        let diagram = lb.diagram.is_some();
        let gone = |id: BlockId| if diagram { !matches!(self.core.kind_of(id), Some(BlockKind::Code { lang, .. }) if lang == crate::mermaid::LANG) } else { self.lb_source(id).is_none() };
        if cur.is_none_or(gone) {
            // A tap can land on a newly visible picture before its download finishes
            // (#733). Keep the viewer and its initial fit until the download notifies us.
            if !diagram && cur.is_some_and(|id| self.lb_pending(id)) {
                if animating { window.request_animation_frame(); }
                return;
            }
            // The image went away (undo, another edit).
            if let Some(lb) = &mut self.img.lightbox
                && lb.closing.is_none()
            {
                lb.closing = Some(Instant::now());
                window.focus(&self.focus, cx);
            }
            window.request_animation_frame();
            return;
        }
        if self.img.lightbox.as_ref().is_some_and(|l| l.need_fit) {
            self.lb_fit();
            if let Some(lb) = &mut self.img.lightbox { lb.fit = lb.scale; }
        }
        self.lb_ensure_rotated(window, cx);
        if animating {
            window.request_animation_frame();
        }
    }

    pub(super) fn lightbox_el(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let lb = self.img.lightbox.as_ref()?;
        let id = *lb.ids.get(lb.ix)?;
        let source = if lb.diagram.is_some() { None } else { self.lb_source(id) };
        let pending = lb.diagram.is_none() && source.is_none();
        if pending && !self.lb_pending(id) { return None }
        let (w, h) = if pending { (0., 0.) } else { self.lb_size()? };
        let (vw, vh) = lb.vp;
        let fade = match lb.closing {
            Some(t) => 1. - (t.elapsed().as_secs_f32() / FADE).min(1.),
            None => ease_out((lb.opened.elapsed().as_secs_f32() / FADE).min(1.)),
        };
        let k = ease_out((lb.chrome_t.elapsed().as_secs_f32() / FADE).min(1.));
        let chrome = if lb.chrome { k } else { 1. - k };
        // Idle with the controls faded out: no pointer until the mouse moves.
        if !lb.chrome && k >= 1. { crate::devtools::hide_cursor(cx); }
        let (sw, sh) = (w * lb.scale, h * lb.scale);
        // Touch: a black room, as Photos shows a picture; it clears as the picture is pulled down.
        let touch = crate::design::touch();
        let (left, top) = (vw / 2. + lb.tx - sw / 2. + lb.pull.0, vh / 2. + lb.ty - sh / 2. + lb.pull.1);
        let backdrop = if touch { 1. - (lb.pull.1.abs() / 300.).min(0.7) } else { 0.8 };
        let chrome = if touch { 1. } else { chrome };
        let can_drag = sw > vw + 0.5 || sh > vh + 0.5;
        let pic = if pending {
            div().absolute().inset_0().child(loading_el())
        } else if let Some(d) = &lb.diagram {
            // Keep showing the cached preview until the full drawing arrives.
            let picture = lb.diagram_full.as_ref().map(|(im, _)| ImageSource::Render(im.clone())).unwrap_or_else(|| d.source());
            div().absolute().left(px(left)).top(px(top)).w(px(sw)).h(px(sh)).rounded(px(8.)).bg(crate::theme::Theme::code_bg()).child(img(picture).size_full().object_fit(ObjectFit::Fill))
        } else if let Some((path, crop, _, _)) = source.as_ref().filter(|_| lb.rot == 0) {
            let (path, crop) = (path, *crop);
            let (frw, frh) = (crop[2] - crop[0], crop[3] - crop[1]);
            let (fw, fh) = (sw / frw, sh / frh);
            // Until it has decoded, what there is of it: the photo's own small copy, else the few pixels
            // kept of an earlier decode, on the dark (a white sheet with a white spinner looked like nothing).
            let ready = picture_ready(path, fw.max(fh), cx).is_some();
            let early = if ready { None } else {
                lb.thumbs.borrow_mut().entry(path.clone()).or_insert_with(|| camera_thumb(path).and_then(|im| { let w = im.width(); finish(im, w).ok() })).clone().or_else(|| tiny(path).map(|t| t.0))
            };
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(sw))
                .h(px(sh))
                .overflow_hidden()
                .bg(if ready { gpui::white() } else { theme::rgbaf(255, 255, 255, 0.06) })
                .children(early.map(|im| img(im).absolute().left(px(-crop[0] * fw)).top(px(-crop[1] * fh)).w(px(fw)).h(px(fh)).object_fit(ObjectFit::Fill)))
                .child(
                    picture(path, fw.max(fh))
                        .absolute()
                        .left(px(-crop[0] * fw))
                        .top(px(-crop[1] * fh))
                        .w(px(fw))
                        .h(px(fh))
                        .object_fit(ObjectFit::Fill)
                        .with_loading(|| {
                            div().size_full().flex().items_center().justify_center().child(spinning("lb-loading", 40., theme::rgbaf(255, 255, 255, 0.6), 1.4)).into_any_element()
                        })
                        .id(("lb-img", id.0)),
                )
        } else {
            let base = div().absolute().left(px(left)).top(px(top)).w(px(sw)).h(px(sh));
            match &lb.rotated {
                Some((_, _, Some(im))) => base.bg(gpui::white()).child(img(im.clone()).size_full().object_fit(ObjectFit::Fill)),
                _ => base.flex().items_center().justify_center().child(spinning("lb-loading", 40., theme::rgbaf(255, 255, 255, 0.6), 1.4)),
            }
        };
        // Two pictures either side, decoded at the size they will open at while this one shows (out
        // of sight): a swipe to them shows them at once, not a spinner first. This one first, then
        // the next, the one before, and those past them; asked for in the order they are drawn, this
        // one waited for both its neighbours.
        let near: Vec<AnyElement> = if lb.diagram.is_some() { vec![] } else {
            let mut ranks: HashMap<Arc<Path>, u32> = HashMap::new();
            if let Some((path, ..)) = &source { ranks.insert(Arc::from(path.as_path()), 0); }
            let near: Vec<_> = [Some(lb.ix + 1), lb.ix.checked_sub(1), Some(lb.ix + 2), lb.ix.checked_sub(2)].into_iter().flatten().filter_map(|i| lb.ids.get(i)).filter_map(|&n| {
                let (path, crop, w, h) = self.lb_source(n)?;
                let s = fit_scale(w, h, vw, vh);
                let long = (w * s / (crop[2] - crop[0])).max(h * s / (crop[3] - crop[1]));
                let rank = ranks.len() as u32;
                ranks.entry(Arc::from(path.as_path())).or_insert(rank);
                Some(picture_eager(&path, long).absolute().left(px(-64.)).top(px(-64.)).size(px(8.)).id(("lb-near", n.0)).into_any_element())
            }).collect();
            rank_pictures(ranks);
            boost_decoders();
            near
        };
        let pic = div()
            .id("lb-pic")
            .absolute()
            .inset_0()
            .children(near)
            .child(pic.id("lb-pic-box").when(can_drag, |d| d.cursor(if lb.press.is_some() { CursorStyle::ClosedHand } else { CursorStyle::OpenHand })));

        let white = gpui::white();
        // Chrome over the dark backdrop: near-black glass, white glyphs, in either look (literal
        // colours: `ca` would turn the glass near-white in the dark under the same white glyphs).
        let close = div()
            .id("lb-close")
            .absolute()
            // Windows and Linux draw their caption buttons in the header's top right: clear the row;
            // touch: under the status bar, a 44pt target
            .top(px(if touch { f32::from(window.insets().safe_area.top) + 8. } else if cfg!(any(target_os = "windows", target_os = "linux")) { crate::design::HEADER_H + 12. } else { 20. }))
            .right(px(if touch { 16. } else { 20. }))
            .size(px(if touch { 44. } else { 40. }))
            .rounded_full()
            .bg(theme::rgbaf(0x14, 0x15, 0x17, 0.6))
            .hover(|s| s.bg(theme::rgbaf(0x30, 0x33, 0x35, 0.75)))
            .border_1()
            .border_color(theme::rgbaf(255, 255, 255, 0.1))
            .flex()
            .items_center()
            .justify_center()
            .cursor_control()
            .opacity(chrome)
            .child(icon("x", 20., white))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|e, _, window, cx| {
                    cx.stop_propagation();
                    e.close_lightbox(window, cx);
                }),
            );
        let tool = |key: &'static str, ic: &'static str, tip: &'static str, enabled: bool, f: fn(&mut Editor, &mut Window, &mut Context<Editor>)| {
            div()
                .id(key)
                .size(px(28.))
                .mx(px(4.))
                .rounded(px(ROW_RADIUS))
                .flex()
                .items_center()
                .justify_center()
                .tip_above(tip, None)
                .child(icon(ic, 18., white))
                .map(|d| {
                    if enabled {
                        d.cursor_control().hover(|s| s.bg(theme::rgbaf(255, 255, 255, 0.16))).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |e, _, window, cx| {
                                cx.stop_propagation();
                                f(e, window, cx);
                            }),
                        )
                    } else {
                        d.opacity(0.4)
                    }
                })
        };
        let sep = || div().w(px(1.)).h(px(18.)).mx(px(8.)).my(px(2.)).bg(theme::rgbaf(255, 255, 255, 0.2));
        let label = |s: String, min: f32| div().min_w(px(min)).flex().justify_center().text_size(px(13.)).line_height(px(20.)).text_color(white).child(s);
        let n = lb.ids.len();
        let fitted = lb.orig && (lb.scale - 1.).abs() < 0.01;
        // The controls: a dark glass pill, rounded like the header pills.
        let pill = div()
            .id("lb-pill")
            .h(px(44.))
            .px(px(10.))
            .rounded(px(12.))
            .bg(theme::rgbaf(0x14, 0x15, 0x17, 0.78))
            .border_1()
            .border_color(theme::rgbaf(255, 255, 255, 0.1))
            .shadow(crate::design::shadow::popover())
            .flex()
            .items_center()
            .font_family(theme::ui_family())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // A diagram is one picture, not turned.
            .when(lb.diagram.is_none(), |d| {
                d.child(tool("lb-prev", "chevron-left", crate::l10n::text("上一张"), lb.ix > 0, |e, _, cx| e.lb_go(-1, cx)))
                    .child(label(format!("{}/{}", lb.ix + 1, n), 0.))
                    .child(tool("lb-next", "chevron-right", crate::l10n::text("下一张"), lb.ix + 1 < n, |e, _, cx| e.lb_go(1, cx)))
                    .child(sep())
            })
            .child(tool("lb-out", "zoom-out", crate::l10n::text("缩小"), lb.scale > 0.1 + 1e-4, |e, _, cx| e.lb_zoom(1. / 1.15, cx)))
            .child(label(format!("{}%", (lb.scale * 100.).round() as i32), 40.))
            .child(tool("lb-in", "zoom-in", crate::l10n::text("放大"), lb.scale < 5. - 1e-4, |e, _, cx| e.lb_zoom(1.15, cx)))
            .child(if fitted {
                tool("lb-size", "fit-page", crate::l10n::text("适应页面"), true, |e, _, cx| e.lb_toggle(cx))
            } else {
                tool("lb-size", "one-to-one", crate::l10n::text("原始尺寸"), true, |e, _, cx| e.lb_toggle(cx))
            })
            .child(sep())
            .when(lb.diagram.is_none(), |d| d.child(tool("lb-rotate", "rotate-ccw-square", crate::l10n::text("旋转"), true, |e, _, cx| e.lb_rotate(cx))))
            .child(tool("lb-download", "download", crate::l10n::text("下载"), true, |e, _, cx| e.lb_download(cx)));
        // Touch: fingers zoom; the pill keeps to pointers.
        let pill = div().absolute().bottom(px(20.)).left_0().w(px(vw)).flex().justify_center().opacity(if touch { 0. } else { chrome }).when(!touch, |d| d.child(pill));

        let layer = div()
            .id("lightbox")
            .key_context("Lightbox")
            .track_focus(&self.img.lb_focus)
            .occlude()
            .relative()
            .w(px(vw))
            .h(px(vh))
            .bg(theme::rgbaf(0, 0, 0, backdrop))
            .opacity(fade)
            .on_pinch(cx.listener(|e, ev: &PinchEvent, window, cx| {
                cx.stop_propagation();
                if crate::design::touch() { e.lb_pinch(ev, cx) }
                else if ev.delta != 0. { e.lb_zoom_at(1. + ev.delta, ev.position, window, cx) }
            }))
            .on_action(cx.listener(|e, _: &LbClose, window, cx| e.close_lightbox(window, cx)))
            .on_action(cx.listener(|e, _: &LbPrev, _, cx| e.lb_go(-1, cx)))
            .on_action(cx.listener(|e, _: &LbNext, _, cx| e.lb_go(1, cx)))
            .on_action(cx.listener(|e, _: &LbZoomIn, _, cx| e.lb_zoom(1.15, cx)))
            .on_action(cx.listener(|e, _: &LbZoomOut, _, cx| e.lb_zoom(1. / 1.15, cx)))
            .on_action(cx.listener(|e, _: &LbToggle, _, cx| e.lb_toggle(cx)))
            .on_action(cx.listener(|e, _: &LbFit, _, cx| {
                e.lb_fit();
                if let Some(lb) = &mut e.img.lightbox {
                    lb.orig = false;
                }
                cx.notify();
            }))
            .on_action(cx.listener(|e, _: &LbRotate, _, cx| e.lb_rotate(cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|e, ev: &MouseDownEvent, _, cx| {
                    // Touch: a double tap zooms in and back; a single one leaves the picture be.
                    if crate::design::touch() { if ev.click_count == 2 { e.lb_toggle(cx); } return }
                    // The second click of the double click that opened the viewer leaves it open
                    // (a click closes it on release).
                    if ev.click_count >= 2 { return }
                    if let Some(lb) = &mut e.img.lightbox {
                        lb.press = Some((ev.position, lb.tx, lb.ty));
                        lb.moved = false;
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|e, ev: &MouseMoveEvent, _, cx| {
                e.lb_show_chrome(cx);
                let can_drag = e.lb_size().zip(e.img.lightbox.as_ref()).is_some_and(|((w, h), lb)| w * lb.scale > lb.vp.0 + 0.5 || h * lb.scale > lb.vp.1 + 0.5);
                let Some(lb) = &mut e.img.lightbox else { return };
                let Some((from, tx, ty)) = lb.press else { return };
                if ev.pressed_button != Some(MouseButton::Left) {
                    lb.press = None;
                    return cx.notify();
                }
                let d = ev.position - from;
                if f32::from(d.x).hypot(f32::from(d.y)) > 5. {
                    lb.moved = true;
                }
                if can_drag {
                    lb.tx = tx + f32::from(d.x);
                    lb.ty = ty + f32::from(d.y);
                    e.lb_clamp();
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|e, _: &MouseUpEvent, window, cx| {
                    let Some(lb) = &mut e.img.lightbox else { return };
                    // A click without a drag, on the image or around it, closes.
                    if lb.press.take().is_some() && !lb.moved {
                        e.close_lightbox(window, cx);
                    }
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(|e, ev: &ScrollEvent, window, cx| {
                if ev.source == ScrollSource::Touch && crate::design::touch() { return e.lb_touch_pan(ev, window, cx) }
                let (dx, dy, lines) = match ev.delta {
                    ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y), false),
                    ScrollDelta::Lines(l) => (l.x, l.y, true),
                };
                // A mouse wheel (it turns in lines) zooms, about the pointer, as Feishu's and the
                // system's photo viewers do; a trackpad's two fingers still move a zoomed picture.
                if lines && !ev.modifiers.shift && dy != 0. {
                    return e.lb_zoom_at(1.15f32.powf(dy.clamp(-4., 4.)), ev.position, window, cx);
                }
                let (dx, dy) = if lines { (dx * 150., dy * 150.) } else { (dx, dy) };
                if ev.modifiers.control || ev.modifiers.platform {
                    let f = 1. + dy.abs() / if ev.modifiers.control { 100. } else { 400. };
                    e.lb_zoom(if dy > 0. { f } else { 1. / f }, cx);
                } else if let Some(lb) = &mut e.img.lightbox {
                    lb.tx += 3. * dx;
                    lb.ty += 3. * dy;
                    e.lb_clamp();
                    cx.notify();
                }
            }))
            .child(pic)
            .child(close)
            .child(pill);
        let _ = window;
        Some(deferred(anchored().position_mode(AnchoredPositionMode::Window).position(point(px(0.), px(0.))).child(layer)).with_priority(crate::design::layer::VIEWER).into_any_element())
    }

    // ---- toast

    /// The error toast (image-spec, paste and link failures).
    pub(super) fn toast(&mut self, msg: &str, cx: &mut Context<Self>) {
        self.toast_kind(ToastKind::Error, msg, cx);
    }

    pub(super) fn toast_kind(&mut self, kind: ToastKind, msg: &str, cx: &mut Context<Self>) {
        self.toast_with(crate::design::Toast::new(kind, msg.to_string()), cx);
    }

    /// A toast with a description or an action, in front of the window's stack.
    pub(super) fn toast_with(&mut self, t: crate::design::Toast, cx: &mut Context<Self>) {
        crate::design::toast::show(self.img.window, t, cx);
    }

    // ---- inserting

    /// Dragged files over the page: the drop line follows the pointer.
    pub(super) fn file_drag_move(&mut self, ev: &DragMoveEvent<ExternalPaths>, _: &mut Window, cx: &mut Context<Self>) {
        let p = ev.event.position;
        let paths = ev.drag(cx).paths().to_vec();
        self.file_drag_over(p, &paths, ev.bounds.contains(&p), cx);
    }

    /// `file_drag_move` at `p`, `inside` the page.
    pub fn file_drag_over(&mut self, p: Point<Pixels>, paths: &[PathBuf], inside: bool, cx: &mut Context<Self>) {
        // (over a section or a day under the page: that one's to take)
        let under = inside && self.under_page(p);
        self.file_drag_under(under.then_some(p), paths, cx);
        let inside = inside && !under;
        let slot = if inside && let [path] = paths && super::html_preview::html_path(path) {
            self.block_bounds.borrow().iter().find_map(|(&id, bounds)| {
                (bounds.contains(&p) && matches!(self.core.kind_of(id), Some(BlockKind::Html(s)) if s.source.is_empty())).then_some(id)
            })
        } else { None };
        if slot != self.img.html_drop { self.img.html_drop = slot; cx.notify(); }
        if slot.is_some() { self.img.file_drop = None; return }
        // Pictures only: beside a picture, to make a row with it.
        let pics = !paths.is_empty() && paths.iter().all(|f| is_image_name(f));
        let side = (pics && inside).then(|| self.picture_side_at(p)).flatten();
        let d = match side {
            Some((t, before, line)) => Some((t, DropPlace::After, line, Some(before))),
            None if inside => self.file_drop_at(p).map(|(t, pl, l)| (t, pl, l, None)),
            None => None,
        };
        if d != self.img.file_drop {
            self.img.file_drop = d;
            cx.notify();
        }
    }

    pub(super) fn file_drop_line(&self) -> Option<AnyElement> {
        let (_, _, l, side) = self.img.file_drop?;
        let o = self.content_origin.get();
        // The drop indicator: a 2pt accent line, its ends rounded; upright beside a picture.
        let h = if side.is_some() { l.size.height } else { px(2.) };
        Some(div().absolute().left(l.left() - o.x).top(l.top() - o.y).w(l.size.width).h(h).rounded(px(1.)).bg(Theme::primary()).into_any_element())
    }

    pub(super) fn drop_files(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_file_paths(paths.paths(), window, cx)
    }

    /// `drop_files` of these paths, where the last `file_drag_over` put the drop.
    pub fn drop_file_paths(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        if let Some((p, over)) = self.img.file_under.take() {
            let at = over.and_then(|e| e.update(cx, |e, cx| { cx.notify(); e.img.file_drop.take() })).map(|d| (d.0, d.1));
            return self.drop_under(p, at, paths, window, cx)
        }
        if let Some(id) = self.img.html_drop.take() && let [path] = paths && super::html_preview::html_path(path) {
            return self.load_html(path.clone(), Some(id), window, cx)
        }
        let drop = self.img.file_drop.take();
        let side = drop.and_then(|d| d.3);
        let target = drop.map(|(t, p, _, _)| (t, p)).or_else(|| self.caret_drop());
        self.insert_files(paths, target, side, window, cx);
    }

    /// A new picture (dropped, pasted or picked) takes 设置 › 编辑 › 插入图片的默认宽度: its own
    /// size (no wider than the page), or 25 / 50 / 75 / 100% of the page's width; and 插入图片的对齐方式.
    pub(super) fn size_new_image(&self, b: &mut Block) {
        if !matches!(b.kind, BlockKind::Image { .. }) { return }
        // 插入图片的对齐方式 (#606): centred unless set to the left.
        if crate::prefs::prefs().image_align == "left" { b.align = Align::Left }
        let BlockKind::Image { width, share, .. } = &mut b.kind else { return };
        let page = self.content_width();
        let part = match crate::prefs::prefs().image_width.as_str() { "25" => 0.25, "half" | "50" => 0.5, "75" => 0.75, "fit" | "100" => 1., _ => return };
        // a share of the page (as 25 / 50 / 75 / 100% on its bar), so it shows so on every device
        *width = Some((page * part).round());
        *share = Some(part);
    }

    /// Pictures inserted together (#603) — picked, dropped or pasted at once — as a small gallery:
    /// rows of three side by side, each opening in the viewer, whose ← → go through them all.
    /// Not inside a column (no grid goes there) nor in a Markdown file (it keeps no columns).
    pub(super) fn gallery(&self, blocks: Vec<Block>, at: Option<BlockId>) -> Vec<Block> {
        let pictures = blocks.iter().filter(|b| matches!(b.kind, BlockKind::Image { .. })).count();
        if pictures < 2 || pictures != blocks.len() || self.markdown || at.is_some_and(|t| self.core.in_columns(t)) { return blocks }
        fdl_core::editor::core::picture_rows(blocks, 3)
    }

    /// The picture whose left or right edge `p` is at, the side (true: left) and the upright line:
    /// pictures dropped there make a row with it.
    fn picture_side_at(&self, p: Point<Pixels>) -> Option<(BlockId, bool, Bounds<Pixels>)> {
        if !self.list.viewport_bounds().contains(&p) { return None }
        self.img.boxes.borrow().iter().find_map(|(&target, b)| {
            if !self.core.takes_images_beside(target) { return None }
            let edge = b.size.width * 0.25;
            let mid = p.y > b.top() + b.size.height * 0.2 && p.y < b.bottom() - b.size.height * 0.2;
            let left = p.x >= b.left() - px(24.) && p.x <= b.left() + edge;
            let right = p.x >= b.right() - edge && p.x <= b.right() + px(24.);
            (mid && (left || right)).then(|| {
                let x = if left { b.left() - px(4.) } else { b.right() + px(2.) };
                (target, left, Bounds::from_corners(point(x, b.top()), point(x + px(2.), b.bottom())))
            })
        })
    }

    /// Where files go without a drop line: after the caret's block (before the first, from the title).
    pub(super) fn caret_drop(&self) -> Option<(BlockId, DropPlace)> {
        let h = self.core.sel.head.block;
        match self.core.doc.blocks.first() {
            Some(first) if h == TITLE => Some((first.id, DropPlace::Before)),
            _ if self.core.block(h).is_some() => Some((h, DropPlace::After)),
            _ => self.core.doc.blocks.last().map(|b| (b.id, DropPlace::After)),
        }
    }

    /// Files dropped or pasted, at `target`: pictures become image blocks, anything else an attachment after them.
    /// `side`: beside the target picture (true: on its left), the pictures in a row with it.
    pub(super) fn insert_files(&mut self, paths: &[PathBuf], target: Option<(BlockId, DropPlace)>, side: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        // A vault's page: any file, where the vault keeps them (attach.rs).
        if let Some(to) = self.attachments(cx) { return self.attach(to, paths.iter().cloned().map(super::attach::Given::File).collect(), target, window, cx) }
        let dir = self.files_dir(cx);
        let (pics, others): (Vec<&PathBuf>, Vec<&PathBuf>) = paths.iter().partition(|p| {
            let ext = p.extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
            takes(&ext)
        });
        let mut blocks = vec![];
        let mut err = None;
        for p in pics {
            match image_block_from_file_in(&dir, p) {
                Ok(b) => blocks.push(b),
                Err(e) => err = Some(e),
            }
        }
        if let Some(e) = err {
            self.toast(e, cx);
        }
        if !others.is_empty() {
            let after = blocks.last().map(|b| (b.id, DropPlace::After)).or(target);
            self.import_files(others.into_iter().cloned().collect(), after, window, cx);
        }
        for b in &mut blocks { self.size_new_image(b) }
        let Some(last) = blocks.last().map(|b| b.id) else { return cx.notify() };
        #[cfg(not(any(mobile, target_family = "wasm")))]
        let upload = self.new_uploads(&blocks);
        let beside = match (target, side) {
            (Some((t, _)), Some(before)) if self.core.takes_images_beside(t) => Some((t, before)),
            _ => None,
        };
        if beside.is_none() { blocks = self.gallery(blocks, target.map(|(t, _)| t)) }
        match target {
            _ if let Some((t, before)) = beside && self.core.insert_images_beside(blocks.clone(), t, before) => {}
            Some((t, place)) => self.core.insert_blocks_at(blocks, t, place),
            None => {
                self.core.checkpoint(EditKind::Other);
                self.core.doc.blocks.extend(blocks);
            }
        }
        self.core.clear_block_sel();
        self.core.cell_sel = None;
        self.core.sel = Selection::caret(Pos::new(last, 0));
        #[cfg(not(any(mobile, target_family = "wasm")))]
        self.upload_new(upload, window, cx);
        window.focus(&self.focus, cx);
        self.changed(window, cx);
    }

    // ---- remote images

    /// Fetches queued remote images into the cache (`curl`, off the main thread).
    pub(super) fn start_downloads(&mut self, cx: &mut Context<Self>) {
        // A few at a time (#607): a long article pasted at once asked one image host for dozens of
        // pictures together, and those past what it allows failed. The rest start as these land.
        let busy = self.img.remote.borrow().values().filter(|s| **s == Remote::Pending).count();
        let queued: Vec<String> = self.img.remote.borrow().iter().filter(|(_, s)| **s == Remote::Queued).map(|(u, _)| u.clone()).take(MAX_DOWNLOADS.saturating_sub(busy)).collect();
        for url in queued {
            self.img.remote.borrow_mut().insert(url.clone(), Remote::Pending);
            let dest = self.img.remote_path(&url);
            let u = url.clone();
            let refs = referers(&u);
            let task = cx.background_executor().spawn(async move { fetch(&u, &dest, &refs, FETCH_FOR) });
            cx.spawn(async move |this, cx| {
                let ok = task.await;
                let _ = this.update(cx, |e, cx| {
                    if ok {
                        e.img.remote.borrow_mut().remove(&url);
                        e.adopt_remote(cx);
                    } else {
                        e.img.remote.borrow_mut().insert(url, Remote::Failed);
                    }
                    e.img.generation += 1;
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

/// Web images pasted this session (#220), with their copy in the assets
/// folder once made. Links like Feishu's expire within hours, so a pasted
/// one becomes an owned asset as soon as it is downloaded. Process-wide: the
/// document may be closed before the download lands, and is relinked the
/// next time an editor opens it.
static PASTED: std::sync::Mutex<Vec<(String, Option<PathBuf>)>> = std::sync::Mutex::new(Vec::new());

/// The page each pasted web picture was copied from (`clipboard::clipboard_source_url`), for its Referer.
static PAGES: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// Remembers `page` as where these pasted pictures came from.
pub(super) fn note_pasted_page(urls: &[String], page: Option<String>) {
    let Some(page) = page else { return };
    let mut pages = PAGES.lock().unwrap_or_else(|e| e.into_inner());
    for u in urls {
        pages.retain(|(x, _)| x != u);
        pages.push((u.clone(), page.clone()));
    }
}

/// The Referers a picture is fetched with, in turn (#626): the page it was copied from, else its own
/// site (`https://host/`: WordPress and 公众号-style hotlink guards take their own site), then none
/// (hosts that take only an empty one).
fn referers(url: &str) -> Vec<Option<String>> {
    let page = PAGES.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(u, _)| u == url).map(|(_, p)| p.clone());
    let site = url.split_once("://").and_then(|(scheme, rest)| {
        let host = rest.split(['/', '?', '#']).next().filter(|h| !h.is_empty())?;
        Some(format!("{scheme}://{host}/"))
    });
    let mut out: Vec<Option<String>> = vec![];
    for r in [page, site].into_iter().flatten() {
        if !out.contains(&Some(r.clone())) { out.push(Some(r)) }
    }
    out.push(None);
    out
}

impl Editor {
    /// Queues pasted web images for download now (not only once scrolled
    /// to) and adopts any already cached. With 网络图片 turned off they stay
    /// links; a failed download too.
    pub(super) fn adopt_pasted(&mut self, urls: Vec<String>, cx: &mut Context<Self>) {
        if urls.is_empty() || !crate::prefs::prefs().remote_images { return }
        {
            let mut pasted = PASTED.lock().unwrap_or_else(|e| e.into_inner());
            for url in urls {
                self.img.remote.borrow_mut().entry(url.clone()).or_insert(Remote::Queued);
                if !pasted.iter().any(|(u, _)| *u == url) { pasted.push((url, None)); }
            }
        }
        self.adopt_remote(cx);
        // Queued downloads start on the next frame.
        cx.notify();
    }

    /// Where this page's new pictures and attachments go: beside it or in the top-level folder's
    /// `.assets/` (设置 › 文档库 › 图片存放位置; `Store::assets_dir_for`), asked as they come in.
    pub(crate) fn files_dir(&self, cx: &App) -> PathBuf {
        cx.try_global::<crate::shared_store::SharedStore>().map_or_else(Store::assets_dir, |s| s.assets_dir_for(&self.doc_id))
    }

    /// Pictures and attachments pasted from another page (`blocks`) that are in that page's own
    /// folder (`周报.assets/`), copied into this one's, so each page keeps what it shows.
    pub(crate) fn adopt_pasted_files(&self, blocks: &mut Vec<Block>, cx: &App) {
        if let Some(s) = cx.try_global::<crate::shared_store::SharedStore>() { s.adopt_files(&self.doc_id, blocks); }
    }

    /// Points this document's pasted web images at their downloaded copies,
    /// copying a download into the assets folder the first time (not an undo
    /// step: the undo history is relinked too). Saves like any other edit.
    pub fn adopt_remote(&mut self, cx: &mut Context<Self>) {
        if self.read_only { return }
        let mut pasted = PASTED.lock().unwrap_or_else(|e| e.into_inner());
        if pasted.is_empty() { return }
        let mut srcs = std::collections::HashSet::new();
        self.core.doc.for_each_block(|b| if let BlockKind::Image { src, .. } = &b.kind && src.starts_with("http") { srcs.insert(src.clone()); });
        let mut changed = false;
        let dir = self.files_dir(cx);
        pasted.retain_mut(|(url, copy)| {
            if !srcs.contains(url.as_str()) { return true }
            if copy.is_none() {
                let Some(cached) = cached_remote(url) else { return true };
                // Not an image we can keep (too big, odd format): it stays a link.
                let Some(p) = adopt_file(&cached, &dir) else { return false };
                *copy = Some(p);
            }
            let to = copy.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
            changed |= self.core.relink_image(url, &to);
            true
        });
        drop(pasted);
        // Right after a paste the caller's `changed()` reports it.
        if changed && !self.core.dirty {
            cx.emit(EditorEvent::Changed);
            cx.notify();
        }
    }
}

/// The `http(s)` image sources among pasted blocks, for `adopt_pasted`.
pub(super) fn pasted_remote(blocks: &[Block]) -> Vec<String> {
    let mut out = vec![];
    remote_srcs(blocks, &mut out);
    out
}

fn remote_srcs(blocks: &[Block], out: &mut Vec<String>) {
    for b in blocks {
        remote_srcs(&b.children, out);
        if let BlockKind::Table(t) = &b.kind {
            for cell in t.rows.iter().flatten() { remote_srcs(&cell.blocks, out); }
        }
        if let BlockKind::Image { src, .. } = &b.kind
            && (src.starts_with("http://") || src.starts_with("https://")) && !out.contains(src) {
            out.push(src.clone());
        }
    }
}

/// Bytes that begin as an SVG document does (after any XML declaration, doctype or comment).
fn looks_svg(bytes: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]);
    let head = head.trim_start_matches('\u{feff}').trim_start();
    head.starts_with("<svg") || (head.starts_with('<') && head.contains("<svg"))
}

/// A downloaded remote image (no extension in the cache) as a new asset.
fn adopt_file(cached: &Path, dir: &Path) -> Option<PathBuf> {
    let bytes = fdl_core::vfs::read(cached).ok()?;
    if looks_svg(&bytes) { return store_image_in(dir, &bytes, "svg", None).ok() }
    let ext = match image::guess_format(&bytes).ok()? {
        image::ImageFormat::Png => "png",
        image::ImageFormat::Jpeg => "jpg",
        image::ImageFormat::Gif => "gif",
        image::ImageFormat::WebP => "webp",
        image::ImageFormat::Bmp => "bmp",
        _ => return None,
    };
    store_image_in(dir, &bytes, ext, None).ok()
}

/// Some image hosts refuse requests that don't look like a browser — 知乎's
/// zhimg.com answers `curl/8.x` with 403 before it even looks at the path — so
/// the fetch goes out with a browser's User-Agent.
/// Remote pictures fetched at once; the others wait their turn.
const MAX_DOWNLOADS: usize = 4;

const BROWSER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

/// The longest one picture takes, every Referer and retry together (#683): each try had a minute of its own, and
/// curl waits as long as a busy host's Retry-After says, so a few pictures spun on and the rest waited behind them.
/// Past it a picture is 加载失败, with its 重试.
const FETCH_FOR: std::time::Duration = std::time::Duration::from_secs(90);

/// `url` into `dest`, with each of `refs` in turn until one works or `within` is over.
fn fetch(url: &str, dest: &Path, refs: &[Option<String>], within: std::time::Duration) -> bool {
    let until = Instant::now() + within;
    if !cfg!(target_os = "ios") && refs.iter().any(|r| Instant::now() < until && download(url, dest, r.as_deref(), until)) { return true }
    // (#756: curl can fail where the browser didn't — missing on an older Windows 10, Schannel unable to
    // check a certificate's revocation, the system proxy it doesn't read — so in-process once more)
    refs.iter().any(|r| Instant::now() < until && download_before(url, dest, r.as_deref(), until))
}

/// Fetch without curl (the only path on iOS), using the platform's HTTP client.
#[cfg(not(target_family = "wasm"))]
fn download_before(url: &str, dest: &Path, referer: Option<&str>, until: Instant) -> bool {
    if !url.starts_with("https://") { return false }
    let Some(dir) = dest.parent() else { return false };
    let Some(assets) = dir.parent() else { return false };
    if !assets.fs_symlink_metadata().is_ok_and(|m| m.is_dir())
        || fdl_core::vfs::create_dir_all(dir).is_err() || !dir.fs_symlink_metadata().is_ok_and(|m| m.is_dir()) { return false }
    let mut headers = vec![("User-Agent".to_string(), BROWSER_UA.to_string()), ("Accept".to_string(), "image/avif,image/webp,image/png,image/*,*/*;q=0.8".to_string())];
    if let Some(r) = referer { headers.push(("Referer".into(), r.into())) }
    #[cfg(target_os = "ios")]
    let Ok(res) = ({
        static IMAGES: std::sync::OnceLock<crate::url_session::NsHttp> = std::sync::OnceLock::new();
        let req = fdl_core::remote::Request { method: "GET".into(), url: url.into(), headers, body: None };
        IMAGES.get_or_init(crate::url_session::NsHttp::new).send_before(req, Some(until))
    }) else { return false };
    #[cfg(not(target_os = "ios"))]
    let Ok(res) = fdl_core::remote::UreqHttp::new(None).get_before(url, headers, until) else { return false };
    if !(200..300).contains(&res.status) || !downloaded_picture(&res.body) { return false }
    let tmp = dest.with_extension(format!("{}.part", uuid::Uuid::new_v4()));
    let ok = fdl_core::vfs::write(&tmp, &res.body).is_ok() && fdl_core::vfs::rename(&tmp, dest).is_ok();
    if !ok { let _ = fdl_core::vfs::remove_file(&tmp); }
    ok
}

#[cfg(target_family = "wasm")]
fn download_before(_: &str, _: &Path, _: Option<&str>, _: Instant) -> bool { false }

#[cfg(test)]
fn download_in_process(url: &str, dest: &Path, referer: Option<&str>) -> bool {
    download_before(url, dest, referer, Instant::now() + FETCH_FOR)
}

/// Bytes that read as a picture we show: a size from the header, or an SVG with one.
#[cfg(not(target_family = "wasm"))]
fn downloaded_picture(b: &[u8]) -> bool {
    image::ImageReader::new(std::io::Cursor::new(b)).with_guessed_format().ok().and_then(|r| r.into_dimensions().ok()).is_some()
        || looks_svg(b) && svg_size(b).is_some()
}

/// Waits for `child`, ended once `until` is past; whether it did its work.
fn finished(mut child: std::process::Child, until: Instant) -> bool {
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if Instant::now() < until => std::thread::sleep(std::time::Duration::from_millis(40)),
            _ => { let _ = child.kill(); let _ = child.wait(); return false }
        }
    }
}

fn download(url: &str, dest: &Path, referer: Option<&str>, until: Instant) -> bool {
    let Some(dir) = dest.parent() else { return false };
    let Some(assets) = dir.parent() else { return false };
    if !assets.fs_symlink_metadata().is_ok_and(|m| m.is_dir())
        || fdl_core::vfs::create_dir_all(dir).is_err() || !dir.fs_symlink_metadata().is_ok_and(|m| m.is_dir()) { return false; }
    let tmp = dest.with_extension(format!("{}.part", uuid::Uuid::new_v4()));
    let Ok(file) = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) else { return false };
    let mut curl = std::process::Command::new("curl");
    curl.args(["-q", "-gfsSL", "--proto", "=http,https", "--proto-redir", "=http,https", "--connect-timeout", "15", "--max-time", "60", "--speed-time", "20", "--speed-limit", "1", "--retry", "2", "--retry-delay", "1", "-A", BROWSER_UA])
        .args(referer.map(|r| ["-e", r]).into_iter().flatten())
        // (Schannel fails the whole fetch when it can't reach a certificate's revocation server; a browser goes on, #756)
        .args(cfg!(target_os = "windows").then_some("--ssl-no-revoke"))
        .arg("--")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(file)
        .stderr(std::process::Stdio::null());
    // No console window flashing up on Windows (#415).
    #[cfg(target_os = "windows")]
    { use std::os::windows::process::CommandExt; curl.creation_flags(0x0800_0000); }
    let fetched = curl.spawn().is_ok_and(|c| finished(c, until));
    drop(curl);
    let ok = fetched
        && (image::ImageReader::open(&tmp).ok().and_then(|r| r.with_guessed_format().ok()).and_then(|r| r.into_dimensions().ok()).is_some()
            || fdl_core::vfs::read(&tmp).is_ok_and(|b| looks_svg(&b) && svg_size(&b).is_some()))
        && fdl_core::vfs::rename(&tmp, dest).is_ok();
    if !ok {
        let _ = fdl_core::vfs::remove_file(&tmp);
    }
    ok
}

/// Crops and turns the image `rot` quarter turns counter-clockwise (BGRA).
fn decode_rotated(path: &Path, crop: [f32; 4], rot: u8) -> Option<Arc<RenderImage>> {
    let im = decode_shown(path)?;
    let (w, h) = (im.width() as f32, im.height() as f32);
    let im = if crop == FULL {
        im
    } else {
        let (x, y) = ((crop[0] * w).round() as u32, (crop[1] * h).round() as u32);
        im.crop_imm(x, y, (((crop[2] - crop[0]) * w).round() as u32).max(1), (((crop[3] - crop[1]) * h).round() as u32).max(1))
    };
    let im = match rot {
        1 => im.rotate270(),
        2 => im.rotate180(),
        3 => im.rotate90(),
        _ => im,
    };
    let mut buf = im.into_rgba8();
    for px in buf.pixels_mut() {
        px.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
}

/// A new image block for pasted or picked bytes, stored in the assets
/// folder (format, size and pixel checks on upload).
pub(super) fn image_block_from(assets: &Path, bytes: &[u8], ext: &str) -> Result<Block, &'static str> { image_block_named(assets, bytes, ext, None) }

/// `image_block_from` for a file that has a name of its own, which its copy keeps.
/// The picture copied into `assets`, as an image block.
fn image_block_named(assets: &Path, bytes: &[u8], ext: &str, name: Option<&str>) -> Result<Block, &'static str> {
    let path = store_image_in(assets, bytes, ext, name)?;
    // An SVG's PNG is drawn at twice its size or more: shown at the SVG's own width.
    let width = if is_svg_ext(&ext.to_ascii_lowercase()) { svg_size(bytes).map(|(w, _)| w.round()) } else { None };
    let mut b = Block::new(
        BlockKind::Image { src_kind: "src".into(), src: path.to_string_lossy().to_string(), width, height: None, caption: None, crop: None, share: None },
        RichText::default(),
    );
    b.align = Align::Center;
    Ok(b)
}

/// A picked or dropped picture file, copied into `assets` (`Editor::files_dir`), as an image block.
pub(crate) fn image_block_from_file_in(assets: &Path, p: &Path) -> Result<Block, &'static str> {
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
    if !p.fs_is_file() || !takes(&ext) {
        return Err(BAD_FORMAT);
    }
    if fdl_core::vfs::metadata(p).map(|m| m.len()).unwrap_or(0) > MAX_BYTES {
        return Err(TOO_BIG);
    }
    let bytes = fdl_core::vfs::read(p).map_err(|_| BAD_DIMS)?;
    let b = image_block_named(assets, &bytes, &ext, p.file_stem().and_then(|s| s.to_str()))?;
    // The copy in the assets keeps the picture's change time, as a copy in the Finder does.
    if let (BlockKind::Image { src, .. }, Some((_, changed))) = (&b.kind, fdl_core::vfs::file_times(p)) { let _ = fdl_core::vfs::set_modified(Path::new(src), changed); }
    Ok(b)
}

/// One line of pasted text that is nothing but a local image file path
/// (`file://` counts): the file to take in, if it is really an image
/// that exists. WeChat puts such a line in the pasteboard instead of
/// image data (#252).
pub(crate) fn local_image_path(line: &str) -> Option<PathBuf> {
    let p = local_file(line.trim())?;
    is_local_image_file(&p).then_some(p)
}

/// The file a picture's source names on this computer, if it is an absolute
/// path: `/…`, Windows' `C:\…`, `C:/…` or `\\server\…`, or a `file://` URL
/// (`file:///C:/…` on Windows). None for a URL, `data:` or a relative path.
pub(crate) fn local_file(src: &str) -> Option<PathBuf> {
    // `file://…?lastModify=…` (Obsidian, Typora): the file without the query.
    if let Some(p) = fdl_core::paths::file_url(src) { return p.fs_is_absolute().then_some(p) }
    let p = Path::new(src);
    (p.fs_is_absolute() && !src.contains("://")).then(|| p.to_path_buf())
}

/// File name of a remote image's download in `assets/remote`.
pub(crate) fn remote_name(url: &str) -> String {
    let mut h = rustc_hash::FxHasher::default();
    url.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// The downloaded copy of a remote image, if it has been fetched.
pub fn cached_remote(url: &str) -> Option<PathBuf> {
    Some(Store::assets_dir().join("remote").join(remote_name(url))).filter(|p| p.fs_is_file())
}

/// Pasted HTML images: `data:` URIs and local files become owned assets in `assets`
/// (`Editor::files_dir`, an import's library's); unreadable ones are dropped. Remote images stay remote.
pub(crate) fn localize_images_in(assets: &Path, blocks: &mut Vec<Block>) {
    use base64::Engine;
    blocks.retain_mut(|b| {
        localize_images_in(assets, &mut b.children);
        if let BlockKind::Table(t) = &mut b.kind {
            for cell in t.rows.iter_mut().flatten() {
                localize_images_in(assets, &mut cell.blocks);
                if cell.blocks.is_empty() && !cell.is_covered() {
                    cell.blocks.push(Block::text(""));
                }
            }
        }
        let BlockKind::Image { src, .. } = &b.kind else { return true };
        let local = if let Some(data) = src.strip_prefix("data:image/") {
            let Some((head, payload)) = data.split_once(',') else { return false };
            let ext = head.split(';').next().unwrap_or_default().replace("jpeg", "jpg");
            let bytes = if head.contains(";base64") || !is_svg_ext(&ext) {
                let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(payload.trim()) else { return false };
                bytes
            } else {
                // `data:image/svg+xml,%3Csvg…` / `;utf8,<svg…`: the SVG written out.
                fdl_core::paste::percent_decode_str(payload).into_bytes()
            };
            image_block_named(assets, &bytes, &ext, None)
        } else if fdl_core::paths::blocked_share(src) {
            // On a server a page or note names (Windows): its place, not asked for until 点击加载.
            return true;
        } else if let Some(file) = local_file(src) {
            // Any absolute path, Windows' `C:\…` too: never left pointing at the folder it came from.
            image_block_from_file_in(assets, &file)
        } else {
            return true;
        };
        // The copy keeps the width and caption the page gave the picture (`<img width>`, `![[a.png|300]]`).
        let (old_width, old_caption) = match &b.kind { BlockKind::Image { width, caption, .. } => (*width, caption.clone()), _ => (None, None) };
        match local {
            Ok(n) => {
                b.kind = n.kind;
                if let BlockKind::Image { width, height, caption, .. } = &mut b.kind {
                    if old_width.is_some() { (*width, *height) = (old_width, None); }
                    if old_caption.is_some() { *caption = old_caption; }
                }
                true
            }
            Err(_) => false,
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{cap, clipboard_image_data, decode_kept, decode_png, image_block_from_file_in, image_block_named, is_image_name, is_local_image_file, is_svg_text, local_file, local_image_path, localize_images_in, looks_svg, pasted_remote, BAD_DIMS};
    use crate::model::{Block, BlockKind, RichText};
    use gpui::ImageFormat;

    /// A photo's own small copy is found in its Exif data, turned with it, and let alone when it is another shape.
    #[test]
    fn a_photo_shows_its_own_small_copy_first() {
        let jpeg = |w: u32, h: u32| { let mut out = vec![]; jpeg_encoder_like(w, h, &mut out); out };
        // a baseline grey JPEG by hand: one quantiser, one DC and one AC table, every block empty
        fn jpeg_encoder_like(w: u32, h: u32, out: &mut Vec<u8>) {
            out.extend([0xFF, 0xD8, 0xFF, 0xDB, 0, 67, 0]); out.extend([1u8; 64]);
            out.extend([0xFF, 0xC0, 0, 11, 8, (h >> 8) as u8, h as u8, (w >> 8) as u8, w as u8, 1, 1, 0x11, 0]);
            for class in [0x00u8, 0x10] { out.extend([0xFF, 0xC4, 0, 20, class, 1]); out.extend([0u8; 15]); out.push(0); }
            out.extend([0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 63, 0]);
            // two zero bits a block
            let blocks = (w.div_ceil(8) * h.div_ceil(8)) as usize;
            let (full, rest) = (blocks / 4, blocks % 4);
            out.extend(std::iter::repeat_n(0u8, full));
            if rest > 0 { out.push(0xFFu8 >> (rest * 2)); }
            out.extend([0xFF, 0xD9]);
        }
        // Exif: the first directory holds the orientation, the second points at the copy
        let photo = |(w, h): (u32, u32), thumb: &[u8], turn: u8| {
            let mut t: Vec<u8> = b"MM\0*".to_vec();
            t.extend(8u32.to_be_bytes());
            t.extend([0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, turn, 0, 0]);
            t.extend(26u32.to_be_bytes());
            t.extend([0, 2, 0x02, 0x01, 0, 4, 0, 0, 0, 1]); t.extend(56u32.to_be_bytes());
            t.extend([0x02, 0x02, 0, 4, 0, 0, 0, 1]); t.extend((thumb.len() as u32).to_be_bytes());
            t.extend(0u32.to_be_bytes());
            assert_eq!(t.len(), 56);
            t.extend(thumb);
            let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
            out.extend(((t.len() + 8) as u16).to_be_bytes()); out.extend(b"Exif\0\0"); out.extend(&t);
            out.extend(&jpeg(w, h)[2..]);
            out
        };
        let dir = fdl_core::vfs::TestDir::new("camera-thumb");
        let p = dir.join("a.jpg");
        let size = |b: Vec<u8>| { std::fs::write(&p, b).unwrap(); super::camera_thumb(&p).map(|im| (im.width(), im.height())) };
        assert_eq!(size(photo((800, 600), &jpeg(160, 120), 1)), Some((160, 120)));
        assert_eq!(size(photo((800, 600), &jpeg(160, 120), 6)), Some((120, 160)), "turned with the photo");
        assert_eq!(size(photo((900, 600), &jpeg(160, 120), 1)), None, "padded to another shape");
        assert_eq!(size(jpeg(800, 600)), None, "none kept");
        // a directory that points past the end
        let mut cut = photo((800, 600), &jpeg(160, 120), 1);
        cut.truncate(60);
        assert_eq!(size(cut), None);
    }

    /// #683: a host that never answers, or says to come back in ten minutes, fails in time; nothing is left behind.
    #[test]
    fn a_picture_that_never_comes_fails_in_time() {
        use std::io::{Read, Write};
        for reply in ["", "HTTP/1.1 503 Busy\r\nRetry-After: 600\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"] {
            let host = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/a.png", host.local_addr().unwrap());
            std::thread::spawn(move || {
                let mut held = vec![];
                for c in host.incoming().flatten() {
                    let mut c = c;
                    let _ = c.read(&mut [0; 1024]);
                    let _ = c.write_all(reply.as_bytes());
                    if reply.is_empty() { held.push(c) }
                }
            });
            let dir = fdl_core::vfs::TestDir::new("quiet-fetch");
            let cache = dir.join("cache");
            let start = std::time::Instant::now();
            assert!(!super::fetch(&url, &cache.join("a.png"), &[Some("http://a.b/".into()), None], std::time::Duration::from_secs(2)));
            assert!(start.elapsed() < std::time::Duration::from_secs(10), "{:?}", start.elapsed());
            assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 0, "no part left");
        }
    }

    /// #756: the in-process fallback keeps only a picture, and takes no plain http.
    #[test]
    fn in_process_fetch_keeps_only_pictures() {
        let mut png = vec![];
        image::DynamicImage::new_rgba8(3, 2).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        assert!(super::downloaded_picture(&png));
        assert!(super::downloaded_picture(b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"4\"/>"));
        assert!(!super::downloaded_picture(b"<html><body>404 Not Found</body></html>"));
        let dir = fdl_core::vfs::TestDir::new("quiet-fetch-ip");
        assert!(!super::download_in_process("http://127.0.0.1:9/a.png", &dir.join("c/a"), None));
    }

    /// #674: an animated WebP keeps its frames and their times, shrunk like a still; a still one is one frame.
    #[test]
    fn animated_webps_keep_their_frames() {
        let still = |c: [u8; 4]| {
            let mut out = vec![];
            image::codecs::webp::WebPEncoder::new_lossless(&mut out).encode(&c.repeat(40 * 20), 40, 20, image::ExtendedColorType::Rgba8).unwrap();
            out
        };
        let (red, blue) = (still([255, 0, 0, 255]), still([0, 0, 255, 255]));
        let chunk = |name: &[u8; 4], data: &[u8]| { let mut c = name.to_vec(); c.extend((data.len() as u32).to_le_bytes()); c.extend(data); if data.len() % 2 == 1 { c.push(0) } c };
        let u24 = |n: u32| n.to_le_bytes()[..3].to_vec();
        // The still files' own image chunk (after RIFF, size, WEBP), framed.
        let frame = |f: &[u8], ms: u32| chunk(b"ANMF", &[u24(0), u24(0), u24(39), u24(19), u24(ms), vec![0], f[12..].to_vec()].concat());
        let body = [b"WEBP".to_vec(), chunk(b"VP8X", &[vec![0x12, 0, 0, 0], u24(39), u24(19)].concat()), chunk(b"ANIM", &[0; 6]), frame(&red, 80), frame(&blue, 200)].concat();
        let dir = fdl_core::vfs::TestDir::new("quiet-webp");
        let (moving, one) = (dir.join("a.webp"), dir.join("b.webp"));
        std::fs::write(&moving, chunk(b"RIFF", &body)).unwrap();
        std::fs::write(&one, &red).unwrap();
        for (cap, w) in [(0, 40), (10, 10)] {
            let im = decode_kept(&moving, cap).unwrap();
            assert_eq!((im.frame_count(), im.size(0).width.0), (2, w), "cap {cap}");
            assert_eq!([0, 1].map(|i| im.delay(i).numer_denom_ms().0 / im.delay(i).numer_denom_ms().1), [80, 200]);
            // BGRA (the decoder's blending may round a channel down by one)
            for (i, want) in [[0u8, 0, 255, 255], [255, 0, 0, 255]].iter().enumerate() { assert!(im.as_bytes(i).unwrap()[..4].iter().zip(want).all(|(a, b)| a.abs_diff(*b) <= 1), "frame {i}"); }
        }
        assert_eq!(decode_kept(&one, 0).unwrap().frame_count(), 1);
    }

    /// #648: an SVG file, a `data:` SVG written out or in base64, and SVG code become a PNG drawn
    /// sharp from it, shown at the SVG's own width; an empty one is refused.
    #[test]
    fn svg_pictures_come_in_as_sharp_pngs() {
        use base64::Engine;
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60" viewBox="0 0 120 60"><rect width="120" height="60" fill="#3b82f6"/><circle cx="30" cy="30" r="20" fill="#fff"/></svg>"##;
        let dir = fdl_core::vfs::TestDir::new("quiet-svg");
        let assets = dir.join(".assets");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("logo.svg");
        std::fs::write(&file, svg).unwrap();
        assert!(is_local_image_file(&file) && is_image_name(&file));
        let check = |b: &Block| {
            let BlockKind::Image { src, width, .. } = &b.kind else { panic!("not a picture") };
            assert!(src.ends_with(".png"), "{src}");
            assert_eq!(*width, Some(120.));
            let (w, h) = image::image_dimensions(src).unwrap();
            assert_eq!((w, h), (512, 256), "twice its size, at least 512 on the long side");
            let px = image::open(src).unwrap().to_rgba8();
            assert_eq!(px.get_pixel(2, 2).0, [0x3b, 0x82, 0xf6, 255]);
            assert_eq!(px.get_pixel(128, 128).0, [255, 255, 255, 255]);
        };
        check(&image_block_from_file_in(&assets, &file).unwrap());
        let percent = svg.replace('<', "%3C").replace('>', "%3E").replace('#', "%23").replace('"', "'");
        let b64 = base64::engine::general_purpose::STANDARD.encode(svg);
        for src in [format!("data:image/svg+xml,{percent}"), format!("data:image/svg+xml;utf8,{svg}").replace('#', "%23"), format!("data:image/svg+xml;base64,{b64}")] {
            let mut blocks = vec![Block::new(BlockKind::Image { src_kind: "src".into(), src, width: None, height: None, caption: None, crop: None, share: None }, RichText::default())];
            localize_images_in(&assets, &mut blocks);
            assert_eq!(blocks.len(), 1);
            check(&blocks[0]);
        }
        assert!(is_svg_text(&format!("<?xml version=\"1.0\"?>\n{svg}\n")));
        assert!(!is_svg_text("<svg> is how a picture starts"));
        check(&image_block_named(&assets, svg.as_bytes(), "svg", None).unwrap());
        assert!(looks_svg(format!("<?xml version=\"1.0\"?><!-- x -->{svg}").as_bytes()) && !looks_svg(b"\x89PNG"));
        assert!(image_block_named(&assets, br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#, "svg", None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #626: a pasted picture is fetched with the page it came from as the Referer, then its own site,
    /// then none; one the browser named no page for, its site then none.
    #[test]
    fn pasted_pictures_fetch_with_their_page_then_their_site() {
        let u = "https://www.gndown.com/wp-content/uploads/2025/06/df12507bdd3bb35.png".to_string();
        assert_eq!(super::referers(&u), [Some("https://www.gndown.com/".to_string()), None]);
        super::note_pasted_page(std::slice::from_ref(&u), Some("https://www.gndown.com/14712.html".into()));
        assert_eq!(super::referers(&u), [Some("https://www.gndown.com/14712.html".to_string()), Some("https://www.gndown.com/".to_string()), None]);
        assert_eq!(super::referers("http://a.b:8080?x=1"), [Some("http://a.b:8080/".to_string()), None]);
    }

    /// A missing picture's long path keeps its two ends; 在访达中显示 finds the nearest folder there (#544).
    #[test]
    fn image_path_cut_in_the_middle() {
        assert_eq!(super::cut_middle("abcdef", 6), "abcdef");
        assert_eq!(super::cut_middle("media/0123456789.png", 9), "media….png");
        assert_eq!(super::cut_middle("日本語のファイル名", 4), "日本…ル名");
        let dir = fdl_core::vfs::TestDir::new("img-nearest");
        std::fs::create_dir_all(dir.join("media")).unwrap();
        assert_eq!(super::nearest_dir(&dir.join("media").join("gone").join("x.png")), Some(dir.join("media")));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// #515: an 8×4 JPEG whose EXIF says turn 90° clockwise (a phone's portrait shot) shows 4×8, as
    /// its size for layout says too; its left half (blue) ends up on top.
    #[test]
    fn exif_orientation_turns_a_photo() {
        use base64::Engine;
        let jpeg = base64::engine::general_purpose::STANDARD.decode("/9j/4AAQSkZJRgABAQAAAQABAAD/4QAiRXhpZgAATU0AKgAAAAgAAQESAAMAAAABAAYAAAAAAAD/2wBDAAIBAQEBAQIBAQECAgICAgQDAgICAgUEBAMEBgUGBgYFBgYGBwkIBgcJBwYGCAsICQoKCgoKBggLDAsKDAkKCgr/2wBDAQICAgICAgUDAwUKBwYHCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgr/wAARCAAEAAgDASIAAhEBAxEB/8QAHwAAAQUBAQEBAQEAAAAAAAAAAAECAwQFBgcICQoL/8QAtRAAAgEDAwIEAwUFBAQAAAF9AQIDAAQRBRIhMUEGE1FhByJxFDKBkaEII0KxwRVS0fAkM2JyggkKFhcYGRolJicoKSo0NTY3ODk6Q0RFRkdISUpTVFVWV1hZWmNkZWZnaGlqc3R1dnd4eXqDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uHi4+Tl5ufo6erx8vP09fb3+Pn6/8QAHwEAAwEBAQEBAQEBAQAAAAAAAAECAwQFBgcICQoL/8QAtREAAgECBAQDBAcFBAQAAQJ3AAECAxEEBSExBhJBUQdhcRMiMoEIFEKRobHBCSMzUvAVYnLRChYkNOEl8RcYGRomJygpKjU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6goOEhYaHiImKkpOUlZaXmJmaoqOkpaanqKmqsrO0tba3uLm6wsPExcbHyMnK0tPU1dbX2Nna4uPk5ebn6Onq8vP09fb3+Pn6/9oADAMBAAIRAxEAPwD4D+Bf/MU/7Yf+1KKKKn6SX/J6c1/7gf8AqNRP7x8AP+TR5b/3G/8AUiqf/9k=").unwrap();
        assert_eq!(super::orientation_of(&jpeg), image::metadata::Orientation::Rotate90);
        assert_eq!(super::orientation_of(b"\x89PNG\r\n\x1a\n"), image::metadata::Orientation::NoTransforms);
        let dir = fdl_core::vfs::TestDir::new("exif-turn");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("portrait.jpg");
        std::fs::write(&path, &jpeg).unwrap();
        assert_eq!(super::shown_dims(&path), Some((4, 8)));
        for cap in [0, 6] {
            let (im, w, h) = super::shrunk(&path, cap).unwrap();
            assert_eq!((w, h), (4, 8), "cap {cap}");
            assert!(im.height() > im.width(), "cap {cap}: {}×{}", im.width(), im.height());
        }
        let shown = super::decode_shown(&path).unwrap().into_rgb8();
        assert_eq!((shown.width(), shown.height()), (4, 8));
        let (top, bottom) = (shown.get_pixel(1, 1), shown.get_pixel(1, 6));
        assert!(top[2] > top[0] && bottom[0] > bottom[2], "turned the wrong way: top {top:?} bottom {bottom:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn img(src: &str) -> Block {
        Block::new(BlockKind::Image { src_kind: "src".into(), src: src.into(), width: None, height: None, caption: None, crop: None, share: None }, RichText::default())
    }

    /// #220: pasted web images to fetch, nested ones too, each once; local and inline ones stay out.
    #[test]
    fn finds_pasted_remote_images() {
        let mut quote = Block::text("q");
        quote.children = vec![img("https://f.cn/a?code=1"), img("/tmp/x.png")];
        let blocks = vec![img("http://e.com/b.png"), quote, img("data:image/png;base64,AAAA"), img("https://f.cn/a?code=1")];
        assert_eq!(pasted_remote(&blocks), ["http://e.com/b.png", "https://f.cn/a?code=1"]);
    }

    fn photo(dir: &std::path::Path, w: u32, h: u32) -> std::path::PathBuf {
        let p = dir.join(format!("{w}x{h}.jpg"));
        let im = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x % 251) as u8, (y % 241) as u8, ((x + y) % 239) as u8]));
        image::DynamicImage::ImageRgb8(im).save_with_format(&p, image::ImageFormat::Jpeg).unwrap();
        p
    }

    /// Hosts that refuse non-browser agents (zhimg.com answers `curl/8.x`
    /// with 403) must see a browser's User-Agent on the fetch; a served
    /// picture comes back and lands in the cache.
    #[test]
    #[cfg(unix)]
    fn downloads_go_out_with_a_browser_user_agent() {
        use fdl_core::vfs::PathExt as _;
        use std::io::{Read, Write};
        let dir = fdl_core::vfs::TestDir::new("qmd-img-dl");
        std::fs::create_dir_all(&dir).unwrap();
        let body = std::fs::read(photo(&dir, 8, 8)).unwrap();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut req = [0u8; 2048];
            let n = s.read(&mut req).unwrap_or(0);
            let req = String::from_utf8_lossy(&req[..n]).to_ascii_lowercase();
            let ua = req.lines().find(|l| l.starts_with("user-agent:")).unwrap_or_default().trim().to_string();
            let _ = tx.send(ua);
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(&body);
        });
        let dest = dir.join("out");
        assert!(super::download(&format!("http://127.0.0.1:{port}/x"), &dest, None, std::time::Instant::now() + super::FETCH_FOR));
        let ua = rx.recv().unwrap();
        assert!(ua.starts_with("user-agent: mozilla/5.0"), "got: {ua:?}");
        assert!(dest.fs_is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn caps_round_up_in_steps() {
        assert_eq!((cap(0.), cap(1.), cap(386.), cap(1380.), cap(2017.), cap(9000.)), (0, 128, 512, 1536, 2048, 0));
    }

    /// Shrunk at decode (the JPEG at most 15% under the cap), never above it;
    /// the hollow copy keeps id and size.
    #[test]
    fn pictures_decode_at_their_shown_size() {
        let dir = fdl_core::vfs::TestDir::new("qmd-pic");
        fdl_core::vfs::create_dir_all(&dir).unwrap();
        let p = photo(&dir, 4032, 3024);
        for (c, long) in [(2048, 2016), (512, 504), (384, 384)] {
            let im = decode_kept(&p, c).unwrap();
            let s = im.size(0);
            assert_eq!(s.width.0 as u32, long, "cap {c}");
            assert!(s.width.0 as u32 <= c && s.width.0 as f32 >= c as f32 * 0.85);
            let h = im.hollow().unwrap();
            assert!(h.is_hollow() && h.id == im.id && h.size(0) == s && h.as_bytes(0).is_none());
        }
        // 0 keeps every pixel; a PNG shrinks through `image`.
        assert_eq!(decode_kept(&p, 0).unwrap().size(0).width.0, 4032);
        let png = dir.join("wide.png");
        image::RgbaImage::new(3000, 1000).save(&png).unwrap();
        assert_eq!(decode_kept(&png, 1024).unwrap().size(0).width.0, 1024);
        let _ = fdl_core::vfs::remove_dir_all(&dir);
    }

    /// PNGs shrink row by row to the same size as `thumbnail_exact`, and close
    /// to its pixels, whatever the color type; small or interlaced ones are
    /// left to `image`.
    #[test]
    fn pngs_shrink_while_streaming() {
        let dir = fdl_core::vfs::TestDir::new("qmd-png");
        fdl_core::vfs::create_dir_all(&dir).unwrap();
        let px = |x: u32, y: u32| image::Rgba([(x * 255 / 2999) as u8, (y * 255 / 1199) as u8, ((x + y) % 256) as u8, (255 - y * 255 / 1199) as u8]);
        let rgba = image::RgbaImage::from_fn(3000, 1200, px);
        let opaque = image::DynamicImage::ImageRgba8(rgba.clone()).to_rgb8();
        let gray = image::DynamicImage::ImageRgba8(rgba.clone()).to_luma8();
        let cases: [(&str, image::DynamicImage); 3] = [("rgba", rgba.into()), ("rgb", opaque.into()), ("gray", gray.into())];
        for (name, im) in cases {
            let p = dir.join(format!("{name}.png"));
            im.save(&p).unwrap();
            let (got, w, h) = decode_png(&p, 1024).unwrap();
            assert_eq!((w, h, got.width(), got.height()), (3000, 1200, 1024, 410), "{name}");
            let want = im.thumbnail_exact(1024, 410).into_rgba8();
            let got = got.into_rgba8();
            // Away from the box edges (the filters split them differently).
            for (x, y) in [(10, 10), (500, 200), (1000, 400), (300, 50)] {
                let (a, b) = (got.get_pixel(x, y).0, want.get_pixel(x, y).0);
                let close = (0..4).all(|c| (a[c] as i32 - b[c] as i32).abs() <= 4 || (c < 3 && a[3] < 8));
                assert!(close, "{name} at {x},{y}: {a:?} vs {b:?}");
            }
            assert_eq!(decode_kept(&p, 1024).unwrap().size(0).width.0, 1024);
        }
        assert!(decode_png(&dir.join("rgb.png"), 4096).is_none());
        assert!(decode_png(&dir.join("missing.png"), 512).is_none());
        let _ = fdl_core::vfs::remove_dir_all(&dir);
    }

    #[test]
    fn local_image_path_takes_only_existing_image_files() {
        let dir = fdl_core::vfs::TestDir::new("fdl-imgpath");
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("shot.png");
        std::fs::write(&png, b"not decoded, only named").unwrap();
        let shown = png.display().to_string();
        assert_eq!(local_image_path(&shown).as_deref(), Some(png.as_path()));
        assert_eq!(local_image_path(&format!("  file://{shown}  ")).as_deref(), Some(png.as_path()));
        // Not there, wrong type, or relative: text, not an image.
        assert_eq!(local_image_path(&dir.join("gone.png").display().to_string()), None);
        assert_eq!(local_image_path(&dir.join("notes.txt").display().to_string()), None);
        assert_eq!(local_image_path("shot.png"), None);
        assert_eq!(local_image_path("https://example.com/a.png"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clipboard_tiff_preserves_pixels_as_png() {
        let pixels = image::RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 80, 255, 128]).unwrap();
        let mut tiff = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(pixels.clone()).write_to(&mut tiff, image::ImageFormat::Tiff).unwrap();
        let img = gpui::Image::from_bytes(ImageFormat::Tiff, tiff.into_inner());
        let (png, ext) = clipboard_image_data(&img).unwrap();
        assert_eq!(ext, "png");
        assert_eq!(image::load_from_memory_with_format(&png, image::ImageFormat::Png).unwrap().into_rgba8(), pixels);
    }

    #[test]
    fn clipboard_invalid_tiff_is_rejected() {
        let img = gpui::Image::from_bytes(ImageFormat::Tiff, b"broken tiff".to_vec());
        assert_eq!(clipboard_image_data(&img).unwrap_err(), BAD_DIMS);
    }

    #[test]
    fn clipboard_gif_keeps_original_bytes() {
        let img = gpui::Image::from_bytes(ImageFormat::Gif, b"GIF89a".to_vec());
        let (bytes, ext) = clipboard_image_data(&img).unwrap();
        assert_eq!(ext, "gif");
        assert!(matches!(bytes, std::borrow::Cow::Borrowed(_)));
        assert_eq!(&*bytes, img.bytes);
    }

    /// An absolute path is a local file on every platform's own terms (Windows'
    /// `C:\…` and `C:/…` too), so an import copies it in; URLs and relative paths are not.
    #[test]
    fn local_file_takes_every_absolute_path() {
        let here = std::env::temp_dir().join("pic.png");
        assert_eq!(local_file(&here.to_string_lossy()), Some(here.clone()));
        for no in ["https://e.com/a.png", "data:image/png;base64,AAAA", "pics/a.png", "./a.png", "..\\a.png"] { assert_eq!(local_file(no), None, "{no}"); }
        #[cfg(unix)]
        assert_eq!(local_file("file:///tmp/a%20b.png"), Some(std::path::PathBuf::from("/tmp/a b.png")));
        // Obsidian's `?lastModify=…`: off when only the name without it is a file.
        let dir = fdl_core::vfs::TestDir::new("quiet-query");
        std::fs::create_dir_all(&dir).unwrap();
        let pic = dir.join("fig 1.png");
        std::fs::write(&pic, b"png").unwrap();
        let url = format!("file://{}{}", if cfg!(windows) { "/" } else { "" }, pic.to_string_lossy().replace('\\', "/").replace(' ', "%20"));
        assert_eq!(local_file(&format!("{url}?lastModify=1795682442")).map(|p| p.to_string_lossy().replace('\\', "/")), Some(pic.to_string_lossy().replace('\\', "/")));
        assert_eq!(local_file(&format!("{url}#x")).map(|p| p.to_string_lossy().replace('\\', "/")), Some(pic.to_string_lossy().replace('\\', "/")));
        std::fs::remove_dir_all(dir).unwrap();
        #[cfg(windows)]
        for (src, want) in [(r"C:\Users\a\pic.png", r"C:\Users\a\pic.png"), ("C:/Users/a/pic.png", "C:/Users/a/pic.png"), (r"\\server\share\pic.png", r"\\server\share\pic.png"), ("file:///C:/Users/a%20b/pic.png", "C:/Users/a b/pic.png")] {
            assert_eq!(local_file(src), Some(std::path::PathBuf::from(want)), "{src}");
        }
    }
}
