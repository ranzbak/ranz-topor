#!/usr/bin/env bash
# One command to prove a refactor copper-identical: det seed-0 route of qm and esp at <base-rev> and <tip-rev>,
# copper hash compared. See copper_guard.py (usage there). Refuses to run when a TOPO_* / TOPOR_* switch is set.
set -u
# TOPO_* and TOPOR_* switches can change copper; only the plumbing variables below are allowed.
bad=$(env | cut -d= -f1 | grep -E '^TOPOR?_' | grep -vxE 'TOPOR_(VENV|ENGINE_SITE|UNRELEASED_SETTINGS|KICAD_CACHE|WHEEL)' | tr '\n' ' ')
[ -z "$bad" ] || { echo "copper_guard: refusing to run, debug env set: $bad(a TOPO_* switch can change copper). Unset it." >&2; exit 2; }
exec python3 "$(dirname "$(readlink -f "$0")")/copper_guard.py" "$@"
