# plan-via-overlap: other nets' planned vias in the plan's via site, others' corridors in the relocation

Branch plan-via-overlap, off main 3b57efab (shopping list 3-RF3; RCA reports/review-rca-20261203-1013.md §2c).

## What

(a) PLAN. A planned via's site test (`Frame::rank`, the end-site test, the `via_report` deficit and the graded
`site_price`) measured its room against fixed copper only (`Packer::site_room`); another net's planned via counted
only when it sat in the same small triangle (`site_taken`, binary). New: `Frame::pair_room` = the room the other
nets' planned vias (`vpts`) leave a via of `w` at its point: per such via `d_w/2 - (need - |pq|)` with `need` =
the larger of the two reach discs plus clearance and the drills' hole_to_hole distance (`Packer::pair_hole_need`,
the same terms as `viacut::disc_over`; both sizes, hole rules too). The site room is `min(static, pair)`, so the
deficit is the real overlap depth: a via with an overlap is a via without a site (the `via_site` count, as
`site_taken` did), graded by its depth where `[vias] site_price = "graded"`. Partners are found through a static
per-triangle set of triangles within the largest pair distance (`Frame::near_tris`), not only the vertex star
(the via-pair cut of via-room-split sees only vertex-star partners). Gated by the existing `[vias] reserve_sites`
(default true: "a via the plan puts in a triangle takes its site"); no new option. Diff-pair partners exempt.

(b) DRAWING. The via search prices a site that takes the planned room of a wire not drawn yet as a short
(`via_search_room`, `Drawer::via_room` -> `chord_room`), but looked only at the chords of wires through the via's
own triangle. New: also the undrawn wires' packed chords through the triangles sharing a vertex with it. On main qm
det s0 (VIADBG): R_EXT's planned site (137.657, 68.580) was taken by ADV_DDCSDA's via (0.644 mm apart in the plan,
both "sited"); the search moved it 0.8 mm to (137.508, 67.753) at `plan 0`, `room +0.013`, onto ADV_HPD's corridor;
HPD, drawn later, necked to 0.09 and still violates clearance there.

## Why

Planner knows all rules (memory planner-knows-all-rules): two vias closer than their discs + clearance (or
hole_to_hole) are a DRC violation the plan must price at its depth (Maley 1987 p. 32: a cut between two islands
holds both; Dayan & Dai 1993 p. 13: a via without room is a violation; Luzin-Popov 2013 p. 133: graded
S = sum k_i x_i). Reserve planned room (memory reserve-planned-room; Dayan & Dai 1991 UCSC-CRL-91-40 §6 p. 6: the
other nets act as obstacles on a net's movable points, vias included).

Where the price enters (via-room r3, reports/via-room-r3-20261203-0100.md): via discs in the edge NEED lists moved the
whole topology on qm (+32 DRC, 4x RAM). This change does not touch any need list: it enters only the per-via site
test (the `nosite` count and the graded site price), which already holds the same-triangle reservation.

## Invariants and tests

- `pair_room` = +inf for the own net, a diff pair's partner, no via size, the option off; equals the
  `disc_over` overlap (copper or hole term, the binding one) for one partner; graded in the distance.
- `near_tris` holds every triangle within `pair_reach` of the triangle (fuzz vs brute force on a random CDT).
- `chord_room` sees an undrawn wire's chord in a vertex-star triangle, not a drawn one's (unit test beside
  `draw.rs` chord_room test).
- Pattern (PROPOSED, harness/vpo_patterns.py, PNGs reports/plan-via-overlap-png/), main vs tip.
- qm det s0 vs main (copper = cached hz-runs/oct2/qm, verified bit-identical to 3b57efab), esp det s0: shorts +
  crossings not up; plan `via_site` predictions vs drawn closer (compass); every changed connection judged.

Known limits: a wire's no-site count is not repriced when a neighbour's via moves later (as `site_taken`); the
end-site cache keys on events only (as before with `site_taken`); `[vias] site_planned` (off) lane path untouched.
