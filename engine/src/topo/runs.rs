//! The runs of a route: the coordinator (`Coord`), one run's cycle (`Run`), its state and sketches, and `run_all`.
//! Moved out of `core.rs` unchanged (code-health CH-6); a child of `core`, so it sees core's private items.

use super::*;

/// One run of a best-of-N call, as [`route_topo`] needs it back.
pub(super) struct RunOut {
    /// The run (0-based).
    pub(super) k: usize,
    /// TW3: the rows of the four bests this run drew, each with the better of its drawn variants
    /// (pour-stitched, judged by the objective) and that variant's result.
    pub(super) rows_drawn: Vec<(Assigned, Criteria, RouteResult)>,
    pub(super) result: RouteResult,
    pub(super) crit: Criteria,
    /// Cancel or the time budget ended it before its routes were stable.
    pub(super) time_hit: bool,
    /// The run ended BECAUSE its routes were stable (the loop's or the run's stop at stable), not
    /// because it reached the cycle cap with stable recorded (a dialog run goes on past stable).
    pub(super) stable_stop: bool,
    /// TW3 D2: its TopoR loop ended at the re-lay budget (`[optimize] loop_relays`).
    pub(super) relay_stop: bool,
    /// time-limit-fix: its TopoR loop ended at the loop's own time share
    /// (`[optimize] loop_time_share`) before the time limit passed, and nothing cut it after.
    pub(super) share_stop: bool,
    /// The cycles of its TopoR loop (0 without one), and when the loop ended (s on the limit's clock).
    pub(super) loop_cycles: usize,
    pub(super) loop_end_s: f64,
    /// The time limit, acting as hard, cut the one drawing of its TopoR loop pick (the traces or
    /// the pour stitching): its board is drawn only in part, whatever ended the
    /// loop (verify-sl3 F1: an OK at Routes stable then a hard limit in the drawing).
    pub(super) draw_cut: bool,
    /// Its routes were stable (at some cycle), however the run ended.
    pub(super) stable: bool,
    /// Its summary for the report, and its cycle by cycle line.
    pub(super) line: String,
    pub(super) cycles_line: String,
    /// CO-2: its variant table's report line (in `result.warnings`), for a role pick's row.
    pub(super) table_line: String,
}

/// The coordinator of the runs of one call: the progress fields of M-B0 over all runs.
pub(super) struct Coord<'a> {
    pub(super) ctl: &'a RunControl,
    pub(super) obj: Objective,
    pub(super) st: std::sync::Mutex<Vec<RunState>>,
    /// cancel-fix: criteria of the call's best pick so far ([`Coord::publish`]) and whether it is
    /// of a complete cycle (not cut short).
    pub(super) snap: std::sync::Mutex<Option<(Criteria, bool)>>,
    /// M2: which runs draw their TopoR loop pick ([`DrawGate`]).
    pub(super) gate: DrawGate,
    /// cancel-fix: after Cancel / OK the cut-short cycles of the runs are stitched and judged one at
    /// a time, and only one that beats the cut-short cycles judged before it (their criteria before
    /// the stitching, held here) while no complete result is published ([`Coord::worth_judging`]):
    /// on qmtech four runs stitched their cut-short cycles side by side (1.5-2 s each).
    pub(super) judge: std::sync::Mutex<Option<Criteria>>,
}

/// TW3: a run's door to the shared table ([`Shared`](super::super::optimise::Shared)): its index, its
/// pre-loop key, and the compute slot it gives back while it waits at a sync point.
pub(super) struct Port<'g> {
    pub(super) table: &'g super::super::table::SharedTable<LoopVar>,
    pub(super) k: usize,
    pub(super) compat: u64,
    pub(super) slots: &'g Slots,
    /// sync-wait: the per-cycle log line ([`super::super::optimise::Shared::cycle_done`]).
    pub(super) note: &'g dyn Fn(&super::super::optimise::CycleNote),
}

/// TW3 (condition 1 of the lead): who draws which of the four bests' distinct rows. `rows` =
/// (origin run, pre-loop key) per row in the role order; only the first `quota` rows are drawn
/// (`[drawing] candidates`; 1 after Cancel / OK). A row goes to its origin run when that run has
/// the same pre-loop state (`compat`: run -> key of the runs that reached the gate) and no row yet,
/// else to the compatible run with the fewest rows so far (lowest run first), so the drawings run
/// in parallel where runs are free (a restored row draws the same copper on any run,
/// tests/topo_tw3_drawonly.rs); `None` = no compatible run (undrawable). Result: one entry per
/// drawn row (`quota` or fewer). O(rows x runs).
pub(super) fn assign_runs(rows: &[(usize, u64)], compat: &BTreeMap<usize, u64>, quota: usize) -> Vec<Option<usize>> {
    let mut load: BTreeMap<usize, usize> = BTreeMap::new();
    let mut who = Vec::new();
    for &(origin, key) in rows.iter().take(quota) {
        let cands: Vec<usize> = compat.iter().filter(|(_, &k)| k == key).map(|(&r, _)| r).collect();
        let free = |r: &usize| load.get(r).copied().unwrap_or(0);
        let w = if cands.contains(&origin) && free(&origin) == 0 { Some(origin) } else { cands.iter().copied().min_by_key(|r| (free(r), *r)) };
        if let Some(r) = w {
            *load.entry(r).or_default() += 1;
        }
        who.push(w);
    }
    who
}

impl super::super::optimise::Shared<LoopVar> for Port<'_> {
    fn offer(&self, cycle: usize, label: String, gen: usize, crit: Criteria, var: LoopVar, fp: u64, check: u8) {
        let row = super::super::table::Row { var: std::sync::Arc::new(var), run: self.k, cycle, gen, fp, compat: self.compat };
        self.table.offer(self.k, cycle, label, crit, row, check);
    }
    fn sync(&self, cycle: usize, stop: &mut dyn FnMut() -> bool) -> Option<super::super::table::View<LoopVar>> {
        // the wait gives the slot back; it goes on at its place in the fair order (cycles finished)
        self.table.sync(self.k, cycle, stop, &|| self.slots.release(), &|| self.slots.acquire_as(1, cycle.saturating_sub(1), self.k))
    }
    fn cycle_done(&self, note: &super::super::optimise::CycleNote) {
        (self.note)(note);
    }
    fn end(&self) {
        self.table.end(self.k);
    }
    fn me(&self) -> (usize, u64) {
        (self.k, self.compat)
    }
}

