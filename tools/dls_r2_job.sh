#!/usr/bin/env bash
# draw-loss-shorts r2 (bulk, ccx43): rel = clippy + every release test binary once (rule 14c: round 1 flipped
# four defaults); crops = det s0 C1 tip esp + qm, then tools/dls_crop.py plan|drawn crops of the RCA spots.
set -u
OUT=$HZ_RUN_DIR; TAG=${HZ_TAG:-dlsr2}
C1="--set optimize.runs=1 --set optimize.rounds=1 --set capacity.compass_cut_check=true"
QM=scratch/boards/qmtech-hand/qmtech-minimig.kicad_pcb; ESP=scratch/boards/esp-rust-board/4907cec7fec3/esp-rust-board.kicad_pcb
unit() { local a=$1 n=$2 p=$3; shift 3; TOPOR_UNRELEASED_SETTINGS=1 python -m harness.score_runs "$OUT/$a-$n" "$p" --only 0 --no-png --threads ${TH:-4} "$@" > "$OUT/$a-$n.log" 2>&1 9>&-; echo "$a-$n rc $?" >> "$OUT/rc.txt"; }
rel() {
  rustup component add clippy > /dev/null 2>&1
  (cd engine; CARGO_BUILD_JOBS=4 cargo clippy --release --all-targets > $OUT/clippy.log 2>&1 9>&-; echo "clippy rc $?" >> $OUT/rc.txt)
  (cd engine; RUST_TEST_THREADS=4 cargo test --release --no-fail-fast > $OUT/rel.log 2>&1 9>&-; echo "rel rc $?" >> $OUT/rc.txt)
}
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
  ("esp", "esp-rust-board", "esp-io8-usb", [154.8, 109.0, 159.0, 115.5], ["IO8_SCL", "USB_D+", "USB_D-"], [[156.77, 111.53]], "esp IO8_SCL x USB_D+/- (r1 short): pair west of IO8_SCL's via after the centre-side fix"),
  ("esp", "esp-rust-board", "esp-usb-d7", [147.5, 115.8, 151.5, 120.2], ["USB_D+", "USB_D-", "Net-(D6-Pad2)", "GND"], [[149.53, 118.73], [150.03, 117.6]], "esp USB_D+ vs D7.2 (GND) corner and D6-Pad2 neck: pair split cuts the corner (B, not E)"),
  ("esp", "esp-rust-board", "esp-3v3-io10-d9", [145.0, 95.5, 152.5, 100.0], ["+3V3", "IO7", "IO10_SDA"], [[151.15, 97.23], [149.37, 97.41]], "esp +3V3 / IO7 / IO10_SDA / D9 (site-related, VIA-SITE-TRUTH)"),
  ("esp", "esp-rust-board", "esp-io9", [150.0, 98.5, 155.0, 104.0], ["IO9_BOOT", "+3V3"], [], "esp IO9_BOOT vs the +3V3 via (target: clean)"),
  ("qm", "qmtech-minimig", "qm-sdclk", [88.5, 129.5, 95.5, 137.0], ["FPGA_SD_CLK", "FPGA_SD_DATA0", "FPGA_SD_DATA1"], [], "qm FPGA_SD_CLK J5.5: the plan's own loop round J5.7/J5.6 (taut 38.32 mm), realised once E moved DATA0's via"),
  ("qm", "qmtech-minimig", "qm-pvss", [150.5, 60.5, 154.5, 66.0], ["Net-(U7-PVSS)"], [], "qm Net-(U7-PVSS) U7.20-U7.22: the plan's homotopy (taut 3.52 mm), legal; main cut between the pins (2 items)"),
  ("qm", "qmtech-minimig", "qm-sda-lrclk", [149.5, 66.5, 154.5, 70.5], ["ADV_SDA", "MAX_LRCLK"], [[152.012, 68.397]], "qm ADV_SDA via on MAX_LRCLK (new short)"),
  ("qm", "qmtech-minimig", "qm-ddcsda-c22", [124.0, 72.5, 128.5, 76.5], ["ADV_DDCSDA", "GND", "ADV_SCL"], [[126.708, 74.757], [125.335, 73.424]], "qm ADV_DDCSDA forced via on C22.1 (new short)"),
  ("qm", "qmtech-minimig", "qm-sdram", [164.5, 67.5, 170.0, 73.0], ["SDRAM_A1", "SDRAM_A2", "SDRAM_A3"], [[167.85, 69.35], [166.32, 71.03]], "qm SDRAM_A1/A2/A3 crossings (new)"),
  ("qm", "qmtech-minimig", "qm-swosd-vin5v", [99.0, 109.0, 103.5, 113.5], ["SW_OSD", "VIN5V"], [[101.242, 111.224]], "qm SW_OSD x VIN5V (new short)"),
  ("qm", "qmtech-minimig", "qm-vbat", [155.0, 43.0, 161.0, 49.0], ["/rtc-spi/vbat", "VIN5V"], [], "qm /rtc-spi/vbat (target: clean)"),
]
for key, b, name, view, focus, rings, title in spots:
    pcb, plan = run(b, key)
    spec = {"pcb": pcb, "plan": plan, "out": f"{out}/png/{name}.png", "view": view, "focus": focus, "rings": rings, "title": title, "note": "draw-loss-shorts r2 tip, det s0"}
    p = f"{out}/png/{name}.json"
    json.dump(spec, open(p, "w"))
    print(p)
PY
  for s in $OUT/png/*.json; do python tools/dls_crop.py $s >> $OUT/png/crop.log 2>&1 9>&-; done
  echo "crops rc $? $(ls $OUT/png/*.png 2>/dev/null | wc -l) png" >> $OUT/rc.txt
}
export -f unit rel crops; export OUT C1 QM ESP
git rev-parse HEAD > $OUT/rev.txt 2>/dev/null || cat REV > $OUT/rev.txt 2>/dev/null
hzq run --threads 4 --name $TAG-rel --pin -- bash -c 'rel' 9>&- &
sleep 3
hzq run --threads 4 --name $TAG-crops --pin -- bash -c 'crops' 9>&- &
wait
echo "all done" >> $OUT/rc.txt
