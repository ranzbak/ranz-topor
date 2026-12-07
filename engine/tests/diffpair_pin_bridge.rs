//! diffpair-pin-bridge (plan 3-A, docs/dev/design/diffpair-pin-bridge.md): a pair end with another
//! net's pin between the + and - pads (P-GND-N, HDMI connector to a flow-through ESD chip). The
//! planning model must not bridge the partners over the pin, a short pair with such ends is routed
//! as two singles (each from its own pad), and the realisation's picks are graded by violation size.

use topor_engine::check::Checker;
use topor_engine::geom::quant::TrackPrim;
use topor_engine::geom::Vec2;
use topor_engine::model::{BoardModel, Item, Options};
use topor_engine::route::route;
use topor_engine::topo::{diffpair, draw::track_item};
mod common;
use common::MM;

/// J1 (connector row, 0.3 x 2.6 mm pads) at y 3 and U1 (chip row, 0.3 x 1.475 mm) at y 3 + `len`,
/// both P (x 9.5) - pin (x 10) - N (x 10.5) on F.Cu. `pin`: the middle pads' layer (Some(0) F.Cu,
/// Some(2) B.Cu only, None = no middle pad). The middle pads are single-pad nets (nothing to route).
/// Pair 0.16 / 0.2 mm (pitch 0.36), clearance 0.127 mm.
fn board(len: f64, pin: Option<u32>) -> BoardModel {
    board_x(len, pin, None)
}

fn board_x(len: f64, pin: Option<u32>, extra: Option<(f64, f64)>) -> BoardModel {
    let p = |v: f64| (v * MM).round() as i64;
    let (w, h) = (20.0, len + 6.0);
    let c = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
    let segs: Vec<String> = (0..4)
        .map(|i| {
            let (a, b) = (c[i], c[(i + 1) % 4]);
            format!(r#"{{"kind":"seg","a":[{},{}],"b":[{},{}]}}"#, p(a.0), p(a.1), p(b.0), p(b.1))
        })
        .collect();
    let y2 = 3.0 + len;
    // (ref, number, net, x, y, long side)
    let mut pads = vec![("J1", "1", 1, 9.5, 3.0, 2.6), ("J1", "3", 2, 10.5, 3.0, 2.6), ("U1", "35", 1, 9.5, y2, 1.475), ("U1", "33", 2, 10.5, y2, 1.475)];
    if pin.is_some() {
        pads.extend([("J1", "2", 3, 10.0, 3.0, 2.6), ("U1", "34", 4, 10.0, y2, 1.475)]);
    }
    if let Some((x, y)) = extra {
        pads.push(("X1", "1", 5, x, y, 0.3));
    }
    let pj: Vec<String> = pads
        .iter()
        .enumerate()
        .map(|(i, &(r, num, net, x, y, long))| {
            let l = if (3..5).contains(&net) { pin.unwrap_or(0) } else { 0 };
            format!(
                r#"{{"uuid":"p{i}","ref":"{r}","number":"{num}","net":{net},"attr":"smd","center":[{},{}],
                    "rotation_deg":0.0,"layers":[{l}],"shapes":{{"{l}":{{"kind":"rect","w":{},"h":{}}}}},"drill":null}}"#,
                p(x),
                p(y),
                p(0.3),
                p(long)
            )
        })
        .collect();
    let nr = r#"{"clearance":127000,"width":160000,"via_d":450000,"via_drill":200000,"netclass":"dp","width_source":"netclass"}"#;
    let s = format!(
        r#"{{"units":"nm","board":"pinbridge",
            "layers":[{{"id":0,"name":"F.Cu","kind":"signal"}},{{"id":2,"name":"B.Cu","kind":"signal"}}],
            "nets":[{{"code":1,"name":"TX+"}},{{"code":2,"name":"TX-"}},{{"code":3,"name":"GND"}},{{"code":4,"name":"SH"}},{{"code":5,"name":"OB"}}],
            "pads":[{}],"outline":[{}],
            "rules":{{"min_clearance":100000,"min_track_width":100000,"min_via_diameter":250000,"min_via_drill":150000,
                     "min_annular":50000,"hole_clearance":100000,"hole_to_hole":200000,"edge_clearance":200000,
                     "default":{{"clearance":127000,"width":127000,"via_d":450000,"via_drill":200000}},
                     "per_net":{{"1":{nr},"2":{nr}}},
                     "diff_pairs":[{{"p":1,"n":2,"p_name":"TX+","n_name":"TX-","netclass":"dp","width":160000,"gap":200000,
                                    "via_gap":200000,"via_d":450000,"via_drill":200000}}]}}}}"#,
        pj.join(","),
        segs.join(",")
    );
    serde_json::from_str(&s).expect("model json")
}

fn planned(m: &BoardModel) -> diffpair::Pairs {
    let mut dec = topor_engine::decompose::decompose(m, &Options::default(), &[0, 2]);
    diffpair::plan(m, &mut dec)
}

fn pad(m: &BoardModel, r: &str, n: &str) -> usize {
    m.pads.iter().position(|q| q.ref_ == r && q.number == n).expect("pad")
}