#[derive(Clone, Default)]
pub(super) struct RunState {
    /// cancel-fix: the run has begun its first cycle ([`Coord::claim_first`]).
    pub(super) started: bool,
    pub(super) cycle: usize,
    pub(super) stable: bool,
    pub(super) done: bool,
    /// Best so far: criteria, routed, total and the round (cycle) it came from.
    pub(super) best: Option<RunBest>,
    /// The TopoR loop's pick so far, predicted (the plan's measure, nothing drawn; reported live
    /// per loop cycle, [`LiveLoop`]): *Best so far* while no run has drawn its pick (draw once:
    /// the drawing waits for every loop), so "Routes stable" has a pick to keep.
    pub(super) predicted: Option<RunBest>,
}

/// The TopoR loop's live report to the progress after its initial plan and every cycle
/// ([`route_round`] -> [`Coord::report`]): its pick's predicted criteria, the connections in the
/// plan (every one is drawn, M-B1 never drop) of all, and whether it recorded stable.
#[derive(Clone, Copy, Debug)]
pub(super) struct LiveLoop {
    pub(super) pick: Criteria,
    pub(super) planned: usize,
    pub(super) total: usize,
    pub(super) stable: bool,
}

/// The pick of a run's variant table so far ([`RunState::best`]).
#[derive(Clone, Copy, Debug)]
pub(super) struct RunBest {
    pub(super) crit: Criteria,
    pub(super) routed: usize,
    pub(super) total: usize,
    pub(super) cycle: usize,
}

/// A round as the variant table judged it: its drawn variant, with the pour stitching counted.
#[derive(Clone, Copy, Debug)]
pub(super) struct Judged {
    pub(super) crit: Criteria,
    pub(super) routed: usize,
    pub(super) total: usize,
}

/// How a round ended for the score display and the per-round log line ([`Coord::ended`]).
pub(super) enum RoundEnd<'s> {
    Judged(Judged),
    /// Not judged, why (cut short, Cancel / OK came first, ...).
    NotJudged(&'s str),
}

impl<'a> Coord<'a> {
    pub(super) fn new(ctl: &'a RunControl, n: usize, obj: Objective, candidates: usize) -> Coord<'a> {
        Coord { ctl, obj, st: std::sync::Mutex::new(vec![RunState::default(); n]), snap: std::sync::Mutex::new(None), gate: DrawGate::new(n, candidates, crate::route::route_threads()), judge: std::sync::Mutex::new(None) }
    }

    /// TW3: the call's one variant table (`[optimize] loop = "topor"`). O(1).
    pub(super) fn with_table(mut self, table: super::super::table::SharedTable<LoopVar>) -> Coord<'a> {
        self.gate.table = Some(std::sync::Arc::new(table));
        self
    }

    /// cancel-fix: note a run's pick with criteria `crit` (`complete`: of a cycle not cut short)
    /// as the call's best so far when nothing was noted yet or it beats the one noted (a complete
    /// one beats one cut short). After Cancel / OK the other runs read only whether there is one
    /// ([`Coord::has_result`]) and the TopoR loops whether a complete one is there. O(1).
    pub(super) fn publish(&self, crit: Criteria, complete: bool) {
        let Ok(mut s) = self.snap.lock() else { return };
        if let Some((c, done)) = s.as_ref() {
            if (*done && !complete) || (*done == complete && !self.obj.better(&crit, c)) {
                return;
            }
        }
        *s = Some((crit, complete));
    }

    /// cancel-fix: may run `k` begin its first cycle? Not after Cancel / the time limit (`stopping`)
    /// when another run has begun one already: that run's result is what the call returns, and a
    /// first cycle cannot be cut short as cheaply as later ones (it is offered even when
    /// interrupted, and its stitching runs). Marks `k` as begun when it may. O(runs) under the lock.
    pub(super) fn claim_first(&self, k: usize, stopping: bool) -> bool {
        let Ok(mut s) = self.st.lock() else { return true };
        if stopping && s.iter().enumerate().any(|(j, r)| j != k && r.started) {
            return false;
        }
        s[k].started = true;
        true
    }

    /// cancel-fix: some run has published a result ([`Coord::publish`]); `complete`: one of a
    /// cycle not cut short. O(1).
    /// cancel-fix: is a cut-short cycle with criteria `crit` (before its stitching) worth stitching
    /// and judging after Cancel / OK? Not when a complete result is published, nor when a cut-short
    /// cycle judged before (`judged`: its criteria before the stitching) is at least as good. O(1).
    pub(super) fn worth_judging(&self, crit: &Criteria, judged: &Option<Criteria>) -> bool {
        let complete = self.snap.lock().is_ok_and(|s| s.as_ref().is_some_and(|(_, done)| *done));
        !complete && judged.as_ref().is_none_or(|j| self.obj.better(crit, j))
    }

    pub(super) fn has_result(&self, complete: bool) -> bool {
        self.snap.lock().is_ok_and(|s| s.as_ref().is_some_and(|(_, done)| *done || !complete))
    }

    /// Run `k` starts cycle `cycle` with fluctuation `width`.
    pub(super) fn begin(&self, k: usize, cycle: usize, width: f64) {
        let Ok(mut s) = self.st.lock() else { return };
        s[k].cycle = cycle;
        let round = s.iter().map(|r| r.cycle).max().unwrap_or(cycle) as u32;
        self.ctl.with_progress(|p| {
            p.round = round;
            p.width = width;
        });
    }

    /// The run whose pick is the call's best now: the best by the objective over the runs' picks,
    /// ties to the lower run (what [`route_topo`] picks at the end). O(runs).
    pub(super) fn best_of(&self, s: &[RunState]) -> Option<usize> {
        self.best_by(s, |r| r.best.as_ref())
    }

