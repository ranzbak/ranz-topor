//! How a call ended, in words: the stop reason ([`StopReason`]), `timed_out` and the TIME_HIT line
//! ([`CallEnd`], [`end_call`]: CO-7, one place since CH-14), the limit report and the time-limit wait
//! line (`limit_report`, `WaitFacts`, `wait_line`, moved out of `core.rs` in CH-6). A child of
//! `core`, so it sees core's private items.

use super::*;

/// Why a call ended (`RouteResult::stop_reason`, result.json). The topological core makes a stop
/// reason only through [`StopReason::as_str`]; the plugin has words for each (report.STOP_WORDS,
/// tests/plugin/test_engine_texts.py reads the arms below).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StopReason {
    /// pour-pad-join: every connection in scope was already made.
    NothingToRoute,
    /// Nothing to route; only the pours' stitching added vias.
    StitchOnly,
    /// A stop request before stable (Accept, or the dialog's Cancel that discards).
    Cancel,
    /// Every run ended stable, or Accept came at Routes stable.
    Stable,
    /// The time limit ended a run, or cut the drawing of the plan Accept took at stable.
    Timeout,
    /// The TopoR loop's own time share (`[optimize] loop_time_share`), not the limit.
    LoopTimeShare,
    /// TW3 D2: the re-lay work cap.
    RelayBudget,
    /// The rounds safety cap.
    RoundCap,
    /// `[run] stop_after = "plan"`.
    StopAfterPlan,
}

impl StopReason {
    /// Its word in result.json `stop_reason` (the strings of before CH-14). O(1).
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            StopReason::NothingToRoute => "nothing_to_route",
            StopReason::StitchOnly => "stitch_only",
            StopReason::Cancel => "cancel",
            StopReason::Stable => "stable",
            StopReason::Timeout => "timeout",
            StopReason::LoopTimeShare => "loop_time_share",
            StopReason::RelayBudget => "re-lay budget",
            StopReason::RoundCap => "round cap",
            StopReason::StopAfterPlan => "stop_after plan",
        }
    }
}

/// How the runs of a call ended (CO-7): the facts its stop reason, `timed_out`, the TIME_HIT line
/// and the limit report come from, read once in `route_topo` ([`end_call`]).
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct CallEnd {
    /// A stop request came (Accept or Cancel).
    pub(super) cancel: bool,
    /// The first stop request was Accept at Routes stable ([`RunControl::ok_at_stable`]).
    pub(super) ok_stop: bool,
    /// Some run's TopoR loop ended at the time limit or at its own time share.
    pub(super) time_hit: bool,
    /// Every run the time ended, ended at its time share (`[optimize] loop_time_share`).
    pub(super) share_all: bool,
    /// When the last loop the share stopped ended (s on the limit's clock).
    pub(super) share_end_s: f64,
    /// verify-sl3 F1: the limit, acting as hard, cut the drawing of the picked run's plan.
    pub(super) draw_cut: bool,
    /// The picked run's routes were stable.
    pub(super) drawn_stable: bool,
    /// Every run ended because its routes were stable.
    pub(super) stable_all: bool,
    /// Some run ended at the re-lay budget (TW3 D2).
    pub(super) relay_any: bool,
    /// `[run] stop_after = "plan"`.
    pub(super) plan_only: bool,
}

impl CallEnd {
    /// Accept at Routes stable kept its plan: the limit did not cut its drawing. O(1).
    pub(super) fn ok_kept(&self) -> bool {
        self.ok_stop && !self.draw_cut
    }

    /// time-limit-fix (user 2026-11-22: "Stopped: timeout_wall ... 2357.5 s ... limit 3600 s wall"):
    /// the runs' TopoR loops ended at their own time share and nothing else did: the time limit did
    /// not stop the run, so the stop reason and the text say the share. O(1).
    fn share_stop(&self) -> bool {
        self.time_hit && !self.cancel && !self.draw_cut && self.share_all
    }

