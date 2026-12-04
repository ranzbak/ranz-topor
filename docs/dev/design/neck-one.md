# neck-one (CB-4): one neck rule, decided in the plan, drawing realises, fallbacks counted

Branch `neck-one` off main bde510c2. Findings PL-5, PL-6, DR-11, DU-9, DU-10 (code-health 2026-12-03) + review-rca2 fix 2
("neck = bottleneck only"). Phase 1 = this note; no code before the lead's reply.

## What is left on main today (det s0; qm/esp copper of e9c079ec = main, bh26 = f9a54a8, qm hash equal to main)

- **DR-11**: `shrink_forced` / `hit_zones` and joint `neck_band` are gone (FF-2). Every drawn neck now sits on a connection
  with a plan neck (qm 12 stretches / 62.9 mm, esp 1 / 3.9, bh26 11 / 28.0; 0 without a plan neck; monotone joins 0).
  Left at draw time: `plan_neck_run` bisection (draw.rs:5866), `plan_neck_widest` (5914), `fit_neck` growth (5949),
  `trim_neck` (6043), disc zones of `plan_neck` (5614: pad-centre discs, MID_ZONE centroid disc), `monotone_necks` (5771),
  `forced_necks` (5109). They realise plan necks; none creates one.
- **The FF-2 loss is still all there**: drc_new qm 71 -> 97, esp 13 -> 17, bh26 36 -> 65 (clearance +30/+3/+17, shorts
  0/+1/+8). The forced violations are where the plan sees **no** bottleneck: of the engine's forced_run + gap_kept
  violations 0 of 17 (qm), 0 of 7 (esp), 1 of 31 (bh26) lie at a plan pass with need > room. Cause: the plan's room is the CDT edge
  length between two blocking vertices and infinite for an edge with a free end (state.rs:334-349), not the critical
  cut (feature to closest point of another feature, Maley 1987 thesis pp. 32-33, 40). So `refit_wire` cannot neck there.
- **PL-5**: `cut_neck_widths` is gone (FF-1d). Left: `refit_wire`'s tie rule (state.rs:956) gives a wire with two node
  terminals no extension (a mid neck, drawn as a MID_ZONE disc); two copies of the cluster walk (state.rs:950-965 and
  988-1000); `neck_stretches_with` (1265) duplicates `neck_runs` (866).
- **PL-6**: the 7 `nrg_*` arms are gone (FF-1b). Left: `exit_taut = false` default = the even-point test (state.rs:1045,
  early `return true`); its doc condition ("until via-site truth") is still unmet (`site_price = off`, rca2 ROOT-1).
- **DU-9**: `exit_tight`'s need (state.rs:1072) ignores clearance regions. **DU-10**: `pack::neck_floor` exists
  (pack.rs:1245), but pack.rs:715 still inlines the formula and stitch `dogbone` (stitch.rs:1654) ignores net min_width
  and min_connection.

## The one rule

- **Floor**: `pack::neck_floor` everywhere (pack.rs:715 and stitch.rs:1654 call it). Pad width first (user 2026-12-01,
  neck-plan `pad_entry_w`): a stretch at or above its pad's copper width is no neck.
- **Width (depth)**: graded by the deficit at the pinch, `w = W - deficit`, clamped to the floor (TopoR 6.3 manual p. 56:
  minimum width in bottlenecks only). Main's binary floor stays the width model until area-neck AN1 replaces this part.
- **Where (pinch)**: a pass is a bottleneck when its cut overflows (today) **or** when the wire's taut path at nominal
  width through its lanes comes closer than `w/2 + clearance` (region-aware: `regime_at`, DU-9) to another net's copper
  or the outline: `exit_tight`'s taut machinery (taut_prefix + relaxation, state.rs:1150-1210) run over the whole wire,
  not only the first two passes. This one test replaces both exit tests (PL-6: legacy branch deleted if the A/B allows).
- **Extent**: one fn `neck_span(bottleneck cluster) -> (lo, hi)` used by `refit_wire` (neck + depth), `neck_runs` and the
  drawing. Candidates: extend to end a, to end b (any terminal: pad, pour, junction = the T split, PL-5), or bottleneck
  only. Price = necked area `(W - w) x L_extension` vs the narrow-wide-narrow step price `X x (W - w)` (neck-plan
  `neck_nwn_mm`, default 12 mm keeps the approved neck_both_ends one neck). Cheapest wins: shove/extend vs mid neck
  emerges from the price, no ladder. Power from the source pin needs the pad pintype, which the model does not carry
  today; the extent price takes an optional source end later (decision for the lead), none now.
- **Who decides**: the plan (`refit_wire` -> `pass_w`, both width and extent). The drawing takes the plan's necked passes
  as a zone by path length along the drawn run (rca2 A2 fix 1, replaces the pad-centre / centroid discs), width first fit
  in `[plan width, W]` (neck-plan measured exact-share drawing worse: qm DRC 112 -> 257). `fit_neck` may not reach past
  the plan extent.
