//! M3 step c (shopping list 6.2; design note `docs/progress/notes/m3-radii-spokes-design.md`
//! §4.3, §15): the extended rubber band (ERBS) of every stretch, from the spoke tips and stack
//! radii of [`super::radii`], and its check.
//!
//! **The ERBS is the shortest path of the band's homotopy class among the spoke tips** (Dayan
//! 1997, PDF pp. 25-26, printed pp. 14-15: the ERBS is "a minimal length member of the topological
//! class", its terminals a superset of the RBS's, the spoke ends added; the spokes PDF p. 32).
//! There is no order of gates to solve: the class says on which side of the path every obstacle
//! lies, and the shortest path of a class among point obstacles is the funnel through the sleeve
//! of a triangulation of the points (Erickson, lecture notes "Shortest (Homotopic) Paths",
//! sections "Crossing Sequences" and "Sleeves", docs/literature/erickson-shortest-homotopic.html;
//! Efrat, Kobourov & Lubiw 2006, PDF p. 9: the sleeve, then the funnel, O(n + k) per path;
//! Popov & Popov 2012, PDF p. 3, Fig. 3:
//! the funnel over circles classified left or right of the path, p. 2, Fig. 1: the taut thread
//! runs along the arcs). Per stretch:
//!
//! 1. **Obstacle points, each with its side** (left or right of the path):
//!    - every cut item: its two spoke tips, `a` (end of the spoke `p a`) on `p`'s side and `b`
//!      (end of `b q`) on `q`'s side of the band's crossing (the tips hold half the width, the
//!      clearance and the items between, [`super::radii::tip_point`]).
//!    - every passed corner (TW2 addendum A, `corner_points`): two crossings in a row of cuts that
//!      end at one vertex on the same side, the band passing the vertex without wrapping it. The
//!      arc round the vertex at the smaller tip radius, as the polygon circumscribed about the
//!      sector between the two cuts (Dayan PDF p. 32: the spokes of a point follow the final
//!      geometry; PDF p. 33, Fig. 11: they approximate the arc). Without it the funnel's chord
//!      between the two tips sagged into the inner wires' room.
//!    - every wrap: its arc at the stack radius, sampled inside the wrap's wedge (the octagon's
//!      vertices in the octagonal norm, a circumscribed polygon of `arc_step_deg` otherwise), on the
//!      wrapped vertex's side.
//!    - every feature of another net near the band (pads, via discs, holes, keepouts, junctions):
//!      its outline grown by half the width, its clearance and the placement margin
//!      ([`ErbsOpts::margin`]: `margin_nm + DRAW_TOL_NM`, 10 nm by default, which the tips and
//!      stack radii carry on every clearance too, so the copper keeps the rule after KiCad's
//!      rounding to whole nm; the sequential packer keeps the same) (the Minkowski sum with the norm's
//!      circumscribed unit polygon; the convex hull for a convex feature), on the feature's side.
//!      A feature at an end of an over-full cut the stretch is on is left out (the necked tips
//!      hold that clearance; it is a predicted violation).
//!    - a box round all of them (the triangulation covers the rough path).
//! 2. **Rough path** ([`rough_path`]): the band with a thin detour round every point the band
//!    passes on the wrong side: a spoke tip whose spoke the band's crossing lies on (the crossing
//!    before `a` or after `b` along the cut; Dayan PDF p. 32: the band goes round the spoke's
//!    end), every arc sample, a grown feature point on the other side of its nearest band piece.
//!    Detours leave at the nearest band point, so they never cross each other.
//! 3. **Sleeve** ([`sleeve`]): the triangulation edges the rough path crosses in a Delaunay
//!    triangulation of the points ([`Cdt`]), a crossing straight back over the same edge cancelled
//!    (the reduced sleeve of the class). A path that leaves the triangulation is a failure: no
//!    ERBS, the stretch is drawn the sequential way and counted (`erbs_fallback`).
//! 4. **Funnel** through the portals: every bend of the path lies on an obstacle point and turns
//!    toward it.
//!
//! **Check.** All ERBS of a layer against each other (different nets: half widths plus KiCad's
//! pairwise clearance) and against the sheet's features (pads, vias, holes, the outline). Dayan
//! PDF p. 26 claims SURF's spacing holds when the sketch is feasible; the proofs were not
//! obtained (inflated-sketch §2.5), so it is measured: a violation where an over-full cut carries
//! both parties (or the plan crosses them) is **predicted**; any other is an **`erbs_gap`**.
//!
//! Debug: `TOPO_RADII` puts the ERBS counts per layer in the cut report's summary;
//! `TOPO_ERBS_DUMP=<dir>` writes every layer's ERBS (cut report: `erbs-<layer>.json`, drawing:
//! `realise-L<n>.json`; read by `harness/erbs_accept.py`); `TOPO_ERBS_TIME` one line per stretch; `TOPO_ERBS_SLEEVE` the band, points, rough path,
//! portals and path of every stretch (mm; `TOPO_ERBS_SLEEVE=bad`: only failed stretches and those over 1.3 x their band).
//!
//! Complexity per stretch: O(n log n) for n obstacle points (the triangulation; the walk and the
//! funnel are O(n)); per layer the check O(segments x neighbours in the grid cells).

use super::cutflow::Stretch;
use super::demand::{Bound, Item};
use super::draw::{poly_dist, seg_seg_dist};
use super::radii::{tip_point, LayerOrder};
use super::sheet::{Feature, LayerSheet, Norm};
use super::state::point_in_poly;
use crate::cdt::Cdt;
use crate::geom::Vec2;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::f64::consts::{FRAC_PI_4, FRAC_PI_8, TAU};

thread_local! {
    /// Debug (`TOPO_ERBS_SLEEVE=bad`): the stretch is run again with its sleeve printed.
    static SLEEVE_AGAIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Print the sleeve of this stretch: `TOPO_ERBS_SLEEVE` set (any value but `bad`), or the
/// second run of a bad stretch under `TOPO_ERBS_SLEEVE=bad`.
fn sleeve_dbg() -> bool {
    match crate::dbg::val("TOPO_ERBS_SLEEVE") {
        Some("bad") => SLEEVE_AGAIN.with(|c| c.get()),
        Some(_) => true,
        None => false,
    }
}

/// ERBS options.
#[derive(Clone, Debug)]
pub struct ErbsOpts {
    /// Arc sample step of the Euclidean norm (degrees); the octagonal norm uses its 8 vertices.
    pub arc_step_deg: f64,
    /// The run's time limit: a stretch not started by then has no ERBS (its runs are drawn by the
    /// sequential ladder, counted in `timed_out`, with a warning). `None`: no limit.
    pub deadline: Option<std::time::Instant>,
    /// The run's cancel flag (the user's Cancel, the CPU-clock limit), as the deadline. The
    /// drawing passes it only while a Cancel may still stop the drawing (not in the TopoR loop's
    /// one drawing, which runs through, core.rs `draw_through`).
    pub stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// The run's time limit, read live: its overrun cap firing (from `floor` on, on the wall clock and on the
    /// plugin's CPU clock via `harden` alike) stops ERBS even after `deadline` was taken as
    /// a snapshot, and so does the drawing bound from `draw_start` (soft limit).
    pub limit: Option<std::sync::Arc<crate::control::TimeLimit>>,
    /// Soft limit: the drawing's start, from which `[run] drawing_grace_s` bounds ERBS
    /// ([`crate::control::TimeLimit::draw_bound`], read live at every stretch: a limit the plugin's
    /// CPU clock reaches while ERBS runs moves it). `None`: no drawing bound (hard: `deadline`).
    pub draw_start: Option<std::time::Instant>,
    /// The round's 1 s floor (core.rs `floor`): the overrun cap (wall clock or the CPU clock's
    /// `harden`) cuts ERBS only from then on, as it cuts the drawing (lead 2026-11-17).
    pub floor: Option<std::time::Instant>,
    /// Test-only: the first stretch of the layer fails ("injected sleeve failure"), to see its
    /// reason reach `failed` and the ERBS_FALLBACK line. [`realise`] sets it on the first layer
    /// that has a stretch only, so a run has exactly one injected failure whatever its layering.
    /// Always false in real runs.
    pub fail_first: bool,
    /// Placement margin on every feature clearance (nm; [`super::cutflow::MeasureOpts::margin`],
    /// the same value the tips and stack radii of [`super::radii::radii_layer_m`] carry): the
    /// grown features keep `half width + clearance + margin`, so the ERBS copper keeps the rule
    /// after rounding to whole nm. 0 = exact (the model tests).
    pub margin: f64,
    /// first-draw-45 P3 (`[drawing] octi_order`): the order of the wires for the drawing.
    pub octi_order: OctiOrder,
    /// draw-absorb A3 (`[drawing] band_passes`): passes of the iterated band realise per layer
    /// ([`band_passes`]); 0 = none (main).
    pub band_passes: usize,
    /// draw-loss-shorts B (`[drawing] via_band_side`, docs/dev/design/via-band-side.md §3 B): a
    /// planned via disc the band runs through (or wraps on its inside) is no "through" feature
    /// without a side but an obstacle on the plan's side of the band (the side of its wrapped
    /// vertex, else of its centre): the band is pushed round it to the full rule. false = main.
    pub via_band_side: bool,
}

impl Default for ErbsOpts {
    fn default() -> Self {
        ErbsOpts { arc_step_deg: 22.5, deadline: None, stop: None, limit: None, draw_start: None, floor: None, fail_first: false, margin: 0.0, octi_order: OctiOrder::Sweep, band_passes: 0, via_band_side: false }
    }
}

impl ErbsOpts {
    /// What stops ERBS now, if anything: the Cancel flag, the hard deadline, the overrun cap or the
    /// drawing bound (both read live). With the cap and the bound both passed, the earlier one
    /// (a CPU-clock `harden` has no instant: the bound, when it passed, came first). O(1).
    pub fn expired(&self) -> Option<ErbsStop> {
        // pause-button: the drawing's stop test waits at the pause gate; the instants here are on the
        // run's clock (`TimeLimit::now`, paused time left out) whenever the limit is given
        if let Some(l) = self.limit.as_ref() {
            l.hold();
        }
        let now = self.limit.as_ref().map_or_else(std::time::Instant::now, |l| l.now());
        if self.stop.as_ref().is_some_and(|f| f.load(std::sync::atomic::Ordering::Relaxed)) {
            return Some(ErbsStop::Cancel);
        }
        if self.deadline.is_some_and(|d| now >= d) {
            return Some(ErbsStop::Deadline);
        }
        let l = self.limit.as_ref()?;
        let bound = self.draw_start.and_then(|s| l.draw_bound(s)).filter(|&b| now >= b);
        // the cap's instant (the wall clock's, or the moment of the CPU clock's harden), not before the floor
        let wall_cap = l.cap_instant().map(|c| self.floor.map_or(c, |f| c.max(f)));
        let cap = wall_cap.is_some_and(|c| now >= c);
        match (bound, cap) {
            (Some(b), true) if wall_cap.is_some_and(|c| b <= c) => Some(ErbsStop::Bound),
            (_, true) => Some(ErbsStop::Cap),
            (Some(_), false) => Some(ErbsStop::Bound),
            (None, false) => None,
        }
    }
}

/// What stopped ERBS ([`ErbsOpts::expired`]): the stretches not started then are drawn the
/// sequential way (`timed_out`), and the erbs_timeout warning names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErbsStop {
    /// The run's Cancel flag ([`ErbsOpts::stop`]).
    Cancel,
    /// The hard limit ([`ErbsOpts::deadline`]).
    Deadline,
    /// The overrun cap (wall clock) or the plugin's CPU-clock cap (`harden`), both from the round's floor on.
    Cap,
    /// `[run] drawing_grace_s` past the later of the limit and the drawing's start.
    Bound,
}

/// Where an obstacle point comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GateSrc {
    /// A spoke tip of a cut item (index into [`LayerOrder::cuts`]).
    Cut(usize),
    /// An arc sample round sheet vertex `v` (a wrap at its stack radius).
    Arc(usize),
    /// A vertex of feature `f`'s outline grown by the half width and its clearance.
    Feature(usize),
    /// draw-absorb A3 (`[drawing] band_passes`): a point of another stretch's ERBS (index into the
    /// layer's stretches) grown by the pitch of the two: the band yields to its gap partner.
    Band(usize),
}

/// draw-absorb A3 (`[drawing] band_passes`): a segment `a b` of the ERBS of stretch `stretch`
/// that the yielding band must keep `r` (half both widths, the larger clearance and the margin)
/// from, on side `left` of the yielding band's present ERBS ([`band_passes`]).
#[derive(Clone, Copy, Debug)]
pub struct Wall {
    pub a: Vec2,
    pub b: Vec2,
    pub r: f64,
    pub stretch: usize,
    pub left: bool,
}

/// The obstacle behind a point: for a cut item its portal `a b` on the cut `p q` (the spokes `p a`
/// and `b q`); for an arc sample or a grown feature `a == b` (the point) and `p == q` (its root:
/// the wrapped vertex, the feature's nearest vertex).
#[derive(Clone, Copy, Debug)]
pub struct Gate {
    pub a: Vec2,
    pub b: Vec2,
    /// Width of the wire there.
    pub w: f64,
    pub src: GateSrc,
    pub p: Vec2,
    pub q: Vec2,
    /// `a` lies left of the path (for an arc or feature point: the point does).
    pub p_left: bool,
}

/// The ERBS of one stretch.
#[derive(Clone, Debug)]
pub struct Erbs {
    pub stretch: usize,
    /// Start, the bends (obstacle points, in path order), end.
    pub pts: Vec<Vec2>,
    /// Width at every point of `pts`.
    pub w: Vec<f64>,
    /// The obstacle (index into `gate_list`) of every point of `pts` (`None` at the terminals).
    pub at: Vec<Option<usize>>,
    /// `pts` without repeated and collinear points (the drawn shape).
    pub path: Vec<Vec2>,
    /// Every obstacle of the stretch (debug dump, precedes order).
    pub gate_list: Vec<Gate>,
    /// Obstacle points in the triangulation (frame included) and portals of the sleeve.
    pub points: usize,
    pub portals: usize,
    /// Coincident points of opposite sides (the later one left out): a passage of zero width.
    pub conflicts: usize,
    /// Features of other nets the band runs through (the plan's violation): no obstacle, the
    /// check counts them as predicted.
    pub through: Vec<usize>,
    /// Features of other nets within the half width plus their clearance of an end of the band
    /// (the wire's own end violates their clearance: the pad exit's neck): no obstacle and no
    /// spoke detour at them; the check counts them as predicted.
    pub exit: Vec<usize>,
    /// Obstacles whose push was settled away (opposite pushes with crossing spokes, rule 4 of
    /// round h): the band stays at their over-full room; the check counts its violations of their
    /// parties (the cut's ends and the stretches on the cut, the wrapped vertex's or the grown
    /// feature) as predicted, as an over-full cut's.
    pub settled: Vec<GateSrc>,
    /// Labelled points left out as obstacles (rule 5 of round h: no push, on the band's other
    /// side than their label). Their features stay in the check (`check_layer`).
    pub unenforced: usize,
    /// The sleeve reached the end (always true for a returned ERBS; kept for the reports).
    pub converged: bool,
    pub len: f64,
    pub band_len: f64,
}

/// The other party of a violation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Party {
    Stretch(usize),
    Feature(usize),
    Edge,
}

/// One clearance violation of an ERBS (the worst place per pair).
#[derive(Clone, Copy, Debug)]
pub struct Violation {
    pub stretch: usize,
    pub other: Party,
    pub at: Vec2,
    /// Required minus actual distance (nm).
    pub amount: f64,
    /// An over-full cut (or a planned crossing) carries both parties.
    pub predicted: bool,
}

/// Counts of one layer.
#[derive(Clone, Debug, Default)]
pub struct ErbsReport {
    pub stretches: usize,
    pub points: usize,
    pub portals: usize,
    pub conflicts: usize,
    /// Stretches whose sleeve did not reach the end (no ERBS: drawn the sequential way).
    pub failed: usize,
    pub len: f64,
    pub band_len: f64,
    pub predicted: usize,
    pub erbs_gap: usize,
    pub worst_gap: f64,
}

/// The ERBS of a layer: the stretches that have one, those whose sleeve failed (with the reason)
/// and the number not started before the time limit.
#[derive(Clone, Debug, Default)]
pub struct LayerErbs {
    pub es: Vec<Erbs>,
    pub failed: Vec<(usize, String)>,
    pub timed_out: usize,
    /// What stopped ERBS first (with `timed_out > 0`).
    pub stopped: Option<ErbsStop>,
}

/// Clockwise angle from `a` to `b` in `[0, 2 pi)`.
fn cw(a: Vec2, b: Vec2) -> f64 {
    let t = (-a.cross(b)).atan2(a.dot(b));
    if t < 0.0 {
        t + TAU
    } else {
        t
    }
}

/// Share of the way round a wrap (0 at the incoming side, 1 at the outgoing side) of the
/// direction `u` from the vertex, or `None` outside the wedge (as `cutflow::in_wedge`).
fn wedge_share(din: Vec2, dout: Vec2, left: bool, u: Vec2) -> Option<f64> {
    const TOL: f64 = 1e-9;
    let back = -din;
    let (a, lim) = if left { (cw(dout, u), cw(dout, back)) } else { (cw(u, dout), cw(back, dout)) };
    (a > TOL && a < lim - TOL).then(|| 1.0 - a / lim)
}

/// The unit directions of the norm's circumscribed polygon and its vertex radius factor: the
/// octagon with its flat sides facing the octilinear directions (vertices at 22.5 + k 45 degrees,
/// radius `1 / cos 22.5`) in the octagonal norm; a polygon of `arc_step_deg` in the Euclidean.
fn norm_dirs(norm: Norm, arc_step_deg: f64) -> (Vec<Vec2>, f64) {
    match norm {
        Norm::Octagonal => ((0..8).map(|k| Vec2 { x: (FRAC_PI_8 + k as f64 * FRAC_PI_4).cos(), y: (FRAC_PI_8 + k as f64 * FRAC_PI_4).sin() }).collect(), 1.0 / FRAC_PI_8.cos()),
        Norm::Euclid => {
            let st = arc_step_deg.clamp(1.0, 45.0).to_radians();
            let n = (TAU / st).round().max(8.0) as usize;
            let st = TAU / n as f64;
            ((0..n).map(|k| Vec2 { x: (k as f64 * st).cos(), y: (k as f64 * st).sin() }).collect(), 1.0 / (0.5 * st).cos())
        }
    }
}

/// A vertex end of a cut (addendum A): vertex, position, feature, the tip on its side, its label.
type CutEnd = (usize, Vec2, usize, Vec2, bool);

/// TW2 addendum A: the arc points of a stretch that passes sheet vertex `v` between two
/// consecutive cut crossings (directions `ua`, `ub` from `v`, its spoke tips at radius `rho` in the
/// norm there), inside the sector that holds `um` (the direction from `v` to the band between the
/// two crossings). Dayan 1997 PDF p. 32: "The number of spokes required at each point is related
/// to the final geometry"; PDF p. 33, Fig. 11: for any-angle routing the spokes approximate the
/// arc. The tips alone leave the sector open, and the funnel's chord between them sags
/// `rho (1 - cos(alpha / 2))` into the inner wires' room (serpentine_bundle: 0.135 mm).
/// - Euclidean: the polygon circumscribed about the sector's own arc. The sector is split into
///   `m = ceil(alpha / step)` parts of `d = alpha / m`, with vertices at `ua + (i + 1/2) d`, radius
///   `rho / cos(d / 2)`. The tips are the tangent points of its first and last edges, so the chain
///   tip, vertices, tip lies on tangents of the circle (no sag). Its length exceeds the arc by about
///   `d^2 / 12` of it.
/// - Octagonal: the octagon's own vertices strictly inside the sector (as a wrap's arc). The tips lie
///   on the octagon, so the chain runs on its sides.
///
/// Empty for a sector of pi or more, or of less than 1e-9 rad. O(alpha / step).
fn corner_points(v: Vec2, ua: Vec2, ub: Vec2, um: Vec2, rho: f64, norm: Norm, arc_step_deg: f64) -> Vec<Vec2> {
    let ang = |u: Vec2| u.y.atan2(u.x);
    let md = |x: f64| x.rem_euclid(TAU);
    let (aa, am, ab) = (ang(ua), ang(um), ang(ub));
    let (dm, db) = (md(am - aa), md(ab - aa));
    // The signed sweep from `ua` to `ub` through `um`.
    let sweep = if dm < db { db } else { db - TAU };
    if sweep.abs() >= std::f64::consts::PI - 1e-9 || sweep.abs() < 1e-9 || rho <= 0.0 {
        return Vec::new();
    }
    let dir = |a: f64| Vec2 { x: a.cos(), y: a.sin() };
    match norm {
        Norm::Euclid => {
            let st = arc_step_deg.clamp(1.0, 45.0).to_radians();
            let m = (sweep.abs() / st).ceil().max(1.0);
            let d = sweep / m;
            let r = rho / (0.5 * d).cos();
            (0..m as usize).map(|i| v + dir(aa + (i as f64 + 0.5) * d) * r).collect()
        }
        Norm::Octagonal => {
            let (dirs, grow) = norm_dirs(norm, arc_step_deg);
            let inside = |u: Vec2| {
                let du = md(ang(u) - aa);
                if sweep > 0.0 {
                    du > 1e-9 && du < sweep - 1e-9
                } else {
                    du < TAU - 1e-9 && du > TAU + sweep + 1e-9
                }
            };
            // In sweep order from `ua` (the chain tip A, points, tip B).
            let along = |u: Vec2| if sweep > 0.0 { md(ang(u) - aa) } else { TAU - md(ang(u) - aa) };
            let mut us: Vec<Vec2> = dirs.into_iter().filter(|&u| inside(u)).collect();
            us.sort_by(|&x, &y| along(x).total_cmp(&along(y)));
            us.into_iter().map(|u| v + u * (rho * grow)).collect()
        }
    }
}

/// Position of `x` along the polyline `band` (segment index plus share), by its nearest segment. O(band).
fn band_pos(band: &[Vec2], x: Vec2) -> f64 {
    let mut best = (f64::INFINITY, 0.0);
    for (j, w) in band.windows(2).enumerate() {
        let ab = w[1] - w[0];
        let u = ((x - w[0]).dot(ab) / ab.len2().max(1e-18)).clamp(0.0, 1.0);
        let d = (w[0] + ab * u - x).len2();
        if d < best.0 {
            best = (d, j as f64 + u);
        }
    }
    best.1
}

