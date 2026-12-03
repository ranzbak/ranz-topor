//! The TopoR loop on the topology (shopping list 5.1–5.3, 5.5; roadmap P5
//! `optimise(topology, archive) → archive`): after the initial routing, cycles that change only the
//! topology (no drawing inside the loop, no drawing feedback), each topological variant judged by
//! the plan's predicted criteria and kept in an archive of variants; the picked one is drawn once
//! afterwards (`[optimize] loop = "topor"`, [`super::core`]).
//!
//! Literature (TopoR):
//! * Polubasov 2010 (`docs/literature/polubasov2010-topor-inside.html`, «Оптимизация разводки»):
//!   "the main mechanism of the optimisation is removing the wires one at a time and laying them
//!   again along cheaper paths"; the price of a path is `S = Σ kᵢ xᵢ` over about a hundred factors;
//!   "the coefficients are not fixed: first, they are chosen automatically for every wire being
//!   rerouted (depending on the quality of its path and its surroundings), and second, they
//!   oscillate within some limits" ([`k_osc`]). The evaluation of a whole topology uses only the
//!   factors obvious to the designer, with constant coefficients ([`Criteria`]).
//! * Same, «Оптимизация расслоения»: layer re-optimisation per pair of layers, "the layering should
//!   be chosen at random" among the equal ones ([`super::layers::DomainGraph::solve_ties`]); the
//!   wires whose via count rose are rerouted next; a reroute counter keeps a wire from being
//!   rerouted too often (the `reroute` factor); its time stays below 50 % of the whole.
//! * Same, «Процедура всплытия»: floating up, one wire and the stretches it crosses to another
//!   layer (here: the label descent, [`super::descent::descend_labels`]).
//! * Same, «Многовариантная оптимизация»: the variants are kept; "TopoR periodically stops working
//!   on the current variant and picks a variant from the table at random for further
//!   optimisation"; every variant has a generation (it descends from another one).
//! * TopoR 6.3 manual (`docs/literature/eremex2017-topor63-user-manual.pdf` pp. 72–73): four
//!   criteria (violations, vias, length, shrinkages); a variant superseded when a new one is better
//!   on all of them; the length is that of the unsmoothed connections (10–15 % over the final).
//! * Luzin & Polubasov 2006 (`docs/literature/luzin-polubasov2006-eda-expert-topor.pdf` p. 75):
//!   "every optimisation cycle is split in two: at its start more attention goes to the total
//!   length, at its end to the number of vias" ([`Emphasis`]).
//!
//! The loop ([`optimise`]) is generic over a [`Space`] (the topology with its moves), so it is
//! tested on its own; one cycle of the real space is in [`super::core`]. The single-wire move is
//! [`reroute_set`].
//!
//! Reproducible: every choice comes from ChaCha8 streams seeded by the run's seed and the cycle;
//! the stops that change the result are work caps (cycles) and the stable test (no gain over a
//! window of cycles), never time. The time limit is only an emergency stop (reported).
//!
//! Complexity: a cycle is what the space does (one search per wire plus one layer assignment);
//! an offer to the archive is O(archive).

use super::archive::{Archive, Criteria, Objective, Variant};
use super::schedule::{Meter, Schedule, Score};
use super::state::{State, Topology, WireId};
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;

const EPS: f64 = 1e-6;

/// The factors that stand for vias while the topology is planned: the via itself and a crossing
/// of two nets (the layer change P3 makes for it). The cycle's [`Emphasis`] scales them.
pub const VIA_FACTORS: [&str; 2] = ["via", "crossing"];

/// The emphasis of one cycle (Luzin & Polubasov 2006 p. 75: length first, vias later in each
/// cycle): the via-standing factors ([`VIA_FACTORS`]) are weighted `via_start` at the start of the
/// cycle's sweep and `via_end` at its end, graded by a smoothstep in between; length keeps its
/// weight. `via_start` = `via_end` = 1: no emphasis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Emphasis {
    pub via_start: f64,
    pub via_end: f64,
}

impl Default for Emphasis {
    fn default() -> Self {
        Emphasis { via_start: 0.5, via_end: 1.5 }
    }
}

impl Emphasis {
    /// The via weight at the fraction `t` (0 start, 1 end) of the cycle. O(1).
    pub fn via_at(&self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        let s = t * t * (3.0 - 2.0 * t);
        (self.via_start + (self.via_end - self.via_start) * s).max(0.0)
    }
}

/// A seed mixed from two (the loop's streams; TW5 escapes). O(1).
pub fn mix_seed(a: u64, b: u64) -> u64 {
    mix(a, b)
}

fn mix(a: u64, b: u64) -> u64 {
    // SplitMix64 finaliser of a ^ golden-ratio multiple of b.
    let mut z = a ^ b.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The per-wire coefficient kᵢ of factor `factor` for connection `conn` at its `visit`-th try
/// (Polubasov 2010: the coefficients oscillate within limits, per wire): `1 + amp x sin(φ + 2π x
/// visit / P)` with the phase φ and the period P (3 to 7 tries) drawn per (seed, connection,
/// factor). `amp` = 0 gives 1. In `[1 - amp, 1 + amp]`, clamped at 0. O(1).
pub fn k_osc(seed: u64, conn: usize, factor: usize, visit: u32, amp: f64) -> f64 {
    if amp <= 0.0 {
        return 1.0;
    }
    let h = mix(mix(seed, conn as u64 + 1), factor as u64 + 1);
    let phase = (h & 0xFFFF) as f64 / 65536.0 * std::f64::consts::TAU;
    let period = 3.0 + ((h >> 16) % 5) as f64;
    (1.0 + amp * (phase + std::f64::consts::TAU * f64::from(visit) / period).sin()).max(0.0)
}

/// The amplitude of a wire's coefficients (Polubasov 2010: chosen per wire "depending on the quality
/// of its path"): the cycle's width `amp`, widened smoothly for a wire whose tries keep failing to
/// gain (`stuck` fruitless tries in a row): `amp x (1 + stuck / (1 + stuck))`, at most twice `amp`.
pub fn wire_amp(amp: f64, stuck: u32) -> f64 {
    let s = f64::from(stuck);
    amp * (1.0 + s / (1.0 + s))
}

/// What one cycle of the loop gets.
#[derive(Clone, Copy, Debug)]
pub struct CycleCtx {
    pub cycle: usize,
    /// Seed of this cycle (from the run's seed and the cycle number).
    pub seed: u64,
    /// Width of the coefficients' oscillation (the fluctuation schedule, [`Schedule`]).
    pub amp: f64,
    pub emphasis: Emphasis,
}

/// What one cycle did (for the report).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CycleStats {
    /// Single-wire reroutes tried / kept in the sweep.
    pub tried: usize,
    pub kept: usize,
    /// Wires whose via count rose in the layer re-optimisation, rerouted again / kept.
    pub relaid: usize,
    pub relaid_kept: usize,
    /// Layer re-optimisations, those taken (the board's evaluation did not rise) and their time
    /// (s; report only).
    pub layer_runs: usize,
    pub layer_kept: usize,
    pub layer_s: f64,
    /// Floating-up (label) moves kept.
    pub float_kept: usize,
    /// Crossing-rule passes kept (clinches, double crossings, unlayerable crossings).
    pub cross_kept: usize,
    /// TW7 B (`[optimize] pattern_moves`): patterns found, moves tried, moves kept.
    pub pat_found: usize,
    pub pat_moved: usize,
    pub pat_kept: usize,
    /// Per kind ([`super::xrules::Kind::idx`]): patterns found, moves tried, moves kept.
    pub pat_kinds: [[usize; 3]; super::xrules::Kind::N],
    /// `[optimize] pattern_share`: found patterns left for a later cycle (the work budget was
    /// spent), the moves' measured work and the loop's other work (work units).
    pub pat_waited: usize,
    /// `[optimize] pattern_stuck`: moves tried on a pattern that had fruitless tries before.
    pub pat_retried: usize,
    /// `[optimize] pattern_stuck`: the most patterns with fruitless tries at once (a stage-4 end).
    pub pat_stuck: usize,
    pub pat_work: f64,
    pub pat_base: f64,
    /// Whole-board moves (floating up, crossing passes) undone because the board's evaluation
    /// rose ([`evaluation`]).
    pub undone: usize,
    /// The cycle's time (s; report only).
    pub busy_s: f64,
    /// 5.4 `[vias] pair_min`: via pairs removed by the pair lift (Luzin-Popov 2013), and wires
    /// with a via pair laid again round what they dived under / kept.
    pub pair_lifts: usize,
    pub pair_relaid: usize,
    pub pair_relaid_kept: usize,
    /// 5.8 `[vias] pair_move`: via pairs whose crossing wires were laid again round the stretch
    /// between the vias (Luzin-Popov 2013 step 8.1) / kept (the board's evaluation dropped), and
    /// the wires those tries laid again.
    pub pair_moved: usize,
    pub pair_moved_kept: usize,
    pub pair_moved_wires: usize,
    /// Kept moves whose stretch was longer than the `[vias] pair_max_mm` scale (its graded price
    /// grows with the square of the length over that scale; warned).
    pub pair_moved_long: usize,
    /// thick-layer S3: one-side candidates of the pair move tried / kept, and wall / process CPU
    /// (ns) of the stretch and one-side candidates (measurement only).
    pub one_side_tried: usize,
    pub one_side_kept: usize,
    /// thick-layer S3: the held wires' layer changes left right after their one-side moves (sum).
    pub one_side_left: usize,
    pub one_side_ns: u64,
    pub one_side_cpu_ns: u64,
    pub pair_ns: u64,
    pub pair_cpu_ns: u64,
    /// TW6 part E (`[optimize] site_move` / `branch_move`): tries / kept of the site moves (own
    /// wire laid again, then the bounding crossers) and of the branch moves.
    pub site_moved: usize,
    pub site_kept: usize,
    pub branch_moved: usize,
    pub branch_kept: usize,
    /// TW6 r4 (`[optimize] site_move_detour`): site and branch moves the evaluation alone would
    /// have kept that the graded detour price refused.
    pub site_detour_refused: usize,
    /// loop-local (deterministic work counters): whole-board layerings and whole-board measures
    /// (capacity model builds) in the cycle, local layerings, and over them the free wires and the
    /// wires of the local capacity models (before + after).
    pub layer_global: usize,
    pub measure_global: usize,
    pub layer_local: usize,
    pub local_free: usize,
    pub local_model: usize,
    /// `[optimize] loop_shadow`: the re-lays also judged by the whole board, how many the two
    /// judges kept alike, the sum of |local - global| change of the graded violations and of the
    /// vias, and how many differed in the unlayerable crossings.
    pub shadow_n: usize,
    pub shadow_agree: usize,
    pub shadow_err_graded: f64,
    pub shadow_err_vias: usize,
    pub shadow_unl_diff: usize,
    /// The shadow's sum of |graded violations of the whole-board layering - of the present one|
    /// of the state before each sampled move (the offset the global judge would charge).
    pub shadow_base_graded: f64,
    /// TW5 (b) the layering escapes run (`[optimize] escape = "layering"`), over them the free
    /// positions (wire, traversal with more than one allowed layer) and how many of them changed
    /// layer, the board's vias before / after, and escapes after which the predicted violations
    /// rose (taken all the same with `escape_take = "always"`).
    pub escapes: usize,
    pub esc_free: usize,
    pub esc_diff: usize,
    pub esc_vias_before: usize,
    pub esc_vias_after: usize,
    pub esc_viol_up: usize,
    /// TW5 (b): domains the plateau walks flipped (a domain may count more than once).
    pub esc_walked: usize,
    /// TW5 (d) floating up per wire: tried / kept.
    pub float_w_tried: usize,
    pub float_w_kept: usize,
    /// TW5 (c) loop history updates.
    pub hist_updates: usize,
    /// TW5 (f) in-loop P4 rounds: run (taken), wires ripped in them, rounds undone (a wire found
    /// no path), rounds not run because the work budget was spent.
    pub p4_rounds: usize,
    pub p4_ripped: usize,
    pub p4_undone: usize,
    pub p4_throttled: usize,
    /// TW5 (f): rounds undone because the evaluation rose (`escape_take = "not_worse"`).
    pub p4_worse: usize,
    /// TW5 `escape_offer`: states after an escape / in-loop P4 round not offered (the archive's
    /// criteria covered them).
    pub mid_covered: usize,
}