    /// The call's stop reason. O(1).
    pub(super) fn stop_reason(&self) -> StopReason {
        if self.plan_only {
            StopReason::StopAfterPlan
        } else if self.cancel {
            if self.ok_kept() {
                StopReason::Stable
            } else if self.ok_stop {
                StopReason::Timeout
            } else {
                StopReason::Cancel
            }
        } else if self.share_stop() {
            StopReason::LoopTimeShare
        } else if self.time_hit || self.draw_cut {
            StopReason::Timeout
        } else if self.stable_all {
            StopReason::Stable
        } else if self.relay_any {
            // TW3 D2: a work cap like rounds, named for what ended it
            StopReason::RelayBudget
        } else {
            StopReason::RoundCap
        }
    }

    /// A time bound ended or cut the call (the result may differ between runs). O(1).
    pub(super) fn timed_out(&self) -> bool {
        (self.time_hit || self.draw_cut) && !(self.cancel && self.ok_kept())
    }

    /// The TIME_HIT line's reason when [`CallEnd::timed_out`]. Names the limit and its clock: the
    /// engine's own limit is the wall clock; a caller that counts another clock (the plugin's
    /// `[run] timeout_clock = cpu`) reaches the limit itself and gives the engine none
    /// (`wall_clock_s` 0), so the seconds are then wall seconds at the reach. O(1).
    fn time_hit_why(&self, ctl: &RunControl, opts: &Options) -> Option<String> {
        if !self.timed_out() {
            return None;
        }
        let limit = ctl.limit.seconds().unwrap_or(opts.wall_clock_s);
        Some(if self.draw_cut && (self.ok_stop || self.drawn_stable && !self.cancel) {
            format!(
                "{}, but the time limit then cut the drawing of the stable plan: the board is drawn only in part (see the time limit line)",
                if self.ok_stop { "Accept came at Routes stable" } else { "the routes were stable" }
            )
        } else if self.cancel {
            "Accept stopped the run before its routes were stable".to_string()
        } else if self.share_stop() {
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
                "the TopoR loop's own time share stopped it, not the time limit: [optimize] loop_time_share = {:.2} (below the default 1.0) lets the loop use at most that share of the time left when it began; the last loop ended at {:.0} s, the optimizing at {at:.0} s; {after}",
                opts.loop_time_share.clamp(0.05, 1.0),
                self.share_end_s
            )
        } else if ctl.limit.changed() {
            format!("the time limit of {limit:.0} s wall clock (changed during the run; [run] timeout_s = {:.0} s at this engine job's start) stopped the run before its routes were stable", opts.wall_clock_s)
        } else if opts.wall_clock_s <= 0.0 {
            format!("the caller's own time limit ([run] timeout_s on its clock, e.g. [run] timeout_clock = cpu; reached {limit:.0} s into the run, wall clock) stopped the run before its routes were stable")
        } else {
            format!("the wall-clock limit of {limit:.0} s for this engine job ([run] timeout_s, less the time the plugin used before the job) stopped the run before its routes were stable")
        })
    }
}

/// CO-7: the one place that turns how a call ended into its report: the stop reason, `timed_out`
/// and `converged`, then `finish` (the pour stitching, the caller's post, the run time), the
/// TIME_HIT line and the limit report ([`limit_report`]). O(connections) + `finish`.
pub(super) fn end_call(e: &CallEnd, ctl: &RunControl, opts: &Options, r: &mut RouteResult, finish: impl FnOnce(&mut RouteResult)) {
    r.stop_reason = e.stop_reason().as_str().into();
    r.timed_out = e.timed_out();
    r.converged = !r.timed_out;
    finish(r);
    if let Some(why) = e.time_hit_why(ctl, opts) {
        r.warnings.push(format!("{TIME_HIT} ({why})"));
    }
    r.limit = limit_report(ctl, opts, r);
}

