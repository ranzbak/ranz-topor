"""PY-6: the two BoardModel builders, plugin/topor/model_ipc.py (kipy, the plugin) and harness/model.py (pcbnew, the
harness), write the same top-level keys. Read from their source, so it runs in CI without KiCad; the values are
compared live by tests/plugin/test_ipc_parity.py (needs a running KiCad)."""
import ast
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def _model_keys(path: Path, func: str) -> list:
    """The keys of the ``model = {...}`` literal in `func` of `path`, in source order."""
    tree = ast.parse(path.read_text())
    fn = next(n for n in ast.walk(tree) if isinstance(n, ast.FunctionDef) and n.name == func)
    lit = next(n.value for n in ast.walk(fn) if isinstance(n, ast.Assign) and isinstance(n.value, ast.Dict)
               and any(isinstance(t, ast.Name) and t.id == "model" for t in n.targets))
    return [k.value for k in lit.keys]


def test_both_model_builders_write_the_same_keys():
    ipc = _model_keys(ROOT / "plugin/topor/model_ipc.py", "export_model_ipc")
    swig = _model_keys(ROOT / "harness/model.py", "export_model")
    assert sorted(ipc) == sorted(swig), (set(ipc) ^ set(swig))
    assert len(ipc) == len(set(ipc)) and {"units", "pads", "rules", "mask_openings"} <= set(ipc)