    /// [`Coord::best_of`] over the picks `pick` gives (the drawn ones, or the predicted ones). O(runs).
    pub(super) fn best_by(&self, s: &[RunState], pick: impl Fn(&RunState) -> Option<&RunBest>) -> Option<usize> {
        let mut bi: Option<(usize, &RunBest)> = None;
        for (i, r) in s.iter().enumerate() {
            if let Some(b) = pick(r) {
                if bi.is_none_or(|(_, c)| self.obj.better(&b.crit, &c.crit)) {
                    bi = Some((i, b));
                }
            }
        }
        bi.map(|(i, _)| i)
    }

    /// *Best so far* as the progress shows it: the best drawn pick, else (draw once: no run has
    /// drawn yet) the best of the TopoR loops' predicted picks. O(runs).
    pub(super) fn shown_best(&self, s: &[RunState]) -> Option<(usize, RunBest)> {
        self.best_of(s).map(|i| (i, s[i].best.expect("best"))).or_else(|| self.best_by(s, |r| r.predicted.as_ref()).map(|i| (i, s[i].predicted.expect("predicted"))))
    }

    /// "Routes stable" ([`Progress::stable`], the dialog's Cancel turns into OK): every run stable
    /// or done, one of them stable, and a pick to keep (*Best so far* not empty, user 2026-11-17).
    /// Monotone: none of its terms goes back. O(runs).
    pub(super) fn shows_stable(&self, s: &[RunState]) -> bool {
        s.iter().any(|r| r.stable) && s.iter().all(|r| r.stable || r.done) && self.shown_best(s).is_some()
    }

    /// Run `k` ended a cycle (or the run, `done`); publish the M-B0 progress over all runs.
    pub(super) fn report(&self, k: usize, upd: impl FnOnce(&mut RunState)) {
        self.ended(k, upd, None);
    }

    /// [`Coord::report`], and for `round = Some((cycle, end))` run `k`'s round `cycle` ended: its
    /// score against the best goes to the progress (`last_*`) and its line to the round log
    /// ([`Progress::push_round_line`]). One lock for both, so the best it is compared with is the
    /// best before and after this very round. O(runs) + the line.
    pub(super) fn ended(&self, k: usize, upd: impl FnOnce(&mut RunState), round: Option<(usize, RoundEnd)>) {
        let Ok(mut s) = self.st.lock() else { return };
        let before = self.best_of(&s).map(|i| (i, s[i].best.expect("best")));
        let was_stable = s[k].stable;
        upd(&mut s[k]);
        // A run's stable never goes back (the dialog's contract, ui_wx set_stable): the TopoR loop
        // reports it live, and the round's end after the drawing must not clear it before the
        // run's own end report, or an OK in between would not be "OK at Routes stable".
        s[k].stable |= was_stable;
        let n = s.len();
        let stable_n = s.iter().filter(|r| r.stable).count();
        let shows_stable = self.shows_stable(&s);
        let shown = self.shown_best(&s);
        let bi = self.best_of(&s).map(|i| (i, s[i].best.expect("best")));
        let at = |i: usize, cycle: usize| format!("run {}, round {cycle}", i + 1);
        // The round against the best: (verdict, decider and delta, the best compared with).
        let round = round.map(|(cycle, end)| match end {
            RoundEnd::NotJudged(why) => (cycle, None, format!("{}: not judged ({why})", at(k, cycle))),
            RoundEnd::Judged(j) => {
                let is_best = bi.is_some_and(|(i, b)| i == k && b.cycle == cycle);
                let reference = if is_best { before } else { bi };
                let dec = reference.and_then(|(_, b)| self.obj.decider(&j.crit, &b.crit));
                let vs = if is_best && reference.is_some() && dec.is_none() {
                    "tie"
                } else if is_best {
                    "new best"
                } else if dec.is_none() {
                    "same"
                } else if dec.is_some_and(|(_, d)| d < 0.0) {
                    "better"
                } else {
                    "worse"
                };
                let c = &j.crit;
                let against = match (reference, dec) {
                    (None, _) => "new best (the first result)".to_string(),
                    (Some((i, b)), None) if is_best => format!("the best now: the same score as {}, and ties go to the lower run", at(i, b.cycle)),
                    (Some((i, b)), None) => format!("same score as the best ({}): the earlier one stays", at(i, b.cycle)),
                    (Some((i, b)), Some(d)) if is_best => format!("new best: {} against {}", round_delta(d), at(i, b.cycle)),
                    (Some((i, b)), Some(d)) if vs == "better" => format!("better than the best ({}): {}, but the variant table did not keep it", at(i, b.cycle), round_delta(d)),
                    (Some((i, b)), Some(d)) => format!("worse than the best ({}): {}", at(i, b.cycle), round_delta(d)),
                };
                let line = format!(
                    "{}: errors {}, open {}, vias {}, length {:.3} m, shrinkages {}; rule violations {}{}, routed {} of {}: {against}",
                    at(k, cycle),
                    c.errors,
                    c.open,
                    c.vias,
                    c.length_mm / 1000.0,
                    c.shrinkages,
                    c.violations,
                    if c.shorts > 0 { format!(" ({} connections with a short)", c.shorts) } else { String::new() },
                    j.routed,
                    j.total,
                );
                let dk = match (dec, reference) {
                    (Some(("errors", _)), Some((_, b))) => super::super::archive::decider_kind(&j.crit, &b.crit).unwrap_or(""),
                    _ => "",
                };
                (cycle, Some((j, vs, dec, dk)), line)
            }
        });
        self.ctl.with_progress(|p| {
            p.runs = n as u32;
            p.runs_stable = stable_n as u32;
            p.runs_done = s.iter().filter(|r| r.done).count() as u32;
            p.stable = shows_stable;
            if let Some((i, b)) = shown {
                p.best_routed = b.routed;
                p.best_total = b.total;
                p.best_length_mm = b.crit.length_mm;
                p.best_vias = b.crit.vias;
                p.best_run = i as u32 + 1;
                p.best_violations = b.crit.violations;
                p.best_errors = b.crit.errors;
                p.best_open = b.crit.open;
                p.best_shrinkages = b.crit.shrinkages;
                p.best_score = b.crit.score_row(&self.obj);
                p.best_round = b.cycle as u32;
                // last-preview: drawn (a run's drawn pick) or predicted (a TopoR loop's pick)
                p.best_kind = if self.best_of(&s).is_some() { "copper" } else { "plan" }.into();
            }
            if let Some((cycle, judged, line)) = round {
                if let Some((j, vs, dec, dk)) = judged {
                    p.last_run = k as u32 + 1;
                    p.last_round = cycle as u32;
                    p.last_errors = j.crit.errors;
                    p.last_open = j.crit.open;
                    p.last_violations = j.crit.violations;
                    p.last_vias = j.crit.vias;
                    p.last_length_mm = j.crit.length_mm;
                    p.last_shrinkages = j.crit.shrinkages;
                    p.last_score = j.crit.score_row(&self.obj);
                    p.last_routed = j.routed;
                    p.last_vs_best = vs.to_string();
                    p.last_decider = dec.map_or(String::new(), |d| d.0.to_string());
                    p.last_delta = dec.map_or(0.0, |d| d.1);
                    p.last_decider_kind = dk.to_string();
                    p.last_at_s = self.ctl.since_start_s();
                }
                p.push_round_line(line);
            }
        });
    }
}