/// Side of point `x` against the polyline `band` (`true`: left of its direction of travel) and
/// the distance to it. The nearest piece decides; at a corner both pieces' sides, and where they
/// differ (the cone outside the corner) the outer side of the turn. O(band).
fn band_side(band: &[Vec2], x: Vec2) -> (bool, f64) {
    let n = band.len();
    if n < 2 {
        return (false, band.first().map_or(f64::INFINITY, |&b| (x - b).len()));
    }
    let mut best = (f64::INFINITY, 0usize, 0.0f64);
    for j in 0..n - 1 {
        let (a, b) = (band[j], band[j + 1]);
        let d = b - a;
        let l2 = d.len2();
        let t = if l2 > 0.0 { ((x - a).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
        let d2 = (x - (a + d * t)).len2();
        if d2 < best.0 {
            best = (d2, j, t);
        }
    }
    let (d2, j, t) = best;
    let side = |j: usize| (band[j + 1] - band[j]).cross(x - band[j]) > 0.0;
    let corner = |k: usize| {
        let (sa, sb) = (side(k - 1), side(k));
        if sa == sb {
            sa
        } else {
            (band[k] - band[k - 1]).cross(band[k + 1] - band[k]) < 0.0
        }
    };
    let left = if t <= 0.0 && j > 0 {
        corner(j)
    } else if t >= 1.0 && j + 2 < n {
        corner(j + 1)
    } else {
        side(j)
    };
    (left, d2.sqrt())
}

/// Distance of `x` to the polyline `band`. O(band).
fn band_dist(band: &[Vec2], x: Vec2) -> f64 {
    band.windows(2).map(|w| seg_seg_dist(x, x, w[0], w[1])).fold(f64::INFINITY, f64::min)
}

/// Convex hull (counter-clockwise, Andrew's monotone chain). O(n log n).
fn hull(mut p: Vec<Vec2>) -> Vec<Vec2> {
    p.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    p.dedup_by(|a, b| a.x == b.x && a.y == b.y);
    if p.len() < 3 {
        return p;
    }
    let mut h: Vec<Vec2> = Vec::with_capacity(2 * p.len());
    for pass in 0..2 {
        let start = h.len();
        let it: Box<dyn Iterator<Item = &Vec2>> = if pass == 0 { Box::new(p.iter()) } else { Box::new(p.iter().rev()) };
        for &q in it {
            while h.len() >= start + 2 && (h[h.len() - 1] - h[h.len() - 2]).cross(q - h[h.len() - 2]) <= 0.0 {
                h.pop();
            }
            h.push(q);
        }
        h.pop();
    }
    h
}

/// The outline of `poly` grown by `r` in the planning norm, as points: every vertex's
/// circumscribed polygon (`dirs` x `r x grow`); for a convex feature their hull (the Minkowski
/// sum), else the points not nearer the feature than `r`. O(vertices x dirs).
fn grown(poly: &[Vec2], r: f64, dirs: &[Vec2], grow: f64) -> Vec<Vec2> {
    let cand: Vec<Vec2> = poly.iter().flat_map(|&v| dirs.iter().map(move |&u| v + u * (r * grow))).collect();
    if poly.len() < 3 {
        return cand;
    }
    let n = poly.len();
    let convex = (0..n).all(|i| (poly[(i + 1) % n] - poly[i]).cross(poly[(i + 2) % n] - poly[(i + 1) % n]) >= 0.0);
    if convex {
        hull(cand)
    } else {
        cand.into_iter().filter(|&x| !point_in_poly(x, poly) && poly_dist(x, poly) >= r - 1.0).collect()
    }
}

/// Bits of a point (exact coincidence).
fn key(p: Vec2) -> (u64, u64) {
    (p.x.to_bits(), p.y.to_bits())
}

/// The shortest path through the portals (`(left, right)` in the direction of travel, the
/// terminals as points). Corners with the portal index.
fn pull(ports: &[(Vec2, Vec2)]) -> Vec<(Vec2, usize)> {
    super::funnel::funnel(ports)
}

/// One stretch's obstacle points and their sides.
struct Points {
    pts: Vec<Vec2>,
    /// 0 start, 1 end, 2 left, 3 right, 4 frame (no side).
    lab: Vec<u8>,
    gate: Vec<Option<usize>>,
    w: Vec<f64>,
    /// The rough path's detour round the point ([`Detour`]).
    det: Vec<Detour>,
    seen: HashMap<(u64, u64), usize>,
    /// Points by [`MERGE`] cell.
    grid: HashMap<(i64, i64), Vec<usize>>,
    conflicts: usize,
}

impl Points {
    fn new(s: Vec2, e: Vec2, w: f64) -> Points {
        let mut seen = HashMap::new();
        seen.insert(key(s), 0);
        seen.entry(key(e)).or_insert(1);
        Points { pts: vec![s, e], lab: vec![0, 1], gate: vec![None, None], w: vec![w, w], det: vec![Detour::Never, Detour::Never], seen, grid: HashMap::new(), conflicts: 0 }
    }

    /// Add a point (the first of coincident points stays; one of the other side is a conflict).
    #[cfg(test)]
    fn add(&mut self, p: Vec2, left: bool, gate: Option<usize>, w: f64) {
        self.add_at(p, if left { 2 } else { 3 }, gate, w, Detour::Auto);
    }

    fn add_at(&mut self, p: Vec2, lab: u8, gate: Option<usize>, w: f64, det: Detour) {
        if !(p.x.is_finite() && p.y.is_finite()) {
            return;
        }
        // Points closer than [`MERGE`] are one obstacle (a detour's loop is [`EPS`] wide).
        let cell = |v: f64| (v / MERGE).floor() as i64;
        let (cx, cy) = (cell(p.x), cell(p.y));
        let mut found = self.seen.get(&key(p)).copied();
        if found.is_none() {
            'o: for dx in -1..=1 {
                for dy in -1..=1 {
                    for &i in self.grid.get(&(cx + dx, cy + dy)).map_or(&[][..], |v| v.as_slice()) {
                        if (self.pts[i] - p).len() <= MERGE {
                            found = Some(i);
                            break 'o;
                        }
                    }
                }
            }
        }
        if found.is_none() {
            self.grid.entry((cx, cy)).or_default().push(self.pts.len());
        }
        match found {
            Some(i) => {
                if self.lab[i] >= 2 && self.lab[i] <= 3 && lab <= 3 && self.lab[i] != lab {
                    self.conflicts += 1;
                }
            }
            None => {
                self.seen.insert(key(p), self.pts.len());
                self.pts.push(p);
                self.lab.push(lab);
                self.gate.push(gate);
                self.w.push(w);
                self.det.push(det);
            }
        }
    }

    /// A box round every point and the band, 1 mm out: the triangulation covers the rough path.
    fn frame(&mut self, band: &[Vec2]) {
        let (mut lo, mut hi) = (Vec2 { x: f64::INFINITY, y: f64::INFINITY }, Vec2 { x: f64::NEG_INFINITY, y: f64::NEG_INFINITY });
        for &p in self.pts.iter().chain(band) {
            lo = Vec2 { x: lo.x.min(p.x), y: lo.y.min(p.y) };
            hi = Vec2 { x: hi.x.max(p.x), y: hi.y.max(p.y) };
        }
        let m = 1.0e6;
        let (lo, hi) = (lo - Vec2 { x: m, y: m }, hi + Vec2 { x: m, y: m });
        let c = (lo + hi) * 0.5;
        for p in [lo, Vec2 { x: hi.x, y: lo.y }, hi, Vec2 { x: lo.x, y: hi.y }, Vec2 { x: c.x, y: lo.y }, Vec2 { x: hi.x, y: c.y }, Vec2 { x: c.x, y: hi.y }, Vec2 { x: lo.x, y: c.y }] {
            self.add_at(p, 4, None, 0.0, Detour::Never);
        }
    }
}

/// Whether the rough path goes round a point ([`rough_path`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Detour {
    /// When the point lies on the other side of the band than its label (nearest piece), from
    /// the nearest band point (a grown feature's point).
    Auto,
    /// Always, from this band point: a spoke tip the band's crossing of its cut lies beyond (the
    /// crossing, Dayan's spoke: the spoke `p a` or `b q` is crossed), an arc sample (its wrapped
    /// vertex).
    From(Vec2),
    /// Never (a spoke tip whose spoke the band does not cross, the terminals, the frame).
    Never,
}

/// The band crosses (or touches) the spoke from feature vertex `root` to its grown point `x`:
/// the band runs between the point and its feature (Dayan 1997 PDF p. 32: a band that crosses a
/// spoke goes round its end). O(band).
fn spoke_crossed(band: &[Vec2], x: Vec2, root: Vec2) -> bool {
    band.windows(2).any(|w| seg_touch(w[0], w[1], x, root))
}

/// The segments `a b` and `c d` cross or touch (an end on the other segment). O(1).
fn seg_touch(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let o = |p: Vec2, q: Vec2, r: Vec2| (q - p).cross(r - p);
    let (o1, o2, o3, o4) = (o(a, b, c), o(a, b, d), o(c, d, a), o(c, d, b));
    if o1 * o2 < 0.0 && o3 * o4 < 0.0 {
        return true;
    }
    let on = |p: Vec2, q: Vec2, r: Vec2| seg_seg_dist(r, r, p, q) <= ON;
    on(a, b, c) || on(a, b, d) || on(c, d, a) || on(c, d, b)
}

/// Distance under which a point counts as on a line (nm): its side is its label.
const ON: f64 = 0.5;
/// Half size of a detour round a point (nm).
const EPS: f64 = 5.0;
/// Points closer than this are one obstacle (nm).
const MERGE: f64 = 4.0 * EPS;

/// Detours whose bases coincide (within [`ON`]: a band vertex is the end of one piece and the
/// start of the next, its arclength one rounding apart) leave from one base in angle order; split
/// by the rounding, two of them would cross (qmtech st 359). `det` sorted by arclength, entries
/// (arclength, angle, point, base). O(d log d).
fn same_base(det: &mut [(f64, f64, usize, Vec2)]) {
    let mut a = 0;
    while a < det.len() {
        let mut b = a + 1;
        while b < det.len() && (det[b].3 - det[a].3).len() <= ON {
            b += 1;
        }
        if b - a > 1 {
            let (s0, x0) = (det[a].0, det[a].3);
            for e in &mut det[a..b] {
                e.0 = s0;
                e.3 = x0;
            }
            det[a..b].sort_by(|p, q| p.1.total_cmp(&q.1));
        }
        a = b;
    }
}

