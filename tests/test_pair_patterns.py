"""Via-pair patterns (harness/pair_patterns.py: pair_move = the 5.8 suite pattern (approved 2026-11-13), pair_swap 5.2 kept beside it): hand numbers hold, KiCad DRC passes."""
import pytest

import pcbnew  # noqa: F401  (KiCad's Python, needed by the harness modules below; absent = skipped, tests/conftest.py)
from harness import pair_patterns as pp
from harness import via_patterns as vp
from toporlib.kicad_cli import kicad_cli


def test_numbers():
    p = vp.build("pair_move")
    assert len(p.ref.vias) == 0 and len(p.careless.vias) == 2
    e = p.expected
    assert e["reference"]["price"] < e["careless"]["price"]
    assert e["built"]["reference"]["edge_ok"]
    assert pp.YA_BOT > pp.Y_B2 > pp.Y_B1 > pp.YA_TOP


@pytest.mark.skipif(not kicad_cli().exists(), reason="no kicad-cli")
def test_kicad_drc(tmp_path):
    g = vp.generate("pair_move", tmp_path, png=False, drc=False)
    # valid test (harness.validity): the expected answer is built for the board's own rules, route with
    # [rules] fab_profile = "board" and the via rule the via patterns assume
    import json
    assert json.loads(g["expected"].read_text())["rules_assumed"] == vp.RULES_ASSUMED
    assert vp.drc_of(g["problem"])["violations"] == 0
    for k in ("reference", "careless"):
        r = vp.drc_of(g[k])
        assert r["violations"] == 0 and r["unconnected"] == 0


def test_pair_swap_restored():
    """pair_swap (5.2, restored beside pair_move for the user to decide): it still builds, the same numbers."""
    p = vp.build("pair_swap")
    assert len(p.ref.vias) == 0 and len(p.careless.vias) == 4
    assert p.expected["reference"]["price"] < p.expected["careless"]["price"]


def test_suite_is_pair_move():
    assert pp.SUITE == ("pair_move",)
