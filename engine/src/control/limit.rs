//! The time limit of a run ([`TimeLimit`] = [`Clock`] + the settings + [`LimitLog`]) with its soft
//! steps ([`SoftStep`]) and cut steps ([`CutStep`]). Moved out of `control.rs` (code-health CH-14).

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// The wall-clock time limit of a run, changeable while it runs: nanoseconds since `start` in one
/// atomic, so a check costs one clock read and one relaxed load, without a lock. `start` is when the
/// control was made (the job's start for `route_async`); the limit is seconds since then.
///
/// States: unset (the run sets it from `Options::wall_clock_s` at its start, [`TimeLimit::init`]),
/// none (no limit: `0` or a negative / non-finite value), or a limit. A limit below the time
/// already spent stops the run at its next check, like the limit firing.
///
/// code-health CH-14: three parts. [`Clock`] = the run's clock and its pause gate; `Limit` = the
/// settings (the limit, its mode, cap, graces, the drawing's start: what the reads compute from);
/// [`LimitLog`] = what the stop tests noted (cuts, graces hit, the wait, the latched cap) for the
/// report. The reads ([`TimeLimit::passed`], [`TimeLimit::grace_over`], [`TimeLimit::cap_hit`], ...)
/// write nothing; a stop test that acts on one notes it with the `note_*` call next to it.
#[derive(Debug, Default)]
pub struct TimeLimit {
    clock: Clock,
    lim: Limit,
    log: LimitLog,
}

/// pause-button (user 2026-11-26): the run's clock and its pause gate ([`Clock::pause`]).
#[derive(Debug)]
pub struct Clock {
    start: Instant,
    /// One atomic, so a reader never sees a torn pair: with [`CLOCK_FROZEN`] set, the clock value
    /// (ns since `start`) it stands still at; else the paused nanoseconds so far (the clock =
    /// wall ns since `start` minus them).
    state: AtomicU64,
    /// The pause gate's lock and wake-up: [`Clock::hold`] waits on it while paused.
    pause_m: Mutex<()>,
    pause_cv: Condvar,
    /// Times a work thread waited at the gate ([`Clock::hold`]; tests and the log).
    holds: AtomicU64,
}

impl Default for Clock {
    fn default() -> Clock {
        Clock { start: Instant::now(), state: AtomicU64::new(0), pause_m: Mutex::new(()), pause_cv: Condvar::new(), holds: AtomicU64::new(0) }
    }
}

/// The limit's settings (ns since the clock's `start` or seconds as ns; `LIMIT_NONE` = none).
#[derive(Debug)]
struct Limit {
    ns: AtomicU64,
    /// Set by [`TimeLimit::set`] (the caller changed the limit during the run): the report says so.
    changed: AtomicBool,
    /// `[run] timeout_mode = "hard"` (the limit stops the step that runs; [`limit_notice`]).
    hard: AtomicBool,
    /// F3 `[run] timeout_overrun_s`: nanoseconds past the limit after which the soft limit acts as
    /// the hard one (`LIMIT_NONE` = no cap; whether it did: [`LimitLog`]'s `capped`).
    cap_ns: AtomicU64,
    /// `[run] limit_grace_s`: nanoseconds past the limit that the TopoR loop step may still run
    /// (`LIMIT_NONE` = no grace bound here; `0` is a real value: stop at the next check).
    grace_ns: AtomicU64,
    /// `[run] drawing_grace_s` (ns; `LIMIT_NONE` = no bound): how long the drawing may run past the
    /// later of the limit and its own start before its optional passes stop.
    draw_grace_ns: AtomicU64,
    /// Nanoseconds since `start` at which [`TimeLimit::harden`] was first called (the plugin's CPU-clock
    /// cap); `LIMIT_NONE` = never. The instant the wall-clock cap rules use (with the round's 1 s floor).
    harden_ns: AtomicU64,
    /// time-limit-fix r2 (user 2026-11-22: "3600 s = 3600 s optimizing, the drawing afterwards is
    /// constant for a board so doesn't count"): nanoseconds since `start` at which the final
    /// drawing began ([`TimeLimit::enter_drawing`], `[run] timeout_scope = "optimizing"`);
    /// `LIMIT_NONE` = not (yet). From then on the limit's clock stands still and the limit no
    /// longer applies: no deadline, never passed, nothing cut.
    draw_ns: AtomicU64,
}

impl Default for Limit {
    fn default() -> Limit {
        let none = || AtomicU64::new(LIMIT_NONE);
        Limit { ns: AtomicU64::new(LIMIT_UNSET), changed: AtomicBool::new(false), hard: AtomicBool::new(false), cap_ns: none(), grace_ns: none(), draw_grace_ns: none(), harden_ns: none(), draw_ns: none() }
    }
}

