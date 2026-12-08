//! Plane nets (plan "Capacity for N layers", plane nets): the pads of a net that has a pour are
//! not wired to each other; a pad that the pour does not reach gets a short stub: a track alone
//! into the fill where the pour fills a layer the pad has copper on (D6b), else a track and a
//! through via into the pour's layer, at a via site (a spot where via-fit tests of the [`crate::check::Checker`] pass:
//! the via checked as a foreign item against the board and all copper accepted so far). They are
//! placed once per route on the static board, before any topology (D6a), and enter the
//! projection as obstacles ([`extras`]): the planner routes around them instead of the drawing
//! finding them in the way (wiccon-2023 GPIO0 against the MODE1.2 GND stub, D5). The cheapest site
//! of any allowed via size wins: stub length plus the `via_squeeze` price of the room left around
//! the via (a via between pads takes their fanout room; the user's power-via rules 5 and 7) plus
//! `[planes] small_via_mm` per mm of diameter below the net class via (fanout-via-size.md).
//!
//! After routing, [`islands`] checks the plane nets' integrity: every pad and via of a plane
//! connection must lie inside the pour's filled copper (outer ring of a fill on a pour layer
//! the item has copper on); each one that does not is reported as an island. This is a check
//! against the fill of the board as given (a re-fill by KiCad can change it), not a refill.
//!
//! Complexity: a pad is O(rings x steps) checker queries; islands O(items x fill vertices).

use super::board::{Board, Extra};
use super::draw::{track_item, via_item, Drawer};
use super::state::ObsId;
use crate::check::point_in_poly;
use crate::geom::prim::Aabb;
use crate::geom::Vec2;
use crate::geom::dist::seg_dist;
use crate::geom::quant::TrackPrim;
use crate::model::{BoardModel, Item};
use super::factors::{Event, Registry, WireCtx};
use crate::vias::{carrying_sizes, via_sizes, ViaSize};

/// One pad that needs a via into a pour.
#[derive(Clone, Copy, Debug)]
pub struct Req {
    pub conn: usize,
    /// Index into `model.pads`.
    pub pad: usize,
    pub obs: ObsId,
    pub net: i32,
    /// Stub width (nm).
    pub w: f64,
    /// Index into `model.pours`.
    pub pour: usize,
    /// pour-pads (`[planes] fanout`): a fan-out pad ([`crate::decompose::fanout_pad`]); its via must
    /// land in live fill on a layer the pad has no copper on (the pour below it).
    pub fanout: bool,
}

/// A placed stub and via, or a track-only stub into a fill on the pad's own layer (`via` None:
/// `size` is unused then).
#[derive(Clone, Debug)]
pub struct Out {
    pub items: Vec<Item>,
    pub via: Option<Vec2>,
    pub size: ViaSize,
    /// The stub's far end (the via centre, or the track's end inside the fill).
    pub end: Vec2,
    /// Model layer id of the stub.
    pub layer: u32,
    pub stub_nm: f64,
    /// 4.4: the stub ends on own-net copper already on the plane (index into the
    /// [`PlaneVia`] list passed to [`place`]): no via of its own (`via` None, `end` = that via's
    /// centre).
    pub shared: Option<usize>,
    /// The [`Drawer::commit`] handles of `items` (for re-siting a shared via, [`resite`]).
    pub handles: Vec<usize>,
    /// copper-trace: the site decision (the chosen option and its price, the best of each other
    /// option and why it lost; the resites that moved it later).
    pub dec: serde_json::Value,
    /// pour-pads: how deep the chosen via or stub reaches into a signal pad's exit rectangle
    /// (0 = clear, 1 = a full via + clearance width; [`exit_depth`]).
    pub exit: f64,
    /// The site price of the chosen option (mm-equivalent; [`place`], [`place_track`], [`join_pad`]): the
    /// join competes with it (stub-angles r6b).
    pub price: f64,
    /// pour-pads: the stub length of the pad's own via site found by [`place`] (None: none), the
    /// base of [`SiteCost::share_excess`] when its via is shared or re-sited.
    pub own_nm: Option<f64>,
    /// pour-pads: the weighted depth of the chosen via or stub on signal pins' fan-out courses
    /// (sum over courses, 0 = clear; [`SiteCost::fanout_price`]).
    pub course: f64,
    /// fanout-via-size: the stub ends at the centre of this pad of a 2-pad part (index into
    /// `model.pads`, and its obstacle), whose own stub reaches the plane through a via ([`join_pad`]).
    pub joined: Option<(usize, ObsId)>,
}

/// Own-net copper on a plane that a plane pad's stub may end on (4.4, planes as terminals, user
/// rule 2026-11-10: a plane is a terminal of its net like a pad, and it may carry vias): a stub
/// via placed for another pad of the net, or an existing via of the board standing in the fill.
#[derive(Clone, Debug)]
pub struct PlaneVia {
    pub at: Vec2,
    pub size: ViaSize,
    pub net: i32,
    /// Sum of the widths of the stubs ending on it (nm): a via carries their current when
    /// pi * drill >= that sum (the user's power-via rule); past it the share is priced
    /// ([`load_price`]).
    pub load: f64,
    /// The request (index in the stage's order) whose own via it is; `None`: an existing via.
    pub owner: Option<usize>,
    /// The requests whose stubs end on it (besides `owner`).
    pub users: Vec<usize>,
    /// Given up: its owner's stub now ends on another via ([`place`] skips it).
    pub dead: bool,
    /// Serves a ball of a ball-grid footprint (its owner or a user is one, [`bga_footprints`]):
    /// one more stub on it pays the last-resort price ([`place`]).
    pub ball: bool,
    /// pour-pads: the pad centres (projection frame) of its owner and users, where [`resite`] moves
    /// it ([`weber`]); empty for an existing via (it does not move).
    pub pts: Vec<Vec2>,
}

/// pour-pads: how far a signal pin's straight fan-out course reaches from its pad centre (2 mm):
/// the stretch where a fine-pitch route has not yet spread out of its pin row (qm ADV7511.27:
/// its GND stub ran 1.8 mm across the course of pin 30 to U3). Beyond it the route has room.
pub const COURSE_REACH: f64 = 2.0e6;

/// Graded price of one more stub of width `w` on via `v` (4.4): 0 while pi * drill covers the
/// widths it carries, then the `via` price per drill circumference of excess (a second via is
/// what the excess asks for, so at 100 % excess sharing costs as much as a via of its own).
pub fn load_price(v: &PlaneVia, w: f64, via_price: f64) -> f64 {
    let cap = std::f64::consts::PI * v.size.drill.max(1) as f64;
    via_price * ((v.load + w - cap).max(0.0) / cap)
}

/// Prices of a stub site (D6a): `mm` per mm of stub (the `length` factor) and the
/// `via_squeeze` price of the room a via leaves to the foreign copper around it.
///
/// `live` (planes as terminals, `[planes] terminals`; `None` = off, every fill counts): the
/// pour connectivity of the board before the run ([`crate::pourcheck::check_pour_reach`] with no
/// routed copper: the KiCad fill of the ripped board, its existing tracks and vias, the pads).
/// Only fill in its net's main component is the net's copper (user 2026-11-12: a pour is a
/// terminal "given that the pour is connected to the rest of the net"); a stub or a wire that ends
/// in a piece cut off from it (an island) connects nothing.
pub struct SiteCost<'r> {
    pub mm: f64,
    pub reg: &'r Registry,
    pub live: Option<&'r crate::pourcheck::PourReach>,
    /// The pours' fills, indexed ([`FillIndex::new`] of the same model).
    pub fills: FillIndex,
    /// pour-pads: the signal pads' exit rectangles of the stage's board (`(net, polygon,
    /// clearance)`, projection frame; [`Board::exit_stubs`]); empty with `[planes] fanout = never`.
    pub exits: Vec<(i32, Vec<Vec2>, f64)>,
    /// `[planes] fanout_exit_cost` (via prices) and `[planes] fanout_side_mm` (mm of stub).
    pub exit_cost: f64,
    pub side_mm: f64,
    /// `[planes] fanout_share_excess` (via prices per mm; [`SiteCost::share_excess`]).
    pub share_excess: f64,
    /// pour-pads: the signal pins' straight fan-out courses (`(net, pad centre, end, half width +
    /// clearance)`: from the pad toward its connection's other end, [`COURSE_REACH`] long at most)
    /// and `[planes] fanout_course_cost` (via prices; [`SiteCost::fanout_price`]).
    pub courses: Vec<(i32, Vec2, Vec2, f64)>,
    pub course_cost: f64,
    /// pour-pads: the pads of 2-pad footprints (R/C/L; index into `model.pads`), whose via goes
    /// off the pad's long side ([`SiteCost::fanout_price`]).
    pub two_pad: std::collections::BTreeSet<usize>,
    /// `[planes] small_via_mm`: mm of stub a plane stub's via pays per mm of diameter below the net
    /// class via ([`place`]).
    pub small_via_mm: f64,
    /// `[drawing] style = "octilinear"`: every plane stub lies on the 45 degree grid, an elbow where
    /// its end is off it ([`stub_legal`]), priced by its real length ([`stub_len`]).
    pub octi: bool,
}

