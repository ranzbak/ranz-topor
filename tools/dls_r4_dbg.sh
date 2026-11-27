#!/usr/bin/env bash
# draw-loss-shorts r4 RCA: qm det s0 C1 with TOPO_VIADBG=1; keep the HDMI5V (wire 1258) and HPD_C lines only.
set -u
OUT=$HZ_RUN_DIR
QM=scratch/boards/qmtech-hand/qmtech-minimig.kicad_pcb
TOPO_VIADBG=1 TOPOR_UNRELEASED_SETTINGS=1 tools/route_board.sh $QM $OUT/dbg/qmtech-minimig/s0 --clock cpu --timeout 2400 --set optimize.runs=1 --set optimize.rounds=1 --set capacity.compass_cut_check=true --no-png > $OUT/dbg.log 2>&1 9>&-
echo "dbg rc $?" >> $OUT/rc.txt
L=$(ls $OUT/dbg/qmtech-minimig/*.log $OUT/dbg.log 2>/dev/null)
grep -hE "wire 1258 |HPD|wire 136 " $L > $OUT/w1258.txt
grep -hnE "^VIAPICK" $L | head -2000 > $OUT/picks.txt
find $OUT/dbg -name "*.log" -size +20M -delete
echo "all done" >> $OUT/rc.txt