#[test]
fn a_pin_between_the_partners_is_found_on_their_layer_only() {
    let m = board(5.2, Some(0));
    assert!(diffpair::pin_between(&m, pad(&m, "J1", "1"), pad(&m, "J1", "3")), "GND J1.2 lies between");
    assert!(diffpair::pin_between(&m, pad(&m, "U1", "35"), pad(&m, "U1", "33")));
    let free = board(5.2, None);
    assert!(!diffpair::pin_between(&free, pad(&free, "J1", "1"), pad(&free, "J1", "3")), "free room between");
    let back = board(5.2, Some(2));
    assert!(!diffpair::pin_between(&back, pad(&back, "J1", "1"), pad(&back, "J1", "3")), "the pin is on B.Cu only");
}

#[test]
fn no_bridge_over_a_foreign_pin_but_over_free_room() {
    let opts = Options::default();
    // Long: coupled, so `alias` runs its bridge loop for this pair.
    let m = board(30.0, Some(0));
    let pairs = planned(&m);
    assert_eq!(pairs.coupled.len(), 1, "{:?}", pairs.notes);
    let am = diffpair::alias(&m, &pairs, &opts);
    assert!(!am.copper_shapes.iter().any(|s| s.uuid.starts_with("dp-bridge")), "a bridge over the GND pin");
    let free = board(30.0, None);
    let pf = planned(&free);
    let af = diffpair::alias(&free, &pf, &opts);
    assert_eq!(af.copper_shapes.iter().filter(|s| s.uuid.starts_with("dp-bridge")).count(), 2, "the free gaps keep their bridge");
}

#[test]
fn a_short_pin_between_pair_is_two_singles_a_long_one_stays_coupled() {
    // qm-bh26 TX2-like: 5.2 mm apart, fan-out (0.32 x 2 + 1.5 x 2.6 + 1.5 x 1.475 = 6.75 mm) > length.
    let m = board(5.2, Some(0));
    let pairs = planned(&m);
    assert!(pairs.coupled.is_empty(), "coupled: {:?}", pairs.notes);
    assert_eq!(pairs.single.len(), 1);
    assert_eq!(pairs.single[0].3, diffpair::PIN_BETWEEN);
    assert!(pairs.notes.iter().any(|n| n.contains("pin between")), "{:?}", pairs.notes);
    // Graded, not a cut-off at F = L: 7.0 mm leaves 0.25 mm coupled, less than the convergence's
    // 0.53 mm extra length; 8.0 mm leaves 1.25 mm, more.
    assert_eq!(planned(&board(7.0, Some(0))).single.len(), 1);
    assert_eq!(planned(&board(8.0, Some(0))).coupled.len(), 1);
    // No pin: coupled at any length.
    assert_eq!(planned(&board(5.2, None)).coupled.len(), 1);
    assert_eq!(planned(&board(30.0, Some(0))).coupled.len(), 1);
}

#[test]
fn violations_are_priced_by_size_not_count() {
    let m = board(5.2, Some(0));
    let opts = Options::default();
    let checker = Checker::new(&m, &opts);
    let ctx = diffpair::Ctx { model: &m, opts: &opts, checker: &checker, octi: true };
    let idx = topor_engine::check::ItemIndex::new(checker.cell());
    let c = |r: &str, n: &str| m.pads[pad(&m, r, n)].center.to_vec2();
    let (n1, g, p1) = (c("J1", "3"), c("J1", "2"), c("J1", "1"));
    let w = 0.16 * MM;
    let dx = |q: Vec2, x: f64| Vec2 { x: q.x + x * MM, y: q.y };
    // One short: N's stub straight across the GND pin into the P pad (the bh26 free-angle stub).
    let short = vec![track_item(2, 0, w, n1, p1, None)];
    // Three nicks: N runs 0.02 mm too close past three pin-like spots (a vertical stub beside the GND pad).
    let gap = 0.15 + 0.08 + 0.127 - 0.02; // pad half-width + track half-width + clearance - 0.02
    let nick = vec![track_item(2, 0, w, dx(g, gap), dx(g, gap) + Vec2 { x: 0.0, y: 3.0 * MM }, None)];
    let (ps, pn) = (diffpair::viol_price(&ctx, &idx, &short, None), diffpair::viol_price(&ctx, &idx, &nick, None));
    assert!(pn > 0.0 && ps > 0.0, "{ps} {pn}");
    // count-first would compare 1-2 short violations with 1 nick; the price compares their size
    assert!(ps > 3.0 * pn, "a short across two pads ({ps}) must cost more than three such nicks ({pn} each)");
    let clean = vec![track_item(2, 0, w, n1, dx(n1, 0.0) + Vec2 { x: 0.0, y: 3.0 * MM }, None)];
    assert_eq!(diffpair::viol_price(&ctx, &idx, &clean, None), 0.0);
    // short_weight scales the short part only
    let o5 = Options { short_weight: 5.0, ..Options::default() };
    let ctx5 = diffpair::Ctx { opts: &o5, ..ctx };
    assert!(diffpair::viol_price(&ctx5, &idx, &short, None) > 4.0 * ps);
    assert!((diffpair::viol_price(&ctx5, &idx, &nick, None) - pn).abs() < 1e-9);
}

