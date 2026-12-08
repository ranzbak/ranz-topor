//! Minimal drawing (plan P6, item A): the abstract topology of [`State`] plus the layer labels
//! of P3 become copper. Per layer, the passes of every CDT edge are packed along the edge in
//! their `edge_order` (the order is the topology), each pass gets an *interval* of the edge it
//! may use (separated from its neighbours by the demand model's spacing and from the obstacle
//! at each end by its clearance), and a wire is the shortest path (funnel / string pulling)
//! through the intervals of its sleeve. Every drawn wire is checked by the [`Checker`] against
//! the board and all copper accepted before it, so each wire is an obstacle for the next; a wire
//! the checker rejects is reported unrouted with the reason. Never drop (M-B1, [`Drawer::force`]):
//! after the legal wires, such a wire is drawn anyway on the candidate with the least `violation`
//! price (its attempts, the exact path with the clearance relaxed by the least amount that gives
//! one, the funnels before the repair), and a via without a legal site goes to its least violating
//! site; the violations go with the wire ([`WireOut::viol`]).
//!
//! Vias are placed first, per wire, in a triangle of the via interval that no other wire
//! traverses where possible (a through via blocks every layer), at the incentre (largest free
//! disc) or the centroid, accepted by the checker.
//!
//! Three attempts per layer run: the funnel through the full intervals, through the intervals
//! halved towards their nominal position (more room against the oblique-chord effect), and the
//! polyline through the nominal points. Chords only (no arcs); the optional `taut` of the plan
//! is not used here.
//!
//! Complexity: intervals O(passes x bisection); a run is O(portals) for the funnel plus one
//! checker query per segment (grid candidates). Deterministic (Vec + index ids).

use super::board::Board;
use super::erbs::poly_len;
use super::pack::{infl_dir, layer_items, wire_discs, Disc, PackItem, Packer};
use super::state::{EdgeId, PassId, State, TriId, VertId, VertKind, WireId};
use crate::check::{CheckReport, Checker, ItemIndex, Violation};
use crate::geom::prim::Aabb;
use crate::geom::quant::{IVec2, TrackPrim};
use crate::geom::{Grid, Vec2};
use crate::model::{BoardModel, Item, Options, TrackItem, ViaItem};
use crate::vias::{carrying_sizes, via_sizes, ViaSize};
use std::collections::BTreeMap;
use std::ops::ControlFlow;

/// Layer runs and via intervals of one wire, derived from the P3 events.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// Signal-layer index of each run, in wire order.
    pub layers: Vec<usize>,
    /// Between run `i` and `i + 1`: the traversals `(ka, kb)` bounding the via interval.
    pub vias: Vec<(usize, usize)>,
    /// The traversal P3/P4 planned for each via ([`super::refine::CapModel::via_k`]); the
    /// drawing tries that triangle first. Empty: no plan (the drawing's own order).
    pub at: Vec<usize>,
}

/// The layer runs of a wire from its events `(traversal, fraction, layer)`; a wire without
/// events lies on the bottom layer. O(events).
pub fn plan(ev: &[(usize, f64, i32)], n_layers: usize) -> Plan {
    let Some(first) = ev.first() else {
        return Plan { layers: vec![n_layers - 1], vias: Vec::new(), at: Vec::new() };
    };
    let mut layers = vec![first.2 as usize];
    let mut vias = Vec::new();
    for w in ev.windows(2) {
        if w[1].2 != w[0].2 {
            vias.push((w[0].0, w[1].0));
            layers.push(w[1].2 as usize);
        }
    }
    let at = vias.iter().map(|&(a, b)| super::refine::mid_k(a, b)).collect();
    Plan { layers, vias, at }
}

/// Funnel (string pulling) from `s` to `e` through `portals` `(left, right)`, seen along the
/// travel direction: [`super::funnel::funnel`] (exact predicates; a run that starts in front of
/// its first portal or ends behind its last comes back to touch it), corners only. The same
/// corners as the taut paths of [`super::pack`]: ends an ulp off a shared vertex are snapped in
/// the funnel itself (relative tolerance, so no absolute distance here, which dropped genuine
/// corners of nm-sized features); only repeated points go (a zero-length run is one point).
/// O(portals).
pub fn funnel(s: Vec2, e: Vec2, portals: &[(Vec2, Vec2)]) -> Vec<Vec2> {
    let mut ports = Vec::with_capacity(portals.len() + 2);
    ports.push((s, s));
    ports.extend_from_slice(portals);
    ports.push((e, e));
    let mut pts: Vec<Vec2> = super::funnel::funnel(&ports).into_iter().map(|c| c.0).collect();
    pts.dedup();
    pts
}

/// Crossing of the polyline `pl` with the segment `p-q`: the distance from `p` along it; of
/// several, the one nearest to `near`. O(segments).
pub(super) fn crossing(pl: &[Vec2], p: Vec2, q: Vec2, near: f64) -> Option<f64> {
    let d2 = q - p;
    let len = d2.len().max(1.0);
    let mut best: Option<f64> = None;
    for s in pl.windows(2) {
        let (a, c) = (s[0], s[1]);
        let d1 = c - a;
        let den = d1.cross(d2);
        if den.abs() < 1e-9 {
            continue;
        }
        let t = (p - a).cross(d2) / den;
        let u = (p - a).cross(d1) / den;
        if (-1e-9..=1.0 + 1e-9).contains(&t) && (-1e-9..=1.0 + 1e-9).contains(&u) {
            let x = u * len;
            if best.is_none_or(|b| (x - near).abs() < (b - near).abs()) {
                best = Some(x);
            }
        }
    }
    best
}

/// The segments `a-b` and `c-d` cross properly (not at an end point, not collinear).
pub(super) fn seg_proper(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let (d1, d2) = (b - a, d - c);
    let den = d1.cross(d2);
    if den.abs() < 1e-9 {
        return false;
    }
    let t = (c - a).cross(d2) / den;
    let u = (c - a).cross(d1) / den;
    t > 1e-9 && t < 1.0 - 1e-9 && u > 1e-9 && u < 1.0 - 1e-9
}

/// Exact sign of the orientation of `c` against the line `a -> b` (+1 left, -1 right, 0 on it):
/// Shewchuk's adaptive `orient2d` (robust crate), exact for every f64 input. O(1).
fn orient_sign(a: Vec2, b: Vec2, c: Vec2) -> i8 {
    let o = robust::orient2d(robust::Coord { x: a.x, y: a.y }, robust::Coord { x: b.x, y: b.y }, robust::Coord { x: c.x, y: c.y });
    if o > 0.0 {
        1
    } else if o < 0.0 {
        -1
    } else {
        0
    }
}

fn sgn(x: f64) -> i8 {
    if x > 0.0 {
        1
    } else if x < 0.0 {
        -1
    } else {
        0
    }
}

/// Round j: the segment `p0 p1`, translated by the infinitesimal vector `(e, e^2)`, crosses the
/// segment `q0 q1`. A symbolic perturbation (simulation of simplicity, Edelsbrunner & Muecke 1990,
/// ACM TOG 9(1) pp. 66-104, not in docs/literature): the orientation signs are exact
/// ([`orient_sign`], Shewchuk 1997 pp. 36-40, docs/literature/shewchuk1997-robust-predicates.pdf);
/// a zero one is decided by the translation's leading term, so afterwards no end point lies on the
/// other segment and no two segments are collinear. A whole polyline translated this way gives
/// every contact one answer: a crossing through a vertex of either polyline counts once, a
/// touch-and-return or a collinear stretch an even number of times. So the count of a closed loop
/// (two runs with the same ends) against a path, mod 2, is exact: the even-odd rule of the loop at
/// the path's two ends (Erickson, docs/literature/erickson-shortest-homotopic.html, "Crossing
/// Sequences", paths in general position). [`seg_proper`]'s tolerance window is not (verifier
/// round i: a crossing through a vertex counted 0). Zero-length segments never cross. O(1).
pub(super) fn seg_cross_sos(p0: Vec2, p1: Vec2, q0: Vec2, q1: Vec2) -> bool {
    // A zero-length segment gets one side for both ends (0 both before and after the translation
    // of a point segment's own line), so it never crosses: no special case.
    let (dp, dq) = (p1 - p0, q1 - q0);
    // orient(q0, q1, p + t) = orient(q0, q1, p) + dq.x e^2 - dq.y e
    let side_q = |p: Vec2| match orient_sign(q0, q1, p) {
        0 if dq.y != 0.0 => -sgn(dq.y),
        0 => sgn(dq.x),
        s => s,
    };
    // orient(p0 + t, p1 + t, q) = orient(p0, p1, q) + dp.y e - dp.x e^2
    let side_p = |q: Vec2| match orient_sign(p0, p1, q) {
        0 if dp.y != 0.0 => sgn(dp.y),
        0 => -sgn(dp.x),
        s => s,
    };
    side_q(p0) != side_q(p1) && side_p(q0) != side_p(q1)
}

/// Crossings of the polyline `poly` with the segment `a b` ([`seg_cross_sos`]: `poly` translated
/// by an infinitesimal vector, exact signs, no distance threshold). Mod 2 it is the side invariant
/// of an undrawn wire's path between two runs with the same end points: the round-i class test
/// ([`competitor_keeps_class`]; the reference paths are whole polylines whose ends are the other
/// wire's terminals, which no run touches), so the comparison is exact. Not (yet) the seq
/// drawing's parity readers, which keep [`seg_proper`] (round j, parked, design note needed):
/// the via side test ([`Drawer::via_side_ok`]) asks on which side of a chord a free point (a via
/// site) lies, and the taut pull's guards ([`Drawer::pull_taut`]) are single segments whose ends
/// (pass points, via centres) a run may touch; there the translation decides a contact at a
/// segment's end arbitrarily (esp and qmtech via sites, bornhack +3V3 at main 385e043). O(|poly|).
pub(super) fn proper_crossings(poly: &[Vec2], a: Vec2, b: Vec2) -> usize {
    poly.windows(2).filter(|x| seg_cross_sos(x[0], x[1], a, b)).count()
}

pub(super) use crate::geom::dist::seg_dist;

/// Distance from `p` to the convex polygon `poly` (0 inside).
pub(super) fn poly_dist(p: Vec2, poly: &[Vec2]) -> f64 {
    let n = poly.len();
    let mut inside = true;
    let mut d = f64::INFINITY;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (b - a).cross(p - a) < 0.0 {
            inside = false;
        }
        d = d.min(seg_dist(p, a, b));
    }
    if inside {
        0.0
    } else {
        d
    }
}


