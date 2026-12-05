//! stop_reason of the topological core ([optimize] loop = "topor", the default): every value the
//! result's `stop_reason` can take, with the dialog (`stop_when_stable` false) and headless, under
//! the wall clock (the engine's own limit, `wall_clock_s`) and the CPU clock (the plugin's own limit:
//! the engine gets `wall_clock_s` 0 and is told `RouteJob.reach_limit` = `limit.reach()`).
//! Definition of done 13 (stable-label round 2). eprom-to-kernal, one run, cheap.
//!
//! A dialog run never ends at stable (only Accept / Cancel / cap / time limit, user 2026-12-05:
//! the dialog has no stable logic); headless runs keep stopping at stable.

use std::time::{Duration, Instant};
use topor_engine::control::RunControl;
use topor_engine::model::{BoardModel, Options};
use topor_engine::route::{route_with, RouteResult};

fn eprom() -> BoardModel {
    BoardModel::from_json(include_str!("fixtures/eprom-to-kernal-ripped.json")).expect("fixture parses")
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Clock {
    Wall,
    Cpu,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Dialog,
    Headless,
}

/// What acts on the running loop (from a watcher thread, once the loop runs).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Nothing,
    /// Accept while the loop runs.
    AcceptInLoop,
    /// The limit is reached while the loop runs (wall: the limit set below the time spent; cpu: the
    /// plugin's `reach_limit`).
    LimitInLoop,
}