/// What the stop tests of a run noted for the report ([`crate::topo::core`]'s limit report).
#[derive(Debug, Default)]
pub struct LimitLog {
    /// The overrun cap fired, or the caller said so ([`TimeLimit::harden`]: the plugin's CPU clock).
    capped: AtomicBool,
    /// The steps a stop test saw the limit cut, acting as hard after it passed ([`TimeLimit::cuts`],
    /// [`LimitLog::note_cut_in`]): one bit per [`CutStep`] (the report then names what was cut,
    /// not only that the limit acted as hard).
    cut: AtomicU8,
    /// A stop test of the TopoR loop saw the grace over ([`TimeLimit::grace_over`]).
    grace_hit: AtomicBool,
    /// The longest time (ns) the step that ran when the limit passed went on past it
    /// ([`TimeLimit::note_step_end`], at the first soft-step change after the limit).
    wait_ns: AtomicU64,
    /// One bit per run (run 0 and runs >= 63 share bit 63): its step that ran at the limit has ended.
    wait_runs: AtomicU64,
    /// A TopoR loop cycle was dropped (cut by the grace or the cap, not offered).
    cycle_dropped: AtomicBool,
    /// The soft step each run is in ([`SoftSlot`], index = run, 0 = the only run or the call's
    /// shared plane stubs / projection): its first change after the limit ends the wait.
    soft: Mutex<Vec<SoftSlot>>,
    /// A stop test saw the limit, acting as hard, cut a step before the first run's soft step at
    /// the limit ended ([`LimitLog::note_cut_in`]): that step was cut, it did not run to its end.
    cut_in_wait: AtomicBool,
    /// An optional pass of the drawing stopped because `drawing_grace_s` ran out.
    draw_grace_hit: AtomicBool,
    /// Wires whose ERBS the drawing bound cut (drawn the sequential way instead).
    draw_grace_erbs: AtomicU64,
}

/// [`TimeLimit`]'s `clock`: the clock is frozen (paused); the other bits hold its value.
const CLOCK_FROZEN: u64 = 1 << 63;

/// What the soft time limit lets finish (operate.md, `timeout_mode`): with `[optimize] loop =
/// "topor"` the initial routing (plane stubs, projection, topological search, layer assignment and
/// rip-up), the TopoR loop and the drawing (traces, fuse, pour stitching); with
/// `loop = "cycles"` the whole-route cycle. The wait TIME_LIMIT_WAIT reports is that of the soft
/// step the limit fell in (lead 2026-11-17), not of one progress stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoftStep {
    Initial,
    Loop,
    Drawing,
}

impl SoftStep {
    /// Its words in the report line.
    pub fn words(self) -> &'static str {
        match self {
            SoftStep::Initial => "the initial routing",
            SoftStep::Loop => "the TopoR loop",
            SoftStep::Drawing => "the drawing",
        }
    }
}

/// The progress stages of the topological core and the soft step each belongs to (prefixes of
/// the stage texts; a test checks every `ctl.stage` literal of core.rs is here).
pub const SOFT_STAGES: [(&str, SoftStep); 10] = [
    ("plane stubs", SoftStep::Initial),
    ("projection", SoftStep::Initial),
    ("topological search", SoftStep::Initial),
    ("layer assignment", SoftStep::Initial),
    // limit-p3p4: the layer assignment once the first plan exists (`topo::core::PLAN_READY_STAGE`)
    ("first plan ready", SoftStep::Initial),
    ("TopoR loop", SoftStep::Loop),
    ("picking the variant to draw", SoftStep::Drawing),
    ("drawing the traces", SoftStep::Drawing),
    ("fuse and polish", SoftStep::Drawing),
    ("pour stitching", SoftStep::Drawing),
];

/// The soft step of a stage text (`None`: not a stage of the topological core). O(1).
pub fn soft_step_of(stage: &str) -> Option<SoftStep> {
    SOFT_STAGES.iter().find(|(p, _)| stage.starts_with(p)).map(|&(_, s)| s)
}

/// A run's soft step: none yet, open (round, key, when it began: ns since the limit's start), or
/// ended (idle, between steps).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SoftSlot {
    #[default]
    Never,
    Open(u32, u64, u64),
    Closed,
}

/// The key of a stage's soft step within its round: the class; a stage outside [`SOFT_STAGES`] is
/// a step of its own (its text). O(len).
fn soft_key(stage: &str) -> u64 {
    match soft_step_of(stage) {
        Some(s) => 2 + s as u64,
        None => {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            stage.hash(&mut h);
            h.finish() | (1 << 63)
        }
    }
}

/// M2 fix 3 (verify-m2c 4): a step the time limit, acting as hard (`[run] timeout_mode = "hard"`,
/// or the soft limit past its overrun cap), can cut, as the report names it. The planning steps
/// (initial routing, its rip-up rounds, the TopoR loop cycle, P3/P4 moves) are [`CutStep::Plan`];
/// the drawing's own steps each have theirs. The octilinear polish and the fuse have no stop
/// test: the limit never cuts them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CutStep {
    /// A planning step: the kept plan is drawn in full after it.
    Plan,
    /// The plane stubs, placed before the topology (a planning step: the plan needs them).
    PlaneStubs,
    /// The drawing of the traces (vias, wires, the feedback redraw, never-drop).
    Drawing,
    /// The pour stitching (D4) of a drawn variant.
    Stitching,
}

