//! The plan phase of one whole route (code-health CH-9): the connection sort, the placing of a
//! connection ([`Placer`]), ... moved out of `route_round_in`; a child of `core`, so it sees core's
//! private items.

use super::*;
use super::super::optimise::{evaluation, foreign_copper, foreign_copper_only, layers_now, layers_now_only, Predicted};

/// The connections of the decomposition sorted for the round: pad-to-pad ones (and pads to a pour
/// terminal no stub serves) into P2 (`conns`, with their connection `conn_of` and ranking width
/// `prio_w`), pour ones into the plane stage (`plane_reqs`), the exist-term groups and ends; `out`
/// has the failed ones' reasons.
pub(super) struct Sorted {
    pub(super) out: Vec<Outcome>,
    pub(super) conns: Vec<Conn>,
    pub(super) conn_of: Vec<usize>,
    pub(super) prio_w: Vec<f64>,
    pub(super) plane_reqs: Vec<planes::Req>,
    pub(super) exist_groups: BTreeMap<usize, (i32, Vec<VertId>)>,
    pub(super) exist_dang: BTreeSet<VertId>,
    pub(super) cont_dirs: BTreeMap<VertId, Vec2>,
    pub(super) lead_alt: BTreeMap<VertId, Vec<(VertId, f64)>>,
}

/// Sort the connections of the decomposition ([`Sorted`]). O(connections x pads of a cluster).
pub(super) fn sort_conns(model: &BoardModel, opts: &Options, dec: &crate::decompose::Decomposition, pairs: &Pairs, stubs: &PlaneStubs, b: &board::Board, fx: &Fixed) -> Sorted {
    let mut out: Vec<Outcome> = vec![Outcome::default(); dec.connections.len()];
    let diff = diff_pair_nets(model);
    let mut obs_of_pad: BTreeMap<usize, ObsId> = BTreeMap::new();
    for (o, &p) in b.pad_of.iter().enumerate().filter(|(_, &p)| p != usize::MAX) {
        obs_of_pad.insert(p, o);
    }
    // Sort the connections: pad-to-pad ones into P2, pour ones into the plane stage.
    let mut conns: Vec<Conn> = Vec::new();
    let mut conn_of: Vec<usize> = Vec::new();
    // Width that ranks a connection in the routing and drawing order (widest first). A single
    // track: its width. A coupled pair (D7, user 2026-11-08): the whole band it occupies,
    // space + track + gap + track + space ([`diffpair::Coupled::priority_width`]).
    let mut prio_w: Vec<f64> = Vec::new();
    let mut plane_reqs: Vec<planes::Req> = Vec::new();
    // exist-term: per copper cluster with a terminal on existing copper, its net and the vertices
    // of its copper; the dangling-end vertices; the direction each continued end asks for.
    let mut exist_groups: BTreeMap<usize, (i32, Vec<VertId>)> = BTreeMap::new();
    let mut exist_dang: BTreeSet<VertId> = BTreeSet::new();
    let mut cont_dirs: BTreeMap<VertId, Vec2> = BTreeMap::new();
    // tw4 T3 (`[search] dangling_lead_choice`): per continued dangling end's main vertex (its
    // lead's end), the start points its lead offers `(vertex, distance from the hand end, nm)`.
    let mut lead_alt: BTreeMap<VertId, Vec<(VertId, f64)>> = BTreeMap::new();
    for c in &dec.connections {
        let i = c.id;
        let (ta, tb) = (&c.from.kind, &c.to.kind);
        out[i].ghost_nm = (c.from.at - c.to.at).len();
        if diff.contains(&c.net) && !opts.diffpair_route {
            fail(&mut out, i, DIFF_PAIR);
            continue;
        }
        // D7: the N connection of a coupled pair is drawn with its lead (the P connection).
        if pairs.carried.contains_key(&i) {
            fail(&mut out, i, "diff pair: carried by its P connection");
            continue;
        }
        match (ta, tb) {
            (TermKind::Pad(pa), TermKind::Pad(pb)) => {
                let (Some(&oa), Some(&ob)) = (obs_of_pad.get(pa), obs_of_pad.get(pb)) else {
                    fail(&mut out, i, "a pad has no copper on a signal layer");
                    continue;
                };
                let (Some(va), Some(vb)) = (b.centre[oa], b.centre[ob]) else {
                    fail(&mut out, i, "a pad has no net centre vertex");
                    continue;
                };
                conn_of.push(i);
                // D7: a pair's lead is one wire as wide as the pair (envelope), at the larger
                // clearance of the two halves (the alias model's rule).
                let (w, s, pw) = match pairs.of_lead(i) {
                    Some(cp) => {
                        let s = model.rules.clearance_of(c.net) as f64;
                        (cp.envelope(), s, cp.priority_width(s))
                    }
                    None => (c.width as f64, c.clearance as f64, c.width as f64),
                };
                conns.push(Conn { net: c.net, pa: oa, pb: ob, a: va, b: vb, w, s });
                prio_w.push(pw);
            }
            // 4.4: a plane pad no stub serves is wired to its pour's terminal like to a pad.
            (TermKind::Pad(pa), TermKind::Pour(_)) if stubs.far.iter().any(|f| f.conn == i) => {
                let ft = stubs.far.iter().find(|f| f.conn == i).expect("far terminal");
                let term = (0..b.proj.obstacles.len()).find(|&o| b.pad_of[o] == usize::MAX && b.proj.obstacles[o].net == Some(c.net) && (b.proj.obstacles[o].center - ft.at).len() <= 2.0 && b.centre[o].is_some());
                let (Some(&oa), Some(ot)) = (obs_of_pad.get(pa), term) else {
                    fail(&mut out, i, "a pad has no copper on a signal layer, or its pour terminal is not in the projection");
                    continue;
                };
                let (Some(va), Some(vt)) = (b.centre[oa], b.centre[ot]) else {
                    fail(&mut out, i, "a pad has no net centre vertex");
                    continue;
                };
                conn_of.push(i);
                conns.push(Conn { net: c.net, pa: oa, pb: ot, a: va, b: vt, w: c.width as f64, s: c.clearance as f64 });
                prio_w.push(c.width as f64);
            }
            (TermKind::Pad(pa), TermKind::Pour(zi)) => match obs_of_pad.get(pa) {
                Some(&oa) => plane_reqs.push(planes::Req {
                    conn: i,
                    pad: *pa,
                    obs: oa,
                    net: c.net,
                    w: c.width as f64,
                    pour: *zi,
                    fanout: false, // read by the plane stage only
                }),
                None => fail(&mut out, i, "a pad has no copper on a signal layer"),
            },
            // exist-term: an end on existing copper (a via, a kept-track end) is a terminal like
            // a pad: its pad / via obstacle or its kept-end terminal of the projection.
            (ta, tb) if !matches!(ta, TermKind::Pour(_) | TermKind::Junction) && !matches!(tb, TermKind::Pour(_) | TermKind::Junction) => {
                let res = |t: &TermRef| -> Result<(ObsId, VertId, Option<ExistEnd>), &'static str> {
                    let ex = match t.kind {
                        TermKind::Pad(p) => Some(ExistEnd::Pad(p)),
                        _ => exist_end(model, c.net, t),
                    };
                    let o = match &ex {
                        Some(ExistEnd::Pad(p)) => obs_of_pad.get(p).copied().ok_or("a pad has no copper on a signal layer")?,
                        Some(ExistEnd::Via(v)) => b.via_obs.get(v).copied().ok_or("an existing via is not in the projection")?,
                        Some(ExistEnd::Kept { at, .. }) => b.kept_ends.iter().find(|k| k.net == c.net && (k.at - *at).len() <= 2.0).map(|k| k.obs).ok_or("an existing track end is not on a signal layer of the projection")?,
                        None => return Err("terminal is no copper the topological core knows"),
                    };
                    let v = b.centre[o].ok_or("a terminal has no net centre vertex")?;
                    Ok((o, v, ex))
                };
                match (res(&c.from), res(&c.to)) {
                    (Ok((oa, va, ea)), Ok((ob, vb, eb))) => {
                        for (v, o, e) in [(va, oa, &ea), (vb, ob, &eb)] {
                            if let Some(ExistEnd::Kept { kept, dangling, dir, .. }) = e {
                                // tw4 T3: a lead's start points (empty unless dangling_lead_choice)
                                let ch: &[(VertId, f64)] = if *dangling { b.kept_ends.iter().find(|k| k.obs == o).map_or(&[], |k| &k.choices[..]) } else { &[] };
                                if let Some(&cl) = dec.kept_cluster.get(kept) {
                                    let g = &mut exist_groups.entry(cl).or_insert_with(|| (c.net, Vec::new())).1;
                                    g.push(v);
                                    g.extend(ch.iter().map(|x| x.0));
                                }
                                if *dangling {
                                    exist_dang.insert(v);
                                    if let Some(d) = dir {
                                        cont_dirs.insert(v, *d);
                                        for &(u, _) in ch {
                                            cont_dirs.insert(u, *d);
                                        }
                                    }
                                    if !ch.is_empty() {
                                        lead_alt.insert(v, ch.to_vec());
                                    }
                                }
                            }
                        }
                        conn_of.push(i);
                        conns.push(Conn { net: c.net, pa: oa, pb: ob, a: va, b: vb, w: c.width as f64, s: c.clearance as f64 });
                        prio_w.push(c.width as f64);
                    }
                    (Err(e), _) | (_, Err(e)) => fail(&mut out, i, e),
                }
            }
            (ta, tb) => fail(&mut out, i, unsupported_ends(ta, tb)),
        }
    }
    // exist-term: the copper clusters with terminals on existing copper are one piece of their
    // net's copper before any wire (the hand copper joins them): every kept-end terminal on the
    // cluster, its pads and vias. A connection from it starts at any of them (net trees, D5),
    // except one whose planned end is a dangling end: that one continues the end. The
    // decomposition picks the end only when it is the cluster's nearest port to the goal; a
    // nearer pad or via of the cluster takes the connection and the hand stub stays dangling
    // (known gap, decision D2; test known_gap_a_nearer_cluster_pad_takes_the_root).
    for (&cl, g) in exist_groups.iter_mut() {
        if let Some(pts) = fx.exist_cands.get(&cl) {
            for p in pts {
                if let Some(k) = b.kept_ends.iter().find(|k| k.net == g.0 && (k.at - *p).len() <= 2.0) {
                    g.1.extend(b.centre[k.obs]);
                }
            }
        }
        for (&pi, _) in dec.pad_cluster.iter().filter(|(_, &x)| x == cl) {
            if let Some(&o) = obs_of_pad.get(&pi) {
                g.1.extend(b.centre[o]);
            }
        }
        for (&vi, _) in dec.via_cluster.iter().filter(|(_, &x)| x == cl) {
            if let Some(&o) = b.via_obs.get(&vi) {
                g.1.extend(b.centre[o]);
            }
        }
        g.1.sort_unstable();
        g.1.dedup();
    }
    Sorted { out, conns, conn_of, prio_w, plane_reqs, exist_groups, exist_dang, cont_dirs, lead_alt }
}

