# last-preview: the progress dialog shows the last round's result (and the best on a toggle)

User 2026-11-19: "What ever the result is, I would like the last round result to be displayed." Built (merged
fb7232f8). Before it, `Progress` carried scalars only, the dialog had no board image, and with the TopoR loop (draw
once) the Last round row was filled only when a drawn round ended, so during a long loop the dialog looked static.
Code: `control/progress.rs` (`Sketch`, `Sketches`), `topo/runs.rs` (`SketchBook`, `sketch_of`), `py.rs`
(`enable_sketches`, `request_sketch`, `sketch`), `plugin/topor/preview.py` (`live_svg`), `ui_wx.py`, `run.py`.

## Engine (read-only hooks, no routing change)
- `Sketch` = `{run, cycle, kind: "plan" | "copper", seq, at_s, errors, open, violations, vias, length_mm, items,
  errors_at}` in the KiCad frame (nm). `plan`: a loop cycle's state (the plan's paths per layer and its planned vias,
  not drawn copper); `copper`: a drawn round's items. `errors_at` = the dialog's yellow dots: for copper the places of
  the drawn violations, for a plan one place per predicted violation (`compass::plan_places`).
- `RunControl.sketches`: `enabled` (set once by the plugin, `RouteJob.enable_sketches()`; harness, MCP and headless
  never set it, so they do no work) and `want` (`RouteJob.request_sketch()`, cleared when filled). At a loop cycle's
  end (`Space::after_cycle`) the last sketch is built only when wanted; a run's pick sketch when the cycle's state
  became its pick. A drawn round stores its items as copper sketches.
- `Progress` has `loop_run` / `loop_cycle` (the loop cycle that finished last, any run), `sketch_seq`, `best_run`,
  `runbest_run`. `RouteJob.sketch("last" | "run" | "best")` returns the JSON (`run` = the pick of the run whose pick
  changed last; `best` = the pick of the best run, what Accept keeps).
- Cost: O(wires + passes) per sketch, at most one per request; the per-cycle check is one relaxed load. The hooks only
  read, so copper is unchanged (`copper_is_the_same_with_sketches_enabled_at_every_thread_count`).

## Plugin
- A board image under the score rows, with a Last round / Run / Best so far toggle and a caption naming what is shown
  (run, loop cycle, "plan sketch, not drawn copper" or drawn copper) and when it arrived, so a long round shows as long.
  The Last round score row follows the loop cycle (predicted criteria, marked predicted).
- The base image (outline, pads, existing copper, pours) is drawn once per run from the model in the plugin, in-process
  (no kicad-cli, no DRC); the overlay is redrawn only when a new sketch arrives.
- `[run] progress_preview` = `last` (default) | `run` | `best` | `off` (which one is shown first; off = no image, no
  sketches built). `[run] progress_preview_interval_s` (default 2.0) = how often the dialog asks for a new sketch.
- The post-run Preview is unchanged: it shows what Accept writes (the best).

## Tests
`engine/tests/last_preview.rs` (copper equal with sketches on/off at every thread count; plan sketches in the KiCad
frame follow the loop; the cycle count never goes back; the pick sketch is the pick at every hook point);
`tests/plugin/test_last_preview.py` (option, poll at the interval, each sketch handed over once, `live_svg`, predicted
score rows, the toggle); cost probe `harness/preview_cost.py`.

## Not built: Accept writes the highlighted one of the four bests (user 2026-11-19, waits for the lead)
The user asked that the score panel list the four kept bests (overall, fewest errors, shortest + fewest errors, fewest
vias + fewest errors) as clickable rows, the image follow the highlighted row, and Accept write it. Today: the four
bests are rows of the one variant table ([tw3-table.md](tw3-table.md)), plans until the end; after Accept only the
overall best is drawn (`DrawGate::why_not`); `Progress` has no per-role rows; the result carries the four bests'
scores (`bests`) but only the applied one's copper. Proposal kept for the decision:
- E1 `Progress.bests` = the table's four role rows; E2 role sketches; E3 `RouteJob.cancel(role)` draws and applies the
  row holding that role (one drawing after Accept, as today); E4 without Accept every candidate is drawn and the result
  carries the other drawn roles' items so the post-run Preview can switch.
- P1 selectable role rows (the OK button's tip names what it writes), P2 the Preview shows predicted -> drawn.
- Open: after Accept draw only the highlighted row (fast) or all four (so the Preview can switch)? If the highlighted
  plan draws worse than predicted: write it with a loud warning (proposed) or fall back to the overall best?
