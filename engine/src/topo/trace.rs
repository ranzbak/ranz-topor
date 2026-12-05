//! copper-trace (docs/dev/design/copper-trace.md): every output track and via knows where it came
//! from. Measurement only: it reads what the drawing built anyway and never changes the copper.
//!
//! - [`History`]: the drawing's passes, one event per pass that created, changed or removed a wire
//!   ([`super::core`]'s `DrawBook::check` marks it at every pass boundary): which runs changed,
//!   how far each via moved, the length and width change, and the trigger the wire carries
//!   (its rule violations, its necks, a note the pass left: the fuse's trunk).
//! - [`Src`]: per drawn wire its final runs (layer, how the run came about, [`super::joint::RunSrc`]),
//!   its vias with how each was placed (the via rung, the planned site, why the planned site was
//!   refused, the price and the best rejected site), its necks and violations; per plane stub its
//!   site decision (chosen option and price, the best rejected one per kind).
//! - [`json`]: after the tidy and the pour stitching, per output item its origin (connection, wire,
//!   run / via, source, the pass that last changed it), so `tools/trace.py` answers "what made this".
//!
//! Coordinates in KiCad mm (y down), rounded to 1 um. O(items x runs of the item's connection).

use super::draw::WireOut;
use super::state::WireId;
use crate::geom::quant::TrackPrim;
use crate::geom::Vec2;
use crate::model::Item;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};

/// Format tag and version of [`json`] (reader: `tools/trace.py`).
pub const FORMAT: &str = "topor-trace";
pub const VERSION: u32 = 1;

const MM: f64 = 1e6;

fn mm(x: f64) -> f64 {
    (x / MM * 1e3).round() / 1e3
}

/// A math-frame point (y up) in KiCad mm.
pub fn pt(p: Vec2) -> Value {
    json!([mm(p.x), mm(-p.y)])
}

/// A wire's copper at a pass boundary, as far as the history compares it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Fp {
    runs: Vec<(usize, u64)>,
    vias: Vec<Vec2>,
    len: f64,
    /// Narrowest and widest track (nm).
    w: (i64, i64),
    viol: usize,
    necks: usize,
}

fn fp(wo: &WireOut) -> Fp {
    let runs = wo
        .runs
        .iter()
        .map(|(l, pts)| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            for p in pts {
                (p.x.to_bits(), p.y.to_bits()).hash(&mut h);
            }
            (*l, h.finish())
        })
        .collect();
    let ws = wo.items.iter().filter_map(|i| if let Item::Track(t) = i { Some(t.width) } else { None });
    let w = ws.fold((i64::MAX, 0), |(a, b), x| (a.min(x), b.max(x)));
    Fp { runs, vias: wo.vias.iter().map(|v| v.0).collect(), len: wo.length_nm, w, viol: wo.viol.len(), necks: wo.necks.len() }
}

/// The trigger a wire carries after a pass: its rule violations (what each is against) and necks.
pub fn trigger(wo: &WireOut) -> Value {
    let mut t = serde_json::Map::new();
    if !wo.viol.is_empty() {
        t.insert(
            "viol".into(),
            Value::Array(wo.viol.iter().map(|v| json!({"kind": v.kind, "against": v.against, "depth_mm": mm(v.depth_nm), "at": pt(v.at), "via": v.via, "mech": v.src.mech, "cand": v.src.cand})).collect()),
        );
    }
    if !wo.necks.is_empty() {
        t.insert("necks".into(), Value::Array(wo.necks.iter().map(|&(c, w, l)| json!({"zone_centre": pt(c), "w_mm": mm(w), "len_mm": mm(l)})).collect()));
    }
    Value::Object(t)
}

/// The drawing's per-wire history: one event per pass that changed a wire.
#[derive(Clone, Debug, Default)]
pub struct History {
    last: BTreeMap<WireId, Fp>,
    /// Events per wire, in pass order.
    pub ev: BTreeMap<WireId, Vec<Value>>,
    /// Notes a pass left for a wire (its trigger), attached at the pass's mark.
    notes: BTreeMap<WireId, Vec<Value>>,
    /// The passes marked, in order.
    pub passes: Vec<String>,
    /// Time spent recording the trace so far (s): measured, so its cost is checked on every run.
    pub cost_s: f64,
}

impl History {
    /// A trigger of the pass running now for wire `w` (attached to its event at the next mark).
    pub fn note(&mut self, w: WireId, v: Value) {
        self.notes.entry(w).or_default().push(v);
    }

