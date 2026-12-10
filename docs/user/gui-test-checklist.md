# GUI test checklist — topor 0.4.0

What can only be checked with a running KiCad 10 on a desktop: the plugin flow, the dialogs, and every
plugin call marked UNVERIFIED in the code. Run it on **eprom-to-kernal** and **wiccon-2023**, on the copies
in `scratch/gui/<board>/` — never on the originals under `~/work/kicad/projects` and never on the snapshots
in `scratch/boards/`. Tick each box, and fill in the [results table](#results) at the end (pass / fail / notes;
for a fail: what you saw, the report folder path, and the last lines of `log.txt`).

What each dialog should do is described in [operate.md](operate.md); install steps in [install.md](install.md);
message codes in [troubleshoot.md](troubleshoot.md); dialog layout, tab order and wording in the
[wireframes](../dev/ui-wireframes.md).

## Automated run

`tools/gui_e2e.sh` runs the core of this checklist (Setup, R1, R2, R4, R6, R7, R8 and the parity with the
headless harness) by itself in a real KiCad 10, on a nested X display, without touching your own KiCad:

```bash
tools/gui_e2e.sh wiccon-2023 scratch/k1/gui/wiccon --from-hand \
    --harness <route_board out>/wiccon-2023/wiccon-2023--metrics.json
tools/gui_e2e.sh bornhack2026 scratch/k1/gui/bornhack --from-hand --cancel-after 30   # Cancel while routing (stop at once, nothing taken; --accept-after 30 = Accept, keep the best)
```