/// M2.TL: the call's time limit at its end ([`crate::route::LimitReport`]): reached or not, the
/// step that ran then and the time past it (`r.runtime_s` minus the limit), with report lines in
/// `r.warnings` that name what the limit did: with the soft limit the step that ran finished; when
/// it acted as hard (`hard`, or past the overrun cap) the step that ran was cut and the kept plan
/// drawn in full (one path for both, user 2026-11-13), or a step of the drawing itself was cut
/// (the drawing: connections left unrouted; the pour stitching), or nothing
/// was cut (it passed after the steps it stops had ended). What was cut is what the stop tests
/// noted ([`crate::control::TimeLimit::cut_steps`], verify-m2c 4), not the connections' reasons
/// (a Cancel leaves its own). `None` without a limit. O(connections).
pub(super) fn limit_report(ctl: &RunControl, opts: &Options, r: &mut RouteResult) -> Option<crate::route::LimitReport> {
    let limit_s = ctl.limit.seconds()?;
    // The limit's own clock (its `start`, taken when the caller built the RunControl), not `r.runtime_s`
    // (from `route_topo`'s `t0`, later): a limit reached just before the run ended would read "not
    // reached" while a stop test had already cut a step on it (limit-flake 2026-11-18: cut_steps
    // named a drawing step with reached = false and no step).
    // time-limit-fix r2: once the final drawing ran off the clock, the limit's clock stood still
    // there (optimizing time); `r.runtime_s` then holds the drawing too.
    let runtime_s = if ctl.limit.in_drawing() { ctl.limit.elapsed_s() } else { ctl.limit.elapsed_s().max(r.runtime_s) };
    let mode = if opts.timeout_mode == "hard" { "hard" } else { "soft" };
    let reached = runtime_s >= limit_s;
    let step = if reached { ctl.snapshot().limit_step } else { String::new() };
    let overrun_s = if reached { ((runtime_s - limit_s) * 1e3).round() / 1e3 } else { 0.0 };
    let cap_s = ctl.limit.overrun_cap_s();
    let cap_hit = mode == "soft" && ctl.limit.cap_hit();
    let steps = ctl.limit.cut_steps();
    let drawn_cut: Vec<CutStep> = steps.iter().copied().filter(|s| s.in_drawing()).collect();
    let cut = if steps.is_empty() { "none" } else if drawn_cut.is_empty() { "plan" } else { "drawing" };
    let undrawn = r.connections.iter().filter(|c| c.draw_cut).count();
    // What the limit did when it acted as hard (`hard`, or the soft limit past its overrun cap).
    let plan_text = |words: &str| format!("the step that ran then was cut and the kept plan (the best variant so far, or the initial plan) was drawn in full (cut: {words}; a cut initial routing leaves the connections it had not reached unrouted; a cut TopoR loop cycle is not kept)");
    let plan_words = steps.iter().filter(|s| !s.in_drawing()).map(|s| s.words()).collect::<Vec<_>>().join(", ");
    let draw_text = || {
        let parts: Vec<String> = drawn_cut
            .iter()
            .map(|s| match s {
                CutStep::Drawing => format!("the drawing of the traces was cut: {} of {} connections drawn, {undrawn} left undrawn by the cut", r.routed, r.connections_total),
                _ => "the pour stitching was cut (pour pieces it had not joined stay apart: open connections in KiCad's DRC)".to_string(),
            })
            .collect();
        format!("the drawing was the step that ran then: {}", parts.join("; "))
    };
    let as_hard = match cut {
        "drawing" if plan_words.is_empty() => draw_text(),
        "drawing" => format!("{}; in a run whose drawing ran then {}", plan_text(&plan_words), draw_text()),
        "plan" => plan_text(&plan_words),
        _ => format!("it passed only after the steps it stops had ended{}: nothing was cut", if ctl.snapshot().stage.is_empty() { String::new() } else { format!(" (during {})", ctl.snapshot().stage) }),
    };
    if reached {
        r.warnings.push(format!(
            "time limit ({mode}, [run] timeout_mode): {limit_s:.0} s reached during {}; {}; {} {overrun_s:.1} s past the limit (wall clock{})",
            if step.is_empty() { "the run" } else { step.as_str() },
            if cap_hit { format!("the step that ran went on until the overrun cap, then {as_hard}") } else if mode == "soft" { "the step that ran finished, no new one began and the best kept variant was drawn".to_string() } else { as_hard.clone() },
            // time-limit-fix r2: with the final drawing off the clock the overrun ends with the optimizing
            if ctl.limit.in_drawing() { "the optimizing ended" } else { "the result was ready" },
            if ctl.limit.in_drawing() { format!("; the final drawing after it took {:.1} s and is not counted", ctl.limit.drawing_s()) } else { String::new() }
        ));
    }
    if cap_hit {
        // F3 (user 2026-11-13): loud; says what the cap did (cut a step, cut the drawing, or nothing)
        r.warnings.push(format!(
            "{OVERRUN_CAP_LINE} ({}): past it the soft limit acted as the hard one: {as_hard}; raise [run] timeout_overrun_s or timeout_s, or press Accept to stop by hand instead",
            cap_s.map_or("the caller's cap on its own clock".to_string(), |c| format!("[run] timeout_overrun_s = {c:.0} s past the {limit_s:.0} s limit, wall clock"))
        ));
    }
    if !drawn_cut.is_empty() {
        // verify-m2c 3 (decided behaviour, user decision on a change pending): a limit acting as
        // hard that passes while the drawing runs cuts it; the board is then drawn only in part.
        let what = drawn_cut.iter().map(|s| s.words()).collect::<Vec<_>>().join(", ");
        r.warnings.push(format!(
            "{DRAWING_CUT_LINE}{} ({what}): {} of {} connections drawn{}; {}",
            if cap_hit { " (the soft limit past its overrun cap acts as the hard one)" } else { "" },
            r.routed,
            r.connections_total,
            if undrawn > 0 { format!(", {undrawn} left undrawn by the cut") } else { String::new() },
            if cap_hit { "raise [run] timeout_overrun_s or timeout_s for a complete board (the drawing began before the cap and ran past it)" } else { "use [run] timeout_mode = \"soft\" or a longer [run] timeout_s for a complete board (the drawing began before the limit and ran past it)" }
        ));
    }
    let cut_steps = steps.iter().map(|s| s.name().to_string()).collect();
    // The wait of the soft step the limit fell in (the initial routing, the TopoR loop, the drawing;
    // lead 2026-11-17), always named (TIME_LIMIT_WAIT),
    // in hard mode too. A step no soft-step change ended after the limit (the last one) ran to the
    // result.
    let grace_s = ctl.limit.grace_s().map(|g| (g * 1e3).round() / 1e3);
    let grace_hit = mode == "soft" && ctl.limit.grace_hit();
    let cycle_dropped = reached && ctl.limit.cycle_dropped();
    let draw_grace_s = ctl.limit.draw_grace_s().map(|g| (g * 1e3).round() / 1e3);
    // draw-bound: the final drawing off the clock has its bound whether or not the limit was reached
    let draw_grace_hit = (reached || ctl.limit.in_drawing()) && ctl.limit.draw_grace_hit();
    let draw_grace_erbs = if reached || ctl.limit.in_drawing() { ctl.limit.draw_grace_erbs() } else { 0 };
    let wait_raw = if !reached { 0.0 } else if ctl.limit.step_end_noted() || ctl.limit.wait_s() > 0.0 { ctl.limit.wait_s() } else { (runtime_s - limit_s).max(0.0) };
    let wait_s = (wait_raw * 1e3).round() / 1e3;
    if wait_line_due(reached, wait_raw, cycle_dropped) {
        let w = WaitFacts {
            step: step.clone(),
            hard: mode == "hard",
            cap_hit,
            step_cut: ctl.limit.cut_in_wait(),
            cut_words: steps.iter().map(|s| s.words()).collect::<Vec<_>>().join(", "),
            grace_s,
            grace_hit,
            cycle_dropped,
            draw_grace_s,
            draw_grace_hit,
            draw_grace_erbs,
            draw_cut: steps.contains(&CutStep::Drawing),
            off_clock: ctl.limit.in_drawing() || opts.timeout_scope != "all",
            wait_s: wait_raw,
        };
        r.warnings.push(wait_line(&w));
    }
    Some(crate::route::LimitReport { limit_s, mode: mode.into(), reached, step, overrun_s, cap_s, cap_hit, cut: cut.into(), cut_steps, grace_s, grace_hit, wait_s, cycle_dropped, draw_grace_s, draw_grace_hit, draw_grace_erbs, optimize_s: (runtime_s * 1e3).round() / 1e3, draw_s: (ctl.limit.drawing_s() * 1e3).round() / 1e3, scope: if ctl.limit.in_drawing() || opts.timeout_scope != "all" { "optimizing" } else { "all" }.into() })
}

