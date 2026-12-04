//! The progress snapshot of a run ([`Progress`], [`ScoreRow`]) and the last-preview sketches
//! ([`Sketch`], [`Sketches`]). Moved out of `control.rs` unchanged (code-health CH-14).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// error-kinds (user 2026-11-29: "if there are hidden variables they need to be included in the UI
/// table"): one row of the progress dialog's score table: every key the pick compares
/// ([`crate::topo::archive::Objective::decider`]) and the parts of the combined value, plus the
/// errors per kind. Filled by [`crate::topo::archive::Criteria::score_row`].
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ScoreRow {
    /// The ranked error count ([`crate::topo::archive::Criteria::ranked`], weighted by kind).
    pub errors: f64,
    /// Of the errors: connections (drawn) or predicted places (plan) per kind, worst first
    /// ([`crate::topo::archive::KINDS`]: short, hole, clearance, edge, width); a plan cannot
    /// predict hole, edge and width (0 there; the dialog shows "–").
    pub kinds: [usize; 5],
    pub shorts: usize,
    pub open: usize,
    pub vias: usize,
    pub length_mm: f64,
    /// The necking term (mm equivalent; 0 for a plan).
    pub necking: f64,
    pub area_mm2: f64,
    /// The value the pick compares within one ranked error count
    /// ([`crate::topo::archive::Objective::ranked_value`]: `best` = length + mm_per_via x vias +
    /// necking; mm, or mm² for `area`).
    pub score: f64,
    pub shrinkages: usize,
    pub violations: usize,
    /// The graded violation price (mm; read by `errors_weighted` and `best_penalty`).
    pub penalty: f64,
}