/// The rough path: the band with a detour round every point on the wrong side of it, so that
/// every labelled point lies on its own side (Dayan 1997 PDF p. 32: a band that crosses a spoke
/// goes round the spoke's tip). A detour ([`Step::Loop`]) leaves the band at its base (the band's
/// crossing of the spoke, or the nearest band point); the sleeve walk takes it out to the point,
/// once round it and back over the same edges, so it adds one turn round that point only.
/// Detours at one place leave in the order the path meets them (the angle from the backward
/// direction; one base for those within `ON`, [`same_base`]). O(points x band + d log d).
fn rough_path(band: &[Vec2], pp: &Points) -> Vec<Step> {
    let n = band.len();
    let mut cum = vec![0.0; n];
    for k in 1..n {
        cum[k] = cum[k - 1] + (band[k] - band[k - 1]).len();
    }
    // Nearest place on the band pieces that overlap arclengths `win`: (arclength, point,
    // incoming direction).
    let place = |x: Vec2, win: (f64, f64)| -> (f64, Vec2, Vec2) {
        let mut best = (f64::INFINITY, 0usize, 0.0);
        for j in 0..n - 1 {
            if cum[j + 1] < win.0 || cum[j] > win.1 {
                continue;
            }
            let d = band[j + 1] - band[j];
            let l2 = d.len2();
            let t = if l2 > 0.0 { ((x - band[j]).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let d2 = (x - (band[j] + d * t)).len2();
            if d2 < best.0 {
                best = (d2, j, t);
            }
        }
        let (_, j, t) = best;
        let seg = (band[j + 1] - band[j]).unit().unwrap_or(Vec2 { x: 1.0, y: 0.0 });
        // At a vertex the incoming direction is the piece before it.
        let din = if t <= 0.0 && j > 0 { (band[j] - band[j - 1]).unit().unwrap_or(seg) } else { seg };
        (cum[j] + t * (cum[j + 1] - cum[j]), band[j] + (band[j + 1] - band[j]) * t, din)
    };
    let mut det: Vec<(f64, f64, usize, Vec2)> = Vec::new();
    for i in 2..pp.pts.len() {
        if pp.lab[i] != 2 && pp.lab[i] != 3 {
            continue;
        }
        let p = pp.pts[i];
        let (l, d) = band_side(band, p);
        // The detour leaves at the nearest band point (such detours never cross each other: a
        // point of one lies nearer its own base); a spoke tip's or an arc sample's from the
        // nearest point of the band near its crossing or wrapped vertex.
        let all = (f64::NEG_INFINITY, f64::INFINITY);
        let (s, x, din) = match pp.det[i] {
            Detour::Never => continue,
            Detour::Auto if d <= ON || l == (pp.lab[i] == 2) => continue,
            // Nearest to an end of the band (behind the start or past the end): the band does
            // not pass it, it has no side to change.
            Detour::Auto => match place(p, all) {
                (s, _, _) if s <= ON || s >= cum[n - 1] - ON => continue,
                pl => pl,
            },
            Detour::From(x) if (p - x).len() <= ON => continue,
            Detour::From(x) => {
                let sx = place(x, all).0;
                let r = 2.0 * (p - x).len() + 1.0e3;
                place(p, (sx - r, sx + r))
            }
        };
        let u = (p - x).unit().unwrap_or(din);
        // The angle from the backward direction, turning toward the point's side of the band
        // (counter-clockwise for a point right of it): the order the path meets them round a
        // corner, past 180 degrees too.
        let l = din.cross(p - x) > 0.0 || (din.cross(p - x) == 0.0 && l);
        let ang = if l { cw(-din, u) } else { cw(u, -din) };
        det.push((s, ang, i, x));
    }
    det.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    same_base(&mut det);
    // Detours from one base along one ray (a spoke tip on an arc sample's ray): the farther
    // first. The nearer point lies beside the farther one's loop, and a loop round the pair is the
    // farther one's then the nearer one's; in the other order the path winds round the pair.
    // "One ray" within the sleeve walk's own tie (ON per unit of leg): a looser tolerance puts a
    // point the walk passes on the other side in this order, and the class loops out to it and
    // back (erbs-spikes M1).
    let along = |a: &(f64, f64, usize, Vec2), b: &(f64, f64, usize, Vec2)| {
        let (pa, pb) = (pp.pts[a.2] - a.3, pp.pts[b.2] - b.3);
        (a.3 - b.3).len() <= ON && pa.dot(pb) > 0.0 && pa.cross(pb).abs() <= ON * pa.len().max(pb.len())
    };
    let mut swapped = true;
    while swapped {
        swapped = false;
        for k in 1..det.len() {
            if along(&det[k - 1], &det[k]) && (pp.pts[det[k - 1].2] - det[k - 1].3).len() < (pp.pts[det[k].2] - det[k].3).len() {
                det.swap(k - 1, k);
                swapped = true;
            }
        }
    }
    let mut out: Vec<Step> = Vec::with_capacity(n + 2 * det.len());
    let mut at = band[0];
    let to = |q: Vec2, out: &mut Vec<Step>, at: &mut Vec2| {
        if q != *at {
            out.push(Step::To(q));
            *at = q;
        }
    };
    let mut k = 1;
    for &(s, _, i, x) in &det {
        while k < n && cum[k] <= s {
            to(band[k], &mut out, &mut at);
            k += 1;
        }
        if (pp.pts[i] - x).len() <= ON {
            continue;
        }
        to(x, &mut out, &mut at);
        out.push(Step::Loop(i));
    }
    for &q in &band[k..] {
        to(q, &mut out, &mut at);
    }
    out
}

/// One step of the rough path ([`rough_path`], walked by [`sleeve`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// The straight piece from where the path is to this point.
    To(Vec2),
    /// One turn round obstacle point `i` from where the path is (its base on the band): out along
    /// the straight segment to the point, once round it (counter-clockwise for a left label, so it
    /// ends on the path's left), back the same way. The way back crosses exactly the edges of the
    /// way out in reverse, so the loop never winds round another point (a point on the segment
    /// counts as on `i`'s label side of it for both legs, as a thin loop on the other side would
    /// leave it).
    Loop(usize),
}

/// The rough path as points (debug print, plots): every loop drawn thin, out on one side of the
/// ray and back on the other round the point.
fn rough_points(start: Vec2, steps: &[Step], pp: &Points) -> Vec<Vec2> {
    let mut out = vec![start];
    let mut at = start;
    for st in steps {
        match *st {
            Step::To(q) => {
                out.push(q);
                at = q;
            }
            Step::Loop(i) => {
                let p = pp.pts[i];
                let Some(d) = (p - at).unit() else { continue };
                let nn = if pp.lab[i] == 2 { -d.perp() } else { d.perp() };
                out.extend([p + d * EPS + nn * EPS, p + d * EPS - nn * EPS, p - d * EPS - nn * EPS, p - d * EPS + nn * (0.5 * EPS), at]);
            }
        }
    }
    out
}

/// The sleeve's portals: the triangulation edges the rough path crosses from `pts[0]` to `pts[1]`
/// in a Delaunay triangulation of the points (Efrat, Kobourov & Lubiw 2006, PDF p. 9: the funnel
/// "follows the path through the triangulation"), a crossing straight back over the edge before
/// cancelled (the reduced sleeve of the homotopy class: Erickson's notes, "Crossing Sequences":
/// two paths are homotopic iff their reduced crossing sequences agree; adjacent equal crossings
/// cancel), as point
/// indices `(left, right)` in the direction of travel. A band piece closer than [`ON`] to a
/// vertex's line takes the vertex's label; a loop's leg gives such a vertex the loop point's
/// label side, the same on the way out and back ([`Step::Loop`]). `Err` when the path leaves the
/// triangulation or a straight piece crosses more faces than there are (the side test cycles).
/// O(n log n + crossings of the unreduced path).
fn sleeve(pp: &Points, rough: &[Step]) -> Result<Vec<(usize, usize)>, String> {
    let cdt = Cdt::build(&pp.pts, &[])?;
    let topo = cdt.topology();
    let nc = cdt.num_vertices();
    let mut inp = vec![usize::MAX; nc];
    for i in 0..pp.pts.len() {
        let c = cdt.vertex_index(i);
        if c < nc && inp[c] == usize::MAX {
            inp[c] = i;
        }
    }
    let lab = |c: usize| inp.get(c).filter(|&&i| i != usize::MAX).map_or(4, |&i| pp.lab[i]);
    let (cs, ce) = (cdt.vertex_index(0), cdt.vertex_index(1));
    if cs == ce {
        return Ok(Vec::new());
    }
    let mut face_of: HashMap<(usize, usize), usize> = HashMap::with_capacity(3 * topo.faces.len());
    for (fi, f) in topo.faces.iter().enumerate() {
        for k in 0..3 {
            face_of.insert((f[k], f[(k + 1) % 3]), fi);
        }
    }
    let pos = |c: usize| cdt.vertex_pos(c);
    // Side of vertex c against the line a -> b: true = left. Within ON of the line: `tie`, or
    // without one the vertex's own label.
    let left_of = |c: usize, a: Vec2, b: Vec2, tie: Option<bool>| {
        let d = b - a;
        let l = d.len();
        let o = d.cross(pos(c) - a);
        if l > 0.0 && o.abs() <= ON * l {
            tie.unwrap_or(lab(c) != 3)
        } else {
            o > 0.0
        }
    };
    // Inside (or on) face f: no edge has the point strictly outside.
    let inside = |f: [usize; 3], x: Vec2| (0..3).all(|k| (pos(f[(k + 1) % 3]) - pos(f[k])).cross(x - pos(f[k])) >= -ON * (pos(f[(k + 1) % 3]) - pos(f[k])).len());
    let mut star: Vec<Vec<usize>> = vec![Vec::new(); nc];
    for (fi, f) in topo.faces.iter().enumerate() {
        for &c in f {
            star[c].push(fi);
        }
    }
    // A piece that leaves a vertex: the face round it whose wedge holds the piece.
    let leave = |c: usize, a: Vec2, b: Vec2, tie: Option<bool>| {
        star[c].iter().copied().find(|&fi| {
            let f = topo.faces[fi];
            let k = f.iter().position(|&v| v == c).unwrap_or(0);
            !left_of(f[(k + 1) % 3], a, b, tie) && left_of(f[(k + 2) % 3], a, b, tie)
        })
    };
    // Round vertex c from face `from` to face `to` (clockwise: c stays on the right), the edges
    // crossed into `rec`; `full`: once all round (`to` = `from`).
    let round = |c: usize, from: usize, to: usize, cw: bool, full: bool, rec: &mut Vec<(usize, usize)>| -> Result<(), String> {
        let mut fi = from;
        let mut n = 0;
        while fi != to || (full && n == 0) {
            n += 1;
            if n > star[c].len() + 1 {
                return Err("the walk round a point on the path does not close".into());
            }
            let f = topo.faces[fi];
            let k = f.iter().position(|&v| v == c).unwrap_or(0);
            let (x1, x2) = (f[(k + 1) % 3], f[(k + 2) % 3]);
            let (l, r, key) = if cw { (x1, c, (x1, c)) } else { (c, x2, (c, x2)) };
            rec.push((l, r));
            let Some(&nf) = face_of.get(&key) else { return Err("the path left the triangulation (the hull)".into()) };
            fi = nf;
        }
        Ok(())
    };
    // A straight piece a -> b from face `fi` (which holds a): the edges it crosses into `rec`;
    // ends in the face that holds b, or with `to_v` the first face with that vertex. A piece
    // from a vertex leaves through the face that holds it (round an obstacle point there on its
    // label side). A straight piece crosses a face at most once: more steps than faces = a cycle.
    let nf = topo.faces.len();
    let walk = |mut fi: usize, a: Vec2, b: Vec2, to_v: Option<usize>, tie: Option<bool>, wi: usize, rec: &mut Vec<(usize, usize)>| -> Result<usize, String> {
        let f = topo.faces[fi];
        if let Some(&c) = f.iter().find(|&&c| (pos(c) - a).len() <= ON && Some(c) != to_v) {
            let Some(fl) = leave(c, a, b, tie) else { return Err("no face round a vertex on the path holds its next piece".into()) };
            // The path runs through an obstacle point: go round it on the side opposite its
            // label, crossing its spokes from the face it arrived in to the one it leaves by
            // (right label: clockwise, the point stays right; left: counter-clockwise).
            if matches!(lab(c), 2 | 3) {
                round(c, fi, fl, lab(c) == 3, false, rec)?;
            }
            fi = fl;
        }
        let mut steps = 0;
        loop {
            let f = topo.faces[fi];
            match to_v {
                Some(v) if f.contains(&v) => return Ok(fi),
                None if inside(f, b) => return Ok(fi),
                _ => {}
            }
            steps += 1;
            if steps > nf + 8 {
                return Err("the walk through the triangulation does not end".into());
            }
            if steps + 12 > nf + 8 && sleeve_dbg() {
                eprintln!("  walk piece {wi} {:?} -> {:?}: face {:?} labels {:?} sides {:?}", a, b, f.map(&pos), f.map(&lab), f.map(|c| left_of(c, a, b, tie)));
            }
            // The exit edge: from a right vertex to a left one (counter-clockwise), b beyond it.
            let mut next = None;
            for k in 0..3 {
                let (vi, vj) = (f[k], f[(k + 1) % 3]);
                if !left_of(vi, a, b, tie) && left_of(vj, a, b, tie) {
                    next = Some((vj, vi));
                    break;
                }
            }
            let Some((l, r)) = next else {
                if sleeve_dbg() {
                    eprintln!("  no exit: face {:?} labels {:?} seg {:?} -> {:?}", f.map(&pos), f.map(&lab), a, b);
                }
                return Err("no exit edge (the path runs along a vertex of both sides)".into());
            };
            rec.push((l, r));
            let Some(&nf2) = face_of.get(&(l, r)) else { return Err("the path left the triangulation (the hull)".into()) };
            fi = nf2;
        }
    };
    let mut out: Vec<(usize, usize)> = Vec::new();
    // A crossing straight back over the edge before cancels it (the reduced sleeve).
    let cross = |l: usize, r: usize, out: &mut Vec<(usize, usize)>| {
        if out.last() == Some(&(r, l)) {
            out.pop();
        } else {
            out.push((l, r));
        }
    };
    let Some(&f0) = star[cs].first() else { return Err("no face at the start".into()) };
    let (mut fi, mut at) = (f0, pp.pts[0]);
    // The last straight piece ends at the end vertex (the walk stops in a face of it).
    let Some(last) = rough.iter().rposition(|st| matches!(st, Step::To(_))) else { return Err("rough path of one point".into()) };
    let mut rec: Vec<(usize, usize)> = Vec::new();
    for (wi, st) in rough.iter().enumerate() {
        rec.clear();
        match *st {
            Step::To(b) => {
                fi = walk(fi, at, b, (wi == last).then_some(ce), None, wi, &mut rec)?;
                at = b;
            }
            Step::Loop(i) => {
                let c = cdt.vertex_index(i);
                if c >= nc || (pp.pts[i] - at).len() <= ON {
                    continue;
                }
                // Out to the point (points on the segment on its label side), once round it on
                // its label side, back over the same edges; the path is then where it left.
                let fp = walk(fi, at, pp.pts[i], Some(c), Some(pp.lab[i] == 2), wi, &mut rec)?;
                let legs = rec.len();
                round(c, fp, fp, pp.lab[i] == 3, true, &mut rec)?;
                for k in (0..legs).rev() {
                    let (l, r) = rec[k];
                    rec.push((r, l));
                }
            }
        }
        for &(l, r) in &rec {
            cross(l, r, &mut out);
        }
    }
    Ok(out.into_iter().map(|(l, r)| (inp[l], inp[r])).collect())
}

/// The side of `p` at the band's crossing of cut `c` (item `x`): left of the band. For a crossing
/// (kind 0) the band piece crossing the cut nearest the item's band position; for a wrap of `p`
/// (kind 1) or `q` (kind 2) the wrap's side. `None` when no piece crosses.
fn p_left_of(s: &Stretch, c: &super::sheet::Cut, x: &super::radii::CutItem) -> Option<bool> {
    let band = &s.band;
    match (x.kind, x.corner) {
        (0, _) => {
            let e = c.q - c.p;
            let mut best: Option<(f64, bool)> = None;
            for j in 0..band.len().saturating_sub(1) {
                let d = band[j + 1] - band[j];
                let den = d.cross(e);
                if den == 0.0 {
                    continue;
                }
                let w0 = c.p - band[j];
                let (sp, tc) = (w0.cross(e) / den, w0.cross(d) / den);
                if (-1e-9..=1.0 + 1e-9).contains(&sp) {
                    let score = (tc - x.t_band).abs();
                    if best.is_none_or(|bb| score < bb.0) {
                        best = Some((score, d.cross(c.p - band[j]) > 0.0));
                    }
                }
            }
            best.map(|b| b.1)
        }
        (k, Some(cr)) => {
            let left = s.wraps.get(cr).copied().flatten().is_some_and(|w| w.1);
            Some(if k == 1 { left } else { !left })
        }
        _ => None,
    }
}

/// The band's crossing point of the item (its band position `t_band` along the cut).
fn band_cross(c: &super::sheet::Cut, x: &super::radii::CutItem) -> Vec2 {
    c.p + (c.q - c.p) * x.t_band.clamp(0.0, 1.0)
}

/// Round h: make the pushes of one stretch agree before the rough path is built (Dayan 1997,
/// PDF p. 32: spoke creation "checks the routability of a sketch"; PDF pp. 25-26: the ERBS keeps
/// the spacing iff the class is routable, so where the spokes contradict each other there is no
/// legal ERBS to find, only a predicted violation).
/// 1. Opposite pushes: a pushed point (its spoke crossed by the band: a `From` detour, or an
///    `Auto` point on the other side of the band than its label) whose spoke (root -> point)
///    crosses the spoke of a pushed point of the other label asks the path to pass beyond it
///    on one side while the other asks for the opposite side at the same place (the room the two
///    spokes claim overlaps: over-full across two cuts). Neither pushes (esp st 79: the path
///    zigzagged between the two fans, 1.8 x its band). The same holds for a pushed spoke that
///    crosses the spoke of a kept point of the other label (not pushed, on its label side): no
///    path keeps both (PDF p. 33, printed p. 22: a band that crosses a spoke goes round its end),
///    so the pushed one stops pushing and its violation is predicted (erbs-spikes M3).
///    Before that a `From` point already on its label side (beyond `ON`) pushes nothing: its
///    loop would add a whole turn to the class (erbs-spikes M2).
/// 2. A point that does not push and lies on the other side of the band than its label is no
///    obstacle: its label is not enforced (a squeezed or pad-exit feature's tip, rules 4 / 4b, or
///    1 above), and kept on that side it hooks the path round it wherever another point's loop
///    sweeps over it (qmtech st 108: 805 such tips among 748 pushed ones, the ERBS 21 x its band).
///
/// O(c log c) for c candidates (a grid of the pushed spokes).
fn settle_pushes(band: &[Vec2], cand: &mut Vec<(Vec2, bool, usize, f64, Detour, Vec2)>) -> (Vec<usize>, usize) {
    let pushed = |&(p, left, _, _, det, _): &(Vec2, bool, usize, f64, Detour, Vec2)| match det {
        Detour::From(x) => (p - x).len() > ON,
        Detour::Auto => {
            let (l, d) = band_side(band, p);
            d > ON && l != left
        }
        Detour::Never => false,
    };
    for c in cand.iter_mut() {
        if let Detour::From(_) = c.4 {
            let (l, d) = band_side(band, c.0);
            if d > ON && l == c.1 {
                c.4 = Detour::Never;
            }
        }
    }
    let push: Vec<bool> = cand.iter().map(pushed).collect();
    let mut settled = Vec::new();
    let n0 = cand.len();
    if push.iter().any(|&x| x) {
        // A grid of the pushed spokes; the kept obstacles' spokes (a point on its label side: rule
        // 2 keeps it) in the cells a pushed spoke passes; pairs of the other label, one of them
        // pushed, that cross.
        let cell = 0.1e6;
        // Each spoke goes into the cells it passes (a crossing lies in a cell both pass).
        let mut grid: HashMap<(i64, i64), (Vec<usize>, Vec<usize>)> = HashMap::new();
        for i in (0..cand.len()).filter(|&i| push[i]) {
            for c in seg_cells(cand[i].5, cand[i].0, cell) {
                let e = grid.entry(c).or_default();
                if cand[i].1 { e.0.push(i) } else { e.1.push(i) }
            }
        }
        for i in (0..cand.len()).filter(|&i| !push[i]) {
            let (p, left) = (cand[i].0, cand[i].1);
            let (l, d) = band_side(band, p);
            if d > ON && l != left {
                continue;
            }
            for c in seg_cells(cand[i].5, p, cell) {
                if let Some(e) = grid.get_mut(&c) {
                    if left { e.0.push(i) } else { e.1.push(i) }
                }
            }
        }
        let mut off: BTreeSet<usize> = BTreeSet::new();
        let mut cells: Vec<&(Vec<usize>, Vec<usize>)> = grid.values().filter(|e| !e.0.is_empty() && !e.1.is_empty()).collect();
        cells.sort();
        for (ls, rs) in cells {
            for &i in ls {
                for &j in rs {
                    if (push[i] || push[j]) && seg_cross(cand[i].5, cand[i].0, cand[j].5, cand[j].0) {
                        off.extend([i, j].into_iter().filter(|&k| push[k]));
                    }
                }
            }
        }
        for &i in &off {
            cand[i].4 = Detour::Never;
            settled.push(cand[i].2);
        }
    }
    cand.retain(|&(p, left, _, _, det, _)| {
        if det != Detour::Never {
            return true;
        }
        let (l, d) = band_side(band, p);
        d <= ON || l == left
    });
    (settled, n0 - cand.len())
}

/// The grid cells (side `cell`) the segment `a b` passes, a superset at cell corners (Amanatides &
/// Woo traversal; a step that leaves through a corner also adds both side cells, a segment along
/// a cell line both rows). O(cells passed).
fn seg_cells(a: Vec2, b: Vec2, cell: f64) -> Vec<(i64, i64)> {
    let key = |v: f64| (v / cell).floor() as i64;
    let on_line = |v: f64| (v / cell).floor() == v / cell;
    let d = b - a;
    let (sx, sy) = (if d.x > 0.0 { 1 } else { -1 }, if d.y > 0.0 { 1 } else { -1 });
    // A start on a cell line, going down that axis, starts in the cell below the line; an end on
    // one, coming up, ends in the cell below it.
    let (mut x, mut y) = (key(a.x) - (d.x < 0.0 && on_line(a.x)) as i64, key(a.y) - (d.y < 0.0 && on_line(a.y)) as i64);
    let (x1, y1) = (key(b.x) - (d.x > 0.0 && on_line(b.x)) as i64, key(b.y) - (d.y > 0.0 && on_line(b.y)) as i64);
    let mut out = vec![(x, y)];
    let next = |k: i64, s: i64, p: f64, dv: f64| -> f64 {
        if dv == 0.0 {
            f64::INFINITY
        } else {
            let edge = (if s > 0 { k + 1 } else { k }) as f64 * cell;
            ((edge - p) / dv).max(0.0)
        }
    };
    let (mut tx, mut ty) = (next(x, sx, a.x, d.x), next(y, sy, a.y, d.y));
    let (dtx, dty) = (if d.x == 0.0 { f64::INFINITY } else { cell / d.x.abs() }, if d.y == 0.0 { f64::INFINITY } else { cell / d.y.abs() });
    let n = (x1 - x).abs() + (y1 - y).abs();
    for _ in 0..n {
        if tx.is_finite() && ty.is_finite() && (tx - ty).abs() <= 1e-12 * tx.max(ty).max(1.0) {
            out.push((x + sx, y));
            out.push((x, y + sy));
            x += sx;
            y += sy;
            tx += dtx;
            ty += dty;
        } else if tx < ty {
            x += sx;
            tx += dtx;
        } else {
            y += sy;
            ty += dty;
        }
        out.push((x, y));
        if (x, y) == (x1, y1) {
            break;
        }
    }
    if out.last() != Some(&(x1, y1)) {
        out.push((x1, y1));
    }
    // A segment along a cell line lies in the cells on both sides of it.
    if d.y == 0.0 && on_line(a.y) {
        let below: Vec<_> = out.iter().map(|&(x, y)| (x, y - 1)).collect();
        out.extend(below);
    }
    if d.x == 0.0 && on_line(a.x) {
        let left: Vec<_> = out.iter().map(|&(x, y)| (x - 1, y)).collect();
        out.extend(left);
    }
    out
}

/// The segments `a b` and `c d` cross properly (each has the other's ends strictly on both sides).
/// O(1).
fn seg_cross(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let o = |p: Vec2, q: Vec2, r: Vec2| (q - p).cross(r - p);
    o(a, b, c) * o(a, b, d) < 0.0 && o(c, d, a) * o(c, d, b) < 0.0
}

/// The ERBS of stretch `si` (module documentation, steps 1-4). From `ctx`: its cut items
/// `(cut, item)`, the stack radius per (vertex, stretch, corner), the features at the ends of
/// over-full cuts it is on (skipped), the feature grid. O(n log n) in the obstacle points.
/// `walls` (draw-absorb A3): segments of other stretches' ERBS the band keeps their pitch from,
/// on the side where they lie (none in the first realise).
fn erbs_stretch(sh: &LayerSheet, ctx: &LayerCtx, s: &Stretch, si: usize, o: &LayerOrder, opts: &ErbsOpts, walls: &[Wall]) -> Result<Erbs, String> {
    // GE-7: the stretch's share of the layer's inputs ([`LayerCtx`]).
    let (fg, fclear, radius) = (&ctx.fg, ctx.fclear, &ctx.radius);
    let items: &[(usize, usize)] = ctx.per.get(&si).map_or(&[], |v| v);
    let no_skip = BTreeSet::new();
    let skip = ctx.squeezed.get(&si).unwrap_or(&no_skip);
    let band = &s.band;
    let (c0, c1) = (band[0], band[band.len() - 1]);
    let (dirs, grow) = norm_dirs(sh.norm, opts.arc_step_deg);
    let mut gates: Vec<Gate> = Vec::new();
    // Obstacle candidates before the corridor filter: (point, left, gate, width).
    // (point, left, gate, width, detour, the spoke root: cut end, wrapped vertex, feature vertex).
    let mut cand: Vec<(Vec2, bool, usize, f64, Detour, Vec2)> = Vec::new();

    // The stretch's own terminal pads (not a via end): a cut from such a pad that the band crosses
    // at the pad (at the cut's empty-spoke root; the band starts inside the pad) is no constraint
    // on the path, which ends in the pad anyway (three_diagonals: its tips on the pad's edge
    // pulled the path along the edge next to the neighbour pad).
    let tpads: Vec<&[Vec2]> = [c0, c1]
        .iter()
        .enumerate()
        .filter(|(end, _)| !s.via_ends[*end])
        .filter_map(|(_, &c)| sh.feats.iter().find(|ft| ft.poly.len() >= 3 && matches!(ft.bound, Bound::Pad { net: Some(m), .. } if m == s.net) && point_in_poly(c, &ft.poly)))
        .map(|ft| ft.poly.as_slice())
        .collect();
    let in_pad = |x: Vec2| tpads.iter().any(|poly| point_in_poly(x, poly) || poly_dist(x, poly) < 0.5 * s.w);

    // Features of other nets the wire's own ends lie in the clearance of (the end is within half
    // the width plus the feature's clearance of it): no room the band could keep there, the pad
    // exit's neck (a predicted violation). As the features of an over-full cut (`skip`) they are
    // no obstacle and their spokes push nothing (qmtech: a 0.63 mm wire leaving a 0.3 mm pad at
    // 0.5 mm pitch, the neighbours' long cuts' tips 0.505 mm out on both sides, the ERBS wound
    // round them, 4.6 x its band).
    let it = Item { net: s.net, w: s.w, s: s.s };
    // The placement margin on every feature clearance (the tips and arcs carry it from radii).
    let em = opts.margin.max(0.0);
    let mut exit: Vec<usize> = Vec::new();
    {
        let rmax = 0.5 * s.w + fclear.max(s.s);
        let (mut near, mut one) = (BTreeSet::new(), BTreeSet::new());
        for c in [c0, c1] {
            fg.query(c - Vec2 { x: rmax, y: rmax }, c + Vec2 { x: rmax, y: rmax }, &mut one);
            near.append(&mut one);
        }
        for &f in &near {
            let ft = &sh.feats[f];
            let cl = ft.bound.clearance(&it);
            if cl > 0.0 && ft.poly.len() >= 3 && [c0, c1].iter().any(|&c| point_in_poly(c, &ft.poly) || poly_dist(c, &ft.poly) < 0.5 * s.w + cl + em) {
                exit.push(f);
            }
        }
    }
    let exit_set: BTreeSet<usize> = exit.iter().copied().collect();
    let no_push = |f: usize| skip.contains(&f) || exit_set.contains(&f);
    // draw-loss-shorts B: the side of a planned via the band runs through (or wraps on its
    // inside), `None` for every other feature (see 1c): the side of its wrapped vertex, else of
    // its centre. The cut tips at such a via (1a) take that side as well, or the via's grown
    // points and its cut tips would ask for opposite sides and the path zigzag between them.
    let wrapped: BTreeMap<usize, bool> = s.wraps.iter().flatten().filter_map(|&(v, l)| sh.vfeat[v].map(|f| (f, l))).collect();
    let via_side_of = |f: usize| -> Option<bool> {
        let ft = &sh.feats[f];
        if !opts.via_band_side || !matches!(ft.kind, super::sheet::FeatKind::Via(_)) || ft.poly.is_empty() || no_push(f) {
            return None;
        }
        let through = band.windows(2).any(|w| seg_through(w[0], w[1], &ft.poly));
        if !through && !wrapped.get(&f).is_some_and(|&l| wraps_inside(band, &ft.poly, l)) {
            return None;
        }
        // The side of the centre. A band through the disc wraps its vertices with labels that
        // disagree (a chord between two vertices: the first wrap outside, on the via's side, the
        // next on the inside), so no single wrap label is the via's side; `wrapped` keeps one
        // label per feature, the last (esp IO8_SCL x USB_D+, r2: the inside label won and the
        // pair was pushed round the far side of the via, across IO8_SCL's pad exit). A centre on
        // the band (within DEEP) has no side: the band enters the disc between two vertices and
        // runs over its centre, and the wrap label of the vertex it passed is no side of the via
        // either (thick_dive_grouping, B2 over B3's via: the label sent B2 round the side where
        // B3's own track leaves the via, a forced 0.2 mm clearance item). Such a via stays
        // "through" (main's rule).
        let cen = ft.poly.iter().fold(Vec2::default(), |m, &p| m + p) * (1.0 / ft.poly.len() as f64);
        let (l, d) = band_side(band, cen);
        (d > DEEP).then_some(l)
    };

    // 1a. Cut items, grouped per cut in their order from p: the sides alternate along the cut.
    // TW2 addendum A: every crossing's band position, cut, tips and side, for the passed corners
    // below: (band position, cut, a, b, a_left, its band crossing, tip width).
    let mut crossings: Vec<(f64, usize, Vec2, Vec2, bool, Vec2, f64)> = Vec::new();
    let mut per_cut: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &(ci, ii) in items {
        per_cut.entry(ci).or_default().push(ii);
    }
    for (&ci, iis) in per_cut.iter_mut() {
        iis.sort_unstable();
        let cu = &o.cuts[ci];
        let c = &sh.cuts[cu.cut];
        let first = iis.iter().find_map(|&ii| p_left_of(s, c, &cu.items[ii]));
        let Some(region0) = first else { continue };
        for (k, &ii) in iis.iter().enumerate() {
            let x = &cu.items[ii];
            let lo = x.tip_p.min(c.cap - x.tip_q);
            let hi = (c.cap - x.tip_q).max(lo);
            let (a, b) = (tip_point(c, lo), tip_point(c, hi));
            let open = (a - c.p).len() < 1.0 || (c.q - b).len() < 1.0;
            if open && x.kind == 0 && !tpads.is_empty() {
                let root = if (a - c.p).len() < 1.0 { c.p } else { c.q };
                if in_pad(root) && in_pad(band_cross(c, x)) {
                    continue;
                }
            }
            // The side of p at this crossing; where no band piece crosses, the sides alternate
            // along the cut from the first crossing (each crossing of a simple band changes side).
            let a_left = p_left_of(s, c, x).unwrap_or(region0 ^ (k % 2 == 1));
            // B: a cut from a sided via takes the via's side at its via end only (its other end
            // keeps its own: a feature on the via's side is no longer crossed). No cut joins two
            // vertices of one feature (`LayerSheet` builds none), so none lies inside the via.
            let (sp, sq) = (via_side_of(c.fp), via_side_of(c.fq));
            let (la, lb) = (sp.unwrap_or(a_left), sq.unwrap_or(!a_left));
            let gi = gates.len();
            gates.push(Gate { a, b, w: x.w_tip, src: GateSrc::Cut(ci), p: c.p, q: c.q, p_left: la });
            // The band crosses the spoke `p a` (its crossing before `a` along the cut) or `b q`
            // (after `b`): the rough path goes round that tip from the crossing.
            // A tip at a feature of an over-full cut this stretch is on (`skip`: the cut's squeeze
            // is its predicted violation) asks for room the over-full cut does not have: the
            // band keeps its side of it, no detour (qmtech: a 0.63 mm wire between two pads 0.7
            // mm apart, the tips of their long cuts 0.505 mm from each pad on both sides, the
            // ERBS wound round them, 4.6 x its band).
            let xb = band_cross(c, x);
            let at = x.t_band.clamp(0.0, 1.0) * c.cap;
            let da = if at < lo - ON && !no_push(c.fp) { Detour::From(xb) } else { Detour::Never };
            let db = if at > hi + ON && !no_push(c.fq) { Detour::From(xb) } else { Detour::Never };
            // B: no passed corner at a sided via's cut (the via's grown points hold its arc). Its
            // tips keep the spoke detour of any cut (r6, lead 2026-11-28: the r2 `Detour::Auto` at
            // the via end gave no fixture difference and cost the boards, det qm 97 -> 114 DRC).
            if x.kind == 0 && sp.is_none() && sq.is_none() {
                crossings.push((band_pos(band, xb), cu.cut, a, b, a_left, xb, x.w_tip));
            }
            // A tip at its cut's end on one of the stretch's own terminal pads holds no room (no
            // item before it, no clearance to its own copper): the wire may pass over that pad.
            if !((a - c.p).len() < 1.0 && in_pad(c.p)) {
                cand.push((a, la, gi, x.w_tip, da, c.p));
            }
            if !((c.q - b).len() < 1.0 && in_pad(c.q)) {
                cand.push((b, lb, gi, x.w_tip, db, c.q));
            }
        }
    }

    // 1a2. TW2 addendum A, passed corners: two crossings in a row along the band whose cuts end
    // at one sheet vertex `v` on the same side of the band (the band passes `v` without wrapping
    // it). The stretch's arc round `v` at the smaller of its two tip radii there, inside the sector
    // between the cuts (`corner_points`), on `v`'s side; a point the band passes on the wrong side
    // is gone round from the nearest band point (`Detour::Auto`). Not at a vertex the stretch
    // wraps (1b holds that arc), at its own terminal pad or via end, or at a feature that pushes
    // nothing here (over-full cut, pad exit: `no_push`).
    crossings.sort_by(|x, y| x.0.total_cmp(&y.0));
    let wrapped_v: BTreeSet<usize> = s.wraps.iter().flatten().map(|&(v, _)| v).collect();
    for pair in crossings.windows(2) {
        let (x, y) = (&pair[0], &pair[1]);
        let (ca, cb) = (&sh.cuts[x.1], &sh.cuts[y.1]);
        // The vertex ends of a cut: (vertex, its position, its feature, tip on its side, its label).
        let ends = |c: &super::sheet::Cut, a: Vec2, b: Vec2, a_left: bool| -> [Option<CutEnd>; 2] { [Some((c.vp, c.p, c.fp, a, a_left)), c.vq.map(|vq| (vq, c.q, c.fq, b, !a_left))] };
        for ea in ends(ca, x.2, x.3, x.4).into_iter().flatten() {
            for eb in ends(cb, y.2, y.3, y.4).into_iter().flatten() {
                let (v, at, f, ta, la) = ea;
                let (vb, _, _, tb, lb) = eb;
                if v != vb || la != lb || wrapped_v.contains(&v) || no_push(f) || in_pad(at) || (at - c0).len() < 1.0 || (at - c1).len() < 1.0 {
                    continue;
                }
                let (ra, rb) = (sh.norm.len(ta - at), sh.norm.len(tb - at));
                let rho = ra.min(rb);
                if rho < 1.0 {
                    continue;
                }
                let mid = (x.5 + y.5) * 0.5;
                let w = x.6.min(y.6);
                for a in corner_points(at, ta - at, tb - at, mid - at, rho, sh.norm, opts.arc_step_deg) {
                    let gi = gates.len();
                    gates.push(Gate { a, b: a, w, src: GateSrc::Arc(v), p: at, q: at, p_left: la });
                    cand.push((a, la, gi, w, Detour::Auto, at));
                }
            }
        }
    }

    // 1b. The arcs of the wraps at their stack radii, inside each wrap's wedge.
    let pidx = s.pass_index();
    for k in 1..band.len().saturating_sub(1) {
        let Some((v, left)) = s.wraps[k] else { continue };
        let Some(&rho) = radius.get(&(v, si, k)) else { continue };
        let at = sh.pos[v];
        let w = s.width_at_idx(&pidx, band[k]);
        let poly = sh.vfeat[v].map(|f| &sh.feats[f].poly).filter(|p| p.len() >= 3);
        // A feature the band runs through, or whose vertex it wraps from the inside (its body in
        // the wrap's wedge, `wraps_inside`), has no side (1c leaves it out, a predicted
        // violation): its vertex holds no arc either. The rays of the wedge run over its body, so
        // the arc would put the path round the body's far side (esp L0 st 6: samples at 1.09 mm
        // round a 0.31 mm pad, the ERBS 3.7 x its band) or into it at the stack radius.
        if poly.is_some_and(|p| band.windows(2).any(|w| seg_through(w[0], w[1], p)) || wraps_inside(band, p, left)) {
            continue;
        }
        for &u in &dirs {
            if wedge_share(band[k] - band[k - 1], band[k + 1] - band[k], left, u).is_none() {
                continue;
            }
            // Past the arc, and past the feature's own rho-offset along the ray (a ray over a
            // side of the feature leaves the offset later than the corner's circle: Popov p. 119).
            let t = poly.map_or(0.0, |p| exit_offset(at, u, rho, p));
            let a = at + u * (rho * grow).max(t);
            let gi = gates.len();
            gates.push(Gate { a, b: a, w, src: GateSrc::Arc(v), p: at, q: at, p_left: left });
            cand.push((a, left, gi, w, Detour::From(band[k]), at));
        }
    }

    // The corridor: as far as any obstacle on the wrong side of the band pushes the path, plus
    // twice the widest grown feature and 0.5 mm.
    let rmax = 0.5 * s.w + fclear.max(s.s);
    let push = cand.iter().map(|&(p, left, _, _, det, _)| {
        let (l, d) = band_side(band, p);
        match det {
            Detour::From(_) => d,
            Detour::Auto if l != left => d,
            _ => 0.0,
        }
    });
    let push = push.fold(0.0, f64::max).min(5.0e6);
    let reach = push + 2.0 * rmax + 0.5e6;

    // 1c. Features of other nets near the band, grown by the half width and their clearance.
    let (lo, hi) = band.iter().fold((Vec2 { x: f64::INFINITY, y: f64::INFINITY }, Vec2 { x: f64::NEG_INFINITY, y: f64::NEG_INFINITY }), |(lo, hi), p| (Vec2 { x: lo.x.min(p.x), y: lo.y.min(p.y) }, Vec2 { x: hi.x.max(p.x), y: hi.y.max(p.y) }));
    let mut near = BTreeSet::new();
    fg.query(lo - Vec2 { x: reach, y: reach }, hi + Vec2 { x: reach, y: reach }, &mut near);
    let mut through = Vec::new();
    for &f in &near {
        let ft = &sh.feats[f];
        let cl = ft.bound.clearance(&it);
        if cl <= 0.0 || no_push(f) || ft.poly.is_empty() {
            continue;
        }
        let d = band.windows(2).map(|w| seg_poly_dist(w[0], w[1], &ft.poly)).fold(f64::INFINITY, f64::min);
        if d > reach {
            continue;
        }
        // draw-loss-shorts B: a planned via keeps the plan's side of the band even where the band
        // runs through its disc (Dayan 1997 PDF p. 29: vias are band end points, every wire has a
        // side of every via; pp. 60-61: a via never changes a wire's side). The side: the band's
        // wrap of one of its vertices, else the side of its centre (the band is the plan's
        // homotopy). Every grown point carries that side and the rough path goes round the ones
        // on the wrong side (`Detour::Auto`), so the band is pushed round the disc (`via_side_of`
        // above; its cut tips carry the same side).
        let via_sided = opts.via_band_side && matches!(ft.kind, super::sheet::FeatKind::Via(_));
        let mut sided: Option<bool> = None;
        // The band runs through the feature (a violation the plan accepted, costly not failed):
        // it has no side, so it is no obstacle; points of both sides would wind the class
        // round each one (Dayan PDF p. 26: the ERBS keeps the spacing of a feasible sketch only).
        if band.windows(2).any(|w| seg_through(w[0], w[1], &ft.poly)) {
            if !via_sided {
                through.push(f);
                continue;
            }
            sided = via_side_of(f);
            if sided.is_none() {
                // Its centre on the band: no side (`via_side_of`), through as on main.
                through.push(f);
                continue;
            }
        }
        let left = match (sided, wrapped.get(&f)) {
            (Some(l), _) => l,
            // The band wraps a vertex of the feature with the feature's body on the other side
            // (it passes the vertex on the inside): through it as well (a via: sided, B).
            (None, Some(&l)) if wraps_inside(band, &ft.poly, l) => {
                if !via_sided {
                    through.push(f);
                    continue;
                }
                sided = Some(l);
                l
            }
            (None, Some(&l)) => l,
            (None, None) => {
                let nv = ft.poly.iter().copied().min_by(|a, b| band_dist(band, *a).total_cmp(&band_dist(band, *b))).unwrap_or(ft.poly[0]);
                let (l, dn) = band_side(band, nv);
                if dn > 1.0 {
                    l
                } else {
                    let cen = ft.poly.iter().fold(Vec2::default(), |m, &p| m + p) * (1.0 / ft.poly.len() as f64);
                    band_side(band, cen).0
                }
            }
        };
        let r = 0.5 * s.w + cl + em;
        for x in grown(&ft.poly, r, &dirs, grow) {
            let root = ft.poly.iter().copied().min_by(|a, b| (*a - x).len2().total_cmp(&(*b - x).len2())).unwrap_or(x);
            let gi = gates.len();
            gates.push(Gate { a: x, b: x, w: s.w, src: GateSrc::Feature(f), p: root, q: root, p_left: left });
            // A grown point lies on the other side of the band than its feature only where the
            // band runs between the two (it dips into the feature's clearance): then the rough
            // path goes round it. Elsewhere its side is the band's own (a point past an end of
            // the band, or off a short band's corner, sided by the extended pieces; qmtech: big
            // pads 1-1.4 mm off a 0.5 mm band at a terminal, the ERBS 16 x its band).
            let dips = sided.is_some() || spoke_crossed(band, x, root);
            cand.push((x, left, gi, s.w, if dips { Detour::Auto } else { Detour::Never }, root));
        }
    }

    // 1d. draw-absorb A3: the gap partners' ERBS segments, grown by the pitch of the two, on the
    // partner's side (Dayan 1997 PDF p. 32: spoke creation pushes the bands apart; Su & Dai 1997
    // PDF p. 2: the neighbour flexes, the topology stays). The side is the partner's against the
    // band's present ERBS (zero-width plan bands of a bundle lie on top of each other, so the
    // partner's ERBS often crosses this band's plan band; [`band_passes`] sides it).
    for wl in walls {
        let left = wl.left;
        for x in grown(&[wl.a, wl.b], wl.r, &dirs, grow) {
            let root = if (x - wl.a).len2() <= (x - wl.b).len2() { wl.a } else { wl.b };
            let gi = gates.len();
            gates.push(Gate { a: x, b: x, w: s.w, src: GateSrc::Band(wl.stretch), p: root, q: root, p_left: left });
            let dips = spoke_crossed(band, x, root);
            cand.push((x, left, gi, s.w, if dips { Detour::Auto } else { Detour::Never }, root));
        }
    }

    // The points: tips and arcs first (a coincident feature point is the same obstacle), the
    // corridor only, then the frame.
    let mut pp = Points::new(c0, c1, s.w);
    let (settled, unenforced) = settle_pushes(band, &mut cand);
    let mut settled: Vec<GateSrc> = settled.into_iter().map(|g| gates[g].src).collect();
    settled.sort_by_key(|g| match *g {
        GateSrc::Cut(c) => (0, c),
        GateSrc::Arc(v) => (1, v),
        GateSrc::Feature(f) => (2, f),
        GateSrc::Band(b) => (3, b),
    });
    settled.dedup();
    for &(p, left, gi, w, det, _) in &cand {
        if band_dist(band, p) <= reach {
            pp.add_at(p, if left { 2 } else { 3 }, Some(gi), w, det);
        }
    }
    let n_obs = pp.pts.len() - 2;
    pp.frame(band);

    // 2. The rough path and its sleeve, 3. the funnel.
    let rough = rough_path(band, &pp);
    let dbg = sleeve_dbg();
    let mm = |p: Vec2| (p.x / 1e6, p.y / 1e6);
    if dbg {
        eprintln!("ERBS sleeve st {si}: band {:?}", band.iter().map(|&p| mm(p)).collect::<Vec<_>>());
        eprintln!("  points {:?}", pp.pts.iter().zip(&pp.lab).map(|(&p, &l)| (mm(p), l)).collect::<Vec<_>>());
        // Per point: source (C cut, A arc vertex, F feature, - none) and detour (N never, A auto, F from).
        let src = |i: usize| -> String {
            let g = pp.gate[i].map(|g| match gates[g].src {
                GateSrc::Cut(c) => format!("C{c}"),
                GateSrc::Arc(v) => format!("A{v}"),
                GateSrc::Feature(f) => format!("F{f}"),
                GateSrc::Band(b) => format!("B{b}"),
            });
            let d = match pp.det[i] {
                Detour::Never => "N",
                Detour::Auto => "A",
                Detour::From(_) => "F",
            };
            format!("{}{}", g.unwrap_or_else(|| "-".into()), d)
        };
        eprintln!("  srcs {:?}", (0..pp.pts.len()).map(src).collect::<Vec<_>>());
        eprintln!("  rough {:?}", rough_points(c0, &rough, &pp).iter().map(|&p| mm(p)).collect::<Vec<_>>());
    }
    let portals = sleeve(&pp, &rough)?;
    if dbg {
        eprintln!("  portals {:?}", portals.iter().map(|&(l, r)| (mm(pp.pts[l]), mm(pp.pts[r]))).collect::<Vec<_>>());
    }
    let mut ports: Vec<(Vec2, Vec2)> = Vec::with_capacity(portals.len() + 2);
    ports.push((c0, c0));
    ports.extend(portals.iter().map(|&(l, r)| (pp.pts[l], pp.pts[r])));
    ports.push((c1, c1));
    let corners = pull(&ports);
    let mut pts = Vec::with_capacity(corners.len());
    let mut w = Vec::with_capacity(corners.len());
    let mut at = Vec::with_capacity(corners.len());
    for (k, &(p, _)) in corners.iter().enumerate() {
        let i = if k == 0 || k + 1 == corners.len() { None } else { pp.seen.get(&key(p)).copied() };
        pts.push(p);
        w.push(i.map_or(s.w, |i| pp.w[i]));
        at.push(i.and_then(|i| pp.gate[i]));
    }
    let path = simplify(&pts, 0.5);
    if dbg {
        eprintln!("  path {:?}", path.iter().map(|&p| (p.x / 1e6, p.y / 1e6)).collect::<Vec<_>>());
    }
    Ok(Erbs { stretch: si, len: poly_len(&path), band_len: poly_len(band), pts, w, at, path, gate_list: gates, points: n_obs, portals: portals.len(), conflicts: pp.conflicts, through, exit, settled, unenforced, converged: true })
}

/// The ERBS of every stretch of `mine` on this layer (module documentation). Each stretch is
/// independent of the others (its obstacles come from the plan's tips, radii and the sheet, never
/// from another ERBS), so the result does not depend on the order of `mine`.
#[cfg(test)]
pub fn erbs_layer(sh: &LayerSheet, sts: &[Stretch], mine: &[usize], o: &LayerOrder, opts: &ErbsOpts) -> Vec<Erbs> {
    erbs_layer_with(sh, sts, mine, o, opts).es
}

/// The per-layer inputs of [`erbs_stretch`]: cut items per stretch, stack radii, squeezed
/// features per stretch, the feature grid and its widest clearance. O(cut items + stacks + features).
struct LayerCtx {
    per: BTreeMap<usize, Vec<(usize, usize)>>,
    radius: BTreeMap<(usize, usize, usize), f64>,
    squeezed: BTreeMap<usize, BTreeSet<usize>>,
    fg: Grid,
    fclear: f64,
}

fn layer_ctx(sh: &LayerSheet, o: &LayerOrder) -> LayerCtx {
    let mut per: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
    for (ci, cu) in o.cuts.iter().enumerate() {
        for (ii, x) in cu.items.iter().enumerate() {
            per.entry(x.stretch).or_default().push((ci, ii));
        }
    }
    let mut radius: BTreeMap<(usize, usize, usize), f64> = BTreeMap::new();
    for st in &o.stacks {
        for (i, (&s, &k)) in st.order.iter().zip(&st.corner).enumerate() {
            if let Some(&r) = st.radius.get(i) {
                radius.insert((st.v, s, k), r);
            }
        }
    }
    let mut squeezed: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for cu in o.cuts.iter().filter(|cu| cu.squeeze > 0.0) {
        let c = &sh.cuts[cu.cut];
        for x in &cu.items {
            squeezed.entry(x.stretch).or_default().extend([c.fp, c.fq]);
        }
    }
    let (fg, fclear) = feat_grid(&sh.feats, 0.5e6);
    LayerCtx { per, radius, squeezed, fg, fclear }
}

/// [`erbs_layer`] with the stretches whose sleeve failed and the count the time limit cut.
pub fn erbs_layer_with(sh: &LayerSheet, sts: &[Stretch], mine: &[usize], o: &LayerOrder, opts: &ErbsOpts) -> LayerErbs {
    let ctx = layer_ctx(sh, o);
    let mut own: Vec<usize> = mine.to_vec();
    own.sort_unstable();
    own.dedup();
    let time = crate::dbg::on("TOPO_ERBS_TIME");
    let ids: Vec<usize> = own.into_iter().filter(|&si| sts[si].band.len() >= 2).collect();
    // par-draw phase A: every stretch is a pure unit (its obstacles come from the plan, never from
    // another ERBS) and may run on its own lane ([`super::par::map`]); the fold below takes the
    // results in stretch order. A stretch that starts after the limit is cut (`None`); from the
    // first cut one in stretch order on, every later stretch counts as cut too, as when they ran
    // one after the other (the limit only moves forward).
    type Unit = Result<(Result<Erbs, String>, f64), ErbsStop>;
    let res: Vec<Unit> = super::par::map(&ids, |k, &si| {
        if let Some(why) = opts.expired() {
            return Err(why);
        }
        let t = std::time::Instant::now();
        let r = if opts.fail_first && k == 0 {
            Err("injected sleeve failure (test hook)".to_string())
        } else {
            erbs_stretch(sh, &ctx, &sts[si], si, o, opts, &[])
        };
        Ok((r, t.elapsed().as_secs_f64()))
    });
    let mut out = LayerErbs::default();
    let (kept, cut, stopped) = cut_prefix(res);
    out.timed_out += cut;
    out.stopped = stopped;
    for (k, (r, secs)) in kept {
        let si = ids[k];
        let s = &sts[si];
        // Debug: `TOPO_ERBS_SLEEVE=bad` prints the sleeve of a failed stretch or one longer
        // than 1.3 x its band (run again with the print on).
        if crate::dbg::val("TOPO_ERBS_SLEEVE").is_some_and(|v| v == "bad") && r.as_ref().map_or(true, |e| e.len > 1.3 * e.band_len) {
            eprintln!("ERBS bad st {si} wire {} net {} layer {}: {}", s.wire, s.net, sh.l, r.as_ref().map_or_else(|m| m.clone(), |e| format!("len {:.3} mm band {:.3} mm", e.len / 1e6, e.band_len / 1e6)));
            SLEEVE_AGAIN.with(|c| c.set(true));
            let _ = erbs_stretch(sh, &ctx, s, si, o, opts, &[]);
            SLEEVE_AGAIN.with(|c| c.set(false));
        }
        if time {
            match &r {
                Ok(e) => eprintln!("ERBS time st {si} wire {} points {} portals {} conflicts {} len/band {:.4} {:.2} ms", s.wire, e.points, e.portals, e.conflicts, e.len / e.band_len.max(1.0), secs * 1e3),
                Err(m) => eprintln!("ERBS time st {si} wire {} FAILED {m} {:.2} ms", s.wire, secs * 1e3),
            }
        }
        match r {
            Ok(e) => out.es.push(e),
            Err(m) => out.failed.push((si, m)),
        }
    }
    out
}

/// draw-absorb A3 (`[drawing] band_passes`): counts of the iterated band realise of a layer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PassStats {
    /// Model gaps between two stretches (`erbs_gap` violations, [`check_layer`]) before the first
    /// pass and after the last.
    pub gaps_before: usize,
    pub gaps_after: usize,
    /// Passes run; yielding stretches realised again; of those, the ones kept (cheaper).
    pub passes: usize,
    pub tried: usize,
    pub moved: usize,
}