- **Isolation.** KiCad runs on `Xephyr :6` (started when not running; `--display` picks another) with its own home
  `<out_dir>/home`: `HOME`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME`, `KICAD_CONFIG_HOME`, `TMPDIR`
  (so the API socket is `<out_dir>/home/tmp/kicad/api.sock`) and a private D-Bus session. The plugin is installed
  there by `tools/build.sh` (`XDG_DATA_HOME` / `XDG_CACHE_HOME` of the test home; `--wheel` = `TOPOR_WHEEL`, a
  prebuilt engine wheel). Your `~/.config/kicad`, `~/.local/share/kicad`, `~/.cache/kicad` and `/tmp/kicad` are
  never written. KiCad's first start in the test home needs network once (`pip install kicad-python`).
- **Board.** `harness.strip` copies the board (never the original): `boards/<name>-hand/` and the stripped
  `boards/<name>-input/`. Default: KiCad opens the stripped copy. `--from-hand`: KiCad opens a copy of the
  hand-routed board and topor runs with `existing_copper = "rip"`, `rip_free_vias = true`,
  `respect_locked = false`, the input the headless harness (`tools/route_board.sh`) models: track widths from the
  existing copper, everything ripped. `--toml section.key=value` writes more settings.
- **Steps and checks** (each a PASS / FAIL line in `<out_dir>/e2e.log`, a screenshot in `<out_dir>/shots/`):
  KiCad opens the board; KiCad creates the plugin environment; the **Topor: route** button is in the toolbar
  (found by its icon); first-run notice (default mode); pre-flight dialog → Enter (Route); progress (a
  screenshot every 10 s; `--cancel-after S` presses Esc after S s and checks the run ends without an error;
  `--accept-after S` presses Accept); preview → Enter (Accept); the preview closes with no finished window; over the
  KiCad API: the copper changed, **one Ctrl+Z** restores the board exactly, **Ctrl+Y** brings the result back; the
  board is saved and judged by `kicad-cli` DRC (`harness.board_metrics`): status accepted and `routing_new 0`; with
  `--harness` routed / connections / unconnected / routing_new / vias equal those of the headless run.
- **Cleanup Tracks & Vias** (`--cleanup` after the run, or `--existing` on an already routed board: KiCad opens a
  copy, nothing is routed, the plugin is not installed). The real dialog (opened by a hotkey written into the test
  home) runs with `--cleanup-opts`: `all` (default: every action on, zones refilled), `user` (the boxes as you last
  left them in your own KiCad; KiCad 10 keeps them in `kicad_common.json` → `dialog.controls` → "Cleanup Tracks and
  Vias", only read), `pcbnew-json` (the KiCad 9 `pcbnew.json` "cleanup" section, which KiCad 10 no longer reads) or
  a list such as `refill,short,merge`. Build Changes (a "Zone fills are out-of-date" question is answered Refill) →
  screenshot of the change list → Update PCB. The removed / changed tracks and vias are found by uuid over the API,
  the board is saved, kicad-cli DRC runs on copies from before and after (`cleanup/drc-{before,after}.json`), and
  `harness.cleanup_check` replays the same options on the copy from before: the check passes when the replay
  removes exactly the items the dialog removed (`cleanup/cleanup.json`: per-rule counts, `only_dialog`,
  `only_replay`).

  ```bash
  tools/gui_e2e.sh <routed.kicad_pcb> scratch/k1/gui/cl --existing --name myboard
  tools/gui_e2e.sh eprom-to-kernal scratch/k1/gui/eprom --from-hand --cleanup
  ```
- **Model parity** (`--parity`, `board` = a snapshot name): KiCad opens a copy of the snapshot (nothing routed, the
  plugin not installed) and `tests/plugin/test_ipc_parity.py` runs against it over the API: the plugin's IPC model
  builder (`plugin/topor/model_ipc.py`) must give the model the harness builds with pcbnew (`harness/model.py`),
  which every ladder and pattern number is routed from. A skipped test counts as a failure. Needs only an X display
  (Xephyr locally; on the VM the hzq unit's `xvfb-run`: `--display "$DISPLAY"`). Run it on eprom-to-kernal and
  esp-rust-board whenever either builder changes (`<out_dir>/<board>-parity-pytest.log` has the pytest output).

  ```bash
  tools/gui_e2e.sh eprom-to-kernal scratch/k1/gui/parity-eprom --parity
  ```
- **Output.** `<out_dir>/<name>-e2e.json` (checks, metrics, comparison), `<out_dir>/<name>-gui-compare.png` (hand
  left, the KiCad result right, open ratsnest blue), the run's report folder under
  `<out_dir>/home/.cache/kicad/10.0/topor/`. Exit code 0 when every check passed. KiCad and (when it started
  it) Xephyr are stopped at the end (`--keep` leaves them running).
- **Not covered** (still by hand below): R3 Accept / Cancel / Pause latency per phase, R5 Reject, R7b/R7c refill
  undo, R9 report folder button, R10 selection scope, R11 Help, R12/R13, the UI acceptance (scaling, themes, tab
  order). Debugging a failing step: `TOPOR_DUMP_ENGINE_INPUT=<dir>` makes the plugin write the engine's exact input
  (`model-N.json`, `options-N.json`), comparable with the harness's (see
  [debug.md](../dev/debug.md#reproducing-a-plugin-run)).

## Setup

- [ ] **Build and install.** In the repo: `bash tools/build.sh --dev`. Expected: ends with
  `Installed …topor_engine-0.4.0-….whl. Restart PCB Editor or use Recreate Plugin Environment.` and
  `Plugin dir: ~/.local/share/kicad/10.0/plugins/org.topor.router`; that folder holds `plugin.json`,
  `topor_plugin.py`, `requirements.txt`, `icons/`, `topor/`, `toporlib/`, `docs/user/` (with `operate.md`),
  `wheels/`.
- [ ] **Enable the API.** KiCad → Preferences → Plugins → **Enable KiCad API** ticked; the Python interpreter
  shown there is ≥ 3.11. Expected: the checkbox and the interpreter field are on that page (record the exact
  wording if it differs).
- [ ] **Plugin environment.** On the Plugins page, right-click the Topor action → **Recreate Plugin
  Environment** (record whether this entry exists and where), then restart the PCB Editor. Expected:
  `~/.cache/kicad/10.0/python-environments/org.topor.router/` exists and contains `topor_engine` 0.4.0 and
  `kipy` 0.8.x (`…/bin/python -c "import topor_engine, kipy; print(topor_engine.version())"` → `0.4.0`).
- [ ] **Fresh copies.** For each board (`eprom-to-kernal`: snapshot `bfaf705c0f25`, file
  `eprom-to-kernal.kicad_pcb`; `wiccon-2023`: snapshot `2d3063e70ed5`, file `2023.kicad_pcb`):
  `rm -rf scratch/gui/<board> && cp -r scratch/boards/<board>/<sha12> scratch/gui/<board> && rm scratch/gui/<board>/MANIFEST.json`.
  Expected: no `topor.toml` in the copy (so the first-run notice appears). Both copies are **hand-routed**:
  choose *Existing copper: Rip up and re-route* in the dialog, otherwise there is nothing to route.
- [ ] **Toolbar.** Open the copy in the PCB Editor (wiccon is a KiCad 6 file: KiCad converts it in memory;
  do not save over the snapshot). Expected: the toolbar shows **Topor: route** (tooltip "Route the board or
  the selection with Topor") and **Tools → External Plugins** lists it.

## Run sequence (each board)

| # | Do | Expected |
|---|---|---|
| R1 | Click **Topor: route**. | **Topor — Settings file created** with the path `scratch/gui/<board>/topor.toml`; the file exists. **Open file** opens it in the text editor and the dialog stays; **Continue** goes on. |
| R2 | Look at the pre-flight dialog. | Progress *Checking the board (KiCad DRC)* first, then **Topor — Route &lt;board&gt;**. Header: *N connections in scope · nets · 2 copper layers · engine 0.4.0* (N is an estimate: eprom 30, wiccon 84 from the harness model; the routed total later is 27 / 62). Findings: no error; eprom headless reference shows `POWER_BY_NAME` (GND, +5V) — record the list. Each row's text has its severity colour next to the icon and word (error red, warning amber, note grey; readable in light and dark themes); without errors and warnings the heading reads *No problems found* (green), and the list is as tall as its rows (no empty space). Selecting a row fills Cause / Fix. Scope radios greyed with *(nothing selected in KiCad)*; *0 = no limit* is grey text under the Time limit field; the grid line under *Snap to KiCad grid* names a grid or "no grid found". Bottom line: **Help** on the left, **Cancel** and **Route** on the right; Route is the default (Enter) and bold. |
| R3 | Choose *Rip up and re-route*; on **wiccon** **Route**; first press **Accept** once while *Routing — …* is shown (run again for the Cancel check at the end). | Progress shows *Routing — &lt;stage&gt;* (plane stubs, topological search, layer assignment, TopoR loop, drawing the traces, fuse and polish, pour stitching), Round, Runs, routed/total, vias, *Optimizing* x / 600 with CPU time, *Optimizing ends*, *Drawing* and *Total time*, the score rows *Last round* / *Best so far* (until the first round ends their place reads *Waiting for round 1…*) with the verdict line below (*Last round is worse than the best: …* in amber / *… the new best: …* in green / *The first result is the best so far.*), the numbers changing without moving or widening anything, one short line *Accept keeps the best result so far. Cancel takes nothing. Pause frees the CPU.* (the full explanation is its tooltip), the buttons *Pause*, *Cancel* and *Accept* (the focus starts in the time-limit field, never on a button; a stray Enter does nothing). After Accept the label reads *Accept pressed: finishing the current stage (&lt;stage&gt;)… N s* (N counts up until the engine returns), the Accept button greys (Cancel stays usable), the dialog closes by itself, and the preview opens with the best result (summary *Stopped: cancel*); an Accept before *first plan ready, Accept will draw it* ends with the error `NOTHING_TO_DRAW` and nothing changed. Accept and Cancel react within about a second in every phase, also while kicad-cli runs (pre-flight DRC, DRC rounds, preview export): the dialog repaints and the buttons work — note the longest wait; Accept during the pre-flight DRC (*Checking the board*) ends the run with nothing changed (on wiccon: press Accept right after Route). **Cancel** (or Esc) at any time: the dialog closes within about a second without waiting for the engine, no preview, no error window, and the board stays exactly as before (track, via and zone counts equal; Edit → Undo has nothing new). **Pause** during *Routing*: within about a second the router uses no CPU (`top`), the phase reads *Paused m:ss …*, the button reads *Resume*; Resume goes on. Automated: `tools/gui_e2e.sh wiccon-2023 <out> --cancel-after 10` / `--accept-after 10`. eprom routes in ~0.1 s: both are usually too late — note it and continue. |
| R3b | On **wiccon**: **Route** and wait. | The phase and the window title never say *Routes stable*, the buttons read *Cancel* / *Accept* (no OK) and *Runs* shows 5; the run keeps going (Round grows) until a button is pressed. Press **Accept**: the preview with the board shown under *Best so far*, drawn completely with its pour stitching (log.txt: the stitching line names the vias it placed); the summary says *Stopped: cancel*, no time-limit finding. Then put `finish_when_stable = true` under `[optimize]` in topor.toml and **Route** again: the pre-flight lists `CFG_REMOVED_KEY` with the line, and the run again keeps going until **Accept**. Automated: `tools/gui_e2e.sh wiccon-2023 <out> --from-hand --accept-after 30`. |
| R4 | Preview (run again without Cancel if R3 ended without one). | **Topor — Preview: &lt;board&gt;**: two images, *Current board* left and *Result* right, each under its own heading and filling its pane at Fit (the two panes scroll together); new copper highlighted with a halo visible on the panel background; legend swatches top right; Zoom Fit / 100 % / 200 % and Ctrl+wheel work; Summary: the key facts bold first (*Routed 27/27* eprom, *62/62* wiccon; *DRC new: shorts 0 · crossings 0 · clearance 0 · hole 0 · other 0 · … · unconnected 0*; vias; length), the rest smaller below; with new DRC violations a red first line *⚠ DRC new N (types) — see findings*; the findings list of the run below the images (the pre-flight's list, with *DRC_NEW_VIOLATIONS* when KiCad's DRC finds new violations) with Cause / Fix beside it; the report folder path once, in the field; **Accept** right, default and bold. |
| R5 | **Reject**. | No "Topor — Finished" window; the dialog just closes. The board looks exactly as before (same tracks, same ratsnest); **Edit → Undo** is greyed or shows nothing from topor. |
| R6 | Set `[run] refill_after_accept = false` in `topor.toml` (R6–R7b need Accept = one undo step), run again → (no first-run notice) → *Rip up and re-route* → **Route** → **Accept**. | The pre-flight lists `CFG_PINNED_OLD_DEFAULT` for that line (do not tick *Use the current default*). No finished window; the dialog closes. The board shows the new tracks (wiccon 62/62); zones carry the fills of `[run] commit_fills`. |
| R7 | Open the **Edit** menu (do not press B first), then press **Ctrl+Z** once. | The top undo entry is topor's commit (*Topor: routed …*, record the exact text); after one Ctrl+Z all topor tracks disappear and the hand routing is back in **one** step; **Edit → Redo** (Ctrl+Shift+Z) brings the result back. |
| R7b | Redo, press **B** (Edit → Fill All Zones), then **Ctrl+Z** once. | Only the refill is undone (zones look as before B), the topor tracks stay: KiCad's refill is its own undo step. Redo / B again before R8. |
| R7c | Back to the default: tick *Use the current default* on the `CFG_PINNED_OLD_DEFAULT` finding (or delete the line), run again → *Rip up and re-route* → **Accept**. | The line is commented out in `topor.toml`. No finished window; `report.md` *Outcome* says *zones refilled by topor (a second undo step)*; zones are refilled. Record the top **Edit → Undo** entry: if it is the refill, two Ctrl+Z are needed (refill, then routes); if it is topor's commit, KiCad's IPC refill made no undo entry of its own — note which. |
| R8 | Redo, then **Inspect → Design Rules Checker** → Run DRC (refill zones). | 0 new violations compared with a DRC of the untouched copy; 0 unconnected items. Record the counts. |
| R9 | **Open report folder** (in the preview, before Accept / Reject). | The file manager opens `~/.cache/kicad/10.0/topor/<board file name>/<YYYYmmdd-HHMMSS>/` with `report.md`, `preview.png`, `result.json`, `drc.json`, `log.txt`; `report.md` *Outcome* matches what you did (rejected / applied). |
| R10 | Select two footprints (eprom: **U1** and **U2**; wiccon: **U1** and **U2**), click **Topor: route**, *Rip up and re-route*. | Scope radios enabled; the header count changes with the radio (eprom U1+U2: between 26, touching 30, whole 30; wiccon U1+U2: between 4, touching 31, whole 84 — estimates). Route with **Between selected footprints**: only connections among U1/U2 pads are routed, the rest of the board unchanged; Accept, then Ctrl+Z. |
| R11 | Pre-flight **Help** (Alt+H). | `…/org.topor.router/docs/user/operate.md#options` opens in the desktop's default program for `.md` files (a browser jumps to *Options*, a text editor opens the top). Record which program opened it. |
| R12 | Optional — error dialog: in the installed `topor_plugin.py` set `SHIPPED_VERSION = "0.0.0"`, run, then `bash tools/build.sh` to restore. | **Topor — Error** with `ENGINE_VERSION`, Fix *Reinstall the plugin with tools/build.sh … and restart KiCad …*; **Copy details** copies and flips to *Copied* for 2 s; *Open report folder* greyed with *(no report folder yet)*; Close; nothing changed on the board. |
| R13 | Optional — blocked pre-flight: put `[run] fail_on_preexisting = true` in `topor.toml` on a board with existing DRC violations (or start KiCad with `KICAD_CLI=/nonexistent`). | Route disabled; status line *Cannot route: 1 error(s) — see Fix above.* with an error icon; Cancel works. |

