# par-draw: parallel drawing, copper identical for any thread count

Built 2026-11-18 (branches par-draw, par-octi): phase A (order-free units) and the octilinear DP on a crew. Phase B
(the order-dependent per-wire loop) is **not built** (parked, section 5). Code: `topo/par.rs` (`map`, `crew`, `lease`,
`assert_no_crew`), `topo/octi.rs` (`relax`, `OCTI_LANE_MIN_PAIRS`, `OCTI_CREW_MIN_NODES`), `topo/erbs.rs`,
`topo/cutflow.rs`, `topo/joint.rs`. Tests: `engine/tests/par_draw.rs`, `par::tests`, the octi reference test.

## 1. Rule
`[drawing] draw_lanes` (`"auto"` = one lane plus the run's spare compute slots at that moment, the lane source of
`[optimize] refine_lanes`, [par-refine.md](par-refine.md#4-cores-runs-and-lanes-share-one-budget); a number = that
many). Units run on lanes, their results come back **by unit index** and the old sequential fold runs on them
unchanged, so the copper is the same bits for every lane count and every completion order. Only the time changes; the
traces themselves are still drawn one after the other. The drawing sets the mode on its thread (`par::set_mode` /
`with_mode`); a unit runs with no mode, so it never fans out again, and a caller outside the drawing (tests, the cut
report) has one lane. Debug prints (`TOPO_ERBS_TIME`, `TOPO_ERBS_SLEEVE`) keep one lane so their lines stay in order.

## 2. Phase A: order-free units
Each unit reads only state no unit of its stage writes (the plan, the sheets, an index with static copper and vias
only). Dayan 1997, PDF p. 17: in simultaneous routing "no net gets higher priority than others"; TopoR 6.3 manual
p. 175 (FreeStyle geometry from the topology); TW2 invariant I2 ([tw2-metric.md](tw2-metric.md)).
- every ERBS stretch of a layer (`erbs_layer_with`);
- per layer the sheet and bands, then per layer the flows of `cutflow::measure` (two passes; the bands are written
  back in layer order between them);
- every run's band in `reserve_bands` (realise, else its octilinear form; nothing committed before all are formed) and
  the check of each committed band against the fixed index.
Proof: every unit is the same deterministic function of the same inputs as in the sequential loop; the fold sees the
same values in the same order. Needs `Drawer: Sync` (`only_static` is an `AtomicBool`; `Widths::seg` is
`Send + Sync`). Time cut: a stretch that starts past the limit returns its stop reason, and from the first such
stretch in stretch order every later one counts as cut (the serial prefix: the limit only moves forward); `fail_first`
= unit 0.

## 3. The octilinear DP on a crew
The octilinear search (`octilinear()`) was 80 % of the per-wire loop (qmtech 11.2 of 13.9 s). Its DP is restructured
into a per-successor unit `relax(i, j, fin, dist[j])`: the pair's shapes are built once; for every finite arrival
state of node i in order and every shape in order it prices, prunes against its own copy of `dist[j]` (updated as it
goes, as the serial row was), checks legality lazily, and returns the states of j it improved; the caller applies them
in successor order. Exact because (a) node i's edges read only `dist[i]` / `last[i]`, final once i is reached (every
edge goes from i to a later j); (b) they write only j's row, so lanes write disjoint rows; (c) for one j the sequence
of relaxations, the strict `<` prune and the lazy legality decisions are the serial ones; (d) the memo caches (legal,
room, follow) are pure memoisation: a lane reads the call's memo plus its own overlay, merged after the node. The
serial path and the lane path run the same unit, so the f67 reference test (`OCTI_REF`, the loop before the shape
cache) checks both, also at 1/2/4/8 lanes with the reverse hook (`OCTI_LANE_MIN` = 1).
- **Crew**: one `par::crew` per call; the leased lanes stay for the whole call, wait between nodes on a condvar
  (`CREW_SPIN` = 0; `TOPO_CREW_SPIN` sets spins for debugging) and take the node's runs (about three per lane), results
  by unit index. A first version forked per node (`par::map`): ~250 µs fork / join per node of ~0.5 ms, little gain.
- **Work-size rules only, never timing**: a node goes to the crew from `OCTI_LANE_MIN_PAIRS` = 64 (state, successor)
  pairs; a call gets a crew from `OCTI_CREW_MIN_NODES` = 24 nodes; below either the calling thread does it alone.
- **Invariant** (verifier F1): a crew's body and units never wait on rayon (`par_iter`, `join`, `scope`,
  `map_leased`, a nested crew). On a pool worker a rayon wait runs other jobs of the local queue, possibly a lane of the
  same crew not yet started, which then waits on the body that would start it: a deadlock (the verifier's probe hung 3
  of 3 times). `par::assert_no_crew` (a thread-local mark) panics at the rayon entry points (`map_leased`, `crew`,
  `Checker::check_against`'s parallel pass) instead.
- Mutants killed: results in completion order; prune against the row as the node found it; a node's results applied in
  reverse order. (Overlays merged in another order is equivalent by design: pure values.)

## 4. Measured (exclusive ccx43, rounds 1)
- Drawing time, 8 threads vs 1 on the same VM: 0.56-0.77x (base 1.00-1.02); at runs = 4, lanes on vs
  `draw_lanes = 1`: -23 % to -36 %. Copper: all 16 configs equal between base and tip, l1 and auto equal.
- Whole run at the default runs = 5, 8 threads, realise erbs (3 samples): qmtech 57.2 s (drawing 10.6 s) vs 65.1 s
  (16.8 s) with `draw_lanes = 1`; esp 18.0 s (3.5 s) vs 21.5 s (6.5 s). Spin 0 and spin 256 equal within noise, CPU the
  same, so `CREW_SPIN` = 0 (no busy wait).
- Bornhack (4 threads, rounds 1): drawing 198.6 s, of it never-drop 170.1 s (81 forced wires; the three slowest 97 s,
  one wire alone 46 s). Neither phase A (~7 s of units), B (per-wire loop 9 s) nor the crew (octilinear <= 17 s) moves
  it much: the forced draws are a never-drop performance finding, not a parallelism one.

## 5. Not built: phase B, the per-wire loop by speculation (parked, lead 2026-11-18)
Idea: run a wire's drawing early on a snapshot and commit it by replaying its op log when nothing committed since the
snapshot touched what it read (read set R_i = grid / index cell ranges of its queries plus the wire ids whose state it
read; write set W_j = the cell ranges and wire ids it commits); else run it again on the master. Exact by induction
over the commit order. Why parked: the measured ceiling is small for the largest and riskiest change. Units conflict
mostly with their neighbours in draw order (a bus's lines are next to each other): conflict with the wire just before
qmtech 148/319, esp 50/89; critical path of the loop qmtech 4.6 of 10.0 s, esp 2.1 of 2.5 s; a perfect dataflow
schedule at 8 lanes gives qmtech 1.67x, esp 1.19x, plain in-order windows ~1.0x (qmtech redo 57 %). It would need a
predicted footprint per wire to schedule, read logging at ~30 sites in draw.rs, replicas and op-log replay.
Never-drop's DAG bound: 1.43x qmtech, 1.15x esp.

Stays sequential: never-drop, fuse, polish, junction joins, the selector and the losers' octilinear forms in
`reserve_bands`, via / branch relocation, plane-stub resite / merge and `select_far`.
