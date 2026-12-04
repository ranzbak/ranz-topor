//! Assembling a round's outcomes into the route result: `assemble`, `criteria`, violation events, shared items.
//! Moved out of `core.rs` unchanged (code-health CH-6); a child of `core`, so it sees core's private items.

use super::*;

/// draw-loss-shorts r9 (lead 2026-11-28, bh26 USB_VBUS: two wires' forced vias on one terminal
/// centre, KiCad `holes_co_located`): own-net vias on one spot (same net, centre and layers) are
/// one shared via in the result, the larger kept; `seen` maps (net, centre, layers) to its index in
/// `items`. Pushes `it` unless it is such a via; whether it was pushed. O(log vias).
/// shortcut: only exact co-location; own-net vias nearer than the hole-to-hole distance stay two
/// (priced as a drill deficit), upgrade if a board shows them.
pub(super) fn push_shared(items: &mut Vec<Item>, seen: &mut BTreeMap<(i32, i64, i64, Vec<u32>), usize>, it: &Item) -> bool {
    if let Item::Via(v) = it {
        match seen.entry((v.net, v.at.x, v.at.y, v.layers.clone())) {
            std::collections::btree_map::Entry::Occupied(e) => {
                if let Item::Via(u) = &mut items[*e.get()] {
                    if v.d > u.d {
                        *u = v.clone();
                    }
                }
                return false;
            }
            std::collections::btree_map::Entry::Vacant(e) => {
                e.insert(items.len());
            }
        }
    }
    items.push(it.clone());
    true
}

/// The connection reports, items, net reports and totals of the outcomes `out`.
pub(super) struct Assembled {
    pub(super) items: Vec<Item>,
    pub(super) item_conn: Vec<usize>,
    pub(super) reports: Vec<ConnReport>,
    pub(super) nets: Vec<NetRouteReport>,
    pub(super) length_by_layer: BTreeMap<String, i64>,
    pub(super) tot_len: i64,
    pub(super) tot_vias: usize,
    pub(super) violations: Vec<crate::route::ViolationReport>,
    pub(super) diff_pairs: Vec<crate::route::DiffPairReport>,
}

