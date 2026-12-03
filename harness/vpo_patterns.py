"""PROPOSED test patterns of branch plan-via-overlap (docs/dev/design/plan-via-overlap.md): two nets' planned vias whose
discs overlap in the plan, and the drawing's relocation of one of them across a third wire's planned path (qmtech
ADV_DDCSDA / ADV_CEC vias 0.377 mm apart, ADV_INT shorted; reports/review-rca-20261203-1013.md section 2c).

NOT in the test suite: the user approves each pattern's PNG first (AGENT_RULES "New test patterns need user approval").
Built with the drc-patterns machinery (harness/drc_patterns.py: same rules, same board writer, same shapely check of
the reference copper; KiCad DRC with --drc). The expected answer is the optimal path under the board's rules.

    python -m harness.vpo_patterns [OUT] [name ...] [--drc]    # OUT/<name>/{problem,reference}/<name>.kicad_pcb
    python -m harness.vpo_patterns --png RUNS OUT [name ...]   # setup | expected | topor per run label (drc_patterns_png)
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

import harness  # noqa: F401  (KiCad isolated before pcbnew)
from harness import drc_patterns as dp
from harness.drc_patterns import CL, EDGE, VIA_D, W, Fp, Pad, Pat, Trk, Via, _r


# ------------------------------------------------------------------------------------------------ via_pair_third_wire
def via_pair_third_wire(xr: float = 5.6, ry: tuple[float, float] = (0.8, 4.2), fw1: float = 3.0, name: str = "via_pair_third_wire") -> Pat:
    """P and Q change layer in one window between an F.Cu wall (left) and a B.Cu wall (right); R runs straight up on
    B.Cu through the window, so P's and Q's vias stand left of R. The vias fit side by side only staggered."""
    Wd, Hd = 10.0, 5.0
    yp, yq = 2.225, 2.775  # 0.55 apart: a via keeps its clearance to the other net's straight track
    fw0 = _r(fw1 - 0.6)  # F.Cu wall: a via cannot stand left of fw1 + CL + VIA_D / 2
    bw0, bw1 = 7.0, 7.6  # B.Cu wall
    lo = _r(fw1 + CL + VIA_D / 2 + 0.005)  # 3.455: the window's left end
    hi = _r(xr - W / 2 - CL - VIA_D / 2 - 0.005)  # 5.045: the last via column left of R
    wall_y0, wall_y1 = EDGE + 0.001, _r(Hd - EDGE - 0.001)
    xq = _r(hi)  # Q's via at the right end, P's one staggered left
    xp = _r(hi - 0.6)
    fps = [
        Fp("P1", [Pad("1", "P", (9.2, yp), (0.4, 0.4))], "generic SMD pad (F.Cu)"),
        Fp("P2", [Pad("1", "P", (0.8, yp), (0.4, 0.4), layer="B.Cu")], "generic SMD pad (B.Cu)"),
        Fp("Q1", [Pad("1", "Q", (9.2, yq), (0.4, 0.4))], "generic SMD pad (F.Cu)"),
        Fp("Q2", [Pad("1", "Q", (0.8, yq), (0.4, 0.4), layer="B.Cu")], "generic SMD pad (B.Cu)"),
        Fp("R1", [Pad("1", "R", (xr, ry[0]), (0.4, 0.4), layer="B.Cu")], "generic SMD pad (B.Cu)"),
        Fp("R2", [Pad("1", "R", (xr, ry[1]), (0.4, 0.4), layer="B.Cu")], "generic SMD pad (B.Cu)"),
        Fp("WF", [Pad("1", None, (_r(0.5 * (fw0 + fw1)), _r(0.5 * Hd)), (_r(fw1 - fw0), _r(wall_y1 - wall_y0)))],
           "no-net F.Cu wall, edge to edge"),
        Fp("WB", [Pad("1", None, (_r(0.5 * (bw0 + bw1)), _r(0.5 * Hd)), (_r(bw1 - bw0), _r(wall_y1 - wall_y0)), layer="B.Cu")],
           "no-net B.Cu wall, edge to edge"),
    ]
    ref = [
        Trk("P", "F.Cu", W, [(9.2, yp), (xp, yp)]),
        Trk("P", "B.Cu", W, [(xp, yp), (0.8, yp)]),
        Trk("Q", "F.Cu", W, [(9.2, yq), (xq, yq)]),
        Trk("Q", "B.Cu", W, [(xq, yq), (0.8, yq)]),
        Trk("R", "B.Cu", W, [(xr, ry[0]), (xr, ry[1])]),
    ]
    return Pat(
        name=name, cluster="VPO", title="two nets' vias in one window beside a third wire: planned apart, R stays straight",
        purpose=f"P and Q run straight from F.Cu pads (right) to B.Cu pads (left), 0.55 mm apart. An F.Cu wall (x {fw0}..{fw1}) "
                f"and a B.Cu wall (x {bw0}..{bw1}), both edge to edge, leave a window for their vias; R runs straight up on "
                f"B.Cu at x {xr} through it, so P and Q cross R on F.Cu and their vias stand at x {lo}..{hi}. Side by side "
                f"(same x) the two vias are 0.55 mm apart, centre to centre; they need {VIA_D + CL:.2f}.",
        answer=f"All three wires straight (P, Q 8.4 mm, R {ry[1] - ry[0]:.1f} mm), 2 vias staggered along their own wires "
               f"(Q's at x {xq}, P's at x {xp}, or any other pair keeping 0.75 mm); every gap >= 0.15. KiCad DRC 0.",
        why="The plan's via-site test is per via against fixed copper only: both vias have a site on their own, so the "
            "plan may put them on top of each other; the drawing then relocates the second via, and a relocation that "
            "only sees drawn copper may put it on R's planned path (qmtech ADV_DDCSDA vs ADV_CEC, ADV_INT shorted).",
        size=(Wd, Hd), nets=["P", "Q", "R"], fps=fps,
        connections=[("P", "P1.1", "P2.1"), ("Q", "Q1.1", "Q2.1"), ("R", "R1.1", "R2.1")],
        ref_tracks=ref, ref_vias=[Via("P", (xp, yp)), Via("Q", (xq, yq))],
        expect={"vias": 2, "layers": {"P": ["B.Cu", "F.Cu"], "Q": ["B.Cu", "F.Cu"], "R": ["B.Cu"]}},
        marks=[{"xy": [_r(0.5 * (lo + hi)), _r(yp - 0.7)], "text": "via window"}])


# ------------------------------------------------------------------------------------------------ via_column_beside_bundle
def via_column_beside_bundle(nx: int = 2, pitch: float = 0.56, name: str = "via_column_beside_bundle") -> Pat:
    """X nets run left to right from B.Cu pads to F.Cu pads; Y nets run straight down on F.Cu just left of the X pads
    (as drc_patterns.via_before_crossing), so each X via stands between the Y bundle and its pad. The X nets are
    closer than a via plus clearance: their vias fit only staggered (two columns)."""
    Wd, Hd = 9.6, 9.0
    ys = [_r(3.4 + pitch * i) for i in range(nx)]
    xy = [6.0, 6.5, 7.0]  # three Y nets straight down on F.Cu
    xa, xb = 1.5, 9.0
    x1 = _r(xy[-1] + W / 2 + CL + VIA_D / 2 + 0.01)  # first via column right of the Y bundle
    x2 = _r(x1 + ((VIA_D + CL) ** 2 - pitch ** 2) ** 0.5 + 0.01)  # second column: staggered by one via plus clearance
    fps, ref, vias, nets, conns = [], [], [], [], []
    for i, y in enumerate(ys):
        n = f"X{i + 1}"
        xv = x1 if i % 2 == 0 else x2
        nets.append(n)
        fps += [Fp(f"XA{i + 1}", [Pad("1", n, (xa, y), (0.4, 0.4), layer="B.Cu")]), Fp(f"XB{i + 1}", [Pad("1", n, (xb, y), (0.4, 0.4))])]
        conns.append((n, f"XA{i + 1}.1", f"XB{i + 1}.1"))
        ref += [Trk(n, "B.Cu", W, [(xa, y), (xv, y)]), Trk(n, "F.Cu", W, [(xv, y), (xb, y)])]
        vias.append(Via(n, (xv, y)))
    for k, x in enumerate(xy):
        n = f"Y{k + 1}"
        nets.append(n)
        fps += [Fp(f"YT{k + 1}", [Pad("1", n, (x, 0.9), (0.3, 0.8))]), Fp(f"YB{k + 1}", [Pad("1", n, (x, _r(Hd - 0.9)), (0.3, 0.8))])]
        conns.append((n, f"YT{k + 1}.1", f"YB{k + 1}.1"))
        ref.append(Trk(n, "F.Cu", W, [(x, 0.9), (x, _r(Hd - 0.9))]))
    return Pat(
        name=name, cluster="VPO", title="vias of close nets beside a bundle: staggered, never moved across the bundle",
        purpose=f"{nx} nets X run left to right from B.Cu pads to F.Cu pads, {pitch} mm apart; three nets Y run straight down on "
                f"F.Cu left of the X pads. Each X net needs one via right of the Y bundle (it is on B.Cu under the bundle). "
                f"Side by side (same x) two X vias are {pitch} mm apart, centre to centre; they need {VIA_D + CL:.2f}.",
        answer=f"All wires straight; the X vias staggered in two columns, x {x1} and {x2} (every gap >= 0.15). KiCad DRC 0.",
        why="The plan's via-site test is per via against fixed copper only: each X via has a site on its own, so the plan "
            "may put two of them on top of each other; the drawing then relocates one, and a relocation that sees only "
            "drawn copper may move it left across the Y bundle's planned paths (qmtech ADV_DDCSDA vs ADV_CEC: ADV_INT shorted).",
        size=(Wd, Hd), nets=nets, fps=fps, connections=conns, ref_tracks=ref, ref_vias=vias, expect={"vias": nx},
        marks=[{"xy": [x1, _r(ys[0] - 0.6)], "text": "two via columns"}])


# ------------------------------------------------------------------------------------------------ via_beside_pin_row
def via_beside_pin_row(qx: float = 8.0, padx: float = 4.5, name: str = "via_beside_pin_row") -> Pat:
    """A pin row (0.5 mm pitch, F.Cu, as a QFP side). P leaves its pin up to a B.Cu pad just above the row, so its
    via stands between the pin tips and that pad. Q, the next pin, dives to B.Cu too, right of P. H, the pin left of
    P, runs straight up on F.Cu past P's pad."""
    Wd, Hd = 9.0, 7.6
    yr = 6.0  # pin row centre; pins 0.3 x 1.6 (tips at y 5.2)
    xh, xp, xq = 4.0, 4.5, 5.0
    pins = [("1", None, 3.0), ("2", None, 3.5), ("3", "H", xh), ("4", "P", xp), ("5", "Q", xq), ("6", None, 5.5), ("7", None, 6.0)]
    fps = [Fp("U1", [Pad(n, net, (x, yr), (0.3, 1.6)) for n, net, x in pins], "QFP side, 0.5 mm pitch (pads only)"),
           Fp("R1", [Pad("1", "P", (padx, 3.6), (0.8, 0.95), layer="B.Cu")], "0603 pad (B.Cu)"),
           Fp("H2", [Pad("1", "H", (xh, 0.8), (0.4, 0.4))], "generic SMD pad (F.Cu)"),
           Fp("Q2", [Pad("1", "Q", (qx, 1.0), (0.4, 0.4), layer="B.Cu")], "generic SMD pad (B.Cu)")]
    yv = _r(yr - 0.8 - CL - VIA_D / 2 - 0.05)  # 4.7: a via right above the pin tips
    xpv = _r(xh + W / 2 + CL + VIA_D / 2 + 0.005)  # 4.555: P's via keeps H's clearance
    xqv = _r(xpv + VIA_D + CL + 0.005)  # Q's via one via plus clearance right of it
    ref = [Trk("H", "F.Cu", W, [(xh, _r(yr - 0.8)), (xh, 0.8)]),
           Trk("P", "F.Cu", W, [(xp, _r(yr - 0.8)), (xp, yv), (xpv, yv)]), Trk("P", "B.Cu", W, [(xpv, yv), (padx, 3.6)]),
           Trk("Q", "F.Cu", W, [(xq, _r(yr - 0.8)), (xqv, yv)]), Trk("Q", "B.Cu", W, [(xqv, yv), (qx, 1.0)])]
    return Pat(
        name=name, cluster="VPO", title="two vias above a pin row beside a third wire: planned apart, H straight",
        purpose="A QFP side (F.Cu pins, 0.5 mm pitch) at the bottom. P goes from its pin to a B.Cu 0603 pad right above "
                "the row, Q from the next pin to a B.Cu pad up right; both dive just above the pin tips. H, the pin left "
                "of P, runs straight up on F.Cu past P's pad.",
        answer=f"H straight; P's via at ({xpv}, {yv}) beside H, Q's via one via plus clearance right of it ({xqv}); every gap >= 0.15.",
        why="Each via alone has a site above the pin tips, side by side they overlap; the plan's site test saw fixed "
            "copper only, and the drawing's relocation of the second via saw only the corridors of its own triangle "
            "(qmtech R_EXT's via moved onto ADV_HPD's corridor next to its 0603 pad; HPD necked and violates clearance).",
        size=(Wd, Hd), nets=["H", "P", "Q"], fps=fps,
        connections=[("H", "U1.3", "H2.1"), ("P", "U1.4", "R1.1"), ("Q", "U1.5", "Q2.1")],
        ref_tracks=ref, ref_vias=[Via("P", (xpv, yv)), Via("Q", (xqv, yv))], expect={"vias": 2},
        marks=[{"xy": [xp, _r(yv - 0.6)], "text": "via room"}])


