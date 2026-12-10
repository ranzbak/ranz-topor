"""Test patterns for fanout-via-size (docs/dev/design/fanout-via-size.md; user 2026-12-07): a plane stub weighs
via size and distance as one price, and a fan-out pad with no via site joins its decoupling cap's via. NOT in the test
suite (APPROVED by the user 2026-12-07): tests/test_drc_patterns_e2e.py routes each one (marker drcpat).

    python -m harness.fanout_via_patterns OUT [name ...]   # OUT/<name>/{problem,reference}/<name>.kicad_pcb + expected.json
    tools/drc_patterns_run.sh OUT RUNS SITE <names>          # route (CFGS=default)
    python -m harness.fanout_via_patterns --png RUNS PNG     # setup | expected | each routed arm, per pattern

All boards: 4 copper layers, GND plane on In1.Cu (harness/drc_patterns.py write_board), Board Setup as the drc
patterns (clearance 0.15, track 0.2), net class via 0.8 / 0.4 mm and one smaller pre-defined via 0.5 / 0.3 mm.
- fanout_via_row: a 0.5 mm pin row U1 (pads 0.25 x 1.2 mm, GND = pin 5) with two foreign-net pads X1 (0.6 mm, 0.7 mm
  apart) 1.3 mm past the pin tips below and a foreign-net bar X2 0.5 mm past them above. The 0.8 mm via (with the
  plane's 0.15 mm minimum width round it and the clearance) fits only beyond X1, 3.6 mm out; the 0.5 mm via fits
  between the pin tips and X1, 1.2 mm out. Expected: the 0.5 mm via there (pi x 0.3 = 0.94 mm >= the 0.25 mm pad;
  2.4 mm closer for 0.3 mm less diameter, price 2 x 0.3 = 0.6 mm). Main: the 0.8 mm via 3.6 mm out, below X1.
- fanout_via_wide: a 3.0 x 2.0 mm GND pad (power inductor L1.1; L1.2 VCC 1.0 mm above it) in open space below. Expected: the net class via right off its long
  side (pi x 0.3 = 0.94 mm < 2.0 mm: no smaller via; the ring of sites starts at the pad edge). Main: the class via
  0.6 mm further out (its ring started at the pad's circumradius).
- fanout_via_join: the GND pin U1.5 of the row has no via site and no via to share in a straight line (the IC's
  exposed pad, VDD, 0.6 mm above the pin tips; the decoupling cap C1 0.55 mm below; the neighbour pins on both sides).
  GND is also poured on F.Cu (solid pad connection, 0.15 mm clearance: the fill reaches U1.5), stitched to the In1.Cu plane by two vias in the corners. Expected: U1.5 joins C1.1's via by a straight stub from its centre to C1.1's centre;
  C1.1's own 0.5 mm via beside C1.1 (the class via does not fit there). Main: U1.5 a track into the F.Cu fill (RCA A1).
"""
from __future__ import annotations

import dataclasses
import json
import sys
import textwrap
from toporlib.drc import fmt_split
from pathlib import Path

import harness  # noqa: F401  (KiCad isolated before pcbnew)
import pcbnew

from harness import drc_patterns as D

STATUS = "APPROVED by user 2026-12-07"
PROPOSED = {"fanout_via_join_close"}  # not approved: never in the suite


def status(name: str) -> str:
    return "PROPOSED (awaiting approval)" if name in PROPOSED else STATUS
CLASS = {**D.DEFAULT_CLASS, "via_diameter": 0.8, "via_drill": 0.4}
SMALL = (0.5, 0.3)
CROWD = 0.15  # the GND plane's minimum width (write_board)


def _row(gnd_net="GND"):
    nets = ["S1", "S2", "S3", "S4", gnd_net, "S6", "S7", "S8", "S9"]  # one pad per net: nothing else to route
    return [D.Pad(str(k + 1), n, (8.0 + 0.5 * k, 10.0), (0.25, 1.2)) for k, n in enumerate(nets)]


