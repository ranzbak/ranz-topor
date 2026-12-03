"""Run report (B5 seam, B8 full report): the summary block of the wireframe (section 5, at most 20 lines) and the
report folder files ``report.md``, ``preview.png`` (written by preview.py), ``result.json``, ``drc.json``,
``log.txt`` and ``plan.json.gz`` (the plan of the drawn row, ``[output] plan_report``; ``toporlib.plandump``). Satisfies ``ports.Report`` (``dir``, ``summary_lines()``) and carries ``stop_reason`` (the run flow's
stop text).

``RunReport.facts`` is the one dict of numbers; ``build_report`` fills it from the engine result, the classified
DRC, the Config, findings, scope, the stats of the current board and timing (pure Python, no pcbnew).
``write()`` is called twice per run (before the preview with outcome ``pending``, after the decision with the
final one).

Complexity: build_report O(connections + items + nets + vias * pads); to_markdown / write O(size).
"""

from __future__ import annotations

import json
import math
import shutil
from pathlib import Path

from toporlib.compass import summary_line as compass_summary_line
from toporlib.compass import table_md as compass_table_md
from toporlib import plandump
from toporlib.detour import detour_line, detour_stats

from .messages import CUT_TEXT
from .postrun import POSTRUN_CODES


def limit_text(seconds) -> str:
    """``600 s`` / ``no limit`` for a time limit in seconds (0 / None = none). O(1)."""
    if not seconds or seconds <= 0:
        return "no limit"
    return f"{seconds:.0f} s" if seconds >= 10 else f"{seconds:.3g} s"


def _num(v, default: float = 0.0) -> float:
    """A number from the engine's limit report; anything else (None, text) = `default`. O(1)."""
    try:
        x = float(v)
    except (TypeError, ValueError):
        return default
    return x if math.isfinite(x) else default


def grace_text(g, key: str = "limit_grace_s") -> str:
    """A grace setting as the reports write it: `run.<key> = 30 s`, or unbounded for None / a negative
    value / anything that is no number (the engine's None = no bound). Never raises. O(1)."""
    try:
        x = float(g)
    except (TypeError, ValueError):
        return f"run.{key} unbounded"
    if not math.isfinite(x) or x < 0:
        return f"run.{key} unbounded"
    return f"run.{key} = {x:g} s"


def wait_cause(tl: dict) -> str:
    """Why the soft step the limit fell in was cut, true for the mode: the grace ran out (only then
    limit_grace_s is named as the cause), the hard limit, or the overrun cap. O(1)."""
    if tl.get("grace_hit"):
        return f"{grace_text(tl.get('grace_s'))} ran out, the step was stopped at its next check"
    if tl.get("mode") == "hard":
        return "run.timeout_mode = hard cut the step at its next check"
    if tl.get("cap_hit"):
        return "the overrun cap (run.timeout_overrun_s, or the CPU-clock cap) cut the step at its next check"
    return "the step was cut at its next check"


def draw_grace_text(tl: dict) -> str:
    """run.drawing_grace_s ran out: the drawing's optional passes stopped; every wire drawn, unless the limit,
    acting as hard (the overrun cap), then cut the drawing of the traces (cut_steps "drawing"; a record without
    cut_steps: cut == "drawing"). O(1)."""
    n = int(_num(tl.get("draw_grace_erbs")))
    steps = tl.get("cut_steps")
    traces_cut = "drawing" in steps if isinstance(steps, (list, tuple)) and steps else tl.get("cut") == "drawing"
    passes = "via reduction" if tl.get("scope") == "all" else "via reduction, straightening, fuse, octilinear polish"  # all: the drawing is on the clock, only via reduction and ERBS are bounded
    return (f"{grace_text(tl.get('draw_grace_s'), 'drawing_grace_s')} ran out: the drawing's optional passes stopped "
            f"({passes}{f'; {n} ERBS stretch(es) drawn the sequential way' if n else ''}), "
            + ("then the limit, acting as hard, cut the drawing of the traces (wires it had not drawn stay unrouted)"
               if traces_cut else "every wire was drawn"))


def wait_log_text(tl: dict) -> str:
    """The log line after `time limit wait: ` (run.py): the step, the seconds it ran past the limit and why,
    for any value the schema accepts (a None grace = unbounded). O(1)."""
    txt = f"{tl.get('step') or 'the step that ran'} ran {_num(tl.get('wait_s')):.3g} s past the limit"
    if tl.get("cycle_dropped"):
        txt += f" ({wait_cause(tl)}; the cycle it was in was dropped, the best variant so far was drawn)"
    else:
        txt += " (no cycle was dropped)"
    if tl.get("draw_grace_hit"):
        txt += f"; {draw_grace_text(tl)}"
    return txt


