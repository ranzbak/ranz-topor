//! `route()` entry point and the result contract with the plugin (`RouteResult`).
//!
//! [`route_with`] drops the ignored pads, runs the topological core ([`crate::topo::core`]) and
//! makes the written copper cleanup-safe ([`crate::topo::tidy`]); `unrouted` is the result of a
//! board the core cannot route at all (every connection failed with one reason).

use crate::control::RunControl;
use crate::decompose::{decompose, TermKind, TermRef};
use crate::geom::Vec2;
use crate::model::{BoardModel, Item, Options};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

#[derive(Clone, Debug, Serialize)]
pub struct TermOut {
    /// `pad`, `via`, `copper` or `dangling`.
    pub kind: String,
    pub label: String,
    /// KiCad frame, nm.
    pub at: [i64; 2],
}

#[derive(Clone, Debug, Serialize)]
pub struct ConnReport {
    pub id: usize,
    pub net: i32,
    pub name: String,
    pub layer: u32,
    pub width: i64,
    /// `routed`, `partial`, `failed` or `ignored` (pad in `Options.ignore_pads`; not counted in
    /// `connections_total`).
    pub status: String,
    pub reason: String,
    /// Vias of the routed connection.
    pub vias: usize,
    /// Names of the copper layers the legs run on (dedup, in path order); empty when not routed.
    pub layers: Vec<String>,
    /// Via positions (KiCad frame, nm), in path order.
    pub via_sites: Vec<[i64; 2]>,
    pub from: TermOut,
    pub to: TermOut,
    pub length_nm: i64,
    pub length_outside_pads_nm: i64,
    pub pattern: String,
    /// Detour reference (ruling M3-R11): `est_len` of the topological ghost on the empty graph
    /// (no other connection present, same layers and via rules), nm; `null` when the connection
    /// was never searched or the ghost found no path (unreachable goal, deadline).
    pub ghost_len_nm: Option<i64>,
    /// Pad exit stubs (A6) of the routed connection: total length of its stubs, nm (counted in
    /// `length_nm` / `length_outside_pads_nm`); 0 without one.
    pub stub_nm: i64,
    /// Necked part (NX) of `stub_nm`: the stubs narrower than the net width, nm.
    pub neck_nm: i64,
    /// Narrowest necked stub width, nm; `None` without a neck.
    pub neck_width_nm: Option<i64>,
    /// M-B1 never drop: rule violations of the routed connection's copper (listed in
    /// [`RouteResult::violations`]); 0 for legal copper.
    pub violations: usize,
    /// RB-7: the time limit cut the drawing before this connection (core.rs `FailKind::DrawCut`);
    /// counted by the limit report, not in result.json.
    #[serde(skip)]
    pub draw_cut: bool,
}

/// A rule the written copper breaks (M-B1 never drop: a connection the drawing could not make
/// legal is drawn anyway on its best geometry). KiCad frame, nm.
#[derive(Clone, Debug, Serialize, Default, PartialEq)]
pub struct ViolationReport {
    /// Connection id ([`ConnReport::id`]), net code and name, terminal labels.
    pub conn: usize,
    pub net: i32,
    pub name: String,
    pub from: String,
    pub to: String,
    /// `clearance`, `short` (copper overlap), `hole_clearance`, `edge_clearance`, `connection_width`.
    pub kind: String,
    /// Copper layer name (`all layers` for a through via's hole).
    pub layer: String,
    /// Middle of the stretch below the rule.
    pub at: [i64; 2],
    /// How far below the rule, and over how long (a via: its diameter).
    pub depth_nm: i64,
    pub length_nm: i64,
    /// What it is too close to (`pad:REF:NUM`, `item:N` = routed copper, `edge`, ...).
    pub against: String,
    /// Why the connection's drawing found no legal geometry: its first failed check, one per
    /// connection and the same on all its violations, so not necessarily about this one (a
    /// `short` of the written fallback copper can carry the positive clearance gap of the rejected
    /// legal attempt, e.g. "drawing: clearance gap 0.050 mm < 0.200 mm"). `kind` is this
    /// violation's own, from the written copper.
    pub cause: String,
    /// Price by the `violation` factor (mm).
    pub price_mm: f64,
    /// Where it comes from (M-B2, [`violation_class`]): `pad_exit` (a neighbour pad of its own
    /// terminal's footprint: pad exit / necking, planned in M-C), `via_site` (a via without a legal
    /// site), `crossing` (other-net copper it crosses or passes on the wrong side in the plan),
    /// `foreign_copper` (other routed copper in a passage too narrow), `static` (other pads,
    /// holes, the board edge).
    pub class: String,
    /// draw-absorb A0 (topological core): where the violating copper comes from, what it hits,
    /// its drawn compass class and fault class ([`ViolProv`]); `None` for other engines.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prov: Option<ViolProv>,
}

/// draw-absorb A0 (docs/dev/design/draw-absorb.md §4 A0): the provenance of one drawn violation,
/// recorded by the drawing when it wrote the copper ([`crate::topo::draw::ViolSrc`]) plus its
/// drawn compass class and fault class ([`crate::topo::compass::absorb_meter`]). Measurement only.
#[derive(Clone, Debug, Serialize, Default, PartialEq)]
pub struct ViolProv {
    /// `forced_run`, `forced_via`, `gap_kept`, `junction_join`, `diff_pair` (empty: not recorded).
    pub mech: String,
    /// The forced candidate: `relaxed`, `funnel`, `erbs`, `erbs_kept`, `attempt0`..`attempt5`;
    /// `via`, `band` (gap kept), `join`.
    pub cand: String,
    /// The forced run's octilinear form: `ok`, `rejected`, `none`, `skip`.
    pub form: String,
    /// The run's band status: `static` / `predicted` / `gap` (its band lost in the joint commit),
    /// `no_band`, `junction`, `redrawn` (a kept band that no longer fit), `kept` (gap kept).
    pub cut: String,
    /// Run index (a via: the via's index).
    pub run: usize,
    /// The run's last legal attempt failed on the via-side topology test.
    pub wrong_side: bool,
    /// The plan necks the wire.
    pub plan_neck: bool,
    /// The wire's width, its floor (net class / board minimum) and the narrowest drawn track of
    /// the violating run (nm; 0 for a via).
    pub w_nm: i64,
    pub w_min_nm: i64,
    pub drawn_w_nm: i64,
    /// `movable` (another router wire's track or via), `static` (pad, kept copper, board, shape).
    pub hit: String,
    /// The hit router wire and its connection id ([`ConnReport::id`]; `None`: not drawn at the end).
    pub hit_wire: Option<usize>,
    pub hit_conn: Option<usize>,
    /// The hit copper was a band reserved by the joint commit (its wire not drawn yet).
    pub hit_reserved: bool,
    /// The hit wire's packed room away from the violation at its nearest pass (nm).
    pub hit_slack_nm: Option<i64>,
    /// The drawn compass class (the rule of `toporlib/compass.py` `classify_violation`).
    pub class: String,
    /// The fault class of the note (F1-F7, [`crate::topo::compass::fault_class`]).
    pub fclass: String,
}

