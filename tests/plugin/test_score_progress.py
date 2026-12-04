"""Score display (user 2026-11-11: "It would help if I can see the current score, and the best score in the UI"):
the engine's per-round score and round lines reach the UI's progress and log.txt (one line per round, once).

The run flow test uses the real engine for the routed result, wrapped in a job double whose progress carries a
scripted score (like test_run_cpu_limit.py); the label formatting is tested in test_ui_wx.py.
"""
import json

import pytest

from topor import run as run_mod
from topor.ports import Progress

L1 = ("run 1, round 1: errors 3, open 0, vias 166, length 7.384 m, shrinkages 1; rule violations 3, routed 426 of "
      "426: new best (the first result)")
L2 = ("run 2, round 1: errors 5, open 0, vias 168, length 7.412 m, shrinkages 1; rule violations 5, routed 426 of "
      "426: worse than the best (run 1, round 1): errors +2")
L3 = "run 1, round 2: not judged (cut short by the time limit or Accept)"


def test_round_log_lines_writes_each_round_once_and_says_a_gap():
    p = Progress(rounds_ended=2, round_lines=[L1, L2])
    assert run_mod.round_log_lines(p, 0) == [f"round ended: {L1}", f"round ended: {L2}"]
    assert run_mod.round_log_lines(p, 1) == [f"round ended: {L2}"]
    assert run_mod.round_log_lines(p, 2) == []
    # the engine keeps the last lines only: rounds 1-3 fell out of its list before the poll
    q = Progress(rounds_ended=5, round_lines=[L2, L3])
    assert run_mod.round_log_lines(q, 1) == ["round log: 2 round lines missed", f"round ended: {L2}",
                                             f"round ended: {L3}"]
    # an old engine without the fields
    assert run_mod.round_log_lines(Progress.from_json({"phase": "route"}), 0) == []


C1 = ("loop cycle: run 1, cycle 1, at 4.20 s, cycle 3.100 s, table wait 0.000 s, slot wait 0.000 s, errors 9 "
      "(shorts 0), pick errors 9, pick 1200.0")
C2 = ("loop cycle: run 2, cycle 1, at 4.90 s, cycle 3.500 s, table wait 0.000 s, slot wait 0.400 s, errors 7 "
      "(shorts 1), pick errors 7, pick 1100.0")
C3 = ("loop slots: run 1 ended its loop after 1 cycles; so far 2.5 % of the 4 compute slots' time was idle while "
      "a loop ran (0.4 slot-s of 4.0 s; [optimize] table_lag = 0)")


def test_cycle_log_lines_writes_each_cycle_once_and_says_a_gap():
    """sync-wait: the per-cycle loop lines reach log.txt once each, a gap is said once, an old engine has none."""
    p = Progress(cycles_logged=2, cycle_lines=[C1, C2])
    assert run_mod.cycle_log_lines(p, 0) == [C1, C2]
    assert run_mod.cycle_log_lines(p, 1) == [C2]
    assert run_mod.cycle_log_lines(p, 2) == []
    q = Progress(cycles_logged=6, cycle_lines=[C2, C3])
    assert run_mod.cycle_log_lines(q, 2) == ["loop cycle log: 2 cycle lines missed", C2, C3]
    assert run_mod.cycle_log_lines(q, 3) == ["loop cycle log: 1 cycle lines missed", C2, C3]
    assert run_mod.cycle_log_lines(q, 4) == [C2, C3]
    assert run_mod.cycle_log_lines(q, 5) == [C3]
    old = Progress.from_json({"phase": "route"})
    assert (old.cycles_logged, old.cycle_lines) == (0, []) and run_mod.cycle_log_lines(old, 0) == []
    r = Progress.from_json({"phase": "route", "cycles_logged": 2, "cycle_lines": [C1, C2]})
    assert (r.cycles_logged, r.cycle_lines) == (2, [C1, C2])


