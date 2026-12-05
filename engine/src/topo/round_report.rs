//! The round's report lines (code-health CH-7, RB extraction step 3): blocks of `route_round_in` that
//! only format what the drawing decided, moved out unchanged as free fns over one facts struct each; a
//! child of `core`, so it sees core's private items.

use super::*;
use crate::route::ErbsRunReport;

/// What the drawing's report lines read, as `route_round_in` has them after the drawing's passes.
pub(super) struct DrawFacts<'a, 'd> {
    pub(super) dr: &'a Drawer<'d>,
    /// The drawing's rejected runs (taken out of the drawer).
    pub(super) diag: &'a [draw::Diag],
    pub(super) lr: &'a layers::LayerReport,
    pub(super) opts: &'a Options,
    pub(super) plans: &'a BTreeMap<WireId, Plan>,
    pub(super) drawn: &'a BTreeMap<WireId, WireOut>,
    pub(super) live: &'a [WireId],
    pub(super) plane_res: &'a [(usize, Result<planes::Out, String>)],
    pub(super) erbs_line: &'a Option<String>,
    pub(super) erbs_runs: &'a Option<ErbsRunReport>,
    pub(super) erbs_err: &'a Option<String>,
    pub(super) erbs_failed: &'a [(usize, String)],
    /// The plan handed to the drawing: over-full edge-layers, vias without a site, wires dropped as unlayerable.
    pub(super) plan_over: usize,
    pub(super) plan_nosite: usize,
    pub(super) n_dropped: usize,
    /// The drawing packer's over-full edge-layers, and plan vs drawing packer (fits->over, over->fits).
    pub(super) over_n: usize,
    pub(super) plan_vs_draw: (usize, usize),
    pub(super) drawn_ok: usize,
    pub(super) plan_vias: usize,
    /// The final wire vias by placement rung ([`final_via_placements`]).
    pub(super) via_counts: &'a crate::route::ViaPlacements,
    pub(super) junction_join_vias: usize,
}

