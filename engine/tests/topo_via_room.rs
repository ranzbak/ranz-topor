//! via-room-split (docs/dev/design/via-room.md "Static room"): the plan's and the relocation's via room
//! is KiCad's binding rule: copper clearance (a custom clearance region's where one matches,
//! layer-bound ones too), the drill's hole clearance (the via reach), hole_to_hole to every board
//! drill (any net, the own net's too) and the copper-to-edge clearance. The approved patterns
//! cross_via_squeezed and via_pair_room guard the via sites. PAIR: two planned vias of other
//! nets with nothing between them keep their discs' clearance and hole_to_hole
//! (`viacut::disc_over`, priced in the plan's capacity model).

use topor_engine::control::RunControl;
use topor_engine::geom::Vec2;
use topor_engine::model::{BoardModel, Options};
use topor_engine::route::{route_with, RouteResult};
use topor_engine::topo::demand::Item;
use topor_engine::topo::viacut::disc_over;

const MM: f64 = 1e6;

fn model(name: &str) -> BoardModel {
    let path = format!("{}/tests/fixtures/xvs/model-{name}.json", env!("CARGO_MANIFEST_DIR"));
    BoardModel::from_json(&std::fs::read_to_string(path).expect("fixture")).expect("fixture parses")
}

/// Defaults, one run, seed 0, one round (the det s0 setting of the ladder), with `extra` keys.
fn run_defaults(m: &BoardModel, extra: &[(&str, serde_json::Value)]) -> RouteResult {
    let mut val = serde_json::to_value(Options::default()).unwrap();
    val["runs"] = serde_json::json!(1);
    val["seed"] = serde_json::json!(0);
    val["topo_rounds"] = serde_json::json!(1);
    for (k, v) in extra {
        val[*k] = v.clone();
    }
    let o = Options::from_value(val).unwrap();
    let ctl = RunControl::new();
    ctl.limit.init(86400.0);
    route_with(m, &o, &ctl)
}

fn lengths(r: &RouteResult) -> Vec<(String, f64, usize)> {
    r.connections.iter().map(|c| (c.name.clone(), c.length_nm as f64 / 1e6, c.violations)).collect()
}

/// The disc pair term: none when the discs keep their clearance; else one counted violation plus
/// the deficit over the pitch, growing with the overlap (no step above 0). CB-2 (DU-4, user
/// 2026-11-30 "hole to hole ... same-net vias too"): the own net's discs may touch, but its drills
/// keep `hole_to_hole` (qm MAX_I2S0: two own-net vias 0.34 mm apart, KiCad hole_to_hole).
#[test]
fn disc_over_is_graded_and_own_net_keeps_hole_to_hole() {
    let p = Vec2 { x: 0.0, y: 0.0 };
    let at = |d: f64| Vec2 { x: d * MM, y: 0.0 };
    let a = Item { net: 1, w: 0.6 * MM, s: 0.15 * MM };
    let b = Item { net: 2, w: 0.6 * MM, s: 0.2 * MM };
    let none = f64::NEG_INFINITY;
    // need: 0.3 + 0.3 + 0.2 = 0.8 mm centre to centre
    assert_eq!(disc_over(p, a, at(0.8), b, none, 0.0), None);
    assert_eq!(disc_over(p, a, at(1.5), b, none, 0.0), None);
    assert_eq!(disc_over(p, a, at(0.37), Item { net: 1, ..b }, none, 0.0), None, "the own net's discs are no obstacle");
    // own net, 0.3 mm drills, hole_to_hole 0.25: the centres keep 0.55 mm
    let (fo, co) = disc_over(p, a, at(0.37), Item { net: 1, ..b }, 0.55 * MM, 0.0).expect("own net: 0.18 mm short of hole_to_hole");
    assert!(co && (fo - (1.0 + 0.18 / 0.8)).abs() < 1e-6, "{fo}");
    assert_eq!(disc_over(p, a, at(0.56), Item { net: 1, ..b }, 0.55 * MM, 0.0), None, "own net past hole_to_hole");
    let (f1, c1) = disc_over(p, a, at(0.75), b, none, 0.0).expect("0.05 mm short");
    let (f2, c2) = disc_over(p, a, at(0.37), b, none, 0.0).expect("0.43 mm short (the qmtech DDC pair)");
    assert!(c1 && c2);
    assert!((f1 - (1.0 + 0.05 / 0.8)).abs() < 1e-6 && (f2 - (1.0 + 0.43 / 0.8)).abs() < 1e-6, "{f1} {f2}");
    // with the over-full ramp: graded from 0, counted only from the ramp on
    let (g, c) = disc_over(p, a, at(0.75), b, none, 0.1 * MM).expect("ramped");
    assert!(!c && g > 0.0 && g < f1);
}