- **Fallback (counted, costly not failed)**: a forced run whose violations a narrower width removes and that has no plan
  neck there gets a bottleneck-only neck: zone at the hit's closest point, cut by path length, width bisected against
  the hit objects only (rca2 A2 fix 2), extent by the same `neck_span` price. Each one: a `NECK_FALLBACK` report line
  (net, from -> to, at, width, length, hit), `route.erbs.fallback_necks {n, mm, list}`, counted in the drawn
  shrinkages. The count is the plan-model gap that later units drive to 0.
- **Invariant**: every drawn track narrower than its wire lies in a plan-extent zone or a fallback record (DrawBook::check
  in debug builds + a test).

## Tests first (each fails on main)

1. `topo_draw_absorb::a_forced_run_keeps_the_plan_width_and_its_violations` flips to `the_plan_necks_a_static_pinch`:
   fx-narrow-gap at defaults, 0 violations, neck only through the gap (+ priced extent), ends at pad centres.
2. state.rs unit: `refit_wire` on a node-node wire with a mid bottleneck necks back to the nearer node (T split).
3. `topo_pad_exit`: a fine-pitch pad inside a looser clearance region is no tight exit (DU-9).
4. stitch.rs unit: a dogbone on a net with custom min_width never below it (DU-10).
5. fallback: fx-narrow-gap neighbour variant with the plan pinch off by fixture geometry (a band-model gap):
   one `NECK_FALLBACK`, necked length <= hit length + 2 pitches, 0 violations.
6. invariant test over the neck fixtures (neckrg/dvn patterns) + mutant: drop the fallback record -> fails.
Judged also by topo_neck_depth, topo_neck_regrow, topo_dvn, topo_exits, harness/neckrg_patterns.py, dvn_patterns.py.

## A/B and order

S0 [ID] neck_span + floor call sites (copper_guard qm+esp, local). S1 [RT] PL-5 + DU-9 + DU-10. S2 [RT] plan pinch +
extent price (+ arm exit legacy). S3 [RT] path-length zones + counted fallback. Each [RT] step: det s0 rounds=1 on qm,
esp, bh26 (= qmtech PCB under BornHack-2026 rules) vs main, drc_digest per type, every changed connection judged
(forced list, necked mm per connection, fallback list); no monotone gate. Target direction: FF-2's +26/+4/+29 back with
less necked length than A1 had (qm A1: 7 forced + 9 gap shrinks; ADV_SDA 0.09 mm over 37.8 mm).

## area-neck / neck-plan

Land CB-4 first, re-port area-neck after. Porting area-neck now: `git merge-tree` conflicts span 2389 + 2997 lines of
core.rs (code moved to plan_phase/loop_body) and 775 lines of draw.rs, so AN3/AN4 and `drawn_neck_area` are a hand
re-write (~1 round), and its esp regression (drc 13 -> 32 at `neck_area` 100) waits for a user decision, which would
block CB-4. CB-4 leaves the seam `pass_w = width(cut) at extent(neck_span)`: AN1 swaps the width part (share for floor),
AN2/AN3 read the same pass widths, AN5 lands in the pinch test. From neck-plan take #2 (nwn priced extent) and #4 (pad
width first); its deficit share is superseded by AN1. Literature: TopoR 6.3 manual p. 56, pp. 72-73 (shrinkages as a
criterion); Maley 1987 thesis pp. 32-33, 40; Su & Dai 1997 ICCAD pp. 4-5 (shares, for AN1).

## Phase 2 status (2026-12-04, lead decisions: fallback waits for the user; power-from-source own unit; PL-6 by A/B)

- S1 (86e678ee, 8845e9e1) and S1b (0a7425f7: PL-5 node-node to the nearer end, DU-9 regions in exit_tight, DU-10 dogbone
  floor) are copper-identical to main at det s0 on qm, esp and bh26 (the boards' wires have no node-node neck, no
  tight exit inside a region, no dogbone below the new floor); each new rule has a test that fails without it.
- First A/B, `search.exit_taut = true` = today's plan-side taut pinch test at the exits (det s0, local): drc_new
  qm 97 -> 115, esp 17 -> 38, bh26 65 -> 132 (vias 235 -> 264). It removes most FF-2 targets it reaches (qm ADV_SDA
  6 -> 1, MAX_I2S0 5 -> 0, MAX_SCLK 5 -> 0, VIN5V U6.18, ADV_HPD, JS_MISO; esp +3V3 5 -> 3; bh26 ADV_SDA, JS2_9, JS1_9,
  GND U9.25), but the necked passes free cut room that P2/the loop then fill, and the drawing loses it: new gap_kept
  and via-site violations (qm ADV_DDCSDA 1 -> 15, forced_via via_site 7 -> 11; bh26 forced_run foreign_copper 10 -> 25,
  JS_SCK 0 -> 7, VIN5V F3.2 4 -> 8). PL-6: via-site regression present, so `exit_taut = false` stays until CB-2.
- Consequence for the pinch test: a plan neck is only as good as the drawing's realisation of the room it frees; a
  whole-wire pinch test would add more such necks. Not built; proposed after CB-2 (via room in the cut share), with the
  fallback question still open for the user.