    /// Pass `pass` ended with the drawn wires `drawn`: an event for each wire it created, changed
    /// or removed. O(drawn wires x points).
    pub fn mark(&mut self, pass: &str, drawn: &BTreeMap<WireId, WireOut>) {
        let t0 = std::time::Instant::now();
        self.passes.push(pass.to_string());
        for (&w, wo) in drawn {
            let f = fp(wo);
            let ev = match self.last.get(&w) {
                None => Some(json!({"pass": pass, "what": "created", "runs": f.runs.len(), "vias": f.vias.len(), "len_mm": mm(f.len), "w_mm": [mm(f.w.0 as f64), mm(f.w.1 as f64)]})),
                Some(o) if *o != f => {
                    let runs: Vec<usize> = (0..f.runs.len()).filter(|&r| o.runs.get(r) != f.runs.get(r)).collect();
                    let moved: Vec<Value> = if o.vias.len() == f.vias.len() {
                        o.vias.iter().zip(&f.vias).enumerate().filter(|(_, (a, b))| (**a - **b).len() > 500.0).map(|(i, (a, b))| json!({"via": i, "from": pt(*a), "to": pt(*b), "d_mm": mm((*a - *b).len())})).collect()
                    } else {
                        vec![json!({"vias": [o.vias.len(), f.vias.len()]})]
                    };
                    let mut e = json!({"pass": pass, "what": "changed", "runs": runs, "len_mm": mm(f.len - o.len)});
                    if !moved.is_empty() {
                        e["vias_moved"] = Value::Array(moved);
                    }
                    if o.w != f.w {
                        e["w_mm"] = json!([[mm(o.w.0 as f64), mm(o.w.1 as f64)], [mm(f.w.0 as f64), mm(f.w.1 as f64)]]);
                    }
                    if o.runs.len() != f.runs.len() {
                        e["n_runs"] = json!([o.runs.len(), f.runs.len()]);
                    }
                    if o.viol != f.viol {
                        e["n_viol"] = json!([o.viol, f.viol]);
                    }
                    if o.necks != f.necks {
                        e["n_necks"] = json!([o.necks, f.necks]);
                    }
                    Some(e)
                }
                _ => None,
            };
            let notes = self.notes.remove(&w);
            if let Some(mut e) = ev.or_else(|| notes.as_ref().map(|_| json!({"pass": pass, "what": "unchanged"}))) {
                let t = trigger(wo);
                if t.as_object().is_some_and(|m| !m.is_empty()) {
                    e["trigger"] = t;
                }
                if let Some(n) = notes {
                    e["notes"] = Value::Array(n);
                }
                self.ev.entry(w).or_default().push(e);
            }
            self.last.insert(w, f);
        }
        let gone: Vec<WireId> = self.last.keys().copied().filter(|w| !drawn.contains_key(w)).collect();
        for w in gone {
            self.last.remove(&w);
            let mut e = json!({"pass": pass, "what": "removed"});
            if let Some(n) = self.notes.remove(&w) {
                e["notes"] = Value::Array(n);
            }
            self.ev.entry(w).or_default().push(e);
        }
        self.notes.clear();
        self.cost_s += t0.elapsed().as_secs_f64();
    }
}

/// How a run came about, as text ([`super::joint::RunSrc`]).
pub fn run_src_name(s: super::joint::RunSrc) -> String {
    use super::joint::RunSrc as R;
    match s {
        R::Seq => "sequential".into(),
        R::Erbs { octi, octi_vs_band } => format!("erbs {}{}", if octi { "octilinear" } else { "any-angle" }, if octi_vs_band { " (its octilinear form broke a rule against another band)" } else { "" }),
        R::Replaced => "sequential (a cheaper sequential run replaced the legal erbs band)".into(),
        R::Cut(c) => format!("sequential (band cut: {})", c.name()),
        R::Forced { erbs, class } => format!("forced by never drop{} (band {})", if erbs { " on its own band" } else { "" }, class.name()),
    }
}

/// One drawn wire as the trace keeps it.
#[derive(Clone, Debug, Default)]
pub struct WireSrc {
    pub conn: usize,
    pub net: i32,
    /// Nominal width (nm).
    pub w: f64,
    /// Per run: KiCad layer id, its points (math frame), how it came about.
    pub runs: Vec<(u32, Vec<Vec2>, String)>,
    /// The necks the drawing decided for the wire, in order ([`super::draw::Drawer::neck_why`]).
    pub necks: Vec<Value>,
    /// The drawn tracks (KiCad layer id, ends in the math frame; an arc as start-mid-end): the run's
    /// polyline is the band before its octilinear form, the tracks are the copper written.
    pub segs: Vec<(u32, Vec<Vec2>)>,
    /// Per placed via: centre (math frame), diameter, how it was placed ([`super::draw::Drawer::via_why`]).
    pub vias: Vec<(Vec2, i64, Value)>,
    /// The wire's trigger at the end (violations, necks).
    pub trigger: Value,
}