def time_limit_text(tl: dict | None) -> str:
    """The run's time limit in one phrase (log and report): the final limit and its clock, and how the user changed
    it during the run (from which start value, how many changes). '' without a record. O(1)."""
    if not tl:
        return ""
    final, start, n = tl.get("final_s") or 0.0, tl.get("start_s") or 0.0, len(tl.get("changes") or [])
    txt = f"limit {limit_text(final)} {tl.get('clock', 'wall')}" if final > 0 else "no time limit"
    if n:
        how = ("removed" if final <= 0 else "set" if start <= 0 else "raised" if final > start
               else "lowered" if final < start else "changed")
        txt += f" ({how} during the run from {limit_text(start)}, {n} change{'s' if n > 1 else ''})"
    if tl.get("reached"):  # M2.TL: where the limit was reached and how far the run went past it
        txt += (f", reached during {tl.get('step') or 'the run'} ({tl.get('mode', 'soft')}), "
                f"{float(tl.get('overrun_s') or 0.0):.1f} s past it")
    if tl.get("wait_s") or tl.get("cycle_dropped") or (tl.get("draw_grace_hit") and tl.get("reached")):  # the soft step the limit fell in ran on past it
        txt += f", that step ran {_num(tl.get('wait_s')):.3g} s past it"
        if tl.get("cycle_dropped"):
            txt += f" (a TopoR loop cycle was dropped: {wait_cause(tl)})"
        if tl.get("draw_grace_hit"):
            txt += f" ({draw_grace_text(tl)})"
    elif tl.get("draw_grace_hit"):  # draw-bound: the limit was not reached, the final drawing off the clock ran into its bound
        txt += f", {draw_grace_text(tl)}"
    if tl.get("cap_hit"):  # F3: the overrun cap fired, the soft limit then acted as the hard one
        txt += (f", WARNING: overrun cap of {limit_text(tl.get('cap_s') or 0.0)} reached (as with the hard limit: "
                f"{CUT_TEXT.get(tl.get('cut') or 'plan', CUT_TEXT['plan'])})")
    return txt

#: time-limit-fix: the engine's stop reason when the TopoR loop's own time share ([optimize] loop_time_share) ended
#: the search before the time limit was reached (user 2026-11-22: it read "timeout_wall ... limit 3600 s wall" at
#: 2357.5 s, the limit never reached)
SHARE_STOP = "loop_time_share"


#: time-limit-fix r2: the stop reason in words: the optimizing time limit reached versus the other stops (stable
#: headless, Accept / Cancel, the work caps, the loop's own share)
STOP_WORDS = {
    "timeout_wall": "the optimizing time limit was reached",
    "timeout_cpu": "the optimizing time limit was reached, CPU clock",
    "timeout": "the optimizing time limit was reached",
    SHARE_STOP: "the TopoR loop's own time share ended it, the limit was not reached",
    "stable": "the routes were stable",
    "cancel": "Accept / Cancel stopped it",
    "round cap": "the rounds safety cap ([optimize] rounds)",
    "re-lay budget": "the re-lay work cap",
    "stop_after plan": "run.stop_after = plan",
    "nothing_to_route": "nothing to route: every connection in scope is already made",
    "stitch_only": "nothing to route, only the pours' stitching vias were added",
}


def stopped_line(f: dict) -> str:
    """The summary's "Stopped:" line from the report facts (time-limit-fix r2, user 2026-11-22: the limit is
    optimizing time, the final drawing after it is not counted). The stop reason with its words (STOP_WORDS),
    ``optimize_s`` = optimizing time, what run.timeout_s counts (on the CPU clock ``optimize_cpu_s``), ``draw_s`` = the
    final drawing, not counted; router time (``elapsed_s``) = both, the wall seconds of the engine jobs. Shown apart:
    ``measure_s`` (the engine's measurements outside the limit) and ``run_s`` (the whole run up to the result:
    pre-flight, KiCad's DRC and the rest on top). ``iterations`` = the picked run's cycles (TopoR loop cycles),
    ``threads`` = the engine's thread pool. With the share's stop the limit is named as not reached, with the seconds
    of it left. O(1)."""
    tl = f.get("time_limit")
    el = f.get("elapsed_s")
    meas = _num(f.get("measure_s"))
    stop = f.get("stop_reason")
    opt = f.get("optimize_s", el)
    cpu_clock = (tl or {}).get("clock", f.get("timeout_clock")) == "cpu"
    words = STOP_WORDS.get(str(stop or ""))
    txt = (f"Stopped: {_na(stop)}" + (f" ({words})" if words else "") + f" after {_na(f.get('iterations'))} cycles, "
           f"optimizing {_na(opt)} s"
           + (f" (CPU {_na(f.get('optimize_cpu_s'))} s, the limit's clock)" if cpu_clock and f.get("optimize_cpu_s") is not None else "")
           + (f" (+{meas:.1f} s measurements, not counted)" if meas > 0 else "")
           + (f", drawing {_na(f.get('draw_s'))} s (after the limit, not counted)" if f.get("draw_s") is not None else "")
           + f", router time {_na(el)} s, {_na(f.get('threads'))} threads"
           + (f", CPU {_na(f.get('router_cpu_s'))} s" if f.get("router_cpu_s") is not None else ""))
    if tl:
        txt += f" · {time_limit_text(tl)}"
        final = _num(tl.get("final_s"))
        if stop == SHARE_STOP and final > 0 and not tl.get("reached") and opt is not None:
            txt += f", not reached ({max(0.0, final - _num(opt) + meas):.0f} s left)"
    if f.get("run_s") is not None:
        txt += f" · whole run {_na(f.get('run_s'))} s to the result (pre-flight and KiCad's DRC not counted)"
    return txt