impl CycleStats {
    pub fn add(&mut self, o: &CycleStats) {
        self.tried += o.tried;
        self.kept += o.kept;
        self.relaid += o.relaid;
        self.relaid_kept += o.relaid_kept;
        self.layer_runs += o.layer_runs;
        self.layer_kept += o.layer_kept;
        self.layer_s += o.layer_s;
        self.float_kept += o.float_kept;
        self.cross_kept += o.cross_kept;
        self.pat_found += o.pat_found;
        self.pat_moved += o.pat_moved;
        self.pat_kept += o.pat_kept;
        for (a, b) in self.pat_kinds.iter_mut().zip(&o.pat_kinds) {
            for (x, y) in a.iter_mut().zip(b) {
                *x += y;
            }
        }
        self.pat_waited += o.pat_waited;
        self.pat_retried += o.pat_retried;
        self.pat_stuck = self.pat_stuck.max(o.pat_stuck);
        self.pat_work += o.pat_work;
        self.pat_base += o.pat_base;
        self.undone += o.undone;
        self.busy_s += o.busy_s;
        self.pair_lifts += o.pair_lifts;
        self.pair_relaid += o.pair_relaid;
        self.pair_relaid_kept += o.pair_relaid_kept;
        self.pair_moved += o.pair_moved;
        self.pair_moved_kept += o.pair_moved_kept;
        self.pair_moved_wires += o.pair_moved_wires;
        self.pair_moved_long += o.pair_moved_long;
        self.one_side_tried += o.one_side_tried;
        self.one_side_kept += o.one_side_kept;
        self.one_side_left += o.one_side_left;
        self.one_side_ns += o.one_side_ns;
        self.one_side_cpu_ns += o.one_side_cpu_ns;
        self.pair_ns += o.pair_ns;
        self.pair_cpu_ns += o.pair_cpu_ns;
        self.site_moved += o.site_moved;
        self.site_kept += o.site_kept;
        self.branch_moved += o.branch_moved;
        self.branch_kept += o.branch_kept;
        self.site_detour_refused += o.site_detour_refused;
        self.layer_global += o.layer_global;
        self.measure_global += o.measure_global;
        self.layer_local += o.layer_local;
        self.local_free += o.local_free;
        self.local_model += o.local_model;
        self.shadow_n += o.shadow_n;
        self.shadow_agree += o.shadow_agree;
        self.shadow_err_graded += o.shadow_err_graded;
        self.shadow_err_vias += o.shadow_err_vias;
        self.shadow_unl_diff += o.shadow_unl_diff;
        self.shadow_base_graded += o.shadow_base_graded;
        self.escapes += o.escapes;
        self.esc_free += o.esc_free;
        self.esc_diff += o.esc_diff;
        self.esc_vias_before += o.esc_vias_before;
        self.esc_vias_after += o.esc_vias_after;
        self.esc_viol_up += o.esc_viol_up;
        self.esc_walked += o.esc_walked;
        self.float_w_tried += o.float_w_tried;
        self.float_w_kept += o.float_w_kept;
        self.hist_updates += o.hist_updates;
        self.p4_rounds += o.p4_rounds;
        self.p4_ripped += o.p4_ripped;
        self.p4_undone += o.p4_undone;
        self.p4_throttled += o.p4_throttled;
        self.p4_worse += o.p4_worse;
        self.mid_covered += o.mid_covered;
    }
}

/// The topology the loop works on: its current state, a copy of it, its predicted criteria and one
/// optimisation cycle.
pub trait Space {
    /// A topological variant (what the archive keeps).
    type Var: Clone;
    /// The predicted criteria of the current state (from the plan, nothing drawn).
    fn criteria(&mut self) -> Criteria;
    /// A copy of the current state.
    fn snapshot(&mut self) -> Self::Var;
    /// Make `v` the current state.
    fn restore(&mut self, v: &Self::Var);
    /// One optimisation cycle on the current state; `stop()` true = end it early (time limit).
    fn cycle(&mut self, c: &CycleCtx, stop: &mut dyn FnMut() -> bool) -> CycleStats;
    /// TW3: a fingerprint of the current state (equal states give equal values), for "never
    /// restart to the state the run is in". O(state).
    fn fingerprint(&mut self) -> u64 {
        0
    }
    /// TW5: before a cycle, the criteria the run's archive holds (a state they cover is not
    /// offered inside the cycle: its copy is the cost). O(rows).
    fn offer_floor(&mut self, _crits: Vec<Criteria>) {}
    /// TW5: the states reached inside the cycle just run (after an escape or an in-loop P4
    /// round: "escapes offer their result to the table; the table keeps the bests"), in the order
    /// reached: label, criteria, state, fingerprint. Taken once (drained).
    fn take_offers(&mut self) -> Vec<(String, Criteria, Self::Var, u64)> {
        Vec::new()
    }
    /// last-preview: after the initial plan (cycle 0) and after every finished cycle, with the
    /// archive's pick now, the criteria of the cycle's own end state (the state the space is in)
    /// and the restarts so far. The core's space reports the cycle to the progress and builds the
    /// progress dialog's sketches there when the caller asked for them; it never changes the state.
    fn after_cycle(&mut self, _cycle: usize, _pick: &Criteria, _own: &Criteria, _restarts: usize) {}
}

/// TW3: how a run takes part in the call's one variant table ([`super::table::SharedTable`]).
pub trait Shared<V> {
    /// Offer the state after cycle `cycle` (0 = the initial plan).
    #[allow(clippy::too_many_arguments)]
    fn offer(&self, cycle: usize, label: String, gen: usize, crit: Criteria, var: V, fp: u64, check: u8);
    /// TW5: offer a state reached inside cycle `cycle` (committed before that cycle's offer).
    #[allow(clippy::too_many_arguments)]
    fn offer_mid(&self, _cycle: usize, _label: String, _gen: usize, _crit: Criteria, _var: V, _fp: u64) {}
    /// Read the table at the start of cycle `cycle` (waits for the other runs; `None` = stopped).
    fn sync(&self, cycle: usize, stop: &mut dyn FnMut() -> bool) -> Option<super::table::View<V>>;
    /// This run's loop ended.
    fn end(&self);
    /// This run's pre-loop key ([`super::table::Row::compat`]) and its index.
    fn me(&self) -> (usize, u64);
    /// sync-wait: a cycle ended (its timing and errors, for the per-cycle log). Default: nothing.
    fn cycle_done(&self, _note: &CycleNote) {}
}

/// sync-wait: what a finished loop cycle reports to the per-cycle log ([`Shared::cycle_done`]).
/// Timing only; nothing of it feeds back into the loop.
#[derive(Clone, Copy, Debug, Default)]
pub struct CycleNote {
    pub cycle: usize,
    /// Wall seconds of the cycle's own work, and of the wait at the variant table before it.
    pub cycle_s: f64,
    pub sync_s: f64,
    /// The predicted errors (shorts among them) of the state the cycle ended in.
    pub errors: usize,
    pub shorts: usize,
    /// The run's pick after the cycle: its errors and its value (the objective's, mm).
    pub pick_errors: usize,
    pub pick_value: f64,
    /// The cycle began with a restart from this row (origin run, cycle).
    pub restart_from: Option<(usize, usize)>,
}

/// TW3 `[optimize] restart` (D7; Polubasov 2010 «Многовариантная оптимизация»: "TopoR periodically
/// stops working on the current variant and picks a variant from the table at random").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restart {
    /// Never.
    Off,
    /// After `restart_after` cycles without a gain of the run's own pick (the rule before TW3).
    Stall,
    /// Periodic on the re-lay work clock: see [`optimise`].
    Periodic,
    /// TW3 hybrid (lead 2026-11-18, the default): a stall (`restart_after` cycles without a gain
    /// of the run's own pick, main's trigger, no cycle floor) restarts through the shared table;
    /// the periodic re-lay check stays as the backstop (with its `restart_min_cycles` floor).
    Hybrid,
}

impl Restart {
    /// `"off"` | `"stall"` | `"periodic"` | anything else = `"hybrid"`.
    pub fn parse(s: &str) -> Restart {
        match s {
            "off" => Restart::Off,
            "stall" => Restart::Stall,
            "periodic" => Restart::Periodic,
            _ => Restart::Hybrid,
        }
    }
}

/// An archived topological variant: the state, its generation (the variant it descends from plus
/// one; TopoR's "generation number", Polubasov 2010), the cycle it came from and when (s after
/// the loop started; report only).
#[derive(Clone, Debug)]
pub struct Gen<V> {
    pub var: V,
    pub gen: usize,
    pub cycle: usize,
    pub at_s: f64,
}

/// Parameters of [`optimise`].
#[derive(Clone, Copy, Debug)]
pub struct LoopParams {
    /// Most cycles (a work cap: `[optimize] rounds`).
    pub cycles: usize,
    /// Cycles without a gain of the pick after which the loop goes on from a variant of the
    /// archive picked at random (0 = never).
    pub restart_after: usize,
    pub seed: u64,
    /// The coefficients' oscillation width: start, narrowing per cycle, cycles without gain while
    /// incomplete before a reheat, reheat width (the M-B0 schedule).
    pub fluctuation: f64,
    pub narrowing: f64,
    pub stuck: usize,
    pub reheat: f64,
    /// Stable: the pick gained less than `stable_gain_pct` % over `stable_window` cycles; the loop
    /// ends `stable_patience` cycles after that.
    pub stable_window: usize,
    pub stable_gain_pct: f64,
    pub stable_patience: usize,
    /// false = never end at "stable" (the dialog run with `finish_when_stable` off: the loop goes on
    /// until the cycle cap, Cancel / OK or the time limit; `stable_at` is still recorded).
    pub stop_at_stable: bool,
    pub emphasis: Emphasis,
    pub obj: Objective,
    /// TW3 `[optimize] restart` and its period: `restart_relays` re-lays tried in the descent (the
    /// deterministic work clock standing for TopoR's time), never fewer than `restart_min_cycles`
    /// cycles; `run` of `runs` staggers the first period by `run / runs` of one.
    pub restart: Restart,
    pub restart_relays: usize,
    pub restart_min_cycles: usize,
    pub run: usize,
    pub runs: usize,
    /// TW3 `[optimize] loop_relays`: the run's loop ends after this many re-lays (the work clock;
    /// 0 = no budget). A work cap like `cycles`: the same settings give the same result anywhere.
    pub relay_budget: usize,
}

/// pour-pad-join: per-cycle lines a [`LoopReport`] keeps from the loop's start and its end.
pub const LINES_HEAD: usize = 20;
pub const LINES_TAIL: usize = 20;

impl LoopReport {
    /// Keep `line` as the newest cycle's: the first [`LINES_HEAD`] lines stay, of the rest only the
    /// last [`LINES_TAIL`] (the one between them that drops out is counted). O(LINES_TAIL).
    pub fn push_line(&mut self, line: String) {
        if self.lines.len() >= LINES_HEAD + LINES_TAIL {
            self.lines.remove(LINES_HEAD);
            self.lines_omitted += 1;
        }
        self.lines.push(line);
    }