impl CutStep {
    pub const ALL: [CutStep; 4] = [CutStep::Plan, CutStep::PlaneStubs, CutStep::Drawing, CutStep::Stitching];

    fn bit(self) -> u8 {
        1 << (self as u8)
    }

    /// Its name in `LimitReport::cut_steps` / `result.json` `time_limit.cut_steps`.
    pub fn name(self) -> &'static str {
        match self {
            CutStep::Plan => "plan",
            CutStep::PlaneStubs => "plane_stubs",
            CutStep::Drawing => "drawing",
            CutStep::Stitching => "stitching",
        }
    }

    /// Its words in the report lines.
    pub fn words(self) -> &'static str {
        match self {
            CutStep::Plan => "a planning step",
            CutStep::PlaneStubs => "the plane stubs",
            CutStep::Drawing => "the drawing of the traces",
            CutStep::Stitching => "the pour stitching",
        }
    }

    /// A step of the drawing (cut: the board is drawn only in part, or not finished).
    pub fn in_drawing(self) -> bool {
        matches!(self, CutStep::Drawing | CutStep::Stitching)
    }
}

const LIMIT_UNSET: u64 = u64::MAX;
const LIMIT_NONE: u64 = u64::MAX - 1;

impl Clock {
    /// Wall nanoseconds since `start`. O(1).
    pub(super) fn wall_ns(&self) -> u64 {
        self.start.elapsed().as_nanos().min(u128::from(CLOCK_FROZEN - 1)) as u64
    }

    /// pause-button: nanoseconds on the run's clock since `start`: wall time less the paused time;
    /// it stands still while the run is paused ([`Clock::pause`]). Every time the limit
    /// counts (the limit, its grace, the drawing bound, the overrun cap, the optimizing and
    /// drawing seconds) is on this clock. O(1), lock-free.
    pub fn clock_ns(&self) -> u64 {
        let s = self.state.load(Ordering::Acquire);
        if s & CLOCK_FROZEN != 0 { s & !CLOCK_FROZEN } else { self.wall_ns().saturating_sub(s) }
    }

    /// The run's clock as an instant (`start` + [`Clock::clock_ns`]): what every limit instant
    /// ([`TimeLimit::deadline`], [`TimeLimit::draw_bound`], [`TimeLimit::cap_instant`]) and the
    /// core's own instants compared with them (the round's 1 s floor, the loop's share, the drawing's
    /// start) are measured against, never `Instant::now()`. Stands still while paused. O(1).
    pub fn now(&self) -> Instant {
        self.start + Duration::from_nanos(self.clock_ns())
    }

    /// pause-button: pause the run. The clock stands still from now on and every work thread waits
    /// at its next stop test ([`Clock::hold`]) until [`Clock::resume`]. `false` when it was
    /// paused already. O(1), any thread.
    pub fn pause(&self) -> bool {
        let _g = self.pause_m.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let s = self.state.load(Ordering::Acquire);
        if s & CLOCK_FROZEN != 0 {
            return false;
        }
        let v = self.wall_ns().saturating_sub(s);
        self.state.store(v | CLOCK_FROZEN, Ordering::Release);
        true
    }

    /// pause-button: go on after [`Clock::pause`]: the clock runs again from where it stood
    /// and the waiting threads wake. `false` when it was not paused. A stop request (Accept,
    /// Cancel) and the job's end resume by themselves ([`RunControl::request_stop`]). O(1).
    pub fn resume(&self) -> bool {
        let _g = self.pause_m.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let s = self.state.load(Ordering::Acquire);
        if s & CLOCK_FROZEN == 0 {
            return false;
        }
        let paused = self.wall_ns().saturating_sub(s & !CLOCK_FROZEN);
        self.state.store(paused, Ordering::Release);
        self.pause_cv.notify_all();
        true
    }

    /// The run is paused. O(1).
    pub fn is_paused(&self) -> bool {
        self.state.load(Ordering::Relaxed) & CLOCK_FROZEN != 0
    }

    /// Seconds the run was paused so far (wall less the run's clock). O(1).
    pub fn paused_s(&self) -> f64 {
        self.wall_ns().saturating_sub(self.clock_ns()) as f64 * 1e-9
    }

    /// Times a work thread waited at the pause gate. O(1).
    pub fn holds(&self) -> u64 {
        self.holds.load(Ordering::Relaxed)
    }

