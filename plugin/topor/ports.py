"""Ports of the plugin core: ``BoardPort`` (everything that touches KiCad) and ``UiPort`` (everything the
user sees). The core (preflight / run / apply) depends only on these Protocols, so it runs headless against
``FakeBoard`` / ``ScriptedUi`` (fake.py) and for real against ``IpcBoard`` (ipc.py) / the wx UI (B9).

No pcbnew (M4-R1). Dataclass construction is O(1); containers are plain lists / dicts.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Protocol, runtime_checkable

from .config import Config
from .findings import Finding  # re-exported: the one Finding type of the plugin

__all__ = ["Finding", "Pt", "PadRef", "Selection", "NetClassValues", "CommitRequest", "CommitResult",
           "RunSummary", "Decision", "Progress", "DialogState", "Report", "BoardPort", "UiPort"]

Pt = tuple  # (x_nm, y_nm)


@dataclass(frozen=True)
class PadRef:
    """A pad named by footprint reference and pad number (as in ``model["pads"]``)."""
    ref: str
    number: str


@dataclass
class Selection:
    """What is selected in the KiCad PCB editor. `area` is the outline of a selected rule-area zone or
    polygon shape (nm points), else None."""
    pads: list = field(default_factory=list)  # list[PadRef]
    footprints: list = field(default_factory=list)  # references
    tracks: list = field(default_factory=list)  # uuids (straight + arc)
    vias: list = field(default_factory=list)  # uuids
    area: list | None = None  # list[Pt] | None

    @property
    def empty(self) -> bool:
        return not (self.pads or self.footprints or self.tracks or self.vias or self.area)


@dataclass(frozen=True)
class NetClassValues:
    """Net-class values in nm; ``None`` = the class does not set it (KiCad then uses the default class)."""
    name: str
    clearance: int | None = None
    track_width: int | None = None
    via_diameter: int | None = None
    via_drill: int | None = None


@dataclass
class CommitRequest:
    """One undo step: delete `remove_uuids`, create `items` (engine item dicts, as RouteResult.items),
    push with `message`. `group` = also put the new items into their ``group`` (``topor`` /
    ``topor-partial``) when the port can."""
    remove_uuids: list = field(default_factory=list)
    items: list = field(default_factory=list)
    message: str = "Topor: route"
    group: bool = True
    #: zone uuid -> filled polygons KiCad's filler made for the routed copy (``toporlib.pcbfile.parse_zone_fills``
    #: shape), written into the zones in the same undo step (``run.commit_fills``); empty = fills untouched
    zone_fills: dict = field(default_factory=dict)


@dataclass
class CommitResult:
    removed: int = 0
    created: int = 0
    created_ids: list = field(default_factory=list)  # uuids of the created items, input order
    grouped: bool = False  # new items were put into their topor group
    notes: list = field(default_factory=list)  # report lines (e.g. why grouped is False)
    #: uuids of the zones in ``CommitRequest.zone_fills`` whose fill was NOT written (no zone with that uuid on the
    #: live board, or a layer KiCad does not know); empty = every fill was written
    fills_not_applied: list = field(default_factory=list)


@dataclass
class RunSummary:
    """Header line of the pre-flight dialog (46 wireframe §2)."""
    connections: int = 0
    nets: int = 0
    layers: int = 0
    engine_version: str = ""
    board: str = ""  # board name for the dialog titles
    has_selection: bool = False  # the KiCad selection contains footprints (enables the scope radios)
    grid_line: str = ""  # the KiCad grid the run would use (grid.describe), shown next to the grid-snap tick
    connections_by_scope: dict = field(default_factory=dict)  # "whole"|"between"|"touching" -> count (live header)


@dataclass
class Decision:
    """Pre-flight answer. ``overrides`` holds any of ``scope_mode, existing_copper, respect_locked,
    timeout_s, timeout_clock`` ([run] key -> value) and ``drawing_style`` ([drawing] style); ``save_to_toml`` persists them.
    ``use_defaults``: the ``section.key`` of the pinned topor.toml lines (CFG_PINNED_OLD_DEFAULT, CFG_DEPRECATED_KEY)
    to comment out, so the run uses the current default (user 2026-11-17, "Use the current default")."""
    proceed: bool
    accepted_codes: tuple = ()
    overrides: dict = field(default_factory=dict)
    save_to_toml: bool = False
    use_defaults: tuple = ()


@dataclass
class Progress:
    """Python mirror of the engine's ``control::Progress`` (JSON of ``RouteJob.progress()``)."""
    phase: str = ""
    iteration: int = 0
    routed: int = 0
    total: int = 0
    vias: int = 0
    elapsed_s: float = 0.0  # router time so far (what run.timeout_s limits); the run flow fills it in
    stage: str = ""  # engine: what the topological core does now ("drawing the traces", ...)
    round: int = 0  # engine: whole-route round now running, 0 = unknown
    rounds: int = 0  # engine: most rounds ([optimize] rounds)
    wall_s: float = 0.0  # plugin: wall time since the run started (KiCad DRC and preview included)
    cpu_s: float = 0.0  # plugin: CPU seconds of the engine jobs so far, all threads summed (what timeout_clock = cpu limits)
    measure_s: float = 0.0  # engine: seconds of measurements outside the time limit (M1 compass cut test), left out of cpu_s's limit
    limit_s: float | None = None  # plugin: the time limit in force (seconds on the run's clock, 0 = none); None = unknown
    # time-limit-fix r2 (user 2026-11-22: the limit is optimizing time, the final drawing is not counted): the engine
    # gives the job's optimizing seconds (its clock stands still in the final drawing), the drawing's seconds and
    # whether it draws; the run flow turns optimize_s into the run's (earlier jobs count in full) and fills
    # opt_cpu_s (the CPU seconds of optimizing, what timeout_clock = cpu limits)
    optimize_s: float = 0.0
    draw_s: float = 0.0
    drawing: bool = False
    opt_cpu_s: float = 0.0
    # M-B0 (iterations like TopoR): "Routes stable" (the gain of the best result over the last
    # [optimize] loop_stable_window rounds is below stable_gain_pct in every run), that gain (None before a
    # full window), the best of N runs and the best result so far (what Accept keeps).
    stable: bool = False
    gain_pct: float | None = None
    runs: int = 0
    runs_stable: int = 0
    best_routed: int = 0
    best_total: int = 0
    best_length_mm: float = 0.0
    best_vias: int = 0
    best_run: int = 0
    best_violations: int = 0  # M-B1 never drop: rule violations of the best result's copper
    # Score display (user 2026-11-11): the best's score in the pick order ([optimize] pick: errors, open, vias,
    # length, shrinkages) and its round; the round judged last (any run) with the same criteria, how it compares
    # with the best ("new best" | "tie" (same score, the best now: ties go to the lower run) | "worse" | "same" |
    # "better"; "" = none yet), the criterion that decides
    # ("errors" | "open" | "vias" | "length" | "shrinkages" | "score" | "area"; "" = none) and last minus best on
    # it (count, mm or mm²); the rounds ended so far and the log lines of the last ones (round_lines[i] is round
    # number rounds_ended - len(round_lines) + i + 1), which the run flow writes to log.txt once each.
    best_errors: int = 0
    best_open: int = 0
    best_shrinkages: int = 0
    best_round: int = 0
    last_run: int = 0
    last_round: int = 0
    last_errors: int = 0
    last_open: int = 0
    last_violations: int = 0
    last_vias: int = 0
    last_length_mm: float = 0.0
    last_shrinkages: int = 0
    last_routed: int = 0
    last_vs_best: str = ""
    last_decider: str = ""
    last_delta: float = 0.0
    rounds_ended: int = 0
    round_lines: list = field(default_factory=list)
    # sync-wait: TopoR loop cycle lines logged so far over all runs and the last ones (cycle_lines[i] is line number
    # cycles_logged - len(cycle_lines) + i + 1): one per loop cycle (run, cycle, wall, cycle time, table wait, slot
    # wait, errors) and one per loop end (the compute slots' idle share); the run flow writes each to log.txt once.
    cycles_logged: int = 0
    cycle_lines: list = field(default_factory=list)
    # M2.TL soft time limit (engine): the limit has passed and the step that runs finishes ([run] timeout_mode =
    # soft); the step that ran then; the dialog's line ("time limit reached, waiting for the current step to finish
    # (<step>); press Accept to stop now and keep the best").
    limit_reached: bool = False
    limit_step: str = ""
    notice: str = ""
    # last-preview (user 2026-11-19, "I would like the last round result to be displayed"; engine control::Progress):
    # the TopoR loop cycle that finished last (any run; cycle 0 = the initial plan) with its own state's PREDICTED
    # score (the plan, nothing drawn) and the restarts of that run's loop so far; the loop cycles finished over all
    # runs (never goes back: the dialog's count); when the judged round ended (s since the job started); the run whose
    # own pick changed last ("Last run": its cycle, "plan" = predicted / "copper" = drawn, its score); per run the
    # cycle its pick came from; whether the best is predicted ("plan") or drawn ("copper"); the sketches published.
    loop_run: int = 0
    loop_cycle: int = 0
    loop_restarts: int = 0
    loop_at_s: float = 0.0
    loop_errors: int = 0
    loop_open: int = 0
    loop_violations: int = 0
    loop_vias: int = 0
    loop_length_mm: float = 0.0
    loop_shrinkages: int = 0
    cycles_total: int = 0
    last_at_s: float = 0.0
    runbest_run: int = 0
    runbest_cycle: int = 0
    runbest_at_s: float = 0.0
    runbest_kind: str = ""
    runbest_errors: int = 0
    runbest_open: int = 0
    runbest_violations: int = 0
    runbest_vias: int = 0
    runbest_length_mm: float = 0.0
    runbest_shrinkages: int = 0
    pick_cycles: list = field(default_factory=list)
    best_kind: str = ""
    sketch_seq: int = 0
    # pause-button (user 2026-11-26): the engine job is paused (the dialog's Pause) and the seconds it was paused so
    # far (engine: its clock left them out; the run flow leaves them out of elapsed_s); `pausable` (plugin): Pause can
    # act now (an engine job or a kicad-cli step runs), else the dialog greys the button out
    paused: bool = False
    paused_s: float = 0.0
    pausable: bool = False
    # error-kinds (user 2026-11-29: "if there are hidden variables they need to be included in the UI table"): the
    # engine's score rows (control::ScoreRow: errors = the ranked count, kinds [short, hole, clearance, edge, width],
    # shorts, open, vias, length_mm, necking, area_mm2, score, shrinkages, violations, penalty) of the best, the last
    # judged round, the last loop round and the last run's pick ({} = none yet); the kind that decided when
    # the ranked errors did; the kind weights in force
    best_score: dict = field(default_factory=dict)
    last_score: dict = field(default_factory=dict)
    loop_score: dict = field(default_factory=dict)
    runbest_score: dict = field(default_factory=dict)
    last_decider_kind: str = ""
    error_weights: list = field(default_factory=list)

    _INT = ("best_errors", "best_open", "best_shrinkages", "best_round", "last_run", "last_round", "last_errors",
            "last_open", "last_violations", "last_vias", "last_shrinkages", "last_routed", "rounds_ended",
            "loop_run", "loop_cycle", "loop_restarts", "loop_errors", "loop_open", "loop_violations", "loop_vias",
            "loop_shrinkages", "cycles_total", "runbest_run", "runbest_cycle", "runbest_errors", "runbest_open",
            "runbest_violations", "runbest_vias", "runbest_shrinkages", "sketch_seq", "cycles_logged")
    _SCORE = ("best_score", "last_score", "loop_score", "runbest_score")
    _FLOAT = ("loop_at_s", "loop_length_mm", "last_at_s", "runbest_at_s", "runbest_length_mm", "paused_s")

    @staticmethod
    def from_json(d: dict) -> "Progress":
        g = d.get("gain_pct")
        return Progress(str(d.get("phase", "")), int(d.get("iteration", 0)), int(d.get("routed", 0)),
                        int(d.get("total", 0)), int(d.get("vias", 0)), float(d.get("elapsed_s", 0.0)),
                        str(d.get("stage", "") or ""), int(d.get("round", 0) or 0), int(d.get("rounds", 0) or 0),
                        stable=bool(d.get("stable", False)), gain_pct=None if g is None else float(g),
                        measure_s=float(d.get("measure_s", 0.0) or 0.0),
                        optimize_s=float(d.get("optimize_s", 0.0) or 0.0),
                        draw_s=float(d.get("draw_s", 0.0) or 0.0), drawing=bool(d.get("drawing", False)),
                        runs=int(d.get("runs", 0) or 0), runs_stable=int(d.get("runs_stable", 0) or 0),
                        best_routed=int(d.get("best_routed", 0) or 0), best_total=int(d.get("best_total", 0) or 0),
                        best_length_mm=float(d.get("best_length_mm", 0.0) or 0.0),
                        best_vias=int(d.get("best_vias", 0) or 0), best_run=int(d.get("best_run", 0) or 0),
                        best_violations=int(d.get("best_violations", 0) or 0),
                        last_length_mm=float(d.get("last_length_mm", 0.0) or 0.0),
                        last_vs_best=str(d.get("last_vs_best", "") or ""),
                        last_decider=str(d.get("last_decider", "") or ""),
                        last_delta=float(d.get("last_delta", 0.0) or 0.0),
                        round_lines=[str(x) for x in (d.get("round_lines") or [])],
                        cycle_lines=[str(x) for x in (d.get("cycle_lines") or [])],
                        limit_reached=bool(d.get("limit_reached", False)),
                        limit_step=str(d.get("limit_step", "") or ""), notice=str(d.get("notice", "") or ""),
                        runbest_kind=str(d.get("runbest_kind", "") or ""), best_kind=str(d.get("best_kind", "") or ""),
                        pick_cycles=[int(x) for x in (d.get("pick_cycles") or [])],
                        paused=bool(d.get("paused", False)),
                        last_decider_kind=str(d.get("last_decider_kind", "") or ""),
                        error_weights=[float(x) for x in (d.get("error_weights") or [])],
                        **{k: dict(d.get(k) or {}) for k in Progress._SCORE},
                        **{k: float(d.get(k, 0.0) or 0.0) for k in Progress._FLOAT},
                        **{k: int(d.get(k, 0) or 0) for k in Progress._INT})


