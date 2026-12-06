//! The fixed-board stage: existing-copper terminal requests, exit requests, plane requests and `Fixed` (built once per call).
//! Moved out of `core.rs` unchanged (code-health CH-6); a child of `core`, so it sees core's private items.

use super::*;

/// exist-term: where a connection end on existing copper attaches (design note
/// docs/dev/design/exist-term.md). TopoR grows new wires from fixed wires and vias (6.3 manual
/// pp. 110-111: "an unfixed wire is created between the object you are moving and the fixed
/// wire").
#[derive(Clone, Debug, PartialEq)]
pub(super) enum ExistEnd {
    /// A kept-track end inside an own-net pad (index into `model.pads`): that pad.
    Pad(usize),
    /// An existing via, or a kept-track end inside an own-net via (index into `model.vias`).
    Via(usize),
    /// A kept-track end elsewhere, on the track `kept` (index into `model.kept`) at `at` on its
    /// layer. `dangling`: a free end of a hand-started track (the connection starts there);
    /// `dir`: the direction to continue it (`[search] dangling_ends = "continue"`).
    Kept { kept: usize, at: Vec2, dangling: bool, dir: Option<Vec2> },
}

/// exist-term: the [`ExistEnd`] of connection end `t` of net `net`; `None` for a pad, a pour, a
/// junction or a kept item the model does not have. O(pads + vias of the model).
pub(super) fn exist_end(m: &BoardModel, net: i32, t: &TermRef) -> Option<ExistEnd> {
    let (uuid, dangling, dir) = match &t.kind {
        TermKind::Via(i) => return Some(ExistEnd::Via(*i)),
        TermKind::Copper(u) => (u, false, None),
        TermKind::Dangling(u, d) => (u, true, d.map(|d| Vec2 { x: d[0], y: d[1] })),
        _ => return None,
    };
    let kept = m.kept.iter().position(|k| &k.uuid == uuid)?;
    let layer = m.kept[kept].layer;
    let at = t.at;
    let dot = crate::geom::Prim::Seg(crate::geom::Seg { a: at, b: at });
    if let Some(i) = m.pads.iter().position(|p| p.net == net && p.layers.contains(&layer) && crate::geom::dist::dist_prim_skeleton(&dot, &m.skeleton(p, layer)) <= 0.0) {
        return Some(ExistEnd::Pad(i));
    }
    let all = m.all_layer_ids();
    if let Some(i) = m.vias.iter().position(|v| v.net == net && crate::model::via_layers(&v.layers, &all).contains(&layer) && (v.at.to_vec2() - at).len() <= 0.5 * v.d as f64) {
        return Some(ExistEnd::Via(i));
    }
    Some(ExistEnd::Kept { kept, at, dangling, dir })
}

