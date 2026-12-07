# limit-wait: what the soft time limit lets finish, its graces and the wait report

Engine side of `[run] timeout_s` with `timeout_mode = "soft"` (rounds limit-wait r3 2026-11-17, limit-p3p4 finding
F10, time-limit-fix r2 2026-11-22, draw-bound 2026-12-02). The user side (what each key does, the progress dialog,
Accept / Cancel) is in [operate.md](../../user/operate.md#progress-and-cancel); the key texts in `plugin/topor/schema.py`.
Code: `control/limit.rs` (`TimeLimit`, `SOFT_STAGES`, `soft_step_of`, `LimitLog`), `topo/limit_report.rs`
(`wait_line`, the report), `topo/plan_phase.rs` (P3/P4 stop), `topo/draw_phase.rs` (`off_clock_stop`).

## Soft steps
A *soft step* is what the soft limit lets finish: **the initial routing** (plane stubs, projection, topological
search, layer assignment and rip-up), **the TopoR loop**, **the drawing** (traces, never-drop, fuse and polish, pour
stitching). Each progress stage maps to one step (`SOFT_STAGES`, prefixes of the stage texts; a unit test reads every
`ctl.stage(..)` literal of core.rs via `include_str!` and fails on an unmapped one). The loop step ends right after
`optimise()` with the drawing stage "picking the variant to draw". Per run the step id is (round, class); a run's wait
is noted once, at the first change of that id after the limit (or at idle), not at every stage change. Runs > 1: the
shared plane stubs / projection belong to every run's initial routing. The last step (no change after it) falls back
to `runtime - limit`. The report line TIME_LIMIT_WAIT (log.txt, report.md, `result.json time_limit`: `wait_s`,
`cycle_dropped`, `grace_hit`, `draw_grace_hit`, `draw_grace_erbs`) names the step, how long it ran past the limit and
why; also with `timeout_mode = hard` (then: the step was cut, or had no stop check left).

## `[run] timeout_scope` (default "optimizing", user 2026-11-22)
"3600 s = 3600 s optimizing, the drawing afterwards is constant for a board so doesn't count": once every run has
ended its loop the clock stops (`TimeLimit::enter_drawing`), and the final drawing runs off the clock: the limit, the
hard mode and the overrun cap do not act on it. `"all"` = the limit also counts the final drawing (the behaviour
before; tests of the drawing bound set it).

## `[run] limit_grace_s` (default 30 s): the loop and P3/P4
Seconds past the limit that the TopoR loop step, and the layer assignment / rip-up / moves of the initial plan, may
still run. Past it every stop test answers true (`grace_over`; a scope guard sets the loop-scope flag that
`stop_requested()` reads, so the capacity refinement stops between label moves). The loop drops the cycle it was in
(a cycle cut short is never kept) and the best variant kept so far is drawn. `0` = stop at the next check; negative =
no bound (the overrun cap and Cancel still apply); inf / nan refused.
- **P3/P4 (limit-p3p4, F10).** On a private board from scratch (794 connections, 3 signal + 3 plane layers) P3/P4 ran
  more than 20 minutes past a 600 s limit: one global layering took 369 s (the capacity refinement at its `cap_evals`
  cap), nothing bounded it in the dialog (overrun cap off), and a stop there kept no plan (Accept gave
  NOTHING_TO_DRAW). Now P3/P4 is bounded like the loop; once P2 has placed every connection the stage is
  `PLAN_READY_STAGE` ("first plan ready, Accept will draw it") and a stop or the grace keeps the plan so far (P2's
  topology + the best layering so far) as generation 0 of a loop that ends at once, and it is drawn in full. P2 itself
  is never cut by the soft limit (it is the first plan); the hard limit still cuts it. A stop during P2 keeps no plan
  (the loud NOTHING_TO_DRAW). The round warns once that the layer assignment step was stopped and the plan so far kept.
- Literature: TopoR 6.3 manual p. 73 ("The first saved variant appears only after the first optimization cycle has been
  completed or 20 seconds after the start"), p. 65 (100 % routing "almost instantaneously ... You can stop optimization
  at any time"): the complete first routing is the first plan, the improvement after it is time-boxed and stoppable.

## `[run] drawing_grace_s` (default 300 s; was 60 s until the user's 2026-12-02 change)
How long a drawing may run before its **optional** passes stop. Never cut by it: the drawing of every wire (vias,
wires, never-drop, junctions), diff pairs, and the pour stitching (a cut stitching leaves pour pieces
apart: open in KiCad's DRC, a drop). Cut by it:
- off the clock (`timeout_scope = "optimizing"`): the straightening, the fuse and the octilinear polish stop at the
  run's start + `timeout_s` + `drawing_grace_s` (`off_clock_stop`; added after a bornhack drawing ran 29+ minutes; the
  warning "drawing bound:" says so); what they did so far stays;
- with `realise = "erbs"`: the extended rubber bands; a stretch past the bound is drawn the sequential way and counted
  (`draw_grace_erbs`), every wire still drawn;
- on a drawing the limit counts (`timeout_scope = "all"`): the bound counts from the later of the limit and the
  drawing's start (so the loop's grace is not counted twice).
`0` = stop at the first check past the limit; negative = no bound; inf / nan refused. No effect with
`timeout_mode = hard` (the hard limit cuts the drawing there, TIME_DRAWING_CUT, only where the limit counts it).
Literature: TopoR draws the chosen variant once after the judging (6.3 manual pp. 72-73, p. 237); the passes it cuts
are quality, not completeness.

## Invariants
- A run that does not reach the limit is bit-identical whatever the graces (they are read only past the limit).
- Every wire is drawn and no pour island is left unstitched whatever `drawing_grace_s` is.
- Once P2 ends, every run that began has a drawable plan.
- The soft limit is kept to limit + grace + one check (one refine eval: ~2 ms on the private board), plus P2 when P2
  itself ends after the limit.
- Paused time counts toward no limit, grace or bound ([pause-button.md](pause-button.md)).

## Removed
- The via reduction after drawing (once the main optional pass cut by `drawing_grace_s`): removed FF-2 2026-12-04.
- `loop = "cycles"` (its soft step was the whole-route cycle): removed FF-1c 2026-12-03.
- `note_loop_end()` (it took loop-end minus limit for every limit): replaced by the soft-step wait in r3.

## Tests
`engine/tests/topo_limit_wait.rs` (grace 0 cuts and drops the cycle; no bound finishes and offers it; no limit = no
change), `topo_limit_p3p4.rs` (generated dense board whose P3/P4 take seconds: the limit + grace ends them and the
plan is drawn; Accept during P3/P4 draws the plan so far, also inside a capacity refinement; a stop before P2 ends keeps
no plan), `topo_drawing_grace.rs` (synthetic 12 x 12 mm board, three crossing chords and a GND pour: every wire and
island kept at grace 0; grace -1 / -5 = no limit), `topo_limit_erbs_end.rs` (every ERBS end path x grace x mode),
`time_limit.rs`.