/// The drawing's report lines in their order: layers, pad ends, ERBS, octilinear pieces as drawn,
/// via relocation, vias plan vs drawn.
pub(super) fn draw_report_lines(f: &DrawFacts) -> Vec<String> {
    let DrawFacts { dr, diag, lr, opts, plans, drawn, live, plane_res, erbs_line, erbs_runs, erbs_err, erbs_failed, plan_over, plan_nosite, n_dropped, over_n, plan_vs_draw, drawn_ok, plan_vias, junction_join_vias, via_counts } = *f;
    let mut lines = Vec::new();
    {
        let cnt = |c: &str| diag.iter().filter(|d| d.class == c).count();
        lines.push(format!(
            "layers: P3 capacity refinement over-full (edge-layers + vias without a site, on the state before the unlayerable drops) {} before, {} after ({} moves); plan handed to the drawing: {} over-full edge-layers, {} vias without a site ({} wires dropped as unlayerable); drawing packer over-full edge-layers {}; plan vs drawing packer: {} edge-layers planned to fit but over-full when drawn, {} planned over-full but fitting when drawn; drawing yield: {} wires entered drawing, {} drawn ({} lost at the via stage); rejected runs {}: packing {}, repair {}, chord {}, of which infeasible against the static board alone {}; runs accepted by the exact path {}, by the S2a funnel+repair fallback {}, exact path without result {} ({:.1} s in the exact search)",
            lr.overfull_before,
            lr.overfull_after,
            lr.refine_moves,
            plan_over,
            plan_nosite,
            n_dropped,
            over_n,
            plan_vs_draw.0,
            plan_vs_draw.1,
            plans.len(),
            drawn_ok,
            plans.len() - live.len(),
            diag.len(),
            cnt("packing"),
            cnt("repair"),
            cnt("chord"),
            diag.iter().filter(|d| d.static_infeasible).count(),
            dr.stats.exact_ok,
            dr.stats.fallback_ok,
            dr.stats.exact_none,
            dr.stats.exact_s
        ));
    }
    // edge-clear: pad ends moved off their centre (a track end there broke a static clearance).
    lines.push(format!(
        "pad ends: {} track ends moved inside their pad off the centre (the end's copper at the centre broke a static clearance: board edge, foreign pad, hole, keepout), largest move {:.3} mm; {} pad ends with no legal point in the pad at the wire's width (left at the centre)",
        dr.stats.pad_end_moved,
        dr.stats.pad_end_max / 1e6,
        dr.stats.pad_end_none
    ));
    if let Some(l) = erbs_line {
        let drawn_part = erbs_runs.as_ref().map_or_else(|| "drawn: 0 runs from their ERBS".to_string(), super::super::joint::drawn_text);
        lines.push(format!("{l}; {drawn_part}; {} ERBS priced past their band against a sequential run ({} replaced by it, {} kept because the sequential run crossed an undrawn wire's path with another parity: another class)", dr.stats.erbs_long, dr.stats.erbs_long_replaced, dr.stats.erbs_class_kept));
    }
    // M3 length factor (`draw::erbs_length_price`): every ERBS priced past its band, the longest
    // over its band first (plugin finding ERBS_LONG).
    if opts.realise == Realise::Erbs && !dr.erbs_long.is_empty() {
        let mut ls = dr.erbs_long.clone();
        ls.sort_by(|a, b| (b.2 / b.3.max(1.0)).total_cmp(&(a.2 / a.3.max(1.0))));
        let ex: Vec<String> = ls
            .iter()
            .take(5)
            .map(|&(w, l, le, lb, sq, rep)| {
                let what = if rep {
                    format!("drawn sequential ({:.3} mm)", sq / 1e6)
                } else if sq.is_nan() {
                    "ERBS kept (no legal sequential run)".to_string()
                } else {
                    format!("ERBS kept (sequential {:.3} mm)", sq / 1e6)
                };
                format!("wire {w} layer {l}: ERBS {:.3} mm over band {:.3} mm (x{:.2}), {what}", le / 1e6, lb / 1e6, le / lb.max(1.0))
            })
            .collect();
        lines.push(format!(
            "erbs_long: {} ERBS longer than their band past [drawing] erbs_margin, priced by erbs_length_weight against a sequential run: {} replaced by a cheaper sequential run, {} kept; {}",
            ls.len(),
            ls.iter().filter(|x| x.5).count(),
            ls.iter().filter(|x| !x.5).count(),
            ex.join("; ")
        ));
    }
    // M3: a loud line whenever realise = "erbs" did not draw every run from its ERBS
    // (plugin finding ERBS_FALLBACK; the time limit's share is erbs_timeout's, ERBS_TIMEOUT).
    if let Some(e) = &erbs_err {
        lines.push(format!("erbs_fallback: no ERBS for the whole run, every trace drawn the sequential way: {e}"));
    } else if let Some(er) = erbs_runs.as_ref().filter(|r| r.cut_back + r.forced_erbs > 0 || !erbs_failed.is_empty()) {
        let ex: Vec<String> = erbs_failed.iter().take(3).map(|(w, m)| format!("wire {w}: {m}")).collect();
        lines.push(format!(
            "erbs_fallback: {} run(s) drawn by the sequential attempts after the check rejected their ERBS (static {}, predicted {}, gap {}, no band {}, junction {}, redrawn {}), {} on their ERBS by never drop, {} stretch(es) without a sleeve to the end{}{}",
            er.cut_back,
            er.cut_static,
            er.cut_predicted,
            er.cut_gap,
            er.cut_no_band,
            er.cut_junction,
            er.cut_redrawn,
            er.forced_erbs,
            erbs_failed.len(),
            if ex.is_empty() { "" } else { ": " },
            ex.join("; ")
        ));
    }
    if dr.stats.octi_asis > 0 {
        // first-draw-45 P1: counted, not hidden (the free-angle count does not see them: they are
        // octilinear).
        lines.push(format!(
            "octilinear drawing: {} octilinear pieces of taut runs kept as drawn where no 45 degree connector passed the leg test ({} of them below the clearance in the DP's check, priced as a violation; the full checker still checks every run)",
            dr.stats.octi_asis, dr.stats.octi_asis_below
        ));
    }
    if opts.via_relocate && opts.search_length == SearchLength::Taut {
        lines.push(format!(
            "via relocation in the drawing ([vias] relocate): {} vias at their planned site, {} planned sites not free (drawn at the usual search's site)",
            dr.stats.planned_sites, dr.stats.planned_sites_missed
        ));
    }
    // 5.4 task 2 ("decide early, draw once": a via the plan did not price is a bug to explain):
    // the plan's vias against the drawn ones, and every drawn via the plan's wire vias do not
    // hold, by class. The plane stub vias are decided before the topology and enter it as
    // obstacles (priced, `planes.rs`); the pour stitching vias come after routing (reported by
    // the stitching).
    {
        let drawn_vias: usize = drawn.values().map(|wo| wo.vias.len()).sum();
        let plane_vias = plane_res.iter().filter(|(_, r)| r.as_ref().is_ok_and(|o| o.via.is_some())).count();
        let lost: usize = plans.iter().filter(|(w, _)| !drawn.contains_key(w)).map(|(_, p)| p.vias.len()).sum();
        lines.push(format!(
            "vias, plan vs drawn: plan {plan_vias} wire vias, drawn {drawn_vias} wire vias (+ {plane_vias} plane stub vias decided before the topology); placements of the final vias: {} at the planned site, {} by the drawing's site search ({} of the searched or forced where the planned site was not free), {} by force (never drop); {} out of the plan's class (no site in it); {} placed without a record (a junction join's via); {} added joining a branch to its trunk by force; {} planned vias on wires not drawn; {} corners removed by the taut pull of the drawn runs (P6 c, [drawing] pull_taut)",
            via_counts.planned,
            via_counts.searched,
            via_counts.planned_not_free,
            via_counts.forced,
            via_counts.out_of_class,
            via_counts.unrecorded,
            junction_join_vias,
            lost,
            dr.stats.pulled
        ));
    }
    lines
}