/// End to end on the engine: the short P-GND-N pair routes as two clean singles, the long one as a
/// clean coupled pair; in both each track leaves its own pad centre along the pad's axis (x of the
/// pad) past the pin tips (KiCad Cleanup keeps a track that ends at its pad's centre).
#[test]
fn p_gnd_n_routes_clean_from_each_own_pad_centre() {
    for (len, coupled) in [(5.2, false), (30.0, true)] {
        let m = board(len, Some(0));
        let opts = Options::from_json(r#"{"runs": 1, "wall_clock_s": 60.0}"#).expect("options");
        let r = route(&m, &opts);
        assert_eq!(r.failed, 0, "{len}: {:?}", r.warnings);
        let rep = Checker::new(&m, &Options::default()).check_items(&r.items);
        assert!(rep.violations.is_empty(), "{len}: {:?}", rep.violations);
        assert!(r.violations.is_empty(), "{len}: {:?}", r.violations);
        let singles = r.warnings.iter().any(|w| w.contains("routed as two single tracks"));
        assert_eq!(singles, !coupled, "{len}: {:?}", r.warnings);
        for (net, ends) in [(1, [("J1", "1"), ("U1", "35")]), (2, [("J1", "3"), ("U1", "33")])] {
            let segs: Vec<[Vec2; 2]> = r
                .items
                .iter()
                .filter_map(|it| match it {
                    Item::Track(t) if t.net == net => match t.prim {
                        TrackPrim::Seg { a, b } => Some([a, b].map(|q| Vec2 { x: f64::from(q.x), y: -f64::from(q.y) })),
                        _ => None,
                    },
                    _ => None,
                })
                .collect();
            for (rf, n) in ends {
                let q = &m.pads[pad(&m, rf, n)];
                let (c, tip) = (q.center.to_vec2(), 0.5 * diffpair::pad_long(q));
                // the segment that starts at the pad centre runs along the pad axis to past its tip
                let leg = segs.iter().find_map(|s| if (s[0] - c).len() < 1.0 { Some(s[1]) } else if (s[1] - c).len() < 1.0 { Some(s[0]) } else { None });
                let o = leg.unwrap_or_else(|| panic!("{len} net {net}: no track ends at {rf}.{n}'s centre: {segs:?}"));
                assert!((o.x - c.x).abs() < 1.0 && (o.y - c.y).abs() >= tip - 1.0, "{len} net {net}: {rf}.{n} leaves off its axis or turns inside the pin row: {o:?}");
            }
        }
    }
}

/// Mutant M9 (the centred/uncentred comparison in `realise_pairs`): a foreign pad X1 beside the
/// pair end (x 10.7, 1.5 mm up the row) leaves a violation in both realisations, but the centred
/// one prices lower (1.19 against 1.84, graded by size): the pair must keep the centred one.
#[test]
fn the_cheaper_realisation_is_kept_centred_or_not() {
    let m = board_x(12.0, Some(0), Some((10.7, 4.5)));
    let opts = Options::from_json(r#"{"runs": 1, "wall_clock_s": 60.0}"#).expect("options");
    let r = route(&m, &opts);
    let checker = Checker::new(&m, &Options::default());
    let ctx = diffpair::Ctx { model: &m, opts: &Options::default(), checker: &checker, octi: true };
    let idx = topor_engine::check::ItemIndex::new(checker.cell());
    let of = |net: i32| r.items.iter().filter(|it| matches!(it, Item::Track(t) if t.net == net)).cloned().collect::<Vec<_>>();
    let price = diffpair::viol_price(&ctx, &idx, &of(1), None) + diffpair::viol_price(&ctx, &idx, &of(2), None);
    assert!(price > 0.0 && price < 1.5, "kept realisation price {price} (centred 1.19, uncentred 1.84)");
}

/// Mutant M9b (never keep the uncentred realisation): a foreign pad X1 on the N pad's own axis
/// (x 10.5, 2 mm up the row) is crossed by the centred line but cleared by the one as drawn, so the
/// uncentred realisation prices lower and the pair must keep it.
#[test]
fn the_uncentred_realisation_is_kept_when_it_is_cheaper() {
    let m = board_x(12.0, Some(0), Some((10.5, 5.0)));
    let opts = Options::from_json(r#"{"runs": 1, "wall_clock_s": 60.0}"#).expect("options");
    let r = route(&m, &opts);
    let checker = Checker::new(&m, &Options::default());
    let ctx = diffpair::Ctx { model: &m, opts: &Options::default(), checker: &checker, octi: true };
    let idx = topor_engine::check::ItemIndex::new(checker.cell());
    let of = |net: i32| r.items.iter().filter(|it| matches!(it, Item::Track(t) if t.net == net)).cloned().collect::<Vec<_>>();
    let price = diffpair::viol_price(&ctx, &idx, &of(1), None) + diffpair::viol_price(&ctx, &idx, &of(2), None);
    assert!(price < 0.01, "kept realisation price {price}");
}
