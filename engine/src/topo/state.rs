//! Topology state (plan "Rough multilayer router: one-shot spec"): one projection CDT over the
//! obstacles of all layers, the passes of every wire through its edges (ordered per edge) and
//! the crossings, which are derived from interleaving inside a triangle, never stored.
//!
//! Points inside triangles (branch points, vias, free ends): such a point is made a vertex of the
//! projection (`Projection` built with nodes, `VertKind::Node`), which splits its triangle into a
//! fan. What is left is plain boundary chords, so the crossing derivation needs no extra rule. A
//! wire that ends at the node has a corner terminal (like a pad centre); a wire that runs through
//! it turns at the corner inside one traversal ([`Wire::turns`]: the chords of that traversal are
//! entry -> corner -> exit) or walks around the fan by zero-length passes at the vertex; every
//! other wire passes the node on one side by crossing the fan edges, which is exactly how it is
//! ordered against the point. For S2: P2 and P3 do not create points (vias are intervals between
//! events, `ViaSlot`); a via is pinned to a vertex only when P4/P6 need it.
//!
//! Coordinates are nm (math frame, Y up). Storage is `Vec` with index ids and nothing iterates a
//! `HashMap`, so every result is deterministic.
//!
//! Complexity: building the projection is O(V log V) for the CDT plus O(T · obstacles) for the
//! region labels (bbox prefilter); `crossings(w)` is O(Σ traversals in w's triangles); `insert` and
//! `remove` are O(passes · edge load).

use super::demand::{need_in, Bound, Item};
use crate::cdt::{Cdt, CdtFailure, CdtReport};
use crate::geom::Vec2;
use std::collections::BTreeMap;

pub type VertId = usize;
pub type EdgeId = usize;
pub type TriId = usize;
pub type WireId = usize;
pub type PassId = usize;
pub type ObsId = usize;
/// `Wire::pa` / `pb` of a node terminal (not a pad).
pub const NO_OBS: ObsId = usize::MAX;

/// Bottleneck passes of one wire at most this many full-width passes apart form one necked
/// passage (M-C, [`State::refit_wire`]).
const NECK_JOIN: usize = 2;

/// neck-regrow: the long axis of an elongated pad outline `poly` about `c` (second moments of
/// its vertices; elongated = long side over 1.2 x the short side, the drawing's `pad_exit` test
/// in [`super::octi`]) as the unit vector pointing along `toward`, with the outline's extent from
/// `c` along it. `None` for a round or square pad. O(outline).
pub(super) fn pad_axis(poly: &[Vec2], c: Vec2, toward: Vec2) -> Option<(Vec2, f64)> {
    if poly.len() < 3 {
        return None;
    }
    let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
    for &p in poly {
        let d = p - c;
        sxx += d.x * d.x;
        syy += d.y * d.y;
        sxy += d.x * d.y;
    }
    let th = 0.5 * (2.0 * sxy).atan2(sxx - syy);
    let u = Vec2 { x: th.cos(), y: th.sin() };
    let ext = |v: Vec2| poly.iter().map(|&p| (p - c).dot(v)).fold(f64::MIN, f64::max);
    let (lu, lv) = (ext(u) + ext(-u), ext(u.perp()) + ext(-u.perp()));
    if lu < 1.2 * lv {
        return None;
    }
    let u = if toward.dot(u) >= 0.0 { u } else { -u };
    Some((u, ext(u)))
}

/// One bit per copper (signal) layer index.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayerMask(pub u64);