/// via-room-split PAIR (via-site-truth r11, KiCad `hole_to_hole`): 0.4 / 0.3 mm vias, clearance 0.1 mm, hole to hole
/// 0.25 mm: the discs need 0.5 mm centre to centre, the drills 0.15 + 0.15 + 0.25 = 0.55 mm. At
/// 0.52 mm only the drills bind: one counted violation plus 0.03 / 0.5 (pitch 0.4 + 0.1); at
/// 0.56 mm both fit. The qmtech ADV_DDCSCL / ADV_DDCSDA case (0.56 / 0.3 mm vias 0.49 mm apart:
/// KiCad hole_to_hole 0.19 < 0.25) is one where the copper binds first; the hole term is the bound
/// with rings below `(hole_to_hole - clearance) / 2`.
#[test]
fn disc_over_keeps_hole_to_hole() {
    let p = Vec2 { x: 0.0, y: 0.0 };
    let at = |d: f64| Vec2 { x: d * MM, y: 0.0 };
    let a = Item { net: 1, w: 0.4 * MM, s: 0.1 * MM };
    let b = Item { net: 2, ..a };
    let hh = 0.55 * MM;
    assert_eq!(disc_over(p, a, at(0.52), b, f64::NEG_INFINITY, 0.0), None, "the copper alone fits at 0.52 mm");
    assert_eq!(disc_over(p, a, at(0.56), b, hh, 0.0), None);
    let (f, c) = disc_over(p, a, at(0.52), b, hh, 0.0).expect("0.03 mm short of hole_to_hole");
    assert!(c && (f - (1.0 + 0.03 / 0.5)).abs() < 1e-6, "{f}");
}

/// Approved pattern cross_via_squeezed (reports/cross-vs-length-png/cross_via_squeezed.png, user
/// 2026-11-27) as a site-truth GUARD: A (back pad to front pad, 21.0 mm straight) changes layer
/// between X1 (F.Cu) and X2 (B.Cu), 1.0 mm apart where its via needs 1.25 mm; X2 can bow round the
/// via. With the crossing price out of the way (`[factors] crossing = 1`) the expected answer is
/// drawn: A straight with its via between them, X2 bowed (+0.26 mm), 1 via, no violation. The via
/// room rules must keep that via sited (a crosser that can shift is no wall).
#[test]
fn cross_via_squeezed_stays_sited_and_bows_x2() {
    let low = serde_json::json!({"weight": {"crossing": 1.0}, "scope": {}, "report": {}});
    let r = run_defaults(&model("cross_via_squeezed"), &[("factors", low)]);
    let got = lengths(&r);
    assert_eq!(r.routed, r.connections_total, "every connection routes: {got:?}");
    let len = |n: &str| got.iter().find(|c| c.0.starts_with(n)).unwrap_or_else(|| panic!("no {n} in {got:?}")).1;
    assert!(got.iter().all(|c| c.2 == 0), "no violation: {got:?}");
    assert!(len("A") <= 21.0 * 1.01, "A straight (21.0 mm): {got:?}");
    assert!(len("X1") <= 18.0 * 1.01 && len("X2") > 18.05 && len("X2") <= 18.0 + 1.0, "X1 straight, X2 bows a little: {got:?}");
    assert_eq!(r.vias, 1, "{got:?}");
}

