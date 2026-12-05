//! draw-loss-shorts (docs/dev/design/via-band-side.md): a via keeps the plan's side of every
//! track; FF-2 (2026-12-04): a wire whose drawing fails is drawn once more by never drop, by force,
//! without trial drawings, on the vias it was placed with (keep-legal-vias, 2026-12-05).
//!
//! Fixture: the user-approved pattern M1 `via_band_side` (2026-11-27; model JSON of its problem
//! board in `tests/fixtures/drcpat`, harness/dls_patterns.py). S (0.2 mm) and the wide Q (0.5 mm)
//! run straight up on B.Cu; A crosses both on F.Cu and dives to B.Cu between S and a column of
//! no-net F.Cu pads. Expected: 1 via, S bends round A's via, Q round S, no violation. One run, one
//! round (deterministic). The plan side of the pattern needs the via disc's real height
//! (`[capacity] via_disc_height` on; with it off, the default at site_price "off" until
//! VIA-SITE-TRUTH, the plan detours A round the pads' ends with a via that no drawing can realise:
//! verifier r1 §3), so these tests pin it (and site_price "graded", as the plugin's "auto" pairs them).

use topor_engine::control::RunControl;
use topor_engine::model::{BoardModel, Item, Options};
use topor_engine::route::RouteResult;

fn route(extra: &[(&str, serde_json::Value)], hooks: &'static [&'static str]) -> RouteResult {
    route_on(&model(false), extra, hooks)
}

/// The pattern's model; `small`: with a 0.4/0.2 mm Board Setup via besides the 0.6/0.3 class via.
fn model(small: bool) -> BoardModel {
    let path = format!("{}/tests/fixtures/drcpat/model-via_band_side.json", env!("CARGO_MANIFEST_DIR"));
    let mut j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    if small {
        j["rules"]["predefined_vias"] = serde_json::json!([[400_000, 200_000]]);
        j["rules"]["min_via_drill"] = serde_json::json!(200_000);
    }
    BoardModel::from_json(&j.to_string()).unwrap()
}

fn route_on(m: &BoardModel, extra: &[(&str, serde_json::Value)], hooks: &'static [&'static str]) -> RouteResult {
    let mut val = serde_json::to_value(Options::default()).unwrap();
    val["via_site_price"] = serde_json::json!("graded");
    val["via_disc_height"] = serde_json::json!(true); // the plugin's "auto" with site_price = "graded"
    for (k, v) in extra {
        val[*k] = v.clone();
    }
    let o = Options::from_value(val).unwrap();
    let mut ctl = RunControl::new();
    ctl.set_test_hook(move |pt| hooks.contains(&pt));
    topor_engine::route::route_with(m, &o, &ctl)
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
    format!("vias {:?}; {conns:?}; warnings {:?}", vias(r), r.warnings.iter().filter(|w| w.contains("never drop")).collect::<Vec<_>>())
}

/// The pattern routes clean with the graded site price: every connection, one via, no violation.
#[test]
fn via_band_side_routes_clean() {
    let r = route(&[], &[]);
    assert!(r.connections.iter().all(|c| c.status == "routed"), "{}", summary(&r));
    assert_eq!(vias(&r).len(), 1, "{}", summary(&r));
    assert_eq!(violations(&r), 0, "{}", summary(&r));
}

/// No via without its wire (draw-loss-shorts r5 invariant line).
fn no_orphan_vias(r: &RouteResult) {
    assert!(!r.warnings.iter().any(|w| w.contains("vias left in the copper without their wire drawn")), "{:?}", r.warnings);
}

/// The never-drop line naming the forced wires (FF-2), if any.
fn forced_line(r: &RouteResult) -> Option<&String> {
    r.warnings.iter().find(|w| w.starts_with("never drop, forced wires: "))
}