/// Closest points of the segments `a1-b1` and `a2-b2`: `(distance, point on 1, point on 2)`.
pub(super) fn seg_seg(a1: Vec2, b1: Vec2, a2: Vec2, b2: Vec2) -> (f64, Vec2, Vec2) {
    let (d1, d2) = (b1 - a1, b2 - a2);
    let den = d1.cross(d2);
    if den.abs() > 1e-9 {
        let t = (a2 - a1).cross(d2) / den;
        let u = (a2 - a1).cross(d1) / den;
        if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
            let p = a1 + d1 * t;
            return (0.0, p, p);
        }
    }
    let near = |p: Vec2, a: Vec2, b: Vec2| {
        let d = b - a;
        let l2 = d.len2();
        let t = if l2 > 0.0 { ((p - a).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
        a + d * t
    };
    let mut best = (f64::INFINITY, a1, a2);
    for (p, on_first) in [(a1, false), (b1, false), (a2, true), (b2, true)] {
        let (q, r) = if on_first { (p, near(p, a1, b1)) } else { (p, near(p, a2, b2)) };
        let d = (q - r).len();
        if d < best.0 {
            best = if on_first { (d, r, q) } else { (d, q, r) };
        }
    }
    best
}

/// A copper object the drawn centre lines must keep away from (static: pads, holes, board edge,
/// foreign shapes, keepouts; dynamic: copper accepted so far).
#[derive(Clone, Debug)]
pub(super) struct Ent {
    pub(super) core: Core,
    /// Radius around the core that is copper (half width of a track, radius of a via).
    pub(super) grow: f64,
    /// Bit per signal layer the object is on.
    pub(super) mask: u64,
    /// `None`: an obstacle for every net.
    pub(super) net: Option<i32>,
    /// Clearance the object itself demands (nm).
    pub(super) clear: f64,
    /// The demanded clearance replaces the wire's own (holes, board edge, keepouts).
    pub(super) fixed: bool,
    pub(super) live: bool,
    /// A copper shape (footprint polygon), not a pad: vias keep their hole clearance to it.
    pub(super) shape: bool,
    /// CB-2: the drill (nm) of a via the drawing placed (0: none): a via's drill keeps KiCad's
    /// `hole_to_hole` from it, own net included ([`Drawer::point_room`]). The board's static drills
    /// are [`super::state::Projection::holes`].
    pub(super) drill: f64,
}

#[derive(Clone, Debug)]
pub(super) enum Core {
    Poly(Vec<Vec2>),
    Seg(Vec2, Vec2),
    Pt(Vec2),
}

pub(super) fn bbox_of(pts: &[Vec2]) -> Aabb {
    let (mut lo, mut hi) = (pts[0], pts[0]);
    for p in pts {
        lo = Vec2 { x: lo.x.min(p.x), y: lo.y.min(p.y) };
        hi = Vec2 { x: hi.x.max(p.x), y: hi.y.max(p.y) };
    }
    Aabb { min: lo, max: hi }
}

/// Even-odd point in a polygon (any shape).
fn inside_poly(p: Vec2, poly: &[Vec2]) -> bool {
    super::state::point_in_poly(p, poly)
}

/// `(distance, closest point on the core, closest point on the segment)` from `a-b` to `core`.
pub(super) fn seg_core(a: Vec2, b: Vec2, core: &Core) -> (f64, Vec2, Vec2) {
    match core {
        Core::Pt(p) => {
            let d = b - a;
            let l2 = d.len2();
            let t = if l2 > 0.0 { ((*p - a).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let c = a + d * t;
            ((c - *p).len(), *p, c)
        }
        Core::Seg(c, d) => seg_seg(a, b, *c, *d),
        Core::Poly(poly) => {
            let n = poly.len();
            if inside_poly(a, poly) || inside_poly(b, poly) {
                let c = if inside_poly(a, poly) { a } else { b };
                let mut best = (f64::INFINITY, c);
                for i in 0..n {
                    let (u, v) = (poly[i], poly[(i + 1) % n]);
                    let d = v - u;
                    let l2 = d.len2();
                    let t = if l2 > 0.0 { ((c - u).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
                    let q = u + d * t;
                    if (q - c).len() < best.0 {
                        best = ((q - c).len(), q);
                    }
                }
                return (0.0, best.1, c);
            }
            let mut best = (f64::INFINITY, a, a);
            for i in 0..n {
                let r = seg_seg(a, b, poly[i], poly[(i + 1) % n]);
                if r.0 < best.0 {
                    best = (r.0, r.2, r.1);
                }
            }
            best
        }
    }
}

/// Distance between the segments `a1-b1` and `a2-b2` (0 when they cross).
/// The point of the polylines `trunk` nearest to `p`, with the unit directions of the trunk
/// leaving it (two inside a segment, one or two at a vertex). `None` without a segment.
fn trunk_foot(trunk: &[&[Vec2]], p: Vec2) -> Option<(Vec2, Vec<Vec2>)> {
    let mut best: Option<(f64, Vec2, usize, usize, f64)> = None;
    for (ri, pts) in trunk.iter().enumerate() {
        for i in 0..pts.len().saturating_sub(1) {
            let (a, b) = (pts[i], pts[i + 1]);
            let ab = b - a;
            if ab.len2() < 1.0 {
                continue;
            }
            let t = ((p - a).dot(ab) / ab.len2()).clamp(0.0, 1.0);
            let q = a + ab * t;
            let d = (q - p).len();
            if best.is_none_or(|x| d < x.0) {
                best = Some((d, q, ri, i, t));
            }
        }
    }
    let (_, q, ri, i, t) = best?;
    let pts = trunk[ri];
    let mut arms = Vec::new();
    let mut push = |d: Vec2| {
        if let Some(u) = d.unit() {
            arms.push(u);
        }
    };
    // Away from q along the trunk on either side (a vertex counts as the nearer segment end).
    let back = if t <= 1e-9 { i.checked_sub(1).map(|j| pts[j]) } else { Some(pts[i]) };
    let fwd = if t >= 1.0 - 1e-9 { pts.get(i + 2).copied() } else { Some(pts[i + 1]) };
    if let Some(x) = back {
        push(x - q);
    }
    if let Some(x) = fwd {
        push(x - q);
    }
    Some((q, arms))
}

/// The failure reason of a run for which no attempt of the drawing ladder produced copper to
/// check (the exact path found none and no later attempt ran): a drawing failure, so the
/// never-drop pass draws it ([`Options::allow_violations`](crate::model::Options)). O(layers).
/// The reason a run that drew nothing fails with: the last attempt's own reason, or, when no
/// attempt produced copper to check (an empty reason), [`no_run_reason`] (M6 F-1: never blank, so
/// the never-drop pass, keyed on "drawing:", draws the wire and the report says why). O(layers).
pub fn failed_run_reason(last: String, model: &BoardModel, lid: u32) -> String {
    if last.is_empty() {
        no_run_reason(model, lid)
    } else {
        last
    }
}

pub fn no_run_reason(model: &BoardModel, lid: u32) -> String {
    format!(
        "drawing: no run found on layer {} (the exact taut path had no legal result and no other attempt gave one)",
        model.layers.iter().find(|l| l.id == lid).map_or(lid.to_string(), |l| l.name.clone())
    )
}

/// How many run vertices the fuse pass tries per wire end and trunk (main's `take(8)`, one link per vertex).
pub const FUSE_VERTEX_CAP: usize = 8;

/// The candidates of the `cap` best vertices (best = first in the gain order), in their order: every shape
/// of those vertices is kept, also one that comes after a later vertex's first candidate (fuse-octi r4: a
/// running filter dropped the later shapes of an early vertex once a 9th vertex had appeared). O(n cap).
pub fn fuse_cap(c: Vec<(f64, f64, usize, Vec<Vec2>)>, cap: usize) -> Vec<(f64, f64, usize, Vec<Vec2>)> {
    let mut seen: Vec<usize> = Vec::new();
    for x in &c {
        if !seen.contains(&x.2) && seen.len() < cap {
            seen.push(x.2);
        }
    }
    c.into_iter().filter(|x| seen.contains(&x.2)).collect()
}

/// One wire end in the fuse pass's queue (fuse-octi r4, M1): `key` = the price gain of its best
/// LEGAL fuse (`-inf`: none) as evaluated at the queue's version `stamp` (the version counts the
/// fuses taken; a key older than its net's last fuse is stale: that fuse moved trunks and anchors
/// or took a pad, so it may be too high or too low; [`lazy_taken`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FuseKey {
    pub key: f64,
    pub stamp: usize,
    pub w: WireId,
    pub end: usize,
    pub net: i32,
}

/// The fuse queue's next step ([`lazy_next`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LazyStep {
    /// Take the end at this index: its key is fresh and the best.
    Take(usize),
    /// Evaluate the end at this index again on the current copper (its key is stale).
    Reeval(usize),
    Done,
}

/// The best-first order of the fuse pass with lazy re-evaluation (fuse-octi r4, M1; after the
/// accelerated greedy of Minoux 1978, "Accelerated greedy algorithms for maximizing submodular set
/// functions", LNCIS 7, pp. 234-243, and CELF, Leskovec et al. 2007, KDD, sec. 4.1: keep the keys,
/// make again only those a step made stale): the end with the best key goes first (ties by wire id,
/// then end: deterministic). A stale key is made again before anything is taken: a fuse can raise
/// as well as lower the gains of its own net (its new link is copper the next foot can land on; its
/// foot is an anchor; it took a pad), so a stale key is no bound (the submodular case of Minoux's
/// lazy test does not hold) and only the stale ones are made again ([`lazy_taken`]: the net of the
/// last fuse). Two wires that meet at one pad can fuse only one of them, so the large legal gain must
/// go first whatever the wire ids (fuse-octi r3: an id order let a 2.7 mm fuse block a 43 mm one on
/// qmtech JS1_2). `Done` once every end left has a fresh `-inf` (no legal candidate). O(pool).
pub fn lazy_next(pool: &[FuseKey], version: usize) -> LazyStep {
    if let Some(i) = (0..pool.len()).filter(|&i| pool[i].stamp != version).min_by_key(|&i| (pool[i].w, pool[i].end)) {
        return LazyStep::Reeval(i);
    }
    (0..pool.len())
        .filter(|&i| pool[i].key.is_finite())
        .min_by(|&a, &b| {
            let (x, y) = (&pool[a], &pool[b]);
            y.key.total_cmp(&x.key).then(x.w.cmp(&y.w)).then(x.end.cmp(&y.end))
        })
        .map_or(LazyStep::Done, LazyStep::Take)
}

/// After a fuse of net `net` at queue version `version`: the new version; the keys of the other
/// nets that were fresh stay fresh (a fuse changes the candidates of its own net only: its trunks,
/// anchors and pads; its copper can block another net's candidate, which [`Drawer::refit_run`]
/// finds when that one is taken, and then it is evaluated again). Known limit (r5 verifier L3): a
/// fuse also FREES the room its old copper took, so another net's candidate that was illegal there
/// can become legal; its key stays the lower one it had (deterministic, at worst a smaller fuse than
/// possible for that end; re-pricing every net after each fuse costs a pass per fuse). O(pool).
pub fn lazy_taken(pool: &mut [FuseKey], version: usize, net: i32) -> usize {
    for k in pool.iter_mut() {
        if k.net != net && k.stamp == version {
            k.stamp = version + 1;
        }
    }
    version + 1
}

/// The style the fuse prices its links with: the octilinear style's config and the wire's pitch
/// (w + s, nm: the jog leg), `None` in the smooth style (the fuse is then length and junction
/// angle only). O(1).
pub fn fuse_style(octilinear: bool, cfg: &super::octi::OctiCfg, pitch: f64) -> Option<(&super::octi::OctiCfg, f64)> {
    octilinear.then_some((cfg, pitch))
}

/// pad-centre-price: the pad-end price of a fused run in mm (`[factors] pad_off_centre`, new
/// minus old run comes off the gain); `None` = off (main's gain).
pub type EndPrice<'a> = Option<&'a dyn Fn(&[Vec2]) -> f64>;

/// Shortcuts of a branch run onto its trunk (D6b fuse; TopoR's FreeStyle auto move of T-points,
/// black-box E8c-E8e): `run` starts on the trunk's copper (`trunk`, the trunk's polylines on the
/// run's layer, math frame); leaving the trunk at the foot `q` of a later vertex `run[i]`
/// instead replaces `run[0..=i]` by a link `q -> run[i]`. Price per candidate (mm): its length
/// plus the `junction_angle` price `jw x ws_mm x psi(angle to the trunk)`, and with `style`
/// (`[drawing] style = "octilinear"`: the DP's prices and the wire's pitch w + s, nm) the
/// octilinear DP's style price of the whole run ([`super::octi::style_price`]: bends, jogs, acute
/// bends, `any_angle` per stretch), so a fuse prices on the first draw's scale (octi-bundle r2,
/// the user's A1c rule: every redraw path uses the first draw's rules). With `style` the links
/// are the DP's connectors ([`super::octi::link_shapes`]: straight, two elbows, two centred Zs)
/// and the straight any-angle link, which pays `any_angle` (allowed, graded, no cutoff); without,
/// the straight link only. Returns the candidates that are cheaper than the run as it is, the
/// cheapest first, as `(price gain, length gain mm, i, new run)`: the price gain is the length
/// gain plus the junction-angle and style price gains (a price, not a length: psi grows without
/// bound as the branch leaves the trunk tangentially). The caller checks each with the full
/// checker (every clearance against all drawn copper, [`Drawer::refit_run`]).
/// O(run vertices x (trunk segments + shapes x run vertices)).
/// pad-centre-price (`[factors] pad_off_centre`): `end_mm` = the pad-end price (mm) of a run (its
/// T point off the centre of a pad of its net, its far end leg one KiCad's Cleanup deletes inside
/// the wire's own pad); a candidate's gain loses `end_mm(new run) - end_mm(run)` (None: no such
/// price, the gains as before).
#[allow(clippy::type_complexity)]
pub fn fuse_candidates(run: &[Vec2], trunk: &[&[Vec2]], ws_mm: f64, jw: f64, style: Option<(&super::octi::OctiCfg, f64)>, end_mm: EndPrice) -> Vec<(f64, f64, usize, Vec<Vec2>)> {
    let price = |dir: Vec2, arms: &[Vec2]| -> f64 {
        let Some(u) = dir.unit() else { return 0.0 };
        if arms.is_empty() || jw <= 0.0 {
            return 0.0;
        }
        let deg = arms.iter().map(|a| a.dot(u).clamp(-1.0, 1.0).acos().to_degrees()).fold(180.0, f64::min);
        jw * ws_mm * super::factors::junction_psi(deg)
    };
    let style_mm = |pts: &[Vec2]| -> f64 { style.map_or(0.0, |(cfg, pitch)| super::octi::style_price(cfg, pitch, pts) / 1e6) };
    let mut out = Vec::new();
    if run.len() < 2 {
        return out;
    }
    let Some((_, arms0)) = trunk_foot(trunk, run[0]) else { return out };
    let mut along = 0.0;
    let old0 = price(run[1] - run[0], &arms0);
    // The run as drawn may hold a piece the style forbids (kept where nothing else fitted): it is
    // priced with the bans lifted; a reversal in it (no finite price) leaves the style out of the
    // comparison, as without `style`.
    let old_style = style.map_or(0.0, |(cfg, pitch)| {
        let soft = super::octi::OctiCfg { any_forbidden: false, acute_forbidden: false, ..*cfg };
        super::octi::style_price(&soft, pitch, run) / 1e6
    });
    for i in 1..run.len() {
        along += (run[i] - run[i - 1]).len() / 1e6;
        let Some((q, arms)) = trunk_foot(trunk, run[i]) else { continue };
        // The links q -> run[i]: the straight one, and with the style the DP's connectors.
        let mut links: Vec<Vec<Vec2>> = vec![vec![run[i]]];
        if style.is_some() && super::octi::octi_dir(run[i] - q).is_none() {
            links.extend(super::octi::link_shapes(q, run[i]));
        }
        for link in links {
            let mut pts = vec![q];
            pts.extend_from_slice(&link[..link.len() - 1]);
            pts.extend_from_slice(&run[i..]);
            pts.dedup_by(|a, b| (*a - *b).len2() < 1.0);
            if pts.len() < 2 {
                continue;
            }
            let mut from = q;
            let mut d = 0.0;
            for &p in &link {
                d += (p - from).len() / 1e6;
                from = p;
            }
            let new_style = style_mm(&pts);
            if !new_style.is_finite() {
                continue;
            }
            let style_gain = if old_style.is_finite() { old_style - new_style } else { 0.0 };
            let mut gain = along + old0 - d - price(pts[1] - pts[0], &arms) + style_gain;
            if let Some(f) = end_mm {
                let pen = f(&pts) - f(run);
                if pen != 0.0 {
                    gain -= pen;
                }
            }
            if gain > 1e-3 {
                out.push((gain, along - d, i, pts));
            }
        }
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out
}

/// How far past its pad's outline a neck reaches out of the pad its run ends in (nm): above
/// KiCad's polygon error (at most ~5.6 um inside the round end at 5 um, `geom::kicad`; tidy
/// tests the same polygon), so the
/// narrow piece from the pad centre is never a track wholly inside the pad.
const NECK_PAD_OUT: f64 = 20_000.0;

/// draw-via-neck r6 (user 2026-11-26: every trace connects to the MIDDLE of its pad): the neck
/// zones of a run that ends in its own pad (`run` from that end outwards, `poly` the pad
/// outline) grown so no width step lies inside the pad. A zone that covers any part of the run
/// inside the pad (or the first `NECK_PAD_OUT` past its outline) is widened to cover all of it,
/// so the run is narrow from its end to `NECK_PAD_OUT` outside the pad. Otherwise the piece
/// between the pad centre and the step lies wholly inside the pad, KiCad's Cleanup deletes it
/// (`TRACKS_CLEANER::deleteTracksInPads`; the cleanup-safe tidy drops it first) and the trace
/// ends off the centre (qmtech one cycle: U9.9, U7.3 with neck_trim). Narrower copper on the
/// same centre line adds no violation. A run that never leaves the pad (a via in the pad) is
/// necked over its whole length when a zone covers any of it (qmtech U7.3); a run whose end is
/// not in the pad is left alone. O(zones x run points).
pub(super) fn neck_out_of_pad(neck: &mut super::exact::Neck, run: &[Vec2], poly: &[Vec2]) {
    use super::state::point_in_poly;
    if run.len() < 2 || poly.len() < 3 || !point_in_poly(run[0], poly) {
        return;
    }
    // The run inside the pad and `NECK_PAD_OUT` past its outline; all of it when the run never
    // leaves the pad (a via in the pad: one width from the centre to the via).
    let pre: Vec<Vec2> = match run.iter().position(|&p| !point_in_poly(p, poly)) {
        None => run.to_vec(),
        Some(j) => {
            let (a, b) = (run[j - 1], run[j]);
            let (mut lo, mut hi) = (0.0f64, 1.0f64);
            for _ in 0..30 {
                let m = 0.5 * (lo + hi);
                if point_in_poly(a + (b - a) * m, poly) {
                    lo = m;
                } else {
                    hi = m;
                }
            }
            let exit = a + (b - a) * hi;
            let l = (b - exit).len();
            let out = if l > 1.0 { exit + (b - exit) * (NECK_PAD_OUT.min(l) / l) } else { b };
            let mut pre: Vec<Vec2> = run[..j].to_vec();
            pre.push(exit);
            pre.push(out);
            pre
        }
    };
    for z in neck.ends.iter_mut() {
        let Some((c, r)) = *z else { continue };
        if !r.is_finite() {
            continue;
        }
        if !pre.windows(2).any(|s| seg_dist(c, s[0], s[1]) <= r) {
            continue;
        }
        let need = pre.iter().map(|&p| (p - c).len()).fold(r, f64::max);
        if need > r {
            *z = Some((c, need + 1.0));
        }
    }
}

pub fn seg_seg_dist(a1: Vec2, b1: Vec2, a2: Vec2, b2: Vec2) -> f64 {
    seg_seg(a1, b1, a2, b2).0
}

fn kicad_pt(p: Vec2) -> IVec2 {
    IVec2 { x: p.x.round() as i32, y: (-p.y).round() as i32 }
}

/// Length of a track primitive (nm; an arc by its two chords through the mid point).
fn prim_len(p: &TrackPrim) -> f64 {
    let d = |a: IVec2, b: IVec2| ((a.x as f64 - b.x as f64).powi(2) + (a.y as f64 - b.y as f64).powi(2)).sqrt();
    match *p {
        TrackPrim::Seg { a, b } => d(a, b),
        TrackPrim::Arc { start, mid, end } => d(start, mid) + d(mid, end),
    }
}

/// neck-regrow r6: the track widths `ws` (nm, lengths `ls`, in order from one end of a wire to
/// the other) made monotone by narrowing only, or `None` when they are monotone already (within
/// 0.5 nm). Of the two narrowings, the running minimum from the start (never wider again towards
/// the end) and from the end, the one that narrows less (sum of narrowed width x length; the
/// running minimum from the start on a tie). A narrow | full | narrow profile becomes one neck
/// over the whole wire at the end necks' widths. O(n).
pub(super) fn monotone_widths(ws: &[f64], ls: &[f64]) -> Option<Vec<f64>> {
    let n = ws.len();
    let mut pre = ws.to_vec();
    for i in 1..n {
        pre[i] = pre[i].min(pre[i - 1]);
    }
    let mut suf = ws.to_vec();
    for i in (0..n.saturating_sub(1)).rev() {
        suf[i] = suf[i].min(suf[i + 1]);
    }
    let cost = |v: &[f64]| ws.iter().zip(v).zip(ls).map(|((a, b), l)| (a - b) * l).sum::<f64>();
    let pick = if cost(&pre) <= cost(&suf) { pre } else { suf };
    pick.iter().zip(ws).any(|(a, b)| *a < b - 0.5).then_some(pick)
}

/// neck-regrow r6: the necked stretches of a wire's tracks (widths `ws` nm, lengths `ls`, in
/// path order): every maximal run of tracks narrower than `nominal` (by more than 0.5 nm), as
/// `(first track, last track, narrowest width, length)`. O(n).
pub(super) fn neck_stretches(ws: &[f64], ls: &[f64], nominal: f64) -> Vec<(usize, usize, f64, f64)> {
    let mut out: Vec<(usize, usize, f64, f64)> = Vec::new();
    for (k, (&x, &l)) in ws.iter().zip(ls).enumerate() {
        if x >= nominal - 0.5 {
            continue;
        }
        match out.last_mut() {
            Some(s) if s.1 + 1 == k => {
                s.1 = k;
                s.2 = s.2.min(x);
                s.3 += l;
            }
            _ => out.push((k, k, x, l)),
        }
    }
    out
}

/// A track item for the segment `a -> b` (math frame in, KiCad frame out).
/// Clearance a via of `net` (copper diameter `d`, drill `drill`, nm) demands around its copper
/// disc: the net's copper clearance, or more where the hole clearance to its drill
/// ([`crate::model::Rules::via_hole_clear`]) reaches further (`drill / 2 + hole clearance >
/// d / 2 + clearance`, e.g. a 0.4 / 0.3 mm via with 0.2 mm clearance and 0.254 mm hole
/// clearance). Both are discs about the via centre.
/// The same rule as the plan's ([`crate::vias::via_need_copper`], 5.4 task 1: one function).
pub fn via_clear(model: &BoardModel, net: i32, d: i64, drill: i64) -> f64 {
    crate::vias::via_need_copper(&model.rules, net, ViaSize { d, drill }, 0.0, 0.0) - 0.5 * d as f64
}

pub fn track_item(net: i32, layer: u32, w: f64, a: Vec2, b: Vec2, wire: Option<usize>) -> Item {
    Item::Track(TrackItem {
        net,
        layer,
        width: w.round() as i64,
        prim: TrackPrim::Seg { a: kicad_pt(a), b: kicad_pt(b) },
        group: None,
        wire,
    })
}

/// A through-via item at `at` (math frame in).
pub fn via_item(net: i32, at: Vec2, size: ViaSize, wire: Option<usize>) -> Item {
    let p = kicad_pt(at);
    Item::Via(ViaItem {
        kind: "via".into(),
        net,
        at: crate::model::Pt { x: i64::from(p.x), y: i64::from(p.y) },
        d: size.d,
        drill: size.drill,
        layers: Vec::new(),
        group: None,
        wire,
    })
}

/// Fractions along each pass's edge `(lo, hi, nominal)`, by pass id (`NaN` for a pass that is
/// not packed).
#[derive(Clone, Debug, Default)]
pub struct Intervals {
    pub lo: Vec<f64>,
    pub hi: Vec<f64>,
    pub nom: Vec<f64>,
}

/// Why a run was rejected (drawing-yield diagnosis, plan S2c item 1). `class`:
/// `packing` (a pass lies on an edge whose demand exceeds its room), `repair` (the funnel
/// through the intervals was clean, or the violation lies at a vertex the repair inserted),
/// `chord` (a segment of the funnel itself cuts an obstacle's clearance and the repair did not
/// fix it).
#[derive(Clone, Debug, Default)]
pub struct Diag {
    pub wire: WireId,
    pub net: i32,
    pub layer: usize,
    pub width_nm: f64,
    pub passes: usize,
    /// Passes `k0..k1` of the rejected run.
    pub k0: usize,
    pub k1: usize,
    pub over_passes: usize,
    pub class: &'static str,
    pub against: String,
    pub gap_nm: i64,
    pub req_nm: i64,
    /// Midpoint of the violating segment of the last attempt.
    pub at: Vec2,
    pub from: Vec2,
    pub to: Vec2,
    /// Per attempt: the funnel before the repair violates.
    pub pre_bad: [bool; 3],
    pub bumps: usize,
    /// The exact search also found no path with the drawn copper ignored: the topology does not
    /// fit the static board (pads, holes, edge, keepouts, existing copper) at this width.
    pub static_infeasible: bool,
    /// The violated object is a via the router placed (diagnosis: does a wire lose to a via?).
    pub against_via: bool,
}

/// The plan's crossings of one wire with other nets: `(traversal, other net, other wire's layer
/// there or -1 = open)` ([`Drawer::class_crossings`], read by [`Drawer::via_reach`]).
pub type ClassCrossings = std::collections::BTreeSet<(usize, i32, i32)>;

/// DR-7: the per-wire inputs of [`Drawer::place_vias`]'s rungs.
struct ViaCx {
    net: i32,
    /// The sizes the legal rungs try (net class first; with the room-driven size choice only the
    /// ones whose drill carries the trace, [`carrying_sizes`]).
    sizes: Vec<ViaSize>,
    /// Every size (r8: never drop's forced via may take one that does not carry, priced).
    all_sizes: Vec<ViaSize>,
    /// The net class via's diameter (nm).
    class_d: f64,
    /// P6: the other nets' wires the plan crosses the wire with (their traversal here).
    xs: Vec<(usize, WireId)>,
    /// The plan's crossings of the wire ([`Drawer::class_crossings`]).
    crossed: ClassCrossings,
}

/// The last step of a run's attempt ladder: the ERBS the M3 length factor parked
/// ([`RunTry::kept`]), drawn when no sequential run was legal.
const ERBS_KEPT: isize = 6;

/// The plan neck the drawing realised on a run: (width, length per neck zone).
type NeckOut = Option<(f64, [f64; super::exact::NECK_ZONES])>;

/// A run's copper: its points, items and realised plan neck.
type RunCopper = (Vec<Vec2>, Vec<Item>, NeckOut);

/// DR-5: one run of a wire being drawn: run `r` of `0..=last`, traversals `k0..k1`, from `s` to
/// `e` on `layer` (KiCad layer id `lid`).
struct Run {
    r: usize,
    last: usize,
    k0: usize,
    k1: usize,
    s: Vec2,
    e: Vec2,
    layer: usize,
    lid: u32,
    /// M-C: the plan's necked stretches (width in P2); the drawing realises them.
    pneck: Option<super::exact::Neck>,
    /// M3 `[drawing] realise = "erbs"`: the run's ERBS (attempt -1) and its band length.
    band: Option<Vec<Vec2>>,
    band_len: f64,
    /// Why the run would not be drawn from its band (`super::joint::CutClass`).
    cut: super::joint::CutClass,
}

/// DR-5: what a run's attempts leave for the later ones (and the failure report).
#[derive(Default)]
struct RunTry {
    /// TW2: the run's band as the joint commit reserved it (`super::joint`): attempt -1 adopts its
    /// committed copper (`adopt`) instead of checking it against the copper drawn so far.
    res: Option<super::joint::Reserved>,
    adopt: Option<Vec<usize>>,
    /// The drawn run is the ERBS's octilinear form; the octilinear form hit a reserved band.
    erbs_octi: bool,
    octi_vs_band: bool,
    /// M3 length factor: a legal ERBS priced past its band waits here while the ladder draws a
    /// sequential run to compare (`erbs_vs_sequential`); the last step ([`ERBS_KEPT`]) draws it
    /// when no sequential run was legal. Nothing is committed while it waits, so its check
    /// stands. (price, length, points, items, plan neck)
    #[allow(clippy::type_complexity)]
    kept: Option<(f64, f64, Vec<Vec2>, Vec<Item>, NeckOut)>,
    /// Force mode (M-B1): every attempt's copper with its violations, the cheapest wins.
    /// nd-perf F1: a candidate with violations is priced only when the selection needs it.
    cands: Vec<ForcedCand>,
    last_reason: String,
    last_viol: Option<Violation>,
    tried: Vec<Vec<Vec2>>,
}

/// The via search's cheapest legal site out of the plan's class: (price, room, traversal, centre,
/// size, reach short depth).
type OobSite = (f64, f64, usize, Vec2, ViaSize, f64);

/// Counters of the drawing: which method produced each accepted run.
#[derive(Clone, Copy, Debug, Default)]
pub struct DrawStats {
    /// Runs accepted from the exact taut path.
    pub exact_ok: usize,
    /// draw-via-neck C: runs re-anchored at their pad's tip when drawn (`[drawing] pad_tip_anchor`).
    pub tip_anchored: usize,
    /// Attempts where the exact search found no path (or hit its cap).
    pub exact_none: usize,
    /// Runs accepted only by S2a's funnel + repair fallback.
    pub fallback_ok: usize,
    /// Seconds spent in the exact search (successful or not).
    pub exact_s: f64,
    /// Never drop (M-B1): runs drawn by force, by the candidate that won: the exact path with the
    /// clearance relaxed, a funnel before the repair, one of the normal attempts.
    pub forced_relaxed: usize,
    /// bundle-turn (2): of `forced_relaxed`, the runs relaxed only at the bottleneck's objects
    /// ([`Drawer::exact_fix_local`]).
    pub forced_relax_local: usize,
    /// bundle-turn r3 (cpu): the forms the straightening ([`Drawer::octi_straighten`]) handed to
    /// [`Drawer::refit_run`]; a run the re-fit refuses whatever the form is skipped, no trial.
    pub straighten_trials: usize,
    pub forced_funnel: usize,
    pub forced_attempt: usize,
    /// forced-draw: forced runs drawn in their octilinear form (the cheaper by
    /// [`forced_form_key`]), and the forced runs that keep free-angle stretches (their number and
    /// length, mm): their octilinear form costs more (or there is none).
    pub forced_octi: usize,
    pub forced_free_runs: usize,
    pub forced_free_stretches: usize,
    pub forced_free_mm: f64,
    /// neck-regrow r6 ([`Drawer::monotone_necks`]): wires whose tracks were narrowed to a
    /// monotone width profile (never wider again after a neck) and the narrowed length (mm).
    pub mono_wires: usize,
    pub mono_mm: f64,
    /// defaults-flip-a1: pad-end stubs `monotone_necks` narrowed and moved out of KiCad's in-pad
    /// delete (`joint::stub_out_of_pad`).
    pub mono_stubs: usize,
    /// M-45: runs redrawn octilinear; octilinear runs the checker rejected (the taut run kept);
    /// seconds in the octilinear search.
    pub octi_ok: usize,
    pub octi_rejected: usize,
    pub octi_s: f64,
    /// first-draw-45 P1: in the runs drawn octilinear, octilinear pieces of the taut path kept as
    /// drawn where the DP's leg test refused them, and of those the ones below the clearance.
    pub octi_asis: usize,
    pub octi_asis_below: usize,
    /// 5.4: vias placed at the plan's own site / planned sites that broke a rule there (searched).
    pub planned_sites: usize,
    pub planned_sites_missed: usize,
    /// 5.4 task 2 (plan vs drawn vias): vias of the plan placed by the drawing's own site search
    /// (no planned site, or the planned one not free), and by force (never drop, M-B1), per
    /// committed via (a wire drawn again counts again; the summary uses the final wires).
    pub via_searched: usize,
    pub via_forced: usize,
    /// Vias placed out of the plan's class ([`Drawer::via_reach`]): no site in the class was found
    /// at all, so the cheapest one outside it was taken (counted in the plan-vs-drawn summary).
    pub via_out_of_class: usize,
    /// P6 (c): vertices the taut pull removed from drawn runs ([`Drawer::pull_taut`]).
    pub pulled: usize,
    /// M3 `[drawing] realise = "erbs"`: runs drawn from their ERBS; runs whose ERBS the checker
    /// rejected (the sequential attempts drew them: the fallback); runs without an ERBS (a
    /// branch ending on its trunk, a moved junction, a stretch the measurement could not band).
    pub erbs_ok: usize,
    pub erbs_fallback: usize,
    pub erbs_none: usize,
    /// Of `erbs_ok`: drawn in the ERBS's octilinear form because the any-angle ERBS missed the
    /// clearance to octilinear copper drawn before it.
    pub erbs_octi: usize,
    /// M3 length factor ([`erbs_length_price`]): legal ERBS whose price passed `B (1 + g)`, so a
    /// sequential run was drawn to compare; of those, the ERBS a cheaper sequential run replaced.
    pub erbs_long: usize,
    pub erbs_long_replaced: usize,
    /// Round i: of `erbs_long`, competitors that would have replaced the ERBS but cross an undrawn
    /// wire's path with another parity than it ([`competitor_keeps_class`]): the ERBS is drawn.
    pub erbs_class_kept: usize,
    /// edge-clear ([`super::padend`]): pad ends moved off the pad centre (a track end there broke a
    /// static clearance), the largest move (nm), and the pad ends with no legal point in the pad
    /// at the wire's width (left at the centre, priced by never drop).
    pub pad_end_moved: usize,
    pub pad_end_max: f64,
    pub pad_end_none: usize,
}

/// M3 length factor (`[drawing] erbs_length_weight` k): the price of a legal ERBS of length `le`
/// over a band of length `lb`, `le (1 + k max(0, le/lb - 1)^2)`: a smooth price that grows with
/// the factor `le / lb` and is the length itself up to the band (no cutoff). The ERBS is the
/// shortest path of the band's class with the spoke tips as terminals (Dayan 1997, PDF pp. 25-26),
/// so it stays near its band where the class is right; a wound one (a wrong class, many times its
/// band) prices itself out against a sequential run. O(1).
pub fn erbs_length_price(le: f64, lb: f64, k: f64) -> f64 {
    if lb <= 0.0 {
        return le;
    }
    let x = (le / lb - 1.0).max(0.0);
    le * (1.0 + k.max(0.0) * x * x)
}

/// The sequential run that competes with a legal ERBS of price `pe` (band length `lb`,
/// `[drawing] erbs_margin` g): it is drawn only when `pe` passes `lb (1 + g)` (a sequential run of
/// the same class is not shorter than its band, so below that it cannot win), and it replaces the
/// ERBS when its own length `ls` priced at `1 + g` (the room the ERBS keeps for the others) is
/// below `pe`. `None` = not worth drawing; `Some(true)` = the sequential run replaces the ERBS.
pub fn erbs_vs_sequential(pe: f64, lb: f64, g: f64, ls: Option<f64>) -> Option<bool> {
    let g = g.max(0.0);
    if lb > 0.0 && pe <= lb * (1.0 + g) {
        return None;
    }
    Some(ls.is_some_and(|ls| ls * (1.0 + g) < pe))
}

/// Crossings ([`proper_crossings`]) of the run `run` with each path of `others` (key, path), per
/// key (the keys it crosses at least once; paths with the same key add up). The class test keys
/// by (wire, path): the parity of each path is its own invariant, two odd paths of one wire must
/// not cancel (verifier round i). O(|run| x sum |path|), boxes first.
pub fn crossings_per_wire<K: Ord + Copy>(run: &[Vec2], others: &[(K, &[Vec2])]) -> BTreeMap<K, usize> {
    let mut out = BTreeMap::new();
    if run.len() < 2 {
        return out;
    }
    let bb = |p: &[Vec2]| p.iter().fold((Vec2 { x: f64::INFINITY, y: f64::INFINITY }, Vec2 { x: f64::NEG_INFINITY, y: f64::NEG_INFINITY }), |(lo, hi), q| (Vec2 { x: lo.x.min(q.x), y: lo.y.min(q.y) }, Vec2 { x: hi.x.max(q.x), y: hi.y.max(q.y) }));
    let (rlo, rhi) = bb(run);
    for &(o, path) in others {
        if path.len() < 2 {
            continue;
        }
        let (lo, hi) = bb(path);
        if lo.x > rhi.x || hi.x < rlo.x || lo.y > rhi.y || hi.y < rlo.y {
            continue;
        }
        let n = path.windows(2).map(|b| proper_crossings(run, b[0], b[1])).sum::<usize>();
        if n > 0 {
            *out.entry(o).or_insert(0) += n;
        }
    }
    out
}

/// Round i: the sequential run competing with a legal ERBS (`erbs_vs_sequential`) is of the plan's
/// class only if, for every undrawn other-net wire, it crosses that wire's reference path as often
/// mod 2 as the ERBS does (`seq`, `erbs`: [`crossings_per_wire`] of the two runs against those
/// paths). The parity of the crossings of an arc with a cut between two fixed points (the other
/// wire's path between its terminals) is a homotopy invariant; the raw count is not (a bigon of two
/// extra crossings comes and goes with the representatives: qmtech HDMI5V crossed ADV_SCL's path
/// 4 times sequentially, 2 times as ERBS, one class). A run of the other parity takes a path the
/// plan gave that wire (a planned short once it is drawn: qmtech ADV_CLK, drawn before ADV_DE, cut
/// straight across ADV_DE's ERBS to its pad and left ADV_DE no legal geometry); it does not compete
/// and the ERBS is drawn (Dayan 1997 PDF pp. 25-26: the ERBS is a member of the class; Polubasov
/// 2010: the drawing realises the topology, it does not change it). The taut pull holds the same
/// invariant against undrawn chords ([`Drawer::pull_taut`]). Sound, not complete: a different
/// parity proves a different class, an equal one does not prove the same. O(wires crossed).
pub fn competitor_keeps_class<K: Ord>(seq: &BTreeMap<K, usize>, erbs: &BTreeMap<K, usize>) -> bool {
    seq.keys().chain(erbs.keys()).all(|o| seq.get(o).copied().unwrap_or(0) % 2 == erbs.get(o).copied().unwrap_or(0) % 2)
}

/// Round i: the reference paths of the class test ([`competitor_keeps_class`]): per wire and
/// layer its ERBS runs, or, where the wire has no ERBS on that layer (its sleeve failed, the time
/// limit), its planned path (the chords through its passes' nominal crossings and its turns; a
/// passless wire's terminal-to-terminal chord on its plan's layers, round j), so no undrawn wire
/// is skipped; segments in a grid of their boxes (a competitor is tested against the paths whose
/// boxes it meets only).
pub(super) struct ClassRef {
    paths: Vec<(WireId, usize, Vec<Vec2>)>,
    grid: Grid<(usize, usize)>,
}

/// Round i: the wires a run of wire `w` (net `net_w`) is class-tested against: every other wire
/// `o` that is alive, of another net (a same-net wire may cross it) and not drawn yet (a drawn
/// wire's reference path is not its copper; the checker sees the copper). O(1).
pub(super) fn class_test_wire(w: WireId, net_w: i32, o: WireId, o_alive: bool, o_net: i32, o_drawn: bool) -> bool {
    o != w && !o_drawn && o_alive && o_net != net_w
}

/// Round i/j: the layers of traversal `ok` (`0..=n`) of a wire with `n` passes on which its
/// planned chord is a reference path: the layers of the passes either side (`lay(j)`, `< 0` =
/// open or none), for a passless wire (`n == 0`) the layers of its plan (`plan`: terminal to
/// terminal), each once. O(plan layers).
pub(super) fn ref_trav_layers(n: usize, ok: usize, lay: &dyn Fn(usize) -> i32, plan: &[usize]) -> Vec<usize> {
    let mut ls: Vec<usize> = if n == 0 {
        plan.to_vec()
    } else {
        [if ok > 0 { lay(ok - 1) } else { -2 }, if ok < n { lay(ok) } else { -2 }].into_iter().filter(|&l| l >= 0).map(|l| l as usize).collect()
    };
    ls.sort_unstable();
    ls.dedup();
    ls
}

fn aabb_of(a: Vec2, b: Vec2) -> Aabb {
    Aabb { min: Vec2 { x: a.x.min(b.x), y: a.y.min(b.y) }, max: Vec2 { x: a.x.max(b.x), y: a.y.max(b.y) } }
}

impl ClassRef {
    /// The reference paths `(wire, layer, path)` in a grid of their segments' boxes. O(segments).
    pub(super) fn new(paths: Vec<(WireId, usize, Vec<Vec2>)>) -> Self {
        let mut grid = Grid::new(1.0e6);
        for (i, p) in paths.iter().enumerate() {
            for (k, s) in p.2.windows(2).enumerate() {
                let _ = grid.try_insert(aabb_of(s[0], s[1]), (i, k));
            }
        }
        ClassRef { paths, grid }
    }

    /// Crossings of `run` (on `layer`) with the reference paths on that layer of the wires `keep`
    /// admits, per (wire, path index). O(segments of the run x paths in their cells).
    fn crossings(&self, run: &[Vec2], layer: usize, keep: &dyn Fn(WireId) -> bool) -> BTreeMap<(WireId, usize), usize> {
        let mut ids: Vec<usize> = run.windows(2).flat_map(|s| self.grid.query(aabb_of(s[0], s[1]))).map(|(i, _)| i).collect();
        ids.sort_unstable();
        ids.dedup();
        let others: Vec<((WireId, usize), &[Vec2])> = ids.into_iter().filter_map(|i| self.paths.get(i).map(|p| (i, p))).filter(|(_, p)| p.1 == layer && keep(p.0)).map(|(i, p)| ((p.0, i), p.2.as_slice())).collect();
        crossings_per_wire(run, &others)
    }
}

/// Per-stretch widths that replace a wire's single width (the drawing witness, variant A: the
/// hand's own widths, necked where the hand necks). `pass_w` is the width of every pass for the
/// packing; `seg` the width of a drawn segment `(wire, layer, a, b)`; `min_w` the narrowest width
/// of each wire (the exact search adds clearance circles for it).
pub struct Widths<'a> {
    pub pass_w: Vec<f64>,
    pub min_w: Vec<f64>,
    #[allow(clippy::type_complexity)]
    pub seg: Box<dyn Fn(WireId, usize, Vec2, Vec2) -> f64 + Send + Sync + 'a>,
}

/// Where a pass sits in its packing: `(edge, layer, index in the lane, lmin, rmax)` (nm).
type Slot = (EdgeId, usize, usize, f64, f64);

/// The passes of one edge-layer that fits, in edge order, with the prefix sums of the required
/// spacing along the edge (`cum[i]`, pass 0 to pass `i`).
#[derive(Clone, Debug)]
struct Lane {
    pids: Vec<PassId>,
    cum: Vec<f64>,
}

/// One drawn wire.
#[derive(Clone, Debug, Default)]
pub struct WireOut {
    pub wire: WireId,
    pub ok: bool,
    pub reason: String,
    /// Tracks and vias to emit (KiCad frame).
    pub items: Vec<Item>,
    /// `(layer index, polyline)` per run (math frame).
    pub runs: Vec<(usize, Vec<Vec2>)>,
    /// Via centres and sizes, in path order.
    pub vias: Vec<(Vec2, ViaSize)>,
    pub length_nm: f64,
    /// Handles of the committed track items (for [`Drawer::uncommit`]).
    pub handles: Vec<usize>,
    /// Necked pad exits: `(pad end position, width nm, length nm)`; the wire's own width is
    /// above that of the neck.
    pub necks: Vec<(Vec2, f64, f64)>,
    /// Rules the written copper breaks (M-B1 never drop: a run or via drawn by [`Drawer::force`]
    /// on its best geometry); empty for a legal wire.
    pub viol: Vec<Viol>,
    /// TW2: how each run of `runs` came about (`realise = "erbs"`; [`super::joint::tally`]).
    pub run_src: Vec<super::joint::RunSrc>,
    /// exist-term: length (nm) of the leads drawn for continued dangling ends (in `length_nm`).
    pub lead_nm: f64,
}

impl WireOut {
    /// The wire's copper as a [`super::netconn::Piece`] of half width `half_w` (nm; vias by their radius).
    pub fn piece(&self, half_w: f64) -> super::netconn::Piece<'_> {
        super::netconn::Piece { runs: &self.runs, vias: self.vias.iter().map(|&(p, sz)| (p, sz.d as f64 / 2.0)).collect(), half_w }
    }
}

/// One violation per object and layer (a via: per object, over all its layers): the stretches of a run's segments below
/// the rule against the same object are one violation, as deep as the deepest, as long as their
/// sum, at the deepest place (a run drawn as more segments is not more violations). Order kept.
pub fn merge_viols(vs: Vec<Viol>) -> Vec<Viol> {
    let rank = |k: &str| match k {
        "short" => 3,
        "hole_clearance" => 2,
        "connection_width" => 1,
        _ => 0,
    };
    let mut out: Vec<Viol> = Vec::new();
    for v in vs {
        // A via's violation is reported per layer by the checker: one per object it is too close to.
        match out.iter_mut().find(|o| o.via == v.via && o.against == v.against && if v.via { (o.at - v.at).len() < 2.0 } else { o.layer == v.layer }) {
            Some(o) => {
                if !v.via {
                    o.len_nm += v.len_nm;
                }
                if v.depth_nm > o.depth_nm {
                    o.depth_nm = v.depth_nm;
                    o.at = v.at;
                }
                if rank(v.kind) > rank(o.kind) {
                    o.kind = v.kind;
                }
            }
            None => out.push(v),
        }
    }
    out
}

/// draw-absorb A0 (docs/dev/design/draw-absorb.md): where a drawn violation comes from, recorded
/// when the violating copper is written. Measurement only: nothing in the drawing reads it (it is
/// not part of [`Viol`]'s equality), so the copper is the same with or without it. The report
/// ([`crate::route::ViolProv`]) adds the drawn compass class and the fault class F1-F7.
#[derive(Clone, Debug, Default)]
pub struct ViolSrc {
    /// The writer: `forced_run` (a never-drop run, [`Drawer::draw_wire`]'s force branch),
    /// `forced_via` (a via placed by [`Drawer::force_via`]), `gap_kept` (a band kept across a
    /// model gap, drawn second: TW2 `erbs_gap_keep_max_mm`), `junction_join` (a branch joined to its
    /// trunk by force, D5), `diff_pair` (D7 pair realisation); empty = not recorded.
    pub mech: &'static str,
    /// The forced run's candidate ([`ForcedCand`] source): `relaxed` (exact path with the clearance
    /// relaxed), `funnel`, `erbs` (its band), `erbs_kept`, `attempt0`..`attempt5` (the ladder
    /// attempt whose copper was forced); `via` for a forced via, `band` for a gap-kept band.
    pub cand: &'static str,
    /// The forced run's octilinear form: `ok` (a form won), `rejected`, `none`, `skip`.
    pub form: &'static str,
    /// The run's band status ([`super::joint::CutClass`] name: `static`, `predicted`, `gap`,
    /// `no_band`, `junction`, `redrawn`; `kept` = a reserved band drawn second); empty without ERBS.
    pub cut: &'static str,
    /// Run index of the wire (a via: the via's index).
    pub run: usize,
    /// The run's last legal attempt failed on the via-side topology test.
    pub wrong_side: bool,
    /// The plan necks the wire (M-C plan neck).
    pub plan_neck: bool,
    /// The wire's nominal width, its floor (net class / board minimum, `State::w_min`) and the
    /// narrowest drawn track of the violating run (nm; 0 for a via).
    pub w_nm: f64,
    pub w_min_nm: f64,
    pub drawn_w_nm: f64,
    /// The router wire whose copper it hits (`None`: a pad, kept copper, the board, a shape).
    pub hit_wire: Option<WireId>,
    /// That copper was a band the joint commit reserved (its wire not drawn yet).
    pub hit_reserved: bool,
    /// The hit wire's packed room (nm) on the side away from the violation, at its pass nearest to
    /// it ([`Drawer::iv`]): how far it could give way inside its own sleeve; `None` unpacked.
    pub hit_slack_nm: Option<f64>,
}

/// A rule the written copper of a wire breaks (M-B1 never drop), priced by the `violation`
/// factor ([`super::factors::violation_amount`]). Equality leaves out `src` (a measurement).
#[derive(Clone, Debug)]
pub struct Viol {
    /// `clearance`, `short` (copper overlap), `hole_clearance`, `edge_clearance`,
    /// `connection_width` (a sliver against a pad or via of its own net).
    pub kind: &'static str,
    /// Middle of the stretch below the rule (math frame).
    pub at: Vec2,
    /// KiCad layer id.
    pub layer: u32,
    /// How far below the rule (nm); an overlap counts its whole depth.
    pub depth_nm: f64,
    /// How long the copper stays below the rule (nm; a via: its diameter).
    pub len_nm: f64,
    /// The object it is too close to (checker label: `pad:REF:NUM`, `item:N`, `edge`, ...).
    pub against: String,
    /// The violating item is a via.
    pub via: bool,
    /// draw-absorb A0: its provenance (measurement only).
    pub src: ViolSrc,
}

impl PartialEq for Viol {
    fn eq(&self, o: &Self) -> bool {
        self.kind == o.kind && self.at == o.at && self.layer == o.layer && self.depth_nm == o.depth_nm && self.len_nm == o.len_nm && self.against == o.against && self.via == o.via
    }
}

impl Viol {
    /// Units of the `violation` factor.
    pub fn amount(&self) -> f64 {
        super::factors::violation_amount(self.depth_nm, self.len_nm)
    }
}

/// The severity key of a forced run's violations: `(short amount, total amount)`. A short
/// (copper overlap, KiCad's `shorting_items`; Cleanup removes the track) is no graded judgement
/// call: a run with less short amount wins whatever its clearance amount, and a change that adds
/// or deepens a short is never taken (KiCad tools are the spec).
pub fn viol_key(vs: &[Viol]) -> (f64, f64) {
    (vs.iter().filter(|v| v.kind == "short").map(Viol::amount).sum(), vs.iter().map(Viol::amount).sum())
}

/// The DRC class of checker violation `v` of a via (`via`) or track item, as KiCad names it:
/// `edge_clearance`; a via's drill check or a via against a hole (`hole:`, `viahole:`):
/// `hole_clearance`; copper overlap or touch (gap <= 0; KiCad's `shorting_items` is `actual == 0`
/// against another net, via-site-truth r14 qm RTS's via touching U9's pad): `short`; else `clearance`. grid-snap r3: by the checker's
/// `drill` flag, not by the rule value (with the hole clearance equal to the copper clearance a
/// via's copper deficit read as `hole_clearance`). O(1).
pub fn viol_kind(v: &Violation, via: bool) -> &'static str {
    if v.against == "edge" {
        "edge_clearance"
    } else if via && (v.drill || v.against.starts_with("hole") || v.against.starts_with("viahole")) {
        "hole_clearance"
    } else if v.gap <= 0 {
        "short"
    } else {
        "clearance"
    }
}

/// The choice key of a forced via site ([`Drawer::force_via`]) with violations `vs`, the further
/// price `extra` (wrong chord side, reach) and the run's safety margin `margin` (nm):
/// `[short amount, hole amount, violation amounts + extra]`, compared in that order
/// ([`force_via_better`]).
/// - Shorts first, as for a forced run ([`viol_key`]): a via on a foreign track (KiCad:
///   `shorting_items` and the drill's `hole_clearance`) never wins over a site with clearance
///   deficits only (grid-snap r2, esp IO8_SCL over +3V3).
/// - Then the drill (grid-snap r3): the `hole_clearance` amount as KiCad measures it, the drill's
///   edge against foreign copper below the board's hole clearance (the checker's depth less the
///   margin, which KiCad does not know; a site below the margin only is no KiCad violation). A
///   drill too close to copper is its own DRC class, above plain clearance: a site with copper
///   clearance deficits only wins over one whose drill is too close (esp r2: IO8_SCL 0.007 mm).
pub fn force_via_key(vs: &[Viol], extra: f64, margin: f64) -> [f64; 3] {
    let hole: f64 = vs
        .iter()
        .filter(|v| v.kind == "hole_clearance" && v.depth_nm > margin)
        .map(|v| super::factors::violation_amount(v.depth_nm - margin, v.len_nm))
        .sum();
    [viol_key(vs).0, hole, vs.iter().map(Viol::amount).sum::<f64>() + extra]
}

/// draw-loss-shorts r8 (lead 2026-11-28: a terminal-centre site passes the same short test as any
/// site): the key of a forced site, [`force_via_key`] plus, as a short, the planned room of a wire
/// not drawn yet that the via of diameter `dv` takes (`room`, [`Drawer::chord_room`]; `None` with
/// `[drawing] via_search_room` off): the legal search's own short test (forced vias are placed
/// before any track is drawn, so the planned room is all they can see of the later copper; det qm:
/// DDCSCL's forced via on pad 53's centre took ADV_DVDD's exit and DVDD was forced into it). O(vs).
pub fn force_site_key(vs: &[Viol], extra: f64, margin: f64, room: Option<f64>, dv: f64) -> [f64; 3] {
    let mut key = force_via_key(vs, extra, margin);
    if let Some(r) = room {
        key[0] += super::viaopt::room_short(r, dv);
    }
    key
}

/// `a` is strictly better than `b` on [`force_via_key`] (lexicographic, 1e-9 ties).
pub fn force_via_better(a: [f64; 3], b: [f64; 3]) -> bool {
    for k in 0..3 {
        if a[k] < b[k] - 1e-9 {
            return true;
        }
        if a[k] > b[k] + 1e-9 {
            return false;
        }
    }
    false
}

/// draw-loss-shorts r7 (lead 2026-11-28: a short always costs more than a clearance shortfall):
/// the forced via of the plan's class (key `in_class`, [`force_via_key`]) gives way to the other
/// site (`any`: the forced site of every site or the legal one out of the class) only when it
/// shorts and `any` is strictly better (qm real r25: MAX_SCLK's in-class site on MAX_I2S0's via
/// over its own pad's centre, clearance only). r9 (lead 2026-11-28): `any` carries the price of
/// its trace's way out of the class ([`way_cross_short`]: a crossing of a drawn track, very high),
/// so a smaller short out of the class wins only when it stays smaller with that crossing (det qm
/// r7: DDCSDA's via moved from DDCSCL's via onto a GND pad across a drawn track). O(1).
pub fn class_short_gives_way(in_class: [f64; 3], any: Option<[f64; 3]>) -> bool {
    in_class[0] > 0.0 && any.is_some_and(|a| force_via_better(a, in_class))
}

/// draw-loss-shorts r9: the weight of a via trace's way across a drawn track ([`way_cross_short`]):
/// very high against a via's own short of the same area (the via can still be nudged off a pad or
/// via; a run across a drawn track is a crossing no nudge fixes, KiCad `tracks_crossing`).
pub const WAY_CROSS_WEIGHT: f64 = 100.0;

/// draw-loss-shorts r9 (lead 2026-11-28: price the trace's way to a site out of the plan's class):
/// the short, in [`force_via_key`]'s units, of a via site whose straight reach from the plan's path
/// overlaps another net's drawn track by `depth` nm ([`Drawer::via_reach_short`]; a site is out of
/// the class exactly when such an overlap is with a net the plan does not cross there) for a trace
/// of width `w` nm: [`WAY_CROSS_WEIGHT`] x the violation amount of the overlap, ramped from 0 at
/// depth 0 ([`super::viaopt::short_ramp`]; graded, no threshold). O(1).
pub fn way_cross_short(depth: f64, w: f64) -> f64 {
    super::viaopt::short_ramp(depth, WAY_CROSS_WEIGHT * super::factors::violation_amount(depth, w))
}


/// forced-draw (docs/dev/design/forced-draw.md): the graded choice key of one form of a forced
/// run (never drop), its taut candidate or that candidate's octilinear form: `(short amount,
/// price nm)`, the price = `violation` x the violation amounts + `any_angle` x the amounts of its
/// free-angle stretches + `acute_bend` x the amounts of its acute bends + its length, the weights
/// of `cfg` (the factor registry, mm per unit). Shorts first (KiCad Cleanup removes a shorting
/// track: no graded judgement, [`viol_key`]); everything else on one scale, no gate.
pub fn forced_form_key(vs: &[Viol], pts: &[Vec2], cfg: &super::octi::OctiCfg) -> (f64, f64) {
    let (any, acute) = super::octi::breaks(pts);
    let short: f64 = vs.iter().filter(|v| v.kind == "short").map(Viol::amount).sum();
    let price = cfg.viol_nm * vs.iter().map(Viol::amount).sum::<f64>()
        + cfg.any_nm * any.iter().map(|a| super::octi::any_angle_amount(a.2)).sum::<f64>()
        + cfg.acute_nm * acute.iter().map(|a| super::octi::acute_amount(180.0 - a.1)).sum::<f64>()
        + poly_len(pts);
    (short, price)
}

/// `a` is strictly cheaper than `b` on [`forced_form_key`] (less short amount, else, at equal
/// shorts, a lower price; ties keep `b`).
pub fn forced_form_better(a: (f64, f64), b: (f64, f64)) -> bool {
    a.0 < b.0 - 1e-9 || (a.0 <= b.0 + 1e-9 && a.1 < b.1 - 1e-9)
}

/// forced-draw: the form of a forced run to draw, by [`forced_form_key`] (`keys[0]` the taut
/// run, then its octilinear forms in variant order): the strictly cheapest, the first on ties.
pub fn forced_form_pick(keys: &[(f64, f64)]) -> usize {
    let mut best = 0;
    for (j, &k) in keys.iter().enumerate().skip(1) {
        if forced_form_better(k, keys[best]) {
            best = j;
        }
    }
    best
}

/// `a` is no worse than `b` on [`viol_key`]: no more short amount, and no more total amount.
fn key_le(a: (f64, f64), b: (f64, f64)) -> bool {
    a.0 <= b.0 + 1e-9 && a.1 <= b.1 + 1e-9
}

/// DR-15: the test-only fault hooks of the drawing, read once per drawing from the run's test
/// points ([`crate::control::RunControl::test_point`], by name); every one is false in real runs.
#[derive(Clone, Copy, Debug, Default)]
pub struct TestHooks {
    /// "no sequential run": every sequential attempt (0..5) of a run with an ERBS is illegal, so
    /// a parked ERBS reaches its last step (`ERBS_KEPT`).
    pub no_sequential: bool,
    /// "erbs class keep off": the round-i class test of the length factor's competitor
    /// ([`competitor_keeps_class`]) is skipped.
    pub no_class_keep: bool,
    /// "straight sequential run": a run with an ERBS gets the straight segment between its ends
    /// as its first sequential attempt (a competitor of another class, as the exact window
    /// search gave qmtech ADV_CLK).
    pub straight_seq: bool,
    /// "fail via wire": the drawing of a wire with more than one run fails before its first
    /// run, so its reserved bands are still in the index (TW2: [`Drawer::draw_wire`] releases them).
    pub fail_via_wire: bool,
    /// "fail via wire in main pass": as `fail_via_wire`, but only outside force mode, so never
    /// drop draws the wire once by force.
    pub fail_via_wire_main: bool,
    /// "joint conflict": the joint check sees a conflict between every two bands next in the
    /// draw order ([`Drawer::reserve_bands`]), so bands it rejects reach the octilinear rescue
    /// against the kept ones.
    pub joint_conflict: bool,
    /// "forced straight run": in force mode a run's only attempts are the straight segment between
    /// its ends at the funnel rungs (3..5), with no [`Drawer::forced_cands`]: a forced run that
    /// passes a kept via on the wrong side (keep-legal-vias; the plan-site vias' walls are not met
    /// otherwise: no fixture found one, verifier r2 and fix round 3).
    pub forced_straight: bool,
}

impl TestHooks {
    /// The hooks the run's test hook answers yes to, asked in this order. O(1) without a hook.
    pub fn from_ctl(ctl: &crate::control::RunControl) -> Self {
        TestHooks {
            no_sequential: ctl.test_point("no sequential run"),
            no_class_keep: ctl.test_point("erbs class keep off"),
            straight_seq: ctl.test_point("straight sequential run"),
            fail_via_wire: ctl.test_point("fail via wire"),
            fail_via_wire_main: ctl.test_point("fail via wire in main pass"),
            joint_conflict: ctl.test_point("joint conflict"),
            forced_straight: ctl.test_point("forced straight run"),
        }
    }
}

pub struct Drawer<'a> {
    /// D7: per pair lead net, the distance from the wire's own end pads inside which a via pair
    /// is placed only when no site farther away is valid (the fan-out zone needs that room).
    pub pair_keep: BTreeMap<i32, f64>,
    pub model: &'a BoardModel,
    pub opts: &'a Options,
    pub b: &'a Board,
    pub st: &'a State<'a>,
    pub checker: &'a Checker,
    pub idx: ItemIndex,
    pub outline: Vec<(Vec2, Vec2)>,
    /// Extra distance on top of every clearance (nm).
    pub eps: f64,
    /// Copper-to-board-edge clearance the drawing keeps (nm): the KiCad value, 0 when the check
    /// `copper_edge_clearance` is set to ignore (a violation is then priced and reported).
    pub edge_clear: f64,
    /// The capacity test shared with P3/P4.
    pub packer: Packer<'a>,
    /// Failed runs for the debug dump: `(wire, layer, attempts' polylines, reason)`.
    pub fails: Vec<(WireId, usize, Vec<Vec<Vec2>>, String)>,
    /// Position of every pass in its wire's pass list.
    pass_k: Vec<usize>,
    /// Edge x layer (`e * n_layers + l`) whose passes do not fit in the room between the end
    /// margins (demand over room) when packed.
    pub over: Vec<bool>,
    /// Slack of every packed edge-layer: the least `rmax - lmin` (nm; infinite when empty).
    pub spare: Vec<f64>,
    /// One record per run the checker rejected (the drawing-yield diagnosis).
    pub diag: Vec<Diag>,
    pub stats: DrawStats,
    /// Nominal polyline (pad centres and pass points) of every wire.
    pub(super) polys: Vec<Vec<Vec2>>,
    /// Crossing direction of every pass from its wire's taut path (the oblique factor, shared
    /// with P3/P4 through [`Packer::taut_dirs`]).
    pub(super) dirs: Vec<Vec<Vec2>>,
    pub iv: Intervals,
    /// Layer index of every pass (`-1` unpacked).
    pub pass_layer: Vec<i32>,
    /// Via disc diameter at every pass next to a placed (or planned) via of its wire (0: none):
    /// the packing gives the via room on every layer ([`layer_items`]), as P3/P4 do.
    pub pass_disc: Vec<Disc>,
    pub(super) ents: Vec<Ent>,
    /// The box of every object's core, by ent id (F6: the clearance tests took it from the
    /// polygon's vertices on every call; a core never changes once added).
    pub(super) ent_box: Vec<Aabb>,
    pub(super) grid: Grid<usize>,
    /// `(ItemIndex id, ent id)` per committed item; the handle is the position.
    pub(super) handles: Vec<(usize, usize)>,
    /// Query distance of the repair (largest clearance + width).
    pub(super) qgrow: f64,
    /// Number of static objects (they come first in `ents`).
    pub(super) n_static: usize,
    /// The wire of each drawn (dynamic) object that has one, by ent id ([`Drawer::pair_disc_clear`]).
    ent_wire: BTreeMap<usize, usize>,
    /// Diagnosis: ignore the copper drawn so far.
    pub(super) only_static: std::sync::atomic::AtomicBool,
    /// Per-stretch widths (the drawing witness); `None`: every wire has its own single width.
    pub widths: Option<Widths<'a>>,
    /// D0 experiment, off by default (the drawing witness sets it with `--tight`): the funnel of
    /// a pass may use the whole span its packing allows (`lmin ..= rmax`), narrowed by the
    /// crossings of the neighbours drawn so far, instead of the S2 interval around an evenly
    /// spread nominal point. Off: the S2 intervals (a neighbour keeps half the spare room).
    pub tight: bool,
    /// Layer of every pass as far as the plans fix it before the vias are placed (`-1` where a
    /// via interval leaves it open or the wire is not drawn); exact for a wire once its vias are
    /// placed. Empty: no via side test (see [`Drawer::via_side_ok`]).
    pub prov_layer: Vec<i32>,
    /// Round j: the layers of every wire's plan (`Plan::layers`, set with `prov_layer`; empty = not
    /// known): a passless wire's reference path in the class test ([`ref_trav_layers`]).
    pub plan_layers: Vec<Vec<usize>>,
    /// Every via placed: `(wire, traversal, centre, layer before, layer after, handle)`; it
    /// counts while its copper is committed (see [`Drawer::via_walls`]).
    via_marks: Vec<(WireId, usize, Vec2, usize, usize, usize)>,
    /// Wires drawn at least once (their copper, not a via wall, stands for their chords).
    pub(super) drawn_once: Vec<bool>,
    /// Per pass of a fitting edge-layer: `(edge, layer, index in the lane, lmin, rmax)` (nm).
    slot: Vec<Option<Slot>>,
    /// Per edge-layer that fits: its passes in edge order (see [`Lane`]).
    lanes: BTreeMap<(EdgeId, usize), Lane>,
    /// Drawn crossing of every pass: distance along its edge (nm) and the handle of the first
    /// track of its run (the crossing counts while that copper is committed).
    drawn_x: Vec<Option<(f64, usize)>>,
    /// Where a branch's end (wire, end 0|1) lies on its trunk's drawn copper (D5 net trees): the
    /// drawing ends the branch there instead of at its junction vertex.
    pub end_at: BTreeMap<(WireId, usize), Vec2>,
    /// edge-clear: the pad end of a run that cannot end at its pad centre (the track end breaks a
    /// static clearance there) ends at this point inside the pad ([`super::padend`]); set once
    /// before ERBS and drawing ([`Drawer::set_pad_ends`]). `end_at` wins over it.
    pub pad_end: BTreeMap<(WireId, usize), Vec2>,
    /// 5.4 `[vias] relocate`: the site the plan decided for via `i` of wire `w`, `(traversal,
    /// point)` ([`super::viaopt::relocate_vias`]); [`Drawer::place_vias`] takes it when it is
    /// legal there, else searches as before. Empty: no planned sites.
    pub via_site: BTreeMap<(WireId, usize), (usize, Vec2)>,
    /// The planned sites whose relocation still predicts a violation ([`super::viaopt::RelocReport::tight`]):
    /// they pass only the side test on the drawing's nominal chords, not the one on the plan's taut geometry.
    pub via_site_tight: std::collections::BTreeSet<(WireId, usize)>,
    /// thick-layer M3 slack ([`super::viaopt::ViaCtx::site_slack`], 0 = off): the planned sites
    /// were judged with the crossers' slack, so the room a via pair keeps
    /// ([`Drawer::via_pair_price`]) counts the crossers whose planned (taut) track runs between
    /// the two vias, not every crosser of their traversals (one beyond the via in the same
    /// traversal is no crosser between them).
    pub site_slack: f64,
    /// exist-term r4 (`[search] dangling_lead_via`): wire `w`'s end (0 / 1) whose layer change the
    /// plan put at a continued dangling end's lead end: the via drawn at the lead's via end
    /// ([`super::board::KeptEndOut::via_end`]), the lead drawn up to it, no run on the lead's layer
    /// ([`Drawer::lead_via_site`]).
    pub lead_via: BTreeMap<(WireId, usize), Vec2>,
    /// 5.4 `[search] branch_relocate`: a junction point the plan moved, per wire and traversal:
    /// the wire's run is split there (drawn through it), like at a via without a layer change
    /// ([`super::viaopt::relocate_junctions`]). Empty: none.
    pub split_at: BTreeMap<WireId, Vec<(usize, Vec2)>>,
    /// M3 `[drawing] realise = "erbs"`: the ERBS of every wire's runs (`topo::erbs::realise`),
    /// tried before the attempt ladder.
    pub erbs: BTreeMap<WireId, Vec<super::erbs::RunBand>>,
    /// Test-only fault hooks ([`TestHooks`]); all off in real runs.
    pub test: TestHooks,
    /// Round i: the class test's reference paths, built at the first competitor.
    class_ref: Option<ClassRef>,
    /// M3 length factor: every legal ERBS a sequential run was drawn against (wire, layer, ERBS
    /// length, band length, sequential length or NaN when none was legal, replaced), for the
    /// `erbs_long` warning (core.rs).
    pub erbs_long: Vec<(WireId, usize, f64, f64, f64, bool)>,
    /// M-B1 never drop: a run that no attempt draws legally, or a via without a legal site, is
    /// placed anyway on the attempt / site with the least `violation` price, and its violations
    /// are recorded ([`WireOut::viol`], [`Drawer::via_viol`]). Off: such a wire fails.
    pub force: bool,
    /// Violations of the vias placed by force, per wire.
    pub via_viol: BTreeMap<WireId, Vec<Viol>>,
    /// keep-legal-vias: the vias at the plan's site that a wire whose drawing failed keeps in the
    /// copper until never drop draws it, `(wire, via index) -> (traversal, centre, size, handle)`;
    /// [`Drawer::place_vias`] takes them as they are, [`Drawer::release_kept`] lets them go.
    pub(super) kept_vias: BTreeMap<(WireId, usize), (usize, Vec2, ViaSize, usize)>,
    /// draw-loss-shorts r5: why each via placed smaller than its net class via is smaller
    /// (wire, index of the via in its placement -> one of `SHRINK_*`; the last placement of the
    /// wire wins), for the per-net report.
    pub shrink_why: BTreeMap<(WireId, usize), &'static str>,
    /// copper-trace: how each placed via was placed (wire, index of the via in its placement ->
    /// the rung, the planned site and how far from it, why the planned site was refused, the
    /// search's price and its best rejected site; the last placement of the wire wins).
    pub via_why: BTreeMap<(WireId, usize), serde_json::Value>,
    /// copper-trace: why the planned site of via `i` of a wire was refused (until it is placed).
    via_miss: BTreeMap<(WireId, usize), String>,
    /// copper-trace: per wire, the necks its drawing decided, in order (kind, zone centre, width,
    /// length, how the width was chosen); a redrawn run adds its necks again.
    pub neck_why: BTreeMap<WireId, Vec<serde_json::Value>>,
    /// TW2 joint band commit (`realise = "erbs"`, [`super::joint`]): reserved bands and their counts.
    pub joint: super::joint::JointState,
    /// Octilinear drawing (M-45, [`super::octi`]): style switch and prices.
    pub octi: super::octi::OctiCfg,
}

