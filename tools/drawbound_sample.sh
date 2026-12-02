#!/usr/bin/env bash
# draw-bound diagnosis, part 2: keep sampling the bornhack route of job dbd1 (RSS + gdb stacks every
# STEP s) past the first sampler's end; kill it at CAP s of its age. Writes to $HZ_RUN_DIR.
set -u
R=$HZ_RUN_DIR; mkdir -p $R
cat > $R/unit.sh <<EOF
#!/usr/bin/env bash
P=\$(pgrep -f "[r]oute_board.py bornhack2026 /root/runs/dbd1/bh" | head -1)
U=\$(pgrep -f "[b]ash /root/runs/dbd1/unit.sh" | head -1)
[ -n "\$U" ] && kill -9 \$U   # the first sampler (stopped by hand) would kill the route at 900 s
while [ -n "\$P" ] && kill -0 \$P 2>/dev/null; do
  a=\$(ps -o etimes= -p \$P | tr -d ' ')
  [ -z "\$a" ] && break
  echo "t=\$a \$(grep VmRSS /proc/\$P/status)" >> $R/rss.txt
  if [ \$a -ge \${CAP:-2100} ]; then kill \$P; break; fi
  gdb -p \$P -batch -ex "set pagination off" -ex "thread apply all bt 60" > $R/bt-\$a.txt 2>&1
  sleep \${STEP:-120}
done
sleep 10
cp /root/runs/dbd1/time.txt /root/runs/dbd1/bh.log $R/ 2>/dev/null
cp /root/runs/dbd1/reports/*/*/log.txt $R/ 2>/dev/null
echo "rc 0" >> $R/rc.txt
EOF
hzq run --threads 4 --name bhsample -- bash $R/unit.sh
echo "all done" >> $R/rc.txt
