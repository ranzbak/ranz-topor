"""ports.DialogState (PY-9): the progress dialog's stop / pause rules without wx, so they run in CI."""
import pytest

from topor.ports import DialogState

# presses -> (stopped_at, accepted, discarded); a press = (button, time)
STOPS = [
    ([], (None, False, False)),
    ([("accept", 1.0)], (1.0, True, False)),
    ([("cancel", 2.0)], (2.0, False, True)),
    # Cancel after Accept still drops the run; the Accept's press time stays
    ([("accept", 1.0), ("cancel", 5.0)], (1.0, True, True)),
    # Accept after Cancel and a second press of the same button change nothing
    ([("cancel", 2.0), ("accept", 3.0)], (2.0, False, True)),
    ([("accept", 1.0), ("accept", 4.0)], (1.0, True, False)),
    ([("cancel", 2.0), ("cancel", 4.0)], (2.0, False, True)),
]


@pytest.mark.parametrize("presses, want", STOPS)
def test_stop_presses(presses, want):
    s = DialogState()
    for button, at in presses:
        getattr(s, button)(at)
    assert (s.stopped_at, s.accepted, s.discarded) == want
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


def test_pause_toggles():
    s = DialogState()
    s.set_pausable(True)
    assert s.toggle_pause(1.0) and s.paused and s.toggle_pause(2.0) and not s.paused
