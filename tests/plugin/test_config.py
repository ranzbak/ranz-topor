import tomllib

import pytest

from topor import schema
from topor.config import Config, load_config, render_toml, update_config


def codes(findings):
    return [f.code for f in findings]


def test_default_file_roundtrips_to_defaults(tmp_path):
    cfg, findings = load_config(tmp_path)
    assert codes(findings) == ["CFG_CREATED"]
    assert (tmp_path / "topor.toml").exists()
    assert cfg.non_defaults() == {}
    cfg2, findings2 = load_config(tmp_path)
    assert findings2 == []
    assert cfg2.values == cfg.values
    for s in schema.SETTINGS:
        assert cfg2.get(s.section, s.key) == s.default, (s.section, s.key)
    tomllib.loads((tmp_path / "topor.toml").read_text())


def test_refill_after_accept_key(tmp_path):
    """Ruling C28 (gate review I-2); default flipped to true 2026-11-17 (user: pours came back stale after Accept):
    KiCad refills after Accept by default (a second undo step); false keeps Accept = one undo step."""
    s = schema.SETTINGS_BY_KEY[("run", "refill_after_accept")]
    assert s.type == "bool" and s.default is True and s.plugin_field == "run.refill_after_accept"
    assert s.engine_field is None
    assert "second undo step" in s.doc and "press B (Edit → Fill All Zones)" in s.doc
    assert Config.defaults().get("run", "refill_after_accept") is True
    assert s.kicad_place == "KiCad → Edit → Fill All Zones (B)"
    (tmp_path / "topor.toml").write_text('version = 1\n[run]\nrefill_after_accept = true\n')
    cfg, findings = load_config(tmp_path)
    assert findings == [] and cfg.get("run", "refill_after_accept") is True
    # a topor.toml that pins false (older generated files list every key) keeps working (Accept = one undo step)
    # and is told once that false was the default until 2026-11-17 (PAST_DEFAULTS)
    assert schema.PAST_DEFAULTS[("run", "refill_after_accept")] == ((False, "2026-11-17"),)
    (tmp_path / "topor.toml").write_text('version = 1\n[run]\nrefill_after_accept = false\n')
    cfg, findings = load_config(tmp_path)
    assert cfg.get("run", "refill_after_accept") is False
    assert [f.code for f in findings] == ["CFG_PINNED_OLD_DEFAULT"] and "2026-11-17" in findings[0].message


def test_unknown_key_warns_not_ignored(tmp_path):
    (tmp_path / "topor.toml").write_text(
        'version = 1\n[run]\ntimeut_s = 5\n[bogus]\nx = 1\n'
    )
    cfg, findings = load_config(tmp_path)
    unknown = [f for f in findings if f.code == "CFG_UNKNOWN_KEY"]
    assert len(unknown) == 2
    assert all(f.severity == "warning" for f in unknown)
    assert any("run.timeut_s" in f.message for f in unknown)
    assert cfg.get("run", "timeout_s") == 600


def test_value_out_of_range_finding(tmp_path):
    (tmp_path / "topor.toml").write_text(
        'version = 1\n[run]\ntimeout_s = -3\nexisting_copper = "melt"\nkicad_cli_timeout_s = "x"\n'
        '[output]\ngeometry = "45deg"\n'
    )
    cfg, findings = load_config(tmp_path)
    assert codes(findings).count("CFG_VALUE") == 3
    assert "CFG_VALUE_BACKLOG" in codes(findings)
    # invalid values fall back to the default
    assert cfg.get("run", "timeout_s") == 600
    assert cfg.get("run", "existing_copper") == "fixed"
    assert cfg.get("output", "geometry") == "arcs"
    assert all(f.fix for f in findings)


def test_version_mismatch(tmp_path):
    (tmp_path / "topor.toml").write_text("version = 2\n")
    _, findings = load_config(tmp_path)
    assert "CFG_VERSION" in codes(findings)


