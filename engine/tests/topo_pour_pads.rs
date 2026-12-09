//! pour-pads (root-causes action 10, docs/dev/design/pour-pads.md; user 2026-12-05): a pad of a
//! pour net with a fill of a same-net pour below it gets its own fan-out stub + via
//! (`[planes] fanout`, default "auto": "all" with 4+ copper layers, else "never"), also where the fill already joins it by its spokes; without
//! a via site it stays joined by its spokes (a warning, no violation); a plane stub keeps out of
//! the signal pads' exits by price; on a 2-pad part the via goes off the pad's long side.

use std::collections::BTreeSet;
use topor_engine::control::RunControl;
use topor_engine::decompose::{decompose, decompose_with, TermKind};
use topor_engine::model::{BoardModel, Fanout, Item, Options};
use topor_engine::route::route_with;

const MM: f64 = 1e6;

/// `(ref, number, net, x, y, w, h)` SMD pads on F.Cu (mm, KiCad frame).
type PadSpec<'a> = (&'a str, &'a str, i32, f64, f64, f64, f64);
/// `(net, layer id, x0, y0, x1, y1, listed pads)`.
type PourSpec<'a> = (i32, u32, f64, f64, f64, f64, &'a [&'a str]);

/// Two-layer board `w` x `h` mm, nets 1 = GND, 2 = A, 3 = B, pours filled over their rectangles.
/// A through-hole GND pad J1 at (1.5, 1.5) mm, listed by every pour, joins the GND pours that
/// cover it (the net's main component: planes are terminals only where connected).
fn board(w: f64, h: f64, pads: &[PadSpec], pours: &[PourSpec]) -> BoardModel {
    let p = |v: f64| (v * MM).round() as i64;
    let c = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
    let segs: Vec<String> = (0..4)
        .map(|i| {
            let (a, b) = (c[i], c[(i + 1) % 4]);
            format!(r#"{{"kind":"seg","a":[{},{}],"b":[{},{}]}}"#, p(a.0), p(a.1), p(b.0), p(b.1))
        })
        .collect();
    let pj: Vec<String> = pads
        .iter()
        .map(|&(r, n, net, x, y, pw, ph)| {
            format!(
                r#"{{"uuid":"{r}-{n}","ref":"{r}","number":"{n}","net":{net},"attr":"smd","center":[{},{}],"rotation_deg":0.0,
                    "layers":[0],"shapes":{{"0":{{"kind":"rect","w":{},"h":{}}}}}}}"#,
                p(x),
                p(y),
                p(pw),
                p(ph)
            )
        })
        .chain(std::iter::once(
            r#"{"uuid":"J1-1","ref":"J1","number":"1","net":1,"attr":"pth","center":[1500000,1500000],"rotation_deg":0.0,
                "layers":[0,2],"shapes":{"0":{"kind":"circle","d":1000000},"2":{"kind":"circle","d":1000000}},"drill":{"w":500000,"h":500000}}"#
                .to_string(),
        ))
        .collect();
    let zj: Vec<String> = pours
        .iter()
        .enumerate()
        .map(|(i, &(net, l, x0, y0, x1, y1, listed))| {
            let ring = format!("[[{},{}],[{},{}],[{},{}],[{},{}]]", p(x0), p(y0), p(x1), p(y0), p(x1), p(y1), p(x0), p(y1));
            let listed: Vec<String> = listed.iter().chain(&["J1.1"]).map(|s| format!(r#""{s}""#)).collect();
            format!(
                r#"{{"uuid":"z{i}","net":{net},"layers":[{l}],"pads":[{}],"vias":[],"clearance":200000,"min_thickness":250000,
                    "thermal_gap":500000,"spoke_width":500000,"pad_connection":2,"fills":[{{"layer":{l},"outer":{ring}}}]}}"#,
                listed.join(",")
            )
        })
        .collect();
    let s = format!(
        r#"{{"units":"nm","board":"t",
            "layers":[{{"id":0,"name":"F.Cu","kind":"signal"}},{{"id":2,"name":"B.Cu","kind":"signal"}}],
            "nets":[{{"code":1,"name":"GND"}},{{"code":2,"name":"A"}},{{"code":3,"name":"B"}},{{"code":4,"name":"N4"}},{{"code":5,"name":"N5"}},{{"code":6,"name":"N6"}},{{"code":7,"name":"N7"}},{{"code":8,"name":"N8"}},{{"code":9,"name":"N9"}},{{"code":10,"name":"N10"}},{{"code":11,"name":"N11"}},{{"code":12,"name":"N12"}}],
            "pads":[{}],"pours":[{}],"outline":[{}],
            "rules":{{"default":{{"clearance":200000,"width":250000}},"min_connection":127000,"max_error":5000,"per_net":{{}}}}}}"#,
        pj.join(","),
        zj.join(","),
        segs.join(",")
    );
    BoardModel::from_json(&s).unwrap()
}

fn vias(items: &[Item]) -> Vec<(f64, f64)> {
    items.iter().filter_map(|i| if let Item::Via(v) = i { Some((v.at.x as f64 / MM, v.at.y as f64 / MM)) } else { None }).collect()
}

fn opts(f: Fanout) -> Options {
    Options { plane_fanout: f, ..Options::default() }
}

/// The pads of `m` (by "REF.NUM") with a pad-to-pour connection.
fn pour_conns(m: &BoardModel, o: &Options) -> BTreeSet<String> {
    let d = decompose(m, o, &[0, 2]);
    d.connections
        .iter()
        .filter_map(|c| match (&c.from.kind, &c.to.kind) {
            (TermKind::Pad(p), TermKind::Pour(_)) => Some(format!("{}.{}", m.pads[*p].ref_, m.pads[*p].number)),
            _ => None,
        })
        .collect()
}

