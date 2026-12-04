//! The `route()` entry of the topological core (two or more signal layers): plane stubs placed once
//! on the static board, then `[optimize] runs` seeded runs of whole-route cycles (`route_round`):
//! decomposition (diff pairs planned as one wire) -> projection (`board`) -> P2 initial routing
//! (`init`, net trees, widest first) -> P3 layer assignment (`layers`, Polubasov, capacity
//! refinement) -> crossing rules and P4 negotiated rip-up and reroute (optional moves) -> drawing
//! (`draw`: vias, then wires; feedback redraw; never drop) -> fuse, octilinear polish
//! -> diff pair realisation -> `RouteResult`. The decomposition and the projection depend only on
//! the fixed items: built once per call ([`Fixed`], shopping list 4.2) and read by every cycle.
//! Each cycle's result is pour-stitched and offered to the run's archive; the drawing feeds back
//! into the next cycle. `[run] stop_after = "plan"` ends a run after the plan of its first cycle.
//!
//! Every connection ends in one of three states, none of them silent:
//! * routed: copper emitted, checked by the [`Checker`] against the board and all earlier copper;
//! * routed with violations (M-B1 never drop, `[optimize] allow_violations`, the default): a
//!   crossing that cannot be layered, a via without a legal site, a drawing the checker rejects or
//!   a branch that meets its trunk on another layer is drawn anyway on its least violating
//!   geometry; every rule it breaks is priced by the `violation` factor and reported with place,
//!   type and cause (`RouteResult::violations`). With `allow_violations = false` these fail as
//!   below (the legal-only output);
//! * failed with a reason (P7 wording): no topological path, a plane pad without a via site, an
//!   unsupported terminal, a differential pair with `[diffpair] enabled = false` ("not in the rough
//!   version"), time limit.
//!
//! Boards with fewer than two signal layers report every connection failed with a reason.
//! Deterministic: no randomness besides the seeded P3 local search and the seeded fluctuation of
//! the factor weights per cycle, Vec + index ids throughout.
//!
//! Complexity: dominated by P2 (one A* per connection over the gap graph, capped by
//! `max_expansions`) and P3 (reductions linear in the domain graph, local search on the rest).

use super::archive::{table_text, Archive, Criteria, Objective, Variant};
use super::board::{self, BuildOpts};
use super::descent::{descend_labels, descend_topo};
use super::moves::{Labels, Tally, Topo};
use super::diffpair::{self, Pairs};
use super::draw::{self, plan, Drawer, Plan, WireOut};
use super::factors::{standard_factors, Event, Finding, Registry, Report, WireCtx};
use super::init::{Conn, InitWeights};
use super::pack::Packer;
use super::refine::CapModel;
use super::layers::{self, LayerParams};
use super::planes;
use super::state::{ObsId, State, VertId, VertKind, WireId, NO_OBS};
use super::tree;
use crate::check::Checker;
use crate::control::{CutStep, RunControl};
use crate::decompose::{decompose_with, TermKind, TermRef};
use crate::geom::dist::seg_foot;
use crate::geom::Vec2;
use crate::model::{BoardModel, Item, Options};
use crate::route::{kicad, term_out, unrouted, ConnReport, NetRouteReport, RouteResult};
use crate::vias::via_sizes;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;
#[path = "slots.rs"]
mod slots;
use self::slots::*;
#[path = "drawgate.rs"]
mod drawgate;
use self::drawgate::*;
#[path = "fixed.rs"]
mod fixed;
use self::fixed::*;
#[path = "plane_stage.rs"]
mod plane_stage;
use self::plane_stage::*;
#[path = "assemble.rs"]
mod assemble;
use self::assemble::*;
#[path = "runs.rs"]
mod runs;
use self::runs::*;
#[path = "limit_report.rs"]
mod limit_report;
pub(crate) use self::limit_report::*;
#[path = "loop_body.rs"]
mod loop_body;
use self::loop_body::*;
#[path = "loop_report.rs"]
mod loop_report;
use self::loop_report::*;
#[path = "round_report.rs"]
mod round_report;
use self::round_report::*;
#[path = "draw_steps.rs"]
mod draw_steps;
use self::draw_steps::*;

#[path = "plan_phase.rs"]
mod plan_phase;
use self::plan_phase::*;

#[path = "draw_phase.rs"]
mod draw_phase;
use self::draw_phase::*;

const MM: f64 = 1e6;

/// Failure reason of a differential pair (counted separately in the gate).
pub const DIFF_PAIR: &str = "diff pair: not in the rough version";

/// Nets that are halves of a differential pair (D7): the pairs the plugin put into the model
/// (`rules.diff_pairs`, KiCad's `MatchDpSuffix` on the full net name in `toporlib.diffpair`, the one
/// definition). O(P log P).
pub fn diff_pair_nets(model: &BoardModel) -> BTreeSet<i32> {
    model.rules.diff_pairs.iter().filter(|p| p.p != p.n).flat_map(|p| [p.p, p.n]).collect()
}

/// forced-draw (docs/dev/design/forced-draw.md): the never-drop pass's octilinear count, so a
/// forced run's free-angle stretch is never silent: `None` when the octilinear style is off or
/// nothing was drawn by force.
fn forced_free_line(octi_on: bool, s: &draw::DrawStats) -> Option<String> {
    let runs = s.forced_relaxed + s.forced_funnel + s.forced_attempt;
    (octi_on && runs > 0).then(|| {
        format!(
            "never drop, octilinear: {} of {runs} forced runs drawn in their octilinear form; {} forced runs keep {} free-angle stretches ({:.1} mm), where the octilinear form costs more violation price or there is none (a layer change for them is the plan's decision)",
            s.forced_octi, s.forced_free_runs, s.forced_free_stretches, s.forced_free_mm
        )
    })
}

/// neck-regrow r6 ([`draw::Drawer`]'s `monotone_necks`): the drawings whose end necks had to be
/// joined into one neck over the whole wire (never wider again after a neck), so the join is not
/// silent; `None` when none. Counts every drawing of the round (trial redraws too).
fn mono_line(s: &draw::DrawStats) -> Option<String> {
    (s.mono_wires > 0).then(|| {
        let stubs = if s.mono_stubs > 0 { format!("; {} narrowed pad-end stubs moved out of KiCad's in-pad delete (the trace keeps its pad-centre end)", s.mono_stubs) } else { String::new() };
        format!(
            "neck profile (never wider again after a neck): {} wire drawings that would widen again after a neck (necks at both ends, or a neck in mid-run) were narrowed on to one end, one neck stretch per wire ({:.2} mm narrowed){stubs}",
            s.mono_wires, s.mono_mm
        )
    })
}

/// first-draw-45 r9 forensics (`TOPO_FREEDBG`, copper-neutral): the free-angle segments (not at
/// 0/45/90 degrees) of every drawn wire after the step `stage` of the drawing, one stderr line
/// each (mm, KiCad frame), so a segment of the final copper can be traced to the step that wrote
/// it (the r9 forensics script). Read only.
fn free_snap(stage: &str, drawn: &BTreeMap<WireId, WireOut>, st: &State) {
    if !crate::dbg::on("TOPO_FREEDBG") {
        return;
    }
    eprintln!("FREESTAGE {stage}");
    for (w, wo) in drawn {
        for (layer, pts) in &wo.runs {
            for s in pts.windows(2) {
                if (s[1] - s[0]).len() >= 1_000.0 && super::octi::octi_dir(s[1] - s[0]).is_none() {
                    eprintln!("FREESNAP {stage} w{w} net {} L{layer} {:.6} {:.6} {:.6} {:.6}", st.wires[*w].net, s[0].x / MM, -s[0].y / MM, s[1].x / MM, -s[1].y / MM);
                }
            }
        }
    }
}

/// The round line's text for a decider `(name, delta)` of [`archive::Objective::decider`].
fn round_delta((name, d): (&str, f64)) -> String {
    match name {
        "length" => format!("length {:+.3} m", d / 1000.0),
        "score" => format!("weighted score {d:+.1} mm"),
        "necking" => format!("necking {d:+.1} mm-eq"),
        "area" => format!("area {d:+.1} mm²"),
        _ => format!("{name} {d:+.0}"),
    }
}

/// pick-necks (user 2026-11-27): the necking of drawn copper, measured on the items as written.
/// Returns `(mm2, vias)`: `mm2` = sum over the tracks of `(w_full - w_drawn) x length` in mm2 (each
/// segment or arc at its own width, so a taper counts every step at its own width; a track at or
/// above its full width counts 0), `vias` = the vias smaller than the full via of their net.
/// `full_w(ci, net)` / `full_via(ci, net)` give the full width / via diameter (nm) of the item's
/// connection and net (a diff pair's rule width and pair via for its two nets). O(items).
pub(crate) fn drawn_necking(items: &[Item], item_conn: &[usize], full_w: &dyn Fn(usize, i32) -> i64, full_via: &dyn Fn(usize, i32) -> i64) -> (f64, usize) {
    let (mut mm2, mut vias) = (0.0, 0usize);
    for (it, &ci) in items.iter().zip(item_conn) {
        match it {
            Item::Track(t) => {
                let red = full_w(ci, t.net) - t.width;
                if red > 0 {
                    mm2 += red as f64 / MM * track_len_nm(&t.prim) / MM;
                }
            }
            Item::Via(v) => {
                if v.d < full_via(ci, v.net) {
                    vias += 1;
                }
            }
        }
    }
    (mm2, vias)
}

/// The necking term of the pick value, mm equivalent: `[optimize] neck_mm_per_mm2` x `mm2` +
/// `neck_via_mm` x `vias` (negative options count 0). O(1).
pub(crate) fn necking_mm_eq(mm2: f64, vias: usize, opts: &Options) -> f64 {
    opts.neck_mm_per_mm2.max(0.0) * mm2 + opts.neck_via_mm.max(0.0) * vias as f64
}

/// Length (nm) of a drawn track primitive: the chord of a segment, the arc length of an arc
/// (through its three points; the chord when they are collinear). O(1).
pub(crate) fn track_len_nm(p: &crate::geom::quant::TrackPrim) -> f64 {
    use crate::geom::quant::TrackPrim;
    match *p {
        TrackPrim::Seg { a, b } => ((b.x - a.x) as f64).hypot((b.y - a.y) as f64),
        TrackPrim::Arc { start, mid, end } => {
            let chord = ((end.x - start.x) as f64).hypot((end.y - start.y) as f64);
            let Some(c) = crate::geom::quant::calc_arc_center(start, mid, end) else { return chord };
            let ang = |q: crate::geom::quant::IVec2| ((q.y - c.y) as f64).atan2((q.x - c.x) as f64);
            let r = ((start.x - c.x) as f64).hypot((start.y - c.y) as f64);
            let tau = std::f64::consts::TAU;
            let (dm, de) = ((ang(mid) - ang(start)).rem_euclid(tau), (ang(end) - ang(start)).rem_euclid(tau));
            let sweep = if dm < de { de } else { tau - de };
            r * sweep
        }
    }
}

/// Record the drawn wire `wo` as the outcome of connection `ci`.
/// neck-regrow: a neck to `to` (nm) over `neck_len` of a wire of nominal width `w` and drawn
/// length `wire_len` is a whole-wire neck of a supply net when it spans the wire (within 1 um) and
/// the wire is wider than the board's default width `dflt_w` (lead 2026-11-26: such necks get a
/// warning of their own; POWER-NECK-MONOTONE will care about the direction from the source).
pub(crate) fn whole_supply_neck(w: f64, to: f64, neck_len: f64, wire_len: f64, dflt_w: f64) -> bool {
    to < w - 0.5 && neck_len >= wire_len - 1_000.0 && w > dflt_w + 0.5
}