def test_parse_error_gives_defaults(tmp_path):
    (tmp_path / "topor.toml").write_text("this is [not toml\n")
    cfg, findings = load_config(tmp_path)
    assert "CFG_PARSE" in codes(findings)
    assert cfg.non_defaults() == {}


def test_timeout_none_means_disabled(tmp_path):
    (tmp_path / "topor.toml").write_text('version = 1\n[run]\ntimeout_s = "none"\n')
    cfg, findings = load_config(tmp_path)
    assert findings == []
    assert cfg.engine_options()["wall_clock_s"] == 0.0


def test_engine_options_units(tmp_path):
    cfg, _ = load_config(tmp_path)
    o = cfg.engine_options()
    assert o["wall_clock_s"] == 600.0
    assert o["margin_nm"] == 0
    assert o["existing_copper"] == "fixed"
    assert o["drc_loop_cap"] == 5
    assert o["plane_vias"] is True
    # every engine length field (…_nm) gets an int: the engine's serde refuses a float for an i64
    for s in schema.SETTINGS:
        if s.engine_field and s.engine_field.endswith("_nm") and s.engine_field in o:
            v = o[s.engine_field]
            assert all(isinstance(x, int) for x in v) if isinstance(v, list) else isinstance(v, int), s.key
    assert o["detour_factor"] == 2.0
    # settings not available yet are not sent; removed ones (CL cleanup) are gone
    assert "dangling_ends" not in o
    assert not {"expert", "partial_routes", "pathfinder_iter_cap", "patience", "min_gain_pct",
                "via_cost_nm", "rip_pass", "continue_rounds", "exit_stubs"} & set(o)
    assert o["steiner"] is False  # 4.2: the Steiner grid is an option again, default off
    c0 = cfg.with_values({("run", "timeout_s"): 0})
    assert c0.engine_options()["wall_clock_s"] == 0.0
    assert isinstance(c0.engine_options()["wall_clock_s"], float)


def test_update_config_keeps_comments(tmp_path):
    load_config(tmp_path)
    path = tmp_path / "topor.toml"
    before = path.read_text()
    n_comments = sum(1 for ln in before.splitlines() if ln.startswith("#"))
    update_config(path, {"vias.allowed_drills_mm": [0.3, 0.4], "run.timeout_s": 120,
                         "nets.do_not_touch": ["GND", "/a b"]})
    after = path.read_text()
    assert sum(1 for ln in after.splitlines() if ln.startswith("#")) >= n_comments - 3  # three commented defaults became active lines
    cfg2, findings = load_config(tmp_path)
    assert findings == []
    assert cfg2.get("run", "timeout_s") == 120
    assert cfg2.get("vias", "allowed_drills_mm") == [0.3, 0.4]
    assert cfg2.get("nets", "do_not_touch") == ["GND", "/a b"]
    assert cfg2.non_defaults() == {"run.timeout_s": 120, "vias.allowed_drills_mm": [0.3, 0.4],
                                   "nets.do_not_touch": ["GND", "/a b"]}
    # user comment and unrelated user edits survive
    path.write_text("# my note\n" + after.replace("respect_locked = true", "respect_locked = true  # mine"))
    update_config(path, {"run.timeout_s": 90})
    t = path.read_text()
    assert "# my note" in t and "respect_locked = true  # mine" in t
    assert load_config(tmp_path)[0].get("run", "timeout_s") == 90


def test_update_config_rejects_bad_change(tmp_path):
    load_config(tmp_path)
    with pytest.raises(ValueError):
        update_config(tmp_path / "topor.toml", {"run.nope": 1})
    with pytest.raises(ValueError):
        update_config(tmp_path / "topor.toml", {"run.timeout_s": -1})


def test_update_config_since_key_uncomments(tmp_path):
    load_config(tmp_path)
    p = tmp_path / "topor.toml"
    update_config(p, {"search.dangling_ends": "fixed"})
    assert load_config(tmp_path)[0].get("search", "dangling_ends") == "fixed"


