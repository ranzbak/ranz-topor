"""The run flow (B5): ``save_as`` copy -> rules -> model -> pre-flight -> rip plan -> route (progress, cancel) ->
DRC loop on the copy -> SVG preview -> Accept = one commit / Reject = nothing -> report folder.

``run(port, ui, cfg, engine, *, tmp_root)`` never touches the live board except in the Accept branch, which is
exactly one ``port.commit`` (= one undo step), followed only on request by ``refill_zones``
(``run.refill_after_accept``, default true; false: the user presses B) and the KiCad cleanup / teardrop actions, each its
own undo step (ruling C28); a failure after the commit keeps ``accepted`` + POST_COMMIT_STEP_FAILED (C30). Every
board that is judged or rendered derives from the ``save_as`` copy (live, including unsaved edits), never from
the file on disk (Review Focus 2). No pcbnew (M4-R1).

Seams (plug-in points for the later tasks; each is a plain function here):
    * ``preflight_findings``        B6: replace / extend with the full pre-flight checks (messages.py codes).
    * ``connection_estimate``       B6: exact connection counts per scope for ``RunSummary``.
    * ``rip_plan`` / ``filter_model``   B7: scope-aware rip list (scope, priorities, do_not_touch) and the model
                                    filtered by it.
    * ``build_options``             B7: net_priority / exclude_nets / ignore_pads / scope are added here (only
                                    keys the engine's ``default_options`` knows are passed).
    * ``report.RunReport``          B8: the full report (the run fills ``report.facts``; ``write`` is the only
                                    call made on it besides ``summary_lines`` / ``set_outcome``).
    * ``apply_accepted_findings``   B6: persists accepted PAD_OUTSIDE_BOARD / DRILL_OUTSIDE_FILTER choices.
    * ``apply_via_fallback``        Q-b / ruling C27: VIA_NOT_SET_UP -> ``vias.fallback_*`` written into the
                                    engine's via rules (before read_model, and into the model's own rules).

Complexity: O(1) rounds of kicad-cli (original DRC, ripped DRC when copper is ripped, one DRC per router round
(<= drc_loop_cap), two SVG exports) around one engine run; the python glue is O(len(board text) + items) per
round (pcbfile edits, JSON). Progress polling is O(run time / 0.25 s).
"""

from __future__ import annotations

import json
import math
import os
import re
import statistics
import tempfile
import time
import traceback
import uuid as _uuid
from dataclasses import asdict, dataclass, field, replace
from datetime import datetime
from pathlib import Path

from toporlib import compass as compass_mod
from toporlib import drcloop, pcbfile
from toporlib import rules as rules_mod
from toporlib import edge_zero as edge_zero_mod
from toporlib.drc import classify, new_routing, run_drc
from toporlib.drcloop import DrcJudgement
from toporlib import kicad_cli
from toporlib.kicad_cli import KicadCliCancelled, KicadCliTimeout

from . import grid as grid_mod
from . import messages
from . import preflight as preflight_mod
from . import postrun, runlock
from . import preview as preview_mod
from . import probe as probe_mod
from .config import (CONFIG_NAME, PINNED_LINE_CODES, Config, cache_root, comment_out_key, load_config, toml_value,
                     update_config)
from .findings import Finding
from .layers import resolve_layer_roles
from .pourreach import dangling_ends, pour_reach
from .priority import net_priorities
from .ports import BoardPort, CommitRequest, CommitResult, Decision, Progress, RunSummary, Selection, UiPort
from .report import RunReport, _num, before_stats_from_model, build_report, limit_text, time_limit_text, wait_log_text
from .schema import CURRENT_VERSION, SETTINGS_BY_KEY
from .scope import connections_by_scope, do_not_touch_nets, rip_plan, scope_from_selection

ACTION_CLEANUP = "pcbnew.GlobalEdit.cleanupTracksAndVias"
ACTION_TEARDROPS = "pcbnew.GlobalEdit.editTeardrops"
POLL_S = 0.25
NO_BUDGET_S = 1.0e9  # timeout_s = 0: the DRC loop gets no budget cut; drc_loop_cap still bounds it
_ROUTE_OVERRIDES = ("scope_mode", "existing_copper", "respect_locked", "timeout_s", "timeout_clock", "drawing_style",
                    "grid_snap")
#: pre-flight override -> (section, key) in topor.toml; the others are [run] keys of the same name
_OVERRIDE_KEY = {"drawing_style": ("drawing", "style"), "grid_snap": ("drawing", "grid_snap")}


class BoardChanged(RuntimeError):
    """The board's fingerprint differs from the start of the run (-> BOARD_CHANGED_DURING_RUN, nothing committed)."""


@dataclass
class RunOutcome:
    """Result of one run. `status`: aborted_preflight | cancelled | rejected | accepted | error."""
    status: str
    report: RunReport | None = None
    commit: CommitResult | None = None
    report_dir: Path | None = None
    findings: list = field(default_factory=list)
    error: Finding | None = None
    routed: int = 0
    total: int = 0
    stop_reason: str | None = None
    cancelled: bool = False
    items: list = field(default_factory=list)  # the routed items (committed on Accept), group set
    ripped: list = field(default_factory=list)  # uuids removed on Accept
    replaced: list = field(default_factory=list)  # kept tracks the routed items merge in (removed on Accept too)
    model: dict | None = None  # the model as read from the port (before rip filtering)
    drc: dict | None = None  # toporlib.drc.classify of the final routed copy
    base_drc: object = None  # DrcReport of the ripped, unrouted copy
    orig_drc: object = None  # DrcReport of the untouched copy
    rounds: int = 0
    router_s: float = 0.0
    router_cpu_s: float = 0.0  # CPU seconds of this process during the engine jobs, all threads summed
    # time-limit-fix r2 (user 2026-11-22): what run.timeout_s limits, optimizing time (wall and CPU seconds: the
    # engine jobs up to the final drawing, earlier jobs in full), and the final drawing's wall seconds (not counted)
    optimize_s: float = 0.0
    optimize_cpu_s: float = 0.0
    draw_s: float = 0.0
    wall_s: float = 0.0
    work_dir: Path | None = None
    pcb_copy: Path | None = None
    refilled_pcb: Path | None = None  # kicad-cli refilled copy of the untouched board (original DRC, ruling C29)
    ripped_pcb: Path | None = None
    routed_pcb: Path | None = None
    via_fallback: dict | None = None  # apply_via_fallback info when VIA_NOT_SET_UP patched the engine rules
    #: the time limit of the routing: {"clock": wall|cpu, "start_s", "final_s" (0 = none), "changes": [{"at_s",
    #: "limit_s"}], "cap_s" (run.timeout_overrun_s in effect, None = no cap), "cap_hit" (it fired: the soft limit then
    #: acted as the hard one), "cut" (what the limit acting as hard cut: "plan" = a planning step, the kept plan was
    #: drawn in full; "drawing" = a step of the drawing (the traces: connections left unrouted; the via reduction; the
    #: pour stitching); "none"), "cut_steps" (the engine's names of the steps cut: plan, plane_stubs, drawing,
    #: via_reduction, stitching), plus mode / reached / step /
    #: overrun_s (M2.TL), wait_s (how long the soft step the limit fell in ran past it), cycle_dropped,
    #: grace_s / grace_hit (run.limit_grace_s, None = unbounded), draw_grace_s / draw_grace_hit / draw_grace_erbs
    #: (run.drawing_grace_s)}; changes are the user's, made in the
    #: progress dialog while the router ran (time_limit_text)
    time_limit: dict | None = None
    #: M1 compass (toporlib.compass.build): per violation class predicted vs drawn vs KiCad DRC, per connection
    compass: dict | None = None
    #: TW0 profile (TOPO_PROF=1 only): the engine's counters (engine ``topo::prof::report``) plus the plugin's own
    #: ``python`` split {before_s: run start to the engine job, job_s: the job, after_s: job end to run end, total_s}
    profile: dict | None = None


class _Log:
    """report_dir/log.txt, flushed per line. O(1) per line."""

    def __init__(self, path: Path):
        self.path = path
        self.t0 = time.monotonic()
        path.write_text("")

    def line(self, msg: str) -> None:
        with self.path.open("a") as f:
            f.write(f"[{time.monotonic() - self.t0:7.2f}s] {msg}\n")

    def exc(self) -> None:
        with self.path.open("a") as f:
            f.write(traceback.format_exc())


def round_log_lines(p: Progress, seen: int) -> list[str]:
    """log.txt lines of the rounds the engine ended since round number `seen` (``Progress.round_lines`` keeps the
    last few: one line per round, its score in the pick order and why it is or is not the best); a gap the
    engine's list no longer covers is said once. O(len(round_lines))."""
    lines = list(p.round_lines)
    first = p.rounds_ended - len(lines) + 1  # round number of lines[0]
    out = [f"round log: {first - seen - 1} round lines missed"] if first > seen + 1 else []
    out += [f"round ended: {ln}" for i, ln in enumerate(lines) if first + i > seen]
    return out


def cycle_log_lines(p: Progress, seen: int) -> list[str]:
    """log.txt lines of the TopoR loop cycles the engine logged since line number `seen` (``Progress.cycle_lines``
    keeps the last few: one line per loop cycle and one per loop end, sync-wait); a gap the engine's list no longer
    covers is said once. O(len(cycle_lines))."""
    lines = list(p.cycle_lines)
    first = p.cycles_logged - len(lines) + 1  # line number of lines[0]
    out = [f"loop cycle log: {first - seen - 1} cycle lines missed"] if first > seen + 1 else []
    out += [ln for i, ln in enumerate(lines) if first + i > seen]
    return out


# ---------------------------------------------------------------- seams
def preflight_findings(cfg: Config, config_findings, copy_text: str, *, model=None, rules=None, sel=None,
                       pro=None, orig_drc=None) -> list:
    """Pre-flight findings (B6, ``preflight.preflight``): config, format, layer roles + plane zones, vias,
    pads outside the outline, rules, copper, scope, defaults. Without `model` only the text-based checks run."""
    return preflight_mod.preflight(model or {}, rules or {}, cfg, sel or Selection(), orig_drc,
                                   list(config_findings), pcb_text=copy_text, pro=pro)


def connection_estimate(model: dict) -> tuple:
    """(connections, nets with >= 2 pads): spanning-tree estimate pads - 1 per net (``preflight.connection_count``)."""
    return preflight_mod.connection_count(model)



def filter_model(model: dict, ripped) -> dict:
    """The model the engine sees after the rip: ripped tracks / vias, dangling ends of ripped tracks and pour
    reach through ripped vias are gone. Does not modify `model`. O(model items)."""
    gone = set(ripped)
    if not gone:
        return model
    return {**model,
            "kept": [k for k in model.get("kept", []) if k["uuid"] not in gone],
            "vias": [v for v in model.get("vias", []) if v["uuid"] not in gone],
            "dangling_ends": [d for d in model.get("dangling_ends", []) if d.get("item") not in gone],
            "pours": [{**p, "vias": [u for u in p.get("vias", []) if u not in gone]} for p in model.get("pours", [])]}


# why `run.commit_fills` wrote no (or not every) zone fill: key -> text for the log and the finding
FILLS_SKIP_TEXT = {
    "no_copy": "the refilled copy of the routed result is missing",
    "other_items": "the refilled copy was judged for other items than the ones committed",
}


def _zone_fills_fix(cfg) -> str:
    """Fix text of ZONE_FILLS_SKIPPED: the catalogue fix, plus the refill_after_accept hint only while that setting is
    false (never tell the user to set what is already true). O(1)."""
    fix = messages.fix_for("ZONE_FILLS_SKIPPED")
    if not cfg.get("run", "refill_after_accept"):
        fix += " Or set run.refill_after_accept = true so Topor refills the zones after Accept."
    return fix


def _routed_fills(cfg, out, judged_items: list | None, log) -> tuple:
    """``run.commit_fills``: ``(fills, skip)``. `fills` = the zone fills of the kicad-cli refilled routed copy (the DRC
    round that judged exactly the items being committed, `judged_items`), keyed by zone uuid, for the Accept commit. `skip` = None when
    they are written or nothing was asked for; ``"off"`` when the user turned the setting off (the preview summary and the report
    already say to press B); a key of FILLS_SKIP_TEXT when the fills could not be had: then `fills` is empty and the caller
    reports it (finding + error dialog), never only the log. O(len(board text))."""
    if not cfg.get("run", "commit_fills"):
        return {}, "off"
    if out.routed_pcb is None or not Path(out.routed_pcb).is_file():
        log.line(f"zone fills not committed: {FILLS_SKIP_TEXT['no_copy']}")
        return {}, "no_copy"
    if judged_items is not None and [{k: v for k, v in it.items() if k != "group"} for it in judged_items] != \
            [{k: v for k, v in it.items() if k != "group"} for it in out.items]:
        log.line(f"zone fills not committed: {FILLS_SKIP_TEXT['other_items']}")
        return {}, "other_items"
    fills = {u: p for u, p in pcbfile.parse_zone_fills(Path(out.routed_pcb).read_text()).items() if not u.startswith("#")}
    log.line(f"zone fills of the refilled routed copy committed with the copper: {len(fills)} zones")
    return fills, None


