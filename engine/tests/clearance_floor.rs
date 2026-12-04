//! CB-6 (DU-5): the engine checker against KiCad's DRC on the clearance_floor KiCad project
//! (tests/fixtures/kicad_accepts/clearance_floor.*, generator harness/kicad_accepts.py; model =
//! harness.model + toporlib.rules, board authority; tests/test_kicad_accepts.py keeps both in step).
//! KiCad 10.0.8 kicad-cli DRC: a net class clearance below the Board Setup minimum (0.2 mm) is
//! floored to it, a matching custom rule (0.1 mm) wins below it.
use std::collections::BTreeSet;

use topor_engine::check::Checker;
use topor_engine::control::RunControl;
use topor_engine::geom::TrackPrim;
use topor_engine::model::{BoardModel, Item, Options, TrackItem};
use topor_engine::route::route_with;

fn fixture_json() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/clearance_floor/model.json");
    std::fs::read_to_string(path).expect("fixture")
}

fn fixture() -> BoardModel {
    BoardModel::from_json(&fixture_json()).expect("model")
}

fn code(m: &BoardModel, name: &str) -> i32 {
    m.nets.iter().find(|n| n.name == name).expect(name).code
}

/// KiCad's clearance violations on the fixture, by net pair (tests/test_kicad_accepts.py re-reads
/// them from kicad-cli): CA1/CA2 (tracks) and CS1/CS2 (track to copper shape) at 0.15 mm under the
/// 0.1 mm custom rule are clean.
const KICAD: [(&str, &str); 6] = [("CB1", "CB2"), ("DA1", "DA2"), ("DC1", "TC1"), ("DS1", "DS2"), ("TA1", "TA2"), ("TB1", "TB2")];

#[test]
fn checker_flags_the_net_pairs_kicad_flags() {
    // the fixture's tracks as items, in the wire frame (KiCad, Y down) check_items expects
    let raw: serde_json::Value = serde_json::from_str(&fixture_json()).expect("json");
    let items: Vec<Item> = raw["kept"]
        .as_array()
        .expect("kept")
        .iter()
        .map(|k| Item::Track(serde_json::from_value::<TrackItem>(k.clone()).expect("track")))
        .collect();
    let mut m = fixture();
    m.kept.clear();
    let c = Checker::new(&m, &Options::default());
    let rep = c.check_items(&items);
    let name = |n: i32| m.net_name(n).expect("net").to_string();
    let got: BTreeSet<(String, String)> = rep
        .violations
        .iter()
        .map(|v| {
            let a = name(items_net(&items[v.item]));
            let b = match v.against.split_once(':') {
                Some(("item", j)) => name(items_net(&items[j.parse::<usize>().expect("index")])),
                Some(("shape", u)) => name(m.copper_shapes.iter().find(|s| s.uuid == u).expect("shape").net),
                _ => panic!("unexpected {}", v.against),
            };
            if a < b { (a, b) } else { (b, a) }
        })
        .collect();
    let want: BTreeSet<(String, String)> = KICAD.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    assert_eq!(got, want, "{:?}", rep.violations);
}

/// A track inside the copper shape of another custom-rule net, 1 mm from its edges (only the
/// shape's region check sees it): the required value (the violation's depth = required - gap,
/// priced by the drawing) is the nets' 0.1 mm, not the 0.2 mm Board Setup minimum.
#[test]
fn a_shape_overlap_requires_the_net_clearance() {
    let mut m = fixture();
    m.kept.clear();
    let cs2 = code(&m, "CS2");
    let s = m.copper_shapes.iter_mut().find(|s| s.net == cs2).expect("CS2 shape");
    // math frame (from_json flips KiCad's y): x 11..17 mm, KiCad y 14..17 mm
    s.poly = [(11, 14), (17, 14), (17, 17), (11, 17)].iter().map(|&(x, y)| topor_engine::model::Pt { x: x * 1_000_000, y: -y * 1_000_000 }).collect();
    let cs1 = code(&m, "CS1");
    let t: TrackItem = serde_json::from_value(serde_json::json!({"uuid": "t", "net": cs1, "layer": 0, "width": 200000, "prim": {"kind": "seg", "a": [12000000, 15500000], "b": [16000000, 15500000]}})).expect("track");
    let rep = Checker::new(&m, &Options::default()).check_items(&[Item::Track(t)]);
    let v: Vec<_> = rep.violations.iter().filter(|v| v.against.starts_with("shape:")).collect();
    assert_eq!(v.len(), 1, "{:?}", rep.violations);
    assert_eq!(v[0].required, 100_000, "{:?}", v[0]);
}

fn items_net(i: &Item) -> i32 {
    match i {
        Item::Track(t) => t.net,
        Item::Via(v) => v.net,
    }
}

#[test]
fn clearance_of_is_the_resolved_kicad_value() {
    let m = fixture();
    assert_eq!(m.rules.min_clearance, 200_000);
    assert_eq!(m.rules.clearance_of(code(&m, "CA1")), 100_000, "custom rule wins below the minimum");
    assert_eq!(m.rules.clearance_of(code(&m, "TA1")), 200_000, "net class floored by the minimum");
    // the via rules (plan reach, pack::static_free, drawing) start from the same value
    assert_eq!(topor_engine::vias::net_clear(&m.rules, code(&m, "CA1")), 100_000.0);
}