/// Progress snapshot of a run. Monotone over a run: `iteration` is cumulative over the
/// pour-completion passes, `routed` / `total` / `elapsed_s` never decrease (high-water marks).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Progress {
    /// `""` before the run starts, then `setup`, `route`, `pour completion`, `done`.
    pub phase: String,
    pub iteration: u32,
    pub routed: usize,
    pub total: usize,
    pub vias: usize,
    pub elapsed_s: f64,
    /// What the run does now, in words for the progress dialog (topological core: "topological search",
    /// "layer assignment", "drawing", ...); "" when the core does not say. Not a high-water mark.
    #[serde(default)]
    pub stage: String,
    /// Whole-route round now running (1-based) and the most rounds ([optimize] rounds); 0 = unknown.
    #[serde(default)]
    pub round: u32,
    #[serde(default)]
    pub rounds: u32,
    /// M-B0: the best result has gained less than `[optimize] stable_gain_pct` over the last
    /// `stable_window` cycles in every run ("Routes stable"; the plugin keeps running until Accept or Cancel),
    /// and there is a pick to keep (user 2026-11-17: *Best so far* is not empty; with the TopoR
    /// loop the loops' predicted pick). Never goes back within a run.
    #[serde(default)]
    pub stable: bool,
    /// Seconds spent on measurements outside the time limit so far ([`RunControl::measured`]).
    #[serde(default)]
    pub measure_s: f64,
    /// time-limit-fix r2: seconds on the limit's clock, optimizing time ([`TimeLimit::elapsed_s`]):
    /// stands still once the final drawing began off the clock.
    #[serde(default)]
    pub optimize_s: f64,
    /// time-limit-fix r2: seconds of the final drawing so far (0 before it; not counted by the limit).
    #[serde(default)]
    pub draw_s: f64,
    /// time-limit-fix r2: the final drawing runs off the clock (`[run] timeout_scope = "optimizing"`).
    #[serde(default)]
    pub drawing: bool,
    /// M-B0: gain (%) of the best result over the last `stable_window` cycles (the largest over
    /// the runs still going); `None` before a full window.
    #[serde(default)]
    pub gain_pct: Option<f64>,
    /// M-B0: fluctuation width of the cycle that started last.
    #[serde(default)]
    pub width: f64,
    /// M-B0 best of N: runs in all (`[optimize] runs`), how many are stable, how many ended.
    #[serde(default)]
    pub runs: u32,
    #[serde(default)]
    pub runs_stable: u32,
    #[serde(default)]
    pub runs_done: u32,
    /// M-B0: the best result so far over all runs (what Accept returns): routed of total,
    /// length (mm), vias and its run (1-based; 0 = none yet).
    #[serde(default)]
    pub best_routed: usize,
    #[serde(default)]
    pub best_total: usize,
    #[serde(default)]
    pub best_length_mm: f64,
    #[serde(default)]
    pub best_vias: usize,
    #[serde(default)]
    pub best_run: u32,
    /// M-B1 never drop: rule violations of the best result's written copper.
    #[serde(default)]
    pub best_violations: usize,
    /// Score of the best result in the pick order (`[optimize] pick`, `Objective::better`): errors
    /// (open connections plus connections with violations), open connections, shrinkages, and the
    /// round (cycle, 1-based) of its run it came from. The best is exactly what the final pick
    /// takes now: the best over the runs' picks, ties to the lower run.
    #[serde(default)]
    pub best_errors: usize,
    #[serde(default)]
    pub best_open: usize,
    #[serde(default)]
    pub best_shrinkages: usize,
    #[serde(default)]
    pub best_round: u32,
    /// The round judged last (any run): run and round (1-based; 0 = none yet) and the criteria the
    /// variant table judges it by (the better of its variants, as drawn, with the pour
    /// stitching counted).
    #[serde(default)]
    pub last_run: u32,
    #[serde(default)]
    pub last_round: u32,
    #[serde(default)]
    pub last_errors: usize,
    #[serde(default)]
    pub last_open: usize,
    #[serde(default)]
    pub last_violations: usize,
    #[serde(default)]
    pub last_vias: usize,
    #[serde(default)]
    pub last_length_mm: f64,
    #[serde(default)]
    pub last_shrinkages: usize,
    #[serde(default)]
    pub last_routed: usize,
    /// The last round against the best: `"new best"` (it is the best now; `last_decider` /
    /// `last_delta` against the best before it, none for the first), `"tie"` (the same score as the
    /// best before it, and the best now: ties go to the lower run, as in the final pick), `"worse"`,
    /// `"same"` (the same score: the earlier result stays) or `"better"` (better, but the variant
    /// table did not keep it); `""` before the first round.
    #[serde(default)]
    pub last_vs_best: String,
    /// The criterion that decides (`Objective::decider`: `"errors"`, `"open"`, `"vias"`,
    /// `"length"`, `"shrinkages"`, `"score"`, `"area"`; `""` = none) and last minus best on it
    /// (count, mm or mm²).
    #[serde(default)]
    pub last_decider: String,
    /// error-kinds: with `last_decider` = `"errors"`, the worst kind whose count differs
    /// ([`crate::topo::archive::decider_kind`]: a kind name or `"open"`); `""` otherwise.
    #[serde(default)]
    pub last_decider_kind: String,
    /// error-kinds: the score rows of the best, the last judged round, the last loop cycle and
    /// the last run's pick (the `best_*`, `last_*`, `loop_*`, `runbest_*` numbers with every pick
    /// key; the older fields stay for the harness).
    #[serde(default)]
    pub best_score: ScoreRow,
    #[serde(default)]
    pub last_score: ScoreRow,
    #[serde(default)]
    pub loop_score: ScoreRow,
    #[serde(default)]
    pub runbest_score: ScoreRow,
    /// error-kinds: the kind weights in force ([`crate::topo::archive::KINDS`] order; the
    /// short's 1 with `pick_shorts` off), for the table's header hints.
    #[serde(default)]
    pub error_weights: [f64; 5],
    #[serde(default)]
    pub last_delta: f64,
    /// Rounds that ended so far over all runs (judged or not), and the log lines of the last
    /// [`ROUND_LINES`] of them (line `i` is round number `rounds_ended - len + i + 1`): the run
    /// flow writes each one once to log.txt.
    #[serde(default)]
    pub rounds_ended: u32,
    #[serde(default)]
    pub round_lines: Vec<String>,
    /// sync-wait: TopoR loop cycles logged so far over all runs, and the last [`CYCLE_LINES`]
    /// lines (line `i` is number `cycles_logged - len + i + 1`): one per loop cycle (run, cycle,
    /// wall, cycle time, table wait, slot wait, errors) and one per loop end (the slots' idle
    /// share); the run flow writes each one once to log.txt.
    #[serde(default)]
    pub cycles_logged: u64,
    #[serde(default)]
    pub cycle_lines: Vec<String>,
    /// M2.TL soft time limit: the limit has passed while the run goes on (the step that runs
    /// finishes, then the best kept variant is drawn; Cancel stops now). Live in
    /// [`RunControl::snapshot`]; false after Cancel and once the run is done.
    #[serde(default)]
    pub limit_reached: bool,
    /// The step that ran when the limit passed (its stage text; "" before the limit).
    #[serde(default)]
    pub limit_step: String,
    /// The progress dialog's line for the soft limit ("time limit reached, waiting for the
    /// current step to finish (<step>); press Accept to stop now and keep the best"), "" when it does not apply.
    #[serde(default)]
    pub notice: String,
    /// The step each run of a best-of-N call computes now (index = run - 1; "" = the run computes
    /// nothing: between its cycles, waiting at the M2 draw gate, or done). The soft limit names
    /// these steps, not only the stage text the last run set (verify-m2 F6).
    #[serde(default)]
    pub run_steps: Vec<String>,
    /// last-preview (user 2026-11-19, "I would like the last round result to be displayed"): the
    /// TopoR loop cycle that finished last (any run): run (1-based; 0 = none yet), cycle (0 = the
    /// initial plan), when it finished (seconds since the job started) and its own state's
    /// *predicted* criteria (the plan's measure, nothing drawn; not the archive's pick).
    /// TopoR loop cycles finished so far over all runs (never goes back: the dialog's count).
    #[serde(default)]
    pub cycles_total: u64,
    /// Restarts of `loop_run`'s loop so far (TW3 table / stall restarts) at its last cycle.
    #[serde(default)]
    pub loop_restarts: u32,
    #[serde(default)]
    pub loop_run: u32,
    #[serde(default)]
    pub loop_cycle: u32,
    #[serde(default)]
    pub loop_at_s: f64,
    #[serde(default)]
    pub loop_errors: usize,
    #[serde(default)]
    pub loop_open: usize,
    #[serde(default)]
    pub loop_violations: usize,
    #[serde(default)]
    pub loop_vias: usize,
    #[serde(default)]
    pub loop_length_mm: f64,
    #[serde(default)]
    pub loop_shrinkages: usize,
    /// last-preview (user 2026-11-19, the "Last run" row): the run whose own pick changed last
    /// (of the N seeded runs; a run's pick = the best of its own variants, predicted in the TopoR
    /// loop, as judged once drawn): run (1-based; 0 = none yet), the cycle its pick came from, when
    /// it changed (seconds since the job started), `"plan"` (predicted) or `"copper"` (drawn) and
    /// the pick's criteria.
    /// Per run (index = run - 1) the loop cycle (TopoR loop) or round (drawn) its pick came from.
    #[serde(default)]
    pub pick_cycles: Vec<u32>,
    /// `best_*` is `"plan"` (a TopoR loop's predicted pick: no run has drawn yet) or `"copper"`
    /// (a drawn pick); `""` before the first.
    #[serde(default)]
    pub best_kind: String,
    #[serde(default)]
    pub runbest_run: u32,
    #[serde(default)]
    pub runbest_cycle: u32,
    #[serde(default)]
    pub runbest_at_s: f64,
    #[serde(default)]
    pub runbest_kind: String,
    #[serde(default)]
    pub runbest_errors: usize,
    #[serde(default)]
    pub runbest_open: usize,
    #[serde(default)]
    pub runbest_violations: usize,
    #[serde(default)]
    pub runbest_vias: usize,
    #[serde(default)]
    pub runbest_length_mm: f64,
    #[serde(default)]
    pub runbest_shrinkages: usize,
    /// When the round judged last (`last_*`) ended, seconds since the job started (0 = none yet).
    #[serde(default)]
    pub last_at_s: f64,
    /// last-preview: how many sketches ([`Sketch`]) were published so far (0 = none; it grows by one
    /// per publish, so a change says the caller may fetch a new one).
    #[serde(default)]
    pub sketch_seq: u64,
    /// last-preview meter: seconds the router spent building sketches (plan items, clones) so far,
    /// summed over the threads that built one (0 while sketches are off).
    #[serde(default)]
    pub sketch_build_s: f64,
    /// pause-button: the run is paused (the progress dialog's Pause), and the seconds it was paused
    /// so far (left out of every time the limit counts; the plugin leaves them out of its router
    /// time). Read live by [`RunControl::snapshot`].
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub paused_s: f64,
}