def refill_pours(model: dict, refilled_text: str) -> dict:
    """The model with pour fills, pour reach (pads / vias) and dangling ends recomputed from a kicad-cli REFILLED
    copy: the ripped copy (harness order rip -> refill -> export, ruling C20) or, when nothing is ripped, the
    untouched copy refilled by the original DRC (ruling C29), so the engine never sees the live board's possibly
    stale fills. Zones are matched by uuid. A zone that the refilled file lists WITHOUT filled polygons on its
    layers keeps its old fill only as an obstacle (a superset of no copper) and reaches nothing (M4-R8: "not
    reached"; `warning` says so); a zone absent from the file keeps its model entry. Same functions as the IPC
    exporter (``topor.pourreach``; no kipy). O(F * (pads + vias))."""
    fills = pcbfile.parse_zone_fills(refilled_text)
    ids = {l["name"]: int(l["id"]) for l in model.get("layers", [])}
    pours = []
    for p in model.get("pours", []):
        polys = fills.get(p["uuid"]) or []
        fl = [{"layer": ids[q["layer"]], "outer": q["pts"], "holes": []} for q in polys
              if q["layer"] in ids and ids[q["layer"]] in p["layers"]]
        if not fl:
            if p["uuid"] in fills:  # refilled, but nothing filled: connects nothing
                pours.append({**p, "pads": [], "vias": [],
                              "warning": "no fill after the kicad-cli refill; old fill kept as obstacle, reaching nothing"})
            else:
                pours.append(p)
            continue
        rp, rv = pour_reach(p["net"], p["layers"], fl, model["pads"], model["vias"],
                            p.get("pad_connection", 1))
        pours.append({k: v for k, v in {**p, "fills": fl, "pads": rp, "vias": rv}.items() if k != "warning"})
    cu = [int(l["id"]) for l in model.get("layers", [])]
    return {**model, "pours": pours,
            "dangling_ends": dangling_ends(model["kept"], model["vias"], model["pads"], cu)}


def build_options(cfg: Config, engine, *, plan=None, rip=None, model=None, priorities=None) -> dict:
    """Engine options: ``cfg.engine_options()`` restricted to keys the engine knows, plus the plugin's own
    additions: ``scope`` (``plan.engine_scope``, scope.py), ``existing_copper`` (``rip.engine_existing_copper``:
    the plugin does the ripping, so only ``smooth`` is passed on), and, when the engine knows the key,
    ``net_priority`` (net name -> 1..3; the numbers are the engine tiers 1:1: 1 is routed first and pays the
    most per via, 3 is the normal tier, the plugin never produces 4), ``exclude_nets`` (``do_not_touch``
    expanded against `model`), ``ignore_pads`` (``REF.PAD`` strings exactly as stored in topor.toml, the
    engine's ``PadRef`` format) and ``pour_served`` (net name -> bool; non-boolean entries are dropped).
    O(#nets) for the expansion."""
    known = json.loads(engine.default_options())
    opts = {k: v for k, v in cfg.engine_options().items() if k in known}
    opts["existing_copper"] = rip.engine_existing_copper if rip is not None else "fixed"
    if isinstance(known.get("scope"), dict):
        if plan is not None:
            opts["scope"] = {**known["scope"], **plan.engine_scope}
        elif cfg.get("run", "unrouted_only"):
            opts["scope"] = {**known["scope"], "unrouted_only": True}
    excluded = sorted(do_not_touch_nets(model, cfg)) if model is not None else list(cfg.get("nets", "do_not_touch"))
    for key, val in (("exclude_nets", excluded), ("ignore_pads", list(cfg.get("nets", "ignore_pads"))),
                     ("net_priority", dict(priorities or {})),
                     ("pour_served", {str(k): v for k, v in dict(cfg.get("nets", "pour_served") or {}).items()
                                      if isinstance(v, bool)})):
        if key in known and val:
            opts[key] = val
    return opts


FACTORY_VIA_NM = (800_000, 400_000)  # KiCad's factory net class via (diameter, drill)


def apply_via_fallback(rules: dict, cfg: Config) -> tuple:
    """VIA_NOT_SET_UP (ruling C27): the rules with ``vias.fallback_diameter_mm`` / ``vias.fallback_drill_mm``
    written into the fields the engine reads for the via size (``NetRule.via_d`` / ``via_drill``, nm) of the
    default rule and of every per-net rule that carries the "not set up" size: KiCad's factory 0.8 / 0.4 mm or
    the default rule's own (pre-patch) size. A per-net size somebody set (another value) is kept. The board's
    minimums (``min_via_diameter`` / ``min_via_drill``) still apply (``clamped`` when they raise a value).
    The same size is also written to ``rules["via_fallback"]``, the field the engine's via rule
    (``engine/src/vias.rs`` ``via_sizes``) applies under the same condition (no pre-defined via, class at the
    factory size): the engine is the single place of truth, this function only makes the report and the
    ``NetRule`` sizes agree with it. Returns ``(new_rules, info)``; `rules` is not modified. O(#per-net rules)."""
    want_d = int(round(float(cfg.get("vias", "fallback_diameter_mm")) * 1_000_000))
    want_r = int(round(float(cfg.get("vias", "fallback_drill_mm")) * 1_000_000))
    d = max(want_d, int(rules.get("min_via_diameter") or 0))
    r = max(want_r, int(rules.get("min_via_drill") or 0))
    default = dict(rules.get("default") or {})
    unset = {FACTORY_VIA_NM, (default.get("via_d"), default.get("via_drill"))}
    per_net, n = {}, 0
    for k, nr in (rules.get("per_net") or {}).items():
        if (nr.get("via_d"), nr.get("via_drill")) in unset:
            per_net[k] = {**nr, "via_d": d, "via_drill": r}
            n += 1
        else:
            per_net[k] = nr
    info = {"diameter_nm": d, "drill_nm": r, "default_before": [default.get("via_d"), default.get("via_drill")],
            "per_net": n, "per_net_total": len(per_net), "clamped": (d, r) != (want_d, want_r)}
    return {**rules, "via_fallback": [d, r], "default": {**default, "via_d": d, "via_drill": r},
            "per_net": per_net}, info


def via_fallback_text(info: dict) -> str:
    """Report line for an applied via fallback. O(1)."""
    return (f"via fallback {info['diameter_nm'] / 1e6:g} / {info['drill_nm'] / 1e6:g} mm (diameter / drill) "
            f"applied to the default rule and {info['per_net']}/{info['per_net_total']} net rules (VIA_NOT_SET_UP"
            + (", raised to the board minimums" if info.get("clamped") else "") + ")")


def apply_accepted_findings(decision: Decision, findings: list, cfg: Config, toml_path: Path) -> Config:
    """Persist accepted PAD_OUTSIDE_BOARD (-> ``nets.ignore_pads``) and DRILL_OUTSIDE_FILTER (-> appended to
    ``vias.allowed_drills_mm``) choices with ``update_config``; returns the updated Config. (B6 owns the
    finding contents; here `Finding.items` hold the pad refs / drill sizes in mm.)"""
    changes: dict = {}
    for f in findings:
        if f.code not in decision.accepted_codes:
            continue
        if f.code == "PAD_OUTSIDE_BOARD":
            cur = list(changes.get(("nets", "ignore_pads"), cfg.get("nets", "ignore_pads")))
            changes[("nets", "ignore_pads")] = cur + [i for i in f.items if i not in cur]
        elif f.code == "DRILL_OUTSIDE_FILTER":
            cur = list(changes.get(("vias", "allowed_drills_mm"), cfg.get("vias", "allowed_drills_mm")))
            try:
                add = [float(i) for i in f.items]
            except (TypeError, ValueError):
                add = []
            changes[("vias", "allowed_drills_mm")] = cur + [d for d in add if d not in cur]
    if not changes:
        return cfg
    toml_path = Path(toml_path)
    if toml_path.is_file():
        update_config(toml_path, {f"{s}.{k}": v for (s, k), v in changes.items()})
    return cfg.with_values(changes)


def apply_use_defaults(decision: Decision, findings: list, cfg: Config, toml_path: Path) -> tuple[Config, list]:
    """The pre-flight dialog's "Use the current default" (user 2026-11-17): for every pinned line the user chose
    (``decision.use_defaults``, keys ``section.key`` of a CFG_PINNED_OLD_DEFAULT / CFG_DEPRECATED_KEY finding)
    comment the line out in topor.toml (``config.comment_out_key``) and run with the current default. Returns the
    Config and one CFG_DEFAULT_RESTORED note per line commented out. O(keys x lines)."""
    keys = {f.items[0] for f in findings if f.code in PINNED_LINE_CODES and f.items}
    chosen = [k for k in getattr(decision, "use_defaults", ()) if k in keys]
    toml_path = Path(toml_path)
    notes, changes = [], {}
    for full in chosen:
        sec, _, key = full.partition(".")
        line = comment_out_key(toml_path, full) if toml_path.is_file() else None
        s = SETTINGS_BY_KEY.get((sec, key))
        if s is not None:  # a pinned old default: the current default from now on (a deprecated key was ignored anyway)
            changes[(sec, key)] = s.default
        where = f"line {line} of {CONFIG_NAME}" if line else f"{CONFIG_NAME} (no active line found: nothing written)"
        now = f"the current default {toml_value(s.default)}" if s is not None else "nothing (the key is deprecated)"
        notes.append(Finding("CFG_DEFAULT_RESTORED", "info",
                             f"{full}: {where} commented out (Use the current default); this run uses {now}.",
                             "", (full,)))
    return (cfg.with_values(changes) if changes else cfg), notes


# ---------------------------------------------------------------- helpers
@dataclass
class _W:
    median_nm: int


_WIDTH = re.compile(r"\(width\s+([0-9.]+)\)")
_NET = re.compile(r'\(net\s+"((?:[^"\\]|\\.)*)"\)')


def widths_before(text: str) -> dict:
    """Median track width per net name of the copy's segments / arcs (rules: width_source existing_copper)."""
    by: dict = {}
    for s in pcbfile.find_items(text, ("segment", "arc")):
        chunk = text[s.start:s.end]
        w, n = _WIDTH.search(chunk), _NET.search(chunk)
        if w and n:
            by.setdefault(n.group(1), []).append(int(round(float(w.group(1)) * 1_000_000)))
    return {n: _W(int(statistics.median(v))) for n, v in by.items()}


def resolve_rules(port: BoardPort, pcb_copy: Path, copy_text: str, cfg: Config | None = None) -> dict:
    """Rules from the copy's .kicad_pro + .kicad_dru and the port's net classes (toporlib.rules: the board's KiCad
    configuration is the authority, a reported fallback only for a field it does not provide), under ``[rules]
    fab_profile`` of `cfg` (None: the default, ``"board"``). The ``per_net``
    keys use the port's ONE net-code table (``port.net_codes()``, the same the model is exported with; gate
    review MINOR 13); a port without one (FakeBoard: its model carries codes and rules) lets the resolver derive
    them from the net classes. O(N * R)."""
    pro_p, dru_p = pcb_copy.with_suffix(".kicad_pro"), pcb_copy.with_suffix(".kicad_dru")
    pro = json.loads(pro_p.read_text()) if pro_p.is_file() else {}
    dru = dru_p.read_text() if dru_p.is_file() else None
    classes, of = port.netclasses()
    codes = port.net_codes() if hasattr(port, "net_codes") else None
    cu = pcbfile.parse_layers(copy_text)
    n_cu = max(2, len(cu))
    return rules_mod.resolve_rules_from_project(pro, dru, netclass_of=of, classes=classes,
                                                widths_before=widths_before(copy_text), copper_layer_count=n_cu,
                                                net_codes=codes, layer_names={l["id"]: l["name"] for l in cu},
                                                fab_profile=fab_profile_of(cfg))


def edge_zero_of(cfg: Config | None) -> str:
    """``[rules] edge_clearance_zero`` of `cfg` (the default ``"zone_clearance"`` without one). O(1)."""
    return str(cfg.get("rules", "edge_clearance_zero")) if cfg is not None else edge_zero_mod.DEFAULT_MODE


def fab_profile_of(cfg: Config | None) -> str:
    """``[rules] fab_profile`` of `cfg` (the default ``"board"`` without one). O(1)."""
    return str(cfg.get("rules", "fab_profile")) if cfg is not None else rules_mod.DEFAULT_FAB_PROFILE


def attach_diff_pairs(model: dict, rules: dict, pcb_copy: Path, pro: dict, cfg: Config, netclass_of: dict) -> tuple:
    """D7: the board's differential pairs (``toporlib.diffpair``: KiCad's ``MatchDpSuffix`` plus ``[diffpair] pairs``)
    with their width, gap, via gap and rule limits, put into ``model["rules"]["diff_pairs"]`` for the engine.
    Returns (model, report lines). O(N x L + P x R)."""
    from toporlib import diffpair  # noqa: PLC0415

    dru_p = pcb_copy.with_suffix(".kicad_dru")
    dru = dru_p.read_text() if dru_p.is_file() else None
    codes = {n["name"]: int(n["code"]) for n in model.get("nets", []) if n.get("name") and int(n.get("code") or 0)}
    settings = {k: cfg.get("diffpair", k) for k in ("detect", "width_source", "gap_mm", "via_gap_mm", "via",
                                                       "gap_tolerance_mm", "max_uncoupled_mm", "skew_max_mm", "pairs")}
    settings.update({k: cfg.get("vias", k) for k in ("drill_grid_mm", "allowed_drills_mm")})
    mr = model.get("rules") or rules
    pairs, notes = diffpair.resolve_pairs(codes, pro=pro, dru_text=dru, netclass_of=netclass_of, rules=mr,
                                          settings=settings)
    if not pairs and not mr.get("diff_pairs"):
        return model, notes  # no pair: the model stays as read
    return {**model, "rules": {**mr, "diff_pairs": pairs}}, notes