impl<'a> Drawer<'a> {
    pub fn new(model: &'a BoardModel, opts: &'a Options, b: &'a Board, st: &'a State<'a>, checker: &'a Checker) -> Self {
        let packer = Packer::for_model(model, opts, &b.proj);
        let (eps, edge_clear, outline) = (packer.eps(), packer.edge_clear(), super::board::outline_segments(model));
        let dirs = packer.taut_dirs(st);
        if let Some(v) = crate::dbg::val("TOPO_TAUTDBG") {
            // Debug: the taut path of the listed wires (crossing point, direction, edge, infl).
            for w in v.split(',').filter_map(|x| x.parse::<usize>().ok()).filter(|&w| w < st.wires.len() && st.wires[w].alive) {
                let t = packer.taut(st, w);
                for (k, &pid) in st.wires[w].passes.iter().enumerate() {
                    let e = st.passes[pid].edge;
                    eprintln!(
                        "TAUT wire {w} k {k} e{e} at ({:.3},{:.3}) dir ({:.3},{:.3}) infl {:.3}",
                        t.at[k].x / 1e6,
                        -t.at[k].y / 1e6,
                        t.dir[k].x / 1e6,
                        -t.dir[k].y / 1e6,
                        infl_dir(&b.proj, e, t.dir[k])
                    );
                }
            }
        }
        Drawer {
            pair_keep: BTreeMap::new(),
            model,
            opts,
            b,
            st,
            checker,
            idx: ItemIndex::new(checker.cell()),
            packer,
            outline,
            eps,
            edge_clear,
            fails: Vec::new(),
            pass_k: {
                let mut v = vec![0; st.passes.len()];
                for w in st.wires.iter().filter(|w| w.alive) {
                    for (k, &p) in w.passes.iter().enumerate() {
                        v[p] = k;
                    }
                }
                v
            },
            polys: (0..st.wires.len()).map(|w| if st.wires[w].alive { st.polyline(w) } else { Vec::new() }).collect(),
            dirs,
            iv: Intervals::default(),
            pass_layer: vec![-1; st.passes.len()],
            pass_disc: vec![[0.0; 3]; st.passes.len()],
            over: vec![false; st.proj.edges.len() * st.proj.n_layers],
            spare: vec![f64::INFINITY; st.proj.edges.len() * st.proj.n_layers],
            diag: Vec::new(),
            stats: DrawStats::default(),
            ents: Vec::new(),
            ent_box: Vec::new(),
            grid: Grid::new(2.0e6),
            handles: Vec::new(),
            qgrow: 0.0,
            n_static: 0,
            ent_wire: BTreeMap::new(),
            only_static: std::sync::atomic::AtomicBool::new(false),
            widths: None,
            tight: false,
            prov_layer: Vec::new(),
            plan_layers: Vec::new(),
            via_marks: Vec::new(),
            drawn_once: vec![false; st.wires.len()],
            slot: vec![None; st.passes.len()],
            lanes: BTreeMap::new(),
            drawn_x: vec![None; st.passes.len()],
            end_at: BTreeMap::new(),
            pad_end: BTreeMap::new(),
            via_site: BTreeMap::new(),
            via_site_tight: Default::default(),
            site_slack: 0.0,
            lead_via: BTreeMap::new(),
            split_at: BTreeMap::new(),
            erbs: BTreeMap::new(),
            test: TestHooks::default(),
            class_ref: None,
            erbs_long: Vec::new(),
            force: false,
            via_viol: BTreeMap::new(),
            kept_vias: BTreeMap::new(),
            shrink_why: BTreeMap::new(),
            via_why: BTreeMap::new(),
            via_miss: BTreeMap::new(),
            neck_why: BTreeMap::new(),
            joint: super::joint::JointState::default(),
            octi: super::octi::OctiCfg::from_opts(opts),
        }
        .with_static()
    }

