//! Vias and branch points in the abstract (shopping list 5.4, roadmap P7 "via site check +
//! via-pair merge + force move on the topology"): three plan operators that run on the topology
//! and its layering, before anything is drawn. The drawing only realises what they decide.
//!
//! * **Via relocation** ([`relocate_vias`], `[vias] relocate`): every via of the plan gets a
//!   point of its free interval (the stretch of its wire between the two events whose layers
//!   differ, on the wire's taut path, so the length does not change) where the copper around it
//!   pushes equally: the largest clearance gap to the nearest copper (obstacles of other nets on
//!   every layer, other nets' wires, other vias, the board edge), ties broken by the least
//!   repulsion potential `Σ 1/gap`; the via's own pads push too, as copper, but are no rule (Dayan & Dai 1991, UCSC-CRL-91-40 pp. 2-3: a movable point
//!   moves along the combined force of fixed-force springs until it balances; p. 5 obstacles
//!   push, p. 6 multi-layer vias feel the copper of every layer they touch, p. 6 the force law is
//!   a choice; Luzin, Popov & Popov 2013 p. 3: "afterwards the via positions are corrected by a
//!   force algorithm"; TopoR 6.3 manual p. 179 "Shift vias"). Between two neighbours that is the
//!   point of equal clearance (pattern `via_force_relocate`). A via is never moved to a point
//!   with a clearance violation to other copper that its old site did not have (smaller gap
//!   below 0), so the predicted violations never rise. via-reloc-pack (root-causes action 7,
//!   docs/dev/design/via-reloc-pack.md): a site is priced in mm by the loop's factors (deficit,
//!   the overflow its traversal adds to the plan's packing, room by `via_squeeze`, and the wire
//!   length through it), so a move does not unpack the plan and pays for the length it adds.
//! * **Branch-point relocation** ([`relocate_junctions`], `[search] branch_relocate`): the
//!   junction of three arms goes to their Fermat point when every angle of the arm ends is below
//!   120 degrees (Weber point by the same force iteration, Dayan & Dai 1991 pp. 2-4; Popov &
//!   Popov EDN 2013: "the angle should not be less than 120 degrees between the segments
//!   converging at one vertex ... a force-based algorithm ... iteratively moves them to a point of
//!   equilibrium"), into the pad at an angle >= 120 degrees, and out of a pad where two arms
//!   meet there at less than 120 degrees (EDN 2013 fig. 13: "if the angle between a pair of
//!   segments incident to a vertex (terminal or additional) is less than 120 degrees, you can add
//!   a branch point"). The move is homotopic: the new arms keep their clearances to all other
//!   copper, else the point is drawn back towards the old one (Dayan & Dai 1991 p. 5).
//! * **Local via-pair minimisation** ([`pair_candidates`], `[vias] pair_min`): see the function.
//!
//! Units nm, math frame. Deterministic (index order, B-tree maps).

use super::pack::{static_free, Nb};
use super::state::{State, WireId};
use crate::geom::Vec2;
use std::collections::BTreeMap;

/// Repulsion of copper farther than this from a via is ignored in the potential (nm).
pub const POT_RANGE: f64 = 5.0e6;
/// Samples per via interval of the maximin search (then refined).
const SAMPLES: usize = 240;

/// The plan's path of one wire: its taut corners ([`State::taut_points`]) with their arc
/// lengths, and where the path crosses each pass's edge (arc length, per pass).
#[derive(Clone, Debug, Default)]
pub struct Track {
    pub pts: Vec<Vec2>,
    pub cum: Vec<f64>,
    /// Arc length of the crossing of pass `k` (non-decreasing).
    pub sig: Vec<f64>,
}

fn seg_point(p: Vec2, a: Vec2, b: Vec2) -> (f64, Vec2) {
    let e = b - a;
    let t = ((p - a).dot(e) / e.len2().max(1e-12)).clamp(0.0, 1.0);
    let q = a + e * t;
    ((p - q).len(), q)
}

/// Distance from `p` to the polyline `pts`.
pub fn dist_polyline(p: Vec2, pts: &[Vec2]) -> f64 {
    match pts.len() {
        0 => f64::INFINITY,
        1 => (p - pts[0]).len(),
        _ => pts.windows(2).map(|x| seg_point(p, x[0], x[1]).0).fold(f64::INFINITY, f64::min),
    }
}

/// Distance from `p` to the outline of `poly` (0 inside).
pub fn dist_poly(p: Vec2, poly: &[Vec2]) -> f64 {
    if super::state::point_in_poly(p, poly) {
        return 0.0;
    }
    let n = poly.len();
    (0..n).map(|i| seg_point(p, poly[i], poly[(i + 1) % n]).0).fold(f64::INFINITY, f64::min)
}

/// Least distance between segments `ab` and `cd`.
pub fn seg_seg(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> f64 {
    let cr = |o: Vec2, p: Vec2, q: Vec2| (p - o).cross(q - o);
    let (d1, d2, d3, d4) = (cr(c, d, a), cr(c, d, b), cr(a, b, c), cr(a, b, d));
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0)) && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0)) {
        return 0.0;
    }
    seg_point(a, c, d).0.min(seg_point(b, c, d).0).min(seg_point(c, a, b).0).min(seg_point(d, a, b).0)
}

impl Track {
    /// The track of wire `w`. O(passes x corners) worst case, O(passes + corners) typically.
    pub fn of(st: &State, w: WireId) -> Track {
        let pts = st.taut_points(w);
        let mut cum = vec![0.0; pts.len()];
        for i in 1..pts.len() {
            cum[i] = cum[i - 1] + (pts[i] - pts[i - 1]).len();
        }
        let wi = &st.wires[w];
        let mut sig = Vec::with_capacity(wi.passes.len());
        let mut j0 = 0usize;
        let mut last = 0.0f64;
        for &p in &wi.passes {
            let [vp, vq] = st.proj.edges[st.passes[p].edge];
            let (a, b) = (st.proj.pos[vp], st.proj.pos[vq]);
            // The first corner segment from j0 on that comes closest to the edge (a crossing or a
            // touch at a span end).
            let mut best: Option<(f64, usize, f64)> = None;
            for j in j0..pts.len().saturating_sub(1) {
                let d = seg_seg(pts[j], pts[j + 1], a, b);
                if best.is_none_or(|x| d < x.0 - 1.0) {
                    // Arc length of the point of segment j nearest the edge.
                    let (pj, pk) = (pts[j], pts[j + 1]);
                    let mut tb = 0.0;
                    let mut db = f64::INFINITY;
                    for s in 0..=16 {
                        let t = s as f64 / 16.0;
                        let q = pj + (pk - pj) * t;
                        let dq = seg_point(q, a, b).0;
                        if dq < db {
                            db = dq;
                            tb = t;
                        }
                    }
                    best = Some((d, j, cum[j] + tb * (pk - pj).len()));
                }
                if best.is_some_and(|x| x.0 <= 1.0) {
                    break;
                }
            }
            let s = best.map_or(last, |b| {
                j0 = b.1;
                b.2
            });
            last = s.max(last);
            sig.push(last);
        }
        Track { pts, cum, sig }
    }

    pub fn len(&self) -> f64 {
        self.cum.last().copied().unwrap_or(0.0)
    }

    pub fn is_empty(&self) -> bool {
        self.pts.is_empty()
    }

    /// The point at arc length `s`.
    pub fn at(&self, s: f64) -> Vec2 {
        if self.pts.len() < 2 {
            return self.pts.first().copied().unwrap_or(Vec2 { x: 0.0, y: 0.0 });
        }
        let s = s.clamp(0.0, self.len());
        let j = self.cum.partition_point(|&c| c <= s).clamp(1, self.pts.len() - 1);
        let (a, b) = (self.pts[j - 1], self.pts[j]);
        let l = self.cum[j] - self.cum[j - 1];
        if l <= 0.0 {
            return a;
        }
        a + (b - a) * ((s - self.cum[j - 1]) / l)
    }

    /// The traversal holding arc length `s`: the number of passes crossed before it.
    pub fn trav(&self, s: f64) -> usize {
        self.sig.partition_point(|&x| x < s)
    }

    /// Arc length of the event `(k, f)` (traversal `k`, fraction `f` of it).
    pub fn sigma(&self, k: usize, f: f64) -> f64 {
        let a = if k == 0 { 0.0 } else { self.sig.get(k - 1).copied().unwrap_or(self.len()) };
        let b = self.sig.get(k).copied().unwrap_or(self.len());
        a + (b - a) * f.clamp(0.0, 1.0)
    }
}

/// Length (nm) of wire `w`'s stretch from event `i` to event `j` (`i <= j`) measured where it
/// really meets the wires it crosses (5.8), on the plan's taut paths ([`Track`]): an event with a
/// crossing partner (`partner[k] = (w2, k2)`, `events` of every wire as
/// [`super::layers::LayerReport::events`]) sits at the intersection of `w`'s taut path with the
/// partner's that lies nearest the event's own arc position ([`Track::sigma`]); an event without
/// a partner, or paths that do not meet, sit at that arc position. Neither the event fraction nor
/// the pass-point polyline is a position: in a large triangle (no Steiner grid) two crossings
/// 1.2 mm apart measured 18 mm along the pass-point polyline. O(corners of `w` x corners of the partners).
pub fn crossing_stretch_len(st: &State, w: WireId, events: &[Vec<(usize, f64, i32)>], partner: &[Option<(WireId, usize)>], i: usize, j: usize) -> f64 {
    let ev = &events[w];
    if i > j || j >= ev.len() {
        return 0.0;
    }
    let me = Track::of(st, w);
    if me.pts.len() < 2 {
        return 0.0;
    }
    let pos = |e: usize| -> f64 {
        let s0 = me.sigma(ev[e].0, ev[e].1);
        let Some((w2, _)) = partner.get(e).copied().flatten() else { return s0 };
        let other = Track::of(st, w2);
        let mut best: Option<f64> = None;
        for a in 0..me.pts.len() - 1 {
            let (p, r) = (me.pts[a], me.pts[a + 1] - me.pts[a]);
            for c in 0..other.pts.len().saturating_sub(1) {
                let (q, s2) = (other.pts[c], other.pts[c + 1] - other.pts[c]);
                let den = r.cross(s2);
                if den.abs() < 1e-9 {
                    continue;
                }
                let (t, u) = ((q - p).cross(s2) / den, (q - p).cross(r) / den);
                if (-1e-9..=1.0 + 1e-9).contains(&t) && (-1e-9..=1.0 + 1e-9).contains(&u) {
                    let sx = me.cum[a] + t.clamp(0.0, 1.0) * r.len();
                    if best.is_none_or(|b| (sx - s0).abs() < (b - s0).abs()) {
                        best = Some(sx);
                    }
                }
            }
        }
        best.unwrap_or(s0)
    };
    (pos(j) - pos(i)).abs()
}

/// 5.8 (`[vias] pair_move`): the graded price (mm) of moving the wires that cross a via pair's
/// stretch `len` (nm) round it, on the scale `scale` (nm, `[vias] pair_max_mm`): `via_mm x
/// (len / scale)^2`. Luzin, Popov & Popov 2013 (p. 2) look only at pairs "shorter than a given
/// length, e.g. 10 mm"; here that length is a scale, not a cutoff (graded factors, never
/// thresholds): a short stretch costs next to nothing, one as long as the scale costs one via, and
/// the price keeps growing smoothly, so a longer stretch is moved only where the board gains
/// clearly more. A scale of 0 is taken as 1 µm. O(1).
pub fn pair_len_price(len: f64, scale: f64, via_mm: f64) -> f64 {
    let r = len.max(0.0) / scale.max(1e3);
    via_mm.max(0.0) * r * r
}

/// What the via relocation needs of the board beyond the state.
pub struct ViaCtx<'a> {
    pub st: &'a State<'a>,
    /// `[search] margin_um` (nm) on the board edge's clearance (the rest of the static terms take it
    /// through `clear` and `via_hole`).
    pub margin: f64,
    /// Via reach (nm) of a net's via ([`crate::vias::via_sizes`] first; [`crate::vias::via_reach`]:
    /// its radius, or more where the drill's hole clearance reaches further than the disc's
    /// clearance).
    pub via_r: &'a dyn Fn(i32) -> f64,
    /// Clearance (nm) of a net (plus `[search] margin_um`).
    pub clear: &'a dyn Fn(i32) -> f64,
    /// Centre distance (nm) the vias of two nets need ([`crate::vias::via_via_need`]: copper,
    /// hole clearance and hole to hole; the same net: hole to hole only).
    pub via_via: &'a dyn Fn(i32, i32) -> f64,
    /// TW6 part D (`[vias] pair_room`): two consecutive vias of one wire keep the room of the
    /// other nets' wires that cross between them (their widths and clearances on the straight
    /// line between the vias, Polubasov 2010 «Перекладка проводников» fig. 4: the stretch that
    /// carries a via is priced for its crossers; Luzin-Popov 2013 p. 135: the via force depends
    /// on the wires near the vias), and a via whose site predicts a violation moves only for a
    /// larger smallest gap (no move on the potential alone). false = as before.
    pub pair_room: bool,
    /// grid-snap (`[drawing] grid_snap` on): the via grid and the `off_grid` price (nm per via
    /// fully off the grid). After the force balance a via moves to a point of its grid cell on its
    /// own track where that predicts no violation and loses at most the price in smallest gap
    /// ([`grid_site`]). None = as before.
    pub grid: Option<(super::gridsnap::Lattice, f64)>,
    /// thick-layer M3 slack (`[vias] site_slack` with `site_planned`, else 0): the share of its
    /// passage a crosser of the via's window may still shift ([`super::refine::shifted_lanes_of`],
    /// the plan's model): the window ends at the crossing farthest out and the gap to a crosser
    /// is that of its allowed position farthest from the via, as the plan judged the site. 0 =
    /// the taut tracks are walls (as before).
    pub site_slack: f64,
    /// `[vias] site_window = "taut"`: the window ends at the bounding crossers' taut crossings
    /// (they bend away from the via only); the gap is still measured with the slack.
    pub window_taut: bool,
    /// draw-loss-shorts E (`[vias] relocate_cost = "graded"`, docs/dev/design/via-band-side.md
    /// §3 E): a move is judged by the graded deficit price of the site ([`deficit_cost`]), not by
    /// the largest smallest gap with a hard "no new violation" rule; the maximin (ties: the least
    /// potential) decides between sites of equal price (every site with room: price 0, so the
    /// force balance there is main's). false = main's maximin.
    pub graded: bool,
    /// draw-loss-shorts r2 (E): the reaches (nm) of a net's smaller via sizes, after the first
    /// ([`crate::vias::via_sizes`] order): the drawing places the first size that keeps every rule
    /// at a site (draw.rs `place_vias`), so E prices a site at the best of them. Empty = the
    /// first size only.
    pub alt_r: &'a dyn Fn(i32) -> Vec<f64>,
    /// draw-loss-shorts r2 (E): the centre distance (nm) a via of net `a` at its size `k` (0 =
    /// the first) needs to the first-size via of net `b` ([`crate::vias::via_via_need`]).
    pub via_via_k: &'a dyn Fn(i32, usize, i32) -> f64,
    /// draw-loss-shorts r8 (E, lead 2026-11-28): whether a net is a coupled diff pair's planning
    /// net (its wire is the pair's envelope, [`super::diffpair::alias`]): the graded price keeps
    /// one more clearance of room to it ([`deficit_cost`]; the drawn pair leaves the taut envelope
    /// at its bends and pad ends).
    pub pair_net: &'a dyn Fn(i32) -> bool,
    /// via-room-split (KiCad `hole_to_hole`): the centre distance (nm) a via of net `a` at its
    /// size `k` (0 = the first) needs beyond the radius of a board drill
    /// ([`super::state::Projection::holes`], any net): `drill / 2 + hole_to_hole` plus the
    /// margin; `-inf` = no drill.
    pub via_hole: &'a dyn Fn(i32, usize) -> f64,
    /// via-reloc-pack (root-causes action 7): the loop's factor prices a candidate site pays.
    pub price: SitePrice,
}

/// via-reloc-pack (docs/dev/design/via-reloc-pack.md): the prices (mm) of a relocation candidate,
/// the loop's factors at their weights: `violation` per unit of graded deficit ([`deficit_cost`]),
/// the packer's overflow at the loop search's weight (`overflow x max(violation / overflow, 1)`,
/// loop_body `conn_reg`) per unit of the plan model's overflow price ([`ViaPack`]),
/// `via_squeeze` per site squeezed by one via diameter (room left round the via below one via diameter,
/// [`super::factors::squeeze_amount`], graded on below a gap of 0)
/// and `length` per mm of wire through the via at the
/// default class, scaled by `(w + s) / ws0` (detour price by area).
#[derive(Clone, Copy, Debug)]
pub struct SitePrice {
    pub viol_mm: f64,
    pub over_mm: f64,
    pub squeeze_mm: f64,
    pub length_mm: f64,
    /// Width plus clearance (nm) of the default net class (the length unit).
    pub ws0: f64,
}

