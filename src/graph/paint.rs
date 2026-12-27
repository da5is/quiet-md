//! The graph as drawn: the lines first (two fills, routes over mentions), the dots, then the names of
//! the best joined nodes where there is room for them. With a node under the pointer, or names looked
//! for, the rest steps back.
use super::{Drag, GraphView, Shown};
use crate::design::color;
use fdl_core::link_index::graph::Kind;
use gpui::*;
use std::rc::Rc;

/// What a dot is of.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Dot { /// something is sent to it
    Topic, Note, Day, /// no file has the name
    Missing }

fn dim(c: Hsla, a: f32) -> Hsla { crate::design::alpha(c, a) }

impl Dot {
    fn fill(self) -> Hsla {
        match self {
            Dot::Topic => crate::theme::Theme::primary(),
            Dot::Note => dim(color::muted_foreground(), 0.9),
            Dot::Day => dim(color::muted_foreground(), 0.45),
            Dot::Missing => color::background(),
        }
    }
}

/// A dot of the legend.
pub(super) fn sample(d: Dot) -> Div {
    div().flex_none().size(px(8.)).rounded_full().bg(d.fill()).when_missing(d)
}
trait Ring { fn when_missing(self, d: Dot) -> Self; }
impl Ring for Div { fn when_missing(self, d: Dot) -> Self { if d == Dot::Missing { self.border_1().border_color(color::muted_foreground()) } else { self } } }

/// How large a dot of radius `r` is at `zoom`: it grows slower than the distances, so one is seen from
/// afar and does not fill the view from near.
pub(super) fn drawn(r: f32, zoom: f32) -> f32 { (r * zoom.powf(0.7)).max(1.4) }

/// The most names drawn at once.
const NAMES: usize = 160;

pub(super) struct Scene { shown: Rc<Shown>, bounds: Bounds<Pixels>, zoom: f32, pan: (f32, f32), /// the node pointed at, or dragged
    lit: Option<usize>, found: Rc<Vec<u32>>, finding: bool }

impl Scene {
    pub(super) fn of(g: &GraphView, bounds: Bounds<Pixels>, ) -> Scene {
        let lit = match g.drag { Drag::Node(i, ..) => Some(i), Drag::Pan(..) => None, Drag::None => g.hover };
        Scene { shown: g.shown.clone(), bounds, zoom: g.zoom, pan: g.pan, lit, found: g.found.clone(), finding: g.finding }
    }

