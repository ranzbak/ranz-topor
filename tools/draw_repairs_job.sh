#!/usr/bin/env bash
# FF-2 draw-repairs (bulk ccx43): one hzq unit per call, det s0 C1 (runs=1 rounds=1, cpu 2400, 4 threads) on
# qm-bh26 (qmtech-minimig under BornHack-2026 rules) at the synced rev. ARM names the out dir (base | tip).
#   draw_repairs_job.sh <arm>
set -u
OUT=${HZ_RUN_DIR:?}; ARM=${1:?arm}; TAG=${HZ_TAG:-ff2dr}
BH=scratch/boards/qmtech-bh26/qmtech-bh26.kicad_pcb
run() { TOPOR_UNRELEASED_SETTINGS=1 python -m harness.score_runs "$OUT/$ARM-bh26" "$BH" --only 0 --clock cpu --timeout 2400 --threads 4 \
  --set optimize.runs=1 --set optimize.rounds=1 --set output.report_dir=$OUT/$ARM-bh26-rep > "$OUT/$ARM-bh26.log" 2>&1 9>&-; echo "$ARM-bh26 rc $?" >> "$OUT/rc.txt"; }
export -f run; export OUT ARM BH
git rev-parse HEAD > $OUT/rev.txt 2>/dev/null || cat REV > $OUT/rev.txt 2>/dev/null
hzq run --threads 4 --name $TAG-$ARM --pin -- bash -c 'run' 9>&- &
wait
echo "all done" >> $OUT/rc.txt
