//! The TopoR loop's report: its warning lines and its `loop` JSON object (the same counters twice,
//! code-health RB-11). Moved out of `route_round_in` unchanged (code-health CH-7); a child of `core`,
//! so it sees core's private items.

use super::*;
use super::super::optimise::{Gen, LoopReport};

/// What the report of one TopoR loop reads: the loop's report and archive, its pick, the options and
/// the loop's scalars as `route_round_in` has them at the loop's end.
pub(super) struct LoopFacts<'a> {
    pub(super) rep: &'a LoopReport,
    pub(super) arch: &'a Archive<Gen<LoopVar>>,
    pub(super) pick: usize,
    /// The pick's predicted criteria.
    pub(super) pc: Criteria,
    /// The variant table as text ([`table_text`]).
    pub(super) table: &'a str,
    pub(super) opts: &'a Options,
    pub(super) ctl: &'a RunControl,
    /// The run (0-based, the gate's `k`).
    pub(super) run: usize,
    pub(super) loop_s: f64,
    pub(super) restarts_new_row: usize,
    pub(super) viol_mm: f64,
    pub(super) judge_local: bool,
    pub(super) local_check: bool,
    pub(super) lctr: &'a LoopCtr,
    pub(super) time_hit: bool,
    pub(super) share: f64,
}

/// The loop's warning lines in their order, and the judge line again (the loop counters a run
/// whose pick another run draws passes on).
pub(super) fn loop_report_lines(f: &LoopFacts) -> (Vec<String>, String) {
    let LoopFacts { rep, arch, pick, pc, table, opts, ctl, run, loop_s, restarts_new_row, viol_mm, judge_local, local_check, lctr, time_hit, share } = *f;
    let mut lines = Vec::new();
    let judge_line;
    if rep.checks > 0 {
        lines.push(format!(
            "TopoR loop restarts ([optimize] restart = \"{}\", every {} re-lays and at least {} cycles; stall after {} cycles without a gain; TW3, Polubasov 2010 «Многовариантная оптимизация»): {} checks, {} restarts ({} by a stall, {} from another run's row, {} led to a new table row), {} times the descent still gained and went on, {} times no other row to go to; {} re-lays",
            opts.restart,
            opts.restart_relays,
            opts.restart_min_cycles,
            opts.loop_restart,
            rep.checks,
            rep.restarts.len(),
            rep.stall_restarts,
            rep.restart_from.iter().filter(|r| r.1 != run).count(),
            restarts_new_row,
            rep.kept_gaining,
            rep.no_row,
            rep.relays
        ));
    }
    lines.push(format!(
        "TopoR loop (Polubasov 2010): {} cycles in {loop_s:.1} s, ended by {}{}; {} restarts from the archive{}; {} variants offered, {} archived, first loop variant after {}; picked {} (gen {}): predicted {} violations, {} vias, {:.1} mm, {} shrinkages; reroutes kept {}/{}, via-rose laid again {}/{}, floating-up moves {}, crossing passes kept {}, whole-board moves undone {}, layer re-optimisation {} runs, {} taken ({:.0} % of the loop's time); every move priced with the archive's predicted violations at the violation weight ({:.0} mm each), crossings layer-aware ({:.2} of the crossing factor kept); per cycle: {}",
        rep.cycles,
        rep.stop,
        rep.stable_at.map(|s| format!(" (stable after cycle {s})")).unwrap_or_default(),
        rep.restarts.len(),
        if rep.restarts.is_empty() { String::new() } else { format!(" ({})", rep.restarts.iter().map(|(c, l)| format!("cycle {c} from {l}")).collect::<Vec<_>>().join(", ")) },
        rep.offered,
        rep.archived,
        rep.first_variant_s.map_or("-".to_string(), |s| format!("{s:.2} s")),
        arch.items[pick].label,
        arch.items[pick].payload.gen,
        pc.violations,
        pc.vias,
        pc.length_mm,
        pc.shrinkages,
        rep.stats.kept,
        rep.stats.tried,
        rep.stats.relaid_kept,
        rep.stats.relaid,
        rep.stats.float_kept,
        rep.stats.cross_kept,
        rep.stats.undone,
        rep.stats.layer_runs,
        rep.stats.layer_kept,
        100.0 * rep.stats.layer_s / loop_s.max(1e-9),
        viol_mm,
        opts.loop_crossing,
        rep.lines_text()
    ));
    lines.push(format!("TopoR loop {table}"));
    {
        // loop-local: the deterministic work counters (docs/dev/design/loop-local.md).
        let st_ = &rep.stats;
        let per = |x: usize| x as f64 / rep.cycles.max(1) as f64;
        let mean = |x: usize| x as f64 / st_.layer_local.max(1) as f64;
        let judge = format!(
            "TopoR loop judge ([optimize] loop_judge = \"{}\"): per cycle {:.1} whole-board layerings, {:.1} whole-board measures, {:.1} local layerings (mean {:.1} wires laid again, {:.1} in the local capacity model; {} wires a move changed besides its own, laid out again with it){}",
            if judge_local { "local" } else { "global" },
            per(st_.layer_global),
            per(st_.measure_global),
            per(st_.layer_local),
            mean(st_.local_free),
            mean(st_.local_model),
            lctr.local_changed.get(),
            if local_check { format!("; TOPO_LOCALCHECK: {} partner faults, {} unpriced held-held crossings, {} stale held events", lctr.local_faults.get(), lctr.local_unpriced.get(), lctr.local_stale.get()) } else { String::new() },
        );
        judge_line = judge.clone();
        lines.push(judge);
    }
    if time_hit && rep.stop == super::super::optimise::LoopStop::LoopTimeShare {
        lines.push(format!("TopoR loop: its own time share ([optimize] loop_time_share = {share:.2} of the time left when it began) ended the loop at {:.1} s before its plan was stable; the time limit was not reached ({TIME_HIT})", ctl.limit.elapsed_s()));
    } else if time_hit {
        lines.push(format!("TopoR loop: the time limit ended the loop before its plan was stable ({TIME_HIT})"));
    }
    if opts.via_pair_move {
        lines.push(format!(
            "TopoR loop, local via-pair minimisation, obstructing wires ([vias] pair_move; Luzin, Popov & Popov 2013 step 8.1): {} of {} via pairs moved (the wires that cross their stretch on the layer round it laid again together, {} wires in all tries; kept by the single reroute's price: the wires' own prices and reroute counters plus the board's predicted violations and vias, with the stretch's graded price on top, one via at a stretch of pair_max_mm, growing with the square of the length)",
            rep.stats.pair_moved_kept, rep.stats.pair_moved, rep.stats.pair_moved_wires
        ));
        if rep.stats.pair_moved_long > 0 {
            lines.push(format!(
                "TopoR loop, local via-pair minimisation: {} kept via-pair move(s) over a stretch longer than [vias] pair_max_mm = {} mm (priced, not refused: the crossing wires were laid again round a long stretch because the move gained more than its price; raise pair_max_mm to make long stretches cheaper, lower it to make them dearer)",
                rep.stats.pair_moved_long, opts.via_pair_max_mm
            ));
        }
    }
    (lines, judge_line)
}