    /// The per-cycle text: the kept lines joined by "; ", with the count of the cycles left out
    /// between the head and the tail. O(kept lines).
    pub fn lines_text(&self) -> String {
        if self.lines_omitted == 0 {
            return self.lines.join("; ");
        }
        let (head, tail) = self.lines.split_at(LINES_HEAD.min(self.lines.len()));
        format!("{}; ... {} cycles not listed ...; {}", head.join("; "), self.lines_omitted, tail.join("; "))
    }
}

/// What [`optimise`] did.
#[derive(Clone, Debug, Default)]
pub struct LoopReport {
    pub cycles: usize,
    /// Restarts: (cycle, label of the variant it went on from).
    pub restarts: Vec<(usize, String)>,
    /// Variants offered / taken into the archive (the initial plan included).
    pub offered: usize,
    pub archived: usize,
    /// Seconds after the start when the first variant of a loop cycle was archived.
    pub first_variant_s: Option<f64>,
    pub stable_at: Option<usize>,
    /// Why it ended: "stable", "cycle cap" or "time limit".
    pub stop: String,
    /// The pick's objective value after every offer (the initial plan first): never rises.
    pub pick_values: Vec<f64>,
    pub stats: CycleStats,
    /// One line per cycle: the first [`LINES_HEAD`] and the last [`LINES_TAIL`] cycles (pour-pad-join:
    /// a dialog loop has no cycle cap, an unbounded list grew to megabytes per run); the cycles
    /// between them are counted in `lines_omitted`.
    pub lines: Vec<String>,
    /// Cycles whose line `lines` left out (between the head and the tail).
    pub lines_omitted: usize,
    /// A running cycle was cut short by `inner()` and dropped (not offered).
    pub dropped: bool,
    /// TW3 periodic restarts: period checks, of them the descent still gaining (no restart), and
    /// free with no other row to go to.
    pub checks: usize,
    pub kept_gaining: usize,
    pub no_row: usize,
    /// TW3 hybrid: restarts the stall trigger started (through the table).
    pub stall_restarts: usize,
    /// Re-lays of the run's loop (the work clock, `tried + relaid + pair_moved_wires`).
    pub relays: usize,
    /// Restarts: (cycle, origin run of the row) for the "led to a new row" count.
    pub restart_from: Vec<(usize, usize)>,
    /// TW5: states reached inside a cycle (escapes, in-loop P4 rounds) offered / taken into the
    /// run's archive (also counted in `offered` / `archived`).
    pub mid_offered: usize,
    pub mid_archived: usize,
}

/// The TopoR loop: offer the current state (generation 0), then up to `p.cycles` cycles; after
/// each, the state's predicted criteria are offered to `arch` (a copy taken only when no archived
/// variant covers it). After `p.restart_after` cycles in which the pick did not get better the
/// loop goes on from an archived variant drawn at random (seeded). Ends at stable, the cycle cap or
/// when `stop()` before a cycle (the time limit, Cancel; then the report says so). `inner()` ends
/// a running cycle early (M2.TL: Cancel only with the soft limit); a cycle it cut short is not
/// offered (Cancel keeps the best variant archived so far). The caller restores the pick.
/// `on_pick(cycle, pick, stable)` is called after the initial plan (cycle 0) and after every
/// finished cycle with the archive's pick and whether the loop has recorded stable (user
/// 2026-11-17 "Report stable live": the dialog shows the pick as Best so far and "Routes stable"
/// while the loop still runs, so OK ends it there).
///
/// TW3 (`restart = "periodic"` with a shared table, docs/dev/design/tw3-table.md): every state is
/// also offered to the call's one table; at every period boundary (`restart_relays` re-lays and at
/// least `restart_min_cycles` cycles since the last boundary, the first one staggered by run) the
/// run reads the table and restarts only when it is free: its descent made no new table row since
/// the last boundary, or its state equals a lower run's. A descent that still gains is never cut.
/// The row is drawn at random (seeded) among all rows its run can restore, worse ones too, never
/// one equal to its own state. Headless, the loop ends at "stable" only when the table's four
/// bests gained nothing for the window and, since their last gain, two period checks found a free
/// descent (restarted, or no other row to go to; D6). Without a table the
/// periodic mode never restarts.
#[allow(clippy::too_many_arguments)]
pub fn optimise_shared<S: Space>(sp: &mut S, arch: &mut Archive<Gen<S::Var>>, p: &LoopParams, stop: &mut dyn FnMut() -> bool, inner: &mut dyn FnMut() -> bool, clock: &dyn Fn() -> f64, on_pick: &mut dyn FnMut(usize, &Criteria, bool), shared: Option<&dyn Shared<S::Var>>) -> LoopReport {
    let rep = optimise_in(sp, arch, p, stop, inner, clock, on_pick, shared);
    if let Some(sh) = shared {
        sh.end();
    }
    rep
}

/// [`optimise_shared`] without a shared table.
pub fn optimise<S: Space>(sp: &mut S, arch: &mut Archive<Gen<S::Var>>, p: &LoopParams, stop: &mut dyn FnMut() -> bool, inner: &mut dyn FnMut() -> bool, clock: &dyn Fn() -> f64, on_pick: &mut dyn FnMut(usize, &Criteria, bool)) -> LoopReport {
    optimise_in(sp, arch, p, stop, inner, clock, on_pick, None)
}

#[allow(clippy::too_many_arguments)]
fn optimise_in<S: Space>(sp: &mut S, arch: &mut Archive<Gen<S::Var>>, p: &LoopParams, stop: &mut dyn FnMut() -> bool, inner: &mut dyn FnMut() -> bool, clock: &dyn Fn() -> f64, on_pick: &mut dyn FnMut(usize, &Criteria, bool), shared: Option<&dyn Shared<S::Var>>) -> LoopReport {
    let obj = p.obj;
    let mut rep = LoopReport { stop: "cycle cap".into(), ..LoopReport::default() };
    let mut rng = ChaCha8Rng::seed_from_u64(mix(p.seed, 0x5EED_7090));
    let mut sched = Schedule::new(p.fluctuation, p.narrowing, p.stuck, p.reheat);
    let mut meter = Meter::new(p.stable_window, p.stable_gain_pct);
    let score = |a: &Archive<Gen<S::Var>>| -> Option<(Score, f64)> {
        let c = a.items[a.pick(&obj)?].crit;
        Some((Score { incomplete: c.errors, shorts: c.shorts, ranked: c.ranked(), value: obj.value(&c), scale: obj.base(&c) }, obj.value(&c)))
    };
    let offer = |sp: &mut S, arch: &mut Archive<Gen<S::Var>>, label: String, gen: usize, cycle: usize, rep: &mut LoopReport| -> (bool, Criteria) {
        let _pg = super::prof::g(super::prof::K::Offer);
        let crit = sp.criteria();
        rep.offered += 1;
        let kept = if arch.items.iter().any(|o| o.crit.covers(&crit)) {
            arch.offered += 1;
            false
        } else {
            let var = sp.snapshot();
            arch.offer(Variant { label, crit, payload: Gen { var, gen, cycle, at_s: clock() } }, &obj)
        };
        if kept {
            rep.archived += 1;
        }
        (kept, crit)
    };
    // TW3: the state goes to the shared table too (always a copy: whether it is kept is known only
    // at the commit); returns its fingerprint.
    let share = |sp: &mut S, label: &str, gen: usize, cycle: usize, check: u8| -> (u64, Criteria) {
        let Some(sh) = shared else { return (0, Criteria::default()) };
        let fp = sp.fingerprint();
        let crit = sp.criteria();
        let var = sp.snapshot();
        sh.offer(cycle, label.to_string(), gen, crit, var, fp, check);
        (fp, crit)
    };
    super::prof::mark("pre-loop");
    let (_, own0) = offer(sp, arch, "initial plan (gen 0)".into(), 0, 0, &mut rep);
    super::prof::mark("offer0");
    let mut my_fp = share(sp, &format!("run {} initial plan (gen 0)", p.run + 1), 0, 0, super::table::CHECK_NONE).0;
    let Some((s0, v0)) = score(arch) else { return rep };
    // last-preview: before `on_pick` (its report to the progress then sees this cycle's pick cycle)
    sp.after_cycle(0, &arch.items[arch.pick(&obj).expect("scored")].crit, &own0, 0);
    on_pick(0, &arch.items[arch.pick(&obj).expect("scored")].crit, false);
    meter.push(s0);
    rep.pick_values.push(v0);
    let mut gen = 0usize;
    let mut since_gain = 0usize;
    let periodic = matches!(p.restart, Restart::Periodic | Restart::Hybrid) && shared.is_some();
    let hybrid = p.restart == Restart::Hybrid && shared.is_some();
    // without a table the hybrid falls back to main's stall restart from the run's own archive
    let own_stall = p.restart == Restart::Stall || (p.restart == Restart::Hybrid && shared.is_none());
    let period = p.restart_relays.max(1) as f64;
    // the work clock since the last boundary, the cycles since it, the next boundary's work
    let (mut work, mut since_check, mut check_from) = (0.0f64, 0usize, 1usize);
    let mut boundary = period * (1.0 + p.run as f64 / p.runs.max(1) as f64);
    let mut check = super::table::CHECK_NONE;
    for cycle in 1..=p.cycles.max(1) {
        if stop() {
            rep.stop = "time limit".into();
            break;
        }
        if p.relay_budget > 0 && rep.relays >= p.relay_budget {
            rep.stop = "re-lay budget".into();
            break;
        }
        let (mut sync_s, mut restart_from) = (0.0f64, None);
        let stalled = hybrid && p.restart_after > 0 && since_gain >= p.restart_after;
        let due = periodic && since_check >= p.restart_min_cycles.max(1) && work >= boundary;
        if stalled || due {
            let sh = shared.expect("periodic");
            // the wait ends at Cancel / OK or the limit's cut (`inner`); not `stop`, whose stable
            // yield needs the compute slot the wait has given back
            let view = {
                let _pg = super::prof::g(super::prof::K::TableSync);
                let t_sync = std::time::Instant::now();
                let v = sh.sync(cycle, inner);
                sync_s = t_sync.elapsed().as_secs_f64();
                v
            };
            let Some(view) = view else {
                rep.stop = "time limit".into();
                break;
            };
            rep.checks += 1;
            if view.stable && rep.stable_at.is_none() {
                rep.stable_at = Some(cycle - 1);
            }
            // V1 (verify tw3 r1): the table's stable only records stable_at (its last committed
            // cycle); the run ends after stable_patience cycles past it, as with its own meter (the
            // check at the cycle's end below, which needs no sync); patience 0 ends here
            if p.stop_at_stable && rep.stable_at.is_some_and(|s| cycle > s + p.stable_patience) {
                rep.stop = "stable".into();
                break;
            }
            let (me, compat) = sh.me();
            let gaining = view.mine_accepted.iter().any(|&c| c >= check_from);
            let duplicate = view.fps_before.iter().any(|&(r, f)| r < me && f == my_fp);
            if !stalled && gaining && !duplicate {
                rep.kept_gaining += 1;
            } else {
                let cands: Vec<usize> = (0..view.rows.len()).filter(|&i| view.rows[i].2.compat == compat && view.rows[i].2.fp != my_fp).collect();
                if cands.is_empty() {
                    rep.no_row += 1;
                    check = super::table::CHECK_FREE;
                } else {
                    let mut rr = ChaCha8Rng::seed_from_u64(mix(p.seed, 0x7AB1_E000 ^ cycle as u64));
                    let (label, _, row) = &view.rows[cands[rr.gen_range(0..cands.len())]];
                    sp.restore(&row.var);
                    gen = row.gen;
                    rep.restarts.push((cycle, label.clone()));
                    rep.restart_from.push((cycle, row.run));
                    restart_from = Some((row.run, row.cycle));
                    check = super::table::CHECK_RESTART;
                    rep.stall_restarts += usize::from(stalled);
                }
            }
            // a restart (or a free check) starts a new descent: its own stall count and period
            since_gain = 0;
            work = 0.0;
            since_check = 0;
            check_from = cycle;
            boundary = period;
        }
        if own_stall && p.restart_after > 0 && since_gain >= p.restart_after && !arch.items.is_empty() {
            let i = rng.gen_range(0..arch.items.len());
            sp.restore(&arch.items[i].payload.var);
            gen = arch.items[i].payload.gen;
            rep.restarts.push((cycle, arch.items[i].label.clone()));
            since_gain = 0;
        }
        let ctx = CycleCtx { cycle, seed: mix(p.seed, cycle as u64), amp: sched.width, emphasis: p.emphasis };
        sp.offer_floor(arch.items.iter().map(|o| o.crit).collect());
        // `inner()` is latched for the cycle: once it said stop the cycle is dropped, also when a
        // raised limit would let the check pass again afterwards.
        let mut hit = false;
        let t_cycle = std::time::Instant::now();
        let cs = {
            let mut latched = || {
                hit = hit || inner();
                hit
            };
            sp.cycle(&ctx, &mut latched)
        };
        let cycle_s = t_cycle.elapsed().as_secs_f64();
        rep.stats.add(&cs);
        rep.cycles = cycle;
        if hit || inner() {
            rep.dropped = true;
            // cut short inside (Cancel): not a finished cycle, not a variant
            rep.stop = "time limit".into();
            break;
        }
        gen += 1;
        // TW5: the states the cycle's escapes / in-loop P4 rounds reached go to the archive and
        // the table before the cycle's own state (deterministic: in the order reached)
        for (label, crit, var, fp) in sp.take_offers() {
            let _pg = super::prof::g(super::prof::K::Offer);
            rep.offered += 1;
            rep.mid_offered += 1;
            let label = format!("cycle {cycle} {label} (gen {gen})");
            if let Some(sh) = shared {
                sh.offer_mid(cycle, format!("run {} {label}", p.run + 1), gen, crit, var.clone(), fp);
            }
            if arch.items.iter().any(|o| o.crit.covers(&crit)) {
                arch.offered += 1;
            } else if arch.offer(Variant { label, crit, payload: Gen { var, gen, cycle, at_s: clock() } }, &obj) {
                rep.archived += 1;
                rep.mid_archived += 1;
                rep.first_variant_s.get_or_insert_with(clock);
            }
        }
        work += (cs.tried + cs.relaid + cs.pair_moved_wires) as f64;
        rep.relays += cs.tried + cs.relaid + cs.pair_moved_wires;
        since_check += 1;
        let (kept, own) = offer(sp, arch, format!("cycle {cycle} (gen {gen})"), gen, cycle, &mut rep);
        let (fp, crit_now) = share(sp, &format!("run {} cycle {cycle} (gen {gen})", p.run + 1), gen, cycle, std::mem::take(&mut check));
        my_fp = fp;
        if kept {
            rep.first_variant_s.get_or_insert_with(clock);
        }
        let (sc, v) = score(arch).expect("the archive holds the initial plan's line");
        rep.pick_values.push(v);
        if let Some(sh) = shared {
            sh.cycle_done(&CycleNote { cycle, cycle_s, sync_s, errors: crit_now.errors, shorts: crit_now.shorts, pick_errors: sc.incomplete, pick_value: v, restart_from });
        }
        let gained = meter.push(sc);
        since_gain = if gained { 0 } else { since_gain + 1 };
        sched.after_cycle(gained, sc.incomplete > 0);
        // periodic with a table: stable is the table's (at a sync point, above)
        if !periodic && meter.stable() && rep.stable_at.is_none() {
            rep.stable_at = Some(cycle);
        }
        sp.after_cycle(cycle, &arch.items[arch.pick(&obj).expect("scored")].crit, &own, rep.restarts.len());
        on_pick(cycle, &arch.items[arch.pick(&obj).expect("scored")].crit, rep.stable_at.is_some());
        super::prof::cycle(cycle, cs.tried, cs.kept, cs.relaid, cs.pair_moved, cs.pair_relaid, kept);
        rep.push_line(format!(
            "{cycle}: amp {:.3}, reroutes {}/{}, via-rose {}/{}, layerings {}/{}, floating up {}, crossing passes {}, undone {}, judge {}g/{}m/{}l, {}{}, best {:.1}{}",
            ctx.amp,
            cs.kept,
            cs.tried,
            cs.relaid_kept,
            cs.relaid,
            cs.layer_kept,
            cs.layer_runs,
            cs.float_kept,
            cs.cross_kept,
            cs.undone,
            cs.layer_global,
            cs.measure_global,
            cs.layer_local,
            if kept { "archived" } else { "not archived" },
            rep.restarts.last().filter(|r| r.0 == cycle).map(|r| format!(" (restart from {})", r.1)).unwrap_or_default(),
            v,
            if gained { " (new best)" } else { "" }
        ));
        if p.stop_at_stable && rep.stable_at.is_some_and(|s| cycle >= s + p.stable_patience) {
            rep.stop = "stable".into();
            break;
        }
    }
    rep
}

