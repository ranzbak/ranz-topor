# plan-via-overlap: relocated vias respect undrawn corridors of the vertex star; plan report counts planned via pairs

Branch plan-via-overlap, off main 3b57efab (shopping list 3-RF3; RCA reports/review-rca-20261203-1013.md §2c).

## What (shipped)

(b) DRAWING, default, no option. The via search prices a site that takes the planned room of a wire not drawn
yet as a short (`via_search_room`, `Drawer::via_room` -> `chord_room`), but looked only at the chords of wires
through the via's own triangle. New: also the undrawn wires' packed chords through the triangles sharing a vertex
with it. On main qm det s0 (VIADBG): R_EXT's planned site (137.657, 68.580) was taken by ADV_DDCSDA's via (0.644 mm
apart in the plan, both "sited"); the search moved it 0.8 mm to (137.508, 67.753) at `plan 0`, `room +0.013`, onto
ADV_HPD's corridor; HPD, drawn later, necked to 0.09 and still violates clearance there. With (b) that site prices
as a short and the via stays clear of HPD.

(a) PLAN, report only. `Frame::pair_room` = the room the other nets' planned vias (`vpts`) leave a via of `w` at its
point: per such via `d_w/2 - (need - |pq|)` with `need` = the larger of the two reach discs plus clearance and the
drills' hole_to_hole distance (`Packer::pair_hole_need`, the same terms as `viacut::disc_over`; both sizes, hole
rules too). Partners are found through a memoised per-triangle set of triangles within the largest pair distance
(`Frame::near_tris`), not only the vertex star. Own net and diff-pair partners exempt. It enters `via_report`'s
`deficit` (plan.json), so the plan's via-site prediction sees the real overlap depth; it does not price anything.

## Not shipped (measured, parked)

- v1: `pair_room` in the site test (`rank`, end-site, `nosite` count, gated by `reserve_sites`). qm det s0 vs main:
  DRC 70 -> 78, shorts 3 -> 9 (RTS/CTS, PS2_CLK1/VIN5V, DDCSDA/HPD/GND): the topology moves as in via-room r3. The
  no-site count is binary and saturates for vias already without a site in pin gaps.
- v2 (commit df317bca): the PAIR via-to-via term (`via_over_each`) also reaches partners beyond the vertex star.
  qm: DRC 70 -> 102, shorts 3 -> 5, crossings 2 -> 4, 182/325 wires changed; the new shorts are no-site pin-field
  vias (known drawing blind spots), not via pairs. Parked: an opt-in option or later, after the pin-field via
  drawing is fixed (decision for the user/lead).

## Why

Planner knows all rules (memory planner-knows-all-rules): two vias closer than their discs + clearance (or
hole_to_hole) are a DRC violation the plan must price at its depth (Maley 1987 p. 32: a cut between two islands
holds both; Dayan & Dai 1993 p. 13: a via without room is a violation; Luzin-Popov 2013 p. 133: graded
S = sum k_i x_i). Reserve planned room (memory reserve-planned-room; Dayan & Dai 1991 UCSC-CRL-91-40 §6 p. 6: the
other nets act as obstacles on a net's movable points, vias included).

Where the price enters (via-room r3, reports/via-room-r3-20261203-0100.md): via discs in the edge NEED lists moved the
whole topology on qm (+32 DRC, 4x RAM); so did v1 and v2 above, which priced the pair in the
plan's site test and via-to-via term. The shipped change keeps the plan's prices as on main and fixes the relocation
in the drawing, where the R_EXT / HPD short was made.

## Invariants and tests

- `via_report` deficit = `clamp(need - |pq|, 0, d)` for a pair of planned vias of two nets, copper or hole term,
  whichever binds (engine/tests/topo_cm1_room.rs).
- `chord_room` sees an undrawn wire's chord in a vertex-star triangle, not a drawn one's (draw.rs unit test).
- Pattern: none. The candidates (harness/vpo_patterns.py at df317bca: via pair beside a third wire, via column
  beside a bundle, via beside a QFP pin row) route with 0 DRC on main too (main's via-to-via term and site search
  detour the vias on open synthetic boards), so they do not discriminate and are not proposed.
- qm det s0 vs main (copper = cached hz-runs/oct2/qm, verified bit-identical to 3b57efab), esp det s0: shorts +
  crossings not up; every changed connection judged.

Known limits: `pair_room` partners are the planned via points of the frame (`vpts`), not drawn vias; the drawing
ring covers the vertex star only (a corridor two triangles away is not seen).