/// draw-absorb A0: per-class counts of the drawn violations ([`ViolProv`]).
#[derive(Clone, Debug, Serialize, Default, PartialEq)]
pub struct DrawAbsorb {
    pub violations: usize,
    /// Drawn violations per fault class, and the connections with one.
    pub by_fclass: BTreeMap<String, usize>,
    pub conns_by_fclass: BTreeMap<String, usize>,
    /// Per writer, forced candidate, band status, drawn compass class and hit.
    pub by_mech: BTreeMap<String, usize>,
    pub by_cand: BTreeMap<String, usize>,
    pub by_cut: BTreeMap<String, usize>,
    pub by_class: BTreeMap<String, usize>,
    pub by_hit: BTreeMap<String, usize>,
    /// Forced runs (connection, run) per band status: rejected in the joint commit (`static`,
    /// `predicted`, `gap`) or kept / without a band (the A2-vs-A3 question of the note).
    pub forced_runs_by_cut: BTreeMap<String, usize>,
    /// Per fault class: violations whose hit wire has packed room away from it at least as deep
    /// as the violation (a re-taut inside its sleeve could clear it, A2), and track violations
    /// whose run could narrow to its floor by at least twice the depth (a neck clears it, A1).
    pub retaut_room: BTreeMap<String, usize>,
    pub shrink_room: BTreeMap<String, usize>,
}

/// The class of a violation (see [`ViolationReport::class`]) from what it is against, its cause
/// and the exit pins of the connection's terminal pads (`exits`: `REF:NUM` keys,
/// [`exit_pins`]). `pad_exit` only against a neighbour pin of a terminal pad (its own pad exit,
/// planned in M-C / 5.10), directly or as the pad its drawing first failed at; any other pad of
/// the terminal's part is a planner matter (cm1-room, wiccon gui27: RST against U1.15 / U1.20,
/// 13-15 mm from its terminal U1.1, was hidden as pad_exit).
pub fn violation_class(against: &str, cause: &str, exits: &[String]) -> &'static str {
    // `pad:REF:NUM` anywhere in `t` naming an exit pin.
    let exit_pad = |t: &str| {
        t.split("pad:").skip(1).any(|rest| {
            let mut it = rest.splitn(3, ':');
            let (r, n) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
            let n = n.split(|c: char| c.is_whitespace() || c == ')' || c == ',').next().unwrap_or("");
            !r.is_empty() && exits.iter().any(|e| e.split_once(':') == Some((r, n)))
        })
    };
    if against.starts_with("pad:") && exit_pad(against) || cause.starts_with("drawing:") && exit_pad(cause) {
        return "pad_exit";
    }
    if cause.contains("no site") {
        "via_site"
    } else if against.starts_with("track of") || against.starts_with("via of") || against.starts_with("item:") {
        if cause.contains("wrong side") || cause.contains("cannot be layered") || cause.contains("crossing") {
            "crossing"
        } else {
            "foreign_copper"
        }
    } else {
        "static"
    }
}

/// The exit pins of a terminal pad (`REF:NUM` keys): the other pads of its footprint whose centre
/// lies within 1.5 x the terminal pad's nearest same-footprint pitch (its row and diagonal
/// neighbours: sqrt 2 < 1.5 < 2, so a BGA ball's eight neighbours and nothing two pitches away).
/// `pads`: `(ref, number, centre)` of the board; `term`: the terminal pad's index. A pad alone on
/// its part has none. O(pads of the part).
pub fn exit_pins(pads: &[(&str, &str, crate::geom::Vec2)], term: usize) -> Vec<String> {
    let (r, n, c) = pads[term];
    let mates: Vec<(usize, f64)> = (0..pads.len()).filter(|&i| pads[i].0 == r && pads[i].1 != n).map(|i| (i, (pads[i].2 - c).len())).collect();
    let Some(pitch) = mates.iter().map(|x| x.1).filter(|&d| d > 0.0).min_by(f64::total_cmp) else { return Vec::new() };
    let mut out: Vec<String> = mates.iter().filter(|x| x.1 <= 1.5 * pitch).map(|x| format!("{}:{}", r, pads[x.0].1)).collect();
    out.sort();
    out.dedup();
    out
}