    /// The clearance of the last custom clearance region (`Rules::clearance_regions`, rule order)
    /// copper object `e` matches on one of its layers: it touches the polygon (or, `enclosed`, lies
    /// wholly inside), so every pair with it needs that clearance (KiCad: the matching custom rule
    /// wins over both nets' clearances). None without regions. O(regions x polygon edges).
    fn region_clear(&self, e: &Ent) -> Option<f64> {
        let regions = &self.model.rules.clearance_regions;
        if regions.is_empty() || e.fixed {
            return None;
        }
        let pts: Vec<Vec2> = match &e.core {
            Core::Poly(p) => p.clone(),
            Core::Seg(a, b) => vec![*a, *b],
            Core::Pt(p) => vec![*p],
        };
        let mut out = None;
        for r in regions {
            if r.poly.len() < 3 {
                continue;
            }
            if !r.layers.is_empty() {
                let m = self.b.signal_layers.iter().enumerate().filter(|(_, id)| r.layers.contains(id)).fold(0u64, |m, (i, _)| m | 1 << i);
                if m & e.mask == 0 {
                    continue;
                }
            }
            let poly: Vec<Vec2> = r.poly.iter().map(|p| p.to_vec2()).collect();
            let n = poly.len();
            let touches = (0..n).any(|i| seg_core(poly[i], poly[(i + 1) % n], &e.core).0 <= e.grow);
            let inside = pts.first().is_some_and(|&p| inside_poly(p, &poly));
            if if r.enclosed { !touches && inside } else { touches || inside } {
                out = Some(r.clearance as f64);
            }
        }
        out
    }

