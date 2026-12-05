# via-band-side: a via keeps the plan's side of every track (draw-loss-shorts M1)

Design note, branch `draw-loss-shorts` (merged main 316e86ef). Status: B, C, D, E implemented (§7); F not needed
(esp IO9_BOOT clean after B-E). Pattern `via_band_side` is APPROVED (user to the lead, 2026-11-27: "via_band_side.png
is a good pattern, lets go and fix the engine so it can handle it"); in the suite pinned to `[vias] site_price =
"graded"`, with a strict default-config xfail until VIA-SITE-TRUTH flips that default (§7.1). Evidence:
`scratch/agent-wt/reports/draw-loss-shorts-rca-20261127-1139.md`, with crop PNGs in `reports/draw-loss-shorts-data/`.

## 1. Problem

Three of the four drawing-loss connections of main (det s0: esp IO9_BOOT, qm /rtc-spi/vbat, qm ADV_BGVDD; 9 of the
11 KiCad items) are one family. A via of wire Y stands where a neighbour X's planned track runs, or where X's track
would run once it is drawn. The plan has a side for X: the triangulation order puts X on one side of Y's via. The
drawing loses that side in one of three places:

| case | where the side is lost | code (main 316e86ef) |
|---|---|---|
| esp IO9 vs +3V3 via; qm VIN5V vs vbat via | **ERBS**: X's band runs through the via disc. The feature is classed "through": "no side, so it is no obstacle", and its violation is predicted. Nothing pushes X, or the wide wire beyond X, to the planned side. | erbs.rs:1368-1373, erbs.rs:1992 |
| qm VIN5V vs vbat via | **octilinear redraw** of the kept band (joint band commit). The via must be avoided, but only triangulation edges are sleeve walls. The DP took the geometric side (south), so VIN5V crosses vbat's own B run. | joint.rs:628 `band_octi` → octi.rs:702; sleeve doc octi.rs:21 |
| qm MAX_I2S0 vs BGVDD via | **failed-wire release**. BGVDD's L1 run failed in the main pass, and the failure branch uncommits *all* ids of the wire, its placed vias included. MAX_I2S0 was drawn afterwards (erbs-long-kept, octilinear at attempt −1 against an index without the via): straight at x 138.687, through the via's site. The never-drop redraw then finds no site (VIAMISS item:2322, −0.226 mm), and FORCEVIA puts a 0.56 mm via onto MAX_I2S0. | core.rs:8625-8628 (`for id in ids { dr.uncommit(id) }`) |

Upstream, the deficit comes from the via itself:
- **Plan via relocation** (viaopt.rs:547, maximin gap) moves vbat's via 3.8 mm to a gap of −0.284 (was −0.444) and
  BGVDD's to −0.052 (was −0.406). Both moves raise the worst gap. They put the via on a neighbour's band whose far
  side may have no room.
- **The drawing's own via placement** moves the +3V3 via 72 µm into the via→ENABLE cut on esp (1.009 mm room
  against 1.041 needed; the plan site fitted with 36 µm to spare).

### 1.1 The "unrecorded wrap" of BGVDD is not an ERBS fault

`realise-L1.json` stores two polylines per ERBS:
- **`band`**: the obstacle band, with its corners on the bare feature polygons. Its distance to the BGVDD via is 0.400 mm.
- **`pts`**: the drawn centreline, offset by the half width and the clearance. It runs 0.683 mm from the via centre; the
  rule needs 0.4 + 0.15 + 0.125 = 0.675.

The ERBS result is therefore legal, and no violation is the correct record. The RCA's first reading (wrap at the bare
disc) compared `band`, not `pts`. The short comes from the failed-wire release above. **No ERBS wrap-radius change is
needed.** A unit test pins this: a band round a via keeps `pts` ≥ via r + clearance + w/2.

## 2. Literature

- Dayan 1997 (PDF p. 29, printed 18): vias are end points of rubber bands; the wires stretch round them, so every wire
  has a side of every via.
- Dayan 1997 (PDF pp. 60-61, printed 50-51, Fig. 31): via relocation is only allowed when it keeps the topology. A via
  never changes the side of a wire.
- Su & Dai 1997 (PDF pp. 2-3): the rubber-band update moves a via and makes the obstructing branches flex round it. The
  branches are pushed, never crossed. PDF p. 6, Eq. 12: via moves are constrained to the local area.
- TopoR 6.3 manual p. 65, p. 105 and p. 239: FreeStyle redraws shapes but keeps the topology. p. 179 "Shift vias": the
  shift is a metric optimisation inside the topology.

From these: the side is part of the plan, and the drawing realises it. A deficit is priced (costly, not failed), but it
never flips a side.

## 3. Design

### A. One side per (via, wire), from the plan

For a via V (of any wire) and a run of wire X whose sleeve holds V, the side `side(V, X) ∈ {left, right}` is:
1. the side the ERBS band of X wraps V on (`Stretch::wraps`, as today), else
2. the side of V's **centre** relative to X's band (`band_side(band, centre)`, erbs.rs). This holds even when the band
   crosses the disc: the band is the plan's homotopy, so the side of the centre is the plan's side.
3. If the band passes within `ε` = 1 µm of the centre, the side comes from the plan's triangle order:
   `via_side_ok_`'s chord test at the via's triangle (draw.rs:3115), recorded when the via is placed.

The map `Drawer::via_sides: BTreeMap<(ViaKey, WireId, run), Side>` is filled when the vias are placed (draw.rs
`place_vias`), and read by the ERBS (B) and by the octilinear DP (C). The cost is O(vias × sleeves through their
triangle).

### B. ERBS: a through via becomes a sided obstacle

At erbs.rs:1368, a feature that is a **via** (`FeatKind::Via`) and that the band runs through is no longer `through`. It
becomes an obstacle with every vertex on `side(V, X)` (rule A2/A3), so the band is pushed to the full rule on the plan
side. Its outer neighbours follow through the existing cut and gate machinery.
- If the cut on that side cannot hold the push, the cut is over-full. Its violation stays priced and predicted through
  the existing `settled` / over-full path: costly, not failed.
- Pads and junctions keep today's rule. A pad the plan crosses is a different event (pad exits, VIA-SITE-TRUTH).
- Option: `[drawing] via_band_side = true` (default true after measurement; false gives main's behaviour).

### C. Octilinear redraw: a via is a sleeve wall

In `octilinear` / `octilinear_dp` (octi.rs:702/768), every foreign via V in the run's sleeve with a known
`side(V, X)` adds a wall. The wall is a segment from V's centre, away from X's side, to the sleeve boundary: the
nearest point of the strip's outer edge in the direction perpendicular to the band at V. A connector leg that crosses
a wall is rejected, exactly like a crossed triangulation wall today.
- The DP's clearance test stays as it is. The wall only removes the wrong-side alternatives, so a legal leg on the
  plan side still wins when it exists.
- The same walls go to the forced DP (`forced: Some(_)`): there "the topology tests (region, strip, walls) stay".
- Option: shared with B (`via_band_side`).

### D. A failed wire keeps its vias reserved

In core.rs:8625-8628, when a wire fails in the main pass, its **track** ids are uncommitted but its **placed via** ids
(`vh`) stay committed, as reserved planned room owned by the wire (rule: reserve planned room). The never-drop pass
(core.rs ~8752) takes those vias as its sites:
- the wire's forced redraw starts from them, with no VIAMISS / FORCEVIA re-pick;
- they are released only when the forced redraw chooses another site, or when the wire is dropped by the time limit.
- r5 (verifier r1, lead 2026-11-27): never drop releases them first and places the vias again, legal sites first;
  the kept vias are only the fallback where that placement has no legal site, priced (§7.6).
- r7 (lead 2026-11-28: reserve planned room, adapt on conflict): kept vias give way to a later wire. When a main-pass
  wire fails beside kept vias, it is drawn again without them (core.rs `draw_beside_kept`); a kept set that the new
  copper takes gives its room up (never drop places it afresh), the others come back. qm real r25 (TOPO_KEPTDBG,
  hz-runs/dlsr7d): DDCSCL failed first and kept its via; ADV_SDA and DDCSDA then failed beside it, and never drop
  forced them over DDCSCL's via and across ADV_INT.
- r7, forced vias (draw.rs `force_sites`, `class_short_gives_way`): the wire's own terminal centre is a forced site
  when the interval holds it (E moved MAX_SCLK's plan site off the chord's end, so the pad centre main uses was gone),
  and an in-class forced site that shorts gives way to a legal site out of the class, else to the forced site of every
  site when that has no short. Via-in-pad policy is unchanged (plan item 5a).
- r8 (lead 2026-11-28), forced vias see planned room and price the power via rule (draw.rs `force_site_key`,
  `carry_price`):
  - Forced vias are placed before any track is drawn. So, with `via_search_room` on, a forced site in the planned
    room of a wire that is not drawn yet pays that room as a short ([`core::room_short`]), the legal search's own
    test. Det qm: DDCSCL's forced via on pad 53's centre took ADV_DVDD's pad exit, and DVDD was forced into it.
  - With the carrying-size filter on, the forced search also tries the sizes whose drill does not carry the trace.
    Each pays `x + x^2`, `x = (w - pi drill) / w`: graded, below any short. This is reported per net as
    `SHRINK_NOT_CARRYING`. bh26 USB_VBUS: only the 0.8/0.4 class via was left, and it shorted U1's pads.
- r8, never drop draws on both via sets when both are at hand (fresh placement and kept vias). It keeps the via set
  whose drawing has the smaller key: `via_set_key` of the run's violations, where a crossing of drawn copper is a
  short. A tie keeps the via-key order. qm real r25: DDCSDA's forced run on the fresh vias crossed ADV_INT.

This replaces a silent loss (a neighbour takes the room, then the forced via shorts) with a priced, visible one.
Option: `[drawing] keep_failed_vias = true`. **Removed in FF-2 (2026-12-04, user "clean slate"):** never drop places
the failed wire's vias once and draws it once by force; no kept vias, no trial drawings.
**keep-legal-vias (2026-12-05, root-causes action 8; lead: the plan owns the via point):** a wire whose main-pass
drawing fails keeps the vias phase 1 placed at the plan's site (rung `planned`); they stay in the copper and never drop
draws the wire once on them by force. Its searched (or forced) vias go with the failed drawing and never drop places them
again, as before. FF-2's re-placement of a plan-site via was a new decision after the other wires were drawn: qm ADV_CEC
(det s0, main eb8950d5) lost its plan-site via (129.573, 71.385) to a site 0.7 mm east, and its via at U3 went onto pad
15 (short); its forced run lost its band (`no_band`). A searched via is not kept: it may stand on the wrong side of a
neighbour's planned run (verifier r1: ADV_CEC's searched via 4 east of ADV_DDCSCL's run forced DDCSCL into a short).
DR-6 (draw.rs `run_ladder`): a kept via is a live via of a wire not drawn yet, so never drop meets its walls; a forced
attempt across such a wall is a candidate priced as a short against it (its wire has to cross the run), never a legal
run and never a hard refusal. Tests: `topo_via_band_side::a_failed_wire_keeps_its_legal_via`,
`a_wire_the_hook_fails_keeps_its_legal_via`.

### E. Relocation prices the deficit (graded, very high); no hard refusal

In viaopt.rs:547, the maximin objective (largest worst gap, ties by `Σ 1/gap`) becomes a **cost**, compared at the old
site and at the candidate:

`cost(site) = Σ_n P(def_n(site)) + P(beyond_n(site)) + λ·move`

- `def_n` is the deficit to neighbour n (copper, wire taut track or via) at the full rule.
- r8 (lead 2026-11-28): to a coupled diff pair's envelope wire (`ViaCtx::pair_net`), `def_n` is taken at one more clearance, priced on the same curve. The drawn pair leaves the taut envelope at its bends and pad ends. bh26: E moved ADV_CEC's via beside ADV_TXC+/-, and the drawn N half shorted it.
- `P(d) = K·(d/s)² + K·d/s` is graded and convex. K is very high: the same scale as the predicted-violation price of
  the plan, `[cost] violation`. There is no threshold.
- `beyond_n` is the part of the push on neighbour n's taut track that its own far side cannot absorb: the slack of the
  cut from n to its next obstacle, taken from the CM1 cut model already built for `via_cuts`.
- `λ·move` is a small tie-break. The move keeps the wire length (the site stays on the taut track).

A move is **kept only if the total cost drops** (strictly, by more than 1e-6 K). A move to a deficit is therefore
allowed when it is cheaper than the old site. Expected effect on qm vbat: −0.284 on VIN5V, whose north side holds U10's
pad, prices above −0.444 in open room, so the via stays. This must be confirmed by measurement, not assumed.

Option: `[vias] relocate_cost = "graded" | "maximin"` (default "graded" after measurement).

### F. The drawing's own via placement uses the same price

The site loop at draw.rs:2560-2700 (VIACAND `room`, `squeeze`) already prices room. The esp +3V3 move into the cut
(−32 µm against +36 µm at the plan site) shows the plan site was not preferred. Rule: a site whose cut deficit is
larger than the plan site's never wins on the `reach` / `plan` terms alone. This uses the same `P` as E, so it stays
one scale. It is small and is done only if B–D do not already clear esp IO9 (measure first).

## 4. Tests

| test | kind | proves |
|---|---|---|
| `test_via_band_side_graded_site_price` (tests/test_drc_patterns_e2e.py, marker drcpat) | e2e pattern | S bends round A's via, Q makes room, 1 via, DRC 0 (judge: "matches expected"), with `[vias] site_price = "graded"` |
| `test_via_band_side_defaults` (same file) | e2e pattern, strict xfail | the defaults still fail on the plan side (siteless via price); reason names VIA-SITE-TRUTH |
| `erbs_via_through_the_band_keeps_the_plan_side` (radii.rs) | unit | a via the band runs through is sided (not `through`), the centreline keeps r + clearance + w/2 on the plan side, no violation against it; option off = main (through, straight) |
| `octilinear_keeps_the_side_of_a_foreign_via` (exact.rs) | unit | the octilinear DP keeps the plan side of a foreign via (C walls); option off loses it |
| `deficit_price_is_graded_and_convex` (viaopt.rs) | unit | E's price: 0 with room, strictly growing, convex, 2 at one clearance |
| `topo_via_band_side.rs` (7 tests, engine/tests) | integration on the pattern's model | default on; pattern clean at graded; a wire failed in the main pass (test hooks "fail via wire in main pass", "fail wire drawing") is redrawn by never drop on its via kept at the plan's site (same via, 0 violations; with a 0.4/0.2 via besides the class via, main moved it); a wire whose redraw fails too, or that a cut skips, has its vias released (no orphan via) |

## 5. Acceptance (as briefed by the lead, 2026-11-27)

- qm vbat and BGVDD and esp IO9_BOOT shorts are gone (det s0).
- The det s0 ladder eprom / wiccon / esp / qm has no new detours (per connection, `detour_gt_1_5`).
- Real KiCad Cleanup (GUI harness) deletes nothing that main keeps.
- DRC by class against main, with losses analysed per connection, not gated monotonically.
- Budget: Hetzner ≤ €0.80; local det runs first.

## 6. Risks

- **B can turn a predicted "through" into an over-full cut where the plan was genuinely over-full.** Priced, not
  failed; the forced pass then draws as before. Watch the DRC class count and drawing loss per connection.
- **C walls in dense BGA sleeves may leave the octilinear DP no chain.** The taut any-angle segments are always
  available (octi.rs doc), so the run stays drawn any-angle and is counted.
- **D can block a neighbour that main drew legally through a failed wire's via site.** That neighbour then fails or
  is forced. This is the correct reading of reserve planned room. Measure the per-connection losses.

## 7. Implementation (draw-loss-shorts, 2026-11-27)

What was built, against §3:
- **A** is not a separate map. B and C take the side where they need it, by A's rules 1-2: the band's wrapped vertex
  of the via, else the side of the via centre (`via_side_of` in `erbs_stretch`; `via_side_walls` in octi.rs). Rule 3
  (triangle order when the band passes within 1 µm of the centre) is not built.
- **B** (`[drawing] via_band_side`, erbs.rs): a via the band runs through, or wraps on its inside, gets the side
  instead of a `through` entry. Its grown points carry the side with `Detour::Auto`. The cuts at its vertices take
  the via's side at the via end only, with no passed corner at such a cut (the far end keeps its own label); their
  tips keep the ordinary spoke detour (r6: an `Auto` detour at the via-end tip, r2-r5, had no fixture difference and
  cost det qm 97 → 114 DRC, esp 11 → 16; dropped, lead 2026-11-28). A first
  version also flipped the far tip. That zigzagged the path between the via's grown points and its cut tips (unit
  test), and on qm it made the ERBS 1.71× its band, against 1.06×. Fixed before measuring.
- **C** (octi.rs `via_side_walls`): per foreign live via within reach of the taut path, a wall from its centre away
  from the path, marched in 20 µm steps while inside the strip (≤ 5 mm), short of any taut crossing.
- **D** (`[drawing] keep_failed_vias`, core.rs): the main-pass failure branch uncommits only the tracks when
  `allow_violations` is on. Never drop redraws the wire on its kept vias first; if that fails, it releases them and
  falls back to main's `place_vias`. Left-over kept vias are released. The warning line counts both
  ("kept failed vias ...").
- **E** (`[vias] relocate_cost`, viaopt.rs `deficit_cost`): P(d) = (d/c)² + d/c over obstacle, edge, site and wire
  deficits, plus the "beyond" deficit of each pushed wire. A lower price wins; at an equal price, main's maximin. Every
  site may be tried (no maximin gate). With the maximin gate on top, measured on esp, the IO9_BOOT short came back.
- **F** not built (see §7.2).

### 7.1 Measurement (det s0, local, against main 316e86ef = hz-runs/vdfa1 tip-*)

KiCad `drc_new` and the shorts, with every option at its default (h1 = final code) and with E off
(`relocate_cost = "maximin"`, h1off):

| board | main | h1 (defaults) | h1off (E off) |
|---|---|---|---|
| qm drc_new / KiCad shorting_items | 146 / 17 | 136 / 6 | 134 / 10 |
| qm /rtc-spi/vbat | short + crossing VIN5V | gone | short + crossing remain |
| qm ADV_BGVDD | 8 items (short with MAX_I2S0) | short gone; MAX_LRCLK clearance to the BGVDD via remains (plan side, below) | the same, plus a BGVDD × MAX_I2S0 crossing |
| esp drc_new / shorting_items | 15 / 1 | 28 / 4 | 29 / 2 |
| esp IO9_BOOT | short with the +3V3 via | gone | a clearance to the +3V3 via |
| wiccon / eprom | 0 / 0 | 0 / 0 (wiccon vias 81 → 74: 3 stitch vias in place of 11) | 0 / 0 |

- **New detours** (> 1.5, up by > 0.1), all on qm, with E on:
  - FPGA_SD_CLK J5.5→U4.U407: 1.38 → 1.75 (+8.75 mm). Seen in every E run (e1, e2, h1) and in no run without E.
  - Net-(U7-PVSS) U7.20→U7.22: 1.09 → 2.23 (+2 mm). This replaces main's 2-item violation there.
- **With E off**, the new detours are ADV_VSYNC 1.46 → 1.61 and JS1_6 1.52 → 2.10 (the latter already > 1.5).
- **New shorts elsewhere** (h1). On esp: +3V3 × IO7 (IO7 belongs to VIA-SITE-TRUTH), IO8_SCL × USB_D± (the pair has
  "no legal geometry in the drawing") and IO4. On qm: SDRAM_A1/A3 × A0/A2 crossings in the bus. All of them are
  forced drawings. None is attributed yet.
- **The Cleanup emulation** (score_runs `--cleanup.json`) deletes more than main on both boards:
  - qm: 180 → 189 items;
  - esp: 60 → 120 items, for the same new shorts.

  So the acceptance "Cleanup deletes nothing main keeps" is **not met**. The real-GUI Cleanup was not run.
- **The remaining BGVDD item is plan side.** The BGVDD via stands at its plan site (139.088, 71.371), and the router
  reports "via in a narrow pass: 0.000 mm of slack". MAX_LRCLK, drawn by force, passes 0.146 mm below the rule
  against the via, and 0.193 mm below the rule against pad ADV7511KSTZ1.25.
- **Runtime** (qm cpu s): main 256, h1 300, h1off 293.

### 7.2 Open

- **F is not built.** IO9_BOOT is clean at the defaults (E on). Across the variants the +3V3 via moved between the
  plan site and the drawing's search, so F would need its own RCA run.
- **The new shorts in 7.1 need per-connection RCA** before the defaults can stay on. B and C push bands round sided
  vias, so a packed bus can go over-full: watch the forced counts. E's FPGA_SD_CLK detour comes from a moved via.

### 7.3 Fix round r2 (2026-11-27)

Three rule fixes, each from a per-connection RCA on esp / qm det s0 (report
`scratch/agent-wt/reports/draw-loss-shorts-<r2>.md`):

- **B, the via's side is the side of its centre.** A band through a via disc runs as a chord between two of its
  vertices and wraps both, with opposite labels (the first outside, the next inside). `wrapped` keeps one label per
  feature, the last; on esp the inside label won, the USB pair was pushed round the far side of IO8_SCL's via and
  across IO8_SCL's pad exit (the r1 short). Now: the centre's side; the wrap label only for a centre within 1 µm of
  the band (rule 3's case). Unit test `erbs_via_chord_wraps_take_the_centre_side` (fails with the r1 rule).
- **E prices a site at its cheapest via size.** The drawing places the first size that keeps the rules at the plan's
  site (net class via, then the smaller Board Setup sizes). E priced the first size only, so a site legal with the
  smaller via counted as a deficit and E moved the via to a zero-slack site (esp Net-(D6-Pad2): -0.115 mm at 0.8 mm,
  legal at 0.4 mm; moved to gap 0.000 against the USB pair's taut path, then two clearances; esp IO3/IO4 the same).
  `deficit_cost` is now the minimum over the net's sizes (`cheapest_size`, unit test
  `site_price_is_the_cheapest_via_size`). Power via rules: the smaller via is the drawing's own fallback.
- **`[drawing] via_size_room` (new, default true): the drawing sizes the planned via by planned room.** Of the sizes
  that keep every rule at the plan's site, the first whose disc keeps the undrawn wires' planned corridors free
  (P6 `via_plan_price` 0), else the one taking the least (ties: the larger). Before, the net class via was taken
  whenever it fitted the copper drawn so far, also in the path of a neighbour drawn later (esp +3V3 via next to
  IO9_BOOT: with the size-aware E alone IO9_BOOT was forced across +3V3). Reserve planned room (memory rule);
  Dayan & Dai 1991 §6 p. 6 (the other nets act as obstacles on a net's movable points, vias included).

- **B+C: a via whose centre lies on the band has no side.** The band then enters the disc between two vertices and
  runs over the centre; the wrap label of the vertex it passed is no side of the via (thick_dive_grouping, ω arm: B2's
  band over B3's via took the label of the via's top vertex, east, the side where B3's own track leaves the via; a
  forced 0.2 mm B2/B3 clearance). ERBS (`via_side_of` and the "through" branch, erbs.rs) keeps such a via "through" as
  main does, and C (`via_side_walls`, octi.rs) puts no wall at a via whose disc the taut path runs through (before:
  only within 1 µm of the centre). Covered by `thick_dive_grouping_wide_keeps_its_layer` (failed since r1).

Rule-14c sweep (r1 flipped four defaults without it; VM job dlsr2, every test binary): 3 binaries failed. Besides the
B+C case above, test arms that stand for main's drawing now pin the new keys off, each measured:
`thick_dive_grouping_end_sites_only` (control arm: all four keys), `..._site_window_reaches_the_drawing` (D: P's
failed via 2 stays at the main pass's pick, 1 short instead of 3; the x > 12.5 was main's never-drop re-pick),
`without_via_cuts_the_plan_misses_the_gap` (E draws that board clean by itself), `via_interval_sliver_shifts_into_the_pocket`
(on arm: E moves V along its taut track, gap -0.300 -> -0.203 mm, and the off-track pocket is then 1.07 mm away, out
of the 1 mm shift; open: E only moves along the track).

Measured (det s0, main 316e86ef, tools/ladder_diff + drc_digest): esp drc_new 15 -> 22, shorts 1 -> 0, crossings 1 -> 0,
Cleanup emulation 60 -> 0 items; qm drc_new 146 -> 135, shorts 17 -> 4, Cleanup 180 -> 144; wiccon / eprom 0 / 0. Targets
(qm vbat, qm BGVDD short, esp IO9_BOOT) stay clean. E off on this code (`maximin`): esp 35 / 9 shorts, qm vbat short
back, so E stays on. Open on qm: four new short / crossing net pairs against main (report). The remaining new detours
(qm JS1_6, U7-PVSS, ADV_AVDD) follow the plan's own homotopy (plan taut / straight 1.9-2.0); main's drawing left the
plan there (U7-PVSS and ADV_AVDD with violations).

### 7.4 Fix round r3 (2026-11-27)

Lead brief r3: price E's relocation by what the drawing makes of a site, let E find pockets beside the track, and
keep the drawing's own via search off sites that take another wire's planned room.

- **E: a fixed deficit is a short (`short_ramp`, viaopt.rs).** A site whose deepest deficit against copper the drawing
  cannot push away (another net's pad or obstacle, the board edge, another via, the far side of a pushed wire) is
  forced by the drawing: a short. Its price gains `S (1 - exp(-d / 3 um))`, once per via, on top of the graded
  `P(d)`: 0 without such a deficit, continuous at 0, near `S` a few micrometres deep. `S = P(2 rv + c)`, the graded
  price of a deficit of one via diameter plus the clearance: the plan prices a via without a site at
  `1 + deficit / (d + s)` (layers.rs `site_amount`, Dayan & Dai 1993 p. 13), its step equal to the graded part at
  a deficit of `d + s`; E keeps that proportion, in its own units (`better` compares one price). A wire's own
  deficit stays graded only: the wire bends away when its far side has room (Su & Dai 1997 pp. 2-3).
- **E: pockets beside the track: tried, not kept.** A version sampled points up to four via reaches beside the taut
  track (in the wire's own triangles of the via's traversals; pockets only, i.e. no deficit at any via size; not for
  a pinched via; the wire's legs to the point crossing no other net's taut track; offset price `(h / 2 rv)^2`). On
  qm det s0 it cost 10 drc_new (126 -> 136): an ADV_DDCSCL via moved 0.11 mm into a pocket and its bend then crossed
  ADV_AVDD's drawn run (a short and a crossing; an unguarded first version also moved a pinched MAX_I2S0 via across
  SDRAM_A4). On topo_dvn's sliver it never reaches the pocket: the pocket lies in the sliver triangles of the
  column's pad corners, outside V's corridor, so a site there is another homotopy (a plan move, not a relocation).
  The patch is kept out of the branch (wt-dls-runs/r3/r3-with-offtrack.patch); the sliver needs the plan's
  corridor (sliver fans) first.
- **Drawing: `[drawing] via_search_room` (new, default true).** When the plan's site is not free, the search priced
  every legal site by planned room and squeeze but stopped at the first traversal and the first via size with a legal
  site, also when that site took another wire's planned chord (room < 0; qm SW_OSD x VIN5V: room -0.004 mm at
  0.9 mm, SW_OSD then drawn across the via). Now such a site pays the short price ramped in its room deficit
  (`search_short_price`: the squeeze price of a disc one diameter plus its clearance deep in copper, the same
  proportion as above), and the search goes on to the smaller sizes while its best site takes planned room; a
  carried site is taken at the last size or when cheaper. Going on to the later traversals of the interval too was
  measured and dropped: it cleared qm ADV_SDA x MAX_LRCLK (room -0.67 mm in the first traversal), but on esp
  IO8_SCL's via then took a legal site in the interval's other end triangle and the USB pair, drawn later, crossed
  its run (two crossings): the room and class tests see the via's own triangle and drawn copper only.

### 7.5 Fix round r4 (2026-11-27): reach shorts priced

- qm HPD_C x HDMI5V: wire 1258's via 1 had no planned site; the search found two in-class sites in traversal 158.
  The r4 hypothesis was that their reaches ran over HPD_C's drawn F.Cu track (violation amounts 21.5 and 39.1 at
  the r3 tip); the r4 VIADBG run showed reach_short 0 at both (HPD_C is drawn after the via is placed), so the
  reach price below does not touch this pair. The verifier (r1 §2.2) found its true owner: D's forced redraw on the
  kept via (fixed in r5, §7.6). The class test lets a reach cross a net the plan crosses in that traversal on that
  layer, and `[vias] reach_price` is off (measured +26 DRC on a test board when on).
- `[drawing] via_reach_short` (default true): `via_reach_` also returns the reach's short depth (the deepest overlap,
  `-gap`, of a reach segment with another net's drawn copper, from the class test's own report: no extra check).
  The search prices it with the r3 ramp (`search_short_room`: one short per site, the deeper of planned room and
  reach) and carries such a best site to the smaller sizes, like a site taking planned room. Not the full
  `reach_price` (graded violation amounts): only copper on copper is a short.

### 7.6 Fix round r5 (2026-11-27): kept vias as fallback, the shrink price

- Verifier r1 §2.2: two of the three qm new pairs were D's own (ADV_SDA x MAX_LRCLK, HDMI5V x HPD_C): never drop
  redrew the wire on its kept via, which was a search pick in planned room (MAX_LRCLK: room -0.337 mm), where main
  re-picks a legal site. Lead 2026-11-27: re-pick legal first, the kept via only as the priced never-drop fallback.
- Now (core.rs never drop): the kept vias are released, their violations against the copper now are priced
  (`Drawer::via_site_viols`, the forced-site price), and the vias are placed again (`place_vias`, legal sites first).
  The kept vias come back only when that placement forces a via or finds none and they are cheaper
  (`kept_vias_win`: `viol_key`, shorts first, a tie keeps the fresh placement); a drawing that fails on the first
  choice tries the other. D keeps its point (the failed wire's room stays reserved through the main pass) without
  pinning a forced redraw on it. Invariant line: no via is left in the copper without its drawn wire
  (`Drawer::orphan_vias`); a wire the limit cuts in the main pass now releases its placed vias too.
- Lead decision 1 (power via rule): the net class via is the default. `[drawing] via_shrink_price` (default 0.25)
  prices a smaller size at `k x planned_room x d_class x (x + x^2)`, `x = (d_class - d) / d_class`, at the plan's
  site (`via_size_room`) and in the search's carry over the sizes (`via_search_room`): a smaller via wins only by
  the planned room it gives back (graded; Dayan & Dai 1991 §8 p. 6, the same convex form as the room price). A
  smaller size keeps `pi x drill >= the trace width` (`carrying_sizes`, as `lead_via_sizes`). Every via smaller
  than its class via is listed per net with its reason in one warning line (`shrunk_vias_line`).
- Lead decision 2: the pattern via_band_side tests the disc height (VIA-SITE-TRUTH); its xfail reason now says so,
  and its passing twin pins `[capacity] via_disc_height = "on"`. This branch's mechanisms have Rust fixture tests.