def time_budget_line(f: dict) -> str:
    """The summary's warning when a time bound ended the topological core before its routes were stable: the
    optimizing time limit, or (stop reason loop_time_share) the TopoR loop's own share of it, which is then named, and
    the limit as not reached. O(1)."""
    tl = f.get("time_limit")
    if f.get("stop_reason") == SHARE_STOP:
        share = f.get("loop_time_share")
        return ("Warning: time budget hit: result may differ between runs (the TopoR loop's own time share, "
                f"[optimize] loop_time_share = {_num(share, 1.0):g} of the time left when the loop began, ended the loop "
                "before its routes were stable; the optimizing time limit"
                + (f" of {limit_text(tl.get('final_s'))} {tl.get('clock', 'wall')}" if tl else "")
                + (" passed only later" if tl and tl.get("reached") else " was not reached")
                + ": raise loop_time_share (default 1.0 = the loop runs to the limit))")
    return ("Warning: time budget hit: result may differ between runs ("
            + (f"optimizing time limit {limit_text(tl.get('final_s'))}" + (" set during the run, " if tl.get("changes") else ", ")
               if tl else "")
            + f"run.timeout_s, clock {f.get('timeout_clock') or 'wall'}, stopped the topological core before its "
            "[optimize] work caps; the final drawing after it is not counted)")


SUMMARY_MAX_LINES = 20
_FINDING_ITEMS = 25  # places listed per post-run finding in report.md
MM = 1_000_000

#: RunOutcome.status -> wording of the ``Outcome:`` line (wireframe section 5).
OUTCOME_TEXT = {
    "pending": "pending — waiting for Accept or Reject",
    "accepted": "applied to the board",
    "rejected": "rejected — board unchanged",
    "cancelled": "cancelled — nothing applied",
    "aborted_preflight": "aborted at pre-flight",
}


def _crit_text(c: dict | None) -> str:
    c = c or {}
    return (f"{_na(c.get('errors'))} errors / {_na(c.get('vias'))} vias / "
            f"{_na(c.get('length_mm'), '{:.1f}')} mm")


def bests_summary_line(bests) -> str:
    """TW3: one summary line for the four bests of the TopoR variant table as drawn (result.json
    ``bests``): per drawn row its roles and its drawn errors / vias / length, the applied one marked
    (``[optimize] pick``). ``""`` without them. O(rows)."""
    if not bests:
        return ""
    parts = []
    for b in bests:
        roles = ", ".join(b.get("roles") or []) or "-"
        parts.append(("*" if b.get("applied") else "") + f"{roles}: {_crit_text(b.get('drawn'))}"
                     + (f" / necking {b['drawn']['necking']:.1f}" if (b.get("drawn") or {}).get("necking") is not None else ""))
    return "Four bests drawn (* = applied, [optimize] pick): " + " · ".join(parts)


