//! Social-factor plug-in structure (plan "Social factors" and item G): the price of what a route
//! does, as small independent factors summed per move.
//!
//! * An [`Event`] is something a candidate move *does* (a length of copper, a via, a crossing, a
//!   necked stretch, a violated ignored rule), with typed fields. Events are derived from a
//!   [`Move`] and the read-only [`State`] by [`events`].
//! * A [`Factor`] prices events: [`Factor::amount`] says how many of its units an event is (0 for
//!   events it does not price); the cost of a factor is `weight x amount`, in mm of copper. One
//!   file per factor in this directory; [`Registry::standard`] lists them.
//! * A [`Registry`] holds the factors with their weight, scope and report level, resolved from
//!   `topor.toml [factors]` through the engine options ([`FactorConfig`]): `weight` (mm per unit,
//!   default in the factor file), `scope` (`"all"` or `"tier:N"`), `report` (`"off"`, `"info"`,
//!   `"warning"`: events of the factor become report lines).
//! * [`Registry::cost`] is the per-move evaluation `cost(state, move) -> f64`; it only reads the
//!   state (moves write, factors read). P2 takes its search costs from [`Registry::price`].
//!
//! Hard rules are not factors: fab constraints read from KiCad never bend. An ignored KiCad
//! check (severity `ignore`) is not hard either: it becomes the `ignored_rule` factor plus a
//! report warning where the rule is violated; the rule value is read from KiCad, never from here.
//!
//! Complexity: pricing an event is O(#factors); [`events`] of an insert is O(path x traversals of
//! the triangles it crosses).

mod blocks_pad;
mod branch;
mod congestion;
mod crossing;
mod diffpair;
mod ignored_rule;
mod length;
mod neck_depth;
mod necking;
mod overflow;
mod plane_signal;
mod reroute;
mod shrinkage;
mod squeeze;
mod style;
mod via;
mod via_site_social;
mod via_squeeze;
mod violation;

pub use diffpair::Uncoupled;
pub use branch::{dangling_turn_shape, junction_psi, with_lead_choice_turn, DANGLING_TURN_WITH_CHOICE};
pub use necking::necking_amount;
pub use squeeze::squeeze_amount;
pub use violation::violation_amount;

use super::demand::Item;
use super::state::{interleave, EdgeId, ObsId, State, TriId, Wire, WireId};
use crate::geom::Vec2;
use std::collections::BTreeMap;

use crate::geom::MM;