#[derive(Clone, Debug, Serialize)]
pub struct NetRouteReport {
    pub net: i32,
    pub name: String,
    /// `routed`, `partial`, `failed`, `pour_served`, `complete`, `out_of_scope` or `excluded`
    /// (do-not-touch net).
    pub status: String,
    pub connections: usize,
    pub routed: usize,
    pub partial: usize,
    pub failed: usize,
    pub vias: usize,
    pub length_nm: i64,
    pub length_outside_pads_nm: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct RouteResult {
    pub items: Vec<Item>,
    /// Uuids of existing (kept) tracks the new copper replaces: the tidy merged each into the new
    /// segment that continues it straight on (`[output] cleanup_safe`, as KiCad's Cleanup "merge
    /// co-linear tracks" would). The caller removes them in the same commit as it writes `items`.
    pub remove_uuids: Vec<String>,
    pub connections: Vec<ConnReport>,
    pub nets: Vec<NetRouteReport>,
    pub connections_total: usize,
    pub routed: usize,
    pub partial: usize,
    pub failed: usize,
    pub nets_total: usize,
    pub nets_routed: usize,
    pub total_length_nm: i64,
    pub length_outside_pads_nm: i64,
    /// Vias of the routed connections.
    pub vias: usize,
    /// Routed track length per copper layer name, nm.
    pub length_by_layer_nm: BTreeMap<String, i64>,
    /// Candidate via sites of the run.
    pub sites: usize,
    pub iterations: u32,
    pub converged: bool,
    pub timed_out: bool,
    /// Why the (first) routing pass ended: `converged`, `cap` (iteration cap), `no gain` (stop
    /// rule: `patience` iterations without a newly routed connection or `min_gain_pct` gain),
    /// `timeout`, `cancel` or `stuck`.
    pub stop_reason: String,
    pub runtime_s: f64,
    pub threads_used: usize,
    pub warnings: Vec<String>,
    /// The debug switches set for this run that change the routing or its scheduling (variable ->
    /// value, [`crate::dbg::set_switches`]); each also has a warning line. Absent when none is.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub debug_switches: BTreeMap<String, String>,
    /// Per-iteration timers; only with `Options::profile` (never in the default output).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<Vec<IterProfile>>,
    /// `connections[..].id` of every item (same order as `items`); in-process only.
    #[serde(skip)]
    pub item_conn: Vec<usize>,
    /// Topological core: the variant table of the Pareto archive (`[optimize] objective`), the
    /// picked one marked; this result is the picked variant. Empty for other engines.
    pub variants: Vec<crate::topo::archive::VariantRow>,
    /// Topological core: P4 moves applied per type (summed over the rounds of the picked variant).
    pub moves: BTreeMap<String, usize>,
    /// M-B1 never drop: every rule the written copper breaks, with place, type and cause
    /// (`[optimize] allow_violations`; empty with legal-only output).
    pub violations: Vec<ViolationReport>,
    /// D7: one entry per routed differential-pair connection (topological core): lengths, skew,
    /// coupled share at the gap, uncoupled length at each end, vias.
    pub diff_pairs: Vec<DiffPairReport>,
    /// M1 compass (topological core): what the plan handed to the drawing predicts per violation
    /// class, located, and per connection its planned vias and length ([`crate::topo::compass`]);
    /// `None` for other engines and for results without a plan.
    pub compass: Option<crate::topo::compass::Compass>,
    /// thick-layer F4 (`[output] plan_report`, topological core): the plan handed to the drawing
    /// of the row this result drew, as compact JSON ([`crate::topo::plandump::plan_json`]: per
    /// wire crossings in order with their layers, passes, layers, planned vias and sites, width
    /// and room; per connection the compass's vias, taut length and predicted items; the row's
    /// label, round and seed). The plugin writes it to `plan.json.gz` in the report folder and
    /// leaves it out of `result.json`. `None` without a plan or with the option off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// copper-trace (docs/dev/design/copper-trace.md, every run of the topological core): per
    /// output item its origin (connection, wire, run / via, how it came about, the pass that last
    /// changed it), per wire its history and trigger, per plane stub its site decision, as compact
    /// JSON ([`crate::topo::trace::json`]). The plugin writes it to `trace.json.gz` with the KiCad
    /// uuids of the committed items and leaves it out of `result.json`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace: Option<String>,
    /// stage-snapshots (`[debug] stage_snapshots`): one picture per engine stage of every run, as JSON
    /// (`[{"stage", "counts", "sketch"}]`, [`crate::control::StageSnap`]); the plugin writes them to
    /// `stages/` in the report folder. `None` with the switch off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stages: Option<String>,
    /// copper-trace: the time (s) recording the trace took (history marks, sources, copies, the
    /// JSON). A per-run timing like `runtime_s`, so it is kept out of the deterministic `trace`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace_s: Option<f64>,
    /// copper-trace: what the drawing kept for the trace, turned into `trace` after the tidy.
    #[serde(skip)]
    pub trace_src: Option<std::sync::Arc<crate::topo::trace::Src>>,
    /// M2.TL: the time limit of the call and what it did (`None`: no limit set).
    pub limit: Option<LimitReport>,
    /// TW3: the four bests of the TopoR loop's one variant table as drawn (`role` = the roles the
    /// row held in the table by its predicted criteria; `drawn_roles` = the roles it holds among
    /// the drawn rows; `applied` = the row handed back; `predicted` / `drawn` criteria). Empty
    /// without the TopoR loop.
    pub bests: Vec<serde_json::Value>,
    /// TW2: how the ERBS drawing drew its runs (`[drawing] realise = "erbs"`; `None` otherwise).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub erbs: Option<ErbsRunReport>,
    /// draw-absorb A0: per-class counts of the drawn violations (topological core; `None`
    /// otherwise). Each violation's own tags are in `violations[].prov`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draw_absorb: Option<DrawAbsorb>,
    /// blind-counters: what the drawing did against the plan, counted on the final copper (report only;
    /// topological core, `None` otherwise).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counters: Option<BlindCounters>,
}

/// blind-counters (root-causes C7, action 2): report-only counts of the drawing's blind spots, so a fix is
/// judged by an exact counter and not by a DRC total inside the noise band.
#[derive(Clone, Debug, Serialize, Default, PartialEq)]
pub struct BlindCounters {
    /// Edge-layers the plan packed to fit that the drawing's packer finds over-full, and the reverse.
    pub plan_fits_drawn_over: usize,
    pub plan_over_drawn_fits: usize,
    /// The final wire vias by how they were placed.
    pub vias: ViaPlacements,
    /// pour-pads: the plane stubs by rung, and those reaching into a signal pad's exit.
    pub plane_stubs: PlaneRungs,
}

/// pour-pads (`[planes] fanout`): the plane stage's pad-to-pour joins by rung. `none` = fan-out pads
/// with no via site and no track, joined by their spokes only; `exit_intrusions` = stubs whose via
/// or track reaches into a signal pad's exit rectangle (a subset of the others); `pad_join` = fan-out
/// pads with no via site joined to a nearby 2-pad part's pad (and its via) instead; `fanout_track` =
/// fan-out pads with neither, joined by a track into their own-layer pour (a subset of `track`).
/// fanout-via-size: `via_sizes` counts the own vias per size ("d/drill" mm), `stub_um_sum` /
/// `stub_um_max` their drawn lengths (um, rounded per stub; both legs of an octilinear elbow).
/// stub-angles: `stub_off_grid` = the stubs' track segments off the 45 degree grid (0 in the
/// octilinear style).
#[derive(Clone, Debug, Serialize, Default, PartialEq)]
pub struct PlaneRungs {
    pub own_via: usize,
    pub shared: usize,
    pub track: usize,
    pub none: usize,
    pub pad_join: usize,
    pub fanout_track: usize,
    pub exit_intrusions: usize,
    pub course_intrusions: usize,
    pub via_sizes: std::collections::BTreeMap<String, usize>,
    pub stub_um_sum: u64,
    pub stub_um_max: u64,
    pub stub_off_grid: usize,
    /// stub-angles r6d: stubs that lose a pad-centre end in KiCad's Cleanup (a leg wholly inside a pad of
    /// their net, `planes::stub_off_centre`); 0 by construction.
    pub stub_off_centre: usize,
}

/// The final wire vias of the drawn wires by placement rung (a wire drawn again counts once, with its last
/// placements; the engine's `DrawStats` via counters count every attempt). `planned + searched + forced +
/// unrecorded == total`; `out_of_class` and `planned_not_free` are subsets.
#[derive(Clone, Debug, Serialize, Default, PartialEq)]
pub struct ViaPlacements {
    pub total: usize,
    /// At the plan's own site (or a continued lead's via end).
    pub planned: usize,
    /// By the drawing's site search (no planned site, or it was not free; includes `out_of_class`).
    pub searched: usize,
    /// By force (never drop).
    pub forced: usize,
    /// Placed outside the plan's class (searched or forced).
    pub out_of_class: usize,
    /// Searched or forced vias whose planned site was refused.
    pub planned_not_free: usize,
    /// Vias with no placement record (a junction join's via).
    pub unrecorded: usize,
}

/// TW2: two bands kept across a model gap ([`ErbsRunReport::gap_kept_list`]): the yielding band
/// (wire, run), the other wire, the overlap of the clearance (mm), where (KiCad frame, mm), layer id.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct ErbsGapKept {
    pub wire: usize,
    pub run: usize,
    pub other_wire: usize,
    pub overlap_mm: f64,
    pub x_mm: f64,
    pub y_mm: f64,
    pub layer: u32,
}

