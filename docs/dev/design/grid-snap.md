# grid-snap: drawn copper prefers the user's KiCad grid (pad snap first, packing first)

**What** (user rules 2026-11-17 / 2026-11-21). Track bends and vias land on the user's grid where that costs nothing
the plan or the rules need; the trace still ends at the pad centre, and where the grid does not fit, wires go off it
"same like in KiCad". So the grid is a graded price, never a cutoff. Precedence: legal > planned room of others > 45
degree form > bundle packing > length and bends > grid. Code: engine/src/topo/gridsnap.rs, plugin/topor/grid.py.

## Where the grid comes from (KiCad 10, checked on disk)

The grid *size* is an app setting, not in the project: `<settings>/pcbnew.json` `window.grid` (`sizes[]`, `last_size`,
and since KiCad 9 the per-item overrides `overrides_enabled`, `override_wires[_idx]`, `override_vias[_idx]`; KiCad's
router uses them for tracks and vias: `pcb_grid_helper.cpp` `GetItemGrid`, `GetGridSize`). The grid *origin* is in the
board (`(setup (grid_origin x y))`; over IPC `board.get_origin(BoardOriginType.GRID)`, kipy 0.8). The IPC API has no
grid size, so pcbnew.json is KiCad's last saved setting (a warning each run).

Source chain, first hit wins, reported in the result: (1) `[drawing] grid_mm` (number, default `"auto"`); (2) plugin:
the running KiCad version's pcbnew.json (read only), wire grid for tracks, via grid for vias; (3) none: a warning, grid
snap off. A grid above 0.5 mm: a warning, still used. Headless / harness runs use only (1). Settings folder by KiCad's
own rule (common/paths.cpp `PATHS::CalculateUserSettingsPath`, `grid.kicad_settings_dirs`): `$KICAD_CONFIG_HOME` if
set, else the platform config folder + `kicad` (`$XDG_CONFIG_HOME` or `~/.config` on Linux, `~/Library/Preferences`,
`%APPDATA%`), then `<major>.<minor>` from the IPC version; unknown version: the newest folder holding a pcbnew.json.
Model JSON: `grid_track_nm`, `grid_via_nm`, `grid_origin_nm`.

## Mechanism (`[drawing] grid_snap = "off" | "fallback" | "prefer"`, default off; off = no grid copper change)

- **Octilinear DP** (first draw, ERBS form and forced draw share it). Nodes: each taut vertex gets one grid companion
  (the nearest track-grid point not nearer the corner's obstacle, in the strip and clear), at most `GRID_NODES` = 48
  per run; the octagon extras get the grid through the grid Z connectors. Connectors: an elbow between two grid nodes
  bends on the grid; on square grids a Z also gets its middle leg on the grid step nearest the centred one. Price: every
  bend vertex pays `off_grid x min(1, d / d_max)` (d = distance to the nearest grid point, d_max = half the grid
  diagonal). `[factors] off_grid` default 0.15 mm (`OFF_GRID_MM`): below one 45 degree bend (0.25) and below the bundle
  pull of a leg over about 0.5 mm, so the grid never buys a bend and a bundle stays packed. Run ends (pad centres, vias,
  T points) are never priced (KiCad's pad anchor ranks above the grid: `computeAnchors`).
- **fallback**: the companions only in a second DP pass where the first leaves an any-angle stretch or a forced
  violation; the grid form replaces the plain one only when its whole DP price is lower (`fallback_takes`).
- **Vias** (plan, metric stage, viaopt.rs `grid_site`): after the force balance a via moves to a point of its grid cell
  inside the triangle of its site (the crossings round it stay the ones the plan priced). Then the plan copper goes
  through the pour-cut measure (`pourplan::undo_grid_cuts`): if the moves cut off more pour, the moves on the wires
  bounding a new cut-off piece go back, then if needed all of them. Report "grid snap: N of M via grid moves undone".
  `[planes] stitch_on_grid` puts stitching vias on the same grid.

## Forced copper and drills (r2/r3; apply with any `grid_snap`)

- Forced via site (`force_via_key = [shorts, drill, rest]`): short-first, then the via drill's `hole_clearance`
  deficits as KiCad measures them, then the plain clearance sum. Before, one sum let a site on a foreign track beat a
  site with only clearance deficits (esp IO8_SCL via on a +3V3 track).
- The checker keeps a via's drill violation apart from its copper violation (`Violation.drill`); `viol_kind` names the
  DRC class from the flag (esp IO8_SCL: KiCad 0.007 mm below the hole rule, the engine had reported 0.107 mm as
  clearance).
- Rejected (r3 isolation): a drill price on forced runs. It alone added 8 qmtech KiCad items, and KiCad counts a short
  over a via (`shorting_items` + `hole_clearance`) and over a track (`shorting_items` + `tracks_crossing`) as two items
  each, so it prefers nothing KiCad prefers.

## Off-grid survivors (planned, not built)

The design counted survivors by reason (`pad_leg`, `packed`, `room`, `any_angle`, `forced`, `fixed`) in a result.json
`grid` block with the on-grid fraction; no such count exists in the engine today. Hand layouts (no runs): vias mostly
on a grid (eprom 100 % on 0.05 mm, esp 82 % on 1 mil, qmtech 57 %), track vertices mostly not (<= 12 %; esp 39 %), so
the gain is mainly at vias and free legs.

**Literature.** TopoR routes gridless and snaps only in manual routing (TopoR 6.3 manual p. 238; TopoR 5.0 help flags
"Not in a grid"): this is KiCad-driven, not a TopoR step. Octilinear node / port model: Bast, Brosi & Storandt 2020
sections 3-4.

## Invariants and tests

- off = no grid change; with prefer the DP candidate set is a superset of off's. Pad-centre ends never move. Copper
  identical for any lane or thread count.
- Unit tests of the grid distance, companion point and price (square, rectangular, origin offset); octi.rs grid mode
  tests; draw.rs `force_via_takes_a_clearance_site_over_a_cheaper_short`; tests/plugin/test_grid.py (source chain,
  overrides, missing, coarse, settings folders). Pattern `grid_snap_bends`
  (harness/drc_patterns.py, APPROVED by the user 2026-11-21).