impl PassStats {
    pub fn add(&mut self, o: &PassStats) {
        self.gaps_before += o.gaps_before;
        self.gaps_after += o.gaps_after;
        self.passes = self.passes.max(o.passes);
        self.tried += o.tried;
        self.moved += o.moved;
    }
}

/// Weight of a violation's depth against length in the price of a stretch in [`band_passes`]:
/// 1 nm of clearance overlap costs as much as 10 nm of length (a push round a 50 um gap may make
/// the band up to 0.5 mm longer before it costs more than the gap). Graded, no cutoff.
pub const PASS_VIOL_W: f64 = 10.0;

/// draw-absorb A3 (`[drawing] band_passes`, docs/dev/design/draw-absorb.md): the iterated band
/// realise of one layer, before any copper. Per pass, every model gap between two stretches (a
/// non-predicted [`check_layer`] violation: no over-full cut carries both) names its yielding
/// stretch (the later by `rank`, the route order; ties by stretch id); that stretch is realised
/// again ([`erbs_stretch`], same sleeve inputs) with its partners' ERBS segments near it as sided
/// obstacles grown by the pitch of the two ([`Wall`]): spoke creation pushes the bands apart
/// (Dayan 1997 PDF p. 32; Su & Dai 1997 PDF p. 2: the neighbour flexes, the topology stays;
/// passes until nothing changes, Su & Dai PDF p. 4). A new ERBS is kept when its price (length +
/// [`PASS_VIOL_W`] x the depth of every violation it takes part in) drops; the others are put
/// back, to a fixpoint; a pair whose yielding band was put back lets its partner yield in the
/// next pass. Up to `opts.band_passes` passes, fewer when no gap is left or no pair has a try left. Order-free within a pass (every yielding stretch sees the partners of the pass before;
/// the realises run on lanes). O(passes x (yielding stretches x [`erbs_stretch`] + reverts x
/// [`check_layer`])).
pub fn band_passes(sh: &LayerSheet, sts: &[Stretch], o: &LayerOrder, opts: &ErbsOpts, le: &mut LayerErbs, vs: &mut Vec<Violation>, rank: &dyn Fn(usize) -> usize) -> PassStats {
    let gap_pairs = |vs: &[Violation]| -> Vec<(usize, usize)> {
        vs.iter()
            .filter(|v| !v.predicted)
            .filter_map(|v| match v.other {
                Party::Stretch(b) => Some((v.stretch, b)),
                _ => None,
            })
            .collect()
    };
    let mut st = PassStats { gaps_before: gap_pairs(vs).len(), ..PassStats::default() };
    if opts.band_passes > 0 && st.gaps_before > 0 {
        let ctx = layer_ctx(sh, o);
        let price = |es: &[Erbs], at: &BTreeMap<usize, usize>, vs: &[Violation], si: usize| -> f64 {
            let len = at.get(&si).map_or(0.0, |&i| es[i].len);
            let v: f64 = vs.iter().filter(|v| v.stretch == si || v.other == Party::Stretch(si)).map(|v| v.amount).sum();
            len + PASS_VIOL_W * v
        };
        let dist = |a: &[Vec2], b0: Vec2, b1: Vec2| a.windows(2).map(|w| seg_seg_dist(w[0], w[1], b0, b1)).fold(f64::INFINITY, f64::min);
        // (yielding, partner) tries that were not kept: the next pass lets the partner yield
        // (design note §4 A1: the band that yields by key first, then the other).
        let mut failed: BTreeSet<(usize, usize)> = BTreeSet::new();
        for _ in 0..opts.band_passes {
            if opts.expired().is_some() {
                break;
            }
            let pairs = gap_pairs(vs);
            if pairs.is_empty() {
                break;
            }
            st.passes += 1;
            let at: BTreeMap<usize, usize> = le.es.iter().enumerate().map(|(i, e)| (e.stretch, i)).collect();
            let mut yields: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
            for (a, b) in pairs {
                let (y, p) = if (rank(a), a) > (rank(b), b) { (a, b) } else { (b, a) };
                let (y, p) = if failed.contains(&(y, p)) { (p, y) } else { (y, p) };
                if !failed.contains(&(y, p)) {
                    yields.entry(y).or_default().insert(p);
                }
            }
            let jobs: Vec<(usize, Vec<Wall>)> = yields
                .iter()
                .filter_map(|(&y, ps)| {
                    let ey = &le.es[*at.get(&y)?];
                    let sy = &sts[y];
                    let mut walls: Vec<Wall> = Vec::new();
                    for &p in ps {
                        let Some(&ip) = at.get(&p) else { continue };
                        let sp = &sts[p];
                        let r = 0.5 * (sy.w + sp.w) + sy.s.max(sp.s) + opts.margin.max(0.0);
                        for w in le.es[ip].path.windows(2) {
                            // Near the band, not across it (a crossing has no side), sided by
                            // its point nearest the band.
                            if dist(&ey.path, w[0], w[1]) >= 2.0 * r || ey.path.windows(2).any(|q| seg_cross(q[0], q[1], w[0], w[1])) {
                                continue;
                            }
                            let m = (w[0] + w[1]) * 0.5;
                            let near = [w[0], m, w[1]].into_iter().min_by(|x, y| band_dist(&ey.path, *x).total_cmp(&band_dist(&ey.path, *y))).unwrap_or(m);
                            let (left, dn) = band_side(&ey.path, near);
                            if dn > 1.0 {
                                walls.push(Wall { a: w[0], b: w[1], r, stretch: p, left });
                            }
                        }
                    }
                    (!walls.is_empty()).then_some((y, walls))
                })
                .collect();
            if jobs.is_empty() {
                break;
            }
            let res: Vec<Option<Erbs>> = super::par::map(&jobs, |_, (y, walls)| erbs_stretch(sh, &ctx, &sts[*y], *y, o, opts, walls).ok());
            // The topology stays (design note §4 rules): the walls only add obstacles, so the
            // shortest path of the band's class can only get longer; a shorter one, or one that
            // runs through a feature the first did not, left the class and is not taken.
            let mut cand: Vec<(usize, Erbs)> = jobs
                .iter()
                .zip(res)
                .filter_map(|((y, _), r)| r.map(|e| (*y, e)))
                .filter(|(y, e)| {
                    let old = &le.es[at[y]];
                    e.len >= old.len - 1.0 && e.through.iter().all(|f| old.through.contains(f))
                })
                .collect();
            st.tried += cand.len();
            let (old_es, old_vs) = (le.es.clone(), vs.clone());
            loop {
                let mut es = old_es.clone();
                for (y, e) in &cand {
                    es[at[y]] = e.clone();
                }
                let nvs = check_layer(sh, sts, o, &es);
                if crate::dbg::on("TOPO_A3DBG") {
                    for (y, e) in &cand {
                        let vio = |vs: &[Violation]| vs.iter().filter(|v| v.stretch == *y || v.other == Party::Stretch(*y)).map(|v| format!("{:?}{}{:.3}", v.other, if v.predicted { "p" } else { "g" }, v.amount / 1e6)).collect::<Vec<_>>();
                        eprintln!("A3 L{} st {y} wire {} price {:.4} -> {:.4} mm len {:.4} -> {:.4} viol {:?} -> {:?} path {:?}", sh.l, sts[*y].wire, price(&old_es, &at, &old_vs, *y) / 1e6, price(&es, &at, &nvs, *y) / 1e6, old_es[at[y]].len / 1e6, e.len / 1e6, vio(&old_vs), vio(&nvs), e.path.iter().map(|p| ((p.x / 1e3).round() / 1e3, (p.y / 1e3).round() / 1e3)).collect::<Vec<_>>());
                    }
                }
                let worse: BTreeSet<usize> = cand.iter().map(|(y, _)| *y).filter(|&y| price(&es, &at, &nvs, y) >= price(&old_es, &at, &old_vs, y) - 1.0).collect();
                if worse.is_empty() {
                    le.es = es;
                    *vs = nvs;
                    break;
                }
                cand.retain(|(y, _)| !worse.contains(y));
            }
            st.moved += cand.len();
            if crate::dbg::on("TOPO_A3DBG") {
                for (y, e) in &cand {
                    eprintln!("A3 KEPT L{} st {y} wire {} len {:.4} -> {:.4} path {:?}", sh.l, sts[*y].wire, old_es[at[y]].len / 1e6, e.len / 1e6, e.path.iter().map(|p| ((p.x / 1e3).round() / 1e3, (p.y / 1e3).round() / 1e3)).collect::<Vec<_>>());
                }
            }
            let kept: BTreeSet<usize> = cand.iter().map(|(y, _)| *y).collect();
            for (y, ps) in &yields {
                if !kept.contains(y) {
                    failed.extend(ps.iter().map(|&p| (*y, p)));
                }
            }
        }
    }
    st.gaps_after = gap_pairs(vs).len();
    st
}

/// The prefix rule of the ERBS fold (par-draw phase A): the units' results in unit order; from
/// the first cut unit (`Err`) on, every later unit counts as cut too, also one that a lane
/// finished (the limit only moves forward: one after the other, they would not have started).
/// The kept results with their unit index, the cut count and the first stop. O(n).
fn cut_prefix<T, E>(res: Vec<Result<T, E>>) -> (Vec<(usize, T)>, usize, Option<E>) {
    let (mut kept, mut cut, mut stopped) = (Vec::new(), 0usize, None);
    for (k, x) in res.into_iter().enumerate() {
        match x {
            Ok(v) if stopped.is_none() => kept.push((k, v)),
            other => {
                cut += 1;
                if let Err(why) = other {
                    stopped.get_or_insert(why);
                }
            }
        }
    }
    (kept, cut, stopped)
}

/// `pts` without repeated points and without points within `tol` of the line of their
/// neighbours.
fn simplify(pts: &[Vec2], tol: f64) -> Vec<Vec2> {
    let mut out: Vec<Vec2> = Vec::with_capacity(pts.len());
    for &p in pts {
        if out.last().is_some_and(|&q| (q - p).len() <= tol) {
            continue;
        }
        while out.len() >= 2 {
            let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
            let d = p - a;
            let off = if d.len() > 0.0 { d.cross(b - a).abs() / d.len() } else { (b - a).len() };
            let inside = (b - a).dot(b - p) <= 0.0;
            if off <= tol && inside {
                out.pop();
            } else {
                break;
            }
        }
        out.push(p);
    }
    out
}

pub(super) fn poly_len(p: &[Vec2]) -> f64 {
    p.windows(2).map(|w| (w[1] - w[0]).len()).sum()
}