/// last-preview: a picture of one result for the progress dialog's board image (user 2026-11-19):
/// `kind = "plan"`: the state of a TopoR loop cycle (per wire its layer stretches and planned vias,
/// [`crate::topo::pourplan::plan_items`]: the plan, not drawn copper); `kind = "copper"`: the items
/// of a drawn round. Items in the KiCad frame, as the result's `items`. Built only when the caller
/// enabled sketches ([`Sketches::enable`]); it never feeds back into the run.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Sketch {
    /// Run (1-based) and round / loop cycle (0 = the initial plan) it shows.
    pub run: u32,
    pub cycle: u32,
    /// `"plan"` or `"copper"`.
    pub kind: String,
    /// Its publish number ([`Progress::sketch_seq`] at the publish) and when (seconds since the job
    /// started).
    pub seq: u64,
    pub at_s: f64,
    /// Its criteria (predicted for a plan, as judged for copper).
    pub errors: usize,
    pub open: usize,
    pub violations: usize,
    pub vias: usize,
    pub length_mm: f64,
    pub items: Vec<crate::model::Item>,
    /// Where the errors are (KiCad frame, nm), for the dialog's yellow dots: for copper the `at`
    /// of each rule violation of the drawn round ([`crate::route::ViolationReport::at`]); for a
    /// plan (plan-dots) one place per predicted violation its plan counts
    /// ([`crate::topo::compass::plan_places`]: over-full edges / cuts, vias without a site,
    /// over-full via cuts, crossings no layer separates, traversals through foreign copper, cut-off
    /// pour pieces), so `errors_at.len() == violations` but for the connections placed without a
    /// legal path (counted, no place). Empty for legal copper and an error-free plan.
    #[serde(default)]
    pub errors_at: Vec<[i64; 2]>,
}

