#!/usr/bin/env bash
# CB-1 book-bugs (bulk ccx43): det s0 (runs=1 rounds=1, cpu 2400, 4 threads), one hzq unit per board, at the synced
# rev: qm, esp, qm-bh26 (qmtech-minimig under BornHack-2026 rules). Base = the FF-2 runs (not re-run).
#   book_bugs_job.sh
set -u
OUT=${HZ_RUN_DIR:?}; TAG=${HZ_TAG:-cb1}
run() { TOPOR_UNRELEASED_SETTINGS=1 python -m harness.score_runs "$OUT/tip-$1" "$2" --only 0 --clock cpu --timeout 2400 --threads 4 \
  --set optimize.runs=1 --set optimize.rounds=1 --set output.report_dir=$OUT/tip-$1-rep > "$OUT/tip-$1.log" 2>&1 9>&-; echo "tip-$1 rc $?" >> "$OUT/rc.txt"; }
export -f run; export OUT
git rev-parse HEAD > $OUT/rev.txt 2>/dev/null || cat REV > $OUT/rev.txt 2>/dev/null
hzq run --threads 4 --name $TAG-bh26 --pin -- bash -c 'run bh26 scratch/boards/qmtech-bh26/qmtech-bh26.kicad_pcb' 9>&- &
hzq run --threads 4 --name $TAG-qm --pin -- bash -c 'run qm scratch/boards/qmtech-hand/qmtech-minimig.kicad_pcb' 9>&- &
hzq run --threads 4 --name $TAG-esp --pin -- bash -c 'run esp scratch/boards/esp-rust-board/4907cec7fec3/esp-rust-board.kicad_pcb' 9>&- &
wait
echo "all done" >> $OUT/rc.txt