/// Assemble the result parts of `out`; `term_over` replaces the terminals of a connection the
/// attachment move connected to another pad pair. O(connections + items).
pub(super) fn assemble(model: &BoardModel, dec: &crate::decompose::Decomposition, out: &[Outcome], term_over: &BTreeMap<usize, (TermRef, TermRef)>, first_layer: u32, reg: &Registry) -> Assembled {
    let name_of = |net: i32| model.net_name(net).map_or(String::new(), String::from);
    let layer_name = |id: u32| model.layers.iter().find(|l| l.id == id).map_or(id.to_string(), |l| l.name.clone());
    let nconn = dec.connections.len();
    let mut items: Vec<Item> = Vec::new();
    let mut item_conn: Vec<usize> = Vec::new();
    let mut reports: Vec<ConnReport> = Vec::with_capacity(nconn);
    let mut length_by_layer: BTreeMap<String, i64> = BTreeMap::new();
    let (mut tot_len, mut tot_vias) = (0i64, 0usize);
    let mut seen_vias = BTreeMap::new();
    for c in &dec.connections {
        let o = &out[c.id];
        let (from, to) = term_over.get(&c.id).map_or_else(|| (term_out(&c.from), term_out(&c.to)), |(f, t)| (term_out(f), term_out(t)));
        let mut r = ConnReport::blank(
            c.id,
            c.net,
            name_of(c.net),
            first_layer,
            c.width,
            if o.routed { "routed" } else { "failed" },
            if o.routed { "" } else { &o.reason },
            from,
            to,
        );
        r.draw_cut = !o.routed && o.kind == FailKind::DrawCut;
        if o.routed {
            r.vias = o.vias.len();
            r.layers = o.layers.iter().map(|&l| layer_name(l)).collect();
            r.layer = o.layers.first().copied().unwrap_or(first_layer);
            r.via_sites = o.vias.iter().map(|v| kicad(v.0)).collect();
            r.length_nm = o.length_nm.round() as i64;
            r.length_outside_pads_nm = r.length_nm;
            r.stub_nm = o.stub_nm.round() as i64;
            r.neck_nm = o.neck_nm.round() as i64;
            r.neck_width_nm = o.neck_w.map(|x| x.round() as i64);
            // A stub into a plane has no straight-line reference: it is not a detour.
            r.ghost_len_nm = (o.stub_nm == 0.0).then_some(o.ghost_nm.round() as i64);
            r.pattern = if o.vias.is_empty() { "topo".into() } else { "topo+via".into() };
            r.violations = o.viol.len();
            tot_len += r.length_nm;
            tot_vias += r.vias;
            for it in &o.items {
                if let Item::Track(t) = it {
                    let len = match t.prim {
                        crate::geom::quant::TrackPrim::Seg { a, b } => ((b.x - a.x) as f64).hypot((b.y - a.y) as f64),
                        _ => 0.0,
                    };
                    *length_by_layer.entry(layer_name(t.layer)).or_insert(0) += len.round() as i64;
                }
            }
            for it in &o.items {
                if push_shared(&mut items, &mut seen_vias, it) {
                    item_conn.push(c.id);
                } else {
                    tot_vias -= 1;
                }
            }
        }
        reports.push(r);
    }
    let nets: Vec<NetRouteReport> = dec
        .nets
        .iter()
        .map(|n| {
            let count = n.connections.len();
            let routed = n.connections.iter().filter(|&&i| out[i].routed).count();
            let vias: usize = n.connections.iter().map(|&i| out[i].vias.len()).sum();
            let length: i64 = n.connections.iter().map(|&i| reports[i].length_nm).sum();
            let status = if n.excluded {
                "excluded"
            } else if n.pour_served {
                "pour_served"
            } else if !n.in_scope {
                "out_of_scope"
            } else if count == 0 {
                "complete"
            } else if routed == count {
                "routed"
            } else if routed == 0 {
                "failed"
            } else {
                "partial"
            };
            NetRouteReport {
                net: n.net,
                name: n.name.clone(),
                status: status.into(),
                connections: count,
                routed,
                partial: 0,
                failed: count - routed,
                vias,
                length_nm: length,
                length_outside_pads_nm: length,
            }
        })
        .collect();
    let mut violations = Vec::new();
    // cm1-room: the exit pins of every connection's terminal pads (`route::exit_pins`), for the
    // violation class; computed once per connection with a violation.
    let pad_keys: Vec<(&str, &str, Vec2)> = model.pads.iter().map(|p| (p.ref_.as_str(), p.number.as_str(), p.center.to_vec2())).collect();
    let term_pad = |t: &crate::decompose::TermRef| match t.kind {
        crate::decompose::TermKind::Pad(i) => Some(i),
        _ => None,
    };
    let mut exits_of: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    // draw-absorb A0: the connection of each drawn router wire (its items carry the wire), for the
    // connection a violation's copper hits.
    let wire_conn: BTreeMap<usize, usize> = if out.iter().any(|o| o.routed && !o.viol.is_empty()) {
        out.iter().enumerate().filter(|(_, o)| o.routed).flat_map(|(ci, o)| o.items.iter().filter_map(move |it| match it {
            Item::Track(t) => t.wire.map(|w| (w, ci)),
            Item::Via(v) => v.wire.map(|w| (w, ci)),
        })).collect()
    } else {
        BTreeMap::new()
    };
    let srcs: BTreeMap<usize, &[draw::Viol]> = out.iter().enumerate().filter(|(_, o)| o.routed).map(|(ci, o)| (ci, o.viol.as_slice())).collect();
    let mut nth: BTreeMap<usize, usize> = BTreeMap::new();
    for (ci, ev) in viol_events(model, dec, out) {
        let Event::Violation { kind, at, layer, depth_nm, len_nm, against, cause } = &ev else { continue };
        // viol_events lists a connection's violations in `o.viol` order.
        let k = nth.entry(ci).or_insert(0);
        let src = srcs.get(&ci).and_then(|vs| vs.get(*k)).map(|v| &v.src);
        *k += 1;
        let c = &dec.connections[ci];
        let r = &reports[ci];
        violations.push(crate::route::ViolationReport {
            conn: ci,
            net: c.net,
            name: name_of(c.net),
            from: r.from.label.clone(),
            to: r.to.label.clone(),
            kind: kind.clone(),
            layer: layer.clone(),
            at: kicad(*at),
            depth_nm: depth_nm.round() as i64,
            length_nm: len_nm.round() as i64,
            against: against.clone(),
            cause: cause.clone(),
            price_mm: (reg.price(&ev, &WireCtx { net: c.net, tier: c.tier }) * 10.0).round() / 10.0,
            class: crate::route::violation_class(
                against,
                cause,
                exits_of.entry(ci).or_insert_with(|| [&c.from, &c.to].into_iter().filter_map(&term_pad).flat_map(|i| crate::route::exit_pins(&pad_keys, i)).collect()),
            )
            .into(),
            prov: src.map(|x| prov_of(x, against, &wire_conn)),
        });
    }
    let mut diff_pairs = Vec::new();
    for dp in &model.rules.diff_pairs {
        for c in dec.connections.iter().filter(|c| c.net == dp.p) {
            let Some(st) = &out[c.id].dp else { continue };
            let cn = st.conn_n;
            let r = |x: f64| x.round() as i64;
            diff_pairs.push(crate::route::DiffPairReport {
                conn_p: c.id,
                conn_n: cn,
                p_name: dp.p_name.clone(),
                n_name: dp.n_name.clone(),
                from: reports[c.id].from.label.clone(),
                to: reports[c.id].to.label.clone(),
                length_p_nm: r(st.length_p),
                length_n_nm: r(st.length_n),
                skew_nm: r(st.skew),
                skew_estimate_nm: r(st.skew_estimate),
                coupled_nm: r(st.coupled),
                coupled_pct: (st.coupled_pct * 10.0).round() / 10.0,
                gap_nm: dp.gap,
                gap_held: st.gap_dev_len <= 0.0,
                gap_dev_nm: r(st.gap_dev_max),
                uncoupled_start_nm: [r(st.fan_start[0]), r(st.fan_start[1])],
                uncoupled_end_nm: [r(st.fan_end[0]), r(st.fan_end[1])],
                uncoupled_vias_nm: r(st.fan_vias),
                vias_p: st.vias_p,
                vias_n: st.vias_n,
                polarity_cross: st.polarity_cross,
            });
        }
    }
    Assembled { items, item_conn, reports, nets, length_by_layer, tot_len, tot_vias, violations, diff_pairs }
}

