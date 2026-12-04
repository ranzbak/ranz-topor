//! Run control for a routing call: cancellation and progress reporting (M4b, Task P1).
//!
//! A [`RunControl`] is shared between the caller (any thread) and the routing run: its stop
//! requests (Accept = [`RunControl::request_stop`], the dialog's Cancel = [`RunControl::request_discard`]),
//! its live time limit ([`TimeLimit`]: the caller may raise or lower it while the run goes on) and
//! its progress snapshot ([`Progress`], overwritten per cycle and per pass). The core's stop tests
//! read them through [`RunControl::is_cancelled`] / [`RunControl::over_limit`] /
//! [`RunControl::deadline`]; passes that take a plain `Instant` deadline get the limit as it stands
//! when they start.
//!
//! Work loops without a `RunControl` (the projection, the P3/P4 moves, the pool lanes) read what
//! the run installed in this thread's `RunCtx` ([`with_cancel_of`] - installed by the core around
//! the projection -, [`with_control_mode`], [`with_gate`]): [`cancelled`], [`stop_requested`],
//! [`pause_point`]. Files: `control/limit.rs` (the time limit: clock, settings, log),
//! `control/progress.rs` (the progress snapshot and the sketches).
//!
//! Complexity: [`expired`] and [`cancelled`] are O(1) (one clock read, one thread-local access,
//! one relaxed atomic load); the [`TimeLimit`] reads and writes are O(1) and lock-free (one atomic);
//! [`RunControl::update`] is O(1) under an uncontended mutex.

mod limit;
mod progress;
pub use limit::*;
pub use progress::*;

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// [`RunControl::stop_kind`]: the first stop request was a Cancel.
pub const STOP_CANCEL: u8 = 1;
/// [`RunControl::stop_kind`]: the first stop request was OK at "Routes stable".
pub const STOP_OK: u8 = 2;

/// Cancel flag, time limit and progress of one run; cheap to clone (shared state).
#[derive(Clone, Debug, Default)]
pub struct RunControl {
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<Mutex<Progress>>,
    /// The live wall-clock limit ([`TimeLimit`]), shared by every run of a best-of-N call.
    pub limit: Arc<TimeLimit>,
    /// What the first stop request was ([`RunControl::request_stop`]): 0 none yet, [`STOP_CANCEL`]
    /// or [`STOP_OK`] (OK at "Routes stable"). Latched once, at the request, never changed after.
    pub stop_kind: Arc<AtomicU8>,
    /// M-B0: 0 = the only run; k >= 1 = run k of a best-of-N call (its stage text is prefixed
    /// with the run, and the round is the coordinator's).
    pub run: u32,
    /// Test-only injection point (see [`TestHook`]); `None` in every real run.
    pub test_hook: TestHook,
    /// last-preview: the sketches for the caller's board image, shared by every run of the call.
    pub sketches: Arc<Sketches>,
    /// limit-p3p4 (lead 2026-11-23, user rule: "Cancel stops there and then and takes no
    /// results"): the dialog's Cancel ([`RunControl::request_discard`]): the job is abandoned, so
    /// every step stops at its next check and nothing is drawn. Accept / the limit never set it.
    pub discard: Arc<AtomicBool>,
}

/// A test-only hook: the engine asks it at a few named points (`RunControl::test_point`); a test
/// installs a closure that acts there (reach the limit, cancel) or answers `true` to inject a fault.
/// Not part of any option or config; unset (the default) it costs one `Option` check.
#[derive(Clone, Default)]
pub struct TestHook(pub Option<Arc<dyn Fn(&str) -> bool + Send + Sync>>);

impl std::fmt::Debug for TestHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "TestHook(set)" } else { "TestHook(none)" })
    }
}

impl RunControl {
    /// Install the test hook (tests only).
    pub fn set_test_hook(&mut self, f: impl Fn(&str) -> bool + Send + Sync + 'static) {
        self.test_hook = TestHook(Some(Arc::new(f)));
    }

    /// A test hook is installed (tests only: a probe that formats its point name asks first).
    pub fn has_test_hook(&self) -> bool {
        self.test_hook.0.is_some()
    }

    /// Ask the test hook (if any) at the named point; `false` without one.
    pub fn test_point(&self, point: &str) -> bool {
        self.test_hook.0.as_ref().is_some_and(|h| h(point))
    }

    pub fn new() -> RunControl {
        RunControl::default()
    }

    /// Ask the run to stop at its next deadline check: Cancel, or OK when the progress shows
    /// "Routes stable" at this moment ([`RunControl::request_stop`] with `None`). O(1).
    pub fn request_cancel(&self) {
        self.request_stop(None);
    }

    /// Ask the run to stop (user 2026-11-17): `ok` = the button read OK when it was pressed
    /// ("Routes stable" shown: keep the result, labelled stable, the pour stitching in full);
    /// `None` = the progress's own [`Progress::stable`] right now. Only the first request counts:
    /// what it was is latched here, before the flag is set, so every later reader
    /// ([`RunControl::ok_at_stable`]) sees the state at the press, not at the time it looks (a run
    /// that turns stable or ends after a Cancel does not make it an OK). A caller that sets
    /// [`RunControl::cancel`] directly gets a Cancel. O(1).
    pub fn request_stop(&self, ok: Option<bool>) {
        let ok = ok.unwrap_or_else(|| self.progress.lock().is_ok_and(|p| p.stable));
        let _ = self.stop_kind.compare_exchange(0, if ok { STOP_OK } else { STOP_CANCEL }, Ordering::SeqCst, Ordering::SeqCst);
        self.cancel.store(true, Ordering::SeqCst);
        // pause-button: a stop ends a pause (Accept while paused draws the best so far, Cancel while
        // paused frees the threads within seconds); after the flag, so a woken thread sees it
        self.limit.resume();
    }

    /// pause-button (user 2026-11-26): the progress dialog's Pause. The run's clock stands still
    /// (no paused time counts toward the limit, its grace, the drawing bound or the overrun cap) and
    /// every work thread waits at its next stop test, so the engine uses no CPU within about a
    /// second; [`RunControl::resume`] goes on with the same run (the same copper as without the
    /// pause). A stop request resumes by itself. `false` = it was paused already. O(1).
    pub fn pause(&self) -> bool {
        self.limit.pause()
    }

    /// pause-button: go on after [`RunControl::pause`]; `false` = it was not paused. O(1).
    pub fn resume(&self) -> bool {
        self.limit.resume()
    }

    /// The dialog's Cancel (limit-p3p4, user rule: Cancel takes no results): the caller abandons
    /// the job, so the run stops now and draws nothing. A stop request (Cancel kind: every
    /// planning step stops at its next check) plus the discard flag
    /// ([`RunControl::is_discarded`]), which the topological core reads in its drawing's stop
    /// test and before and after the drawing: nothing is drawn, reduced or stitched. The time
    /// limit is left as it is (the drawing is off its clock). O(1).
    pub fn request_discard(&self) {
        self.discard.store(true, Ordering::SeqCst);
        self.request_stop(Some(false));
    }

    /// [`RunControl::request_discard`] was called: nothing is to be drawn or judged. O(1).
    pub fn is_discarded(&self) -> bool {
        self.limit.hold(); // pause-button: a stop test of the work threads (the drawing's)
        self.discard.load(Ordering::SeqCst)
    }

    /// The run was stopped by OK at "Routes stable" (the first stop request, latched by
    /// [`RunControl::request_stop`]); `false` without a stop request or for a Cancel. O(1).
    pub fn ok_at_stable(&self) -> bool {
        self.cancel.load(Ordering::SeqCst) && self.stop_kind.load(Ordering::SeqCst) == STOP_OK
    }

    /// The stop test of the work threads: a stop was requested. pause-button: while paused it
    /// waits here first ([`TimeLimit::hold`]); the caller (the progress snapshot, a Python call)
    /// that must never wait reads [`RunControl::cancel`] itself. O(1) when not paused.
    pub fn is_cancelled(&self) -> bool {
        self.limit.hold();
        self.cancel.load(Ordering::Relaxed)
    }