def test_report_dir_for(tmp_path, monkeypatch):
    root = tmp_path / "root"
    monkeypatch.setenv("TOPOR_REPORT_ROOT", str(root))
    proj = tmp_path / "proj"
    ts = "20261101-120000"
    cfg = Config.defaults()
    assert cfg.report_dir_for(proj, "eprom", ts) == root / "eprom" / ts
    rel = cfg.with_values({("output", "report_dir"): "topor-report"})
    assert rel.report_dir_for(proj, "eprom", ts) == proj / "topor-report" / ts
    ab = cfg.with_values({("output", "report_dir"): str(tmp_path / "abs")})
    assert ab.report_dir_for(proj, "eprom", ts) == tmp_path / "abs" / ts
    monkeypatch.delenv("TOPOR_REPORT_ROOT")
    monkeypatch.setenv("XDG_CACHE_HOME", str(tmp_path / "xdg"))
    assert cfg.report_dir_for(proj, "eprom", ts) == tmp_path / "xdg/kicad/10.0/topor/eprom" / ts
    monkeypatch.delenv("XDG_CACHE_HOME")
    monkeypatch.setenv("HOME", str(tmp_path / "home"))
    assert cfg.report_dir_for(proj, "eprom", ts) == tmp_path / "home/.cache/kicad/10.0/topor/eprom" / ts


def test_render_toml_each_key_preceded_by_doc():
    lines = render_toml(Config.defaults()).splitlines()
    for s in schema.SETTINGS:
        idx = [i for i, ln in enumerate(lines) if ln.lstrip("# ").startswith(f"{s.key} =")]
        assert idx, s.key
        assert lines[idx[0] - 1].startswith("# ") and "default" in lines[idx[0] - 1], s.key


def test_topological_core_settings_reach_the_engine():
    """K1: every setting of the topological core was marked since 0.5.0 while the plugin is 0.4.0, so
    engine_options() dropped them: [optimize], [factors], net_tree, fuse_branches, stitch_islands ... set in
    topor.toml never reached the engine. They are available now (their defaults equal the engine's)."""
    from topor.schema import SETTINGS, available
    cfg = Config.defaults().with_values({("optimize", "rounds"): 2, ("search", "fuse_branches"): False,
                                         ("factors", "weight"): {"via": 30.0}, ("planes", "stitch_islands"): False})
    o = cfg.engine_options()
    assert o["topo_rounds"] == 2 and o["fuse_branches"] is False and o["stitch_islands"] is False
    assert o["factors"]["weight"] == {"via": 30.0}
    for key in ("rounds", "max_ripped", "objective", "mm_per_via", "pick", "variants", "moves", "fluctuation"):
        s = next(x for x in SETTINGS if x.section == "optimize" and x.key == key)
        assert available(s), key



def test_via_auto_settings_follow_the_taut_length(tmp_path):
    """5.4 defaults: [vias] relocate / between_crossings = "auto" are on with [search] length = "taut" in any loop
    (user 2026-11-11: cycles too), off with the "even" length; "on" / "off" / true / false force them (toml and
    --set). M0: "taut" is the default length, so the defaults have them on."""
    keys = ("via_relocate", "via_between")
    pick = lambda c: tuple(c.engine_options()[k] for k in keys)
    d = Config.defaults()
    assert pick(d) == (True, True)
    even = d.with_values({("search", "length"): "even"})
    assert pick(even) == (False, False)
    tl = d.with_values({("optimize", "loop"): "topor", ("search", "length"): "taut"})
    assert pick(tl) == (True, True)
    assert pick(d.with_values({("optimize", "loop"): "cycles"})) == (True, True)  # the cycles loop too
    assert pick(even.with_values({("optimize", "loop"): "topor"})) == (False, False)  # relocate needs taut
    assert pick(tl.with_values({("vias", "relocate"): "off", ("vias", "between_crossings"): False})) == (False, False)
    assert pick(even.with_values({("vias", "relocate"): "on", ("vias", "between_crossings"): True})) == (True, True)
    (tmp_path / "topor.toml").write_text("version = 1\n[vias]\nrelocate = true\nbetween_crossings = \"off\"\n")
    cfg, findings = load_config(tmp_path)
    assert pick(cfg) == (True, False)
    assert not [f for f in findings if f.code == "CFG_VALUE"]

