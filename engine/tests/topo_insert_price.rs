//! CB-3 INSERT-PRICE-ONE (docs/dev/design/insert-price-one.md): one price of a wire insertion. The
//! search's own cost of a path ([`State::path_cost`]) is what every keep compares (Polubasov 2010
//! «Оптимизация разводки»: a wire is laid again "along a cheaper path", the path's cost one integral
//! criterion `S = Σ kᵢ xᵢ`), so a move the search prefers is never refused for a term the keep
//! does not see.

mod topo_d6b;

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use topo_d6b::{board, conn, opts};
use topor_engine::topo::board as tb;
use topor_engine::topo::factors::{standard_factors, Event, FactorConfig, Registry, WireCtx};
use topor_engine::topo::init::{Conn, InitWeights, TreeEnd};
use topor_engine::topo::layers::Omega;
use topor_engine::topo::moves::{insert_price, Topo, PRICE_MISS};
use topor_engine::topo::state::State;
mod common;
use common::MM;

/// `PRICE_MISS` is one counter for the whole test binary: the tests that read it take turns.
static MISS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A 30 x 30 mm board: pads A (3, 15) and B (27, 15) of net 1 on F.Cu, a wall of net 2 on both
/// layers at x = 15 from y = 5 to 25 with a 0.7 mm gap at y = 15 (0.8 mm needed at 0.4 mm width
/// with 0.2 mm clearance, 0.6 mm at the 0.2 mm neck floor). Around the wall is about 7.5 mm longer.
fn bottleneck() -> topor_engine::model::BoardModel {
    let pads = vec![
        ("A", 1, 3.0, 15.0, 1.0, 1.0, 0),
        ("B", 1, 27.0, 15.0, 1.0, 1.0, 0),
        ("WN", 2, 15.0, 9.825, 1.0, 9.65, 99),
        ("WS", 2, 15.0, 20.175, 1.0, 9.65, 99),
        ("C", 3, 9.0, 3.0, 1.0, 1.0, 0),
        ("D", 3, 9.0, 27.0, 1.0, 1.0, 0),
    ];
    board(30.0, 30.0, 3, &pads)
}

fn wide(c: Conn) -> Conn {
    Conn { w: 0.4 * MM, ..c }
}

/// Whether wire `w` passes the gap (a point within 1 mm of (15, 15), KiCad frame).
fn through_gap(st: &State, w: usize) -> bool {
    st.polyline(w).iter().any(|p| (p.x - 15.0 * MM).abs() < 1.0 * MM && (p.y + 15.0 * MM).abs() < 1.0 * MM)
}

/// The search's cost of the path it found equals the price of that path ([`State::path_cost`]),
/// with a necked pass, a crossing of another net's wire, taut length, and a tree end with a reward
/// and arms. On main the keep priced the event list, which had no necking, no junction angle, no
/// reward and the room of all layers instead of the pinned ones.
#[test]
fn the_search_cost_is_the_path_price() {
    let m = bottleneck();
    let b = tb::build(&m, &opts()).unwrap();
    for taut in [false, true] {
        let mut st = State::new(&b.proj);
        st.taut_len = taut;
        st.floors.insert(1, 0.2 * MM);
        let wt = InitWeights::default();
        // Net 3 north-south first: net 1 crosses it.
        let c3 = conn(&m, &b, 3, "C", "D");
        st.route_conn(&c3, &wt, 1.0).expect("net 3 routed");
        let c = wide(conn(&m, &b, 1, "A", "B"));
        let ((path, tris), cost) = st.search_priced(&c, &wt, 1.0).expect("a path");
        let (a, z) = (TreeEnd::plain(c.a, c.pa), TreeEnd::plain(c.b, c.pb));
        let again = st.path_cost(&c, &a, &z, &path, &tris, &wt, 1.0).expect("the search walks its own path");
        assert!((again - cost).abs() < 1e-6, "taut {taut}: search {cost} vs path price {again}");
        // A tree end: the branch reward and an arm the new trace leaves at an angle.
        let arm = topor_engine::geom::Vec2 { x: 0.0, y: 1.0 };
        let src = [TreeEnd { adj: -1.0, arms: [Some(arm), None, None, None], ..a }];
        let jw = InitWeights { junction_angle_mm: 10.0, ..wt };
        let (((path, tris), _, _), cost) = st.search_tree_priced(&c, &src, &[z], &jw, 1.0).expect("a tree path");
        let again = st.path_cost(&c, &src[0], &z, &path, &tris, &jw, 1.0).expect("the search walks its own path");
        assert!((again - cost).abs() < 1e-6, "taut {taut}, tree end: search {cost} vs path price {again}");
    }
}