    /// pause-button: the pause gate of the work threads' stop tests ([`RunControl::is_cancelled`],
    /// [`stop_requested`], [`cancelled`], the drawing's ERBS test, ...): while the run is paused,
    /// wait here (no CPU) until it resumes. Not paused: one relaxed load. Never called under a
    /// lock that the resume (`pause_m` only) or the dialog's poll (the progress lock, the sketch
    /// slots) takes. A work lock held here (a run's slot in the TopoR loop, core.rs `runs[k]`) is
    /// fine: a thread that waits on it idles too, and no release path (Resume, Accept, Cancel,
    /// the job's end) takes it. O(1) when not paused.
    pub fn hold(&self) {
        if !self.is_paused() {
            return;
        }
        self.holds.fetch_add(1, Ordering::Relaxed);
        let mut g = self.pause_m.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        while self.is_paused() {
            // a bounded wait: a resume between the test and the wait is seen within 100 ms anyway
            g = self.pause_cv.wait_timeout(g, Duration::from_millis(100)).unwrap_or_else(std::sync::PoisonError::into_inner).0;
        }
    }

    /// Seconds on the run's clock since the start, the drawing included (pause-button: the paused
    /// time left out, [`Clock::clock_ns`]). O(1).
    pub fn wall_s(&self) -> f64 {
        self.clock_ns() as f64 * 1e-9
    }
}

impl LimitLog {
    /// A stop test of the TopoR loop (or the plan's span) stopped its step at the grace
    /// ([`TimeLimit::grace_over`]). Always true (it ends a stop test's chain). O(1).
    pub fn note_grace(&self) -> bool {
        self.grace_hit.store(true, Ordering::Relaxed);
        true
    }

    /// An optional pass of the drawing stopped at the drawing bound ([`TimeLimit::draw_grace_over`]).
    /// Always true. O(1).
    pub fn note_draw_grace(&self) -> bool {
        self.draw_grace_hit.store(true, Ordering::Relaxed);
        true
    }

    /// Some run's step ended after the limit passed ([`TimeLimit::note_step_end`]). O(1).
    pub fn step_end_noted(&self) -> bool {
        self.wait_runs.load(Ordering::Relaxed) != 0
    }

    /// Seconds the step that ran when the limit passed went on past it (0 when it ended before). O(1).
    pub fn wait_s(&self) -> f64 {
        self.wait_ns.load(Ordering::Relaxed) as f64 * 1e-9
    }

    /// A TopoR loop cycle was cut by the limit (grace or cap) and not offered. O(1).
    pub fn note_cycle_dropped(&self) {
        self.cycle_dropped.store(true, Ordering::Relaxed);
    }

    /// A TopoR loop cycle was dropped ([`TimeLimit::note_cycle_dropped`]). O(1).
    pub fn cycle_dropped(&self) -> bool {
        self.cycle_dropped.load(Ordering::Relaxed)
    }

    /// A stop test saw the grace over. O(1).
    pub fn grace_hit(&self) -> bool {
        self.grace_hit.load(Ordering::Relaxed)
    }

    /// The stop test of `step` found the limit cutting it: noted for the report. Always true. O(1).
    pub fn note_cut_in(&self, step: CutStep) -> bool {
        self.cut.fetch_or(step.bit(), Ordering::Relaxed);
        if self.wait_runs.load(Ordering::Relaxed) == 0 {
            self.cut_in_wait.store(true, Ordering::Relaxed); // the step the limit fell in is still open: it is the one cut
        }
        true
    }

    /// The limit, acting as hard, cut the soft step it fell in (not only a later one). O(1).
    pub fn cut_in_wait(&self) -> bool {
        self.cut_in_wait.load(Ordering::Relaxed)
    }

    /// An optional pass of the drawing stopped at the drawing bound. O(1).
    pub fn draw_grace_hit(&self) -> bool {
        self.draw_grace_hit.load(Ordering::Relaxed)
    }

    /// `n` wires had their ERBS cut by the drawing bound (drawn the sequential way). O(1).
    pub fn note_draw_grace_erbs(&self, n: usize) {
        if n > 0 {
            self.draw_grace_hit.store(true, Ordering::Relaxed);
            self.draw_grace_erbs.fetch_add(n as u64, Ordering::Relaxed);
        }
    }

    /// Wires whose ERBS the drawing bound cut. O(1).
    pub fn draw_grace_erbs(&self) -> usize {
        self.draw_grace_erbs.load(Ordering::Relaxed) as usize
    }

    /// Whether the limit, acting as hard, cut a step of the run ([`TimeLimit::cuts`]). A limit
    /// (or overrun cap) that passed only after the steps it stops had ended cut nothing. O(1).
    pub fn cut_any(&self) -> bool {
        self.cut.load(Ordering::Relaxed) != 0
    }

    /// The steps the limit cut, in [`CutStep::ALL`] order. O(1).
    pub fn cut_steps(&self) -> Vec<CutStep> {
        let bits = self.cut.load(Ordering::Relaxed);
        CutStep::ALL.into_iter().filter(|s| bits & s.bit() != 0).collect()
    }
}

