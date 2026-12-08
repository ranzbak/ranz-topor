# loop-local: price a TopoR-loop re-lay locally, layer the whole board once per cycle

Stage TW1 of the topor-way plan (2026-11-18). Code: `topo/plan_phase.rs` (`Judge::local_judge`), `topo/layers.rs`
(`assign_local`, the stretch cache), `topo/loop_body.rs`. Tests: `engine/tests/loop_local.rs`,
`engine/tests/loop_local_fuzz.rs`.

## Why
Before TW1 every re-lay (sweep, via-rose relay) and every pair move was judged by a whole-board layering (`assign_t`
= P3 solve + capacity refinement over every wire) plus a whole-board CapModel. On qmtech that was 331 layerings per
cycle, 80 % of a 37.9 s cycle, and the cycle cost grew as O(n²). The untouched wires kept their layer 99.96 % of the
time.

## Step A: stretch cache (exact)
A per-wire cache of `stretches_and_vias` (pieces, via points, slots, no-site count). Key = everything the function
reads for that wire: alive, net, tris, polyline points (bit-equal), events (bit-equal), the via parameters. Copper is
bit-identical with and without it (tests `stretch_cache_equals_no_cache_over_mutations`,
`stretch_cache_sees_each_input_alone`).

## Step B: the local judge (`[optimize] loop_judge = "local"`, default)
A move takes wires O out and lays N. The free set F = N plus T, where T = the different-net crossing partners of O
(before) and of N (after) and their junction partners, `[optimize] local_depth` rings deep (default 1; 2 also frees
the wires those cross).
1. **Local layering** (Dayan 1997 pp. 55-57: "only the optimal candidate assignments for the 2-Nets affected by this
   assignment are recomputed"). Every wire outside F keeps its events and labels. The events of F are built afresh. A
   crossing of an F wire with a held wire becomes a fixed-orientation event (2 layers: `pi = 1 - label`; N layers:
   the mask minus the partner's layer, empty mask = unlayerable). The same solvers run on F alone (exact domain-graph
   solve for 2 layers, greedy + alpha-beta for N), then the tee rule and `tree::fix_layers_only` on F's junctions. The
   capacity refinement runs on a CapModel over W' (every wire with a pass on an edge of F, before or after), with
   every event outside F held at its present layer.
2. **Local price.** `pred_after = pred_before + Δ`, `vias_after = vias_before + Δ`, each Δ measured the same way on
   the before side (restored topology) and the after side: the CapModel over W', the unlayerable crossings of F, the
   foreign-copper traversals of F, the forced set. The move's price is unchanged in form: own path price
   (oscillating coefficients, Polubasov 2010 «Перекладка проводников», `S = Σ kᵢxᵢ`) + extra + violation price + via
   price (the one price set: [factors.md](../factors.md#one-price-for-search-and-keep)).
3. **Global layering stays once per cycle.** It is the escape from the local minima (Polubasov 2010 «Оптимизация
   расслоения»: it acts globally and runs often, but takes at most about half the time): stage 2's `assign_t` +
   `try_layers`, the uncross re-layer, the via-rose follow-up and the crossing pass are whole-board.
`loop_judge = "global"` = every re-lay layers the whole board (the behaviour before TW1).

### Wires a move changes besides its own
The placing changes more than O and N, so they count as taken out and laid again too:
- laying a branch turns its trunk at the junction (`State::add_turn`); taking one out drops the turn
  (`tree::remove_wire`);
- the placing undoes double crossings of the new wire (`State::uncross_from_touched`, Polubasov 2010 «Начальная
  трассировка») and lays the swapped wires anew (`State::relay`): every wire whose path, turns, pass count or life
  differs, and every wire in `State::took_part` (`Rr::place` clears it). A held wire keeps only partner links to held
  live wires.
- Found by the verifier 2026-11-18: a kept relay killed a held partner (bornhack panic in `moves::flips`); a swap
  changed the pass order of a held wire (dense fuzz seed 1446: 89 held-held crossings priced by nobody).

`TOPO_LOCALCHECK=1` checks every local layering: partner links that point nowhere (`layers::partner_faults`),
different-net held-held crossings left on one layer and neither paired nor counted (`layers::unpriced_crossings`),
held events whose partner the move killed (`layers::stale_held_events`). All three must be 0.

### Why a local re-solve, not the present layers
The search already prices a path against the present layers (5.2b: a crossing costs the via it implies). That cannot
be the move's price: O has no layers left and N none yet, and the gain of a detour often lives in the relabelling of
its crossing partners T (Polubasov 2010 «Оптимизация расслоения», figs 4-5). Only a solve that may relabel T sees it.
Its work is O(F events + local model), not O(board).

### Re-sync points
After a kept local move `pred` is a sum of local changes. A whole-board measure (model build, no layering) replaces
it before every whole-board comparison: `try_layers`, the crossing pass and the cycle's end (the offered variant).
`pair_move` compares two local values on the same base; `Sp::resync` measures its result on the whole board.

## Keep rule (user 2026-11-18: no worsen-veto)
The local price adds no veto. The keep test is strict descent of the move's own price (`reroute_set`: kept when
`new + extra < old`; `pair_move`: `e1 + price < e0`). With oscillating coefficients a kept move can still worsen the
fixed board evaluation (TopoR's «раскачивание»); the variant table keeps the bests ([tw3-table.md](tw3-table.md)).

## Invariants
- Outside F: events, labels, masks and partners unchanged.
- Every different-net crossing between F and a held wire ends on two layers or is counted unlayerable.
- A null move has Δ = 0; with F = every wire the local solve equals `assign_with` with the same tie seed.
- `loop_judge = "global"` gives the pre-TW1 copper.
- Whole-board layerings per cycle stay a small constant (`local_judge_layers_the_board_a_few_times_per_cycle`).
- Dense fuzz (`loop_local_fuzz.rs`, release with debug assertions): seeds 1000 and 1446 run with 0 partner faults, 0
  unpriced held-held crossings, 0 stale held events; `dense_board_scan` (ignored) scans a range.

## Removed
- `[optimize] loop_shadow` (every k-th re-lay also judged globally, a `LOOPSHADOW` agreement line): removed FF-1c
  2026-12-03 (off-by-default diagnostic).
- The `cuts` capacity model's fallback to the global judge: the cut model itself is gone (schema "removed" keys).
