//! Debug switches (code health OP-3): every environment variable the engine reads, in one table,
//! read once per process (the first [`on`] / [`val`]; [`reread`] reads them again, for tests
//! that toggle one at run time). docs/dev/debug.md lists them (a test keeps the two in step).
//! A switch of kind [`Kind::Changes`] or [`Kind::Sched`] that is set adds a warning line and an
//! entry in `RouteResult::debug_switches` (result.json `debug_switches`), so a run with a
//! leftover switch never passes for a default run. Nothing here changes the routing by itself.

use std::sync::RwLock;

/// What a set switch does to a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Prints to stderr, writes a dump file or adds a report member; the copper is the same
    /// (some add checks or measurements that cost time).
    Print,
    /// Changes what the engine does (its result can differ from a default run).
    Changes,
    /// Changes only the scheduling of parallel work (the copper is the same by contract; the
    /// timing is not).
    Sched,
}

/// One switch: its environment variable, kind and what it does (docs/dev/debug.md).
pub struct Switch {
    pub name: &'static str,
    pub kind: Kind,
    pub what: &'static str,
}

const fn s(name: &'static str, kind: Kind, what: &'static str) -> Switch {
    Switch { name, kind, what }
}

use Kind::{Changes, Print, Sched};

/// Every switch the engine reads. A call site names its variable as a literal (`on("TOPO_X")`):
/// the test `every_switch_read_is_in_the_table` keeps the call sites and this table in step.
pub const SWITCHES: &[Switch] = &[
    s("TOPOR_CDT_NODING", Changes, "`always`: every board takes the noded CDT path; `never`: the noded path is skipped (the behaviour before robust-cdt), so a degenerate board fails fast"),
    s("TOPO_CREW_SPIN", Sched, "a number: how often a parallel lane spins before it sleeps on the condvar (0 = at once)"),
    s("TOPO_PROF", Print, "adds the `profile` member (the run's counters, topo/prof.rs) to the result JSON"),
    s("P2_PROF", Print, "prints the initial routing's (P2) time per step"),
    s("R0_DEBUG", Print, "prints the R0 witness's crossings that are neither near nor touching"),
    s("TOPO_A3DBG", Print, "prints the ERBS realisation's A3 band decisions"),
    s("TOPO_ABSORBDBG", Print, "prints the draw-absorb decisions (pad ends, joint check, forced runs)"),
    s("TOPO_BANDDBG", Print, "prints a drawn run's crossings of P2 bands"),
    s("TOPO_D0DBG", Print, "prints the D0 drawing witness per wire"),
    s("TOPO_D1DBG", Print, "prints the D1 drawing witness"),
    s("TOPO_DEBUG", Print, "prints the exact fixes (local path, exact_fix_wp) and the forced draw"),
    s("TOPO_DIAG", Print, "a file path: writes the drawing diagnosis of the picked variant there"),
    s("TOPO_DIAG_DEEP", Print, "prints a deeper diagnosis of failed runs (runs one extra exact fix each: costs time)"),
    s("TOPO_DPDBG", Print, "prints the differential-pair decisions"),
    s("TOPO_DUMP", Print, "a file path: writes the planned topology and drawn runs there (section 'The plan of the drawn row')"),
    s("TOPO_ERBS_DEBUG", Print, "prints the ERBS decisions of the drawing per run"),
    s("TOPO_ERBS_DUMP", Print, "a folder: writes the ERBS bands (erbs-<layer>.json) and realisations (realise-L<n>.json) there (harness/erbs_accept.py)"),
    s("TOPO_ERBS_SLEEVE", Print, "prints the ERBS sleeves; `bad`: also re-runs a stretch much longer than its band for the print (costs time)"),
    s("TOPO_ERBS_TIME", Print, "prints the ERBS timings"),
    s("TOPO_EXITDBG", Print, "prints the pad-exit decisions of the board build"),
    s("TOPO_FORCEDBG", Print, "prints the forced (never drop) drawing's candidates"),
    s("TOPO_FORCED_CHECK", Print, "prices every forced candidate and prints it (costs time)"),
    s("TOPO_FREEDBG", Print, "prints the free-angle fallbacks of the octilinear drawing"),
    s("TOPO_FUSEDBG", Print, "prints the branch fuse and the pour stitching decisions"),
    s("TOPO_JREL", Print, "prints the junction relocation"),
    s("TOPO_KEPTDBG", Print, "prints the kept (existing) copper the board build takes over"),
    s("TOPO_LANEDBG", Print, "prints the lane walls of the octilinear DP"),
    s("TOPO_LOCALCHECK", Print, "checks the TopoR loop's local judge against a full one and counts the faults in the loop line (costs time)"),
    s("TOPO_LOOPDBG", Print, "prints the TopoR loop per cycle (engine/tests/loopdbg_copper.rs: the copper stays the same)"),
    s("TOPO_NECKDBG", Print, "prints the neck decisions (exit test, refit, neck zones)"),
    s("TOPO_OCTIDBG", Print, "prints the octilinear drawing per run"),
    s("TOPO_OCTINODES", Print, "wire ids `<w>[,<w>...]`: dumps the octilinear DP's nodes, chain and gates of these wires"),
    s("TOPO_OCTIPROBE", Print, "prints probes of the octilinear DP"),
    s("TOPO_OCTIWHYF", Print, "prints why the octilinear DP failed"),
    s("TOPO_PADSNAPDBG", Print, "prints the tidy's pad snaps"),
    s("TOPO_PAIRVIADBG", Print, "prints the via-pair decisions of the drawing"),
    s("TOPO_PATDBG", Print, "prints the TopoR loop's pattern moves"),
    s("TOPO_PLANDUMP", Print, "a file path: writes the plan handed to the drawing there (section 'The plan of the drawn row')"),
    s("TOPO_POOL_PROBE", Print, "prints the thread-pool sizes the route's parallel units ran on"),
    s("TOPO_POURDUMP", Print, "a file path: writes the pour stitching's areas there"),
    s("TOPO_RADII", Print, "computes and prints the ERBS radii per layer (costs time)"),
    s("TOPO_REDUCEDBG", Print, "prints octilinear calls over 0.5 s"),
    s("TOPO_REFINE_TRACE", Print, "a folder: writes the layer refinement's trace there (topo/rtrace.rs)"),
    s("TOPO_RUNPROV", Print, "prints the provenance of each drawn run"),
    s("TOPO_STRDBG", Print, "prints the straightening"),
    s("TOPO_T3DBG", Print, "prints the T3 terminal decisions"),
    s("TOPO_TAUTDBG", Print, "wire ids `<w>[,<w>...]`: prints the taut paths of these wires"),
    s("TOPO_TEEDBG", Print, "prints the tee (junction) layer decisions"),
    s("TOPO_TEST_DUMP", Print, "a folder: tests of topo/radii.rs write their pictures there"),
    s("TOPO_TIMES", Print, "prints timings of the route's steps"),
    s("TOPO_TIPDBG", Print, "prints the pad-tip anchors"),
    s("TOPO_TREEDBG", Print, "prints the net-tree decisions"),
    s("TOPO_UNLDBG", Print, "prints the unlayerable crossings of the layer assignment"),
    s("TOPO_VIACHECK", Print, "checks the via intervals of the layer refinement and counts the faults (costs time)"),
    s("TOPO_VIADBG", Print, "prints the via-site search (also computes the via reach where its price is 0: costs time)"),
    s("TOPO_VIAFINAL", Print, "prints the final via placement"),
    s("TOPO_VIAPLANDBG", Print, "prints the planned-room price of each via site"),
    s("TOPO_VIAREJAT", Print, "points `x,y;x,y` (KiCad mm), with TOPO_VIADBG: every test of the via sites within 0.06 mm of them"),
    s("TOPO_VIAREL", Print, "prints the via relocation"),
    s("TOPO_VIASIDE", Print, "with TOPO_VIADBG: prints the side test of the planned via site"),
    s("TOPO_XRDBG", Print, "prints the crossing-rules passes"),
];