/// Distance along the ray `at + t u` (`at` on the convex polygon's boundary, `u` outward) where
/// the distance to `poly` reaches `rho` (bisection, 1 nm). O(sides x 40).
fn exit_offset(at: Vec2, u: Vec2, rho: f64, poly: &[Vec2]) -> f64 {
    let (mut lo, mut hi) = (0.0, rho);
    let mut n = 0;
    while poly_dist(at + u * hi, poly) < rho && n < 40 {
        lo = hi;
        hi *= 2.0;
        n += 1;
    }
    for _ in 0..40 {
        if hi - lo <= 1.0 {
            break;
        }
        let m = 0.5 * (lo + hi);
        if poly_dist(at + u * m, poly) < rho {
            lo = m;
        } else {
            hi = m;
        }
    }
    hi
}

/// A uniform grid of feature boxes and the largest feature clearance (for the bare test).
fn feat_grid(feats: &[Feature], cell: f64) -> (Grid, f64) {
    let mut g = Grid { cell, cells: BTreeMap::new() };
    let mut fclear: f64 = 0.0;
    for (f, ft) in feats.iter().enumerate() {
        if ft.poly.is_empty() {
            continue;
        }
        let lo = ft.poly.iter().fold(Vec2 { x: f64::INFINITY, y: f64::INFINITY }, |m, p| Vec2 { x: m.x.min(p.x), y: m.y.min(p.y) });
        let hi = ft.poly.iter().fold(Vec2 { x: f64::NEG_INFINITY, y: f64::NEG_INFINITY }, |m, p| Vec2 { x: m.x.max(p.x), y: m.y.max(p.y) });
        g.insert(lo, hi, f);
        fclear = fclear.max(match ft.bound {
            Bound::Pad { clear, .. } | Bound::Hole { clear } | Bound::Edge { clear } => clear,
            Bound::Open => 0.0,
        });
    }
    (g, fclear)
}

/// A uniform grid of boxes (cell `cell` nm).
struct Grid {
    cell: f64,
    cells: BTreeMap<(i64, i64), Vec<usize>>,
}

impl Grid {
    fn key(&self, p: Vec2) -> (i64, i64) {
        ((p.x / self.cell).floor() as i64, (p.y / self.cell).floor() as i64)
    }

    fn insert(&mut self, lo: Vec2, hi: Vec2, id: usize) {
        let (a, b) = (self.key(lo), self.key(hi));
        for x in a.0..=b.0 {
            for y in a.1..=b.1 {
                self.cells.entry((x, y)).or_default().push(id);
            }
        }
    }

    fn query(&self, lo: Vec2, hi: Vec2, out: &mut BTreeSet<usize>) {
        out.clear();
        let (a, b) = (self.key(lo), self.key(hi));
        for x in a.0..=b.0 {
            for y in a.1..=b.1 {
                if let Some(v) = self.cells.get(&(x, y)) {
                    out.extend(v.iter().copied());
                }
            }
        }
    }
}

fn bbox(a: Vec2, b: Vec2, r: f64) -> (Vec2, Vec2) {
    (Vec2 { x: a.x.min(b.x) - r, y: a.y.min(b.y) - r }, Vec2 { x: a.x.max(b.x) + r, y: a.y.max(b.y) + r })
}

/// Whether segment `a b` runs through the inside of polygon `poly` deeper than [`DEEP`]: a
/// piece between two of its crossings with the outline has its middle inside. O(sides log sides).
fn seg_through(a: Vec2, b: Vec2, poly: &[Vec2]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let d = b - a;
    let mut ts = vec![0.0, 1.0];
    for i in 0..poly.len() {
        let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
        let e = q - p;
        let den = d.cross(e);
        if den == 0.0 {
            continue;
        }
        let w0 = p - a;
        let (t, u) = (w0.cross(e) / den, w0.cross(d) / den);
        if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
            ts.push(t);
        }
    }
    ts.sort_by(f64::total_cmp);
    ts.windows(2).any(|w| {
        let m = a + d * (0.5 * (w[0] + w[1]));
        point_in_poly(m, poly) && (0..poly.len()).all(|i| seg_seg_dist(m, m, poly[i], poly[(i + 1) % poly.len()]) > DEEP)
    })
}

/// Whether the feature `poly` lies on the other side of the band than `left`, the side of its
/// wrapped vertex: the band passes that vertex on the inside of the feature. The side of the
/// centroid, more than [`DEEP`] off the band.
fn wraps_inside(band: &[Vec2], poly: &[Vec2], left: bool) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let cen = poly.iter().fold(Vec2::default(), |m, &p| m + p) * (1.0 / poly.len() as f64);
    let (l, d) = band_side(band, cen);
    d > DEEP && l != left
}

/// Depth inside a feature that counts as running through it (1 µm).
const DEEP: f64 = 1_000.0;

/// The middle of the closest points of the segments `a b` and `c d` (their crossing when they
/// cross). O(1).
fn seg_seg_place(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> Vec2 {
    let o = |p: Vec2, q: Vec2, r: Vec2| (q - p).cross(r - p);
    let (o1, o2, o3, o4) = (o(a, b, c), o(a, b, d), o(c, d, a), o(c, d, b));
    if o1 * o2 < 0.0 && o3 * o4 < 0.0 {
        return c + (d - c) * (o1 / (o1 - o2));
    }
    let foot = |p: Vec2, s: Vec2, e: Vec2| {
        let u = e - s;
        let l2 = u.len2();
        let t = if l2 > 0.0 { ((p - s).dot(u) / l2).clamp(0.0, 1.0) } else { 0.0 };
        s + u * t
    };
    [(a, foot(a, c, d)), (b, foot(b, c, d)), (c, foot(c, a, b)), (d, foot(d, a, b))]
        .into_iter()
        .min_by(|x, y| (x.0 - x.1).len2().total_cmp(&(y.0 - y.1).len2()))
        .map_or(a, |(p, q)| (p + q) * 0.5)
}

/// Distance of segment `a b` to polygon `poly` (0 when it touches or lies inside; a single point
/// is a point feature).
fn seg_poly_dist(a: Vec2, b: Vec2, poly: &[Vec2]) -> f64 {
    if poly.len() == 1 {
        return seg_seg_dist(a, b, poly[0], poly[0]);
    }
    if poly.len() >= 3 && (point_in_poly(a, poly) || point_in_poly(b, poly)) {
        return 0.0;
    }
    (0..poly.len()).map(|i| seg_seg_dist(a, b, poly[i], poly[(i + 1) % poly.len()])).fold(f64::INFINITY, f64::min)
}

/// Check the ERBS of a layer against each other and the sheet's features; violations by party,
/// the worst place each, classed predicted (an over-full cut carries both, or the order reports
/// the pair crossing) or `erbs_gap`. Deterministic.
pub fn check_layer(sh: &LayerSheet, sts: &[Stretch], o: &LayerOrder, es: &[Erbs]) -> Vec<Violation> {
    check_layer_spots(sh, sts, o, es).0
}

/// [`check_layer`], plus every place of an `erbs_gap` (not only the worst per pair): (stretch,
/// place), both stretches of a band pair. The joint commit keeps two bands across a gap only at
/// such a place (root-causes 2026-12-05 action 6).
pub fn check_layer_spots(sh: &LayerSheet, sts: &[Stretch], o: &LayerOrder, es: &[Erbs]) -> (Vec<Violation>, Vec<(usize, Vec2)>) {
    // Predicted pairs: over-full cuts and the order's crossing pairs.
    let mut pred_pair: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut pred_feat: BTreeSet<(usize, usize)> = BTreeSet::new();
    for cu in &o.cuts {
        if cu.squeeze <= 0.0 {
            continue;
        }
        let c = &sh.cuts[cu.cut];
        let ss: BTreeSet<usize> = cu.items.iter().map(|x| x.stretch).collect();
        for &a in &ss {
            pred_feat.insert((a, c.fp));
            pred_feat.insert((a, c.fq));
            for &b in &ss {
                pred_pair.insert((a.min(b), a.max(b)));
            }
        }
    }
    for d in &o.report.examples {
        pred_pair.insert((d.a.min(d.b), d.a.max(d.b)));
    }
    // Through features: predicted along the whole stretch. Exit features (rule 4b): only at the
    // pad exit (`exit_run`), not along the stretch.
    let mut pred_exit: BTreeSet<(usize, usize)> = BTreeSet::new();
    for e in es {
        for &f in &e.through {
            pred_feat.insert((e.stretch, f));
        }
        for &f in &e.exit {
            pred_exit.insert((e.stretch, f));
        }
        // Settled pushes (round h rule 4): the over-full room of two cuts, as an over-full cut.
        for g in &e.settled {
            match *g {
                GateSrc::Cut(ci) => {
                    let cu = &o.cuts[ci];
                    let c = &sh.cuts[cu.cut];
                    pred_feat.insert((e.stretch, c.fp));
                    pred_feat.insert((e.stretch, c.fq));
                    for x in &cu.items {
                        pred_pair.insert((e.stretch.min(x.stretch), e.stretch.max(x.stretch)));
                    }
                }
                GateSrc::Arc(v) => {
                    if let Some(f) = sh.vfeat[v] {
                        pred_feat.insert((e.stretch, f));
                    }
                }
                GateSrc::Feature(f) => {
                    pred_feat.insert((e.stretch, f));
                }
                // A settled gap wall predicts nothing: the gap stays a model gap.
                GateSrc::Band(_) => {}
            }
        }
    }
    // Segments: (erbs index, point index), width, half reach.
    let segs: Vec<(usize, usize)> = es.iter().enumerate().flat_map(|(i, e)| (0..e.pts.len().saturating_sub(1)).map(move |k| (i, k))).collect();
    let smax = es.iter().map(|e| sts[e.stretch].s).fold(0.0, f64::max);
    let wmax = es.iter().flat_map(|e| e.w.iter().copied()).fold(0.0, f64::max);
    let reach = wmax + smax;
    let cell = (4.0 * reach).max(0.5e6);
    let mut grid = Grid { cell, cells: BTreeMap::new() };
    for (id, &(i, k)) in segs.iter().enumerate() {
        let (lo, hi) = bbox(es[i].pts[k], es[i].pts[k + 1], 0.0);
        grid.insert(lo, hi, id);
    }
    let seg_w = |i: usize, k: usize| es[i].w[k].min(es[i].w[k + 1]);
    // Rule 4b: the pad exit of ERBS `i` at exit feature `f` = the segments from either end that
    // violate `f` without a break (the neck's own violation, as long as the wire runs along the
    // neighbour); the rest of the stretch is not predicted. Returns (a, b): segments < a or >= b.
    let exit_run = |i: usize, f: usize| -> (usize, usize) {
        let sa = &sts[es[i].stretch];
        let n = es[i].pts.len() - 1;
        let viol = |k: usize| -> bool {
            let (p, q) = (es[i].pts[k], es[i].pts[k + 1]);
            let it = Item { net: sa.net, w: seg_w(i, k), s: sa.s };
            if sh.edge_feat == Some(f) {
                match sh.feats[f].bound {
                    Bound::Edge { clear } => sh.outline.iter().any(|&(a, b)| seg_seg_dist(p, q, a, b) < 0.5 * it.w + clear - 1.0),
                    _ => false,
                }
            } else {
                let cl = sh.feats[f].bound.clearance(&it);
                cl > 0.0 && seg_poly_dist(p, q, &sh.feats[f].poly) < 0.5 * it.w + cl - 1.0
            }
        };
        let mut a = 0;
        while a < n && viol(a) {
            a += 1;
        }
        let mut b = n;
        while b > a && viol(b - 1) {
            b -= 1;
        }
        (a, b)
    };
    // Segment `k` of ERBS `i` is a predicted violator of feature `f`: through or over-full along the
    // stretch, a pad-exit feature only on its `exit_run`.
    let feat_pred = |i: usize, k: usize, f: usize| -> bool {
        let si = es[i].stretch;
        pred_feat.contains(&(si, f)) || (pred_exit.contains(&(si, f)) && {
            let (x, y) = exit_run(i, f);
            k < x || k >= y
        })
    };
    let (fgrid, fclear) = feat_grid(&sh.feats, cell);
    // The terminal features of every ERBS: the features that hold one of its ends (its pad, via or
    // junction; a foreign feature there is one its own end already violates).
    let term: Vec<Vec<usize>> = es
        .iter()
        .map(|e| {
            let mut out: BTreeSet<usize> = BTreeSet::new();
            let mut one = BTreeSet::new();
            for &c in [e.pts[0], e.pts[e.pts.len() - 1]].iter() {
                let (lo, hi) = bbox(c, c, 1.0);
                fgrid.query(lo, hi, &mut one);
                out.extend(one.iter().copied().filter(|&f| !sh.feats[f].poly.is_empty() && seg_poly_dist(c, c, &sh.feats[f].poly) <= 1.0));
            }
            out.into_iter().collect()
        })
        .collect();
    // Rule (DESIGN radii-m3-clear): ERBS `i` (segment `k`) violates ERBS `j` at `at` inside the zone
    // of a terminal feature of `j` that `i` already violates as predicted (it runs through `j`'s via
    // or pad, or that pad is its own pad exit's neighbour): the same event, predicted.
    let at_term = |i: usize, k: usize, j: usize, at: Vec2| -> bool {
        let s = &sts[es[i].stretch];
        let it = Item { net: s.net, w: seg_w(i, k), s: s.s };
        term[j].iter().any(|&f| feat_pred(i, k, f) && seg_poly_dist(at, at, &sh.feats[f].poly) < 0.5 * it.w + sh.feats[f].bound.clearance(&it))
    };
    let mut worst: BTreeMap<(usize, Party, bool), Violation> = BTreeMap::new();
    let mut spots: Vec<(usize, Vec2)> = Vec::new();
    let mut put = |v: Violation| {
        if !v.predicted {
            spots.push((v.stretch, v.at));
            if let Party::Stretch(b) = v.other {
                spots.push((b, v.at));
            }
        }
        let e = worst.entry((v.stretch, v.other, v.predicted)).or_insert(v);
        if v.amount > e.amount {
            *e = v;
        }
    };
    let mut near = BTreeSet::new();
    for (id, &(i, k)) in segs.iter().enumerate() {
        let (a, b) = (es[i].pts[k], es[i].pts[k + 1]);
        let sa = &sts[es[i].stretch];
        let (lo, hi) = bbox(a, b, reach);
        grid.query(lo, hi, &mut near);
        for &jd in near.iter().filter(|&&jd| jd > id) {
            let (j, l) = segs[jd];
            let sb = &sts[es[j].stretch];
            if sa.net == sb.net {
                continue;
            }
            let req = 0.5 * (seg_w(i, k) + seg_w(j, l)) + sa.s.max(sb.s);
            let (c, d) = (es[j].pts[l], es[j].pts[l + 1]);
            let dist = seg_seg_dist(a, b, c, d);
            if dist < req - 1.0 {
                let (x, y) = (es[i].stretch.min(es[j].stretch), es[i].stretch.max(es[j].stretch));
                let at = seg_seg_place(a, b, c, d);
                let predicted = pred_pair.contains(&(x, y)) || at_term(i, k, j, at) || at_term(j, l, i, at);
                put(Violation { stretch: x, other: Party::Stretch(y), at, amount: req - dist, predicted });
            }
        }
    }
    // Features: pads, vias, junctions, holes (in a grid of their boxes); the outline.
    for &(i, k) in &segs {
        let (a, b) = (es[i].pts[k], es[i].pts[k + 1]);
        let si = es[i].stretch;
        let s = &sts[si];
        let it = Item { net: s.net, w: seg_w(i, k), s: s.s };
        let (lo, hi) = bbox(a, b, 0.5 * it.w + fclear.max(s.s));
        fgrid.query(lo, hi, &mut near);
        for &f in &near {
            let ft = &sh.feats[f];
            let cl = ft.bound.clearance(&it);
            if cl <= 0.0 {
                continue;
            }
            let req = 0.5 * it.w + cl;
            let dist = seg_poly_dist(a, b, &ft.poly);
            if dist < req - 1.0 {
                put(Violation { stretch: si, other: Party::Feature(f), at: (a + b) * 0.5, amount: req - dist, predicted: feat_pred(i, k, f) });
            }
        }
        if let Some(ef) = sh.edge_feat {
            if let Bound::Edge { clear } = sh.feats[ef].bound {
                let req = 0.5 * it.w + clear;
                for &(p, q) in &sh.outline {
                    let dist = seg_seg_dist(a, b, p, q);
                    if dist < req - 1.0 {
                        put(Violation { stretch: si, other: Party::Edge, at: (a + b) * 0.5, amount: req - dist, predicted: pred_feat.contains(&(si, ef)) || (pred_exit.contains(&(si, ef)) && { let (x, y) = exit_run(i, ef); k < x || k >= y }) });
                    }
                }
            }
        }
    }
    (worst.into_values().collect(), spots)
}


/// Counts of a layer's ERBS and their violations.
pub fn report(le: &LayerErbs, vs: &[Violation]) -> ErbsReport {
    let mut r = ErbsReport { stretches: le.es.len(), failed: le.failed.len(), ..ErbsReport::default() };
    for e in &le.es {
        r.points += e.points;
        r.portals += e.portals;
        r.conflicts += e.conflicts;
        r.len += e.len;
        r.band_len += e.band_len;
    }
    for v in vs {
        if v.predicted {
            r.predicted += 1;
        } else {
            r.erbs_gap += 1;
            r.worst_gap = r.worst_gap.max(v.amount);
        }
    }
    r
}

/// Debug dump of one layer (`TOPO_ERBS_DUMP`, mm, engine frame): features, bands, every
/// obstacle (`gates`: a cut item's portal `a b` on `p q`; an arc or feature point as `a`, its root
/// as `p`), the path and the violations. Read by `harness/erbs_accept.py`.
pub fn dump(sh: &LayerSheet, sts: &[Stretch], le: &LayerErbs, vs: &[Violation]) -> Value {
    let mm = |p: Vec2| json!([p.x / 1e6, p.y / 1e6]);
    let feats: Vec<Value> = sh.feats.iter().map(|f| json!(f.poly.iter().map(|&p| mm(p)).collect::<Vec<_>>())).collect();
    let ers: Vec<Value> = le
        .es
        .iter()
        .map(|e| {
            let s = &sts[e.stretch];
            let gates: Vec<Value> = e
                .gate_list
                .iter()
                .map(|g| {
                    let (k, i) = match g.src {
                        GateSrc::Cut(c) => ("cut", c),
                        GateSrc::Arc(v) => ("arc", v),
                        GateSrc::Feature(f) => ("feat", f),
                        GateSrc::Band(b) => ("band", b),
                    };
                    json!({"a": mm(g.a), "b": mm(g.b), "src": k, "id": i, "w": g.w / 1e6, "p": mm(g.p), "q": mm(g.q), "p_left": g.p_left})
                })
                .collect();
            json!({"stretch": e.stretch, "wire": s.wire, "net": s.net, "w": s.w / 1e6, "s": s.s / 1e6, "band": s.band.iter().map(|&p| mm(p)).collect::<Vec<_>>(),
                   "wraps": s.wraps.iter().map(|w| w.map(|(v, l)| json!([v, l]))).collect::<Vec<_>>(),
                   "pts": e.pts.iter().map(|&p| mm(p)).collect::<Vec<_>>(), "path": e.path.iter().map(|&p| mm(p)).collect::<Vec<_>>(),
                   "at": e.at, "ws": e.w.iter().map(|&x| x / 1e6).collect::<Vec<_>>(), "settled": e.settled.iter().map(|g| format!("{g:?}")).collect::<Vec<_>>(), "through": e.through, "exit": e.exit, "gates": gates, "points": e.points, "portals": e.portals, "conflicts": e.conflicts, "converged": e.converged, "len": e.len / 1e6, "band_len": e.band_len / 1e6})
        })
        .collect();
    let failed: Vec<Value> = le.failed.iter().map(|(si, m)| json!({"stretch": si, "wire": sts[*si].wire, "why": m, "band": sts[*si].band.iter().map(|&p| mm(p)).collect::<Vec<_>>()})).collect();
    let viol: Vec<Value> = vs.iter().map(|v| json!({"stretch": v.stretch, "other": format!("{:?}", v.other), "at": mm(v.at), "mm": v.amount / 1e6, "predicted": v.predicted})).collect();
    json!({"layer": sh.l, "feats": feats, "outline": sh.outline.iter().map(|&(a, b)| json!([mm(a), mm(b)])).collect::<Vec<_>>(), "erbs": ers, "failed": failed, "violations": viol})
}

/// Debug dump of a layer's over-full cuts (mm, engine frame): the cut, its squeeze (the predicted
/// violation) and the nets and wires of its items.
fn overfull(sh: &LayerSheet, sts: &[Stretch], o: &LayerOrder) -> Value {
    let mm = |p: Vec2| json!([p.x / 1e6, p.y / 1e6]);
    let cs: Vec<Value> = o
        .cuts
        .iter()
        .filter(|cu| cu.squeeze > 0.0)
        .map(|cu| {
            let c = &sh.cuts[cu.cut];
            json!({"p": mm(c.p), "q": mm(c.q), "squeeze": cu.squeeze / 1e6, "slack": cu.slack / 1e6,
                   "nets": cu.items.iter().map(|x| x.net).collect::<Vec<_>>(), "wires": cu.items.iter().map(|x| sts[x.stretch].wire).collect::<Vec<_>>()})
        })
        .collect();
    Value::from(cs)
}

/// Debug summary of one layer (mm, KiCad frame), the first `erbs_gap` places included.
pub fn summary(r: &ErbsReport, vs: &[Violation], sts: &[Stretch]) -> Value {
    let gaps: Vec<Value> = vs
        .iter()
        .filter(|v| !v.predicted)
        .take(20)
        .map(|v| {
            let other = match v.other {
                Party::Stretch(b) => json!({"wire": sts[b].wire}),
                Party::Feature(f) => json!({"feature": f}),
                Party::Edge => json!("edge"),
            };
            json!({"wire": sts[v.stretch].wire, "other": other, "at": [v.at.x / 1e6, -v.at.y / 1e6], "mm": v.amount / 1e6})
        })
        .collect();
    json!({
        "stretches": r.stretches, "points": r.points, "portals": r.portals, "conflicts": r.conflicts, "failed": r.failed,
        "length_over_band": if r.band_len > 0.0 { r.len / r.band_len } else { 1.0 },
        "predicted": r.predicted, "erbs_gap": r.erbs_gap, "worst_gap_mm": r.worst_gap / 1e6, "gaps": gaps,
    })
}

/// One run of a wire as its ERBS (`[drawing] realise = "erbs"`): layer, end points, the path.
#[derive(Clone, Debug)]
pub struct RunBand {
    pub layer: usize,
    pub s: Vec2,
    pub e: Vec2,
    pub path: Vec<Vec2>,
    /// Length of the stretch's band (nm): the drawing's length factor compares the ERBS with it
    /// (`draw::erbs_length_price`).
    pub band_len: f64,
    /// The spots (sheet frame) where the check found a violation no over-full cut predicts on this
    /// band (an `erbs_gap`); empty = no gap.
    pub gaps: Vec<Vec2>,
}

/// The ERBS of every wire for the drawing, its precedes order and the counts.
#[derive(Clone, Debug, Default)]
pub struct Realised {
    pub runs: BTreeMap<usize, Vec<RunBand>>,
    /// The wires in the precedes order ([`precedes`]), ties in the order given.
    pub order: Vec<usize>,
    pub report: ErbsReport,
    /// Stretches the measurement could not band (walk failed): drawn the sequential way.
    pub unbanded: usize,
    /// Stretches without an ERBS because the run's time limit passed ([`ErbsOpts::deadline`]):
    /// drawn the sequential way.
    pub timed_out: usize,
    /// What stopped ERBS first ([`LayerErbs::stopped`] of the first layer it stopped).
    pub stopped: Option<ErbsStop>,
    /// Stretches whose sleeve did not reach the end (the first few reasons with their wire):
    /// drawn the sequential way.
    pub failed: Vec<(usize, String)>,
    pub seconds: f64,
    /// draw-absorb A3 (`[drawing] band_passes`): the iterated band realise, all layers.
    pub passes: PassStats,
}

/// The precedes order (Staepelaere 1992, OrderSegments, PDF p. 29: a wire is made octilinear
/// after every wire between it and what it bends round, so each one has its "previous boundary"
/// drawn, PDF pp. 18, 33-34): a wire that bends at a spoke tip of a cut comes after the items
/// of that cut between it and that end, one that bends on a stack arc after the stack's inner
/// members. Kahn's sort over the wires with the given order as the tie-break, a cycle broken at
/// the earliest. O(bends x items of the cut + wires^2 worst).
pub fn precedes(es: &[Erbs], sts: &[Stretch], o: &LayerOrder, before: &mut BTreeSet<(usize, usize)>) {
    for e in es {
        let wire = sts[e.stretch].wire;
        for k in 1..e.pts.len().saturating_sub(1) {
            let Some(gi) = e.at[k] else { continue };
            let g = &e.gate_list[gi];
            let x = e.pts[k];
            let (u, v) = (e.pts[k - 1], e.pts[k + 1]);
            if (v - x).cross(x - u).abs() <= 1e-6 * (v - x).len() * (x - u).len() + 1.0 {
                continue;
            }
            match g.src {
                GateSrc::Cut(ci) => {
                    let at_a = (x - g.a).len() < 2.0;
                    let items = &o.cuts[ci].items;
                    let Some(ii) = items.iter().position(|it| it.stretch == e.stretch) else { continue };
                    let range = if at_a { 0..ii } else { ii + 1..items.len() };
                    for it in &items[range] {
                        let w2 = sts[it.stretch].wire;
                        if w2 != wire {
                            before.insert((w2, wire));
                        }
                    }
                }
                GateSrc::Arc(v) => {
                    for st in o.stacks.iter().filter(|st| st.v == v) {
                        if let Some(i) = st.order.iter().position(|&m| m == e.stretch) {
                            for &m in &st.order[..i] {
                                let w2 = sts[m].wire;
                                if w2 != wire {
                                    before.insert((w2, wire));
                                }
                            }
                        }
                    }
                }
                GateSrc::Feature(_) => {}
                // draw-absorb A3: a band bent round its gap partner comes after it.
                GateSrc::Band(b) => {
                    let w2 = sts[b].wire;
                    if w2 != wire {
                        before.insert((w2, wire));
                    }
                }
            }
        }
    }
}

pub use crate::model::KeepMode;

/// The selector's result ([`keep_bands`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    /// Per band: kept.
    pub keep: Vec<bool>,
    /// Conflict components solved exactly, and the larger ones solved greedily (the work cap).
    pub exact: usize,
    pub greedy: usize,
}

