# via-reloc-pack: the via relocation pays for unpacking and for length (root-causes action 7)

Merged 2026-12-06. The deficit price this adds to is draw-loss-shorts E
([via-band-side.md](via-band-side.md#e-relocation-prices-the-deficit-graded-very-high-no-hard-refusal)); the room
measure is in [via-room.md](via-room.md).

## What

`viaopt::relocate_vias` (draw phase, after the loop, `draw_steps::relocate_plan_vias`) moves each planned via inside
its interval, possibly to another traversal, which changes the layer of every pass in between. Before this, a move was
judged only by the via's clearance. Now a candidate site pays, in mm at the loop's factor weights (`viaopt::SitePrice`,
one price, lower wins):

1. **Deficit**: E's graded deficit at the `violation` weight.
2. **Overflow of the traversal**: the plan's capacity model (`cm_plan`, the `CapModel` and packer the loop used) with
   the via at traversal k, minus the model with the via where it is now (the `optimise` scan, apply + reprice per k,
   returned as a price through the `ViaPack` trait). Only the edge-layers whose layer the move changes, plus the two
   disc edges, are repriced. Weight: the loop search's overflow weight `overflow x max(violation / overflow, 1)`, so
   over-filling one packed edge-layer costs one predicted violation, graded by `1 + over / pitch`. Gauss-Seidel: a
   moved via is applied before the next is priced. Afterwards the model gets the plan's traversals back (it is the plan
   for `plan_vs_draw` and the compass).
3. **Room**: the `via_squeeze` factor at the site, `max(0, (2rv - g) / 2rv)`, g = the force gap (smallest gap to any
   copper, the via's own pads included, so length does not pull a via into its own pad). Linear from one via diameter
   of room to none, and on growing below a gap of 0 (r2, no cap), so a site in deficit does not lose to length alone and
   a legal site does not win by a hair.
4. **Length**: `|prev - p| + |p - next|` (`prev` / `next` = the wire's neighbouring via sites as they are now in the
   sweep, or its ends), at the `length` factor (detour-by-area scale, `(w + s) / ws0`). Dayan & Dai 1991
   (UCSC-CRL-91-40) p. 2: a movable point minimises the sum of distances to its fixed points (Weber); p. 6 §7: a via
   feels the wires of every layer it joins. `shortcut:` straight legs, not the per-layer taut leg (D&D p. 5).

The maximin gap and potential only break exact ties (1e-6 mm). No new option, threshold or gate. Both `relocate_cost`
modes get terms 2-4 (maximin keeps its own "never worse gap" rule). Case (backlog 21c, qm ADV_AVDD): the plan's
U-shaped track goes north round the pin row, but on the other layer the drawn band goes straight, so a site 1.28 mm
north adds 2.6 mm.

## Invariants

- I1: with no deficit gain to pay for it, relocation never makes an edge-layer over-full that the plan packed. Counter
  in the relocation line: `N edge-layers the plan packed are over-full after the relocation`.
- I2: the plan's own site is the zero of the overflow term.
- I3: `cm_plan` after the relocation equals `cm_plan` before (overfull list and total, bit for bit).

## Decided (lead 2026-12-05)

Length in the price, room by the existing via squeeze factor, no maximin-only tie-break. 21c may also need action 9
(in the user run the north site came from the drawing's search rung after the relocation marked the pad-exit site
tight). The 3 patterns this moved were re-pinned with user approval 2026-12-06 (vias54 `via_pair_slide`,
`via_force_relocate`, copper_pin vias).

## Tests

- `engine/tests/topo_via_reloc_pack.rs` (crop of qm round ADV7511 pin 29): `the_relocation_keeps_the_plan_packed`
  (at most 1 unpacked edge-layer; mutant without the overflow price: 2); `adv_avdd_via_at_the_pad_exit` (ignored:
  pattern pending the user's approval, printed, not pinned; `VRP_DUMP` + harness/via_reloc_pattern_png.py).
- Planned but not found in the tree: a unit test that the per-traversal price table equals a fresh `CapModel` with
  the via at k, and that the restore is bit-exact (I3).