    fn add_ent(&mut self, mut e: Ent) -> usize {
        if let Some(c) = self.region_clear(&e) {
            // the region's clearance replaces both the object's and the wire's own
            e.clear = c;
            e.fixed = true;
        }
        let core_box = match &e.core {
            Core::Poly(p) => bbox_of(p),
            Core::Seg(a, b) => bbox_of(&[*a, *b]),
            Core::Pt(p) => bbox_of(&[*p]),
        };
        let id = self.ents.len();
        self.grid.insert(core_box.grow(e.grow + e.clear + 1.0), id);
        self.ents.push(e);
        self.ent_box.push(core_box);
        id
    }

    /// The static objects of the board for the repair: pads and holes of the projection, the
    /// board outline, foreign copper shapes and keepouts that forbid tracks.
    fn with_static(mut self) -> Self {
        let (b, model) = (self.b, self.model);
        let nl = b.signal_layers.len();
        let lmask = |ids: &[u32]| -> u64 {
            b.signal_layers.iter().enumerate().filter(|(_, id)| ids.contains(id)).fold(0, |m, (i, _)| m | 1 << i)
        };
        let all = if nl >= 64 { u64::MAX } else { (1u64 << nl) - 1 };
        // Entity `o` is obstacle `o` for every obstacle (`i < n_obs` tests, `is_kept_end`,
        // `is_exit_stub`): the obstacles are the first entities, one each.
        assert!(self.ents.is_empty(), "static entities come first");
        for (o, ob) in b.proj.obstacles.iter().enumerate() {
            let mask = if ob.drilled { all } else { ob.layers.0 };
            // exist-term: a kept track's polygon is a dead entity (ids stay aligned with the
            // obstacles); its exact segments are added below.
            if b.kept_bodies.contains(&o) {
                self.add_ent(Ent { core: Core::Poly(ob.poly.clone()), grow: 0.0, mask, net: ob.net, clear: ob.clear, fixed: true, live: false, shape: false, drill: 0.0 });
                continue;
            }
            // The polygon of a rounded shape lies inside the copper by its sagitta (`sag`; 0 for a
            // rectangle). It was 2 % of the circumradius for every shape, 57 um phantom copper
            // around a 4 x 4 mm test pad (wiccon TP13: the 3.3v wire then found no path past
            // it, D1).
            self.add_ent(Ent { core: Core::Poly(ob.poly.clone()), grow: ob.sag, mask, net: ob.net, clear: ob.clear, fixed: ob.bare, live: true, shape: false, drill: 0.0 });
        }
        assert_eq!(self.ents.len(), b.proj.obstacles.len(), "one entity per obstacle");
        for (o, &pi) in b.pad_of.iter().enumerate().filter(|(_, &pi)| pi != usize::MAX) {
            let pad = &model.pads[pi];
            if let Some(d) = pad.drill {
                let ob = &b.proj.obstacles[o];
                self.add_ent(Ent {
                    core: Core::Pt(ob.center),
                    grow: 0.5 * d.w.min(d.h) as f64,
                    mask: all,
                    net: ob.net,
                    clear: model.rules.hole_clearance as f64,
                    fixed: true,
                    live: true,
                    shape: false,
                    drill: 0.0,
                });
            }
        }
        for &(a, c) in &self.outline.clone() {
            self.add_ent(Ent { core: Core::Seg(a, c), grow: 0.0, mask: all, net: None, clear: self.edge_clear, fixed: true, live: true, shape: false, drill: 0.0 });
        }
        for sh in &model.copper_shapes {
            let m = lmask(&[sh.layer]);
            if m != 0 && sh.poly.len() >= 3 {
                let clear = model.rules.clearance_of(sh.net) as f64;
                self.add_ent(Ent { core: Core::Poly(sh.poly.iter().map(|p| p.to_vec2()).collect()), grow: 0.0, mask: m, net: (sh.net > 0).then_some(sh.net), clear, fixed: false, live: true, shape: true, drill: 0.0 });
            }
        }
        for k in &model.keepouts {
            if k.no_tracks && k.poly.len() >= 3 {
                let m = if k.layers.is_empty() { all } else { lmask(&k.layers) };
                self.add_ent(Ent { core: Core::Poly(k.poly.iter().map(|p| p.to_vec2()).collect()), grow: 0.0, mask: m, net: None, clear: 0.0, fixed: true, live: true, shape: false, drill: 0.0 });
            }
        }
        // Existing copper the board keeps: vias and tracks (arcs as chords).
        for v in &model.vias {
            let m = if v.layers.is_empty() { all } else { lmask(&v.layers) | if v.layers.contains(&0) && v.layers.contains(&2) { all } else { 0 } };
            let clear = via_clear(model, v.net, v.d, v.drill);
            self.add_ent(Ent { core: Core::Pt(v.at.to_vec2()), grow: 0.5 * v.d as f64, mask: m, net: (v.net > 0).then_some(v.net), clear, fixed: false, live: true, shape: false, drill: 0.0 });
        }
        for k in &model.kept {
            let m = lmask(&[k.layer]);
            if m == 0 {
                continue;
            }
            let clear = model.rules.clearance_of(k.net) as f64;
            let segs: Vec<(Vec2, Vec2)> = match k.prim {
                TrackPrim::Seg { a, b } => vec![(a.to_f64(), b.to_f64())],
                TrackPrim::Arc { start, mid, end } => match crate::geom::Arc::from_three_points(start.to_f64(), mid.to_f64(), end.to_f64()) {
                    Some(arc) => arc.split_sagitta(0.02e6).iter().map(|sg| (sg.start(), sg.end())).collect(),
                    None => vec![(start.to_f64(), end.to_f64())],
                },
            };
            for (a, c) in segs {
                self.add_ent(Ent { core: Core::Seg(a, c), grow: 0.5 * k.width as f64, mask: m, net: (k.net > 0).then_some(k.net), clear, fixed: false, live: true, shape: false, drill: 0.0 });
            }
        }
        let r = &model.rules;
        let maxclr = r.per_net.keys().map(|&k| r.clearance_of(k)).fold(r.default.clearance.max(r.hole_clearance).max(r.edge_clear()), i64::max);
        let maxw = r.per_net.values().map(|n| n.width).fold(r.default.width, i64::max);
        self.qgrow = (maxclr + maxw) as f64 + 4.0 * self.eps;
        self.n_static = self.ents.len();
        self
    }

