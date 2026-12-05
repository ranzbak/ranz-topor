"""Blind-spot counters of one run (root-causes C7, action 2): exact counts the router's own report lines and
`route.counters` / `route.erbs` carry, read from the engine result dict (``result.json["route"]``), so a fix is judged
by a counter and not by a DRC total inside the noise band. Pure; no pcbnew. O(warnings)."""
from __future__ import annotations

import re

_PVD = re.compile(r"(\d+) edge-layers planned to fit but over-full when drawn, (\d+) planned over-full but fitting")
_VIAS = re.compile(r"(\d+) at the planned site, (\d+) by the drawing's site search.*?, (\d+) by force")
_POUR = re.compile(r"pour stitching: (\d+) pour pieces cut off by the routed copper before, (\d+) after")


def _find(warnings, rx):
    return next((m for w in warnings if (m := rx.search(str(w)))), None)


def pour_pieces(route: dict) -> tuple[int, int] | None:
    """(pieces cut off before the stitching, after it) from the "pour stitching:" line, None when it did not run."""
    m = _find(route.get("warnings") or [], _POUR)
    return (int(m.group(1)), int(m.group(2))) if m else None


def blind_counters(route: dict, top: dict | None = None) -> dict:
    """The counters of one run, ``None`` for one the result does not carry: ``plan_vs_draw`` (edge-layers planned to
    fit, over-full when drawn), ``octi_rescued``, ``gap_kept``, ``forced_runs``, ``forced_vias``, ``vias_final`` (planned
    / searched / forced, final vias; the engine's ``route.counters``, else the older report line, which counted
    placement attempts), ``pour_before`` / ``pour_after`` (pieces cut off, before / after the stitching),
    ``optimize_s`` (``route.limit``, else ``top``, the whole result.json, whose ``optimize_s`` every run carries)."""
    w = route.get("warnings") or []
    c, e = route.get("counters") or {}, route.get("erbs") or {}
    pvd = c.get("plan_fits_drawn_over")
    if pvd is None and (m := _find(w, _PVD)):
        pvd = int(m.group(1))
    v = c.get("vias")
    if v is not None:
        vias = {k: v.get(k) for k in ("total", "planned", "searched", "forced")}
    elif m := _find(w, _VIAS):
        vias = {"total": None, "planned": int(m.group(1)), "searched": int(m.group(2)), "forced": int(m.group(3))}
    else:
        vias = {}
    pp = pour_pieces(route)
    return {
        "plan_vs_draw": pvd, "octi_rescued": e.get("octi_rescued"), "gap_kept": e.get("gap_kept"),
        "forced_runs": e.get("forced"), "forced_vias": vias.get("forced"), "vias_final": vias or None,
        "pour_before": pp[0] if pp else None, "pour_after": pp[1] if pp else None,
        "optimize_s": (route.get("limit") or {}).get("optimize_s") if (route.get("limit") or {}).get("optimize_s") is not None else (top or {}).get("optimize_s"),
    }
