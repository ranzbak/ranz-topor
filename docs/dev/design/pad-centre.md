# pad-centre: every trace ends at its pad's centre, as KiCad's Cleanup judges it

One note for the pad-end mechanism. Merged from pad-snap (A1b), pad-centre-price, pad-centre-main (RCA), draw-via-neck
parts C and r6/r7 (2026-11-23 .. 26) and edge-clear rule A (2026-11-17). Neck widths at a pad are in
[necks.md](necks.md); copper-to-edge rules in [edge-clear.md](edge-clear.md).

## 1. What KiCad does (the spec)

- **Cleanup deletes a track wholly inside its pad.** `TRACKS_CLEANER::deleteTracksInPads` (tracks_cleaner.cpp):
  both ends hit a pad of the net and the track's `ERROR_INSIDE` polygon lies in the pad's. The polygon's round ends lie
  up to `r (1 - cos(pi/n))` inside the true ones (n rounded up to a multiple of 8): 5.35 um for a 0.1407 mm track at
  5 um max error. `geom::kicad` models that polygon (fitted to pcbnew's on 400 random tracks, every vertex within
  2 nm); `geom::kicad::track_inside` tests it against the pad's true shape. topor's tidy (tidy.rs step 2a) mirrors it.
- **Connectivity accepts any end inside the pad** (CN_VISITOR shape collision; `TestTrackEndpointDangling`: the pad
  hits the end within width / 2), so DRC reports no `track_dangling`. But the push-and-shove router links a pad only
  at its anchor (`pns_node.cpp` `NODE::addSolid` -> `linkJoint(aSolid->Pos())`): for drag an off-centre end is a loose
  joint. That is why the centre matters.
- **Measured in the real dialog** (`harness/kicad_accepts.py` pad_centre, kept as tests/fixtures/kicad_accepts,
  replayed in tests/test_kicad_accepts.py): of nine cases only the in-pad jog goes. T joins inside the pad 0.17 / 0.40
  / 0.75 mm off the centre stay, and so do off-centre ends with no host.
- **Criterion** (user 2026-11-21: "off center is not detached, the only way to know is to check the KiCad file";
  2026-11-26: every trace connects to the middle of its pad): survival of KiCad's Cleanup is the hard rule; the
  distance from the centre is a hint, a count and an optional price.

## 2. The run end: centre, or the nearest legal point in the pad (`topo::padend`, edge-clear A)

A run end on a pad is the pad centre unless the end disc there breaks a STATIC clearance (board edge, foreign pads,
holes, shapes, keepouts; the drawing's own `need_of` / `seg_clear`). Then it is the nearest point inside the pad (inset
1 um) that keeps them: push from the worst violated object by its deficit, 16-ray bisection as the fallback. None legal:
the centre (never drop prices the violation, counted). Decided once after the vias, before ERBS and drawing (draw-order
free); read by the run ends (`Drawer::run_end`), the octilinear pad-exit leg and the ERBS stretch ends. Report line
"pad ends: N track ends moved inside their pad off the centre ...". Case: fx pattern `edge_pads` (0.2 x 0.5 mm pads,
0.25 mm track, copper-to-edge 0.5: the end disc at the centre is 0.025 mm into the edge clearance).
Invariant: centre legal => anchor = centre bit for bit. Open: neck the end to the widest width that fits before the
centre fallback (the neck is decided per stretch, the anchor per end).

## 3. Leaving the pad: the octilinear DP's stub price (pad-snap, octi.rs)

- **Cause** (pattern `pad_end_centre`): the taut path's first node is a pivot round the next pin's tip corner, nearer
  the centre than `Exit::reach`, so the DP offered no axis leg; the elbow bent inside the pad, tidy dropped the
  centre stub and the track ended off centre (qmtech once 119 of 581 pad terminals).
- **Shapes.** At a pad end with an `Exit`, also the axis leg to the *leave point* (`leave_point`: the nearest axis
  point whose round end sticks out of the pad by `LEAVE_NM` = 20 um), then `connectors(leave, q)`.