impl LayerMask {
    pub fn all(n: usize) -> Self {
        LayerMask(if n >= 64 { u64::MAX } else { (1u64 << n) - 1 })
    }
    pub fn has(self, l: usize) -> bool {
        (self.0 >> l) & 1 == 1
    }
    pub fn count(self) -> u32 {
        self.0.count_ones()
    }
    /// The layer when exactly one is set.
    pub fn single(self) -> Option<usize> {
        (self.count() == 1).then(|| self.0.trailing_zeros() as usize)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObsKind {
    Pad,
    Drill,
}

#[derive(Clone, Debug)]
pub struct Obstacle {
    pub kind: ObsKind,
    /// Closed outline, counter-clockwise.
    pub poly: Vec<Vec2>,
    pub center: Vec2,
    /// Copper layers it occupies.
    pub layers: LayerMask,
    /// A drilled obstacle is a wall on every layer for other nets.
    pub drilled: bool,
    /// `None`: no net, an obstacle for every wire.
    pub net: Option<i32>,
    /// Clearance the copper itself demands from any other net's track (nm): `max(pad net
    /// clearance, pad local clearance, board minimum, NPTH hole clearance)`.
    pub clear: f64,
    /// A bare hole without copper (NPTH inside its drill): only `clear` applies, not the net's.
    pub bare: bool,
    /// How far the true copper may lie outside `poly` (nm): the sagitta of the polygon of its
    /// rounded parts (`r (1 - cos(pi / steps))`), 0 for a straight-sided shape or a keepout.
    pub sag: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VertKind {
    /// Steiner or split vertex: not an obstacle.
    Free,
    /// Vertex of an obstacle outline.
    Outline(ObsId),
    /// Centre of a pad: a wire terminal.
    Centre(ObsId),
    /// Board edge.
    Edge,
    /// A point inserted for the State (branch point, via, free end), not an obstacle.
    Node,
}

/// via-site-truth r11: a KiCad custom clearance region as the via room reads it (every entry of
/// `Rules::clearance_regions`, layer-bound ones included): its polygon (nm), clearance (nm),
/// `enclosed` (only copper wholly inside matches), copper layers, and the obstacles that match it
/// (ascending; [`Projection::set_via_regions`]).
#[derive(Clone, Debug)]
pub struct ViaRegion {
    pub poly: Vec<Vec2>,
    pub clear: f64,
    pub enclosed: bool,
    pub layers: LayerMask,
    pub obs: Vec<ObsId>,
}

impl ViaRegion {
    /// Whether a via disc of reach `rv` at `q` matches: touches the polygon (or, `enclosed`, lies
    /// wholly inside). O(corners).
    fn has_via(&self, q: Vec2, rv: f64) -> bool {
        let n = self.poly.len();
        let edge = (0..n).map(|i| super::draw::seg_dist(q, self.poly[i], self.poly[(i + 1) % n])).fold(f64::INFINITY, f64::min);
        let inside = point_in_poly(q, &self.poly);
        if self.enclosed {
            inside && edge >= rv
        } else {
            inside || edge <= rv
        }
    }
}

/// The projection: one CDT over all obstacles of all layers, with per-triangle regions and
/// per-edge room.
#[derive(Clone, Debug)]
pub struct Projection {
    pub n_layers: usize,
    pub obstacles: Vec<Obstacle>,
    pub pos: Vec<Vec2>,
    pub vkind: Vec<VertKind>,
    /// Vertex ids ordered by x (for [`Projection::vertex_at`]).
    pub by_x: Vec<VertId>,
    /// Canonical `[p, q]` with `p < q`.
    pub edges: Vec<[VertId; 2]>,
    /// Triangles on either side of each edge (one for a hull edge).
    pub edge_tris: Vec<[Option<TriId>; 2]>,
    /// Counter-clockwise vertices.
    pub tris: Vec<[VertId; 3]>,
    /// `tri_edges[t][i]` is the side `(v_i, v_{i+1})`.
    pub tri_edges: Vec<[EdgeId; 3]>,
    pub tri_out: Vec<bool>,
    /// Obstacles containing the triangle.
    pub tri_obs: Vec<Vec<ObsId>>,
    pub vert_tris: Vec<Vec<TriId>>,
    /// Free length of each edge per layer (nm); `INFINITY` where the edge is not a cut between
    /// two obstacles present on that layer.
    pub room: Vec<Vec<f64>>,
    /// Copper-to-board-edge clearance (nm); set by the builder.
    pub edge_clear: f64,
    /// The copper-to-edge rule (nm) when the project sets that check to `ignore`: the cuts at the
    /// outline then bound with `edge_clear` (0) and a pass that fits only without the rule pays
    /// the `ignored_rule` factor; 0 when the rule is hard.
    pub edge_clear_ignored: f64,
    /// Custom courtyard clearance rules `(polygon, clearance nm)`, in file order (the last match
    /// wins); set by the builder.
    pub regions: Vec<(Vec<Vec2>, f64)>,
    /// [`Projection::regime`] of every edge, filled by [`Projection::set_regions`].
    pub edge_regime: Vec<Option<f64>>,
    /// Whether the edge is a constraint of the triangulation (obstacle outlines, the board edge
    /// and the LCT cuts).
    pub edge_constraint: Vec<bool>,
    /// Keepouts that forbid vias (D6a), on any copper layer: a through via spans every layer,
    /// so none may touch one. Polygons (nm); set by `board::build`.
    pub no_via: Vec<Vec<Vec2>>,
    /// graded-nosite-pick: per obstacle, whether it is a rule area (a no-tracks keepout), no copper:
    /// a via may overlap it unless it is in [`Projection::no_via`] too. Set by `board::build`;
    /// empty = none.
    pub rule_area: Vec<bool>,
    /// Nets whose via is a coupled pair's two-via disc ([`crate::model::NetRule::pair_disc`]): every
    /// obstacle, its own net's too, is foreign to that disc ([`Projection::via_foreign`]). Set by
    /// `board::build`.
    pub pair_nets: std::collections::BTreeSet<i32>,
    /// via-site-truth r10 (user 2026-11-30, KiCad `hole_to_hole`): every drill of the static
    /// board, `(centre, radius)` nm, any net (pad holes plated or not, the existing vias): a via's
    /// drill keeps the hole-to-hole distance to each, its own net's included
    /// ([`super::cutflow::hole_free`]). Set by `board::build`.
    pub holes: Vec<(Vec2, f64)>,
    /// via-site-truth r11: the board outline segments (nm, `board::outline_segments`): the via
    /// room keeps `edge_clear` from it ([`Projection::edge_dist`]). Set by `board::build`.
    pub outline: Vec<(Vec2, Vec2)>,
    /// via-site-truth r11: every custom clearance region, layer-bound ones too, for the via room
    /// ([`Projection::via_clear`]; `regions` keeps the layer-free ones the cuts read). Set by
    /// `board::build` ([`Projection::set_via_regions`]).
    pub via_regions: Vec<ViaRegion>,
    /// How the triangulation was built ([`Cdt::build_reported`]): the path, and the input
    /// constraints left out (the board builder names them).
    pub cdt: CdtReport,
}

pub fn point_in_poly(p: Vec2, poly: &[Vec2]) -> bool {
    let n = poly.len();
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
    }
    inside
}

/// Even-odd test against an unordered set of segments (the board outline).
pub fn point_in_segments(p: Vec2, segs: &[(Vec2, Vec2)]) -> bool {
    let mut inside = false;
    for &(a, b) in segs {
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
    }
    inside
}

impl Projection {
    /// Whether obstacle `o` limits a via of `net`: another net's copper, or any copper when the via
    /// is a pair's two-via disc (the partner's pads carry the lead's net in the plan; the disc holds
    /// both vias, so neither half's copper is its own). O(log N).
    pub fn via_foreign(&self, o: &Obstacle, net: i32) -> bool {
        o.net != Some(net) || self.pair_nets.contains(&net)
    }

    /// `points` with their kinds (coincident points share a vertex; the first non-free kind
    /// wins), `constraints` as index pairs into `points`, `inside` = inside the board.
    pub fn build(
        n_layers: usize,
        obstacles: Vec<Obstacle>,
        points: &[(Vec2, VertKind)],
        constraints: &[(usize, usize)],
        inside: impl Fn(Vec2) -> bool,
    ) -> Result<Projection, String> {
        Self::build_reported(n_layers, obstacles, points, constraints, inside).map_err(|e| e.0)
    }

    /// [`Projection::build`]; a failed triangulation also returns its [`CdtReport`] (the
    /// constraint spade failed on), so the caller can name the copper involved.
    pub fn build_reported(
        n_layers: usize,
        obstacles: Vec<Obstacle>,
        points: &[(Vec2, VertKind)],
        constraints: &[(usize, usize)],
        inside: impl Fn(Vec2) -> bool,
    ) -> Result<Projection, CdtFailure> {
        let pts: Vec<Vec2> = points.iter().map(|p| p.0).collect();
        let (cdt, cdt_report) = Cdt::build_reported(&pts, constraints)?;
        let nv = cdt.num_vertices();
        let mut vkind = vec![VertKind::Free; nv];
        for (i, &(_, k)) in points.iter().enumerate() {
            let c = cdt.vertex_index(i);
            if vkind[c] == VertKind::Free {
                vkind[c] = k;
            }
        }
        let pos: Vec<Vec2> = (0..nv).map(|v| cdt.vertex_pos(v)).collect();
        let mut by_x: Vec<VertId> = (0..nv).collect();
        by_x.sort_by(|&a, &b| pos[a].x.total_cmp(&pos[b].x).then(a.cmp(&b)));
        let topo = cdt.topology();
        let edges: Vec<[VertId; 2]> = topo.edges.iter().map(|&(a, b, _)| [a, b]).collect();
        let edge_constraint: Vec<bool> = topo.edges.iter().map(|&(_, _, c)| c).collect();
        let edge_id = |a: usize, b: usize| -> EdgeId {
            let k = [a.min(b), a.max(b)];
            edges.binary_search(&k).expect("triangle side is an edge")
        };
        let tris: Vec<[VertId; 3]> = topo.faces.clone();
        let mut edge_tris = vec![[None, None]; edges.len()];
        let mut tri_edges = Vec::with_capacity(tris.len());
        let mut vert_tris = vec![Vec::new(); nv];
        for (t, f) in tris.iter().enumerate() {
            let mut te = [0; 3];
            for i in 0..3 {
                let (a, b) = (f[i], f[(i + 1) % 3]);
                let e = edge_id(a, b);
                te[i] = e;
                // Slot 0: the triangle left of p->q (CCW side a->b with a == p).
                let slot = if a < b { 0 } else { 1 };
                edge_tris[e][slot] = Some(t);
                vert_tris[f[i]].push(t);
            }
            tri_edges.push(te);
        }
        // Regions: board inside test and containing obstacles at the centroid.
        let bbox: Vec<(Vec2, Vec2)> = obstacles
            .iter()
            .map(|o| {
                let mut lo = Vec2 { x: f64::INFINITY, y: f64::INFINITY };
                let mut hi = Vec2 { x: f64::NEG_INFINITY, y: f64::NEG_INFINITY };
                for p in &o.poly {
                    lo = Vec2 { x: lo.x.min(p.x), y: lo.y.min(p.y) };
                    hi = Vec2 { x: hi.x.max(p.x), y: hi.y.max(p.y) };
                }
                (lo, hi)
            })
            .collect();
        let mut tri_out = Vec::with_capacity(tris.len());
        let mut tri_obs = Vec::with_capacity(tris.len());
        for f in &tris {
            let c = (pos[f[0]] + pos[f[1]] + pos[f[2]]) * (1.0 / 3.0);
            tri_out.push(!inside(c));
            let ino: Vec<ObsId> = (0..obstacles.len())
                .filter(|&o| {
                    let (lo, hi) = bbox[o];
                    c.x >= lo.x && c.x <= hi.x && c.y >= lo.y && c.y <= hi.y
                        && point_in_poly(c, &obstacles[o].poly)
                })
                .collect();
            tri_obs.push(ino);
        }
        let blocks = |v: VertId, l: usize| match vkind[v] {
            VertKind::Outline(o) => obstacles[o].drilled || obstacles[o].layers.has(l),
            VertKind::Edge => true,
            _ => false,
        };
        let room = edges
            .iter()
            .map(|&[p, q]| {
                let same = matches!((vkind[p], vkind[q]),
                    (VertKind::Outline(a), VertKind::Outline(b)) if a == b);
                let len = (pos[q] - pos[p]).len();
                (0..n_layers)
                    .map(|l| {
                        if !same && blocks(p, l) && blocks(q, l) {
                            len
                        } else {
                            f64::INFINITY
                        }
                    })
                    .collect()
            })
            .collect();
        Ok(Projection {
            n_layers,
            obstacles,
            pos,
            vkind,
            by_x,
            edges,
            edge_tris,
            tris,
            tri_edges,
            tri_out,
            tri_obs,
            vert_tris,
            room,
            edge_clear: 0.0,
            edge_clear_ignored: 0.0,
            regions: Vec::new(),
            edge_regime: Vec::new(),
            edge_constraint,
            no_via: Vec::new(),
            rule_area: Vec::new(),
            pair_nets: std::collections::BTreeSet::new(),
            holes: Vec::new(),
            outline: Vec::new(),
            via_regions: Vec::new(),
            cdt: cdt_report,
        })
    }

    /// Layers a wire of `net` may use inside triangle `t`; `None` = wall (outside the board,
    /// inside another net's drilled obstacle, or no layer left).
    pub fn allowed(&self, t: TriId, net: i32) -> Option<LayerMask> {
        if self.tri_out[t] {
            return None;
        }
        let mut m = LayerMask::all(self.n_layers);
        for &o in &self.tri_obs[t] {
            let ob = &self.obstacles[o];
            if ob.net == Some(net) {
                continue;
            }
            if ob.drilled {
                return None;
            }
            m.0 &= !ob.layers.0;
        }
        (m.0 != 0).then_some(m)
    }

    /// The vertex within `tol` (nm) of `p`, if any. O(log V + hits).
    pub fn vertex_at(&self, p: Vec2, tol: f64) -> Option<VertId> {
        let i = self.by_x.partition_point(|&v| self.pos[v].x < p.x - tol);
        self.by_x[i..]
            .iter()
            .take_while(|&&v| self.pos[v].x <= p.x + tol)
            .copied()
            .find(|&v| (self.pos[v] - p).len() <= tol)
    }

    /// The other triangle across edge `e` from `t`.
    pub fn across(&self, e: EdgeId, t: TriId) -> Option<TriId> {
        match self.edge_tris[e] {
            [Some(a), b] if a == t => b,
            [a, Some(b)] if b == t => a,
            _ => None,
        }
    }

    /// Index of side `e` in triangle `t`.
    pub fn side(&self, t: TriId, e: EdgeId) -> usize {
        self.tri_edges[t].iter().position(|&x| x == e).expect("edge of triangle")
    }

    /// Boundary coordinate in `[0, 3)` of fraction `f` (from the canonical `p` to `q`) along
    /// side `e` of `t`; corner `v_i` is `i`.
    pub fn bpos(&self, t: TriId, e: EdgeId, f: f64) -> f64 {
        let i = self.side(t, e);
        let fwd = self.tris[t][i] == self.edges[e][0];
        i as f64 + if fwd { f } else { 1.0 - f }
    }

    pub fn corner_pos(&self, t: TriId, v: VertId) -> f64 {
        self.tris[t].iter().position(|&x| x == v).expect("corner of triangle") as f64
    }

    /// Room of edge `e` on layer `l` for a wire of `net`: an edge between two obstacles of the
    /// wire's own net is no cut for it (it lies on copper all the way). With one end of its own
    /// net the edge is a cut (M-C pad exits): the wire's centre may sit on that end, so it needs
    /// half its width plus the far end's clearance ([`super::demand::need`]); before M-C such an
    /// edge was no cut either, and P2 planned exits between fine-pitch neighbours.
    pub fn room_for(&self, e: EdgeId, l: usize, net: i32) -> f64 {
        let own = |v: VertId| matches!(self.vkind[v], VertKind::Outline(o) if self.obstacles[o].net == Some(net));
        let [p, q] = self.edges[e];
        if own(p) && own(q) {
            f64::INFINITY
        } else {
            self.room[e][l]
        }
    }

    /// What bounds a cut at vertex `v`, for the demand model.
    pub fn bound(&self, v: VertId) -> Bound {
        match self.vkind[v] {
            VertKind::Outline(o) if self.obstacles[o].bare => Bound::Hole { clear: self.obstacles[o].clear },
            VertKind::Outline(o) => Bound::Pad { net: self.obstacles[o].net, clear: self.obstacles[o].clear },
            VertKind::Edge => Bound::Edge { clear: self.edge_clear },
            _ => Bound::Open,
        }
    }

    /// The custom clearance that replaces the net classes' at point `p`, if a courtyard rule
    /// covers it.
    pub fn regime_at(&self, p: Vec2) -> Option<f64> {
        self.regions.iter().rev().find(|(poly, _)| point_in_poly(p, poly)).map(|r| r.1)
    }

    /// via-site-truth r11: distance (nm) from `q` to the board outline; infinity without one.
    /// The plan's via room keeps `edge_clear` from it, as the relocation (`viaopt::gap_at`) and
    /// the drawing's checker do. O(outline).
    pub fn edge_dist(&self, q: Vec2) -> f64 {
        self.outline.iter().map(|&(a, b)| super::draw::seg_dist(q, a, b)).fold(f64::INFINITY, f64::min)
    }

    /// via-site-truth r11 (KiCad custom rules, `toporlib.custom_rules`; the checker's `regime`):
    /// the clearance (nm) a via of reach `rv` at `q` keeps from obstacle `o` where the net's is
    /// `s`. Per layer of `o`, the last region on that layer that the via disc or `o` matches
    /// replaces both clearances (KiCad: the matching custom rule wins, also when it is smaller);
    /// without one `max(s, o's own)`. A through via spans every layer, so the largest over `o`'s
    /// layers binds. A bare hole keeps its hole clearance. The one measure of the plan's via room
    /// (`pack::site_room_of`, `cutflow::point_free`) and the relocation (`viaopt::gap_at`,
    /// `static_gap`, `deficit_cost_k`). O(1) without regions, else O(regions x corners).
    pub fn via_clear(&self, q: Vec2, rv: f64, o: ObsId, s: f64) -> f64 {
        let ob = &self.obstacles[o];
        let base = if ob.bare { ob.clear } else { s.max(ob.clear) };
        if ob.bare || self.via_regions.is_empty() {
            return base;
        }
        let hit: Vec<&ViaRegion> = self.via_regions.iter().filter(|r| r.obs.binary_search(&o).is_ok() || r.has_via(q, rv)).collect();
        if hit.is_empty() {
            return base;
        }
        (0..self.n_layers).filter(|&l| ob.layers.has(l)).map(|l| hit.iter().rev().find(|r| r.layers.has(l)).map_or(base, |r| r.clear)).fold(None, |m: Option<f64>, c| Some(m.map_or(c, |m| m.max(c)))).unwrap_or(base)
    }

    /// via-site-truth r11: set [`Projection::via_regions`] from `(polygon, clearance, enclosed,
    /// layers)`, with the obstacles each one matches (their outline touches the polygon, or
    /// `enclosed`: every corner inside and no corner of the polygon inside the obstacle).
    /// O(regions x obstacles x corners^2).
    pub fn set_via_regions(&mut self, regions: Vec<(Vec<Vec2>, f64, bool, LayerMask)>) {
        let obs = &self.obstacles;
        self.via_regions = regions
            .into_iter()
            .filter(|r| r.0.len() >= 3)
            .map(|(poly, clear, enclosed, layers)| {
                let m = |o: &Obstacle| if enclosed { o.poly.iter().all(|&p| point_in_poly(p, &poly)) && !poly.iter().any(|&p| point_in_poly(p, &o.poly)) } else { super::board::poly_poly_dist(&o.poly, &poly) <= 0.0 };
                let hits = (0..obs.len()).filter(|&o| m(&obs[o])).collect();
                ViaRegion { poly, clear, enclosed, layers, obs: hits }
            })
            .collect();
    }

    /// Set the courtyard clearance rules and precompute the regime of every edge. O(edges ·
    /// regions).
    pub fn set_regions(&mut self, regions: Vec<(Vec<Vec2>, f64)>) {
        self.regions = regions;
        self.edge_regime = if self.regions.is_empty() {
            Vec::new()
        } else {
            self.edges
                .iter()
                .map(|&[p, q]| self.regime_at((self.pos[p] + self.pos[q]) * 0.5))
                .collect()
        };
    }

    /// The regime of edge `e` (at its midpoint).
    pub fn regime(&self, e: EdgeId) -> Option<f64> {
        self.edge_regime.get(e).copied().flatten()
    }

    /// Room of edge `e` on layer `l` (nm; `INFINITY` where the edge is no cut on that layer).
    pub fn room_of(&self, e: EdgeId, l: usize) -> f64 {
        self.room[e][l]
    }

    /// The obstacles' edges between obstacles `o1` and `o2` (CDT edges whose ends lie on the two),
    /// ascending. O(edges).
    pub fn edges_between(&self, o1: ObsId, o2: ObsId) -> Vec<EdgeId> {
        let of = |v: VertId| match self.vkind[v] {
            VertKind::Outline(o) | VertKind::Centre(o) => Some(o),
            _ => None,
        };
        (0..self.edges.len())
            .filter(|&e| {
                let [p, q] = self.edges[e];
                matches!((of(p), of(q)), (Some(a), Some(b)) if (a, b) == (o1, o2) || (a, b) == (o2, o1))
            })
            .collect()
    }

    /// Space `items` (ordered from end `p` to end `q`) need across edge `e` on one layer.
    pub fn edge_demand(&self, e: EdgeId, items: &[Item]) -> f64 {
        let [p, q] = self.edges[e];
        need_in(self.regime(e), items, self.bound(p), self.bound(q))
    }

    /// Whether `it` alone fits through edge `e` on layer `l`.
    pub fn fits_alone(&self, e: EdgeId, l: usize, it: Item) -> bool {
        self.edge_demand(e, &[it]) <= self.room_for(e, l, it.net)
    }

    /// Distance from `p` to the nearest obstacle not of `net` (0 inside one). O(obstacles).
    pub fn free_radius(&self, p: Vec2, net: i32) -> f64 {
        let mut d = f64::INFINITY;
        for ob in self.obstacles.iter().filter(|o| o.net != Some(net)) {
            if point_in_poly(p, &ob.poly) {
                return 0.0;
            }
            let n = ob.poly.len();
            for i in 0..n {
                let (a, b) = (ob.poly[i], ob.poly[(i + 1) % n]);
                let e = b - a;
                let t = ((p - a).dot(e) / e.len2().max(1e-12)).clamp(0.0, 1.0);
                d = d.min((p - (a + e * t)).len());
            }
        }
        d
    }

    /// Radius of the inscribed circle of `t`.
    pub fn inradius(&self, t: TriId) -> f64 {
        let [a, b, c] = self.tris[t].map(|v| self.pos[v]);
        let area = 0.5 * (b - a).cross(c - a).abs();
        let per = (b - a).len() + (c - b).len() + (a - c).len();
        if per > 0.0 {
            2.0 * area / per
        } else {
            0.0
        }
    }
}

/// Chords `(a1, a2)` and `(b1, b2)` on a triangle boundary cross iff exactly one end of `b` lies
/// strictly between the ends of `a`. Shared ends (a common corner) never cross.
pub fn interleave(a1: f64, a2: f64, b1: f64, b2: f64) -> bool {
    if a1 == b1 || a1 == b2 || a2 == b1 || a2 == b2 {
        return false;
    }
    let (lo, hi) = (a1.min(a2), a1.max(a2));
    let inside = |x: f64| x > lo && x < hi;
    inside(b1) != inside(b2)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pass {
    pub wire: WireId,
    pub edge: EdgeId,
}

#[derive(Clone, Debug)]
pub struct Wire {
    pub net: i32,
    /// Width and clearance (nm).
    pub w: f64,
    pub s: f64,
    /// Terminal vertices (pad centres) and their pad obstacles.
    pub a: VertId,
    pub b: VertId,
    pub pa: ObsId,
    pub pb: ObsId,
    /// `pa` / `pb` is [`NO_OBS`] for a node terminal (dead end, junction, the plan's
    /// `Terminal::Branch`): `a` / `b` is then a `VertKind::Node` vertex.
    /// Corners the wire turns at inside a traversal: `(traversal k, vertex)`, in wire order. The
    /// chords of traversal `k` are entry -> turn corners -> exit.
    pub turns: Vec<(usize, VertId)>,
    pub passes: Vec<PassId>,
    /// Triangle of traversal `k` (`0..=passes.len()`): between pass `k-1` and pass `k`.
    pub tris: Vec<TriId>,
    pub alive: bool,
}

/// A crossing seen from one wire: its traversal `k`, the other wire and its traversal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crossing {
    pub k: usize,
    pub other: WireId,
    pub other_k: usize,
    pub tri: TriId,
    /// Which chord of traversal `k` / `other_k` (0 unless the traversal turns at a corner).
    pub sub: usize,
    pub other_sub: usize,
}

/// A via interval (plan `ViaSlot`): the stretch of `wire` between two consecutive events
/// (crossings or terminals) whose layers differ, as `(traversal, fraction)` positions; `at` is
/// where G0 draws it. The exact position is fixed only in P6.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViaSlot {
    pub wire: WireId,
    pub from: (usize, f64),
    pub to: (usize, f64),
    pub at: (usize, f64),
}

/// A wire to load with its passes `(edge, position along the edge)` and triangles.
pub type LoadItem = (Wire, Vec<(EdgeId, f64)>, Vec<TriId>);

/// The routed part of a [`State`] without its projection (4.3, `[optimize] initial = "once"`):
/// what one cycle hands to the next so that it improves the plan instead of routing it again. The
/// projection is the call's (built once, 4.2), so the ids stay valid.
#[derive(Clone, Debug, Default)]
pub struct Topology {
    passes: Vec<Pass>,
    edge_order: Vec<Vec<PassId>>,
    wires: Vec<Wire>,
    tri_trav: Vec<Vec<(WireId, usize)>>,
    ends: Vec<u32>,
    pass_w: Vec<f64>,
    pass_d: Vec<f64>,
}

impl Topology {
    /// The wires of this topology (loop-local: which wires a move changed).
    pub fn wires(&self) -> &[Wire] {
        &self.wires
    }
}

/// What [`State::snap_around`] keeps.
pub struct AroundSnap {
    tri_trav: Vec<(usize, Vec<(WireId, usize)>)>,
    pass_w: Vec<f64>,
    pass_d: Vec<f64>,
}

#[derive(Clone, Debug)]
pub struct State<'p> {
    pub proj: &'p Projection,
    pub passes: Vec<Pass>,
    /// Per edge, ordered from `p` to `q`.
    pub edge_order: Vec<Vec<PassId>>,
    pub wires: Vec<Wire>,
    /// Per triangle: the traversals `(wire, k)` through it.
    pub tri_trav: Vec<Vec<(WireId, usize)>>,
    /// Per edge: in how many earlier rounds of the negotiated rip-up-and-reroute it was over-full
    /// (the `congestion` factor prices a pass through it).
    pub history: Vec<f64>,
    /// Per vertex: how many alive wires start or end there.
    pub ends: Vec<u32>,
    /// Per obstacle: its centre vertex, if it has one.
    pub centre: Vec<Option<VertId>>,
    /// Per obstacle: the triangles of its ring (a corner on its outline, not inside it, not a wall).
    pub ring: Vec<Vec<TriId>>,
    /// `[search] crossing_vias = "via"` (D6b): P2 prices the via a crossing of two stretches held
    /// to the same layer implies and narrows the layer pin ([`super::init::cross_pin`]); false
    /// (default, "crossing"): only crossings no layer assignment separates are priced (overflow).
    pub cross_vias: bool,
    /// thick-layer r3 (`[search] free_crossing`): the crossing price multiplier of a connection
    /// with two drilled terminal pads where the crossing leaves it a free layer (1 = off).
    pub free_crossing: f64,
    /// Width of each pass (nm, parallel to `passes`; M-C width in P2): its wire's nominal width,
    /// or the wire's neck floor where the pass lies in a necked stretch ([`State::refit_wire`]).
    pub pass_w: Vec<f64>,
    /// tw4 T1 neck depth (parallel to `passes`; [`State::refit_wire`]): at the first pass of each
    /// bottleneck cluster of a wire, d² with d = how deep the neck must go into the room between
    /// the nominal width and the floor, `(need - room) / (w - floor)` clamped to [0, 1] (the
    /// widest width that fits is `w - (need - room)`; 1 = only the floor fits); 0 elsewhere. The
    /// `[factors] neck_depth` measure part is its sum ([`State::neck_depth`]).
    pub pass_d: Vec<f64>,
    /// Neck floor per net (nm; M-C): the narrowest a necked stretch of the net may be (KiCad
    /// minimum track width, custom-rule minimum). Empty: no wire is ever necked in the plan.
    pub floors: std::collections::HashMap<i32, f64>,
    /// A necked stretch runs from the wire's nearest pad end to the bottleneck (user rule: a neck
    /// starts at the footprint and may reach further back; never a neck in the middle of a
    /// full-width run). False: only the bottleneck passes are necked.
    pub neck_from_pad: bool,
    /// `[search] exit_taut` ([`State::exit_tight`]; false = main's even-point test).
    pub exit_taut: bool,
    /// `[search] length = "taut"` (shopping list 4.3): the search prices a wire's length as the
    /// shortest path through its sleeve that keeps the clearances ([`State::gap_spans`],
    /// [`super::init`] funnel step; Polubasov 2010, «Начальная трассировка»: «кратчайший путь по
    /// триангуляции с учетом необходимых зазоров»). False ("even", today's default): between
    /// evenly spaced points on each crossed edge ([`State::gap_point`]).
    pub taut_len: bool,
    /// Lay the wires of a double-crossing removal anew ([`State::relay`], 4.3c; `initial = "once"`).
    pub relay_after_uncross: bool,
    /// loop-local: every wire a kept double-crossing swap of [`State::uncross_from_touched`] took
    /// part in since the caller last cleared it (ascending per call, appended). The swap changes
    /// such a wire's pass order (its crossings with other held wires) but not its path, so the
    /// local judge lays it out again with the move. Not part of [`Topology`].
    pub took_part: Vec<WireId>,
    /// The TopoR loop's layer-aware reroute (shopping list 5.2, `[optimize] loop = "topor"`): per
    /// wire, the layers of each traversal under the loop's current layer assignment (bit per
    /// layer, both layers of a via interval; [`super::optimise::layers_now`]). A crossing is then
    /// priced by the via it implies against the crossed stretch's present layer
    /// ([`State::held_layers`]). Empty (default, every other caller): the stretch's own held
    /// layers only, as before.
    pub layers_now: Vec<Vec<u64>>,
    /// thick-layer S3 (`[vias] pair_one_side`, lead 2026-11-23): held stretches of the next
    /// layering, `(wire, layer, price)`: each of the wire's events off `layer` costs `price` (mm)
    /// in the layering ([`super::layers`] `assign_two` / `assign_n`), a graded release price, not
    /// a lock. Empty (default) = none. Not part of [`Topology`]; the one-side move sets it for
    /// its own layering and clears it.
    pub layer_hold: Vec<(WireId, i32, f64)>,
    /// TW5 (4), `[optimize] free_wire_cross` < 1: per wire, the multiplier of the crossing price
    /// for crossing it (a + (1 - a) k/(1 + k), k its crossings); empty (default) = 1 for every
    /// wire.
    pub cross_k: Vec<f64>,
    /// TW5 (4): per wire, whether it has no crossing in the loop's layering, so a crossing sees
    /// its own held layers ([`State::stretch_layers`]) instead of its drawn layer
    /// ([`State::held_layers`]); empty (default) = none.
    pub free_now: Vec<bool>,
    /// TW5 (4): `[optimize] free_wire_cross` while the TopoR loop runs (1 = off).
    pub free_wire_a: f64,
    /// TW6 part B search (`[factors] via_site_social` > 0): the packer's site rooms; `None`
    /// (default) = the search term is off.
    pub site_rooms: Option<super::pack::SiteRooms<'p>>,
    /// TW6 part B search: per wire, per traversal, the graded site amount of the wire's via near
    /// it under the loop's layering ([`State::mark_site_k`]); empty = each traversal's own room.
    pub site_k: Vec<Vec<f64>>,
    /// TW6 part B search: via intervals between the crossings (`[vias] between_crossings`,
    /// [`super::refine::via_ranges`] strict).
    pub site_strict: bool,
    /// exist-term: vertex pairs the board's existing copper already joins (the copper cluster of
    /// a terminal on existing copper: its kept-end terminals, pads and vias); the net trees
    /// ([`super::tree::components`]) start from them.
    pub pre_join: Vec<(VertId, VertId)>,
    /// exist-term: the direction a continued dangling end asks the new copper to leave its
    /// terminal vertex in (unit, math frame); the `dangling_turn` factor prices the angle off it.
    pub cont_dir: BTreeMap<VertId, Vec2>,
}