PROJECT_EXTS = (".kicad_pro", ".kicad_dru")


def project_snapshot(pcb_copy: Path) -> dict:
    """The save_as copy's project files (``.kicad_pro`` / ``.kicad_dru``) as bytes, read ONCE right after the copy
    (drc-project-fix, 2026-11-19: a sibling job deleted the copy's dir mid-run and the DRC fell back to KiCad's
    built-in defaults). A file the copy has not is absent from the dict. O(size of the files)."""
    return {e: pcb_copy.with_suffix(e).read_bytes() for e in PROJECT_EXTS if pcb_copy.with_suffix(e).is_file()}


def _variant(src_pcb: Path, text: str, out_dir: Path, project: dict) -> Path:
    """`text` as `out_dir/<name>.kicad_pcb` next to the project files written from `project` (the in-memory
    :func:`project_snapshot`, never from a file that may be gone), so kicad-cli DRC applies the board's own
    .kicad_pro / .kicad_dru."""
    out_dir.mkdir(parents=True, exist_ok=True)
    for ext, data in project.items():
        (out_dir / src_pcb.with_suffix(ext).name).write_bytes(data)
    p = out_dir / src_pcb.name
    p.write_text(text)
    return p


def project_missing(pcb: Path, project: dict) -> list:
    """Names of the project files of `project` that the DRC copy `pcb` does not carry unchanged (missing or other
    bytes). Empty = the DRC provably runs under the board's project. O(size)."""
    bad = []
    for ext, data in project.items():
        f = pcb.with_suffix(ext)
        try:
            ok = f.read_bytes() == data
        except OSError:
            ok = False
        if not ok:
            bad.append(f.name)
    return bad


def _unique(path: Path) -> Path:
    if not path.exists() or not any(path.iterdir()):
        return path
    for i in range(2, 1000):
        cand = path.with_name(f"{path.name}-{i}")
        if not cand.exists():
            return cand
    return path


def _zone_reach(model: dict) -> float:
    r = [p.get("clearance", 0) + p.get("min_thickness", 0) for p in model.get("pours", [])]
    return 2.0 * max(r) if r else 1_000_000.0


def _ripup_notes(rr: dict) -> list:
    """Run-report note for the rip-up escalation (engine ``ripup`` report; none when nothing was ripped)."""
    rp = rr.get("ripup") or {}
    if not rp.get("total"):
        return []
    per = rp.get("rips_per_connection") or []
    pairs = rp.get("pairs_at_backstop") or []
    line = (f"rip-up: {rp['total']} rips, {sum(1 for n in per if n)} connections ripped, "
            f"max {rp.get('max_pair', 0)} per pair")
    if pairs:
        line += f"; backstop (max_per_pair) reached by {len(pairs)} pair(s): " + ", ".join(f"{a}->{b}" for a, b in pairs[:10])
    return [line]


def _via_relax_notes(rr: dict) -> list:
    """Run-report note for the via-relaxation pass (engine ``via_relaxation``; none when off / not run)."""
    v = rr.get("via_relaxation")
    return [f"via relaxation: {v}"] if v and v not in ("off", "not run") else []


def _profile_facts(out: RunOutcome) -> dict | None:
    """TW0: the engine's profile with the plugin's python split completed (after_s, total_s); None without one. O(1)."""
    p = out.profile
    if not p:
        return None
    py = dict(p.get("python") or {})
    if "before_s" in py:
        # a rejected run's result.json is written before wall_s is set (0): the split then ends at the job's end
        done = py["before_s"] + py.get("job_s", 0.0)
        py["total_s"] = round(max(out.wall_s, done), 3)
        py["after_s"] = round(max(0.0, out.wall_s - done), 3)
    return {**p, "python": py}


def _facts_result(status: str, out: RunOutcome, report: dict | None) -> dict:
    slim = {k: v for k, v in (report or {}).items() if k not in ("items", "profile")}
    return {"status": status, "routed": out.routed, "total": out.total, "stop_reason": out.stop_reason,
            "cancelled": out.cancelled, "rounds": out.rounds, "router_s": round(out.router_s, 3), "router_cpu_s": round(out.router_cpu_s, 3),
            "optimize_s": round(out.optimize_s, 3), "optimize_cpu_s": round(out.optimize_cpu_s, 3), "draw_s": round(out.draw_s, 3),
            "wall_s": round(out.wall_s, 3), "items": len(out.items), "ripped": len(out.ripped), "drc": out.drc,
            "findings": [asdict(f) for f in out.findings], "route": slim, "via_fallback": out.via_fallback,
            "time_limit": out.time_limit, "compass": out.compass, "profile": _profile_facts(out),
            "pcb_copy": str(out.pcb_copy) if out.pcb_copy else None}


# ---------------------------------------------------------------- the flow
def run(port: BoardPort, ui: UiPort, cfg: Config | None = None, engine=None, *, tmp_root: Path,
        now: datetime | None = None, config_findings=(), versions: dict | None = None) -> RunOutcome:
    """Run Topor on the board behind `port`; see the module doc. `cfg` None loads ``topor.toml`` from the
    project directory (first run: ``ui.first_run_notice``); `engine` defaults to ``topor_engine``.

    Returns a :class:`RunOutcome`; exceptions (not BaseException: the PyO3 panic is caught by ``app.main``) are
    shown with ``ui.error`` and give ``status == "error"`` (INTERNAL), except after a successful commit: then the status stays ``accepted`` with the POST_COMMIT_STEP_FAILED
    warning (ruling C30). A report folder that cannot be created / written is the REPORT_DIR_UNWRITABLE error
    before the board is read (ruling C32)."""
    t0 = time.monotonic()
    if engine is None:
        import topor_engine as engine  # noqa: PLC0415
    project_dir = Path(port.project_dir())
    board_name = Path(port.board_name()).stem
    findings = list(config_findings)
    if cfg is None:
        cfg, cf = load_config(project_dir)
        findings += cf
        for f in cf:
            if f.code == "CFG_CREATED":
                ui.first_run_notice(project_dir / CONFIG_NAME)
    ts = (now or datetime.now()).strftime("%Y%m%d-%H%M%S")
    ver = dict(versions or {})
    ver.setdefault("plugin", CURRENT_VERSION)
    ver.setdefault("engine", str(engine.version()) if hasattr(engine, "version") else "?")
    report_dir = cfg.report_dir_for(project_dir, board_name, ts)
    try:
        report_dir = _unique(report_dir)
        report_dir.mkdir(parents=True, exist_ok=True)
        log = _Log(report_dir / "log.txt")
    except OSError as e:  # ruling C32: an error dialog, never a silent end
        err = Finding("REPORT_DIR_UNWRITABLE", "error",
                      f"The report folder {report_dir} could not be created or written: {type(e).__name__}: {e}",
                      messages.fix_for("REPORT_DIR_UNWRITABLE"), (str(report_dir),))
        findings.append(err)
        ui.set_context(board=board_name, report_dir=None, log_path=None, versions=ver)
        ui.error(err)
        return RunOutcome("error", findings=findings, error=err, wall_s=time.monotonic() - t0)
    report = RunReport(report_dir, {"version": ver["engine"], "board": board_name, "timestamp": ts,
                               "versions": dict(ver)})
    out = RunOutcome("error", report=report, report_dir=report_dir, findings=findings)

    def ctx() -> None:
        ui.set_context(board=board_name, report_dir=report_dir, log_path=report_dir / "log.txt", versions=ver)

    lock = None
    if cfg.get("run", "single_instance"):
        try:
            lock = runlock.acquire(project_dir, board_name, cache_root(), report_dir=report_dir)
            if lock is None:
                log.line("run lock skipped: fcntl is not available on this platform")
            else:
                log.line(f"run lock taken: {lock.path}")
        except runlock.RunLockBusy as busy:
            return _abort_locked(busy, ui, out, report, log, ctx, t0)
        except runlock.RunLockUnavailable as e:  # never fatal: the run goes ahead unprotected, with a warning
            w = Finding("RUN_LOCK_UNAVAILABLE", "warning",
                        f"The run lock {e.path} could not be taken ({type(e.cause).__name__}: {e.cause}); "
                        "this run is not protected against a second start for the same project.",
                        messages.fix_for("RUN_LOCK_UNAVAILABLE"), (str(e.path),))
            findings.append(w)
            log.line("run lock unavailable: " + w.message)
    try:
        ctx()
        return _run(port, ui, cfg, engine, out, report, log, ctx, Path(tmp_root), project_dir, board_name, t0)
    except RunDiscarded:  # Cancel in the progress dialog: nothing applied, no error window
        log.line("cancelled by the user (Cancel): no result taken, the board is unchanged")
        out.cancelled = True
        out.items, out.replaced, out.commit = [], [], None
        out.wall_s = time.monotonic() - t0
        out.status = "cancelled"
        report.set_outcome("cancelled")
        try:
            report.write(result=_facts_result("cancelled", out, None))
        except Exception:  # noqa: BLE001
            log.exc()
        ctx()
        return out
    except Exception as e:  # noqa: BLE001 - reported, never crashes the host
        log.exc()
        log.line(f"error: {type(e).__name__}: {e}")
        out.wall_s = time.monotonic() - t0
        if out.commit is not None:  # ruling C30: the board WAS changed -> still accepted, with a warning
            w = post_commit_finding("a step after the commit", e)
            out.findings.append(w)
            out.status = "accepted"
            report.facts["post_commit_failed"] = report.facts.get("post_commit_failed", []) + [w]
            try:
                report.write(result=_facts_result("accepted", out, None))
            except Exception:  # noqa: BLE001
                log.exc()
            ctx()
            ui.error(w)
            return out
        out.status = "error"
        if isinstance(e, KicadCliTimeout):  # MINOR 10: kicad-cli killed after run.kicad_cli_timeout_s
            out.error = Finding("KICAD_CLI_TIMEOUT", "error", str(e), messages.fix_for("KICAD_CLI_TIMEOUT"))
        elif isinstance(e, BoardChanged):  # MINOR 11: nothing was committed
            out.error = Finding("BOARD_CHANGED_DURING_RUN", "error", str(e), messages.fix_for("BOARD_CHANGED_DURING_RUN"))
        else:  # incl. the engine panic: RouteJob.wait raises RuntimeError("routing thread panicked: ...")
            out.error = Finding("INTERNAL", "error", f"{type(e).__name__}: {e}", messages.fix_for("INTERNAL"))
        code = out.error.code
        out.findings.append(out.error)
        report.facts["findings"] = out.findings
        report.set_outcome("error", code)
        try:
            report.write(result=_facts_result("error", out, None))
        except Exception:  # noqa: BLE001
            log.exc()
        ctx()
        ui.error(out.error)
        return out
    finally:
        if lock is not None:
            lock.release()


def _abort_locked(busy, ui, out: "RunOutcome", report, log, ctx, t0) -> "RunOutcome":
    """Second start for the same project: no board access, outcome "aborted at pre-flight" in log and report,
    the RUN_ALREADY_RUNNING message through ``ui.error``."""
    f = Finding("RUN_ALREADY_RUNNING", "error",
                f"Topor is already running for this project ({runlock.holder_text(busy.holder)}). "
                "Finish or cancel that run first.",
                messages.fix_for("RUN_ALREADY_RUNNING"), (str(busy.path),))
    out.findings.append(f)
    out.error = f
    log.line("aborted at pre-flight: " + f.message)
    if busy.holder:
        log.line(f"lock holder: {busy.holder}")
    report.facts["findings"] = out.findings
    out.status = "aborted_preflight"
    out.wall_s = time.monotonic() - t0
    report.set_outcome("aborted_preflight")
    try:
        report.write(result=_facts_result("aborted_preflight", out, None))
    except Exception:  # noqa: BLE001
        log.exc()
    ctx()
    ui.error(f)
    return out


def sketch_poll(job, ui, p: Progress, sk: dict, now: float, interval: float, done: bool, log=None) -> None:
    """last-preview, one progress poll: ask the engine for a new last-round sketch every `interval` s while it runs
    (it builds one at the next loop cycle's end), and hand the UI the sketch it shows (``ui.preview_wanted()``) when a
    new one was published (``p.sketch_seq``), the UI switched kind or the best / Last run row's run moved. `sk` keeps the state between polls. O(1) +
    the sketch's JSON when one is fetched."""
    kind = ui.preview_wanted()
    if kind is None:
        return
    if not done and now - sk["asked"] >= interval:
        job.request_sketch()
        sk["asked"] = now
    # also when the run the "best" / "run" image belongs to moved: the engine publishes a pick's sketch before it
    # moves best_run / runbest_run (verify-last-preview F5), so the seq alone can leave the old run's image up
    ctx = (p.best_run, p.runbest_run)
    if p.sketch_seq == sk["seq"] and kind == sk["kind"] and ctx == sk.get("ctx"):
        return
    sk["seq"], sk["kind"], sk["ctx"] = p.sketch_seq, kind, ctx
    js = job.sketch(kind)
    if not js:
        return
    d = json.loads(js)
    if sk["sent"] != (kind, d.get("seq")):
        sk["sent"] = (kind, d.get("seq"))
        ui.sketch(kind, d)
        if log is not None:  # one line per image shown (at most one per interval and per new best)
            log.line(f"progress image: {kind}, run {d.get('run')}, round {d.get('cycle')}, {d.get('kind')}, "
                     f"seq {d.get('seq')}, {len(d.get('items') or [])} items")