/// last-preview: what a run's loop remembers for the progress dialog's sketches: its pick at the
/// last cycle's end (a change = its new best; [`Space::after_cycle`]).
#[derive(Default)]
pub(super) struct SketchBook {
    pub(super) pick: Option<Criteria>,
}

/// last-preview: the judged variant's criteria, copper and violation places.
pub(super) type JudgedSketch = (Criteria, Vec<Item>, Vec<[i64; 2]>);

/// last-preview: a sketch of `items` with `crit`'s numbers. O(1) + the move.
pub(super) fn sketch_of(run: u32, cycle: usize, kind: &str, crit: &Criteria, items: Vec<Item>, errors_at: Vec<[i64; 2]>) -> crate::control::Sketch {
    crate::control::Sketch { run, cycle: cycle as u32, kind: kind.into(), errors: crit.errors, open: crit.open, violations: crit.violations, vias: crit.vias, length_mm: crit.length_mm, items, errors_at, ..Default::default() }
}

/// last-preview: the places of a drawn result's rule violations (the dialog's yellow dots); the
/// positions the drawing already reported, nothing computed. O(violations).
pub(super) fn errors_at_of(r: &RouteResult) -> Vec<[i64; 2]> {
    places_of(&r.violations)
}

pub(super) fn places_of(v: &[crate::route::ViolationReport]) -> Vec<[i64; 2]> {
    v.iter().map(|v| v.at).collect()
}

/// last-preview: loop cycle `cycle` of run `run` (1-based) ended at `at` s with its own state's
/// predicted criteria `c` (the Last round row while the loop runs). O(1).
pub(super) fn note_loop_cycle(p: &mut crate::control::Progress, run: u32, cycle: usize, restarts: usize, at: f64, c: &Criteria, obj: &Objective) {
    if cycle > 0 {
        p.cycles_total += 1;
    }
    p.loop_restarts = restarts as u32;
    p.loop_run = run;
    p.loop_cycle = cycle as u32;
    p.loop_at_s = at;
    p.loop_errors = c.errors;
    p.loop_open = c.open;
    p.loop_violations = c.violations;
    p.loop_vias = c.vias;
    p.loop_length_mm = c.length_mm;
    p.loop_shrinkages = c.shrinkages;
    p.loop_score = c.score_row(obj);
}

/// last-preview: run `run`'s own pick changed (the Last run row): it came from cycle `cycle`,
/// `kind` "plan" (predicted) or "copper" (drawn). O(1).
pub(super) fn note_run_pick(p: &mut crate::control::Progress, run: u32, cycle: usize, at: f64, kind: &str, c: &Criteria, obj: &Objective) {
    let k = (run as usize).saturating_sub(1);
    if p.pick_cycles.len() <= k {
        p.pick_cycles.resize(k + 1, 0);
    }
    p.pick_cycles[k] = cycle as u32;
    p.runbest_run = run;
    p.runbest_cycle = cycle as u32;
    p.runbest_at_s = at;
    p.runbest_kind = kind.into();
    p.runbest_errors = c.errors;
    p.runbest_open = c.open;
    p.runbest_violations = c.violations;
    p.runbest_vias = c.vias;
    p.runbest_length_mm = c.length_mm;
    p.runbest_shrinkages = c.shrinkages;
    p.runbest_score = c.score_row(obj);
}

/// Seed of run `k` of a best-of-N call: run 0 keeps the configured seed.
pub(super) fn run_seed(seed: u64, k: usize) -> u64 {
    if k == 0 {
        seed
    } else {
        seed.wrapping_add(0x9E37_79B9_7F4A_7C15u64.wrapping_mul(k as u64)).rotate_left(17) ^ 0xD1B5_4A32_D192_ED03
    }
}

/// A drawn result in a run's variant table, with the round (cycle) it came from.
#[derive(Clone, Debug)]
pub(super) struct Drawn {
    pub(super) cycle: usize,
    pub(super) result: RouteResult,
}

/// One run of a best-of-N call while it iterates: its archive, schedule, stable meter, drawing
/// feedback and negotiation memory. A cycle ([`Run::step`]) depends only on this state, so the
/// run's result does not depend on how the cycles of the runs are interleaved on the threads.
pub(super) struct Run {
    pub(super) k: usize,
    pub(super) seed: u64,
    pub(super) arch: Archive<Drawn>,
    pub(super) notes: Vec<String>,
    pub(super) time_hit: bool,
    pub(super) stable_stop: bool,
    pub(super) relay_stop: bool,
    /// time-limit-fix: see [`RunOut::share_stop`], [`RunOut::loop_cycles`], [`RunOut::loop_end_s`].
    pub(super) share_stop: bool,
    pub(super) loop_cycles: usize,
    pub(super) loop_end_s: f64,
    pub(super) draw_cut: bool,
    pub(super) stable_at: Option<usize>,
    pub(super) first: Option<usize>,
    pub(super) cycles: usize,
    /// Router time of its cycles (s).
    pub(super) busy_s: f64,
    pub(super) done: bool,
    /// TW3: rows of the four bests this run still draws (draw-only rounds) and the ones it drew.
    pub(super) queue: Vec<Assigned>,
    pub(super) rows_drawn: Vec<(Assigned, Criteria, RouteResult)>,
    /// last-preview: the run's drawn pick after its last judged round (a change = its new best).
    pub(super) drawn_pick: Option<Criteria>,
    /// TW3-R5: the loop's own counters line of this run's first round ("TopoR loop judge"). A
    /// draw-only round runs no loop, so its result would carry empty counts;
    /// its drawn rows take these lines (the counts of this run's loop) instead.
    pub(super) loop_lines: Vec<String>,
}