    /// Change the run's wall-clock limit while it runs (seconds since the start, `0` = none). O(1).
    pub fn set_time_limit(&self, seconds: f64) {
        self.limit.set(seconds);
    }

    /// The run's limit as an instant, as it stands now (`None` = no limit). O(1).
    pub fn deadline(&self) -> Option<Instant> {
        self.limit.deadline()
    }

    /// The run's wall-clock limit has passed (read live at every check). O(1).
    pub fn over_limit(&self) -> bool {
        self.limit.hold(); // pause-button: a stop test of the work threads
        self.limit.passed()
    }

    /// stage-snapshots (`[debug] stage_snapshots`, `on`): the picture of stage `stage` of this run,
    /// built by `make` (items, places of its errors, counts) only when on; its time is a
    /// measurement outside the limit ([`RunControl::measured`]). Off: one bool test. O(make).
    pub(crate) fn stage_snap(&self, on: bool, stage: &str, make: impl FnOnce() -> (Vec<crate::model::Item>, Vec<[i64; 2]>, std::collections::BTreeMap<String, f64>)) {
        if !on {
            return;
        }
        let t0 = std::time::Instant::now();
        let (items, errors_at, counts) = make();
        let vias = items.iter().filter(|i| matches!(i, crate::model::Item::Via(_))).count();
        let sketch = Sketch { run: self.run.max(1), kind: stage.into(), vias, violations: errors_at.len(), items, errors_at, at_s: self.limit.wall_s(), ..Default::default() };
        if let Ok(mut v) = self.sketches.stages.lock() {
            v.push(StageSnap { stage: stage.into(), counts, sketch });
        }
        self.measured(t0.elapsed().as_secs_f64());
    }

    /// `seconds` spent on a measurement outside the time limit (the M1 compass's cut test): the
    /// wall-clock limit moves later by it and `Progress::measure_s` adds it up (the plugin's CPU
    /// clock leaves it out). O(1).
    pub(crate) fn measured(&self, seconds: f64) {
        self.limit.extend(seconds);
        self.with_progress(|p| p.measure_s += seconds.max(0.0));
    }

    /// The run's time limit has passed: the step that runs finishes and no new one starts (M2.TL
    /// soft limit). Records the step that ran when it passed ([`Progress::limit_step`]). O(1).
    pub fn limit_reached(&self) -> bool {
        self.limit.hold(); // pause-button: a stop test of the work threads (before any lock)
        let passed = self.limit.passed();
        if passed {
            self.with_progress(|p| {
                if p.limit_step.is_empty() {
                    let open = p.open_steps();
                    p.limit_step = if open.is_empty() { "routing".into() } else { open };
                }
            });
        }
        passed
    }

    /// Copy of the current progress; the soft limit's fields ([`Progress::limit_reached`],
    /// [`Progress::notice`]) are read live. O(1).
    pub fn snapshot(&self) -> Progress {
        let mut p = self.progress.lock().map(|p| p.clone()).unwrap_or_default();
        // never waits at the pause gate: read by the caller's thread (the plugin's poll)
        p.limit_reached = self.limit.passed() && !self.cancel.load(Ordering::Relaxed) && p.phase != "done";
        (p.paused, p.paused_s) = (self.limit.is_paused(), self.limit.paused_s());
        // time-limit-fix r2: the limit's clock (optimizing time) and the final drawing apart
        (p.optimize_s, p.draw_s, p.drawing) = (self.limit.elapsed_s(), self.limit.drawing_s(), self.limit.in_drawing());
        if p.limit_reached {
            let open = p.open_steps();
            if p.limit_step.is_empty() {
                p.limit_step = open.clone();
            }
            p.notice = limit_notice(&open, self.limit.is_hard(), !self.limit.hard_mode() && self.limit.cap_hit());
        }
        p
    }

    /// Name the current stage and round (progress dialog wording); leaves the counters alone. O(1).
    pub(crate) fn stage(&self, round: u32, rounds: u32, stage: &str) {
        if let Ok(mut p) = self.progress.lock() {
            // M2.TL: the stage that ran when the limit passed is the step the soft limit waited for.
            Self::note_limit_step(&self.limit, &mut p);
            // the soft step that ran at the limit ends at the first change of soft step (lead 2026-11-17)
            self.limit.soft_enter(self.run, round, stage);
            if self.run > 0 && p.runs > 1 {
                p.stage = if stage.is_empty() { String::new() } else { format!("run {}: {stage}", self.run) };
                let i = self.run as usize - 1;
                if p.run_steps.len() <= i {
                    p.run_steps.resize(i + 1, String::new());
                }
                p.run_steps[i] = stage.to_string();
                return;
            }
            p.stage = stage.to_string();
            p.round = round;
            p.rounds = rounds;
        }
    }

    /// M2.TL: the steps that ran when the limit passed are the steps the soft limit waits for
    /// (recorded once, before a step changes). O(runs).
    fn note_limit_step(limit: &TimeLimit, p: &mut Progress) {
        if p.limit_step.is_empty() && limit.passed() {
            let open = p.open_steps();
            if !open.is_empty() {
                p.limit_step = open;
            }
        }
    }

    /// Run `run` of a best-of-N call computes nothing now (between its cycles, waiting at the M2
    /// draw gate, or done): the soft limit no longer names its step. O(runs).
    pub(crate) fn idle(&self) {
        if self.run == 0 {
            return;
        }
        if let Ok(mut p) = self.progress.lock() {
            Self::note_limit_step(&self.limit, &mut p);
            self.limit.soft_enter(self.run, 0, ""); // computes nothing: its soft step has ended
            if let Some(s) = p.run_steps.get_mut(self.run as usize - 1) {
                s.clear();
            }
        }
    }

    /// The same cancel flag and progress, as run `run` (1-based) of a best-of-N call. O(1).
    pub(crate) fn for_run(&self, run: u32) -> RunControl {
        RunControl { cancel: self.cancel.clone(), progress: self.progress.clone(), limit: self.limit.clone(), stop_kind: self.stop_kind.clone(), run, test_hook: self.test_hook.clone(), sketches: self.sketches.clone(), discard: self.discard.clone() }
    }

    /// sync-wait: a TopoR loop cycle's line for the run log ([`Progress::push_cycle_line`]). O(CYCLE_LINES).
    pub(crate) fn cycle_line(&self, line: String) {
        self.with_progress(|p| p.push_cycle_line(line));
    }

    /// Change the progress under the lock (the M-B0 coordinator's fields). O(1) + `f`.
    pub(crate) fn with_progress(&self, f: impl FnOnce(&mut Progress)) {
        if let Ok(mut p) = self.progress.lock() {
            f(&mut p);
        }
    }

    /// Seconds since the job started (the time limit's clock). O(1).
    pub fn since_start_s(&self) -> f64 {
        self.limit.wall_s()
    }

    /// last-preview: publish `sk` (its `seq` and `at_s` are set here) to the slots `to` (the best
    /// slot of its own run). Clears the request when it goes to the last slot. Under the slot's
    /// lock, then the progress's `sketch_seq` (never both locks at once). O(1) + the move.
    pub(crate) fn publish_sketch(&self, mut sk: Sketch, to: SketchTo) {
        if !self.sketches.enabled() || !(to.last || to.best) {
            return;
        }
        sk.at_s = self.since_start_s();
        let seq = {
            let Ok(mut s) = self.sketches.slot.lock() else { return };
            s.seq += 1;
            sk.seq = s.seq;
            let k = (sk.run as usize).saturating_sub(1);
            let sk = Arc::new(sk);
            if to.best {
                if s.best.len() <= k {
                    s.best.resize(k + 1, None);
                }
                s.best[k] = Some(sk.clone());
            }
            if to.last {
                s.last = Some(sk);
                self.sketches.want.store(false, Ordering::Relaxed);
            }
            s.seq
        };
        self.with_progress(|p| p.sketch_seq = p.sketch_seq.max(seq));
    }