def post_commit_finding(step: str, e: BaseException) -> Finding:
    """POST_COMMIT_STEP_FAILED (ruling C30): the routes were committed, then `step` failed. O(1)."""
    return Finding("POST_COMMIT_STEP_FAILED", "warning",
                   f"The routes were committed, then {step} failed: {type(e).__name__}: {e}",
                   messages.fix_for("POST_COMMIT_STEP_FAILED"), (step,))



def grid_line_for(cfg, port, copy_text: str) -> str:
    """The pre-flight dialog's grid line: ``grid.describe`` with the settings folder ``grid_run_options`` uses."""
    settings = getattr(port, "kicad_settings_dir", None)
    return grid_mod.describe(cfg.get("drawing", "grid_mm"), copy_text, settings() if callable(settings) else None)


def grid_run_options(cfg, known: dict, port, copy_text: str) -> tuple[dict, list[str] | None]:
    """grid-snap: the engine options for the user's KiCad grid and the log lines, or ``(dict(), None)`` when
    neither ``[drawing] grid_snap`` nor the stitching vias (``[planes] stitch_islands`` with ``stitch_on_grid``)
    use it, or the engine lacks the option. The settings directory comes from the port
    (``kicad_settings_dir()``, KiCad's own config dir, read only); a port without it gives None (no grid found).
    One grid source for both (topor/grid.py resolve: size, via override, origin); with grid_snap off the drawn
    copper ignores the grid (the engine gates it on grid_snap), only the stitching vias use it."""
    snap = cfg.get("drawing", "grid_snap") != "off"
    stitch = "stitch_on_grid" in known and bool(cfg.get("planes", "stitch_islands")) and bool(cfg.get("planes", "stitch_on_grid"))
    if not (snap or stitch) or "grid_track_nm" not in known:
        return {}, None
    settings = getattr(port, "kicad_settings_dir", None)
    opts, lines = grid_mod.resolve(cfg.get("drawing", "grid_mm"), copy_text, settings() if callable(settings) else None)
    if not snap:  # stitching vias only: name them, the drawn copper is not on the grid
        lines = [x.replace("grid snap: no grid found", "stitching vias: no grid found")
                 .replace("the copper is drawn without the grid", "the stitching vias stand off the grid")
                 .replace("grid snap:", "stitching vias grid:") for x in lines if "coarser than" not in x]
    via = opts["grid_via_nm"] if min(opts["grid_via_nm"]) > 0 else opts["grid_track_nm"]
    if stitch and min(via) > 0:
        for i, axis in enumerate(("x", "y")):
            p, g = float(cfg.get("planes", f"stitch_pitch_{axis}_mm")), via[i] / 1e6
            r = max(1, round(p / g)) * g
            if abs(r - p) > 1e-6:
                lines.append(f"warning: stitching vias: stitch_pitch_{axis}_mm {p:g} is not a multiple of the via grid "
                             f"{g:g} mm: the lattice uses {r:g} mm")
    return opts, lines

class RunDiscarded(Exception):
    """The user pressed Cancel in the progress dialog (user 2026-11-22): stop at once, take no result. Raised by
    ``_run`` at its next check after the press (every progress call, kicad-cli poll and the commit gate); ``run``
    ends the run "cancelled" without touching the board. A running engine job is told to stop and abandoned: nobody
    waits for it or reads its result, so a late result can never be written."""


@dataclass
class RunState:
    """The run flow's mutable state, shared by its phases, ``route_fn`` / ``drc_fn`` and the engine poll (PY-2: was a
    dict whose keys were made ad hoc). O(1)."""
    cancel: bool = False  # a stop was asked for (``ui.progress`` returned False: Accept or Cancel)
    last: Progress = field(default_factory=Progress)  # the engine's progress polled last
    judged_key: str | None = None  # drc_fn: key of the items judged last, their judgement and the items
    judged: DrcJudgement | None = None
    judged_items: list | None = None
    last_result: dict | None = None  # route_fn's last result (a cancelled run returns it again)
    rounds: int = 0  # DRC rounds
    router_s: float = 0.0  # router time / CPU time of the engine jobs (progress dialog)
    router_cpu_s: float = 0.0
    # time-limit-fix r2: optimizing time (wall, CPU: what run.timeout_s limits) and the final drawing (wall)
    opt_s: float = 0.0
    opt_cpu_s: float = 0.0
    draw_s: float = 0.0
    limit_hit: str | None = None  # "cpu": the CPU limit fired and the plugin cancelled the job
    limit: float | None = None  # the live time limit (0 = none); None = before the routing's limit exists
    cap_hit: bool = False  # F3: the overrun cap fired
    job_paused: bool = False  # pause-button: the engine job was paused by the dialog (the last state sent)
    limit_noted: bool = False  # the engine's "time limit reached" line is logged
    ok_stable: bool = False  # M-B0: OK at "Routes stable" (not a cancel)
    cli_paused: bool = False  # pause-button: kicad-cli is stopped
    no_project: Finding | None = None  # DRC_WITHOUT_PROJECT: the DRC copy lost the board's project


def _run(port, ui, cfg, engine, out, report, log, ctx, tmp_root, project_dir, board_name, t0) -> RunOutcome:
    return _RunFlow(port, ui, cfg, engine, out, report, log, ctx, tmp_root, project_dir, board_name, t0).run()