impl Run {
    pub(super) fn new(opts: &Options, k: usize) -> Run {
        Run {
            k,
            seed: run_seed(opts.seed, k),
            arch: Archive::new(opts.variants),
            notes: Vec::new(),
            time_hit: false,
            stable_stop: false,
            relay_stop: false,
            share_stop: false,
            loop_cycles: 0,
            loop_end_s: 0.0,
            draw_cut: false,
            stable_at: None,
            first: None,
            cycles: 0,
            busy_s: 0.0,
            done: false,
            queue: Vec::new(),
            rows_drawn: Vec::new(),
            drawn_pick: None,
            loop_lines: Vec::new(),
        }
    }

    /// One round of the run: cycle 1 = the initial routing, the TopoR loop and the drawing of its
    /// pick; a later cycle draws one more row of the four bests (TW3 draw-only round). Sets `done`
    /// when the run ends.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn step(&mut self, model: &BoardModel, opts: &Options, ctl: &RunControl, coord: &Coord, stubs: &PlaneStubs, fx: &Fixed) {
        let t = Instant::now();
        let obj = coord.obj;
        let cycle = self.cycles + 1;
        // M2.TL: past the limit no new step begins (soft: the one running finished; hard: it was cut).
        let over_budget = ctl.limit_reached();
        // M2: a TopoR-loop run offers its pick or withdraws exactly once ([`DrawGate`]); the guard
        // withdraws it on every way out, also a panic.
        let _gate = GateGuard(&coord.gate, self.k);
        // TW3: a row of the four bests still to draw (draw-only round); Cancel / OK or the limit
        // end the run instead (the rows drawn so far stay).
        let draw_row = if cycle > 1 && !self.queue.is_empty() && !(ctl.is_cancelled() || over_budget) { Some(self.queue.remove(0)) } else { None };
        if cycle > 1 && draw_row.is_none() {
            // TW3: the rows not drawn (Cancel / OK, the limit) stay undrawn; the run's flags stay.
            self.queue.clear();
            self.done = true;
            return;
        }
        if cycle == 1 && !coord.claim_first(self.k, ctl.is_cancelled() || over_budget) {
            // Cancel / the time limit before this run began, while another run routes: no result of its own.
            self.notes.push("not begun: Accept or the time limit came before it began".into());
            self.time_hit = true;
            self.done = true;
            return;
        }
        // The first cycle of the first run routes with the plain weights (the reference).
        let reference = self.k == 0 && cycle == 1;
        let width = if reference { 0.0 } else { opts.fluctuation.max(0.0) };
        coord.begin(self.k, cycle, width);
        let mut o2 = opts.clone();
        if !opts.cut_report.is_empty() {
            o2.cut_report = format!("{}/run{}", opts.cut_report, self.k + 1);
        }
        o2.seed = self.seed;
        o2.fluctuation = width;
        // 5.1 the TopoR loop: one cycle per run: the initial routing once, the TopoR loop on the
        // topology, the picked variant drawn once. M2 (6.1): nothing of the drawing feeds back
        // into the plan (the plan is decided on the topology, the drawing only realises it;
        // Polubasov 2010, introduction).
        let k = self.k;
        // The TopoR loop's live report: its predicted pick is Best so far until a pick is drawn,
        // and its stable shows at once ("Report stable live", user 2026-11-17).
        let live = |l: &LiveLoop| {
            coord.report(k, |r| {
                r.predicted = Some(RunBest { crit: l.pick, routed: l.planned, total: l.total, cycle });
                r.stable |= l.stable;
            })
        };
        let mut ro = route_round(model, &o2, ctl, cycle, stubs, fx, opts.fluctuation, (self.k, &coord.gate, &obj, &live), draw_row.as_ref());
        let drew = ro.drew.take();
        if cycle == 1 {
            // TW3-R5: the counters of this run's loop (taken before any early return below).
            self.loop_lines = ro.loop_counts.clone();
        }
        self.queue.extend(std::mem::take(&mut ro.extra));
        self.cycles = cycle;
        let interrupted = ro.result.timed_out;
        let loop_end = ro.lp;
        let routed = ro.result.routed;
        let (mut cyc_err, mut cyc_viol) = (ro.crit.errors, ro.crit.violations);
        let total = ro.result.connections_total;
        self.first.get_or_insert(routed);
        // An interrupted cycle is offered only when nothing else is there: what OK returns is the
        // best of the cycles that finished.
        // cancel-fix: after Cancel / OK a cycle is not stitched and judged any more when there is a
        // result already (this run's, or another run's): what OK / Cancel returns is the best of the
        // cycles that finished before; the stitching of a big board takes seconds.
        let judged_elsewhere = if interrupted { !self.arch.items.is_empty() || coord.has_result(false) } else { coord.has_result(true) };
        if ro.skipped.is_some() || ro.nothing.is_some() || ctl.is_cancelled() && judged_elsewhere {
            let why = if ro.skipped.is_some() {
                "its TopoR loop pick not drawn: another run's is"
            } else if ro.nothing.is_some() {
                "nothing kept to draw: Accept came before its initial routing ended"
            } else {
                "Accept came first"
            };
            self.notes.push(match (&ro.skipped, &ro.nothing) {
                (Some(w), _) => format!("{cycle}: its TopoR loop pick not drawn (another run's is: {w})"),
                (_, Some(w)) => format!("{cycle}: nothing kept to draw ({w})"),
                _ => format!("{cycle}: not judged (Accept came first)"),
            });
            if !self.queue.is_empty() && ro.skipped.is_some() {
                // TW3: its rows follow in draw-only rounds (the draw_test_drawonly test hook)
                if let Some(e) = loop_end {
                    self.apply_loop_end(e, cycle, interrupted);
                }
                self.busy_s += t.elapsed().as_secs_f64();
                return;
            }
            if let Some(e) = loop_end.filter(|_| ro.skipped.is_some()) {
                // A run whose pick another run draws still ended its loop: stable or cut by the limit.
                // (Its stable_stop / relay_stop are never read: it offered nothing, so `finish` has
                // no pick for it.)
                self.apply_loop_end(e, cycle, interrupted);
                coord.report(self.k, |r| r.stable = e.stable);
            }
            self.time_hit = self.stable_at.is_none();
            self.done = true;
            self.busy_s += t.elapsed().as_secs_f64();
            coord.ended(self.k, |r| r.done = true, Some((cycle, RoundEnd::NotJudged(why))));
            return;
        }
        // cancel-fix: after Cancel / OK the cut-short cycles of the runs are stitched one at a time
        // (the lock is held up to publish), only one that beats those judged before it, and only
        // as routed (not also its "as drawn" variant: each stitching takes seconds on a big board).
        let cancel_cut = interrupted && ctl.is_cancelled() && self.arch.items.is_empty();
        let _judging = if cancel_cut {
            let mut g = coord.judge.lock().ok();
            if !g.as_ref().is_none_or(|j| coord.worth_judging(&ro.crit, j)) {
                self.notes.push(format!("{cycle}: cut short by Accept and not better than the cycle another run judged: not judged"));
                self.time_hit = self.stable_at.is_none();
                self.done = true;
                self.busy_s += t.elapsed().as_secs_f64();
                coord.ended(self.k, |r| r.done = true, Some((cycle, RoundEnd::NotJudged("cut short by Accept, not better than a round another run judged"))));
                return;
            }
            if let Some(j) = g.as_mut() {
                **j = Some(ro.crit);
            }
            g
        } else {
            None
        };
        // The round's score: the better of the variants it offered (`None`: none offered).
        let mut judged: Option<Judged> = None;
        let mut note_judged = |crit: Criteria, routed: usize| {
            if judged.is_none_or(|j| obj.better(&crit, &j.crit)) {
                judged = Some(Judged { crit, routed, total });
            }
        };
        // last-preview: the copper of the variant the round is judged by (only while the caller
        // shows sketches: the last round's sketch).
        // The same choice as `note_judged`: the better of the variants by the objective.
        let judged_items: std::cell::RefCell<Option<JudgedSketch>> = std::cell::RefCell::new(None);
        let keep_items = |c: &Criteria, r: &RouteResult| {
            let mut ji = judged_items.borrow_mut();
            if ctl.sketches.enabled() && ji.as_ref().is_none_or(|(b, _, _)| obj.better(c, b)) {
                *ji = Some((*c, r.items.clone(), errors_at_of(r)));
            }
        };
        // The limit cut this cycle's pour stitching (set below; verify-sl3 F1).
        let mut cycle_stitch_cut = false;
        if !interrupted || self.arch.items.is_empty() {
            // Pour stitching (D4) on each variant before it is judged: a pour piece the copper cut
            // off that no stitch joins back is an open connection in KiCad's DRC, so it counts as an
            // error of the variant (else the pick prefers short copper that islands a pour).
            // M2.TL soft limit: the stitching belongs to the drawing of this variant and finishes
            // (Cancel still ends it); `hard` (or the soft limit past its overrun cap, F3, read
            // live): a limit that passes while the drawing or the stitching runs cuts it. A limit
            // that acted as hard before the drawing began does not cut it: the plan that exists is
            // drawn in full (user 2026-11-13, one path for `hard` and the cap). The decision is
            // the drawing's (verify-m2c 5): after a drawing the limit cut, the stitching is cut too
            // (before, it re-decided at its own start and so ran in full).
            let exempt = ro.draw_exempt;
            // Whether the limit cut a stitching of this cycle (verify-sl3 F1: the result is then
            // drawn only in part, never "stable", and the stitching did not run to its end).
            let stitch_cut = std::cell::Cell::new(false);
            let cut = || {
                let c = !exempt && ctl.limit.cuts() && ctl.limit.note_cut_in(CutStep::Stitching);
                if c {
                    stitch_cut.set(true);
                }
                c
            };
            // The same test without noting a cut (the stitching may have ended before it): whether
            // a variant counts as cut short below; only the stitching's own stop test reports one.
            let past = || !exempt && ctl.limit.is_hard() && ctl.limit.passed();
            // OK at Routes stable (user 2026-11-17): a stop request while the progress showed
            // "Routes stable" is the user taking the stable result, so the stitching of the TopoR
            // loop's one drawing runs to its end as at a natural stable end (the time limit still
            // cuts it); a Cancel before stable still ends it after the pass in progress. What the
            // request was is latched at the request ([`RunControl::request_stop`]), never judged
            // here (verify-sl2 V1: after a Cancel the other runs end, and "every run stable or
            // done" turned true while this one stitched). The dialog disables its button after
            // the first press, so there is no second request to honour.
            let ok_at_stable = || ctl.ok_at_stable();
            let stitched = |mut r: RouteResult, mut c: Criteria| -> (RouteResult, Criteria) {
                if opts.stitch_islands {
                    ctl.stage(cycle as u32, opts.topo_rounds.max(1) as u32, "pour stitching");
                    let cut_before = stitch_cut.replace(false);
                    c.errors += stitch_pours(model, opts, &mut r, &|| (ctl.is_cancelled() && !ok_at_stable()) || cut());
                    let this_cut = stitch_cut.get();
                    stitch_cut.set(cut_before || this_cut);
                    // Only a stitching the limit did not cut ran to its end (verify-sl3 F1).
                    if ok_at_stable() && !this_cut {
                        r.warnings.push("Accept at Routes stable: the pour stitching ran to its end, as at a natural stable end (an Accept before Routes stable ends it after the pass in progress)".into());
                    }
                }
                (r, c)
            };
            // A variant whose stitching the time budget cut short has its cut-off pour pieces
            // uncounted, so it would look better than it is: offered only when nothing else is
            // there, like an interrupted cycle (M-B2: measurement runs cut at 600 s picked such
            // variants and KiCad found the GND pieces open).
            let RoundOut { result, crit, loop_counts, .. } = ro;
            // TW3-R5: a draw-only round ran no loop: its rows carry the counts of this run's loop.
            let lines = self.loop_lines.clone();
            let with_counts = |mut r: RouteResult| -> RouteResult {
                if cycle > 1 && !lines.is_empty() {
                    r.warnings.retain(|w| !loop_counts.contains(w));
                    r.warnings.extend(lines.iter().cloned());
                }
                r
            };
            // TW3: the row's drawn value = the better of its drawn variants (each pour-stitched),
            // by the objective; TW2's further drawn variants are more sources of the same row.
            let mut row_best: Option<(Criteria, RouteResult)> = None;
            let mut note_row = |c: Criteria, r: &RouteResult| {
                if drew.is_some() && row_best.as_ref().is_none_or(|(b, _)| obj.better(&c, b)) {
                    row_best = Some((c, r.clone()));
                }
            };
            let tag = drew.as_ref().map(|d| format!(" (table row {}: {})", d.label, d.roles.iter().map(|r| r.name()).collect::<Vec<_>>().join(", "))).unwrap_or_default();
            if crate::dbg::on("TOPO_FUSEDBG") {
                eprintln!("STITCH variant: round {cycle}");
            }
            let (r, c) = stitched(with_counts(result), crit);
            (cyc_err, cyc_viol) = (c.errors, c.violations);
            if !past() || self.arch.items.is_empty() {
                note_judged(c, r.routed);
                keep_items(&c, &r);
                note_row(c, &r);
                self.arch.offer(Variant { label: format!("round {cycle}{tag}"), crit: c, payload: Drawn { cycle, result: r } }, &obj);
            }
            if let (Some(d), Some((c, r))) = (drew.clone(), row_best) {
                self.rows_drawn.push((d, c, r));
            }
            cycle_stitch_cut = stitch_cut.get();
        }
        let pick = self.arch.pick(&obj).expect("a cycle was offered");
        let pc = self.arch.items[pick].crit;
        coord.publish(pc, !self.arch.items[pick].payload.result.timed_out);
        // last-preview: the drawn round's copper (the variant it is judged by) is the last round's
        // sketch, and the run's pick, when it changed, its best one (the Last run row); the copper
        // is copied only while the caller shows sketches.
        {
            let run = ctl.run.max(1);
            let at = ctl.since_start_s();
            let changed = self.drawn_pick.as_ref() != Some(&pc);
            if changed {
                self.drawn_pick = Some(pc);
                let bc = self.arch.items[pick].payload.cycle;
                ctl.with_progress(|p| note_run_pick(p, run, bc, at, "copper", &pc, &obj));
            }
            if ctl.sketches.enabled() {
                let items_of = |i: usize| self.arch.items[i].payload.result.items.clone();
                if let (Some(j), Some((c, items, at))) = (judged, judged_items.borrow_mut().take()) {
                    if c == j.crit {
                        ctl.publish_sketch(sketch_of(run, cycle, "copper", &j.crit, items, at), crate::control::SketchTo { last: true, best: false });
                    }
                }
                if changed {
                    let bc = self.arch.items[pick].payload.cycle;
                    ctl.publish_sketch(sketch_of(run, bc, "copper", &pc, items_of(pick), errors_at_of(&self.arch.items[pick].payload.result)), crate::control::SketchTo { last: false, best: true });
                }
            }
        }
        let (best_routed, best_cycle) = (self.arch.items[pick].payload.result.routed, self.arch.items[pick].payload.cycle);
        self.notes.push(format!("{cycle}: w {width:.3}, routed {routed}, errors {cyc_err} ({cyc_viol} violations){}", if best_cycle == cycle { " (new best)" } else { "" }));
        let stable = self.stable_at.is_some();
        let end = match judged {
            Some(j) => RoundEnd::Judged(j),
            None if interrupted => RoundEnd::NotJudged("cut short by the time limit or Accept"),
            None => RoundEnd::NotJudged("its pour stitching was cut short by the time limit"),
        };
        coord.ended(
            self.k,
            |r| {
                r.stable = stable;
                r.best = Some(RunBest { crit: pc, routed: best_routed, total, cycle: best_cycle });
            },
            Some((cycle, end)),
        );
        self.busy_s += t.elapsed().as_secs_f64();
        super::super::prof::mark("round tail");
        if crate::dbg::on("TOPO_TIMES") {
            eprintln!("[topo run {} cycle {cycle}] cycle: {:.3} s", self.k + 1, t.elapsed().as_secs_f64());
        }
        if cycle > 1 {
            // TW3 draw-only round: the loop's flags are those of the first round.
            self.draw_cut |= interrupted || cycle_stitch_cut;
            self.time_hit |= interrupted;
            self.share_stop &= !interrupted;
            self.done = self.queue.is_empty();
            return;
        }
        // The loop's own end says whether the run was stable or the time limit cut it.
        if let Some(e) = loop_end {
            self.apply_loop_end(e, cycle, interrupted);
        } else {
            self.time_hit = interrupted;
        }
        // The loop's one drawing (draw once): the limit cut its traces
        // (`interrupted`; a Cancel cuts nothing of it, `draw_through`) or its pour stitching.
        self.draw_cut = interrupted || cycle_stitch_cut;
        self.done = self.queue.is_empty();
        coord.report(self.k, |r| r.stable = loop_end.is_some_and(|e| e.stable));
    }

    /// CO-1: the one mapping of the TopoR loop's end `e` (in round `cycle`) to the run's flags.
    /// `interrupted`: the limit or a Cancel cut the round's drawing, so the loop's own stop
    /// (stable, re-lay budget, time share) is no longer what ended the run. A round that drew
    /// nothing (its pick another run draws) is never interrupted.
    fn apply_loop_end(&mut self, e: LoopEnd, cycle: usize, interrupted: bool) {
        if e.stable {
            self.stable_at.get_or_insert(cycle);
        }
        self.stable_stop = e.stopped_stable && !interrupted;
        self.relay_stop = e.relay_stop && !interrupted;
        self.time_hit = e.time_hit || interrupted;
        (self.share_stop, self.loop_cycles, self.loop_end_s) = (e.share_stop && !interrupted, e.cycles, e.at_s);
    }

    /// The run's result: its archive's pick, with the variant table and its cycle line; for a run
    /// that Cancel / the time limit ended before it had a result (cancel-fix), why.
    pub(super) fn finish(mut self, opts: &Options, coord: &Coord) -> Result<RunOut, (usize, String)> {
        let obj = coord.obj;
        let Some(pick) = self.arch.pick(&obj) else {
            coord.report(self.k, |r| r.done = true);
            return Err((self.k, self.notes.join("; ")));
        };
        let crit = self.arch.items[pick].crit;
        let mut best = self.arch.items[pick].payload.result.clone();
        best.variants = self.arch.table(Some(pick), &obj);
        let table_line = format!("{} ({} offered)", table_text(&best.variants, &obj), self.arch.offered);
        best.warnings.push(table_line.clone());
        let run = if opts.runs.max(1) == 1 { String::new() } else { format!("run {} ", self.k + 1) };
        let stable_txt = match self.stable_at {
            Some(s) => format!("stable after cycle {s}"),
            None => "not stable".into(),
        };
        let cycles = self.cycles;
        let cycles_line = format!(
            "{run}cycles (the TopoR loop's round, then its draw-only rounds; fluctuation {:.2}): {cycles} cycles, {stable_txt}, first cycle routed {} of {}, picked {} (routed {}); {}",
            opts.fluctuation,
            self.first.unwrap_or(0),
            best.connections_total,
            self.arch.items[pick].label,
            best.routed,
            self.notes.join("; ")
        );
        coord.report(self.k, |r| r.done = true);
        let line = format!(
            "run {} (seed {}): routed {} of {}, objective {:.0}, {cycles} cycles, {stable_txt}, best at cycle {}, {:.0} s",
            self.k + 1,
            self.seed,
            best.routed,
            best.connections_total,
            obj.value(&crit),
            self.arch.items[pick].payload.cycle,
            self.busy_s
        );
        Ok(RunOut { k: self.k, rows_drawn: std::mem::take(&mut self.rows_drawn), result: best, crit, time_hit: self.time_hit, stable_stop: self.stable_stop, relay_stop: self.relay_stop, share_stop: self.share_stop, loop_cycles: self.loop_cycles, loop_end_s: self.loop_end_s, draw_cut: self.draw_cut, stable: self.stable_at.is_some(), line, cycles_line, table_line })
    }
}

