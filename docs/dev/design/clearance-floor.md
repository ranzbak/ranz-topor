# clearance-floor (CB-6: DU-5, OP-9): a net's clearance is the value KiCad's DRC uses

## What KiCad does (experiment, not literature)

Fixture `tests/fixtures/kicad_accepts/clearance_floor.*` (generator `harness/kicad_accepts.py make_clearance_floor`;
replay `python -m harness.kicad_accepts <dir> clearance_floor`, then
`python -m harness.kicad_accepts <dir>/clearance_floor.kicad_pcb clearance_floor_check`), kicad-cli 10.0.8 DRC.
Board Setup minimum clearance 0.2 mm, Default class 0.2, class TIGHT 0.1 (nets T*), custom rule CUSTOM
`clearance (min 0.1mm)` for nets CA*/CB* (Default class). Two parallel 0.2 mm tracks per case:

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

So a net's clearance = the matching custom rule's value as is (also below the Board Setup minimum); else
max(net class clearance, Board Setup minimum).

## Rule (as built)

- The floor lives once, in the plugin (`toporlib/rules.py` `base_clearance`), where KiCad applies it; `per_net.clearance`
  holds KiCad's value.
- `Rules::clearance_of(net)` (model.rs) = `net_rule(net).clearance`. Every engine read of a net's copper clearance goes
  through it (decompose, drawing index and via room, vias.rs, board obstacles, checker, pourcheck, pourplan, draw_phase,
  fixed, witness, planes, stitch, classic obstacle.rs). The old `.max(min_clearance)` on a clearance is gone: it made a
  phantom violation on CUS15 and packed the net at 0.2. `min_clearance` stays in the model for the plugin report and
  the diff-pair gap floor (`check.rs` coupled relief).
- Clearance regions (`clearance_regions`) replace, unfloored (custom rule wins), as before.
- OP-9: `toporlib/diffpair.py` raises the pair gap to the rule's `gap_min` ("raised to rule X minimum gap"); planner
  and checker both read `gap`.

## Invariants and tests

- Engine checker violation set on the fixture model = KiCad's set by net pair; CA, CS clean.
- Copper unchanged on qm / esp / bh26 (no resolved per-net clearance below the minimum); changes only on a board with a
  custom clearance below the minimum.
- `engine/tests/clearance_floor.rs` (checker = the KiCad set; decompose `Conn.clearance` of CA1 = 0.1, TA1 = 0.2);
  `tests/test_kicad_accepts.py` (generator = fixture, kicad-cli DRC = the recorded set, exported model = the engine
  fixture JSON); `tests/test_rules.py` (TA1 0.2, CA1 0.1, DPGAP gap 0.3).