/// Something a move does. Fields are typed; the unit of each is in its doc.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Copper of `wire`: `mm` of centre line, `scale` = (w+s)/(w0+s0) of the wire.
    Length { wire: WireId, mm: f64, scale: f64 },
    /// `count` vias of `wire` (through vias); `at` when the position is known.
    Via { wire: WireId, count: u32, at: Option<Vec2> },
    /// A pass through a gap or triangle that fixes the layer (over another net's SMD pad, or a
    /// gap too narrow on some layer): up to one via.
    LayerForced { wire: WireId, edge: EdgeId },
    /// Two wires cross inside `tri`.
    Crossing { a: WireId, b: WireId, tri: TriId, same_net: bool },
    /// `mm` of `wire` on a plane layer (signal on a plane).
    PlaneLength { wire: WireId, layer: usize, mm: f64 },
    /// `wire` cuts the plane of `layer` (a slot in the reference plane).
    PlaneCut { wire: WireId, layer: usize },
    /// A necked stretch: `wire` narrowed from `from_nm` to `to_nm` over `mm`.
    /// `whole_supply`: the neck covers the whole wire of a net wider than the board default (neck-regrow).
    Necking { wire: WireId, from_nm: f64, to_nm: f64, mm: f64, whole_supply: bool },
    /// CB-3: a crossing of `wire` (on its pass through `edge`) with another net's stretch that no layer
    /// assignment separates (both held to one layer there: a short when drawn); the `violation` factor.
    Unlayerable { wire: WireId, edge: EdgeId },
    /// A pass through an edge whose room is exceeded (a violation the search prices).
    Overflow { wire: WireId, edge: EdgeId },
    /// A pass of `wire` through `edge` between two other stretches that leaves `slack_nm` of the
    /// cut free; `pitch_nm` = the wire's width plus clearance.
    Squeeze { wire: WireId, edge: EdgeId, slack_nm: f64, pitch_nm: f64 },
    /// A via of `wire` at `at` (diameter `via_nm`) next to a passage-layer left with `slack_nm`
    /// of room (the packer's least `rmax - lmin` there).
    ViaSqueeze { wire: WireId, at: Vec2, slack_nm: f64, via_nm: f64 },
    /// `wire` runs through `tri`, the last free entry sector of the pad obstacle `pad` of another
    /// net, which has no wire yet.
    BlocksPad { wire: WireId, tri: TriId, pad: ObsId },
    /// A pass of `wire` through `edge`, which was over-full in `history` earlier rounds.
    Congestion { wire: WireId, edge: EdgeId, history: f64 },
    /// A KiCad check set to `ignore` is violated here: `rule` is its KiCad name
    /// (`copper_edge_clearance`, ...), `at` the place, `amount_nm` how far below the rule.
    IgnoredRuleViolated { rule: String, at: Vec2, amount_nm: f64 },
    /// `wire`'s connection moves once more after `count` earlier reroutes (P4 reroute counter).
    Rerouted { wire: WireId, count: u32 },
    /// An end of `wire` joins its net's copper at a branch point on a trace (`on_pad` false) or
    /// at a pad that already carries a trace (`smd`: a single-layer pad), at `at` (D5 net trees).
    Branch { wire: WireId, at: Vec2, on_pad: bool, smd: bool },
    /// A new trace leaves a junction (a branch point on a trace, or a pad that already carries a
    /// trace of its net) at `deg` degrees to the nearest arm already there; `ws_mm` is the new
    /// trace's width plus clearance (mm), the scale of the wedge it leaves.
    JunctionAngle { at: Vec2, deg: f64, ws_mm: f64 },
    /// exist-term: a new trace leaves a continued dangling end (`[search] dangling_ends =
    /// "continue"`) at `deg` degrees off the direction the hand-started track asks for; `ws_mm`
    /// is the trace's width plus clearance (mm).
    DanglingTurn { at: Vec2, deg: f64, ws_mm: f64 },
    /// Written copper breaks a KiCad rule (M-B1 never drop): `kind` (`clearance`, `short`,
    /// `hole_clearance`, `edge_clearance`, `connection_width`), the place, the layer name,
    /// `depth_nm` below the rule over `len_nm`, the object it is too close to, and the `cause` (why
    /// the drawing found no legal geometry).
    Violation { kind: String, at: Vec2, layer: String, depth_nm: f64, len_nm: f64, against: String, cause: String },
    /// A connection without copper: its pitch (width + clearance) and straight length (nm).
    Open { pitch_nm: f64, len_nm: f64, cause: String },
    /// Octilinear drawing (M-45): a stretch of `wire` that is not at 0/45/90 degrees, `mm` long,
    /// at `deg` (0 .. 180, of its longest segment), its middle at `at`.
    AnyAngle { wire: WireId, at: Vec2, deg: f64, mm: f64 },
    /// A bend of `wire` sharper than 90 degrees: interior angle `interior_deg`, at `at`.
    AcuteBend { wire: WireId, at: Vec2, interior_deg: f64 },
    /// D7: `mm` of a pair connection not coupled at the gap; `max_mm` the custom rule's maximum
    /// uncoupled length (0 = none).
    DpUncoupled { mm: f64, max_mm: f64 },
    /// D7: length difference P - N of a pair connection (mm); `max_mm` the rule's maximum (0 = none).
    DpSkew { mm: f64, max_mm: f64 },
    /// D7: `mm` of parallel pair tracks at a gap up to `dev_mm` off the target (tolerance `tol_mm`).
    DpGapDeviation { mm: f64, dev_mm: f64, tol_mm: f64 },
    /// D7: vias on one track of a pair connection without a partner on the other.
    DpViaUnpaired { count: u32 },
    /// D7: P and N of a pair connection swap sides between the ends (they cross near `at`).
    DpPolarityCross { at: Vec2 },
    /// TW6 part B: wires `a` and `b` cross in `tri` where neither has a via site; `amount` the
    /// smaller of their graded site amounts (`1 + deficit / (d + s)`, 0 with a site).
    ViaSite { a: WireId, b: WireId, tri: TriId, amount: f64 },
}

