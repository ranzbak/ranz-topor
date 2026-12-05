//! Approved pattern erbs_spike_m3 (user 2026-12-05; `harness/erbs_spike_pattern.py`): a crop of the public qmtech board.
//! Net JS1_6's ERBS (read from the `TOPO_ERBS_DUMP` realisation) has no turn above 150 degrees. On b83e6655 it had 3
//! spikes of 176 degrees (erbs.rs settle_pushes rule 1, M3: a pushed spoke that crosses a kept opposite point's spoke).
//! The drawn copper is not part of the expectation. Own test binary: the dump directory is process-wide.

use topor_engine::control::RunControl;
use topor_engine::model::{BoardModel, Options};

/// Interior corners of `path` (mm) that turn by more than `deg` degrees.
fn spikes(path: &[(f64, f64)], deg: f64) -> usize {
    path.windows(3)
        .filter(|w| {
            let (a, b) = ((w[1].0 - w[0].0, w[1].1 - w[0].1), (w[2].0 - w[1].0, w[2].1 - w[1].1));
            let (la, lb) = (a.0.hypot(a.1), b.0.hypot(b.1));
            la > 1e-6 && lb > 1e-6 && ((a.0 * b.0 + a.1 * b.1) / (la * lb)).clamp(-1.0, 1.0).acos().to_degrees() > deg
        })
        .count()
}

#[test]
fn spike_counter_sees_a_back_turn() {
    assert_eq!(spikes(&[(0.0, 0.0), (1.0, 0.0), (0.0, 0.02)], 150.0), 1);
    assert_eq!(spikes(&[(0.0, 0.0), (1.0, 0.0), (2.0, 1.0)], 150.0), 0);
}

#[test]
fn js1_6_erbs_has_no_spike() {
    let path = format!("{}/tests/fixtures/erbs_spike/model-erbs_spike_m3.json", env!("CARGO_MANIFEST_DIR"));
    let m = BoardModel::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let mut val = serde_json::to_value(Options::default()).unwrap();
    val["runs"] = serde_json::json!(1);
    val["realise"] = serde_json::json!("erbs");
    let o = Options::from_value(val).unwrap();
    let code = m.nets.iter().find(|n| n.name == "JS1_6").expect("net JS1_6").code;
    let dir = std::env::temp_dir().join(format!("topor-erbs-spike-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("TOPO_ERBS_DUMP", &dir);
    topor_engine::dbg::reread();
    topor_engine::route::route_with(&m, &o, &RunControl::new());
    std::env::remove_var("TOPO_ERBS_DUMP");
    topor_engine::dbg::reread();
    let mut seen = 0;
    for l in 0..8 {
        let Ok(s) = std::fs::read_to_string(dir.join(format!("realise-L{l}.json"))) else { continue };
        let d: serde_json::Value = serde_json::from_str(&s).unwrap();
        for e in d["erbs"].as_array().unwrap().iter().filter(|e| e["net"] == code) {
            let p: Vec<(f64, f64)> = e["path"].as_array().unwrap().iter().map(|q| (q[0].as_f64().unwrap(), q[1].as_f64().unwrap())).collect();
            seen += 1;
            assert_eq!(spikes(&p, 150.0), 0, "JS1_6 ERBS (layer {l}, {} points) has a turn above 150 deg: {p:?}", p.len());
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(seen > 0, "no ERBS of JS1_6 in the dump");
}
