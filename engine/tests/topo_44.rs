//! 4.4 (planes as terminals, user rule 2026-11-10): an own-net pour is a terminal of its net like
//! a pad, one that may carry vias. A pad no stub serves is wired to the pour's filled copper, not
//! to another pad of the net. Plane pads may share a via onto the plane, sited where their stubs
//! are shortest together, except under a ball-grid footprint, where every ball gets its own via
//! (`[planes] share_vias` = "outside_bga", user 2026-11-13); "never" = one via per pad (the rule
//! of 2026-11-12).

use topor_engine::control::RunControl;
use topor_engine::model::{BoardModel, Item, Options};
use topor_engine::route::route_with;
mod common;
use common::MM;

/// `(net, layer id, x0, y0, x1, y1, listed pads)`.
type PourSpec<'a> = (i32, u32, f64, f64, f64, f64, &'a [&'a str]);

/// Two-layer board `w` x `h` mm (KiCad frame) with square SMD pads `(ref, net, x, y, size)` on
/// F.Cu, nets 1 = GND, 2 = VCC, and pours `(net, layer id, x0, y0, x1, y1, listed pads)`, each
/// filled over its rectangle.
fn board(w: f64, h: f64, pads: &[(&str, i32, f64, f64, f64)], pours: &[PourSpec]) -> BoardModel {
    let p = |v: f64| (v * MM) as i64;
    let c = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
    let segs: Vec<String> = (0..4)
        .map(|i| {
            let (a, b) = (c[i], c[(i + 1) % 4]);
            format!(r#"{{"kind":"seg","a":[{},{}],"b":[{},{}]}}"#, p(a.0), p(a.1), p(b.0), p(b.1))
        })
        .collect();
    let pj: Vec<String> = pads
        .iter()
        .map(|&(r, net, x, y, s)| {
            format!(
                r#"{{"uuid":"{r}","ref":"{r}","number":"1","net":{net},"attr":"smd","center":[{},{}],"rotation_deg":0.0,
                    "layers":[0],"shapes":{{"0":{{"kind":"rect","w":{},"h":{}}}}}}}"#,
                p(x),
                p(y),
                p(s),
                p(s)
            )
        })
        .collect();
    let zj: Vec<String> = pours
        .iter()
        .enumerate()
        .map(|(i, &(net, l, x0, y0, x1, y1, listed))| {
            let ring = format!("[[{},{}],[{},{}],[{},{}],[{},{}]]", p(x0), p(y0), p(x1), p(y0), p(x1), p(y1), p(x0), p(y1));
            let listed: Vec<String> = listed.iter().map(|s| format!(r#""{s}""#)).collect();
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
            "nets":[{{"code":1,"name":"GND"}},{{"code":2,"name":"VCC"}}],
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

/// plane_via_3r in small: three GND pads round (12, 12), 1.5 mm out at 120 degrees, a GND pour on
/// B.Cu over the board. No BGA, so by default (share_vias = "outside_bga") one via shared by the
/// three stubs, at the centre; "never" (the 2026-11-12 rule): one via per pad.
#[test]
fn three_plane_pads_share_one_via_unless_never() {
    let a = |deg: f64| {
        let r = deg.to_radians();
        (12.0 + 1.5 * r.cos(), 12.0 + 1.5 * r.sin())
    };
    let (p1, p2, p3) = (a(-90.0), a(30.0), a(150.0));
    let m = board(24.0, 24.0, &[("R1", 1, p1.0, p1.1, 1.0), ("R2", 1, p2.0, p2.1, 1.0), ("R3", 1, p3.0, p3.1, 1.0)], &[(1, 2, 0.5, 0.5, 23.5, 23.5, &[])]);
    let def = route_with(&m, &Options::default(), &RunControl::new());
    let v = vias(&def.items);
    assert_eq!(def.routed, 3, "{:?}", def.warnings);
    assert_eq!(v.len(), 1, "one shared plane via: {v:?}");
    // octilinear (default): the median by the stubs' real length on the 45 degree grid (R1 straight
    // up 0.95 mm, R2 and R3 on the diagonal), not the straight-line median (12, 12)
    assert!((v[0].0 - 12.0).hypot(v[0].1 - 11.45) < 0.15, "the via stands at the pads' octilinear median: {v:?}");
    let smooth = route_with(&m, &Options { draw_style: topor_engine::model::DrawStyle::Smooth, ..Options::default() }, &RunControl::new());
    let vs = vias(&smooth.items);
    assert!(vs.len() == 1 && (vs[0].0 - 12.0).hypot(vs[0].1 - 12.0) < 0.15, "free angle: the via stands at the pads' median: {vs:?}");
    let never = route_with(&m, &Options { plane_share_vias: topor_engine::model::ShareVias::Never, ..Options::default() }, &RunControl::new());
    assert_eq!((never.routed, vias(&never.items).len()), (3, 3), "one via per plane pad: {:?}", never.warnings);
    // planes.terminals off (stubs into any fill): the sharing is the same.
    let off = route_with(&m, &Options { plane_terminals: false, ..Options::default() }, &RunControl::new());
    assert_eq!((off.routed, vias(&off.items).len()), (3, 1));
}

/// A 4 x 4 ball grid U1 (pitch 1.27 mm, all GND) over a B.Cu GND pour: by default every ball gets
/// a via of its own (user 2026-11-13: "no shared vias under bga chips", sharing only as a last
/// resort); "always" shares.
#[test]
fn bga_balls_get_a_via_each_by_default() {
    let mut pads = Vec::new();
    for i in 0..4 {
        for j in 0..4 {
            pads.push(("U1", 1, 8.0 + 1.27 * i as f64, 8.0 + 1.27 * j as f64, 0.5));
        }
    }
    let m = board(24.0, 24.0, &pads, &[(1, 2, 0.5, 0.5, 23.5, 23.5, &[])]);
    assert_eq!(bga_areas(&m).len(), 1);
    let def = route_with(&m, &Options::default(), &RunControl::new());
    assert_eq!(vias(&def.items).len(), def.routed, "one via per ball: {:?}", def.warnings);
    let always = route_with(&m, &Options { plane_share_vias: topor_engine::model::ShareVias::Always, ..Options::default() }, &RunControl::new());
    assert!(vias(&always.items).len() < always.routed, "\"always\" shares under the BGA: {:?}", always.warnings);
}

/// The detector: a ring of 16 pads (QFN-like, 2 neighbours each) and a 2 x 10 header are no
/// ball grid; a 4 x 4 grid with its centre 2 x 2 missing (12 pads) is too small; a module's two
/// pin-row pairs, a THT 4-row connector, a QFN with a paste-aperture grid on its exposed pad and
/// a keyboard's contact grid (pitch above the JEDEC 1.5 mm) are none either.
#[test]
fn rings_and_headers_are_no_bga() {
    let mut ring = Vec::new();
    for k in 0..5 {
        let t = 5.0 + 0.5 * k as f64;
        ring.extend([("Q1", 1, t, 4.0, 0.3), ("Q1", 1, t, 7.0, 0.3), ("Q1", 1, 4.0, t + 0.25, 0.3), ("Q1", 1, 8.5, t + 0.25, 0.3)]);
    }
    let mut hdr = Vec::new();
    for k in 0..10 {
        hdr.extend([("J1", 1, 12.0, 4.0 + 2.54 * k as f64, 1.0), ("J1", 1, 14.54, 4.0 + 2.54 * k as f64, 1.0)]);
    }
    let mut hollow = Vec::new();
    for i in 0..4 {
        for j in 0..4 {
            if !((1..3).contains(&i) && (1..3).contains(&j)) {
                hollow.push(("U2", 1, 20.0 + 1.0 * i as f64, 4.0 + 1.0 * j as f64, 0.5));
            }
        }
    }
    // A module (QMTECH core board style): two 2 x 32 pin rows far apart in one footprint.
    let mut module = Vec::new();
    for k in 0..32 {
        let y = 4.0 + 2.54 * k as f64 * 0.4;
        module.extend([("M1", 1, 50.0, y, 0.6), ("M1", 1, 50.0 + 0.4 * 2.54, y, 0.6), ("M1", 1, 74.0, y, 0.6), ("M1", 1, 74.0 + 0.4 * 2.54, y, 0.6)]);
    }
    // A 4-row connector (THT pins: no BGA).
    let mut conn4 = Vec::new();
    for k in 0..12 {
        for r in 0..4 {
            conn4.push(("J4", 1, 4.0 + 1.0 * k as f64, 30.0 + 1.0 * r as f64, 0.5));
        }
    }
    // A QFN-104 (26 pins a side at 0.35 mm, 10 mm body) with its exposed pad and a 4 x 4 grid of
    // paste-only apertures (no copper layer) on it: neither the paste grid nor the far pin rows
    // make it a ball grid.
    let mut qfn = Vec::new();
    for k in 0..26 {
        let t = 30.0 + 0.35 * (k as f64 - 12.5);
        qfn.extend([("Q8", 1, t, 25.0, 0.18), ("Q8", 1, t, 35.0, 0.18), ("Q8", 1, 25.0, t, 0.18), ("Q8", 1, 35.0, t, 0.18)]);
    }
    qfn.push(("Q8", 1, 30.0, 30.0, 7.5));
    for i in 0..4 {
        for j in 0..4 {
            qfn.push(("Q8P", 1, 30.0 + 1.875 * (i as f64 - 1.5), 30.0 + 1.875 * (j as f64 - 1.5), 1.5));
        }
    }
    // A keyboard footprint: per key three contacts 2.5 mm apart in a column, keys 9.7 mm apart,
    // three key rows (a grid of 9 rows x 8 columns, but no ball pitch).
    let mut keys = Vec::new();
    for c in 0..8 {
        for r in 0..3 {
            for k in 0..3 {
                keys.push(("K1", 1, 40.0 + 9.7 * c as f64, 2.0 + 8.5 * r as f64 + 2.5 * k as f64, 2.0));
            }
        }
    }
    let all: Vec<_> = ring.iter().chain(&hdr).chain(&hollow).chain(&module).chain(&conn4).chain(&qfn).chain(&keys).copied().collect();
    let mut m = board(120.0, 40.0, &all, &[]);
    for p in m.pads.iter_mut() {
        if p.ref_ == "J4" {
            p.attr = topor_engine::model::PadAttr::Pth;
        }
        if p.ref_ == "Q8P" {
            p.ref_ = "Q8".into();
            p.layers.clear();
            p.shapes.clear();
        }
    }
    let found: Vec<String> = topor_engine::topo::planes::bga_footprints(&m, &[]).into_iter().map(|b| b.ref_).collect();
    assert!(found.is_empty(), "{found:?}");
    // [planes] bga_refs: "J4" forces it in, "-U9" keeps a real grid out.
    let mut g = Vec::new();
    for i in 0..5 {
        for j in 0..5 {
            g.push(("U9", 1, 60.0 + 0.8 * i as f64, 30.0 + 0.65 * j as f64, 0.3));
        }
    }
    let m2 = board(90.0, 40.0, &g, &[]);
    assert_eq!(topor_engine::topo::planes::bga_footprints(&m2, &[]).len(), 1, "a 0.8 x 0.65 mm grid is a BGA");
    assert!(topor_engine::topo::planes::bga_footprints(&m2, &["-U9".into()]).is_empty());
    let forced = topor_engine::topo::planes::bga_footprints(&m, &["J4".into()]);
    assert!(forced.len() == 1 && forced[0].ref_ == "J4" && forced[0].forced);
}

/// verify-m2 F2: the soft time limit (M2.TL, default) cuts no step, the plane stubs included
/// (placed first, before the topology): a limit already passed when the run begins places every
/// stub, as without a limit; the initial routing needs them for a complete plan.
#[test]
fn a_soft_limit_passed_before_the_run_places_every_plane_stub() {
    let a = |deg: f64| {
        let r = deg.to_radians();
        (12.0 + 1.5 * r.cos(), 12.0 + 1.5 * r.sin())
    };
    let (p1, p2, p3) = (a(-90.0), a(30.0), a(150.0));
    let m = board(24.0, 24.0, &[("R1", 1, p1.0, p1.1, 1.0), ("R2", 1, p2.0, p2.1, 1.0), ("R3", 1, p3.0, p3.1, 1.0)], &[(1, 2, 0.5, 0.5, 23.5, 23.5, &[])]);
    // MERGE: main renamed the line "shared plane vias ([planes] share_vias)"; both are matched
    // (verify-m2c 2), and the unlimited run below must have it (a loud failure, never None == None).
    let planes = |r: &topor_engine::route::RouteResult| r.warnings.iter().find(|w| ["planes as terminals ([planes] terminals)", "shared plane vias ([planes] share_vias)"].iter().any(|p| w.starts_with(p))).cloned();
    let free = route_with(&m, &Options::default(), &RunControl::new());
    assert!(planes(&free).is_some_and(|w| w.ends_with("1 stub via(s) for 3 plane pad(s)")), "{:?}", free.warnings);
    // what tests/topo_m2_draw_once.rs plane_stubs() relies on: stub vias placed = a planes line
    assert!(free.warnings.iter().any(|w| w.starts_with("vias by cause after drawing:") && !w.contains("; 0 plane stub vias")), "{:?}", free.warnings);
    let ctl = RunControl::new();
    ctl.limit.init(1e-6);
    let late = route_with(&m, &Options::default(), &ctl);
    assert!(late.limit.as_ref().is_some_and(|l| l.reached && l.mode == "soft" && l.cut == "none"), "{:?}", late.limit);
    assert_eq!(planes(&late), planes(&free), "the soft limit cut the plane stubs; late warnings {:?}, limit {:?}", late.warnings, late.limit);
    assert_eq!((late.routed, vias(&late.items)), (free.routed, vias(&free.items)));
}

/// A VCC pad 15 mm left of a VCC pour (F.Cu, x >= 18) that holds the other VCC pad: the pad is
/// wired to the pour's near edge (the trace ends inside the fill, ~15.5 mm), not through the
/// pour to the other pad (20 mm).
#[test]
fn a_pad_out_of_stub_reach_is_wired_to_its_pour_not_to_a_pad() {
    let m = board(30.0, 20.0, &[("J1", 2, 3.0, 10.0, 1.0), ("C1", 2, 23.0, 10.0, 1.0)], &[(2, 0, 18.0, 0.5, 29.5, 19.5, &["C1.1"])]);
    let on = route_with(&m, &Options::default(), &RunControl::new());
    assert_eq!(on.routed, 1, "{:?}", on.warnings);
    let xmax = on
        .items
        .iter()
        .filter_map(|i| if let Item::Track(t) = i { Some(t) } else { None })
        .flat_map(|t| {
            let (a, b) = (t.prim.start(), t.prim.end());
            [a.x as f64 / MM, b.x as f64 / MM]
        })
        .fold(f64::MIN, f64::max);
    assert!((18.0..20.0).contains(&xmax), "the trace ends just inside the pour, not at C1 (x 23): {xmax}");
    assert!(vias(&on.items).is_empty());
    let off = route_with(&m, &Options { plane_terminals: false, ..Options::default() }, &RunControl::new());
    let xmax_off = off.items.iter().filter_map(|i| if let Item::Track(t) = i { Some(t) } else { None }).flat_map(|t| {
        let (a, b) = (t.prim.start(), t.prim.end());
        [a.x as f64 / MM, b.x as f64 / MM]
    }).fold(f64::MIN, f64::max);
    assert!(xmax_off > 22.0, "without terminals the pad is wired to C1: {xmax_off}");
}

/// The re-site gate ([`planes::resite_ok`]) under "outside_bga": a shared via never moves into a
/// BGA area none of its pads stands in (user 2026-11-13); parts standing in the area (decoupling
/// caps under the BGA) may have it there.
#[test]
fn a_shared_via_never_moves_into_a_bga_area() {
    use topor_engine::geom::{Aabb, Vec2};
    use topor_engine::topo::planes::resite_ok;
    let areas = [Aabb { min: Vec2 { x: 0.0, y: 0.0 }, max: Vec2 { x: 5e6, y: 5e6 } }];
    let (inside, edge, outside) = (Vec2 { x: 2e6, y: 2e6 }, Vec2 { x: 5e6, y: 1e6 }, Vec2 { x: 5.1e6, y: 1e6 });
    let out_pads = [Vec2 { x: 6e6, y: 1e6 }, Vec2 { x: 7e6, y: 2e6 }];
    assert!(!resite_ok(&areas, &out_pads, inside) && !resite_ok(&areas, &out_pads, edge));
    assert!(resite_ok(&areas, &out_pads, outside));
    let under = [Vec2 { x: 3e6, y: 3e6 }, Vec2 { x: 6e6, y: 1e6 }];
    assert!(resite_ok(&areas, &under, inside), "a pad under the BGA: its via may stand there");
}

/// The L-shaped ball grid of the test below with two GND caps CA, CB in its empty corner (inside
/// the BGA area, not balls) over a B.Cu GND pour: by footprint membership they share like pads
/// anywhere (user 2026-11-13, F3: only a ball's share is a last resort), as many vias as
/// "always", fewer than "never".
#[test]
fn caps_under_a_bga_share_among_themselves() {
    let mut pads = Vec::new();
    for i in 0..6 {
        for j in 0..6 {
            if !(i >= 3 && j <= 2) {
                pads.push(("U1", 0, 10.0 + i as f64, 10.0 + j as f64, 0.5));
            }
        }
    }
    pads.push(("CA", 1, 13.6, 10.4, 0.5));
    pads.push(("CB", 1, 14.8, 11.6, 0.5));
    let m = board(30.0, 30.0, &pads, &[(1, 2, 0.5, 0.5, 29.5, 29.5, &[])]);
    let areas = bga_areas(&m);
    assert!(areas.len() == 1 && topor_engine::topo::planes::in_bga(&areas, m.pads.iter().find(|p| p.ref_ == "CA").unwrap().center.to_vec2()));
    let run = |mode: topor_engine::model::ShareVias| {
        let r = route_with(&m, &Options { plane_share_vias: mode, ..Options::default() }, &RunControl::new());
        assert_eq!(r.routed, 2, "{mode}: {:?}", r.warnings);
        vias(&r.items).len()
    };
    let (def, always, never) = (run(topor_engine::model::ShareVias::OutsideBga), run(topor_engine::model::ShareVias::Always), run(topor_engine::model::ShareVias::Never));
    assert_eq!((def, always, never), (1, 1, 2), "caps under the BGA share one via");
}

/// An L-shaped ball grid U1 (6 x 6 at 1 mm, its upper right 3 x 3 empty; no-net balls) whose area
/// covers the empty corner, and two GND pads just outside it, right of it and above it, over a
/// B.Cu GND pour: they share one via, and its best site (their midpoint) lies in the empty corner
/// inside the BGA area. "always" puts it there; by default (outside_bga) the re-site keeps it out.
#[test]
fn a_shared_via_of_pads_outside_is_not_resited_into_the_bga() {
    let mut pads = Vec::new();
    for i in 0..6 {
        for j in 0..6 {
            if !(i >= 3 && j <= 2) {
                pads.push(("U1", 0, 10.0 + i as f64, 10.0 + j as f64, 0.5));
            }
        }
    }
    pads.push(("RA", 1, 16.3, 11.0, 1.0));
    pads.push(("RB", 1, 14.0, 8.7, 1.0));
    let m = board(30.0, 30.0, &pads, &[(1, 2, 0.5, 0.5, 29.5, 29.5, &[])]);
    let areas = bga_areas(&m);
    assert_eq!(areas.len(), 1);
    let inside = |v: &(f64, f64)| (9.5..=15.5).contains(&v.0) && (9.5..=15.5).contains(&v.1);
    let always = route_with(&m, &Options { plane_share_vias: topor_engine::model::ShareVias::Always, ..Options::default() }, &RunControl::new());
    let va = vias(&always.items);
    assert!(va.len() == 1 && inside(&va[0]), "the geometry puts the shared via in the BGA area: {va:?} {:?}", always.warnings);
    let def = route_with(&m, &Options::default(), &RunControl::new());
    let vd = vias(&def.items);
    assert_eq!(def.routed, 2, "{:?}", def.warnings);
    assert!(!vd.is_empty() && !vd.iter().any(inside), "no plane via in the BGA area: {vd:?}");
}

/// A 4 x 4 GND ball grid over a B.Cu GND pour and an existing GND via of the board 1 mm out
/// from its corner ball on both axes (outside the BGA area): no ball ends on it, every ball keeps
/// a via of its own (a ball's share is a last resort, `bga_share_cost`), 16 new vias; "always"
/// and a zero `bga_share_cost` let balls share, the latter with a warning per shared via.
#[test]
fn a_ball_does_not_end_on_a_shareable_via_outside() {
    let mut pads = Vec::new();
    for i in 0..4 {
        for j in 0..4 {
            pads.push(("U1", 1, 8.0 + 1.27 * i as f64, 8.0 + 1.27 * j as f64, 0.5));
        }
    }
    let mut m = board(24.0, 24.0, &pads, &[(1, 2, 0.5, 0.5, 23.5, 23.5, &[])]);
    let (cx, cy) = (m.pads.iter().map(|p| p.center.x).sum::<i64>() / 16, m.pads.iter().map(|p| p.center.y).sum::<i64>() / 16);
    let corner = m.pads.iter().max_by_key(|p| (p.center.x - cx) + (p.center.y - cy)).unwrap().center;
    let at = topor_engine::model::Pt { x: corner.x + MM as i64, y: corner.y + MM as i64 };
    m.vias.push(topor_engine::model::Via { uuid: "v1".into(), net: 1, at, d: 600_000, drill: 300_000, layers: vec![], free: false, locked: false });
    let area = bga_areas(&m);
    assert!(area.len() == 1 && !topor_engine::topo::planes::in_bga(&area, at.to_vec2()), "the via stands outside the BGA area");
    let def = route_with(&m, &Options::default(), &RunControl::new());
    assert_eq!((def.routed, vias(&def.items).len()), (16, 16), "{:?}", def.warnings);
    assert!(def.warnings.iter().any(|w| w.starts_with("BGA area U1")), "{:?}", def.warnings);
    let always = route_with(&m, &Options { plane_share_vias: topor_engine::model::ShareVias::Always, ..Options::default() }, &RunControl::new());
    assert!(vias(&always.items).len() < 16, "{:?}", always.warnings);
    // [planes] bga_share_cost = 0: a ball's share costs no more than any other, so balls share,
    // and every via a ball shares is warned about.
    let cheap = route_with(&m, &Options { plane_bga_share_cost: 0.0, ..Options::default() }, &RunControl::new());
    let nv = vias(&cheap.items).len();
    let warned = cheap.warnings.iter().filter(|w| w.starts_with("BGA ball shares a plane via")).count();
    assert!(nv < 16 && warned >= 1, "{nv} vias, {warned} warnings: {:?}", cheap.warnings);
}

/// The ball-grid areas of `m` without overrides.
fn bga_areas(m: &BoardModel) -> Vec<topor_engine::geom::Aabb> {
    topor_engine::topo::planes::bga_footprints(m, &[]).into_iter().map(|b| b.area).collect()
}