- **Price** (`stub_price`, graded, costly not failed). A first / last leg whose far joint leaves a stub Cleanup would
  delete pays `stub_nm x (1 + off / extent)`, `stub_nm = min(max(4 x bend_nm, pitch), STUB_VIOL_SHARE x violation
  price)` (`OctiCfg::stub_nm`; 1 mm at the defaults; the pitch floor keeps it from going free at `bend_mm = 0`). "Would
  delete" = r6's true-end rule (joint within `w/2 - 5 um` of the outline) OR KiCad's polygon test with 1 um slack
  (r7: the polygon test alone freed an axis joint 95 um inside the tip). Every pad end, elongated or not; a branch end
  inside its own pad counts too (`own_pad_end`, r7: qmtech ADV7511KSTZ1.29's jog).
- Invariant: the DP never loses a legal shape it had (shapes and one price added).

## 4. The pad's tip, not its side (`[drawing] pad_tip_anchor`, default true; draw-via-neck C)

A stretch that ends at its own elongated pad through the pad's own spoke passes (a hook through the side gap, often
necked by the next pad: qmtech ADV_AVDD, Q3) ends at the tip's leave point instead, so the axis `Exit` shape applies
(TopoR 6.3 manual p. 71: do not stretch the wire to the pad origin). Guards: no other-net feature between the side path
and the axis leg; no other band in the swept area, across the new tail or nearer than its pitch (`band_in_way`); no
drawn or reserved copper of another net in the swept area (`drawn_inside`). Decided once, right after the joint commit
(`Drawer::tip_anchor_reserved`, every reserved end run, up to 4 sweeps to a fixpoint); a run without a reservation is
decided when drawn. Tried and rejected: r1 without the band guard (U6 pin-row ends re-anchored through the neighbours'
bands, 9 violations); r2 anchoring before the joint commit from bands alone (esp IO8_SCL lost its band to a new gap
conflict); r3 deciding in draw order (copper changed with the order).

## 5. Optional price: `[factors] pad_off_centre` (default weight 0 = off)

One end `x` pitches off its pad's centre (`x = off / (w + s)`) costs `x + x^2` units; `off` = distance from the pad
centre of the end as it will be after Cleanup (the leg's far joint when Cleanup deletes the leg). Added to the DP's
stub price, the sum capped at 0.8 of one violation unit (short > clearance > off-centre end for every weight). The fuse
(`draw::fuse_candidates`) takes the same price off a shortcut's gain (`end_mm`, `end_stub_price`). Weight 0: copper =
the price-free rule. Not reached by any weight (measured r1, 2026-11-26): trunks through their own pad; a straight run
whose planned line is offset from both pad centres (the price only moves the jog to the other pad); entries along long
thin QFP pins; forced runs with no centred legal shape. Those belong in the plan (the pad exit / escape point, decided
early), not in the drawing. Literature: Bast, Brosi & Storandt 2020 sections 3-4 and 4.3 p. 7 (room as a cost).

## 6. Counted on every run

- "pad ends off centre: N ..." (route.rs): free ends as written, before Cleanup.
- "pad_off_centre: N trace ends inside a pad of their net off its centre after KiCad's Cleanup (every kind: Terminal,
  Junction, Tee, PassThrough) ..." from `tidy::pad_end_breaches` (per pad, net, layer; hints, `PadEndBreach::hint`).
  A via end skips a segment only when the via lies in the pad.
- Board tools: `engine/examples/pad_centre.rs`; scratch/agent-wt/tools/pad_centre_check.py (`--cleanup DIR` runs the
  real dialog via tools/gui_e2e.sh and lists the hints new after it).

## 7. What Cleanup deletes on main (pad-centre-main RCA, 2026-11-27)

Real dialog, every box on (det s0): qmtech 179 items, esp 59, wiccon 0, eprom 0. **No pad-centre class**: no
track_in_pad, no merge, no off-centre end. All are one class: a short written by the never-drop pass
(`[optimize] allow_violations`), removed by `removeShortingTrackSegments` on BOTH nets, then the dangling rest of each
trace. Victims drawn legally: qm 69 items on 4 nets, esp 20 on 2. Fixture `shorting` (TOUCH / CROSS / NEAR) in
tests/fixtures/kicad_accepts pins it. Options weighed: (B) never write a short and (C) touch-free forced geometry,
both rejected; the fix is the plan side (CROSS-VS-LENGTH = option F, user 2026-11-27) plus per-class items (via
without site, pad exit over a neighbour pin, drawing loss). Found on the way: the engine's violation list can be stale
against a later pass (qmtech ADV_HPD_C vs HDMI5V: an engine short with no contact in the file), a report bug.

## 8. Tests

engine/tests/topo_pad_snap.rs (pattern `pad_end_centre`, PROPOSED until the user approves it: every pad end at the
centre, blocked axis exit, side exit, SOIC rows, square pads); topo_pad_end.rs (edge_pads, corner pad, no legal point,
legal centres stay, inset); topo_dvn.rs `no_track_survives_that_kicad_deletes_in_its_pad`,
`crop_q3_avdd_enters_along_the_pad_axis`; tests/test_kicad_accepts.py; unit tests of `leave_point`, `stub_price`
and the `pad_off_centre` price in octi.rs. PROPOSED patterns harness/dvn_patterns.py `pad_axis_entry`,
`pad_side_approach` (regression guards: neither reproduces Q3 in a small layout).