/// What the trace keeps from the drawing to the end of the call.
#[derive(Clone, Debug, Default)]
pub struct Src {
    /// The row drawn (label, round, seed).
    pub row: Value,
    pub wires: BTreeMap<WireId, WireSrc>,
    pub hist: History,
    /// Per connection with a plane stub: the stub's site decision.
    pub stubs: BTreeMap<usize, Value>,
    /// Connections drawn as diff pairs (two coupled tracks, D7).
    pub pairs: BTreeSet<usize>,
    /// Per connection of a diff pair: the coupled-or-singles decision with its terms.
    pub pair_why: BTreeMap<usize, String>,
    /// The pour stitching's items (KiCad frame) with the report line of the step that placed each.
    pub stitch: Vec<(Item, String)>,
}

impl Src {
    /// Record stitching `items` with their report lines (`why`, same order). O(items).
    pub fn add_stitch(&mut self, items: &[Item], why: &[String]) {
        let t0 = std::time::Instant::now();
        self.stitch.extend(items.iter().cloned().zip(why.iter().cloned().chain(std::iter::repeat(String::new()))));
        self.hist.cost_s += t0.elapsed().as_secs_f64();
    }

    /// The report line of the stitching item at `it` (a via at its centre, a track whose middle
    /// lies on a stitched track: the tidy may have merged it). O(stitch items).
    fn stitch_why(&self, it: &Item) -> Option<&str> {
        let raw = |x: i64, y: i64| Vec2 { x: x as f64, y: y as f64 };
        let ends = |t: &crate::model::TrackItem| match t.prim {
            TrackPrim::Seg { a, b } => (raw(a.x.into(), a.y.into()), raw(b.x.into(), b.y.into())),
            TrackPrim::Arc { start, end, .. } => (raw(start.x.into(), start.y.into()), raw(end.x.into(), end.y.into())),
        };
        self.stitch
            .iter()
            .find(|(s, _)| match (it, s) {
                (Item::Via(a), Item::Via(b)) => (raw(a.at.x, a.at.y) - raw(b.at.x, b.at.y)).len() < 1_000.0,
                (Item::Track(a), Item::Track(b)) if a.layer == b.layer => {
                    let (p, q) = ends(a);
                    let (u, v) = ends(b);
                    seg_dist((p + q) * 0.5, u, v) <= (0.5 * b.width as f64).max(5_000.0)
                }
                _ => false,
            })
            .map(|x| x.1.as_str())
    }
}

/// Per output item, how the steps after the drawing changed it: index of its source item before
/// the tidy (`usize::MAX`: none), and whether the tidy or the edge trim changed it.
#[derive(Clone, Debug, Default)]
pub struct After {
    /// Kept (hand) tracks the tidy merged into a new item (the new item takes the kept track's far
    /// end; the kept track is removed): named on the item that holds them.
    pub replaced: Vec<crate::model::KeptItem>,
    pub tidy_changed: Vec<bool>,
    pub edge_trim: Vec<bool>,
}

/// The uuid of the kept track in `replaced` that lies on track item `it` (same net and layer, both
/// its ends within the item's half width of its centre line). O(replaced).
fn replaced_on<'a>(replaced: &'a [crate::model::KeptItem], it: &Item) -> Option<&'a str> {
    let Item::Track(t) = it else { return None };
    let raw = |p: crate::geom::quant::IVec2| Vec2 { x: f64::from(p.x), y: f64::from(p.y) };
    let ends = |p: &TrackPrim| match *p {
        TrackPrim::Seg { a, b } => (raw(a), raw(b)),
        TrackPrim::Arc { start, end, .. } => (raw(start), raw(end)),
    };
    let (a, b) = ends(&t.prim);
    let tol = 0.5 * t.width as f64 + 1_000.0;
    // kept tracks come in y-up, output items in KiCad's y-down (as tidy's `kseg` flips them)
    let flip = |v: Vec2| Vec2 { x: v.x, y: -v.y };
    replaced
        .iter()
        .find(|k| k.net == t.net && k.layer == t.layer && {
            let (p, q) = ends(&k.prim);
            let (p, q) = (flip(p), flip(q));
            seg_dist(p, a, b) <= tol && seg_dist(q, a, b) <= tol
        })
        .map(|k| k.uuid.as_str())
}