impl SitePrice {
    /// The prices of `reg` (default wire context), `ws0` the default class's width plus clearance.
    pub fn of(reg: &super::factors::Registry, ws0: f64) -> SitePrice {
        use super::factors::{Event, WireCtx};
        let (w, o) = (&WireCtx::default(), Vec2::default());
        let viol_mm = reg.price(&Event::Violation { kind: String::new(), at: o, layer: String::new(), depth_nm: 0.0, len_nm: 0.0, against: String::new(), cause: String::new() }, w);
        let overflow = reg.price(&Event::Overflow { wire: 0, edge: 0 }, w);
        SitePrice {
            viol_mm,
            over_mm: viol_mm.max(overflow),
            squeeze_mm: reg.price(&Event::ViaSqueeze { wire: 0, at: o, slack_nm: 0.0, via_nm: 1.0 }, w),
            length_mm: reg.price(&Event::Length { wire: 0, mm: 1.0, scale: 1.0 }, w),
            ws0: ws0.max(1.0),
        }
    }
}

/// via-reloc-pack: the plan's capacity model as the relocation reads and moves it.
pub trait ViaPack {
    /// The overflow price change (price units of the plan model) of via `i` of `w` at each
    /// traversal of `ka..=kb` against its traversal in the model now; `None` = not a traversal the
    /// via may take (past a neighbouring via).
    fn over(&mut self, w: WireId, i: usize, ka: usize, kb: usize) -> Vec<Option<f64>>;
    /// Via `i` of `w` now at traversal `k` (the next vias are priced against it).
    fn take(&mut self, w: WireId, i: usize, k: usize);
}

/// One via of the plan as the relocation sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Site {
    pub wire: WireId,
    /// Index of the via in its wire's plan.
    pub i: usize,
    /// Traversal and point.
    pub k: usize,
    pub p: Vec2,
}

/// What [`relocate_vias`] did.
#[derive(Clone, Debug, Default)]
pub struct RelocReport {
    pub vias: usize,
    pub moved: usize,
    /// Sum of the gain in the smallest clearance gap (nm).
    pub gap_gain: f64,
    /// Per moved via: wire, index, from, to, smallest gap before / after (nm).
    pub moves: Vec<(WireId, usize, Vec2, Vec2, f64, f64)>,
    /// The vias whose final site still predicts a violation against the plan's copper (the
    /// smallest rule gap to the wires and vias below 0, or a pinched interval): the plan's
    /// geometry has no legal room there, so the drawing may not take the site on the plan's word
    /// alone (P6). A deficit against static copper alone does not count (V0).
    pub tight: Vec<(WireId, usize)>,
    /// grid-snap: vias moved onto the via grid after the force balance ([`grid_site`]).
    pub gridded: usize,
    /// grid-snap r2: those moves, `(wire, via index, site before)` (the caller undoes one whose
    /// move changes the plan's pour cut-offs).
    pub grid_moves: Vec<(WireId, usize, Site)>,
}

/// The via intervals `(ka, sa, kb, sb)` of `events` (consecutive events whose labels differ), in
/// wire order, as [`super::draw::plan`] reads them.
pub fn intervals(events: &[(usize, f64, i32)]) -> Vec<(usize, f64, usize, f64)> {
    events.windows(2).filter(|x| x[0].2 != x[1].2).map(|x| (x[0].0, x[0].1, x[1].0, x[1].1)).collect()
}

struct Near {
    obs: Vec<usize>,
    wires: Vec<WireId>,
    /// via-room-split: the board drills near the window (indices into `Projection::holes`).
    holes: Vec<usize>,
    /// M3 slack ([`ViaCtx::site_slack`]): per crosser that bounds the window, its reference
    /// point (the window's other end on the wire's track: the via stays between the crosser and
    /// it) and its two shifted lanes ([`super::refine::shifted_lanes_of`]).
    lanes: Vec<(WireId, Vec2, Vec<Vec<Vec2>>)>,
    /// via-room-split: per traversal `k` of the via's window and other wire `u`, the room (nm) of
    /// the wires lying between the via's wire and `u` around that traversal ([`lane_table`]).
    lane: crate::fxhash::FxHashMap<(usize, WireId), f64>,
}

/// via-room-split (via-site-truth r11): the room (nm) the wires lying between wire `w` and
/// another wire `u` take around `w`'s traversal `k`, per `(k, u)` for `k` in `ka..=kb`, from the
/// pass order of the edges bounding the traversal's triangle (`State::edge_order`, passes `k-1`
/// and `k`): the sum of `width + clearance` (`c` or the wire's own, the larger) of the wires of
/// nets other than `w`'s and `u`'s strictly between the two passes, the smaller of the two edges,
/// counted only when `u` runs beside `w` through the triangle: it passes both edges on the same
/// side of `w` (a crosser swaps sides there or leaves by the third edge: the wires between along
/// an edge then are not between it and the via; thick_dive_grouping). The taut tracks lose the
/// pass order (bh26 JS1_4|JS1_9|JS1_5: JS1_9 between the two on six edges, its taut track 3 mm
/// away; the vias of the two outer wires were priced at the bare via-to-via rule and the drawn
/// JS1_9 went through them), so a via's gap to `u` or `u`'s via keeps this room too (Dayan & Dai
/// 1993: a cut holds the sum of the widths and clearances of the wires crossing it).
/// O(window x passes per edge^2).
fn lane_table(st: &State, w: WireId, ka: usize, kb: usize, c: f64) -> crate::fxhash::FxHashMap<(usize, WireId), f64> {
    let mut out = crate::fxhash::map();
    let wp = &st.wires[w].passes;
    let wn = st.wires[w].net;
    for k in ka..=kb {
        // per other wire: (side, room, edges seen)
        let mut per: crate::fxhash::FxHashMap<WireId, (bool, f64, u8)> = crate::fxhash::map();
        for j in [k.wrapping_sub(1), k] {
            let Some(&pw) = wp.get(j) else { continue };
            let ord = &st.edge_order[st.passes[pw].edge];
            let Some(iw) = ord.iter().position(|&x| x == pw) else { continue };
            for (iu, &pu) in ord.iter().enumerate() {
                let u = st.passes[pu].wire;
                if u == w {
                    continue;
                }
                let un = st.wires[u].net;
                let room: f64 = ord[iw.min(iu) + 1..iw.max(iu)]
                    .iter()
                    .map(|&q| &st.wires[st.passes[q].wire])
                    .filter(|v| v.alive && v.net != wn && v.net != un)
                    .map(|v| v.w + c.max(v.s))
                    .sum();
                let side = iu < iw;
                per.entry(u).and_modify(|r| *r = (r.0, if r.0 == side { r.1.min(room) } else { 0.0 }, r.2 + 1)).or_insert((side, room, 1));
            }
        }
        out.extend(per.into_iter().filter(|x| x.1 .2 == 2 && x.1 .1 > 0.0).map(|(u, r)| ((k, u), r.1)));
    }
    out
}

impl Near {
    /// The room of the wires between the via's wire at traversal `k` and wire `u`
    /// ([`lane_table`]); 0 when none. O(1).
    fn lane(&self, k: usize, u: WireId) -> f64 {
        self.lane.get(&(k, u)).copied().unwrap_or(0.0)
    }

    /// Distance (nm) of `p` to wire `u`'s copper centre line: its taut track, or with M3 slack
    /// ([`Near::lanes`]) the allowed position farthest from `p` among the taut track and the two
    /// shifted lanes, as the plan's lane room (`refine::Frame::lane_room`: a position with `p` on
    /// the other side than the reference point would put the crosser between the via and the
    /// window's other end, a crossing on the wrong layer). The taut track when no position is
    /// allowed. O(corners).
    fn dist(&self, tracks: &[Track], u: WireId, p: Vec2) -> f64 {
        let taut = dist_polyline(p, &tracks[u].pts);
        let Some((_, r, sh)) = self.lanes.iter().find(|x| x.0 == u) else { return taut };
        let side = super::refine::poly_side;
        std::iter::once(&tracks[u].pts).chain(sh.iter()).filter(|l| side(l, p) * side(l, *r) >= 0.0).map(|l| dist_polyline(p, l)).fold(None, |a: Option<f64>, d| Some(a.map_or(d, |a| a.max(d)))).unwrap_or(taut)
    }
}

/// Gaps of a via of `net` (radius `rv`, clearance `c`) at `p`: `(rule, force, potential)`.
/// `rule` = the smallest clearance gap (nm) to the copper of other nets (their obstacles on every
/// layer: a through via, at a matching custom clearance region's clearance,
/// [`super::state::Projection::via_clear`], graded by depth inside them; their wires' tracks,
/// plus the wires between at traversal `kt` ([`lane_table`]); their vias in `sites`), the board
/// edge, the wire's own other vias (no overlap) and every board drill at the hole-to-hole
/// distance, any net's ([`ViaCtx::via_hole`]): negative = a predicted violation. `force` = the same
/// minimum with the own net's pads and wires of other connections taken in as well, at the same
/// clearance: the copper that pushes the via in the force balance (a via between its own pad and
/// a strip of another net sits in the middle, pattern `via_pair_slide`: "recommended = middle of
/// the free interval"); it is no rule (a via may touch its own pad). `potential` =
/// `sum(1 / g - 1 / POT_RANGE)` over the force gaps below `POT_RANGE`. `moving` = `rule` without
/// the static terms (obstacles, keepouts, edge, drills): the gap to the planned copper only.
/// O(near items).
#[allow(clippy::too_many_arguments)]
fn gap_at(cx: &ViaCtx, tracks: &[Track], near: &Near, sites: &[Site], pair: &PairNeed, me: (WireId, usize), net: i32, rv: f64, c: f64, kt: usize, p: Vec2) -> (f64, f64, f64, f64) {
    let st = cx.st;
    let (mut grule, mut gstatic) = (f64::INFINITY, f64::INFINITY);
    let mut gforce = f64::INFINITY;
    let mut pot = 0.0;
    // `fixed`: a static term (the board's copper and areas, not the plan's)
    let mut add_term = |g: f64, rule: bool, fixed: bool| {
        if rule && fixed {
            gstatic = gstatic.min(g);
        } else if rule {
            grule = grule.min(g);
        }
        gforce = gforce.min(g);
        if g < POT_RANGE {
            pot += 1.0 / g.max(1e3) - 1.0 / POT_RANGE;
        }
    };
    // CB-2: the static terms are the plan's ([`super::pack::static_free`]; DU-2: the via keepouts too)
    let mut add = |g: f64, rule: bool| add_term(g, rule, true);
    for &o in &near.obs {
        add(static_free(st.proj, p, Nb::Obs(o), c, 0.0, rv) - rv, st.proj.via_foreign(&st.proj.obstacles[o], net));
    }
    for k in 0..st.proj.no_via.len() {
        add(static_free(st.proj, p, Nb::NoVia(k), c, 0.0, rv) - rv, true);
    }
    // V1: the edge and the drills (hole_to_hole, own net's too) by the one static term as well
    add(static_free(st.proj, p, Nb::Edge, c, 0.0, rv) - rv - cx.margin, true);
    let hk = (cx.via_hole)(net, 0) - rv;
    for &h in &near.holes {
        add(static_free(st.proj, p, Nb::Hole(h), c, hk, rv) - rv, true);
    }
    let mut add = |g: f64, rule: bool| add_term(g, rule, false);
    for &u in &near.wires {
        let wu = &st.wires[u];
        add(near.dist(tracks, u, p) - rv - 0.5 * wu.w - c.max(wu.s) - near.lane(kt, u), true);
    }
    for s in sites {
        if (s.wire, s.i) == me {
            continue;
        }
        let nu = st.wires[s.wire].net;
        // 5.4 task 1: the real via-to-via rule (copper, hole clearance, and hole to hole between
        // any two drills, own net included); the wire's own vias also keep their discs apart.
        let mut need = (cx.via_via)(net, nu) + near.lane(kt, s.wire);
        if s.wire == me.0 {
            need = need.max(rv + (cx.via_r)(nu));
            // TW6 D: the wires that cross between two consecutive vias of the wire keep their room.
            if s.i + 1 == me.1 || me.1 + 1 == s.i {
                if let Some(&x) = pair.get(&(me.0, s.i.min(me.1))) {
                    need = need.max(rv + (cx.via_r)(nu) + c + x);
                }
            }
        }
        add((p - s.p).len() - need, true);
    }
    (grule.min(gstatic), gforce, pot, grule)
}

/// draw-loss-shorts E: the graded price of a via of `net` (reach `rv`, clearance `c`) at `p`
/// (docs/dev/design/via-band-side.md §3 E): per rule neighbour `n` (other nets' obstacles, the
/// board edge, other nets' wires, other vias) its deficit `def_n` (the rule gap below 0) priced
/// `P(d) = (d/c)^2 + d/c` (graded and convex, no threshold), plus for a wire pushed by the via
/// the part of that push its own far side cannot take, `beyond_n`: the rule gap of the wire's
/// nearest track point moved away from the via by `def_n`, against the copper around it other
/// than the wire and the via (Su & Dai 1997 PDF pp. 2-3: the obstructing branches flex round a
/// moved via; a neighbour pinned by a pad cannot). In units of one violation of depth `c`, so
/// the scale is the plan's violation price; 0 = every rule kept. O(near items^2) for the pushed
/// wires (few: only those in deficit).
#[allow(clippy::too_many_arguments)]
fn deficit_cost(cx: &ViaCtx, tracks: &[Track], near: &Near, sites: &[Site], me: (WireId, usize), net: i32, rv: f64, c: f64, kt: usize, p: Vec2) -> f64 {
    // draw-loss-shorts r2: the price of the site at the via the drawing places there, the first
    // size that keeps the rules (draw.rs `place_vias`: the plan's site at each size in order):
    // the cheapest of the sizes. A site the drawing realises legally with a smaller via is no
    // deficit (esp Net-(D6-Pad2): -0.115 mm for the 0.8 mm via, legal with the 0.4 mm one; E
    // moved it to a site of zero slack against the USB pair's taut path, the drawn octilinear
    // pair then had no legal room: two clearances. Power via rules: smaller vias are the
    // drawing's fallback at a narrow site.)
    let alts = (cx.alt_r)(net);
    cheapest_size(std::iter::once(rv).chain(alts).enumerate().map(|(k, r)| move || deficit_cost_k(cx, tracks, near, sites, me, net, r, k, c, kt, p)))
}

/// draw-loss-shorts r2 (E): the price of a site at the cheapest of the via sizes, largest first,
/// evaluated lazily: no smaller size is priced once a size has no deficit (the drawing places
/// the first size that keeps the rules). `INFINITY` for no size. O(sizes evaluated).
fn cheapest_size<F: FnOnce() -> f64>(costs: impl Iterator<Item = F>) -> f64 {
    let mut best = f64::INFINITY;
    for f in costs {
        best = best.min(f());
        if best <= 0.0 {
            break;
        }
    }
    best
}