/// draw-absorb A0: the report of a drawn violation's provenance `x` (`against`: what it is too
/// close to; `wire_conn`: drawn router wire -> connection id). The compass and fault classes are
/// filled from the whole result ([`super::super::compass::absorb_meter`]). O(log wires).
pub(super) fn prov_of(x: &draw::ViolSrc, against: &str, wire_conn: &BTreeMap<usize, usize>) -> crate::route::ViolProv {
    let routed = against.starts_with("track of") || against.starts_with("via of") || against.starts_with("arc of");
    crate::route::ViolProv {
        mech: x.mech.into(),
        cand: x.cand.into(),
        form: x.form.into(),
        cut: x.cut.into(),
        run: x.run,
        wrong_side: x.wrong_side,
        plan_neck: x.plan_neck,
        w_nm: x.w_nm.round() as i64,
        w_min_nm: x.w_min_nm.round() as i64,
        drawn_w_nm: x.drawn_w_nm.round() as i64,
        hit: if x.hit_wire.is_some() || routed { "movable" } else { "static" }.into(),
        hit_wire: x.hit_wire,
        hit_conn: x.hit_wire.and_then(|w| wire_conn.get(&w).copied()),
        hit_reserved: x.hit_reserved,
        hit_slack_nm: x.hit_slack_nm.map(|v| v.round() as i64),
        class: String::new(),
        fclass: String::new(),
    }
}

/// The `violation` factor's events of the outcomes `out`, per connection id: one per rule the
/// written copper breaks (never drop), and one `Open` per connection without copper (the diff
/// pairs the core skips by design are no violation: a measurement gap, reported apart).
pub(super) fn viol_events(model: &BoardModel, dec: &crate::decompose::Decomposition, out: &[Outcome]) -> Vec<(usize, Event)> {
    let layer_name = |id: u32| if id == u32::MAX { "all layers".to_string() } else { model.layers.iter().find(|l| l.id == id).map_or(id.to_string(), |l| l.name.clone()) };
    let mut evs = Vec::new();
    for c in &dec.connections {
        let o = &out[c.id];
        if o.routed {
            let cause = if o.cause.is_empty() { "no legal geometry in the drawing".to_string() } else { o.cause.clone() };
            for v in &o.viol {
                evs.push((
                    c.id,
                    Event::Violation {
                        kind: v.kind.to_string(),
                        at: v.at,
                        layer: layer_name(v.layer),
                        depth_nm: v.depth_nm,
                        len_nm: v.len_nm,
                        against: v.against.clone(),
                        cause: cause.clone(),
                    },
                ));
            }
        } else if o.reason != DIFF_PAIR {
            evs.push((c.id, Event::Open { pitch_nm: (c.width + c.clearance) as f64, len_nm: o.ghost_nm, cause: o.reason.clone() }));
        }
    }
    evs
}

