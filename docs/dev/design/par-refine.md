# par-refine: parallel, incremental candidate evaluation in the layer refinement

Built 2026-11-17 (branch par-refine; moved here from docs/design/47-parallel-refine.md, section numbers kept). Code:
`topo/refine.rs` (`Frame`, `Arrays`, `Master`, `Mem` / `MemRead`, `FinalCap`), `topo/refine_par.rs` (`Cursor`,
`Overlay`, `View`, lanes, `lease`), `topo/slots.rs`. Options: `[optimize] refine_lanes` (`"auto"` default; 1 = the
serial refinement), `[optimize] measure_reuse` (true). Trace hook `TOPO_REFINE_TRACE` (`topo/rtrace.rs`). Tests:
`engine/tests/par_refine.rs`, `engine/tests/par_refine_dense.rs`.

## 1. One candidate, and the state it reads / writes
`refine` walks the over-full edge-layers; `moves_around` builds 1-3 label moves per event and calls `try_move` until
the first that lowers the price. A candidate (`try_move_in`) sets labels, snapshots its wires, re-lays them out
(`default_ks` / `rank` / `site_taken`, `apply`, `reprice`, `optimise`: per via a sweep over its interval), takes the
delta from the undo log, then keeps or restores. `optimise` was ~80 % of a candidate; of `eval`, `Packer::bounds`,
the margin cache, SipHash and malloc were the big parts. Grain 100-800 µs per candidate.
- Reads: the labels of its wires; layer and disc of every pass on each repriced edge and the `cost` / `sq` there; the
  via data of other wires in the triangles `site_taken` checks; its own via data; static `State`, `dirs`, the Packer
  config; pure memo caches (`Packer.cache`, `free_cache`, `end_sites`).
- Writes (kept on accept, restored on reject): labels, the wires' pass layers / discs, via data, repriced `cost` / `sq`.

## 2. Parallel with the same accepted sequence: ordered speculation
I1 (tested): a rejected candidate leaves every non-memo field bit-identical. I2: verdict and floats are a function of
(state, move) only. A cursor replays the serial generator (sweep, edge-layer, pass, event, move, the `cost <= 0` and
`max_evals` checks) assuming rejection and hands candidates to the lanes in stream order. Lanes evaluate on the
read-only master through a private overlay (section 3) and return the verdict and the exact values written. The run
thread consumes results in stream order; the first accept is committed by copying its values (bits, no arithmetic),
the cursor advances as the serial loop does, later in-flight results are dropped and the next epoch starts from the
new master (`min_keep` stops lanes from taking or finishing later candidates). Proof by induction: before that
accept, the serial loop evaluates exactly these candidates on exactly this state (I1), so (I2) the same verdicts, the
same first accept, the same values. Floats are summed inside one lane in the serial order (BTreeMap, sorted edges),
never across lanes; no hash-map iteration; no time input. One lane = the serial path, no rayon call.
- The one memo whose value depends on the model, the end sites (filled when first asked, with the other nets'
  planned vias of that moment), keeps the serial order of its fills: the scan replays the fills in stream order and
  evaluates a candidate again on the run thread when an earlier candidate filled the same key with another value.
