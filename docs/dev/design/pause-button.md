# pause-button: a Pause in the progress dialog (cooperative pause gate in the run's clock)

User request 2026-11-26: a Pause button next to Accept and Cancel. Pause frees the CPU mid-run, Resume goes on with
the same run, paused time counts toward no timer, and the copper is the same with and without a pause. Built
(branch pause-button). User side: [operate.md](../../user/operate.md#progress-and-cancel). Code: `control/limit.rs`
(`Clock::pause`, `resume`, `hold`, `now`), `py.rs` (`RouteJob.pause`, `resume`, `paused`), `plugin/topor/run.py`,
`ui_wx.py`.

## Why not a process signal
The engine runs in the plugin's own Python process (`topor_engine.route_async`, a pyo3 call; `RouteJob` = a Rust job
thread plus rayon, crew and scoped workers), and the wx dialog runs on the main thread of that process (run.py polls
`job.progress()` every 0.25 s). SIGSTOP would stop the dialog too. Only the kicad-cli phases (pre-flight DRC, the DRC
loop, the preview export) are subprocesses: there Pause stops the running `kicad-cli` with SIGSTOP and Resume sends
SIGCONT (never to the plugin itself); `kicad_cli_timeout_s` leaves the stopped time out. Between steps the button is
greyed out (`Progress.pausable`).

## Mechanism
- `TimeLimit`'s clock (shared by every run of a call, reachable from every stop test) has a pause gate: one
  `AtomicU64` that holds either the frozen clock value (with a frozen bit) or the paused total, plus a
  `Mutex` / `Condvar`. A reader never sees a torn pair. `pause()` freezes the clock, `resume()` thaws it and wakes the
  waiters; both O(1) and idempotent.
- `hold()`: one relaxed load when not paused; while paused, `wait_timeout(100 ms)` until resumed. It is called at the
  stop tests the work threads already run: `RunControl::is_cancelled`, `is_discarded`, `limit_reached`, `over_limit`,
  `control::stop_requested` (P3/P4 moves and refinements), `control::cancelled` (the projection) and the drawing's
  ERBS test. Never inside `TimeLimit`'s own reads or under the progress lock; the Python poll reads `snapshot` without
  `hold()`, so the dialog never blocks. Pool workers finish their short unit and go idle: the same latency Cancel
  relies on (`engine/tests/cancel_latency.rs`).
- A stop ends a pause: Accept (`request_stop`) and Cancel (`request_discard`) resume first; the job's end and drop do
  too, so a pause never outlives its job.

## How the timers freeze
- The run's clock is `wall - paused` and stands still while frozen. `TimeLimit::now()` = start + clock, and every
  instant inside `TimeLimit` uses it: deadline, passed, elapsed / optimize seconds, drawing seconds, the grace and the
  drawing bound, the cap, harden, the soft-step wait ([limit-wait.md](limit-wait.md)).
- The core's instants compared with limit instants use `ctl.limit.now()`: route_round's `t0`, its 1 s floor and
  `limit_cut`; the loop's start, deadline and over test; the drawing's start (the drawing bound); ERBS's expiry. Other
  instants (profile and log figures) stay on the wall clock. The loop's own clocks are work counts, not time.
- Plugin: `Progress.paused` and `paused_s`; router time = `router_before + (now - job_t0) - paused_s`, so the live
  limit handed to the job stays on the job's clock. The CPU clock does not move while paused; the run's total wall time
  keeps counting.

## UI
`[Pause]` sits left of `[Cancel] [Accept]` (Alt+P, tab order before Cancel), enabled only while a step that can pause
runs; it toggles to Resume. While paused the phase line says "Paused m:ss: no CPU used, the time limit stands still.
Resume goes on." `UiPort.pause_wanted()` is optional (headless UIs have none; ScriptedUi has a script); run.py syncs it
to `job.pause()` / `job.resume()` at each poll and logs one line per Pause and Resume.

## Invariants and tests
- I1 same copper paused or not; I2 no CPU and no timer while paused; I3 a stop always ends the pause; I4 the dialog
  never blocks.
- `engine/tests/pause.rs` (own binary): copper hash with and without pauses at several phases on eprom; process CPU
  about 0 over 1 s after a 1 s settle; a 2 s limit with a 3 s pause still stops by run time; Accept and Cancel while
  paused within the cancel-latency bound. control.rs unit tests for the clock algebra.
- `tests/plugin/test_pause.py` (ScriptedUi + real engine): router time leaves the pause out; Accept and Cancel work
  while paused; the label toggles.
- Probe: `engine/examples/pause_probe.rs` (how soon a Pause frees the CPU). GUI check in Xephyr :6:
  `harness/gui_e2e.py --pause-at S --resume-after S`.
