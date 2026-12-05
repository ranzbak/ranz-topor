# erbs-clear (action 5): the band's own necks are drawn

## RCA (qm det s0, main 86ca588e, every band whose any-angle form fails the joint's static check)

27 bands fail `Drawer::realise` in the joint commit (joint.rs:239); 10 touch only vias (action 7), 17 a pad.
The 17 pad bands, by why the copper misses the pad (ERBS dump + drawn check, per band):

| class | bands | what happens |
|---|---|---|
| **W: width mismatch** | 122 U9:3 (50 um), 86 U7:21 (4.5 um); 6 U1:7 (50 um) was a plan pass neck, see Result | radii necks the cut's tips (`cut_tips`, radii.rs:740-752, `w_tip` = neck when the cut is over-full at nominal but fits necked, squeeze 0). The ERBS bends at those tips and `check_layer` judges the segment at that width (erbs.rs `seg_w`): clean. `realise` draws nominal (draw.rs:5684) and its only fallback is the plan's pass necks (`plan_neck`, draw.rs:5745), which do not cover a cut the plan did not neck (or there is no plan neck): static fail. |
| O: over-full cut (plan-predicted) | 189, 478, 140, 484 | squeeze > 0 on a cut of the stretch; the ERBS reports it predicted. Not an ERBS miss. |
| X: pad exit | 6 U1:5 | exit feature; still 31 um at the floor width. Predicted. |
| S: settled push (two-cut over-full) | 196, 371, 361 (USB1:23), 482, 324, 182 | `settle_pushes` rule 1 (erbs.rs:1055): an opposite tip lies inside the pad's clearance zone (measured: -6 to -103 um), the plan's room model does not see two-cut squeezes. Predicted; depth matches the over-full on 4, deeper on 324 (160 vs 48 um) and 182 (168 vs 103 um). |
| S': settled without over-full | 156 USB1:20 (56 um), 361 BT1:2 (2 um) | rule 1 fires on crossing spokes although every crossing tip lies outside the pad's clearance zone (+319, +1268 um): one grown point dropped, the path cuts the hull's corner. |
| G: unpredicted gap | 451 ADV:35 (16 um), 186 U7:1 (37 um) | 186: a back-turn spike (action-4 residue); 451: an opposite tip inside the grown hull, no spoke crossing, so not marked predicted (two-cut over-full again). |

So the brief's "tolerance / width mismatch" is one class (W, 3 bands); 12 of 17 are over-full rooms the ERBS already
reports as predicted (O, X, S, G-451), and they cannot become clean by the ERBS alone (plan room model, out of scope).

## Decision (lead 2026-12-05): option C, an honest ERBS check, no copper repair

A first version drew the band's own necks (`realise`'s neck fallback with zones at the ERBS's necked points). It
worked on qm (band 122 left the static list), but it is a neck the P2 plan never decided: a draw-time neck, against
DR-11 / FF-2 (code-health 2026-12-03, pinned by `topo_draw_absorb`), and the W bands' octilinear rescue was legal at
full width (qm PVSS at U7:21, GND at U9), so the copper was not better. Dropped.

**Rule:** a cut tip is never narrower than the plan's width at the cut (`radii_layer_m`, `TipItem::floor = x.w`, the
nearest pass's `pass_w`; the floor where the plan necked). A cut that fits only below it is over-full: its squeeze is
a predicted violation, so the ERBS report says what the drawing will meet (Dayan 1997 PDF p. 26: the ERBS keeps the
spacing for the widths the spokes used; Popov & Popov 2012 PDF p. 3: the drawn width must be the one the spacing
assumed). The real fix is in the plan: **NECK-PLAN** (PL-5 / DR-11), the plan necks where the sheet cut needs it.

## Result (qm det s0, local slot)

Copper moves (hash 71022c15... -> a9b6d235...; 36 nets): every cut radii had necked (over-full at nominal, fits
necked) now lays its tips out at the plan's width, so the ERBS bends elsewhere there. 38 stretches differ in the ERBS
dump (35 moved paths, most in the ADV7511 / U7 / U9 pin rows; 27 gain a predicted violation: squeezes the
report hid before). 14 nets moved without an ERBS change: knock-on of the joint/drawing next to moved bands (0.26-2.95
mm). Joint: `rejected_static` 12 -> 16, `octi_rescued` 10 -> 18 (one det run; not a gain or loss claim).

The W bands: 122 (GND, U9:3) now predicted (87.7 um against the pad); 86 (PVSS, U7:21) now reported, but as an
`erbs_gap` (5 um): its tip is held at U7:22's corner by the over-full cut U7:22|via, and U7:21 is no party of that cut,
so check_layer does not predict it; side effect: its gap flag keeps a 0.15 mm ERBS overlap with band 193 (`gap_kept`),
no kicad-cli DRC error there. 6 (USB_VBUS, U1:7) unchanged: its 0.09 tip is the plan's own pass neck (`x.w`), so not a
W band; its static miss is the plan neck's drawn zone (NECK-PLAN). Gap flags flip on 2 stretches: 86 (above) and 186
(MAX_SCLK, U7:1, class G) whose violation is now predicted.

## Invariants / tests

- `w_tip == w` of every cut item: the ERBS check judges every segment at the plan's width.
- Engine test `tests/topo_erbs_clear.rs` (qmtech crop u7pvss): the PVSS band's violation against pad U7:21 is in the
  ERBS report (5 um, `erbs_gap`). Main: nothing reported (the segment was judged at the 0.09 mm necked tip).
