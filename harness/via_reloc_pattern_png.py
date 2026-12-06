"""PNG of a via-reloc-pack crop pattern (engine/tests/topo_via_reloc_pack.rs, PROPOSED, needs the user's OK): the
model's pads, then one panel per engine run (the JSON the test writes with VRP_DUMP=<file>, or topo_vias54's
V54_DUMP=<dir>): copper of every net (F.Cu solid, B.Cu hatched), the focus net strong, the others grey; vias yellow;
violations ringed yellow; the run's `expect` via sites (approved answer) dashed green.

    python -m harness.via_reloc_pattern_png OUT.png MODEL.json NET "title" label=run.json [label=run.json ...]
"""
from __future__ import annotations

import json
import sys

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt  # noqa: E402
from matplotlib.patches import Circle, Polygon, Rectangle  # noqa: E402
from shapely.geometry import LineString, box  # noqa: E402

MM = 1e6


def _pads(ax, model, focus):
    nets = {n["code"]: n["name"] for n in model["nets"]}
    for p in model["pads"]:
        x, y = p["center"][0] / MM, p["center"][1] / MM
        for lay, s in p["shapes"].items():
            if s["kind"] == "circle":
                g = box(x, y, x, y).buffer(s["d"] / 2 / MM)
            else:
                w, h = s.get("w", 0) / MM, s.get("h", 0) / MM
                g = box(x - w / 2, y - h / 2, x + w / 2, y + h / 2)  # the model's w / h are in the board frame
            col = "#d62728" if nets.get(p["net"]) == focus else "#9a9a9a"
            ax.add_patch(Polygon(list(g.exterior.coords), closed=True, fc=col, ec="k", lw=0.4, alpha=0.6, zorder=2, hatch="////" if lay == "2" else None))


def _panel(ax, model, focus, d, title):
    _pads(ax, model, focus)
    for layer, net, w, pts in d["segs"]:
        g = LineString(pts).buffer(w / 2, cap_style=1, join_style=1)
        back = layer == 2
        col = "#1f77b4" if net == focus else "#bbbbbb"
        ax.add_patch(Polygon(list(g.exterior.coords), closed=True, fc=col, ec="k", lw=0.2, alpha=0.5 if back else 0.9, hatch="////" if back else None, zorder=3 if back else 4))
    for net, at, dia in d["vias"]:
        ax.add_patch(Circle(at, dia / 2, fc="#dddd66" if net == focus else "#eeeecc", ec="k", lw=0.8 if net == focus else 0.3, zorder=5))
    for x, y in d.get("expect", []):  # the approved via sites, dashed
        ax.add_patch(Circle((x, y), 0.4, fc="none", ec="#2ca02c", lw=1.6, ls="--", zorder=8))
    for v in d.get("violations", []):
        ax.plot(*v["at"], "o", ms=14, mfc="none", mec="#e6c700", mew=2.5, zorder=9)
    flen = sum(LineString(pts).length for _, net, _, pts in d["segs"] if net == focus)
    nv = sum(1 for net, _, _ in d["vias"] if net == focus)
    ax.set_title(f"{title}\n{focus}: {flen:.2f} mm, {nv} vias; {len(d.get('violations', []))} violations (all nets)", fontsize=9)


def main(argv=None) -> int:
    a = list(sys.argv[1:] if argv is None else argv)
    out, model, focus, title, runs = a[0], json.load(open(a[1])), a[2], a[3], [x.split("=", 1) for x in a[4:]]
    xs = [p["a"][0] / MM for p in model["outline"]] + [p["b"][0] / MM for p in model["outline"]]
    ys = [p["a"][1] / MM for p in model["outline"]] + [p["b"][1] / MM for p in model["outline"]]
    fig, axs = plt.subplots(1, len(runs), figsize=(6.5 * len(runs), 6.5 * (max(ys) - min(ys)) / (max(xs) - min(xs)) + 1.2))
    axs = list(axs) if len(runs) > 1 else [axs]
    for ax, (label, f) in zip(axs, runs):
        ax.add_patch(Rectangle((min(xs), min(ys)), max(xs) - min(xs), max(ys) - min(ys), fc="#fbfbf6", ec="k", lw=1, zorder=0))
        _panel(ax, model, focus, json.load(open(f)), label)
        ax.set_xlim(min(xs), max(xs))
        ax.set_ylim(max(ys), min(ys))
        ax.set_aspect("equal")
        ax.grid(True, lw=0.3, color="#dddddd")
        ax.tick_params(labelsize=7)
    fig.suptitle(title, fontsize=11)
    fig.tight_layout()
    fig.savefig(out, dpi=110)
    print(out)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