/// The placing of one connection into the state (code-health CH-9, RA-15): P2's search with its
/// never-fail fallbacks and RA-2's forced set, with the context the placing closures of
/// `route_round_in` captured. Owns the round's connections (`conns`, `conn_of`).
pub(super) struct Placer<'a> {
    pub(super) opts: &'a Options,
    pub(super) dec: &'a crate::decompose::Decomposition,
    pub(super) pairs: &'a Pairs,
    pub(super) proj: &'a super::super::state::Projection,
    pub(super) conns: Vec<Conn>,
    pub(super) conn_of: Vec<usize>,
    pub(super) viol_mm: f64,
    pub(super) ws0: f64,
    pub(super) tree_free: bool,
    pub(super) pad_verts: BTreeMap<i32, Vec<(VertId, ObsId)>>,
    pub(super) rad: Vec<f64>,
    pub(super) smd_obs: Vec<bool>,
    pub(super) br_reward: f64,
    pub(super) smd_cost: f64,
    pub(super) pad_nm: f64,
    pub(super) exist_dang: BTreeSet<VertId>,
    pub(super) lead_alt: BTreeMap<VertId, Vec<(VertId, f64)>>,
    /// The connections placed without a legal path (4.3 never fail; reported, priced).
    pub(super) forced: std::cell::RefCell<BTreeSet<usize>>,
}

impl Placer<'_> {
    /// The ends' context of the net-tree search ([`tree::ends_of`]).
    fn ecx(&self) -> tree::EndsCtx<'_> {
        tree::EndsCtx { pads: &self.pad_verts, rad: &self.rad, junctions: self.tree_free, reward: self.br_reward, smd_cost: self.smd_cost, smd: &self.smd_obs, pad_nm: self.pad_nm }
    }
    pub(super) fn tier_of(&self, i: usize) -> u8 {
        self.dec.connections[i].tier
    }
    pub(super) fn weights(&self, rg: &Registry, c: &Conn, tier: u8, cap: usize) -> InitWeights {
        InitWeights { max_expansions: cap, ..InitWeights::from_registry(rg, &WireCtx { net: c.net, tier }) }
    }
    /// CB-3: the ends the placing search gives `wire` of connection `ci` (taken out of `st`): in a
    /// free net tree a junction end on the trunk that turns at it, or a pad end ([`tree::pad_end`]:
    /// through-pad reward, its traces' arms), as [`tree::ends_of`]; else the plain pad ends.
    fn wire_ends(&self, st: &State, ci: usize, wire: &super::super::state::Wire) -> [super::super::init::TreeEnd; 2] {
        let c = &self.conns[ci];
        let plain = super::super::init::TreeEnd::plain;
        if !self.tree_free || self.pairs.width.contains_key(&c.net) {
            return [plain(wire.a, wire.pa), plain(wire.b, wire.pb)];
        }
        let ecx = self.ecx();
        let end = |v: VertId, obs: ObsId| {
            if obs != NO_OBS {
                return tree::pad_end(st, &ecx, v, obs, [c.a, c.b]);
            }
            let trunk = st.wires.iter().enumerate().filter(|(_, x)| x.alive).find_map(|(tw, x)| x.turns.iter().find(|t| t.1 == v).map(|t| (tw, t.0)));
            trunk.map_or(plain(v, obs), |(tw, k)| tree::junction_end(st, &ecx, tw, k, v))
        };
        [end(wire.a, wire.pa), end(wire.b, wire.pb)]
    }
    /// CB-3: the one price (mm) of `wire` of connection `ci` along `path` (of `st` without it) under
    /// `rg`: the placing search's own cost of that path with the ends it gives the wire
    /// ([`super::super::moves::insert_price`]). The loop's keep reads it with the try's local
    /// registry. O(path x traversals + the net's copper for the ends).
    pub(super) fn path_price(&self, st: &State, ci: usize, wire: &super::super::state::Wire, path: &[(super::super::state::EdgeId, usize)], rg: &Registry) -> f64 {
        let c = Conn { a: wire.a, b: wire.b, pa: wire.pa, pb: wire.pb, ..self.conns[ci] };
        let ctx = WireCtx { net: c.net, tier: self.tier_of(self.conn_of[ci]) };
        super::super::moves::insert_price(st, &c, &self.wire_ends(st, ci, wire), wire, path, &wire.tris, rg, &ctx, (c.w + c.s) / self.ws0)
    }
    // One connection into the state: with a free net tree it joins the two components of its net
    // that its pads lie in (any pad or junction of them, multi-source search); else pad to pad.
    fn insert_conn(&self, st: &mut State, c: &Conn, w: &InitWeights) -> Option<WireId> {
        let Placer { tree_free, pairs, ref exist_dang, ref lead_alt, proj, ws0, ref conns, ref conn_of, dec, .. } = *self;
        let ecx = self.ecx();
        // D7: a pair's wire runs pad pair to pad pair (no branch onto the pair's own copper).
        if tree_free && !pairs.width.contains_key(&c.net) {
            let comp = tree::components(st, c.net);
            let (ca, cb) = (tree::comp_of(&comp, c.a), tree::comp_of(&comp, c.b));
            // r6: planned pads joined only through a pour terminal are not joined (the fill does
            // not reach a far-terminal pad): the wire goes pad to pad, as before r3 (esp U2.8)
            let pour_terms: BTreeSet<VertId> = conns.iter().zip(conn_of).filter(|(x, &i)| x.net == c.net && matches!(dec.connections[i].to.kind, crate::decompose::TermKind::Pour(_))).map(|(x, _)| x.b).collect();
            let to = if ca == cb && tree::pour_joined_only(st, c.net, c.a, c.b, &pour_terms) { Vec::new() } else { tree::apart(&comp, ca, cb, conns.iter().filter(|x| x.net == c.net).flat_map(|x| [x.a, x.b])) };
            if !to.is_empty() {
                let mut src = tree::ends_of(st, &ecx, c.net, &comp, ca, c.w, c.s, [c.a, c.b]);
                let mut dst: Vec<super::super::init::TreeEnd> = to.iter().flat_map(|&k| tree::ends_of(st, &ecx, c.net, &comp, k, c.w, c.s, [c.a, c.b])).collect();
                // exist-term: a connection whose planned end is a dangling end (the decomposition
                // picked it as the cluster's nearest port) continues that end: the search starts
                // at its lead alone, not at another vertex of the cluster that may be cheaper
                // (test a_dangling_end_the_decomposition_picked_stays_the_root_behind_a_wall).
                // tw4 T3 (`dangling_lead_choice`): at any start point its lead offers. The lead up to
                // it is not priced (as the fixed lead: it continues the hand track); the search
                // prices the length from it and the `dangling_turn` there, so a lead pointing
                // past its target is cut where going on costs more than turning.
                for (v, ends) in [(c.a, &mut src), (c.b, &mut dst)] {
                    // a destination moved off the planned pad's component has no lead to keep
                    if !exist_dang.contains(&v) || (v == c.b && ca == cb) {
                        continue;
                    }
                    match lead_alt.get(&v) {
                        Some(alt) => ends.retain(|e| alt.iter().any(|x| x.0 == e.v)),
                        None => ends.retain(|e| e.v == v),
                    }
                }
                // The branch reward, the SMD assembly cost and the junction angle are priced in the
                // search (social factors): a sharp or costly branch loses to a separate path.
                if crate::dbg::on("TOPO_TREEDBG") {
                    // Debug: the cost of every single source end on its own.
                    for (k, e) in src.iter().enumerate() {
                        let one = st.search_tree(c, std::slice::from_ref(e), &dst, w, (c.w + c.s) / ws0, None);
                        eprintln!("TREEDBG net {} src {k} v {} at ({:.3},{:.3}) on {:?} adj {:.2}: {:?}", c.net, e.v, proj.pos[e.v].x / 1e6, -proj.pos[e.v].y / 1e6, e.on, e.adj, one.map(|p| (p.0 .0.len(), p.2)));
                    }
                }
                let ((path, tris), i, j) = st.search_tree(c, &src, &dst, w, (c.w + c.s) / ws0, None)?;
                let (sa, sb) = (src[i], dst[j]);
                if crate::dbg::on("TOPO_T3DBG") {
                    // Debug (tw4 T3): the start a continued dangling end's search took on its lead.
                    for (v, e) in [(c.a, sa), (c.b, sb)] {
                        if let Some(alt) = lead_alt.get(&v) {
                            let t = alt.iter().find(|x| x.0 == e.v).map_or(-1.0, |x| x.1);
                            let l = alt.last().map_or(0.0, |x| x.1);
                            eprintln!("T3DBG net {} end ({:.3}, {:.3}) lead {:.3} mm start t {:.3} mm{}", c.net, proj.pos[v].x / 1e6, -proj.pos[v].y / 1e6, l / 1e6, t / 1e6, if t < l - 1.0 { " SHORTENED" } else { "" });
                        }
                    }
                }
                for e in [sa, sb] {
                    if let Some((tw, k)) = e.on {
                        st.add_turn(tw, k, e.v);
                    }
                }
                let wire = super::super::state::Wire { net: c.net, w: c.w, s: c.s, a: sa.v, b: sb.v, pa: sa.obs, pb: sb.obs, turns: Vec::new(), passes: Vec::new(), tris: Vec::new(), alive: true };
                return Some(st.insert(wire, &path, tris));
            }
        }
        st.route_conn(c, w, (c.w + c.s) / ws0).map(|x| x.0)
    }
    fn route_one_raw(&self, st: &mut State, ci: usize, cap: usize, wire_conn: &mut Vec<usize>, rg: &Registry, wall: f64) -> bool {
        let Placer { ref conns, ref conn_of, proj, opts, .. } = *self;
        let c = &conns[ci];
        // A path longer than `detour_factor` x the straight distance is a detour: search again with
        // cheaper crossings and layer fixings (P3 resolves a crossing with a via; a detour of many times the
        // connection's length is worse than that), the cheapest last.
        // Present cost kept level with the history (BoxRouter 2.0, Cho et al. 2009, §4.2 eq. 4,
        // p. 32:8-9: alpha = max history / present weight each round), so a passage over-full
        // now never gets cheaper than one that was over-full before (M-B2).
        let h_max = st.history.iter().copied().fold(0.0, f64::max);
        for (attempt, cross_scale) in [1.0, 0.25, 0.0].into_iter().enumerate() {
            let mut w = self.weights(rg, c, self.tier_of(conn_of[ci]), cap);
            w.overflow_mm = w.overflow_mm.max(w.congestion_mm * h_max);
            w.cross_mm *= cross_scale;
            w.smd_over_mm *= cross_scale;
            w.forced_layer_mm *= cross_scale;
            w.wall_mm = wall;
            let Some(wid) = self.insert_conn(st, c, &w) else { return false };
            if wire_conn.len() <= wid {
                wire_conn.resize(wid + 1, usize::MAX);
            }
            wire_conn[wid] = ci;
            let straight = (proj.pos[st.wires[wid].b] - proj.pos[st.wires[wid].a]).len().max(1.0);
            let len: f64 = st.wire_len(wid);
            if opts.detour_factor <= 0.0 || len <= opts.detour_factor * straight || attempt == 2 {
                return true;
            }
            tree::remove_wire(st, wid);
        }
        true
    }
    pub(super) fn route_one(&self, st: &mut State, ci: usize, cap: usize, wire_conn: &mut Vec<usize>, rg: &Registry) -> bool {
        self.route_one_raw(st, ci, cap, wire_conn, rg, 0.0)
    }
    // 4.3 never fail (`initial = "once"`): the search, the search with four times the cap, the
    // search through walls at the `violation` price, then any sequence of triangles; the wire is
    // always made (it is the optimiser's to improve). Each connection placed without a legal
    // path is listed in `forced` (reported). Then its double crossings are removed (Polubasov
    // 2010: after every wire). False only when the two pads lie in parts of the board no edge
    // joins.
    // RA-2: `place` owns the set: the connection it lays again is out of it until the fallback
    // lays it; a wire a legal search lays again (relay, crossing rules, P4 moves: `unforce`)
    // takes its connection out too.
    pub(super) fn place(&self, st: &mut State, ci: usize, cap: usize, wire_conn: &mut Vec<usize>, rg: &Registry) -> bool {
        let Placer { ref conns, ref conn_of, viol_mm, ws0, ref forced, .. } = *self;
        forced.borrow_mut().remove(&conn_of[ci]);
        let n0 = st.wires.len();
        let ok = self.route_one(st, ci, cap, wire_conn, rg) || self.route_one(st, ci, cap * 4, wire_conn, rg) || {
            let r = self.route_one_raw(st, ci, cap * 4, wire_conn, rg, viol_mm) || {
                let c = &conns[ci];
                match st.any_path(c) {
                    Some((path, tris)) => {
                        let wire = super::super::state::Wire { net: c.net, w: c.w, s: c.s, a: c.a, b: c.b, pa: c.pa, pb: c.pb, turns: Vec::new(), passes: Vec::new(), tris: Vec::new(), alive: true };
                        let wid = st.insert(wire, &path, tris);
                        if wire_conn.len() <= wid {
                            wire_conn.resize(wid + 1, usize::MAX);
                        }
                        wire_conn[wid] = ci;
                        true
                    }
                    None => false,
                }
            };
            if r {
                forced.borrow_mut().insert(conn_of[ci]);
            }
            r
        };
        if ok && st.wires.len() > n0 {
            let (_, touched) = st.uncross_from_touched(st.wires.len() - 1, 1000);
            // 4.3c: the wires of a double-crossing removal are laid anew, kept when cheaper
            // (Polubasov 2010, «Начальная трассировка»).
            if st.relay_after_uncross && !touched.is_empty() {
                let wc = wire_conn.clone();
                let relay_of = |w: usize| {
                    let ci = wc.get(w).copied().filter(|&ci| ci != usize::MAX)?;
                    let c = conns[ci];
                    Some((c, self.weights(rg, &c, self.tier_of(conn_of[ci]), cap), (c.w + c.s) / ws0))
                };
                for (old, new) in st.relay(&touched, 1000, &relay_of) {
                    if wire_conn.len() <= new {
                        wire_conn.resize(new + 1, usize::MAX);
                    }
                    wire_conn[new] = wire_conn[old];
                    forced.borrow_mut().remove(&conn_of[wire_conn[new]]);
                }
            }
        }
        ok
    }
    // RA-2: the connections of the wires a legal search laid from wire id `from` on are not forced.
    pub(super) fn unforce(&self, st: &State, wire_conn: &[usize], from: WireId) {
        let Placer { ref conn_of, ref forced, .. } = *self;
        for w in (from..st.wires.len()).filter(|&w| st.wires[w].alive) {
            if let Some(c) = conn_of_wire(wire_conn, conn_of, w) {
                forced.borrow_mut().remove(&c);
            }
        }
    }
}