## UI acceptance (every dialog that appeared)

Dialogs: first-run, pre-flight, progress, preview, error (there is no finished dialog). Per the wireframes §0 / §7:

- [ ] **Tab order** = reading order. Pre-flight: list → Cause/Fix → Accept → Use the current default → Scope radios
  (arrows) → Existing copper → Respect locked → Trace shape → Snap to KiCad grid → Debug pictures → Time limit →
  Count → Save → Help → Cancel → Route. Preview: Zoom → Current board image → Result image (arrows / PgUp / PgDn
  scroll) → Summary → findings list → Cause / Fix → Report folder → Open report folder → Reject → Accept.
  First-run: path → Open file → Continue. Error: Details → Copy details → Open report folder → Close.
- [ ] **Esc = Cancel** (pre-flight Cancel, progress Cancel, preview Reject, others Close/Continue); the window
  close box does the same.
- [ ] **Enter = default button** (Route, Accept, Continue, Close; in progress Enter presses neither Accept nor
  Cancel: only the limit field / its buttons); Enter in the findings list = Route (no-op while Route is disabled).
- [ ] **Mnemonics** work and do not collide: pre-flight R C H A U W B T L G E S; progress A C P/R L 5 1 and the
  image's Show R U B (note: Resume and *Last round* share R); preview A R O; error D O C; first-run O C.
