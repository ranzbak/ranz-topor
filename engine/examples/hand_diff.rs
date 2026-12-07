//! Hand vs topor topology on one projection (harness/hand_diff.py runs this):
//!
//!     cargo run --release --example hand_diff -- <hand.json> <topor.json> --out <x.json>
//!         [--nets A,B,..] [--widths widths.json]
//!
//! Runs in about a second on qmtech (no routing).
//!
//! Both boards come from `harness.g0 export` (`--hand.json`: tracks in `kept`); the pads must be
//! the same. One projection is built from the pads with the chain nodes of BOTH routings
//! inserted (R0 witness, `witness::run` does the same for one), so both walk the same triangles
//! and their wires are written in the same letters ([`witness::Words`]). Output per net:
//! - per pad pair joined in both routings without a third pad between: the reduced words, same /
//!   different, the first divergent letter (cut edge and its two obstacles, or an island ray) with
//!   the hand need, topor need and room per layer of that edge and the nets on it;
//! - (`--nets` only) the full words, and the board price of swapping the hand's copper of the net into the topor
//!   routing, per factor (standard registry, default weights): mixed minus topor. Necks are the
//!   plan's rule (`State::refit_wire`, floor = KiCad minimum track width) priced as the search
//!   prices them (`necking` per stretch).
//!
//! `--widths`: `{net name: nominal width nm}` (the run's result.json widths; default: the widest
//! drawn piece of the chain, which under-reads a wire necked end to end).
use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{json, Value};
use topor_engine::geom::Vec2;
use topor_engine::model::BoardModel;
use topor_engine::topo::board::{self, Board};
use topor_engine::topo::factors::{Event, Registry, WireCtx};
use topor_engine::topo::witness::{reduce, routing_events, Words};
use topor_engine::topo::state::{State, VertKind};
use topor_engine::topo::witness::{chain_nodes, chains, fit_edges, kicad, pieces, sub_state, walk, Chain, Dropped, End, Locator, Spots, Walked, WitnessOpts, MM};

struct Side {
    chs: Vec<Chain>,
    wk: Vec<Walked>,
}

fn all(s: &Side) -> Vec<(&Chain, &Walked)> {
    s.chs.iter().zip(&s.wk).collect()
}

fn mm2(p: Vec2) -> [f64; 2] {
    let k = kicad(p);
    [(k[0] / 1e4).round() / 100.0, (k[1] / 1e4).round() / 100.0]
}

fn obs_name(b: &Board, m: &BoardModel, o: usize) -> String {
    match b.pad_of.get(o) {
        Some(&pi) if pi != usize::MAX => format!("{}.{}", m.pads[pi].ref_, m.pads[pi].number),
        _ => format!("obs{o}"),
    }
}

fn vert_owner(b: &Board, m: &BoardModel, v: usize) -> String {
    match b.proj.vkind[v] {
        VertKind::Outline(o) | VertKind::Centre(o) => obs_name(b, m, o),
        VertKind::Edge => "board edge".into(),
        _ => format!("free {:?}", mm2(b.proj.pos[v])),
    }
}

/// State of `sel` chains with nominal widths, the plan's neck floors and refit necks.
fn state<'p>(b: &'p Board, m: &BoardModel, sel: &[(&Chain, &Walked)], nominal: &dyn Fn(i32, f64) -> f64) -> (State<'p>, Vec<usize>, Vec<u32>) {
    let chs: Vec<Chain> = sel.iter().map(|x| x.0.clone()).collect();
    let wks: Vec<Walked> = sel.iter().map(|x| x.1.clone()).collect();
    let (mut st, wire_of, _) = sub_state(b, m, &chs, &wks);
    let mut chain_of = vec![0; st.wires.len()];
    let mut vias = vec![0u32; st.wires.len()];
    for (c, w) in wire_of.iter().enumerate() {
        if let Some(w) = *w {
            chain_of[w] = c;
            vias[w] = chs[c].vias as u32;
        }
    }
    let r = &m.rules;
    for w in 0..st.wires.len() {
        let (net, w0) = (st.wires[w].net, st.wires[w].w);
        let wn = nominal(net, w0);
        st.wires[w].w = wn;
        let f = (r.min_track_width.max(r.net_rule(net).min_width).max(2 * r.min_connection) as f64).min(wn);
        if f < wn {
            let e = st.floors.entry(net).or_insert(f);
            *e = e.min(f);
        }
    }
    st.neck_from_pad = true;
    for w in 0..st.wires.len() {
        st.refit_wire(w);
    }
    (st, chain_of, vias)
}