/// P3's layer assignment (code-health CH-9, RA-15): the whole-board and the local layering with the
/// junction fix-up, with the context their closures captured. Owns the packer, the stretch cache and
/// the loop's work counters.
pub(super) struct Layerer<'a> {
    pub(super) lp: LayerParams,
    // boxed: FinalCap keys the packer by address and the Layerer moves out of plan_phase
    pub(super) packer: Box<Packer<'a>>,
    /// loop-local Step A (profile F9): the untouched wires' stretches and via sites are taken from
    /// the last layering instead of searched again (exact, [`layers::StretchCache`]).
    pub(super) scache: layers::StretchCache,
    /// loop-local: the deterministic work counters of the TopoR loop (whole-board layerings and
    /// measures, local layerings and their sizes), read per cycle.
    pub(super) lctr: LoopCtr,
    pub(super) n_sig: usize,
    pub(super) bottom: i32,
    pub(super) tree_free: bool,
    pub(super) b: &'a board::Board,
}

impl Layerer<'_> {
    /// The junction fix-up after a layering (on the trees of the `free` wires; None = every tree).
    fn fix_tees(&self, st: &State, lp: &LayerParams, lr: &mut layers::LayerReport, free: Option<&[bool]>) {
        let (bottom, scache_ref) = (self.bottom, Some(&self.scache));
        let mut evl = lr.events.clone();
        evl.resize(st.wires.len(), Vec::new());
        lr.mask.resize(st.wires.len(), Vec::new());
        lr.partner.resize(st.wires.len(), Vec::new());
        tree::fix_layers_only(st, &mut evl, &mut lr.mask, &mut lr.partner, bottom, free);
        layers::relabel_cached(st, &evl, lp, lr, scache_ref);
    }
    /// The taut paths' crossing directions ([`Packer::taut_dirs`]).
    pub(super) fn dirs_of(&self, st: &State) -> Vec<Vec<Vec2>> {
        self.packer.taut_dirs(st)
    }
    /// P3 with the junctions' tee rule: the trunk keeps one layer through a junction and the
    /// branch ends on it. Two layers: inside P3, a tee is one layer domain (D6b); more layers: a
    /// fix-up after P3 (D5).
    /// `ties` != 0: a random choice among the equal layerings (the TopoR loop, 5.2); 0 = as before.
    pub(super) fn assign_t(&self, st: &State, ties: u64) -> layers::LayerReport {
        let Layerer { lp, ref packer, ref lctr, b, tree_free, .. } = *self;
        let (scache_ref, proj) = (Some(&self.scache), &b.proj);
        lctr.layer_global.set(lctr.layer_global.get() + 1);
        let lp = LayerParams { ties, ..lp };
        let mut lr = layers::assign_cached(st, &|ob| b.smd_layer(ob), &lp, Some(packer), scache_ref);
        if tree_free && proj.n_layers != 2 && st.wires.iter().any(|w| w.alive && !w.turns.is_empty()) {
            self.fix_tees(st, &lp, &mut lr, None);
        }
        lr
    }
    /// loop-local Step B: the layering of a state whose wires outside `held.free` keep the layers of
    /// `held.prev` ([`layers::assign_local`]); the junction fix-up only on the free trees.
    pub(super) fn assign_l(&self, st: &State, ties: u64, held: &layers::Held) -> layers::LayerReport {
        let Layerer { lp, ref packer, ref lctr, b, tree_free, .. } = *self;
        let (scache_ref, proj) = (Some(&self.scache), &b.proj);
        lctr.layer_local.set(lctr.layer_local.get() + 1);
        let lp = LayerParams { ties, ..lp };
        let mut lr = layers::assign_local(st, &|ob| b.smd_layer(ob), &lp, Some(packer), scache_ref, held);
        if tree_free && proj.n_layers != 2 && st.wires.iter().enumerate().any(|(w, wi)| wi.alive && !wi.turns.is_empty() && held.is_free(w)) {
            self.fix_tees(st, &lp, &mut lr, Some(held.free));
        }
        lr
    }
}

/// The TopoR loop's measure of a plan (5.2: the predicted violations) and the local judge of a move
/// (loop-local Step B), with the context their closures captured (code-health CH-9, RA-15).
pub(super) struct Judge<'a, 'b> {
    pub(super) model: &'a BoardModel,
    pub(super) opts: &'a Options,
    pub(super) lay: &'b Layerer<'a>,
    pub(super) forced: &'b std::cell::RefCell<BTreeSet<usize>>,
    pub(super) overflow_mm: f64,
    /// graded-nosite-pick (`[optimize] nosite_depth`): the weight of the vias' shortfall
    /// ([`CapModel::nosite_depth`]); 0 = every via without a site counts 1 (main before it).
    pub(super) nosite_k: f64,
    /// tw4 T1 (`[factors] neck_depth`): the neck-depth part of the measure, as a share of the
    /// violation weight (graded only: price = viol_mm x graded).
    pub(super) neck_k: f64,
    /// CB-3: 1 / the violation weight: the labelling's via squeeze (mm) as a graded part
    /// ([`super::super::optimise::MeasureParts::sq`]).
    pub(super) sq_k: f64,
    /// tw4-r2 (3) (`[capacity] pour_cuts`): the pour terminals the plan's copper cuts off
    /// ([`super::pourplan`]), against the board's own cut-off pads before routing.
    pub(super) pour_base: Option<&'b super::super::pourplan::PourBase>,
    pub(super) local_depth: usize,
    pub(super) local_check: bool,
}