- [ ] **100 % scaling**: every dialog readable, nothing cut off, minimum sizes respected (first-run 440×200,
  pre-flight 640×420, progress 460×300 (wide layout 760×420), preview 800×560, error 520×320 DIP).
- [ ] **200 % scaling** (GNOME Settings → Displays → Scale 200 %, or start KiCad with `GDK_SCALE=2`): same
  checks; the pre-flight (1280×960 px) and preview (1600×1040 px) fit a 1920×1080 screen; icons sharp or
  dropped (the severity word always shown); preview bitmap crisp at Fit.
- [ ] **Dark theme** (GNOME Settings → Appearance → Dark, or `GTK_THEME=Adwaita:dark`): all text readable,
  list / Cause / Summary colours follow the theme, grey hints readable, new-copper halo and legend swatch
  visible (tint switches to magenta #D040D0 when teal is below 3:1 contrast).
- [ ] Light theme: the same; progress numbers do not make the layout jump.

## IPC parity

`tests/plugin/test_ipc_parity.py` compares the model topor reads over the KiCad API with the harness model
(pcbnew) of the same file, with the tolerances and conservative directions of
[operate.md → Limitations](operate.md#limitations). It needs the board open in a running KiCad and skips
otherwise.

1. Open an **unmodified** copy of the snapshot in the PCB Editor (same file name as the snapshot; a fresh
   `scratch/gui/<board>/` copy from [Setup](#setup), before any Accept — or File → Revert). Do not save.
2. In a terminal in the repo:

   ```bash
   KICAD_API_SOCKET=ipc:///tmp/kicad/api.sock .venv/bin/pytest -q -rs tests/plugin/test_ipc_parity.py -k "eprom"
   ```

   (`-k "wiccon"` for the other board; `KICAD_API_TOKEN` is not needed for an external client; the socket
   path is KiCad's default on Linux — Flatpak: `~/.var/app/org.kicad.KiCad/cache/tmp/kicad/api.sock`).
   The test refills zones in the open board (it is not saved).
3. Expected: `test_ipc_parity[<board>]` **passed**; the other parametrised boards are skipped with
   *KiCad has '…' open*. A failure prints the differing fields — copy them into the results table.

- [ ] eprom-to-kernal parity passed
- [ ] wiccon-2023 parity passed
- [ ] optional: the other snapshot boards (esp-rust-board, bornhack2026, nametag-sao, wedding-gift), each
  opened from a copy of `scratch/boards/<board>/<sha12>/`

## UNVERIFIED items

Each is code that could not be exercised without a live KiCad. Tick when the expected result is seen
(most are covered by the run sequence above; the row says where).

**KiCad API calls** (`plugin/topor/ipc.py`)

- [ ] `KiCad(socket_path=$KICAD_API_SOCKET, kicad_token=$KICAD_API_TOKEN)` connects when KiCad launches the plugin, and `get_board()` is the board that launched it (R1).
- [ ] `board.get_project().path` = the copy's folder (first-run notice path, R1) and `board.name` = the file name (dialog titles, report folder).
- [ ] `board.save_as(…, overwrite=True, include_project=True)` writes the live state **including unsaved edits** (move a part without saving, run, Reject: the preview's *Current board* shows the moved part).
- [ ] `board.get_selection()` + `get_footprints()` (pad → reference) give the selected footprints / pads (R10).
- [ ] `get_project().get_net_classes()` + `get_nets()` + `get_netclass_for_nets()` give the net classes (pre-flight `POWER_BY_NAME` lists only Default-class nets; a net class width shows in the routed widths).
- [ ] `begin_commit` / `remove_items_by_id` / `create_items` / `push_commit` = **one** undo step; `drop_commit` on failure (R6, R7).
- [ ] `Group` creation: new tracks in group `topor` (select one track → it selects the group), else the report *Notes* say "Items were not grouped (…)".
- [ ] `board.refill_zones()` after Accept only with `[run] refill_after_accept = true` (zones refilled without pressing B); whether it is its own undo step (R7c). With `false` no refill runs (R6).
- [ ] `IpcBoard.connect` with the API server off (Preferences → Plugins → untick *Enable KiCad API*, restart): **Topor — Error** with `KICAD_API_CONNECT`, nothing changed.
- [ ] `kicad.run_action("pcbnew.GlobalEdit.cleanupTracksAndVias")` / `("pcbnew.GlobalEdit.editTeardrops")` open KiCad's dialogs with `[run] kicad_cleanup = true` / `kicad_teardrops = true` in `topor.toml` (record whether the action names are accepted).

**Live kipy fields of the model exporter** (`plugin/topor/model_ipc.py`; covered by [IPC parity](#ipc-parity))

- [ ] `get_enabled_layers`, `get_nets`, `get_footprints` (pads / shapes / zones / text inside `definition.items` with absolute coordinates), `get_tracks`, `get_vias`, `get_shapes`, `get_text`, `get_zones` (rule areas, `filled_polygons` after `refill_zones`).
- [ ] `get_pad_shapes_as_polygons(pad, layer)` for custom / trapezoid / chamfered / offset pads (absolute coordinates).
- [ ] Pad fields: `padstack.angle` absolute (pad rotation), `padstack.layers` lists all copper layers of a PTH, `copper_clearance_override` only when set, thermal spoke angle / gap present only when set, footprint rule areas, `definition.net_ties[].pad_number`.
- [ ] Via `padstack.copper_layers[0].size.x` = diameter; drill span from `padstack.drill.start_layer` / `end_layer`.

**Conservative approximations, live-only corners** (`plugin/topor/model_ipc.py`; offline-tested against pcbnew;
[operate.md → Limitations](operate.md#limitations))

- [ ] `get_item_bounding_box(text)` returns the same box as pcbnew's `GetBoundingBox()` (the exporter grows it by 0.5 × text size; `test_ipc_parity` asserts IPC ⊇ harness).
- [ ] A KiCad 10 **hatched** copper graphic: how it arrives over IPC (filled / unfilled) — note it; unfilled = only the outline stroke is an obstacle (not safe).
- [ ] A copper **Bezier**: KiCad's DRC flattening tolerance ≤ the board max error (`test_ipc_parity` on a copy with a copper Bezier).
- [ ] Via `free` flag: a via placed as free-standing in KiCad shows `(free yes)` in the saved copy and is not ripped with `existing_copper = "rip"`; note the exact KiCad 10 place where the flag is set (guides say "via Properties → Free").

**Run flow and preview** (`plugin/topor/run.py`, `preview.py`)

- [ ] The progress and preview dialogs driven by the real flow; `wx.GetApp()` present in the plugin process (R3, R4).
- [ ] `kicad-cli pcb export svg` background: does it follow the KiCad colour theme? Record the panel background colour in light and dark; the halo must stay visible on both.
- [ ] Highlight aligned with the new tracks (also on wiccon's round outline).
- [ ] `IpcBoard.read_model(layer_roles=…)` honours `[layers]` roles from `topor.toml`.
- [ ] Cancel latency (R3): the dialog reacts within about a second in EVERY phase — *Preparing geometry* (IPC model export), *Checking the board (KiCad DRC)*, *Routing*, *Verifying with KiCad DRC*, *Rendering the preview*; the window never greys out under GTK. Record the longest wait per phase. Cancel in *Checking the board* kills `kicad-cli` (`pgrep kicad-cli` is empty a second later) and ends with *nothing changed*; Accept in a later phase keeps the best result; Cancel in any phase takes nothing and leaves the board as it was.
- [ ] `[run] kicad_cli_timeout_s`: set `kicad_cli_timeout_s = 1` in `topor.toml` on wiccon and press Route: the run ends with an error dialog naming `KICAD_CLI_TIMEOUT` and `run.kicad_cli_timeout_s`, no `kicad-cli` process is left, the board is untouched. Restore the default afterwards.
- [ ] Board edited during the run (`IpcBoard.fingerprint`, UNVERIFIED live: `get_tracks` / `get_vias` / `get_footprints` over IPC): press Route, and while the preview is open move one footprint in KiCad, then Accept: the run ends with `BOARD_CHANGED_DURING_RUN`, nothing is committed (Edit → Undo history shows only your move). Without an edit Accept commits as before. Record the fingerprint time (`log.txt` lines *board fingerprint at start / before the commit*).

**Pre-flight detection from the board file** (`plugin/topor/preflight.py`)

- [ ] Via protection: set filling + capping in KiCad → File → Board Setup → Board Stackup → Board Finish → Via protection, save a copy, set `[vias] via_in_pad = true`: `VIA_IN_PAD_UNPROTECTED` appears without protection and disappears with it (record the token KiCad 10 writes).
- [ ] `VIA_NOT_SET_UP` (no `via_dimensions` entry with a diameter > 0 in the `.kicad_pro` and only KiCad's factory 0.8 / 0.4 mm net class via) appears on **wiccon** (only KiCad's `{0, 0}` placeholder in Pre-defined Sizes → Vias) and not on **eprom** (net class *Signal* 0.6 / 0.3 mm); adding a via in File → Board Setup → Design Rules → Pre-defined Sizes → Vias on the wiccon copy makes it disappear (record that KiCad writes it to `board.design_settings.via_dimensions`).
- [ ] Groups: on a copy with a group (select two items → right-click → Grouping → Group, save), `GROUPS_UNAVAILABLE` appears.
- [ ] `TRACK_ANGLE_RULE`: a custom rule `(constraint track_angle …)` gives the error.

**Dialogs** (`plugin/topor/ui_wx.py`; see UI acceptance)

- [ ] Real sizes at 100 / 200 %; preview opens at about 85 % of the screen, pre-flight at its fitted size (the findings list as tall as its rows) with the button row fully visible.
- [ ] Button order: Cancel left of Route (GTK); Help at the left; status text between them when blocked.
- [ ] Copy details → clipboard + *Copied* for 2 s (R12).
- [ ] The preview shows *Fit* correctly right after opening.
- [ ] Esc / Enter in the modeless progress dialog; Enter in the findings list.

**Install, connect, toolbar, handshake** (`plugin/topor/app.py`, `tools/build.sh`)

- [ ] KiCad honours `min_version` "3.11" and shows the action *Topor: route* in the toolbar and Tools → External Plugins (Setup).
- [ ] `import topor` / `toporlib` resolve inside the plugin environment (no `ModuleNotFoundError` in `~/.cache/kicad/10.0/topor/topor-crash.log`).
- [ ] The engine handshake error renders in the error dialog (R12).
- [ ] The first-run notice path comes from IPC `get_project().path` (R1).

**Documentation — KiCad 10 menu paths used in the guides**

- [ ] Each exists with this wording in KiCad 10.0.8 (note the real one if not): File → Board Setup →
  Design Rules → Constraints / Pre-defined Sizes → Track Widths, Vias / Net Classes / Custom Rules;
  File → Board Setup → Board Editor Layers; File → Board Setup → Board Stackup → Board Finish → Via
  protection; Preferences → Plugins (Enable KiCad API, Python interpreter, Recreate Plugin Environment);
  Tools → External Plugins; Cleanup Tracks & Vias (the guides say Edit → Cleanup Tracks & Vias, some messages
  Tools → Cleanup Tracks & Vias: record which menu has it); Inspect → Design Rules Checker; Edit → Fill All
  Zones (B); Edit → Undo; item Properties → Locked; and the paths in the *Fix* texts of
  [troubleshoot.md](troubleshoot.md#findings) (e.g. Edit → Unlock Selected, Edit → Ungroup) — wrong ones are
  fixed in `plugin/topor/messages.py` and `plugin/topor/schema.py`.
- [ ] The Net Inspector panel is at **View → Panels → Net Inspector** in KiCad 10 and lists the net
  names (used by the `DO_NOT_TOUCH` fix); record the real path if it differs.

## Results

Fill in one row per step and board. *Result*: pass / fail / n.a.

| Board | Step | Result | Notes (numbers, report folder, what differed) |
|---|---|---|---|
| eprom-to-kernal | Setup | | |
| eprom-to-kernal | R1 first-run notice | | |
| eprom-to-kernal | R2 pre-flight contents | | |
| eprom-to-kernal | R3 progress + Accept / Cancel / Pause | | |
| eprom-to-kernal | R4 preview | | |
| eprom-to-kernal | R5 Reject, board unchanged, Undo greyed | | |
| eprom-to-kernal | R6 Accept (27/27) | | |
| eprom-to-kernal | R7 one Ctrl+Z reverts all | | |
| eprom-to-kernal | R7b B is its own undo step; R7c default refill | | |
| eprom-to-kernal | R8 KiCad DRC 0 new, 0 unconnected | | |
| eprom-to-kernal | R9 report folder | | |
| eprom-to-kernal | R10 selection scope between (U1+U2) | | |
| eprom-to-kernal | R11 Help | | |
| eprom-to-kernal | R12 / R13 optional | | |
| eprom-to-kernal | UI acceptance 100 % / 200 % / dark | | |
| eprom-to-kernal | IPC parity | | |
| wiccon-2023 | Setup | | |
| wiccon-2023 | R1 first-run notice | | |
| wiccon-2023 | R2 pre-flight contents | | |
| wiccon-2023 | R3 progress + Accept / Cancel / Pause | | |
| wiccon-2023 | R3b no stop on stable | | |
| wiccon-2023 | R4 preview | | |
| wiccon-2023 | R5 Reject, board unchanged, Undo greyed | | |
| wiccon-2023 | R6 Accept (62/62) | | |
| wiccon-2023 | R7 one Ctrl+Z reverts all | | |
| wiccon-2023 | R7b B is its own undo step; R7c default refill | | |
| wiccon-2023 | R8 KiCad DRC 0 new, 0 unconnected | | |
| wiccon-2023 | R9 report folder | | |
| wiccon-2023 | R10 selection scope between (U1+U2) | | |
| wiccon-2023 | R11 Help | | |
| wiccon-2023 | R12 / R13 optional | | |
| wiccon-2023 | UI acceptance 100 % / 200 % / dark | | |
| wiccon-2023 | IPC parity | | |
| both | UNVERIFIED items (list the unticked ones) | | |

Tested by: ______ · date: ______ · KiCad version (Help → About KiCad): ______ · commit: ______