    /// Update the progress; counters only ever grow (high-water marks). O(1).
    pub(crate) fn update(
        &self,
        phase: &str,
        iteration: u32,
        routed: usize,
        total: usize,
        vias: usize,
        elapsed_s: f64,
    ) {
        if let Ok(mut p) = self.progress.lock() {
            p.phase = phase.to_string();
            p.iteration = p.iteration.max(iteration);
            p.routed = p.routed.max(routed);
            p.total = p.total.max(total);
            p.vias = p.vias.max(vias);
            p.elapsed_s = p.elapsed_s.max(elapsed_s);
        }
    }
}

/// What [`cancelled`] reads: the cancel flag and (pause-button) the run's clock with its pause gate.
type CancelState = (Arc<AtomicBool>, Option<Arc<TimeLimit>>);

/// What [`stop_requested`] reads: the cancel flag, the time limit and whether it always stops the
/// steps (`hard`; else only once it acts as hard, [`TimeLimit::is_hard`]: the overrun cap, F3).
type StopState = (Arc<AtomicBool>, Arc<TimeLimit>, bool, TestHook);

/// What the stop tests without a `RunControl` read on this thread (CH-14: one thread-local for the
/// three that were `CANCEL`, `STOP` and `GATE`). Each field has its own installer, which puts the
/// field's value before back when its scope ends, also on a panic ([`with_ctx`]).
struct RunCtx {
    /// [`cancelled`]'s flag and pause gate ([`with_cancel`], [`with_cancel_of`]; cancel-fix: the
    /// projection of the board has no `RunControl` to ask).
    cancel: Option<CancelState>,
    /// M0 stop latency: [`stop_requested`]'s cancel flag and live time limit ([`with_control`]); not
    /// read by [`cancelled`], whose readers (the drawing, the pour stitching) run on through a Cancel
    /// to draw the loop's pick. With the soft limit the limit stops nothing until the overrun cap fires.
    stop: Option<StopState>,
    /// pause-button: a pool lane's pause gate ([`with_gate`]): the lanes of the drawing's units
    /// ([`crate::topo::par`]) run without the run's other fields, so they get its gate here.
    gate: Option<Arc<TimeLimit>>,
}

thread_local! {
    /// The run's stop state on this thread ([`RunCtx`]): cancel flag, stop test state, lane gate.
    static CTX: RefCell<RunCtx> = const { RefCell::new(RunCtx { cancel: None, stop: None, gate: None }) };
}

/// Runs `f` with `v` in the field `field` of this thread's [`RunCtx`]; the value before comes back
/// after `f`, also when it panics. O(1) + `f`.
fn with_ctx<T: 'static, R>(field: fn(&mut RunCtx) -> &mut T, v: T, f: impl FnOnce() -> R) -> R {
    struct Restore<T: 'static>(fn(&mut RunCtx) -> &mut T, Option<T>);
    impl<T: 'static> Drop for Restore<T> {
        fn drop(&mut self) {
            if let Some(prev) = self.1.take() {
                CTX.with(|c| *(self.0)(&mut c.borrow_mut()) = prev);
            }
        }
    }
    let prev = CTX.with(|c| std::mem::replace(field(&mut c.borrow_mut()), v));
    let _restore = Restore(field, Some(prev));
    f()
}

/// Whether the run of the current thread was cancelled. pause-button: with the run's limit
/// installed ([`with_cancel_of`]) it waits at the pause gate first. O(1) when not paused.
pub fn cancelled() -> bool {
    // hold() touches no thread-local: waiting inside the borrow is fine (no clone on this hot path)
    CTX.with(|c| {
        let c = c.borrow();
        match c.cancel.as_ref() {
            Some((f, l)) => {
                if let Some(l) = l {
                    l.hold();
                }
                f.load(Ordering::Relaxed)
            }
            // pause-button: the projection's code also runs in the drawing (the sheets of
            // cutflow::measure), with no cancel flag but a lane gate (`with_gate`): its cancel tests
            // are pause points there
            None => {
                if let Some(l) = c.gate.as_ref() {
                    l.hold();
                }
                false
            }
        }
    })
}

/// Runs `f` with `flag` as the current thread's cancel flag (what [`cancelled`] reads); the flag
/// before comes back after `f`, also when it panics. cancel-fix: the projection of the board
/// has no `RunControl` to ask. O(1) + `f`.
pub fn with_cancel<R>(flag: Arc<AtomicBool>, f: impl FnOnce() -> R) -> R {
    with_ctx(|c| &mut c.cancel, Some((flag, None)), f)
}

/// [`with_cancel`] with `ctl`'s cancel flag and its limit's pause gate (pause-button: the
/// projection pauses at its cancel tests too). O(1) + `f`.
pub fn with_cancel_of<R>(ctl: &RunControl, f: impl FnOnce() -> R) -> R {
    with_ctx(|c| &mut c.cancel, Some((ctl.cancel.clone(), Some(ctl.limit.clone()))), f)
}

/// Runs `f` with `ctl`'s cancel flag and time limit as what [`stop_requested`] reads on this
/// thread; the state before comes back after `f`, also when it panics. O(1) + `f`.
pub fn with_control<R>(ctl: &RunControl, f: impl FnOnce() -> R) -> R {
    with_control_mode(ctl, true, f)
}

/// [`with_control`]; `limit_stops` = false (M2.TL soft limit, `[run] timeout_mode = "soft"`):
/// only Cancel / OK stops the work loops, the time limit lets the step that runs finish. O(1) + `f`.
pub fn with_control_mode<R>(ctl: &RunControl, limit_stops: bool, f: impl FnOnce() -> R) -> R {
    with_ctx(|c| &mut c.stop, Some((ctl.cancel.clone(), ctl.limit.clone(), limit_stops, TestHook(ctl.test_hook.0.clone()))), f)
}

/// [`stop_requested`] at a named stop check: the run's test hook ([`RunControl::set_test_hook`],
/// tests only) is asked first, so a test can stop or delay the run at an exact check (limit-p3p4:
/// "refine move", the capacity refinement's per-move check). Without a hook: [`stop_requested`]. O(1).
pub fn stop_point(point: &str) -> bool {
    test_mark(point);
    stop_requested()
}

/// Tell the run's test hook ([`RunControl::set_test_hook`], tests only) that this thread reached
/// the named point (limit-p3p4: "refine start", the begin of a capacity refinement); no stop test.
/// Without a hook: nothing. O(1).
pub fn test_mark(point: &str) {
    let hooked = CTX.with(|c| c.borrow().stop.as_ref().and_then(|s| s.3 .0.clone()));
    if let Some(h) = hooked {
        h(point);
    }
}

/// The run of this thread ([`with_control`]) was cancelled or its time limit passed (the latter
/// only where the limit stops steps: `[run] timeout_mode = "hard"` or the overrun cap fired, M2.TL / F3): the stop test of the
/// work loops that have no `RunControl` (the topology and label moves of P3/P4 and their cut
/// prices, M0). Cheap: one atomic load, and a clock read only with a limit set. O(1).
pub fn stop_requested() -> bool {
    // pause-button: wait at the pause gate first (hold() touches no thread-local)
    CTX.with(|c| c.borrow().stop.as_ref().is_some_and(|(f, l, always, _)| { l.hold(); f.load(Ordering::Relaxed) || ((*always || l.is_hard()) && l.passed() && l.note_cut_in(CutStep::Plan)) || (LOOP_SCOPE.with(|s| s.get()) && l.grace_over() && l.note_grace()) }))
}

/// This thread's pause gate: the run's ([`with_control`]), else the lane's ([`with_gate`]), else
/// the cancel flag's ([`with_cancel_of`]). O(1).
fn gate_of(c: &RunCtx) -> Option<&Arc<TimeLimit>> {
    c.stop.as_ref().map(|s| &s.1).or(c.gate.as_ref()).or_else(|| c.cancel.as_ref().and_then(|s| s.1.as_ref()))
}

/// pause-button: wait at the pause gate of this thread's run while it is paused ([`TimeLimit::hold`]),
/// without any stop test: the pause point of long work loops that have no stop test of their own
/// (the capacity model build, the drawing's band order, the octilinear DP's nodes). The gate is the
/// run's ([`with_control`], [`with_cancel_of`]) or the lane's ([`with_gate`]); none: nothing. Never
/// call it under a lock (see [`TimeLimit::hold`]). O(1) when not paused.
pub fn pause_point() {
    CTX.with(|c| {
        if let Some(l) = gate_of(&c.borrow()) {
            l.hold();
        }
    });
}