impl Judge<'_, '_> {
    /// par-refine item 3 (`[optimize] measure_reuse`): the per-edge model's violations come from
    /// the layer refinement's final model when it was taken for this packer, bottom layer,
    /// price, state and labels ([`super::super::refine::FinalCap`]); otherwise the model is built.
    fn reused(&self, st: &State, lr: &layers::LayerReport) -> Option<((usize, f64), f64, f64)> {
        let Judge { opts, lay, overflow_mm, .. } = *self;
        let (packer, bottom) = (&*lay.packer, lay.bottom);
        let f = lr.fin_cap.filter(|_| opts.measure_reuse)?;
        if f.packer != packer as *const Packer as usize {
            super::super::refine::meter::REUSE_PTR_MISS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        (f.packer == packer as *const Packer as usize && f.bottom == bottom && f.price == overflow_mm.to_bits() && f.key == super::super::refine::cap_key(st, &lr.events)).then_some((f.viol, f.depth, self.sq_k * f.sq))
    }
    fn depth_of(&self, cm: &CapModel, evl: &[Vec<(usize, f64, i32)>]) -> f64 {
        let nosite_k = self.nosite_k;
        if nosite_k > 0.0 { nosite_k * cm.nosite_depth(evl) } else { 0.0 }
    }
    fn pour_of(&self, st: &State, evl: &[Vec<(usize, f64, i32)>]) -> (usize, f64) {
        let Judge { model, lay, pour_base, .. } = *self;
        let (packer, b, bottom) = (&*lay.packer, lay.b, lay.bottom);
        match pour_base {
            Some(pb) if pb.any => super::super::pourplan::pour_cuts(model, &super::super::pourplan::plan_items(st, packer, b, evl, bottom), pb),
            _ => (0, 0.0),
        }
    }

    /// tw4-r2 (3): the cut-off pour pieces of the plan with the wires bounding them (the plan's
    /// places of its predicted violations).
    fn pour_comps_fn(&self, st: &State, evl: &[Vec<(usize, f64, i32)>]) -> Vec<super::super::pourplan::CutComp> {
        let Judge { model, lay, pour_base, .. } = *self;
        let (packer, b, bottom) = (&*lay.packer, lay.b, lay.bottom);
        match pour_base {
            Some(pb) if pb.any => super::super::pourplan::cut_components(model, &super::super::pourplan::plan_items(st, packer, b, evl, bottom), pb),
            _ => Vec::new(),
        }
    }

    /// 5.2 (price = criterion): the predicted violations of a state with its layering, the one
    /// measure the archive counts (errors) and every loop move pays at the `violation` weight
    /// ([`Predicted`]): the capacity model's over-full edge-layers
    /// and vias without a site, graded by how far over; the crossings no layer separates; the
    /// connections placed without a legal path; the traversals through foreign copper (Q14b,
    /// [`foreign_copper`]: a short when drawn).
    pub(super) fn measure(&self, st: &State, lr: &layers::LayerReport) -> Predicted {
        let Judge { opts, lay, forced, overflow_mm, nosite_k, neck_k, sq_k, pour_base, .. } = *self;
        let (packer, bottom, lctr) = (&*lay.packer, lay.bottom, &lay.lctr);
        let _pg = super::super::prof::g(super::super::prof::K::Measure);
        let pour = if pour_base.is_some() {
            super::super::pourplan::meter::GLOBAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.pour_of(st, &lr.events)
        } else {
            (0, 0.0)
        };
        let neck = if neck_k > 0.0 { neck_k * st.neck_depth(None) } else { 0.0 };
        // tw4 fix round 2 (verifier F2, test hook): the neck-depth part of the last whole-board measure.
        super::super::optimise::neckcheck::LAST.store(neck.to_bits(), std::sync::atomic::Ordering::Relaxed);
        let pred = |viol: (usize, f64), depth: f64, sq: f64| Predicted::of(viol, lr.unlayerable.len(), forced.borrow().len()).with_foreign(foreign_copper(st, &layers_now(st, &lr.events, bottom))).with_neck(neck).with_pour(pour).with_nosite(depth).with_sq(sq).ranked_by(opts);
        if let Some((v, d, sq)) = self.reused(st, lr) {
            return pred(v, nosite_k * d, sq);
        }
        LoopCtr::add(&lctr.measure_global, 1);
        let dirs = lay.dirs_of(st);
        let cm = CapModel::new(st, packer, &dirs, &lr.events, bottom, overflow_mm);
        pred(cm.violations(), self.depth_of(&cm, &lr.events), sq_k * cm.squeeze())
    }

    /// plan-dots: the places of a plan's predicted violations, for its sketch (built only while
    /// the caller shows sketches, [`Sp::plan_sketch`]): the measure's capacity model built
    /// afresh (the refinement's final model, which the measure may reuse, is the same model),
    /// the meters off; nothing of it feeds back into the run.
    pub(super) fn places(&self, st: &State, lr: &layers::LayerReport) -> super::super::compass::PlanPlaces {
        let Judge { lay, forced, overflow_mm, .. } = *self;
        let (packer, bottom) = (&*lay.packer, lay.bottom);
        super::super::refine::meter::suspended(|| {
            let dirs = lay.dirs_of(st);
            let cm = CapModel::new(st, packer, &dirs, &lr.events, bottom, overflow_mm);
            super::super::compass::plan_places(st, lr, &cm, bottom, forced.borrow().len(), &self.pour_comps_fn(st, &lr.events))
        })
    }

    /// loop-local Step B (`[optimize] loop_judge = "local"`, docs/dev/design/loop-local.md): a
    /// move that took the wires `gone` out of the state `saved` (layered as `prev`, measured as
    /// `pred`) and laid `new` is layered locally and priced by what changes. F (the free wires) =
    /// `new`, the different-net wires `gone` crossed (their layering's partners and unlayerable
    /// pairs) and the wires `new` crosses, `[optimize] local_depth` rings deep, closed over the
    /// junctions (a tee keeps one layer); every other wire keeps its events and labels
    /// ([`layers::assign_local`]; Dayan 1997 pp. 55-57: "only the optimal candidate assignments
    /// for the 2-Nets affected by this assignment are recomputed"). The predicted violations
    /// change by the difference, before and after, of the capacity model over W (every wire with
    /// a pass on an edge an F wire passes, before or after: on those edges the model is
    /// complete, on the others W's passes are the same on both sides), of the foreign copper of
    /// F, and by the exact unlayerable and forced counts; the vias are the new layering's.
    /// Polubasov 2010 «Оптимизация расслоения»: the whole board is layered again once per
    /// cycle (stage 2), the escape from the local optima of this local layering.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn local_judge(&self, st: &mut State, saved: &super::super::state::Topology, gone: &[WireId], new: &[WireId], prev: &layers::LayerReport, pred: &Predicted, ties: u64) -> (layers::LayerReport, Predicted) {
        let Judge { opts, lay, forced, overflow_mm, nosite_k, neck_k, sq_k, pour_base, local_depth, local_check, .. } = *self;
        let (packer, bottom, lctr) = (&*lay.packer, lay.bottom, &lay.lctr);
        let nw = st.wires.len();
        // The wires the move changed besides the ones it took out and laid: laying a branch
        // turns its trunk at the junction (`State::add_turn`), taking one out drops that turn
        // (`tree::remove_wire`), a wire may die. Each counts as taken out and laid again, so
        // its own events and those of the wires it crosses are built afresh.
        let (mut gone_v, mut new_v) = (gone.to_vec(), new.to_vec());
        let mut changed = 0usize;
        for (w, a) in saved.wires().iter().enumerate() {
            if !a.alive || gone.contains(&w) || w >= nw {
                continue;
            }
            let b = &st.wires[w];
            if !b.alive || a.tris != b.tris || a.turns != b.turns || a.passes.len() != b.passes.len() {
                if local_check {
                    let how = if !b.alive { "died" } else if a.tris != b.tris { "path" } else if a.turns != b.turns { "turns" } else { "passes" };
                    eprintln!("LOOPLOCAL changed wire {w} (net {}): {how}; move gone {gone:?} new {new:?}", a.net);
                }
                changed += 1;
                gone_v.push(w);
                if b.alive {
                    new_v.push(w);
                }
            }
        }
        // A double-crossing swap of the placing (`State::uncross_from_touched`, also when the
        // relay after it keeps the old lay) changes the pass order of the wires that took part
        // and so their crossings with held wires, path and passes unchanged: each is laid out
        // again too, or a held-held crossing would keep its stale events (an unpriced crossing).
        let mut took: Vec<WireId> = st.took_part.iter().copied().filter(|&w| w < nw && w < saved.wires().len() && saved.wires()[w].alive && st.wires[w].alive).collect();
        took.sort_unstable();
        took.dedup();
        for w in took {
            if !gone_v.contains(&w) {
                if local_check {
                    eprintln!("LOOPLOCAL changed wire {w} (net {}): order; move gone {gone:?} new {new:?}", st.wires[w].net);
                }
                changed += 1;
                gone_v.push(w);
                new_v.push(w);
            }
        }
        LoopCtr::add(&lctr.local_changed, changed);
        let (gone, new) = (&gone_v[..], &new_v[..]);
        let mut free = vec![false; nw];
        let net_of = |w: WireId| st.wires[w].net;
        let mut ring: Vec<WireId> = Vec::new();
        let mark = |free: &mut Vec<bool>, ring: &mut Vec<WireId>, w: WireId| {
            if w < nw && st.wires[w].alive && !free[w] {
                free[w] = true;
                ring.push(w);
            }
        };
        for &n in new {
            if n < nw {
                free[n] = true;
            }
        }
        for &o in gone {
            let no = net_of(o);
            for &(p, _) in prev.partner.get(o).into_iter().flatten().flatten() {
                if p < nw && st.wires[p].net != no {
                    mark(&mut free, &mut ring, p);
                }
            }
        }
        for &(a, c) in &prev.unlayerable_w {
            if gone.contains(&a) {
                mark(&mut free, &mut ring, c);
            }
            if gone.contains(&c) {
                mark(&mut free, &mut ring, a);
            }
        }
        let mut front: Vec<WireId> = new.iter().copied().filter(|&n| n < nw && st.wires[n].alive).collect();
        for d in 0..local_depth {
            let mut next = Vec::new();
            for &w in &front {
                let nwn = net_of(w);
                for x in st.crossings(w) {
                    if st.wires[x.other].net != nwn {
                        mark(&mut free, &mut next, x.other);
                    }
                }
            }
            if d == 0 {
                next.append(&mut ring);
            }
            front = next;
        }
        let js = tree::junctions(st);
        loop {
            let mut changed = false;
            for &(br, _, t, _, _) in &js {
                if br < nw && t < nw && free[br] != free[t] {
                    free[br] = true;
                    free[t] = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let held = layers::Held { prev, free: &free };
        let lr = lay.assign_l(st, ties, &held);
        // The model's wires W, after and before.
        let mut w_after = layers::neighbourhood(st, &free);
        // tw4 T2: with the via cuts, every wire their changed terms involve (both states).
        let or = |a: &mut Vec<bool>, b: Vec<bool>| a.iter_mut().zip(b).for_each(|(x, y)| *x |= y);
        let mut vfocus: Vec<bool> = Vec::new();
        if opts.via_cuts {
            let (m, f) = layers::via_neighbourhood_x(st, &free, &lr.events, opts.pad_exits);
            or(&mut w_after, m);
            vfocus = f;
        }
        let after = st.take_topology();
        st.restore(saved.clone());
        let nb = st.wires.len();
        let free_b: Vec<bool> = (0..nb).map(|w| free.get(w).copied().unwrap_or(false) || gone.contains(&w)).collect();
        let mut w_before = layers::neighbourhood(st, &free_b);
        if opts.via_cuts {
            let (m, f) = layers::via_neighbourhood_x(st, &free_b, &prev.events, opts.pad_exits);
            or(&mut w_before, m);
            // One focus for both states (the union), so a term is priced on both sides or on none.
            vfocus.resize(vfocus.len().max(f.len()), false);
            or(&mut vfocus, f);
        }
        let wm: Vec<bool> = (0..nw.max(nb)).map(|w| w_after.get(w).copied().unwrap_or(false) || w_before.get(w).copied().unwrap_or(false)).collect();
        // graded-nosite-pick: with the model's no-site shortfall part (`nosite_k` x depth).
        // shortcut: a pair partner outside the model wires is not seen (vpts of non-model wires are empty); the whole measure sees it at the next sync.
        let cap_of = |st: &State, evl: &[Vec<(usize, f64, i32)>], only: &[bool]| -> ((usize, f64), f64, f64) {
            let only = &only[..st.wires.len().min(only.len())];
            let dirs = packer.taut_dirs_only(st, only);
            let cm = if opts.via_cuts {
                let fo: Vec<bool> = (0..st.wires.len()).map(|w| vfocus.get(w).copied().unwrap_or(false)).collect();
                CapModel::new_only_focus(st, packer, &dirs, evl, bottom, overflow_mm, only, &fo)
            } else {
                CapModel::new_only(st, packer, &dirs, evl, bottom, overflow_mm, only)
            };
            (cm.violations(), self.depth_of(&cm, evl), sq_k * cm.squeeze())
        };
        let (cap_b, ns_b, sq_b) = cap_of(st, &prev.events, &wm);
        // tw4 fix round 2 (verifier F1, test hook): the same change judged with every model wire in focus.
        let focus_check = opts.via_cuts && super::super::refine::viacheck::FOCUS_ON.load(std::sync::atomic::Ordering::Relaxed);
        let cap_all = |st: &State, evl: &[Vec<(usize, f64, i32)>]| -> (usize, f64) {
            let only = &wm[..st.wires.len().min(wm.len())];
            let dirs = packer.taut_dirs_only(st, only);
            let fo = vec![true; st.wires.len()];
            CapModel::new_only_focus(st, packer, &dirs, evl, bottom, overflow_mm, only, &fo).violations()
        };
        let all_b = if focus_check { cap_all(st, &prev.events) } else { (0, 0.0) };
        let nd_b = if neck_k > 0.0 { st.neck_depth(Some(&wm)) } else { 0.0 };
        let fc_b = foreign_copper_only(st, &layers_now_only(st, &prev.events, bottom, Some(&free_b)), Some(&free_b));
        st.restore(after);
        let (cap_a, ns_a, sq_a) = cap_of(st, &lr.events, &wm);
        if focus_check {
            // the focus cut is exact for the change (after - before), not for each side's total
            let all_a = cap_all(st, &lr.events);
            let (dn, dg) = (cap_a.0 as i64 - cap_b.0 as i64, cap_a.1 - cap_b.1);
            let (an, ag) = (all_a.0 as i64 - all_b.0 as i64, all_a.1 - all_b.1);
            use std::sync::atomic::Ordering::Relaxed;
            super::super::refine::viacheck::FOCUS_CHECKED.fetch_add(1, Relaxed);
            if dn != an || (dg - ag).abs() > 1e-6 * (1.0 + ag.abs()) {
                super::super::refine::viacheck::FOCUS_BAD.fetch_add(1, Relaxed);
            }
        }
        let nd_a = if neck_k > 0.0 { st.neck_depth(Some(&wm)) } else { 0.0 };
        let fc_a = foreign_copper_only(st, &layers_now_only(st, &lr.events, bottom, Some(&free)), Some(&free));
        let (nf, nm) = (free.iter().filter(|&&f| f).count(), wm.iter().filter(|&&f| f).count());
        LoopCtr::add(&lctr.local_free, nf);
        LoopCtr::add(&lctr.local_model, nm);
        let pp = pred.parts;
        let du = |base: usize, a: usize, b: usize| (base + a).saturating_sub(b);
        let parts = super::super::optimise::MeasureParts {
            cap: (du(pp.cap.0, cap_a.0, cap_b.0), (pp.cap.1 + cap_a.1 - cap_b.1).max(0.0)),
            unlayerable: lr.unlayerable.len(),
            forced: forced.borrow().len(),
            foreign: (du(pp.foreign.0, fc_a.0, fc_b.0), (pp.foreign.1 + fc_a.1 - fc_b.1).max(0.0), du(pp.foreign.2, fc_a.2, fc_b.2)),
            neck: if neck_k > 0.0 { (pp.neck + neck_k * (nd_a - nd_b)).max(0.0) } else { 0.0 },
            nosite: if nosite_k > 0.0 { (pp.nosite + ns_a - ns_b).max(0.0) } else { 0.0 },
            sq: (pp.sq + sq_a - sq_b).max(0.0),
            // tw4-r2 (3): the pour term of the state after the move, whole (a ring is no local
            // thing: the cut-off component is decided by the whole board's copper).
            pour: if pour_base.is_some() {
                super::super::pourplan::meter::LOCAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                self.pour_of(st, &lr.events)
            } else {
                (0, 0.0)
            },
        };
        let p = Predicted::from_parts(parts, opts);
        if local_check {
            let f = layers::partner_faults(st, &lr);
            LoopCtr::add(&lctr.local_faults, f.len());
            let (_, hh) = layers::unpriced_crossings(st, &lr, bottom, Some(&free));
            LoopCtr::add(&lctr.local_unpriced, hh);
            let stale = layers::stale_held_events(st, prev, &free);
            LoopCtr::add(&lctr.local_stale, stale);
            if stale > 0 {
                eprintln!("LOOPLOCAL stale held events {stale}; gone {gone:?} new {new:?} changed {changed}");
            }
            if hh > 0 {
                eprintln!("LOOPLOCAL unpriced held-held crossings {hh}; gone {gone:?} new {new:?} changed {changed}");
            }
            if !f.is_empty() {
                eprintln!("LOOPLOCAL partner faults {} (first {:?}); gone {gone:?} new {new:?} changed {changed}", f.len(), &f[..f.len().min(5)]);
            }
        }
        (lr, p)
    }
}

/// The plan's moving parts handed from phase to phase: the state, its connections per wire, its
/// layering, the reroute counters and ripped wires, the outcomes and whether a stop cut the plan.
pub(super) struct PlanState<'a> {
    pub(super) st: State<'a>,
    pub(super) wire_conn: Vec<usize>,
    pub(super) lr: layers::LayerReport,
    /// Reroute counter per connection: the P4 moves pay the `reroute` factor's price for it.
    /// (Measured: ripping the least moved wires first in the negotiated rip-up routed fewer
    /// connections on a 2-layer badge and qmtech, so the rip order stays routed-last first.)
    pub(super) reroutes: Vec<u32>,
    /// Wires taken out and routed again in this whole route (the `max_ripped` work cap).
    pub(super) ripped_total: usize,
    pub(super) out: Vec<Outcome>,
    pub(super) timed_out: bool,
}

/// The plan's context after P3 (code-health CH-9, RA-15): the [`Placer`] and the [`Layerer`], the
/// P4 order and prices, the crossing rules' wires and counters, with the run's stop tests.
pub(super) struct PlanCtx<'a, 'r> {
    pub(super) placer: Placer<'a>,
    pub(super) layerer: Layerer<'a>,
    pub(super) rank: Vec<usize>,
    /// Crossing rules (M-B2, [`super::super::xrules`]): clinches at terminals, double crossings that
    /// enclose an obstacle and crossings that cannot be layered are re-planned locally: the pair
    /// is taken out and routed again in the rule's order (`Topo::try_joint`, kept when the pair's
    /// social-factor price drops); the whole pass is kept when the plan's score gets better.
    pub(super) tiers: Vec<u8>,
    pub(super) tree_wires: BTreeSet<WireId>,
    /// found, tried, resolved, passes kept
    pub(super) xstats: std::cell::Cell<[usize; 4]>,
    /// The P4 keeps and the loop judge a plan by one evaluation ([`PlanCtx::evaluate`], CB-3 /
    /// RA-3): the board objective's value of the plan's criteria plus the `violation` weight per
    /// predicted violation of the loop's measure ([`Judge::measure`]) (M0: one price S = sum k_i
    /// x_i, Polubasov 2010 «Оптимизация разводки»; the archive judges the variants).
    pub(super) obj: Objective,
    pub(super) overflow_mm: f64,
    pub(super) via_area_mm: f64,
    /// The `violation` weight (mm per predicted violation).
    pub(super) viol_mm: f64,
    pub(super) model: &'a BoardModel,
    /// tw4-r2 (3) (`[capacity] pour_cuts`): the board's own cut-off pads before routing, built once
    /// for the measure ([`Judge::pour_base`]).
    pub(super) pour_base: Option<super::super::pourplan::PourBase>,
    pub(super) ws0: f64,
    pub(super) cap: usize,
    pub(super) opts: &'a Options,
    pub(super) reg: &'r Registry,
    pub(super) rstop: &'r RoundStop<'a>,
    pub(super) round: usize,
}

impl<'a> PlanCtx<'a, '_> {
    /// The loop's measure and local judge over this plan's layerer (one for P4 and the loop).
    pub(super) fn judge(&self) -> Judge<'a, '_> {
        let (opts, viol_mm) = (self.opts, self.viol_mm);
        Judge {
            model: self.model,
            opts,
            lay: &self.layerer,
            forced: &self.placer.forced,
            overflow_mm: self.overflow_mm,
            nosite_k: opts.nosite_depth.max(0.0),
            neck_k: if viol_mm > 0.0 { self.reg.weight("neck_depth").unwrap_or(0.0).max(0.0) / viol_mm } else { 0.0 },
            sq_k: if viol_mm > 0.0 { 1.0 / viol_mm } else { 0.0 },
            pour_base: self.pour_base.as_ref(),
            local_depth: opts.local_depth.max(1),
            local_check: crate::dbg::on("TOPO_LOCALCHECK"),
        }
    }
    /// The plan's criteria under its measure ([`plan_criteria`]); M0: the predicted violations
    /// are priced, never a hard gate.
    pub(super) fn score(&self, st: &State, lr: &layers::LayerReport) -> Criteria {
        plan_criteria(st, lr, self.judge().measure(st, lr), self.viol_mm, self.ws0, self.via_area_mm)
    }
    /// The one evaluation of a plan ([`evaluation`]). O(1).
    pub(super) fn evaluate(&self, c: &Criteria) -> f64 {
        evaluation(&self.obj, c, self.viol_mm)
    }
    pub(super) fn p4_better(&self, a: &Criteria, b: &Criteria) -> bool {
        self.evaluate(a) < self.evaluate(b) - 1e-6
    }
    fn xadd(&self, i: usize, n: usize) {
        let xstats = &self.xstats;
        let mut x = xstats.get();
        x[i] += n;
        xstats.set(x);
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn crossing_pass(&self, st: &mut State, wire_conn: &mut Vec<usize>, reroutes: &mut Vec<u32>, lr: &mut layers::LayerReport, ripped_total: &mut usize, stage: usize) {
        let PlanCtx { ref placer, ref layerer, ref tiers, ref tree_wires, ws0, cap, opts, reg, rstop, round, .. } = *self;
        let (conns, tree_free) = (&placer.conns, layerer.tree_free);
        let _pg = super::super::prof::g(super::super::prof::K::CrossingPass);
        if !opts.crossing_rules || rstop.expired() {
            return;
        }
        let tree_now: BTreeSet<WireId> = if tree_free { tree::junctions(st).iter().flat_map(|j| [j.0, j.2]).chain(tree_wires.iter().copied()).collect() } else { BTreeSet::new() };
        // Only plain pad-to-pad wires of their own connection are re-planned (a wire of a net
        // tree, or one that ends at another pad of its tree, keeps its place).
        let plain = |st: &State, wc: &[usize], w: WireId| {
            let wi = &st.wires[w];
            let Some(&ci) = wc.get(w) else { return false };
            wi.alive && ci != usize::MAX && wi.turns.is_empty() && wi.pa != NO_OBS && wi.pb != NO_OBS && !tree_now.contains(&w) && {
                let c = &conns[ci];
                (wi.a, wi.b) == (c.a, c.b) || (wi.a, wi.b) == (c.b, c.a)
            }
        };
        let pd = super::super::prof::g(super::super::prof::K::XrDetect);
        let mut pairs: Vec<super::super::xrules::Pair> = super::super::xrules::terminal_clinches(st);
        pairs.extend(super::super::xrules::double_crossings(st));
        for &(a, b) in &lr.unlayerable_pairs {
            pairs.push(super::super::xrules::Pair { first: a.min(b), second: a.max(b), kind: super::super::xrules::Kind::Unlayerable });
        }
        self.xadd(0, pairs.len());
        let pairs: Vec<_> = pairs.into_iter().filter(|p| plain(st, wire_conn, p.first) && plain(st, wire_conn, p.second)).collect();
        drop(pd);
        // The pass is judged as a group (its pairs re-planned together, then one layering and one
        // score), kept or undone as a whole.
        if pairs.is_empty() || rstop.expired() {
            return;
        }
        let pj = super::super::prof::g(super::super::prof::K::XrJudge);
        let before = self.score(st, lr);
        let saved = (st.clone(), wire_conn.clone(), reroutes.clone(), lr.clone(), *ripped_total);
        let n0 = st.wires.len();
        drop(pj);
        let pr = super::super::prof::g(super::super::prof::K::XrReplan);
        let mut topo = Topo {
            max_evals: opts.max_moves.max(1),
            ripped: *ripped_total,
            max_ripped: opts.max_ripped,
            ..Topo::new(reg.fluctuated(seed_of(opts.seed, round, 2000 + stage), opts.fluctuation), conns.clone(), tiers.clone(), wire_conn.clone(), reroutes.clone(), ws0, cap)
        };
        let mut resolved = 0usize;
        let mut moved: BTreeSet<WireId> = BTreeSet::new();
        for p in &pairs {
            if rstop.expired() {
                break;
            }
            if moved.contains(&p.first) || moved.contains(&p.second) || !st.wires[p.first].alive || !st.wires[p.second].alive {
                continue;
            }
            self.xadd(1, 1);
            // Route the rule's first wire first, the interfering one after it (try_joint routes
            // its second argument first).
            if topo.try_joint(st, p.second, p.first).is_some() {
                moved.extend([p.first, p.second]);
                resolved += 1;
            } else if topo.try_reroute(st, p.second).is_some() {
                moved.insert(p.second);
                resolved += 1;
            }
        }
        drop(pr);
        if resolved == 0 {
            return;
        }
        let _pj = super::super::prof::g(super::super::prof::K::XrJudge);
        st.uncross_all(50);
        let lr2 = layerer.assign_t(st, 0);
        let after = self.score(st, &lr2);
        let keep = self.p4_better(&after, &before);
        if crate::dbg::on("TOPO_XRDBG") {
            let cs: Vec<usize> = moved.iter().filter_map(|&w| topo.wire_conn.get(w).copied()).collect();
            eprintln!("XRDBG stage {stage} pairs {} resolved {resolved} eval {:.3} viol {} -> {:.3} viol {}: {} conns {cs:?}", pairs.len(), self.evaluate(&before), before.errors, self.evaluate(&after), after.errors, if keep { "kept" } else { "refused" });
        }
        if keep {
            *wire_conn = topo.wire_conn;
            placer.unforce(st, wire_conn, n0);
            *reroutes = topo.reroutes;
            *ripped_total = topo.ripped;
            *lr = lr2;
            self.xadd(2, resolved);
            self.xadd(3, 1);
        } else {
            (*st, *wire_conn, *reroutes, *lr, *ripped_total) = saved;
        }
    }
}

/// P4 (code-health CH-9): the first crossing pass, the negotiated rip-up and reroute rounds (the
/// best kept), the second crossing pass, then the moves on the topology and on the layer labels.
/// Returns the plan, the moves' tally and the connections the moves attached to other pads.
#[allow(clippy::type_complexity)]
pub(super) fn p4_phase<'a>(cx: &PlanCtx<'a, '_>, p: PlanState<'a>, warnings: &mut Vec<String>, crep: &mut Option<super::super::cutflow::Recorder>, draw_row: Option<&Assigned>, tlog: &dyn Fn(&str, Instant), t_p4: Instant) -> (PlanState<'a>, Tally, BTreeMap<usize, (TermRef, TermRef)>) {
    let PlanCtx { ref placer, ref layerer, ref rank, ref tiers, overflow_mm, ws0, cap, opts, reg, rstop, round, .. } = *cx;
    let (conns, conn_of, forced, proj, dec) = (&placer.conns, &placer.conn_of, &placer.forced, placer.proj, placer.dec);
    let (packer, scache_ref, bottom, lp, n_sig, b, tree_free) = (&*layerer.packer, Some(&layerer.scache), layerer.bottom, layerer.lp, layerer.n_sig, layerer.b, layerer.tree_free);
    let PlanState { mut st, mut wire_conn, mut lr, mut reroutes, mut ripped_total, mut out, mut timed_out } = p;
    let assign = |st: &State| layerer.assign_t(st, 0);
    let dirs_of = |st: &State| layerer.dirs_of(st);
    let mut history: Vec<f64> = vec![0.0; proj.edges.len()];
    cx.crossing_pass(&mut st, &mut wire_conn, &mut reroutes, &mut lr, &mut ripped_total, 0);
    let first_score = cx.score(&st, &lr);
    let mut best_p4 = (st.clone(), wire_conn.clone(), lr.clone(), first_score, forced.borrow().clone());
    let (mut p4_rounds, mut p4_stall, mut p4_ripped) = (0usize, 0usize, 0usize);
    // TW3: a draw-only round takes its row's plan (no rounds).
    let p4_rounds_max = if draw_row.is_some() { 0 } else { opts.reroute_rounds };
    for _round in 0..p4_rounds_max {
        if rstop.expired() {
            timed_out = true;
            break;
        }
        if ripped_total >= opts.max_ripped {
            break;
        }
        let dirs = dirs_of(&st);
        let cm = CapModel::new(&st, packer, &dirs, &lr.events, bottom, 1.0);
        let Some(victims) = p4_victims(&st, &cm, rank, &wire_conn, &BTreeSet::new(), Some(&mut history)) else { break };
        let victims: BTreeSet<WireId> = victims.into_keys().collect();
        let alive = st.wires.iter().filter(|w| w.alive).count();
        let max_rip = (alive / 4).max(10);
        let mut vic: Vec<WireId> = victims.into_iter().collect();
        vic.sort_by_key(|&w| std::cmp::Reverse(rank[wire_conn[w]]));
        vic.truncate(max_rip.min(opts.max_ripped - ripped_total));
        // A ripped trunk takes the branches that end on its junctions with it (D5 net trees).
        let vic_set: BTreeSet<WireId> = vic.iter().copied().collect();
        vic.extend(tree::dependents(&st, &vic_set));
        vic.sort_by_key(|&w| rank[wire_conn[w]]);
        if vic.is_empty() {
            break;
        }
        p4_ripped += vic.len();
        ripped_total += vic.len();
        let vic_conns: Vec<usize> = vic.iter().map(|&w| wire_conn[w]).collect();
        for &w in &vic {
            tree::remove_wire(&mut st, w);
        }
        for &ci in &vic_conns {
            reroutes[ci] += 1;
        }
        st.history = history.clone();
        // Fluctuating coefficients: this round's searches price with perturbed weights.
        let reg_r = reg.fluctuated(seed_of(opts.seed, round, 1 + p4_rounds), opts.fluctuation);
        let mut lost = false;
        for &ci in &vic_conns {
            let ok = !rstop.expired() && placer.place(&mut st, ci, cap, &mut wire_conn, &reg_r);
            if !ok {
                timed_out |= rstop.expired();
                lost = true;
                break;
            }
        }
        if lost {
            // A wire found no path any more: this round is worth nothing, go back to the best.
            break;
        }
        st.uncross_all(50);
        lr = assign(&st);
        p4_rounds += 1;
        if let Some(r) = crep.as_mut() {
            r.stage(&format!("after P4 round {p4_rounds}"), &st, &lr.events, packer, bottom, &|w| conn_of_wire(&wire_conn, conn_of, w));
        }
        let sc = cx.score(&st, &lr);
        if cx.p4_better(&sc, &best_p4.3) {
            best_p4 = (st.clone(), wire_conn.clone(), lr.clone(), sc, forced.borrow().clone());
            p4_stall = 0;
        } else {
            p4_stall += 1;
            if p4_stall >= 2 {
                break;
            }
        }
    }
    let (st_b, wc_b, lr_b, last_score, forced_b) = best_p4;
    st = st_b;
    wire_conn = wc_b;
    lr = lr_b;
    *forced.borrow_mut() = forced_b;
    if p4_rounds > 0 {
        warnings.push(format!(
            "P4 negotiated rip-up and reroute: {p4_rounds} rounds, {p4_ripped} wires ripped; evaluation {:.0} -> {:.0}, predicted violations {} -> {}, vias {} -> {}",
            cx.evaluate(&first_score), cx.evaluate(&last_score), first_score.errors, last_score.errors, first_score.vias, last_score.vias
        ));
    }
    cx.crossing_pass(&mut st, &mut wire_conn, &mut reroutes, &mut lr, &mut ripped_total, 1);
    if opts.crossing_rules {
        warnings.push(format!(
            "crossing rules (clinch at a terminal, double crossing, crossing that cannot be layered; Luzin & Popov 2012, Polubasov 2010): {} patterns found, {} pairs re-planned, {} resolved in {} kept passes",
            cx.xstats.get()[0], cx.xstats.get()[1], cx.xstats.get()[2], cx.xstats.get()[3]
        ));
    }
    tlog("P4 rip-up and reroute", t_p4);
    // ---- P4 moves: descent on the topology, then on the layer labels ----
    let mut tally = Tally::default();
    let mut term_over: BTreeMap<usize, (TermRef, TermRef)> = BTreeMap::new();
    // The topological moves re-search whole pad-to-pad connections; they do not know branch
    // points yet (D5), so a state with branch points skips them.
    let has_junctions = tree_free && st.wires.iter().any(|w| w.alive && !w.turns.is_empty());
    if opts.moves && has_junctions {
        warnings.push("P4 moves skipped: the net trees have branch points on traces, which the moves do not handle yet ([search] net_tree = \"fixed\" to use them)".into());
    }
    if opts.moves && opts.max_moves > 0 && !rstop.expired() && !has_junctions && draw_row.is_none() {
        let t_mv = Instant::now();
        let s0 = cx.score(&st, &lr);
        let mut topo = Topo {
            max_evals: opts.max_moves,
            ripped: ripped_total,
            max_ripped: opts.max_ripped,
            ..Topo::new(reg.clone(), conns.clone(), tiers.clone(), wire_conn.clone(), reroutes.clone(), ws0, cap)
        };
        let mut st2 = st.clone();
        let tt = descend_topo(&mut st2, &mut topo, reg, seed_of(opts.seed, round, 1000), opts.fluctuation);
        let lr2 = assign(&st2);
        let s1 = cx.score(&st2, &lr2);
        let kept = cx.p4_better(&s1, &s0);
        warnings.push(format!(
            "P4 moves on the topology: {} evaluations; {}; evaluation {:.0} -> {:.0} ({}); predicted violations {} -> {}, vias {} -> {}",
            topo.evals,
            tt.text(),
            cx.evaluate(&s0),
            cx.evaluate(&s1),
            if kept { "kept" } else { "not better: the state before the moves stays" },
            s0.errors,
            s1.errors,
            s0.vias,
            s1.vias
        ));
        if kept {
            let n0 = st.wires.len();
            st = st2;
            lr = lr2;
            wire_conn = topo.wire_conn.clone();
            placer.unforce(&st, &wire_conn, n0);
            tally.add(&tt);
            // Connections now attached to another pad pair of their tree: report the new pads.
            let tref = |x: ObsId| -> Option<TermRef> {
                let p = *b.pad_of.get(x)?;
                dec.connections.iter().flat_map(|c| [&c.from, &c.to]).find(|t| matches!(t.kind, TermKind::Pad(q) if q == p)).cloned()
            };
            for (ci, (c0, c1)) in conns.iter().zip(&topo.conns).enumerate() {
                if (c0.pa, c0.pb) != (c1.pa, c1.pb) {
                    if let (Some(f), Some(t)) = (tref(c1.pa), tref(c1.pb)) {
                        out[conn_of[ci]].ghost_nm = (proj.pos[c1.b] - proj.pos[c1.a]).len();
                        term_over.insert(conn_of[ci], (f, t));
                    }
                }
            }
        }
        // Label moves against the drawing's packer: flips, via shifts, segment lifting.
        let dirs = dirs_of(&st);
        let cm = CapModel::new(&st, packer, &dirs, &lr.events, bottom, overflow_mm);
        let (v0, o0) = (lr.vias, cm.overfull());
        let (mask, partner) = (lr.mask.clone(), lr.partner.clone());
        let mut lb = Labels {
            st: &st,
            cm,
            evl: lr.events.clone(),
            mask: &mask,
            partner: &partner,
            bottom,
            cost: layers::LayerCost::of(&lp, st.proj.n_layers),
            n_signal: n_sig,
            evals: 0,
            max_evals: opts.max_moves,
            // Priced label moves may add a via when it removes over-full price worth more than the
            // via ([capacity] cut_vias).
            add_vias: opts.cut_vias,
            tally: Tally::default(),
        };
        let lt = descend_labels(&mut lb);
        let o1 = lb.cm.overfull();
        let evl = std::mem::take(&mut lb.evl);
        drop(lb);
        layers::relabel_cached(&st, &evl, &lp, &mut lr, scache_ref);
        tally.add(&lt);
        warnings.push(format!("P4 moves on the layers: {}; vias {} -> {}, over-full (edge-layers + vias without a site) {} -> {}", lt.text(), v0, lr.vias, o0, o1));
        tlog("P4 moves", t_mv);
    }
    (PlanState { st, wire_conn, lr, reroutes, ripped_total, out, timed_out }, tally, term_over)
}

/// One whole route's inputs, stop tests and logging, read by its phases (code-health CH-9).
pub(super) struct RoundIn<'a, 'r> {
    /// The alias model (D7: a coupled pair as its lead's envelope) and the real one.
    pub(super) model: &'a BoardModel,
    pub(super) model_real: &'a BoardModel,
    pub(super) opts: &'a Options,
    pub(super) ctl: &'a RunControl,
    pub(super) round: usize,
    /// The progress stage's round and rounds.
    pub(super) rnd: u32,
    pub(super) rnds: u32,
    pub(super) stubs: &'a PlaneStubs,
    pub(super) fx: &'a Fixed,
    pub(super) b: &'a board::Board,
    pub(super) dec: &'a crate::decompose::Decomposition,
    pub(super) pairs: &'a Pairs,
    pub(super) reg: &'r Registry,
    pub(super) rstop: &'r RoundStop<'a>,
    pub(super) draw_row: Option<&'a Assigned>,
    pub(super) tlog: &'r dyn Fn(&str, Instant),
    pub(super) t0: Instant,
    pub(super) nconn: usize,
    /// The board's routable layer ids.
    pub(super) signal: &'r [u32],
    /// draw-bound: from the drawing on, every phase mark is also a run log line.
    pub(super) draw_log: &'r std::cell::Cell<bool>,
}

/// The plan phase's result (code-health CH-9, RA-15): the plan's context and state after P4, the
/// moves' tally and re-attached connections, P2's double-crossing swaps, the plane requests, the
/// connections' ranking widths, the cut recorder and the default track width.
pub(super) struct PlanOut<'a, 'r> {
    pub(super) cx: PlanCtx<'a, 'r>,
    pub(super) ps: PlanState<'a>,
    pub(super) tally: Tally,
    pub(super) term_over: BTreeMap<usize, (TermRef, TermRef)>,
    pub(super) swaps: usize,
    pub(super) plane_reqs: Vec<planes::Req>,
    pub(super) prio_w: Vec<f64>,
    pub(super) crep: Option<super::super::cutflow::Recorder>,
    pub(super) w_def: f64,
}

/// The plan phase of one whole route: the connection sort, P2 (the initial routing), P3 (the layer
/// assignment) and P4 ([`p4_phase`]); the plan the TopoR loop starts from. The step scope of the
/// plan (limit-p3p4) ends when it returns.
pub(super) fn plan_phase<'a, 'r>(ri: &RoundIn<'a, 'r>, warnings: &mut Vec<String>) -> PlanOut<'a, 'r> {
    let RoundIn { model, opts, ctl, round, rnd, rnds, stubs, fx, b, dec, pairs, reg, rstop, draw_row, tlog, t0, nconn, .. } = *ri;
    let Sorted { mut out, conns, conn_of, prio_w, plane_reqs, exist_groups, exist_dang, cont_dirs, lead_alt } = sort_conns(model, opts, dec, pairs, stubs, b, fx);
    ctl.update("route", 0, 0, nconn, 0, t0.elapsed().as_secs_f64());
    ctl.stage(rnd, rnds, "topological search");
    // ---- P2 ----
    let t_p2 = Instant::now();
    // `[capacity] cut_report` (debug, inflated sketch U0/U1): measures, never changes the routing.
    let mut crep = super::super::cutflow::Recorder::new(model, opts, &b.signal_layers, b.n_signal, round);
    let proj = &b.proj;
    let mut st = State::new(proj);
    st.omega = layers::Omega::of_options(opts, model.rules.default.width as f64);
    st.cross_vias = opts.crossing_vias == CrossingVias::Via;
    st.free_crossing = opts.free_crossing;
    // exist-term: the hand copper's connectivity and the continued ends' directions.
    for g in exist_groups.values() {
        st.pre_join.extend(g.1.windows(2).map(|x| (x[0], x[1])));
    }
    st.cont_dir = cont_dirs.clone();
    if crate::dbg::on("TOPO_T3DBG") {
        // Debug (tw4 T3): the kept ends with a lead / with start points, and the dangling ends rooted here.
        let leads = b.kept_ends.iter().filter(|k| k.lead.is_some()).count();
        let ch = b.kept_ends.iter().filter(|k| !k.choices.is_empty()).count();
        eprintln!("T3DBG round {round}: kept ends {}, with a lead {leads}, with start points {ch}; dangling roots {}, with start points {}", b.kept_ends.len(), exist_dang.len(), lead_alt.len());
    }
    // 4.3: the length the search prices (`[search] length`).
    st.taut_len = opts.search_length == SearchLength::Taut;
    // M-C: the plan necks a wire where its nominal width does not fit (width in P2).
    if opts.neck_to_pad {
        for c in &conns {
            let f = super::super::pack::neck_floor(&model.rules, c.net, c.w);
            if f < c.w {
                let e = st.floors.entry(c.net).or_insert(f);
                *e = e.min(f);
            }
        }
    }
    st.neck_from_pad = opts.neck_from_pad;
    st.exit_taut = opts.exit_taut;
    let ws0 = (model.rules.default.width + model.rules.default.clearance) as f64;
    let tier_of = |i: usize| dec.connections[i].tier;
    // 4.3 initial routing once: a crossing on one layer is a violation (very high price, the wire
    // is still made), and a wire with no legal path is placed anyway (walls at that price).
    let viol_mm = reg.price(&Event::Violation { kind: String::new(), at: Vec2::default(), layer: String::new(), depth_nm: 0.0, len_nm: 0.0, against: String::new(), cause: String::new() }, &WireCtx::default());
    let len_of = |c: &Conn| (proj.pos[c.b] - proj.pos[c.a]).len();
    let mut order: Vec<usize> = (0..conns.len()).collect();
    order.sort_by(|&i, &j| {
        tier_of(conn_of[i]).cmp(&tier_of(conn_of[j])).then(prio_w[j].total_cmp(&prio_w[i])).then(len_of(&conns[i]).total_cmp(&len_of(&conns[j]))).then(i.cmp(&j))
    });
    let mut wire_conn: Vec<usize> = Vec::new(); // wire id -> index into conns
    let mut p2_failed: Vec<usize> = Vec::new();
    let mut timed_out = false;
    // Net trees that follow the routing (D5, `tree`): the pad centre vertices per net and the free
    // radius of every free / node vertex (a junction candidate).
    let tree_free = opts.net_tree != NetTree::Fixed;
    let mut pad_verts: BTreeMap<i32, Vec<(VertId, ObsId)>> = BTreeMap::new();
    for c in &conns {
        pad_verts.entry(c.net).or_default().extend([(c.a, c.pa), (c.b, c.pb)]);
    }
    // exist-term: every vertex of the existing copper a connection may start at is an end too.
    for (net, vs) in exist_groups.values() {
        for &v in vs {
            if let VertKind::Centre(o) = proj.vkind[v] {
                pad_verts.entry(*net).or_default().push((v, o));
            }
        }
    }
    for v in pad_verts.values_mut() {
        v.sort_unstable();
        v.dedup();
    }
    // Copper graphics are no obstacles of the projection; a branch point keeps off them too.
    let shapes: Vec<Vec<Vec2>> = model.copper_shapes.iter().filter(|c| c.poly.len() >= 3).map(|c| c.poly.iter().map(|p| p.to_vec2()).collect()).collect();
    let shape_dist = |p: Vec2| -> f64 {
        let mut d = f64::INFINITY;
        for poly in &shapes {
            if super::super::state::point_in_poly(p, poly) {
                return 0.0;
            }
            for i in 0..poly.len() {
                let (a, c) = (poly[i], poly[(i + 1) % poly.len()]);
                let e = c - a;
                let t = ((p - a).dot(e) / e.len2().max(1e-12)).clamp(0.0, 1.0);
                d = d.min((p - (a + e * t)).len());
            }
        }
        d
    };
    let t_rad = Instant::now();
    let rad: Vec<f64> = if tree_free {
        (0..proj.pos.len())
            .map(|v| if matches!(proj.vkind[v], VertKind::Free | VertKind::Node) { proj.free_radius(proj.pos[v], i32::MIN).min(shape_dist(proj.pos[v])) } else { 0.0 })
            .collect()
    } else {
        Vec::new()
    };
    tlog("free radius of the junction candidates", t_rad);
    let smd_obs: Vec<bool> = (0..proj.obstacles.len()).map(|o| b.smd_layer(o).is_some()).collect();
    let br_reward = reg.price(&Event::Branch { wire: 0, at: Vec2::default(), on_pad: false, smd: false }, &WireCtx::default());
    let placer = Placer {
        opts,
        dec,
        pairs,
        proj,
        conns,
        conn_of,
        viol_mm,
        ws0,
        tree_free,
        pad_verts,
        rad,
        smd_obs,
        br_reward,
        smd_cost: reg.price(&Event::Branch { wire: 0, at: Vec2::default(), on_pad: true, smd: true }, &WireCtx::default()) - br_reward,
        pad_nm: opts.junction_pad_mm * MM,
        exist_dang,
        lead_alt,
        forced: std::cell::RefCell::new(BTreeSet::new()),
    };
    let (conns, conn_of) = (&placer.conns, &placer.conn_of);
    let place = |st: &mut State, ci: usize, cap: usize, wire_conn: &mut Vec<usize>, rg: &Registry| -> bool { placer.place(st, ci, cap, wire_conn, rg) };
    let cap = opts.max_expansions.max(1);
    // Fluctuating coefficients of this cycle (M-B0 schedule) also in the initial search.
    let reg_p2 = reg.fluctuated(seed_of(opts.seed, round, 0), opts.fluctuation);
    // test-only (RA-2): P2 searches with a cap of 1, so every connection is laid by the fallback.
    let cap_p2 = if ctl.test_point("P2 search cap 1") { 1 } else { cap };
    if draw_row.is_none() {
        for &ci in &order {
            if rstop.cut_here() {
                timed_out = true;
                fail(&mut out, conn_of[ci], if rstop.stop_now() { "Accept came before this connection was routed" } else { "time limit reached before this connection was routed" });
                continue;
            }
            if !place(&mut st, ci, cap_p2, &mut wire_conn, &reg_p2) {
                p2_failed.push(ci);
            }
        }
    }
    let swaps = st.uncross_all(50);
    // One retry of the failed connections with a larger search cap.
    let mut still: Vec<usize> = Vec::new();
    for &ci in &p2_failed {
        if rstop.cut_here() || !placer.route_one(&mut st, ci, cap * 4, &mut wire_conn, &reg_p2) {
            still.push(ci);
        }
    }
    if still.len() < p2_failed.len() {
        st.uncross_all(50);
    }
    for &ci in &still {
        fail(&mut out, conn_of[ci], "no topological path between the pads: they lie in parts of the board no edge of the projection joins");
    }
    debug_assert!(st.check().is_ok(), "{:?}", st.check());
    ctl.update("route", 1, 0, nconn, 0, t0.elapsed().as_secs_f64());
    // limit-p3p4: every connection has its place now (the first plan): a stop from here on keeps
    // the plan so far and draws it, so the dialog says that Accept is useful.
    ctl.stage(rnd, rnds, if rstop.plan_cut.get() { "layer assignment, rip-up and reroute" } else { PLAN_READY_STAGE });
    rstop.plan_span.set(true);
    let _plan_scope = crate::control::step_scope();
    ctl.test_point("plan ready");
    let p2_s = t_p2.elapsed().as_secs_f64();
    tlog("P2 initial routing", t_p2);
    // ---- P3 ----
    let via_need = crate::vias::plan_via_need(&model.rules, opts);
    let w_def = model.rules.default.width as f64;
    let lp = LayerParams {
        via_mm: reg.via_mm(),
        site_price: opts.via_site_price == ViaSitePrice::Graded,
        n_signal: b.n_signal,
        plane_mm: reg.price(&Event::PlaneLength { wire: 0, layer: b.n_signal, mm: 1.0 }, &WireCtx::default()),
        plane_cut: reg.price(&Event::PlaneCut { wire: 0, layer: b.n_signal }, &WireCtx::default()),
        cap_mm: reg.price(&Event::Overflow { wire: 0, edge: 0 }, &WireCtx::default()),
        cap_vias: false,
        via_between: opts.via_between,
        cap_reference: opts.test.refine_reference,
        omega: layers::Omega::of_options(opts, w_def),
        ..LayerParams::default()
    };
    let mut packer = Packer::for_model(model, opts, proj);
    packer.via_squeeze = reg.price(&Event::ViaSqueeze { wire: 0, at: Vec2::default(), slack_nm: 0.0, via_nm: 1.0 }, &WireCtx::default());
    if packer.site_price {
        packer.lead_ends = b.kept_ends.iter().filter(|k| k.lead.is_some() && k.via_end.is_some()).cloned().collect();
    }
    let packer = packer;
    let n_sig = layers::n_sig(b.n_signal, proj.n_layers);
    let bottom = n_sig as i32 - 1;
    let layerer = Layerer { lp, packer: Box::new(packer), scache: layers::StretchCache::default(), lctr: LoopCtr::default(), n_sig, bottom, tree_free, b };
    let packer = &*layerer.packer;
    let assign_t = |st: &State, ties: u64| layerer.assign_t(st, ties);
    let assign = |st: &State| assign_t(st, 0);
    let snap_n = |st: &State| -> usize { (0..st.wires.len()).filter(|&w| st.wires[w].alive).map(|w| st.crossings(w).iter().filter(|x| st.wires[x.other].net != st.wires[w].net).count()).sum::<usize>() / 2 };
    // stage-snapshots: P2's topology (no layers yet: every wire on the bottom layer)
    ctl.stage_snap(opts.stage_snapshots, "p2_search", || plan_snap(&st, packer, b, &vec![Vec::new(); st.wires.len()], bottom, None, snap_n(&st), still.len()));
    let lr = assign(&st);
    ctl.stage_snap(opts.stage_snapshots, "p3_layers", || plan_snap(&st, packer, b, &lr.events, bottom, Some(&lr), snap_n(&st), still.len()));
    if let Some(r) = crep.as_mut() {
        r.static_sheets(proj, p2_s);
        r.stage("after P3", &st, &lr.events, packer, bottom, &|w| conn_of_wire(&wire_conn, conn_of, w));
    }
    tlog("P2 + P3", t0);
    let t_p4 = Instant::now();
    // ---- P4: negotiated rip-up and reroute ----
    let rank: Vec<usize> = {
        let mut r = vec![0usize; conns.len()];
        for (pos, &ci) in order.iter().enumerate() {
            r[ci] = pos;
        }
        r
    };
    // Reroute counter per connection: the P4 moves pay the `reroute` factor's price for it.
    // (Measured: ripping the least moved wires first in the negotiated rip-up routed fewer
    // connections on a 2-layer badge and qmtech, so the rip order stays routed-last first.)
    let reroutes: Vec<u32> = vec![0; conns.len()];
    // Wires taken out and routed again in this whole route (the `max_ripped` work cap).
    let ripped_total = 0usize;
    let tiers: Vec<u8> = (0..conns.len()).map(|ci| tier_of(conn_of[ci])).collect();
    let tree_wires: BTreeSet<WireId> = if tree_free { tree::junctions(&st).iter().flat_map(|j| [j.0, j.2]).collect() } else { BTreeSet::new() };
    let cx = PlanCtx {
        placer,
        layerer,
        rank,
        tiers,
        tree_wires,
        xstats: std::cell::Cell::new([0usize; 4]),
        obj: Objective::from_options(opts.objective, reg.via_mm(), opts.pick).with_best_penalty(opts.best_penalty),
        overflow_mm: reg.price(&Event::Overflow { wire: 0, edge: 0 }, &WireCtx::default()).max(1e-6),
        via_area_mm: std::f64::consts::PI * via_need * via_need * b.signal_layers.len().max(1) as f64 / ws0 / MM,
        viol_mm,
        model,
        pour_base: opts.pour_cuts.then(|| super::super::pourplan::PourBase::new(model, opts.pour_cut_cells)),
        ws0,
        cap,
        opts,
        reg,
        rstop,
        round,
    };
    let (ps, tally, term_over) = p4_phase(&cx, PlanState { st, wire_conn, lr, reroutes, ripped_total, out, timed_out }, warnings, &mut crep, draw_row, tlog, t_p4);
    ctl.stage_snap(opts.stage_snapshots, "p4_reroute_loop_start", || plan_snap(&ps.st, &cx.layerer.packer, b, &ps.lr.events, cx.layerer.bottom, Some(&ps.lr), snap_n(&ps.st), ps.out.iter().filter(|o| !o.routed && !o.reason.is_empty()).count()));
    PlanOut { cx, ps, tally, term_over, swaps, plane_reqs, prio_w, crep, w_def }
}

/// stage-snapshots: the picture of a plan stage: the plan's paths per layer and its planned vias
/// ([`super::super::pourplan::plan_items`]), the places of the crossings no layer separates, and
/// the counts (wires placed, open connections, different-net crossings, planned vias, crossings
/// on one layer). Reads the state only. O(passes).
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_snap(st: &State, packer: &Packer, b: &board::Board, events: &[Vec<(usize, f64, i32)>], bottom: i32, lr: Option<&layers::LayerReport>, crossings: usize, open: usize) -> (Vec<Item>, Vec<[i64; 2]>, BTreeMap<String, f64>) {
    let items = super::super::pourplan::plan_items(st, packer, b, events, bottom);
    let at: Vec<[i64; 2]> = lr.map_or(&[][..], |l| l.unlayerable_at.as_slice()).iter().map(|p| [p.x.round() as i64, (-p.y).round() as i64]).collect();
    let mut c = BTreeMap::new();
    c.insert("wires_placed".to_string(), st.wires.iter().filter(|w| w.alive).count() as f64);
    c.insert("connections_open".to_string(), open as f64);
    c.insert("crossings_other_net".to_string(), crossings as f64);
    c.insert("vias_planned".to_string(), items.iter().filter(|i| matches!(i, Item::Via(_))).count() as f64);
    if let Some(l) = lr {
        c.insert("crossings_one_layer".to_string(), l.unlayerable_pairs.len() as f64);
    }
    (items, at, c)
}
