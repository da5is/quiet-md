//! Where a graph's nodes go: springs along its edges, every node pushing the others away, a weak pull
//! to the middle that keeps what nothing joins near by (the forces and constants of d3-force, as
//! Obsidian's own graph). The far nodes are taken in groups (Barnes and Hut). It starts from fixed
//! places and uses only what gives the same bits everywhere, so a graph always comes out the same.

type P = (f32, f32);

/// The length an edge wants, and so the scale of the whole.
const LINK: f32 = 34.;
const PUSH: f32 = 80.;
const PULL: f32 = 0.05;
/// What nothing joins is pulled this much more, so that it stands round the others and not far off.
const LONE: f32 = 1.3;
/// A group of nodes counts as one when it looks smaller than this from where it pushes.
const THETA: f32 = 0.9;
/// How much a node keeps of its speed a round.
const KEEPS: f32 = 0.6;

/// How large a node with `degree` edges is drawn, at a zoom of one.
pub fn radius(degree: u32) -> f32 { (3. + (degree as f32).sqrt() * 1.15).min(17.) }

/// A place for each of `n` nodes joined by `edges`. A node with a place in `kept` stays there, and the
/// others find theirs among them; empty: none has one.
pub fn layout(n: usize, edges: &[(u32, u32)], kept: &[Option<P>]) -> Vec<P> {
    if n == 0 { return vec![] }
    let mut degree = vec![0u32; n];
    for &(a, b) in edges { degree[a as usize] += 1; degree[b as usize] += 1; }
    let fixed = |i: usize| kept.get(i).copied().flatten();
    // the best joined in the middle, then round and outward (a sunflower's seeds): no sine, which may
    // differ between machines, but a turn by the golden angle at each step
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(degree[i]), i));
    let (cos, sin) = (-0.737_368_9_f32, 0.675_490_3_f32);
    let (mut x, mut y) = (1f32, 0f32);
    let mut at: Vec<P> = vec![(0., 0.); n];
    for (k, &i) in order.iter().enumerate() {
        let r = LINK * 0.55 * (k as f32 + 0.5).sqrt();
        at[i] = (x * r, y * r);
        (x, y) = (x * cos - y * sin, x * sin + y * cos);
        // back to length one, or it drifts over thousands of steps
        let l = (x * x + y * y).sqrt();
        (x, y) = (x / l, y / l);
    }
    let some = (0..n).any(|i| fixed(i).is_some());
    if some {
        for i in 0..n { if let Some(p) = fixed(i) { at[i] = p; } }
        // a new one starts beside those it is joined to
        for i in (0..n).filter(|&i| fixed(i).is_none()) {
            let near: Vec<P> = edges.iter().filter_map(|&(a, b)| if a as usize == i { fixed(b as usize) } else if b as usize == i { fixed(a as usize) } else { None }).collect();
            if near.is_empty() { continue }
            let c = near.iter().fold((0., 0.), |s, p| (s.0 + p.0, s.1 + p.1));
            let (dx, dy) = (at[i].0, at[i].1);
            let l = (dx * dx + dy * dy).sqrt().max(1.);
            at[i] = (c.0 / near.len() as f32 + dx / l * LINK * 0.6, c.1 / near.len() as f32 + dy / l * LINK * 0.6);
        }
    }
    let moves: Vec<bool> = (0..n).map(|i| fixed(i).is_none()).collect();
    if !moves.contains(&true) { return at }
    let rounds = if some { 60 } else if n > 3000 { 220 } else { 300 };
    let cool = 1. - 0.001f32.powf(1. / rounds as f32);
    let mut heat = if some { 0.3 } else { 1. };
    let mut speed: Vec<P> = vec![(0., 0.); n];
    let mut tree = Tree::default();
    for _ in 0..rounds {
        for &(a, b) in edges {
            let (a, b) = (a as usize, b as usize);
            let (dx, dy) = (at[b].0 + speed[b].0 - at[a].0 - speed[a].0, at[b].1 + speed[b].1 - at[a].1 - speed[a].1);
            let l = (dx * dx + dy * dy).sqrt().max(0.01);
            // a hub's many edges each pull less, and move the lighter end more
            let f = (l - LINK - radius(degree[a]) - radius(degree[b])) / l * heat / degree[a].min(degree[b]) as f32;
            let share = degree[a] as f32 / (degree[a] + degree[b]) as f32;
            speed[b].0 -= dx * f * share; speed[b].1 -= dy * f * share;
            speed[a].0 += dx * f * (1. - share); speed[a].1 += dy * f * (1. - share);
        }
        tree.build(&at, &degree);
        for i in (0..n).filter(|&i| moves[i]) {
            let (fx, fy) = tree.push(at[i], i);
            let pull = if degree[i] == 0 { PULL * LONE } else { PULL };
            speed[i].0 += (fx - at[i].0 * pull) * heat;
            speed[i].1 += (fy - at[i].1 * pull) * heat;
        }
        for i in 0..n {
            if !moves[i] { speed[i] = (0., 0.); continue }
            speed[i] = (speed[i].0 * KEEPS, speed[i].1 * KEEPS);
            at[i] = (at[i].0 + speed[i].0, at[i].1 + speed[i].1);
        }
        heat -= heat * cool;
    }
    apart(&mut at, &degree, &moves);
    at
}