def fanout_via_row() -> D.Pat:
    # geometry from a scan of X1's distance (engine unit test, the same rules): X1 at y 11.9-12.0 left neither via a
    # site between it and the pins, at 12.4 and further the 0.8 mm via fits there too; 12.2 is in the middle
    ys = 11.2  # the 0.5 mm via's first clean site straight below the pin (0.1 mm steps from the pad edge)
    fps = [D.Fp("U1", _row()),
           D.Fp("X1", [D.Pad("1", "X1", (9.35, 12.2), (0.6, 0.6)), D.Pad("2", "X2", (10.65, 12.2), (0.6, 0.6))]),
           D.Fp("X2", [D.Pad("1", "X3", (10.0, 8.6), (6.0, 0.6))])]
    return D.Pat(
        name="fanout_via_row", cluster="fanout-via-size", title="Pin-row GND pin: a smaller via near the pin beats the class via far out",
        purpose="fanout-via-size: every allowed via size is compared at its best site; size and distance are one price",
        answer=f"U1.5: a {D.W} mm stub straight down to a {SMALL[0]} / {SMALL[1]} mm GND via at y {ys:.2f}, between the pin tips and X1",
        why="user 2026-12-07 (review marks 03.2, 09.4): a 0.8 mm via 2-2.6 mm from the pin where a 0.56 mm one fits 1.7 mm out",
        size=(20.0, 20.0), nets=["GND", "S1", "S2", "S3", "S4", "S6", "S7", "S8", "S9", "X1", "X2", "X3"], fps=fps, connections=[],
        ref_tracks=[D.Trk("GND", "F.Cu", D.W, [(10.0, 10.0), (10.0, ys)])],
        ref_vias=[D.Via("GND", (10.0, ys), *SMALL)],
        expect={"vias": 1, "via_at": {"GND": [10.0, ys]}, "via_tol_mm": 0.15, "via_d": {"GND": SMALL[0]}},
        marks=[{"xy": [11.2, ys], "text": "0.5 mm via, 1.2 mm out"}, {"xy": [11.2, 13.6], "text": "0.8 mm via: only past X1"}],
        planes=[("GND", "In1.Cu")])


def fanout_via_wide() -> D.Pat:
    yv = 10.0 + 1.0 + 0.4 + 0.05  # pad half height + class via radius + the 0.1 mm site step past the edge, rounded up
    fps = [D.Fp("L1", [D.Pad("1", "GND", (10.0, 10.0), (3.0, 2.0)), D.Pad("2", "VCC", (10.0, 7.0), (3.0, 2.0))])]
    return D.Pat(
        name="fanout_via_wide", cluster="fanout-via-size", title="Wide GND pad: the net class via right off its long side",
        purpose="fanout-via-size: pi x drill >= the pad's narrow side keeps the class via on a wide pad; the ring of sites starts at the pad edge",
        answer=f"L1.1: a {D.W} mm stub to a 0.8 / 0.4 mm GND via just off its outer long side (y {yv:.2f})",
        why="user 2026-12-07: a smaller via only while pi x drill >= the pad width; the via close to the pad",
        size=(20.0, 16.0), nets=["GND", "VCC"], fps=fps, connections=[],
        ref_tracks=[D.Trk("GND", "F.Cu", D.W, [(10.0, 10.0), (10.0, yv)])],
        ref_vias=[D.Via("GND", (10.0, yv), 0.8, 0.4)],
        expect={"vias": 1, "via_at": {"GND": [10.0, round(yv, 3)]}, "via_tol_mm": 0.2, "via_d": {"GND": 0.8}},
        marks=[{"xy": [11.6, yv + 0.3], "text": "class via at the pad edge"}],
        planes=[("GND", "In1.Cu")])


def fanout_via_join() -> D.Pat:
    fps = [D.Fp("U1", _row() + [D.Pad("10", "VDD", (10.0, 8.0), (3.0, 1.6))]),
           D.Fp("C1", [D.Pad("1", "GND", (10.0, 11.4), (0.5, 0.5)), D.Pad("2", "VC1", (10.0, 12.4), (0.5, 0.5))],
                lib="Capacitor_SMD:C_0402_1005Metric"),
           D.Fp("C2", [D.Pad("1", "A2", (8.4, 11.4), (0.5, 0.5)), D.Pad("2", "B2", (8.4, 12.4), (0.5, 0.5))]),
           D.Fp("C3", [D.Pad("1", "A3", (11.6, 11.4), (0.5, 0.5)), D.Pad("2", "B3", (11.6, 12.4), (0.5, 0.5))])]
    # C1.1's via beside it: the 0.5 mm via (0.25 pad half width + via radius + step; pi x 0.3 >= its 0.5 mm side); the
    # class via does not fit there (C3.1 0.65 mm on)
    xv = 10.25 + 0.25 + 0.05
    return D.Pat(
        name="fanout_via_join", cluster="fanout-via-size", title="GND pin with no via room joins its decoupling cap's via",
        purpose="fanout-via-size (b): a fan-out pad with no via site of any size joins a nearby same-net passive pad's via",
        answer=f"U1.5: a {D.W} mm stub straight down from its centre to C1.1's centre; C1.1: its own {SMALL[0]} mm GND via beside it (x {xv:.2f})",
        why="user 2026-12-07: when no via site is found along the IC pad's stub, use the via of its decoupling cap's GND pad",
        size=(20.0, 20.0), nets=["GND", "VDD", "VC1", "S1", "S2", "S3", "S4", "S6", "S7", "S8", "S9", "A2", "B2", "A3", "B3"], fps=fps, connections=[],
        ref_tracks=[D.Trk("GND", "F.Cu", D.W, [(10.0, 10.0), (10.0, 11.4)]), D.Trk("GND", "F.Cu", D.W, [(10.0, 11.4), (xv, 11.4)])],
        ref_vias=[D.Via("GND", (xv, 11.4), *SMALL)],  # expect "vias" 3: + the board's 2 stitching vias
        expect={"vias": 3, "open_pads": [], "join": {"from": "U1.5", "to": "C1.1"}, "via_at": {"GND": [round(xv, 3), 11.4]}, "via_tol_mm": 0.15},
        marks=[{"xy": [12.4, 10.7], "text": "U1.5 -> C1.1 centre"}, {"xy": [10.0, 7.0], "text": "U1 exposed pad (VDD)"}],
        planes=[("GND", "In1.Cu")])


