#!/usr/bin/env bash
# draw-bound: bornhack det s0 with run.drawing_grace_s = -1 (no bound): the straightening runs to its end with the
# leak fix; peak RSS by GNU time (the old build grew ~1 GB/min there to 19+ GB).
set -u
R=$HZ_RUN_DIR; mkdir -p $R
hzq run --threads 8 --name bhnb -- bash -c "RAYON_NUM_THREADS=8 TOPOR_REPORT_ROOT=$R/reports /usr/bin/time -v -o $R/bh-time.txt tools/route_board.sh bornhack2026 $R/bh --name bornhack --timeout 600 --no-png --set optimize.runs=1 --set optimize.rounds=1 --set run.drawing_grace_s=-1 > $R/bh.log 2>&1; echo bh rc \$? >> $R/rc.txt"
echo "all done" >> $R/rc.txt