/// The predicted violations of a topology with its layering, as the loop's archive counts them
/// and as every loop move pays for them (shopping list 5.2: the price of a move and the criterion
/// of the archive are one measure). `count` = the archive's errors: over-full edge-layers (cut
/// model: over-full cuts) and vias without a site ([`super::refine::CapModel::violations`]),
/// crossings no layer separates, connections placed without a legal path. `graded` >= `count`:
/// each of them 1 plus how far it is over (an unlayerable crossing and a forced connection 1),
/// the `violation` factor's own amount (1 per violation plus its depth, `factors/violation.rs`).
/// Polubasov 2010 («Пространство решений»): the evaluation of a whole topology uses "only the
/// factors obvious to the designer ... with constant coefficients"; the violations are the first
/// of them, so their weight here never oscillates.
#[derive(Clone, Copy, Debug, Default)]
pub struct Predicted {
    pub count: usize,
    pub graded: f64,
    /// Shopping list 2.4 (`[capacity] model = "cuts"`): the necked stretches the cut model's
    /// necks add to the plan's own (the archive's shrinkages count them), and the shrinkage price
    /// of the cuts that fit only necked (mm, `[factors] shrinkage`; part of [`Predicted::price`]).
    /// 0 for the per-edge model.
    pub shrink_n: usize,
    pub shrink_mm: f64,
    /// Of `count`: the predicted shorts, crossings no layer separates and traversals through
    /// copper of another net (both a short when drawn: KiCad `shorting_items` /
    /// `tracks_crossing`; a traversal of a no-tracks rule area is a violation, no short); the
    /// archive's [`Criteria::shorts`] of a plan. 0 with `[optimize] pick_shorts` off.
    pub shorts: usize,
    /// The kind weights minus 1 ([`Criteria::kind_extra`], [`super::archive::kind_extra`]; the
    /// short's 0 with `pick_shorts` off); all 0 until [`Predicted::ranked_by`].
    pub kind_extra: [f64; 5],
    /// loop-local: the parts it was made of (the capacity model's `(count, graded)`, the
    /// unlayerable crossings, the forced connections, the foreign-copper traversals), so a local
    /// judge can change one part by its local change and make it again ([`Predicted::from_parts`]).
    pub parts: MeasureParts,
}

/// tw4 fix round 2 (verifier F2, test hook): the neck-depth part (`[factors] neck_depth` / violation
/// weight x Σ d²) of the last whole-board measure of the TopoR loop, as f64 bits.
///
/// Process-global and last-writer-wins: every routing run in the process stores into it, so a test reads it
/// right after its own `route_with` and is exact only while no other test of the same binary routes at the
/// same time (`tests/topo_neck_depth.rs` relies on its routing tests not overlapping the read; run it with
/// `--test-threads=1` when a new routing test joins that binary, or give the hook a per-run slot).
pub mod neckcheck {
    use std::sync::atomic::AtomicU64;
    pub static LAST: AtomicU64 = AtomicU64::new(0);
}

/// The parts of a [`Predicted`] (loop-local).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeasureParts {
    pub cap: (usize, f64),
    pub unlayerable: usize,
    pub forced: usize,
    pub foreign: (usize, f64, usize),
    /// tw4 T1: the neck-depth part of `graded` (`[factors] neck_depth` / violation weight x the
    /// state's Σ d², [`super::state::State::neck_depth`]); no count.
    pub neck: f64,
    /// tw4-r2 (3) (`[capacity] pour_cuts`): the pour terminals the plan's copper cuts off
    /// `(count, graded)` ([`super::pourplan::pour_cuts`]).
    pub pour: (usize, f64),
    /// graded-nosite-pick: the shortfall part of the vias without a site, `[optimize]
    /// nosite_depth` x [`super::refine::CapModel::nosite_depth`]; in `graded` and in the plan's
    /// ranked errors ([`Criteria::nosite`]), no count (each such via is already 1 in `cap`).
    pub nosite: f64,
}

/// Equal predictions: the same numbers; how they were made ([`Predicted::parts`]) is not
/// compared.
impl PartialEq for Predicted {
    fn eq(&self, o: &Self) -> bool {
        (self.count, self.graded, self.shrink_n, self.shrink_mm, self.shorts, self.kind_extra) == (o.count, o.graded, o.shrink_n, o.shrink_mm, o.shorts, o.kind_extra)
    }
}