type Snap = &'static [Option<String>];
static SNAP: RwLock<Option<Snap>> = RwLock::new(None);

fn load() -> Snap {
    let v: Vec<Option<String>> = SWITCHES.iter().map(|s| std::env::var_os(s.name).map(|v| v.to_string_lossy().into_owned())).collect();
    Box::leak(v.into_boxed_slice())
}

fn snap() -> Snap {
    if let Some(s) = *SNAP.read().unwrap_or_else(|e| e.into_inner()) {
        return s;
    }
    SNAP.write().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(load)
}

/// Read the environment again (a test that sets or removes a switch at run time; each call keeps
/// the old values alive, a few bytes).
pub fn reread() {
    *SNAP.write().unwrap_or_else(|e| e.into_inner()) = Some(load());
}

fn index(name: &str) -> usize {
    SWITCHES.iter().position(|s| s.name == name).unwrap_or_else(|| panic!("debug switch {name} is not in dbg::SWITCHES"))
}

/// The value of switch `name` (any string, also empty), `None` when it is not set. O(switches).
pub fn val(name: &str) -> Option<&'static str> {
    snap()[index(name)].as_deref()
}

/// Whether switch `name` is set (to anything). O(switches).
pub fn on(name: &str) -> bool {
    val(name).is_some()
}

