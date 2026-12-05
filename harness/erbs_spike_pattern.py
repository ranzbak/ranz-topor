"""Approved pattern erbs_spike_m3 (user 2026-12-05, "looks good in the dotted line"): a crop of the public qmtech board
(window 140.5..146 x 108.5..122 mm; harness.abstract_crop --name intb). Net JS1_6's ERBS (dashed line) had 3 spikes
(back-turns of 176 deg) on b83e6655 and has none since erbs-spikes (docs/dev/design/erbs-spikes.md, M3).

The expected answer is the ERBS path only (JS1_6 has no turn > 150 deg); the drawn copper is NOT part of it.
Engine test: engine/tests/topo_erbs_spike_m3.rs on engine/tests/fixtures/erbs_spike/model-erbs_spike_m3.json.

    python -m harness.erbs_spike_pattern CROP_PROBLEM_PCB   (rebuilds the fixture from <crop>/problem/intb.kicad_pcb)
"""
import sys
import json
from pathlib import Path

from harness.radii_patterns import model_fixture

NAME = "erbs_spike_m3"
STATUS = {NAME: "APPROVED (user 2026-12-05)"}
FIXTURE = Path(__file__).resolve().parents[1] / "engine/tests/fixtures/erbs_spike" / f"model-{NAME}.json"

if __name__ == "__main__":
    model_fixture(NAME, Path(sys.argv[1]), FIXTURE)
    # The plugin runs with edge_clearance_zero = "zone_clearance" (0.254 mm, the crop's pours); without it the plan
    # differs and main's spikes do not appear.
    m = json.loads(FIXTURE.read_text())
    m["rules"]["edge_clearance"] = 254000
    FIXTURE.write_text(json.dumps(m, separators=(",", ":"), sort_keys=True))
