//! D5 tests (net trees that follow the routing): the multi-source search joins two components
//! of a net, a pad already on a trace is a through-pad junction, and a branch point on a trace
//! makes the trunk turn there.

use topor_engine::model::{BoardModel, Options};
use topor_engine::topo::board::{self, BuildOpts};
use topor_engine::topo::init::{Conn, InitWeights, TreeEnd};
use topor_engine::topo::state::{State, VertId, Wire, NO_OBS};
use topor_engine::topo::tree::{self, EndsCtx};
use std::collections::BTreeMap;
mod common;
use common::MM;

/// Two-layer board 60 x 40 mm with through-hole pads (net, x, y) mm of 1.5 mm, KiCad frame.
fn board(pads: &[(i32, f64, f64)]) -> BoardModel {
    let p = |v: f64| (v * MM) as i64;
    let c = [(0.0, 0.0), (60.0, 0.0), (60.0, 40.0), (0.0, 40.0)];
    let segs: Vec<String> = (0..4)
        .map(|i| {
            let (a, b) = (c[i], c[(i + 1) % 4]);
            format!(r#"{{"kind":"seg","a":[{},{}],"b":[{},{}]}}"#, p(a.0), p(a.1), p(b.0), p(b.1))
        })
        .collect();
    let pads: Vec<String> = pads
        .iter()
        .enumerate()
        .map(|(i, &(net, x, y))| {
            let sh = format!(r#"{{"kind":"circle","d":{}}}"#, p(1.5));
            format!(
                r#"{{"uuid":"p{i}","ref":"U{i}","number":"1","net":{net},"attr":"pth",
                    "center":[{cx},{cy}],"rotation_deg":0.0,"layers":[0, 2],
                    "shapes":{{"0":{sh},"2":{sh}}},"drill":{{"w":{dr},"h":{dr}}}}}"#,
                cx = p(x),
                cy = p(y),
                dr = p(0.8)
            )
        })
        .collect();
    let s = format!(
        r#"{{"units":"nm","board":"t",
            "layers":[{{"id":0,"name":"F.Cu","kind":"signal"}},{{"id":2,"name":"B.Cu","kind":"signal"}}],
            "nets":[{{"code":1,"name":"A"}}],
            "pads":[{}],"outline":[{}],"rules":{{"per_net":{{}}}}}}"#,
        pads.join(","),
        segs.join(",")
    );
    BoardModel::from_json(&s).unwrap()
}

/// Route `c` the way the core does with `net_tree = "free"`: from the component of its first pad
/// to the component of its second, any pad or branch point; returns the new wire.
fn tree_route(st: &mut State, c: &Conn, pads: &BTreeMap<i32, Vec<(VertId, usize)>>, rad: &[f64], reward: f64) -> usize {
    tree_route_in(st, c, pads, rad, reward, true)
}

/// The search ends of `c` as the core's placing picks them ([`tree::search_ends`] over the net's
/// pads; `pour_terms` and the dangling ends `dang` as given, no lead choices).
fn ends(st: &State, c: &Conn, pads: &BTreeMap<i32, Vec<(VertId, usize)>>, rad: &[f64], junctions: bool, pour_terms: &[VertId], dang: &[VertId]) -> Option<(Vec<TreeEnd>, Vec<TreeEnd>)> {
    let smd = vec![false; st.proj.obstacles.len()];
    let cx = EndsCtx { pads, rad, junctions, reward: 0.0, smd_cost: 0.0, smd: &smd, pad_nm: 1.0 * MM };
    tree::search_ends(st, &cx, c, &pour_terms.iter().copied().collect(), pads[&c.net].iter().map(|p| p.0), &dang.iter().copied().collect(), &BTreeMap::new())
}

