# diffpair-pin-bridge (plan item 3-A / 5e)

**What.** Diff-pair ends where another net's pin sits between the + and - pads (P-GND-N: HDMI connector, flow-through
ESD chips). RCA: `reports/qm-hdmi-exit-neck-20261130-1124.md` (spot A). Today `alias` bridges the partner pads with P
copper straight over the foreign pin (`diffpair.rs:239-266`), N has no own way out in the plan, and the count-first picks
(`core.rs:11023-11028`, `pick_zip` `diffpair.rs:1034`) let one short beat two nicks: qm-bh26 TX2- runs a free-angle stub
through USB1.1/USB1.2 (5 shorts, Cleanup deletes TX2-).

**Model change (three parts, one predicate).**
1. `pin_between(model, a, b)`: the segment between the two partner pad centres meets a pad of another net (not P,
   not N) on a layer both partners use (`skeleton_gap(seg, pad skeleton) <= 0`). Such an end is a *split end*.
2. `alias`: no `dp-bridge` at a split end (a terminal is never drawn over a foreign pad). The bridge stays where only
   free room lies between the partners (its reason: no other net planned between them).
3. `plan`: a connection pair with a split end is priced both ways, the cheaper taken (graded, no cut-off):
   - coupled: forced uncoupled length `F = sum over ends f_e`, `f_e = (d_e - p) / 2` (the 45-degree convergence from
     pad spacing `d_e` to the pitch `p`) plus, at a split end, KiCad's straight fan distance `1.5 x pad long side`
     (`DP_GATEWAYS::BuildFromPrimitivePair`, docs/dev/kicad-diff-pairs.md 3.2, pns_diff_pair.cpp:489-579: the stub
     leaves square to the pad pair, then widens to the gap); price `U(min(F, L)) + X`, `X` = the convergence legs'
     extra length (`(d_e - p)(sqrt 2 - 1)` per split end, both tracks), `L` = distance of the two pad-pair midpoints;
   - two singles: price `U(L)` (all of it uncoupled, straight from each pad).
   `U` = the `dp_uncoupled` factor's amount (1/mm, + 4/mm past a `diff_pair_uncoupled` rule). Singles when
   `U(L) <= U(min(F, L)) + X`, i.e. when no more coupled length remains than the convergence costs. Singles reuse the
   existing `Pairs::single` path (N pads keep their net, N planned as its own wire, reported "routed as two single
   tracks (<reason>)"); the reason now names the pin (`swap` vs `pin between`).
   A pair that stays coupled with a split end: no bridge, `realise` as today; its stubs from each own pad centre already
   have the KiCad gateway candidates (`pick_zip`, `0.5 long + p`, `1.5 long`, square to the pad pair).
4. Picks graded by violation size (lead 2026-11-30: one graded value, no tiers): `viol_price` = the `violation`
   factor's amounts (`1 + depth x length / 0.01 mm²` each, `viols_measured(.., probe=false)`) with a short's amount
   times `[optimize] short_weight` (k >= 1), one sum; `pick_zip` and the centred/uncentred pick in `realise_pairs` take
   the lower price (tolerance 1e-6). A deep short costs more than a few shallow nicks; no count first.

**Invariants.** No `dp-bridge` polygon meets a foreign pad. No new pair at a split end is planned as one blob when
singles are cheaper. Pairs without a split end: copper unchanged except where the graded key picks a different
zip/centring than the count did (judged per connection on qm/esp/bh26).

**Tests.** Unit: `pin_between` (P-GND-N true, P-N adjacent false, P-free-N false, foreign pad on the other layer
false); `alias` makes no bridge across the GND pin but keeps it across free room; `plan` puts the qm-like P-GND-N pair
(L 4.15, pads 0.3 x 2.6 / 1.475) into `single`, a long (30 mm) one with one split end stays coupled; `viol_count` key:
one short worse than three nicks. Each has a mutant (predicate off, bridge back, price flipped, count-first back).
End to end: `harness/fixtures.py` P-GND-N connector row to P-GND-N chip row, routed by the plugin path: 0 shorts / 0
DRC, each half's copper ends at its own pad centre. Boards: det s0 qm-bh26 (TX2+/TX2- no shorts, Cleanup keeps them),
qm, esp vs cached main cec4f689 (`hz-runs/dpr5m/main`), 3 units.

**Out of scope.** Shield vias between the pair lines (5e rest), planner-reserved stub rooms for coupled split ends,
singles' own price (rule 5 "very high" is not wired today; unchanged).
