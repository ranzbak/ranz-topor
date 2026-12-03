#!/usr/bin/env bash
# draw-bound verification: bornhack det s0 (runs=1 rounds=1, timeout 600, 4 threads, peak RSS by GNU time)
# and qmtech det s0 the way the main baseline ran it (pe-jobs/arm.sh: score_runs, copper hash vs main).
set -u
R=$HZ_RUN_DIR; mkdir -p $R/qm
hzq run --threads 4 --name bh -- bash -c "RAYON_NUM_THREADS=4 TOPOR_REPORT_ROOT=$R/reports /usr/bin/time -v -o $R/bh-time.txt tools/route_board.sh bornhack2026 $R/bh --name bornhack --timeout 600 --no-png --set optimize.runs=1 --set optimize.rounds=1 > $R/bh.log 2>&1; echo bh rc \$? >> $R/rc.txt" &
hzq run --threads 4 --name qm -- bash -c "TOPOR_UNRELEASED_SETTINGS=1 python -m harness.score_runs $R/qm/qm scratch/boards/qmtech-hand/qmtech-minimig.kicad_pcb --only 0 --no-png --timeout 600 --threads 4 --set optimize.runs=1 --set optimize.rounds=1 --set capacity.compass_cut_check=true > $R/qm/qm.log 2>&1 9>&-; echo qm rc \$? >> $R/rc.txt" &
wait
echo "all done" >> $R/rc.txt
