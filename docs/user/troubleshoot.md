# Troubleshooting

Every message topor shows has a **code**, a **cause** and a **fix**; each code has a section under
[Findings](#findings) (`### CODE`). Severity: **error** stops the run, **warning** needs your attention,
**info** is for the record. Problems that happen before topor can show a dialog (installation, plugin
environment, exit codes) come first.

Where to look:

1. The dialog itself (code, message, Fix). **Copy details** in the error dialog copies what a bug report
   needs.
2. The run's report folder (**Open report folder**; default `~/.cache/kicad/10.0/topor/<board>/<timestamp>/`):
   `log.txt` (every step), `report.md`, `result.json`, `drc.json` — see [operate.md](operate.md#report-folder).
3. The crash log `~/.cache/kicad/10.0/topor/topor-crash.log` (or `$TOPOR_REPORT_ROOT/topor-crash.log`):
   every fatal error of the plugin process is appended there with a time stamp and the Python traceback,
   also when no dialog could be shown.
4. Still stuck: [docs/dev/debug.md](../dev/debug.md#filing-a-bug) explains how to file a bug.

## Installation and start-up

### The Topor button does not appear

**Cause.** KiCad did not load the plugin: it is not installed, the KiCad API is off, the plugin
environment is still being created or failed, or the configured Python is older than 3.11.

**Fix.** Check that `~/.local/share/kicad/10.0/plugins/org.topor.router/plugin.json` exists (else run
`tools/build.sh`, [install.md](install.md)); tick **Enable KiCad API** in KiCad → Preferences → Plugins;
restart the PCB Editor and wait a minute on the first start. Look for **Topor: route** in the toolbar and
under **Tools → External Plugins**. Then see the sections below.

### Cannot connect to KiCad (API server off)

**Cause.** The plugin talks to KiCad over its IPC API. With the API disabled the plugin cannot read the
board: an error dialog shows [KICAD_API_CONNECT](#kicad_api_connect), the crash log has the connection
error from `kipy`, exit code 1.

**Fix.** KiCad → Preferences → Plugins → tick **Enable KiCad API**, restart the PCB Editor, run again.

### Python interpreter older than 3.11

**Cause.** `plugin.json` requires Python ≥ 3.11 (topor reads `topor.toml` with `tomllib`). KiCad builds the
plugin environment with the interpreter set in its preferences; an older one is refused or fails on import.

**Fix.** KiCad → Preferences → Plugins → **Python interpreter**: choose a Python 3.11+ (normally
`/usr/bin/python3`), then **Recreate Plugin Environment** (below).

### Plugin environment not created or pip fails

**Cause.** On first load KiCad creates `~/.cache/kicad/10.0/python-environments/org.topor.router/` and runs
`pip install -r requirements.txt` there: `kicad-python` 0.8.x comes from PyPI (needs network), the engine
wheel `topor-engine==0.4.0` from the plugin's `wheels/` folder (`--only-binary`, so only a built wheel works).
A missing wheel, no network, or a half-finished environment from an interrupted install stops it.

**Fix.** Check that `~/.local/share/kicad/10.0/plugins/org.topor.router/wheels/topor_engine-0.4.0-*.whl`
exists (else `tools/build.sh`). Then KiCad → Preferences → Plugins, right-click the Topor action →
**Recreate Plugin Environment**. If that is not offered, close KiCad, delete
`~/.cache/kicad/10.0/python-environments/org.topor.router/` and start KiCad again — it rebuilds the
environment from scratch.

### No module named topor_engine

**Cause.** The engine wheel is not installed in the plugin environment (the crash log shows
`ModuleNotFoundError: No module named 'topor_engine'`, exit code 1).

**Fix.** Rebuild with `tools/build.sh`, then **Recreate Plugin Environment** (above). Developers can
reinstall it in place:
`~/.cache/kicad/10.0/python-environments/org.topor.router/bin/pip install --force-reinstall --no-deps plugin/wheels/topor_engine-0.4.0-*.whl`
(this is what `tools/build.sh --dev` does).

### No module named kipy

**Cause.** `kicad-python` (module `kipy`) is missing from the plugin environment — usually the first
install had no network.

**Fix.** Connect to the network and **Recreate Plugin Environment** (above).

### No module named wx

**Cause.** The dialogs use the system wxPython; the plugin environment sees system packages only when it
was built from the system Python.

**Fix.** Install KiCad's wxPython package (Ubuntu: `python3-wxgtk4.0`), set the Python interpreter in
KiCad → Preferences → Plugins to `/usr/bin/python3`, then **Recreate Plugin Environment**.

### ENGINE_VERSION after an update

The engine in the plugin environment is older or newer than the plugin. See
[ENGINE_VERSION](#engine_version): rebuild, then **Recreate Plugin Environment** or restart the PCB Editor.

## Exit codes

KiCad runs topor as a separate process; when it ends with a non-zero exit code KiCad may report that the
plugin "exited with code N". The codes:

### The plugin exited with code 0

Normal end: the result was accepted or rejected, the run was cancelled, or it stopped at the pre-flight
dialog. Nothing to do — except after a [POST_COMMIT_STEP_FAILED](#post_commit_step_failed) warning (the
routes are on the board, a later step such as the zone refill failed).

### The plugin exited with code 1

**Cause.** An error, shown in a *Topor — Error* dialog: the engine version check failed
([ENGINE_VERSION](#engine_version)), a module is missing (sections above), KiCad could not be reached
([KICAD_API_CONNECT](#kicad_api_connect)), the report folder could not be written
([REPORT_DIR_UNWRITABLE](#report_dir_unwritable)), a kicad-cli call ran out of time
([KICAD_CLI_TIMEOUT](#kicad_cli_timeout)), the board was edited during the run
([BOARD_CHANGED_DURING_RUN](#board_changed_during_run)), the engine could not read the board
([ENGINE_BOARD_UNREADABLE](#engine_board_unreadable)) or failed every connection with the same error
([ENGINE_FAILED](#engine_failed)), or an unexpected exception or engine panic happened
([INTERNAL](#internal)). The board is not changed in any of these cases.

**Fix.** Read the last entry of `~/.cache/kicad/10.0/topor/topor-crash.log` (and `log.txt` in the report
folder if the run got that far); it names the cause. If it is not one of the sections here, file a bug
([debug.md](../dev/debug.md#filing-a-bug)).

### The plugin exited with code 2

**Cause.** Wrong command-line arguments. KiCad passes none, so this only happens when topor is run by hand
(`python -m topor.app --headless …` without `--model`, or a misspelt option).

**Fix.** Use the usage line printed on stderr, or [debug.md](../dev/debug.md#headless-runs).

### The plugin exited with another code

**Cause.** The process was killed — e.g. 137 or -9 is SIGKILL, typically the system running out of memory
on a very large board; a negative number is the signal.

**Fix.** Route a selection instead of the whole board, set a time limit (`[run] timeout_s`), or fewer
threads (`[run] threads`); file a bug with the board if it recurs.

## Results

### Topor stops right after the start with "the engine could not read this board"

**Cause.** Right after reading the board (a few seconds, before the pre-flight DRC and the settings dialog)
topor lets the engine build its map of the board: one triangulation of every pad, via, rule area, copper
graphic and the board outline, on all layers at once. When that fails, every connection would fail, so the
run stops at once with [ENGINE_BOARD_UNREADABLE](#engine_board_unreadable) instead of after the DRC, the dialog
and the router. The message names the copper where it failed (footprint, layer, net, uuid and coordinates in
mm, as KiCad shows them). This should be rare: when the triangulation library's own splitting fails, the
constraints are noded on a 1 nm grid. The report's `log.txt` shows the check as `engine probe: ok, … s` and names
any copper the engine had to work around.

**Fix.** Find the named copper (KiCad → Edit → Find, by the footprint reference) and look for outlines that lie
almost exactly on top of each other on different layers; move one slightly or delete a duplicate, save, and run
Topor again. Please file the board as a bug ([debug.md](../dev/debug.md#filing-a-bug)).

### Nothing to route on a routed board

**Cause.** With *Existing copper: Keep as obstacles* (`[run] existing_copper = "fixed"`, the default) topor
only routes what is not connected yet; on a fully routed board that is nothing: the run ends right after
reading the board with the notice [NOTHING_TO_ROUTE](#nothing_to_route) (no map of the board is built, no copper
is written).

**Fix.** Choose *Rip up and re-route* in the [Options](operate.md#options), or route a selection.

### The result has new DRC errors in KiCad

**Cause.** topor checks its result with KiCad's DRC before the preview (the *DRC new* line of the summary).
A difference to KiCad's interactive DRC usually means the board changed after the run, or zones were not
refilled. A connection topor could not draw legally is written anyway on its best geometry (never drop,
[`VIOLATIONS`](#violations)); those places break a rule on purpose and the report lists each of them.

**Fix.** Refill zones (KiCad → Edit → Fill All Zones, B), run KiCad → Inspect → Design Rules Checker again,
and compare with `drc.json` in the report folder. A new error at a place the report lists under VIOLATIONS is
expected (fix it by hand, or set `[optimize] allow_violations = false` for legal copper only). If the router's
copper violates a rule anywhere else, file a bug.

### A connection was drawn differently from what the plan intended

**Cause.** The topological core plans every connection first (its crossings, layers, vias and room) and
then draws that plan once. When a drawn trace has a short, a clearance error or an extra via, it helps to
know whether the plan already intended it (a planner problem) or the drawing could not realise the plan (a
drawing problem). Runs with `[optimize] runs` > 1 and a time limit cannot be repeated exactly, so the plan
of *your* run is kept for you.

**Fix.** Look in the report folder (`Report:` line of the summary) for `plan.json.gz`, the plan of the row
that was drawn (`[output] plan_report`, on by default; `result.json` → `plan_file` names the row, e.g.
"run 14 cycle 9 (gen 8)", its round and seed). Show one connection's plan with

```
python3 -m toporlib.plandump <report folder> --conn <id>     # id from result.json route.connections[].id
python3 -m toporlib.plandump <report folder> --net VIN5V
```

(run it from the topor source folder, or with the plugin's Python). It prints the layers along the trace,
each planned via (where, and whether it had a site: `NO SITE` = the plan already lacked room for it), the
crossings in order with the layer of both traces, and the predicted problems of that connection. If the
plan already shows the problem (a via without a site, a crossing on one layer, a predicted item), it is a
planner problem; if the plan is clean and the drawing is not, it is a drawing problem. Attach
`plan.json.gz` together with `result.json`, `log.txt` and `report.md` when you [file a
bug](../dev/debug.md#filing-a-bug). `[output] plan_report = false` stops writing it.

### Which step made this track or via?

**Cause.** A strange piece of copper (a neck, a detour, a via in an odd place, a free-angle stub) comes from
one decision of one engine step. Every run keeps a copper trace for that, so the run does not have to be
repeated: `trace.json.gz` in the report folder holds, for every written track and via, where it came from
(connection, the planned wire and its run or via, how the run was drawn, the drawing pass that last changed
it), the pass-by-pass history of its wire (what each pass changed, by how much, and what made it act: the
rule violation and what it hits, the neck and its zone, the trunk a branch was fused onto), how each via was
placed (at its planned site, or why the planned site was refused and which other site the search took, with
its price and the best site it did not take) and, for a plane stub, its options (track, own via, shared
via) with their prices. After Accept it also has the KiCad uuid of every item.

**Fix.** Select the item in KiCad (Properties shows its uuid) or note its position, then

```
python3 tools/trace.py <report folder> <uuid>
python3 tools/trace.py <report folder> 137.34,63.00,F.Cu   # x,y in mm, optional layer: the nearest copper
```

(from the topor source folder). It prints what is there, its origin, its history (newest first), the plan
intent next to what was drawn (needs `plan.json.gz`), the decisions and the rule violations near it.

To see the run step by step, tick "Debug: save a picture of every engine stage" in the pre-flight dialog (or set
`[debug] stage_snapshots = true`) and run again: the report folder's `stages/` then has one picture per
engine stage (topological search, layers, rip-up, the picked plan, each drawing pass, stitching), all in the
same frame, with the stage's counts in the `.json` beside each picture. A run that the time limit ended may
not repeat exactly (the report's notes say whether it was repeatable).

## Findings

### BOARD_CHANGED_DURING_RUN

*Severity: error.*

**Cause.** The board was edited while Topor ran (items were added, deleted or moved), so the computed routes may no longer fit. Nothing was committed and the board is exactly as you left it.

**Fix.** Undo your edits (KiCad → Edit → Undo) or run Topor again; do not edit the board while Topor runs.

### CFG_CREATED

*Severity: info.*

**Cause.** There was no topor.toml in the project folder, so one was created with every setting at its default and a comment per key.

**Fix.** Edit topor.toml in the project folder to change settings; the key reference is docs/user/configuration.md (e.g. run.timeout_s).

### CFG_DEFAULT_RESTORED

*Severity: info.*

**Cause.** The pre-flight dialog's Use the current default commented a pinned line out of topor.toml; this run and the next ones use the current default.

**Fix.** Nothing to do; to pin a value again, set the line in topor.toml (docs/user/configuration.md, e.g. run.timeout_s).

### CFG_DEPRECATED_KEY

*Severity: warning.*

**Cause.** topor.toml sets a key that is deprecated; the key is ignored.

**Fix.** In the pre-flight dialog select the finding and tick Use the current default: Route then comments the line out. Or delete the line the finding names by hand. docs/user/configuration.md, section Deprecated keys, says why and which key takes its place (e.g. optimize.stable_patience).

### CFG_NOT_YET_AVAILABLE

*Severity: warning.*

**Cause.** topor.toml sets an option whose engine feature arrives in a later version (e.g. search.dangling_lead_mm, 0.5.0); this version does not pass it to the engine, so the run behaves as if the line were not there.

**Fix.** Comment the line out until the version the finding names (e.g. search.dangling_lead_mm), or install that version; docs/user/configuration.md lists each option's version.

### CFG_PARSE

*Severity: warning.*

**Cause.** topor.toml (the project's or the account-wide one, named in the finding) is not valid TOML, so the whole file is ignored and its keys keep the other file's value or the built-in default.

**Fix.** Fix the syntax at the reported line, or delete topor.toml to get a fresh commented one on the next run (run.timeout_s is the first key).

### CFG_PINNED_OLD_DEFAULT

*Severity: warning.*

**Cause.** topor.toml has an option as an active line with a value that was the default in an older version; the value is kept (never changed silently) but the default has changed since.

**Fix.** In the pre-flight dialog select the finding and tick Use the current default: Route then comments the line out (puts '# ' in front) and the run uses the current default. Or edit topor.toml by hand at the line the finding names (e.g. run.timeout_s); docs/user/configuration.md, section Pinned defaults, lists what changed.

### CFG_REMOVED_KEY

*Severity: warning.*

**Cause.** topor.toml sets a key that was removed (a setting the topological core never read, most of them from the classic router, or a drawing-side stand-in removed in M6, 2026-11-18); it is ignored.

**Fix.** Delete the line from topor.toml; the finding names what takes its place, and docs/user/configuration.md lists the current keys (e.g. optimize.runs).

### CFG_UNKNOWN_KEY

*Severity: error.*

**Cause.** topor.toml contains a section or key topor does not know (usually a typo); the run stops before routing, so a misspelt setting never runs silently with its default. The finding names the closest known key.

**Fix.** Correct the spelling (the finding's 'did you mean'; docs/user/configuration.md lists every key, e.g. run.timeout_s), or remove the entry. A key removed on purpose gives CFG_REMOVED_KEY (a warning) instead.

### CFG_VALUE

*Severity: warning.*

**Cause.** A value in topor.toml has the wrong type or is outside its allowed range; the default is used instead.

**Fix.** Correct the value named in the finding (allowed range is in docs/user/configuration.md, e.g. run.timeout_s) or use a layer role signal|mixed|gnd|pwr|jumper in [layers].

### CFG_VALUE_BACKLOG

*Severity: warning.*

**Cause.** The value is planned but not implemented in this version; the default is used.

**Fix.** Use the default for now, e.g. output.geometry = "arcs" or "segments".

### CFG_VERSION

*Severity: warning.*

**Cause.** topor.toml carries a version this plugin does not read; keys may be misread.

**Fix.** Set version = 1 at the top of topor.toml and check the keys (e.g. run.timeout_s) against docs/user/configuration.md.

### CFG_WEIGHT_CONFLICT

*Severity: warning.*

**Cause.** topor.toml sets both optimize.short_weight and optimize.error_weights.short (one weight under two names) to different values; error_weights.short is used.

**Fix.** Keep one of the two lines: optimize.error_weights.short (short_weight is its older name).

### CFG_WRITE

*Severity: warning.*

**Cause.** topor.toml could not be created (folder not writable); the built-in defaults are used and no choice can be saved.

**Fix.** Make the project folder writable (KiCad → File → Save As to a folder you own) or accept the built-in defaults.

### CLEANUP_SKIPPED_PARTIAL

*Severity: info.*

**Cause.** KiCad cleanup / teardrops were skipped because the result has partial routes.

**Fix.** Finish the partial connections by hand, then run KiCad → Tools → Cleanup Tracks & Vias yourself (run.kicad_cleanup).

### COMPASS_FAILED

*Severity: warning.*

**Cause.** The compass (the run's map of where connections failed and DRC errors cluster, result.json "compass") could not be built. Routing, DRC and the preview are not affected; only that measurement is missing from the report.

**Fix.** Nothing to change on the board. Please report it with log.txt and result.json from the report folder (docs/dev/debug.md); output.compass_join_mm and output.compass_join_nets set how the compass joins spots.

### CONNECTION_WIDTH

*Severity: warning.*

**Cause.** A trace would run so close past a pad or via of its own net that the copper between them gets thinner than KiCad's minimum connection width, so the trace was not drawn.

**Fix.** Route these connections by hand, or check the minimum in KiCad → File → Board Setup → Design Rules → Constraints → Minimum connection width.

### CUSTOM_RULES

*Severity: info.*

**Cause.** The board's custom design rules (.kicad_dru) were read: each rule that restricts routing is applied as a per-net value, a board-wide edge / hole clearance, a clearance region (courtyard / rule area) or a pad clearance; the line names each rule and how it is used. Rules for silkscreen, courtyards, mask, zone fills and rules with severity ignore do not change the routing.

**Fix.** Nothing to do; to change a rule edit it in KiCad → File → Board Setup → Design Rules → Custom Rules (docs/user/operate.md, Custom design rules).

### CUSTOM_RULE_LIMITED

*Severity: warning.*

**Cause.** A custom rule could not be used exactly: its condition depends on the other item or uses a function topor does not evaluate (its value is then applied only where it is stricter, never where it is looser), its values differ per layer where topor has one width / clearance per net, a value below the fab profile's minimum was raised to it (a note starting with "floor:", only with the opt-in [rules] fab_profile = "jlcpcb_1oz"; the default "board" uses custom values as given), or the constraint is not honoured at all (e.g. length, via_count).

**Fix.** Check the named rules after routing with KiCad → Inspect → Design Rules Checker; simplify the condition (A.NetClass, A.NetName, A.intersectsCourtyard('REF'), A.intersectsArea('name'), A.Pad_Type) or route that part by hand. See docs/user/operate.md, Custom design rules.

### DANGLING_ENDS

*Severity: info.*

**Cause.** Existing tracks end at nothing (dead ends); topor continues them along their direction, keeps them as fixed points or drops them (search.dangling_ends).

**Fix.** Set search.dangling_ends to continue, fixed or drop, or tidy them first in KiCad → Inspect → Design Rules Checker.

### DEFAULTS_USED

*Severity: info.*

**Cause.** Some values were not set in KiCad, so topor's built-in defaults were used (e.g. the default track width for nets without a netclass, existing copper or setting).

**Fix.** Set the values in KiCad → File → Board Setup → Design Rules → Net Classes / Pre-defined Sizes.

### DIFF_PAIRS

*Severity: info.*

**Cause.** Differential pairs were routed as coupled pairs: two tracks at the pair gap from a fan-out stub at each pad pair. Each line gives one pair connection: the lengths of P and N, their skew, the share coupled at the gap, the uncoupled length at each end and the vias. KiCad's DRC checks pairs only against custom rules (diff_pair_gap, diff_pair_uncoupled, skew); without them these numbers are information.

**Fix.** Check the pairs in the preview. To make KiCad's DRC hold them to limits, add custom rules in KiCad → File → Board Setup → Design Rules → Custom Rules (diff_pair_uncoupled, skew within_diff_pairs); topor then prices uncoupled length and skew more steeply past those limits. Tune skew by hand with KiCad's skew tuner (topor does not meander yet).

### DIFF_PAIRS_SKIPPED

*Severity: warning.*

**Cause.** Differential pairs (two nets whose names end in +/- or P/N, KiCad's rule) are not routed because diff-pair routing is switched off ([diffpair] enabled = false), or their pair connection could not be routed; their connections stay unrouted.

**Fix.** Set [diffpair] enabled = true in topor.toml to route them as coupled pairs, or route them by hand with KiCad's differential-pair router (KiCad → Route → Differential Pair, hotkey 6). To keep topor off them completely, list them in nets.do_not_touch.

### DO_NOT_TOUCH

*Severity: warning.*

**Cause.** nets.do_not_touch lists nets whose copper is fixed; or one of its patterns matches no net on this board.

**Fix.** Check the pattern spelling in nets.do_not_touch against the net names (KiCad → View → Panels → Net Inspector lists them).

### DRAW_BOUND

*Severity: warning.*

**Cause.** The final drawing (which the time limit does not count, run.timeout_scope = optimizing) ran past run.timeout_s + run.drawing_grace_s (timeout_mode = soft), measured from the start of the run. From then on its optional passes were skipped: the straightening, ERBS (the wires not yet banded are drawn the sequential way), the fuse and the octilinear polish. Every wire is still drawn and the pour stitching always finishes (never drop), so the board is complete and legal, but it has more bends and less fusing than a longer bound gives.

**Fix.** Raise run.drawing_grace_s (default 300 s; a negative value = no bound) and route again, or accept the result as it is; a faster machine or fewer connections need no change.

### DRC_NEW_VIOLATIONS

*Severity: warning.*

**Cause.** KiCad's DRC of the routed copy finds rule violations in the new copper that the board did not have before (clearance, short, hole clearance, edge clearance, ...). The finding counts them by type and names the first places with their nets and position. The result can still be accepted: the violations then stay on the board until you fix them.

**Fix.** After Accept, run KiCad → Inspect → Design Rules Checker to see each one; fix them by hand or route again (Reject, then give the router more room or time: run.timeout_s, [optimize] runs).

### DRC_WITHOUT_PROJECT

*Severity: error.*

**Cause.** Self-check after routing: the copy of the routed board that KiCad's DRC checked did not carry the board's project file (.kicad_pro / .kicad_dru), so KiCad judged it with its built-in default rules and the DRC numbers cannot be used. This is not a problem of the design rules (it is not RULES_MISMATCH); nothing is applied to the board. Usual cause: the temporary folder of the run was deleted or written to by another process while the run was going.

**Fix.** Route again (KiCad → File → Save keeps the project file next to the board). If it repeats, check that nothing deletes or fills the folder named in the report's log.txt (the run's temporary folder) and that the disk is not full; then report it at https://github.com/ranzbak/ranz-topor/issues with the report folder.

### DRILL_OUTSIDE_FILTER

*Severity: warning.*

**Cause.** A via drill that the board uses is not in the fab drill filter, so the router could place a drill your fab filter forbids.

**Fix.** Add the drill to vias.allowed_drills_mm (accepting the finding does it) or change the via sizes in KiCad → File → Board Setup → Design Rules → Pre-defined Sizes → Vias.

### EDGE_CLEARANCE_ZERO

*Severity: warning.*

**Cause.** The board's copper-to-edge clearance is 0 (KiCad: no minimum), which most fabs do not accept. By default ([rules] edge_clearance_zero = "zone_clearance") topor keeps the biggest clearance of the board's copper pours from the board edge instead; "pours" keeps the distance the filled pours keep, "board" uses 0 as KiCad does (copper may reach the Edge.Cuts line's centre: KiCad's DRC ignores the line width). The finding names the value used. KiCad's DRC still checks 0.

**Fix.** Set the value your fab needs in KiCad → File → Board Setup → Design Rules → Constraints → Copper to edge clearance (or with a custom edge_clearance rule) and save the board.

### ENGINE_BOARD_UNREADABLE

*Severity: error.*

**Cause.** The routing engine could not read this board: building its map of the board (one triangulation of every pad, via, rule area, copper graphic and the outline, on all layers at once) failed, so every connection would fail. Topor checks this right after reading the board and stopped before the pre-flight DRC and the settings dialog. The board was not changed. The message names the copper where it failed, with its layer, net and place.

**Fix.** Look at the named copper (KiCad → Edit → Find by its footprint reference, or go to the coordinates): copper graphics, vias or rule areas whose outlines lie almost exactly on top of each other on different layers (e.g. a footprint's copper arcs and lines that meet end to end on two layers) are the usual cause. Move one by a few µm or merge the duplicates, save, and press the Topor button again. Please report the board (docs/dev/debug.md, TOPOR_DUMP_ENGINE_INPUT) so the engine can read it as it is.

### ENGINE_FAILED

*Severity: error.*

**Cause.** All or most connections failed with the same routing-engine error (e.g. the board's projection could not be built), so this is not a normal run that happened to route nothing. No copper was written; the board was not changed.

**Fix.** Read the engine message in the details; for a projection error look at the named copper as for ENGINE_BOARD_UNREADABLE (KiCad → Edit → Find by its footprint reference). Run again; if it recurs, file a bug with log.txt and result.json from the report folder (docs/dev/debug.md).

### ENGINE_VERSION

*Severity: error.*

**Cause.** The routing engine installed in the plugin environment is not the version this plugin was shipped with.

**Fix.** Reinstall the plugin with tools/build.sh (docs/user/install.md) and restart KiCad (File → Quit, then start KiCad again).

### ERBS_FALLBACK

*Severity: warning.*

**Cause.** [drawing] realise = "erbs" (the default) did not draw every trace from its extended rubber band. All bands are checked together: a band that breaks a rule against a pad, via, hole, the board edge or existing copper is rejected (static); where two bands conflict, one is kept by [drawing] erbs_conflict_keep (tier = the higher priority tier first, then the most bands) and the other is rejected (predicted: an over-full place of the plan; gap: a model gap of the bands). A band can also be missing (no path to its end, the time limit, a branch ending on its trunk). Those traces were drawn the sequential way instead, around the kept bands, so one rejected band never pushes another one out. The finding counts them per reason and names the first wires; the result is valid, but those traces do not have the band's shape.

**Fix.** Accept the result, or route again with drawing.realise = "sequential" (topor.toml [drawing] realise) for one drawing method throughout; try drawing.erbs_conflict_keep = "count" to keep the most bands regardless of priority; report the board and the listed wires if many are rejected.

### ERBS_LONG

*Severity: warning.*

**Cause.** [drawing] realise = "erbs": some extended rubber bands were longer than their band by more than [drawing] erbs_margin. Such a band is priced by its length factor (length x (1 + erbs_length_weight x (length / band - 1)^2), graded, no cutoff) and a sequential run of the trace was drawn to compare: the cheaper one was drawn (the sequential run's length counts erbs_margin more, for the room the band keeps for the others). The finding counts both outcomes and names the longest bands with their factor; a band many times its band's length means a wrong topology class in the band (report the board).

**Fix.** Accept the result, or route again with drawing.realise = "sequential"; raise [drawing] erbs_length_weight to replace long bands sooner, lower it (0 = no length price) to keep them.

### ERBS_TIMEOUT

*Severity: warning.*

**Cause.** [drawing] realise = "erbs" ran out of time: before every trace had its extended rubber band the run's time limit passed (timeout_mode = hard), or with the soft limit run.drawing_grace_s past it (default 300 s) or the overrun cap run.timeout_overrun_s, or you pressed Accept; the rest were drawn the sequential way. The bands cost time on large boards (several seconds to minutes per layer).

**Fix.** Raise run.drawing_grace_s (soft limit; negative = no bound) or run.timeout_s and route again, or use drawing.realise = "sequential" (topor.toml [drawing] realise) on large boards.

### GROUPS_UNAVAILABLE

*Severity: info.*

**Cause.** The board contains groups; the KiCad API does not expose group membership, so grouped items are treated one by one and new tracks are not grouped.

**Fix.** Select the footprints themselves, or ungroup first (KiCad → Edit → Ungroup).

### IGNORED_RULE

*Severity: warning.*

**Cause.** Some copper breaks a KiCad check whose severity is set to ignore; topor prices such places (the ignored_rule social factor) instead of forbidding them, as KiCad's own DRC would not complain.

**Fix.** Set the check's severity in KiCad → File → Board Setup → Design Rules → Violation Severity to error to make topor keep away from it, or raise factors.weight ignored_rule.

### INTERNAL

*Severity: error.*

**Cause.** An unexpected internal error stopped the run. The board was not changed.

**Fix.** Run again; if it recurs, file a bug with log.txt and result.json from the report folder (Open report folder in the dialog) and a copy of the project folder saved with KiCad → File → Save (docs/dev/debug.md).

### KEEPOUT_PAD

*Severity: warning.*

**Cause.** A pad of a net that needs routing lies inside a rule area that forbids tracks on every copper layer of the pad, so no trace can reach it.

**Fix.** Move the pad's footprint or change the rule area in KiCad (select the rule area → Properties: untick Tracks), or route that connection by hand.

### KICAD_API_CONNECT

*Severity: error.*

**Cause.** topor could not connect to KiCad over its IPC API (the API server is off, KiCad is still starting, or no board is open in the PCB Editor). The board was not changed.

**Fix.** KiCad → Preferences → Plugins → tick Enable KiCad API, restart the PCB Editor with the board open, then press the Topor button again.

### KICAD_CLI_MISSING

*Severity: error.*

**Cause.** kicad-cli, which topor uses for DRC and the preview, was not found.

**Fix.** Install KiCad 10 with its command-line tools (KiCad → Help → About KiCad → Copy Version Info shows the install), or set the KICAD_CLI environment variable.

### KICAD_CLI_TIMEOUT

*Severity: error.*

**Cause.** A kicad-cli call (the DRC with zone refill, or the SVG export of the preview) did not finish within run.kicad_cli_timeout_s and was stopped. On a large board or a busy machine KiCad's own checks can take minutes. The board was not changed.

**Fix.** Raise run.kicad_cli_timeout_s in topor.toml (seconds; 0 = no timeout), close other heavy programs, then run Topor again; if kicad-cli hangs even on a small board, run it by hand on a saved copy (docs/dev/debug.md).

### LAYER_ROLES_NEEDED

*Severity: error.*

**Cause.** The board has a copper-layer count with no default stackup (not 2, 4, 6 or 8) and no role is set for some layer.

**Fix.** Set each layer's role in topor.toml [layers], e.g. In1.Cu = "gnd", or set layer types in KiCad → File → Board Setup → Board Editor Layers.

### LAYER_TYPES

*Severity: warning.*

**Cause.** A layer role set in topor.toml [layers] contradicts the layer type KiCad has for that layer (e.g. KiCad says power, topor.toml says signal); the topor.toml role wins.

**Fix.** Make them agree: change the type in KiCad → File → Board Setup → Board Editor Layers, or the role in topor.toml [layers].

### LOCKED_COPPER

*Severity: info.*

**Cause.** Locked tracks or vias exist; with run.respect_locked on they are fixed obstacles, with it off topor may rip or smooth them.

**Fix.** Set run.respect_locked, or unlock items in KiCad → Edit → Unlock Selected.

### MARKER_CONFLICT

*Severity: warning.*

**Cause.** The @N marker in the net name disagrees with the topor_pN netclass or with nets.priority; the stronger source wins: the @N marker, then the topor_pN netclass, then nets.priority.

**Fix.** Remove one source: edit the net label or KiCad → File → Board Setup → Design Rules → Net Classes, or nets.priority.

### MARKER_IGNORED

*Severity: warning.*

**Cause.** An @N priority marker in a net name could not be used (out of range or on a net that is not routed); it is ignored.

**Fix.** Use @1, @2 or @3 in the net name (KiCad → Schematic → net label) or set nets.priority.

### MARKER_PAIR

*Severity: warning.*

**Cause.** The two halves of a differential pair carry different @N markers; the lower number is used for both.

**Fix.** Give both nets the same marker (KiCad → Schematic → net label) or set nets.priority.

### NECKED

*Severity: info.*

**Cause.** Some traces leave their pad narrower than the net's track width (necking) because the full width does not fit out of the pad; the rest of the trace keeps its width. A trace that needs the neck at both ends is necked along its whole length (it never gets wider again after a neck); on a supply-width net that limits its current to the neck's.

**Fix.** Accept them, or forbid it with search.neck_to_pad = false; the narrowest allowed width is KiCad → File → Board Setup → Design Rules → Constraints → Minimum track width.

### NON_DEFAULTS

*Severity: info.*

**Cause.** Some topor.toml settings differ from the defaults; listed so a result can be reproduced.

**Fix.** Nothing to do; revert a key in topor.toml (e.g. run.timeout_s) to its default to remove it from this list.

### NOTHING_ROUTED

*Severity: warning.*

**Cause.** The router produced no copper.

**Fix.** See the connection reasons in the report; relax a setting (run.timeout_s, optimize.rounds) or route by hand.

### NOTHING_TO_DRAW

*Severity: error.*

**Cause.** Accept came before the router had a first plan (before the topological search of any run had placed every connection), so there was nothing to draw: no copper was written and the board was not changed. From the first plan on (the progress dialog then says "first plan ready, Accept will draw it"), Accept draws the best plan so far, also during the layer assignment and rip-up that follow the search.

**Fix.** Route again and wait until the progress dialog says "first plan ready, Accept will draw it" (on a large board the topological search can take a minute or more), then press Accept; or let the time limit end the run (run.timeout_s: with timeout_mode = soft the layer assignment and rip-up stop at run.limit_grace_s past it and the plan so far is drawn).

### NOTHING_TO_ROUTE

*Severity: info.*

**Cause.** Every connection in scope is already made (pads, tracks, vias and the pours' fill, as KiCad's connectivity has them), so there is nothing to route: on a whole-board run the board is fully connected; when a selection was routed, the connections of the selection are (the rest of the board was not checked). Topor stopped right after reading the board, before building its map of the board and before any routing; no copper was written and the board was not changed.

**Fix.** Nothing to do. To route the board again from scratch, choose Rip up and re-route in the Options (run.existing_copper = "rip") or select the footprints whose connections to re-route; to check the connectivity, run KiCad's DRC (KiCad → Inspect → Design Rules Checker: no unconnected items).

### PAD_OUTSIDE_BOARD

*Severity: warning.*

**Cause.** A pad's centre lies outside the Edge.Cuts outline, so no route can reach it.

**Fix.** Move the footprint inside the outline (KiCad → Edit → Properties), or accept the finding to add the pad to nets.ignore_pads.

### PCB_FORMAT_OLD

*Severity: error.*

**Cause.** The board file is older than the KiCad 10 format; topor edits the file text and would silently skip items written in the old format.

**Fix.** Open the board in KiCad 10 and save it (KiCad → File → Save), then run topor again.

### PLANE_NO_ZONE

*Severity: warning.*

**Cause.** A layer whose role is a plane (gnd, pwr, or a KiCad power layer) has no filled zone on a matching net, so plane connections cannot be served by the pour.

**Fix.** Add a zone on that layer with a ground/power net covering the board outline (KiCad → Place → Add Filled Zone), then refill zones (KiCad → Edit → Fill All Zones, B), or change the role in topor.toml [layers].

### PLANE_PAD_SIGNAL

*Severity: info.*

**Cause.** A pad of a plane net (a net whose pour is on a plane layer) had no room for a short stub and via into its pour, so it is joined by an ordinary trace instead: to its net's connected pour fill where its path first reaches it (planes.terminals, the default), or to another pad of its net where the pour has no filled copper to end on.

**Fix.** Nothing to do if the trace is acceptable; otherwise make room next to the pad or allow vias in pads (vias.via_in_pad).

### PLANE_VIA_OUTSIDE_POUR

*Severity: warning.*

**Cause.** A via that should drop a pad onto its plane ended outside the filled copper of that plane, so it does not connect there.

**Fix.** Refill the zones (KiCad → Edit → Fill All Zones, B) and check the via; move it into the pour by hand or enlarge the zone (KiCad → zone properties).

### POST_COMMIT_STEP_FAILED

*Severity: warning.*

**Cause.** The routes were committed to the board, then a later step failed (zone refill, a KiCad cleanup / teardrop action, or writing the report); the routes stay on the board.

**Fix.** Ctrl+Z (Edit → Undo) removes the routes; or keep them and do the failed step yourself: refill zones with B (KiCad → Edit → Fill All Zones), run KiCad → Tools → Cleanup Tracks & Vias, or check the report folder (output.report_dir).

### POUR_ISLANDS

*Severity: warning.*

**Cause.** The new copper cuts pieces of a copper pour off from the rest of the pour, and topor found no place for a stitching via, pad stub or dog-bone to join them back (a pour pad whose thermal spokes are all cut is named with the nets around it); after a zone refill KiCad either removes those pieces or lists them as unconnected.

**Fix.** Refill the zones (KiCad → Edit → Fill All Zones, B), look at the listed places and add a via by hand (KiCad → Place → Via) or move a trace; planes.stitch_islands controls topor's own stitching.

### POUR_STITCHED

*Severity: info.*

**Cause.** The new copper cut pieces off a copper pour; topor joined them back with stitching vias inside the pieces, short stubs from their pads, or dog-bones (a stub along the pad's axis to a via) for pour pads whose thermal spokes were all cut (each one is listed).

**Fix.** Nothing to do; check them after a zone refill (KiCad → Edit → Fill All Zones, B). planes.stitch_islands = false only reports the pieces.

### POUR_UNJOINED

*Severity: warning.*

**Cause.** KiCad's DRC of the routed copy, after a zone refill, reports pieces of a copper pour cut off from the rest of the pour, or pads / vias that the pour no longer reaches. In preview.png such a pad has a blue ring; a cut-off piece is only counted in the legend (KiCad gives no position for it).

**Fix.** Refill the zones (KiCad → Edit → Fill All Zones, B), run KiCad → Inspect → Design Rules Checker to see each one, then add a stitching via (KiCad → Place → Via) or move the trace that cuts the pour; planes.stitch_islands lets topor stitch what it can.

### POWER_BY_NAME

*Severity: info.*

**Cause.** Nets still in the Default netclass whose name matches nets.power_pattern are treated as power nets.

**Fix.** Put them in a power netclass (KiCad → File → Board Setup → Design Rules → Net Classes) or adjust nets.power_pattern.

### PREEXISTING_DRC

*Severity: info.*

**Cause.** KiCad DRC already reports violations or unconnected items on the board before routing; they are listed as pre-existing.

**Fix.** Nothing to do, or fix them first (KiCad → Inspect → Design Rules Checker); run.fail_on_preexisting = true turns this into an error.

### PREVIEW_FAILED

*Severity: warning.*

**Cause.** The preview image could not be rendered; the DRC numbers in the summary are still valid.

**Fix.** Check kicad-cli in KiCad → Help → About KiCad and the log in the report folder.

### PROJECT_FILE_UNREADABLE

*Severity: error.*

**Cause.** The board's project file (.kicad_pro: Board Setup, net classes; or .kicad_dru: the custom rules) is there but could not be read or is not valid (truncated, not JSON, wrong encoding, no permission). Topor stopped right after reading the board, before the pre-flight DRC and the settings dialog: routing with fallback rules or without the custom rules would give copper KiCad's DRC rejects. The board was not changed.

**Fix.** Open the board in KiCad and check KiCad → File → Board Setup (and → Design Rules → Custom Rules for the .kicad_dru), then save the board so KiCad writes the file again; or restore the named file from a backup or version control.

### REPORT_DIR_UNWRITABLE

*Severity: error.*

**Cause.** The run's report folder could not be created or written (read-only folder, full disk, or a file where the folder should be), so topor stopped before reading the board. The board was not changed.

**Fix.** Point output.report_dir in topor.toml at a folder you can write (e.g. "topor-reports" inside the project folder), or fix the permissions / free disk space for the folder named in the message.

### RULES_MISMATCH

*Severity: error.*

**Cause.** Self-check after routing: KiCad's DRC requires a larger clearance between two nets than the clearance topor gave the router for them. topor read the design rules wrong, so the whole result was routed to the wrong rule; nothing is applied to the board. The finding names the nets and both values.

**Fix.** Please report this at https://github.com/ranzbak/ranz-topor/issues with the report folder (report.md, drc.json, log.txt); meanwhile check the net classes and custom rules in KiCad → File → Board Setup → Design Rules.

### RULE_FALLBACK

*Severity: warning.*

**Cause.** A design rule the router needs is not set in the board's KiCad configuration (a key missing from the .kicad_pro, e.g. a project written by an older KiCad or by a script, or no .kicad_pro at all; or a net class Default without a track width / via size), so topor used a fallback: the JLCPCB 1 oz value, raised to KiCad's own value for the missing setting where that is stricter. A value outside the range KiCad accepts on load (e.g. Maximum allowed deviation 0) is replaced, as KiCad itself replaces it when it opens the board, by KiCad's built-in default, which its DRC then uses; it is listed here too. Values the board does set inside that range are always used as they are, a 0 included.

**Fix.** Set each named value in KiCad → File → Board Setup → Design Rules → Constraints (or → Net Classes → Default) and save the board; KiCad then writes it to the .kicad_pro and the finding goes away. The fallback table is in docs/user/operate.md, Design rules.

### RUN_ALREADY_RUNNING

*Severity: error.*

**Cause.** Topor is already running for this project (another KiCad window or an earlier run that has not ended), so this start was cancelled before it touched the board. One run per project avoids two routers writing to the same board.

**Fix.** Finish or cancel the other run first (its progress window shows Accept / Cancel), then press the Topor button again. A crashed run frees the lock by itself. To allow parallel runs set run.single_instance = false in topor.toml.

### RUN_LOCK_UNAVAILABLE

*Severity: warning.*

**Cause.** The run lock file in the topor cache folder could not be created or locked (read-only folder or a file system without locks), so this run goes ahead without protection against a second start for the same project.

**Fix.** Make the cache folder named in the message writable (or set TOPOR_REPORT_ROOT to a folder you own), or set run.single_instance = false in topor.toml to stop checking.

### SCOPE_EMPTY

*Severity: warning.*

**Cause.** There is no connection to route in the chosen scope.

**Fix.** Select other footprints in the PCB editor, change run.scope_mode, or check that nets are assigned (KiCad → Tools → Update PCB from Schematic).

### STITCH_OFF_GRID

*Severity: warning.*

**Cause.** A stitching connection via (a pad stub, a dog-bone of a pour pad whose thermal spokes are all cut, or the first via of a pour piece the new copper cut off: its only connection) stands off your KiCad via grid, because no legal point of the grid fits there. Connection copper may leave the grid, as in KiCad; extra stitching vias never do.

**Fix.** Nothing to do if the place is fine; otherwise move the via by hand (KiCad → Edit → Properties) or use a finer via grid (KiCad → View → Grid Properties); planes.stitch_on_grid = false switches the grid off for the stitching vias.

### STITCH_VIAS

*Severity: info.*

**Cause.** topor added stitching vias between the copper pours of a net on two layers, before the zone refill: in islands KiCad would otherwise remove (planes.stitch_dropped), in parts of a pour joined to the rest only by a thin neck (planes.stitch_thin_mm), and with planes.stitch_area on a regular grid (planes.stitch_pitch_x_mm / stitch_pitch_y_mm from the board's grid origin). Each piece and its vias are listed.

**Fix.** Nothing to do; check them after a zone refill (KiCad → Edit → Fill All Zones, B). Set the spacing with planes.stitch_pitch_x_mm / stitch_pitch_y_mm and the pattern with planes.stitch_lattice (straight or staggered) and the grid origin with KiCad → Place → Grid Origin; the vias stand on your KiCad via grid (View → Grid Properties; planes.stitch_on_grid = false = off the grid); planes.stitch_dropped = false and planes.stitch_thin_mm = 0 switch the stitching off.

### STITCH_VIAS_SHORT

*Severity: warning.*

**Cause.** A pour piece got fewer stitching vias than wanted (planes.stitch_min_vias, and one per stitch_pitch_x_mm x stitch_pitch_y_mm of area), for the reason named on its line: too few legal lattice or via-grid points, or no room without breaking a clearance.

**Fix.** Check the piece after a zone refill (KiCad → Edit → Fill All Zones, B) and add a via by hand (KiCad → Place → Via) if it needs one; planes.stitch_min_vias, planes.stitch_nudge_mm (move a blocked lattice point along the grid) and a finer via grid (KiCad → View → Grid Properties) give it more.

### TIME_BUDGET_HIT

*Severity: warning.*

**Cause.** A time bound stopped the topological core before its routes were stable ([optimize] loop_stable_window / stable_gain_pct); the result is the best so far and may differ between runs and machines. The time limit counts optimizing time only (the initial routing and the TopoR loop of every run; run.timeout_scope = optimizing, the default): the final drawing after it is not counted, so the router time is the limit plus that drawing (the summary prints both). The stop reason says which bound: timeout_wall (the optimizing time limit on the wall clock), timeout_cpu (the optimizing time limit in CPU seconds summed over all threads, run.timeout_clock = cpu), or loop_time_share (the time limit was NOT reached: [optimize] loop_time_share, set below its default 1.0, ended the TopoR loop at that share of the time left when it began).

**Fix.** Raise run.timeout_s (0 = no limit; Accept and Cancel always work; run.timeout_clock chooses wall or cpu seconds) and route again, or add time while the router runs (progress dialog: +5 min / +15 min or a new Time limit; the loop's share follows the new limit), or lower [optimize] runs (best of N runs share the threads); with stop reason loop_time_share raise [optimize] loop_time_share (1.0, the default, = the loop runs to the limit).

### TIME_DRAWING_CUT

*Severity: warning.*

**Cause.** The time limit acted as hard (run.timeout_mode = hard, or the soft limit past its overrun cap run.timeout_overrun_s) while a drawing it counts ran: the final drawing with run.timeout_scope = all (the default, optimizing, keeps the final drawing off the clock: it is never cut). The drawing had begun before the limit and ran past it, so the limit cut it there. The board is drawn only in part: the connections the drawing had not reached stay unrouted (reason "time limit reached before this connection was drawn"), a cut pour stitching leaves pour pieces apart (open in KiCad's DRC). The warning says how many connections were drawn. A limit that acted as hard before the drawing began never cuts it (the kept plan is drawn in full). With [optimize] loop = "topor" and timeout_scope = all the loop may use loop_time_share of the time left, so on a large board the drawing can start before the limit and still run past it.

**Fix.** For a complete board use run.timeout_scope = optimizing (the default: the final drawing is not counted and never cut) or run.timeout_mode = soft (the drawing runs to its end) or a longer run.timeout_s (or run.timeout_overrun_s past the soft limit); then route again.

### TIME_LIMIT_WAIT

*Severity: warning.*

**Cause.** The time limit (run.timeout_s) was reached during a step, and the finding says how long that step ran past it and why. The step is the whole step the limit lets finish, not one progress stage: the initial routing (plane stubs, projection, topological search, layer assignment and rip-up), the TopoR loop, or, with run.timeout_scope = all (the default counts optimizing time only, the final drawing is off the clock), the drawing (the traces, the pour stitching). With timeout_mode = soft (the default) the run waited for it: the TopoR loop is bounded by run.limit_grace_s (default 30 s; when it ran out the loop stopped at its next check, between rerouted connections, layer re-optimisations, label moves or crossing passes, the cycle it was in was dropped and the best variant kept so far was drawn), the drawing's optional passes by run.drawing_grace_s (default 300 s; the straightening, the fuse, the octilinear polish and, with ERBS, the rubber bands stop, every wire is still drawn and the pour stitching finishes), the initial routing runs to its end. With timeout_mode = hard (or the soft limit past its overrun cap run.timeout_overrun_s) the finding says the step was cut at its next check (TIME_DRAWING_CUT when it was the drawing), or that it had no stop check left. When the step finished within its bound, nothing was lost.

**Fix.** Raise run.limit_grace_s to let a longer TopoR loop cycle finish, or run.drawing_grace_s to let the drawing's optional passes (ERBS) finish (any negative value = no bound), or run.timeout_s so the limit falls after the step; lower them for a shorter wait (0 = stop at the next check); in the KiCad dialog Cancel stops at once.

### TIME_OVERRUN_CAP

*Severity: warning.*

**Cause.** The soft time limit (run.timeout_mode = soft) let the step that ran go on past run.timeout_s, until the overrun cap run.timeout_overrun_s (on the same clock); then the run acted as with the hard limit: the step that ran was cut and the kept plan (the best variant so far, or the initial plan) was drawn in full; when the drawing itself was the step that ran, the drawing was cut there (TIME_DRAWING_CUT). A cut initial routing or drawing leaves connections unrouted, a cut TopoR loop cycle is not kept; a cap that passed only after those steps had ended cut nothing. The warning says which. By default the cap is equal to run.timeout_s in headless runs (harness, MCP, scripts and direct engine calls: about twice the limit plus the drawing of one plan, plus the time a step takes to see the stop, measurements outside the limit and more drawings with runs > 1; operate.md) and off in the KiCad dialog, where Accept stops a run.

**Fix.** Raise run.timeout_overrun_s (seconds past the limit; 0 or "none" = no cap) or run.timeout_s and route again, or lower [optimize] runs; in the KiCad dialog leave the cap off (auto) and press Accept when the overrun is too long.

### TRACK_ANGLE_RULE

*Severity: error.*

**Cause.** A custom rule restricts track angle or segment length; topor routes curved traces and cannot honour it, so the result would violate your rule.

**Fix.** Remove or scope the rule in KiCad → File → Board Setup → Design Rules → Custom Rules, or route that area by hand.

### UNROUTED

*Severity: warning.*

**Cause.** Some connections could not be finished; the report's Connections table names each one with its reason (no room for a via, no room at the clearance when the trace was drawn, ...). The open connections are drawn blue in preview.png.

**Fix.** Route the remaining connections by hand (KiCad → Inspect → Design Rules Checker lists them as unconnected items), or make room: smaller vias in KiCad → File → Board Setup → Design Rules → Net Classes, fewer obstacles, or another layer; then run topor again with run.existing_copper = "fixed" to keep the result.

### VIA_IN_PAD_UNPROTECTED

*Severity: warning.*

**Cause.** vias.via_in_pad is on but KiCad's via protection is not filled and capped, so vias in pads risk solder wicking and voids.

**Fix.** Set filling and capping in KiCad → File → Board Setup → Board Stackup → Board Finish → Via protection, or turn vias.via_in_pad off.

### VIA_NOT_SET_UP

*Severity: warning.*

**Cause.** KiCad has no via sizes set up (no pre-defined via, and every net class via is KiCad's factory 0.8 / 0.4 mm), so every net with that via is routed with vias.fallback_diameter_mm / vias.fallback_drill_mm (0.8 / 0.4 mm by default) and, where space requires, the smaller pre-defined vias of the board (none here, since the board has no pre-defined via).

**Fix.** Set the via size and hole of the net classes in KiCad → File → Board Setup → Design Rules → Net Classes (topor routes each net with its net class via), or set vias.fallback_diameter_mm and vias.fallback_drill_mm. A via in KiCad → File → Board Setup → Design Rules → Pre-defined Sizes → Vias also clears this finding: topor routes with the net class via and uses the smaller pre-defined vias where space requires.

### VIA_SQUEEZE

*Severity: warning.*

**Cause.** Some vias stand in a narrow pass: less room than half a via diameter is left next to them (the via_squeeze social factor). They pass KiCad's DRC but leave little room for later edits.

**Fix.** Accept them, or raise the price of narrow passes with factors.weight via_squeeze (topor.toml [factors] weight = { via_squeeze = 10 }) and route again; factors.report via_squeeze = "off" hides the list.

### VIOLATIONS

*Severity: warning.*

**Cause.** Never drop: some connections had no legal geometry when drawn (a gap too narrow, no free site for a via, a crossing that cannot be layered, a branch meeting its trace on another layer); topor kept them and wrote them on their best geometry, so the copper breaks a rule there. Each violation is listed with its place, type (clearance, short, hole_clearance, edge_clearance, connection_width) and cause; KiCad's DRC shows the same places. The summary groups them by origin: at a pad exit (a neighbour pin of the connection's own part: the trace does not get out of its pad at full width; pad exits and necking are planned in a later version), from a via without a legal site, at a crossing with another net, against other routed copper in a narrow passage, or against other pads, holes or the board edge.

**Fix.** Fix each listed place by hand (move the trace or via, or a part), or give the router more room or time (run.timeout_s, [optimize] runs) and route again. [optimize] allow_violations = false writes legal copper only (those connections stay unrouted).

### ZONE_FILLS_SKIPPED

*Severity: warning.*

**Cause.** Accept could not write the zone fills that KiCad's filler made for the routed result (run.commit_fills): the refilled copy is missing, it was judged for other items than the ones committed, or a zone of the copy is not on the board. The routes are on the board, but the pours in the zones are the ones from before the run, so the pours (and KiCad's DRC / unconnected counts, with 'Refill all zones before performing DRC' off) do not show the new copper yet.

**Fix.** Refill the zones: KiCad → Edit → Fill All Zones (B). The report folder's log.txt names which case it was.