/// last-preview: the sketches a run publishes for the caller ([`RunControl::sketches`]): `enabled`
/// (set once by the caller, the plugin's progress dialog; off = nothing is ever built: headless,
/// harness, MCP), `want` (the caller asks for the next last-round sketch; cleared when one is
/// published, so at most one is built per request), the last one and the best one per run. One
/// mutex for both slots: a reader gets a whole sketch (an `Arc`), never a torn one. O(1) per call.
#[derive(Debug, Default)]
pub struct Sketches {
    enabled: AtomicBool,
    pub(super) want: AtomicBool,
    pub(super) slot: Mutex<SketchSlot>,
}

#[derive(Debug, Default)]
pub(super) struct SketchSlot {
    pub(super) seq: u64,
    pub(super) last: Option<Arc<Sketch>>,
    pub(super) best: Vec<Option<Arc<Sketch>>>,
}

impl Sketches {
    /// Build sketches from now on (the caller shows them). O(1).
    pub fn enable(&self) {
        self.enabled.store(true, Ordering::Relaxed);
    }
    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }
    /// Ask for a last-round sketch at the next cycle's end (only while enabled). O(1).
    pub fn request(&self) {
        if self.enabled() {
            self.want.store(true, Ordering::Relaxed);
        }
    }
    /// A last-round sketch is asked for (enabled and requested). One relaxed load when off. O(1).
    pub fn wanted(&self) -> bool {
        self.enabled() && self.want.load(Ordering::Relaxed)
    }
    /// The last sketch (`best = false`) or the best one of run `best_run` (1-based). O(1).
    pub fn get(&self, best: bool, best_run: u32) -> Option<Arc<Sketch>> {
        let s = self.slot.lock().ok()?;
        if best {
            s.best.get((best_run as usize).checked_sub(1)?).cloned().flatten()
        } else {
            s.last.clone()
        }
    }
}

/// Which slot a published sketch goes to ([`RunControl::publish_sketch`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SketchTo {
    pub last: bool,
    pub best: bool,
}

/// The soft time limit's line for the progress dialog and the run log ([`Progress::notice`]). O(len).
/// `hard` (`[run] timeout_mode = "hard"`): the limit stops the step that runs, so the line says
/// that instead of waiting (verify-m2 F7a).
/// `capped`: the overrun cap (`[run] timeout_overrun_s`) has fired: the soft limit acts as the
/// hard one from then on (F3, user 2026-11-13).
pub fn limit_notice(step: &str, hard: bool, capped: bool) -> String {
    let at = if step.is_empty() { String::new() } else { format!(" ({step})") };
    match (capped, hard) {
        (true, _) => format!("time limit overrun cap reached ([run] timeout_overrun_s): the current step stops now{at}"),
        (false, false) => format!("time limit reached, waiting for the current step to finish{at}; press Accept to stop now and keep the best"),
        (false, true) => format!("time limit reached (hard): the current step stops now{at}"),
    }
}

/// Round lines [`Progress`] keeps (the run flow polls every 0.25 s; a round takes longer).
pub const ROUND_LINES: usize = 32;

/// Cycle lines [`Progress`] keeps (the run flow polls every 0.25 s; the shortest loop cycles take
/// about 20 ms, so 5 runs give about 60 lines per poll).
pub const CYCLE_LINES: usize = 256;

impl Progress {
    /// The steps that compute now: of a best-of-N call each run's that computes ("run k: step",
    /// joined by "; "), else the stage text. O(runs).
    pub fn open_steps(&self) -> String {
        let open: Vec<String> = self.run_steps.iter().enumerate().filter(|(_, s)| !s.is_empty()).map(|(i, s)| format!("run {}: {s}", i + 1)).collect();
        if open.is_empty() { self.stage.clone() } else { open.join("; ") }
    }

    /// Note an ended round's log line (the last [`ROUND_LINES`] stay). O(ROUND_LINES).
    pub(crate) fn push_round_line(&mut self, line: String) {
        self.rounds_ended += 1;
        if self.round_lines.len() >= ROUND_LINES {
            self.round_lines.remove(0);
        }
        self.round_lines.push(line);
    }

    /// Note a loop cycle's log line (the last [`CYCLE_LINES`] stay). O(CYCLE_LINES).
    pub(crate) fn push_cycle_line(&mut self, line: String) {
        self.cycles_logged += 1;
        if self.cycle_lines.len() >= CYCLE_LINES {
            self.cycle_lines.remove(0);
        }
        self.cycle_lines.push(line);
    }
}