def fanout_via_join_close() -> D.Pat:
    """PROPOSED (stub-angles r6b, not in the suite): fanout_via_join with C1 0.35 mm below the pin tips instead of 0.55 mm.
    The space beside C1.1 towards C3 is the same, but the close spot left of C1.1 (fvs-tip's answer) now has room for
    the 0.5 mm via. Target (user 2026-12-07): C1.1's via is that close small via, its stub on the 45 degree grid; the
    0.8 mm via 2.8 mm out must lose."""
    pat = fanout_via_join()
    dy = -0.2
    for fp in pat.fps[1:]:
        fp.pads = [dataclasses.replace(q, pos=(q.pos[0], q.pos[1] + dy)) for q in fp.pads]
    xe, (xv, yv) = 9.565, (9.455, 11.31)  # axis leg left, then the diagonal down to the via (fvs-tip: 9.46, 11.31)
    pat.name = "fanout_via_join_close"
    pat.title = "GND pin with no via room (C1 0.35 mm below the pin tips) joins its decoupling cap's via"
    pat.answer = (f"U1.5: a {D.W} mm stub straight down from its centre to C1.1's centre; C1.1: its own {SMALL[0]} mm GND via "
                  f"close on its left ({xv:.2f}, {yv:.2f}), the stub a short axis leg then 45 degrees")
    pat.ref_tracks = [D.Trk("GND", "F.Cu", D.W, [(10.0, 10.0), (10.0, 11.2)]),
                      D.Trk("GND", "F.Cu", D.W, [(10.0, 11.2), (xe, 11.2), (xv, yv)])]
    pat.ref_vias = [D.Via("GND", (xv, yv), *SMALL)]
    pat.expect = {**pat.expect, "via_at": {"GND": [xv, yv]}, "via_d": {"GND": SMALL[0]}}
    return pat


PATTERNS = {f.__name__: f for f in (fanout_via_row, fanout_via_wide, fanout_via_join, fanout_via_join_close)}
F_CU_GND = {"fanout_via_join", "fanout_via_join_close"}  # GND poured on F.Cu too (solid; main gives U1.5 a track into it)


def write(pat: D.Pat, path: Path, *, copper: bool) -> Path:
    """drc_patterns.write_board with this file's net class via and pre-defined vias (and the F.Cu GND pour)."""
    D.write_board(pat, path, copper=copper)
    if pat.name in F_CU_GND:
        # solid pad connection at the board clearance: the fill reaches U1.5 between its neighbour pins, so it is a
        # fan-out pad (a pad the fill does not reach is an old plane stub and gets a wire to the fill instead)
        b = pcbnew.LoadBoard(str(path))
        z = pcbnew.ZONE(b)
        z.SetLayer(pcbnew.F_Cu)
        z.SetNet(b.FindNet("GND"))
        z.SetLocalClearance(int(CROWD * D.MM))
        z.SetMinThickness(int(CROWD * D.MM))
        z.SetPadConnection(pcbnew.ZONE_CONNECTION_FULL)
        ol = z.Outline()
        ol.NewOutline()
        w, h = pat.size
        for x, y in ((0.5, 0.5), (w - 0.5, 0.5), (w - 0.5, h - 0.5), (0.5, h - 0.5)):
            ol.Append(int(x * D.MM), int(y * D.MM))
        b.Add(z)
        # two GND stitching vias in the corners: F.Cu pour and In1.Cu plane are one component of the net, as on a
        # real board (unstitched, the In1.Cu plane is not the net's main copper and no via may land in it)
        for x, y in ((1.5, 1.5), (w - 1.5, h - 1.5)):
            v = pcbnew.PCB_VIA(b)
            v.SetPosition(pcbnew.VECTOR2I(int(x * D.MM), int(y * D.MM)))
            v.SetWidth(int(0.8 * D.MM))
            v.SetDrill(int(0.4 * D.MM))
            v.SetNet(b.FindNet("GND"))
            b.Add(v)
        pcbnew.ZONE_FILLER(b).Fill(b.Zones())
        pcbnew.SaveBoard(str(path), b)
    D.write_project_file(path, rules=dict(D.RULES), classes=[dict(CLASS)])
    pro = path.with_suffix(".kicad_pro")
    doc = json.loads(pro.read_text())
    doc["board"]["design_settings"]["via_dimensions"] = [{"diameter": 0.0, "drill": 0.0}, {"diameter": SMALL[0], "drill": SMALL[1]},
                                                         {"diameter": 0.8, "drill": 0.4}]
    pro.write_text(json.dumps(doc, indent=2))
    return path


