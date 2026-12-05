"""Small KiCad projects that answer "does KiCad's Cleanup accept this copper?" by the real dialog, not by asking
(user 2026-11-26: "create a test KiCad project, and run Cleanup Tracks & Vias with the option to remove dangling
tracks. If the track is gone after the cleanup, it was not good.").

  python -m harness.kicad_accepts <out_dir>        writes <out_dir>/pad_centre.kicad_pcb (+ .kicad_pro)
  python -m harness.kicad_accepts <out_dir> shorting   writes <out_dir>/shorting.kicad_pcb (see SHORTING)
  python -m harness.kicad_accepts <out_dir> clearance_floor   writes <out_dir>/clearance_floor.* (see CLEARANCE_FLOOR)
  python -m harness.kicad_accepts <out_dir>/clearance_floor.kicad_pcb clearance_floor_check   (a second process) writes
      its engine model <out_dir>/model.json and the kicad-cli DRC <out_dir>/drc.json (isolated KiCad home) and prints
      the DRC net pairs (CLEARANCE_FLOOR_DRC; KiCad 10.0.8)

Run the real dialog on it (Xephyr, its own KiCad home, every box on):
  tools/gui_e2e.sh <out_dir>/pad_centre.kicad_pcb <run_dir> --existing --cleanup --display :6
and compare <run_dir>/cleanup/after/pad_centre.kicad_pcb with the input per net (:func:`gone_by_net`). The board is
kept as a regression fixture (tests/fixtures/kicad_accepts/pad_centre.kicad_pcb, its dialog result in
tests/test_kicad_accepts.py, replayed there with harness.cleanup_check, which matched the dialog).

pad_centre (draw-via-neck r7, verifier vfy-draw-via-neck-r6 F1/F2): one net per case, each a pad P of the case (the
pad the question is about) and far pads Q1/Q2 of the same net that the tracks run to (their ends at the Q centres):
  CTRL        a track from P's centre out of the pad (the control).
  TEE017/040/075  a host track from P's centre out through P's tip, and a T track that starts ON the host inside P,
                  0.17 / 0.40 / 0.75 mm off P's centre, and leaves P through its long side (wiccon U1.19 0.75 mm).
  TEE45       the host leaves P's centre at 45 degrees, the T starts on it 0.17 mm off the centre (esp D5.1).
  TERM017/040 the T track alone, no host: an end inside P off its centre (esp D5.1 after Cleanup removed the host).
  JOG         qmtech ADV7511KSTZ1.29: a 0.1407 mm 45-degree jog from the centre of a 0.3 x 1.6 mm pad to 65.011 um
              from its long side (true round end 5.35 um out of the pad), then along the axis out of the tip.
  JOGOUT      the same jog 1 um further out (KiCad's polygon of it sticks out of the pad).
"""
import sys
from pathlib import Path

MM = 1_000_000

#: case -> (P centre, P size (x, y) mm, track width mm, tracks [(a, b)] mm, far pads [centre])
CASES = {
    "CTRL": ((3.0, 5.0), (0.6, 2.0), 0.2, [((3.0, 5.0), (7.0, 5.0))], [(7.0, 5.0)]),
    "TEE017": ((10.0, 5.0), (0.6, 2.0), 0.2, [((10.0, 5.0), (10.0, 1.5)), ((10.0, 4.83), (14.0, 4.83))], [(10.0, 1.5), (14.0, 4.83)]),
    "TEE040": ((17.0, 5.0), (0.6, 2.0), 0.2, [((17.0, 5.0), (17.0, 1.5)), ((17.0, 4.6), (21.0, 4.6))], [(17.0, 1.5), (21.0, 4.6)]),
    "TEE075": ((24.0, 5.0), (0.6, 2.0), 0.2, [((24.0, 5.0), (24.0, 1.5)), ((24.0, 4.25), (28.0, 4.25))], [(24.0, 1.5), (28.0, 4.25)]),
    "TEE45": ((3.0, 12.0), (0.7, 0.6), 0.2, [((3.0, 12.0), (4.5, 10.5)), ((3.120208, 11.879792), (7.0, 11.879792))], [(4.5, 10.5), (7.0, 11.879792)]),
    "TERM017": ((10.0, 12.0), (0.6, 2.0), 0.2, [((10.0, 11.83), (14.0, 11.83))], [(14.0, 11.83)]),
    "TERM040": ((17.0, 12.0), (0.6, 2.0), 0.2, [((17.0, 11.6), (21.0, 11.6))], [(21.0, 11.6)]),
    "JOG": ((24.0, 12.0), (0.3, 1.6), 0.1407, [((24.0, 12.0), (23.915011, 12.084989)), ((23.915011, 12.084989), (23.915011, 15.0))], [(23.915011, 15.0)]),
    "JOGOUT": ((28.0, 12.0), (0.3, 1.6), 0.1407, [((28.0, 12.0), (27.914, 12.086)), ((27.914, 12.086), (27.914, 15.0))], [(27.914, 15.0)]),
}


