"""The DRC-cluster pattern generator (harness/drc_patterns.py): every pattern builds, its reference keeps every
clearance (shapely; KiCad DRC when kicad-cli is there), kept copper is on the problem board, flipped footprints land
on B.Cu where the pattern says. The patterns themselves are PROPOSED: no router run here."""
import json
import math

import pcbnew
import pytest

from harness import drc_patterns as dp
from toporlib.kicad_cli import kicad_cli

GENERIC_NETS = ({"DP", "DN", "A", "B", "C", "D", "P3V3", "GND", "SDA", "SCL", "VX", "P", "N", "X", "SIG", "CC1", "CC2", "VB",
                 "L1", "L2", "P5V", "Q"}
                | {f"S{i}" for i in range(1, 9)} | {f"H{i}" for i in range(1, 6)} | {f"V{i}" for i in range(1, 6)}
                | {f"D{i}" for i in range(1, 5)} | {f"X{i}" for i in range(1, 5)} | {f"Y{i}" for i in range(1, 4)})
ALL = {**dp.PATTERNS, **dp.PARKED}


@pytest.mark.parametrize("name", list(ALL))
def test_reference_keeps_clearance_and_names_are_generic(name):
    pat = ALL[name]()
    assert dp.clearance_report(pat) == []
    assert set(pat.nets) <= GENERIC_NETS
    pads = {f"{f.ref}.{p.num}": p.net for f in pat.fps for p in f.pads}
    for net, a, b in pat.connections:
        assert pads[a] == net and pads[b] == net, (net, a, b)
    assert all(p.net in pat.nets for f in pat.fps for p in f.pads if p.net)


def test_clearance_report_sees_a_slip():
    pat = dp.via_pair_cross()
    pat.ref_vias[0].pos = (5.0, 4.0)  # A's via moved into the crossing: B's B.Cu wire passes through it
    bad = dp.clearance_report(pat)
    assert any(b["a"].startswith("track B") or b["b"].startswith("track B") for b in bad)


@pytest.mark.parametrize("name", list(ALL))
def test_problem_board_has_only_kept_copper(name, tmp_path):
    pat = ALL[name]()
    prob = dp.write_board(pat, tmp_path / "p" / f"{name}.kicad_pcb", copper=False)
    ref = dp.write_board(pat, tmp_path / "r" / f"{name}.kicad_pcb", copper=True)
    nb_prob = len(pcbnew.LoadBoard(str(prob)).GetTracks())
    nb_ref = len(pcbnew.LoadBoard(str(ref)).GetTracks())
    kept = sum(len(t.pts) - 1 for t in pat.kept) + len(pat.kept_arcs)
    assert nb_prob == kept
    assert nb_ref == kept + sum(len(t.pts) - 1 for t in pat.ref_tracks) + len(pat.ref_vias)
    assert json.loads(prob.with_suffix(".kicad_pro").read_text())["board"]["design_settings"]["rules"]["min_clearance"] == dp.CL


def test_flipped_roundrect_lands_on_b_cu(tmp_path):
    pat = dp.roundrect_corner_pass()
    b = pcbnew.LoadBoard(str(dp.write_board(pat, tmp_path / "x.kicad_pcb", copper=False)))
    fp = next(f for f in b.GetFootprints() if f.GetReference() == "C1")
    assert fp.IsFlipped()
    got = {p.GetNumber(): p for p in fp.Pads()}
    for want in next(f for f in pat.fps if f.ref == "C1").pads:
        p = got[want.num]
        assert p.IsOnLayer(pcbnew.B_Cu) and not p.IsOnLayer(pcbnew.F_Cu)
        assert p.GetShape() == pcbnew.PAD_SHAPE_ROUNDRECT
        assert math.dist((p.GetPosition().x / 1e6, p.GetPosition().y / 1e6), want.pos) < 1e-6


def test_kept_arc_round_trip_and_polyline(tmp_path):
    pat = dp.kept_wide_gnd_arc()
    a = pat.kept_arcs[0]
    pts = dp.arc_points(a)
    assert math.dist(pts[0], a.start) < 1e-9 and math.dist(pts[-1], a.end) < 1e-9
    c = (12.9, 10.5)
    assert all(abs(math.dist(p, c) - 2.5) < 1e-4 for p in pts)  # mid is rounded to 0.1 um
    assert min(math.dist(p, a.mid) for p in pts) < 0.05  # the polyline passes the mid point (the short way round)
    b = pcbnew.LoadBoard(str(dp.write_board(pat, tmp_path / "k.kicad_pcb", copper=False)))
    arcs = [t for t in b.GetTracks() if t.GetClass() == "PCB_ARC"]
    radii = sorted(round(a.GetRadius() / 1e6, 2) for a in arcs)
    edge = pat.kept_arcs[1]
    re_ = math.dist(edge.start, (pat.corner_r, pat.size[1] - pat.corner_r))
    assert len(arcs) == 2 and all(a.IsLocked() for a in arcs)
    assert radii == sorted([2.5, round(re_, 2)])  # the header arc and the edge arc concentric with the round corner


def test_bottleneck_is_narrower_than_one_wire():
    pat = dp.kept_wide_gnd_arc()
    assert 0.15 < pat.expect["b_cu_room"] < dp.W + 2 * dp.CL