def test_via_disc_height_follows_the_graded_site_price(tmp_path, monkeypatch):
    """TW6 r4 (lead 2026-11-19): [capacity] via_disc_height = "auto" (default) is on with [vias] site_price = "graded"
    (plan and drawing then measure a via's room at its real point), off with "off"; a value set by the user wins
    ("on" / "off" / true / false, toml and --set)."""
    monkeypatch.setenv("TOPOR_UNRELEASED_SETTINGS", "1")  # since 0.5.0
    h = lambda c: c.engine_options()["via_disc_height"]
    d = Config.defaults()
    assert d.get("capacity", "via_disc_height") == "auto"
    assert h(d) is False
    g = d.with_values({("vias", "site_price"): "graded"})
    assert h(g) is True
    assert h(g.with_values({("capacity", "via_disc_height"): "off"})) is False
    assert h(g.with_values({("capacity", "via_disc_height"): False})) is False
    assert h(d.with_values({("capacity", "via_disc_height"): "on"})) is True
    assert h(d.with_values({("capacity", "via_disc_height"): True})) is True
    assert h(d.with_values({("capacity", "via_disc_height"): "auto"})) is False
    (tmp_path / "topor.toml").write_text("version = 1\n[vias]\nsite_price = \"graded\"\n[capacity]\nvia_disc_height = false\n")
    cfg, findings = load_config(tmp_path)
    assert h(cfg) is False and not [f for f in findings if f.code == "CFG_VALUE"]
    (tmp_path / "topor.toml").write_text("version = 1\n[vias]\nsite_price = \"graded\"\n")
    cfg, findings = load_config(tmp_path)
    assert h(cfg) is True and not [f for f in findings if f.code == "CFG_VALUE"]


def test_site_move_detour_reaches_the_engine(monkeypatch):
    """TW6 r4: [optimize] site_move_detour (excess-ratio scale of E's detour price, default 0.5, 0 = none) goes to the
    engine as opt_site_move_detour, a float."""
    monkeypatch.setenv("TOPOR_UNRELEASED_SETTINGS", "1")
    d = Config.defaults()
    assert d.engine_options()["opt_site_move_detour"] == 0.5
    assert d.with_values({("optimize", "site_move_detour"): 0}).engine_options()["opt_site_move_detour"] == 0.0


def test_m0_defaults_are_the_topor_method(tmp_path):
    """M0 (user 2026-11-12, "change the options to match TopoR"): the defaults are TopoR's method (Polubasov 2010):
    the TopoR loop on the topology, the initial routing once, taut lengths, the per-edge capacity model priced (user
    2026-11-13, interim: the per-layer cut test, the method's price, is too slow for qmtech within the time limit), no drawing feedback with the TopoR loop. The engine's own defaults agree
    (engine/src/model.rs m0_defaults_are_the_topor_method). The values before M0 stay available, and drawing_feedback
    "auto" is on with the cycles loop (the behaviour before M0)."""
    d = Config.defaults()
    assert (d.get("optimize", "loop"), d.get("optimize", "initial"), d.get("search", "length"),
            d.get("capacity", "model"), d.get("capacity", "edges_test"), d.get("search", "drawing_feedback")) == \
        ("topor", "once", "taut", "edges", "price", "auto")
    e = d.engine_options()
    assert (e["opt_loop"], e["initial"], e["search_length"], e["capacity_model"], e["edges_test"],
            e["drawing_feedback"]) == ("topor", "once", "taut", "edges", "price", False)
    old = d.with_values({("optimize", "loop"): "cycles", ("optimize", "initial"): "per_cycle",
                         ("search", "length"): "even", ("capacity", "model"): "edges",
                         ("capacity", "edges_test"): "refuse"})
    o = old.engine_options()
    assert (o["opt_loop"], o["initial"], o["search_length"], o["capacity_model"], o["edges_test"], o["drawing_feedback"],
            o["via_relocate"], o["via_between"]) == ("cycles", "per_cycle", "even", "edges", "refuse", True, False, False)
    assert d.with_values({("search", "drawing_feedback"): "on"}).engine_options()["drawing_feedback"] is True
    assert old.with_values({("search", "drawing_feedback"): "off"}).engine_options()["drawing_feedback"] is False
    (tmp_path / "topor.toml").write_text("version = 1\n[search]\ndrawing_feedback = true\n")
    cfg, findings = load_config(tmp_path)
    assert cfg.engine_options()["drawing_feedback"] is True and not [f for f in findings if f.code == "CFG_VALUE"]