/// exist-term: the terminals on existing copper the projection gets ([`board::Extra::KeptEnd`])
/// and, per copper cluster of the decomposition (`Decomposition::kept_cluster`), the points of
/// them that lie on that cluster (the candidates a connection from it may start at). A dangling
/// end is one terminal (with its lead when it is continued); a connection from any other kept
/// end may join its cluster's kept copper anywhere (lead 2026-11-17: the whole own-net track is
/// the terminal, a free T at the cheapest point; memory through-own-pad-routing): one disc every
/// `2 (w + s)` along each kept track of the cluster, the track ends included, none inside an
/// own-net pad or via (that copper is a terminal itself). O(kept tracks of the clusters x
/// samples x pads of the net).
pub(super) fn exist_requests(m: &BoardModel, opts: &Options, dec: &crate::decompose::Decomposition, layers: &[u32]) -> (Vec<board::Extra>, BTreeMap<usize, Vec<Vec2>>) {
    let mut out: Vec<board::Extra> = Vec::new();
    let mut seen: Vec<(i32, Vec2)> = Vec::new();
    let mut cands: BTreeMap<usize, Vec<Vec2>> = BTreeMap::new();
    let mut push = |out: &mut Vec<board::Extra>, x: board::Extra, net: i32, at: Vec2| {
        if !seen.iter().any(|&(n, q)| n == net && (q - at).len() <= 2.0) {
            seen.push((net, at));
            out.push(x);
        }
    };
    let all = m.all_layer_ids();
    let own_copper = |net: i32, layer: u32, p: Vec2, r: f64| {
        let dot = crate::geom::Prim::Seg(crate::geom::Seg { a: p, b: p });
        m.pads.iter().any(|q| q.net == net && q.layers.contains(&layer) && crate::geom::dist::dist_prim_skeleton(&dot, &m.skeleton(q, layer)) <= r)
            || m.vias.iter().any(|v| v.net == net && crate::model::via_layers(&v.layers, &all).contains(&layer) && (v.at.to_vec2() - p).len() <= 0.5 * v.d as f64 + r)
    };
    for c in &dec.connections {
        for t in [&c.from, &c.to] {
            let Some(ExistEnd::Kept { kept, at, dangling, dir }) = exist_end(m, c.net, t) else { continue };
            let k = &m.kept[kept];
            if !layers.contains(&k.layer) {
                continue;
            }
            let (w, s) = (k.width as f64, c.clearance as f64);
            if dangling {
                let len = if opts.dangling_lead_mm > 0.0 { opts.dangling_lead_mm * MM } else { c.width as f64 + s };
                // r5 (`dangling_lead_via`): where on the lead a via fits, net class via first (the
                // drawing puts it there when the plan changes layer at the lead end)
                let via = if opts.dangling_lead_via { crate::vias::lead_via_sizes(&m.rules, c.net, opts, c.width.max(k.width)) } else { Vec::new() };
                push(&mut out, board::Extra::KeptEnd { net: c.net, layer: k.layer, at, w, s, lead: dir.map(|d| (d, len)), via }, c.net, at);
                continue;
            }
            let Some(&cl) = dec.kept_cluster.get(&kept) else { continue };
            // The planned end itself is always a terminal (a cluster may have several).
            push(&mut out, board::Extra::KeptEnd { net: c.net, layer: k.layer, at, w, s, lead: None, via: Vec::new() }, c.net, at);
            if let Some(pts) = cands.get_mut(&cl) {
                if !pts.iter().any(|&q| (q - at).len() <= 2.0) {
                    pts.push(at);
                }
                continue;
            }
            let mut pts: Vec<Vec2> = vec![at];
            for (_, kk) in m.kept.iter().enumerate().filter(|(kj, kk)| dec.kept_cluster.get(kj) == Some(&cl) && layers.contains(&kk.layer)) {
                let (a, b) = (kk.prim.start().to_f64(), kk.prim.end().to_f64());
                let wk = kk.width as f64;
                let step = 2.0 * (wk + s);
                // An arc: its two ends only (its chord is no copper).
                let n = if matches!(kk.prim, crate::geom::quant::TrackPrim::Arc { .. }) { 0 } else { ((b - a).len() / step).floor() as usize };
                for i in 0..=n + 1 {
                    let p = if i > n { b } else { a + (b - a) * (i as f64 * step / (b - a).len().max(1.0)) };
                    if pts.iter().any(|&q| (q - p).len() < 0.8 * wk.max(w)) || own_copper(c.net, kk.layer, p, 0.5 * wk) {
                        continue;
                    }
                    pts.push(p);
                    push(&mut out, board::Extra::KeptEnd { net: c.net, layer: kk.layer, at: p, w: wk, s, lead: None, via: Vec::new() }, c.net, p);
                }
            }
            cands.insert(cl, pts);
        }
    }
    (out, cands)
}