/// Both GND pads lie in the F.Cu GND fill, which joins them (listed); a B.Cu GND pour lies below
/// C1.1 only. "all": C1.1 gets a pad-to-pour connection (its own fan-out via), C2.1 none (no pour
/// below it, it keeps the fill's join); "never": neither (before pour-pads).
#[test]
fn a_fill_joined_pad_over_a_pour_gets_its_own_connection() {
    let m = board(20.0, 20.0, &[("C1", "1", 1, 5.0, 10.0, 1.0, 1.0), ("C2", "1", 1, 15.0, 10.0, 1.0, 1.0)], &[(1, 0, 0.5, 0.5, 19.5, 19.5, &["C1.1", "C2.1"]), (1, 2, 0.5, 0.5, 9.5, 19.5, &[])]);
    assert_eq!(pour_conns(&m, &opts(Fanout::All)), BTreeSet::from(["C1.1".to_string()]));
    assert!(pour_conns(&m, &opts(Fanout::Never)).is_empty());
    // pour_kept (the plane stage found no site): back to the fill's join
    let d = decompose_with(&m, &opts(Fanout::All), &[0, 2], &BTreeSet::new(), &BTreeSet::from([0usize]));
    assert!(d.connections.is_empty(), "{:?}", d.connections.len());
}

/// "at_risk": a pin-row pad, with a foreign pad of its (3+ pad) footprint within one via
/// diameter plus 2 clearances (U1.2 between U1.1 / U1.3 at 0.5 mm pitch); a lone 2-pad part's GND
/// pad (C1, 3 mm apart) is not at risk, but gets its via under "all".
#[test]
fn at_risk_names_pin_row_pads_only() {
    let pads = [
        ("U1", "1", 2, 9.5, 10.0, 0.3, 1.2),
        ("U1", "2", 1, 10.0, 10.0, 0.3, 1.2),
        ("U1", "3", 3, 10.5, 10.0, 0.3, 1.2),
        ("C1", "1", 1, 4.0, 4.0, 1.0, 1.0),
        ("C1", "2", 2, 7.0, 4.0, 1.0, 1.0),
    ];
    let m = board(20.0, 20.0, &pads, &[(1, 0, 0.5, 0.5, 19.5, 19.5, &["U1.2", "C1.1"]), (1, 2, 0.5, 0.5, 19.5, 19.5, &[])]);
    assert_eq!(pour_conns(&m, &opts(Fanout::AtRisk)), BTreeSet::from(["U1.2".to_string()]));
    assert_eq!(pour_conns(&m, &opts(Fanout::All)), BTreeSet::from(["U1.2".to_string(), "C1.1".to_string()]));
}

/// "at_risk" (lead 2026-12-06): a 2-pad part's own other pad is no foreign pad (C1, 0402-like, 0.5
/// mm gap, inside the reach: not at risk); a 2-pad part's GND pad between pads of two other parts
/// on opposite sides is (R1.1), one such pad on one side only is not (R2.1: X3 opposite its own
/// other pad R2.2, both inside the reach; vfy F5, mutant V3 counts R2.2 as foreign).
#[test]
fn at_risk_skips_a_two_pad_part_unless_squeezed_from_both_sides() {
    let pads = [
        ("C1", "1", 1, 4.0, 4.0, 0.5, 0.5),
        ("C1", "2", 2, 5.0, 4.0, 0.5, 0.5),
        ("R1", "1", 1, 10.0, 15.0, 0.5, 0.5),
        ("R1", "2", 2, 11.5, 15.0, 0.5, 0.5),
        ("X1", "1", 2, 10.0, 14.3, 0.4, 0.4),
        ("X2", "1", 3, 10.0, 15.7, 0.4, 0.4),
        ("R2", "1", 1, 15.0, 5.0, 0.5, 0.5),
        ("R2", "2", 2, 16.0, 5.0, 0.5, 0.5),
        ("X3", "1", 2, 14.3, 5.0, 0.4, 0.4),
    ];
    let m = board(20.0, 20.0, &pads, &[(1, 0, 0.5, 0.5, 19.5, 19.5, &["C1.1", "R1.1", "R2.1"]), (1, 2, 0.5, 0.5, 19.5, 19.5, &[])]);
    assert_eq!(pour_conns(&m, &opts(Fanout::AtRisk)), BTreeSet::from(["R1.1".to_string()]));
    assert_eq!(pour_conns(&m, &opts(Fanout::All)), BTreeSet::from(["C1.1".to_string(), "R1.1".to_string(), "R2.1".to_string()]));
}

/// "auto" (user 2026-12-06, vfy F6): the 2-layer board gets "never" (no fan-out, not even the pin
/// row's U1.2, which "at_risk" names), the same board with 4 copper layers gets "all" (U1.2 and C1.1).
#[test]
fn auto_is_never_on_two_layers_and_all_on_four() {
    let pads = [
        ("U1", "1", 2, 9.5, 10.0, 0.3, 1.2),
        ("U1", "2", 1, 10.0, 10.0, 0.3, 1.2),
        ("U1", "3", 3, 10.5, 10.0, 0.3, 1.2),
        ("C1", "1", 1, 4.0, 4.0, 1.0, 1.0),
        ("C1", "2", 2, 7.0, 4.0, 1.0, 1.0),
    ];
    let mut m = board(20.0, 20.0, &pads, &[(1, 0, 0.5, 0.5, 19.5, 19.5, &["U1.2", "C1.1"]), (1, 2, 0.5, 0.5, 19.5, 19.5, &[])]);
    assert_eq!(Options::default().plane_fanout, Fanout::Auto);
    assert!(pour_conns(&m, &Options::default()).is_empty());
    assert_eq!(pour_conns(&m, &opts(Fanout::AtRisk)), BTreeSet::from(["U1.2".to_string()]), "at_risk stays an explicit mode");
    for (id, name) in [(4, "In1.Cu"), (6, "In2.Cu")] {
        m.layers.push(topor_engine::model::Layer { id, name: name.into(), kind: "signal".into(), routable: true });
    }
    assert_eq!(pour_conns(&m, &Options::default()), BTreeSet::from(["U1.2".to_string(), "C1.1".to_string()]));
}