/// How a factor's events appear in the report.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Report {
    Off,
    Info,
    Warning,
}

impl Report {
    pub fn parse(s: &str) -> Option<Report> {
        match s {
            "off" => Some(Report::Off),
            "info" => Some(Report::Info),
            "warning" => Some(Report::Warning),
            _ => None,
        }
    }
}

/// Which wires a factor applies to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    All,
    /// Wires of this tier (1 = routed first).
    Tier(u8),
}

impl Scope {
    /// `"all"` or `"tier:N"`.
    pub fn parse(s: &str) -> Option<Scope> {
        if s == "all" {
            return Some(Scope::All);
        }
        s.strip_prefix("tier:").and_then(|t| t.parse().ok()).map(Scope::Tier)
    }

    pub fn covers(self, w: &WireCtx) -> bool {
        match self {
            Scope::All => true,
            Scope::Tier(t) => w.tier == t,
        }
    }
}

/// The wire an event belongs to, as far as scope and weights care.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WireCtx {
    pub net: i32,
    pub tier: u8,
}

impl Default for WireCtx {
    fn default() -> Self {
        WireCtx { net: 0, tier: 3 }
    }
}

/// A factor: prices events. Factors are trusted code (docs/dev/factors.md): no sandbox. They are
/// deterministic (no HashMap iteration, seeded RNG only) and never mutate the state.
pub trait Factor: Send + Sync {
    /// Name in `topor.toml` (`[factors]` tables) and in report lines.
    fn name(&self) -> &'static str;
    /// One sentence for the generated reference.
    fn doc(&self) -> &'static str;
    /// What one unit of [`Factor::amount`] is, for the reference ("per mm", "per via").
    fn unit(&self) -> &'static str;
    /// Default weight: mm of copper per unit.
    fn default_weight(&self) -> f64;
    /// A factor whose weight, unless `[factors] weight` sets it, is the resolved weight of the
    /// named factor (`shrinkage` follows `necking`). `None`: [`Factor::default_weight`].
    fn default_follows(&self) -> Option<&'static str> {
        None
    }
    /// CB-3: a board factor (`overflow`, `via`, `violation`): its events are an estimate in the search,
    /// and every keep takes the board's measure of them instead (predicted violations, the layering's
    /// vias); [`Registry::local`] leaves them out. The other factors are local: priced the same in the
    /// search and in every keep.
    fn board(&self) -> bool {
        false
    }
    /// Default report level of the factor's events.
    fn default_report(&self) -> Report {
        Report::Off
    }
    /// Units of this factor in `ev` (0 for events it does not price).
    fn amount(&self, ev: &Event) -> f64;
    /// One report line for an event this factor prices.
    fn describe(&self, ev: &Event) -> String {
        format!("{}: {:?}", self.name(), ev)
    }
}

/// Settings of `topor.toml [factors]` as the engine options carry them.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct FactorConfig {
    /// Factor name -> weight (mm per unit).
    pub weight: BTreeMap<String, f64>,
    /// Factor name -> `"all"` | `"tier:N"`.
    pub scope: BTreeMap<String, String>,
    /// Factor name -> `"off"` | `"info"` | `"warning"`.
    pub report: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug)]
struct Resolved {
    weight: f64,
    scope: Scope,
    report: Report,
}

/// One line for the run report.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub level: Report,
    pub factor: &'static str,
    pub text: String,
}