impl SiteCost<'_> {
    /// The `via` factor's price of one via (a via site against a track-only stub).
    fn via(&self) -> f64 {
        self.reg.price(&Event::Via { wire: 0, count: 1, at: None }, &WireCtx::default())
    }
    /// `via_squeeze` of a stub via of diameter `d` with `slack` next to it: the factor's own price, linear in the
    /// squeezed share (stub-angles r7, lead 2026-12-07: the r6b square grading moved esp's VBUS via out to the class
    /// size and cut the TOP_GND pour, +11 unconnected; the approved fanout_via patterns hold under linear).
    fn squeeze(&self, slack: f64, d: f64) -> f64 {
        self.reg.price(&Event::ViaSqueeze { wire: 0, at: Vec2::default(), slack_nm: slack, via_nm: d }, &WireCtx::default())
    }
    /// Whether `p` on model layer `layer` lies in fill of pour `zi` that is connected to the rest
    /// of its net before the run (see `live`); true without `live`.
    pub fn connected(&self, zi: usize, layer: u32, p: Vec2) -> bool {
        self.live.is_none_or(|r| r.in_main(zi, layer, p))
    }
    /// [`in_fill`] restricted to connected fill: a disc of radius `r` at `p` inside a fill of pour
    /// `zi` on some layer where that fill is connected. O(fill vertices).
    pub fn in_live_fill(&self, pour: &crate::model::Pour, zi: usize, p: Vec2, r: f64) -> bool {
        let mut layers: Vec<u32> = pour.fills.iter().map(|f| f.layer).collect();
        layers.sort_unstable();
        layers.dedup();
        layers.into_iter().any(|l| self.fills.in_fill_on(zi, Some(l), p, r) && self.connected(zi, l, p))
    }
    /// The pours a stub of `rq` may end in: with `live`, every pour of its net (each one is the
    /// net's copper where it is connected; the decomposition named the nearest, which may be a
    /// cut-off island), else its own pour only (before 4.4).
    pub fn pours_of(&self, model: &BoardModel, rq: &Req) -> Vec<usize> {
        if self.live.is_some() {
            (0..model.pours.len()).filter(|&k| model.pours[k].net == rq.net).collect()
        } else {
            vec![rq.pour]
        }
    }
    /// The via of `rq` at `p` (radius `r`) lands in its pour: [`SiteCost::via_ok_at`]; for a fan-out
    /// request (pour-pads) in connected fill on a layer the pad has no copper on (the pour below it).
    pub fn via_ok_for(&self, model: &BoardModel, zs: &[usize], rq: &Req, p: Vec2, r: f64) -> bool {
        if !rq.fanout {
            return self.via_ok_at(model, zs, p, r);
        }
        let own = &model.pads[rq.pad].layers;
        zs.iter().any(|&k| model.pours[k].fills.iter().any(|f| !own.contains(&f.layer) && self.fills.in_fill_on(k, Some(f.layer), p, r) && self.connected(k, f.layer, p)))
    }
    /// pour-pads: the price of a fan-out pad's stub of length `len` to a shared via beyond `own`, the
    /// stub length of its own via site (None: no own site, the share is its only via): `share_excess`
    /// via prices per mm, graded, no cutoff (user 2026-12-05: "via close to the pad, short stub";
    /// qm f9da2934: 2-2.5 mm Weber shares took signal room). 0 for other requests.
    pub fn share_excess(&self, rq: &Req, len: f64, own: Option<f64>) -> f64 {
        match own {
            Some(o) if rq.fanout => self.share_excess * self.via() * (len - o).max(0.0) / 1e6,
            _ => 0.0,
        }
    }
    /// The resite's price of one member `rq` of a shared via of radius `r` at `p` ([`resite`]): its
    /// stub length, its fan-out terms and its share excess over its own via site `own`.
    pub fn member_price(&self, b: &Board, rq: &Req, p: Vec2, r: f64, own: Option<f64>) -> f64 {
        let len = stub_len(self.octi, p - b.proj.obstacles[rq.obs].center);
        self.mm * len / 1e6 + self.fanout_price(b, rq, p, r).0 + self.share_excess(rq, len, own)
    }
    /// pour-pads: the graded fan-out terms of a stub of `rq` from its pad to `p` with a via of radius
    /// `r` there (0: no via): `(price, exit depth)`. Exit: the deepest reach of the stub or via
    /// (plus clearance) into another net's exit rectangle, as a fraction of a via + 2 clearances
    /// wide band (0..1), times `exit_cost` via prices ("never block signal fan-out", user
    /// 2026-12-05). Side (2-pad parts only, via sites only): `side_mm` mm of stub times
    /// `1 - |cos|` of the angle between the stub and the normal of the pad's long edge, times the
    /// pad's elongation (0 square .. 1 long, from its polygon's second moments; user 2026-12-05:
    /// "the preferred place is at the long side of 2 pad component pads"). Course (lead 2026-12-05
    /// r3, user: "not blocking other traces fanning out"): per other-net fan-out course the deepest
    /// reach of the stub or via into the course's width + clearance (1 = a via centred on it),
    /// weighted by `1 - t` (t = where along the course, 0 at its pad .. 1 at [`COURSE_REACH`]),
    /// summed over courses, times `course_cost` via prices. Returns `(price, exit depth, course
    /// depth)`. O((exits + courses) near p x stub samples).
    pub fn fanout_price(&self, b: &Board, rq: &Req, p: Vec2, r: f64) -> (f64, f64, f64) {
        let ob = &b.proj.obstacles[rq.obs];
        let c = ob.center;
        let mut depth: f64 = 0.0;
        // shortcut: samples the straight pad-to-p line, not an octilinear elbow (its order is chosen
        // later by legality); upgrade if exit/course terms on elbow stubs mislead the site choice
        let len = (p - c).len();
        let n = ((len / 0.05e6).ceil() as usize).max(1);
        for (_, poly, clr) in self.exits.iter().filter(|e| e.0 != rq.net) {
            // an exit rectangle is a few mm at most: far ones cannot reach the stub
            if poly.first().is_none_or(|&q| (q - c).len() > len + r.max(0.5 * rq.w) + clr + 5.0e6) {
                continue;
            }
            let sd = |q: Vec2| {
                let d = (0..poly.len()).map(|i| seg_dist(q, poly[i], poly[(i + 1) % poly.len()])).fold(f64::INFINITY, f64::min);
                if point_in_poly(q, poly) { -d } else { d }
            };
            // the via disc at p, the stub's half width along it (outside the own pad)
            let band = 2.0 * (r.max(0.5 * rq.w) + clr);
            let mut deep = if r > 0.0 { r + clr - sd(p) } else { f64::NEG_INFINITY };
            for k in 0..=n {
                let q = c + (p - c) * (k as f64 / n as f64);
                if point_in_poly(q, &ob.poly) {
                    continue;
                }
                deep = deep.max(0.5 * rq.w + clr - sd(q));
            }
            depth = depth.max((deep / band).clamp(0.0, 1.0));
        }
        let mut course = 0.0;
        let half = r.max(0.5 * rq.w);
        // off (cost 0, the default): no term, so no course warning or counter (vfy F2, rule 13)
        for &(_, a, e, hw) in self.courses.iter().filter(|x| self.course_cost > 0.0 && x.0 != rq.net) {
            if seg_dist(a, c, p) > COURSE_REACH + half + hw {
                continue;
            }
            let ae = e - a;
            let l2 = ae.dot(ae).max(1.0);
            let band = half + hw; // a via centred on the course = 1
            // (depth fraction, 1 - t) at a point of the stub (half width `h`) or the via (`r`)
            let at = |q: Vec2, h: f64| -> f64 {
                let t = ((q - a).dot(ae) / l2).clamp(0.0, 1.0);
                let deep = h + hw - (q - (a + ae * t)).len();
                (deep / band).clamp(0.0, 1.0) * (1.0 - t * ae.len() / COURSE_REACH)
            };
            let mut worst: f64 = if r > 0.0 { at(p, r) } else { 0.0 };
            for k in 0..=n {
                let q = c + (p - c) * (k as f64 / n as f64);
                if !point_in_poly(q, &ob.poly) {
                    worst = worst.max(at(q, 0.5 * rq.w));
                }
            }
            course += worst;
        }
        let mut price = (self.exit_cost * depth + self.course_cost * course) * self.via();
        // fan-out pads only: `fanout = never` keeps main's plane stubs (design note invariant)
        if r > 0.0 && len > 0.0 && rq.fanout && self.two_pad.contains(&rq.pad) {
            let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
            for &q in &ob.poly {
                let d = q - c;
                sxx += d.x * d.x;
                syy += d.y * d.y;
                sxy += d.x * d.y;
            }
            let m = (0.25 * (sxx - syy) * (sxx - syy) + sxy * sxy).sqrt();
            let tr = sxx + syy;
            if tr > 0.0 {
                let e = 2.0 * m / tr;
                let phi = 0.5 * (2.0 * sxy).atan2(sxx - syy); // major axis = along the long edges
                let nrm = Vec2 { x: -phi.sin(), y: phi.cos() };
                let u = (p - c) * (1.0 / len);
                let cos = (u.x * nrm.x + u.y * nrm.y).abs();
                price += self.side_mm * self.mm * (1.0 - cos) * e;
            }
        }
        (price, depth, course)
    }
    /// A via disc of radius `r` at `p` stands in connected fill of one of the pours `zs`.
    pub fn via_ok_at(&self, model: &BoardModel, zs: &[usize], p: Vec2, r: f64) -> bool {
        zs.iter().any(|&k| self.in_live_fill(&model.pours[k], k, p, r))
    }
    /// A track end of half width `r` at `p` on model layer `layer` lies in connected fill of one
    /// of the pours `zs`.
    pub fn track_ok_at(&self, _model: &BoardModel, zs: &[usize], layer: u32, p: Vec2, r: f64) -> bool {
        zs.iter().any(|&k| self.fills.in_fill_on(k, Some(layer), p, r) && self.connected(k, layer, p))
    }
}

/// Whether a disc of radius `r` at `p` lies inside the filled copper of `pour` (some fill of it,
/// outside the fill's holes, at least `r` from every edge): a via there reaches the pour (D6b:
/// qmtech 1V8 stub vias stood in bare board next to a small local pour). O(fill vertices).
pub fn in_fill(pour: &crate::model::Pour, p: Vec2, r: f64) -> bool {
    in_fill_on(pour, None, p, r)
}

/// [`in_fill`] restricted to the fills on model layer `layer` (`None`: any layer).
pub fn in_fill_on(pour: &crate::model::Pour, layer: Option<u32>, p: Vec2, r: f64) -> bool {
    let ring = |pts: &[crate::model::Pt]| -> Vec<Vec2> { pts.iter().map(|q| q.to_vec2()).collect() };
    let far = |ps: &[Vec2]| (0..ps.len()).all(|i| seg_dist(p, ps[i], ps[(i + 1) % ps.len()]) >= r);
    pour.fills.iter().filter(|f| layer.is_none_or(|l| f.layer == l)).any(|f| {
        let outer = ring(&f.outer);
        outer.len() >= 3
            && point_in_poly(p, &outer)
            && far(&outer)
            && f.holes.iter().all(|h| {
                let h = ring(h);
                h.len() < 3 || (!point_in_poly(p, &h) && far(&h))
            })
    })
}

/// F7 (profile 2026-11-18: `in_piece` / `in_fill_on` were 77 % of the plane stubs, a
/// point-in-polygon and distance scan over every ring of every fill, its points converted on
/// every call): one ring of a fill with its box and two edge indexes, built once. Both tests give
/// exactly the brute-force answer ([`point_in_poly`], every edge's [`seg_dist`]); an index only
/// leaves out edges that provably cannot change it:
/// - point in polygon: an edge toggles the even-odd count only when `min(a.y, b.y) <= p.y <
///   max(a.y, b.y)`, so only the edges of `p`'s horizontal band are tested (the band index is
///   monotone in y); a point outside the ring's box is outside (above or below: no edge
///   straddles it; left: every straddling edge toggles, an even number on a closed ring; right:
///   the crossing x lies between the edge's ends, exact for integer nm vertices).
/// - every edge at least `r` away: an edge whose box misses the query box (`p` grown by `r + 1`
///   nm) is farther than `r` (the nearest point of a segment lies in its box), so only the edges
///   of the cells the query box touches are tested.
///
/// Rings below [`RING_INDEX_MIN`] edges are scanned (box tests only).
struct Ring {
    pts: Vec<Vec2>,
    bb: Aabb,
    /// Horizontal bands of height `bh` from `bb.min.y`: the edges (by first vertex) whose y range
    /// meets the band. Empty: no index.
    bh: f64,
    bands: Vec<Vec<u32>>,
    /// Square cells of side `cs` from `bb.min`, `nx` per row: the edges whose box meets the cell.
    cs: f64,
    nx: usize,
    ny: usize,
    cells: Vec<Vec<u32>>,
}

/// Rings with fewer edges are scanned without an index.
const RING_INDEX_MIN: usize = 48;
/// Most bands / cells per side of a ring's index.
const RING_INDEX_SIDE: usize = 256;

impl Ring {
    fn new(src: &[crate::model::Pt]) -> Ring {
        let pts: Vec<Vec2> = src.iter().map(|q| q.to_vec2()).collect();
        let n = pts.len();
        let bb = if n == 0 { Aabb { min: Vec2::default(), max: Vec2::default() } } else { super::draw::bbox_of(&pts) };
        let mut r = Ring { pts, bb, bh: 1.0, bands: Vec::new(), cs: 1.0, nx: 0, ny: 0, cells: Vec::new() };
        if n < RING_INDEX_MIN {
            return r;
        }
        let (w, h) = (bb.max.x - bb.min.x, bb.max.y - bb.min.y);
        let side = ((n as f64).sqrt().ceil() as usize).clamp(1, RING_INDEX_SIDE);
        let nb = (n / 2).clamp(1, RING_INDEX_SIDE * 4);
        r.bh = (h / nb as f64).max(1.0);
        r.bands = vec![Vec::new(); (h / r.bh).floor() as usize + 1];
        r.cs = (w.max(h) / side as f64).max(1.0);
        (r.nx, r.ny) = ((w / r.cs).floor() as usize + 1, (h / r.cs).floor() as usize + 1);
        r.cells = vec![Vec::new(); r.nx * r.ny];
        for i in 0..n {
            let (a, b) = (r.pts[i], r.pts[(i + 1) % n]);
            for k in r.band(a.y.min(b.y))..=r.band(a.y.max(b.y)) {
                r.bands[k].push(i as u32);
            }
            for y in r.cell_y(a.y.min(b.y))..=r.cell_y(a.y.max(b.y)) {
                for x in r.cell_x(a.x.min(b.x))..=r.cell_x(a.x.max(b.x)) {
                    r.cells[y * r.nx + x].push(i as u32);
                }
            }
        }
        r
    }
    fn len(&self) -> usize {
        self.pts.len()
    }
    /// Index of `v` from `lo` in steps of `step`, clamped to `0..n` (monotone in `v`).
    fn slot(v: f64, lo: f64, step: f64, n: usize) -> usize {
        (((v - lo) / step).floor().max(0.0) as usize).min(n - 1)
    }
    fn band(&self, y: f64) -> usize {
        Self::slot(y, self.bb.min.y, self.bh, self.bands.len())
    }
    fn cell_x(&self, x: f64) -> usize {
        Self::slot(x, self.bb.min.x, self.cs, self.nx)
    }
    fn cell_y(&self, y: f64) -> usize {
        Self::slot(y, self.bb.min.y, self.cs, self.ny)
    }
    fn edge(&self, i: usize) -> (Vec2, Vec2) {
        (self.pts[i], self.pts[(i + 1) % self.pts.len()])
    }
    /// [`point_in_poly`] of `p` in the ring.
    fn pip(&self, p: Vec2) -> bool {
        if p.x < self.bb.min.x || p.x > self.bb.max.x || p.y < self.bb.min.y || p.y > self.bb.max.y {
            return false;
        }
        if self.bands.is_empty() {
            return point_in_poly(p, &self.pts);
        }
        let mut inside = false;
        for &i in &self.bands[self.band(p.y)] {
            let (a, b) = self.edge(i as usize);
            if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
                inside = !inside;
            }
        }
        inside
    }
    /// Every edge of the ring lies at least `r` from `p` ([`seg_dist`]).
    fn far(&self, p: Vec2, r: f64) -> bool {
        let q = r + 1.0;
        let (lo, hi) = (Vec2 { x: p.x - q, y: p.y - q }, Vec2 { x: p.x + q, y: p.y + q });
        if hi.x < self.bb.min.x || lo.x > self.bb.max.x || hi.y < self.bb.min.y || lo.y > self.bb.max.y {
            return true;
        }
        let n = self.pts.len();
        if self.cells.is_empty() {
            return (0..n).all(|i| seg_dist(p, self.pts[i], self.pts[(i + 1) % n]) >= r);
        }
        for y in self.cell_y(lo.y)..=self.cell_y(hi.y) {
            for x in self.cell_x(lo.x)..=self.cell_x(hi.x) {
                for &i in &self.cells[y * self.nx + x] {
                    let (a, b) = self.edge(i as usize);
                    if seg_dist(p, a, b) < r {
                        return false;
                    }
                }
            }
        }
        true
    }
}

/// One fill piece of a pour, indexed ([`Ring`]).
struct FillGeo {
    layer: u32,
    outer: Ring,
    holes: Vec<Ring>,
}

/// The fills of every pour of a board, indexed once (F7): [`in_piece`] and [`in_fill_on`] with the
/// same answers, in O(edges near the point) instead of O(fill vertices) plus a conversion of
/// every ring per call.
pub struct FillIndex {
    pours: Vec<Vec<FillGeo>>,
}

impl FillGeo {
    fn new(f: &crate::model::PourFill) -> FillGeo {
        FillGeo { layer: f.layer, outer: Ring::new(&f.outer), holes: f.holes.iter().map(|h| Ring::new(h)).collect() }
    }
    /// [`in_piece`] of this fill.
    fn in_piece(&self, p: Vec2, r: f64) -> bool {
        self.outer.len() >= 3 && self.outer.pip(p) && self.outer.far(p, r) && self.holes.iter().all(|h| h.len() < 3 || (!h.pip(p) && h.far(p, r)))
    }
}

impl FillIndex {
    pub fn new(model: &BoardModel) -> FillIndex {
        FillIndex { pours: model.pours.iter().map(|z| z.fills.iter().map(FillGeo::new).collect()).collect() }
    }
    /// [`in_piece`] of fill `fi` of pour `zi`.
    pub fn in_piece(&self, zi: usize, fi: usize, p: Vec2, r: f64) -> bool {
        self.pours[zi][fi].in_piece(p, r)
    }
    /// [`in_fill_on`] of pour `zi`.
    pub fn in_fill_on(&self, zi: usize, layer: Option<u32>, p: Vec2, r: f64) -> bool {
        (0..self.pours[zi].len()).any(|fi| layer.is_none_or(|l| self.pours[zi][fi].layer == l) && self.in_piece(zi, fi, p, r))
    }
}