/// The runs' cycles on `workers` threads: a free thread takes the run with the fewest cycles
/// that no other thread is stepping (so every run progresses, also when there are more runs than
/// threads, and "Routes stable" can come from all of them). The threads are the engine's share
/// for the runs (`min(runs, rayon threads)`; one per run with the TopoR loop), the checks inside a
/// cycle use the rayon pool.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_all(model: &BoardModel, opts: &Options, ctl: &RunControl, coord: &Coord, stubs: &PlaneStubs, fx: &Fixed, n: usize) -> (Vec<RunOut>, Vec<(usize, String)>) {
    use std::sync::Mutex;
    let runs: Vec<Mutex<Run>> = (0..n).map(|k| Mutex::new(Run::new(opts, k))).collect();
    let taken: Mutex<Vec<bool>> = Mutex::new(vec![false; n]);
    let cycles: Mutex<Vec<(usize, bool)>> = Mutex::new(vec![(0, false); n]);
    let worker = || loop {
        let k = {
            let (Ok(mut tk), Ok(cy)) = (taken.lock(), cycles.lock()) else { return };
            let Some(k) = (0..n).filter(|&k| !tk[k] && !cy[k].1).min_by_key(|&k| (cy[k].0, k)) else { return };
            tk[k] = true;
            k
        };
        let Ok(mut r) = runs[k].lock() else { return };
        let c = if n == 1 { ctl.clone() } else { ctl.for_run(k as u32 + 1) };
        // M2.TL: with the soft limit only Cancel / OK stops the moves inside a step (M0's stop checks)
        let _slot = SlotGuard::take(&coord.gate.slots);
        // par-refine: the refinements of this step take their lanes from the free slots or the
        // fixed `[optimize] refine_lanes`.
        let pool: Option<std::sync::Arc<dyn super::super::refine_par::lanes::Pool>> = Some(coord.gate.slots.clone() as std::sync::Arc<dyn super::super::refine_par::lanes::Pool>);
        let mode = super::super::refine_par::lanes::mode_of(opts.refine_lanes);
        crate::control::with_control_mode(&c, opts.timeout_mode == "hard", || super::super::refine_par::lanes::with(mode, pool, || super::super::refine_par::lanes::with_window(opts.refine_test_window, || r.step(model, opts, &c, coord, stubs, fx))));
        c.idle(); // between its cycles or done: the soft limit's notice no longer names its step (F6)
        let st = (r.cycles, r.done);
        drop(r);
        if let (Ok(mut tk), Ok(mut cy)) = (taken.lock(), cycles.lock()) {
            tk[k] = false;
            cy[k] = st;
        }
    };
    // M2: with the TopoR loop every run has a thread of its own: a run waits after its loop until
    // every run offered its pick ([`DrawGate`]), so the decision sees all of them and never waits
    // for a run that has no thread. Only `min(runs, rayon threads)` of them compute at once (the
    // gate's slots; a run waiting at the gate gives its slot back, and a loop run gives its slot at
    // each cycle boundary to a waiting run that is behind it, [`Slots::turn`]): the busy threads
    // stay as before.
    let workers = n;
    if workers == 1 {
        worker();
    } else {
        std::thread::scope(|s| {
            let rp = crate::route::route_pool();
            for _ in 0..workers {
                let rp = rp.clone();
                let worker = &worker;
                s.spawn(move || {
                    let _g = crate::route::set_route_pool(rp);
                    worker()
                });
            }
        });
    }
    let (mut outs, mut none) = (Vec::new(), Vec::new());
    for m in runs {
        match m.into_inner().expect("run state").finish(opts, coord) {
            Ok(o) => outs.push(o),
            Err(e) => none.push(e),
        }
    }
    (outs, none)
}