/// [`tree_route`] with branch points on traces allowed or not; the ends as the core picks them
/// ([`tree::search_ends`] over the net's pads).
fn tree_route_in(st: &mut State, c: &Conn, pads: &BTreeMap<i32, Vec<(VertId, usize)>>, rad: &[f64], reward: f64, junctions: bool) -> usize {
    let smd = vec![false; st.proj.obstacles.len()];
    let cx = EndsCtx { pads, rad, junctions, reward, smd_cost: 0.0, smd: &smd, pad_nm: 1.0 * MM };
    let (src, dst) = tree::search_ends(st, &cx, c, &Default::default(), pads[&c.net].iter().map(|p| p.0), &Default::default(), &BTreeMap::new()).expect("a part of the net apart");
    let ((path, tris), i, j) = st.search_tree(c, &src, &dst, &InitWeights::default(), 1.0, None).expect("a path");
    let (sa, sb): (TreeEnd, TreeEnd) = (src[i], dst[j]);
    for e in [sa, sb] {
        if let Some((w, k)) = e.on {
            st.add_turn(w, k, e.v);
        }
    }
    let wire = Wire { net: c.net, w: c.w, s: c.s, a: sa.v, b: sb.v, pa: sa.obs, pb: sb.obs, turns: Vec::new(), passes: Vec::new(), tris: Vec::new(), alive: true };
    st.insert(wire, &path, tris)
}

fn setup(m: &BoardModel) -> (board::Board, Vec<f64>) {
    setup_with(m, &BuildOpts::for_options(&Options::default()))
}

fn setup_with(m: &BoardModel, o: &BuildOpts) -> (board::Board, Vec<f64>) {
    let b = board::build(m, o).unwrap();
    let rad: Vec<f64> = (0..b.proj.pos.len()).map(|v| b.proj.free_radius(b.proj.pos[v], i32::MIN)).collect();
    (b, rad)
}

fn conn(b: &board::Board, oa: usize, ob: usize) -> Conn {
    Conn { net: 1, pa: oa, pb: ob, a: b.centre[oa].unwrap(), b: b.centre[ob].unwrap(), w: 0.25 * MM, s: 0.2 * MM }
}

/// GPIO04 on wiccon (D5, the user's sketch): the decomposition planned top -> middle and
/// top -> far; the far connection starts from the middle pad (a through-pad junction) instead
/// of a second trace from the top pad, because the middle pad already belongs to the top pad's
/// component and is nearer: the tree follows the routing.
#[test]
fn a_pad_already_on_the_tree_is_a_junction() {
    let m = board(&[(1, 10.0, 20.0), (1, 20.0, 20.0), (1, 40.0, 20.0)]);
    let (b, rad) = setup(&m);
    let mut st = State::new(&b.proj);
    let mut pads: BTreeMap<i32, Vec<(VertId, usize)>> = BTreeMap::new();
    pads.insert(1, (0..3).map(|o| (b.centre[o].unwrap(), o)).collect());
    let w0 = tree_route(&mut st, &conn(&b, 0, 1), &pads, &rad, 1.0);
    assert_eq!((st.wires[w0].pa, st.wires[w0].pb), (0, 1));
    let w1 = tree_route(&mut st, &conn(&b, 0, 2), &pads, &rad, 1.0);
    let ends = [st.wires[w1].pa, st.wires[w1].pb];
    assert!(ends.contains(&1) && ends.contains(&2), "the far pad hangs off the middle pad: {ends:?}");
}

/// A pad off to the side of a long trunk joins it at a branch point (a free vertex of a
/// triangle the trunk runs through): the trunk turns there, the branch ends there, and the
/// branch is shorter than a separate trace to either end pad.
#[test]
fn a_side_pad_joins_the_trunk_at_a_branch_point() {
    let m = board(&[(1, 5.0, 10.0), (1, 55.0, 10.0), (1, 30.0, 32.0)]);
    // D1: needs the Steiner grid ([search] steiner = true), for a free vertex in the open space the trunk runs through (production: the branch does not end on the trunk) (finding in the ch-d-tests report)
    let (b, rad) = setup_with(&m, &BuildOpts::for_options(&Options { steiner: true, ..Options::default() }));
    let mut st = State::new(&b.proj);
    let mut pads: BTreeMap<i32, Vec<(VertId, usize)>> = BTreeMap::new();
    pads.insert(1, (0..3).map(|o| (b.centre[o].unwrap(), o)).collect());
    let trunk = tree_route(&mut st, &conn(&b, 0, 1), &pads, &rad, 1.0);
    let br = tree_route(&mut st, &conn(&b, 2, 0), &pads, &rad, 1.0);
    let wi = &st.wires[br];
    assert!(wi.pa == NO_OBS || wi.pb == NO_OBS, "the branch ends on the trunk");
    let v = if wi.pa == NO_OBS { wi.a } else { wi.b };
    assert_eq!(st.wires[trunk].turns.iter().filter(|t| t.1 == v).count(), 1, "the trunk turns at the branch point");
    let len: f64 = st.polyline(br).windows(2).map(|x| (x[1] - x[0]).len()).sum();
    assert!(len < 25.0 * MM, "branch {:.1} mm, a separate trace to an end pad would be > 33 mm", len / MM);
    // Ripping the trunk takes the branch with it.
    let gone = tree::dependents(&st, &[trunk].into_iter().collect());
    assert!(gone.contains(&br));
    tree::remove_wire(&mut st, br);
    assert!(st.wires[trunk].turns.is_empty(), "the trunk runs straight again");
}