/// The route: C1.1's own via stands next to the pad (nearest site, not in it) and lands in the
/// B.Cu pour; the counters name the rung. "never": no via.
#[test]
fn the_fanout_via_sits_next_to_the_pad() {
    let m = board(20.0, 20.0, &[("C1", "1", 1, 10.0, 10.0, 1.0, 1.0)], &[(1, 0, 0.5, 0.5, 19.5, 19.5, &["C1.1"]), (1, 2, 0.5, 0.5, 19.5, 19.5, &[])]);
    let r = route_with(&m, &opts(Fanout::All), &RunControl::new());
    let v = vias(&r.items);
    assert_eq!(v.len(), 1, "{:?}", r.warnings);
    let d = (v[0].0 - 10.0).hypot(v[0].1 - 10.0);
    assert!(d > 0.5 && d < 1.3, "via {v:?} at {d} mm from the pad centre");
    let c = r.counters.as_ref().expect("counters").plane_stubs.clone();
    assert_eq!((c.own_via, c.shared, c.track, c.none, c.exit_intrusions), (1, 0, 0, 0, 0));
    let n = route_with(&m, &opts(Fanout::Never), &RunControl::new());
    assert!(vias(&n.items).is_empty());
}

/// No via site (the B.Cu fill below C1.1 is smaller than the pad) and no own-layer fill within
/// 3 mm (the listed F.Cu fill lies 5 mm away): the pad stays joined by its spokes, with a warning,
/// and gets no signal connection or far terminal.
#[test]
fn a_pad_with_no_via_room_stays_joined_by_its_spokes() {
    let m = board(30.0, 20.0, &[("C1", "1", 1, 10.0, 10.0, 1.0, 1.0)], &[(1, 0, 16.0, 0.5, 29.5, 19.5, &["C1.1"]), (1, 2, 9.8, 9.8, 10.2, 10.2, &[])]);
    let r = route_with(&m, &opts(Fanout::All), &RunControl::new());
    assert!(vias(&r.items).is_empty(), "{:?}", r.items);
    assert!(r.warnings.iter().any(|w| w.contains("pour pad C1.1") && w.contains("spokes only")), "{:?}", r.warnings);
    assert!(!r.warnings.iter().any(|w| w.contains("C1.1") && (w.contains("signal connection") || w.contains("instead (planes as terminals)"))), "{:?}", r.warnings);
    assert_eq!(r.counters.as_ref().map(|c| c.plane_stubs.none), Some(1));
}

/// A 0805-like part C1 (pads 1.0 x 1.45 mm, 1.9 mm apart: no via fits between them): the GND
/// pad's via goes off its outer long side (user 2026-12-05).
#[test]
fn a_two_pad_part_gets_its_via_off_the_outer_long_side() {
    let m = board(20.0, 20.0, &[("C1", "1", 1, 9.05, 10.0, 1.0, 1.45), ("C1", "2", 2, 10.95, 10.0, 1.0, 1.45)], &[(1, 0, 0.5, 0.5, 19.5, 19.5, &["C1.1"]), (1, 2, 0.5, 0.5, 19.5, 19.5, &[])]);
    // "all": on this 2-layer board "auto" (never) gives it no fan-out
    let r = route_with(&m, &opts(Fanout::All), &RunControl::new());
    let v = vias(&r.items);
    assert_eq!(v.len(), 1, "{:?}", r.warnings);
    assert!(v[0].0 < 9.05 - 0.5 && (v[0].1 - 10.0).abs() < 0.3, "via {v:?} off the outer long side of C1.1");
}

/// The via lands in the pour below the pad: the B.Cu GND pour covers only x < 10.2 mm (C1.1 at
/// x = 10 stands over its edge), the F.Cu one the whole board; the via goes left, over B.Cu, not
/// up, down or right where only part of it (or none) stands in the B.Cu fill.
#[test]
fn the_fanout_via_lands_in_the_pour_below() {
    let m = board(20.0, 20.0, &[("C1", "1", 1, 10.0, 10.0, 1.0, 1.0)], &[(1, 0, 0.5, 0.5, 19.5, 19.5, &["C1.1"]), (1, 2, 0.5, 0.5, 10.2, 19.5, &[])]);
    let r = route_with(&m, &opts(Fanout::All), &RunControl::new());
    let v = vias(&r.items);
    assert_eq!(v.len(), 1, "{:?}", r.warnings);
    assert!(v[0].0 < 10.0 - 0.05, "via {v:?} over the B.Cu pour");
}

