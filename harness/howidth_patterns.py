"""Test pattern for ho-widths (HANDOVER H1, docs/dev/design/ho-widths.md): the plan's neck is drawn where the neighbour
band was spaced for it. PROPOSED (awaiting approval).

Built like harness/neckrg_patterns.py (reference copper first, pads around it, a shapely clearance check, KiCad DRC with
--drc). Two layers, B.Cu closed. PWR is POWER class 0.5 mm; SIG Default class 0.25 mm. The board minimum track width 0.25 mm
is the neck floor of both (engine pack::neck_floor): PWR may neck to 0.25, SIG cannot neck. The walls are unconnected pads.

1. `gap_middle_neck`  SIG1, PWR, SIG2 side by side through one gap between two wall pads; the SIG pair opens 45 deg
                      apart after the gap. The gap fits the three only with PWR (the middle) at its 0.25 floor; at full
                      width in the middle PWR touches no pad, only the SIG wires (the bornhack-rules FPGA_SD_* shape: a
                      static-only check passes the full width). The plan necks PWR. Expected: SIG1/SIG2 full width; PWR
                      necked from P1 through the gap until the pair has opened, full width on to P2; 0 DRC.

    python -m harness.howidth_patterns [OUT] [--drc]       (OUT default scratch/agent-wt/wt-ho-widths-runs/patterns)
    python -m harness.howidth_patterns --fixture NAME      (engine/tests/fixtures/howidth/model-NAME.json)
"""
from __future__ import annotations

import json
import math
import sys
from pathlib import Path

from harness.dvn_patterns import POWER, W_POW
from harness.fit_patterns import CLEAR, DEFAULT_CLASS, RULES, W_SIG, Fp, Keepout, Pad, Pattern, Track, write_board
from harness.fx_survivors import clearance_report
from harness.patkit import plen, r4 as _r
from harness.radii_patterns import EPS

STATUS: dict[str, str] = {"gap_middle_neck": "PROPOSED (awaiting approval)"}
SQ2 = math.sqrt(2.0)
# the neck floor the router uses: max(board min track width, net rule min) (engine pack::neck_floor); no .kicad_dru
FLOOR = RULES["min_track_width"]


