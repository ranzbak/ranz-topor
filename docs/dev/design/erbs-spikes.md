# erbs-spikes (action 4, HO-E1): why the ERBS loops out and back, and the fix

**What.** 42 of 414 qm ERBS stretches (329 corners) turn back by more than 150 degrees. The RCA (qm det s0 at main
b83e6655, `TOPO_ERBS_SLEEVE=1` + `TOPO_ERBS_DUMP`, every spike corner matched to its obstacle point, label and detour)
finds three mechanisms. None is the tip radius itself: a tip of a long pin-row cut counts the items that cross that
cut between its root and the wire, which is room the wire must keep. The defects are in how the rough path and the
settle step treat those tips.

| | mechanism (code) | qm stretches | example |
|---|---|---|---|
| M1 | `rough_path` (erbs.rs:738-741): two `From` detours from one base are taken as "on one ray" and looped far one first when the near one is up to 2 MERGE = 40 nm off the far one's leg. The sleeve walk decides sides with `ON` = 0.5 nm (erbs.rs:869). Between 0.5 and 40 nm on the backward side the walk passes the near point on the side the order did not assume, so the class winds once round it: the funnel goes out to it and back. Long pin-row fans put many tips from one base on almost one ray. | 21 (67 corners sit on such a near point) | JS_MOSI st 229: 3 such pairs, 0.0-0.04 um off the leg, are exactly its 180-degree corners |
| M2 | A `From` detour (erbs.rs:1288-1289) loops round its tip even when the tip already lies on its label side. Two sources: the sided-via label (erbs.rs:1279-1280) overrides the crossing's label; a wrap tip whose nearest band piece already has it on its side. The loop adds a whole turn. | 9 (all 9 stretches with such a point spike; 298 points) | FPGA_UART1_RTS st 299: the band crosses the long cut 30122 twice before the planned via F363; the tip at 0.434 mm from the via vertex gets the via's label R, lies 2 um right of the band, and is looped anyway |
| M3 | `settle_pushes` rule 1 (erbs.rs:1035-1094) drops opposite pushes only when BOTH points push. A pushed tip whose spoke crosses the spoke of a kept opposite point (not pushed, on its own side) is the same contradiction, but the push stays; with rows of them the path zigzags between the two fans. | 2 large (ADV_SCL st 305: 61 corners; Net-(U1-Out_1-) st 387: ratio 2.62) + parts of others | |

**Why it is a defect.** The ERBS is a minimal-length member of the band's topology class (Dayan 1997, PDF p. 26,
printed p. 15: the ERBS keeps the spacing iff the class is routable). A loop round an obstacle that adds a turn
(M1, M2) changes the class; no member of the band's class goes out to a point and back. M3: two crossing spokes of
opposite labels cannot both be kept by any path (Dayan PDF p. 33, printed p. 22: a band that crosses a spoke goes round
its end), so that place is not routable at full spacing: a predicted violation, as rule 1 already does for two pushes.

**Fix (no option: the old behaviour is the bug).**
- M1: the "one ray" tolerance becomes the walk's own tie, `ON` x leg length (one line).
- M2: in `settle_pushes`, a `From` point that lies (beyond `ON`) on its label side does not push (it becomes `Never` and
  stays an obstacle on its side). 8 lines.
- M3: rule 1 also pairs a pushed spoke with the spoke of a kept opposite point; only the pushed one stops pushing
  (it is then a wrong-side point and rule 2 leaves it out; its violation is settled = predicted). **This reverses one
  assertion of the existing test `opposite_pushes_with_crossing_spokes_settle`** (the case "an Auto point on its own side
  ... the pushed tip keeps its loop"): today that keeps the push and silently crosses the kept point's spoke (an
  unpredicted gap); after it the band stays and the gap is predicted.

**Measured (qm det s0, rounds=1 runs=1, local, experiments; the numbers will be re-taken on the committed tip).**
| | main | M1+M2 | M1+M2+M3 |
|---|---|---|---|
| stretches with spikes / corners | 42 / 329 | 19 / 120 | 8 / 20 |
| ERBS aggregate ratio / max | 1.032 / 2.62 | 1.021 / 2.62 | 1.018 / 1.28 |
| ERBS check, unpredicted / predicted | 67 / 69 | 38 / 69 | 14 / 94 |
| octi_rescued / gap_kept | 28 / 13 | 12 / 8 | 10 / 5 |
| KiCad routing_new (ladder_diff) | 104 | 93 (noise) | 79 |
Per connection (M1+M2+M3): gone JS_CS/JS_SCK 8, JS1_5/JS1_9 10, FPGA_UART1_CTS/RTS/GND 5, JS_CS/JS_MOSI crossing 1;
new ADV_D3/ADV_D4 2, ADV_D0/ADV_D6 crossing 1, ADV_TXC-/GND short 1 (diff-pair realisation next to the changed
ADV_DDCSCL copper). Those 3 get their own RCA before the report.

**Survivors (8 stretches, 20 corners), to explain in the report, not in this change:** collinear tips exactly on the
path visited out of order (JS1_1 st 304, 5-14 um folds); opposite tips interleaved without crossing spokes (st 29,
274, 335); zero-length spokes (tip at its cut end, st 130, 338); arc / grown-feature points (st 126, 417).

**Invariants / tests.** Engine unit tests, each failing on main: M1 two `From` tips from one base 10 nm apart from
one ray (no turn > 150 degrees, the near tip not on the path); M2 a `From` tip on its label side (path = band);
M3 rows of pushed tips whose spokes cross kept opposite spokes (path = band, pushes settled). Board acceptance:
`erbs_accept` spikes on qm and bh26 det s0, KiCad DRC per connection, route.counters. Proposed pattern (PNG to the
user, not pinned): a crop of qmtech (window 140.5..146 x 108.5..122) where JS1_6's ERBS has 3 spikes on main and on
M1+M2 alone, 0 with M3.
