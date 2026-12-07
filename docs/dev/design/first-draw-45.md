# first-draw-45: the first draw's octilinear form where 45° fits (A5 first-draw part)

The octilinear DP (`octi.rs`, `Drawer::octilinear`) at attempt -1 on the adopted ERBS band, its draw order, the
straightening after the drawing, and the one planned-crossing rule it shares with the lane walls (merged from
late-decisions, CB-5). Rounds r1-r11, 2026-11-21/22 (P1-P3 lead-approved r2, P4 user-approved r6, sweep default r9).
The forced (never-drop) DP is in [forced-draw.md](forced-draw.md), fork zones and oblique room in
[bundle-turn.md](bundle-turn.md), the pad-end stub price in [pad-centre.md](pad-centre.md).

## Why runs stayed free-angle (diagnosis, qmtech / esp det s0)

| family | what blocked every 45° connector | fixed by |
|---|---|---|
| F1 no chain | an octilinear taut piece had to pass the leg test; it failed, so the DP had no chain and the whole run stayed any-angle (qm 8 runs, 115 mm) | P1 |
| F2 wall | the run's own taut path crossed a strip wall (an edge an undrawn wire crosses that is not one of its portals) (qm 17 stretches, 42 mm) | P2 |
| F3 order | only reserved bands of undrawn lane neighbours (pattern K5: D1 drawn first, in the middle of the bundle) | P3 |
| F4 static | pads, holes, kept copper | stays priced any-angle, counted (layer change is the plan's: octi-fallback-layer-first) |
| F5/F6 | drawn copper only; legal, but `planned_room` priced above `any_angle` | - |
| shape | every form that fits crosses its own chord, so the whole bundle has to move (U6 pin row) | P4 |

## Rules (as built)

- **P1 the taut run is always a chain.** A taut piece counts as legal as drawn, whatever its direction (no leg test),
  but in the first draw it pays its clearance below the rule at the forced DP's price (`violation` weight; a short at
  `SHORT_FIRST` times it). Costly, not failed: a legal connector wins wherever one exists. Each octilinear piece kept
  where the leg test refused it is counted (`OctiOut::asis` / `asis_below`, a warning line per run).
- **P2 the run's own taut crossings are portals** (`[drawing] octi_own_portals`, default true). An edge the run's taut
  path crosses is no wall for that run, but only in the room the plan left free: the wall starts at the undrawn
  wire's planned crossing less the lane spacing (`neighbour_bound`'s rule, extended to non-portal edges). Only an inner
  edge of the strip's region opens; an edge the taut path crosses on both sides of a planned crossing stays a wall.
  Rejected: walls at the planned crossing itself (r2) or at the slack limit (r3a) with a graded gate: the gate bought
  room the undrawn wire had no other place for (esp USB_D+ forced 0 -> 14, drc_new 49 -> 75; slack lending 49 -> 83).
- **P2 bands are priced, not walls** (r11, 2026-11-22). On an opened edge, the ERBS of an undrawn same-layer wire that
  the taut path does not cross is a `Corridor` (reach = half widths + the larger clearance): entering it pays
  `planned_room` by depth; a leg across its centre line pays `violation x violation_amount(reach, crossed length)`
  (`corridor_cross`, crossed length `2 reach / sin(angle)` capped at the leg). Dayan & Dai 1991 UCSC-CRL-91-40 section
  8 p. 6 (a non-linear force instead of a limit); Bast, Brosi & Storandt 2020 section 4.3 p. 7 (room for later lines as
  a cost). r10's hard walls are gone.
- **Joint-loser corridors** (r10, `loser_corridors`): a leg inside a joint loser's ERBS corridor is priced like a lane
  zone, `room x length x (x + x^2)`. Graded, no wall. Drawing the losers first (mechanism C) fixed tw2 swap_vias but
  cost esp +15 DRC; it was an opt-in debug arm and is gone.
- **P3 sweep order** (`[drawing] octi_order = "sweep"`, default since r9; `"bends"` = the bend relation only).
  Staepelaere 1992 OrderSegments: a precedes b if a vertical line meets a below b (PDF p. 22); acyclic per segment,
  a topological sort gives the transformation order (PDF p. 29); each segment is pushed onto the transformed ones below
  it (PDF pp. 16, 33). Besides the bend relation (`erbs::precedes`), two consecutive items of a cut get "the lower one
  first" (`add_sweep`). One axis per group of wires that meet on cuts (the axis with the larger summed evidence; a
  pair under 10 % on it stays unrelated); per-pair axes mixed "lower" and "left" (r2, K5 drawn from the middle). Cycle
  break: the wire with the least unmet weight (bend pairs 1, sweep pairs their side consistency
  `|sum offsets| / sum |offsets|`), ties by given order. Bend 2-cycles stay the bends'. Measured r8: 12 fewer new DRC
  items than bends, same unconnected / vias / routed.