def make_pad_centre(out_dir: Path) -> Path:
    """Write the pad_centre project (see the module doc) into `out_dir`; returns the .kicad_pcb path."""
    import pcbnew

    from harness.mechfix import Fx, _v
    f = Fx(32, 18, nets=tuple(CASES))
    for net, (pc, size, w, tracks, far) in CASES.items():
        f.pad(f"P_{net}", net, pc, size)
        for k, q in enumerate(far):
            f.pad(f"Q{k + 1}_{net}", net, q, (1.0, 1.0))
        for a, b in tracks:
            t = pcbnew.PCB_TRACK(f.b)
            t.SetStart(_v(*a))
            t.SetEnd(_v(*b))
            t.SetWidth(int(round(w * MM)))
            t.SetLayer(pcbnew.F_Cu)
            t.SetNet(f.nets[net])
            f.b.Add(t)
    return f.save(Path(out_dir) / "pad_centre.kicad_pcb")


#: shorting (pad-centre-main, 2026-11-27): what KiCad's Cleanup does with a short topor's never-drop pass writes.
#: Each case is two nets: a forced wire X (from a pad PX centre to a pad QX centre, two segments) and a legal victim
#: wire Y (one segment PY -> QY); case -> (X points, Y points, width mm). TOUCH: X's bend lies on Y (an end inside
#: foreign copper: KiCad's connectivity joins them); CROSS: X crosses Y mid-segment (no end inside foreign copper:
#: a DRC short that KiCad's connectivity does not join); NEAR: X passes Y 0.05 mm apart (a clearance violation only).
SHORTING = {
    "TOUCH": ([(2.0, 3.0), (6.0, 6.0), (10.0, 3.0)], [(2.0, 6.0), (10.0, 6.0)], 0.25),
    "CROSS": ([(14.0, 3.0), (18.0, 9.0), (22.0, 3.0)], [(14.0, 6.0), (22.0, 6.0)], 0.25),
    "NEAR": ([(26.0, 3.0), (30.0, 5.7), (34.0, 3.0)], [(26.0, 6.0), (34.0, 6.0)], 0.25),
}


def make_shorting(out_dir: Path) -> Path:
    """Write the shorting project (see :data:`SHORTING`) into `out_dir`; returns the .kicad_pcb path. Nets X_<case>
    and Y_<case>; every wire end sits on its pad's centre."""
    import pcbnew

    from harness.mechfix import Fx, _v
    nets = tuple(f"{k}_{c}" for c in SHORTING for k in ("X", "Y"))
    f = Fx(36, 12, nets=nets)
    for c, (xs, ys, w) in SHORTING.items():
        for k, pts in (("X", xs), ("Y", ys)):
            net = f"{k}_{c}"
            f.pad(f"P{k}_{c}", net, pts[0], (1.0, 1.0))
            f.pad(f"Q{k}_{c}", net, pts[-1], (1.0, 1.0))
            for a, b in zip(pts, pts[1:]):
                t = pcbnew.PCB_TRACK(f.b)
                t.SetStart(_v(*a))
                t.SetEnd(_v(*b))
                t.SetWidth(int(round(w * MM)))
                t.SetLayer(pcbnew.F_Cu)
                t.SetNet(f.nets[net])
                f.b.Add(t)
    return f.save(Path(out_dir) / "shorting.kicad_pcb")