/// TW2: a run of a drawn wire with no ERBS stretch at its ends ([`ErbsRunReport::no_band_list`],
/// class `cut_no_band`): the wire, run, layer id, connection (net, pad labels) and why: "no
/// stretch" (the ERBS drawing has none for the wire), "other layer" (none on the run's layer), or
/// "ends moved" (a stretch on the layer whose ends lie `end_moved_mm` from the run's: a via or
/// pad end placed elsewhere than the ERBS assumed).
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct ErbsNoBand {
    pub wire: usize,
    pub run: usize,
    pub layer: u32,
    pub net: String,
    pub from: String,
    pub to: String,
    pub why: String,
    pub end_moved_mm: f64,
}

/// TW2 (`[drawing] realise = "erbs"`): the runs of the drawn wires by how they came about, and the
/// joint band commit ([`crate::topo::joint`]). `runs` = `from_erbs + replaced + cut_back +
/// forced_erbs`; `cut_back` = the sum of the `cut_*` classes (legal sequential runs and runs drawn
/// by never drop off their band); `forced` counts every run drawn by never drop.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct ErbsRunReport {
    /// `[drawing] erbs_conflict_keep`.
    pub keep: crate::model::KeepMode,
    /// Bands checked by the joint commit, kept, rejected per class.
    pub bands: usize,
    pub kept: usize,
    pub rejected_static: usize,
    pub rejected_predicted: usize,
    pub rejected_gap: usize,
    /// Conflict components solved exactly, and greedily (above `erbs::KEEP_EXACT_CAP` bands).
    pub components_exact: usize,
    pub components_greedy: usize,
    /// Of `kept`: bands kept in their octilinear form because the any-angle band missed a clearance
    /// (to a static item or a kept band) that the octilinear form keeps (octilinear style only).
    pub octi_rescued: usize,
    /// ho-widths (HANDOVER H1): bands formed again at their plan neck because another band hit
    /// them in full width, and the conflict pairs where both necked though one neck alone cleared.
    pub necked: usize,
    pub necked_both: usize,
    /// ho-bands (HANDOVER H2): octilinear rescue forms (the any-angle band broke a static rule)
    /// that another band hit, formed again from their ERBS against the other bands.
    pub reformed_octi: usize,
    /// Conflicts across a model gap of the ERBS kept with both bands (`[drawing]
    /// erbs_gap_keep_max_mm`): the gap stays as a clearance violation of the band drawn second.
    /// Count, deepest overlap (mm), every pair (the TW2b list).
    pub gap_kept: usize,
    pub gap_kept_max_mm: f64,
    pub gap_kept_list: Vec<ErbsGapKept>,
    /// draw-absorb A3 (`[drawing] band_passes`): passes run, yielding bands realised again and
    /// kept, model gaps between two bands before the passes and after them (the ERBS check).
    pub band_passes: usize,
    pub band_pass_tried: usize,
    pub band_pass_moved: usize,
    pub band_pass_gaps_before: usize,
    pub band_pass_gaps_after: usize,
    /// The runs drawn without a band (`cut_no_band` and forced ones), one entry each.
    pub no_band_list: Vec<ErbsNoBand>,
    /// Runs of the drawn wires.
    pub runs: usize,
    pub from_erbs: usize,
    /// Of `from_erbs`: drawn in their octilinear form; kept any-angle because the octilinear form
    /// broke a rule against another band.
    pub octi_form: usize,
    pub octi_vs_band: usize,
    /// Legal ERBS a cheaper sequential run replaced (length factor).
    pub replaced: usize,
    /// Legal runs of the sequential attempts (the ladder); part of `cut_back`.
    pub sequential: usize,
    pub cut_back: usize,
    pub cut_static: usize,
    pub cut_predicted: usize,
    pub cut_gap: usize,
    pub cut_no_band: usize,
    pub cut_junction: usize,
    pub cut_redrawn: usize,
    pub forced: usize,
    pub forced_erbs: usize,
    /// Reserved band items taken out by another wire's drawing (invariant: 0).
    pub lost_to_other: usize,
    /// Reserved bands left after the drawing loop, copper no wire owned (invariant: 0).
    pub left_reserved: usize,
}

/// M2.TL: the time limit of a call ([`RouteResult::limit`]): the limit (s since the start, as it
/// stood at the end), `[run] timeout_mode`, whether it was reached, the step that ran then (its
/// stage text) and the time past it until the result was ready (`overrun_s`, 0 when not reached).
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct LimitReport {
    pub limit_s: f64,
    pub mode: String,
    pub reached: bool,
    pub step: String,
    pub overrun_s: f64,
    /// F3 `[run] timeout_overrun_s` on the engine's clock (`None` = no cap here; the plugin's CPU
    /// clock caps on its own and hardens the limit, `cap_hit` then true).
    pub cap_s: Option<f64>,
    /// The overrun cap fired: from then on the soft limit acted as the hard one.
    pub cap_hit: bool,
    /// What the limit cut when it acted as hard (`hard`, or past the overrun cap; user
    /// 2026-11-13: one path for both): `"plan"` = a planning step was cut and the kept plan drawn
    /// in full; `"drawing"` = the drawing was the step that ran and was cut (connections left
    /// unrouted, or its pour stitching cut); `"none"` = nothing (the soft limit,
    /// or it passed after the steps it stops).
    pub cut: String,
    /// The steps the limit cut, as the stop tests noted them (`crate::control::CutStep::name`:
    /// `plan`, `plane_stubs`, `drawing`, `stitching`); empty when `cut` is `"none"`.
    pub cut_steps: Vec<String>,
    /// `[run] limit_grace_s` (`None` = no bound): seconds past the limit the TopoR loop step may run.
    pub grace_s: Option<f64>,
    /// The grace ran out: the loop step was stopped at its next check and the cycle it was in dropped.
    pub grace_hit: bool,
    /// Seconds the step that ran when the limit passed (`step`: plane stubs, projection, initial
    /// routing, the TopoR loop, the drawing) went on past it before it ended.
    pub wait_s: f64,
    /// A TopoR loop cycle was cut by the limit (grace or cap) and dropped: the best variant so far was drawn.
    pub cycle_dropped: bool,
    /// `[run] drawing_grace_s` (`None` = no bound, or hard mode): seconds the drawing may run past the
    /// later of the limit and its start before its optional passes (straightening, fuse, polish, ERBS) stop.
    pub draw_grace_s: Option<f64>,
    /// The drawing bound ran out: an optional pass stopped (every wire still drawn).
    pub draw_grace_hit: bool,
    /// Wires drawn the sequential way because the drawing bound cut their ERBS (`realise = "erbs"`).
    pub draw_grace_erbs: usize,
    /// time-limit-fix r2: seconds on the limit's clock (optimizing time; with `scope = "all"` the
    /// whole call).
    pub optimize_s: f64,
    /// time-limit-fix r2: seconds of the final drawing, off the clock (0 with `scope = "all"`).
    pub draw_s: f64,
    /// `[run] timeout_scope`: `"optimizing"` (default: the final drawing is not counted) or `"all"`.
    pub scope: String,
}