/// What the `time limit wait:` line says ([`wait_line`]).
#[derive(Clone, Debug, Default)]
pub(crate) struct WaitFacts {
    /// The stage text(s) the limit fell in (`Progress::limit_step`).
    pub step: String,
    /// `[run] timeout_mode = "hard"`.
    pub hard: bool,
    /// The soft limit's overrun cap fired (or the plugin's CPU clock hardened the limit).
    pub cap_hit: bool,
    /// The limit, acting as hard, cut the soft step it fell in ([`crate::control::TimeLimit::cut_in_wait`]).
    pub step_cut: bool,
    /// The cut steps in words (`CutStep::words`).
    pub cut_words: String,
    pub grace_s: Option<f64>,
    pub grace_hit: bool,
    pub cycle_dropped: bool,
    pub draw_grace_s: Option<f64>,
    pub draw_grace_hit: bool,
    pub draw_grace_erbs: usize,
    /// The limit, acting as hard, cut the drawing of the traces ([`CutStep::Drawing`]): not every
    /// wire was drawn, even after a drawing-bound hit.
    pub draw_cut: bool,
    /// The final drawing is off the clock (`timeout_scope = "optimizing"`): its straightening, fuse and polish are bounded too;
    /// on a drawing the limit counts only ERBS is.
    pub off_clock: bool,
    /// The unrounded wait (s).
    pub wait_s: f64,
}

