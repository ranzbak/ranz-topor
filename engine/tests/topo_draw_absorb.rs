//! draw-absorb A0 (docs/dev/design/draw-absorb.md §4 A0): the provenance meter. Every drawn
//! violation carries its writer, its forced candidate, its band status, what its copper hits
//! (`violations[].prov`), its drawn compass class and fault class F1-F7, and the result counts them
//! (`draw_absorb`). Measurement only: the copper is the same with or without it (checked on the
//! boards by copper hash, not here).

use topor_engine::model::{BoardModel, Options};
use topor_engine::route::{route, RouteResult};

const MM: f64 = 1e6;

/// The fixtures here are scenarios where the plan does not neck the gap, so the run is forced.
/// With `[search] exit_taut` on (still opt-in, lead 2026-11-27) the plan judges these exits by the
/// taut path and necks most of them itself; the file pins exit_taut false so the forced run stays
/// under test whatever the default (`a_planned_neck_with_the_taut_exit_needs_no_shrink` checks
/// exit_taut on with the same fixture).
fn opts() -> Options {
    Options::from_json(r#"{"runs": 1, "wall_clock_s": 60.0, "topo_rounds": 3, "exit_taut": false}"#).expect("options parse")
}

/// The counts add up to the violations, each violation has a writer, a candidate and a fault class.
fn check_counts(r: &RouteResult) {
    let m = r.draw_absorb.as_ref().expect("the meter ran");
    assert_eq!(m.violations, r.violations.len());
    assert_eq!(m.by_fclass.values().sum::<usize>(), r.violations.len(), "{m:?}");
    assert_eq!(m.by_mech.values().sum::<usize>(), r.violations.len(), "{m:?}");
    for v in &r.violations {
        let p = v.prov.as_ref().expect("every topo violation has a provenance");
        assert!(["F1", "F2", "F3", "F4", "F5", "F6", "F7"].contains(&p.fclass.as_str()), "{p:?}");
        assert!(!p.mech.is_empty() && !p.cand.is_empty() && !p.class.is_empty(), "{p:?}");
    }
}

/// fx_narrow_gap_forced (tests/topo_mb1.rs): the only way is a gap too narrow for the track; the
/// forced run hits the two wall pads: static hits, written by the never-drop run.
#[test]
fn a_forced_run_against_pads_is_a_static_hit() {
    let m = BoardModel::from_json(include_str!("fixtures/fx-narrow-gap.json")).expect("fixture parses");
    let r = route(&m, &opts());
    assert!(!r.violations.is_empty());
    check_counts(&r);
    for v in &r.violations {
        let p = v.prov.as_ref().unwrap();
        assert_eq!((p.mech.as_str(), p.hit.as_str(), p.hit_wire), ("forced_run", "static", None), "{p:?}");
        assert!(["relaxed", "funnel", "erbs", "erbs_kept", "attempt0", "attempt1", "attempt3", "attempt4", "attempt5"].contains(&p.cand.as_str()), "{p:?}");
        assert_eq!(p.w_nm, 250_000, "{p:?}");
        assert!(p.w_min_nm > 0 && p.w_min_nm <= p.w_nm && p.drawn_w_nm > 0, "{p:?}");
        assert_eq!(p.fclass, topor_engine::topo::compass::fault_class("forced_run", &p.class, false), "{p:?}");
    }
}

/// The narrow gap widened to fit one track (0.9 mm: 0.25 mm + 2 x 0.2 mm fits, two tracks need
/// 1.1 mm), with a second net through it: one is drawn legally, the other is forced through the
/// gap against it. That violation hits the other connection's track: a movable hit, with the
/// router wire and its connection named.
#[test]
fn a_forced_run_against_a_neighbour_names_the_neighbour() {
    let mut j: serde_json::Value = serde_json::from_str(include_str!("fixtures/fx-narrow-gap.json")).unwrap();
    let mm = |v: f64| serde_json::json!((v * MM) as i64);
    j["nets"].as_array_mut().unwrap().push(serde_json::json!({"code": 2, "name": "SIG2"}));
    let pads = j["pads"].as_array_mut().unwrap();
    for p in pads.iter_mut() {
        let r = p["ref"].as_str().unwrap().to_string();
        let lid = p["layers"][0].to_string();
        if r.starts_with("WN") {
            p["center"][1] = mm(4.775);
            p["shapes"][&lid]["h"] = mm(9.55);
        } else if r.starts_with("WS") {
            p["center"][1] = mm(15.225);
            p["shapes"][&lid]["h"] = mm(9.55);
        }
    }
    let a = pads.iter().find(|p| p["ref"] == "A1").unwrap().clone();
    for (r, x) in [("A2", 3.0), ("B2", 27.0)] {
        let mut q = a.clone();
        q["uuid"] = serde_json::json!(format!("absorb-{r}"));
        q["ref"] = serde_json::json!(r);
        q["net"] = serde_json::json!(2);
        q["center"] = serde_json::json!([(x * MM) as i64, (12.0 * MM) as i64]);
        pads.push(q);
    }
    let m = BoardModel::from_json(&j.to_string()).expect("fixture parses");
    let r = route(&m, &opts());
    assert_eq!(r.routed, 2, "never drop: both drawn: {:?}", r.warnings);
    assert!(!r.violations.is_empty(), "two tracks do not fit the gap");
    check_counts(&r);
    let mv: Vec<_> = r.violations.iter().filter(|v| v.prov.as_ref().unwrap().hit == "movable").collect();
    assert!(!mv.is_empty(), "the forced run hits the other net's track: {:?}", r.violations);
    for v in &mv {
        let p = v.prov.as_ref().unwrap();
        assert_eq!(p.mech, "forced_run", "{p:?}");
        assert!(p.hit_wire.is_some(), "the hit router wire: {p:?}");
        let other = r.connections.iter().find(|c| c.id != v.conn).unwrap().id;
        assert_eq!(p.hit_conn, Some(other), "{p:?}");
        assert!(v.against.contains("SIG"), "{v:?}");
    }
    let m = r.draw_absorb.as_ref().unwrap();
    assert_eq!(m.by_hit.get("movable").copied().unwrap_or(0), mv.len());
}

/// A via forced over sites blocked by another router wire's vias (tests/topo_d2.rs
/// `a_forced_via_stays_in_the_plans_class`, the blockers given a wire): its violations are tagged
/// `forced_via` / `via` with the via's index, and each hit names the blocking wire.
#[test]
fn a_forced_via_names_its_writer_and_the_wire_it_hits() {
    use topor_engine::check::Checker;
    use topor_engine::geom::Vec2;
    use topor_engine::topo::board::{self, BuildOpts};
    use topor_engine::topo::draw::{via_item, Drawer, Plan};
    use topor_engine::topo::init::InitWeights;
    use topor_engine::topo::state::State;
    use topor_engine::vias::ViaSize;
    let p = |v: f64| (v * MM) as i64;
    let pad = |i: usize, net: i32, x: f64, y: f64| {
        format!(
            r#"{{"uuid":"p{i}","ref":"U{i}","number":"1","net":{net},"attr":"pth","center":[{},{}],"rotation_deg":0.0,"layers":[0, 2],"shapes":{{"0":{{"kind":"rect","w":{d},"h":{d}}},"2":{{"kind":"rect","w":{d},"h":{d}}}}},"drill":{{"w":{h},"h":{h}}}}}"#,
            p(x),
            p(y),
            d = p(0.6),
            h = p(0.3)
        )
    };
    let c = [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)];
    let segs: Vec<String> = (0..4).map(|i| format!(r#"{{"kind":"seg","a":[{},{}],"b":[{},{}]}}"#, p(c[i].0), p(c[i].1), p(c[(i + 1) % 4].0), p(c[(i + 1) % 4].1))).collect();
    let s = format!(
        r#"{{"units":"nm","board":"t","layers":[{{"id":0,"name":"F.Cu","kind":"signal"}},{{"id":2,"name":"B.Cu","kind":"signal"}}],"nets":[{{"code":1,"name":"A"}},{{"code":3,"name":"C"}}],"pads":[{},{}],"outline":[{}],"rules":{{"per_net":{{}}}}}}"#,
        pad(0, 1, 2.0, 10.0),
        pad(1, 1, 18.0, 10.0),
        segs.join(",")
    );
    let m = BoardModel::from_json(&s).unwrap();
    let b = board::build(&m, &BuildOpts { steiner_mm: 0.0, ..BuildOpts::default() }).unwrap();
    let conns = b.connections(&m);
    let mut st = State::new(&b.proj);
    let cn = conns.iter().find(|c| c.net == 1).unwrap();
    st.route_conn(cn, &InitWeights::default(), (cn.w + cn.s) / 400_000.0).expect("routes");
    let o = Options::default();
    let checker = Checker::new(&m, &o);
    let v = |x: f64, y: f64| Vec2 { x: x * MM, y: y * MM };
    let mut dr = Drawer::new(&m, &o, &b, &st, &checker);
    dr.force = true;
    // Vias of net 3, owned by router wire 7, on a 0.7 mm grid over the whole board: no legal site.
    let blocker = ViaSize { d: 1_000_000, drill: 500_000 };
    let mut y = 0.4;
    while y <= 19.6 {
        let mut x = 0.4;
        while x <= 19.6 {
            dr.commit(&via_item(3, v(x, -y), blocker, Some(7)));
            x += 0.7;
        }
        y += 0.7;
    }
    let k = st.wires[0].passes.len() / 2;
    let plan = Plan { layers: vec![0, 1], vias: vec![(k, k)], at: vec![k] };
    let mut ids = Vec::new();
    let vias = dr.place_vias(0, &plan, &mut ids).expect("never drop: a via");
    assert_eq!((vias.len(), dr.stats.via_forced), (1, 1), "{:?}", dr.stats);
    let vs = dr.via_viol.get(&0).expect("the forced via's violations");
    assert!(!vs.is_empty());
    for x in vs {
        assert_eq!((x.src.mech, x.src.cand, x.src.run), ("forced_via", "via", 0), "{x:?}");
        if x.against.contains("item:") {
            assert_eq!(x.src.hit_wire, Some(7), "the blocking via's wire: {x:?}");
        }
    }
    assert!(vs.iter().any(|x| x.src.hit_wire == Some(7)), "{vs:?}");
}

/// tests/tw2_metric.rs `model_gaps_keep_both_bands_and_report_the_violation` (erbs/gap_squeeze):
/// two bands kept across a model gap; the band drawn second carries the gap as its violation,
/// tagged `gap_kept` / `band` / `kept`, against the other band's copper (a movable hit).
#[test]
fn a_band_kept_across_a_model_gap_is_tagged_gap_kept() {
    let path = format!("{}/tests/fixtures/erbs/model-gap_squeeze.json", env!("CARGO_MANIFEST_DIR"));
    let m = BoardModel::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let mut val = serde_json::to_value(Options::default()).unwrap();
    val["runs"] = serde_json::json!(1);
    val["topo_rounds"] = serde_json::json!(1);
    val["draw_style"] = serde_json::json!("smooth");
    let r = route(&m, &Options::from_value(val).unwrap());
    assert!(r.erbs.as_ref().is_some_and(|e| e.gap_kept > 0), "{:?}", r.erbs);
    check_counts(&r);
    let g: Vec<_> = r.violations.iter().filter_map(|v| v.prov.as_ref()).filter(|p| p.mech == "gap_kept").collect();
    assert!(!g.is_empty(), "{:?}", r.violations);
    for p in g {
        assert_eq!((p.cand.as_str(), p.cut.as_str(), p.hit.as_str()), ("band", "kept", "movable"), "{p:?}");
        assert!(p.hit_wire.is_some(), "{p:?}");
    }
}

// ---- forced runs and planned necks (draw-absorb A1 deleted, FF-2 DR-11) ----

fn with(m: &str, f: impl Fn(&mut serde_json::Value)) -> BoardModel {
    let mut j: serde_json::Value = serde_json::from_str(m).unwrap();
    f(&mut j);
    BoardModel::from_json(&j.to_string()).expect("fixture parses")
}

/// Track widths (nm) and lengths (nm) of the routed copper.
fn tracks(r: &RouteResult) -> Vec<(i64, f64)> {
    r.items
        .iter()
        .filter_map(|it| match it {
            topor_engine::model::Item::Track(t) => {
                let (a, b) = (t.prim.start(), t.prim.end());
                Some((t.width, ((a.x as f64 - b.x as f64).powi(2) + (a.y as f64 - b.y as f64).powi(2)).sqrt()))
            }
            _ => None,
        })
        .collect()
}

/// Track chains of the routed copper per net and layer between stops (pad centres, vias, ends,
/// T / branch nodes), each walked end to end: `(net, layer, widths in path order, lengths)`. The
/// user rule "never widen again after a neck" (lead 2026-11-27: at most one necked stretch per
/// run, touching a run end, or the whole run) is checked on these (tools/vfy_neck_regrow.py's
/// walk, in Rust).
fn chains(m: &BoardModel, r: &RouteResult) -> Vec<(i32, u32, Vec<i64>, Vec<f64>)> {
    use std::collections::{BTreeMap, BTreeSet};
    type P = (i64, i64);
    let mut segs: Vec<(i32, u32, P, P, i64, f64)> = Vec::new();
    let mut stops: BTreeSet<P> = m.pads.iter().map(|p| (p.center.x, -p.center.y)).collect();
    for it in &r.items {
        match it {
            topor_engine::model::Item::Track(t) => {
                let (a, b) = (t.prim.start(), t.prim.end());
                let (a, b) = ((i64::from(a.x), i64::from(a.y)), (i64::from(b.x), i64::from(b.y)));
                segs.push((t.net, t.layer, a, b, t.width, (((a.0 - b.0) as f64).powi(2) + ((a.1 - b.1) as f64).powi(2)).sqrt()));
            }
            topor_engine::model::Item::Via(v) => {
                stops.insert((v.at.x, v.at.y));
            }
        }
    }
    let mut adj: BTreeMap<(i32, u32, P), Vec<usize>> = BTreeMap::new();
    for (i, s) in segs.iter().enumerate() {
        adj.entry((s.0, s.1, s.2)).or_default().push(i);
        adj.entry((s.0, s.1, s.3)).or_default().push(i);
    }
    let mut seen = vec![false; segs.len()];
    let mut out = Vec::new();
    for (&(net, layer, start), inc) in &adj {
        if inc.len() == 2 && !stops.contains(&start) {
            continue;
        }
        for &e0 in inc {
            if seen[e0] {
                continue;
            }
            let (mut node, mut e) = (start, e0);
            let (mut ws, mut ls) = (Vec::new(), Vec::new());
            loop {
                seen[e] = true;
                let s = segs[e];
                ws.push(s.4);
                ls.push(s.5);
                let nxt = if s.2 == node { s.3 } else { s.2 };
                let at = &adj[&(net, layer, nxt)];
                if at.len() != 2 || stops.contains(&nxt) {
                    break;
                }
                let e2 = if at[0] == e { at[1] } else { at[0] };
                if seen[e2] {
                    break;
                }
                (node, e) = (nxt, e2);
            }
            out.push((net, layer, ws, ls));
        }
    }
    out
}

/// The chains that widen again after a neck: a narrower piece with a wider piece on both sides
/// (a valley), and those narrower at both ends than in their middle; `(net, layer, widths)`.
fn valleys(m: &BoardModel, r: &RouteResult) -> Vec<(i32, u32, Vec<i64>)> {
    chains(m, r)
        .into_iter()
        .filter(|(_, _, ws, _)| {
            let mx = |v: &[i64]| v.iter().copied().max().unwrap_or(0);
            let valley = (1..ws.len().saturating_sub(1)).any(|i| ws[i] < mx(&ws[..i]) && ws[i] < mx(&ws[i + 1..]));
            let both = ws.len() > 1 && ws[0] < mx(ws) && ws[ws.len() - 1] < mx(ws);
            valley || both
        })
        .map(|(n, l, ws, _)| (n, l, ws))
        .collect()
}

/// Pattern `wide_bottleneck_neck` on fx_narrow_gap: the 0.25 mm track's only way is a gap that
/// fits it only at 0.1 mm (the net's floor: min track width 0.1 mm) and the plan (exit_taut off)
/// does not neck it. FF-2 (DR-11, 2026-12-04): the drawing decides no neck, so never drop draws
/// the run once at the plan's full width: 2 clearance violations, the wire named in the forced
/// list with them. The plan-side neck (CB-4) replaces the deleted draw-time shrink.
#[test]
fn a_forced_run_keeps_the_plan_width_and_its_violations() {
    let m = with(include_str!("fixtures/fx-narrow-gap.json"), |j| j["rules"]["min_track_width"] = serde_json::json!(100_000));
    let r = route(&m, &opts());
    assert_eq!((r.routed, r.violations.len()), (1, 2), "the forced run at full width: {:?}", r.violations);
    assert!(tracks(&r).iter().all(|t| t.0 == 250_000), "{:?}", tracks(&r));
    assert!(!r.warnings.iter().any(|w| w.contains("necked from")), "no draw-time neck: {:?}", r.warnings);
    let forced: Vec<&String> = r.warnings.iter().filter(|w| w.starts_with("never drop, forced wires:")).collect();
    assert!(forced.len() == 1 && forced[0].contains(" 2 violations"), "{:?}", r.warnings);
    // FF-2 r2: every named wire carries the labels of a result.json connection
    assert!(r.connections.iter().any(|c| forced[0].contains(&format!("({} -> {})", c.from.label, c.to.label))), "{:?} vs {:?}", forced, r.connections.iter().map(|c| (&c.from.label, &c.to.label)).collect::<Vec<_>>());
    assert_eq!(topor_engine::topo::tidy::off_centre_pad_ends(&m, &r.items).0, 0);
}

/// `[search] exit_taut` on (opt-in, its flip was reverted, lead 2026-11-27): on the same fixture
/// the plan's taut exit test sees the gap and necks the wire itself, so nothing is forced: no
/// violation, one neck from a pad end, no valley, both ends at their pad centres.
#[test]
fn a_planned_neck_with_the_taut_exit_needs_no_shrink() {
    let m = with(include_str!("fixtures/fx-narrow-gap.json"), |j| j["rules"]["min_track_width"] = serde_json::json!(100_000));
    let d = route(&m, &Options::from_json(r#"{"runs": 1, "wall_clock_s": 60.0, "topo_rounds": 3, "exit_taut": true}"#).unwrap());
    assert_eq!((d.routed, d.violations.len()), (1, 0), "{:?}", d.violations);
    assert!(valleys(&m, &d).is_empty(), "{:?}", chains(&m, &d));
    assert!(tracks(&d).iter().any(|t| t.0 < 250_000), "the plan necks the gap: {:?}", tracks(&d));
    assert_eq!(topor_engine::topo::tidy::off_centre_pad_ends(&m, &d.items).0, 0);
}

// ---- draw-absorb A3 (`[drawing] band_passes`) ----

fn opts_with(base: &Options, kv: &[(&str, serde_json::Value)]) -> Options {
    let mut val = serde_json::to_value(base).unwrap();
    for (k, v) in kv {
        val[*k] = v.clone();
    }
    Options::from_value(val).unwrap()
}

fn one_cycle(style: &str) -> Options {
    opts_with(&Options::default(), &[("runs", serde_json::json!(1)), ("topo_rounds", serde_json::json!(1)), ("draw_style", serde_json::json!(style)), ("exit_taut", serde_json::json!(false))])
}

fn fixture(dir: &str, p: &str) -> BoardModel {
    let path = format!("{}/tests/fixtures/{dir}/model-{p}.json", env!("CARGO_MANIFEST_DIR"));
    BoardModel::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap()
}

/// A3 on erbs/qfn_fan (smooth, one cycle): the ERBS check finds one model gap between two fan-out
/// bands; main keeps both across the gap (a clearance violation). One band pass realises the
/// later band again with its partner as a sided wall: the gap is gone before any copper (no gap
/// kept, no violation), the band only a little longer (no detour), all routed.
#[test]
fn a_band_pass_pushes_a_model_gap_apart() {
    let m = fixture("erbs", "qfn_fan");
    let o = one_cycle("smooth");
    let off = route(&m, &opts_with(&o, &[("band_passes", serde_json::json!(0))]));
    let on = route(&m, &opts_with(&o, &[("band_passes", serde_json::json!(1))]));
    let (eo, en) = (off.erbs.as_ref().unwrap(), on.erbs.as_ref().unwrap());
    assert!(eo.gap_kept >= 1 && !off.violations.is_empty() && eo.band_passes == 0, "{eo:?}");
    assert!(en.band_pass_moved >= 1 && en.band_pass_gaps_after < en.band_pass_gaps_before, "{en:?}");
    assert_eq!((en.gap_kept, on.violations.len(), on.routed), (0, 0, off.routed), "{:?}", on.violations);
    let len = |r: &RouteResult| tracks(r).iter().map(|t| t.1).sum::<f64>();
    assert!(len(&on) < 1.01 * len(&off), "length {} -> {}", len(&off) / MM, len(&on) / MM);
}

/// A3 keeps the topology: on erbs/serpentine_bundle (smooth) a wall-pushed realise of the
/// serpentine found a path 60 mm shorter through the pads (another class); the pass refuses a
/// band shorter than its first realise (the walls only add obstacles) or one through a new
/// feature, so the drawing is no worse than main's.
#[test]
fn a_band_pass_never_changes_the_class() {
    let m = fixture("erbs", "serpentine_bundle");
    let o = one_cycle("smooth");
    let off = route(&m, &opts_with(&o, &[("band_passes", serde_json::json!(0))]));
    let on = route(&m, &opts_with(&o, &[("band_passes", serde_json::json!(3))]));
    let (eo, en) = (off.erbs.as_ref().unwrap(), on.erbs.as_ref().unwrap());
    assert_eq!(en.rejected_static, eo.rejected_static, "{en:?}");
    assert!(on.violations.len() <= off.violations.len(), "off {} on {}", off.violations.len(), on.violations.len());
    assert_eq!(on.routed, off.routed);
}

/// A3 off (0 passes) on a fixture with model gaps is main's copper.
#[test]
fn no_band_pass_is_main() {
    let m = fixture("erbs", "river_wrap");
    let o = one_cycle("smooth");
    let a = route(&m, &o);
    let b = route(&m, &opts_with(&o, &[("band_passes", serde_json::json!(0))]));
    assert_eq!(a.items, b.items);
    assert_eq!(a.erbs.as_ref().unwrap().band_pass_gaps_before, 0);
}



/// A3's partner swap (design note §4 A1: the band that yields by key first, then the other) on
/// dvn_crop_q2 (smooth, one cycle, 3 passes): a first yielder whose wall-pushed realise is not
/// kept lets its partner yield in the next pass: 3 stretches move, 21 -> 19 violations. Without
/// the swap only 2 move and the violations stay at 21 (verifier r1 mutant a3_no_swap).
#[test]
#[ignore = "stub-angles r8 (2026-12-08): with octilinear stub copper the dvn_crop_q2 conflict this needs is gone (1 stretch moves, 23 -> 23 violations on and off). [drawing] band_passes is off by default and waits for the K-11/O1 promote-or-delete decision: find a new fixture or delete with the option (backlog)."]
fn a_band_pass_lets_the_partner_yield_when_the_first_yielder_is_put_back() {
    let m = fixture("dvn", "dvn_crop_q2");
    let o = one_cycle("smooth");
    let off = route(&m, &opts_with(&o, &[("band_passes", serde_json::json!(0))]));
    let on = route(&m, &opts_with(&o, &[("band_passes", serde_json::json!(3))]));
    let en = on.erbs.as_ref().unwrap();
    assert!(en.band_pass_moved >= 3, "{en:?}");
    assert!(on.violations.len() < off.violations.len(), "off {} on {}", off.violations.len(), on.violations.len());
    assert_eq!(on.routed, off.routed);
}