/// The brief's test: a move the search prefers is never refused by the keep price for a missing
/// term. Net 1 lies through the gap, necked (laid with the `necking` weight at 0); the search at
/// the standard weights goes round the wall (7.5 mm longer, cheaper than the neck), and the keep
/// ([`Topo::try_reroute`]) takes it. On main the keep priced the old path without its neck and
/// refused the detour.
#[test]
fn a_move_the_search_prefers_is_never_refused_by_the_keep() {
    let _turn = MISS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let m = bottleneck();
    let b = tb::build(&m, &opts()).unwrap();
    let mut st = State::new(&b.proj);
    st.floors.insert(1, 0.2 * MM);
    let c = wide(conn(&m, &b, 1, "A", "B"));
    let cfg = FactorConfig { weight: BTreeMap::from([("necking".to_string(), 0.0)]), ..FactorConfig::default() };
    let no_neck = Registry::from_config(standard_factors(), &cfg).expect("factors");
    let wt0 = InitWeights::from_registry(&no_neck, &Default::default());
    let w = st.route_conn(&c, &wt0, 1.0).expect("routed").0;
    assert!(through_gap(&st, w), "set-up: without a necking price the wire takes the gap");
    let reg = Registry::standard();
    let wt = InitWeights::from_registry(&reg, &Default::default());
    let path = st.detach(w);
    let found = st.search(&c, &wt, 1.0).expect("a path");
    assert_ne!(found.0, path, "set-up: the search at the standard weights prefers another path");
    st.reattach(w, &path);
    // A crossing no layer assignment separates is a short when drawn: the violation price.
    assert_eq!(wt.same_layer_mm, 1000.0);
    let mut topo = Topo::new(reg, vec![c], vec![3], vec![0], vec![0], c.w + c.s, 2_000_000);
    let miss = PRICE_MISS.load(Ordering::Relaxed);
    let nw = topo.try_reroute(&mut st, w).expect("the keep takes the path the search prefers");
    assert!(!through_gap(&st, nw), "the new wire goes round the wall");
    assert_eq!(PRICE_MISS.load(Ordering::Relaxed), miss, "both paths priced by the search");
}

/// S2b: the relay ([`State::relay`], Polubasov's re-lay of the wires a move touched) keeps a new
/// lay by the search's price, not by length and crossings alone. Net 1 lies necked through the
/// gap; at the standard weights the search goes round the wall, and the relay takes it. On S2a
/// `lay_price` saw only the 7.5 mm longer path and kept the neck.
#[test]
fn relay_keeps_by_the_search_price() {
    let m = bottleneck();
    let b = tb::build(&m, &opts()).unwrap();
    let mut st = State::new(&b.proj);
    st.floors.insert(1, 0.2 * MM);
    let c = wide(conn(&m, &b, 1, "A", "B"));
    let cfg = FactorConfig { weight: BTreeMap::from([("necking".to_string(), 0.0)]), ..FactorConfig::default() };
    let no_neck = Registry::from_config(standard_factors(), &cfg).expect("factors");
    let w = st.route_conn(&c, &InitWeights::from_registry(&no_neck, &Default::default()), 1.0).expect("routed").0;
    assert!(through_gap(&st, w), "set-up: without a necking price the wire takes the gap");
    let wt = InitWeights::from_registry(&Registry::standard(), &Default::default());
    let replaced = st.relay(&[w], 1, &|_| Some((c, wt, 1.0)));
    let [(old, new)] = replaced[..] else { panic!("the relay keeps the search's path: {replaced:?}") };
    assert_eq!(old, w);
    assert!(!through_gap(&st, new), "the new lay goes round the wall");
    // Laid again at the same weights, the path the search found is not replaced by itself.
    assert!(st.relay(&[new], 1, &|_| Some((c, wt, 1.0))).is_empty());
}

