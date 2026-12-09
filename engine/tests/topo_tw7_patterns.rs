//! The detour coefficient of the TopoR loop (TW7 part D, `[factors] detour`). (The part A pattern
//! detectors of the debug attribution were deleted in K-03, 2026-12-09.)
//!
//! The board is the user-approved `u_clinch` pattern (2026-11-19; tools/tw7_sketch.py,
//! Luzin 2015 p. 8 b, fig. 19; Luzin, Popov & Popov 2012 p. 117 sign 2, p. 118 removal) with M's
//! lower pad at y 13.3: a 0.5 mm rail M (net 2) runs between the two pads of the short 0.25 mm
//! wire N (net 1). The initial routing lays M (wider) first and N round M's lower end (careless,
//! N 8.65 mm); no single re-lay leaves it. Expected: N straight (4 mm), M round N's pad (14 mm),
//! no via.

use topor_engine::control::RunControl;
use topor_engine::geom::quant::TrackPrim;
use topor_engine::model::{BoardModel, Item, Options};
use topor_engine::route::route_with;
mod common;
use common::MM;

/// One SMD pad on F.Cu: net code, centre (mm, KiCad frame), square size (mm).
type P = (i32, f64, f64, f64);

/// 2-layer board `w` x `h` mm with SMD pads `pads`; net `k` has track width `widths[k-1]` (mm).
fn board(w: f64, h: f64, pads: &[P], widths: &[f64]) -> BoardModel {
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
        .enumerate()
        .map(|(i, &(net, x, y, s))| {
            format!(
                r#"{{"uuid":"p{i}","ref":"U{i}","number":"1","net":{net},"attr":"smd","center":[{},{}],
                    "rotation_deg":0.0,"layers":[0],"shapes":{{"0":{{"kind":"rect","w":{},"h":{}}}}},"drill":null}}"#,
                p(x),
                p(y),
                p(s),
                p(s)
            )
        })
        .collect();
    let nets: Vec<String> = (1..=4).map(|k| format!(r#"{{"code":{k},"name":"N{k}"}}"#)).collect();
    let per: Vec<String> = widths
        .iter()
        .enumerate()
        .map(|(i, &wd)| format!(r#""{}":{{"clearance":200000,"width":{},"via_d":600000,"via_drill":300000,"netclass":"C{i}","width_source":"netclass"}}"#, i + 1, p(wd)))
        .collect();
    let s = format!(
        r#"{{"units":"nm","board":"t",
            "layers":[{{"id":0,"name":"F.Cu","kind":"signal"}},{{"id":2,"name":"B.Cu","kind":"signal"}}],
            "nets":[{}],"pads":[{}],"outline":[{}],
            "rules":{{"min_clearance":200000,"min_track_width":200000,"min_via_diameter":450000,"min_via_drill":250000,
                     "min_annular":100000,"hole_to_hole":250000,"edge_clearance":500000,
                     "default":{{"clearance":200000,"width":250000,"via_d":600000,"via_drill":300000}},
                     "per_net":{{{}}}}}}}"#,
        nets.join(","),
        pj.join(","),
        segs.join(","),
        per.join(",")
    );
    BoardModel::from_json(&s).unwrap()
}

/// The u_clinch pattern (tools/tw7_sketch.py `p_u_clinch`): N (net 1, 0.25 mm) pads (12, 11),
/// (16, 11); M (net 2, 0.5 mm) pads (14, 2.5), (14, M2Y); 1 mm pads; 28 x 22 mm.
const M2Y: f64 = 13.3;

fn u_clinch_board() -> BoardModel {
    board(28.0, 22.0, &[(1, 12.0, 11.0, 1.0), (1, 16.0, 11.0, 1.0), (2, 14.0, 2.5, 1.0), (2, 14.0, M2Y, 1.0)], &[0.25, 0.5])
}

fn opts(seed: u64) -> Options {
    Options { steiner: false, crossing_rules: false, seed, ..Options::default() }
}

/// Drawn length (mm) of net `net`'s straight segments.
fn net_len(items: &[Item], net: i32) -> f64 {
    items
        .iter()
        .filter_map(|i| match i {
            Item::Track(t) if t.net == net => match t.prim {
                TrackPrim::Seg { a, b } => Some(((b.x - a.x) as f64).hypot((b.y - a.y) as f64) / MM),
                _ => None,
            },
            _ => None,
        })
        .sum()
}

fn vias(items: &[Item]) -> usize {
    items.iter().filter(|i| matches!(i, Item::Via(_))).count()
}

/// Part A, U-clinch (sign 2) on the careless state: M laid first (straight), N round M's end; N
/// does not cross M but M crosses N's straight pad-to-pad line once: the pattern (N, M), N first.
/// The expected state (N first, straight; M round N's pad) has the U-clinch the other way
/// round, with much less excess length. Detour amounts are graded.
/// The loop's `plan metrics` block "loop" -> "variants_table" rows `(vias, length_mm)`.
fn variants(m: &BoardModel, o: &Options) -> Vec<(u64, f64)> {
    let r = route_with(m, o, &RunControl::new());
    let line = r.warnings.iter().find(|w| w.starts_with("plan metrics:")).unwrap_or_else(|| panic!("plan metrics line: {:?}", r.warnings));
    let v: serde_json::Value = serde_json::from_str(line.trim_start_matches("plan metrics:").trim()).expect("plan metrics JSON");
    v["loop"]["variants_table"].as_array().expect("variants table").iter().map(|row| (row["vias"].as_u64().unwrap(), row["length_mm"].as_f64().unwrap())).collect()
}

/// Part D (`[factors] detour`, Polubasov 2010: per-wire coefficients from the quality of its
/// path): a connection's length counts dearer at its next re-lay by 1 + k (r - 1)^2. Careless N
/// (r about 2.2) then prefers the straight way under M (two vias) at its re-lay, after which M's
/// re-lay goes round N's pad: the loop leaves the careless state. The
/// archive still decides the pick (no via, shorter). 0 = off exactly.
#[test]
fn detour_coefficient_leaves_the_careless_state() {
    let m = u_clinch_board();
    for seed in [0u64, 1] {
        let r = route_with(&m, &Options { detour_k: 100.0, ..opts(seed) }, &RunControl::new());
        assert_eq!(r.failed, 0, "seed {seed}: {:?}", r.warnings);
        assert_eq!(vias(&r.items), 0, "seed {seed}");
        assert!(net_len(&r.items, 1) < 4.5, "seed {seed}: N {}", net_len(&r.items, 1));
        let off = variants(&m, &opts(seed));
        assert_eq!(variants(&m, &Options { detour_k: 0.0, ..opts(seed) }), off, "seed {seed}: 0 = off");
    }
}
