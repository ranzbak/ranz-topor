//! The drawing phase of one whole route (code-health CH-9): the picked plan drawn once (vias, wires,
//! never drop, junctions, straightening, fuse, polish), the diff pairs realised and the result
//! assembled; moved out of `route_round_in` unchanged. A child of `core`, so it sees core's private
//! items.

use super::*;

/// What the TopoR loop hands to the drawing: the round's lines so far, the loop's counters line and
/// JSON, the rows of the call's bests this round draws, and how the loop ended.
pub(super) struct LoopOut {
    pub(super) warnings: Vec<String>,
    pub(super) loop_counts: Vec<String>,
    pub(super) loop_json: Option<serde_json::Value>,
    pub(super) drew_row: Option<Assigned>,
    pub(super) extra_rows: Vec<Assigned>,
    pub(super) loop_end: Option<LoopEnd>,
}

/// The one drawing of the round's picked plan, to its result ([`RoundOut`]).
pub(super) fn draw_phase(ri: &RoundIn, po: PlanOut, lo: LoopOut) -> RoundOut {
    let RoundIn { model, model_real, opts, ctl, round, rnd, rnds, stubs, b, dec, pairs, reg, rstop, tlog, t0, nconn, signal, draw_log, .. } = *ri;
    let PlanOut { cx, ps, tally, mut term_over, swaps, plane_reqs, prio_w, mut crep, w_def } = po;
    let PlanState { mut st, wire_conn, lr, mut out, mut timed_out, .. } = ps;
    let PlanCtx { ref placer, ref layerer, .. } = cx;
    let LoopOut { mut warnings, loop_counts, mut loop_json, drew_row, extra_rows, loop_end } = lo;
    let proj = &b.proj;
    let (bottom, tree_free) = (layerer.bottom, layerer.tree_free);
    let tier_of = |i: usize| placer.tier_of(i);
    let (conns, conn_of, forced, pad_verts) = (&placer.conns, &placer.conn_of, &placer.forced, &placer.pad_verts);
    let packer = &*layerer.packer;
    let dirs_of = |st: &State| -> Vec<Vec<Vec2>> { layerer.dirs_of(st) };
    let t_draw = Instant::now();
    draw_log.set(true);
    // pause-button: the drawing's start on the run's clock (the drawing bound, `drawing_grace_s`)
    let t_draw_c = ctl.limit.now();
    // par-draw phase A: the drawing's order-free units run on `[drawing] draw_lanes` lanes (results
    // folded in unit order: the copper does not depend on the lanes), until this round returns.
    let _par = super::super::par::set_mode(Some(super::super::refine_par::lanes::mode_of(opts.draw_lanes)), opts.test.draw_test_reverse);
    rstop.begin_drawing();
    let f = forced.borrow();
    if !f.is_empty() {
        warnings.push(format!(
            "initial routing (once): {} connection(s) had no legal topological path and were placed anyway through other copper, priced as violations so the optimiser works them away: {}",
            f.len(),
            f.iter().map(|&ci| { let net = dec.connections[ci].net; model.net_name(net).map_or(net.to_string(), String::from) }).collect::<Vec<_>>().join(", ")
        ));
    }
    drop(f);
    warnings.push(format!("initial routing (once): {} connections laid one at a time, double crossings removed after every wire", conns.len()));
    // A different-net crossing still on one layer is an error: the lower-tier wire stays unrouted.
    let wlen: Vec<f64> = (0..st.wires.len()).map(|w| if !st.wires[w].alive { 0.0 } else { st.wire_len(w) }).collect();
    let wire_len = |w: WireId| wlen[w];
    let mut dropped: BTreeSet<WireId> = BTreeSet::new();
    let mut unlayerable_errors = 0usize;
    for (pi, &(wa, wb)) in lr.unlayerable_pairs.iter().enumerate() {
        if dropped.contains(&wa) || dropped.contains(&wb) {
            continue;
        }
        unlayerable_errors += 1;
        let (ca, cb) = (conn_of[wire_conn[wa]], conn_of[wire_conn[wb]]);
        let key = |w: WireId, c: usize| (tier_of(c), std::cmp::Reverse((wire_len(w) * 1e3) as i64), w);
        let victim = if key(wa, ca) >= key(wb, cb) { wa } else { wb };
        let other = if victim == wa { wb } else { wa };
        let cv = conn_of[wire_conn[victim]];
        let name = |w: WireId| model.net_name(st.wires[w].net).map_or(String::new(), String::from);
        // The pair's own crossing (D4: every pair used to name the first one's place).
        let at = lr.unlayerable_at.get(pi).map_or(String::new(), |p| format!(" near ({:.3}, {:.3}) mm", p.x / MM, -p.y / MM));
        let msg = format!(
            "crossing of {} and {}{at} cannot be layered: both stretches are fixed to the same layer (error, not emitted)",
            name(victim),
            name(other)
        );
        if opts.allow_violations {
            // Never drop (M-B1): both stay; the drawing writes the crossing as a violation.
            // 4.3: a crossing on one layer the optimiser could not remove is the user's to
            // see, loudly, with the layer it lies on.
            let p = lr.unlayerable_at.get(pi).copied();
            let layer = p.and_then(|p| {
                lr.stretches.get(wa)?.iter().map(|(l, pts)| (pts.iter().map(|q| (*q - p).len()).fold(f64::INFINITY, f64::min), *l)).min_by(|a, b| a.0.total_cmp(&b.0)).map(|x| x.1)
            });
            let lname = layer.and_then(|l| b.signal_layers.get(l.max(0) as usize)).and_then(|&id| model.layers.iter().find(|x| x.id == id)).map_or("one layer".to_string(), |x| x.name.clone());
            warnings.push(format!("CRITICAL: traces {} and {} cross on layer {lname}{at}: the optimiser could not separate them; both are drawn and the crossing is a violation (a short) to fix by hand", name(wa), name(wb)));
            warnings.push(format!("{msg}; drawn anyway ([optimize] allow_violations): the crossing is a violation"));
            for c in [ca, cb] {
                if out[c].cause.is_empty() {
                    out[c].cause = format!("crossing of {} and {}{at} cannot be layered (both stretches fixed to the same layer)", name(wa), name(wb));
                }
            }
            continue;
        }
        warnings.push(msg.clone());
        fail(&mut out, cv, msg);
        dropped.insert(victim);
    }
    // Q14b: the plan handed to the drawing, its traversals through foreign copper (each a
    // violation in the loop's measure and the P4 pick; a short if the drawing cannot avoid it).
    let fc_plan = super::super::optimise::foreign_copper(&st, &super::super::optimise::layers_now(&st, &lr.events, bottom));
    warnings.push(format!(
        "foreign copper (Q14b): the plan handed to the drawing runs {} times through copper of another net or a no-tracks rule area (graded {:.2}; each a violation in the plan's measure, a short if the drawing cannot avoid it)",
        fc_plan.0, fc_plan.1
    ));
    if let Some(path) = crate::dbg::val("TOPO_PLANDUMP") {
        // Debug: the plan handed to the drawing, per wire ([`super::super::plandump::wire_json`]): net,
        // connection, taut points, the layering's stretches, the passes (edge ends, room per
        // layer, need) and crossings, before the unlayerable drops.
        let lnow = super::super::optimise::layers_now(&st, &lr.events, bottom);
        let wires: Vec<serde_json::Value> = (0..st.wires.len())
            .filter(|&w| st.wires[w].alive)
            .map(|w| super::super::plandump::wire_json(&st, &lr, &lnow, w, wire_conn.get(w).copied().filter(|&c| c != usize::MAX).map(|c| conn_of[c])))
            .collect();
        let _ = std::fs::write(format!("{path}.s{}.r{round}", opts.seed), serde_json::json!({"wires": wires, "foreign": fc_plan.0}).to_string());
    }
    if crate::dbg::on("TOPO_VIADBG") {
        let dirs = dirs_of(&st);
        let cm = CapModel::new(&st, packer, &dirs, &lr.events, bottom, 1.0);
        eprintln!("PLANDRAW round {round}: before the unlayerable drops ({} wires): over-full edge-layers {}, vias without a site {}", dropped.len(), cm.overfull_list().len(), cm.nosite());
    }
    // A dropped trunk takes the branches on its junctions with it (D5 net trees).
    for w in tree::dependents(&st, &dropped) {
        fail(&mut out, conn_of[wire_conn[w]], "its branch point lies on a connection dropped as unlayerable (error, not emitted)");
        dropped.insert(w);
    }
    for &w in &dropped {
        tree::remove_wire(&mut st, w);
    }
    ctl.update("route", 2, 0, nconn, lr.vias, t0.elapsed().as_secs_f64());
    if ctl.is_discarded() {
        // limit-p3p4: the dialog's Cancel: the job is abandoned, its plan is never drawn.
        return RoundOut::not_drawn(model, opts, None, Some(DISCARDED.to_string()), None);
    }
    ctl.stage(rnd, rnds, "drawing the traces");
    // ---- Drawing ----
    // An ignored copper-to-edge check is not hard: the checker keeps only "no overlap" there and
    // the violation is priced and reported afterwards (ignored_rule factor).
    let edge_ignored = model.rules.ignored_checks.iter().any(|c| c == "copper_edge_clearance");
    let relaxed;
    let check_model: &BoardModel = if edge_ignored {
        let mut m = model.clone();
        m.rules.edge_clearance = 0;
        relaxed = m;
        &relaxed
    } else {
        model
    };
    let checker = Checker::new(check_model, opts);
    let mut dr = Drawer::new(model, opts, b, &st, &checker);
    for cp in &pairs.coupled {
        let r = &cp.rule;
        let (d, _) = diffpair::via_of(model_real, r, opts);
        dr.pair_keep.insert(r.p, 3.0 * (2 * r.width + r.gap) as f64 + 0.5 * (d + r.via_gap) as f64);
    }
    // The plane stubs (placed before the topology, which routed around them) are copper before
    // anything of the drawing: the wire vias and wires keep their clearance to them.
    let mut plane_res: Vec<(usize, Result<planes::Out, String>)> = Vec::new();
    for (conn, r) in &stubs.res {
        match r {
            Ok(o) => {
                for it in &o.items {
                    dr.commit(it);
                }
                out[*conn].routed = true;
                out[*conn].items = o.items.clone();
                out[*conn].vias = o.via.map(|v| (v, o.size)).into_iter().collect();
                out[*conn].layers = vec![o.layer];
                out[*conn].length_nm = o.stub_nm;
                out[*conn].stub_nm = o.stub_nm;
            }
            Err(e) => fail(&mut out, *conn, e.clone()),
        }
        plane_res.push((*conn, r.clone()));
    }
    // The plan's capacity model: where P3/P4 put each via in its interval (the drawing tries
    // that triangle first) and, after the drawing, which edge-layers it planned over-full.
    let dirs_plan = dirs_of(&st);
    let mut cm_plan = CapModel::new(&st, packer, &dirs_plan, &lr.events, bottom, 1.0);
    if let Some(r) = crep.as_mut() {
        r.final_plan(&st, &lr.events, &cm_plan.via_k, packer, bottom, &|w| conn_of_wire(&wire_conn, conn_of, w), &cm_plan.overfull_list());
        if let Some(e) = r.write() {
            eprintln!("{e}");
        }
    }
    // C0: the plan handed to the drawing, as one machine-readable line (every cycle), and
    // `[run] stop_after = "plan"`: the round ends here, before any copper is drawn.
    // M1 compass: the same plan's predicted items per violation class (structured, measurement
    // only), carried to this round's result below.
    let mut compass_plan: Option<super::super::compass::Compass>;
    let mut plan_dump: Option<String>;
    {
        let m = plan_metrics(&st, &cm_plan, &lr, round, unlayerable_errors, &dropped, &mut loop_json);
        warnings.push(format!("plan metrics: {m}"));
        // M1 compass, after the plan metrics (its read-only cut test must not enter their meters).
        let (cp, pd) = plan_compass_report(ri, &cx, &st, &lr, &wire_conn, &cm_plan, &m, drew_row.as_ref(), fc_plan.0);
        // stage-snapshots: the plan handed to the drawing (the TopoR loop's picked variant), with
        // the places of the violations its compass predicts
        ctl.stage_snap(opts.stage_snapshots, "loop_end_picked_plan", || {
            let n = (0..st.wires.len()).filter(|&w| st.wires[w].alive).map(|w| st.crossings(w).iter().filter(|x| st.wires[x.other].net != st.wires[w].net).count()).sum::<usize>() / 2;
            let (items, _, mut c) = super::plan_phase::plan_snap(&st, &layerer.packer, b, &lr.events, bottom, Some(&lr), n, out.iter().filter(|o| !o.routed && !o.reason.is_empty()).count());
            let at = super::super::compass::plan_places(&st, &lr, &cm_plan, bottom, 0, &[]).at;
            c.insert("predicted_violations".to_string(), at.len() as f64);
            (items, at, c)
        });
        (compass_plan, plan_dump) = (Some(cp), pd);
        if opts.stop_after == StopAfter::Plan {
            let mut r = unrouted(model_real, opts, "not drawn: [run] stop_after = \"plan\" ends each run after the plan of its first cycle");
            r.warnings.extend(warnings);
            r.compass = compass_plan.take();
            r.plan = plan_dump.take();
            return RoundOut::unrouted(r);
        }
    }
    if crate::dbg::on("TOPO_VIADBG") {
        eprintln!("VIAPLAN round {round}: over-full {} (no site {}), via squeeze {:.1} mm", cm_plan.overfull(), cm_plan.nosite(), cm_plan.squeeze());
        for w in 0..st.wires.len() {
            if st.wires[w].alive && !cm_plan.via_k[w].is_empty() {
                eprintln!("VIAPLAN wire {w} net {} intervals {:?} at {:?}", st.wires[w].net, cm_plan.via_iv[w], cm_plan.via_k[w]);
                for &(ka, kb) in &cm_plan.via_iv[w] {
                    let r: Vec<String> = (ka..=kb.min(st.wires[w].passes.len())).map(|k| format!("{k}:{:?}", cm_plan.rank_of(w, k))).collect();
                    eprintln!("VIAPLAN   ranks {}", r.join(" "));
                }
            }
        }
    }
    let mut plans: BTreeMap<WireId, Plan> = BTreeMap::new();
    for w in 0..st.wires.len() {
        if st.wires[w].alive {
            let mut p = plan(&lr.events[w], b.n_signal);
            p.at = cm_plan.via_k[w].clone();
            // 5.4 `[vias] between_crossings`: the drawing searches the traversals strictly
            // between the events (the plan's ranges), never a crossing's own triangle.
            if opts.via_between && cm_plan.via_iv[w].len() == p.vias.len() {
                p.vias = cm_plan.via_iv[w].clone();
            }
            // A junction's traversal holds no via of its trunk (the tee keeps one layer there),
            // except at the junction itself on two layers, where P3 makes the tee one domain and
            // the via may stand at the tee (D6b; the drawing tries only the turn vertex there).
            for &(kt, _) in st.wires[w].turns.iter().filter(|_| proj.n_layers != 2) {
                for (i, iv) in p.vias.iter_mut().enumerate() {
                    if iv.0 == kt && iv.1 > kt {
                        iv.0 = kt + 1;
                    }
                    if iv.1 == kt && iv.0 < kt {
                        iv.1 = kt - 1;
                    }
                    if let Some(a) = p.at.get_mut(i) {
                        *a = (*a).clamp(iv.0, iv.1);
                    }
                }
            }
            plans.insert(w, p);
        }
    }
    // 5.4 `[vias] relocate`: every via of the plan at the force balance of its free interval
    // (equal clearance between its neighbours; [`super::super::viaopt::relocate_vias`]); the drawing
    // takes that site first. The interval is sampled on the plan's taut path, which is the
    // wire's path only when the search priced the length taut (`[search] length = "taut"`):
    // with "even" the corridor can run round obstacles the drawing then crosses on the other
    // layer (measured 5.4: via_pair_slide, the corridor round the wall ends; relocated vias
    // pulled the drawn wire 0.55 mm longer), so relocation is skipped there, with a warning.
    if opts.via_relocate && opts.search_length != SearchLength::Taut {
        warnings.push(format!(
            "via relocation ([vias] relocate) skipped: it needs [search] length = \"taut\" (the plan's path); [search] length = \"{}\" plans corridors that are no wire path",
            opts.search_length
        ));
    }
    if opts.via_relocate && opts.search_length == SearchLength::Taut {
        let t_vr = Instant::now();
        warnings.extend(relocate_plan_vias(model, opts, &st, b, packer, bottom, &lr, &mut plans, &mut dr, &mut cm_plan, reg));
        tlog("via relocation", t_vr);
    }
    // 5.4 `[search] branch_relocate`: the junctions of the net trees to the Fermat point of their
    // arms, out of a pad (< 120 degrees there) or into it (>= 120 degrees;
    // [`super::super::viaopt::relocate_junctions`]). The drawing splits the wire through the point and
    // ends the other wire there.
    let mut jpos: BTreeMap<usize, Vec2> = BTreeMap::new();
    // The wires whose junction the plan moved: the fuse after the drawing leaves them alone (the
    // plan decided where they meet).
    let mut jmoved: BTreeSet<WireId> = BTreeSet::new();
    // The point is computed on the plan's taut paths: with `[search] length = "even"` those are
    // corridors, no wire path (the same caveat as the via relocation): skipped, with a warning.
    if opts.branch_relocate && opts.search_length != SearchLength::Taut {
        warnings.push(format!(
            "branch point relocation ([search] branch_relocate) skipped: it needs [search] length = \"taut\" (the plan's path); [search] length = \"{}\" plans corridors that are no wire path",
            opts.search_length
        ));
    }
    if opts.branch_relocate && opts.search_length == SearchLength::Taut {
        let t_j = Instant::now();
        let clear = |net: i32| model.rules.clearance_of(net) as f64;
        let jc = super::super::viaopt::JCtx { st: &st, clear: &clear, plans: &plans, octi: dr.octi.on };
        let mv = super::super::viaopt::relocate_junctions(&jc);
        let mut by: BTreeMap<&str, (usize, f64)> = BTreeMap::new();
        for m in &mv {
            let e = by.entry(m.kind).or_default();
            e.0 += 1;
            e.1 += m.gain;
            match m.kind {
                "free" => {
                    jpos.insert(m.vertex, m.at);
                }
                "pad_out" => {
                    dr.end_at.insert(m.branch, m.at);
                }
                _ => {
                    jpos.insert(m.vertex, m.at);
                }
            }
            if let Some((tw, k)) = m.trunk {
                dr.split_at.entry(tw).or_default().push((k, m.at));
                jmoved.insert(tw);
            }
            jmoved.insert(m.branch.0);
            if crate::dbg::on("TOPO_JREL") {
                eprintln!("JREL {} trunk {:?} branch {:?} ({:.4},{:.4}) -> ({:.4},{:.4}) t {:.3} gain {:.4} mm", m.kind, m.trunk, m.branch, m.from.x / MM, -m.from.y / MM, m.at.x / MM, -m.at.y / MM, m.t, m.gain / MM);
            }
        }
        warnings.push(format!(
            "branch points ([search] branch_relocate; Popov & Popov 2013, Dayan & Dai 1991): {} moved ({}), {:.3} mm shorter in the plan; {} of them stopped part way by the clearance of the arms",
            mv.len(),
            by.iter().map(|(k, (n, g))| format!("{k} {n}: {:.3} mm", g / MM)).collect::<Vec<_>>().join(", "),
            mv.iter().map(|m| m.gain).sum::<f64>() / MM,
            mv.iter().filter(|m| m.t < 1.0 - 1e-9).count()
        ));
        tlog("branch relocation", t_j);
    }
    // RB-2: from here on the plans, the vias, the drawn wires and the outcomes are the book's.
    let mut book = DrawBook::new(&st, b, dr.octi.on, w_def, out, plans, jpos, jmoved);
    // Draw order: widest first (a pair by its whole band, `prio_w`), then shortest.
    let wire_pw = |w: WireId| wire_conn.get(w).and_then(|&ci| prio_w.get(ci)).copied().unwrap_or(st.wires[w].w);
    let mut draw_order: Vec<WireId> = book.plans().keys().copied().collect();
    draw_order.sort_by(|&x, &y| {
        wire_pw(y).total_cmp(&wire_pw(x)).then(wire_len(x).total_cmp(&wire_len(y))).then(x.cmp(&y))
    });
    // A trunk is drawn before the branches on it (D5 net trees: a branch ends on its drawn copper).
    let tree_js = if tree_free { tree::junctions(&st) } else { Vec::new() };
    if !tree_js.is_empty() {
        let mut depth: BTreeMap<WireId, usize> = BTreeMap::new();
        for _ in 0..tree_js.len() {
            for &(bw, _, tw, _, _) in &tree_js {
                let d = depth.get(&tw).copied().unwrap_or(0) + 1;
                if depth.get(&bw).copied().unwrap_or(0) < d {
                    depth.insert(bw, d);
                }
            }
        }
        draw_order.sort_by_key(|w| depth.get(w).copied().unwrap_or(0));
    }
    let cx = DrawCx { ri, st: &st, lr: &lr, conn_of, wire_conn: &wire_conn, pad_verts, tree_js, t_draw, t_draw_c };
    dr.prov_layer = vec![-1; st.passes.len()];
    dr.plan_layers = vec![Vec::new(); st.wires.len()];
    for (&w, pl) in book.plans() {
        set_layers(pl, None, &st.wires[w].passes, &mut dr.prov_layer);
        dr.plan_layers[w] = pl.layers.clone();
    }
    // Pack with the planned vias (their discs take room, as in P3/P4), so the vias can be put
    // where the packing left them room: on their wire's nominal chord.
    for (&w, pl) in book.plans() {
        let d = packer.via_d(st.wires[w].net);
        let pts: Vec<super::super::refine::ViaPt> = (0..pl.at.len()).map(|i| dr.via_site.get(&(w, i)).copied()).collect();
        dr.set_wire_layers(w, pl, &pl.at, &vec![d; pl.at.len()], &pts);
    }
    dr.compute_intervals();
    // 5.4 task 2: the vias the plan hands to the drawing (the plan vs drawn summary below).
    let plan_vias: usize = book.plans().values().map(|p| p.vias.len()).sum();
    // Phase 1: the vias of every wire (they are obstacles for the wires drawn next).
    let (mut live, n_via_forced) = place_all_vias(&cx, &mut book, &mut dr, &draw_order, &mut timed_out);
    book.check(&dr, "place_vias");
    stage_snap(ri, &book, "place_vias");
    // Pass layers, via discs and intervals from the placed vias.
    dr.pass_layer = vec![-1; st.passes.len()];
    dr.pass_disc = vec![[0.0; 3]; st.passes.len()];
    for &w in &live {
        let (pl, vs) = (&book.plans()[&w], &book.placed()[&w]);
        let ks: Vec<usize> = vs.iter().map(|v| v.0).collect();
        // The disc as its reach (5.4 task 1: the drill's hole clearance where it reaches further).
        let ds: Vec<f64> = vs.iter().map(|v| 2.0 * crate::vias::via_reach(&model.rules, st.wires[w].net, v.2)).collect();
        let pts: Vec<super::super::refine::ViaPt> = vs.iter().map(|v| Some((v.0, v.1))).collect();
        dr.set_wire_layers(w, pl, &ks, &ds, &pts);
    }
    dr.compute_intervals();
    // edge-clear: a pad end whose centre breaks a static clearance (a track wider than its pad
    // beside the board edge) ends at the nearest legal point inside the pad, for ERBS and drawing
    // alike (`padend`; static only, so independent of the draw order).
    let pad_ends: Vec<(WireId, [usize; 2])> = live.iter().filter_map(|&w| book.plans().get(&w).filter(|p| !p.layers.is_empty()).map(|p| (w, [p.layers[0], p.layers[p.layers.len() - 1]]))).collect();
    dr.set_pad_ends(&pad_ends);
    // M3 `[drawing] realise = "erbs"`: every run's extended rubber band from the plan with the
    // placed vias (independent of the draw order), the wires in the precedes order.
    let mut erbs_line: Option<String> = None;
    // Stretches whose sleeve did not reach the end (wire, reason), for the erbs_fallback line.
    let mut erbs_failed: Vec<(usize, String)> = Vec::new();
    let mut erbs_err: Option<String> = None;
    if opts.realise == Realise::Erbs {
        // ERBS is an optional pass of the drawing (a stretch it does not reach is drawn the
        // sequential way, never dropped): with the soft limit its bound is the drawing bound
        // (`[run] drawing_grace_s`, lead 2026-11-17), as hard the limit itself.
        let erbs_soft = !ctl.limit.is_hard();
        // (The round's 1 s floor is the hard cut's and the wall-clock cap's; the soft bound counts from the drawing
        // itself.) ERBS reads the limit live at every stretch (`ErbsOpts::limit`): the overrun cap (wall clock from the
        // floor on, on both clocks; lead 2026-11-17) and, soft, the drawing bound from `t_draw` (a
        // limit the CPU clock reaches during ERBS moves it), and says which stopped it first (`Realised::stopped`).
        let pts: BTreeMap<WireId, Vec<(usize, Vec2)>> = book.placed().iter().map(|(&w, v)| (w, v.iter().map(|x| (x.0, x.1)).collect())).collect();
        let layers: Vec<usize> = (0..b.n_signal).collect();
        let conn = |w: WireId| conn_of_wire(&wire_conn, conn_of, w);
        let mo = super::super::cutflow::MeasureOpts::from_options(opts);
        let stops = super::super::erbs::ErbsOpts {
            deadline: if erbs_soft { None } else { ctl.deadline().map(|d| d.max(rstop.floor)) },
            stop: (!rstop.draw_through.get()).then(|| ctl.cancel.clone()),
            limit: Some(ctl.limit.clone()),
            draw_start: erbs_soft.then_some(t_draw_c),
            floor: Some(rstop.floor),
            fail_first: ctl.test_point("fail erbs sleeve"),
            octi_order: opts.octi_order,
            band_passes: opts.band_passes,
            via_band_side: opts.via_band_side,
            ..super::super::erbs::ErbsOpts::default()
        };
        match super::super::erbs::realise(&st, &lr.events, packer, bottom, &conn, &pts, &dr.pad_end, &super::super::board::outline_segments(model), &mo, &layers, &live, stops) {
            Ok(r) => {
                use super::super::erbs::ErbsStop;
                // `[run] drawing_grace_s` (soft limit): the stretches the drawing bound cut, for the report: only when
                // the bound stopped ERBS first (not the cap, not a Cancel).
                if r.timed_out > 0 && r.stopped == Some(ErbsStop::Bound) {
                    ctl.limit.note_draw_grace_erbs(r.timed_out);
                }
                if r.timed_out > 0 {
                    let by = match r.stopped {
                        Some(ErbsStop::Cancel) => "Accept stopped the run",
                        Some(ErbsStop::Bound) => "[run] drawing_grace_s passed past the time limit",
                        _ if ctl.limit.hard_mode() => "the time limit passed ([run] timeout_mode = hard)",
                        _ => "the overrun cap passed ([run] timeout_overrun_s, or the plugin's CPU-clock cap; the soft limit then acts as the hard one)",
                    };
                    warnings.push(format!("erbs_timeout: {by} before {} stretch(es) had their ERBS; those runs are drawn the sequential way", r.timed_out));
                }
                erbs_failed = r.failed.clone();
                erbs_line = Some(format!(
                    "ERBS drawing ([drawing] realise = \"erbs\"; Dayan 1997 pp. 15-16, shortest homotopic path by the funnel over the sleeve): {} stretches in {:.2} s ({} past the time limit, {} without a sleeve: drawn sequentially), length over the zero-width bands {:.3}, {} obstacle points, {} portals, {} side conflicts; checked: {} predicted violations (over-full cuts, planned crossings, features the band runs through; features at a pad exit only at the exit), {} model gaps (erbs_gap, worst {:.3} mm); {} stretches without a band",
                    r.report.stretches,
                    r.seconds,
                    r.timed_out,
                    r.failed.len(),
                    if r.report.band_len > 0.0 { r.report.len / r.report.band_len } else { 1.0 },
                    r.report.points,
                    r.report.portals,
                    r.report.conflicts,
                    r.report.predicted,
                    r.report.erbs_gap,
                    r.report.worst_gap / 1e6,
                    r.unbanded
                ));
                // draw-absorb A3 (`[drawing] band_passes`): the iterated band realise.
                if opts.band_passes > 0 {
                    let p = &r.passes;
                    if let Some(l) = erbs_line.as_mut() {
                        l.push_str(&format!("; band passes ([drawing] band_passes = {}): {} pass(es), {} yielding bands realised again, {} kept, model gaps between bands {} -> {}", opts.band_passes, p.passes, p.tried, p.moved, p.gaps_before, p.gaps_after));
                    }
                }
                dr.joint.band_pass = r.passes;
                live = r.order.clone();
                // Test probe (fd45 r10): the ERBS draw order by net name, for a test whose
                // precondition is an order (topo_m3_class_keep); nothing is formatted without a hook.
                if ctl.has_test_hook() {
                    let names: Vec<String> = live.iter().map(|&w| model.net_name(st.wires[w].net).map_or_else(|| st.wires[w].net.to_string(), String::from)).collect();
                    ctl.test_point(&format!("erbs draw order {}", names.join(",")));
                }
                dr.erbs = r.runs;
                dr.test = super::draw::TestHooks::from_ctl(ctl);
                if ctl.test_point("wind erbs") {
                    // test-only fault: every ERBS runs its path three times (a wound band of the
                    // same copper, legal and three times its band), for the length factor
                    for rb in dr.erbs.values_mut().flatten() {
                        let back: Vec<Vec2> = rb.path.iter().rev().skip(1).copied().collect();
                        let fwd: Vec<Vec2> = rb.path.iter().skip(1).copied().collect();
                        rb.path.extend(back);
                        rb.path.extend(fwd);
                    }
                }
            }
            Err(e) => {
                erbs_line = Some(format!("ERBS drawing ([drawing] realise = \"erbs\") not available, the sequential drawing instead: {e}"));
                erbs_err = Some(e);
            }
        }
        // TW2: every band committed and checked at once, a conflict keeps an independent set
        // (`super::super::joint`); the kept bands are reserved for their wires, so the order below only
        // says who draws first among the rest.
        if !dr.erbs.is_empty() {
            let mode = opts.erbs_conflict_keep;
            let rank: BTreeMap<WireId, usize> = draw_order.iter().enumerate().map(|(i, &w)| (w, i)).collect();
            let key = |w: WireId| (wire_conn.get(w).filter(|&&c| c != usize::MAX).map_or(u8::MAX, |&c| tier_of(conn_of[c])), rank.get(&w).copied().unwrap_or(usize::MAX));
            let skip: BTreeSet<(WireId, usize)> = cx.tree_js.iter().filter_map(|&(bw, end, ..)| book.plans().get(&bw).map(|p| (bw, if end == 0 { 0 } else { p.layers.len().saturating_sub(1) }))).collect();
            if ctl.test_point("reverse draw order") {
                // test-only: the precedes order backwards (the kept bands must not change)
                live.reverse();
            }
            dr.reserve_bands(&live, book.plans(), book.placed(), &skip, &key, mode);
            // draw-via-neck C r5: the reserved end runs' tip anchors, before any run is drawn.
            dr.tip_anchor_reserved(book.plans());
        }
    }
    let over_n = dr.over.iter().filter(|&&o| o).count();
    // Planning-time check (D0 item 4): an edge-layer the plan packs without overflow (P3 labels,
    // capacity model) must fit in the drawing's packing too (same packer, pass layers from the
    // placed vias). `.0` counts the violations "planned fits, packer over-full"; `.1` the reverse.
    // The plan as the drawing gets it (D5: the layers line used to show P3's count, which
    // includes the vias without a site and the wires dropped as unlayerable afterwards).
    let (plan_over, plan_nosite, n_dropped) = (cm_plan.overfull_list().len(), cm_plan.nosite(), dropped.len());
    let plan_vs_draw = {
        let planned: BTreeSet<(usize, usize)> = cm_plan.overfull_list().into_iter().collect();
        let nl = proj.n_layers;
        let (mut fits_over, mut over_fits) = (0usize, 0usize);
        for (i, &o) in dr.over.iter().enumerate() {
            let p = planned.contains(&(i / nl, i % nl));
            if o && !p {
                fits_over += 1;
            } else if p && !o {
                over_fits += 1;
            }
        }
        (fits_over, over_fits)
    };
    if crate::dbg::on("TOPO_VIADBG") {
        // Planning counter per round (D4): planned over-full edge-layers and vias without a static
        // site against the drawing's packing and its via placement.
        let (mut ns, mut ns_same, mut ns_other) = (0usize, 0usize, 0usize);
        for (&w, pl) in book.plans() {
            for (i, &k) in pl.at.iter().enumerate() {
                if cm_plan.rank_of(w, k).0 {
                    ns += 1;
                    match book.placed().get(&w).and_then(|v| v.get(i)) {
                        Some(&(kk, _, _)) if kk == k => ns_same += 1,
                        Some(_) => ns_other += 1,
                        None => {}
                    }
                }
            }
        }
        eprintln!(
            "PLANDRAW round {round}: planned over-full edge-layers {}, vias without a static site {ns} (drawing placed {ns_same} in the planned traversal, {ns_other} in another); drawing over-full {over_n}; planned fits -> drawn over {}, planned over -> drawn fits {}",
            cm_plan.overfull_list().len(),
            plan_vs_draw.0,
            plan_vs_draw.1
        );
        // via-reloc-pack: every "planned fits -> drawn over" edge-layer with its passes whose layer
        // or via disc the drawing has other than the plan, and those wires' via traversals: plan
        // (capacity model), relocated, placed by the drawing.
        let planned: BTreeSet<(usize, usize)> = cm_plan.overfull_list().into_iter().collect();
        let nl = proj.n_layers;
        for (i, _) in dr.over.iter().enumerate().filter(|&(i, &o)| o && !planned.contains(&(i / nl, i % nl))) {
            let (e, l) = (i / nl, i % nl);
            let mut parts = Vec::new();
            for &p in &st.edge_order[e] {
                let w = st.passes[p].wire;
                let (lp, ld) = (cm_plan.pass_layer[p], dr.pass_layer[p]);
                let (dp, dd) = (cm_plan.pass_disc[p], dr.pass_disc[p]);
                let disc = dp.iter().zip(dd.iter()).any(|(a, b)| (a - b).abs() > 1.0);
                if lp == ld && !disc && lp != l as i32 && dp[0].max(dp[1]) <= 0.0 {
                    continue;
                }
                let placed: Vec<usize> = book.placed().get(&w).map_or(Vec::new(), |v| v.iter().map(|x| x.0).collect());
                parts.push(format!("w{w} net {} layer {lp}->{ld}{} ks plan {:?} reloc {:?} placed {placed:?}", st.wires[w].net, if disc { format!(" disc {:.0?}->{:.0?}", dp, dd) } else { String::new() }, cm_plan.via_k[w], book.plans().get(&w).map(|x| x.at.clone())));
            }
            eprintln!("PLANDRAW fits->over edge {e} layer {l}: {}", parts.join(" | "));
        }
    }
    let octi_on = dr.octi.on;
    let drawn_ok = draw_main(&cx, &mut book, &mut dr, &live, &mut timed_out);
    book.check(&dr, "draw_main");
    stage_snap(ri, &book, "draw_main");
    // ---- Never drop (M-B1): every wire still without copper (its drawing found no legal
    // geometry) is drawn once more, in force mode, against all copper drawn so far: its vias
    // placed once (the ones its failed drawing kept at the plan's site as they are, keep-legal-vias;
    // the others legal sites first, else the least violating one) and the wire drawn once on its
    // best geometry; the rules it breaks are recorded with it and priced by the `violation` factor
    // (costly, not failed). FF-2 (user 2026-12-03 "clean slate"): no probe drawings, no second
    // drawing; a wire this one drawing cannot place stays unrouted.
    let (n_forced, forced_list) = never_drop(&cx, &mut book, &mut dr, &live);
    book.check(&dr, "never_drop");
    stage_snap(ri, &book, "never_drop");
    // r8 RCA (`TOPO_VIAFINAL`, copper-neutral): every placed via's violations against the final
    // copper, as the drawing's checker sees them (det qm: a via KiCad finds on C22.1).
    if crate::dbg::on("TOPO_VIAFINAL") {
        for (&w, vs) in book.placed() {
            for &(k, p, sz) in vs {
                let v = dr.via_site_viols(w, p, sz);
                let deep = v.iter().map(|x| x.depth_nm).fold(0.0, f64::max);
                eprintln!("VIAFINAL wire {w} net {} k {k} at ({:.4},{:.4}) d {} viols {} deepest {:.0} [{}]", st.wires[w].net, p.x / 1e6, -p.y / 1e6, sz.d, v.len(), deep, v.iter().map(|x| format!("{} {} {:.0}", x.kind, x.against, x.depth_nm)).collect::<Vec<_>>().join("; "));
            }
        }
    }
    // draw-loss-shorts r5 (invariant 0): no via is left in the drawing's copper without its wire
    // drawn (a kept via not released would be an obstacle no wire owns).
    let orphans = dr.orphan_vias(&|w| book.drawn().contains_key(&w));
    if orphans > 0 {
        warnings.push(format!("drawing: {orphans} vias left in the copper without their wire drawn (an engine bug, please report)"));
    }
    // draw-loss-shorts r5 (lead 2026-11-27, power via rule): every via smaller than its net
    // class via, per net with the reason.
    if let Some(line) = shrunk_vias_line(model, opts, &dr, book.drawn(), book.placed()) {
        warnings.push(line);
    }
    // TW2: how the drawing drew each run (`realise = "erbs"`): the ERBS line and result.json route.erbs.
    let mut erbs_runs = (opts.realise == Realise::Erbs && erbs_err.is_none()).then(|| super::super::joint::tally(book.drawn().values(), &dr.joint, opts.erbs_conflict_keep));
    if let Some(rep) = erbs_runs.as_mut() {
        // Only the runs of wires that were drawn; their connection by name.
        rep.no_band_list.retain(|x| book.drawn().contains_key(&x.wire));
        for x in &mut rep.no_band_list {
            let c = &dec.connections[conn_of[wire_conn[x.wire]]];
            x.net = model.net_name(c.net).map_or(c.net.to_string(), String::from);
            (x.from, x.to) = (c.from.label.clone(), c.to.label.clone());
        }
    }
    debug_assert!(erbs_runs.as_ref().is_none_or(|r| r.lost_to_other == 0), "TW2 I1: a reserved band was taken out by another wire");
    // ---- Junctions (D5 net trees): a branch whose trunk was not drawn, or that reaches its
    // junction on another layer than the trunk passes it, is not connected: its copper goes and
    // its connection fails (locally; the rest of the tree stays).
    let junction_join_vias = if tree_free { join_junctions(&cx, &mut book, &mut dr, &mut term_over, &mut warnings) } else { 0 };
    book.check(&dr, "join_junctions");
    stage_snap(ri, &book, "join_junctions");
    // ---- The vias by cause (report line) ----
    let end_pads = |w: WireId| [st.wires[w].pa, st.wires[w].pb];
    let causes = |plans: &BTreeMap<WireId, Plan>, drawn: &BTreeMap<WireId, WireOut>| -> String {
        let (mut total, mut pad_forced, mut crossing, mut close, mut one_via, mut pairs_aba) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
        for (w, wo) in drawn {
            let v = &wo.vias;
            if v.is_empty() {
                continue;
            }
            let [pa, pb] = end_pads(*w);
            let forced = match (b.smd_layer(pa), b.smd_layer(pb)) {
                (Some(x), Some(y)) if x != y => 1,
                _ => 0,
            };
            total += v.len();
            pad_forced += forced.min(v.len());
            crossing += v.len() - forced.min(v.len());
            if v.len() == 1 {
                one_via += 1;
            }
            if let Some(pl) = plans.get(w) {
                if pl.layers.len() >= 3 && pl.layers.windows(3).any(|x| x[0] == x[2]) {
                    pairs_aba += 1;
                }
            }
            close += v.windows(2).filter(|x| (x[1].0 - x[0].0).len() < 3.0 * MM).count();
        }
        format!(
            "{total} wire vias: {pad_forced} forced by SMD pads on different layers, {crossing} by crossings or capacity (the capacity refinement relabels, it adds no via), {one_via} wires with one via, {pairs_aba} wires with a layer pair A-B-A, {close} via pairs of one wire closer than 3 mm; {} plane stub vias",
            plane_res.iter().filter(|(_, r)| r.as_ref().is_ok_and(|o| o.via.is_some())).count()
        )
    };
    tlog("drawing + feedback", t_draw);
    if ctl.is_discarded() {
        // limit-p3p4: the dialog's Cancel came while the traces were drawn: no fuse,
        // polish or stitching for a job that is abandoned.
        return RoundOut::not_drawn(model, opts, None, Some(DISCARDED.to_string()), None);
    }
    if super::super::par::meter::on() {
        eprintln!("[topo round {round}] {}", super::super::par::meter::report());
    }
    // The nets' drawn wires and terminals, and their copper pieces (the split guard of the
    // straightening, the fuse and the polish, [`super::super::netconn`]).
    let nets = NetCx::new(&st, b, book.drawn());
    let pieces_of = |net: i32, drawn: &BTreeMap<WireId, WireOut>, extra: Option<(WireId, &WireOut)>| nets.pieces_of(net, drawn, extra);
    // first-draw-45 P4 step 2: the straightening pass (Staepelaere 1992, StraightenLayer, ch. 5
    // p. 15), part of the drawing (so the variant as drawn has it): the wires in the draw (sweep)
    // order, each one's jogs redrawn where the neighbours drawn and straightened before it leave
    // room, its middle legs beside them (each segment pushed onto the transformed ones, PDF pp.
    // 16, 33). Keep points: the other wires' ends and vias of the net on it ([`super::super::netconn::feet_on`]);
    // the split guard as for the fuse and the polish.
    free_snap("draw", book.drawn(), &st);
    if octi_on && opts.octi_straighten {
        straighten(&cx, &nets, &mut book, &mut dr, &live, &mut warnings);
    }
    free_snap("straighten", book.drawn(), &st);
    book.check(&dr, "straighten");
    stage_snap(ri, &book, "straighten");
    ctl.stage(rnd, rnds, "fuse and polish");
    let t_red = Instant::now();
    ctl.test_point("post passes begin");
    cx.dline(format!("fuse and polish ({} copper objects; straightening trials {})", dr.ents.len(), dr.stats.straighten_trials));
    // FF-2 (clean slate, RB-3): no via reduction after the drawing; the vias are the plan's.
    warnings.push(format!("vias by cause after drawing: {}", causes(book.plans(), book.drawn())));
    // ---- Fuse (D6b): a branch that leaves its junction (or a pad) beside its trunk leaves the
    // trunk's copper where the two part (TopoR FreeStyle auto move of T-points, black-box E8c-e;
    // overlap removal, REPORT section 4.C). Geometric, after everything is drawn: the checker sees
    // all copper. A wire at a pad end fuses only onto a wire not fused there itself (no cycle).
    // The state the passes after the drawing share (the fuse, the polish, the fuse pour check, the
    // split guard's self-check); the test hooks read in this order.
    let mut post = Post {
        fused: Vec::new(),
        anchors: BTreeMap::new(),
        pour_check: opts.fuse_pour_check && opts.stitch_islands && model.pours.iter().any(|z| !z.fills.is_empty()),
        moves: Vec::new(),
        polish: None,
        polish_of: BTreeMap::new(),
        pieces: BTreeMap::new(),
        pieces0: BTreeMap::new(),
        split_refused: (0, 0),
        fdbg: crate::dbg::on("TOPO_FUSEDBG"),
        guard_off: ctl.test_point("split guard off"),
        no_anchor_skip: ctl.test_point("fuse skips no anchors"),
        drop_anchor_skip: ctl.test_point("fuse drops anchors"),
    };
    if tree_free && opts.fuse_branches {
        fuse(&cx, &nets, &mut book, &mut dr, &mut post);
    }
    let n_fuse = post.moves.len();
    for (m, _) in &post.moves {
        book.note(m.w, serde_json::json!({"fused_onto_wire": m.onto}));
    }
    free_snap("fuse", book.drawn(), &st);
    book.check(&dr, "fuse");
    stage_snap(ri, &book, "fuse");
    // M-45: what the steps after the drawing left not at 0/45/90 degrees (a fused branch end)
    // becomes an elbow or Z where the checker accepts it.
    if octi_on {
        polish(&cx, &nets, &mut book, &mut dr, &mut post, &mut warnings);
    }
    for (m, _) in &post.moves[n_fuse..] {
        book.note(m.w, serde_json::json!({"polished": "redrawn at 0/45/90 degrees"}));
    }
    free_snap("polish", book.drawn(), &st);
    book.check(&dr, "polish");
    stage_snap(ri, &book, "polish");
    if !post.moves.is_empty() {
        let pc = PourCtx { model, opts, dec, term_over: &term_over, signal, reg, ctl, rstop, conn_of, wire_conn: &wire_conn, st: &st, moves: &post.moves, polish_of: &post.polish_of };
        warnings.extend(fuse_pour_check(&pc, &mut book, &mut dr, &mut post.fused, &mut post.polish));
        book.check(&dr, "fuse_pour_check");
        stage_snap(ri, &book, "fuse_pour_check");
    }
    if let Some((n, len)) = post.polish {
        warnings.push(polish_line(n, len / MM));
    }
    if tree_free && opts.fuse_branches {
        warnings.push(fuse_line(&post.fused));
    }
    // The split guard's self-check (rule 12: every path, the fuse pour check's undo too): a net
    // the steps after the drawing touched whose copper joined before them ends apart.
    let split_nets: Vec<String> = post
        .pieces0
        .iter()
        .filter(|&(&net, p0)| super::super::netconn::worse(p0, &pieces_of(net, book.drawn(), None)))
        .map(|(&net, _)| model.net_name(net).map_or_else(|| net.to_string(), String::from))
        .collect();
    warnings.extend(split_line(post.split_refused.0, post.split_refused.1, &split_nets));
    // Vias in a narrow pass (the `via_squeeze` factor's report): a drawn wire via whose
    // passages keep less slack than half its diameter in the drawing's packing.
    {
        let (mut n_vias, mut narrow) = (0usize, 0usize);
        for &w in book.drawn().keys() {
            let Some(vs) = book.placed().get(&w) else { continue };
            let ci = conn_of[wire_conn[w]];
            let ctx = WireCtx { net: dec.connections[ci].net, tier: dec.connections[ci].tier };
            for &(k, p, sz) in vs {
                n_vias += 1;
                let slack = dr.via_slack(w, k);
                if slack < 0.5 * sz.d as f64 {
                    narrow += 1;
                    let ev = Event::ViaSqueeze { wire: w, at: p, slack_nm: slack, via_nm: sz.d as f64 };
                    for f in reg.findings(std::slice::from_ref(&ev), &ctx) {
                        if f.level >= Report::Warning {
                            warnings.push(format!("{} ({}): {}", model.net_name(ctx.net).unwrap_or(""), dec.connections[ci].from.label, f.text));
                        }
                    }
                }
            }
        }
        warnings.push(format!("via_squeeze: {narrow} of {n_vias} wire vias in a narrow pass (less slack than half the via diameter next to them)"));
    }
    if ctl.limit.in_drawing() && ctl.limit.draw_grace_hit() {
        // draw-bound (user 2026-12-02): loud, the final drawing off the clock had its optional passes cut
        warnings.push(draw_bound_line(ctl.limit.seconds().unwrap_or(0.0), ctl.limit.draw_grace_s().unwrap_or(0.0), ctl.limit.wall_s(), t_draw.elapsed().as_secs_f64()));
    }
    tlog("post passes", t_red);
    if let Some(path) = crate::dbg::val("TOPO_DUMP") {
        // One file per whole-route round, like `TOPO_DIAG`.
        let _ = std::fs::write(format!("{path}.s{}.r{round}", opts.seed), dr.dump());
    }
    let diag = std::mem::take(&mut dr.diag);
    let forced_stats = dr.stats;
    // Debug (`TOPO_ERBS_DUMP` with `realise = "sequential"`): the plan's ERBS model and over-full
    // cuts dumped after the drawing (read by the packing classifier); nothing reads the result, so
    // the copper and the drawing's time are those of the run without the dump.
    if opts.realise != Realise::Erbs && crate::dbg::on("TOPO_ERBS_DUMP") {
        let pts: BTreeMap<WireId, Vec<(usize, Vec2)>> = book.placed().iter().map(|(&w, v)| (w, v.iter().map(|x| (x.0, x.1)).collect())).collect();
        let layers: Vec<usize> = (0..b.n_signal).collect();
        let conn = |w: WireId| conn_of_wire(&wire_conn, conn_of, w);
        let mo = super::super::cutflow::MeasureOpts::from_options(opts);
        let _ = super::super::erbs::realise(&st, &lr.events, packer, bottom, &conn, &pts, &dr.pad_end, &super::super::board::outline_segments(model), &mo, &layers, &live, super::super::erbs::ErbsOpts::default());
    }
    if let Some(d) = crate::dbg::val("TOPO_ERBS_DUMP") {
        let nets: serde_json::Map<String, serde_json::Value> = model.nets.iter().map(|n| (n.code.to_string(), serde_json::Value::from(n.name.clone()))).collect();
        let _ = std::fs::write(std::path::Path::new(&d).join("nets.json"), serde_json::Value::Object(nets).to_string());
    }
    let via_counts = super::round_report::final_via_placements(&dr, book.drawn());
    warnings.extend(draw_report_lines(&DrawFacts {
        dr: &dr,
        diag: &diag,
        lr: &lr,
        opts,
        plans: book.plans(),
        drawn: book.drawn(),
        live: &live,
        plane_res: &plane_res,
        erbs_line: &erbs_line,
        erbs_runs: &erbs_runs,
        erbs_err: &erbs_err,
        erbs_failed: &erbs_failed,
        plan_over,
        plan_nosite,
        n_dropped,
        over_n,
        plan_vs_draw,
        drawn_ok,
        plan_vias,
        via_counts: &via_counts,
        junction_join_vias,
    }));
    if let Some(path) = crate::dbg::val("TOPO_DIAG") {
        let rows: Vec<String> = diag
            .iter()
            .map(|d| {
                let nm = |x: f64| (x / 1e3).round() / 1e3;
                format!(
                    "{{\"wire\":{},\"net\":{},\"layer\":{},\"w\":{},\"passes\":{},\"over_passes\":{},\"class\":\"{}\",\"against\":{:?},\"gap\":{},\"req\":{},\"at\":[{},{}],\"from\":[{},{}],\"to\":[{},{}],\"pre_bad\":{:?},\"bumps\":{},\"static_infeasible\":{},\"against_via\":{}}}",
                    d.wire, d.net, d.layer, nm(d.width_nm), d.passes, d.over_passes, d.class, d.against, d.gap_nm, d.req_nm,
                    nm(d.at.x), nm(-d.at.y), nm(d.from.x), nm(-d.from.y), nm(d.to.x), nm(-d.to.y), d.pre_bad, d.bumps, d.static_infeasible, d.against_via
                )
            })
            .collect();
        // One file per whole-route round (`<path>.r<round>`): the feedback rounds repeat the route.
        let _ = std::fs::write(format!("{path}.r{round}"), format!("[{}]", rows.join(",\n")));
    }
    let (mut out, mut necking, drawn, hist) = book.finish();
    let t_tr = Instant::now();
    let mut tsrc = trace_src(ri, &st, &wire_conn, conn_of, &drawn, &dr, hist);
    tsrc.hist.cost_s += t_tr.elapsed().as_secs_f64();
    drop(dr);
    // ---- D7: the pairs' wires become two coupled tracks each ----
    if !pairs.coupled.is_empty() || !pairs.single.is_empty() {
        let t_dp = Instant::now();
        let real_checker = Checker::new(model_real, opts);
        let t_tr = Instant::now();
        let before: Vec<Vec<Item>> = out.iter().map(|o| o.items.clone()).collect();
        tsrc.hist.cost_s += t_tr.elapsed().as_secs_f64();
        warnings.extend(realise_pairs(model_real, opts, pairs, &mut out, &mut necking, octi_on, &real_checker, dec));
        // copper-trace: the connections the pairs' realisation redrew
        let t_tr = Instant::now();
        tsrc.pairs = (0..out.len()).filter(|&c| out[c].items != before[c]).collect();
        tsrc.pair_why = pairs.why.clone();
        tsrc.hist.cost_s += t_tr.elapsed().as_secs_f64();
        tlog("diff pairs", t_dp);
        ctl.stage_snap(opts.stage_snapshots, "diff_pairs", || outcome_snap(&out, &[]));
    }
    let isl = planes::islands(model, b, &out_vias(&out, &plane_reqs), &plane_reqs);
    warnings.extend(isl);
    // ---- Assemble the result ----
    let first_layer = signal[0];
    let name_of = |net: i32| model.net_name(net).map_or(String::new(), String::from);
    let asm = assemble(model, dec, &out, &term_over, first_layer, reg);
    // Warning-level factor findings (necking) of a set of necked stretches.
    let warn_n = |nk: &[(usize, Event)]| -> usize {
        nk.iter()
            .map(|(ci, ev)| {
                let ctx = WireCtx { net: dec.connections[*ci].net, tier: dec.connections[*ci].tier };
                reg.findings(std::slice::from_ref(ev), &ctx).iter().filter(|f| f.level >= Report::Warning).count()
            })
            .sum()
    };
    let n_copper = b.signal_layers.len().max(1);
    let crit_main = criteria(model, model_real, dec, &asm, &out, warn_n(&necking), n_copper, reg, opts);
    if crate::dbg::on("TOPO_FUSEDBG") {
        // Debug: the connections each variant counts as an error (open or violating), to compare.
        let errs = |o: &[Outcome]| -> Vec<usize> { o.iter().enumerate().filter(|(_, x)| !x.routed || !x.viol.is_empty()).map(|(i, _)| i).collect() };
        eprintln!("VARIANT fused errors {:?}", errs(&out));
    }
    let Assembled { items, item_conn, reports, nets, length_by_layer, tot_len, tot_vias, violations: viol_list, diff_pairs: dp_list } = asm;
    if edge_ignored {
        let rule = model.rules.edge_clearance as f64;
        let outline = board::outline_segments(model);
        let ctx = WireCtx::default();
        let mut n = 0usize;
        for it in &items {
            let Item::Track(t) = it else { continue };
            let crate::geom::quant::TrackPrim::Seg { a, b } = t.prim else { continue };
            let (a, b) = (Vec2 { x: f64::from(a.x), y: -f64::from(a.y) }, Vec2 { x: f64::from(b.x), y: -f64::from(b.y) });
            let near = outline
                .iter()
                .map(|&(c, d)| super::super::draw::seg_seg_dist(a, b, c, d))
                .fold(f64::INFINITY, f64::min);
            let gap = near - 0.5 * t.width as f64;
            if gap < rule - 1.0 {
                let ev = Event::IgnoredRuleViolated { rule: "copper_edge_clearance".into(), at: (a + b) * 0.5, amount_nm: rule - gap };
                n += 1;
                for f in reg.findings(std::slice::from_ref(&ev), &ctx) {
                    if f.level >= Report::Warning {
                        warnings.push(f.text);
                    }
                }
            }
        }
        if n > 0 {
            warnings.push(format!("ignored_rule: {n} track segments violate the copper edge clearance (check set to ignore in KiCad); priced by the ignored_rule factor"));
        }
    }
    let routed_n = reports.iter().filter(|r| r.status == "routed").count();
    let nets_total = nets.iter().filter(|n| n.connections > 0).count();
    let nets_routed = nets.iter().filter(|n| n.connections > 0 && n.status == "routed").count();
    let diff_failed = reports.iter().filter(|r| r.reason == DIFF_PAIR).count();
    if diff_failed > 0 {
        warnings.push(format!("diff pairs skipped: {diff_failed} connections ({DIFF_PAIR})"));
    }
    if unlayerable_errors > 0 {
        warnings.push(if opts.allow_violations {
            format!("layering errors: {unlayerable_errors} different-net crossings cannot be layered (drawn anyway: violations, never drop)")
        } else {
            format!("layering errors: {unlayerable_errors} different-net crossings cannot be layered (not emitted)")
        });
    }
    let mut p2r: Vec<f64> = (0..st.wires.len())
        .filter(|&w| st.wires[w].alive || dropped.contains(&w))
        .map(|w| wlen[w] / (proj.pos[st.wires[w].b] - proj.pos[st.wires[w].a]).len().max(1.0))
        .collect();
    p2r.sort_by(f64::total_cmp);
    let q = |f: f64| p2r.get(((p2r.len() as f64 - 1.0) * f).round() as usize).copied().unwrap_or(1.0);
    warnings.push(format!(
        "P2 topology before drawing: path length over straight distance median {:.2}, p90 {:.2}, max {:.2}, {} wires above 3",
        q(0.5),
        q(0.9),
        q(1.0),
        p2r.iter().filter(|&&r| r > 3.0).count()
    ));
    warnings.push(format!(
        "capacity: after P3 {} edge-layers are overfull when packed (a wire that does not fit is drawn on its best geometry as a violation, or with allow_violations = false not emitted)",
        over_n
    ));
    if b.signal_layers.len() > b.n_signal {
        let (mut nm, mut cuts) = (0.0, 0usize);
        for (_, pts) in drawn.values().flat_map(|wo| wo.runs.iter()).filter(|(l, _)| *l >= b.n_signal) {
            nm += pts.windows(2).map(|x| (x[1] - x[0]).len()).sum::<f64>();
            cuts += 1;
        }
        warnings.push(format!(
            "planes ([planes] signals = {}): {:.1} mm of signal copper on plane layers, {} plane cuts (P3 planned {} wires with a plane stretch)",
            opts.plane_signals,
            nm / MM,
            cuts,
            lr.stretches.iter().filter(|s| s.iter().any(|(l, _)| *l as usize >= b.n_signal)).count()
        ));
    }
    warnings.push(format!(
        "topological core S2a: {} wires in P2 ({} double-crossing swaps), P3 vias {}, {} triangles",
        st.wires.iter().filter(|w| w.alive).count() + dropped.len(),
        swaps,
        lr.vias,
        proj.tris.len()
    ));
    let mut findings: Vec<Finding> = Vec::new();
    for (ci, ev) in &necking {
        let ctx = WireCtx { net: dec.connections[*ci].net, tier: dec.connections[*ci].tier };
        for f in reg.findings(std::slice::from_ref(ev), &ctx) {
            findings.push(Finding { text: format!("{} ({}): {}", name_of(ctx.net), dec.connections[*ci].from.label, f.text), ..f });
        }
    }
    for f in findings.iter().filter(|f| f.level >= Report::Warning) {
        warnings.push(f.text.clone());
    }
    if octi_on {
        let (mut n_any, mut mm_any, mut n_acute) = (0usize, 0.0f64, 0usize);
        for (_, ev) in &necking {
            match ev {
                Event::AnyAngle { mm, .. } => {
                    n_any += 1;
                    mm_any += mm;
                }
                Event::AcuteBend { .. } => n_acute += 1,
                _ => {}
            }
        }
        warnings.push(format!(
            "octilinear drawing ([drawing] style): {} runs redrawn at 0/45/90 degrees, {} octilinear runs rejected by the clearance check (taut run kept), {:.1} s; {n_any} stretches not at 0/45/90 degrees ({mm_any:.1} mm, any_angle), {n_acute} acute bends (acute_bend)",
            forced_stats.octi_ok, forced_stats.octi_rejected, forced_stats.octi_s
        ));
    }
    if let Some(line) = mono_line(&forced_stats) {
        warnings.push(line);
    }
    // Never drop (M-B1): a summary and one line per rule the written copper breaks (place, type,
    // cause), at the `violation` factor's report level.
    if opts.allow_violations {
        warnings.extend(never_drop_lines(&ViolFacts { model, dec, reg, out: &out, viol_list: &viol_list, reports: &reports, forced_stats: &forced_stats, forced_list: &forced_list, octi_on, n_forced, n_via_forced, unlayerable_errors }));
    }
    let stop = if ctl.is_cancelled() {
        "cancel"
    } else if timed_out {
        "timeout"
    } else {
        "converged"
    };
    ctl.update("done", 4, routed_n, nconn, tot_vias, t0.elapsed().as_secs_f64());
    // M1 compass, `[capacity] compass_cut_check` (model = "edges"; off by default, harness.score_runs
    // turns it on): the read-only cut test of the plan handed to the drawing, after the drawing; its
    // time goes back to the run's limit ([`RunControl::measured`]), so it never takes loop time.
    if let Some(cp) = compass_plan.as_mut().filter(|_| opts.compass_cut_check) {
        let t_chk = Instant::now();
        let mut pk = Packer::for_model(model, opts, proj);
        pk.via_squeeze = packer.via_squeeze;
        pk.cuts = Some(super::super::cutmodel::CutCtx::new(super::super::cutmodel::CutOpts::from_options(opts), board::outline_segments(model)));
        let lname = |l: usize| b.signal_layers.get(l).and_then(|&id| model.layers.iter().find(|x| x.id == id)).map_or(format!("layer {l}"), |x| x.name.clone());
        let wc = |w: WireId| conn_of_wire(&wire_conn, conn_of, w);
        let fset = forced.borrow().clone();
        super::super::refine::meter::suspended(|| {
            let cm_chk = CapModel::new(&st, &pk, &dirs_plan, &lr.events, bottom, 1.0);
            if cm_chk.cut.is_some() {
                let view = super::super::compass::PlanView { st: &st, lr: &lr, cm_edge: &cm_plan, cm_cut: Some(&cm_chk), bottom, conn: &wc, layer: &lname, forced: &fset, pad_exits: None };
                super::super::compass::model_check(&view, cp);
            }
        });
        ctl.measured(t_chk.elapsed().as_secs_f64());
    }
    let result = RouteResult {
        items,
        remove_uuids: Vec::new(),
        connections_total: reports.len(),
        routed: routed_n,
        partial: 0,
        failed: reports.len() - routed_n,
        connections: reports,
        nets,
        nets_total,
        nets_routed,
        total_length_nm: tot_len,
        length_outside_pads_nm: tot_len,
        vias: tot_vias,
        length_by_layer_nm: length_by_layer,
        sites: 0,
        iterations: 1,
        converged: !timed_out,
        timed_out,
        stop_reason: stop.into(),
        runtime_s: t0.elapsed().as_secs_f64(),
        threads_used: 1,
        warnings,
        debug_switches: BTreeMap::new(),
        profile: None,
        item_conn,
        variants: Vec::new(),
        moves: super::super::moves::KINDS.iter().map(|&k| (k.name().to_string(), tally.applied_of(k))).collect(),
        violations: viol_list,
        diff_pairs: dp_list,
        limit: None,
        bests: Vec::new(),
        erbs: erbs_runs,
        draw_absorb: None,
        counters: Some(crate::route::BlindCounters { plan_fits_drawn_over: plan_vs_draw.0, plan_over_drawn_fits: plan_vs_draw.1, vias: via_counts, plane_stubs: plane_rungs(model, stubs) }),
        compass: compass_plan.map(|mut c| {
            c.drawn_shrinkages = crit_main.shrinkages;
            c
        }),

        plan: plan_dump,
        trace: None,
        stages: None,
        trace_s: None,
        trace_src: Some(std::sync::Arc::new(tsrc)),
    };
    RoundOut { result, crit: crit_main, lp: loop_end, skipped: None, nothing: None, draw_exempt: rstop.draw_exempt.get(), drew: drew_row, extra: extra_rows, loop_counts }
}