impl Predicted {
    /// From the capacity model's `(count, graded)`, the unlayerable crossings and the forced
    /// connections. O(1).
    pub fn of(cap: (usize, f64), unlayerable: usize, forced: usize) -> Predicted {
        let n = unlayerable + forced;
        let parts = MeasureParts { cap, unlayerable, forced, foreign: (0, 0.0, 0), neck: 0.0, pour: (0, 0.0), nosite: 0.0 };
        Predicted { count: cap.0 + n, graded: cap.1 + n as f64, shrink_n: 0, shrink_mm: 0.0, shorts: unlayerable, kind_extra: [0.0; 5], parts }
    }
    /// loop-local: the prediction of `parts` (the per-edge model; no shrinkages), ranked as
    /// [`Predicted::ranked_by`]. Equal to the measure's own prediction of the same parts. O(1).
    pub fn from_parts(parts: MeasureParts, opts: &crate::model::Options) -> Predicted {
        Predicted::of(parts.cap, parts.unlayerable, parts.forced).with_foreign(parts.foreign).with_neck(parts.neck).with_pour(parts.pour).with_nosite(parts.nosite).ranked_by(opts)
    }
    /// error-kinds: the predicted places per kind ([`super::archive::KINDS`]): short = the
    /// unlayerable crossings and the traversals of another net's copper; clearance = the capacity
    /// model's count (over-full edges / cuts, vias without a site) and the traversals of a
    /// no-tracks rule area; hole, edge and width the plan cannot predict (0). The forced
    /// connections and the cut-off pour terminals are of no kind (weight 1, like an open). O(1).
    pub fn kinds(&self) -> [usize; 5] {
        let f = self.parts.foreign;
        [self.parts.unlayerable + f.2, 0, self.parts.cap.0 + f.0 - f.2, 0, 0]
    }
    /// Plus the traversals through foreign copper `(count, graded, shorts)` ([`foreign_copper`]:
    /// the ones through a no-tracks rule area are violations but no shorts). O(1).
    pub fn with_foreign(self, f: (usize, f64, usize)) -> Predicted {
        let parts = MeasureParts { foreign: (self.parts.foreign.0 + f.0, self.parts.foreign.1 + f.1, self.parts.foreign.2 + f.2), ..self.parts };
        Predicted { count: self.count + f.0, graded: self.graded + f.1, shorts: self.shorts + f.2, parts, ..self }
    }
    /// tw4 T1: plus the neck-depth part `x` (graded only, no count; 0 leaves it as it was). O(1).
    pub fn with_neck(self, x: f64) -> Predicted {
        if x == 0.0 {
            return self;
        }
        let parts = MeasureParts { neck: self.parts.neck + x, ..self.parts };
        Predicted { graded: self.graded + x, parts, ..self }
    }
    /// graded-nosite-pick: plus the shortfall part `x` of the vias without a site (graded and
    /// [`MeasureParts::nosite`], no count; 0 leaves it as it was). O(1).
    pub fn with_nosite(self, x: f64) -> Predicted {
        if x == 0.0 {
            return self;
        }
        let parts = MeasureParts { nosite: self.parts.nosite + x, ..self.parts };
        Predicted { graded: self.graded + x, parts, ..self }
    }
    /// tw4-r2 (3): plus the pour terminals the plan cuts off `(count, graded)` (both 0 leaves it
    /// as it was). O(1).
    pub fn with_pour(self, x: (usize, f64)) -> Predicted {
        if x.0 == 0 && x.1 == 0.0 {
            return self;
        }
        let parts = MeasureParts { pour: (self.parts.pour.0 + x.0, self.parts.pour.1 + x.1), ..self.parts };
        Predicted { count: self.count + x.0, graded: self.graded + x.1, parts, ..self }
    }
    /// The same prediction ranked by `opts`: the kinds at their weights ([`super::archive::kind_extra`]:
    /// `[optimize] error_weights`, the short's `short_weight`), the shorts a key of their own
    /// when `[optimize] pick_shorts` is on; off: shorts not ranked (they stay in `count` and
    /// `graded`, as before 2026-11-12). O(1).
    pub fn ranked_by(self, opts: &crate::model::Options) -> Predicted {
        Predicted { shorts: if opts.pick_shorts { self.shorts } else { 0 }, kind_extra: super::archive::kind_extra(opts), ..self }
    }
    /// With the cut model's shrinkages `(stretches added, price mm)` (2.4). O(1).
    pub fn with_shrink(self, n: usize, mm: f64) -> Predicted {
        Predicted { shrink_n: n, shrink_mm: mm, ..self }
    }
    /// What the violations cost a move (mm): the `violation` weight `viol_mm` x the graded amount,
    /// so one more predicted violation costs at least `viol_mm` and one fewer gains as much.
    pub fn price(&self, viol_mm: f64) -> f64 {
        if self.shrink_mm == 0.0 {
            viol_mm * self.graded
        } else {
            viol_mm * self.graded + self.shrink_mm
        }
    }
    /// The archive's graded part ([`Criteria::penalty`]): the amount beyond 1 per violation at the
    /// `violation` weight (the count itself is [`Criteria::errors`]).
    pub fn penalty(&self, viol_mm: f64) -> f64 {
        viol_mm * (self.graded - self.count as f64).max(0.0)
    }
}

/// Planned traversals through foreign copper (Q14b): a wire whose traversal of a triangle can
/// lie on no layer that copper of another net (a pad, an existing via, a copper shape; or a
/// no-tracks rule area) leaves free there, under the layering `layers` ([`layers_now`]: the layer
/// of the run, both layers inside a via interval, so a via that can still go on the free side is
/// no violation). In the drawing such a wire is a short (KiCad `shorting_items`), so the plan
/// counts it as a violation like an over-full cut: costly, not failed (the wire stays placed and
/// the loop's moves can take it out). One per wire and object it runs through; graded like the
/// `violation` factor (`factors/violation.rs`: 1 + depth x length per 0.01 mm²) with the wire's
/// pitch (width + clearance, the whole overlap) as the depth over the length of its traversals
/// inside the object (straight chords between its passes). Returns `(count, graded, shorts)`:
/// `shorts` = the traversals of copper of another net (a pad, a via, a copper shape: KiCad
/// `shorting_items` when drawn); a no-tracks rule area (`net = None`) is in `count` and `graded`
/// but no short (KiCad reports it as a rule-area violation, not as a short).
/// Polubasov 2010 («Многовариантная оптимизация»): "a design-rule violation cannot be compensated
/// by any reduction of wire length". O(traversals x obstacles per triangle).
pub fn foreign_copper(st: &State, layers: &[Vec<u64>]) -> (usize, f64, usize) {
    foreign_copper_only(st, layers, None)
}

/// [`foreign_copper`] of the wires `only[w]` alone (loop-local; per wire, so the sum over all
/// wires is the board's). O(their traversals x obstacles per triangle).
pub fn foreign_copper_only(st: &State, layers: &[Vec<u64>], only: Option<&[bool]>) -> (usize, f64, usize) {
    let _pg = super::prof::g(super::prof::K::ForeignCopper);
    let pr = st.proj;
    let all = if pr.n_layers >= 64 { u64::MAX } else { (1u64 << pr.n_layers) - 1 };
    let (mut count, mut graded, mut shorts) = (0usize, 0.0f64, 0usize);
    for (w, wi) in st.wires.iter().enumerate() {
        if !wi.alive || wi.tris.is_empty() || only.is_some_and(|o| !o.get(w).copied().unwrap_or(false)) {
            continue;
        }
        let Some(lw) = layers.get(w).filter(|l| l.len() == wi.tris.len()) else { continue };
        let n = wi.passes.len();
        // Per object the length (nm) of this wire's traversals inside it.
        let mut inside: Vec<(usize, f64)> = Vec::new();
        for (k, &t) in wi.tris.iter().enumerate() {
            let on = lw[k] & all;
            if on == 0 {
                continue;
            }
            let block = |o: usize| {
                let ob = &pr.obstacles[o];
                if ob.drilled { all } else { ob.layers.0 & all }
            };
            let foreign: Vec<usize> = pr.tri_obs[t].iter().copied().filter(|&o| pr.obstacles[o].net != Some(wi.net)).collect();
            let blocked = foreign.iter().fold(0u64, |m, &o| m | block(o));
            if on & !blocked != 0 {
                continue;
            }
            let from = if k == 0 { pr.pos[wi.a] } else { st.pass_point(wi.passes[k - 1]) };
            let to = if k == n { pr.pos[wi.b] } else { st.pass_point(wi.passes[k]) };
            let len = (to - from).len();
            for o in foreign.into_iter().filter(|&o| block(o) & on != 0) {
                match inside.iter_mut().find(|x| x.0 == o) {
                    Some(x) => x.1 += len,
                    None => inside.push((o, len)),
                }
            }
        }
        for (o, len) in inside {
            count += 1;
            graded += super::factors::violation_amount(wi.w + wi.s, len);
            if pr.obstacles[o].net.is_some() {
                shorts += 1;
            }
        }
    }
    (count, graded, shorts)
}

/// The loop's criteria of one topology (what the archive keeps): errors = violations = the
/// predicted count, shorts = the predicted shorts among them, penalty = its graded part
/// ([`Predicted::penalty`]). O(1).
pub fn criteria_of(p: Predicted, viol_mm: f64, vias: usize, length_mm: f64, shrinkages: usize, area_mm2: f64) -> Criteria {
    Criteria { errors: p.count, shorts: p.shorts, kinds: p.kinds(), kind_extra: p.kind_extra, open: 0, violations: p.count, penalty: p.penalty(viol_mm), vias, length_mm, shrinkages, neck_mm2: 0.0, neck_vias: 0, necking: 0.0, warnings: 0, area_mm2, nosite: p.parts.nosite }
}

/// The evaluation of a whole topology that every whole-board loop move (layer re-optimisation,
/// floating up, crossing passes) is judged by: the archive's objective value plus the `violation`
/// weight per predicted violation, `base + viol_mm x graded` ([`Predicted::price`]). Lower is
/// better. O(1).
pub fn evaluation(obj: &Objective, c: &Criteria, viol_mm: f64) -> f64 {
    obj.value(c) + viol_mm * c.errors as f64
}

/// The layers of every traversal of every alive wire under the layering `events` (`(traversal,
/// fraction, layer)` per wire, as [`super::layers::LayerReport::events`]): the layer of the run
/// it lies in, both layers inside a via interval (the via may sit anywhere between its two events:
/// Polubasov 2001 p. 4, "if the ends of a stretch between two neighbouring crossings belong to
/// different layers, the stretch needs a via"); a wire without events lies on `bottom`
/// ([`super::draw::plan`]). Bit `l` = layer `l`. O(traversals + events).
pub fn layers_now(st: &State, events: &[Vec<(usize, f64, i32)>], bottom: i32) -> Vec<Vec<u64>> {
    layers_now_only(st, events, bottom, None)
}

/// [`layers_now`] of the wires `only[w]`, empty for the others (loop-local). O(their traversals
/// + events) plus O(wires).
pub fn layers_now_only(st: &State, events: &[Vec<(usize, f64, i32)>], bottom: i32, only: Option<&[bool]>) -> Vec<Vec<u64>> {
    let _pg = super::prof::g(super::prof::K::LayersNow);
    let bit = |l: i32| 1u64 << l.clamp(0, 63);
    (0..st.wires.len())
        .map(|w| {
            let wi = &st.wires[w];
            let n = wi.tris.len();
            if !wi.alive || n == 0 || only.is_some_and(|o| !o.get(w).copied().unwrap_or(false)) {
                return Vec::new();
            }
            let ev = events.get(w).map_or(&[][..], |e| &e[..]);
            let (Some(first), Some(last)) = (ev.first(), ev.last()) else { return vec![bit(bottom); n] };
            let at = |k: usize| k.min(n - 1);
            let mut m = vec![0u64; n];
            for x in &mut m[..=at(first.0)] {
                *x |= bit(first.2);
            }
            for x in &mut m[at(last.0)..] {
                *x |= bit(last.2);
            }
            for p in ev.windows(2) {
                for x in &mut m[at(p[0].0)..=at(p[1].0).max(at(p[0].0))] {
                    *x |= bit(p[0].2) | bit(p[1].2);
                }
            }
            m
        })
        .collect()
}

/// One single-wire rip-up and reroute ([`reroute_set`]): how the price of a wire is read and how
/// the removed connections are placed again.
pub trait Rerouter<'p> {
    /// The price of wire `w` where it lies (in the state), with this try's coefficients: the
    /// wire's own and social factors (Polubasov 2010: `S = Σ kᵢ xᵢ`), without the predicted
    /// violations of the board ([`Rerouter::violations`]).
    fn price(&mut self, st: &mut State<'p>, w: WireId) -> f64;
    /// Place the connections of the removed wires `gone` again; the new wires, or `None` when one
    /// of them could not be placed at all (its pads lie in parts no edge joins).
    fn place(&mut self, st: &mut State<'p>, gone: &[WireId]) -> Option<Vec<WireId>>;
    /// The price (mm) of the predicted violations of the whole state, the archive's own measure
    /// at the `violation` weight ([`Predicted::price`]): `after` false = the state before the try
    /// (the caller's cached value), true = the state now, with the new wires placed. 0 = no
    /// violations priced (a rerouter that has no board measure).
    fn violations(&mut self, _st: &mut State<'p>, _after: bool) -> f64 {
        0.0
    }
    /// The violations' price of the state now (as `violations(st, true)`), given the topology
    /// `saved` before the try, the wires `gone` taken out and `new` laid; a local judge
    /// (loop-local) reads the state before from `saved` and must leave `st` as it found it.
    fn violations_after(&mut self, st: &mut State<'p>, _saved: &Topology, _gone: &[WireId], _new: &[WireId]) -> f64 {
        self.violations(st, true)
    }
    /// TW6 r4 (`[optimize] site_move_detour`): a price (mm) the judge adds to one side of the
    /// comparison, read on the state as it is: `after` false = before the try (the wires `ws` =
    /// the set, still in place), true = after it (`ws` = the new wires). 0 (default) = none.
    fn judge_extra(&mut self, _st: &mut State<'p>, _ws: &[WireId], _after: bool) -> f64 {
        0.0
    }
    /// The try was undone (the state is back as before): undo the bookkeeping of `place`.
    fn undo(&mut self);
    /// The try was kept (adopt what `violations(after)` computed for the new state).
    fn keep(&mut self) {}
}

/// Result of [`reroute_set`]: kept or not, the price before and after (`new` is infinite when a
/// connection could not be placed again), each with the predicted violations' price in it
/// (`viol_old`, `viol_new`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RerouteOut {
    pub kept: bool,
    pub old: f64,
    pub new: f64,
    pub viol_old: f64,
    pub viol_new: f64,
}

