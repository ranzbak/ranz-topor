"""harness.kicad_accepts: the pad_centre project and what KiCad's real Cleanup Tracks & Vias did to it.

Recorded from the real dialog (draw-via-neck r7, 2026-11-26: tools/gui_e2e.sh --existing --cleanup --display :6,
every box on, KiCad 10.0.8; the replay harness.cleanup_check removed exactly the same): of the nine cases only the
JOG's in-pad leg is removed (track_in_pad). The T joins inside the pad (0.17 / 0.40 / 0.75 mm off its centre, on an
axis host and on a 45-degree host) and the off-centre ends without a host stay: by the user's test ("if the track is
gone after the cleanup, it was not good") KiCad accepts them. The replay keeps this result as a regression check."""
from pathlib import Path

import pytest

pcbnew = pytest.importorskip("pcbnew")

from harness import cleanup_check, kicad_accepts  # noqa: E402

FIX = Path(__file__).parent / "fixtures" / "kicad_accepts" / "pad_centre.kicad_pcb"

#: the real dialog's removals on FIX: net -> [(start mm, end mm)]
DIALOG_REMOVED = {"JOG": [((24.0, 12.0), (23.915, 12.085))]}  # cleanup_check reports 4 decimals


def _removed(pcb: Path) -> dict:
    out: dict = {}
    for i in cleanup_check.cleanup_items(pcb):
        a = i["at"]
        out.setdefault(i["net"], []).append(((round(a[0], 4), round(a[1], 4)), (round(a[2], 4), round(a[3], 4))))
        assert i["rule"] == "track_in_pad", i
    return out


def test_the_fixture_is_the_generators_board(tmp_path):
    """The kept project is what make_pad_centre writes (same tracks per net)."""
    new = kicad_accepts.make_pad_centre(tmp_path)
    assert kicad_accepts.tracks_by_net(new) == kicad_accepts.tracks_by_net(FIX)
    assert sorted(kicad_accepts.tracks_by_net(FIX)) == sorted(kicad_accepts.CASES)


def test_cleanup_removes_only_the_jog_kicad_deletes():
    """KiCad's Cleanup on the pad_centre project, every option on: only the 5.35 um jog goes (its polygon lies in
    the pad); the T joins in the pad, the off-centre ends and the jog 1 um further out stay."""
    assert _removed(FIX) == DIALOG_REMOVED


SHORT_FIX = Path(__file__).parent / "fixtures" / "kicad_accepts" / "shorting.kicad_pcb"

#: the real dialog's removals on SHORT_FIX (pad-centre-main 2026-11-27, Xephyr :6, every box on, KiCad 10.0.8; the
#: replay removed exactly the same): both wires of a touching or crossing pair go, the legal victim Y included; a
#: wire that only breaks clearance (NEAR) stays.
SHORT_DIALOG_REMOVED = {"X_TOUCH": 2, "Y_TOUCH": 1, "X_CROSS": 2, "Y_CROSS": 1}


def test_the_shorting_fixture_is_the_generators_board(tmp_path):
    new = kicad_accepts.make_shorting(tmp_path)
    assert kicad_accepts.tracks_by_net(new) == kicad_accepts.tracks_by_net(SHORT_FIX)


def test_cleanup_removes_both_wires_of_a_short_and_keeps_a_clearance_violation():
    """A short topor writes (never drop) costs the victim net its legal copper too; clearance-only copper stays."""
    got: dict = {}
    for i in cleanup_check.cleanup_items(SHORT_FIX):
        assert i["rule"] == "shorting", i
        got[i["net"]] = got.get(i["net"], 0) + 1
    assert got == SHORT_DIALOG_REMOVED


CF_FIX = Path(__file__).parent / "fixtures" / "kicad_accepts" / "clearance_floor.kicad_pcb"
CF_MODEL = Path(__file__).parents[1] / "engine" / "tests" / "fixtures" / "clearance_floor" / "model.json"


def test_the_clearance_floor_fixture_is_the_generators_project(tmp_path):
    """CB-6: the kept project (board, net classes, custom rules) is what make_clearance_floor writes."""
    new = kicad_accepts.make_clearance_floor(tmp_path)
    assert kicad_accepts.tracks_by_net(new) == kicad_accepts.tracks_by_net(CF_FIX)
    for ext in (".kicad_pro", ".kicad_dru"):
        assert new.with_suffix(ext).read_text() == CF_FIX.with_suffix(ext).read_text(), ext


def test_kicad_drc_floors_a_class_clearance_and_keeps_a_custom_one(tmp_path):
    """CB-6 (DU-5, OP-9), the experiment itself: kicad-cli DRC (isolated home) on the clearance_floor project flags
    the class pairs below the Board Setup minimum, not the custom-rule pair at 0.15 mm, and the diff pair below the
    rule's minimum gap (CLEARANCE_FLOOR_DRC, recorded with KiCad 10.0.8). engine/tests/clearance_floor.rs holds the
    engine checker to the same clearance set."""
    import shutil
    from harness.kicad_env import run_drc
    if shutil.which("kicad-cli") is None:
        pytest.skip("kicad-cli not installed")
    for ext in (".kicad_pcb", ".kicad_pro", ".kicad_dru"):
        shutil.copy(CF_FIX.with_suffix(ext), tmp_path / CF_FIX.with_suffix(ext).name)
    run_drc(tmp_path / CF_FIX.name, tmp_path / "drc.json")
    got = kicad_accepts.drc_pairs(tmp_path / "drc.json")
    assert got == {k: sorted(v) for k, v in kicad_accepts.CLEARANCE_FLOOR_DRC.items()}


def test_the_engine_fixture_is_the_projects_model():
    """The engine test's model.json is harness.model's export of the project (board authority)."""
    import json
    assert json.loads(json.dumps(kicad_accepts.clearance_floor_model(CF_FIX))) == json.loads(CF_MODEL.read_text())