class _RunFlow:
    """One run (PY-2): the numbered phases 1-7 as methods over the run's inputs, what the phases hand on (attributes)
    and the shared :class:`RunState` (``st``)."""

    def __init__(self, port, ui, cfg, engine, out, report, log, ctx, tmp_root, project_dir, board_name, t0):
        self.port, self.ui, self.cfg, self.engine = port, ui, cfg, engine
        self.out, self.report, self.log, self.ctx = out, report, log, ctx
        self.tmp_root, self.project_dir, self.board_name, self.t0 = tmp_root, project_dir, board_name, t0
        self.findings = out.findings
        self.report_dir = out.report_dir
        self.st = RunState()

    def run(self) -> RunOutcome:
        self.emit("setup")  # a window / progress before the first slow call (save_as, IPC model export)
        done = self.read_board() or self.preflight()
        if done is not None:
            return done
        done = self.plan_rip()
        if done is not None:
            return done
        self.setup_limits()
        self.route()
        done = self.fail_fast(self.judge())
        if done is not None:
            return done
        done = self.show_preview()
        if done is not None:
            return done
        return self.commit()

    # -- shared helpers (were closures of _run)
    def discard_pressed(self) -> bool:
        """The user pressed Cancel (``ui.stop_discards``, sticky; headless UIs have none): nothing is taken. Never
        true once the commit happened (the board was changed then; Cancel has nothing left to undo)."""
        f = getattr(self.ui, "stop_discards", None)
        return self.out.commit is None and callable(f) and bool(f())

    def check_discard(self) -> None:
        if self.discard_pressed():
            raise RunDiscarded()

    def pause_wanted(self) -> bool:
        """pause-button: the user has the run paused (``ui.pause_wanted``; headless UIs have none). Never after a
        stop request: Accept and Cancel end a pause. O(1)."""
        f = getattr(self.ui, "pause_wanted", None)
        return callable(f) and not self.st.cancel and bool(f())

    def emit(self, phase: str, pausable: bool = False) -> None:
        # pause-button: a kicad-cli step can pause (its poll, `pausable`); the engine poll sets its own progress
        st = self.st
        q = replace(st.last, phase=phase, elapsed_s=st.router_s, cpu_s=st.router_cpu_s,
                    optimize_s=st.opt_s, opt_cpu_s=st.opt_cpu_s, draw_s=st.draw_s,
                    wall_s=time.monotonic() - self.t0, limit_s=st.limit, pausable=pausable,
                    paused=pausable and st.cli_paused)
        if self.ui.progress(q) is False:
            st.cancel = True
        self.check_discard()  # raised inside a kicad-cli poll too: run_cli kills the process on any exception
        if st.last_result is None:  # a change before the engine job starts applies to it
            self.take_limit()

    def take_limit(self) -> bool:
        """A time limit the user set in the progress dialog (``ui.time_limit_request``, interactive runs only:
        headless UIs have no such method, so their limit stays fixed): applied to ``st.limit``, logged and
        recorded in ``out.time_limit``. <= 0 = no limit; a limit below the optimizing time spent becomes the time
        spent (the run stops at its next check and keeps the best result). True when the limit changed. O(1)."""
        st, out = self.st, self.out
        req = getattr(self.ui, "time_limit_request", None)
        if st.limit is None or not callable(req):  # before the routing's limit exists: left for later
            return False
        new = req()
        if new is None:
            return False
        clock = out.time_limit["clock"]
        spent = st.opt_cpu_s if clock == "cpu" else st.opt_s  # time-limit-fix r2: optimizing time
        new = float(new)
        new = 0.0 if not math.isfinite(new) or new <= 0 else max(new, spent)
        old = st.limit
        if new == old:
            return False
        st.limit = new
        out.time_limit["changes"].append({"at_s": round(spent, 3), "limit_s": round(new, 3)})
        out.time_limit["final_s"] = new
        how = ("removed by the user (no limit)" if new <= 0 else "set by the user" if old <= 0
               else "extended by the user" if new > old else "lowered by the user")
        self.log.line(f"time limit {how} at {spent:.1f} s optimizing time ({clock} clock): {limit_text(old)} -> "
                      f"{limit_text(new)}" + (" = the time spent: the run stops at its next check" if 0 < new <= spent else ""))
        return True

    def finish(self, status: str, *, error_code: str = "") -> RunOutcome:
        out = self.out
        out.status = status
        out.wall_s = time.monotonic() - self.t0
        self.report.set_outcome(status, error_code)
        return out

    def cli_kw(self, phase: str, *, cancellable: bool) -> dict:
        """kicad-cli options (MINOR 10): the run.kicad_cli_timeout_s limit and a poll callback that pumps the UI
        every 0.25 s via ``emit(phase)``. `cancellable`: Cancel kills the process (pre-flight phase); after the
        routing the Cancel only stops further rounds, the best result is still judged and previewed."""
        limit = float(self.cfg.get("run", "kicad_cli_timeout_s") or 0)
        st = self.st

        def poll():
            self.emit(phase, pausable=True)
            if cancellable and st.cancel:
                return False
            # pause-button: kicad-cli is stopped while the user has the run paused (its timeout stands still)
            want = self.pause_wanted()
            if want != st.cli_paused:
                st.cli_paused = want
                self.log.line(f"{'Pause' if want else 'Resume'} pressed during {phase}: kicad-cli "
                              + ("stopped (no CPU; its timeout stands still)" if want else "goes on"))
            return kicad_cli.PAUSE if want else True

        return {"timeout_s": limit or None, "on_poll": poll}

    def fingerprint(self, when: str):
        """BoardPort.fingerprint, never fatal: a failing fingerprint (UNVERIFIED over IPC) only disables the check."""
        try:
            fp = self.port.fingerprint()
            self.log.line(f"board fingerprint {when}: {fp}")
            return fp
        except Exception as e:  # noqa: BLE001
            self.log.exc()
            self.log.line(f"board fingerprint {when} failed ({type(e).__name__}: {e}); the changed-board check is off")
            return None

    def abort_preflight(self, reason: str) -> RunOutcome:
        self.log.line("aborted at pre-flight: " + reason)
        self.report.write(result=_facts_result("aborted_preflight", self.out, None))
        self.report.set_outcome("aborted_preflight")
        self.report.write(result=_facts_result("aborted_preflight", self.out, None))
        return self.finish("aborted_preflight")

    def fail(self, err: Finding, rr: dict | None, drc_src: Path | None = None, *, status: str = "error") -> RunOutcome:
        """A run that ends with `err` in an error dialog (fail fast): the finding, the report and the outcome."""
        out, report = self.out, self.report
        out.error = err
        self.findings.append(err)
        report.facts["findings"] = self.findings
        report.set_outcome(status, err.code)
        out.wall_s = time.monotonic() - self.t0
        report.write(result=_facts_result(status, out, rr), drc_src=drc_src)
        self.ctx()
        self.ui.error(err)
        return self.finish(status, error_code=err.code)

    # -- 1. the live board, as KiCad holds it right now (unsaved edits included)
    def read_board(self) -> RunOutcome | None:
        port, cfg, out, report, log = self.port, self.cfg, self.out, self.report, self.log
        self.tmp_root.mkdir(parents=True, exist_ok=True)
        self.work = work = Path(tempfile.mkdtemp(prefix="topor-", dir=self.tmp_root))
        out.work_dir = work
        self.start_fp = self.fingerprint("at start")  # MINOR 11: compared again right before the commit
        self.pcb_copy = pcb_copy = port.save_copy(work / "current")
        out.pcb_copy = pcb_copy
        self.copy_text = copy_text = pcb_copy.read_text()
        self.proj_snap = project_snapshot(pcb_copy)  # read once; every DRC copy gets these bytes (drc-project-fix)
        log.line(f"save_as copy: {pcb_copy} ({len(copy_text)} bytes)")
        rules = resolve_rules(port, pcb_copy, copy_text, cfg)
        report.facts["floors_applied"] = list(rules.get("floors_applied") or [])  # report.md Settings (F I-4)
        report.facts["fab_profile"] = rules.get("profile")
        report.facts["rule_fallbacks"] = [rules_mod.fallback_text(r) for r in rules.get("fallbacks") or []]
        for line in report.facts["rule_fallbacks"]:
            log.line(line)
        pro_p = pcb_copy.with_suffix(".kicad_pro")
        try:
            pro = json.loads(pro_p.read_text()) if pro_p.is_file() else {}
        except ValueError:
            pro = {}
        self.pro = pro
        # VIA_NOT_SET_UP (ruling C27): the fallback via size goes into the rules the engine receives
        via_fb = preflight_mod.via_setup_missing(pro, cfg)
        if via_fb:
            rules, out.via_fallback = apply_via_fallback(rules, cfg)
        model = port.read_model(rules, pcb_copy, layer_roles=cfg.layer_roles)
        if via_fb and model.get("rules"):
            # the engine reads model["rules"]: patch them too (idempotent for the IPC model, which embeds `rules`;
            # needed for a port whose model carries its own rules, e.g. FakeBoard with a harness model). The
            # reported info is the one of the engine's input.
            mr, out.via_fallback = apply_via_fallback(model["rules"], cfg)
            model = {**model, "rules": mr}
        # rule C (edge-clear): a copper-to-edge clearance of 0 -> [rules] edge_clearance_zero (default: the biggest pour
        # clearance); a non-zero board / custom value wins. The record goes to the pre-flight finding and the report.
        model, edge_rec = edge_zero_mod.apply(model, edge_zero_of(cfg))
        if edge_rec is not None:
            from topor.preflight import EDGE_ZERO_TEXT  # noqa: PLC0415

            rules = {**rules, "edge_zero": edge_rec}
            report.facts["edge_zero"] = edge_zero_mod.text(edge_rec)
            log.line("warning: " + EDGE_ZERO_TEXT + "; " + edge_zero_mod.text(edge_rec))
        model, dp_notes = attach_diff_pairs(model, rules, pcb_copy, pro, cfg, port.netclasses()[1])
        for line in dp_notes:
            log.line(line)
        report.facts["diff_pairs"] = dp_notes
        out.model = model
        self.rules, self.model = rules, model
        log.line(f"model: {len(model.get('pads', []))} pads, {len(model.get('kept', []))} tracks, "
                 f"{len(model.get('vias', []))} vias, {len(model.get('nets', []))} nets")
        if out.via_fallback:
            log.line(via_fallback_text(out.via_fallback))
        # fail fast (robust-cdt): a board the engine cannot read stops here, before the pre-flight DRC and the dialog
        pr = probe_mod.probe_board(self.engine, model, build_options(cfg, self.engine, model=model),
                                   on_poll=lambda: self.emit("setup"))
        if pr is not None:
            report.facts["probe"] = {k: pr.get(k) for k in ("ok", "path", "seconds", "error", "places", "notes")}
            log.line(f"engine probe: {'ok' if pr.get('ok') else 'FAILED'}, {float(pr.get('seconds') or 0):.1f} s"
                     + (f", triangulation {pr['path']}" if pr.get("path") else ""))
            for n in pr.get("notes") or []:
                log.line(f"engine probe: {n}")
            if not pr.get("ok"):
                err = probe_mod.unreadable_finding(pr)
                log.line(f"aborted: the engine could not read this board: {pr.get('error')}")
                return self.fail(err, None)
        return None

    # -- 2. pre-flight
    def preflight(self) -> RunOutcome | None:
        port, cfg, model, rules, findings, log = self.port, self.cfg, self.model, self.rules, self.findings, self.log
        self.sel = sel = port.selection()
        findings += [f for f in preflight_findings(cfg, (), self.copy_text, model=model, rules=rules, sel=sel,
                                                   pro=self.pro) if f not in findings]
        errors = [f for f in findings if f.severity == "error"]
        self.orig_drc = None
        if not errors:
            self.emit("preflight_drc")
            # ruling C29: this DRC refills the zones (--refill-zones) and saves the refilled board into its own file
            # (the save_as copy stays as KiCad wrote it); the engine's pour fills / reach / dangling ends come from it,
            # never from the live board's possibly stale fills. No extra kicad-cli run.
            orig_pcb = _variant(self.pcb_copy, self.copy_text, self.work / "orig", self.proj_snap)
            try:
                orig_drc = run_drc(orig_pcb, self.work / "drc-orig.json", save_board=True,
                                   **self.cli_kw("preflight_drc", cancellable=True))
            except KicadCliCancelled:
                return self.abort_preflight("cancelled during the pre-flight DRC")
            self.orig_drc = orig_drc
            self.out.refilled_pcb = orig_pcb
            self.out.orig_drc = orig_drc
            log.line(f"DRC of the untouched copy: {len(orig_drc.violations)} violations, "
                     f"{len(orig_drc.unconnected)} unconnected, {orig_drc.seconds:.1f}s")
            pf = preflight_mod.preexisting_drc(orig_drc, cfg)
            if pf is not None:
                findings.append(pf)
        conns, nets = connection_estimate(model)
        self.before_stats = before_stats_from_model(model)
        summary = RunSummary(connections=conns, nets=nets, layers=len(model.get("layers", [])),
                             engine_version=self.report.facts["version"], board=self.board_name,
                             has_selection=bool(sel.footprints or sel.pads),
                             grid_line=grid_line_for(cfg, port, self.copy_text),
                             connections_by_scope=connections_by_scope(sel, model, cfg))
        classes_of = port.netclasses()[1]
        self.priorities, prio_findings = net_priorities([n["name"] for n in model.get("nets", [])], classes_of, cfg)
        pre_plan = scope_from_selection(sel, model, cfg)
        findings += [f for f in prio_findings + pre_plan.findings if f not in findings]
        self.report.facts.update(findings=findings, nets=nets, layers=summary.layers)
        self.decision = decision = self.ui.preflight(findings, summary, cfg)
        errors = [f for f in findings if f.severity == "error"]
        if errors or not decision.proceed or self.st.cancel:
            return self.abort_preflight(", ".join(f.code for f in errors) or "declined")
        toml = self.project_dir / CONFIG_NAME
        cfg = apply_accepted_findings(decision, findings, cfg, toml)
        cfg, restored = apply_use_defaults(decision, findings, cfg, toml)
        for f in restored:
            log.line(f"pre-flight: {f.message}")
        findings += restored
        over = {k: v for k, v in decision.overrides.items() if k in _ROUTE_OVERRIDES}
        if over:
            where = {k: _OVERRIDE_KEY.get(k, ("run", k)) for k in over}
            cfg = cfg.with_values({where[k]: v for k, v in over.items()})
            if decision.save_to_toml and toml.is_file():
                update_config(toml, {f"{where[k][0]}.{where[k][1]}": v for k, v in over.items()})
        self.cfg = cfg
        # `scope_whole` (dialog: whole board although a selection exists) ignores the selection; never written to topor.toml.
        self.plan = scope_from_selection(sel, model, cfg, whole=bool(decision.overrides.get("scope_whole")))
        log.line(f"decision: overrides {decision.overrides}, accepted {decision.accepted_codes}, "
                 f"use defaults {tuple(getattr(decision, 'use_defaults', ()))}")
        return None

    # -- 3. rip plan -> the unrouted baseline
    def plan_rip(self) -> RunOutcome | None:
        out, work = self.out, self.work
        self.rip = rip_plan(self.model, self.plan, self.cfg)
        self.ripped = ripped = self.rip.remove_uuids
        out.ripped = ripped
        self.ripped_text = pcbfile.remove_items(self.copy_text, ripped)
        ripped_pcb = _variant(self.pcb_copy, self.ripped_text, work / "ripped", self.proj_snap)
        out.ripped_pcb = ripped_pcb
        if ripped:
            self.emit("preflight_drc")
            try:  # saved = zones refilled
                base_drc = run_drc(ripped_pcb, work / "drc-ripped.json", save_board=True,
                                   **self.cli_kw("preflight_drc", cancellable=True))
            except KicadCliCancelled:
                return self.abort_preflight("cancelled during the baseline DRC")
        else:
            base_drc = self.orig_drc
        self.base_drc = out.base_drc = base_drc
        self.log.line(f"rip plan: {len(ripped)} items; baseline DRC {len(base_drc.violations)} violations, "
                      f"{len(base_drc.unconnected)} unconnected")
        eng_model = filter_model(self.model, ripped)
        if ripped:  # ruling C20: the ripped copy refilled by its own DRC
            eng_model = refill_pours(eng_model, ripped_pcb.read_text())
        elif out.refilled_pcb is not None:  # ruling C29: the untouched copy refilled by the original DRC
            eng_model = refill_pours(eng_model, out.refilled_pcb.read_text())
        self.eng_model = eng_model
        return None

    # -- 4. route + DRC loop
    def setup_limits(self) -> None:
        """The engine options and the time limit of the routing (clock, mode, overrun cap, out.time_limit)."""
        cfg, engine, ui, st, log = self.cfg, self.engine, self.ui, self.st, self.log
        self.opts = opts = build_options(cfg, engine, plan=self.plan, rip=self.rip, model=self.model,
                                         priorities=self.priorities)
        known = json.loads(engine.default_options())
        # grid-snap: the user's KiCad grid (topor.toml [drawing] grid_mm, else KiCad's pcbnew.json, read only) and the
        # board's grid origin, for the drawn copper's bends and vias (docs/dev/design/grid-snap.md)
        gopts, glines = grid_run_options(cfg, known, self.port, self.copy_text)
        if glines is not None:
            opts.update(gopts)
            for line in glines:
                log.line(line)
            self.report.facts["grid"] = glines
        if getattr(ui, "waits_for_ok", False) and "stop_when_stable" in known:
            # M-B0: with the progress dialog the user ends the run (OK once the routes are stable); headless runs
            # (harness, MCP) stop at "Routes stable" + [optimize] stable_patience by themselves. User 2026-11-17 ("the
            # button should change from 'Cancel' to 'Ok' and the optimizer should keep running like it does for TopoR"):
            # nothing else ends a dialog run at stable, so the engine's own finish at stable stays off (the topor.toml
            # keys are deprecated, CFG_DEPRECATED_KEY).
            opts["stop_when_stable"] = False
            for k, v in (("finish_when_stable", False), ("finish_patience", 0)):
                if k in known:
                    opts[k] = v
        self.budget = budget = float(opts.get("wall_clock_s", 60.0))
        # run.timeout_clock = "cpu": timeout_s counts CPU seconds of the engine jobs (time.process_time deltas, all
        # threads summed); the plugin cancels the job when it is reached and the engine's own wall limit is off.
        # The limit is live (st.limit, 0 = none): the progress dialog may change it while the router runs
        # (take_limit); on the wall clock the engine job gets the change (RouteJob.set_time_limit), on the CPU clock the
        # poll loop compares against it.
        self.cpu_clock = cpu_clock = cfg.get("run", "timeout_clock") == "cpu"
        self.soft_limit = soft_limit = str(opts.get("timeout_mode", "soft")) != "hard"  # M2.TL
        self.no_budget = budget <= 0 or cpu_clock
        st.limit = max(0.0, budget)
        # F3 run.timeout_overrun_s (user 2026-11-13): seconds past the soft limit, on the limit's clock, before the run
        # acts as with the hard limit. auto = timeout_s headless (harness, MCP, scripts), no cap in the KiCad dialog
        # (Cancel works there); 0 = no cap. The wall clock's cap is the engine's (timeout_overrun_s), the CPU clock's
        # the poll loop's (RouteJob.harden). Never changes the limit itself.
        raw_cap = cfg.get("run", "timeout_overrun_s")
        gui = bool(getattr(ui, "waits_for_ok", False))
        cap = (0.0 if gui else st.limit) if raw_cap == "auto" else max(0.0, float(raw_cap or 0.0))
        if not soft_limit or st.limit <= 0:
            cap = 0.0
        self.cap = cap
        opts["timeout_overrun_s"] = 0.0 if cpu_clock else cap
        st.cap_hit = False
        self.out.time_limit = {"clock": "cpu" if cpu_clock else "wall", "start_s": st.limit, "final_s": st.limit,
                               "changes": [], "cap_s": cap or None, "cap_hit": False, "cut": "none", "cut_steps": [],
                               # time-limit-fix r2: what the limit counts (run.timeout_scope): optimizing (default) | all
                               "scope": str(opts.get("timeout_scope", "optimizing"))}
        self.geometry = cfg.get("output", "geometry")
        self.max_err = int(self.rules.get("max_error") or 5000)
        self.layer_names = {int(l["id"]): l["name"] for l in self.model.get("layers", [])}
        self.net_names = {int(n["code"]): n["name"] for n in self.model.get("nets", [])}
        self.routed_dir = self.work / "routed"

    def engine_limit(self, router_before: float) -> float:
        """The engine job's wall limit: seconds since the job started (its clock starts with the job), 0 = none
        (also on the CPU clock, which the plugin enforces). A limit already spent gives the job a moment: it stops
        at its first check. O(1)."""
        lim = self.st.limit
        return 0.0 if self.cpu_clock or lim <= 0 else max(1e-3, lim - router_before)

    def note_limit(self, res: dict) -> None:
        """M2.TL: what the time limit did (out.time_limit: mode, reached, the step that ran then, overrun_s past it on
        the run's clock), with a log line. O(1)."""
        st, out, cpu_clock, log = self.st, self.out, self.cpu_clock, self.log
        lim, eng = st.limit, res.get("limit") or {}
        # the engine's measurements outside the limit (M1 compass cut test) are not time past it
        last = st.last
        measured = float(getattr(last, "measure_s", 0.0) or 0.0) if last is not None else 0.0
        spent = (st.opt_cpu_s if cpu_clock else st.opt_s) - measured  # time-limit-fix r2: optimizing time
        reached = bool(lim > 0 and (st.limit_hit or spent >= lim or eng.get("reached")))
        st.cap_hit = bool(st.cap_hit or eng.get("cap_hit"))
        out.time_limit.update({"mode": "soft" if self.soft_limit else "hard", "reached": reached,
                               "step": str(eng.get("step") or ""),
                               "overrun_s": round(max(0.0, spent - lim), 3) if reached else 0.0,
                               "cap_hit": st.cap_hit, "cut": str(eng.get("cut") or "none"),
                               "cut_steps": [str(x) for x in eng.get("cut_steps") or []],
                               "wait_s": _num(eng.get("wait_s")),  # the wait of the step the limit fell in past the limit
                               "cycle_dropped": bool(eng.get("cycle_dropped")),  # limit_grace_s: a TopoR loop cycle was dropped
                               "grace_s": eng.get("grace_s"), "grace_hit": bool(eng.get("grace_hit")),
                               # run.drawing_grace_s: the drawing's optional passes stopped (every wire drawn)
                               "draw_grace_s": eng.get("draw_grace_s"), "draw_grace_hit": bool(eng.get("draw_grace_hit")),
                               "draw_grace_erbs": int(eng.get("draw_grace_erbs") or 0),
                               # time-limit-fix r2: the engine's word on what the limit counted (the final drawing
                               # off the clock, "optimizing"; "all" with timeout_scope = all)
                               "scope": str(eng.get("scope") or out.time_limit.get("scope") or "optimizing")})
        tl = out.time_limit
        if reached and (tl["wait_s"] > 0 or tl["cycle_dropped"] or tl["draw_grace_hit"]):
            log.line(f"time limit wait: {wait_log_text(tl)}")
        if reached:
            log.line(f"time limit ({out.time_limit['mode']}): reached during {out.time_limit['step'] or 'the run'}; "
                     + (f"the optimizing ended {out.time_limit['overrun_s']:.1f} s past the limit "
                        f"({'CPU' if cpu_clock else 'wall'} clock; the final drawing after it is not counted)"
                        if out.time_limit.get("scope", "optimizing") != "all" else
                        f"the result was ready {out.time_limit['overrun_s']:.1f} s past the limit "
                        f"({'CPU' if cpu_clock else 'wall'} clock)")
                     + (f"; WARNING: the overrun cap (run.timeout_overrun_s = {self.cap:g} s) was reached, the run then "
                        f"acted as with the hard limit ({messages.CUT_TEXT.get(out.time_limit['cut'], messages.CUT_TEXT['none'])})"
                        if st.cap_hit else ""))

    def route_fn(self, m, o):
        st, log = self.st, self.log
        if (st.cancel or st.limit_hit) and st.last_result is not None:
            return st.last_result  # cancelled: no further rounds, the best result stays
        o = {**o, "wall_clock_s": self.engine_limit(st.router_s)}
        mj, oj = json.dumps(m), json.dumps(o)
        dump = os.environ.get("TOPOR_DUMP_ENGINE_INPUT")  # debugging (docs/dev/debug.md): the engine's exact input
        if dump:
            d = Path(dump)
            d.mkdir(parents=True, exist_ok=True)
            n = len(list(d.glob("model-*.json"))) + 1
            (d / f"model-{n}.json").write_text(mj)
            (d / f"options-{n}.json").write_text(oj)
            log.line(f"engine input written to {d}/model-{n}.json, options-{n}.json (TOPOR_DUMP_ENGINE_INPUT)")
        poll = EngineJobPoll(self, self.engine.route_async(mj, oj), m)
        res = poll.run()
        if res.get("profile"):  # TW0: only with TOPO_PROF set in the engine's environment
            res["profile"]["python"] = {"before_s": round(poll.job_t0 - self.t0, 3),
                                        "job_s": round(time.monotonic() - poll.job_t0, 3)}
        self.note_limit(res)
        items = res.get("items") or []
        if self.geometry == "segments":
            items = preview_mod.arcs_to_segments(items, self.max_err)
            res["items"] = items
        # exist-term r2: hand tracks the engine's tidy merged into a new collinear segment (KiCad's Cleanup "merge
        # co-linear tracks"); drc_fn and the commit remove them with the new copper
        st.last_result = {"items": items, "remove_uuids": list(res.get("remove_uuids") or []), "report": res}
        return st.last_result

    def drc_fn(self, items, remove_uuids=()):
        st, log, base_drc = self.st, self.log, self.base_drc
        key = json.dumps([items, sorted(remove_uuids)], sort_keys=True, default=str)
        if key == st.judged_key:  # a cancelled run returns the same result again: judged already
            return st.judged
        if (not items and not remove_uuids and base_drc is not None
                and (st.last_result or {}).get("report", {}).get("stop_reason") == "nothing_to_route"):
            # pour-pad-join: nothing to route = no copper added or removed, so the DRC copy is the unrouted copy, whose DRC
            # is base_drc: reused instead of a second kicad-cli DRC (fail fast: the run ends in seconds)
            st.rounds += 1
            log.line(f"DRC round {st.rounds}: nothing added or removed, the DRC of the unrouted copy holds "
                     f"({len(base_drc.violations)} violations, {len(base_drc.unconnected)} unconnected)")
            j = DrcJudgement(base_drc, {})
            st.judged_key, st.judged, st.judged_items = key, j, []
            return j
        self.emit("drc")
        st.rounds += 1
        # every call starts from the UNROUTED copy text (drcloop contract)
        text = pcbfile.remove_items(self.ripped_text, list(remove_uuids))
        with_ids = [{**it, "uuid": str(_uuid.uuid4())} for it in items]
        text = pcbfile.append_items(text, with_ids, layer_names=self.layer_names, net_names=self.net_names)
        if project_missing(self.pcb_copy, self.proj_snap):  # the copy's own files vanished or changed: ours are in memory
            log.line("warning: the save_as copy's project files changed or vanished during the run; the DRC copy "
                     "gets the ones read right after the copy")
        pcb = _variant(self.pcb_copy, text, self.routed_dir, self.proj_snap)
        self.out.routed_pcb = pcb
        rep = run_drc(pcb, self.routed_dir / "drc-routed.json", save_board=True,  # refilled zones for the preview
                      **self.cli_kw("drc", cancellable=False))
        lost = project_missing(pcb, self.proj_snap)  # AFTER kicad-cli (not after the write): a deletion before it loaded the project
        if lost and st.no_project is None:
            st.no_project = postrun.drc_without_project(lost)
        log.line(f"DRC round {st.rounds}: {len(rep.violations)} violations, {len(rep.unconnected)} unconnected, "
                 f"{rep.seconds:.1f}s")
        j = DrcJudgement(rep, {w["uuid"]: orig for w, orig in zip(with_ids, items)})
        st.judged_key, st.judged, st.judged_items = key, j, list(items)
        return j

    def route(self) -> None:
        """The route + DRC loop and what the engine's stop means for the run (stop reason, cancelled, times)."""
        st, out, rules = self.st, self.out, self.rules
        clearance = float(max(rules.get("min_clearance", 0), (rules.get("default") or {}).get("clearance", 0)))
        self.loop = loop = drcloop.route_with_drc_loop(
            self.eng_model, self.opts, route_fn=self.route_fn, drc_fn=self.drc_fn, base_drc=self.base_drc,
            orig_drc=self.orig_drc,
            # The topological core takes no DRC feedback (no pins, no DRC spots): a re-route would repeat the same
            # result, and since M-B1 (never drop) the violations it reports are written on purpose. One DRC round.
            budget_s=NO_BUDGET_S if self.no_budget else self.budget, loop_cap=0,
            reach_nm=_zone_reach(self.model), clearance_nm=clearance)
        rr = loop.router_report or {}
        out.profile = rr.get("profile")
        out.items = [{**it, "group": it.get("group") or "topor"} for it in loop.items]
        out.replaced = list(loop.remove_uuids)
        out.routed, out.total = int(rr.get("routed", 0)), int(rr.get("connections_total", 0))
        out.stop_reason = rr.get("stop_reason")
        out.router_cpu_s = st.router_cpu_s
        out.optimize_s, out.optimize_cpu_s, out.draw_s = st.opt_s, st.opt_cpu_s, st.draw_s
        if st.limit_hit == "cpu" and out.stop_reason in ("timeout", "cancel"):
            # the CPU clock's limit cut the run: the engine says "timeout" (reach_limit / harden) or "cancel" (an engine
            # without them); "stable" / "round cap" = the run had ended (or was stable) before the limit cut anything
            out.stop_reason = "timeout_cpu"
            changed = (f"; changed during the run, run.timeout_s = {limit_text(out.time_limit['start_s'])}"
                       if out.time_limit["changes"] else "")
            cap_line = "WARNING: time limit overrun cap reached"
            # the engine's own cap line and time-budget line carry no CPU clock: the plugin's line below names the CPU limit
            warns = [w for w in rr.get("warnings") or [] if not str(w).startswith((cap_line, "time budget hit"))]
            # verify-sl4 N1: ... except its reason when it is the OK / stable one (OK at Routes stable, then the limit cut
            # the drawing of the stable plan): no clock in it, and the CPU line alone would hide why an OK ended in a
            # timeout
            eng_hit = next((str(w) for w in rr.get("warnings") or [] if str(w).startswith("time budget hit")), "")
            why = eng_hit.split(" (", 1)[1] if " (" in eng_hit else ""
            why = why[:-1] if why.endswith(")") else why  # the line's own closing parenthesis only
            stable_why = f" ({why})" if "cut the drawing of the stable plan" in why else ""
            if st.cap_hit:
                # what the cap did is the engine's (it cut a planning step, the drawing, or nothing): its own line names it
                eng_cap = next((str(w) for w in rr.get("warnings") or [] if str(w).startswith(cap_line)), "")
                what = (eng_cap.split("): ", 1)[1] if "): " in eng_cap else
                        f"past it the soft limit acted as the hard one: {messages.CUT_TEXT['plan']}; raise run.timeout_overrun_s or "
                        "timeout_s, or use Cancel instead")
                warns.append(f"{cap_line} (run.timeout_overrun_s = {self.cap:g} s past the {st.limit:.0f} s limit, CPU clock): {what}")
            rr = {**rr, "stop_reason": "timeout_cpu", "timed_out": True, "warnings": warns + [
                f"time budget hit: CPU-time limit of {st.limit:.0f} s reached ({out.optimize_cpu_s:.0f} CPU s of "
                f"optimizing, {st.opt_s:.0f} s on the clock, run.timeout_clock = cpu{changed}): result may differ between "
                f"runs{stable_why}"]}
        elif out.stop_reason == "timeout":
            out.stop_reason = "timeout_wall"
            rr = {**rr, "stop_reason": "timeout_wall"}
        # M-B0: OK after "Routes stable" is not a cancel (stop_reason "stable"): the user took the stable result.
        out.cancelled = bool((st.cancel and not st.ok_stable) or out.stop_reason == "cancel")
        # time-limit-fix: one clock for the router time: the wall seconds of the engine jobs as the poll loop measured
        # them (job start to result), what the wall limit counts (engine_limit), the progress dialog shows (Router time)
        # and the summary prints; the DRC loop's own figure also held the JSON and arc work around the job
        out.rounds, out.router_s = loop.rounds, (st.router_s if st.router_s > 0 else loop.router_s)
        self.rr = rr

    def judge(self) -> Finding | None:
        """KiCad's view of the result: post-run findings, the DRC classification, the compass, report.md. Returns the
        RULES_MISMATCH finding when KiCad required other clearances than the engine was given, else None."""
        st, out, cfg, rr, loop, base_drc, log = self.st, self.out, self.cfg, self.rr, self.loop, self.base_drc, self.log
        findings, report = self.findings, self.report
        # K1: the engine's report lines that need the user's attention become findings (postrun.py); a post-run
        # finding replaces a pre-flight one of the same code (e.g. DIFF_PAIRS_SKIPPED: "will not" -> "were not").
        post = postrun.route_findings(rr)
        mismatch = None
        if loop.routed_drc is not None:  # KiCad's own view of the pours after the refill (K1)
            post += postrun.drc_pour_findings(loop.routed_drc.unconnected)
            # KiCad's new violations: a warning with counts and places (never blocks Accept), and the self-check that
            # the clearances KiCad required are the ones the engine was given (RULES_MISMATCH, a loud error below)
            new_v = new_routing(loop.routed_drc, base_drc, loop.created)
            if new_v:
                try:
                    tracks = pcbfile.track_lines(Path(out.routed_pcb).read_text()) if out.routed_pcb else None
                except OSError:
                    tracks = None
                post += postrun.drc_new_findings(new_v, tracks)
                # skipped only when the board HAD a project and the DRC copy provably lacked it (DRC_WITHOUT_PROJECT
                # below); a board without a .kicad_pro keeps the check: KiCad's DRC and topor's fallbacks both use
                # KiCad's defaults (lead 2026-11-19, drc-project-fix r2)
                if not st.no_project:
                    mismatch = postrun.rules_mismatch(new_v, self.eng_model)
        post_codes = {f.code for f in post}
        findings[:] = [f for f in findings if f.code not in post_codes] + post
        for f in post:
            log.line(f"after routing: {f.code} ({f.severity}): {f.message}")
        classified = classify(loop.routed_drc, base_drc, loop.created, unconnected_baseline=self.orig_drc)
        out.drc = classified
        try:  # M1 compass: a measurement, never a failed run
            out.compass = compass_mod.build(
                rr, new_routing(loop.routed_drc, base_drc, loop.created) if loop.routed_drc is not None else None,
                classified["incomplete"].get("unconnected_new") if loop.routed_drc is not None else None,
                drc_radius_mm=float(cfg.get("output", "compass_join_mm")), join_nets=bool(cfg.get("output", "compass_join_nets")))
        except Exception as e:  # noqa: BLE001
            out.compass = {"available": False, "error": f"{type(e).__name__}: {e}"}
        inc = classified["incomplete"]
        self.partial = int(rr.get("partial", 0))
        sel = self.sel
        scope_info = {"mode": cfg.get("run", "scope_mode") if (sel.footprints or sel.pads) else "whole board",
                      "ignored_pads": list(cfg.get("nets", "ignore_pads")),
                      "accepted_codes": list(self.decision.accepted_codes),
                      "fallbacks": [via_fallback_text(out.via_fallback)] if out.via_fallback else []}
        build_report({**rr, "items": out.items}, classified, cfg, findings, scope_info, self.before_stats,
                     {"router_s": out.router_s, "router_cpu_s": out.router_cpu_s, "drc_rounds": loop.rounds,
                      "optimize_s": out.optimize_s, "optimize_cpu_s": out.optimize_cpu_s, "draw_s": out.draw_s,
                      # not router time, shown apart in the summary: the engine's measurements outside the limit and
                      # the whole run so far (pre-flight, KiCad's DRC and the rest on top of the router time)
                      "measure_s": float(getattr(st.last, "measure_s", 0.0) or 0.0),
                      "run_s": time.monotonic() - self.t0}, report=report,
                     facts={"layers": report.facts.get("layers"), "versions": report.facts.get("versions"),
                            "time_limit": out.time_limit, "compass": out.compass,
                            "notes": [f"geometry: {self.geometry}", f"DRC rounds: {loop.rounds}"] + _ripup_notes(rr) + _via_relax_notes(rr) + (
                                ["time budget exhausted"] if loop.budget_exhausted else [])})
        log.line(f"routed {out.routed}/{out.total}, stop {out.stop_reason}, router {out.router_s:.1f} s (optimizing "
                 f"{out.optimize_s:.1f} s, CPU {out.optimize_cpu_s:.1f} s; drawing {out.draw_s:.1f} s), CPU {out.router_cpu_s:.1f} s, "
                 f"{rr.get('threads_used', '?')} threads, {rr.get('iterations', '?')} cycles (picked run), rounds {loop.rounds}, "
                 f"routing_new {classified['routing_new']}, unconnected_new {inc['unconnected_new']}, {time_limit_text(out.time_limit)}")
        self.drc_src = self.routed_dir / "drc-routed.json"
        return mismatch

    def fail_fast(self, mismatch: Finding | None) -> RunOutcome | None:
        """The run's loud ends before the preview (rules mismatch, engine error, nothing routed / to route) and the
        quiet one (nothing to show). None = there is a result to preview."""
        st, out, rr, drc_src, log, findings, report = (self.st, self.out, self.rr, self.drc_src, self.log,
                                                       self.findings, self.report)
        if st.no_project is not None:
            mismatch = st.no_project  # the DRC did not see the board's project: its numbers are void
        if mismatch is not None and out.items:
            # fail fast: the result was routed to rules KiCad does not agree with; nothing is applied, the error dialog
            # names the nets and both clearances (the report keeps the result and KiCad's DRC)
            log.line(f"error: {mismatch.message}")
            return self.fail(mismatch, rr, drc_src)
        engine_err = probe_mod.engine_failure(rr)  # robust-cdt: an engine error is loud, never a quiet empty run
        nothing = next((str(w) for w in rr.get("warnings") or [] if str(w).startswith("ERROR: nothing to draw yet")), None)
        if nothing is not None and not out.items:
            # M2.TL (fail fast): Cancel before any plan was kept is a loud error, never a quiet cancelled run
            engine_err = Finding("NOTHING_TO_DRAW", messages.MESSAGES["NOTHING_TO_DRAW"].severity, nothing.removeprefix("ERROR: "),
                                 messages.MESSAGES["NOTHING_TO_DRAW"].fix)
            out.cancelled = False
        if engine_err is not None and not out.items and not out.cancelled:
            log.line(f"error: {engine_err.message}")
            return self.fail(engine_err, rr, drc_src)
        if engine_err is not None:  # most connections failed on it, some copper exists: listed as an error finding
            findings.append(engine_err)
        if not out.items and out.routed == 0 and out.total > 0 and not out.cancelled:
            # fail fast: connections to route and the router produced no copper = a whole-run failure, a loud error dialog
            # (never a quiet notice). Zero connections is covered by the pre-flight SCOPE_EMPTY warning.
            msg = messages.MESSAGES["NOTHING_ROUTED"]
            nr = Finding("NOTHING_ROUTED", msg.severity, msg.cause, msg.fix)
            log.line(f"error: {nr.message}")
            return self.fail(nr, rr, drc_src)
        if not out.items and rr.get("stop_reason") == "nothing_to_route" and not out.cancelled:
            # pour-pad-join (fail fast, lead 2026-11-23): a fully connected board is a valid input, not an error: said
            # clearly (an info dialog, no red error), never quiet empty TopoR loop cycles until the time limit
            msg = messages.MESSAGES["NOTHING_TO_ROUTE"]
            ntr = Finding("NOTHING_TO_ROUTE", msg.severity, messages.nothing_to_route_cause(self.plan.mode), msg.fix)
            log.line(f"nothing to route: {ntr.message}")
            findings.append(ntr)
            report.facts["findings"] = findings
            report.write(result=_facts_result("rejected", out, rr), drc_src=drc_src)
            report.set_outcome("rejected", ntr.code)
            report.write(result=_facts_result("rejected", out, rr), drc_src=drc_src)
            self.ctx()
            self.ui.error(ntr)
            return self.finish("rejected", error_code=ntr.code)
        if not out.items:  # nothing to show or apply (cancelled early): silent, no window
            status = "cancelled" if out.cancelled else "rejected"
            report.write(result=_facts_result(status, out, rr), drc_src=drc_src)
            report.set_outcome(status)
            report.write(result=_facts_result(status, out, rr), drc_src=drc_src)
            self.ctx()
            return self.finish(status)
        return None

    # -- 5. preview (report.md + preview.png exist before the dialog opens)
    def show_preview(self) -> RunOutcome | None:
        out, report, rr, loop, log, findings = self.out, self.report, self.rr, self.loop, self.log, self.findings
        self.emit("preview")
        png = self.report_dir / "preview.png"
        caption = [report.summary_lines()[i] for i in (0, 1, 5)]
        try:
            _, notes = preview_mod.render_ex(
                self.pcb_copy, out.routed_pcb, png, caption, new_items=out.items, outline=self.model.get("outline"),
                layer_names=[l["name"] for l in self.model.get("layers", []) if l.get("routable", True)] or None,
                unconnected_before=(self.orig_drc.unconnected if self.orig_drc is not None else None),
                unconnected_after=(loop.routed_drc.unconnected if loop.routed_drc is not None else None),
                errors=rr.get("violations") or None,
                **self.cli_kw("preview", cancellable=False))
            report.facts["notes"] = report.facts["notes"] + notes
        except KicadCliTimeout as e:  # the numbers still allow a decision; the timeout is named in the findings
            log.exc()
            log.line(f"preview timed out: {e}")
            findings.append(Finding("KICAD_CLI_TIMEOUT", "warning", f"The preview could not be rendered: {e}",
                                    messages.fix_for("KICAD_CLI_TIMEOUT")))
        except Exception as e:  # noqa: BLE001 - the numbers still allow a decision
            log.exc()
            log.line(f"preview failed: {e}")
            findings.append(Finding("PREVIEW_FAILED", "warning", f"The preview could not be rendered: {e}",
                                    f"See {self.report_dir / 'log.txt'}; the DRC numbers in the summary are still valid."))
        report.facts["zone_hint"] = not self.cfg.get("run", "commit_fills") and not self.cfg.get("run", "refill_after_accept")
        report.write(result=_facts_result("pending", out, rr), drc_src=self.drc_src)
        self.ctx()
        accepted = bool(self.ui.preview(png, report))
        if not accepted:
            report.set_outcome("rejected")
            report.write(result=_facts_result("rejected", out, rr), drc_src=self.drc_src)
            self.ctx()  # no "finished" window (user 2026-11-19): the preview and the progress log already said it all
            return self.finish("rejected")
        return None

    def commit(self) -> RunOutcome:
        port, cfg, out, report, rr, log, findings = (self.port, self.cfg, self.out, self.report, self.rr, self.log,
                                                     self.findings)
        self.check_discard()  # last gate: a Cancel pressed while the preview was shown (or any time before) commits nothing
        # 6. MINOR 11: the board must be exactly what it was when the run started (KiCad stays editable meanwhile)
        if self.start_fp is not None:
            now_fp = self.fingerprint("before the commit")
            if now_fp is not None and now_fp != self.start_fp:
                log.line(f"board changed during the run: {self.start_fp} -> {now_fp}; nothing committed")
                raise BoardChanged("The board was edited while Topor ran (items were added, deleted or moved), "
                                   "so nothing was committed.")

        # 7. Accept: one commit = one undo step. Everything after it is a separate step (ruling C28: refill only with
        # run.refill_after_accept; cleanup / teardrops opt-in) and a failure there keeps "accepted" (ruling C30).
        ripped = self.ripped
        n_partial = sum(1 for it in out.items if it.get("group") == "topor-partial")
        fills, fills_skip = _routed_fills(cfg, out, self.st.judged_items, log)
        req = CommitRequest(remove_uuids=list(ripped) + [u for u in out.replaced if u not in set(ripped)], items=out.items,
                            message=f"Topor: routed {out.routed}/{out.total}", group=True, zone_fills=fills)
        out.commit = port.commit(req)
        status = "accepted"
        out.status = status
        log.line(f"committed: {out.commit.removed} removed, {out.commit.created} created")
        post_failed: list = []

        def after_commit(step: str, fn) -> bool:
            try:
                fn()
                return True
            except Exception as e:  # noqa: BLE001 - the routes are on the board: report, never "not changed"
                log.exc()
                log.line(f"after the commit, {step} failed: {type(e).__name__}: {e}")
                w = post_commit_finding(step, e)
                findings.append(w)
                post_failed.append(w)
                report.facts["post_commit_failed"] = list(post_failed)
                return False

        report.facts["zones_refilled"] = False
        report.facts["zone_fills_committed"] = max(0, len(req.zone_fills) - len(getattr(out.commit, "fills_not_applied", None) or []))
        report.facts["zone_fills_skipped"] = fills_skip or ("not_applied" if getattr(out.commit, "fills_not_applied", None) else "")
        if cfg.get("run", "refill_after_accept"):
            report.facts["zones_refilled"] = after_commit("zone refill", port.refill_zones)
        # fail fast: fills that were asked for but not written are shown in an error dialog and the report, not only the
        # log; moot when the live refill above redid every zone
        not_applied = list(getattr(out.commit, "fills_not_applied", None) or [])
        if (fills_skip not in (None, "off") or not_applied) and not report.facts["zones_refilled"]:
            why = (FILLS_SKIP_TEXT[fills_skip] if fills_skip else
                   f"{len(not_applied)} of {len(req.zone_fills)} zone fill(s) could not be written to the board")
            log.line(f"zone fills not written: {why}")
            w = Finding("ZONE_FILLS_SKIPPED", "warning",
                        f"The routes were committed, but the zone fills were not written ({why}), so the pours are the ones "
                        "from before the run.", _zone_fills_fix(cfg), (fills_skip or "not_applied",))
            findings.append(w)
            post_failed.append(w)
            report.facts["post_commit_failed"] = list(post_failed)
        skipped = []
        for key, action in (("kicad_cleanup", ACTION_CLEANUP), ("kicad_teardrops", ACTION_TEARDROPS)):
            if not cfg.get("run", key):
                continue
            if n_partial or self.partial:
                skipped.append(key)
            else:
                after_commit(f"the KiCad action {action}", lambda a=action: port.run_action(a))
        if skipped:
            findings.append(Finding("CLEANUP_SKIPPED_PARTIAL", "info",
                                    "KiCad cleanup / teardrops were skipped because the result has partial routes.",
                                    "Finish the partial connections by hand, then run KiCad → Tools → Cleanup Tracks & Vias "
                                    "yourself.", tuple(skipped)))
        report.facts["notes"] = report.facts["notes"] + list(out.commit.notes)
        report.facts["findings"] = list(findings)  # incl. CLEANUP_SKIPPED_PARTIAL / POST_COMMIT_STEP_FAILED
        report.set_outcome(status)
        out.wall_s = time.monotonic() - self.t0
        after_commit("writing the report", lambda: report.write(result=_facts_result(status, out, rr), drc_src=self.drc_src))
        self.ctx()
        # no "finished" window after Accept (user 2026-11-19): the report folder is in the preview. A step that failed after
        # the commit stays loud: one error dialog each (the routes are on the board).
        for w in post_failed:
            try:
                self.ui.error(w)
            except Exception:  # noqa: BLE001
                log.exc()
        return self.finish(status)


