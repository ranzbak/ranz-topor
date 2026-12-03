//! Pinned det seed-0 copper (code-health CH-0): the routed items of three small synthetic boards hash to
//! fixed values, at 4 and at 6 threads. A refactor that must keep copper identical (CH-1..) fails here
//! first. A deliberate copper change (RT unit) re-pins: run with `COPPER_PIN_PRINT=1 --nocapture`, paste the
//! printed hashes, and say in the commit why the copper moved.
//! Boards: `vias` (2 layers, nets forced across layers), `tree` (a 4-pad net), `neck` (a 0.4 mm wire through a 0.7 mm gap).
//! Not covered (vfy CH-0 mutants survived): the ERBS sweep and the neck pad-out; tools/copper_guard.sh on qm/esp covers those.

use topor_engine::control::RunControl;
use topor_engine::model::{BoardModel, Options};
use topor_engine::route::route_with;

const MM: f64 = 1e6;
type P = (&'static str, i32, f64, f64, f64, f64, u32);

/// Two-layer board `w` x `h` mm, SMD rect pads `(ref, net, x, y, w, h, layer)` (layer 0 = F.Cu, 2 = B.Cu, 99 = both).
fn board(w: f64, h: f64, nets: usize, pads: &[P]) -> BoardModel {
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
        r#"{{"units":"nm","board":"t","layers":[{{"id":0,"name":"F.Cu","kind":"signal"}},{{"id":2,"name":"B.Cu","kind":"signal"}}],
            "nets":[{}],"pads":[{}],"outline":[{}],
            "rules":{{"default":{{"clearance":200000,"width":250000}},"min_connection":127000,"max_error":5000,"per_net":{{}}}}}}"#,
        nets.join(","),
        pads.join(","),
        segs.join(",")
    );
    BoardModel::from_json(&s).unwrap()
}

fn vias() -> BoardModel {
    board(30.0, 20.0, 5, &[
        ("A1", 1, 2.0, 6.0, 1.0, 1.0, 0), ("A2", 1, 28.0, 6.0, 1.0, 1.0, 2),
        ("C1", 3, 2.0, 14.0, 1.0, 1.0, 2), ("C2", 3, 28.0, 14.0, 1.0, 1.0, 0),
        ("E1", 5, 2.0, 10.0, 1.0, 1.0, 0), ("E2", 5, 28.0, 11.0, 1.0, 1.0, 2),
        ("B1", 2, 9.0, 1.5, 1.0, 1.0, 2), ("B2", 2, 10.0, 18.5, 1.0, 1.0, 2),
        ("K0", 4, 12.5, 10.0, 2.0, 2.0, 0), ("K1", 4, 19.5, 8.0, 2.0, 2.0, 2),
    ])
}

fn tree() -> BoardModel {
    board(24.0, 16.0, 3, &[
        ("T1", 1, 3.0, 3.0, 1.0, 1.0, 0), ("T2", 1, 21.0, 3.0, 1.0, 1.0, 0),
        ("T3", 1, 12.0, 13.0, 1.0, 1.0, 0), ("T4", 1, 12.0, 8.0, 1.0, 1.0, 0),
        ("X1", 2, 3.0, 13.0, 1.0, 1.0, 0), ("X2", 2, 21.0, 13.0, 1.0, 1.0, 0),
        ("Y1", 3, 12.0, 3.0, 1.0, 1.0, 2), ("Y2", 3, 12.0, 11.0, 1.0, 1.0, 2),
    ])
}

fn neck() -> BoardModel {
    // A 0.4 mm wire A -> B whose only way is a 0.7 mm gap between two walls on both layers (0.8 mm needed at the
    // nominal width, 0.6 mm at the 0.2 mm floor): it necks (as tests/topo_neck_depth.rs).
    let mut m = board(30.0, 20.0, 2, &[
        ("A", 1, 3.0, 10.0, 1.0, 1.0, 0), ("B", 1, 27.0, 10.0, 1.0, 1.0, 0),
        ("WN", 2, 15.0, 4.825, 1.0, 9.65, 99), ("WS", 2, 15.0, 15.175, 1.0, 9.65, 99),
    ]);
    let mut r = m.rules.default.clone();
    r.width = 400_000;
    m.rules.per_net.insert(1, r);
    m.rules.min_track_width = 200_000;
    m
}

fn opts(threads: usize) -> Options {
    Options::from_json(&format!(
        r#"{{"wall_clock_s": 86400.0, "opt_loop": "topor", "topo_rounds": 1, "runs": 1, "seed": 0, "threads": {threads}}}"#
    ))
    .unwrap()
}

/// FNV-1a over the Debug text of the items (std's DefaultHasher is not promised stable across toolchains).
fn hash(m: &BoardModel, threads: usize) -> (u64, usize) {
    let o = opts(threads);
    let ctl = RunControl::new();
    ctl.limit.init(o.wall_clock_s);
    let r = route_with(m, &o, &ctl);
    let mut h = 0xcbf29ce484222325u64;
    for b in format!("{:?}", r.items).bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    (h, r.items.len())
}

#[test]
fn the_neck_fixture_necks() {
    let o = opts(4);
    let ctl = RunControl::new();
    ctl.limit.init(o.wall_clock_s);
    let r = route_with(&neck(), &o, &ctl);
    let w: Vec<i64> = r.items.iter().filter_map(|i| if let topor_engine::model::Item::Track(t) = i { Some(t.width) } else { None }).collect();
    assert!(w.iter().any(|&w| w < 400_000), "no neck in the neck fixture: widths {w:?}");
}

#[test]
fn seed0_copper_is_pinned() {
    // (name, board, pinned hash, item count)
    let pins: [(&str, BoardModel, u64, usize); 3] = [("vias", vias(), 0x79f29a2f37ae9a5f, 24), ("tree", tree(), 0x323a9b5b5f1ea461, 10), ("neck", neck(), 0xcc63a3b8c613f8f5, 3)];
    let print = std::env::var("COPPER_PIN_PRINT").is_ok();
    let mut bad = Vec::new();
    for (name, m, pin, n) in &pins {
        let a = hash(m, 4);
        let b = hash(m, 6);
        assert_eq!(a, b, "{name}: 4 and 6 threads route differently");
        if print {
            println!("{name}: {:#018x} {}", a.0, a.1);
        } else if a != (*pin, *n) {
            bad.push(format!("{name}: {:#018x} / {} items, pinned {pin:#018x} / {n}", a.0, a.1));
        }
    }
    assert!(bad.is_empty(), "copper moved (re-pin only for an RT unit): {bad:#?}");
}