/// [`deficit_cost`] of the via at its size `k` (reach `rv`). O(near items^2).
#[allow(clippy::too_many_arguments)]
fn deficit_cost_k(cx: &ViaCtx, tracks: &[Track], near: &Near, sites: &[Site], me: (WireId, usize), net: i32, rv: f64, k: usize, c: f64, kt: usize, p: Vec2) -> f64 {
    let st = cx.st;
    let price = |d: f64| deficit_price(d, c);
    let mut cost = 0.0;
    // draw-loss-shorts r3: the deepest deficit the drawing cannot push away (a pad or other
    // obstacle, the board edge, another via, the far side of a pushed wire): at such a site the
    // drawing forces the via, a short ([`short_ramp`]).
    let mut fixed = 0.0f64;
    // CB-2: the plan's static terms (DU-3: deeper inside a pad costs more; DU-2: via keepouts)
    let foreign = near.obs.iter().filter(|&&o| st.proj.via_foreign(&st.proj.obstacles[o], net)).map(|&o| Nb::Obs(o));
    for nb in foreign.chain((0..st.proj.no_via.len()).map(Nb::NoVia)) {
        let d = rv - static_free(st.proj, p, nb, c, 0.0, rv);
        fixed = fixed.max(d);
        cost += price(d);
    }
    // the edge, and a board drill closer than hole_to_hole (any net), are fixed copper too
    let hk = (cx.via_hole)(net, k) - rv;
    let edge = rv + cx.margin - static_free(st.proj, p, Nb::Edge, c, 0.0, rv);
    for d in std::iter::once(edge).chain(near.holes.iter().map(|&h| rv - static_free(st.proj, p, Nb::Hole(h), c, hk, rv))) {
        fixed = fixed.max(d);
        cost += price(d);
    }
    for s2 in sites {
        if (s2.wire, s2.i) == me {
            continue;
        }
        let nu = st.wires[s2.wire].net;
        let mut need = if k == 0 { (cx.via_via)(net, nu) } else { (cx.via_via_k)(net, k, nu) } + near.lane(kt, s2.wire);
        if s2.wire == me.0 {
            need = need.max(rv + (cx.via_r)(nu));
        }
        let d = need - (p - s2.p).len();
        fixed = fixed.max(d);
        cost += price(d);
    }
    for &u in &near.wires {
        let wu = &st.wires[u];
        let cu = c.max(wu.s);
        let def = rv + 0.5 * wu.w + cu + near.lane(kt, u) - near.dist(tracks, u, p);
        // r8: a coupled pair's envelope keeps one more clearance, priced on the same graded curve
        // (bh26 ADV_CEC's via moved beside ADV_TXC+/-: the drawn N half shorted it)
        let soft = if (cx.pair_net)(wu.net) { cu } else { 0.0 };
        if def + soft <= 0.0 {
            continue;
        }
        cost += price(def + soft);
        if def <= 0.0 {
            continue;
        }
        // beyond: the wire's nearest track point pushed by `def` away from the via.
        let q = tracks[u].pts.windows(2).map(|x| seg_point(p, x[0], x[1]).1).min_by(|a, b| (*a - p).len2().total_cmp(&(*b - p).len2()));
        let Some(q) = q else { continue };
        let Some(dir) = (q - p).unit() else { continue };
        let q2 = q + dir * def;
        let mut room = f64::INFINITY;
        for &o in &near.obs {
            let ob = &st.proj.obstacles[o];
            if ob.net == Some(wu.net) {
                continue;
            }
            room = room.min(dist_poly(q2, &ob.poly) - 0.5 * wu.w - wu.s.max(ob.clear));
        }
        room = room.min(st.proj.edge_dist(q2) - 0.5 * wu.w - st.proj.edge_clear - cx.margin);
        for &v in &near.wires {
            let wv = &st.wires[v];
            if v == u || wv.net == wu.net || wv.net == net {
                continue;
            }
            room = room.min(near.dist(tracks, v, q2) - 0.5 * wu.w - 0.5 * wv.w - wu.s.max(wv.s));
        }
        for s2 in sites {
            let nv = st.wires[s2.wire].net;
            if (s2.wire, s2.i) == me || nv == wu.net {
                continue;
            }
            room = room.min((q2 - s2.p).len() - (cx.via_r)(nv) - 0.5 * wu.w - wu.s.max((cx.clear)(nv)));
        }
        fixed = fixed.max(-room);
        cost += price(-room);
    }
    cost + short_ramp(fixed, short_price((cx.via_r)(net), c))
}

/// draw-loss-shorts r3 (E): the width (nm) of [`short_ramp`]'s rise: a deficit of a few
/// micrometres already is a forced via in the drawing (its checker has no tolerance), so the ramp
/// is near its top there; below it the price stays continuous (no threshold at 0).
pub const SHORT_RAMP_NM: f64 = 3_000.0;

/// draw-loss-shorts r3 (E, lead 2026-11-27): the price of a site whose deepest fixed deficit
/// (one the drawing cannot push away) is `d`: `short x (1 - exp(-d / SHORT_RAMP_NM))`, 0 for no
/// deficit, rising smoothly to `short` within a few micrometres. A planned via at such a site is
/// forced by the drawing (its search finds no legal site in the plan's class, or another wire's
/// copper is then forced): a short, priced once per via like the plan prices a via without a
/// site (layers.rs `site_amount`: 1 + graded). O(1).
pub fn short_ramp(d: f64, short: f64) -> f64 {
    if d > 0.0 {
        short * (1.0 - (-d / SHORT_RAMP_NM).exp())
    } else {
        0.0
    }
}

/// draw-loss-shorts r3 (E): the short price in [`deficit_price`]'s units for a via of reach `rv`
/// at clearance `c`: the graded price of a deficit of one via diameter plus its clearance. The
/// plan prices a via without a site at `1 + deficit / (d + s)` violations (layers.rs
/// `site_amount`, Dayan & Dai 1993 p. 13), so its step equals the graded part at a deficit of
/// `d + s`; the same ratio here keeps E's step and graded part in the plan's proportion. O(1).
pub fn short_price(rv: f64, c: f64) -> f64 {
    deficit_price(2.0 * rv + c, c)
}

/// draw-loss-shorts E: the price of a rule gap `d` below 0 (deficit, nm) at clearance `c`:
/// `(d/c)^2 + d/c`, 0 without a deficit, graded and convex (no threshold), 2 for a deficit of one
/// clearance.
fn deficit_price(d: f64, c: f64) -> f64 {
    if d > 0.0 {
        super::draw::graded(d / c.max(1.0))
    } else {
        0.0
    }
}

/// TW6 D: per (wire, via `i`) the room (nm) the other nets' wires crossing the wire between its
/// vias `i` and `i + 1` need on the line between them: the sum of each crosser's width and the
/// larger of the two clearances (the via side's clearance is added once more by the caller).
type PairNeed = crate::fxhash::FxHashMap<(WireId, usize), f64>;

/// Where crossing `x` lies along traversal `x.k` of wire `w` on its pass polyline `poly`
/// ([`State::polyline`]): the fraction the layering's events carry (the same formula as the
/// layering's `cross_s`: a traversal with a turn runs entry -> turn -> exit, its first sub-chord
/// in [0, 0.5), its second in (0.5, 1]). O(turns).
fn event_s(st: &State, poly: &[Vec2], opoly: &[Vec2], w: WireId, x: &super::state::Crossing) -> f64 {
    let seg = |pts: &[Vec2], w: WireId, k: usize, sub: usize| -> (Vec2, Vec2, Option<usize>) {
        let (a, b) = (pts.get(k).copied().unwrap_or_default(), pts.get(k + 1).copied().unwrap_or_default());
        match st.wires[w].turns.iter().find(|t| t.0 == k) {
            Some(&(_, v)) if sub == 0 => (a, st.proj.pos[v], Some(0)),
            Some(&(_, v)) => (st.proj.pos[v], b, Some(1)),
            None => (a, b, None),
        }
    };
    let (p0, p1, half) = seg(poly, w, x.k, x.sub);
    let (q0, q1, _) = seg(opoly, x.other, x.other_k, x.other_sub);
    let (d, e) = (p1 - p0, q1 - q0);
    let den = d.cross(e);
    let s = if den.abs() < 1e-12 { 0.5 } else { ((q0 - p0).cross(e) / den).clamp(0.0, 1.0) };
    match half {
        Some(0) => 0.5 * s.min(0.998),
        Some(_) => 0.5 + 0.5 * s.max(0.002),
        None => s,
    }
}

/// Arc length on `tw` (wire `w`'s track) of its crossing with the track `to`: of the points
/// where the two tracks cross, the one nearest the arc range `lo..=hi` (the traversal of the
/// crossing in the topology; the taut tracks may cross a little outside it). `None` when the
/// tracks do not cross. O(corners^2).
pub(crate) fn track_crossing(tw: &Track, to: &Track, lo: f64, hi: f64) -> Option<f64> {
    let mut best: Option<(f64, f64)> = None;
    for i in 0..tw.pts.len().saturating_sub(1) {
        let (a, b) = (tw.pts[i], tw.pts[i + 1]);
        let l = (b - a).len();
        if l < 1.0 {
            continue;
        }
        for j in 0..to.pts.len().saturating_sub(1) {
            let (c, d) = (to.pts[j], to.pts[j + 1]);
            let (u, v) = (b - a, d - c);
            let den = u.cross(v);
            if den.abs() <= 1e-9 {
                continue;
            }
            let t = (c - a).cross(v) / den;
            let r = (c - a).cross(u) / den;
            if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&r) {
                let arc = tw.cum[i] + t * l;
                let off = (lo - arc).max(arc - hi).max(0.0);
                if best.is_none_or(|x| off < x.0) {
                    best = Some((off, arc));
                }
            }
        }
    }
    best.map(|x| x.1)
}

/// The planned via sites: `(wire, via index)` -> `(traversal, point)`.
pub type Sites = BTreeMap<(WireId, usize), (usize, Vec2)>;

/// Whether the relocation may move a via to a site whose predicted smallest gap is `r` (nm, below
/// 0 = a predicted violation) when its current site's is `rc`: maximin (`graded` false) allows a
/// site that predicts no violation or none worse than the current one; graded (E, `[vias]
/// relocate_cost = "graded"`) allows every site and judges it by its deficit price (gating the
/// graded price by the maximin rule brought esp IO9_BOOT's short back: design note via-band-side
/// §7). O(1).
pub fn site_allowed(graded: bool, r: f64, rc: f64) -> bool {
    graded || r >= 0.0 || r >= rc
}