- Rejected: deterministic reservations (keep results whose read set misses the accept's write set): <= 6 % more in the
  recording (section 7), not worth its proof.
- Literature: Müller, Radke & Vygen 2011 (docs/literature/mueller-radke-vygen2011-resource-sharing.pdf pp. 9-11 §6):
  BonnRoute's parallel resource sharing evaluates block solvers on shared prices, validates each in a fixed order and
  recomputes violators; 5.4-7.1x on 8 threads (Table 2, p. 22). Their order is an atomic time stamp (not
  deterministic); fixing it to the serial index is deterministic reservations (Blelloch, Fineman, Gibbons & Shun, PPoPP
  2012 §4) and deterministic parallel PathFinder (Gort & Anderson, FPT 2010): both not in docs/literature, pages not
  checked.

## 3. Incremental evaluation, data layout (all exact: representation and memo only)
- Lane overlay, not replicas: epoch-stamped dense arrays per lane over passes (stamp, layer, disc) and wires (via
  data), a small sorted Vec for touched `cost` / `sq`; clear = epoch + 1; 24 B per pass per lane, allocated once per
  run (qmtech 0.4 MB, bornhack 0.6 MB). No per-call model copy.
- Per-pass static item data in flat arrays at `build`; per-pass end / disc margins lazily in `Vec<AtomicU64>` (NaN =
  unset; racing fills store the same bits); `bounds` into scratch buffers.
- `reprice` evaluates only the layers whose item list changed (layer move: old + new; disc: all): skipped layers
  would return equal values.
- Caches Sync: sharded `Mutex<FxHashMap>`; `trans` / `unary` as `&(dyn Fn + Sync)`. `build`'s initial all-edges
  `eval` is pure per (edge, layer).
- `[optimize] measure_reuse` (item 3, `FinalCap`): the plan's measure takes the capacity model the refinement ended
  with when state, labels, packer, bottom and price all match, else builds it (the more-layer junction fix-up and the
  P4 label moves change labels after the refinement). The two can differ slightly (the refinement's model keeps the
  via positions of its move order), so a plan can change.

## 4. Cores: runs and lanes share one budget
`Slots` holds as many slots as rayon threads (`[run] threads`); a computing run holds one slot, and per epoch a
refinement leases up to threads - 1 free slots as lanes without waiting, none while any run waits for a slot (its
first or one to go on), and returns them. With the KiCad default runs = 5 on 4-8 cores there is no spare and the
serial path runs; lanes appear for runs = 1, runs < cores and the tail when runs finish. `refine_lanes = n` fixes n
(benchmarks). The drawing borrows lanes the same way ([par-draw.md](par-draw.md)); the slots are fair
([tw3-table.md](tw3-table.md#5-fair-slots-sync-wait-no-option-copper-neutral)).

## 5. Cancel / time limit
The run thread checks `control::stop_requested()` (thread-local) before each epoch; a stop drops in-flight results
uncommitted, so a parallel run equals a serial run stopped at a candidate boundary. Lanes get a shared stop flag. The
gap is one candidate (0.1-0.8 ms), as before; the loop-scope grace check of limit-wait still applies
([limit-wait.md](limit-wait.md)).

## 6. Tests
1. Random small models and candidate streams at several lane counts vs the serial `try_move`
   (`RefineParams::reference`, `TestOpts::refine_reference`): same verdict sequence, same final bits; I1 on every
   reject; overlay reads = direct reads (`par_refine.rs`).
2. A dense generated board on which every layer refinement is checked against the serial reference bit for bit
   (`refine::shadow`: labels, model arrays, end-site memo, evaluations, candidate stream and keep decisions), for one
   lane with a speculation window and for several lanes; a Cancel inside a long epoch ends the refinement at the next
   candidate (`par_refine_dense.rs`).
3. Mutants: commit the best not the first accept; keep results after an accept; a stale cursor; the overlay ignores
   `via_k` in `site_taken`; lane deltas in completion order; reprice skips a disc layer; stop only at the refine start.

## 7. Evidence and gain (recording, 2026-11-17, runs = 1, 1 thread)
| board | refine calls | candidates / call | accepted | pool speedup T2 / T4 / T8 / T16 |
|---|---:|---:|---:|---|
| esp s0 | 2313 | 23.4 | 6.50 % | 1.76 / 2.74 / 3.63 / 4.10 |
| bornhack s0 (rounds 1) | 44 | 44 684 | 0.02 % | 1.65 / 2.59 / 3.98 / 6.24 (lock-step) |
| qmtech s1 | 5617 | 412 | 0.48 % | 1.85 / 3.47 / 5.98 / 8.98 |
Amdahl over the whole router: qmtech ~1.42x at 4 lanes, ~1.53x at 8 (the rest is `build`); bornhack P2..loop ~2.4x;
esp ~1.18x. Under `timeout_clock = cpu` the wasted speculation costs CPU (13 % qmtech, 20 % esp at 4 lanes). Risks:
a missed write in a lane result = silent divergence (tests 1-2); the KiCad default runs = 5 sees almost no gain.

## 8. Single-thread items first (done)
FxHash, scratch buffers, per-pass item / margin tables and changed-layer reprice cut serial and lane work alike, so
they came first (commits 1a-1d). Then the exact incremental build memo (2: the recording showed every `build`
re-evaluating all 215k edge-layers on qmtech, 168 s or 16 % of the run), the Sync packer (3a), the lane executor (3b),
`refine_lanes` (4), `measure_reuse` (5).
