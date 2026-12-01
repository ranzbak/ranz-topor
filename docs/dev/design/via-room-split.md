# via-room-split: KiCad's via rules in the plan's via room and the via-pair cut

Branch via-room-split, off main f6e1069b (user decision 2026-12-01, plan:
reports/fable-vst-review-20261201-0806.md section 3). The working parts of via-site-truth
(r10/r11, verified against KiCad in vfy-via-site-truth-r14 section 4), without its "one" site test,
window points, side proxies or push terms (r7-r9, r13-r16 stay parked on that branch).

## What

ROOM (one measure of a via's room for the plan and the relocation, KiCad Board Setup ->
Constraints and custom rules):
- hole_to_hole from the via's drill to every board drill, any net, its own net's too
  (`Projection::holes`, `vias::via_hole_need`, `cutflow::hole_free`, `Packer::via_hole_k`,
  `ViaCtx::via_hole`, `Near::holes`);
- hole_clearance: the via reach (`vias::via_reach`, as on main);
- copper_edge_clearance in the plan's room (`Projection::edge_dist`; the relocation had it);
- custom clearance regions, layer-bound ones too (`Projection::via_clear`, the checker's
  `regime`: per layer the last matching region replaces the clearance, a through via takes the
  largest over the obstacle's layers);
- inside an obstacle the room is minus its depth (`cutflow::signed_free`), so the relocation's
  maximin leads out of a pad;
- the relocation keeps the lane of the wires between two wires (`viaopt::lane_table` from
  `State::edge_order`: the taut tracks lose the pass order; bh26 JS1_4|JS1_9|JS1_5);
- the drawing's `viol_kind`: touching copper (gap <= 0) is a short, as KiCad's `shorting_items`.

Readers: pack.rs `site_room_of` (plan, `[vias] site_test` static semantics as on main),
cutflow `point_free` (static site point, CM1), viaopt `gap_at` / `deficit_cost_k` (relocation).

PAIR (the plan's via-to-via cut): two planned vias of other nets with nothing crossing between
them keep the larger of their discs' clearance and hole_to_hole (`viacut::disc_over`,
`Packer::pair_hole_need`), priced in `Frame::via_over_each` when the crossers' cut has no item;
a diff pair's two vias are no such pair (they stay coupled). Fix of qm ADV_DDCSCL|ADV_DDCSDA
(two forced vias 0.37 mm apart).

## Why

The plan called sites legal that KiCad's DRC flags (hole_to_hole on qm, edge, regions), and the
relocation priced a via next to a wire whose lane it had lost. All are KiCad rules: no option,
graded as before (no cutoff). Maley 1987 p. 32 (a cut between two islands), Dayan & Dai 1993 (a
cut holds the widths and clearances of the wires crossing it), Polubasov 2001 p. 4 (a layer
change lies between its two crossings).

## Invariants and tests

Each rule has a fixture where it binds (killing tests): viaopt `a_board_drill_binds...`,
`a_clearance_region_binds...`, `a_via_keeps_the_lane...`; topo_via_room hole_to_hole / hole
clearance / edge / layer-bound region; loop_local relocation vs a drill; draw `viol_kind`; PAIR:
topo_via_room `disc_over_*`, topo_cm1_room `the_via_pair_cut_keeps_hole_to_hole...`. Approved
patterns cross_via_squeezed, via_pair_room, via_band_side stay green.

Acceptance (user 2026-12-01): 0 via_site violations on vias the plan called sited; KiCad
shorting_items + tracks_crossing per board (qm/esp/bh26 det s0, diff pairs apart) vs main; the
approved patterns and the release suite green; losses judged per connection, no gate.