/// blind-counters (root-causes C7, ranks 52 / 53): the final wire vias of the drawn wires by the rung that
/// placed them, from the placement record of each via (`Drawer::via_why`, rewritten when a wire is drawn again),
/// not from `DrawStats`, which counts every attempt (qm: 110 counted for 99 vias). Report only. O(vias).
pub(super) fn final_via_placements(dr: &Drawer, drawn: &BTreeMap<WireId, draw::WireOut>) -> crate::route::ViaPlacements {
    tally_via_why(&dr.via_why, drawn.iter().map(|(&w, wo)| (w, wo.vias.len())))
}

/// [`final_via_placements`] on the parts: the placement records and the final via count per wire.
fn tally_via_why(why: &BTreeMap<(WireId, usize), serde_json::Value>, wires: impl Iterator<Item = (WireId, usize)>) -> crate::route::ViaPlacements {
    let mut c = crate::route::ViaPlacements::default();
    for (w, n) in wires {
        for i in 0..n {
            c.total += 1;
            let Some(v) = why.get(&(w, i)) else {
                c.unrecorded += 1;
                continue;
            };
            let rung = v["rung"].as_str().unwrap_or("");
            match rung {
                "planned" | "lead" => c.planned += 1,
                "forced" => c.forced += 1,
                "searched" | "out_of_class" => c.searched += 1,
                _ => c.unrecorded += 1,
            }
            c.out_of_class += (rung == "out_of_class" || v["out_of_class"] == true) as usize;
            c.planned_not_free += (matches!(rung, "searched" | "out_of_class" | "forced") && !v["planned_refused"].is_null()) as usize;
        }
    }
    c
}

/// What the never-drop report reads, as `route_round_in` has it after assembling the result.
pub(super) struct ViolFacts<'a> {
    pub(super) model: &'a BoardModel,
    pub(super) dec: &'a crate::decompose::Decomposition,
    pub(super) reg: &'a Registry,
    pub(super) out: &'a [Outcome],
    pub(super) viol_list: &'a [crate::route::ViolationReport],
    pub(super) reports: &'a [ConnReport],
    pub(super) forced_stats: &'a draw::DrawStats,
    /// Every wire never drop drew by force (connection, violations).
    pub(super) forced_list: &'a [(usize, usize)],
    pub(super) octi_on: bool,
    pub(super) n_forced: usize,
    pub(super) n_via_forced: usize,
    pub(super) unlayerable_errors: usize,
}