/// A 0.55 mm pin row U1 (A, GND, B; pads 0.3 x 1.2 mm) whose signals leave upwards (KiCad frame,
/// to TP pads 4 mm up): U1.2's fan-out via stays out of their exit rectangles and off their straight
/// fan-out courses: it goes down (r3, `fanout_course_cost = 2`). Control, the default 0 (r4): the equally
/// near site up wins the tie, between A's and B's courses, with no course count or warning (the
/// term is off; vfy F2). The exits alone (0.45 mm, in line with the pads) never reach a legal
/// site: no intrusion either way.
#[test]
fn the_fanout_via_keeps_out_of_the_signal_exits() {
    let pads = [
        ("U1", "1", 2, 9.45, 10.0, 0.3, 1.2),
        ("U1", "2", 1, 10.0, 10.0, 0.3, 1.2),
        ("U1", "3", 3, 10.55, 10.0, 0.3, 1.2),
        ("TA", "1", 2, 9.45, 6.0, 0.6, 0.6),
        ("TB", "1", 3, 10.55, 6.0, 0.6, 0.6),
    ];
    let m = board(20.0, 20.0, &pads, &[(1, 0, 0.5, 0.5, 19.5, 19.5, &["U1.2"]), (1, 2, 0.5, 0.5, 19.5, 19.5, &[])]);
    let gnd = |o: &Options| {
        let r = route_with(&m, o, &RunControl::new());
        let v = vias(&r.items);
        assert_eq!(v.len(), 1, "{:?}", r.warnings);
        let c = &r.counters.as_ref().expect("counters").plane_stubs;
        let warned = r.warnings.iter().any(|w| w.contains("fanout_course_cost"));
        assert_eq!(warned, c.course_intrusions > 0, "a course warning per counted stub: {:?}", r.warnings);
        (v[0], c.exit_intrusions, c.course_intrusions)
    };
    let (v, n, k) = gnd(&Options { plane_fanout_course_cost: 2.0, ..opts(Fanout::All) });
    // fanout-via-size: the rings start at the pad edge (0.6 mm up and down), so the site up at the
    // courses' end (2 mm, course weight 0) is on the ring and ties with the nearest one down
    assert!(n == 0 && k == 0 && (v.1 > 10.0 + 0.6 || v.1 <= 10.0 - 2.0 + 1e-6), "via {v:?} off the courses: down, or up past their 2 mm ({n} {k})");
    // the default since r4 (course price off until action 9)
    let (v0, n0, k0) = gnd(&opts(Fanout::All));
    assert!(n0 == 0 && k0 == 0 && v0.1 < 10.0 - 0.6, "control: unpriced and uncounted, the site up between the courses ({v0:?} {n0} {k0})");
}

/// vfy F6: on 2 layers "auto" is "never" in the plane stage too (no exit or course prices for the
/// plane stubs main places). The row of the test above with no F.Cu GND fill: U1.2 gets main's
/// plane stub. With the course price on, "all" moves its via off A's and B's courses (down, or up
/// past their 2 mm);
/// "auto" leaves it at main's site, up, as "never" does.
#[test]
fn auto_on_two_layers_prices_the_plane_stubs_as_never() {
    let pads = [
        ("U1", "1", 2, 9.45, 10.0, 0.3, 1.2),
        ("U1", "2", 1, 10.0, 10.0, 0.3, 1.2),
        ("U1", "3", 3, 10.55, 10.0, 0.3, 1.2),
        ("TA", "1", 2, 9.45, 6.0, 0.6, 0.6),
        ("TB", "1", 3, 10.55, 6.0, 0.6, 0.6),
    ];
    let m = board(20.0, 20.0, &pads, &[(1, 2, 0.5, 0.5, 19.5, 19.5, &[])]);
    let via = |f: Fanout| {
        let r = route_with(&m, &Options { plane_fanout_course_cost: 2.0, ..opts(f) }, &RunControl::new());
        let v = vias(&r.items);
        assert_eq!(v.len(), 1, "{f:?}: {:?}", r.warnings);
        v[0]
    };
    let (auto, never, all) = (via(Fanout::Auto), via(Fanout::Never), via(Fanout::All));
    assert!(never.1 < 10.0 - 0.6, "main's site, up: {never:?}");
    assert_eq!(auto, never, "auto on 2 layers = never");
    assert!(all != never && (all.1 > 10.0 + 0.6 || all.1 <= 10.0 - 2.0 + 1e-6), "control: all prices the courses, off them (down, or up past their 2 mm): {all:?} vs {never:?}");
}

/// vfy pour-pads F4 (mutant V8: the resite's via test by the owner's pours on any layer): three
/// fan-out GND pads round (12, 12), 1.5 mm out at 120 degrees, joined by the F.Cu GND fill; the
/// B.Cu GND fill below them has a slot (x 11.5-12.5) from the bottom edge up to y 11.4, so the
/// pads' Weber point stands on F.Cu fill only. Shares are free (`fanout_share_excess = 0`): the
/// pads share, and the resite moves the shared via toward the centre only as far as every
/// member's via test allows: it stays in the B.Cu fill, off the slot.
#[test]
fn a_shared_fanout_via_stays_over_the_pour_below_its_members() {
    let a = |deg: f64| {
        let r = deg.to_radians();
        (12.0 + 1.5 * r.cos(), 12.0 + 1.5 * r.sin())
    };
    let (p1, p2, p3) = (a(-90.0), a(30.0), a(150.0));
    let pads = [("R1", "1", 1, p1.0, p1.1, 1.0, 1.0), ("R2", "1", 1, p2.0, p2.1, 1.0, 1.0), ("R3", "1", 1, p3.0, p3.1, 1.0, 1.0)];
    let mut m = board(24.0, 24.0, &pads, &[(1, 0, 0.5, 0.5, 23.5, 23.5, &["R1.1", "R2.1", "R3.1"]), (1, 2, 0.5, 0.5, 23.5, 23.5, &[])]);
    // the model's frame has y up (KiCad's y negated)
    let pt = |x: f64, y: f64| topor_engine::model::Pt { x: (x * MM) as i64, y: -(y * MM) as i64 };
    m.pours[1].fills[0].outer = [(0.5, 0.5), (23.5, 0.5), (23.5, 23.5), (12.5, 23.5), (12.5, 11.4), (11.5, 11.4), (11.5, 23.5), (0.5, 23.5)].iter().map(|&(x, y)| pt(x, y)).collect();
    let r = route_with(&m, &Options { plane_fanout_share_excess: 0.0, ..opts(Fanout::All) }, &RunControl::new());
    let v = vias(&r.items);
    assert!(!v.is_empty() && v.len() < 3, "the pads share (premise): {v:?} {:?}", r.warnings);
    let c = r.counters.as_ref().expect("counters").plane_stubs.clone();
    assert!(c.shared > 0, "{c:?}");
    // the via disc (0.3 mm or less) clear of the slot
    for &(x, y) in &v {
        assert!(!(x > 11.5 - 0.3 && x < 12.5 + 0.3 && y > 11.4 - 0.3), "via ({x:.3}, {y:.3}) over the slot: no B.Cu fill below");
    }
}

