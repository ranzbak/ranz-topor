"""PY-16: a collection error is a skip only when the test file's own import of wx / pcbnew failed (tests/conftest.py)."""
import importlib.util
from pathlib import Path

_spec = importlib.util.spec_from_file_location("_root_conftest", Path(__file__).with_name("conftest.py"))
_conftest = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_conftest)
own_optional_import = _conftest.own_optional_import

HEAD = ("ImportError while importing test module '/r/tests/test_x.py'.\nTraceback:\n"
        "/usr/lib/python3.12/importlib/__init__.py:90: in import_module\n    return _bootstrap._gcd_import(name)\n"
        "tests/test_x.py:3: in <module>\n")


def test_own_import_of_an_optional_module_is_a_skip():
    text = HEAD + "    import wx\nE   ModuleNotFoundError: No module named 'wx'"
    assert own_optional_import(text, Path("/r/tests/test_x.py"), Path("/r")) == "wxPython is not installed"
    text = HEAD + "    import pcbnew\nE   ModuleNotFoundError: No module named 'pcbnew'"
    assert "pcbnew" in own_optional_import(text, Path("/r/tests/test_x.py"), Path("/r"))


def test_a_project_module_importing_it_or_another_missing_module_stays_an_error():
    deep = HEAD + "    from topor import run\nplugin/topor/run.py:5: in <module>\n    import wx\nE   ModuleNotFoundError: No module named 'wx'"
    assert own_optional_import(deep, Path("/r/tests/test_x.py"), Path("/r")) is None
    other = HEAD + "    import shapely\nE   ModuleNotFoundError: No module named 'shapely'"
    assert own_optional_import(other, Path("/r/tests/test_x.py"), Path("/r")) is None
