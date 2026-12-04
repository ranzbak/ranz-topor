"""PY-10: the small helpers every *_patterns.py generator copied: path length, 4-decimal rounding, KiCad DRC of a
written pattern. Import them from here; pattern-specific builders stay in their own file."""
from __future__ import annotations

import math
from pathlib import Path


def plen(pts) -> float:
    """Length of the polyline `pts` (mm). O(len)."""
    return sum(math.dist(a, b) for a, b in zip(pts, pts[1:]))


def r4(x: float) -> float:
    """`x` rounded to 4 decimals (0.1 µm in mm), the pattern files' coordinate precision."""
    return round(x, 4)


def rp(p) -> list:
    """Point `p` rounded with [`r4`]."""
    return [r4(p[0]), r4(p[1])]


def drc_of(path: Path) -> dict:
    """KiCad DRC of the pattern board `path` (drc.json beside it): counts and violation types; {"available": False}
    without kicad-cli."""
    from harness.kicad_env import run_drc
    from toporlib.kicad_cli import kicad_cli

    if not kicad_cli().exists():
        return {"available": False}
    r = run_drc(path, path.with_name("drc.json"))
    return {"available": True, "violations": len(r.violations), "unconnected": len(r.unconnected),
            "types": sorted({v.type for v in r.violations})}
