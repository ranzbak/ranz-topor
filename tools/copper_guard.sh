#!/usr/bin/env bash
# One command to prove a refactor copper-identical: det seed-0 route of qm and esp at <base-rev> and <tip-rev>,
# copper hash compared. See copper_guard.py (usage there). Refuses to run when a TOPO_* variable is set.
set -u
bad=$(env | grep -E '^TOPO_' | cut -d= -f1 | tr '\n' ' ')
[ -z "$bad" ] || { echo "copper_guard: refusing to run, debug env set: $bad(a TOPO_* switch can change copper). Unset it." >&2; exit 2; }
exec python3 "$(dirname "$(readlink -f "$0")")/copper_guard.py" "$@"