#: clearance_floor (CB-6, DU-5): which clearance KiCad's DRC uses when a net class or a custom rule sets one below the
#: Board Setup minimum clearance (0.2 mm). Net class TIGHT = 0.1 mm (nets T*), custom rule CUSTOM = 0.1 mm for the
#: nets C* (Default class 0.2 mm); D* = Default. Each case: two parallel 0.2 mm tracks of two nets on F.Cu, `gap` mm
#: copper to copper (SH* cases: b is a filled copper polygon); case -> (net a, net b, gap mm).
CLEARANCE_FLOOR = {
    "CLS15": ("TA1", "TA2", 0.15),  # both in TIGHT: floored to 0.2 -> violation; class wins -> clean
    "CLS05": ("TB1", "TB2", 0.05),  # control: below the class value too
    "CUS15": ("CA1", "CA2", 0.15),  # both under the custom rule: floored -> violation; rule wins -> clean
    "CUS05": ("CB1", "CB2", 0.05),  # control: below the custom value too
    "MIX15": ("TC1", "DC1", 0.15),  # TIGHT vs Default: the larger class (0.2) -> violation
    "DEF15": ("DA1", "DA2", 0.15),  # control: Default vs Default -> violation
    "DPG25": ("DP_P", "DP_N", 0.25),  # OP-9: a pair at its net class gap 0.25, rule DPGAP min 0.3: gap out of range?
    "SHP15": ("CS1", "CS2", 0.15),  # b is a 0.4 mm copper shape (gr_poly) of a custom-rule net: as CUS15
    "SHD15": ("DS1", "DS2", 0.15),  # control: b a Default-net copper shape -> violation
}
CLEARANCE_FLOOR_DRU = """(version 1)
(rule "CUSTOM"
  (condition "A.NetName == 'CA1' || A.NetName == 'CA2' || A.NetName == 'CB1' || A.NetName == 'CB2' || A.NetName == 'CS1' || A.NetName == 'CS2'")
  (constraint clearance (min 0.1mm)))
(rule "DPGAP"
  (condition "A.inDiffPair('DP')")
  (constraint diff_pair_gap (min 0.3mm) (max 0.4mm)))
"""


