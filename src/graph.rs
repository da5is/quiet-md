//! The graph of an Obsidian vault (docs/design/obsidian-vault.md, 6.8): its notes and the names links
//! ask for that no file has, as dots; what one sends to or says of another, as lines. The whole vault,
//! or what is around the note last in front.
//!
//! The library's index says what is linked (`Store::links_job`, `LinksJob::graph`) and
//! `fdl_core::link_index::layout` where each goes, both on another thread; the drawing (`paint`) is one
//! canvas, drawn again only when something in it changes. A click asks the window (`GraphAsk`).
mod paint;
#[cfg(test)]
mod tests;

use crate::design::{self, Button, ButtonSize, Field, FieldSize, Segment, Segmented, Toggle, color};
use crate::input::{TextField, TextFieldEvent};
use crate::l10n::tr;
use crate::shared_store::SharedStore;
use crate::shell::{OpenGraph, OpenIn};
use crate::ui::TipExt;
use fdl_core::link_index::graph::{Graph, Kind};
use fdl_core::link_index::layout::{layout, radius};
use fdl_core::store::VaultGraph;
use gpui::{prelude::FluentBuilder, *};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// ⌘G as in Obsidian; on a board that is still 编组 (its context is deeper).
pub fn bind_keys(cx: &mut App) { cx.bind_keys([KeyBinding::new("cmd-g", OpenGraph, None)]); }

pub(crate) enum GraphAsk {
    Open { id: String, how: OpenIn },
    /// A name no file has: the name, and the page that asks for it.
    Missing { name: String, from: std::path::PathBuf },
}

/// What is drawn: the nodes with their places and neighbours.
#[derive(Default)]
pub(crate) struct Shown {
    pub(crate) graph: Graph,
    pub(crate) at: Vec<(f32, f32)>,
    degree: Vec<u32>,
    beside: Vec<Vec<u32>>,
    /// The best joined first: their names are drawn before others'.
    order: Vec<u32>,
    centre: Option<u32>,
}

impl Shown {
    fn new(graph: Graph, at: Vec<(f32, f32)>, centre: Option<&str>) -> Shown {
        let degree = graph.degrees();
        let mut beside = vec![vec![]; graph.nodes.len()];
        for e in &graph.edges { beside[e.a as usize].push(e.b); beside[e.b as usize].push(e.a); }
        let mut order: Vec<u32> = (0..graph.nodes.len() as u32).collect();
        order.sort_by_key(|&i| (std::cmp::Reverse(degree[i as usize]), i));
        let centre = centre.and_then(|c| graph.nodes.iter().position(|n| n.id.as_deref() == Some(c))).map(|i| i as u32);
        Shown { graph, at, degree, beside, order, centre }
    }
    fn r(&self, i: usize) -> f32 { radius(self.degree[i]) }
}

/// What is looked at: what decides the places of the nodes, and so when they are worked out afresh.
#[derive(Clone, PartialEq, Debug)]
struct Asked { page: String, missing: Option<bool>, orphans: Option<bool>, /// the note in the middle and how many steps from it; none: the whole vault
    near: Option<(String, usize)> }

#[derive(Clone, Copy, PartialEq)]
enum Drag { None, /// from where, and the pan it began with
    Pan(Point<Pixels>, (f32, f32)), /// the node, from where, whether it has moved
    Node(usize, Point<Pixels>, bool) }

pub(crate) struct GraphView {
    store: SharedStore,
    /// A page of the vault: which one is shown.
    page: Option<String>,
    /// The note last in front.
    note: Option<String>,
    /// The page the window last told of, a vault's or not: asked about once, not each frame.
    told: Option<String>,
    local: bool,
    depth: usize,
    missing: Option<bool>,
    orphans: Option<bool>,
    vault: Option<Arc<VaultGraph>>,
    pub(crate) shown: Rc<Shown>,
    /// What `shown` is of, and the state of the library it was read at.
    is: Option<Asked>,
    seen: (u64, u64),
    loading: Option<Task<()>>,
    turn: u64,
    pan: (f32, f32),
    pub(crate) zoom: f32,
    /// Everything is to be brought into view once the size is known.
    fit: bool,
    pub(crate) hover: Option<usize>,
    drag: Drag,
    field: Entity<TextField>,
    /// The nodes whose name has what is typed, best first.
    found: Rc<Vec<u32>>,
    at_found: usize,
    finding: bool,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) focus: FocusHandle,
    _sub: Subscription,
}
impl EventEmitter<GraphAsk> for GraphView {}