/// Nodes drawn over each other, moved until they are not.
fn apart(at: &mut [P], degree: &[u32], moves: &[bool]) {
    let cell = 2. * radius(u32::MAX) + 4.;
    let r: Vec<f32> = degree.iter().map(|d| radius(*d) + 2.).collect();
    for _ in 0..8 {
        let key = |p: P| ((p.0 / cell).floor() as i32, (p.1 / cell).floor() as i32);
        let mut grid: std::collections::HashMap<(i32, i32), Vec<usize>> = Default::default();
        for (i, p) in at.iter().enumerate() { grid.entry(key(*p)).or_default().push(i); }
        let mut any = false;
        for i in 0..at.len() {
            let k = key(at[i]);
            for (dx, dy) in [(0, 0), (1, 0), (-1, 1), (0, 1), (1, 1), (-1, 0), (1, -1), (0, -1), (-1, -1)] {
                for &j in grid.get(&(k.0 + dx, k.1 + dy)).into_iter().flatten().filter(|j| **j > i) {
                    let (x, y) = (at[j].0 - at[i].0, at[j].1 - at[i].1);
                    let (l, want) = ((x * x + y * y).sqrt(), r[i] + r[j]);
                    if l >= want { continue }
                    any = true;
                    let (x, y) = if l < 0.01 { (1., 0.) } else { (x / l, y / l) };
                    let by = want - l;
                    let (a, b) = match (moves[i], moves[j]) { (true, true) => (by / 2., by / 2.), (true, false) => (by, 0.), (false, true) => (0., by), _ => continue };
                    at[i] = (at[i].0 - x * a, at[i].1 - y * a);
                    at[j] = (at[j].0 + x * b, at[j].1 + y * b);
                }
            }
        }
        if !any { break }
    }
}

/// The nodes by where they are, a square cut in four over and over: each square knows the weight in it and its middle.
#[derive(Default)]
struct Tree { squares: Vec<Square>, stack: Vec<u32> }

#[derive(Clone, Copy)]
struct Square { x: f32, y: f32, half: f32, /// what is in it: the weight and its middle (times the weight, while building)
    weight: f32, mx: f32, my: f32, /// The first of its four, side by side; 0: none.
    four: u32, /// The one node in it (`u32::MAX`: none, or several).
    one: u32 }

impl Tree {
    fn build(&mut self, at: &[P], degree: &[u32]) {
        let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for p in at { lo = (lo.0.min(p.0), lo.1.min(p.1)); hi = (hi.0.max(p.0), hi.1.max(p.1)); }
        let half = ((hi.0 - lo.0).max(hi.1 - lo.1) / 2.).max(1.) * 1.001;
        self.squares.clear();
        self.squares.push(Square { x: (lo.0 + hi.0) / 2., y: (lo.1 + hi.1) / 2., half, weight: 0., mx: 0., my: 0., four: 0, one: u32::MAX });
        // (a node with many edges pushes more, so its own have room round it)
        let weigh = |i: usize| 1. + (degree[i] as f32).sqrt() * 0.35;
        for (i, p) in at.iter().enumerate() {
            let mut s = 0usize;
            let mut deep = 0;
            loop {
                let q = &mut self.squares[s];
                let empty = q.weight == 0.;
                let w = weigh(i);
                q.weight += w; q.mx += p.0 * w; q.my += p.1 * w;
                if empty { q.one = i as u32; break }
                // two in the very same place stay one square
                if q.four == 0 && deep > 24 { q.one = u32::MAX; break }
                if q.four == 0 {
                    let (x, y, h, one) = (q.x, q.y, q.half / 2., q.one);
                    q.one = u32::MAX;
                    let four = self.squares.len() as u32;
                    self.squares[s].four = four;
                    for (dx, dy) in [(-h, -h), (h, -h), (-h, h), (h, h)] { self.squares.push(Square { x: x + dx, y: y + dy, half: h, weight: 0., mx: 0., my: 0., four: 0, one: u32::MAX }); }
                    if one != u32::MAX {
                        let (o, w) = (at[one as usize], weigh(one as usize));
                        let c = &mut self.squares[four as usize + usize::from(o.0 >= x) + 2 * usize::from(o.1 >= y)];
                        (c.weight, c.mx, c.my, c.one) = (w, o.0 * w, o.1 * w, one);
                    }
                }
                let q = self.squares[s];
                s = q.four as usize + usize::from(p.0 >= q.x) + 2 * usize::from(p.1 >= q.y);
                deep += 1;
            }
        }
        for q in &mut self.squares { if q.weight > 0. { q.mx /= q.weight; q.my /= q.weight; } }
    }