/// S2c: an over-room pass is priced once, at the `overflow` weight inside the path's price. The
/// gap is 0.6 mm (no neck floor: a 0.25 mm trace with its clearances over-fills it; the search
/// prices its passes at 4 x `overflow`); with `overflow` at 3 mm the search goes through it
/// (the straight 24 mm + 12) rather than round the wall (38.8 mm), and the reroute keeps that. On S2b the keep added `over_mm` per over-room or unsafe pass on
/// top of the price and refused it.
#[test]
fn an_overflow_pass_is_priced_once() {
    let pads = vec![
        ("A", 1, 3.0, 15.0, 1.0, 1.0, 0),
        ("B", 1, 27.0, 15.0, 1.0, 1.0, 0),
        ("WN", 2, 15.0, 9.85, 1.0, 9.7, 99),
        ("WS", 2, 15.0, 20.15, 1.0, 9.7, 99),
    ];
    let m = board(30.0, 30.0, 2, &pads);
    let b = tb::build(&m, &opts()).unwrap();
    let mut st = State::new(&b.proj);
    let c = conn(&m, &b, 1, "A", "B");
    let reg_of = |over: f64| Registry::from_config(standard_factors(), &FactorConfig { weight: BTreeMap::from([("overflow".to_string(), over)]), ..FactorConfig::default() }).expect("factors");
    let w = st.route_conn(&c, &InitWeights::from_registry(&reg_of(1000.0), &Default::default()), 1.0).expect("routed").0;
    assert!(!through_gap(&st, w), "set-up: at a dear overflow the wire goes round the wall");
    let reg = reg_of(3.0);
    let wt = InitWeights::from_registry(&reg, &Default::default());
    let path = st.detach(w);
    let (_, cost) = st.search_priced(&c, &wt, 1.0).expect("a path");
    // the straight A-B line (the pads' distance) plus 4 overflow prices at 3 mm, each once
    let straight = (m.pads[0].center.x - m.pads[1].center.x).abs() as f64 / MM;
    assert!((cost - (straight + 4.0 * 3.0)).abs() < 0.1, "set-up: through the gap, 4 overflow prices once each: {cost} vs {straight} + 12");
    st.reattach(w, &path);
    let mut topo = Topo::new(reg, vec![c], vec![3], vec![0], vec![0], c.w + c.s, 2_000_000);
    let nw = topo.try_reroute(&mut st, w).expect("the keep takes the path the search prefers");
    assert!(through_gap(&st, nw), "the new wire goes through the gap");
}

/// PL-7 (CB-3 S2f): the search prices a layer change of a wire at `via x ω` of its width. A on
/// F.Cu, B on B.Cu: every path changes layer once; at ω 2 (`priority_weight [1, 0]`, a 0.4 mm wire
/// over the 0.2 mm default) the path costs one via price more than at ω 1. Mutant f_search_om1
/// (ω 1 in the search) priced both the same.
#[test]
fn the_search_prices_a_via_at_its_priority_weight() {
    let pads = vec![("A", 1, 3.0, 15.0, 1.0, 1.0, 0), ("B", 1, 27.0, 15.0, 1.0, 1.0, 2)];
    let m = board(30.0, 30.0, 2, &pads);
    let b = tb::build(&m, &opts()).unwrap();
    let c = wide(conn(&m, &b, 1, "A", "B"));
    let wt = InitWeights::from_registry(&Registry::standard(), &Default::default());
    let cost = |om: Omega| {
        let mut st = State::new(&b.proj);
        st.omega = om;
        st.search_priced(&c, &wt, 1.0).expect("a path").1
    };
    let one = cost(Omega::default());
    let two = cost(Omega { a_w: 1.0, a_t: 0.0, w_def: 0.2 * MM });
    assert!((two - one - wt.forced_layer_mm).abs() < 1e-6, "one via at ω 2: {one} -> {two} (via {})", wt.forced_layer_mm);
}