/// The same pattern at defaults. Ignored: main and this branch detour A round the pair (29.3 mm)
/// because of the crossing price (2 x 20 mm in P2, 2 x 5 mm in the loop: straight 31 mm > 29.3),
/// not because of the via site; that is its own engine-bug item (crossing price, cross-vs-length
/// Part B, lead 2026-11-27). Un-ignore when the crossing price lands.
#[test]
#[ignore = "crossing price item (cross-vs-length Part B): A detours at the default crossing price"]
fn cross_via_squeezed_at_defaults() {
    let r = run_defaults(&model("cross_via_squeezed"), &[]);
    let got = lengths(&r);
    let len = |n: &str| got.iter().find(|c| c.0.starts_with(n)).unwrap_or_else(|| panic!("no {n} in {got:?}")).1;
    assert!(got.iter().all(|c| c.2 == 0), "no violation: {got:?}");
    assert!(len("A") <= 21.0 * 1.01, "A straight (21.0 mm), no detour: {got:?}");
}

/// Approved pattern via_pair_room (harness/vst_patterns.py, user 2026-11-27, "okay for non diff
/// pairs"), routed with the plugin's own engine options (options-via_pair_room.json, dumped with
/// TOPOR_DUMP_ENGINE_INPUT at the branch defaults) and `extra` keys. P and Q run 0.55 mm apart
/// from F.Cu pads to B.Cu pads; one window between an F.Cu and a B.Cu wall takes both vias.
fn via_pair_room(extra: &[(&str, serde_json::Value)]) -> (RouteResult, Vec<(i32, f64, f64)>) {
    let m = model("via_pair_room");
    let path = format!("{}/tests/fixtures/xvs/options-via_pair_room.json", env!("CARGO_MANIFEST_DIR"));
    let mut val: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).expect("options")).expect("json");
    for (k, v) in extra {
        val[*k] = v.clone();
    }
    let o = Options::from_value(val).expect("options parse");
    let ctl = RunControl::new();
    ctl.limit.init(86400.0);
    let r = route_with(&m, &o, &ctl);
    let vias = r.items.iter().filter_map(|i| if let topor_engine::model::Item::Via(v) = i { Some((v.net, v.at.x as f64 / MM, v.at.y as f64 / MM)) } else { None }).collect();
    (r, vias)
}

/// The expected answer's via half: 2 vias, each on its own wire's line (P y 1.725, Q y 2.275),
/// staggered so their discs keep the clearance (0.75 mm centre to centre), no violation.
fn assert_staggered(r: &RouteResult, vias: &[(i32, f64, f64)]) {
    assert!(r.violations.is_empty(), "{:?}", r.violations);
    assert_eq!(vias.len(), 2, "{vias:?}");
    let y = |net: i32| if net == 1 { 1.725 } else { 2.275 };
    assert!(vias.iter().all(|v| (v.2 - y(v.0)).abs() < 1e-3), "each via on its wire's line: {vias:?}");
    let d = ((vias[0].1 - vias[1].1).powi(2) + (vias[0].2 - vias[1].2).powi(2)).sqrt();
    assert!(d >= 0.75 - 1e-3, "the vias keep their clearance: {d} {vias:?}");
}

/// With the via discs at their real heights (`[capacity] via_disc_height`, the parked via
/// capacity model) the plan staggers the vias and both wires stay at the expected length class.
#[test]
fn via_pair_room_staggers_with_the_disc_height() {
    let (r, vias) = via_pair_room(&[("via_disc_height", serde_json::json!(true))]);
    assert_staggered(&r, &vias);
    let got = lengths(&r);
    assert!(got.iter().all(|c| c.1 <= 8.4 + 0.15), "no detour (straight 8.4 mm each): {got:?}");
}

/// The user's remark (2026-11-27): each wire on one line through its via, no jog at the via or
/// the pad ends (8.4 mm each). Ignored: at the pattern's exact clearance (track to the other via
/// 0.55 mm = 0.1 + 0.15 + 0.3) the drawing jogs the far-side run 0.12 mm away from the other via
/// (8.499 mm); 0.05 mm of slack (Q 0.6 mm away) draws both straight. Drawing item, not the site.
#[test]
#[ignore = "drawing: a run at exactly zero slack past the other net's via jogs 0.12 mm (lead places it)"]
fn via_pair_room_one_line_through_each_via() {
    let (r, vias) = via_pair_room(&[("via_disc_height", serde_json::json!(true))]);
    assert_staggered(&r, &vias);
    let got = lengths(&r);
    assert!(got.iter().all(|c| (c.1 - 8.4).abs() < 1e-3), "one line per wire: {got:?}");
}