/// The factors with their resolved weight, scope and report level.
#[derive(Clone)]
pub struct Registry {
    factors: Vec<std::sync::Arc<dyn Factor>>,
    res: Vec<Resolved>,
}

/// The standard factor set, in report order.
pub fn standard_factors() -> Vec<Box<dyn Factor>> {
    vec![
        Box::new(length::Length),
        Box::new(via::Via),
        Box::new(crossing::Crossing),
        Box::new(crossing::SameNetCrossing),
        Box::new(plane_signal::PlaneSignal),
        Box::new(plane_signal::PlaneCut),
        Box::new(necking::Necking),
        Box::new(overflow::Overflow),
        Box::new(congestion::Congestion),
        Box::new(squeeze::Squeeze),
        Box::new(via_squeeze::ViaSqueeze),
        Box::new(blocks_pad::BlocksPad),
        Box::new(ignored_rule::IgnoredRule),
        Box::new(reroute::Reroute),
        Box::new(branch::Branch),
        Box::new(branch::SmdThrough),
        Box::new(branch::JunctionAngle),
        Box::new(style::AnyAngle),
        Box::new(style::AcuteBend),
        Box::new(style::PlannedRoom),
        Box::new(violation::Violation),
        Box::new(diffpair::Uncoupled),
        Box::new(diffpair::Skew),
        Box::new(diffpair::GapDeviation),
        Box::new(diffpair::ViaUnpaired),
        Box::new(diffpair::PolarityCross),
        // Last: the fluctuation draws and the per-factor oscillation phases of the factors
        // before it stay as they were (one draw per factor in registry order).
        Box::new(shrinkage::Shrinkage),
        // exist-term: after the last, so the draws of every factor before it stay as they were.
        Box::new(branch::DanglingTurn),
        // tw4 T1: after the last, so the draws of every factor before it stay as they were.
        Box::new(neck_depth::NeckDepth),
        // TW6 part B: after the last, so the draws of every factor before it stay as they were.
        Box::new(via_site_social::ViaSiteSocial),
        // grid-snap: after the last, so the draws of every factor before it stay as they were.
        Box::new(style::OffGrid),
        // pad-centre-price: after the last, so the draws of every factor before it stay as they were.
        Box::new(style::PadOffCentre),
    ]
}

impl Registry {
    /// The standard set with its default weights, scopes (all) and report levels.
    pub fn standard() -> Registry {
        Registry::of(&FactorConfig::default())
    }

    /// The standard set with `cfg` (the options' `[factors]`, checked when the options load).
    pub fn of(cfg: &FactorConfig) -> Registry {
        Registry::from_config(standard_factors(), cfg).expect("[factors] is checked when the options load (Options::from_json / from_value)")
    }

    /// `factors` with the weight / scope / report of `cfg`; an unknown factor name or a bad value is
    /// an error (fail fast, CH-15b: [`crate::model::Options::from_json`] calls it at load).
    pub fn from_config(factors: Vec<Box<dyn Factor>>, cfg: &FactorConfig) -> Result<Registry, String> {
        for (kind, keys) in [("weight", cfg.weight.keys().collect::<Vec<_>>()), ("scope", cfg.scope.keys().collect()), ("report", cfg.report.keys().collect())] {
            if let Some(k) = keys.into_iter().find(|k| !factors.iter().any(|f| f.name() == k.as_str())) {
                let near = factors.iter().map(|f| f.name()).min_by_key(|n| crate::model::edit_distance(k, n)).unwrap_or("");
                return Err(format!("[factors] {kind}: unknown factor {k:?}; did you mean {near:?}?"));
            }
        }
        let mut res = factors
            .iter()
            .map(|f| {
                let name = f.name();
                let weight = match cfg.weight.get(name) {
                    Some(&w) if w.is_finite() && w >= 0.0 => w,
                    Some(w) => return Err(format!("[factors] weight {name}: {w} must be a number >= 0")),
                    None => f.default_weight(),
                };
                let scope = match cfg.scope.get(name) {
                    Some(s) => Scope::parse(s).ok_or_else(|| format!("[factors] scope {name}: {s:?} must be \"all\" or \"tier:N\""))?,
                    None => Scope::All,
                };
                let report = match cfg.report.get(name) {
                    Some(s) => Report::parse(s).ok_or_else(|| format!("[factors] report {name}: {s:?} must be off, info or warning"))?,
                    None => f.default_report(),
                };
                Ok(Resolved { weight, scope, report })
            })
            .collect::<Result<Vec<Resolved>, String>>()?;
        // Weights that follow another factor's resolved weight when not set themselves.
        for (i, f) in factors.iter().enumerate() {
            if let (Some(of), None) = (f.default_follows(), cfg.weight.get(f.name())) {
                if let Some(j) = factors.iter().position(|g| g.name() == of) {
                    res[i].weight = res[j].weight;
                }
            }
        }
        Ok(Registry { factors: factors.into_iter().map(std::sync::Arc::from).collect(), res })
    }