/// Seconds as the report lines write a setting: whole numbers without decimals. O(1).
pub(super) fn secs_text(g: f64) -> String {
    if g == g.round() { format!("{g:.0}") } else { format!("{g}") }
}

/// The `time limit wait:` line (TIME_LIMIT_WAIT): where the limit fell (stage and soft step), how
/// long that soft step went on past it, and why, true for the mode (soft: what bounded or did not
/// bound it; hard / past the overrun cap: that it was cut, or had no stop check left). O(len).
pub(crate) fn wait_line(w: &WaitFacts) -> String {
    let first = w.step.split("; ").next().unwrap_or("");
    let first = first.strip_prefix("run ").and_then(|t| t.split_once(": ")).map_or(first, |(_, s)| s);
    let soft = crate::control::soft_step_of(first);
    let in_loop = soft == Some(crate::control::SoftStep::Loop) || w.step.contains("TopoR loop");
    let in_drawing = soft == Some(crate::control::SoftStep::Drawing);
    // limit-p3p4: the layer assignment, rip-up and moves of the initial plan (P3/P4) are bounded by
    // `[run] limit_grace_s` like the TopoR loop step; the plan so far is kept.
    let plan_step = soft == Some(crate::control::SoftStep::Initial) && (first.starts_with("layer assignment") || first.starts_with("first plan ready"));
    let part = soft.map_or(String::new(), |s| format!(" (part of {})", s.words()));
    let as_hard = w.hard || w.cap_hit;
    let who = if w.hard { "[run] timeout_mode = hard" } else { "the overrun cap ([run] timeout_overrun_s, or the plugin's CPU-clock cap)" };
    let shown = if w.wait_s < 0.1 { format!("{:.3}", w.wait_s) } else { format!("{:.1}", w.wait_s) };
    let dropped = "the cycle it was in was dropped, the best variant so far was drawn";
    let draw_note = |lead: &str| -> String {
        match (w.draw_grace_hit, w.draw_grace_s) {
            (true, Some(g)) => format!(
                "{lead}{}[run] drawing_grace_s = {} s ran out, so the drawing's optional passes stopped ({}{}); raise drawing_grace_s to let them finish{}",
                if w.draw_cut { "" } else { "every wire was drawn; " },
                secs_text(g),
                if w.off_clock { "ERBS, straightening, fuse, octilinear polish" } else { "ERBS" },
                if w.draw_grace_erbs > 0 { format!("; {} wire(s) drawn the sequential way instead of by their ERBS", w.draw_grace_erbs) } else { String::new() },
                if w.draw_cut { "; then the limit, acting as hard, cut the drawing of the traces (wires it had not drawn stay undrawn)" } else { "" }
            ),
            _ => String::new(),
        }
    };
    let why = if in_loop && w.grace_hit && w.grace_s.is_some() {
        format!("[run] limit_grace_s = {} s ran out: the step was stopped at its next check, {dropped}; raise limit_grace_s to let a cycle finish", secs_text(w.grace_s.unwrap_or(0.0)))
    } else if plan_step && w.grace_hit && w.grace_s.is_some() && !as_hard {
        format!(
            "[run] limit_grace_s = {} s ran out: the layer assignment, rip-up and moves (P3/P4) stopped at their next check, the plan so far (every connection placed) was kept and drawn; raise limit_grace_s to let them run longer",
            secs_text(w.grace_s.unwrap_or(0.0))
        )
    } else if w.cycle_dropped && as_hard {
        format!("{who}: the step was cut at its next check, {dropped}{}", draw_note("; "))
    } else if w.cycle_dropped {
        format!("the step was cut at its next check, {dropped}{}", draw_note("; "))
    } else if w.step_cut && as_hard {
        format!("{who}: the limit cut this step at its next check (cut: {})", if w.cut_words.is_empty() { "the step that ran" } else { w.cut_words.as_str() })
    } else if as_hard {
        format!("{who}: the limit did not cut this step, it ran to its end (it had no stop check left after the limit, or ran within the 1 s each round gets)")
    } else if in_loop {
        match w.grace_s {
            Some(g) if w.wait_s <= g => format!("the step finished within [run] limit_grace_s = {} s", secs_text(g)),
            Some(g) => format!("the step ran past [run] limit_grace_s = {} s because it was between two checks or finishing its last cycle; no cycle was dropped", secs_text(g)),
            None => "[run] limit_grace_s is unbounded (negative): the step ran to the end of its cycle".to_string(),
        }
    } else if plan_step {
        match w.grace_s {
            Some(g) if w.wait_s <= g => format!("the layer assignment, rip-up and moves (P3/P4) finished within [run] limit_grace_s = {} s", secs_text(g)),
            Some(g) => format!("the layer assignment, rip-up and moves (P3/P4) ran past [run] limit_grace_s = {} s because they were between two checks", secs_text(g)),
            None => "[run] limit_grace_s is unbounded (negative): the layer assignment, rip-up and moves (P3/P4) ran to their end".to_string(),
        }
    } else if in_drawing {
        let d = draw_note("");
        if !d.is_empty() {
            d
        } else {
            match w.draw_grace_s {
                Some(g) => format!("every wire was drawn and the drawing's optional passes finished within [run] drawing_grace_s = {} s (it bounds only those)", secs_text(g)),
                None => "every wire was drawn; [run] drawing_grace_s is unbounded (negative): the optional passes ran to their end".to_string(),
            }
        }
    } else {
        "the soft limit lets this step run to its end ([run] limit_grace_s bounds only the layer assignment and rip-up after the topological search and the TopoR loop step, drawing_grace_s only the drawing's optional passes)".to_string()
    };
    let tail = if in_drawing { String::new() } else { draw_note("; then the drawing: ") };
    format!(
        "{TIME_LIMIT_WAIT} the limit was reached during {}{part}; {} {shown} s ({why}){tail}",
        if w.step.is_empty() { "the run" } else { w.step.as_str() },
        if as_hard && (w.step_cut || w.cycle_dropped) { "that step stopped after" } else { "waited" }
    )
}