PATTERNS = {"via_beside_pin_row": via_beside_pin_row,
            "r2": lambda: via_beside_pin_row(6.0, 4.4, "r2"),
            "r3": lambda: via_beside_pin_row(2.0, 4.5, "r3"),
            "via_column_beside_bundle": via_column_beside_bundle,
            "c4": lambda: via_column_beside_bundle(4, 0.56, "c4"),
            "c3": lambda: via_column_beside_bundle(3, 0.6, "c3"),
            "via_pair_third_wire": via_pair_third_wire,
            "v2": lambda: via_pair_third_wire(5.0, (1.5, 3.5), 3.0, "v2"),
            "v3": lambda: via_pair_third_wire(5.0, (0.8, 4.2), 3.6, "v3"),
            "v4": lambda: via_pair_third_wire(4.6, (1.6, 3.4), 3.0, "v4"),
            "v5": lambda: via_pair_third_wire(5.2, (1.2, 3.8), 3.8, "v5")}


def generate(name: str, out: Path, *, drc: bool = False) -> dict:
    pat = PATTERNS[name]()
    bad = dp.clearance_report(pat)
    if bad:
        raise SystemExit(f"{name}: reference breaks a clearance: {bad}")
    d = Path(out) / name
    paths = {"problem": dp.write_board(pat, d / "problem" / f"{name}.kicad_pcb", copper=False),
             "reference": dp.write_board(pat, d / "reference" / f"{name}.kicad_pcb", copper=True)}
    doc = dp.expected_doc(pat)
    if drc:
        from harness.drc import run_drc

        rep = run_drc(paths["reference"], d / "reference" / "drc.json")
        doc["reference_drc"] = {"violations": len(rep.violations), "unconnected": len(rep.unconnected),
                                "detail": [str(v) for v in rep.violations][:10]}
    (d / "expected.json").write_text(json.dumps(doc, indent=2) + "\n")
    return paths


def png(argv: list[str]) -> int:
    from harness import drc_patterns_png as pp

    pp.PATTERNS, pp.PARKED, pp.ROUND = PATTERNS, {}, {}
    return pp.main(argv)


def main(argv: list[str] | None = None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    if argv and argv[0] == "--png":
        return png(argv[1:])
    drc = "--drc" in argv
    argv = [a for a in argv if a != "--drc"]
    out = Path(argv[0]) if argv else Path(__file__).resolve().parents[1] / "scratch" / "vpo-patterns" / "boards"
    names = argv[1:] or list(PATTERNS)
    if len(names) > 1:  # one fresh process per pattern (KiCad's KIID sequence, as drc_patterns)
        import subprocess

        for name in names:
            subprocess.run([sys.executable, "-m", "harness.vpo_patterns", str(out), name] + (["--drc"] if drc else []), check=True)
        return 0
    for name in names:
        print(name, *(str(p) for p in generate(name, out, drc=drc).values()))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