def test_removed_keys_are_ignored_with_a_warning(tmp_path):
    """CL cleanup: an old topor.toml that sets removed keys (also whole removed sections) still loads; each such
    key gives CFG_REMOVED_KEY ("ignored, removed in ...") and nothing else changes."""
    from topor.schema import REMOVED, SETTINGS_BY_KEY
    assert not set(REMOVED) & set(SETTINGS_BY_KEY)
    (tmp_path / "topor.toml").write_text(
        "version = 1\n[run]\nthreads = 4\npartial_routes = true\ntimeout_s = 30\n"
        "[vias]\nreduction = false\n[ripup]\nrip_pass = false\ngrowth = 2.0\n"
        "[iterations]\ncontinue_rounds = 0\n[expert]\nhist_fail = 2.0\ndrc_loop_cap = 3\n")
    cfg, findings = load_config(tmp_path)
    removed = sorted(f.items[0] for f in findings if f.code == "CFG_REMOVED_KEY")
    assert removed == sorted(["run.partial_routes", "vias.reduction", "ripup.rip_pass", "ripup.growth",
                              "iterations.continue_rounds", "expert.hist_fail"])
    assert all("ignored: removed in" in f.message and f.severity == "warning"
               for f in findings if f.code == "CFG_REMOVED_KEY")
    assert [f.code for f in findings if f.code != "CFG_REMOVED_KEY"] == []
    assert cfg.get("run", "timeout_s") == 30.0 and cfg.get("expert", "drc_loop_cap") == 3
    text = render_toml(Config.defaults())
    assert "[ripup]" not in text and "[iterations]" not in text


def test_refine_lanes_auto_or_count(tmp_path):
    """par-refine: [optimize] refine_lanes = "auto" (default) reaches the engine as 0, a count as itself; a bad
    word or 0 is a finding and keeps the default."""
    (tmp_path / "topor.toml").write_text('version = 1\n[optimize]\nrefine_lanes = 4\n')
    cfg, _ = load_config(tmp_path)
    assert cfg.engine_options()["refine_lanes"] == 4
    (tmp_path / "topor.toml").write_text('version = 1\n[optimize]\nrefine_lanes = "auto"\n')
    cfg, f = load_config(tmp_path)
    assert cfg.engine_options()["refine_lanes"] == 0 and not [x for x in f if "refine_lanes" in str(x)]
    for bad in ('"many"', "0"):
        (tmp_path / "topor.toml").write_text(f'version = 1\n[optimize]\nrefine_lanes = {bad}\n')
        cfg, f = load_config(tmp_path)
        assert cfg.engine_options()["refine_lanes"] == 0 and [x for x in f if "refine_lanes" in str(x)], bad



def test_draw_lanes_auto_or_count(tmp_path):
    """par-draw: [drawing] draw_lanes = "auto" (default) reaches the engine as 0, a count as itself; a bad word
    or 0 is a finding and keeps the default."""
    cfg, _ = load_config(tmp_path)
    assert cfg.engine_options()["draw_lanes"] == 0
    (tmp_path / "topor.toml").write_text('version = 1\n[drawing]\ndraw_lanes = 3\n')
    cfg, _ = load_config(tmp_path)
    assert cfg.engine_options()["draw_lanes"] == 3
    for bad in ('"many"', "0"):
        (tmp_path / "topor.toml").write_text(f'version = 1\n[drawing]\ndraw_lanes = {bad}\n')
        cfg, f = load_config(tmp_path)
        assert cfg.engine_options()["draw_lanes"] == 0 and [x for x in f if "draw_lanes" in str(x)], bad