impl TimeLimit {
    /// Seconds -> stored value: none for `<= 0` / non-finite, else nanoseconds (saturating below
    /// the two sentinels). O(1).
    fn encode(seconds: f64) -> u64 {
        if !seconds.is_finite() || seconds <= 0.0 {
            return LIMIT_NONE;
        }
        let ns = seconds * 1e9;
        if ns >= (LIMIT_NONE - 1) as f64 { LIMIT_NONE - 1 } else { (ns as u64).max(1) }
    }

    /// [`Clock::wall_ns`] (tests).
    #[cfg(test)]
    pub(super) fn wall_ns(&self) -> u64 {
        self.clock.wall_ns()
    }

    /// [`Clock::clock_ns`].
    pub fn clock_ns(&self) -> u64 {
        self.clock.clock_ns()
    }

    /// [`Clock::now`].
    pub fn now(&self) -> Instant {
        self.clock.now()
    }

    /// [`Clock::pause`].
    pub fn pause(&self) -> bool {
        self.clock.pause()
    }

    /// [`Clock::resume`].
    pub fn resume(&self) -> bool {
        self.clock.resume()
    }

    /// [`Clock::is_paused`].
    pub fn is_paused(&self) -> bool {
        self.clock.is_paused()
    }

    /// [`Clock::paused_s`].
    pub fn paused_s(&self) -> f64 {
        self.clock.paused_s()
    }

    /// [`Clock::holds`].
    pub fn holds(&self) -> u64 {
        self.clock.holds()
    }

    /// [`Clock::hold`].
    pub fn hold(&self) {
        self.clock.hold()
    }

    /// The run's own limit (`Options::wall_clock_s`, 0 = none), only when nobody set one yet. O(1).
    pub fn init(&self, seconds: f64) {
        let _ = self.lim.ns.compare_exchange(LIMIT_UNSET, Self::encode(seconds), Ordering::Relaxed, Ordering::Relaxed);
    }

    /// The limit is hard (`[run] timeout_mode = "hard"`) or soft (default). O(1).
    pub fn set_hard(&self, hard: bool) {
        self.lim.hard.store(hard, Ordering::Relaxed);
    }

    /// Whether the limit acts as hard now: `[run] timeout_mode = "hard"`, or the overrun cap fired
    /// ([`TimeLimit::cap_hit`]). Read live. O(1) (a clock read with a cap set).
    pub fn is_hard(&self) -> bool {
        self.lim.hard.load(Ordering::Relaxed) || self.cap_hit()
    }

    /// F3 `[run] timeout_overrun_s`: seconds the soft limit may be overrun before it acts as the
    /// hard one (`<= 0` / non-finite = no cap; on this limit's clock, the wall clock). O(1).
    pub fn set_overrun_cap(&self, seconds: f64) {
        self.latch_cap();
        self.lim.cap_ns.store(Self::encode(seconds), Ordering::Relaxed);
    }

    /// The overrun cap in seconds; `None` = no cap. O(1).
    pub fn overrun_cap_s(&self) -> Option<f64> {
        match self.lim.cap_ns.load(Ordering::Relaxed) {
            LIMIT_UNSET | LIMIT_NONE => None,
            ns => Some(ns as f64 * 1e-9),
        }
    }

    /// The overrun cap as an instant (limit + cap); `None` = no limit or no cap. O(1).
    pub fn cap_deadline(&self) -> Option<Instant> {
        Some(self.deadline()? + Duration::from_secs_f64(self.overrun_cap_s()?))
    }

    /// `[run] limit_grace_s`: seconds past the limit the TopoR loop step may still run (soft
    /// limit); `< 0` / non-finite = no bound, `0` = stop at the next check. O(1).
    pub fn set_grace(&self, seconds: f64) {
        let ns = if seconds.is_finite() && seconds >= 0.0 { ((seconds * 1e9) as u64).min(LIMIT_NONE - 1) } else { LIMIT_NONE };
        self.lim.grace_ns.store(ns, Ordering::Relaxed);
    }

    /// The grace in seconds; `None` = unbounded. O(1).
    pub fn grace_s(&self) -> Option<f64> {
        match self.lim.grace_ns.load(Ordering::Relaxed) {
            LIMIT_UNSET | LIMIT_NONE => None,
            ns => Some(ns as f64 * 1e-9),
        }
    }

    /// The limit passed and so did its grace: the stop test of the TopoR loop step ends the step
    /// now (a cycle it cuts is not offered; it notes that, [`TimeLimit::note_grace`]). A read: notes
    /// nothing. Only asked inside the loop ([`super::in_loop_scope`]) and the plan's span. O(1).
    pub fn grace_over(&self) -> bool {
        match (self.seconds(), self.grace_s()) {
            (Some(l), Some(g)) => self.elapsed_s() >= l + g,
            _ => false,
        }
    }

    /// [`LimitLog::note_grace`].
    pub fn note_grace(&self) -> bool {
        self.log.note_grace()
    }