/// The loop's JSON object (the `loop` key of the round's "plan metrics" line).
pub(super) fn loop_report_json(f: &LoopFacts) -> serde_json::Value {
    let LoopFacts { rep, arch, pick, pc, opts, run, loop_s, restarts_new_row, judge_local, .. } = *f;
    serde_json::json!({
        "layer_s": (rep.stats.layer_s * 1e3).round() / 1e3,
        "busy_s": (rep.stats.busy_s * 1e3).round() / 1e3,
        "cycles": rep.cycles,
        "stop": rep.stop.as_str(),
        "stable_at": rep.stable_at,
        "restarts": rep.restarts.len(),
        "restart": {"mode": opts.restart, "relays": opts.restart_relays, "min_cycles": opts.restart_min_cycles, "checks": rep.checks, "stall_restarts": rep.stall_restarts, "relays": rep.relays, "kept_gaining": rep.kept_gaining, "no_row": rep.no_row, "new_row": restarts_new_row, "from_other_run": rep.restart_from.iter().filter(|r| r.1 != run).count()},
        "offered": rep.offered,
        "archived": rep.archived,
        "variants": arch.items.len(),
        "first_variant_s": rep.first_variant_s.map(|s| (s * 1e3).round() / 1e3),
        "loop_s": (loop_s * 1e3).round() / 1e3,
        "picked": arch.items[pick].label,
        "picked_gen": arch.items[pick].payload.gen,
        "predicted": {"violations": pc.violations, "vias": pc.vias, "length_mm": (pc.length_mm * 1e3).round() / 1e3, "shrinkages": pc.shrinkages},
        "initial": arch.items.iter().find(|v| v.payload.cycle == 0).map(|v| serde_json::json!({"violations": v.crit.violations, "vias": v.crit.vias, "length_mm": (v.crit.length_mm * 1e3).round() / 1e3})),
        "reroutes": [rep.stats.kept, rep.stats.tried],
        "via_rose": [rep.stats.relaid_kept, rep.stats.relaid],
        "floating_up": rep.stats.float_kept,
        "crossing_passes": rep.stats.cross_kept,
        "undone": rep.stats.undone,
        "layerings": [rep.stats.layer_kept, rep.stats.layer_runs],
        "crossing_share": opts.loop_crossing,
        "pair_move": [rep.stats.pair_moved_kept, rep.stats.pair_moved, rep.stats.pair_moved_wires, rep.stats.pair_moved_long],
        // wall and process CPU of the pair moves (ms; never routing input).
        "pair_move_ms": {"wall": rep.stats.pair_ns as f64 / 1e6, "cpu": rep.stats.pair_cpu_ns as f64 / 1e6},
        "variants_table": arch.items.iter().map(|v| serde_json::json!({"label": v.label, "gen": v.payload.gen, "cycle": v.payload.cycle, "errors": v.crit.errors, "penalty": (v.crit.penalty * 1e3).round() / 1e3, "vias": v.crit.vias, "length_mm": (v.crit.length_mm * 1e3).round() / 1e3, "shrinkages": v.crit.shrinkages})).collect::<Vec<_>>(),
        "layer_share_pct": (1000.0 * rep.stats.layer_s / loop_s.max(1e-9)).round() / 10.0,
        "judge": {
            "mode": if judge_local { "local" } else { "global" },
            "layer_global": rep.stats.layer_global,
            "measure_global": rep.stats.measure_global,
            "layer_local": rep.stats.layer_local,
            "local_free": rep.stats.local_free,
            "local_model": rep.stats.local_model,
        },
    })
}
