//! CM1 (cm1-room, docs/dev/design/via-room.md "Via cuts"): a planned via is a feature of the capacity
//! test. The wiccon GUI case in miniature (reports/wiccon-gui27-20261117-2215.md, cluster A):
//! two 2.5 x 1.0 mm SMD pads on F.Cu 1.0 mm apart (U22 TXD above, U21 another net below), TXD's
//! other end a small B.Cu pad in the middle of that gap (so TXD's via has to sit in the gap), and
//! RST from left to right at the gap's height on F.Cu. The gap holds the via (0.6) or RST
//! (0.25 + 2 x 0.2), never both (1.25 > 1.0): the plan must route RST round a pad, and must
//! predict the conflict when it does not.

use topor_engine::check::Checker;
use topor_engine::control::RunControl;
use topor_engine::model::{BoardModel, Options};
use topor_engine::route::route_with;

const MM: f64 = 1e6;

/// The gap board's pads `(ref, net, x, y, w, h, layer)` (KiCad frame, mm): net 1 TXD, 2 RST,
/// 3 RXD (U21, one pad: no connection).
const GAP_PADS: [GapPad; 5] = [
    ("U22", 1, 6.0, 4.0, 2.5, 1.0, 0),
    ("T1", 1, 6.0, 5.0, 0.3, 0.3, 2),
    ("U21", 3, 6.0, 6.0, 2.5, 1.0, 0),
    ("R1", 2, 1.0, 5.0, 1.0, 1.0, 0),
    ("R2", 2, 11.0, 5.0, 1.0, 1.0, 0),
];

fn gap() -> BoardModel {
    gap_with(&GAP_PADS)
}

type GapPad = (&'static str, i32, f64, f64, f64, f64, i32);

fn gap_with(pads: &[GapPad]) -> BoardModel {
    let p = |v: f64| (v * MM).round() as i64;
    let c = [(0.0, 0.0), (12.0, 0.0), (12.0, 10.0), (0.0, 10.0)];
    let segs: Vec<String> = (0..4)
        .map(|i| {
            let (a, b) = (c[i], c[(i + 1) % 4]);
            format!(r#"{{"kind":"seg","a":[{},{}],"b":[{},{}]}}"#, p(a.0), p(a.1), p(b.0), p(b.1))
        })
        .collect();
    let pj: Vec<String> = pads
        .iter()
        .enumerate()
        .map(|(i, &(r, net, x, y, w, h, l))| {
            format!(
                r#"{{"uuid":"p{i}","ref":"{r}","number":"1","net":{net},"attr":"smd","center":[{},{}],
                    "rotation_deg":0.0,"layers":[{l}],"shapes":{{"{l}":{{"kind":"rect","w":{},"h":{}}}}},"drill":null}}"#,
                p(x),
                p(y),
                p(w),
                p(h)
            )
        })
        .collect();
    let s = format!(
        r#"{{"units":"nm","board":"cm1gap",
            "layers":[{{"id":0,"name":"F.Cu","kind":"signal"}},{{"id":2,"name":"B.Cu","kind":"signal"}}],
            "nets":[{{"code":1,"name":"TXD"}},{{"code":2,"name":"RST"}},{{"code":3,"name":"RXD"}}],
            "pads":[{}],"keepouts":[],"outline":[{}],
            "rules":{{"min_clearance":200000,"min_track_width":250000,"min_via_diameter":600000,"min_via_drill":300000,
                     "min_annular":50000,"hole_clearance":250000,"hole_to_hole":250000,"edge_clearance":500000,
                     "default":{{"clearance":200000,"width":250000,"via_d":600000,"via_drill":300000}}}}}}"#,
        pj.join(","),
        segs.join(",")
    );
    BoardModel::from_json(&s).unwrap()
}

fn opts(via_cuts: bool) -> Options {
    Options { via_cuts, ..Options::default() }
}

/// tw4 merge round (2026-11-19): CM1 is the default after the equal-time A/B, and a JSON options
/// object without the key (a direct engine call, the harness) gets it too.
#[test]
fn via_cuts_is_the_default() {
    assert!(Options::default().via_cuts);
    assert!(Options::from_json("{}").expect("options parse").via_cuts);
}

/// The picked plan predicts what the drawing hits: with via cuts the drawing of the pick is
/// clean (RST goes round a pad or the via leaves the gap), and the plan's prediction equals 0.
#[test]
fn a_via_in_a_pad_gap_takes_its_room_from_the_wire_through_the_gap() {
    let m = gap();
    let r = route_with(&m, &opts(true), &RunControl::new());
    assert_eq!(r.failed, 0, "{:?}", r.warnings);
    let rep = Checker::new(&m, &Options::default()).check_items(&r.items);
    let lp = r.warnings.iter().find(|w| w.starts_with("TopoR loop (")).expect("loop line");
    assert!(rep.violations.is_empty(), "{:?}\n{lp}", rep.violations);
    assert!(lp.contains("predicted 0 violations"), "{lp}");
}

/// The same board before CM1 (`[capacity] via_cuts = false`): the plan predicts 0 and the drawing
/// hits the gap, or the board does not show the case (then the test above proves nothing).
#[test]
fn without_via_cuts_the_plan_misses_the_gap() {
    let m = gap();
    // draw-loss-shorts r2 (rule 14c): the old model also relocates vias by maximin. The graded
    // relocation (E, `[vias] relocate_cost = "graded"`, default since r1) alone draws this board
    // clean (measured), so the case would not show.
    let o = Options { via_relocate_cost: topor_engine::model::ViaRelocateCost::Maximin, ..opts(false) };
    let r = route_with(&m, &o, &RunControl::new());
    let rep = Checker::new(&m, &Options::default()).check_items(&r.items);
    let lp = r.warnings.iter().find(|w| w.starts_with("TopoR loop (")).expect("loop line");
    assert!(lp.contains("predicted 0 violations"), "{lp}");
    assert!(!rep.violations.is_empty(), "the old model must draw into the gap: {lp}");
}