/// The main centre vertex of every obstacle (`None`: none): of its centre vertices the one
/// nearest its `center` (the first such on a tie). An obstacle has one, except a dangling end's
/// lead with tw4 T3's start points (`board::KeptEndOut::choices`), whose main one is its end.
/// O(vertices).
pub fn centre_vertices(proj: &Projection) -> Vec<Option<VertId>> {
    let mut centre: Vec<Option<VertId>> = vec![None; proj.obstacles.len()];
    for (v, k) in proj.vkind.iter().enumerate() {
        if let VertKind::Centre(o) = *k {
            let c = proj.obstacles[o].center;
            if centre[o].is_none_or(|u| (proj.pos[v] - c).len() < (proj.pos[u] - c).len()) {
                centre[o] = Some(v);
            }
        }
    }
    centre
}

impl<'p> State<'p> {
    pub fn new(proj: &'p Projection) -> Self {
        let centre = centre_vertices(proj);
        let mut ring: Vec<Vec<TriId>> = vec![Vec::new(); proj.obstacles.len()];
        for (t, vs) in proj.tris.iter().enumerate().filter(|(t, _)| !proj.tri_out[*t]) {
            for &v in vs {
                if let VertKind::Outline(o) = proj.vkind[v] {
                    if !proj.tri_obs[t].contains(&o) && !ring[o].contains(&t) {
                        ring[o].push(t);
                    }
                }
            }
        }
        State {
            centre,
            ring,
            proj,
            passes: Vec::new(),
            edge_order: vec![Vec::new(); proj.edges.len()],
            wires: Vec::new(),
            tri_trav: vec![Vec::new(); proj.tris.len()],
            history: vec![0.0; proj.edges.len()],
            ends: vec![0; proj.pos.len()],
            cross_vias: false,
            free_crossing: 1.0,
            pass_w: Vec::new(),
            pass_d: Vec::new(),
            floors: std::collections::HashMap::new(),
            neck_from_pad: true,
            exit_taut: false,
            taut_len: false,
            relay_after_uncross: true,
            took_part: Vec::new(),
            layers_now: Vec::new(),
            layer_hold: Vec::new(),
            cross_k: Vec::new(),
            free_now: Vec::new(),
            free_wire_a: 1.0,
            site_rooms: None,
            site_k: Vec::new(),
            site_strict: false,
            pre_join: Vec::new(),
            cont_dir: BTreeMap::new(),
        }
    }

    /// The routed part of the state ([`Topology`]).
    pub fn topology(&self) -> Topology {
        let _pg = super::prof::g(super::prof::K::TopologyClone);
        Topology { passes: self.passes.clone(), edge_order: self.edge_order.clone(), wires: self.wires.clone(), tri_trav: self.tri_trav.clone(), ends: self.ends.clone(), pass_w: self.pass_w.clone(), pass_d: self.pass_d.clone() }
    }

    /// The [`Topology`] moved out (no copy; loop-local: the state now while the state before is
    /// read), leaving an empty state that only [`State::restore`] may follow. O(1).
    pub fn take_topology(&mut self) -> Topology {
        Topology {
            passes: std::mem::take(&mut self.passes),
            edge_order: std::mem::take(&mut self.edge_order),
            wires: std::mem::take(&mut self.wires),
            tri_trav: std::mem::take(&mut self.tri_trav),
            ends: std::mem::take(&mut self.ends),
            pass_w: std::mem::take(&mut self.pass_w),
            pass_d: std::mem::take(&mut self.pass_d),
        }
    }

    /// Put a [`Topology`] of the same projection back (the wires, their passes in edge order).
    pub fn restore(&mut self, t: Topology) {
        let _pg = super::prof::g(super::prof::K::StateRestore);
        // A state emptied by `take_topology` has no edges to compare with.
        assert!(self.edge_order.is_empty() || t.edge_order.len() == self.edge_order.len(), "a topology of the same projection");
        (self.passes, self.edge_order, self.wires, self.tri_trav, self.ends, self.pass_w, self.pass_d) = (t.passes, t.edge_order, t.wires, t.tri_trav, t.ends, t.pass_w, t.pass_d);
    }