/// Relocate the vias of `plans` (wire -> plan, its `at` updated) by the force balance (module
/// doc). `events` are the layering's per-wire events. Returns the planned site per
/// `(wire, via index)` as `(traversal, point)` and the report. Two Gauss-Seidel sweeps (each via
/// sees the others' current sites). O(vias x SAMPLES x near items).
pub fn relocate_vias(cx: &ViaCtx, plans: &mut BTreeMap<WireId, super::draw::Plan>, events: &[Vec<(usize, f64, i32)>], mut pack: Option<&mut dyn ViaPack>) -> (Sites, RelocReport) {
    let st = cx.st;
    let mut rep = RelocReport::default();
    let alive: Vec<WireId> = (0..st.wires.len()).filter(|&w| st.wires[w].alive).collect();
    let mut tracks: Vec<Track> = vec![Track::default(); st.wires.len()];
    for &w in &alive {
        tracks[w] = Track::of(st, w);
    }
    // Every via: its interval on its track and its default site.
    struct V {
        w: WireId,
        i: usize,
        lo: f64,
        hi: f64,
        ka: usize,
        kb: usize,
        near: Near,
        pinched: bool,
    }
    let mut vs: Vec<V> = Vec::new();
    let mut sites: Vec<Site> = Vec::new();
    let mut pair: PairNeed = crate::fxhash::map();
    // M3 slack: the shifted lanes of crosser `o` over the passes around its traversal `ko` (as the
    // plan's end site, `refine::Frame::end_site_lane`), for the via of wire `w`.
    let ports: Vec<std::cell::OnceCell<Vec<(Vec2, Vec2)>>> = vec![std::cell::OnceCell::new(); st.wires.len()];
    let cross_at = |x: WireId, j: usize| tracks[x].sig.get(j).map(|&s| tracks[x].at(s));
    let lanes_of = |w: WireId, o: WireId, ko: usize| -> Vec<Vec<Vec2>> {
        let n = st.wires[o].passes.len();
        if cx.site_slack <= 0.0 || n == 0 {
            return Vec::new();
        }
        let pp = ports[o].get_or_init(|| st.pass_ports(o));
        super::refine::shifted_lanes_of(st, cx.site_slack, w, o, ko.saturating_sub(1).min(n - 1), ko.min(n - 1), &tracks[o], pp, &cross_at)
    };
    for (&w, pl) in plans.iter() {
        crate::control::pause_point(); // pause-button: seconds per sweep on a large board, no stop test
        if pl.vias.is_empty() || tracks[w].is_empty() {
            continue;
        }
        let ivs = intervals(events.get(w).map_or(&[][..], |e| &e[..]));
        if ivs.len() != pl.vias.len() {
            continue;
        }
        let tr = &tracks[w];
        let poly = st.polyline(w);
        let wnet = st.wires[w].net;
        let xs: Vec<super::state::Crossing> = st.crossings(w).into_iter().filter(|x| st.wires[x.other].net != wnet).collect();
        // TW6 D: every crosser's point on the track (arc), for the room between consecutive vias.
        let x_arcs: Vec<(f64, WireId)> = if cx.pair_room {
            xs.iter().filter_map(|x| track_crossing(tr, &tracks[x.other], tr.sigma(x.k, 0.0), tr.sigma(x.k, 1.0)).map(|a| (a, x.other))).collect()
        } else {
            Vec::new()
        };
        let mut bounds: Vec<(f64, f64)> = Vec::new();
        for (i, &(ka, sa, kb, sb)) in ivs.iter().enumerate() {
            let (lo, hi) = (tr.sigma(ka, sa), tr.sigma(kb, sb));
            let (mut lo, mut hi) = (lo.min(hi), lo.max(hi));
            // P6: the interval ends at the crossings themselves, where the taut tracks cross
            // (Polubasov 2001, printed p. 4: a via lies between the two crossing points whose
            // layers differ), not at the event's fraction of the traversal mapped onto the
            // track: in a long traversal the two differ by millimetres (planned_crossing_window:
            // the VCC via pair was balanced east of SDA's crossing, so VCC crossed SDA on its own
            // layer). The crossings of the start traversal at or before the start event bound
            // the interval below, those of the end traversal at or after the end event above.
            // When the event itself is one of these crossings its mapped fraction gives way to the
            // crossing's own point (it may lie on either side of it).
            let (mut lo_x, mut hi_x): (Option<f64>, Option<f64>) = (None, None);
            let (mut lo_is_x, mut hi_is_x) = (false, false);
            // M3 slack: the crossers bounding the window (wire, below = before the via).
            let mut bound: Vec<(WireId, bool, usize)> = Vec::new();
            for x in xs.iter().filter(|x| x.k == ka || x.k == kb) {
                let opoly = st.polyline(x.other);
                let es = event_s(st, &poly, &opoly, w, x);
                let (a, b) = (tr.sigma(x.k, 0.0), tr.sigma(x.k, 1.0));
                let Some(arc) = track_crossing(tr, &tracks[x.other], a, b) else { continue };
                // M3 slack: the crosser may cross the wire anywhere its passage lets it; the
                // window ends at the crossing farthest out (the plan's end site), or with
                // `[vias] site_window = "taut"` at its taut crossing.
                let alt: Vec<f64> = if cx.window_taut { Vec::new() } else { lanes_of(w, x.other, x.other_k).into_iter().filter_map(|pts| track_crossing(tr, &Track { pts, cum: Vec::new(), sig: Vec::new() }, a, b)).collect() };
                let (arc_lo, arc_hi) = (alt.iter().fold(arc, |m, &v| m.min(v)), alt.iter().fold(arc, |m, &v| m.max(v)));
                if crate::dbg::on("TOPO_VIAREL") {
                    eprintln!("VIACLAMP w{w} v{i} ka{ka} sa{sa:.3} kb{kb} sb{sb:.3} x.k{} other{} es{es:.3} arc{:.3} slack[{:.3},{:.3}] trav[{:.3},{:.3}]", x.k, x.other, arc / 1e6, arc_lo / 1e6, arc_hi / 1e6, a / 1e6, b / 1e6);
                }
                if x.k == ka && es <= sa + 1e-9 {
                    lo_x = Some(lo_x.map_or(arc_lo, |v: f64| v.max(arc_lo)));
                    lo_is_x |= (es - sa).abs() <= 1e-9;
                    bound.push((x.other, true, x.other_k));
                }
                if x.k == kb && es >= sb - 1e-9 {
                    bound.push((x.other, false, x.other_k));
                    hi_x = Some(hi_x.map_or(arc_hi, |v: f64| v.min(arc_hi)));
                    hi_is_x |= (es - sb).abs() <= 1e-9;
                }
            }
            if let Some(v) = lo_x {
                lo = if lo_is_x { v } else { lo.max(v) };
            }
            if let Some(v) = hi_x {
                hi = if hi_is_x { v } else { hi.min(v) };
            }
            let pinched = lo > hi;
            if crate::dbg::on("TOPO_VIAREL") {
                eprintln!("VIACLAMP w{w} v{i} -> lo {:.3} hi {:.3} mm pinched {pinched}", lo / 1e6, hi / 1e6);
            }
            if pinched {
                // The two crossings meet (no stretch between them on the taut tracks): the old
                // interval; the site is marked tight (the drawing does not take it on the plan's
                // geometry alone).
                (lo, hi) = (tr.sigma(ka, sa).min(tr.sigma(kb, sb)), tr.sigma(ka, sa).max(tr.sigma(kb, sb)));
            }
            // The drawing's own first choice: the middle of the planned traversal.
            let k = pl.at.get(i).copied().unwrap_or((ka + kb).div_ceil(2));
            let (a, b) = (tr.sigma(k, 0.0).max(lo), tr.sigma(k, 1.0).min(hi));
            let p = tr.at(if a <= b { 0.5 * (a + b) } else { 0.5 * (lo + hi) });
            // Copper near the interval (bbox + range).
            let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
            for s in 0..=8 {
                let q = tr.at(lo + (hi - lo) * s as f64 / 8.0);
                x0 = x0.min(q.x);
                y0 = y0.min(q.y);
                x1 = x1.max(q.x);
                y1 = y1.max(q.y);
            }
            let m = POT_RANGE;
            let inb = |q: Vec2| q.x >= x0 - m && q.x <= x1 + m && q.y >= y0 - m && q.y <= y1 + m;
            let obs: Vec<usize> = (0..st.proj.obstacles.len()).filter(|&o| st.proj.obstacles[o].poly.iter().any(|&q| inb(q)) || inb(st.proj.obstacles[o].center)).collect();
            let net = st.wires[w].net;
            let wires: Vec<WireId> = alive.iter().copied().filter(|&u| st.wires[u].net != net && (tracks[u].pts.iter().any(|&q| inb(q)) || tracks[u].pts.windows(2).any(|x| inb((x[0] + x[1]) * 0.5)))).collect();
            // The traversals the via may take: the plan's range (with [vias] between_crossings
            // strictly between the events, never a crossing's triangle).
            let (ka, kb) = pl.vias.get(i).map_or((ka, kb), |&(a, b)| (a, b.max(a)));
            // M3 slack: the crossers bounding the window keep the plan's freedom (a crosser
            // below the via keeps the window's upper end as its reference, and the reverse).
            let lanes: Vec<(WireId, Vec2, Vec<Vec<Vec2>>)> = bound.iter().filter(|_| cx.site_slack > 0.0).map(|&(o, below, ko)| (o, tr.at(if below { hi } else { lo }), lanes_of(w, o, ko))).filter(|x| !x.2.is_empty()).collect();
            let holes: Vec<usize> = (0..st.proj.holes.len()).filter(|&h| inb(st.proj.holes[h].0)).collect();
            vs.push(V { w, i, lo, hi, ka, kb, near: Near { obs, wires, holes, lanes, lane: lane_table(st, w, ka, kb, (cx.clear)(net)) }, pinched });
            sites.push(Site { wire: w, i, k, p });
            bounds.push((lo, hi));
        }
        if cx.pair_room {
            let c = (cx.clear)(wnet);
            for i in 1..bounds.len() {
                let (a, b) = (bounds[i - 1].1.min(bounds[i].0), bounds[i - 1].1.max(bounds[i].0));
                let x: f64 = x_arcs.iter().filter(|&&(arc, _)| arc >= a - 1.0 && arc <= b + 1.0).map(|&(_, o)| st.wires[o].w + c.max((cx.clear)(st.wires[o].net))).sum();
                if x > 0.0 {
                    pair.insert((w, i - 1), x);
                }
            }
        }
    }
    rep.vias = vs.len();
    let start: Vec<Site> = sites.clone();
    for _sweep in 0..2 {
        for (vi, v) in vs.iter().enumerate() {
            crate::control::pause_point(); // pause-button: seconds per sweep on a large board, no stop test
            let net = st.wires[v.w].net;
            let (rv, c) = ((cx.via_r)(net), (cx.clear)(net));
            let tr = &tracks[v.w];
            let turn_k: Vec<usize> = st.wires[v.w].turns.iter().map(|t| t.0).collect();
            let ok_k = |k: usize| k >= v.ka && k <= v.kb && !turn_k.contains(&k) && !st.proj.tri_out[st.wires[v.w].tris[k.min(st.wires[v.w].tris.len() - 1)]];
            let cur = sites[vi];
            let (rc, gc, pc, _) = gap_at(cx, &tracks, &v.near, &sites, &pair, (v.w, v.i), net, rv, c, cur.k, cur.p);
            // A site is allowed when it predicts no violation, or none worse than the old site
            // (maximin); graded (E): every site, judged by its deficit price first (gating the
            // graded price by the maximin rule brought esp IO9_BOOT's short back: §7).
            let rule_ok = |r: f64| site_allowed(cx.graded, r, rc);
            // via-reloc-pack: the overflow its traversal adds to the plan's packing (the model as
            // the vias are now), and the wire length through the site: the legs to the wire's
            // neighbouring vias or ends (Dayan & Dai 1991 p. 2, the Weber sum; shortcut: straight
            // legs, not the per-layer taut leg of p. 5; upgrade when a leg round a both-layer
            // obstacle mis-prices).
            let over_t = pack.as_deref_mut().map_or_else(Vec::new, |pk| pk.over(v.w, v.i, v.ka, v.kb));
            let over_of = |k: usize| if over_t.is_empty() { Some(0.0) } else { k.checked_sub(v.ka).and_then(|j| over_t.get(j).copied().flatten()) };
            let same = |u: usize| vs.get(u).filter(|x| x.w == v.w).map(|_| sites[u].p);
            let prev = vi.checked_sub(1).and_then(same).or(tr.pts.first().copied()).unwrap_or(cur.p);
            let next = same(vi + 1).or(tr.pts.last().copied()).unwrap_or(cur.p);
            let pr = &cx.price;
            let len_w = pr.length_mm * (st.wires[v.w].w + st.wires[v.w].s) / pr.ws0 / 1e6;
            // The site's price (mm): deficit (graded only), overflow, room (via squeeze on the force
            // gap `g`: the via's own pads take room too, so the length does not pull it into them),
            // length. The room keeps grading below a gap of 0 (`squeeze_amount` without its cap at
            // 1): a site already in deficit must not lose to length alone (qm JS_INTA_5V moved onto
            // its own pad centre for 0.023 mm, vfy-via-reloc-pack F3).
            let room = |g: f64| if rv > 0.0 { ((2.0 * rv - g) / (2.0 * rv)).max(0.0) } else { 0.0 };
            let cost = |k: usize, p: Vec2, sites: &[Site], g: f64| -> f64 {
                let def = if cx.graded { pr.viol_mm * deficit_cost(cx, &tracks, &v.near, sites, (v.w, v.i), net, rv, c, k, p) } else { 0.0 };
                def + pr.over_mm * over_of(k).unwrap_or(0.0) + pr.squeeze_mm * room(g) + len_w * ((p - prev).len() + (next - p).len())
            };
            let eval = |s: f64, sites: &[Site]| -> Option<(f64, f64, usize, Vec2, f64)> {
                let k = tr.trav(s);
                if !ok_k(k) || over_of(k).is_none() {
                    return None;
                }
                let p = tr.at(s);
                let (r, g, pot, _) = gap_at(cx, &tracks, &v.near, sites, &pair, (v.w, v.i), net, rv, c, k, p);
                rule_ok(r).then(|| (g, pot, k, p, cost(k, p, sites, g)))
            };
            // E: a lower price wins (by more than 1e-6 of one violation); at an equal price the
            // maximin (ties: the least potential), as before.
            let better = |a: &(f64, f64, usize, Vec2, f64), b: &(f64, f64, usize, Vec2, f64)| a.4 < b.4 - 1e-6 || (a.4 <= b.4 + 1e-6 && (a.0 > b.0 + 1.0 || (a.0 > b.0 - 1.0 && a.1 < b.1 - 1e-12)));
            let mut best = (gc, pc, cur.k, cur.p, cost(cur.k, cur.p, &sites, gc));
            let span = v.hi - v.lo;
            let mut best_s = None;
            for j in 0..=SAMPLES {
                let s = v.lo + span * j as f64 / SAMPLES as f64;
                if let Some(e) = eval(s, &sites) {
                    if better(&e, &best) {
                        best = e;
                        best_s = Some(s);
                    }
                }
            }
            // Refine around the best sample (golden-section style shrinking steps).
            if let Some(mut s0) = best_s {
                let mut h = span / SAMPLES as f64;
                for _ in 0..24 {
                    h *= 0.5;
                    for s in [s0 - h, s0 + h] {
                        if s < v.lo || s > v.hi {
                            continue;
                        }
                        if let Some(e) = eval(s, &sites) {
                            if better(&e, &best) {
                                best = e;
                                s0 = s;
                            }
                        }
                    }
                }
            }
            // TW6 D: a via whose site predicts a violation moves only for a larger smallest gap.
            if cx.pair_room && rc < 0.0 && best.0 <= gc + 1.0 {
                best = (gc, pc, cur.k, cur.p, cost(cur.k, cur.p, &sites, gc));
            }
            if crate::dbg::on("TOPO_VIAREL") && (best.3 - cur.p).len() > 1.0 {
                eprintln!("VIARELCOST wire {} via {} k {} -> {} cost {:.3} -> {:.3} mm (overflow {:.3} -> {:.3})", v.w, v.i, cur.k, best.2, cost(cur.k, cur.p, &sites, gc), best.4, over_of(cur.k).unwrap_or(0.0), over_of(best.2).unwrap_or(0.0));
            }
            sites[vi] = Site { wire: v.w, i: v.i, k: best.2, p: best.3 };
            if best.2 != cur.k {
                if let Some(pk) = pack.as_deref_mut() {
                    pk.take(v.w, v.i, best.2);
                }
            }
        }
    }
    // grid-snap: the via grid after the force balance (graded: a site off the grid pays the
    // `off_grid` price in smallest gap; Gauss-Seidel like the sweeps, each via sees the others'
    // sites as they are now).
    if let Some((lat, price)) = cx.grid {
        for (vi, v) in vs.iter().enumerate() {
            crate::control::pause_point(); // pause-button: seconds per sweep on a large board, no stop test
            let net = st.wires[v.w].net;
            let (rv, c) = ((cx.via_r)(net), (cx.clear)(net));
            let tr = &tracks[v.w];
            let turn_k: Vec<usize> = st.wires[v.w].turns.iter().map(|t| t.0).collect();
            let cur = sites[vi];
            // r2: the grid point stays in the triangle of the via's site, so the plan's crossings
            // and cuts round the via are those it was priced with (only its spot in the triangle
            // moves); its traversal is the site's own
            let wt = &st.wires[v.w].tris;
            let ct = wt[cur.k.min(wt.len() - 1)];
            let site_ok = cur.k >= v.ka && cur.k <= v.kb && !turn_k.contains(&cur.k) && !st.proj.tri_out[ct];
            let in_cell = |q: Vec2| tri_holds(st.proj, ct, q);
            let gap = |p: Vec2, sites: &[Site]| {
                let g = gap_at(cx, &tracks, &v.near, sites, &pair, (v.w, v.i), net, rv, c, cur.k, p);
                (g.0, g.1, g.2)
            };
            if let Some((_, p)) = grid_site(&lat, price, tr, v.lo, v.hi, cur.p, &|_| site_ok, &in_cell, &|p| gap(p, &sites)) {
                rep.gridded += 1;
                rep.grid_moves.push((v.w, v.i, cur));
                sites[vi] = Site { wire: v.w, i: v.i, k: cur.k, p };
            }
        }
    }
    let mut out = BTreeMap::new();
    for (vi, v) in vs.iter().enumerate() {
        crate::control::pause_point(); // pause-button: seconds per sweep on a large board, no stop test
        let s = sites[vi];
        let net = st.wires[v.w].net;
        let (rv, c) = ((cx.via_r)(net), (cx.clear)(net));
        let (g0, _, _, _) = gap_at(cx, &tracks, &v.near, &start, &pair, (v.w, v.i), net, rv, c, start[vi].k, start[vi].p);
        let (g1, _, _, g1_moving) = gap_at(cx, &tracks, &v.near, &sites, &pair, (v.w, v.i), net, rv, c, s.k, s.p);
        if (s.p - start[vi].p).len() > 1.0 {
            rep.moved += 1;
            rep.gap_gain += g1 - g0;
            rep.moves.push((v.w, v.i, start[vi].p, s.p, g0, g1));
        }
        if let Some(pl) = plans.get_mut(&v.w) {
            if let Some(a) = pl.at.get_mut(v.i) {
                *a = s.k;
            }
        }
        // V0 (via_fold): a deficit against the board's static copper alone (a pad, a keepout, the
        // edge, a drill) leaves the site the wires' balance point: the drawing's search leaves the
        // static copper nearest to it (`missed`); only the plan's own copper makes it tight
        if g1_moving < 0.0 || v.pinched {
            rep.tight.push((v.w, v.i));
        }
        out.insert((v.w, v.i), (s.k, s.p));
    }
    (out, rep)
}

/// grid-snap: the via site on the via grid for a via at `cur` on track `tr` (its interval
/// `lo..hi`): of the four points of `cur`'s grid cell, the one with the largest smallest gap whose
/// nearest track point lies in the interval at a traversal `ok_k` allows, that predicts no
/// violation (`gap(p).0 >= 0`) and loses at most `price x amount(cur)` of smallest gap
/// (`gap(p).1`) against `cur` (graded: the farther `cur` is off the grid, the more gap the grid
/// may take; never a violation) and that `ok_q` allows (r2: inside the site's triangle). None:
/// `cur` stays (on the grid already, or no such point).
/// The via leaves its track by at most half the cell diagonal; the drawing goes through it.
/// O(4 gap queries).
#[allow(clippy::too_many_arguments)]
pub fn grid_site(lat: &super::gridsnap::Lattice, price: f64, tr: &Track, lo: f64, hi: f64, cur: Vec2, ok_k: &dyn Fn(usize) -> bool, ok_q: &dyn Fn(Vec2) -> bool, gap: &dyn Fn(Vec2) -> (f64, f64, f64)) -> Option<(usize, Vec2)> {
    let a = lat.amount(cur);
    if a <= 0.0 || tr.pts.len() < 2 {
        return None;
    }
    let g0 = gap(cur).1;
    let mut best: Option<(f64, usize, Vec2)> = None;
    for q in lat.cell(cur) {
        // the nearest point of the track: its arc length (the via's traversal)
        let mut near = (f64::INFINITY, 0.0);
        for (i, w) in tr.pts.windows(2).enumerate() {
            let (d, f) = seg_point(q, w[0], w[1]);
            if d < near.0 {
                near = (d, tr.cum[i] + (f - w[0]).len());
            }
        }
        if near.1 < lo || near.1 > hi {
            continue;
        }
        let k = tr.trav(near.1);
        if !ok_k(k) || !ok_q(q) {
            continue;
        }
        let (r, g, _) = gap(q);
        if r < 0.0 || g + price * a < g0 {
            continue;
        }
        if best.is_none_or(|b| g > b.0 + 1.0) {
            best = Some((g, k, q));
        }
    }
    best.map(|b| (b.1, b.2))
}

/// grid-snap r2: `q` lies in triangle `t` of the projection (on its sides too, 1 nm). O(1).
fn tri_holds(pr: &super::state::Projection, t: usize, q: Vec2) -> bool {
    let [a, b, c] = pr.tris[t].map(|v| pr.pos[v]);
    let s = |u: Vec2, w: Vec2| (w - u).cross(q - u);
    let (x, y, z) = (s(a, b), s(b, c), s(c, a));
    let tol = 1.0 * ((b - a).len() + (c - b).len() + (a - c).len());
    (x >= -tol && y >= -tol && z >= -tol) || (x <= tol && y <= tol && z <= tol)
}

/// A junction the plan moved ([`relocate_junctions`]).
#[derive(Clone, Debug, PartialEq)]
pub struct JMove {
    /// `"free"`: a T-point on a trunk moved towards the Fermat point of its arms; `"pad_out"`: a
    /// junction at a pad (two wires ending there) pulled out of the pad; `"into_pad"`: a T-point
    /// that goes into its trunk's end pad (an angle >= 120 degrees there).
    pub kind: &'static str,
    /// The wire drawn through the new point (split there) and its traversal; `None` for
    /// `into_pad` (the trunk is drawn as before).
    pub trunk: Option<(WireId, usize)>,
    /// The wire that ends at the new point, and which end.
    pub branch: (WireId, usize),
    /// The vertex of the old junction (a T-point's vertex or the pad centre).
    pub vertex: usize,
    pub from: Vec2,
    pub at: Vec2,
    /// Length saved by the arms (nm).
    pub gain: f64,
    /// Fraction of the way to the Fermat point taken (1 = all; less where the arms would come too
    /// near other copper).
    pub t: f64,
}