    /// Index copper accepted for `net` as an object the next wires keep away from.
    fn add_dynamic(&mut self, item: &Item) -> usize {
        let wire = match item {
            Item::Track(t) => t.wire,
            Item::Via(v) => v.wire,
        };
        let id = self.add_dynamic_ent(item);
        if let Some(w) = wire.filter(|_| id != usize::MAX) {
            self.ent_wire.insert(id, w);
        }
        id
    }

    fn add_dynamic_ent(&mut self, item: &Item) -> usize {
        let b = self.b;
        match item {
            Item::Track(t) => {
                let TrackPrim::Seg { a, b: e } = t.prim else { return usize::MAX };
                let li = b.signal_layers.iter().position(|&l| l == t.layer).unwrap_or(0);
                let clear = self.model.rules.clearance_of(t.net) as f64;
                self.add_ent(Ent {
                    core: Core::Seg(a.math(), e.math()),
                    grow: 0.5 * t.width as f64,
                    mask: 1 << li,
                    net: Some(t.net),
                    clear,
                    fixed: false,
                    live: true,
                    shape: false,
                    drill: 0.0,
                })
            }
            Item::Via(v) => {
                let nl = b.signal_layers.len();
                let clear = via_clear(self.model, v.net, v.d, v.drill);
                self.add_ent(Ent {
                    core: Core::Pt(Vec2 { x: v.at.x as f64, y: -(v.at.y as f64) }),
                    grow: 0.5 * v.d as f64,
                    mask: if nl >= 64 { u64::MAX } else { (1u64 << nl) - 1 },
                    net: Some(v.net),
                    clear,
                    fixed: false,
                    live: true,
                    shape: false,
                    drill: v.drill as f64,
                })
            }
        }
    }

    pub(super) fn layer_id(&self, l: usize) -> u32 {
        self.b.signal_layers[l]
    }

    /// Pack the passes of every edge per layer (see the module doc) into [`Drawer::iv`]. O(passes).
    pub fn compute_intervals(&mut self) {
        let pr = &self.b.proj;
        let np = self.st.passes.len();
        self.iv = Intervals { lo: vec![f64::NAN; np], hi: vec![f64::NAN; np], nom: vec![f64::NAN; np] };
        self.lanes.clear();
        for e in 0..pr.edges.len() {
            if self.st.edge_order[e].is_empty() {
                continue;
            }
            for l in 0..pr.n_layers {
                self.pack(e, l);
            }
        }
    }

    /// Set the pass layers and via discs of wire `w` for its `plan` with vias at the traversals
    /// `ks` of diameters `ds`, at the points `pts` (one per via, `None`: not known). TW6 part A
    /// (lead 2026-11-19): with `[capacity] via_disc_height` the discs get the height of their via
    /// point off the edge line, as the plan packs them ([`super::refine::wire_heights_into`]), so
    /// the drawing reads the room the plan read (tw4-r2 (2b) packed the drawing at height 0: plan
    /// errors fell, drawn losses rose). O(passes of the wire).
    pub fn set_wire_layers(&mut self, w: WireId, plan: &Plan, ks: &[usize], ds: &[f64], pts: &[super::refine::ViaPt]) {
        let n = self.st.wires[w].passes.len();
        for r in 0..plan.layers.len() {
            let k0 = if r == 0 { 0 } else { ks[r - 1] };
            let k1 = if r == plan.layers.len() - 1 { n } else { ks[r] };
            for k in k0.min(n)..k1.min(n) {
                self.pass_layer[self.st.wires[w].passes[k]] = plan.layers[r] as i32;
            }
        }
        let mut disc = wire_discs(self.st, w, ks, ds);
        if self.packer.via_disc_h && pts.len() == ks.len() {
            let (st, ps) = (self.st, &self.st.wires[w].passes);
            super::refine::wire_heights_into(&mut disc, &self.b.proj, |j| st.passes[ps[j]].edge, ks, pts);
        }
        for (k, &p) in self.st.wires[w].passes.iter().enumerate() {
            self.pass_disc[p] = disc[k];
        }
    }