/// What every phase of the drawing reads (CH-10): the round's inputs, the plan's state, the
/// junctions of the net trees and the drawing's clocks.
struct DrawCx<'c, 'a, 'r> {
    ri: &'c RoundIn<'a, 'r>,
    st: &'c State<'c>,
    lr: &'c layers::LayerReport,
    conn_of: &'c [usize],
    wire_conn: &'c [usize],
    pad_verts: &'c BTreeMap<i32, Vec<(VertId, ObsId)>>,
    /// [`tree::junctions`] with `[search] net_tree = free`, else none.
    tree_js: Vec<(WireId, usize, WireId, usize, VertId)>,
    t_draw: Instant,
    /// pause-button: the drawing's start on the run's clock (the drawing bound, `drawing_grace_s`)
    t_draw_c: Instant,
}

impl DrawCx<'_, '_, '_> {
    /// A progress line of the drawing.
    fn dline(&self, what: String) {
        self.ri.ctl.cycle_line(format!("drawing: {what}, {:.1} s into the drawing", self.t_draw.elapsed().as_secs_f64()));
    }
    /// draw-bound (user 2026-12-02): the stop test of the optional passes that had none (straightening,
    /// fuse, octilinear polish): the drawing bound of the final drawing off the clock only, so a
    /// drawing the limit counts (timeout_scope = "all") runs them as before
    fn off_clock_stop(&self) -> bool {
        self.ri.ctl.limit.in_drawing() && self.ri.ctl.limit.draw_grace_over(self.t_draw_c) && self.ri.ctl.limit.note_draw_grace()
    }
    /// Where each branch meets its drawn trunk: the trunk run's point nearest the junction vertex,
    /// on the layer the branch ends on.
    fn joint_of(&self, bw: WireId, book: &DrawBook) -> Option<((WireId, usize), Vec2)> {
        let proj = &self.ri.b.proj;
        let &(_, end, tw, _, v) = self.tree_js.iter().find(|j| j.0 == bw)?;
        let pl = book.plans().get(&bw)?;
        let layer = if end == 0 { *pl.layers.first()? } else { *pl.layers.last()? };
        let pv = book.jpos().get(&v).copied().unwrap_or(proj.pos[v]);
        let mut best: Option<(f64, Vec2)> = None;
        for (l, pts) in &book.drawn().get(&tw)?.runs {
            if *l != layer {
                continue;
            }
            for x in pts.windows(2) {
                let q = seg_foot(pv, x[0], x[1]);
                let d = (q - pv).len();
                if best.is_none_or(|b| d < b.0) {
                    best = Some((d, q));
                }
            }
        }
        best.map(|b| ((bw, end), b.1))
    }
    /// The branch `bw` ends at its joint (`dr.end_at`) when it is drawn.
    fn pin_joint(&self, dr: &mut Drawer, bw: WireId, book: &DrawBook) {
        if let Some((key, q)) = self.joint_of(bw, book) {
            dr.end_at.insert(key, q);
        }
    }
}

