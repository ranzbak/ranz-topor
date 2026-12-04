//! The plan phase of one whole route (code-health CH-9): the connection sort, the placing of a
//! connection ([`Placer`]), ... moved out of `route_round_in`; a child of `core`, so it sees core's
//! private items.

use super::*;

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
                        let s = model.rules.net_rule(c.net).clearance as f64;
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
        let viol_mm = self.viol_mm;
        InitWeights { same_layer_mm: viol_mm, max_expansions: cap, ..InitWeights::from_registry(rg, &WireCtx { net: c.net, tier }) }
    }
    // One connection into the state: with a free net tree it joins the two components of its net
    // that its pads lie in (any pad or junction of them, multi-source search); else pad to pad.
    fn insert_conn(&self, st: &mut State, c: &Conn, w: &InitWeights) -> Option<WireId> {
        let Placer { tree_free, pairs, ref exist_dang, ref lead_alt, proj, ws0, .. } = *self;
        let ecx = self.ecx();
        // D7: a pair's wire runs pad pair to pad pair (no branch onto the pair's own copper).
        if tree_free && !pairs.width.contains_key(&c.net) {
            let comp = tree::components(st, c.net);
            let (ca, cb) = (tree::comp_of(&comp, c.a), tree::comp_of(&comp, c.b));
            if ca != cb {
                let mut src = tree::ends_of(st, &ecx, c.net, &comp, ca, c.w, c.s, [c.a, c.b]);
                let mut dst = tree::ends_of(st, &ecx, c.net, &comp, cb, c.w, c.s, [c.a, c.b]);
                // exist-term: a connection whose planned end is a dangling end (the decomposition
                // picked it as the cluster's nearest port) continues that end: the search starts
                // at its lead alone, not at another vertex of the cluster that may be cheaper
                // (test a_dangling_end_the_decomposition_picked_stays_the_root_behind_a_wall).
                // tw4 T3 (`dangling_lead_choice`): at any start point its lead offers. The lead up to
                // it is not priced (as the fixed lead: it continues the hand track); the search
                // prices the length from it and the `dangling_turn` there, so a lead pointing
                // past its target is cut where going on costs more than turning.
                for (v, ends) in [(c.a, &mut src), (c.b, &mut dst)] {
                    if !exist_dang.contains(&v) {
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
    pub(super) packer: Packer<'a>,
    /// loop-local Step A (profile F9): the untouched wires' stretches and via sites are taken from
    /// the last layering instead of searched again (exact, [`layers::StretchCache`]).
    pub(super) scache: layers::StretchCache,
    /// loop-local: the deterministic work counters of the TopoR loop (whole-board layerings and
    /// measures, local layerings and their sizes), read per cycle.
    pub(super) lctr: LoopCtr,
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