/// The stub of a pad at `c` to `p`, legal under the static checks ([`Drawer::check_ok`], [`Drawer::stub_own_ok`]),
/// of the shapes [`stub_shapes`] gives, picked by [`pick_stub`]. The sites stay those of all 32 directions; a stub
/// off the grid becomes an elbow, never a lost site.
#[allow(clippy::too_many_arguments)]
fn stub_legal(dr: &Drawer, octi: bool, net: i32, layer: u32, w: f64, c: Vec2, p: Vec2, pad: usize, vias: &[(Vec2, f64)]) -> Option<Vec<Item>> {
    let legal = stub_shapes(octi, net, layer, w, c, p).into_iter().filter(|st| st.iter().all(|t| dr.check_ok(t) && dr.stub_own_ok(t, pad, vias))).collect();
    pick_stub(dr.model, net, c, p, legal)
}

/// The shapes of a stub from a pad at `c` to `p`, as track items: one segment, or, in the octilinear style (user
/// 2026-12-05, root-causes action 11) off the 45 degree grid, the two elbows on it: the axis leg off the pad and then
/// the diagonal, or the other way round. Plane stubs and the stitching's pad stubs and island joins. O(1).
pub(super) fn stub_shapes(octi: bool, net: i32, layer: u32, w: f64, c: Vec2, p: Vec2) -> Vec<Vec<Item>> {
    let d = p - c;
    let k = d.x.abs().min(d.y.abs());
    let axis = Vec2 { x: d.x.signum() * (d.x.abs() - k), y: d.y.signum() * (d.y.abs() - k) };
    if !octi || on_grid(d) {
        return vec![vec![track_item(net, layer, w, c, p, None)]];
    }
    [c + axis, p - axis].into_iter().map(|m| vec![track_item(net, layer, w, c, m, None), track_item(net, layer, w, m, p, None)]).collect()
}

/// Of the `legal` shapes ([`stub_shapes`]) of a stub of `net` from `c` to `p`, the one to draw: the straight one,
/// else the first elbow with no leg wholly inside a pad of the net (stub-angles r6c/r6d: KiCad's Cleanup deletes such
/// a leg (tidy step 2a), which leaves the stub's end off that pad's centre, so that elbow is no legal stub and the
/// site search goes on). O(legs x pads of the net within 3 mm).
pub(super) fn pick_stub(model: &BoardModel, net: i32, c: Vec2, p: Vec2, legal: Vec<Vec<Item>>) -> Option<Vec<Item>> {
    if legal.len() == 1 && legal[0].len() == 1 {
        return legal.into_iter().next();
    }
    let near = cleanup_pads(model, net, &[c, p]);
    legal.into_iter().find(|st| !st.iter().any(|t| leg_in_pad(model, &near, t)))
}

/// The pads of `net` within 3 mm of one of `at`: the candidates of [`leg_in_pad`] for a stub whose legs end there.
fn cleanup_pads(model: &BoardModel, net: i32, at: &[Vec2]) -> Vec<usize> {
    (0..model.pads.len()).filter(|&i| model.pads[i].net == net && at.iter().any(|&q| (model.pads[i].center.to_vec2() - q).len() < 3.0e6)).collect()
}

/// Whether KiCad's Cleanup deletes stub track `t` as lying wholly inside one of the pads `near` ([`super::tidy::track_in_pad`]).
fn leg_in_pad(model: &BoardModel, near: &[usize], t: &Item) -> bool {
    matches!(t, Item::Track(t) if near.iter().any(|&i| super::tidy::track_in_pad(model, i, t.layer, t.prim.start(), t.prim.end(), t.width as f64)))
}

/// Plane stub counter (stub-angles r6d): the stub `items` lose a pad-centre end in KiCad's Cleanup — a track end on
/// the centre of a pad of their net that only legs Cleanup deletes ([`leg_in_pad`]) reach. KiCad's tools are the spec:
/// a trace ends at its pad's centre.
pub fn stub_off_centre(model: &BoardModel, items: &[Item]) -> bool {
    let tracks: Vec<&crate::model::TrackItem> = items.iter().filter_map(|i| if let Item::Track(t) = i { Some(t) } else { None }).collect();
    let Some(t0) = tracks.first() else { return false };
    let math = |q: crate::geom::quant::IVec2| Vec2 { x: f64::from(q.x), y: -f64::from(q.y) };
    let ends: Vec<Vec2> = tracks.iter().flat_map(|t| [math(t.prim.start()), math(t.prim.end())]).collect();
    let centres: Vec<Vec2> = model.pads.iter().filter(|q| q.net == t0.net).map(|q| q.center.to_vec2()).filter(|c| ends.iter().any(|e| (*e - *c).len() < 1.0e3)).collect();
    let near = cleanup_pads(model, t0.net, &centres);
    let kept: Vec<Vec2> = items.iter().filter(|i| matches!(i, Item::Track(_)) && !leg_in_pad(model, &near, i)).flat_map(|i| if let Item::Track(t) = i { vec![math(t.prim.start()), math(t.prim.end())] } else { vec![] }).collect();
    centres.iter().any(|c| !kept.iter().any(|e| (*e - *c).len() < 1.0e3))
}

/// Length of the stub whose end is `d` from its pad: both legs of the elbow in the octilinear style.
fn stub_len(octi: bool, d: Vec2) -> f64 {
    let (a, b) = (d.x.abs(), d.y.abs());
    if octi && !on_grid(d) { (a - b).abs() + std::f64::consts::SQRT_2 * a.min(b) } else { d.len() }
}

/// Is the stretch `d` on the 45 degree grid, to within 10 um across its length (a zero-length one is)? A
/// tighter test made a 0.3 um miss an elbow with a leg of that length (esp r4: a zero-length track).
fn on_grid(d: Vec2) -> bool {
    let a = d.y.atan2(d.x) / std::f64::consts::FRAC_PI_4;
    d.len() * ((a - a.round()).abs() * std::f64::consts::FRAC_PI_4).sin() < 10_000.0
}

/// Plane stub counter: the track segments of `items` off the 45 degree grid.
pub fn off_grid_stubs(items: &[Item]) -> usize {
    items.iter().filter(|i| matches!(i, Item::Track(t) if matches!(t.prim, TrackPrim::Seg { a, b } if !on_grid(Vec2 { x: (b.x - a.x) as f64, y: (b.y - a.y) as f64 })))).count()
}

/// The pads of `net` (with each of their layers) whose centre lies within `reach` of `c`: the
/// candidates of [`off_own_pads`] around a search.
fn own_pads_near(model: &BoardModel, net: i32, c: Vec2, reach: f64) -> Vec<(&crate::model::Pad, u32)> {
    model.pads.iter().filter(|q| q.net == net && (q.center.to_vec2() - c).len() < reach).flat_map(|q| q.layers.iter().map(move |&l| (q, l))).collect()
}

/// A stub via of radius `r` at `p` stays off the pads `near` of its net (the stitch rule, stitch.rs
/// `own_pad_ok`): no via in a pad unless `[vias] via_in_pad` (then centred inside it), never dipping
/// partly into one.
fn off_own_pads(dr: &Drawer, near: &[(&crate::model::Pad, u32)], p: Vec2, r: f64) -> bool {
    let tol = dr.model.rules.max_error.max(0) as f64;
    near.iter().all(|&(q, l)| {
        let d = crate::geom::point_skeleton(p, &dr.model.skeleton(q, l));
        d >= r + tol || (dr.opts.via_in_pad && d <= 0.0)
    })
}