class EngineJobPoll:
    """route_fn's poll loop over one engine job (PY-2): every ``POLL_S`` the progress (times, CPU limit, UI), pause /
    resume, Cancel (discard), the board image, a live limit change, the CPU clock's limit and overrun cap and Accept
    (OK latch). Ends when the job is done (also after an engine panic: B-1). After Cancel / OK / the CPU limit the
    engine finishes the stage it is in and returns its best result so far; that can take a while on a big board, so
    the flow waits for it (the progress dialog says so) instead of giving up and losing the result."""

    def __init__(self, flow: _RunFlow, job, m: dict):
        st, ui = flow.st, flow.ui
        self.f, self.st, self.ui, self.job, self.log = flow, st, ui, job, flow.log
        # last-preview: the progress dialog's board image ([run] progress_preview); a UI without it (headless) or an
        # engine without sketches never asks, so the engine builds none
        wanted = getattr(ui, "preview_wanted", None)
        self.sketching = (callable(wanted) and wanted() is not None and callable(getattr(job, "enable_sketches", None))
                          and callable(getattr(ui, "sketch", None)))
        if self.sketching:
            job.enable_sketches()
            if callable(getattr(ui, "set_board", None)):
                ui.set_board(m)
            self.interval = max(POLL_S, float(getattr(ui, "preview_interval_s", lambda: 2.0)()))
        self.sk = {"asked": -1e9, "seq": -1, "kind": None, "sent": None}  # last request, progress seq / kind fetched, sent
        self.job_t0, self.router_before = time.monotonic(), st.router_s
        self.cpu_t0, self.cpu_before = time.process_time(), st.router_cpu_s
        # time-limit-fix r2: an earlier engine job counts in full as optimizing (its drawing was a round inside the
        # run); only this job's final drawing, after its draw gate, is off the clock
        st.opt_s, st.opt_cpu_s, st.draw_s = self.router_before, self.cpu_before, 0.0
        # cancelled_at: Cancel / OK was sent (job.cancel(); also the CPU clock's limit for an engine without
        # reach_limit / harden); limit_at: the CPU clock's limit was sent (job.reach_limit(), and job.harden() when hard). Kept apart so a Cancel after the soft limit still reaches the job (verify-m2 F1).
        self.cancelled_at: float | None = None
        self.limit_at: float | None = None
        st.job_paused = False  # pause-button: this job was paused by the dialog (the last state sent)
        self.rounds_seen = 0  # round lines of this job written to log.txt (round_log_lines)
        self.cycles_seen = 0  # loop cycle lines of this job written to log.txt (cycle_log_lines)

    def run(self) -> dict:
        """Poll until the job is done, then its result (``job.wait()``, parsed). O(run time / POLL_S)."""
        job, log = self.job, self.log
        last_poll = -1e9
        while True:
            done = job.done()
            now = time.monotonic()
            if done or now - last_poll >= POLL_S:
                last_poll = now
                self.poll(now, done)
            if done:
                break
            time.sleep(0.02)
        if self.cancelled_at is not None:
            log.line(f"engine stopped {time.monotonic() - self.cancelled_at:.1f} s after the stop request")
        elif self.limit_at is not None:
            after_limit_s = time.monotonic() - self.limit_at
        res = json.loads(job.wait())  # a panicked job raises RuntimeError("routing thread panicked: ...")
        if self.cancelled_at is None and self.limit_at is not None:
            # L6: the final drawing is off the clock (timeout_scope = optimizing): say how much of the wait it was
            draw_s = ((res.get("limit") or {}).get("draw_s") or 0.0)
            log.line(f"engine finished {after_limit_s:.1f} s (wall clock) after the "
                     f"{'soft' if self.f.soft_limit else 'hard'} time limit"
                     + (f", {min(draw_s, after_limit_s):.1f} s of it the final drawing (off the clock)" if draw_s > 0 else ""))
        return res

    def poll(self, now: float, done: bool) -> None:
        st, job = self.st, self.job
        p = self.account_time(now)
        self.check_cpu_limit(p, done)
        p.limit_s = st.limit
        pause_job, resume_job = getattr(job, "pause", None), getattr(job, "resume", None)
        p.pausable = callable(pause_job) and callable(resume_job) and not done and not st.cancel
        if self.ui.progress(p) is False:
            st.cancel = True
        self.handle_pause(p, pause_job, resume_job)
        self.handle_discard()
        if self.sketching:
            try:
                sketch_poll(job, self.ui, p, self.sk, now, self.interval, done, self.log)
            except Exception as e:  # noqa: BLE001 - the board image never stops a run: off, logged
                self.sketching = False
                self.log.line(f"progress board image switched off after an error: {type(e).__name__}: {e}")
        if self.f.take_limit() and not done and not self.f.cpu_clock:
            setter = getattr(job, "set_time_limit", None)  # the engine reads its limit live
            if callable(setter):
                setter(self.f.engine_limit(self.router_before))
            else:
                self.log.line("this engine cannot change its time limit during a run; the change is ignored")
        self.reach_cpu_limit(now)
        self.check_cap(p, now, done)
        if p.limit_reached and not st.limit_noted:
            st.limit_noted = True
            self.log.line(p.notice or ("time limit reached, waiting for the current step to finish" if self.f.soft_limit
                                       else "time limit reached (hard): the current step stops now"))
        self.handle_stop(p, now)

    def account_time(self, now: float) -> Progress:
        """The job's progress with the run's clocks filled in, logged round / cycle lines; ``st.last``. O(1)."""
        st, log = self.st, self.log
        p = Progress.from_json(json.loads(self.job.progress()))
        # honest times (K1): router time over all jobs (what run.timeout_s limits) and the wall time of
        # the whole run; the engine's own elapsed_s restarts with every whole-route round.
        # pause-button: the job's paused seconds (its clock left them out) are not router time either, so
        # the live limit handed to the job (engine_limit) stays on the job's clock
        job_s = max(0.0, now - self.job_t0 - p.paused_s)
        p.elapsed_s = self.router_before + job_s
        p.wall_s = now - self.f.t0
        st.router_s = p.elapsed_s
        p.cpu_s = st.router_cpu_s = self.cpu_before + (time.process_time() - self.cpu_t0)
        # time-limit-fix r2: optimizing time, the clock run.timeout_s counts: the engine's own (it stands
        # still in the final drawing, `drawing`); the CPU seconds stop with the first poll that sees the
        # drawing (0.25 s resolution); the drawing's wall seconds apart
        eng_opt = p.optimize_s if p.optimize_s >= 0 else job_s  # -1: an engine without the figure
        p.optimize_s = st.opt_s = self.router_before + min(eng_opt, job_s)
        if not p.drawing:
            st.opt_cpu_s = p.cpu_s
        p.opt_cpu_s, st.draw_s = st.opt_cpu_s, p.draw_s
        st.last = p
        for line in round_log_lines(p, self.rounds_seen):
            log.line(line)
        self.rounds_seen = max(self.rounds_seen, p.rounds_ended)
        for line in cycle_log_lines(p, self.cycles_seen):
            log.line(line)
        self.cycles_seen = max(self.cycles_seen, p.cycles_logged)
        return p

    def check_cpu_limit(self, p: Progress, done: bool) -> None:
        # the engine's measurements outside the limit (M1 compass cut test, one thread) do not count
        st = self.st
        if (self.f.cpu_clock and 0 < st.limit <= p.opt_cpu_s - p.measure_s and not st.limit_hit and not done
                and not p.drawing):
            st.limit_hit = "cpu"
            self.log.line(f"CPU-time limit reached: {p.opt_cpu_s:.1f} s of {st.limit:.0f} s optimizing "
                          f"(wall {p.optimize_s:.1f} s)")

    def handle_pause(self, p: Progress, pause_job, resume_job) -> None:
        # pause-button (user 2026-11-26): the dialog's Pause / Resume reach the engine job here; a stop request
        # (Accept, Cancel) ends a pause in the engine by itself (RunControl::request_stop)
        st, log = self.st, self.log
        want = p.pausable and not st.cancel and self.f.pause_wanted()
        if want != st.job_paused:
            if want:
                pause_job()
                log.line(f"Pause pressed at {p.optimize_s:.1f} s optimizing time ({p.stage or p.phase}): the "
                         "engine waits at its next stop test (no CPU), its clock stands still")
            elif not st.cancel and callable(resume_job):
                resume_job()
                log.line(f"Resume pressed: the run goes on ({p.paused_s:.1f} s paused so far, not counted)")
            else:
                log.line(f"Accept / Cancel while paused: the pause ends ({p.paused_s:.1f} s paused, not counted)")
            st.job_paused = want

    def handle_discard(self) -> None:
        if self.f.discard_pressed():
            # Cancel: no waiting for the stage in progress. The engine is told to stop (it frees its threads
            # by itself) and the job is abandoned: job.wait() is never called, so a result that is ready
            # later is never read, judged or written.
            self.log.line("Cancel: the run is dropped, nothing is taken; the engine job is stopped and not waited for")
            discard = getattr(self.job, "discard", None)
            if callable(discard):
                # limit-p3p4 (lead 2026-11-23): the engine stops every step at its next check and draws
                # nothing, so its threads are free within seconds (cancel() would draw the plan so far)
                discard()
            else:
                try:
                    self.job.cancel(ok=False)
                except TypeError:  # an engine older than the plugin (no ok)
                    self.job.cancel()
            self.f.check_discard()

    def reach_cpu_limit(self, now: float) -> None:
        st, job = self.st, self.job
        if st.limit_hit and self.cancelled_at is None and self.limit_at is None:
            reach = getattr(job, "reach_limit", None)
            harden = getattr(job, "harden", None)
            if self.f.soft_limit and callable(reach):
                # M2.TL: the CPU clock's limit is the engine's soft limit: the step that runs finishes and the
                # best kept variant is drawn (Cancel still stops now: cancelled_at stays unset)
                self.limit_at = now
                reach()
            elif callable(reach) and callable(harden):
                # verify-m2c 1: the CPU clock's hard limit takes the wall clock's hard path in the engine: the
                # limit is reached now and acts as hard, the step that runs is cut and the kept plan is drawn
                # in full (a drawing that runs then is cut); not a Cancel, which would keep no plan in the
                # initial routing (NOTHING_TO_DRAW)
                self.limit_at = now
                reach()
                harden()
            else:  # an engine older than the plugin (no reach_limit / harden): fail loud, still stop
                self.cancelled_at = now
                job.cancel()
                self.log.line("WARNING: this engine cannot reach its time limit from the CPU clock (no "
                              "RouteJob.reach_limit / harden): Cancel instead; waiting for the engine to finish "
                              "its current stage")

    def check_cap(self, p: Progress, now: float, done: bool) -> None:
        # F3: the CPU clock's overrun cap: past the soft limit by run.timeout_overrun_s CPU seconds, the run
        # acts as with the hard limit (the engine's own cap counts the wall clock, timeout_overrun_s)
        st, cap = self.st, self.f.cap
        if (self.f.cpu_clock and self.limit_at is not None and self.cancelled_at is None and cap > 0 and not st.cap_hit
                and not done and not p.drawing and p.opt_cpu_s - p.measure_s >= st.limit + cap):
            st.cap_hit = True
            self.log.line(f"WARNING: time limit overrun cap reached: {p.opt_cpu_s - p.measure_s:.0f} CPU s of optimizing, "
                          f"limit {st.limit:.0f} s + run.timeout_overrun_s {cap:g} s; the step that runs is cut "
                          "and the kept plan is drawn in full (as with the hard limit; a drawing that runs is cut)")
            harden = getattr(self.job, "harden", None)
            if callable(harden):
                harden()
            else:  # an engine older than the plugin (fail loud, still stop)
                self.log.line("WARNING: this engine cannot act as the hard limit (no RouteJob.harden): Cancel instead")
                self.cancelled_at = now
                self.job.cancel()

    def handle_stop(self, p: Progress, now: float) -> None:
        st, log = self.st, self.log
        if st.cancel and self.cancelled_at is None:
            self.cancelled_at = now
            # user 2026-11-17: the button read OK ("Routes stable": keep the result, labelled stable, the pour
            # stitching in full) or Cancel; the engine latches what it was at this request, so its stop_reason
            # and this run's `cancelled` agree whatever the runs do after it
            # verify-sl3 F2: what the button read AT the press (the UI latches it), not the label after this
            # progress, which may have turned it into OK; a UI without the latch: the progress it stopped on
            read = getattr(self.ui, "ok_at_press", None)
            pressed = read() if callable(read) else None
            ok = bool(p.stable) if pressed is None else bool(pressed)
            try:
                self.job.cancel(ok=ok)
            except TypeError:  # an engine older than the plugin (no ok): it judges by its own progress
                self.job.cancel()
            log.line("Cancel / OK: waiting for the engine to finish its current stage")
            if ok:  # M-B0: OK after "Routes stable": the best so far is the board the user gets
                st.ok_stable = True
                # "Routes stable" waits for a pick (user 2026-11-17): with the TopoR loop Best so far is the
                # loops' predicted pick until the one picked is drawn
                log.line(f"OK at Routes stable: best so far {p.best_routed}/{p.best_total} routed, "
                         f"{p.best_length_mm / 1000:.3f} m, {p.best_vias} vias (run {p.best_run} of {p.runs})")
