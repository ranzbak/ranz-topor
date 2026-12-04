//! TW3 draw-only rounds (the `test.draw_test_drawonly` hook).
//! TW3 TABLE (docs/dev/design/tw3-table.md; topor-way plan stage TW3): one variant table for all
//! runs, periodic restarts on the re-lay work clock, the four bests drawn and compared at 100 %
//! drawn (TopoR 6.3 manual pp. 72-73; Polubasov 2010 «Многовариантная оптимизация»).

use topor_engine::control::RunControl;
use topor_engine::model::{BoardModel, Options, TestOpts};
use topor_engine::route::{route_with, RouteResult};

fn eprom() -> BoardModel {
    BoardModel::from_json(include_str!("fixtures/eprom-to-kernal-ripped.json")).expect("fixture parses")
}

/// The TopoR method's settings, headless; `extra` adds keys (`, "key": value ...`).
fn topor(extra: &str) -> Options {
    let mut o: serde_json::Map<String, serde_json::Value> = serde_json::from_str(r#"{"wall_clock_s": 86400.0, "search_length": "taut"}"#).expect("base");
    let more: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&format!("{{{}}}", extra.trim_start_matches(','))).expect("extra options");
    o.extend(more);
    Options::from_json(&serde_json::Value::Object(o).to_string()).expect("options parse")
}

fn run(m: &BoardModel, o: &Options, threads: usize) -> RouteResult {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().expect("pool");
    pool.install(|| {
        let ctl = RunControl::new();
        ctl.limit.init(o.wall_clock_s);
        route_with(m, o, &ctl)
    })
}

/// The copper of a result (segments, arcs, vias) as text.
fn copper(r: &RouteResult) -> String {
    serde_json::to_string(&r.items).expect("items")
}

#[test]
fn a_row_drawn_in_a_draw_only_round_is_the_same_copper() {
    // the draw-only round (no initial routing, no loop: the row and its run's pre-loop decisions
    // restored into a fresh round) draws the same copper as the round that ran the loop
    let m = eprom();
    let o = topor(r#", "runs": 1, "draw_candidates": 1"#);
    let own = run(&m, &o, 2);
    let only = run(&m, &Options { test: TestOpts { draw_test_drawonly: true, ..TestOpts::default() }, ..o.clone() }, 2);
    assert_eq!(own.bests.len(), 1);
    assert_eq!(only.bests.len(), 1, "{:?}", only.warnings);
    // the hook ran (vfy CH-15b m4: else `only` is the same run as `own` and the compare is empty)
    let hook = |r: &RouteResult| r.warnings.iter().any(|w| w.contains("draw_test_drawonly: its rows are drawn in draw-only rounds"));
    assert!(hook(&only) && !hook(&own), "{:?}", only.warnings);
    assert_eq!(own.bests[0]["row"], only.bests[0]["row"]);
    assert_eq!(copper(&own), copper(&only));
    assert_eq!(own.bests[0]["drawn"], only.bests[0]["drawn"]);
}


/// TW3-R5 (tw5 r3 finding 4): the applied variant drawn in a draw-only round carries the loop's
/// real counters in result.json's warnings (the loop judge line), not the
/// zeros of a round that ran no loop. The same run drawn in its own round has the same lines.
#[test]
fn a_draw_only_row_keeps_the_loops_counter_warnings() {
    let m = eprom();
    let o = topor(r#", "runs": 1, "draw_candidates": 1, "topo_rounds": 3"#);
    let own = run(&m, &o, 2);
    let only = run(&m, &Options { test: TestOpts { draw_test_drawonly: true, ..TestOpts::default() }, ..o.clone() }, 2);
    let lines = |r: &RouteResult, p: &str| r.warnings.iter().filter(|w| w.starts_with(p)).cloned().collect::<Vec<_>>();
    let p = "TopoR loop judge (";
    let (a, b) = (lines(&own, p), lines(&only, p));
    assert_eq!(a.len(), 1, "{p}: one line in the own round: {a:?}");
    assert_eq!(b, a, "{p}: the draw-only round carries the loop's counts");
    let judge = &lines(&only, p)[0];
    assert!(!judge.contains("per cycle 0.0 whole-board layerings, 0.0 whole-board measures"), "real counts, not zeros: {judge}");
}

/// CO-1 (code-health CH-8): a run's stop flags come from its loop's end in one place
/// (`Run::apply_loop_end`); a draw-only round adds only what its own drawing hit (the limit, a
/// Cancel). Documents today's behaviour at the shortest stable window (`loop_stable_window` 1,
/// the case the code-health review feared a leak for): the rows drawn in a draw-only round end
/// the call as the same rows drawn in the loop's own round do, "stable".
#[test]
fn stable_window_1_with_draw_only_rounds_keeps_the_loops_stop() {
    let m = eprom();
    let o = topor(r#", "runs": 1, "draw_candidates": 1, "loop_stable_window": 1"#);
    let own = run(&m, &o, 2);
    let only = run(&m, &Options { test: TestOpts { draw_test_drawonly: true, ..TestOpts::default() }, ..o.clone() }, 2);
    assert_eq!(own.stop_reason, "stable", "{:?}", own.warnings);
    assert_eq!(only.stop_reason, own.stop_reason, "{:?}", only.warnings);
    assert_eq!((only.timed_out, only.converged), (own.timed_out, own.converged));
}