    /// The narrowest width a wire of `net` with nominal width `w` may neck to (`w`: none).
    pub fn w_min(&self, net: i32, w: f64) -> f64 {
        self.floors.get(&net).map_or(w, |&f| f.min(w))
    }

    /// Whether pass `p` lies in a necked stretch of its wire.
    pub fn necked(&self, p: PassId) -> bool {
        self.pass_w[p] < self.wires[self.passes[p].wire].w - 0.5
    }

    /// The necked stretches of wire `w` as counts of passes: from end `a`, from end `b`, and the
    /// necked passes in between that belong to neither (only without `neck_from_pad`).
    pub fn neck_runs(&self, w: WireId) -> (usize, usize, Vec<usize>) {
        let ps = &self.wires[w].passes;
        let n = ps.len();
        let na = ps.iter().take_while(|&&p| self.necked(p)).count();
        if na == n {
            return (n, 0, Vec::new());
        }
        let nb = ps.iter().rev().take_while(|&&p| self.necked(p)).count();
        let mid = (na..n - nb).filter(|&k| self.necked(ps[k])).collect();
        (na, nb, mid)
    }

    /// Space the passes of edge `e` need on one layer with every pass at its wire's nominal
    /// width (`floor`: at its neck floor instead), optionally with `extra` at gap `g`.
    pub fn edge_need_at(&self, e: EdgeId, floor: bool, extra: Option<(usize, Item)>) -> f64 {
        let mut items: Vec<Item> = self.edge_order[e]
            .iter()
            .map(|&p| {
                let w = &self.wires[self.passes[p].wire];
                Item { net: w.net, w: if floor { self.w_min(w.net, w.w) } else { w.w }, s: w.s }
            })
            .collect();
        if let Some((g, it)) = extra {
            items.insert(g.min(items.len()), it);
        }
        self.proj.edge_demand(e, &items)
    }

    /// Decide the width of every pass of wire `w` (M-C, width in P2; TopoR 6.3 manual p. 56: the
    /// minimum width "in bottlenecks unless a different path is available or near pads that are
    /// narrower than the wire"): a pass is a bottleneck when the passes of its edge at their
    /// nominal widths need more than the room of the layers its stretch is held to (the room
    /// the P2 search prices, [`State::stretch_layers`]); a bottleneck pass takes the neck floor,
    /// and with `neck_from_pad` so does the stretch from the nearest pad end up to it (a neck
    /// that frees room on the way costs no extra capacity: the narrowest part sets it anyway).
    /// A deterministic function of the topology. O(passes x edge load).
    pub fn refit_wire(&mut self, w: WireId) {
        let (net, wn) = (self.wires[w].net, self.wires[w].w);
        let ws = self.w_min(net, wn);
        let n = self.wires[w].passes.len();
        if !self.wires[w].alive || ws >= wn {
            for k in 0..n {
                let p = self.wires[w].passes[k];
                self.pass_w[p] = wn;
                self.pass_d[p] = 0.0;
            }
            return;
        }
        let held = self.stretch_layers(w);
        let pr = self.proj;
        let mut neck = vec![false; n];
        // tw4 T1: per bottleneck pass the depth d of its neck (see `pass_d`).
        let mut dk = vec![0.0f64; n];
        for (k, nk) in neck.iter_mut().enumerate() {
            let p = self.wires[w].passes[k];
            let e = self.passes[p].edge;
            let (t1, t2) = (self.wires[w].tris[k], self.wires[w].tris[k + 1]);
            let both = pr.allowed(t1, net).map_or(0, |m| m.0) & pr.allowed(t2, net).map_or(0, |m| m.0);
            let h = held[k] & held[k + 1];
            let h = if h != 0 { h } else { held[k] | held[k + 1] };
            let m = if both & h != 0 { both & h } else { both };
            let room: f64 = (0..pr.n_layers).filter(|&l| (m >> l) & 1 == 1).map(|l| pr.room_for(e, l, net)).sum();
            let need = self.edge_need_at(e, false, None);
            if room.is_finite() && need > room + 1.0 {
                *nk = true;
                dk[k] = ((need - room) / (wn - ws)).clamp(0.0, 1.0);
            }
            if std::env::var("TOPO_NECKDBG").is_ok() {
                eprintln!("NECKDBG wire {w} k {k} e {e} mask {m:b} held {:b}/{:b} both {both:b} room {room:.0} need {:.0}", held[k], held[k + 1], self.edge_need_at(e, false, None));
            }
        }
        // Pad exits (M-C item 2; TopoR 6.3 manual p. 56: the minimum width "near pads that are
        // narrower than the wire"): an end whose first stretch passes another net's copper closer
        // than half the width plus the clearance necks its first two passes.
        let exit = [n > 0 && self.exit_tight(w, 0), n > 0 && self.exit_tight(w, 1)];
        if self.neck_from_pad {
            let (pa, pb) = (self.wires[w].pa != NO_OBS, self.wires[w].pb != NO_OBS);
            let (mut na, mut nb) = (if exit[0] { n.min(2) } else { 0 }, if exit[1] { n.min(2) } else { 0 });
            // Bottleneck passes in clusters (at most NECK_JOIN full-width passes between two of
            // them: one passage, e.g. the triangles of a slot); a cluster necks from the pad end
            // that gives the shorter stretch (ties: `a`), so no full-width piece is left inside.
            let ks: Vec<usize> = (0..n).filter(|&k| neck[k]).collect();
            let mut i = 0;
            while i < ks.len() {
                let mut j = i;
                while j + 1 < ks.len() && ks[j + 1] - ks[j] <= NECK_JOIN + 1 {
                    j += 1;
                }
                let (lo, hi) = (ks[i], ks[j]);
                let (from_a, from_b) = (hi + 1, n - lo);
                if pa && (!pb || from_a <= from_b) {
                    na = na.max(from_a);
                } else if pb {
                    nb = nb.max(from_b);
                }
                i = j + 1;
            }
            // neck-regrow (user 2026-11-26, option a): necks at both ends stay two in the plan,
            // the middle keeps its full-width room (neighbours laid out as before); the drawing
            // necks the whole wire (`Draw::plan_neck`, never narrow-wide-narrow).
            for (k, nk) in neck.iter_mut().enumerate() {
                *nk = *nk || k < na || k + nb >= n;
            }
        } else {
            for (end, &x) in exit.iter().enumerate() {
                if x {
                    for j in 0..n.min(2) {
                        neck[if end == 0 { j } else { n - 1 - j }] = true;
                    }
                }
            }
        }
        for (k, &nk) in neck.iter().enumerate() {
            let p = self.wires[w].passes[k];
            self.pass_w[p] = if nk { ws } else { wn };
            self.pass_d[p] = 0.0;
        }
        // The neck depth per bottleneck cluster (the clusters of `neck_from_pad`: at most
        // NECK_JOIN full-width passes between two bottleneck passes), the deepest pass's d,
        // squared, at the cluster's first pass. Graded: 0 where the nominal widths just fit, 1
        // where only the floor fits, no cutoff (TopoR 6.3 manual p. 56: the minimum width only
        // "unless a different path is available").
        let ks: Vec<usize> = (0..n).filter(|&k| dk[k] > 0.0).collect();
        let mut i = 0;
        while i < ks.len() {
            let mut j = i;
            while j + 1 < ks.len() && ks[j + 1] - ks[j] <= NECK_JOIN + 1 {
                j += 1;
            }
            let d = ks[i..=j].iter().map(|&k| dk[k]).fold(0.0, f64::max);
            self.pass_d[self.wires[w].passes[ks[i]]] = d * d;
            i = j + 1;
        }
    }

    /// tw4 T1: the neck depth of wire `w` (the sum of its clusters' d², [`State::pass_d`]). O(passes).
    pub fn neck_depth_of(&self, w: WireId) -> f64 {
        let wi = &self.wires[w];
        if !wi.alive {
            return 0.0;
        }
        wi.passes.iter().map(|&p| self.pass_d.get(p).copied().unwrap_or(0.0)).sum()
    }

    /// tw4 T1: the neck depth of the live wires `only[w]` (all with `None`). O(passes).
    pub fn neck_depth(&self, only: Option<&[bool]>) -> f64 {
        (0..self.wires.len()).filter(|&w| only.is_none_or(|o| o.get(w).copied().unwrap_or(false))).map(|w| self.neck_depth_of(w)).sum()
    }

    /// Whether the exit of wire `w` from its pad at `end` (0 = `a`, 1 = `b`) is too narrow for its
    /// nominal width (M-C pad exits, pin access): the stretch from the pad centre through its
    /// first two passes outside the pad (the pass points) comes closer than `w/2 + clearance` to
    /// the copper of an obstacle of another net next to the pad or to those passes' edges (CDT
    /// neighbours only). neck-regrow: a pass whose edge joins two outline vertices of the pad
    /// itself lies on the wire's own copper and is skipped (qmtech ADV7511.19: the even points of
    /// the rounded-corner fan's edges sat 0.24 mm from the next pad); and an elongated pad (the
    /// drawing's [`super::octi`] `pad_exit` test, long side over 1.2 x the short side) is left
    /// along its axis by the drawing, so its exit is tight only when that leg too (centre to past
    /// the tip plus `s + w/2`, towards the wire) comes too close. O(neighbourhood x outline).
    pub fn exit_tight(&self, w: WireId, end: usize) -> bool {
        let pr = self.proj;
        let wi = &self.wires[w];
        let n = wi.passes.len();
        let (pad, v) = if end == 0 { (wi.pa, wi.a) } else { (wi.pb, wi.b) };
        if pad == NO_OBS || n == 0 {
            return false;
        }
        let on_pad = |x: VertId| matches!(pr.vkind[x], VertKind::Outline(o) if o == pad);
        let inside = |k: usize| pr.edges[self.passes[wi.passes[k]].edge].iter().all(|&x| on_pad(x));
        let order: Vec<usize> = if end == 0 { (0..n).collect() } else { (0..n).rev().collect() };
        // Only passes nearer to this end than to the other one are its exit (neck-regrow: on a
        // short wire the "first two" passes from a free end can be the other end's bottleneck,
        // which then made both ends tight and the whole wire necked).
        let other = pr.pos[if end == 0 { wi.b } else { wi.a }];
        let mine = |k: usize| {
            let q = self.pass_point(wi.passes[k]);
            super::octi::fd45_off("nrg_near") || (q - pr.pos[v]).len() <= (q - other).len()
        };
        // `[search] exit_taut` false (the default) or debug arm `nrg_exit`: main's test (the
        // first two passes' even points only).
        let legacy = !self.exit_taut || super::octi::fd45_off("nrg_exit");
        // Debug arms `nrg_ownpad` (passes inside the own pad count again), `nrg_taut` (the cheap
        // pass-point test decides, no taut path), `nrg_axis` (no pad-axis exit check).
        let ownpad = super::octi::fd45_off("nrg_ownpad");
        let ks: Vec<usize> = order.into_iter().filter(|&k| legacy || ((ownpad || !inside(k)) && mine(k))).take(2).collect();
        if ks.is_empty() {
            return false;
        }
        let mut pts = vec![pr.pos[v]];
        pts.extend(ks.iter().map(|&k| self.pass_point(wi.passes[k])));
        // Candidate obstacles: those with a vertex next to the pad's outline or to the edges.
        let mut verts: Vec<VertId> = ks.iter().flat_map(|&k| pr.edges[self.passes[wi.passes[k]].edge]).collect();
        verts.extend(pr.obstacles[pad].poly.iter().filter_map(|&q| pr.vertex_at(q, 2.0)));
        let mut obs: Vec<ObsId> = Vec::new();
        for &u in &verts {
            for &t in &pr.vert_tris[u] {
                for &x in &pr.tris[t] {
                    if let VertKind::Outline(o) = pr.vkind[x] {
                        if o != pad && !obs.contains(&o) {
                            obs.push(o);
                        }
                    }
                }
            }
        }
        let me = &pr.obstacles[pad];
        obs.retain(|&o| {
            let ob = &pr.obstacles[o];
            ob.net != Some(wi.net) && (ob.drilled || ob.layers.0 & me.layers.0 != 0)
        });
        let need = |o: ObsId| {
            let ob = &pr.obstacles[o];
            0.5 * wi.w + if ob.bare { ob.clear } else { ob.clear.max(wi.s) } - 1.0
        };
        // What the exit must keep clear of: the other nets' copper (polygon sides at their
        // clearance) and the board outline near it (its sides: constrained mesh edges between two
        // outline vertices, at the edge clearance; neck-regrow: a terminal next to the board
        // edge, as qmtech's crop terminals, has a tight exit too). `(a, b, need, obstacle)`,
        // NO_OBS for the outline.
        let mut walls: Vec<(Vec2, Vec2, f64, ObsId)> = Vec::new();
        for &o in &obs {
            let ob = &pr.obstacles[o];
            let m = ob.poly.len();
            walls.extend((0..m).map(|i| (ob.poly[i], ob.poly[(i + 1) % m], need(o), o)));
        }
        if !super::octi::fd45_off("nrg_edge") && !legacy {
            let mut seen: Vec<EdgeId> = Vec::new();
            for &u in &verts {
                for &t in &pr.vert_tris[u] {
                    for &e in &pr.tri_edges[t] {
                        let [x, y] = pr.edges[e];
                        if pr.edge_constraint[e] && matches!(pr.vkind[x], VertKind::Edge) && matches!(pr.vkind[y], VertKind::Edge) && !seen.contains(&e) {
                            seen.push(e);
                            walls.push((pr.pos[x], pr.pos[y], 0.5 * wi.w + pr.edge_clear - 1.0, NO_OBS));
                        }
                    }
                }
            }
        }
        let too_close_by = |stretch: &[Vec2], slack: f64| -> Option<(ObsId, f64)> {
            for &(a, b, nd, o) in &walls {
                for sgm in stretch.windows(2) {
                    let d = seg_seg_dist(sgm[0], sgm[1], a, b);
                    if d < nd - slack {
                        return Some((o, d));
                    }
                }
            }
            None
        };
        let too_close = |stretch: &[Vec2]| too_close_by(stretch, 0.0);
        let Some((o, d)) = too_close(&pts) else { return false };
        if legacy || super::octi::fd45_off("nrg_taut") {
            return true;
        }
        // The even pass points are no path: the wire's taut path at its nominal width through the
        // clearance spans of its passes (the drawing's shortest path), up to the last pass judged.
        // The funnel's legs between two edge ports can cut a corner of the fan they cross closer
        // than the clearance; the drawing wraps such a corner at it. So the path is relaxed
        // first: a leg that comes closer than half the width plus the clearance to an obstacle
        // is bent out to that distance at its nearest point (a few times, as a rubber band
        // round the clearance discs); the exit is tight only when the bent path still is (it
        // was pushed into other copper: no room for the nominal width).
        let mut taut = self.taut_prefix(w, end, *ks.last().unwrap());
        if !super::octi::fd45_off("nrg_relax") {
            for _ in 0..6 {
                let mut out = vec![taut[0]];
                let mut bent = false;
                for sgm in taut.windows(2) {
                    let (p, q) = (sgm[0], sgm[1]);
                    let mut best: Option<(f64, Vec2, Vec2, f64)> = None;
                    for &(a, b, nd, _) in &walls {
                        let (d, x, y) = seg_seg_closest(p, q, a, b);
                        let r = nd + 1.0;
                        if d < r - 1.0 && best.is_none_or(|bb| d - r < bb.0 - bb.3) {
                            best = Some((d, x, y, r));
                        }
                    }
                    if let Some((d, x, y, r)) = best {
                        if let Some(u) = (x - y).unit().filter(|_| d > 1.0) {
                            let z = y + u * r;
                            if (z - p).len() > 1.0 && (z - q).len() > 1.0 {
                                out.push(z);
                                bent = true;
                            }
                        }
                    }
                    out.push(q);
                }
                taut = out;
                if !bent {
                    break;
                }
            }
        }
        // (1 um slack: the relaxed band is a polyline round the discs, a few nm inside them)
        let tc = too_close_by(&taut, 1_000.0);
        if std::env::var("TOPO_NECKDBG").is_ok() {
            let p: Vec<String> = taut.iter().map(|q| format!("({:.3},{:.3})", q.x / 1e6, -q.y / 1e6)).collect();
            eprintln!("EXITTAUT wire {w} end {end} ks {ks:?} turns {:?} taut [{}] close {tc:?}", wi.turns, p.join(", "));
        }
        if tc.is_none() {
            return false;
        }
        // The drawing's axis exit of an elongated pad (`octi::pad_exit`).
        if let Some((u, ext)) = pad_axis(&me.poly, me.center, pts[1] - pts[0]).filter(|_| !super::octi::fd45_off("nrg_axis")) {
            let c = pr.pos[v];
            let reach = ext + (c - me.center).dot(-u) + wi.s + 0.5 * wi.w;
            if too_close(&[c, c + u * reach]).is_none() {
                return false;
            }
        }
        if std::env::var("TOPO_NECKDBG").is_ok() {
            match pr.obstacles.get(o) {
                Some(ob) => eprintln!("EXITTIGHT wire {w} end {end} obstacle {o} net {:?} centre ({:.3},{:.3}) dist {d:.0} need {:.0}", ob.net, ob.center.x / 1e6, -ob.center.y / 1e6, need(o)),
                None => eprintln!("EXITTIGHT wire {w} end {end} the board outline dist {d:.0} need {:.0}", 0.5 * wi.w + pr.edge_clear),
            }
        }
        true
    }

