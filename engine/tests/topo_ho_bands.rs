//! ho-bands (HANDOVER H2, docs/dev/design/ho-bands.md): a band in conflict whose form is the
//! octilinear rescue (fitted against static copper only) gets its octilinear form again against
//! the other bands, order-free, so the bands of one gap are drawn together.
//!
//! Acceptance test (lead 2026-12-05) on the esp-rust-board USB crop
//! (tests/fixtures/esp-rust-board-usb-crop.json, public board): no synthetic pattern reaches the
//! octilinear rescue. It needs an any-angle band that breaks a static rule (ERBS pad-clearance
//! break / spike / moved via, separate items); legal synthetic geometries gave 0 rescues, and with
//! every band forced octilinear 0 band conflicts (design note). In this crop two such bands
//! (USB_D- by VBUS, Net-(D6-Pad2) by Net-(J1-PadA5)) cross a neighbour band in their static-only
//! form; on the H1 tip both pairs were kept across a model gap.
//!
//! This test guards the mechanism, not better copper: the crop's violations are the same 2 as on
//! the H1 tip (GND by pad D6:2 and by J1-PadA5's via, no band of this branch), and the drawn copper
//! differs only on Net-(J1-PadA5) at its pad (drawing stage). The copper evidence is the board runs
//! (qm det s0 KiCad 104 -> 88).

use topor_engine::control::RunControl;
use topor_engine::geom::quant::TrackPrim;
use topor_engine::model::{BoardModel, Item, Options};
use topor_engine::route::RouteResult;

const MM: f64 = 1e6;

fn run(m: &BoardModel) -> RouteResult {
    let mut val = serde_json::to_value(Options::default()).unwrap();
    val["runs"] = serde_json::json!(1);
    val["topo_rounds"] = serde_json::json!(1);
    topor_engine::route::route_with(m, &Options::from_value(val).unwrap(), &RunControl::new())
}

/// Expected answer PENDING the lead's / user's look at the PNG (wt-ho-bands-runs/png/usb_crop.png).
///
/// The octilinear bands in conflict are fitted again against the other bands (`reformed_octi`),
/// so no pair is kept across a model gap (2 on the H1 tip). On main 82785fe6 (pour-pads) one such
/// band is left in the crop (reformed_octi 1) and the 2 GND violations of the H1 tip are gone: 0.
#[test]
fn octilinear_bands_in_conflict_are_fitted_against_the_other_bands() {
    let path = format!("{}/tests/fixtures/esp-rust-board-usb-crop.json", env!("CARGO_MANIFEST_DIR"));
    let m = BoardModel::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let r = run(&m);
    let e = r.erbs.as_ref().expect("erbs");
    // The PNG (scratch): `HOB_DUMP=<file>` writes the copper and the violations.
    if let Ok(f) = std::env::var("HOB_DUMP") {
        let segs: Vec<_> = r.items.iter().filter_map(|it| match it {
            Item::Track(t) => match t.prim {
                TrackPrim::Seg { a, b } => Some(serde_json::json!([t.layer, m.net_name(t.net).unwrap_or("?"), t.width as f64 / MM, [[a.x as f64 / MM, a.y as f64 / MM], [b.x as f64 / MM, b.y as f64 / MM]]])),
                _ => None,
            },
            _ => None,
        }).collect();
        let vs: Vec<_> = r.violations.iter().map(|v| serde_json::json!({"name": v.name, "at": [v.at[0] as f64 / MM, v.at[1] as f64 / MM], "against": v.against, "depth_mm": v.depth_nm as f64 / MM})).collect();
        std::fs::write(f, serde_json::json!({"segs": segs, "violations": vs, "erbs": format!("{e:?}")}).to_string()).unwrap();
    }
    let ctx = format!("violations {:?}\nerbs {e:?}", r.violations);
    assert_eq!((r.routed, r.connections_total), (109, 109), "{ctx}");
    assert!(e.reformed_octi >= 1, "{ctx}");
    assert_eq!(e.gap_kept, 0, "{ctx}");
    assert!(r.violations.is_empty(), "{ctx}");
    let line = r.warnings.iter().find(|w| w.contains("runs from their ERBS")).expect("ERBS line");
    assert!(line.contains(&format!("{} octilinear forms fitted again against the other bands (reformed_octi)", e.reformed_octi)), "{line}");
}

/// Root-causes 2026-12-05 action 6: two bands in conflict are kept across a model gap only when an
/// ERBS gap lies at the conflict spot, not when one of them has a gap elsewhere on the band.
/// Approved fixture erbs/river_wrap (smooth, one cycle): wire 5's ERBS has gaps against its inner
/// neighbours; its drawn conflict with wire 6 (0.028 mm at (19.99, 11.92)) lies away from every gap
/// spot. Before: the pair was kept "across a gap" (6 pairs). Now wire 6 goes to the selector
/// (predicted, it has no gap) and is drawn by never drop on its own ERBS: same copper, same 18
/// violations, but the conflict is no longer hidden as a model gap. The 5 pairs at their gap stay kept.
#[test]
fn a_band_is_kept_across_a_gap_only_where_the_gap_is() {
    let path = format!("{}/tests/fixtures/erbs/model-river_wrap.json", env!("CARGO_MANIFEST_DIR"));
    let m = BoardModel::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let mut val = serde_json::to_value(Options::default()).unwrap();
    val["runs"] = serde_json::json!(1);
    val["topo_rounds"] = serde_json::json!(1);
    val["draw_style"] = serde_json::json!("smooth");
    let r = topor_engine::route::route_with(&m, &Options::from_value(val).unwrap(), &RunControl::new());
    let e = r.erbs.as_ref().expect("erbs");
    let viol: usize = r.connections.iter().map(|c| c.violations).sum();
    let ctx = format!("viol {viol} {e:?}");
    let pairs: Vec<(usize, usize)> = e.gap_kept_list.iter().map(|g| (g.wire.min(g.other_wire), g.wire.max(g.other_wire))).collect();
    assert!(!pairs.contains(&(5, 6)), "{ctx}");
    assert_eq!(pairs, [(4, 5), (3, 4), (2, 3), (1, 2), (0, 1)], "{ctx}");
    assert_eq!((e.rejected_predicted, e.forced, r.routed, r.connections_total), (1, 1, 10, 10), "{ctx}");
    assert_eq!(viol, 18, "{ctx}");
}
