#!/usr/bin/env bash
# octitight_job.sh: octi-tighten VM job, det seed 0 of qm and esp (the pe2 base arm's options), one hzq unit each
set -u
R=$HZ_RUN_DIR; mkdir -p $R; export TOPOR_UNRELEASED_SETTINGS=1
A="--only 0 --no-png --timeout 600 --threads 4 --set optimize.runs=1 --set optimize.rounds=1 --set capacity.compass_cut_check=true"
for x in qm:scratch/boards/qmtech-hand/qmtech-minimig.kicad_pcb esp:scratch/boards/esp-rust-board/4907cec7fec3/esp-rust-board.kicad_pcb; do
  n=${x%%:*}; p=${x#*:}
  ( hzq run --threads 4 --name $n -- xvfb-run -a -s "-screen 0 1280x1024x24" python -m harness.score_runs $R/$n $p $A > $R/$n.log 2>&1 9>&-; echo "$n rc $?" >> $R/rc.txt ) &
done
wait
echo "all done" >> $R/rc.txt