    /// Fluctuating coefficients (plan P4): every weight times `1 + amp x u`, `u` uniform in
    /// [-1, 1] from a ChaCha8 stream seeded by `seed` (one draw per factor, in registry order).
    /// `amp` = 0 gives the same weights. Deterministic. O(#factors).
    pub fn fluctuated(&self, seed: u64, amp: f64) -> Registry {
        use rand::{Rng, SeedableRng};
        let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(seed);
        let mut r = self.clone();
        for x in &mut r.res {
            let u: f64 = rng.gen_range(-1.0..=1.0);
            if amp > 0.0 {
                x.weight *= (1.0 + amp * u).max(0.0);
            }
        }
        r
    }
    /// Every weight times `k(index, name)` (clamped at 0): the per-wire coefficients and the
    /// cycle's emphasis of the TopoR loop ([`super::optimise`], shopping list 5.2 / 5.3). O(#factors).
    pub fn scaled(&self, k: impl Fn(usize, &str) -> f64) -> Registry {
        let mut r = self.clone();
        for (i, (x, f)) in r.res.iter_mut().zip(&self.factors).enumerate() {
            x.weight *= k(i, f.name()).max(0.0);
        }
        r
    }

    /// The local factors only ([`Factor::board`] ones at weight 0): the price a keep reads per wire,
    /// next to the board's measure. O(#factors).
    pub fn local(&self) -> Registry {
        let mut r = self.clone();
        for (x, f) in r.res.iter_mut().zip(&self.factors) {
            if f.board() {
                x.weight *= 0.0;
            }
        }
        r
    }

    pub fn names(&self) -> Vec<&'static str> {
        self.factors.iter().map(|f| f.name()).collect()
    }

    /// PL-7 (CB-3): the one via price (mm per via at ω 1): the `via` factor's price of one via. The
    /// search, the layering, every keep, the loop and the pick price a via of wire `w` at this x
    /// ω(w) ([`super::layers::Omega`]). O(#factors).
    pub fn via_mm(&self) -> f64 {
        self.price(&Event::Via { wire: 0, count: 1, at: None }, &WireCtx::default())
    }

    pub fn weight(&self, name: &str) -> Option<f64> {
        self.factors.iter().position(|f| f.name() == name).map(|i| self.res[i].weight)
    }

    /// Price of one event for `w`: the sum over the factors in scope of `weight x amount` (mm).
    pub fn price(&self, ev: &Event, w: &WireCtx) -> f64 {
        self.factors
            .iter()
            .zip(&self.res)
            .filter(|(_, r)| r.scope.covers(w))
            .map(|(f, r)| r.weight * f.amount(ev))
            .sum()
    }

    /// Debug: [`Registry::price`] per factor (name, `weight x amount`), the factors in scope only.
    pub fn price_by(&self, ev: &Event, w: &WireCtx) -> Vec<(&'static str, f64)> {
        self.factors.iter().zip(&self.res).filter(|(_, r)| r.scope.covers(w)).map(|(f, r)| (f.name(), r.weight * f.amount(ev))).filter(|x| x.1 != 0.0).collect()
    }

    /// Per-move evaluation: the events of `mv` in `st` priced for the wire `w`. Read-only.
    pub fn cost(&self, st: &State, mv: &Move, w: &WireCtx) -> f64 {
        events(st, mv).iter().map(|e| self.price(e, w)).sum()
    }

    /// Report lines for `evs`: one per event a factor with `report` above `off` prices.
    pub fn findings(&self, evs: &[Event], w: &WireCtx) -> Vec<Finding> {
        let mut out = Vec::new();
        for e in evs {
            for (f, r) in self.factors.iter().zip(&self.res) {
                if r.report > Report::Off && r.scope.covers(w) && f.amount(e) > 0.0 {
                    out.push(Finding { level: r.report, factor: f.name(), text: f.describe(e) });
                }
            }
        }
        out
    }

    /// Name, unit, default weight and doc of every factor, for the generated reference.
    pub fn reference(&self) -> Vec<(&'static str, &'static str, f64, &'static str)> {
        self.factors.iter().map(|f| (f.name(), f.unit(), f.default_weight(), f.doc())).collect()
    }
}