- **P4 step 1, S-route chord nodes** (Staepelaere PDF pp. 18-19). Every non-octilinear taut segment of at least two
  pitches gets nodes on the taut path a pitch apart (at most `CHORD_NODES` = 48 per segment), so elbows and Zs build the
  staircase close to the chord. A chord node whose stub into an own pad would be priced is no node (r10).
- **P4 step 2, straightening** (StraightenLayer, ch. 5, PDF p. 15; `[drawing] octi_straighten`, default true;
  `[drawing] straighten_passes`, default 4). `Drawer::octi_straighten` runs right after the drawing, before the
  as-drawn snapshot, over the wires in draw order to a fixpoint (at most `straighten_passes`). Per run it replaces the
  longest stretch of two or more bends that one form of its ends redraws at a lower price: straight, elbows, centred
  Zs, and Zs whose middle leg runs at clearance beside a parallel drawn segment of another net. Price on the DP's
  scale: length + `style_price` - `bundle_pull` x the length that follows a neighbour. A step is taken only where the
  whole run's price drops by more than 1 nm (a per-stretch price swapped forever on K5, r6f). An end leg keeps its
  direction and its pad anchor (`pad_leave_lost`); feet of the net's other wires stay vertices; the replacement must
  pass `refit_run` and the split guard. Report line "octilinear straightening after drawing ...".
- **P5 the taut pull keeps an octilinear leg unless the shortcut pays** (`pull_pts`): a corner next to an octilinear
  leg goes only where the shortcut is cheaper on the DP's scale (length + `any_angle`).
- **Tie floors** (r10): a bend costs at least `BEND_TIE_NM` (1 um) per 45 degrees, the jog penalty too, so at
  `bend_mm = 0` a staircase loses the tie against its elbow.

## The planned crossing of an undrawn wire (late-decisions, CB-5)

One function `Drawer::planned_x(pass, layer)` serves the P2 gates and walls (`open_strip`) and the lane walls
(`neighbour_x`, `planned_pass_point`, `neighbour_bound`, `neighbour_fork`): anchor = the packed nominal point
`iv.nom[q] * len` when the pass is packed, else its taut crossing; then the ERBS crossing on that layer nearest the
anchor; else the anchor. Why the packed point and not the taut crossing: the taut path has zero width, so where several
wires wrap one vertex all their taut crossings lie on that vertex and the wall the plan keeps for the undrawn wire
shrinks to nothing (nested_wraps B, `neighbour_bound`'s "the bound fell behind the vertex"). The packed point carries
the lane's widths and spacings (Dayan 1997 PDF pp. 15-16). Changes copper only where a wire has no ERBS on that layer,
or where an ERBS crosses an edge twice.

## Invariants

- The DP's form is the taut run wherever no 45° connector fits; never an open wire.
- Walls stay for drawn copper, static objects, undrawn via chords and edges the taut run does not cross.
- The order is deterministic (ids, `total_cmp`); copper is identical for any thread or lane count. The joint commit
  (I1, no cascade) is untouched: reserved bands stay hard.
- Straightening: the result is legal or unchanged (`refit_run`), never longer than its price allows.

## Tests

exact.rs `octilinear_taut_piece_is_a_chain_as_drawn_priced_and_counted` (P1), `own_taut_crossings_are_portals_in_free_room`
(P2, its planned crossing from `planned_x`), `pull_keeps_an_octilinear_leg_unless_the_shortcut_pays` (P5);
topo_first_draw_45.rs: K5 (model JSON in engine/tests/fixtures/drcpat: 0 free-angle, clean) and
`u6_pinrow_long_bundle_is_one_octilinear_bundle` (P4, user-approved 2026-11-21, scratch/agent-wt/reports/first-draw-45-r2-u6-p4.png
panel 3: 0 free-angle, clean, every wire at most 0.25 mm over its reference, one bundle with a 4 mm level, neighbours
0-0.5 mm apart); the lane-order test on the `pad_rows` fixture (exact.rs, lane walls via `neighbour_x`). Debug switches `TOPO_BANDDBG`,
`TOPO_STRDBG`, `TOPO_FREEDBG`, `TOPO_RUNPROV`, `TOPO_OCTINODES`, `TOPO_ERBS_DEBUG` ([debug.md](../debug.md)); the
`TOPO_FD45_OFF` / `TOPO_FD45_ON` arms are gone.

## Open

ROOM-FROM-OCTI (the loser's room lies where its octilinear form goes, not its any-angle ERBS), TW2-SWEEP (the tw2
a_band test runs under `octi_order = bends`), STAIRCASE-HUG (the DP prefers a many-bend staircase hugging an any-angle
band over a 2-bend form), PAD-EXIT-AXIS (the DP's off-axis exit price): shopping list.