/// The nets' drawn wires and terminals, and their copper pieces (the split guard of the
/// straightening, the fuse and the polish, [`super::super::netconn`]).
struct NetCx<'c> {
    st: &'c State<'c>,
    b: &'c board::Board,
    net_wires: BTreeMap<i32, Vec<WireId>>,
    net_terms: BTreeMap<i32, Vec<usize>>,
}

impl<'c> NetCx<'c> {
    fn new(st: &'c State<'c>, b: &'c board::Board, drawn: &BTreeMap<WireId, WireOut>) -> Self {
        let mut net_wires: BTreeMap<i32, Vec<WireId>> = BTreeMap::new();
        for &w in drawn.keys() {
            net_wires.entry(st.wires[w].net).or_default().push(w);
        }
        let mut net_terms: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
        for (o, ob) in b.proj.obstacles.iter().enumerate() {
            if let Some(n) = ob.net.filter(|&n| n != 0 && !ob.bare) {
                net_terms.entry(n).or_default().push(o);
            }
        }
        NetCx { st, b, net_wires, net_terms }
    }
    /// The pads (and other fixed copper) of net `net`.
    fn terms_of(&self, net: i32) -> Vec<super::super::netconn::Term<'c>> {
        let proj = &self.b.proj;
        self.net_terms
            .get(&net)
            .map_or(&[][..], |v| v.as_slice())
            .iter()
            .map(|&o| {
                let ob = &proj.obstacles[o];
                super::super::netconn::Term { poly: &ob.poly, layers: ob.layers, center: ob.center }
            })
            .collect()
    }
    /// The pieces of net `net` with the drawn wires `drawn` (`extra`: one wire taken out of it).
    fn pieces_of(&self, net: i32, drawn: &BTreeMap<WireId, WireOut>, extra: Option<(WireId, &WireOut)>) -> super::super::netconn::Conn {
        let st = self.st;
        let ws = self.net_wires.get(&net).map_or(&[][..], |v| v.as_slice());
        let pcs: Vec<super::super::netconn::Piece> = ws
            .iter()
            .filter_map(|&w| {
                let wo = match extra {
                    Some((x, o)) if x == w => o,
                    _ => drawn.get(&w)?,
                };
                Some(wo.piece(st.wires[w].w / 2.0))
            })
            .collect();
        super::super::netconn::conn(&pcs, &self.terms_of(net))
    }
}