/// draw-loss-shorts r5 (lead 2026-11-27: report per net which vias shrink and why): the vias of
/// the drawn wires smaller than their net's class via ([`crate::vias::via_sizes`]'s first), per
/// net and reason ([`draw::Drawer::shrink_why`]), as one warning line; `None` without such a via.
/// O(vias).
fn shrunk_vias_line(model: &BoardModel, opts: &Options, dr: &draw::Drawer, drawn: &BTreeMap<WireId, WireOut>, placed: &BTreeMap<WireId, Vec<(usize, Vec2, crate::vias::ViaSize)>>) -> Option<String> {
    let mut per: BTreeMap<(String, i64, i64, &'static str), usize> = BTreeMap::new();
    let mut n = 0usize;
    for &w in drawn.keys() {
        let net = dr.st.wires[w].net;
        let class = crate::vias::via_sizes(&model.rules, net, opts)[0];
        for (i, &(_, _, sz)) in placed.get(&w).map_or(&[][..], |v| &v[..]).iter().enumerate() {
            if sz.d <= 0 || sz.d >= class.d {
                continue;
            }
            n += 1;
            let why = dr.shrink_why.get(&(w, i)).copied().unwrap_or(draw::SHRINK_OTHER);
            let name = model.net_name(net).map_or(net.to_string(), String::from);
            *per.entry((name, class.d, sz.d, why)).or_insert(0) += 1;
        }
    }
    (n > 0).then(|| shrunk_text(n, &per))
}

/// The text of [`shrunk_vias_line`]: `n` vias, per (net, class diameter, diameter, reason) their
/// count. O(entries).
fn shrunk_text(n: usize, per: &BTreeMap<(String, i64, i64, &'static str), usize>) -> String {
    let nets: BTreeSet<&String> = per.keys().map(|k| &k.0).collect();
    let items: Vec<String> = per.iter().map(|((net, dc, d, why), c)| format!("{net} {:.2}->{:.2} mm x{c} ({why})", *dc as f64 / 1e6, *d as f64 / 1e6)).collect();
    format!("vias smaller than the net class via ([drawing] via_size_room, via_search_room, via_shrink_price): {n} on {} nets: {}", nets.len(), items.join("; "))
}

/// `octi`: the octilinear style is on; every stretch not at 0/45/90 degrees and every acute bend
/// of the drawn runs is an event (`any_angle`, `acute_bend`, M-45) next to the necked stretches.
/// RB-1: a connection's events of an earlier settle go first (one alive wire per connection: a
/// re-settle replaces them, never adds a second copy).
#[allow(clippy::too_many_arguments)]
fn settle(octi: bool, out: &mut [Outcome], necking: &mut Vec<(usize, Event)>, ci: usize, w: WireId, wo: &WireOut, b: &board::Board, st: &State, dflt_w: f64) {
    necking.retain(|(c, _)| *c != ci);
    let o = &mut out[ci];
    o.routed = true;
    o.reason.clear();
    o.kind = FailKind::Other;
    o.length_nm = wo.length_nm;
    o.layers = wo.runs.iter().map(|(l, _)| b.signal_layers[*l]).collect();
    o.layers.dedup();
    o.vias = wo.vias.clone();
    o.items = wo.items.clone();
    o.neck_nm = wo.necks.iter().map(|n| n.2).sum();
    o.neck_n = wo.necks.len();
    o.neck_w = wo.necks.iter().map(|n| n.1).fold(None, |a: Option<f64>, x| Some(a.map_or(x, |y| y.min(x))));
    o.viol = wo.viol.clone();
    o.runs = wo.runs.iter().map(|(l, p)| (b.signal_layers[*l], p.clone())).collect();
    let pad = |ob: ObsId| if ob == super::state::NO_OBS { usize::MAX } else { b.pad_of.get(ob).copied().unwrap_or(usize::MAX) };
    o.ends = (pad(st.wires[w].pa), pad(st.wires[w].pb));
    for n in &wo.necks {
        // neck-regrow: a neck over the whole wire (both ends needed it, joined) of a wire wider
        // than the board's default width (a supply net) is named apart in the warning. r6: a
        // neck over several runs (vias) is one stretch (`Drawer::monotone_necks`).
        let supply = whole_supply_neck(st.wires[w].w, n.1, n.2, wo.length_nm, dflt_w);
        necking.push((ci, Event::Necking { wire: w, from_nm: st.wires[w].w, to_nm: n.1, mm: n.2 / MM, whole_supply: supply }));
    }
    if octi {
        for (_, pts) in &wo.runs {
            let (any, acute) = super::octi::breaks(pts);
            for (at, deg, len) in any {
                necking.push((ci, Event::AnyAngle { wire: w, at, deg, mm: len / MM }));
            }
            for (at, interior_deg) in acute {
                necking.push((ci, Event::AcuteBend { wire: w, at, interior_deg }));
            }
        }
    }
}

/// loop-local (docs/dev/design/loop-local.md): the TopoR loop's deterministic work counters,
/// summed over the run and read per cycle ([`super::optimise::CycleStats`]).
#[derive(Default)]
struct LoopCtr {
    layer_global: std::cell::Cell<usize>,
    measure_global: std::cell::Cell<usize>,
    layer_local: std::cell::Cell<usize>,
    local_free: std::cell::Cell<usize>,
    local_model: std::cell::Cell<usize>,
    /// Wires a local move changed besides its own (trunk turns, wires that died).
    local_changed: std::cell::Cell<usize>,
    /// `TOPO_LOCALCHECK` (debug): partner links of the local layerings that point nowhere.
    local_faults: std::cell::Cell<usize>,
    /// `TOPO_LOCALCHECK`: the held-held crossings the local layerings leave unpriced
    /// ([`layers::unpriced_crossings`]; 0 when the judge is exact).
    local_unpriced: std::cell::Cell<usize>,
    /// `TOPO_LOCALCHECK`: the held events whose crossing partner the move killed
    /// ([`layers::stale_held_events`]; 0 when the judge is exact).
    local_stale: std::cell::Cell<usize>,
}

impl LoopCtr {
    fn add(c: &std::cell::Cell<usize>, n: usize) {
        c.set(c.get() + n);
    }
}

/// RB-7: the kind of a failed connection's reason, as data: control flow reads this, never the
/// reason's words.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum FailKind {
    /// Routed, or a failure nothing tells apart (plan, via site, pads, diff pair, Accept, ...).
    #[default]
    Other,
    /// Its drawing found no legal geometry (a `drawing:` reason): never drop draws it by force.
    Drawing,
    /// The time limit cut the drawing before it ([`DRAW_CUT`]): the limit report counts them.
    DrawCut,
}

/// What happened to one connection.
#[derive(Clone, Debug, Default)]
struct Outcome {
    routed: bool,
    reason: String,
    /// What kind of failure `reason` is (RB-7).
    kind: FailKind,
    items: Vec<Item>,
    vias: Vec<(Vec2, crate::vias::ViaSize)>,
    layers: Vec<u32>,
    length_nm: f64,
    stub_nm: f64,
    /// Necked pad exits: total length (nm) and the narrowest width (nm).
    neck_nm: f64,
    neck_w: Option<f64>,
    /// Necked stretches (TopoR's shrinkages).
    neck_n: usize,
    /// Straight pad-to-pad distance (nm), the detour reference.
    ghost_nm: f64,
    /// Rules its written copper breaks (M-B1 never drop); empty for a legal connection.
    viol: Vec<draw::Viol>,
    /// The drawn centre line per run `(layer id, polyline)` and the model pads at the wire's two
    /// ends (`usize::MAX`: no pad), for the D7 pair realisation.
    runs: Vec<(u32, Vec<Vec2>)>,
    ends: (usize, usize),
    /// D7: statistics of a realised pair connection (on the P connection) and the pair factors'
    /// events (priced in the result's penalty).
    dp: Option<diffpair::ConnStats>,
    dp_events: Vec<Event>,
    /// Why its drawing found no legal geometry (the failed attempt's reason), for the report.
    cause: String,
}

/// RB-1: a settled connection fails after all (a lost tree branch): its necking and angle events
/// go with its copper.
fn unsettle(out: &mut [Outcome], necking: &mut Vec<(usize, Event)>, ci: usize, why: &str) {
    necking.retain(|(c, _)| *c != ci);
    out[ci].routed = false;
    fail_as(out, ci, FailKind::Drawing, why);
}

fn fail(o: &mut [Outcome], i: usize, reason: impl Into<String>) {
    fail_as(o, i, FailKind::Other, reason);
}

/// [`fail`] with the kind of its reason (RB-7); the first reason stays, its kind with it.
fn fail_as(o: &mut [Outcome], i: usize, kind: FailKind, reason: impl Into<String>) {
    if !o[i].routed && !o[i].reason.is_empty() {
        return;
    }
    o[i].routed = false;
    o[i].reason = reason.into();
    o[i].kind = kind;
}

/// Route `model` with the topological core (see the module doc).
///
/// Iterations like TopoR (M-B0, [`super::schedule`]): `[optimize] runs` independent seeded runs
/// (in parallel on the engine's thread pool), each a sequence of whole-route cycles with a
/// fluctuation width that narrows and reheats, until its routes are stable (headless: then it
/// ends) or the user's OK / Cancel, the safety cap `topo_rounds` or the emergency stop
/// `wall_clock_s`. The best result by the objective over all runs is returned.
///
/// Reproducible: every stop that changes the result is a work cap or the stable test, which
/// count cycles, never time. The time budget (`wall_clock_s`) is only an emergency stop; when
/// it fires the result says so in a warning ([`TIME_HIT`]), because then it depends on the
/// machine's speed and load. The user's OK after "Routes stable" ends a run on purpose.
/// `post` runs on the result before its run time and limit report are taken (the caller's
/// finishing of the copper, `route::route_with`: ignored pads, edge trims, the Cleanup-safe tidy),
/// so a wait of the drawing counts to the copper handed back.
pub fn route_topo(model: &BoardModel, opts: &Options, ctl: &RunControl, post: &mut dyn FnMut(&mut RouteResult)) -> RouteResult {
    super::prof::begin();
    let t0 = Instant::now();
    // tw4 T3 (user 2026-11-18): with `[search] dangling_lead_choice` the `dangling_turn` factor
    // defaults to `DANGLING_TURN_WITH_CHOICE` (a weight the user sets wins).
    let with_turn;
    let opts = match super::factors::with_lead_choice_turn(opts) {
        Some(o) => {
            with_turn = o;
            &with_turn
        }
        None => opts,
    };
    let n = opts.runs.max(1);
    let obj = Objective::from_options(&opts.objective, opts.mm_per_via, &opts.pick).with_best_penalty(opts.best_penalty);
    ctl.update("setup", 0, 0, 0, 0, 0.0);
    ctl.with_progress(|p| {
        p.runs = n as u32;
        p.rounds = opts.topo_rounds.max(1) as u32;
        // the run's weights (header hints), not the last written criteria's
        p.error_weights = super::archive::kind_extra(opts).map(|x| x + 1.0);
    });
    ctl.stage(1, opts.topo_rounds.max(1) as u32, "plane stubs (pads of plane nets onto their pour)");
    ctl.limit.init(opts.wall_clock_s); // live limit (control::TimeLimit): the caller may change it during the run
    ctl.limit.set_hard(opts.timeout_mode == "hard");
    // F3 `[run] timeout_overrun_s` (the engine's own wall-clock limit; the plugin's CPU clock
    // hardens the limit itself, RouteJob.harden): past the limit by this much, the soft limit acts
    // as the hard one. "auto" (the engine's default, user 2026-11-13) = `wall_clock_s`.
    ctl.limit.set_overrun_cap(if opts.timeout_mode == "hard" { 0.0 } else { opts.overrun_cap_s() });
    // `[run] limit_grace_s`: how long the TopoR loop step may run on past the soft limit;
    // `[run] drawing_grace_s`: how long the drawing's optional passes may (soft limit only).
    ctl.limit.set_grace(opts.limit_grace_s);
    ctl.limit.set_draw_grace(if opts.timeout_mode == "hard" { -1.0 } else { opts.drawing_grace_s });
    // pour-pad-join (fail fast): a board whose every connection in scope is already made (KiCad's
    // connectivity: pads, tracks, vias, the pours' fill) has nothing to route. End here, before the
    // plane stubs and the projection (minutes on a large board) and before any TopoR loop: the
    // dialog's loop has no cycle cap and no stop at "Routes stable", so an empty plan spun through
    // empty cycles until the time limit (40 075 cycles per run in 20 s on a complete small board).
    // The plane stubs come from the decomposition's connections (none here); the pours' stitching
    // (classes 2-4: dropped islands, thin necks, `[planes] stitch_area`) works on the pours as
    // given, so it runs here as it runs on the picked result of a full route (same call, no
    // routed copper): with its vias the call hands them back (stop reason `stitch_only`), the
    // NOTHING_TO_ROUTE end is only for a call that adds nothing at all.
    let routable: Vec<u32> = model.layers.iter().filter(|l| l.routable).map(|l| l.id).collect();
    if crate::decompose::decompose(model, opts, &routable).connections.is_empty() {
        let mut r = unrouted(model, opts, NOTHING_TO_ROUTE);
        r.stop_reason = "nothing_to_route".into();
        r.converged = true;
        if opts.stitch_islands {
            stitch_regions_on(model, opts, &mut r, &|| ctl.is_cancelled());
        }
        if !r.items.is_empty() {
            r.warnings[0] = STITCH_ONLY.into();
            r.stop_reason = "stitch_only".into();
        }
        post(&mut r);
        r.runtime_s = t0.elapsed().as_secs_f64();
        r.limit = limit_report(ctl, opts, &mut r);
        return r;
    }
    let t_stubs = Instant::now();
    let stubs = place_plane_stubs(model, opts, ctl);
    if crate::dbg::on("TOPO_TIMES") {
        eprintln!("[topo call] plane stubs: {:.3} s", t_stubs.elapsed().as_secs_f64());
    }
    ctl.stage(1, opts.topo_rounds.max(1) as u32, "projection of the board");
    super::prof::mark("stubs");
    let t_fx = Instant::now();
    // Cancel / OK during the projection (cancel-fix): the projection's own stop points see it.
    let fx = crate::control::with_cancel_of(ctl, || Fixed::build(model, opts, &stubs));
    if crate::dbg::on("TOPO_TIMES") {
        eprintln!("[topo call] projection built once (decomposition, triangulation, cut room): {:.3} s", t_fx.elapsed().as_secs_f64());
    }
    super::prof::mark("projection built once");
    let mut coord = Coord::new(ctl, n, obj, opts.draw_candidates);
    // stable_gain_pct = 0: no gain is below 0 %, so the table is never stable
    let window = if opts.stable_gain_pct <= 0.0 { usize::MAX } else { opts.loop_stable_window.max(1) };
    coord = coord.with_table(super::table::SharedTable::new(n, opts.variants, obj, window).with_lag(opts.table_lag));
    let (mut outs, skipped) = run_all(model, opts, ctl, &coord, &stubs, &fx, n);
    if ctl.is_discarded() {
        return discarded(model, opts, t0);
    }
    if outs.is_empty() {
        // M2.TL (fail fast): Cancel / OK before any run kept a plan: nothing to draw, said loudly
        // (never a quiet empty result). Without a Cancel this cannot happen (the first run to begin
        // always keeps its initial plan); never a panic.
        let why = if ctl.is_cancelled() {
            format!("{NOTHING_TO_DRAW}: Accept came before the initial routing of any run had ended, so no plan was kept and no copper is written ({})", skipped.iter().map(|(k, w)| format!("run {}: {w}", k + 1)).collect::<Vec<_>>().join("; "))
        } else {
            format!("{NOTHING_TO_DRAW}: no run of the call kept a plan ({})", skipped.iter().map(|(k, w)| format!("run {}: {w}", k + 1)).collect::<Vec<_>>().join("; "))
        };
        return nothing_to_draw(model, opts, ctl, &why, t0, &mut *post);
    }
    // The best run: fewest errors, then the objective, then shrinkages; ties: the lower run.
    let mut pick = 0;
    for k in 1..outs.len() {
        if obj.better(&outs[k].crit, &outs[pick].crit) {
            pick = k;
        }
    }
    // TW3: the four bests of the one variant table, drawn: compared at 100 % drawn by the same
    // roles ([`super::archive::bests`] on the drawn criteria); `[optimize] pick` names the one that
    // goes to KiCad ("best" = the overall best, the pick above).
    let (bests_json, bests_line, role_result) = four_bests(&outs, &obj, &opts.pick);
    if let Some((k, _)) = role_result.as_ref() {
        pick = *k;
    }
    let lines: Vec<String> = outs.iter().map(|o| o.line.clone()).collect();
    let cycle_lines: Vec<String> = outs.iter().map(|o| o.cycles_line.clone()).collect();
    // OK vs Cancel = what the first stop request was, at the press ([`RunControl::request_stop`]):
    // not whether the runs in `outs` (since draw once: the drawn run only) are stable at the end.
    let ok_stop = ctl.ok_at_stable();
    // "stable" as a stop reason = every run ENDED because its routes were stable; a dialog run that
    // went on past stable to the cycle cap ends at the cap (stop_reason "round cap").
    let stable_stop_all = outs.iter().all(|o| o.stable_stop);
    // TW3 D2 (R1 verify r2): read before the pick is taken out of `outs` below
    let relay_stop_any = outs.iter().any(|o| o.relay_stop);
    let cancel = ctl.is_cancelled();
    let time_hit = outs.iter().any(|o| o.time_hit);
    // verify-sl3 F1: the limit (acting as hard) cut the drawing of the picked run's plan: its board
    // is drawn only in part, so the call is never "stable" then, even after an OK at Routes stable
    // (the user took the stable plan; the limit, not the OK, ended what is drawn of it).
    let (draw_cut, drawn_stable) = (outs[pick].draw_cut, outs[pick].stable);
    let ok_kept = ok_stop && !draw_cut;
    // time-limit-fix (user 2026-11-22: "Stopped: timeout_wall ... 2357.5 s ... limit 3600 s wall"):
    // the runs' TopoR loops ended at their own time share ([optimize] loop_time_share) and nothing
    // else did: the time limit was not what stopped the run, so the stop reason and the text say
    // the share (before, the share's stop was reported as the limit's "timeout").
    let share_stop = time_hit && !cancel && !draw_cut && outs.iter().filter(|o| o.time_hit).all(|o| o.share_stop);
    let share_end_s = outs.iter().filter(|o| o.share_stop).map(|o| o.loop_end_s).fold(0.0f64, f64::max);
    // the picked run's TopoR loop cycles
    let picked_cycles = outs[pick].loop_cycles;
    // Every cycle's variants were stitched before they were judged (pour pieces still cut off
    // count as errors), so the picked board is the one the progress showed.
    let pick_k = outs[pick].k;
    let mut best = match role_result {
        // CO-2: the role's drawn row has no variant table of its own (`Run::finish` adds it to the
        // run's pick): the run's table goes with it
        Some((_, mut r)) => {
            r.variants = std::mem::take(&mut outs[pick].result.variants);
            r.warnings.push(std::mem::take(&mut outs[pick].table_line));
            r
        }
        None => outs.swap_remove(pick).result,
    };
    best.warnings.extend(cycle_lines);
    if let Some(l) = bests_line {
        best.warnings.push(l);
    }
    if let Some(t) = coord.gate.table.as_ref() {
        let (rows, offers, _) = t.summary();
        let (restarts, new_row) = t.restart_stats();
        best.warnings.push(format!("TopoR variant table (one for all {n} runs, TW3; committed in cycle order): {offers} offers, {restarts} restarts ({new_row} led to a new row); {}", table_text(&rows, &obj)));
    }
    best.bests = bests_json;
    if n > 1 {
        let skipped_txt = if skipped.is_empty() {
            String::new()
        } else {
            format!("; without a result of their own: {}", skipped.iter().map(|(k, why)| format!("run {} ({why})", k + 1)).collect::<Vec<_>>().join(", "))
        };
        best.warnings.push(format!("best of {n} seeded runs ([optimize] runs): run {} picked; {}{skipped_txt}", pick_k + 1, lines.join("; ")));
    }
    best.stop_reason = if cancel {
        if ok_kept {
            "stable"
        } else if ok_stop {
            "timeout"
        } else {
            "cancel"
        }
    } else if share_stop {
        "loop_time_share"
    } else if time_hit || draw_cut {
        "timeout"
    } else if stable_stop_all {
        "stable"
    } else if relay_stop_any {
        // TW3 D2: a work cap like rounds, named for what ended it
        "re-lay budget"
    } else {
        "round cap"
    }
    .into();
    if opts.stop_after == "plan" {
        best.stop_reason = "stop_after plan".into();
    }
    best.timed_out = (time_hit || draw_cut) && !(cancel && ok_kept);
    best.converged = !best.timed_out;
    // stitch-vias classes 2-4, once on the picked result, before the hand-off (the plugin
    // refills the zones after it).
    if opts.stitch_islands {
        stitch_regions_on(model, opts, &mut best, &|| ctl.is_cancelled() && !ok_kept);
    }
    post(&mut best);
    best.runtime_s = t0.elapsed().as_secs_f64();
    if best.timed_out {
        let limit = ctl.limit.seconds().unwrap_or(opts.wall_clock_s);
        // Name the limit and its clock. The engine's own limit is the wall clock; a caller that counts
        // another clock (the plugin's [run] timeout_clock = cpu) reaches the limit itself and gives the engine
        // none (`wall_clock_s` 0), so the seconds `limit` are then wall seconds at the reach, not its limit.
        let why = if draw_cut && (ok_stop || drawn_stable && !cancel) {
            format!(
                "{}, but the time limit then cut the drawing of the stable plan: the board is drawn only in part (see the time limit line)",
                if ok_stop { "Accept came at Routes stable" } else { "the routes were stable" }
            )
        } else if cancel {
            "Accept stopped the run before its routes were stable".to_string()
        } else if share_stop {
            let at = ctl.limit.elapsed_s(); // the limit's own clock (optimizing time), as `limit`
            // timeout_scope = "all" only: the limit can still pass after the share, while the drawing
            // runs (soft: it is drawn to its end); with "optimizing" the clock stops at the drawing
            let after = if at >= limit {
                // soft: the drawing runs to its end; past [run] drawing_grace_s only its optional passes stop
                let what = if ctl.limit.draw_grace_hit() { "every wire was drawn, only its optional passes stopped at [run] drawing_grace_s (see the time limit wait line)" } else { "it cut nothing" };
                format!("the time limit of {limit:.0} s (wall clock) passed only after the loop, during the drawing: {what}")
            } else {
                format!("the time limit of {limit:.0} s (wall clock, optimizing time) was not reached, {:.0} s of it were left", limit - at)
            };
            format!(
                "the TopoR loop's own time share stopped it, not the time limit: [optimize] loop_time_share = {:.2} (below the default 1.0) lets the loop use at most that share of the time left when it began; the last loop ended at {share_end_s:.0} s, the optimizing at {at:.0} s; {after}",
                opts.loop_time_share.clamp(0.05, 1.0)
            )
        } else if ctl.limit.changed() {
            format!("the time limit of {limit:.0} s wall clock (changed during the run; [run] timeout_s = {:.0} s at this engine job's start) stopped the run before its routes were stable", opts.wall_clock_s)
        } else if opts.wall_clock_s <= 0.0 {
            format!("the caller's own time limit ([run] timeout_s on its clock, e.g. [run] timeout_clock = cpu; reached {limit:.0} s into the run, wall clock) stopped the run before its routes were stable")
        } else {
            format!("the wall-clock limit of {limit:.0} s for this engine job ([run] timeout_s, less the time the plugin used before the job) stopped the run before its routes were stable")
        };
        best.warnings.push(format!("{TIME_HIT} ({why})"));
    }
    best.limit = limit_report(ctl, opts, &mut best);
    // time-limit-fix: the result's own figures, not the classic engine's placeholders (1 and 1):
    // the engine's thread pool (the compute slots the runs share) and the picked run's cycles.
    best.threads_used = coord.gate.slots.st.lock().map_or(1, |g| g.n); // the gate's slots = route_threads() at its start
    best.iterations = u32::try_from(picked_cycles).unwrap_or(u32::MAX);
    best
}

/// TW3: the drawn rows of the four bests over all runs ([`RunOut::rows_drawn`]): their JSON for
/// `result.json` (`bests`), the report line, and when `pick` names a role other than the overall
/// best, the run index (into `outs`) and the result of the drawn row holding that role among the
/// drawn rows. The overall best is the objective's pick of the drawn variants (TopoR 6.3 manual pp.
/// 72-73: violations first, then length at `mm_per_via`). O(rows).
fn four_bests(outs: &[RunOut], obj: &Objective, pick: &str) -> (Vec<serde_json::Value>, Option<String>, Option<(usize, RouteResult)>) {
    use super::archive::{bests, Role};
    let rows: Vec<(usize, &Assigned, &Criteria, &RouteResult)> = outs.iter().enumerate().flat_map(|(i, o)| o.rows_drawn.iter().map(move |(a, c, r)| (i, a, c, r))).collect();
    if rows.is_empty() {
        return (Vec::new(), None, None);
    }
    let cs: Vec<&Criteria> = rows.iter().map(|r| r.2).collect();
    let db = bests(&cs, obj);
    let role = Role::of_pick(pick);
    let ri = Role::ALL.iter().position(|&r| r == role).expect("role");
    let applied = db[ri];
    let drawn_roles = |j: usize| -> Vec<&'static str> { Role::ALL.iter().zip(db).filter(|(_, b)| *b == Some(j)).map(|(r, _)| r.name()).collect() };
    let crit_json = |c: &Criteria| serde_json::json!({"errors": c.errors, "shorts": c.shorts, "open": c.open, "violations": c.violations, "vias": c.vias, "length_mm": (c.length_mm * 1e3).round() / 1e3, "shrinkages": c.shrinkages, "neck_mm2": (c.neck_mm2 * 1e3).round() / 1e3 + 0.0, "neck_vias": c.neck_vias, "necking": (c.necking * 1e3).round() / 1e3, "penalty": (c.penalty * 1e3).round() / 1e3});
    let json: Vec<serde_json::Value> = rows
        .iter()
        .enumerate()
        .map(|(j, (i, a, c, _))| {
            serde_json::json!({"roles": a.roles.iter().map(|r| r.name()).collect::<Vec<_>>(), "drawn_roles": drawn_roles(j), "row": a.label, "run": outs[*i].k + 1, "origin_run": a.row.run + 1, "predicted": crit_json(&a.crit), "drawn": crit_json(c), "applied": applied == Some(j)})
        })
        .collect();
    let line = format!(
        "four bests of the variant table drawn ([drawing] candidates; [optimize] pick = \"{}\" applied): {}",
        role.name(),
        rows.iter()
            .enumerate()
            .map(|(j, (i, a, c, _))| format!(
                "[{}{}] {} (run {}): predicted {} errors / {} vias / {:.1} mm, drawn {} errors ({} shorts, {} open) / {} vias / {:.1} mm / necking {:.1} ({:.1} mm necked, {} neck vias){}",
                if applied == Some(j) { "APPLIED " } else { "" },
                a.roles.iter().map(|r| r.name()).collect::<Vec<_>>().join(", "),
                a.label,
                outs[*i].k + 1,
                a.crit.errors,
                a.crit.vias,
                a.crit.length_mm,
                c.errors,
                c.shorts,
                c.open,
                c.vias,
                c.length_mm,
                c.necking,
                c.neck_mm2,
                c.neck_vias,
                { let d = drawn_roles(j); if d.is_empty() { String::new() } else { format!(", drawn best: {}", d.join(", ")) } }
            ))
            .collect::<Vec<_>>()
            .join("; ")
    );
    let role_result = (role != Role::Overall).then_some(applied).flatten().map(|j| (rows[j].0, rows[j].3.clone()));
    (json, Some(line), role_result)
}

/// M2.TL: the start of the loud error when Cancel / OK came before any plan was kept.
pub const NOTHING_TO_DRAW: &str = "nothing to draw yet";

/// pour-pad-join: the report line (and its prefix, which the plugin reads) of a call with no
/// connection to route ([`route_topo`] ends before the plane stubs; stop reason `nothing_to_route`).
pub const NOTHING_TO_ROUTE: &str = "nothing to route: every connection in scope is already made (pads, tracks, vias and pour fills joined as KiCad's connectivity has them); no plane stub, projection or TopoR loop was run and no copper is written";

/// pour-pad-join r2: the report line of a call with no connection to route whose pours still
/// needed stitching vias ([`route_topo`]: stop reason `stitch_only`; the vias are the call's items).
pub const STITCH_ONLY: &str = "nothing to route: every connection in scope is already made (pads, tracks, vias and pour fills joined as KiCad's connectivity has them); only the pours' stitching ran ([planes] stitch_dropped / stitch_thin_mm / stitch_area), no plane stub, projection or TopoR loop";

/// limit-p3p4: the progress stage once P2 gave every connection its place (the first plan): the
/// layer assignment, rip-up and moves (P3/P4) run, and Accept draws the plan so far.
/// The words come first (verify r1 F2): the narrow progress dialog's phase label ends in "..."
/// past its width, so the part the user acts on must not be the tail.
pub const PLAN_READY_STAGE: &str = "first plan ready, Accept will draw it - layer assignment, rip-up and reroute";

/// limit-p3p4: the round's warning when Cancel / OK came during P3/P4.
pub const PLAN_KEPT_STOP: &str = "initial plan: Accept came during the layer assignment, rip-up and reroute (P3/P4), after every connection had its place; the plan so far (its layering as far as the refinement got) is kept and drawn";

/// limit-p3p4: the round's warning when the soft limit plus its grace ended P3/P4.
pub const PLAN_KEPT_LIMIT: &str = "initial plan: the time limit plus its grace passed during the layer assignment, rip-up and reroute (P3/P4); its refinement and moves stopped at their next check and the plan so far is kept and drawn";

/// limit-p3p4 (lead 2026-11-23, user rule "Cancel stops there and then and takes no results"):
/// the call's result after the dialog's Cancel ([`RunControl::request_discard`]): the job is
/// abandoned, so nothing is drawn, judged or stitched.
pub const DISCARDED: &str = "Cancel: the run was discarded (the dialog's Cancel takes no results); nothing is drawn";

/// [`DISCARDED`] as the call's result: every connection unrouted with it, no copper, stop reason
/// "cancel". O(connections).
fn discarded(model: &BoardModel, opts: &Options, t0: Instant) -> RouteResult {
    let mut r = unrouted(model, opts, DISCARDED);
    r.warnings.insert(0, DISCARDED.to_string());
    r.stop_reason = "cancel".into();
    r.timed_out = false;
    r.converged = false;
    r.runtime_s = t0.elapsed().as_secs_f64();
    r
}

/// M2.TL (fail fast): the call's result when no plan was kept (`why` starts with
/// [`NOTHING_TO_DRAW`]): every connection unrouted with `why`, an `ERROR:` line first, no copper.
/// O(connections).
fn nothing_to_draw(model: &BoardModel, opts: &Options, ctl: &RunControl, why: &str, t0: Instant, post: &mut dyn FnMut(&mut RouteResult)) -> RouteResult {
    let mut r = unrouted(model, opts, why);
    r.warnings.insert(0, format!("ERROR: {why}"));
    r.stop_reason = if ctl.is_cancelled() { "cancel" } else { "timeout" }.into();
    r.timed_out = true;
    post(&mut r);
    r.runtime_s = t0.elapsed().as_secs_f64();
    r.limit = limit_report(ctl, opts, &mut r);
    r
}

/// The start of the [`wait_line`] report line (the plugin's TIME_LIMIT_WAIT finding reads it).
pub const TIME_LIMIT_WAIT: &str = "time limit wait:";

/// The start of the overrun cap's warning in [`limit_report`] (the plugin's TIME_OVERRUN_CAP finding reads it).
pub const OVERRUN_CAP_LINE: &str = "WARNING: time limit overrun cap reached";

/// The reason of a connection the time limit left undrawn (the drawing was the step that ran).
const DRAW_CUT: &str = "time limit reached before this connection was drawn";

/// The reason of a connection a Cancel / OK left undrawn in a drawing that it ends (a whole-route
/// cycle of `[optimize] loop = "cycles"`; the TopoR loop's one drawing runs through a Cancel).
const DRAW_CANCEL: &str = "Accept came before this connection was drawn";

/// The start of the loud line when the time limit, acting as hard, cut a step of the drawing.
pub const DRAWING_CUT_LINE: &str = "WARNING: the drawing was cut by the hard time limit";

/// Pour stitching (D4, [`super::stitch`]) on the picked result: the stitches join its items
/// (`item_conn` = `usize::MAX`: they belong to no connection) and a summary line plus one line
/// per cut-off piece go to the warnings. Returns the pieces still cut off afterwards. `stop`
/// (Cancel) ends the stitching after the pass in progress ([`super::stitch::stitch_until`]).
fn stitch_pours(model: &BoardModel, opts: &Options, best: &mut RouteResult, stop: &dyn Fn() -> bool) -> usize {
    let pour_nets: BTreeSet<i32> = model.pours.iter().map(|z| z.net).collect();
    if pour_nets.is_empty() {
        return 0;
    }
    let routed_pads = super::stitch::routed_pour_pads(model, &best.connections);
    let (reg, _) = Registry::from_config(standard_factors(), &opts.factors);
    let t = Instant::now();
    let s = super::stitch::stitch_until(model, opts, &reg, &best.items, &routed_pads, None, stop);
    if s.before == 0 {
        return 0;
    }
    best.warnings.push(format!(
        "pour stitching: {} pour pieces cut off by the routed copper before, {} after; {} island vias, {} pad stubs, {} island joins, {} dog-bones ({:.2} s); these vias come after routing, the plan has no price for the pour pieces its copper cuts off (vias, plan vs drawn: class \"pour stitching\")",
        s.before,
        s.after,
        s.island_vias,
        s.pad_stubs,
        s.island_joins,
        s.dogbones,
        t.elapsed().as_secs_f64()
    ));
    best.warnings.extend(s.notes);
    for it in s.items {
        best.items.push(it);
        best.item_conn.push(usize::MAX);
    }
    s.after
}

/// stitch-vias region stitching ([`super::stitch::stitch_regions`]) on the picked result: its vias
/// join the items (`item_conn` = `usize::MAX`) and its lines go to the warnings. `stop` (Cancel)
/// ends it between pieces.
fn stitch_regions_on(model: &BoardModel, opts: &Options, best: &mut RouteResult, stop: &dyn Fn() -> bool) {
    if model.pours.is_empty() {
        return;
    }
    let routed_pads = super::stitch::routed_pour_pads(model, &best.connections);
    let (reg, _) = Registry::from_config(standard_factors(), &opts.factors);
    let t = Instant::now();
    let s = super::stitch::stitch_regions(model, opts, &reg, &best.items, &routed_pads, None, stop);
    if s.notes.is_empty() {
        return;
    }
    best.warnings.push(format!("{} ({:.2} s)", s.notes[0], t.elapsed().as_secs_f64()));
    best.warnings.extend(s.notes.into_iter().skip(1));
    for it in s.items {
        best.items.push(it);
        best.item_conn.push(usize::MAX);
    }
}

/// One whole route: the final result and its criteria.
struct RoundOut {
    result: RouteResult,
    crit: Criteria,
    /// `[optimize] loop = "topor"`: how the loop ended.
    lp: Option<LoopEnd>,
    /// M2 draw once ([`DrawGate`]): this run's TopoR loop pick is not drawn (another run's is), why;
    /// no result of this run.
    skipped: Option<String>,
    /// M2.TL: nothing kept to draw (Cancel / OK came before the run's initial routing ended), why.
    nothing: Option<String>,
    /// The limit acted as hard before the drawing began (`draw_exempt` in [`route_round`]): it
    /// cut a planning step, and the drawing of the kept plan is not cut, its pour stitching
    /// neither (verify-m2c 5: the stitching carries the drawing's decision, not its own).
    draw_exempt: bool,
    /// TW3: the row of the shared table this round drew, and the rows of the four bests this run
    /// draws next in draw-only rounds.
    drew: Option<Assigned>,
    extra: Vec<Assigned>,
    /// TW3-R5 (RB-7): the warnings of this round that hold its loop's work counters ("TopoR loop
    /// judge"), as data: a draw-only round's rows swap them for the counts of the run's loop.
    loop_counts: Vec<String>,
}

/// One topological variant of the TopoR loop: the routed state, the wire -> connection map, the
/// layering, the connections placed without a legal path, the reroute counters and the predicted
/// violations of the layering; TW3: what its run decided before the loop ([`PreLoop`]).
#[derive(Clone)]
struct LoopVar {
    topo: super::state::Topology,
    wire_conn: Vec<usize>,
    lr: layers::LayerReport,
    forced: BTreeSet<usize>,
    reroutes: Vec<u32>,
    pred: super::optimise::Predicted,
    /// loop-local: `pred` is a sum of local changes (`Sp::resync`).
    pred_local: bool,
    pre: std::sync::Arc<PreLoop>,
}

/// TW3: what a run decided before its TopoR loop that the drawing of its variants reads: the
/// connections failed before the loop (index into the outcomes, reason), the terminals the P4
/// moves moved (`term_over`) and every connection's straight pad-to-pad distance. A row of the
/// shared table is restored or drawn only by a run with the same key ([`PreLoop::key`]); a
/// draw-only round ([`route_round`] with a row) takes them from the row.
#[derive(Clone, Debug, Default)]
struct PreLoop {
    failed: Vec<(usize, String)>,
    term_over: BTreeMap<usize, (TermRef, TermRef)>,
    ghost: Vec<f64>,
}

impl PreLoop {
    /// A hash of everything in it (equal pre-loop decisions, equal keys). O(size).
    fn key(&self) -> u64 {
        let mut h: u64 = 0xC0FF_EE00_1234_5678;
        let mut add = |x: u64| {
            h ^= x.wrapping_add(0x9E37_79B9_7F4A_7C15).wrapping_add(h << 6).wrapping_add(h >> 2);
        };
        for (i, r) in &self.failed {
            add(*i as u64);
            r.bytes().for_each(|b| add(u64::from(b)));
        }
        for (i, (f, t)) in &self.term_over {
            add(*i as u64);
            format!("{f:?}{t:?}").bytes().for_each(|b| add(u64::from(b)));
        }
        for g in &self.ghost {
            add(g.to_bits());
        }
        h
    }
}

/// TW3: a row of the shared table one run draws: the roles it holds (its four bests), its label
/// and predicted criteria, and the row.
#[derive(Clone)]
struct Assigned {
    roles: Vec<super::archive::Role>,
    label: String,
    crit: Criteria,
    row: super::table::Row<LoopVar>,
}

/// How the TopoR loop of a round ended (`[optimize] loop = "topor"`).
#[derive(Clone, Copy, Debug, Default)]
struct LoopEnd {
    stable: bool,
    /// The loop stopped at stable (not at the cycle cap with stable recorded).
    stopped_stable: bool,
    time_hit: bool,
    /// TW3 D2: the loop stopped at its re-lay budget (`[optimize] loop_relays`).
    relay_stop: bool,
    /// time-limit-fix: the loop's own time share (`[optimize] loop_time_share`) ended it, the
    /// time limit had not passed then (`time_hit` is set too: a time bound ended the search).
    share_stop: bool,
    /// The cycles the loop ran (the result's `iterations` when its run is the pick).
    cycles: usize,
    /// When the loop ended: seconds since the limit's start (the engine job's clock).
    at_s: f64,
}

impl RoundOut {
    fn unrouted(r: RouteResult) -> RoundOut {
        RoundOut { crit: Criteria { errors: r.failed, open: r.failed, ..Criteria::default() }, result: r, lp: None, skipped: None, nothing: None, draw_exempt: false, drew: None, extra: Vec::new(), loop_counts: Vec::new() }
    }

    /// A round that draws nothing: `skipped` (another run's pick is drawn) or `nothing` (no plan
    /// kept), with the loop's end. O(connections).
    fn not_drawn(model: &BoardModel, opts: &Options, skipped: Option<String>, nothing: Option<String>, lp: Option<LoopEnd>) -> RoundOut {
        let why = skipped.clone().or_else(|| nothing.clone()).unwrap_or_default();
        RoundOut { lp, skipped, nothing, ..RoundOut::unrouted(unrouted(model, opts, &why)) }
    }
}

/// The fuse pass's report line (M6 F-3) from the fuses applied, each `(price gain, length gain
/// mm)` as [`draw::fuse_candidates`] gives them: the length the moved ends saved in mm, and apart
/// from it the drop of the `junction_angle` price and, in the octilinear style, of the DP's style
/// price (bends, jogs, `any_angle`; octi-bundle r2) (price gain minus length gain; a price: it
/// grows without bound for a branch that leaves its trunk tangentially, so it is never added to a
/// length). O(fuses).
/// draw-bound: the warning when the bound of the final drawing (off the clock) stopped its optional
/// passes: run start + `timeout_s` (`limit_s`) + `drawing_grace_s` (`grace_s`), at `wall_s` on the run's clock. O(1).
pub fn draw_bound_line(limit_s: f64, grace_s: f64, wall_s: f64, draw_s: f64) -> String {
    format!(
        "{DRAW_BOUND_LINE} [run] timeout_s = {} s + [run] drawing_grace_s = {} s passed during the final drawing ({wall_s:.0} s into the run, {draw_s:.0} s into the drawing): its optional passes (straightening, ERBS, fuse, octilinear polish) were skipped from then on; every wire is drawn. Raise drawing_grace_s (negative = no bound) to let them finish",
        secs_text(limit_s),
        secs_text(grace_s)
    )
}

/// The start of [`draw_bound_line`].
pub const DRAW_BOUND_LINE: &str = "drawing bound:";

pub fn fuse_line(fused: &[(f64, f64)]) -> String {
    let n_fused = fused.len();
    let len_gain_mm: f64 = fused.iter().map(|f| f.1).sum();
    let angle_gain: f64 = fused.iter().map(|f| f.0 - f.1).sum();
    format!(
        "fuse after drawing: {n_fused} trace ends moved onto their trunk's copper where the two part: {:.1} mm {} in length, junction-angle and style price ([factors] junction_angle, any_angle; [drawing] bend_mm) {} by {:.1}",
        len_gain_mm.abs(),
        if len_gain_mm >= 0.0 { "saved" } else { "added" },
        if angle_gain >= 0.0 { "lower" } else { "higher" },
        angle_gain.abs()
    )
}

/// The split guard's report line (fuse-octi r4, H1 part 2), `None` when it had nothing to do:
/// `fuse` fuse and `polish` polish steps not taken because they would have split copper of a net
/// that was joined, and `split` the nets whose copper joined before the fuse pass ends apart
/// (an engine bug: some path the guard does not see, e.g. the fuse pour check's undo). O(nets).
pub fn split_line(fuse: usize, polish: usize, split: &[String]) -> Option<String> {
    if fuse == 0 && polish == 0 && split.is_empty() {
        return None;
    }
    let mut l = format!("split guard after drawing: {fuse} fuse and {polish} polish steps not taken (each would have split copper of a net that was joined or left a new dangling end: a dangling branch)");
    if !split.is_empty() {
        l.push_str(&format!("; engine bug: {} with copper apart or a new dangling end after the steps after the drawing: {}", if split.len() == 1 { "1 net" } else { "nets" }, split.join(", ")));
    }
    Some(l)
}

/// first-draw-45 P4: the straightening pass's report line: `n` stretches of two or more bends
/// redrawn as one straight, elbow or Z form, the length that changed (mm, + added), the steps the
/// split guard refused, the passes and whether the last one changed nothing (`fixpoint`; else the
/// loop stopped at its bound `cap`, `[drawing] straighten_passes`, first-draw-45 r7: qmtech reached
/// the bound of 4 still changing), the time (s). With a re-fit round (bundle-turn (3)) `passes`
/// counts both phases, each bounded by `cap`.
pub fn straighten_line(n: usize, added_mm: f64, refused: usize, passes: usize, cap: usize, fixpoint: bool, secs: f64) -> String {
    format!(
        "octilinear straightening after drawing (draw order, {passes} passes, {}): {n} stretches of two or more bends redrawn as one straight, elbow or Z form, {:.1} mm {} in length; {refused} refused by the split guard ({secs:.1} s)",
        if fixpoint { "the last without a change".to_string() } else { format!("stopped at the bound of {cap} passes with changes in the last ([drawing] straighten_passes)") },
        added_mm.abs(),
        if added_mm > 0.0 { "added" } else { "saved" }
    )
}

/// The octilinear polish's report line: `n` segments redrawn as an elbow or Z, which changed the
/// copper's length by `added_mm` (an elbow is never shorter than the straight segment it
/// replaces: after many fuses the polish gives back part of the length the fuse line reports
/// saved, e.g. 3.0 of 8.5 mm on the esp USB crop with 48 fuses, hotfix-main 2026-11-18). O(1).
pub fn polish_line(n: usize, added_mm: f64) -> String {
    format!(
        "octilinear polish after drawing: {n} segments not at 0/45/90 degrees (fused branch ends) redrawn as an elbow or Z: {:.1} mm {} in length",
        added_mm.abs(),
        if added_mm >= 0.0 { "added" } else { "saved" }
    )
}

/// Warning when the time budget, the emergency stop, ended any part of the run.
pub const TIME_HIT: &str = "time budget hit: result may differ between runs";

/// The P4 score of a plan: (objective, predicted violations, vias, graded over-full price
/// ([`CapModel::total`] plus the unlayerable and foreign-copper parts); predicted shorts among the violations: crossings no layer
/// separates and traversals through foreign copper, 0 with `[optimize] pick_shorts` off;
/// error-kinds: predicted clearance-kind places among them, over-full edges and rule-area
/// traversals, [`Predicted::kinds`]).
type Score = (f64, usize, usize, f64, usize, usize);

/// error-kinds: what the P4 score's predicted kinds add to its ranked count at the kind weights
/// minus 1 `kx` ([`super::archive::kind_extra`]): the shorts (`s.4`) and the clearance places
/// (`s.5`); the plan predicts no other kind. O(1).
fn p4_kind_more(kx: &[f64; 5], s: &Score) -> f64 {
    kx[0] * s.4 as f64 + kx[2] * s.5 as f64
}

/// The decomposition connection of wire `w` (`wire_conn` -> connection index -> `conn_of`); None for
/// a wire of no connection.
fn conn_of_wire(wire_conn: &[usize], conn_of: &[usize], w: WireId) -> Option<usize> {
    wire_conn.get(w).filter(|&&c| c != usize::MAX).map(|&c| conn_of[c])
}

/// The victims of one negotiated P4 rip-up round (the pre-loop rounds), read from the capacity
/// model `cm` of the present layering: the wires with a via without a site, a bad via cut's wire and its crosser routed last,
/// `pre` (the caller's own, e.g. the first pre-loop round's via-rose wires), then per over-full
/// edge-layer its wires routed last first until the rest fits.
/// `None` when nothing is over-full (no over-full item at all, `pre` aside).
/// Each victim carries a graded weight, the sum over the items that chose it of `(1 + d) / (2 + d)`
/// with `d` the item's over-fullness in default pitches (edge-layers: their graded depth; a via
/// without a site or a bad via cut: 0, so 1/2; `pre`: 1/2). `history`:
/// +1 on the bad items' edges. O(items x wires on them).
fn p4_victims(st: &State, cm: &CapModel, rank: &[usize], wire_conn: &[usize], pre: &BTreeSet<WireId>, mut history: Option<&mut Vec<f64>>) -> Option<BTreeMap<WireId, f64>> {
    let g = |d: f64| { let d = if d.is_finite() { d.max(0.0) } else { 0.0 }; (1.0 + d) / (2.0 + d) };
    let bad = cm.overfull_list();
    let nosite = cm.nosite_wires();
    // CM1: vias whose gap / via-to-via cuts are over-full, with the wires crossing them.
    let bad_vias = cm.via_cut_list();
    if bad.is_empty() && nosite.is_empty() && bad_vias.is_empty() {
        return None;
    }
    if let Some(history) = history.as_deref_mut() {
        let mut bad_edges: Vec<usize> = bad.iter().map(|x| x.0).collect();
        bad_edges.dedup();
        for &e in &bad_edges {
            history[e] += 1.0;
        }
    }
    let mut wt: BTreeMap<WireId, f64> = BTreeMap::new();
    let add = |wt: &mut BTreeMap<WireId, f64>, w: WireId, x: f64| *wt.entry(w).or_insert(0.0) += x;
    // A via without a site in its interval: its wire is rerouted, with history on the edges
    // that bound that interval only (M-B2; before: all edges of the wire).
    for &w in &nosite {
        add(&mut wt, w, g(0.0));
        let Some(history) = history.as_deref_mut() else { continue };
        let n = st.wires[w].passes.len();
        for (i, &(ka, kb)) in cm.via_iv[w].iter().enumerate() {
            let Some(&k) = cm.via_k[w].get(i) else { continue };
            if !cm.rank_of(w, k).0 {
                continue;
            }
            for kk in ka.saturating_sub(1)..(kb + 1).min(n) {
                history[st.passes[st.wires[w].passes[kk]].edge] += 1.0;
            }
        }
    }
    // CM1: an over-full via cut rips the via's wire and, routed last first, one crosser
    // (the cut's room is the via's neighbourhood; the next round prices the rest again),
    // with history on the edges of the via's traversals.
    for (w, xs) in &bad_vias {
        add(&mut wt, *w, g(0.0));
        if let Some(history) = history.as_deref_mut() {
            for &k in &cm.via_k[*w] {
                let ps = &st.wires[*w].passes;
                for j in [k.checked_sub(1), Some(k)].into_iter().flatten().filter(|&j| j < ps.len()) {
                    history[st.passes[ps[j]].edge] += 1.0;
                }
            }
        }
        if let Some(&x) = xs.iter().filter(|&&x| st.wires[x].alive && wire_conn.get(x).is_some_and(|&c| c != usize::MAX)).max_by_key(|&&x| (rank[wire_conn[x]], x)) {
            add(&mut wt, x, g(0.0));
        }
    }
    for &w in pre {
        add(&mut wt, w, g(0.0));
    }
    // Per over-full edge-layer, rip the wires routed last until the rest fits.
    if !bad.is_empty() {
        let depth: BTreeMap<usize, f64> = cm.overfull_depths().into_iter().fold(BTreeMap::new(), |mut m, (e, d)| {
            let x = m.entry(e).or_insert(0.0f64);
            *x = x.max(d);
            m
        });
        for &(e, l) in &bad {
            let mut on: Vec<usize> = st.edge_order[e].iter().copied().filter(|&p| cm.pass_layer[p] == l as i32).collect();
            on.sort_by_key(|&p| std::cmp::Reverse(rank[wire_conn[st.passes[p].wire]]));
            let mut gone: BTreeSet<WireId> = wt.keys().copied().collect();
            let d = g(depth.get(&e).copied().unwrap_or(0.0));
            for p in on {
                if cm.fits_without(e, l, &gone) {
                    break;
                }
                let w = st.passes[p].wire;
                gone.insert(w);
                add(&mut wt, w, d);
            }
        }
    }
    Some(wt)
}

/// The projection options of a route (the same in every round, so edge ids stay comparable).
/// The engine's reading of a board without routing (the plugin's fail-fast probe, run right
/// after the board is read): the checks that would fail every connection of a route, i.e. the
/// signal layer count and the projection ([`board::build`] with the options a route uses).
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Probe {
    pub ok: bool,
    /// Why a route of this board would fail every connection (the places are in `places`).
    pub error: Option<String>,
    /// The copper where the projection failed, in words (KiCad frame, mm): the constraint the
    /// triangulation failed on, then the nearest other copper.
    pub places: Vec<String>,
    /// Report lines of the build (a triangulation that needed the noded path, constraints left
    /// out).
    pub notes: Vec<String>,
    /// How the triangulation was built (`direct`, `noded`, ...); empty when it was not built.
    pub path: String,
    pub vertices: usize,
    pub obstacles: usize,
    pub seconds: f64,
}

/// See [`Probe`]. O(projection build): seconds on the largest benchmark boards.
pub fn probe(model: &BoardModel, opts: &Options) -> Probe {
    let t0 = Instant::now();
    let mut out = Probe::default();
    let signal = model.layers.iter().filter(|l| l.routable).count();
    if signal < 2 {
        out.error = Some(format!("the topological core routes boards with two or more signal layers; this board has {signal}"));
    } else {
        match board::build_checked(model, &build_opts(opts)) {
            Ok(b) => {
                out.ok = true;
                out.notes = b.notes;
                out.path = b.proj.cdt.path.name().to_string();
                out.vertices = b.proj.pos.len();
                out.obstacles = b.proj.obstacles.len();
            }
            Err(f) => {
                out.error = Some(format!("projection failed: {}", f.error));
                out.places = f.places;
            }
        }
    }
    out.seconds = t0.elapsed().as_secs_f64();
    out
}

/// The projection's build options of a route: `[search] steiner` adds the Steiner grid (4.2).
fn build_opts(opts: &Options) -> BuildOpts {
    let d = BuildOpts::default();
    BuildOpts { steiner_mm: if opts.steiner { d.steiner_mm } else { 0.0 }, existing_vias: true, keepouts: true, plane_layers: opts.plane_signals != "forbidden", copper_shapes: true, kept_tracks: true, lead_margin_nm: opts.margin_nm.max(0) as f64 + super::pack::DRAW_TOL_NM, lead_choice: opts.dangling_lead_choice, ..d }
}

/// The failure reason of a connection whose ends the topological core does not route: an end on
/// a pour other than a pad's (pads join pours through plane stubs, 4.4), or a branch point. Names
/// what the two ends are (exist-term r2: the text was "an existing via or track end joined to a
/// pour" for every pour pair). O(1).
fn unsupported_ends(ta: &TermKind, tb: &TermKind) -> String {
    let what = |t: &TermKind| match t {
        TermKind::Pad(_) => "a pad",
        TermKind::Via(_) => "an existing via",
        TermKind::Copper(_) => "an existing track end",
        TermKind::Dangling(..) => "a dangling track end",
        TermKind::Pour(_) => "a pour",
        TermKind::Junction => "a branch point on a routed trace",
    };
    let pour = |t: &TermKind| matches!(t, TermKind::Pour(_));
    match (pour(ta), pour(tb)) {
        (true, true) => "a pour joined to another pour: not routed by the topological core (a pour joins its net through pads, plane stubs and its own copper)".to_string(),
        (true, false) if matches!(tb, TermKind::Pad(_)) => "a pour joined to a pad with the pour as the first end: not routed by the topological core (it wires a pad to its pour only as pad -> pour, through a plane stub)".to_string(),
        (true, _) | (_, true) => format!(
            "{} joined to a pour: not supported by the topological core yet (existing vias and track ends are terminals towards pads, vias and tracks; a pad joins its pour through a plane stub)",
            what(if pour(ta) { tb } else { ta })
        ),
        _ => format!("{} to {}: a branch point is no terminal the topological core routes from", what(ta), what(tb)),
    }
}

/// The stop tests of one round (RA-6): Cancel / OK, the time limit (soft or hard, F3 overrun),
/// the plan's grace (limit-p3p4) and the dialog's discard, with the round's phase flags they read.
pub(super) struct RoundStop<'a> {
    ctl: &'a RunControl,
    /// pause-button: the floor is on the run's clock (`TimeLimit::now`: paused time left out), as
    /// the limit instants it is compared with; a round gets at least 1 s, also past the limit.
    pub(super) floor: Instant,
    /// `[optimize] loop = "topor"`: after the loop the one drawing runs through an OK / Cancel (only
    /// the time limit cuts it), so the loop's picked variant always reaches the copper.
    pub(super) draw_through: std::cell::Cell<bool>,
    /// The limit acted as hard before the drawing began ([`RoundStop::begin_drawing`]).
    pub(super) draw_exempt: std::cell::Cell<bool>,
    /// verify-m2c 4: the step the stop tests belong to (a planning step until the drawing begins),
    /// so the report names what the limit cut.
    pub(super) cut_step: std::cell::Cell<CutStep>,
    /// limit-p3p4 (F10): the layer assignment, rip-up and moves of the initial plan (P3/P4, from
    /// the first layering until the TopoR loop) are bounded like the TopoR loop step: with the soft
    /// limit, past the limit plus `[run] limit_grace_s` their stop checks end them and the plan so
    /// far is kept (P2, the topological search that places every connection, is the first plan and
    /// runs to its end). Read only after the limit passed: without it nothing changes.
    pub(super) plan_span: std::cell::Cell<bool>,
    /// M2.TL: Cancel / OK cut the initial routing (P2) before every connection had its place: the
    /// plan is not complete, so it is no variant (nothing kept to draw).
    pub(super) plan_cut: std::cell::Cell<bool>,
}

