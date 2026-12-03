#!/usr/bin/env bash
# draw-bound: bornhack det s0 with run.drawing_grace_s = -1 (no bound): the straightening runs with the leak fix;
# peak RSS by GNU time + an RSS sample every 60 s (the old build grew ~1.2 GB/min there to 19+ GB); cut at 2400 s.
set -u
R=$HZ_RUN_DIR; mkdir -p $R
cat > $R/unit.sh <<EOS
#!/usr/bin/env bash
RAYON_NUM_THREADS=8 TOPOR_REPORT_ROOT=$R/reports /usr/bin/time -v -o $R/bh-time.txt timeout 2400 tools/route_board.sh bornhack2026 $R/bh --name bornhack --timeout 600 --no-png --set optimize.runs=1 --set optimize.rounds=1 --set run.drawing_grace_s=-1 > $R/bh.log 2>&1 &
T=\$!
while kill -0 \$T 2>/dev/null; do P=\$(pgrep -f "^/root/venv.*route_board.py bornhack2026 $R/bh" | head -1); [ -n "\$P" ] && echo "\$(date +%s) \$(grep VmRSS /proc/\$P/status)" >> $R/rss.txt; sleep 60; done
wait \$T; echo "bh rc \$?" >> $R/rc.txt
EOS
hzq run --threads 8 --name bhnb -- bash $R/unit.sh
echo "all done" >> $R/rc.txt