/// A GND pin flanked by the two pins of one diff pair (A = P left, B = N right; lead 2026-12-05,
/// qm U3's TMDS pins): no fan-out, the pair passes on both sides. Without the pair rule it gets one.
#[test]
fn a_pad_flanked_by_a_diff_pair_gets_no_fanout() {
    let pads = [("U1", "1", 2, 9.5, 10.0, 0.3, 1.2), ("U1", "2", 1, 10.0, 10.0, 0.3, 1.2), ("U1", "3", 3, 10.5, 10.0, 0.3, 1.2)];
    let mut m = board(20.0, 20.0, &pads, &[(1, 0, 0.5, 0.5, 19.5, 19.5, &["U1.2"]), (1, 2, 0.5, 0.5, 19.5, 19.5, &[])]);
    assert_eq!(pour_conns(&m, &opts(Fanout::All)), BTreeSet::from(["U1.2".to_string()]), "control: no pair");
    m.rules.diff_pairs = vec![serde_json::from_value(serde_json::json!({"p": 2, "n": 3, "p_name": "A", "n_name": "B"})).expect("pair rule")];
    assert!(pour_conns(&m, &opts(Fanout::All)).is_empty());
}

/// vfy-pour-pads V11 (r6 carve-out; the core's placing derives `pour_terms` from the
/// far-terminal connections): GND pads C2..C5 lie off the pours, each planned to the far terminal
/// of the B.Cu pour z1 (`never`, 2 layers; C1 sits in the F.Cu fill z2, z0 is a small F.Cu piece).
/// When C5.1's wire is laid again, C5.1 and the terminal are one part only through the far-terminal
/// wires, so the carve-out keeps it from the search for a part still apart: its reported ends are
/// C5.1 > C2.1. With no pour terminals in the derivation (V11) that search sends it to the
/// terminal's part (C5.1 > pour:z1). Measured with a probe of the variants: the pad ends `x.a` as
/// the set (V12) give C5.1 > C2.1 as well (see reports/test-gaps-7-10-*.md).
#[test]
fn a_wire_joined_only_through_a_pour_terminal_is_laid_pad_to_pad() {
    let pads = [("C1", "1", 1, 6.12, 5.12, 1.0, 1.0), ("C2", "1", 1, 3.62, 12.20, 1.0, 1.0), ("C3", "1", 1, 6.24, 16.30, 1.0, 1.0), ("C4", "1", 1, 12.40, 10.56, 1.0, 1.0), ("C5", "1", 1, 5.74, 13.07, 1.0, 1.0)];
    let m = board(20.0, 20.0, &pads, &[(1, 0, 11.62, 1.49, 15.05, 3.07, &[]), (1, 2, 6.53, 4.71, 13.07, 9.15, &[]), (1, 0, 5.82, 3.84, 13.02, 8.52, &["C1.1"])]);
    let mut val = serde_json::to_value(opts(Fanout::Never)).unwrap();
    val["runs"] = serde_json::json!(1);
    val["topo_rounds"] = serde_json::json!(1);
    let o = Options::from_value(val).unwrap();
    let planned: BTreeSet<String> = decompose(&m, &o, &[0, 2]).connections.iter().map(|c| format!("{}>{}", c.from.label, c.to.label)).collect();
    assert_eq!(planned, ["C2.1", "C3.1", "C4.1", "C5.1"].iter().map(|p| format!("{p}>pour:z1")).collect(), "setup: four far-terminal wires");
    let r = route_with(&m, &o, &RunControl::new());
    let ends: BTreeSet<String> = r.connections.iter().map(|c| format!("{}>{}", c.from.label, c.to.label)).collect();
    assert_eq!(r.failed + r.partial, 0, "{ends:?}");
    assert!(ends.contains("C5.1>C2.1"), "C5.1 is laid pad to pad: {ends:?}");
    // The ghost length is the real-ends C5-C2 pad centre distance (not the planned far terminal's).
    let c = r.connections.iter().find(|c| format!("{}>{}", c.from.label, c.to.label) == "C5.1>C2.1").unwrap();
    let want = (2.12f64).hypot(0.87) * MM;
    let got = c.ghost_len_nm.expect("ghost_len_nm") as f64;
    assert!((got - want).abs() < 0.01 * MM, "ghost {got} vs pad distance {want}");
}


/// fanout-via-size: net class via 0.8 / 0.4 mm and one smaller Board Setup via 0.45 / 0.25 mm.
fn two_sizes(m: &mut BoardModel) {
    m.rules.default.via_d = 800_000;
    m.rules.default.via_drill = 400_000;
    m.rules.min_via_drill = 250_000;
    m.rules.predefined_vias = vec![[450_000, 250_000], [800_000, 400_000]];
}

