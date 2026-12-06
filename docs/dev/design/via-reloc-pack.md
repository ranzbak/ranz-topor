# via-reloc-pack: the via relocation pays for unpacking and for length (root-causes action 7)

## What

`viaopt::relocate_vias` (draw_phase, after the loop) moves each planned via inside its interval. It may move it to
another traversal (`*a = s.k`), which changes the layer of every pass between the old and the new traversal. Today
the move is judged only by the via's clearance (graded deficit, then maximin gap). It has no packer term and no length
term. Two prices are added to the price the sweep already compares (`cost`, the 5th member of a candidate):

1. **Overflow of the traversal.** For a via of wire `w`, the price of traversal `k` = the plan's capacity model
   (`cm_plan`, the same `CapModel` and packer the loop used) with that one via at `k`, minus the model with the via
   where it is now. That is the `optimise` scan in `refine.rs:1899` (apply + reprice per `k`), returned instead of
   being used to pick `k`. Only the edge-layers whose layer the move changes, plus the two disc edges, are repriced,
   so the price is exactly "the packer's overflow on every edge whose layer it changes". Weight: the loop search's
   overflow weight, `overflow x max(violation / overflow, 1)` (`loop_body.rs:281`); so over-filling one packed
   edge-layer costs as much as one predicted violation, graded by `1 + over / pitch` (`refine.rs:2024`).
   Gauss-Seidel like the sweep: once a via has a new traversal it is applied to the model, so the next via is priced
   against the vias as they now are. After the relocation the model gets the plan's traversals back (it is the plan
   for `plan_vs_draw` and the compass).
2. **Length.** The wire length through the via point: `|prev - p| + |p - next|`, `prev` / `next` = the wire's
   neighbouring via sites as they are now in the sweep, or its ends. Priced by the `length` factor (`reg.price(Length)`,
   the detour-by-area scale of the wire). Dayan & Dai 1991 (UCSC-CRL-91-40) p. 2: the movable point minimises the sum of
   the distances to its fixed points (Weber); p. 6 §7: a via feels the wires of every layer it joins. The legs are
   straight: `shortcut: straight legs, not the per-layer taut leg (D&D p. 5: the length bending round obstacles);
   upgrade when a leg round a both-layer obstacle mis-prices`. This is the term that prices 21c: the plan's U-shaped
   track goes north round the pin row, but on the other layer the drawn band goes straight, so a site 1.28 mm north
   adds 2.6 mm.

3. **Room** (lead 2026-12-05; r2: no cap below a gap of 0, vfy F3): the `via_squeeze` factor at the site,
   `max(0, (2rv - g) / 2rv)`: linear from one via diameter of room (free) to none and on growing below a gap of 0,
   so a site already in deficit does not lose to length alone, `g` = the force gap (the smallest gap to any copper, the via's own
   pads included, so length does not pull a via into its own pad). Length and room trade off smoothly: a legal site
   does not win by being legal by a hair.

The deficit stays as it is, converted to mm at the `violation` weight. One price, mm, lower wins; the maximin gap and
potential only break exact ties (1e-6 mm). No new option, no new threshold, no gate. Both `relocate_cost` modes get
the overflow, room and length terms (maximin keeps its own "never worse gap" rule).

## Invariants

- I1: with no deficit gain to pay for it, relocation never makes an edge-layer over-full that the plan packed.
  Counter in the relocation line: `N edge-layers the plan packed are over-full after the relocation`.
- I2: the plan's own site is the zero point of the overflow term (its price is 0 for the plan's traversal).
- I3: `cm_plan` after the relocation equals `cm_plan` before (overfull list and total, bit for bit).

## Decided (lead 2026-12-05)

Length in the price, room priced by the existing via squeeze factor, no maximin-only tie-break. Report
`vias_searched` / `vias_forced` against the base. 21c may need action 9 (in the user run the north site came from the
drawing's search rung after the relocation had marked the pad-exit site tight).

## Tests

- Unit: the per-traversal price table equals a fresh `CapModel` with the via at `k` (exact); restore is bit-exact (I3).
- Invariant: on the synthetic fixtures with vias (harness fixture set used by `topo_thick_layer` / `loop_local`), the
  new counter is 0; mutant: drop the overflow term -> the counter > 0 on the pinned fixture.
- Pattern (proposal only, not pinned): ADV_AVDD shape of 21c (pad in an SMD pin row, the plan's path leaves north
  between pins and comes back; via interval along the north stretch). Expected: via at the pad exit. Base vs tip PNG.
- Board: qm det s0 base cadb8d6c vs tip, `ladder_diff --json`, counters `plan_vs_draw`, `vias_searched/forced`,
  per-connection detours; each remaining `plan_vs_draw.0` item explained.
