# Debugging topor

How to look inside a run without KiCad's GUI, and how to turn a user's failed run into something a
developer can reproduce. Every command here was run on the repo at version 0.4.0; run them from the repo
root with the dev venv (`tools/dev-venv.sh`). Boards: only **copies** — snapshots under
`scratch/boards/<board>/<sha12>/` (`.venv/bin/python -m harness.snapshot`) or your own copy; never a file
under `~/work/kicad/projects` (see [CONTRIBUTING.md](../../CONTRIBUTING.md#boards-are-read-only)).

| Tool | Question it answers |
|---|---|
| [`harness.bench`](#benchmark-a-board-harnessbench) | What does topor do with this board end to end (rip, route, DRC, metrics, PNGs)? |
| [`harness.measure`](#board-facts-harnessmeasure) | What is on this board (copper, widths, net classes, rules, original DRC)? |
| [`route_probe`](#engine-only-route_probe) | What does the engine alone do with this model and these options? Where does the time go (`--profile`)? |
| [`gate_diag`](#blocked-or-detouring-connections-gate_diag) | Why is a connection blocked or detouring (`--detour`)? |
| [`harness.progress`](#progress-pngs) | What does the result look like next to the hand routing? |
| [`topor.app --headless`](#headless-runs) | Does the plugin flow (pre-flight, DRC loop, report) work on this board without KiCad? |

## Benchmark a board (`harness.bench`)

```bash
.venv/bin/python -m harness.bench eprom-to-kernal /tmp/topor-bench --router topor --rip all
```

Copies the snapshot, rips the copy's tracks (`--rip all|none|scoped`), exports the model, routes with
topor (`--threads N`), runs `kicad-cli` DRC and prints a ≤ 20-line summary (routed/total, vias, length
outside pads vs hand, detour median / p90 / max, DRC `routing_new` / unconnected). The output directory
keeps `<board>--model.json` (input for the engine tools below), `<board>--metrics.json`, the three DRC
JSONs, `<board>-hand.png` / `-topor.png` / `-compare.png` and `<board>-work/<board>.kicad_pcb` (the routed
copy — open it in KiCad). `--pcb FILE` benchmarks another board file instead of the snapshot.

## Board facts (`harness.measure`)

```bash
.venv/bin/python -m harness.measure --board wiccon-2023
```

≤ 15 lines: source sha256, copper counts and length, widths, net classes, the resolved rules, the original
DRC counts, the wire count. Works on a copy and verifies the source tree is unchanged.

## Engine only (`route_probe`)

```bash
cargo run --release --manifest-path engine/Cargo.toml --example route_probe -- \
    /tmp/topor-bench/eprom-to-kernal--model.json --quiet --profile
```

Runs the engine's `route()` on a model JSON (no Python, no KiCad) and prints routed/total, vias, length,
iterations, `converged` / `timed_out`. Options: `--options '<Options JSON>'` (e.g.
`'{"runs": 1, "seed": 3}'`; the keys are those of `topor_engine.default_options()`),
`--iters N` (iteration cap), `--margin NM`, `--dump out.json` (the result JSON without `runtime_s` /
`threads_used` — diff two dumps to check determinism across thread counts), `--quiet` (no per-connection
lines). **`--profile`** (or `"profile": true` in the options) adds the per-iteration table (search / commit /
metrize / check seconds, searched, re-searched, ripped, overuse) and the search counters (expansions,
candidates, bend queries per run) — the first stop when a board is slow.

## Predicted vs drawn vs KiCad DRC (`harness.predict_vs_drawn`, stage M1 compass)

Every engine result of the topological core carries `compass` (engine `topo/compass.rs`): the plan handed to the
drawing, per violation class (docs/dev/inflated-sketch.md §6.1) its count and its located items (cuts, edge-layers,
via sites, unlayerable crossings, traversals through foreign copper, forced paths; merged into physical bottlenecks, `Compass::bottlenecks`; the two capacity models compared on the
same plan: `model_gap` = cuts over-full by the cut test that no per-edge over-full edge-layer carrying all their wires
touches (inflated-sketch §6.1; with model = "edges" the cut test runs read-only after the drawing, outside the time
limit, `[capacity] compass_cut_check`: off by default, on in `harness.score_runs`),
`edge_overpredict` = the reverse), and per connection the
planned vias, taut length and necked stretches. `toporlib/compass.py` classifies every drawn violation against those
items (first match: via site, unlayerable, foreign copper, over-full, model gap (§6.1 direction), over-full nearby,
forced path, pad exit, pad exit at a planned stub, at a planned neck, per-edge over-predicted, pad exit not predicted,
else drawing loss), joins KiCad's new routing DRC items by place and builds the
table; the plugin writes it to report.md / result.json, `tools/route_board.sh` to `<name>--compass.json` and the
metrics (`compass`, `compass_line`), `harness.score_runs` appends one row per run to `<root>/compass.tsv`.

    .venv/bin/python -m harness.predict_vs_drawn <route_board out dir | score_runs root> [--cuts DIR] [--json OUT]

`--cuts DIR`: a run with `[capacity] model = "edges"` and `--set capacity.cut_report=DIR` gets the model-gap class from
the cut test (`harness.cutclass`). Shopping list 5.10 (pad exits as plan objects) fills the slot
`topo::compass::PlanView::pad_exits` at the compass hand-off in `core.rs` (main passes `None`, so that row reads "not
predicted"): `pad_exit_stub` items = the planned exit stubs (located, not counted; a drawn pad-exit violation next to one
is the drawing leaving the stub), `pad_exit` items = planned exits the plan itself predicts as violating (counted). The
doc of `compass::pad_exit_items` lists what the merge of 5.10 has to add.

## Blocked or detouring connections (`gate_diag`)

```bash
cargo run --release --manifest-path engine/Cargo.toml --example gate_diag -- \
    /tmp/topor-bench/eprom-to-kernal--model.json --iters 5 --detour 19
```

(A) searches every connection on the **empty** graph (static routability, estimated length, expansions,
slowest 8); (B) replays the negotiator for `--iters` iterations; (C) for every connection still blocked,
probes which occupancy (vias, direct paths, everything) stands in its way (`--probes` for more). The
connection ids are the `#N` of part (A). **`--detour ID[,ID…]`** dumps, for those connections, the
slot-search path and the topological ghost crossing by crossing (edge ends, length, capacity, need,
fits / passable) and the path the negotiator committed — the tool for "why does this trace go around"
(compare with the detour ratios in the run report). `--skip-a` skips part (A) on big boards.

## Progress PNGs

```bash
.venv/bin/python -m harness.progress --milestone m4 --task B12 --router topor --board wiccon-2023
```

Writes `docs/benchmarks/progress/<YYYY-MM-DD>-m4-<task>-<board>.png`: hand routing left, topor right, both
copper layers, caption with routed/total, vias, DRC, `router_s`, the detour line and the pcb sha12.
Rendered after every task that changes routing results (committed with `git add -f`); never use a test
pattern as a result. `--pcb FILE` renders another board, `--threads N`.

## Headless runs

The plugin flow without KiCad and without a window: `FakeBoard` (a `.kicad_pcb` file instead of the IPC
API) and `ScriptedUi` (answers the dialogs). Pre-flight, the `kicad-cli` DRC loop, the report folder and the
exit code are the real ones.

```bash
TOPOR_REPORT_ROOT=/tmp/topor-reports PYTHONPATH=.:plugin \
    .venv/bin/python -m topor.app --headless <copy>/board.kicad_pcb --model <copy>/model.json [--accept]
```

- `--model` is a BoardModel JSON (from `harness.bench`, or exported as in the next section);
- `--accept` answers the preview with Accept (default Reject); the board **file** is never written —
  `FakeBoard` applies the commit to its in-memory text only;
- `--selection '{"footprints": ["U1", "U2"]}'` simulates a KiCad selection (also `pads` `[["U1","3"]]`,
  `tracks`, `vias` (uuids), `area` `[[x_nm, y_nm], …]`);
- `topor.toml` beside the board is used if present (e.g. `[run] existing_copper = "rip"` for a routed board),
  else the defaults — no `topor.toml` is created;
- prints `topor: <status> routed <n>/<total> report <dir>`; exit code 0 / 1 / 2 as in
  [troubleshoot.md](../user/troubleshoot.md#exit-codes);
- the preview PNG needs a `wx.App`, so headless runs log `preview failed: preview.render needs a wx.App`
  in `log.txt` and add a `PREVIEW_FAILED` warning — expected; the DRC numbers are unaffected.

Net classes come from the model's own `rules`; `topor.app --headless` reports only the *Default* class to the
rule resolver and the priorities. `tools/route_board.sh` passes KiCad's net classes of the board (read with
pcbnew, `harness.route_board.board_netclasses`), as the plugin reads them over IPC, so its priorities match a
plugin run.

## The plan of the drawn row (`plan.json.gz`, `[output] plan_report`)

A plugin run (and every `route_board` run, which uses the plugin flow) writes `plan.json.gz` into its report
folder: the plan the topological core handed to the drawing of the row it drew (`RouteResult::plan`,
`engine/src/topo/plandump.rs`, format `topor-plan` v1, documented in `toporlib/plandump.py`). It is built
after the compass of the same round, so it is exactly the plan of the result handed back, also with
`[optimize] runs` > 1, table restarts and a wall-clock stop that cannot be replayed; `result.json` keeps only
`plan_file` (file, row line, bytes). Contents, in KiCad mm: `row` (variant-table label and roles, round,
the drawing run's seed, loop), signal `layers`, the compass's `predicted` counts, per connection (`conns`)
planned vias, taut length, necks and predicted items by class, and per wire: net / net_name / conn, width and
clearance, taut points, the layering's stretches and events, `layers_now` (layer bit mask per triangle
traversal), passes (triangulation edge, its ends, `pos` = place in the edge's order across all layers =
the homotopy and crossing order, room per layer, need, wires on the edge), crossings in order along the wire
(`k`, the other wire, `layers` / `other_layers` at the crossing) and planned vias (`iv` interval, traversal
`k`, place `at`, `site` by the build's own test, `deficit` = static room missing for the disc).

```
python3 -m toporlib.plandump <report folder | plan.json.gz> [--conn ID ...] [--net NAME ...]
```

prints the row and one block per wire; in Python `toporlib.plandump.load(dir)` gives the dict. To tell a
plan error from a drawing error, compare it with the drawn copper (`result.json` `route.violations`,
`route.connections`) or with a `TOPO_DUMP` of a headless rerun. Size: qmtech about 2.3 MB of JSON, a few
hundred kB gzipped. Building it is measurement only (well under a second on qmtech, counted as router
time) and changes no copper (`engine/tests/topo_plan_report.rs`). The environment variable
`TOPO_PLANDUMP=<file>` (route-board.md) writes the same per-wire fields for every drawn round, before the
unlayerable drops.

## Reproducing a plugin run

A plugin run leaves `log.txt`, `result.json`, `report.md`, `drc.json` and `plan.json.gz` (the plan of the
drawn row, [above](#the-plan-of-the-drawn-row-planjsongz-output-plan_report)) in its report folder. The board
copy topor routed (the `save_as` copy in a temporary folder) is deleted when the run ends, so the board
has to come from the user:

1. In KiCad, **File → Save** the board, then copy the whole project folder (`.kicad_pcb`, `.kicad_pro`,
   `.kicad_dru`, `topor.toml`) somewhere else — this is the state topor saw, except for edits made
   after the run.
2. Read the settings of the run from `report.md` (*Settings*: non-default keys, accepted findings) and
   `result.json` (`findings` with code / message / items, `status`, `stop_reason`, `rounds`, `route`); put
   the same values in the copy's `topor.toml` (the options chosen in the dialog are listed in `log.txt`,
   line `decision: overrides {...}`).
3. Export a model of the copy with the harness (pcbnew, dev venv only) — this script works on a further
   copy and writes `model.json` next to it:

   ```python
   # PYTHONPATH=. .venv/bin/python mkmodel.py <copy>/board.kicad_pcb /tmp/repro
   import json, sys
   from pathlib import Path
   from harness.copy import copy_project
   from harness.model import export_model, load_board
   from harness.rip import record_widths
   from harness.rules import resolve_rules
   src, work = Path(sys.argv[1]), Path(sys.argv[2])
   cp = copy_project(src, work)
   b = load_board(cp)
   dru = cp.dru.read_text() if cp.dru else None
   rules = resolve_rules(b, dru_text=dru, widths_before=record_widths(b))
   (work / "model.json").write_text(json.dumps(export_model(b, rules, name=cp.pcb.stem, dru_text=dru)))
   ```

4. Copy `topor.toml` into `/tmp/repro/` and run the [headless](#headless-runs) command on
   `/tmp/repro/board.kicad_pcb` with `--model /tmp/repro/model.json`. Compare `result.json` and `log.txt`
   (connections, DRC rounds, routed/total) with the user's.
5. For engine-level questions run [`route_probe`](#engine-only-route_probe) /
   [`gate_diag`](#blocked-or-detouring-connections-gate_diag) on the same `model.json` (the model holds the
   pre-rip copper; with `existing_copper = "rip"` use the model of
   `.venv/bin/python -m harness.bench myboard /tmp/repro-bench --router topor --rip all --pcb /tmp/repro/board.kicad_pcb`
   instead — exported after the rip; with `--pcb` the board name is a free label).

The IPC model and the harness model of the same board are compared by `tests/plugin/test_ipc_parity.py`
(live, see [gui-test-checklist.md](../user/gui-test-checklist.md#ipc-parity)); differences between a plugin
run and its headless reproduction that go beyond the approximations listed in
[operate.md](../user/operate.md#limitations) are bugs.

## The engine input of a plugin run (`TOPOR_DUMP_ENGINE_INPUT`)

Start KiCad (or `tools/route_board.sh`, or `tools/gui_e2e.sh`) with `TOPOR_DUMP_ENGINE_INPUT=<dir>` in its
environment: every engine call of the run flow writes the exact engine input, `<dir>/model-N.json` and
`<dir>/options-N.json` (N = DRC-loop round), and `log.txt` names the files. Two dumps of the same board (live plugin
and headless harness) are compared field by field by net name; a difference beyond the conservative approximations
of [operate.md](../user/operate.md#limitations) is a bug (K1 found three this way: zone connection codes off by
one, thick copper arcs as dozens of overlapping rings, custom pad arcs flattened inward). The engine alone on a dump:

```bash
PYTHONPATH=<engine site> python3 -c "import topor_engine; print(topor_engine.route(open('model-1.json').read(), open('options-1.json').read())[:200])"
```

## The engine's reading of a board (fail-fast probe, `TOPOR_CDT_NODING`)

Right after the board is read the plugin calls `topor_engine.probe_board(model, options)`
(`engine/src/topo/core.rs` `probe`): the projection a route builds first (one constrained Delaunay
triangulation of every obstacle of all layers), without routing. `log.txt` has the line
`engine probe: ok, <s> s, triangulation <path>`; a failed probe is the `ENGINE_BOARD_UNREADABLE` error and its
`places` name the constraint the triangulation failed on and the nearest copper (owner, layer, net, uuid, KiCad
mm). On a dump:

```bash
cargo run --release --manifest-path engine/Cargo.toml --example probe -- model-1.json --options options-1.json
```

The triangulation (`engine/src/cdt.rs` `Cdt::build_reported`) tries spade's own constraint splitting first; when
spade panics on near-degenerate crossings it nodes the constraints itself (`engine/src/noding.rs`: snap rounding
on a 1 nm grid, exact predicates) and inserts them without crossings; the old reversed-order and 128 nm snap
retries are the last fallback. The path taken and any constraint left out are report lines (`projection: …`).
`TOPOR_CDT_NODING=always` takes the noded path on every board (A/B checks), `TOPOR_CDT_NODING=never` skips it
(the behaviour before it: e.g. to see the fail-fast dialog on `engine/tests/fixtures/bh-nfc-coil-ae1.json`).

## A board routed elsewhere, judged like the harness (`harness.board_metrics`)

```bash
PYTHONPATH=.:plugin .venv/bin/python -m harness.board_metrics <routed.kicad_pcb> --input <stripped input> \
    --hand <hand copy> [--report-dir <topor report folder>] [--out m.json] [--png compare.png]
```

The numbers of `tools/route_board.sh` (unconnected, routing_new, vias; routed/total from the run's `result.json`)
for a board saved by the live plugin, and the hand-vs-result PNG with the open ratsnest in blue.

## KiCad's Cleanup Tracks & Vias replayed (`harness.cleanup_check`)

```bash
.venv/bin/python -m harness.cleanup_check <routed.kicad_pcb> [--only-new <input.kicad_pcb>] [--refill] \
    [--json out.json] [--list N] [--no-per-option]
```

topor's copper must survive KiCad's **Edit → Cleanup Tracks & Vias** with every option on
([operate.md](../user/operate.md#topors-copper-survives-cleanup-tracks--vias)). KiCad's cleaner
(`TRACKS_CLEANER`, `pcbnew/tracks_cleaner.cpp`) is not in its Python API, so this module replays
`TRACKS_CLEANER::CleanupBoard` step by step on an in-memory copy with KiCad's own connectivity and geometry calls:
redundant vias, null and duplicate segments, `mergeCollinearSegments` (including its bounding-box merge rule),
`removeShortingTrackSegments`, `deleteTracksInPads`, then `deleteDanglingTracks` with
`CONNECTIVITY_DATA::TestTrackEndpointDangling` until nothing dangles, applying each change as KiCad does so
cascades count. Every item it would remove or change is one **cleanup-unstable item** (0 is the target); each
names its rule and KiCad function. It also runs every dialog option alone (`per_option`), which separates root
causes from the cascade of the full run. Without `--refill` the zones are judged with the fill stored in the file
(the dialog's default); `--only-new` counts only copper whose uuid is not in the input (topor's).

Checked against the real dialog on qmtech (the plugin's own run, KiCad on Xephyr): the replay's counts per option
match the dialog's within 2 of 105 to 622 items. `tools/route_board.sh` runs it on every routed copy (metrics
`cleanup_unstable`, `cleanup_by_rule`, `cleanup_per_option`, `<name>--cleanup.json`) and `harness.scorecard` shows
the column "cleanup-unstable items". The engine side is `engine/src/topo/tidy.rs` (`[output] cleanup_safe`), the
plugin side `run.commit_fills` (the zones get the fills of the refilled routed copy in the Accept commit); the
mechanism fixtures `fx_cleanup_*` (`tests/test_mechfix.py`) route each class as drawn and with the defaults.

## Pour stitching replayed (`tools/stitch_replay_dump.py`, `examples/stitch_replay`)

Replays the stitching stage (cut-off pieces, pad stubs, dog-bones, region vias) on a finished run's routed copper in
seconds, without routing again (pad-pour-via):

    PYTHONPATH=.:plugin ../slot.sh .venv/bin/python -m tools.stitch_replay_dump <run>/<board>/s0 <dump>   # absolute paths
    ../../slot.sh cargo run --release --example stitch_replay -- <dump> [--pads REF.NUM,...] [--cuts] [--save items.json] [--opt NAME=JSON]

The dump holds the model of the run's ripped copy, the run's non-default options, the routed copper minus the
stitching items its notes name (nets mapped by name: pcbnew's net codes differ from the model's) and the routed pad
ends. `--pads` prints each pad's pour-reach verdict, `--cuts` every pad of every cut piece, `--save` the routed plus
stitching copper (items.json format) to refill in KiCad and compare (KiCad is the spec: compare per pad against
KiCad's connectivity after the refill, not against "fill touches the pad"). `--opt stitch_dogbone=false` gives the
A-only arm. Approximate: tracks the rip removed and the router re-drew unchanged are missing from the dump world.

## Is the copper still the same? (`tools/copper_guard.sh`)

```bash
tools/copper_guard.sh <base-rev> <tip-rev> [qm] [esp] [--threads N] [--fresh]
```

For a refactor that must not move copper: builds the engine of both commits (cached), routes qmtech and the
esp-rust-board once each at det seed 0 (`optimize.rounds=1`, `runs=1`, local slot, 6 threads), and prints
`equal` or `DIFFERS` per board (hash over tracks, arcs, vias plus the run's input board files). Exit 0 only when
all are equal. It refuses to run when any `TOPO_*` variable is set (debug switches can change copper). Hashes
are cached per commit in `scratch/agent-wt/copper-guard-cache/hashes.tsv`, so a base is routed once.
The commits must be committed (it builds from `git archive`). Threads do not change the hash (checked 4 vs 6);
`--fresh` re-routes the tip instead of reading its cache. Also `engine/tests/copper_pin.rs`: three small synthetic
boards (vias, a 4-pad net, a neck) with pinned hashes at 4 and 6 threads; an intended copper change re-pins them
(`COPPER_PIN_PRINT=1 cargo test --release --test copper_pin -- --nocapture`).

## Live GUI test (`tools/gui_e2e.sh`)

Drives the real plugin in a real KiCad 10 on Xephyr with a separate KiCad home and checks every step; see
[gui-test-checklist.md](../user/gui-test-checklist.md#automated-run).

## Engine debug switches (`TOPO_*`, `engine/src/dbg.rs`)

Every environment variable the engine reads is in one table, `SWITCHES` in `engine/src/dbg.rs`, read once per
process (a test keeps this list, the table and the call sites in step). A switch that changes the run or its
scheduling and is set adds a warning line (`debug switch X=v is set: ...`) and an entry in result.json
`debug_switches`, so such a run is never taken for a default one; `tools/copper_guard.sh` refuses to run with
any of them set. The print switches write to stderr (or the named file) only; the copper stays the same (those
marked "costs time" add checks or measurements). A run started from KiCad inherits the switches of KiCad's
environment. The finished A/B arms (`TOPO_FD45_OFF` / `TOPO_FD45_ON`, `TOPOR_FUSE_NO_FEET`, `TOPO_NOREDUCE`,
`TOPO_PX_TERMS`, `TOPO_CUT_FULL`, `TOPO_CAPVIA`, `TOPO_NOCAP`, `TOPO_NOSCACHE`) were removed on 2026-12-03 and do
nothing; `TOPO_TW3_DRAWONLY` became the test option `draw_test_drawonly`.

| variable | kind | what it does |
|---|---|---|
| `TOPOR_CDT_NODING` | changes the run | `always`: every board takes the noded CDT path; `never`: the noded path is skipped (the behaviour before robust-cdt), so a degenerate board fails fast |
| `TOPO_PAR_REVERSE` | scheduling only | the drawing's first lane units start late (as `Options::draw_test_reverse`): a determinism check |
| `TOPO_CREW_SPIN` | scheduling only | a number: how often a parallel lane spins before it sleeps on the condvar (0 = at once) |
| `TOPO_PROF` | print / dump | adds the `profile` member (the run's counters, topo/prof.rs) to the result JSON |
| `P2_PROF` | print / dump | prints the initial routing's (P2) time per step |
| `R0_DEBUG` | print / dump | prints the R0 witness's crossings that are neither near nor touching |
| `TOPO_A3DBG` | print / dump | prints the ERBS realisation's A3 band decisions |
| `TOPO_ABSORBDBG` | print / dump | prints the draw-absorb decisions (pad ends, joint check, forced runs) |
| `TOPO_BANDDBG` | print / dump | prints a drawn run's crossings of P2 bands |
| `TOPO_D0DBG` | print / dump | prints the D0 drawing witness per wire |
| `TOPO_D1DBG` | print / dump | prints the D1 drawing witness |
| `TOPO_DEBUG` | print / dump | prints the exact fixes (local path, exact_fix_wp) and the forced draw |
| `TOPO_DIAG` | print / dump | a file path: writes the drawing diagnosis of the picked variant there |
| `TOPO_DIAG_DEEP` | print / dump | prints a deeper diagnosis of failed runs (runs one extra exact fix each: costs time) |
| `TOPO_DPDBG` | print / dump | prints the differential-pair decisions |
| `TOPO_DUMP` | print / dump | a file path: writes the planned topology and drawn runs there (section 'The plan of the drawn row') |
| `TOPO_ERBS_DEBUG` | print / dump | prints the ERBS decisions of the drawing per run |
| `TOPO_ERBS_DUMP` | print / dump | a folder: writes the ERBS bands (erbs-<layer>.json) and realisations (realise-L<n>.json) there (harness/erbs_accept.py) |
| `TOPO_ERBS_SLEEVE` | print / dump | prints the ERBS sleeves; `bad`: also re-runs a stretch much longer than its band for the print (costs time) |
| `TOPO_ERBS_TIME` | print / dump | prints the ERBS timings |
| `TOPO_EXITDBG` | print / dump | prints the pad-exit decisions of the board build |
| `TOPO_FORCEDBG` | print / dump | prints the forced (never drop) drawing's candidates |
| `TOPO_FORCED_CHECK` | print / dump | prices every forced candidate and prints it (costs time) |
| `TOPO_FREEDBG` | print / dump | prints the free-angle fallbacks of the octilinear drawing |
| `TOPO_FUSEDBG` | print / dump | prints the branch fuse and the pour stitching decisions |
| `TOPO_JREL` | print / dump | prints the junction relocation |
| `TOPO_KEPTDBG` | print / dump | prints the kept (existing) copper the board build takes over |
| `TOPO_LANEDBG` | print / dump | prints the lane walls of the octilinear DP |
| `TOPO_LOCALCHECK` | print / dump | checks the TopoR loop's local judge against a full one and counts the faults in the loop line (costs time) |
| `TOPO_LOOPDBG` | print / dump | prints the TopoR loop per cycle (engine/tests/loopdbg_copper.rs: the copper stays the same) |
| `TOPO_NECKDBG` | print / dump | prints the neck decisions (exit test, refit, neck zones) |
| `TOPO_OCTIDBG` | print / dump | prints the octilinear drawing per run |
| `TOPO_OCTINODES` | print / dump | wire ids `<w>[,<w>...]`: dumps the octilinear DP's nodes, chain and gates of these wires |
| `TOPO_OCTIPROBE` | print / dump | prints probes of the octilinear DP |
| `TOPO_OCTIWHYF` | print / dump | prints why the octilinear DP failed |
| `TOPO_PADSNAPDBG` | print / dump | prints the tidy's pad snaps |
| `TOPO_PAIRVIADBG` | print / dump | prints the via-pair decisions of the drawing |
| `TOPO_PATDBG` | print / dump | prints the TopoR loop's pattern moves |
| `TOPO_PLANDUMP` | print / dump | a file path: writes the plan handed to the drawing there (section 'The plan of the drawn row') |
| `TOPO_POOL_PROBE` | print / dump | prints the thread-pool sizes the route's parallel units ran on |
| `TOPO_POURDUMP` | print / dump | a file path: writes the pour stitching's areas there |
| `TOPO_RADII` | print / dump | computes and prints the ERBS radii per layer (costs time) |
| `TOPO_REDUCEDBG` | print / dump | prints the via reduction |
| `TOPO_REFINE_TRACE` | print / dump | a folder: writes the layer refinement's trace there (topo/rtrace.rs) |
| `TOPO_RUNPROV` | print / dump | prints the provenance of each drawn run |
| `TOPO_STRDBG` | print / dump | prints the straightening |
| `TOPO_T3DBG` | print / dump | prints the T3 terminal decisions |
| `TOPO_TAUTDBG` | print / dump | wire ids `<w>[,<w>...]`: prints the taut paths of these wires |
| `TOPO_TEEDBG` | print / dump | prints the tee (junction) layer decisions |
| `TOPO_TEST_DUMP` | print / dump | a folder: tests of topo/radii.rs write their pictures there |
| `TOPO_TIMES` | print / dump | prints timings of the route's steps |
| `TOPO_TIPDBG` | print / dump | prints the pad-tip anchors |
| `TOPO_TREEDBG` | print / dump | prints the net-tree decisions |
| `TOPO_UNLDBG` | print / dump | prints the unlayerable crossings of the layer assignment |
| `TOPO_VIACHECK` | print / dump | checks the via intervals of the layer refinement and counts the faults (costs time) |
| `TOPO_VIADBG` | print / dump | prints the via-site search (also computes the via reach where its price is 0: costs time) |
| `TOPO_VIAFINAL` | print / dump | prints the final via placement |
| `TOPO_VIAPLANDBG` | print / dump | prints the planned-room price of each via site |
| `TOPO_VIAREJAT` | print / dump | points `x,y;x,y` (KiCad mm), with TOPO_VIADBG: every test of the via sites within 0.06 mm of them |
| `TOPO_VIAREL` | print / dump | prints the via relocation |
| `TOPO_VIASIDE` | print / dump | with TOPO_VIADBG: prints the side test of the planned via site |
| `TOPO_XRDBG` | print / dump | prints the crossing-rules passes |

## Filing a bug

Include:

- what you did and what you expected (one or two sentences);
- the **Copy details** text of the error dialog (code, message, fix, items, log path, versions of engine,
  plugin, kipy, KiCad), or the versions from `report.md` §Versions;
- from the report folder: `log.txt`, `result.json`, `report.md`, `drc.json`, `preview.png`, `plan.json.gz`;
- the last entry of `~/.cache/kicad/10.0/topor/topor-crash.log` if the process crashed;
- the board: a copy of the project folder saved as in [Reproducing a plugin run](#reproducing-a-plugin-run),
  step 1 (only if you may share it), and its `topor.toml`;
- `kicad-cli version` and `uname -a`.

The board on disk is never changed by a crash: topor writes only on Accept, as one KiCad commit.