/// pour-pads r3 (qm JS1_1, ADV7511.19 lost their only wire): planned A-B and B-C. B-C is laid, then
/// A-B ends at C (nearer, already B's component); B-C laid again ends at A (B's planned C is A's
/// component now); A-B laid again finds its planned pads joined. It must join C, the part of the
/// net still apart, not lay a second A-B wire.
#[test]
fn a_wire_laid_again_joins_the_part_still_apart() {
    let m = board(&[(1, 10.0, 20.0), (1, 30.0, 20.0), (1, 5.0, 32.0)]);
    let (b, rad) = setup(&m);
    let mut st = State::new(&b.proj);
    let mut pads: BTreeMap<i32, Vec<(VertId, usize)>> = BTreeMap::new();
    pads.insert(1, (0..3).map(|o| (b.centre[o].unwrap(), o)).collect());
    let ends = |st: &State, w: usize| {
        let mut e = [st.wires[w].pa, st.wires[w].pb];
        e.sort_unstable();
        e
    };
    let (ab, bc) = (conn(&b, 0, 1), conn(&b, 1, 2));
    let w_bc = tree_route_in(&mut st, &bc, &pads, &rad, 0.0, false);
    let w_ab = tree_route_in(&mut st, &ab, &pads, &rad, 0.0, false);
    assert_eq!(ends(&st, w_ab), [0, 2], "A-B ends at C (setup)");
    tree::remove_wire(&mut st, w_bc);
    let w_bc = tree_route_in(&mut st, &bc, &pads, &rad, 0.0, false);
    assert_eq!(ends(&st, w_bc), [0, 1], "B-C ends at A (setup)");
    tree::remove_wire(&mut st, w_ab);
    let w_ab = tree_route_in(&mut st, &ab, &pads, &rad, 0.0, false);
    assert!(ends(&st, w_ab).contains(&2), "C is joined again: {:?}", ends(&st, w_ab));
    let comp = tree::components(&st, 1);
    let roots: std::collections::BTreeSet<VertId> = (0..3).map(|o| tree::comp_of(&comp, b.centre[o].unwrap())).collect();
    assert_eq!(roots.len(), 1, "one tree");
}

/// pour-pads r6 (esp +3V3 U2.8 opened with r3): A and B are joined only through T, the terminal
/// of a pour piece both are wired to (two far-terminal wires). A pour join counts only where the
/// fill reaches the pad, and a far-terminal pad is one it does not reach: a wire A-B laid again
/// must not treat A and B as one tree (main lays it pad to pad). Without T as a pour terminal the
/// same wires do join them.
#[test]
fn a_join_through_a_pour_terminal_alone_does_not_count() {
    let m = board(&[(1, 10.0, 20.0), (1, 30.0, 20.0), (1, 20.0, 32.0)]);
    let (b, rad) = setup(&m);
    let mut st = State::new(&b.proj);
    let mut pads: BTreeMap<i32, Vec<(VertId, usize)>> = BTreeMap::new();
    pads.insert(1, (0..3).map(|o| (b.centre[o].unwrap(), o)).collect());
    let (va, vb, vt) = (b.centre[0].unwrap(), b.centre[1].unwrap(), b.centre[2].unwrap());
    tree_route_in(&mut st, &conn(&b, 0, 2), &pads, &rad, 0.0, false);
    tree_route_in(&mut st, &conn(&b, 1, 2), &pads, &rad, 0.0, false);
    let comp = tree::components(&st, 1);
    assert_eq!(tree::comp_of(&comp, va), tree::comp_of(&comp, vb), "setup: A and B joined through T");
    assert!(tree::pour_joined_only(&st, 1, va, vb, &std::collections::BTreeSet::from([vt])), "joined only through the pour terminal");
    assert!(!tree::pour_joined_only(&st, 1, va, vb, &std::collections::BTreeSet::new()), "T is no pour terminal: a real join");
}

