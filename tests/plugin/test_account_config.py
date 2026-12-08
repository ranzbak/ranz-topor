"""account-config (user 2026-12-08): ~/.config/kicad-topor/topor.toml for the account, <project>/topor.toml per
project; default < account < project per key, tables and [layers] roles per entry. Every test runs in a temp
XDG_CONFIG_HOME / HOME: the real ~/.config is never read or written."""
import pytest

from topor import config as C
from topor.config import Config, load_config
from topor.ports import Decision
from topor.run import apply_use_defaults, save_overrides


@pytest.fixture
def acct(tmp_path, monkeypatch):
    """The account topor.toml path in a temp XDG_CONFIG_HOME (opt-out removed, as for a user)."""
    monkeypatch.delenv(C.NO_ACCOUNT_ENV, raising=False)
    monkeypatch.setenv("HOME", str(tmp_path / "home"))
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path / "xdg"))
    p = tmp_path / "xdg" / "kicad-topor" / "topor.toml"
    p.parent.mkdir(parents=True)
    return p


@pytest.fixture
def proj(tmp_path):
    d = tmp_path / "proj"
    d.mkdir()
    return d


def test_path_follows_xdg_then_home(tmp_path, monkeypatch):
    monkeypatch.delenv(C.NO_ACCOUNT_ENV, raising=False)
    monkeypatch.setenv("HOME", str(tmp_path / "h"))
    monkeypatch.delenv("XDG_CONFIG_HOME", raising=False)
    assert C.account_config_path() == tmp_path / "h" / ".config" / "kicad-topor" / "topor.toml"
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path / "x"))
    assert C.account_config_path() == tmp_path / "x" / "kicad-topor" / "topor.toml"
    monkeypatch.setenv(C.NO_ACCOUNT_ENV, "0")
    assert C.account_config_path() is not None
    monkeypatch.setenv(C.NO_ACCOUNT_ENV, "1")
    assert C.account_config_path() is None


def test_no_account_file_is_todays_behaviour(acct, proj):
    cfg, f = load_config(proj)
    assert [x.code for x in f] == ["CFG_CREATED"] and cfg == Config.defaults() and not acct.exists()
    (proj / "topor.toml").write_text("[run]\ntimeout_s = 120\n")
    cfg, f = load_config(proj)
    assert f == [] and cfg.non_defaults() == {"run.timeout_s": 120.0}
    assert cfg.non_default_sources() == {"run.timeout_s": str(proj / "topor.toml")}


def test_account_only_key_applies_and_project_still_created(acct, proj):
    acct.write_text("[run]\ntimeout_s = 120\n")
    cfg, f = load_config(proj)
    assert [x.code for x in f] == ["CFG_CREATED"] and (proj / "topor.toml").is_file()
    assert cfg.get("run", "timeout_s") == 120.0 and cfg.non_default_sources() == {"run.timeout_s": str(acct)}
    assert load_config(proj)[0].get("run", "timeout_s") == 120.0  # the created file is all-commented


def test_project_overrides_account_per_key_and_per_table_entry(acct, proj):
    acct.write_text('[run]\ntimeout_s = 120\nthreads = 3\n[factors]\nweight = { via = 40, crossing = 30 }\n'
                    '[layers]\nF.Cu = "signal"\nB.Cu = "mixed"\n')
    (proj / "topor.toml").write_text('[run]\ntimeout_s = 90\n[factors]\nweight = { via = 10 }\n[layers]\nB.Cu = "signal"\n')
    cfg, f = load_config(proj)
    assert f == []
    assert cfg.get("run", "timeout_s") == 90.0 and cfg.get("run", "threads") == 3
    assert cfg.get("factors", "weight") == {"via": 10, "crossing": 30}
    assert cfg.layer_roles == {"F.Cu": "signal", "B.Cu": "signal"}
    src = cfg.non_default_sources()
    assert src["run.timeout_s"] == str(proj / "topor.toml") and src["run.threads"] == str(acct)
    assert src["factors.weight"] == str(proj / "topor.toml")


def test_invalid_project_value_falls_back_to_the_account_value(acct, proj):
    acct.write_text("[run]\ntimeout_s = 120\n")
    (proj / "topor.toml").write_text('[run]\ntimeout_s = "soon"\n')
    cfg, f = load_config(proj)
    assert cfg.get("run", "timeout_s") == 120.0
    assert [x.code for x in f] == ["CFG_VALUE"] and f"the value of {acct} is used" in f[0].message
    assert "in topor.toml (line 2)" in f[0].message