/// The own via of the route's one stub (x, y, diameter) and the plane stub counters.
fn own_via(m: &BoardModel, o: &Options) -> ((f64, f64, f64), topor_engine::route::PlaneRungs) {
    let r = route_with(m, o, &RunControl::new());
    let v: Vec<(f64, f64, f64)> = r.items.iter().filter_map(|i| if let Item::Via(v) = i { Some((v.at.x as f64 / MM, v.at.y as f64 / MM, v.d as f64 / MM)) } else { None }).collect();
    assert_eq!(v.len(), 1, "{v:?} {:?}", r.warnings);
    (v[0], r.counters.expect("counters").plane_stubs)
}

/// A 0.5 mm pin row U1 (pads 0.25 x 1.2 mm, GND in the middle) with a pair of foreign pads 1.3 mm
/// past the pin tips on both sides, 0.7 mm apart (user 2026-12-07, review marks 03.2 / 09.4): the
/// 0.8 mm class via (crowd disc + clearance) fits only beyond them, 3.3 mm out; the 0.45 mm via fits
/// between the pin tips and them, 1.2 mm out, and wins (1.2 + 2 x 0.35 < 3.3). Before: the class via
/// far out (the first size with a site won).
#[test]
fn a_smaller_via_wins_where_the_class_via_fits_only_far_out() {
    let mut pads: Vec<PadSpec> = Vec::new();
    let names = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
    for (k, n) in names.iter().enumerate() {
        pads.push(("U1", n, if k == 4 { 1 } else { 2 + (k % 2) as i32 }, 8.0 + 0.5 * k as f64, 10.0, 0.25, 1.2));
    }
    for (r, y) in [("X1", 12.2), ("X2", 7.8)] {
        pads.push((r, "1", 2, 9.35, y, 0.6, 0.6));
        pads.push((r, "2", 3, 10.65, y, 0.6, 0.6));
    }
    let mut m = board(20.0, 20.0, &pads, &[(1, 0, 0.5, 0.5, 19.5, 19.5, &["U1.5"]), (1, 2, 0.5, 0.5, 19.5, 19.5, &[])]);
    two_sizes(&mut m);
    let ((x, y, d), c) = own_via(&m, &opts(Fanout::All));
    let dist = (x - 10.0).hypot(y - 10.0);
    assert!(d < 0.5 && (x - 10.0).abs() < 0.05 && dist < 1.4, "small via between the pin tips and X1/X2: ({x:.3}, {y:.3}) d {d}");
    assert_eq!(c.via_sizes.keys().collect::<Vec<_>>(), vec!["0.45/0.25"], "{c:?}");
    assert_eq!(c.stub_um_max, (dist * 1e3).round() as u64);
    // the class via alone (no smaller Board Setup via): beyond X1 / X2
    m.rules.predefined_vias.clear();
    let ((_, y0, d0), _) = own_via(&m, &opts(Fanout::All));
    assert!(d0 > 0.7 && (y0 - 10.0).abs() > 3.0, "class via beyond X1/X2: y {y0:.3}");
}

/// Open space: a 0.5 x 0.5 mm GND pad. The 0.45 mm via would stand 0.1-0.2 mm closer, less than
/// its price (2 x 0.35 mm): the class via wins. With `small_via_mm = 0` the closer small via wins.
/// A 1.0 x 1.0 mm pad: pi x 0.25 = 0.79 mm < its narrow side, so the small via is not allowed even
/// at price 0 (user rule pi x drill >= pad width).
#[test]
fn the_class_via_wins_in_open_space_and_on_a_wide_pad() {
    let at = |w: f64, small: f64| {
        let mut m = board(20.0, 20.0, &[("C1", "1", 1, 10.0, 10.0, w, w)], &[(1, 0, 0.5, 0.5, 19.5, 19.5, &["C1.1"]), (1, 2, 0.5, 0.5, 19.5, 19.5, &[])]);
        two_sizes(&mut m);
        let ((x, y, d), c) = own_via(&m, &Options { plane_small_via_mm: small, ..opts(Fanout::All) });
        (d, (x - 10.0).hypot(y - 10.0), c)
    };
    let (d, dist, c) = at(0.5, 2.0);
    assert!(d > 0.7 && dist < 0.8, "class via next to the pad: d {d} at {dist:.3}");
    assert_eq!(c.via_sizes.get("0.80/0.40"), Some(&1));
    let (d, dist, _) = at(0.5, 0.0);
    assert!(d < 0.5 && dist < 0.65, "price 0: the closer small via: d {d} at {dist:.3}");
    let (d, _, _) = at(1.0, 0.0);
    assert!(d > 0.7, "1 mm pad: pi x 0.25 mm < 1 mm, class via only: d {d}");
}

