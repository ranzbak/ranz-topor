"""PNG of the ho-widths pattern (harness/howidth_patterns.py): expected | one panel per engine run, same view and scale.
A run is the JSON the engine test writes with HOW_DUMP=<file> (engine/tests/topo_ho_widths.rs): copper + violations;
violations are marked yellow.

    python -m harness.howidth_patterns_png OUT label=run.json [label=run.json ...]
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt  # noqa: E402

from harness.fx_survivors_png import _panel  # noqa: E402
from harness.howidth_patterns import PATTERNS, STATUS  # noqa: E402


def main(argv: list[str] | None = None) -> int:
    a = list(sys.argv[1:] if argv is None else argv)
    out, runs = Path(a[0]), [x.split("=", 1) for x in a[1:]]
    out.mkdir(parents=True, exist_ok=True)
    name = "gap_middle_neck"
    pat = PATTERNS[name]()
    W, H = pat.size
    pat.keepouts = []  # B.Cu closed: said in the title
    view = (0, W, 0, H)
    fig, ax = plt.subplots(1, 1 + len(runs), figsize=(7 * (1 + len(runs)), 7 * H / W + 1.6))
    ax = list(ax) if runs else [ax]
    e = pat.extra["how"]
    _panel(ax[0], pat, [(t.layer, t.net, t.width, t.pts) for t in pat.ref_tracks], [], f"expected: PWR necked to {e['neck_width']} mm in the gap, 0 DRC", view)
    for k, (label, f) in enumerate(runs, start=1):
        d = json.load(open(f))
        segs = [(lay, net, w, pts) for lay, net, w, pts in d["segs"]]
        vs = d["violations"]
        necked = sum(1 for _, net, w, _ in segs if net == "PWR" and w < 0.5 - 1e-6)
        _panel(ax[k], pat, segs, [], f"{label}: {len(vs)} violations, PWR necked pieces {necked}", view)
        for v in vs:
            ax[k].plot(*v["at"], "o", ms=14, mfc="none", mec="#e6c700", mew=2.5, zorder=9)
    fig.suptitle(f"{name}: {pat.title}\n[{STATUS[name]}]  B.Cu closed. SIG1/SIG2 0.25 mm Default (no neck), PWR 0.5 mm POWER, "
                 "neck floor 0.25 (board min track width); grey pads = unconnected walls; yellow rings = violations", fontsize=11)
    fig.tight_layout()
    fig.savefig(out / f"{name}.png", dpi=110)
    print(out / f"{name}.png")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
