//! ho-widths (HANDOVER H1, docs/dev/design/ho-widths.md): a band the plan necked is drawn necked
//! where its neighbour band was spaced for the neck (the joint commit re-forms a conflicting band at
//! the plan's neck), and full width where no neighbour needs the room.
//!
//! Pattern harness/howidth_patterns.py `gap_middle_neck` (model: engine/tests/fixtures/howidth):
//! SIG1, PWR, SIG2 through one gap that fits them only with PWR (0.5 mm) at its 0.25 mm floor;
//! PWR at full width in the middle touches no pad, only the SIG wires.

use topor_engine::control::RunControl;
use topor_engine::geom::quant::TrackPrim;
use topor_engine::model::{BoardModel, Item, Options};
use topor_engine::route::RouteResult;

const MM: f64 = 1e6;

fn model(p: &str) -> BoardModel {
    let path = format!("{}/tests/fixtures/howidth/model-{p}.json", env!("CARGO_MANIFEST_DIR"));
    BoardModel::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap()
}

fn run(m: &BoardModel) -> RouteResult {
    let mut val = serde_json::to_value(Options::default()).unwrap();
    val["runs"] = serde_json::json!(1);
    val["topo_rounds"] = serde_json::json!(1);
    topor_engine::route::route_with(m, &Options::from_value(val).unwrap(), &RunControl::new())
}

/// Track pieces of net `net` (mm): `(width, a, b)`.
type Piece = (f64, (f64, f64), (f64, f64));