/// A routed differential-pair connection (D7), nm. `from` / `to` are the P connection's pads.
#[derive(Clone, Debug, Serialize, Default, PartialEq)]
pub struct DiffPairReport {
    pub conn_p: usize,
    pub conn_n: usize,
    pub p_name: String,
    pub n_name: String,
    pub from: String,
    pub to: String,
    pub length_p_nm: i64,
    pub length_n_nm: i64,
    pub skew_nm: i64,
    pub skew_estimate_nm: i64,
    pub coupled_nm: i64,
    pub coupled_pct: f64,
    pub gap_nm: i64,
    pub gap_held: bool,
    pub gap_dev_nm: i64,
    pub uncoupled_start_nm: [i64; 2],
    pub uncoupled_end_nm: [i64; 2],
    pub uncoupled_vias_nm: i64,
    pub vias_p: usize,
    pub vias_n: usize,
    pub polarity_cross: bool,
}

/// One PathFinder iteration's cost (diagnostics, `Options::profile`). Seconds are wall clock.
#[derive(Clone, Debug, Default, Serialize)]
pub struct IterProfile {
    pub iteration: u32,
    /// Parallel search phase.
    pub search_s: f64,
    /// Sequential commit phase including the re-searches of invalidated paths.
    pub commit_s: f64,
    /// Metrization (sketch, relax, quantise, self-check), `check_s` included.
    pub metrize_s: f64,
    /// Self-check rounds inside the metrization.
    pub check_s: f64,
    /// Connections searched in the parallel phase.
    pub searched: usize,
    /// Paths invalidated by an earlier commit and searched again.
    pub re_searched: usize,
    /// Paths invalidated by an earlier commit and accepted by the O(k) re-validation (F4).
    pub revalidated: usize,
    /// Connections ripped up for the next iteration.
    pub ripped: usize,
    /// Paths the negotiator holds after the commit (before metrization).
    pub routed: usize,
    pub overuse_edges: usize,
    /// Connections metrized and self-checked OK this iteration (what `routed` reports when
    /// this is the best iteration). DX diagnosis instrumentation, profile only.
    pub ok: usize,
    /// Connections blocked by the search this iteration.
    pub blocked: usize,
    /// Paths found but rejected by sketch / relax / self-check (re-searched next iteration).
    pub metrize_failed: usize,
    /// Vias of the OK connections.
    pub vias: usize,
    /// Stop-rule cost of the OK connections: `Σ length + via_cost · vias` (nm).
    pub cost_nm: f64,
    /// This iteration became the best so far (`better_than`).
    pub best: bool,
    /// A5: commit-phase re-searches toward a sibling committed earlier in the iteration.
    pub steiner_researched: usize,
    /// DG diagnosis, profile only: the `metrize_failed` connections by [`reason_class`] of
    /// their failure reason (sums to `metrize_failed`).
    pub fail_classes: BTreeMap<String, usize>,
    /// DG diagnosis, profile only: the `blocked` connections by what the search last saw:
    /// `static` (a terminal that cannot be left / entered), `edge` / `site` (a priced edge or
    /// via site on the ghost path), `none` (sums to `blocked`).
    pub blocked_classes: BTreeMap<String, usize>,
}


impl ConnReport {
    /// A report with every measure empty; the caller fills what the connection has.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn blank(id: usize, net: i32, name: String, layer: u32, width: i64, status: &str, reason: &str, from: TermOut, to: TermOut) -> ConnReport {
        ConnReport {
            id,
            net,
            name,
            layer,
            width,
            status: status.into(),
            reason: reason.into(),
            vias: 0,
            layers: Vec::new(),
            via_sites: Vec::new(),
            from,
            to,
            length_nm: 0,
            length_outside_pads_nm: 0,
            pattern: String::new(),
            ghost_len_nm: None,
            stub_nm: 0,
            neck_nm: 0,
            neck_width_nm: None,
            violations: 0,
            draw_cut: false,
        }
    }
}

pub(crate) fn kicad(p: Vec2) -> [i64; 2] {
    [p.x.round() as i64, (-p.y).round() as i64]
}

pub(crate) fn term_out(t: &TermRef) -> TermOut {
    TermOut {
        kind: match t.kind {
            TermKind::Pad(_) => "pad",
            TermKind::Via(_) => "via",
            TermKind::Copper(_) => "copper",
            TermKind::Junction => "junction",
            TermKind::Dangling(..) => "dangling",
            TermKind::Pour(_) => "pour",
        }
        .into(),
        label: t.label.clone(),
        at: kicad(t.at),
    }
}


/// `model` without the pads of `opts.ignore_pads` (no terminal, no obstacle) and the removed pad
/// indices of `model`. O(P log I).
fn drop_ignored_pads(model: &BoardModel, opts: &Options) -> (BoardModel, Vec<usize>) {
    let ign: BTreeSet<(&str, &str)> = opts
        .ignore_pads
        .iter()
        .map(|p| (p.ref_.as_str(), p.number.as_str()))
        .collect();
    let mut filtered = model.clone();
    let mut removed = Vec::new();
    let mut i = 0usize;
    filtered.pads.retain(|p| {
        let hit = ign.contains(&(p.ref_.as_str(), p.number.as_str()));
        if hit {
            removed.push(i);
        }
        i += 1;
        !hit
    });
    (filtered, removed)
}

/// One `ignored` [`ConnReport`] per removed pad on a net (net 0 pads have no connections).
/// Not counted in `connections_total`. O(I).
fn append_ignored(r: &mut RouteResult, model: &BoardModel, removed: &[usize]) {
    for &pi in removed {
        let p = &model.pads[pi];
        if p.net == 0 {
            continue;
        }
        let t = TermRef {
            kind: TermKind::Pad(pi),
            label: format!("{}.{}", p.ref_, p.number),
            at: p.center.to_vec2(),
            layers: Vec::new(),
        };
        let name = model
            .nets
            .iter()
            .find(|n| n.code == p.net)
            .map(|n| n.name.clone())
            .unwrap_or_default();
        let width = model.rules.net_rule(p.net).width;
        r.connections.push(ConnReport::blank(r.connections.len(), p.net, name, 0, width, "ignored", "pad outside board", term_out(&t), term_out(&t)));
    }
}

thread_local! {
    /// The route's own pool (`[run] threads` = n), for the threads the core spawns itself.
    static ROUTE_POOL: std::cell::RefCell<Option<std::sync::Arc<rayon::ThreadPool>>> = const { std::cell::RefCell::new(None) };
}

/// The route's pool handle of this thread (None: no `[run] threads` cap).
pub fn route_pool() -> Option<std::sync::Arc<rayon::ThreadPool>> {
    ROUTE_POOL.with(|c| c.borrow().clone())
}

/// Hand the route's pool to this thread (the route's own thread, a run thread the core spawns):
/// [`in_route_pool`] and [`route_scope`] read it. The guard puts the handle before back, also when
/// the route panics (F6: no pool kept alive by a stale handle). O(1).
#[must_use = "the handle goes back when the guard drops"]
pub fn set_route_pool(p: Option<std::sync::Arc<rayon::ThreadPool>>) -> PoolGuard {
    PoolGuard(ROUTE_POOL.with(|c| c.replace(p)))
}

/// Restores the handle [`set_route_pool`] replaced.
pub struct PoolGuard(Option<std::sync::Arc<rayon::ThreadPool>>);

