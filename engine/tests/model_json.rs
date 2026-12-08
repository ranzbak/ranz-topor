use topor_engine::check::Checker;
use topor_engine::model::{BoardModel, Item, Options, PadRef, PadShape, Scope};

const MIN_MODEL: &str = r#"{
  "units": "nm", "board": "t",
  "layers": [ { "id": 0, "name": "F.Cu", "kind": "signal", "routable": true },
              { "id": 2, "name": "B.Cu", "kind": "signal", "routable": true } ],
  "nets": [ { "code": 1, "name": "+5V" } ],
  "pads": [ { "uuid": "p1", "ref": "U1", "number": "1", "net": 1, "attr": "pth",
              "center": [1000000, 2000000], "rotation_deg": 0.0, "layers": [0, 2],
              "shapes": { "0": { "kind": "circle", "d": 1600000 } },
              "drill": { "w": 800000, "h": 800000 }, "local_clearance": null, "net_tie_group": null } ],
  "kept": [ { "uuid": "k1", "net": 1, "layer": 0, "width": 250000,
              "prim": { "kind": "seg", "a": [0, 0], "b": [5000000, 0] }, "locked": true } ],
  "rules": {}
}"#;

fn circle_model(extra: &str, rules: &str) -> BoardModel {
    let s = format!(
        r#"{{ "layers": [ {{ "id": 0 }} ],
        "pads": [ {{ "uuid": "p", "ref": "U1", "number": "3", "net": 2, "center": [0, 0],
                    "layers": [0], "shapes": {{ "0": {{ "kind": "circle", "d": 1600000 }} }}
                    {extra} }} ],
        "rules": {rules} }}"#
    );
    BoardModel::from_json(&s).unwrap()
}

fn seg_item(net: i32, y: i64, w: i64) -> Item {
    serde_json::from_str(&format!(
        r#"{{ "net": {net}, "layer": 0, "width": {w},
             "prim": {{ "kind": "seg", "a": [-3000000, {y}], "b": [3000000, {y}] }}, "group": null }}"#
    ))
    .unwrap()
}

#[test]
fn model_roundtrip_minimal() {
    let m = BoardModel::from_json(MIN_MODEL).unwrap();
    assert_eq!(m.pads[0].shapes[&0], PadShape::Circle { d: 1_600_000 });
    assert_eq!(m.pads[0].center.x, 1_000_000);
    assert_eq!(m.pads[0].center.y, -2_000_000); // negated: math frame
    assert_eq!(m.kept.len(), 1);
    assert_eq!(m.rules.default.clearance, 200_000);
}

#[test]
fn model_with_slotted_hole_parses() {
    let m = BoardModel::from_json(
        r#"{ "holes": [ { "at": [10, 20], "d": 1000000, "kind": "pth", "slot": [1000000, 2000000] },
                         { "at": [1, 2], "d": 3200000, "kind": "npth" } ] }"#,
    )
    .unwrap();
    assert_eq!(m.holes[0].slot, Some([1_000_000, 2_000_000]));
    assert_eq!(m.holes[0].at.y, -20);
    assert_eq!(m.holes[1].slot, None);
}

#[test]
fn options_defaults() {
    let o = Options::from_json("{}").unwrap();
    assert_eq!(o.margin_nm, 0);
    assert_eq!(o.wall_clock_s, 600.0);
    assert!(o.scope.is_whole_board());
    // Options of the classic router removed in the CL cleanup are ignored with a warning, never an error.
    let old = Options::from_json(
        r#"{ "partial_routes": true, "rip_pass": true, "relax_iter_cap": 9,
             "expert": { "hist_fail": 2.0 }, "via_cost_nm": 1 }"#,
    )
    .unwrap();
    assert_eq!(old.load_warnings.len(), 5, "{:?}", old.load_warnings);
    assert_eq!(Options { load_warnings: Vec::new(), ..old }, o);
}