/// Place the stub and via of `rq` (see the module doc); the copper is indexed in `dr`. The via
/// stands inside the pour's fill ([`in_fill`]); a pad with no such site within reach is no
/// plane pad (the caller joins it by a signal connection instead, D6b).
///
/// Of the sites of every allowed via size (the net class via, and each smaller Board Setup via
/// whose pi x drill covers the pad's narrow side, [`carrying_sizes`]; user 2026-12-07), the
/// cheapest: the stub's length price plus the `via_squeeze` price of the room the via leaves (a via
/// in a narrow pass between pads takes the way other pads fan out by, power-via rules 5 and 7) plus
/// `small_via_mm` per mm of diameter below the class via (ties keep the class via). The rings start
/// at the pad edge, per direction where the ray leaves the pad (sites in or on the pad are
/// skipped), 0.1 mm apart, and are searched outward until
/// the length price alone exceeds the best site's price (the squeeze price is never negative). A
/// fan-out pad gets no track-only stub (its spokes already join its own-layer fill).
/// `vias`: the stub vias placed before (centre, radius); a stub keeps off them and off the
/// other pads of its net (no sliver connection, [`Drawer::stub_own_ok`]), its via keeps a gap
/// to them (or KiCad's minimum connection width check flags the lens between the two discs).
///
/// `shared` (4.4, `[planes] terminals`; empty = off): own-net copper already on the plane. A
/// stub may end on one of them instead of a via of its own, within the same reach, priced by
/// its length and the via's current load ([`load_price`]); it competes with an own via (which
/// pays the `via` price) as the via-like option. `ball` (the pad is a ball of a ball-grid
/// footprint): a share where the pad or the via ([`PlaneVia::ball`]) is a ball's adds
/// `last_resort` times the `via` price (user 2026-11-13: "sharing only when not possible in any
/// other way"), so it wins only where no own via site is within reach.
#[allow(clippy::too_many_arguments)]
pub fn place(dr: &mut Drawer, rq: &Req, cost: &SiteCost, vias: &[(Vec2, f64)], shared: &[PlaneVia], ball: bool, last_resort: f64) -> Result<Out, String> {
    let (model, b) = (dr.model, dr.b);
    let pad = &model.pads[rq.pad];
    let ob = &b.proj.obstacles[rq.obs];
    let pour = &model.pours[rq.pour];
    let layer_idx = b.smd_layer(rq.obs).unwrap_or(0);
    let lid = b.signal_layers[layer_idx];
    let c = ob.center;
    let zs = cost.pours_of(model, rq);
    let rpad = ob.poly.iter().map(|&p| (p - c).len()).fold(0.0, f64::max);
    // The pad's inradius: the ring of sites starts at the pad edge, and 2x it is the pad's narrow side.
    let edge = |p: Vec2| (0..ob.poly.len()).map(|i| seg_dist(p, ob.poly[i], ob.poly[(i + 1) % ob.poly.len()])).fold(f64::INFINITY, f64::min);
    let rin = edge(c).min(rpad);
    // a site centred in or on the pad (the ring starts at its edge; `via_own_pad_ok` passes a centre
    // inside the pad): never a via of this ring, as before the ring started at the pad edge
    let in_pad = |p: Vec2| point_in_poly(p, &ob.poly) || edge(p) < 1.0;
    // The via stays off the pads of its net (the stitch rule, stitch.rs `own_pad_ok`): no via in a
    // pad unless `[vias] via_in_pad` (then centred inside it), never dipping partly into one. Needed
    // since the ring starts at the pad edge (a 0.8 mm via half over a 3 x 2 mm pad), and it keeps a
    // pin's via out of its decoupling cap's pad (fanout_via_join). Own-net pads within reach only.
    let near = own_pads_near(model, rq.net, pad.center.to_vec2(), 2.0 * rpad + 8.0e6);
    let off_pads = |p: Vec2, r: f64| off_own_pads(dr, &near, p, r);
    let sizes = via_sizes(&model.rules, rq.net, dr.opts);
    let step = 0.1e6;
    let octi = cost.octi;
    let dirs: Vec<Vec2> = (0..32)
        .map(|i| {
            let a = i as f64 * std::f64::consts::PI / 16.0;
            Vec2 { x: a.cos(), y: a.sin() }
        })
        .collect();
    // A track alone (D6b): see [`best_track`]. A fan-out pad: its spokes already join that fill
    // (RCA A1), so the track is its last fallback after a joined passive pad ([`place_track`]).
    let best_track = if rq.fanout { None } else { best_track(dr, rq, cost, vias, &dirs) };
    let via_price = cost.via();
    let mut best_via: Option<(f64, Vec2, ViaSize)> = None;
    // Every size compares at its best site (user 2026-12-07): the net class via first, a smaller one
    // only while pi x drill >= the pad's narrow side, priced `small_via_mm` per mm of diameter below
    // the class via (ties keep the class via).
    let class_d = sizes.first().map_or(0, |s| s.d);
    // per direction the ring starts at the pad edge (the ray's exit from the pad outline)
    let starts: Vec<f64> = dirs.iter().map(|&u| ray_exit(&ob.poly, c, u).unwrap_or(rin)).collect();
    let dmax = rpad + 3.0e6;
    for &sz in &carrying_sizes(&sizes, 2.0 * rin) {
        let extra = via_price + cost.small_via_mm * (class_d - sz.d) as f64 / 1e6;
        let mut best: Option<(f64, Vec2)> = None;
        // below the cheapest site of this size so far, and of the sizes before it
        let bound = |best: Option<(f64, Vec2)>| best.map_or(f64::INFINITY, |(bc, _)| bc).min(best_via.map_or(f64::INFINITY, |(bv, ..)| bv - extra));
        for k in 0.. {
            // every direction's start is at least the inradius
            let lo = rin + k as f64 * step;
            if lo > dmax || cost.mm * lo / 1e6 >= bound(best) {
                break;
            }
            for (u, &e) in dirs.iter().zip(&starts) {
                let d = e + k as f64 * step;
                let p = c + *u * d;
                if d > dmax || in_pad(p) {
                    continue;
                }
                if !cost.via_ok_for(model, &zs, rq, p, 0.5 * sz.d as f64) {
                    continue;
                }
                let price = cost.mm * stub_len(octi, *u * d) / 1e6 + cost.squeeze(dr.point_room(p, sz, rq.net), sz.d as f64) + cost.fanout_price(b, rq, p, 0.5 * sz.d as f64).0;
                if price >= bound(best) {
                    continue;
                }
                // The pour must flow around the via: keep the pour's minimum width extra clearance.
                let crowd = via_item(rq.net, p, ViaSize { d: sz.d + 2 * pour.min_thickness.max(0), drill: sz.drill }, None);
                // The via must not dip partly into its own pad either (KiCad connection width;
                // a 0.5 mm pitch FPC connector: a GND stub via 3 um into the 0.3 mm oval pad, 0.09 mm).
                let r = 0.5 * sz.d as f64;
                if vias.iter().any(|&(q, rq2)| (q - p).len() < r + rq2 + 1_000.0) {
                    continue;
                }
                if !off_pads(p, r) || !dr.check_ok(&crowd) || !dr.via_hole_ok(p, sz, rq.net) || !dr.via_own_pad_ok(p, sz, rq.net) || stub_legal(dr, octi, rq.net, lid, rq.w, c, p, rq.pad, vias).is_none() {
                    continue;
                }
                best = Some((price, p));
            }
        }
        if let Some((price, p)) = best {
            best_via = Some((price + extra, p, sz));
        }
    }
    // 4.4: own-net copper already on the plane within the same reach. The stub ends on that via's
    // centre (no sliver); it pays its length and the via's load, not a via.
    let own_nm = best_via.map(|(_, p, _)| stub_len(octi, p - c));
    let mut best_share: Option<(f64, usize)> = None;
    for (k, v) in shared.iter().enumerate() {
        let len = (v.at - c).len();
        if v.dead || v.net != rq.net || len > rpad + 3.0e6 || !cost.via_ok_for(model, &zs, rq, v.at, 0.5 * v.size.d as f64) {
            continue;
        }
        // pour-pads: the excess is priced at the stub this pad keeps once the re-site moves the via
        // to its members' Weber point (plane_via_3r: 3 pads 1.5 mm round a centre share one via),
        // not at the owner's site where it stands now.
        let moved = stub_len(octi, if v.pts.is_empty() { v.at } else { weber(&[v.pts.as_slice(), &[c]].concat()) } - c);
        let price = cost.mm * stub_len(octi, v.at - c) / 1e6 + load_price(v, rq.w, via_price) + if ball || v.ball { last_resort * via_price } else { 0.0 } + cost.fanout_price(b, rq, v.at, 0.5 * v.size.d as f64).0 + cost.share_excess(rq, moved, own_nm);
        if best_share.is_some_and(|(bc, _)| price >= bc) {
            continue;
        }
        if stub_legal(dr, octi, rq.net, lid, rq.w, c, v.at, rq.pad, vias).is_none() {
            continue;
        }
        best_share = Some((price, k));
    }
    // The via-like option (reaches every layer the pour fills): the cheaper of an own via and a
    // share.
    let share_wins = best_share.is_some_and(|(ps, _)| best_via.is_none_or(|(pv, ..)| ps < pv));
    if let (true, Some((ps, k))) = (share_wins, best_share) {
        best_via = Some((ps, shared[k].at, shared[k].size));
    }
    // A via reaches every layer the pour fills; a track only the fill on its own layer, which the
    // signals routed later on that layer can cut off (a 2-layer badge, D6b: with tracks preferred
    // wherever cheaper, 35 of 35 GND stubs became F.Cu tracks, 16 pour pieces were cut off
    // instead of 6, 12 connections fewer). So where the pour also fills a layer the pad has no
    // copper on, a via site wins and a track is the fallback; where it fills only the pad's own
    // layers, the via adds no access and the cheaper of the two wins.
    let other_layers = zs.iter().flat_map(|&k| model.pours[k].fills.iter()).any(|f| !b.signal_layers.iter().enumerate().any(|(l, &id)| id == f.layer && ob.layers.has(l)));
    let take_track = match (best_track, best_via) {
        (Some(_), None) => true,
        (Some((bt, ..)), Some((bv, ..))) => !other_layers && bt <= bv,
        _ => false,
    };
    // copper-trace: the three options with their prices (mm), the chosen one named at the end
    let opt = |k: &str, pr: f64, p: Vec2| serde_json::json!({"option": k, "price_mm": (pr * 1e3).round() / 1e3, "at": super::trace::pt(p), "len_mm": (((p - c).len() / 1e3).round() / 1e3)});
    let own_via = if share_wins { None } else { best_via };
    let mut dec = serde_json::json!({
        "track": best_track.map(|(pr, p, _)| opt("track into the fill", pr, p)),
        "own_via": own_via.map(|(pr, p, _)| opt("own via", pr, p)),
        "share": best_share.map(|(pr, k)| opt("share a via on the plane", pr, shared[k].at)),
        "rule": if other_layers { "the pour fills a layer the pad has no copper on: a via site wins over a track" } else { "the cheaper option wins" },
        "via_price_mm": via_price,
    });
    dec["chosen"] = serde_json::Value::from(if take_track { "track" } else if share_wins { "share" } else if best_via.is_some() { "own_via" } else { "none" });
    match (best_track, best_via) {
        (Some((price, p, tl)), _) if take_track => {
            let stub = stub_legal(dr, octi, rq.net, tl, rq.w, c, p, rq.pad, vias).expect("searched legal");
            let h: Vec<_> = stub.iter().map(|t| dr.commit(t)).collect();
            let (_, exit, course) = cost.fanout_price(b, rq, p, 0.0);
            return Ok(Out { items: stub, via: None, size: sizes.first().copied().unwrap_or(ViaSize { d: 0, drill: 0 }), end: p, layer: tl, stub_nm: stub_len(cost.octi, p - c), shared: None, handles: h, dec, exit, own_nm, course, joined: None, price });
        }
        (_, Some((price, p, sz))) if share_wins => {
            let stub = stub_legal(dr, octi, rq.net, lid, rq.w, c, p, rq.pad, vias).expect("searched legal");
            let h: Vec<_> = stub.iter().map(|t| dr.commit(t)).collect();
            let (_, exit, course) = cost.fanout_price(b, rq, p, 0.5 * sz.d as f64);
            return Ok(Out { items: stub, via: None, size: sz, end: p, layer: lid, stub_nm: stub_len(cost.octi, p - c), shared: best_share.map(|(_, k)| k), handles: h, dec, exit, own_nm, course, joined: None, price });
        }
        (_, Some((price, p, sz))) => {
            let vi = via_item(rq.net, p, sz, None);
            let mut stub = stub_legal(dr, octi, rq.net, lid, rq.w, c, p, rq.pad, vias).expect("searched legal");
            let hv = dr.commit(&vi);
            let mut handles: Vec<_> = stub.iter().map(|t| dr.commit(t)).collect();
            handles.push(hv);
            stub.push(vi);
            let (_, exit, course) = cost.fanout_price(b, rq, p, 0.5 * sz.d as f64);
            return Ok(Out { items: stub, via: Some(p), size: sz, end: p, layer: lid, stub_nm: stub_len(cost.octi, p - c), shared: None, handles, dec, exit, own_nm, course, joined: None, price });
        }
        _ => {}
    }
    if crate::dbg::on("TOPO_VIADBG") {
        // Diagnosis (D1, report only): would a site be clean on the static board alone (pads,
        // holes, edge, keepouts, existing copper), i.e. is the pad crowded out by the copper
        // placed before it (wide wires, other vias and stubs)?
        let mut static_ok = 0usize;
        let mut tried = 0usize;
        for &sz in &sizes {
            let mut d = rin;
            while d <= rpad + 3.0e6 {
                for u in &dirs {
                    let p = c + *u * d;
                    if in_pad(p) {
                        continue;
                    }
                    tried += 1;
                    let crowd = via_item(rq.net, p, ViaSize { d: sz.d + 2 * pour.min_thickness.max(0), drill: sz.drill }, None);
                    let stub = track_item(rq.net, lid, rq.w, c, p, None);
                    if dr.checker.check_items(&[crowd]).violations.is_empty() && dr.via_hole_ok(p, sz, rq.net) && dr.via_own_pad_ok(p, sz, rq.net) && dr.checker.check_items(&[stub]).violations.is_empty() {
                        static_ok += 1;
                    }
                }
                d += step;
            }
        }
        eprintln!("PLANEDBG pad {}.{} net {} at ({:.3},{:.3}) sites {tried} clean-on-static-board {static_ok}", pad.ref_, pad.number, rq.net, c.x / 1e6, -c.y / 1e6);
    }
    Err(format!("pad {}.{}: no via site inside the pour's fill and no track into a fill on its own layer within 3 mm for a stub into its plane", pad.ref_, pad.number))
}

/// A track alone (D6b): where the pour has a fill on a layer the pad has copper on, a stub on
/// that layer ending inside the fill joins the pad with no via (qmtech C7.1 beside the F.Cu-only
/// 1V8 pour). Priced by length only; a via site pays the `via` factor on top. (price, end, layer).
fn best_track(dr: &Drawer, rq: &Req, cost: &SiteCost, vias: &[(Vec2, f64)], dirs: &[Vec2]) -> Option<(f64, Vec2, u32)> {
    let (model, b) = (dr.model, dr.b);
    let ob = &b.proj.obstacles[rq.obs];
    let c = ob.center;
    let zs = cost.pours_of(model, rq);
    let rpad = ob.poly.iter().map(|&p| (p - c).len()).fold(0.0, f64::max);
    let step = 0.1e6;
    let mut best_track: Option<(f64, Vec2, u32)> = None;
    for l in (0..b.signal_layers.len()).filter(|&l| ob.layers.has(l)) {
        let tl = b.signal_layers[l];
        if !zs.iter().any(|&k| model.pours[k].fills.iter().any(|f| f.layer == tl)) {
            continue;
        }
        let mut d = step;
        while d <= rpad + 3.0e6 {
            if best_track.is_some_and(|(bc, ..)| cost.mm * d / 1e6 >= bc) {
                break;
            }
            for u in dirs {
                let p = c + *u * d;
                if point_in_poly(p, &ob.poly) || !cost.track_ok_at(model, &zs, tl, p, 0.5 * rq.w) {
                    continue;
                }
                let price = cost.mm * stub_len(cost.octi, p - c) / 1e6 + cost.fanout_price(b, rq, p, 0.0).0;
                if best_track.is_some_and(|(bc, ..)| price >= bc) {
                    continue;
                }
                if stub_legal(dr, cost.octi, rq.net, tl, rq.w, c, p, rq.pad, vias).is_none() {
                    continue;
                }
                best_track = Some((price, p, tl));
            }
            d += step;
        }
    }
    best_track
}

/// fanout-via-size (lead 2026-12-07, never drop): a fan-out pad with no via site of any size and no
/// passive pad's via to join takes the track into its own-layer fill as the last fallback before
/// its spokes alone (qm ADV7511.18: the routes cut every spoke).
pub fn place_track(dr: &mut Drawer, rq: &Req, cost: &SiteCost, vias: &[(Vec2, f64)]) -> Option<Out> {
    let dirs: Vec<Vec2> = (0..32)
        .map(|i| {
            let a = i as f64 * std::f64::consts::PI / 16.0;
            Vec2 { x: a.cos(), y: a.sin() }
        })
        .collect();
    let (price, p, tl) = best_track(dr, rq, cost, vias, &dirs)?;
    let c = dr.b.proj.obstacles[rq.obs].center;
    let stub = stub_legal(dr, cost.octi, rq.net, tl, rq.w, c, p, rq.pad, vias).expect("searched legal");
    let h: Vec<_> = stub.iter().map(|t| dr.commit(t)).collect();
    let (_, exit, course) = cost.fanout_price(dr.b, rq, p, 0.0);
    let sz = via_sizes(&dr.model.rules, rq.net, dr.opts).first().copied().unwrap_or(ViaSize { d: 0, drill: 0 });
    let dec = serde_json::json!({"chosen": "track", "rule": "fan-out pad: no via site and no passive pad's via to join; the track into its own-layer fill is the last fallback"});
    Some(Out { items: stub, via: None, size: sz, end: p, layer: tl, stub_nm: stub_len(cost.octi, p - c), shared: None, handles: h, dec, exit, own_nm: None, course, joined: None, price })
}

/// Distance from `c` (inside `poly`) along the unit direction `u` to where the ray leaves the
/// outline (the nearest edge it crosses); `None` if it crosses none. O(vertices).
fn ray_exit(poly: &[Vec2], c: Vec2, u: Vec2) -> Option<f64> {
    let cross = |a: Vec2, b: Vec2| a.x * b.y - a.y * b.x;
    (0..poly.len())
        .filter_map(|i| {
            let (a, e) = (poly[i], poly[(i + 1) % poly.len()] - poly[i]);
            let den = cross(u, e);
            if den.abs() < 1e-9 {
                return None;
            }
            let w = a - c;
            let (t, s) = (cross(w, e) / den, cross(w, u) / den);
            (t >= 0.0 && (0.0..=1.0).contains(&s)).then_some(t)
        })
        .reduce(f64::min)
}

