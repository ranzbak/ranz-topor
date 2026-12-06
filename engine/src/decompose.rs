//! Net decomposition (12 §1): copper clusters, MST connections, scope and routing order.
//!
//! Per net the pads, vias, kept copper items and pours are joined into clusters (union-find
//! over contact). The connections to route are the minimum spanning tree over the clusters
//! the scope selects, attached at the closest ports (pad / via centres, kept item ends).
//! Everything is built from sorted vectors and `BTreeMap`s: the output is deterministic.

use crate::geom::{
    copper_gap, copper_gap_skeleton, dequantise, dist_prim_skeleton, point_arc, point_seg, Prim,
    Seg, Skeleton, Track, Vec2,
};
use crate::check::point_in_poly;
use crate::model::{via_layers, BoardModel, Options, Pad, PadRef, Pour, Pt};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum TermKind {
    /// Index into `model.pads`.
    Pad(usize),
    /// Index into `model.vias`.
    Via(usize),
    /// End of hand copper (a junction), kept item uuid.
    Copper(String),
    /// Free end of a half-drawn track, kept item uuid, and the unit travel direction at the end
    /// (math frame) the new copper must continue (`Options::dangling_ends == "continue"`).
    Dangling(String, Option<[f64; 2]>),
    /// Pour-completion target: index into `model.pours`.
    Pour(usize),
    /// A branch point of the net's tree on a routed wire (D5 branching, topological core): the
    /// connection ends on its own net's copper at `TermRef.at`, not at a pad.
    Junction,
}

fn ser_vec2<S: serde::Serializer>(v: &Vec2, s: S) -> Result<S::Ok, S::Error> {
    [v.x, v.y].serialize(s)
}