/// Never drop (M-B1, `[optimize] allow_violations`): the summary and one line per rule the written
/// copper breaks (place, type, cause), at the `violation` factor's report level, in their order.
pub(super) fn never_drop_lines(f: &ViolFacts) -> Vec<String> {
    let ViolFacts { model, dec, reg, out, viol_list, reports, forced_stats, forced_list, octi_on, n_forced, n_via_forced, unlayerable_errors } = *f;
    let name_of = |net: i32| model.net_name(net).map_or(String::new(), String::from);
    let mut lines = Vec::new();
    let mut by: BTreeMap<&str, usize> = BTreeMap::new();
    for v in viol_list {
        *by.entry(v.kind.as_str()).or_default() += 1;
    }
    let conns: BTreeSet<usize> = viol_list.iter().map(|v| v.conn).collect();
    let mut by_class: BTreeMap<&str, (usize, BTreeSet<usize>)> = BTreeMap::new();
    for v in viol_list {
        let e = by_class.entry(v.class.as_str()).or_default();
        e.0 += 1;
        e.1.insert(v.conn);
    }
    if !by_class.is_empty() {
        lines.push(format!(
            "violation classes (M-B2): {} (pad_exit = a neighbour pin of its own terminal: pad exit / necking, M-C)",
            by_class.iter().map(|(k, (n, c))| format!("{k} {n} on {} connections", c.len())).collect::<Vec<_>>().join(", ")
        ));
    }
    lines.push(format!(
        "never drop ([optimize] allow_violations): {} connections written with {} rule violations ({}); {} wires drawn by force ({} runs: {} on the exact path with the clearance relaxed ({} of them only at the bottleneck's objects), {} on a funnel, {} on a normal attempt), {} wires with a via placed by force, {} crossings that cannot be layered kept",
        conns.len(),
        viol_list.len(),
        if by.is_empty() { "none".to_string() } else { by.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", ") },
        n_forced,
        forced_stats.forced_relaxed + forced_stats.forced_funnel + forced_stats.forced_attempt,
        forced_stats.forced_relaxed,
        forced_stats.forced_relax_local,
        forced_stats.forced_funnel,
        forced_stats.forced_attempt,
        n_via_forced,
        unlayerable_errors
    ));
    if let Some(line) = forced_free_line(octi_on, forced_stats) {
        lines.push(line);
    }
    // FF-2: every wire never drop drew by force, by name, with its violations (one drawing each)
    if !forced_list.is_empty() {
        let name = |ci: usize| {
            // the report's labels (the ones result.json connections and violations carry), not the plan's ends
            let (c, r) = (&dec.connections[ci], &reports[ci]);
            format!("{} ({} -> {})", name_of(c.net), r.from.label, r.to.label)
        };
        lines.push(format!("never drop, forced wires: {}", forced_list.iter().map(|&(ci, n)| format!("{} {n} violations", name(ci))).collect::<Vec<_>>().join("; ")));
    }
    // Q14b: a trace whose copper overlaps copper of another net (a pad, an existing via, a
    // copper shape, a routed track or via) or runs inside a no-tracks rule area is a short
    // the optimiser could not take out; like a crossing on one layer (above), the user sees it
    // loudly, once per trace and object, with the layer and place (costly, not failed: the
    // trace stays drawn).
    let mut seen: BTreeSet<(usize, &str)> = BTreeSet::new();
    for v in viol_list.iter().filter(|v| v.kind == "short") {
        if seen.insert((v.conn, v.against.as_str())) {
            lines.push(format!(
                "CRITICAL: trace {} ({} -> {}) runs through {} on {} at ({:.3}, {:.3}) mm: the optimiser could not take it out; it is drawn and the overlap is a violation (a short) to fix by hand",
                v.name,
                v.from,
                v.to,
                v.against,
                v.layer,
                v.at[0] as f64 / MM,
                v.at[1] as f64 / MM
            ));
        }
    }
    for (ci, ev) in viol_events(model, dec, out).into_iter().filter(|(_, e)| matches!(e, Event::Violation { .. })) {
        let c = &dec.connections[ci];
        for f in reg.findings(std::slice::from_ref(&ev), &WireCtx { net: c.net, tier: c.tier }) {
            if f.level >= Report::Warning {
                lines.push(format!("{} ({} -> {}): {}", name_of(c.net), c.from.label, c.to.label, f.text));
            }
        }
    }
    lines
}