    /// The soft step that ran when the limit passed has ended (the run went on to its next soft
    /// step or fell idle): its wait is the time since the limit. Noted once per run (`run` as in
    /// [`RunControl::for_run`], 0 = a single run); a run's later steps began after the limit and
    /// never count. O(1).
    fn note_step_end(&self, run: u32) {
        let bit = 1u64 << run.min(63);
        if self.passed() && self.log.wait_runs.fetch_or(bit, Ordering::Relaxed) & bit == 0 {
            self.note_wait();
        }
    }

    /// Run `run` enters the stage `stage` of round `round` (`""` = it computes nothing now): a
    /// change of its soft step ends the one before (noted once per run, [`TimeLimit::note_step_end`]).
    /// A run's first stage of a best-of-N call continues the call's shared step (plane stubs,
    /// projection: part of every run's initial routing). O(runs).
    /// Only a step that began before the limit counts: a run idle at the limit (waiting at the
    /// draw gate) whose drawing begins later has no wait of its own.
    pub(super) fn soft_enter(&self, run: u32, round: u32, stage: &str) {
        let now = self.clock_ns().min(LIMIT_NONE - 1);
        let key = (!stage.is_empty()).then(|| (round, soft_key(stage)));
        let Ok(mut v) = self.log.soft.lock() else { return };
        let i = run as usize;
        if v.len() <= i {
            v.resize(i + 1, SoftSlot::Never);
        }
        let mut cur = v[i];
        if cur == SoftSlot::Never && i > 0 {
            cur = v[0];
        }
        let next = match (key, cur) {
            (None, _) => SoftSlot::Closed,
            (Some((r, k)), SoftSlot::Open(r0, k0, t0)) if (r, k) == (r0, k0) => SoftSlot::Open(r, k, t0),
            (Some((r, k)), _) => SoftSlot::Open(r, k, now),
        };
        if let SoftSlot::Open(_, _, t0) = cur {
            let began_before = self.lim.ns.load(Ordering::Relaxed) > t0; // the limit (ns since start) is after its start
            if cur != next && began_before {
                self.note_step_end(run);
            }
        }
        v[i] = next;
    }

    fn note_wait(&self) {
        if let Some(d) = self.deadline() {
            let ns = self.now().saturating_duration_since(d).as_nanos().min(u128::from(u64::MAX / 2)) as u64;
            self.log.wait_ns.fetch_max(ns, Ordering::Relaxed);
        }
    }

    /// [`LimitLog::step_end_noted`].
    pub fn step_end_noted(&self) -> bool {
        self.log.step_end_noted()
    }

    /// [`LimitLog::wait_s`].
    pub fn wait_s(&self) -> f64 {
        self.log.wait_s()
    }

    /// [`LimitLog::note_cycle_dropped`].
    pub fn note_cycle_dropped(&self) {
        self.log.note_cycle_dropped()
    }

    /// [`LimitLog::cycle_dropped`].
    pub fn cycle_dropped(&self) -> bool {
        self.log.cycle_dropped()
    }

    /// [`LimitLog::grace_hit`].
    pub fn grace_hit(&self) -> bool {
        self.log.grace_hit()
    }

    /// The overrun cap fired (the limit plus the cap passed; it stays fired, also when the limit or
    /// the cap is raised later: [`TimeLimit::latch_cap`]), or the caller hardened the limit
    /// ([`TimeLimit::harden`]). A read. O(1).
    pub fn cap_hit(&self) -> bool {
        self.log.capped.load(Ordering::Relaxed) || self.cap_passed()
    }

    /// The limit plus the overrun cap passed, as both stand now. O(1).
    fn cap_passed(&self) -> bool {
        match (self.seconds(), self.overrun_cap_s()) {
            (Some(l), Some(c)) => self.elapsed_s() >= l + c,
            _ => false,
        }
    }

    /// Before the limit or the cap moves: a cap that has fired stays fired (the soft limit keeps
    /// acting as hard). O(1).
    fn latch_cap(&self) {
        if self.cap_passed() {
            self.log.capped.store(true, Ordering::Relaxed);
        }
    }

    /// The limit stops the step that runs now: it passed and acts as hard (`[run] timeout_mode =
    /// "hard"`, or the overrun cap fired, [`TimeLimit::is_hard`]). A read: the stop test that acts
    /// on it notes the cut ([`TimeLimit::note_cut_in`]). O(1).
    pub fn cuts(&self) -> bool {
        self.is_hard() && self.passed()
    }

    /// [`LimitLog::note_cut_in`].
    pub fn note_cut_in(&self, step: CutStep) -> bool {
        self.log.note_cut_in(step)
    }

    /// [`LimitLog::cut_in_wait`].
    pub fn cut_in_wait(&self) -> bool {
        self.log.cut_in_wait()
    }