def test_m6_removed_keys_name_m6_and_leave_the_engine_alone(tmp_path):
    """M6 (6b, user 2026-11-18): [search] neck_in_drawing and [drawing] lane_walls are removed keys. Every value an
    old topor.toml can hold (true / false, "price" / "hard") is ignored with CFG_REMOVED_KEY naming M6, the engine
    options no longer carry them, and drawing_feedback stays a live key."""
    from topor.schema import REMOVED_IN, REMOVED_WHEN, SETTINGS_BY_KEY
    assert REMOVED_WHEN[("search", "neck_in_drawing")] == REMOVED_WHEN[("drawing", "lane_walls")] == "M6 of 2026-11-18"
    assert ("search", "drawing_feedback") in SETTINGS_BY_KEY
    for nid, lw in ((True, "hard"), (False, "price")):
        (tmp_path / "topor.toml").write_text(
            f"version = 1\n[search]\nneck_in_drawing = {str(nid).lower()}\n[drawing]\nlane_walls = \"{lw}\"\n")
        cfg, findings = load_config(tmp_path)
        rem = {f.items[0]: f.message for f in findings if f.code == "CFG_REMOVED_KEY"}
        assert sorted(rem) == ["drawing.lane_walls", "search.neck_in_drawing"], findings
        assert all("ignored: removed in M6 of 2026-11-18 (" in m for m in rem.values()), rem
        # the line is named, as for CFG_DEPRECATED_KEY (V-5)
        assert "'search.neck_in_drawing' in topor.toml (line 3) is ignored" in rem["search.neck_in_drawing"], rem
        assert "'drawing.lane_walls' in topor.toml (line 5) is ignored" in rem["drawing.lane_walls"], rem
        assert [f.code for f in findings if f.code != "CFG_REMOVED_KEY"] == []
        eo = cfg.engine_options()
        assert "neck_in_drawing" not in eo and "lane_walls" not in eo
    # a whole removed section ([ripup], CL cleanup) names its line too
    (tmp_path / "topor.toml").write_text("version = 1\n[ripup]\n# old\ngrowth = 2\n")
    _, findings = load_config(tmp_path)
    assert [f.message for f in findings if f.code == "CFG_REMOVED_KEY"][0].startswith("'ripup.growth' in topor.toml (line 4) is ignored"), findings
    # a key of the CL cleanup still names the CL cleanup
    (tmp_path / "topor.toml").write_text("version = 1\n[run]\npartial_routes = true\n")
    _, findings = load_config(tmp_path)
    assert [f.message for f in findings if f.code == "CFG_REMOVED_KEY"][0].count(f"removed in {REMOVED_IN} (") == 1


def test_any_negative_grace_is_accepted_as_no_bound(tmp_path):
    """limit_grace_s / drawing_grace_s: any negative value = no bound (user 2026-11-17): -1 and -5 load without a
    finding and reach the engine options as given; the defaults are 30 s and 60 s."""
    from topor.schema import SETTINGS
    by = {(s.section, s.key): s for s in SETTINGS}
    assert by[("run", "limit_grace_s")].default == 30 and by[("run", "drawing_grace_s")].default == 300
    for v in (-1, -5):
        (tmp_path / "topor.toml").write_text(f"version = 1\n[run]\nlimit_grace_s = {v}\ndrawing_grace_s = {v}\n")
        cfg, findings = load_config(tmp_path)
        assert "CFG_VALUE" not in codes(findings), findings
        assert cfg.get("run", "limit_grace_s") == v and cfg.get("run", "drawing_grace_s") == v
    (tmp_path / "topor.toml").write_text("version = 1\n[run]\ndrawing_grace_s = 90000\n")
    _, findings = load_config(tmp_path)
    assert "CFG_VALUE" in codes(findings)


