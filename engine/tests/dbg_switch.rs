//! Debug switches (code health OP-3, engine/src/dbg.rs): a set switch that changes the run is named
//! in the result's warnings and in `debug_switches` (result.json), never silent; a print switch is
//! not. Its own test binary: the switches are process environment variables.

use topor_engine::control::RunControl;
use topor_engine::model::{BoardModel, Options};

#[test]
fn a_set_behaviour_switch_is_warned_and_in_the_result() {
    let m = BoardModel::from_json(include_str!("fixtures/fx-narrow-gap.json")).expect("fixture parses");
    let o = Options::from_json(r#"{"wall_clock_s": 86400.0, "runs": 1, "topo_rounds": 1}"#).expect("options");
    let route = || topor_engine::route::route_with(&m, &o, &RunControl::new());
    let named = |r: &topor_engine::route::RouteResult| r.warnings.iter().any(|w| w.starts_with("debug switch TOPOR_CDT_NODING=always is set: it changes the routing"));

    let plain = route();
    assert!(!named(&plain) && plain.debug_switches.is_empty(), "{:?}", plain.debug_switches);
    assert!(serde_json::to_value(&plain).unwrap().get("debug_switches").is_none(), "absent from result.json when none is set");

    // SAFETY: the only test of this binary.
    unsafe {
        std::env::set_var("TOPOR_CDT_NODING", "always");
        std::env::set_var("TOPO_LOOPDBG", "1");
    }
    topor_engine::dbg::reread();
    let r = route();
    unsafe {
        std::env::remove_var("TOPOR_CDT_NODING");
        std::env::remove_var("TOPO_LOOPDBG");
    }
    topor_engine::dbg::reread();
    assert!(named(&r), "{:?}", r.warnings);
    assert_eq!(r.debug_switches.get("TOPOR_CDT_NODING").map(String::as_str), Some("always"));
    assert!(!r.debug_switches.contains_key("TOPO_LOOPDBG") && !r.warnings.iter().any(|w| w.contains("TOPO_LOOPDBG")), "a print switch is no warning");
    assert_eq!(serde_json::to_value(&r).unwrap()["debug_switches"]["TOPOR_CDT_NODING"], "always");
    assert!(topor_engine::dbg::warnings().is_empty(), "re-read after removing");
}