/// fanout-via-size (user 2026-12-07): a fan-out pad with no via site of any size joins the via of a
/// same-net pad of a 2-pad part (its decoupling capacitor) within the stub reach (3 mm past the pad):
/// a stub on the pad's layer to that pad's centre (traces end at pad centre), priced by length and
/// the fan-out terms; the cheapest wins. `outs`: the stage's stubs by request; the joined pad's stub
/// must reach the plane through a via (its own or a shared one). The stub is checked laid from the
/// joined pad's centre: [`Drawer::stub_own_ok`] counts the pad a stub starts in as its own copper,
/// so it still keeps off every other own-net pad and the stub vias. O(requests x checker queries).
pub fn join_pad(dr: &mut Drawer, rq: &Req, cost: &SiteCost, reqs: &[Req], outs: &[Option<Out>], vias: &[(Vec2, f64)]) -> Option<Out> {
    let (price, k, stub) = best_join(dr, rq, cost, reqs, outs, vias)?;
    let (b, q) = (dr.b, &reqs[k]);
    let c = b.proj.obstacles[rq.obs].center;
    let p = b.proj.obstacles[q.obs].center;
    let lid = b.signal_layers[b.smd_layer(rq.obs).unwrap_or(0)];
    let h: Vec<_> = stub.iter().map(|t| dr.commit(t)).collect();
    let (_, exit, course) = cost.fanout_price(b, rq, p, 0.0);
    let pd = &dr.model.pads[q.pad];
    let dec = serde_json::json!({"chosen": "join_pad", "pad": format!("{}.{}", pd.ref_, pd.number), "price_mm": (price * 1e3).round() / 1e3, "len_mm": (((p - c).len() / 1e3).round() / 1e3),
        "rule": "a stub to the centre of a same-net 2-pad part's pad whose stub has a via, priced with its share of that via"});
    Some(Out { items: stub, via: None, size: ViaSize { d: 0, drill: 0 }, end: p, layer: lid, stub_nm: stub_len(cost.octi, p - c), shared: None, handles: h, dec, exit, own_nm: None, course, joined: Some((q.pad, q.obs)), price })
}

/// The cheapest join of [`join_pad`], not committed: (price, index of the joined pad's request, stub). Price =
/// the stub's real length + its fan-out terms + the `via` price divided by the pads that via then serves (stub-angles
/// r6b: the join competes with the pad's own via, user 2026-12-07). O(requests x (requests + checker queries)).
pub fn best_join(dr: &Drawer, rq: &Req, cost: &SiteCost, reqs: &[Req], outs: &[Option<Out>], vias: &[(Vec2, f64)]) -> Option<(f64, usize, Vec<Item>)> {
    let b = dr.b;
    let ob = &b.proj.obstacles[rq.obs];
    let c = ob.center;
    let layer_idx = b.smd_layer(rq.obs).unwrap_or(0);
    let lid = b.signal_layers[layer_idx];
    let reach = ob.poly.iter().map(|&p| (p - c).len()).fold(0.0, f64::max) + 3.0e6;
    // pads a via at `at` serves: its owner, its sharers, and the pads joined to one of them
    let served = |at: Vec2| {
        let on: Vec<usize> = outs.iter().enumerate().filter(|(_, o)| o.as_ref().is_some_and(|o| o.via == Some(at) || (o.shared.is_some() && (o.end - at).len() <= 1.0))).map(|(i, _)| reqs[i].pad).collect();
        on.len() + outs.iter().filter(|o| o.as_ref().is_some_and(|o| o.joined.is_some_and(|(jp, _)| on.contains(&jp)))).count()
    };
    let mut best: Option<(f64, usize, Vec<Item>)> = None;
    for (k, (q, o)) in reqs.iter().zip(outs).enumerate() {
        let Some(o) = o else { continue };
        let p = b.proj.obstacles[q.obs].center;
        let len = (p - c).len();
        if q.net != rq.net || q.pad == rq.pad || !cost.two_pad.contains(&q.pad) || (o.via.is_none() && o.shared.is_none()) || len > reach || !b.proj.obstacles[q.obs].layers.has(layer_idx) {
            continue;
        }
        let price = cost.mm * stub_len(cost.octi, p - c) / 1e6 + cost.fanout_price(b, rq, p, 0.0).0 + cost.via() / (served(o.end) + 1) as f64;
        if best.as_ref().is_some_and(|(bp, ..)| price >= *bp) {
            continue;
        }
        if let Some(stub) = stub_legal(dr, cost.octi, rq.net, lid, rq.w, p, c, rq.pad, vias) {
            best = Some((price, k, stub));
        }
    }
    best
}

/// Where a wire from a plane pad that no stub serves ends on its pour (4.4, planes as terminals):
/// the pour is a terminal of the net like a pad, so the pad is wired to the pour's nearest
/// filled copper instead of to another pad of the net (user rule 2026-11-10).
#[derive(Clone, Debug)]
pub struct FarTerm {
    pub conn: usize,
    pub at: Vec2,
    /// Model layers where the fill covers the end (the wire may end on any of them).
    pub layers: Vec<u32>,
    /// Side of the terminal square (the wire's width).
    pub size: f64,
    /// Straight price of the candidate (mm: distance plus a via where the pad has no copper on
    /// its layers); the path search picks among the candidates.
    pub price: f64,
    /// Candidates within [`FAR_SPACING_NM`] of this one that the spacing set aside (cheapest
    /// straight price first, at most [`FAR_ALTS`], at least w apart): the path search
    /// compares them with this one once this one is picked, so the spacing never drops a better
    /// end (no `alts` of their own).
    pub alts: Vec<FarTerm>,
}

/// Most set-aside candidates kept next to a far-terminal candidate ([`FarTerm::alts`]).
pub const FAR_ALTS: usize = 8;

/// Fewest pads of a ball-grid cluster ([`bga_footprints`]).
pub const BGA_MIN_BALLS: usize = 16;
/// Largest gap along a grid axis, in pitches, that still joins two balls into one cluster (a
/// DDR BGA-96's two 3-column blocks are 4 pitches apart; a module's two pin rows tens of mm).
pub const BGA_MAX_GAP_PITCHES: f64 = 4.0;

/// Largest ball pitch per axis, mm: the JEDEC BGA pitches (JEP95) run from 0.3 to 1.5 mm. A
/// grid of larger pitch (a keyboard's key contacts, a header field) is no ball grid.
pub const BGA_MAX_PITCH_MM: f64 = 1.5;

/// One ball-grid area: the footprint's reference and the box it covers (math frame).
#[derive(Clone, Debug)]
pub struct BgaArea {
    pub ref_: String,
    pub area: crate::geom::Aabb,
    pub balls: usize,
    /// Forced by `[planes] bga_refs`, not detected.
    pub forced: bool,
    /// The ball pads (indices into `model.pads`): the cluster's, or every pad of a forced one.
    pub pads: Vec<usize>,
}

/// The areas under the board's ball-grid footprints, math frame. Per footprint (pads grouped by
/// reference), SMD pads only (a THT connector or module is no BGA), in the footprint's own frame
/// (the pads' rotation), copper pads only (no paste-only aperture): the pitch per axis (the
/// smallest distance to the next pad in the same row, resp. column, that [`BGA_MIN_BALLS`] pads
/// share; rectangular pitches like 0.8 x 0.65 mm; at most [`BGA_MAX_PITCH_MM`]); pads joined along an axis when
/// they lie in one row (column) at most [`BGA_MAX_GAP_PITCHES`] pitches apart; a connected
/// cluster counts when it holds at least [`BGA_MIN_BALLS`] pads in at least 4 rows and 4 columns
/// and at least half of them have 3 or more neighbours one pitch away (a BGA, also with its
/// centre or a column band depopulated; not a QFN/QFP ring, a header pair, two pin rows of a
/// module). Its area is the box of its ball centres grown by half a pitch; a footprint may give
/// several. `overrides` (`[planes] bga_refs`): "REF" forces the whole footprint in (box of all
/// its pads), "-REF" keeps it out. O(pads log pads + per footprint n^2).
pub fn bga_footprints(model: &BoardModel, overrides: &[String]) -> Vec<BgaArea> {
    use crate::geom::Aabb;
    let forced_in: std::collections::BTreeSet<&str> = overrides.iter().filter(|r| !r.starts_with('-')).map(|r| r.as_str()).collect();
    let forced_out: std::collections::BTreeSet<&str> = overrides.iter().filter_map(|r| r.strip_prefix('-')).collect();
    let mut by_ref: std::collections::BTreeMap<&str, Vec<usize>> = std::collections::BTreeMap::new();
    for (i, p) in model.pads.iter().enumerate() {
        by_ref.entry(p.ref_.as_str()).or_default().push(i);
    }
    let bbox = |ps: &mut dyn Iterator<Item = Vec2>| {
        let mut b = Aabb { min: Vec2 { x: f64::INFINITY, y: f64::INFINITY }, max: Vec2 { x: f64::NEG_INFINITY, y: f64::NEG_INFINITY } };
        for p in ps {
            b.min = Vec2 { x: b.min.x.min(p.x), y: b.min.y.min(p.y) };
            b.max = Vec2 { x: b.max.x.max(p.x), y: b.max.y.max(p.y) };
        }
        b
    };
    let median = |mut v: Vec<f64>| {
        v.retain(|x| x.is_finite());
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied()
    };
    let mut out = Vec::new();
    for (&r, idx) in &by_ref {
        if forced_out.contains(r) {
            continue;
        }
        if forced_in.contains(r) {
            let ps: Vec<Vec2> = idx.iter().map(|&i| model.pads[i].center.to_vec2()).collect();
            let nn = median(ps.iter().enumerate().map(|(a, p)| ps.iter().enumerate().filter(|(b, _)| *b != a).map(|(_, q)| (*q - *p).len()).fold(f64::INFINITY, f64::min)).collect()).unwrap_or(0.0);
            out.push(BgaArea { ref_: r.to_string(), area: bbox(&mut ps.iter().copied()).grow(0.5 * nn), balls: ps.len(), forced: true, pads: idx.clone() });
            continue;
        }
        // Copper SMD pads only: a paste-only aperture grid (a QFN's exposed-pad paste windows) has
        // no copper layer and is no ball.
        let idx: Vec<usize> = idx.iter().copied().filter(|&i| model.pads[i].attr == crate::model::PadAttr::Smd && !model.pads[i].layers.is_empty()).collect();
        if idx.len() < BGA_MIN_BALLS {
            continue;
        }
        let phi = -model.pads[idx[0]].rotation_deg.to_radians();
        let pts: Vec<Vec2> = idx.iter().map(|&i| model.pads[i].center.to_vec2().rot(phi)).collect();
        let n = pts.len();
        // A rough scale first (median nearest neighbour), then the pitch per axis.
        let Some(d0) = median((0..n).map(|a| (0..n).filter(|&b| b != a).map(|b| (pts[b] - pts[a]).len()).fold(f64::INFINITY, f64::min)).collect()) else { continue };
        if d0 <= 0.0 {
            continue;
        }
        let row_tol = 0.25 * d0;
        let next = |a: usize, along_x: bool| {
            (0..n)
                .filter(|&b| b != a)
                .filter_map(|b| {
                    let d = pts[b] - pts[a];
                    let (u, v) = if along_x { (d.x, d.y) } else { (d.y, d.x) };
                    (v.abs() <= row_tol && u.abs() > row_tol).then_some(u.abs())
                })
                .fold(f64::INFINITY, f64::min)
        };
        // The pitch of an axis: the smallest next-pad distance that at least BGA_MIN_BALLS pads
        // share (within 15 %). Not the median over all pads: a QFN's two pin rows per axis are
        // 10 mm apart and would outvote its 0.35 mm pin pitch.
        let pitch = |along_x: bool| {
            let mut v: Vec<f64> = (0..n).map(|a| next(a, along_x)).filter(|x| x.is_finite()).collect();
            v.sort_by(f64::total_cmp);
            (0..v.len()).find(|&i| v[i..].iter().take_while(|&&x| x <= 1.15 * v[i]).count() >= BGA_MIN_BALLS).map(|i| v[i])
        };
        let (Some(px), Some(py)) = (pitch(true), pitch(false)) else { continue };
        if px.max(py) > (BGA_MAX_PITCH_MM + 1e-6) * 1e6 {
            continue;
        }
        let (tx, ty) = (0.15 * px, 0.15 * py);
        // Union-find over the axis neighbours (gap up to BGA_MAX_GAP_PITCHES pitches).
        let mut parent: Vec<usize> = (0..n).collect();
        fn find(p: &mut [usize], mut a: usize) -> usize {
            while p[a] != a {
                p[a] = p[p[a]];
                a = p[a];
            }
            a
        }
        let mut close = vec![0usize; n];
        for a in 0..n {
            for b in (a + 1)..n {
                let d = pts[b] - pts[a];
                let (ax, ay) = (d.x.abs(), d.y.abs());
                let in_row = ay <= ty && ax <= BGA_MAX_GAP_PITCHES * px + tx;
                let in_col = ax <= tx && ay <= BGA_MAX_GAP_PITCHES * py + ty;
                if in_row || in_col {
                    let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                    parent[ra] = rb;
                }
                if (ay <= ty && (ax - px).abs() <= tx) || (ax <= tx && (ay - py).abs() <= ty) {
                    close[a] += 1;
                    close[b] += 1;
                }
            }
        }
        let mut comps: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
        for a in 0..n {
            let root = find(&mut parent, a);
            comps.entry(root).or_default().push(a);
        }
        let distinct = |mut v: Vec<f64>, tol: f64| {
            v.sort_by(f64::total_cmp);
            v.windows(2).filter(|w| w[1] - w[0] > tol).count() + 1
        };
        for c in comps.values().filter(|c| c.len() >= BGA_MIN_BALLS) {
            let cols = distinct(c.iter().map(|&a| pts[a].x).collect(), tx);
            let rows = distinct(c.iter().map(|&a| pts[a].y).collect(), ty);
            let inner = c.iter().filter(|&&a| close[a] >= 3).count();
            if cols < 4 || rows < 4 || 2 * inner < c.len() {
                continue;
            }
            let area = bbox(&mut c.iter().map(|&a| model.pads[idx[a]].center.to_vec2())).grow(0.5 * px.max(py));
            out.push(BgaArea { ref_: r.to_string(), area, balls: c.len(), forced: false, pads: c.iter().map(|&a| idx[a]).collect() });
        }
    }
    out
}

/// The areas of [`bga_footprints`] without overrides.
pub fn bga_areas(model: &BoardModel) -> Vec<crate::geom::Aabb> {
    bga_footprints(model, &[]).into_iter().map(|b| b.area).collect()
}

/// Whether `p` stands in one of `areas` ([`bga_areas`]).
pub fn in_bga(areas: &[crate::geom::Aabb], p: Vec2) -> bool {
    areas.iter().any(|a| p.x >= a.min.x && p.x <= a.max.x && p.y >= a.min.y && p.y <= a.max.y)
}