/// The state the passes after the drawing share (the fuse, the polish, the fuse pour check, the
/// split guard's self-check).
struct Post {
    /// (price gain, length gain mm) of every fuse applied, for the report line.
    fused: Vec<(f64, f64)>,
    /// Points of a wire's copper that other copper ends on (a planned branch point, a fused foot): fixed
    /// vertices for the polish (fuse-octi r4: a polish that redrew the segment under a foot orphaned
    /// the branch, qmtech JS2_9).
    anchors: BTreeMap<WireId, Vec<Vec2>>,
    /// Fuse pour check ([`super::super::fusepour`], after the octilinear polish: the variant table judges
    /// the copper the steps after the fuse leave) runs.
    pour_check: bool,
    /// Each applied move with the state it replaced (drawn wire, outcome, necked stretches of its
    /// connection), in the order made.
    moves: Vec<(super::super::fusepour::Move, Saved)>,
    /// The polish's report numbers (segments, length added nm).
    polish: Option<(usize, f64)>,
    /// Per polish move (index in `moves`) its own: the line is written after the check, without the
    /// undone moves (V5).
    polish_of: BTreeMap<usize, (usize, f64)>,
    /// fuse-octi r4 (H1 part 2): the split guard of the fuse and the polish ([`super::super::netconn`]):
    /// a step that splits a net's drawn copper and pads that were joined is not taken (partitions,
    /// r6) (qmtech JS2_9 r3 and main's JS1_2: a branch fused onto a free-angle trunk segment that
    /// the polish then redrew as an elbow without its foot, a dangling branch for KiCad Cleanup).
    /// The partition per net as the copper is now (made at the net's first step).
    pieces: BTreeMap<i32, super::super::netconn::Conn>,
    /// The partition per net before the fuse pass.
    pieces0: BTreeMap<i32, super::super::netconn::Conn>,
    /// Steps not taken by the guard: (fuse, polish).
    split_refused: (usize, usize),
    fdbg: bool,
    /// Test hook "split guard off": the guard lets every step through (its self-check then names
    /// the net a dropped foot split).
    guard_off: bool,
    /// Test hook "fuse skips no anchors": the fuse's cut-part skip (bookkeeping anchors and copper
    /// KiCad joins to it) is off, so only the split guard keeps the net together at the fuse.
    no_anchor_skip: bool,
    /// Test hook "fuse drops anchors": only the bookkeeping anchors go; the copper found on the
    /// geometry still keeps the fuse off its cut part.
    drop_anchor_skip: bool,
}