/// Price per factor of every wire of `st` (necking added per necked stretch, as P2 prices it).
fn price(st: &State, vias: &[u32], ws0: f64, reg: &Registry) -> (BTreeMap<String, f64>, Vec<Event>) {
    let mut evs = routing_events(st, vias, ws0, &|_| true);
    for w in 0..st.wires.len() {
        if !st.wires[w].alive {
            continue;
        }
        let (na, nb, mid) = st.neck_runs(w);
        let wi = &st.wires[w];
        let fl = st.w_min(wi.net, wi.w);
        for n in [na, nb].into_iter().filter(|&n| n > 0).chain(mid.iter().map(|_| 1)) {
            evs.push(Event::Necking { wire: w, from_nm: wi.w, to_nm: fl, mm: n as f64, whole_supply: false });
        }
    }
    let mut by: BTreeMap<String, f64> = BTreeMap::new();
    for e in &evs {
        for (f, p) in reg.price_by(e, &WireCtx::default()) {
            *by.entry(f.to_string()).or_default() += p;
        }
    }
    (by, evs)
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str| a.iter().position(|x| x == k).map(|i| a[i + 1].clone());
    let (hp, tp) = (&a[0], &a[1]);
    let out = get("--out").expect("--out");
    let focus: BTreeSet<String> = get("--nets").map(|s| s.split(',').map(str::to_string).collect()).unwrap_or_default();
    let widths: HashMap<String, f64> = get("--widths").map(|p| serde_json::from_str(&std::fs::read_to_string(p).expect("widths")).expect("widths json")).unwrap_or_default();
    let load = |p: &str| BoardModel::from_json(&std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{p}: {e}"))).unwrap_or_else(|e| panic!("{p}: {e}"));
    let (hm, tm) = (load(hp), load(tp));
    assert!(hm.pads.len() == tm.pads.len() && hm.pads.iter().zip(&tm.pads).all(|(x, y)| x.center == y.center && x.net == y.net), "the pads of the two boards differ");
    let net_name: HashMap<i32, String> = hm.nets.iter().map(|n| (n.code, n.name.clone())).collect();
    let nm = |n: i32| net_name.get(&n).cloned().unwrap_or_else(|| n.to_string());
    let nominal = |n: i32, w0: f64| widths.get(&nm(n)).copied().unwrap_or(w0);
    let o = WitnessOpts::default();
    let b0 = board::build(&hm, &o.build).expect("build");
    let mut dr = Dropped::default();
    let hc = chains(&b0, &hm, &pieces(&hm, &b0.signal_layers, o.sagitta_mm).0, &mut dr);
    let tc = chains(&b0, &tm, &pieces(&tm, &b0.signal_layers, o.sagitta_mm).0, &mut dr);
    drop(b0);
    let mut nodes = chain_nodes(&hc);
    nodes.extend(chain_nodes(&tc));
    nodes.sort_by(|p, q| p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)));
    nodes.dedup_by(|p, q| (*p - *q).len() < 1.0);
    let b = board::build_with_nodes(&hm, &o.build, &nodes).expect("build with nodes");
    let loc = Locator::new(&b);
    let pr = &b.proj;
    let side = |c: Vec<Chain>| {
        let wk = c.iter().map(|x| walk(&b, &loc, x)).collect();
        Side { chs: c, wk }
    };
    let (h, t) = (side(hc), side(tc));
    let ws0 = (hm.rules.default.width + hm.rules.default.clearance) as f64;
    let reg = Registry::standard();
    let words = Words::new(pr);
    let (hs, hco, _) = state(&b, &hm, &all(&h), &nominal);
    let (ts, tco, tvias) = state(&b, &tm, &all(&t), &nominal);
    // Loads of the drawn copper per (edge, layer), and the nets on each edge.
    let need = |s: &Side, m: &BoardModel| -> HashMap<(usize, usize), f64> { fit_edges(&b, m, &s.chs, &s.wk, &Spots::default(), &o).needs.into_iter().map(|(e, l, n)| ((e, l), n)).collect() };
    let (hn, tn) = (need(&h, &hm), need(&t, &tm));
    let on_edge = |st: &State, e: usize| -> Vec<Value> { st.edge_order[e].iter().map(|&p| { let w = &st.wires[st.passes[p].wire]; json!([nm(w.net), (w.w / 1e3).round() / 1e3, (st.pass_w[p] / 1e3).round() / 1e3]) }).collect() };
    let letter = |l: i64, at: Vec2| -> Value {
        let id = l.unsigned_abs() as usize - 1;
        if id < pr.edges.len() {
            let [p, q] = pr.edges[id];
            let layers: Vec<Value> = (0..pr.n_layers)
                .map(|ly| json!({"layer": ly, "room": if pr.room[id][ly].is_finite() { json!(pr.room[id][ly] / MM) } else { json!(null) },
                    "hand_need": hn.get(&(id, ly)).map(|x| x / MM), "topor_need": tn.get(&(id, ly)).map(|x| x / MM)}))
                .collect();
            json!({"letter": l, "kind": "cut", "edge": id, "ends": [vert_owner(&b, &hm, p), vert_owner(&b, &hm, q)], "at": mm2(at),
                   "len_mm": (pr.pos[q] - pr.pos[p]).len() / MM, "layers": layers, "hand_nets": on_edge(&hs, id), "topor_nets": on_edge(&ts, id)})
        } else {
            json!({"letter": l, "kind": "island_ray", "at": mm2(at)})
        }
    };
    // Per wire: (letter, position) of its reduced word, per side.
    let wire_words = |st: &State, chain_of: &[usize], s: &Side| -> HashMap<usize, Vec<(i64, Vec2)>> {
        (0..st.wires.len())
            .filter(|&w| st.wires[w].alive)
            .map(|w| {
                let wk = &s.wk[chain_of[w]];
                let ls = words.wire(st, w).into_iter().map(|(l, k)| (l, wk.passes.get(k).map_or(pr.pos[wk.a], |p| p.at)));
                (chain_of[w], reduce(ls))
            })
            .collect()
    };
    let (hw, tw) = (wire_words(&hs, &hco, &h), wire_words(&ts, &tco, &t));
    // Per net: graph of chains between end nodes (pad obstacle, or a free point to 10 um).
    type Key = (i64, i64, i64);
    type Graph = BTreeMap<i32, BTreeMap<Key, Vec<(Key, usize, bool)>>>;
    let key = |e: End, p: Vec2| -> Key {
        match e {
            End::Pad(o) => (-1, o as i64, 0),
            End::Free => (0, (p.x / 1e4).round() as i64, (p.y / 1e4).round() as i64),
        }
    };
    // net -> node -> [(other node, chain index, forward)]
    let graph = |s: &Side| {
        let mut g: Graph = BTreeMap::new();
        for (i, c) in s.chs.iter().enumerate() {
            let (ka, kb) = (key(c.start, c.pts[0]), key(c.end, *c.pts.last().expect("pts")));
            let n = g.entry(c.net).or_default();
            n.entry(ka).or_default().push((kb, i, true));
            n.entry(kb).or_default().push((ka, i, false));
        }
        g
    };
    let (hg, tg) = (graph(&h), graph(&t));
    // Path of chains from pad `a` to every pad reachable without a third pad: pad -> [(chain, fwd)].
    // `through`: also past other pads (the hand may join the two pads through a third one).
    let reach = |g: &BTreeMap<Key, Vec<(Key, usize, bool)>>, a: Key, through: bool| -> BTreeMap<Key, Vec<(usize, bool)>> {
        let mut prev: BTreeMap<Key, (Key, usize, bool)> = BTreeMap::new();
        let mut q = std::collections::VecDeque::from([a]);
        let mut seen = BTreeSet::from([a]);
        let mut out = BTreeMap::new();
        while let Some(u) = q.pop_front() {
            if u != a && u.0 == -1 {
                let mut path = Vec::new();
                let mut x = u;
                while x != a {
                    let (p, c, f) = prev[&x];
                    path.push((c, f));
                    x = p;
                }
                path.reverse();
                out.insert(u, path);
                if !through {
                    continue;
                }
            }
            for &(v, c, f) in g.get(&u).map_or(&[][..], |v| v.as_slice()) {
                if seen.insert(v) {
                    prev.insert(v, (u, c, f));
                    q.push_back(v);
                }
            }
        }
        out
    };
    let compose = |path: &[(usize, bool)], ww: &HashMap<usize, Vec<(i64, Vec2)>>| -> Option<Vec<(i64, Vec2)>> {
        let mut out = Vec::new();
        for &(c, f) in path {
            let w = ww.get(&c)?;
            if f {
                out.extend(w.iter().copied());
            } else {
                out.extend(w.iter().rev().map(|&(l, p)| (-l, p)));
            }
        }
        Some(reduce(out))
    };
    let summary = |s: &Side, path: &[(usize, bool)]| -> Value {
        let mut layers: Vec<usize> = Vec::new();
        let (mut len, mut vias, mut wmin, mut wmax) = (0.0, 0, f64::INFINITY, 0.0f64);
        for &(c, f) in path {
            let ch = &s.chs[c];
            vias += ch.vias;
            let it: Vec<usize> = if f { (0..ch.meta.len()).collect() } else { (0..ch.meta.len()).rev().collect() };
            for i in it {
                let m = ch.meta[i];
                if m.virt {
                    continue;
                }
                len += (ch.pts[i + 1] - ch.pts[i]).len();
                (wmin, wmax) = (wmin.min(m.width), wmax.max(m.width));
                if layers.last() != Some(&m.layer) {
                    layers.push(m.layer);
                }
            }
        }
        json!({"len_mm": len / MM, "vias": vias, "w_min": wmin / MM, "w_max": wmax / MM, "layers": layers, "walk_failed": path.iter().any(|&(c, _)| s.wk[c].err.is_some())})
    };
    let pad_name = |k: Key| obs_name(&b, &hm, k.1 as usize);
    let mut pairs = Vec::new();
    for (net, g) in &tg {
        if b.poured.contains(net) {
            continue;
        }
        let pads: Vec<Key> = g.keys().copied().filter(|k| k.0 == -1).collect();
        if pads.len() > 40 {
            continue;
        }
        let empty = BTreeMap::new();
        let hgn = hg.get(net).unwrap_or(&empty);
        for &pa in &pads {
            let tr = reach(g, pa, false);
            let (hr, hr_through) = (reach(hgn, pa, false), reach(hgn, pa, true));
            for (pb, tpath) in tr.iter().filter(|x| *x.0 > pa) {
                let mut row = json!({"net": nm(*net), "a": pad_name(pa), "b": pad_name(*pb), "topor": summary(&t, tpath)});
                let Some(hpath) = hr.get(pb).or_else(|| hr_through.get(pb)) else {
                    row["same"] = json!(null);
                    row["note"] = json!("the hand does not join these pads");
                    pairs.push(row);
                    continue;
                };
                if !hr.contains_key(pb) {
                    row["note"] = json!("the hand joins these pads through another pad");
                }
                row["hand"] = summary(&h, hpath);
                match (compose(hpath, &hw), compose(tpath, &tw)) {
                    (Some(x), Some(y)) => {
                        let i = x.iter().zip(&y).position(|(p, q)| p.0 != q.0).unwrap_or(x.len().min(y.len()));
                        let same = x.len() == y.len() && i == x.len();
                        row["same"] = json!(same);
                        row["word_len"] = json!([x.len(), y.len()]);
                        if !same {
                            row["div"] = json!({"index": i, "hand": x.get(i).map(|&(l, p)| letter(l, p)), "topor": y.get(i).map(|&(l, p)| letter(l, p))});
                        }
                        if focus.contains(&nm(*net)) {
                            row["hand_word"] = json!(x.iter().map(|&(l, p)| letter(l, p)).collect::<Vec<_>>());
                            row["topor_word"] = json!(y.iter().map(|&(l, p)| letter(l, p)).collect::<Vec<_>>());
                        }
                    }
                    _ => {
                        row["same"] = json!(null);
                        row["note"] = json!("a chain is not in the State (walk failed, wall, or poured net)");
                    }
                }
                pairs.push(row);
            }
        }
    }
    // Swap price: the hand's copper of each focus net in place of topor's.
    let (tp_price, _) = price(&ts, &tvias, ws0, &reg);
    let mut swaps = serde_json::Map::new();
    for f in &focus {
        let Some(net) = net_name.iter().find(|x| x.1 == f).map(|x| *x.0) else { continue };
        let mut sel: Vec<(&Chain, &Walked)> = all(&t).into_iter().filter(|x| x.0.net != net).collect();
        sel.extend(all(&h).into_iter().filter(|x| x.0.net == net));
        let (ms, _, mv) = state(&b, &tm, &sel, &nominal);
        let (mp, evs) = price(&ms, &mv, ws0, &reg);
        let keys: BTreeSet<&String> = mp.keys().chain(tp_price.keys()).collect();
        let d = |k: &String| ((mp.get(k).copied().unwrap_or(0.0) - tp_price.get(k).copied().unwrap_or(0.0)) * 100.0).round() / 100.0;
        let delta: BTreeMap<String, f64> = keys.into_iter().map(|k| (k.clone(), d(k))).filter(|x| x.1 != 0.0).collect();
        // The swapped-in wires' own conflicts: crossings and over-full edges, with who is on them.
        let mine: BTreeSet<usize> = (0..ms.wires.len()).filter(|&w| ms.wires[w].net == net).collect();
        let mut conflicts = Vec::new();
        for e in &evs {
            match *e {
                Event::Crossing { a, b: bb, tri, .. } if mine.contains(&a) || mine.contains(&bb) => {
                    let other = if mine.contains(&a) { bb } else { a };
                    let c = pr.tris[tri].iter().fold(Vec2 { x: 0.0, y: 0.0 }, |s, &v| s + pr.pos[v]) * (1.0 / 3.0);
                    conflicts.push(json!({"kind": "crossing", "with": nm(ms.wires[other].net), "with_w": ms.wires[other].w / MM, "at": mm2(c)}));
                }
                Event::Overflow { wire, edge } if mine.contains(&wire) => {
                    let [p, q] = pr.edges[edge];
                    conflicts.push(json!({"kind": "overflow", "edge": edge, "ends": [vert_owner(&b, &hm, p), vert_owner(&b, &hm, q)], "at": mm2((pr.pos[p] + pr.pos[q]) * 0.5), "nets": on_edge(&ms, edge)}));
                }
                Event::Necking { wire, from_nm, to_nm, .. } if mine.contains(&wire) || !topor_necked(&ts, &ms, wire) => {
                    let own = if mine.contains(&wire) { "own" } else { "caused on another net" };
                    conflicts.push(json!({"kind": "necking", "whose": own, "net": nm(ms.wires[wire].net), "from": from_nm / MM, "to": to_nm / MM}));
                }
                _ => {}
            }
        }
        swaps.insert(f.clone(), json!({"delta": delta, "conflicts": conflicts}));
    }
    let doc = json!({"board": hm.board, "pairs": pairs, "swap_price_delta": swaps,
        "topor_price": tp_price, "note": "price = standard registry default weights, mm-equivalent; swap delta = mixed - topor (board total)"});
    std::fs::write(&out, serde_json::to_string(&doc).expect("json")).expect("write out");
    let diff = pairs.iter().filter(|p| p["same"] == json!(false)).count();
    println!("{} pad pairs, {} same, {} different, {} not compared", pairs.len(), pairs.iter().filter(|p| p["same"] == json!(true)).count(), diff, pairs.iter().filter(|p| p["same"].is_null()).count());
}

/// Whether the topor state has wire `w` of the mixed state (same net and ends) necked too.
fn topor_necked(ts: &State, ms: &State, w: usize) -> bool {
    let x = &ms.wires[w];
    ts.wires.iter().any(|y| y.alive && y.net == x.net && y.a == x.a && y.b == x.b && y.passes.iter().any(|&p| ts.necked(p)))
}