/// Components up to this many bands are solved exactly (an independent set, enumerated). Larger
/// ones go greedily in priority order. This is a work cap, not a judgement rule, and the run counts them.
pub const KEEP_EXACT_CAP: usize = 20;

/// TW2: the bands kept from a conflict graph, independent of the input order. Each band has a key
/// `(tier, rank)`, lower first. Bands without a conflict are kept. In each connected component the
/// kept set is a maximum independent set under `mode`, ties by rank: the set that keeps the
/// best-ranked band where two sets differ. Exact up to `cap` bands, greedy above. Greedy goes per
/// tier in `Tier` mode, the fewest open neighbours first, ties by rank. O(2^cap) per exact
/// component, O(n^2) greedy.
pub fn keep_bands(keys: &[(u8, usize)], edges: &[(usize, usize)], mode: KeepMode, cap: usize) -> Kept {
    let n = keys.len();
    let mut adj: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
    for &(a, b) in edges {
        if a != b && a < n && b < n {
            adj[a].insert(b);
            adj[b].insert(a);
        }
    }
    let mut out = Kept { keep: vec![true; n], ..Kept::default() };
    let mut seen = vec![false; n];
    // Components in the order of their best key, nodes in key order (input order does not matter).
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&i| (keys[i], i));
    for &s in &order {
        if seen[s] || adj[s].is_empty() {
            continue;
        }
        let mut comp = vec![s];
        seen[s] = true;
        let mut k = 0;
        while k < comp.len() {
            for &j in &adj[comp[k]] {
                if !seen[j] {
                    seen[j] = true;
                    comp.push(j);
                }
            }
            k += 1;
        }
        comp.sort_by_key(|&i| (keys[i], i));
        let chosen = if comp.len() <= cap {
            out.exact += 1;
            exact_keep(&comp, keys, &adj, mode)
        } else {
            out.greedy += 1;
            greedy_keep(&comp, keys, &adj, mode)
        };
        for (&i, &c) in comp.iter().zip(&chosen) {
            out.keep[i] = c;
        }
    }
    out
}

/// The score of a kept set of a component (`comp` in key order): per tier the kept count (`Tier`)
/// or the total (`Count`), then the kept flags in key order. Larger is better.
fn keep_score(comp: &[usize], keys: &[(u8, usize)], sel: &[bool], mode: KeepMode) -> (Vec<usize>, Vec<bool>) {
    let mut counts: Vec<usize> = Vec::new();
    match mode {
        KeepMode::Count => counts.push(sel.iter().filter(|&&b| b).count()),
        KeepMode::Tier => {
            let mut tiers: Vec<u8> = comp.iter().map(|&i| keys[i].0).collect();
            tiers.dedup();
            for t in tiers {
                counts.push(comp.iter().zip(sel).filter(|(&i, &b)| b && keys[i].0 == t).count());
            }
        }
    }
    (counts, sel.to_vec())
}

/// A kept set's score ([`keep_score`]) and the set.
type Scored = Option<((Vec<usize>, Vec<bool>), Vec<bool>)>;

fn exact_keep(comp: &[usize], keys: &[(u8, usize)], adj: &[BTreeSet<usize>], mode: KeepMode) -> Vec<bool> {
    let pos: BTreeMap<usize, usize> = comp.iter().enumerate().map(|(k, &i)| (i, k)).collect();
    let nb: Vec<Vec<usize>> = comp.iter().map(|&i| adj[i].iter().filter_map(|j| pos.get(j).copied()).collect()).collect();
    let mut best: Scored = None;
    let mut sel = vec![false; comp.len()];
    fn rec(k: usize, sel: &mut Vec<bool>, nb: &[Vec<usize>], comp: &[usize], keys: &[(u8, usize)], mode: KeepMode, best: &mut Scored) {
        if k == sel.len() {
            let sc = keep_score(comp, keys, sel, mode);
            if best.as_ref().is_none_or(|b| sc > b.0) {
                *best = Some((sc, sel.clone()));
            }
            return;
        }
        if nb[k].iter().all(|&j| !(j < k && sel[j])) {
            sel[k] = true;
            rec(k + 1, sel, nb, comp, keys, mode, best);
            sel[k] = false;
        }
        rec(k + 1, sel, nb, comp, keys, mode, best);
    }
    rec(0, &mut sel, &nb, comp, keys, mode, &mut best);
    best.map(|b| b.1).unwrap_or_else(|| vec![false; comp.len()])
}

fn greedy_keep(comp: &[usize], keys: &[(u8, usize)], adj: &[BTreeSet<usize>], mode: KeepMode) -> Vec<bool> {
    let pos: BTreeMap<usize, usize> = comp.iter().enumerate().map(|(k, &i)| (i, k)).collect();
    let mut open = vec![true; comp.len()];
    let mut sel = vec![false; comp.len()];
    loop {
        // Among the open bands of the best open tier (`Tier`) or all (`Count`): the fewest open
        // neighbours, ties by key order.
        let tier = comp.iter().zip(&open).filter(|(_, &o)| o).map(|(&i, _)| keys[i].0).min();
        let Some(tier) = tier else { break };
        let deg = |k: usize| adj[comp[k]].iter().filter(|j| pos.get(j).is_some_and(|&q| open[q])).count();
        let pick = (0..comp.len()).filter(|&k| open[k] && (mode == KeepMode::Count || keys[comp[k]].0 == tier)).min_by_key(|&k| (deg(k), k));
        let Some(k) = pick else { break };
        sel[k] = true;
        open[k] = false;
        for j in &adj[comp[k]] {
            if let Some(&q) = pos.get(j) {
                open[q] = false;
            }
        }
    }
    sel
}

pub use crate::model::OctiOrder;

/// first-draw-45 P3: the sweep relation of Staepelaere 1992 (UCSC-CRL-92-39), OrderSegments: a
/// segment `a` precedes `b` when a vertical line meets `a` below `b` (PDF p. 22); the segments
/// are transformed in a topological order of that relation (PDF p. 29), each one pushed onto
/// the boundary the segments below it already form, inside its lower triangle (PDF p. 16,
/// section 4.1 p. 33), so the room on its other side belongs to the wires not drawn yet. Here
/// the cuts of the plan stand for the vertical lines: two consecutive items of one cut (of
/// different wires) are related, the lower one (smaller y, math frame: towards the bottom of the
/// board) first. A wire pair can meet on many cuts of a bending bundle; each meeting adds its
/// offset to the pair's score, `[y, x, |y|, |x|]` (y: lower first, x: left first; the last two
/// sum the offsets' magnitudes, for the side consistency of [`add_sweep`]); [`add_sweep`] reads
/// one axis per group of wires. So one pair gets one direction and no 2-cycle. Scores are keyed `(a, b)` with `a < b`, positive = `a` lower / left. O(items).
pub fn sweep_scores(sh: &LayerSheet, sts: &[Stretch], o: &LayerOrder, score: &mut BTreeMap<(usize, usize), [f64; 4]>) {
    let mut items: Vec<(usize, f64)> = Vec::new();
    for c in &o.cuts {
        let Some(cut) = sh.cuts.get(c.cut) else { continue };
        items.clear();
        items.extend(c.items.iter().map(|it| (sts[it.stretch].wire, it.key)));
        sweep_cut(cut.p, cut.q, &items, score);
    }
}

/// One cut `p q` of [`sweep_scores`]: its items `(wire, key)` in order from `p` (key = fraction
/// along the cut).
pub fn sweep_cut(p: Vec2, q: Vec2, items: &[(usize, f64)], score: &mut BTreeMap<(usize, usize), [f64; 4]>) {
    let e = q - p;
    for k in items.windows(2) {
        let ((wa, ka), (wb, kb)) = (k[0], k[1]);
        if wa == wb {
            continue;
        }
        // The second item lies `d` further along the cut than the first.
        let d = kb - ka;
        let (key, f) = if wa < wb { ((wa, wb), d) } else { ((wb, wa), -d) };
        let v = score.entry(key).or_insert([0.0; 4]);
        v[0] += f * e.y;
        v[1] += f * e.x;
        v[2] += (f * e.y).abs();
        v[3] += (f * e.x).abs();
    }
}

/// The share of a pair's evidence on the axis of its component below which the pair stays
/// unrelated by the sweep (it met the others almost only along the other axis: its sign there is
/// geometry noise, not a side).
pub const SWEEP_AXIS_SHARE: f64 = 0.1;

/// first-draw-45 P3: the sweep scores as pairs of `before` where the bend relation does not
/// already order the pair the other way (a bend is a must: the wire bends round the ones before
/// it). Staepelaere sweeps a layer in one direction (PDF p. 22); here one axis per group of wires
/// that meet on cuts (a connected component of the scored pairs): the axis with the larger summed
/// evidence of the group, y (lower first) or x (left first). One axis for the whole group keeps a
/// bundle's chain consistent: per pair axes mix "lower" and "left", which disagree on a bundle
/// that bends, and draw it from the middle (K5, r2: chain 5-4-0-1-2-3 ordered 4 -> 5 and
/// 4 -> 0 -> 1 -> 2 <- 3). A pair with evidence on the group's axis under
/// [`SWEEP_AXIS_SHARE`] of its other axis, or within 1 nm of 0, relates nothing.
///
/// r10 (lead-approved, graded): each sweep pair carries a weight in `weight`, its side
/// consistency `|sum of offsets| / sum of |offsets|` on the group's axis (1: the pair met on the
/// same side on every cut; towards 0: it swapped sides between cuts or layers, a crossing X/Y
/// pair). A bend pair weighs 1 (absent from `weight`). [`precedes_order`] breaks a cycle at the
/// wire with the least unmet weight, so a pair that swaps sides fades out of the cycle break
/// smoothly. A bend 2-cycle `a <-> b` stays the bends' (tried in r10: the sweep breaking it put
/// U6's pin-row bundle out of order, 3.9 mm between two levels).
pub fn add_sweep(score: &BTreeMap<(usize, usize), [f64; 4]>, before: &mut BTreeSet<(usize, usize)>, weight: &mut BTreeMap<(usize, usize), f64>) {
    let bends = before.clone();
    // union-find over the wires of the scored pairs
    let mut up: BTreeMap<usize, usize> = BTreeMap::new();
    fn find(up: &mut BTreeMap<usize, usize>, x: usize) -> usize {
        let mut r = x;
        while let Some(&p) = up.get(&r) {
            if p == r {
                break;
            }
            r = p;
        }
        up.insert(x, r);
        r
    }
    for &(a, b) in score.keys() {
        up.entry(a).or_insert(a);
        up.entry(b).or_insert(b);
        let (ra, rb) = (find(&mut up, a), find(&mut up, b));
        if ra != rb {
            up.insert(ra.max(rb), ra.min(rb));
        }
    }
    let mut sum: BTreeMap<usize, [f64; 2]> = BTreeMap::new();
    for (&(a, _), v) in score {
        let r = find(&mut up, a);
        let t = sum.entry(r).or_insert([0.0, 0.0]);
        t[0] += v[0].abs();
        t[1] += v[1].abs();
    }
    for (&(a, b), v) in score {
        let r = find(&mut up, a);
        let ax = usize::from(sum[&r][1] > sum[&r][0]);
        let x = v[ax];
        if x.abs() < SWEEP_AXIS_SHARE * v[1 - ax].abs() {
            continue;
        }
        let pair = if x > 1.0 {
            (a, b)
        } else if x < -1.0 {
            (b, a)
        } else {
            continue;
        };
        let consistency = (x.abs() / v[2 + ax].max(f64::MIN_POSITIVE)).min(1.0);
        let back = (pair.1, pair.0);
        if !bends.contains(&back) && before.insert(pair) {
            weight.insert(pair, consistency);
        }
    }
}

/// Topological order of `given` under `before` (pairs of wires), the given order as tie-break.
/// When every wire left has an unmet predecessor (a cycle): `Bends` takes the earliest of the given
/// order; `Sweep` (first-draw-45 P3) the one with the least unmet weight (the pair weights of
/// [`add_sweep`], 1 where `weight` has none: with only bend pairs, the fewest unmet
/// predecessors), ties in the given order, so a cycle of two bundle neighbours does not put the
/// wire most others precede first.
pub fn precedes_order(given: &[usize], before: &BTreeSet<(usize, usize)>, weight: &BTreeMap<(usize, usize), f64>, mode: OctiOrder) -> Vec<usize> {
    let pos: BTreeMap<usize, usize> = given.iter().enumerate().map(|(i, &w)| (w, i)).collect();
    let n = given.len();
    let mut succ: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
    let mut indeg = vec![0usize; n];
    let mut unmet = vec![0.0f64; n];
    for &(a, b) in before {
        if let (Some(&i), Some(&j)) = (pos.get(&a), pos.get(&b)) {
            if i != j {
                let w = weight.get(&(a, b)).copied().unwrap_or(1.0);
                succ[i].push((j, w));
                indeg[j] += 1;
                unmet[j] += w;
            }
        }
    }
    let mut free: BTreeSet<usize> = (0..n).filter(|&i| indeg[i] == 0).collect();
    let mut done = vec![false; n];
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        let i = free.pop_first().unwrap_or_else(|| match mode {
            OctiOrder::Bends => (0..n).find(|&i| !done[i]).expect("left"),
            OctiOrder::Sweep => (0..n).filter(|&i| !done[i]).min_by(|&i, &j| unmet[i].total_cmp(&unmet[j]).then(i.cmp(&j))).expect("left"),
        });
        if done[i] {
            continue;
        }
        done[i] = true;
        out.push(given[i]);
        for &(j, w) in &succ[i] {
            indeg[j] = indeg[j].saturating_sub(1);
            unmet[j] -= w;
            if indeg[j] == 0 && !done[j] {
                free.insert(j);
            }
        }
    }
    out
}

