//! copper-trace and stage-snapshots (docs/dev/design/copper-trace.md, stage-snapshots.md) on the
//! board crops and the DRC pattern boards:
//!
//! - every output item has an origin (the invariant: copper that appears from nowhere fails it),
//!   and the trace's item list is the result's item list, one origin per item;
//! - every drawn wire's origin names a run or via and the pass that last changed it, every pass's
//!   history event names a known pass; a stitching item names the stitch step that placed it, a
//!   diff pair's item its coupled-or-singles decision;
//! - `[debug] stage_snapshots` off: no stage is built; on: the stages come in the engine's order,
//!   each with a picture, and the copper is the same as with it off.

use topor_engine::model::{BoardModel, Options};
use topor_engine::route::{route, RouteResult};

fn fixture(name: &str) -> BoardModel {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let s = std::fs::read_to_string(path).expect("fixture");
    let v: serde_json::Value = serde_json::from_str(&s).expect("json");
    let m = if v.get("model").is_some() { v["model"].to_string() } else { s };
    BoardModel::from_json(&m).expect("fixture parses")
}

fn run(m: &BoardModel, snaps: bool) -> RouteResult {
    let o = Options::from_json(&format!(r#"{{"wall_clock_s": 86400.0, "topo_rounds": 1, "runs": 1, "stage_snapshots": {snaps}}}"#)).expect("options");
    route(m, &o)
}

const PASSES: [&str; 8] = ["place_vias", "draw_main", "never_drop", "join_junctions", "straighten", "fuse", "polish", "fuse_pour_check"];

fn check_trace(name: &str, r: &RouteResult) {
    let t: serde_json::Value = serde_json::from_str(r.trace.as_deref().unwrap_or_else(|| panic!("{name}: no trace"))).expect("trace json");
    assert_eq!(t["format"], "topor-trace");
    assert!(t["cost_s"].as_f64().is_some_and(|c| c >= 0.0), "{name}: the trace reports its own cost");
    let items = t["items"].as_array().expect("items");
    assert_eq!(items.len(), r.items.len(), "{name}: one origin per output item");
    let unknown: Vec<String> = t["unknown"].as_array().expect("unknown").iter().map(|i| {
        let i = i.as_u64().unwrap_or(0) as usize;
        let c = r.item_conn.get(i).copied().unwrap_or(usize::MAX);
        format!("item {i} conn {c} {:?} (wires of the conn: {:?})", r.items[i], t["wires"].as_object().map(|m| m.iter().filter(|(_, w)| w["conn"].as_u64() == Some(c as u64)).map(|(k, w)| (k.clone(), w["runs"].clone(), w["vias"].clone())).collect::<Vec<_>>()))
    }).collect();
    assert!(unknown.is_empty(), "{name}: output items without an origin: {unknown:#?}");
    for (i, o) in items.iter().enumerate() {
        let src = o["source"].as_str().unwrap_or("");
        assert!(!src.is_empty() && src != "unknown", "{name}: item {i} has no origin: {o}");
        if src == "wire run" || src == "wire via" {
            assert!(o.get("wire").is_some() && (o.get("run").is_some() || o.get("via").is_some()), "{name}: item {i}: {o}");
            assert!(PASSES.contains(&o["pass"].as_str().unwrap_or("")), "{name}: item {i} names no drawing pass: {o}");
        }
        // the decision behind the copper the drawing did not make
        // a necked track's wire names the necks its drawing decided
        if o.get("necked").is_some() {
            let w = &t["wires"][o["wire"].as_u64().map(|x| x.to_string()).unwrap_or_default()];
            assert!(w["necks"].as_array().is_some_and(|n| !n.is_empty()), "{name}: necked item {i} without a neck decision: {o}");
        }
        if src == "pour stitching" {
            assert!(o["why"].as_str().is_some_and(|w| !w.is_empty()), "{name}: stitching item {i} without the step that placed it: {o}");
        }
        if src == "diff pair" {
            assert!(o["pair"].as_str().is_some(), "{name}: diff pair item {i} without its coupled-or-singles decision: {o}");
            assert!(o.get("necked").is_none() && (o.get("wire").is_none() || PASSES.contains(&o["band_pass"].as_str().unwrap_or(""))), "{name}: diff pair item {i}: its band's pass, never a neck of the band: {o}");
        }
        if let Some(c) = o["conn"].as_u64() {
            assert!(r.connections.iter().any(|x| x.id as u64 == c), "{name}: item {i} names connection {c}, not in the result");
        }
    }
    for (w, wire) in t["wires"].as_object().expect("wires") {
        for e in wire["history"].as_array().expect("history") {
            assert!(PASSES.contains(&e["pass"].as_str().unwrap_or("")), "{name}: wire {w} event of an unknown pass: {e}");
        }
    }
}

fn snaps_case(name: &str) {
    let m = fixture(name);
    let off = run(&m, false);
    check_trace(name, &off);
    assert!(off.stages.is_none(), "{name}: stage_snapshots off built stages");
    let on = run(&m, true);
    assert_eq!(serde_json::to_string(&on.items).expect("items"), serde_json::to_string(&off.items).expect("items"), "{name}: stage snapshots changed the copper");
    // the same trace apart from its measured cost
    let strip = |r: &RouteResult| {
        let mut t: serde_json::Value = serde_json::from_str(r.trace.as_deref().expect("trace")).expect("trace json");
        t.as_object_mut().expect("object").remove("cost_s");
        t
    };
    assert_eq!(strip(&on), strip(&off), "{name}: the trace depends on the stage snapshots");
    let st: Vec<serde_json::Value> = serde_json::from_str(on.stages.as_deref().expect("stages")).expect("stages json");
    let names: Vec<&str> = st.iter().map(|s| s["stage"].as_str().unwrap_or("")).collect();
    // the engine's order: plan stages, the plan handed to the drawing, the drawing passes, the end
    let order = ["p2_search", "p3_layers", "p4_reroute_loop_start", "loop_end_picked_plan", "place_vias", "draw_main", "never_drop", "join_junctions", "straighten", "fuse", "polish", "finish"];
    let pos: Vec<usize> = order.iter().map(|o| names.iter().position(|n| n == o).unwrap_or_else(|| panic!("{name}: stage {o} missing in {names:?}"))).collect();
    assert!(pos.windows(2).all(|x| x[0] < x[1]), "{name}: stages out of order: {names:?}");
    let last = st.last().expect("a stage");
    assert_eq!(last["stage"], "finish");
    assert_eq!(last["sketch"]["items"].as_array().map(|a| a.len()), Some(off.items.len()), "{name}: the finish picture is the output copper");
    assert!(st.iter().all(|s| s["counts"].as_object().is_some_and(|c| !c.is_empty())), "{name}: a stage without counts");
}

#[test]
fn every_item_has_an_origin_and_snapshots_keep_the_copper_eprom() {
    snaps_case("eprom-to-kernal-ripped.json");
}

#[test]
fn every_item_has_an_origin_and_snapshots_keep_the_copper_esp_crop() {
    snaps_case("esp-rust-board-usb-crop.json");
}

#[test]
fn every_item_has_an_origin_on_the_qmtech_crop_and_pattern_boards() {
    for name in ["qmtech-usb-crop.json", "drcpat/model-jst_fanout_45_close.json", "drcpat/model-pinrow_long_bundle.json", "drcpat/model-via_band_side.json", "bh-nfc-coil-ae1.json", "fx-narrow-gap.json"] {
        check_trace(name, &run(&fixture(name), false));
    }
}