// Pass layers as far as the plans fix them (a via interval leaves its passes open): the via
// side test of `place_vias` reads them; a wire's become exact once its vias are placed.
fn set_layers(pl: &Plan, vs: Option<&[(usize, Vec2, crate::vias::ViaSize)]>, passes: &[usize], out: &mut [i32]) {
    for (k, &pid) in passes.iter().enumerate() {
        let mut l = pl.layers[0] as i32;
        for (i, &(ka, kb)) in pl.vias.iter().enumerate() {
            let kv = vs.map(|v| v[i].0);
            let after = match kv {
                Some(kv) => k >= kv,
                None if k >= kb => true,
                None if k < ka => false,
                None => {
                    l = -1;
                    break;
                }
            };
            if after {
                l = pl.layers[i + 1] as i32;
            }
        }
        out[pid] = l;
    }
}

/// Phase 1 of the drawing: the vias of every wire in the draw order (they are obstacles for the
/// wires drawn next); returns the wires with vias, in the draw order, and how many wires had their
/// vias placed by force.
fn place_all_vias(cx: &DrawCx, book: &mut DrawBook, dr: &mut Drawer, draw_order: &[WireId], timed_out: &mut bool) -> (Vec<WireId>, usize) {
    let RoundIn { opts, rstop, .. } = *cx.ri;
    let DrawCx { st, conn_of, wire_conn, .. } = *cx;
    let mut live: Vec<WireId> = Vec::new();
    let mut via_forced: Vec<(WireId, String)> = Vec::new();
    for &w in draw_order {
        if rstop.expired() {
            *timed_out = true;
            let (k, why) = rstop.draw_cut_reason();
            book.fail_as(conn_of[wire_conn[w]], k, why);
            continue;
        }
        let mut ids = Vec::new();
        match dr.place_vias(w, &book.plans()[&w], &mut ids) {
            Ok(v) => {
                set_layers(&book.plans()[&w], Some(&v), &st.wires[w].passes, &mut dr.prov_layer);
                book.place(w, v, ids);
                live.push(w);
            }
            Err(r) => {
                for &pid in &st.wires[w].passes {
                    dr.prov_layer[pid] = -1;
                }
                for id in ids {
                    dr.uncommit(id);
                }
                if opts.allow_violations {
                    via_forced.push((w, r));
                } else {
                    book.fail(conn_of[wire_conn[w]], r);
                }
            }
        }
    }
    // Never drop (M-B1): a via without a legal site goes to its least violating site, after every
    // legal via is placed (so it takes no legal site from another wire).
    let n_via_forced = via_forced.len();
    if !via_forced.is_empty() {
        dr.force = true;
        for (w, r) in via_forced {
            let mut ids = Vec::new();
            match dr.place_vias(w, &book.plans()[&w], &mut ids) {
                Ok(v) => {
                    set_layers(&book.plans()[&w], Some(&v), &st.wires[w].passes, &mut dr.prov_layer);
                    book.place(w, v, ids);
                    live.push(w);
                    book.note_cause(conn_of[wire_conn[w]], r);
                }
                Err(e) => {
                    for id in ids {
                        dr.uncommit(id);
                    }
                    book.fail(conn_of[wire_conn[w]], e);
                }
            }
        }
        dr.force = false;
        // Draw order again (the forced ones were appended).
        let pos: BTreeMap<WireId, usize> = draw_order.iter().enumerate().map(|(i, &w)| (w, i)).collect();
        live.sort_by_key(|w| pos.get(w).copied().unwrap_or(usize::MAX));
    }
    (live, n_via_forced)
}