/// S2a: the corridor walk prices a path to its own end, never an earlier one. The search's path
/// A -> B, extended by one more pass across a spoke of B's fan (still in a triangle of B), costs
/// more than the path itself: the walk may not end in the triangle the extension passes through.
/// Mutant a_corridor_end (end anywhere in the corridor) priced the extended path as the shorter one.
#[test]
fn a_path_is_priced_to_its_own_end() {
    let pads = vec![("A", 1, 3.0, 15.0, 1.0, 1.0, 0), ("B", 1, 27.0, 15.0, 1.0, 1.0, 0)];
    let m = board(30.0, 30.0, 2, &pads);
    let b = tb::build(&m, &opts()).unwrap();
    let st = State::new(&b.proj);
    let c = conn(&m, &b, 1, "A", "B");
    let wt = InitWeights::default();
    let ((path, tris), _) = st.search_priced(&c, &wt, 1.0).expect("a path");
    let pr = &b.proj;
    let t = *tris.last().unwrap();
    let entry = path.last().map(|x| x.0);
    let (e, nt) = (0..pr.edges.len())
        .filter(|&e| Some(e) != entry && pr.edges[e].contains(&c.b) && pr.edge_tris[e].contains(&Some(t)))
        .find_map(|e| pr.edge_tris[e].iter().flatten().copied().find(|&x| x != t).map(|nt| (e, nt)))
        .expect("set-up: a spoke of B's fan out of the last triangle");
    let (mut p2, mut t2) = (path.clone(), tris.clone());
    p2.push((e, 0));
    t2.push(nt);
    let (a, z) = (TreeEnd::plain(c.a, c.pa), TreeEnd::plain(c.b, c.pb));
    let own = st.path_cost(&c, &a, &z, &path, &tris, &wt, 1.0).expect("the path is priced");
    let longer = st.path_cost(&c, &a, &z, &p2, &t2, &wt, 1.0).expect("the extended path is priced");
    assert!(longer > own + 1e-6, "the extended path is priced to its own end: {own} -> {longer}");
}

/// CB-3 F2 (verifier): a path that crosses the same gap twice (here: once round B's centre and on
/// across the first spoke again, as a wire wound round a pad; bh26 net 106) is walked by the search
/// and priced by it. On 3c6f292d the walk kept one node per gap and dropped the second crossing:
/// the path had no search price and fell back to a second price (its event list).
#[test]
fn a_path_round_a_pad_is_walked() {
    let pads = vec![("A", 1, 3.0, 15.0, 1.0, 1.0, 0), ("B", 1, 27.0, 15.0, 1.0, 1.0, 0)];
    let m = board(30.0, 30.0, 2, &pads);
    let b = tb::build(&m, &opts()).unwrap();
    let st = State::new(&b.proj);
    let c = conn(&m, &b, 1, "A", "B");
    let wt = InitWeights::default();
    let ((mut path, mut tris), _) = st.search_priced(&c, &wt, 1.0).expect("a path");
    let pr = &b.proj;
    // Round B's centre: across one spoke after the other until the path is back in its last
    // triangle, then across the first spoke once more.
    let mut first: Option<(usize, usize)> = None;
    let mut prev = path.last().map(|x| x.0);
    loop {
        let t = *tris.last().unwrap();
        let (e, nt) = (0..pr.edges.len())
            .filter(|&e| Some(e) != prev && pr.edges[e].contains(&c.b) && pr.edge_tris[e].contains(&Some(t)))
            .find_map(|e| pr.edge_tris[e].iter().flatten().copied().find(|&x| x != t).map(|nt| (e, nt)))
            .expect("set-up: B's fan is closed");
        path.push((e, 0));
        tris.push(nt);
        prev = Some(e);
        if first == Some((e, nt)) {
            break;
        }
        if first.is_none() {
            first = Some((e, nt));
        }
        assert!(path.len() < 200, "set-up: the fan closes");
    }
    let (a, z) = (TreeEnd::plain(c.a, c.pa), TreeEnd::plain(c.b, c.pb));
    assert!(st.path_cost(&c, &a, &z, &path, &tris, &wt, 1.0).is_some(), "the search walks a path that crosses one gap twice");
}