def test_account_file_errors_name_its_path_and_line(acct, proj):
    acct.write_text("version = 1\n[run]\ntimeut_s = 5\nthreads = -3\n[bogus]\nx = 1\n")
    _, f = load_config(proj)
    msg = " | ".join(x.message for x in f)
    assert f"Unknown key 'timeut_s' in [run] of {acct} (line 3)" in msg and f"'bogus' in {acct}" in msg
    assert f"run.threads = -3 in {acct} (line 4)" in msg
    acct.write_text("[run\n")
    _, f = load_config(proj)
    assert [x.code for x in f] == ["CFG_PARSE"] and str(acct) in f[0].message


def test_pinned_old_default_judges_the_merged_value_and_names_its_file(acct, proj, monkeypatch):
    from topor import schema
    monkeypatch.setitem(schema.PAST_DEFAULTS, ("run", "timeout_s"), ((300.0, "2026-01-01"),))
    acct.write_text("[run]\ntimeout_s = 300\n")
    _, f = load_config(proj)
    pin = [x for x in f if x.code == "CFG_PINNED_OLD_DEFAULT"]
    assert len(pin) == 1 and pin[0].items == ("run.timeout_s", str(acct)) and f"{acct} (line 2) pins" in pin[0].message
    (proj / "topor.toml").write_text("[run]\ntimeout_s = 200\n")  # overridden: the account pin is not active
    assert [x for x in load_config(proj)[1] if x.code == "CFG_PINNED_OLD_DEFAULT"] == []


def test_use_current_default_comments_out_the_line_in_the_file_it_came_from(acct, proj, monkeypatch):
    from topor import schema
    monkeypatch.setitem(schema.PAST_DEFAULTS, ("run", "timeout_s"), ((300.0, "2026-01-01"),))
    acct.write_text("[run]\ntimeout_s = 300\n")
    (proj / "topor.toml").write_text("[run]\nthreads = 2\n")
    cfg, f = load_config(proj)
    cfg, notes = apply_use_defaults(Decision(True, use_defaults=("run.timeout_s",)), f, cfg, proj / "topor.toml")
    assert acct.read_text() == "[run]\n# timeout_s = 300\n" and (proj / "topor.toml").read_text() == "[run]\nthreads = 2\n"
    assert cfg.get("run", "timeout_s") == schema.SETTINGS_BY_KEY[("run", "timeout_s")].default
    assert f"line 2 of {acct} commented out" in notes[0].message


def test_save_overrides_writes_each_key_to_its_source_file(acct, proj):
    acct.write_text("[run]\ntimeout_s = 120\n")
    (proj / "topor.toml").write_text("[run]\nthreads = 2\n")
    cfg, _ = load_config(proj)
    save_overrides(cfg, {"run.timeout_s": 60.0, "run.threads": 4, "run.respect_locked": False}, proj / "topor.toml")
    assert "timeout_s = 60" in acct.read_text() and "threads" not in acct.read_text()
    p = (proj / "topor.toml").read_text()
    assert "threads = 4" in p and "respect_locked = false" in p and "timeout_s" not in p


def test_opt_out_env_ignores_the_account_file(acct, proj, monkeypatch):
    acct.write_text("[run]\ntimeout_s = 120\n[bogus]\nx = 1\n")
    monkeypatch.setenv(C.NO_ACCOUNT_ENV, "1")
    cfg, f = load_config(proj)
    assert cfg == Config.defaults() and [x.code for x in f] == ["CFG_CREATED"]


def test_report_and_preflight_name_the_file(acct, proj):
    from topor.preflight import _info_findings
    from topor.report import RunReport, build_report
    acct.write_text("[run]\ntimeout_s = 120\n")
    cfg, _ = load_config(proj)
    nd = [x for x in _info_findings({}, {}, cfg) if x.code == "NON_DEFAULTS"][0]
    assert f"run.timeout_s = 120.0 (from {acct})" in nd.message
    rep = build_report({}, None, cfg, [], "whole", None, None, report=RunReport(proj))
    assert rep.facts["non_default_sources"] == {"run.timeout_s": str(acct)}
    assert f"- run.timeout_s = 120.0 ({acct})" in rep._settings()