#[derive(Clone, Debug, Serialize)]
pub struct TermRef {
    pub kind: TermKind,
    /// `"U1.3"` for a pad, the uuid for a via / kept item.
    pub label: String,
    /// Math frame, nm. For a pour: the nearest point of its fill outline.
    #[serde(serialize_with = "ser_vec2")]
    pub at: Vec2,
    /// Routable copper layers (sorted, a subset of the `layers` given to `decompose`) the
    /// terminal has copper on; for a pour its routable fill layers, or its plane fill layers
    /// when it has none on a routable layer (`Options.plane_vias`).
    pub layers: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct Connection {
    pub id: usize,
    pub net: i32,
    pub width: i64,
    pub clearance: i64,
    /// Priority tier (12 §3.1): 2 when wider than the default width, else 3.
    pub tier: u8,
    pub from: TermRef,
    pub to: TermRef,
    pub est_len: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct NetInfo {
    pub net: i32,
    pub name: String,
    pub pads: usize,
    pub clusters: usize,
    pub pour_served: bool,
    /// Do-not-touch net (`Options.exclude_nets`): no connections.
    pub excluded: bool,
    pub in_scope: bool,
    /// Ids into `Decomposition.connections`.
    pub connections: Vec<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct Decomposition {
    pub connections: Vec<Connection>,
    pub nets: Vec<NetInfo>,
    /// In-scope nets that yield no connection although a terminal was selected: `(net, reason)`.
    pub skipped: Vec<(i32, String)>,
    /// Model problems found while decomposing (e.g. a pour without fill outline).
    pub warnings: Vec<String>,
    /// Per connection id: the copper clusters `(from, to)` it joins, as run-unique cluster ids
    /// (a pour target: the cluster holding the pour). The same-net Steiner attachment (A5) joins
    /// a connection only onto copper of the cluster component on its far side.
    pub conn_clusters: Vec<(usize, usize)>,
    /// Kept item index (into `model.kept`) -> run-unique cluster id of its copper cluster.
    pub kept_cluster: BTreeMap<usize, usize>,
    /// Pad index (into `model.pads`) / via index (into `model.vias`) -> run-unique cluster id.
    pub pad_cluster: BTreeMap<usize, usize>,
    pub via_cluster: BTreeMap<usize, usize>,
    /// Per connection id: rank inside its net by `est_len` ascending, ties by id (M4-D3 net
    /// ordering: short spokes first; identical to the shorter-first rule of [`order`] within a
    /// net, so the routing order is unchanged). O(p log p) per net.
    pub net_rank: Vec<usize>,
}

struct Dsu(Vec<usize>);

impl Dsu {
    fn new(n: usize) -> Dsu {
        Dsu((0..n).collect())
    }
    fn find(&mut self, mut x: usize) -> usize {
        while self.0[x] != x {
            self.0[x] = self.0[self.0[x]];
            x = self.0[x];
        }
        x
    }
    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        // Keep the lower index as the root so cluster order follows node order.
        if a < b {
            self.0[b] = a;
        } else if b < a {
            self.0[a] = b;
        }
    }
}

/// Port of a cluster: a place a connection may attach.
#[derive(Clone, Debug)]
struct Port {
    kind: PortKind,
    at: Vec2,
}

#[derive(Clone, Debug)]
enum PortKind {
    Pad(usize),
    Via(usize),
    Kept(usize),
}

struct Cluster {
    /// Usable pours (indices into `model.pours`) joined into this cluster.
    pours: Vec<usize>,
    ports: Vec<Port>,
    has_terminal: bool,
    selected: bool,
}

fn point_prim(p: Vec2, prim: &Prim) -> f64 {
    match prim {
        Prim::Seg(s) => point_seg(p, s),
        Prim::Arc(a) => point_arc(p, a),
    }
}

/// Distance from `p` to the closed ring `poly` and the nearest ring point; `(0, p)` inside.
/// O(P) in the ring size.
fn point_to_poly(p: Vec2, poly: &[Vec2]) -> (f64, Vec2) {
    if poly.len() < 3 {
        return (f64::INFINITY, p);
    }
    if point_in_poly(p, poly) {
        return (0.0, p);
    }
    let mut best = (f64::INFINITY, p);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let ab = b - a;
        let l2 = ab.x * ab.x + ab.y * ab.y;
        let t = if l2 > 0.0 {
            (((p.x - a.x) * ab.x + (p.y - a.y) * ab.y) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q = Vec2 {
            x: a.x + t * ab.x,
            y: a.y + t * ab.y,
        };
        let d = (p - q).len();
        if d < best.0 {
            best = (d, q);
        }
    }
    best
}

/// Scope resolution: which pads and vias are selected terminals.
struct Selector<'a> {
    model: &'a BoardModel,
    opts: &'a Options,
    /// Scope area converted to the math frame (the options are in the KiCad frame).
    area: Option<Vec<Vec2>>,
}

impl<'a> Selector<'a> {
    fn new(model: &'a BoardModel, opts: &'a Options) -> Self {
        let area = opts.scope.area.as_ref().map(|a| {
            a.iter()
                .map(|p: &Pt| Vec2 {
                    x: p.x as f64,
                    y: -(p.y as f64),
                })
                .collect()
        });
        Selector { model, opts, area }
    }

    fn net_selected(&self, net: i32) -> bool {
        let sc = &self.opts.scope;
        if sc.is_whole_board() {
            return true;
        }
        if !sc.nets.is_empty() {
            let name = self
                .model
                .nets
                .iter()
                .find(|n| n.code == net)
                .map(|n| n.name.as_str());
            if name.is_some_and(|n| sc.nets.iter().any(|s| s == n)) {
                return true;
            }
        }
        if !sc.netclasses.is_empty() {
            let class = &self.model.rules.net_rule(net).netclass;
            if class
                .split(',')
                .any(|c| sc.netclasses.iter().any(|s| s == c.trim()))
            {
                return true;
            }
        }
        false
    }

    fn in_area(&self, p: Vec2) -> bool {
        self.area.as_ref().is_some_and(|a| point_in_poly(p, a))
    }

    fn pad(&self, p: &Pad) -> bool {
        let sc = &self.opts.scope;
        sc.is_whole_board()
            || sc.selects_pad(p)
            || self.net_selected(p.net)
            || self.in_area(p.center.to_vec2())
    }

    fn via(&self, net: i32, at: Vec2, uuid: &str) -> bool {
        self.opts.scope.is_whole_board()
            || self.net_selected(net)
            || self.in_area(at)
            || self.opts.scope.vias.iter().any(|u| u == uuid)
    }
}

pub fn parse_pour_pad(s: &str) -> Option<PadRef> {
    PadRef::try_from(s.to_string()).ok()
}

fn bbox_overlap(a: &crate::geom::Aabb, b: &crate::geom::Aabb, pad: f64) -> bool {
    a.min.x - pad <= b.max.x
        && b.min.x - pad <= a.max.x
        && a.min.y - pad <= b.max.y
        && b.min.y - pad <= a.max.y
}

/// Pad, via and kept-item indices of one net.
type NetItems = (Vec<usize>, Vec<usize>, Vec<usize>);

/// Decompose every net into the connections still to route; `layers` = routable copper layers
/// (sorted). In a net with a pour every cluster without the pour gets one connection to it
/// (pour completion, 12 §1), otherwise the clusters are joined by an MST.
/// O(pads^2) per net for the MST ports plus O(P) per cluster port for the pour distance; the
/// option lookups (`net_priority`, `exclude_nets`, `pour_served`) add O(log N + |exclude_nets|)
/// per net.
pub fn decompose(model: &BoardModel, opts: &Options, layers: &[u32]) -> Decomposition {
    decompose_with(model, opts, layers, &BTreeSet::new(), &BTreeSet::new())
}

/// pour-pads (`[planes] fanout`): the mode in effect on `model`. `auto` = `all` with 4+ copper
/// layers, else `never` (user 2026-12-06, vfy F6: no fan-out vias on 2 copper layers until
/// root-causes action 9 prices fan-out blocking; esp and wiccon-2023 got knock-on DRC from them).
pub fn fanout_mode(model: &BoardModel, opts: &Options) -> crate::model::Fanout {
    use crate::model::Fanout;
    match opts.plane_fanout {
        Fanout::Auto if model.layers.len() >= 4 => Fanout::All,
        Fanout::Auto => Fanout::Never,
        f => f,
    }
}

/// pour-pads (`[planes] fanout`, user 2026-12-05): whether pad `pi` gets its own pad-to-pour
/// connection (a fan-out stub + via) although the fill of its net's pour joins it, under
/// [`fanout_mode`]. Only a pad with
/// a fill of a same-net pour below it, on a layer the pad has no copper on and covering the pad's
/// centre, so the via lands in it; `at_risk` also needs the
/// pad to be at risk (lead 2026-12-06): a pin row (a footprint of 3+ pads with a foreign-net pad of
/// it closer than one via diameter + 2 clearances), or foreign-net pads of other parts within that
/// reach on both sides. A 2-pad part's own other pad does not count. A pad flanked by the two pins
/// of one diff pair (P and N on opposite sides, within that reach) gets none (lead 2026-12-05).
/// O(pours x fill vertices + pads).
pub fn fanout_pad(model: &BoardModel, opts: &Options, pi: usize) -> bool {
    use crate::model::Fanout;
    let p = &model.pads[pi];
    let mode = fanout_mode(model, opts);
    if mode == Fanout::Never {
        return false;
    }
    let c = p.center.to_vec2();
    let below = model.pours.iter().filter(|z| z.net == p.net).any(|z| z.fills.iter().any(|f| !p.layers.contains(&f.layer) && crate::topo::planes::in_fill_on(z, Some(f.layer), c, 0.0)));
    if !below {
        return false;
    }
    let d = crate::vias::via_sizes(&model.rules, p.net, opts).first().map_or(0, |s| s.d) as f64;
    let reach = d + 2.0 * model.rules.clearance_of(p.net) as f64;
    // foreign pads of its footprint within one via + 2 clearances (a pin row)
    let near: Vec<&Pad> = if p.ref_.is_empty() {
        Vec::new()
    } else {
        model.pads.iter().filter(|q| q.net != p.net && q.ref_ == p.ref_ && p.layers.iter().any(|&l| q.layers.contains(&l) && skeleton_gap(&model.skeleton(p, l), &model.skeleton(q, l)) <= reach)).collect()
    };
    // Flanked by the two pins of one diff pair (on opposite sides): no fan-out. The pair passes on
    // both sides, its via would block it (qm U3); the user's rule for this place (2026-11-11: the
    // smallest Board Setup via, its own, at the inner tip) waits for the diff-pair work.
    let side = |q: &Pad| q.center.to_vec2() - c;
    let flanked = model.rules.diff_pairs.iter().any(|dp| {
        near.iter().filter(|q| q.net == dp.p).any(|a| near.iter().filter(|q| q.net == dp.n).any(|b| side(a).dot(side(b)) < 0.0))
    });
    !flanked && (mode == Fanout::All || at_risk(model, p, &near, reach))
}

/// pour-pads `at_risk` (lead 2026-12-06): pad `p` sits in a pin row (its footprint has 3+ pads and
/// `near`, its foreign-net pads within `reach`, is not empty) or between foreign-net pads of other
/// parts within `reach` on opposite sides. shortcut: `gap <= reach` is a cutoff (graded-factors
/// rule); the smoothstep price over [reach - clr, reach + clr] waits for action 9's fan-out
/// pricing (docs/dev/design/pour-pads.md). O(pads).
fn at_risk(model: &BoardModel, p: &Pad, near: &[&Pad], reach: f64) -> bool {
    if !near.is_empty() && model.pads.iter().filter(|q| q.ref_ == p.ref_).count() >= 3 {
        return true;
    }
    let (c, r) = pad_reach(model, p);
    let others: Vec<Vec2> = model
        .pads
        .iter()
        .filter(|q| q.net != p.net && (p.ref_.is_empty() || q.ref_ != p.ref_))
        .filter(|q| {
            let (qc, qr) = pad_reach(model, q);
            (qc - c).len() <= r + qr + reach && p.layers.iter().any(|&l| q.layers.contains(&l) && skeleton_gap(&model.skeleton(p, l), &model.skeleton(q, l)) <= reach)
        })
        .map(|q| q.center.to_vec2() - c)
        .collect();
    others.iter().any(|a| others.iter().any(|b| a.dot(*b) < 0.0))
}

/// [`decompose`] where the pads in `signal_pads` (model pad indices) do not join their net's pour
/// by a plane stub: their clusters are joined to the net's other copper (the pour's pads and the
/// other such clusters) by signal connections instead (D6b: a pad no stub via inside the pour's
/// fill can serve, e.g. qmtech 1V8 pads outside a small local F.Cu pour). The pads in `pour_kept`
/// join their pour by its fill although `[planes] fanout` names them (pour-pads: the plane stage
/// found no via site and no track for them; their spokes join them, user 2026-12-05).
pub fn decompose_with(model: &BoardModel, opts: &Options, layers: &[u32], signal_pads: &BTreeSet<usize>, pour_kept: &BTreeSet<usize>) -> Decomposition {
    let sel = Selector::new(model, opts);
    let all_layers = model.all_layer_ids();

    let mut by_net: BTreeMap<i32, NetItems> = BTreeMap::new();
    for (i, p) in model.pads.iter().enumerate() {
        if p.net != 0 {
            by_net.entry(p.net).or_default().0.push(i);
        }
    }
    for (i, v) in model.vias.iter().enumerate() {
        if v.net != 0 {
            by_net.entry(v.net).or_default().1.push(i);
        }
    }
    for (i, k) in model.kept.iter().enumerate() {
        if k.net != 0 {
            by_net.entry(k.net).or_default().2.push(i);
        }
    }
    let kept_prims: Vec<Prim> = model.kept.iter().map(|k| dequantise(&k.prim)).collect();
    let kept_boxes: Vec<_> = kept_prims.iter().map(|p| p.bbox()).collect();

    let mut out = Decomposition::default();
    let name_of = |net: i32| -> String {
        model
            .nets
            .iter()
            .find(|n| n.code == net)
            .map(|n| n.name.clone())
            .unwrap_or_default()
    };
    let mut cl_base = 0usize;
    for (&net, (pads, vias, kept)) in &by_net {
        if pads.is_empty() {
            continue; // no terminal: nothing to connect
        }
        let net_name = name_of(net);
        if opts.exclude_nets.contains(&net_name) {
            out.nets.push(NetInfo {
                net,
                name: net_name,
                pads: pads.len(),
                clusters: 0,
                pour_served: false,
                excluded: true,
                in_scope: false,
                connections: Vec::new(),
            });
            continue;
        }
        let force_pour = opts.pour_served.get(&net_name).copied();
        let (np, nv, nk) = (pads.len(), vias.len(), kept.len());
        // `pour_served = false`: the pour is not used to join pads (signal net).
        let pours: Vec<(usize, &Pour)> = model
            .pours
            .iter()
            .enumerate()
            .filter(|(_, z)| z.net == net && force_pour != Some(false))
            .collect();
        let npz = pours.len();
        // Local node ids: pads, vias, kept items.
        let mut dsu = Dsu::new(np + nv + nk + npz);
        let track = |ki: usize| Track {
            prim: kept_prims[ki],
            w: model.kept[ki].width as f64,
        };

        // Same-net pads whose copper touches on a common layer are one cluster (KiCad connects
        // overlapping pads: the USB-C VBUS / GND pad pairs A4 + B9, A1 + B12). O(np²) per net
        // with a bounding-radius prefilter.
        for (a, &pi) in pads.iter().enumerate() {
            let pa = &model.pads[pi];
            let (ca, ra) = pad_reach(model, pa);
            for (b, &pj) in pads.iter().enumerate().skip(a + 1) {
                let pb = &model.pads[pj];
                let (cb, rb) = pad_reach(model, pb);
                if (ca - cb).len() > ra + rb {
                    continue;
                }
                let touch = pa.layers.iter().filter(|l| pb.layers.contains(l)).any(|&l| {
                    skeleton_gap(&model.skeleton(pa, l), &model.skeleton(pb, l)) <= 0.0
                });
                if touch {
                    dsu.union(a, b);
                }
            }
        }
        for (a, &pi) in pads.iter().enumerate() {
            let pad = &model.pads[pi];
            for (c, &ki) in kept.iter().enumerate() {
                let k = &model.kept[ki];
                if !pad.layers.contains(&k.layer) {
                    continue;
                }
                let sk = model.skeleton(pad, k.layer);
                if copper_gap_skeleton(&track(ki), &sk) <= 0.0 {
                    dsu.union(a, np + nv + c);
                }
            }
            for (b, &vi) in vias.iter().enumerate() {
                let v = &model.vias[vi];
                let vl = via_layers(&v.layers, &all_layers);
                let Some(&l) = vl.iter().find(|l| pad.layers.contains(l)) else {
                    continue;
                };
                let at = v.at.to_vec2();
                let dot = Prim::Seg(Seg { a: at, b: at });
                if dist_prim_skeleton(&dot, &model.skeleton(pad, l)) - 0.5 * v.d as f64 <= 0.0 {
                    dsu.union(a, np + b);
                }
            }
        }
        for (b, &vi) in vias.iter().enumerate() {
            let v = &model.vias[vi];
            let vl = via_layers(&v.layers, &all_layers);
            let at = v.at.to_vec2();
            for (c, &ki) in kept.iter().enumerate() {
                if vl.contains(&model.kept[ki].layer)
                    && point_prim(at, &kept_prims[ki]) <= 0.5 * v.d as f64
                {
                    dsu.union(np + b, np + nv + c);
                }
            }
        }
        for (c, &ki) in kept.iter().enumerate() {
            for (d, &kj) in kept.iter().enumerate().skip(c + 1) {
                if model.kept[ki].layer != model.kept[kj].layer {
                    continue;
                }
                let pad_w = 0.5 * (model.kept[ki].width + model.kept[kj].width) as f64;
                if !bbox_overlap(&kept_boxes[ki], &kept_boxes[kj], pad_w) {
                    continue;
                }
                if copper_gap(&track(ki), &track(kj)) <= 0.0 {
                    dsu.union(np + nv + c, np + nv + d);
                }
            }
        }
        // Pours join the pads and vias they list that have copper on one of the pour's layers
        // (a pour is a node of its own). pour-pad-join: a label `REF.NUM` names every pad of that
        // reference and number; a footprint can have several (connector shields `SH`, mounting
        // pads `MP`), each its own terminal. One such pad is joined by its label; of several, the
        // fill decides (the pour check's KiCad spoke rule, `pourcheck::pour_joined_pads`): a pad
        // this pour reaches (joined to one of its own islands, also when the pour is not in the
        // net's main component) is joined to it, one it does not reach keeps its connection. (The
        // first match alone left the others out: phantom pad-to-pour connections on a complete
        // board.)
        let named = |r: &PadRef, z: &Pour| -> Vec<usize> {
            (0..np)
                .filter(|&a| {
                    let p = &model.pads[pads[a]];
                    p.ref_ == r.ref_ && p.number == r.number && p.layers.iter().any(|l| z.layers.contains(l))
                })
                .collect()
        };
        let shared_label = pours.iter().any(|(_, z)| z.pads.iter().any(|s| parse_pour_pad(s).is_some_and(|r| named(&r, z).len() > 1)));
        let joined = shared_label.then(|| crate::pourcheck::pour_joined_pads(model, &BTreeSet::from([net])));
        for (zn, (zi, z)) in pours.iter().enumerate() {
            let pn = np + nv + nk + zn;
            for s in &z.pads {
                let Some(r) = parse_pour_pad(s) else { continue };
                // pour-pads: a fan-out pad keeps its own connection to the pour (its stub + via)
                let fan = |a: usize| !pour_kept.contains(&pads[a]) && fanout_pad(model, opts, pads[a]);
                match named(&r, z).as_slice() {
                    [] => {}
                    [a] if fan(*a) => {}
                    [a] => dsu.union(*a, pn),
                    many => {
                        let reached = joined.as_ref().and_then(|j| j.get(zi));
                        for &a in many {
                            if reached.is_some_and(|v| v.contains(&pads[a])) && !fan(a) {
                                dsu.union(a, pn);
                            }
                        }
                    }
                }
            }
            for u in &z.vias {
                if let Some(b) = vias.iter().position(|&vi| {
                    let v = &model.vias[vi];
                    &v.uuid == u
                        && via_layers(&v.layers, &all_layers)
                            .iter()
                            .any(|l| z.layers.contains(l))
                }) {
                    dsu.union(np + b, pn);
                }
            }
        }

        // Clusters in order of their lowest node.
        let mut cl_of_root: BTreeMap<usize, usize> = BTreeMap::new();
        let mut clusters: Vec<Cluster> = Vec::new();
        let mut cl_of_node = vec![0usize; np + nv + nk + npz];
        for (n, slot) in cl_of_node.iter_mut().enumerate() {
            let r = dsu.find(n);
            let ci = *cl_of_root.entry(r).or_insert_with(|| {
                clusters.push(Cluster {
                    pours: Vec::new(),
                    ports: Vec::new(),
                    has_terminal: false,
                    selected: false,
                });
                clusters.len() - 1
            });
            *slot = ci;
        }
        for (zn, (zi, z)) in pours.iter().enumerate() {
            if z.fills.iter().any(|f| f.outer.len() >= 3) {
                clusters[cl_of_node[np + nv + nk + zn]].pours.push(*zi);
            } else {
                out.warnings
                    .push(format!("pour {} has no fill outline", z.uuid));
            }
        }
        let net_has_pour = clusters.iter().any(|c| !c.pours.is_empty());
        let mut selected_terms = 0usize;
        for (a, &pi) in pads.iter().enumerate() {
            let c = &mut clusters[cl_of_node[a]];
            c.has_terminal = true;
            c.ports.push(Port {
                kind: PortKind::Pad(pi),
                at: model.pads[pi].center.to_vec2(),
            });
            if sel.pad(&model.pads[pi]) {
                c.selected = true;
                selected_terms += 1;
            }
        }
        for (b, &vi) in vias.iter().enumerate() {
            let v = &model.vias[vi];
            let c = &mut clusters[cl_of_node[np + b]];
            c.has_terminal = true;
            c.ports.push(Port {
                kind: PortKind::Via(vi),
                at: v.at.to_vec2(),
            });
            if sel.via(net, v.at.to_vec2(), &v.uuid) {
                c.selected = true;
                selected_terms += 1;
            }
        }
        for (k, &ki) in kept.iter().enumerate() {
            let c = &mut clusters[cl_of_node[np + nv + k]];
            let prim = &model.kept[ki].prim;
            for e in [prim.start(), prim.end()] {
                let at = e.to_f64();
                if c.ports.iter().any(|p| (p.at - at).len() <= 2.0) {
                    continue; // already a port (pad / via centre or a shared end)
                }
                c.ports.push(Port {
                    kind: PortKind::Kept(ki),
                    at,
                });
            }
        }

        for (k, &ki) in kept.iter().enumerate() {
            out.kept_cluster.insert(ki, cl_base + cl_of_node[np + nv + k]);
        }
        for (a, &pi) in pads.iter().enumerate() {
            out.pad_cluster.insert(pi, cl_base + cl_of_node[a]);
        }
        for (b, &vi) in vias.iter().enumerate() {
            out.via_cluster.insert(vi, cl_base + cl_of_node[np + b]);
        }
        let pour_cluster = |zi: usize| -> usize {
            cl_base
                + clusters
                    .iter()
                    .position(|c| c.pours.contains(&zi))
                    .unwrap_or(0)
        };
        // A pour without listed items is a cluster without ports; it is no copper cluster to join.
        let nclusters = clusters.iter().filter(|c| !c.ports.is_empty()).count();
        let in_scope = selected_terms > 0;
        let mut conn_ids = Vec::new();
        let mut skipped = None;
        if in_scope {
            let terminal: Vec<usize> = (0..clusters.len())
                .filter(|&i| clusters[i].has_terminal)
                .collect();
            let chosen: Vec<usize> = terminal
                .iter()
                .copied()
                .filter(|&i| clusters[i].selected)
                .collect();
            // Pour completion: every chosen cluster without a pour attaches to the nearest pour.
            let mut pour_edges: Vec<(usize, usize, usize, Vec2, f64)> = Vec::new();
            let edges: Vec<(usize, usize, usize, usize, f64)> = if net_has_pour {
                let signal_joined = |a: usize| clusters[a].ports.iter().any(|p| matches!(p.kind, PortKind::Pad(pi) if signal_pads.contains(&pi)));
                for &a in chosen.iter().filter(|&&a| clusters[a].pours.is_empty() && !signal_joined(a)) {
                    let mut best: Option<(usize, usize, Vec2, f64)> = None;
                    for (pi, port) in clusters[a].ports.iter().enumerate() {
                        for zi in clusters.iter().flat_map(|c| c.pours.iter().copied()) {
                            for f in model.pours[zi].fills.iter().filter(|f| f.outer.len() >= 3) {
                                let ring: Vec<Vec2> =
                                    f.outer.iter().map(|q| q.to_vec2()).collect();
                                let (d, q) = point_to_poly(port.at, &ring);
                                if best.is_none_or(|b| d < b.3) {
                                    best = Some((pi, zi, q, d));
                                }
                            }
                        }
                    }
                    if let Some((pi, zi, q, d)) = best {
                        pour_edges.push((a, pi, zi, q, d));
                    }
                }
                let with_pour: Vec<usize> = chosen
                    .iter()
                    .copied()
                    .filter(|&i| (!clusters[i].pours.is_empty() || signal_joined(i)) && !clusters[i].ports.is_empty())
                    .collect();
                if force_pour == Some(true) {
                    Vec::new() // pour islands are served by the pour, not joined by signal copper
                } else {
                    mst(&clusters, &with_pour)
                }
            } else if force_pour == Some(true) {
                // Forced pour-served without a usable pour: trusted, nothing to route.
                Vec::new()
            } else if selected_terms == 1 {
                // Lone selected terminal: nearest other cluster of the net.
                let a = chosen[0];
                let mut best: Option<(usize, usize, usize, f64)> = None;
                for &b in terminal.iter().filter(|&&b| b != a) {
                    let (pa, pb, d) = closest(&clusters[a], &clusters[b]);
                    if best.is_none_or(|x| d < x.3) {
                        best = Some((b, pa, pb, d));
                    }
                }
                match best {
                    Some((b, pa, pb, d)) => vec![(a, b, pa, pb, d)],
                    None => {
                        skipped = Some("no other terminal in the net".to_string());
                        Vec::new()
                    }
                }
            } else {
                mst(&clusters, &chosen)
            };
            let rule = model.rules.net_rule(net);
            let tier = match opts.net_priority.get(&net_name) {
                Some(&t) if (1..=4).contains(&t) => t,
                other => {
                    if other.is_some() {
                        out.warnings.push(format!(
                            "net {net_name}: priority {} outside 1..4 ignored",
                            other.copied().unwrap_or(0)
                        ));
                    }
                    if rule.width > model.rules.default.width {
                        2
                    } else {
                        3
                    }
                }
            };
            let mut edges = edges;
            edges.sort_by_key(|&(a, b, ..)| (a.min(b), a.max(b)));
            for (a, b, pa, pb, d) in edges {
                // Orient from the lower cluster.
                let (lo, hi, plo, phi) = if a < b {
                    (a, b, pa, pb)
                } else {
                    (b, a, pb, pa)
                };
                let id = out.connections.len();
                let mut from = term_ref(model, opts, &clusters[lo].ports[plo], net, layers);
                let mut to = term_ref(model, opts, &clusters[hi].ports[phi], net, layers);
                // A14: a continued dangling end is the search root (the hint is a root rule).
                let cont = |t: &TermRef| matches!(t.kind, TermKind::Dangling(_, Some(_)));
                if cont(&to) && !cont(&from) {
                    std::mem::swap(&mut from, &mut to);
                }
                out.connections.push(Connection {
                    id,
                    net,
                    width: rule.width,
                    clearance: model.rules.clearance_of(net),
                    tier,
                    from,
                    to,
                    est_len: d,
                });
                out.conn_clusters.push((cl_base + lo, cl_base + hi));
                conn_ids.push(id);
            }
            for (a, pi, zi, q, d) in pour_edges {
                let id = out.connections.len();
                let mut pl: Vec<u32> = model.pours[zi].fills.iter().map(|f| f.layer).collect();
                pl.sort_unstable();
                pl.dedup();
                // A pour only on plane layers keeps them: the router drops a via onto it.
                if !opts.plane_vias || pl.iter().any(|l| layers.contains(l)) {
                    pl.retain(|l| layers.contains(l));
                }
                out.connections.push(Connection {
                    id,
                    net,
                    width: rule.width,
                    clearance: model.rules.clearance_of(net),
                    tier,
                    from: term_ref(model, opts, &clusters[a].ports[pi], net, layers),
                    to: TermRef {
                        kind: TermKind::Pour(zi),
                        label: format!("pour:{}", model.pours[zi].uuid),
                        at: q,
                        layers: pl,
                    },
                    est_len: d,
                });
                out.conn_clusters.push((cl_base + a, pour_cluster(zi)));
                conn_ids.push(id);
            }
        }
        let mut ranked: Vec<usize> = conn_ids.clone();
        ranked.sort_by(|&x, &y| {
            out.connections[x]
                .est_len
                .total_cmp(&out.connections[y].est_len)
                .then(x.cmp(&y))
        });
        out.net_rank.resize(out.connections.len(), 0);
        for (r, &c) in ranked.iter().enumerate() {
            out.net_rank[c] = r;
        }
        cl_base += clusters.len();
        if let Some(r) = skipped {
            out.skipped.push((net, r));
        }
        let pour_served = if net_has_pour || force_pour == Some(true) {
            conn_ids.is_empty()
        } else {
            !pours.is_empty() && np + nv >= 2 && conn_ids.is_empty()
        };
        out.nets.push(NetInfo {
            net,
            name: net_name,
            pads: np,
            clusters: nclusters,
            pour_served,
            excluded: false,
            in_scope,
            connections: conn_ids,
        });
    }
    out
}

/// Closest port pair of two clusters: `(port in a, port in b, distance)`; first minimum wins.
fn closest(a: &Cluster, b: &Cluster) -> (usize, usize, f64) {
    let mut best = (0, 0, f64::INFINITY);
    for (i, pa) in a.ports.iter().enumerate() {
        for (j, pb) in b.ports.iter().enumerate() {
            let d = (pa.at - pb.at).len();
            if d < best.2 {
                best = (i, j, d);
            }
        }
    }
    best
}

/// Prim's MST over `nodes` (cluster indices): `(a, b, port in a, port in b, weight)`.
fn mst(clusters: &[Cluster], nodes: &[usize]) -> Vec<(usize, usize, usize, usize, f64)> {
    let n = nodes.len();
    let mut edges = Vec::new();
    if n < 2 {
        return edges;
    }
    let mut in_tree = vec![false; n];
    // Best known connection of every outside node to the tree: (tree slot, pa, pb, w).
    let mut best: Vec<Option<(usize, usize, usize, f64)>> = vec![None; n];
    let add =
        |t: usize, in_tree: &mut Vec<bool>, best: &mut Vec<Option<(usize, usize, usize, f64)>>| {
            in_tree[t] = true;
            for j in (0..n).filter(|&j| !in_tree[j]) {
                let (pa, pb, d) = closest(&clusters[nodes[t]], &clusters[nodes[j]]);
                if best[j].is_none_or(|b| d < b.3) {
                    best[j] = Some((t, pa, pb, d));
                }
            }
        };
    add(0, &mut in_tree, &mut best);
    for _ in 1..n {
        let mut pick: Option<(usize, f64)> = None;
        for j in (0..n).filter(|&j| !in_tree[j]) {
            if let Some(b) = best[j] {
                if pick.is_none_or(|p| b.3 < p.1) {
                    pick = Some((j, b.3));
                }
            }
        }
        let Some((j, _)) = pick else { break };
        let (t, pa, pb, d) = best[j].expect("picked");
        edges.push((nodes[t], nodes[j], pa, pb, d));
        add(j, &mut in_tree, &mut best);
    }
    edges
}

fn term_ref(
    model: &BoardModel,
    opts: &Options,
    port: &Port,
    net: i32,
    layers: &[u32],
) -> TermRef {
    let keep = |ls: &[u32]| -> Vec<u32> {
        let mut v: Vec<u32> = ls.iter().copied().filter(|l| layers.contains(l)).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    match port.kind {
        PortKind::Pad(i) => {
            let p = &model.pads[i];
            TermRef {
                kind: TermKind::Pad(i),
                label: format!("{}.{}", p.ref_, p.number),
                at: port.at,
                layers: keep(&p.layers),
            }
        }
        PortKind::Via(i) => TermRef {
            kind: TermKind::Via(i),
            label: model.vias[i].uuid.clone(),
            at: port.at,
            layers: keep(&via_layers(&model.vias[i].layers, &model.all_layer_ids())),
        },
        PortKind::Kept(i) => {
            let k = &model.kept[i];
            let dangling = model.dangling_ends.iter().find(|d| {
                d.item == k.uuid && d.net == net && (d.end.to_vec2() - port.at).len() <= 2.0
            });
            TermRef {
                kind: if let Some(d) = dangling {
                    let dir = (opts.dangling_ends == crate::model::DanglingEnds::Continue).then_some(d.direction);
                    TermKind::Dangling(k.uuid.clone(), dir)
                } else {
                    TermKind::Copper(k.uuid.clone())
                },
                label: k.uuid.clone(),
                at: port.at,
                layers: keep(&[k.layer]),
            }
        }
    }
}

/// Routing order (indices into `conns`): failure bumps first, then tier, wider first, shorter
/// first, net, id. `bumps` is indexed like `conns`; missing entries count as 0.
pub fn order(conns: &[Connection], bumps: &[u32]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..conns.len()).collect();
    idx.sort_by(|&a, &b| {
        let (ca, cb) = (&conns[a], &conns[b]);
        let ba = bumps.get(a).copied().unwrap_or(0);
        let bb = bumps.get(b).copied().unwrap_or(0);
        bb.cmp(&ba)
            .then(ca.tier.cmp(&cb.tier))
            .then(cb.width.cmp(&ca.width))
            .then(ca.est_len.total_cmp(&cb.est_len))
            .then(ca.net.cmp(&cb.net))
            .then(ca.id.cmp(&cb.id))
    });
    idx
}

/// Centre and bounding radius of a pad's copper over its layers (contact prefilter). O(layers).
fn pad_reach(model: &BoardModel, p: &Pad) -> (Vec2, f64) {
    let c = p.center.to_vec2();
    let r = p
        .layers
        .iter()
        .map(|&l| match model.skeleton(p, l) {
            Skeleton::Point { p, r } => (p - c).len() + r,
            Skeleton::Seg { s, r } => (s.a - c).len().max((s.b - c).len()) + r,
            Skeleton::Poly { pts, r } => pts.iter().map(|q| (*q - c).len()).fold(0.0, f64::max) + r,
        })
        .fold(0.0, f64::max);
    (c, r)
}

/// Copper gap between two pad skeletons (negative when they overlap). O(points²).
pub fn skeleton_gap(a: &Skeleton, b: &Skeleton) -> f64 {
    fn prims(s: &Skeleton) -> (Vec<Prim>, f64) {
        match s {
            Skeleton::Point { p, r } => (vec![Prim::Seg(Seg { a: *p, b: *p })], *r),
            Skeleton::Seg { s, r } => (vec![Prim::Seg(*s)], *r),
            Skeleton::Poly { pts, r } => {
                let n = pts.len();
                let v = if n == 1 {
                    vec![Prim::Seg(Seg { a: pts[0], b: pts[0] })]
                } else {
                    (0..n)
                        .map(|i| {
                            Prim::Seg(Seg {
                                a: pts[i],
                                b: pts[(i + 1) % n],
                            })
                        })
                        .collect()
                };
                (v, *r)
            }
        }
    }
    let (pa, ra) = prims(a);
    let (pb, rb) = prims(b);
    let ab = pa
        .iter()
        .map(|p| dist_prim_skeleton(p, b) - ra)
        .fold(f64::INFINITY, f64::min);
    let ba = pb
        .iter()
        .map(|p| dist_prim_skeleton(p, a) - rb)
        .fold(f64::INFINITY, f64::min);
    ab.min(ba)
}