/// C0 plan metrics: the plan handed to the drawing as one JSON object (the round's "plan metrics"
/// line): its size, vias, crossings and lengths, the loop's report (`loop_json`, taken) and the
/// process-wide move-cost meters.
pub(super) fn plan_metrics(st: &State, cm_plan: &CapModel, lr: &layers::LayerReport, round: usize, unlayerable_errors: usize, dropped: &BTreeSet<WireId>, loop_json: &mut Option<serde_json::Value>) -> serde_json::Value {
    let alive: Vec<WireId> = (0..st.wires.len()).filter(|&w| st.wires[w].alive).collect();
    let crossings: usize = alive.iter().map(|&w| st.crossings(w).iter().filter(|c| st.wires[c.other].net != st.wires[w].net).count()).sum::<usize>() / 2;
    // Polyline through the evenly spaced pass points (comparable across `[search] length`);
    // `taut_length_mm`: the clearance-keeping shortest paths through the sleeves (4.3).
    let topo_len: f64 = alive.iter().map(|&w| st.polyline(w).windows(2).map(|x| (x[1] - x[0]).len()).sum::<f64>()).sum();
    let taut_len: f64 = alive.iter().map(|&w| st.taut_points(w).windows(2).map(|x| (x[1] - x[0]).len()).sum::<f64>()).sum();
    let vias: usize = alive.iter().map(|&w| cm_plan.via_k[w].len()).sum();
    let m = serde_json::json!({
        "round": round,
        "wires": alive.len(),
        "crossings": crossings,
        "vias": vias,
        "vias_without_site": cm_plan.nosite(),
        "overfull_edge_layers": cm_plan.overfull_list().len(),
        "unlayerable_crossings": unlayerable_errors,
        "dropped_unlayerable": dropped.len(),
        "topo_length_mm": (topo_len / MM * 1e3).round() / 1e3,
        "taut_length_mm": (taut_len / MM * 1e3).round() / 1e3,
    });
    let mut m = m;
    if let Some(lj) = loop_json.take() {
        m["loop"] = lj;
    }
    // Cost per move (shopping list 3.1 measurement; process-wide sums so far).
    let (mv_n, mv_us, vp_n, vp_us) = super::super::refine::meter::read();
    m["move_cost"] = serde_json::json!({"moves": mv_n, "us_per_move": (mv_us * 10.0).round() / 10.0, "via_positions": vp_n, "us_per_via_position": (vp_us * 10.0).round() / 10.0});
    let (vc_n, vc_ms, bd_n, bd_ms) = super::super::refine::meter::read_cm1();
    m["move_cost"]["via_cut"] = serde_json::json!({"calls": vc_n, "ms_in": vc_ms.round(), "builds": bd_n, "ms_builds": bd_ms.round()});
    let (pg_n, pl_n, p_ms) = super::super::pourplan::meter::read();
    m["move_cost"]["pour_cut"] = serde_json::json!({"global": pg_n, "local": pl_n, "ms_in": p_ms.round()});
    // par-refine: the lane executor's epochs, lane-epochs, candidates evaluated past a kept one
    // (wasted) and again for an end-site fill (redone); the build memo's hits and misses.
    {
        use std::sync::atomic::Ordering::Relaxed;
        use super::super::refine_par::stats as ls;
        m["move_cost"]["lanes"] = serde_json::json!({"epochs": ls::EPOCHS.load(Relaxed), "lane_epochs": ls::LANE_EPOCHS.load(Relaxed), "wasted": ls::WASTED.load(Relaxed), "redone": ls::REDONE.load(Relaxed)});
        m["move_cost"]["build_memo"] = serde_json::json!({"hits": super::super::refine::meter::MEMO_HIT.load(Relaxed), "misses": super::super::refine::meter::MEMO_MISS.load(Relaxed)});
        // the plan's refinement: candidates, stream and memo fingerprint (equal for every lane count)
        let (ev, sh, mh) = lr.refine_stream;
        m["move_cost"]["refine_stream"] = serde_json::json!({"evals": ev, "stream": format!("{sh:016x}"), "memo": format!("{mh:016x}")});
    }
    let (fl, st_ms, np, p_ms, nc, i_ms) = super::super::refine::meter::read_split();
    m["cut_split"] = serde_json::json!({"flushes": fl, "ms_stretches": st_ms.round(), "parts": np, "ms_parts": p_ms.round(), "cuts_priced": nc, "ms_install": i_ms.round()});
    m
}