@pytest.mark.parametrize("key", ["limit_grace_s", "drawing_grace_s", "timeout_s", "timeout_overrun_s"])
@pytest.mark.parametrize("val", ["inf", "-inf", "+inf", "nan", "-nan"])
def test_non_finite_seconds_are_a_config_error(tmp_path, key, val):
    """verify limit-wait r3: -inf / nan passed the range test, serialised as -Infinity / NaN and the engine
    then refused the whole run ('could not read this board'); a clear CFG_VALUE and the default instead."""
    (tmp_path / "topor.toml").write_text(f"version = 1\n[run]\n{key} = {val}\n")
    cfg, findings = load_config(tmp_path)
    bad = [f for f in findings if f.code == "CFG_VALUE"]
    assert len(bad) == 1 and key in bad[0].message and "finite" in bad[0].message, [f.message for f in findings]
    assert cfg.get("run", key) == schema.SETTINGS_BY_KEY[("run", key)].default


@pytest.mark.parametrize("key", ["limit_grace_s", "drawing_grace_s"])
@pytest.mark.parametrize("val,want", [("-1", -1), ("0", 0), ("12.5", 12.5), ("-5", -5)])
def test_finite_graces_still_accepted(tmp_path, key, val, want):
    (tmp_path / "topor.toml").write_text(f"version = 1\n[run]\n{key} = {val}\n")
    cfg, findings = load_config(tmp_path)
    assert not [f for f in findings if f.code.startswith("CFG_")], [f.message for f in findings]
    assert cfg.get("run", key) == want


@pytest.mark.parametrize("val", ["inf", "-inf", "nan"])
def test_non_finite_inside_list_and_table_is_a_config_error(tmp_path, val):
    """limit-wait r5: inf / nan inside a list or table setting passed (allowed_drills_mm = [inf] crashed
    engine_options with OverflowError, factors.weight inf/nan went out as Infinity/NaN JSON)."""
    for sec, key, text in (("vias", "allowed_drills_mm", f"[0.3, {val}]"), ("factors", "weight", "{ via = " + val + " }")):
        (tmp_path / "topor.toml").write_text(f"version = 1\n[{sec}]\n{key} = {text}\n")
        cfg, findings = load_config(tmp_path)
        bad = [f for f in findings if f.code == "CFG_VALUE"]
        assert len(bad) == 1 and key in bad[0].message and ("finite" in bad[0].message or (val != "inf" and sec == "vias")), (sec, [f.message for f in findings])
        assert cfg.get(sec, key) == schema.SETTINGS_BY_KEY[(sec, key)].default


def test_finite_list_and_table_values_still_accepted(tmp_path):
    (tmp_path / "topor.toml").write_text("version = 1\n[factors]\nweight = { via = 30.5 }\n")
    cfg, findings = load_config(tmp_path)
    assert not [f for f in findings if f.code.startswith("CFG_")], [f.message for f in findings]
    assert cfg.get("factors", "weight") == {"via": 30.5}


def test_toml_setting_of_a_later_release_is_a_visible_warning(tmp_path):
    """A topor.toml value of a `since` > plugin version setting never reaches the engine: loud, naming setting + version."""
    (tmp_path / "topor.toml").write_text('version = 1\n[search]\ndangling_ends = "fixed"\ndangling_lead_mm = 1.5\n')
    cfg, findings = load_config(tmp_path)
    got = {f.items[0]: f for f in findings if f.code == "CFG_NOT_YET_AVAILABLE"}
    assert set(got) == {"search.dangling_ends", "search.dangling_lead_mm"}
    f = got["search.dangling_ends"]
    assert f.severity == "warning" and "0.5.0" in f.message and "line 3" in f.message
    assert "dangling_ends" not in str(cfg.engine_options())  # the gate itself stays
    # a value equal to the default changes nothing: quiet
    (tmp_path / "topor.toml").write_text('version = 1\n[search]\ndangling_lead_mm = 0.0\n')
    assert "CFG_NOT_YET_AVAILABLE" not in codes(load_config(tmp_path)[1])


