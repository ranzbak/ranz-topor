//! erbs-clear (action 5, docs/dev/design/erbs-clear.md): the ERBS check judges a band at the width the drawing draws.
//! A crop of the public qmtech board round U7 (window 149..156 x 61..67 mm; `harness.abstract_crop --name u7pvss`,
//! model by `harness.radii_patterns.model_fixture`). The band of Net-(U7-PVSS) leaves its pad U7:22 at the corner
//! towards U7:21 (net 7): it is held there by the over-full cut between U7:22 and a via. On main 86ca588e radii necked
//! that cut's tip to the floor (0.09 mm), the ERBS check judged the segment at that width and found nothing against
//! U7:21, and the drawing (full width, DR-11) missed U7:21 by 4.5 um: a static failure no report had. Now the tip keeps
//! the plan's width (0.25 mm) and the ERBS report has the 5 um violation against U7:21. It is an `erbs_gap`, not
//! predicted: U7:21 is not a party of the over-full cut (check_layer predicts only a cut's own two features).
//! Own test binary: the dump directory is process-wide.

use topor_engine::control::RunControl;
use topor_engine::model::{BoardModel, Options};

/// Point in polygon (even-odd), `poly` as `[[x, y], ...]` (mm).
fn inside(p: (f64, f64), poly: &[serde_json::Value]) -> bool {
    let v: Vec<(f64, f64)> = poly.iter().map(|q| (q[0].as_f64().unwrap(), q[1].as_f64().unwrap())).collect();
    let mut c = false;
    for i in 0..v.len() {
        let (a, b) = (v[i], v[(i + v.len() - 1) % v.len()]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            c = !c;
        }
    }
    c
}

#[test]
fn the_pvss_band_reports_its_violation_at_u7_21() {
    let path = format!("{}/tests/fixtures/erbs_clear/model-erbs_clear_u7pvss.json", env!("CARGO_MANIFEST_DIR"));
    let m = BoardModel::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let mut val = serde_json::to_value(Options::default()).unwrap();
    val["runs"] = serde_json::json!(1);
    val["realise"] = serde_json::json!("erbs");
    let o = Options::from_value(val).unwrap();
    let net = m.nets.iter().find(|n| n.name == "Net-(U7-PVSS)").expect("net").code;
    let pad = m.pads.iter().find(|p| p.ref_ == "U7" && p.number == "21").expect("pad U7:21");
    // `from_json` already flipped the model to the engine frame (y up), the dump's frame.
    let at = (pad.center.x as f64 / 1e6, pad.center.y as f64 / 1e6);
    let dir = std::env::temp_dir().join(format!("topor-erbs-clear-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("TOPO_ERBS_DUMP", &dir);
    topor_engine::dbg::reread();
    topor_engine::route::route_with(&m, &o, &RunControl::new());
    std::env::remove_var("TOPO_ERBS_DUMP");
    topor_engine::dbg::reread();
    let mut seen = Vec::new();
    for l in 0..8 {
        let Ok(s) = std::fs::read_to_string(dir.join(format!("realise-L{l}.json"))) else { continue };
        let d: serde_json::Value = serde_json::from_str(&s).unwrap();
        let feats = d["feats"].as_array().unwrap();
        let Some(f) = feats.iter().position(|p| p.as_array().is_some_and(|p| p.len() >= 3 && inside(at, p))) else { continue };
        let sts: Vec<u64> = d["erbs"].as_array().unwrap().iter().filter(|e| e["net"] == net).map(|e| e["stretch"].as_u64().unwrap()).collect();
        seen.extend(d["violations"].as_array().unwrap().iter().filter(|v| sts.contains(&v["stretch"].as_u64().unwrap()) && v["other"] == format!("Feature({f})")).cloned());
    }
    let _ = std::fs::remove_dir_all(&dir);
    // Main: nothing (the necked tip hid it). The drawn miss is 4.5 um; the ERBS segment 5 um.
    assert!(seen.iter().any(|v| v["mm"].as_f64().unwrap() > 0.004), "the PVSS band's violation at U7:21 is in the ERBS report: {seen:?}");
}
