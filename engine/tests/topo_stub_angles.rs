//! Plane stubs obey the angle setting (root-causes action 11): a GND pad whose only pour fill
//! is a strip along 22.5 degrees. Free-angle style: the stub is off the 45 degree grid; octilinear
//! (default): the stub reaches the same site as two segments on the grid.

use topor_engine::model::{BoardModel, Options};
use topor_engine::route::route;

const MM: f64 = 1e6;

fn model() -> BoardModel {
    strip_model(std::f64::consts::PI / 8.0, 500_000, 0.8, 0.6, "")
}

/// A GND pad (square, side `side` nm) at (10, 10) mm whose only fill is a strip along angle `a`, from `s0` to 5 mm out,
/// `half` mm either side of its axis; `extra` = more pads (JSON, each with a leading comma).
fn strip_model(a: f64, side: i64, s0: f64, half: f64, extra: &str) -> BoardModel {
    let (cx, cy) = (10.0 * MM, 10.0 * MM);
    let (u, n) = ((a.cos(), a.sin()), (-a.sin(), a.cos()));
    let pt = |s: f64, t: f64| format!("[{}, {}]", (cx + s * MM * u.0 + t * MM * n.0) as i64, (cy + s * MM * u.1 + t * MM * n.1) as i64);
    let ring = format!("[{}, {}, {}, {}]", pt(s0, -half), pt(5.0, -half), pt(5.0, half), pt(s0, half));
    let fill = |l: u32| format!(r#"{{ "layer": {l}, "outer": {ring} }}"#);
    let s = format!(
        r#"{{ "layers": [ {{ "id": 0, "name": "F.Cu" }}, {{ "id": 31, "name": "B.Cu" }} ],
          "nets": [ {{ "code": 1, "name": "GND" }}, {{ "code": 2, "name": "SIG" }} ],
          "outline": [ {{ "kind": "seg", "a": [0, 0], "b": [20000000, 0] }}, {{ "kind": "seg", "a": [20000000, 0], "b": [20000000, 20000000] }},
            {{ "kind": "seg", "a": [20000000, 20000000], "b": [0, 20000000] }}, {{ "kind": "seg", "a": [0, 20000000], "b": [0, 0] }} ],
          "pads": [ {{ "uuid": "P", "ref": "P", "number": "1", "net": 1, "attr": "smd", "center": [{}, {}], "layers": [0],
                       "shapes": {{ "0": {{ "kind": "rect", "w": {side}, "h": {side} }} }} }}{extra} ],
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
    // the route's exact counter (metrics, no stage snapshots needed) agrees with the stage's
    assert_eq!(r.counters.as_ref().expect("counters").plane_stubs.stub_off_grid as f64, c["stub_off_grid"].as_f64().unwrap());
    (c["stubs"].as_f64().unwrap(), c["stub_off_grid"].as_f64().unwrap())
}

#[test]
fn octilinear_stubs_stay_on_the_45_degree_grid() {
    assert_eq!(stub_counts("smooth"), (1.0, 1.0), "free-angle keeps the 22.5 degree stub");
    assert_eq!(stub_counts("octilinear"), (1.0, 0.0), "the same site, reached by an elbow on the grid");
}

/// A GND pad A whose only fill lies past another GND pad B, straight in line: the straight stub from A grazes B
/// (an off-centre join, not a stub). The keepoff holds at `min_connection` 0 too (stub-angles r6, lead
/// 2026-12-07; before, `stub_own_ok` skipped it there): no stub track of A comes within its half width of B
/// unless it ends at B's centre.
#[test]
fn a_stub_keeps_off_another_pad_of_its_net_at_min_connection_zero() {
    let mm = |v: f64| (v * MM) as i64;
    let ring = format!("[[{}, {}], [{}, {}], [{}, {}], [{}, {}]]", mm(11.8), mm(8.0), mm(14.0), mm(8.0), mm(14.0), mm(12.0), mm(11.8), mm(12.0));
    let pad = |id: &str, x: f64| format!(r#"{{ "uuid": "{id}", "ref": "{id}", "number": "1", "net": 1, "attr": "smd", "center": [{}, {}], "layers": [0], "shapes": {{ "0": {{ "kind": "rect", "w": 400000, "h": 400000 }} }} }}"#, mm(x), mm(10.0));
    let s = format!(
        r#"{{ "layers": [ {{ "id": 0, "name": "F.Cu" }}, {{ "id": 31, "name": "B.Cu" }} ],
          "nets": [ {{ "code": 1, "name": "GND" }} ],
          "outline": [ {{ "kind": "seg", "a": [0, 0], "b": [20000000, 0] }}, {{ "kind": "seg", "a": [20000000, 0], "b": [20000000, 20000000] }},
            {{ "kind": "seg", "a": [20000000, 20000000], "b": [0, 20000000] }}, {{ "kind": "seg", "a": [0, 20000000], "b": [0, 0] }} ],
          "pads": [ {}, {} ],
          "pours": [ {{ "uuid": "zz", "net": 1, "layers": [31], "pads": [], "vias": [], "clearance": 200000, "min_thickness": 254000,
            "thermal_gap": 500000, "spoke_width": 500000, "pad_connection": 2, "fills": [ {{ "layer": 31, "outer": {ring} }} ] }} ],
          "rules": {{ "default": {{ "clearance": 200000, "width": 250000 }}, "min_clearance": 0, "min_connection": 0 }} }}"#,
        pad("A", 9.0),
        pad("B", 10.6)
    );
    let m = BoardModel::from_json(&s).unwrap();
    let o = Options::from_json(r#"{"wall_clock_s": 86400.0, "topo_rounds": 1, "runs": 1}"#).expect("options");
    let r = route(&m, &o);
    let near_b = |a: (f64, f64), b: (f64, f64)| {
        // distance from B's square (10.4..10.8, 9.8..10.2) to the segment, sampled
        (0..=200).map(|k| {
            let t = k as f64 / 200.0;
            let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            let dx = (10.4 - x).max(x - 10.8).max(0.0);
            let dy = (9.8 - y).max(y - 10.2).max(0.0);
            dx.hypot(dy)
        }).fold(f64::INFINITY, f64::min)
    };
    let mut a_stubs = 0;
    for i in &r.items {
        if let topor_engine::model::Item::Track(t) = i {
            let topor_engine::geom::quant::TrackPrim::Seg { a, b } = t.prim else { continue };
            let k = |p: topor_engine::geom::quant::IVec2| (f64::from(p.x) / MM, f64::from(p.y).abs() / MM);
            let (a, b) = (k(a), k(b));
            let at = |p: (f64, f64), x: f64| (p.0 - x).abs() < 1e-3 && (p.1 - 10.0).abs() < 1e-3;
            if !(at(a, 9.0) || at(b, 9.0)) || at(a, 10.6) || at(b, 10.6) {
                continue;
            }
            a_stubs += 1;
            assert!(near_b(a, b) >= 0.5 * t.width as f64 / MM - 1e-6, "stub of A grazes B: {a:?} -> {b:?} {:?}", r.warnings);
        }
    }
    assert!(a_stubs > 0, "A has a stub: {:?}", r.items);
}

/// A thin strip fill at 60 degrees: the axis-first elbow's axis leg (about 0.25 mm) lies wholly inside the 0.8 mm pad, and
/// KiCad's Cleanup (tidy) deletes it, leaving the stub's end off the pad centre. The diagonal-first order wins
/// (stub-angles r6c): a stub track still touches the pad centre after the tidy, on the grid.
#[test]
fn an_elbow_leg_inside_the_pad_loses_to_the_other_order() {
    let o = Options::from_json(r#"{"wall_clock_s": 86400.0, "topo_rounds": 1, "runs": 1}"#).expect("options");
    let r = route(&strip_model(60f64.to_radians(), 800_000, 0.7, 0.2, ""), &o);
    assert_eq!(r.counters.as_ref().expect("counters").plane_stubs.stub_off_grid, 0);
    let at_centre = |p: topor_engine::geom::quant::IVec2| (f64::from(p.x) - 10.0 * MM).abs() < 2e3 && (f64::from(p.y).abs() - 10.0 * MM).abs() < 2e3;
    let tracks: Vec<_> = r.items.iter().filter_map(|i| match i { topor_engine::model::Item::Track(t) => Some(t), _ => None }).collect();
    assert!(!tracks.is_empty(), "a stub: {:?}", r.warnings);
    assert!(tracks.iter().any(|t| at_centre(t.prim.start()) || at_centre(t.prim.end())), "a stub touches the pad centre: {:?}", r.items);
    assert_eq!(r.counters.as_ref().expect("counters").plane_stubs.stub_off_centre, 0);
}

/// The fixture above with a foreign pad beside the diagonal-first order: the only legal elbow to the nearest site has
/// its axis leg wholly inside the pad. Such an elbow is no legal stub (stub-angles r6d, lead 2026-12-07: KiCad's
/// tools are the spec, a trace ends at its pad centre): the search takes another site, and the stub keeps its
/// pad-centre end after the tidy (the exact counter `stub_off_centre` 0, a track on the centre).
#[test]
fn a_site_reached_only_by_an_elbow_with_a_leg_inside_the_pad_is_not_taken() {
    let o = Options::from_json(r#"{"wall_clock_s": 86400.0, "topo_rounds": 1, "runs": 1}"#).expect("options");
    let blocker = r#", { "uuid": "X", "ref": "X", "number": "1", "net": 2, "attr": "smd", "center": [10550000, 10200000], "layers": [0], "shapes": { "0": { "kind": "rect", "w": 150000, "h": 150000 } } }"#;
    let r = route(&strip_model(60f64.to_radians(), 800_000, 0.7, 0.2, blocker), &o);
    let c = r.counters.as_ref().expect("counters").plane_stubs.clone();
    assert_eq!((c.stub_off_grid, c.stub_off_centre), (0, 0), "{:?}", r.warnings);
    let at_centre = |p: topor_engine::geom::quant::IVec2| (f64::from(p.x) - 10.0 * MM).abs() < 2e3 && (f64::from(p.y).abs() - 10.0 * MM).abs() < 2e3;
    let tracks: Vec<_> = r.items.iter().filter_map(|i| match i { topor_engine::model::Item::Track(t) if t.net == 1 => Some(t), _ => None }).collect();
    assert!(!tracks.is_empty(), "a stub: {:?}", r.warnings);
    assert!(tracks.iter().any(|t| at_centre(t.prim.start()) || at_centre(t.prim.end())), "a stub touches the pad centre: {:?}", r.items);
}

/// stub-angles r8 (verifier V6, survivor m3): with no minimum connection width the stub via still keeps off the other
/// pads of its net (`planes::off_own_pads` in `place`; KiCad's Cleanup and connection width see a via dipping into a
/// pad as a sliver join). GND pad A at (9, 10), GND pad B at (10.15, 10); the B.Cu fill starts at x = 9.5, so the
/// cheapest site, straight right of A at the fill edge (9.8, 10), would dip 0.15 mm into B.
#[test]
fn a_stub_via_keeps_off_another_pad_of_its_net_at_min_connection_zero() {
    let mm = |v: f64| (v * MM) as i64;
    let ring = format!("[[{}, {}], [{}, {}], [{}, {}], [{}, {}]]", mm(9.5), mm(7.0), mm(14.0), mm(7.0), mm(14.0), mm(13.0), mm(9.5), mm(13.0));
    let pad = |id: &str, x: f64| format!(r#"{{ "uuid": "{id}", "ref": "{id}", "number": "1", "net": 1, "attr": "smd", "center": [{}, {}], "layers": [0], "shapes": {{ "0": {{ "kind": "rect", "w": 400000, "h": 400000 }} }} }}"#, mm(x), mm(10.0));
    let s = format!(
        r#"{{ "layers": [ {{ "id": 0, "name": "F.Cu" }}, {{ "id": 31, "name": "B.Cu" }} ],
          "nets": [ {{ "code": 1, "name": "GND" }} ],
          "outline": [ {{ "kind": "seg", "a": [0, 0], "b": [20000000, 0] }}, {{ "kind": "seg", "a": [20000000, 0], "b": [20000000, 20000000] }},
            {{ "kind": "seg", "a": [20000000, 20000000], "b": [0, 20000000] }}, {{ "kind": "seg", "a": [0, 20000000], "b": [0, 0] }} ],
          "pads": [ {}, {} ],
          "pours": [ {{ "uuid": "zz", "net": 1, "layers": [31], "pads": [], "vias": [], "clearance": 200000, "min_thickness": 254000,
            "thermal_gap": 500000, "spoke_width": 500000, "pad_connection": 2, "fills": [ {{ "layer": 31, "outer": {ring} }} ] }} ],
          "rules": {{ "default": {{ "clearance": 200000, "width": 250000 }}, "min_clearance": 0, "min_connection": 0 }} }}"#,
        pad("A", 9.0),
        pad("B", 10.15)
    );
    let m = BoardModel::from_json(&s).unwrap();
    let o = Options::from_json(r#"{"wall_clock_s": 86400.0, "topo_rounds": 1, "runs": 1}"#).expect("options");
    let r = route(&m, &o);
    let vias: Vec<(f64, f64, f64)> = r.items.iter().filter_map(|i| if let topor_engine::model::Item::Via(v) = i { Some((v.at.x as f64 / MM, (v.at.y as f64 / MM).abs(), v.d as f64 / MM)) } else { None }).collect();
    assert!(!vias.is_empty(), "A and B get stub vias: {:?}", r.warnings);
    for &(x, y, d) in &vias {
        // gap from the via disc to B's square (9.95..10.35, 9.8..10.2): clear (>= 0) or centred inside it
        let (dx, dy) = ((9.95 - x).max(x - 10.35).max(0.0), (9.8 - y).max(y - 10.2).max(0.0));
        let inside = dx == 0.0 && dy == 0.0;
        assert!(inside || dx.hypot(dy) >= 0.5 * d - 1e-6, "via at ({x}, {y}) d {d} dips into B: {vias:?}");
    }
}