/// At the defaults (disc on the edge line) the plan sees the two discs on one edge as over-full
/// and bends both wires (as main: P 8.63, Q 9.07 mm). Ignored until the capacity model resumes.
#[test]
#[ignore = "capacity model (via-plan, parked)"]
fn via_pair_room_at_defaults() {
    let (r, vias) = via_pair_room(&[]);
    assert_staggered(&r, &vias);
    let got = lengths(&r);
    assert!(got.iter().all(|c| c.1 <= 8.4 + 0.15), "no detour: {got:?}");
}

/// The figure `key` of the round's layers line (`plan handed to the drawing: N over-full
/// edge-layers, N vias without a site`) or the relocation line (`N vias, N moved`).
fn count(r: &RouteResult, line: &str, key: &str) -> usize {
    let l = r.warnings.iter().find(|w| w.contains(line)).unwrap_or_else(|| panic!("no line {line:?}: {:?}", r.warnings));
    let n = l.split(line).nth(1).and_then(|t| t.split(key).next()).and_then(|t| t.rsplit(' ').next()).unwrap_or_else(|| panic!("{key:?} in {l}"));
    n.parse().unwrap_or_else(|_| panic!("{key:?} in {l}"))
}

/// vfy-via-reloc-pack V2 (F1, invariant I3): the via relocation prices its moves in the plan's
/// capacity model and hands the plan back as it was, the no-site counts included (they are
/// repriced per moved wire against the other wires' vias, so restoring the traversals wire by
/// wire leaves them depending on the order). via_pair_room at the det s0 defaults: the relocation
/// moves both vias; the plan handed to the drawing has as many vias without a site as with the
/// relocation off (0; with the counts not restored, 1, and the debug build's I3 assert trips).
#[test]
fn the_relocation_hands_back_the_plans_no_site_count() {
    let m = model("via_pair_room");
    let (on, off) = (run_defaults(&m, &[]), run_defaults(&m, &[("via_relocate", serde_json::json!(false))]));
    assert!(count(&on, "via relocation (", " moved in their free interval") >= 1, "the relocation moves a via: {:?}", on.warnings);
    let plan = "plan handed to the drawing: ";
    assert_eq!(count(&on, plan, " vias without a site"), count(&off, plan, " vias without a site"));
}

