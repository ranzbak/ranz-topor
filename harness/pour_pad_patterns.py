"""PROPOSED test patterns for pour-pads (docs/dev/design/pour-pads.md, root-causes action 10): a pour pad over a
same-net pour gets its own fan-out stub + via before routing. NOT in the test suite: the user approves the expected
picture first (AGENT_RULES "New test patterns need user approval").

    python -m harness.pour_pad_patterns [OUT]          # OUT/<name>/problem/<name>.kicad_pcb + expected.json
    python -m harness.pour_pad_patterns --png OUT      # OUT/<name>-expected.png (setup | expected, no routing)

Both boards: GND poured on F.Cu and B.Cu (as harness/pad_pour_patterns.py: zone clearance 0.25, minimum width 0.25,
thermal relief 0.5 / 0.5, spokes at 90 degrees), J1 a through-hole GND pad holding the pour's main component.
- pour_pad_0805: a 0805 capacitor C1 (pads 1.0 x 1.45 mm, 1.9 mm apart), C1.1 GND, C1.2 VCC routed to TP1. Expected:
  C1.1's via just off its outer long side, on the part's axis (user 2026-12-05: "the preferred place is at the long
  side of 2 pad component pads"); no via fits between the pads.
- pour_pad_row: pad_dogbone's 0.55 mm pin row (S1, GND, S2 fanned straight up to test pads) plus S6, a signal routed
  straight across just above the test pads. On main the routed fans and S6 cut every spoke of U1.2 and leave no via
  room (the dog-bone stitch has none): U1.2 open. Expected: U1.2's stub straight up the channel to a GND via just past
  the test pads (decided before routing), the fans straight, S6 bending over the via.
"""
from __future__ import annotations

import json
import sys
import textwrap
from pathlib import Path

import harness  # noqa: F401  (KiCad isolated before pcbnew)
import pcbnew

from harness import drc_patterns as D
from harness.pad_pour_patterns import add_zones

STATUS = "PROPOSED (awaiting approval)"
ROW_Y, PITCH, FAN, FAN_W = 10.0, 0.55, 2.8, 0.4


def pour_pad_0805() -> D.Pat:
    x1, x2, y = 7.05, 8.95, 6.0
    xv = x1 - 0.5 - D.VIA_D / 2 - 0.05  # the nearest site off the outer long side (the via may not dip into its own pad)
    fps = [D.Fp("C1", [D.Pad("1", "GND", (x1, y), (1.0, 1.45), "roundrect"), D.Pad("2", "VCC", (x2, y), (1.0, 1.45), "roundrect")],
                lib="Capacitor_SMD:C_0805_2012Metric"),
           D.Fp("TP1", [D.Pad("1", "VCC", (13.0, y), (0.8, 0.8), "circle")]),
           D.Fp("J1", [D.Pad("1", "GND", (2.5, 10.0), (1.7, 1.7), drill=1.0)])]
    return D.Pat(
        name="pour_pad_0805", cluster="pour-pads", title="0805 GND pad: own fan-out via off the outer long side",
        purpose="pour-pads: a fill-joined pour pad gets its own via; on a 2-pad part off the pad's long side",
        answer=f"VCC straight to TP1; C1.1: {D.W} mm stub left along the part axis to a GND via at x {xv:.2f}",
        why="user 2026-12-05: every pour pad gets its own via, near the pad, at the long side of 2-pad parts",
        size=(16.0, 12.0), nets=["GND", "VCC"], fps=fps, connections=[("VCC", "C1.2", "TP1.1")],
        ref_tracks=[D.Trk("VCC", "F.Cu", D.W, [(x2, y), (13.0, y)]), D.Trk("GND", "F.Cu", D.W, [(x1, y), (xv, y)])],
        ref_vias=[D.Via("GND", (xv, y))],
        expect={"vias": 1, "via_at": {"GND": [round(xv, 3), y]}, "via_tol_mm": 0.15},
        marks=[{"xy": [xv, y + 0.4], "text": "via off the outer long side"}])


