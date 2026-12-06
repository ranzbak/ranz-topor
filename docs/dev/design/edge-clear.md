## edge-clear (2026-11-17): copper-to-edge as KiCad measures it, and the rule for a board edge clearance of 0

Case: fx pattern `edge_pads` (main 0a53849): 0.2 x 0.5 mm pads at x = 0.6, a 0.25 mm track, copper-to-edge 0.5. The
track's end disc at the pad centre was 0.025 mm into the edge clearance, and `edge_clear()` added half the Edge.Cuts
stroke. Rule A (a run end moves inside its pad when the centre breaks a static clearance) is in
[pad-centre.md](pad-centre.md) section 2.

### Rules
- **B. Copper-to-edge from the Edge.Cuts centre line**: `Rules::edge_clear() = edge_clearance`. KiCad 10 sets the
  stroke width 0 for edge shapes (pcbnew/drc/drc_test_provider_edge_clearance.cpp, tag 10.0.8 l. 295-298:
  `if( item->IsOnLayer( Edge_Cuts ) ) stroke.SetWidth( 0 );`); the 10.0.8 DRC of edge_pads reports "actual 0.4750 mm"
  for the track at 0.600 against a 0.05 mm-stroke edge. Every `edge_clear()` user (checker, obstacles, planner
  corridor `proj.edge_clear`, drawing, tidy, ERBS via the packer) and the raw `edge_clearance` users (exit stub,
  ignored-rule factor) agree.
- **C. `[rules] edge_clearance_zero`** (user decision 2026-11-17; `toporlib/edge_zero.py`, applied by
  `plugin/topor/run.py` to the engine's `rules.edge_clearance`), consulted only when the resolved copper-to-edge is 0
  (a non-zero Board Setup / custom value always wins); one value for all layers: `"zone_clearance"` (default) = the
  biggest clearance of the board's copper pours; `"board"` = 0 as KiCad; `"pours"` = the biggest per-layer least
  distance of the fills near the edge. KiCad's filler does not use a zone's clearance for the edge: Edge.Cuts is knocked
  out at `max(PHYSICAL_CLEARANCE, EDGE_CLEARANCE)` with line widths ignored (pcbnew/zone_filler.cpp tag 10.0.8,
  `ZONE_FILLER::buildCopperItemClearances`, lambda `knockoutGraphicClearance`, l. ~2409-2450); the zone local clearance
  enters only `CLEARANCE_CONSTRAINT` (pcbnew/drc/drc_engine.cpp `DRC_ENGINE::EvalRules` l. ~1983), the implicit
  edge constraint is `bds.m_CopperEdgeClearance` (l. 231-232). Measured on refilled wiccon / qmtech: the fills reach
  the edge line (0.00002 / 0.0005 mm), pour clearances 0.508 / 0.254. Every mode keeps the EDGE_CLEARANCE_ZERO warning
  (Board Setup -> Design Rules -> Constraints -> Copper to edge clearance) with the value used; report.md Settings.

### Invariants
- C is stricter than KiCad or equal, never looser; KiCad's DRC is unchanged by it.

### Tests
`check_clearance::edge_clearance_ignores_the_outline_stroke`; pytest `tests/test_fx_edge_pads.py` (KiCad DRC 0 and x
optimal, seq + erbs); `tests/plugin/test_edge_zero.py`; run flow `test_edge_zero_rule_c_*`,
`test_edge_non_zero_board_value_wins_in_the_run`.
