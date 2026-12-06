//! loop-local tests (docs/dev/design/loop-local.md).
//!
//! Step A: the per-wire stretch cache of the layerings ([`layers::StretchCache`]) gives the same
//! report bit for bit as no cache, over a sequence of states and labellings in which each of the
//! inputs it keys on changes alone (labels, a wire's path, a neighbour's polyline, the crossed
//! chords of an end site, the parameters).
//!
//! Step B: the local layering ([`layers::assign_local`]) holds every wire outside the free set,
//! separates (or counts as unlayerable) every crossing of a free wire with a held one, equals the
//! whole-board layering when every wire is free, and leaves a two-layer board's vias as they were
//! for a null move; on a routed board the local judge layers the whole board only a few times
//! per cycle.

use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use topor_engine::model::BoardModel;
use topor_engine::topo::board::{self, Board, BuildOpts};
use topor_engine::topo::init::{Conn, InitWeights};
use topor_engine::control::RunControl;
use topor_engine::model::Options;
use topor_engine::route::route_with;
use topor_engine::topo::layers::{self, Held, LayerParams, LayerReport, StretchCache};
use topor_engine::topo::state::{State, WireId};

const MM: f64 = 1e6;

/// A board `w` x `h` mm with `n_layers` copper layers (2, or 4 with In1.Cu and In2.Cu), SMD rect
/// pads `(ref, net, x, y, w, h, layer)` (layer 0 = F.Cu, 2 = B.Cu, 99 = both) and nets
/// 1..=`nets` (as tests/topo_d6b.rs).
fn board_layers(w: f64, h: f64, nets: usize, pads: &[(&str, i32, f64, f64, f64, f64, u32)], n_layers: usize) -> BoardModel {
    let layers = if n_layers == 4 {
        r#"{"id":0,"name":"F.Cu","kind":"signal"},{"id":4,"name":"In1.Cu","kind":"signal"},{"id":6,"name":"In2.Cu","kind":"signal"},{"id":2,"name":"B.Cu","kind":"signal"}"#
    } else {
        r#"{"id":0,"name":"F.Cu","kind":"signal"},{"id":2,"name":"B.Cu","kind":"signal"}"#
    };
    let p = |v: f64| (v * MM) as i64;
    let c = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
    let segs: Vec<String> = (0..4)
        .map(|i| {
            let (a, b) = (c[i], c[(i + 1) % 4]);
            format!(r#"{{"kind":"seg","a":[{},{}],"b":[{},{}]}}"#, p(a.0), p(a.1), p(b.0), p(b.1))
        })
        .collect();
    let pads: Vec<String> = pads
        .iter()
        .map(|&(r, net, x, y, w, h, l)| {
            let ls: Vec<u32> = if l == 99 { vec![0, 2] } else { vec![l] };
            let shape = format!(r#"{{"kind":"rect","w":{},"h":{}}}"#, p(w), p(h));
            let shapes: Vec<String> = ls.iter().map(|l| format!(r#""{l}":{shape}"#)).collect();
            let ls: Vec<String> = ls.iter().map(|l| l.to_string()).collect();
            format!(
                r#"{{"uuid":"{r}","ref":"{r}","number":"1","net":{net},"attr":"smd","center":[{},{}],"rotation_deg":0.0,
                    "layers":[{}],"shapes":{{{}}}}}"#,
                p(x),
                p(y),
                ls.join(","),
                shapes.join(",")
            )
        })
        .collect();
    let nets: Vec<String> = (1..=nets).map(|i| format!(r#"{{"code":{i},"name":"N{i}"}}"#)).collect();
    let s = format!(
        r#"{{"units":"nm","board":"t",
            "layers":[{layers}],
            "nets":[{}],
            "pads":[{}],"outline":[{}],
            "rules":{{"default":{{"clearance":200000,"width":250000}},"min_connection":127000,"max_error":5000,"per_net":{{}}}}}}"#,
        nets.join(","),
        pads.join(","),
        segs.join(",")
    );
    BoardModel::from_json(&s).unwrap()
}

fn ob(m: &BoardModel, b: &Board, r: &str) -> usize {
    let i = m.pads.iter().position(|p| p.ref_ == r).unwrap();
    b.pad_of.iter().position(|&x| x == i).unwrap()
}

fn conn(m: &BoardModel, b: &Board, net: i32, ra: &str, rb: &str) -> Conn {
    let (pa, pb) = (ob(m, b, ra), ob(m, b, rb));
    Conn { net, pa, pb, a: b.centre[pa].unwrap(), b: b.centre[pb].unwrap(), w: 0.25 * MM, s: 0.2 * MM }
}

/// The parts of a report the stretch pass writes, as exact text (Debug of f64 round-trips).
fn stretch_text(r: &LayerReport) -> String {
    format!("{:?}|{:?}|{:?}|{:?}|{}", r.stretches, r.events, r.via_pts, r.slots, r.vias)
}

/// Random labels on the events of `base` (seeded): every event gets layer 0 or 1.
fn shuffled(base: &LayerReport, rng: &mut ChaCha8Rng, flip: f64) -> Vec<Vec<(usize, f64, i32)>> {
    base.events.iter().map(|ev| ev.iter().map(|&(k, s, l)| (k, s, if rng.gen_bool(flip) { 1 - l } else { l })).collect()).collect()
}

/// A crossing fan: three west-east nets and three north-south nets on a 2-layer board, plus a
/// later net D that shares the edges of the A wires (their polylines shift when it is laid).
fn fan() -> (BoardModel, Board) {
    fan_layers(2)
}

/// [`fan`] on `n_layers` copper layers.
fn fan_layers(n_layers: usize) -> (BoardModel, Board) {
    let m = board_layers(30.0, 20.0, 8, &fan_pads(), n_layers);
    let b = board::build(&m, &BuildOpts { existing_vias: true, keepouts: true, copper_shapes: true, ..BuildOpts::default() }).unwrap();
    (m, b)
}

/// The fan's pads.
fn fan_pads() -> Vec<(&'static str, i32, f64, f64, f64, f64, u32)> {
    let mut pads = vec![
        ("A1", 1, 2.0, 6.0, 1.0, 1.0, 0),
        ("A2", 1, 28.0, 6.0, 1.0, 1.0, 0),
        ("C1", 3, 2.0, 14.0, 1.0, 1.0, 2),
        ("C2", 3, 28.0, 14.0, 1.0, 1.0, 0),
        ("E1", 5, 2.0, 10.0, 1.0, 1.0, 0),
        ("E2", 5, 28.0, 11.0, 1.0, 1.0, 2),
        ("B1", 2, 9.0, 1.5, 1.0, 1.0, 2),
        ("B2", 2, 10.0, 18.5, 1.0, 1.0, 2),
        ("F1", 6, 16.0, 1.5, 1.0, 1.0, 0),
        ("F2", 6, 15.0, 18.5, 1.0, 1.0, 2),
        ("G1", 7, 22.0, 1.5, 1.0, 1.0, 0),
        ("G2", 7, 23.0, 18.5, 1.0, 1.0, 0),
        ("D1", 4, 2.0, 7.5, 1.0, 1.0, 0),
        ("D2", 4, 28.0, 7.5, 1.0, 1.0, 0),
    ];
    // A foreign pad on each layer in the middle (no via site there).
    pads.push(("K0", 8, 12.5, 10.0, 2.0, 2.0, 0));
    pads.push(("K1", 8, 19.5, 8.0, 2.0, 2.0, 2));
    pads
}

/// Step A (Rule 9b): over a sequence of states (wires laid one by one, a wire taken out and laid
/// again, a wire laid along the A wires' edges, a snapshot restored and a wire laid under the same
/// id along another path) and, per state, random labellings (also the previous state's own
/// labels, so a polyline changes under unchanged events), both `between_crossings` settings and
/// two via sizes far apart, the cached stretch pass equals the uncached one bit for bit, and the
/// cache is both hit (untouched wires) and missed (changed ones).
#[test]
fn stretch_cache_equals_no_cache_over_mutations() {
    let (m, b) = fan();
    let wt = InitWeights::default();
    let mut st = State::new(&b.proj);
    let cache = StretchCache::default();
    let mut rng = ChaCha8Rng::seed_from_u64(7);
    let smd = |o: usize| b.smd_layer(o);
    let mut checked = 0usize;
    let mut prev: Vec<Vec<(usize, f64, i32)>> = Vec::new();
    let mut check = |st: &State, rng: &mut ChaCha8Rng, prev: &mut Vec<Vec<(usize, f64, i32)>>| {
        for between in [true, false, true, false, true] {
            let p = LayerParams { via_between: between, ..LayerParams::default() };
            let base = layers::assign(st, &smd, &p);
            let cached = layers::assign_cached(st, &smd, &p, None, Some(&cache));
            assert_eq!(stretch_text(&base), stretch_text(&cached), "assign: between {between}");
            // The previous state's labels where they still fit the wire (same pass count).
            let old: Vec<Vec<(usize, f64, i32)>> = (0..st.wires.len())
                .map(|w| match prev.get(w) {
                    Some(e) if st.wires[w].alive && e.iter().all(|x| x.0 <= st.wires[w].passes.len()) => e.clone(),
                    _ => base.events[w].clone(),
                })
                .collect();
            let mut lists = vec![old];
            for flip in [0.0, 0.2, 0.5, 0.5] {
                lists.push(shuffled(&base, rng, flip));
            }
            for evl in &lists {
                let (mut a, mut c) = (base.clone(), base.clone());
                layers::relabel(st, evl, &p, &mut a);
                layers::relabel_cached(st, evl, &p, &mut c, Some(&cache));
                assert_eq!(stretch_text(&a), stretch_text(&c), "relabel: between {between}");
                // The counts agree with the lists (every via has its point and slot).
                assert_eq!((a.vias, a.via_pts.len()), (a.slots.len(), a.slots.len()));
                checked += 1;
            }
            *prev = base.events.clone();
        }
    };
    let order = [(1, "A1", "A2"), (2, "B1", "B2"), (3, "C1", "C2"), (6, "F1", "F2"), (5, "E1", "E2"), (7, "G1", "G2")];
    for &(net, ra, rb) in &order {
        st.route_conn(&conn(&m, &b, net, ra, rb), &wt, 1.0).expect("routed");
        check(&st, &mut rng, &mut prev);
    }
    // Take B out and lay it again after G (its triangles and the others' polylines change).
    let wb = (0..st.wires.len()).find(|&w| st.wires[w].alive && st.wires[w].net == 2).unwrap();
    topor_engine::topo::tree::remove_wire(&mut st, wb);
    check(&st, &mut rng, &mut prev);
    st.route_conn(&conn(&m, &b, 2, "B1", "B2"), &wt, 3.0).expect("B again");
    check(&st, &mut rng, &mut prev);
    // D along the A wire: A's passes move on the shared edges, A itself is not touched.
    let t0 = st.topology();
    st.route_conn(&conn(&m, &b, 4, "D1", "D2"), &wt, 1.0).expect("D routed");
    check(&st, &mut rng, &mut prev);
    // Back to before D, and D laid again under the same wire id along a costlier path.
    st.restore(t0);
    check(&st, &mut rng, &mut prev);
    st.route_conn(&conn(&m, &b, 4, "D1", "D2"), &wt, 6.0).expect("D again");
    check(&st, &mut rng, &mut prev);
    let (hits, misses) = cache.stats();
    assert!(checked >= 200, "{checked} labellings checked");
    assert!(hits > 0 && misses > 0, "hits {hits} misses {misses}");
}

/// Step A (Rule 9b): each input the cache keys on, changed alone on one wire of a state the cache
/// has seen (one label, the parameters, the polyline under unchanged events), changes the uncached result for at least one wire, and the cached pass then still
/// equals the uncached one (so the key holds that input).
#[test]
fn stretch_cache_sees_each_input_alone() {
    let (m, b) = fan();
    let wt = InitWeights::default();
    let mut st = State::new(&b.proj);
    for (net, ra, rb) in [(1, "A1", "A2"), (2, "B1", "B2"), (3, "C1", "C2"), (6, "F1", "F2"), (5, "E1", "E2"), (7, "G1", "G2")] {
        st.route_conn(&conn(&m, &b, net, ra, rb), &wt, 1.0).expect("routed");
    }
    let smd = |o: usize| b.smd_layer(o);
    let p = LayerParams { via_between: true, ..LayerParams::default() };
    let base = layers::assign(&st, &smd, &p);
    let mut rng = ChaCha8Rng::seed_from_u64(11);
    let evl = shuffled(&base, &mut rng, 0.5);
    let live: Vec<usize> = (0..st.wires.len()).filter(|&w| st.wires[w].alive).collect();
    // One check: warm the cache on (st, evl, p), then the changed input (st2, evl2, p2) must give
    // the uncached result; whether that result differs from the unchanged one.
    // `p0`: the parameters of the warm-up (the changed input's own, except for the params check).
    let differs_full = |evl0: &[Vec<(usize, f64, i32)>], st2: &State, evl2: &[Vec<(usize, f64, i32)>], p0: &LayerParams, p2: &LayerParams| -> bool {
        let cache = StretchCache::default();
        let (mut w0, mut a, mut c) = (base.clone(), base.clone(), base.clone());
        layers::relabel_cached(&st, evl0, p0, &mut w0, Some(&cache));
        layers::relabel(st2, evl2, p2, &mut a);
        layers::relabel_cached(st2, evl2, p2, &mut c, Some(&cache));
        assert_eq!(stretch_text(&a), stretch_text(&c), "cached != uncached after a change");
        stretch_text(&a) != stretch_text(&w0)
    };
    let differs_at = |st2: &State, evl2: &[Vec<(usize, f64, i32)>], p0: &LayerParams, p2: &LayerParams| differs_full(&evl, st2, evl2, p0, p2);
    let differs = |st2: &State, evl2: &[Vec<(usize, f64, i32)>], p2: &LayerParams| differs_at(st2, evl2, &p, p2);
    let mut found: Vec<&str> = Vec::new();
    // CB-2: the net, the triangles and the turns fed only the deleted copper-only site count: no
    // longer keyed.
    // One label.
    if live.iter().any(|&w| (0..evl[w].len()).any(|i| {
        let mut e2 = evl.clone();
        e2[w][i].2 = 1 - e2[w][i].2;
        differs(&st, &e2, &p)
    })) {
        found.push("ev");
    }
    // The cache's parameters ([vias] between_crossings).
    if differs(&st, &evl, &LayerParams { via_between: false, ..p }) {
        found.push("params");
    }
    // The polyline under unchanged events: D laid along A moves A's passes.
    {
        let mut s2 = st.clone();
        s2.route_conn(&conn(&m, &b, 4, "D1", "D2"), &wt, 1.0).expect("D routed");
        let mut e2 = evl.clone();
        e2.resize(s2.wires.len(), Vec::new());
        if differs(&s2, &e2, &p) {
            found.push("poly");
        }
    }
    assert_eq!(found, ["ev", "params", "poly"], "inputs whose change was seen");
}

/// The fan's wires laid (A, B, C, F, E, G) on `n_layers`.
fn laid(n_layers: usize) -> (BoardModel, &'static Board, State<'static>) {
    laid_on(n_layers, false)
}

/// [`laid`]; `both` = every fan pad on both layers (as THT pads: no event is fixed to a layer).
fn laid_on(n_layers: usize, both: bool) -> (BoardModel, &'static Board, State<'static>) {
    let (m, b) = if both {
        let pads: Vec<_> = fan_pads().into_iter().map(|(r, n, x, y, w, h, _)| (r, n, x, y, w, h, 99)).collect();
        let m = board_layers(30.0, 20.0, 8, &pads, n_layers);
        let b = board::build(&m, &BuildOpts { existing_vias: true, keepouts: true, copper_shapes: true, ..BuildOpts::default() }).unwrap();
        (m, b)
    } else {
        fan_layers(n_layers)
    };
    let b: &'static Board = Box::leak(Box::new(b));
    let wt = InitWeights::default();
    let mut st = State::new(&b.proj);
    for (net, ra, rb) in [(1, "A1", "A2"), (2, "B1", "B2"), (3, "C1", "C2"), (6, "F1", "F2"), (5, "E1", "E2"), (7, "G1", "G2")] {
        st.route_conn(&conn(&m, b, net, ra, rb), &wt, 1.0).expect("routed");
    }
    (m, b, st)
}

/// The free set of a move (the core's rule, depth 1): the new wires, the different-net wires the
/// gone ones crossed in `prev`, and the different-net wires the new ones cross.
fn free_of(st: &State, prev: &LayerReport, gone: &[WireId], new: &[WireId]) -> Vec<bool> {
    let mut free = vec![false; st.wires.len()];
    for &n in new {
        free[n] = true;
        for x in st.crossings(n) {
            if st.wires[x.other].net != st.wires[n].net {
                free[x.other] = true;
            }
        }
    }
    for &o in gone {
        for &(p, _) in prev.partner[o].iter().flatten() {
            if st.wires[p].alive && st.wires[p].net != st.wires[o].net {
                free[p] = true;
            }
        }
    }
    free
}

/// Checks the local layering `loc` of `st` against `prev` (the layering before the move) for the
/// free set `free`: held wires keep events and masks (and partners among held wires), every
/// crossing of a free wire with a held one is on two layers or unlayerable.
fn check_local(st: &State, prev: &LayerReport, loc: &LayerReport, free: &[bool], what: &str) -> usize {
    let held = |w: WireId| st.wires[w].alive && !free.get(w).copied().unwrap_or(true);
    let mut links = 0usize;
    for w in (0..st.wires.len()).filter(|&w| held(w)) {
        assert_eq!(loc.events[w], prev.events[w], "{what}: held wire {w} keeps its events");
        assert_eq!(loc.mask[w], prev.mask[w], "{what}: held wire {w} keeps its masks");
        for (i, p) in prev.partner[w].iter().enumerate() {
            if let Some((o, _)) = p.filter(|&(o, _)| held(o)) {
                assert_eq!(loc.partner[w][i], *p, "{what}: held wire {w} event {i} keeps its held partner {o}");
            }
        }
    }
    let unl = |a: WireId, c: WireId| loc.unlayerable_w.contains(&(a.min(c), a.max(c)));
    for w in (0..st.wires.len()).filter(|&w| st.wires[w].alive && !held(w)) {
        let mut to_held: Vec<WireId> = Vec::new();
        for (i, p) in loc.partner[w].iter().enumerate() {
            if let Some((h, j)) = p.filter(|&(h, _)| held(h)) {
                links += 1;
                to_held.push(h);
                let (lw, lh) = (loc.events[w][i].2, loc.events[h][j].2);
                assert!(lw != lh || unl(w, h), "{what}: free {w} event {i} and held {h} event {j} on layer {lw}");
                assert_eq!(loc.partner[h][j], Some((w, i)), "{what}: the held event points back");
            }
        }
        for x in st.crossings(w).into_iter().filter(|x| held(x.other) && st.wires[x.other].net != st.wires[w].net) {
            assert!(to_held.contains(&x.other) || unl(w, x.other), "{what}: free {w} crosses held {} without a linked event", x.other);
        }
    }
    assert_eq!(loc.same_layer, loc.unlayerable.len(), "{what}: every one-layer crossing is counted");
    assert_eq!(loc.unlayerable.len(), loc.unlayerable_w.len(), "{what}: one wire pair per unlayerable crossing");
    links
}

/// Step B: a move (B taken out and laid again along a costlier path) layered locally on 2 and 4
/// layers holds the wires outside F, links every crossing of F with a held wire, and equals the
/// whole-board layering when every wire is free.
#[test]
fn local_layering_holds_the_rest_and_equals_global_when_all_free() {
    for n_layers in [2, 4] {
        let (m, b, mut st) = laid(n_layers);
        let smd = |o: usize| b.smd_layer(o);
        let p = LayerParams { via_between: true, ..LayerParams::default() };
        let prev = layers::assign(&st, &smd, &p);
        let wb = (0..st.wires.len()).find(|&w| st.wires[w].alive && st.wires[w].net == 2).unwrap();
        topor_engine::topo::tree::remove_wire(&mut st, wb);
        let n0 = st.wires.len();
        st.route_conn(&conn(&m, b, 2, "B1", "B2"), &InitWeights::default(), 3.0).expect("B again");
        let new: Vec<WireId> = (n0..st.wires.len()).collect();
        let free = free_of(&st, &prev, &[wb], &new);
        assert!(free.iter().filter(|&&f| f).count() < st.wires.iter().filter(|w| w.alive).count(), "{n_layers} layers: some wires held");
        let loc = layers::assign_local(&st, &smd, &p, None, None, &Held { prev: &prev, free: &free });
        let links = check_local(&st, &prev, &loc, &free, &format!("{n_layers} layers, B moved"));
        assert!(links > 0, "{n_layers} layers: the move has crossings of free and held wires");
        // F = every wire: the whole-board layering.
        let all = vec![true; st.wires.len()];
        let g = layers::assign(&st, &smd, &p);
        let la = layers::assign_local(&st, &smd, &p, None, None, &Held { prev: &prev, free: &all });
        assert_eq!(la.events, g.events, "{n_layers} layers: all free = global (events)");
        assert_eq!((la.vias, la.unlayerable.len(), la.same_layer), (g.vias, g.unlayerable.len(), g.same_layer), "{n_layers} layers: all free = global (counts)");
        assert_eq!(stretch_text(&la), stretch_text(&g), "{n_layers} layers: all free = global (stretches)");
    }
}

/// Step B: a null move (nothing changed, F = one wire and its crossing partners) on two layers
/// keeps the vias and the unlayerable crossings of the whole-board layering (the exact solve on
/// F with the rest held cannot beat the whole-board optimum and has its labels to take), and
/// holds the rest; on four layers it holds the rest.
#[test]
fn local_layering_of_a_null_move_changes_nothing() {
    for n_layers in [2, 4] {
        let (_m, b, st) = laid(n_layers);
        let smd = |o: usize| b.smd_layer(o);
        let p = LayerParams { via_between: true, ..LayerParams::default() };
        let prev = layers::assign(&st, &smd, &p);
        let mut links = 0;
        for w in (0..st.wires.len()).filter(|&w| st.wires[w].alive) {
            let free = free_of(&st, &prev, &[w], &[w]);
            let loc = layers::assign_local(&st, &smd, &p, None, None, &Held { prev: &prev, free: &free });
            links += check_local(&st, &prev, &loc, &free, &format!("{n_layers} layers, null move of {w}"));
            if n_layers == 2 {
                assert_eq!((loc.vias, loc.unlayerable.len()), (prev.vias, prev.unlayerable.len()), "null move of wire {w}");
            }
        }
        // F holds every crossing partner of the moved wire, so links to held wires come only
        // from the partners' own crossings.
        eprintln!("{n_layers} layers: null moves, {links} links to held wires");
    }
}

/// The options of a short TopoR loop on the fan (`extra`: JSON fields).
fn loop_opts(extra: &str) -> Options {
    let mut o: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(r#"{"wall_clock_s": 86400.0, "search_length": "taut", "topo_rounds": 3, "runs": 1, "seed": 3}"#).unwrap();
    let more: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&format!("{{{extra}}}")).unwrap();
    o.extend(more);
    Options::from_json(&serde_json::Value::Object(o).to_string()).unwrap()
}

/// The loop judge's report line: (whole-board layerings per cycle, local layerings per cycle, the
/// line).
fn judge_line(m: &BoardModel, o: &Options) -> (f64, f64, String) {
    let ctl = RunControl::new();
    ctl.limit.init(o.wall_clock_s);
    let r = route_with(m, o, &ctl);
    let l = r.warnings.iter().find(|w| w.starts_with("TopoR loop judge")).unwrap_or_else(|| panic!("judge line: {:?}", r.warnings)).clone();
    let num = |key: &str| -> f64 {
        let i = l.find(key).unwrap_or_else(|| panic!("{key} in {l}"));
        l[..i].trim_end().rsplit(' ').next().unwrap().parse().unwrap()
    };
    (num(" whole-board layerings"), num(" local layerings"), l)
}

/// Step B (acceptance counter): on the fan with its moves (2 and 4 layers, a three-pad net for a
/// junction), the local judge layers the whole board at most 4 times per cycle and every re-lay
/// locally; the global judge layers the whole board per re-lay.
#[test]
fn local_judge_layers_the_board_a_few_times_per_cycle() {
    for n_layers in [2, 4] {
        let mut pads = fan_pads();
        pads.push(("F3", 6, 26.0, 4.0, 1.0, 1.0, 0));
        let m = board_layers(30.0, 20.0, 8, &pads, n_layers);
        let (g, gl, lg) = judge_line(&m, &loop_opts(r#""loop_judge": "global""#));
        let (l, ll, ln) = judge_line(&m, &loop_opts(r#""loop_judge": "local""#));
        assert!(l <= 4.0, "{n_layers} layers, local: {ln}");
        assert!(ll > 0.0, "{n_layers} layers, local re-lays: {ln}");
        assert!(gl == 0.0 && g > l, "{n_layers} layers, global: {lg} vs local {ln}");
        assert!(lg.contains("loop_judge = \"global\"") && ln.contains("loop_judge = \"local\""));
        eprintln!("{n_layers} layers:\n  {lg}\n  {ln}");
    }
}

/// Step B: the free wires cross held wires that all sit on F.Cu (the free wires' own pad layer
/// on most ends, so their cheapest layer): every such crossing still ends on two layers or is
/// counted unlayerable (the held layer is taken out of the free event's mask, 2 and 4 layers).
#[test]
fn local_layering_keeps_off_the_held_layer() {
    for n_layers in [2, 4] {
        let (m, b, mut st) = laid(n_layers);
        let smd = |o: usize| b.smd_layer(o);
        let p = LayerParams { via_between: true, ..LayerParams::default() };
        let mut prev = layers::assign(&st, &smd, &p);
        for ev in &mut prev.events {
            for e in ev.iter_mut() {
                e.2 = 0;
            }
        }
        let wb = (0..st.wires.len()).find(|&w| st.wires[w].alive && st.wires[w].net == 2).unwrap();
        topor_engine::topo::tree::remove_wire(&mut st, wb);
        let n0 = st.wires.len();
        st.route_conn(&conn(&m, b, 2, "B1", "B2"), &InitWeights::default(), 3.0).expect("B again");
        let new: Vec<WireId> = (n0..st.wires.len()).collect();
        let free = free_of(&st, &prev, &[wb], &new);
        let loc = layers::assign_local(&st, &smd, &p, None, None, &Held { prev: &prev, free: &free });
        let links = check_local(&st, &prev, &loc, &free, &format!("{n_layers} layers, held on F.Cu"));
        assert!(links > 0, "{n_layers} layers: crossings of free and held wires");
        if n_layers == 4 {
            // Three other layers are open to every free event: none of its crossings with a held
            // wire is left on one layer (counted unlayerable).
            let fh: Vec<&(WireId, WireId)> = loc.unlayerable_w.iter().filter(|&&(a, c)| free.get(a).copied().unwrap_or(true) != free.get(c).copied().unwrap_or(true)).collect();
            assert!(fh.is_empty(), "4 layers: free x held crossings on one layer {fh:?}");
        }
    }
}

/// Step B: a crossing two held wires left on one layer stays counted (the local layering keeps
/// the held pairs of `prev.unlayerable` and adds its own).
#[test]
fn local_layering_keeps_the_held_unlayerable_crossings() {
    for n_layers in [2, 4] {
        let (_m, b, st) = laid(n_layers);
        let smd = |o: usize| b.smd_layer(o);
        let p = LayerParams { via_between: true, ..LayerParams::default() };
        let mut prev = layers::assign(&st, &smd, &p);
        let live: Vec<WireId> = (0..st.wires.len()).filter(|&w| st.wires[w].alive).collect();
        let (w, h1, h2) = (live[0], live[live.len() - 2], live[live.len() - 1]);
        let mut free = vec![false; st.wires.len()];
        free[w] = true;
        assert!(!free[h1] && !free[h2]);
        let at = topor_engine::geom::Vec2 { x: 1.0, y: 2.0 };
        prev.unlayerable.push(at);
        prev.unlayerable_w.push((h1.min(h2), h1.max(h2)));
        let loc = layers::assign_local(&st, &smd, &p, None, None, &Held { prev: &prev, free: &free });
        assert!(loc.unlayerable_w.contains(&(h1.min(h2), h1.max(h2))) && loc.unlayerable.contains(&at), "{n_layers} layers: held pair kept: {:?}", loc.unlayerable_w);
    }
}

/// Step B: the local capacity model's wires are the free wires and every wire with a pass on an
/// edge a free wire passes (so the model is complete on those edges), and no other.
#[test]
fn neighbourhood_is_the_free_wires_and_their_edge_mates() {
    let (_m, _b, st) = laid(2);
    for w in (0..st.wires.len()).filter(|&w| st.wires[w].alive) {
        let mut free = vec![false; st.wires.len()];
        free[w] = true;
        let nb = layers::neighbourhood(&st, &free);
        let edges: std::collections::BTreeSet<usize> = st.wires[w].passes.iter().map(|&p| st.passes[p].edge).collect();
        for x in (0..st.wires.len()).filter(|&x| st.wires[x].alive) {
            let mate = x == w || st.wires[x].passes.iter().any(|&p| edges.contains(&st.passes[p].edge));
            assert_eq!(nb[x], mate, "wire {x} for free {w}");
        }
        assert!(nb.iter().filter(|&&f| f).count() > 1 || edges.is_empty() || st.wires[w].passes.len() < 2, "free {w} shares an edge");
    }
}

/// Step B regression (bornhack2026, tip 5e542178: `flips` read the events of a dead wire through a
/// held wire's partner link): a move that lays a branch turns its trunk at the junction, and taking
/// a branch out drops that turn, so a move changes wires besides its own. On the fan with three
/// three-pad nets (2 and 4 layers) the local judge sees such moves, lays those wires out again,
/// and every partner link of every local layering points at a live wire's event that points back
/// (`TOPO_LOCALCHECK` counts the ones that do not).
#[test]
fn local_judge_keeps_every_partner_link_with_trees() {
    // SAFETY: the variable only switches on a debug count; tests reading it all want it on.
    unsafe { std::env::set_var("TOPO_LOCALCHECK", "1") };
    topor_engine::dbg::reread();
    for n_layers in [2, 4] {
        let mut pads = fan_pads();
        pads.push(("F3", 6, 26.0, 4.0, 1.0, 1.0, 0));
        pads.push(("B3", 2, 4.0, 17.0, 1.0, 1.0, 2));
        pads.push(("A3", 1, 15.0, 3.5, 1.0, 1.0, 0));
        let m = board_layers(30.0, 20.0, 8, &pads, n_layers);
        for seed in [1, 2, 3] {
            let (_, _, l) = judge_line(&m, &loop_opts(&format!(r#""loop_judge": "local", "topo_rounds": 4, "seed": {seed}"#)));
            assert!(l.contains("TOPO_LOCALCHECK: 0 partner faults"), "{n_layers} layers seed {seed}: {l}");
            eprintln!("{n_layers} layers seed {seed}: {l}");
        }
    }
}

/// Step B (`[optimize] local_depth`): a deeper ring frees at least as many wires per local
/// layering as depth 1 (the crossings of the crossings; more on one of the boards), and the layerings stay exact (no partner
/// fault, no unpriced held-held crossing, no stale held event), 2 and 4 layers.
/// bundle-turn r2: measured with main's capacity model (`oblique_price` 0, the default; item 4 is
/// opt-in since user 2026-11-28). With the oblique price on this fixture has fewer over-full
/// edges, the depth-1 and depth-2 rings free the same wires (mean 1.3 / 1.3 on 2 and 4 layers; at
/// oblique price 0: 1.5 / 1.6 and 1.3 / 1.3), so the strict "more somewhere" has nothing to show
/// there; the exactness checks are asserted with item 4 on too.
#[test]
fn local_depth_two_frees_more_and_stays_exact() {
    // SAFETY: the variable only switches on a debug count; tests reading it all want it on.
    unsafe { std::env::set_var("TOPO_LOCALCHECK", "1") };
    topor_engine::dbg::reread();
    let mean_free = |l: &str| -> f64 {
        let i = l.find(" wires laid again").unwrap_or_else(|| panic!("mean in {l}"));
        l[..i].trim_end().rsplit(' ').next().unwrap().parse().unwrap()
    };
    let (mut f1, mut f2) = (0.0, 0.0);
    for n_layers in [2, 4] {
        let mut pads = fan_pads();
        pads.push(("F3", 6, 26.0, 4.0, 1.0, 1.0, 0));
        pads.push(("B3", 2, 4.0, 17.0, 1.0, 1.0, 2));
        let m = board_layers(30.0, 20.0, 8, &pads, n_layers);
        for d in [1, 2] {
            let (_, l, line) = judge_line(&m, &loop_opts(&format!(r#""loop_judge": "local", "local_depth": {d}, "oblique_price": 1.0"#)));
            assert!(l > 0.0 && line.contains("TOPO_LOCALCHECK: 0 partner faults, 0 unpriced held-held crossings, 0 stale held events"), "oblique price on, depth {d}: {line}");
        }
        let (_, l1, d1) = judge_line(&m, &loop_opts(r#""loop_judge": "local", "local_depth": 1, "oblique_price": 0.0"#));
        let (_, l2, d2) = judge_line(&m, &loop_opts(r#""loop_judge": "local", "local_depth": 2, "oblique_price": 0.0"#));
        eprintln!("{n_layers} layers:\n  depth 1: {d1}\n  depth 2: {d2}");
        assert!(l1 > 0.0 && l2 > 0.0, "{n_layers} layers: local re-lays {d1} / {d2}");
        assert!(mean_free(&d2) >= mean_free(&d1), "{n_layers} layers: depth 2 frees fewer: {d1} / {d2}");
        (f1, f2) = (f1 + mean_free(&d1), f2 + mean_free(&d2));
        for d in [&d1, &d2] {
            assert!(d.contains("TOPO_LOCALCHECK: 0 partner faults, 0 unpriced held-held crossings, 0 stale held events"), "{n_layers} layers: {d}");
        }
    }
    assert!(f2 > f1, "depth 2 frees more wires somewhere: {f1} vs {f2}");
}

/// via-room-split (via-site-truth r10, user 2026-11-30, KiCad `hole_to_hole`): the relocated site
/// of W's layer change (net 1, layer 0 then 1, between the crossers X (net 2) and Y (net 3), free
/// room round its track) with the board drills `holes` (`Projection::holes`), and whether it
/// stayed tight; the relocation as core.rs hands it the plan (ranges and traversals of the
/// capacity model), at the default site test.
fn drill_relocated_site(holes: Vec<(topor_engine::geom::Vec2, f64)>) -> (BoardModel, topor_engine::geom::Vec2, bool) {
    use topor_engine::topo::pack::Packer;
    use topor_engine::topo::refine::CapModel;
    use topor_engine::topo::viaopt::{relocate_vias, ViaCtx};
    let pads = [("W1", 1, 1.0, 10.0, 1.0, 1.0, 99), ("W2", 1, 29.0, 10.0, 1.0, 1.0, 99), ("X1", 2, 12.0, 1.0, 1.0, 1.4, 99), ("X2", 2, 12.0, 19.0, 1.0, 1.4, 99), ("Y1", 3, 16.0, 1.0, 1.0, 1.4, 99), ("Y2", 3, 16.0, 19.0, 1.0, 1.4, 99)];
    let mut m = board_layers(30.0, 20.0, 3, &pads, 2);
    m.rules.default.via_d = 600_000;
    m.rules.default.via_drill = 300_000;
    let mut b = board::build(&m, &BuildOpts { existing_vias: true, keepouts: true, copper_shapes: true, ..BuildOpts::default() }).unwrap();
    b.proj.holes = holes;
    let wt = InitWeights::default();
    let mut st = State::new(&b.proj);
    for (net, ra, rb) in [(2, "X1", "X2"), (3, "Y1", "Y2"), (1, "W1", "W2")] {
        st.route_conn(&conn(&m, &b, net, ra, rb), &wt, 1.0).expect("routed");
    }
    let smd = |o: usize| b.smd_layer(o);
    let base = layers::assign(&st, &smd, &LayerParams { via_between: true, ..LayerParams::default() });
    let w = (0..st.wires.len()).find(|&w| st.wires[w].alive && st.wires[w].net == 1).expect("W");
    let ev = &base.events[w];
    let mut evl = base.events.clone();
    evl[w] = vec![(ev[0].0, ev[0].1, 0), (ev[1].0, ev[1].1, 1)];
    let packer = Packer::for_model(&m, &Options::default(), &b.proj);
    let dirs = packer.taut_dirs(&st);
    let cm = CapModel::new(&st, &packer, &dirs, &evl, 1, 1.0);
    let mut pl = topor_engine::topo::draw::plan(&evl[w], 2);
    (pl.vias, pl.at) = (cm.via_iv[w].clone(), cm.via_k[w].clone());
    let rule = m.rules.net_rule(1);
    let (rv, c) = (0.5 * rule.via_d as f64, m.rules.clearance_of(1) as f64);
    let (via_r, clear, via_via, alt_r, via_via_k) = (|_: i32| rv, |_: i32| c, |_: i32, _: i32| 2.0 * rv + c, |_: i32| Vec::new(), |_: i32, _: usize, _: i32| 2.0 * rv + c);
    let vh = 0.5 * rule.via_drill as f64 + m.rules.hole_to_hole as f64;
    let cx = ViaCtx { st: &st, margin: 0.0, via_r: &via_r, clear: &clear, via_via: &via_via, pair_room: false, grid: None, site_slack: 0.0, window_taut: false, graded: true, alt_r: &alt_r, via_via_k: &via_via_k, pair_net: &|_| false, via_hole: &|_, _| vh, price: topor_engine::topo::viaopt::SitePrice::of(&topor_engine::topo::factors::Registry::standard(), (m.rules.default.width + m.rules.default.clearance) as f64) };
    let mut plans = std::collections::BTreeMap::from([(w, pl)]);
    let (sites, rep) = relocate_vias(&cx, &mut plans, &evl, None);
    (m, sites[&(w, 0)].1, rep.tight.contains(&(w, 0)))
}

/// via-room-split (KiCad `hole_to_hole`): a board drill moves a relocated via. A net-0 drill
/// (0.15 mm radius) at the site the relocation takes for W's via without it: the relocation reads
/// the drills near the via's window (`Near::holes`, `ViaCtx::via_hole`: drill / 2 +
/// hole_to_hole), so the via leaves the drill by the rule (0.15 + 0.15 + 0.25 mm), legal.
/// Without the drill in the window's room (mutant) it stays on it.
#[test]
fn the_relocation_keeps_hole_to_hole_from_a_board_drill() {
    let (_, p0, tight0) = drill_relocated_site(Vec::new());
    assert!(!tight0, "a legal site without the drill");
    let (m, p1, tight) = drill_relocated_site(vec![(p0, 0.15e6)]);
    let need = 0.15e6 + 0.5 * m.rules.default.via_drill as f64 + m.rules.hole_to_hole as f64;
    assert!(!tight && (p1 - p0).len() >= need - 1.0, "the via keeps hole_to_hole from the drill: {:.4} mm (need {:.4}), tight {tight}", (p1 - p0).len() / 1e6, need / 1e6);
}

/// via-reloc-pack: W's relocated via (net 1, layer 0 then 1 over its whole length) where W bends
/// round the pad Z (net 4, both layers) between the crossers X and Y, at the factor prices
/// `price`; with the plan's capacity model as the relocation's packer (`over` = it is read).
/// Returns the site, W's ends and Z's centre (mm).
fn bent_relocated_site(price: topor_engine::topo::viaopt::SitePrice) -> ((f64, f64), (f64, f64), (f64, f64)) {
    use topor_engine::topo::pack::Packer;
    use topor_engine::topo::refine::CapModel;
    use topor_engine::topo::viaopt::{relocate_vias, ViaCtx, ViaPack};
    struct Pk<'m, 'a>(&'m mut CapModel<'a>, &'m [Vec<(usize, f64, i32)>]);
    impl ViaPack for Pk<'_, '_> {
        fn over(&mut self, w: WireId, i: usize, ka: usize, kb: usize) -> Vec<Option<f64>> {
            self.0.via_k_over(w, &self.1[w], i, ka, kb)
        }
        fn take(&mut self, w: WireId, i: usize, k: usize) {
            self.0.set_via_at(w, &self.1[w], i, k);
        }
    }
    let pads = [("W1", 1, 1.0, 10.0, 1.0, 1.0, 99), ("W2", 1, 29.0, 10.0, 1.0, 1.0, 99), ("X1", 2, 9.0, 1.0, 1.0, 1.4, 99), ("X2", 2, 9.0, 19.0, 1.0, 1.4, 99), ("Y1", 3, 21.0, 1.0, 1.0, 1.4, 99), ("Y2", 3, 21.0, 19.0, 1.0, 1.4, 99), ("Z", 4, 15.0, 10.0, 3.0, 3.0, 99)];
    let mut m = board_layers(30.0, 20.0, 4, &pads, 2);
    m.rules.default.via_d = 600_000;
    m.rules.default.via_drill = 300_000;
    let b = board::build(&m, &BuildOpts { existing_vias: true, keepouts: true, copper_shapes: true, ..BuildOpts::default() }).unwrap();
    let wt = InitWeights::default();
    let mut st = State::new(&b.proj);
    for (net, ra, rb) in [(2, "X1", "X2"), (3, "Y1", "Y2"), (1, "W1", "W2")] {
        st.route_conn(&conn(&m, &b, net, ra, rb), &wt, 1.0).expect("routed");
    }
    let smd = |o: usize| b.smd_layer(o);
    let base = layers::assign(&st, &smd, &LayerParams { via_between: true, ..LayerParams::default() });
    let w = (0..st.wires.len()).find(|&w| st.wires[w].alive && st.wires[w].net == 1).expect("W");
    let mut evl = base.events.clone();
    let n = st.wires[w].passes.len();
    evl[w] = vec![(0, 0.0, 0), (n, 1.0, 1)];
    let packer = Packer::for_model(&m, &Options::default(), &b.proj);
    let dirs = packer.taut_dirs(&st);
    let mut cm = CapModel::new(&st, &packer, &dirs, &evl, 1, 1.0);
    let mut pl = topor_engine::topo::draw::plan(&evl[w], 2);
    (pl.vias, pl.at) = (cm.via_iv[w].clone(), cm.via_k[w].clone());
    let k_plan = cm.via_k[w][0];
    let rule = m.rules.net_rule(1);
    let (rv, c) = (0.5 * rule.via_d as f64, m.rules.clearance_of(1) as f64);
    let (via_r, clear, via_via, alt_r, via_via_k) = (|_: i32| rv, |_: i32| c, |_: i32, _: i32| 2.0 * rv + c, |_: i32| Vec::new(), |_: i32, _: usize, _: i32| 2.0 * rv + c);
    let cx = ViaCtx { st: &st, margin: 0.0, via_r: &via_r, clear: &clear, via_via: &via_via, pair_room: false, grid: None, site_slack: 0.0, window_taut: false, graded: true, alt_r: &alt_r, via_via_k: &via_via_k, pair_net: &|_| false, via_hole: &|_, _| f64::NEG_INFINITY, price };
    let mut plans = std::collections::BTreeMap::from([(w, pl)]);
    let mut pk = Pk(&mut cm, &evl);
    let (sites, _) = relocate_vias(&cx, &mut plans, &evl, Some(&mut pk));
    let p = sites[&(w, 0)].1;
    // vfy M6: the model follows the moved via (Gauss-Seidel take)
    assert_ne!(sites[&(w, 0)].0, k_plan, "the fixture moves the via to another traversal");
    assert_eq!(cm.via_k[w][0], sites[&(w, 0)].0, "the model holds the via where the relocation put it");
    ((p.x / MM, -p.y / MM), (1.0, 10.0), (15.0, 10.0))
}

/// via-reloc-pack: the length and the room in the relocation's price. W bends round Z; its via may
/// stand anywhere on it. Priced by length alone the via goes where the wire through it is
/// shortest (the straight legs W1 -> via -> W2): into its own pad W1; the room (`via_squeeze`,
/// own pads included) keeps it off the pad; without the length it stays where the room is largest.
#[test]
fn the_relocation_prices_length_and_room() {
    use topor_engine::topo::factors::Registry;
    use topor_engine::topo::viaopt::SitePrice;
    let std = SitePrice::of(&Registry::standard(), 450_000.0);
    let legs = |p: (f64, f64)| ((p.0 - 1.0).hypot(p.1 - 10.0)) + ((29.0 - p.0).hypot(10.0 - p.1));
    let (p_def, ..) = bent_relocated_site(std);
    let (p_nolen, ..) = bent_relocated_site(SitePrice { length_mm: 0.0, ..std });
    let (p_noroom, ..) = bent_relocated_site(SitePrice { squeeze_mm: 0.0, ..std });
    eprintln!("default {p_def:?} {:.4} | no length {p_nolen:?} {:.4} | no room {p_noroom:?} {:.4}", legs(p_def), legs(p_nolen), legs(p_noroom));
    // measured: default (2.600, 9.840) 28.0085 mm, no length (24.600, 9.450) 28.0407, no room (1.000, 10.000) 28.0000
    assert!(legs(p_def) < legs(p_nolen) - 0.02, "length pulls the via towards the chord: {p_def:?} vs {p_nolen:?}");
    assert!((p_noroom.0 - 1.0).hypot(p_noroom.1 - 10.0) < 0.05, "length alone pulls it into its own pad W1: {p_noroom:?}");
    assert!(p_def.0 > 1.5 + 0.3 + 0.2, "the room keeps it off W1 (pad edge 1.5 mm, via radius 0.3, clearance 0.2): {p_def:?}");
}

/// via-reloc-pack (root-causes action 7): the relocation's overflow price of a traversal
/// (`CapModel::via_k_over`) is exactly the change of the model's overflow price with the via
/// there (the squeeze and the no-site count left out), and asking leaves the model bit for bit
/// as it was (I3). W's via of the drill fixture, between the crossers X and Y, with the crossers'
/// pads narrowed so the via's disc over-fills the gap next to them (some traversals priced > 0).
#[test]
fn the_relocation_overflow_price_is_the_models_and_leaves_it_unchanged() {
    use topor_engine::topo::pack::Packer;
    use topor_engine::topo::refine::CapModel;
    let pads = [("W1", 1, 1.0, 10.0, 1.0, 1.0, 99), ("W2", 1, 29.0, 10.0, 1.0, 1.0, 99), ("X1", 2, 12.0, 1.0, 1.0, 1.4, 99), ("X2", 2, 12.0, 19.0, 1.0, 1.4, 99), ("Y1", 3, 16.0, 1.0, 1.0, 1.4, 99), ("Y2", 3, 16.0, 19.0, 1.0, 1.4, 99), ("Z1", 4, 14.0, 9.1, 1.0, 1.0, 99), ("Z2", 4, 14.0, 10.9, 1.0, 1.0, 99)];
    let mut m = board_layers(30.0, 20.0, 4, &pads, 2);
    m.rules.default.via_d = 600_000;
    m.rules.default.via_drill = 300_000;
    let b = board::build(&m, &BuildOpts { existing_vias: true, keepouts: true, copper_shapes: true, ..BuildOpts::default() }).unwrap();
    let wt = InitWeights::default();
    let mut st = State::new(&b.proj);
    for (net, ra, rb) in [(2, "X1", "X2"), (3, "Y1", "Y2"), (1, "W1", "W2")] {
        st.route_conn(&conn(&m, &b, net, ra, rb), &wt, 1.0).expect("routed");
    }
    let smd = |o: usize| b.smd_layer(o);
    let base = layers::assign(&st, &smd, &LayerParams { via_between: true, ..LayerParams::default() });
    let w = (0..st.wires.len()).find(|&w| st.wires[w].alive && st.wires[w].net == 1).expect("W");
    let mut evl = base.events.clone();
    let ev = &base.events[w];
    evl[w] = vec![(ev[0].0, ev[0].1, 0), (ev[ev.len() - 1].0, ev[ev.len() - 1].1, 1)];
    let packer = Packer::for_model(&m, &Options::default(), &b.proj);
    let dirs = packer.taut_dirs(&st);
    let mut cm = CapModel::new(&st, &packer, &dirs, &evl, 1, 1.0);
    let over = |cm: &CapModel| cm.total() - cm.squeeze() - cm.nosite() as f64;
    let (t0, of0, k0) = (cm.total(), cm.overfull_list(), cm.via_k[w].clone());
    let (ka, kb) = cm.via_iv[w][0];
    let tab = cm.via_k_over(w, &evl[w], 0, ka, kb);
    assert_eq!((cm.total().to_bits(), cm.overfull_list(), cm.via_k[w].clone()), (t0.to_bits(), of0, k0.clone()), "the model is left as it was");
    assert!(tab.iter().flatten().count() > 1 && tab.iter().flatten().any(|&x| x > 0.0), "a priced interval: {tab:?}");
    let o0 = over(&cm);
    for (j, x) in tab.iter().enumerate() {
        let Some(x) = *x else { continue };
        cm.set_via_at(w, &evl[w], 0, ka + j);
        assert!((over(&cm) - o0 - x).abs() < 1e-6, "traversal {}: table {x}, model {}", ka + j, over(&cm) - o0);
        cm.set_via_ks(w, &evl[w], &k0);
    }
    assert_eq!(cm.total().to_bits(), t0.to_bits());
}

/// M4 (verifier vfy-via-reloc-pack F2): as above with the packer's via squeeze on: the table leaves the squeeze change out.
#[test]
fn the_relocation_overflow_price_leaves_the_via_squeeze_out() {
    use topor_engine::topo::pack::Packer;
    use topor_engine::topo::refine::CapModel;
    let pads = [("W1", 1, 1.0, 10.0, 1.0, 1.0, 99), ("W2", 1, 29.0, 10.0, 1.0, 1.0, 99), ("X1", 2, 12.0, 1.0, 1.0, 1.4, 99), ("X2", 2, 12.0, 19.0, 1.0, 1.4, 99), ("Y1", 3, 16.0, 1.0, 1.0, 1.4, 99), ("Y2", 3, 16.0, 19.0, 1.0, 1.4, 99), ("Z1", 4, 14.0, 9.1, 1.0, 1.0, 99), ("Z2", 4, 14.0, 10.9, 1.0, 1.0, 99)];
    let mut m = board_layers(30.0, 20.0, 4, &pads, 2);
    m.rules.default.via_d = 600_000;
    m.rules.default.via_drill = 300_000;
    let b = board::build(&m, &BuildOpts { existing_vias: true, keepouts: true, copper_shapes: true, ..BuildOpts::default() }).unwrap();
    let wt = InitWeights::default();
    let mut st = State::new(&b.proj);
    for (net, ra, rb) in [(2, "X1", "X2"), (3, "Y1", "Y2"), (1, "W1", "W2")] {
        st.route_conn(&conn(&m, &b, net, ra, rb), &wt, 1.0).expect("routed");
    }
    let smd = |o: usize| b.smd_layer(o);
    let base = layers::assign(&st, &smd, &LayerParams { via_between: true, ..LayerParams::default() });
    let w = (0..st.wires.len()).find(|&w| st.wires[w].alive && st.wires[w].net == 1).expect("W");
    let mut evl = base.events.clone();
    let ev = &base.events[w];
    evl[w] = vec![(ev[0].0, ev[0].1, 0), (ev[ev.len() - 1].0, ev[ev.len() - 1].1, 1)];
    let mut packer = Packer::for_model(&m, &Options::default(), &b.proj);
    packer.via_squeeze = 5.0;
    let dirs = packer.taut_dirs(&st);
    let mut cm = CapModel::new(&st, &packer, &dirs, &evl, 1, 1.0);
    let over = |cm: &CapModel| cm.total() - cm.squeeze() - cm.nosite() as f64;
    let (t0, of0, k0) = (cm.total(), cm.overfull_list(), cm.via_k[w].clone());
    let (ka, kb) = cm.via_iv[w][0];
    let tab = cm.via_k_over(w, &evl[w], 0, ka, kb);
    assert_eq!((cm.total().to_bits(), cm.overfull_list(), cm.via_k[w].clone()), (t0.to_bits(), of0, k0.clone()), "the model is left as it was");
    assert!(tab.iter().flatten().count() > 1 && tab.iter().flatten().any(|&x| x > 0.0), "a priced interval: {tab:?}");
    let o0 = over(&cm);
    let q0 = cm.squeeze();
    let mut sq_moved = false;
    for (j, x) in tab.iter().enumerate() {
        let Some(x) = *x else { continue };
        cm.set_via_at(w, &evl[w], 0, ka + j);
        sq_moved |= (cm.squeeze() - q0).abs() > 1e-6;
        assert!((over(&cm) - o0 - x).abs() < 1e-6, "traversal {}: table {x}, model {}", ka + j, over(&cm) - o0);
        cm.set_via_ks(w, &evl[w], &k0);
    }
    assert_eq!(cm.total().to_bits(), t0.to_bits());
    assert!(sq_moved, "some traversal changes the via squeeze (the split is exercised)");
}

/// CH-9 fix 2 (verifier V1): the loop's first measure reuses the layer refinement's final capacity
/// model (`FinalCap` keys the packer by address; a packer that moves between the layering and the
/// measure misses the key and builds the model again).
#[test]
fn loop_first_measure_reuses_the_final_cap_model() {
    use std::sync::atomic::Ordering::Relaxed;
    let mut pads = fan_pads();
    pads.push(("F3", 6, 26.0, 4.0, 1.0, 1.0, 0));
    let m = board_layers(30.0, 20.0, 8, &pads, 2);
    let before = topor_engine::topo::refine::meter::REUSE_PTR_MISS.load(Relaxed);
    judge_line(&m, &loop_opts(r#""loop_judge": "local""#));
    assert_eq!(topor_engine::topo::refine::meter::REUSE_PTR_MISS.load(Relaxed), before, "a measure saw the final model of another packer");
}

/// vfy-via-reloc-pack V1 (F3, root-causes action 7): the room keeps grading below a gap of 0. W's
/// via window is the first 0.6 of its first traversal, all inside its own 3 x 3 mm pad W1
/// (centre x 2.5, edge x 4.0): every site is in deficit against it (an own pad is no rule
/// deficit, only room). Length alone pulls the via to the pad centre (the straight legs to W1 and
/// W2 are shortest there); the room, growing deeper into the pad, keeps it at the window's end
/// nearest the pad edge. With the room capped at 1 (`squeeze_amount`) every site pays the same
/// room and length takes it to the centre (qm JS_INTA_5V onto its own U6 pad).
#[test]
fn the_relocation_room_keeps_grading_inside_the_own_pad() {
    use topor_engine::topo::factors::Registry;
    use topor_engine::topo::viaopt::{relocate_vias, SitePrice, ViaCtx};
    let pads = [("W1", 1, 2.5, 10.0, 3.0, 3.0, 99), ("W2", 1, 29.0, 10.0, 1.0, 1.0, 99), ("X1", 2, 9.0, 1.0, 1.0, 1.4, 99), ("X2", 2, 9.0, 19.0, 1.0, 1.4, 99), ("Y1", 3, 21.0, 1.0, 1.0, 1.4, 99), ("Y2", 3, 21.0, 19.0, 1.0, 1.4, 99), ("Z", 4, 15.0, 10.0, 3.0, 3.0, 99)];
    let mut m = board_layers(30.0, 20.0, 4, &pads, 2);
    m.rules.default.via_d = 600_000;
    m.rules.default.via_drill = 300_000;
    let b = board::build(&m, &BuildOpts { existing_vias: true, keepouts: true, copper_shapes: true, ..BuildOpts::default() }).unwrap();
    let wt = InitWeights::default();
    let mut st = State::new(&b.proj);
    for (net, ra, rb) in [(2, "X1", "X2"), (3, "Y1", "Y2"), (1, "W1", "W2")] {
        st.route_conn(&conn(&m, &b, net, ra, rb), &wt, 1.0).expect("routed");
    }
    let smd = |o: usize| b.smd_layer(o);
    let mut evl = layers::assign(&st, &smd, &LayerParams { via_between: true, ..LayerParams::default() }).events;
    let w = (0..st.wires.len()).find(|&w| st.wires[w].alive && st.wires[w].net == 1).expect("W");
    evl[w] = vec![(0, 0.0, 0), (0, 0.6, 1)];
    let mut pl = topor_engine::topo::draw::plan(&evl[w], 2);
    (pl.vias, pl.at) = (vec![(0, 0)], vec![0]);
    let rule = m.rules.net_rule(1);
    let (rv, c) = (0.5 * rule.via_d as f64, m.rules.clearance_of(1) as f64);
    let (via_r, clear, via_via, alt_r, via_via_k) = (|_: i32| rv, |_: i32| c, |_: i32, _: i32| 2.0 * rv + c, |_: i32| Vec::new(), |_: i32, _: usize, _: i32| 2.0 * rv + c);
    let std = SitePrice::of(&Registry::standard(), 450_000.0);
    let site = |price: SitePrice| {
        let cx = ViaCtx { st: &st, margin: 0.0, via_r: &via_r, clear: &clear, via_via: &via_via, pair_room: false, grid: None, site_slack: 0.0, window_taut: false, graded: true, alt_r: &alt_r, via_via_k: &via_via_k, pair_net: &|_| false, via_hole: &|_, _| f64::NEG_INFINITY, price };
        let (sites, _) = relocate_vias(&cx, &mut std::collections::BTreeMap::from([(w, pl.clone())]), &evl, None);
        let p = sites[&(w, 0)].1;
        (p.x / MM, -p.y / MM)
    };
    let (p_def, p_noroom) = (site(std), site(SitePrice { squeeze_mm: 0.0, ..std }));
    eprintln!("default {p_def:?} | no room {p_noroom:?}");
    // measured: default (3.456, 9.887), no room (2.500, 10.000)
    assert!((p_noroom.0 - 2.5).hypot(p_noroom.1 - 10.0) < 0.05, "length alone pulls the via to W1's centre: {p_noroom:?}");
    assert!(p_def.0 + 0.3 + 0.2 < 4.0, "the window lies inside W1 (pad edge x 4.0, via radius 0.3, clearance 0.2): {p_def:?}");
    assert!(p_def.0 > 3.3, "the room keeps the via at the window's end nearest W1's edge: {p_def:?}");
}
