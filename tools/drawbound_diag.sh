#!/usr/bin/env bash
# draw-bound diagnosis: bornhack det s0 (runs=1 rounds=1, timeout 600) with phase times (TOPO_TIMES),
# RSS and gdb stack samples of the router process after the TopoR loop; killed after the last sample.
set -u
R=$HZ_RUN_DIR; mkdir -p $R
command -v gdb >/dev/null || DEBIAN_FRONTEND=noninteractive apt-get install -y -q gdb > $R/apt.log 2>&1
cat > $R/unit.sh <<EOF
#!/usr/bin/env bash
export RAYON_NUM_THREADS=${THREADS:-8} TOPO_TIMES=1 TOPOR_REPORT_ROOT=$R/reports
/usr/bin/time -v -o $R/route-time.txt tools/route_board.sh bornhack2026 $R/bh --name bornhack --timeout 600 --set optimize.runs=1 --set optimize.rounds=1 > $R/bh.log 2>&1 &
T=\$!; S=\$(date +%s)
for t in \${SAMPLES:-600 900 1080 1260 1440 1620 1800 1980 2100}; do
  while kill -0 \$T 2>/dev/null && [ \$(( \$(date +%s) - S )) -lt \$t ]; do sleep 2; done
  kill -0 \$T 2>/dev/null || break
  P=\$(pgrep -P \$T | head -1)
  echo "t=\$t pid=\$P \$(grep VmRSS /proc/\$P/status)" >> $R/rss.txt
  gdb -p \$P -batch -ex "set pagination off" -ex "thread apply all bt 60" > $R/bt-\$t.txt 2>&1
done
kill -0 \$T 2>/dev/null && kill \$P
wait \$T; echo "rc \$?" >> $R/rc.txt
EOF
hzq run --threads ${THREADS:-8} --name bhdiag -- bash $R/unit.sh
echo "all done" >> $R/rc.txt