/// Whether [`resite`] may move a shared via whose stubs come from the pads at `members` to `p`:
/// not into a ball-grid area (`areas`, [`bga_areas`]) unless one of those pads stands in it (the
/// room under a BGA is its balls' fan-out; parts under it, e.g. decoupling caps, keep theirs).
/// O(areas * members).
pub fn resite_ok(areas: &[crate::geom::Aabb], members: &[Vec2], p: Vec2) -> bool {
    let inside = |a: &crate::geom::Aabb, q: Vec2| q.x >= a.min.x && q.x <= a.max.x && q.y >= a.min.y && q.y <= a.max.y;
    areas.iter().all(|a| !inside(a, p) || members.iter().any(|&m| inside(a, m)))
}

/// Most far-terminal candidates per pad ([`far_candidates`]).
pub const FAR_CANDIDATES: usize = 24;

/// Whether a disc of radius `r` at `p` lies inside the one fill piece `f` (inside its outer ring,
/// outside its holes, at least `r` from every edge of them). O(piece vertices). The brute-force
/// reference of [`FillIndex::in_piece`], which the run uses.
#[cfg(test)]
fn in_piece(f: &crate::model::PourFill, p: Vec2, r: f64) -> bool {
    let ring = |pts: &[crate::model::Pt]| -> Vec<Vec2> { pts.iter().map(|q| q.to_vec2()).collect() };
    let far = |ps: &[Vec2]| (0..ps.len()).all(|i| seg_dist(p, ps[i], ps[(i + 1) % ps.len()]) >= r);
    let outer = ring(&f.outer);
    outer.len() >= 3
        && point_in_poly(p, &outer)
        && far(&outer)
        && f.holes.iter().all(|h| {
            let h = ring(h);
            h.len() < 3 || (!point_in_poly(p, &h) && far(&h))
        })
}

/// Spacing of the boundary samples of [`far_candidates`] and the least distance between two of
/// its candidates, nm.
pub const FAR_SAMPLE_NM: f64 = 0.5e6;
pub const FAR_SPACING_NM: f64 = 1.0e6;

/// Where the wire of `rq` may end on its net's pours when no stub serves it (4.4, planes as
/// terminals; user 2026-11-12: "Routing over pours should be zero length, because the trace ends
/// there, given that the pour is connected to the rest of the net"). The region is the fill
/// KiCad filled before the run (`model.pours[..].fills`) of every pour of the pad's net, on the
/// signal layers, only where it is connected to the rest of the net (`cost.live`, the main
/// component; a cut-off island would leave the pad floating). Each candidate keeps a margin: the
/// track end's disc of radius w/2 + the zone's minimum width + the net clearance lies inside one
/// fill piece. Candidates: the boundary of every piece sampled every [`FAR_SAMPLE_NM`] (and the
/// boundary point nearest the pad on each side), each stepped inward to the nearest point where
/// the disc fits along the pad-to-boundary direction, straight across the edge (a side edge that
/// direction runs along) or, at a vertex, along the corner's bisector; priced by distance plus the `via` price where the pad has no
/// copper on that layer. Returned cheapest first, at most [`FAR_CANDIDATES`], at least
/// [`FAR_SPACING_NM`] apart (the ones the spacing sets aside kept as [`FarTerm::alts`] of the
/// nearest, for the caller's second round): the caller lets the path search pick among them, so a point behind
/// an obstacle loses to one the trace reaches directly (no detour to the nearest point). Inside
/// the region the trace has no length: it ends at the region's edge. Empty: no such point (the
/// caller joins the pad by a signal connection as before).
/// O(B log B) in the boundary samples B, plus O(piece vertices) per tried sample.
pub fn far_candidates(dr: &Drawer, rq: &Req, cost: &SiteCost) -> Vec<FarTerm> {
    let (model, b) = (dr.model, dr.b);
    let ob = &b.proj.obstacles[rq.obs];
    let c = ob.center;
    let via_price = cost.via();
    // Boundary samples (lower bound of the price, point, directions to step in, zone, fill).
    let mut samples: Vec<(f64, Vec2, [Vec2; 3], usize, usize)> = Vec::new();
    for (zi, pour) in model.pours.iter().enumerate().filter(|(_, z)| z.net == rq.net) {
        for (fi, f) in pour.fills.iter().enumerate().filter(|(_, f)| b.signal_layers.contains(&f.layer)) {
            let li = b.signal_layers.iter().position(|&l| l == f.layer).unwrap_or(0);
            let extra = if ob.layers.has(li) { 0.0 } else { via_price };
            for ring in std::iter::once(&f.outer).chain(f.holes.iter()) {
                let pts: Vec<Vec2> = ring.iter().map(|q| q.to_vec2()).collect();
                if pts.len() < 3 {
                    continue;
                }
                let unit = |v: Vec2| v * (1.0 / v.len().max(1.0));
                // Normal of edge i (one side; the other side is tried as its negative).
                let normal = |i: usize| {
                    let ab = pts[(i + 1) % pts.len()] - pts[i];
                    unit(Vec2 { x: -ab.y, y: ab.x })
                };
                for i in 0..pts.len() {
                    let (a, e) = (pts[i], pts[(i + 1) % pts.len()]);
                    let ab = e - a;
                    let l = ab.len();
                    let tn = ((c - a).dot(ab) / ab.len2().max(1.0)).clamp(0.0, 1.0);
                    let n = (l / FAR_SAMPLE_NM).floor() as usize;
                    let nrm = normal(i);
                    // At the vertex: also the bisector of the two edges' normals (into a corner).
                    let bis = unit(nrm + normal((i + pts.len() - 1) % pts.len()));
                    for (k, t) in std::iter::once((usize::MAX, tn)).chain((0..=n).map(|k| (k, k as f64 * FAR_SAMPLE_NM / l.max(1.0)))) {
                        let q = a + ab * t.min(1.0);
                        let d0 = (q - c).len();
                        // Into the fill: away from the pad past the boundary point (the pad lies outside
                        // the fill or in a hole of it), or across the side where the pad sits on it;
                        // then straight across the edge (a side edge the pad's direction runs along),
                        // and at a vertex along the corner's bisector (either sign: `in_piece` keeps
                        // the inward one).
                        let u = if d0 > 1.0 { (q - c) * (1.0 / d0) } else { nrm };
                        samples.push((cost.mm * d0 / 1e6 + extra, q, [u, nrm, if k == 0 { bis } else { Vec2::default() }], zi, fi));
                    }
                }
            }
        }
    }
    samples.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.x.total_cmp(&y.1.x)).then(x.1.y.total_cmp(&y.1.y)));
    let mut out: Vec<FarTerm> = Vec::new();
    for (lb, q, dirs, zi, fi) in samples {
        if out.len() >= FAR_CANDIDATES && out.iter().all(|f| f.price <= lb) {
            break;
        }
        let pour = &model.pours[zi];
        let f = &pour.fills[fi];
        let margin = 0.5 * rq.w + pour.min_thickness.max(0) as f64 + model.rules.clearance_of(rq.net) as f64;
        let extra = lb - cost.mm * (q - c).len() / 1e6;
        // The inward point nearest the sample over the directions (the first direction on a tie):
        // at a corner that is the bisector's, not the pad direction's further along the edge.
        let mut found: Option<(f64, Vec2)> = None;
        for u in dirs.into_iter().filter(|u| u.len2() > 0.25).flat_map(|u| [u, u * -1.0]) {
            let mut s = margin;
            while s <= 4.0 * margin + 0.5e6 && found.is_none_or(|(s0, _)| s < s0) {
                let p = q + u * s;
                if cost.fills.in_piece(zi, fi, p, margin) && cost.connected(zi, f.layer, p) {
                    found = Some((s, p));
                    break;
                }
                s += 0.25 * margin;
            }
        }
        let Some((_, at)) = found else { continue };
        let price = cost.mm * (at - c).len() / 1e6 + extra;
        let near = out.iter().enumerate().map(|(k, g)| (k, (g.at - at).len())).filter(|x| x.1 < FAR_SPACING_NM).min_by(|x, y| x.1.total_cmp(&y.1));
        // Set-aside ends only have to stay apart as terminals of one net (their squares of side
        // w must not overlap); the clearance between them does not matter.
        let alt_sep = rq.w;
        // The layers where some connected fill of the net covers the end with its margin.
        let layers: Vec<u32> = model
            .pours
            .iter()
            .enumerate()
            .filter(|(_, z)| z.net == rq.net)
            .flat_map(|(zj, z)| {
                let m = 0.5 * rq.w + z.min_thickness.max(0) as f64 + model.rules.clearance_of(rq.net) as f64;
                z.fills.iter().enumerate().filter(move |(gi, g)| b.signal_layers.contains(&g.layer) && cost.fills.in_piece(zj, *gi, at, m) && cost.connected(zj, g.layer, at)).map(|(_, g)| g.layer)
            })
            .collect::<std::collections::BTreeSet<u32>>()
            .into_iter()
            .collect();
        if layers.is_empty() {
            continue;
        }
        let t = FarTerm { conn: rq.conn, at, layers, size: rq.w, price, alts: Vec::new() };
        if let Some((k, d)) = near {
            let g = &mut out[k];
            if d >= alt_sep && g.alts.len() < FAR_ALTS && g.alts.iter().all(|a| (a.at - at).len() >= alt_sep) {
                g.alts.push(t);
            }
            continue;
        }
        out.push(t);
        out.sort_by(|x, y| x.price.total_cmp(&y.price));
        while out.len() > FAR_CANDIDATES {
            out.pop();
        }
    }
    out
}

/// Geometric median of `pts` (Weiszfeld's iteration, 50 steps from the centroid): the point
/// whose summed distance to them is least. O(50 · |pts|).
pub fn weber(pts: &[Vec2]) -> Vec2 {
    let n = pts.len().max(1) as f64;
    let mut x = pts.iter().fold(Vec2::default(), |a, &p| a + p) * (1.0 / n);
    for _ in 0..50 {
        let (mut num, mut den) = (Vec2::default(), 0.0);
        for &p in pts {
            let d = (p - x).len();
            if d < 1.0 {
                return p; // on a point: the median for 3+ points spread round it, or near enough
            }
            num = num + p * (1.0 / d);
            den += 1.0 / d;
        }
        x = num * (1.0 / den);
    }
    x
}

/// Re-site the own via of request `owner` once other pads' stubs share it (4.4): the via moves
/// to the legal site where the stubs of all its pads are shortest together (search outward from
/// their geometric median, [`weber`]) plus the `via_squeeze` price there; kept where it was when
/// no site is cheaper. Every stub stays within the reach of [`place`] (3 mm past its pad) and
/// passes the same checks as there. `outs` (per request, in the stage's order) and `v` are
/// updated; `vias` = every stub via's (centre, radius) for the keep-off checks (this one's own
/// entry is skipped); `site_ok` = the site gate ([`resite_ok`]: not into a BGA area none of its
/// pads stands in, under "outside_bga"). Returns whether the via moved.
#[allow(clippy::too_many_arguments)]
pub fn resite(dr: &mut Drawer, reqs: &[Req], outs: &mut [Option<Out>], v: &mut PlaneVia, cost: &SiteCost, vias: &[(Vec2, f64)], site_ok: &dyn Fn(Vec2) -> bool) -> bool {
    let Some(owner) = v.owner else { return false };
    if v.users.is_empty() {
        return false;
    }
    let (model, b) = (dr.model, dr.b);
    let members: Vec<usize> = std::iter::once(owner).chain(v.users.iter().copied()).collect();
    if members.iter().any(|&i| outs[i].is_none()) {
        return false;
    }
    let pour = &model.pours[reqs[owner].pour];
    let sz = v.size;
    let r = 0.5 * sz.d as f64;
    let ctr = |i: usize| b.proj.obstacles[reqs[i].obs].center;
    let rpad = |i: usize| {
        let ob = &b.proj.obstacles[reqs[i].obs];
        ob.poly.iter().map(|&p| (p - ob.center).len()).fold(0.0, f64::max)
    };
    let lid = |i: usize| b.signal_layers[b.smd_layer(reqs[i].obs).unwrap_or(0)];
    for &i in &members {
        for &h in &outs[i].as_ref().expect("member placed").handles {
            dr.uncommit(h);
        }
    }
    let others: Vec<(Vec2, f64)> = vias.iter().copied().filter(|&(q, _)| (q - v.at).len() > 1.0).collect();
    let octi = cost.octi;
    let own: Vec<Option<f64>> = members.iter().map(|&i| outs[i].as_ref().and_then(|o| o.own_nm)).collect();
    // the resite keeps the place's own-net pad keepout (a moved via landed in C1.1's pad, fanout_via_join)
    // (the sites lie within the members' spread of their Weber point; a pad's extent within 8 mm, as in [`place`])
    let pts: Vec<Vec2> = members.iter().map(|&i| ctr(i)).collect();
    let w = weber(&pts);
    let rmax = pts.iter().map(|&p| (p - w).len()).fold(0.0, f64::max);
    let near = own_pads_near(model, v.net, w, rmax + 2.0 * r + 8.0e6);
    let price_at = |dr: &Drawer, p: Vec2| -> f64 { members.iter().zip(&own).map(|(&i, &o)| cost.member_price(b, &reqs[i], p, r, o)).sum::<f64>() + cost.squeeze(dr.point_room(p, sz, v.net), sz.d as f64) };
    let legal = |dr: &Drawer, p: Vec2| -> bool {
        if !site_ok(p) {
            return false;
        }
        if members.iter().any(|&i| (ctr(i) - p).len() > rpad(i) + 3.0e6 || (!dr.opts.via_in_pad && point_in_poly(p, &b.proj.obstacles[reqs[i].obs].poly))) {
            return false;
        }
        if members.iter().any(|&i| !cost.via_ok_for(model, &cost.pours_of(model, &reqs[i]), &reqs[i], p, r)) || others.iter().any(|&(q, rq2)| (q - p).len() < r + rq2 + 1_000.0) {
            return false;
        }
        let crowd = via_item(v.net, p, ViaSize { d: sz.d + 2 * pour.min_thickness.max(0), drill: sz.drill }, None);
        if !off_own_pads(dr, &near, p, r) || !dr.check_ok(&crowd) || !dr.via_hole_ok(p, sz, v.net) || !dr.via_own_pad_ok(p, sz, v.net) {
            return false;
        }
        members.iter().all(|&i| {
            stub_legal(dr, octi, v.net, lid(i), reqs[i].w, ctr(i), p, reqs[i].pad, &others).is_some()
        })
    };
    let now = price_at(dr, v.at);
    let mut best: Option<(f64, Vec2)> = None;
    let step = 0.05e6;
    let mut d = 0.0;
    while d <= rmax {
        let n = if d == 0.0 { 1 } else { 32 };
        for k in 0..n {
            let a = k as f64 * std::f64::consts::PI / 16.0;
            let p = w + Vec2 { x: a.cos(), y: a.sin() } * d;
            let price = price_at(dr, p);
            if price >= now - 1e-6 || best.is_some_and(|(bp, _)| price >= bp) || !legal(dr, p) {
                continue;
            }
            best = Some((price, p));
        }
        d += step;
    }
    let at = best.map_or(v.at, |(_, p)| p);
    for &i in &members {
        let o = outs[i].as_mut().expect("member placed");
        let c = ctr(i);
        let mut stub = stub_legal(dr, octi, v.net, lid(i), reqs[i].w, c, at, reqs[i].pad, &others)
            // not moved (`legal` holds for a moved site): the stub placed before, on the grid
            .unwrap_or_else(|| o.items.iter().filter(|it| matches!(it, Item::Track(_))).cloned().collect());
        let mut handles: Vec<_> = stub.iter().map(|t| dr.commit(t)).collect();
        if i == owner {
            let vi = via_item(v.net, at, sz, None);
            handles.push(dr.commit(&vi));
            stub.push(vi);
            o.via = Some(at);
        }
        o.items = stub;
        o.handles = handles;
        o.end = at;
        o.stub_nm = stub_len(octi, at - c);
        (_, o.exit, o.course) = cost.fanout_price(b, &reqs[i], at, r);
        if (at - v.at).len() > 1.0 {
            // copper-trace: the resite, its price terms (length of every member's stub + squeeze) and the Weber point
            let mv = serde_json::json!({"resite": "shared via moved toward the Weber point of its members' pads (price = their stub lengths + squeeze; no other term)", "from": super::trace::pt(v.at), "to": super::trace::pt(at), "price_mm": [now, best.map_or(now, |x| x.0)], "weber": super::trace::pt(w), "members": members.len()});
            if let Some(x) = o.dec.as_object_mut().and_then(|m| m.entry("resites").or_insert_with(|| serde_json::Value::Array(Vec::new())).as_array_mut()) {
                x.push(mv);
            }
        }
    }
    let moved = (at - v.at).len() > 1.0;
    v.at = at;
    moved
}