/// The archive criteria of the assembled result `a` of outcomes `out` (`model` = the planning
/// model, `model_real` = the board's own rules, which the necking is measured against; `warnings` = warning-level
/// factor findings; `opts`: `[optimize] pick_shorts` counts the connections with a short; the
/// kinds ranked at `error_weights` / `short_weight`).
/// O(items).
#[allow(clippy::too_many_arguments)]
pub(super) fn criteria(model: &BoardModel, model_real: &BoardModel, dec: &crate::decompose::Decomposition, a: &Assembled, out: &[Outcome], warnings: usize, n_layers: usize, reg: &Registry, opts: &Options) -> Criteria {
    let shorts_on = opts.pick_shorts;
    let routed = a.reports.iter().filter(|r| r.status == "routed").count();
    let mut area = 0.0;
    for (it, &ci) in a.items.iter().zip(&a.item_conn) {
        let s = dec.connections[ci].clearance as f64;
        match it {
            Item::Track(t) => {
                if let crate::geom::quant::TrackPrim::Seg { a, b } = t.prim {
                    area += ((b.x - a.x) as f64).hypot((b.y - a.y) as f64) * (t.width as f64 + s);
                }
            }
            Item::Via(v) => {
                let r = 0.5 * v.d as f64 + s;
                area += std::f64::consts::PI * r * r * n_layers as f64;
            }
        }
    }
    let open = a.reports.len() - routed;
    let violations: usize = out.iter().filter(|o| o.routed).map(|o| o.viol.len()).sum();
    // Connections not complete: without copper, or with violations (one error per connection,
    // however many rules it breaks: an open connection never counts less than a drawn one).
    let violating = out.iter().filter(|o| o.routed && !o.viol.is_empty()).count();
    // Of those: the connections whose copper overlaps another net's ([`draw::viol_key`]'s short:
    // gap < 0, KiCad `shorting_items` / `tracks_crossing`). Each is already one of `errors`.
    let shorts = if shorts_on { out.iter().filter(|o| o.routed && o.viol.iter().any(|v| v.kind == "short")).count() } else { 0 };
    // error-kinds: each violating connection under its worst kind (short > hole > clearance > edge > width).
    let kinds = super::super::archive::count_kinds(out.iter().filter(|o| o.routed).map(|o| o.viol.iter().map(|v| v.kind)));
    let penalty = viol_events(model, dec, out).iter().map(|(ci, ev)| reg.price(ev, &WireCtx { net: dec.connections[*ci].net, tier: dec.connections[*ci].tier })).sum::<f64>()
        + dec.connections.iter().flat_map(|c| out[c.id].dp_events.iter().map(move |ev| (c, ev))).map(|(c, ev)| reg.price(ev, &WireCtx { net: c.net, tier: c.tier })).sum::<f64>();
    // pick-necks: necking measured on the drawn copper (`a.items`), against the REAL rules
    // (`model_real`: a diff pair's rule width and pair via, never the alias planning disc).
    let vias_by_net: BTreeMap<i32, i64> = a.items.iter().filter_map(|it| if let Item::Via(v) = it { Some(v.net) } else { None }).collect::<BTreeSet<_>>().into_iter().map(|n| (n, crate::vias::via_sizes(&model_real.rules, n, opts).first().map_or(0, |s| s.d))).collect();
    let full_w = |ci: usize, net: i32| model_real.rules.diff_pairs.iter().find(|p| (p.p == net || p.n == net) && p.width > 0).map_or(dec.connections[ci].width, |p| p.width);
    let (neck_mm2, neck_vias) = drawn_necking(&a.items, &a.item_conn, &full_w, &|_, net| vias_by_net.get(&net).copied().unwrap_or(0));
    // PL-7: each drawn via at the priority weight ω of its connection's width, as the plan prices it.
    let om = super::super::layers::Omega::of_options(opts, model.rules.default.width as f64);
    let omega_extra: f64 = a.items.iter().zip(&a.item_conn).filter(|(it, _)| matches!(it, Item::Via(_))).map(|(_, &ci)| om.of_width(dec.connections[ci].width as f64) - 1.0).sum();
    Criteria {
        errors: open + violating,
        shorts,
        kinds,
        kind_extra: super::super::archive::kind_extra(opts),
        open,
        violations,
        penalty,
        vias: a.tot_vias,
        length_mm: a.tot_len as f64 / MM,
        shrinkages: out.iter().filter(|o| o.routed).map(|o| o.neck_n).sum(),
        neck_mm2,
        neck_vias,
        necking: necking_mm_eq(neck_mm2, neck_vias, opts),
        warnings,
        area_mm2: area / (MM * MM),
        nosite: 0.0,
        omega_extra,
    }
}

/// `(connection id, via centre)` of every routed plane connection (for the island check).
pub(super) fn out_vias(out: &[Outcome], reqs: &[planes::Req]) -> Vec<(usize, Vec2)> {
    reqs.iter().filter(|r| out[r.conn].routed).filter_map(|r| out[r.conn].vias.first().map(|v| (r.conn, v.0))).collect()
}