/// Whether the report carries a `time limit wait:` line: the limit was reached and the step it fell
/// in ran on past it (the unrounded wait) or a TopoR loop cycle was dropped (a cut that lands a
/// moment after the limit has a wait that rounds to 0 but still lost the cycle). O(1).
pub(crate) fn wait_line_due(reached: bool, wait_s: f64, cycle_dropped: bool) -> bool {
    reached && (wait_s > 0.0 || cycle_dropped)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CO-7: the stop reason x `timed_out` x TIME_HIT table over every combination of how the runs
    /// ended: one tree, so they agree by construction; this pins what they say.
    #[test]
    fn the_stop_reason_timed_out_and_time_hit_agree_for_every_end() {
        let (ctl, opts) = (RunControl::new(), Options::default());
        for bits in 0u32..(1 << 9) {
            let b = |i: u32| bits & (1 << i) != 0;
            let e = CallEnd { cancel: b(0), ok_stop: b(1), time_hit: b(2), share_all: b(3), share_end_s: 1.0, draw_cut: b(4), drawn_stable: b(5), stable_all: b(6), relay_any: b(7), plan_only: b(8) };
            let (why, reason, t) = (e.time_hit_why(&ctl, &opts), e.stop_reason(), e.timed_out());
            assert_eq!(why.is_some(), t, "{e:?}: TIME_HIT iff timed out");
            assert_eq!(t, (e.time_hit || e.draw_cut) && !(e.cancel && e.ok_stop && !e.draw_cut), "{e:?}");
            let want = match () {
                _ if e.plan_only => StopReason::StopAfterPlan,
                _ if e.cancel && e.ok_stop && !e.draw_cut => StopReason::Stable,
                _ if e.cancel && e.ok_stop => StopReason::Timeout,
                _ if e.cancel => StopReason::Cancel,
                _ if e.time_hit && !e.draw_cut && e.share_all => StopReason::LoopTimeShare,
                _ if e.time_hit || e.draw_cut => StopReason::Timeout,
                _ if e.stable_all => StopReason::Stable,
                _ if e.relay_any => StopReason::RelayBudget,
                _ => StopReason::RoundCap,
            };
            assert_eq!(reason, want, "{e:?}");
            if matches!(reason, StopReason::Timeout | StopReason::LoopTimeShare) && !e.plan_only {
                assert!(t, "{e:?}: a time stop is timed out");
            }
            if reason == StopReason::Stable {
                assert!(!t, "{e:?}: stable is not timed out");
            }
            let Some(w) = why else { continue };
            assert_eq!(w.contains("cut the drawing of the stable plan"), e.draw_cut && (e.ok_stop || e.drawn_stable && !e.cancel), "{e:?}: {w}");
            assert_eq!(w.contains("own time share stopped it"), e.share_stop() && !(e.draw_cut && (e.ok_stop || e.drawn_stable && !e.cancel)), "{e:?}: {w}");
            if e.cancel && !e.draw_cut {
                assert_eq!(w, "Accept stopped the run before its routes were stable", "{e:?}");
            }
        }
        for r in [StopReason::NothingToRoute, StopReason::StitchOnly, StopReason::Cancel, StopReason::Stable, StopReason::Timeout, StopReason::LoopTimeShare, StopReason::RelayBudget, StopReason::RoundCap, StopReason::StopAfterPlan] {
            assert!(!r.as_str().is_empty());
        }
    }
}
