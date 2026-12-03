# graded-nosite-pick: a via without a site counts by its shortfall in the loop's measure and pick

Branch graded-nosite-pick, off main 9bc76989. Evidence: pair-stub-price r3 (reports/pair-stub-price-20261203-1440.md
§4) picked a qm plan on predicted errors 61 < 64 while its vias without a site rose 13 -> 18 (one 0.8 mm short of
room, one 0.541 mm, 0.13 mm from each other) and drawn DRC went 70 -> 138; RCA reports/review-rca-20261203-1013.md §2c.

## What

1. `CapModel::nosite_depth(evl) -> f64` (refine.rs): over the vias without a site (the same rows `via_report` already
   builds for plan.json, `nosite == true`), sum `deficit / (d + s)`. `deficit` = `via_report`'s: the static site
   deficit of the via's triangle, max the depth another net's planned via overlaps it (`Frame::pair_room`, the term
   plan-via-overlap added, report-only so far). `d + s` = via diameter + clearance, the pitch `Packer::site_amount`
   (TW6) and CM1's `1 + over / pitch` already use. So a via without a site counts `1 + deficit / (d + s)`:
   1 at zero shortfall (as today), < 2 at full overlap (deficit <= d). Linear, no threshold.
   Only wires with `nosite > 0` are visited: O(their vias x one site test + pair scan).
2. `Predicted::with_nosite(x)` like `with_neck`: `graded += x` (so every loop move's price sees the slope),
   `parts.nosite += x`; `from_parts` rebuilds it; the loop-local judge takes `k x (after - before)` on its local
   models, as for the neck depth. The refinement's `FinalCap` caches it next to `viol` for `measure_reuse`.
3. `Criteria::nosite: f64` (plans only; drawn rows 0); `criteria_of` copies it; `Criteria::ranked()` adds
   `nosite x (1 + kind_extra[clearance])` (a no-site via is a clearance kind). Every pick key that reads `ranked()`
   (Overall, Errors role, covers/dominates, pruning, decider "errors") is graded with no further change.
4. Option `[optimize] nosite_depth` (float, default 1.0, 0..10): the weight k of the shortfall part. 0 = main's
   count exactly (A/B arm, safe fallback). Schema + configuration.md + model.rs.

## The four bests (keep them consistent)

Shortest and Vias pick within the pool "fewest errors" = `ranked == min` today. With a graded ranked the pool would
almost always hold one plan, so shortest = vias = errors and the table loses its alternatives. Proposal: pool =
`ranked < min + 1` (less than one error worse). Identical to today when every ranked value is an integer (all
weights 1, every drawn row); with graded plans it keeps the plans within one error, all four roles read the same
`ranked()`, and no role can show a plan that another role ranks a whole error worse. Side effect: with fractional
`error_weights` (opt-in) the pool widens the same way. Lead 2026-12-03: band approved (helper
`archive::fewest_errors`, also the champions' pool).

## Why / literature

- TopoR 6.3 manual pp. 72-73: the variant table is sorted by number of violations, then length; criteria
  violations / vias / length / shrinkages. TopoR counts violations of a drawn layout. Our plan's count is a
  PREDICTION of drawn violations; a via that overlaps its neighbour by 0.8 mm predicts a cluster (r3: 10-40 items),
  one at 0.05 mm about one. Grading the prediction keeps the ranking "by number of violations" honest.
- Polubasov 2010, «Многовариантная оптимизация» / «Пространство решений» (HTML, no pages): the whole-board
  evaluation uses only designer-obvious factors (length, number of rule violations, vias) with CONSTANT
  coefficients, the same for both solutions compared. k is constant over the run and the same for every variant.
- No graded variant ranking found in the TopoR docs (help 5.0, manual 6.3, version history): TopoR ranks drawn
  counts; the grade is ours, justified by the prediction argument above.

## Invariants and tests (targeted, rule 14c)

- k = 0: `Predicted`, `Criteria` and the pick bit-identical to main (unit test; qm/esp copper hash = base).
- `nosite_depth` = Σ over `via_report` rows with `nosite` of `deficit / (d + s)` (cm1_room gap fixture; a narrower
  gap gives a larger depth, same count).
- Synthetic pick (topo_cm1_room `the_pick_takes_the_plan_with_the_smaller_no_site_shortfall`): TXD's via in a
  channel between two foreign 11 mm pads, 0.9 vs 0.7 mm wide (deficit 0.05 vs 0.18 mm): one no-site via each, equal
  vias/length -> the archive picks the smaller shortfall; at k = 0 the two criteria are equal (main).
- Pool: integer ranked values give the same four bests as before (existing archive tests); a graded plan within
  < 1 of the min stays in the Shortest/Vias pool.
- Local judge = whole measure on the nosite part (the existing focus check pattern; `pair_room` partners outside the
  local model are a known limit -> `shortcut:` comment if the check shows a gap).
- qm det s0 (+ esp only if qm moves): no-site vias, drawn DRC per connection vs main 9bc76989, no monotone gate.

## r2: rule areas measure no room (verifier F1)

- RCA (tw5_escape at k = 1): the fixture's whole-board no-tracks rule area is an obstacle in every triangle, so
  `site_room` was -inf and every via's depth was the full diameter; the in-loop rounds then undid each escape move
  because each one added a full-depth via. A no-tracks area that allows vias holds no copper.
- Fix: the depth uses `Packer::measured_room` (same candidate points and edge / hole / no_via limits as the site test,
  but rule-area obstacles take no room; `Projection::rule_area`). no_via keepouts stay hard (full diameter).
  Test: topo_cm1_room `a_rule_area_that_allows_vias_takes_no_room_from_a_via`.
- Known gap (count, not this branch): main's site test (`site_room_of`, the `nosite` count) still treats a via-allowed
  no-tracks area as copper, so a via under one counts "no site" with depth 0 (it counts 1, not 1 + k x share).
  Fixing the count moves every board's error count; it is its own plan item.