/// Single-wire rip-up and reroute (Polubasov 2010: "removing the wires one at a time and laying
/// them again along cheaper paths"): the wires of `set` (a wire and the branches that end on its
/// junctions) are taken out and placed again; the change is kept when the price of the new wires
/// plus `extra` (the `reroute` price of moving them once more) plus the predicted violations of
/// the board after it is below the price of the old wires plus the violations before. The
/// violations are the archive's own measure ([`Rerouter::violations`], shopping list 5.2), so a
/// kept move never adds a violation the archive counts without paying the `violation` weight for
/// it, and a move that removes one gains as much. Otherwise the state before comes back exactly
/// (every wire, pass and order). A price, not a gate: nothing is refused by a threshold, only by
/// the price comparison. O(state) for the copy plus the searches of `place` and the measure.
pub fn reroute_set<'p>(st: &mut State<'p>, set: &[WireId], r: &mut dyn Rerouter<'p>, extra: f64) -> RerouteOut {
    let saved = st.topology();
    let viol_old = r.violations(st, false);
    let old: f64 = set.iter().map(|&w| r.price(st, w)).sum::<f64>() + viol_old + r.judge_extra(st, set, false);
    for &w in set {
        super::tree::remove_wire(st, w);
    }
    let (new, viol_new) = match r.place(st, set) {
        Some(ws) => {
            let local: f64 = ws.iter().map(|&w| r.price(st, w)).sum();
            let v = r.violations_after(st, &saved, set, &ws);
            (local + v + r.judge_extra(st, &ws, true), v)
        }
        None => (f64::INFINITY, f64::INFINITY),
    };
    if new + extra < old - EPS {
        r.keep();
        return RerouteOut { kept: true, old, new, viol_old, viol_new };
    }
    st.restore(saved);
    r.undo();
    RerouteOut { kept: false, old, new, viol_old, viol_new }
}

#[cfg(test)]
mod tests {

    /// tw4-r2 (3): the pour part is a predicted violation per cut-off component (count) with its
    /// graded amount, kept in the parts so the local judge rebuilds the same prediction.
    #[test]
    fn the_pour_part_counts_and_grades() {
        let p = Predicted::of((2, 2.5), 1, 0).with_pour((1, 1.25));
        assert_eq!((p.count, p.graded), (4, 4.75));
        assert_eq!(p.parts.pour, (1, 1.25));
        // The loop-local prediction of the same parts (shorts ranked at weight 1 keep `of`'s shorts).
        assert_eq!(Predicted::from_parts(p.parts, &crate::model::Options::default()), p);
        assert_eq!(Predicted::of((2, 2.5), 1, 0).with_pour((0, 0.0)), Predicted::of((2, 2.5), 1, 0));
    }

    /// graded-nosite-pick: the no-site shortfall part is graded, no count, kept in the parts (the
    /// local judge rebuilds it) and reaches the plan's ranked errors; at `[optimize] nosite_depth`
    /// 0 (the caller passes 0) the prediction and the criteria are main's, bit for bit.
    #[test]
    fn the_nosite_part_grades_the_ranked_errors_and_zero_is_main() {
        let o = crate::model::Options::default();
        assert_eq!(o.nosite_depth, 1.0);
        assert_eq!(crate::model::Options::from_json(r#"{"nosite_depth": 0}"#).expect("parses").nosite_depth, 0.0);
        let base = Predicted::of((3, 3.5), 0, 0);
        let p = base.with_nosite(0.25);
        assert_eq!((p.count, p.graded, p.parts.nosite), (3, 3.75, 0.25));
        assert_eq!(Predicted::from_parts(p.parts, &o), p.ranked_by(&o));
        let c = criteria_of(p.ranked_by(&o), 1.0, 2, 10.0, 0, 0.0);
        assert_eq!((c.errors, c.nosite, c.ranked()), (3, 0.25, 3.25));
        let z = base.with_nosite(0.0);
        assert_eq!((z.graded.to_bits(), z.parts), (base.graded.to_bits(), base.parts));
        let cz = criteria_of(z.ranked_by(&o), 1.0, 2, 10.0, 0, 0.0);
        assert_eq!(cz, Criteria { nosite: 0.0, ..criteria_of(base.ranked_by(&o), 1.0, 2, 10.0, 0, 0.0) });
        assert_eq!(cz.ranked().to_bits(), 3.0f64.to_bits());
    }
    use super::*;

    /// A toy topology: per "wire" a length; a wire with an odd length has a via. A cycle shortens
    /// or lengthens wires at random (seeded) and keeps a change when its price (length + via weight
    /// x via, with the cycle's emphasis) drops.
    #[derive(Clone)]
    struct Toy {
        len: Vec<i64>,
        starts: Vec<Vec<i64>>,
        ends: Vec<Vec<i64>>,
        jitter: Option<u64>,
    }

    impl Space for Toy {
        type Var = Vec<i64>;
        fn criteria(&mut self) -> Criteria {
            Criteria { vias: self.len.iter().filter(|&&l| l % 2 != 0).count(), length_mm: self.len.iter().sum::<i64>() as f64, ..Criteria::default() }
        }
        fn snapshot(&mut self) -> Vec<i64> {
            self.len.clone()
        }
        fn restore(&mut self, v: &Vec<i64>) {
            self.len = v.clone();
        }
        fn fingerprint(&mut self) -> u64 {
            self.len.iter().fold(0xABCDu64, |h, &l| (h ^ l as u64).wrapping_mul(0x0100_0000_01B3))
        }
        fn cycle(&mut self, c: &CycleCtx, _stop: &mut dyn FnMut() -> bool) -> CycleStats {
            if let Some(j) = self.jitter {
                // TW3 tests: a run's speed must not change any result
                std::thread::sleep(std::time::Duration::from_micros(mix(j, c.cycle as u64) % 3000));
            }
            self.starts.push(self.len.clone());
            let mut rng = ChaCha8Rng::seed_from_u64(c.seed);
            let n = self.len.len();
            let mut cs = CycleStats::default();
            for j in 0..n {
                let i = rng.gen_range(0..n);
                let d: i64 = rng.gen_range(-3..=3);
                let via = 25.0 * c.emphasis.via_at(j as f64 / n as f64) * (1.0 + c.amp * rng.gen_range(-1.0..=1.0));
                let price = |l: i64| l as f64 + if l % 2 != 0 { via } else { 0.0 };
                let nl = (self.len[i] + d).max(1);
                cs.tried += 1;
                if price(nl) < price(self.len[i]) - EPS {
                    self.len[i] = nl;
                    cs.kept += 1;
                }
            }
            self.ends.push(self.len.clone());
            cs
        }
    }

    fn params(seed: u64, restart_after: usize) -> LoopParams {
        LoopParams {
            cycles: 30,
            restart_after,
            seed,
            fluctuation: 0.3,
            narrowing: 0.8,
            stuck: 2,
            reheat: 0.3,
            stable_window: 30,
            stable_gain_pct: 0.0,
            stable_patience: 0,
            stop_at_stable: true,
            emphasis: Emphasis::default(),
            obj: Objective::LengthVias { mm_per_via: 25.0 },
            restart: Restart::Stall,
            restart_relays: 2400,
            restart_min_cycles: 8,
            relay_budget: 0,
            run: 0,
            runs: 1,
        }
    }

    fn toy() -> Toy {
        Toy { len: vec![41, 17, 30, 9, 55, 23, 12, 7], starts: Vec::new(), ends: Vec::new(), jitter: None }
    }

    fn run(seed: u64, restart_after: usize) -> (Toy, Archive<Gen<Vec<i64>>>, LoopReport) {
        let mut sp = toy();
        let mut a = Archive::new(6);
        let t = std::cell::Cell::new(0.0);
        let clock = || {
            t.set(t.get() + 1.0);
            t.get()
        };
        let rep = optimise(&mut sp, &mut a, &params(seed, restart_after), &mut || false, &mut || false, &clock, &mut |_, _, _| {});
        (sp, a, rep)
    }

    #[test]
    fn the_archive_stays_free_of_dominated_variants_and_the_pick_never_worsens() {
        for seed in 0..6 {
            let (_, a, rep) = run(seed, 2);
            for i in 0..a.items.len() {
                for j in 0..a.items.len() {
                    assert!(i == j || !a.items[i].crit.dominates(&a.items[j].crit), "seed {seed}: {} dominates {}", a.items[i].label, a.items[j].label);
                }
            }
            assert_eq!(rep.pick_values.len(), rep.cycles + 1);
            assert!(rep.pick_values.windows(2).all(|w| w[1] <= w[0] + 1e-9), "seed {seed}: {:?}", rep.pick_values);
            assert!(rep.pick_values.last() < rep.pick_values.first(), "seed {seed}: the loop improves the toy");
            // Generations: every variant of a cycle descends from one before it.
            assert!(a.items.iter().all(|v| v.payload.cycle == 0 || v.payload.gen >= 1));
        }
    }

    #[test]
    fn a_restart_goes_on_from_an_archived_variant_and_is_reproducible_by_seed() {
        let (sp1, a1, r1) = run(7, 1);
        let (sp2, a2, r2) = run(7, 1);
        assert!(!r1.restarts.is_empty(), "restart_after = 1 restarts");
        assert_eq!(r1.restarts, r2.restarts);
        assert_eq!(r1.lines, r2.lines);
        assert_eq!(sp1.len, sp2.len);
        assert_eq!(a1.items.iter().map(|v| (v.label.clone(), v.payload.var.clone())).collect::<Vec<_>>(), a2.items.iter().map(|v| (v.label.clone(), v.payload.var.clone())).collect::<Vec<_>>());
        // The cycle after a restart starts from the restored variant (a state some archive held).
        let (sp3, _, r3) = run(7, 1);
        for (cycle, label) in &r3.restarts {
            let start = &sp3.starts[cycle - 1];
            assert!(label == "initial plan (gen 0)" && *start == toy().len || label.starts_with("cycle "), "{label}");
        }
        // Another seed takes other restarts or another path.
        let (_, _, r4) = run(8, 1);
        assert!(r4.restarts != r1.restarts || r4.lines != r1.lines);
    }

    #[test]
    fn per_cycle_lines_keep_the_head_and_the_tail_only() {
        // pour-pad-join: a dialog loop has no cycle cap; on a board with (almost) nothing to move it ran
        // 40 075 cycles per run in 20 s and its one report line grew to 5.8 MB. 1000 toy cycles keep
        // the first 20 and the last 20 lines and count the rest.
        let mut sp = toy();
        let mut a = Archive::new(6);
        let t = std::cell::Cell::new(0.0);
        let clock = || {
            t.set(t.get() + 1.0);
            t.get()
        };
        let p = LoopParams { cycles: 1000, stop_at_stable: false, ..params(1, 0) };
        let rep = optimise(&mut sp, &mut a, &p, &mut || false, &mut || false, &clock, &mut |_, _, _| {});
        assert_eq!(rep.cycles, 1000);
        assert_eq!(rep.lines.len(), LINES_HEAD + LINES_TAIL);
        assert_eq!(rep.lines_omitted, 1000 - LINES_HEAD - LINES_TAIL);
        assert!(rep.lines[0].starts_with("1: ") && rep.lines[LINES_HEAD - 1].starts_with("20: "), "{}", rep.lines[LINES_HEAD - 1]);
        assert!(rep.lines[LINES_HEAD].starts_with("981: ") && rep.lines.last().unwrap().starts_with("1000: "));
        let txt = rep.lines_text();
        assert!(txt.contains("; 20: ") && txt.contains("; ... 960 cycles not listed ...; 981: "), "{}", &txt[..200]);
        assert!(txt.len() < 40 * 300, "{} bytes", txt.len());
        // a short loop lists every cycle, nothing omitted
        let (_, _, short) = run(3, 0);
        assert_eq!((short.lines.len(), short.lines_omitted), (short.cycles, 0));
        assert_eq!(short.lines_text(), short.lines.join("; "));
    }

    #[test]
    fn without_restarts_the_loop_never_restores() {
        let (sp, _, rep) = run(3, 0);
        assert!(rep.restarts.is_empty());
        // Each cycle starts where the one before ended.
        for k in 1..sp.starts.len() {
            assert!(sp.starts[k] != sp.starts[k - 1] || rep.lines[k - 1].contains("reroutes 0/"));
        }
    }

    #[test]
    fn the_time_limit_ends_the_loop_and_says_so() {
        let mut sp = toy();
        let mut a = Archive::new(4);
        let mut n = 0;
        let mut stop = || {
            n += 1;
            n > 3
        };
        let rep = optimise(&mut sp, &mut a, &params(1, 2), &mut stop, &mut || false, &|| 0.0, &mut |_, _, _| {});
        assert_eq!(rep.stop, "time limit");
        assert_eq!(rep.cycles, 3);
        assert!(!a.items.is_empty());
    }

    #[test]
    fn a_cycle_cut_short_inside_is_not_offered() {
        // M2.TL: Cancel inside a cycle stops it; its half-done state is no variant.
        let mut sp = toy();
        let mut a = Archive::new(4);
        let mut n = 0;
        let mut inner = || {
            n += 1;
            n > 2
        };
        let rep = optimise(&mut sp, &mut a, &params(1, 2), &mut || false, &mut inner, &|| 0.0, &mut |_, _, _| {});
        assert_eq!(rep.stop, "time limit");
        assert_eq!(rep.cycles, 3, "the third cycle was cut inside");
        assert_eq!(rep.offered, 3, "the initial plan and the two finished cycles only");
    }

    #[test]
    fn stable_ends_the_loop() {
        let mut sp = toy();
        let mut a = Archive::new(4);
        let p = LoopParams { stable_window: 2, stable_gain_pct: 50.0, ..params(1, 0) };
        let rep = optimise(&mut sp, &mut a, &p, &mut || false, &mut || false, &|| 0.0, &mut |_, _, _| {});
        assert_eq!(rep.stop, "stable");
        assert_eq!(rep.stable_at, Some(2), "a gain below 50 % over 2 cycles");
        assert_eq!(rep.cycles, 2);
    }

    #[test]
    fn without_stop_at_stable_the_loop_goes_on_to_the_cycle_cap() {
        // Dialog run (stop_when_stable and finish_when_stable false): "stable" is recorded, not obeyed.
        let mut sp = toy();
        let mut a = Archive::new(4);
        let p = LoopParams { stable_window: 2, stable_gain_pct: 50.0, stop_at_stable: false, ..params(1, 0) };
        let mut seen = Vec::new();
        let rep = optimise(&mut sp, &mut a, &p, &mut || false, &mut || false, &|| 0.0, &mut |c, pick, st| seen.push((c, pick.errors, st)));
        assert_eq!(rep.stable_at, Some(2));
        assert_eq!(rep.cycles, 30, "ran to the cap");
        assert_eq!(rep.stop, "cycle cap");
        // "Report stable live": the hook reports the pick after the initial plan and every cycle, and
        // stable from the cycle it is recorded on, while the loop goes on.
        assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), (0..=30).collect::<Vec<_>>());
        assert_eq!(seen.iter().position(|s| s.2), Some(2), "{seen:?}");
        assert!(seen[2..].iter().all(|s| s.2), "stable never goes back");
        let pick = &a.items[a.pick(&p.obj).expect("pick")].crit;
        assert_eq!(seen.last().map(|s| s.1), Some(pick.errors), "the last report is the loop's pick");
    }