impl Drop for PoolGuard {
    fn drop(&mut self) {
        let p = self.0.take();
        ROUTE_POOL.with(|c| *c.borrow_mut() = p);
    }
}

/// Run `f` on the route's pool when this thread holds its handle and is not one of its workers
/// (its `par_iter`s would else land on rayon's global pool and exceed `[run] threads`); else in
/// place (a worker of the route's pool, or no cap).
pub fn in_route_pool<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    crate::topo::par::assert_no_crew("in_route_pool");
    match route_pool() {
        Some(p) if p.current_thread_index().is_none() => p.install(f),
        _ => f(),
    }
}

/// `rayon::in_place_scope` whose spawns run on the route's pool when this thread holds its handle
/// (the lanes of a run thread, F5), else on the current pool. The body runs on this thread.
pub fn route_scope<'s, R>(f: impl FnOnce(&rayon::Scope<'s>) -> R) -> R {
    crate::topo::par::assert_no_crew("route_scope");
    match route_pool() {
        Some(p) => p.in_place_scope(f),
        None => rayon::in_place_scope(f),
    }
}

/// The compute threads of this thread's route: the route pool's size, else the current pool's. O(1).
pub fn route_threads() -> usize {
    route_pool().map_or_else(rayon::current_num_threads, |p| p.current_num_threads())
}

/// Test probe: while `POOL_PROBE` is on, [`note_pool`] sets bit `min(n, 63)` of `POOLS_SEEN` for
/// the size n of every rayon pool whose worker starts a route's parallel unit.
pub static POOL_PROBE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static POOLS_SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A parallel unit starts (a check or pour raster item, a lane): see [`POOL_PROBE`]. O(1).
pub fn note_pool() {
    use std::sync::atomic::Ordering::Relaxed;
    if POOL_PROBE.load(Relaxed) && rayon::current_thread_index().is_some() {
        POOLS_SEEN.fetch_or(1 << rayon::current_num_threads().min(63), Relaxed);
    }
}

/// Route `model` with the topological core ([`crate::topo::core`]).
pub fn route(model: &BoardModel, opts: &Options) -> RouteResult {
    route_with(model, opts, &RunControl::default())
}

/// [`route`] under a [`RunControl`] (cancellation and progress).
pub fn route_with(model: &BoardModel, opts: &Options, ctl: &RunControl) -> RouteResult {
    // `[run] threads` = n: one pool of n threads for the whole route, so every parallel part shares
    // the cap. The route stays on this thread with the handle: a worker of the pool never parks in
    // a std wait (run_all's thread scope, the draw gate) that pool work of a run thread waits
    // behind (F8: with one thread that was a deadlock).
    let _g = (opts.threads > 0).then(|| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(opts.threads).build().expect("rayon pool");
        set_route_pool(Some(std::sync::Arc::new(pool)))
    });
    // TOPO_POOL_PROBE (debug): log the pool sizes the route's parallel units ran on ([`note_pool`])
    let probe = crate::dbg::on("TOPO_POOL_PROBE");
    if probe {
        POOL_PROBE.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    let mut r = route_in_pool(model, opts, ctl);
    let stages = ctl.sketches.take_stages();
    if !stages.is_empty() {
        r.stages = serde_json::to_string(&stages).ok();
    }
    r.warnings.extend(opts.load_warnings.iter().cloned());
    // OP-3: a set behaviour / scheduling switch is named in the result, never silent.
    r.warnings.extend(crate::dbg::warnings());
    r.debug_switches = crate::dbg::set_switches().into_iter().map(|(s, v)| (s.name.to_string(), v.to_string())).collect();
    if probe {
        let seen = POOLS_SEEN.load(std::sync::atomic::Ordering::Relaxed);
        eprintln!("pool-probe: [run] threads {}: parallel units ran on pools of sizes {:?}", opts.threads, (0..64).filter(|b| seen >> b & 1 == 1).collect::<Vec<_>>());
    }
    r
}

fn route_in_pool(model: &BoardModel, opts: &Options, ctl: &RunControl) -> RouteResult {
    let (filtered, ignored) = if opts.ignore_pads.is_empty() { (None, Vec::new()) } else { let (f, i) = drop_ignored_pads(model, opts); (Some(f), i) };
    // The finishing of the copper runs inside the call, before its run time and time-limit report
    // are taken (a wait of the drawing, its last step, counts to the copper handed back).
    let mut post = |r: &mut RouteResult| {
        if filtered.is_some() {
            append_ignored(r, model, &ignored);
        }
        ctl.test_point("finish copper");
        finish_copper(model, opts, r);
        ctl.stage_snap(opts.stage_snapshots, "finish", || {
            let at: Vec<[i64; 2]> = r.violations.iter().map(|v| v.at).collect();
            let c = [("items".to_string(), r.items.len() as f64), ("routed".to_string(), r.routed as f64), ("violations".to_string(), at.len() as f64)].into_iter().collect();
            (r.items.clone(), at, c)
        });
    };
    crate::topo::core::route_topo(filtered.as_ref().unwrap_or(model), opts, ctl, &mut post)
}