/// pause-button: this thread's pause gate (the one [`pause_point`] waits at), for the lanes it starts. O(1).
pub fn gate() -> Option<Arc<TimeLimit>> {
    CTX.with(|c| gate_of(&c.borrow()).cloned())
}

/// pause-button: runs `f` with `gate` as this thread's pause gate (a pool lane of the run that made
/// it, [`gate`]); the gate before comes back after `f`, also when it panics. O(1) + `f`.
pub fn with_gate<R>(gate: Option<Arc<TimeLimit>>, f: impl FnOnce() -> R) -> R {
    with_ctx(|c| &mut c.gate, gate, f)
}

thread_local! {
    /// Inside the TopoR loop step or the plan's span ([`in_loop_scope`], [`StepScope`]): the
    /// `[run] limit_grace_s` bound stops its moves (a `Cell`: read on every move-level stop test).
    static LOOP_SCOPE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` as the TopoR loop step: [`stop_requested`] then also answers true once the time limit
/// and its grace (`[run] limit_grace_s`) have passed, so the move-level stop tests end the step.
/// The flag before comes back after `f`, also when it panics. O(1) + `f`.
pub fn in_loop_scope<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            LOOP_SCOPE.with(|s| s.set(self.0));
        }
    }
    let _restore = Restore(LOOP_SCOPE.with(|s| s.replace(true)));
    f()
}

/// limit-p3p4 (F10): [`in_loop_scope`] as a guard for a span of straight-line code: while it
/// lives, [`stop_requested`] on this thread also answers true once the time limit and its grace
/// (`[run] limit_grace_s`) have passed. The topological core holds one over the layer assignment,
/// rip-up and moves of the initial plan (P3/P4, from the first layering until the TopoR loop), so
/// their refinement and move loops stop at their next check and the plan so far is kept (TopoR 6.3
/// manual p. 73: the first variant is saved after the first cycle "or 20 seconds after the start").
/// The flag before comes back when the guard drops, also on a panic. Not `Send`: it must drop on the
/// thread that made it. O(1).
pub struct StepScope {
    before: bool,
    _not_send: std::marker::PhantomData<*const ()>,
}

/// Open a [`StepScope`] on this thread. O(1).
pub fn step_scope() -> StepScope {
    StepScope { before: LOOP_SCOPE.with(|s| s.replace(true)), _not_send: std::marker::PhantomData }
}

impl Drop for StepScope {
    fn drop(&mut self) {
        LOOP_SCOPE.with(|s| s.set(self.before));
    }
}

/// Deadline passed or run cancelled: the single stop test of every deadline site. O(1).
pub fn expired(deadline: Instant) -> bool {
    Instant::now() >= deadline || cancelled()
}

/// Error of a [`Job`]: the closure returned `Err` (`Failed`) or panicked (`Panicked`, with the panic
/// message).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobError {
    Failed(String),
    Panicked(String),
}

type JobResult = Result<String, JobError>;

/// Sets the job's `finished` flag when dropped: at the normal end of the closure AND while a panic
/// unwinds the thread, so [`Job::done`] can never stay false after the thread ended (gate review B-1).
struct DoneGuard(Arc<AtomicBool>);

impl Drop for DoneGuard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// Text of a panic payload (`&str` or `String`, else a fixed placeholder). O(len).
fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "non-string panic payload".to_string()
    }
}

/// A computation on its own thread (the engine side of the Python `RouteJob`): [`Job::done`] becomes
/// true when the thread ends, normally or by a panic; [`Job::wait`] joins it and returns its result,
/// a panic as [`JobError::Panicked`] with the panic message (idempotent: later calls return the same).
///
/// Complexity: `spawn` O(1) plus the thread start; `done` O(1) (one atomic load); `wait` blocks for
/// the remaining run time, then O(len(result)) for the clone.
pub struct Job {
    handle: Mutex<Option<std::thread::JoinHandle<Result<String, String>>>>,
    result: Mutex<Option<JobResult>>,
    finished: Arc<AtomicBool>,
}

impl Job {
    /// Run `f` on a new thread.
    pub fn spawn<F>(f: F) -> Job
    where
        F: FnOnce() -> Result<String, String> + Send + 'static,
    {
        let finished = Arc::new(AtomicBool::new(false));
        let guard = DoneGuard(finished.clone());
        let handle = std::thread::spawn(move || {
            let _guard = guard; // dropped on return and on unwind
            f()
        });
        Job {
            handle: Mutex::new(Some(handle)),
            result: Mutex::new(None),
            finished,
        }
    }

    /// The thread has ended (result ready, or panicked). O(1).
    pub fn done(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }

    /// Block until the thread ends; its result, or the panic as [`JobError::Panicked`].
    pub fn wait(&self) -> JobResult {
        let mut res = self
            .result
            .lock()
            .map_err(|e| JobError::Failed(e.to_string()))?;
        if res.is_none() {
            let h = self
                .handle
                .lock()
                .map_err(|e| JobError::Failed(e.to_string()))?
                .take();
            let r = match h {
                Some(h) => match h.join() {
                    Ok(r) => r.map_err(JobError::Failed),
                    Err(payload) => Err(JobError::Panicked(panic_text(payload.as_ref()))),
                },
                None => Err(JobError::Failed("job already consumed".into())),
            };
            *res = Some(r);
        }
        res.clone()
            .unwrap_or_else(|| Err(JobError::Failed("no result".into())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// time-limit-fix r2: the final drawing off the clock. Before it the limit counts and passes as
    /// ever; `enter_drawing` stops the clock (elapsed stands still, idempotent), the limit no longer
    /// applies (no deadline, never passed, `reach` does nothing, a cut never comes in), the drawing's
    /// own seconds and the wall seconds run on, and the progress says so.
    #[test]
    fn the_final_drawing_runs_off_the_clock() {
        let ctl = RunControl::new();
        ctl.limit.init(0.02);
        ctl.limit.set_hard(true);
        std::thread::sleep(Duration::from_millis(40));
        assert!(ctl.limit.passed() && ctl.limit.deadline().is_some() && !ctl.limit.in_drawing());
        assert_eq!(ctl.limit.drawing_s(), 0.0);
        let p = ctl.snapshot();
        assert!(!p.drawing && p.draw_s == 0.0 && p.optimize_s >= 0.04);
        ctl.limit.enter_drawing();
        let at = ctl.limit.elapsed_s();
        std::thread::sleep(Duration::from_millis(30));
        ctl.limit.enter_drawing(); // the second run at the gate: no new start
        assert_eq!(ctl.limit.elapsed_s(), at, "the clock stands still");
        assert!(ctl.limit.wall_s() >= at + 0.03 && ctl.limit.drawing_s() >= 0.03);
        assert!(!ctl.limit.passed() && ctl.limit.deadline().is_none(), "the limit does not apply in the drawing");
        assert!(!ctl.limit.cuts(), "nothing is cut in the drawing");
        ctl.limit.set(at + 1.0);
        ctl.limit.reach();
        assert!((ctl.limit.seconds().unwrap_or(0.0) - (at + 1.0)).abs() < 1e-6, "reach does nothing in the drawing");
        ctl.measured(5.0); // F-T1: the compass measurement after the drawing leaves the limit alone
        assert!((ctl.limit.seconds().unwrap_or(0.0) - (at + 1.0)).abs() < 1e-6, "measured does not extend the limit in the drawing");
        let p = ctl.snapshot();
        assert!(p.drawing && p.optimize_s == at && p.draw_s >= 0.03 && !p.limit_reached, "{p:?}");
        assert!(ctl.since_start_s() >= at + 0.03, "the run's own wall seconds");
    }

    /// sync-wait: the cycle lines keep the last CYCLE_LINES, numbered by `cycles_logged`.
    #[test]
    fn the_cycle_lines_keep_the_last_ones_and_count_all() {
        let ctl = RunControl::new();
        for i in 1..=(CYCLE_LINES + 44) {
            ctl.cycle_line(format!("line {i}"));
        }
        let p = ctl.snapshot();
        assert_eq!(p.cycles_logged as usize, CYCLE_LINES + 44);
        assert_eq!(p.cycle_lines.len(), CYCLE_LINES);
        assert_eq!(p.cycle_lines[0], "line 45");
        assert_eq!(p.cycle_lines.last().map(String::as_str), Some(format!("line {}", CYCLE_LINES + 44).as_str()));
    }

    /// last-preview: a request is honoured only while enabled and is cleared by the publish to the
    /// last slot (at most one build per request); a best-only publish keeps it; best slots are per
    /// run; every publish raises `sketch_seq` by one.
    #[test]
    fn sketch_request_publish_and_slots() {
        let ctl = RunControl::new();
        ctl.sketches.request();
        assert!(!ctl.sketches.wanted(), "a request before enable is ignored");
        ctl.publish_sketch(Sketch { run: 1, ..Default::default() }, SketchTo { last: true, best: true });
        assert!(ctl.sketches.get(false, 0).is_none() && ctl.snapshot().sketch_seq == 0, "published while disabled");
        ctl.sketches.enable();
        ctl.sketches.request();
        assert!(ctl.sketches.wanted());
        let r2 = ctl.for_run(2);
        r2.publish_sketch(Sketch { run: 2, cycle: 7, ..Default::default() }, SketchTo { last: false, best: true });
        assert!(ctl.sketches.wanted(), "a best-only publish answers no request");
        assert_eq!(ctl.snapshot().sketch_seq, 1);
        r2.publish_sketch(Sketch { run: 2, cycle: 8, kind: "plan".into(), ..Default::default() }, SketchTo { last: true, best: false });
        assert!(!ctl.sketches.wanted(), "the last-slot publish clears the request");
        let last = ctl.sketches.get(false, 0).expect("last");
        assert_eq!((last.run, last.cycle, last.seq, last.kind.as_str()), (2, 8, 2, "plan"));
        assert_eq!(ctl.sketches.get(true, 2).expect("run 2's best").cycle, 7);
        assert!(ctl.sketches.get(true, 1).is_none() && ctl.sketches.get(true, 0).is_none() && ctl.sketches.get(true, 9).is_none());
        ctl.publish_sketch(Sketch { run: 1, cycle: 3, ..Default::default() }, SketchTo { last: false, best: false });
        assert_eq!(ctl.snapshot().sketch_seq, 2, "a publish to no slot is no publish");
        assert!(ctl.sketches.get(false, 0).expect("last").at_s >= 0.0);
    }

    #[test]
    fn the_soft_limit_lets_the_moves_run_on_and_cancel_still_stops_them() {
        // M2.TL: with_control_mode(.., false) = the soft limit: a passed limit is no stop request
        // for the work loops (the step that runs finishes); Cancel is; hard (with_control) both.
        let ctl = RunControl::new();
        ctl.limit.init(600.0);
        ctl.limit.reach();
        assert!(with_control(&ctl, stop_requested), "hard: the passed limit stops the moves");
        assert!(!with_control_mode(&ctl, false, stop_requested), "soft: the step runs on");
        ctl.request_cancel();
        assert!(with_control_mode(&ctl, false, stop_requested), "soft: Cancel stops now");
        assert!(!stop_requested(), "outside the scope nothing is installed");
    }

    #[test]
    fn with_cancel_installs_the_flag_for_its_scope_only() {
        assert!(!cancelled());
        let flag = Arc::new(AtomicBool::new(false));
        with_cancel(flag.clone(), || {
            assert!(!cancelled());
            flag.store(true, Ordering::Relaxed);
            assert!(cancelled());
            // nested: the inner flag wins, the outer one comes back after
            with_cancel(Arc::new(AtomicBool::new(false)), || assert!(!cancelled()));
            assert!(cancelled());
        });
        assert!(!cancelled());
        let caught = std::panic::catch_unwind(|| with_cancel(flag.clone(), || panic!("boom")));
        assert!(caught.is_err());
        assert!(!cancelled(), "a panic restores the flag before");
    }

    #[test]
    fn the_run_sets_its_own_limit_only_when_nobody_did() {
        let t = TimeLimit::default();
        assert_eq!(t.seconds(), None);
        t.init(600.0);
        assert!((t.seconds().unwrap() - 600.0).abs() < 1e-6);
        t.init(5.0); // a second init (the core's own) never overrides
        assert!((t.seconds().unwrap() - 600.0).abs() < 1e-6);
        assert!(!t.changed());
        let u = TimeLimit::default();
        u.set(42.0); // the caller was first: the run's init keeps it
        u.init(600.0);
        assert!((u.seconds().unwrap() - 42.0).abs() < 1e-6);
        assert!(u.changed());
    }

    #[test]
    fn raise_and_lower_move_the_deadline() {
        let ctl = RunControl::new();
        ctl.limit.init(100.0);
        let d0 = ctl.deadline().expect("a limit");
        ctl.set_time_limit(400.0);
        let d1 = ctl.deadline().expect("a limit");
        assert!((d1 - d0).as_secs_f64() > 299.9);
        assert!(!ctl.over_limit());
        ctl.set_time_limit(50.0);
        assert!(ctl.deadline().unwrap() < d0);
        assert!(!ctl.over_limit());
        assert!(ctl.limit.remaining_s().unwrap() <= 50.0);
    }

    #[test]
    fn zero_or_negative_means_no_limit() {
        let ctl = RunControl::new();
        ctl.limit.init(0.0);
        assert_eq!(ctl.limit.seconds(), None);
        assert_eq!(ctl.deadline(), None);
        ctl.set_time_limit(10.0);
        assert!(ctl.limit.seconds().is_some());
        ctl.set_time_limit(0.0);
        assert_eq!(ctl.limit.seconds(), None);
        assert!(!ctl.over_limit());
        ctl.set_time_limit(-3.0);
        assert_eq!(ctl.limit.remaining_s(), None);
        ctl.set_time_limit(f64::NAN);
        assert_eq!(ctl.deadline(), None);
    }

    #[test]
    fn lowering_below_the_time_spent_stops_at_the_next_check() {
        let ctl = RunControl::new();
        ctl.limit.init(600.0);
        std::thread::sleep(Duration::from_millis(5));
        assert!(!ctl.over_limit());
        ctl.set_time_limit(0.001); // below the 5 ms already spent
        assert!(ctl.over_limit());
        assert_eq!(ctl.limit.remaining_s(), Some(0.0));
        assert!(!ctl.is_cancelled(), "the limit is not a Cancel: the stop reason stays the time limit");
    }

    #[test]
    fn every_run_of_a_best_of_n_call_sees_the_same_limit() {
        let ctl = RunControl::new();
        ctl.limit.init(600.0);
        let r2 = ctl.for_run(2);
        let other = std::thread::spawn(move || {
            r2.set_time_limit(1e-6);
        });
        other.join().expect("thread");
        assert!(ctl.over_limit());
    }

    #[test]
    fn reach_ends_the_limit_now_without_counting_as_a_change() {
        let ctl = RunControl::new();
        ctl.limit.init(600.0);
        ctl.stage(1, 1, "layer assignment, rip-up and reroute");
        assert!(!ctl.snapshot().limit_reached);
        ctl.limit.reach();
        assert!(ctl.over_limit());
        assert!(!ctl.limit.changed(), "the plugin's CPU clock reached its limit: no change by the user");
        let p = ctl.snapshot();
        assert!(p.limit_reached);
        assert_eq!(p.notice, "time limit reached, waiting for the current step to finish (layer assignment, rip-up and reroute); press Accept to stop now and keep the best");
        ctl.stage(1, 1, "drawing the traces");
        assert_eq!(ctl.snapshot().limit_step, "layer assignment, rip-up and reroute", "the step that ran when the limit passed");
        ctl.request_cancel();
        assert!(!ctl.snapshot().limit_reached, "after Cancel the dialog says Cancel, not the limit");
        let none = RunControl::new();
        none.limit.init(0.0);
        none.limit.reach();
        assert!(none.over_limit(), "no limit: reach() sets one at the time spent");
    }

    #[test]
    fn the_soft_limit_names_the_steps_of_the_runs_still_computing() {
        // verify-m2 F6: not only the stage text the last run set
        let ctl = RunControl::new();
        ctl.limit.init(600.0);
        ctl.with_progress(|p| p.runs = 3);
        let (r1, r2, r3) = (ctl.for_run(1), ctl.for_run(2), ctl.for_run(3));
        r2.stage(1, 1, "layer assignment, rip-up and reroute");
        r3.stage(1, 1, "topological search");
        r1.stage(1, 1, "TopoR loop on the topology");
        r1.idle(); // run 1 waits at the draw gate
        ctl.limit.reach();
        let p = ctl.snapshot();
        assert_eq!(p.limit_step, "run 2: layer assignment, rip-up and reroute; run 3: topological search");
        assert_eq!(p.notice, "time limit reached, waiting for the current step to finish (run 2: layer assignment, rip-up and reroute; run 3: topological search); press Accept to stop now and keep the best");
        r3.idle();
        assert_eq!(ctl.snapshot().limit_step, "run 2: layer assignment, rip-up and reroute; run 3: topological search", "recorded once");
        assert!(ctl.snapshot().notice.contains("(run 2: layer assignment, rip-up and reroute)"), "the notice follows the runs still computing");
    }

    #[test]
    fn the_hard_limit_has_its_own_notice() {
        // verify-m2 F7a: the hard limit stops the step, it does not wait for it
        let ctl = RunControl::new();
        ctl.limit.init(600.0);
        ctl.limit.set_hard(true);
        ctl.stage(1, 1, "drawing the traces");
        ctl.limit.reach();
        assert_eq!(ctl.snapshot().notice, "time limit reached (hard): the current step stops now (drawing the traces)");
    }

    #[test]
    fn a_hardened_hard_limit_keeps_the_hard_notice() {
        // verify-m2d O3: in hard mode a caller's harden() (the plugin's CPU clock) is no "overrun cap":
        // the cap is a soft-mode feature, so the notice stays the hard mode's own line.
        let ctl = RunControl::new();
        ctl.limit.init(0.0);
        ctl.limit.set_hard(true);
        ctl.stage(1, 1, "drawing the traces");
        ctl.limit.reach();
        ctl.limit.harden();
        assert!(ctl.limit.cap_hit(), "harden() fired the cap flag");
        assert_eq!(ctl.snapshot().notice, "time limit reached (hard): the current step stops now (drawing the traces)");
    }

    #[test]
    fn the_cap_deadline_is_the_limit_plus_the_cap() {
        let ctl = RunControl::new();
        assert!(ctl.limit.cap_deadline().is_none(), "no limit");
        ctl.limit.init(100.0);
        assert!(ctl.limit.cap_deadline().is_none(), "no cap");
        ctl.limit.set_overrun_cap(20.0);
        let (d, c) = (ctl.limit.deadline().unwrap(), ctl.limit.cap_deadline().unwrap());
        assert_eq!(c.duration_since(d), std::time::Duration::from_secs(20));
    }

    #[test]
    fn the_overrun_cap_makes_the_soft_limit_hard() {
        // F3 `[run] timeout_overrun_s`: before the limit plus the cap the soft limit stops no
        // step; after it (or when the caller hardens it, the plugin's CPU clock) it acts as hard
        let ctl = RunControl::new();
        ctl.limit.init(1e-6);
        ctl.limit.set_overrun_cap(3600.0);
        std::thread::sleep(Duration::from_millis(2));
        assert!(ctl.over_limit() && !ctl.limit.is_hard() && !ctl.limit.cap_hit());
        assert!(!with_control_mode(&ctl, false, stop_requested), "soft: the limit stops no step");
        ctl.limit.set_overrun_cap(1e-6);
        assert!(ctl.limit.cap_hit() && ctl.limit.is_hard(), "limit + cap passed");
        assert!(with_control_mode(&ctl, false, stop_requested), "past the cap the soft limit stops the steps");
        ctl.limit.set_overrun_cap(0.0);
        assert!(ctl.limit.cap_hit(), "noted once: it stays hard");
        assert!(ctl.snapshot().notice.starts_with("time limit overrun cap reached ([run] timeout_overrun_s): the current step stops now"), "{}", ctl.snapshot().notice);
        let cpu = RunControl::new();
        cpu.limit.init(0.0);
        cpu.limit.reach();
        assert!(!cpu.limit.is_hard() && cpu.limit.overrun_cap_s().is_none());
        cpu.limit.harden();
        assert!(cpu.limit.is_hard() && cpu.limit.cap_hit(), "the caller's clock hardened it");
        assert!(with_control_mode(&cpu, false, stop_requested));
    }

    /// CH-14 (OP-6): the reads a report or the dialog's poll makes note nothing: past the limit, its
    /// grace, the drawing bound and the overrun cap, no read records a cut or a grace hit; only the
    /// stop test that acts does. A fired cap stays fired when the limit is raised after it.
    #[test]
    fn report_reads_leave_the_log_unchanged() {
        let ctl = RunControl::new();
        ctl.limit.init(0.01);
        ctl.limit.set_grace(0.0);
        ctl.limit.set_draw_grace(0.0);
        ctl.limit.set_overrun_cap(0.001);
        ctl.stage(1, 1, "TopoR loop on the topology");
        let t = Instant::now();
        std::thread::sleep(Duration::from_millis(30));
        for _ in 0..2 {
            assert!(ctl.limit.passed() && ctl.limit.cap_hit() && ctl.limit.is_hard() && ctl.limit.cuts());
            assert!(ctl.limit.grace_over() && ctl.limit.draw_grace_over(t));
            let p = ctl.snapshot();
            assert!(p.limit_reached && p.notice.starts_with("time limit overrun cap reached"), "{p:?}");
        }
        let l = &ctl.limit;
        assert!(!l.grace_hit() && !l.draw_grace_hit() && !l.cut_any() && !l.cut_in_wait() && l.cut_steps().is_empty(), "a read noted something");
        assert!(in_loop_scope(|| with_control_mode(&ctl, false, stop_requested)));
        assert!(l.cut_any() && l.cut_in_wait(), "the stop test that stopped the moves noted the cut");
        ctl.set_time_limit(3600.0);
        assert!(!l.passed() && l.cap_hit(), "a fired cap stays fired when the limit is raised");
    }

    #[test]
    fn huge_limits_saturate() {
        let t = TimeLimit::default();
        t.set(1e30);
        assert!(t.seconds().unwrap() > 1e9);
        assert!(!t.passed());
    }
    #[test]
    fn the_grace_ends_the_loop_step_only_after_limit_plus_grace_and_only_in_its_scope() {
        // limit_grace_s: read only inside the TopoR loop; 0 = the next check after the limit; none = never.
        let ctl = RunControl::new();
        ctl.limit.init(0.2);
        ctl.limit.set_grace(0.3);
        assert!(!ctl.limit.grace_over(), "before the limit");
        std::thread::sleep(Duration::from_millis(250));
        assert!(ctl.limit.passed() && !ctl.limit.grace_over(), "inside the grace");
        assert!(!in_loop_scope(|| with_control_mode(&ctl, false, stop_requested)), "inside the grace the loop runs on");
        std::thread::sleep(Duration::from_millis(300));
        assert!(ctl.limit.grace_over() && !ctl.limit.grace_hit(), "a read notes nothing (CH-14)");
        assert!(in_loop_scope(|| with_control_mode(&ctl, false, stop_requested)), "grace over: the loop's moves stop");
        assert!(ctl.limit.grace_hit(), "the stop test that stopped the moves noted it");
        assert!(!with_control_mode(&ctl, false, stop_requested), "outside the loop (initial routing, drawing) nothing stops");
        assert!(!stop_requested(), "outside any control nothing is installed");
        // the scope is restored, also on a panic
        let _ = std::panic::catch_unwind(|| in_loop_scope(|| panic!("boom")));
        assert!(!with_control_mode(&ctl, false, stop_requested));
    }

    #[test]
    fn grace_zero_stops_at_the_limit_and_no_grace_never() {
        let ctl = RunControl::new();
        ctl.limit.init(0.05);
        ctl.limit.set_grace(0.0);
        assert!(!ctl.limit.grace_over());
        std::thread::sleep(Duration::from_millis(80));
        assert!(ctl.limit.grace_over(), "0 = stop at the next check");
        let none = RunControl::new();
        none.limit.init(0.05);
        none.limit.set_grace(-1.0);
        std::thread::sleep(Duration::from_millis(80));
        assert!(none.limit.passed() && !none.limit.grace_over() && none.limit.grace_s().is_none(), "negative = unbounded");
        let free = RunControl::new();
        free.limit.init(0.0);
        free.limit.set_grace(0.0);
        assert!(!free.limit.grace_over(), "no limit: the grace never fires");
        assert!(!in_loop_scope(|| with_control_mode(&free, false, stop_requested)));
    }

    #[test]
    fn every_stage_of_the_core_has_a_soft_step() {
        // every `ctl.stage(..)` text literal of the topological core maps to a soft step
        let src = concat!(include_str!("topo/core.rs"), include_str!("topo/plan_phase.rs"), include_str!("topo/draw_phase.rs"), include_str!("topo/optimise.rs"));
        let mut n = 0;
        for (i, _) in src.match_indices(".stage(") {
            let line = &src[i..src[i..].find('\n').map_or(src.len(), |e| i + e)];
            let Some(q) = line.find('"') else { continue };
            let lit = &line[q + 1..];
            let lit = &lit[..lit.find('"').unwrap_or(lit.len())];
            if line.starts_with(".stage(\"") || lit.starts_with("after ") {
                continue; // the cut report's own stage(name, ..), not the progress
            }
            assert!(soft_step_of(lit).is_some(), "stage {lit:?} has no soft step (SOFT_STAGES)");
            n += 1;
        }
        assert!(n >= 8, "found {n} stage literals");
        assert_eq!(soft_step_of("projection of the board"), Some(SoftStep::Initial));
        assert_eq!(soft_step_of("TopoR loop on the topology"), Some(SoftStep::Loop));
        assert_eq!(soft_step_of("fuse and polish"), Some(SoftStep::Drawing));
        assert_eq!(soft_step_of("routing"), None);
        assert_eq!(soft_step_of(crate::topo::core::PLAN_READY_STAGE), Some(SoftStep::Initial));
    }

    #[test]
    fn the_wait_counts_the_whole_soft_step_not_one_stage() {
        let ctl = RunControl::new();
        ctl.limit.init(0.1);
        ctl.stage(1, 1, "plane stubs (pads of plane nets onto their pour)");
        ctl.stage(1, 1, "projection of the board");
        std::thread::sleep(Duration::from_millis(200)); // the limit falls in the projection
        ctl.stage(1, 1, "topological search");
        ctl.stage(1, 1, "layer assignment, rip-up and reroute");
        assert!(!ctl.limit.step_end_noted(), "the initial routing goes on: no wait noted yet");
        std::thread::sleep(Duration::from_millis(150));
        ctl.stage(1, 1, "TopoR loop on the topology"); // the initial routing ends here
        let w = ctl.limit.wait_s();
        assert!(ctl.limit.step_end_noted() && (0.24..5.0).contains(&w), "{w}");
        assert_eq!(ctl.snapshot().limit_step, "projection of the board");
        std::thread::sleep(Duration::from_millis(100));
        ctl.stage(1, 1, "drawing the traces"); // later steps began after the limit: no wait of theirs
        assert_eq!(ctl.limit.wait_s(), w);
    }

    #[test]
    fn a_limit_before_any_step_change_notes_nothing_and_a_change_before_the_limit_neither() {
        let ctl = RunControl::new();
        ctl.limit.init(0.15);
        ctl.stage(1, 1, "projection of the board");
        ctl.stage(1, 1, "TopoR loop on the topology"); // before the limit
        assert!(!ctl.limit.step_end_noted() && ctl.limit.wait_s() == 0.0);
    }

    #[test]
    fn the_loop_step_ends_where_the_loop_does() {
        let ctl = RunControl::new();
        ctl.limit.init(0.05);
        ctl.stage(1, 1, "TopoR loop on the topology");
        std::thread::sleep(Duration::from_millis(150));
        ctl.stage(1, 1, "picking the variant to draw"); // the loop returned
        let w = ctl.limit.wait_s();
        assert!((0.09..5.0).contains(&w), "{w}");
        std::thread::sleep(Duration::from_millis(150));
        ctl.stage(1, 1, "drawing the traces");
        assert_eq!(ctl.limit.wait_s(), w, "the pick and the drawing are one step");
    }

    #[test]
    fn a_run_of_many_continues_the_shared_projection_and_ends_its_step_when_idle() {
        let ctl = RunControl::new();
        ctl.with_progress(|p| p.runs = 2);
        ctl.limit.init(0.05);
        ctl.stage(1, 1, "projection of the board"); // shared by the runs
        std::thread::sleep(Duration::from_millis(100));
        let (r1, r2) = (ctl.for_run(1), ctl.for_run(2));
        r1.stage(1, 1, "topological search"); // part of run 1's initial routing
        r2.stage(1, 1, "topological search");
        assert!(!ctl.limit.step_end_noted());
        std::thread::sleep(Duration::from_millis(100));
        r1.idle(); // run 1 waits at the draw gate
        let w = ctl.limit.wait_s();
        assert!(ctl.limit.step_end_noted() && w > 0.14, "{w}");
        std::thread::sleep(Duration::from_millis(100));
        r2.stage(1, 1, "TopoR loop on the topology");
        assert!(ctl.limit.wait_s() > w + 0.08, "the longest run counts");
    }

    #[test]
    fn a_run_idle_at_the_limit_whose_drawing_begins_later_has_no_wait() {
        // runs 2: run 1 waits at the draw gate when the limit passes, run 2 is in its loop; run 1 then
        // draws (began after the limit): only run 2's loop step is a wait
        let ctl = RunControl::new();
        ctl.with_progress(|p| p.runs = 2);
        ctl.limit.init(0.05);
        let (r1, r2) = (ctl.for_run(1), ctl.for_run(2));
        r1.stage(1, 1, "TopoR loop on the topology");
        r2.stage(1, 1, "TopoR loop on the topology");
        r1.stage(1, 1, "picking the variant to draw");
        r1.idle(); // before the limit
        std::thread::sleep(Duration::from_millis(80));
        r2.stage(1, 1, "picking the variant to draw"); // run 2's loop ends after the limit
        let w = ctl.limit.wait_s();
        assert!(ctl.limit.step_end_noted() && w > 0.02, "{w}");
        r1.stage(1, 1, "drawing the traces"); // run 1 draws: began after the limit
        std::thread::sleep(Duration::from_millis(150));
        r1.idle();
        assert_eq!(ctl.limit.wait_s(), w, "a step that began after the limit is no wait");
    }

    #[test]
    fn a_cut_while_the_step_at_the_limit_runs_is_a_cut_of_that_step() {
        let ctl = RunControl::new();
        ctl.limit.init(0.02);
        ctl.stage(1, 1, "TopoR loop on the topology");
        std::thread::sleep(Duration::from_millis(50));
        ctl.limit.note_cut_in(CutStep::Plan);
        assert!(ctl.limit.cut_in_wait());
        let late = RunControl::new();
        late.limit.init(0.02);
        late.stage(1, 1, "TopoR loop on the topology");
        std::thread::sleep(Duration::from_millis(50));
        late.stage(1, 1, "drawing the traces");
        late.limit.note_cut_in(CutStep::Drawing); // a later step's cut (the cap fired in the drawing)
        assert!(!late.limit.cut_in_wait());
    }

    /// draw-bound (user 2026-12-02): the final drawing off the clock (`enter_drawing`) still bounds
    /// its optional passes, at the run's start + the limit + `drawing_grace_s`; no bound without a
    /// limit or with a negative grace.
    #[test]
    fn the_drawing_off_the_clock_bounds_its_optional_passes_at_start_plus_limit_plus_grace() {
        let ctl = RunControl::new();
        ctl.limit.init(0.05);
        ctl.limit.set_draw_grace(0.1);
        let t = Instant::now();
        ctl.limit.enter_drawing(); // the loop ended before the limit: the clock stops here
        assert!(ctl.limit.in_drawing() && ctl.limit.deadline().is_none());
        assert!(!ctl.limit.draw_grace_over(t), "inside start + limit + grace");
        std::thread::sleep(Duration::from_millis(100));
        assert!(!ctl.limit.draw_grace_over(t), "past the limit, not past limit + grace");
        std::thread::sleep(Duration::from_millis(80));
        assert!(ctl.limit.draw_grace_over(t) && !ctl.limit.draw_grace_hit(), "start + 0.05 + 0.1 s passed; a read notes nothing");
        for (limit, grace) in [(0.0, 0.0), (0.01, -1.0)] {
            let c = RunControl::new();
            c.limit.init(limit);
            c.limit.set_draw_grace(grace);
            c.limit.enter_drawing();
            std::thread::sleep(Duration::from_millis(20));
            assert!(!c.limit.draw_grace_over(t) && c.limit.draw_bound(t).is_none(), "limit {limit} grace {grace}: no bound");
        }
    }

    #[test]
    fn the_drawing_bound_counts_from_the_later_of_the_limit_and_the_drawing_start() {
        let ctl = RunControl::new();
        ctl.limit.init(0.05);
        ctl.limit.set_draw_grace(0.1);
        let early = Instant::now(); // the drawing began before the limit
        assert!(!ctl.limit.draw_grace_over(early), "before the limit");
        std::thread::sleep(Duration::from_millis(80));
        assert!(!ctl.limit.draw_grace_over(early), "inside the bound");
        let late = Instant::now(); // a drawing that begins after the limit gets the whole bound
        std::thread::sleep(Duration::from_millis(90));
        assert!(ctl.limit.draw_grace_over(early) && !ctl.limit.draw_grace_hit(), "limit + 0.1 s passed; a read notes nothing");
        assert!(!ctl.limit.draw_grace_over(late), "late start + 0.1 s not yet");
        std::thread::sleep(Duration::from_millis(40));
        assert!(ctl.limit.draw_grace_over(late));
        for neg in [-1.0, -5.0, f64::NAN] {
            let c = RunControl::new();
            c.limit.init(0.01);
            c.limit.set_draw_grace(neg);
            std::thread::sleep(Duration::from_millis(20));
            assert!(c.limit.draw_grace_s().is_none() && !c.limit.draw_grace_over(early) && !c.limit.draw_grace_hit(), "{neg}: no bound");
        }
        let free = RunControl::new();
        free.limit.init(0.0);
        free.limit.set_draw_grace(0.0);
        assert!(!free.limit.draw_grace_over(early), "no limit: no bound");
    }

    #[test]
    fn negative_graces_are_unbounded() {
        for neg in [-1.0, -5.0, -1e9] {
            let c = RunControl::new();
            c.limit.init(0.01);
            c.limit.set_grace(neg);
            std::thread::sleep(Duration::from_millis(20));
            assert!(c.limit.grace_s().is_none() && !c.limit.grace_over(), "{neg}");
        }
    }

    #[test]
    fn a_dropped_cycle_is_noted() {
        let ctl = RunControl::new();
        assert!(!ctl.limit.cycle_dropped());
        ctl.limit.note_cycle_dropped();
        assert!(ctl.limit.cycle_dropped());
    }

    /// pause-button: the run's clock stands still while paused (now, elapsed, the limit), the
    /// paused seconds add up over pauses, and pause / resume are idempotent.
    #[test]
    fn a_pause_freezes_the_run_clock_and_adds_up() {
        let ctl = RunControl::new();
        ctl.limit.init(600.0);
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(!ctl.limit.is_paused() && ctl.limit.paused_s() < 0.005);
        assert!(ctl.pause() && !ctl.pause(), "the second pause is a no-op");
        let (c0, n0, e0) = (ctl.limit.clock_ns(), ctl.limit.now(), ctl.limit.elapsed_s());
        assert!(c0 >= 25_000_000 && e0 >= 0.025, "the paused clock keeps the time run so far: {c0} ns");
        std::thread::sleep(std::time::Duration::from_millis(60));
        assert_eq!(ctl.limit.clock_ns(), c0);
        assert_eq!(ctl.limit.now(), n0);
        assert_eq!(ctl.limit.elapsed_s(), e0);
        assert!(ctl.limit.paused_s() >= 0.055, "{}", ctl.limit.paused_s());
        let p = ctl.snapshot();
        assert!(p.paused && p.paused_s >= 0.055);
        assert!(ctl.resume() && !ctl.resume(), "the second resume is a no-op");
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(ctl.limit.clock_ns() > c0, "the clock goes on after Resume");
        assert!(ctl.pause());
        std::thread::sleep(std::time::Duration::from_millis(40));
        assert!(ctl.resume());
        let ps = ctl.limit.paused_s();
        assert!((0.095..0.5).contains(&ps), "two pauses add up: {ps}");
        assert!((ctl.limit.wall_ns() - ctl.limit.clock_ns()) as f64 * 1e-9 >= 0.095);
        assert!(!ctl.snapshot().paused);
    }

    /// pause-button: a limit does not pass while paused; it passes on the run's clock after Resume.
    #[test]
    fn the_limit_does_not_pass_while_paused() {
        let ctl = RunControl::new();
        ctl.limit.init(0.05);
        assert!(ctl.pause());
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!ctl.limit.passed(), "the limit does not pass while paused"); // (limit_reached would wait at the gate)
        assert!(ctl.resume());
        std::thread::sleep(std::time::Duration::from_millis(80));
        assert!(ctl.limit.passed());
    }

    /// pause-button: the stop tests wait at the gate while paused (no spin) and go on at Resume; a
    /// stop request ends the pause (Accept and Cancel never wait for Resume).
    #[test]
    fn the_stop_tests_wait_while_paused_and_a_stop_ends_the_pause() {
        for stop in [0, 1] {
            let ctl = RunControl::new();
            ctl.limit.init(600.0);
            assert!(ctl.pause());
            let c2 = ctl.clone();
            let h = std::thread::spawn(move || {
                let t = std::time::Instant::now();
                let cancelled = c2.is_cancelled();
                (t.elapsed().as_secs_f64(), cancelled)
            });
            std::thread::sleep(std::time::Duration::from_millis(250));
            assert!(!h.is_finished(), "the stop test waits while paused");
            assert!(ctl.limit.holds() >= 1);
            if stop == 0 {
                assert!(ctl.resume());
            } else {
                ctl.request_stop(Some(false));
                assert!(!ctl.limit.is_paused(), "a stop request ends the pause");
            }
            let (waited, cancelled) = h.join().expect("thread");
            assert!((0.2..2.0).contains(&waited), "waited {waited}");
            assert_eq!(cancelled, stop == 1);
        }
    }

    /// pause-button: pause_point and the projection's cancel test wait at a lane's gate
    /// (`with_gate`), and do nothing without one.
    #[test]
    fn a_lane_gate_makes_the_cancel_test_a_pause_point() {
        assert!(!cancelled());
        pause_point();
        let ctl = RunControl::new();
        ctl.limit.init(600.0);
        assert!(ctl.pause());
        for which in ["cancelled", "pause_point"] {
            assert!(ctl.pause() || ctl.limit.is_paused());
            let g = Some(ctl.limit.clone());
            let h = std::thread::spawn(move || {
                with_gate(g, || {
                    let t = std::time::Instant::now();
                    let c = if which == "cancelled" { cancelled() } else { pause_point(); false };
                    (t.elapsed().as_secs_f64(), c)
                })
            });
            std::thread::sleep(std::time::Duration::from_millis(200));
            assert!(!h.is_finished(), "{which} waits at the lane's gate");
            assert!(ctl.resume());
            let (waited, c) = h.join().expect("thread");
            assert!(waited >= 0.15 && !c, "{which}: {waited} {c}");
        }
        assert!(gate().is_none(), "the gate is the lane's only");
    }

}