/// The ERBS of every wire for the drawing (`[drawing] realise = "erbs"`): the plan measured with
/// the drawing's placed vias (sheets with the via discs, bands, cut items), the order, tips and
/// radii (steps a, b), the ERBS per layer and their check, and the precedes order of `given`.
/// `ends`: the pad ends off their pad centre (`Drawer::pad_end`, edge-clear): the stretches end there.
#[allow(clippy::too_many_arguments)]
pub fn realise(st: &super::state::State, events: &[Vec<super::refine::LEv>], packer: &super::pack::Packer, bottom: i32, conn: &dyn Fn(usize) -> Option<usize>, placed: &BTreeMap<usize, Vec<(usize, Vec2)>>, ends: &BTreeMap<(usize, usize), Vec2>, outline: &[(Vec2, Vec2)], mo: &super::cutflow::MeasureOpts, layers: &[usize], given: &[usize], stops: ErbsOpts) -> Result<Realised, String> {
    let t0 = std::time::Instant::now();
    let none: Vec<Vec<usize>> = Vec::new();
    let plan = super::cutflow::Plan { st, events, via_k: &none, bottom, packer, conn, placed: Some(placed), ends: Some(ends) };
    let t_m = std::time::Instant::now();
    let m = super::cutflow::measure(&plan, outline, mo, layers)?;
    super::par::meter::time(super::par::meter::ERBS_MEASURE, t_m);
    let ords = super::radii::from_measure(&m, &|p| st.proj.regime_at(p));
    let mut out = Realised::default();
    let mut before: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut sweep: BTreeMap<(usize, usize), [f64; 4]> = BTreeMap::new();
    let mut weight: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    // The test hook fails one stretch of the run (the first of the first layer with one), not
    // one per layer: the count it leaves does not depend on how the plan spreads the wires over
    // the layers.
    let mut inject = stops.fail_first;
    for (lf, o) in m.layers.iter().zip(&ords) {
        out.unbanded += lf.walk_failed;
        let eo = ErbsOpts { fail_first: inject, margin: m.opts.margin, ..stops.clone() };
        let t_s = std::time::Instant::now();
        let le = erbs_layer_with(&lf.sheet, &m.stretches, &lf.stretches, o, &eo);
        super::par::meter::time(super::par::meter::ERBS_STRETCHES, t_s);
        if !le.es.is_empty() || !le.failed.is_empty() {
            inject = false;
        }
        out.timed_out += le.timed_out;
        if out.stopped.is_none() {
            out.stopped = le.stopped;
        }
        let mut le = le;
        let mut vs = check_layer(&lf.sheet, &m.stretches, o, &le.es);
        // draw-absorb A3 (`[drawing] band_passes`): the iterated band realise (off: no pass).
        if eo.band_passes > 0 {
            let pos: BTreeMap<usize, usize> = given.iter().enumerate().map(|(i, &w)| (w, i)).collect();
            let rank = |si: usize| pos.get(&m.stretches[si].wire).copied().unwrap_or(usize::MAX);
            let ps = band_passes(&lf.sheet, &m.stretches, o, &eo, &mut le, &mut vs, &rank);
            out.passes.add(&ps);
        }
        // Debug: the drawing's ERBS per layer (harness/erbs_accept.py reads `realise-L<n>.json`).
        if let Some(d) = crate::dbg::val("TOPO_ERBS_DUMP") {
            let path = std::path::Path::new(&d).join(format!("realise-L{}.json", lf.sheet.l));
            let mut j = dump(&lf.sheet, &m.stretches, &le, &vs);
            j["overfull"] = overfull(&lf.sheet, &m.stretches, o);
            // draw-absorb (Goal 3 RCA): every cut that carries a stretch, with its slack.
            j["cuts"] = Value::from(o.cuts.iter().filter(|cu| !cu.items.is_empty()).map(|cu| {
                let c = &lf.sheet.cuts[cu.cut];
                json!({"fp": c.fp, "fq": c.fq, "p": [c.p.x / 1e6, c.p.y / 1e6], "q": [c.q.x / 1e6, c.q.y / 1e6], "slack": cu.slack / 1e6, "squeeze": cu.squeeze / 1e6, "cap": cu.cap / 1e6, "need": cu.need / 1e6, "st": cu.items.iter().map(|x| x.stretch).collect::<Vec<_>>()})
            }).collect::<Vec<_>>());
            let _ = std::fs::write(path, j.to_string());
        }
        let r = report(&le, &vs);
        // `vs` is check_layer(le.es) here (band passes keep it so); the spots of the same check.
        let mut gap: BTreeMap<usize, Vec<Vec2>> = BTreeMap::new();
        for (s, at) in check_layer_spots(&lf.sheet, &m.stretches, o, &le.es).1 {
            gap.entry(s).or_default().push(at);
        }
        precedes(&le.es, &m.stretches, o, &mut before);
        if stops.octi_order == OctiOrder::Sweep {
            sweep_scores(&lf.sheet, &m.stretches, o, &mut sweep);
        }
        for e in &le.es {
            let s = &m.stretches[e.stretch];
            out.runs.entry(s.wire).or_default().push(RunBand { layer: s.layer, s: e.pts[0], e: e.pts[e.pts.len() - 1], path: e.path.clone(), band_len: e.band_len, gaps: gap.get(&e.stretch).cloned().unwrap_or_default() });
        }
        out.failed.extend(le.failed.iter().map(|(si, why)| (m.stretches[*si].wire, why.clone())));
        let t = &mut out.report;
        t.stretches += r.stretches;
        t.points += r.points;
        t.portals += r.portals;
        t.conflicts += r.conflicts;
        t.failed += r.failed;
        t.len += r.len;
        t.band_len += r.band_len;
        t.predicted += r.predicted;
        t.erbs_gap += r.erbs_gap;
        t.worst_gap = t.worst_gap.max(r.worst_gap);
    }
    if stops.octi_order == OctiOrder::Sweep {
        add_sweep(&sweep, &mut before, &mut weight);
    }
    out.order = precedes_order(given, &before, &weight, stops.octi_order);
    if crate::dbg::on("TOPO_ERBS_DEBUG") {
        eprintln!("ERBS precedes {:?} given {:?} order {:?} weights {:?} sweep [vy, vx, |vy|, |vx|] {:?}", before, given, out.order, weight, sweep);
    }
    out.seconds = t0.elapsed().as_secs_f64();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// first-draw-45 P3: consecutive items of a cut are related, the lower one first (side by
    /// side: the left one); a pair meeting on several cuts gets the direction of its summed offsets (no
    /// 2-cycle); a bend pair the other way wins; wires that never meet stay unrelated.
    /// A score of one cut-consistent pair: the magnitudes equal the offsets (consistency 1).
    fn s4(y: f64, x: f64) -> [f64; 4] {
        [y, x, y.abs(), x.abs()]
    }

    #[test]
    fn sweep_relates_cut_neighbours_lower_first() {
        let v = |x: f64, y: f64| Vec2 { x: x * 1e6, y: y * 1e6 };
        let mut sc = BTreeMap::new();
        // A cut from (0, 0) up to (0, 3): wires 7, 3, 5 from the bottom; a repeated wire 3 item.
        sweep_cut(v(0.0, 0.0), v(0.0, 3.0), &[(7, 0.2), (3, 0.5), (3, 0.55), (5, 0.8)], &mut sc);
        // A cut from the top down: wire 5 above wire 3 again (cut order 5, 3 from its p).
        sweep_cut(v(1.0, 3.0), v(1.0, 0.0), &[(5, 0.1), (3, 0.6)], &mut sc);
        // A short cut on which 3 lies above 5 (a bend of the bundle): outweighed.
        sweep_cut(v(2.0, 0.0), v(2.0, 0.2), &[(5, 0.1), (3, 0.9)], &mut sc);
        let mut before = BTreeSet::new();
        add_sweep(&sc, &mut before, &mut BTreeMap::new());
        assert_eq!(before, BTreeSet::from([(7, 3), (3, 5)]), "{sc:?}");
        // A horizontal cut along the board's x axis: side by side, left first.
        let mut sc = BTreeMap::new();
        sweep_cut(v(4.0, 1.0), v(0.0, 1.0), &[(1, 0.2), (2, 0.6)], &mut sc);
        let mut before = BTreeSet::new();
        add_sweep(&sc, &mut before, &mut BTreeMap::new());
        assert_eq!(before, BTreeSet::from([(2, 1)]), "{sc:?}");
        // A bend relation the other way is kept, the sweep pair dropped.
        let mut before = BTreeSet::from([(1, 2)]);
        add_sweep(&sc, &mut before, &mut BTreeMap::new());
        assert_eq!(before, BTreeSet::from([(1, 2)]));
        // K5 (the r2 scores of the jst_fanout_45_close bundle, chain 5-4-0-1-2-3): x carries the
        // group; one axis orders the whole chain from one side (per pair axes gave 4 -> 5 and 3 -> 2).
        let sc = BTreeMap::from([
            ((0, 1), s4(8.9e6, 170.6e6)),
            ((0, 4), s4(-8.7e6, -138.3e6)),
            ((1, 2), s4(-17.8e6, 215.1e6)),
            ((2, 3), s4(-80.6e6, 130.9e6)),
            ((4, 5), s4(33.6e6, -82.0e6)),
        ]);
        let mut before = BTreeSet::new();
        add_sweep(&sc, &mut before, &mut BTreeMap::new());
        assert_eq!(before, BTreeSet::from([(0, 1), (1, 2), (2, 3), (4, 0), (5, 4)]), "{sc:?}");
        assert_eq!(precedes_order(&[0, 1, 2, 5, 3, 4], &before, &BTreeMap::new(), OctiOrder::Sweep), vec![5, 4, 0, 1, 2, 3]);
        // Two groups that never meet get their own axes: a vertical pair (y) beside the chain.
        let mut sc2 = sc.clone();
        sc2.insert((8, 9), s4(-3.0e6, 0.1e6));
        let mut before = BTreeSet::new();
        add_sweep(&sc2, &mut before, &mut BTreeMap::new());
        assert!(before.contains(&(9, 8)) && before.contains(&(5, 4)), "{before:?}");
        // The share rule (r4, kills mutant P3-share): a pair of a y group whose y evidence is
        // under SWEEP_AXIS_SHARE of its x evidence (it met the group side by side, its y sign is
        // noise) stays unrelated; at the share it is related.
        for (y, related) in [(9.0e6, false), (11.0e6, true)] {
            let sc = BTreeMap::from([((0, 1), s4(500.0e6, 0.0)), ((1, 2), s4(y, -100.0e6))]);
            let mut before = BTreeSet::new();
            add_sweep(&sc, &mut before, &mut BTreeMap::new());
            assert_eq!(before.contains(&(1, 2)), related, "y {y}: {before:?}");
            assert!(!before.contains(&(2, 1)) && before.contains(&(0, 1)), "y {y}: {before:?}");
        }
    }

    /// first-draw-45 P3: a cycle is broken at the wire with the fewest unmet predecessors, ties in
    /// the given order (`Sweep`); at the earliest wire of the given order (`Bends`, before). The
    /// U6 shape: wire 0 first in the given order but after every other wire, a 2-cycle 1 <-> 2.
    #[test]
    fn cycle_break_takes_the_fewest_unmet_predecessors() {
        let given = [0, 1, 2, 3];
        let before = BTreeSet::from([(1, 0), (2, 0), (3, 0), (1, 2), (2, 1), (3, 1), (3, 2)]);
        assert_eq!(precedes_order(&given, &before, &BTreeMap::new(), OctiOrder::Sweep), vec![3, 1, 2, 0]);
        // 3 is free from the start: both modes take it; then 0 (Bends: earliest), with three
        // unmet predecessors, against 1 (Sweep: one unmet predecessor, 2).
        assert_eq!(precedes_order(&given, &before, &BTreeMap::new(), OctiOrder::Bends), vec![3, 0, 1, 2]);
        // Without a cycle the modes agree (Kahn's sort, ties in the given order).
        let dag = BTreeSet::from([(2, 0), (3, 1)]);
        assert_eq!(precedes_order(&given, &dag, &BTreeMap::new(), OctiOrder::Sweep), precedes_order(&given, &dag, &BTreeMap::new(), OctiOrder::Bends));
        assert_eq!(precedes_order(&given, &dag, &BTreeMap::new(), OctiOrder::Sweep), vec![2, 0, 3, 1]);
    }

    /// first-draw-45 r10 (3b, lead-approved): a sweep pair weighs its side consistency
    /// |sum of offsets| / sum of |offsets| (graded, no cutoff); a cycle breaks at the least unmet
    /// weight, so a pair that swaps sides fades out; a bend 2-cycle stays the bends'.
    #[test]
    fn sweep_weights_pairs_by_side_consistency() {
        let v = |x: f64, y: f64| Vec2 { x: x * 1e6, y: y * 1e6 };
        // 3 below 4 by 0.6 on one cut, 4 below 3 by 0.2 on another: net 0.4 of 0.8, weight 0.5.
        let mut sc = BTreeMap::new();
        sweep_cut(v(0.0, 0.0), v(0.0, 1.0), &[(3, 0.2), (4, 0.8)], &mut sc);
        sweep_cut(v(1.0, 0.0), v(1.0, 1.0), &[(4, 0.4), (3, 0.6)], &mut sc);
        let (mut before, mut weight) = (BTreeSet::new(), BTreeMap::new());
        add_sweep(&sc, &mut before, &mut weight);
        assert_eq!(before, BTreeSet::from([(3, 4)]), "{sc:?}");
        assert!((weight[&(3, 4)] - 0.5).abs() < 1e-9, "{weight:?}");
        // The tw2 shape: bend 2 -> 0, sweep 0 -> 1 (consistency 0.9) and 1 -> 2 (c): a cycle.
        // It breaks at the least unmet weight: at 2 while c < 0.9, at 1 above; the count rule
        // took the earliest of the tie (0) whatever the consistencies.
        for (c, want) in [(0.2, vec![2, 0, 1]), (0.95, vec![1, 2, 0])] {
            let sc = BTreeMap::from([((0, 1), [0.0, 0.9e6, 0.0, 1e6]), ((1, 2), [0.0, c * 1e6, 0.0, 1e6])]);
            let (mut before, mut weight) = (BTreeSet::from([(2, 0)]), BTreeMap::new());
            add_sweep(&sc, &mut before, &mut weight);
            assert_eq!(before, BTreeSet::from([(0, 1), (1, 2), (2, 0)]));
            assert_eq!(precedes_order(&[0, 1, 2], &before, &weight, OctiOrder::Sweep), want, "c {c}: {weight:?}");
            assert_eq!(precedes_order(&[0, 1, 2], &before, &BTreeMap::new(), OctiOrder::Sweep), vec![0, 1, 2]);
        }
        // A bend 2-cycle 1 <-> 2 stays the bends' (no weight): the cycle break takes the given order.
        let sc = BTreeMap::from([((1, 2), s4(0.0, -5e6))]);
        let (mut before, mut weight) = (BTreeSet::from([(1, 2), (2, 1)]), BTreeMap::new());
        add_sweep(&sc, &mut before, &mut weight);
        assert!(weight.is_empty(), "{weight:?}");
        assert_eq!(precedes_order(&[1, 2], &before, &weight, OctiOrder::Sweep), vec![1, 2]);
        // One bend pair the other way (no 2-cycle) still wins outright.
        let (mut before, mut weight) = (BTreeSet::from([(1, 2)]), BTreeMap::new());
        add_sweep(&sc, &mut before, &mut weight);
        assert!(weight.is_empty() && before == BTreeSet::from([(1, 2)]));
    }

    /// The ERBS fold's prefix rule (par-draw phase A): from the first cut stretch in stretch
    /// order on, every later one counts as cut, also those a lane finished after the limit; the
    /// first stop is kept, the order of the kept ones too.
    #[test]
    fn erbs_fold_cuts_every_stretch_after_the_first_cut_one() {
        let res: Vec<Result<char, &str>> = vec![Ok('a'), Ok('b'), Err("limit"), Ok('c'), Err("cancel"), Ok('d')];
        let (kept, cut, stopped) = cut_prefix(res);
        assert_eq!(kept, vec![(0, 'a'), (1, 'b')]);
        assert_eq!(cut, 4);
        assert_eq!(stopped, Some("limit"));
        let (kept, cut, stopped) = cut_prefix::<char, &str>(vec![Ok('a'), Ok('b')]);
        assert_eq!((kept, cut, stopped), (vec![(0, 'a'), (1, 'b')], 0, None));
        let (kept, cut, stopped) = cut_prefix::<char, &str>(vec![Err("limit"), Ok('a')]);
        assert_eq!((kept, cut, stopped), (vec![], 2, Some("limit")));
    }

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2 { x: x * 1e6, y: y * 1e6 }
    }

    /// The ERBS from start to end with `ls` left and `rs` right of it (the band straight).
    fn path_of(s: Vec2, e: Vec2, ls: &[Vec2], rs: &[Vec2]) -> Result<Vec<Vec2>, String> {
        let mut pp = Points::new(s, e, 0.2e6);
        for &p in ls {
            pp.add(p, true, None, 0.2e6);
        }
        for &p in rs {
            pp.add(p, false, None, 0.2e6);
        }
        pp.frame(&[s, e]);
        let rough = rough_path(&[s, e], &pp);
        let por = sleeve(&pp, &rough)?;
        let mut ports = vec![(s, s)];
        ports.extend(por.iter().map(|&(l, r)| (pp.pts[l], pp.pts[r])));
        ports.push((e, e));
        let p = simplify(&pull(&ports).into_iter().map(|c| c.0).collect::<Vec<_>>(), 0.5);
        // Every point on its own side of the path (or on it).
        for (&x, left) in ls.iter().map(|x| (x, true)).chain(rs.iter().map(|x| (x, false))) {
            let (l, d) = band_side(&p, x);
            assert!(l == left || d < 2.0, "{x:?} on the wrong side of {p:?}");
        }
        Ok(p)
    }

    /// The path of `band` among labelled points (`2` left, `3` right) with their detours.
    fn path_band(band: &[Vec2], pts: &[(Vec2, u8, Detour)]) -> Result<Vec<Vec2>, String> {
        let (s, e) = (band[0], band[band.len() - 1]);
        let mut pp = Points::new(s, e, 0.2e6);
        for &(p, lab, det) in pts {
            pp.add_at(p, lab, None, 0.2e6, det);
        }
        pp.frame(band);
        let rough = rough_path(band, &pp);
        let por = sleeve(&pp, &rough)?;
        let mut ports = vec![(s, s)];
        ports.extend(por.iter().map(|&(l, r)| (pp.pts[l], pp.pts[r])));
        ports.push((e, e));
        Ok(simplify(&pull(&ports).into_iter().map(|c| c.0).collect::<Vec<_>>(), 0.5))
    }

    /// Distance in `norm` from `c` to the segment `a b` (ternary search: the norm is convex along
    /// the segment). Test helper.
    fn norm_seg_dist(norm: Norm, c: Vec2, a: Vec2, b: Vec2) -> f64 {
        let f = |t: f64| norm.len(a + (b - a) * t - c);
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..200 {
            let (m1, m2) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
            if f(m1) <= f(m2) {
                hi = m2;
            } else {
                lo = m1;
            }
        }
        f(lo).min(f(0.0)).min(f(1.0))
    }

    /// TW2 addendum A: the chain tip A, corner points, tip B never comes closer to the vertex
    /// than the tip radius, in both norms, for sectors of 5 to 175 degrees either way round. Every
    /// point lies strictly inside the sector that holds the band's direction. Without the points
    /// the chord between the tips sags `rho (1 - cos(alpha / 2))` (checked, so the test sees the bug).
    #[test]
    fn corner_points_keep_the_tip_radius_along_the_chain() {
        let c = v(3.0, -2.0);
        let rho = 0.775e6;
        let dir = |deg: f64| Vec2 { x: deg.to_radians().cos(), y: deg.to_radians().sin() };
        for norm in [Norm::Euclid, Norm::Octagonal] {
            for a0 in [0.0, 13.0, 21.4, 90.0, 200.0] {
                for sweep in [5.0, 22.5, 45.0, 68.6, 90.0, 120.0, 175.0, -30.0, -68.6, -150.0] {
                    let (ua, ub, um) = (dir(a0), dir(a0 + sweep), dir(a0 + 0.5 * sweep));
                    // the tips at the norm's radius on their cut directions
                    let (ta, tb) = (c + ua * (rho / norm.len(ua)), c + ub * (rho / norm.len(ub)));
                    let pts = corner_points(c, ua * 7.0, ub * 3.0, um, rho, norm, 22.5);
                    let mut chain = vec![ta];
                    chain.extend(pts.iter().copied());
                    chain.push(tb);
                    let d = chain.windows(2).map(|w| norm_seg_dist(norm, c, w[0], w[1])).fold(f64::INFINITY, f64::min);
                    assert!(d >= rho - 1.0, "{norm:?} a0 {a0} sweep {sweep}: chain {:.1} nm inside the radius: {:?}", rho - d, chain.iter().map(|p| ((p.x - c.x) / 1e6, (p.y - c.y) / 1e6)).collect::<Vec<_>>());
                    for &p in &pts {
                        let s = (p - c).y.atan2((p - c).x).to_degrees();
                        let rel = (s - a0).rem_euclid(360.0);
                        let ok = if sweep > 0.0 { rel > 0.0 && rel < sweep } else { rel > 360.0 + sweep && rel < 360.0 };
                        assert!(ok, "{norm:?} a0 {a0} sweep {sweep}: point at {s:.2} deg outside the sector");
                    }
                    let chord = norm_seg_dist(norm, c, ta, tb);
                    if norm == Norm::Euclid && sweep.abs() >= 22.5 {
                        assert!(rho - chord > 0.01 * rho, "a0 {a0} sweep {sweep}: the bare chord does not sag ({chord})");
                        assert!(!pts.is_empty());
                    }
                }
            }
        }
        // the extra length over the arc is about d^2 / 12 of it (d <= 22.5 deg: < 1.3 %)
        let (ua, ub) = (dir(21.4), dir(90.0));
        let pts = corner_points(c, ua, ub, dir(50.0), rho, Norm::Euclid, 22.5);
        let mut chain = vec![c + ua * rho];
        chain.extend(pts);
        chain.push(c + ub * rho);
        let len: f64 = chain.windows(2).map(|w| (w[1] - w[0]).len()).sum();
        let arc = rho * 68.6f64.to_radians();
        assert!(len > arc && len < arc * 1.013, "length {len} vs arc {arc}");
        // a half turn or more, or nothing to sweep: no points
        assert!(corner_points(c, dir(0.0), dir(180.0), dir(90.0), rho, Norm::Euclid, 22.5).is_empty());
        assert!(corner_points(c, dir(10.0), dir(10.0), dir(10.0), rho, Norm::Euclid, 22.5).is_empty());
    }

    /// TW2 addendum A on the funnel: a band passing a vertex across two of its cuts 68.6 degrees
    /// apart, its spoke tips there at the stack radius 0.775 mm (an inner wire runs round the
    /// vertex): with the corner points the path keeps >= 0.775 mm - 1 nm from the vertex along
    /// its whole polyline; with the tips alone it takes the chord, 0.135 mm closer
    /// (serpentine_bundle smooth, M2 on main 27c36203).
    #[test]
    fn passed_corner_path_keeps_the_stack_radius() {
        let c = v(10.0, 0.0);
        let rho = 0.775e6;
        let dir = |deg: f64| Vec2 { x: deg.to_radians().cos(), y: deg.to_radians().sin() };
        // the band runs left to right just above the vertex: the vertex is right of it (label 3)
        let band = [v(4.0, 0.3), v(16.0, 0.3)];
        let (ua, ub) = (dir(124.3), dir(55.7));
        let (ta, tb) = (c + ua * rho, c + ub * rho);
        let xa = Vec2 { x: c.x - 0.3e6 / 124.3f64.to_radians().tan().abs(), y: 0.3e6 };
        let xb = Vec2 { x: c.x + 0.3e6 / 55.7f64.to_radians().tan(), y: 0.3e6 };
        let tips = [(ta, 3u8, Detour::From(xa)), (tb, 3u8, Detour::From(xb))];
        let bare = path_band(&band, &tips).unwrap();
        let mut pts: Vec<(Vec2, u8, Detour)> = tips.to_vec();
        for p in corner_points(c, ua, ub, dir(90.0), rho, Norm::Euclid, 22.5) {
            pts.push((p, 3, Detour::Auto));
        }
        let full = path_band(&band, &pts).unwrap();
        let dmin = |p: &[Vec2]| p.windows(2).map(|w| norm_seg_dist(Norm::Euclid, c, w[0], w[1])).fold(f64::INFINITY, f64::min);
        assert!(dmin(&full) >= rho - 1.0, "with corner points: {:.1} nm inside, path {full:?}", rho - dmin(&full));
        let sag = rho * (1.0 - (0.5 * 68.6f64.to_radians()).cos());
        assert!(rho - dmin(&bare) > 0.9 * sag, "tips alone: the chord should sag ~{sag:.0} nm, got {:.0} ({bare:?})", rho - dmin(&bare));
    }

    /// TW2 selector: bands without a conflict are kept; a conflict pair keeps the better-ranked
    /// band; `Tier` keeps a tier-2 band against two tier-3 bands, `Count` keeps the two.
    #[test]
    fn keep_bands_tier_count_and_rank() {
        // 0 alone, 1-2 a pair (2 ranks better), 3 (tier 2) against 4 and 5 (tier 3, no conflict between them)
        let keys = [(3, 0), (3, 5), (3, 1), (2, 9), (3, 2), (3, 3)];
        let edges = [(1, 2), (3, 4), (3, 5)];
        let t = keep_bands(&keys, &edges, KeepMode::Tier, KEEP_EXACT_CAP);
        assert_eq!(t.keep, vec![true, false, true, true, false, false]);
        assert_eq!((t.exact, t.greedy), (2, 0));
        let c = keep_bands(&keys, &edges, KeepMode::Count, KEEP_EXACT_CAP);
        assert_eq!(c.keep, vec![true, false, true, false, true, true]);
        // no conflicts: everything kept, nothing solved
        let n = keep_bands(&keys, &[], KeepMode::Tier, KEEP_EXACT_CAP);
        assert_eq!((n.keep, n.exact, n.greedy), (vec![true; 6], 0, 0));
    }

    /// The exact selector against brute force over all subsets (random graphs of up to 12 bands,
    /// both modes), every kept set independent, and the result independent of the input order
    /// (the bands permuted, keys and edges with them).
    #[test]
    fn keep_bands_exact_matches_brute_force_and_ignores_input_order() {
        use rand::{Rng, SeedableRng};
        let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(7);
        for case in 0..400 {
            let n = rng.gen_range(1..=12);
            let keys: Vec<(u8, usize)> = (0..n).map(|i| (rng.gen_range(2..=3u8), (i * 7919 + case) % 1000)).collect();
            let mut edges = Vec::new();
            for a in 0..n {
                for b in a + 1..n {
                    if rng.gen_bool(0.3) {
                        edges.push((a, b));
                    }
                }
            }
            for mode in [KeepMode::Tier, KeepMode::Count] {
                let got = keep_bands(&keys, &edges, mode, KEEP_EXACT_CAP);
                for &(a, b) in &edges {
                    assert!(!(got.keep[a] && got.keep[b]), "case {case}: {a}-{b} both kept");
                }
                // brute force per component: the best independent set by the same score
                let isolated: Vec<bool> = (0..n).map(|i| !edges.iter().any(|&(a, b)| a == i || b == i)).collect();
                let mut comps: Vec<Vec<usize>> = Vec::new();
                let mut seen = vec![false; n];
                for s in 0..n {
                    if seen[s] || isolated[s] {
                        continue;
                    }
                    let mut c = vec![s];
                    seen[s] = true;
                    let mut k = 0;
                    while k < c.len() {
                        for &(a, b) in &edges {
                            for (x, y) in [(a, b), (b, a)] {
                                if x == c[k] && !seen[y] {
                                    seen[y] = true;
                                    c.push(y);
                                }
                            }
                        }
                        k += 1;
                    }
                    c.sort_by_key(|&i| (keys[i], i));
                    comps.push(c);
                }
                for c in &comps {
                    let mut best: Scored = None;
                    for m in 0u32..(1 << c.len()) {
                        let sel: Vec<bool> = (0..c.len()).map(|k| m >> k & 1 == 1).collect();
                        let ok = edges.iter().all(|&(a, b)| {
                            let (pa, pb) = (c.iter().position(|&x| x == a), c.iter().position(|&x| x == b));
                            !matches!((pa, pb), (Some(x), Some(y)) if sel[x] && sel[y])
                        });
                        if ok {
                            let sc = keep_score(c, &keys, &sel, mode);
                            if best.as_ref().is_none_or(|b| sc > b.0) {
                                best = Some((sc, sel));
                            }
                        }
                    }
                    let want = best.unwrap().1;
                    let have: Vec<bool> = c.iter().map(|&i| got.keep[i]).collect();
                    assert_eq!(have, want, "case {case} {mode:?}: component {c:?}");
                }
                assert!(isolated.iter().enumerate().all(|(i, &iso)| !iso || got.keep[i]));
                // input order: reverse the band ids
                let perm: Vec<usize> = (0..n).rev().collect();
                let pk: Vec<(u8, usize)> = perm.iter().map(|&i| keys[i]).collect();
                let inv = |i: usize| n - 1 - i;
                let pe: Vec<(usize, usize)> = edges.iter().map(|&(a, b)| (inv(a), inv(b))).collect();
                let pg = keep_bands(&pk, &pe, mode, KEEP_EXACT_CAP);
                for i in 0..n {
                    assert_eq!(pg.keep[inv(i)], got.keep[i], "case {case} {mode:?}: order changed band {i}");
                }
            }
        }
    }

    /// Above the cap the selector is greedy: still independent, still order-free, counted.
    /// A path of 6 bands with cap 4 keeps the 3 alternate bands starting at the end with the fewest
    /// open neighbours.
    #[test]
    fn keep_bands_greedy_above_the_cap() {
        let keys: Vec<(u8, usize)> = (0..6).map(|i| (3, i)).collect();
        let edges: Vec<(usize, usize)> = (0..5).map(|i| (i, i + 1)).collect();
        let g = keep_bands(&keys, &edges, KeepMode::Count, 4);
        assert_eq!((g.exact, g.greedy), (0, 1));
        assert_eq!(g.keep, vec![true, false, true, false, true, false]);
        let e = keep_bands(&keys, &edges, KeepMode::Count, 6);
        assert_eq!((e.exact, e.greedy), (1, 0));
        assert_eq!(e.keep, vec![true, false, true, false, true, false]);
        // tier greedy: the tier-2 middle band first, then the tier-3 ones it leaves open
        let keys2 = [(3, 0), (3, 1), (2, 2), (3, 3), (3, 4)];
        let edges2 = [(0, 1), (1, 2), (2, 3), (3, 4)];
        let t = keep_bands(&keys2, &edges2, KeepMode::Tier, 2);
        assert_eq!(t.keep, vec![true, false, true, false, true]);
    }

    /// TW2 addendum A, lead condition: a wrap's arc samples (global directions of the
    /// circumscribed polygon inside the wrap's wedge, step 1b) keep the path at the stack radius
    /// along its whole polyline, also where the band's legs are steep or nearly straight (the
    /// tangent points near a wedge end).
    #[test]
    fn wrap_arc_path_keeps_the_stack_radius() {
        let c = v(10.0, 0.0);
        let rho = 0.775e6;
        let (dirs, grow) = norm_dirs(Norm::Euclid, 22.5);
        for (l0, l1) in [(1.0, 1.0), (3.0, 0.2), (0.05, 0.05), (8.0, 8.0), (0.3, 6.0)] {
            // the band wraps the vertex from above: the vertex lies right of it (label 3)
            let band = [v(0.0, l0), c, v(20.0, l1)];
            let mut pts: Vec<(Vec2, u8, Detour)> = Vec::new();
            for &u in &dirs {
                if wedge_share(band[1] - band[0], band[2] - band[1], false, u).is_some() {
                    pts.push((c + u * (rho * grow), 3, Detour::From(c)));
                }
            }
            let path = path_band(&band, &pts).unwrap();
            let d = path.windows(2).map(|w| norm_seg_dist(Norm::Euclid, c, w[0], w[1])).fold(f64::INFINITY, f64::min);
            assert!(d >= rho - 1.0, "legs {l0} / {l1}: {:.1} nm inside the stack radius, path {path:?}", rho - d);
        }
    }

    /// A detour from the band's start (a tip whose spoke the band crosses at its first point):
    /// the rough path's loop leaves from a vertex of the triangulation, the walk picks the face
    /// of that vertex's star the loop enters, and the path goes round the point.
    #[test]
    fn detour_from_the_start_vertex() {
        let (s, e) = (v(0.0, 0.0), v(10.0, 0.0));
        let p = path_band(&[s, e], &[(v(0.5, -1.0), 2, Detour::From(s)), (v(5.0, 1.0), 2, Detour::Never)]).unwrap();
        assert_eq!(p, vec![s, v(0.5, -1.0), e]);
    }

    /// The band runs through an obstacle point (a tie of the walk's side test): the point's own
    /// label decides its side.
    #[test]
    fn band_through_a_point_takes_its_label() {
        let band = [v(0.0, -0.5), v(1.0, 0.0), v(2.0, -0.5)];
        let x = v(1.0, 0.0);
        let right = path_band(&band, &[(x, 3, Detour::Never)]).unwrap();
        assert_eq!(right, band.to_vec(), "kept on the right: the path bends over it");
        let left = path_band(&band, &[(x, 2, Detour::Never)]).unwrap();
        assert_eq!(left, vec![band[0], band[2]], "kept on the left: straight under it");
    }

    /// Obstacles on their own sides of a straight band: the path is the band.
    #[test]
    fn sleeve_straight() {
        let ls: Vec<Vec2> = (1..10).map(|k| v(k as f64, 1.0)).collect();
        let rs: Vec<Vec2> = (1..10).map(|k| v(k as f64, -1.0)).collect();
        let p = path_of(v(0.0, 0.0), v(10.0, 0.0), &ls, &rs).unwrap();
        assert_eq!(p, vec![v(0.0, 0.0), v(10.0, 0.0)]);
    }

    /// A left point on the band's right (a spoke tip the band crosses): the path goes round it,
    /// bending at the point and turning toward it, and nowhere else.
    #[test]
    fn sleeve_pushes_round_a_tip() {
        let mut ls: Vec<Vec2> = (1..10).map(|k| v(k as f64, 2.0)).collect();
        ls.push(v(5.0, -0.5));
        let rs: Vec<Vec2> = (1..10).map(|k| v(k as f64, -2.0)).collect();
        let p = path_of(v(0.0, 0.0), v(10.0, 0.0), &ls, &rs).unwrap();
        assert_eq!(p, vec![v(0.0, 0.0), v(5.0, -0.5), v(10.0, 0.0)]);
    }

    /// Crossing cuts whose portals all hold the straight line (eprom stretch 2's fan: cuts that
    /// meet inside both portals): no order to solve, the path is straight. The old gate order
    /// zigzagged here (11.06 vs 9.15 mm).
    #[test]
    fn crossing_portals_give_the_straight_path() {
        let mut ls = Vec::new();
        let mut rs = Vec::new();
        for k in 0..12 {
            let x = 1.0 + 0.7 * k as f64;
            // Two cuts crossing at (x, 0): tips at +-0.3 .. 0.6 off the line, alternately slanted.
            ls.push(v(x - 0.4, 0.3 + 0.03 * k as f64));
            rs.push(v(x + 0.4, -0.3 - 0.02 * k as f64));
            ls.push(v(x + 0.4, 0.35));
            rs.push(v(x - 0.4, -0.35 - 0.01 * k as f64));
        }
        let p = path_of(v(0.0, 0.0), v(10.0, 0.0), &ls, &rs).unwrap();
        assert_eq!(p, vec![v(0.0, 0.0), v(10.0, 0.0)]);
    }

    /// Round h: a loop's two legs see a point on its segment on the same side (the way back is
    /// the way out reversed). The old thin loop's legs passed a point at 15 % of the leg 0.75 nm
    /// and 0.375 nm off: the first beyond the walk's 0.5 nm tie, the second inside it (taking the
    /// label), so the loop enclosed the point.
    #[test]
    fn loop_legs_agree_on_a_point_near_the_base() {
        let (s, e) = (v(0.0, 0.0), v(10.0, 0.0));
        let x = v(5.0, 0.0);
        let p = path_band(&[s, e], &[(v(5.0, -1.0), 2, Detour::From(x)), (v(5.0, -0.15), 2, Detour::From(x))]).unwrap();
        assert_eq!(p, vec![s, v(5.0, -1.0), e]);
    }

    /// Round h rule 1's tie with a point of the other label on the leg: a right-labelled point
    /// q on the segment from the base to a pushed left-labelled point c counts as on c's label
    /// side of the leg (the out leg passes it on c's side), not by its own label. The lasso
    /// w (turn round c) w^-1 then depends on that side: the path goes round c first and then
    /// keeps q on its right ([s, c, q, e]); by q's own label the leg would pass q on the other
    /// side and the path would touch q first ([s, q, c, e]), a different class.
    #[test]
    fn loop_leg_point_of_the_other_label_takes_the_loop_side() {
        let (s, e) = (v(0.0, 0.0), v(10.0, 0.0));
        let x = v(5.0, 0.0);
        let (c, q) = (v(5.0, -1.0), v(5.0, -0.5));
        let p = path_band(&[s, e], &[(c, 2, Detour::From(x)), (q, 3, Detour::Never)]).unwrap();
        assert_eq!(p, vec![s, c, q, e]);
    }

    /// Round h: many loops deep into a field of pushed points (esp st 38: 1029 tips round a pad,
    /// the unreduced walk longer than the old cap of 8 (faces + rough) + 64 steps). Each
    /// straight piece is capped by the face count; the path goes round the outermost points and
    /// leaves every point on its left.
    #[test]
    fn many_deep_loops_walk_to_the_end() {
        let (s, e) = (v(0.0, 0.0), v(10.0, 0.0));
        let x = v(5.0, 0.0);
        let mut pts = Vec::new();
        for r in 0..60 {
            let a = std::f64::consts::PI * (0.1 + 0.8 * r as f64 / 59.0);
            for k in 1..=60 {
                let d = 0.05 * k as f64;
                pts.push((v(5.0 + d * a.cos(), -d * a.sin()), 2u8, Detour::From(x)));
            }
        }
        let p = path_band(&[s, e], &pts).unwrap();
        for &(q, _, _) in &pts {
            let (l, d) = band_side(&p, q);
            assert!(l || d < 2.0, "{q:?} right of the path {p:?}");
        }
        assert!(poly_len(&p) < 20e6, "{p:?}");
    }

    /// Round h: loops at one band vertex, their arclengths one rounding apart, go in angle order
    /// from one base.
    #[test]
    fn same_base_loops_in_angle_order() {
        let x = v(1.0, 1.0);
        let s1: f64 = 1.0e6;
        let s0 = f64::from_bits(s1.to_bits() - 1);
        let mut det = vec![(s0, 1.0, 7, x + Vec2 { x: 0.1, y: 0.0 }), (s1, 0.5, 8, x), (s1, 2.0, 9, x)];
        same_base(&mut det);
        assert_eq!(det.iter().map(|d| d.2).collect::<Vec<_>>(), vec![8, 7, 9]);
        assert!(det.iter().all(|d| d.0 == s0 && d.3 == x + Vec2 { x: 0.1, y: 0.0 }), "{det:?}");
    }

    /// The path of `band` among candidates `(point, left, detour, spoke root)` after
    /// [`settle_pushes`].
    fn path_settled(band: &[Vec2], cs: &[(Vec2, bool, Detour, Vec2)]) -> (Vec<Vec2>, usize) {
        path_settled_by(band, cs).0
    }

    /// [`path_settled`] with the gates settle 1 settled (candidate `i` has gate `i`) and the
    /// number left out.
    fn path_settled_by(band: &[Vec2], cs: &[(Vec2, bool, Detour, Vec2)]) -> ((Vec<Vec2>, usize), Vec<usize>, usize) {
        let mut cand: Vec<(Vec2, bool, usize, f64, Detour, Vec2)> = cs.iter().enumerate().map(|(i, &(p, l, d, r))| (p, l, i, 0.2e6, d, r)).collect();
        let (mut settled, out) = settle_pushes(band, &mut cand);
        settled.sort();
        let pts: Vec<(Vec2, u8, Detour)> = cand.iter().map(|c| (c.0, if c.1 { 2 } else { 3 }, c.4)).collect();
        ((path_band(band, &pts).unwrap(), cand.len()), settled, out)
    }

    /// Round h, settle 1: two pushes of opposite labels whose spokes cross (each asks for the
    /// path beyond its tip on the other's side, the room over-full): neither pushes, both are
    /// left out, the band stays. Pushed, the path zigzags between the two tips.
    #[test]
    fn opposite_pushes_with_crossing_spokes_settle() {
        let (s, e) = (v(0.0, 0.0), v(10.0, 0.0));
        let x = v(5.0, 0.0);
        let a = (v(5.0, -0.5), true, Detour::From(x), v(5.2, 0.5));
        let b = (v(5.0, 0.5), false, Detour::From(x), v(5.2, -0.5));
        let ((p, n), settled, out) = path_settled_by(&[s, e], &[a, b]);
        assert_eq!((p, n), (vec![s, e], 0));
        // both gates reported settled (their violations predicted, check_layer), both left out
        assert_eq!((settled, out), (vec![0, 1], 2));
        // spokes apart (b's root beyond a's tip): both push, the path goes round both
        let b2 = (v(7.0, 0.5), false, Detour::From(v(7.0, 0.0)), v(7.0, -0.5));
        let (p, n) = path_settled(&[s, e], &[a, b2]);
        assert_eq!((p, n), (vec![s, v(5.0, -0.5), v(7.0, 0.5), e], 2));
        // The same with Auto pushes (grown points on the other side of the band than their
        // feature): pushed means on the wrong side, so the two settle as well.
        let aa = (v(5.0, -0.5), true, Detour::Auto, v(5.2, 0.5));
        let ba = (v(5.0, 0.5), false, Detour::Auto, v(5.2, -0.5));
        let ((p, n), settled, out) = path_settled_by(&[s, e], &[aa, ba]);
        assert_eq!((p, n, settled, out), (vec![s, e], 0, vec![0, 1], 2));
        // erbs-spikes M3: an Auto point on its own side pushes nothing, but it is kept, and its
        // spoke crosses the pushed one of the other label: the same contradiction. The pushed tip
        // settles (it is then on the wrong side and left out), the kept point stays, the band
        // stays. (Main kept the push: the path crossed the kept point's spoke, an unpredicted gap.)
        // Reversed on purpose: two crossing spokes of opposite labels cannot both be kept by any
        // path (Dayan 1997, PDF p. 33, printed p. 22), whether both push or one is kept.
        let c = (v(5.3, -0.6), false, Detour::Auto, v(4.9, -0.2));
        let ((p, n), settled, out) = path_settled_by(&[s, e], &[a, c]);
        assert_eq!((p, n, settled, out), (vec![s, e], 1, vec![0], 1));
    }

    #[test]
    fn crossing_spokes_share_a_passed_cell() {
        // Every properly crossing pair of segments (random, incl. axis-parallel and through cell
        // corners) has a cell both pass: the grid in settle_pushes misses no crossing.
        let mut r: u64 = 0x9e3779b97f4a7c15;
        let mut f = || {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            ((r >> 11) as f64 / (1u64 << 53) as f64) * 1.0e6 - 0.5e6
        };
        let cell = 0.1e6;
        let q = |v: f64| (v / cell).round() * cell;
        let mut n = 0;
        for k in 0..4000 {
            let mut s = [Vec2 { x: f(), y: f() }, Vec2 { x: f(), y: f() }, Vec2 { x: f(), y: f() }, Vec2 { x: f(), y: f() }];
            if k % 4 == 1 {
                s[1].y = s[0].y;
            }
            if k % 4 >= 2 {
                for p in s.iter_mut() {
                    *p = Vec2 { x: q(p.x), y: q(p.y) };
                }
            }
            if k % 4 == 3 {
                s[3].y = s[2].y;
            }
            if !seg_cross(s[0], s[1], s[2], s[3]) {
                continue;
            }
            n += 1;
            let a: BTreeSet<_> = seg_cells(s[0], s[1], cell).into_iter().collect();
            assert!(seg_cells(s[2], s[3], cell).iter().any(|c| a.contains(c)), "{s:?}");
        }
        assert!(n > 500, "{n}");
    }

    /// Round h, settle 2: a point that does not push and lies on the other side of the band than
    /// its label (a squeezed feature's tip) is no obstacle; kept, the path hooks round it to keep
    /// it on the band's side while it goes round the pushed tip beyond it.
    #[test]
    fn unpushed_wrong_side_point_is_no_obstacle() {
        let (s, e) = (v(0.0, 0.0), v(10.0, 0.0));
        let x = v(5.0, 0.0);
        let p1 = (v(5.0, -1.0), true, Detour::From(x), v(5.0, 1.0));
        let q = (v(5.3, -0.3), true, Detour::Never, v(5.3, 1.0));
        let (p, n) = path_settled(&[s, e], &[p1, q]);
        assert_eq!((p, n), (vec![s, v(5.0, -1.0), e], 1));
        // on its own side it stays an obstacle
        let q2 = (v(5.3, 0.3), true, Detour::Never, v(5.3, 1.0));
        let (_, n) = path_settled(&[s, e], &[p1, q2]);
        assert_eq!(n, 2);
    }

    /// Two points to go round on one ray from the band (a spoke tip on an arc sample's ray), the
    /// nearer added first: the path goes round the farther one only, once.
    #[test]
    fn collinear_detours_far_first() {
        let ls = vec![v(5.0, -0.5), v(5.0, -1.0)];
        let p = path_of(v(0.0, 0.0), v(10.0, 0.0), &ls, &[]).unwrap();
        assert_eq!(p, vec![v(0.0, 0.0), v(5.0, -1.0), v(10.0, 0.0)]);
    }

    /// The largest turn (degrees) at an interior corner of `p`.
    fn max_turn(p: &[Vec2]) -> f64 {
        p.windows(3).map(|w| {
            let (a, b) = (w[1] - w[0], w[2] - w[1]);
            a.cross(b).atan2(a.dot(b)).abs().to_degrees()
        })
        .fold(0.0, f64::max)
    }

    /// erbs-spikes M1: two detours from one base (a band corner) on nearly one ray, the nearer
    /// one 10 nm off the farther one's leg on the backward side, beyond the sleeve walk's tie
    /// (`ON`): the angle order (the nearer first) stands, and the path goes round the farther tip
    /// only. Taken as one ray (main: within 2 MERGE), the far one first, the walk passes the
    /// near one on the side that order did not assume: the path winds round it, out and back.
    #[test]
    fn near_ray_detours_keep_the_angle_order() {
        let (s, x, e) = (v(0.0, 0.0), v(5.0, 0.0), v(10.0, 2.0));
        let u = v(0.1, -1.0) * (1.0 / v(0.1, -1.0).len());
        let back = Vec2 { x: u.y, y: -u.x };
        assert!(back.x < 0.0);
        let far = x + u * 1.0e6;
        let near = x + u * 0.5e6 + back * 10.0;
        let p = path_band(&[s, x, e], &[(far, 2, Detour::From(x)), (near, 2, Detour::From(x))]).unwrap();
        assert!(max_turn(&p) < 150.0, "spike: {p:?}");
        assert_eq!(p, vec![s, far, e]);
    }

    /// erbs-spikes M2: a spoke tip whose crossing lies beyond it (a `From` detour) but that already
    /// lies on its label side (a sided via's label, a wrap tip): no loop, the band stays and the
    /// tip stays an obstacle. Looped (main), the path winds once round it: out to it and back.
    #[test]
    fn from_tip_on_its_own_side_does_not_loop() {
        let (s, e, x) = (v(0.0, 0.0), v(10.0, 0.0), v(5.0, 0.0));
        let t = (v(5.0, 0.3), true, Detour::From(x), v(5.0, -0.5));
        let ((p, n), settled, out) = path_settled_by(&[s, e], &[t]);
        assert!(max_turn(&p) < 150.0, "spike: {p:?}");
        assert_eq!((p, n, settled, out), (vec![s, e], 1, vec![], 0));
    }

    /// erbs-spikes M3: a row of pushed tips (left label, below the band) between kept points of
    /// the other label (right, on their side), each pushed spoke crossing a kept spoke: no path
    /// keeps both, the pushes settle and the band stays. Kept (main), the path zigzags between the
    /// two rows, turning back by more than 150 degrees at each tip.
    #[test]
    fn pushes_crossing_kept_spokes_settle() {
        let (s, e) = (v(0.0, 0.0), v(10.0, 0.0));
        let mut cs = Vec::new();
        for k in 0..3 {
            let xk = 4.0 + 0.04 * k as f64;
            cs.push((v(xk, -0.3), false, Detour::Never, v(xk + 0.46, -1.0)));
        }
        for k in 0..2 {
            let xk = 4.02 + 0.04 * k as f64;
            let root = v(xk + 1.98, 0.5);
            cs.push((v(xk, -0.6), true, Detour::From(v(xk + 1.08, 0.0)), root));
        }
        for i in 3..5 {
            assert!((0..3).any(|j| seg_cross(cs[i].3, cs[i].0, cs[j].3, cs[j].0)), "test geometry: spoke {i} crosses no kept spoke");
        }
        let ((p, n), settled, out) = path_settled_by(&[s, e], &cs);
        assert!(max_turn(&p) < 150.0, "spike: {p:?}");
        assert_eq!((p, n, settled, out), (vec![s, e], 3, vec![3, 4], 2));
    }

    /// erbs-spikes M3: a point of the other label that does not push and lies on the wrong side is
    /// not kept (rule 2 leaves it out): its crossing spoke settles nothing, the push stays.
    #[test]
    fn unkept_opposite_spoke_does_not_settle() {
        let (s, e) = (v(0.0, 0.0), v(10.0, 0.0));
        let a = (v(5.0, -0.5), true, Detour::From(v(5.0, 0.0)), v(5.2, 0.5));
        let w = (v(5.4, 0.3), false, Detour::Never, v(4.9, 0.3));
        assert!(seg_cross(a.3, a.0, w.3, w.0));
        let ((p, n), settled, out) = path_settled_by(&[s, e], &[a, w]);
        assert_eq!((p, n, settled, out), (vec![s, v(5.0, -0.5), e], 1, vec![], 1));
    }

    /// Points closer than MERGE are one obstacle.
    #[test]
    fn near_points_merge() {
        let mut pp = Points::new(v(0.0, 0.0), v(1.0, 0.0), 1.0);
        pp.add(v(0.5, 0.1), true, None, 1.0);
        pp.add(Vec2 { x: 0.5e6 + 5.0, y: 0.1e6 - 3.0 }, true, None, 1.0);
        assert_eq!(pp.pts.len(), 3);
    }

    /// A tip the band only touches (the with_dropped counter-example class: touch vs crossing):
    /// a left point on the straight band adds no length and no bend.
    #[test]
    fn touched_tip_is_no_detour() {
        let ls = vec![v(3.0, 0.0), v(6.0, 1.0)];
        let rs = vec![v(4.0, -1.0), v(7.0, -1.0)];
        let p = path_of(v(0.0, 0.0), v(10.0, 0.0), &ls, &rs).unwrap();
        assert!((poly_len(&p) - 10e6).abs() < 1.0, "{p:?}");
    }

    /// Points on the wrong side far from the band, on both sides (spoke tips that push): the
    /// path goes round each, in band order, and bends only at them.
    #[test]
    fn pushed_both_ways() {
        let ls = vec![v(3.0, -1.0)];
        let rs = vec![v(7.0, 1.0)];
        let p = path_of(v(0.0, 0.0), v(10.0, 0.0), &ls, &rs).unwrap();
        assert_eq!(p, vec![v(0.0, 0.0), v(3.0, -1.0), v(7.0, 1.0), v(10.0, 0.0)]);
    }

    /// Coincident points of opposite sides are counted, the later one left out.
    #[test]
    fn conflicts_counted() {
        let mut pp = Points::new(v(0.0, 0.0), v(1.0, 0.0), 1.0);
        pp.add(v(0.5, 0.1), true, None, 1.0);
        pp.add(v(0.5, 0.1), false, None, 1.0);
        pp.add(v(0.5, 0.1), true, None, 1.0);
        assert_eq!((pp.conflicts, pp.pts.len()), (1, 3));
    }

    /// Sides against a bent band: the pieces, the inner and the outer side of a corner.
    #[test]
    fn band_sides() {
        let band = [v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0)];
        assert!(band_side(&band, v(5.0, 1.0)).0);
        assert!(!band_side(&band, v(5.0, -1.0)).0);
        assert!(band_side(&band, v(9.0, 1.0)).0, "inside the left turn");
        assert!(!band_side(&band, v(11.0, -1.0)).0, "outside the corner");
        assert!(!band_side(&band, v(11.0, 5.0)).0);
    }

    /// A band piece through a feature (the plan's accepted violation) runs through it; one that
    /// touches it, runs along a side or passes by does not.
    #[test]
    fn seg_through_feature() {
        let sq = [v(0.0, 0.0), v(1.0, 0.0), v(1.0, 1.0), v(0.0, 1.0)];
        assert!(seg_through(v(-1.0, 0.5), v(2.0, 0.5), &sq));
        assert!(seg_through(v(0.5, 0.5), v(0.6, 0.6), &sq), "a piece inside");
        assert!(seg_through(v(-1.0, -0.5), v(1.0, 1.5), &sq), "a diagonal through a corner region");
        assert!(!seg_through(v(-1.0, 0.0), v(2.0, 0.0), &sq), "along a side");
        assert!(!seg_through(v(-1.0, 1.0), v(1.0, 3.0), &sq), "touching a corner");
        assert!(!seg_through(v(-1.0, 2.0), v(2.0, 2.0), &sq), "past it");
        assert!(!seg_through(v(-1.0, 0.5), v(2.0, 0.5), &sq[..2]), "no area");
    }

    /// A band along a side of a square, its vertices wrapped: the square on the wrap's side is
    /// outside the band; on the other side the band passes its vertices on the inside.
    #[test]
    fn wrap_from_inside() {
        let sq = [v(0.0, -1.0), v(1.0, -1.0), v(1.0, 0.0), v(0.0, 0.0)];
        let band = [v(2.0, 0.0), v(1.0, 0.0), v(0.0, 0.0), v(-1.0, 0.0)];
        // Going west along y = 0 the square (below) is on the band's left.
        assert!(!wraps_inside(&band, &sq, true));
        assert!(wraps_inside(&band, &sq, false));
    }

    /// A convex feature grown by r in the octagonal norm: the hull of the vertex octagons, every
    /// point at least r from the feature, none farther than r / cos 22.5.
    #[test]
    fn grown_rectangle() {
        let (dirs, grow) = norm_dirs(Norm::Octagonal, 22.5);
        let poly = vec![v(0.0, 0.0), v(2.0, 0.0), v(2.0, 1.0), v(0.0, 1.0)];
        let g = grown(&poly, 0.3e6, &dirs, grow);
        assert!((8..=12).contains(&g.len()), "{g:?}");
        for x in &g {
            let d = poly_dist(*x, &poly);
            assert!(d >= 0.3e6 - 1.0 && d <= 0.3e6 / FRAC_PI_8.cos() + 1.0, "{d}");
        }
    }

    /// Round g rule 3: a grown point pushes only when the band crosses its spoke (from the
    /// feature vertex to the point), or touches it (a band through the vertex).
    #[test]
    fn spoke_crossed_only_between_point_and_feature() {
        let band = [v(0.0, 0.0), v(0.0, 6.0)];
        // a pad right of the band, its grown point left of it: crossed
        assert!(spoke_crossed(&band, v(-0.2, 3.0), v(0.2, 3.0)));
        // the band through the vertex: touched
        assert!(spoke_crossed(&band, v(-0.3, 3.0), v(0.0, 3.0)));
        // a point left of the band beside the start, its pad behind the start: not crossed
        assert!(!spoke_crossed(&band, v(-1.0, 0.1), v(-0.5, -0.3)));
        // both left of the band: not crossed
        assert!(!spoke_crossed(&band, v(-1.0, 3.0), v(-0.5, 3.0)));
        // past the band's end: not crossed
        assert!(!spoke_crossed(&band, v(0.3, 6.5), v(-0.3, 6.5)));
        // a polyline: the second piece crosses
        assert!(spoke_crossed(&[v(0.0, 0.0), v(2.0, 0.0), v(2.0, 2.0)], v(1.5, 1.0), v(2.5, 1.0)));
    }

    #[test]
    fn simplify_collinear() {
        let p = simplify(&[v(0.0, 0.0), v(1.0, 0.0), v(1.0, 0.0), v(2.0, 0.0), v(2.0, 1.0)], 0.5);
        assert_eq!(p, vec![v(0.0, 0.0), v(2.0, 0.0), v(2.0, 1.0)]);
    }
}
