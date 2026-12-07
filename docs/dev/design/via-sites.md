# via-sites: a planned via without a site, priced by its shortfall

Merged from three branch notes: tw6-via-sites (TW6, 2026-11-18/19), site-price-cost (2026-11-20) and
graded-nosite-pick (2026-12-03). The room measure itself (KiCad rules, cuts, drawing) is in [via-room.md](via-room.md);
moving a planned via along its wire is in [via-reloc-pack.md](via-reloc-pack.md) and
[via-band-side.md](via-band-side.md#e-relocation-prices-the-deficit-graded-very-high-no-hard-refusal).

## Problem

A connection is "via-site forced" when the drawing has to place a via with no legal site (first failed check
`via k of n: no site in its interval`). On qm det s0 (main de9e3977): 6 such connections (ADV_DDCSCL with 18
violations, ADV_DVDD, ADV_SCL, MAX_SCLK, Net-(U7-PVSS), USB_VBUS), 8 forced vias, 15 vias handed to the drawing without
a site. 4 of the 6 put their via next to a 0.5 mm pitch pin. bornhack (old rev, indicative): 37 such connections, 29 at
U6.

The loop did not remove them. A site-less via counts as one violation (`CapModel::violations`: `nosite` adds 1), but:
the layering prices every via the same, so it cannot move a via to a stretch with a site; the re-lay search sees a flat
crossing price; `CapModel::optimise` moves a via only inside its own interval; and the layering and the packer used two
different site tests. The parts below give the loop a graded price and alternatives. Each part has its own option.

## A. One room measure, graded

`[vias] site_price` = "off" (default) | "graded" (needs `[capacity] via_cuts`).
- `Packer::site_room(t, net, s)` = the cached largest free radius over the triangle's static candidate points
  (`tri_site_points`); `Packer::via_site` = `site_room >= r`. One measure for the plan, the drawing and the pad
  exits' via term.
- `Packer::site_deficit(room, d)` = `min(d, max(0, d/2 - room))`; `Packer::site_amount(room, d, s)` =
  `1 + deficit / (d + s)` without a site, 0 with one. The same form as CM1's `1 + over / pitch`: the step at
  deficit 0 is the violation itself; the slack above 0 is already priced by `via_squeeze`. No threshold.
- Plan: `Frame::site_over` adds `Σ deficit / (d + s)` at each planned via point (`cutflow::point_free`, the same
  measure) to the wire's CM1 entry (`Frame::wire_over`), so the undo log, lane overlays, viacheck and the local judge
  cover it; the count stays `nosite`'s. `Frame::rank` orders site-less traversals by deficit.
- Pad exits: the `[capacity] pad_exits` via term (c) is off when the site price is on (one quantity, one count;
  lead decision 2026-11-19).
- "graded" turns on `[capacity] via_disc_height` (its "auto", unless set), so the plan prices the room at the via's
  real point and the drawing packs the discs at the same height (`Drawer::set_wire_layers`, `Drawer::relayer`).
  Measured: site_price without the disc height doubled qm's unconnected. tw4-r2 (2b) had shown the reverse: the plan's
  disc height alone cut predicted errors 197 -> 74-83 but drawn drawing_loss rose 198 -> 229-255, because the drawing
  still packed at height 0.
- Not done: the drawing's `via_candidates` ranking stays the drawing's own (its checker is KiCad's rule).

**Memo** (site-price-cost (1), 2026-11-20). `Frame::site_over` called `cutflow::point_free` (O(obstacles)) for every
planned via on every position `optimise` tried. `Packer::point_free_cached` memoises it per (point bits, net, clearance
bits); the values are pure, so the copper is unchanged. Cap `pack::POINT_FREE_MEMO_CAP` = 2^20 entries, then the memo
is cleared (a test with cap 3 gives the same copper). qm det s0, graded: user cpu 805 -> 102 s, `CapModel::optimise`
14.97 -> 0.56 ms per call; 14.5k entries on qm, 5.0k on esp.

## B. The no-via alternative priced against it

- **Layering** (under `site_price = "graded"`, `LayerParams::site_price`). `layers::site_amount` = the best
  `site_room` over the traversals strictly between the two events, else the end traversals, as `site_amount`.
  `assign_two`: each domain-graph edge weighs `via_mm + cap_mm x amount`; `assign_n`: `Costs::site` per event and
  `Costs::trans_at`. The exact max-cut then puts the via on a stretch with a site, hands it to a crosser with room, or
  keeps both wires on one layer (Dayan & Dai 1993 pp. 12-13: a via cost per point beside the no-via branch).
  `d_edge` is static per stretch and cached in `StretchCache`.
- **Search** (`[factors] via_site_social`, factors/via_site_social.rs, opt-in, weight 0 = off and bit-equal). In
  `init::arc_chords` each different-net crossing adds `site_mm x min(A_own(t), A_o(o, k))`, A = `Packer::site_amount`.
  `A_own(t)`: the connection's own room in the crossing's triangle (`State::site_own`). `A_o(o, k)`:
  `State::site_k[o][k]` from the loop's layering (`State::mark_site_k`, called through `State::apply_layering`, so the
  layering and site_k come from the same events): inside a via interval the best room over the interval, elsewhere the
  traversal's own room. The path round (0 vias, longer) then competes with the crossing (Polubasov 2010 fig. 4: a
  penalty for crossing a stretch that carries a via). `pack::SiteRooms` (the packer's cache, shared) is set only when
  the weight is > 0.

## C. Lead via end

Under `site_price`: `Packer::lead_ends` and `Frame::lead_via`. A layer change at a lead end of a continued dangling
end takes the lead's via end (`KeptEndOut::via_end`, exact room, see [exist-term.md](exist-term.md)) as its point
(`vpts`) and has a site: the same point the drawing's `Drawer::lead_via_site` takes. Without a via end, A's static room.

## D. Room for planned crossers between a via pair

`[vias] pair_room` (default false), with `[vias] relocate`. `relocate_vias` collects per wire the crossers' arcs on the
track (`track_crossing`) and, per consecutive via pair, the crossers between the first via's interval end and the
second's start; `gap_at` then needs `rv + rv' + c + Σ (width)` between the pair (the items of CM1's via-to-via cut,
`viacut::pair_over`). A via whose site predicts a violation moves only for a larger gap (a dump showed a move from
-0.6 to -0.6 with zero gain).

Dump on `planned_crossing_window` (round 1): the cause there is the plan handing over a via interval with no site
(A/B), not the relocation of a legal pair; D's quantity is only the second refusal. The pattern went to CROSS-DRAW.

## Graded no-site depth

`[optimize] nosite_depth` (k, default 1.0, 0..10; 0 = the plain count, bit-identical). Evidence: pair-stub-price r3
picked a qm plan on predicted errors 61 < 64 while its no-site vias rose 13 -> 18 (one 0.8 mm short of room) and drawn
DRC went 70 -> 138.
- `CapModel::nosite_depth` = `Σ deficit / (d + s)` over `via_report` rows with `nosite`. `deficit` = the deeper of the
  static deficit at `Packer::measured_room` and the overlap with another net's planned via (`Frame::pair_room`,
  [via-room.md](via-room.md#plan-report-overlap-with-other-planned-vias)). A no-site via counts `1 + k x deficit /
  (d + s)`, below 2 at k = 1.
- `Packer::measured_room`: the site test's points and edge / hole / no-via limits, but rule areas that allow vias take
  no room (`Projection::rule_area`), and a triangle with an obstacle inside is measured, not `-inf`. Found when a
  whole-board no-tracks area gave every via the full depth (tw5_escape fixture).
- `Predicted::with_nosite(x)`: `graded += x`, `parts.nosite += x`, so every loop move sees the slope; the local judge
  takes `k x (after - before)` on its local models; `FinalCap` caches it for `measure_reuse`.
- `Criteria::nosite` (plans only, drawn rows 0); `Criteria::ranked()` adds `nosite x (1 + kind_extra[clearance])`.
- **Four bests stay apart** (lead 2026-12-03): the Shortest and Vias roles pick within `ranked < min + 1`
  (`archive::fewest_errors`, also the champions' pool), not `ranked == min`. Identical when every ranked value is an
  integer; with graded plans no role shows a plan another role ranks a whole error worse.
- TopoR ranks drawn counts (6.3 manual pp. 72-73); our plan count is a prediction of drawn violations, and a via 0.8 mm
  short predicts a cluster, 0.05 mm about one. Polubasov 2010 («Многовариантная оптимизация»): constant coefficients
  over the run, the same for every variant compared; k is.

## Removed

- **E, loop moves** (`[optimize] site_move`, `branch_move`, `site_move_detour`; FF-1c 2026-12-03, user decision D2
  "clean slate"; off by default, never promoted). After `pair_move`, the site-less interval with the largest amount
  got a re-lay of its own wire, of the two wires bounding the interval, or of the junction arms inside it (TopoR 6.3
  manual p. 179 "Shift vias", submode 2; Luzin, Popov & Popov 2013 p. 134 step 8.1), kept when the evaluation plus a
  graded detour price dropped. Old `topor.toml` keys get a "removed" message.
- **Escape budget in measured cost** (`[optimize] escape_budget = "cost"`, site-price-cost (2); FF-1c 2026-12-03 with
  the whole TW5 escape family). A deterministic cost counter calibrated to time replaced `escape_kappa x alive`.
  Leave-one-board-out never put all four boards within 0.8-1.25 (qm 0.45, wiccon 1.99), so "units" stayed the default.
  `LoopCtr` remains as the loop's work counter.

## Options

| option | part | default | meaning |
|---|---|---|---|
| `[vias] site_price` = off / graded | A, B layering, C | off | graded deficit, weighted domain graph, lead via end |
| `[capacity] via_disc_height` = auto / on / off | A | auto | auto = on with site_price graded |
| `[factors] via_site_social` (mm) | B search | 0 | crossing price x min(own, crossed) site amount |
| `[vias] pair_room` | D | false | relocation keeps the crossers' need between a via pair |
| `[optimize] nosite_depth` | depth | 1.0 | k of the shortfall in predicted errors and the pick |

## Literature

- TopoR 6.3 manual p. 179 (Shift Vias, three submodes; only submode 2 changes the topology), p. 176, p. 183.
- Dayan & Dai 1993 p. 10, p. 12, p. 13 Table 1: the search graph with a via cost per point and the no-via branch.
- Polubasov 2001 p. 4: a stretch between two crossings needs a via if its ends differ in layer; the domain-graph edge
  weighs +1 / -1, a weighted edge is the same model with real weights (`DomainGraph`).
- Polubasov 2010 «Перекладка проводников» fig. 4: a penalty for crossing a stretch that carries a via.
- Luzin, Popov & Popov 2013 p. 133 (S = Σ kᵢxᵢ), p. 134 step 8.1, p. 135 (force correction of via positions).
- None prices via room explicitly: the graded room is ours (graded factors, costly not failed). History: VS-PLAN
  pin_sites (2026-11-14) added dog-bone vertices to the CDT and qm via_site went 17/2/5 -> 26/31/78; TW6 adds none.

## Tests

- `engine/tests/topo_site_price.rs` (A + C): opt-in, graded and capped deficit, stored = fresh and focus exact with
  site_price + via_disc_height + pad_exits on the qm USB crop, off = default copper.
- `engine/tests/topo_site_social.rs` (B search): a crossing in a no-via keepout moves to where a via fits; 0 where the
  crossed wire's via has a site (the min); the interval amount; opt-in.
- `engine/tests/topo_cm1_room.rs`: `the_pick_takes_the_plan_with_the_smaller_no_site_shortfall` (two channels, 0.9 vs
  0.7 mm; equal at k = 0), `a_rule_area_that_allows_vias_takes_no_room_from_a_via`.
- Pack / memo: a tiny memo cap gives the same copper.
- Patterns (generator removed 2026-12-07, in git history), PROPOSED (not approved): `site_or_stay` (0-via path round a fine-pitch pin row
  against a crossing whose via has no room; expected 0 vias, geometry from ADV_SCL) and `lead_via_end` (a dangling lead
  with no via room at its end; expected: stay on the lead's layer or via at the lead's via end). Main already solves
  both (DRC 0), so they are acceptance guards, not reproducers. `interleaved_boundary` and the six via patterns
  (via_force_relocate, via_pair_slide, via_pair_redundant, via_size_rule, branch_point_relocate,
  branch_point_into_pad) were green at TW6.

## Known gaps

- The site test (`site_room_of`, the `nosite` count) still treats a via-allowed no-tracks area as copper, so a via
  under one counts "no site" with depth 0. Fixing the count moves every board's error count: its own item.
- `pair_room` partners outside the local model are not seen by the local judge.
- `site_price`, `via_site_social` and `pair_room` are still opt-in. TW6's targets for a default flip were: qm via-site
  forced 6 -> 0 (ADV_SCL and UART1_CTS/RTS with 0 vias, as the hand), bornhack 37 -> <= 10, `planned_crossing_window`
  4 -> 0 DRC, no new detour > 1.5 and KiCad new DRC not up in an equal-time A/B.
