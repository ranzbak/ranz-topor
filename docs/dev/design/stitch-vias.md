# stitch-vias: stitching vias after routing, before the zone refill

Built 2026-11-21/22 (rounds 1-5, lead-approved). Where a pour pad gets its own fan-out via before routing, and the
dog-bone for a pad whose spokes are all cut, see [pour-pads.md](pour-pads.md).

## Base (D4, `topo/stitch.rs` + `pourcheck.rs`)

`pourcheck` rasters every (pour, layer) fill as KiCad would refill it, labels the islands (also those KiCad drops) and
joins islands, pads, vias and tracks by union-find. A **piece** is an island of one (pour, layer) in this estimate.
Before this note, `stitch` fixed only cut pieces KiCad keeps, with one via each, a pad stub and an island join as
fallbacks.

## Classes

One pass each, in this order, the refill estimate redone between classes:
1. **cut** (a piece KiCad keeps, off the main component): `n = max(stitch_min_vias, ceil(A / p²))` where room allows;
   a single via is still placed and reported. Fallbacks when the piece has no site: pad stub (coarse then fine
   lattice, `STUB_LATTICES`), dog-bone
   ([pour-pads.md](pour-pads.md#3-dog-bone-for-a-pad-whose-spokes-are-all-cut-planes-stitch_dogbone)), island join
   (`join_islands`).
2. **dropped** (a pad-less island KiCad would remove; `stitch_dropped`): stitched so the copper stays, same n rule,
   only when `A >= p² / 4`. An island overlapping a mask opening that exposes another net on its layer is not stitched
   (it would make a `solder_mask_bridge`).
3. **thin** (in main, held by a neck narrower than `stitch_thin_mm`): the main island eroded by `thin_mm / 2`; a core
   with no own-net via or THT pad gets n vias.
4. **area** (`stitch_area`, default off): every lattice point of the main pour farther than a pitch from every own-net
   via gets one (classic stitching, as Altium's via-stitching tool).

Class 1 runs per variant (it is part of judging: open items). Classes 2-4 run once on the picked result in
`stitch_pours`, before the hand-off, so the plugin's refill sees them; they count in the via total as "pour stitching"
and do not change which variant is picked.

## Site area and price

A site needs fill depth >= r_via + max(zone min width, min_connection) on this layer **and** solid fill of a net's pour
on another layer, in that layer's main component (no dangling vias; a piece with no other pour layer below gets none).
Via = net-class size (first of `via_sizes`). Legality = the checker plus the `own_pad_ok` / `own_copper_ok` sliver
rules, and no via disc in a mask opening that exposes another net (a through via shows on both outer layers; the
exporters list F.Mask / B.Mask graphics as `mask_openings`).

Price, graded, no cutoffs:
- `via_squeeze(slack)` on both layers;
- foreign-pad proximity, `k x max(0, 1 - d / 1 mm)²` (`PROX_PRICE_NM`, `PROX_REACH_NM`: keeps pin rows and fan-out
  room free);
- inside a BGA area `bga_share_cost` via prices (power via rules: under a BGA = last resort);
- antipad neck in another net's pour fill: `pitch x (1 - neck / thin)²` per such pour layer (`plane_neck`), neck = fill
  depth - via radius - the pour's clearance, thin = `stitch_thin_mm` (1 mm when 0). Classes 2-4 skip a site whose
  neck goes to zero (price = a via's value); class 1 takes it last.

A site priced at or above the value of a via is skipped, not the end of the piece. Own-net copper refusals do not
count towards `MAX_TRIES`.

## Placement: lattice, then extremities (`Ctx::place_piece`)

User 2026-11-22: "looks like random placement, I expected either for the placer to search for the corners, or to have
a placement grid". The board has one lattice (`Raster::lattice_sites`, origin = the grid origin, pitch
`stitch_pitch_x_mm` x `stitch_pitch_y_mm`, `stitch_lattice` = staggered: odd rows shifted by x/2), no per-piece offset.
- **Lattice fill** (`place_lattice`): a piece whose site area holds at least `stitch_min_vias` legal lattice points gets
  vias on lattice points only (at most `want`; farthest-point among them when fewer are wanted). Rows line up across
  pieces.
- **Extremities**: a piece with fewer legal lattice points (or lattice points refused) gets the rest up to
  `stitch_min_vias` at its extremities: farthest-point over the legal via-grid sites, seeded at the site farthest from
  the centroid, no saturation (score = distance to the nearest chosen via - site cost). A rectangle gets opposite
  corners first; a strip or a thin-neck core its two ends. A corner moves inward while the squeeze price falls faster
  than the distance it gives up.
- **Blocked lattice point**: `stitch_nudge_mm` (default 0 = drop it; > 0 = move to a via-grid point at most that far,
  priced 2 x distance on top). Default drop keeps 100 % on the lattice or at a corner; the extremity rule keeps the
  minimum.
- `stitch_min_vias = 1` with a one-via piece keeps the D4 rule (first via near the pad): bit-identical.
- `stitch_per_area = false`: every piece gets `stitch_min_vias` only.
- `stitch_area` uses the lattice-only rule (value = pitch, so a BGA site is never worth a via; blocked points dropped).

## Grid

- One grid source: the plugin resolves the grid with `topor/grid.py resolve` (`[drawing] grid_mm`, else KiCad's
  pcbnew.json, the via grid override first) also when grid_snap is off and stitching is on (`run.grid_run_options`).
  The engine reads `Options::grid_via_nm` (else `grid_track_nm`) and `grid_origin_nm`. `StitchGrid::grid_at(p)`
  returns the grid at a point (one grid today; a BGA ball grid would plug in there).
- The lattice pitch is rounded to a multiple of the via grid (at least one step; a changed pitch is named in the run
  log); the stagger shift is half the x pitch rounded to the grid; so every lattice point is a grid point.
- `stitch_on_grid` (default true; no grid found = a warning and no grid).
- **Extra stitching vias never leave the via grid** (user 2026-11-22: "Off-grid: NEVER"): with a via grid,
  `Ctx::sites` offers only grid points (a raster site gives the grid points of its cell). A piece that gets fewer vias
  than wanted says why, naming the piece ("no more legal site on the via grid G x G mm; N legal spot(s) between grid
  points not used ...", "fewer legal board-lattice points than wanted", "no spot of the piece has room for a via that
  also stands in the net's fill on another layer").
- **A connection via may leave the grid** (user via the lead 2026-11-22: "when it doesn't fit wires can be pushed off
  grid, same like in KiCAD"): a cut piece whose `place_piece` found no grid site gets its first via with
  `Ctx::off_ok`: legal raster points off the grid at cost + `off_grid` x amount (the grid-snap price). A pad stub tries
  every grid point of every pad first, then off-grid ray points. Each such via gets a warning (`STITCH_OFF_GRID`).

## Tried and rejected

- Seeding class 1 at its pad and class 2 at the island's point, with saturated spread `min(d, pitch) - price` (r1-r4):
  rows drifted with the seed and the shortfall was filled from raster corners; wiccon had 30 of 84 vias on the lattice.
- A graded offset price for raster fallback sites (r4, `LATTICE_OFFSET_WEIGHT` 2.0, `k x d + off_grid x amount`):
  replaced in r5 by lattice-or-extremity and never off the grid.

## Options (`[planes]`, schema.py)

`stitch_islands` (true, class 1), `stitch_min_vias` (2, lead 2026-11-21: two for redundancy), `stitch_pitch_x_mm` =
`stitch_pitch_y_mm` (5.0), `stitch_lattice` (staggered; user 2026-11-22: "Default is staggered, I like it more"),
`stitch_dropped` (true), `stitch_thin_mm` (1.0, 0 = class 3 off), `stitch_area` (false), `stitch_on_grid` (true),
`stitch_nudge_mm` (0), `stitch_per_area` (true), `stitch_dogbone` (true), `join_islands` (true). KiCad pointers: zone
properties (min width, island removal) and Board Setup -> vias.

## Literature

- TopoR does not stitch: TopoR 6.3 manual p. 121 (islands are left to the user), p. 184 (pour last); TopoR 5.0 help
  (plane integrity not verified).
- Pitch: Altium "Via Stitching & Via Shielding": no further apart than λ/10, preferably λ/20; sites that would break a
  rule are skipped (the lattice-plus-checker model). ST AN5923 gives λg/20 <= D <= λg/10 (page not checked locally).
  5 mm ≈ λg/20 at about 1.5 GHz in FR4.

## Invariants

- No new DRC class. Every via: net-class size, checker-legal, own-net sliver-free, in solid fill on >= 2 layers of its
  net (never dangling).
- Copper is the same for any thread count. Stitching off = the copper before it, bit-identical.

## Tests

- `engine/tests/topo_stitch_vias.rs`, `topo_stitch_vias_adv.rs`: per class (dropped island, thin neck, small dropped
  island, area at the pitch), lattice spacing and origin, straight / staggered, opposite corners, strip ends, blocked
  point dropped or nudged on the grid, priced-out point, mask openings, plane neck, BGA, no via without pour on another
  layer, on the via grid, off-grid connection via ranking, room only between grid points -> no via and a warning,
  `stitch_per_area = false`.
- Pattern `stitch_pieces` (its generator was removed 2026-12-07; engine/tests/topo_stitch_vias.rs covers each piece), APPROVED by user 2026-11-22: a 2-layer board, GND on both, F.Cu cut into a
  padded piece, a pad-less piece, a thin-neck piece and a piece with no B.Cu below (expect 0 vias), plus a small piece
  (2 corner vias) and a strip (two ends).