    pub(super) fn paint(self, window: &mut Window, cx: &mut App) {
        let s = &*self.shown;
        let n = s.at.len();
        if n == 0 { return }
        let c = self.bounds.center();
        let at: Vec<Point<f32>> = s.at.iter().map(|p| point(f32::from(c.x) + p.0 * self.zoom + self.pan.0, f32::from(c.y) + p.1 * self.zoom + self.pan.1)).collect();
        let (x0, y0, x1, y1) = (f32::from(self.bounds.left()), f32::from(self.bounds.top()), f32::from(self.bounds.right()), f32::from(self.bounds.bottom()));
        // who stays bright: the node pointed at and those beside it, or the names found
        let mut bright = vec![self.lit.is_none() && !self.finding; n];
        if let Some(i) = self.lit { bright[i] = true; for &j in &s.beside[i] { bright[j as usize] = true; } } else if self.finding { for &i in self.found.iter() { bright[i as usize] = true; } }
        let calm = self.lit.is_none() && !self.finding;
        window.with_content_mask(Some(ContentMask { bounds: self.bounds }), |window| {
            // ---- lines: those in view, by what they are; the lit node's over the others
            // many lines close together are each drawn fainter
            let crowd = (1500. / s.graph.edges.len().max(1) as f32).sqrt().clamp(0.4, 1.);
            let mut sets: [Vec<Vec<Point<f32>>>; 3] = Default::default();
            for e in &s.graph.edges {
                let (p, q) = (at[e.a as usize], at[e.b as usize]);
                if p.x.max(q.x) < x0 || p.x.min(q.x) > x1 || p.y.max(q.y) < y0 || p.y.min(q.y) > y1 { continue }
                let mine = self.lit.is_some_and(|i| e.a as usize == i || e.b as usize == i);
                let k = if mine { 2 } else { usize::from(e.route) };
                let half = if mine { 0.7 } else if e.route { 0.55 } else { 0.4 };
                let (dx, dy) = (q.x - p.x, q.y - p.y);
                let l = dx.hypot(dy);
                if l < 0.5 { continue }
                let (nx, ny) = (-dy / l * half, dx / l * half);
                sets[k].push(vec![point(p.x + nx, p.y + ny), point(q.x + nx, q.y + ny), point(q.x - nx, q.y - ny), point(p.x - nx, p.y - ny)]);
            }
            let ink = color::foreground();
            let back = if calm { 1. } else { 0.35 };
            let strength = if crate::theme::dark() { [0.12, 0.26] } else { [0.1, 0.2] };
            let tones = [dim(ink, strength[0] * crowd * back), dim(ink, strength[1] * crowd * back), dim(Dot::Topic.fill(), 0.7)];
            for (set, tone) in sets.iter().zip(tones) { if !set.is_empty() { window.paint_path(Path::from_polygons(set, FillRule::NonZero), tone); } }
            // ---- dots, the bright ones last
            for pass in [false, true] {
                for i in (0..n).filter(|&i| bright[i] == pass) {
                    let (p, r) = (at[i], drawn(s.r(i), self.zoom));
                    if p.x + r < x0 || p.x - r > x1 || p.y + r < y0 || p.y - r > y1 { continue }
                    let d = dot(s, i);
                    let a = if pass { 1. } else { 0.3 };
                    // over the lines that end in it, not letting them through
                    let b = Bounds { origin: point(px(p.x - r), px(p.y - r)), size: size(px(2. * r), px(2. * r)) };
                    let (fill, edge, w) = if d == Dot::Missing { (color::background(), dim(color::muted_foreground(), 0.8 * a), 1.2f32.min(r * 0.6)) } else { (color::background().blend(dim(d.fill(), a)), transparent_black(), 0.) };
                    window.paint_quad(quad(b, px(r), fill, px(w), edge, BorderStyle::Solid));
                    if self.lit == Some(i) || s.centre == Some(i as u32) {
                        let b = Bounds { origin: b.origin - point(px(3.5), px(3.5)), size: b.size + size(px(7.), px(7.)) };
                        window.paint_quad(quad(b, px(r + 3.5), transparent_black(), px(1.5), dim(Dot::Topic.fill(), 0.6), BorderStyle::Solid));
                    }
                }
            }
            // ---- names: the lit node's always, then the best joined, each where no other is
            // nor over a topic's dot
            let mut taken: Vec<(f32, f32, f32, f32)> = s.order.iter().filter(|&&i| s.graph.nodes[i as usize].topic).map(|&i| (at[i as usize], drawn(s.r(i as usize), self.zoom))).take_while(|(_, r)| *r >= 3.5)
                .filter(|(p, _)| p.x > x0 && p.x < x1 && p.y > y0 && p.y < y1).take(500).map(|(p, r)| (p.x - r, p.y - r, p.x + r, p.y + r)).collect();
            let first = self.lit.map(|i| i as u32).into_iter().chain(s.centre).chain(self.found.iter().copied().take(60));
            let mut left = NAMES;
            let mut seen = vec![false; n];
            // from afar only the best joined; the nearer, the more
            let named = ((self.zoom * 13.).powi(2) as usize).max(12);
            for (rank, i) in first.map(|i| (0, i)).chain(s.order.iter().copied().enumerate()) {
                let i = i as usize;
                if left == 0 { break }
                if std::mem::replace(&mut seen[i], true) || !bright[i] { continue }
                let (p, r) = (at[i], drawn(s.r(i), self.zoom));
                if p.x < x0 || p.x > x1 || p.y < y0 || p.y > y1 { continue }
                let must = self.lit == Some(i) || s.centre == Some(i as u32);
                if !must && calm && rank >= named { continue }
                let text = s.graph.nodes[i].name.clone();
                let text = if text.chars().count() > 36 { text.chars().take(35).chain(['…']).collect() } else { text };
                let line_h = 15.;
                // (a guess is enough to turn most away before they are shaped)
                let guess = text.chars().map(|c| if c.is_ascii() { 6. } else { 11.5 }).sum::<f32>();
                let spot = |w: f32| (p.x - w / 2. - 3., p.y + r + 1., p.x + w / 2. + 3., p.y + r + 2. + line_h);
                let hits = |a: (f32, f32, f32, f32), taken: &[(f32, f32, f32, f32)]| taken.iter().any(|b| a.0 < b.2 && a.2 > b.0 && a.1 < b.3 && a.3 > b.1);
                if !must && hits(spot(guess), &taken) { continue }
                let tone = if must { color::foreground() } else if dot(s, i) == Dot::Topic || !calm { dim(color::foreground(), 0.8) } else { color::muted_foreground() };
                let run = TextRun { len: text.len(), font: font(crate::theme::ui_family()), color: tone, background_color: None, underline: None, strikethrough: None };
                let line = window.text_system().shape_line(text.into(), px(11.5), &[run], None);
                let w = f32::from(line.width);
                let b = spot(w);
                if !must && hits(b, &taken) { continue }
                taken.push(b);
                left -= 1;
                // a little of the page behind it, so that lines do not cross it out
                window.paint_quad(fill(Bounds::from_corners(point(px(b.0), px(b.1)), point(px(b.2), px(b.3))), dim(color::background(), 0.72)).corner_radii(px(4.)));
                let _ = line.paint(point(px(p.x - w / 2.), px(p.y + r + 2.)), px(line_h), TextAlign::Left, None, window, cx);
            }
        });
    }
}

fn dot(s: &Shown, i: usize) -> Dot {
    let n = &s.graph.nodes[i];
    match n.kind { Kind::Missing => Dot::Missing, _ if n.topic => Dot::Topic, Kind::Day => Dot::Day, Kind::Note => Dot::Note }
}