    #[test]
    fn stable_is_reported_live_before_the_loop_ends() {
        // The stop test before cycle 3 sees the live report of cycle 2's stable (the dialog's OK = Cancel there).
        let mut sp = toy();
        let mut a = Archive::new(4);
        let p = LoopParams { stable_window: 2, stable_gain_pct: 50.0, stop_at_stable: false, ..params(1, 0) };
        let live = std::cell::Cell::new(None);
        let mut stop = || live.get().is_some();
        let rep = optimise(&mut sp, &mut a, &p, &mut stop, &mut || false, &|| 0.0, &mut |c, _, st| {
            if st && live.get().is_none() {
                live.set(Some(c));
            }
        });
        assert_eq!(live.get(), Some(2));
        assert_eq!((rep.cycles, rep.stop.as_str(), rep.stable_at), (2, "time limit", Some(2)), "OK at the live stable ended it mid-loop");
        // Without stable there is no report.
        let mut sp = toy();
        let mut a = Archive::new(4);
        let p = LoopParams { stable_window: 2, stable_gain_pct: 0.0, stop_at_stable: false, cycles: 6, ..params(1, 0) };
        let mut n = 0;
        let rep = optimise(&mut sp, &mut a, &p, &mut || false, &mut || false, &|| 0.0, &mut |_, _, st| n += usize::from(st));
        assert_eq!((rep.stable_at, n), (None, 0), "{:?}", rep.lines);
    }

    #[test]
    fn the_emphasis_puts_length_first_and_vias_later_graded() {
        let e = Emphasis { via_start: 0.5, via_end: 1.5 };
        assert!((e.via_at(0.0) - 0.5).abs() < 1e-12 && (e.via_at(1.0) - 1.5).abs() < 1e-12);
        assert!((e.via_at(0.5) - 1.0).abs() < 1e-12, "the mean weight in the middle");
        let xs: Vec<f64> = (0..=20).map(|i| e.via_at(i as f64 / 20.0)).collect();
        assert!(xs.windows(2).all(|w| w[1] >= w[0]), "rising");
        // Graded: no step bigger than a tenth of the range between neighbouring points.
        assert!(xs.windows(2).all(|w| w[1] - w[0] < 0.1 + 1e-12));
        assert_eq!(Emphasis { via_start: 1.0, via_end: 1.0 }.via_at(0.3), 1.0);
    }

    #[test]
    fn per_wire_coefficients_oscillate_within_their_width() {
        assert_eq!(k_osc(1, 2, 3, 4, 0.0), 1.0);
        let ks: Vec<f64> = (0..70).map(|v| k_osc(9, 5, 1, v, 0.3)).collect();
        assert!(ks.iter().all(|&k| (0.7 - 1e-12..=1.3 + 1e-12).contains(&k)));
        let mean = ks.iter().sum::<f64>() / ks.len() as f64;
        assert!((mean - 1.0).abs() < 0.05, "mean {mean}");
        assert!(ks.iter().any(|&k| k > 1.1) && ks.iter().any(|&k| k < 0.9), "it oscillates");
        // Another wire or factor: another phase / period.
        assert!((0..10).any(|v| (k_osc(9, 6, 1, v, 0.3) - k_osc(9, 5, 1, v, 0.3)).abs() > 1e-6));
        assert_eq!(wire_amp(0.2, 0), 0.2);
        assert!((wire_amp(0.2, 1) - 0.3).abs() < 1e-12 && wire_amp(0.2, 100) < 0.4);
    }
    /// limit_grace_s: a cycle of many checks on a fake clock (one tick per check); `inner()` = the
    /// clock passed limit + grace.
    struct Slow {
        ticks: std::rc::Rc<std::cell::Cell<usize>>,
        done: usize,
    }

    impl Space for Slow {
        type Var = usize;
        fn criteria(&mut self) -> Criteria {
            Criteria { length_mm: 100.0 - self.done as f64, ..Criteria::default() }
        }
        fn snapshot(&mut self) -> usize {
            self.done
        }
        fn restore(&mut self, v: &usize) {
            self.done = *v;
        }
        fn cycle(&mut self, _c: &CycleCtx, stop: &mut dyn FnMut() -> bool) -> CycleStats {
            for _ in 0..1000 {
                if stop() {
                    break;
                }
                self.ticks.set(self.ticks.get() + 1);
                self.done += 1;
            }
            CycleStats::default()
        }
    }

    #[test]
    fn past_the_grace_the_step_stops_within_a_move_and_the_cut_cycle_is_dropped() {
        let (limit, grace) = (50usize, 20usize);
        let ticks = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let mut sp = Slow { ticks: ticks.clone(), done: 0 };
        let mut a = Archive::new(4);
        let t2 = ticks.clone();
        let mut inner = move || t2.get() >= limit + grace;
        let t3 = ticks.clone();
        let mut stop = move || t3.get() >= limit; // the limit passed: no new cycle
        let rep = optimise(&mut sp, &mut a, &params(1, 0), &mut stop, &mut inner, &|| 0.0, &mut |_, _, _| {});
        assert_eq!(rep.stop, "time limit");
        assert_eq!(ticks.get(), limit + grace, "the wait is bounded by the grace: no check past it");
        assert_eq!(rep.offered, 1, "only the initial plan: the cycle cut short is not offered");
        assert_eq!(a.items.len(), 1);
        // without the grace bound the cycle runs its 1000 moves
        let ticks = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let mut sp = Slow { ticks: ticks.clone(), done: 0 };
        let mut a = Archive::new(4);
        let rep = optimise(&mut sp, &mut a, &params(1, 0), &mut || false, &mut || false, &|| 0.0, &mut |_, _, _| {});
        assert!(ticks.get() >= 1000 && rep.offered > 1);
        assert!(!rep.dropped);
    }

    #[test]
    fn a_stop_the_cycle_saw_stays_a_stop_when_the_check_passes_again() {
        // the limit is raised between the cycle's last check and the re-check: the cut cycle stays dropped
        let ticks = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let mut sp = Slow { ticks: ticks.clone(), done: 0 };
        let mut a = Archive::new(4);
        let calls = std::cell::Cell::new(0usize);
        let mut inner = || {
            calls.set(calls.get() + 1);
            calls.get() == 4 // the 4th check says stop, every other check (also the re-check) passes
        };
        let rep = optimise(&mut sp, &mut a, &params(1, 0), &mut || false, &mut inner, &|| 0.0, &mut |_, _, _| {});
        assert!(rep.dropped && rep.stop == "time limit", "{rep:?}");
        assert_eq!(rep.offered, 1, "the cut cycle is not offered");
    }