    /// neck-regrow: the taut path of wire `w` with its passes at the NOMINAL width (spans of
    /// [`State::gap_spans`], funnel as [`State::taut_points`]), from its end `end` up to where it
    /// crosses the edge of its pass `k` (the whole path when it does not). O(passes x edge load²).
    pub fn taut_prefix(&self, w: WireId, end: usize, k: usize) -> Vec<Vec2> {
        let pr = self.proj;
        let wi = &self.wires[w];
        let n = wi.passes.len();
        let me = Item { net: wi.net, w: wi.w, s: wi.s };
        let mut ports: Vec<(Vec2, Vec2)> = Vec::with_capacity(n + wi.turns.len() + 2);
        ports.push((pr.pos[wi.a], pr.pos[wi.a]));
        let mut sp = Vec::new();
        let mut ti = 0;
        for j in 0..n {
            while ti < wi.turns.len() && wi.turns[ti].0 == j {
                let v = pr.pos[wi.turns[ti].1];
                ports.push((v, v));
                ti += 1;
            }
            let p = wi.passes[j];
            let e = self.passes[p].edge;
            let (t1, t2) = (wi.tris[j], wi.tris[j + 1]);
            let both = pr.allowed(t1, wi.net).map_or(0, |m| m.0) & pr.allowed(t2, wi.net).map_or(0, |m| m.0);
            self.gap_spans(e, me, both, Some(p), &mut sp);
            let [vp, vq] = pr.edges[e];
            let (a, b) = (pr.pos[vp], pr.pos[vq]);
            let len = (b - a).len().max(1.0);
            let (lo, hi) = sp[self.order_index(p).min(sp.len() - 1)];
            let (x, y) = (super::funnel::edge_point(a, b, lo / len), super::funnel::edge_point(a, b, hi / len));
            let t = pr.tris[t1];
            let c = (pr.pos[t[0]] + pr.pos[t[1]] + pr.pos[t[2]]) * (1.0 / 3.0);
            ports.push(if (b - a).cross(c - a) > 0.0 { (y, x) } else { (x, y) });
        }
        while ti < wi.turns.len() && wi.turns[ti].0 == n {
            let v = pr.pos[wi.turns[ti].1];
            ports.push((v, v));
            ti += 1;
        }
        ports.push((pr.pos[wi.b], pr.pos[wi.b]));
        let mut path: Vec<Vec2> = super::pack::funnel(&ports).into_iter().map(|c| c.0).collect();
        if end == 1 {
            path.reverse();
        }
        let [vp, vq] = pr.edges[self.passes[wi.passes[k]].edge];
        let (a, b) = (pr.pos[vp], pr.pos[vq]);
        for i in 0..path.len().saturating_sub(1) {
            let (u, v) = (path[i], path[i + 1]);
            let (d1, d2) = (v - u, b - a);
            let den = d1.cross(d2);
            if den.abs() < 1e-9 {
                continue;
            }
            let t = (a - u).cross(d2) / den;
            let r = (a - u).cross(d1) / den;
            if (-1e-9..=1.0 + 1e-9).contains(&t) && (-1e-9..=1.0 + 1e-9).contains(&r) {
                path.truncate(i + 1);
                path.push(u + d1 * t.clamp(0.0, 1.0));
                return path;
            }
        }
        path
    }

    /// [`State::refit_wire`] for `w` and every alive wire that shares an edge with it (its
    /// passes change their bottlenecks). No-op without neck floors.
    pub fn refit_around(&mut self, w: WireId) {
        if self.floors.is_empty() {
            return;
        }
        let mut ws: Vec<WireId> = vec![w];
        for &p in &self.wires[w].passes {
            ws.extend(self.edge_order[self.passes[p].edge].iter().map(|&q| self.passes[q].wire));
        }
        ws.sort_unstable();
        ws.dedup();
        let before = hd_dbg().map(|_| ws.iter().map(|&x| (x, self.necked_count(x))).collect::<Vec<_>>());
        for x in ws {
            if self.wires[x].alive {
                self.refit_wire(x);
            }
        }
        if let Some(b) = before {
            self.hd_report("insert", w, &b);
        }
    }

    /// Debug (`TOPO_HDDBG` = comma list of net codes, or `all`; read-only, copper-neutral): the
    /// necked passes of wire `x`.
    fn necked_count(&self, x: WireId) -> usize {
        self.wires[x].passes.iter().filter(|&&p| self.necked(p)).count()
    }

    /// Debug: one `HDDBG` line per wire of a watched net whose necked passes changed when `w` was
    /// inserted / removed: who caused it, the bottleneck edges (room, need at nominal widths) and
    /// the wires on them (net code : nominal width : pass width, nm).
    fn hd_report(&self, op: &str, w: WireId, before: &[(WireId, usize)]) {
        let Some(nets) = hd_dbg() else { return };
        let watch = |n: i32| nets.is_empty() || nets.contains(&n);
        let cause = &self.wires[w];
        for &(x, nb) in before {
            let na = if self.wires[x].alive { self.necked_count(x) } else { 0 };
            if (na == nb && x != w) || !watch(self.wires[x].net) || (x == w && na == 0) {
                continue;
            }
            let wi = &self.wires[x];
            let edges = self.hd_edges(x);
            eprintln!("HDDBG {op} w{w} net {} w {} -> wire {x} net {} w {} necked {nb}->{na} of {} passes{}; bottlenecks: {}", cause.net, cause.w as i64, wi.net, wi.w as i64, wi.passes.len(), if x == w { " (own)" } else { "" }, edges);
        }
    }

    /// Debug: the bottleneck edges of wire `x`'s necked passes (room of the tightest layer, need at
    /// nominal widths) with the wires on them (net code : nominal width : pass width : wire), nm.
    fn hd_edges(&self, x: WireId) -> String {
        let wi = &self.wires[x];
        let pr = self.proj;
        let mut edges = Vec::new();
        for (k, &p) in wi.passes.iter().enumerate() {
            let e = self.passes[p].edge;
            let need = self.edge_need_at(e, false, None);
            let room: f64 = (0..pr.n_layers).map(|l| pr.room_for(e, l, wi.net)).filter(|r| r.is_finite()).fold(f64::INFINITY, f64::min);
            if self.necked(p) && room.is_finite() && need > room + 1.0 {
                let on: Vec<String> = self.edge_order[e].iter().map(|&q| { let o = &self.wires[self.passes[q].wire]; format!("{}:{}:{:.0}:w{}", o.net, o.w as i64, self.pass_w[q], self.passes[q].wire) }).collect();
                let [a, b] = pr.edges[e];
                edges.push(format!("k{k} e{e} ({:.2},{:.2})-({:.2},{:.2}) room {:.0} need {:.0} [{}]", pr.pos[a].x / 1e6, -pr.pos[a].y / 1e6, pr.pos[b].x / 1e6, -pr.pos[b].y / 1e6, room, need, on.join(" ")));
            }
        }
        edges.join(" | ")
    }

    /// Debug (`TOPO_HDDBG`): the plan's neck state of alive wire `w` of a watched net before drawing
    /// (`rank` = its place in the draw order, `name` = pad label of an obstacle).
    pub fn hd_dump(&self, w: WireId, rank: usize, name: &dyn Fn(usize) -> String) {
        let Some(nets) = hd_dbg() else { return };
        let wi = &self.wires[w];
        if !wi.alive || !(nets.is_empty() || nets.contains(&wi.net)) {
            return;
        }
        let (na, nb, mid) = self.neck_runs(w);
        let n = wi.passes.len();
        let ex = [n > 0 && self.exit_tight(w, 0), n > 0 && self.exit_tight(w, 1)];
        let nm = |o: usize| if o == NO_OBS { "-".to_string() } else { name(o) };
        eprintln!("HDDUMP rank {rank} wire {w} net {} {}->{} w {} floor {} necked {}/{n} runs a {na} b {nb} mid {} exit_tight {:?}; bottlenecks: {}", wi.net, nm(wi.pa), nm(wi.pb), wi.w as i64, self.w_min(wi.net, wi.w) as i64, self.necked_count(w), mid.len(), ex, self.hd_edges(w));
    }

