"""CH-4 MSG-CONTRACT (PY-3, CO-14): the plugin's copies of engine report texts are checked against the engine's own
``pub const`` in engine/src/topo/core.rs and the line shapes in the topo modules (read as text, no cargo), so rewording an engine line without its Python
copy fails here instead of silently turning a finding into nothing."""
import re
from pathlib import Path

from topor import messages, postrun, report

ROOT = Path(__file__).resolve().parents[2]
TOPO = ROOT / "engine" / "src" / "topo"
# core.rs and the modules split out of it (CH-6/CH-7 moved the line builders); core.rs last so its consts win
CORE = "\n".join(p.read_text() for p in sorted(TOPO.glob("*.rs"), key=lambda p: p.name == "core.rs"))


def rust_consts() -> dict:
    """Every ``pub const NAME: &str = "...";`` of core.rs, unescaped. O(len)."""
    return {m[1]: m[2].replace('\\"', '"').replace("\\\\", "\\")
            for m in re.finditer(r'pub const ([A-Z_]+): &str = "((?:[^"\\]|\\.)*)";', CORE)}


#: Python copy -> the core.rs const it must equal
EQUAL = {
    "postrun.DIFF_PAIR_REASON": (postrun.DIFF_PAIR_REASON, "DIFF_PAIR"),
    "postrun.DRAW_BOUND_LINE": (postrun.DRAW_BOUND_LINE, "DRAW_BOUND_LINE"),
    "postrun.DRAWING_CUT_LINE": (postrun.DRAWING_CUT_LINE, "DRAWING_CUT_LINE"),
    "postrun.TIME_LIMIT_WAIT": (postrun.TIME_LIMIT_WAIT, "TIME_LIMIT_WAIT"),
    "postrun.OVERRUN_CAP_LINE": (postrun.OVERRUN_CAP_LINE, "OVERRUN_CAP_LINE"),
    "postrun.NOTHING_TO_DRAW": (postrun.NOTHING_TO_DRAW, "NOTHING_TO_DRAW"),
}
#: Python copy -> the core.rs const it must be the start of (the plugin matches the prefix only)
PREFIX = {
    "postrun.TIME_HIT": (postrun.TIME_HIT, "TIME_HIT"),
    "messages.PLAN_READY": (messages.PLAN_READY, "PLAN_READY_STAGE"),
}


def test_every_python_copy_matches_its_engine_const():
    rs = rust_consts()
    for name, (py, const) in EQUAL.items():
        assert const in rs, f"{const} is no pub const in core.rs any more ({name} copies it)"
        assert py == rs[const], f"{name} = {py!r}, core.rs {const} = {rs[const]!r}"
    for name, (py, const) in PREFIX.items():
        assert const in rs, f"{const} is no pub const in core.rs any more ({name} copies it)"
        assert py and rs[const].startswith(py), f"{name} = {py!r} is not the start of core.rs {const} = {rs[const]!r}"


def test_the_line_shapes_the_plugin_splits_are_the_engines():
    """run.py splits the engine's TIME_HIT line at " (" and the cap line at "): ", and keys the OK-at-stable case on a
    fragment of the TIME_HIT reason; NOTHING_TO_DRAW comes as an "ERROR: " line."""
    for shape in ('"{TIME_HIT} ({why})"', '"{OVERRUN_CAP_LINE} ({}): ', 'format!("ERROR: {why}")',
                  "cut the drawing of the stable plan", '"{TIME_LIMIT_WAIT} the limit was reached'):
        assert shape in CORE, f"core.rs no longer writes {shape!r}: plugin/topor/run.py / postrun.py read that shape"


def engine_stop_reasons() -> set:
    """The stop reasons the engine produces: the arms ``StopReason::X => "<reason>"`` of ``StopReason::as_str``
    (topo/limit_report.rs), the only place the topological core makes one (CH-14). O(len)."""
    return set(re.findall(r'StopReason::\w+ => "([^"]+)"', CORE))


def test_stop_words_name_engine_stop_reasons():
    """report.STOP_WORDS: every key the plugin does not make itself (timeout_wall / timeout_cpu) is a stop reason the
    engine produces, and every one it produces has its words (vfy-msg-contract finding 2: a literal anywhere in the
    sources passed a reworded producer)."""
    made = engine_stop_reasons()
    assert len(made) >= 9, f"StopReason::as_str arms not found: {made}"
    words = set(report.STOP_WORDS) - {"timeout_wall", "timeout_cpu"}
    assert not words - made, f"STOP_WORDS keys the engine never produces: {sorted(words - made)}"
    assert not made - words, f"engine stop reasons without STOP_WORDS: {sorted(made - words)}"


def test_the_stop_words_test_sees_a_reworded_producer():
    """Rewording one producer arm (here "re-lay budget", whose literal also stands in comments) fails the check."""
    global CORE
    good = CORE
    try:
        CORE = good.replace('=> "re-lay budget"', '=> "relay budget"')
        assert CORE != good
        try:
            test_stop_words_name_engine_stop_reasons()
        except AssertionError as e:
            assert "re-lay budget" in str(e)
        else:
            raise AssertionError("a reworded stop reason producer passed the check")
    finally:
        CORE = good


def test_prose_quotes_the_whole_plan_ready_stage():
    """messages.py and the schema help quote the progress stage the user waits for: always the whole copy."""
    for f in ("messages.py", "schema.py"):
        text = (ROOT / "plugin" / "topor" / f).read_text()
        n = text.count("first plan ready")
        assert n and n == text.count(messages.PLAN_READY), f
    assert messages.PLAN_READY in messages.MESSAGES["NOTHING_TO_DRAW"].cause
    assert messages.PLAN_READY in messages.MESSAGES["NOTHING_TO_DRAW"].fix


def test_the_contract_test_sees_a_reworded_const():
    """A const reworded on the Rust side only fails the contract (CO-14 done-when)."""
    global CORE
    good = CORE
    try:
        CORE = good.replace('pub const TIME_LIMIT_WAIT: &str = "time limit wait:"', 'pub const TIME_LIMIT_WAIT: &str = "limit wait:"')
        assert CORE != good
        try:
            test_every_python_copy_matches_its_engine_const()
        except AssertionError as e:
            assert "TIME_LIMIT_WAIT" in str(e)
        else:
            raise AssertionError("a reworded const passed the contract")
    finally:
        CORE = good