/// tw4 T2: with via cuts every refinement ends with stored via prices equal to a fresh pricing
/// (`CapModel::via_check`). The qmtech USB corner (4 layers, planned vias, many rejected moves
/// in the loop-local judge's serial refinement) is the case: a rejected move must restore its
/// wires' via points with their prices (tw4t2-ae57e35: 383+ stale entries per run before).
#[test]
fn via_prices_stay_fresh_through_rejected_moves() {
    use std::sync::atomic::Ordering;
    use topor_engine::topo::refine::viacheck;
    let path = format!("{}/tests/fixtures/qmtech-usb-crop.json", env!("CARGO_MANIFEST_DIR"));
    let m = BoardModel::from_json(&std::fs::read_to_string(path).expect("fixture")).expect("fixture parses");
    let o = Options::from_json(r#"{"wall_clock_s": 86400.0, "search_length": "taut", "topo_rounds": 2, "via_cuts": true}"#).expect("options parse");
    viacheck::ON.store(true, Ordering::Relaxed);
    let ctl = RunControl::new();
    ctl.limit.init(o.wall_clock_s);
    let _ = route_with(&m, &o, &ctl);
    let (bad, n) = (viacheck::BAD.load(Ordering::Relaxed), viacheck::CHECKED.load(Ordering::Relaxed));
    assert!(n > 0, "no priced via entry was checked: the case does not show");
    assert_eq!(bad, 0, "{bad} stale via prices of {n}");
}

/// tw4 fix round 2 (verifier F1): the local judge prices the via terms only for its focus (the free
/// wires and the traversers of their paths' vertex star, union of both states). That cut must be exact
/// for the judged change: every judgement priced again with every model wire in focus gives the same
/// change of the count and of the graded price (qmtech USB corner, the via moves of the loop).
#[test]
fn the_via_focus_of_the_local_judge_equals_every_wire_in_focus() {
    use std::sync::atomic::Ordering;
    use topor_engine::topo::refine::viacheck;
    let path = format!("{}/tests/fixtures/qmtech-usb-crop.json", env!("CARGO_MANIFEST_DIR"));
    let m = BoardModel::from_json(&std::fs::read_to_string(path).expect("fixture")).expect("fixture parses");
    let o = Options::from_json(r#"{"wall_clock_s": 86400.0, "search_length": "taut", "topo_rounds": 2, "via_cuts": true}"#).expect("options parse");
    viacheck::FOCUS_ON.store(true, Ordering::Relaxed);
    let ctl = RunControl::new();
    ctl.limit.init(o.wall_clock_s);
    let _ = route_with(&m, &o, &ctl);
    let (bad, n) = (viacheck::FOCUS_BAD.load(Ordering::Relaxed), viacheck::FOCUS_CHECKED.load(Ordering::Relaxed));
    eprintln!("via focus: {n} local judgements checked, {bad} differ");
    assert!(n > 0, "no local judgement was checked: the case does not show");
    assert_eq!(bad, 0, "{bad} of {n} local judgements differ from the judge with every wire in focus");
}

/// tw4-r2 (2): `[capacity] via_best_point` and `[capacity] via_over_ramp` are opt-in (default =
/// the model before them, bit-identical), and a JSON options object sets them.
#[test]
fn via_best_point_and_ramp_are_opt_in() {
    let d = Options::default();
    assert!(!d.via_best_point);
    assert_eq!(d.via_over_ramp_mm, 0.0);
    let o = Options::from_json(r#"{"via_best_point": true, "via_over_ramp_mm": 0.05}"#).expect("options parse");
    assert!(o.via_best_point);
    assert!((o.via_over_ramp_mm - 0.05).abs() < 1e-12);
}

/// tw4-r2 (2): with the via measured at its best point and the graded ramp, every refinement still
/// ends with stored via prices equal to a fresh pricing, and the local judge's via focus stays exact
/// (the best point lies in the via's own triangle, so its neighbourhood, crossers and partners are
/// the ones the repricing already covers). The qmtech USB corner, as the two tests above.
#[test]
fn best_point_and_ramp_prices_stay_fresh_and_focus_exact() {
    use std::sync::atomic::Ordering;
    use topor_engine::topo::refine::viacheck;
    let path = format!("{}/tests/fixtures/qmtech-usb-crop.json", env!("CARGO_MANIFEST_DIR"));
    let m = BoardModel::from_json(&std::fs::read_to_string(path).expect("fixture")).expect("fixture parses");
    let o = Options::from_json(
        r#"{"wall_clock_s": 86400.0, "search_length": "taut", "topo_rounds": 2, "via_cuts": true, "via_best_point": true, "via_over_ramp_mm": 0.05}"#,
    )
    .expect("options parse");
    viacheck::ON.store(true, Ordering::Relaxed);
    viacheck::FOCUS_ON.store(true, Ordering::Relaxed);
    let (b0, f0) = (viacheck::BAD.load(Ordering::Relaxed), viacheck::FOCUS_BAD.load(Ordering::Relaxed));
    let (n0, g0) = (viacheck::CHECKED.load(Ordering::Relaxed), viacheck::FOCUS_CHECKED.load(Ordering::Relaxed));
    let ctl = RunControl::new();
    ctl.limit.init(o.wall_clock_s);
    let _ = route_with(&m, &o, &ctl);
    let (bad, n) = (viacheck::BAD.load(Ordering::Relaxed) - b0, viacheck::CHECKED.load(Ordering::Relaxed) - n0);
    let (fbad, fn_) = (viacheck::FOCUS_BAD.load(Ordering::Relaxed) - f0, viacheck::FOCUS_CHECKED.load(Ordering::Relaxed) - g0);
    assert!(n > 0 && fn_ > 0, "the case does not show: {n} via entries, {fn_} judgements checked");
    assert_eq!(bad, 0, "{bad} stale via prices of {n}");
    assert_eq!(fbad, 0, "{fbad} of {fn_} local judgements differ from the judge with every wire in focus");
}

/// tw4-r2 (2b): with the via discs packed at their heights (`[capacity] via_disc_height`), every
/// refinement still ends with the stored discs (heights), leans and edge prices equal to fresh ones
/// (`viacheck` covers them with the option on), and the local judge's via focus stays exact. The
/// qmtech USB corner, as above; with the best point too (the combination the A/B measures).
#[test]
fn disc_heights_stay_fresh_and_focus_exact() {
    use std::sync::atomic::Ordering;
    use topor_engine::topo::refine::viacheck;
    let path = format!("{}/tests/fixtures/qmtech-usb-crop.json", env!("CARGO_MANIFEST_DIR"));
    let m = BoardModel::from_json(&std::fs::read_to_string(path).expect("fixture")).expect("fixture parses");
    let o = Options::from_json(
        r#"{"wall_clock_s": 86400.0, "search_length": "taut", "topo_rounds": 2, "via_cuts": true, "via_best_point": true, "via_disc_height": true}"#,
    )
    .expect("options parse");
    viacheck::ON.store(true, Ordering::Relaxed);
    viacheck::FOCUS_ON.store(true, Ordering::Relaxed);
    let (b0, f0) = (viacheck::BAD.load(Ordering::Relaxed), viacheck::FOCUS_BAD.load(Ordering::Relaxed));
    let (n0, g0) = (viacheck::CHECKED.load(Ordering::Relaxed), viacheck::FOCUS_CHECKED.load(Ordering::Relaxed));
    let ctl = RunControl::new();
    ctl.limit.init(o.wall_clock_s);
    let _ = route_with(&m, &o, &ctl);
    let (bad, n) = (viacheck::BAD.load(Ordering::Relaxed) - b0, viacheck::CHECKED.load(Ordering::Relaxed) - n0);
    let (fbad, fn_) = (viacheck::FOCUS_BAD.load(Ordering::Relaxed) - f0, viacheck::FOCUS_CHECKED.load(Ordering::Relaxed) - g0);
    assert!(n > 0 && fn_ > 0, "the case does not show: {n} entries, {fn_} judgements checked");
    assert_eq!(bad, 0, "{bad} stale discs, leans or prices of {n}");
    assert_eq!(fbad, 0, "{fbad} of {fn_} local judgements differ from the judge with every wire in focus");
}

/// The gap board planned by hand (each connection its shortest path, the layer assignment as the
/// loop's), measured by the capacity model under `o`: `(violations count, graded, via_cut_count,
/// located via cut points, via cut list length)`.
fn gap_measure(o: &Options) -> (usize, f64, usize, usize, usize) {
    gap_measure_on(&gap(), o)
}

fn gap_measure_on(m: &BoardModel, o: &Options) -> (usize, f64, usize, usize, usize) {
    use topor_engine::topo::board::{self as tb, BuildOpts};
    use topor_engine::topo::init::InitWeights;
    use topor_engine::topo::layers::{self, LayerParams};
    use topor_engine::topo::pack::Packer;
    use topor_engine::topo::refine::CapModel;
    use topor_engine::topo::state::State;
    let b = tb::build(m, &BuildOpts::default()).unwrap();
    let conns = b.connections(m);
    let mut st = State::new(&b.proj);
    for c in &conns {
        st.route_conn(c, &InitWeights::default(), (c.w + c.s) / 400_000.0).expect("routes");
    }
    let packer = Packer::for_model(m, o, &b.proj);
    let smd = |ob: usize| b.smd_layer(ob);
    let lr = layers::assign_with(&st, &smd, &LayerParams::default(), Some(&packer));
    let dirs = packer.taut_dirs(&st);
    let cm = CapModel::new(&st, &packer, &dirs, &lr.events, 1, 1.0);
    let (n, g) = cm.violations();
    (n, g, cm.via_cut_count(), cm.via_cut_points().len(), cm.via_cut_list().len())
}

fn gap_opts(json: &str) -> Options {
    Options::from_json(json).expect("options parse")
}

/// tw4-r2 (2) behaviour: TXD's via in the gap with RST through it is over-full at its planned
/// point. Measured at the least-over site point of its triangle (`via_best_point`) the via is
/// never priced higher than at the planned point (the planned point is one of the candidates).
/// Over variants of the gap (U21 shifted along it, T1 moved), where the gap's cuts differ across
/// the via's triangle, some via is priced strictly lower at its best point.
#[test]
fn best_point_prices_the_gap_via_no_worse_and_somewhere_lower() {
    let (off_o, on_o) = (gap_opts(r#"{"via_cuts": true}"#), gap_opts(r#"{"via_cuts": true, "via_best_point": true}"#));
    let (mut shown, mut lower) = (0, 0);
    for dx in [0.0, 0.4, 0.8, 1.2, 1.6] {
        for tx in [-0.8, -0.4, 0.0, 0.4, 0.8] {
            let mut pads = GAP_PADS;
            pads[2].2 += dx;
            pads[1].2 += tx;
            let m = gap_with(&pads);
            let (off, on) = (gap_measure_on(&m, &off_o), gap_measure_on(&m, &on_o));
            eprintln!("gap U21 +{dx} T1 {tx:+}: off {off:?} best {on:?}");
            if off.2 == 0 {
                continue;
            }
            shown += 1;
            assert!(on.1 <= off.1 + 1e-9, "U21 +{dx} T1 {tx:+}: the best point is never priced above the planned one: {on:?} vs {off:?}");
            lower += usize::from(on.1 < off.1 - 1e-6);
        }
    }
    assert!(shown > 0, "the case shows: an over-full via cut at the planned point");
    assert!(lower > 0, "some variant has a better site point in the via's triangle ({shown} over-full)");
}

/// tw4-r2 (2) behaviour: with a ramp far past the gap's overage (`via_over_ramp_mm` 100) the via
/// entry stays priced (graded above the board without via cuts, below the step) but is no
/// predicted violation: the compass locates no via cut and the P4 list holds none.
#[test]
fn the_ramp_keeps_a_small_overage_priced_but_out_of_the_compass() {
    let full = gap_measure(&gap_opts(r#"{"via_cuts": true}"#));
    let soft = gap_measure(&gap_opts(r#"{"via_cuts": true, "via_over_ramp_mm": 100.0}"#));
    let none = gap_measure(&gap_opts(r#"{"via_cuts": false}"#));
    eprintln!("gap full {full:?} ramp {soft:?} no-cuts {none:?}");
    assert!(full.3 >= 1 && full.4 >= 1, "the step: located and listed {full:?}");
    assert_eq!((soft.2, soft.3, soft.4), (0, 0, 0), "under the ramp: not counted, not located, not listed {soft:?}");
    assert!(soft.1 > none.1 + 1e-9 && soft.1 < full.1 - 1e-6, "graded between: {none:?} < {soft:?} < {full:?}");
}

/// tw4-r2 (2) behaviour: the best point's candidates are site points of the triangle where a via
/// keeps its clearance to every other net's pad (static room); on the gap board some triangles
/// lose some of their 9 site points that way.
#[test]
fn best_point_candidates_keep_the_via_clear_of_other_pads() {
    use topor_engine::topo::board::{self as tb, BuildOpts};
    use topor_engine::topo::pack::{tri_site_points, Packer};
    let m = gap();
    let b = tb::build(&m, &BuildOpts::default()).unwrap();
    let packer = Packer::for_model(&m, &gap_opts(r#"{"via_cuts": true, "via_best_point": true}"#), &b.proj);
    let (r, s) = (0.3 * MM, 0.2 * MM);
    // Distance from a point (math frame, y up) to a pad rectangle of another net.
    let clear = |q: topor_engine::geom::Vec2| {
        GAP_PADS
            .iter()
            .filter(|p| p.1 != 1)
            .map(|&(_, _, x, y, w, h, _)| {
                let dx = ((q.x - x * MM).abs() - 0.5 * w * MM).max(0.0);
                let dy = ((q.y + y * MM).abs() - 0.5 * h * MM).max(0.0);
                (dx * dx + dy * dy).sqrt()
            })
            .fold(f64::INFINITY, f64::min)
    };
    let mut fewer = 0;
    for t in 0..b.proj.tris.len() {
        let [a, bb, c] = b.proj.tris[t].map(|v| b.proj.pos[v]);
        let all = tri_site_points(a, bb, c);
        let cands = packer.via_cands(t, 1, 2.0 * r, s);
        for q in cands.iter() {
            assert!(all.contains(q), "triangle {t}: a candidate is a site point");
            assert!(clear(*q) >= r + s - 1e3, "triangle {t}: candidate {q:?} only {:.3} mm from another net's pad", clear(*q) / MM);
        }
        if all.iter().any(|&q| clear(q) < r + s - 1e3) {
            assert!(cands.len() < 9, "triangle {t}: a site point too near another pad is no candidate");
            fewer += 1;
        }
    }
    assert!(fewer > 0, "the case shows: some site points lack room");
}

/// plan-dots (the progress dialog's dots on a plan sketch): the capacity model places one dot per
/// predicted violation it counts. On the hand-planned gap board TXD's via in the gap with RST
/// through it is an over-full via cut: `via_cut_places` has `via_cut_count` places, each at the
/// via's planned point (in the gap, x 4.75..7.25 mm, y 4.5..5.5 mm); `nosite_places` has
/// `nosite` places; `error_places` has `overfull` places. Over the gap's variants (U21 shifted,
/// T1 moved; with and without `via_best_point`) the counts stay equal.
#[test]
fn the_capacity_model_places_one_dot_per_counted_violation() {
    use topor_engine::topo::board::{self as tb, BuildOpts};
    use topor_engine::topo::init::InitWeights;
    use topor_engine::topo::layers::{self, LayerParams};
    use topor_engine::topo::pack::Packer;
    use topor_engine::topo::refine::CapModel;
    use topor_engine::topo::state::State;
    let mut shown = 0;
    for json in [r#"{"via_cuts": true}"#, r#"{"via_cuts": true, "via_best_point": true}"#] {
        let o = gap_opts(json);
        for dx in [0.0, 0.8, 1.6] {
            for tx in [-0.8, 0.0, 0.8] {
                let mut pads = GAP_PADS;
                pads[2].2 += dx;
                pads[1].2 += tx;
                let m = gap_with(&pads);
                let b = tb::build(&m, &BuildOpts::default()).unwrap();
                let conns = b.connections(&m);
                let mut st = State::new(&b.proj);
                for c in &conns {
                    st.route_conn(c, &InitWeights::default(), (c.w + c.s) / 400_000.0).expect("routes");
                }
                let packer = Packer::for_model(&m, &o, &b.proj);
                let smd = |ob: usize| b.smd_layer(ob);
                let lr = layers::assign_with(&st, &smd, &LayerParams::default(), Some(&packer));
                let dirs = packer.taut_dirs(&st);
                let cm = CapModel::new(&st, &packer, &dirs, &lr.events, 1, 1.0);
                let vc = cm.via_cut_places();
                assert_eq!(vc.len(), cm.via_cut_count(), "{json} U21 +{dx} T1 {tx:+}: one place per over-full via cut");
                assert_eq!(cm.nosite_places(&lr.events).len(), cm.nosite(), "{json} U21 +{dx} T1 {tx:+}: one place per via without a site");
                assert_eq!(cm.error_places(&lr.events).len(), cm.overfull(), "{json} U21 +{dx} T1 {tx:+}: one place per counted violation");
                if vc.is_empty() {
                    continue;
                }
                shown += 1;
                // math frame (y up): the gap between U22 (y 4) and U21 (y 6), round T1
                for p in &vc {
                    assert!(p.x > 4.75 * MM + tx * MM - 1.0 && p.x < 7.25 * MM + tx * MM + 1.0 && -p.y > 4.5 * MM - 1.0 && -p.y < 5.5 * MM + 1.0, "{json} U21 +{dx} T1 {tx:+}: via cut place ({:.3}, {:.3}) mm not in the gap", p.x / MM, -p.y / MM);
                }
                if !json.contains("best") {
                    let pts: Vec<_> = cm.via_cut_points().into_iter().map(|x| x.1).collect();
                    assert!(vc.iter().all(|p| pts.contains(p)), "{json}: every via cut place is a planned via point");
                }
            }
        }
    }
    assert!(shown > 0, "the case shows: an over-full via cut");
}

/// via-room-split PAIR (via-site-truth r11, KiCad `hole_to_hole`): two parallel wires 1 mm apart
/// that each change layer once (an F.Cu pad to a B.Cu pad) plan their vias in neighbouring
/// triangles, 1.7 mm apart.
/// With a hole_to_hole wider than that the plan's via-to-via cut (`viacut::disc_over` from
/// `Frame::via_over_each`, priced at the default site test) is over-full there, so the plan
/// moves a via out of the other's neighbourhood; at KiCad's usual 0.25 mm they stay, and so do a
/// diff pair's two vias (`Packer::dp_pair`).
#[test]
fn the_via_pair_cut_keeps_hole_to_hole() {
    use topor_engine::topo::board::{self as tb, BuildOpts};
    use topor_engine::topo::init::InitWeights;
    use topor_engine::topo::layers::{self, LayerParams};
    use topor_engine::topo::pack::Packer;
    use topor_engine::topo::refine::CapModel;
    use topor_engine::topo::state::State;
    let o = Options::default();
    let apart = |h2h: i64, dp: bool| -> f64 {
        let mut m = gap_with(&[("A1", 1, 3.0, 4.5, 0.5, 0.5, 0), ("A2", 1, 9.0, 4.5, 0.3, 0.3, 2), ("B1", 2, 3.0, 5.5, 0.5, 0.5, 0), ("B2", 2, 9.0, 5.5, 0.3, 0.3, 2)]);
        m.rules.hole_to_hole = h2h;
        if dp {
            m.rules.diff_pairs.push(topor_engine::model::DiffPairRule { p: 1, n: 2, ..Default::default() });
        }
        let b = tb::build(&m, &BuildOpts::default()).unwrap();
        let mut st = State::new(&b.proj);
        for c in &b.connections(&m) {
            st.route_conn(c, &InitWeights::default(), (c.w + c.s) / 400_000.0).expect("routes");
        }
        let packer = Packer::for_model(&m, &o, &b.proj);
        let smd = |ob: usize| b.smd_layer(ob);
        let lr = layers::assign_with(&st, &smd, &LayerParams::default(), Some(&packer));
        let dirs = packer.taut_dirs(&st);
        let cm = CapModel::new(&st, &packer, &dirs, &lr.events, 1, 1.0);
        let v = |w: usize| cm.planned_via_points(w)[0].expect("a planned via");
        assert_eq!(cm.violations(), (0, 0.0), "h2h {h2h}: a via pair with room");
        (v(0) - v(1)).len() / MM
    };
    let (near, far) = (apart(250_000, false), apart(15_000_000, false));
    assert!((near - 1.67).abs() < 0.01, "0.25 mm: the vias in neighbouring triangles ({near} mm)");
    assert!(far > near + 0.5, "15 mm: one via leaves the other's neighbourhood ({far} vs {near} mm)");
    // a diff pair's two vias are no via pair here (they stay side by side, coupled)
    let pair = apart(15_000_000, true);
    assert!((pair - near).abs() < 0.01, "a diff pair keeps its vias side by side ({pair} vs {near} mm)");
}

/// CB-2 (DU-4, user 2026-11-30: hole_to_hole holds for own-net vias too): the same two parallel
/// wires as [`the_via_pair_cut_keeps_hole_to_hole`], both of net 1 (two connections of one net,
/// GND stubs or a tree's branches). Their discs may touch, their drills may not: under a 15 mm
/// hole_to_hole the plan moves one via out of the other's neighbourhood as it does for two nets
/// (main skipped own-net pairs in the via-to-via cut: the vias stayed 1.67 mm apart).
#[test]
fn own_net_via_pairs_keep_hole_to_hole_in_the_plan() {
    use topor_engine::topo::board::{self as tb, BuildOpts};
    use topor_engine::topo::init::{Conn, InitWeights};
    use topor_engine::topo::layers::{self, LayerParams};
    use topor_engine::topo::pack::Packer;
    use topor_engine::topo::refine::CapModel;
    use topor_engine::topo::state::State;
    let o = Options::default();
    let apart = |h2h: i64| -> f64 {
        let mut m = gap_with(&[("A1", 1, 3.0, 4.5, 0.5, 0.5, 0), ("A2", 1, 9.0, 4.5, 0.3, 0.3, 2), ("B1", 1, 3.0, 5.5, 0.5, 0.5, 0), ("B2", 1, 9.0, 5.5, 0.3, 0.3, 2)]);
        m.rules.hole_to_hole = h2h;
        let b = tb::build(&m, &BuildOpts::default()).unwrap();
        let ob = |r: &str| b.pad_of.iter().position(|&x| x == m.pads.iter().position(|p| p.ref_ == r).unwrap()).unwrap();
        let c0 = b.connections(&m)[0];
        let mut st = State::new(&b.proj);
        for (ra, rb) in [("A1", "A2"), ("B1", "B2")] {
            let (pa, pb) = (ob(ra), ob(rb));
            let c = Conn { pa, pb, a: b.centre[pa].unwrap(), b: b.centre[pb].unwrap(), ..c0 };
            st.route_conn(&c, &InitWeights::default(), (c.w + c.s) / 400_000.0).expect("routes");
        }
        let packer = Packer::for_model(&m, &o, &b.proj);
        let smd = |ob: usize| b.smd_layer(ob);
        let lr = layers::assign_with(&st, &smd, &LayerParams::default(), Some(&packer));
        let dirs = packer.taut_dirs(&st);
        let cm = CapModel::new(&st, &packer, &dirs, &lr.events, 1, 1.0);
        let v = |w: usize| cm.planned_via_points(w)[0].expect("a planned via");
        (v(0) - v(1)).len() / MM
    };
    let (near, far) = (apart(250_000), apart(15_000_000));
    assert!(near < 2.0, "0.25 mm: the own-net vias may stand side by side ({near} mm)");
    assert!(far > near + 0.5, "15 mm: one own-net via leaves the other's neighbourhood ({far} vs {near} mm)");
}

/// The plan (one CapModel, default options) of the connections `conns` (pad refs) on `m`, laid
/// in that order: per wire its first planned via point and the first via_report row's deficit.
fn plan_of(m: &BoardModel, conns: &[(&str, &str)]) -> (Vec<Option<topor_engine::geom::Vec2>>, Vec<Option<f64>>) {
    use topor_engine::topo::board::{self as tb, BuildOpts};
    use topor_engine::topo::init::{Conn, InitWeights};
    use topor_engine::topo::layers::{self, LayerParams};
    use topor_engine::topo::pack::Packer;
    use topor_engine::topo::refine::CapModel;
    use topor_engine::topo::state::State;
    let o = Options::default();
    let b = tb::build(m, &BuildOpts::default()).unwrap();
    let ob = |r: &str| b.pad_of.iter().position(|&x| x == m.pads.iter().position(|p| p.ref_ == r).unwrap()).unwrap();
    let c0 = b.connections(m)[0];
    let mut st = State::new(&b.proj);
    for &(ra, rb) in conns {
        let (pa, pb) = (ob(ra), ob(rb));
        let c = Conn { pa, pb, a: b.centre[pa].unwrap(), b: b.centre[pb].unwrap(), ..c0 };
        st.route_conn(&c, &InitWeights::default(), (c.w + c.s) / 400_000.0).expect("routes");
    }
    let packer = Packer::for_model(m, &o, &b.proj);
    let smd = |ob: usize| b.smd_layer(ob);
    let lr = layers::assign_with(&st, &smd, &LayerParams::default(), Some(&packer));
    let dirs = packer.taut_dirs(&st);
    let cm = CapModel::new(&st, &packer, &dirs, &lr.events, 1, 1.0);
    let n = conns.len();
    let vias = (0..n).map(|w| cm.planned_via_points(w).first().copied().flatten()).collect();
    let rows = (0..n).map(|w| cm.via_report(w, &lr.events[w]).first().map(|r| r.deficit)).collect();
    (vias, rows)
}

/// CB-2 (DU-4, verifier mutant pairroom): the plan report's deficit of two own-net vias is their
/// drills' hole_to_hole overlap only: their copper discs may touch. Two short net-1 wires
/// 0.6 mm apart plan their vias closer than the other-net need (0.6 + 0.2 mm) but not within
/// hole_to_hole (0.3 + 0.25 mm): no deficit.
#[test]
fn the_plan_report_lets_own_net_via_discs_touch() {
    let m = gap_with(&[("A1", 1, 3.0, 4.7, 0.4, 0.4, 0), ("A2", 1, 5.0, 4.7, 0.3, 0.3, 2), ("B1", 1, 3.0, 5.3, 0.4, 0.4, 0), ("B2", 1, 5.0, 5.3, 0.3, 0.3, 2)]);
    let (v, rows) = plan_of(&m, &[("A1", "A2"), ("B1", "B2")]);
    let (a, b) = (v[0].expect("a via"), v[1].expect("a via"));
    let apart = (a - b).len() / MM;
    assert!(apart < 0.8 - 0.01, "precondition: closer than the copper need ({apart} mm)");
    let want = (0.55 - apart).max(0.0) * MM;
    for r in [rows[0], rows[1]] {
        assert!((r.expect("a row") - want).abs() < 1.0, "deficit {r:?} vs hole_to_hole overlap {want} ({apart} mm apart)");
    }
}

/// plan-via-overlap (docs/dev/design/via-room.md "Plan report"): the plan report's via deficit is the
/// real overlap with another net's planned via, whichever triangle it is in: per via
/// `clamp(need - |pq|, 0, d)` with `need` the larger of the discs plus clearance and the
/// hole_to_hole centre distance. Main reported the static room only (0 at 2.2 mm apart under a
/// 15 mm hole_to_hole; qm R_EXT / ADV_DDCSDA 0.644 mm apart, deficit 0).
#[test]
fn the_plan_report_counts_the_other_nets_planned_vias() {
    use topor_engine::topo::board::{self as tb, BuildOpts};
    use topor_engine::topo::init::InitWeights;
    use topor_engine::topo::layers::{self, LayerParams};
    use topor_engine::topo::pack::Packer;
    use topor_engine::topo::refine::CapModel;
    use topor_engine::topo::state::State;
    let o = Options::default();
    for h2h in [250_000i64, 1_500_000, 15_000_000] {
        let mut m = gap_with(&[("A1", 1, 3.0, 4.5, 0.5, 0.5, 0), ("A2", 1, 9.0, 4.5, 0.3, 0.3, 2), ("B1", 2, 3.0, 5.5, 0.5, 0.5, 0), ("B2", 2, 9.0, 5.5, 0.3, 0.3, 2)]);
        m.rules.hole_to_hole = h2h;
        let b = tb::build(&m, &BuildOpts::default()).unwrap();
        let mut st = State::new(&b.proj);
        for c in &b.connections(&m) {
            st.route_conn(c, &InitWeights::default(), (c.w + c.s) / 400_000.0).expect("routes");
        }
        let packer = Packer::for_model(&m, &o, &b.proj);
        let smd = |ob: usize| b.smd_layer(ob);
        let lr = layers::assign_with(&st, &smd, &LayerParams::default(), Some(&packer));
        let dirs = packer.taut_dirs(&st);
        let cm = CapModel::new(&st, &packer, &dirs, &lr.events, 1, 1.0);
        let row = |w: usize| cm.via_report(w, &lr.events[w])[0];
        let (a, c) = (row(0), row(1));
        let d = packer.via_d(1);
        let need = (d + 200_000.0).max(packer.pair_hole_need(1, 2));
        let want = (need - (a.at - c.at).len()).clamp(0.0, d);
        for r in [a, c] {
            assert!((r.deficit - want).abs() < 1.0, "h2h {h2h}: deficit {} vs overlap {} ({:.3} mm apart)", r.deficit, want, (a.at - c.at).len() / MM);
        }
        if h2h == 15_000_000 {
            assert!(want > 0.0, "15 mm: the vias overlap under hole_to_hole");
        }
    }
}

/// graded-nosite-pick (docs/dev/design/via-sites.md "Graded no-site depth"): a channel between two 11 mm RXD
/// pads (X1 above, U21 at `y` below: channel = y - 5.0 mm), TXD from S (F.Cu) to T1 (B.Cu) along
/// it, so its via has to sit in the channel, too narrow for a 0.8 mm via + 0.2 clearance. Its
/// measure: `(no-site count, the via_report rows without a site, the shortfall part
/// nosite_depth, via d + clearance)`.
fn nosite_measure(y: f64) -> (usize, Vec<f64>, f64, f64) {
    use topor_engine::topo::board::{self as tb, BuildOpts};
    use topor_engine::topo::init::InitWeights;
    use topor_engine::topo::layers::{self, LayerParams};
    use topor_engine::topo::pack::Packer;
    use topor_engine::topo::refine::CapModel;
    use topor_engine::topo::state::State;
    let m = gap_with(&[("X1", 3, 6.0, 4.0, 11.0, 1.0, 0), ("S", 1, 1.5, 5.0, 0.3, 0.3, 0), ("T1", 1, 10.5, 5.0, 0.3, 0.3, 2), ("U21", 3, 6.0, y, 11.0, 1.0, 0)]);
    let o = Options::default();
    let b = tb::build(&m, &BuildOpts::default()).unwrap();
    let mut st = State::new(&b.proj);
    for c in &b.connections(&m) {
        st.route_conn(c, &InitWeights::default(), (c.w + c.s) / 400_000.0).expect("routes");
    }
    let packer = Packer::for_model(&m, &o, &b.proj);
    let smd = |ob: usize| b.smd_layer(ob);
    let lr = layers::assign_with(&st, &smd, &LayerParams::default(), Some(&packer));
    let dirs = packer.taut_dirs(&st);
    let cm = CapModel::new(&st, &packer, &dirs, &lr.events, 1, 1.0);
    let rows: Vec<f64> = (0..st.wires.len()).flat_map(|w| cm.via_report(w, &lr.events[w])).filter(|r| r.nosite).map(|r| r.deficit).collect();
    (cm.nosite(), rows, cm.nosite_depth(&lr.events), packer.via_d(1) + 200_000.0)
}

/// Two plans that differ only in the no-site via's shortfall (the same connections, the same via,
/// a channel of 0.9 or 0.7 mm: deficit 0.05 or 0.18 mm): both count one via without a site, and the measure
/// grades it `deficit / (d + s)`, so the TopoR loop's pick takes the plan with the smaller
/// shortfall. With `[optimize] nosite_depth = 0` the two tie, as on main.
#[test]
fn the_pick_takes_the_plan_with_the_smaller_no_site_shortfall() {
    use topor_engine::model::{ObjectiveKind, Pick};
    use topor_engine::topo::archive::{Archive, Objective, Variant};
    use topor_engine::topo::optimise::{criteria_of, Predicted};
    let (shallow, deep) = (nosite_measure(5.9), nosite_measure(5.7));
    assert_eq!((shallow.0, deep.0), (1, 1), "one via without a site each");
    for (n, rows, depth, p) in [&shallow, &deep] {
        assert_eq!(rows.len(), *n, "via_report's no-site rows are the count's");
        assert!((depth - rows.iter().sum::<f64>() / p).abs() < 1e-9, "depth = Σ deficit / (d + s)");
    }
    assert!(shallow.2 > 0.0 && deep.2 > shallow.2 + 0.1, "a narrower gap, a deeper shortfall: {} vs {}", shallow.2, deep.2);
    for k in [1.0, 0.0] {
        let o = Options { nosite_depth: k, ..Options::default() };
        let obj = Objective::from_options(ObjectiveKind::LengthVias, 25.0, Pick::Best);
        let crit = |m: &(usize, Vec<f64>, f64, f64)| criteria_of(Predicted::of((m.0, m.0 as f64), 0, 0).with_nosite(k * m.2).ranked_by(&o), 1.0, 1, 10.0, 0, 0.0);
        let mut a: Archive<&str> = Archive::new(4);
        a.offer(Variant { label: "deep".into(), crit: crit(&deep), payload: "deep" }, &obj);
        a.offer(Variant { label: "shallow".into(), crit: crit(&shallow), payload: "shallow" }, &obj);
        let pick = a.items[a.pick(&obj).expect("non-empty")].payload;
        if k > 0.0 {
            assert_eq!(pick, "shallow", "k {k}");
        } else {
            assert_eq!(crit(&deep), crit(&shallow), "k 0: the count alone");
            assert_eq!(pick, "deep", "k 0: a tie keeps the first offered");
        }
    }
}

/// graded-nosite-pick: on the qmtech USB corner (planned vias, some without a site) the loop's
/// whole-board measure carries the no-site shortfall part at `[optimize] nosite_depth` 1.
#[test]
fn the_loop_measure_carries_the_nosite_shortfall() {
    let path = format!("{}/tests/fixtures/qmtech-usb-crop.json", env!("CARGO_MANIFEST_DIR"));
    let m = BoardModel::from_json(&std::fs::read_to_string(path).expect("fixture")).expect("fixture parses");
    for k in [1.0, 0.0] {
        let o = Options::from_json(&format!(r#"{{"wall_clock_s": 86400.0, "search_length": "taut", "topo_rounds": 2, "nosite_depth": {k}}}"#)).expect("options parse");
        let ctl = RunControl::new();
        ctl.limit.init(o.wall_clock_s);
        let r = route_with(&m, &o, &ctl);
        let line = |p: &str| r.warnings.iter().find(|w| w.starts_with(p)).unwrap_or_else(|| panic!("{p}: {:?}", r.warnings)).clone();
        // the picked row: "] errors (v, s) / vias / ... / mm per via / ranked [kinds] open / pick value"
        let vl = line("TopoR loop variants");
        let row = vl.split("[PICKED ").nth(1).expect("picked row");
        let f: Vec<&str> = row.split(" / ").collect();
        let errors: f64 = f[0].rsplit("] ").next().unwrap().split(' ').next().unwrap().parse().unwrap();
        let ranked: f64 = f[8].split(' ').next().unwrap().parse().unwrap();
        eprintln!("k {k}: errors {errors} ranked {ranked}");
        assert!(errors >= 1.0, "the corner has vias without a site: {vl}");
        if k > 0.0 {
            // seed 0 (D8): one via without a site, shortfall 0.21 (seed 1 picked 3 of them, 0.75)
            assert!(ranked > errors + 0.1, "k {k}: the shortfall is in the ranked errors: {vl}");
        } else {
            assert_eq!(ranked, errors, "k 0: the count alone: {vl}");
        }
    }
}

/// graded-nosite-pick: only the vias WITHOUT a site carry their shortfall. TXD dives under a
/// full-height RXD pad (F.Cu): its first via sits in a channel too narrow for it (no site), its
/// second in the open but within hole_to_hole (3 mm here) of RST's planned via, so via_report
/// gives that sited via a pair deficit too; the shortfall part counts the first alone.
#[test]
fn the_shortfall_counts_only_the_vias_without_a_site() {
    use topor_engine::topo::board::{self as tb, BuildOpts};
    use topor_engine::topo::init::InitWeights;
    use topor_engine::topo::layers::{self, LayerParams};
    use topor_engine::topo::pack::Packer;
    use topor_engine::topo::refine::CapModel;
    use topor_engine::topo::state::State;
    let mut m = gap_with(&[("X1", 3, 3.25, 4.0, 5.5, 1.0, 0), ("U21", 3, 3.25, 5.9, 5.5, 1.0, 0), ("BL", 3, 7.0, 5.0, 0.6, 9.4, 0), ("S", 1, 1.5, 5.0, 0.3, 0.3, 0), ("E", 1, 10.5, 5.0, 0.3, 0.3, 0), ("R1", 2, 9.0, 6.1, 0.3, 0.3, 0), ("R2", 2, 9.0, 7.3, 0.3, 0.3, 2)]);
    m.rules.hole_to_hole = 3_000_000;
    let o = Options::default();
    let b = tb::build(&m, &BuildOpts::default()).unwrap();
    let mut st = State::new(&b.proj);
    for c in &b.connections(&m) {
        st.route_conn(c, &InitWeights::default(), (c.w + c.s) / 400_000.0).expect("routes");
    }
    let packer = Packer::for_model(&m, &o, &b.proj);
    let smd = |ob: usize| b.smd_layer(ob);
    let lr = layers::assign_with(&st, &smd, &LayerParams::default(), Some(&packer));
    let dirs = packer.taut_dirs(&st);
    let cm = CapModel::new(&st, &packer, &dirs, &lr.events, 1, 1.0);
    let txd = (0..st.wires.len()).find(|&w| st.wires[w].net == 1).expect("TXD");
    let rows = cm.via_report(txd, &lr.events[txd]);
    assert_eq!(rows.iter().map(|r| r.nosite).collect::<Vec<_>>(), vec![true, false], "{rows:?}");
    assert!(rows[0].deficit > 0.0 && rows[1].deficit > 0.0, "both short of room (the second by the pair): {rows:?}");
    let p = packer.via_d(1) + st.wires[txd].s;
    assert_eq!(cm.nosite(), 1);
    assert!((cm.nosite_depth(&lr.events) - rows[0].deficit / p).abs() < 1e-12, "the sited via's pair deficit is not counted");
}

/// graded-nosite-pick r2 (vfy F1, tw5_escape's inner_layer_room): a no-tracks rule area on B.Cu
/// over the whole board. The site test (the count, main's) takes every triangle under it as no
/// site; the shortfall measures the room at the candidate points and a rule area that allows
/// vias holds no copper, so TXD's via under it has depth 0. With `no_vias` the area is a hard
/// limit and the via's shortfall is the full via (deficit = d).
#[test]
fn a_rule_area_that_allows_vias_takes_no_room_from_a_via() {
    use topor_engine::model::Keepout;
    use topor_engine::topo::board::{self as tb, BuildOpts};
    use topor_engine::topo::init::InitWeights;
    use topor_engine::topo::layers::{self, LayerParams};
    use topor_engine::topo::pack::Packer;
    use topor_engine::topo::refine::CapModel;
    use topor_engine::topo::state::State;
    let measure = |no_vias: bool| -> (usize, f64, f64) {
        let mut m = gap_with(&[("S", 1, 3.0, 5.0, 0.3, 0.3, 0), ("T1", 1, 9.0, 5.0, 0.3, 0.3, 2)]);
        // pushed after from_json (math frame, y negated): the area spans both y signs to cover the board.
        let k: Keepout = serde_json::from_str(&format!(r#"{{"layers": [2], "no_tracks": true, "no_vias": {no_vias}, "poly": [[0, -10000000], [12000000, -10000000], [12000000, 10000000], [0, 10000000]]}}"#)).expect("keepout");
        m.keepouts.push(k);
        let o = Options::default();
        let b = tb::build(&m, &BuildOpts { keepouts: true, ..BuildOpts::default() }).unwrap();
        let mut st = State::new(&b.proj);
        for c in &b.connections(&m) {
            st.route_conn(c, &InitWeights::default(), (c.w + c.s) / 400_000.0).expect("routes");
        }
        let packer = Packer::for_model(&m, &o, &b.proj);
        let smd = |ob: usize| b.smd_layer(ob);
        let lr = layers::assign_with(&st, &smd, &LayerParams::default(), Some(&packer));
        let dirs = packer.taut_dirs(&st);
        let cm = CapModel::new(&st, &packer, &dirs, &lr.events, 1, 1.0);
        let rows: Vec<f64> = (0..st.wires.len()).flat_map(|w| cm.via_report(w, &lr.events[w])).filter(|r| r.nosite).map(|r| r.deficit).collect();
        (cm.nosite(), rows.iter().sum::<f64>(), packer.via_d(1))
    };
    let (n_ok, def_ok, _) = measure(false);
    let (n_no, def_no, d) = measure(true);
    eprintln!("vias allowed: {n_ok} no-site, deficit {def_ok}; no_vias: {n_no} no-site, deficit {def_no}");
    assert!(n_ok >= 1 && n_no >= 1, "the count (main's site test) says no site under the area either way");
    assert_eq!(def_ok, 0.0, "a no-tracks area that allows vias holds no copper: no shortfall");
    assert!((def_no - n_no as f64 * d).abs() < 1.0, "a no_vias area: the full via short ({def_no} vs {n_no} x {d})");
}
