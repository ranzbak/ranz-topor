//! via-reloc-pack (root-causes action 7, docs/dev/design/via-reloc-pack.md): the via relocation
//! prices a candidate by the overflow its traversal adds to the plan's packing, its room (via
//! squeeze) and the wire length through it, so it does not unpack the plan.
//!
//! Fixture: a crop of the public qmtech board round ADV7511 pin 29 (net ADV_AVDD, backlog 21c;
//! harness.abstract_crop --window 134.5 66.5 140 75.5, model by harness.radii_patterns.model_fixture).

use topor_engine::control::RunControl;
use topor_engine::geom::quant::TrackPrim;
use topor_engine::model::{BoardModel, Item, Options};
use topor_engine::route::RouteResult;
mod common;
use common::MM;

fn model(p: &str) -> BoardModel {
    let path = format!("{}/tests/fixtures/via_reloc/model-{p}.json", env!("CARGO_MANIFEST_DIR"));
    BoardModel::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap()
}

fn run(m: &BoardModel) -> RouteResult {
    let mut val = serde_json::to_value(Options::default()).unwrap();
    val["runs"] = serde_json::json!(1);
    val["topo_rounds"] = serde_json::json!(1);
    topor_engine::route::route_with(m, &Options::from_value(val).unwrap(), &RunControl::new())
}

/// The relocation line's count of edge-layers the plan packed that the moved vias leave over-full.
fn unpacked(r: &RouteResult) -> usize {
    let l = r.warnings.iter().find(|w| w.starts_with("via relocation (")).expect("relocation line");
    let n = l.split(" edge-layers the plan packed").next().and_then(|s| s.rsplit(' ').next()).expect("count");
    n.parse().unwrap_or_else(|_| panic!("count in {l}"))
}

/// I1: the relocation over-fills an edge-layer the plan packed only where a move buys more than
/// the loop's overflow price (one violation per edge-layer, graded) in deficit, room and length.
/// Here one: ADV_AVDD's via at pin 34 moves one traversal (overflow price 2.0) and leaves 15
/// violations' worth of deficit inside the pin row (TOPO_VIAREL: 70986 -> 56216 mm). Without the
/// overflow price (mutant) two.
#[test]
fn the_relocation_keeps_the_plan_packed() {
    let m = model("adv_avdd");
    let r = run(&m);
    assert!(unpacked(&r) <= 1, "{:?}", r.warnings.iter().find(|w| w.starts_with("via relocation (")));
}

/// Pattern adv_avdd (backlog 21c), PENDING the user's approval: printed, not pinned.
/// `VRP_DUMP=<file>` writes the copper and the vias for harness/via_reloc_pattern_png.py.
#[test]
#[ignore = "pattern adv_avdd pending the user's approval: prints and dumps (VRP_DUMP) for harness/via_reloc_pattern_png.py, pins nothing"]
fn adv_avdd_via_at_the_pad_exit() {
    let m = model("adv_avdd");
    let r = run(&m);
    let id = m.nets.iter().find(|n| n.name == "ADV_AVDD").map(|n| n.code).expect("net");
    let name = |c: i32| m.nets.iter().find(|n| n.code == c).map_or_else(|| c.to_string(), |n| n.name.clone());
    let mut segs = Vec::new();
    let mut vias = Vec::new();
    for it in &r.items {
        match it {
            Item::Track(t) => {
                if let TrackPrim::Seg { a, b } = t.prim {
                    segs.push(serde_json::json!([t.layer, name(t.net), t.width as f64 / MM, [[a.x as f64 / MM, a.y as f64 / MM], [b.x as f64 / MM, b.y as f64 / MM]]]));
                }
            }
            Item::Via(v) => vias.push(serde_json::json!([name(v.net), [v.at.x as f64 / MM, v.at.y as f64 / MM], v.d as f64 / MM])),
        }
    }
    let own: Vec<_> = vias.iter().filter(|v| v[0] == "ADV_AVDD").collect();
    eprintln!("ADV_AVDD (net {id}) vias {own:?}");
    eprintln!("routed {}/{} violations {}", r.routed, r.connections_total, r.violations.len());
    for w in r.warnings.iter().filter(|w| w.starts_with("via relocation (")) {
        eprintln!("{w}");
    }
    if let Ok(f) = std::env::var("VRP_DUMP") {
        let vs: Vec<_> = r.violations.iter().map(|v| serde_json::json!({"name": v.name, "at": [v.at[0] as f64 / MM, v.at[1] as f64 / MM]})).collect();
        std::fs::write(f, serde_json::json!({"segs": segs, "vias": vias, "violations": vs}).to_string()).unwrap();
    }
}