/// Warnings for the pads and vias of plane connections that lie outside the pour's fill.
pub fn islands(model: &BoardModel, b: &Board, vias: &[(usize, Vec2)], reqs: &[Req]) -> Vec<String> {
    let mut out = Vec::new();
    for &(conn, at) in vias {
        let Some(rq) = reqs.iter().find(|r| r.conn == conn) else { continue };
        // Any pour of the net: with planes as terminals a stub may end in another pour of its net.
        let pours = || model.pours.iter().filter(|z| z.net == rq.net);
        let inside = pours().flat_map(|z| z.fills.iter()).any(|f| {
            let ring: Vec<Vec2> = f.outer.iter().map(|p| p.to_vec2()).collect();
            ring.len() >= 3 && point_in_poly(at, &ring)
        });
        if pours().any(|z| !z.fills.is_empty()) && !inside {
            let pad = &model.pads[rq.pad];
            out.push(format!(
                "plane island: via of pad {}.{} at ({:.3}, {:.3}) mm is outside the filled copper of its plane ({} zone)",
                pad.ref_,
                pad.number,
                at.x / 1e6,
                -at.y / 1e6,
                model.net_name(rq.net).unwrap_or("?")
            ));
        }
    }
    let _ = b;
    out
}

/// The copper of a placed stub as projection obstacles (D6a: the planner routes around the
/// stubs, which are placed on the static board before the topology): the via, and the stub
/// track trimmed to the stretch between the pad's polygon and the via's (so no obstacle
/// overlaps another). A via inside its pad (`[vias] via_in_pad`) has no track part.
/// No pour ring around the via (`Extra::Via::ring` 0): a hard ring of the zone's minimum width
/// (against the neck KiCad's connection width check flagged at a GND plane via on a 2-layer badge in
/// D5, 0.1038 mm) cost qmtech 16 connections in D6a; the pour needs room on
/// one side only, which wants a graded factor, not a ring.
pub fn extras(b: &Board, rq: &Req, o: &Out) -> Vec<Extra> {
    let ob = &b.proj.obstacles[rq.obs];
    let c = ob.center;
    // A track-only stub (no via) runs from the pad to its end inside the fill.
    // A stub onto a shared via (4.4) ends at that via, whose obstacle its owner already gave.
    let (p, r, mut out) = match o.via {
        Some(p) => (p, 0.5 * o.size.d as f64, vec![Extra::Via { net: rq.net, at: p, d: o.size.d as f64, ring: 0.0 }]),
        None if o.shared.is_some() => (o.end, 0.5 * o.size.d as f64, Vec::new()),
        None => (o.end, 0.0, Vec::new()),
    };
    // The points of the stub: pad centre, the elbow of a two-segment stub, its end.
    let mut pts = vec![c];
    if let [Item::Track(t1), Item::Track(_), ..] = o.items.as_slice() {
        if let TrackPrim::Seg { b, .. } = t1.prim {
            pts.push(Vec2 { x: f64::from(b.x), y: -f64::from(b.y) });
        }
    }
    pts.push(p);
    let inside = |q: Vec2| point_in_poly(q, &ob.poly);
    for (k, w) in pts.windows(2).enumerate() {
        let (a, bb) = (w[0], w[1]);
        let last = k + 2 == pts.len();
        let l = (bb - a).len();
        if l <= if last { r } else { 0.0 } {
            continue;
        }
        let u = (bb - a) * (1.0 / l);
        let nrm = Vec2 { x: -u.y, y: u.x } * (0.5 * rq.w);
        // The first point along the leg where its whole width has left the pad polygon (first leg only).
        let step = 0.01e6;
        let mut t = 0.0;
        let mut t1 = if last { l - r } else { l };
        while k == 0 && t < t1 && (inside(a + u * t) || inside(a + u * t + nrm) || inside(a + u * t - nrm)) {
            t += step;
        }
        // a stub joined to another pad ([`join_pad`]) ends where it starts to enter that pad
        if let (true, Some((_, qo))) = (last, o.joined) {
            let qp = &b.proj.obstacles[qo].poly;
            let inq = |q: Vec2| point_in_poly(q, qp);
            while t1 > t && (inq(a + u * t1) || inq(a + u * t1 + nrm) || inq(a + u * t1 - nrm)) {
                t1 -= step;
            }
        }
        if t1 - t > step {
            out.push(Extra::Track { net: rq.net, layer: o.layer, a: a + u * t, b: a + u * t1, width: rq.w });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// xorshift64* (test-only, deterministic).
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }
        fn int(&mut self, lo: i64, hi: i64) -> i64 {
            lo + (self.next() % (hi - lo + 1) as u64) as i64
        }
        fn f(&mut self) -> f64 {
            (self.next() >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// A ring for the fill-index fuzz: a star (any angle), a rectilinear comb (edges at exact
    /// integer distances), or a degenerate one (repeated points, collinear runs, a spike).
    fn ring(g: &mut Rng, c: (i64, i64), size: i64, n: usize) -> Vec<crate::model::Pt> {
        let pt = |x: i64, y: i64| crate::model::Pt { x, y };
        match g.int(0, 2) {
            0 => (0..n)
                .map(|i| {
                    let a = i as f64 / n as f64 * std::f64::consts::TAU;
                    let rr = size as f64 * (0.3 + 0.7 * g.f());
                    pt(c.0 + (a.cos() * rr).round() as i64, c.1 + (a.sin() * rr).round() as i64)
                })
                .collect(),
            1 => {
                // Comb: teeth along the bottom, back along the top.
                let teeth = (n / 4).max(1) as i64;
                let tw = (2 * size / teeth / 2).max(1);
                let mut v = Vec::new();
                for k in 0..teeth {
                    let x = c.0 - size + 2 * k * tw;
                    v.push(pt(x, c.1 - size));
                    v.push(pt(x + tw, c.1 - size));
                    v.push(pt(x + tw, c.1 - size / 3));
                    v.push(pt(x + 2 * tw, c.1 - size / 3));
                }
                v.push(pt(c.0 - size + 2 * teeth * tw, c.1 + size));
                v.push(pt(c.0 - size, c.1 + size));
                v
            }
            _ => {
                let mut v: Vec<crate::model::Pt> = (0..n.max(3))
                    .map(|i| {
                        let a = i as f64 / n.max(3) as f64 * std::f64::consts::TAU;
                        pt(c.0 + (a.cos() * size as f64).round() as i64, c.1 + (a.sin() * size as f64).round() as i64)
                    })
                    .collect();
                // repeated vertex, a zero-length edge, a spike out and back
                let k = g.int(0, v.len() as i64 - 1) as usize;
                v.insert(k, v[k]);
                let s = v[0];
                v.insert(1, pt(s.x + size / 2, s.y));
                v.insert(2, s);
                v
            }
        }
    }

    /// F7: the indexed ring tests ([`Ring::pip`], [`Ring::far`]) and [`FillIndex`] give exactly
    /// the brute-force answers ([`point_in_poly`], every edge's [`seg_dist`], [`in_piece`],
    /// [`in_fill_on`]) on random and adversarial rings and points: vertices, points on edges and
    /// on the ring's box, exactly `r` from an axis-parallel edge (and 1 nm either side), rings
    /// below and above [`RING_INDEX_MIN`] edges, holes of under 3 points, spikes and repeated
    /// points.
    #[test]
    fn fill_index_matches_the_brute_force_fill_tests() {
        let mut g = Rng(0x9e37_79b9_7f4a_7c15);
        let mut checked = [0usize; 4];
        for case in 0..160 {
            let size = g.int(200_000, 20_000_000);
            let n = [3usize, 4, 7, 20, 47, 48, 49, 64, 150, 400][case % 10];
            let outer = ring(&mut g, (0, 0), size, n);
            let holes: Vec<Vec<crate::model::Pt>> = (0..g.int(0, 12))
                .map(|_| {
                    let c = (g.int(-size, size), g.int(-size, size));
                    match g.int(0, 5) {
                        0 => vec![crate::model::Pt { x: c.0, y: c.1 }, crate::model::Pt { x: c.0 + 5, y: c.1 }],
                        _ => {
                            let hs = g.int(1_000, size / 3 + 1_000);
                            let hn = [4usize, 12, 60][g.int(0, 2) as usize];
                            ring(&mut g, c, hs, hn)
                        }
                    }
                })
                .collect();
            let f = crate::model::PourFill { layer: g.int(0, 3) as u32, outer, holes };
            let geo = FillGeo::new(&f);
            let rings: Vec<(&Ring, &Vec<crate::model::Pt>)> = std::iter::once((&geo.outer, &f.outer)).chain(geo.holes.iter().zip(&f.holes)).collect();
            // Query points: random in the box (grown), every vertex, edge points, box edges, and
            // points exactly `d` off an axis-parallel edge.
            let bb = geo.outer.bb;
            let mut qs: Vec<(Vec2, f64)> = Vec::new();
            let rr = |g: &mut Rng, cs: f64| match g.int(0, 3) {
                0 => 0.0,
                1 => g.int(0, 5_000) as f64,
                2 => (g.f() * 3.0 * cs).round(),
                _ => g.f() * 1.5e6,
            };
            for (ring, src) in &rings {
                let pts: Vec<Vec2> = src.iter().map(|q| q.to_vec2()).collect();
                let cs = ring.cs;
                for (i, &a) in pts.iter().enumerate() {
                    let b = pts[(i + 1) % pts.len()];
                    let r = rr(&mut g, cs);
                    qs.push((a, r));
                    qs.push(((a + b) * 0.5, r));
                    if a.x == b.x || a.y == b.y {
                        // just inside / outside the edge (a ring's box side among them)
                        let m = (a + b) * 0.5;
                        for d in [1.0, 500.0] {
                            let off = if a.x == b.x { Vec2 { x: d, y: 0.0 } } else { Vec2 { x: 0.0, y: d } };
                            qs.push((Vec2 { x: (m + off).x.round(), y: (m + off).y.round() }, rr(&mut g, cs)));
                            qs.push((Vec2 { x: (m - off).x.round(), y: (m - off).y.round() }, rr(&mut g, cs)));
                        }
                        let d = g.int(0, 2_000_000) as f64;
                        let m = (a + b) * 0.5;
                        let off = if a.x == b.x { Vec2 { x: d, y: 0.0 } } else { Vec2 { x: 0.0, y: d } };
                        for p in [m + off, m - off] {
                            for r in [d - 1.0, d, d + 1.0] {
                                qs.push((Vec2 { x: p.x.round(), y: p.y.round() }, r.max(0.0)));
                            }
                        }
                    }
                }
                let rb = ring.bb;
                for _ in 0..20 {
                    let t = g.f();
                    let r = rr(&mut g, cs);
                    for p in [
                        Vec2 { x: rb.min.x, y: rb.min.y + t * (rb.max.y - rb.min.y) },
                        Vec2 { x: rb.max.x, y: rb.min.y + t * (rb.max.y - rb.min.y) },
                        Vec2 { x: rb.min.x + t * (rb.max.x - rb.min.x), y: rb.max.y },
                        Vec2 { x: rb.min.x - 0.5, y: rb.min.y + t * (rb.max.y - rb.min.y) },
                        Vec2 { x: rb.min.x + t * (rb.max.x - rb.min.x), y: rb.min.y - 1.0 - r },
                    ] {
                        qs.push((p, r));
                    }
                }
            }
            for _ in 0..300 {
                let gr = bb.grow(2.0e6);
                let p = Vec2 { x: gr.min.x + g.f() * (gr.max.x - gr.min.x), y: gr.min.y + g.f() * (gr.max.y - gr.min.y) };
                let r = rr(&mut g, geo.outer.cs);
                qs.push((p, r));
            }
            for &(p, r) in &qs {
                for (ring, src) in &rings {
                    let pts: Vec<Vec2> = src.iter().map(|q| q.to_vec2()).collect();
                    if pts.len() >= 3 {
                        assert_eq!(ring.pip(p), point_in_poly(p, &pts), "case {case}: pip {p:?} in a ring of {}", pts.len());
                        checked[0] += 1;
                    }
                    let far = (0..pts.len()).all(|i| seg_dist(p, pts[i], pts[(i + 1) % pts.len()]) >= r);
                    assert_eq!(ring.far(p, r), far, "case {case}: far {p:?} r {r} of a ring of {}", pts.len());
                    checked[1] += 1;
                }
                let brute = in_piece(&f, p, r);
                assert_eq!(geo.in_piece(p, r), brute, "case {case}: in_piece {p:?} r {r}");
                checked[2] += 1;
                checked[3] += usize::from(brute);
            }
        }
        // the fuzz reached both answers often (not a vacuous pass)
        assert!(checked[3] > 2_000 && checked[3] + 2_000 < checked[2], "{checked:?}");
    }

    /// [`FillIndex::in_fill_on`] / [`FillIndex::in_piece`] address the model's pours and fills
    /// by index and filter by layer like [`in_fill_on`].
    #[test]
    fn fill_index_in_fill_on_matches_per_pour_and_layer() {
        let mut g = Rng(7);
        let mut model = BoardModel::default();
        for _ in 0..4 {
            let fills = (0..g.int(1, 4))
                .map(|_| {
                    let c = (g.int(-5_000_000, 5_000_000), g.int(-5_000_000, 5_000_000));
                    crate::model::PourFill { layer: g.int(0, 2) as u32, outer: ring(&mut g, c, 4_000_000, 60), holes: vec![ring(&mut g, c, 500_000, 12)] }
                })
                .collect();
            model.pours.push(crate::model::Pour { fills, ..Default::default() });
        }
        let idx = FillIndex::new(&model);
        let mut hits = 0;
        for _ in 0..4000 {
            let p = Vec2 { x: g.int(-10_000_000, 10_000_000) as f64, y: g.int(-10_000_000, 10_000_000) as f64 };
            let r = g.int(0, 400_000) as f64;
            for (zi, z) in model.pours.iter().enumerate() {
                for layer in [None, Some(0), Some(1), Some(2)] {
                    let want = in_fill_on(z, layer, p, r);
                    hits += usize::from(want);
                    assert_eq!(idx.in_fill_on(zi, layer, p, r), want, "pour {zi} layer {layer:?} {p:?} r {r}");
                }
                for fi in 0..z.fills.len() {
                    assert_eq!(idx.in_piece(zi, fi, p, r), in_piece(&z.fills[fi], p, r));
                }
            }
        }
        assert!(hits > 500, "{hits}");
    }

    /// pour-pads: the graded fan-out terms. A 2-pad part C1 (pads 1.0 x 1.45 mm, 1.9 mm apart) and
    /// a square pad R1.1: off C1.1's long side (along x) the side term is 0, off its short side
    /// (along y) `side_mm` mm x elongation, at 45 degrees between; a square pad or a pad of a part
    /// with more pads pays none. Exit: a via in an exit rectangle of another net pays the full
    /// `exit_cost` via prices, half way out about half, clear of it nothing; its own net's none.
    #[test]
    fn fanout_price_grades_the_side_and_the_exit_terms() {
        let pad = |r: &str, n: &str, x: f64, w: f64, h: f64| {
            format!(r#"{{"uuid":"{r}{n}","ref":"{r}","number":"{n}","net":1,"attr":"smd","center":[{},10000000],"layers":[0],"shapes":{{"0":{{"kind":"rect","w":{},"h":{}}}}}}}"#, (x * 1e6) as i64, (w * 1e6) as i64, (h * 1e6) as i64)
        };
        let s = format!(
            r#"{{"units":"nm","board":"t","layers":[{{"id":0,"name":"F.Cu","kind":"signal"}},{{"id":2,"name":"B.Cu","kind":"signal"}}],
            "nets":[{{"code":1,"name":"GND"}}],"pads":[{},{},{}],"outline":[],
            "rules":{{"default":{{"clearance":200000,"width":250000}},"min_connection":127000,"max_error":5000,"per_net":{{}}}}}}"#,
            pad("C1", "1", 9.05, 1.0, 1.45),
            pad("C1", "2", 10.95, 1.0, 1.45),
            pad("R1", "1", 20.0, 1.0, 1.0)
        );
        let m = BoardModel::from_json(&s).expect("model");
        let b = super::super::board::build(&m, &super::super::board::BuildOpts::default()).expect("board");
        let opts = crate::model::Options::default();
        let reg = Registry::of(&opts.factors);
        let mut cost = SiteCost { mm: 1.0, reg: &reg, live: None, fills: FillIndex::new(&m), exits: Vec::new(), exit_cost: 100.0, side_mm: 0.5, share_excess: 1.0, courses: Vec::new(), course_cost: 2.0, two_pad: [0usize, 1, 2].into_iter().collect(), small_via_mm: 2.0, octi: false };
        // stub-angles r7: the stub site's via_squeeze is the factor's linear price (weight 5):
        // free at a via diameter of slack, 5 x 0.5 at half, the full 5 when closed
        let d = 500_000.0;
        assert_eq!(cost.squeeze(d, d), 0.0);
        assert!((cost.squeeze(0.5 * d, d) - 2.5).abs() < 1e-9);
        assert!((cost.squeeze(0.0, d) - 5.0).abs() < 1e-9);
        let obs = |pi: usize| (0..b.proj.obstacles.len()).find(|&o| b.pad_of[o] == pi).expect("pad obstacle");
        let rq = |pi: usize| Req { conn: 0, pad: pi, obs: obs(pi), net: 1, w: 250_000.0, pour: 0, fanout: true };
        let c = b.proj.obstacles[obs(0)].center;
        let at = |cost: &SiteCost, pi: usize, dx: f64, dy: f64| cost.fanout_price(&b, &rq(pi), b.proj.obstacles[obs(pi)].center + Vec2 { x: dx * 1e6, y: dy * 1e6 }, 300_000.0);
        let (long, short, diag) = (at(&cost, 0, -1.2, 0.0).0, at(&cost, 0, 0.0, 1.2).0, at(&cost, 0, -0.85, 0.85).0);
        // elongation of a 1.0 x 1.45 rectangle's corners: (1.45^2 - 1) / (1.45^2 + 1)
        let e = (1.45f64.powi(2) - 1.0) / (1.45f64.powi(2) + 1.0);
        assert!(long.abs() < 1e-9, "long side {long}");
        assert!((short - 0.5 * e).abs() < 0.02, "short side {short} vs {}", 0.5 * e);
        assert!(diag > 0.2 * short && diag < 0.8 * short, "45 degrees {diag} between 0 and {short}");
        assert!(at(&cost, 2, 0.0, 1.2).0.abs() < 1e-9, "a square pad has no long side");
        let plain = cost.fanout_price(&b, &Req { fanout: false, ..rq(0) }, c + Vec2 { x: 0.0, y: 1.2e6 }, 300_000.0).0;
        assert!(plain.abs() < 1e-9, "a plane stub of no fan-out pad pays no side term ({plain})");
        cost.two_pad.clear();
        assert!(at(&cost, 0, 0.0, 1.2).0.abs() < 1e-9, "not a 2-pad part");
        // exit rectangle of net 2, 1 mm square, 3 mm left of C1.1
        let sq = |x0: f64| vec![c + Vec2 { x: x0 * 1e6, y: -0.5e6 }, c + Vec2 { x: (x0 + 1.0) * 1e6, y: -0.5e6 }, c + Vec2 { x: (x0 + 1.0) * 1e6, y: 0.5e6 }, c + Vec2 { x: x0 * 1e6, y: 0.5e6 }];
        cost.exits = vec![(2, sq(-3.5), 200_000.0)];
        let (inside, (half, d_half, _), clear) = (at(&cost, 0, -3.0, 0.0), at(&cost, 0, -2.5, 0.0), at(&cost, 0, -1.0, 0.0));
        assert!((inside.1 - 1.0).abs() < 1e-9 && (inside.0 - 100.0 * cost.via()).abs() < 1e-6, "inside {inside:?}");
        assert!(d_half > 0.3 && d_half < 0.7 && half > 0.0, "half way {d_half}");
        assert_eq!(clear, (0.0, 0.0, 0.0), "clear of the exit");
        cost.exits = vec![(1, sq(-3.5), 200_000.0)];
        assert_eq!(at(&cost, 0, -3.0, 0.0), (0.0, 0.0, 0.0), "its own net's exit");
        cost.exits.clear();
        // course: net 2's pin at c + (0, -2) mm heading straight up past C1.1 (half width +
        // clearance 0.325 mm). A via right on it 0.5 mm from that pin (t = 0.25) pays (1 - 0.25)
        // course prices; the same via off the course nothing; on the course but past the reach, nothing.
        let pin = c + Vec2 { x: -1.2e6, y: -2.0e6 };
        cost.courses = vec![(2, pin, pin + Vec2 { x: 0.0, y: COURSE_REACH }, 325_000.0)];
        let (pr, _, on) = at(&cost, 0, -1.2, -1.5);
        assert!((on - 0.75).abs() < 1e-6 && (pr - 2.0 * 0.75 * cost.via()).abs() < 1e-6, "on the course {pr} {on}");
        assert_eq!(at(&cost, 0, 1.2, 0.0).2, 0.0, "off the course");
        cost.course_cost = 0.0;
        assert_eq!(at(&cost, 0, -1.2, -1.5).2, 0.0, "the term off (vfy F2): no depth, so no warning or counter");
        cost.course_cost = 2.0;
        cost.courses = vec![(2, pin, pin + Vec2 { x: 0.0, y: 0.4e6 }, 325_000.0)];
        assert_eq!(at(&cost, 0, -1.2, 0.0).2, 0.0, "past the course's end");
        cost.courses = vec![(1, pin, pin + Vec2 { x: 0.0, y: COURSE_REACH }, 325_000.0)];
        assert_eq!(at(&cost, 0, -1.2, -1.5).2, 0.0, "its own net's course");
        cost.courses.clear();
        // share excess: 1 via price per mm beyond the own site's stub, graded; none for a plain
        // plane request or without an own site.
        let v = cost.via();
        assert!(v > 0.0);
        assert_eq!(cost.share_excess(&rq(0), 0.6e6, Some(0.8e6)), 0.0, "shorter than its own site");
        assert!((cost.share_excess(&rq(0), 2.8e6, Some(0.8e6)) - 2.0 * v).abs() < 1e-9, "2 mm beyond: 2 vias");
        assert!((cost.share_excess(&rq(0), 1.3e6, Some(0.8e6)) - 0.5 * v).abs() < 1e-9, "0.5 mm beyond: half a via");
        assert_eq!(cost.share_excess(&rq(0), 2.8e6, None), 0.0, "no own site");
        assert_eq!(cost.share_excess(&Req { fanout: false, ..rq(0) }, 2.8e6, Some(0.8e6)), 0.0, "not a fan-out pad");
        // the resite's member price carries the share excess (mutant K4)
        let p2 = c + Vec2 { x: -2.0e6, y: 0.0 };
        let d = cost.member_price(&b, &rq(0), p2, 300_000.0, Some(0.5e6)) - cost.member_price(&b, &rq(0), p2, 300_000.0, None);
        assert!((d - 1.5 * v).abs() < 1e-6, "member price excess {d} vs {}", 1.5 * v);
    }

    #[test]
    fn weber_point_of_three_points_at_120_degrees_is_their_centre() {
        let c = Vec2 { x: 12e6, y: 12e6 };
        let pts: Vec<Vec2> = [-90.0f64, 30.0, 150.0].iter().map(|d| c + Vec2 { x: d.to_radians().cos(), y: d.to_radians().sin() } * 1.5e6).collect();
        assert!((weber(&pts) - c).len() < 1_000.0);
        // Two points: anywhere between them; Weiszfeld from the centroid stays at the midpoint.
        let m = weber(&[Vec2 { x: 0.0, y: 0.0 }, Vec2 { x: 2e6, y: 0.0 }]);
        assert!((m - Vec2 { x: 1e6, y: 0.0 }).len() < 1_000.0);
    }

    #[test]
    fn load_price_is_zero_within_pi_drill_and_grows_past_it() {
        let v = PlaneVia { at: Vec2::default(), size: ViaSize { d: 600_000, drill: 300_000 }, net: 1, load: 500_000.0, owner: Some(0), users: vec![], dead: false, ball: false, pts: vec![] };
        // pi * 0.3 mm = 0.942 mm >= 0.5 + 0.25 mm.
        assert_eq!(load_price(&v, 250_000.0, 25.0), 0.0);
        let full = PlaneVia { load: 942_477.8, ..v.clone() };
        let p1 = load_price(&full, 250_000.0, 25.0);
        let p2 = load_price(&full, 500_000.0, 25.0);
        assert!(p1 > 0.0 && p2 > p1, "{p1} {p2}");
        // 100 % excess costs one via.
        assert!((load_price(&PlaneVia { load: 0.0, ..v }, 2.0 * 942_477.8, 25.0) - 25.0).abs() < 1e-3);
    }
}