/// The main pass of the drawing: every wire with its vias, in the order given, once (a moved
/// junction that does not draw: once more without it); a cut wire's vias go. Returns how many
/// wires were drawn.
fn draw_main(cx: &DrawCx, book: &mut DrawBook, dr: &mut Drawer, live: &[WireId], timed_out: &mut bool) -> usize {
    let RoundIn { opts, ctl, rstop, nconn, t0, .. } = *cx.ri;
    // keep-legal-vias: a failed wire's copper goes; with never drop to come, its vias at the plan's
    // site stay (the plan owns the via point; a re-placement after the wires drawn next is a new
    // decision: qm ADV_CEC's via went from its plan site onto U3 pad 15), the searched ones go.
    let fail_drawing = |book: &mut DrawBook, dr: &mut Drawer, w: WireId, ids: Vec<usize>| {
        let ids = if opts.allow_violations {
            let n = book.placed()[&w].len().min(ids.len());
            let mut gone = dr.keep_plan_vias(w, &book.placed()[&w], &ids[..n]);
            gone.extend_from_slice(&ids[n..]);
            gone
        } else {
            ids
        };
        book.unplace(dr, w, ids);
    };
    let DrawCx { conn_of, wire_conn, .. } = *cx;
    let mut drawn_ok = 0usize;
    cx.dline(format!("drawing {} wires", live.len()));
    for (i, &w) in live.iter().enumerate() {
        if i > 0 && i % 25 == 0 {
            cx.dline(format!("{i} of {} wires drawn ({} copper objects)", live.len(), dr.ents.len()));
        }
        if rstop.expired() {
            *timed_out = true;
            dr.release_bands(w);
            // draw-loss-shorts r5: its placed vias go with it (no copper without a drawn wire)
            book.drop_vias(dr, w);
            let (k, why) = rstop.draw_cut_reason();
            book.fail_as(conn_of[wire_conn[w]], k, why);
            continue;
        }
        let ci = conn_of[wire_conn[w]];
        let mut ids = book.take_vias(w);
        if ctl.test_point("fail wire drawing") {
            // test-only fault: this wire's drawing fails (no feedback diagnosis), so never drop meets it
            dr.release_bands(w);
            fail_drawing(book, dr, w, ids);
            book.fail_as(ci, FailKind::Drawing, "drawing: injected by the test hook");
            continue;
        }
        let vh = ids[..book.placed()[&w].len().min(ids.len())].to_vec();
        cx.pin_joint(dr, w, book);
        let mut wo = dr.draw_wire(w, &book.plans()[&w], &book.placed()[&w], &mut ids);
        if !wo.ok && dr.split_at.remove(&w).is_some() {
            // 5.4: the moved junction did not draw; the wire as before.
            wo = dr.draw_wire(w, &book.plans()[&w], &book.placed()[&w], &mut ids);
        }
        if wo.ok {
            drawn_ok += 1;
            book.accept(ci, w, wo, None, vh);
        } else {
            // its copper and placed vias go (no copper without a drawn wire), but the kept ones
            fail_drawing(book, dr, w, ids);
            book.fail_as(ci, FailKind::Drawing, wo.reason);
        }
        if drawn_ok.is_multiple_of(50) {
            ctl.update("route", 3, drawn_ok, nconn, 0, t0.elapsed().as_secs_f64());
        }
    }
    // TW2: every reserved band was adopted or released with its wire; one left over would be copper
    // no wire owns (counted, invariant 0).
    let left: BTreeSet<WireId> = dr.joint.reserved.keys().map(|k| k.0).collect();
    dr.joint.left_reserved = dr.joint.reserved.len();
    for w in left {
        dr.release_bands(w);
    }
    drawn_ok
}

/// Never drop (M-B1): every wire of `live` still without copper is drawn once more, by force, on
/// the vias its failed drawing kept at the plan's site (keep-legal-vias) and the others placed again;
/// returns how many were and each one's (connection, violations).
fn never_drop(cx: &DrawCx, book: &mut DrawBook, dr: &mut Drawer, live: &[WireId]) -> (usize, Vec<(usize, usize)>) {
    let RoundIn { opts, ctl, rstop, .. } = *cx.ri;
    let DrawCx { conn_of, wire_conn, .. } = *cx;
    let mut n_forced = 0usize;
    // the forced wires (connection, violations), named in the report
    let mut forced_list: Vec<(usize, usize)> = Vec::new();
    if opts.allow_violations {
        dr.force = true;
        ctl.test_point("never drop");
        cx.dline(format!("never drop: {} wires without copper", live.iter().filter(|w| !book.drawn().contains_key(w)).count()));
        for &w in live {
            if book.drawn().contains_key(&w) {
                continue;
            }
            let ci = conn_of[wire_conn[w]];
            // a wire never drop skips (the cut, or an outcome that is no drawing failure) lets its kept vias go
            if rstop.expired() || book.out()[ci].kind != FailKind::Drawing {
                dr.release_kept(w);
            }
            if rstop.expired() {
                // the cut skips it: the reason says so (Cancel's or the limit's) and keeps why its own
                // drawing failed (user 2026-11-14: report both)
                if book.out()[ci].kind == FailKind::Drawing {
                    let (k, why) = rstop.draw_cut_reason();
                    let o = book.out_mut(ci);
                    o.reason = format!("{why} (its own drawing had failed: {})", o.reason);
                    o.kind = k;
                }
                continue;
            }
            if book.out()[ci].kind != FailKind::Drawing {
                continue;
            }
            let mut ids: Vec<usize> = Vec::new();
            dr.via_viol.remove(&w);
            let Ok(vs) = dr.place_vias(w, &book.plans()[&w], &mut ids) else {
                for id in ids {
                    dr.uncommit(id);
                }
                dr.release_kept(w);
                dr.via_viol.remove(&w);
                continue;
            };
            let vh = ids[..vs.len().min(ids.len())].to_vec();
            cx.pin_joint(dr, w, book);
            let wo = dr.draw_wire(w, &book.plans()[&w], &vs, &mut ids);
            if !wo.ok {
                for id in ids {
                    dr.uncommit(id);
                }
                dr.via_viol.remove(&w);
                continue;
            }
            n_forced += 1;
            let reason = book.out()[ci].reason.clone();
            book.note_cause(ci, reason);
            book.accept(ci, w, wo, Some(vs), vh);
            forced_list.push((ci, book.out()[ci].viol.len()));
        }
        dr.force = false;
    }
    (n_forced, forced_list)
}

/// The junctions (D5 net trees): a branch whose trunk was not drawn, or that reaches its junction
/// on another layer than the trunk passes it, is joined to it by force (never drop) or lost;
/// the connections that end elsewhere than planned get their real ends (`term_over`). Returns
/// the vias the join added.
fn join_junctions(cx: &DrawCx, book: &mut DrawBook, dr: &mut Drawer, term_over: &mut BTreeMap<usize, (TermRef, TermRef)>, warnings: &mut Vec<String>) -> usize {
    let RoundIn { model, opts, b, dec, round, .. } = *cx.ri;
    let DrawCx { st, lr, conn_of, wire_conn, .. } = *cx;
    let proj = &b.proj;
    let mut junction_join_vias = 0usize;
    let js = tree::junctions(st);
    let (mut lost_trunk, mut lost_layer) = (0usize, 0usize);
    let mut junction_joins = 0usize;
    let mut gone: BTreeSet<WireId> = BTreeSet::new();
    loop {
        let mut more = false;
        for &(bw, end, tw, _, v) in &js {
            if gone.contains(&bw) || !book.drawn().contains_key(&bw) {
                continue;
            }
            let why = if !book.drawn().contains_key(&tw) || gone.contains(&tw) {
                lost_trunk += 1;
                "drawing: its branch point lies on a connection that was not drawn"
            } else {
                let pv = dr.end_at.get(&(bw, end)).copied().unwrap_or(proj.pos[v]);
                let on = |pts: &[Vec2]| pts.windows(2).any(|x| (seg_foot(pv, x[0], x[1]) - pv).len() < 2.0);
                let tl = book.drawn()[&tw].runs.iter().find(|(_, pts)| on(pts)).map(|x| x.0);
                let bl = if end == 0 { book.drawn()[&bw].runs.first() } else { book.drawn()[&bw].runs.last() }.map(|x| x.0);
                // Any trunk run there on the branch's layer (a via at the junction ends one
                // run and starts the next on the other layer, D6b).
                if bl.is_some() && book.drawn()[&tw].runs.iter().any(|(l, pts)| Some(*l) == bl && on(pts)) {
                    continue;
                }
                if crate::dbg::on("TOPO_TREEDBG") {
                    eprintln!(
                        "TREE layer mismatch round {round}: branch {bw} end {end} trunk {tw} at ({:.3}, {:.3}): trunk run layer {tl:?} (runs {:?}, plan {:?}, events {:?}, turns {:?}), branch end layer {bl:?} (runs {:?}, events {:?})",
                        pv.x / MM,
                        -pv.y / MM,
                        book.drawn()[&tw].runs.iter().map(|r| (r.0, r.1.len())).collect::<Vec<_>>(),
                        book.plans().get(&tw).map(|p| (p.layers.clone(), p.vias.clone())),
                        lr.events.get(tw),
                        st.wires[tw].turns,
                        book.drawn()[&bw].runs.iter().map(|r| (r.0, r.1.len())).collect::<Vec<_>>(),
                        lr.events.get(bw)
                    );
                }
                // Never drop (M-B1): the branch is joined to its trunk where they part, by a
                // via at the branch end (the trunk passes there on another layer) or a track to
                // the trunk's nearest copper (and a via there when that is on another layer).
                if opts.allow_violations {
                    if let Some(bl) = bl {
                        let net = st.wires[bw].net;
                        let sz = via_sizes(&model.rules, net, opts)[0];
                        let mut add: Vec<Item> = Vec::new();
                        if tl.is_some() {
                            add.push(draw::via_item(net, pv, sz, Some(bw)));
                        } else {
                            let near = |only: Option<usize>| -> Option<(f64, usize, Vec2)> {
                                book.drawn()[&tw]
                                    .runs
                                    .iter()
                                    .filter(|(l, _)| only.is_none_or(|o| o == *l))
                                    .flat_map(|(l, pts)| pts.windows(2).map(move |x| (*l, x[0], x[1])))
                                    .map(|(l, a, c)| {
                                        let q = seg_foot(pv, a, c);
                                        ((q - pv).len(), l, q)
                                    })
                                    .min_by(|x, y| x.0.total_cmp(&y.0))
                            };
                            if let Some((_, l, q)) = near(Some(bl)).or_else(|| near(None)) {
                                add.push(draw::track_item(net, b.signal_layers[bl], st.wires[bw].w, pv, q, Some(bw)));
                                if l != bl {
                                    add.push(draw::via_item(net, q, sz, Some(bw)));
                                }
                            }
                        }
                        if !add.is_empty() {
                            let rep = dr.checker.check_against(&dr.idx, &add, &[]);
                            let mut vs = dr.viols_of(&add, &rep);
                            let base = dr.run_src(bw, "junction_join", "join", "", "", 0, false, false, &add);
                            dr.tag_viols(&mut vs, &base);
                            let mut wo = book.take(bw);
                            for it in &add {
                                let h = dr.commit(it);
                                match it {
                                    Item::Via(v) => {
                                        junction_join_vias += 1;
                                        book.join_via(bw, h);
                                        wo.vias.push((Vec2 { x: v.at.x as f64, y: -(v.at.y as f64) }, sz));
                                    }
                                    Item::Track(_) => wo.handles.push(h),
                                }
                            }
                            // Tracks before vias (the fuse step expects a wire's tracks first).
                            let n_tr = wo.items.iter().filter(|i| matches!(i, Item::Track(_))).count();
                            for it in add {
                                if matches!(it, Item::Track(_)) {
                                    wo.items.insert(n_tr, it);
                                } else {
                                    wo.items.push(it);
                                }
                            }
                            wo.length_nm = wo.items.iter().map(|i| match i {
                                Item::Track(t) => match t.prim {
                                    crate::geom::quant::TrackPrim::Seg { a, b } => ((b.x - a.x) as f64).hypot((b.y - a.y) as f64),
                                    _ => 0.0,
                                },
                                _ => 0.0,
                            }).sum();
                            wo.viol.extend(vs);
                            let ci = conn_of[wire_conn[bw]];
                            book.note_cause(ci, "the branch reaches its junction on another layer than its trunk (joined by force)");
                            book.put(bw, wo);
                            book.settle(ci, bw);
                            junction_joins += 1;
                            continue;
                        }
                    }
                }
                lost_layer += 1;
                "drawing: it does not meet the trace it branches from (another layer, or the trace was redrawn elsewhere)"
            };
            book.lose(dr, conn_of[wire_conn[bw]], bw, why);
            gone.insert(bw);
            more = true;
        }
        if !more {
            break;
        }
    }
    let mut junction_note = format!(
        "net trees ([search] net_tree = free): {} branch points on traces; {} branches lost with an undrawn trunk, {} on another layer than their trunk, {} joined to their trunk by force (never drop)",
        js.len(),
        lost_trunk,
        lost_layer,
        junction_joins
    );
    // The report names the ends the wires really have (a junction, or another pad of the
    // tree than the decomposition planned).
    let pad_term = |o: ObsId| -> Option<TermRef> {
        let p = *b.pad_of.get(o)?;
        dec.connections.iter().flat_map(|c| [&c.from, &c.to]).find(|t| matches!(t.kind, TermKind::Pad(q) if q == p)).cloned()
    };
    let (mut at_junction, mut other_pad) = (0usize, 0usize);
    // Per net: connections ending at a branch point, at another pad of the tree, as planned.
    let mut per_net: BTreeMap<i32, [usize; 3]> = BTreeMap::new();
    for (w, wi) in st.wires.iter().enumerate().filter(|(_, x)| x.alive) {
        let Some(&cw) = wire_conn.get(w) else { continue };
        let ci = conn_of[cw];
        let term = |o: ObsId, v: VertId| -> Option<TermRef> {
            if o == NO_OBS {
                let p = proj.pos[v];
                Some(TermRef { kind: TermKind::Junction, label: format!("branch point ({:.3}, {:.3})", p.x / MM, -p.y / MM), at: p, layers: b.signal_layers.clone() })
            } else {
                pad_term(o)
            }
        };
        let (Some(f), Some(t)) = (term(wi.pa, wi.a), term(wi.pb, wi.b)) else { continue };
        let c = &dec.connections[ci];
        let same = (f.label == c.from.label && t.label == c.to.label) || (f.label == c.to.label && t.label == c.from.label);
        let slot = if wi.pa == NO_OBS || wi.pb == NO_OBS { 0 } else if !same { 1 } else { 2 };
        per_net.entry(wi.net).or_default()[slot] += 1;
        if !same {
            if wi.pa == NO_OBS || wi.pb == NO_OBS {
                at_junction += 1;
            } else {
                other_pad += 1;
            }
            book.out_mut(ci).ghost_nm = (proj.pos[wi.b] - proj.pos[wi.a]).len();
            term_over.insert(ci, (f, t));
        }
    }
    junction_note.push_str(&format!("; {at_junction} connections end at a branch point, {other_pad} at another pad of their net's tree than planned"));
    warnings.push(junction_note);
    let name_of = |net: i32| model.net_name(net).map_or(String::new(), String::from);
    let rows: Vec<String> = per_net.iter().filter(|(_, c)| c[0] + c[1] > 0).map(|(&n, c)| format!("{} {}/{}/{}", name_of(n), c[0], c[1], c[2])).collect();
    if !rows.is_empty() {
        warnings.push(format!("net trees per net (branch point / another pad of the tree / separate trace to the planned pad): {}", rows.join(", ")));
    }
    junction_join_vias
}

