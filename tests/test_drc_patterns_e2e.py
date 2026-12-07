"""DRC-cluster patterns (harness/drc_patterns.py) routed end to end, with the expected answer the user approved.

Marker `drcpat` (deselected by default, about 30 s per pattern): run with
    TOPOR_ENGINE_SITE=<wheel site> [TOPOR_VENV=<venv>] .venv/bin/python -m pytest tests/test_drc_patterns_e2e.py -m drcpat
Only approved patterns are here (round 3: via_in_fanin, K7; draw-loss-shorts M1 via_band_side from harness/dls_patterns.py;
fanout-via-size row / wide / join from harness/fanout_via_patterns.py);
the others are PROPOSED (scratch gallery).
"""
import json
import os
import subprocess
import sys
from pathlib import Path

import pcbnew
import pytest

from harness import drc_patterns as dp
from harness.drc_patterns_png import _drc_new, judge, read_copper

ROOT = Path(__file__).resolve().parents[1]

pytestmark = pytest.mark.drcpat


def _route(name: str, tmp_path: Path, sets: tuple[str, ...] = ()) -> tuple[dict, Path]:
    # a fresh process: the canonical board (KiCad's KIIDs, so the saved footprint order, depend on the process history)
    subprocess.run([sys.executable, "-m", "harness.drc_patterns", str(tmp_path / "boards"), name], check=True, cwd=ROOT,
                   env={**os.environ, "PYTHONPATH": str(ROOT)}, capture_output=True, timeout=120)
    paths = {"problem": tmp_path / "boards" / name / "problem" / f"{name}.kicad_pcb"}
    out = tmp_path / "run"
    env = {**os.environ, "RAYON_NUM_THREADS": os.environ.get("RAYON_NUM_THREADS", "2"), "TOPOR_HAND_LABEL": "problem"}
    r = subprocess.run([str(ROOT / "tools" / "route_board.sh"), str(paths["problem"]), str(out), "--keep-copper", "--no-png", *[a for x in sets for a in ("--set", x)]],
                       env=env, capture_output=True, text=True, timeout=600)
    assert r.returncode == 0, r.stdout[-2000:] + r.stderr[-3000:]
    return json.loads((out / f"{name}--metrics.json").read_text()), out


@pytest.mark.xfail(strict=True, reason="main 06549dff: in the canonical footprint order the route is clean but off the "
                   "expected answer (detour x1.10); it matched in another file order (round 2): order-sensitive")
def test_via_in_fanin_matches_expected(tmp_path):
    """K7 (approved round 3): VX's via stays out of the SDA / SCL fan-in corridor (at or below y via_y_min, between its
    pin and the bundle), SDA / SCL run clean 45 deg, 1 via, no DRC, no detour beyond 5 %."""
    name = "via_in_fanin"
    pat = dp.via_in_fanin()
    m, out = _route(name, tmp_path)
    pcb = out / f"{name}-topor" / f"{name}.kicad_pcb"
    segs, vias = read_copper(pcb)
    r = judge(pat, segs, vias, m, _drc_new(out, name))
    assert r["verdict"] == "matches expected", json.dumps(r, default=str)
    assert r["free_angle_segments"] == 0, r
    (x, y, _d, net, _drill), = vias
    assert net == "VX" and y >= pat.expect["via_y_min"] - 1e-3, (x, y, net)
    assert any(t.GetClass() == "PCB_VIA" for t in pcbnew.LoadBoard(str(pcb)).GetTracks())


def _bundle_octilinear(name: str, tmp_path: Path, sets: tuple[str, ...] = ()) -> dict:
    pat = getattr(dp, name)()
    m, out = _route(name, tmp_path, sets)
    segs, vias = read_copper(out / f"{name}-topor" / f"{name}.kicad_pcb")
    r = judge(pat, segs, vias, m, _drc_new(out, name))
    assert r["free_angle_segments"] == 0, json.dumps(r, default=str)
    assert r["verdict"] == "matches expected", json.dumps(r, default=str)
    return r


def test_jst_fanout_45_close_octilinear_bundle(tmp_path):
    """K5 (accepted round 3, user: "triggers the free angle bug"): the six wires follow the kept 3V3 as one parallel
    45 deg / horizontal / 45 deg bundle on B.Cu: 0 free-angle segments, 0 vias, no DRC, within 5 % of the reference.
    Base 5571d1bd kept 2 free-angle legs (D1, D2): the draw order started in the middle of the bundle and each 45 deg
    form crossed the reserved bands of the undrawn neighbours; fixed by the sweep order (first-draw-45 P3,
    [drawing] octi_order = "sweep", the default since first-draw-45 r9)."""
    _bundle_octilinear("jst_fanout_45_close", tmp_path, ())