fn opts(mode: Mode, clock: Clock, extra: &str) -> Options {
    let wall = if clock == Clock::Wall { 300.0 } else { 0.0 };
    let headless = mode == Mode::Headless;
    let json = format!(r#"{{"runs": 1, "wall_clock_s": {wall}, "stop_when_stable": {headless}{extra}}}"#);
    Options::from_json(&json).expect("options parse")
}

/// The TopoR loop's report line: (cycles, stable_at, the first word of "ended by").
fn loop_line(r: &RouteResult) -> (usize, Option<usize>, String) {
    let l = r.warnings.iter().find(|w| w.starts_with("TopoR loop (")).expect("TopoR loop line");
    let n = l.split("): ").nth(1).and_then(|s| s.split(' ').next()).and_then(|s| s.parse().ok()).expect("cycles");
    let by = l.split("ended by ").nth(1).and_then(|s| s.split([' ', ';', ',']).next()).unwrap_or("").to_string();
    let st = l.split("(stable after cycle ").nth(1).and_then(|s| s.split(')').next()).and_then(|s| s.parse().ok());
    (n, st, by)
}

/// Runs the eprom with `o`; `act` from a watcher once the TopoR loop runs. Returns the result and
/// whether the run was still going when the act came (premise of the mid-loop acts).
fn run(o: &Options, act: Act, clock: Clock) -> (RouteResult, bool) {
    run_on(eprom(), o, act, clock)
}

fn run_on(m: BoardModel, o: &Options, act: Act, clock: Clock) -> (RouteResult, bool) {
    let ctl = RunControl::new();
    let (c2, o2) = (ctl.clone(), o.clone());
    let h = std::thread::spawn(move || route_with(&m, &o2, &c2));
    let t = Instant::now();
    let mut running = true;
    if act != Act::Nothing {
        loop {
            let p = ctl.snapshot();
            if p.stage.contains("TopoR loop") {
                break;
            }
            assert!(!h.is_finished(), "the run ended before {act:?}: {p:?}");
            // eprom is stable within a second (release); the bound scales with debug builds (DoD 9)
            let bound = if cfg!(debug_assertions) { 300 } else { 60 };
            assert!(t.elapsed() < Duration::from_secs(bound), "never ready for {act:?}: {p:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(100)); // a few loop cycles
        running = !h.is_finished();
        match act {
            Act::AcceptInLoop => ctl.request_stop(),
            Act::LimitInLoop if clock == Clock::Wall => ctl.set_time_limit(0.001), // below the time spent
            Act::LimitInLoop => ctl.limit.reach(),
            Act::Nothing => {}
        }
    }
    (h.join().expect("run thread"), running)
}

/// Never stable inside the cap (no gain is below 0 %): the loop runs until something acts.
const NEVER_STABLE: &str = r#", "stable_gain_pct": 0.0, "topo_rounds": 100000"#;

fn no_budget_warning(r: &RouteResult) {
    assert!(!r.warnings.iter().any(|w| w.starts_with("time budget hit")), "{:?}", r.warnings);
}

fn check(mode: Mode, clock: Clock) {
    let tag = format!("{mode:?}/{clock:?}");
    // "stable": headless only, the loop's own stop at stable (a dialog run never ends at stable)
    if mode == Mode::Headless {
        let (r, _) = run(&opts(mode, clock, r#", "topo_rounds": 1000"#), Act::Nothing, clock);
        let (n, st, by) = loop_line(&r);
        assert_eq!((r.stop_reason.as_str(), by.as_str()), ("stable", "stable"), "{tag}: {:?}", r.warnings);
        assert!(st.is_some_and(|s| s == n) && !r.timed_out, "{tag}: {n} {st:?}");
        no_budget_warning(&r);
    }
    // "round cap": the cap before stable (headless; the dialog's loop has no cycle cap since TW3,
    // above). With restart = "stall" (the rule before TW3) the dialog still obeys rounds.
    let cap = if mode == Mode::Dialog { r#", "topo_rounds": 30, "restart": "stall""# } else { r#", "topo_rounds": 2, "stable_gain_pct": 0.0"# };
    let (r, _) = run(&opts(mode, clock, cap), Act::Nothing, clock);
    let (n, st, by) = loop_line(&r);
    assert_eq!((r.stop_reason.as_str(), by.as_str()), ("round cap", "cycle"), "{tag}: {:?}", r.warnings);
    assert_eq!(st.is_some(), mode == Mode::Dialog, "{tag}: {n} {st:?}");
    assert!(!r.timed_out, "{tag}");
    no_budget_warning(&r);
    // "timeout": the limit (soft, the default; and hard) reached while the loop runs
    for hard in [false, true] {
        let extra = format!("{NEVER_STABLE}{}", if hard { r#", "timeout_mode": "hard""# } else { "" });
        let (r, running) = run(&opts(mode, clock, &extra), Act::LimitInLoop, clock);
        let (_, st, by) = loop_line(&r);
        assert!(running, "{tag}");
        assert_eq!(r.stop_reason, "timeout", "{tag} hard {hard}: {:?}", r.warnings);
        assert!(by == "time" && st.is_none() && r.timed_out, "{tag} hard {hard}: {by} {st:?}");
        assert!(r.warnings.iter().any(|w| w.starts_with("time budget hit")), "{tag} hard {hard}: {:?}", r.warnings);
    }
    // "cancel": Accept while the loop runs
    let (r, running) = run(&opts(mode, clock, NEVER_STABLE), Act::AcceptInLoop, clock);
    let (_, st, by) = loop_line(&r);
    assert!(running, "{tag}");
    assert_eq!((r.stop_reason.as_str(), by.as_str()), ("cancel", "Accept"), "{tag}: {:?}", r.warnings);
    assert!(st.is_none(), "{tag}");
    // "stop_after plan"
    let (r, _) = run(&opts(mode, clock, r#", "stop_after": "plan", "topo_rounds": 30"#), Act::Nothing, clock);
    assert_eq!(r.stop_reason, "stop_after plan", "{tag}");
}

#[test]
fn stop_reason_dialog_wall_clock() {
    check(Mode::Dialog, Clock::Wall);
}

#[test]
fn stop_reason_dialog_cpu_clock() {
    check(Mode::Dialog, Clock::Cpu);
}

#[test]
fn stop_reason_headless_wall_clock() {
    check(Mode::Headless, Clock::Wall);
}

#[test]
fn stop_reason_headless_cpu_clock() {
    check(Mode::Headless, Clock::Cpu);
}

/// The pour board of tests/topo_m2_draw_once.rs (copy): A 40 x 38 mm 2-layer board: GND (net 1) poured on F.Cu and B.Cu over [2, 32] x [3, 35] mm,
/// GND pads U1.1 (SMD, B.Cu, (4, 19)) and U3.1 (THT, (20, 19)); SIG (net 2) from J1.1 (7, 1.5) to
/// J2.1 (7, 36.5), both SMD on B.Cu: its straight trace cuts the B.Cu pour from edge to edge, so
/// U1.1's piece needs a stitch via (as tests/topo_d4.rs, here drawn by the router).
/// pour-pads (2026-12-05): with `[planes] fanout = all` U1.1 (B.Cu, under the F.Cu fill) gets its own
/// via and no piece is cut off; these tests are about the stitching, so the pour board runs as before.
const NO_FANOUT: &str = r#", "plane_fanout": "never""#;

fn pour_cut_board() -> BoardModel {
    const MM: i64 = 1_000_000;
    let pad = |r: &str, net: i32, x: i64, y: i64, layers: &str, attr: &str| {
        let shapes: Vec<String> = layers.split(',').map(|l| format!(r#""{}": {{ "kind": "circle", "d": 1000000 }}"#, l.trim())).collect();
        format!(r#"{{ "uuid": "{r}", "ref": "{r}", "number": "1", "net": {net}, "attr": "{attr}", "center": [{x}, {y}], "layers": [{layers}], "shapes": {{ {} }} }}"#, shapes.join(","))
    };
    let pads = [pad("U1", 1, 4 * MM, 19 * MM, "31", "smd"), pad("U3", 1, 20 * MM, 19 * MM, "0, 31", "pth"), pad("J1", 2, 7 * MM, 1_500_000, "31", "smd"), pad("J2", 2, 7 * MM, 36_500_000, "31", "smd")];
    let fill = |l: u32| format!(r#"{{ "layer": {l}, "outer": [[2000000, 3000000], [32000000, 3000000], [32000000, 35000000], [2000000, 35000000]] }}"#);
    let s = format!(
        r#"{{ "layers": [ {{ "id": 0, "name": "F.Cu" }}, {{ "id": 31, "name": "B.Cu" }} ],
          "nets": [ {{ "code": 1, "name": "GND" }}, {{ "code": 2, "name": "SIG" }} ],
          "outline": [ {{ "kind": "seg", "a": [0, 0], "b": [40000000, 0] }},
            {{ "kind": "seg", "a": [40000000, 0], "b": [40000000, 38000000] }},
            {{ "kind": "seg", "a": [40000000, 38000000], "b": [0, 38000000] }},
            {{ "kind": "seg", "a": [0, 38000000], "b": [0, 0] }} ],
          "pads": [ {} ],
          "pours": [ {{ "uuid": "zz", "net": 1, "layers": [0, 31], "pads": ["U1.1", "U3.1"],
            "vias": [], "clearance": 200000, "min_thickness": 254000, "thermal_gap": 500000,
            "spoke_width": 500000, "pad_connection": 2,
            "fills": [ {}, {} ] }} ],
          "rules": {{ "default": {{ "clearance": 200000, "width": 250000 }}, "min_clearance": 0 }} }}"#,
        pads.join(","),
        fill(0),
        fill(31)
    );
    BoardModel::from_json(&s).expect("pour board")
}

/// The pour stitching line: (pieces cut off before, after), when the board had any.
fn stitching(r: &RouteResult) -> Option<(usize, usize)> {
    let l = r.warnings.iter().find(|w| w.starts_with("pour stitching: "))?;
    let n: Vec<usize> = l.split(' ').filter_map(|w| w.parse().ok()).take(2).collect();
    Some((n[0], n[1]))
}

/// User 2026-12-05 (Accept = "draw the best plan completely"; qm session: Accept placed 0 stitch
/// vias, 41 pour pieces open): Accept never cuts the final drawing or its pour stitching, whether
/// it comes while the TopoR loop runs or during the final drawing itself; the stitching joins the
/// piece the SIG trace cuts off. Cancel (discard) during the final drawing still takes nothing.
#[test]
fn accept_draws_the_plan_and_its_pour_stitching_in_full_cancel_takes_nothing() {
    // Accept while the dialog's loop runs
    let (ok, running) = run_on(pour_cut_board(), &opts(Mode::Dialog, Clock::Wall, &format!("{NEVER_STABLE}{NO_FANOUT}")), Act::AcceptInLoop, Clock::Wall);
    assert!(running && ok.stop_reason == "cancel", "{:?}", ok.warnings);
    let (before, after) = stitching(&ok).expect("the routed SIG trace cuts off U1's pour piece (premise)");
    assert!(before > 0 && after < before, "Accept in the loop: the stitching ran to its end: {before} -> {after}");
    assert_eq!(ok.routed, ok.connections_total, "drawn in full");
    // Accept / Cancel during the final drawing (the hook at its first drawn wire)
    for discard in [false, true] {
        let o = opts(Mode::Headless, Clock::Wall, &format!(r#", "topo_rounds": 100000{NO_FANOUT}"#));
        let mut ctl = RunControl::new();
        let press = ctl.clone();
        let once = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let o2 = once.clone();
        ctl.set_test_hook(move |pt| {
            if pt == "fail wire drawing" && !o2.swap(true, std::sync::atomic::Ordering::SeqCst) {
                if discard {
                    press.request_discard();
                } else {
                    press.request_stop();
                }
            }
            false
        });
        let r = route_with(&pour_cut_board(), &o, &ctl);
        assert!(once.load(std::sync::atomic::Ordering::SeqCst), "discard {discard}: the hook reached the drawing (premise)");
        assert_eq!(r.stop_reason, "cancel", "discard {discard}: {:?}", r.warnings);
        if discard {
            assert!(r.items.is_empty() && r.warnings.first().is_some_and(|w| w.starts_with("Cancel: the run was discarded")), "Cancel takes nothing: {:?}", r.warnings);
        } else {
            let (before, after) = stitching(&r).expect("stitching line");
            assert!(before > 0 && after < before, "Accept in the drawing: the stitching ran to its end: {before} -> {after}");
            assert_eq!(r.routed, r.connections_total, "drawn in full");
        }
    }
}

/// User 2026-11-17 "free the slot" (the dialog's loops never end at stable): with fewer engine
/// threads than runs a run whose TopoR loop is stable gives its compute slot to a run not yet begun.
#[test]
fn a_stable_run_gives_its_slot_with_fewer_threads_than_runs() {
    let o = Options::from_json(r#"{"runs": 3, "wall_clock_s": 120, "stop_when_stable": false, "topo_rounds": 100000}"#).expect("options");
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    let mut ctl = RunControl::new();
    let press = ctl.clone();
    let given = Arc::new(AtomicBool::new(false));
    let g2 = given.clone();
    ctl.set_test_hook(move |p| {
        if p == "stable slot given" {
            g2.store(true, Ordering::SeqCst);
            press.request_stop();
        }
        false
    });
    let r = {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().expect("pool");
        pool.install(|| route_with(&eprom(), &o, &ctl))
    };
    // the yield line lives in the yielding run's result, which Accept may not pick: check the hook itself
    assert!(given.load(Ordering::SeqCst), "no run gave its slot: {:?}", r.warnings);
    assert_eq!(r.stop_reason, "cancel", "Accept at the first slot given, not the limit: {:?}", r.warnings);
}

/// verify-sl3 F1 (probe P2c): Accept (dialog), or the stop at stable (headless), then a hard time
/// limit that passes INSIDE the one drawing, past the round's 1 s floor (the test hook at the first
/// drawn wire sets the limit just ahead and sleeps past it). Accept never cuts the drawing, the
/// limit still does (user 2026-12-05): the time limit line names the cut, the result is timed out.
/// Headless the limit, not the stable stop, ended what is drawn: stop_reason "timeout" with the
/// TIME_HIT line naming the stable plan, never "stable"; with Accept stop_reason "cancel".
#[test]
fn accept_then_a_hard_limit_cuts_the_drawing_is_a_timeout() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    for mode in [Mode::Dialog, Mode::Headless] {
        for (board, m) in [("eprom", eprom()), ("pour", pour_cut_board())] {
            let fan = if board == "pour" { NO_FANOUT } else { "" };
            let o = opts(mode, Clock::Wall, &format!(r#", "topo_rounds": 100000, "timeout_mode": "hard", "timeout_scope": "all"{fan}"#));
            let mut ctl = RunControl::new();
            let (lim, c4) = (ctl.limit.clone(), ctl.clone());
            let fired = Arc::new(AtomicUsize::new(0));
            let f2 = fired.clone();
            let dialog = mode == Mode::Dialog;
            ctl.set_test_hook(move |pt| {
                // the one drawing comes after the loop (draw once): after Accept, or after the headless stop
                if (!dialog || c4.cancel.load(Ordering::SeqCst)) && pt == "fail wire drawing" && f2.fetch_add(1, Ordering::SeqCst) == 0 {
                    lim.set(lim.elapsed_s() + 0.05);
                    std::thread::sleep(Duration::from_millis(1300));
                }
                false
            });
            let (c2, o2) = (ctl.clone(), o.clone());
            let h = std::thread::spawn(move || route_with(&m, &o2, &c2));
            let t = Instant::now();
            let bound = Duration::from_secs(if cfg!(debug_assertions) { 300 } else { 60 });
            if dialog {
                while !ctl.snapshot().stage.contains("TopoR loop") {
                    assert!(!h.is_finished(), "{board}: the run ended before its loop");
                    assert!(t.elapsed() < bound, "{board}: no loop in {bound:?}");
                    std::thread::sleep(Duration::from_millis(1));
                }
                ctl.request_stop();
            }
            let r = h.join().expect("run thread");
            let case = format!("{mode:?} {board}");
            assert_eq!(fired.load(Ordering::SeqCst), 1, "{case}: the hook reached the drawing (premise)");
            let (_, st, _) = loop_line(&r);
            assert!(dialog || st.is_some(), "{case}: the loop was stable (premise): {:?}", r.warnings);
            let cut_line = |s: &str| r.warnings.iter().any(|w| w.starts_with("time limit (hard") && w.contains(s));
            assert!(cut_line("the drawing of the traces was cut") || cut_line("the pour stitching was cut"), "{case}: premise, the limit cut the drawing: {:?}", r.warnings);
            assert_eq!(r.stop_reason, if dialog { "cancel" } else { "timeout" }, "{case}: routed {}/{}: {:?}", r.routed, r.connections_total, r.warnings);
            assert!(r.timed_out && !r.converged, "{case}");
            let why = if dialog { "(Accept stopped the run)" } else { "the routes were stable, but the time limit then cut the drawing of the stable plan" };
            assert!(r.warnings.iter().any(|w| w.contains(why)), "{case}: {:?}", r.warnings);
            if board == "eprom" {
                assert!(r.routed < r.connections_total, "{case}: the cut leaves connections undrawn (premise)");
            } else {
                assert!(cut_line("the pour stitching was cut"), "{case}: the stitching is what the limit cut (premise): {:?}", r.warnings);
            }
        }
    }
}

/// Lead 2026-11-18 (limit-wait's bounded waits meet stable-label's "free the slot"): a stable run
/// past the time limit never gives its compute slot away (the yield waits for a slot again,
/// unbounded by `[run] limit_grace_s`). Two engine threads, three runs: run 3 waits for its first
/// slot while a loop is stable; the limit is reached at that run's yield check, so no yield.
#[test]
fn a_stable_run_past_the_limit_keeps_its_slot() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    let o = Options::from_json(r#"{"runs": 3, "wall_clock_s": 300, "stop_when_stable": false, "topo_rounds": 100000}"#).expect("options");
    let mut ctl = RunControl::new();
    let (l2, once) = (ctl.limit.clone(), Arc::new(AtomicBool::new(false)));
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let s2 = seen.clone();
    ctl.set_test_hook(move |p| {
        if p == "stable yield check" && !once.swap(true, Ordering::SeqCst) {
            l2.reach(); // the limit passes while the run is stable and run 3 waits for a slot
        }
        if p.starts_with("stable ") {
            s2.lock().unwrap().push(p.to_string());
        }
        false
    });
    let r = {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().expect("pool");
        pool.install(|| route_with(&eprom(), &o, &ctl))
    };
    let seen = seen.lock().unwrap().clone();
    assert!(seen.first().is_some_and(|p| p == "stable yield check"), "premise: a stable run reached its yield check: {seen:?}");
    assert!(!seen.iter().any(|p| p == "stable slot given"), "a yield past the limit: {seen:?}");
    assert!(!r.warnings.iter().any(|w| w.contains("gave its compute slot")), "{:?}", r.warnings);
    assert_eq!(r.stop_reason, "timeout", "{:?}", r.warnings);
}

/// time-limit-fix (user 2026-11-22, qmtech in KiCad: "Stopped: timeout_wall after 1 iterations,
/// 2357.5 s, 1 threads, CPU 11480.1 s · limit 3600 s wall"): the TopoR loop's own time share
/// (`[optimize] loop_time_share`) ended every loop at about half the limit and the run was then
/// reported as stopped by the limit, which it never reached (result.json time_limit.reached false).
/// The share's stop is its own stop reason, its text names the share and says the limit was not
/// reached; the result carries the engine's real thread count and the picked run's cycles, not the
/// classic engine's placeholders 1 and 1.
fn share_run(wall: f64, raise_to: Option<f64>, threads: usize) -> (RouteResult, f64) {
    let json = format!(r#"{{"runs": 2, "wall_clock_s": {wall}, "stop_when_stable": false, "loop_time_share": 0.05{NEVER_STABLE}}}"#);
    let o = Options::from_json(&json).expect("options parse");
    let ctl = RunControl::new();
    let (c2, o2) = (ctl.clone(), o.clone());
    let h = std::thread::spawn(move || {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().expect("pool");
        pool.install(|| route_with(&eprom(), &o2, &c2))
    });
    let t = Instant::now();
    let bound = Duration::from_secs(if cfg!(debug_assertions) { 300 } else { 60 });
    // when the first loop began, on the limit's clock (the run's start)
    let loop_at = loop {
        let p = ctl.snapshot();
        if p.stage.contains("TopoR loop") {
            break ctl.limit.elapsed_s();
        }
        assert!(!h.is_finished() && t.elapsed() < bound, "the run ended before its loop: {p:?}");
        std::thread::sleep(Duration::from_millis(1));
    };
    if let Some(s) = raise_to {
        ctl.set_time_limit(s); // the progress dialog's Time limit / +15 min
    }
    (h.join().expect("run thread"), loop_at)
}

/// The share's own time-budget line: when the last loop ended (s on the limit's clock).
fn share_end_s(r: &RouteResult) -> f64 {
    let l = r.warnings.iter().find(|w| w.starts_with("time budget hit")).unwrap_or_else(|| panic!("time budget line: {:?}", r.warnings));
    let reached = r.limit.as_ref().is_some_and(|x| x.reached);
    let tail = if reached { "passed only after the loop, during the drawing: " } else { "was not reached" };
    assert!(l.contains("loop_time_share = 0.05") && l.contains("not the time limit") && l.contains(tail), "{l}");
    assert!(!l.contains("the wall-clock limit of"), "the limit's text for the share's stop: {l}");
    l.split("the last loop ended at ").nth(1).and_then(|s| s.split(' ').next()).and_then(|s| s.parse().ok()).unwrap_or_else(|| panic!("loop end in {l}"))
}

#[test]
fn loop_time_share_stop_is_its_own_stop_reason_not_the_time_limit() {
    // 5 % of the time left: the loops end after a few seconds, the 60 s limit is far away
    let wall = if cfg!(debug_assertions) { 100.0 } else { 60.0 };
    let (r, loop_at) = share_run(wall, None, 2);
    assert_eq!(r.stop_reason, "loop_time_share", "{:?}", r.warnings);
    let lim = r.limit.as_ref().expect("limit report");
    assert!(!lim.reached && (lim.limit_s - wall).abs() < 1e-6, "the limit was not reached: {lim:?}");
    assert!(r.timed_out && !r.converged, "a time bound ended the search before stable");
    let end = share_end_s(&r);
    assert!(end < wall * 0.5 && end >= loop_at, "the share ended the loop at {end} s (loop began {loop_at} s)");
    let (cycles, st, by) = loop_line(&r);
    assert_eq!(by, "loop_time_share", "the loop line names its stop");
    assert!(st.is_none());
    // the result's own figures (the plugin's summary "after N cycles, ... N threads")
    assert_eq!(r.threads_used, 2, "the engine's thread pool");
    assert!(cycles > 1, "premise: the loop ran several cycles ({cycles})");
    assert_eq!(r.iterations as usize, cycles, "iterations = the picked run's loop cycles");
}

#[test]
fn loop_time_share_follows_a_limit_raised_during_the_loop() {
    // the loop begins under a 4 s limit (its share: 5 % of the time left, about 0.2 s), then the
    // limit is raised to 60 s: the share is of the new limit (about 3 s), as the dialog shows it
    let (wall, raised) = if cfg!(debug_assertions) { (30.0, 200.0) } else { (4.0, 60.0) };
    let (r, loop_at) = share_run(wall, Some(raised), 1);
    assert_eq!(r.stop_reason, "loop_time_share", "{:?}", r.warnings);
    let lim = r.limit.as_ref().expect("limit report");
    assert!((lim.limit_s - raised).abs() < 1e-6 && !lim.reached, "the raised limit, not reached: {lim:?}");
    let end = share_end_s(&r);
    let old = loop_at + 0.05 * (wall - loop_at); // the share of the limit at the loop's start
    let new = loop_at + 0.05 * (raised - loop_at);
    assert!(end >= loop_at + 0.9 * (new - loop_at), "the loop ended at {end} s: the share of the raised limit ends at {new:.2} s, of the old one at {old:.2} s");
    assert_eq!(r.threads_used, 1);
}

#[test]
fn loop_time_share_then_the_limit_in_the_drawing_is_still_the_share_and_says_the_limit_passed_later() {
    // the share ends the loop; the limit is then reached while the final drawing runs. With
    // timeout_scope = "all" (the limit counts the drawing; soft: drawn to its end, nothing cut) the
    // share ended the search and the text must not call the limit unreached; with the default
    // "optimizing" (time-limit-fix r2) the drawing is off the clock: the reach does nothing there
    for scope in ["all", "optimizing"] {
        let o = Options::from_json(&format!(r#"{{"runs": 1, "wall_clock_s": 60, "stop_when_stable": false, "loop_time_share": 0.05, "timeout_scope": "{scope}"{NEVER_STABLE}}}"#)).expect("options");
        let mut ctl = RunControl::new();
        let lim = ctl.limit.clone();
        ctl.set_test_hook(move |p| {
            if p == "no sequential run" {
                lim.reach(); // the drawing of the loop's pick runs: the limit passes now
            }
            false
        });
        let r = route_with(&eprom(), &o, &ctl);
        let l = r.limit.as_ref().expect("limit report");
        assert_eq!(l.reached, scope == "all", "{scope}: the limit reached in the drawing counts only with all: {l:?}");
        assert!(l.cut == "none" && l.scope == scope, "{scope}: nothing cut: {l:?}");
        assert_eq!(r.stop_reason, "loop_time_share", "{scope}: {:?}", r.warnings);
        assert!(r.routed == r.connections_total, "{scope}: drawn in full");
        share_end_s(&r);
        if scope == "optimizing" {
            assert!(l.draw_s > 0.0 && l.optimize_s < 60.0, "{scope}: the drawing apart: {l:?}");
        }
    }
}

/// time-limit-fix r2 (user 2026-11-22: "3600 s = 3600 s optimizing, the drawing afterwards is
/// constant for a board so doesn't count"): by default the final drawing runs off the clock. A hard
/// limit that would pass inside it (the hook at the first drawn wire sets it just ahead and sleeps
/// past it, as in `accept_then_a_hard_limit_cuts_the_drawing_is_a_timeout`, which keeps that
/// behaviour under timeout_scope = "all") cuts nothing: every wire drawn, the run is "stable", the
/// limit report says not reached, the drawing's seconds apart from the optimizing ones, and the
/// progress says drawing with the optimizing clock standing still.
#[test]
fn the_final_drawing_is_off_the_clock_by_default_a_hard_limit_there_cuts_nothing() {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Arc;
    let o = opts(Mode::Headless, Clock::Wall, r#", "topo_rounds": 100000, "timeout_mode": "hard""#);
    assert_eq!(o.timeout_scope, topor_engine::model::TimeoutScope::Optimizing, "the default");
    let mut ctl = RunControl::new();
    let (lim, c4) = (ctl.limit.clone(), ctl.clone());
    let seen = Arc::new((AtomicBool::new(false), AtomicU64::new(0)));
    let s2 = seen.clone();
    ctl.set_test_hook(move |pt| {
        if pt == "fail wire drawing" && !s2.0.swap(true, Ordering::SeqCst) {
            let p = c4.snapshot();
            assert!(p.drawing && lim.in_drawing(), "the drawing runs off the clock: {p:?}");
            lim.set(lim.elapsed_s() + 0.05);
            let before = lim.elapsed_s();
            std::thread::sleep(Duration::from_millis(1300));
            // the optimizing clock stands still in the drawing, the drawing's own runs on
            assert!(lim.elapsed_s() == before && !lim.passed(), "frozen: {before} vs {}", lim.elapsed_s());
            s2.1.store((lim.drawing_s() * 1e3) as u64, Ordering::SeqCst);
        }
        false
    });
    let r = route_with(&eprom(), &o, &ctl);
    assert!(seen.0.load(Ordering::SeqCst), "premise: the hook reached the drawing");
    assert!(seen.1.load(Ordering::SeqCst) >= 1300, "the drawing's seconds ran on");
    assert_eq!(r.stop_reason, "stable", "{:?}", r.warnings);
    assert_eq!(r.routed, r.connections_total, "drawn in full: {:?}", r.warnings);
    let l = r.limit.as_ref().expect("limit report");
    assert!(!l.reached && l.cut == "none" && l.cut_steps.is_empty() && l.scope == "optimizing", "{l:?}");
    assert!(l.draw_s >= 1.3 && l.optimize_s < l.limit_s, "{l:?}");
    assert!(!r.warnings.iter().any(|w| w.starts_with("time budget hit") || w.contains("drawing of the traces was cut")), "{:?}", r.warnings);
    no_budget_warning(&r);
}

/// time-limit-fix r2: [optimize] loop_time_share defaults to 1.0, no extra stop: a loop that never
/// gets stable runs to the time limit (stop "timeout", the loop ended by the time limit), not to a
/// share of it; the drawing after it is not counted, so the limit report's optimizing seconds are
/// the limit plus the soft wait, and the drawing's apart.
#[test]
fn the_loop_runs_to_the_limit_by_default_no_share() {
    let wall = if cfg!(debug_assertions) { 30.0 } else { 3.0 };
    let o = Options::from_json(&format!(r#"{{"runs": 1, "wall_clock_s": {wall}, "stop_when_stable": false{NEVER_STABLE}}}"#)).expect("options");
    assert!((o.loop_time_share - 1.0).abs() < 1e-12, "the default share");
    let r = route_with(&eprom(), &o, &RunControl::new());
    assert_eq!(r.stop_reason, "timeout", "{:?}", r.warnings);
    let (_, _, by) = loop_line(&r);
    assert_eq!(by, "time", "the loop line: ended by the time limit");
    assert!(!r.warnings.iter().any(|w| w.contains("loop_time_share")), "{:?}", r.warnings);
    let l = r.limit.as_ref().expect("limit report");
    assert!(l.reached && l.cut == "none" && l.optimize_s >= wall && l.draw_s > 0.0, "{l:?}");
    assert!(r.routed == r.connections_total, "drawn in full");
}