/// The projection of one route call (shopping list 4.2, roadmap box 1 "triangulation on fixed
/// items only"): everything a cycle needs that depends only on the fixed items, built **once** by
/// [`Fixed::build`] in [`route_topo`] after the plane stubs and read by every cycle of every run
/// ([`route_round`]). TopoR builds one triangulation for all layers once, from the pads, vias,
/// keepouts and outline, and routes every pass on it (Polubasov 2010, "взгляд изнутри",
/// `docs/literature/INDEX.md`).
///
/// Holds:
/// * `dec`, `pairs`, `alias`: the decomposition of the nets into connections (pads of pour nets
///   that no stub serves joined by signal connections), the diff pairs paired up (D7) and the
///   planning model in which the N half of a coupled pair carries the P net (`None` = the model);
/// * `board`: the projection of that model with the plane stubs as obstacles: the constrained
///   triangulation (pads, existing vias, keepouts, copper graphics, outline), the LCT cuts, the
///   Steiner grid when `[search] steiner` is on; `Err` = the build failed (every cycle
///   reports it as the reason, as before);
/// * `notes`: report lines of the build that are not the board's own (the planned exit stubs).
///
/// Never in it (per cycle, in [`route_round`]): the drawing feedback rooms (`hints`, applied on a
/// copy of the board), the over-full history (`Memory`), the seed and fluctuation of the weights,
/// and everything that depends on routed wires (the `State`). Deterministic: the same inputs give
/// the same `Fixed`, so building it once gives the cycles exactly what a rebuild per cycle gave.
pub(super) struct Fixed {
    pub(super) dec: crate::decompose::Decomposition,
    pub(super) pairs: Pairs,
    pub(super) alias: Option<BoardModel>,
    pub(super) board: Result<board::Board, String>,
    pub(super) notes: Vec<String>,
    /// exist-term: per copper cluster of `dec` with a connection from a kept end, the points of
    /// its kept-end terminals ([`exist_requests`]).
    pub(super) exist_cands: BTreeMap<usize, Vec<Vec2>>,
}

impl Fixed {
    /// O(projection build): the CDT over the obstacles (+ grid points), the cuts, the sheets.
    pub(super) fn build(model: &BoardModel, opts: &Options, stubs: &PlaneStubs) -> Fixed {
        let signal: Vec<u32> = model.layers.iter().filter(|l| l.routable).map(|l| l.id).collect();
        let mut dec = decompose_with(model, opts, &signal, &stubs.signal_pads, &stubs.pour_kept);
        let pairs: Pairs = if opts.diffpair_route { diffpair::plan(model, &mut dec) } else { Pairs::default() };
        let alias = (!pairs.coupled.is_empty()).then(|| diffpair::alias(model, &pairs, opts));
        let mut notes = Vec::new();
        let mut exist_cands = BTreeMap::new();
        let board = if signal.len() < 2 {
            Err(format!("{} signal layer(s)", signal.len()))
        } else {
            let pm: &BoardModel = alias.as_ref().unwrap_or(model);
            // 5.10 (`[search] pad_exit_stubs`): the planned pad exits join the fixed items.
            let mut extra = stubs.extra.clone();
            if opts.pad_exit_stubs {
                extra.extend(exit_requests(pm, &dec));
            }
            // exist-term: the terminals on existing copper.
            let (xs, cands) = exist_requests(pm, opts, &dec, &signal);
            extra.extend(xs);
            exist_cands = cands;
            board::build_full(pm, &build_opts(opts), &[], &extra).inspect(|b| {
                if !b.exit_stubs.is_empty() {
                    notes.push(format!(
                        "pad exits ([search] pad_exit_stubs): {} planned exit stubs (fine-pitch pads left through their tip along the pad axis, fixed before the topology)",
                        b.exit_stubs.len()
                    ));
                }
            })
        };
        Fixed { dec, pairs, alias, board, notes, exist_cands }
    }
}

/// Shopping list 5.10: one [`board::Extra::Exit`] per pad end of every connection of `dec`
/// (towards its other terminal), in connection order; the build keeps those that are needed and
/// legal ([`board::Extra::Exit`]). O(connections).
pub(super) fn exit_requests(m: &BoardModel, dec: &crate::decompose::Decomposition) -> Vec<board::Extra> {
    let mut out = Vec::new();
    for c in &dec.connections {
        for (t, o) in [(&c.from, &c.to), (&c.to, &c.from)] {
            if let crate::decompose::TermKind::Pad(pi) = t.kind {
                if pi < m.pads.len() {
                    out.push(board::Extra::Exit { pad: pi, toward: o.at, w: c.width as f64, s: c.clearance as f64 });
                }
            }
        }
    }
    out
}