    /// Pack edge `e` on layer `l` (see [`Drawer::compute_intervals`]); no-op without items.
    fn pack(&mut self, e: EdgeId, l: usize) {
        let [p, q] = self.b.proj.edges[e];
        let len = (self.b.proj.pos[q] - self.b.proj.pos[p]).len().max(1.0);
        let (ids, pitems) = layer_items(
            &self.st.edge_order[e],
            l,
            |pid| self.pass_layer[pid],
            |pid| self.pass_disc[pid],
            |pid| {
                let wi = &self.st.wires[self.st.passes[pid].wire];
                let (w, k) = (self.st.passes[pid].wire, self.pass_k[pid]);
                // The plan's width of the pass (M-C: necked where P2 necked it).
                let pw = self.widths.as_ref().map_or(self.st.pass_w.get(pid).copied().unwrap_or(wi.w), |x| x.pass_w[pid]);
                PackItem { net: wi.net, w: pw, s: wi.s, infl: infl_dir(&self.b.proj, e, self.dirs[w][k]), disc: [0.0; 3], lean: 0.0 }
            },
        );
        if ids.is_empty() {
            self.lanes.remove(&(e, l));
            self.over[e * self.b.proj.n_layers + l] = false;
            self.spare[e * self.b.proj.n_layers + l] = f64::INFINITY;
            return;
        }
        let items: Vec<PassId> = ids.iter().map(|x| x.0).collect();
        let only_disc: Vec<bool> = ids.iter().map(|x| x.1).collect();
        let n = items.len();
        let mut bnd = self.packer.bounds(e, l, &pitems);
        // bundle-turn item 4 (`[capacity] oblique_price`): an edge-layer whose passes do not fit
        // at their taut crossing angles but fit at the factors they reach inside their sleeves
        // (portal to portal, [`super::pack::Taut::sq`]) is packed at those, as the plan counts
        // it; a pass in a straight oblique sleeve keeps its full factor (Maley 1987 p. 32), so a
        // straight oblique bundle is never packed tighter than it is drawn. Unchanged where it
        // fits at the taut angles.
        if !bnd.fits() && self.packer.oblique_price > 0.0 && pitems.iter().any(|i| i.infl > 1.0) {
            let sq: Vec<PackItem> = ids
                .iter()
                .zip(&pitems)
                .map(|(&(pid, disc_only), i)| {
                    let (w, k) = (self.st.passes[pid].wire, self.pass_k[pid]);
                    let q = if disc_only { 1.0 } else { self.packer.taut(self.st, w).sq.get(k).copied().unwrap_or(i.infl) };
                    PackItem { infl: q.clamp(1.0, i.infl.max(1.0)), ..*i }
                })
                .collect();
            let b2 = self.packer.bounds(e, l, &sq);
            if b2.fits() {
                bnd = b2;
            }
        }
        let (lo, hi, lmin, rmax) = (&bnd.lo, &bnd.hi, &bnd.lmin, &bnd.rmax);
        let req = |i: usize| bnd.req[i];
        let fits = bnd.fits();
        self.over[e * self.b.proj.n_layers + l] = !fits;
        self.spare[e * self.b.proj.n_layers + l] = -bnd.worst();
        // A disc-only item (the via of a wire on another layer) holds room here; the pass's
        // slot and interval belong to its own layer.
        for (i, &pid) in items.iter().enumerate() {
            if !only_disc[i] {
                self.slot[pid] = None;
            }
        }
        if fits {
            let mut cum = vec![0.0; n];
            for i in 1..n {
                cum[i] = cum[i - 1] + req(i - 1);
            }
            for (i, &pid) in items.iter().enumerate() {
                if !only_disc[i] {
                    self.slot[pid] = Some((e, l, i, lmin[i], rmax[i]));
                }
            }
            self.lanes.insert((e, l), Lane { pids: items.to_vec(), cum });
        } else {
            self.lanes.remove(&(e, l));
        }
        let mut nom = vec![0.0; n];
        let (mut a, mut b) = (lmin.clone(), rmax.clone());
        if fits {
            for i in 0..n {
                let target = lmin[i] + (rmax[i] - lmin[i]) * (i + 1) as f64 / (n + 1) as f64;
                let floor = if i == 0 { lmin[0] } else { lmin[i].max(nom[i - 1] + req(i - 1)) };
                nom[i] = target.clamp(floor, rmax[i].max(floor));
            }
            for i in 0..n {
                a[i] = if i == 0 { lo[0].min(nom[0]) } else { nom[i] - 0.5 * (nom[i] - nom[i - 1] - req(i - 1)).max(0.0) };
                b[i] = if i == n - 1 { hi[i].max(nom[i]) } else { nom[i] + 0.5 * (nom[i + 1] - nom[i] - req(i)).max(0.0) };
                a[i] = a[i].min(nom[i]);
                b[i] = b[i].max(nom[i]);
            }
        } else {
            // Over capacity: spread evenly over the widest span; the checker will tell.
            let (l0, h0) = (lo.iter().cloned().fold(f64::INFINITY, f64::min), hi.iter().cloned().fold(f64::NEG_INFINITY, f64::max));
            let (l0, h0) = if h0 > l0 { (l0, h0) } else { (0.0, len) };
            for i in 0..n {
                nom[i] = l0 + (h0 - l0) * (i + 1) as f64 / (n + 1) as f64;
                a[i] = nom[i];
                b[i] = nom[i];
            }
        }
        for (i, &pid) in items.iter().enumerate() {
            if only_disc[i] {
                continue;
            }
            self.iv.lo[pid] = (a[i] / len).clamp(0.0, 1.0);
            self.iv.hi[pid] = (b[i] / len).clamp(0.0, 1.0);
            self.iv.nom[pid] = (nom[i] / len).clamp(0.0, 1.0);
        }
    }

    /// The drawn crossing of pass `pid` (nm along its edge) while its copper is committed.
    pub(super) fn live_x(&self, pid: PassId) -> Option<f64> {
        let (x, h) = self.drawn_x[pid]?;
        let (_, ent) = self.handles[h];
        self.ents.get(ent).is_some_and(|en| en.live).then_some(x)
    }

    /// Span (nm along the edge) pass `pid` may use under tight packing: `lmin ..= rmax` of its
    /// lane, narrowed by every drawn neighbour plus the required spacing of the passes between.
    /// `None` without a fitting lane. O(passes of the lane).
    pub fn tight_span(&self, pid: PassId) -> Option<(f64, f64)> {
        let (e, l, i, lmin, rmax) = self.slot[pid]?;
        let Lane { pids, cum, .. } = self.lanes.get(&(e, l))?;
        let (mut lo, mut hi) = (lmin, rmax);
        for (j, &q) in pids.iter().enumerate() {
            if j == i {
                continue;
            }
            if let Some(x) = self.live_x(q) {
                if j < i {
                    lo = lo.max(x + cum[i] - cum[j]);
                } else {
                    hi = hi.min(x - (cum[j] - cum[i]));
                }
            }
        }
        if lo > hi {
            // The drawn neighbours left less than the spacing: the middle; the checker decides.
            let m = 0.5 * (lo + hi);
            return Some((m, m));
        }
        Some((lo, hi))
    }

    /// Whether pass `pid` has another pass of its edge and layer before it / after it in its
    /// packed lane (both `true` when it is not packed in a fitting lane).
    pub(super) fn lane_sides(&self, pid: PassId) -> (bool, bool) {
        match self.slot[pid].and_then(|(e, l, i, _, _)| self.lanes.get(&(e, l)).map(|ln| (i, ln.pids.len()))) {
            Some((i, n)) => (i > 0, i + 1 < n),
            None => (true, true),
        }
    }

    /// Whether the pass next to `pid` in its packed lane before it / after it is drawn already
    /// (`false` without a fitting lane or without that neighbour). O(1).
    pub(super) fn lane_next_drawn(&self, pid: PassId) -> (bool, bool) {
        let Some((e, l, i, _, _)) = self.slot[pid] else { return (false, false) };
        let Some(ln) = self.lanes.get(&(e, l)) else { return (false, false) };
        let drawn = |j: usize| ln.pids.get(j).is_some_and(|&q| self.live_x(q).is_some());
        (i > 0 && drawn(i - 1), drawn(i + 1))
    }

    pub(super) fn lane_dbg(&self, pid: PassId) -> String {
        let Some((e, l, i, lmin, rmax)) = self.slot[pid] else { return "none".into() };
        let Some(ln) = self.lanes.get(&(e, l)) else { return "nolane".into() };
        let v: Vec<String> = ln.pids.iter().enumerate().map(|(j, &q)| format!("{}{}w{}n{}@{:.3}{}", if j == i { "*" } else { "" }, j, self.st.passes[q].wire, self.st.wires[self.st.passes[q].wire].net, ln.cum[j] / 1e6, self.live_x(q).map(|x| format!("D{:.3}", x / 1e6)).unwrap_or_default())).collect();
        format!("l{l} [{:.3},{:.3}] {}", lmin / 1e6, rmax / 1e6, v.join(" "))
    }

    /// The bound (nm along the edge from its first end) the plan keeps for the neighbour of
    /// `pid` in its packed lane, before it (`after` false) or after it: the neighbour's planned
    /// crossing ([`Drawer::planned_x`]) less the spacing the lane needs between the two.
    /// `None` without a fitting lane or without that neighbour. O(lane) plus the cached taut.
    ///
    /// With `[drawing] realise = "erbs"` the neighbour's planned crossing is where its ERBS on
    /// this layer crosses the edge (the packed point picks among several): the ERBS is the plan's
    /// realisation, spaced by the radii and spoke tips (Dayan 1997 PDF pp. 15-16, 32); without one,
    /// its packed point (GE-4). The taut path (the anchor before GE-4) has zero width, so round a
    /// vertex several wires wrap it lies on the vertex itself,
    /// and the bound, its crossing less the lane spacing, fell behind the vertex: the whole
    /// span of the inner wire was its neighbour's room (nested_wraps B, drawn after C and before
    /// A: 22 mm of `planned_room` price on its own ERBS, the octilinear form jogged out round
    /// A's pad to shorten the priced leg, 1.6 % longer).
    pub(super) fn neighbour_bound(&self, pid: PassId, after: bool) -> Option<f64> {
        let (e, l, i, _, _) = self.slot[pid]?;
        let ln = self.lanes.get(&(e, l))?;
        let j = if after { i + 1 } else { i.checked_sub(1)? };
        let x = self.neighbour_x(pid, after)?;
        let gap = (ln.cum[i.max(j)] - ln.cum[i.min(j)]).abs();
        Some(if after { x - gap } else { x + gap })
    }

    /// The planned crossing (nm along the edge) of the lane neighbour of [`Drawer::neighbour_bound`]
    /// itself, without the spacing ([`Drawer::planned_x`]: its ERBS crossing, else its packed point).
    pub(super) fn neighbour_x(&self, pid: PassId, after: bool) -> Option<f64> {
        let (e, l, i, _, _) = self.slot[pid]?;
        let ln = self.lanes.get(&(e, l))?;
        let j = if after { i + 1 } else { i.checked_sub(1)? };
        self.planned_x(*ln.pids.get(j)?, l)
    }

    /// GE-4: the planned crossing (nm along its edge from the edge's first end) of pass `q` on
    /// layer `l`, the one rule for an undrawn wire's place on an edge: where its ERBS on `l`
    /// crosses the edge nearest the anchor, else the anchor. The anchor is the pass's packed
    /// nominal point (`iv.nom`: the lane's widths and spacings), its taut crossing
    /// ([`Packer::taut`]) only when it is not packed: the zero-width taut crossings of wires that
    /// wrap one vertex all lie on that vertex, which leaves their order on the edge undefined
    /// (docs/dev/design/first-draw-45.md "The planned crossing of an undrawn wire"). `None` on an edge shorter than 1 nm or without an anchor.
    /// O(ERBS points) plus the cached taut.
    pub(super) fn planned_x(&self, q: PassId, l: usize) -> Option<f64> {
        let wq = self.st.passes[q].wire;
        let [p, r] = self.b.proj.edges[self.st.passes[q].edge];
        let (pp, pr) = (self.b.proj.pos[p], self.b.proj.pos[r]);
        let len = (pr - pp).len();
        if len < 1.0 {
            return None;
        }
        let anchor = match self.iv.nom.get(q).copied().filter(|x| x.is_finite()) {
            Some(f) => f * len,
            None => (*self.packer.taut(self.st, wq).at.get(self.pass_k[q])? - pp).dot((pr - pp) * (1.0 / len)),
        };
        let erbs_x = (self.opts.realise == crate::model::Realise::Erbs).then(|| self.erbs.get(&wq)).flatten().and_then(|v| {
            v.iter().filter(|b| b.layer == l).filter_map(|b| crossing(&b.path, pp, pr, anchor)).min_by(|a, b| (a - anchor).abs().total_cmp(&(b - anchor).abs()))
        });
        Some(erbs_x.unwrap_or(anchor))
    }

    /// The planned point of pass index `k` of wire `wq` on its edge, on layer `l`
    /// ([`Drawer::planned_x`]). O(ERBS points) plus the cached taut.
    fn planned_pass_point(&self, wq: WireId, k: usize, l: usize) -> Option<Vec2> {
        let q = *self.st.wires[wq].passes.get(k)?;
        let [p, r] = self.b.proj.edges[self.st.passes[q].edge];
        let (pp, pr) = (self.b.proj.pos[p], self.b.proj.pos[r]);
        Some(pp + (pr - pp) * (1.0 / (pr - pp).len()) * self.planned_x(q, l)?)
    }

    /// bundle-turn (1), reserve-planned-room at a fork: the undrawn lane neighbour of pass `k` of
    /// `w` (before it in the lane: `after` false) that leaves the wire's way in the triangle after
    /// the pass (`fwd`) or before it: its planned crossing of this pass's edge and its planned
    /// point beyond it in that triangle (its crossing of its own next edge there, or its end when
    /// it ends inside). `None` when there is no such neighbour, it is drawn, or it goes on through
    /// the wire's next edge too (the zone between the two bounds covers that), or it changes layer
    /// there (its via keeps its own room). O(lane) plus the cached taut.
    ///
    /// The planned room of a neighbour is kept per crossed edge ([`Drawer::neighbour_bound`]); where
    /// it turns off past a pad corner (the outer wire of a bundle ends on the pad, the inner one
    /// wraps its corner) the two share no next edge, and without this its room in the fork triangle
    /// cost nothing: the first drawn wire took an equal-length early bend into the neighbour's slot
    /// (qmtech JS1_5 / JS1_9 at RN2, pattern turn_fork_corner; Bast, Brosi & Storandt 2020 section
    /// 4.3, p. 7: room is kept for the lines drawn later).
    pub(super) fn neighbour_fork(&self, w: WireId, k: usize, after: bool, fwd: bool) -> Option<(Vec2, Vec2)> {
        let st = self.st;
        let wi = &st.wires[w];
        let pid = *wi.passes.get(k)?;
        let (e, l, i, _, _) = self.slot[pid]?;
        let ln = self.lanes.get(&(e, l))?;
        let j = if after { i + 1 } else { i.checked_sub(1)? };
        let q = *ln.pids.get(j)?;
        let wq = st.passes[q].wire;
        if wq == w || self.live_x(q).is_some() {
            return None;
        }
        let t = if fwd { *wi.tris.get(k + 1)? } else { wi.tris[k] };
        let nw = wi.passes.len();
        let w_next = if fwd { (k + 1 < nw).then(|| st.passes[wi.passes[k + 1]].edge) } else { k.checked_sub(1).map(|m| st.passes[wi.passes[m]].edge) };
        let qi = &st.wires[wq];
        let kq = self.pass_k[q];
        let nq = qi.passes.len();
        // The neighbour's pass beside `q` inside `t` (its own direction may be the other way).
        let beyond: Option<usize> = if qi.tris.get(kq + 1) == Some(&t) {
            (kq + 1 < nq).then_some(kq + 1)
        } else if qi.tris[kq] == t {
            kq.checked_sub(1)
        } else {
            return None;
        };
        let ce = self.planned_pass_point(wq, kq, l)?;
        let cq = match beyond {
            Some(m) => {
                let q2 = qi.passes[m];
                if Some(st.passes[q2].edge) == w_next || self.pass_layer[q2] != l as i32 {
                    return None;
                }
                self.planned_pass_point(wq, m, l)?
            }
            None => {
                // It ends inside `t`: at its run end (pad anchor or terminal vertex).
                let end = if qi.tris.get(kq + 1) == Some(&t) { 1 } else { 0 };
                self.run_end(wq, end)
            }
        };
        ((cq - ce).len2() >= 1.0).then_some((ce, cq))
    }

    /// Remember where the accepted run `pts` (passes `k0..k1` of `w`, first track handle `h`)
    /// crosses its pass edges. O(passes x segments).
    fn record_crossings(&mut self, w: WireId, k0: usize, k1: usize, pts: &[Vec2], h: usize) {
        let pr = &self.b.proj;
        for k in k0..k1 {
            let pid = self.st.wires[w].passes[k];
            let [p, q] = pr.edges[self.st.passes[pid].edge];
            let (pp, pq) = (pr.pos[p], pr.pos[q]);
            let len = (pq - pp).len().max(1.0);
            let near = self.iv.nom[pid] * len;
            self.drawn_x[pid] = crossing(pts, pp, pq, if near.is_finite() { near } else { 0.5 * len }).map(|x| (x, h));
        }
    }

    /// Left and right end of the portal of pass index `k` of wire `w` for the fractions
    /// `lo..hi` along the edge, seen along the travel direction.
    fn portal(&self, w: WireId, k: usize, lo: f64, hi: f64) -> (Vec2, Vec2) {
        let (st, pr) = (self.st, &self.b.proj);
        let wi = &st.wires[w];
        let e = st.passes[wi.passes[k]].edge;
        let t: TriId = wi.tris[k];
        let [p, q] = pr.edges[e];
        let (pp, pq) = (pr.pos[p], pr.pos[q]);
        let pt = |f: f64| super::funnel::edge_point(pp, pq, f);
        let a = pr.tris[t][pr.side(t, e)];
        if a == p {
            (pt(hi), pt(lo))
        } else {
            (pt(lo), pt(hi))
        }
    }
}

/// The index id an `against` label names (`item:N`, or `... (item:N)` as [`viols_measured`] names
/// routed copper).
pub fn against_item(against: &str) -> Option<usize> {
    let t = &against[against.find("item:")? + 5..];
    let n = t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len());
    t[..n].parse().ok()
}