/// first-draw-45 P4 step 2: the straightening pass over the drawn wires of `live`, in passes until
/// one changes nothing (at most `[drawing] straighten_passes`); its report line.
fn straighten(cx: &DrawCx, nets: &NetCx, book: &mut DrawBook, dr: &mut Drawer, live: &[WireId], warnings: &mut Vec<String>) {
    let RoundIn { opts, .. } = *cx.ri;
    let DrawCx { st, conn_of, wire_conn, .. } = *cx;
    let NetCx { net_wires, .. } = nets;
    let pieces_of = |net: i32, drawn: &BTreeMap<WireId, WireOut>, extra: Option<(WireId, &WireOut)>| nets.pieces_of(net, drawn, extra);
    let off_clock_stop = || cx.off_clock_stop();
    let t_str = Instant::now();
    let (mut n_str, mut str_nm, mut str_refused) = (0usize, 0.0, 0usize);
    let mut str_pieces: BTreeMap<i32, super::super::netconn::Conn> = BTreeMap::new();
    let order: Vec<WireId> = live.iter().copied().filter(|w| book.drawn().contains_key(w)).collect();
    // Passes over the order until one changes nothing (each step lowers the wire's price, so
    // it ends; at most `[drawing] straighten_passes`, a work bound): a wire straightened before
    // its neighbours gets another turn once they have moved.
    let cap = opts.straighten_passes.max(1);
    let mut pass_changed = true;
    let mut passes = 0usize;
    while pass_changed && passes < cap {
        pass_changed = false;
        passes += 1;
        for &w in &order {
            // draw-bound: the straightening is an optional pass too (the drawing bound; its
            // warning names it)
            if off_clock_stop() {
                break;
            }
            let mut wo = book.take(w);
            let (len0, net) = (wo.length_nm, st.wires[w].net);
            let mut joined = |pre: &WireOut, now: &WireOut| -> bool {
                let before = str_pieces.entry(net).or_insert_with(|| pieces_of(net, book.drawn(), Some((w, pre)))).clone();
                let after = pieces_of(net, book.drawn(), Some((w, now)));
                if super::super::netconn::worse(&before, &after) {
                    str_refused += 1;
                    return false;
                }
                str_pieces.insert(net, after);
                true
            };
            let keep: Vec<Vec2> = {
                let others: Vec<super::super::netconn::Piece> = net_wires.get(&net).map_or(&[][..], |v| v.as_slice()).iter().filter(|&&x| x != w).filter_map(|&x| book.drawn().get(&x).map(|o| o.piece(st.wires[x].w / 2.0))).collect();
                super::super::netconn::feet_on(&wo.piece(st.wires[w].w / 2.0), &others)
            };
            let k = dr.octi_straighten(&mut wo, &keep, &mut joined, &off_clock_stop);
            let dl = wo.length_nm - len0;
            book.put(w, wo);
            if k > 0 {
                pass_changed = true;
                n_str += k;
                str_nm += dl;
                book.settle(conn_of[wire_conn[w]], w);
            }
        }
    }
    if n_str > 0 || str_refused > 0 {
        warnings.push(straighten_line(n_str, str_nm / MM, str_refused, passes, cap, !pass_changed, t_str.elapsed().as_secs_f64()));
    }
}

/// Fuse (D6b): a branch that leaves its junction (or a pad) beside its trunk leaves the trunk's
/// copper where the two part, best legal gain first; the moves go to `post` (with the state they
/// replaced when the fuse pour check runs).
fn fuse(cx: &DrawCx, nets: &NetCx, book: &mut DrawBook, dr: &mut Drawer, post: &mut Post) {
    let RoundIn { model, opts, b, reg, pairs, round, .. } = *cx.ri;
    let DrawCx { st, conn_of, wire_conn, pad_verts, .. } = *cx;
    let proj = &b.proj;
    let NetCx { net_wires, net_terms, .. } = nets;
    let terms_of = |net: i32| nets.terms_of(net);
    let pieces_of = |net: i32, drawn: &BTreeMap<WireId, WireOut>, extra: Option<(WireId, &WireOut)>| nets.pieces_of(net, drawn, extra);
    let off_clock_stop = || cx.off_clock_stop();
    let octi_on = dr.octi.on;
    let (pour_check, fdbg, guard_off, no_anchor_skip, drop_anchor_skip) = (post.pour_check, post.fdbg, post.guard_off, post.no_anchor_skip, post.drop_anchor_skip);
    let Post { fused, anchors, moves, pieces, pieces0, split_refused, .. } = post;
    let jw = reg.price(&Event::JunctionAngle { at: Vec2::default(), deg: 60.0, ws_mm: 1.0 / super::super::factors::junction_psi(60.0) }, &WireCtx::default());
    let js = tree::junctions(st);
    let mut fused_at: BTreeSet<(WireId, usize)> = BTreeSet::new();
    // The candidates a take did not keep (refit refused, split guard): (wire, end, foot, i).
    let mut refused: BTreeSet<(WireId, usize, i64, i64, usize)> = BTreeSet::new();
    // A fuse may not take away the stretch an anchor lies on.
    for &(bw, end, tw, _, v) in &js {
        anchors.entry(tw).or_default().push(dr.end_at.get(&(bw, end)).copied().unwrap_or(proj.pos[v]));
    }
    let near_poly = |p: Vec2, pts: &[Vec2]| pts.windows(2).any(|x| (seg_foot(p, x[0], x[1]) - p).len() < 1_000.0);
    let ids: Vec<WireId> = book.drawn().keys().copied().collect();
    // the book changes under the fuse: its moved junctions as they are (set before the drawing)
    let jmoved = book.jmoved().clone();
    let pad_nm = opts.junction_pad_mm * MM;
    // octi-bundle r2: the links and prices of the octilinear first draw (A1c).
    let ocfg = dr.octi;
    // fuse-octi r4 (M1): the ends go best LEGAL gain first, lazily ([`draw::lazy_next`]): two wires
    // that meet at one pad can fuse only one of them (`fused_at`), and the wire order let the first
    // one's small legal gain (qmtech JS1_2 wire 383, 2.7 mm) take the pair before the other's large
    // one (wire 480, 43 mm: the octilinear link that replaced a free-angle leg); r3's key (the best
    // gain of any candidate, legal or not, on the copper before the pass) went stale after the
    // first fuses (wiccon 3.3v +3.5 mm). Each key is the end's best legal candidate on the copper
    // as it is when the key is made; the keys of the net of the last fuse are made again before
    // the next take (the other nets' stay: a take finds a candidate another net's fuse blocked).
    // The end's trunks: a branch end its planned trunk, a pad end every wire of the net at the same
    // pad whose own end there is not fused (no cycle).
    let trunks_of = |w: WireId, end: usize, fused_at: &BTreeSet<(WireId, usize)>| -> Vec<WireId> {
        let wi = &st.wires[w];
        let (pad, vert) = if end == 0 { (wi.pa, wi.a) } else { (wi.pb, wi.b) };
        if pad == NO_OBS {
            js.iter().filter(|j| j.0 == w && j.1 == end).map(|j| j.2).collect()
        } else {
            ids.iter()
                .copied()
                .filter(|&u| u != w && !jmoved.contains(&u) && st.wires[u].net == wi.net && ((st.wires[u].a == vert && !fused_at.contains(&(u, 0))) || (st.wires[u].b == vert && !fused_at.contains(&(u, 1)))))
                .collect()
        }
    };
    // The best legal fuse of an end on the copper as it is: (price gain, length gain mm, trunk,
    // run index, i, new run as drawn, foot, the cut part). The best over its trunks (the first
    // trunk on a tie).
    type FuseCand = (f64, f64, WireId, usize, usize, Vec<Vec2>, Vec2, Vec<Vec2>);
    let best_of = |w: WireId, end: usize, drawn: &BTreeMap<WireId, WireOut>, dr: &Drawer<'_>, anchors: &BTreeMap<WireId, Vec<Vec2>>, fused_at: &BTreeSet<(WireId, usize)>, refused: &BTreeSet<(WireId, usize, i64, i64, usize)>| -> Option<FuseCand> {
        let wi = &st.wires[w];
        let trunks = trunks_of(w, end, fused_at);
        let wo = drawn.get(&w)?;
        if wo.runs.is_empty() || trunks.is_empty() {
            return None;
        }
        let r = if end == 0 { 0 } else { wo.runs.len() - 1 };
        let (layer, mut run) = wo.runs[r].clone();
        if end == 1 {
            run.reverse();
        }
        let ws_mm = (wi.w + wi.s) / MM;
        let mut best: Option<FuseCand> = None;
        for u in trunks {
            let Some(uo) = drawn.get(&u) else { continue };
            let tp: Vec<Vec<Vec2>> = uo.runs.iter().filter(|(l, _)| *l == layer).map(|(_, p)| p.clone()).collect();
            let tr: Vec<&[Vec2]> = tp.iter().map(|p| p.as_slice()).collect();
            // fuse-guard r1: the other copper of the net as it is drawn, the pads of the net (the
            // wire's own end pad is on the trunk, `trunks_of`, so `keep` exempts it): what KiCad joins to the cut part (`netconn::cut_holds`).
            let nbrs: Vec<super::super::netconn::Piece> = net_wires
                .get(&wi.net)
                .map_or(&[][..], |v| v.as_slice())
                .iter()
                .filter(|&&x| x != w)
                .filter_map(|&x| drawn.get(&x).map(|o| o.piece(st.wires[x].w / 2.0)))
                .collect();
            let tterms = terms_of(wi.net);
            let trunk_piece = uo.piece(st.wires[u].w / 2.0);
            let mut skip = |gain: f64, i: usize, pts: &[Vec2]| -> bool {
                let q = pts[0];
                if !no_anchor_skip {
                    let cut_runs = [(layer, run[..=i].to_vec())];
                    let new_runs = [(layer, pts.to_vec())];
                    let cut = super::super::netconn::Piece { runs: &cut_runs, vias: Vec::new(), half_w: wi.w / 2.0 };
                    let new = super::super::netconn::Piece { runs: &new_runs, vias: Vec::new(), half_w: wi.w / 2.0 };
                    let keep = [super::super::netconn::Piece { runs: trunk_piece.runs, vias: trunk_piece.vias.clone(), half_w: trunk_piece.half_w }, new];
                    if super::super::netconn::cut_holds(&cut, &nbrs, &keep, &tterms) {
                        if fdbg {
                            eprintln!("FUSE skip wire {w} end {end} onto {u} i {i} gain {gain:.2}: copper joined to the cut part (KiCad overlap)");
                        }
                        return true;
                    }
                }
                if !no_anchor_skip && !drop_anchor_skip && anchors.get(&w).is_some_and(|a| a.iter().any(|&p| (p - run[i]).len() > 1_000.0 && near_poly(p, &run[..=i]))) {
                    if fdbg {
                        eprintln!("FUSE skip wire {w} end {end} onto {u} i {i} gain {gain:.2}: an anchor on the cut part");
                    }
                    return true;
                }
                // `junction_pad_mm`: no T that close to a pad of the net.
                if pad_nm > 0.0 && pad_verts.get(&wi.net).is_some_and(|ps| ps.iter().any(|&(v, _)| (proj.pos[v] - q).len() < pad_nm)) {
                    if fdbg {
                        eprintln!("FUSE skip wire {w} end {end} onto {u} i {i} gain {gain:.2}: junction_pad_mm at ({:.3}, {:.3})", q.x / MM, -q.y / MM);
                    }
                    return true;
                }
                refused.contains(&(w, end, q.x.round() as i64, q.y.round() as i64, i))
            };
            // pad-centre-price (`[factors] pad_off_centre`): the pad-end price of a run (from
            // the fusing end): its T point inside a pad of the net off its centre, and its far
            // end leg when KiCad's Cleanup deletes it inside the wire's own pad (the run then
            // ends at the leg's far joint, off the centre), graded, capped below one violation.
            let pitch = wi.w + wi.s;
            let cap = 0.8 * ocfg.viol_nm;
            let far = 1 - end;
            let n_runs = wo.runs.len();
            let pad_off = |pts: &[Vec2]| -> f64 {
                let mut nm = 0.0;
                if let Some(&q) = pts.first() {
                    if let Some(o) = net_terms.get(&wi.net).and_then(|v| v.iter().map(|&o| &proj.obstacles[o]).find(|ob| ob.layers.has(layer) && ob.poly.len() >= 3 && super::super::state::point_in_poly(q, &ob.poly))) {
                        nm += (ocfg.pad_off_nm * super::super::octi::pad_off_amount((q - o.center).len(), pitch)).min(cap);
                    }
                }
                if pts.len() >= 2 {
                    let (c, j) = (pts[pts.len() - 1], pts[pts.len() - 2]);
                    let at_end = if far == 0 { r == 0 } else { r + 1 == n_runs };
                    if let Some((poly, c0, ext)) = dr.own_pad_end(w, far, at_end, false, c) {
                        let ob = if far == 0 { wi.pa } else { wi.pb };
                        nm += super::super::octi::end_stub_price(poly, c0, ext, proj.obstacles[ob].center, wi.w, pitch, j, ocfg.stub_nm(pitch), ocfg.pad_off_nm, cap, model.rules.max_error as f64);
                    }
                }
                nm / MM
            };
            let end_mm: draw::EndPrice = (ocfg.pad_off_nm > 0.0).then_some(&pad_off);
            if let Some((gain, len_gain, i, pts)) = dr.fuse_best_legal(wo, r, &run, end == 1, &tr, ws_mm, jw, draw::fuse_style(octi_on, &ocfg, wi.w + wi.s), end_mm, &mut skip) {
                if fdbg {
                    eprintln!("FUSE trunk wire {w} end {end} onto {u}: best legal gain {gain:.2} i {i}");
                }
                if best.as_ref().is_none_or(|b| gain > b.0) {
                    let q = if end == 1 { pts[pts.len() - 1] } else { pts[0] };
                    best = Some((gain, len_gain, u, r, i, pts, q, run[..=i].to_vec()));
                }
            }
        }
        best
    };
    let mut pool: Vec<draw::FuseKey> = Vec::new();
    let mut cands: Vec<Option<FuseCand>> = Vec::new();
    for &w in &ids {
        if pairs.width.contains_key(&st.wires[w].net) || jmoved.contains(&w) {
            continue;
        }
        for end in 0..2 {
            let c = best_of(w, end, book.drawn(), dr, anchors, &fused_at, &refused);
            if fdbg {
                if let Some(c) = &c {
                    eprintln!("FUSE key wire {w} net {} end {end}: best legal gain {:.2} mm onto {} at ({:.3}, {:.3})", st.wires[w].net, c.0, c.2, c.6.x / MM, -c.6.y / MM);
                }
            }
            pool.push(draw::FuseKey { key: c.as_ref().map_or(f64::NEG_INFINITY, |c| c.0), stamp: 0, w, end, net: st.wires[w].net });
            cands.push(c);
        }
    }
    let mut version = 0usize;
    loop {
        if off_clock_stop() {
            break; // draw-bound: an optional pass, past the drawing bound the fuses so far stay
        }
        let k = match draw::lazy_next(&pool, version) {
            draw::LazyStep::Done => break,
            draw::LazyStep::Reeval(k) => {
                let (w, end) = (pool[k].w, pool[k].end);
                let c = best_of(w, end, book.drawn(), dr, anchors, &fused_at, &refused);
                pool[k].key = c.as_ref().map_or(f64::NEG_INFINITY, |c| c.0);
                pool[k].stamp = version;
                cands[k] = c;
                continue;
            }
            draw::LazyStep::Take(k) => k,
        };
        let (w, end, net) = (pool[k].w, pool[k].end, pool[k].net);
        let Some((gain, len_gain, u, r, i, pts, q, cut)) = cands[k].take() else {
            pool[k].stamp = usize::MAX;
            continue;
        };
        let saved: Option<Saved> = pour_check.then(|| book.save(conn_of[wire_conn[w]], w));
        let before = pieces.entry(net).or_insert_with(|| {
            let n = pieces_of(net, book.drawn(), None);
            pieces0.insert(net, n.clone());
            n
        }).clone();
        let pre = book.drawn()[&w].clone();
        let mut wo = book.take(w);
        let mut ok = dr.refit_run(&mut wo, r, pts);
        book.put(w, wo);
        if ok {
            // The split guard: the step is not taken when it splits a piece of the net that was
            // joined (partitions, not counts: r5 verifier M2) or leaves a new dangling end.
            let after = pieces_of(net, book.drawn(), None);
            if super::super::netconn::worse(&before, &after) && !guard_off {
                book.unrefit(dr, w, &pre);
                split_refused.0 += 1;
                ok = false;
                if fdbg {
                    eprintln!("FUSE refused wire {w} end {end} onto {u} i {i} gain {gain:.2}: it splits the net or leaves a new dangling end ({} pieces, {} before; split guard)", after.n(), before.n());
                }
            } else {
                pieces.insert(net, after);
            }
        }
        if !ok {
            if fdbg {
                eprintln!("FUSE skip wire {w} end {end} onto {u} i {i} gain {gain:.2}: refit not taken at ({:.3}, {:.3})", q.x / MM, -q.y / MM);
            }
            refused.insert((w, end, q.x.round() as i64, q.y.round() as i64, i));
            pool[k].stamp = usize::MAX;
            continue;
        }
        book.settle(conn_of[wire_conn[w]], w);
        if let Some(sv) = saved {
            // Where the copper changed: the stretch taken away and the new link.
            let mut path = cut.clone();
            path.push(q);
            moves.push((super::super::fusepour::Move { w, onto: u, path: vec![path] }, sv));
        }
        fused.push((gain, len_gain));
        fused_at.insert((w, end));
        anchors.entry(u).or_default().push(q);
        if fdbg {
            let wi = &st.wires[w];
            let pl = |p: &[Vec2]| p.windows(2).map(|x| (x[1] - x[0]).len()).sum::<f64>() / MM;
            eprintln!("FUSED round {round} wire {w} net {} end {end} onto {u} at ({:.3}, {:.3}) gain {gain:.2} mm, length gain {len_gain:.3} mm, i {i}, cut {:.3} mm, wire now {:.3} mm", wi.net, q.x / MM, -q.y / MM, pl(&cut), book.drawn()[&w].length_nm / MM);
        }
        pool.swap_remove(k);
        cands.swap_remove(k);
        version = draw::lazy_taken(&mut pool, version, net);
    }
}