# ------------------------------------------------------------------------------------------------ 1. gap_middle_neck
def gap_middle_neck() -> Pattern:
    W, H = 14.0, 8.0
    x0, x1 = 4.0, 5.0  # the walls' x extent
    yt = 3.5
    # SIG1, PWR at its floor, SIG2, four clearances (+EPS each): the gap fits PWR only necked
    gap = 4 * (CLEAR + EPS) + 2 * W_SIG + FLOOR
    yb = _r(yt + gap)
    y1 = _r(yt + CLEAR + W_SIG / 2 + EPS)
    yp = _r(y1 + W_SIG / 2 + CLEAR + FLOOR / 2 + EPS)
    y2 = _r(yp + FLOOR / 2 + CLEAR + W_SIG / 2 + EPS)
    edge_off = 0.55  # walls this far from the board edge: no wire passes round them
    top = Pad("1", None, (_r(0.5 * (x0 + x1)), _r(0.5 * (edge_off + yt))), (_r(x1 - x0), _r(yt - edge_off)))
    bot = Pad("2", None, (_r(0.5 * (x0 + x1)), _r(0.5 * (yb + H - edge_off))), (_r(x1 - x0), _r(H - edge_off - yb)))
    # right of the gap the SIG pair opens 45 deg from xs on (SIG1 up, SIG2 down), 1 mm each
    xs, rise = 5.5, 1.0
    sig1 = [(1.0, y1), (xs, y1), (_r(xs + rise), _r(y1 - rise)), (13.0, _r(y1 - rise))]
    sig2 = [(1.0, y2), (xs, y2), (_r(xs + rise), _r(y2 + rise)), (13.0, _r(y2 + rise))]
    p1, p2 = (2.0, yp), (12.5, yp)
    # PWR full width once its centre is W_SIG/2 + CLEAR + W_POW/2 from the opening SIG diagonals
    need = W_SIG / 2 + CLEAR + W_POW / 2 + EPS
    xf = _r(xs + (yp - y1) + need * SQ2)
    neck, full = [p1, (xf, yp)], [(xf, yp), p2]
    fps = [Fp("P1", [Pad("1", "PWR", p1, (FLOOR, FLOOR))], "terminal"), Fp("P2", [Pad("1", "PWR", p2, (0.6, 0.6))], "terminal"),
           Fp("S1", [Pad("1", "SIG1", sig1[0], (0.3, 0.3))], "terminal"), Fp("S2", [Pad("1", "SIG1", sig1[-1], (0.3, 0.3))], "terminal"),
           Fp("S3", [Pad("1", "SIG2", sig2[0], (0.3, 0.3))], "terminal"), Fp("S4", [Pad("1", "SIG2", sig2[-1], (0.3, 0.3))], "terminal"),
           Fp("WL", [top, bot], "wall")]
    tracks = [Track("SIG1", "F.Cu", W_SIG, sig1), Track("SIG2", "F.Cu", W_SIG, sig2),
              Track("PWR", "F.Cu", FLOOR, neck), Track("PWR", "F.Cu", W_POW, full)]
    return Pattern(
        name="gap_middle_neck", title="Three bands through one gap, the plan necks the middle one: drawn necked, not full width",
        kind="solvable", gap_classes=["ho-widths H1: the plan's neck drawn where the neighbour bands were spaced for it"],
        purpose=(f"Two layers, B.Cu closed. A gap {gap:.3f} mm high between two unconnected wall pads (x {x0} .. {x1}) that "
                 f"reach to {edge_off} mm from the board edge. SIG1 and SIG2 (Default, {W_SIG} mm, no neck) run from the "
                 f"left edge through the gap and open 45 deg apart from x {xs}. PWR (POWER, {W_POW} mm, neck floor {FLOOR} mm "
                 f"= the board's minimum track width) runs straight from P1 {p1} between them through the gap to P2 {p2}. "
                 f"The gap fits the three only with PWR at {FLOOR} mm; PWR alone fits it at full width, and at full width in "
                 "the middle it touches no pad (only the SIG wires)."),
        answer=(f"SIG1 and SIG2 at {W_SIG} mm as drawn. PWR at {FLOOR} mm from P1 through the gap until the SIG pair has "
                f"opened ({xf}, {yp}), then {W_POW} mm to P2. One necked stretch, on PWR only, from its pad (neck from pad); "
                "0 DRC, no via, no detour."),
        why="Solvable by construction: the gap and the PWR line are derived from the SIG wires at full width and PWR at its "
            "floor; the walls close every other way on F.Cu, B.Cu is closed.",
        size=(W, H), layers=2, nets=["SIG1", "SIG2", "PWR"], fps=fps,
        connections=[("SIG1", "S1.1", "S2.1"), ("SIG2", "S3.1", "S4.1"), ("PWR", "P1.1", "P2.1")], cuts=[],
        keepouts=[Keepout(["B.Cu"], [(0.0, 0.0), (W, 0.0), (W, H), (0.0, H)])],
        classes=[dict(DEFAULT_CLASS), dict(POWER)], net_patterns=[{"netclass": "POWER", "pattern": "PWR"}],
        ref_tracks=tracks, ref_vias=[],
        witness={"SIG1": ("F.Cu", sig1), "SIG2": ("F.Cu", sig2), "PWR": ("F.Cu", [p1, p2])},
        extra={"how": {"ref_len": {"SIG1": _r(plen(sig1)), "SIG2": _r(plen(sig2)), "PWR": _r(plen([p1, p2]))}, "vias": 0,
                       "neck_net": "PWR", "neck_width": FLOOR, "neck_len": _r(plen(neck)), "gap_mm": _r(gap),
                       "literature": "TopoR 6.3 manual p. 56 (minimum width in bottlenecks only); Popov & Popov 2012 PDF "
                                     "p. 3 (the clearance radius includes the widths of the wires between); Dayan 1997 "
                                     "PDF p. 26 (ERBS spacing for the widths the spokes used)"}})


PATTERNS = {f.__name__: f for f in (gap_middle_neck,)}


def generate(name: str, out: Path, *, drc: bool = False) -> dict:
    pat = PATTERNS[name]()
    bad = clearance_report(pat)
    if bad:
        raise SystemExit(f"{name}: reference breaks a clearance: {bad}")
    d = Path(out) / name
    paths = {"problem": write_board(pat, d / "problem" / f"{name}.kicad_pcb", copper=False),
             "reference": write_board(pat, d / "reference" / f"{name}.kicad_pcb", copper=True)}
    doc = {"name": pat.name, "title": pat.title, "status": STATUS.get(name, "PROPOSED (awaiting approval)"), "purpose": pat.purpose,
           "expected": pat.answer, "why": pat.why, "connections": [{"net": n, "from": a, "to": b} for n, a, b in pat.connections],
           "reference_tracks": [{"net": t.net, "layer": t.layer, "width": t.width, "pts": t.pts} for t in pat.ref_tracks],
           **pat.extra.get("how", {})}
    if drc:
        from harness.patkit import drc_of

        doc["reference_drc"] = drc_of(paths["reference"])
    (d / "expected.json").write_text(json.dumps(doc, indent=2) + "\n")
    return paths


def main(argv: list[str] | None = None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    if argv[:1] == ["--fixture"]:
        import tempfile

        from harness.radii_patterns import model_fixture

        name = argv[1]
        with tempfile.TemporaryDirectory() as tmp:
            paths = generate(name, Path(tmp))
            dst = Path(__file__).resolve().parents[1] / "engine" / "tests" / "fixtures" / "howidth" / f"model-{name}.json"
            print(model_fixture(name, paths["problem"], dst))
        return 0
    drc = "--drc" in argv
    argv = [a for a in argv if a != "--drc"]
    out = Path(argv[0]) if argv else Path(__file__).resolve().parents[1] / "scratch" / "agent-wt" / "wt-ho-widths-runs" / "patterns"
    for name in PATTERNS:
        print(name, *(str(p) for p in generate(name, out, drc=drc).values()))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
