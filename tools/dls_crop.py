"""draw-loss-shorts: crop PNG of one short, two panels: the plan the drawing got (plan.json.gz: every wire's
layered stretches and its planned vias) | the drawn copper (routed .kicad_pcb). Yellow rings at the short's xy.
Focus nets are drawn bold and labelled. Needs KiCad's pcbnew module.

usage: python tools/dls_crop.py spec.json
spec keys: pcb, plan (plan.json.gz), out, view [x0,y0,x1,y1] (mm, KiCad frame), focus [net names],
           rings [[x,y], ...], title, note (text under the panels)"""
import gzip
import json
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import harness  # noqa: E402,F401  (KiCad's location variables before the in-process pcbnew)
import matplotlib  # noqa: E402

matplotlib.use("Agg")
import matplotlib.pyplot as plt  # noqa: E402
import pcbnew  # noqa: E402
from matplotlib.patches import Circle  # noqa: E402
from matplotlib.patches import Polygon as MPoly  # noqa: E402
from shapely.geometry import LineString  # noqa: E402

MM = 1e6
COL = {0: "#c83737", 1: "#4a7fc1"}
LCOL = {pcbnew.F_Cu: "#c83737", pcbnew.B_Cu: "#4a7fc1"}


def inside(p, v, m=0.5):
    return v[0] - m <= p[0] <= v[2] + m and v[1] - m <= p[1] <= v[3] + m


def pads(ax, b, focus, view):
    for L in (pcbnew.B_Cu, pcbnew.F_Cu):
        for fp in b.GetFootprints():
            for p in fp.Pads():
                if not p.IsOnLayer(L):
                    continue
                c = p.GetPosition()
                if not inside((c.x / MM, c.y / MM), view, 3):
                    continue
                sp = p.GetEffectivePolygon(L, pcbnew.ERROR_INSIDE)
                for i in range(sp.OutlineCount()):
                    o = sp.Outline(i)
                    pts = [(o.CPoint(j).x / MM, o.CPoint(j).y / MM) for j in range(o.PointCount())]
                    hi = p.GetNetname() in focus
                    ax.add_patch(MPoly(pts, closed=True, fc=LCOL[L], ec="k" if hi else "none", lw=1.2 if hi else 0,
                                       alpha=0.35 if L == pcbnew.B_Cu else 0.5, zorder=1))
                if inside((c.x / MM, c.y / MM), view, 0) and L == pcbnew.F_Cu or (not p.IsOnLayer(pcbnew.F_Cu)):
                    ax.text(c.x / MM, c.y / MM, f"{fp.GetReference()}.{p.GetNumber()}\n{p.GetNetname()[:12]}",
                            fontsize=5, ha="center", va="center", color="#333", zorder=9)


FOCUS_COL = ["#d62728", "#1f77b4", "#2ca02c", "#9467bd", "#ff7f0e", "#8c564b", "#e377c2", "#17becf"]