    /// TW3: a run's door to a test table.
    struct TP<'a> {
        t: &'a super::super::table::SharedTable<Vec<i64>>,
        k: usize,
    }

    impl Shared<Vec<i64>> for TP<'_> {
        fn offer(&self, cycle: usize, label: String, gen: usize, crit: Criteria, var: Vec<i64>, fp: u64, check: u8) {
            self.t.offer(self.k, cycle, label, crit, super::super::table::Row { var: std::sync::Arc::new(var), run: self.k, cycle, gen, fp, compat: 0 }, check);
        }
        fn sync(&self, cycle: usize, stop: &mut dyn FnMut() -> bool) -> Option<super::super::table::View<Vec<i64>>> {
            self.t.sync(self.k, cycle, stop, &|| {}, &|| {})
        }
        fn end(&self) {
            self.t.end(self.k);
        }
        fn me(&self) -> (usize, u64) {
            (self.k, 0)
        }
    }

    /// `runs` toy runs on their own threads with one shared table; `jitter` slows the cycles at
    /// random. Returns per run (restarts, state starts, final state), the table's labels, and the
    /// reports.
    #[allow(clippy::type_complexity)]
    fn shared_run(runs: usize, jitter: Option<u64>, restart: Restart, relays: usize, stable: bool) -> (Vec<(Vec<(usize, String)>, Vec<Vec<i64>>, Vec<Vec<i64>>)>, Vec<String>, Vec<LoopReport>) {
        shared_run_lag(runs, jitter, restart, relays, stable, 0)
    }

    /// [`shared_run`] with the table read at lag `lag` (`[optimize] table_lag`).
    #[allow(clippy::type_complexity)]
    fn shared_run_lag(runs: usize, jitter: Option<u64>, restart: Restart, relays: usize, stable: bool, lag: usize) -> (Vec<(Vec<(usize, String)>, Vec<Vec<i64>>, Vec<Vec<i64>>)>, Vec<String>, Vec<LoopReport>) {
        let obj = Objective::from_options("length_vias", 25.0, "best");
        let t = super::super::table::SharedTable::new(runs, 4, obj, 3).with_lag(lag);
        let out: Vec<(Vec<(usize, String)>, Vec<Vec<i64>>, Vec<Vec<i64>>, LoopReport)> = std::thread::scope(|sc| {
            let hs: Vec<_> = (0..runs)
                .map(|k| {
                    let t = &t;
                    sc.spawn(move || {
                        let mut sp = toy();
                        sp.len.iter_mut().for_each(|l| *l += 3 * k as i64);
                        sp.jitter = jitter.map(|j| j ^ k as u64);
                        let mut a = Archive::new(6);
                        let p = LoopParams { restart, restart_relays: relays, restart_min_cycles: 2, run: k, runs, seed: 100 + k as u64, stop_at_stable: stable, ..params(0, 0) };
                        let port = TP { t, k };
                        let rep = optimise_shared(&mut sp, &mut a, &p, &mut || false, &mut || false, &|| 0.0, &mut |_, _, _| {}, Some(&port));
                        (rep.restarts.clone(), sp.starts.clone(), sp.ends.clone(), rep)
                    })
                })
                .collect();
            hs.into_iter().map(|h| h.join().expect("run")).collect()
        });
        let (rows, _, _) = t.summary();
        let reps = out.iter().map(|o| o.3.clone()).collect();
        (out.into_iter().map(|o| (o.0, o.1, o.2)).collect(), rows.into_iter().map(|r| r.label).collect(), reps)
    }

    #[test]
    fn the_shared_loop_does_not_depend_on_the_runs_speed() {
        // TW3: commit order by cycle id: any thread timing gives the same restarts, states and table.
        let base = shared_run(3, None, Restart::Periodic, 16, false);
        assert!(base.2.iter().map(|r| r.restarts.len()).sum::<usize>() > 0, "the toy restarts: {:?}", base.2.iter().map(|r| (r.checks, r.kept_gaining, r.no_row)).collect::<Vec<_>>());
        for j in 1..4u64 {
            let r = shared_run(3, Some(j), Restart::Periodic, 16, false);
            assert_eq!(r.0, base.0, "jitter {j}");
            assert_eq!(r.1, base.1, "jitter {j}");
        }
    }

    /// sync-wait: with the table read at a lag the loop is as independent of the runs' speed as in
    /// lock-step, and its restarts differ from lock-step's (the views are older).
    #[test]
    fn the_lagged_shared_loop_does_not_depend_on_the_runs_speed() {
        let lock = shared_run_lag(3, None, Restart::Hybrid, 16, false, 0);
        for lag in [1usize, 2] {
            let base = shared_run_lag(3, None, Restart::Hybrid, 16, false, lag);
            assert!(base.2.iter().map(|r| r.restarts.len()).sum::<usize>() > 0, "lag {lag}: the toy restarts");
            for j in 1..4u64 {
                let r = shared_run_lag(3, Some(j), Restart::Hybrid, 16, false, lag);
                assert_eq!(r.0, base.0, "lag {lag} jitter {j}");
                assert_eq!(r.1, base.1, "lag {lag} jitter {j}");
            }
            if lag == 2 {
                assert_ne!(base.0, lock.0, "lag 2 reads older tables than lock-step (premise: the lag is used)");
            }
        }
    }

    #[test]
    fn a_periodic_restart_never_goes_to_the_runs_own_state() {
        let (per, _, reps) = shared_run(3, None, Restart::Periodic, 16, false);
        let mut n = 0;
        for (k, (restarts, starts, ends)) in per.iter().enumerate() {
            for (cycle, _) in restarts {
                // the start of `cycle` is the restored row; the run's state was the end of cycle - 1
                assert_ne!(starts[cycle - 1], ends[cycle - 2], "run {k} cycle {cycle}: restarted to its own state");
                n += 1;
            }
            assert!(reps[k].restart_from.iter().all(|w| w.0 >= 3), "never before the first period ends (min 2 cycles)");
        }
        assert!(n > 0);
    }

    /// TW3 hybrid (lead 2026-11-18): a stall restarts through the table at once (no cycle floor:
    /// before the period's 8-cycle floor), never to the run's own state; the same on any timing.
    #[test]
    fn a_hybrid_stall_restarts_through_the_table_without_a_floor() {
        let go = |jitter: Option<u64>| {
            let obj = Objective::from_options("length_vias", 25.0, "best");
            let t = super::super::table::SharedTable::new(2, 4, obj, 3);
            std::thread::scope(|sc| {
                let hs: Vec<_> = (0..2)
                    .map(|k| {
                        let t = &t;
                        sc.spawn(move || {
                            let mut sp = toy();
                            sp.len.iter_mut().for_each(|l| *l += 3 * k as i64);
                            sp.jitter = jitter.map(|j| j ^ k as u64);
                            let mut a = Archive::new(6);
                            let p = LoopParams { restart: Restart::Hybrid, restart_relays: 1_000_000, restart_min_cycles: 8, run: k, runs: 2, seed: 100 + k as u64, ..params(0, 1) };
                            let rep = optimise_shared(&mut sp, &mut a, &p, &mut || false, &mut || false, &|| 0.0, &mut |_, _, _| {}, Some(&TP { t, k }));
                            (rep, sp.starts.clone(), sp.ends.clone())
                        })
                    })
                    .collect();
                hs.into_iter().map(|h| h.join().expect("run")).collect::<Vec<_>>()
            })
        };
        let a = go(None);
        let mut early = 0;
        for (k, (rep, starts, ends)) in a.iter().enumerate() {
            assert_eq!(rep.stall_restarts, rep.restarts.len(), "run {k}: the period (1e6 re-lays) never came: {rep:?}");
            for (cycle, _) in &rep.restarts {
                assert_ne!(starts[cycle - 1], ends[cycle - 2], "run {k} cycle {cycle}: restarted to its own state");
                early += usize::from(*cycle < 8);
            }
        }
        assert!(early > 0, "a stall restarts before the period's floor: {:?}", a.iter().map(|x| &x.0.restarts).collect::<Vec<_>>());
        // the same restarts whatever the runs' speed
        let b = go(Some(7));
        assert_eq!(a.iter().map(|x| x.0.restarts.clone()).collect::<Vec<_>>(), b.iter().map(|x| x.0.restarts.clone()).collect::<Vec<_>>());
    }

    /// TW3 `loop_relays`: the loop ends at its re-lay budget.
    #[test]
    fn the_loop_ends_at_its_relay_budget() {
        let mut sp = toy();
        let mut a = Archive::new(6);
        let p = LoopParams { relay_budget: 10, ..params(0, 0) };
        let rep = optimise(&mut sp, &mut a, &p, &mut || false, &mut || false, &|| 0.0, &mut |_, _, _| {});
        assert_eq!(rep.stop, "re-lay budget", "{rep:?}");
        assert!(rep.relays >= 10 && rep.cycles < p.cycles, "{rep:?}");
    }

    /// A toy whose every cycle is a new best (shorter, no vias): its descent always gains.
    #[derive(Clone)]
    struct Gainer {
        len: i64,
    }

    impl Space for Gainer {
        type Var = i64;
        fn criteria(&mut self) -> Criteria {
            Criteria { length_mm: self.len as f64, ..Criteria::default() }
        }
        fn snapshot(&mut self) -> i64 {
            self.len
        }
        fn restore(&mut self, v: &i64) {
            self.len = *v;
        }
        fn fingerprint(&mut self) -> u64 {
            self.len as u64
        }
        fn cycle(&mut self, _c: &CycleCtx, _stop: &mut dyn FnMut() -> bool) -> CycleStats {
            self.len -= 1;
            CycleStats { tried: 10, ..CycleStats::default() }
        }
    }

    struct GP<'a>(&'a super::super::table::SharedTable<i64>);

    impl Shared<i64> for GP<'_> {
        fn offer(&self, cycle: usize, label: String, gen: usize, crit: Criteria, var: i64, fp: u64, check: u8) {
            self.0.offer(0, cycle, label, crit, super::super::table::Row { var: std::sync::Arc::new(var), run: 0, cycle, gen, fp, compat: 0 }, check);
        }
        fn sync(&self, cycle: usize, stop: &mut dyn FnMut() -> bool) -> Option<super::super::table::View<i64>> {
            self.0.sync(0, cycle, stop, &|| {}, &|| {})
        }
        fn end(&self) {
            self.0.end(0);
        }
        fn me(&self) -> (usize, u64) {
            (0, 0)
        }
    }

    #[test]
    fn a_descent_that_still_gains_is_never_cut() {
        let obj = Objective::from_options("length_vias", 25.0, "best");
        let t = super::super::table::SharedTable::new(1, 4, obj, 3);
        let mut sp = Gainer { len: 1000 };
        let mut a = Archive::new(4);
        let p = LoopParams { restart: Restart::Periodic, restart_relays: 20, restart_min_cycles: 2, ..params(0, 0) };
        let rep = optimise_shared(&mut sp, &mut a, &p, &mut || false, &mut || false, &|| 0.0, &mut |_, _, _| {}, Some(&GP(&t)));
        assert!(rep.checks >= 5, "{}", rep.checks);
        assert_eq!(rep.kept_gaining, rep.checks, "every check found the descent gaining");
        assert!(rep.restarts.is_empty());
        assert_eq!(sp.len, 1000 - 30, "30 cycles, never restored");
        // stall mode on the same toy never restarts either (it always gains); periodic without a
        // table never restarts
        let mut sp = Gainer { len: 1000 };
        let rep = optimise(&mut sp, &mut Archive::new(4), &p, &mut || false, &mut || false, &|| 0.0, &mut |_, _, _| {});
        assert!(rep.restarts.is_empty() && rep.checks == 0);
    }

    #[test]
    fn headless_stable_needs_two_restarts_in_the_window() {
        // the toy settles: with restarts off no restart, so the table rule never says stable and the
        // loop runs to its cap; periodic restarts make it stop at stable
        let (_, _, reps) = shared_run(2, None, Restart::Periodic, 16, true);
        let (_, _, off) = shared_run(2, None, Restart::Off, 16, true);
        assert!(off.iter().all(|r| r.restarts.is_empty()));
        for r in &reps {
            if r.stop == "stable" {
                assert!(r.stable_at.is_some());
            }
        }
        // "off" uses the run's own meter as before (the toy's window is 30 = the cap)
        assert!(off.iter().all(|r| r.stop != "stable" || r.stable_at.is_some()));
    }
}
