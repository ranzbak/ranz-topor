"""ports.DialogState (PY-9): the progress dialog's stop / pause / stable rules without wx, so they run in CI."""
import pytest

from topor.ports import DialogState

# (presses, stable at each press) -> (stopped_at, accepted, discarded, ok_at_press); a press = (button, time)
STOPS = [
    ([], {}, (None, False, False, None)),
    ([("accept", 1.0)], {}, (1.0, True, False, False)),
    ([("accept", 1.0)], {"stable": True}, (1.0, True, False, True)),
    ([("cancel", 2.0)], {"stable": True}, (2.0, False, True, False)),
    # Cancel after Accept still drops the run; the Accept's press time and latch stay
    ([("accept", 1.0), ("cancel", 5.0)], {"stable": True}, (1.0, True, True, True)),
    # Accept after Cancel and a second press of the same button change nothing
    ([("cancel", 2.0), ("accept", 3.0)], {}, (2.0, False, True, False)),
    ([("accept", 1.0), ("accept", 4.0)], {}, (1.0, True, False, False)),
    ([("cancel", 2.0), ("cancel", 4.0)], {}, (2.0, False, True, False)),
]


@pytest.mark.parametrize("presses, kw, want", STOPS)
def test_stop_presses(presses, kw, want):
    s = DialogState()
    s.set_stable(kw.get("stable", False))
    for button, at in presses:
        getattr(s, button)(at)
    assert (s.stopped_at, s.accepted, s.discarded, s.ok_at_press) == want
    assert s.stopped is (want[0] is not None)


@pytest.mark.parametrize("stop", ["accept", "cancel", "not_pausable"])
def test_a_stop_or_the_end_of_the_pausable_step_ends_a_pause(stop):
    s = DialogState()
    assert not s.toggle_pause(1.0) and not s.paused  # nothing that can pause runs yet
    assert not s.set_pausable(True) and s.toggle_pause(2.0) and s.paused_at == 2.0
    if stop == "not_pausable":
        assert s.set_pausable(False) and not s.paused
        return
    getattr(s, stop)(3.0)
    assert not s.paused
    assert not s.set_pausable(True) and not s.pausable, "no Pause after a stop"
    assert not s.toggle_pause(4.0) and not s.paused


def test_pause_toggles_and_stable_never_goes_back():
    s = DialogState()
    s.set_pausable(True)
    assert s.toggle_pause(1.0) and s.paused and s.toggle_pause(2.0) and not s.paused
    assert s.set_stable(True) and not s.set_stable(True)
    assert not s.set_stable(False) and s.stable