@dataclass
class DialogState:
    """The progress dialog's stop / pause / stable / limit state (PY-9: was eight attributes of the dialog plus a
    latch in WxUi), wx-free so its rules are tested without a display. The rules, one method each: Accept and Cancel
    are the two stop requests; the first press stops the run (``stopped_at``) and ends a pause; Cancel after Accept
    still drops the run (``discarded``); ``ok_at_press`` is what the press read (stable at Accept; False for Cancel;
    None = no press); Pause acts only while a step that can pause runs and before a stop; stable never goes back.
    O(1) per call."""
    limit_editable: bool = True  # the routing run's dialog: the user may change the time limit
    stopped_at: float | None = None  # monotonic time of the first press (Accept or Cancel); None = running
    accepted: bool = False  # Accept: stop and take the best so far
    discarded: bool = False  # Cancel: stop at once, take nothing (also after an Accept, which it overrides)
    ok_at_press: bool | None = None  # verify-sl3 F2: the routes were stable at the press (latched)
    stable: bool = False  # M-B0: "Routes stable" was seen
    pausable: bool = False  # pause-button: a step that can pause runs (an engine job, a kicad-cli step)
    paused_at: float | None = None  # monotonic time Pause was pressed; None = not paused
    limit_request: float | None = None  # a limit change the run flow has not taken yet

    @property
    def stopped(self) -> bool:
        return self.stopped_at is not None

    @property
    def paused(self) -> bool:
        return self.paused_at is not None

    def _stop(self, now: float) -> None:
        self.paused_at = None
        self.stopped_at = now

    def accept(self, now: float) -> bool:
        """Accept: True when it stopped the run (not after an earlier press)."""
        if self.stopped:
            return False
        self.ok_at_press = self.stable  # full pour stitching in the engine for a stable end
        self.accepted = True
        self._stop(now)
        return True

    def cancel(self, now: float) -> bool:
        """Cancel: True when it changed anything (not after an earlier Cancel); after an Accept it keeps the Accept's
        press time and latch."""
        if self.discarded:
            return False
        if not self.stopped:
            self.ok_at_press = False
            self._stop(now)
        self.discarded = True
        return True

    def set_stable(self, stable: bool) -> bool:
        """True when the routes turned stable now (stable never goes back within a run)."""
        if stable and not self.stable:
            self.stable = True
            return True
        return False

    def set_pausable(self, pausable: bool) -> bool:
        """A step that can pause runs (or not); when none runs any more the pause is over. True when that ended a
        pause."""
        self.pausable = pausable and not self.stopped
        if not self.pausable and self.paused:
            self.paused_at = None
            return True
        return False

    def toggle_pause(self, now: float) -> bool:
        """Pause <-> Resume; nothing after Accept / Cancel or while no step that can pause runs. True when it
        toggled."""
        if self.stopped or not self.pausable:
            return False
        self.paused_at = None if self.paused else now
        return True


