# clearance-floor (CB-6: DU-5, OP-9)

## What KiCad does (experiment, not literature)
Fixture `tests/fixtures/kicad_accepts/clearance_floor.*` (generator `harness/kicad_accepts.py make_clearance_floor`),
kicad-cli 10.0.8 DRC in an isolated home (replay: `python -m harness.kicad_accepts <dir> clearance_floor`, then
`python -m harness.kicad_accepts <dir>/clearance_floor.kicad_pcb clearance_floor_check`; tests/test_kicad_accepts.py). Board Setup minimum clearance 0.2 mm, Default class 0.2 mm, class TIGHT
0.1 mm (nets T*), custom rule CUSTOM `clearance (min 0.1mm)` for nets CA*/CB* (Default class). Two parallel 0.2 mm
tracks per case:

| case | nets | gap | KiCad DRC |
|---|---|---|---|
| CLS15 | TIGHT / TIGHT | 0.15 | violation "board minimum clearance 0.2" |
| CLS05 | TIGHT / TIGHT | 0.05 | violation "board minimum clearance 0.2" |
| CUS15 | CUSTOM / CUSTOM | 0.15 | **clean** (the rule wins below the minimum) |
| CUS05 | CUSTOM / CUSTOM | 0.05 | violation "rule 'CUSTOM' clearance 0.1" |
| MIX15 | TIGHT / Default | 0.15 | violation "netclass 'Default' 0.2" |
| DEF15 | Default / Default | 0.15 | violation "netclass 'Default' 0.2" |
| SHP15 | CUSTOM track / CUSTOM copper shape | 0.15 | **clean** |
| SHD15 | Default track / Default copper shape | 0.15 | violation "netclass 'Default' 0.2" |
| DPG25 | DP_P / DP_N, class gap 0.25, rule DPGAP `diff_pair_gap (min 0.3) (max 0.4)` | 0.25 | `diff_pair_gap_out_of_range` "DPGAP minimum gap 0.3" |

So: a net's clearance = the matching custom rule's value as is (also below the Board Setup minimum); else
max(net class clearance, Board Setup minimum). That is exactly what the plugin resolves today
(`toporlib/rules.py:444-461`, board authority = the default): `per_net.clearance` already holds KiCad's value.
The engine's extra `.max(min_clearance)` (checker `check.rs:591`, `vias.rs:86`, `board.rs` x8, `pourcheck.rs:1085`,
`model.rs:670`, `pourplan.rs:161`, `draw_phase.rs:279`, `fixed.rs:77,193`, `draw.rs:3008`, `diffpair.rs:251`,
`obstacle.rs:328,598`, `fuzz.rs:208`) is wrong for a custom rule below the minimum (CUS15: the checker reports a
phantom violation, the plan packs the net at 0.2) and a no-op everywhere else. OP-9 is real: KiCad checks the rule's
minimum gap, `toporlib/diffpair.py` takes the class gap 0.25.

## Rule (one lookup)
- `Rules::clearance_of(net) -> i64` (model.rs) = `net_rule(net).clearance`, doc: the value KiCad's DRC uses for the
  net's copper, as the plugin resolved it (custom rule as is, else class floored by the Board Setup minimum,
  fixture above). Every engine read of a net's copper clearance goes through it (decompose `Conn.clearance` ->
  `Wire.s`, draw.rs index `Ent.clear` + via room, vias.rs `net_clear`, board.rs obstacles, check.rs, pourcheck.rs,
  pourplan, draw_phase, fixed, witness, planes, stitch, classic obstacle.rs / fuzz.rs); every `.max(min_clearance)`
  on a clearance is deleted. `min_clearance` stays in the model for the plugin report and the diff-pair gap floor
  (`check.rs:336`, same as `diffpair.py:224`), not for net clearance.
- The floor lives once, in `toporlib/rules.py` (`base_clearance`), where KiCad applies it. No plugin change for DU-5
  (rules.py:455 is right; its comment gets the fixture as evidence).
- Regions (`clearance_regions`) unchanged: they replace, unfloored (KiCad: custom rule wins), already so.
- Via room: `vias::net_clear` is the term `pack::static_free` (CB-2) and the plan's via reach already use; it
  becomes `clearance_of(net) as f64` (+ margin as today); no parallel path.
- OP-9: `toporlib/diffpair.py` raises the pair gap to the rule's `gap_min` next to the board-minimum floor (source
  note "raised to rule X minimum gap"). Planner and checker both read `gap`, so both honour it (the checker's
  coupled relief `check.rs:336` then never goes below `gap_min`). No engine change.

## Invariants
- Engine checker violation set on the fixture model (exported by harness.model + toporlib.rules, board authority)
  = KiCad's clearance violation set by net pair: {TA, TB, CB, TC/DC, DA, DS}; CA, CS clean.
- `grep -n 'min_clearance' engine/src` hits only the model field, its default, the diff-pair gap floor and tests.
- Copper: identical on qm / esp / bh26 (resolved per-net clearances: none below the minimum on any of the three,
  checked with toporlib.rules on the snapshots); changes only on a board with a custom clearance below the minimum.

## Tests
- `engine/tests/clearance_floor.rs` (new): Checker on the fixture model's tracks = the KiCad set (fails on main:
  CUS15 flagged); one plan-side assert: decompose `Conn.clearance` of CA1 = 0.1 mm, of TA1 = 0.2 mm.
- `tests/test_kicad_accepts.py`: generator = fixture; kicad-cli DRC of the fixture = the recorded set (skips
  without kicad-cli); exported model = the engine fixture JSON. `tests/test_rules.py`: TA1 0.2, CA1 0.1.
  Diff pair test: DPGAP gap 0.3 (fails on main 0.25).
- Judged by: check_clearance, clearance_regions, npth_hole, tidy (the pad-end test sets min_clearance 240 um as a
  clearance: moved to the default class clearance), tests/test_rules.py; plus every binary reaching a changed
  function (grep). Copper hash det s0 qm / esp (copper_guard), bh26 det s0 DRC delta per type (1 unit).