/// The pad-to-pour connections of `dec` (the plane stage's requests), as `route_round` sorts them;
/// a fan-out pad ([`crate::decompose::fanout_pad`]) not in `pour_kept` is marked `fanout`.
pub(super) fn plane_requests(model: &BoardModel, opts: &Options, b: &board::Board, dec: &crate::decompose::Decomposition, pour_kept: &BTreeSet<usize>) -> Vec<planes::Req> {
    let diff = diff_pair_nets(model);
    let mut obs_of_pad: BTreeMap<usize, ObsId> = BTreeMap::new();
    for (o, &p) in b.pad_of.iter().enumerate().filter(|(_, &p)| p != usize::MAX) {
        obs_of_pad.insert(p, o);
    }
    let mut out = Vec::new();
    for c in &dec.connections {
        if diff.contains(&c.net) {
            continue;
        }
        if let (TermKind::Pad(pa), TermKind::Pour(zi)) = (&c.from.kind, &c.to.kind) {
            if let Some(&oa) = obs_of_pad.get(pa) {
                let fanout = !pour_kept.contains(pa) && crate::decompose::fanout_pad(model, opts, *pa);
                out.push(planes::Req { conn: c.id, pad: *pa, obs: oa, net: c.net, w: c.width as f64, pour: *zi, fanout });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CB-6 fix round (DoD 1): net A's clearance 0.1 mm under a 0.2 mm Board Setup minimum is the `s` of
    /// the exit stubs and of the requests on existing copper; the minimum is the checker's term.
    /// Pads A1 (2, 5) and A2 (12, 5) mm, a kept track from A1 to (5, 5) mm ending in the air.
    #[test]
    fn the_requests_keep_the_net_clearance() {
        let pad = |r: &str, x: i64| {
            format!(
                r#"{{ "uuid": "{r}", "ref": "{r}", "number": "1", "net": 1, "attr": "smd", "center": [{x}, 5000000], "layers": [0],
                  "shapes": {{ "0": {{ "kind": "circle", "d": 600000 }} }} }}"#
            )
        };
        let s = format!(
            r#"{{"units":"nm","board":"t","layers":[{{"id":0,"name":"F.Cu","kind":"signal"}},{{"id":2,"name":"B.Cu","kind":"signal"}}],
            "nets":[{{"code":1,"name":"A"}}],"pads":[{},{}],"outline":[],
            "kept":[{{"uuid":"t","net":1,"layer":0,"width":250000,"prim":{{"kind":"seg","a":[2000000,5000000],"b":[5000000,5000000]}}}}],
            "rules":{{"min_clearance":200000,"default":{{"clearance":100000,"width":250000}},"min_connection":127000,"max_error":5000,"per_net":{{}}}}}}"#,
            pad("A1", 2_000_000),
            pad("A2", 12_000_000)
        );
        let m = BoardModel::from_json(&s).expect("model");
        let opts = Options::default();
        let dec = crate::decompose::decompose(&m, &opts, &[0, 2]);
        let exits = exit_requests(&m, &dec);
        assert!(!exits.is_empty());
        for x in &exits {
            let board::Extra::Exit { s, .. } = x else { panic!("{x:?}") };
            assert_eq!(*s, 100_000.0);
        }
        let (ex, _) = exist_requests(&m, &opts, &dec, &[0, 2]);
        let ends: Vec<f64> = ex.iter().filter_map(|x| if let board::Extra::KeptEnd { s, .. } = x { Some(*s) } else { None }).collect();
        assert!(!ends.is_empty(), "{ex:?}");
        assert!(ends.iter().all(|&s| s == 100_000.0), "{ends:?}");
    }
}