def bests_table_md(bests) -> list:
    """TW3: the report.md table of the four bests: roles in the table (predicted) and among the drawn rows,
    predicted and drawn criteria, applied. O(rows)."""
    rows = ["| roles (table) | roles (drawn) | row | run | predicted | drawn | shorts | open | necking | necked mm² | neck vias | applied |",
            "|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for b in bests:
        d = b.get("drawn") or {}
        rows.append(f"| {', '.join(b.get('roles') or [])} | {', '.join(b.get('drawn_roles') or [])} | {b.get('row')} | "
                    f"{_na(b.get('run'))} | {_crit_text(b.get('predicted'))} | {_crit_text(d)} | {_na(d.get('shorts'))} | "
                    f"{_na(d.get('open'))} | {_na(d.get('necking'), '{:.1f}')} | {_na(d.get('neck_mm2'), '{:.2f}')} | "
                    f"{_na(d.get('neck_vias'))} | {'yes' if b.get('applied') else ''} |")
    return rows


def outcome_text(status: str, code: str = "") -> str:
    if status == "error":
        return f"error {code}".strip()
    return OUTCOME_TEXT.get(status, status)


def _na(v, fmt="{}"):
    return "n/a" if v is None else fmt.format(v)


def _types(d) -> str:
    return " (" + ", ".join(f"{k} {v}" for k, v in sorted(d.items())) + ")" if d else ""


#: preview summary line while neither run.commit_fills nor run.refill_after_accept is on: the pours stay as they were
#: until the user refills them (the hint the removed "finished" window used to carry)
ZONE_HINT_LINE = ("After Accept: zones are not refilled (run.commit_fills and run.refill_after_accept are off): "
                  "press B (Edit → Fill All Zones), a separate undo step")


class RunReport:
    """Facts + files of one run. `facts` keys (all optional, missing -> n/a): version, board, timestamp, routed,
    total, nets, layers, partial, failed, vias, vias_before, length_mm, length_before_mm, routing_new,
    preexisting, unconnected, detour_line, stop_reason, iterations, elapsed_s, threads, scope, existing_copper,
    respect_locked, non_default, defaults_used, findings (list of Finding), notes (list of str), drc_rounds,
    floors_applied (toporlib.rules ``[{"name", "design", "floor"}]`` nm; set by run.py; listed only with the opt-in
    floor mode), fab_profile, rule_fallbacks (toporlib.rules.fallback_text lines; set by run.py), edge_zero (rule C text,
    toporlib.edge_zero.text; set by run.py when the board's copper-to-edge is 0);
    set by build_report: connection_rows, net_rows, partial_routes, zero_slack_wires, vias_in_pads,
    ignored_pads, fallbacks, accepted_codes, non_defaults, versions, drc_by_type_*, unconnected_pre*."""

    def __init__(self, dir: Path, facts: dict | None = None):
        self.dir = Path(dir)
        self.facts: dict = dict(facts or {})
        self.status = "pending"
        self.error_code = ""
        self._plan_src = None  # the engine plan text last written to plan.json.gz (written once per plan)
        self._plan_info: dict = {}

    @property
    def stop_reason(self):
        return self.facts.get("stop_reason")

    def set_outcome(self, status: str, error_code: str = "") -> None:
        self.status, self.error_code = status, error_code

    def _refill_note(self) -> str:
        """Tail of the Outcome line after Accept (ruling C28): how the zones get refilled; a zone fill that could not
        be written is named here too (fail fast, ZONE_FILLS_SKIPPED). O(1)."""
        if self.status != "accepted" or "zones_refilled" not in self.facts:
            return ""
        if self.facts["zones_refilled"]:
            return " · zones refilled by topor (a second undo step)"
        skip = self.facts.get("zone_fills_skipped") or ""
        if skip not in ("", "off"):
            why = {"no_copy": "the refilled copy of the result is missing",
                   "other_items": "the refilled copy was judged for other items",
                   "not_applied": "some zone fills could not be written"}.get(skip, skip)
            return f" · zone fills NOT written ({why}): press B (Edit → Fill All Zones), a separate undo step"
        if self.facts.get("zone_fills_committed"):
            return " · zones filled for the new copper in the same undo step (run.commit_fills)"
        return " · zones not refilled: press B (Edit → Fill All Zones), a separate undo step"

    # ---- summary block (wireframe section 5); fixed line set, so <= 20 lines whatever the board
    def summary_lines(self) -> list:
        f = self.facts
        fnd = f.get("findings") or []
        sev = lambda s: sum(1 for x in fnd if x.severity == s)  # noqa: E731
        lines = [
            f"Topor {f.get('version', '?')} — {f.get('board', '?')} — {f.get('timestamp', '?')}",
            f"Routed {_na(f.get('routed'))}/{_na(f.get('total'))} connections · {_na(f.get('nets'))} nets · "
            f"{_na(f.get('layers'))} layers",
            f"Partial {_na(f.get('partial'))} · failed {_na(f.get('failed'))}",
            f"Vias {_na(f.get('vias'))} (current board {_na(f.get('vias_before'))})",
            f"Length outside pads {_na(f.get('length_mm'))} mm"
            + (f" (current {f['length_before_mm']} mm)" if f.get("length_before_mm") is not None else ""),
            f"DRC new {_na(f.get('routing_new'))} · pre-existing {_na(f.get('preexisting'))} · "
            f"unconnected {_na(f.get('unconnected'))}",
        ]
        if f.get("detour_line"):
            lines.append(f"Detours {f['detour_line']}")
        if f.get("detour_ghost_line"):
            lines.append(f"Detours vs ghost line {f['detour_ghost_line']}")
        if (bl := bests_summary_line(f.get("bests"))):
            lines.append(bl)
        if (cl := compass_summary_line(f.get("compass"))):
            lines.append(cl[0].upper() + cl[1:] + " (report.md → Compass)")
        lines += [
            stopped_line(f),
            f"Scope {f.get('scope', 'whole board')} · existing copper {_na(f.get('existing_copper'))} · "
            f"locked {_na(f.get('respect_locked'))}",
            f"Settings: {_na(f.get('non_default'))} non-default, {_na(f.get('defaults_used'))} built-in defaults",
            f"Findings: {sev('error')} errors · {sev('warning')} warnings · {sev('info')} notes",
            *([f"After routing, check: {', '.join(post)} (report.md → Findings)"] if (post := [
                f"{x.code} ({len(x.items)})" if x.items else x.code for x in fnd
                if x.code in POSTRUN_CODES and x.severity != "info"]) else []),
            f"Outcome: {outcome_text(self.status, self.error_code)}" + self._refill_note(),
            *([ZONE_HINT_LINE] if f.get("zone_hint") and self.status == "pending" else []),
            *([time_budget_line(f)] if f.get("time_budget_hit") else []),
            f"Report: {self.dir}",
        ]
        return lines[:SUMMARY_MAX_LINES]

    # ---- report.md
    def to_markdown(self) -> str:
        """The nine sections of wireframe 5; an empty section prints ``none``."""
        md = ["# Topor run report", "", "## Summary", "", *[f"    {ln}" for ln in self.summary_lines()], ""]
        for title, body in (("Connections", self._connections()), ("Vias", self._vias()),
                            ("Length", self._length()), ("DRC", self._drc()), ("Findings", self._findings()),
                            ("Settings", self._settings()), ("Files", self._files()),
                            ("Versions", self._versions())):
            md += [f"## {title}", "", *(body or ["none"]), ""]
        if self.facts.get("notes"):
            md += ["## Notes", "", *[f"- {n}" for n in self.facts["notes"]], ""]
        if self.facts.get("compass"):
            md += ["## Compass (predicted vs drawn vs KiCad DRC)", "", *compass_table_md(self.facts["compass"]), ""]
        if self.facts.get("bests"):
            md += ["## Four bests (variant table, drawn)", "", *bests_table_md(self.facts["bests"]), ""]
        if self.facts.get("variants"):
            md += ["## Variants", "", *self._variants(), ""]
        return "\n".join(md)

    def _variants(self) -> list:
        """The topological core's Pareto archive ([optimize] objective): one row per kept variant, the pick
        marked; the routed result is the picked variant. O(variants)."""
        # error-kinds: the progress table's columns (every key the pick compares, the errors per kind); n/a = an
        # older engine's result
        kinds = ("short", "hole", "clearance", "edge", "width")
        rows = ["| variant | errors | ranked | " + " | ".join(kinds) + " | shorts | open | vias | length mm | necking | "
                "area mm² | score | shrinkages | violations | penalty mm | warnings | mm/via | best on | picked |",
                "|" + "---|" * 23]
        for v in self.facts["variants"]:
            mpv = v.get("mm_per_via")
            kn = v.get("kinds") or [None] * 5
            rows.append(f"| {v.get('label')} | {v.get('errors')} | {_na(v.get('ranked'), '{:g}')} | "
                        + " | ".join(_na(k) for k in kn) + f" | {_na(v.get('shorts'))} | {_na(v.get('open'))} | "
                        f"{v.get('vias')} | {v.get('length_mm')} | {_na(v.get('necking'), '{:.1f}')} | {v.get('area_mm2')} | "
                        f"{_na(v.get('score'), '{:.1f}')} | {v.get('shrinkages')} | {_na(v.get('violations'))} | "
                        f"{_na(v.get('penalty_mm'), '{:.0f}')} | {v.get('warnings')} | "
                        f"{'-' if mpv is None else mpv} | {', '.join(v.get('champion') or [])} | "
                        f"{'yes' if v.get('picked') else ''} |")
        moves = self.facts.get("moves") or {}
        if moves:
            rows += ["", "P4 moves applied (picked variant): " + ", ".join(f"{k} {n}" for k, n in moves.items())]
        return rows

    def _connections(self) -> list:
        f = self.facts
        if f.get("routed") is None:
            return []
        out = [f"Routed {f['routed']}/{_na(f.get('total'))}; partial {_na(f.get('partial'))}; "
               f"failed {_na(f.get('failed'))}.", ""]
        rows = f.get("connection_rows") or []
        if rows:
            out += ["| net | from -> to | status | reason | blocked at |", "|---|---|---|---|---|"]
            out += [f"| {r['net']} | {r['from']} -> {r['to']} | {r['status']} | {r['reason'] or ''} | "
                    f"{r['blocking']} |" for r in rows]
            out.append("")
        out.append("Partial routes: " + (", ".join(f["partial_routes"]) if f.get("partial_routes") else "none"))
        out.append("Zero-slack connections: " + (", ".join(f["zero_slack_wires"]) if f.get("zero_slack_wires")
                                                  else "none"))
        out.append("Exit stubs: " + (", ".join(f["exit_stubs"]) if f.get("exit_stubs") else "none"))
        out.append("Necked stubs (narrower than the net width): " + (", ".join(f["necked_stubs"])
                                                                     if f.get("necked_stubs") else "none"))
        out.append("Ignored pads: " + (", ".join(f["ignored_pads"]) if f.get("ignored_pads") else "none"))
        out.append("Excluded nets (do not touch): " + (", ".join(f["excluded_nets"]) if f.get("excluded_nets")
                                                      else "none"))
        return out

    def _vias(self) -> list:
        f = self.facts
        if f.get("vias") is None:
            return []
        out = []
        rows = [r for r in f.get("net_rows") or [] if r["vias"] or r["vias_before"]]
        if rows:
            out += ["| net | vias | current board |", "|---|---|---|"]
            out += [f"| {r['net']} | {r['vias']} | {_na(r['vias_before'])} |" for r in rows] + [""]
        out.append(f"Total {f['vias']} (current board {_na(f.get('vias_before'))}).")
        out.append("Vias in pads: " + (", ".join(f["vias_in_pads"]) if f.get("vias_in_pads") else "none"))
        return out

    def _length(self) -> list:
        f = self.facts
        if f.get("length_mm") is None:
            return []
        out = []
        rows = [r for r in f.get("net_rows") or [] if r["length_mm"] or r["length_before_mm"]]
        if rows:
            out += ["| net | length mm | current mm |", "|---|---|---|"]
            out += [f"| {r['net']} | {r['length_mm']} | {_na(r['length_before_mm'])} |" for r in rows] + [""]
        out.append(f"Outside pads {f['length_mm']} mm (current {_na(f.get('length_before_mm'))} mm).")
        out.append(f"Detours: {f.get('detour_line') or 'n/a'}")
        if f.get("detour_ghost_line"):
            out.append(f"Detours vs ghost line: {f['detour_ghost_line']}")
        out += [f"- {r.get('name')} {r.get('from')} -> {r.get('to')}: ratio {r.get('ratio')}"
                for r in f.get("detour_top") or []]
        return out

    def _drc(self) -> list:
        f = self.facts
        if f.get("routing_new") is None:
            return []
        out = [f"routing_new {f['routing_new']}{_types(f.get('drc_by_type_new'))}",
               f"preexisting {_na(f.get('preexisting'))}{_types(f.get('drc_by_type_pre'))}",
               f"unconnected: {_na(f.get('unconnected'))} new, {_na(f.get('unconnected_pre'))} pre-existing",
               f"DRC rounds: {_na(f.get('drc_rounds'))}"]
        out += [f"- pre-existing unconnected: {d}" for d in (f.get("unconnected_pre_items") or [])[:20]]
        return out

    def _findings(self) -> list:
        acc = set(self.facts.get("accepted_codes") or ())
        out = []
        for x in self.facts.get("findings") or []:
            out.append(f"- **{x.code}** ({x.severity}{', accepted' if x.code in acc else ''}): {x.message}"
                       + (f" Fix: {x.fix}" if x.fix else ""))
            if x.code in POSTRUN_CODES:  # K1: the places themselves (pre-flight items are uuids / pad refs)
                out += [f"  - {i}" for i in list(x.items)[:_FINDING_ITEMS]]
                if len(x.items) > _FINDING_ITEMS:
                    out.append(f"  - ... {len(x.items) - _FINDING_ITEMS} more in result.json")
        return out

    def _settings(self) -> list:
        f = self.facts
        nd = f.get("non_defaults") or {}
        out = ["Non-default settings:"] + ([f"- {k} = {v!r}" for k, v in sorted(nd.items())] or ["- none"])
        out.append(f"Built-in defaults used: {_na(f.get('defaults_used'))} settings")
        out.append("Accepted fallbacks: " + (", ".join(f["fallbacks"]) if f.get("fallbacks") else "none"))
        if f.get("fab_profile") not in (None, "board") and "floors_applied" in f:
            # opt-in [rules] fab_profile = "jlcpcb_1oz": KiCad values below the fab minimums, raised (F I-4)
            fl = f["floors_applied"] or []
            out.append(f"Fab floors raised ([rules] fab_profile = \"{f['fab_profile']}\", opt-in): " + (", ".join(
                f"{x['name']} {x['design'] / MM:g} → {x['floor'] / MM:g} mm" for x in fl) if fl else "none"))
        elif "fab_profile" in f or "floors_applied" in f:
            out.append("Design rules: the board's KiCad configuration (Board Setup constraints, net classes, "
                       "pre-defined vias, custom rules), as KiCad's DRC uses them")
        if "rule_fallbacks" in f:  # toporlib.rules RULE_FALLBACK: a field the board does not provide
            rf = f["rule_fallbacks"] or []
            out.append("Rule fallbacks (fields the board does not set): " + ("none" if not rf else f"{len(rf)}"))
            out += [f"- {t}" for t in rf]
        if f.get("edge_zero"):  # rule C (toporlib.edge_zero): copper-to-edge 0, [rules] edge_clearance_zero
            out.append(f"Copper to edge clearance 0 on the board: {f['edge_zero']}")
        tl = f.get("time_limit")
        if tl:  # the start limit, every change the user made during the run, the final limit
            out.append(f"Time limit ({tl.get('clock', 'wall')} clock): {limit_text(tl.get('start_s'))} at the start"
                       + "".join(f"; at {c['at_s']:g} s set to {limit_text(c['limit_s'])}" for c in tl.get("changes") or [])
                       + (f"; final {limit_text(tl.get('final_s'))}" if tl.get("changes") else "")
                       + (f"; reached during {tl.get('step') or 'the run'} ([run] timeout_mode = {tl.get('mode', 'soft')}: "
                          + ("the step that ran finished and the best kept variant was drawn" if tl.get("mode", "soft") == "soft"
                             else CUT_TEXT.get(tl.get("cut") or "plan", CUT_TEXT["plan"]))
                          + f"), result ready {float(tl.get('overrun_s') or 0.0):.1f} s past the limit" if tl.get("reached") else "")
                       + (f"; overrun cap run.timeout_overrun_s = {limit_text(tl.get('cap_s'))}" if tl.get("cap_s") else
                          "; no overrun cap (run.timeout_overrun_s)" if "cap_s" in tl and tl.get("mode", "soft") == "soft"
                          else "")
                       + ("; WARNING: the overrun cap was reached, the run then acted as with the hard limit: "
                          + CUT_TEXT.get(tl.get("cut") or "plan", CUT_TEXT["plan"]) + " (TIME_OVERRUN_CAP)" if tl.get("cap_hit") else ""))
        if f.get("toml_path"):
            out.append(f"Config file: {f['toml_path']}")
        return out

    def _files(self) -> list:
        out = [f"- {n}" for n in ("report.md", "preview.png", "result.json", "drc.json", "log.txt")]
        if (p := self.facts.get("plan_file")):
            out.append(f"- {p['file']}: the plan handed to the drawing of the drawn row ({p['row']}); "
                       "read it with `python3 -m toporlib.plandump <this folder> --conn <id>` (troubleshoot.md)")
        return out

    def _versions(self) -> list:
        v = self.facts.get("versions") or {"engine": self.facts.get("version", "?")}
        return [f"- {k}: {x}" for k, x in sorted(v.items())]

    # ---- files
    def write(self, *, result: dict | None = None, drc_src: Path | None = None) -> None:
        """(Re)write report.md and, when given, result.json / drc.json. O(size)."""
        self.dir.mkdir(parents=True, exist_ok=True)
        if result is not None:
            result = self._split_plan(result)
        (self.dir / "report.md").write_text(self.to_markdown())
        if result is not None:
            (self.dir / "result.json").write_text(json.dumps(result, indent=1, default=str))
        if drc_src is not None and Path(drc_src).is_file():
            shutil.copyfile(drc_src, self.dir / "drc.json")


    def _split_plan(self, result: dict) -> dict:
        """thick-layer F4: the engine's plan of the drawn row (``route.plan``) goes to ``plan.json.gz`` (written once
        per plan: the report is rewritten several times per run), ``result.json`` keeps only ``plan_file``. A plan
        that cannot be written is said in ``plan_file.error``, never a failed run. O(plan size) on the first write."""
        route = result.get("route")
        plan = route.get("plan") if isinstance(route, dict) else None
        if plan is None:
            return result
        result = {**result, "route": {k: v for k, v in route.items() if k != "plan"}}
        if plan is not self._plan_src:
            try:
                head = json.loads(plan) if isinstance(plan, str) else plan
                path = plandump.write(self.dir, plan)
                self._plan_info = {"file": plandump.FILE, "row": plandump.row_line(head), "bytes": path.stat().st_size}
            except (OSError, ValueError, TypeError) as e:
                self._plan_info = {"file": None, "error": f"{type(e).__name__}: {e}"}
            self._plan_src = plan
        self.facts["plan_file"] = self._plan_info if self._plan_info.get("file") else None
        result["plan_file"] = self._plan_info
        return result


def write_report(report: RunReport, *, result: dict | None = None, drc_src: Path | None = None) -> Path:
    report.write(result=result, drc_src=drc_src)
    return report.dir / "report.md"


def _prim_len(prim: dict) -> float:
    """Length (nm) of a seg / arc primitive. O(1)."""
    if prim.get("kind") != "arc":
        return math.dist(prim["a"], prim["b"])
    a, m, e = prim["start"], prim["mid"], prim["end"]
    d = 2.0 * (a[0] * (m[1] - e[1]) + m[0] * (e[1] - a[1]) + e[0] * (a[1] - m[1]))
    chord = math.dist(a, e)
    if abs(d) < 1e-9:
        return chord
    sq = lambda p: p[0] ** 2 + p[1] ** 2  # noqa: E731
    ux = (sq(a) * (m[1] - e[1]) + sq(m) * (e[1] - a[1]) + sq(e) * (a[1] - m[1])) / d
    uy = (sq(a) * (e[0] - m[0]) + sq(m) * (a[0] - e[0]) + sq(e) * (m[0] - a[0])) / d
    r = math.dist((ux, uy), a)
    ang = lambda p: math.atan2(p[1] - uy, p[0] - ux)  # noqa: E731
    sweep = (ang(e) - ang(a)) % (2 * math.pi)
    if (ang(m) - ang(a)) % (2 * math.pi) > sweep:  # mid not on the ccw side: go the other way
        sweep = 2 * math.pi - sweep
    return r * sweep


def before_stats_from_model(model: dict | None) -> dict:
    """Vias / track length of the board as it is now, from the exported model (pure). O(vias + kept)."""
    model = model or {}
    names = {int(n["code"]): n["name"] for n in model.get("nets", [])}
    vias_by: dict = {}
    len_by: dict = {}
    for v in model.get("vias", []):
        n = names.get(int(v.get("net", 0)), str(v.get("net")))
        vias_by[n] = vias_by.get(n, 0) + 1
    for t in model.get("kept", []):
        if t.get("prim"):
            n = names.get(int(t.get("net", 0)), str(t.get("net")))
            len_by[n] = len_by.get(n, 0.0) + _prim_len(t["prim"])
    return {"vias": len(model.get("vias", [])), "vias_by_net": vias_by,
            "length_mm": round(sum(len_by.values()) / MM, 3),
            "length_by_net_mm": {k: round(v / MM, 3) for k, v in len_by.items()},
            "pads": model.get("pads", [])}


def _vias_in_pads(items, pads) -> list:
    """Labels (``REF.num``) of routed vias whose centre lies in the bounding box of a same-net pad. O(vias * pads)."""
    by_net: dict = {}
    for p in pads:
        by_net.setdefault(p.get("net"), []).append(p)
    out = []
    for it in items:
        if it.get("kind") != "via":
            continue
        x, y = it["at"]
        for p in by_net.get(it.get("net"), ()):
            sh = next(iter((p.get("shapes") or {}).values()), None) or {}
            w = sh.get("w") or sh.get("size") or 0
            h = sh.get("h") or w
            if not isinstance(w, (int, float)) or not isinstance(h, (int, float)) or not w:
                continue
            cx, cy = p["center"]
            if abs(x - cx) <= w / 2 and abs(y - cy) <= h / 2:
                out.append(f"{p.get('ref')}.{p.get('number')}")
                break
    return out


def _stub_text(s: dict) -> str:
    """`U7.4 0.62 mm x 0.20 mm` (+ `, 0.05 mm off centre`, `, to U7.7` for a bridge) of a used stub row."""
    t = f"{s.get('pad')} {s.get('length_nm', 0) / MM:.2f} mm x {s.get('width', 0) / MM:.2f} mm"
    if s.get("necked"):
        t += f" (net {s.get('net_width', 0) / MM:.2f} mm)"
    if s.get("offset_nm"):
        t += f", {abs(s['offset_nm']) / MM:.3f} mm off centre"
    if s.get("bridge"):
        t += f", to {s['bridge']}"
    return t


def build_report(result: dict, drc: dict | None, cfg, findings, scope, before_stats: dict | None,
                 timing: dict | None, *, dir: Path | None = None, report: RunReport | None = None,
                 facts: dict | None = None) -> RunReport:
    """Fill a RunReport (a new one for `dir`, or the given `report`) from the engine result dict, the classified
    DRC (``toporlib.drc.classify``), the Config, findings, the scope (str, or dict with ``mode``,
    ``ignored_pads``, ``accepted_codes``, ``fallbacks``), the stats of the current board
    (``before_stats_from_model``) and timing (``router_s`` / ``elapsed_s`` / ``drc_rounds``). Extra `facts`
    override. Pure Python, no pcbnew. O(connections + items + nets + vias * pads)."""
    from .schema import SETTINGS  # noqa: PLC0415

    rep = report if report is not None else RunReport(Path(dir) if dir else Path("."))
    result, drc, before, timing = result or {}, drc or {}, before_stats or {}, timing or {}
    scope = {"mode": scope} if isinstance(scope, str) else dict(scope or {})
    conns = result.get("connections") or []
    items = result.get("items") or []
    ref_stats = detour_stats(conns, field="ref_len_nm")
    ghost_stats = detour_stats(conns)
    # the DRC-feasible reference when the engine computed it (M3-R15), else the topological ghost
    stats = ref_stats if ref_stats and ref_stats.get("n") else ghost_stats
    inc = drc.get("incomplete") or {}
    nd = cfg.non_defaults() if cfg is not None else {}
    rows = []
    for c in conns:
        if c.get("status") == "routed":
            continue
        b = c.get("blocking")
        rows.append({"net": c.get("name"), "from": (c.get("from") or {}).get("label", "?"),
                     "to": (c.get("to") or {}).get("label", "?"), "status": c.get("status"),
                     "reason": c.get("reason"), "blocking": f"{b[0] / MM:.3f}, {b[1] / MM:.3f} mm" if b else ""})
    net_rows = [{"net": n.get("name"), "vias": n.get("vias", 0),
                 "vias_before": (before.get("vias_by_net") or {}).get(n.get("name"), 0),
                 "length_mm": round(n.get("length_nm", 0) / MM, 3),
                 "length_before_mm": (before.get("length_by_net_mm") or {}).get(n.get("name"), 0)}
                for n in result.get("nets") or []]
    lop = result.get("length_outside_pads_nm")
    el = timing.get("elapsed_s", timing.get("router_s"))
    new = {
        "routed": result.get("routed"), "total": result.get("connections_total"),
        "partial": result.get("partial"), "failed": result.get("failed"),
        "nets": result.get("nets_total"),
        "vias": result.get("vias", sum(1 for i in items if i.get("kind") == "via")),
        "vias_before": before.get("vias"),
        "length_mm": None if lop is None else round(lop / MM, 3),
        "length_before_mm": before.get("length_mm"),
        "routing_new": drc.get("routing_new"), "preexisting": drc.get("routing_preexisting"),
        "unconnected": inc.get("unconnected_new"), "unconnected_pre": inc.get("unconnected_preexisting"),
        "unconnected_pre_items": drc.get("unconnected_preexisting_items"),
        "drc_by_type_new": drc.get("by_type_new"), "drc_by_type_pre": drc.get("by_type_preexisting"),
        "drc_rounds": timing.get("drc_rounds"),
        "detour_line": detour_line(stats), "detour_top": (stats or {}).get("top10", [])[:5],
        "detour_ghost_line": detour_line(ghost_stats) if stats is not ghost_stats else None,
        "stop_reason": result.get("stop_reason"), "iterations": result.get("iterations"),
        "elapsed_s": None if el is None else round(el, 1), "threads": result.get("threads_used"),
        "router_cpu_s": None if timing.get("router_cpu_s") is None else round(timing["router_cpu_s"], 1),
        # time-limit-fix r2: optimizing time (what run.timeout_s counts) and the final drawing (not counted)
        "optimize_s": None if timing.get("optimize_s") is None else round(timing["optimize_s"], 1),
        "optimize_cpu_s": None if timing.get("optimize_cpu_s") is None else round(timing["optimize_cpu_s"], 1),
        "draw_s": None if timing.get("draw_s") is None else round(timing["draw_s"], 1),
        # time-limit-fix: what the router time does not count, shown apart (stopped_line)
        "measure_s": None if not timing.get("measure_s") else round(timing["measure_s"], 1),
        "run_s": None if timing.get("run_s") is None else round(timing["run_s"], 1),
        "timeout_clock": str(cfg.get("run", "timeout_clock")) if cfg is not None else None,
        "loop_time_share": cfg.get("optimize", "loop_time_share") if cfg is not None else None,
        "scope": scope.get("mode"),
        "connection_rows": rows, "net_rows": net_rows,
        "partial_routes": [r["net"] for r in rows if r["status"] == "partial"],
        "zero_slack_wires": [w.get("name") or str(w.get("conn")) for w in result.get("zero_slack_wires") or []],
        "vias_in_pads": _vias_in_pads(items, before.get("pads") or []),
        "exit_stubs": [_stub_text(s) for s in result.get("stubs") or [] if s.get("used")],
        "necked_stubs": [_stub_text(s) for s in result.get("stubs") or [] if s.get("used") and s.get("necked")],
        "ignored_pads": list(scope.get("ignored_pads") or []),
        "excluded_nets": [n.get("name") for n in result.get("nets") or [] if n.get("status") == "excluded"],
        "fallbacks": list(scope.get("fallbacks") or []),
        "accepted_codes": list(scope.get("accepted_codes") or ()),
        "findings": list(findings or []),
        "variants": result.get("variants") or None, "moves": result.get("moves") or None,
        "bests": result.get("bests") or None,
        "time_budget_hit": any(str(w).startswith("time budget hit") for w in result.get("warnings") or []) or None,
        "non_defaults": nd, "non_default": len(nd), "defaults_used": len(SETTINGS) - len(nd),
    }
    if cfg is not None:
        new["existing_copper"] = cfg.get("run", "existing_copper")
        new["respect_locked"] = cfg.get("run", "respect_locked")
    rep.facts.update({k: v for k, v in new.items() if v is not None})
    rep.facts.update(facts or {})
    return rep