/// A candidate change of the State, to be priced.
pub enum Move<'a> {
    /// P2: insert `wire` along `path` (gaps `(edge, g)` before the insert) through `tris`.
    Insert { wire: &'a Wire, path: &'a [(EdgeId, usize)], tris: &'a [TriId], scale: f64 },
}

/// The events of `mv` in `st`. Read-only; O(path x traversals per triangle).
pub fn events(st: &State, mv: &Move) -> Vec<Event> {
    match *mv {
        Move::Insert { wire, path, tris, scale } => insert_events(st, wire, path, tris, scale),
    }
}

fn insert_events(st: &State, wire: &Wire, path: &[(EdgeId, usize)], tris: &[TriId], scale: f64) -> Vec<Event> {
    let pr = st.proj;
    let id: WireId = st.wires.len();
    let mut out = Vec::new();
    // Polyline: terminal, gap points, terminal.
    let mut pts: Vec<Vec2> = vec![pr.pos[wire.a]];
    pts.extend(path.iter().map(|&(e, g)| st.gap_point(e, g)));
    pts.push(pr.pos[wire.b]);
    // 4.3 `[search] length = "taut"`: the shortest path through the gaps' clearance spans.
    let mm: f64 = if st.taut_len { st.path_len_taut(wire, path, tris) / MM } else { pts.windows(2).map(|p| (p[1] - p[0]).len()).sum::<f64>() / MM };
    out.push(Event::Length { wire: id, mm, scale });
    // Boundary coordinates of the ends of traversal k: the new wire has no passes yet, so its own
    // earlier passes on the same edge are ignored (a path crosses an edge once in practice).
    let end = |t: TriId, k: usize, entry: bool| -> f64 {
        if entry {
            if k == 0 {
                pr.corner_pos(t, wire.a)
            } else {
                st.gap_bpos(t, path[k - 1].0, path[k - 1].1)
            }
        } else if k == path.len() {
            pr.corner_pos(t, wire.b)
        } else {
            st.gap_bpos(t, path[k].0, path[k].1)
        }
    };
    let me = Item { net: wire.net, w: wire.w, s: wire.s };
    // Per traversal: the layers of the different-net stretches it crosses (D6b, `layer_walk`).
    let mut held: BTreeMap<WireId, Vec<u64>> = BTreeMap::new();
    let mut xl: Vec<Vec<(u64, u64)>> = vec![Vec::new(); tris.len()];
    for (k, &t) in tris.iter().enumerate() {
        let (a1, a2) = (end(t, k, true), end(t, k, false));
        for &(o, ok) in &st.tri_trav[t] {
            for (b1, b2) in st.chords(o, ok) {
                if interleave(a1, a2, b1, b2) {
                    let same_net = st.wires[o].net == wire.net;
                    out.push(Event::Crossing { a: id, b: o, tri: t, same_net });
                    if !same_net {
                        let h = held.entry(o).or_insert_with(|| st.held_layers(o))[ok];
                        xl[k].push((h, pr.allowed(t, st.wires[o].net).map_or(0, |m| m.0)));
                    }
                }
            }
        }
        for pad in st.blocked_pads(t, wire.net) {
            out.push(Event::BlocksPad { wire: id, tri: t, pad });
        }
    }
    // The layer pin of P2's search (`State::forced_edges`): a via where the layers run out.
    let edges: Vec<EdgeId> = path.iter().map(|&(e, _)| e).collect();
    let end = |v, obs| super::init::TreeEnd { v, obs, on: None, adj: 0.0, arms: [None; 4] };
    let (forced, unl) = st.layer_walk(wire.net, wire.w, wire.s, &end(wire.a, wire.pa), &end(wire.b, wire.pb), &edges, tris, &|k| xl[k].clone());
    for e in forced {
        out.push(Event::LayerForced { wire: id, edge: e });
    }
    // A crossing no layer assignment separates (both held to one layer in its triangle).
    for e in unl {
        out.push(Event::Unlayerable { wire: id, edge: e });
    }
    for (j, &(e, g)) in path.iter().enumerate() {
        let (nt0, nt1) = (tris[j], tris[j + 1]);
        if st.overflows(e, g, nt0, nt1, wire.net, wire.w, wire.s) {
            out.push(Event::Overflow { wire: id, edge: e });
        }
        if st.history[e] > 0.0 {
            out.push(Event::Congestion { wire: id, edge: e, history: st.history[e] });
        }
        if let (Some(m0), Some(m1)) = (pr.allowed(nt0, wire.net), pr.allowed(nt1, wire.net)) {
            if let Some(amount_nm) = st.ignored_violation(e, m0.0 & m1.0, wire.net, pr.edge_demand(e, &[me])) {
                let [p, q] = pr.edges[e];
                out.push(Event::IgnoredRuleViolated { rule: "copper_edge_clearance".into(), at: (pr.pos[p] + pr.pos[q]) * 0.5, amount_nm });
            }
        }
        if let Some(room) = st.room_best_layer(e, nt0, nt1, wire.net) {
            let need = st.edge_need(e, Some((g, me)));
            let n = st.edge_order[e].len();
            if g > 0 && g < n {
                out.push(Event::Squeeze { wire: id, edge: e, slack_nm: room - need, pitch_nm: wire.w + wire.s });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev_cross() -> Event {
        Event::Crossing { a: 0, b: 1, tri: 0, same_net: false }
    }

    #[test]
    fn defaults_are_the_plan_table() {
        let r = Registry::standard();
        let w = WireCtx::default();
        assert_eq!(r.price(&Event::Length { wire: 0, mm: 3.0, scale: 2.0 }, &w), 6.0);
        assert_eq!(r.price(&Event::Via { wire: 0, count: 2, at: None }, &w), 50.0);
        assert_eq!(r.price(&ev_cross(), &w), 20.0);
        assert_eq!(r.price(&Event::Crossing { a: 0, b: 1, tri: 0, same_net: true }, &w), 0.0);
        assert_eq!(r.price(&Event::PlaneLength { wire: 0, layer: 1, mm: 2.0 }, &w), 20.0);
        assert_eq!(r.price(&Event::PlaneCut { wire: 0, layer: 1 }, &w), 25.0);
        assert_eq!(r.price(&Event::Necking { wire: 0, from_nm: 200e3, to_nm: 150e3, mm: 4.0, whole_supply: false }, &w), 37.5);
    }

    #[test]
    fn fluctuation_is_seeded_and_bounded() {
        let r = Registry::standard();
        let w = WireCtx::default();
        let via = |g: &Registry| g.price(&Event::Via { wire: 0, count: 1, at: None }, &w);
        let (a, b, c) = (r.fluctuated(7, 0.2), r.fluctuated(7, 0.2), r.fluctuated(8, 0.2));
        assert_eq!(via(&a), via(&b), "same seed, same weights");
        assert_ne!(via(&a), via(&c), "another seed, other weights");
        assert!((20.0..=30.0).contains(&via(&a)), "{}", via(&a));
        assert_eq!(via(&r.fluctuated(7, 0.0)), 25.0);
    }

    #[test]
    fn config_sets_weight_scope_and_report() {
        let cfg = FactorConfig {
            weight: BTreeMap::from([("crossing".into(), 40.0)]),
            scope: BTreeMap::from([("via".into(), "tier:1".into())]),
            report: BTreeMap::from([("crossing".into(), "info".into())]),
        };
        let r = Registry::of(&cfg);
        // a bad name or value is an error, never a default (CH-15b fail fast)
        let bad = |f: &dyn Fn(&mut FactorConfig)| {
            let mut c = cfg.clone();
            f(&mut c);
            Registry::from_config(standard_factors(), &c).err().unwrap_or_default()
        };
        assert_eq!(bad(&|c| {
            c.weight.insert("crosing".into(), 1.0);
        }), "[factors] weight: unknown factor \"crosing\"; did you mean \"crossing\"?");
        assert_eq!(bad(&|c| {
            c.weight.insert("via".into(), -1.0);
        }), "[factors] weight via: -1 must be a number >= 0");
        assert_eq!(bad(&|c| {
            c.scope.insert("length".into(), "bad".into());
        }), "[factors] scope length: \"bad\" must be \"all\" or \"tier:N\"");
        assert_eq!(bad(&|c| {
            c.report.insert("via".into(), "loud".into());
        }), "[factors] report via: \"loud\" must be off, info or warning");
        assert_eq!(r.price(&ev_cross(), &WireCtx::default()), 40.0);
        let via = Event::Via { wire: 0, count: 1, at: None };
        assert_eq!(r.price(&via, &WireCtx { net: 1, tier: 3 }), 0.0, "out of scope");
        assert_eq!(r.price(&via, &WireCtx { net: 1, tier: 1 }), 25.0);
        let f = r.findings(&[ev_cross()], &WireCtx::default());
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].level, Report::Info);
    }

    #[test]
    fn shrinkage_follows_the_necking_weight_unless_set() {
        let w = |pairs: &[(&str, f64)]| {
            let cfg = FactorConfig { weight: pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect(), ..FactorConfig::default() };
            Registry::of(&cfg).weight("shrinkage")
        };
        assert_eq!(w(&[]), Some(30.0), "default = the necking default");
        assert_eq!(w(&[("necking", 12.0)]), Some(12.0), "follows the necking setting");
        assert_eq!(w(&[("necking", 12.0), ("shrinkage", 4.0)]), Some(4.0), "its own setting wins");
        // It prices no P2 event (the cut model reads the weight); factors after it are appended
        // (exist-term: dangling_turn; tw4: neck_depth; TW6: via_site_social; grid-snap: off_grid),
        // so the earlier factors' fluctuation draws stay the same. Pinned by name lookup, so a
        // later append does not break it: shrinkage directly follows the last diff-pair factor,
        // and the appended ones follow it in their append order.
        assert_eq!(Registry::standard().price(&ev_cross(), &WireCtx::default()), 20.0);
        let names: Vec<&str> = standard_factors().iter().map(|f| f.name()).collect();
        let at = |n: &str| names.iter().position(|x| *x == n).unwrap_or_else(|| panic!("no factor {n}: {names:?}"));
        assert_eq!(at("shrinkage"), at("dp_polarity_cross") + 1, "{names:?}");
        let appended = ["shrinkage", "dangling_turn", "neck_depth", "via_site_social", "off_grid"];
        assert!(appended.windows(2).all(|w| at(w[0]) < at(w[1])), "append order: {names:?}");
    }
}
