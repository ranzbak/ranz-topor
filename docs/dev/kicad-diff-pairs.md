# How KiCad 10 handles and routes differential pairs

Reference for topor's diff pairs (D7): what KiCad does, read from its source, so topor can "do what KiCad does".
Researched 2026-11-07. Sections 1-4 are KiCad; section 5 measures hand-routed boards; section 6 says what topor
built from it and what it did not.

Sources and conventions:

- **KiCad source**: GitLab `kicad/code/kicad`, branch `10.0`, commit `86a7a3f4146f6a1630877865b3e9af4d5a2f5de2`
  (2026-11-05). A citation `path:line` means this commit; permalink
  `https://gitlab.com/kicad/code/kicad/-/blob/86a7a3f4146f6a1630877865b3e9af4d5a2f5de2/<path>#L<line>`.
- **KiCad docs**: `https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html` (one page; quoted by section title).
- **Measured**: `kicad-cli` 10.0.8 on copies, plus a geometry script checked against KiCad's own DRC numbers
  (section 5).
- "NOT VERIFIED" marks claims taken from source or docs only; the list is in section 7.

## 0. Summary

1. **Detection is by name only** (`BOARD::MatchDpSuffix`, `DRC_ENGINE::MatchDpSuffix`, identical): skip trailing
   digits and `_`, then the last char must be `+`/`-` or upper-case `P`/`N`. The partner is the same name with that
   char swapped. No partner net = not a pair, silently. Netclasses play no part.
2. **There is no pair object.** A routed pair is two ordinary nets of segments/arcs/vias; neither `.kicad_pcb` nor
   `.kicad_pro` stores the pairing. Only tuning patterns are stored, as `(generated ...)`.
3. **Sizes**: pair width = netclass `diff_pair_width`, gap (edge to edge) = netclass `diff_pair_gap`; both fall back
   to the board minimum track width / clearance. A custom rule `diff_pair_gap (opt ..)` overrides the netclass.
4. **DRC checks nothing about pairs by default.** The netclass gap is only an `opt` (router target) with `min` =
   board minimum clearance and no `max`. Gap, uncoupled-length and skew violations need a custom rule (or a KiCad 10
   tuning profile). Confirmed: 0 pair violations on the hand boards.
5. **The pair router is a gateway machine**: candidate "gateway" pairs at the start pad pair and at the target, P and
   N fitted as two 45-degree polylines between them, the best-scoring combination kept. Fan-out at pads is a short
   uncoupled stub, unbounded unless a DRC rule bounds it.
6. **Only 45-degree mitred corners** from the pair placer. P and N are built from their own anchors, so the skew of a
   bend is not compensated while routing (`2 p tan(theta/2)` = 0.83 p per 45-degree bend, p = centre pitch).
7. **No "uncouple to make it fit" fallback.** If no gateway pair fits, the pair does not place. Local uncoupling only
   happens as a side effect of walkaround/shove.
8. **Via pairs**: two vias side by side, centre pitch = via diameter + `EffectiveDiffPairViaGap`
   (`max(via gap, hole-to-hole - 2*annular, copper-to-hole - annular)`). In netclass mode the router takes the via
   gap from the pair gap rule, not from the netclass field `diff_pair_via_gap`.
9. **Tuning**: the DP length tuner meanders both wires about the coupled centre line; the skew tuner meanders one
   wire. Both are `(generated (type tuning_pattern))` groups; the DRC pair test ignores their members.

## 1. Pair detection

### 1.1 The rule (source)

`BOARD::MatchDpSuffix(aNetName, aComplementNet)` at `pcbnew/board.cpp:2729`, identical logic in
`DRC_ENGINE::MatchDpSuffix` at `pcbnew/drc/drc_engine.cpp:2442` (used by the DRC and `inDiffPair()`):

- Walk the **full net name** (including the `/sheet/` path) from the last character.
- Characters `0-9` and `_` are skipped.
- The first other character decides: `+` -> +1 (complement `-`); `-` -> -1 (complement `+`); `P` -> +1 (complement
  `N`); `N` -> -1 (complement `P`); anything else (lower-case `p`/`n` too) -> not a pair.
- Complement = the name with that one character swapped, the skipped tail kept: `CLK_N1` pairs with `CLK_P1`,
  `USB+` with `USB-`, `/x/RXP` with `/x/RXN`.
- So styles cannot mix (`USB+` + `USB_N` is no pair; also in the docs, "Routing differential pairs"). There is no
  `_DP/_DM`, `_p/_n`, `_H/_L`. A name like `EN` "matches" (complement `EP`) but has no partner.

`BOARD::DpCoupledNet` (`board.cpp:2777`) = `FindNet(complement)`; `null` if that net does not exist.

### 1.2 Unpaired nets and netclasses

- Router: `PNS_PCBNEW_RULE_RESOLVER::DpNetPair` (`pns_kicad_iface.cpp:1374`) returns false without the complement;
  `DIFF_PAIR_PLACER::FindDpPrimitivePair` (`pns_diff_pair_placer.cpp:522`) reports "Unable to find complementary
  differential pair nets..." and the route does not start (`pns_router.cpp:343`).
- DRC: `DRC_ENGINE::IsNetADiffPair` (`drc_engine.cpp:2492`) returns false; the pair tests skip the net;
  `inDiffPair('*')` is false (docs, "Custom design rule functions").
