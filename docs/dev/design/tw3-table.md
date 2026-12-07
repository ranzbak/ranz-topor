# tw3-table: one variant table for all runs, restarts from it, the four bests drawn

Stage TW3 of the topor-way plan (2026-11-18/19), with the sync-wait follow-up (lagged table views, fair slots;
2026-11-19). Code: `topo/table.rs` (`SharedTable`), `topo/optimise.rs` (restarts, stable), `topo/drawgate.rs`
(`DrawGate::assign`), `topo/core.rs` (`four_bests`, `draw_row`), `topo/slots.rs` (fair slots). Tests:
`engine/tests/topo_tw3_table.rs`, `engine/tests/topo_tw3_drawonly.rs`, table.rs / optimise.rs unit tests.
Sources: TopoR 6.3 manual (docs/literature/eremex2017-topor63-user-manual.pdf) pp. 72-73 (variant table, criteria,
25 mm/via, the user picks); Polubasov 2010 «Многовариантная оптимизация» (fig. 13: "periodically stops working on the
current variant and picks one from the table at random"; descents are independent, so they can run in parallel from
one table, "on different cores or on different computers").

## 1. One table
All runs of a call share one `SharedTable` (rows keep the archive's Pareto rule, `archive.rs` covers / dominates).
**Never pruned:** the four bests (`archive::Role::ALL`), by the predicted criteria:
- *overall* = fewest ranked errors (shorts first among equals), then least `length + weight.via x vias` (x ω, the one
  via price) + necking; `[optimize] best_penalty = true` adds the graded violation price (= the old `errors_weighted`);
- *fewest errors* = ranked errors, shorts, penalty, then the overall value (the penalty is what makes it differ);
- *shortest* and *least vias* = among the rows with the fewest errors.

`[optimize] variants` caps the other rows (the worst by the overall order goes). A row carries its origin run, cycle,
generation and a state fingerprint.

**Determinism.** Every run offers its state after each cycle (cycle 0 = its initial plan). Offers are held and
committed in (cycle, run) order once every run still in its loop has finished that cycle (an ended run counts as past
every cycle). A run reads the table only at its sync points (restart checks).

**Lagged view (sync-wait, `[optimize] table_lag` = L, default 0).** At cycle c a run reads T(c-1-L), the commit of all
offers of cycles <= c-1-L, and waits only while another live run is more than L cycles behind. Commits stop at
`min(live done) - L`; a run ahead of the slowest one builds its view by replaying the held offers of the cycles in
between on a copy of the committed state (rows are `Arc`s), so the view is exactly T(c-1-L) on any thread count, slot
count and arrival order. L = 0 is the TW3 lock-step. Bounded staleness as in the stale synchronous parallel model (Ho
et al. 2013, NIPS 26, section 2), except that the view is exactly, not "at least", T(c-1-L), which keeps it
deterministic (page range not checked against a copy here).
- Why: with L = 0 a run waits for the slowest run at every restart check. Cycle times vary 12-34 % (CV) within a run;
  runs = 5 on 4 slots spent 33-37 % of loop-thread time in the barrier (round-slow report 2026-11-19).
- Measured 2026-11-19 (ccx33, runs 5, 600 s): slot idle share L = 0 / 1 / 2: esp 11 % / 3.7 % / 1.6-3.1 %, qmtech
  3.9-5.4 % / 1.9 % / 2.5-3.8 % (main's table wait was 35-36 %). Quality at 600 s level within seed noise; on esp
  L = 2 ran fewer cycles with about twice the predicted errors (staler restart rows). Proposal L = 1, not flipped.

## 2. Restarts (`[optimize] restart`)
- **hybrid** (default, lead 2026-11-18): a stall (`loop_restart` = 2 cycles without a gain of the run's own pick, no
  cycle floor) restarts the run from a row of the table drawn at random (seeded) among the compatible rows, never the
  run's own state. The periodic check stays as the backstop. Without a shared table hybrid = the stall restart.
- **periodic**: every `restart_relays` re-lays (default 800; a work clock, never seconds: ~90 re-lays a cycle on esp,
  ~320 qmtech, ~57 wiccon, ~27 eprom), never sooner than `restart_min_cycles` (8) cycles, run k's first boundary staggered
  by k/runs of a period. At a boundary the run restarts **only when it is free**: it gave the table no new row during
  the period, or its state equals a lower run's (same fingerprint). A descent that still gains is never cut. Start row:
  seeded uniform over all rows of the view (worse ones too) except the run's own state; none left = no restart.
- **stall**: the run's own stall restart from its own archive; **off**: no restart.
Every restart or free check starts a new descent (stall count and period reset). Workers = `[optimize] runs`; threads
beyond the runs are refine / draw lanes, never extra descents, so copper does not depend on the thread count (lead Q1).
Measured at an equal re-lay budget (2026-11-18): every restart was a stall restart; the 800 re-lay period never fired.

## 3. Stop
- **Headless stable**: the table's four bests gained nothing over `loop_stable_window` committed cycles and, since
  their last gain, at least 2 period checks found a descent free (counted since the last gain, not inside the window:
  a run's checks are >= `restart_min_cycles` apart, so two never fall in a window of 8). At a sync point stable only
  records `stable_at`; the run ends `stable_patience` cycles later by the end-of-cycle check (patience 0: at the sync
  point). `stable_gain_pct = 0` = never stable, for the table too.
- **Dialog**: never stops at stable and has no cycle cap with `restart` = hybrid or periodic (Accept, Cancel and the
  time limit end it; `core.rs` sets `cycles = usize::MAX - 1`); stall and off keep `rounds` as the cap, as does
  `[run] stop_after = "plan"`.
- **`[optimize] loop_relays`** (0 = off): each run's loop ends after that many re-lays, stop reason "re-lay budget"
  (a work cap like rounds, "round cap"). For comparisons at an equal amount of loop work.

## 4. The four bests drawn
When every loop has ended, `DrawGate::assign` takes the distinct rows among the four bests of the final table
(priority overall, fewest errors, shortest, least vias) and gives each to one run: the origin run first when it has
no row yet, else the least loaded compatible run (compatible = same pre-loop state: the same connections failed before
the loop). A row holding several bests is drawn once. A run draws its first row in its own round and further rows
one after another in **draw-only rounds** (`draw_row`: no initial routing, no loop; the row's state restored into a
fresh round context). Up to 4 drawings so run in parallel on the existing slots.
- `[drawing] candidates` (default 4; 1 = the overall best only) says how many are drawn. After Accept only the overall
  best is drawn (`DrawGate::why_not` says so).
- `route_topo` compares the drawn rows at 100 % drawn by the same roles; `[optimize] pick` = `best` (default, the D5
  order; `errors_weighted` an alias with the penalty) | `errors` | `shortest` | `vias` | `errors_vias_length` (the old
  lexicographic order) says which drawn row goes to KiCad. Report line and `result.json`
  `bests: [{role, row, predicted, drawn, applied}]`.
- A drawn row's value is the best of the variants its drawing makes (as drawn, pour-stitched, judged by D5).

## 5. Fair slots (sync-wait; no option, copper-neutral)
`Slots` (as many as rayon threads; runs take one each, refinements and the drawing borrow free ones as lanes, see
[par-refine.md](par-refine.md#4-cores-runs-and-lanes-share-one-budget)). Every waiter has a key (class: 0 = first slot,
1 = to go on; loop cycles done; run). A free slot goes to the lowest key, and a loop run at each cycle boundary gives
its slot to a waiter with a lower key (`Slots::turn`). So 5 runs on 4 slots share them round-robin (no run starts
42-113 s late), a run waiting at the table hands its slot to the run it waits for, and a run that yielded gets a slot
back as soon as it is the lowest. Replaced `yield_to_first`. No deadlock: the run with the fewest finished cycles never
waits at the table and has the slot priority.

Per-cycle log (plugin log.txt, once each): `loop cycle: run, cycle, at s, cycle s, table wait s, slot wait s, errors,
pick ...`; at a loop's end `loop slots: ... % idle ... table_lag`.

## Invariants
- The four bests are never pruned (property test over random offer streams, any cap >= 1); no row dominated by another
  except a protected best.
- The commit and the view are independent of arrival order (shuffled arrival and seeded interleavings per lag of a
  3-run toy, L = 0..3); the same table, restarts and copper at 1/2/4 threads and slots
  (`the_result_does_not_depend_on_the_thread_count[_at_any_table_lag]`).
- A restart never goes to the run's own state; a gaining descent is never restarted; same seed, same restarts.
- A row drawn by a non-origin run gives the same copper as the origin run drawing it.

## Tried / decided
- `restart_relays` 2400 -> 800 (measured re-lays per cycle above).
- A wall-clock restart period: rejected (breaks fixed-cycle comparisons).
- Free threads as extra descents (`runs = "auto"`): rejected (thread-dependent copper).
- Result at an equal re-lay budget (2026-11-18, esp s0-4, qmtech, wiccon, eprom): plans better by their own measure
  (esp predicted errors 24 -> 8, vias 194 -> 147), 53 fewer drawn vias on esp, but KiCad DRC 692 -> 936, the rise in
  nets that fail on both sides on different seeds plus two connections (esp IO21_TX traded a via for +6.4 mm through
  the crowded U3/U4 area; qmtech FPGA_SD_DATA1, drawing only). Fed TW4's "drawing crowding" class
  ([tw4-eval.md](tw4-eval.md)).
- Profiling keys `table_sync` (wait, commit, view) and `fingerprint` (TW0 prof).