@pytest.mark.skipif(not kicad_cli().exists(), reason="no kicad-cli")
@pytest.mark.parametrize("name", list(ALL))
def test_reference_passes_kicad_drc(name, tmp_path):
    dp.generate(name, tmp_path, drc=True)
    doc = json.loads((tmp_path / name / "expected.json").read_text())
    errors = [d for d in doc["reference_drc"]["detail"] if "severity='warning'" not in d]  # kept stubs may dangle (warning)
    assert not errors, errors
    assert doc["reference_drc"]["unconnected"] == 0
    assert doc["rules_assumed"] == {"authority": "board"}


def _dirs(pts):
    return [math.degrees(math.atan2(b[1] - a[1], b[0] - a[0])) % 180 for a, b in zip(pts, pts[1:])]


@pytest.mark.parametrize("name", ["via_slot_30", "via_slot_60", "jst_fanout_45_close"])
def test_reference_is_octilinear_with_four_bends(name):
    pat = ALL[name]()
    for t in pat.ref_tracks:
        d = _dirs(t.pts)
        assert all(min(abs(a - k) for k in (0, 45, 90, 135, 180)) < 0.05 for a in d), d
        assert len(t.pts) - 2 == 4
        assert all(abs((a - b + 90) % 180 - 90) == pytest.approx(45, abs=0.05) for a, b in zip(d, d[1:]))


def test_slot_needs_four_pivots_in_the_band_model():
    pat = dp.via_slot_30()
    t15, t30 = math.tan(math.radians(15)), math.tan(math.radians(30))
    s = 0.5
    slot = 25.5 * s
    three = 2 * (2 * s / t15) + 2 * (2 * s / t30)  # 45, 0, 45, 0 legs bouncing across the band
    four = 3 * (2 * s / t15) + 2 * (2 * s / t30)
    assert three < slot <= four
    assert pat.expect["bends"] == {"SIG": 4}


def test_esd_pins_face_each_other_across_the_part():
    pads = {p.num: p for p in next(f for f in dp.usbc_pair_esd().fps if f.ref == "U2").pads}
    for a, b, net in (("5", "6", "DP"), ("4", "7", "DN")):
        assert pads[a].net == pads[b].net == net and pads[a].pos[1] == pads[b].pos[1] and pads[a].pos[0] > pads[b].pos[0]


def test_round_corner_outline_and_edge_trace(tmp_path):
    pat = dp.kept_wide_gnd_arc()
    assert pat.corner_r > 0
    b = pcbnew.LoadBoard(str(dp.write_board(pat, tmp_path / "k.kicad_pcb", copper=False)))
    arcs = [d for d in b.GetDrawings() if d.GetLayer() == pcbnew.Edge_Cuts and d.GetShape() == pcbnew.SHAPE_T_ARC]
    assert len(arcs) == 1 and abs(arcs[0].GetRadius() / 1e6 - pat.corner_r) < 1e-3
    edge = next(a for a in pat.kept_arcs if a.start[0] < 2)
    r = math.dist(dp.arc_points(edge)[0], (pat.corner_r, pat.size[1] - pat.corner_r))
    assert r == pytest.approx(pat.corner_r - (dp.EDGE + edge.width / 2 + 0.05), abs=1e-3)  # concentric, inside the edge line


def test_power_class_in_project(tmp_path):
    pat = dp.own_net_neck()
    pro = dp.write_board(pat, tmp_path / "n.kicad_pcb", copper=False).with_suffix(".kicad_pro")
    ns = json.loads(pro.read_text())["net_settings"]
    assert {c["name"]: c["track_width"] for c in ns["classes"]}["Power"] == 0.5
    assert ns["netclass_patterns"] == [{"netclass": "Power", "pattern": "P5V"}]


def test_png_title_says_approved_for_the_approved_grid_pattern():
    """F13: ROUND says "APPROVED by user" in capitals; the title check is case-insensitive."""
    from harness.drc_patterns import ROUND, STATUS
    from harness.drc_patterns_png import status_line
    assert "APPROVED" in ROUND["grid_snap_bends"]
    assert status_line("grid_snap_bends").startswith("APPROVED")
    assert status_line("no_such_pattern") == STATUS


def test_png_judge_wants_each_via_at_its_sketch_site():
    """octi-tighten (lead 2026-12-03): with expect["via_at"], "matches expected" needs one via per net within via_tol_mm
    (0.75) of its sketch site; the sketch's own copper matches, a via moved 0.8 mm off its site does not."""
    from harness.drc_patterns_png import judge
    pat = dp.qfn_ep_via_stub_multi()
    segs = [(t.layer, t.net, t.width, [a, b]) for t in pat.ref_tracks for a, b in zip(t.pts, t.pts[1:])]
    vias = [(v.pos[0], v.pos[1], 0.6, v.net) for v in pat.ref_vias]
    m = {"routed": 5, "connections": 5, "unconnected": 0, "valid": True}
    r = judge(pat, segs, vias, m, [])
    assert (r["vias_off_site"], r["verdict"]) == ([], "matches expected")
    moved = [(x + 0.8, y, d, n) if n == "S3" else (x, y, d, n) for x, y, d, n in vias]
    r = judge(pat, segs, moved, m, [])
    assert (r["vias_off_site"], r["verdict"]) == (["S3"], "clean, differs from expected")