/// vfy pour-pads F1 (mutant V5: the carve-out of [`tree::search_ends`] off): A and B are wired to
/// T, the terminal of a pour piece (two far-terminal wires); D is apart. A-B laid again with T a
/// pour terminal goes pad to pad (no tree ends, main's wire, esp +3V3 U2.8); with T a plain pad
/// it joins D, the part of the net still apart (r3).
#[test]
fn a_connection_joined_only_through_a_pour_terminal_goes_pad_to_pad() {
    let m = board(&[(1, 10.0, 20.0), (1, 30.0, 20.0), (1, 20.0, 32.0), (1, 45.0, 8.0)]);
    let (b, rad) = setup(&m);
    let mut st = State::new(&b.proj);
    let mut pads: BTreeMap<i32, Vec<(VertId, usize)>> = BTreeMap::new();
    pads.insert(1, (0..4).map(|o| (b.centre[o].unwrap(), o)).collect());
    let (vt, vd) = (b.centre[2].unwrap(), b.centre[3].unwrap());
    tree_route_in(&mut st, &conn(&b, 0, 2), &pads, &rad, 0.0, false);
    tree_route_in(&mut st, &conn(&b, 1, 2), &pads, &rad, 0.0, false);
    let ab = conn(&b, 0, 1);
    assert!(ends(&st, &ab, &pads, &rad, false, &[vt], &[]).is_none(), "joined only through the pour terminal: pad to pad");
    let (_, dst) = ends(&st, &ab, &pads, &rad, false, &[], &[]).expect("T a plain pad: D is apart");
    assert!(!dst.is_empty() && dst.iter().all(|e| e.v == vd), "the part still apart: {:?}", dst.iter().map(|e| e.v).collect::<Vec<_>>());
}

/// vfy pour-pads F3 (mutant V7: the lead of a dangling destination kept although the destination
/// moved): B is a dangling end (exist-term). While B is apart the search ends on B alone (its lead);
/// with A and B joined (through C) and D apart, A-B laid again joins D, so B's lead is not kept
/// (keeping it would leave no destination and the search would fail).
#[test]
fn a_dangling_destination_already_joined_keeps_no_lead() {
    let m = board(&[(1, 10.0, 20.0), (1, 30.0, 20.0), (1, 20.0, 32.0), (1, 45.0, 8.0)]);
    let (b, rad) = setup(&m);
    let mut st = State::new(&b.proj);
    let mut pads: BTreeMap<i32, Vec<(VertId, usize)>> = BTreeMap::new();
    pads.insert(1, (0..4).map(|o| (b.centre[o].unwrap(), o)).collect());
    let (vb, vd) = (b.centre[1].unwrap(), b.centre[3].unwrap());
    let ab = conn(&b, 0, 1);
    tree_route_in(&mut st, &conn(&b, 1, 3), &pads, &rad, 0.0, false);
    let (_, dst) = ends(&st, &ab, &pads, &rad, true, &[], &[vb]).expect("B apart");
    assert!(dst.iter().map(|e| e.v).eq([vb]), "B apart: its lead alone, not D or the B-D trace: {:?}", dst.iter().map(|e| e.v).collect::<Vec<_>>());
    let mut st = State::new(&b.proj);
    tree_route_in(&mut st, &conn(&b, 0, 2), &pads, &rad, 0.0, false);
    tree_route_in(&mut st, &conn(&b, 2, 1), &pads, &rad, 0.0, false);
    let (_, dst) = ends(&st, &ab, &pads, &rad, false, &[], &[vb]).expect("D apart");
    assert!(!dst.is_empty() && dst.iter().all(|e| e.v == vd), "joined: D's ends, B's lead dropped: {:?}", dst.iter().map(|e| e.v).collect::<Vec<_>>());
}