/// The ring starts at the pad edge: a 0.25 x 1.2 mm pad alone gets its via beside its narrow
/// side (0.125 + 0.4 mm from the centre, on the 0.1 mm step), not past its circumradius (0.61 mm).
#[test]
fn the_site_ring_starts_at_the_pad_edge() {
    let m = board(20.0, 20.0, &[("C1", "1", 1, 10.0, 10.0, 0.25, 1.2)], &[(1, 0, 0.5, 0.5, 19.5, 19.5, &["C1.1"]), (1, 2, 0.5, 0.5, 19.5, 19.5, &[])]);
    let ((x, y, _), _) = own_via(&m, &opts(Fanout::All));
    let dist = (x - 10.0).hypot(y - 10.0);
    assert!(dist < 0.61, "via beside the narrow side: ({x:.3}, {y:.3}) at {dist:.3}");
    // ... but never dipping into the pad: a 3 x 2 mm pad's 0.8 mm via stands clear of its long side
    // (the stitch rule; seen in fanout_via_wide: the via half over the pad, 1.1 mm from its centre)
    let m = board(20.0, 20.0, &[("L1", "1", 1, 10.0, 10.0, 3.0, 2.0)], &[(1, 0, 0.5, 0.5, 19.5, 19.5, &["L1.1"]), (1, 2, 0.5, 0.5, 19.5, 19.5, &[])]);
    let ((x, y, d), _) = own_via(&m, &opts(Fanout::All));
    assert!((y - 10.0).abs() >= 1.0 + 0.5 * d - 1e-6 && (y - 10.0).abs() < 1.0 + 0.5 * d + 0.15, "via clear of the pad, next to its long side: ({x:.3}, {y:.3})");
}

/// Two foreign-net pads in the gap between the pin tips and C1, either side of U1.5's lane: with
/// 45 degree stubs the pin otherwise escapes by an elbow (straight out of the row, then the
/// diagonal past C1) to a via site of its own (stub-angles r6).
const BLOCK_ELBOW: [PadSpec<'static>; 2] = [("X1", "1", 2, 9.35, 8.85, 0.3, 0.3), ("X1", "2", 3, 10.65, 8.85, 0.3, 0.3)];

/// User 2026-12-07 (b): the GND pin U1.5 of a 0.5 mm row has no via site (the B.Cu GND fill below
/// it is a 0.3 mm strip, the rest of the fill lies past its decoupling cap C1, where every straight
/// stub from the pin is blocked by the neighbour pins or by C1 itself) and no via to share in a
/// straight line. It joins C1.1's via by a stub from its centre to C1.1's centre (traces end at pad
/// centre). Before: a track into the F.Cu fill (RCA A1); with the fix alone: spokes only.
#[test]
fn a_fanout_pad_with_no_site_joins_its_decoupling_caps_via() {
    let mut pads: Vec<PadSpec> = Vec::new();
    let names = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
    for (k, n) in names.iter().enumerate() {
        pads.push(("U1", n, if k == 4 { 1 } else { 2 + (k % 2) as i32 }, 8.0 + 0.5 * k as f64, 10.0, 0.25, 1.2));
    }
    pads.push(("C1", "1", 1, 10.0, 8.0, 0.6, 0.5));
    pads.push(("C1", "2", 3, 10.0, 7.0, 0.6, 0.5));
    pads.extend(BLOCK_ELBOW);
    let mut m = board(20.0, 20.0, &pads, &[(1, 0, 0.5, 0.5, 19.5, 19.5, &["U1.5", "C1.1"]), (1, 2, 0.5, 0.5, 19.5, 19.5, &[])]);
    let pt = |x: f64, y: f64| topor_engine::model::Pt { x: (x * MM) as i64, y: -(y * MM) as i64 };
    m.pours[1].fills[0].outer = [(0.5, 0.5), (19.5, 0.5), (19.5, 8.25), (10.15, 8.25), (10.15, 10.5), (9.85, 10.5), (9.85, 8.25), (0.5, 8.25)].iter().map(|&(x, y)| pt(x, y)).collect();
    let r = route_with(&m, &opts(Fanout::All), &RunControl::new());
    let c = r.counters.as_ref().expect("counters").plane_stubs.clone();
    assert_eq!((c.own_via, c.pad_join, c.track, c.none), (1, 1, 0, 0), "{c:?} {:?}", r.warnings);
    assert!(r.warnings.iter().any(|w| w.contains("pour pad U1.5") && w.contains("joined to the via of C1.1")), "{:?}", r.warnings);
    // the join stub: C1.1's centre to U1.5's centre (KiCad frame)
    let joined = r.items.iter().any(|i| match i {
        Item::Track(t) => {
            let topor_engine::geom::quant::TrackPrim::Seg { a, b } = t.prim else { return false };
            // track primitives are in the model frame (y up): compare |y|
            let k = |p: topor_engine::geom::quant::IVec2| (f64::from(p.x) / MM, f64::from(p.y).abs() / MM);
            let (a, b) = (k(a), k(b));
            let near = |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).abs() < 1e-3 && (p.1 - q.1).abs() < 1e-3;
            (near(a, (10.0, 8.0)) && near(b, (10.0, 10.0))) || (near(b, (10.0, 8.0)) && near(a, (10.0, 10.0)))
        }
        _ => false,
    });
    assert!(joined, "{:?}", r.items);
}