def _route_dls(name: str, tmp_path: Path, sets: tuple[str, ...] = ()) -> tuple[dict, Path]:
    """The draw-loss-shorts patterns (harness/dls_patterns.py), routed as `_route` does."""
    subprocess.run([sys.executable, "-m", "harness.dls_patterns", str(tmp_path / "boards"), name], check=True, cwd=ROOT,
                   env={**os.environ, "PYTHONPATH": str(ROOT)}, capture_output=True, timeout=120)
    pcb = tmp_path / "boards" / name / "problem" / f"{name}.kicad_pcb"
    out = tmp_path / "run"
    env = {**os.environ, "RAYON_NUM_THREADS": os.environ.get("RAYON_NUM_THREADS", "2"), "TOPOR_HAND_LABEL": "problem",
           "TOPOR_UNRELEASED_SETTINGS": "1"}
    r = subprocess.run([str(ROOT / "tools" / "route_board.sh"), str(pcb), str(out), "--keep-copper", "--no-png", *[a for x in sets for a in ("--set", x)]],
                       env=env, capture_output=True, text=True, timeout=600)
    assert r.returncode == 0, r.stdout[-2000:] + r.stderr[-3000:]
    return json.loads((out / f"{name}--metrics.json").read_text()), out


def _via_band_side(tmp_path: Path, sets: tuple[str, ...]) -> dict:
    from harness import dls_patterns as dl

    name = "via_band_side"
    m, out = _route_dls(name, tmp_path, sets)
    segs, vias = read_copper(out / f"{name}-topor" / f"{name}.kicad_pcb")
    r = judge(dl.via_band_side(), segs, vias, m, _drc_new(out, name))
    assert r["verdict"] == "matches expected", json.dumps(r, default=str)
    return r


def test_via_band_side_disc_height(tmp_path):
    """M1 via_band_side (approved 2026-11-27, draw-loss-shorts): A's via stands where S's straight path runs; S bends
    round it on the plan's side and the wide Q bends round S: 1 via, no DRC, within 5 % of the reference. Pinned to
    [capacity] via_disc_height = "on" (verifier r1 §3: the plan side of the pattern rests on the via disc's real
    height, with site_price "off" or "graded" alike; site_price "graded" passed only because "auto" turns the disc on
    with it). The pattern tests the disc model (VIA-SITE-TRUTH), not this branch's own drawing rules (B, C, D, E):
    with the disc on, all six draw-loss-shorts options off match the expected answer too; those rules are tested by
    the Rust fixtures (engine/tests/topo_via_band_side.rs and the lib tests)."""
    _via_band_side(tmp_path, ('capacity.via_disc_height="on"',))


@pytest.mark.xfail(strict=True, reason="VIA-SITE-TRUTH: with [capacity] via_disc_height at its default (\"auto\" = off with "
                   "[vias] site_price = \"off\", the default) the plan measures A's via disc on the triangle edge line, "
                   "detours A round the pads' ends and puts its via beside S's pad, where no drawing can keep S's clearance "
                   "(8 routing violations); passes once the disc height is on at the defaults (verifier r1 §3: disc on with "
                   "site_price off matches, site_price graded with the disc off reproduces)")
def test_via_band_side_defaults(tmp_path):
    """M1 via_band_side at the defaults: the expected answer (see test_via_band_side_disc_height)."""
    _via_band_side(tmp_path, ())


@pytest.mark.parametrize("name", ["fanout_via_row", "fanout_via_wide", "fanout_via_join"])
def test_fanout_via_size_patterns(name, tmp_path):
    """fanout-via-size (approved by the user 2026-12-07, harness/fanout_via_patterns.py): a plane stub weighs via size
    and distance as one price. row: the 0.5 mm via 1.2 mm below the pin, where the 0.8 mm class via fits only past X1;
    wide: the class via clear of the 3 x 2 mm pad's long side; join: the GND pin with no via room joins its decoupling
    cap's via by a stub to C1.1's centre, C1.1 gets its own 0.5 mm via. Each within via_tol_mm of the sketch, no DRC."""
    from harness import fanout_via_patterns as fv

    subprocess.run([sys.executable, "-m", "harness.fanout_via_patterns", str(tmp_path / "boards"), name], check=True, cwd=ROOT,
                   env={**os.environ, "PYTHONPATH": str(ROOT)}, capture_output=True, timeout=120)
    pcb = tmp_path / "boards" / name / "problem" / f"{name}.kicad_pcb"
    out = tmp_path / "run"
    env = {**os.environ, "RAYON_NUM_THREADS": os.environ.get("RAYON_NUM_THREADS", "2"), "TOPOR_HAND_LABEL": "problem"}
    r = subprocess.run([str(ROOT / "tools" / "route_board.sh"), str(pcb), str(out), "--keep-copper", "--no-png"],
                       env=env, capture_output=True, text=True, timeout=600)
    assert r.returncode == 0, r.stdout[-2000:] + r.stderr[-3000:]
    m = json.loads((out / f"{name}--metrics.json").read_text())
    pat = fv.PATTERNS[name]()
    segs, vias = read_copper(out / f"{name}-topor" / f"{name}.kicad_pcb")
    res = judge(pat, segs, vias, m, _drc_new(out, name))
    assert res["verdict"] == "matches expected", json.dumps(res, default=str)
    want = {(round(v.pos[0], 2), round(v.pos[1], 2)): v.dia for v in pat.ref_vias}
    got = {xy: d for xy, d in want.items() if any(abs(x - xy[0]) <= 0.15 and abs(y - xy[1]) <= 0.15 and abs(dd - d) < 1e-3 for x, y, dd, *_ in vias)}
    assert got == want, (vias, want)
    if name == "fanout_via_join":  # U1.5's centre (10, 10) to C1.1's centre (10, 11.4)
        assert any({tuple(round(c, 3) for c in p) for p in pts} == {(10.0, 10.0), (10.0, 11.4)} for _, _, _, pts in segs), segs