/// draw-absorb A0: the label of forced candidate from ladder attempt `a` (-1 = the band, 6 = the
/// kept ERBS, 0..5 the ladder).
pub fn attempt_label(a: isize) -> &'static str {
    match a {
        ..0 => "erbs",
        0 => "attempt0",
        1 => "attempt1",
        3 => "attempt3",
        4 => "attempt4",
        5 => "attempt5",
        _ => "erbs_kept",
    }
}

/// [`Drawer::viols_of`] for any checker and index of accepted copper (D7: the realised diff-pair
/// tracks are checked against the real model, not the drawing's alias model).
pub fn viols_with(model: &BoardModel, opts: &Options, checker: &Checker, idx: &ItemIndex, items: &[Item], rep: &CheckReport) -> Vec<Viol> {
    viols_measured(model, opts, checker, idx, items, rep, true)
}

/// nd-perf F1: [`viols_with`] without the probes (`probe = false`): every track violation's length at
/// the floor the measured one is raised to (`tw.min(len.max(tw))`), everything else (kind, depth,
/// grouping by [`merge_viols`], via lengths) as measured. Each length is at most the measured one
/// and [`super::factors::violation_amount`] does not fall with the length, so every component of
/// [`viol_key`] (and the price) of the floor violations is at most the measured one, also in
/// floating point (the same terms in the same order, each no larger). O(violations) without
/// probes; with them see [`Drawer::viols_of`].
pub fn viols_measured(model: &BoardModel, _opts: &Options, checker: &Checker, idx: &ItemIndex, items: &[Item], rep: &CheckReport, probe: bool) -> Vec<Viol> {
    {
        // Routed copper (`item:N`) is named by its net: "track of SIG (item:12)".
        let name = |against: &str| -> String {
            let Some(id) = against.strip_prefix("item:").and_then(|x| x.parse::<usize>().ok()) else { return against.to_string() };
            match idx.net_of(id) {
                Some((net, via)) => format!(
                    "{} of {} ({against})",
                    if via { "via" } else { "track" },
                    model.net_name(net).map_or(net.to_string(), String::from)
                ),
                None => against.to_string(),
            }
        };
        let mut out = Vec::new();
        for v in &rep.violations {
            let Some(item) = items.get(v.item) else { continue };
            let depth = (v.required - v.gap).max(1) as f64;
            let kind = |via: bool| viol_kind(v, via);
            match item {
                Item::Via(x) => out.push(Viol {
                    kind: kind(true),
                    at: Vec2 { x: x.at.x as f64, y: -(x.at.y as f64) },
                    layer: v.layer,
                    depth_nm: depth,
                    len_nm: x.d as f64,
                    against: name(&v.against),
                    via: true,
                    src: ViolSrc::default(),
                }),
                Item::Track(t) => {
                    let TrackPrim::Seg { a, b } = t.prim else { continue };
                    let (a, b) = (a.math(), b.math());
                    let len = (b - a).len();
                    // Probes along the segment: which parameters `t` in [0, 1] are below the
                    // rule against this object. Coarse (every 0.5 mm, at most 48), then every
                    // 50 um around the coarse hits (or along the whole segment when none hit:
                    // a violation shorter than the coarse step).
                    let below = |ts: &[f64]| -> Vec<bool> {
                        let probes: Vec<Item> = ts.iter().map(|&u| track_item(t.net, t.layer, t.width as f64, a + (b - a) * u, a + (b - a) * u, None)).collect();
                        let pr = checker.check_against(idx, &probes, &[]);
                        (0..ts.len()).map(|i| pr.violations.iter().any(|x| x.item == i && x.against == v.against && x.layer == v.layer)).collect()
                    };
                    let grid = |lo: f64, hi: f64, step: f64, cap: usize| -> Vec<f64> {
                        let n = (((hi - lo) * len / step).ceil() as usize + 1).clamp(2, cap);
                        (0..n).map(|i| lo + (hi - lo) * i as f64 / (n - 1) as f64).collect()
                    };
                    if !probe {
                        let tw = t.width as f64;
                        out.push(Viol { kind: kind(false), at: (a + b) * 0.5, layer: v.layer, depth_nm: depth, len_nm: tw.min(len.max(tw)), against: name(&v.against), via: false, src: ViolSrc::default() });
                        continue;
                    }
                    let coarse = grid(0.0, 1.0, 500_000.0, 48);
                    let hc = below(&coarse);
                    let dt = 1.0 / (coarse.len() - 1) as f64;
                    let mut fine: Vec<f64> = Vec::new();
                    if hc.iter().any(|&h| h) {
                        for (i, &h) in hc.iter().enumerate() {
                            if h {
                                let (lo, hi) = ((coarse[i] - dt).max(0.0), (coarse[i] + dt).min(1.0));
                                fine.extend(grid(lo, hi, 50_000.0, 40));
                            }
                        }
                        fine.sort_by(f64::total_cmp);
                        fine.dedup_by(|x, y| (*x - *y).abs() * len < 1_000.0);
                    } else {
                        fine = grid(0.0, 1.0, 50_000.0, 400);
                    }
                    let hf = below(&fine);
                    // Length below the rule: the fine samples that hit, each standing for the
                    // stretch to its neighbours (half the gap on either side).
                    let mut blen = 0.0;
                    let (mut sum, mut nhit) = (Vec2::default(), 0usize);
                    for i in 0..fine.len() {
                        if hf[i] {
                            let l = if i > 0 { 0.5 * (fine[i] - fine[i - 1]) } else { 0.0 };
                            let r = if i + 1 < fine.len() { 0.5 * (fine[i + 1] - fine[i]) } else { 0.0 };
                            blen += (l + r) * len;
                            sum = sum + (a + (b - a) * fine[i]);
                            nhit += 1;
                        }
                    }
                    let at = if nhit == 0 { (a + b) * 0.5 } else { sum * (1.0 / nhit as f64) };
                    let tw = t.width as f64;
                    let blen = blen.max(tw.min(len.max(tw)));
                    out.push(Viol {
                        kind: kind(false),
                        at,
                        layer: v.layer,
                        depth_nm: depth,
                        len_nm: blen,
                        against: name(&v.against),
                        via: false,
                        src: ViolSrc::default(),
                    });
                }
            }
        }
        merge_viols(out)
    }
}

/// Debug (`TOPO_RUNPROV`, forced-draw): one stderr line per committed run of the drawing: the
/// writer (`ladder` = the first-draw ladder, `forced` = never drop), its source, the forced run's
/// octilinear outcome, its free-angle stretches and its points (mm, KiCad frame). Read only.
fn run_prov(kind: &str, w: WireId, net: i32, layer: usize, src: impl std::fmt::Display, tag: &str, pts: &[Vec2]) {
    if !crate::dbg::on("TOPO_RUNPROV") {
        return;
    }
    let any = super::octi::breaks(pts).0;
    let mm = pts.iter().map(|p| format!("({:.6}, {:.6})", p.x / 1e6, -p.y / 1e6)).collect::<Vec<_>>().join(", ");
    eprintln!("RUNPROV {kind} w{w} net {net} L{layer} src {src} octi {tag} any {} {:.3} pts [{mm}]", any.len(), any.iter().map(|a| a.2).sum::<f64>() / 1e6);
}

/// draw-loss-shorts r2 (`[drawing] via_size_room`): whether a legal via size whose planned-room
/// price ([`Drawer::via_plan_price`]) is `pp` replaces the best size so far (`best`: its price,
/// `None` before the first legal size). The sizes come largest first, so a later (smaller) size
/// wins only by taking strictly less of the planned room (by more than 1e-6 nm of price): equal
/// prices keep the larger via. O(1).
fn room_size_better(best: Option<f64>, pp: f64) -> bool {
    best.is_none_or(|b| pp < b - 1e-6)
}

/// The graded price shape `x + x^2` (smooth, growing, no cutoff; Dayan & Dai 1991 §8 p. 6) of
/// every room / shrink / squeeze price here: callers scale it (`pitch x (x + x^2)` and the like). O(1).
pub fn graded(x: f64) -> f64 {
    x + x * x
}

/// draw-loss-shorts r5 (`[drawing] via_shrink_price`, lead 2026-11-27: the net class via is the
/// default, a smaller one only as a graded price): the price of a via of diameter `d` where the
/// net class via is `d_class`, at weight `k` and the `planned_room` weight `room`:
/// `k room d_class (x + x^2)`, `x = (d_class - d) / d_class` (0 for the class via; the price
/// unit of the planned room it saves, [`Drawer::via_plan_price`], so the shrink wins only by
/// the room it gives back; the same convex form, Dayan & Dai 1991 §8 p. 6). O(1).
pub fn via_shrink_price(k: f64, room: f64, d_class: f64, d: f64) -> f64 {
    let x = ((d_class - d) / d_class.max(1.0)).max(0.0);
    k * room * d_class * graded(x)
}

/// draw-loss-shorts r8 (lead 2026-11-28, power via rule as a price in never drop): the price, in
/// violation units, of a forced via whose drill does not carry a trace of width `w` nm:
/// `x + x^2`, `x = (w - pi x drill) / w` (graded, at most 2: below any short in
/// [`force_via_key`]'s order, so a smaller via beats a short and a carrying one beats it at equal
/// violations). 0 for the net class via (`class`), a carrying drill or `w = 0` (rule off). O(1).
pub fn carry_price(w: f64, drill: f64, class: bool) -> f64 {
    if class || w <= 0.0 {
        return 0.0;
    }
    let x = ((w - std::f64::consts::PI * drill) / w).max(0.0);
    graded(x)
}

/// Why a via is smaller than its net class via (draw-loss-shorts r5, reported per net): at the
/// plan's site the class via fits the copper but takes planned room (`via_size_room`).
pub const SHRINK_ROOM: &str = "the class via takes a trace's planned room at the plan's site";
/// The via search's class-size best site takes planned room, a smaller size keeps it (`via_search_room`).
pub const SHRINK_SEARCH_ROOM: &str = "the class via's best site takes a trace's planned room";
/// No legal site of the class via (main's fallback to the smaller sizes).
pub const SHRINK_NO_SITE: &str = "no legal site for the class via";
/// Placed by force (never drop): the least violating site was of a smaller size.
pub const SHRINK_FORCED: &str = "forced via (no legal site of any size)";
/// r8: forced, and its drill does not carry the trace (`pi x drill < width`, the power via rule
/// priced, [`carry_price`]): the other sizes shorted.
pub const SHRINK_NOT_CARRYING: &str = "forced via whose drill does not carry the trace (pi x drill < width; the carrying sizes shorted)";
/// Another placement (a continued dangling end's lead via, its own size list).
pub const SHRINK_OTHER: &str = "a lead via of a continued end";

/// draw-loss-shorts r3 (`[drawing] via_search_room`): the short price the drawing's via search
/// adds to a site whose free room `room` (nm, [`Drawer::via_room`]: drawn copper and the planned
/// chords of the other wires through its triangle) is below 0, for a via of diameter `dv` at
/// clearance `c` and the `planned_room` weight `w`: the squeeze price (`w dv (x + x^2)`, `x` in via
/// diameters short of free room) of a disc one diameter plus its clearance deep in other copper,
/// `x = 2 + c / dv`, ramped in the deficit ([`super::viaopt::short_ramp`]: 0 at room 0, near the
/// full price a few micrometres below). The run of the wire whose room the via takes is then
/// forced across or into it (qm SW_OSD x VIN5V, room -0.004 mm: SW_OSD crossed the via); the
/// same proportion as the plan's site price (step = graded part at a deficit of `d + s`). O(1).
pub fn search_short_price(room: f64, dv: f64, c: f64, w: f64) -> f64 {
    let x = 2.0 + c / dv.max(1.0);
    super::viaopt::short_ramp(-room, w * dv * graded(x))
}

/// draw-loss-shorts r4: the free room the via search prices as a short ([`search_short_price`]):
/// the site's planned room `room` (with `[drawing] via_search_room`, `room_on`) and the negated
/// reach short depth `reach_short` (with `[drawing] via_reach_short`, `reach_on`), the smaller:
/// one short per site, the deeper. Infinite (no short) with both off. O(1).
pub fn search_short_room(room: f64, reach_short: f64, room_on: bool, reach_on: bool) -> f64 {
    let a = if room_on { room } else { f64::INFINITY };
    // no reach short = no bound (not room 0: the sites' room still orders equal prices)
    let b = if reach_on && reach_short > 0.0 { -reach_short } else { f64::INFINITY };
    a.min(b)
}

/// draw-loss-shorts r3: the via search's price of a site, `price` plus the short price of a
/// site taking planned room ([`search_short_price`]) when `[drawing] via_search_room` (`on`) is
/// set, else `price` (main). O(1).
pub fn search_site_price(on: bool, price: f64, room: f64, dv: f64, c: f64, w: f64) -> f64 {
    if on {
        price + search_short_price(room, dv, c, w)
    } else {
        price
    }
}

/// draw-loss-shorts r3 (`[drawing] via_search_room`): the via search over the sizes (largest
/// first). `carry`: the cheapest site `(price, room, payload)` of the sizes before whose best
/// took planned room; `best`: this size's best; `last`: no smaller size follows. Returns `(take,
/// carry)`: the cheaper of the two is taken when it keeps the planned room (room >= 0) or at
/// the last size, else carried on (equal prices keep the larger, earlier size). O(1).
type SizePick<T> = Option<(f64, f64, T)>;
fn search_size_pick<T>(carry: SizePick<T>, best: SizePick<T>, last: bool) -> (SizePick<T>, SizePick<T>) {
    let c = match (carry, best) {
        (Some(o), Some(b)) => Some(if o.0 <= b.0 { o } else { b }),
        (o, b) => o.or(b),
    };
    match c {
        Some(x) if x.1 < 0.0 && !last => (None, Some(x)),
        c => (c, None),
    }
}

/// nd-perf F2: `via_reach` prices its reach segments only when the price is read: `[vias]
/// reach_price` on (`reach_cost` is 0 while it is off), or the `TOPO_VIADBG` line that prints it.
pub fn reach_priced(opts: &Options) -> bool {
    opts.via_reach_price || crate::dbg::on("TOPO_VIADBG")
}

/// The key a forced candidate is chosen by: `(short amount, total amount, price)` ([`viol_key`]).
pub type ForcedKey = (f64, f64, f64);

/// The order of [`ForcedKey`]s: shorts first, then the total, then the price (`total_cmp`).
pub fn forced_key_cmp(a: &ForcedKey, b: &ForcedKey) -> std::cmp::Ordering {
    a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.total_cmp(&b.2))
}

/// nd-perf F1: the candidate of least exact key, the first index on ties (what `min_by` over the
/// exact keys returns), where `lbs[j]` is a lower bound of candidate `j`'s key and `exact(j)` its
/// exact key (computed at most once per `j`, only when the bound cannot rule `j` out). The
/// candidates are visited in ascending bound order (index on ties); the visit stops at the first
/// bound above the best exact key (every later one is at least as large, so it cannot win), and a
/// bound equal to it at a larger index is skipped (equal at best, it loses the tie). A branch and
/// bound over a finite set: the answer is the exhaustive one whenever `lbs[j] <= exact(j)`.
/// O(n log n) plus the exact keys it needs.
pub fn pick_by_bound(lbs: &[ForcedKey], mut exact: impl FnMut(usize) -> ForcedKey) -> Option<usize> {
    use std::cmp::Ordering;
    let mut order: Vec<usize> = (0..lbs.len()).collect();
    order.sort_by(|&a, &b| forced_key_cmp(&lbs[a], &lbs[b]).then(a.cmp(&b)));
    let mut best: Option<(ForcedKey, usize)> = None;
    for j in order {
        if let Some((bk, bi)) = best {
            match forced_key_cmp(&lbs[j], &bk) {
                Ordering::Greater => break,
                Ordering::Equal if j > bi => continue,
                _ => {}
            }
        }
        let k = exact(j);
        if best.is_none_or(|(bk, bi)| match forced_key_cmp(&k, &bk) {
            Ordering::Less => true,
            Ordering::Equal => j < bi,
            Ordering::Greater => false,
        }) {
            best = Some((k, j));
        }
    }
    best.map(|b| b.1)
}

/// One forced candidate of a run (never drop, M-B1): price, points, items, violations,
/// source, and (nd-perf F1) the checker report while it is not priced yet: then the violations
/// hold only its graze violations and the price is NaN.
pub(super) type ForcedCand = (f64, Vec<Vec2>, Vec<Item>, Vec<Viol>, &'static str, Option<CheckReport>);

pub(super) fn forced_key(vs: &[Viol], price: f64) -> ForcedKey {
    let k = viol_key(vs);
    (k.0, k.1, price)
}

mod necks;
mod runs;
mod vias;

#[cfg(test)]
mod tests;