/// stub-angles r6b (user 2026-12-07): the join competes on price. The fixture above without the two blocking pads:
/// U1.5 has an own via site by a 45 degree elbow past C1 (2.4 mm of stub and a whole via), but the stub to C1.1's
/// centre (2.0 mm) plus half of C1.1's via is cheaper. C1.1 is placed first (2-pad parts go first) and keeps its via.
#[test]
fn a_fanout_pad_joins_its_decoupling_caps_via_when_that_is_cheaper_than_its_own_via() {
    let mut pads: Vec<PadSpec> = Vec::new();
    let names = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
    for (k, n) in names.iter().enumerate() {
        pads.push(("U1", n, if k == 4 { 1 } else { 2 + (k % 2) as i32 }, 8.0 + 0.5 * k as f64, 10.0, 0.25, 1.2));
    }
    pads.push(("C1", "1", 1, 10.0, 8.0, 0.6, 0.5));
    pads.push(("C1", "2", 3, 10.0, 7.0, 0.6, 0.5));
    let mut m = board(20.0, 20.0, &pads, &[(1, 0, 0.5, 0.5, 19.5, 19.5, &["U1.5", "C1.1"]), (1, 2, 0.5, 0.5, 19.5, 19.5, &[])]);
    let pt = |x: f64, y: f64| topor_engine::model::Pt { x: (x * MM) as i64, y: -(y * MM) as i64 };
    m.pours[1].fills[0].outer = [(0.5, 0.5), (19.5, 0.5), (19.5, 8.25), (10.15, 8.25), (10.15, 10.5), (9.85, 10.5), (9.85, 8.25), (0.5, 8.25)].iter().map(|&(x, y)| pt(x, y)).collect();
    let r = route_with(&m, &opts(Fanout::All), &RunControl::new());
    let c = r.counters.as_ref().expect("counters").plane_stubs.clone();
    assert_eq!((c.own_via, c.shared, c.pad_join, c.stub_off_grid), (1, 0, 1, 0), "{c:?} {:?}", r.warnings);
    assert!(r.warnings.iter().any(|w| w.contains("pour pad U1.5") && w.contains("cheaper than a via of its own")), "{:?}", r.warnings);
}

/// The same pin with C1.1 on another net: no via site and no passive pad's via to join, so the
/// track into its own-layer fill is the last fallback before its spokes alone (lead 2026-12-07,
/// never drop: qm ADV7511.18, whose spokes the routes cut).
#[test]
fn a_fanout_pad_with_no_site_and_no_pad_to_join_takes_the_track() {
    let mut pads: Vec<PadSpec> = Vec::new();
    let names = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
    for (k, n) in names.iter().enumerate() {
        pads.push(("U1", n, if k == 4 { 1 } else { 2 + (k % 2) as i32 }, 8.0 + 0.5 * k as f64, 10.0, 0.25, 1.2));
    }
    pads.push(("C1", "1", 4, 10.0, 8.0, 0.6, 0.5));
    pads.push(("C1", "2", 3, 10.0, 7.0, 0.6, 0.5));
    pads.extend(BLOCK_ELBOW);
    let mut m = board(20.0, 20.0, &pads, &[(1, 0, 0.5, 0.5, 19.5, 19.5, &["U1.5"]), (1, 2, 0.5, 0.5, 19.5, 19.5, &[])]);
    let pt = |x: f64, y: f64| topor_engine::model::Pt { x: (x * MM) as i64, y: -(y * MM) as i64 };
    m.pours[1].fills[0].outer = [(0.5, 0.5), (19.5, 0.5), (19.5, 8.25), (10.15, 8.25), (10.15, 10.5), (9.85, 10.5), (9.85, 8.25), (0.5, 8.25)].iter().map(|&(x, y)| pt(x, y)).collect();
    let r = route_with(&m, &opts(Fanout::All), &RunControl::new());
    let c = r.counters.as_ref().expect("counters").plane_stubs.clone();
    assert_eq!((c.own_via, c.pad_join, c.track, c.fanout_track, c.none), (0, 0, 1, 1, 0), "{c:?} {:?}", r.warnings);
    assert!(r.warnings.iter().any(|w| w.contains("pour pad U1.5") && w.contains("joined by a track into its own-layer pour")), "{:?}", r.warnings);
}

/// The Board Setup minimum through hole is the real hole floor (user 2026-12-07): the row above
/// with a 0.4 / 0.2 mm pre-defined via. Board minimum 0.3 mm: never that via (nor through a custom
/// rule allowing 0.2 mm), the class via far out; board minimum 0.2 mm: the 0.2 mm via near the pin.
#[test]
fn the_board_minimum_hole_is_the_floor_of_every_via_size() {
    let mut pads: Vec<PadSpec> = Vec::new();
    let names = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
    for (k, n) in names.iter().enumerate() {
        pads.push(("U1", n, if k == 4 { 1 } else { 2 + (k % 2) as i32 }, 8.0 + 0.5 * k as f64, 10.0, 0.25, 1.2));
    }
    for (r, y) in [("X1", 12.2), ("X2", 7.8)] {
        pads.push((r, "1", 2, 9.35, y, 0.6, 0.6));
        pads.push((r, "2", 3, 10.65, y, 0.6, 0.6));
    }
    let mut m = board(20.0, 20.0, &pads, &[(1, 0, 0.5, 0.5, 19.5, 19.5, &["U1.5"]), (1, 2, 0.5, 0.5, 19.5, 19.5, &[])]);
    two_sizes(&mut m);
    m.rules.predefined_vias = vec![[400_000, 200_000], [800_000, 400_000]];
    m.rules.min_annular = 100_000;
    m.rules.min_via_drill = 300_000;
    // the plane stub's via sizes (the signal wires of the row's other nets may take vias too)
    let sizes = |m: &BoardModel| route_with(m, &opts(Fanout::All), &RunControl::new()).counters.expect("counters").plane_stubs.via_sizes.into_keys().collect::<Vec<_>>();
    assert_eq!(sizes(&m), vec!["0.80/0.40"], "board minimum 0.3 mm: no 0.2 mm hole");
    let mut nr = m.rules.default.clone();
    nr.via_drill_min = 200_000;
    m.rules.per_net.insert(1, nr);
    assert_eq!(sizes(&m), vec!["0.80/0.40"], "a custom rule's 0.2 mm minimum does not lower the board's 0.3 mm");
    m.rules.per_net.clear();
    m.rules.min_via_drill = 200_000;
    assert_eq!(sizes(&m), vec!["0.40/0.20"], "board minimum 0.2 mm: the 0.2 mm hole near the pin");
}
