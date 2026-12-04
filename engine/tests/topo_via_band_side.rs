//! draw-loss-shorts (docs/dev/design/via-band-side.md): a via keeps the plan's side of every
//! track, and a failed wire keeps its vias.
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
    let path = format!("{}/tests/fixtures/drcpat/model-via_band_side.json", env!("CARGO_MANIFEST_DIR"));
    let m = BoardModel::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let mut val = serde_json::to_value(Options::default()).unwrap();
    val["via_site_price"] = serde_json::json!("graded");
    val["via_disc_height"] = serde_json::json!(true); // the plugin's "auto" with site_price = "graded"
    for (k, v) in extra {
        val[*k] = v.clone();
    }
    let o: Options = serde_json::from_value(val).unwrap();
    let mut ctl = RunControl::new();
    ctl.set_test_hook(move |pt| hooks.contains(&pt));
    topor_engine::route::route_with(&m, &o, &ctl)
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
    format!("vias {:?}; {conns:?}; warnings {:?}", vias(r), r.warnings.iter().filter(|w| w.contains("never drop") || w.contains("kept failed vias")).collect::<Vec<_>>())
}

#[test]
fn keep_failed_vias_is_the_default() {
    assert!(Options::default().keep_failed_vias);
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

/// D: A's drawing fails in the main pass (hook), before S and Q are drawn. Its via stays reserved,
/// S and Q are drawn round it, and never drop places A's via again, legal sites first (r5): the
/// reserved site is free again and legal, so the copper is the clean answer, the via where the
/// hook-free run has it.
#[test]
fn a_failed_wire_keeps_its_via_for_never_drop() {
    let clean = route(&[], &[]);
    let r = route(&[], &["fail via wire in main pass"]);
    let line = r.warnings.iter().find(|w| w.contains("kept failed vias")).unwrap_or_else(|| panic!("no kept-vias line: {}", summary(&r)));
    assert!(line.contains("never drop placed 1 again on a legal site, redrew 0 on the kept vias"), "{line}");
    assert!(line.contains("left 0 undrawn"), "{line}");
    assert!(r.connections.iter().all(|c| c.status == "routed"), "{}", summary(&r));
    assert_eq!(vias(&r), vias(&clean), "{}", summary(&r));
    assert_eq!(violations(&r), 0, "{}", summary(&r));
    no_orphan_vias(&r);
}

/// r8 (costly not failed): never drop draws on both via sets and keeps the cheaper drawing. The
/// fresh placement is legal and first by the via keys, but its drawing crosses drawn copper (hook:
/// one short more), so A is redrawn on its kept via (legal), the clean answer.
#[test]
fn never_drop_draws_on_the_via_set_whose_drawing_is_cheaper() {
    let clean = route(&[], &[]);
    let r = route(&[], &["fail via wire in main pass", "never drop: the fresh drawing crosses drawn copper"]);
    let line = r.warnings.iter().find(|w| w.contains("kept failed vias")).unwrap_or_else(|| panic!("no kept-vias line: {}", summary(&r)));
    assert!(line.contains("never drop placed 0 again on a legal site, redrew 1 on the kept vias"), "{line}");
    assert!(r.connections.iter().all(|c| c.status == "routed"), "{}", summary(&r));
    assert_eq!(vias(&r), vias(&clean), "{}", summary(&r));
    assert_eq!(violations(&r), 0, "{}", summary(&r));
    no_orphan_vias(&r);
}

/// D (r5): where never drop's fresh placement has no site (hook), the kept vias are the fallback:
/// A is redrawn on its kept via (legal: S and Q were drawn round it), the clean answer again.
#[test]
fn kept_vias_are_the_fallback_without_a_fresh_site() {
    let clean = route(&[], &[]);
    let r = route(&[], &["fail via wire in main pass", "never drop: no fresh via site"]);
    let line = r.warnings.iter().find(|w| w.contains("kept failed vias")).unwrap_or_else(|| panic!("no kept-vias line: {}", summary(&r)));
    assert!(line.contains("never drop placed 0 again on a legal site, redrew 1 on the kept vias"), "{line}");
    assert!(r.connections.iter().all(|c| c.status == "routed"), "{}", summary(&r));
    assert_eq!(vias(&r), vias(&clean), "{}", summary(&r));
    assert_eq!(violations(&r), 0, "{}", summary(&r));
    no_orphan_vias(&r);
}

/// D (r5): where never drop's fresh placement has to force its via (hook: it counts a clearance
/// deficit) and the kept via is legal, the kept via is cheaper and wins: A is redrawn on it, the
/// clean answer, with no violation (the fresh placement's forced deficit went with it).
#[test]
fn kept_vias_win_over_a_forced_fresh_via() {
    let clean = route(&[], &[]);
    let r = route(&[], &["fail via wire in main pass", "never drop: fresh via forced"]);
    let line = r.warnings.iter().find(|w| w.contains("kept failed vias")).unwrap_or_else(|| panic!("no kept-vias line: {}", summary(&r)));
    assert!(line.contains("never drop placed 0 again on a legal site, redrew 1 on the kept vias"), "{line}");
    assert_eq!(vias(&r), vias(&clean), "{}", summary(&r));
    assert_eq!(violations(&r), 0, "{}", summary(&r));
    no_orphan_vias(&r);
}

/// r9 (verifier mutant H7): where never drop's two trial drawings cost the same (hook), the via
/// keys' order stands: the forced fresh via (hook) loses to the legal kept via, as without the
/// trial drawings.
#[test]
fn a_tie_of_the_trial_drawings_keeps_the_via_order() {
    let clean = route(&[], &[]);
    let r = route(&[], &["fail via wire in main pass", "never drop: fresh via forced", "never drop: the probe drawings tie"]);
    let line = r.warnings.iter().find(|w| w.contains("kept failed vias")).unwrap_or_else(|| panic!("no kept-vias line: {}", summary(&r)));
    assert!(line.contains("never drop placed 0 again on a legal site, redrew 1 on the kept vias"), "{line}");
    assert_eq!(vias(&r), vias(&clean), "{}", summary(&r));
    no_orphan_vias(&r);
}

/// D (r6, lead 2026-11-28: reserve planned room, never a free reuse): the same forced fresh via,
/// but the kept via sits 0.1 mm deep in an undrawn wire's planned room (hook): that counts as a
/// short, the forced fresh via's clearance deficit does not, so the fresh placement wins and the
/// kept via is not reused.
#[test]
fn kept_vias_in_planned_room_lose_to_a_forced_fresh_via() {
    let r = route(&[], &["fail via wire in main pass", "never drop: fresh via forced", "never drop: kept vias take planned room"]);
    let line = r.warnings.iter().find(|w| w.contains("kept failed vias")).unwrap_or_else(|| panic!("no kept-vias line: {}", summary(&r)));
    assert!(line.contains("never drop placed 1 again on a legal site, redrew 0 on the kept vias"), "{line}");
    assert!(r.connections.iter().all(|c| c.status == "routed"), "{}", summary(&r));
    no_orphan_vias(&r);
}

/// D (r7, lead 2026-11-28: reserve planned room, adapt on conflict): A fails in the main pass
/// (hook) and keeps its via; the next wire's first drawing beside it fails too (hook). The kept via
/// steps aside, that wire is drawn again without it, and the via comes back where the new copper
/// leaves it legal (S and Q bend round it in the plan): the copper is the clean answer, every
/// connection routed, no via left without its wire.
#[test]
fn kept_vias_step_aside_for_a_failed_later_wire() {
    let clean = route(&[], &[]);
    let r = route(&[], &["fail via wire in main pass", "main pass: a wire beside kept vias fails once"]);
    let line = r.warnings.iter().find(|w| w.contains("kept failed vias")).unwrap_or_else(|| panic!("no kept-vias line: {}", summary(&r)));
    assert!(r.connections.iter().all(|c| c.status == "routed"), "{}", summary(&r));
    assert_eq!(vias(&r), vias(&clean), "{}", summary(&r));
    assert_eq!(violations(&r), 0, "{}", summary(&r));
    assert!(line.contains("never drop placed 1 again on a legal site") && line.contains("; 0 more gave"), "{line}");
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
    let o: Options = serde_json::from_value(val).unwrap();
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

/// D: a wire whose redraw fails on a fresh placement and on its kept vias too (hook: every drawing
/// of a via wire fails) has both released (verifier r1 mutant D3): no via is left in the copper
/// without its wire.
#[test]
fn kept_vias_of_a_wire_never_drawn_are_released() {
    let r = route(&[], &["fail via wire"]);
    let line = r.warnings.iter().find(|w| w.contains("kept failed vias")).unwrap_or_else(|| panic!("no kept-vias line: {}", summary(&r)));
    assert!(line.contains("never drop placed 0 again on a legal site, redrew 0 on the kept vias (no legal site, the kept vias cheaper) and left 1 undrawn"), "{line}");
    assert!(r.connections.iter().any(|c| c.status != "routed"), "{}", summary(&r));
    assert!(vias(&r).is_empty(), "{}", summary(&r));
    no_orphan_vias(&r);
}

/// D (verifier r1 mutant D2): the limit passes before never drop reaches the failed wire: its
/// kept vias are released all the same (no via without its wire), and the line counts it. r7: in
/// this setup a later wire's drawing fails beside A's kept via, so the
/// via steps aside for it and gives its room up (counted as such) before the cut.
#[test]
fn kept_vias_are_released_when_never_drop_is_cut() {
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
    let o: Options = serde_json::from_value(val).unwrap();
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
    let line = r.warnings.iter().find(|w| w.contains("kept failed vias")).unwrap_or_else(|| panic!("no kept-vias line: {}", summary(&r)));
    assert!(line.contains("never drop placed 0 again on a legal site, redrew 0 on the kept vias (no legal site, the kept vias cheaper) and left 0 undrawn (their kept vias released); 1 more gave"), "{line}");
    assert!(vias(&r).is_empty(), "{}", summary(&r));
    no_orphan_vias(&r);
}