/// FF-2: A's drawing fails in the main pass (hook), before S and Q are drawn; its via goes with it.
/// Never drop places its via once more and draws it once, by force: every connection routed, A
/// named in the forced-wires line with its violation count, no via left without its wire.
#[test]
fn a_failed_wire_is_drawn_once_by_never_drop() {
    let r = route(&[], &["fail via wire in main pass"]);
    assert!(r.connections.iter().all(|c| c.status == "routed"), "{}", summary(&r));
    let line = forced_line(&r).unwrap_or_else(|| panic!("no forced-wires line: {}", summary(&r)));
    let a = r.connections.iter().find(|c| c.vias > 0).unwrap_or_else(|| panic!("the via wire: {}", summary(&r)));
    assert!(line.contains(&format!("{} violations", a.violations)) && line.matches(" violations").count() == 1, "{line}\n{}", summary(&r));
    no_orphan_vias(&r);
}

/// keep-legal-vias (root-causes 2026-12-05 action 8; the qm ADV_CEC via of the det s0 run, the class of
/// ho-via-point's MAX_SCLK: phase 1 placed the via legally at the plan's site, the wire's drawing failed,
/// and never drop placed it afresh after the other wires were drawn, at another site with violations).
/// With a 0.4/0.2 mm via besides the class via, phase 1 puts A's via at the plan's site in the small
/// size; A's drawing fails in the main pass (hook). Never drop draws A on that via: no forced or
/// searched via, A's via where the clean route has it, no violation. Main: never drop's search moved
/// the via to (6.64, 3.98) and A was drawn with 2 violations.
#[test]
fn a_failed_wire_keeps_its_legal_via() {
    let m = model(true);
    let clean = route_on(&m, &[], &[]);
    assert_eq!((vias(&clean).len(), violations(&clean)), (1, 0), "{}", summary(&clean));
    let r = route_on(&m, &[], &["fail via wire in main pass"]);
    let c = r.counters.as_ref().expect("topological core fills counters").vias.clone();
    assert!(forced_line(&r).is_some_and(|l| l.contains("A (")), "A went through never drop: {}", summary(&r));
    assert_eq!((c.forced, c.searched), (0, 0), "{c:?} {}", summary(&r));
    assert_eq!(vias(&r), vias(&clean), "{}", summary(&r));
    assert_eq!(violations(&r), 0, "{}", summary(&r));
    no_orphan_vias(&r);
}

/// keep-legal-vias, the test hook's failure path ("fail wire drawing", once: the first wire of the
/// main pass, A by the default order): as [`a_failed_wire_keeps_its_legal_via`], A keeps its via at
/// the plan's site through the failed drawing and never drop draws it there.
#[test]
fn a_wire_the_hook_fails_keeps_its_legal_via() {
    let m = model(true);
    let clean = route_on(&m, &[], &[]);
    let once = std::sync::atomic::AtomicBool::new(false);
    let mut val = serde_json::to_value(Options::default()).unwrap();
    val["via_site_price"] = serde_json::json!("graded");
    val["via_disc_height"] = serde_json::json!(true);
    let o = Options::from_value(val).unwrap();
    let mut ctl = RunControl::new();
    ctl.set_test_hook(move |pt| pt == "fail wire drawing" && !once.swap(true, std::sync::atomic::Ordering::SeqCst));
    let r = topor_engine::route::route_with(&m, &o, &ctl);
    let c = r.counters.as_ref().expect("topological core fills counters").vias.clone();
    assert!(forced_line(&r).is_some_and(|l| l.starts_with("never drop, forced wires: A (") && !l.contains("; ")), "A alone went through never drop: {}", summary(&r));
    assert_eq!((c.forced, c.searched), (0, 0), "{c:?} {}", summary(&r));
    assert_eq!(vias(&r), vias(&clean), "{}", summary(&r));
    no_orphan_vias(&r);
}

