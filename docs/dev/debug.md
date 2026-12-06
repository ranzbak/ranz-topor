# Debugging topor

How to route a board without KiCad's GUI, look inside a run, profile it, and turn a user's failed run into
something a developer can reproduce. Run every command from the repo root with the dev venv
(`tools/dev-venv.sh`). Boards: only **copies**: snapshots under `scratch/boards/<board>/<sha12>/`
(`.venv/bin/python -m harness.snapshot`) or your own copy; never a file under `~/work/kicad/projects` (see
[CONTRIBUTING.md](../../CONTRIBUTING.md#boards-are-read-only)). `<board>` below is a `harness.paths.BENCH_BOARDS`
key or a `.kicad_pcb` path (only read, never written).

| Tool | Question it answers |
|---|---|
| [`tools/route_board.sh`](#routing-a-board-headless-toolsroute_boardsh) | What does the plugin flow do with this board (strip, route, DRC, metrics, PNG)? |
| [`harness.validity`](#is-the-run-valid-harnessvalidity) | Did the router work to the rules the expected answer assumes? |
| [`topor.app --headless`](#headless-runs) | Does the plugin flow (pre-flight, DRC loop, report) work on this board without KiCad? |
| [`harness.bench`](#benchmark-a-board-harnessbench), [`harness.measure`](#board-facts-harnessmeasure) | Rip and route a snapshot; what is on this board? |
| [`topo_route`, `probe`](#engine-only-topo_route-probe) | What does the engine alone do with this model and these options? |
| [`tools/prof_run.sh`](#profiling-a-run-toolsprof_runsh) | Where does the time go? |
| [`harness.predict_vs_drawn`](#predicted-vs-drawn-vs-kicad-drc-harnesspredict_vs_drawn), [`plan.json.gz`](#the-plan-of-the-drawn-row-planjsongz) | Is a fault in the plan or in the drawing? |
| [`harness/copper_check.py`](#reading-copper-as-numbers-harnesscopper_checkpy) | What is wrong with this routed copper, as numbers? |
| [`harness.cleanup_check`](#kicads-cleanup-tracks--vias-replayed-harnesscleanup_check) | Does the copper survive KiCad's Cleanup Tracks & Vias? |
| [`tools/copper_guard.sh`](#is-the-copper-still-the-same-toolscopper_guardsh) | Did a refactor move copper? |
| [`harness.progress`](#progress-pngs) | What does the result look like next to the hand routing? |
| [`TOPO_*` switches](#engine-debug-switches-topo_-enginesrcdbgrs) | Which decision did the engine take, and why? |

## Routing a board headless (`tools/route_board.sh`)

    tools/route_board.sh <board> <out_dir> [--timeout S] [--clock wall|cpu] [--set section.key=value ...] \
        [--whole-project] [--no-png] [--name N] [--keep-copper] [--declared-layers] [--expected expected.json]

1. Copies the project twice into `<out_dir>`: `<name>-hand/` (untouched reference) and `<name>-input/` (tracks, vias
   and teardrop zones removed; zones and planes kept). `harness/strip.py` does this and can be run alone:
   `.venv/bin/python -m harness.strip <board> <out_dir>`. The source tree is hashed before and after.
2. Builds the engine model of the stripped copy (layer roles as the plugin resolves them from the KiCad layer types;
   `[layers]` of `topor.toml` is not read) and runs `topor.run.run` (the plugin's run flow) on a `FakeBoard` that
   accepts the result. Net classes are read with pcbnew (`harness.route_board.board_netclasses`), as the plugin reads
   them over IPC, so priorities match a plugin run.
3. Writes `<name>-topor/` (routed copy), `<name>--metrics.json`, `<name>-compare.png` (hand left, topor right),
   `<name>--validity.json`, `<name>--compass.json`, `<name>--cleanup.json` and the plugin's report folder.

Environment: `TOPOR_VENV` (venv with pcbnew and `topor_engine`, default `<repo>/.venv`), `TOPOR_ENGINE_SITE=<dir>`
(a `topor_engine` installed with `pip install --target <dir>` that wins over the venv's), `TOPOR_HAND_LABEL` (caption
of the left PNG panel), `TOPOR_TREE` (the code tree providing `plugin/`, `harness/`, `toporlib/`).

Metrics come from `kicad-cli pcb drc --refill-zones` on the routed copy: unconnected items, `routing_new`
(routing-type violations the stripped input does not already have), vias; plus the run's routed/total, the detour
ratios, warnings and the runtime.

Detour (`toporlib.detour.detour_stats`): per connection, routed length / ghost length (`median`, `p90`, `max`,
`count_gt_1_5`, `top10`); beside it `trees`: per net with two or more pad-to-pad connections, the drawn tree length
over the Euclidean MST of its pads (Du & Hwang 1990: a Steiner tree is at least sqrt(3)/2 of the MST). Nets with an
unrouted connection get no tree row. Read both: the per-connection ratio over-states a branch that ends at another pad
of its net (wiccon GPIO0 4.53 per connection, tree 1.68), the tree ratio hides a single wandering branch (qmtech JS2_5
5.69 per connection, tree 2.79).

`tools/classic_reference.sh <out_dir> [--timeout S] [board ...]` builds the classic router (main @ 64b3979,
`CLASSIC_COMMIT`) in a temporary worktree, runs it on the gate boards with `route_board.sh` (`TOPOR_TREE`), writes
`classic-reference.{md,json}` and removes the worktree. The two USB crops are engine models without a `.kicad_pcb`, so
they run engine-only (no KiCad DRC).

## Is the run valid? (`harness.validity`)

A pattern or board run can only judge the router when the router worked to exactly the rules the expected answer was
built for (user 2026-11-12: "the test needs to be valid in order to be able to judge the algorithm"). Every
`route_board.sh` run starts its summary with a `VALIDITY:` line and writes `<name>--validity.json`: the rules of the
model the engine received (board minimums, rule fallbacks, per-net width / clearance / via sizes, clearance regions of
custom rules, `[search] margin_um`) against

- the pattern's `expected.json` `rules_assumed` (schema in the `harness/validity.py` docstring; also checked against
  the board files, so a declaration the `.kicad_pro` / `.kicad_dru` do not carry is caught), or
- without one, the board's own files resolved with `[rules] fab_profile = "board"` (the default).

A rule fallback (a field the board files lack, `toporlib.rules.RULE_FALLBACK`) is a note when it equals the value
KiCad's DRC uses for the missing key, and INVALID when it is stricter. A pattern's hand copy must use only what the
router may place (via sizes, track widths at or above its floor). Custom-rule parts topor cannot model make the run
INVALID unless the declaration lists them in `not_needed`. INVALID = the run's faults are not router faults; metrics
carry `valid` / `validity`, the scorecard lists invalid runs under its table. Route patterns with the options their
`rules_assumed` declares (e.g. `--set vias.size='"board_min"'`). Check without routing:

    PYTHONPATH=$PWD:$PWD/plugin .venv/bin/python -m harness.validity audit <pattern dir>... [--md]
    PYTHONPATH=$PWD:$PWD/plugin .venv/bin/python -m harness.validity show <route_board out dir>

## Headless runs

The plugin flow without KiCad and without a window: `FakeBoard` (a `.kicad_pcb` file instead of the IPC API) and
`ScriptedUi` (answers the dialogs). Pre-flight, the `kicad-cli` DRC loop, the report folder and the exit code are the
real ones.

```bash
TOPOR_REPORT_ROOT=/tmp/topor-reports PYTHONPATH=.:plugin \
    .venv/bin/python -m topor.app --headless <copy>/board.kicad_pcb --model <copy>/model.json [--accept]
```

- `--model` is a BoardModel JSON (from `harness.bench`, or exported as in [Reproducing a plugin run](#reproducing-a-plugin-run));
- `--accept` answers the preview with Accept (default Reject); the board **file** is never written:
  `FakeBoard` applies the commit to its in-memory text only;
- `--selection '{"footprints": ["U1", "U2"]}'` simulates a KiCad selection (also `pads` `[["U1","3"]]`,
  `tracks`, `vias` (uuids), `area` `[[x_nm, y_nm], …]`);
- `topor.toml` beside the board is used if present (e.g. `[run] existing_copper = "rip"` for a routed board),
  else the defaults; no `topor.toml` is created;
- prints `topor: <status> routed <n>/<total> report <dir>`; exit code 0 / 1 / 2 as in
  [troubleshoot.md](../user/troubleshoot.md#exit-codes);
- the preview PNG needs a `wx.App`, so headless runs log `preview failed: preview.render needs a wx.App`
  and add a `PREVIEW_FAILED` warning; the DRC numbers are unaffected.

Net classes come from the model's own `rules`: `topor.app --headless` reports only the *Default* class to the rule
resolver and the priorities. `route_board.sh` passes the board's KiCad net classes, so prefer it to match a plugin run.

## Benchmark a board (`harness.bench`)

```bash
.venv/bin/python -m harness.bench eprom-to-kernal /tmp/topor-bench --router topor --rip all
```

Copies the snapshot, rips the copy's tracks (`--rip all|none|scoped`), exports the model, routes with topor
(`--threads N`), runs `kicad-cli` DRC and prints a short summary (routed/total, vias, length vs hand, detour, DRC).
The output directory keeps `<board>--model.json` (input for the engine tools below), `<board>--metrics.json`, the DRC
JSONs, the hand / topor / compare PNGs and `<board>-work/<board>.kicad_pcb` (the routed copy). `--pcb FILE`
benchmarks another board file (the board name is then a free label).

## Board facts (`harness.measure`)

```bash
.venv/bin/python -m harness.measure --board wiccon-2023
```

About 15 lines: source sha256, copper counts and length, widths, net classes, the resolved rules, the original DRC
counts, the wire count. Works on a copy and verifies the source tree is unchanged.

## Engine only (`topo_route`, `probe`)

```bash
cargo run --release --manifest-path engine/Cargo.toml --example topo_route -- <model.json> \
    [--options options.json] [--out result.json] [--timeout S] [--plane-signals costly|forbidden] \
    [--opt NAME=JSON ...] [--factor NAME=WEIGHT ...] [--prof prof.json]
```

Runs the engine's `route()` on a model JSON (from `harness.g0 export <board> <out_dir>`, `harness.bench` or
[`TOPOR_DUMP_ENGINE_INPUT`](#the-engine-input-of-a-plugin-run-topor_dump_engine_input)); no Python, no KiCad. Prints
routed / failed / vias / runtime and stop reason, the failure reasons grouped, and the detour ratios. `--options`
takes the options file of an engine-input dump; `--opt` sets any engine option (`--opt moves=false`); `--out` writes
the `RouteResult` JSON. `python3 tools/samelayer.py result.json` is an independent count of different-net crossings
on one layer.

The plugin's fail-fast probe on a model: `cargo run --release --example probe -- model.json [--options options.json]`
(next section).

## The engine's reading of a board (fail-fast probe)

Right after the board is read the plugin calls `topor_engine.probe_board(model, options)` (`topo::core::probe`): the
projection a route builds first (one constrained Delaunay triangulation of every obstacle of all layers), without
routing. `log.txt` has `engine probe: ok, <s> s, triangulation <path>`; a failed probe is the
`ENGINE_BOARD_UNREADABLE` error, its `places` name the constraint the triangulation failed on and the nearest copper
(owner, layer, net, uuid, KiCad mm).

The triangulation (`engine/src/cdt.rs` `Cdt::build_reported`) tries spade's own constraint splitting first; when
spade panics on near-degenerate crossings it nodes the constraints itself (`engine/src/noding.rs`: snap rounding on a
1 nm grid, exact predicates); the reversed-order and 128 nm snap retries are the last fallback. The path taken and any
constraint left out are report lines (`projection: …`). `TOPOR_CDT_NODING=always|never` forces or skips the noded path
(`never` shows the fail-fast dialog on `engine/tests/fixtures/bh-nfc-coil-ae1.json`).

## Progress PNGs

```bash
.venv/bin/python -m harness.progress --milestone m4 --task B12 --board wiccon-2023
```

Writes `docs/benchmarks/progress/<YYYY-MM-DD>-m4-<task>-<board>.png`: hand routing left, topor right, both copper
layers, caption with routed/total, vias, DRC, `router_s`, the detour line and the pcb sha12. Rendered after every
task that changes routing results (committed with `git add -f`); never use a test pattern as a result. `--pcb FILE`
renders another board, `--threads N`, `--options JSON`.

## Profiling a run (`tools/prof_run.sh`)

    tools/prof_run.sh <board> [out_dir] [--flame] [route_board options]
    # e.g.  tools/prof_run.sh esp-rust-board /tmp/prof-esp --timeout 600

One command gives the per-stage time table, the loop split, cycles and re-lays per 600 s of loop time and (optional)
flame graphs. The engine counters are off unless `TOPO_PROF` is set, so a normal run pays one relaxed load per hook
site.

- The run is `route_board.sh` with `TOPO_PROF=1`, `optimize.rounds=1`, `optimize.runs=1`, `--no-png`. The stage
  windows are a wall-clock partition of one run, so `optimize.runs > 1` is not supported. Default out_dir:
  `scratch/prof/<board>`.
- Output: `prof.md` (the table), `prof.json` (a sidecar `"metrics"` object `{"<board> s0": {...}}`),
  `run/<board>--metrics.json` (everything, incl. `profile`), and with `--flame` `flame-stages.svg` (root frame =
  stage), `flame-run.svg`, `flame-loop.svg`.
- Only the table from an existing run: `python3 tools/prof_table.py <run dir | X--metrics.json | result.json>`.
- Any plugin run with `TOPO_PROF=1` writes the profile too: `result.json` key `profile` (engine counters plus
  `python.{before_s, job_s, after_s, total_s}`). Without Python: `topo_route ... --prof prof.json` with `TOPO_PROF=1`.

Timing numbers that decide something come from an exclusive VM, one board at a time; locally the tool is a smoke test.

**Reading the table.** Rows partition the run's wall time: python before the engine, the engine stages (plane stubs,
projection, P2-P4, TopoR loop, via/branch relocation, drawing, tail), the engine job's own overhead, python after the
engine; the shares sum to 100 % (`sum of the rows`). "of it" rows are parts of the row above: the loop split (judge,
only with `[optimize] loop_judge = "global"`; the default local judge counts inside search; search, layering,
crossing, pair, cycle setup, other) and the python split from `log.txt` (baseline DRC, DRC after, refill, commit). The
loop's counter keys (`rr_viol_after`, `assign_with`, `refine`, `search_tree`, ...) are inclusive and summed over all
threads: they overlap and can exceed the wall time. The profile JSON also holds `notes` (e.g. `point_free_memo`).

**Flame graphs.** `--flame` needs `perf`, `rustfilt` and `inferno` (`cargo install inferno --locked`) on PATH and an
engine built with frame pointers and debug info:

    CARGO_PROFILE_RELEASE_DEBUG=true RUSTFLAGS="-C force-frame-pointers=yes" \
      maturin build --release --manifest-path engine/Cargo.toml --features python
    pip install --no-deps --target <site> <wheel>; export TOPOR_ENGINE_SITE=<site>

(`echo -1 | sudo tee /proc/sys/kernel/perf_event_paranoid` on a VM.) Samples are mapped to stages by the
CLOCK_MONOTONIC stamps of the stage windows (`perf record -k mono`). perf's `period` is not nanoseconds on the VMs: the
tool counts samples (CPU s = samples / 499).

**Adding a counter.** `engine/src/topo/prof.rs` is the only module. A timed key: add a variant to `K` and its name to
`NAMES` (same order), then `let _pg = super::prof::g(super::prof::K::MyKey);` at the top of the function. A stage mark
ends the window its label names (`prof::mark("label")`; label to stage = `stage_of`, unit-tested). Keep call sites one
line; nothing in the hooks may read or change routing state. `engine/tests/topo_prof.rs` checks that counters on give
the same copper and that the windows cover the run.

## Reading the run report's engine warnings

- `layers: ...`: P3 capacity refinement before / after, the plan handed to the drawing (over-full edge-layers, vias
  without a site, wires dropped as unlayerable), plan vs drawing packer, and the **drawing yield**: wires that entered
  drawing, wires drawn, lost at the via stage, rejected runs by class (`packing`: a pass on an edge whose demand
  exceeds its room, `repair`, `chord`), runs accepted by the exact path (`topo/exact.rs`) or the funnel+repair
  fallback.
- `capacity: ...`: edge-layers over-full when packed after P3 (a wire that does not fit is drawn on its best geometry).
- `planes (...)`: signal mm on plane layers and plane cuts. `[planes] signals = "costly"` (default) adds the plane
  layers to the projection after the signal layers at the `plane_signal` / `plane_cut` prices; `"forbidden"` leaves
  them out. Any number of signal layers (>= 2) is routed: two layers are solved exactly (Polubasov), three or more by
  greedy colouring plus pairwise exact swaps (`topo/layers.rs::assign_n`). A through via blocks every layer; rule
  areas that forbid tracks close their layers in the projection.
- `vias by cause after drawing: ...`: SMD pads on different layers, crossings or capacity, A-B-A layer pairs, close
  via pairs, plane stub vias. The drawing changes no layer and removes no via (the post-draw via reduction was
  removed 2026-12-04).

## Predicted vs drawn vs KiCad DRC (`harness.predict_vs_drawn`)

Every engine result carries `compass` (`topo/compass.rs`): the plan handed to the drawing, per violation class
([inflated-sketch.md](inflated-sketch.md) §6.1) its count and located items (cuts, edge-layers, via sites,
unlayerable crossings, traversals through foreign copper, forced paths; merged into physical bottlenecks,
`Compass::bottlenecks`), the two capacity models compared on the same plan (`model_gap` = cuts over-full by the cut
test that no over-full edge-layer carrying all their wires touches; `edge_overpredict` = the reverse), and per
connection the planned vias, taut length and necked stretches. The cut test runs read-only after the drawing, outside
the time limit, with `[capacity] compass_cut_check` (off by default, on in `harness.score_runs`).

`toporlib/compass.py` classifies every drawn violation against those items (first match: via site, unlayerable,
foreign copper, over-full, model gap, over-full nearby, forced path, pad exit, pad exit at a planned stub, at a planned
neck, per-edge over-predicted, pad exit not predicted, else drawing loss) and joins KiCad's new routing DRC items by
place. The plugin writes the table to report.md / result.json, `route_board.sh` to `<name>--compass.json` and the
metrics (`compass`, `compass_line`), `harness.score_runs` one row per run to `<root>/compass.tsv`.

    .venv/bin/python -m harness.predict_vs_drawn <route_board out dir | score_runs root> [--cuts DIR] [--json OUT]

`--cuts DIR`: a run with `--set capacity.cut_report=DIR` gets the model-gap class from the cut test
(`harness.cutclass`). Pad-exit items exist only with `[search] pad_exit_stubs` (planned stubs, and exits no legal stub
realises) or `[capacity] pad_exits` (planned exits with an over-full term); otherwise that row reads "not predicted".

## The plan of the drawn row (`plan.json.gz`)

A plugin run (and every `route_board.sh` run) writes `plan.json.gz` into its report folder (`[output] plan_report`,
on by default): the plan the topological core handed to the drawing of the row it drew (`RouteResult::plan`,
`engine/src/topo/plandump.rs`, format `topor-plan` v1, documented in `toporlib/plandump.py`). It is exactly the plan
of the result handed back, also with `[optimize] runs` > 1, table restarts and a wall-clock stop; `result.json` keeps
only `plan_file`. Contents, in KiCad mm: `row` (variant-table label and roles, round, seed, loop), signal `layers`,
the compass's `predicted` counts, per connection (`conns`) planned vias, taut length, necks and predicted items, and
per wire: net / conn, width and clearance, taut points, the layering's stretches and events, `layers_now` (layer
mask per triangle traversal), passes (edge, its ends, `pos` = place in the edge's order across all layers = homotopy
and crossing order, room per layer, need), crossings in order (`k`, the other wire, layers of both) and planned vias
(`iv` interval, traversal `k`, place `at`, `site`, `deficit` = static room missing for the disc).

    python3 -m toporlib.plandump <report folder | plan.json.gz> [--conn ID ...] [--net NAME ...]

prints the row and one block per wire; in Python `toporlib.plandump.load(dir)` gives the dict. To tell a plan error
from a drawing error, compare it with the drawn copper (`result.json` `route.violations`, `route.connections`) or with
a `TOPO_DUMP` of a rerun. Size: a few hundred kB gzipped on qmtech. Building it is measurement only (well under a
second, counted as router time) and changes no copper (`engine/tests/topo_plan_report.rs`). `TOPO_PLANDUMP` writes
the same per-wire fields for every drawn round, before the unlayerable drops ([switches](#engine-debug-switches-topo_-enginesrcdbgrs)).

## Reading copper as numbers (`harness/copper_check.py`)

Reviews a ROUTED `.kicad_pcb` without pictures. Use it in every verifier and RCA report instead of PNG review of spots
(user 2026-11-28). One process, about 15 s on qmtech (70 s on an 11k-segment hand board), no routing, no pcbnew.

    python3 harness/copper_check.py <routed.kicad_pcb> --out <dir> [--result <run>/result.json] [--spots harness/copper_check_spots.json]

Quote the top rows of `<dir>/copper-check.md` (kind, net, connection, x/y mm, size, minutes) and the total, never a
screenshot.

- The board's `.kicad_pro` must sit next to the `.kicad_pcb` (same stem, or the only one in the folder) or be given
  with `--pro`: it holds the net classes every width and clearance judgement uses. Without one the tool stops;
  `--no-pro` runs on a 0.2 mm Default class and records a note (the necks are then wrong).
- `kicad-cli` (KiCad 10) runs the generated review rules in an isolated KiCad home (`harness/kicad_env.py`);
  `--no-drc` skips it, `--drc <drc.json>` reuses one (e.g. the plugin's `drc.json`).
- `--result result.json` only adds the topor connection id to rows; `--spots` reports recall against the 15
  user-circled qmtech spots (needs local data, skipped in CI).

Rows are ranked by `minutes` (estimated hand cleanup; a ranking guess, not a measurement). `source`: `kicad` = a stock
KiCad DRC row, `rule` = a row of the generated review `.kicad_dru` (severity warning, written to a temp copy; minutes 0
when an own row restates it), `own` = our check. The total at the top is a how-bad-is-the-board number.
`copper-check.json` has the same rows in the kicad-cli DRC JSON shape plus `net`, `connection`, `size_mm`, `minutes`,
`source`.

| kind | meaning |
|---|---|
| `neck_room_fits` / `neck_room_partial` / `neck_forced` | track narrower than the net's width (pair members: the class `diff_pair_width`); the free corridor beside it would fit the class width / more than drawn / nothing more (`corridor_fit_mm`) |
| `via_in_pad`, `via_overlaps_pad` | via centre inside / outline over an own-net SMD pad |
| `detour` | pad-to-pad (or junction-to-junction) piece over 1.3x the direct distance and over 0.5 mm longer |
| `end_off_centre`, `double_entry` | trace end inside a pad but not at its centre; two separate trace ends in one pad |
| `off_axis_entry` | the entering track's line misses the pad centre by more than 0.4 x the pad width, fine-pitch pads |
| `wrong_side_entry` | entered from the body side of a ring footprint (angled = warning, straight out of the inner tip = info) |
| `power_chain_narrow_pin` | a net wider than 1/0.7 x a pad is chained through that pad |
| `bend_excess`, `acute_angle`, `free_angle` | many bends (info), spike turn, copper off the 45 deg grid |
| `min_clearance_run` | run at exactly the minimum clearance (info) |
| `decap_far`, `diffpair_skew` | capacitor far from its supply pin; pair length mismatch |
| `*_rule` rows | the same findings as KiCad emitted them (KiCad caps a type at 199 rows) |

All thresholds are constants at the top of `copper_check.py`. KiCad's `track_angle` rule parses but never fires
(10.0.8), so it is not used. Calibration (2026-11-28, reports/copper-check-20261128-*.md): only `bend_excess` has
alike rates on hand layouts and topor runs (info). `end_off_centre`, `acute_angle`, `free_angle` and `detour` are user
rules for topor output and stay in the ranked total whatever the hand layout's rate.

## A board routed elsewhere, judged like the harness (`harness.board_metrics`)

```bash
PYTHONPATH=.:plugin .venv/bin/python -m harness.board_metrics <routed.kicad_pcb> --input <stripped input> \
    --hand <hand copy> [--report-dir <topor report folder>] [--out m.json] [--png compare.png]
```

The numbers of `route_board.sh` (unconnected, routing_new, vias; routed/total from the run's `result.json`) for a
board saved by the live plugin, and the hand-vs-result PNG with the open ratsnest in blue.

## KiCad's Cleanup Tracks & Vias replayed (`harness.cleanup_check`)

```bash
.venv/bin/python -m harness.cleanup_check <routed.kicad_pcb> [--only-new <input.kicad_pcb>] [--refill] \
    [--json out.json] [--list N] [--no-per-option]
```

topor's copper must survive KiCad's **Edit → Cleanup Tracks & Vias** with every option on
([operate.md](../user/operate.md#topors-copper-survives-cleanup-tracks--vias)). KiCad's `TRACKS_CLEANER`
(`pcbnew/tracks_cleaner.cpp`) is not in its Python API, so this module replays `CleanupBoard` step by step on an
in-memory copy with KiCad's own connectivity and geometry calls: redundant vias, null and duplicate segments,
`mergeCollinearSegments` (with its bounding-box merge rule), `removeShortingTrackSegments`, `deleteTracksInPads`, then
`deleteDanglingTracks` with `TestTrackEndpointDangling` until nothing dangles, applying each change so cascades count.
Every item it would remove or change is one **cleanup-unstable item** (target 0), named by rule and KiCad function. It
also runs every dialog option alone (`per_option`), which separates root causes from the cascade. Without `--refill`
the zones keep the fill stored in the file (the dialog's default); `--only-new` counts only copper whose uuid is not in
the input.

Checked against the real dialog on qmtech: per option within 2 of 105 to 622 items. `route_board.sh` runs it on every
routed copy (metrics `cleanup_unstable`, `cleanup_by_rule`, `cleanup_per_option`), `harness.scorecard` shows the
column. The engine side is `engine/src/topo/tidy.rs` (`[output] cleanup_safe`), the plugin side `run.commit_fills`;
the mechanism fixtures `fx_cleanup_*` (`harness/mechfix.py`, `tests/test_mechfix.py`) route each class.

## Pour stitching replayed (`tools/stitch_replay_dump.py`, `examples/stitch_replay`)

Replays the stitching stage (cut-off pieces, pad stubs, dog-bones, region vias) on a finished run's routed copper in
seconds, without routing again:

    PYTHONPATH=.:plugin .venv/bin/python -m tools.stitch_replay_dump <run>/<board>/s0 <dump>   # absolute paths
    cargo run --release --example stitch_replay -- <dump> [--pads REF.NUM,...] [--cuts] [--save items.json] [--opt NAME=JSON]

The dump holds the model of the run's ripped copy, the run's non-default options, the routed copper minus the
stitching items its notes name (nets mapped by name: pcbnew's net codes differ from the model's) and the routed pad
ends. `--pads` prints each pad's pour-reach verdict, `--cuts` every pad of every cut piece, `--save` the routed plus
stitching copper to refill in KiCad and compare per pad against KiCad's connectivity after the refill (KiCad is the
spec, not "fill touches the pad"). `--opt stitch_dogbone=false` gives the A-only arm. Approximate: tracks the rip
removed and the router re-drew unchanged are missing from the dump.

## Is the copper still the same? (`tools/copper_guard.sh`)

```bash
tools/copper_guard.sh <base-rev> <tip-rev> [qm] [esp] [bh26] [--threads N] [--fresh]
```

For a refactor that must not move copper: builds the engine of both commits (cached), routes each board (default qm
and esp-rust-board; `bh26` = the qmtech PCB under BornHack-2026 rules, only when named) once at det seed 0
(`optimize.rounds=1`, `runs=1`, local slot) and prints `equal` or `differs` per board (hash over tracks, arcs, vias
plus the input board files). Exit 0 only when all are equal. It refuses to run when any `TOPO_*` / `TOPOR_*` variable
other than the plumbing ones (`TOPOR_VENV`, `TOPOR_ENGINE_SITE`, ...) is set. Hashes are cached per commit in
`scratch/agent-wt/copper-guard-cache/hashes.tsv`; revs must be committed. Threads do not change the hash (4 vs 6
checked); `--fresh` re-routes the tip. Also `engine/tests/copper_pin.rs`: three small synthetic boards with pinned
hashes at 4 and 6 threads; an intended copper change re-pins them
(`COPPER_PIN_PRINT=1 cargo test --release --test copper_pin -- --nocapture`).

## Reproducing a plugin run

A plugin run leaves `log.txt`, `result.json`, `report.md`, `drc.json` and `plan.json.gz` in its report folder. The
board copy topor routed is deleted when the run ends, so the board has to come from the user:

1. In KiCad, **File → Save** the board, then copy the whole project folder (`.kicad_pcb`, `.kicad_pro`,
   `.kicad_dru`, `topor.toml`) somewhere else: this is the state topor saw, except for edits made after the run.
2. Read the settings of the run from `report.md` (*Settings*: non-default keys, accepted findings) and `result.json`
   (`findings`, `status`, `stop_reason`, `rounds`, `route`); put the same values in the copy's `topor.toml` (the
   options chosen in the dialog are in `log.txt`, line `decision: overrides {...}`).
3. Export a model of the copy with the harness (pcbnew, dev venv only); this works on a further copy and writes
   `model.json` next to it:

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
   (connections, DRC rounds, routed/total) with the user's. Or route it with `tools/route_board.sh`.
5. For engine-level questions run [`topo_route`](#engine-only-topo_route-probe) on the same `model.json` (it holds
   the pre-rip copper; with `existing_copper = "rip"` take the model of
   `harness.bench myboard /tmp/repro-bench --router topor --rip all --pcb /tmp/repro/board.kicad_pcb`, exported after
   the rip), or better on the plugin's own engine input (next section).

The IPC model and the harness model of the same board are compared by `tests/plugin/test_ipc_parity.py` (live, see
[gui-test-checklist.md](../user/gui-test-checklist.md#ipc-parity)); differences between a plugin run and its headless
reproduction beyond the approximations in [operate.md](../user/operate.md#limitations) are bugs.

## The engine input of a plugin run (`TOPOR_DUMP_ENGINE_INPUT`)

Start KiCad (or `route_board.sh`, or `tools/gui_e2e.sh`) with `TOPOR_DUMP_ENGINE_INPUT=<dir>` in its environment:
every engine call of the run writes the exact engine input, `<dir>/model-N.json` and `<dir>/options-N.json` (N =
DRC-loop round), and `log.txt` names the files. Compare two dumps of the same board (live plugin and headless harness)
field by field by net name; a difference beyond the approximations of [operate.md](../user/operate.md#limitations) is
a bug (this found zone connection codes off by one, thick copper arcs as dozens of overlapping rings, custom pad arcs
flattened inward). Route a dump with `topo_route model-1.json --options options-1.json`, or from Python:

```bash
PYTHONPATH=<engine site> python3 -c "import topor_engine; print(topor_engine.route(open('model-1.json').read(), open('options-1.json').read())[:200])"
```

## Live GUI test (`tools/gui_e2e.sh`)

Drives the real plugin in a real KiCad 10 on Xephyr with a separate KiCad home and checks every step; see
[gui-test-checklist.md](../user/gui-test-checklist.md#automated-run). The KiCad-DRC feedback loop (DRC rows, spots,
the real Cleanup dialog) is in [mcp.md](mcp.md#drc-feedback).

## Engine debug switches (`TOPO_*`, `engine/src/dbg.rs`)

Every environment variable the engine reads is in one table, `SWITCHES` in `engine/src/dbg.rs`, read once per process
(a test keeps that table, the call sites and the rows below in step: do not reword a row here without changing
dbg.rs). A switch that changes the run or its scheduling adds a warning line (`debug switch X=v is set: ...`) and an
entry in result.json `debug_switches`, so such a run is never taken for a default one; `tools/copper_guard.sh` refuses
to run with any of them set. The print switches write to stderr (or the named file) only; the copper stays the same
(those marked "costs time" add checks or measurements). A run started from KiCad inherits KiCad's environment.

| variable | kind | what it does |
|---|---|---|
| `TOPOR_CDT_NODING` | changes the run | `always`: every board takes the noded CDT path; `never`: the noded path is skipped (the behaviour before robust-cdt), so a degenerate board fails fast |
| `TOPO_CREW_SPIN` | scheduling only | a number: how often a parallel lane spins before it sleeps on the condvar (0 = at once) |
| `TOPO_PROF` | print / dump | adds the `profile` member (the run's counters, topo/prof.rs) to the result JSON |
| `P2_PROF` | print / dump | prints the initial routing's (P2) time per step |
| `R0_DEBUG` | print / dump | prints the R0 witness's crossings that are neither near nor touching |
| `TOPO_A3DBG` | print / dump | prints the ERBS realisation's A3 band decisions |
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
| `TOPO_REDUCEDBG` | print / dump | prints octilinear calls over 0.5 s |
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

Notes on the dump switches:

- `TOPO_DIAG=<file>`: one JSON row per rejected run (wire, net, layer, width, passes, class, violated object, gap and
  requirement, location in mm, endpoints; `static_infeasible` with `TOPO_DIAG_DEEP=1`), one file per round
  (`<file>.r<round>`).
- `TOPO_DUMP=<file>`: the drawn copper, pad polygons and the failed runs' polylines, `<file>.s<seed>.r<round>`.
- `TOPO_PLANDUMP=<file>`: the plan handed to the drawing per wire (net, connection, taut points, stretches and
  events, passes with room per layer and need, crossings), `<file>.s<seed>.r<round>`. Compare with `TOPO_DUMP` of
  the same seed and round to tell a plan error from a drawing error; join wires by net and end points.
- `TOPO_VIADBG=1`: why a via interval had no site; for a never-drop via whose in-class site shorts while a legal
  site out of the class exists, a `VIAWAY` line (that site's chord reach, its way from the previous / next anchor, the
  in-class short it competes with).
- `TOPO_VIAFINAL=1`: `VIAPLACE wire w via i <origin> at (x,y) d .. viols [..]` for every via as placed (origin: lead,
  planned, searched, out_of_class, forced) against the copper drawn so far, and `VIAFINAL ...` for every via of the
  final drawing against the final copper.
- `TOPO_LANEDBG=1`: per pass of every octilinear redraw, the edge, the interval, the bounds used, the planned-room
  bounds of the undrawn neighbours and the lane (wires, spacing, drawn crossings).

Removed switches (2026-12-03/04, they do nothing): `TOPO_FD45_OFF` / `TOPO_FD45_ON`, `TOPOR_FUSE_NO_FEET`,
`TOPO_NOREDUCE`, `TOPO_PX_TERMS`, `TOPO_CUT_FULL`, `TOPO_CAPVIA`, `TOPO_NOCAP`, `TOPO_NOSCACHE`; `TOPO_TW3_DRAWONLY`
became the test option `test.draw_test_drawonly`, `TOPO_PAR_REVERSE` the test option `test.draw_test_reverse`.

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
