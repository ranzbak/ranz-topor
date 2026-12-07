"""B1 (code-health 2026-12-07, rule 'fail fast in the plugin'): every run-path input topor cannot use is a loud, early
error or warning that names the file or key, never a silent fallback. No wx, no engine wheel, no kicad-cli: the
run stops before any of them is needed (an engine-result key and the compass are covered in test_run_flow.py)."""

from __future__ import annotations

import json
import os

import pytest

from topor import config as config_mod
from topor import model_ipc
from topor import run as run_mod
from topor.config import Config
from topor.fake import FakeBoard, ScriptedUi
from topor.ports import UiPort

PCB = '(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "10.0")\n)\n'


class _Engine:
    """An engine whose option list lacks `missing` (a plugin / engine from different builds)."""

    def __init__(self, missing=()):
        self.missing = set(missing)

    def version(self):
        return "test"

    def default_options(self):
        return json.dumps({k: None for k in Config.defaults().engine_options() if k not in self.missing})


@pytest.fixture(autouse=True)
def _report_root(tmp_path, monkeypatch):
    monkeypatch.setenv("TOPOR_REPORT_ROOT", str(tmp_path / "reports"))


def _no_drc(*a, **k):
    raise AssertionError("fail fast: the run must stop before the pre-flight DRC")


def _run_with_project(tmp_path, monkeypatch, *, pro: bytes | None = None, dru: bytes | None = None):
    monkeypatch.setattr(run_mod, "run_drc", _no_drc)
    pcb = tmp_path / "proj" / "b.kicad_pcb"
    pcb.parent.mkdir()
    pcb.write_text(PCB)
    if pro is not None:
        pcb.with_suffix(".kicad_pro").write_bytes(pro)
    if dru is not None:
        pcb.with_suffix(".kicad_dru").write_bytes(dru)
    ui = ScriptedUi()
    out = run_mod.run(FakeBoard(pcb, {}), ui, Config.defaults(), _Engine(), tmp_root=tmp_path / "work")
    return ui, out


@pytest.mark.parametrize("pro, why", [(b'{"board": ', "JSONDecodeError"), (b"[]", "not a JSON object"),
                                      (b"\xff\xfe{}", "UnicodeDecodeError")])
def test_corrupt_kicad_pro_stops_the_run_naming_the_file(tmp_path, monkeypatch, pro, why):
    """(b) was: a .kicad_pro that does not parse became {} and every rule took the fab fallback."""
    ui, out = _run_with_project(tmp_path, monkeypatch, pro=pro)
    assert out.status == "error" and out.error.code == "PROJECT_FILE_UNREADABLE"
    assert "b.kicad_pro" in out.error.message and why in out.error.message
    assert out.error.items[0].endswith("b.kicad_pro")
    assert [c[1][0].code for c in ui.calls if c[0] == "error"] == ["PROJECT_FILE_UNREADABLE"]
    assert "preflight" not in ui.names()


def test_unreadable_kicad_dru_stops_the_run_naming_the_file(tmp_path, monkeypatch):
    """(f) was: an unreadable .kicad_dru meant 'no custom rules'."""
    ui, out = _run_with_project(tmp_path, monkeypatch, pro=b"{}", dru=b"(version 1)\n\xff\xfe")
    assert out.status == "error" and out.error.code == "PROJECT_FILE_UNREADABLE"
    assert "b.kicad_dru" in out.error.message and out.error.items[0].endswith("b.kicad_dru")
    assert "preflight" not in ui.names()


@pytest.mark.skipif(os.geteuid() == 0, reason="root reads a mode-000 file")
def test_model_ipc_dru_read_error_is_raised_not_ignored(tmp_path):
    """(f) model_ipc: a .kicad_dru next to the project that cannot be read raises, naming the file."""
    f = tmp_path / "b.kicad_dru"
    f.write_text("(version 1)\n")
    f.chmod(0)

    class Project:
        path = str(tmp_path)

    try:
        with pytest.raises(PermissionError, match="b.kicad_dru"):
            model_ipc._dru_text(Project(), "b.kicad_pcb", None)
    finally:
        f.chmod(0o600)
    assert model_ipc._dru_text(Project(), "other.kicad_pcb", None) is None  # no file = no custom rules


def test_engine_option_the_engine_does_not_know_stops_the_run(tmp_path):
    """(a) + (d) was: an option the engine does not list was dropped without a word (wall_clock_s: the run then
    used a literal 600 s instead of run.timeout_s)."""
    with pytest.raises(run_mod.RunStop) as ei:
        run_mod.build_options(Config.defaults(), _Engine(missing=("wall_clock_s",)))
    f = ei.value.finding
    assert f.code == "ENGINE_VERSION" and f.severity == "error"
    assert "wall_clock_s" in f.message and "run.timeout_s" in f.message and f.items == ("run.timeout_s",)
    opts = run_mod.build_options(Config.defaults().with_values({("run", "timeout_s"): 37.0}), _Engine())
    assert opts["wall_clock_s"] == 37.0


@pytest.mark.parametrize("key", ["power_pattern", "ground_pattern"])
def test_bad_net_regex_is_a_cfg_value_finding_at_load(tmp_path, key):
    """(e) was: a bad power / ground regex silently never matched (preflight) or turned power-by-name off (priority)."""
    (tmp_path / config_mod.CONFIG_NAME).write_text(f'[nets]\n{key} = "^(VCC"\n')
    cfg, findings = config_mod.load_config(tmp_path)
    bad = [f for f in findings if f.code == "CFG_VALUE"]
    assert len(bad) == 1 and f"nets.{key}" in bad[0].message and "regular expression" in bad[0].message
    assert bad[0].items == (f"nets.{key}",)
    assert cfg.get("nets", key) == config_mod.SETTINGS_BY_KEY[("nets", key)].default


def test_ui_port_defaults_are_the_headless_answers():
    """(g) the dialog-only methods live on UiPort (no getattr probing in run.py): a UI that leaves them out
    never waits for OK, discards, pauses, changes the limit or asks for a board image."""

    class Bare(UiPort):
        pass

    u = Bare()
    assert (u.waits_for_ok, u.stop_discards(), u.pause_wanted(), u.time_limit_request(), u.preview_wanted()) == \
        (False, False, False, None, None)
    assert UiPort in ScriptedUi.__mro__