/// OP-8: every choice option, with every value it takes (the default first). Each value parses and
/// writes back as itself; the default is `Options::default()`'s.
const CHOICES: &[(&str, &[&str])] = &[
    ("timeout_mode", &["soft", "hard"]),
    ("timeout_scope", &["optimizing", "all"]),
    ("dangling_ends", &["continue", "fixed", "drop"]),
    ("plane_signals", &["costly", "forbidden"]),
    ("stitch_lattice", &["staggered", "straight"]),
    ("plane_share_vias", &["outside_bga", "never", "always"]),
    ("net_tree", &["free", "fixed"]),
    ("search_length", &["taut", "even"]),
    ("restart", &["hybrid", "periodic", "stall", "off"]),
    ("loop_judge", &["local", "global"]),
    ("crossing_vias", &["crossing", "via"]),
    ("objective", &["length_vias", "area"]),
    ("pick", &["best", "errors", "shortest", "vias", "errors_weighted", "errors_vias_length"]),
    ("via_site_window", &["farthest", "taut"]),
    ("draw_style", &["octilinear", "smooth"]),
    ("any_angle", &["costly", "forbidden"]),
    ("acute", &["costly", "forbidden"]),
    ("realise", &["erbs", "sequential"]),
    ("erbs_conflict_keep", &["tier", "count"]),
    ("octi_order", &["sweep", "bends"]),
    ("via_relocate_cost", &["graded", "maximin"]),
    ("grid_snap", &["off", "fallback", "prefer"]),
    ("mixed_clearance", &["conservative", "pairwise"]),
    ("via_site_price", &["off", "graded"]),
    ("stop_after", &["", "plan"]),
    ("via_size", &["net_class", "board_min"]),
    ("plane_fanout", &["auto", "all", "at_risk", "never"]),
];

