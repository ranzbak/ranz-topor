"""topor test / measurement harness. Importing it isolates KiCad from the user's config before anything imports
pcbnew: the process's KiCad location variables and every kicad-cli the toporlib runner starts (harness/kicad_env.py).
Entry points (route_board, strip, bench, score_runs, gui_e2e, ...) import harness first by their package path."""
import os as _os

from harness import kicad_env as _kicad_env

_kicad_env.install()
# account-config: never read the user's ~/.config/kicad-topor/topor.toml in harness runs, tests or their KiCad children
_os.environ.setdefault("TOPOR_NO_ACCOUNT_CONFIG", "1")