def generate(out: Path, names) -> list[Path]:
    done = []
    for name in names:
        pat = PATTERNS[name]()
        d = Path(out) / name
        p = write(pat, d / "problem" / f"{name}.kicad_pcb", copper=False)
        write(pat, d / "reference" / f"{name}.kicad_pcb", copper=True)
        doc = {**D.expected_doc(pat), "status": status(name), "rules_assumed": {"authority": "board"}}
        (d / "expected.json").write_text(json.dumps(doc, indent=2) + "\n")
        done.append(p)
    return done


def pngs(runs: Path, out: Path) -> list[Path]:
    """setup | expected | each routed arm (RUNS/<arm>/<name>/<name>-topor/<name>.kicad_pcb), with the via sizes."""
    import matplotlib.pyplot as plt

    from harness import drc_patterns_png as P

    out.mkdir(parents=True, exist_ok=True)
    done = []
    for name, make in PATTERNS.items():
        pat = make()
        arms = sorted(c.name for c in runs.iterdir() if (c / name / f"{name}-topor" / f"{name}.kicad_pcb").exists())
        n = 2 + len(arms)
        Wd, Hd = pat.size
        fig, ax = plt.subplots(1, n, figsize=(4.6 * n, 4.6 * Hd / Wd + 1.4))
        P._base(ax[0], pat, "setup (GND plane on In1.Cu" + (", GND poured on F.Cu" if name in F_CU_GND else "") + ")")
        P._marks(ax[0], pat)
        P._base(ax[1], pat, "\n".join(textwrap.wrap(f"expected: {pat.answer}", 55)))
        P._copper(ax[1], [(t.layer, t.net, t.width, t.pts) for t in pat.ref_tracks], [(v.pos[0], v.pos[1], v.dia, v.net) for v in pat.ref_vias])
        for k, arm in enumerate(arms, start=2):
            run = runs / arm / name
            segs, vias = P.read_copper(run / f"{name}-topor" / f"{name}.kicad_pcb")
            m = json.loads((run / f"{name}--metrics.json").read_text()) if (run / f"{name}--metrics.json").exists() else {}
            vtxt = ", ".join(f"{d:.2f} mm at ({x:.2f}, {y:.2f})" for x, y, d, *_ in vias) or "none"
            P._base(ax[k], pat, "\n".join(textwrap.wrap(f"{arm}: vias {vtxt}; DRC new {fmt_split(m.get('drc_by_type_new'), m.get('drc_by_type_pre'))}, unconnected {m.get('unconnected', '?')}", 55)))
            P._copper(ax[k], segs, vias)
        fig.suptitle(f"{name}: {pat.title} [{status(name)}]\n{pat.why}", fontsize=9)
        fig.tight_layout()
        p = out / f"{name}.png"
        fig.savefig(p, dpi=130)
        plt.close(fig)
        done.append(p)
    return done


def main(argv: list[str] | None = None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    if argv[:1] == ["--png"]:
        print("\n".join(map(str, pngs(Path(argv[1]), Path(argv[2])))))
        return 0
    names = argv[1:] or list(PATTERNS)
    if len(names) > 1:  # one fresh process per pattern (KiCad's KIID sequence, as harness/drc_patterns.py)
        import subprocess

        for name in names:
            subprocess.run([sys.executable, "-m", "harness.fanout_via_patterns", argv[0], name], check=True)
        return 0
    print("\n".join(map(str, generate(Path(argv[0]), names))))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