    /// Shopping list 2.4: the pass widths the cut model's necks ask for (`(wire, traversal,
    /// width)`, `CutPrice::necks`), laid out by the plan's neck rule ([`State::refit_wire`]): each
    /// neck at the pass of its traversal (traversal `n` = the last pass); with `neck_from_pad`, the
    /// necks of one cluster (at most `NECK_JOIN` passes apart) reach to the pad end that gives the
    /// shorter stretch (ties `a`; a wire without a pad end: the nearer end, its T split), each pass
    /// at the narrowest width of the cluster's necks at or beyond it, so the neck narrows from the
    /// bottleneck to the pad and is never wide in between (route-order-and-neck-rule). Only passes
    /// that become narrower than they are now: `pass -> width`. Deterministic. O(necks + passes
    /// of the necked wires).
    pub fn cut_neck_widths(&self, necks: &[(WireId, usize, f64)]) -> BTreeMap<PassId, f64> {
        let mut by_w: BTreeMap<WireId, BTreeMap<usize, f64>> = BTreeMap::new();
        for &(w, k, wn) in necks {
            let Some(wi) = self.wires.get(w).filter(|wi| wi.alive && !wi.passes.is_empty()) else { continue };
            if wn >= wi.w - 0.5 {
                continue;
            }
            let k = k.min(wi.passes.len() - 1);
            let e = by_w.entry(w).or_default().entry(k).or_insert(wn);
            *e = e.min(wn);
        }
        let mut out = BTreeMap::new();
        for (w, ks) in by_w {
            let wi = &self.wires[w];
            let n = wi.passes.len();
            let mut pw = vec![f64::INFINITY; n];
            let ks: Vec<(usize, f64)> = ks.into_iter().collect();
            if !self.neck_from_pad {
                for &(k, wn) in &ks {
                    pw[k] = pw[k].min(wn);
                }
            } else {
                let (pa, pb) = (wi.pa != NO_OBS, wi.pb != NO_OBS);
                let mut i = 0;
                while i < ks.len() {
                    let mut j = i;
                    while j + 1 < ks.len() && ks[j + 1].0 - ks[j].0 <= NECK_JOIN + 1 {
                        j += 1;
                    }
                    let (lo, hi) = (ks[i].0, ks[j].0);
                    let (from_a, from_b) = (hi + 1, n - lo);
                    let to_a = if pa != pb { pa } else { from_a <= from_b };
                    let cl = &ks[i..=j];
                    if to_a {
                        // Pass m takes the narrowest neck at or beyond it (towards the bottleneck).
                        for (m, x) in pw.iter_mut().enumerate().take(hi + 1) {
                            let wn = cl.iter().filter(|c| c.0 >= m).map(|c| c.1).fold(f64::INFINITY, f64::min);
                            *x = x.min(wn);
                        }
                    } else {
                        for (m, x) in pw.iter_mut().enumerate().skip(lo) {
                            let wn = cl.iter().filter(|c| c.0 <= m).map(|c| c.1).fold(f64::INFINITY, f64::min);
                            *x = x.min(wn);
                        }
                    }
                    i = j + 1;
                }
            }
            for (k, &wn) in pw.iter().enumerate() {
                let p = wi.passes[k];
                if wn < self.pass_w[p] - 0.5 {
                    out.insert(p, wn);
                }
            }
        }
        out
    }

    /// Write the widths of [`State::cut_neck_widths`] into the pass widths (narrower only).
    pub fn apply_neck_widths(&mut self, m: &BTreeMap<PassId, f64>) {
        for (&p, &wn) in m {
            if std::env::var("TOPO_NECKDBG").is_ok() {
                eprintln!("CUTNECK wire {} pass {p} edge {} -> {wn:.0}", self.passes[p].wire, self.passes[p].edge);
            }
            self.pass_w[p] = self.pass_w[p].min(wn);
        }
    }

    /// The necked stretches of wire `w` (the archive's shrinkages, counted as the TopoR loop counts
    /// them from [`State::neck_runs`]: one per necked end run, one per run of necked passes in
    /// between) with the passes of `extra` necked too. O(passes).
    pub fn neck_stretches_with(&self, w: WireId, extra: &BTreeMap<PassId, f64>) -> usize {
        let ps = &self.wires[w].passes;
        let n = ps.len();
        let nk = |p: PassId| self.necked(p) || extra.contains_key(&p);
        let na = ps.iter().take_while(|&&p| nk(p)).count();
        if na == n {
            return usize::from(n > 0);
        }
        let nb = ps.iter().rev().take_while(|&&p| nk(p)).count();
        let mid: Vec<usize> = (na..n - nb).filter(|&k| nk(ps[k])).collect();
        usize::from(na > 0) + usize::from(nb > 0) + mid.iter().enumerate().filter(|&(i, &k)| i == 0 || mid[i - 1] + 1 != k).count()
    }

    /// The pass `p` as a demand item.
    pub fn item(&self, p: PassId) -> Item {
        let w = &self.wires[self.passes[p].wire];
        Item { net: w.net, w: self.pass_w[p], s: w.s }
    }

    /// Space the passes of edge `e` need on one layer, optionally with `extra` inserted at gap
    /// `g` (before the pass at index `g` of the edge order).
    pub fn edge_need(&self, e: EdgeId, extra: Option<(usize, Item)>) -> f64 {
        let mut items: Vec<Item> = self.edge_order[e].iter().map(|&p| self.item(p)).collect();
        if let Some((g, it)) = extra {
            items.insert(g.min(items.len()), it);
        }
        self.proj.edge_demand(e, &items)
    }

    /// [`State::edge_need`] with `me` inserted at every gap `0..=passes`, in one go, into `out`
    /// (`alone` is the need of `me` on an empty edge; `items` is a scratch buffer).
    /// O(passes²) without allocation per gap.
    pub fn edge_need_gaps(&self, e: EdgeId, me: Item, alone: f64, items: &mut Vec<Item>, out: &mut Vec<f64>) {
        out.clear();
        let ord = &self.edge_order[e];
        if ord.is_empty() {
            out.push(alone);
            return;
        }
        items.clear();
        items.extend(ord.iter().map(|&p| self.item(p)));
        let (regime, lo, hi) = (self.proj.regime(e), self.proj.bound(self.proj.edges[e][0]), self.proj.bound(self.proj.edges[e][1]));
        for g in 0..=ord.len() {
            items.insert(g, me);
            out.push(need_in(regime, items, lo, hi));
            items.remove(g);
        }
    }

    /// [`State::edge_need_gaps`] with every pass of the edge at its wire's neck floor and `me`
    /// as given (M-C: whether the gap fits when everything there necks). O(passes²).
    pub fn edge_need_gaps_floor(&self, e: EdgeId, me: Item, items: &mut Vec<Item>, out: &mut Vec<f64>) {
        out.clear();
        items.clear();
        items.extend(self.edge_order[e].iter().map(|&p| {
            let w = &self.wires[self.passes[p].wire];
            Item { net: w.net, w: self.w_min(w.net, w.w), s: w.s }
        }));
        let (regime, lo, hi) = (self.proj.regime(e), self.proj.bound(self.proj.edges[e][0]), self.proj.bound(self.proj.edges[e][1]));
        for g in 0..=items.len() {
            items.insert(g, me);
            out.push(need_in(regime, items, lo, hi));
            items.remove(g);
        }
    }

    /// What bounds the end vertex `v` of a cut for a pass that may run on the layers `both`: a
    /// pad on only some of those layers does not bound it (the pass may run on another layer
    /// under or beside it), anything else as [`Projection::bound`].
    fn bound_on(&self, v: VertId, both: u64) -> Bound {
        let pr = self.proj;
        match pr.vkind[v] {
            VertKind::Outline(o) if !pr.obstacles[o].drilled && both != 0 && pr.obstacles[o].layers.0 & both != both => Bound::Open,
            _ => pr.bound(v),
        }
    }

    /// Where the centre line of `me` may cross edge `e` at gap `g` keeping its clearances (4.3,
    /// "the shortest path ... keeping the clearances", Polubasov 2010): the interval `(lo, hi)`
    /// in nm along the edge from its end `p`, with the passes before the gap packed towards `p`
    /// and those after it towards `q` at the demand model's spacing ([`super::demand::need`]: the
    /// end object's clearance, the widths, the larger clearance between different nets; a run of
    /// the end pad's own net may lie on the pad). `skip`: a pass of the edge left out (the wire
    /// whose own span this is). Where the gap is over-full (`lo > hi`) the interval collapses to
    /// the middle of the two (the overflow is priced apart). `both`: the layers the pass may take
    /// ([`State::bound_on`]). O(passes²) for all gaps.
    pub fn gap_spans(&self, e: EdgeId, me: Item, both: u64, skip: Option<PassId>, out: &mut Vec<(f64, f64)>) {
        out.clear();
        let pr = self.proj;
        let [vp, vq] = pr.edges[e];
        let len = (pr.pos[vq] - pr.pos[vp]).len();
        let (bp, bq) = (self.bound_on(vp, both), self.bound_on(vq, both));
        let regime = pr.regime(e);
        let items: Vec<Item> = self.edge_order[e].iter().filter(|&&p| Some(p) != skip).map(|&p| self.item(p)).collect();
        let own = |b: &Bound, it: &Item| matches!(*b, Bound::Pad { net: Some(n), .. } if n == it.net);
        let sp = |a: &Item, b: &Item| if a.net == b.net { 0.0 } else { regime.unwrap_or(a.s.max(b.s)) };
        // A courtyard rule replaces the clearances to pads and between passes (`need_in`).
        let end_c = |b: Bound| match (regime, b) {
            (Some(r), Bound::Pad { net, .. }) => Bound::Pad { net, clear: r }.clearance(&Item { s: r, ..me }),
            _ => b.clearance(&me),
        };
        // Centre of `me` from one end, with `before` packed against that end (nearest first). At
        // an open end (a free point: nothing to keep clear of) the first centre line may lie on
        // the vertex itself.
        let from_end = |b: Bound, before: &[Item]| -> f64 {
            if own(&b, &me) && before.iter().all(|x| own(&b, x)) {
                return 0.0;
            }
            let open = matches!(b, Bound::Open);
            match (before.first(), before.last()) {
                (None, _) | (_, None) => if open { 0.0 } else { end_c(b) + 0.5 * me.w },
                (Some(first), Some(last)) => need_in(regime, before, b, Bound::Open) - if open { 0.5 * first.w } else { 0.0 } + sp(last, &me) + 0.5 * me.w,
            }
        };
        let mut rev: Vec<Item> = Vec::with_capacity(items.len());
        for g in 0..=items.len() {
            let lo = from_end(bp, &items[..g]);
            rev.clear();
            rev.extend(items[g..].iter().rev().copied());
            let hi = len - from_end(bq, &rev);
            out.push(if lo <= hi {
                (lo, hi)
            } else {
                let m = (0.5 * (lo + hi)).clamp(0.0, len);
                (m, m)
            });
        }
    }

    /// The span of pass `p` on its edge ([`State::gap_spans`] of its gap with the pass itself
    /// left out), as two points from end `p` to end `q` of the edge. O(passes²) of the edge.
    pub fn pass_span(&self, p: PassId, both: u64) -> (Vec2, Vec2) {
        let e = self.passes[p].edge;
        let g = self.order_index(p);
        let mut sp = Vec::new();
        let it = self.item(p);
        self.gap_spans(e, it, both, Some(p), &mut sp);
        let [vp, vq] = self.proj.edges[e];
        let (a, b) = (self.proj.pos[vp], self.proj.pos[vq]);
        let len = (b - a).len().max(1.0);
        let (lo, hi) = sp[g];
        (super::funnel::edge_point(a, b, lo / len), super::funnel::edge_point(a, b, hi / len))
    }

    /// Length (nm) of wire `w` as the search prices it: with `taut_len`, the shortest path from
    /// terminal to terminal through the spans of its passes and the corners it turns at
    /// ([`State::pass_span`], [`super::pack::funnel`]); else the polyline through the evenly
    /// spaced pass points ([`State::polyline`]). O(passes · edge load²).
    pub fn wire_len(&self, w: WireId) -> f64 {
        if !self.taut_len {
            return self.polyline(w).windows(2).map(|x| (x[1] - x[0]).len()).sum();
        }
        self.taut_points(w).windows(2).map(|x| (x[1] - x[0]).len()).sum()
    }

    /// [`State::wire_len`] with `taut_len` of a path not inserted yet: `wire` (its terminals,
    /// net, width, clearance) through the gaps `path` of the triangles `tris` (one more), each
    /// gap's span as it is now ([`State::gap_spans`]). O(path · edge load²).
    pub fn path_len_taut(&self, wire: &Wire, path: &[(EdgeId, usize)], tris: &[TriId]) -> f64 {
        let pr = self.proj;
        let me = Item { net: wire.net, w: wire.w, s: wire.s };
        let (pa, pb) = (pr.pos[wire.a], pr.pos[wire.b]);
        let mut ports: Vec<(Vec2, Vec2)> = Vec::with_capacity(path.len() + 2);
        ports.push((pa, pa));
        let mut sp = Vec::new();
        for (k, &(e, g)) in path.iter().enumerate() {
            let (t1, t2) = (tris[k], tris[k + 1]);
            let both = pr.allowed(t1, wire.net).map_or(0, |m| m.0) & pr.allowed(t2, wire.net).map_or(0, |m| m.0);
            self.gap_spans(e, me, both, None, &mut sp);
            let [vp, vq] = pr.edges[e];
            let (a, b) = (pr.pos[vp], pr.pos[vq]);
            let len = (b - a).len().max(1.0);
            let (lo, hi) = sp[g.min(sp.len() - 1)];
            let (x, y) = (super::funnel::edge_point(a, b, lo / len), super::funnel::edge_point(a, b, hi / len));
            let t = pr.tris[t1];
            let c = (pr.pos[t[0]] + pr.pos[t[1]] + pr.pos[t[2]]) * (1.0 / 3.0);
            let left_is_q = (b - a).cross(c - a) > 0.0;
            ports.push(if left_is_q { (y, x) } else { (x, y) });
        }
        ports.push((pb, pb));
        super::pack::funnel(&ports).windows(2).map(|x| (x[1].0 - x[0].0).len()).sum()
    }