def plan_panel(ax, b, plan, spec):
    view, focus = spec["view"], set(spec["focus"])
    pads(ax, b, focus, view)
    fw = [w for w in plan["wires"] if w["net_name"] in focus and any(inside(q, view) for (_, pts) in w["stretches"] for q in pts)]
    fcol = {w["wire"]: FOCUS_COL[i % len(FOCUS_COL)] for i, w in enumerate(fw)}
    for w in plan["wires"]:
        hi = w["wire"] in fcol
        seen = False
        for (l, pts) in w["stretches"]:
            if not any(inside(q, view) for q in pts):
                continue
            seen = True
            xs, ys = [q[0] for q in pts], [q[1] for q in pts]
            ax.plot(xs, ys, color=fcol[w["wire"]] if hi else COL[l], lw=2.4 if hi else 1.0, alpha=0.95 if hi else 0.45,
                    ls="-" if l == 0 else "--", zorder=4 if hi else 3)
        for v in w["vias"]:
            if inside(v["at"], view):
                ax.add_patch(Circle(v["at"], 0.12, fc="#9a9a9a" if v.get("site") else "#ff8800",
                                    ec=fcol[w["wire"]] if hi else "k", lw=2.0 if hi else 0.4, zorder=5))
                seen = True
        if hi and seen:
            q = next(q for (l, pts) in w["stretches"] for q in pts if inside(q, view, 0) or True)
            for (l, pts) in w["stretches"]:
                ins = [q for q in pts if inside(q, view, -0.3)]
                if ins:
                    q = ins[len(ins) // 2]
                    break
            ax.text(q[0], q[1], f"{w['net_name']} c{w['conn']} w{w['wire']}", fontsize=7, color=fcol[w["wire"]], zorder=10,
                    bbox=dict(fc="white", ec="none", alpha=0.7, pad=0.5))


def drawn_panel(ax, b, spec):
    view, focus = spec["view"], set(spec["focus"])
    pads(ax, b, focus, view)
    for L in (pcbnew.B_Cu, pcbnew.F_Cu):
        for t in b.GetTracks():
            if t.GetClass() == "PCB_VIA" or t.GetLayer() != L:
                continue
            s, e = t.GetStart(), t.GetEnd()
            a, z = (s.x / MM, s.y / MM), (e.x / MM, e.y / MM)
            if not (inside(a, view, 3) or inside(z, view, 3)):
                continue
            w = t.GetWidth() / MM
            g = LineString([a, z]).buffer(w / 2)
            hi = t.GetNetname() in focus
            ax.add_patch(MPoly(list(g.exterior.coords), closed=True, fc=LCOL[L], ec="k" if hi else "none",
                               lw=0.8, alpha=0.9 if hi else 0.55, zorder=3 if hi else 2))
    for t in b.GetTracks():
        if t.GetClass() != "PCB_VIA":
            continue
        c = (t.GetPosition().x / MM, t.GetPosition().y / MM)
        if not inside(c, view, 1):
            continue
        hi = t.GetNetname() in focus
        ax.add_patch(Circle(c, t.GetWidth(pcbnew.F_Cu) / 2 / MM, fc="#9a9a9a", ec="k", lw=1.2 if hi else 0.4, zorder=4))
        ax.add_patch(Circle(c, t.GetDrillValue() / 2 / MM, fc="white", ec="none", zorder=5))
        if hi:
            ax.text(c[0], c[1] - 0.45, t.GetNetname()[:12], fontsize=6, ha="center", zorder=9)


def main():
    spec = json.load(open(sys.argv[1]))
    b = pcbnew.LoadBoard(spec["pcb"])
    plan = json.load(gzip.open(spec["plan"]))
    fig, axs = plt.subplots(1, 2, figsize=(18, 8.6))
    plan_panel(axs[0], b, plan, spec)
    drawn_panel(axs[1], b, spec)
    x0, y0, x1, y1 = spec["view"]
    for ax, t in zip(axs, ("PLAN (plan.json.gz stretches: F solid, B dashed; focus wires coloured; planned via grey, unsited orange)",
                           "DRAWN (routed board; F red, B blue, vias grey)")):
        for (x, y) in spec.get("rings", []):
            ax.add_patch(Circle((x, y), 0.35, fc="none", ec="#ffd400", lw=3, zorder=11))
        ax.set_xlim(x0, x1)
        ax.set_ylim(y1, y0)
        ax.set_aspect("equal")
        ax.set_title(t, fontsize=9)
        ax.grid(alpha=0.2)
    fig.suptitle(spec["title"] + "   (yellow ring = the short; bold = focus nets)", fontsize=11)
    if spec.get("note"):
        fig.text(0.01, 0.01, spec["note"], fontsize=9, wrap=True, va="bottom")
    fig.tight_layout(rect=(0, 0.05, 1, 0.95))
    fig.savefig(spec["out"], dpi=110)


if __name__ == "__main__":
    main()
