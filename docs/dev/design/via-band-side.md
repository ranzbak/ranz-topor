# via-band-side: a via keeps the plan's side of every track (draw-loss-shorts M1)

Design note, branch `draw-loss-shorts` (merged main 316e86ef). Status: design only; no engine code on this branch yet.
Pattern `via_band_side` is PROPOSED. The lead relayed an approval; this note does not record one itself. Evidence:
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

This replaces a silent loss (a neighbour takes the room, then the forced via shorts) with a priced, visible one.
Option: `[drawing] keep_failed_vias = true`.

### E. Relocation prices the deficit (graded, very high); no hard refusal

In viaopt.rs:547, the maximin objective (largest worst gap, ties by `Σ 1/gap`) becomes a **cost**, compared at the old
site and at the candidate:

`cost(site) = Σ_n P(def_n(site)) + P(beyond_n(site)) + λ·move`

- `def_n` is the deficit to neighbour n (copper, wire taut track or via) at the full rule.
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
| `via_band_side` (harness/dls_patterns.py → suite once approved) | e2e pattern | S bends round A's via, Q makes room; fails on main 316e86ef, DRC 0 at defaults |
| erbs unit: band through a via disc | unit | the via is sided (centre rule), pts ≥ full rule on the plan side, no `through` entry |
| erbs unit: band round a via | unit | `pts` distance ≥ r + s + w/2 (pins §1.1) |
| octi unit: leg past a foreign via on the wrong side | unit | rejected by the via wall; plan-side leg kept |
| core unit: failed wire keeps vias | unit (test hook "fail wire drawing" on the L1 run) | via ids stay committed; forced redraw reuses them |
| viaopt unit: deficit move | unit | the move is kept only when the graded cost drops; old-site deficit greater is moved |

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