@runtime_checkable
class Report(Protocol):
    """Run report (B8). The ports need the summary block and the report folder (preview shows and opens it)."""
    dir: Path

    def summary_lines(self) -> list: ...


class BoardPort(Protocol):
    def project_dir(self) -> Path: ...
    def board_name(self) -> str: ...

    def save_copy(self, dst_dir: Path) -> Path:
        """Like ``Board.save_as(dst/name, overwrite=True, include_project=True)``: the live board
        and its project files (.kicad_pro / .kicad_dru) in `dst_dir`; returns the .kicad_pcb path."""

    def selection(self) -> Selection: ...
    def read_model(self, rules: dict, pcb_copy: Path, *, layer_roles: dict | None = None) -> dict:
        """BoardModel dict. `layer_roles` = ``cfg.layer_roles`` (copper layer name -> role); ports whose model
        is fixed (FakeBoard) ignore it."""

    def netclasses(self) -> tuple:
        """(class name -> NetClassValues, net name -> class name)."""

    def net_codes(self) -> dict | None:
        """Net name -> code of the board's ONE net list, used for the rules' ``per_net`` keys and the model's
        ``nets`` (gate review MINOR 13); None = the port's model carries its own codes (FakeBoard), the rules
        then derive them from :meth:`netclasses`."""

    def fingerprint(self) -> str:
        """Cheap board fingerprint (item counts + a hash of track / via uuids + positions and footprint
        references + positions + orientations). The run flow takes it at the start and again right before the
        commit; a difference means the board was edited during the run (BOARD_CHANGED_DURING_RUN)."""

    def commit(self, req: CommitRequest) -> CommitResult: ...
    def refill_zones(self) -> None: ...
    def run_action(self, action: str) -> None: ...