/// M-45: what the steps after the drawing left not at 0/45/90 degrees becomes an elbow or Z where
/// the checker accepts it (the split guard as for the fuse); the bundles line.
fn polish(cx: &DrawCx, nets: &NetCx, book: &mut DrawBook, dr: &mut Drawer, post: &mut Post, warnings: &mut Vec<String>) {
    let RoundIn { ctl, .. } = *cx.ri;
    let DrawCx { st, conn_of, wire_conn, .. } = *cx;
    let NetCx { net_wires, .. } = nets;
    let pieces_of = |net: i32, drawn: &BTreeMap<WireId, WireOut>, extra: Option<(WireId, &WireOut)>| nets.pieces_of(net, drawn, extra);
    let off_clock_stop = || cx.off_clock_stop();
    let (pour_check, fdbg, guard_off) = (post.pour_check, post.fdbg, post.guard_off);
    let Post { anchors, moves, polish, polish_of, pieces, pieces0, split_refused, .. } = post;
    let ids: Vec<WireId> = book.drawn().keys().copied().collect();
    let (mut n_pol, mut pol_nm) = (0usize, 0.0);
    // Test hook "polish drops feet": the polish gets no fixed vertices (the r3 bug), so only the
    // split guard keeps the feet on their trunks.
    let drop_feet = ctl.test_point("polish drops feet");
    // Test hook "polish drops anchors": only the own bookkeeping feet go (planned T points, fused
    // feet); the other copper's feet found on the geometry (r6, `netconn::feet_on`) stay.
    let drop_anchors = ctl.test_point("polish drops anchors");
    for w in ids {
        if off_clock_stop() {
            break; // draw-bound: an optional pass, past the drawing bound the wires polished so far stay
        }
        let ci = conn_of[wire_conn[w]];
        let saved: Option<Saved> = pour_check.then(|| book.save(ci, w));
        let mut wo = book.take(w);
        let len0 = wo.length_nm;
        let net = st.wires[w].net;
        // The split guard (H1 part 2): each redrawn segment keeps the net's pieces.
        let mut joined = |pre: &WireOut, now: &WireOut| -> bool {
            let before = pieces.entry(net).or_insert_with(|| {
                let n = pieces_of(net, book.drawn(), Some((w, pre)));
                pieces0.entry(net).or_insert_with(|| n.clone());
                n
            }).clone();
            let after = pieces_of(net, book.drawn(), Some((w, now)));
            if super::super::netconn::worse(&before, &after) && !guard_off {
                split_refused.1 += 1;
                if fdbg {
                    let segs = super::super::fusepour::changed(&pre.runs, &now.runs);
                    let at: Vec<String> = segs.iter().map(|s| format!("({:.3}, {:.3})->({:.3}, {:.3})", s[0].x / MM, -s[0].y / MM, s[1].x / MM, -s[1].y / MM)).collect();
                    let was: Vec<String> = pre.runs.iter().map(|(l, p)| format!("L{l}: {}", p.iter().map(|q| format!("({:.3}, {:.3})", q.x / MM, -q.y / MM)).collect::<Vec<_>>().join(" "))).collect();
                    eprintln!("POLISH refused wire {w} net {net}: it splits the net or leaves a new dangling end ({} pieces, {} before; split guard); new segments {}; wire before {}; keep {:?}", after.n(), before.n(), at.join(" "), was.join(" | "), anchors.get(&w).map(|a| a.iter().map(|q| format!("({:.3}, {:.3})", q.x / MM, -q.y / MM)).collect::<Vec<_>>()));
                }
                return false;
            }
            pieces.insert(net, after);
            true
        };
        // Keep points: the wire's own junction feet (planned T points, fused feet) and, r6 (r5
        // verifier L2), every end or via of the net's other wires lying within KiCad's reach of
        // one of its segments, projected onto it.
        let keep: Vec<Vec2> = if drop_feet {
            Vec::new()
        } else {
            let others: Vec<super::super::netconn::Piece> = net_wires.get(&net).map_or(&[][..], |v| v.as_slice()).iter().filter(|&&x| x != w).filter_map(|&x| book.drawn().get(&x).map(|o| o.piece(st.wires[x].w / 2.0))).collect();
            let mut k: Vec<Vec2> = if drop_anchors { Vec::new() } else { anchors.get(&w).cloned().unwrap_or_default() };
            k.extend(super::super::netconn::feet_on(&wo.piece(st.wires[w].w / 2.0), &others));
            k
        };
        let k = dr.octi_polish(&mut wo, &keep, &mut joined);
        if k > 0 {
            if let Some(sv) = saved {
                let path = super::super::fusepour::changed(&sv.0.runs, &wo.runs);
                polish_of.insert(moves.len(), (k, wo.length_nm - len0));
                moves.push((super::super::fusepour::Move { w, onto: super::super::fusepour::NO_WIRE, path }, sv));
            }
            n_pol += k;
            pol_nm += wo.length_nm - len0;
        }
        book.put(w, wo);
        if k > 0 {
            book.settle(ci, w);
        }
    }
    *polish = Some((n_pol, pol_nm));
    // Bundles (M-45 item 4): bends a wire takes together with a parallel neighbour, and the
    // skew each such bend gives the outer wire (2 d tan(a/2): 0.83 x pitch per 45 degrees).
    let wires = &st.wires;
    let runs: Vec<(usize, i32, usize, &[Vec2])> = book.drawn().iter().flat_map(|(&w, wo)| wo.runs.iter().map(move |(l, p)| (w, wires[w].net, *l, p.as_slice()))).collect();
    let bb = super::super::octi::bundle_bends(&runs, &|w| st.wires[w].w + st.wires[w].s);
    if !bb.is_empty() {
        let med = |mut v: Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let d_med = med(bb.iter().map(|x| x.d_nm).collect()) / MM;
        let per45 = med(bb.iter().map(|x| x.skew_nm / (x.deg / 45.0)).collect()) / MM;
        let n45 = bb.iter().filter(|x| (x.deg - 45.0).abs() < 1.0).count();
        warnings.push(format!(
            "bundles (octilinear): {} bends taken together with a parallel neighbour ({n45} of 45 degrees), centre distance median {d_med:.3} mm; skew of the outer wire per bend {:.3} mm total, per 45 degrees median {per45:.3} mm (2 x distance x tan 22.5 = 0.83 x pitch)",
            bb.len(),
            bb.iter().map(|x| x.skew_nm).sum::<f64>() / MM
        ));
    }
}

/// stage-snapshots: the copper of the outcomes (routed connections) plus `vias` (placed, not drawn
/// yet), the places of the drawn violations and the counts. O(items).
fn outcome_snap(out: &[Outcome], vias: &[Item]) -> (Vec<Item>, Vec<[i64; 2]>, BTreeMap<String, f64>) {
    let routed: Vec<&Outcome> = out.iter().filter(|o| o.routed).collect();
    let mut items: Vec<Item> = routed.iter().flat_map(|o| o.items.iter().cloned()).collect();
    items.extend(vias.iter().cloned());
    let at: Vec<[i64; 2]> = routed.iter().flat_map(|o| o.viol.iter()).map(|v| [v.at.x.round() as i64, (-v.at.y).round() as i64]).collect();
    let mut c = BTreeMap::new();
    c.insert("connections_placed".to_string(), routed.len() as f64);
    c.insert("connections_open".to_string(), (out.len() - routed.len()) as f64);
    c.insert("vias".to_string(), items.iter().filter(|i| matches!(i, Item::Via(_))).count() as f64);
    c.insert("violations".to_string(), at.len() as f64);
    c.insert("necked_connections".to_string(), routed.iter().filter(|o| o.neck_nm > 0.0).count() as f64);
    (items, at, c)
}

/// stage-snapshots: the picture of drawing pass `stage` (with `[debug] stage_snapshots`): the drawn
/// copper, the plane stubs and the vias placed for wires not drawn yet. Off: one bool test.
fn stage_snap(ri: &RoundIn, book: &DrawBook, stage: &str) {
    ri.ctl.stage_snap(ri.opts.stage_snapshots, stage, || {
        let vias: Vec<Item> = book.placed().iter().filter(|(w, _)| !book.drawn().contains_key(w)).flat_map(|(&w, vs)| vs.iter().map(move |&(_, p, sz)| (w, p, sz))).map(|(w, p, sz)| super::super::draw::via_item(book.st_net(w), p, sz, Some(w))).collect();
        let (items, at, mut c) = outcome_snap(book.out(), &vias);
        c.insert("wires_drawn".to_string(), book.drawn().len() as f64);
        c.insert("necks".to_string(), book.drawn().values().map(|wo| wo.necks.len()).sum::<usize>() as f64);
        (items, at, c)
    });
}

/// copper-trace: what the trace keeps of the drawing ([`super::super::trace::Src`]): per drawn wire
/// its connection, runs (KiCad layer, points, how each came about), vias with how each was placed,
/// and its trigger (violations, necks); the history of the passes; the plane stubs' decisions.
#[allow(clippy::too_many_arguments)]
fn trace_src(ri: &RoundIn, st: &State, wire_conn: &[usize], conn_of: &[usize], drawn: &BTreeMap<WireId, WireOut>, dr: &Drawer, hist: super::super::trace::History) -> super::super::trace::Src {
    use super::super::trace::{run_src_name, Src, WireSrc};
    let sig = &ri.b.signal_layers;
    let wires = drawn
        .iter()
        .map(|(&w, wo)| {
            let runs = wo.runs.iter().enumerate().map(|(r, (l, pts))| (sig.get(*l).copied().unwrap_or(u32::MAX), pts.clone(), wo.run_src.get(r).map_or_else(|| "sequential".to_string(), |s| run_src_name(*s)))).collect();
            let vias = wo.vias.iter().enumerate().map(|(i, &(p, sz))| (p, sz.d, dr.via_why.get(&(w, i)).cloned().unwrap_or(serde_json::Value::Null))).collect();
            let conn = wire_conn.get(w).filter(|&&c| c != usize::MAX).map_or(usize::MAX, |&c| conn_of[c]);
            let k = |p: crate::geom::quant::IVec2| Vec2 { x: f64::from(p.x), y: -f64::from(p.y) };
            let segs = wo
                .items
                .iter()
                .filter_map(|it| match it {
                    Item::Track(t) => Some((t.layer, match t.prim {
                        crate::geom::quant::TrackPrim::Seg { a, b } => vec![k(a), k(b)],
                        crate::geom::quant::TrackPrim::Arc { start, mid, end } => vec![k(start), k(mid), k(end)],
                    })),
                    _ => None,
                })
                .collect();
            (w, WireSrc { conn, net: st.wires[w].net, w: st.wires[w].w, runs, necks: dr.neck_why.get(&w).cloned().unwrap_or_default(), segs, vias, trigger: super::super::trace::trigger(wo) })
        })
        .collect();
    let stubs = ri.stubs.res.iter().filter_map(|(c, r)| r.as_ref().ok().map(|o| (*c, o.dec.clone()))).collect();
    Src { row: serde_json::json!({"round": ri.round, "seed": ri.opts.seed, "run": ri.ctl.run}), wires, hist, stubs, pairs: BTreeSet::new(), ..Default::default() }
}

/// pour-pads: the plane stubs of the route by rung ([`crate::route::PlaneRungs`]). O(stubs).
fn plane_rungs(model: &crate::model::BoardModel, stubs: &PlaneStubs) -> crate::route::PlaneRungs {
    let mut r = crate::route::PlaneRungs { none: stubs.spoke_only.len(), fanout_track: stubs.fanout_track, ..Default::default() };
    for o in stubs.res.iter().filter_map(|(_, x)| x.as_ref().ok()) {
        match (o.via, o.shared, o.joined) {
            (Some(_), ..) => {
                r.own_via += 1;
                *r.via_sizes.entry(format!("{:.2}/{:.2}", o.size.d as f64 / 1e6, o.size.drill as f64 / 1e6)).or_default() += 1;
                let um = (o.stub_nm / 1e3).round() as u64;
                r.stub_um_sum += um;
                r.stub_um_max = r.stub_um_max.max(um);
            }
            (None, Some(_), _) => r.shared += 1,
            (None, None, Some(_)) => r.pad_join += 1,
            (None, None, None) => r.track += 1,
        }
        r.exit_intrusions += usize::from(o.exit > 0.0);
        r.course_intrusions += usize::from(o.course > 0.0);
        r.stub_off_grid += super::planes::off_grid_stubs(&o.items);
        r.stub_off_centre += usize::from(super::planes::stub_off_centre(model, &o.items));
    }
    r
}