impl<'a> RoundStop<'a> {
    pub(super) fn new(ctl: &'a RunControl) -> Self {
        let no = || std::cell::Cell::new(false);
        RoundStop { ctl, floor: ctl.limit.now() + std::time::Duration::from_secs(1), draw_through: no(), draw_exempt: no(), cut_step: std::cell::Cell::new(CutStep::Plan), plan_span: no(), plan_cut: no() }
    }
    /// M2.TL (`[run] timeout_mode`): soft (default) = the time limit cuts no step: the step that
    /// runs finishes, no new one begins (the loop's cycles, the next whole-route cycle) and the best
    /// kept variant is drawn to its end; Cancel / OK stops at once. hard = every step stops at the
    /// limit (before M2).
    /// F3: past `[run] timeout_overrun_s` the soft limit acts as the hard one, read live: it cuts
    /// the step that runs. "Draw what exists" (user 2026-11-13, for the cap and for `hard` alike, one
    /// path): a limit that acted as hard before the drawing began cuts the planning step that ran
    /// and does not cut the drawing of the kept plan (TopoR judges the variants before any copper
    /// and draws the chosen one, 6.3 manual pp. 72-73, p. 237); a limit that passes while the
    /// drawing runs cuts it (the drawing is then the step that ran).
    pub(super) fn soft(&self) -> bool {
        !self.ctl.limit.is_hard()
    }
    pub(super) fn stop_now(&self) -> bool {
        self.ctl.is_cancelled()
    }
    pub(super) fn limit_cut(&self) -> bool {
        !self.draw_exempt.get() && !self.soft() && self.ctl.deadline().is_some_and(|d| self.ctl.limit.now() >= d.max(self.floor)) && self.ctl.limit.note_cut_in(self.cut_step.get())
    }
    /// The plan's grace is over ([`RoundStop::plan_span`]).
    pub(super) fn plan_over(&self) -> bool {
        self.plan_span.get() && self.soft() && self.ctl.limit.grace_over() && self.ctl.limit.note_grace()
    }
    /// The dialog's Cancel (request_discard) ends every step, the drawing too: nothing is taken.
    pub(super) fn expired(&self) -> bool {
        (!self.draw_through.get() && self.stop_now()) || self.limit_cut() || self.plan_over() || self.ctl.is_discarded()
    }
    /// The reason of a connection the drawing did not reach: a Cancel / OK's or the limit's (a
    /// Cancel wins when both hold; verify-m2c 4: a Cancel wrote the limit's reason before).
    fn draw_cut_reason(&self) -> (FailKind, &'static str) {
        if !self.draw_through.get() && self.stop_now() {
            (FailKind::Other, DRAW_CANCEL)
        } else {
            (FailKind::DrawCut, DRAW_CUT)
        }
    }
    /// [`RoundStop::expired`] in the initial routing (P2): a Cancel / OK there marks the plan cut.
    pub(super) fn cut_here(&self) -> bool {
        let e = self.expired();
        if e && self.stop_now() {
            self.plan_cut.set(true);
        }
        e
    }
    /// One path for `hard` and the overrun cap (user 2026-11-13): the limit acted as hard before
    /// the drawing began, so it cut a planning step; the kept plan is drawn in full.
    pub(super) fn begin_drawing(&self) {
        self.draw_exempt.set(self.ctl.limit.is_hard() && self.ctl.over_limit());
        self.cut_step.set(CutStep::Drawing);
    }
}