def pour_pad_row() -> D.Pat:
    row = [D.Pad("1", "S1", (10.0 - PITCH, ROW_Y), (0.3, 1.2)), D.Pad("2", "GND", (10.0, ROW_Y), (0.3, 1.2)),
           D.Pad("3", "S2", (10.0 + PITCH, ROW_Y), (0.3, 1.2))]
    yb, yt = ROW_Y + 1.24, ROW_Y - FAN
    yv = yt - ((0.2 + D.CL + D.VIA_D / 2) ** 2 - PITCH ** 2) ** 0.5  # pad_dogbone's via, just past the test pads
    ys = yv - 0.4  # S6's straight line: no via fits between it and the test pads
    yb6 = yv - D.VIA_D / 2 - D.CL - D.W / 2  # S6 bent over the via
    fps = [D.Fp("U1", row),
           D.Fp("TP1", [D.Pad("1", "S1", (10.0 - PITCH, yt), (0.4, 0.4), "circle")]),
           D.Fp("TP2", [D.Pad("1", "S2", (10.0 + PITCH, yt), (0.4, 0.4), "circle")]),
           D.Fp("TP6", [D.Pad("1", "S5", (7.0, yb), (0.4, 0.4), "circle")]), D.Fp("TP7", [D.Pad("1", "S5", (13.0, yb), (0.4, 0.4), "circle")]),
           D.Fp("TP8", [D.Pad("1", "S6", (5.0, ys), (0.4, 0.4), "circle")]), D.Fp("TP9", [D.Pad("1", "S6", (15.0, ys), (0.4, 0.4), "circle")]),
           D.Fp("J1", [D.Pad("1", "GND", (3.0, 16.0), (1.7, 1.7), drill=1.0)])]
    kept = [D.Trk("S5", "F.Cu", D.W, [(7.0, yb), (13.0, yb)], locked=True)]
    fans = [D.Trk(n, "F.Cu", FAN_W, [(x, ROW_Y), (x, yt)]) for n, x in (("S1", 10.0 - PITCH), ("S2", 10.0 + PITCH))]
    d = 0.6
    s6 = D.Trk("S6", "F.Cu", D.W, [(5.0, ys), (10.0 - d - 0.4, ys), (10.0 - 0.4, yb6), (10.0 + 0.4, yb6), (10.0 + d + 0.4, ys), (15.0, ys)])
    return D.Pat(
        name="pour_pad_row", cluster="pour-pads", title="Pin-row GND pad: fan-out via decided before routing",
        purpose="pour-pads: the pin-row pad whose spokes the routing cuts gets its stub + via before the topology",
        answer=f"S1 / S2 straight up; U1.2: {D.W} mm stub up the channel to a GND via at y {yv:.2f}; S6 bends over it",
        why="on main the fans and S6 cut U1.2's spokes and leave no room for a dog-bone via afterwards",
        size=(20.0, 20.0), nets=["GND", "S1", "S2", "S5", "S6"], fps=fps,
        connections=[("S1", "U1.1", "TP1.1"), ("S2", "U1.3", "TP2.1"), ("S6", "TP8.1", "TP9.1")],
        ref_tracks=fans + [s6, D.Trk("GND", "F.Cu", D.W, [(10.0, ROW_Y), (10.0, yv)])],
        ref_vias=[D.Via("GND", (10.0, yv))], kept=kept,
        classes=[{"name": "Power", "track_width": FAN_W}], class_patterns=[{"netclass": "Power", "pattern": "S1"}, {"netclass": "Power", "pattern": "S2"}],
        expect={"vias": 1, "via_at": {"GND": [10.0, round(yv, 3)]}, "via_tol_mm": 0.15, "open_pads": []},
        marks=[{"xy": [10.0, yv - 0.6], "text": "fan-out via (before routing)"}, {"xy": [10.0, 12.2], "text": "U1.2: spokes cut by the routes"}])


PATTERNS = {f.__name__: f for f in (pour_pad_0805, pour_pad_row)}


def generate(out: Path) -> list[Path]:
    done = []
    for make in PATTERNS.values():
        pat = make()
        d = Path(out) / pat.name
        p = d / "problem" / f"{pat.name}.kicad_pcb"
        p.parent.mkdir(parents=True, exist_ok=True)
        b = D.build_board(pat, copper=False)
        for fp in b.GetFootprints():  # KiCad's footprint-library default for a rect SMD pad (the API's default is 45)
            for pd in fp.Pads():
                pd.SetThermalSpokeAngleDegrees(90.0)
        add_zones(b, pat.size)
        pcbnew.SaveBoard(str(p), b)
        D.write_project_file(p, rules=dict(D.RULES), patterns=pat.class_patterns,
                             classes=[dict(D.DEFAULT_CLASS)] + [{**D.DEFAULT_CLASS, "priority": 0, **c} for c in pat.classes])
        doc = {"status": STATUS, "name": pat.name, "title": pat.title, "purpose": pat.purpose, "answer": pat.answer,
               "why": pat.why, "expect": pat.expect, "marks": pat.marks}
        (d / "expected.json").write_text(json.dumps(doc, indent=2) + "\n")
        done.append(p)
    return done


def expected_png(out: Path) -> list[Path]:
    """setup | expected per pattern (the drawing helpers of harness/drc_patterns_png; no routing, no KiCad render)."""
    import matplotlib.pyplot as plt

    from harness import drc_patterns_png as P

    out.mkdir(parents=True, exist_ok=True)
    done = []
    for make in PATTERNS.values():
        pat = make()
        Wd, Hd = pat.size
        fig, ax = plt.subplots(1, 2, figsize=(9.2, 4.6 * Hd / Wd + 1.2))
        P._base(ax[0], pat, "setup (dashed = connections to make;\nGND poured on F.Cu and B.Cu)")
        P._rats(ax[0], pat)
        P._marks(ax[0], pat)
        P._base(ax[1], pat, "\n".join(textwrap.wrap(f"expected: {pat.answer}", 60)))
        P._copper(ax[1], [(t.layer, t.net, t.width, t.pts) for t in pat.ref_tracks], [(v.pos[0], v.pos[1], v.dia, v.net) for v in pat.ref_vias])
        P._marks(ax[1], pat)
        fig.suptitle(f"{pat.name}: {pat.title} [{STATUS}]\n{pat.why}", fontsize=9)
        fig.tight_layout()
        p = out / f"{pat.name}-expected.png"
        fig.savefig(p, dpi=130)
        plt.close(fig)
        done.append(p)
    return done


def main(argv: list[str] | None = None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    if argv[:1] == ["--png"]:
        print("\n".join(map(str, expected_png(Path(argv[1])))))
        return 0
    out = Path(argv[0]) if argv else Path(__file__).resolve().parents[1] / "scratch" / "pour-pad-patterns" / "boards"
    print("\n".join(map(str, generate(out))))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
