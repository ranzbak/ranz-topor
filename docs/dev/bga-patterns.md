# BGA fan-out test patterns

Four small 4-layer boards with one 6 x 6 BGA, each with a known optimal fan-out, and the user's BGA rules R1-R7
(2026-11-12). Generator and checker: `harness/bga_patterns.py` (its module docstring has the construction). This page
is the reference text of the generated `scratch/bga-patterns/README.md` (git-ignored, with the boards and PNGs).

- Generate: `python -m harness.bga_patterns [OUT]` (default `scratch/bga-patterns`). Each pattern: `problem/` (balls,
  destination rows, planes; nothing routed), `reference/` (expected copper), `alternative/` (a real layout the
  expected answer rules out, if any), `expected.json` (per ball: net, ring, escape layer, vias, cell, destination;
  per-net reference lengths), `<name>.png` (problem | expected | zoom | alternative or channel arithmetic).
- Route: `tools/route_board.sh <reference board> <out>` at the defaults (TopoR loop, `[rules] fab_profile = "board"`:
  the board's own rules; the VALIDITY line must say valid). A run at `fab_profile = "jlcpcb_1oz"` is invalid for these
  patterns (its floors change the channels) and is a control only.
- Compare: `python -m harness.bga_patterns analyse <name> <routed.kicad_pcb> <out.png>`.

Status: NOT in the test suite; the PNGs await the user's approval (since 2026-11-12).

## Survey of the hand-routed BGAs (router-test-designs)

| Board (copper layers) | BGA | pitch / pad | rules (min clearance / tracks in BGA) | via | hand fan-out |
|---|---|---|---|---|---|
| HaasoscopePro ADC (10) | IC5 BGA484, IC1 BGA256 | 1.0 / 0.50-0.53 | 0.089 / 0.089-0.152 (2 tracks per channel) | 0.40/0.20 | via-in-pad on almost every ball (IC5 347, IC1 215); IC1 outer 2 rings ~1/3 on F.Cu |
| Zynq SoM (8) | U2 CLG484 | 0.8 / 0.406 | 0.09 / 0.10-0.12 (1 per channel) | 0.35/0.20 | ring 0: 56 F.Cu; ring 1: 34 F.Cu / 29 dog-bone; ring >= 2: dog-bone at the cell centre (230 of 302 vias at (0.5, 0.5) pitch) |
| Zynq SoM | U1 BGA96 (DDR3), U7 BGA153 0.5 mm (eMMC) | 0.8 / 0.42; 0.5 / 0.35 | same | 0.35/0.20 | U1 via-in-pad; U7 mostly NC, ring 0 out on the bottom layer |
| ButterStick (8) | U4 caBGA381 | 0.8 / 0.40 | 0.089 / 0.089-0.12 | 0.40/0.20 | via-in-pad 329 of 331 |
| ButterStick | U11/U12 BGA96 (DDR3) | 0.8 / 0.40 | same | 0.40/0.20 | mixed via-in-pad and dog-bone at the cell centre |
| Glasgow revD1 (6) | U8 BGA256; U11/U12 BGA24 1.0 mm | 0.8 / 0.32; 1.0 / 0.32 | 0.09 / 0.09 (2 per channel) | 0.30/0.20 | rings 0-4 about half on F.Cu, rest via-in-pad |
| ThunderScope 5.3 (6) | U18 CSG325 | 0.8 / 0.35 | 0.127 / 0.127 (1 per channel) | 0.406/0.203 | ring 0: 36 top; ring 1: 18 top / 28 dog-bone; ring >= 2 dog-bone at the cell centre, out on Int3 / bottom |
| ULX3S (4) | U1 CABGA381 | 0.8 / 0.40 | 0.127 tracks, measured gaps >= 0.127 (no .kicad_pro) | 0.419/0.20 | outer ring 45 F.Cu / 17 dog-bone, 2nd ring 32 F.Cu / 28 dog-bone, ring >= 3 dog-bone at the cell centre (180 of 265), mostly on the outward diagonal (137 out / 19 in), out on B.Cu / In2 |

Two families: via-in-pad (HaasoscopePro, ButterStick U4, Glasgow, Zynq U1) and dog-bone to the cell centre with the
outer 1-2 rings on the top layer (ULX3S, ThunderScope, Zynq U2). The second is the TopoR cell model (Luzin p. 4) and
what these patterns teach. Ring = distance from the array edge; "dog-bone" = a via 0.3-0.75 mm from the ball centre;
measured on read-only copies.

## Rules (every `.kicad_pro`)

- 4 copper layers, KiCad layer types all signal: topor's default roles F.Cu signal / In1.Cu GND / In2.Cu power / B.Cu
  signal (`plugin/topor/layers.py`), so only F.Cu and B.Cu route.
- The unrouted problem of bga_plane_balls shows 2 isolated_copper (the planes before any via reaches them).
- Net class Default = Board Setup minimums (no necking, no via-size trap): see each pattern.
- Destinations: PTH pads 0.6 / 0.3 at 1.0 mm in a row on each side, ordered like the escape lines (no forced crossing,
  no forced via). Price = mm + 25 mm per via. Copper to edge 0.50, hole clearance 0.20.
- U1 has an F.CrtYd rectangle half a pitch around the outer ball centres; only bga_neckdown has a .kicad_dru.

## The user's BGA rules (2026-11-12) and how `rule_faults()` checks them

Every expected answer has 0 faults (asserted when generating); the PNG of a routed board marks each fault in magenta
(circle = ball, x = R1 / short spot, square = R2 / R3 via) and lists them by rule in the footer.

- **R1** no trace passes through or over another ball's via. Every track segment (real width) against every via of
  another net (vias are on all layers): copper gap < the clearance that applies (net class, or the courtyard rule) =
  fault; gap <= 0 = drawn overlap (a short).
- **R2** a dog-bone via sits at the centre of the open space between 4 balls (max clearance), never near the pad. A via
  inside the BGA box that serves a ball (nearest ball of its net within one pitch) must be within 0.05 mm
  (`VIA_CENTRE_TOL`) of an open-space centre.
- **R3** dog-bones point outward from the package centre per quadrant (top-left quadrant -> up-left, ...). The sign of
  (via - ball) on both axes must equal the sign of (ball - package centre) (`outward_dirs()`).
- **R4** one via per plane ball (GND / PWR), no shared vias. Every plane ball needs a via of its own; a via within reach
  of two plane balls that have no other via = shared. Refined by the user 2026-11-13: under a BGA a shared plane via
  is a last resort, not forbidden; topor's `[planes] share_vias = "outside_bga"` (default) prices it with
  `[planes] bga_share_cost` (100 via prices). The checker still counts every share as an R4 fault.
- **R5** via style is a production option: dog-bone by default, via-in-pad only with `[vias] via_in_pad` (default
  off). A via within `VIA_CENTRE_TOL` of its ball centre is via-in-pad: a fault while the option is off.
- **R6** a .kicad_dru courtyard rule (neckdown) may relax width / clearance inside the BGA. The checker uses its
  clearance for every pair of which one item touches U1's courtyard, as KiCad does; kicad-cli DRC is the judge.
- **R7** signals on the plane layers (In1 / In2 of a 4-layer board) are allowed but very costly; expected answers
  never use them.
- **short** copper of two nets touching on one layer (shapely: track-track, track-pad, via-pad, via-via; track-via is
  R1), plus every KiCad DRC shorting_items of the routed board.

**Odd arrays (R3, centre row / column):** a ball on the centre column of an odd array takes the outward diagonal of a
clockwise pinwheel (top half -> up-right, right half of the centre row -> down-right, bottom half -> down-left, left
half -> up-left, the centre ball up-left); the checker accepts either outward diagonal for such balls. The 6 x 6
patterns have no centre row / column.

**Not built yet (user question):** a 7 x 7 / 8 x 8 array is the first size where one layer cannot escape everything
even with one track per channel (Luzin p. 1: 4(n-1) channels vs (n-2)^2 inner balls: 24 < 25 at n = 7, 28 < 36 at
n = 8), so "outer two rings on top, the rest dog-bone" becomes the optimum and the first interesting via_in_pad case.
0.5 / 0.65 mm pitch is the fine-pitch case (eMMC / LPDDR, Zynq U7) where no 0.40 via fits between four balls (0.5 x
sqrt 2 = 0.71 mm diagonal), so only via-in-pad or micro vias work: a pattern whose answer depends on via_in_pad.

## bga_one_layer: 6 x 6, 1.0 mm, one track per channel: everything escapes on F.Cu, 0 vias

**Rules.** pitch 1.0, pad 0.5 (round SMD), track 0.15, clearance 0.15, via 0.4 / 0.2. Sources: pitch / pad:
HaasoscopePro IC5 (BGA484) and IC1 (BGA256), 1.0 mm, 0.50 / 0.53 mm pads; track / gap 0.15 / 0.15: Luzin & Polubasov
2008 PDF p. 2 example (one track between two balls); via 0.40 / 0.20: HaasoscopePro Board Setup minimum and BGA vias.

**Channels.** Between two balls: gap 0.5, one track needs 0.45 -> 1 track. Between two vias one pitch apart: gap 0.6
-> 1. Via in a cell: 0.2571 mm to the four balls.

**Expected.** 0 vias; reference 170.4 mm, price 170.4. KiCad DRC 0 / 0, no crossings, no detour (each net <=
reference + 1 mm).

| ring | balls | escape layer | vias |
|---|---|---|---|
| ring0 | 20 | 20 x F.Cu | 0 |
| ring1 | 12 | 12 x F.Cu | 0 |
| ring2 | 4 | 4 x F.Cu | 0 |

**Why.** One track fits between two balls (gap 0.50 >= 0.15 + 2 x 0.15). A 6 x 6 has 20 peripheral channels and 16
inner balls (Luzin p. 1: 4(n-1) >= (n-2)^2 up to n = 6). Per side: ring 0 straight out (5), the 3 ring-1 balls of the
side to their outward-diagonal cell and up its channel, the centre ball of that side up the one free channel between
ring 1 and through ring 0. Every channel holds one wire, no wire crosses, no via is needed, so any via only adds 25 mm
price. Any rotation or mirror of this channel assignment is equally optimal; a channel wire is not a dog-bone, so R3
does not apply to it. The destination rows connect on every layer, so B.Cu is possible at 1 via per wire but never
forced.

**Alternative (ruled out).** Outside-in practice: the 4 centre balls dog-bone to B.Cu: 4 vias, 170.4 mm, price 270.4.
The "outer two rows on top, inner balls via" habit of big BGAs adds 4 vias and no length here. It breaks no rule, it
is just 4 vias more than needed. TopoR's "every ball except the outer rows its own via" (Luzin p. 4) is read as the
fallback when channels run out.

**KiCad DRC.** problem 0 / 36, reference 0 / 0, alternative 0 / 0. **Validity:** valid.

**Last recorded topor run** (2026-11-12, M0v, board rules): matches the expected answer: 36/36 on F.Cu, 0 vias, 0
rule faults, DRC 0, 170.4 mm.

## bga_plane_balls: Plane balls: one via per ball into its plane, no trace; signals on F.Cu

**Rules.** As bga_one_layer (pitch 1.0, pad 0.5, track 0.15, clearance 0.15, via 0.4 / 0.2); the 4 centre balls are
GND (plane on In1.Cu), the 4 corners of ring 1 are VCC (plane on In2.Cu). The plane nets are power nets by name only
(same 0.15 mm stub as the signals, net class Default).

**Channels.** As bga_one_layer.

**Expected.** 8 vias; reference 97.1 mm, price 297.1. KiCad DRC 0 / 0, no crossings, no detour.

| ring | balls | escape layer | vias |
|---|---|---|---|
| ring0 | 20 | 20 x F.Cu | 0 |
| VCC | 4 | 4 x plane (via only) | 4 |
| ring1 | 8 | 8 x F.Cu | 0 |
| GND | 4 | 4 x plane (via only) | 4 |

**Why.** The plane is the terminal (planes-are-terminals): a plane ball needs exactly one via into its plane and no
trace beyond it. Each plane ball gets its own via (R4; BGAs are power hungry: short paths to the plane) at the
centre of the open space on its outward diagonal (R2: 0.257 mm to each ball, never next to the pad, solder wicking;
R3: the 4 GND balls into the 4 diagonal cells round the centre cell, the 4 VCC corners to the cells at the array
corners; Luzin p. 4: own via per ball, no jumpers between neighbours, short stub). The signal balls keep the
bga_one_layer channels (the centre is power now, Luzin p. 3 fig. 7), so they stay on F.Cu with 0 vias; no wire passes
within clearance of a foreign via (R1). With via_in_pad (R5) the stub would be 0.

**Alternative (ruled out).** Shared GND via: the 4 centre balls on one via in the centre cell: 5 vias, 97.1 mm, price
222.1. One GND via instead of 4 (-75 mm price), but four balls hang on one barrel (R4); its stubs also point into the
package centre (R3). Checker: R3 1, R4 4.

**KiCad DRC.** problem 2 / 34, reference 0 / 0, alternative 0 / 0. **Validity:** valid.

**Last recorded topor run** (2026-11-12, M0v, board rules): 36/36, DRC 0, 6 vias (expected 8), faults R2 5, R3 4, R4
4. The four centre GND balls shared one via (R4); the VCC corner vias sat 0.36 mm off the open-space centre (R2),
three pointing the wrong way (R3); B4 left on B.Cu through an off-centre via. Genuine router faults (the rules
matched). Not re-run since `[planes] share_vias = "outside_bga"` (2026-11-13).

## bga_dogbone: 6 x 6, 0.8 mm, no track between balls: ring 0 on F.Cu, 16 dog-bones to B.Cu

**Rules.** pitch 0.8, pad 0.4 (round SMD), track 0.15, clearance 0.15, via 0.4 / 0.2. Sources: pitch / pad 0.8 /
0.40: ULX3S U1 (CABGA381), ButterStick U4 (caBGA381); via 0.40 / 0.20: ButterStick, ~ULX3S 0.419 / 0.20, ThunderScope
0.406 / 0.203; track / gap 0.15 / 0.15 (6 mil, the common low-cost fab class) instead of those boards' 0.127 / 0.127,
so that no track passes between two balls (the zero-channel case).

**Channels.** Between two balls: gap 0.4, one track needs 0.45 -> 0 tracks. Between two vias one pitch apart: gap 0.4
-> 0. Via in a cell: 0.1657 mm to the four balls.

**Expected.** 16 vias; reference 184.1 mm, price 584.1. KiCad DRC 0 / 0, no crossings, no detour.

| ring | balls | escape layer | vias |
|---|---|---|---|
| ring0 | 20 | 20 x F.Cu | 0 |
| ring1 | 12 | 12 x B.Cu | 12 |
| ring2 | 4 | 4 x B.Cu | 4 |

**Why.** No track fits between two balls (gap 0.40 < 0.45): ring 0 encloses every inner ball on F.Cu, so each of the
16 inner balls needs one via (proved minimum). R2 + R3 fix each via: the open-space centre on the ball's outward
diagonal (the only spot a 0.40 via fits, 0.166 mm to the balls). A quadrant's 4 vias fill its 2 x 2 corner cells and
the centre cross of cells stays free; on B.Cu no track passes between two vias one pitch apart, so 3 of them run
straight out and the innermost one (C3, C4, D4, D3) leaves through one arm of the free centre cross. Every B.Cu wire
stays in the lanes between balls and keeps clearance from every foreign via (R1). In1 / In2 are planes, so the inner
balls escape on B.Cu (R7).

**Via-in-pad (R5) is not a variant here**: the 12 ring-1 vias in their balls would form a closed fence (0.40 gap <
0.45) on every layer of a through via, so the 4 ring-2 balls could not escape without blind / micro vias; with the
neckdown rule F.Cu alone escapes everything (bga_neckdown). A meaningful via_in_pad case needs 7 x 7 / 8 x 8.

**KiCad DRC.** problem 0 / 36, reference 0 / 0. **Validity:** valid.

**Last recorded topor run** (2026-11-12, M0v, board rules): topology right (ring 0 on F.Cu, 16 vias, inner balls on
B.Cu, DRC 0, 181.0 mm), faults R2 16, R3 4: all 16 vias 0.35-0.43 mm off the open-space centre, overlapping their own
ball pad; C3, C4, D3, D4 pointing the wrong way. At board rules a 0.4 via fits the cell centre (0.566 - 0.20 - 0.20 =
0.166 >= 0.15), so this is a placement fault, not a rule effect.

## bga_neckdown: bga_dogbone + a .kicad_dru BGA neckdown rule: one track per channel, everything on F.Cu, 0 vias

**Rules.** bga_dogbone's board (pitch 0.8, pad 0.4, net class 0.15 / 0.15, via 0.4 / 0.2) plus a .kicad_dru next to
the .kicad_pro:

```
(version 1)
(rule "BGA neckdown"
  (condition "A.intersectsCourtyard('U1')")
  (constraint track_width (min 0.1mm) (opt 0.15mm))
  (constraint clearance (min 0.1mm)))
```

**Channels.** Between two balls: gap 0.4, one track needs 0.35 -> 1 track. Between two vias one pitch apart: gap 0.4
-> 1. Via in a cell: 0.1657 mm to the four balls.

**Expected.** 0 vias; reference 181.6 mm, price 181.6. KiCad DRC 0 / 0, no crossings, no detour.

| ring | balls | escape layer | vias |
|---|---|---|---|
| ring0 | 20 | 20 x F.Cu | 0 |
| ring1 | 12 | 12 x F.Cu | 0 |
| ring2 | 4 | 4 x F.Cu | 0 |

**Why.** The courtyard rule lowers the clearance inside U1's courtyard to 0.10 mm (R6): a 0.15 track passes between
two 0.40 balls at 0.8 mm (0.125 mm each side), one track per channel, so the 6 x 6 escapes on one layer like
bga_one_layer: 0 vias. No neck is needed (the rule's opt width 0.15 fits; a 0.10 neck would be equally legal).
Outside the courtyard the net class 0.15 clearance holds again: the wires leave at 0.40 mm spacing and turn 45
degrees one after the other (0.10 mm stagger) so neighbours stay 0.20 mm apart.

**Alternative (ruled out).** bga_dogbone's answer (16 dog-bones), what a router that ignores the courtyard rule must
do: 16 vias, 184.1 mm, price 584.1. DRC clean and R1-R7 hold, but 16 vias more than needed.

**KiCad DRC.** problem 0 / 36, reference 0 / 0, alternative 0 / 0, reference without the .kicad_dru 40 / 0.
**Validity:** valid; note: the region track_width of the custom rule is not modelled (one track_width per net) and
not needed by the expected answer.

**Last recorded topor run** (2026-11-12, M0v, board rules): matches the expected answer: 0 vias, 36/36 on F.Cu, DRC
0, 0 rule faults, 181.2 mm. The earlier claim "neckdown routes bga_dogbone's way" was a fab-floor effect: with the
region clearance 0.10 no longer floored to 0.15 the channels open.

## Open questions for the user

- Approval of the four patterns (PNGs) before they enter a suite.
- bga_dogbone, the innermost vias: expected path for C3 is right along the lane between rows B and C, then up between
  columns 3 and 4 (1.77 pitch); the straight 45-degree line under ball B3 is 0.28 mm shorter and also legal (B.Cu
  under an F.Cu ball). The checker accepts both (detour bound reference + 1 mm). Which is expected?
- The 7 x 7 / 8 x 8 and fine-pitch patterns (above): build them?

The R1 shorts and R2/R3 faults of the earlier galleries (ef43e25 / 64d3c06) came from the default fab
profile's floors at the time (0.20 mm tracks do not fit between 0.5 mm-gap balls); those runs were invalid.

## Literature

- Luzin & Polubasov 2008, 'TopoR: routing PCBs with BGA components' (docs/literature/luzin2008-topor-bga.pdf), PDF
  p. 1 (journal p. 44): an n x n array has 4(n-1) channels on its periphery and (n-2)^2 inner balls; one layer
  suffices while 4(n-1) >= (n-2)^2, i.e. up to n = 6 (at n = 7 one channel is missing); a fanout via guarantees no
  blocking with enough layers, but not on one layer
- Luzin & Polubasov 2008, PDF p. 2 (journal p. 46): pitch 1 mm, pad 0.5 mm, track 0.15 mm, gap 0.15 mm -> one track
  passes between two balls; outside-in, each layer takes two perimeters plus four inner balls; balls tied to ground /
  power planes by vias need not be brought to the periphery
- Luzin & Polubasov 2008, PDF p. 3 (journal p. 47): power and ground balls in the centre of the package simplify
  routing (fig. 7)
- Luzin & Polubasov 2008, PDF p. 4 (journal p. 48): TopoR's BGA model, fig. 9: a via cell is the area between four
  neighbouring balls, every used ball except the first row has its own cell; requirements: avoid jumpers between
  neighbouring balls, every ball (except the outer rows) its own via rather than another ball's via of the same net,
  vias outside the package where possible; lengthening the piece from ball to via is very undesirable because it can
  block neighbouring balls
- TopoR 5.0 help (docs/literature/eremex-topor50-help.txt, page 2/bga.htm and 4/bga.htm): BGA components are
  recognised; the smallest via is chosen automatically; one rule for the pad layer and one for the other layers;
  warning 3005 when a via does not fit between the pads; rectangular grids only
- TopoR 6.3 User Manual (docs/literature/eremex2017-topor63-user-manual.pdf) p. 75 'Routing BGA Components' (same rules
  as 5.0) and p. 65 (nets to internal plane layers get fanouts only)
- Haas 2026, BGA memory bus (docs/literature/haas2026-bga-memory-bus.pdf) PDF p. 2: the fanout engine offers every
  ball a stub on its layer or a dog-bone via to the other layer
- KiCad 10 PCB Editor manual, 'Custom design rules' (the neck-down example uses A.intersectsCourtyard('<ref>') with
  track_width / clearance constraints); conditions are tried for (A, B) and (B, A) (pcbnew/drc/drc_rule_condition.cpp
  EvaluateFor)
- Memories planes-are-terminals (an own-net plane is a terminal like a pad, vias on it always allowed) and
  power-via-rules (smallest Board Setup via with pi x drill >= trace width)