#[test]
fn every_choice_value_round_trips_and_the_first_is_the_default() {
    let d = serde_json::to_value(Options::default()).unwrap();
    let mut strings: Vec<&str> = d.as_object().unwrap().iter().filter(|(_, v)| v.is_string()).map(|(k, _)| k.as_str()).collect();
    strings.retain(|k| !["cut_report", "timeout_overrun_s", "threads", "refine_lanes", "draw_lanes"].contains(k));
    let listed: Vec<&str> = CHOICES.iter().map(|c| c.0).collect();
    strings.sort();
    let mut sorted = listed.clone();
    sorted.sort();
    assert_eq!(strings, sorted, "every choice option of Options is listed here");
    for (field, values) in CHOICES {
        assert_eq!(d[field], values[0], "{field}: the default");
        for v in *values {
            let o = Options::from_json(&format!(r#"{{"{field}": "{v}"}}"#)).unwrap_or_else(|e| panic!("{field} = {v:?}: {e}"));
            assert_eq!(serde_json::to_value(&o).unwrap()[field], *v, "{field} = {v:?} writes back as itself");
        }
    }
}

/// OP-8 (fail fast): a typo in any choice option is a loud error at load, never a silent arm
/// (before, `{"restart": "Stall"}` ran the hybrid restart and `{"via_site_window": "taut "}` the
/// farthest window).
#[test]
fn a_typo_in_any_choice_option_is_an_error_at_load() {
    for (field, values) in CHOICES {
        for bad in [format!("{}x", values[1]), values[1].to_uppercase(), format!(" {}", values[1]), "1".to_string()] {
            let e = Options::from_json(&format!(r#"{{"{field}": "{bad}"}}"#)).expect_err(&format!("{field} = {bad:?} must not parse"));
            assert!(e.starts_with("options json: unknown variant") && e.contains(&format!("`{bad}`")), "{field} = {bad:?}: {e}");
        }
        let e = Options::from_json(&format!(r#"{{"{field}": 1}}"#)).expect_err(&format!("{field} = 1 must not parse"));
        assert!(e.starts_with("options json: ") && e.contains("line 1"), "{field} = 1: {e}");
    }
}

/// User 2026-12-04 ("spelling should be corrected"): an unknown key is an error at load naming
/// its table and the closest known key; a key removed on purpose is ignored with a warning.
#[test]
fn an_unknown_key_is_an_error_with_the_closest_known_key() {
    for (json, want) in [
        (r#"{"wall_clock": 60}"#, "unknown key `wall_clock` at the top level; did you mean `wall_clock_s`?"),
        (r#"{"test": {"skip_self_chek": true}}"#, "unknown key `skip_self_chek` in `test`; did you mean `skip_self_check`?"),
        (r#"{"scope": {"net": ["GND"]}}"#, "unknown key `net` in `scope`; did you mean `nets`?"),
        (r#"{"factors": {"weights": {}}}"#, "unknown key `weights` in `factors`; did you mean `weight`?"),
    ] {
        assert_eq!(Options::from_json(json).expect_err(json), format!("options json: {want}"));
    }
    // the same check for a JSON value (test helpers, examples: Options::from_value) ...
    let e = Options::from_value(serde_json::json!({"rounds": 1})).expect_err("rounds");
    assert!(e.starts_with("options json: unknown key `rounds` at the top level; did you mean"), "{e}");
    // ... and the [factors] names and values are load errors too, never a default
    for (json, want) in [
        (r#"{"factors": {"weight": {"crosing": 1.0}}}"#, r#"[factors] weight: unknown factor "crosing"; did you mean "crossing"?"#),
        (r#"{"factors": {"scope": {"via": "tier1"}}}"#, r#"[factors] scope via: "tier1" must be "all" or "tier:N""#),
        (r#"{"factors": {"report": {"via": "loud"}}}"#, r#"[factors] report via: "loud" must be off, info or warning"#),
        (r#"{"factors": {"weight": {"via": -2.0}}}"#, r#"[factors] weight via: -2 must be a number >= 0"#),
    ] {
        assert_eq!(Options::from_json(json).expect_err(json), format!("options json: {want}"));
        assert_eq!(Options::from_value(serde_json::from_str(json).unwrap()).expect_err(json), format!("options json: {want}"));
    }
    // a removed key (here a test switch CH-15b moved into `test`): ignored, with a warning
    let o = Options::from_json(r#"{"skip_self_check": true, "rip_pass": 3, "runs": 2, "scope": {"unrouted_only": true}}"#).expect("removed keys load");
    assert!(!o.test.skip_self_check && o.runs == 2);
    assert_eq!(
        o.load_warnings,
        ["options: `rip_pass` was removed; ignored", "options: `skip_self_check` was removed (now `test.skip_self_check`); ignored", "options: `scope.unrouted_only` was removed; ignored"]
    );
    // ... and the route names them in its warnings
    let m = BoardModel::from_json(MIN_MODEL).unwrap();
    let r = topor_engine::route::route(&m, &o);
    assert!(o.load_warnings.iter().all(|w| r.warnings.contains(w)), "{:?}", r.warnings);
    // every key the engine writes loads (and no removed key is a live one)
    let d = serde_json::to_value(Options::default()).unwrap();
    assert!(Options::from_json(&d.to_string()).is_ok_and(|o| o.load_warnings.is_empty()));
    assert!(topor_engine::model::REMOVED_KEYS.iter().all(|k| d.pointer(&format!("/{}", k.replace('.', "/"))).is_none()));
}

#[test]
fn scope_pad_ref_parses() {
    let o = Options::from_json(
        r#"{"scope":{"pads":["U1.3","J2.7"],"footprints":["R5"]}}"#,
    )
    .unwrap();
    assert_eq!(
        o.scope.pads[0],
        PadRef {
            ref_: "U1".into(),
            number: "3".into()
        }
    );
    assert!(!o.scope.is_whole_board());
    let m = BoardModel::from_json(MIN_MODEL).unwrap();
    let mut pad = m.pads[0].clone();
    pad.number = "3".into();
    assert!(o.scope.selects_pad(&pad));
    pad.number = "4".into();
    assert!(!o.scope.selects_pad(&pad));
    pad.ref_ = "R5".into();
    assert!(o.scope.selects_pad(&pad));
    assert!(Scope::default().selects_pad(&pad));
    assert!(Options::from_json(r#"{"scope":{"pads":["U1"]}}"#).is_err());
}

#[test]
fn required_clearance_uses_local_override() {
    let m = circle_model(
        r#", "local_clearance": 300000"#,
        r#"{ "default": { "clearance": 200000 } }"#,
    );
    assert_eq!(m.required_clearance(1, &m.pads[0]), 300_000.0);
    let m = circle_model("", r#"{ "default": { "clearance": 200000 } }"#);
    assert_eq!(m.required_clearance(1, &m.pads[0]), 200_000.0);
}

// Pad radius 800 000, track half width 125 000, clearance 200 000 + margin 5 000:
// centreline distance 1 130 000 is exactly the requirement.
#[test]
fn checker_flags_gap_below_required() {
    let m = circle_model("", "{}");
    let c = Checker::new(&m, &Options::default());
    // Default margin 0: the requirement is the clearance itself (200 000 nm).
    let rep = c.check_items(&[seg_item(1, 1_125_000 - 10, 250_000)]);
    assert_eq!(rep.checked, 1);
    assert_eq!(rep.violations.len(), 1);
    let v = &rep.violations[0];
    assert_eq!(v.against, "pad:U1:3");
    assert_eq!((v.gap, v.required), (199_990, 200_000));
    let rep = c.check_items(&[seg_item(1, 1_125_000 + 20, 250_000)]);
    assert!(rep.violations.is_empty());
}

/// D1: with the default margin (0) a track at exactly the clearance passes the Checker (KiCad's
/// DRC accepts copper at exactly the clearance); 1 nm closer is a violation. A margin set by the
/// user still adds to the requirement.
#[test]
fn checker_accepts_a_track_at_exactly_the_clearance() {
    let m = circle_model("", "{}");
    let c = Checker::new(&m, &Options::default());
    // Pad radius 800 000 + clearance 200 000 + half width 125 000 = 1 125 000.
    let exact = c.check_items(&[seg_item(1, 1_125_000, 250_000)]);
    assert!(exact.violations.is_empty(), "{:?}", exact.violations);
    // 1 nm short passes (check::CHECK_TOL_NM, float rounding); 2 nm short is a violation.
    assert!(c.check_items(&[seg_item(1, 1_125_000 - 1, 250_000)]).violations.is_empty());
    let closer = c.check_items(&[seg_item(1, 1_125_000 - 2, 250_000)]);
    assert_eq!(closer.violations.len(), 1);
    assert_eq!((closer.violations[0].gap, closer.violations[0].required), (199_998, 200_000));
    let c5 = Checker::new(&m, &Options { margin_nm: 5_000, ..Options::default() });
    assert_eq!(c5.check_items(&[seg_item(1, 1_125_000, 250_000)]).violations.len(), 1);
}

#[test]
fn checker_same_net_pad_is_not_obstacle() {
    let m = circle_model("", "{}");
    let c = Checker::new(&m, &Options::default());
    assert!(c
        .check_items(&[seg_item(2, 0, 250_000)])
        .violations
        .is_empty());
    assert_eq!(
        c.check_items(&[seg_item(1, 0, 250_000)]).violations.len(),
        1
    );
}

#[test]
fn checker_net_tie_internal_copper_skipped_for_tie_nets() {
    let m = BoardModel::from_json(
        r#"{ "layers": [ { "id": 0 } ],
             "copper_shapes": [ { "uuid": "s", "net": 0, "layer": 0, "owner_ref": "TP1",
                 "poly": [[0,0],[1000000,0],[1000000,1000000],[0,1000000]] } ],
             "net_ties": [ { "ref": "TP1", "groups": [["1","2"]], "nets": [[1, 2]] } ] }"#,
    )
    .unwrap();
    let c = Checker::new(&m, &Options::default());
    let item = |net| {
        serde_json::from_str::<Item>(&format!(
            r#"{{ "net": {net}, "layer": 0, "width": 200000,
                 "prim": {{ "kind": "seg", "a": [-1000000, 500000], "b": [500000, -100000] }} }}"#
        ))
        .unwrap()
    };
    assert!(c.check_items(&[item(1)]).violations.is_empty());
    assert!(c.check_items(&[item(2)]).violations.is_empty());
    assert!(!c.check_items(&[item(3)]).violations.is_empty());
}

#[test]
fn checker_checks_earlier_items_and_holes_and_edge() {
    let m = BoardModel::from_json(
        r#"{ "layers": [ { "id": 0 } ],
             "holes": [ { "at": [0, 0], "d": 3200000, "kind": "npth" } ],
             "outline": [ { "kind": "seg", "a": [-9000000, 9000000], "b": [9000000, 9000000] } ] }"#,
    )
    .unwrap();
    let c = Checker::new(&m, &Options::default());
    // Item 1 runs 0.3 mm beside item 0 (same layer, different nets, 0.2 mm width).
    let a = seg_item(1, 5_000_000, 200_000);
    let b = seg_item(2, 5_300_000, 200_000); // gap 100 000 < 205 000
    let rep = c.check_items(&[a, b]);
    assert!(rep
        .violations
        .iter()
        .any(|v| v.against == "item:0" && v.item == 1));
    // Hole edge at 1.6 mm; track at y=1.7 mm w=0.2 -> gap 0 < 250 000 + 5 000.
    let rep = c.check_items(&[seg_item(1, 1_700_000, 200_000)]);
    assert!(rep
        .violations
        .iter()
        .any(|v| v.against.starts_with("hole:")));
    // Edge at y = 9 mm (KiCad frame): track 0.3 mm away < 0.5 mm + margin.
    let rep = c.check_items(&[seg_item(1, 8_600_000, 200_000)]);
    assert!(rep.violations.iter().any(|v| v.against == "edge"));
}

#[test]
fn checker_flags_via_item() {
    let m = circle_model("", "{}");
    let c = Checker::new(&m, &Options::default());
    let via: Item = serde_json::from_str(
        r#"{ "kind": "via", "net": 1, "at": [0, 1290000], "d": 600000, "drill": 300000,
             "layers": [0, 2], "group": null }"#,
    )
    .unwrap();
    let rep = c.check_items(&[via]);
    // 1.29 - 0.8 - 0.3 = 0.19 mm gap < 0.2 (margin 0)
    assert_eq!(rep.violations.len(), 1);
    assert_eq!(rep.violations[0].gap, 190_000);
}

#[test]
fn checker_uses_grid_not_all_pairs() {
    let mut kept = String::new();
    for i in 0..10_000 {
        if i > 0 {
            kept.push(',');
        }
        let x = 100_000_000 + (i % 100) * 2_000_000;
        let y = 100_000_000 + (i / 100) * 2_000_000;
        kept.push_str(&format!(
            r#"{{ "uuid": "k{i}", "net": 1, "layer": 0, "width": 200000,
                 "prim": {{ "kind": "seg", "a": [{x}, {y}], "b": [{}, {y}] }} }}"#,
            x + 1_000_000
        ));
    }
    let m = BoardModel::from_json(&format!(
        r#"{{ "layers": [ {{ "id": 0 }} ], "kept": [{kept}] }}"#
    ))
    .unwrap();
    let c = Checker::new(&m, &Options::default());
    let rep = c.check_items(&[seg_item(2, 0, 200_000)]);
    assert!(
        rep.candidates_visited <= 100,
        "visited {}",
        rep.candidates_visited
    );
    assert!(rep.violations.is_empty());
}

// ---- fix round 1: containment in foreign copper, keepouts, via drill ----

fn tr(net: i32, layer: u32, a: [i64; 2], b: [i64; 2], w: i64) -> Item {
    serde_json::from_str(&format!(
        r#"{{ "net": {net}, "layer": {layer}, "width": {w},
             "prim": {{ "kind": "seg", "a": [{}, {}], "b": [{}, {}] }} }}"#,
        a[0], a[1], b[0], b[1]
    ))
    .unwrap()
}

const SQ: &str = "[[0,0],[10000000,0],[10000000,10000000],[0,10000000]]";

#[test]
fn checker_item_inside_foreign_shape_flagged() {
    let m = BoardModel::from_json(&format!(
        r#"{{ "layers": [ {{ "id": 0 }} ],
             "copper_shapes": [ {{ "uuid": "s", "net": 1, "layer": 0, "poly": {SQ} }} ] }}"#
    ))
    .unwrap();
    let c = Checker::new(&m, &Options::default());
    let inside = |net| {
        tr(
            net,
            0,
            [4_000_000, 5_000_000],
            [6_000_000, 5_000_000],
            200_000,
        )
    };
    let rep = c.check_items(&[inside(2)]);
    assert_eq!(rep.violations.len(), 1);
    assert_eq!(rep.violations[0].against, "shape:s");
    assert_eq!(rep.violations[0].gap, 0);
    assert!(c.check_items(&[inside(1)]).violations.is_empty());
}

fn keepout_model() -> BoardModel {
    BoardModel::from_json(&format!(
        r#"{{ "layers": [ {{ "id": 0 }}, {{ "id": 2 }} ],
             "keepouts": [ {{ "name": "ko", "layers": [0], "poly": {SQ},
                              "no_tracks": true, "no_vias": true }} ] }}"#
    ))
    .unwrap()
}

#[test]
fn checker_keepout_tracks() {
    let c = Checker::new(&keepout_model(), &Options::default());
    let inside = tr(
        1,
        0,
        [4_000_000, 5_000_000],
        [6_000_000, 5_000_000],
        200_000,
    );
    let rep = c.check_items(&[inside]);
    assert_eq!(rep.violations.len(), 1);
    assert_eq!(rep.violations[0].against, "keepout:ko");
    let crossing = tr(
        1,
        0,
        [-5_000_000, 5_000_000],
        [5_000_000, 5_000_000],
        200_000,
    );
    assert_eq!(c.check_items(&[crossing]).violations.len(), 1);
    let outside = tr(
        1,
        0,
        [-5_000_000, -3_000_000],
        [15_000_000, -3_000_000],
        200_000,
    );
    assert!(c.check_items(&[outside]).violations.is_empty());
    // layer 2 is not covered
    let other = tr(
        1,
        2,
        [4_000_000, 5_000_000],
        [6_000_000, 5_000_000],
        200_000,
    );
    assert!(c.check_items(&[other]).violations.is_empty());
}

#[test]
fn checker_keepout_via_and_flags() {
    let c = Checker::new(&keepout_model(), &Options::default());
    let via: Item = serde_json::from_str(
        r#"{ "kind": "via", "net": 1, "at": [5000000, 5000000], "d": 600000, "drill": 300000,
             "layers": [0, 2] }"#,
    )
    .unwrap();
    assert_eq!(c.check_items(&[via]).violations.len(), 1);
    // no_vias only: tracks pass
    let m = BoardModel::from_json(&format!(
        r#"{{ "layers": [ {{ "id": 0 }} ],
             "keepouts": [ {{ "name": "v", "layers": [0], "poly": {SQ}, "no_vias": true }} ] }}"#
    ))
    .unwrap();
    let c = Checker::new(&m, &Options::default());
    let t = tr(
        1,
        0,
        [4_000_000, 5_000_000],
        [6_000_000, 5_000_000],
        200_000,
    );
    assert!(c.check_items(&[t]).violations.is_empty());
}

#[test]
fn checker_via_drill_to_hole() {
    let m = BoardModel::from_json(
        r#"{ "layers": [ { "id": 0 }, { "id": 2 } ],
             "holes": [ { "at": [0, 0], "d": 1000000, "kind": "npth" } ] }"#,
    )
    .unwrap();
    let o = Options {
        margin_nm: 0,
        ..Options::default()
    };
    let c = Checker::new(&m, &o);
    let mk = |y: i64, drill: i64| -> Item {
        serde_json::from_str(&format!(
            r#"{{ "kind": "via", "net": 1, "at": [0, {y}], "d": 400000, "drill": {drill},
                 "layers": [0, 2] }}"#
        ))
        .unwrap()
    };
    // copper gap 0.5 mm, drill gap 0.6 mm: both fine with the defaults
    assert!(c
        .check_items(&[mk(1_200_000, 200_000)])
        .violations
        .is_empty());
    // hole_to_hole larger than the copper hole clearance: only the drill check fires.
    let m2 = BoardModel::from_json(
        r#"{ "layers": [ { "id": 0 }, { "id": 2 } ],
             "holes": [ { "at": [0, 0], "d": 1000000, "kind": "npth" } ],
             "rules": { "hole_to_hole": 600000, "hole_clearance": 100000 } }"#,
    )
    .unwrap();
    let c2 = Checker::new(&m2, &o);
    // copper gap 0.5 >= 0.1 ok; drill gap 1.2-0.5-0.1 = 0.6 -> borderline ok; at 1.1: 0.5 < 0.6
    let rep = c2.check_items(&[mk(1_100_000, 200_000)]);
    // one violation per layer (F.Cu, B.Cu), all against the hole
    assert_eq!(rep.violations.len(), 2, "{:?}", rep.violations);
    assert!(rep.violations.iter().all(|v| v.against == "hole:0,0"));
    assert_eq!(rep.violations[0].required, 600_000);
}

