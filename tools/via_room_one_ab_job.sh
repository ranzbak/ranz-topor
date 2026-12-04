#!/usr/bin/env bash
# TEMP (via-room-one S2 A/B): det s0 qm, esp, bh26 (qmtech PCB under BornHack-2026 rules) on the tip, 3 hzq units x 4 threads,
# no PNG, defaults (lead 2026-12-04: final tip only, no extra arms). Base = main 16361146 (qm, esp cached; bh26 local).
set -u
OUT=$HZ_RUN_DIR
cd "${TOPOR_TREE:-/root/topor}"
ARM=${1:-tip}
S="--set optimize.runs=1 --set optimize.rounds=1"
unit() { # name board
  TOPOR_UNRELEASED_SETTINGS=1 python -m harness.score_runs "$OUT/$ARM-$1" "$2" --only 0 --no-png --threads 4 $S --set output.report_dir=$OUT/$ARM-$1-rep > "$OUT/$ARM-$1.log" 2>&1
  echo "$ARM-$1 rc $?" >> "$OUT/rc.txt"
}
export -f unit; export OUT S ARM
git rev-parse HEAD > $OUT/rev.txt 2>/dev/null || cat REV > $OUT/rev.txt 2>/dev/null
hzq run --threads 4 --name vro-$ARM-qm -- bash -c 'unit qm scratch/boards/qmtech-hand/qmtech-minimig.kicad_pcb' 9>&- &
hzq run --threads 4 --name vro-$ARM-esp -- bash -c 'unit esp scratch/boards/esp-rust-board/4907cec7fec3/esp-rust-board.kicad_pcb' 9>&- &
hzq run --threads 4 --name vro-$ARM-bh26 -- bash -c 'unit bh26 scratch/boards/qmtech-bh26/qmtech-bh26.kicad_pcb' 9>&- &
wait
echo "all done" >> $OUT/rc.txt