/// The steps after the topological core on the whole board: track ends off pad centres within the
/// edge clearance, and (`cleanup_safe`) the tidy that keeps KiCad's Cleanup from changing the copper.
fn finish_copper(model: &BoardModel, opts: &Options, r: &mut RouteResult) {
    // copper-trace: the items as the core handed them back, to tell what the steps below changed
    let t_tr = std::time::Instant::now();
    let pre_edge = r.trace_src.is_some().then(|| r.items.clone());
    let mut cost = t_tr.elapsed();
    // track ends in pads that sit within the board-edge clearance: off the pad centre, so the
    // track keeps the clearance KiCad's DRC measures for it
    let trims = crate::topo::tidy::pad_ends_off_edge(model, &mut r.items);
    if !trims.is_empty() {
        let on_cut = |v: &ViolationReport| {
            v.kind == "edge_clearance"
                && trims.iter().any(|t| {
                    let f = |p: (i64, i64)| crate::geom::Vec2 { x: p.0 as f64, y: p.1 as f64 };
                    let at = crate::geom::Vec2 { x: v.at[0] as f64, y: v.at[1] as f64 };
                    t.net == v.net && crate::topo::draw::seg_seg_dist(at, at, f(t.from), f(t.to)) <= 0.5 * t.width as f64 + 50_000.0
                })
        };
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut r.violations).into_iter().partition(|v| on_cut(v));
        r.violations = kept;
        for v in &gone {
            if let Some(c) = r.connections.iter_mut().find(|c| c.id == v.conn) {
                c.violations = c.violations.saturating_sub(1);
            }
        }
        r.warnings.push(format!(
            "{} track ends in pads within the board-edge clearance moved off the pad centre (still inside the pad) so the track keeps the edge clearance; {} edge-clearance violations gone",
            trims.len(),
            gone.len()
        ));
    }
    let mut after = crate::topo::trace::After::default();
    if let (false, Some(pe)) = (opts.cleanup_safe, pre_edge.as_ref()) {
        let t_tr = std::time::Instant::now();
        after.edge_trim = pe.iter().zip(&r.items).map(|(a, b)| a != b).collect();
        cost += t_tr.elapsed();
    }
    if opts.cleanup_safe {
        // the copper as written must survive KiCad's Cleanup Tracks & Vias unchanged
        if r.item_conn.len() != r.items.len() {
            r.item_conn.resize(r.items.len(), usize::MAX);
        }
        // the tidy carries each item's label along (opaque to it): here its index before the tidy,
        // so the connection and the trace's source item follow every merge and split
        let t_tr = std::time::Instant::now();
        let pre = r.trace_src.is_some().then(|| r.items.clone());
        cost += t_tr.elapsed();
        let mut lab: Vec<usize> = (0..r.items.len()).collect();
        let st = crate::topo::tidy::tidy(model, &mut r.items, &mut lab);
        r.item_conn = lab.iter().map(|&i| r.item_conn[i]).collect();
        let t_tr = std::time::Instant::now();
        if let (Some(pre), Some(pe)) = (pre, pre_edge.as_ref()) {
            after.tidy_changed = lab.iter().zip(&r.items).map(|(&i, it)| pre[i] != *it).collect();
            after.edge_trim = lab.iter().map(|&i| pe[i] != pre[i]).collect();
        }
        cost += t_tr.elapsed();
        // copper-trace: the kept (hand) tracks the tidy merged into new copper, to name on its item
        after.replaced = model.kept.iter().filter(|k| st.replaced_kept.contains(&k.uuid)).cloned().collect();
        r.remove_uuids.extend(st.replaced_kept.iter().cloned());
        if st.changed() {
            r.warnings.push(st.line());
        }
    }
    // pad-snap (A1b): free track ends inside a pad of their net but off its centre, as written
    // (before Cleanup; T joins and pass-throughs not counted). The pad_off_centre line below counts
    // every kind where Cleanup leaves the end (a deleted in-pad leg moves it), so the two differ.
    let (n, worst) = crate::topo::tidy::off_centre_pad_ends(model, &r.items);
    r.warnings.push(format!(
        "pad ends off centre: {n} track ends end inside a pad of their net off its centre (free ends as written, before KiCad's Cleanup; T joins and trunks through a pad not counted, see pad_off_centre; KiCad connects them, but its interactive router links a pad only at its centre: loose for drag and footprint moves), largest {:.3} mm",
        worst / 1e6
    ));
    // pad-centre-price: every trace end KiCad's Cleanup keeps inside its pad off the centre (the
    // centre-distance hints of `pad_end_breaches`, by kind), the count the `pad_off_centre` factor
    // works on.
    r.warnings.push(pad_off_centre_line(&crate::topo::tidy::pad_end_breaches(model, &r.items)));
    // draw-absorb A0: the drawn compass and fault class of every violation, and their counts
    crate::topo::compass::absorb_meter(r);
    // copper-trace: every output item's origin, after the last step that changes the copper
    // (a result without a drawing, e.g. nothing to route: only stitches and stubs can be there)
    let t_tr = std::time::Instant::now();
    let src = r.trace_src.take().unwrap_or_default();
    let t = crate::topo::trace::json(&src, &r.items, &r.item_conn, &after);
    debug_assert!(t["unknown"].as_array().is_some_and(|u| u.is_empty()), "copper-trace: output items without an origin: {}", t["unknown"]);
    // the recording's own time (history marks, sources, the before/after copies, this JSON); the
    // drawer's via notes are not in it (a few JSON values per via)
    r.trace_s = Some(src.hist.cost_s + (cost + t_tr.elapsed()).as_secs_f64());
    r.trace = Some(t.to_string());
}

/// pad-centre-price: the report line of the centre-distance hints ([`crate::topo::tidy::PadEndBreach::hint`]).
pub(crate) fn pad_off_centre_line(bs: &[crate::topo::tidy::PadEndBreach]) -> String {
    use crate::topo::tidy::PadEndKind as K;
    let hints: Vec<&crate::topo::tidy::PadEndBreach> = bs.iter().filter(|b| b.hint() && b.off > 1_000.0).collect();
    let n = |k: K| hints.iter().filter(|b| b.kind == k).count();
    let worst = hints.iter().map(|b| b.off).fold(0.0, f64::max);
    format!(
        "pad_off_centre: {} trace ends inside a pad of their net off its centre after KiCad's Cleanup (every kind: Terminal {}, Junction {}, Tee {}, PassThrough {}; a free end counts where Cleanup leaves it, so it can differ from 'pad ends off centre'; Cleanup keeps them, its interactive router links a pad only at its centre; priced by [factors] pad_off_centre), largest {:.3} mm",
        hints.len(),
        n(K::Terminal),
        n(K::Junction),
        n(K::Tee),
        n(K::PassThrough),
        worst / 1e6
    )
}

/// Decompose `model` on its routable layers and report every connection as failed with
/// `reason`, nets summarised as the plugin expects. O(decompose + C·N).
pub(crate) fn unrouted(model: &BoardModel, opts: &Options, reason: &str) -> RouteResult {
    let t0 = Instant::now();
    let mut warnings: Vec<String> = vec![reason.to_string()];
    let mut routable: Vec<u32> = model
        .layers
        .iter()
        .filter(|l| l.routable)
        .map(|l| l.id)
        .collect();
    routable.sort_unstable();
    routable.dedup();
    if routable.is_empty() {
        warnings.push("no routable layer".into());
    }
    let dec = decompose(model, opts, &routable);
    warnings.extend(dec.warnings.iter().cloned());
    for (net, r) in &dec.skipped {
        warnings.push(format!("net {net} skipped: {r}"));
    }
    let first_layer = routable.first().copied().unwrap_or(0);
    let reports: Vec<ConnReport> = dec
        .connections
        .iter()
        .map(|c| {
            let name = dec.nets.iter().find(|n| n.net == c.net).map(|n| n.name.clone()).unwrap_or_default();
            ConnReport::blank(c.id, c.net, name, first_layer, c.width, "failed", reason, term_out(&c.from), term_out(&c.to))
        })
        .collect();
    let nets: Vec<NetRouteReport> = dec
        .nets
        .iter()
        .map(|n| {
            let count = n.connections.len();
            let status = if n.excluded {
                "excluded"
            } else if n.pour_served {
                "pour_served"
            } else if !n.in_scope {
                "out_of_scope"
            } else if count == 0 {
                "complete"
            } else {
                "failed"
            };
            NetRouteReport {
                net: n.net,
                name: n.name.clone(),
                status: status.into(),
                connections: count,
                routed: 0,
                partial: 0,
                failed: count,
                vias: 0,
                length_nm: 0,
                length_outside_pads_nm: 0,
            }
        })
        .collect();
    let nets_total = nets.iter().filter(|n| n.connections > 0).count();
    let failed = reports.len();
    RouteResult {
        items: Vec::new(),
        remove_uuids: Vec::new(),
        connections_total: reports.len(),
        connections: reports,
        nets,
        routed: 0,
        partial: 0,
        failed,
        nets_total,
        nets_routed: 0,
        total_length_nm: 0,
        length_outside_pads_nm: 0,
        vias: 0,
        length_by_layer_nm: BTreeMap::new(),
        sites: 0,
        iterations: 0,
        converged: false,
        timed_out: false,
        stop_reason: "no engine".into(),
        runtime_s: t0.elapsed().as_secs_f64(),
        threads_used: 1,
        warnings,
        debug_switches: BTreeMap::new(),
        profile: None,
        item_conn: Vec::new(),
        variants: Vec::new(),
        moves: BTreeMap::new(),
        violations: Vec::new(),
        diff_pairs: Vec::new(),
        compass: None,
        plan: None,
        trace: None,
        stages: None,
        trace_s: None,
        trace_src: None,
        limit: None,
        bests: Vec::new(),
        erbs: None,
        draw_absorb: None,
        counters: None,
    }
}