/// CB-3 F2: a path the search cannot walk (here cut off half way, so it does not end at B) has no
/// path price: it is priced as its connection left open (`Event::Open`, the violation factor's
/// never-drop price), counted in `PRICE_MISS`; no second price list (on 3c6f292d its events).
#[test]
fn an_unwalkable_path_is_priced_as_open() {
    let _turn = MISS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let pads = vec![("A", 1, 3.0, 15.0, 1.0, 1.0, 0), ("B", 1, 27.0, 15.0, 1.0, 1.0, 0)];
    let m = board(30.0, 30.0, 2, &pads);
    let b = tb::build(&m, &opts()).unwrap();
    let mut st = State::new(&b.proj);
    let c = conn(&m, &b, 1, "A", "B");
    let wt = InitWeights::default();
    let w = st.route_conn(&c, &wt, 1.0).expect("routed").0;
    let wire = st.wires[w].clone();
    let path = st.detach(w);
    let k = path.len() / 2;
    let reg = Registry::standard();
    let ctx = WireCtx::default();
    let ends = [TreeEnd::plain(c.a, c.pa), TreeEnd::plain(c.b, c.pb)];
    let miss = PRICE_MISS.load(Ordering::Relaxed);
    let p = insert_price(&st, &c, &ends, &wire, &path[..k], &wire.tris[..k + 1], &reg, &ctx, 1.0);
    let open = reg.price(&Event::Open { pitch_nm: wire.w + wire.s, len_nm: 24.0 * MM, cause: String::new() }, &ctx);
    assert!((p - open).abs() < 1e-6, "priced as open: {p} vs {open}");
    assert!(open > 1000.0);
    assert_eq!(PRICE_MISS.load(Ordering::Relaxed), miss + 1);
}

/// CB-3 S2d (RA-3, vfy F3): one board evaluation. P4 judges its plan by the number the TopoR loop
/// judges the same plan by: the objective's value (length + via weight x vias) plus the `violation`
/// weight per predicted violation, plus the graded rest (over-full capacity, via squeeze), never
/// less. The loop is stopped at its first move, so its pick is the plan P4 ended with. On 3d2ff254
/// P4 reported its own score ("objective 557": the capacity priced at the `overflow` weight inside
/// it), the two violations of this plan unpriced against the loop's 3168.
#[test]
fn p4_and_the_loop_judge_a_plan_by_one_evaluation() {
    let m = topor_engine::model::BoardModel::from_json(include_str!("fixtures/esp-rust-board-usb-crop.json")).expect("fixture parses");
    let o = topor_engine::model::Options::from_json(r#"{"runs": 1, "topo_rounds": 1, "stop_when_stable": true, "reroute_rounds": 4, "crossing_rules": false, "moves": false}"#).expect("options");
    let mut ctl = topor_engine::control::RunControl::new();
    ctl.set_test_hook(|pt| pt == "loop move");
    let r = topor_engine::route::route_with(&m, &o, &ctl);
    let line = |start: &str| r.warnings.iter().find(|w| w.starts_with(start)).unwrap_or_else(|| panic!("{start}: {:#?}", r.warnings)).as_str();
    let num = |s: &str, after: &str| -> f64 { s.split(after).nth(1).and_then(|t| t.split(|c: char| !(c.is_ascii_digit() || c == '.')).next()).and_then(|t| t.parse().ok()).unwrap_or_else(|| panic!("{after:?} in {s}")) };
    let (p4, lp) = (line("P4 negotiated"), line("TopoR loop (Polubasov"));
    // (3d2ff254 calls the number "objective")
    let p4_eval: f64 = p4.split("evaluation ").nth(1).or_else(|| p4.split("objective ").nth(1)).and_then(|t| t.split(" -> ").nth(1)).and_then(|t| t.split(',').next()).and_then(|t| t.parse().ok()).expect("evaluation a -> b");
    let (viol_n, vias, len) = (num(lp, "predicted "), num(lp, " violations, "), num(lp, " vias, "));
    assert_eq!((viol_n, vias), (2.0, 8.0), "premise: the loop's initial pick is P4's plan: {lp}");
    let o = Registry::standard();
    let (viol_mm, base) = (num(lp, "violation weight ("), len + o.weight("via").expect("via weight") * vias);
    let floor = base + viol_mm * viol_n;
    assert!(p4_eval >= floor - 0.6, "P4's evaluation {p4_eval} prices the plan's {viol_n} violations at {viol_mm} mm each ({floor} at least): {p4}");
}