/// via-site-truth r10 board: 30 x 20 mm, two net-1 SMD pads, a net-1 THT pad T at (15, 10) mm
/// (round 1.2 mm, drill 0.8 mm, its hole in `holes`), net-class via 0.4 / 0.3 mm, clearance 0.2,
/// hole clearance `hc`, hole to hole `h2h` (mm).
fn hole_board(hc: f64, h2h: f64) -> BoardModel {
    let p = |v: f64| (v * MM) as i64;
    let c = [(0.0, 0.0), (30.0, 0.0), (30.0, 20.0), (0.0, 20.0)];
    let segs: Vec<String> = (0..4).map(|i| format!(r#"{{"kind":"seg","a":[{},{}],"b":[{},{}]}}"#, p(c[i].0), p(c[i].1), p(c[(i + 1) % 4].0), p(c[(i + 1) % 4].1))).collect();
    let smd = |r: &str, x: f64| format!(r#"{{"uuid":"{r}","ref":"{r}","number":"1","net":1,"attr":"smd","center":[{},{}],"rotation_deg":0.0,"layers":[0],"shapes":{{"0":{{"kind":"rect","w":{s},"h":{s}}}}}}}"#, p(x), p(3.0), s = p(1.0));
    let tht = format!(r#"{{"uuid":"T","ref":"T","number":"1","net":1,"attr":"pth","center":[{x},{y}],"rotation_deg":0.0,"layers":[0,2],"drill":{{"w":{d},"h":{d}}},"shapes":{{"0":{{"kind":"circle","d":{w}}},"2":{{"kind":"circle","d":{w}}}}}}}"#, x = p(15.0), y = p(10.0), d = p(0.8), w = p(1.2));
    let s = format!(
        r#"{{"units":"nm","board":"t","layers":[{{"id":0,"name":"F.Cu","kind":"signal"}},{{"id":2,"name":"B.Cu","kind":"signal"}}],
            "nets":[{{"code":1,"name":"A"}},{{"code":2,"name":"B"}}],"pads":[{},{},{tht}],"outline":[{}],
            "holes":[{{"at":[{},{}],"d":{},"kind":"pth"}}],
            "rules":{{"default":{{"clearance":200000,"width":250000,"via_d":400000,"via_drill":300000}},"hole_clearance":{},"hole_to_hole":{},"min_connection":127000,"max_error":5000,"per_net":{{}}}}}}"#,
        smd("A1", 3.0),
        smd("A2", 27.0),
        segs.join(","),
        p(15.0),
        p(10.0),
        p(0.8),
        p(hc),
        p(h2h)
    );
    BoardModel::from_json(&s).expect("hole board parses")
}

/// via-site-truth r10 (user 2026-11-30: "hole to hole clearance is also a factor"): the plan's
/// via room (pack.rs `site_room_of`, and cutflow `point_free`, the static site point) keeps KiCad's `hole_to_hole` from every board drill,
/// the via's own net's THT pad included (its copper is no bound for its own net): with a 0.5 mm
/// rule the 0.3 mm drill needs 0.4 + 0.15 + 0.5 = 1.05 mm from T's centre, so a point 1.0 mm away
/// has 0.15 mm of reach room (< the 0.2 mm via radius) for either net, though a foreign via's
/// copper there keeps its 0.2 mm clearance to T's ring. Without the drill (mutant: no hole term)
/// the own net's room is unbounded.
#[test]
fn hole_to_hole_binds_the_plans_via_room() {
    use topor_engine::topo::board::{self, BuildOpts};
    use topor_engine::topo::cutflow::point_free;
    use topor_engine::topo::pack::Packer;
    let m = hole_board(0.25, 0.5);
    let opts = BuildOpts { existing_vias: true, keepouts: true, copper_shapes: true, ..BuildOpts::default() };
    let b = board::build(&m, &opts).expect("builds");
    assert_eq!(b.proj.holes, vec![(Vec2 { x: 15.0 * MM, y: -10.0 * MM }, 0.4 * MM)]);
    let o = Options::default();
    let pk = Packer::for_model(&m, &o, &b.proj);
    // reach 0.2 (copper binds the via itself: 0.2 + 0.2 = 0.15 + 0.25); hole term 0.5 + 0.15 - 0.2
    assert!((pk.via_d(1) - 0.4 * MM).abs() < 1.0 && (pk.via_hole_k(1) - 0.45 * MM).abs() < 1.0, "{} {}", pk.via_d(1), pk.via_hole_k(1));
    // PAIR: two first-size vias' drills keep 0.15 + 0.15 + 0.5 mm centre to centre, any net
    assert!((pk.pair_hole_need(1, 2) - 0.8 * MM).abs() < 1.0 && (pk.pair_hole_need(1, 1) - 0.8 * MM).abs() < 1.0, "{}", pk.pair_hole_need(1, 2));
    let q = Vec2 { x: 16.0 * MM, y: -10.0 * MM };
    let eps = pk.eps();
    for net in [1, 2] {
        let f = point_free(&b.proj, &pk, q, net, 0.2 * MM);
        assert!((f - (0.15 * MM - eps)).abs() < 1.0, "net {net}: hole-to-hole room {f}");
    }
    // the triangles round T: a finite room for its own net, bound by the drill alone
    let tri_of = |pr: &topor_engine::topo::state::Projection, p: Vec2| (0..pr.tris.len()).find(|&t| topor_engine::topo::state::point_in_poly(p, &pr.tris[t].map(|v| pr.pos[v]))).expect("a triangle");
    let near_t = [Vec2 { x: 15.0 * MM, y: -10.8 * MM }, Vec2 { x: 15.8 * MM, y: -10.0 * MM }, Vec2 { x: 14.2 * MM, y: -10.0 * MM }, Vec2 { x: 15.0 * MM, y: -9.2 * MM }];
    let room = |pr: &topor_engine::topo::state::Projection, pk: &Packer| near_t.iter().map(|&p| pk.site_room(tri_of(pr, p), 1, 0.2 * MM)).fold(f64::INFINITY, f64::min);
    let with = room(&b.proj, &pk);
    let mut b0 = board::build(&m, &opts).expect("builds");
    b0.proj.holes.clear();
    let pk0 = Packer::for_model(&m, &o, &b0.proj);
    let without = room(&b0.proj, &pk0);
    assert!(with.is_finite() && with < without, "own net: the drill bounds the site room ({with} vs {without})");
    assert!(point_free(&b0.proj, &pk0, q, 1, 0.2 * MM) > 5.0 * MM, "without the drill the own pad is no bound (the board edge, r11, is 10 mm away)");
}

/// via-site-truth r10: where the via-hole clearance binds (0.4 / 0.3 mm via, hole clearance
/// 0.27 mm > clearance 0.2 + ring 0.05) the plan's via reach is the drill's (0.15 + 0.27 - 0.2 =
/// 0.22 mm, `vias::via_reach`), so a point 0.6 + 0.4 mm from T's centre (copper room 0.2 = the
/// via radius) has no room for a foreign via: 0.2 < 0.22. The hole-to-hole rule (0.25 mm) does
/// not bind there (0.4 + 0.15 + 0.25 = 0.8 mm).
#[test]
fn hole_clearance_binds_the_via_reach() {
    use topor_engine::topo::board::{self, BuildOpts};
    use topor_engine::topo::cutflow::point_free;
    use topor_engine::topo::pack::Packer;
    let m = hole_board(0.27, 0.25);
    let b = board::build(&m, &BuildOpts { existing_vias: true, keepouts: true, copper_shapes: true, ..BuildOpts::default() }).expect("builds");
    let pk = Packer::for_model(&m, &Options::default(), &b.proj);
    assert!((pk.via_d(2) - 0.44 * MM).abs() < 1.0, "reach diameter {}", pk.via_d(2));
    let q = Vec2 { x: 16.0 * MM, y: -10.0 * MM };
    let f = point_free(&b.proj, &pk, q, 2, 0.2 * MM);
    // CB-2: less T's sagitta (its 16-gon lies inside the ring, the drawing and the checker see the ring)
    let sag = t_sag(&b.proj);
    assert!(f < 0.5 * pk.via_d(2) && f > 0.2 * MM - sag - 0.01 * MM, "copper room {f} below the drill's reach");
}

/// via-site-truth r11 (KiCad Board Setup -> Constraints `copper_edge_clearance`): the plan's via
/// room (`cutflow::point_free`, `pack::site_room_of`) keeps the edge clearance from the board
/// outline, as the relocation and the drawing's checker do. On the hole board with a 0.5 mm edge
/// rule a point 1.0 mm in from the left edge has 0.5 mm of room (no copper nearer); the site
/// rooms of the triangles along that edge are bound by it (without the outline: larger).
#[test]
fn the_via_room_keeps_the_board_edge() {
    use topor_engine::topo::board::{self, BuildOpts};
    use topor_engine::topo::cutflow::point_free;
    use topor_engine::topo::pack::Packer;
    let mut m = hole_board(0.25, 0.25);
    m.rules.edge_clearance = 500_000;
    let opts = BuildOpts { existing_vias: true, keepouts: true, copper_shapes: true, ..BuildOpts::default() };
    let b = board::build(&m, &opts).expect("builds");
    assert_eq!(b.proj.outline.len(), 4);
    let o = Options::default();
    let pk = Packer::for_model(&m, &o, &b.proj);
    let q = Vec2 { x: 1.0 * MM, y: -10.0 * MM };
    let f = point_free(&b.proj, &pk, q, 2, 0.2 * MM);
    assert!((f - (0.5 * MM - pk.eps())).abs() < 1.0, "edge room {f}");
    let edge_tris: Vec<usize> = (0..b.proj.tris.len()).filter(|&t| !b.proj.tri_out[t] && b.proj.tris[t].iter().any(|&v| b.proj.pos[v].x < 1.0)).collect();
    assert!(!edge_tris.is_empty());
    let room = |pk: &Packer| edge_tris.iter().map(|&t| pk.site_room(t, 2, 0.2 * MM)).fold(f64::NEG_INFINITY, f64::max);
    let mut b0 = board::build(&m, &opts).expect("builds");
    b0.proj.outline.clear();
    let pk0 = Packer::for_model(&m, &o, &b0.proj);
    assert!(room(&pk) < room(&pk0), "the edge bounds the site room along it ({} vs {})", room(&pk), room(&pk0));
}

/// The sagitta (nm) of [`hole_board`]'s THT pad T (round ring at (15, 10) mm): how far its
/// polygon lies inside the copper; the plan's via room counts it (CB-2, `pack::static_free`).
fn t_sag(pr: &topor_engine::topo::state::Projection) -> f64 {
    let sag = pr.obstacles.iter().filter(|o| (o.center - Vec2 { x: 15.0 * MM, y: -10.0 * MM }).len() < 1e3).map(|o| o.sag).fold(0.0, f64::max);
    assert!(sag > 1e3, "a round pad's polygon has a sagitta: {sag}");
    sag
}

/// via-site-truth r11 (KiCad custom rules, `A.intersectsArea` / courtyard rules, the checker's
/// `regime`): a clearance region round the THT pad T (net 1, ring 1.2 mm at (15, 10) mm) replaces
/// the nets' 0.2 mm on its layers, and a through via meets T on every layer, so the largest binds.
/// A net-2 via centre 1.0 mm from T's centre (0.4 mm from its ring) has 0.2 mm of room without a
/// region (the hole-to-hole term, 0.4 mm, does not bind), 0.4 - 0.5 = -0.1 mm with a 0.5 mm region
/// on B.Cu only, 0.4 - 0.1 = 0.3 mm with a 0.1 mm region on every layer (the rule wins also when
/// smaller), and still 0.2 mm with a 0.1 mm region on B.Cu only (F.Cu keeps 0.2). The plan's site
/// room reads the same measure.
#[test]
fn a_layer_bound_clearance_region_sets_the_via_room() {
    use topor_engine::model::{ClearanceRegion, Pt};
    use topor_engine::topo::board::{self, BuildOpts};
    use topor_engine::topo::cutflow::point_free;
    use topor_engine::topo::pack::Packer;
    // the parsed model is in the math frame (y up)
    let p = |x: f64, y: f64| Pt { x: (x * MM) as i64, y: (y * MM) as i64 };
    let opts = BuildOpts { existing_vias: true, keepouts: true, copper_shapes: true, ..BuildOpts::default() };
    let q = Vec2 { x: 16.0 * MM, y: -10.0 * MM };
    let free = |region: Option<(f64, Vec<u32>)>| {
        let mut m = hole_board(0.25, 0.25);
        if let Some((c, layers)) = region {
            m.rules.clearance_regions.push(ClearanceRegion { name: "r".into(), ref_: "T".into(), poly: vec![p(14.0, -9.0), p(16.0, -9.0), p(16.0, -11.0), p(14.0, -11.0)], clearance: (c * MM) as i64, enclosed: false, layers });
        }
        let b = board::build(&m, &opts).expect("builds");
        let pk = Packer::for_model(&m, &Options::default(), &b.proj);
        let t = (0..b.proj.tris.len()).find(|&t| topor_engine::topo::state::point_in_poly(Vec2 { x: 15.0 * MM, y: -10.8 * MM }, &b.proj.tris[t].map(|v| b.proj.pos[v]))).expect("a triangle by T");
        // CB-2: the room is to the ring, not to its 16-gon (T's sagitta)
        (point_free(&b.proj, &pk, q, 2, 0.2 * MM) + pk.eps() + t_sag(&b.proj), pk.site_room(t, 2, 0.2 * MM))
    };
    let (none, wide, narrow, narrow_b) = (free(None), free(Some((0.5, vec![2]))), free(Some((0.1, vec![]))), free(Some((0.1, vec![2]))));
    assert!((none.0 - 0.2 * MM).abs() < 1.0 && (wide.0 + 0.1 * MM).abs() < 1.0 && (narrow.0 - 0.3 * MM).abs() < 1.0, "{none:?} {wide:?} {narrow:?}");
    assert_eq!(narrow_b, none, "F.Cu keeps the nets' clearance");
    assert!(wide.1 < none.1 && none.1 < narrow.1, "site rooms {none:?} {wide:?} {narrow:?}");
}