fn pieces(m: &BoardModel, r: &RouteResult, net: &str) -> Vec<Piece> {
    let id = m.nets.iter().find(|n| n.name == net).map(|n| n.code).expect("net");
    r.items
        .iter()
        .filter_map(|it| match it {
            Item::Track(t) if t.net == id => match t.prim {
                TrackPrim::Seg { a, b } => Some((t.width as f64 / MM, (a.x as f64 / MM, a.y as f64 / MM), (b.x as f64 / MM, b.y as f64 / MM))),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn len(p: &[Piece]) -> f64 {
    p.iter().map(|x| ((x.1 .0 - x.2 .0).powi(2) + (x.1 .1 - x.2 .1).powi(2)).sqrt()).sum()
}

/// Expected answer PENDING the user's approval of the pattern (lead 2026-12-05; PNG
/// wt-ho-widths-runs/png/gap_middle_neck.png): kept as is until then.
///
/// gap_middle_neck: all routed, no violation, SIG1 / SIG2 full width, PWR necked in the gap
/// (x 4..5) and full width where the SIG pair has opened (the neck only where needed), no detour.
#[test]
fn the_plan_neck_is_drawn_in_the_shared_gap() {
    let m = model("gap_middle_neck");
    let r = run(&m);
    let (s1, s2, pwr) = (pieces(&m, &r, "SIG1"), pieces(&m, &r, "SIG2"), pieces(&m, &r, "PWR"));
    let ctx = format!("violations {:?}\nerbs {:?}\nSIG1 {s1:?}\nSIG2 {s2:?}\nPWR {pwr:?}", r.violations, r.erbs);
    // The PNG (harness/howidth_patterns_png.py): `HOW_DUMP=<file>` writes the copper and the violations.
    if let Ok(f) = std::env::var("HOW_DUMP") {
        let segs: Vec<_> = [("SIG1", &s1), ("SIG2", &s2), ("PWR", &pwr)].iter().flat_map(|(n, ps)| ps.iter().map(move |x| serde_json::json!(["F.Cu", n, x.0, [[x.1 .0, x.1 .1], [x.2 .0, x.2 .1]]]))).collect();
        let vs: Vec<_> = r.violations.iter().map(|v| serde_json::json!({"name": v.name, "at": [v.at[0] as f64 / MM, v.at[1] as f64 / MM], "against": v.against, "depth_mm": v.depth_nm as f64 / MM})).collect();
        std::fs::write(f, serde_json::json!({"segs": segs, "violations": vs}).to_string()).unwrap();
        eprintln!("{ctx}");
    }
    assert_eq!((r.routed, r.connections_total), (3, 3), "{ctx}");
    assert!(r.violations.is_empty(), "{ctx}");
    assert!(s1.iter().chain(&s2).all(|x| (x.0 - 0.25).abs() < 1e-6), "SIG full width: {ctx}");
    let in_gap = |x: &Piece| x.1 .0.min(x.2 .0) < 5.0 && x.1 .0.max(x.2 .0) > 4.0;
    assert!(pwr.iter().filter(|x| in_gap(x)).all(|x| x.0 < 0.5 - 1e-6), "PWR necked in the gap: {ctx}");
    assert!(pwr.iter().any(|x| (x.0 - 0.5).abs() < 1e-6), "PWR full width where it has room: {ctx}");
    // The neck on conflict, counted and named in the ERBS line: PWR alone necked, no pair both.
    let e = r.erbs.as_ref().expect("erbs");
    assert_eq!((e.necked, e.necked_both), (1, 0), "{ctx}");
    // No conflict at the neck is left: the pairs still kept across a model gap (the SIG bands' any-angle
    // legs beyond the plan's neck zone, 0.041 mm; their octilinear form is drawn clean) are shallower
    // than the full-width overlap (0.1225 mm on main).
    assert!(e.gap_kept_max_mm < 0.1, "{ctx}");
    let line = r.warnings.iter().find(|w| w.contains("runs from their ERBS")).expect("ERBS line");
    assert!(line.contains("1 drawn at their plan neck for a conflicting band (0 pairs both necked where one band's full-width form already fits the other's final form)"), "{line}");
    // reference lengths 12.41 (SIG1, SIG2) and 10.5 (PWR); 5 % for the drawing's own corners
    assert!(len(&s1) < 1.05 * 12.42 && len(&s2) < 1.05 * 12.42 && len(&pwr) < 1.05 * 10.5, "no detour: {ctx}");
}

/// gap_middle_neck with the gap 0.1 mm wider (walls and SIG pads 0.05 mm out each side): PWR fits
/// the gap at about 0.35 mm, so its neck there is that wide, not the 0.25 floor (TopoR 6.3 manual
/// p. 56: the minimum width only where needed). Graded: between floor and nominal.
#[test]
fn the_neck_takes_the_room_the_neighbour_bands_leave() {
    let mut j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(format!("{}/tests/fixtures/howidth/model-gap_middle_neck.json", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap();
    for p in j["pads"].as_array_mut().unwrap() {
        let up = match (p["ref"].as_str().unwrap(), p["number"].as_str().unwrap()) {
            ("S1" | "S2", _) | ("WL", "1") => -50_000,
            ("S3" | "S4", _) | ("WL", "2") => 50_000,
            _ => 0,
        };
        p["center"][1] = serde_json::json!(p["center"][1].as_i64().unwrap() + up);
    }
    let m = BoardModel::from_json(&j.to_string()).unwrap();
    let r = run(&m);
    let pwr = pieces(&m, &r, "PWR");
    let ctx = format!("violations {:?}\nPWR {pwr:?}", r.violations);
    assert!(r.violations.is_empty() && r.routed == 3, "{ctx}");
    let in_gap: Vec<f64> = pwr.iter().filter(|x| x.1 .0.min(x.2 .0) < 5.0 && x.1 .0.max(x.2 .0) > 4.0).map(|x| x.0).collect();
    assert!(!in_gap.is_empty() && in_gap.iter().all(|&w| w > 0.3 && w < 0.4), "{in_gap:?} {ctx}");
}

/// A plan-necked band no other band hits keeps its own form: on neckrg/neck_reentry (one wire,
/// necked by the channel's pads) nothing is formed again at the plan neck; the neck stays the
/// drawing's own (`Drawer::realise`, trimmed to where the room ends).
#[test]
fn a_plan_neck_without_a_conflict_is_left_to_the_drawing() {
    let path = format!("{}/tests/fixtures/neckrg/model-neck_reentry.json", env!("CARGO_MANIFEST_DIR"));
    let m = BoardModel::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let r = run(&m);
    let pwr = pieces(&m, &r, "PWR");
    assert!(pwr.iter().any(|x| x.0 < 0.5 - 1e-6), "the channel's neck: {pwr:?}");
    assert_eq!(r.erbs.as_ref().map(|e| e.necked), Some(0), "{pwr:?}");
}