    /// The corners of the taut path of wire `w` ([`State::wire_len`] with `taut_len`): terminal,
    /// the span ends and turn corners it bends at, terminal.
    pub fn taut_points(&self, w: WireId) -> Vec<Vec2> {
        let pr = self.proj;
        let wi = &self.wires[w];
        let n = wi.passes.len();
        let pp = self.pass_ports(w);
        let mut ports: Vec<(Vec2, Vec2)> = Vec::with_capacity(n + wi.turns.len() + 2);
        let (pa, pb) = (pr.pos[wi.a], pr.pos[wi.b]);
        ports.push((pa, pa));
        let mut ti = 0;
        for (k, &port) in pp.iter().enumerate().take(n) {
            while ti < wi.turns.len() && wi.turns[ti].0 == k {
                let v = pr.pos[wi.turns[ti].1];
                ports.push((v, v));
                ti += 1;
            }
            ports.push(port);
        }
        while ti < wi.turns.len() && wi.turns[ti].0 == n {
            let v = pr.pos[wi.turns[ti].1];
            ports.push((v, v));
            ti += 1;
        }
        ports.push((pb, pb));
        super::pack::funnel(&ports).into_iter().map(|c| c.0).collect()
    }

    /// The span of each pass of `w` ([`State::pass_span`] on the layers both its triangles allow)
    /// as `(left, right)` seen coming from the triangle before the pass: the ports of
    /// [`State::taut_points`]' funnel, and the passage a pass can shift in (thick-layer M3 slack).
    /// O(passes · edge load²).
    pub fn pass_ports(&self, w: WireId) -> Vec<(Vec2, Vec2)> {
        let pr = self.proj;
        let wi = &self.wires[w];
        (0..wi.passes.len())
            .map(|k| {
                let p = wi.passes[k];
                let e = self.passes[p].edge;
                let (t1, t2) = (wi.tris[k], wi.tris[k + 1]);
                let both = pr.allowed(t1, wi.net).map_or(0, |m| m.0) & pr.allowed(t2, wi.net).map_or(0, |m| m.0);
                let (x, y) = self.pass_span(p, both);
                // Left and right as seen coming from the triangle of traversal `k`.
                let [vp, vq] = pr.edges[e];
                let t = pr.tris[t1];
                let c = (pr.pos[t[0]] + pr.pos[t[1]] + pr.pos[t[2]]) * (1.0 / 3.0);
                let left_is_q = (pr.pos[vq] - pr.pos[vp]).cross(c - pr.pos[vp]) > 0.0;
                if left_is_q { (y, x) } else { (x, y) }
            })
            .collect()
    }

    fn order_index(&self, p: PassId) -> usize {
        let e = self.passes[p].edge;
        self.edge_order[e].iter().position(|&x| x == p).expect("pass in its edge order")
    }

    /// Event query: space (nm, one layer) the passes through `e` that are restricted to the layers
    /// of `mask` need (the Leiserson-Maley term of the layer subset `mask`): a pass counts when
    /// the layers both its triangles allow its wire are all in `mask`.
    pub fn demand(&self, e: EdgeId, mask: LayerMask) -> f64 {
        let items: Vec<Item> = self.edge_order[e]
            .iter()
            .filter(|&&p| {
                let pa = &self.passes[p];
                let w = &self.wires[pa.wire];
                let Some(k) = w.passes.iter().position(|&x| x == p) else { return false };
                let (t1, t2) = (w.tris[k], w.tris[k + 1]);
                match (self.proj.allowed(t1, w.net), self.proj.allowed(t2, w.net)) {
                    (Some(a), Some(b)) => (a.0 & b.0) & !mask.0 == 0,
                    _ => false,
                }
            })
            .map(|&p| self.item(p))
            .collect();
        self.proj.edge_demand(e, &items)
    }

    /// Event query: room of edge `e` on layer `l` (see [`Projection::room_of`]).
    pub fn room(&self, e: EdgeId, l: usize) -> f64 {
        self.proj.room_of(e, l)
    }

    /// Event query: the passes that run between obstacles `o1` and `o2`, over all cut edges that
    /// join them, each edge in its order from `p` to `q`.
    pub fn passes_between(&self, o1: ObsId, o2: ObsId) -> Vec<PassId> {
        self.proj.edges_between(o1, o2).into_iter().flat_map(|e| self.edge_order[e].iter().copied()).collect()
    }

    /// Fraction along the edge (from `p`) of pass `p`, the passes spread evenly.
    pub fn pass_frac(&self, p: PassId) -> f64 {
        let n = self.edge_order[self.passes[p].edge].len();
        (self.order_index(p) + 1) as f64 / (n + 1) as f64
    }

    pub fn pass_point(&self, p: PassId) -> Vec2 {
        let [a, b] = self.proj.edges[self.passes[p].edge];
        let (pa, pb) = (self.proj.pos[a], self.proj.pos[b]);
        pa + (pb - pa) * self.pass_frac(p)
    }

    /// Boundary coordinates of pass `p` and of gap `g` (before inserting) on edge `e` of `t`.
    pub fn pass_bpos(&self, t: TriId, p: PassId) -> f64 {
        let e = self.passes[p].edge;
        let n = self.edge_order[e].len() as f64;
        let i = self.order_index(p) as f64;
        self.proj.bpos(t, e, (2.0 * i + 2.0) / (2.0 * n + 2.0))
    }

    pub fn gap_bpos(&self, t: TriId, e: EdgeId, g: usize) -> f64 {
        let n = self.edge_order[e].len() as f64;
        self.proj.bpos(t, e, (2.0 * g as f64 + 1.0) / (2.0 * n + 2.0))
    }

    /// Geometric point of gap `g` on edge `e` (the gaps spread evenly).
    pub fn gap_point(&self, e: EdgeId, g: usize) -> Vec2 {
        let [a, b] = self.proj.edges[e];
        let (pa, pb) = (self.proj.pos[a], self.proj.pos[b]);
        let n = self.edge_order[e].len();
        pa + (pb - pa) * ((g + 1) as f64 / (n + 2) as f64)
    }

    /// Boundary chord of traversal `k` of wire `w`.
    pub fn chord(&self, w: WireId, k: usize) -> (f64, f64) {
        let wi = &self.wires[w];
        let t = wi.tris[k];
        let n = wi.passes.len();
        let a = if k == 0 {
            self.proj.corner_pos(t, wi.a)
        } else {
            self.pass_bpos(t, wi.passes[k - 1])
        };
        let b = if k == n {
            self.proj.corner_pos(t, wi.b)
        } else {
            self.pass_bpos(t, wi.passes[k])
        };
        (a, b)
    }

    /// The chords of traversal `k`: entry -> corners the wire turns at -> exit.
    pub fn chords(&self, w: WireId, k: usize) -> Vec<(f64, f64)> {
        let wi = &self.wires[w];
        let (a, b) = self.chord(w, k);
        if wi.turns.is_empty() {
            return vec![(a, b)];
        }
        let t = wi.tris[k];
        let mut pts = vec![a];
        pts.extend(wi.turns.iter().filter(|x| x.0 == k).map(|x| self.proj.corner_pos(t, x.1)));
        pts.push(b);
        pts.windows(2).map(|p| (p[0], p[1])).collect()
    }

    /// Whether wire `w` can turn at corner `v` of its traversal `k` (a junction there, D5
    /// branching): `v` is a free or node vertex of that triangle, `w` has no turn in it yet, and
    /// the two new chords (entry -> `v` -> exit) cross no other traversal of the triangle more often
    /// than the old chord did (no new crossing). O(traversals of the triangle).
    pub fn junction_ok(&self, w: WireId, k: usize, v: VertId) -> bool {
        let wi = &self.wires[w];
        if k >= wi.tris.len() || wi.turns.iter().any(|x| x.0 == k) || v == wi.a || v == wi.b {
            return false;
        }
        let t = wi.tris[k];
        if !self.proj.tris[t].contains(&v) || !matches!(self.proj.vkind[v], VertKind::Free | VertKind::Node) {
            return false;
        }
        let (e1, e2) = self.chord(w, k);
        let c = self.proj.corner_pos(t, v);
        if (c - e1).abs() < 1e-9 || (c - e2).abs() < 1e-9 {
            return false;
        }
        for &(o, ok) in &self.tri_trav[t] {
            if o == w {
                continue;
            }
            for (b1, b2) in self.chords(o, ok) {
                let old = usize::from(interleave(e1, e2, b1, b2));
                let new = usize::from(interleave(e1, c, b1, b2)) + usize::from(interleave(c, e2, b1, b2));
                if new > old {
                    return false;
                }
            }
        }
        true
    }

    /// Make `w` turn at `v` in its traversal `k` ([`State::junction_ok`] must hold).
    pub fn add_turn(&mut self, w: WireId, k: usize, v: VertId) {
        let turns = &mut self.wires[w].turns;
        turns.push((k, v));
        turns.sort_by_key(|x| x.0);
    }

    /// Terminal, pass points, terminal.
    pub fn polyline(&self, w: WireId) -> Vec<Vec2> {
        let wi = &self.wires[w];
        let mut v = Vec::with_capacity(wi.passes.len() + 2);
        v.push(self.proj.pos[wi.a]);
        v.extend(wi.passes.iter().map(|&p| self.pass_point(p)));
        v.push(self.proj.pos[wi.b]);
        v
    }

    /// Crossings of `w` with other wires, in `w`'s traversal order (one per interleaving pair of
    /// chords).
    pub fn crossings(&self, w: WireId) -> Vec<Crossing> {
        let wi = &self.wires[w];
        let mut out = Vec::new();
        for (k, &t) in wi.tris.iter().enumerate() {
            let mine = self.chords(w, k);
            for &(o, ok) in &self.tri_trav[t] {
                if o == w {
                    continue;
                }
                let theirs = self.chords(o, ok);
                for (i, &(a1, a2)) in mine.iter().enumerate() {
                    for (j, &(b1, b2)) in theirs.iter().enumerate() {
                        if interleave(a1, a2, b1, b2) {
                            out.push(Crossing { k, other: o, other_k: ok, tri: t, sub: i, other_sub: j });
                        }
                    }
                }
            }
        }
        out
    }

    /// Different-net crossings in triangle `t`.
    pub fn tri_crossings(&self, t: TriId) -> usize {
        let tr = &self.tri_trav[t];
        let mut n = 0;
        for i in 0..tr.len() {
            let ca = self.chords(tr[i].0, tr[i].1);
            for j in i + 1..tr.len() {
                if self.wires[tr[i].0].net == self.wires[tr[j].0].net {
                    continue;
                }
                let cb = self.chords(tr[j].0, tr[j].1);
                n += ca.iter().flat_map(|&(a1, a2)| cb.iter().map(move |&(b1, b2)| interleave(a1, a2, b1, b2))).filter(|&x| x).count();
            }
        }
        n
    }

    /// Total different-net crossings.
    pub fn total_crossings(&self) -> usize {
        (0..self.tri_trav.len()).map(|t| self.tri_crossings(t)).sum()
    }

    /// Room of the roomiest single layer of edge `e` among those both triangles allow a wire of
    /// `net` (the `squeeze` factor asks how full one layer would be); `None` when a triangle is a
    /// wall or the edge is no cut.
    pub fn room_best_layer(&self, e: EdgeId, t1: TriId, t2: TriId, net: i32) -> Option<f64> {
        let (m1, m2) = (self.proj.allowed(t1, net)?, self.proj.allowed(t2, net)?);
        let m = m1.0 & m2.0;
        let r = (0..self.proj.n_layers).filter(|&l| (m >> l) & 1 == 1).map(|l| self.proj.room_for(e, l, net)).fold(f64::NEG_INFINITY, f64::max);
        (r.is_finite()).then_some(r)
    }

    /// By how much (nm) a single pass needing `alone` through edge `e` for a wire of `net` allowed
    /// on the layers of `mask` violates the copper-to-edge rule that the project set to ignore:
    /// it fits on some layer without the rule and on none with it. `None` when no rule is ignored
    /// there or the pass is fine. O(layers).
    pub fn ignored_violation(&self, e: EdgeId, mask: u64, net: i32, alone: f64) -> Option<f64> {
        let pr = self.proj;
        let extra = pr.edge_clear_ignored * pr.edges[e].iter().filter(|&&v| matches!(pr.vkind[v], VertKind::Edge)).count() as f64;
        if extra <= 0.0 {
            return None;
        }
        let rooms: Vec<f64> = (0..pr.n_layers).filter(|&l| (mask >> l) & 1 == 1).map(|l| pr.room_for(e, l, net)).collect();
        if rooms.iter().any(|&r| alone + extra <= r) || !rooms.iter().any(|&r| alone <= r) {
            return None;
        }
        Some(alone + extra - rooms.iter().cloned().filter(|&r| alone <= r).fold(0.0, f64::max))
    }

    /// The pads of other nets that have no wire yet and for which triangle `t` is the last free
    /// entry sector. The sectors of a pad are the triangles of its ring (triangles with a corner
    /// on the pad's outline, outside the pad); a sector is free when it is no wall and no stretch
    /// of another net than the pad's runs through it. A wire of `net` taking `t` leaves such a
    /// pad no way out without crossing it. O(corners x ring).
    pub fn blocked_pads(&self, t: TriId, net: i32) -> Vec<ObsId> {
        let pr = self.proj;
        let mut out = Vec::new();
        for &v in &pr.tris[t] {
            let VertKind::Outline(o) = pr.vkind[v] else { continue };
            let Some(pn) = pr.obstacles[o].net else { continue };
            let Some(cv) = self.centre[o] else { continue };
            if pn == net || self.ends[cv] > 0 || out.contains(&o) || pr.tri_obs[t].contains(&o) {
                continue;
            }
            let free = |x: TriId| pr.allowed(x, pn).is_some() && self.tri_trav[x].iter().all(|&(w, _)| self.wires[w].net == pn);
            if free(t) && self.ring[o].iter().filter(|&&x| free(x)).count() == 1 {
                out.push(o);
            }
        }
        out
    }