def test_progress_from_json_reads_the_score():
    best = {"errors": 3.0, "open": 0, "vias": 166, "length_mm": 7384.0, "shrinkages": 1}
    last = {"errors": 5.0, "open": 0, "violations": 5, "vias": 168, "length_mm": 7412.0, "shrinkages": 1}
    d = {"phase": "route", "best_run": 1, "best_round": 1, "best_score": best, "last_run": 2, "last_round": 1,
         "last_score": last, "last_routed": 426, "last_vs_best": "worse", "last_decider": "errors", "last_delta": 2.0,
         "rounds_ended": 2, "round_lines": [L1, L2]}
    p = Progress.from_json(d)
    # OP-7: the score rows are the only copy of a score (no scalar best_errors / last_vias / ... besides them)
    assert (p.best_run, p.best_round, p.best_score) == (1, 1, best)
    assert (p.last_run, p.last_round, p.last_score, p.last_routed) == (2, 1, last, 426)
    assert not hasattr(p, "best_errors") and not hasattr(p, "last_vias")
    assert (p.last_vs_best, p.last_decider, p.last_delta) == ("worse", "errors", 2.0)
    assert (p.rounds_ended, p.round_lines) == (2, [L1, L2])
    assert Progress.from_json({"phase": "x"}).round_lines == []


pytest.importorskip("wx")
pytest.importorskip("topor_engine")

from test_run_flow import CFG, ProxyEngine, ProxyJob, app, do_run, eprom, reports, _report_root  # noqa: E402,F401
from topor.fake import ScriptedUi  # noqa: E402

# per poll: (rounds_ended, round_lines, score fields)
SCRIPT = [
    (1, [L1], dict(cycles_logged=1, cycle_lines=[C1], best_run=1, best_round=1, best_score=dict(errors=3, vias=166, length_mm=7384.0),
                   last_run=1, last_round=1, last_score=dict(errors=3, vias=166, length_mm=7384.0), last_vs_best="new best")),
    (3, [L1, L2, L3], dict(cycles_logged=3, cycle_lines=[C1, C2, C3], best_run=1, best_round=1, best_score=dict(errors=3, vias=166, length_mm=7384.0),
                           last_run=2, last_round=1, last_score=dict(errors=5, vias=168, length_mm=7412.0),
                           last_vs_best="worse", last_decider="errors", last_delta=2.0)),
]


class ScoreJob(ProxyJob):
    def progress(self):
        d = json.loads(super().progress())
        n, lines, score = SCRIPT[min(self.polls, len(SCRIPT)) - 1]
        d.update(score, rounds_ended=n, round_lines=lines)
        return json.dumps(d)


class ScoreEngine(ProxyEngine):
    def route_async(self, m, o):
        j = super().route_async(m, o)
        if len(self.jobs) == 1:  # the first routing job only
            j.__class__ = ScoreJob
        return j


def test_run_flow_logs_every_round_once_and_shows_the_score(app, eprom, tmp_path, reports):
    eng = ScoreEngine(hold=4)
    ui = ScriptedUi(accept=False)
    _, _, out = do_run(eprom, tmp_path, ui=ui, cfg=CFG, engine=eng)
    log = (out.report_dir / "log.txt").read_text()
    for line in (L1, L2, L3):
        assert log.count(f"round ended: {line}") == 1, log[-3000:]
    assert log.index(L1) < log.index(L2) < log.index(L3)
    for line in (C1, C2, C3):
        assert log.count(line) == 1, log[-3000:]
    shown = [c[1][0] for c in ui.calls if c[0] == "progress" and c[1][0].last_round]
    assert shown, "the UI got the score"
    last = shown[-1]
    assert (last.last_run, last.last_round, last.last_score["errors"]) == (2, 1, 5)
    assert (last.last_vs_best, last.last_decider) == ("worse", "errors")
    assert (last.best_run, last.best_round, last.best_score["errors"], last.best_score["vias"]) == (1, 1, 3, 166)