#[cfg(test)]
mod tests {

    /// pad-centre-price: the count line names every kind, counts only the hints (not an
    /// edge-clear or blocked-centre end, not one within 1 um of the centre) and the largest.
    #[test]
    fn pad_off_centre_line_counts_the_hints_by_kind() {
        use super::pad_off_centre_line;
        use crate::topo::tidy::{PadEndBreach, PadEndKind as K};
        let b = |kind: K, off: f64, edge: bool, blocked: bool| PadEndBreach { kind, net: 1, layer: 0, pad: "U1.1".into(), at: (0, 0), off, edge, centre_blocked: blocked, wire: None };
        assert!(pad_off_centre_line(&[]).starts_with("pad_off_centre: 0 trace ends inside a pad of their net off its centre after KiCad's Cleanup (every kind: Terminal 0, Junction 0, Tee 0, PassThrough 0;"));
        let l = pad_off_centre_line(&[b(K::Terminal, 250_000.0, false, false), b(K::Terminal, 100_000.0, false, false), b(K::Junction, 50_000.0, false, false), b(K::Tee, 700_000.0, false, false), b(K::Tee, 300_000.0, false, false), b(K::PassThrough, 30_000.0, false, false), b(K::PassThrough, 0.0, false, false), b(K::Terminal, 900_000.0, true, false), b(K::Terminal, 900_000.0, false, true)]);
        assert!(l.starts_with("pad_off_centre: 6 trace ends inside a pad of their net off its centre after KiCad's Cleanup (every kind: Terminal 2, Junction 1, Tee 2, PassThrough 1;"), "{l}");
        assert!(l.ends_with("largest 0.700 mm"), "{l}");
    }

    use super::{exit_pins, violation_class};
    use crate::geom::Vec2;

    #[test]
    fn violation_classes() {
        let ex = vec!["U1:56".to_string(), "U1:58".to_string()];
        // A neighbour pin of its own terminal, directly or as the first failed check (M-C).
        assert_eq!(violation_class("pad:U1:58", "drawing: clearance gap", &ex), "pad_exit");
        assert_eq!(violation_class("track of D10 (item:3)", "drawing: clearance gap 0.097 mm < 0.150 mm against pad:U1:58 on layer F.Cu", &ex), "pad_exit");
        // cm1-room: another pin of the same part, not next to the terminal, is no pad exit.
        assert_eq!(violation_class("pad:U1:15", "drawing: clearance gap", &ex), "static");
        assert_eq!(violation_class("pad:U1:580", "drawing: clearance gap", &ex), "static", "a number is matched whole");
        assert_eq!(violation_class("track of D10 (item:3)", "drawing: clearance gap 0.097 mm < 0.150 mm against pad:U1:15 on layer F.Cu", &ex), "foreign_copper");
        assert_eq!(violation_class("track of X (item:3)", "via 1 of 2: no site in its interval", &ex), "via_site");
        assert_eq!(violation_class("via of X (item:3)", "drawing: passes a via of another net on the wrong side (topology)", &ex), "crossing");
        assert_eq!(violation_class("track of X (item:3)", "drawing: clearance gap 0.1 mm against item:9", &ex), "foreign_copper");
        assert_eq!(violation_class("pad:R3:1", "drawing: clearance gap 0.1 mm against pad:R3:1", &ex), "static");
        assert_eq!(violation_class("pad:U1:58", "drawing: clearance gap", &[]), "static", "no exit pins: no pad exit");
    }

    /// cm1-room: the exit pins of a terminal are its row and diagonal neighbours on its own part.
    #[test]
    fn exit_pins_are_the_row_and_diagonal_neighbours() {
        let v = |x: f64, y: f64| Vec2 { x, y };
        // A 3 x 3 ball grid at pitch 1 (centre ball "5"), a pin two pitches away, another part.
        let mut pads: Vec<(&str, &str, Vec2)> = Vec::new();
        let names = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
        for (i, n) in names.iter().enumerate() {
            pads.push(("U1", n, v((i % 3) as f64, (i / 3) as f64)));
        }
        pads.push(("U1", "10", v(3.0, 1.0)));
        pads.push(("R1", "1", v(1.0, 2.0)));
        let ex = exit_pins(&pads, 4);
        assert_eq!(ex, ["U1:1", "U1:2", "U1:3", "U1:4", "U1:6", "U1:7", "U1:8", "U1:9"]);
        // A corner ball: three neighbours, not the far corner (2 sqrt 2).
        assert_eq!(exit_pins(&pads, 0), ["U1:2", "U1:4", "U1:5"]);
        // Pin 10 (2 pitches from 5, 1 from 6): only 3, 6, 9 are within 1.5 of it.
        assert_eq!(exit_pins(&pads, 9), ["U1:3", "U1:6", "U1:9"]);
        // A part with one pad: none.
        assert!(exit_pins(&pads, 10).is_empty());
    }
}

#[cfg(test)]
mod route_pool_tests {
    use super::*;

    /// A plain std thread of a capped route runs `in_route_pool` work on the route's pool (n threads,
    /// all pool workers), never on rayon's global pool; without a handle it stays in place.
    #[test]
    fn std_thread_work_lands_in_the_route_pool() {
        let pool = std::sync::Arc::new(rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap());
        let p = pool.clone();
        let (n, idx) = std::thread::spawn(move || {
            let _g = set_route_pool(Some(p));
            in_route_pool(|| (rayon::current_num_threads(), rayon::current_thread_index()))
        })
        .join()
        .unwrap();
        assert_eq!(n, 2);
        assert!(idx.is_some_and(|i| i < 2));
        let none = std::thread::spawn(|| in_route_pool(rayon::current_thread_index)).join().unwrap();
        assert!(none.is_none());
    }

    /// F6: a route that panics gives its pool handle back (the guard), so no handle keeps the pool's
    /// threads alive after it; the handle before (here none) is back.
    #[test]
    fn a_panic_gives_the_handle_back() {
        let pool = std::sync::Arc::new(rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap());
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _g = set_route_pool(Some(pool.clone()));
            panic!("route panics");
        }));
        assert!(r.is_err());
        assert!(route_pool().is_none());
        assert_eq!(std::sync::Arc::strong_count(&pool), 1, "no handle left");
    }
}