const ZOOM: std::ops::RangeInclusive<f32> = 0.05..=4.;

impl GraphView {
    pub(crate) fn new(store: SharedStore, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| TextField::new(tr("在关系图中查找", "Find in graph"), cx));
        let _sub = cx.subscribe(&field, |g, _, ev: &TextFieldEvent, cx| {
            match ev {
                TextFieldEvent::Changed => g.find(cx),
                TextFieldEvent::Submit => g.next_found(1),
                TextFieldEvent::ShiftSubmit => g.next_found(-1),
                TextFieldEvent::Cancel => { g.field.update(cx, |f, cx| f.set_text("", cx)); g.find(cx); }
                _ => {}
            }
            cx.notify();
        });
        GraphView { store, page: None, note: None, told: None, local: false, depth: 1, missing: None, orphans: None, vault: None, shown: Rc::default(), is: None, seen: (0, 0), loading: None, turn: 0,
            pan: (0., 0.), zoom: 1., fit: false, hover: None, drag: Drag::None, field, found: Rc::default(), at_found: 0, finding: false, bounds: Rc::default(), focus: cx.focus_handle().tab_stop(true), _sub }
    }

    /// Shows the vault page `page` is in; `note`: the note in front. `local`: only what is around it.
    pub(crate) fn open(&mut self, page: String, note: Option<String>, local: Option<bool>, cx: &mut Context<Self>) {
        self.page = Some(page);
        self.note = note.or(self.note.take());
        if let Some(l) = local { self.local = l; }
        self.look(cx);
    }

    /// Another note is in front (a tab beside this one): the graph around the note goes with it.
    pub(crate) fn follow(&mut self, page: &str, cx: &mut Context<Self>) {
        self.told = Some(page.to_string());
        if self.note.as_deref() == Some(page) || !self.store.with(Some(page), |s| Ok(s.in_vault(page))).unwrap_or(false) { return }
        self.note = Some(page.to_string());
        // (asked about when it is next drawn, if it is drawn at all)
        cx.notify();
    }
    pub(crate) fn follows(&self, page: &str) -> bool { self.told.as_deref() == Some(page) }
    pub(crate) fn has_note(&self) -> bool { self.note.is_some() }
    pub(crate) fn is_open(&self) -> bool { self.page.is_some() }

    fn asked(&self) -> Option<Asked> {
        let near = self.note.clone().filter(|_| self.local).map(|n| (n, self.depth));
        Some(Asked { page: near.as_ref().map_or(self.page.clone()?, |n| n.0.clone()), missing: self.missing, orphans: self.orphans, near })
    }

    /// Asks the library again when it moved since, or when something else is to be shown.
    pub(crate) fn look(&mut self, cx: &mut Context<Self>) {
        let Some(asked) = self.asked() else { return };
        let moved = self.store.moved(&asked.page);
        let same = self.is.as_ref() == Some(&asked);
        if same && moved == self.seen { return }
        // the index is read again only for a library that moved; another choice of its nodes is not that
        let kept = self.vault.clone().filter(|_| moved == self.seen);
        let job = if kept.is_none() { self.store.with(Some(&asked.page), |s| Ok(s.links_job(&asked.page))).ok().flatten() } else { None };
        if kept.is_none() && job.is_none() { return }
        // a graph that only follows a change keeps its nodes where they are
        let places: HashMap<String, (f32, f32)> = if same { self.shown.graph.nodes.iter().zip(&self.shown.at).map(|(n, p)| (n.path.clone(), *p)).collect() } else { HashMap::new() };
        let fits = !same;
        (self.is, self.seen) = (Some(asked.clone()), moved);
        self.turn += 1;
        let turn = self.turn;
        self.loading = Some(cx.spawn(async move |this, cx| {
            let got = cx.background_executor().spawn(async move {
                let vault = match kept { Some(v) => v, None => Arc::new(job?.graph()?) };
                let whole = &vault.graph;
                let graph = match &asked.near {
                    Some((id, depth)) => { let g = whole.shown(asked.missing.unwrap_or(vault.missing), true); g.nodes.iter().find(|n| n.id.as_deref() == Some(id.as_str())).map(|n| g.near(&n.path, *depth)).unwrap_or_default() }
                    None => whole.shown(asked.missing.unwrap_or(vault.missing), asked.orphans.unwrap_or(vault.orphans)),
                };
                let at: Vec<Option<(f32, f32)>> = graph.nodes.iter().map(|n| places.get(&n.path).copied()).collect();
                // (many new ones are a new graph)
                let known = at.iter().flatten().count();
                let at = if known * 10 < graph.nodes.len() * 9 { vec![] } else { at };
                let edges: Vec<(u32, u32)> = graph.edges.iter().map(|e| (e.a, e.b)).collect();
                let at = layout(graph.nodes.len(), &edges, &at);
                Some((vault.clone(), graph, at))
            }).await;
            let _ = this.update(cx, |g, cx| {
                if g.turn != turn { return }
                g.loading = None;
                let Some((vault, graph, at)) = got else { return cx.notify() };
                g.vault = Some(vault);
                let centre = g.note.clone().filter(|_| g.local);
                g.shown = Rc::new(Shown::new(graph, at, centre.as_deref()));
                g.hover = None;
                g.drag = Drag::None;
                g.fit |= fits;
                g.find(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn find(&mut self, cx: &App) {
        let q = self.field.read(cx).query().trim().to_lowercase();
        self.at_found = usize::MAX;
        self.finding = !q.is_empty();
        let mut found: Vec<(usize, u32)> = if q.is_empty() { vec![] } else {
            self.shown.graph.nodes.iter().enumerate().filter_map(|(i, n)| { let at = n.name.to_lowercase().find(&q)?; Some((usize::from(at > 0) * 1000 + n.name.len(), i as u32)) }).collect()
        };
        found.sort();
        self.found = Rc::new(found.into_iter().map(|f| f.1).collect());
    }

    /// The next node found, to the middle.
    fn next_found(&mut self, by: isize) {
        if self.found.is_empty() { return }
        self.at_found = if self.at_found == usize::MAX { 0 } else { (self.at_found as isize + by).rem_euclid(self.found.len() as isize) as usize };
        let p = self.shown.at[self.found[self.at_found] as usize];
        self.zoom = self.zoom.max(1.);
        self.pan = (-p.0 * self.zoom, -p.1 * self.zoom);
        self.hover = Some(self.found[self.at_found] as usize);
    }

    // ---- looking around

    /// Everything into view, as large as it goes.
    fn fit_to(&mut self, size: Size<Pixels>) {
        self.fit = false;
        let s = self.shown.clone();
        let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for (i, p) in s.at.iter().enumerate() { let r = s.r(i); lo = (lo.0.min(p.0 - r), lo.1.min(p.1 - r)); hi = (hi.0.max(p.0 + r), hi.1.max(p.1 + r)); }
        if s.at.is_empty() { (self.pan, self.zoom) = ((0., 0.), 1.); return }
        // room for the controls above and below, and for a name beside a node
        let (w, h) = ((f32::from(size.width) - 80.).max(60.), (f32::from(size.height) - 120.).max(60.));
        self.zoom = (w / (hi.0 - lo.0).max(1.)).min(h / (hi.1 - lo.1).max(1.)).clamp(*ZOOM.start(), 1.6);
        self.pan = (-(lo.0 + hi.0) / 2. * self.zoom, -(lo.1 + hi.1) / 2. * self.zoom);
    }

    /// `by` times as large, what is at `at` (in the window) staying there.
    fn zoom_by(&mut self, by: f32, at: Option<Point<Pixels>>) {
        let b = self.bounds.get();
        let at = at.unwrap_or(b.center()) - b.center();
        let (x, y) = (f32::from(at.x), f32::from(at.y));
        let to = (self.zoom * by).clamp(*ZOOM.start(), *ZOOM.end());
        let k = to / self.zoom;
        self.pan = (x - (x - self.pan.0) * k, y - (y - self.pan.1) * k);
        self.zoom = to;
    }

    /// Where node `i` is in the window.
    pub(crate) fn place(&self, i: usize) -> Point<Pixels> {
        let (c, p) = (self.bounds.get().center(), self.shown.at[i]);
        point(c.x + px(p.0 * self.zoom + self.pan.0), c.y + px(p.1 * self.zoom + self.pan.1))
    }

    /// The node under `p`, a little beside it too when it is small.
    pub(crate) fn node_at(&self, p: Point<Pixels>) -> Option<usize> {
        (0..self.shown.at.len()).filter_map(|i| {
            let d = self.place(i) - p;
            let d = f32::from(d.x).hypot(f32::from(d.y));
            let r = paint::drawn(self.shown.r(i), self.zoom);
            (d <= r.max(4.) + 3.).then_some((d - r, i))
        }).min_by(|a, b| a.0.total_cmp(&b.0)).map(|n| n.1)
    }

    fn down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.drag = match self.node_at(ev.position) { Some(i) => Drag::Node(i, ev.position, false), None => Drag::Pan(ev.position, self.pan) };
        cx.notify();
    }

    fn moved(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        // (let go outside the window)
        if ev.pressed_button.is_none() { self.drag = Drag::None; }
        match self.drag {
            Drag::Pan(from, pan) => { let d = ev.position - from; self.pan = (pan.0 + f32::from(d.x), pan.1 + f32::from(d.y)); }
            Drag::Node(i, from, moved) => {
                let d = ev.position - from;
                if !moved && f32::from(d.x).hypot(f32::from(d.y)) < 4. { return }
                let c = self.bounds.get().center();
                let to = ((f32::from(ev.position.x - c.x) - self.pan.0) / self.zoom, (f32::from(ev.position.y - c.y) - self.pan.1) / self.zoom);
                if let Some(s) = Rc::get_mut(&mut self.shown) { s.at[i] = to; }
                self.drag = Drag::Node(i, from, true);
            }
            Drag::None => { let over = self.node_at(ev.position); if over == self.hover { return } self.hover = over; }
        }
        cx.notify();
    }

    fn up(&mut self, ev: &MouseUpEvent, cx: &mut Context<Self>) {
        let was = std::mem::replace(&mut self.drag, Drag::None);
        if let Drag::Node(i, _, false) = was { self.pick(i, OpenIn::click(&ev.modifiers, cx), cx); }
        cx.notify();
    }

    fn pick(&mut self, i: usize, how: OpenIn, cx: &mut Context<Self>) {
        let n = &self.shown.graph.nodes[i];
        match (&n.id, &n.asked_in, &self.vault) {
            (Some(id), ..) => cx.emit(GraphAsk::Open { id: id.clone(), how }),
            (None, Some(from), Some(v)) => { let mut p = v.vault.clone(); p.extend(from.split('/')); cx.emit(GraphAsk::Missing { name: n.path.clone(), from: p }) }
            _ => {}
        }
    }

    fn key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.control || k.modifiers.platform || k.modifiers.alt { return }
        let step = 60.;
        match k.key.as_str() {
            "left" => self.pan.0 += step,
            "right" => self.pan.0 -= step,
            "up" => self.pan.1 += step,
            "down" => self.pan.1 -= step,
            "+" | "=" => self.zoom_by(1.25, None),
            "-" => self.zoom_by(0.8, None),
            "0" => self.fit = true,
            "enter" => match self.hover { Some(i) => self.pick(i, OpenIn::Here, cx), None => return },
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn set(&mut self, f: impl FnOnce(&mut Self), cx: &mut Context<Self>) { f(self); self.look(cx); cx.notify(); }

    /// The row over the graph: finding, what it shows.
    fn bar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (missing, orphans) = (self.missing.unwrap_or_else(|| self.vault.as_ref().is_none_or(|v| v.missing)), self.orphans.unwrap_or_else(|| self.vault.as_ref().is_none_or(|v| v.orphans)));
        // (over the graph: a press here is not one there)
        div().absolute().top(px(0.)).left(px(16.)).max_w((self.bounds.get().size.width - px(32.)).max(px(200.))).p(px(4.)).rounded(px(12.)).bg(design::alpha(color::background(), 0.86)).occlude().flex().flex_wrap().items_center().gap(px(8.))
            .child(Field::new("graph-find").sized(FieldSize::Sm).w(px(220.)).focused(self.field.read(cx).is_focused(window))
                .child(design::icon("search", 16., color::muted_foreground()))
                .child(div().flex_1().min_w_0().flex().child(self.field.clone()))
                .when(self.finding, |d| d.child(div().flex_none().text_size(px(12.)).text_color(color::muted_foreground()).child(self.found.len().to_string()))))
            .child(Segmented::new("graph-of").flex_none().relative().children(crate::devtools::anchor_probe("graph-of"))
                .child(Segment::new(("graph-of", 0usize), tr("整个仓库", "Whole vault")).selected(!self.local).on_click(cx.listener(|g, _, _, cx| g.set(|g| g.local = false, cx))))
                .child(Segment::new(("graph-of", 1usize), tr("当前笔记", "This note")).selected(self.local).disabled(self.note.is_none()).on_click(cx.listener(|g, _, _, cx| g.set(|g| g.local = true, cx)))))
            .when(self.local, |d| d.child(Segmented::new("graph-depth").flex_none()
                .child(Segment::new(("graph-depth", 1usize), tr("一步", "1 step")).selected(self.depth == 1).on_click(cx.listener(|g, _, _, cx| g.set(|g| g.depth = 1, cx))))
                .child(Segment::new(("graph-depth", 2usize), tr("两步", "2 steps")).selected(self.depth == 2).on_click(cx.listener(|g, _, _, cx| g.set(|g| g.depth = 2, cx))))))
            .child(Toggle::tool("graph-missing").outline().label(tr("未创建", "Unresolved")).pressed(missing).on_click(cx.listener(move |g, _, _, cx| g.set(|g| g.missing = Some(!missing), cx))))
            .when(!self.local, |d| d.child(Toggle::tool("graph-orphans").outline().label(tr("孤立笔记", "Orphans")).pressed(orphans).on_click(cx.listener(move |g, _, _, cx| g.set(|g| g.orphans = Some(!orphans), cx)))))
            .into_any_element()
    }

    /// How many there are, and what each dot is.
    fn legend(&self) -> AnyElement {
        let s = &self.shown.graph;
        let count = |k: fn(&fdl_core::link_index::graph::Node) -> bool| s.nodes.iter().filter(|n| k(n)).count();
        let dot = |k: paint::Dot| paint::sample(k);
        let entry = |k: paint::Dot, n: usize, what: fn(usize) -> String| (n > 0).then(|| div().flex().items_center().gap(px(6.)).child(dot(k)).child(what(n)));
        div().absolute().left(px(12.)).bottom(px(10.)).px(px(8.)).py(px(4.)).rounded(px(8.)).bg(design::alpha(color::background(), 0.86)).occlude().flex().items_center().gap(px(14.)).text_size(px(12.)).line_height(px(16.)).text_color(color::muted_foreground())
            .children(entry(paint::Dot::Topic, count(|n| n.topic && n.kind != Kind::Missing), |n| crate::localized_count!(n, "{} 个主题", "{} topic", "{} topics", n)))
            .children(entry(paint::Dot::Note, count(|n| !n.topic && n.kind == Kind::Note), |n| crate::localized_count!(n, "{} 篇笔记", "{} note", "{} notes", n)))
            .children(entry(paint::Dot::Day, count(|n| !n.topic && n.kind == Kind::Day), |n| crate::localized_count!(n, "{} 篇日记", "{} daily note", "{} daily notes", n)))
            .children(entry(paint::Dot::Missing, count(|n| n.kind == Kind::Missing), |n| crate::localized_format!("{} 篇未创建", "{} unresolved", n)))
            .into_any_element()
    }

    fn zooming(&self, cx: &mut Context<Self>) -> AnyElement {
        let b = |id: &'static str, icon: &'static str, tip: &'static str| Button::ghost(id).icon(icon).sized(ButtonSize::Tool).tip(tip, None);
        div().absolute().right(px(12.)).bottom(px(8.)).rounded(px(8.)).bg(design::alpha(color::background(), 0.86)).occlude().flex().items_center().gap(px(2.))
            .child(b("graph-out", "minus", tr("缩小", "Zoom Out")).on_click(cx.listener(|g, _, _, cx| { g.zoom_by(0.8, None); cx.notify() })))
            .child(div().relative().children(crate::devtools::anchor_probe("graph-fit")).child(Button::ghost("graph-fit").label(format!("{}%", (self.zoom * 100.).round())).sized(ButtonSize::Tool).tip(tr("全部显示", "Fit to window"), None).on_click(cx.listener(|g, _, _, cx| { g.fit = true; cx.notify() }))))
            .child(b("graph-in", "plus", tr("放大", "Zoom In")).on_click(cx.listener(|g, _, _, cx| { g.zoom_by(1.25, None); cx.notify() })))
            .into_any_element()
    }
}

impl Render for GraphView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // saved here or changed outside since: asked again, off this thread
        self.look(cx);
        let empty = self.shown.graph.nodes.is_empty();
        let say = if !empty { None } else if self.loading.is_some() { Some(tr("正在整理关系图…", "Laying out the graph…")) } else if self.local { Some(tr("这篇笔记没有链接，也没有笔记链接到它", "Nothing links to this note, and it links to nothing")) } else { Some(tr("仓库里还没有笔记", "No notes in this vault yet")) };
        let this = cx.entity();
        let over = self.hover.is_some() && !matches!(self.drag, Drag::Pan(..));
        div().size_full().relative().overflow_hidden().bg(color::background())
            // ⌘F: the graph's own field
            .on_action(cx.listener(|g, _: &crate::shell::FindInDoc, window, cx| { let f = g.field.focus_handle(cx); window.focus(&f, cx); cx.stop_propagation(); cx.notify(); }))
            .child(div().id("graph").absolute().inset_0().track_focus(&self.focus).key_context("Graph")
                .cursor(if over { CursorStyle::PointingHand } else if matches!(self.drag, Drag::Pan(..)) { CursorStyle::ClosedHand } else { CursorStyle::Arrow })
                .on_mouse_down(MouseButton::Left, cx.listener(|g, ev, window, cx| { cx.stop_propagation(); window.prevent_default(); g.down(ev, window, cx) }))
                .on_mouse_down(MouseButton::Middle, cx.listener(|g, ev: &MouseDownEvent, _, cx| if let Some(i) = g.node_at(ev.position) { g.pick(i, OpenIn::Behind, cx) }))
                .on_mouse_move(cx.listener(|g, ev, _, cx| g.moved(ev, cx)))
                .on_mouse_up(MouseButton::Left, cx.listener(|g, ev, _, cx| g.up(ev, cx)))
                .on_mouse_up_out(MouseButton::Left, cx.listener(|g, _, _, cx| if g.drag != Drag::None { g.drag = Drag::None; cx.notify() }))
                .on_scroll(cx.listener(|g, ev: &ScrollEvent, _, cx| {
                    let dy = match ev.delta { ScrollDelta::Pixels(p) => f32::from(p.y), ScrollDelta::Lines(l) => l.y * 40. };
                    g.zoom_by((dy * 0.0035).clamp(-0.5, 0.5).exp(), Some(ev.position));
                    cx.stop_propagation();
                    cx.notify();
                }))
                .on_pinch(cx.listener(|g, ev: &PinchEvent, _, cx| { g.zoom_by(1. + ev.delta, Some(ev.position)); cx.notify(); }))
                .on_key_down(cx.listener(|g, ev, _, cx| g.key(ev, cx)))
                .child(canvas(move |b, _, cx| {
                    // (brought into view, how large it is now is said in the next frame)
                    this.update(cx, |g, _| { g.bounds.set(b); if g.fit && !g.shown.at.is_empty() { g.fit_to(b.size); true } else { false } }).then(|| { let this = this.downgrade(); cx.defer(move |cx| { let _ = this.update(cx, |_, cx| cx.notify()); }) });
                    paint::Scene::of(this.read(cx), b)
                }, |_, scene, window, cx| scene.paint(window, cx)).size_full()))
            .children(say.map(|s| div().absolute().inset_0().flex().items_center().justify_center().text_size(px(13.)).text_color(color::muted_foreground()).child(s)))
            .child(self.bar(window, cx))
            .when(!empty, |d| d.child(self.legend()).child(self.zooming(cx)))
    }
}