#[test]
fn pour_fills_and_via_options_round_trip() {
    let m = BoardModel::from_json(
        r#"{ "pours": [ { "uuid": "z", "net": 1, "layers": [2],
             "fills": [ { "layer": 2, "outer": [[1000, 2000], [3000, -4000], [5, 6]] } ] } ],
             "rules": {} }"#,
    )
    .unwrap();
    let f = &m.pours[0].fills[0];
    assert_eq!(f.layer, 2);
    assert_eq!(f.outer.len(), 3);
    assert_eq!((f.outer[0].x, f.outer[0].y), (1000, -2000));
    assert_eq!((f.outer[1].x, f.outer[1].y), (3000, 4000));
}

/// O4: a model the engine would route wrongly (or panic on deep in the route) is refused at load, naming the item.
#[test]
fn bad_model_fails_loud_at_load() {
    let head = r#""layers": [ { "id": 0 }, { "id": 2 } ], "nets": [ { "code": 1, "name": "A" } ],"#;
    let ok = |body: &str| BoardModel::from_json(&format!("{{ {head} {body} }}"));
    let pad = |net: i32, layer: u32, d: i64| {
        format!(
            r#""pads": [ {{ "uuid": "pu", "ref": "U1", "number": "7", "net": {net}, "center": [0, 0], "layers": [{layer}],
                           "shapes": {{ "{layer}": {{ "kind": "circle", "d": {d} }} }} }} ]"#
        )
    };
    assert!(ok(&pad(1, 2, 1_000_000)).is_ok());
    assert!(ok(&pad(0, 0, 1_000_000)).is_ok(), "net 0 = no net");
    let e = ok(&pad(1, 5, 1_000_000)).unwrap_err();
    assert!(e.contains("U1.7") && e.contains("layer 5"), "{e}");
    let e = ok(&pad(9, 0, 1_000_000)).unwrap_err();
    assert!(e.contains("U1.7") && e.contains("net 9"), "{e}");
    let e = ok(&pad(1, 0, 0)).unwrap_err();
    assert!(e.contains("U1.7") && e.contains("not positive"), "{e}");
    let e = ok(r#""vias": [ { "uuid": "v1", "net": 1, "at": [0, 0], "d": 600000, "layers": [0, 7] } ]"#).unwrap_err();
    assert!(e.contains("via v1") && e.contains("layer 7"), "{e}");
    let e = ok(r#""vias": [ { "uuid": "v2", "net": 9, "at": [0, 0], "d": 600000, "layers": [0, 2] } ]"#).unwrap_err();
    assert!(e.contains("via v2") && e.contains("net 9"), "{e}");
    let e = ok(r#""vias": [ { "uuid": "v3", "net": 1, "at": [0, 0], "d": 0, "layers": [0, 2] } ]"#).unwrap_err();
    assert!(e.contains("via v3") && e.contains("not positive"), "{e}");
    let e = ok(r#""kept": [ { "uuid": "k2", "net": 1, "layer": 0, "width": 0, "prim": { "kind": "seg", "a": [0, 0], "b": [1, 1] } } ]"#).unwrap_err();
    assert!(e.contains("kept item k2") && e.contains("not positive"), "{e}");
    let e = ok(r#""copper_shapes": [ { "uuid": "c1", "net": 6, "layer": 0, "poly": [[0, 0], [1, 0], [1, 1]] } ]"#).unwrap_err();
    assert!(e.contains("copper shape c1") && e.contains("net 6"), "{e}");
    let e = ok(r#""pours": [ { "uuid": "z2", "net": 1, "layers": [5] } ]"#).unwrap_err();
    assert!(e.contains("pour z2") && e.contains("layer 5"), "{e}");
    let e = ok(r#""rules": { "per_net": { "1": { "clearance": -1, "width": 200000, "via_d": 600000, "via_drill": 300000, "netclass": "", "width_source": "" } } }"#).unwrap_err();
    assert!(e.contains("rules of net 1") && e.contains("negative"), "{e}");
    let e = ok(r#""kept": [ { "uuid": "k1", "net": 1, "layer": 3, "width": 200000, "prim": { "kind": "seg", "a": [0, 0], "b": [1, 1] } } ]"#).unwrap_err();
    assert!(e.contains("kept item k1") && e.contains("layer 3"), "{e}");
    let e = ok(r#""pours": [ { "uuid": "z1", "net": 4, "layers": [0] } ]"#).unwrap_err();
    assert!(e.contains("pour z1") && e.contains("net 4"), "{e}");
    let e = ok(r#""keepouts": [ { "name": "KO", "layers": [6] } ]"#).unwrap_err();
    assert!(e.contains("keepout KO"), "{e}");
    let e = ok(r#""rules": { "per_net": { "8": { "clearance": 200000, "width": 200000, "via_d": 600000, "via_drill": 300000, "netclass": "", "width_source": "" } } }"#).unwrap_err();
    assert!(e.contains("rules of net 8"), "{e}");
}
