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


# ---------------------------------------------------------------- PNG drawing (C3: the one renderer of the *_png.py
# modules). matplotlib/shapely/pcbnew are imported inside, so the pattern generators keep importing this file cheaply.
VIOLATION = "#f2c200"  # violation marks (rings, outlines) are this yellow in every pattern PNG


def pad_geom(p):
    """Shapely shape of a pattern pad (fit_patterns.Pad or drc_patterns.Pad): rect, circle, oval, roundrect
    (radius rr x min(w, h)), rotated by `angle` degrees counter-clockwise in the KiCad frame."""
    from shapely.affinity import rotate
    from shapely.geometry import Point, box

    x, y = p.pos
    w, h = p.size
    if p.shape == "circle":
        return Point(x, y).buffer(w / 2, quad_segs=64)
    r = min(w, h) / 2 if p.shape == "oval" else getattr(p, "rr", 0.25) * min(w, h) if p.shape == "roundrect" else 0.0
    g = box(x - w / 2 + r, y - h / 2 + r, x + w / 2 - r, y + h / 2 - r).buffer(r, quad_segs=64) if r else \
        box(x - w / 2, y - h / 2, x + w / 2, y + h / 2)
    return rotate(g, -p.angle, origin=p.pos) if getattr(p, "angle", 0.0) else g


def draw_poly(ax, g, **kw):
    """Shapely (Multi)Polygon `g` as matplotlib patches (outer rings); `kw` = Polygon patch style."""
    from matplotlib.patches import Polygon

    for part in getattr(g, "geoms", [g]):
        ax.add_patch(Polygon(list(part.exterior.coords), closed=True, **kw))


def draw_pads(ax, pads, style):
    """Pattern pads, each styled by `style(pad)` -> patch kwargs (None = skip); PTH drills white on top."""
    from matplotlib.patches import Circle

    for p in pads:
        kw = style(p)
        if kw is None:
            continue
        if p.shape == "circle":
            ax.add_patch(Circle(p.pos, p.size[0] / 2, **kw))
        else:
            draw_poly(ax, pad_geom(p), **kw)
        if p.drill:
            ax.add_patch(Circle(p.pos, p.drill / 2, fc="white", ec="k", lw=0.4, zorder=kw.get("zorder", 2) + 1))


def draw_tracks(ax, segs, style):
    """Tracks [(layer, net, width, pts)] (an arc = its three points) as round-capped outlines, each styled by
    `style(layer, net, width)` -> patch kwargs (None = skip)."""
    from shapely.geometry import LineString

    for layer, net, w, pts in segs:
        kw = style(layer, net, w)
        if kw is not None:
            draw_poly(ax, LineString(pts).buffer(w / 2, quad_segs=16), **kw)


def draw_vias(ax, vias, fc, *, zorder: int = 5):
    """Vias [(x, y, diameter, net[, drill])] filled `fc` (a colour or net -> colour), drill white (default d / 2)."""
    from matplotlib.patches import Circle

    for v in vias:
        x, y, d, net = v[:4]
        ax.add_patch(Circle((x, y), d / 2, fc=fc(net) if callable(fc) else fc, ec="k", lw=0.5, zorder=zorder))
        ax.add_patch(Circle((x, y), (v[4] if len(v) > 4 else d / 2) / 2, fc="white", ec="k", lw=0.3, zorder=zorder))


def ring(ax, xy, r: float = 0.45):
    """A violation mark: yellow ring of radius `r` mm at `xy`."""
    from matplotlib.patches import Circle

    ax.add_patch(Circle(xy, r, fc="none", ec=VIOLATION, lw=2.2, zorder=10))


def read_copper(pcb: Path):
    """Tracks [(layer, net, width, pts)] (arcs as start, mid, end) and vias [(x, y, diameter, net, drill)] of a routed
    board, in mm. Needs pcbnew (the VM)."""
    import harness  # noqa: F401  (KiCad isolated before pcbnew)
    import pcbnew

    b = pcbnew.LoadBoard(str(pcb))
    mm = lambda p: (p.x / 1e6, p.y / 1e6)  # noqa: E731
    segs, vias = [], []
    for t in b.GetTracks():
        cls = t.GetClass()
        if cls == "PCB_VIA":
            vias.append((*mm(t.GetPosition()), t.GetWidth(pcbnew.F_Cu) / 1e6, t.GetNetname(), t.GetDrillValue() / 1e6))
        else:
            pts = [mm(t.GetStart()), mm(t.GetMid()), mm(t.GetEnd())] if cls == "PCB_ARC" else [mm(t.GetStart()), mm(t.GetEnd())]
            segs.append((t.GetLayerName(), t.GetNetname(), t.GetWidth() / 1e6, pts))
    return segs, vias
