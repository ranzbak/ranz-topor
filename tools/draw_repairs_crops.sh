#!/usr/bin/env bash
# FF-2 draw-repairs crops (bulk ccx43, one hzq unit): tools/dls_crop.py per spec in /root/ff2dr-in/specs (base and tip
# arm of each spot: plan | drawn), then base above tip in one PNG per spot. Inputs uploaded to /root/ff2dr-in.
set -u
OUT=${HZ_RUN_DIR:?}; TAG=${HZ_TAG:-ff2drc}
crops() {
  for s in /root/ff2dr-in/specs/*.json; do
    sed "s|OUT/|$OUT/|" $s > $OUT/$(basename $s)
    python tools/dls_crop.py $OUT/$(basename $s) >> $OUT/crops.log 2>&1 9>&-; echo "$(basename $s .json) rc $?" >> $OUT/rc.txt
  done
  python - "$OUT" <<'PY' >> $OUT/crops.log 2>&1
import glob, os, sys
from PIL import Image
o = sys.argv[1]
for b in sorted(glob.glob(f"{o}/*-base.png")):
    t = b[:-9] + "-tip.png"
    if not os.path.exists(t): continue
    A, B = Image.open(b), Image.open(t)
    m = Image.new("RGB", (max(A.width, B.width), A.height + B.height), "white")
    m.paste(A, (0, 0)); m.paste(B, (0, A.height)); m.save(b[:-9] + ".png")
PY
  echo "montage rc $?" >> $OUT/rc.txt
}
export -f crops; export OUT
hzq run --threads 2 --name $TAG --pin -- bash -c 'crops' 9>&- &
wait
echo "all done" >> $OUT/rc.txt