/// What the junction relocation needs of the board.
pub struct JCtx<'a> {
    pub st: &'a State<'a>,
    pub clear: &'a dyn Fn(i32) -> f64,
    /// Layer of each run of each wire's plan (wire -> layers in wire order) and its via
    /// traversals.
    pub plans: &'a BTreeMap<WireId, super::draw::Plan>,
    /// The drawing is octilinear: the junction goes to the point of least octilinear length
    /// ([`fermat_octi`]) instead of the Euclidean Fermat point (its legs are drawn at 0 / 45 / 90
    /// degrees, where the 120 degree point is not the shortest).
    pub octi: bool,
}

/// Clearance shortfall (nm, summed) of the arms `(from, to, wire)` against the obstacles of other
/// nets and the other nets' tracks; 0 = every arm keeps its clearance. O(arms x near copper).
fn arms_short(cx: &JCtx, tracks: &[Track], obs: &[usize], wires: &[WireId], arms: &[(Vec2, Vec2, WireId)]) -> f64 {
    let st = cx.st;
    let mut short = 0.0;
    for &(a, b, w) in arms {
        let wi = &st.wires[w];
        let c = (cx.clear)(wi.net);
        for &o in obs {
            let ob = &st.proj.obstacles[o];
            if ob.net == Some(wi.net) {
                continue;
            }
            let req = 0.5 * wi.w + if ob.bare { ob.clear } else { c.max(ob.clear) };
            let n = ob.poly.len();
            let inside = super::state::point_in_poly(a, &ob.poly) || super::state::point_in_poly(b, &ob.poly);
            let d = if inside { 0.0 } else { (0..n).map(|i| seg_seg(a, b, ob.poly[i], ob.poly[(i + 1) % n])).fold(f64::INFINITY, f64::min) };
            short += (req - d).max(0.0);
        }
        for &u in wires {
            let wu = &st.wires[u];
            if wu.net == wi.net {
                continue;
            }
            let req = 0.5 * wi.w + 0.5 * wu.w + c.max(wu.s);
            let d = tracks[u].pts.windows(2).map(|x| seg_seg(a, b, x[0], x[1])).fold(f64::INFINITY, f64::min);
            short += (req - d).max(0.0);
        }
    }
    short
}

/// The run layer of `plan` at traversal `k` (`None` inside a via interval).
fn layer_at(plan: &super::draw::Plan, k: usize) -> Option<usize> {
    let mut l = plan.layers[0];
    for (i, &(ka, kb)) in plan.vias.iter().enumerate() {
        if k > kb.max(ka) {
            l = plan.layers[i + 1];
        } else if k >= ka {
            return None;
        } else {
            break;
        }
    }
    Some(l)
}