    /// What pushes node `me`, at `p`.
    fn push(&mut self, p: P, me: usize) -> P {
        let (mut fx, mut fy) = (0., 0.);
        self.stack.clear();
        self.stack.push(0);
        while let Some(s) = self.stack.pop() {
            let q = self.squares[s as usize];
            if q.weight == 0. || q.one == me as u32 { continue }
            let (dx, dy) = (p.0 - q.mx, p.1 - q.my);
            let d2 = dx * dx + dy * dy;
            if q.four != 0 && 4. * q.half * q.half > THETA * THETA * d2 { self.stack.extend(q.four..q.four + 4); continue }
            // one right on top of it pushes some way, not infinitely hard
            let d2 = d2.max(30.);
            fx += dx * PUSH * q.weight / d2;
            fy += dy * PUSH * q.weight / d2;
        }
        (fx, fy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn ring(n: u32) -> Vec<(u32, u32)> { (0..n).map(|i| (i, (i + 1) % n)).collect() }
    fn far(a: P, b: P) -> f32 { ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt() }

    #[test]
    fn the_same_graph_comes_out_the_same() {
        let e = ring(200);
        let (a, b) = (layout(260, &e, &[]), layout(260, &e, &[]));
        assert!(a.iter().zip(&b).all(|(a, b)| a.0.to_bits() == b.0.to_bits() && a.1.to_bits() == b.1.to_bits()));
        assert!(a.iter().all(|p| p.0.is_finite() && p.1.is_finite()));
    }

    #[test]
    fn what_is_joined_is_near_and_nothing_overlaps() {
        // two groups, each all joined to its first, and one that nothing joins
        let e: Vec<(u32, u32)> = (1..20).map(|i| (0, i)).chain((21..40).map(|i| (20, i))).collect();
        let at = layout(41, &e, &[]);
        let own = (1..20).map(|i| far(at[0], at[i])).sum::<f32>() / 19.;
        let other = (1..20).map(|i| far(at[20], at[i])).sum::<f32>() / 19.;
        assert!(own * 1.6 < other, "{own} {other}");
        let d = |i: usize| if i.is_multiple_of(20) && i < 40 { 19 } else if i == 40 { 0 } else { 1 };
        for i in 0..41 { for j in i + 1..41 { assert!(far(at[i], at[j]) >= radius(d(i)) + radius(d(j)) - 0.5, "{i} {j}"); } }
    }

    #[test]
    fn those_with_a_place_keep_it() {
        let e = ring(30);
        let was = layout(30, &e, &[]);
        let mut kept: Vec<Option<P>> = was.iter().map(|p| Some(*p)).collect();
        kept.push(None);
        let e: Vec<(u32, u32)> = e.into_iter().chain([(3, 30)]).collect();
        let at = layout(31, &e, &kept);
        assert_eq!(at[..30], was[..]);
        assert!(far(at[30], at[3]) < 160., "{}", far(at[30], at[3]));
        assert_eq!(layout(30, &ring(30), &kept[..30]), was);
    }

    #[test]
    fn edges_of_nothing_and_nodes_in_one_place() {
        assert!(layout(0, &[], &[]).is_empty());
        assert_eq!(layout(1, &[], &[]).len(), 1);
        let same = vec![Some((5., 5.)); 40];
        let at = layout(41, &[(0, 40)], &same);
        assert!(at.iter().all(|p| p.0.is_finite() && p.1.is_finite()));
    }

    /// Prints how long 2,000 and 5,000 nodes take: `cargo test --profile quick -p fdl_core layout_of -- --nocapture`.
    #[test]
    fn layout_of_thousands_is_soon() {
        for n in [2000u32, 5000] {
            let e: Vec<(u32, u32)> = (1..n).flat_map(|i| { let h = |k: u32| i.wrapping_mul(2_654_435_761).rotate_left(k) % (n / 8); [(i, h(7)), (i, h(13)), (i, i / 2)] }).filter(|(a, b)| a != b).collect();
            let t = web_time::Instant::now();
            let at = layout(n as usize, &e, &[]);
            println!("{n} nodes, {} edges laid out in {:?}", e.len(), t.elapsed());
            assert_eq!(at.len(), n as usize);
        }
    }
}
