//! CB-1 RA-2 (code-health 2026-12-03): the set of connections placed without a legal path
//! (`forced`: the never-fail initial routing's fallback, one predicted violation each in the
//! plan's price) follows the wires: a connection that a legal search lays again before the TopoR
//! loop (a P4 rip-up round, the crossing rules, the P4 moves) is out of it. Before the fix only the
//! loop's own re-lays took a connection out, so the loop's first re-lay of such a connection won a
//! violation it never had (every re-lay kept: "reroutes kept 27/27") and a connection the loop did
//! not touch stayed listed as forced (the P4 arm: "+5V", picked with 1 predicted violation).
//!
//! The test hook "P2 search cap 1" lets the initial routing search with a cap of 1, so every
//! connection of the eprom is laid by the fallback (forced); the stage under test then lays some
//! of them again legally (with the normal cap). One loop cycle (`topo_rounds` 1) re-lays every
//! wire once: a re-lay is kept only when it is really cheaper.

use topor_engine::control::RunControl;
use topor_engine::model::{BoardModel, Options};
use topor_engine::route::{route_with, RouteResult};

fn eprom() -> BoardModel {
    BoardModel::from_json(include_str!("fixtures/eprom-to-kernal-ripped.json")).expect("fixture parses")
}

fn run(extra: &str) -> RouteResult {
    let o = Options::from_json(&format!(r#"{{"runs": 1, "topo_rounds": 1, "stop_when_stable": true, {extra}}}"#)).expect("options");
    let mut ctl = RunControl::new();
    ctl.set_test_hook(|pt| pt == "P2 search cap 1");
    route_with(&eprom(), &o, &ctl)
}

/// The loop line's "reroutes kept k/n".
fn reroutes_kept(r: &RouteResult) -> (usize, usize) {
    let l = r.warnings.iter().find(|w| w.starts_with("TopoR loop (")).expect("TopoR loop line");
    let kn = l.split("reroutes kept ").nth(1).and_then(|s| s.split(',').next()).expect("reroutes kept");
    let (k, n) = kn.split_once('/').expect("k/n");
    (k.parse().expect("k"), n.parse().expect("n"))
}

#[test]
fn a_connection_laid_again_legally_before_the_loop_is_no_longer_forced() {
    for (stage, extra, premise) in [
        ("P4 rip-up rounds", r#""reroute_rounds": 4, "crossing_rules": false"#, "P4 negotiated rip-up and reroute: 1 rounds, 6 wires ripped"),
        ("crossing rules", r#""reroute_rounds": 0, "crossing_rules": true"#, "2 resolved in 2 kept passes"),
        ("P4 moves", r#""reroute_rounds": 0, "crossing_rules": false, "moves": true"#, "(kept)"),
    ] {
        let r = run(extra);
        assert!(r.warnings.iter().any(|w| w.contains(premise)), "{stage}: premise, the stage laid wires again ({premise}): {:#?}", r.warnings);
        let (k, n) = reroutes_kept(&r);
        assert_eq!(n, 27, "{stage}: premise, the loop re-lays every wire once");
        assert!(k < n, "{stage}: a connection laid again legally before the loop wins no phantom violation in it: kept {k}/{n}");
        assert!(!r.warnings.iter().any(|w| w.contains("had no legal topological path")), "{stage}: nothing is forced at the end: {:#?}", r.warnings);
    }
}

/// vfy proposal: a connection the legal searches never lay again stays forced (the esp USB crop:
/// some connections keep only their fallback wire), so a fix that forgets the set passes no test.
#[test]
fn a_connection_never_laid_again_legally_stays_forced() {
    let m = BoardModel::from_json(include_str!("fixtures/esp-rust-board-usb-crop.json")).expect("fixture parses");
    let o = Options::from_json(r#"{"runs": 1, "topo_rounds": 1, "stop_when_stable": true, "reroute_rounds": 2, "crossing_rules": false}"#).expect("options");
    let mut ctl = RunControl::new();
    ctl.set_test_hook(|pt| pt == "P2 search cap 1");
    let r = route_with(&m, &o, &ctl);
    assert!(r.warnings.iter().any(|w| w.contains("had no legal topological path")), "some connections stay forced: {:#?}", r.warnings);
}