/// r5: the limit passes while the main pass draws its first wire (the draw order reversed, so the
/// via wire A comes last): the wires it cuts before their drawing lose their placed vias with them
/// (no via without its wire).
#[test]
fn vias_of_wires_the_limit_cuts_before_drawing_are_released() {
    let path = format!("{}/tests/fixtures/drcpat/model-via_band_side.json", env!("CARGO_MANIFEST_DIR"));
    let m = BoardModel::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let mut val = serde_json::to_value(Options::default()).unwrap();
    val["via_site_price"] = serde_json::json!("graded");
    val["via_disc_height"] = serde_json::json!(true);
    val["timeout_mode"] = serde_json::json!("hard");
    // the limit counts the final drawing too (the default "optimizing" keeps it off the clock)
    val["timeout_scope"] = serde_json::json!("all");
    val["topo_rounds"] = serde_json::json!(1);
    val["runs"] = serde_json::json!(1);
    let o = Options::from_value(val).unwrap();
    let mut ctl = RunControl::new();
    ctl.limit.init(o.wall_clock_s);
    let l2 = ctl.limit.clone();
    let once = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    ctl.set_test_hook(move |p| {
        if p == "reverse draw order" {
            // the via wire A (drawn first by the default order) is drawn last
            return true;
        }
        if p == "fail wire drawing" && !once.swap(true, std::sync::atomic::Ordering::SeqCst) {
            l2.reach();
            std::thread::sleep(std::time::Duration::from_millis(1200));
        }
        false
    });
    let r = topor_engine::route::route_with(&m, &o, &ctl);
    assert!(r.connections.iter().any(|c| c.status != "routed"), "the limit cut some wire: {}", summary(&r));
    assert!(vias(&r).is_empty(), "the via wire was cut: {}", summary(&r));
    no_orphan_vias(&r);
}

/// FF-2: a wire whose every drawing fails (hook), in never drop too, stays unrouted with its vias
/// released (no via is left in the copper without its wire) and is not named as forced.
#[test]
fn a_wire_never_drop_cannot_draw_stays_unrouted_without_vias() {
    let r = route(&[], &["fail via wire"]);
    assert!(r.connections.iter().any(|c| c.status != "routed"), "{}", summary(&r));
    assert!(vias(&r).is_empty(), "{}", summary(&r));
    assert!(forced_line(&r).is_none(), "{}", summary(&r));
    no_orphan_vias(&r);
}

/// The limit passes before never drop reaches the failed wire: it stays unrouted, its vias went
/// with its failed drawing (no via without its wire).
#[test]
fn a_failed_wire_stays_unrouted_when_never_drop_is_cut() {
    let path = format!("{}/tests/fixtures/drcpat/model-via_band_side.json", env!("CARGO_MANIFEST_DIR"));
    let m = BoardModel::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let mut val = serde_json::to_value(Options::default()).unwrap();
    val["via_site_price"] = serde_json::json!("graded");
    val["via_disc_height"] = serde_json::json!(true);
    val["timeout_mode"] = serde_json::json!("hard");
    // as topo_m2_draw_once's cut test: the limit counts the final drawing too (the default
    // "optimizing" keeps it off the clock), one loop cycle
    val["timeout_scope"] = serde_json::json!("all");
    val["topo_rounds"] = serde_json::json!(1);
    val["runs"] = serde_json::json!(1);
    let o = Options::from_value(val).unwrap();
    let mut ctl = RunControl::new();
    ctl.limit.init(o.wall_clock_s);
    let l2 = ctl.limit.clone();
    ctl.set_test_hook(move |p| match p {
        "fail via wire in main pass" => true,
        "never drop" => {
            l2.reach();
            // a step is cut only past its 1 s floor (core.rs `floor`)
            std::thread::sleep(std::time::Duration::from_millis(1200));
            false
        }
        _ => false,
    });
    let r = topor_engine::route::route_with(&m, &o, &ctl);
    assert!(r.connections.iter().any(|c| c.status != "routed"), "{}", summary(&r));
    assert!(vias(&r).is_empty(), "{}", summary(&r));
    no_orphan_vias(&r);
}


