//! Plane stubs obey the angle setting (root-causes action 11): a GND pad whose only pour fill
//! is a strip along 22.5 degrees. Free-angle style: the stub is off the 45 degree grid; octilinear
//! (default): the stub reaches the same site as two segments on the grid.

use topor_engine::model::{BoardModel, Options};
use topor_engine::route::route;

const MM: f64 = 1e6;

fn model() -> BoardModel {
    let (cx, cy) = (10.0 * MM, 10.0 * MM);
    let a = std::f64::consts::PI / 8.0;
    let (u, n) = ((a.cos(), a.sin()), (-a.sin(), a.cos()));
    // strip from 0.8 to 5 mm along u, 1.2 mm wide
    let pt = |s: f64, t: f64| format!("[{}, {}]", (cx + s * MM * u.0 + t * MM * n.0) as i64, (cy + s * MM * u.1 + t * MM * n.1) as i64);
    let ring = format!("[{}, {}, {}, {}]", pt(0.8, -0.6), pt(5.0, -0.6), pt(5.0, 0.6), pt(0.8, 0.6));
    let fill = |l: u32| format!(r#"{{ "layer": {l}, "outer": {ring} }}"#);
    let s = format!(
        r#"{{ "layers": [ {{ "id": 0, "name": "F.Cu" }}, {{ "id": 31, "name": "B.Cu" }} ],
          "nets": [ {{ "code": 1, "name": "GND" }} ],
          "outline": [ {{ "kind": "seg", "a": [0, 0], "b": [20000000, 0] }}, {{ "kind": "seg", "a": [20000000, 0], "b": [20000000, 20000000] }},
            {{ "kind": "seg", "a": [20000000, 20000000], "b": [0, 20000000] }}, {{ "kind": "seg", "a": [0, 20000000], "b": [0, 0] }} ],
          "pads": [ {{ "uuid": "P", "ref": "P", "number": "1", "net": 1, "attr": "smd", "center": [{}, {}], "layers": [0],
                       "shapes": {{ "0": {{ "kind": "rect", "w": 500000, "h": 500000 }} }} }} ],
          "pours": [ {{ "uuid": "zz", "net": 1, "layers": [0, 31], "pads": [], "vias": [], "clearance": 200000, "min_thickness": 254000,
            "thermal_gap": 500000, "spoke_width": 500000, "pad_connection": 2, "fills": [ {}, {} ] }} ],
          "rules": {{ "default": {{ "clearance": 200000, "width": 250000 }}, "min_clearance": 0 }} }}"#,
        cx as i64, cy as i64, fill(0), fill(31)
    );
    BoardModel::from_json(&s).unwrap()
}

/// (stubs, stub_off_grid) of the plane-stub stage.
fn stub_counts(style: &str) -> (f64, f64) {
    let o = Options::from_json(&format!(r#"{{"wall_clock_s": 86400.0, "topo_rounds": 1, "runs": 1, "stage_snapshots": true, "draw_style": "{style}"}}"#)).expect("options");
    let r = route(&model(), &o);
    let st: serde_json::Value = serde_json::from_str(r.stages.as_deref().expect("stages")).unwrap();
    let c = st.as_array().unwrap().iter().find(|s| s["stage"] == "plane_stubs").expect("plane_stubs stage")["counts"].clone();
    (c["stubs"].as_f64().unwrap(), c["stub_off_grid"].as_f64().unwrap())
}

#[test]
fn octilinear_stubs_stay_on_the_45_degree_grid() {
    assert_eq!(stub_counts("smooth"), (1.0, 1.0), "free-angle keeps the 22.5 degree stub");
    assert_eq!(stub_counts("octilinear"), (1.0, 0.0), "the same site, reached by an elbow on the grid");
}