    /// `[run] drawing_grace_s`: seconds the drawing may run past the later of the limit and its own
    /// start before its optional passes (straightening, fuse, polish, ERBS) stop; `< 0` / non-finite = no bound,
    /// `0` = they stop at their first check past the limit. O(1).
    pub fn set_draw_grace(&self, seconds: f64) {
        let ns = if seconds.is_finite() && seconds >= 0.0 { ((seconds * 1e9) as u64).min(LIMIT_NONE - 1) } else { LIMIT_NONE };
        self.lim.draw_grace_ns.store(ns, Ordering::Relaxed);
    }

    /// The drawing bound in seconds; `None` = unbounded. O(1).
    pub fn draw_grace_s(&self) -> Option<f64> {
        match self.lim.draw_grace_ns.load(Ordering::Relaxed) {
            LIMIT_UNSET | LIMIT_NONE => None,
            ns => Some(ns as f64 * 1e-9),
        }
    }

    /// The instant the optional passes of a drawing that began at `draw_start` stop (soft limit):
    /// the later of the limit and the drawing's start, plus `drawing_grace_s`; in the final drawing
    /// off the clock ([`TimeLimit::enter_drawing`]) the run's start + the limit + `drawing_grace_s`;
    /// `None` = no limit or no bound. A snapshot: a later change of the limit does not move it. O(1).
    pub fn draw_bound(&self, draw_start: Instant) -> Option<Instant> {
        let g = self.draw_grace_s()?;
        if self.in_drawing() {
            // draw-bound (user 2026-12-02): the final drawing off the clock still bounds its optional
            // passes, at the run's start + the limit + `drawing_grace_s` on the run's clock
            return Some(self.clock.start + Duration::from_secs_f64(self.seconds()? + g));
        }
        let d = self.deadline()?;
        Some(d.max(draw_start) + Duration::from_secs_f64(g))
    }

    /// The stop test of an optional pass of the drawing: the limit passed and the drawing bound
    /// ([`TimeLimit::draw_bound`]) with it. A read: the pass that stops notes it
    /// ([`TimeLimit::note_draw_grace`]). O(1).
    pub fn draw_grace_over(&self, draw_start: Instant) -> bool {
        (self.passed() || self.in_drawing()) && self.draw_bound(draw_start).is_some_and(|b| self.now() >= b)
    }

    /// [`LimitLog::note_draw_grace`].
    pub fn note_draw_grace(&self) -> bool {
        self.log.note_draw_grace()
    }

    /// [`LimitLog::draw_grace_hit`].
    pub fn draw_grace_hit(&self) -> bool {
        self.log.draw_grace_hit()
    }

    /// [`LimitLog::note_draw_grace_erbs`].
    pub fn note_draw_grace_erbs(&self, n: usize) {
        self.log.note_draw_grace_erbs(n)
    }

    /// [`LimitLog::draw_grace_erbs`].
    pub fn draw_grace_erbs(&self) -> usize {
        self.log.draw_grace_erbs()
    }

    /// [`LimitLog::cut_any`].
    pub fn cut_any(&self) -> bool {
        self.log.cut_any()
    }

    /// [`LimitLog::cut_steps`].
    pub fn cut_steps(&self) -> Vec<CutStep> {
        self.log.cut_steps()
    }

    /// `[run] timeout_mode = "hard"` was set ([`TimeLimit::set_hard`]), apart from the overrun cap. O(1).
    pub fn hard_mode(&self) -> bool {
        self.lim.hard.load(Ordering::Relaxed)
    }

    /// The caller's overrun cap fired (the plugin's CPU clock: limit plus cap reached in CPU
    /// seconds): the limit acts as the hard one from now on ([`TimeLimit::is_hard`]). O(1).
    pub fn harden(&self) {
        self.log.capped.store(true, Ordering::Relaxed);
        let ns = self.clock_ns().min(LIMIT_NONE - 1);
        let _ = self.lim.harden_ns.compare_exchange(LIMIT_NONE, ns, Ordering::Relaxed, Ordering::Relaxed);
    }

    /// [`TimeLimit::harden`] was called (the plugin's CPU-clock cap). O(1).
    pub fn hardened(&self) -> bool {
        self.lim.harden_ns.load(Ordering::Relaxed) != LIMIT_NONE
    }

