#!/usr/bin/env python3
"""Sample a process's threads: thread_sample.py <pid> <out.json> [interval_s]. Per interval: threads alive, threads in state R,
threads that used >=50% of a core (busy), total CPU cores used (sum of deltas), loadavg1. Writes max / p95 / mean."""
import json, os, sys, time
pid, out = int(sys.argv[1]), sys.argv[2]
dt = float(sys.argv[3]) if len(sys.argv) > 3 else 0.5
hz = os.sysconf("SC_CLK_TCK")
prev, rows = {}, []
def snap():
    d = {}
    try:
        for t in os.listdir(f"/proc/{pid}/task"):
            try:
                f = open(f"/proc/{pid}/task/{t}/stat").read()
            except OSError:
                continue
            r = f[f.rindex(")") + 2:].split()
            d[t] = (r[0], int(r[11]) + int(r[12]))
    except FileNotFoundError:
        return None
    return d
t0 = time.time()
while True:
    s = snap()
    if s is None:
        break
    now = time.time()
    if prev:
        el = now - prev_t
        deltas = [(c - prev[t][1]) / hz / el for t, (st, c) in s.items() if t in prev]
        rows.append({"t": round(now - t0, 1), "threads": len(s), "running": sum(1 for st, _ in s.values() if st == "R"),
                     "busy": sum(1 for x in deltas if x >= 0.5), "cores": round(sum(deltas), 2), "load1": float(open("/proc/loadavg").read().split()[0])})
    prev, prev_t = s, now
    time.sleep(dt)
def stat(k):
    v = sorted(r[k] for r in rows) or [0]
    return {"max": v[-1], "p95": v[int(0.95 * (len(v) - 1))], "mean": round(sum(v) / len(v), 2)}
json.dump({"samples": len(rows), **{k: stat(k) for k in ("threads", "running", "busy", "cores", "load1")}}, open(out, "w"), indent=1)