/// Move the junctions of the net trees (module doc; `[search] branch_relocate`). Per T-point of
/// a trunk (`tree::junctions`): the Fermat point of the three arms' first corners (taut paths of
/// the plan); per pad where exactly two wires of its net end: the Fermat point of the pad centre
/// and the two first corners, when the angle at the pad is below 120 degrees. The point is drawn
/// back along the way from the old junction until the arms keep their clearances (homotopic
/// move, Dayan & Dai 1991 p. 5). Only where the arms at the junction share one layer (no via at
/// the junction). Returns the moves with a length gain above 1 um. O(junctions x near copper).
pub fn relocate_junctions(cx: &JCtx) -> Vec<JMove> {
    let st = cx.st;
    let pr = st.proj;
    let mut out = Vec::new();
    let alive: Vec<WireId> = (0..st.wires.len()).filter(|&w| st.wires[w].alive).collect();
    let mut tracks: Vec<Track> = vec![Track::default(); st.wires.len()];
    for &w in &alive {
        tracks[w] = Track::of(st, w);
    }
    let near = |pts: &[Vec2], net: i32| -> (Vec<usize>, Vec<WireId>) {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for q in pts {
            x0 = x0.min(q.x);
            y0 = y0.min(q.y);
            x1 = x1.max(q.x);
            y1 = y1.max(q.y);
        }
        let m = 2.0e6;
        let inb = |q: Vec2| q.x >= x0 - m && q.x <= x1 + m && q.y >= y0 - m && q.y <= y1 + m;
        let ovl = |ps: &[Vec2]| {
            let (mut a0, mut b0, mut a1, mut b1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
            for q in ps {
                a0 = a0.min(q.x);
                b0 = b0.min(q.y);
                a1 = a1.max(q.x);
                b1 = b1.max(q.y);
            }
            a0 <= x1 + m && a1 >= x0 - m && b0 <= y1 + m && b1 >= y0 - m
        };
        let obs = (0..pr.obstacles.len()).filter(|&o| ovl(&pr.obstacles[o].poly) || inb(pr.obstacles[o].center)).collect();
        let ws = alive.iter().copied().filter(|&u| st.wires[u].net != net && ovl(&tracks[u].pts)).collect();
        (obs, ws)
    };
    let tri_has = |t: usize, p: Vec2| {
        let [a, b, c] = pr.tris[t].map(|v| pr.pos[v]);
        let s1 = (b - a).cross(p - a);
        let s2 = (c - b).cross(p - b);
        let s3 = (a - c).cross(p - c);
        (s1 >= 0.0 && s2 >= 0.0 && s3 >= 0.0) || (s1 <= 0.0 && s2 <= 0.0 && s3 <= 0.0)
    };
    // The traversal of `w` near `k` whose triangle holds `p` (else `k`).
    let trav_of = |w: WireId, k: usize, p: Vec2| -> usize {
        let tris = &st.wires[w].tris;
        let lo = k.saturating_sub(6);
        let hi = (k + 6).min(tris.len() - 1);
        (lo..=hi).filter(|&j| tri_has(tris[j], p)).min_by_key(|&j| j.abs_diff(k)).unwrap_or(k)
    };
    let clamp = |j0: Vec2, f: Vec2, arms_of: &dyn Fn(Vec2) -> Vec<(Vec2, Vec2, WireId)>, obs: &[usize], ws: &[WireId]| -> (f64, Vec2) {
        let s0 = arms_short(cx, &tracks, obs, ws, &arms_of(j0));
        let ok = |t: f64| arms_short(cx, &tracks, obs, ws, &arms_of(j0 + (f - j0) * t)) <= s0 + 1.0;
        if ok(1.0) {
            return (1.0, f);
        }
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..24 {
            let m = 0.5 * (lo + hi);
            if ok(m) {
                lo = m;
            } else {
                hi = m;
            }
        }
        (lo, j0 + (f - j0) * lo)
    };
    // T-points on trunks.
    for (bw, end, tw, k, v) in super::tree::junctions(st) {
        let (Some(pt), Some(pb)) = (cx.plans.get(&tw), cx.plans.get(&bw)) else { continue };
        let j0 = pr.pos[v];
        let tp = &tracks[tw].pts;
        // The junction on the trunk's path: a corner of it, or a point on one of its segments
        // (a straight trunk through a free Steiner point); `before` / `after` = the path on
        // either side of it.
        if tp.len() < 2 {
            continue;
        }
        let Some((si, d)) = (0..tp.len() - 1).map(|i| (i, seg_point(j0, tp[i], tp[i + 1]).0)).min_by(|a, b| a.1.total_cmp(&b.1)) else { continue };
        if d > 1e3 {
            continue;
        }
        let (before, after) = (&tp[..=si], &tp[si + 1..]);
        let bp = &tracks[bw].pts;
        if bp.len() < 2 {
            continue;
        }
        // Corners within the trunk's own clearance ring round the junction vertex (the taut path
        // turns round it, measured 5.4 with the Steiner grid: a corner 0.25 mm from the T) are
        // no arm ends: 2 x (width + clearance) of the trunk.
        let ring = 2.0 * (st.wires[tw].w + st.wires[tw].s).max(1e3);
        let Some(arm) = first_away(bp, end, j0, ring) else { continue };
        let (Some(prev), Some(next)) = (first_away(before, 1, j0, ring), first_away(after, 0, j0, ring)) else { continue };
        // The tee keeps one layer (no via at the junction).
        let lt = layer_at(pt, k);
        let lb = if end == 0 { pb.layers.first().copied() } else { pb.layers.last().copied() };
        if lt.is_none() || lt != lb {
            continue;
        }
        let f = if cx.octi { fermat_octi(&[prev, next, arm]) } else { fermat(&[prev, next, arm]) };
        let (twi, bwi) = (&st.wires[tw], &st.wires[bw]);
        let pad_end = |q: Vec2| -> bool {
            [(twi.a, twi.pa), (twi.b, twi.pb)].iter().any(|&(vv, o)| o != super::state::NO_OBS && (pr.pos[vv] - q).len() < 1.0)
        };
        let d = |a: Vec2| if cx.octi { len8(a) } else { a.len() };
        let len_of = |p: Vec2| d(p - prev) + d(p - next) + d(p - arm);
        if (f - prev).len() < 1.0 || (f - next).len() < 1.0 {
            // An angle >= 120 degrees at a trunk corner: when the corner is the trunk's pad, the
            // junction goes into that pad (the branch starts there).
            let q = if (f - prev).len() < 1.0 { prev } else { next };
            if pad_end(q) {
                let (obs, ws) = near(&[q, arm, j0], bwi.net);
                let arms_q = |p: Vec2| vec![(p, arm, bw)];
                if arms_short(cx, &tracks, &obs, &ws, &arms_q(q)) <= arms_short(cx, &tracks, &obs, &ws, &arms_q(j0)) + 1.0 {
                    let gain = len_of(j0) - len_of(q);
                    out.push(JMove { kind: "into_pad", trunk: None, branch: (bw, end), vertex: v, from: j0, at: q, gain: gain.max(0.0), t: 1.0 });
                }
            }
            continue;
        }
        if (f - arm).len() < 1.0 {
            // The branch's own corner takes the junction (its far pad or a bend): drawn as before.
            continue;
        }
        let (obs, ws) = near(&[prev, next, arm, j0, f], twi.net);
        let arms_of = |p: Vec2| vec![(prev, p, tw), (p, next, tw), (p, arm, bw)];
        let (t, at) = clamp(j0, f, &arms_of, &obs, &ws);
        let gain = len_of(j0) - len_of(at);
        if gain > 1e3 {
            out.push(JMove { kind: "free", trunk: Some((tw, trav_of(tw, k, at))), branch: (bw, end), vertex: v, from: j0, at, gain, t });
        }
    }
    // Junctions at pads: two wires of the net end at one pad centre.
    let mut at_pad: BTreeMap<usize, Vec<(WireId, usize)>> = BTreeMap::new();
    for &w in &alive {
        let wi = &st.wires[w];
        for (end, (vv, o)) in [(wi.a, wi.pa), (wi.b, wi.pb)].into_iter().enumerate() {
            if o != super::state::NO_OBS {
                at_pad.entry(vv).or_default().push((w, end));
            }
        }
    }
    let turned: std::collections::BTreeSet<usize> = alive.iter().flat_map(|&w| st.wires[w].turns.iter().map(|t| t.1)).collect();
    for (&v, ends) in &at_pad {
        if ends.len() != 2 || turned.contains(&v) {
            continue;
        }
        let ((w1, e1), (w2, e2)) = (ends[0], ends[1]);
        let (Some(p1), Some(p2)) = (cx.plans.get(&w1), cx.plans.get(&w2)) else { continue };
        let l1 = if e1 == 0 { p1.layers.first() } else { p1.layers.last() };
        let l2 = if e2 == 0 { p2.layers.first() } else { p2.layers.last() };
        if l1 != l2 {
            continue;
        }
        let q = pr.pos[v];
        let (t1, t2) = (&tracks[w1].pts, &tracks[w2].pts);
        if t1.len() < 2 || t2.len() < 2 {
            continue;
        }
        // The arm's first corner away from the pad (a taut path can repeat its end point).
        let (Some(c1), Some(c2)) = (first_away(t1, e1, q, 1e3), first_away(t2, e2, q, 1e3)) else { continue };
        let f = if cx.octi { fermat_octi(&[q, c1, c2]) } else { fermat(&[q, c1, c2]) };
        if (f - q).len() < 1.0 || (f - c1).len() < 1.0 || (f - c2).len() < 1.0 {
            continue;
        }
        let net = st.wires[w1].net;
        let (obs, ws) = near(&[q, c1, c2, f], net);
        let arms_of = |p: Vec2| vec![(c1, p, w1), (p, q, w1), (p, c2, w2)];
        let (t, at) = clamp(q, f, &arms_of, &obs, &ws);
        let d = |a: Vec2| if cx.octi { len8(a) } else { a.len() };
        let len_of = |p: Vec2| d(p - q) + d(p - c1) + d(p - c2);
        let gain = len_of(q) - len_of(at);
        if gain <= 1e3 {
            continue;
        }
        // The first wire is drawn through the point (split in the traversal holding it, inside
        // its end run: no via between the point and the pad).
        let n1 = st.wires[w1].passes.len();
        let k_end = if e1 == 0 { 0 } else { n1 };
        let k1 = trav_of(w1, k_end, at);
        let vk: Vec<usize> = p1.vias.iter().flat_map(|&(a, b)| [a, b]).collect();
        let inside_end_run = if e1 == 0 { vk.iter().all(|&x| x > k1) } else { vk.iter().all(|&x| x < k1) };
        let k2 = trav_of(w2, if e2 == 0 { 0 } else { st.wires[w2].passes.len() }, at);
        let vk2: Vec<usize> = p2.vias.iter().flat_map(|&(a, b)| [a, b]).collect();
        let inside2 = if e2 == 0 { vk2.iter().all(|&x| x > k2) } else { vk2.iter().all(|&x| x < k2) };
        if !inside_end_run || !inside2 {
            continue;
        }
        out.push(JMove { kind: "pad_out", trunk: Some((w1, k1)), branch: (w2, e2), vertex: v, from: q, at, gain, t });
    }
    out
}

/// The first point of `t` from its start (`end == 0`) or from its end (else) farther than `r`
/// (nm) from `q`: an arm's first corner away from its junction (a taut path can repeat a point,
/// and turns round the junction's own vertex at the clearance).
fn first_away(t: &[Vec2], end: usize, q: Vec2, r: f64) -> Option<Vec2> {
    let far = |p: &&Vec2| (**p - q).len() > r;
    if end == 0 {
        t.iter().find(far).copied()
    } else {
        t.iter().rev().find(far).copied()
    }
}

/// The Fermat (Weber) point of `pts` with unit weights by the force iteration of Dayan & Dai 1991
/// pp. 2-3 (each arm pulls with a unit force; the point moves along the combined force by a step
/// that shrinks), starting at the centroid. When an angle of the triangle is >= 120 degrees the
/// point is that vertex (EDN 2013). O(iterations x |pts|).
pub fn fermat(pts: &[Vec2]) -> Vec2 {
    if pts.len() == 3 {
        for i in 0..3 {
            let (a, o, b) = (pts[(i + 1) % 3], pts[i], pts[(i + 2) % 3]);
            if angle_deg(a, o, b) >= 120.0 {
                return o;
            }
        }
    }
    let n = pts.len().max(1) as f64;
    let mut s = pts.iter().fold(Vec2 { x: 0.0, y: 0.0 }, |a, &p| a + p) * (1.0 / n);
    let scale = pts.iter().map(|&p| (p - s).len()).fold(0.0, f64::max).max(1.0);
    let mut step = 0.25 * scale;
    for _ in 0..400 {
        let mut f = Vec2 { x: 0.0, y: 0.0 };
        for &p in pts {
            if let Some(u) = (p - s).unit() {
                f = f + u;
            }
        }
        let m = f.len();
        if m < 1e-9 || step < 1.0 {
            break;
        }
        let cand = s + f * (step / m);
        let len = |q: Vec2| pts.iter().map(|&p| (p - q).len()).sum::<f64>();
        if len(cand) < len(s) {
            s = cand;
        } else {
            step *= 0.5;
        }
    }
    s
}

/// Octilinear length of `d` (0 / 45 / 90 degree legs): `max(|x|, |y|) + (sqrt 2 - 1) min(|x|, |y|)`.
pub fn len8(d: Vec2) -> f64 {
    let (x, y) = (d.x.abs(), d.y.abs());
    x.max(y) + (std::f64::consts::SQRT_2 - 1.0) * x.min(y)
}

/// The point of least octilinear length to `pts` (the junction of an octilinear tree; pattern
/// `branch_point_relocate`, octilinear note: x = 8.0): the octilinear sum is convex, so a pattern
/// search over the eight directions with shrinking steps from the Euclidean Fermat point reaches
/// its minimum; ties (flat regions) go to the least Euclidean length. O(iterations x |pts|).
pub fn fermat_octi(pts: &[Vec2]) -> Vec2 {
    let f = |q: Vec2| pts.iter().map(|&p| len8(p - q)).sum::<f64>() + 1e-4 * pts.iter().map(|&p| (p - q).len()).sum::<f64>();
    let mut s = fermat(pts);
    let mut best = f(s);
    let mut step = pts.iter().map(|&p| (p - s).len()).fold(0.0, f64::max).max(1.0) * 0.5;
    let dirs: Vec<Vec2> = (0..8).map(|i| Vec2 { x: (i as f64 * std::f64::consts::FRAC_PI_4).cos(), y: (i as f64 * std::f64::consts::FRAC_PI_4).sin() }).collect();
    while step > 0.5 {
        let mut moved = false;
        for &d in &dirs {
            let c = s + d * step;
            let v = f(c);
            if v < best - 1e-9 {
                best = v;
                s = c;
                moved = true;
            }
        }
        if !moved {
            step *= 0.5;
        }
    }
    // Snap onto a terminal it reached (within the last step).
    pts.iter().copied().find(|&p| (p - s).len() < 2.0).unwrap_or(s)
}

/// The angle at `o` between `o -> a` and `o -> b`, degrees.
pub fn angle_deg(a: Vec2, o: Vec2, b: Vec2) -> f64 {
    let (u, v) = (a - o, b - o);
    let d = (u.len() * v.len()).max(1e-12);
    (u.dot(v) / d).clamp(-1.0, 1.0).acos().to_degrees()
}

/// draw-loss-shorts D (r6, lead 2026-11-28: reserve planned room, graded, never a free reuse): the
/// short a via of diameter `dv` adds by taking free room `room` (nm, [`draw::Drawer::via_room`]:
/// drawn copper and the planned chords of the wires through its triangle) below 0: a violation as
/// deep as the deficit over the via's diameter, ramped from 0 at room 0 ([`super::viaopt::short_ramp`]).
/// The undrawn wire whose room it takes is then forced across or into it. O(1).
pub(crate) fn room_short(room: f64, dv: f64) -> f64 {
    if room >= 0.0 {
        return 0.0;
    }
    super::viaopt::short_ramp(-room, super::factors::violation_amount(-room, dv))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2 { x: x * 1e6, y: y * 1e6 }
    }

    #[test]
    fn fermat_point_of_the_branch_pattern_and_the_wide_angle_vertex() {
        // scratch/via-patterns/branch_point_relocate (KiCad y down; the angles do not care).
        let f = fermat(&[v(3.0, 2.0), v(3.0, 12.0), v(17.0, 7.0)]);
        assert!((f - v(5.8868, 7.0)).len() < 0.002e6, "{:?}", f);
        let p = [v(3.0, 2.0), v(3.0, 12.0), v(17.0, 7.0)];
        for i in 0..3 {
            let a = angle_deg(p[(i + 1) % 3], f, p[(i + 2) % 3]);
            assert!((a - 120.0).abs() < 0.1, "{a}");
        }
        // branch_point_into_pad: the angle at M is 133.6 degrees, so M is the point.
        let m = v(10.0, 6.0);
        assert_eq!(fermat(&[v(3.0, 3.0), m, v(17.0, 3.0)]), m);
        // The octilinear junction of branch_point_relocate (expected.json octilinear note): x = 8.
        let o = fermat_octi(&[v(3.0, 2.0), v(3.0, 12.0), v(17.0, 7.0)]);
        assert!((o - v(8.0, 7.0)).len() < 0.01e6, "{:?}", o);
        let tot: f64 = [v(3.0, 2.0), v(3.0, 12.0), v(17.0, 7.0)].iter().map(|&p| len8(p - o)).sum();
        assert!((tot - 23.1421e6).abs() < 0.01e6, "{tot}");
    }

    /// grid-snap: the via goes to the point of its grid cell with the largest gap that predicts
    /// no violation, loses at most the price in gap and lies in its interval; a via on the grid
    /// stays; a gap loss above the price keeps it (graded by how far it is off).
    #[test]
    fn grid_site_takes_the_best_legal_cell_point() {
        let l = crate::topo::gridsnap::Lattice::new([254_000, 254_000], [0, 0]).unwrap();
        let g = 254_000.0;
        let v = |x: f64, y: f64| Vec2 { x, y };
        let tr = Track { pts: vec![v(0.0, 0.1 * g), v(10.0 * g, 0.1 * g)], cum: vec![0.0, 10.0 * g], sig: vec![0.0] };
        let cur = v(3.5 * g, 0.1 * g);
        let any = |_: usize| true;
        let all = |_: Vec2| true;
        // gap grows with y (copper below): the upper cell points have the larger gap
        let gap = |p: Vec2| (p.y + 50_000.0, p.y + 50_000.0, 0.0);
        let got = grid_site(&l, 0.15e6, &tr, 0.0, 10.0 * g, cur, &any, &all, &gap).expect("a grid site");
        assert!(l.on(got.1) && (got.1.y - g).abs() < 1.0, "{got:?}");
        // on the grid already: stays
        assert!(grid_site(&l, 0.15e6, &tr, 0.0, 10.0 * g, v(3.0 * g, 0.0), &any, &all, &gap).is_none());
        // every cell point predicts a violation: stays
        let bad = |p: Vec2| (if (p - cur).len() < 1.0 { 1.0 } else { -1.0 }, 0.0, 0.0);
        assert!(grid_site(&l, 0.15e6, &tr, 0.0, 10.0 * g, cur, &any, &all, &bad).is_none());
        // the gap falls off the grid faster than the price: stays (price 0: only an equal gap)
        let steep = |p: Vec2| (1.0, -(p - cur).len() * 10.0, 0.0);
        assert!(grid_site(&l, 0.15e6, &tr, 0.0, 10.0 * g, cur, &any, &all, &steep).is_none());
        // outside the interval: stays
        assert!(grid_site(&l, 0.15e6, &tr, 0.0, 1.0 * g, cur, &any, &all, &gap).is_none());
        // r2: a cell point outside the site's triangle (`ok_q`) is never taken: the lower one wins
        let low = |q: Vec2| q.y < 0.5 * g;
        let got = grid_site(&l, 0.15e6, &tr, 0.0, 10.0 * g, cur, &any, &low, &gap).expect("the lower grid site");
        assert!(l.on(got.1) && got.1.y.abs() < 1.0, "{got:?}");
    }

    /// draw-loss-shorts E: the deficit price is 0 with room, grows with the deficit, faster the
    /// deeper it is (convex: two half deficits cost less than one whole), 2 at one clearance.
    /// draw-loss-shorts r2 (E): a site is priced at its cheapest via size; a smaller size that
    /// keeps the rules makes the site free (esp Net-(D6-Pad2): the 0.8 mm via 0.115 mm short of
    /// the rule, the 0.4 mm one legal), and sizes after a free one are not priced.
    #[test]
    fn site_price_is_the_cheapest_via_size() {
        use std::cell::Cell;
        let n = Cell::new(0);
        let c = |v: f64| {
            let n = &n;
            move || {
                n.set(n.get() + 1);
                v
            }
        };
        assert_eq!(cheapest_size([c(2.383), c(0.0), c(7.0)].into_iter()), 0.0);
        assert_eq!(n.get(), 2, "no size priced after a free one");
        n.set(0);
        assert_eq!(cheapest_size([c(5.0), c(3.0)].into_iter()), 3.0);
        assert_eq!(cheapest_size([c(1.0), c(3.0)].into_iter()), 1.0);
        assert_eq!(cheapest_size([c(0.0), c(3.0)].into_iter()), 0.0);
        assert_eq!(cheapest_size(std::iter::empty::<fn() -> f64>()), f64::INFINITY);
    }

    /// draw-loss-shorts r3 (E): a fixed deficit costs a short, ramped: 0 without a deficit,
    /// continuous at 0 (no threshold), rising, near the full short price a few micrometres
    /// deep, never above it; the short price keeps the plan's proportion (step = the graded part
    /// at a deficit of one via diameter plus the clearance).
    #[test]
    fn short_ramp_is_continuous_and_reaches_the_short_price() {
        let (c, rv) = (0.2e6, 0.4e6);
        let short = short_price(rv, c);
        assert!((short - deficit_price(2.0 * rv + c, c)).abs() < 1e-9);
        assert!((short - 30.0).abs() < 1e-9, "(1.0/0.2)^2 + 1.0/0.2 = 30: {short}");
        assert_eq!(short_ramp(0.0, short), 0.0);
        assert_eq!(short_ramp(-1e5, short), 0.0);
        assert!(short_ramp(1.0, short) < 0.02, "1 nm: {}", short_ramp(1.0, short));
        assert!(short_ramp(4.0 * SHORT_RAMP_NM, short) > 0.98 * short);
        assert!(short_ramp(1e6, short) <= short);
        let mut last = 0.0;
        for i in 1..=50 {
            let p = short_ramp(i as f64 * 200.0, short);
            assert!(p > last, "{i}: {p} <= {last}");
            last = p;
        }
        // A site with a fixed deficit never ties a site with only pushable ones of the same
        // graded price: the short decides (qm: E moved ADV_DDCSDA's via from one pad deficit to
        // another; a push into a free wire is no short).
        assert!(short_ramp(0.05e6, short) + deficit_price(0.05e6, c) > deficit_price(0.15e6, c));
    }

    #[test]
    fn deficit_price_is_graded_and_convex() {
        let c = 0.2e6;
        assert_eq!(deficit_price(0.0, c), 0.0);
        assert_eq!(deficit_price(-0.1e6, c), 0.0);
        assert!((deficit_price(c, c) - 2.0).abs() < 1e-12);
        let mut last = 0.0;
        for i in 1..=40 {
            let p = deficit_price(i as f64 * 0.01e6, c);
            assert!(p > last, "{i}: {p} <= {last}");
            last = p;
        }
        assert!(2.0 * deficit_price(0.05e6, c) < deficit_price(0.1e6, c));
    }

    #[test]
    fn polyline_and_polygon_distances() {
        let sq = [v(0.0, 0.0), v(1.0, 0.0), v(1.0, 1.0), v(0.0, 1.0)];
        assert_eq!(dist_poly(v(0.5, 0.5), &sq), 0.0);
        assert!((dist_poly(v(2.0, 0.5), &sq) - 1e6).abs() < 1.0);
        assert!((dist_polyline(v(0.5, 1.0), &[v(0.0, 0.0), v(1.0, 0.0)]) - 1e6).abs() < 1.0);
        assert_eq!(seg_seg(v(0.0, 0.0), v(2.0, 2.0), v(0.0, 2.0), v(2.0, 0.0)), 0.0);
        assert!((seg_seg(v(0.0, 0.0), v(1.0, 0.0), v(0.0, 1.0), v(1.0, 1.0)) - 1e6).abs() < 1.0);
    }

    #[test]
    fn intervals_follow_the_label_changes() {
        let ev = [(1, 0.5, 0), (3, 0.2, 1), (5, 0.1, 1), (7, 0.9, 0)];
        assert_eq!(intervals(&ev), vec![(1, 0.5, 3, 0.2), (5, 0.1, 7, 0.9)]);
    }

    /// Tiny deterministic generator for the fuzz tests (xorshift64*).
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            (self.0.wrapping_mul(0x2545F4914F6CDD1D) >> 11) as f64 / (1u64 << 53) as f64
        }
        fn pt(&mut self) -> Vec2 {
            Vec2 { x: (self.next() * 20.0 - 10.0) * 1e6, y: (self.next() * 20.0 - 10.0) * 1e6 }
        }
    }

    /// Distance from `p` to the segment `a-b` by dense sampling (slow reference, error <= len / 8000).
    fn sampled_dist(p: Vec2, a: Vec2, b: Vec2) -> f64 {
        (0..=4000).map(|i| (p - (a + (b - a) * (i as f64 / 4000.0))).len()).fold(f64::INFINITY, f64::min)
    }

    /// thick-layer r5 L6 (rule 2): `seg_seg` (the test of `Drawer::taut_between`: `<= 0` = the taut
    /// track crosses the segment) against exact integer arithmetic for the proper crossing and a
    /// sampled distance otherwise.
    #[test]
    fn seg_seg_fuzz_against_exact_crossing_and_sampled_distance() {
        let mut rng = Rng(0xD1B54A32D192ED03);
        let (mut crossing, mut apart) = (0, 0);
        for _ in 0..3000 {
            let (a, b, c, d) = (rng.pt(), rng.pt(), rng.pt(), rng.pt());
            // exact: coordinates are whole nm after rounding, products fit i128
            let r = |q: Vec2| (q.x.round() as i128, q.y.round() as i128);
            let (ra, rb, rc, rd) = (r(a), r(b), r(c), r(d));
            let cr = |o: (i128, i128), p: (i128, i128), q: (i128, i128)| (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0);
            let sg = |v: i128| v.signum();
            let proper = sg(cr(rc, rd, ra)) * sg(cr(rc, rd, rb)) < 0 && sg(cr(ra, rb, rc)) * sg(cr(ra, rb, rd)) < 0;
            let (a, b, c, d) = (Vec2 { x: ra.0 as f64, y: ra.1 as f64 }, Vec2 { x: rb.0 as f64, y: rb.1 as f64 }, Vec2 { x: rc.0 as f64, y: rc.1 as f64 }, Vec2 { x: rd.0 as f64, y: rd.1 as f64 });
            let got = seg_seg(a, b, c, d);
            assert_eq!(seg_seg(c, d, a, b) <= 0.0, got <= 0.0, "symmetric {a:?} {b:?} {c:?} {d:?}");
            assert_eq!(seg_seg(b, a, d, c) <= 0.0, got <= 0.0, "reversed {a:?} {b:?} {c:?} {d:?}");
            if proper {
                assert!(got <= 0.0, "proper crossing missed {a:?} {b:?} {c:?} {d:?}: {got}");
                crossing += 1;
            } else {
                let want = [sampled_dist(a, c, d), sampled_dist(b, c, d), sampled_dist(c, a, b), sampled_dist(d, a, b)].into_iter().fold(f64::INFINITY, f64::min);
                assert!((got - want).abs() <= 0.002e6 + 1e-9, "{a:?} {b:?} {c:?} {d:?}: {got} against {want}");
                assert!(got > 0.0 || want < 0.002e6, "{a:?} {b:?} {c:?} {d:?}");
                apart += 1;
            }
        }
        assert!(crossing > 300 && apart > 300, "crossing {crossing}, apart {apart}");
    }

    /// thick-layer r5 L6: `Near::dist` against a slow reference: the taut track alone, or with M3
    /// slack the largest sampled distance over the allowed positions (the track and its shifted
    /// lanes whose side of `p` is the side of the reference point `r`), the taut track when none
    /// is allowed.
    #[test]
    fn near_dist_fuzz_against_the_sampled_lane_distance() {
        let mut rng = Rng(0x2545F4914F6CDD1D);
        let poly_dist = |p: Vec2, l: &[Vec2]| l.windows(2).map(|x| sampled_dist(p, x[0], x[1])).fold(f64::INFINITY, f64::min);
        let (mut with_lanes, mut taut_only) = (0, 0);
        for _ in 0..400 {
            let line = |rng: &mut Rng| -> Vec<Vec2> { (0..3 + (rng.next() * 2.0) as usize).map(|_| rng.pt()).collect() };
            let tr = line(&mut rng);
            let tracks = vec![Track { pts: tr.clone(), cum: Vec::new(), sig: Vec::new() }];
            let (p, rf) = (rng.pt(), rng.pt());
            let sh: Vec<Vec<Vec2>> = vec![line(&mut rng), line(&mut rng)];
            let have = rng.next() < 0.7;
            let near = Near { obs: Vec::new(), wires: vec![0], holes: Vec::new(), lanes: if have { vec![(0, rf, sh.clone())] } else { Vec::new() }, lane: Default::default() };
            let got = near.dist(&tracks, 0, p);
            let taut = poly_dist(p, &tr);
            let ok = |l: &Vec<Vec2>| super::super::refine::poly_side(l, p) * super::super::refine::poly_side(l, rf) >= 0.0;
            let want = if have {
                let ds: Vec<f64> = std::iter::once(&tr).chain(sh.iter()).filter(|l| ok(l)).map(|l| poly_dist(p, l)).collect();
                with_lanes += 1;
                ds.into_iter().fold(None, |a: Option<f64>, d| Some(a.map_or(d, |a| a.max(d)))).unwrap_or(taut)
            } else {
                taut_only += 1;
                taut
            };
            assert!((got - want).abs() <= 0.003e6, "{tr:?} {sh:?} p {p:?} r {rf:?}: {got} against {want}");
        }
        assert!(with_lanes > 200 && taut_only > 50, "{with_lanes} {taut_only}");
    }

    /// draw-loss-shorts r3 (E): the short is charged on the deficits the drawing cannot push
    /// away, each kind once: a foreign pad, another via, and the far side of a pushed wire that
    /// runs into a pad; a push into a free wire stays graded only. Board: net 1 (the via's,
    /// wire 1A) and net 2 (wire 2B) routed, a net-3 pad P at (12, 12) mm, 0.4 mm square.
    /// draw-loss-shorts E (verifier r1 mutant E6): graded allows a site deeper in deficit than the
    /// current one (its price decides); maximin allows only no violation or no worse one.
    #[test]
    fn graded_relocation_allows_every_site_maximin_only_no_worse() {
        assert!(site_allowed(true, -0.3e6, -0.1e6), "graded: a deeper deficit is allowed (priced)");
        assert!(!site_allowed(false, -0.3e6, -0.1e6), "maximin: a deeper deficit is refused");
        assert!(site_allowed(false, -0.1e6, -0.3e6), "maximin: a shallower deficit is allowed");
        assert!(site_allowed(false, -0.1e6, -0.1e6), "maximin: an equal deficit is allowed");
        assert!(site_allowed(false, 0.0, -0.3e6) && site_allowed(false, 0.05e6, 0.2e6), "maximin: no violation is allowed");
        assert!(site_allowed(true, 0.05e6, 0.2e6), "graded: every site");
    }

    /// via-room-split (via-site-truth r10, user 2026-11-30, KiCad `hole_to_hole`): a board drill
    /// (any net, so an own-net THT pad's hole too) binds the relocation's via room: the rule gap
    /// ([`gap_at`]) and the graded price with its short ([`deficit_cost_k`]) read
    /// `|p - hole| - hole radius - (drill / 2 + hole_to_hole)`, per via size. Board: two
    /// net-1 pads, no copper near the drill H (r 0.4 mm) at (12, 12) mm; via 0.4 / 0.3 mm, a
    /// 0.5 mm hole-to-hole rule (binds before the copper's 0.2 + 0.2), smaller size drill 0.2.
    #[test]
    fn a_board_drill_binds_the_via_by_hole_to_hole() {
        use crate::model::BoardModel;
        use crate::topo::board::{self, BuildOpts};
        let p = |v: f64| (v * 1e6) as i64;
        let pad = |i: usize, x: f64, y: f64| format!(r#"{{"uuid":"p{i}","ref":"U{i}","number":"1","net":1,"attr":"smd","center":[{x},{y}],"rotation_deg":0,"layers":[0],"shapes":{{"0":{{"kind":"rect","w":{s},"h":{s}}}}},"drill":null}}"#, x = p(x), y = p(y), s = p(0.4));
        let c4 = [(0.0, 0.0), (24.0, 0.0), (24.0, 24.0), (0.0, 24.0)];
        let segs: Vec<String> = (0..4).map(|i| format!(r#"{{"kind":"seg","a":[{},{}],"b":[{},{}]}}"#, p(c4[i].0), p(c4[i].1), p(c4[(i + 1) % 4].0), p(c4[(i + 1) % 4].1))).collect();
        let js = format!(
            r#"{{"units":"nm","board":"t","layers":[{{"id":0,"name":"F.Cu","kind":"signal"}},{{"id":2,"name":"B.Cu","kind":"signal"}}],"nets":[{{"code":1,"name":"A"}}],"pads":[{},{}],"outline":[{}],"rules":{{"per_net":{{}}}}}}"#,
            pad(0, 2.0, 2.0),
            pad(1, 22.0, 22.0),
            segs.join(",")
        );
        let m = BoardModel::from_json(&js).unwrap();
        let mut bd = board::build(&m, &BuildOpts::default()).unwrap();
        let h = Vec2 { x: 12e6, y: -12e6 };
        bd.proj.holes = vec![(h, 0.4e6)];
        let st = State::new(&bd.proj);
        let (rv, c) = (0.2e6, 0.2e6);
        let (via_r, clear, via_via, alt_r, via_via_k) = (|_: i32| rv, |_: i32| c, |_: i32, _: i32| 0.6e6, |_: i32| vec![0.15e6], |_: i32, _: usize, _: i32| 0.6e6);
        let via_hole = |_: i32, k: usize| if k == 0 { 0.15e6 + 0.5e6 } else { 0.1e6 + 0.5e6 };
        let cx = ViaCtx { st: &st, margin: 0.0, via_r: &via_r, clear: &clear, via_via: &via_via, pair_room: false, grid: None, site_slack: 0.0, window_taut: false, graded: true, alt_r: &alt_r, via_via_k: &via_via_k, pair_net: &|_| false, via_hole: &via_hole, price: SitePrice::of(&super::super::factors::Registry::standard(), 0.4e6) };
        let tracks: Vec<Track> = Vec::new();
        let (with, without) = (Near { obs: Vec::new(), wires: Vec::new(), holes: vec![0], lanes: Vec::new(), lane: Default::default() }, Near { obs: Vec::new(), wires: Vec::new(), holes: Vec::new(), lanes: Vec::new(), lane: Default::default() });
        // 0.05 mm short of the rule for the first size (1.05 mm centre to centre), legal for the
        // smaller drill (1.0 mm)
        let at = h + Vec2 { x: 1.0e6, y: 0.0 };
        let pair = PairNeed::default();
        let g = gap_at(&cx, &tracks, &with, &[], &pair, (0, 0), 1, rv, c, 0, at).0;
        assert!((g + 0.05e6).abs() < 1.0, "rule gap {g}");
        assert!(gap_at(&cx, &tracks, &without, &[], &pair, (0, 0), 1, rv, c, 0, at).0 > 10e6, "the board edge only");
        let short = short_price(rv, c);
        let got = deficit_cost_k(&cx, &tracks, &with, &[], (0, 0), 1, rv, 0, c, 0, at);
        assert!((got - deficit_price(0.05e6, c) - short_ramp(0.05e6, short)).abs() < 1e-9, "graded + short: {got}");
        assert_eq!(deficit_cost_k(&cx, &tracks, &with, &[], (0, 0), 1, 0.15e6, 1, c, 0, at), 0.0, "the smaller drill keeps the rule");
        assert_eq!(deficit_cost(&cx, &tracks, &with, &[], (0, 0), 1, rv, c, 0, at), 0.0, "the cheapest size: the smaller via");
        // no drill (the closure's -inf): no bound
        let none = |_: i32, _: usize| f64::NEG_INFINITY;
        let cx0 = ViaCtx { via_hole: &none, ..cx };
        assert!(gap_at(&cx0, &tracks, &with, &[], &pair, (0, 0), 1, rv, c, 0, at).0 > 10e6, "the board edge only");
    }

    /// via-room-split (via-site-truth r11): a custom clearance region the foreign pad touches (0.5 mm, every
    /// layer) replaces the nets' 0.2 mm in the relocation's rule gap and graded price
    /// (one measure with the plan, `Projection::via_clear`): a via 0.6 mm from the pad's edge has
    /// gap 0.2 mm without it, -0.1 mm with it (a fixed deficit: price + short ramp).
    #[test]
    fn a_clearance_region_binds_the_relocation_gap() {
        use crate::model::BoardModel;
        use crate::topo::board::{self, BuildOpts};
        let p = |v: f64| (v * 1e6) as i64;
        let pad = |i: usize, net: i32, x: f64, y: f64| format!(r#"{{"uuid":"p{i}","ref":"U{i}","number":"1","net":{net},"attr":"smd","center":[{x},{y}],"rotation_deg":0,"layers":[0],"shapes":{{"0":{{"kind":"rect","w":{s},"h":{s}}}}},"drill":null}}"#, x = p(x), y = p(y), s = p(0.4));
        let c4 = [(0.0, 0.0), (24.0, 0.0), (24.0, 24.0), (0.0, 24.0)];
        let segs: Vec<String> = (0..4).map(|i| format!(r#"{{"kind":"seg","a":[{},{}],"b":[{},{}]}}"#, p(c4[i].0), p(c4[i].1), p(c4[(i + 1) % 4].0), p(c4[(i + 1) % 4].1))).collect();
        let reg = |(c, x0, x1): (f64, f64, f64)| format!(r#"[{{"name":"r","ref":"U2","poly":[[{x0},{a}],[{x1},{a}],[{x1},{b}],[{x0},{b}]],"clearance":{c}}}]"#, a = p(11.7), b = p(12.3), x0 = p(x0), x1 = p(x1), c = p(c));
        let gaps = |region: Option<(f64, f64, f64)>| {
            let js = format!(
                r#"{{"units":"nm","board":"t","layers":[{{"id":0,"name":"F.Cu","kind":"signal"}},{{"id":2,"name":"B.Cu","kind":"signal"}}],"nets":[{{"code":1,"name":"A"}},{{"code":2,"name":"B"}}],"pads":[{},{},{}],"outline":[{}],"rules":{{"per_net":{{}},"clearance_regions":{}}}}}"#,
                pad(0, 1, 2.0, 2.0),
                pad(1, 1, 22.0, 22.0),
                pad(2, 2, 12.0, 12.0),
                segs.join(","),
                region.map_or("[]".into(), reg)
            );
            let m = BoardModel::from_json(&js).unwrap();
            let bd = board::build(&m, &BuildOpts::default()).unwrap();
            let st = State::new(&bd.proj);
            let (rv, c) = (0.2e6, 0.2e6);
            let (via_r, clear, via_via, alt_r, via_via_k) = (|_: i32| rv, |_: i32| c, |_: i32, _: i32| 0.6e6, |_: i32| Vec::new(), |_: i32, _: usize, _: i32| 0.6e6);
            let cx = ViaCtx { st: &st, margin: 0.0, via_r: &via_r, clear: &clear, via_via: &via_via, pair_room: false, grid: None, site_slack: 0.0, window_taut: false, graded: true, alt_r: &alt_r, via_via_k: &via_via_k, pair_net: &|_| false, via_hole: &|_, _| f64::NEG_INFINITY, price: SitePrice::of(&super::super::factors::Registry::standard(), 0.4e6) };
            let po = st.proj.obstacles.iter().position(|o| o.net == Some(2)).expect("the net-2 pad");
            let near = Near { obs: vec![po], wires: Vec::new(), holes: Vec::new(), lanes: Vec::new(), lane: Default::default() };
            let at = Vec2 { x: 12.2e6 + 0.6e6, y: -12e6 };
            let g = gap_at(&cx, &[], &near, &[], &PairNeed::default(), (0, 0), 1, rv, c, 0, at).0;
            (g, deficit_cost_k(&cx, &[], &near, &[], (0, 0), 1, rv, 0, c, 0, at))
        };
        // the region over the pad, and (KiCad: either item inside) one over the via alone
        let (none, with, at_via) = (gaps(None), gaps(Some((0.5, 11.0, 13.0))), gaps(Some((0.5, 12.5, 13.1))));
        assert!((at_via.0 + 0.1e6).abs() < 1.0, "a region over the via alone: {at_via:?}");
        assert!((none.0 - 0.2e6).abs() < 1.0 && none.1 == 0.0, "{none:?}");
        let c = 0.2e6;
        assert!((with.0 + 0.1e6).abs() < 1.0, "{with:?}");
        assert!((with.1 - deficit_price(0.1e6, c) - short_ramp(0.1e6, short_price(0.2e6, c))).abs() < 1e-9, "{with:?}");
    }

    /// CB-2 (via-room-one) board: two net-1 pads, a net-2 pad P 0.4 mm square at (12, 12) mm, and
    /// a via-only keepout K (12..14 x 16..18 mm, set on the projection); the relocation's context
    /// with a 0.2 mm reach and clearance. Returns the built board for [`one_room_gaps`].
    fn one_room_board() -> crate::topo::board::Board {
        use crate::model::BoardModel;
        use crate::topo::board::{self, BuildOpts};
        let p = |v: f64| (v * 1e6) as i64;
        let pad = |i: usize, net: i32, x: f64, y: f64| format!(r#"{{"uuid":"p{i}","ref":"U{i}","number":"1","net":{net},"attr":"smd","center":[{x},{y}],"rotation_deg":0,"layers":[0],"shapes":{{"0":{{"kind":"rect","w":{s},"h":{s}}}}},"drill":null}}"#, x = p(x), y = p(y), s = p(0.4));
        let c4 = [(0.0, 0.0), (24.0, 0.0), (24.0, 24.0), (0.0, 24.0)];
        let segs: Vec<String> = (0..4).map(|i| format!(r#"{{"kind":"seg","a":[{},{}],"b":[{},{}]}}"#, p(c4[i].0), p(c4[i].1), p(c4[(i + 1) % 4].0), p(c4[(i + 1) % 4].1))).collect();
        let js = format!(
            r#"{{"units":"nm","board":"t","layers":[{{"id":0,"name":"F.Cu","kind":"signal"}},{{"id":2,"name":"B.Cu","kind":"signal"}}],"nets":[{{"code":1,"name":"A"}},{{"code":2,"name":"B"}}],"pads":[{},{},{}],"outline":[{}],"rules":{{"per_net":{{}}}}}}"#,
            pad(0, 1, 2.0, 2.0),
            pad(1, 1, 22.0, 22.0),
            pad(2, 2, 12.0, 12.0),
            segs.join(",")
        );
        let mut bd = board::build(&BoardModel::from_json(&js).unwrap(), &BuildOpts::default()).unwrap();
        bd.proj.no_via = vec![vec![Vec2 { x: 12e6, y: -16e6 }, Vec2 { x: 14e6, y: -16e6 }, Vec2 { x: 14e6, y: -18e6 }, Vec2 { x: 12e6, y: -18e6 }]];
        bd
    }

    /// The relocation's rule gap ([`gap_at`]) and graded price ([`deficit_cost_k`]) of a via of
    /// net 1 at `at` on [`one_room_board`], with the net-2 pad in the near list.
    fn one_room_gaps(bd: &crate::topo::board::Board, at: Vec2) -> (f64, f64) {
        let st = State::new(&bd.proj);
        let (rv, c) = (0.2e6, 0.2e6);
        let (via_r, clear, via_via, alt_r, via_via_k) = (|_: i32| rv, |_: i32| c, |_: i32, _: i32| 0.6e6, |_: i32| Vec::new(), |_: i32, _: usize, _: i32| 0.6e6);
        let cx = ViaCtx { st: &st, margin: 0.0, via_r: &via_r, clear: &clear, via_via: &via_via, pair_room: false, grid: None, site_slack: 0.0, window_taut: false, graded: true, alt_r: &alt_r, via_via_k: &via_via_k, pair_net: &|_| false, via_hole: &|_, _| f64::NEG_INFINITY, price: SitePrice::of(&super::super::factors::Registry::standard(), 0.4e6) };
        let po = st.proj.obstacles.iter().position(|o| o.net == Some(2)).expect("the net-2 pad");
        let near = Near { obs: vec![po], wires: Vec::new(), holes: Vec::new(), lanes: Vec::new(), lane: Default::default() };
        (gap_at(&cx, &[], &near, &[], &PairNeed::default(), (0, 0), 1, rv, c, 0, at).0, deficit_cost_k(&cx, &[], &near, &[], (0, 0), 1, rv, 0, c, 0, at))
    }

    /// CB-2 DU-2: the relocation keeps a via out of a via-only keepout (KiCad: a keepout with
    /// "no vias"; the plan's site test and the checker had it, the relocation did not): a site
    /// deep inside it is a predicted violation of the whole via (gap -2 x reach, V0: no deeper)
    /// and a fixed deficit (price + short ramp); one 0.1 mm clear of it (less than the 0.2 mm
    /// reach) is short by the rest of the reach; one 0.5 mm clear takes no room from it.
    #[test]
    fn relocation_refuses_a_no_via_keepout() {
        let bd = one_room_board();
        let (g, cost) = one_room_gaps(&bd, Vec2 { x: 13e6, y: -17e6 });
        assert!((g + 0.4e6).abs() < 1.0 && cost > short_price(0.2e6, 0.2e6) * 0.9, "inside the keepout: gap {g} price {cost}");
        let (g, _) = one_room_gaps(&bd, Vec2 { x: 13e6, y: -15.9e6 });
        assert!((g + 0.1e6).abs() < 1.0, "0.1 mm clear: gap {g}");
        let (g, cost) = one_room_gaps(&bd, Vec2 { x: 13e6, y: -15.5e6 });
        assert!(g > 0.3e6 && cost == 0.0, "0.5 mm clear: gap {g} price {cost}");
    }

    /// CB-2 DU-3 + PL-1: the graded price grows with the depth of a site inside a foreign pad, as
    /// the rule gap does, and is that gap's deficit ([`super::super::cutflow::signed_free`]; `dist_poly` was 0 everywhere inside, one
    /// flat price, so the relocation could not lead a via out of a pad).
    #[test]
    fn the_relocation_price_grows_with_the_depth_in_a_pad() {
        let bd = one_room_board();
        let (g1, c1) = one_room_gaps(&bd, Vec2 { x: 12.1e6, y: -12e6 });
        let (g2, c2) = one_room_gaps(&bd, Vec2 { x: 12e6, y: -12e6 });
        assert!(g2 < g1 - 0.09e6, "gap deeper inside: {g1} {g2}");
        assert!(c2 > c1, "price deeper inside: {c1} {c2}");
        // one measure: the price is the gap's deficit (PL-1: gap_at = deficit_cost_k)
        for (g, cost) in [(g1, c1), (g2, c2)] {
            assert!((cost - deficit_price(-g, 0.2e6) - short_ramp(-g, short_price(0.2e6, 0.2e6))).abs() < 1e-9, "{g} {cost}");
        }
    }

    #[test]
    fn deficit_cost_charges_the_short_on_fixed_deficits_only() {
        use crate::model::BoardModel;
        use crate::topo::board::{self, BuildOpts};
        use crate::topo::init::InitWeights;
        let p = |v: f64| (v * 1e6) as i64;
        let pad = |i: usize, net: i32, x: f64, y: f64| format!(r#"{{"uuid":"p{i}","ref":"U{i}","number":"1","net":{net},"attr":"smd","center":[{x},{y}],"rotation_deg":0,"layers":[0],"shapes":{{"0":{{"kind":"rect","w":{s},"h":{s}}}}},"drill":null}}"#, x = p(x), y = p(y), s = p(0.4));
        let c4 = [(0.0, 0.0), (24.0, 0.0), (24.0, 24.0), (0.0, 24.0)];
        let segs: Vec<String> = (0..4).map(|i| format!(r#"{{"kind":"seg","a":[{},{}],"b":[{},{}]}}"#, p(c4[i].0), p(c4[i].1), p(c4[(i + 1) % 4].0), p(c4[(i + 1) % 4].1))).collect();
        let pads = [pad(0, 1, 2.0, 2.0), pad(1, 1, 2.0, 22.0), pad(2, 2, 22.0, 2.0), pad(3, 2, 22.0, 22.0), pad(4, 3, 12.0, 12.0)].join(",");
        let js = format!(
            r#"{{"units":"nm","board":"t","layers":[{{"id":0,"name":"F.Cu","kind":"signal"}},{{"id":2,"name":"B.Cu","kind":"signal"}}],"nets":[{{"code":1,"name":"A"}},{{"code":2,"name":"B"}},{{"code":3,"name":"C"}}],"pads":[{pads}],"outline":[{}],"rules":{{"per_net":{{}}}}}}"#,
            segs.join(",")
        );
        let m = BoardModel::from_json(&js).unwrap();
        let bd = board::build(&m, &BuildOpts::default()).unwrap();
        let conns = bd.connections(&m);
        let mut st = State::new(&bd.proj);
        let mut wid = BTreeMap::new();
        for net in [1, 2] {
            let cn = conns.iter().find(|c| c.w > 0.0 && c.net == net).expect("a connection");
            let (w, _) = st.route_conn(cn, &InitWeights::default(), (cn.w + cn.s) / 400_000.0).expect("routes");
            wid.insert(net, w);
        }
        let (w1, w2) = (wid[&1], wid[&2]);
        let po = st.proj.obstacles.iter().position(|o| o.net == Some(3)).expect("the net-3 pad");
        let (rv, c, need) = (0.3e6, 0.2e6, 1.0e6);
        let (via_r, clear, via_via, alt_r, via_via_k) = (|_: i32| rv, |_: i32| c, |_: i32, _: i32| need, |_: i32| Vec::new(), |_: i32, _: usize, _: i32| need);
        let cx = ViaCtx { st: &st, margin: 0.0, via_r: &via_r, clear: &clear, via_via: &via_via, pair_room: false, grid: None, site_slack: 0.0, window_taut: false, graded: true, alt_r: &alt_r, via_via_k: &via_via_k, pair_net: &|_| false, via_hole: &|_, _| f64::NEG_INFINITY, price: SitePrice::of(&super::super::factors::Registry::standard(), 0.4e6) };
        let short = short_price(rv, c);
        let pr = |d: f64| deficit_price(d, c);
        let ob = &st.proj.obstacles[po];
        let (ymin, xc) = (ob.poly.iter().map(|q| q.y).fold(f64::INFINITY, f64::min), ob.poly.iter().map(|q| q.x).sum::<f64>() / ob.poly.len() as f64);
        let line = |y: f64| Track { pts: vec![Vec2 { x: xc - 3e6, y }, Vec2 { x: xc + 3e6, y }], cum: vec![0.0, 6e6], sig: vec![] };
        let mut tracks: Vec<Track> = (0..st.wires.len()).map(|_| line(-1e9)).collect();
        let near = |obs: Vec<usize>, wires: Vec<WireId>| Near { obs, wires, holes: Vec::new(), lanes: Vec::new(), lane: Default::default() };
        let me = (w1, 0);
        let close = |a: f64, b: f64| (a - b).abs() < 1e-6 * (1.0 + b.abs());
        // a foreign pad 0.05 mm too close: graded + short
        let req = rv + c.max(ob.clear);
        let at = Vec2 { x: xc, y: ymin - (req - 0.05e6) };
        let d = req - dist_poly(at, &ob.poly);
        assert!((d - 0.05e6).abs() < 1e3, "{d}");
        let got = deficit_cost_k(&cx, &tracks, &near(vec![po], vec![]), &[], me, 1, rv, 0, c, 0, at);
        assert!(close(got, pr(d) + short_ramp(d, short)) && got > pr(d) + 0.9 * short, "pad: {got}");
        // another via 0.05 mm too close: graded + short
        let s2 = Site { wire: w2, i: 0, k: 0, p: Vec2 { x: at.x + need - 0.05e6, y: at.y } };
        let got = deficit_cost_k(&cx, &tracks, &near(vec![], vec![]), &[s2], me, 1, rv, 0, c, 0, at);
        assert!(close(got, pr(0.05e6) + short_ramp(0.05e6, short)), "via: {got}");
        // wire 2B pushed 0.1 mm: free beyond (no pad in reach) = graded only; with the pad P
        // 0.02 mm beyond its rule gap, its far side is 0.08 mm short: graded + short.
        let (ww, sw) = (st.wires[w2].w, st.wires[w2].s);
        let gap = 0.5 * ww + sw.max(ob.clear);
        let yt = ymin - gap - 0.02e6;
        tracks[w2] = line(yt);
        let def = 0.1e6;
        let at = Vec2 { x: xc, y: yt - (rv + 0.5 * ww + c.max(sw) - def) };
        assert!(dist_poly(at, &ob.poly) > req, "the via itself keeps the pad's rule");
        let got = deficit_cost_k(&cx, &tracks, &near(vec![], vec![w2]), &[], me, 1, rv, 0, c, 0, at);
        assert!(close(got, pr(def)), "free push: {got} vs {}", pr(def));
        let got = deficit_cost_k(&cx, &tracks, &near(vec![po], vec![w2]), &[], me, 1, rv, 0, c, 0, at);
        let beyond = def - 0.02e6;
        assert!(close(got, pr(def) + pr(beyond) + short_ramp(beyond, short)) && got > pr(def) + pr(beyond) + 0.9 * short, "pinned push: {got}");
        // r8: 0.05 mm clear of wire 2B: free for a single wire; a coupled pair's envelope keeps
        // one more clearance, priced on the same curve.
        let at = Vec2 { x: xc, y: yt - (rv + 0.5 * ww + c.max(sw) + 0.05e6) };
        assert_eq!(deficit_cost_k(&cx, &tracks, &near(vec![], vec![w2]), &[], me, 1, rv, 0, c, 0, at), 0.0, "single wire, room kept");
        let pair = |n: i32| n == 2;
        let cxp = ViaCtx { pair_net: &pair, ..cx };
        let got = deficit_cost_k(&cxp, &tracks, &near(vec![], vec![w2]), &[], me, 1, rv, 0, c, 0, at);
        assert!(close(got, pr(c.max(sw) - 0.05e6)), "pair: {got}");
    }

    #[test]
    fn a_via_keeps_the_lane_of_the_wire_between() {
        // r11 (bh26 JS1_4|JS1_9|JS1_5): three parallel wires, the middle one between the outer
        // two in the pass order; a via of an outer wire keeps the middle wire's room from the
        // other outer wire and its via, whatever the taut tracks say.
        use crate::model::BoardModel;
        use crate::topo::board::{self, BuildOpts};
        use crate::topo::init::InitWeights;
        let p = |v: f64| (v * 1e6) as i64;
        let pad = |i: usize, net: i32, x: f64, y: f64| format!(r#"{{"uuid":"p{i}","ref":"U{i}","number":"1","net":{net},"attr":"smd","center":[{x},{y}],"rotation_deg":0,"layers":[0],"shapes":{{"0":{{"kind":"rect","w":{s},"h":{s}}}}},"drill":null}}"#, x = p(x), y = p(y), s = p(0.4));
        let c4 = [(0.0, 0.0), (24.0, 0.0), (24.0, 24.0), (0.0, 24.0)];
        let segs: Vec<String> = (0..4).map(|i| format!(r#"{{"kind":"seg","a":[{},{}],"b":[{},{}]}}"#, p(c4[i].0), p(c4[i].1), p(c4[(i + 1) % 4].0), p(c4[(i + 1) % 4].1))).collect();
        // two tall pads of a fourth net leave a gate at x = 12 that all three wires pass
        let tall = |i: usize, y: f64| format!(r#"{{"uuid":"g{i}","ref":"G{i}","number":"1","net":4,"attr":"smd","center":[{x},{y}],"rotation_deg":0,"layers":[0],"shapes":{{"0":{{"kind":"rect","w":{w},"h":{h}}}}},"drill":null}}"#, x = p(12.0), y = p(y), w = p(1.0), h = p(6.0));
        let pads = [pad(0, 1, 2.0, 11.0), pad(1, 1, 22.0, 11.0), pad(2, 2, 2.0, 11.6), pad(3, 2, 22.0, 11.6), pad(4, 3, 2.0, 12.2), pad(5, 3, 22.0, 12.2), tall(6, 7.4), tall(7, 15.8)].join(",");
        let js = format!(
            r#"{{"units":"nm","board":"t","layers":[{{"id":0,"name":"F.Cu","kind":"signal"}},{{"id":2,"name":"B.Cu","kind":"signal"}}],"nets":[{{"code":1,"name":"A"}},{{"code":2,"name":"B"}},{{"code":3,"name":"C"}},{{"code":4,"name":"D"}}],"pads":[{pads}],"outline":[{}],"rules":{{"per_net":{{}}}}}}"#,
            segs.join(",")
        );
        let m = BoardModel::from_json(&js).unwrap();
        let bd = board::build(&m, &BuildOpts::default()).unwrap();
        let conns = bd.connections(&m);
        let mut st = State::new(&bd.proj);
        let mut wid = BTreeMap::new();
        for net in [1, 2, 3] {
            let cn = conns.iter().find(|c| c.w > 0.0 && c.net == net).expect("a connection");
            let (w, _) = st.route_conn(cn, &InitWeights::default(), (cn.w + cn.s) / 400_000.0).expect("routes");
            wid.insert(net, w);
        }
        let (w1, w2, w3) = (wid[&1], wid[&2], wid[&3]);
        let c: f64 = 0.2e6;
        let room = st.wires[w2].w + c.max(st.wires[w2].s);
        // a traversal of w1 whose two edges carry all three wires, w2 between
        let between = |e: usize| {
            let ws: Vec<WireId> = st.edge_order[e].iter().map(|&q| st.passes[q].wire).collect();
            let at = |w: WireId| ws.iter().position(|&x| x == w);
            matches!((at(w1), at(w2), at(w3)), (Some(a), Some(b), Some(c)) if (a < b && b < c) || (c < b && b < a))
        };
        let wp = &st.wires[w1].passes;
        // a traversal of w1 with w2 between w1 and w3 on both of its edges
        let has3 = |e: usize| st.edge_order[e].iter().any(|&q| st.passes[q].wire == w3);
        let k = (1..wp.len()).find(|&k| [wp[k - 1], wp[k]].iter().all(|&q| has3(st.passes[q].edge) && between(st.passes[q].edge))).expect("a traversal inside the bundle");
        // w3 on one edge of a traversal only (it leaves by the third edge): no lane
        if let Some(k1) = (1..wp.len()).find(|&k| has3(st.passes[wp[k - 1]].edge) != has3(st.passes[wp[k]].edge)) {
            assert!(!lane_table(&st, w1, k1, k1, c).contains_key(&(k1, w3)), "one edge only");
        }
        let lane = lane_table(&st, w1, 0, wp.len(), c);
        assert!((lane[&(k, w3)] - room).abs() < 1e-6, "{lane:?}");
        assert!(!lane.contains_key(&(k, w2)), "no wire between w1 and w2");
        // the gap to w3's track and to w3's via shrink by the lane; the price grows
        let (rv, need) = (0.3e6, 1.0e6);
        let (via_r, clear, via_via, alt_r, via_via_k) = (|_: i32| rv, |_: i32| c, |_: i32, _: i32| need, |_: i32| Vec::new(), |_: i32, _: usize, _: i32| need);
        let cx = ViaCtx { st: &st, margin: 0.0, via_r: &via_r, clear: &clear, via_via: &via_via, pair_room: false, grid: None, site_slack: 0.0, window_taut: false, graded: true, alt_r: &alt_r, via_via_k: &via_via_k, pair_net: &|_| false, via_hole: &|_, _| f64::NEG_INFINITY, price: SitePrice::of(&super::super::factors::Registry::standard(), 0.4e6) };
        let at = Vec2 { x: 12e6, y: -11e6 };
        let mut tracks: Vec<Track> = vec![Track::default(); st.wires.len()];
        tracks[w3] = Track { pts: vec![Vec2 { x: 6e6, y: at.y - 0.9e6 }, Vec2 { x: 18e6, y: at.y - 0.9e6 }], cum: vec![0.0, 12e6], sig: vec![] };
        let near = |lane: bool| Near { obs: Vec::new(), wires: vec![w3], holes: Vec::new(), lanes: Vec::new(), lane: if lane { lane_table(&st, w1, 0, wp.len(), c) } else { Default::default() } };
        let s3 = Site { wire: w3, i: 0, k: 0, p: Vec2 { x: at.x + 1.2e6, y: at.y } };
        let wire_gap = |n: &Near| gap_at(&cx, &tracks, n, &[], &PairNeed::default(), (w1, 0), 1, rv, c, k, at).0;
        let via_gap = |n: &Near| gap_at(&cx, &tracks, n, &[s3], &PairNeed::default(), (w1, 0), 1, rv, c, k, Vec2 { x: at.x, y: at.y + 2e6 }).0;
        let (with, without) = (near(true), near(false));
        assert!((wire_gap(&without) - wire_gap(&with) - room).abs() < 1.0, "wire: {} {}", wire_gap(&without), wire_gap(&with));
        assert!((via_gap(&without) - via_gap(&with) - room).abs() < 1.0, "via: {} {}", via_gap(&without), via_gap(&with));
        let price = |n: &Near, sites: &[Site]| deficit_cost_k(&cx, &tracks, n, sites, (w1, 0), 1, rv, 0, c, k, at);
        assert!(price(&with, &[]) > price(&without, &[]), "graded: the lane to w3's track is priced");
        let (vw, vo) = (Near { wires: Vec::new(), ..near(true) }, Near { wires: Vec::new(), ..near(false) });
        assert!(price(&vo, &[s3]) == 0.0 && price(&vw, &[s3]) > 0.0, "graded: the lane to w3's via is priced");
        // a crosser: w3 on the other side of w1 on one edge of the triangle (order reversed): no lane
        let mut sw = st.clone();
        sw.edge_order[st.passes[wp[k]].edge].reverse();
        assert!(!lane_table(&sw, w1, k, k, c).contains_key(&(k, w3)), "a crosser has no lane");
        // the wire between of w3's net (or w1's) is no lane: it is not another net between the two
        let mut sn = st.clone();
        sn.wires[w2].net = sn.wires[w3].net;
        assert!(!lane_table(&sn, w1, k, k, c).contains_key(&(k, w3)), "own-net wire between: no lane");
        // another traversal outside the triangle: no lane
        assert_eq!(gap_at(&cx, &tracks, &with, &[], &PairNeed::default(), (w1, 0), 1, rv, c, usize::MAX, at).0, wire_gap(&without));
    }
}