- Example: `/mcu/BOOTSTRAP_5` matches the suffix rule (skips `5`, `_`, hits `P`) but `/mcu/BOOTSTRAN_5` does not
  exist, so it is no pair.
- A pair is **not** limited to one netclass. Router size queries use the start net as A and the coupled net as B
  (`pns_kicad_iface.cpp:1236-1268`), so the start net's netclass decides. NOT VERIFIED for the DRC (per item).

### 1.3 topor

topor uses KiCad's rule exactly, in one place: `toporlib/diffpair.py` `match_dp_suffix` / `detect_pairs` (full net
name, trailing digits and `_` skipped). The plugin passes the pairs to the engine as `model["rules"]["diff_pairs"]`;
`plugin/topor/priority.py` `_pair_key` and `engine/src/topo/core.rs` `diff_pair_nets` use that same result.
topor-only additions: the `@N` priority marker is stripped before matching (halves that differ only in the marker
still pair: finding MARKER_PAIR); `[diffpair] pairs` adds pairs KiCad's rule does not find; `[diffpair] detect =
"off"` disables pairing.

## 2. Rules: where width, gap, via gap, uncoupled, skew come from

### 2.1 Fields

| Quantity | Where it lives | Default if absent |
|---|---|---|
| diff pair width | netclass `diff_pair_width` (`.kicad_pro` `net_settings.classes[]`); per layer in a KiCad 10 tuning profile | board minimum track width (`pns_kicad_iface.cpp:1222`) |
| diff pair gap (edge to edge) | netclass `diff_pair_gap`; custom rule `diff_pair_gap` (min/opt/max); tuning profile per layer | board minimum clearance (`:1223`) |
| diff pair via gap | netclass `diff_pair_via_gap`; "Differential pair dimensions" list in Board Setup; custom value in the router dialog | see 3.4 |
| max uncoupled length | custom rule `diff_pair_uncoupled (max ..)` only | none |
| skew | custom rule `skew (min/opt/max) [(within_diff_pairs)]` only; target of the skew tuner | none |
| length | custom rule `length (min/opt/max)` | none |
| pre-defined pair sizes | `.kicad_pro` `board.design_settings.diff_pair_dimensions` (width/gap/via_gap list) and session "custom" values (defaults 0.125 / 0.18 / 0.18 mm: `include/board_design_settings_defaults.h:61-63`) | |
| tuning pattern defaults | `.kicad_pro` `diff_pair_defaults`, `diff_pair_skew_defaults` (min_amplitude, max_amplitude, spacing, corner_style, corner_radius_percentage, single_sided) | spacing 1.0 mm (pair) / 0.6 mm (skew, single); amplitude 0.2..1.0 mm; corner radius 80 % (`board_design_settings_defaults.h:65-66`; `pns_meander.cpp:42-56`) |

The router picks the source in `PNS_KICAD_IFACE_BASE::GetSizes` (`pns_kicad_iface.cpp:1222-1283`):

- With "Use net class values" (`BOARD_DESIGN_SETTINGS::UseNetClassDiffPair`, `board_design_settings.h:314`:
  predefined-size index 0 and no custom size): width = `max(min track width, rule value)` (unless inherited from the
  connected track), gap = `max(min clearance, rule value)`, both from the DRC rule query for `CT_WIDTH` and
  `CT_DIFF_PAIR_GAP` on two dummy tracks (net P, net N).
- Otherwise the pre-defined or custom size.

### 2.2 Precedence

- Implicit rules come from the netclass fields (`drc_engine.cpp:313-360`) and are loaded by `loadImplicitRules()`
  **before** the `.kicad_dru` user rules (`drc_engine.cpp:891-892`). Tuning-profile rules are added after the
  netclass rules (`:463`), so they win over the netclass.
- Docs ("Custom design rules"): "Rules are evaluated in reverse order, meaning the last rule in the file is checked
  first. Once a matching rule is found ... no further rules will be checked". Strength order: custom `.kicad_dru`
  rules (later in file stronger) > tuning profile > netclass > board minimum. (Order from the docs plus load order;
  the `EvalRules` loop itself was not read.)
- The board minimum is applied last: `diff_pair_gap` `min` is raised to the board minimum clearance
  (`drc_engine.cpp:2060-2072`).
- The netclass gap rule is `min = board min clearance, opt = netclass gap`, **no max** (`drc_engine.cpp:330-344`).
  Docs (DRC "Differential pair gap out of range"): "No DRC violations will be reported unless a minimum and/or maximum
  are configured using custom rules". A tuning profile gives an exact gap: min = max(board min, profile gap), opt =
  max = profile gap (`:525-529`).
- **Coupled clearance override**: if the pair gap is smaller than the netclass clearance, an extra rule gives
  `clearance min = diff_pair_gap` for `AB.isCoupledDiffPair()` (P against N) (`drc_engine.cpp:346-362`). P-N spacing
  is judged against the pair gap, everything else against the netclass clearance.

### 2.3 What DRC checks, types and severities

| Violation (JSON key) | Text | Needs | Source |
|---|---|---|---|
| `diff_pair_gap_out_of_range` | "Differential pair gap out of range" | a `diff_pair_gap` constraint with min and/or max; tuning profile | `drc_item.cpp:277`, `drc_test_provider_diff_pair_coupling.cpp:491-778` |
| `diff_pair_uncoupled_length_too_long` | "Differential uncoupled length too long" | rule `diff_pair_uncoupled (max ..)` | same file `:660-707` |
| `skew_out_of_range` | "Skew between tracks out of range" | rule `skew (max ..)`; `(within_diff_pairs)` tests each pair separately | `drc_test_provider_matched_length.cpp:240` |
| `length_out_of_range` | "Track length out of range" | rule `length` | same |
| `too_many_vias` (via count) | "Too many or too few vias on a connection" | rule `via_count` | same |
| `tuning_profile_track_geometries` | tuning-profile geometry mismatch | tuning profile | `board_design_settings.cpp:211` |

- Severities: every DRC code starts as `error` (`board_design_settings.cpp:169`) except a list of exceptions; no pair
  code is an exception, so all are **error** (confirmed in the `.kicad_pro` files). The tuning-profile implicit rules
  are `ignore` by default (`:211`). A `(severity ..)` clause overrides; `ignore` disables the report but the rule
  still matches and shadows earlier rules (docs, "Severity Clause").
- Message formats (verified on real output): `(<rule> minimum gap <v>; actual <g>)`, `(<rule> maximum gap <v>;
  actual <g>)`, `(<rule> maximum uncoupled length <v>; actual <u>)`, skew: `(rule '<rule>' max skew <v>; actual <s>;
  target net length <L> (from <net>); actual <L2>)`.
- **What counts as coupled** (`extractDiffPairCoupledItems`, `drc_test_provider_diff_pair_coupling.cpp:283`): every P
  segment against every N segment on a shared layer that does not intersect; the *common projection* of the two gives
  a clipped piece; gap = nearest distance of the clips minus half the widths (`:333`). There is **no parallelism test
  for straight segments** (only the arc variant tests angle and radius), although the docs say "not tested on
  non-parallel portions". A candidate is dropped if any other copper lies between the two nearest points (except a
  pad the track exits). Tuning-pattern members are skipped (`isInTuningPattern`, `:280`, used at `:296`).
- **Uncoupled length** = `max(total length N, total length P) - sum(coupled length)` over the *whole board* for the
  pair, i.e. summed over all its connections (`:660`). Pieces whose gap is outside min/max do not count as coupled.
  Gap violations are reported only if the uncoupled rule is violated or there is no uncoupled rule (`:707`).
- **Skew** (`matched_length`): length difference to the longest net of the group, per pair with
  `within_diff_pairs`; the length includes via barrel height from the stackup (default on:
  `m_UseHeightForLengthCalcs = true`, `board_design_settings.cpp:217`). Verified: qmtech USB_C_D geometric P-N is
  +0.094 mm, KiCad reports -3.195 mm (two vias on P only, about 1.6 mm each).

## 3. Interactive routing: PNS `DIFF_PAIR_PLACER`

Files: `pcbnew/router/pns_diff_pair_placer.cpp`, `pns_diff_pair.cpp/.h`, `pns_optimizer.cpp`, `pns_topology.cpp`.

### 3.1 Coupled routing, gap kept

- `gap()` = `DiffPairGap + DiffPairWidth` is the **centre pitch** (`pns_diff_pair_placer.cpp:623`); the edge gap is
  `DiffPairGap`. `DIFF_PAIR::SetGap` stores `RANGED_NUM(gap, 10000, 10000)`: a **+-10 um** band for "coupled"
  (`pns_diff_pair.h:434-437`, `ranged_num.h`).
- Start (`Start`, `:662`): from a pad/via/open track end of either net; the partner is the closest dangling anchor of
  the coupled net of the same kind (`FindDpPrimitivePair`, `:522`).
- Each cursor move (`routeHead`, `:684`): entry gateways at the previous pair end, target gateways at the target pair
  (snap) or the cursor (`BuildForCursor`), then `FitGateways`; result = two polylines `CP()`, `CN()`.
- `DIFF_PAIR::BuildInitial` (`pns_diff_pair.cpp:229`) builds P and N each with `DIRECTION_45::BuildInitialTrace` from
  their own anchors (0/45/90 polylines), adds the gateway entry lines, and **rejects** the candidate unless:
  entry/exit angles are straight or obtuse, `checkGap` holds (every P segment >= gap - 100 nm from every N segment,
  `:182`), neither wire self-intersects and P does not intersect N. A narrower start gap (neckdown, BGA) is allowed
  only within `4 * gap` of the start (`:284`).
- `FixRoute` (`:815`) adds both lines, simplifies, and stores the end primitives for chaining; unless "fix all
  segments" is on, the last segment pair is dropped so the pair can still turn.

### 3.2 Pad entry/exit gateways

A `DP_GATEWAY` is a pair of anchor points (P, N) with optional entry lines and a priority.
`DP_GATEWAYS::BuildFromPrimitivePair` (`pns_diff_pair.cpp:453`):

- **Pair end is a segment/arc pair** (continuation, `buildDpContinuation`, `:634`): the gateway at the existing
  anchors (priority 100); if the end is directional and P/N are aligned, two angled gateways per wire, extending one
  wire by `gap * sin(22.5 deg)` (priority 20) and by `gap * sin(23.5 deg)` (priority 5; workaround for KiCad issue
  12459), for a 45-degree turn.
- **Pair end is a pad/via pair**: the pad shape gives a *fan distance*. Circle: generic only. Rect:
  `orthoFanDistance = 1.5 * (w + 1)` with `w` the longer side, `diagFanDistance = w - h`. Segment (oval) pad:
  `w + length` and `length`. Polygon/compound: bounding box like rect (`:489-545`). If the two pad centres are axis-
  or diagonal-aligned, four fan-out gateways: a stub of `orthoFanDistance` or `diagFanDistance` away from the pad
  pair, then widening to the target gap (`d = max(0, pad distance - gap)`), priorities 100 (ortho) and 99 (diagonal)
  (`:556-579`). The stub leaves *perpendicular to the line joining the two pads*, in both directions.
- **Generic gateways** (`BuildGeneric`, `:684`) for any pad pair, from the straight and diagonal lines through each
  pad: (a) the *midpoint exit* between the pads (collinear case; priority 2 when pad distance > 3 * gap, else 1;
  allows a right-angle join), plus four side-by-side exits; (b) intersections of the pads' straight/diagonal lines,
  gateway pair at `gap / sqrt2` from the intersection, obtuse entry only, priority 10 (pads > 3 * gap apart) or 20;
  (c) mixed straight-diagonal intersections (priority 0), acute angles skipped.
- **Target at the cursor** (`BuildForCursor`, `:581`): 8 gateways (4 diagonal + 4 orthogonal axes, centred on the
  cursor, pitch = gap). Within `gap/2` of the extension of the start direction only the straight ones are kept,
  projected onto that line (`routeHead`, `:722-733`); otherwise all (a 45-degree turn is allowed).
- **Selection** `FitGateways` (`:371`): all entry x target pairs, each with the preferred and the opposite posture
  (the opposite gets -3), `score = posture + entry.priority + target.priority`; best valid score wins. This is the
  docs' "short 'fan out' section to minimize the length of track where the differential pair is not coupled" (docs,
  "Routing differential pairs").
- Uncoupled stubs are therefore about 1.5 x pad length (rect pad) at each end, bounded only by a
  `diff_pair_uncoupled` rule.

### 3.3 Corners, inner/outer wire, skew per bend

- The placer produces **mitred 45-degree polylines only** (`BuildInitialTrace`, default mode); no use of
  `CORNER_MODE`, arcs or fillets in `pns_diff_pair_placer.cpp` or `pns_diff_pair.cpp`. The 45/90/arc corner setting
  of the router menu (`router_tool.cpp:616-640`) belongs to the single-track placer (NOT VERIFIED in the GUI). DRC and
  tuning code do handle arcs in pairs (arc-arc coupling, `:108`).
- P and N are separate polylines, so the outer wire of a bend is longer. For a bend of angle theta with centre pitch
  p the miter difference is `2 p tan(theta/2)`: 0.828 p at 45 degrees, 2 p at 90 degrees. KiCad does nothing about it
  while routing; `DIFF_PAIR::Skew` = `lenP - lenN` (`:863`) only scores walkaround candidates and feeds the tuners.

### 3.4 Via pairs

- `ToggleVia` (`:100`, hotkey V) makes the target gateways via-fitting (`SetFitVias`). In `BuildForCursor` the anchor
  distance becomes `viaGap + viaDiameter` (centre to centre) and `BuildGeneric(..., aViaMode=true)` builds entry lines
  only: the two vias sit symmetrically about the cursor, axis at a multiple of 45 degrees chosen by `FitGateways`.
- `viaGap()` = `SIZES_SETTINGS::EffectiveDiffPairViaGap` (`pns_sizes_settings.h:146`) = `max(DiffPairViaGap,
  DiffPairHoleToHole - 2*annular, DiffPairCopperToHole - annular)`, annular = (via diameter - drill)/2. Hole-to-hole
  and copper-to-hole come from DRC constraint queries (`pns_kicad_iface.cpp:1286-1325`). Docs: "These vias will be
  placed as close as possible to each other while respecting the design rules for copper and hole-to-hole
  clearance."
- **Which via gap**: in netclass mode `diffPairViaGap = max(min clearance, pair gap rule value)`
  (`pns_kicad_iface.cpp:1264`); the netclass field `diff_pair_via_gap` is *not* read there. It is read only through
  `GetCurrentDiffPairViaGap` (`board_design_settings.cpp:1596`, default netclass) in the non-netclass branch, and
  copied to the custom size in `BOARD::SynchronizeNetsAndNetClasses` (`board.cpp:3074`). Read from source, not
  tested in the GUI. **topor differs on purpose** (user 2026-11-10): its base via gap is the netclass
  `diff_pair_via_gap` (the pair gap when the class sets none), then the same `EffectiveDiffPairViaGap` floor
  (`toporlib/diffpair.py`).
- Both vias are added on `FixRoute` with the pair's nets (`:826-831`); the next layer starts from the via pair
  (`SetLayer`, `:620+`).
- Measured: a private board's USB vias are 0.6 / 0.3 mm at centre pitch 0.85 mm = edge gap 0.25 mm = its netclass
  pair gap, consistent with the formula.

### 3.5 When the gap does not fit

- **No uncoupling fallback** in `routeHead`: without a valid `FitGateways` candidate it returns the last good trace
  (`m_currentTraceOk`), `rhMarkObstacles` reports `m_fitOk = false` and `FixRoute` refuses unless "allow DRC
  violations" (`:815`). The pair stops at the last position that fits.
- Uncoupling arises only inside walkaround/shove (3.6): the second wire is shoved with `ForceClearance(gap - 2 *
  PNS_HULL_MARGIN)` (`:254`) and the optimizer re-merges segments to maximise coupled length. Docs (constraint
  `diff_pair_uncoupled`): "or becomes uncoupled to pass around another object such as a via".

### 3.6 Walkaround and shove as one object

- `rhWalkOnly`/`rhShoveOnly` (`:331`, `:359`): `tryWalkDp` (`:286`) tries four variants (P or N first x clockwise or
  anticlockwise). `attemptWalk` (`:207`) walks one wire around the obstacle (`WALKAROUND`, shortest policy), then
  shoves the other wire out of its way with the pair-gap clearance; up to 3 iterations, alternating. Candidates are
  scored `1 + coupledLength + 3 * |skew|` and the **smallest** wins (`:297-312`; favours short coupled length, which
  looks unintended: NOT VERIFIED). The winner goes through `OPTIMIZER::Optimize(DIFF_PAIR)` = `mergeDpSegments`
  (`pns_optimizer.cpp:1372`), which merges vertices and picks bypasses that increase coupled length within the gap
  range.
- In shove mode the walked pair is inserted as two heads into `SHOVE`, so other nets are pushed.
- `propagateDpHeadForces` (`:125`) pushes the cursor away from solid obstacles with a virtual disc of diameter
  `gap + 2 * width` (the pair's envelope) before building gateways.

### 3.7 Tuning

- **DP length tuner** (`PNS::DP_MEANDER_PLACER`, `pns_dp_meander_placer.cpp`): works only on **coupled** segment pairs
  (`CoupledSegmentPairs`); baseline = midpoints of the coupled P/N segments, meanders on the centre line with
  `SetBaselineOffset((gap + width)/2)` so both wires follow (`:276`). Uncoupled stretches cannot be tuned with it
  (docs, "Length tuning"). Target: `length` rule or pattern property; compares `max(lengthP, lengthN)`.
- **Skew tuner** (`PNS::MEANDER_SKEW_PLACER`, `pns_meander_skew_placer.cpp`): meanders **one wire** (the one clicked,
  normally the shorter) to `coupledLength + target skew` (`:210`); target = `opt` of the `skew` rule, else `min`,
  else 0 (docs, constraint `skew`).
- Shapes (`pns_meander.h`): single- or double-sided; rounded (arc, default radius 80 %) or chamfered corners; initial
  side left/right/default. Settings: `min_amplitude` 0.2 mm, `max_amplitude` 1.0 mm, `spacing` 1.0 mm (pair) /
  0.6 mm (single, skew), step 0.05 mm, length tolerance 0. Meanders go at the cursor on the chosen track; there is no
  automatic placement "where the mismatch arises".
- Length used: physical length with via stackup height (default on), pad-to-die, or propagation delay with a tuning
  profile (time domain).

## 4. File format

### 4.1 A routed pair

Two nets of ordinary items; nothing marks them as a pair. From the qmtech hand board:

    (segment (start ...) (end ...) (width 0.2) (layer "F.Cu") (net "ADV_TX0+") (uuid "..."))
    (segment (start ...) (end ...) (width 0.2) (layer "F.Cu") (net "ADV_TX0-") (uuid "..."))

(KiCad 10 files name nets as strings; the older 20211014 format used numeric ids with a net table.) Vias are two
`(via ...)` items, one per net. `.kicad_pro` has no pair list: only the `diff_pair_*` netclass fields, the
`diff_pair_dimensions` size list and the meander defaults.

### 4.2 Tuning patterns

Serialised by `PCB_IO_KICAD_SEXPR::format(const PCB_GENERATOR*)` (`pcb_io_kicad_sexpr.cpp:2513`) as a
`(generated ...)` group. Real sample from the qmtech hand board (single-ended; only `single` mode occurs on the
boards examined):

    (generated (uuid "576d8174-...") (type tuning_pattern) (name "Tuning Pattern") (layer "F.Cu")
      (base_line (pts (xy 106.904282 122.822718) (xy 103.339408 126.387592)))
      (corner_radius_percent 80) (end (xy 103.339408 126.387592)) (initial_side "left") (is_time_domain no)
      (last_diff_pair_gap 0.18) (last_netname "FPGA_SD_CLK") (last_status "too_short") (last_track_width 0.25)
      (last_tuning_length 0) (max_amplitude 0.5) (min_amplitude 0.2) (min_spacing 0.75)
      (origin (xy 106.904282 122.822718)) (override_custom_rules no) (rounded yes) (single_sided no)
      (target_delay ...) (target_length ...) (target_length_min/max ...) (target_skew 0)
      (target_skew_min -0.1) (target_skew_max 0.1) (tuning_mode "single")
      (members "uuid-of-track-1" "uuid-of-track-2" ...))

- Keys (`PCB_TUNING_PATTERN::GetProperties`, `pcb_tuning_pattern.cpp:1799`): `tuning_mode` (`single`, `diff_pair`,
  `diff_pair_skew`), `initial_side` (`default|left|right`), `last_status` (`too_long|too_short|tuned`),
  `is_time_domain`, `end`, `origin`, `base_line` (and `base_line_coupled` in pair mode), `corner_radius_percent`,
  `single_sided`, `rounded`, `max_amplitude`, `min_amplitude`, `min_spacing`, `target_length[_min|_max]`,
  `target_delay[_min|_max]`, `target_skew[_min|_max]`, `last_track_width`, `last_diff_pair_gap`,
  `last_tuning_length`, `last_netname`, `override_custom_rules`.
- The serpentine itself is **ordinary `segment`/`arc` items**, referenced by uuid in `(members ...)`. A pattern with an
  empty member list is not saved (`:2517`).
- Why it matters: DRC skips pattern members in the pair-coupling test. A serpentine written as plain tracks is
  measured by geometry and may trigger `diff_pair_gap_out_of_range` or `..._uncoupled_length_too_long`; written as a
  pattern it is invisible to those two checks (length and skew still count it).
- An editable pattern needs the `(generated)` block with `type tuning_pattern`, layer, `origin`, `end`, `base_line`
  (+ `base_line_coupled`), `tuning_mode`, the `last_*` values, the amplitude/spacing/corner values and the member
  uuids. Missing keys appear to keep defaults (the loader uses `get_to`), NOT VERIFIED on a hand-written pattern.
  topor writes no patterns (section 6.5); test "Update All Tuning Patterns" on a copy before it ever does.

## 5. Our boards

Hand-routed boards measured on copies: qmtech (`qmtech-minimig.kicad_pcb`), a private board, wiccon-2023. None has a
`.kicad_dru`, so there are no pair constraints at all. Method: segments only (no arcs in the pair nets), coupled =
parallel within 1 degree, same layer, overlapping projection, edge gap <= 0.35 mm; bends = degree-2 vertices turning
> 1 degree; lengths without vias.

**Validation against KiCad**: with a probe `.kicad_dru` (`diff_pair_uncoupled (max 0mm)`, `diff_pair_gap (max
0.5mm)`, `skew (max 0mm) (within_diff_pairs)`) KiCad reports uncoupled length qmtech TX0 8.6252, TX1 9.3555, TX2
9.2741, TXC 9.3614, USB_C 1.2894, private board USB 8.6329 mm; the script gives the same to the third decimal. With a
loose gap limit (2 mm) KiCad reports less coupled length (its "nothing in between" test drops candidates), so use the
tight limit.

### 5.1 Pairs, rules, counts

| Board | KiCad name-pairs | Connections (n pads give n-1) | Netclass of pair | Rules |
|---|---|---|---|---|
| qmtech | `ADV_TX0+/-`, `ADV_TX1+/-`, `ADV_TX2+/-`, `ADV_TXC+/-` (4 pads per net), `USB_C_D+/-` (2 pads), `CLK_74.25_P/N` (1 pad each: nothing to route) | 4 x 2 x 3 + 2 x 1 = **26** | `ADV_TX*`: class `HDMI_TX` (track 0.2, dp width 0.16, dp gap 0.2, dp via gap 0.25, clearance 0.127, via 0.45/0.3); `USB_C_D*`: Default (track 0.25, dp width 0.2, gap 0.25, clearance 0.15, via 0.8/0.4) | none; board min clearance 0.09, min track 0.09 |
| a private board | `USB+/-` (5 pads per net) | 2 x 4 = **8** | Default (track 0.2, dp width 0.2, gap 0.25, via gap 0.25, clearance 0.2, via 0.6/0.3) | none; min clearance 0.1 |
| wiccon-2023 | **none** (KiCad 6 format, 38 nets with copper) | 0 | Default | none |

The qmtech hand routing of the HDMI pairs does not follow `HDMI_TX` (it uses width 0.2, gap 0.25, the Default pair
values). Hand layout is reference only.

### 5.2 Measured hand routing

| Pair | Length P / N (mm) | Skew P-N (mm) | Widths | Coupled at gap <= 0.35 | Uncoupled | Gap histogram (gap mm: coupled mm) | Bends P / N | Vias P / N |
|---|---|---|---|---|---|---|---|---|
| qm ADV_TX0 | 15.780 / 15.780 | 0.000 | 0.2 | 7.154 (45.3 %) | 8.625 | 0.25: 6.9, 0.9: 2.3, 0.8: 1.95, 0.86: 1.1 | 13 / 13 (all 45) | 0 / 0 |
| qm ADV_TX1 | 15.896 / 15.819 | +0.077 | 0.2 | 6.541 (41.2 %) | 9.356 | 0.25: 3.7, 0.9: 3.2, 0.33: 2.8, 0.8: 1.95 | 16 / 16 (14x45, 97, 38) | 0 / 0 |
| qm ADV_TX2 | 15.889 / 15.889 | 0.000 | 0.2 | 6.615 (41.6 %) | 9.274 | 0.25: 6.5, 0.9: 3.2, 0.8: 1.95 | 16 / 16 (14x45, 97, 38) | 0 / 0 |
| qm ADV_TXC | 15.906 / 15.906 | 0.000 | 0.2 | 6.544 (41.1 %) | 9.361 | 0.25: 6.3, 0.9: 3.2, 0.8: 1.95 | 16 / 16 (14x45, 97, 38) | 0 / 0 |
| qm USB_C_D | 2.652 / 2.557 | +0.094 (KiCad with via height: -3.195) | 0.28 | 1.362 (52.3 %) | 1.289 | 0.22: 0.63, 0.27: 0.58, 0.34: 0.1 | 4 / 2 (about 45) | 2 / 0 (unpaired) |
| private board USB | 40.391 / 41.192 | -0.801 (KiCad: -0.779) | 0.2 | 32.559 (79.8 %) | 8.633 | 0.25: 25.9, 0.20: 5.1, 0.30: 1.6, 0.65: 1.4 | 13 / 18 (45, one 90) | 2 / 2, pitch 0.85 |

- **Gap**: mostly the Default pair gap, 0.25 mm. The HDMI pairs also run loosely at 0.8-0.9 mm over about 5 mm (near
  the HDMI connector and the ESD array), hence only 41-45 % coupled at the intended gap; with a 2.0 mm limit about
  84 %.
- **Uncoupled at the ends**: qmtech ADV7511 pads 0 (the pair leaves the pad coupled); HDMI connector pads 2.34 mm on
  P and N (fan-out at gap 0.9); ESD array pads 0.14-1.8 mm; USB_C_D 0. Private board: 0 to 3.05 mm. Order of
  magnitude only (several tracks touch one pad).
- **Bends**: all 45 degrees except one 90 and one 97/38 pair. Skew is exactly 0 on three of four HDMI pairs with 13-16
  bends each: the hand layout keeps bends symmetric (cancelling).
- **Vias**: only USB_C_D (two on P, none on N: 3.2 mm skew in KiCad's accounting) and the private board's USB (two
  matched pairs).

### 5.3 KiCad DRC on the hand boards

`kicad-cli pcb drc --severity-all` (10.0.8, copies): **0 pair violations** on all three boards (qmtech 171 items in
total, private board 207, wiccon 48, none pair-related). With the probe rules of the validation paragraph, qmtech and
the private board report uncoupled-length and skew violations, e.g. `Differential uncoupled length too long
(dp_uncoupled_probe maximum uncoupled length 0,0000 mm; actual 8,6329 mm)`. So pair rules cannot fail in a topor +
DRC pipeline unless the user wrote them.

## 6. topor's diff pairs (D7, built)

Plan decision (`wise-hatching-bunny.md`, "Diff pairs = a wide wire"): a pair is one wide wire in the plan, atomic,
one node in the crossing graph, early in the order, a via pair with its own fit check, a fan-out zone at the pads,
octilinear skew ~0.83 x pitch per 45-degree bend (cancelling bends preferred). Built in
`engine/src/topo/diffpair.rs` (plan, alias model, drawing, statistics), `engine/src/topo/factors/diffpair.rs`
(prices), `toporlib/diffpair.py` (detection, dimensions), options `[diffpair]` in `plugin/topor/schema.py`, patterns
in `harness/diffpair_patterns.py` (user rules 2026-11-08 .. 2026-11-10).

### 6.1 What matches KiCad

- The pair as one object with centre pitch `width + gap` and envelope `2w + gap`: KiCad's own head force uses
  `gap + 2 * width` (`pns_diff_pair_placer.cpp:136`). topor's planning width is `w + p / cos 22.5°` (`p = w + gap`):
  the envelope plus the room the outer track's 45-degree mitre needs.
- Via pair side by side with its own fit check (the lead's via is the disc round both), axis from
  `[diffpair] via_pair_axes` (default 0/45/90/135).
- The fan-out at pads is an uncoupled zone; KiCad bounds it only by `diff_pair_uncoupled`.
- The skew of `2 p tan(theta/2)` per bend is the miter geometry KiCad also produces and does not compensate.
- No pair-specific violation by default; violations only from user rules.

### 6.2 KiCad features and topor's status

| KiCad | topor |
|---|---|
| Separate pair width `diff_pair_width` | built: `[diffpair] width_source = "pair"` (default; `"track"` = the net's track width) |
| Gap: netclass `diff_pair_gap`, custom rule `diff_pair_gap (opt)` wins, floored at board min clearance; min/max for checking | built (`toporlib/diffpair.py`; `[diffpair] gap_mm` overrides). Tuning profiles are not read |
| Coupled clearance override (`isCoupledDiffPair`) | built: the checker judges P against N by the pair gap |
| Via pair pitch = via diameter + `EffectiveDiffPairViaGap` | built, base = netclass `diff_pair_via_gap` (3.4; `[diffpair] via_gap_mm` overrides); pair via = smallest legal via (`[diffpair] via = "smallest"`, user 2026-11-12) |
| Gap tolerance +-10 um for "coupled" | built: `[diffpair] gap_tolerance_mm = 0.01` |
| Gateway catalogue at pads (3.2) | partly: the drawing searches the zip point (TopoR's movable split, 6.3 manual p. 171) along the centre line within `[diffpair] zip_max_mm` (3.0); KiCad's 1.5 x pad fan distance is used to price a pin between the partners (`diffpair::singles_cheaper`) |
| Name detection with trailing digits/`_`, full name | built (1.3) |
| Narrower start gap within 4 x gap (BGA neckdown) | not built |
| Pair-aware walkaround/optimiser | no equivalent: topor plans topologically, the pair is one wire |
| Skew length with via barrel height, pad-to-die, time domain | not built: skew = track length P - N |
| Tuning patterns as `(generated)` groups | not built |

### 6.3 Where topor departs from KiCad

1. **Uncoupling.** KiCad may part a pair round an obstacle. topor keeps the pair atomic; a pair whose pads do not
   pair up one to one (or with a pin between the partners where singles are cheaper) is routed as two single nets at
   the pair width and reported uncoupled, never dropped. A graded "split round an obstacle" move is not built.
2. **Corners.** KiCad's pair placer draws mitred 45-degree corners only. topor draws the two tracks as offsets of the
   centre line in the `[drawing] style` (octilinear or any-angle). Concentric arc corners at constant gap are not
   built.
3. **Skew.** KiCad compensates only on demand with the skew tuner. topor prices skew as a graded factor
   (`dp_skew`), so opposite bends cancel; no meanders.
4. **Polarity.** KiCad's `BuildInitial` rejects P crossing N; polarity follows the pad order. topor prices a pair
   whose P and N swap sides between the ends with `dp_polarity_cross` (effectively prohibitive). The via-pair
   turn-back swap of `harness/diffpair_patterns.py` (`[diffpair] swap`) is not built.
5. **Reporting.** KiCad reports nothing without rules. topor writes one statistics line per pair connection always,
   and KiCad-style violation lines only when a matching rule exists (6.4).

### 6.4 Settings, factors, reporting (as built)

Settings `[diffpair]` (defaults from KiCad; full text in the generated `docs/user/configuration.md`):

| Setting | Default | Meaning |
|---|---|---|
| `enabled` | `true` | route pairs coupled; `false` = their connections stay unrouted and are listed (DIFF_PAIRS_SKIPPED) |
| `detect` | `"kicad"` | `MatchDpSuffix` on the full name (1.1); `"off"` |
| `pairs` | `{}` | extra pairs: positive net -> negative net |
| `width_source` | `"pair"` | netclass `diff_pair_width` (else board min track); `"track"` = net track width |
| `gap_mm` | `0` | 0 = KiCad's gap (2.2); a number overrides |
| `via` | `"smallest"` | smallest legal via that carries the pair width; `"net_class"` = the P net's class via |
| `via_gap_mm` | `0` | 0 = netclass `diff_pair_via_gap` (pair gap if unset), floored by hole rules (3.4) |
| `gap_tolerance_mm` | `0.01` | "coupled" band |
| `max_uncoupled_mm` | `0` | 0 = from rule `diff_pair_uncoupled (max ..)`, else no limit; the `dp_uncoupled` knee |
| `skew_max_mm` | `0` | 0 = from rule `skew (max ..)`, else no limit; the `dp_skew` knee |
| `zip_max_mm` | `3.0` | how far from a pad or via pair the tracks may run apart before meeting at the gap |
| `via_pair_axes` | `[0, 45, 90, 135]` | allowed via-pair axis angles |

Factors (graded, steeper by 4 per mm past a rule's limit; weights in [factors.md](factors.md)): `dp_uncoupled`
(per mm not coupled at the gap), `dp_skew` (per mm of P - N; estimate `sum 2 s p tan(theta/2)` over the centre-line
bends), `dp_gap_deviation` (coupled-looking stretch off the gap by more than the tolerance), `dp_via_unpaired` (a via
without its partner), `dp_polarity_cross` (P and N swap sides, prohibitive).

Reporting (`engine/src/topo/core.rs`): per pair connection a line with length P/N, skew and bend estimate, coupled
share at the gap, uncoupled length at each end, vias, and POLARITY when P and N swap. In KiCad's terms, only when the
rule exists: `Differential uncoupled length too long (<rule> maximum uncoupled length X; actual Y)`, `Skew between
tracks out of range (rule '<rule>' max skew X; actual Y)`, `Differential pair gap out of range (<rule> maximum gap X;
actual Y)` (the gap is raised to a rule's minimum, so only the maximum can fail).

### 6.5 Not built

Tuning patterns and meanders; tuning profiles; via barrel height in skew; KiCad's full gateway catalogue; the BGA
neckdown start window; a graded split round an obstacle; arc corners at constant gap; the via-pair polarity swap.

## 7. NOT VERIFIED / limits

- No interactive KiCad session: GUI behaviour (corner mode with pairs, key bindings, menus) from source and docs only.
- Rule evaluation order inside `DRC_ENGINE::EvalRules` from the docs plus load order, not the loop.
- Netclass assignment of the measured nets approximated with `fnmatch`, not read back from KiCad.
- The `tryWalkDp` selection looks reversed (smallest of `1 + coupled + 3 |skew|`); not confirmed as intended.
- Pair-mode tuning-pattern keys are from source (only single mode on the boards examined); a hand-written
  `(generated)` with missing keys is untested.
- The router ignoring the netclass `diff_pair_via_gap` in netclass mode is read from source (3.4).
- End (pad) lengths on multi-pad parts are approximate. Coupled/uncoupled lengths are validated against KiCad's DRC
  at gap limit 0.5 mm on qmtech and the private board.
- Literature: TopoR treats a pair as "zipped" wires with a movable "slider" where the pair splits, minimum 3 x pair
  width straight length to zip (Eremex TopoR 6.3 manual, "Routing Differential Pairs", PDF p. 171), pairs restored by
  wires that obey the gap (p. 160), serpentines on zipped or unzipped parts (Lysenko & Polubasov, Electronics NTB
  2/2010, `docs/literature/lysenko-polubasov-electronics-ru-highspeed-topor.txt`). The same idea as KiCad's
  coupled/uncoupled split, with the split point as an explicit object. No numeric KiCad-style fan-out rules found in
  TopoR's documentation.