    /// The instant the overrun cap took effect: the earlier of the wall-clock cap
    /// ([`TimeLimit::cap_deadline`]) and the moment of [`TimeLimit::harden`] (the CPU clock's cap).
    /// Both clocks are then alike: the round's 1 s floor applies to this instant (lead 2026-11-17,
    /// verifier r6 D1). `None` = neither. O(1).
    pub fn cap_instant(&self) -> Option<Instant> {
        let h = match self.lim.harden_ns.load(Ordering::Relaxed) {
            LIMIT_NONE => None,
            ns => Some(self.clock.start + Duration::from_nanos(ns)),
        };
        match (h, self.cap_deadline()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Change the limit (seconds since the start; `0` = no limit). O(1), any thread.
    pub fn set(&self, seconds: f64) {
        self.latch_cap();
        self.lim.ns.store(Self::encode(seconds), Ordering::Relaxed);
        self.lim.changed.store(true, Ordering::Relaxed);
    }

    /// Whether [`TimeLimit::set`] was called. O(1).
    pub fn changed(&self) -> bool {
        self.lim.changed.load(Ordering::Relaxed)
    }

    /// The limit in seconds since the start; `None` = no limit (or not set yet). O(1).
    pub fn seconds(&self) -> Option<f64> {
        match self.lim.ns.load(Ordering::Relaxed) {
            LIMIT_UNSET | LIMIT_NONE => None,
            ns => Some(ns as f64 * 1e-9),
        }
    }

    /// The limit as an instant (a snapshot: a later change does not move it); `None` also once the
    /// final drawing began off the clock ([`TimeLimit::enter_drawing`]). O(1).
    pub fn deadline(&self) -> Option<Instant> {
        if self.in_drawing() {
            return None;
        }
        match self.lim.ns.load(Ordering::Relaxed) {
            LIMIT_UNSET | LIMIT_NONE => None,
            ns => Some(self.clock.start + Duration::from_nanos(ns)),
        }
    }

    /// Seconds on the limit's clock: optimizing time, since the start up to the final drawing's
    /// start when it began off the clock ([`TimeLimit::enter_drawing`]), else since the start. O(1).
    pub fn elapsed_s(&self) -> f64 {
        match self.lim.draw_ns.load(Ordering::Relaxed) {
            LIMIT_NONE => self.clock_ns() as f64 * 1e-9,
            ns => ns as f64 * 1e-9,
        }
    }

    /// [`Clock::wall_s`].
    pub fn wall_s(&self) -> f64 {
        self.clock.wall_s()
    }

    /// time-limit-fix r2: the optimizing phase has ended and the final drawing begins now (the
    /// TopoR loop's draw gate opened: every run has ended its loop). The limit's clock stops and
    /// the limit no longer applies to what follows (the drawing of the picked variants, their
    /// pour stitching): the drawing is not counted. The first call counts. O(1).
    pub fn enter_drawing(&self) {
        let ns = self.clock_ns().clamp(1, LIMIT_NONE - 1);
        let _ = self.lim.draw_ns.compare_exchange(LIMIT_NONE, ns, Ordering::Relaxed, Ordering::Relaxed);
    }

    /// The final drawing runs (or ran) off the clock. O(1).
    pub fn in_drawing(&self) -> bool {
        self.lim.draw_ns.load(Ordering::Relaxed) != LIMIT_NONE
    }

    /// Seconds of the final drawing so far (0 before it began). O(1).
    pub fn drawing_s(&self) -> f64 {
        match self.lim.draw_ns.load(Ordering::Relaxed) {
            LIMIT_NONE => 0.0,
            ns => (self.wall_s() - ns as f64 * 1e-9).max(0.0),
        }
    }

    /// Seconds left before the limit (0 when it passed); `None` = no limit, also in the final drawing
    /// off the clock ([`TimeLimit::enter_drawing`]: the limit does not apply there). O(1).
    pub fn remaining_s(&self) -> Option<f64> {
        if self.in_drawing() {
            return None;
        }
        self.seconds().map(|l| (l - self.elapsed_s()).max(0.0))
    }

    /// Moves a set limit later by `seconds` (time spent on a measurement that must not count:
    /// the M1 compass's read-only cut test); not a change by the caller ([`TimeLimit::changed`]).
    /// No limit: nothing. O(1).
    pub fn extend(&self, seconds: f64) {
        if self.in_drawing() {
            return; // the limit does not apply in the final drawing: a measurement there must not move a stopped limit (F-T1)
        }
        if seconds > 0.0 && seconds.is_finite() {
            let add = (seconds * 1e9) as u64;
            self.latch_cap();
            let _ = self.lim.ns.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |ns| (ns < LIMIT_NONE).then(|| ns.saturating_add(add).min(LIMIT_NONE - 1)));
        }
    }

    /// The limit has passed (as it stands now). O(1).
    pub fn passed(&self) -> bool {
        self.deadline().is_some_and(|d| self.now() >= d)
    }

    /// The limit is reached now (M2.TL, the plugin's CPU clock: it reached its own limit and the
    /// engine's soft limit follows): the limit becomes the time spent, not a change by the caller
    /// ([`TimeLimit::changed`]); a limit already passed stays. In the final drawing off the clock
    /// ([`TimeLimit::enter_drawing`]) it does nothing: the limit does not apply there. O(1).
    pub fn reach(&self) {
        if self.in_drawing() {
            return;
        }
        let now = ((self.elapsed_s() * 1e9) as u64).clamp(1, LIMIT_NONE - 1);
        let _ = self.lim.ns.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |ns| (ns == LIMIT_UNSET || ns == LIMIT_NONE || ns > now).then_some(now));
    }
}