/// Plan and drawing use the same clearance as the checker: SIG (custom 0.1 mm, below the 0.2 mm
/// Board Setup minimum) runs straight through a 0.45 mm slot between two foreign pads (custom
/// 0.1 mm, on both layers): 0.2 mm track + 2 x 0.1 mm fits, + 2 x 0.2 mm would not. The way round
/// the lower pad (open below it) is ~3 mm longer: a floored plan takes it. `kept`: both walls are
/// existing copper of W1 / W2 (0.5 mm tracks on both layers) instead of pads.
fn slot(kept: bool) -> BoardModel {
    let pad = |i: usize, net: i32, x: f64, y: f64, w: f64, h: f64| {
        let p = |v: f64| (v * 1e6).round() as i64;
        format!(
            r#"{{"uuid":"p{i}","ref":"P{i}","number":"1","net":{net},"attr":"smd","center":[{},{}],"rotation_deg":0.0,
                "layers":[0,2],"shapes":{{"0":{{"kind":"rect","w":{w},"h":{h}}},"2":{{"kind":"rect","w":{w},"h":{h}}}}},"drill":null}}"#,
            p(x), p(y), w = p(w), h = p(h)
        )
    };
    let mut pads = vec![pad(0, 1, 1.0, 3.0, 0.6, 0.6), pad(1, 1, 11.0, 3.0, 0.6, 0.6)];
    let mut kept_items = Vec::new();
    if kept {
        for (net, y0, y1) in [(2, 750_000, 2_525_000), (3, 3_475_000, 6_750_000)] {
            for l in [0, 2] {
                kept_items.push(format!(
                    r#"{{"uuid":"k{net}{l}","net":{net},"layer":{l},"width":500000,"prim":{{"kind":"seg","a":[6000000,{y0}],"b":[6000000,{y1}]}}}}"#
                ));
            }
        }
    } else {
        pads.push(pad(2, 2, 6.0, 1.6375, 0.5, 2.275));
        pads.push(pad(3, 3, 6.0, 5.1125, 0.5, 3.775));
    }
    let c = [(0, 0), (12_000_000, 0), (12_000_000, 10_000_000), (0, 10_000_000)];
    let segs: Vec<String> = (0..4)
        .map(|i| format!(r#"{{"kind":"seg","a":[{},{}],"b":[{},{}]}}"#, c[i].0, c[i].1, c[(i + 1) % 4].0, c[(i + 1) % 4].1))
        .collect();
    let nr = r#"{"clearance":100000,"width":200000,"via_d":600000,"via_drill":300000,"netclass":"Default","width_source":"custom_rule"}"#;
    let s = format!(
        r#"{{"units":"nm","board":"slot","layers":[{{"id":0,"name":"F.Cu","kind":"signal"}},{{"id":2,"name":"B.Cu","kind":"signal"}}],
            "nets":[{{"code":1,"name":"SIG"}},{{"code":2,"name":"W1"}},{{"code":3,"name":"W2"}}],
            "pads":[{}],"kept":[{}],"keepouts":[],"outline":[{}],
            "rules":{{"min_clearance":200000,"min_track_width":200000,"min_via_diameter":600000,"min_via_drill":300000,
                     "min_annular":50000,"hole_clearance":250000,"hole_to_hole":250000,"edge_clearance":500000,
                     "default":{{"clearance":200000,"width":200000,"via_d":600000,"via_drill":300000}},
                     "per_net":{{"1":{nr},"2":{nr},"3":{nr}}}}}}}"#,
        pads.join(","),
        kept_items.join(","),
        segs.join(",")
    );
    BoardModel::from_json(&s).expect("model")
}

#[test]
fn a_custom_clearance_below_the_minimum_routes_through_its_slot() {
    for kept in [false, true] {
        let m = slot(kept);
        let r = route_with(&m, &Options::default(), &RunControl::new());
        assert_eq!(r.failed, 0, "kept {kept}: {:?}", r.warnings);
        let rep = Checker::new(&m, &Options::default()).check_items(&r.items);
        assert!(rep.violations.is_empty(), "kept {kept}: {:?}", rep.violations);
        let mut len = 0.0;
        for i in &r.items {
            match i {
                Item::Track(t) => {
                    if let TrackPrim::Seg { a, b } = t.prim {
                        len += f64::from(b.x - a.x).hypot(f64::from(b.y - a.y));
                    }
                }
                Item::Via(_) => panic!("kept {kept}: no via needed: {:?}", r.items),
            }
        }
        assert!(len < 10.2e6, "kept {kept}: straight through the slot: {len}");
    }
}

/// The classic engine's / tidy's pad clearance is the same value (no floor).
#[test]
fn required_clearance_of_a_pad_is_the_pair_of_net_values() {
    let m = slot(false);
    assert_eq!(m.required_clearance(1, &m.pads[2]), 100_000.0);
    assert_eq!(m.pads[2].net, 2);
}