/// The switches that are set and change the run or its scheduling, with their values.
pub fn set_switches() -> Vec<(&'static Switch, &'static str)> {
    SWITCHES.iter().zip(snap()).filter(|(s, _)| s.kind != Print).filter_map(|(s, v)| v.as_deref().map(|v| (s, v))).collect()
}

/// One warning line per set switch of [`set_switches`].
pub fn warnings() -> Vec<String> {
    set_switches().into_iter().map(|(s, v)| line(s, v)).collect()
}

fn line(s: &Switch, v: &str) -> String {
    let does = if s.kind == Changes { "changes the routing" } else { "changes the scheduling (the copper stays the same by contract)" };
    format!("debug switch {}={v} is set: it {does}, this is no default run ({}; docs/dev/debug.md)", s.name, s.what)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every literal name a call site reads (`on("..")` / `val("..")` in engine/src) is in the
    /// table, no switch in the table is unread, no other file reads the environment, and
    /// docs/dev/debug.md names every switch.
    #[test]
    fn every_switch_read_is_in_the_table() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![root.clone()];
        let mut read: std::collections::BTreeSet<String> = Default::default();
        let mut raw: Vec<String> = Vec::new();
        while let Some(p) = files.pop() {
            if p.is_dir() {
                files.extend(std::fs::read_dir(&p).unwrap().map(|e| e.unwrap().path()));
                continue;
            }
            if p.extension().is_none_or(|x| x != "rs") || p.ends_with("dbg.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&p).unwrap();
            if text.contains("env::var") {
                raw.push(p.display().to_string());
            }
            for pat in ["dbg::on(\"", "dbg::val(\""] {
                for part in text.split(pat).skip(1) {
                    read.insert(part.split('"').next().unwrap().to_string());
                }
            }
        }
        assert!(raw.is_empty(), "environment read outside dbg.rs: {raw:?}");
        let table: std::collections::BTreeSet<String> = SWITCHES.iter().map(|s| s.name.to_string()).collect();
        assert_eq!(table.len(), SWITCHES.len(), "a switch is listed twice");
        let missing: Vec<_> = read.difference(&table).collect();
        let unread: Vec<_> = table.difference(&read).collect();
        assert!(missing.is_empty() && unread.is_empty(), "read but not in the table: {missing:?}; in the table but never read: {unread:?}");
        let doc = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/dev/debug.md")).unwrap();
        let kind = |k: Kind| match k {
            Changes => "changes the run",
            Sched => "scheduling only",
            Print => "print / dump",
        };
        let row = |s: &Switch| format!("| `{}` | {} | {} |", s.name, kind(s.kind), s.what);
        let undoc: Vec<_> = SWITCHES.iter().filter(|s| !doc.lines().any(|l| l == row(s))).map(row).collect();
        assert!(undoc.is_empty(), "rows missing or out of step in docs/dev/debug.md: {undoc:#?}");
    }

    /// The warning line of each kind that warns (rule 13: every value the text can take).
    #[test]
    fn the_warning_line_names_the_switch_its_value_and_kind() {
        let by = |n: &str| SWITCHES.iter().find(|s| s.name == n).unwrap();
        assert!(line(by("TOPOR_CDT_NODING"), "never").starts_with("debug switch TOPOR_CDT_NODING=never is set: it changes the routing, this is no default run (`always`: "));
        assert!(line(by("TOPO_CREW_SPIN"), "0").starts_with("debug switch TOPO_CREW_SPIN=0 is set: it changes the scheduling (the copper stays the same by contract), this is no default run (a number: "));
        assert!(line(by("TOPO_CREW_SPIN"), "").ends_with("; docs/dev/debug.md)"));
    }

    #[test]
    #[should_panic(expected = "is not in dbg::SWITCHES")]
    fn an_unknown_switch_is_loud() {
        on("TOPO_NO_SUCH_SWITCH");
    }
}
