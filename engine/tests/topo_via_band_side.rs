//! draw-loss-shorts (docs/dev/design/via-band-side.md): a via keeps the plan's side of every
//! track, and a failed wire keeps its vias.
//!
//! Fixture: the user-approved pattern M1 `via_band_side` (2026-11-27; model JSON of its problem
//! board in `tests/fixtures/drcpat`, harness/dls_patterns.py). S (0.2 mm) and the wide Q (0.5 mm)
//! run straight up on B.Cu; A crosses both on F.Cu and dives to B.Cu between S and a column of
//! no-net F.Cu pads. Expected: 1 via, S bends round A's via, Q round S, no violation. One run, one
//! round (deterministic). The plan side of the pattern needs `[vias] site_price = "graded"`
//! (with "off", the default until VIA-SITE-TRUTH, the plan detours A round the pads' ends with a
//! siteless via that no drawing can realise), so these tests pin it.

use topor_engine::control::RunControl;
use topor_engine::model::{BoardModel, Item, Options};
use topor_engine::route::RouteResult;

fn route(extra: &[(&str, serde_json::Value)], hooks: &'static [&'static str]) -> RouteResult {
    let path = format!("{}/tests/fixtures/drcpat/model-via_band_side.json", env!("CARGO_MANIFEST_DIR"));
    let m = BoardModel::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let mut val = serde_json::to_value(Options::default()).unwrap();
    val["via_site_price"] = serde_json::json!("graded");
    val["via_disc_height"] = serde_json::json!(true); // the plugin's "auto" with site_price = "graded"
    for (k, v) in extra {
        val[*k] = v.clone();
    }
    let o: Options = serde_json::from_value(val).unwrap();
    let mut ctl = RunControl::new();
    ctl.set_test_hook(move |pt| hooks.contains(&pt));
    topor_engine::route::route_with(&m, &o, &ctl)
}

/// The vias as (x, y) in mm.
fn vias(r: &RouteResult) -> Vec<(f64, f64)> {
    r.items.iter().filter_map(|i| if let Item::Via(v) = i { Some((v.at.x as f64 / 1e6, v.at.y as f64 / 1e6)) } else { None }).collect()
}

fn violations(r: &RouteResult) -> usize {
    r.connections.iter().map(|c| c.violations).sum()
}

fn summary(r: &RouteResult) -> String {
    let conns: Vec<String> = r.connections.iter().map(|c| format!("{} {} viol {}", c.net, c.status, c.violations)).collect();
    format!("vias {:?}; {conns:?}; warnings {:?}", vias(r), r.warnings.iter().filter(|w| w.contains("never drop") || w.contains("kept failed vias")).collect::<Vec<_>>())
}

#[test]
fn keep_failed_vias_is_the_default() {
    assert!(Options::default().keep_failed_vias);
}

/// The pattern routes clean with the graded site price: every connection, one via, no violation.
#[test]
fn via_band_side_routes_clean() {
    let r = route(&[], &[]);
    assert!(r.connections.iter().all(|c| c.status == "routed"), "{}", summary(&r));
    assert_eq!(vias(&r).len(), 1, "{}", summary(&r));
    assert_eq!(violations(&r), 0, "{}", summary(&r));
}

/// D: A's drawing fails in the main pass (hook), before S and Q are drawn. Its via stays reserved,
/// S and Q are drawn round it, and never drop redraws A on that same via: the copper is the
/// clean answer, the via where the hook-free run has it.
#[test]
fn a_failed_wire_keeps_its_via_for_never_drop() {
    let clean = route(&[], &[]);
    let r = route(&[], &["fail via wire in main pass"]);
    let line = r.warnings.iter().find(|w| w.contains("kept failed vias")).unwrap_or_else(|| panic!("no kept-vias line: {}", summary(&r)));
    assert!(line.contains("1 wires redrawn by never drop on the vias kept"), "{line}");
    assert!(line.contains(", 0 wires whose kept vias were released"), "{line}");
    assert!(r.connections.iter().all(|c| c.status == "routed"), "{}", summary(&r));
    assert_eq!(vias(&r), vias(&clean), "{}", summary(&r));
    assert_eq!(violations(&r), 0, "{}", summary(&r));
}

/// D: a wire whose redraw on its kept vias fails too (hook: every drawing of a via wire fails) has
/// its kept vias released: no via is left on the board without its wire.
#[test]
fn kept_vias_of_a_wire_never_drawn_are_released() {
    let r = route(&[], &["fail via wire"]);
    let line = r.warnings.iter().find(|w| w.contains("kept failed vias")).unwrap_or_else(|| panic!("no kept-vias line: {}", summary(&r)));
    assert!(line.contains(": 0 wires redrawn by never drop on the vias kept from their failed drawing, 1 wires whose kept vias were released"), "{line}");
    assert!(r.connections.iter().any(|c| c.status != "routed"), "{}", summary(&r));
    assert!(vias(&r).is_empty(), "{}", summary(&r));
}
