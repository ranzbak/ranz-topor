# Account-wide topor.toml (branch account-config)

User 2026-12-08: one `topor.toml` per user account in `~/.config/kicad-topor`, one per project; the project file
overrides the account file.

## What

- Files: account = `${XDG_CONFIG_HOME:-~/.config}/kicad-topor/topor.toml`, project = `<project>/topor.toml`.
  Precedence per key: schema default < account < project. Table settings (`type = "table"`: `[factors] weight / scope /
  report`, `[nets] priority / pour_served`, `[optimize] error_weights`, `[diffpair] pairs`) merge per entry
  (`{**account, **project}`); `[layers]` roles (`F.Cu = "signal"`) merge per layer. Lists (`ignore_pads`,
  `allowed_drills_mm`) are values: the project list replaces the account list.
- `load_config(project_dir)` keeps its signature and return type. Internally one `_read_file(path, label)` does
  today's parse + validation per file; `load_config` applies account then project. `Config` gets one new field
  `sources: {"section.key": Path}` (only keys set by a file; layer roles are not tracked: they are not in the non-default list).
- Findings: the same validation for both files. Every per-file finding names its file (project: `topor.toml`,
  account: the full path, so the two can be told apart) and, where the key has an active line, `(line N)`
  (today some codes such as CFG_VALUE / CFG_UNKNOWN_KEY have no line; they get one). CFG_PINNED_OLD_DEFAULT and
  CFG_NOT_YET_AVAILABLE are computed on the MERGED value (an account pin hidden by a project line is not active, so
  no warning), with the line of the file the value came from.
- Account file is never auto-created. Decision: documented only (configuration.md + operate.md: "copy a project
  topor.toml there and keep the lines you want everywhere"). Reason: silent creation in ~/.config is what the user
  objected to for other tools; a commented copy adds nothing over the project file that is still auto-created.
  The project file stays auto-created (render_toml, CFG_CREATED) exactly as today.
- Writers edit the file the active key came from (`cfg.sources`, default = project file):
  - "Use the current default" (`apply_use_defaults` -> `comment_out_key`): the pinned/deprecated finding carries its
    file as `items[1]` (items[0] stays the key, so ui_wx is unchanged); every file that holds the chosen key's
    active line gets it commented out (a deprecated key set in both files: both lines).
  - Dialog "Save these options to topor.toml" (`update_config` of the overrides): the source file of each key.
  - Accepted findings PAD_OUTSIDE_BOARD / DRILL_OUTSIDE_FILTER (`nets.ignore_pads`, `vias.allowed_drills_mm`)
    and the MCP tool `set_factor`: always the PROJECT file (lead 2026-12-08: pad refs are board data; the merged
    list is written, so the account entries stay and the project wins).
  - Every writer goes through `config.comment_out_key` / `update_config`; `run.save_overrides` groups the dialog's
    keys by source file.
- Report / pre-flight: NON_DEFAULTS (pre-flight) and the report's "Non-default settings" name the file per key:
  `- run.timeout_s = 120 (account: /home/u/.config/kicad-topor/topor.toml)`; result.json gets
  `non_default_sources: {"run.timeout_s": "<path>"}`. Project keys say `(project)`.
- Hermetic: `TOPOR_NO_ACCOUNT_CONFIG=1` skips the account file. Set in `harness/__init__.py`
  (`os.environ.setdefault`; every harness entry point and tests/conftest.py import harness first, and the
  isolated KiCad env inherits it), and in CI's pytest step. Tests of this feature delete the var and use a temp
  `XDG_CONFIG_HOME` / `HOME` (monkeypatch); nothing reads or writes the real ~/.config.

## Why / literature
Config layering (system < user < project) is the XDG Base Directory spec's model (`$XDG_CONFIG_HOME`, default
`~/.config`); no routing literature applies. Engine untouched, copper unchanged.

## Invariants
- No account file (or opt-out set) = today's behaviour bit for bit (same Config, same findings text for the project
  file except the added `(line N)` on codes that had none).
- A key's value comes from the highest-precedence file that sets it validly; an invalid value in the project file
  falls back to the account value (not the default) - the warning says "the account value is used" then.
- A writer never edits a file that does not hold the key's active line (except a SET into the project file).

## Tests (tests/plugin/test_account_config.py, temp XDG_CONFIG_HOME)
no account file = today; account-only key applies; project overrides per key and per table entry (factors.weight,
layers roles); account file errors named with its path + line; comment_out / update writes the source file;
`TOPOR_NO_ACCOUNT_CONFIG=1` ignores the account file; report/pre-flight text names the file. Targeted pytest only:
test_config, test_toml_defaults, test_layers, test_run_flow (writer paths), test_preflight, the new file.