    /// Insert `wire` (its `passes`, `tris` and `alive` are filled here) along `path`: the gaps
    /// `(edge, g)` in the edge orders before this insert, and the traversed triangles.
    pub fn insert(&mut self, mut wire: Wire, path: &[(EdgeId, usize)], tris: Vec<TriId>) -> WireId {
        assert_eq!(tris.len(), path.len() + 1, "one more triangle than passes");
        let id = self.wires.len();
        wire.passes.clear();
        for (j, &(e, g)) in path.iter().enumerate() {
            // Earlier passes of this wire on the same edge shift the gap.
            let shift = path[..j].iter().filter(|&&(e0, g0)| e0 == e && g0 <= g).count();
            let pid = self.passes.len();
            self.passes.push(Pass { wire: id, edge: e });
            self.pass_w.push(wire.w);
            self.pass_d.push(0.0);
            let at = (g + shift).min(self.edge_order[e].len());
            self.edge_order[e].insert(at, pid);
            wire.passes.push(pid);
        }
        for (k, &t) in tris.iter().enumerate() {
            self.tri_trav[t].push((id, k));
        }
        wire.tris = tris;
        wire.alive = true;
        self.ends[wire.a] += 1;
        self.ends[wire.b] += 1;
        self.wires.push(wire);
        self.refit_around(id);
        id
    }

    /// Load complete wires at once (the hand topology of R0): per wire its passes as
    /// `(edge, position along the edge from p, 0..1)` and its triangles. The per-edge order is
    /// taken from the positions (ties: load order), so no gap search is needed.
    pub fn load_all(&mut self, items: Vec<LoadItem>) {
        let mut at: Vec<Vec<(f64, PassId)>> = vec![Vec::new(); self.edge_order.len()];
        for (mut wire, passes, tris) in items {
            assert_eq!(tris.len(), passes.len() + 1, "one more triangle than passes");
            let id = self.wires.len();
            wire.passes.clear();
            for &(e, u) in &passes {
                let pid = self.passes.len();
                self.passes.push(Pass { wire: id, edge: e });
                self.pass_w.push(wire.w);
                self.pass_d.push(0.0);
                at[e].push((u, pid));
                    wire.passes.push(pid);
            }
            for (k, &t) in tris.iter().enumerate() {
                self.tri_trav[t].push((id, k));
            }
            wire.tris = tris;
            wire.alive = true;
            self.ends[wire.a] += 1;
            self.ends[wire.b] += 1;
            self.wires.push(wire);
        }
        for (e, v) in at.iter_mut().enumerate() {
            v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            self.edge_order[e].extend(v.iter().map(|x| x.1));
        }
    }

    pub fn remove(&mut self, w: WireId) {
        // Debug (`TOPO_HDDBG`): the neighbours before the removal (the edges are still known after it).
        let before = hd_dbg().filter(|_| !self.floors.is_empty()).map(|_| {
            let mut ws: Vec<WireId> = self.wires[w].passes.iter().flat_map(|&p| self.edge_order[self.passes[p].edge].iter().map(|&q| self.passes[q].wire)).filter(|&x| x != w).collect();
            ws.sort_unstable();
            ws.dedup();
            ws.into_iter().map(|x| (x, self.necked_count(x))).collect::<Vec<_>>()
        });
        self.remove_quiet(w);
        // The wires that shared an edge with it may widen again.
        if !self.floors.is_empty() {
            let mut ws: Vec<WireId> = self.wires[w].passes.iter().flat_map(|&p| self.edge_order[self.passes[p].edge].iter().map(|&q| self.passes[q].wire)).collect();
            ws.sort_unstable();
            ws.dedup();
            for x in ws {
                if self.wires[x].alive {
                    self.refit_wire(x);
                }
            }
        }
        if let Some(b) = before {
            self.hd_report("remove", w, &b);
        }
    }

    /// [`State::remove`] without refitting the widths of the wires around it.
    fn remove_quiet(&mut self, w: WireId) {
        for &p in &self.wires[w].passes {
            let e = self.passes[p].edge;
            self.edge_order[e].retain(|&x| x != p);
        }
        for &t in &self.wires[w].tris {
            self.tri_trav[t].retain(|&(x, _)| x != w);
        }
        if self.wires[w].alive {
            let (a, b) = (self.wires[w].a, self.wires[w].b);
            self.ends[a] -= 1;
            self.ends[b] -= 1;
        }
        self.wires[w].alive = false;
    }

    /// Take the alive wire `w` out of the edge orders and triangles but keep its record (pass ids,
    /// triangles): returns its path as `(edge, gap)` in the form [`State::insert`] takes, the gap
    /// counting only the other wires' passes. [`State::reattach`] puts it back (on the same or on
    /// changed gaps of the same edges). O(passes x edge load).
    pub fn detach(&mut self, w: WireId) -> Vec<(EdgeId, usize)> {
        let path: Vec<(EdgeId, usize)> = self.wires[w]
            .passes
            .iter()
            .map(|&p| {
                let e = self.passes[p].edge;
                let g = self.edge_order[e].iter().take_while(|&&x| x != p).filter(|&&x| self.passes[x].wire != w).count();
                (e, g)
            })
            .collect();
        self.remove(w);
        path
    }

    /// Debug read-only probes (`TOPO_LOOPDBG`'s per-factor prices): everything [`State::detach`] +
    /// [`State::reattach`] of `w` changes beyond the wire itself, kept so
    /// [`State::restore_around`] puts it back bit for bit: the order of the traversals in its
    /// triangles and the pass widths (the order of the passes on the edges is restored by
    /// `reattach` itself: it re-inserts at the gaps `detach` counted) (the refits of
    /// `remove` / `reattach` take the neck floors from the layering of the moment, not from the one
    /// they were laid under). O(passes of the wires + their edge loads).
    pub fn snap_around(&self, w: WireId) -> AroundSnap {
        let mut tris = self.wires[w].tris.clone();
        tris.sort_unstable();
        tris.dedup();
        AroundSnap {
            tri_trav: tris.into_iter().map(|t| (t, self.tri_trav[t].clone())).collect(),
            pass_w: self.pass_w.clone(),
            pass_d: self.pass_d.clone(),
        }
    }

    /// Read-only probe of the alive wire `w` with it taken out (a debug price of the wire where it
    /// lies): `f` sees the state without `w`, its own copy and its path; afterwards the state is
    /// exactly as it was ([`State::snap_around`]). O(state of the wire's edges + pass widths).
    pub fn probe_detached<R>(&mut self, w: WireId, f: impl FnOnce(&State, &Wire, &[(EdgeId, usize)]) -> R) -> R {
        let snap = self.snap_around(w);
        let path = self.detach(w);
        let wire = self.wires[w].clone();
        let r = f(self, &wire, &path);
        self.reattach(w, &path);
        self.restore_around(snap);
        r
    }

    /// [`State::snap_around`]'s state back (after a detach + reattach of the same wire).
    pub fn restore_around(&mut self, s: AroundSnap) {
        for (t, v) in s.tri_trav {
            self.tri_trav[t] = v;
        }
        self.pass_w = s.pass_w;
        self.pass_d = s.pass_d;
    }

    /// Put the detached wire `w` back along `path` (gaps as in [`State::insert`], one per pass of
    /// `w`, on its own edges): same id, same pass ids, same triangles. O(passes x edge load).
    pub fn reattach(&mut self, w: WireId, path: &[(EdgeId, usize)]) {
        assert!(!self.wires[w].alive, "reattach of a wire that is in place");
        let passes = self.wires[w].passes.clone();
        assert_eq!(passes.len(), path.len(), "one gap per pass");
        for (j, &(e, g)) in path.iter().enumerate() {
            debug_assert_eq!(self.passes[passes[j]].edge, e, "reattach on the wire's own edges");
            let shift = path[..j].iter().filter(|&&(e0, g0)| e0 == e && g0 <= g).count();
            let at = (g + shift).min(self.edge_order[e].len());
            self.edge_order[e].insert(at, passes[j]);
        }
        for k in 0..self.wires[w].tris.len() {
            let t = self.wires[w].tris[k];
            self.tri_trav[t].push((w, k));
        }
        let (a, b) = (self.wires[w].a, self.wires[w].b);
        self.ends[a] += 1;
        self.ends[b] += 1;
        self.wires[w].alive = true;
        self.refit_around(w);
    }

    /// The passes of `a` and `b` between two of their crossings, paired edge by edge, when
    /// both run through the same edges (the bigon holds no obstacle); `None` otherwise.
    pub fn double_stretch(
        &self,
        a: WireId,
        (ka1, ka2): (usize, usize),
        b: WireId,
        (kb1, kb2): (usize, usize),
    ) -> Option<Vec<(PassId, PassId)>> {
        if ka2 <= ka1 {
            return None;
        }
        let pa = &self.wires[a].passes[ka1..ka2];
        let (lo, hi) = (kb1.min(kb2), kb1.max(kb2));
        let mut pb: Vec<PassId> = self.wires[b].passes[lo..hi].to_vec();
        if kb1 > kb2 {
            pb.reverse();
        }
        if pa.len() != pb.len()
            || pa.iter().zip(&pb).any(|(&x, &y)| self.passes[x].edge != self.passes[y].edge)
        {
            return None;
        }
        Some(pa.iter().copied().zip(pb).collect())
    }

    /// Swap the positions of paired passes (self-inverse): removes a double crossing when the
    /// pairs come from [`State::double_stretch`].
    pub fn uncross_double(&mut self, pairs: &[(PassId, PassId)]) {
        for &(x, y) in pairs {
            let e = self.passes[x].edge;
            let ix = self.order_index(x);
            let iy = self.order_index(y);
            self.edge_order[e].swap(ix, iy);
        }
    }

    /// Invariants: each live wire's passes form a connected triangle strip from `a` to `b`,
    /// and the edge orders agree with the wires' pass lists.
    pub fn check(&self) -> Result<(), String> {
        let pr = self.proj;
        for (w, wi) in self.wires.iter().enumerate() {
            if !wi.alive {
                continue;
            }
            let n = wi.passes.len();
            if wi.tris.len() != n + 1 {
                return Err(format!("wire {w}: {} tris for {n} passes", wi.tris.len()));
            }
            if !pr.tris[wi.tris[0]].contains(&wi.a) || !pr.tris[wi.tris[n]].contains(&wi.b) {
                return Err(format!("wire {w}: terminal triangles do not hold the terminals"));
            }
            for (k, &p) in wi.passes.iter().enumerate() {
                let e = self.passes[p].edge;
                if self.passes[p].wire != w {
                    return Err(format!("wire {w}: pass {p} owned by another wire"));
                }
                if pr.across(e, wi.tris[k]) != Some(wi.tris[k + 1]) {
                    return Err(format!("wire {w}: pass {k} breaks the triangle strip"));
                }
                if !self.edge_order[e].contains(&p) {
                    return Err(format!("wire {w}: pass {p} missing from edge {e}"));
                }
            }
        }
        for (e, ord) in self.edge_order.iter().enumerate() {
            for &p in ord {
                let wi = &self.wires[self.passes[p].wire];
                if !wi.alive || self.passes[p].edge != e || !wi.passes.contains(&p) {
                    return Err(format!("edge {e}: stale pass {p}"));
                }
            }
        }
        Ok(())
    }
}

/// Distance between the segments `a-b` and `c-d` with the nearest points on each (0 and an
/// endpoint when they cross).
fn seg_seg_closest(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> (f64, Vec2, Vec2) {
    let pt = |p: Vec2, u: Vec2, v: Vec2| {
        let e = v - u;
        let l2 = e.len2();
        let t = if l2 > 0.0 { ((p - u).dot(e) / l2).clamp(0.0, 1.0) } else { 0.0 };
        u + e * t
    };
    if interleave_seg(a, b, c, d) {
        return (0.0, a, a);
    }
    let cands = [(a, pt(a, c, d)), (b, pt(b, c, d)), (pt(c, a, b), c), (pt(d, a, b), d)];
    let (x, y) = cands.into_iter().min_by(|m, n| (m.0 - m.1).len().total_cmp(&(n.0 - n.1).len())).unwrap();
    ((x - y).len(), x, y)
}

/// Distance between the segments `a-b` and `c-d`.
fn seg_seg_dist(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> f64 {
    let pt = |p: Vec2, u: Vec2, v: Vec2| {
        let e = v - u;
        let l2 = e.len2();
        let t = if l2 > 0.0 { ((p - u).dot(e) / l2).clamp(0.0, 1.0) } else { 0.0 };
        (u + e * t - p).len()
    };
    if interleave_seg(a, b, c, d) {
        return 0.0;
    }
    pt(a, c, d).min(pt(b, c, d)).min(pt(c, a, b)).min(pt(d, a, b))
}

/// Whether the segments `a-b` and `c-d` cross properly.
fn interleave_seg(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let o = |p: Vec2, q: Vec2, r: Vec2| (q - p).cross(r - p);
    let (d1, d2, d3, d4) = (o(c, d, a), o(c, d, b), o(a, b, c), o(a, b, d));
    (d1 > 0.0) != (d2 > 0.0) && (d3 > 0.0) != (d4 > 0.0) && d1 != 0.0 && d2 != 0.0 && d3 != 0.0 && d4 != 0.0
}

/// `TOPO_HDDBG` (debug, read once): the net codes whose neck changes are printed (empty = all).
fn hd_dbg() -> Option<&'static std::collections::BTreeSet<i32>> {
    static V: std::sync::OnceLock<Option<std::collections::BTreeSet<i32>>> = std::sync::OnceLock::new();
    V.get_or_init(|| std::env::var("TOPO_HDDBG").ok().map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect())).as_ref()
}
