"""Length units of the Python side, one place (code-health B2): the engine, the model and KiCad's IPC API count in
integer nm; topor.toml, report texts and kicad-cli's DRC JSON in mm. ``mm_to_nm`` rounds to the nearest nm, so a
position read from a DRC report compares exactly with the same position read elsewhere. O(1)."""

MM = 1_000_000  # nm per mm
#: nm per unit of the unit words KiCad writes (DRC text, .kicad_dru, grid sizes); parsers add their own extras
UNIT_NM = {"mm": MM, "um": 1_000, "µm": 1_000, "mil": 25_400, "mils": 25_400, "in": 25_400_000, "inch": 25_400_000}


def mm_to_nm(mm) -> int:
    return int(round(float(mm) * MM))