class UiPort(Protocol):
    def first_run_notice(self, toml_path: Path) -> None: ...
    def preflight(self, findings: list, summary: RunSummary, cfg: Config) -> Decision: ...

    def progress(self, p: Progress) -> bool:
        """Called every ~0.25 s; return False to stop the run. The interactive progress dialog has two buttons for the
        whole run: Accept stops the run and takes the best result so far (the post-run flow follows: DRC, preview,
        commit); Cancel stops at once and takes nothing (``stop_discards``). Both make this return False."""

    # Optional (the wx UI only; run_gui calls it before the KiCad connection, the first real window closes it):
    #   def splash(self, status: str, version: str | None = None) -> None:
    #       """The start-up splash (logo, name, version, status line): opened by the first call, later calls
    #       change the status line."""

    # Optional (the interactive progress dialog only; UIs without it are judged by the progress they returned False on):
    #   def ok_at_press(self) -> bool | None:
    #       """Whether the routes were stable when the stop button was pressed (True = Accept at "Routes stable",
    #       False = Accept before it, or Cancel), or None when it was not pressed. A press is handled at the next
    #       ``progress`` call, whose progress may already say stable: this is what the user saw, and what the run flow
    #       sends to the engine."""
    #   def stop_discards(self) -> bool:
    #       """True once the user pressed Cancel (sticky, also after an Accept): the run flow stops the engine job
    #       without waiting for it, discards whatever it returns and ends the run "cancelled" with the board untouched
    #       (no tracks, vias or zone changes). False = Accept (the best so far is taken) or no press. Asked after every
    #       ``progress`` call and before the commit; a UI without it never discards."""

    # Optional (the interactive progress dialog only, pause-button; headless UIs leave it out and never pause):
    #   def pause_wanted(self) -> bool:
    #       """True while the user wants the run paused (the dialog's Pause, until Resume, Accept or Cancel). The run
    #       flow asks after every ``progress`` call and pauses / resumes the engine job (``RouteJob.pause`` / ``resume``:
    #       no CPU, its clock stands still) or the kicad-cli step (SIGSTOP / SIGCONT, its timeout stands still)."""

    # Optional (the interactive progress dialog only; headless UIs leave it out, so their limit stays fixed):
    #   def time_limit_request(self) -> float | None:
    #       """A new time limit the user set during the run (seconds on the run's clock, 0 = no limit), or None.
    #       The run flow polls it after every ``progress`` call, applies it and reports it in ``Progress.limit_s``."""

    # Optional (the interactive progress dialog only, last-preview; headless UIs leave them out, so the engine never
    # builds a sketch for them):
    #   def preview_wanted(self) -> str | None:
    #       """Which sketch the board image shows now ("last" | "run" | "best"), None = no image ([run]
    #       progress_preview = off). Asked after every ``progress`` call."""
    #   def preview_interval_s(self) -> float:
    #       """[run] progress_preview_interval_s: how often the run flow asks the engine for a new last-round sketch."""
    #   def set_board(self, model: dict) -> None:
    #       """The engine model of the run (KiCad frame): the board image's fixed part (outline, pads, copper)."""
    #   def sketch(self, kind: str, sketch: dict) -> None:
    #       """A new sketch of `kind` (the engine's control::Sketch JSON: run, cycle, kind plan|copper, seq, items)."""

    def preview(self, png: Path, report: Any) -> bool:
        """Show the result; True = Accept (apply to the board), False = Reject. No "finished" window follows either
        way (user 2026-11-19): a run without copper or a step that failed after the commit goes through ``error``."""

    def error(self, finding: Finding) -> None: ...

    def set_context(self, board: str | None = None, report_dir: Any = None, log_path: Any = None,
                    versions: dict | None = None) -> None:
        """Board name, report folder, log.txt path and version strings the dialogs show; the run flow calls
        it before ``preview`` / ``error``."""