/// One whole route. `hist0` is the per-edge over-full history of earlier rounds (empty = none);
/// the third result is the history at the end of this one.
/// `fluct0`: the call's configured fluctuation (the TopoR loop's coefficient schedule starts there;
/// `opts.fluctuation` is this cycle's width).
#[allow(clippy::too_many_arguments)]
/// `gate`: the run (0-based), the call's [`DrawGate`] and objective (cancel-fix: after Cancel only
/// one TopoR loop pick of the call is drawn), and the run's live report ([`LiveLoop`]: the TopoR
/// loop calls it after its initial plan and every cycle, so its pick is Best so far and its stable
/// shows the moment it is recorded, user 2026-11-17 "Report stable live").
///
/// TW3 `draw_row`: a draw-only round: no initial routing, no rip-up rounds, no loop; the row's
/// state and its run's pre-loop decisions ([`PreLoop`]) are restored and drawn (a run draws the
/// rows of the call's four bests that no other run draws, [`DrawGate::assign`]).
///
/// pause-button: the round's thread has the run's pause gate ([`crate::control::with_gate`]), so
/// the pause points of its work without a stop test of their own (the via relocation, the
/// octilinear straightening, the sheets' cancel tests) wait there while paused, also outside a
/// step's `with_control` (the drawing of a pick).
#[allow(clippy::type_complexity)]
fn route_round(model: &BoardModel, opts: &Options, ctl: &RunControl, round: usize, stubs: &PlaneStubs, fx: &Fixed, fluct0: f64, gate: (usize, &DrawGate, &Objective, &dyn Fn(&LiveLoop)), draw_row: Option<&Assigned>) -> RoundOut {
    crate::control::with_gate(Some(ctl.limit.clone()), || route_round_in(model, opts, ctl, round, stubs, fx, fluct0, gate, draw_row))
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn route_round_in(model: &BoardModel, opts: &Options, ctl: &RunControl, round: usize, stubs: &PlaneStubs, fx: &Fixed, fluct0: f64, gate: (usize, &DrawGate, &Objective, &dyn Fn(&LiveLoop)), draw_row: Option<&Assigned>) -> RoundOut {
    // TOPO_TIMES=1 (debug): phase times on stderr; never part of the result.
    let times = crate::dbg::on("TOPO_TIMES");
    // draw-bound (bornhack 2026-12-02: 29 min after the loop without a log line): from the drawing
    // on, every phase mark is also a run log line.
    let draw_log = std::cell::Cell::new(false);
    let tlog = |what: &str, t: Instant| {
        super::prof::mark(what);
        if times {
            eprintln!("[topo round {round}] {what}: {:.2} s", t.elapsed().as_secs_f64());
        }
        if draw_log.get() {
            ctl.cycle_line(format!("drawing: {what} done in {:.1} s", t.elapsed().as_secs_f64()));
        }
    };
    let t0 = Instant::now();
    let rstop = RoundStop::new(ctl);
    let signal: Vec<u32> = model.layers.iter().filter(|l| l.routable).map(|l| l.id).collect();
    if signal.len() < 2 {
        let why = format!("the topological core routes boards with two or more signal layers; this board has {}", signal.len());
        return RoundOut::unrouted(unrouted(model, opts, &why));
    }
    let (rnd, rnds) = (round as u32, opts.topo_rounds.max(1) as u32);
    ctl.update("setup", 0, 0, 0, 0, 0.0);
    ctl.stage(rnd, rnds, "projection of the board");
    // The projection of the call (4.2): built once from the fixed items, read here.
    let dec = &fx.dec;
    let pairs: &Pairs = &fx.pairs;
    let model_real = model;
    let model: &BoardModel = fx.alias.as_ref().unwrap_or(model);
    let mut warnings: Vec<String> = dec.warnings.clone();
    // the loop's work counters line (TW3-R5), as data beside `warnings`
    let mut loop_counts: Vec<String> = Vec::new();
    warnings.extend(pairs.notes.iter().cloned());
    warnings.extend(stubs.notes.iter().cloned());
    for (net, r) in &dec.skipped {
        warnings.push(format!("net {net} skipped: {r}"));
    }
    let (reg, problems) = Registry::from_config(standard_factors(), &opts.factors);
    warnings.extend(problems);
    let base = match &fx.board {
        Ok(b) => b,
        Err(e) => return RoundOut::unrouted(unrouted(model, opts, &format!("projection failed: {e}"))),
    };
    warnings.extend(base.notes.iter().cloned());
    warnings.extend(fx.notes.iter().cloned());
    let b: &board::Board = base;
    tlog("projection (shared, built once per call)", t0);
    let nconn = dec.connections.len();
    let ri = RoundIn { model, model_real, opts, ctl, round, rnd, rnds, stubs, fx, b, dec, pairs, reg: &reg, rstop: &rstop, draw_row, tlog: &tlog, t0, nconn, signal: &signal, draw_log: &draw_log };
    let PlanOut { cx, ps, tally, mut term_over, swaps, plane_reqs, prio_w, mut crep, w_def } = plan_phase(&ri, &mut warnings);
    let PlanState { mut st, mut wire_conn, mut lr, mut reroutes, ripped_total, mut out, mut timed_out } = ps;
    let PlanCtx { ref placer, ref layerer, ref rank, ref tiers, ref xstats, obj, overflow_mm, via_area_mm, ws0, cap, .. } = cx;
    let (lp, n_sig, bottom, viol_mm) = (layerer.lp, layerer.n_sig, layerer.bottom, placer.viol_mm);
    let (conns, conn_of, forced) = (&placer.conns, &placer.conn_of, &placer.forced);
    let (packer, scache_ref, lctr) = (&layerer.packer, Some(&layerer.scache), &layerer.lctr);
    let assign_t = |st: &State, ties: u64| layerer.assign_t(st, ties);
    // Crossing directions for the capacity model's oblique factor: the taut paths (pack.rs).
    let dirs_of = |st: &State| -> Vec<Vec<Vec2>> { layerer.dirs_of(st) };
    let place = |st: &mut State, ci: usize, cap: usize, wire_conn: &mut Vec<usize>, rg: &Registry| -> bool { placer.place(st, ci, cap, wire_conn, rg) };
    let crossing_pass = |st: &mut State, wire_conn: &mut Vec<usize>, reroutes: &mut Vec<u32>, lr: &mut layers::LayerReport, ripped_total: &mut usize, stage: usize| cx.crossing_pass(st, wire_conn, reroutes, lr, ripped_total, stage);
    // ---- 5.1 the TopoR loop on the topology (shopping list 5.1–5.3,
    // 5.5; [`super::optimise`]). After the initial routing (once) and its rip-up rounds: cycles
    // that change only the topology (single-wire reroutes with per-wire coefficients, layer
    // re-optimisation with a random choice among equal layerings, the wires whose vias rose laid
    // again, floating up, the crossing rules), every cycle's plan judged by its predicted criteria
    // and kept in an archive of topological variants with restarts from it; the pick goes on to
    // the one drawing below. No drawing inside the loop, nothing fed back from a drawing.
    let loop_end: Option<LoopEnd>;
    let loop_json: Option<serde_json::Value>;
    let (mut drew_row, mut extra_rows): (Option<Assigned>, Vec<Assigned>) = (None, Vec::new());
    // M2.TL: the initial routing (P2-P4) has ended; its plan is the run's first variant (the TopoR
    // loop's generation 0). Cancel / OK during it (P2 before
    // every connection had its place, or the layer assignment and rip-up rounds of P3/P4, which
    // M0's stop checks end within a move): the step did not end, so it kept no variant (the user's
    // rule: the plan counts once P4 ends); the run keeps what it had (nothing, or the earlier
    // cycles' variants), never half a step.
    // limit-p3p4 (F10, user 2026-11-23: "Accept takes the best result so far, and must always have
    // something to draw once the first plan exists"): a Cancel / OK during P3/P4 (after P2 gave
    // every connection its place) keeps the plan so far: P2's topology with the best layering
    // found (a refinement the stop cut keeps every move it made: each one lowered the price; the
    // crossing pass and the rip-up rounds restore their best). The TopoR loop below ends at once
    // and draws it. Cancel / OK during P2 keeps nothing (there is no first plan yet).
    let plan_bounded = rstop.plan_over();
    rstop.plan_span.set(false);
    if rstop.plan_cut.get() {
        let why = "Accept came during the initial routing, before every connection had its place in the plan";
        return RoundOut::not_drawn(model, opts, None, Some(why.to_string()), None);
    }
    if rstop.stop_now() {
        warnings.push(PLAN_KEPT_STOP.to_string());
    } else if plan_bounded {
        timed_out = true;
        warnings.push(format!("{PLAN_KEPT_LIMIT} ([run] limit_grace_s = {} s)", ctl.limit.grace_s().map_or("unbounded".to_string(), secs_text)));
    }
    {
        use super::optimise::{layers_now, optimise_shared, LoopReport, Shared, Emphasis, Gen, LoopParams, Predicted, Space};
        let t_loop = Instant::now();
        let t_loop_c = ctl.limit.now(); // pause-button: the loop's share counts on the run's clock
        // The loop's own emergency stop: a share of the time left at the loop's start (the rest is
        // the drawing's). time-limit-fix: read live, so a limit the user changes during the loop
        // (the progress dialog's Time limit, +5 / +15 min) moves the share with it; before, the
        // share kept the limit as it stood at the loop's start.
        // time-limit-fix r2: share >= 1 (the default) = no extra stop, the loop runs to the limit (the
        // final drawing after it is not counted, `[run] timeout_scope = "optimizing"`).
        let share = opts.loop_time_share.clamp(0.05, 1.0);
        let loop_deadline = || if share >= 1.0 { None } else { ctl.deadline().map(|d| t_loop_c + d.saturating_duration_since(t_loop_c).mul_f64(share)) };
        let judge_local = opts.loop_judge != "global";
        let judge = Judge {
            model,
            opts,
            lay: layerer,
            forced,
            overflow_mm,
            nosite_k: opts.nosite_depth.max(0.0),
            neck_k: if viol_mm > 0.0 { reg.weight("neck_depth").unwrap_or(0.0).max(0.0) / viol_mm } else { 0.0 },
            pour_base: opts.pour_cuts.then(|| super::pourplan::PourBase::new(model, opts.pour_cut_cells)),
            local_depth: opts.local_depth.max(1),
            local_check: crate::dbg::on("TOPO_LOCALCHECK"),
        };
        let local_check = judge.local_check;
        let measure = |st: &State, lr: &layers::LayerReport| -> Predicted { judge.measure(st, lr) };
        let places = |st: &State, lr: &layers::LayerReport| -> super::compass::PlanPlaces { judge.places(st, lr) };
        let local_judge = |st: &mut State, saved: &super::state::Topology, gone: &[WireId], new: &[WireId], prev: &layers::LayerReport, pred: &Predicted, ties: u64| -> (layers::LayerReport, Predicted) { judge.local_judge(st, saved, gone, new, prev, pred, ties) };
        let place_ref = &place;
        let assign_ref = &assign_t;
        let measure_ref = &measure;
        let local_ref: LocalFn = &local_judge;
        let cross_ref = &crossing_pass;
        let xkept = || xstats.get()[3];
        // The loop's search is layer-aware (5.2b): the crossings price the via they imply against
        // the stretches' present layers; both are put back after the loop.
        let cross_vias0 = st.cross_vias;
        st.cross_vias = true;
        st.layers_now = layers_now(&st, &lr.events, bottom);
        // TW6 part B search (`[factors] via_site_social` > 0): a crossing where neither wire has a
        // via site is priced by the smaller of their site amounts (the packer's one measure).
        if opts.factors.weight.get("via_site_social").is_some_and(|&w| w > 0.0) {
            st.site_rooms = Some(packer.site_rooms());
            st.site_strict = packer.via_between;
            st.mark_site_k(&lr.events);
        }
        // TW3: the pre-loop decisions of this run (a draw-only round takes its row's).
        let pre_loop: std::sync::Arc<PreLoop> = match draw_row {
            Some(d) => {
                let p = d.row.var.pre.clone();
                for (i, r) in &p.failed {
                    if out[*i].reason.is_empty() {
                        fail(&mut out, *i, r.clone());
                    }
                }
                term_over.clone_from(&p.term_over);
                for (o, &g) in out.iter_mut().zip(&p.ghost) {
                    o.ghost_nm = g;
                }
                p
            }
            None => std::sync::Arc::new(PreLoop { failed: out.iter().enumerate().filter(|(_, o)| !o.reason.is_empty()).map(|(i, o)| (i, o.reason.clone())).collect(), term_over: term_over.clone(), ghost: out.iter().map(|o| o.ghost_nm).collect() }),
        };
        let pred0 = measure(&st, &lr);
        // The connections in the plan: every one not failed so far is drawn (M-B1 never drop), so
        // the live Best so far counts them as routed (predicted).
        let planned = out.iter().filter(|o| o.reason.is_empty()).count();
        let mut sp = Sp {
            ctl,
            st: &mut st,
            wire_conn: &mut wire_conn,
            lr: &mut lr,
            reroutes: &mut reroutes,
            stuck: vec![0; conns.len()],
            tries: vec![0; conns.len()],
            conns,
            conn_of,
            tiers,
            rank,
            reg: &reg,
            lp,
            n_sig,
            bottom,
            cap,
            ws0,
            overflow_mm,
            viol_mm,
            obj,
            via_area_mm,
            crossing_share: opts.loop_crossing.max(0.0),
            max_ripped: opts.max_ripped,
            max_moves: opts.max_moves,
            cut_vias: opts.cut_vias,
            packer,
            forced,
            place: place_ref,
            assign_t: assign_ref,
            measure: measure_ref,
            cross: cross_ref,
            xkept: &xkept,
            ties: 0,
            pred: pred0,
            pair_move: opts.via_pair_move.then(|| opts.via_pair_max_mm.max(0.0) * MM),
            via_mm: opts.mm_per_via,
            scache: scache_ref,
            local: judge_local.then_some(local_ref),
            pred_local: false,
            lctr,
            dbg: crate::dbg::on("TOPO_LOOPDBG"),
            dbg_tag: opts.seed,
            detour_k: opts.detour_k.max(0.0),
            detour_amt: Vec::new(),
            pre: pre_loop.clone(),
            board: b,
            sk: SketchBook::default(),
            places: &places,
        };
        // TW3 (D6): the dialog run has no cycle cap (OK, Cancel or the time limit end it); headless
        // `rounds` is the work cap of the comparisons.
        let dialog = !(opts.stop_when_stable || opts.finish_when_stable);
        let params = LoopParams {
            // TW3: the dialog's loop has no cycle cap (OK / Cancel / the limit end it); `[run]
            // stop_after = "plan"` (a plan-only debug run, nothing drawn) keeps rounds as its cap
            cycles: if dialog && opts.restart != "stall" && opts.restart != "off" && opts.stop_after != "plan" { usize::MAX - 1 } else { opts.topo_rounds.max(1) },
            restart_after: opts.loop_restart,
            seed: seed_of(opts.seed, round, 5000),
            fluctuation: fluct0,
            narrowing: opts.fluctuation_narrowing,
            stuck: opts.fluctuation_stuck,
            reheat: opts.fluctuation_reheat,
            stable_window: opts.loop_stable_window.max(1),
            stable_gain_pct: opts.stable_gain_pct,
            // headless: stop at stable (+ stable_patience); dialog: only with finish_when_stable (+ finish_patience)
            stable_patience: if opts.stop_when_stable { opts.stable_patience } else { opts.finish_patience },
            stop_at_stable: opts.stop_when_stable || opts.finish_when_stable,
            emphasis: Emphasis { via_start: opts.loop_via_start, via_end: opts.loop_via_end },
            obj,
            restart: super::optimise::Restart::parse(&opts.restart),
            restart_relays: opts.restart_relays,
            restart_min_cycles: opts.restart_min_cycles,
            relay_budget: opts.loop_relays,
            run: gate.0,
            runs: opts.runs.max(1),
        };
        let mut arch: Archive<Gen<LoopVar>> = Archive::new(opts.variants);
        if let Some(d) = draw_row {
            // TW3 draw-only round: the row is the one variant; no cycle runs.
            arch.offer(Variant { label: d.label.clone(), crit: d.crit, payload: Gen { var: (*d.row.var).clone(), gen: d.row.gen, cycle: d.row.cycle, at_s: 0.0 } }, &obj);
        }
        // M2.TL: between cycles the loop ends at Cancel / OK, the time limit or its share of it
        // (no new step begins); inside a cycle only Cancel / OK stops it with the soft limit (the
        // cycle finishes and is offered), with `hard` the limits too. A cycle Cancel cut short is
        // not offered (Cancel = the best variant kept so far).
        let loop_over = || loop_deadline().is_some_and(|d| ctl.limit.now() >= d);
        // Fair slots (sync-wait; user 2026-11-17 "free the slot"): before each cycle the run gives
        // its compute slot to a waiting run that is behind it (not begun yet, or fewer cycles
        // finished, [`Slots::turn`]) and goes on when it is the lowest waiter again; with fewer
        // engine threads than runs the runs so share the slots in cycles, every run begins at once
        // and every run can become stable while the loops run (a stable loop only waits for OK: a
        // dialog run never ends by itself at stable). Its own result does not change (the cycles
        // depend only on the run's state and its table views). Never past the time limit
        // (limit-wait: bounded waits): the loop stops at this check then, and a yield would wait for
        // a slot, unbounded by `[run] limit_grace_s`.
        let stable_seen = std::cell::Cell::new(false);
        let (yields, yield_s) = (std::cell::Cell::new(0usize), std::cell::Cell::new(0.0f64));
        // cycles finished (the fair order's clock) and the slot wait since the last cycle line
        let (done_cycles, turn_s) = (std::cell::Cell::new(0usize), std::cell::Cell::new(0.0f64));
        let mut stop = || {
            if !rstop.stop_now() {
                let stable = stable_seen.get();
                if stable {
                    ctl.test_point("stable yield check");
                }
                let t_y = Instant::now();
                if !ctl.over_limit() && gate.1.slots.turn(done_cycles.get(), gate.0) {
                    let w = t_y.elapsed().as_secs_f64();
                    turn_s.set(turn_s.get() + w);
                    if stable {
                        ctl.test_point("stable slot given");
                        yields.set(yields.get() + 1);
                        yield_s.set(yield_s.get() + w);
                    }
                }
            }
            rstop.stop_now() || ctl.limit_reached() || loop_over()
        };
        // `[run] limit_grace_s`: past the limit and its grace the step stops at its next check (the
        // cycle it cut is not offered; the archive's best variant is kept). Read only after the limit
        // passed, so a run without a limit takes the same moves in the same order.
        let mut inner = || ctl.test_point("loop move") || rstop.stop_now() || (ctl.limit.cuts() && ctl.limit.note_cut_in(CutStep::Plan)) || (ctl.limit.grace_over() && ctl.limit.note_grace()) || (!rstop.soft() && loop_over());
        let clock = || t_loop.elapsed().as_secs_f64();
        // M0: the progress dialog names the loop (tests/cancel_latency.rs waits for it).
        ctl.stage(rnd, rnds, "TopoR loop on the topology");
        // "Report stable live" (user 2026-11-17): the progress says "Routes stable" while the loop
        // still runs, so the dialog's OK (= Cancel) ends the loop there ("Cancel / OK", labelled
        // "stable" by route_topo); a dialog run never ends BY ITSELF at stable (finish_when_stable off).
        let live = gate.3;
        let total = nconn;
        let mut on_pick = |cycle: usize, pick: &Criteria, stable: bool| {
            done_cycles.set(cycle);
            stable_seen.set(stable);
            live(&LiveLoop { pick: *pick, planned, total, stable });
        };
        // sync-wait: one line per cycle to the run log (log.txt): timing and errors, nothing fed back
        let run_no = gate.0 + 1;
        let note = |n: &super::optimise::CycleNote| {
            let from = n.restart_from.map(|(r, c)| format!(", restart from run {} cycle {c}", r + 1)).unwrap_or_default();
            ctl.cycle_line(format!(
                "loop cycle: run {run_no}, cycle {}, at {:.2} s, cycle {:.3} s, table wait {:.3} s, slot wait {:.3} s, errors {} (shorts {}), pick errors {}, pick {:.1}{from}",
                n.cycle,
                ctl.limit.elapsed_s(),
                n.cycle_s,
                n.sync_s,
                turn_s.replace(0.0),
                n.errors,
                n.shorts,
                n.pick_errors,
                n.pick_value
            ));
        };
        let compat = sp.pre.key();
        let port = gate.1.table.as_ref().filter(|_| draw_row.is_none()).map(|t| Port { table: t, k: gate.0, compat, slots: &gate.1.slots, note: &note });
        let mut rep = if draw_row.is_some() {
            LoopReport { stop: "draw-only".into(), ..LoopReport::default() }
        } else {
            gate.1.slots.enter_loop();
            let rep = crate::control::in_loop_scope(|| optimise_shared(&mut sp, &mut arch, &params, &mut stop, &mut inner, &clock, &mut on_pick, port.as_ref().map(|p| p as &dyn Shared<LoopVar>)));
            gate.1.slots.leave_loop();
            let (idle_s, span_s, n_slots) = gate.1.slots.idle();
            ctl.cycle_line(format!(
                "loop slots: run {run_no} ended its loop after {} cycles; so far {:.1} % of the {n_slots} compute slots' time was idle while a loop ran ({idle_s:.1} slot-s of {:.1} s; [optimize] table_lag = {})",
                rep.cycles,
                100.0 * idle_s / (n_slots as f64 * span_s).max(1e-9),
                span_s,
                opts.table_lag
            ));
            rep
        };
        super::prof::mark("loop-end");
        if yields.get() > 0 {
            warnings.push(format!(
                "TopoR loop: stable after cycle {}, it gave its compute slot to a waiting run {} time(s) (fewer engine threads than runs) and waited {:.1} s for one again",
                rep.stable_at.unwrap_or(0),
                yields.get(),
                yield_s.get()
            ));
        }
        // The TopoR loop step ends here (its wait, when the limit fell in it); the pick and the cut
        // necks belong to the drawing of the picked variant.
        ctl.stage(rnd, rnds, "picking the variant to draw");
        ctl.test_point("loop ended");
        if ctl.limit.passed() && rep.dropped && !rstop.stop_now() {
            ctl.limit.note_cycle_dropped(); // a cycle the limit cut: the report names it whatever the wait
        }
        if rep.stop == "time limit" {
            rep.stop = if rstop.stop_now() { "Accept" } else if ctl.over_limit() { "time limit" } else { "loop_time_share" }.into();
        }
        let pick = arch.pick(&obj).expect("the initial plan is always archived");
        // M2 (6.1 draw once): the runs' picks are judged by their predicted criteria; only the
        // `[drawing] candidates` best are drawn (after Cancel / OK the best one).
        ctl.idle(); // waiting at the gate computes nothing: the soft limit names the runs still computing (F6)
        // TW3: the rows of the call's four bests are drawn ([`DrawGate::assign`]); a draw-only
        // round draws its own row.
        let skip_draw = if let Some(d) = draw_row {
            sp.restore(&d.row.var);
            drew_row = Some(d.clone());
            None
        } else {
            let mut rows = gate.1.assign(gate.0, compat, rstop.stop_now());
            if !rows.is_empty() && opts.draw_test_drawonly {
                // test hook (tests/topo_tw3_drawonly.rs): every row in a draw-only round, so the
                // draw-only path is compared with the in-round drawing of the same row
                sp.restore(&arch.items[pick].payload.var);
                extra_rows = std::mem::take(&mut rows);
                Some("draw_test_drawonly: its rows are drawn in draw-only rounds".to_string())
            } else if rows.is_empty() {
                sp.restore(&arch.items[pick].payload.var);
                Some(gate.1.why_not(rstop.stop_now()))
            } else {
                let first = rows.remove(0);
                sp.restore(&first.row.var);
                drew_row = Some(first);
                extra_rows = rows;
                None
            }
        };
        // time-limit-fix r2 (user 2026-11-22: the limit is optimizing time, the drawing afterwards is
        // not counted): the gate opened, every run has ended its loop and offered its pick; the final
        // drawing (the picked variants and their stitching) runs off the clock. The
        // first run here stops the clock (idempotent); a draw-only round finds it stopped.
        if opts.timeout_scope != "all" {
            ctl.limit.enter_drawing();
        }
        if super::prof::on() {
            // site-price-cost: the size of the packer's point_free memo (entries; key 32 B + value 8 B).
            let n = packer.point_free_memo_len();
            super::prof::note("point_free_memo", serde_json::json!({"entries": n, "payload_bytes": 40 * n}));
        }
        drop(sp);
        if crate::dbg::on("TOPO_LOOPDBG") {
            let dirs = dirs_of(&st);
            let cm = CapModel::new(&st, packer, &dirs, &lr.events, bottom, overflow_mm);
            eprintln!("LOOPDBG[{}] pick: violations {:?} nosite {} overfull {} unlayerable {} forced {}", opts.seed, cm.violations(), cm.nosite(), cm.overfull(), lr.unlayerable.len(), forced.borrow().len());
            for w in (0..st.wires.len()).filter(|&w| st.wires[w].alive && w < lr.events.len() && !lr.events[w].is_empty()) {
                eprintln!("LOOPDBG[{}] pick via {}", opts.seed, cm.nosite_debug(w, &lr.events[w]));
            }
            for (e, l) in cm.overfull_list() {
                eprintln!("LOOPDBG[{}] pick over-full edge {e} layer {l}", opts.seed);
            }
        }
        st.cross_vias = cross_vias0;
        st.layers_now.clear();
        st.site_rooms = None;
        st.site_k.clear();
        let loop_s = t_loop.elapsed().as_secs_f64();
        let time_hit = rep.stop == "time limit" || rep.stop == "loop_time_share";
        loop_end = Some(LoopEnd { stable: rep.stable_at.is_some(), stopped_stable: rep.stop == "stable", time_hit, relay_stop: rep.stop == "re-lay budget", share_stop: rep.stop == "loop_time_share", cycles: rep.cycles, at_s: ctl.limit.elapsed_s() });
        let pc = arch.items[pick].crit;
        let table = table_text(&arch.table(Some(pick), &obj), &obj);
        // TW3: the restarts whose descent then gave the shared table a new row (before the next
        // restart of this run, or its end).
        let restarts_new_row = gate.1.table.as_ref().filter(|_| draw_row.is_none()).map_or(0, |t| {
            let cs: Vec<usize> = rep.restart_from.iter().map(|r| r.0).collect();
            (0..cs.len()).filter(|&i| t.accepted_in(gate.0, cs[i], cs.get(i + 1).copied().unwrap_or(usize::MAX)) > 0).count()
        });
        let lf = LoopFacts { rep: &rep, arch: &arch, pick, pc, table: &table, opts, ctl, run: gate.0, loop_s, restarts_new_row, viol_mm, judge_local, local_check, lctr, time_hit, share };
        let (lines, judge) = loop_report_lines(&lf);
        loop_counts.push(judge);
        warnings.extend(lines);
        loop_json = Some(loop_report_json(&lf));
        if let Some(r) = crep.as_mut() {
            r.stage("after the TopoR loop", &st, &lr.events, packer, bottom, &|w| conn_of_wire(&wire_conn, conn_of, w));
        }
        tlog("TopoR loop", t_loop);
        // TW7 A (`TOPO_PATDBG`, debug): per wire of the loop's pick with a projected detour over
        // 1.5, the patterns it takes part in (every detector), so
        // each detour of a run can be attributed to a detector (docs/dev/design/tw7-moves.md A).
        if crate::dbg::on("TOPO_PATDBG") {
            patdbg(model, &st, &lr.unlayerable_pairs, opts.seed);
        }
        // The one drawing of the loop's pick runs to its end (soft limit: nothing cuts it; hard:
        // the time limit); a run whose pick another run draws stops here, before any copper.
        if let Some(why) = skip_draw {
            // TW3-R5: the loop ran, only its pick is drawn elsewhere: its counters go on to the rows this run draws.
            let mut ro = RoundOut { extra: extra_rows, ..RoundOut::not_drawn(model, opts, Some(why), None, loop_end) };
            ro.result.warnings.extend(loop_counts.iter().cloned());
            ro.loop_counts = loop_counts;
            return ro;
        }
        rstop.draw_through.set(true);
    }
    let ps = PlanState { st, wire_conn, lr, reroutes, ripped_total, out, timed_out };
    draw_phase(&ri, PlanOut { cx, ps, tally, term_over, swaps, plane_reqs, prio_w, crep, w_def }, LoopOut { warnings, loop_counts, loop_json, drew_row, extra_rows, loop_end })
}

/// D7: realise every coupled pair connection of `out`: the lead's drawn centre line becomes the P
/// and N tracks ([`diffpair::realise`]), checked against the real model and all other copper; the N
/// connection gets its copper, both get their violations, the lead its statistics and the pair
/// factors' events (also pushed to `necking`, the report's factor findings). The lead's own
/// necking events (the envelope narrowed at its pads: the fan-out zone) are dropped. Returns the
/// report lines. O(pair connections x zip candidates x checker queries).
#[allow(clippy::too_many_arguments)]
fn realise_pairs(model: &BoardModel, opts: &Options, pairs: &Pairs, out: &mut [Outcome], necking: &mut Vec<(usize, Event)>, octi: bool, checker: &Checker, dec: &crate::decompose::Decomposition) -> Vec<String> {
    let mut lines = Vec::new();
    let mut idx = crate::check::ItemIndex::new(checker.cell());
    for (ci, o) in out.iter().enumerate() {
        if o.routed && !pairs.lead.contains_key(&ci) && !pairs.carried.contains_key(&ci) {
            for it in &o.items {
                idx.insert(it);
            }
        }
    }
    necking.retain(|(ci, ev)| !(pairs.lead.contains_key(ci) && matches!(ev, Event::Necking { .. })));
    let ctx = diffpair::Ctx { model, opts, checker, octi };
    let label = |p: usize| model.pads.get(p).map_or("?".to_string(), |x| format!("{}.{}", x.ref_, x.number));
    for (&cp_ci, &(k, cn)) in &pairs.lead {
        let cp = &pairs.coupled[k];
        let r = &cp.rule;
        if !out[cp_ci].routed {
            let why = out[cp_ci].reason.clone();
            fail(out, cn, format!("diff pair: its {} connection is not routed ({why})", r.p_name));
            continue;
        }
        let (mut pa, mut pb) = out[cp_ci].ends;
        let runs = out[cp_ci].runs.clone();
        // The runs go from the wire's first end; the connection report keeps its own order.
        if let (Some(f), Some(pbp)) = (runs.first().and_then(|r| r.1.first()), model.pads.get(pb)) {
            if model.pads.get(pa).is_some_and(|x| (x.center.to_vec2() - *f).len() > (pbp.center.to_vec2() - *f).len()) {
                std::mem::swap(&mut pa, &mut pb);
            }
        }
        let (Some(&na), Some(&nb)) = (cp.partner.get(&pa), cp.partner.get(&pb)) else {
            fail(out, cn, format!("diff pair: the {} wire does not end at the pair's pads", r.p_name));
            out[cp_ci].routed = false;
            out[cp_ci].reason = "diff pair: the pair's wire does not end at its pads".into();
            out[cp_ci].kind = FailKind::Other;
            out[cp_ci].items.clear();
            continue;
        };
        let pt = |p: usize| model.pads[p].center.to_vec2();
        let long = |a: usize, b: usize| diffpair::pad_long(&model.pads[a]).max(diffpair::pad_long(&model.pads[b]));
        let (ea, eb) = (diffpair::Ends { p: pt(pa), n: pt(na), long: long(pa, na) }, diffpair::Ends { p: pt(pb), n: pt(nb), long: long(pb, nb) });
        // Centred on the pad pairs first; the centre line as drawn when its violations price lower
        // (graded by violation size, shorts at `short_weight`: [`diffpair::viol_price`]).
        let score = |rz: &diffpair::Realised| {
            diffpair::viol_price(&ctx, &idx, &rz.p_items, None) + diffpair::viol_price(&ctx, &idx, &rz.n_items, Some(&diffpair::index_of(&ctx, &rz.p_items)))
        };
        let rc = diffpair::realise(&ctx, cp, &runs, ea, eb, &idx, true);
        let sc = score(&rc);
        let rz = if sc == 0.0 {
            rc
        } else {
            let ru = diffpair::realise(&ctx, cp, &runs, ea, eb, &idx, false);
            let su = score(&ru);
            if su < sc - diffpair::PRICE_TOL { ru } else { rc }
        };
        let dp_src = |mut v: Vec<draw::Viol>| {
            for x in v.iter_mut() {
                x.src.mech = "diff_pair";
            }
            v
        };
        let vp = dp_src(diffpair::check(&ctx, &idx, &rz.p_items));
        for it in &rz.p_items {
            idx.insert(it);
        }
        let vn = dp_src(diffpair::check(&ctx, &idx, &rz.n_items));
        for it in &rz.n_items {
            idx.insert(it);
        }
        let st = &rz.stats;
        let layers = out[cp_ci].layers.clone();
        {
            let o = &mut out[cp_ci];
            o.items = rz.p_items.clone();
            o.vias = rz.p_vias.clone();
            o.length_nm = st.length_p;
            o.viol = vp;
            o.neck_nm = 0.0;
            o.neck_n = 0;
            o.neck_w = None;
        }
        {
            let ghost = out[cn].ghost_nm;
            let o = &mut out[cn];
            o.routed = true;
            o.reason.clear();
            o.kind = FailKind::Other;
            o.items = rz.n_items.clone();
            o.vias = rz.n_vias.clone();
            o.length_nm = st.length_n;
            o.layers = layers;
            o.viol = vn;
            o.ghost_nm = ghost;
        }
        // Pair factors (graded) and the report.
        let len = st.length_p.max(st.length_n);
        let unc = (len - st.coupled).max(0.0);
        let mut evs = vec![
            Event::DpUncoupled { mm: unc / MM, max_mm: r.max_uncoupled as f64 / MM },
            Event::DpSkew { mm: st.skew / MM, max_mm: r.max_skew as f64 / MM },
        ];
        if st.gap_dev_len > 0.0 {
            evs.push(Event::DpGapDeviation { mm: st.gap_dev_len / MM, dev_mm: st.gap_dev_max / MM, tol_mm: r.tolerance as f64 / MM });
        }
        if st.polarity_cross {
            evs.push(Event::DpPolarityCross { at: pt(pb) });
        }
        for ev in &evs {
            necking.push((cp_ci, ev.clone()));
        }
        out[cp_ci].dp_events = evs;
        out[cp_ci].dp = Some(diffpair::ConnStats { conn_n: cn, ..st.clone() });
        lines.push(format!(
            "diff pair {} / {} {} -> {}: length P {:.3} mm, N {:.3} mm, skew {:+.3} mm (bend estimate {:+.3}), coupled {:.1} % ({:.3} mm) at gap {:.3} mm{}, uncoupled at {} P {:.3} / N {:.3} mm, at {} P {:.3} / N {:.3} mm{}, vias {} / {}{}",
            r.p_name,
            r.n_name,
            label(pa),
            label(pb),
            st.length_p / MM,
            st.length_n / MM,
            st.skew / MM,
            st.skew_estimate / MM,
            st.coupled_pct,
            st.coupled / MM,
            r.gap as f64 / MM,
            if st.gap_dev_len > 0.0 { format!(" ({:.3} mm parallel at a gap up to {:.3} mm off)", st.gap_dev_len / MM, st.gap_dev_max / MM) } else { " (gap held)".into() },
            label(pa),
            st.fan_start[0] / MM,
            st.fan_start[1] / MM,
            label(pb),
            st.fan_end[0] / MM,
            st.fan_end[1] / MM,
            if st.fan_vias > 0.0 { format!(", at via pairs {:.3} mm", st.fan_vias / MM) } else { String::new() },
            st.vias_p,
            st.vias_n,
            if st.polarity_cross { "; POLARITY: P and N swap sides between the ends" } else { "" },
        ));
        // KiCad's own wording, only where a matching custom rule exists (doc section 6.4).
        if r.max_uncoupled > 0 && unc > r.max_uncoupled as f64 {
            lines.push(format!("Differential uncoupled length too long ({} maximum uncoupled length {:.4} mm; actual {:.4} mm): {} / {} {} -> {}", r.rule_uncoupled, r.max_uncoupled as f64 / MM, unc / MM, r.p_name, r.n_name, label(pa), label(pb)));
        }
        if r.max_skew > 0 && st.skew.abs() > r.max_skew as f64 {
            lines.push(format!("Skew between tracks out of range (rule '{}' max skew {:.4} mm; actual {:.4} mm): {} / {} {} -> {}", r.rule_skew, r.max_skew as f64 / MM, st.skew.abs() / MM, r.p_name, r.n_name, label(pa), label(pb)));
        }
        if !r.rule_gap.is_empty() && st.gap_dev_len > 0.0 {
            let actual = r.gap as f64 + st.gap_dev_max;
            if r.gap_max > 0 && actual > r.gap_max as f64 {
                lines.push(format!("Differential pair gap out of range ({} maximum gap {:.4} mm; actual {:.4} mm): {} / {}", r.rule_gap, r.gap_max as f64 / MM, actual / MM, r.p_name, r.n_name));
            }
        }
    }
    // Connection pairs routed as two single tracks (P and N swap sides, a pin between): their vias are unpaired.
    for &(ip, jn, ri, why) in &pairs.single {
        let r = &model.rules.diff_pairs[ri];
        let (vp, vn) = (out[ip].vias.len(), out[jn].vias.len());
        if out[ip].routed && out[jn].routed {
            lines.push(format!(
                "diff pair {} / {} {} -> {}: routed as two single tracks ({why}), length P {:.3} mm, N {:.3} mm, skew {:+.3} mm, vias {vp} / {vn}",
                r.p_name, r.n_name, dec.connections[ip].from.label, dec.connections[ip].to.label, out[ip].length_nm / MM, out[jn].length_nm / MM, (out[ip].length_nm - out[jn].length_nm) / MM
            ));
            let ev = Event::DpViaUnpaired { count: vp.abs_diff(vn) as u32 };
            if vp != vn {
                necking.push((ip, ev.clone()));
                out[ip].dp_events.push(ev);
            }
        }
    }
    lines
}

/// Seed of a fluctuation stream: the run's seed, the whole-route round and the stage.
fn seed_of(seed: u64, round: usize, stage: usize) -> u64 {
    seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ ((round as u64) << 32) ^ stage as u64
}

/// TW7 A debug dump (`TOPO_PATDBG`): one line per live wire whose projected length is over 1.5
/// times its straight distance, with every pattern it takes part in ([`super::xrules`]: terminal
/// clinch, double crossing, unlayerable, U-clinch, mutual evasion; `loop` = a same-net wire whose
/// projection crosses it) and the other wire's net. Read-only. O(detectors).
fn patdbg(model: &BoardModel, st: &State, unlayerable: &[(WireId, WireId)], seed: u64) {
    use super::xrules::{self as xr, Kind, Pair};
    let mut pairs: Vec<Pair> = xr::terminal_clinches(st);
    pairs.extend(xr::double_crossings(st));
    pairs.extend(unlayerable.iter().map(|&(a, b)| Pair { first: a.min(b), second: a.max(b), kind: Kind::Unlayerable }));
    let uc = xr::u_clinches(st, &|_| false);
    pairs.extend(xr::mutual_evasions(st, &uc));
    pairs.extend(uc);
    let loops = xr::same_net_loops(st);
    let name = |w: WireId| model.net_name(st.wires[w].net).map_or_else(|| st.wires[w].net.to_string(), String::from);
    let mm = |v: crate::geom::Vec2| format!("({:.2},{:.2})", v.x / 1e6, -v.y / 1e6);
    for (w, r, with) in xr::attribute(st, &pairs, &loops, 1.5) {
        let wi = &st.wires[w];
        let kinds: Vec<String> = with.iter().map(|&(k, o)| format!("{}:{}", k.map_or("loop", Kind::name), name(o))).collect();
        eprintln!("PATDBG[{seed}] wire {w} net {} {}-{} ratio {r:.2} patterns [{}]", name(w), mm(st.proj.pos[wi.a]), mm(st.proj.pos[wi.b]), kinds.join(", "));
    }
}

#[cfg(test)]
mod tests {
    /// draw-loss-shorts r9 (bh26 USB_VBUS holes_co_located): own-net vias on one spot are one via
    /// in the result (the larger kept, at the first one's place in the list); another net, another
    /// spot or other layers stay separate.
    #[test]
    fn co_located_own_net_vias_are_one_shared_via() {
        use crate::model::{Item, Pt, ViaItem};
        let via = |net: i32, x: i64, d: i64, layers: Vec<u32>| Item::Via(ViaItem { kind: "via".into(), net, at: Pt { x, y: 7 }, d, drill: 300_000, layers, group: None, wire: None });
        let (mut items, mut seen) = (Vec::new(), std::collections::BTreeMap::new());
        let pushed: Vec<bool> = [via(1, 0, 560_000, vec![]), via(2, 0, 560_000, vec![]), via(1, 0, 800_000, vec![]), via(1, 1, 560_000, vec![]), via(1, 0, 600_000, vec![0, 1]), via(1, 0, 560_000, vec![])].iter().map(|it| super::push_shared(&mut items, &mut seen, it)).collect();
        assert_eq!(pushed, [true, true, false, true, true, false]);
        let d: Vec<i64> = items.iter().map(|it| if let Item::Via(v) = it { v.d } else { 0 }).collect();
        assert_eq!(d, [800_000, 560_000, 560_000, 600_000], "the larger shared via stays first");
    }

    /// draw-loss-shorts r9/r11 (verifier mutant V5): two connections of one net with a via on the
    /// same spot are one via in the result AND one in the totals (`tot_vias`), as the report sums
    /// `r.vias` per connection and takes the shared one off again.
    #[test]
    fn a_shared_via_counts_once_in_the_totals() {
        use crate::model::{Item, Pt, ViaItem};
        let pad = |i: usize, x: i64| format!(r#"{{"uuid":"p{i}","ref":"R{i}","number":"1","net":1,"attr":"smd","center":[{x},6000000],"rotation_deg":0.0,"layers":[0],"shapes":{{"0":{{"kind":"rect","w":1000000,"h":1000000}}}}}}"#);
        let s = format!(
            r#"{{"units":"nm","board":"t","layers":[{{"id":0,"name":"F.Cu","kind":"signal","routable":true}},{{"id":2,"name":"B.Cu","kind":"signal","routable":true}}],
            "nets":[{{"code":1,"name":"N"}}],"pads":[{},{},{}],"kept":[],"vias":[],"outline":[],
            "rules":{{"default":{{"clearance":200000,"width":250000}},"min_connection":127000,"max_error":5000,"per_net":{{}}}}}}"#,
            pad(0, 3_000_000),
            pad(1, 12_000_000),
            pad(2, 21_000_000)
        );
        let m = BoardModel::from_json(&s).expect("model");
        let opts = Options::default();
        let dec = crate::decompose::decompose(&m, &opts, &[0, 2]);
        assert_eq!(dec.connections.len(), 2, "three pads, two connections");
        let via = |layers: Vec<u32>| Item::Via(ViaItem { kind: "via".into(), net: 1, at: Pt { x: 7_000_000, y: 7_000_000 }, d: 600_000, drill: 300_000, layers, group: None, wire: None });
        let sz = crate::vias::ViaSize { d: 600_000, drill: 300_000 };
        let mk = || Outcome { routed: true, items: vec![via(vec![])], vias: vec![(Vec2 { x: 7e6, y: -7e6 }, sz)], layers: vec![0, 2], ..Outcome::default() };
        let out = vec![mk(), mk()];
        let (reg, _) = Registry::from_config(standard_factors(), &opts.factors);
        let a = super::assemble(&m, &dec, &out, &BTreeMap::new(), 0, &reg);
        assert_eq!(a.items.iter().filter(|it| matches!(it, Item::Via(_))).count(), 1, "one shared via");
        assert_eq!(a.tot_vias, 1, "and it counts once");
    }

    /// CB-1 RB-1: a connection settled again (the never-drop junction join re-settles a drawn
    /// branch) keeps ONE copy of its necking events, and a settled connection that fails after
    /// all (a lost tree branch) keeps none; another connection's events stay. Before the fix the
    /// second settle doubled them (criteria and warnings counted them twice) and the lost branch
    /// kept them.
    #[test]
    fn a_resettled_or_lost_connection_keeps_one_or_no_copy_of_its_events() {
        let pad = |i: usize, x: i64| format!(r#"{{"uuid":"p{i}","ref":"R{i}","number":"1","net":1,"attr":"smd","center":[{x},6000000],"rotation_deg":0.0,"layers":[0],"shapes":{{"0":{{"kind":"rect","w":1000000,"h":1000000}}}}}}"#);
        let s = format!(
            r#"{{"units":"nm","board":"t","layers":[{{"id":0,"name":"F.Cu","kind":"signal","routable":true}},{{"id":2,"name":"B.Cu","kind":"signal","routable":true}}],
            "nets":[{{"code":1,"name":"N"}}],"pads":[{},{}],"kept":[],"vias":[],
            "outline":[{{"kind":"seg","a":[0,0],"b":[20000000,0]}},{{"kind":"seg","a":[20000000,0],"b":[20000000,12000000]}},{{"kind":"seg","a":[20000000,12000000],"b":[0,12000000]}},{{"kind":"seg","a":[0,12000000],"b":[0,0]}}],
            "rules":{{"default":{{"clearance":200000,"width":250000}},"min_connection":127000,"max_error":5000,"per_net":{{}}}}}}"#,
            pad(0, 3_000_000),
            pad(1, 17_000_000)
        );
        let m = BoardModel::from_json(&s).expect("model");
        let b = board::build(&m, &BuildOpts { steiner_mm: 0.0, ..BuildOpts::default() }).expect("board");
        let mut st = State::new(&b.proj);
        let c = b.connections(&m)[0];
        st.route_conn(&c, &InitWeights::default(), 1.0).expect("routes");
        let wo = WireOut { wire: 0, ok: true, necks: vec![(Vec2 { x: 5e6, y: -6e6 }, 1.5e5, 1e6)], ..WireOut::default() };
        let mut out = vec![Outcome::default(), Outcome::default()];
        let other = (1, Event::AcuteBend { wire: 9, at: Vec2::default(), interior_deg: 30.0 });
        let mut necking = vec![other.clone()];
        let of = |n: &[(usize, Event)], ci: usize| n.iter().filter(|(c, _)| *c == ci).count();
        super::settle(false, &mut out, &mut necking, 0, 0, &wo, &b, &st, 250_000.0);
        assert_eq!(of(&necking, 0), 1, "premise: one necked stretch, one event");
        super::settle(false, &mut out, &mut necking, 0, 0, &wo, &b, &st, 250_000.0);
        assert_eq!(of(&necking, 0), 1, "settled again: still one copy");
        super::unsettle(&mut out, &mut necking, 0, "drawing: lost branch");
        assert_eq!(of(&necking, 0), 0, "a lost connection keeps no events");
        assert!(!out[0].routed && out[0].reason == "drawing: lost branch", "{:?}", out[0].reason);
        assert_eq!(necking.len(), 1, "the other connection's event stays");
    }

    /// draw-loss-shorts D (r6): a via in planned room pays a graded short: 0 with room to spare
    /// and at room 0, growing with the deficit (continuous from 0, near a full violation's amount
    /// a few um in, deeper and wider costs more).
    #[test]
    fn room_short_is_graded_in_the_planned_room_deficit() {
        use super::super::viaopt::room_short as r;
        assert_eq!(r(1e5, 8e5), 0.0, "room to spare: no short");
        assert_eq!(r(0.0, 8e5), 0.0, "room 0: no short");
        let (a, b, c) = (r(-1.0, 8e5), r(-2e4, 8e5), r(-1e5, 8e5));
        assert!(0.0 < a && a < 0.01, "continuous at room 0: {a}");
        assert!(a < b && b < c, "grows with the deficit: {a} {b} {c}");
        assert!(c > 0.99 * crate::topo::factors::violation_amount(1e5, 8e5), "a 0.1 mm deficit is a full short: {c}");
        assert!(r(-1e5, 9e5) > c, "a larger via over the same deficit costs more");
    }

    /// draw-loss-shorts r5 (lead 2026-11-27: report per net which vias shrink and why): one entry
    /// per net, sizes and reason, the counts and the net total.
    #[test]
    fn shrunk_vias_text_lists_each_net_size_and_reason() {
        use crate::topo::draw::{SHRINK_FORCED, SHRINK_NO_SITE, SHRINK_ROOM, SHRINK_SEARCH_ROOM};
        let mut per = std::collections::BTreeMap::new();
        per.insert(("VIN5V".to_string(), 900_000, 560_000, SHRINK_ROOM), 2usize);
        per.insert(("VIN5V".to_string(), 900_000, 560_000, SHRINK_NO_SITE), 1);
        per.insert(("SDA".to_string(), 800_000, 560_000, SHRINK_SEARCH_ROOM), 1);
        per.insert(("SCL".to_string(), 800_000, 400_000, SHRINK_FORCED), 1);
        let t = super::shrunk_text(5, &per);
        assert!(t.starts_with("vias smaller than the net class via ([drawing] via_size_room, via_search_room, via_shrink_price): 5 on 3 nets: "), "{t}");
        assert!(t.contains("VIN5V 0.90->0.56 mm x2 (the class via takes a trace's planned room at the plan's site)"), "{t}");
        assert!(t.contains("VIN5V 0.90->0.56 mm x1 (no legal site for the class via)"), "{t}");
        assert!(t.contains("SDA 0.80->0.56 mm x1 (the class via's best site takes a trace's planned room)"), "{t}");
        assert!(t.contains("SCL 0.80->0.40 mm x1 (forced via (no legal site of any size))"), "{t}");
    }

    /// pick-necks r3: the necking decider is named in the round line (not "necking +9").
    #[test]
    fn round_delta_names_the_necking_in_mm_eq() {
        assert_eq!(super::round_delta(("necking", 9.0)), "necking +9.0 mm-eq");
        assert_eq!(super::round_delta(("vias", -2.0)), "vias -2");
    }

    /// neck-regrow (lead 2026-11-26): only a neck over the whole wire of a wire wider than the
    /// default is a supply whole-wire neck.
    #[test]
    fn whole_supply_neck_needs_the_whole_wire_and_a_supply_width() {
        use super::whole_supply_neck as f;
        let (dflt, wire) = (250_000.0, 10_000_000.0);
        assert!(f(500_000.0, 300_000.0, wire, wire, dflt));
        assert!(f(500_000.0, 300_000.0, wire - 999.0, wire, dflt), "within 1 um of the wire's length");
        assert!(!f(500_000.0, 300_000.0, wire - 1_001.0, wire, dflt), "a neck short of the wire");
        assert!(!f(250_000.0, 127_000.0, wire, wire, dflt), "a default-width wire");
        assert!(!f(250_000.4, 127_000.0, wire, wire, dflt), "within 0.5 nm of the default");
        assert!(f(250_400.0, 127_000.0, wire, wire, dflt), "0.4 um above the default is wider");
        assert!(!f(500_000.0, 499_999.6, wire, wire, dflt), "no neck (within 0.5 nm of the width)");
    }

    #[test]
    fn sketch_of_carries_the_violation_places_it_is_given() {
        let viols = vec![
            crate::route::ViolationReport { at: [1_000, 2_000], ..Default::default() },
            crate::route::ViolationReport { at: [-3_000, 4_000], ..Default::default() },
        ];
        let at = super::places_of(&viols);
        assert_eq!(at, vec![[1_000, 2_000], [-3_000, 4_000]]);
        let c = Criteria { errors: 2, violations: 2, ..Default::default() };
        let sk = super::sketch_of(1, 3, "copper", &c, Vec::new(), at.clone());
        assert_eq!((sk.errors, sk.errors_at.clone()), (2, at));
        // plan-dots: a plan sketch carries the places it is given (its plan's, `compass::plan_places`)
        assert_eq!(super::sketch_of(1, 0, "plan", &c, Vec::new(), vec![[5, 6]]).errors_at, vec![[5, 6]]);
        // an older sketch JSON without the field still parses
        let js = serde_json::to_string(&sk).unwrap().replace(",\"errors_at\":[[1000,2000],[-3000,4000]]", "");
        assert!(serde_json::from_str::<crate::control::Sketch>(&js).unwrap().errors_at.is_empty());
    }

    /// forced-draw (T5): the never-drop octilinear line, every case of its text: no line with the
    /// octilinear style off or no forced run; the counts of each candidate kind summed; zero and
    /// nonzero free-angle counts.
    #[test]
    fn forced_free_line_counts_every_forced_run() {
        let mut s = super::draw::DrawStats::default();
        assert_eq!(super::forced_free_line(true, &s), None, "no forced run, no line");
        s.forced_relaxed = 2;
        s.forced_funnel = 1;
        s.forced_attempt = 1;
        assert_eq!(super::forced_free_line(false, &s), None, "octilinear style off, no line");
        assert_eq!(
            super::forced_free_line(true, &s).as_deref(),
            Some("never drop, octilinear: 0 of 4 forced runs drawn in their octilinear form; 0 forced runs keep 0 free-angle stretches (0.0 mm), where the octilinear form costs more violation price or there is none (a layer change for them is the plan's decision)")
        );
        s.forced_octi = 3;
        s.forced_free_runs = 1;
        s.forced_free_stretches = 2;
        s.forced_free_mm = 12.34;
        let line = super::forced_free_line(true, &s).expect("a line");
        assert!(line.starts_with("never drop, octilinear: 3 of 4 forced runs drawn in their octilinear form; 1 forced runs keep 2 free-angle stretches (12.3 mm)"), "{line}");
    }

    /// neck-regrow r6: the neck-profile line, both cases of its text (no join: no line).
    #[test]
    fn mono_line_names_the_joined_necks() {
        let mut s = super::draw::DrawStats::default();
        assert_eq!(super::mono_line(&s), None);
        s.mono_wires = 2;
        s.mono_mm = 12.345;
        assert_eq!(
            super::mono_line(&s).as_deref(),
            Some("neck profile (never wider again after a neck): 2 wire drawings that would widen again after a neck (necks at both ends, or a neck in mid-run) were narrowed on to one end, one neck stretch per wire (12.35 mm narrowed)")
        );
        s.mono_stubs = 1;
        assert!(super::mono_line(&s).unwrap().ends_with("(12.35 mm narrowed); 1 narrowed pad-end stubs moved out of KiCad's in-pad delete (the trace keeps its pad-centre end)"));
    }

    #[test]
    fn the_wait_line_is_true_for_every_case() {
        let loop_ = WaitFacts { step: "TopoR loop on the topology".into(), grace_s: Some(30.0), draw_grace_s: Some(60.0), wait_s: 2.0, ..WaitFacts::default() };
        let l = wait_line(&loop_);
        assert!(l.starts_with("time limit wait: the limit was reached during TopoR loop on the topology (part of the TopoR loop); waited 2.0 s"), "{l}");
        assert!(l.contains("finished within [run] limit_grace_s = 30 s"), "{l}");
        let past = wait_line(&WaitFacts { wait_s: 31.5, ..loop_.clone() });
        assert!(past.contains("ran past [run] limit_grace_s = 30 s") && !past.contains("finished within"), "{past}");
        let hit = wait_line(&WaitFacts { wait_s: 30.2, grace_hit: true, cycle_dropped: true, ..loop_.clone() });
        assert!(hit.contains("limit_grace_s = 30 s ran out") && hit.contains("was dropped"), "{hit}");
        let half = wait_line(&WaitFacts { grace_s: Some(0.5), wait_s: 0.7, grace_hit: true, cycle_dropped: true, ..loop_.clone() });
        assert!(half.contains("limit_grace_s = 0.5 s ran out"), "{half}");
        let unb = wait_line(&WaitFacts { grace_s: None, ..loop_.clone() });
        assert!(unb.contains("unbounded"), "{unb}");
        // the overrun cap (grace not hit) is not called a grace run-out
        let cap = wait_line(&WaitFacts { cap_hit: true, cycle_dropped: true, step_cut: true, ..loop_.clone() });
        assert!(cap.contains("overrun cap") && cap.contains("was dropped") && !cap.contains("ran out") && cap.contains("that step stopped after"), "{cap}");
        // hard mode: cut, or no stop check left; never "the soft limit"
        let hard = wait_line(&WaitFacts { hard: true, step: "projection of the board".into(), step_cut: true, cut_words: "a planning step".into(), ..loop_.clone() });
        assert!(hard.contains("timeout_mode = hard: the limit cut this step") && hard.contains("(part of the initial routing)") && hard.contains("a planning step"), "{hard}");
        let hard_end = wait_line(&WaitFacts { hard: true, step: "fuse and polish".into(), ..loop_.clone() });
        assert!(hard_end.contains("did not cut this step") && !hard_end.contains("soft limit"), "{hard_end}");
        // soft, the initial routing: runs to its end
        let init = wait_line(&WaitFacts { step: "topological search".into(), ..loop_.clone() });
        assert!(init.contains("(part of the initial routing)") && init.contains("soft limit lets this step run to its end"), "{init}");
        // limit-p3p4: the layer assignment after the topological search, bounded by limit_grace_s
        let plan = WaitFacts { step: super::PLAN_READY_STAGE.into(), ..loop_.clone() };
        let p = wait_line(&plan);
        assert!(p.contains("(part of the initial routing)") && p.contains("(P3/P4) finished within [run] limit_grace_s = 30 s"), "{p}");
        let pp = wait_line(&WaitFacts { wait_s: 31.5, ..plan.clone() });
        assert!(pp.contains("(P3/P4) ran past [run] limit_grace_s = 30 s"), "{pp}");
        let ph = wait_line(&WaitFacts { wait_s: 30.2, grace_hit: true, ..plan.clone() });
        assert!(ph.contains("limit_grace_s = 30 s ran out") && ph.contains("the plan so far (every connection placed) was kept and drawn") && !ph.contains("dropped"), "{ph}");
        let pu = wait_line(&WaitFacts { grace_s: None, ..plan.clone() });
        assert!(pu.contains("unbounded") && pu.contains("(P3/P4) ran to their end"), "{pu}");
        let pm = wait_line(&WaitFacts { step: format!("run 2: {}; run 3: topological search", super::PLAN_READY_STAGE), grace_hit: true, ..plan.clone() });
        assert!(pm.contains("(P3/P4) stopped at their next check"), "{pm}");
        // hard mode keeps its own text
        let phard = wait_line(&WaitFacts { hard: true, step_cut: true, grace_hit: true, ..plan.clone() });
        assert!(phard.contains("timeout_mode = hard: the limit cut this step") && !phard.contains("ran out"), "{phard}");
        // the stage before the plan-ready words came first counts the same
        let old = wait_line(&WaitFacts { step: "layer assignment, rip-up and reroute".into(), grace_hit: true, ..plan.clone() });
        assert!(old.contains("(P3/P4) stopped at their next check"), "{old}");
        // the drawing: its bound
        let draw = WaitFacts { step: "drawing the traces".into(), ..loop_.clone() };
        let d = wait_line(&draw);
        assert!(d.contains("(part of the drawing)") && d.contains("every wire was drawn") && d.contains("within [run] drawing_grace_s = 60 s"), "{d}");
        let dh = wait_line(&WaitFacts { draw_grace_hit: true, draw_grace_erbs: 3, ..draw.clone() });
        assert!(dh.contains("drawing_grace_s = 60 s ran out") && dh.contains("3 wire(s) drawn the sequential way") && dh.contains("(ERBS;"), "{dh}");
        let dof = wait_line(&WaitFacts { draw_grace_hit: true, off_clock: true, ..draw.clone() });
        assert!(dof.contains("(ERBS, straightening, fuse, octilinear polish)"), "{dof}");
        let du = wait_line(&WaitFacts { draw_grace_s: None, ..draw.clone() });
        assert!(du.contains("drawing_grace_s is unbounded"), "{du}");
        // a limit in the loop, then the drawing bound ran out in the drawing after it
        let then = wait_line(&WaitFacts { draw_grace_hit: true, ..loop_.clone() });
        assert!(then.contains("finished within [run] limit_grace_s") && then.contains("; then the drawing: every wire was drawn; [run] drawing_grace_s = 60 s ran out"), "{then}");
        // a dropped cycle that is also a drawing step keeps the drawing bound's note (defensive)
        let dd = wait_line(&WaitFacts { cycle_dropped: true, draw_grace_hit: true, draw_grace_erbs: 2, ..draw.clone() });
        assert!(dd.contains("was dropped") && dd.contains("drawing_grace_s = 60 s ran out") && dd.contains("2 wire(s)"), "{dd}");
        let ddh = wait_line(&WaitFacts { cycle_dropped: true, hard: true, draw_grace_hit: true, ..draw.clone() });
        assert!(ddh.contains("was dropped") && ddh.contains("drawing_grace_s = 60 s ran out"), "{ddh}");
        // r5 finding 1: the bound ran out, then the cap cut the drawing of the traces: no "every wire was drawn"
        for dc in [WaitFacts { cycle_dropped: true, cap_hit: true, draw_grace_hit: true, draw_cut: true, ..draw.clone() }, WaitFacts { draw_grace_hit: true, draw_cut: true, ..loop_.clone() }] {
            let t = wait_line(&dc);
            assert!(t.contains("drawing_grace_s = 60 s ran out") && !t.contains("every wire was drawn") && t.contains("cut the drawing of the traces"), "{t}");
        }
        // a run of many
        let many = wait_line(&WaitFacts { step: "run 1: TopoR loop on the topology; run 2: topological search".into(), ..loop_.clone() });
        assert!(many.contains("(part of the TopoR loop)") && many.contains("finished within"), "{many}");
    }

    #[test]
    fn the_wait_line_comes_whenever_a_cycle_was_dropped_or_the_step_waited() {
        assert!(wait_line_due(true, 0.0004, false), "any wait is reported");
        assert!(wait_line_due(true, 0.0, true), "a dropped cycle is reported though the wait rounds to 0");
        assert!(!wait_line_due(true, 0.0, false));
        assert!(!wait_line_due(false, 5.0, true), "no limit reached: nothing to say");
    }

    use super::*;

    fn coord_obj() -> Objective {
        let o = Options::default();
        Objective::from_options(&o.objective, o.mm_per_via, &o.pick)
    }

    fn predicted(errors: usize) -> RunBest {
        RunBest { crit: Criteria { errors, ..Criteria::default() }, routed: 3, total: 3, cycle: 1 }
    }

    #[test]
    fn a_runs_stable_never_goes_back_in_the_progress() {
        // "Report stable live": the loop's live report, then the round's end (which knows only its
        // own meter) and the run's end; "Routes stable" stays on throughout (ui_wx: never goes back).
        let ctl = RunControl::new();
        let coord = Coord::new(&ctl, 1, coord_obj(), 1);
        assert!(!ctl.snapshot().stable);
        coord.report(0, |r| {
            r.stable = true;
            r.predicted = Some(predicted(0));
        });
        assert!(ctl.snapshot().stable);
        coord.ended(0, |r| r.stable = false, None);
        assert!(ctl.snapshot().stable, "the round's end cleared the live stable");
        coord.report(0, |r| r.done = true);
        assert!(ctl.snapshot().stable);
        // two runs: stable only when every run is stable or done
        let ctl = RunControl::new();
        let coord = Coord::new(&ctl, 2, coord_obj(), 1);
        coord.report(0, |r| {
            r.stable = true;
            r.predicted = Some(predicted(0));
        });
        assert!(!ctl.snapshot().stable);
        coord.report(1, |r| r.done = true);
        assert!(ctl.snapshot().stable);
    }

    /// User 2026-11-17: "Routes stable" (the button turns into OK) only once there is a pick to
    /// keep: a live stable without any pick (drawn or predicted) is not shown; the loop's predicted
    /// pick is Best so far until a pick is drawn, and the drawn one replaces it.
    #[test]
    fn routes_stable_waits_for_the_first_pick() {
        let ctl = RunControl::new();
        let coord = Coord::new(&ctl, 1, coord_obj(), 1);
        coord.report(0, |r| r.stable = true);
        let p = ctl.snapshot();
        assert!(!p.stable && p.best_total == 0 && p.runs_stable == 1, "stable, but Best so far empty: not shown");
        coord.report(0, |r| r.predicted = Some(RunBest { routed: 2, ..predicted(1) }));
        let p = ctl.snapshot();
        assert!(p.stable && p.best_total == 3 && p.best_routed == 2 && p.best_errors == 1 && p.best_round == 1, "{p:?}");
        // the drawn pick replaces the predicted one in Best so far
        let drawn = RunBest { crit: Criteria { errors: 2, ..Criteria::default() }, routed: 3, total: 3, cycle: 1 };
        coord.ended(0, |r| r.best = Some(drawn), None);
        let p = ctl.snapshot();
        assert!(p.stable && p.best_errors == 2 && p.best_routed == 3, "{p:?}");
        // a drawn pick alone (the cycles loop) is enough too
        let ctl = RunControl::new();
        let coord = Coord::new(&ctl, 1, coord_obj(), 1);
        coord.report(0, |r| r.stable = true);
        assert!(!ctl.snapshot().stable);
        coord.ended(0, |r| r.best = Some(drawn), None);
        assert!(ctl.snapshot().stable);
        // two runs: the better predicted pick is Best so far
        let ctl = RunControl::new();
        let coord = Coord::new(&ctl, 2, coord_obj(), 1);
        coord.report(0, |r| r.predicted = Some(predicted(3)));
        coord.report(1, |r| r.predicted = Some(predicted(1)));
        let p = ctl.snapshot();
        assert!(!p.stable && p.best_run == 2 && p.best_errors == 1, "{p:?}");
    }

    /// verify-sl2 V1: OK vs Cancel is what the progress showed at the first stop request, latched
    /// there: a run that turns stable (or "every run stable or done") after a Cancel does not make
    /// it an OK, and a second request does not change it.
    #[test]
    fn the_stop_request_is_latched_at_the_press() {
        let ctl = RunControl::new();
        let coord = Coord::new(&ctl, 2, coord_obj(), 1);
        coord.report(0, |r| {
            r.stable = true;
            r.predicted = Some(predicted(0));
        });
        assert!(!ctl.snapshot().stable && !ctl.ok_at_stable());
        ctl.request_cancel(); // 1 of 2 runs stable: Cancel
        coord.report(1, |r| r.done = true); // the other run ends after the Cancel
        assert!(ctl.snapshot().stable, "premise: the progress turns stable after the press");
        assert!(ctl.is_cancelled() && !ctl.ok_at_stable(), "a Cancel stays a Cancel");
        ctl.request_stop(Some(true));
        assert!(!ctl.ok_at_stable(), "only the first request counts");
        // OK: the progress shows Routes stable at the press
        let ctl = RunControl::new();
        let coord = Coord::new(&ctl, 1, coord_obj(), 1);
        coord.report(0, |r| {
            r.stable = true;
            r.predicted = Some(predicted(0));
        });
        assert!(!ctl.ok_at_stable(), "no stop request yet");
        ctl.request_cancel();
        assert!(ctl.ok_at_stable());
        // the caller's own view wins (the plugin passes what its button read)
        let ctl = RunControl::new();
        ctl.request_stop(Some(true));
        assert!(ctl.ok_at_stable());
        let ctl = RunControl::new();
        let coord = Coord::new(&ctl, 1, coord_obj(), 1);
        coord.report(0, |r| {
            r.stable = true;
            r.predicted = Some(predicted(0));
        });
        ctl.request_stop(Some(false));
        assert!(ctl.is_cancelled() && !ctl.ok_at_stable());
        // a direct store of the flag is a Cancel
        let ctl = RunControl::new();
        ctl.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(!ctl.ok_at_stable());
    }

    /// User 2026-11-17 "free the slot": a run waiting for its first slot goes before one that
    /// waits to go on, and a loop run gives its slot to it at a cycle boundary ([`Slots::turn`]).
    #[test]
    fn a_stable_run_gives_its_slot_to_a_run_not_yet_begun() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let slots = Slots::new(1);
        assert!(!slots.turn(5, 0), "nobody waits: no yield");
        let begun = AtomicUsize::new(0);
        std::thread::scope(|s| {
            slots.acquire_first(); // run 1 computes
            let h = s.spawn(|| {
                slots.acquire_first(); // run 2 waits for its first slot
                begun.store(1, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(50));
                begun.store(2, Ordering::SeqCst);
                slots.release();
            });
            while slots.st.lock().expect("slots").first == 0 {
                std::thread::yield_now();
            }
            let gave = slots.turn(5, 0);
            let at = begun.load(Ordering::SeqCst);
            // run 1 holds one slot either way: release it before asserting, so a failed check ends
            // the test instead of leaving run 2 waiting for ever
            slots.release();
            h.join().expect("run 2");
            assert!(gave, "run 2 waits: run 1 gives its slot");
            assert_eq!(at, 2, "run 1 went on only after run 2 gave the slot back");
        });
        let g = slots.st.lock().expect("slots");
        assert_eq!((g.free, g.first), (1, 0));
    }

    /// sync-wait: a free slot goes to the lowest waiter (first slot, then fewest cycles finished,
    /// then the lower run), whatever order they came in.
    #[test]
    fn a_free_slot_goes_to_the_lowest_waiter() {
        use std::sync::Mutex;
        let slots = Slots::new(1);
        slots.acquire_first(); // the holder
        let order = Mutex::new(Vec::new());
        let keys = [(1u8, 7usize, 0usize), (1, 3, 2), (0, 0, 9), (1, 3, 1), (1, 9, 0)];
        std::thread::scope(|s| {
            for (i, &(c, k, r)) in keys.iter().enumerate() {
                let (slots, order) = (&slots, &order);
                s.spawn(move || {
                    slots.acquire_as(c, k, r);
                    order.lock().unwrap().push(i);
                    slots.release();
                });
                // each waiter queued before the next one comes (arrival order = index order)
                while slots.st.lock().unwrap().queue.len() < i + 1 {
                    std::thread::yield_now();
                }
            }
            slots.release();
        });
        assert_eq!(*order.lock().unwrap(), vec![2, 3, 1, 0, 4], "first slot, then (3, run 1), (3, run 2), 7, 9");
        let g = slots.st.lock().unwrap();
        assert_eq!((g.free, g.first, g.waiting, g.queue.len()), (1, 0, 0, 0));
    }

    /// sync-wait (d9402d48): at the moment the lower waiter takes the slot, the run that turns is already
    /// queued (one lock frees the slot and queues it); with two locks a waiter behind it could take the slot in the gap.
    /// Observes the invariant at the hand-over, so it catches the two-lock turn (an end-state order test did not).
    #[test]
    fn a_turning_run_is_queued_when_the_lower_waiter_takes_its_slot() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let missing = AtomicUsize::new(0);
        for _ in 0..200 {
            let slots = Slots::new(1);
            slots.acquire_as(1, 4, 0);
            std::thread::scope(|s| {
                s.spawn(|| {
                    slots.acquire_as(1, 3, 2);
                    if !slots.st.lock().unwrap().queue.iter().any(|k| k.2 == 0) {
                        missing.fetch_add(1, Ordering::SeqCst);
                    }
                    slots.release();
                });
                while slots.st.lock().unwrap().queue.is_empty() {
                    std::thread::yield_now();
                }
                assert!(slots.turn(5, 0));
                slots.release();
            });
        }
        assert_eq!(missing.load(Ordering::SeqCst), 0, "the turning run was not queued when its slot was taken");
    }

    /// sync-wait: a loop run gives its slot at a cycle boundary only to a waiter behind it, and the
    /// run that gave it gets it back once it is the lowest (the stable yield is not one-way).
    #[test]
    fn a_run_that_gave_its_slot_gets_it_back() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let slots = Slots::new(1);
        slots.acquire_as(1, 4, 0); // run 0 computes, 4 cycles finished
        let (b_ran, a_back, ahead_late) = (AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false));
        let (kept, gave, b_first) = std::thread::scope(|s| {
            // run 1 waits to go on with 6 cycles finished: ahead of run 0, so no turn to it
            let ahead = s.spawn(|| {
                slots.acquire_as(1, 6, 1);
                ahead_late.store(a_back.load(Ordering::SeqCst), Ordering::SeqCst);
                slots.release();
            });
            while slots.st.lock().unwrap().queue.is_empty() {
                std::thread::yield_now();
            }
            let kept = !slots.turn(4, 0);
            // run 2 waits with 3 cycles finished: behind run 0
            let behind = s.spawn(|| {
                slots.acquire_as(1, 3, 2);
                b_ran.store(true, Ordering::SeqCst);
                slots.release();
            });
            while !slots.st.lock().unwrap().queue.iter().any(|k| k.2 == 2) {
                std::thread::yield_now();
            }
            let gave = slots.turn(5, 0);
            let b_first = b_ran.load(Ordering::SeqCst);
            a_back.store(true, Ordering::SeqCst);
            // run 0 holds one slot either way: give it back before asserting, so a failed check ends
            // the test instead of leaving a waiter waiting for ever
            slots.release();
            behind.join().unwrap();
            ahead.join().unwrap();
            (kept, gave, b_first)
        });
        assert!(kept, "the only waiter is ahead: run 0 keeps its slot");
        assert!(gave, "run 2 is behind: run 0 gives its slot");
        assert!(b_first, "run 2 computed before run 0 got the slot back");
        assert!(ahead_late.load(Ordering::SeqCst), "run 1 (6 cycles) comes after run 0 (5 cycles) is back");
        assert_eq!(slots.st.lock().unwrap().free, 1);
    }

    /// sync-wait: the idle measure counts free slot-time only while a loop runs.
    #[test]
    fn slot_idle_counts_free_slots_while_a_loop_runs() {
        let slots = Slots::new(2);
        slots.acquire_first();
        std::thread::sleep(std::time::Duration::from_millis(150)); // no loop yet: not counted
        slots.enter_loop();
        std::thread::sleep(std::time::Duration::from_millis(60)); // 1 of 2 slots free
        slots.leave_loop();
        std::thread::sleep(std::time::Duration::from_millis(150)); // no loop: not counted
        let (idle, span, n) = slots.idle();
        assert_eq!(n, 2);
        assert!((0.055..0.2).contains(&span), "only the loop's time counts: span {span}");
        assert!((idle - span).abs() < 0.01, "one free slot over the span: idle {idle} span {span}");
        slots.release();
    }

    /// par-refine x stable-label: a stable yield while lanes hold slots. The lanes borrow free
    /// slots only while no run waits: a slot a lane gives back while a run waits for its first
    /// slot goes to that run, the slot a stable run yields goes to the run not yet begun, and a
    /// slot a lane gives back while the yielder waits to go on goes to the yielder, never to
    /// another lane. (A wrong loan is given back at once, so a failed check ends the test.)
    #[test]
    fn a_stable_yield_while_lanes_hold_slots() {
        use super::super::refine_par::lanes::Pool;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let slots = Slots::new(3);
        let state = |s: &Slots| {
            let g = s.st.lock().expect("slots");
            (g.free, g.first, g.waiting)
        };
        slots.acquire_first(); // run 1 computes
        // the guards alone, without the thread timing: free slots, but a run waits for its first
        // slot / to go on
        for (first, waiting) in [(1, 0), (0, 1)] {
            {
                let mut g = slots.st.lock().expect("slots");
                (g.first, g.waiting) = (first, waiting);
            }
            let lent = slots.try_take(8);
            slots.give(lent);
            {
                let mut g = slots.st.lock().expect("slots");
                (g.first, g.waiting) = (0, 0);
            }
            assert_eq!(lent, 0, "free slots while a run waits (first {first}, waiting {waiting}): no lane borrows");
        }
        assert_eq!(slots.try_take(8), 2, "nobody waits: the lanes borrow both free slots");
        let (begun, done, tried) = (AtomicUsize::new(0), AtomicBool::new(false), AtomicBool::new(false));
        std::thread::scope(|s| {
            let run = || {
                slots.acquire_first(); // a run waits for its first slot
                begun.fetch_add(1, Ordering::SeqCst);
                while !done.load(Ordering::SeqCst) {
                    std::thread::yield_now();
                }
                slots.release();
            };
            let run2 = s.spawn(run);
            while state(&slots).1 == 0 {
                std::thread::yield_now();
            }
            slots.give(1); // one lane ends its epoch: its slot is for run 2
            let lent2 = slots.try_take(8);
            slots.give(lent2);
            while begun.load(Ordering::SeqCst) < 1 {
                std::thread::yield_now();
            }
            // run 1, run 2 and one lane compute; run 3 waits for its first slot
            let run3 = s.spawn(run);
            while state(&slots) != (0, 1, 0) {
                std::thread::yield_now();
            }
            let run1 = s.spawn(|| {
                // run 1 is stable: it gives its slot to run 3 and waits to go on
                let gave = slots.turn(5, 0);
                // run 1 goes on: it keeps its slot until the lane below has tried (CI 2026-11-18:
                // a run 1 that went on and ended at once gave the slot back, and the lane rightly
                // borrowed that free slot)
                while !tried.load(Ordering::SeqCst) {
                    std::thread::yield_now();
                }
                slots.release();
                gave
            });
            while !(begun.load(Ordering::SeqCst) == 2 && state(&slots) == (0, 0, 1)) {
                std::thread::yield_now();
            }
            slots.give(1); // the other lane ends: its slot is for run 1
            let lent1 = slots.try_take(8);
            tried.store(true, Ordering::SeqCst);
            slots.give(lent1);
            let gave = run1.join().expect("run 1");
            done.store(true, Ordering::SeqCst);
            run2.join().expect("run 2");
            run3.join().expect("run 3");
            assert_eq!(lent2, 0, "run 2 waited for its first slot: a lane borrowed the slot given back");
            assert!(gave, "run 3 waited for its first slot: run 1 gave its slot");
            assert_eq!(lent1, 0, "run 1 waited to go on: a lane borrowed the slot given back");
        });
        assert_eq!(state(&slots), (3, 0, 0));
    }

    fn eprom() -> BoardModel {
        BoardModel::from_json(include_str!("../../tests/fixtures/eprom-to-kernal-ripped.json")).expect("fixture parses")
    }

    #[test]
    fn unsupported_ends_names_both_ends_for_every_pour_and_branch_pair() {
        // exist-term r2 (verifier F7, DoD 13): every value the reason can take. The pour arm got
        // "an existing via or track end joined to a pour" for (Pour, Pad), (Pour, Pour) and
        // (Junction, Pour) too.
        let kinds = [TermKind::Pad(0), TermKind::Via(0), TermKind::Copper("k".into()), TermKind::Dangling("k".into(), None), TermKind::Junction];
        let names = ["a pad", "an existing via", "an existing track end", "a dangling track end", "a branch point on a routed trace"];
        let z = TermKind::Pour(0);
        for (k, n) in kinds.iter().zip(names) {
            let back = unsupported_ends(k, &z);
            if matches!(k, TermKind::Pad(_)) {
                // (Pad, Pour) is routed by the plane-stub arms; the text exists for completeness
                assert!(back.starts_with("a pad joined to a pour: not supported"), "{back}");
            } else {
                assert_eq!(back, format!("{n} joined to a pour: not supported by the topological core yet (existing vias and track ends are terminals towards pads, vias and tracks; a pad joins its pour through a plane stub)"));
            }
            let front = unsupported_ends(&z, k);
            if matches!(k, TermKind::Pad(_)) {
                assert!(front.starts_with("a pour joined to a pad with the pour as the first end"), "{front}");
            } else {
                assert_eq!(front, back, "the pour's position does not change the text for {n}");
            }
        }
        assert!(unsupported_ends(&z, &z).starts_with("a pour joined to another pour"));
        assert_eq!(unsupported_ends(&TermKind::Junction, &TermKind::Pad(0)), "a branch point on a routed trace to a pad: a branch point is no terminal the topological core routes from");
        assert_eq!(unsupported_ends(&TermKind::Via(0), &TermKind::Junction), "an existing via to a branch point on a routed trace: a branch point is no terminal the topological core routes from");
        for k in &kinds {
            assert!(!unsupported_ends(k, &z).contains("S2a"), "no stale S2a text");
        }
    }

    #[test]
    fn exist_end_maps_track_ends_inside_own_copper_to_that_copper() {
        // exist-term (docs/dev/design/exist-term.md, model 1): a kept-track end inside an own-net
        // pad is that pad, inside an own-net via that via, elsewhere a kept-end terminal; another
        // net's pad around the end does not take it; an existing via is itself.
        let mm = |v: f64| (v * 1e6) as i64;
        let s = format!(
            r#"{{"units":"nm","board":"t","layers":[{{"id":0,"name":"F.Cu","kind":"signal"}},{{"id":2,"name":"B.Cu","kind":"signal"}}],
            "nets":[{{"code":1,"name":"A"}},{{"code":2,"name":"B"}}],
            "pads":[{{"uuid":"p1","ref":"R1","number":"1","net":1,"attr":"smd","center":[{},{}],"rotation_deg":0.0,"layers":[0],"shapes":{{"0":{{"kind":"rect","w":1000000,"h":1000000}}}}}},
                    {{"uuid":"p2","ref":"R2","number":"1","net":2,"attr":"smd","center":[{},{}],"rotation_deg":0.0,"layers":[0],"shapes":{{"0":{{"kind":"rect","w":1000000,"h":1000000}}}}}}],
            "kept":[{{"uuid":"a","net":1,"layer":0,"width":250000,"prim":{{"kind":"seg","a":[{},{}],"b":[{},{}]}}}},
                    {{"uuid":"b","net":1,"layer":0,"width":250000,"prim":{{"kind":"seg","a":[{},{}],"b":[{},{}]}}}},
                    {{"uuid":"c","net":1,"layer":0,"width":250000,"prim":{{"kind":"seg","a":[{},{}],"b":[{},{}]}}}}],
            "vias":[{{"uuid":"v1","net":1,"at":[{},{}],"d":600000,"drill":300000,"layers":[0,2]}}],
            "outline":[],"rules":{{"default":{{"clearance":200000,"width":250000}},"min_connection":127000,"max_error":5000,"per_net":{{}}}}}}"#,
            mm(3.0), mm(6.0), mm(3.0), mm(9.0),
            mm(3.3), mm(6.0), mm(8.0), mm(6.0),
            mm(18.1), mm(6.0), mm(12.0), mm(6.0),
            mm(3.2), mm(9.0), mm(6.0), mm(9.0),
            mm(18.0), mm(6.0)
        );
        let m = BoardModel::from_json(&s).expect("model");
        let t = |kind: TermKind, at: Vec2| TermRef { kind, label: String::new(), at, layers: vec![0] };
        let (a0, a1) = (m.kept[0].prim.start().to_f64(), m.kept[0].prim.end().to_f64());
        let (b0, c0) = (m.kept[1].prim.start().to_f64(), m.kept[2].prim.start().to_f64());
        assert_eq!(exist_end(&m, 1, &t(TermKind::Copper("a".into()), a0)), Some(ExistEnd::Pad(0)));
        assert_eq!(exist_end(&m, 1, &t(TermKind::Copper("b".into()), b0)), Some(ExistEnd::Via(0)));
        assert_eq!(exist_end(&m, 1, &t(TermKind::Copper("a".into()), a1)), Some(ExistEnd::Kept { kept: 0, at: a1, dangling: false, dir: None }));
        assert!(matches!(exist_end(&m, 1, &t(TermKind::Copper("c".into()), c0)), Some(ExistEnd::Kept { kept: 2, .. })), "a foreign pad does not take the end");
        assert_eq!(exist_end(&m, 1, &t(TermKind::Via(0), m.vias[0].at.to_vec2())), Some(ExistEnd::Via(0)));
        let d = Vec2 { x: 1.0, y: 0.0 };
        assert_eq!(exist_end(&m, 1, &t(TermKind::Dangling("a".into(), Some([1.0, 0.0])), a1)), Some(ExistEnd::Kept { kept: 0, at: a1, dangling: true, dir: Some(d) }));
    }

    #[test]
    fn projection_is_deterministic_so_one_build_serves_every_cycle() {
        // 4.2: the cycles read the call's `Fixed` (a shared reference, no interior mutability, so no
        // cycle can change it). Building it again gives exactly the same projection and
        // decomposition: one build per call gives each cycle what a rebuild per cycle gave.
        let m = eprom();
        for steiner in [false, true] {
            let opts = Options { steiner, ..Options::default() };
            let stubs = PlaneStubs::default();
            let (a, b) = (Fixed::build(&m, &opts, &stubs), Fixed::build(&m, &opts, &stubs));
            assert!(a.board.is_ok(), "{steiner}: {:?}", a.board.as_ref().err());
            assert_eq!(format!("{:?}", a.board), format!("{:?}", b.board), "{steiner}");
            assert_eq!(format!("{:?}", a.dec), format!("{:?}", b.dec), "{steiner}");
            assert_eq!(a.notes, b.notes, "{steiner}");
        }
    }

    #[test]
    fn steiner_grid_is_an_option_default_off() {
        // 4.2: by default the projection's vertices are the fixed items (TopoR, Polubasov 2010);
        // `[search] steiner` adds the free grid points (junction candidates of a Y).
        assert!(!Options::default().steiner);
        let m = eprom();
        let free = |steiner: bool| {
            let fx = Fixed::build(&m, &Options { steiner, ..Options::default() }, &PlaneStubs::default());
            let b = fx.board.expect("projection");
            (b.proj.vkind.iter().filter(|k| matches!(k, VertKind::Free)).count(), b.proj.pos.len())
        };
        let ((f_off, n_off), (f_on, n_on)) = (free(false), free(true));
        assert!(f_on > f_off + 50 && n_on - n_off == f_on - f_off, "grid on {f_on}/{n_on}, off {f_off}/{n_off}");
        assert_eq!(build_opts(&Options::default()).steiner_mm, 0.0);
        assert_eq!(build_opts(&Options { steiner: true, ..Options::default() }).steiner_mm, BuildOpts::default().steiner_mm);
    }

    /// pick-necks r2: necking measured on the drawn items, per segment width (a taper counts every step
    /// at its own width), arcs by arc length, vias against the full via of their own net.
    #[test]
    fn drawn_necking_per_segment_width() {
        use crate::geom::quant::{IVec2, TrackPrim};
        use crate::model::{Pt, TrackItem, ViaItem};
        const M: i32 = 1_000_000;
        let seg = |net: i32, w: i64, a: (i32, i32), b: (i32, i32)| Item::Track(TrackItem { net, layer: 0, width: w, prim: TrackPrim::Seg { a: IVec2 { x: a.0, y: a.1 }, b: IVec2 { x: b.0, y: b.1 } }, group: None, wire: None });
        let via = |net: i32, d: i64| Item::Via(ViaItem { kind: "via".into(), net, at: Pt { x: 0, y: 0 }, d, drill: 0, layers: vec![], group: None, wire: None });
        let full_w = |_: usize, net: i32| if net == 7 { 400_000 } else { 600_000 };
        let full_via = |_: usize, net: i32| if net == 7 { 500_000 } else { 800_000 };
        // taper 0.6 / 0.4 / 0.2 mm over 1 mm each: 0 + 0.2 + 0.4 mm2 (the narrowest width over all three would be 1.2)
        let taper = vec![seg(1, 600_000, (0, 0), (M, 0)), seg(1, 400_000, (M, 0), (2 * M, 0)), seg(1, 200_000, (2 * M, 0), (3 * M, 0))];
        let (mm2, vias) = drawn_necking(&taper, &[0, 0, 0], &full_w, &full_via);
        assert!((mm2 - 0.6).abs() < 1e-9 && vias == 0, "taper {mm2}");
        // a diagonal 3-4-5 mm segment at 0.1 mm below full: 0.5 mm2; wider than full counts 0 (not negative)
        let items = vec![seg(1, 500_000, (0, 0), (3 * M, 4 * M)), seg(1, 900_000, (0, 0), (10 * M, 0))];
        let (mm2, _) = drawn_necking(&items, &[0, 0], &full_w, &full_via);
        assert!((mm2 - 0.5).abs() < 1e-9, "diagonal {mm2}");
        // the full width is per net (pair nets 7: 0.4 mm): 0.3 mm over 2 mm = 0.2 mm2
        let (mm2, _) = drawn_necking(&[seg(7, 300_000, (0, 0), (2 * M, 0))], &[0], &full_w, &full_via);
        assert!((mm2 - 0.2).abs() < 1e-9, "per-net full width {mm2}");
        // a quarter circle of radius 2 mm (arc length pi mm) at 0.1 mm below full, drawn either way round
        let arc = |s: (i32, i32), m: (i32, i32), e: (i32, i32)| Item::Track(TrackItem { net: 1, layer: 0, width: 500_000, prim: TrackPrim::Arc { start: IVec2 { x: s.0, y: s.1 }, mid: IVec2 { x: m.0, y: m.1 }, end: IVec2 { x: e.0, y: e.1 } }, group: None, wire: None });
        let h = (2.0 * M as f64 * std::f64::consts::FRAC_1_SQRT_2) as i32;
        for it in [arc((2 * M, 0), (h, h), (0, 2 * M)), arc((0, 2 * M), (h, h), (2 * M, 0))] {
            let (mm2, _) = drawn_necking(&[it], &[0], &full_w, &full_via);
            assert!((mm2 - 0.1 * std::f64::consts::PI).abs() < 2e-3, "arc {mm2}");
        }
        // vias: below the net's full via count, at it (and above) do not; per net
        let vs = vec![via(1, 800_000), via(1, 799_999), via(1, 900_000), via(7, 500_000), via(7, 400_000)];
        let (_, vias) = drawn_necking(&vs, &[0; 5], &full_w, &full_via);
        assert_eq!(vias, 2, "799_999 on net 1 and 400_000 on net 7 are necked");
        // nothing drawn, nothing necked
        assert_eq!(drawn_necking(&[], &[], &full_w, &full_via), (0.0, 0));
    }

    /// pick-necks r2: the necking term = K x mm2 + neck_via_mm x vias, a negative option counts 0.
    #[test]
    fn necking_term_prices() {
        let o = Options { neck_mm_per_mm2: 10.0, neck_via_mm: 7.0, ..Options::default() };
        assert!((necking_mm_eq(0.5, 3, &o) - 26.0).abs() < 1e-9);
        assert_eq!(necking_mm_eq(0.0, 0, &o), 0.0);
        let z = Options { neck_mm_per_mm2: 0.0, neck_via_mm: 0.0, ..Options::default() };
        assert_eq!(necking_mm_eq(5.0, 5, &z), 0.0);
        let n = Options { neck_mm_per_mm2: -1.0, neck_via_mm: -1.0, ..Options::default() };
        assert_eq!(necking_mm_eq(5.0, 5, &n), 0.0);
        assert_eq!(Options::default().neck_mm_per_mm2, 10.0);
        assert_eq!(Options::default().neck_via_mm, 10.0);
    }

    #[test]
    fn diff_pair_halves_from_the_model() {
        // D7: the pairs come from the model (the plugin's KiCad rule), not from a second rule here.
        let mut m = BoardModel::default();
        for (i, n) in ["USB_D+", "USB_D-", "CLK_P", "CLK_N", "VCC", "ONLY_P"].iter().enumerate() {
            m.nets.push(serde_json::from_value(serde_json::json!({"code": i as i32 + 1, "name": n})).expect("net"));
        }
        assert!(diff_pair_nets(&m).is_empty());
        m.rules.diff_pairs.push(crate::model::DiffPairRule { p: 1, n: 2, ..Default::default() });
        m.rules.diff_pairs.push(crate::model::DiffPairRule { p: 3, n: 4, ..Default::default() });
        assert_eq!(diff_pair_nets(&m).into_iter().collect::<Vec<_>>(), vec![1, 2, 3, 4]);
    }

    #[test]
    fn p4_score_ranks_the_predicted_kinds_at_their_weights() {
        // (own, count, vias, graded, shorts, clearance places)
        let s: Score = (100.0, 5, 3, 0.0, 2, 3);
        assert_eq!(p4_kind_more(&[0.0; 5], &s), 0.0, "weights 1: nothing added");
        assert_eq!(p4_kind_more(&[2.0, 5.0, 0.5, 7.0, 9.0], &s), 2.0 * 2.0 + 0.5 * 3.0, "short and clearance only");
    }

    /// The score display: every ended round publishes its criteria (`last_*`) against the best,
    /// and the best (`best_*`) is the pick of [`Objective::better`] over the runs' picks, ties to
    /// the lower run, exactly what [`route_topo`] picks at the end.
    #[test]
    fn progress_carries_the_last_round_and_the_best_in_the_pick_order() {
        let ctl = RunControl::new();
        ctl.with_progress(|p| p.error_weights = [3.0, 1.0, 1.0, 1.0, 1.0]);
        let obj = Objective::from_options("length_vias", 25.0, "errors_vias_length");
        let coord = Coord::new(&ctl, 2, obj, 1);
        let crit = |errors: usize, open: usize, vias: usize, length_mm: f64| Criteria { errors, open, violations: errors - open, vias, length_mm, shrinkages: 1, ..Criteria::default() };
        let round = |k: usize, cycle: usize, c: Criteria, best: Criteria, best_cycle: usize| {
            let j = Judged { crit: c, routed: 20 - c.open, total: 20 };
            coord.ended(k, |r| r.best = Some(RunBest { crit: best, routed: 20 - best.open, total: 20, cycle: best_cycle }), Some((cycle, RoundEnd::Judged(j))));
            ctl.snapshot()
        };
        // Run 1, round 1: the first result is the best.
        let a = crit(3, 0, 166, 7380.0);
        let p = round(0, 1, a, a, 1);
        assert_eq!((p.last_run, p.last_round, p.last_errors, p.last_open, p.last_vias, p.last_shrinkages), (1, 1, 3, 0, 166, 1));
        assert_eq!(p.last_vs_best, "new best");
        assert_eq!((p.last_decider.as_str(), p.last_delta), ("", 0.0), "the first result has nothing to beat");
        assert_eq!((p.best_run, p.best_round, p.best_errors, p.best_open, p.best_vias, p.best_violations), (1, 1, 3, 0, 166, 3));
        // Run 2, round 1: fewer vias but more errors: worse, on errors (the first criterion).
        let b = crit(5, 0, 150, 7000.0);
        let p = round(1, 1, b, b, 1);
        assert_eq!((p.last_run, p.last_round, p.last_vs_best.as_str(), p.last_decider.as_str(), p.last_delta), (2, 1, "worse", "errors", 2.0));
        // error-kinds: the score rows carry every pick key; no kinds here, so the open-only rest decides.
        assert_eq!((p.last_score.errors, p.last_score.vias, p.last_score.length_mm, p.best_score.vias, p.best_score.shrinkages), (5.0, 150, 7000.0, 166, 1));
        assert_eq!(p.last_decider_kind, "open", "no kinds counted: the difference is in the connections of no kind");
        assert_eq!(p.error_weights, [3.0, 1.0, 1.0, 1.0, 1.0], "the run's weights, not the criteria's");
        assert_eq!((p.best_run, p.best_round, p.best_errors), (1, 1, 3), "fewer vias do not outweigh errors");
        // Run 1, round 2: worse on vias; its run keeps round 1.
        let p = round(0, 2, crit(3, 0, 168, 7300.0), a, 1);
        assert_eq!((p.last_vs_best.as_str(), p.last_decider.as_str(), p.last_delta), ("worse", "vias", 2.0));
        assert_eq!((p.best_run, p.best_round), (1, 1));
        // Run 2, round 2: the same score as run 1's best: the lower run stays the best.
        let p = round(1, 2, a, a, 2);
        assert_eq!((p.last_vs_best.as_str(), p.last_decider.as_str()), ("same", ""));
        assert_eq!((p.best_run, p.best_round), (1, 1), "ties go to the lower run");
        // Run 2, round 3: shorter at the same errors, open and vias: the new best, against run 1.
        let c = crit(3, 0, 166, 7350.0);
        let p = round(1, 3, c, c, 3);
        assert_eq!((p.last_vs_best.as_str(), p.last_decider.as_str()), ("new best", "length"));
        assert!((p.last_delta + 30.0).abs() < 1e-9, "{}", p.last_delta);
        assert_eq!((p.best_run, p.best_round, p.best_length_mm), (2, 3, 7350.0));
        // A round not judged: a line, the last judged round stays on show.
        coord.ended(0, |r| r.done = true, Some((3, RoundEnd::NotJudged("cut short by the time limit or Accept"))));
        let p = ctl.snapshot();
        assert_eq!((p.last_run, p.last_round), (2, 3));
        assert_eq!(p.rounds_ended, 6);
        assert_eq!(p.round_lines.len(), 6);
        assert_eq!(p.round_lines[0], "run 1, round 1: errors 3, open 0, vias 166, length 7.380 m, shrinkages 1; rule violations 3, routed 20 of 20: new best (the first result)");
        assert!(p.round_lines[1].ends_with(": worse than the best (run 1, round 1): errors +2"), "{}", p.round_lines[1]);
        assert!(p.round_lines[2].ends_with(": worse than the best (run 1, round 1): vias +2"), "{}", p.round_lines[2]);
        assert!(p.round_lines[3].ends_with(": same score as the best (run 1, round 1): the earlier one stays"), "{}", p.round_lines[3]);
        assert!(p.round_lines[4].ends_with(": new best: length -0.030 m against run 1, round 1"), "{}", p.round_lines[4]);
        assert_eq!(p.round_lines[5], "run 1, round 3: not judged (cut short by the time limit or Accept)");
        // Only the last ROUND_LINES lines stay; the count goes on.
        for i in 0..crate::control::ROUND_LINES {
            coord.ended(1, |_| {}, Some((10 + i, RoundEnd::NotJudged("test"))));
        }
        let p = ctl.snapshot();
        assert_eq!((p.rounds_ended as usize, p.round_lines.len()), (6 + crate::control::ROUND_LINES, crate::control::ROUND_LINES));
        assert!(p.round_lines[0].starts_with("run 2, round 10:"), "{}", p.round_lines[0]);
        // Run 1, round 4: the same score as the best of run 2: run 1 is the best now (ties go to the
        // lower run, as in the final pick), which the verdict says.
        let p = round(0, 4, c, c, 4);
        assert_eq!((p.last_vs_best.as_str(), p.last_decider.as_str()), ("tie", ""));
        assert_eq!((p.best_run, p.best_round), (1, 4));
        assert!(p.round_lines.last().expect("line").ends_with(": the best now: the same score as run 2, round 3, and ties go to the lower run"), "{:?}", p.round_lines.last());
    }

    fn test_loopvar() -> LoopVar {
        LoopVar { topo: Default::default(), wire_conn: Vec::new(), lr: Default::default(), forced: Default::default(), reroutes: Vec::new(), pred: Default::default(), pred_local: false, pre: Default::default() }
    }

    /// TW3: the gate gives the rows of the table's four bests out once, when no run can offer any
    /// more: `quota` rows at most (after Cancel / OK the overall best only), each to its origin run
    /// (same pre-loop key); a withdrawn run (not begun, nothing kept) is not waited for.
    #[test]
    fn the_draw_gate_gives_the_four_bests_rows_to_their_runs() {
        let obj = Objective::from_options("length_vias", 25.0, "errors_vias_length");
        let crit = |errors: usize, vias: usize, length_mm: f64| Criteria { errors, vias, length_mm, ..Criteria::default() };
        // run 3: fewest vias (the overall best), run 0: the shortest, run 2 is nobody's best: no row
        for (quota, cancel, want) in [(1usize, false, vec![3usize]), (2, false, vec![0, 3]), (2, true, vec![3]), (9, false, vec![0, 3])] {
            let mut g = DrawGate::new(4, quota, 2);
            let table = super::super::table::SharedTable::<LoopVar>::new(4, 8, obj, usize::MAX);
            g.table = Some(std::sync::Arc::new(table));
            let offers = [(0usize, crit(0, 5, 80.0)), (2, crit(0, 3, 100.0)), (3, crit(0, 0, 200.0))];
            let drawn: Vec<(usize, usize)> = std::thread::scope(|s| {
                let hs: Vec<_> = offers
                    .iter()
                    .map(|&(k, c)| {
                        let g = &g;
                        s.spawn(move || {
                            let t = g.table.as_ref().expect("table");
                            let row = super::super::table::Row { var: std::sync::Arc::new(test_loopvar()), run: k, cycle: 1, gen: 0, fp: k as u64, compat: 7 };
                            t.offer(k, 1, format!("run {k}"), c, row, 0);
                            t.end(k);
                            (k, g.assign(k, 7, cancel).len())
                        })
                    })
                    .collect();
                std::thread::sleep(std::time::Duration::from_millis(20));
                g.withdraw(1); // run 2 never begun: the decision does not wait for it
                let mut d: Vec<(usize, usize)> = hs.into_iter().map(|h| h.join().expect("assign")).filter(|&(_, n)| n > 0).collect();
                d.sort_unstable();
                d
            });
            assert_eq!(drawn.iter().map(|d| d.0).collect::<Vec<_>>(), want, "quota {quota}, cancel {cancel}");
        }
    }

    #[test]
    fn a_poisoned_draw_gate_is_loud_never_draw_every_pick() {
        // verify-m2 F7c: a run that panicked while the rows were given out poisons the gate; the
        // others panic (the call's thread scope passes it on) instead of each drawing quietly
        let g = DrawGate::new(2, 1, 2);
        let _ = std::thread::scope(|s| s.spawn(|| {
            let _held = g.st.lock().expect("fresh lock");
            panic!("a run panics while it decides");
        }).join());
        assert!(g.st.is_poisoned());
        g.withdraw(1); // from a Drop while unwinding: never panics
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| g.assign(0, 7, false).len()));
        let msg = r.expect_err("a poisoned gate panics").downcast::<String>().map(|m| *m).unwrap_or_default();
        assert!(msg.contains("draw gate"), "{msg}");
    }

    /// TW3 condition 1: the distinct rows of the four bests go to their origin run when it is
    /// compatible, else to the least loaded compatible run; `quota` rows at most; no compatible
    /// run = undrawable.
    #[test]
    fn the_four_bests_rows_go_to_their_origin_run_first_and_quota_rows_at_most() {
        use std::collections::BTreeMap;
        let compat: BTreeMap<usize, u64> = [(0, 7), (1, 7), (2, 9)].into_iter().collect();
        // rows: origin 1 (compatible), origin 3 (ended, key 7), origin 3 (key 7), origin 0 (key 5: nobody)
        let rows = [(1usize, 7u64), (3, 7), (3, 7), (0, 5)];
        assert_eq!(super::assign_runs(&rows, &compat, 4), vec![Some(1), Some(0), Some(0), None]);
        // origin 2 (key 9) draws its own row; its second row has no other compatible run
        assert_eq!(super::assign_runs(&[(2, 9), (2, 9)], &compat, 4), vec![Some(2), Some(2)]);
        // two rows of origin 1: the second goes to the free compatible run 0 (parallel drawings)
        assert_eq!(super::assign_runs(&[(1, 7), (1, 7), (1, 7)], &compat, 4), vec![Some(1), Some(0), Some(0)]);
        // least loaded: run 0 gets the first foreign row, run 1 the next, then run 0 again
        assert_eq!(super::assign_runs(&[(5, 7), (5, 7), (5, 7)], &compat, 4), vec![Some(0), Some(1), Some(0)]);
        // the quota: candidates = 1 / Cancel draws the overall best only; 2 = the first two rows
        assert_eq!(super::assign_runs(&rows, &compat, 1), vec![Some(1)]);
        assert_eq!(super::assign_runs(&rows, &compat, 2).len(), 2);
    }
}

