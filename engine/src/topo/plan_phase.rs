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
