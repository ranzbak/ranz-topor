"""Test patterns of branch draw-loss-shorts: one tiny board per drawing mechanism that turns a legal plan into a short
(reports/draw-loss-shorts-rca-*.md). The user approves each PNG first; APPROVED ones are in the suite
(tests/test_drc_patterns_e2e.py): M1 via_band_side (user 2026-11-27: "via_band_side.png is a good pattern, lets go and
fix the engine so it can handle it").

Built with the drc-patterns machinery (harness/drc_patterns.py: same rules, same board writer, same shapely check of
the reference copper; KiCad DRC with --drc). The expected answer is the optimal path under the board's rules.

    python -m harness.dls_patterns [OUT] [name ...] [--drc]    # OUT/<name>/{problem,reference}/<name>.kicad_pcb
    python -m harness.dls_patterns --png RUNS OUT [name ...]   # setup | expected | topor per run label (drc_patterns_png)
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

import harness  # noqa: F401  (KiCad isolated before pcbnew)
from harness import drc_patterns as dp
from harness.drc_patterns import CL, VIA_D, VIA_DR, W, Fp, Pad, Pat, Trk, Via, _r

PWR_W = 0.5  # the wide net's class width
PWR_CLASS = {"name": "PWR", "track_width": PWR_W, "clearance": CL}


def _wall(ref: str, x: float, y0: float, y1: float, *, size=(0.8, 0.9), pitch=1.0, layer="F.Cu") -> Fp:
    """A column of no-net SMD pads on one layer (an obstacle for vias only, when on F.Cu: B.Cu stays free)."""
    n = int(round((y1 - y0) / pitch)) + 1
    return Fp(ref, [Pad(str(i + 1), None, (x, _r(y0 + i * pitch)), size, layer=layer) for i in range(n)],
              "generic SMD pad column (no net)")


# ------------------------------------------------------------------------------------------------ M1 via_band_side
def via_band_side() -> Pat:
    """M1: a planned via sits where a neighbour's taut band runs (the band passes through the via disc). The plan
    keeps the via on one side of the band (topology), the drawing must bend the band round it and push the wide
    wire beyond aside."""
    Wd, Hd = 10.0, 8.4
    xs, xq = 5.0, 5.6  # S's and Q's straight lines (pads)
    wall_e = 4.3  # east edge of the F.Cu wall: the via cannot stand west of x = wall_e + CL + VIA_D / 2
    xv = _r(wall_e + CL + VIA_D / 2 + 0.005)  # the via's only column (4.755)
    ya = 4.2
    xs2 = _r(xv + VIA_D / 2 + CL + W / 2 + 0.005)  # S round the via (5.31)
    xq2 = _r(xs2 + W / 2 + CL + PWR_W / 2 + 0.005)  # Q round S (5.815)
    fps = [
        Fp("S", [Pad("1", "S", (xs, 0.75), (0.3, 0.5), layer="B.Cu"), Pad("2", "S", (xs, 7.65), (0.3, 0.5), layer="B.Cu")], "generic SMD pads"),
        Fp("Q", [Pad("1", "Q", (xq, 0.6), (0.6, 0.6), layer="B.Cu"), Pad("2", "Q", (xq, 7.8), (0.6, 0.6), layer="B.Cu")], "generic SMD pads"),
        Fp("A1", [Pad("1", "A", (8.5, ya), (0.6, 0.6))], "generic SMD pad (F.Cu)"),
        Fp("A2", [Pad("1", "A", (0.75, ya), (0.6, 0.6), layer="B.Cu")], "generic SMD pad (B.Cu)"),
        _wall("WL", _r(wall_e - 0.4), 0.8, 7.4, pitch=1.1),
    ]
    d = 0.6  # 45 deg legs
    ref = [
        Trk("A", "F.Cu", W, [(8.5, ya), (xv, ya)]),
        Trk("A", "B.Cu", W, [(xv, ya), (0.75, ya)]),
        Trk("S", "B.Cu", W, [(xs, 0.75), (xs, _r(ya - 1.2 - (xs2 - xs))), (xs2, _r(ya - 1.2)), (xs2, _r(ya + 1.2)),
                             (xs, _r(ya + 1.2 + (xs2 - xs))), (xs, 7.65)]),
        Trk("Q", "B.Cu", PWR_W, [(xq, 0.6), (xq, _r(ya - 1.2 - d - (xq2 - xq))), (xq2, _r(ya - 1.2 - d)), (xq2, _r(ya + 1.2 + d)),
                                 (xq, _r(ya + 1.2 + d + (xq2 - xq))), (xq, 7.8)]),
    ]
    return Pat(
        name="via_band_side", cluster="M1", title="a via planned on a neighbour's band: the band bends round it, the wide wire makes room",
        purpose="S (0.2 mm, B.Cu) and the wide Q (0.5 mm, B.Cu) run straight up side by side, edge to edge of the board (no way round their ends). A runs from its F.Cu pad on "
                "the right across both (on F.Cu) to its B.Cu pad on the left, so its via stands left of S. A column of "
                "no-net F.Cu pads (left) leaves the via one column only, x = 4.755: on S's straight line (S at x = 5.0, inside the via disc).",
        answer="1 via (A), at x = 4.755 beside the pad column. S bends right round the via (x 5.31 for 2.4 mm), Q bends "
               "right round S (x 5.815); every gap at clearance 0.15. KiCad DRC 0.",
        why="The via's only site is on S's taut line, so S's plan band runs through the via disc. The plan still says S "
            "passes the via on its right (A's B.Cu run leaves the via to the left). Main's ERBS takes a feature its "
            "band runs through as the plan's accepted violation (erbs.rs:1368, no side), so Q's band is kept straight "
            "next to S's line and S is forced through the via or Q (esp IO9_BOOT vs the +3V3 via and +BATT).",
        size=(Wd, Hd), nets=["S", "Q", "A"], fps=fps,
        connections=[("S", "S.1", "S.2"), ("Q", "Q.1", "Q.2"), ("A", "A1.1", "A2.1")],
        ref_tracks=ref, ref_vias=[Via("A", (xv, ya))],
        expect={"vias": 1, "layers": {"S": ["B.Cu"], "Q": ["B.Cu"], "A": ["B.Cu", "F.Cu"]}},
        marks=[{"xy": [xv, ya], "text": "via's only column"}],
        classes=[PWR_CLASS], class_patterns=[{"netclass": "PWR", "pattern": "Q"}])


PATTERNS = {"via_band_side": via_band_side}
# Approval state per pattern (the PNG title and expected.json "status").
STATUS = {"via_band_side": "APPROVED (user 2026-11-27)"}


def generate(name: str, out: Path, *, drc: bool = False) -> dict:
    pat = PATTERNS[name]()
    bad = dp.clearance_report(pat)
    if bad:
        raise SystemExit(f"{name}: reference breaks a clearance: {bad}")
    d = Path(out) / name
    paths = {"problem": dp.write_board(pat, d / "problem" / f"{name}.kicad_pcb", copper=False),
             "reference": dp.write_board(pat, d / "reference" / f"{name}.kicad_pcb", copper=True)}
    doc = dp.expected_doc(pat)
    doc["status"] = STATUS.get(name, "PROPOSED (awaiting approval)")
    if drc:
        from harness.kicad_env import run_drc

        rep = run_drc(paths["reference"], d / "reference" / "drc.json")
        doc["reference_drc"] = {"violations": len(rep.violations), "unconnected": len(rep.unconnected),
                                "detail": [str(v) for v in rep.violations][:10]}
    (d / "expected.json").write_text(json.dumps(doc, indent=2) + "\n")
    return paths


def png(argv: list[str]) -> int:
    from harness import drc_patterns_png as pp

    pp.PATTERNS, pp.PARKED, pp.ROUND = PATTERNS, {}, {n: "approved" for n, st in STATUS.items() if st.startswith("APPROVED")}
    return pp.main(argv)


def main(argv: list[str] | None = None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    if argv and argv[0] == "--png":
        return png(argv[1:])
    drc = "--drc" in argv
    argv = [a for a in argv if a != "--drc"]
    out = Path(argv[0]) if argv else Path(__file__).resolve().parents[1] / "scratch" / "dls-patterns" / "boards"
    names = argv[1:] or list(PATTERNS)
    if len(names) > 1:  # one fresh process per pattern (KiCad's KIID sequence, as drc_patterns)
        import subprocess

        for name in names:
            subprocess.run([sys.executable, "-m", "harness.dls_patterns", str(out), name] + (["--drc"] if drc else []), check=True)
        return 0
    for name in names:
        print(name, *(str(p) for p in generate(name, out, drc=drc).values()))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