/// M1 compass, after the plan metrics `m` (its read-only cut test must not enter their meters): the
/// plan handed to the drawing as its predicted items per violation class, and with `[output]
/// plan_report` the plan of this row as JSON (code-health CH-9: moved out of `route_round_in`).
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_compass_report(ri: &RoundIn, cx: &PlanCtx, st: &State, lr: &layers::LayerReport, wire_conn: &[usize], cm_plan: &CapModel, m: &serde_json::Value, drew_row: Option<&Assigned>, fc_plan_n: usize) -> (super::super::compass::Compass, Option<String>) {
    let RoundIn { model, opts, round, b, .. } = *ri;
    let PlanCtx { ref placer, ref layerer, .. } = *cx;
    let (conn_of, forced, packer, bottom) = (&placer.conn_of, &placer.forced, &*layerer.packer, layerer.bottom);
    let mut plan_dump: Option<String> = None;
        let lname = |l: usize| b.signal_layers.get(l).and_then(|&id| model.layers.iter().find(|x| x.id == id)).map_or(format!("layer {l}"), |x| x.name.clone());
        let wc = |w: WireId| conn_of_wire(wire_conn, conn_of, w);
        let fset = forced.borrow().clone();
        // `[capacity] compass_cut_check` (model = "edges"): the read-only cut test runs after the
        // drawing (end of this round), outside the time limit.
        // `pad_exits`: with 5.10's stubs on, the planned stubs and the needed exits no legal stub
        // realises (compass::exit_stub_items); off: no pad-exit plan object (not predicted).
        let mut px = opts.pad_exit_stubs.then(|| super::super::compass::exit_stub_items(b, st, &wc, &lname));
        // tw4-r2 (1) `[capacity] pad_exits`: the plan's own exits with an over-full term.
        if packer.pad_exits {
            px.get_or_insert_with(Vec::new).extend(super::super::compass::plan_exit_items(&cm_plan.exit_items(), &wc, &lname));
        }
        let view = super::super::compass::PlanView { st, lr, cm_edge: cm_plan, cm_cut: None, bottom, conn: &wc, layer: &lname, forced: &fset, pad_exits: px.as_deref() };
        let mut cp = super::super::refine::meter::suspended(|| super::super::compass::plan_compass(&view, round));
        cp.loop_predicted = m.get("loop").and_then(|l| l.get("predicted")).and_then(|p| p.get("violations")).and_then(|v| v.as_u64()).map(|v| v as usize);
        // thick-layer F4 (`[output] plan_report`): the plan of this row as the drawing gets
        // it, carried with the round's result (the result handed back is a drawn row's, so it
        // carries that row's plan). Measurement only; its time (well under a second on qmtech)
        // is router time: moving the limit by it (`RunControl::measured`) would make the
        // result's `limit.limit_s` differ between two equal runs.
        if opts.plan_report {
            let names: Vec<String> = (0..b.n_signal).map(lname).collect();
            let net_name = |code: i32| model.net_name(code).map_or(String::new(), String::from);
            let row = super::super::plandump::Row {
                label: drew_row.as_ref().map(|a| a.label.as_str()),
                roles: drew_row.as_ref().map_or_else(Vec::new, |a| a.roles.iter().map(|r| r.name()).collect()),
                round,
                seed: opts.seed,
            };
            plan_dump = Some(super::super::refine::meter::suspended(|| super::super::plandump::plan_json(st, lr, bottom, cm_plan, Some(&cp), &wc, &net_name, &names, fc_plan_n, &row)).to_string());
        }
    (cp, plan_dump)
}

#[cfg(test)]
mod tally_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn final_vias_are_tallied_by_rung() {
        let why: BTreeMap<(WireId, usize), serde_json::Value> = [
            ((0, 0), json!({"rung": "planned"})),
            ((0, 1), json!({"rung": "lead"})),
            ((1, 0), json!({"rung": "searched", "planned_refused": "x"})),
            ((1, 1), json!({"rung": "searched"})),
            ((2, 0), json!({"rung": "out_of_class"})),
            ((2, 1), json!({"rung": "forced", "out_of_class": true, "planned_refused": "y"})),
            ((2, 2), json!({"rung": "forced", "out_of_class": false})),
            ((9, 5), json!({"rung": "planned"})), // stale: past wire 9's final count
        ]
        .into_iter()
        .collect();
        // wire 3 has one via with no record (a junction join's)
        let c = tally_via_why(&why, [(0, 2), (1, 2), (2, 3), (3, 1), (9, 1)].into_iter());
        let want = crate::route::ViaPlacements { total: 9, planned: 2, searched: 3, forced: 2, out_of_class: 2, planned_not_free: 2, unrecorded: 2 };
        // wire 9 via 0 has no record either
        assert_eq!(c, want);
    }
}
