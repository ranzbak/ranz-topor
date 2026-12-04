//! M-B0 tests (iterations like TopoR): the TopoR loop until "Routes stable", the dialog's
//! patience, and the best of N seeded runs (eprom-to-kernal, routed with its tracks ripped).

use topor_engine::control::RunControl;
use topor_engine::model::{BoardModel, Options};
use topor_engine::route::{route, route_with, RouteResult};

fn eprom() -> BoardModel {
    BoardModel::from_json(include_str!("fixtures/eprom-to-kernal-ripped.json")).expect("fixture parses")
}

fn opts(json: &str) -> Options {
    Options::from_json(json).expect("options parse")
}

fn cycles_line(r: &RouteResult) -> &str {
    r.warnings.iter().find(|w| w.contains("cycles (the TopoR loop's round")).map(|s| s.as_str()).expect("cycle line")
}

/// Best of N: reproducible, and never worse than its first run (the run with the configured
/// seed, 0 by default since D8), whose result it includes.
#[test]
fn best_of_runs_is_reproducible_and_not_worse_than_one_run() {
    let m = eprom();
    let one = route(&m, &opts(r#"{"runs": 1, "wall_clock_s": 120.0}"#));
    let three = || route(&m, &opts(r#"{"runs": 3, "wall_clock_s": 120.0}"#));
    let (a, b) = (three(), three());
    assert_eq!(a.items.len(), b.items.len());
    assert_eq!(a.total_length_nm, b.total_length_nm);
    assert_eq!(a.vias, b.vias);
    assert!(a.routed >= one.routed);
    let best = a.warnings.iter().find(|w| w.starts_with("best of 3 seeded runs")).expect("best-of line");
    assert!(best.contains("run 1 (seed 0)") && best.contains("run 3 ("), "{best}");
    assert_eq!(a.stop_reason, "stable");
}

/// The TopoR loop's report line: (cycles, stable_at, "ended by" word).
fn loop_line(r: &RouteResult) -> (usize, Option<usize>, String) {
    let l = r.warnings.iter().find(|w| w.starts_with("TopoR loop (")).expect("TopoR loop line");
    let n = l.split("): ").nth(1).and_then(|s| s.split(' ').next()).and_then(|s| s.parse().ok()).expect("cycles");
    let by = l.split("ended by ").nth(1).and_then(|s| s.split([' ', ';', ',']).next()).unwrap_or("").to_string();
    let st = l.split("(stable after cycle ").nth(1).and_then(|s| s.split(')').next()).and_then(|s| s.parse().ok());
    (n, st, by)
}

/// User 2026-11-16 ("don't stop on stable"): with the dialog (`stop_when_stable` false) and the
/// default `finish_when_stable` (false) the TopoR loop records "stable" but goes on to the cycle cap.
/// TW3 / D6: the dialog's cycle cap is kept only with `restart = "stall"` (or "off"); with the
/// default hybrid the dialog loop has no cycle cap at all (topo_stop_reason `stop_reason_dialog_*`).
#[test]
fn a_dialog_run_goes_on_past_stable_to_the_cycle_cap() {
    let o = opts(r#"{"runs": 1, "wall_clock_s": 300.0, "stop_when_stable": false, "topo_rounds": 40, "restart": "stall"}"#);
    assert!(!o.finish_when_stable, "default: no finish at stable");
    let (n, st, by) = loop_line(&route(&eprom(), &o));
    assert!(st.is_some_and(|s| s < 40), "stable is reached early: {st:?}");
    assert_eq!(n, 40, "ran on past stable to the cap (stable at {st:?})");
    assert_eq!(by, "cycle", "ended by the cycle cap");
}

/// ... and with `restart = "off"` (vfy CH-15b m2: no test ran the dialog with off).
#[test]
fn a_dialog_run_without_restarts_keeps_the_cycle_cap() {
    let o = opts(r#"{"runs": 1, "wall_clock_s": 120.0, "stop_when_stable": false, "topo_rounds": 12, "restart": "off"}"#);
    let (n, _, by) = loop_line(&route(&eprom(), &o));
    assert_eq!((n, by.as_str()), (12, "cycle"), "the dialog with restart = off obeys rounds");
}

/// A dialog run that ends at the cycle cap says so: stable was recorded on the way, but the run did
/// not END because of it, so its stop reason is "round cap", never "stable" (the plugin shows it).
#[test]
fn a_dialog_run_ended_by_the_cycle_cap_is_labelled_round_cap() {
    // the cap applies with restart = "stall" (TW3 / D6: none with the default hybrid)
    let o = opts(r#"{"runs": 1, "wall_clock_s": 300.0, "stop_when_stable": false, "topo_rounds": 40, "restart": "stall"}"#);
    let r = route(&eprom(), &o);
    let (n, st, by) = loop_line(&r);
    assert!(st.is_some() && n == 40 && by == "cycle", "premise: {n} {st:?} {by}");
    assert_eq!(r.stop_reason, "round cap", "{:?}", r.warnings);
    assert!(!r.timed_out);
}

/// Patience mapping (verify-stable-toml M5/M6): a headless run stops `stable_patience` cycles after
/// stable and ignores `finish_patience`.
#[test]
fn a_headless_run_waits_stable_patience_not_finish_patience() {
    let o = opts(r#"{"runs": 1, "wall_clock_s": 300.0, "topo_rounds": 60, "stable_patience": 3, "finish_patience": 7}"#);
    let r = route(&eprom(), &o);
    let (n, st, by) = loop_line(&r);
    assert_eq!(by, "stable", "{:?}", r.warnings);
    assert_eq!(Some(n), st.map(|s| s + 3), "stable at {st:?}, ended after cycle {n}");
    assert_eq!(r.stop_reason, "stable");
}

/// V1 (verify tw3 r1): the same with two runs, where stable is the shared variant table's (the
/// default hybrid restart): each run's loop still ends `stable_patience` cycles after its stable.
#[test]
fn a_headless_shared_table_run_waits_stable_patience() {
    let o = opts(r#"{"runs": 2, "wall_clock_s": 300.0, "topo_rounds": 60, "stable_patience": 3, "finish_patience": 7}"#);
    assert_eq!(o.restart, topor_engine::model::Restart::Hybrid, "premise: the default shares the table");
    let r = route(&eprom(), &o);
    let lines: Vec<&String> = r.warnings.iter().filter(|w| w.starts_with("TopoR loop (")).collect();
    assert!(!lines.is_empty(), "{:?}", r.warnings);
    let (n, st, by) = loop_line(&r);
    assert_eq!(by, "stable", "{:?}", r.warnings);
    assert_eq!(Some(n), st.map(|s| s + 3), "stable at {st:?}, ended after cycle {n}");
    assert_eq!(r.stop_reason, "stable");
}

/// ... and a dialog run with finish_when_stable stops `finish_patience` cycles after stable and
/// ignores `stable_patience`.
#[test]
fn a_dialog_run_waits_finish_patience_not_stable_patience() {
    let o = opts(r#"{"runs": 1, "wall_clock_s": 300.0, "stop_when_stable": false, "finish_when_stable": true, "topo_rounds": 60, "finish_patience": 3, "stable_patience": 7}"#);
    let r = route(&eprom(), &o);
    let (n, st, by) = loop_line(&r);
    assert_eq!(by, "stable", "{:?}", r.warnings);
    assert_eq!(Some(n), st.map(|s| s + 3), "stable at {st:?}, ended after cycle {n}");
    assert_eq!(r.stop_reason, "stable");
}

/// Headless runs keep stopping at stable (+ `stable_patience`).
#[test]
fn a_headless_run_still_stops_at_stable() {
    let o = opts(r#"{"runs": 1, "wall_clock_s": 300.0, "topo_rounds": 40}"#);
    assert!(o.stop_when_stable);
    let r = route(&eprom(), &o);
    let (n, st, by) = loop_line(&r);
    assert!(st.is_some_and(|s| n == s), "stops at the stable cycle: {n} {st:?}");
    assert_eq!(by, "stable");
    assert_eq!(r.stop_reason, "stable");
}

/// With the dialog and the defaults (`finish_when_stable`, `finish_patience` = 0) a run stops at
/// the cycle that becomes stable (user 2026-11-07: "When route stable appears it should stop
/// indeed"), as a normal finish.
#[test]
fn a_dialog_run_stops_at_stable_by_default() {
    let o = opts(r#"{"runs": 1, "wall_clock_s": 300.0, "stop_when_stable": false, "finish_when_stable": true, "topo_rounds": 1000}"#);
    assert!(o.finish_when_stable && o.finish_patience == 0);
    let r = route(&eprom(), &o);
    assert_eq!(r.stop_reason, "stable");
    assert!(!r.timed_out);
    let line = cycles_line(&r);
    let n: usize = line.split(": ").nth(1).and_then(|s| s.split(' ').next()).and_then(|s| s.parse().ok()).expect("cycle count");
    assert!(line.contains(&format!("{n} cycles, stable after cycle {n},")), "stops at the stable cycle, not later: {line}");
}

/// With the dialog and `finish_when_stable` (default) a run also finishes by itself once the
/// best has not improved for `finish_patience` cycles after stable: a normal finish ("stable",
/// no time warning), without OK and long before the safety cap or the time budget.
#[test]
fn a_dialog_run_finishes_by_itself_after_stable() {
    let o = opts(r#"{"runs": 2, "wall_clock_s": 300.0, "stop_when_stable": false, "finish_when_stable": true, "topo_rounds": 1000, "finish_patience": 3}"#);
    let r = route(&eprom(), &o);
    assert_eq!(r.stop_reason, "stable");
    assert!(!r.timed_out && !r.warnings.iter().any(|w| w.starts_with("time budget hit")));
    let line = cycles_line(&r);
    let n: usize = line.split(": ").nth(1).and_then(|s| s.split(' ').next()).and_then(|s| s.parse().ok()).expect("cycle count");
    assert!(n < 100, "finished by itself, not at the cap: {line}");
}

/// The score display (user 2026-11-11: "see the current score, and the best score in the UI"):
/// every round of every run ends with a line and its criteria in the progress, and the progress's
/// best at the end is the board the call returns.
#[test]
fn progress_scores_every_round_and_its_best_is_the_result() {
    for (mode, extra) in [("topor", r#", "topo_rounds": 3"#)] {
        let m = eprom();
        let o = opts(&format!(r#"{{"runs": 2, "wall_clock_s": 120.0{extra}}}"#));
        let ctl = RunControl::new();
        let r = route_with(&m, &o, &ctl);
        let p = ctl.snapshot();
        assert!(p.rounds_ended >= 2, "{mode}: {p:?}");
        assert_eq!(p.round_lines.len(), p.rounds_ended as usize, "{mode}: every line kept (fewer than ROUND_LINES)");
        for run in 1..=2 {
            let n = p.round_lines.iter().filter(|l| l.starts_with(&format!("run {run}, round "))).count();
            assert!(n >= 1, "{mode}: run {run} has round lines: {:?}", p.round_lines);
            assert_eq!(n, 1, "{mode}: one round per run: {:?}", p.round_lines);
        }
        // M2 (draw once): a run whose loop pick another run draws ends first with "not judged"; the
        // first judged round is the first result
        let first = p.round_lines.iter().find(|l| !l.contains("not judged")).expect("a judged round");
        assert!(first.contains("new best (the first result)"), "{mode}: {first}");
        assert!(p.last_run >= 1 && p.last_round >= 1 && !p.last_vs_best.is_empty(), "{mode}: {p:?}");
        // The best shown is the board returned.
        assert!(p.best_run >= 1 && p.best_round >= 1, "{mode}: {p:?}");
        assert_eq!((p.best_routed, p.best_score.vias), (r.routed, r.vias), "{mode}");
        assert_eq!(p.best_score.open, r.connections_total - r.routed, "{mode}");
        let picked = r.warnings.iter().find(|w| w.starts_with("best of 2 seeded runs")).expect("best-of line");
        assert!(picked.contains(&format!("run {} picked", p.best_run)), "{mode}: {picked}");
    }
}