def test_unavailable_overrides_and_opt_in(monkeypatch):
    from topor.config import unavailable_overrides
    monkeypatch.delenv("TOPOR_UNRELEASED_SETTINGS", raising=False)
    assert unavailable_overrides([("search", "dangling_ends"), "optimize.rounds", ("nope", "x")]) == ["search.dangling_ends (since 0.5.0)"]
    monkeypatch.setenv("TOPOR_UNRELEASED_SETTINGS", "1")
    assert unavailable_overrides([("search", "dangling_ends")]) == []


def test_opt_in_reaches_engine_options(monkeypatch):
    from topor.config import Config
    cfg = Config.defaults()
    cfg.values[("search", "dangling_ends")] = "fixed"
    monkeypatch.delenv("TOPOR_UNRELEASED_SETTINGS", raising=False)
    without = cfg.engine_options()
    monkeypatch.setenv("TOPOR_UNRELEASED_SETTINGS", "1")
    with_ = cfg.engine_options()
    assert "dangling_ends" not in str(without)
    assert "dangling_ends" in str(with_) and "fixed" in str(with_)


def test_error_weights_table_keys_values_and_short_alias(tmp_path):
    """error-kinds: [optimize] error_weights takes the five kind keys with values 1 .. 100 (else CFG_VALUE, the
    default {} is used); short_weight and error_weights.short both set and different = CFG_WEIGHT_CONFLICT."""
    def load(body):
        (tmp_path / "topor.toml").write_text("version = 1\n[optimize]\n" + body)
        cfg, findings = load_config(tmp_path)
        return cfg.get("optimize", "error_weights"), {f.code for f in findings}, cfg.engine_options()

    w, codes, eng = load("error_weights = { short = 3, hole = 2.5 }\n")
    assert w == {"short": 3, "hole": 2.5} and not codes & {"CFG_VALUE", "CFG_WEIGHT_CONFLICT"}
    assert eng["error_weights"] == {"short": 3, "hole": 2.5}
    for bad in ("error_weights = { open = 2 }\n", "error_weights = { short = 0.5 }\n",
                "error_weights = { short = 101 }\n", "error_weights = { short = \"x\" }\n"):
        w, codes, _ = load(bad)
        assert w == {} and "CFG_VALUE" in codes, bad
    _, codes, _ = load("short_weight = 2.0\nerror_weights = { short = 3 }\n")
    assert "CFG_WEIGHT_CONFLICT" in codes
    for same in ("short_weight = 3.0\nerror_weights = { short = 3 }\n", "error_weights = { short = 3 }\n",
                 "short_weight = 3.0\nerror_weights = { hole = 2 }\n"):
        assert "CFG_WEIGHT_CONFLICT" not in load(same)[1], same


def test_threads_reaches_engine(tmp_path, monkeypatch):
    """[run] threads: a number reaches the engine as itself; "auto" = RAYON_NUM_THREADS, else cores - 2 (min 1)."""
    (tmp_path / "topor.toml").write_text('version = 1\n[run]\nthreads = 6\n')
    cfg, _ = load_config(tmp_path)
    assert cfg.engine_options()["threads"] == 6
    (tmp_path / "topor.toml").write_text('version = 1\n[run]\nthreads = "auto"\n')
    cfg, f = load_config(tmp_path)
    monkeypatch.setenv("RAYON_NUM_THREADS", "4")
    assert cfg.engine_options()["threads"] == 4 and not [x for x in f if "threads" in str(x)]
    monkeypatch.setattr("os.cpu_count", lambda: 8)
    monkeypatch.setenv("RAYON_NUM_THREADS", "0")  # rayon reads 0 as "all cores": here = unset, cores - 2
    assert cfg.engine_options()["threads"] == 6
    monkeypatch.setenv("RAYON_NUM_THREADS", "-1")  # negative = unset too, never sent to the engine (it refuses it)
    assert cfg.engine_options()["threads"] == 6
    monkeypatch.delenv("RAYON_NUM_THREADS")
    assert cfg.engine_options()["threads"] == 6
    monkeypatch.setattr("os.cpu_count", lambda: 1)
    assert cfg.engine_options()["threads"] == 1
