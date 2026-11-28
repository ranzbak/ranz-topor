#!/usr/bin/env bash
# draw-loss-shorts r3 (bulk, ccx43): rel = clippy + every release test binary once (rule 14c: E's price and the
# drawing's via search change default behaviour); mut-e / mut-d = tools/dls_r3_mut.py; crops = det s0 C1 tip esp + qm
# and tools/dls_crop.py crops of the r3 RCA spots.
set -u
OUT=$HZ_RUN_DIR; TAG=${HZ_TAG:-dlsr3}
C1="--set optimize.runs=1 --set optimize.rounds=1 --set capacity.compass_cut_check=true"
QM=scratch/boards/qmtech-hand/qmtech-minimig.kicad_pcb; ESP=scratch/boards/esp-rust-board/4907cec7fec3/esp-rust-board.kicad_pcb
unit() { local a=$1 n=$2 p=$3; shift 3; TOPOR_UNRELEASED_SETTINGS=1 python -m harness.score_runs "$OUT/$a-$n" "$p" --only 0 --no-png --threads ${TH:-4} "$@" > "$OUT/$a-$n.log" 2>&1 9>&-; echo "$a-$n rc $?" >> "$OUT/rc.txt"; }
rel() {
  rustup component add clippy > /dev/null 2>&1
  (cd engine; CARGO_BUILD_JOBS=4 cargo clippy --release --all-targets > $OUT/clippy.log 2>&1 9>&-; echo "clippy rc $?" >> $OUT/rc.txt)
  (cd engine; RUST_TEST_THREADS=4 cargo test --release --no-fail-fast > $OUT/rel.log 2>&1 9>&-; echo "rel rc $?" >> $OUT/rc.txt)
  (CI=1 python -m pytest -q tests/plugin/test_config.py tests/plugin/test_config_docs.py tests/test_model_export.py tests/test_engine_surface.py tests/test_docs_links.py > $OUT/pytest.log 2>&1 9>&-; echo "pytest rc $?" >> $OUT/rc.txt)
  (cd plugin; PYTHONPATH=. python -m topor.docs_gen --check > $OUT/docs_gen.log 2>&1 9>&-; echo "docs_gen rc $?" >> $OUT/rc.txt)
}
mut() { python3 tools/dls_r3_mut.py $OUT/mut $1 > $OUT/mut-$1.log 2>&1 9>&-; echo "mut-$1 rc $?" >> $OUT/rc.txt; }
crops() {
  unit tip esp $ESP $C1 & unit tip qm $QM $C1 & wait
  mkdir -p $OUT/png
  python - "$OUT" > $OUT/png/specs.log 2>&1 <<'PY'
import glob, json, sys
out = sys.argv[1]
def run(b, key):
    pcb = sorted(glob.glob(f"{out}/tip-{key}/{b}/s0/work/*/routed/*.kicad_pcb"))[-1]
    plan = sorted(glob.glob(f"{out}/tip-{key}/{b}/s0/reports/*/*/plan.json.gz"))[-1]
    return pcb, plan
spots = [
  ("qm", "qmtech-minimig", "qm-ddcsda-c22", [124.0, 72.5, 128.5, 76.5], ["ADV_DDCSDA", "ADV_DDCSCL", "GND", "ADV_SCL"], [[126.708, 74.757]], "qm ADV_DDCSDA x C22.1: two vias planned into a one-via pocket (plan side)"),
  ("qm", "qmtech-minimig", "qm-swosd-vin5v", [99.0, 109.0, 109.0, 117.5], ["SW_OSD", "VIN5V"], [[101.242, 111.224]], "qm SW_OSD x VIN5V (r2 short; r3: gone)"),
  ("qm", "qmtech-minimig", "qm-sda-lrclk", [149.5, 66.5, 154.5, 70.5], ["ADV_SDA", "MAX_LRCLK"], [[151.602, 68.392]], "qm ADV_SDA x MAX_LRCLK (from D; ADV_SDA via search pick in planned room, first traversal)"),
  ("qm", "qmtech-minimig", "qm-hpd-hdmi5v", [136.5, 53.5, 141.0, 59.0], ["ADV_HPD_C", "/HDMI transmitter/HDMI5V"], [[139.368, 57.399]], "qm HDMI5V via reach over HPD_C (class test, reach unpriced)"),
  ("qm", "qmtech-minimig", "qm-pvss", [150.5, 60.5, 154.5, 66.0], ["Net-(U7-PVSS)"], [], "qm Net-(U7-PVSS) U7.20-U7.22 (plan homotopy, taut/straight 2.0)"),
  ("esp", "esp-rust-board", "esp-usb-d7", [147.5, 115.8, 151.5, 120.2], ["USB_D+", "USB_D-", "Net-(D6-Pad2)", "GND"], [[149.53, 118.73], [150.03, 117.6]], "esp USB_D+ vs D7.2 corner (pair split, diffpair.rs: parked)"),
]
for key, b, name, view, focus, rings, title in spots:
    pcb, plan = run(b, key)
    spec = {"pcb": pcb, "plan": plan, "out": f"{out}/png/{name}.png", "view": view, "focus": focus, "rings": rings, "title": title, "note": "draw-loss-shorts r3 tip, det s0"}
    p = f"{out}/png/{name}.json"
    json.dump(spec, open(p, "w"))
    print(p)
PY
  for s in $OUT/png/*.json; do python tools/dls_crop.py $s >> $OUT/png/crop.log 2>&1 9>&-; done
  echo "crops rc $? $(ls $OUT/png/*.png 2>/dev/null | wc -l) png" >> $OUT/rc.txt
}
export -f unit rel mut crops; export OUT C1 QM ESP
git rev-parse HEAD > $OUT/rev.txt 2>/dev/null || cat REV > $OUT/rev.txt 2>/dev/null
hzq run --threads 4 --name $TAG-rel --pin -- bash -c 'rel' 9>&- &
sleep 3
hzq run --threads 4 --name $TAG-crops --pin -- bash -c 'crops' 9>&- &
sleep 3
hzq run --threads 4 --name $TAG-mute --pin -- bash -c 'mut e' 9>&- &
sleep 3
hzq run --threads 4 --name $TAG-mutd --pin -- bash -c 'mut d' 9>&- &
wait
echo "all done" >> $OUT/rc.txt