fn seg_dist(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let e = b - a;
    let t = ((p - a).dot(e) / e.len2().max(1e-12)).clamp(0.0, 1.0);
    (p - (a + e * t)).len()
}

fn kpt(x: i64, y: i64) -> Vec2 {
    Vec2 { x: x as f64, y: -(y as f64) }
}

/// The last pass of `w`'s history that touched run `r` (`via` = false) or via `r` (`via` = true).
fn last_pass(ev: &[Value], r: usize, via: bool) -> Option<String> {
    ev.iter()
        .rev()
        .find(|e| match e["what"].as_str() {
            Some("created") => true,
            Some("changed") => {
                if via {
                    e["vias_moved"].as_array().is_some_and(|a| a.iter().any(|m| m["via"].as_u64() == Some(r as u64) || m.get("vias").is_some()))
                } else {
                    e["runs"].as_array().is_some_and(|a| a.iter().any(|x| x.as_u64() == Some(r as u64))) || e.get("w_mm").is_some()
                }
            }
            _ => false,
        })
        .and_then(|e| e["pass"].as_str().map(String::from))
}

/// The origin of output item `it` of connection `conn` (`usize::MAX`: none). `None`: no origin
/// found (the invariant test fails on it).
pub fn origin(src: &Src, by_conn: &BTreeMap<usize, Vec<WireId>>, it: &Item, conn: usize) -> Option<Value> {
    if conn == usize::MAX {
        let mut o = json!({"source": "pour stitching", "pass": "stitch", "kind": if matches!(it, Item::Via(_)) { "via" } else { "track" }});
        if let Some(w) = src.stitch_why(it) {
            o["why"] = json!(w);
        }
        return Some(o);
    }
    let ws = by_conn.get(&conn).map_or(&[][..], |v| v.as_slice());
    match it {
        Item::Via(v) => {
            let p = kpt(v.at.x, v.at.y);
            for &w in ws {
                let s = &src.wires[&w];
                if let Some(i) = s.vias.iter().position(|x| (x.0 - p).len() < 1_000.0) {
                    let ev = src.hist.ev.get(&w).map_or(&[][..], |v| v.as_slice());
                    return Some(json!({"source": "wire via", "conn": conn, "wire": w, "via": i, "how": s.vias[i].2, "pass": last_pass(ev, i, true)}));
                }
            }
            for &w in ws {
                let s = &src.wires[&w];
                if s.runs.iter().any(|r| r.1.first().is_some_and(|q| (*q - p).len() < 1_000.0) || r.1.last().is_some_and(|q| (*q - p).len() < 1_000.0)) {
                    return Some(json!({"source": "junction join via", "conn": conn, "wire": w, "pass": "join_junctions"}));
                }
            }
        }
        Item::Track(t) => {
            let (a, b) = match t.prim {
                TrackPrim::Seg { a, b } => (a, b),
                TrackPrim::Arc { start, end, .. } => (start, end),
            };
            let m = match t.prim {
                TrackPrim::Arc { mid, .. } => kpt(mid.x.into(), mid.y.into()),
                _ => (kpt(a.x.into(), a.y.into()) + kpt(b.x.into(), b.y.into())) * 0.5,
            };
            // the wire whose written tracks hold the item's middle (the tidy merges collinear
            // tracks and splits at joins, so the middle stays on one of them)
            let on = |pts: &[Vec2]| pts.windows(2).map(|x| seg_dist(m, x[0], x[1])).fold(f64::INFINITY, f64::min);
            let mut best: Option<(f64, WireId)> = None;
            for &w in ws {
                for (l, pts) in &src.wires[&w].segs {
                    let d = on(pts);
                    if *l == t.layer && best.is_none_or(|b| d < b.0) {
                        best = Some((d, w));
                    }
                }
            }
            // the item's own wire label first (the tidy keeps one label when it merges collinear
            // tracks, so the middle can lie on a neighbour's part), else the geometry
            let best = t.wire.filter(|w| src.wires.get(w).is_some_and(|s| s.conn == conn)).map(|w| (src.wires[&w].segs.iter().filter(|x| x.0 == t.layer).map(|x| on(&x.1)).fold(f64::INFINITY, f64::min), w)).or(best.filter(|b| b.0 <= (0.5 * t.width as f64).max(5_000.0)));
            // its run: the one on that layer nearest to the middle
            let run_of = |w: WireId| src.wires[&w].runs.iter().enumerate().filter(|(_, x)| x.0 == t.layer).map(|(r, x)| (on(&x.1), r)).min_by(|a, b| a.0.total_cmp(&b.0)).map(|x| x.1);
            if let Some((d, w)) = best {
                let s = &src.wires[&w];
                let ev = src.hist.ev.get(&w).map_or(&[][..], |v| v.as_slice());
                let Some(r) = run_of(w) else {
                    // the wire's copper on a layer none of its runs is on: the lead of a continued
                    // dangling end (exist-term, `Drawer::finish_wire`) from the hand-started track
                    // to the wire's start or its lead via
                    let pass = ev.first().and_then(|e| e["pass"].as_str()).unwrap_or("draw_main");
                    return Some(json!({"source": "wire lead", "conn": conn, "wire": w, "pass": pass, "w_mm": mm(t.width as f64), "how": "the lead of a continued dangling end (exist-term): it joins the hand-started track along its direction, up to the wire's start or its lead via"}));
                };
                let mut o = json!({"source": "wire run", "conn": conn, "wire": w, "run": r, "run_src": s.runs[r].2, "w_mm": mm(t.width as f64), "nominal_w_mm": mm(s.w), "pass": last_pass(ev, r, false), "off_run_mm": mm(d)});
                if (t.width as f64) < s.w - 500.0 {
                    o["necked"] = json!(true);
                }
                return Some(o);
            }
        }
    }
    if let Some(d) = src.stubs.get(&conn) {
        return Some(json!({"source": "plane stub", "conn": conn, "pass": "plane_stubs", "decision": d}));
    }
    if src.pairs.contains(&conn) {
        return Some(json!({"source": "diff pair", "conn": conn, "pass": "diff_pairs"}));
    }
    None
}