def make_clearance_floor(out_dir: Path) -> Path:
    """Write the clearance_floor project (see :data:`CLEARANCE_FLOOR`: .kicad_pcb, .kicad_pro, .kicad_dru) into
    `out_dir`; returns the .kicad_pcb path. Tracks without pads (KiCad reports them dangling; no clearance item)."""
    import pcbnew

    from harness.mechfix import Fx, _v
    nets = tuple(n for a, b, _g in CLEARANCE_FLOOR.values() for n in (a, b))
    f = Fx(30, 20, nets=nets)
    for k, (case, (a, b, gap)) in enumerate(CLEARANCE_FLOOR.items()):
        x0, y = 2.0 + 9.0 * (k % 3), 3.0 + 6.0 * (k // 3)
        if case.startswith("SH"):
            yb = y + 0.1 + gap
            f.shape(pcbnew.F_Cu, [(x0, yb), (x0 + 6.0, yb), (x0 + 6.0, yb + 0.4), (x0, yb + 0.4)], b)
        for net, yy in ((a, y), (b, y + 0.2 + gap))[:1 if case.startswith("SH") else 2]:
            t = pcbnew.PCB_TRACK(f.b)
            t.SetStart(_v(x0, yy))
            t.SetEnd(_v(x0 + 6.0, yy))
            t.SetWidth(int(0.2 * MM))
            t.SetLayer(pcbnew.F_Cu)
            t.SetNet(f.nets[net])
            f.b.Add(t)
    classes = [{"name": "Default", "clearance": 0.2, "track_width": 0.2, "via_diameter": 0.6, "via_drill": 0.3,
                "priority": 2147483647},
               {"name": "TIGHT", "clearance": 0.1, "track_width": 0.2, "via_diameter": 0.6, "via_drill": 0.3,
                "priority": 0, "diff_pair_width": 0.2, "diff_pair_gap": 0.25}]
    out = f.save(Path(out_dir) / "clearance_floor.kicad_pcb", rules={"min_clearance": 0.2}, classes=classes,
                 patterns=[{"netclass": "TIGHT", "pattern": "T*"}, {"netclass": "TIGHT", "pattern": "DP_*"}])
    out.with_suffix(".kicad_dru").write_text(CLEARANCE_FLOOR_DRU)
    return out


#: KiCad 10.0.8 kicad-cli DRC of the clearance_floor project (harness.kicad_env.run_drc, isolated home): violation
#: type -> sorted net pairs (track_dangling warnings left out). CUS15 (CA1/CA2, 0.15 mm under the 0.1 mm rule) and
#: SHP15 (CS1/CS2, track to copper shape) are clean: the custom rule wins below the Board Setup minimum; TA/TB
#: (class 0.1 mm) are floored to it.
CLEARANCE_FLOOR_DRC = {
    "clearance": [("CB1", "CB2"), ("DA1", "DA2"), ("DC1", "TC1"), ("DS1", "DS2"), ("TA1", "TA2"), ("TB1", "TB2")],
    "diff_pair_gap_out_of_range": [("DP_N", "DP_P")],
}


def drc_pairs(drc_json: Path) -> dict:
    """violation type -> sorted net pairs of a kicad-cli DRC json (track_dangling left out). Item texts are
    "Track [NET] on ..."."""
    import json
    import re
    out: dict = {}
    for v in json.loads(Path(drc_json).read_text())["violations"]:
        if v["type"] == "track_dangling":
            continue
        nets = sorted(re.search(r"\[([^\]]*)\]", i["description"]).group(1) for i in v["items"])
        out.setdefault(v["type"], []).append(tuple(nets))
    return {k: sorted(v) for k, v in out.items()}


def clearance_floor_model(pcb: Path) -> dict:
    """The engine model of the clearance_floor project (harness.model + toporlib.rules, board authority), as the
    engine test fixture engine/tests/fixtures/clearance_floor/model.json holds it."""
    import pcbnew

    from harness.model import export_model
    from harness.rules import resolve_rules
    pcb = Path(pcb)
    dru = pcb.with_suffix(".kicad_dru").read_text()
    pcbnew.GetSettingsManager().LoadProject(str(pcb.resolve().with_suffix(".kicad_pro")))  # net classes (load_board)
    b = pcbnew.LoadBoard(str(pcb))
    rules = resolve_rules(b, dru_text=dru, widths_before={}, fab_profile="board")
    return export_model(b, rules, name=pcb.stem, dru_text=dru)


def tracks_by_net(pcb: Path) -> dict:
    """net -> sorted list of (start, end, width) in nm of the tracks of `pcb` (pcbnew; run in an isolated env)."""
    import pcbnew
    b = pcbnew.LoadBoard(str(pcb))
    out: dict = {}
    for t in b.GetTracks():
        if t.GetClass() != "PCB_TRACK":
            continue
        s, e = t.GetStart(), t.GetEnd()
        out.setdefault(t.GetNetname(), []).append(((s.x, s.y), (e.x, e.y), t.GetWidth()))
    return {k: sorted(v) for k, v in out.items()}


def gone_by_net(before: Path, after: Path) -> dict:
    """net -> the tracks of `before` that `after` does not have (KiCad's Cleanup removed or changed them)."""
    a, b = tracks_by_net(before), tracks_by_net(after)
    return {n: [t for t in ts if t not in b.get(n, [])] for n, ts in a.items()}


if __name__ == "__main__":
    if sys.argv[2:] == ["clearance_floor_check"]:
        # its own process: pcbnew keeps the project of a board it just wrote, with the net classes of before
        import json

        import harness  # noqa: F401  (isolated KiCad home for pcbnew and kicad-cli)
        from harness.kicad_env import run_drc
        pcb = Path(sys.argv[1]).resolve()
        (pcb.parent / "model.json").write_text(json.dumps(clearance_floor_model(pcb), indent=1, sort_keys=True) + "\n")
        run_drc(pcb, pcb.parent / "drc.json")
        print(pcb.parent / "model.json", drc_pairs(pcb.parent / "drc.json"))
    else:
        make = {"shorting": make_shorting, "clearance_floor": make_clearance_floor}.get((sys.argv[2:] or [""])[0],
                                                                                       make_pad_centre)
        print(make(Path(sys.argv[1])))