/// The trace of a result: per output item its origin (`items` and `item_conn` after the tidy and
/// the stitching; `after` = what those steps changed), per wire its runs, vias, history and
/// trigger. Items without an origin get `{"source": "unknown"}` and are listed in `unknown`.
pub fn json(src: &Src, items: &[Item], item_conn: &[usize], after: &After) -> Value {
    let mut by_conn: BTreeMap<usize, Vec<WireId>> = BTreeMap::new();
    for (&w, s) in &src.wires {
        by_conn.entry(s.conn).or_default().push(w);
    }
    let mut unknown = Vec::new();
    let out: Vec<Value> = items
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let c = item_conn.get(i).copied().unwrap_or(usize::MAX);
            let mut o = origin(src, &by_conn, it, c).unwrap_or_else(|| {
                unknown.push(i);
                json!({"source": "unknown", "conn": c})
            });
            if after.tidy_changed.get(i).copied().unwrap_or(false) {
                o["tidy"] = json!("changed by the tidy (merged, split or joined; [output] cleanup_safe)");
                if let Some(k) = replaced_on(&after.replaced, it) {
                    o["replaced_kept"] = json!(k);
                }
            }
            if after.edge_trim.get(i).copied().unwrap_or(false) {
                o["edge_trim"] = json!("end moved off the pad centre for the board-edge clearance");
            }
            // redrawn by the pairs' realisation (D7): a pair track or via, its wire = the plan's band
            // (one wire as wide as the pair), so its width is not a neck of that band
            if src.pairs.contains(&c) && matches!(o["source"].as_str(), Some("wire run" | "wire via")) {
                o["band_pass"] = o["pass"].take();
                o["source"] = json!("diff pair");
                o["pass"] = json!("diff_pairs");
                if let Some(m) = o.as_object_mut() {
                    m.remove("necked");
                    if let Some(w) = m.remove("nominal_w_mm") {
                        m.insert("band_w_mm".into(), w);
                    }
                }
            }
            // a diff pair's connection (coupled, or two singles): the decision and its prices
            if let Some(p) = src.pair_why.get(&c) {
                o["pair"] = json!(p);
            }
            o
        })
        .collect();
    let wires: serde_json::Map<String, Value> = src
        .wires
        .iter()
        .map(|(w, s)| {
            let v = json!({
                "conn": s.conn, "net": s.net, "w_mm": mm(s.w),
                "runs": s.runs.iter().map(|(l, pts, how)| json!({"layer": l, "src": how, "from": pts.first().map(|p| pt(*p)), "to": pts.last().map(|p| pt(*p))})).collect::<Vec<_>>(),
                "vias": s.vias.iter().map(|(p, d, how)| json!({"at": pt(*p), "d_mm": mm(*d as f64), "how": how})).collect::<Vec<_>>(),
                "history": src.hist.ev.get(w).cloned().unwrap_or_default(),
                "trigger": s.trigger,
                "necks": s.necks,
            });
            (w.to_string(), v)
        })
        .collect();
    json!({
        "format": FORMAT, "version": VERSION, "row": src.row,
        "passes": src.hist.passes,
        "items": out, "unknown": unknown, "wires": wires,
        "stubs": src.stubs.iter().map(|(c, d)| (c.to_string(), d.clone())).collect::<serde_json::Map<_, _>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wo(pts: Vec<Vec2>, vias: Vec<Vec2>) -> WireOut {
        WireOut {
            wire: 0,
            ok: true,
            reason: String::new(),
            items: Vec::new(),
            runs: vec![(0, pts)],
            vias: vias.into_iter().map(|p| (p, crate::vias::ViaSize { d: 600_000, drill: 300_000 })).collect(),
            length_nm: 0.0,
            handles: Vec::new(),
            necks: Vec::new(),
            viol: Vec::new(),
            run_src: Vec::new(),
            lead_nm: 0.0,
        }
    }

    /// The history has one event per pass that created, changed or removed a wire, with how far
    /// a via moved, and none for a pass that left it as it was.
    #[test]
    fn history_records_each_changing_pass_once_with_the_via_move() {
        let p = |x: f64, y: f64| Vec2 { x: x * MM, y: y * MM };
        let mut h = History::default();
        let mut d = BTreeMap::new();
        d.insert(3, wo(vec![p(0.0, 0.0), p(1.0, 0.0)], vec![p(1.0, 0.0)]));
        h.mark("draw_main", &d);
        h.mark("straighten", &d);
        d.insert(3, wo(vec![p(0.0, 0.0), p(1.5, 0.0)], vec![p(1.5, 0.0)]));
        h.note(3, json!({"fused_onto_wire": 7}));
        h.mark("fuse", &d);
        d.clear();
        h.mark("polish", &d);
        let ev = &h.ev[&3];
        let what: Vec<&str> = ev.iter().map(|e| e["what"].as_str().unwrap()).collect();
        assert_eq!(what, ["created", "changed", "removed"]);
        assert_eq!(ev[1]["pass"], "fuse");
        assert_eq!(ev[1]["vias_moved"][0]["d_mm"], 0.5);
        assert_eq!(ev[1]["notes"][0]["fused_onto_wire"], 7);
        assert_eq!(last_pass(ev, 0, true).as_deref(), Some("fuse"));
    }

    /// A track the pairs' realisation redrew (0.16 mm, labelled with the plan's 0.55 mm band wire)
    /// is a diff pair origin with the band's width and the pair decision, never a neck of the band.
    #[test]
    fn a_realised_pair_track_is_a_diff_pair_origin_not_a_neck_of_its_band() {
        let run = vec![Vec2 { x: 0.0, y: 0.0 }, Vec2 { x: 0.0, y: -10e6 }];
        let ws = WireSrc { conn: 3, net: 1, w: 550_000.0, runs: vec![(0, run.clone(), "erbs octilinear".into())], necks: vec![], segs: vec![(0, run)], vias: vec![], trigger: json!({}) };
        let mut src = Src { wires: BTreeMap::from([(5, ws)]), ..Src::default() };
        let it = Item::Track(crate::model::TrackItem { net: 1, layer: 0, width: 160_000, prim: TrackPrim::Seg { a: crate::geom::quant::IVec2 { x: 0, y: 0 }, b: crate::geom::quant::IVec2 { x: 0, y: 10_000_000 } }, group: None, wire: Some(5) });
        let one = |src: &Src| json(src, std::slice::from_ref(&it), &[3], &After::default())["items"][0].clone();
        assert_eq!(one(&src)["necked"], true, "without the pair: a neck of the wire");
        src.pairs.insert(3);
        src.pair_why.insert(3, "P: coupled".into());
        let o = one(&src);
        assert_eq!((o["source"].as_str(), o["band_w_mm"].as_f64(), o["pair"].as_str()), (Some("diff pair"), Some(0.55), Some("P: coupled")), "{o}");
        assert!(o.get("necked").is_none() && o.get("nominal_w_mm").is_none(), "{o}");
    }
}
