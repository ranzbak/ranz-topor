//! Board model, options and rules (serde wire types).
//!
//! The wire format is the KiCad frame (Y down, integer nm). [`BoardModel::from_json`] negates
//! every `y` so that the model held in memory uses the math frame (Y up) of `geom`. Rotations
//! stay unchanged: a positive KiCad rotation is counter-clockwise on screen, which is
//! counter-clockwise in the flipped (Y up) frame as well. [`Options`] are not flipped.

use crate::geom::quant::{IVec2, TrackPrim};
use crate::geom::{Skeleton, Vec2};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// Integer-nm point, serialised as `[x, y]`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
#[serde(from = "[i64; 2]", into = "[i64; 2]")]
pub struct Pt {
    pub x: i64,
    pub y: i64,
}

impl From<[i64; 2]> for Pt {
    fn from(a: [i64; 2]) -> Self {
        Pt { x: a[0], y: a[1] }
    }
}

impl From<Pt> for [i64; 2] {
    fn from(p: Pt) -> Self {
        [p.x, p.y]
    }
}

impl Pt {
    pub fn to_vec2(self) -> Vec2 {
        Vec2 {
            x: self.x as f64,
            y: self.y as f64,
        }
    }
    pub fn flip(&mut self) {
        self.y = self.y.saturating_neg();
    }
}

/// Mirror a track primitive about the X axis (KiCad frame <-> math frame).
pub fn flip_track(t: TrackPrim) -> TrackPrim {
    let f = |p: IVec2| IVec2 {
        x: p.x,
        y: p.y.saturating_neg(),
    };
    match t {
        TrackPrim::Seg { a, b } => TrackPrim::Seg { a: f(a), b: f(b) },
        TrackPrim::Arc { start, mid, end } => TrackPrim::Arc {
            start: f(start),
            mid: f(mid),
            end: f(end),
        },
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default = "yes")]
    pub routable: bool,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Net {
    pub code: i32,
    #[serde(default)]
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PadAttr {
    Pth,
    #[default]
    Smd,
    Npth,
    Conn,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum PadShape {
    Circle {
        d: i64,
    },
    Rect {
        w: i64,
        h: i64,
    },
    RoundRect {
        w: i64,
        h: i64,
        rc: i64,
    },
    Oval {
        w: i64,
        h: i64,
    },
    /// Absolute convex hull (trapezoid / chamfered / custom / offset shapes).
    Poly {
        pts: Vec<Pt>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drill {
    pub w: i64,
    pub h: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pad {
    #[serde(default)]
    pub uuid: String,
    #[serde(rename = "ref", default)]
    pub ref_: String,
    #[serde(default)]
    pub number: String,
    #[serde(default)]
    pub net: i32,
    #[serde(default)]
    pub attr: PadAttr,
    pub center: Pt,
    #[serde(default)]
    pub rotation_deg: f64,
    #[serde(default)]
    pub layers: Vec<u32>,
    #[serde(default)]
    pub shapes: HashMap<u32, PadShape>,
    #[serde(default)]
    pub drill: Option<Drill>,
    #[serde(default)]
    pub local_clearance: Option<i64>,
    #[serde(default)]
    pub net_tie_group: Option<usize>,
    /// Zone connection override (KiCad `ZONE_CONNECTION`: 0 none, 1 thermal, 2 full,
    /// 3 THT thermal); `None` = the zone's setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone_connection: Option<i32>,
    /// Thermal relief gap override, nm; `None` = the zone's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal_gap: Option<i64>,
    /// Thermal spoke angle in degrees (KiCad: 90 = along the pad axes); `None` = 90.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spoke_angle_deg: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Via {
    #[serde(default)]
    pub uuid: String,
    #[serde(default)]
    pub net: i32,
    pub at: Pt,
    pub d: i64,
    #[serde(default)]
    pub drill: i64,
    #[serde(default)]
    pub layers: Vec<u32>,
    #[serde(default)]
    pub free: bool,
    #[serde(default)]
    pub locked: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeptItem {
    #[serde(default)]
    pub uuid: String,
    #[serde(default)]
    pub net: i32,
    pub layer: u32,
    pub width: i64,
    pub prim: TrackPrim,
    #[serde(default)]
    pub locked: bool,
}

/// A solder-mask opening drawn as a graphic on F.Mask / B.Mask (board or footprint; pads' own
/// openings are not listed): copper under it is exposed, and exposed copper of two nets in one
/// opening is KiCad's `solder_mask_bridge` (stitch-vias F1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaskOpening {
    #[serde(default)]
    pub uuid: String,
    /// The copper layer the opening exposes (F.Mask -> F.Cu, B.Mask -> B.Cu).
    pub layer: u32,
    pub poly: Vec<Pt>,
    #[serde(default)]
    pub owner_ref: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CopperShape {
    #[serde(default)]
    pub uuid: String,
    #[serde(default)]
    pub net: i32,
    pub layer: u32,
    pub poly: Vec<Pt>,
    #[serde(default)]
    pub owner_ref: Option<String>,
}

/// Copper zone (not a rule area) with the pads (`"REF.NUM"`) and via uuids it connects to
/// after a refill; sorted by the harness.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pour {
    pub uuid: String,
    pub net: i32,
    pub layers: Vec<u32>,
    pub pads: Vec<String>,
    pub vias: Vec<String>,
    /// Filled-copper outlines per zone layer (KiCad frame on the wire; `from_json` flips Y).
    pub fills: Vec<PourFill>,
    /// Zone clearance setting, nm (0: the net rule's clearance applies).
    pub clearance: i64,
    /// Zone minimum fill thickness, nm (KiCad prunes fill features thinner than this).
    pub min_thickness: i64,
    /// Thermal relief gap, nm.
    pub thermal_gap: i64,
    /// Thermal spoke width, nm.
    pub spoke_width: i64,
    /// Pad connection (KiCad `ZONE_CONNECTION`: 0 none, 1 thermal, 2 full, 3 THT thermal).
    #[serde(default = "default_pad_connection")]
    pub pad_connection: i32,
    /// KiCad island removal mode: 0 always (an island that holds no pad, via or track of the
    /// net is dropped from the fill), 1 never (every island stays), 2 below `min_island_area`.
    pub island_removal: i32,
    /// Smallest kept island with `island_removal` 2, nm².
    pub min_island_area: f64,
}

fn default_pad_connection() -> i32 {
    1
}

/// One outline of a zone's filled copper on `layer`: outer ring plus its holes (the holes are
/// empty in models exported before the pour-reach check; the router then over-approximates
/// the fill).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PourFill {
    pub layer: u32,
    pub outer: Vec<Pt>,
    pub holes: Vec<Vec<Pt>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hole {
    pub at: Pt,
    pub d: i64,
    #[serde(default)]
    pub kind: String,
    /// Slotted hole `[w, h]` (emitted by the harness; checked as a circle of diameter `d`).
    #[serde(default)]
    pub slot: Option<[i64; 2]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keepout {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub layers: Vec<u32>,
    #[serde(default)]
    pub poly: Vec<Pt>,
    #[serde(default)]
    pub no_tracks: bool,
    #[serde(default)]
    pub no_vias: bool,
    /// The rule area forbids copper pours (zone fills) on its layers (D6a: the pour estimate
    /// leaves it out).
    #[serde(default)]
    pub no_pour: bool,
    /// Carried from KiCad, not used by the router (pads / footprints are never placed).
    #[serde(default)]
    pub no_pads: bool,
    #[serde(default)]
    pub no_footprints: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NetTie {
    #[serde(rename = "ref", default)]
    pub ref_: String,
    #[serde(default)]
    pub groups: Vec<Vec<String>>,
    #[serde(default)]
    pub nets: Vec<Vec<i32>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DanglingEnd {
    #[serde(default)]
    pub item: String,
    #[serde(default)]
    pub net: i32,
    pub layer: u32,
    #[serde(default)]
    pub width: i64,
    pub end: Pt,
    /// Unit vector of travel at the free end (KiCad frame in JSON; `dy` negated in memory).
    pub direction: [f64; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetRule {
    pub clearance: i64,
    pub width: i64,
    pub via_d: i64,
    pub via_drill: i64,
    pub netclass: String,
    pub width_source: String,
    /// Least track width the net may use (nm): the largest `track_width` minimum of the custom
    /// rules matching the net (KiCad `(constraint track_width (min …))`); 0 = none. The engine's
    /// effective minimum is `max(Rules.min_track_width, min_width)` (necked exit stubs, A6/NX).
    pub min_width: i64,
    /// Least via diameter / drill of the net from a matching custom rule (`(constraint
    /// via_diameter (min …))`, `(constraint hole_size (min …))`, the last matching rule in the
    /// file); 0 = no custom rule. KiCad's DRC uses a matching custom rule's minimum in place of the
    /// Board Setup minimum (drc_engine.cpp: a matching rule returns before the board-minimum
    /// clamp), so a via of this net is checked against it ([`Rules::via_min_of`]).
    pub via_d_min: i64,
    pub via_drill_min: i64,
    /// The net is a coupled pair's lead in the planning model (`topo::diffpair::alias`): its via
    /// is the pair's two-via disc, and the partner's pads, shapes and copper carry its net there.
    /// That disc holds the N via as well as the P via, so no copper of either half is own copper
    /// for it: it keeps the net's clearance to all of it (user 2026-11-13: "partner copper is not
    /// own copper for clearance purposes"; a 2-layer badge, USB-: a pair via on USB+ pads of U7 / J1).
    pub pair_disc: bool,
}

impl Default for NetRule {
    fn default() -> Self {
        NetRule {
            clearance: 200_000,
            width: 200_000,
            via_d: 600_000,
            via_drill: 300_000,
            netclass: "Default".into(),
            width_source: "default".into(),
            min_width: 0,
            via_d_min: 0,
            via_drill_min: 0,
            pair_disc: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    /// Board Setup minimum clearance (nm). Report and diff-pair gap floor only: the plugin already
    /// floored every net class clearance by it, so a net's clearance is [`Rules::clearance_of`].
    pub min_clearance: i64,
    pub min_track_width: i64,
    pub min_via_diameter: i64,
    pub min_via_drill: i64,
    pub min_annular: i64,
    pub hole_clearance: i64,
    /// Clearance from the drill of a via the router places to foreign copper (nm): KiCad's hole
    /// clearance floored by the fab's via-hole-to-track value (`hole_clearance` carries the PTH
    /// floor); 0 (unset, older models) = `hole_clearance`. See [`Rules::via_hole_clear`].
    #[serde(default)]
    pub via_hole_clearance: i64,
    pub hole_to_hole: i64,
    /// Board Setup copper-to-edge clearance, as the board gives it (0 = 0). Measured, as KiCad's
    /// DRC does, from the Edge.Cuts shape's centre line: KiCad 10 builds the edge shapes with the
    /// stroke width set to 0 (drc_test_provider_edge_clearance.cpp, tag 10.0.8 l. 295-298:
    /// `if( item->IsOnLayer( Edge_Cuts ) ) stroke.SetWidth( 0 );`), and the 10.0.8 DRC reports
    /// "actual 0.4750 mm" for a 0.25 mm track 0.6 mm from a 0.05 mm-stroke outline (fx pattern
    /// edge_pads). The model's outline is that centre line: [`Rules::edge_clear`] = this.
    pub edge_clearance: i64,
    /// Half the widest Edge.Cuts stroke (nm; 0 = unset, older models). Informational only: KiCad's
    /// copper-to-edge check ignores the stroke ([`Rules::edge_clear`]).
    #[serde(default)]
    pub outline_half_stroke: i64,
    /// Narrowest copper connection KiCad's DRC accepts (`min_connection`, nm; 0 = unset): a
    /// necked pad exit stays at least this wide.
    #[serde(default)]
    pub min_connection: i64,
    pub max_error: i64,
    // No fab profile here (user decision 2026-11-12): every rule comes from the board's KiCad
    // configuration as the plugin resolved it (`toporlib.rules`). Older models' `profile`,
    // `drill_list` and `routing_vias` keys are ignored when read (serde skips unknown fields).
    /// KiCad's pre-defined via list (`board.design_settings.via_dimensions`, entries with a
    /// diameter > 0), `[diameter, drill]` nm. The smaller ones are alternatives for tight spots
    /// (`vias::via_sizes`).
    pub predefined_vias: Vec<[i64; 2]>,
    /// `[diameter, drill]` nm used instead of KiCad's factory 0.8 / 0.4 net class via when the
    /// board sets no via up (`predefined_vias` empty and the net's class at the factory size).
    /// The single place of truth for the fallback (`vias::via_sizes`); the plugin only fills it.
    pub via_fallback: [i64; 2],
    pub default: NetRule,
    pub per_net: HashMap<i32, NetRule>,
    pub warnings: Vec<String>,
    /// Custom `.kicad_dru` clearance rules tied to a footprint courtyard
    /// (`A.intersectsCourtyard('U6')`): inside the polygon the rule's clearance replaces the net
    /// classes' (KiCad: the matching custom rule wins), e.g. a BGA neck-down rule.
    pub clearance_regions: Vec<ClearanceRegion>,
    /// KiCad checks whose severity in Board Setup -> Violation Severity is `ignore`
    /// (`rule_severities` of the `.kicad_pro`), by KiCad name (e.g. `copper_edge_clearance`).
    /// Such a check is not a hard rule: the topological core prices a violation (`ignored_rule`
    /// factor) and reports it as a warning.
    #[serde(default)]
    pub ignored_checks: Vec<String>,
    /// D7: the board's differential pairs with their resolved dimensions (the plugin's
    /// `toporlib.diffpair`, KiCad's `MatchDpSuffix` on the full net name; one definition). Empty:
    /// no pairs (an older model, or `[diffpair] detect = "off"`).
    #[serde(default)]
    pub diff_pairs: Vec<DiffPairRule>,
}

/// One differential pair (D7) as the plugin resolved it (nm; 0 = not set). KiCad sources:
/// width = netclass `diff_pair_width`, gap = netclass `diff_pair_gap` or a custom rule
/// `diff_pair_gap (opt)`, both floored by the board minimums; via gap =
/// `EffectiveDiffPairViaGap`; `gap_min` / `gap_max`, `max_uncoupled`, `max_skew` only from custom
/// rules (KiCad raises no pair violation without them).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DiffPairRule {
    /// Net code of the positive (`+` / `P`) and negative half.
    pub p: i32,
    pub n: i32,
    pub p_name: String,
    pub n_name: String,
    pub netclass: String,
    /// Track width of each half and the edge-to-edge gap between them.
    pub width: i64,
    pub gap: i64,
    /// Edge-to-edge gap of a via pair; the via size of the pair (the P net's class via).
    pub via_gap: i64,
    pub via_d: i64,
    pub via_drill: i64,
    pub gap_min: i64,
    pub gap_max: i64,
    /// "Coupled" band around the gap (KiCad `RANGED_NUM(gap, 10000, 10000)`).
    pub tolerance: i64,
    pub max_uncoupled: i64,
    pub max_skew: i64,
    /// Names of the custom rules behind `gap_min`/`gap_max`, `max_uncoupled`, `max_skew`
    /// (KiCad's violation texts quote them).
    pub rule_gap: String,
    pub rule_uncoupled: String,
    pub rule_skew: String,
}

/// A position-bound custom clearance rule (`.kicad_dru` `A.intersectsCourtyard('U6')`,
/// `A.intersectsArea('x')`, `A.enclosedByArea('x')`; `toporlib.custom_rules`): for a pair of
/// copper items of which either one touches the polygon (`enclosed`: lies wholly inside it) the
/// rule's clearance replaces the nets' (KiCad: the matching custom rule wins, also when it is
/// smaller). A later region of the list wins over an earlier one (KiCad's last matching rule).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct ClearanceRegion {
    #[serde(default)]
    pub name: String,
    /// Footprint reference whose courtyard it is.
    #[serde(default, rename = "ref")]
    pub ref_: String,
    /// Courtyard outline (a rectangle for most footprints).
    #[serde(default)]
    pub poly: Vec<Pt>,
    /// Clearance (nm) that applies to items touching the polygon.
    #[serde(default)]
    pub clearance: i64,
    /// Only items wholly inside the polygon match (`enclosedByArea`).
    #[serde(default)]
    pub enclosed: bool,
    /// Copper layer ids the rule applies on (`(layer ...)`); empty = every layer.
    #[serde(default)]
    pub layers: Vec<u32>,
}

impl Rules {
    /// Clearance from a placed via's drill to foreign copper (nm): `via_hole_clearance`, or
    /// `hole_clearance` when unset. O(1).
    pub fn via_hole_clear(&self) -> i64 {
        if self.via_hole_clearance > 0 {
            self.via_hole_clearance
        } else {
            self.hole_clearance
        }
    }
}

/// Values for a model without `rules` (unit tests, hand-made JSON). The plugin always writes every
/// field it resolved from the board, so a routed board never runs on these: they are neutral
/// placeholders close to KiCad's own Board Setup defaults (board_design_settings.h DEFAULT_*), no
/// fab profile and no extra via sizes; `via_fallback` is KiCad's factory 0.8 / 0.4 via, i.e. no
/// fallback at all ([`crate::vias::via_fallback_used`] is false for it).
impl Default for Rules {
    fn default() -> Self {
        Rules {
            min_clearance: 0,
            min_track_width: 200_000,
            min_via_diameter: 400_000,
            min_via_drill: 300_000,
            min_annular: 50_000,
            hole_clearance: 250_000,
            via_hole_clearance: 0,
            hole_to_hole: 250_000,
            edge_clearance: 500_000,
            outline_half_stroke: 0,
            min_connection: 0,
            max_error: 5_000,
            predefined_vias: Vec::new(),
            via_fallback: [800_000, 400_000],
            default: NetRule::default(),
            per_net: HashMap::new(),
            warnings: Vec::new(),
            clearance_regions: Vec::new(),
            ignored_checks: Vec::new(),
            diff_pairs: Vec::new(),
        }
    }
}

impl Rules {
    /// Centre-line distance copper keeps from the board outline (the Edge.Cuts centre line): the
    /// copper-to-edge clearance, as KiCad 10 measures it (the stroke width is not added: see
    /// [`Rules::edge_clearance`]; it was added from 39e7297 to edge-clear, 0.025 mm too strict on a
    /// 0.05 mm stroke). An ignored copper-to-edge check (`ignored_checks`) keeps `edge_clearance`
    /// too (callers set it to 0 there). O(1).
    pub fn edge_clear(&self) -> i64 {
        self.edge_clearance
    }

    /// The least via `(diameter, drill)` KiCad's DRC accepts on `net`: the net's custom-rule
    /// minimum where one matches ([`NetRule::via_d_min`]), else the Board Setup minimum. The drill
    /// never below the Board Setup minimum through hole (`min_via_drill`, user 2026-12-07: the
    /// board's minimum hole is the real minimum, the fab charges extra below it; a custom rule may
    /// raise it, not lower it). O(1).
    pub fn via_min_of(&self, net: i32) -> (i64, i64) {
        let nr = self.net_rule(net);
        let d = if nr.via_d_min > 0 { nr.via_d_min } else { self.min_via_diameter };
        (d, nr.via_drill_min.max(self.min_via_drill))
    }

    /// Whether a via of `net` is a pair's two-via disc ([`NetRule::pair_disc`]). O(log N).
    pub fn pair_disc(&self, net: i32) -> bool {
        self.per_net.get(&net).is_some_and(|r| r.pair_disc)
    }

    pub fn net_rule(&self, net: i32) -> &NetRule {
        self.per_net.get(&net).unwrap_or(&self.default)
    }

    /// Copper clearance of `net` (nm): the one lookup every clearance of a net's copper uses. The
    /// value KiCad's DRC uses, as the plugin resolved it (`toporlib/rules.py`): a matching custom
    /// rule as is, also below the Board Setup minimum, else the net class clearance floored by the
    /// minimum (KiCad 10.0.8 kicad-cli DRC on tests/fixtures/kicad_accepts/clearance_floor; CB-6).
    /// No engine floor on top. O(1).
    pub fn clearance_of(&self, net: i32) -> i64 {
        self.net_rule(net).clearance
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoardModel {
    pub units: String,
    pub board: String,
    pub layers: Vec<Layer>,
    pub nets: Vec<Net>,
    pub pads: Vec<Pad>,
    pub vias: Vec<Via>,
    pub kept: Vec<KeptItem>,
    pub copper_shapes: Vec<CopperShape>,
    pub holes: Vec<Hole>,
    pub outline: Vec<TrackPrim>,
    pub keepouts: Vec<Keepout>,
    pub net_ties: Vec<NetTie>,
    pub dangling_ends: Vec<DanglingEnd>,
    pub pours: Vec<Pour>,
    pub rules: Rules,
    /// Solder-mask openings drawn as graphics ([`MaskOpening`]).
    pub mask_openings: Vec<MaskOpening>,
}

impl BoardModel {
    /// Parse the wire JSON (KiCad frame) and convert to the math frame (`y` negated).
    pub fn from_json(s: &str) -> Result<Self, String> {
        let mut m: BoardModel = serde_json::from_str(s).map_err(|e| format!("model json: {e}"))?;
        m.validate()?;
        m.flip_y();
        Ok(m)
    }

    /// Fail fast on a model the engine would route wrongly or panic on deep inside (O4): every layer
    /// an item names is in `layers`, every net code is in `nets` (0 = no net), per-net rules name known
    /// nets, sizes are positive and finite. The error names the item. A model without a layer (net)
    /// table is a bare fixture: that table is not checked. O(items).
    pub fn validate(&self) -> Result<(), String> {
        let layer = |what: &str, l: u32| match self.layers.is_empty() || self.layers.iter().any(|x| x.id == l) {
            true => Ok(()),
            false => Err(format!("model json: {what} is on layer {l}, which is not in `layers`")),
        };
        let net = |what: &str, n: i32| match n == 0 || self.nets.is_empty() || self.nets.iter().any(|x| x.code == n) {
            true => Ok(()),
            false => Err(format!("model json: {what} has net {n}, which is not in `nets`")),
        };
        let pos = |what: &str, v: i64| if v > 0 { Ok(()) } else { Err(format!("model json: {what} has size {v}, which is not positive")) };
        for p in &self.pads {
            let w = format!("pad {}.{} ({})", p.ref_, p.number, p.uuid);
            net(&w, p.net)?;
            p.layers.iter().chain(p.shapes.keys()).try_for_each(|&l| layer(&w, l))?;
            if !p.rotation_deg.is_finite() {
                return Err(format!("model json: {w} has a rotation that is not finite"));
            }
            for sh in p.shapes.values() {
                match sh {
                    PadShape::Circle { d } => pos(&w, *d)?,
                    PadShape::Rect { w: a, h } | PadShape::RoundRect { w: a, h, .. } | PadShape::Oval { w: a, h } => {
                        pos(&w, *a)?;
                        pos(&w, *h)?
                    }
                    PadShape::Poly { .. } => {}
                }
            }
        }
        for v in &self.vias {
            let w = format!("via {}", v.uuid);
            net(&w, v.net)?;
            v.layers.iter().try_for_each(|&l| layer(&w, l))?;
            pos(&w, v.d)?;
        }
        for k in &self.kept {
            let w = format!("kept item {}", k.uuid);
            net(&w, k.net)?;
            layer(&w, k.layer)?;
            pos(&w, k.width)?;
        }
        for c in &self.copper_shapes {
            let w = format!("copper shape {}", c.uuid);
            net(&w, c.net)?;
            layer(&w, c.layer)?;
        }
        for k in &self.keepouts {
            k.layers.iter().try_for_each(|&l| layer(&format!("keepout {}", k.name), l))?;
        }
        for p in &self.pours {
            let w = format!("pour {}", p.uuid);
            net(&w, p.net)?;
            p.layers.iter().try_for_each(|&l| layer(&w, l))?;
        }
        for (&n, r) in &self.rules.per_net {
            let w = format!("rules of net {n}");
            net(&w, n)?;
            if r.clearance < 0 || r.width < 0 || r.via_d < 0 {
                return Err(format!("model json: {w} has a negative clearance, width or via size"));
            }
        }
        Ok(())
    }

    fn flip_y(&mut self) {
        for p in &mut self.pads {
            p.center.flip();
            for sh in p.shapes.values_mut() {
                if let PadShape::Poly { pts } = sh {
                    pts.iter_mut().for_each(Pt::flip);
                }
            }
        }
        for v in &mut self.vias {
            v.at.flip();
        }
        for k in &mut self.kept {
            k.prim = flip_track(k.prim);
        }
        for c in &mut self.copper_shapes {
            c.poly.iter_mut().for_each(Pt::flip);
        }
        for m in &mut self.mask_openings {
            m.poly.iter_mut().for_each(Pt::flip);
        }
        for p in &mut self.pours {
            for f in &mut p.fills {
                f.outer.iter_mut().for_each(Pt::flip);
                for h in &mut f.holes {
                    h.iter_mut().for_each(Pt::flip);
                }
            }
        }
        for h in &mut self.holes {
            h.at.flip();
        }
        for o in &mut self.outline {
            *o = flip_track(*o);
        }
        for k in &mut self.keepouts {
            k.poly.iter_mut().for_each(Pt::flip);
        }
        for r in &mut self.rules.clearance_regions {
            r.poly.iter_mut().for_each(Pt::flip);
        }
        for d in &mut self.dangling_ends {
            d.end.flip();
            d.direction[1] = -d.direction[1];
        }
    }

    /// Pad skeleton for `layer` (math frame); falls back to any layer's shape.
    pub fn skeleton(&self, pad: &Pad, layer: u32) -> Skeleton {
        let c = pad.center.to_vec2();
        let rot = pad.rotation_deg.to_radians();
        let shape = pad.shapes.get(&layer).or_else(|| {
            pad.layers
                .iter()
                .find_map(|l| pad.shapes.get(l))
                .or_else(|| pad.shapes.values().next())
        });
        let Some(shape) = shape else {
            return Skeleton::Point { p: c, r: 0.0 };
        };
        match shape {
            PadShape::Circle { d } => Skeleton::circle(c, *d as f64),
            PadShape::Rect { w, h } => Skeleton::rect(c, *w as f64, *h as f64, rot),
            PadShape::RoundRect { w, h, rc } => {
                Skeleton::round_rect(c, *w as f64, *h as f64, *rc as f64, rot)
            }
            PadShape::Oval { w, h } => Skeleton::oval(c, *w as f64, *h as f64, rot),
            PadShape::Poly { pts } => poly_skeleton(pts, c),
        }
    }

    /// `max(item net clearance, pad net clearance, pad local clearance)`, nm;
    /// an NPTH pad also charges `hole_clearance` ([`BoardModel::pad_own_clearance`]).
    pub fn required_clearance(&self, net: i32, pad: &Pad) -> f64 {
        let r = &self.rules;
        r.clearance_of(net)
            .max(r.clearance_of(pad.net))
            .max(pad.local_clearance.unwrap_or(0))
            .max(self.npth_hole_clearance(pad)) as f64
    }

    /// `hole_clearance` for an NPTH pad, else 0, nm. An NPTH pad is a net-0 copper shape *and*
    /// a drilled hole at the same centre, so the CDT vertex (one per position) can carry only
    /// one of the two anchors; the pad anchor must therefore charge the larger clearance
    /// itself, in every stage (graph capacity, search, sketch / taut, relax, Checker).
    /// O(1).
    pub fn npth_hole_clearance(&self, pad: &Pad) -> i64 {
        if pad.attr == PadAttr::Npth {
            self.rules.hole_clearance
        } else {
            0
        }
    }

    /// Own clearance of a pad's copper as an obstacle: `max(pad local clearance, `net_clr`, NPTH
    /// hole clearance)`, nm. The one helper behind `ObstacleSet::build` and `Checker::new`.
    /// O(1).
    pub fn pad_own_clearance(&self, pad: &Pad, net_clr: f64) -> f64 {
        (pad.local_clearance.unwrap_or(0) as f64)
            .max(net_clr)
            .max(self.npth_hole_clearance(pad) as f64)
    }
}

/// Layers a via occupies: both outer layers listed → every board layer; else the listed ones.
pub fn via_layers(listed: &[u32], all: &[u32]) -> Vec<u32> {
    if listed.contains(&0) && listed.contains(&2) {
        all.to_vec()
    } else {
        listed.to_vec()
    }
}

impl BoardModel {
    /// The name of net `code` (None: the model has no such net). O(nets).
    pub fn net_name(&self, code: i32) -> Option<&str> {
        self.nets.iter().find(|n| n.code == code).map(|n| n.name.as_str())
    }

    /// Every layer id the model mentions, sorted.
    pub fn all_layer_ids(&self) -> Vec<u32> {
        let mut set: std::collections::BTreeSet<u32> = self.layers.iter().map(|l| l.id).collect();
        set.extend(self.pads.iter().flat_map(|p| p.layers.iter().copied()));
        set.extend(self.kept.iter().map(|k| k.layer));
        set.extend(self.vias.iter().flat_map(|v| v.layers.iter().copied()));
        set.extend(self.copper_shapes.iter().map(|c| c.layer));
        set.extend(self.keepouts.iter().flat_map(|k| k.layers.iter().copied()));
        set.into_iter().collect()
    }

    /// Nets bridged by the net tie footprint `ref_`.
    pub fn tie_nets_of(&self, ref_: &str) -> Vec<i32> {
        self.net_ties
            .iter()
            .filter(|t| t.ref_ == ref_)
            .flat_map(|t| t.nets.iter().flatten().copied())
            .collect()
    }

    /// The other pads of pad `pi`'s footprint that belong to a net-tie group, when that
    /// footprint is a net tie (KiCad `FOOTPRINT::MapPadNumbersToNetTieGroups` ≥ 0), as indices
    /// into `pads`. Empty for every pad of an ordinary footprint. O(T) for an ordinary
    /// footprint, O(T + P) for a net-tie footprint (T net ties, P pads).
    pub fn tie_group_pads_of(&self, pi: usize) -> Vec<usize> {
        let p = &self.pads[pi];
        if !self.net_ties.iter().any(|t| t.ref_ == p.ref_) {
            return Vec::new();
        }
        (0..self.pads.len())
            .filter(|&j| {
                j != pi && self.pads[j].ref_ == p.ref_ && self.pads[j].net_tie_group.is_some()
            })
            .collect()
    }

    /// Nets (other than its own) for which pad `pi` is no obstacle in the routing model: the
    /// nets of tie-group pads of the same net-tie footprint whose copper touches or overlaps
    /// `pi`'s on a shared layer ("fused" tie pads).
    ///
    /// KiCad 10 (`DRC_ENGINE::IsNetTieExclusion`, verified with kicad-cli 10.0.8 in task NT,
    /// `engine/tests/net_tie.rs`) allows a track of net N to collide with a pad of a net-tie
    /// footprint only where the collision lies inside a tie-group pad of net N of that
    /// footprint. That needs the two pads to overlap; a gapped tie pad (a 3-pad solder jumper, 0.3 mm gap)
    /// is an ordinary obstacle for the other tied net. For fused pads the routing model exempts
    /// the whole pad (a track ending in its own pad cannot keep clearance from the fused
    /// neighbour); the exact rule is enforced by `Checker` (self-check), which rejects a
    /// collision outside the own pad. O(T + P + k · v²) for k tie-group pads of v vertices.
    pub fn pad_fused_tie_nets(&self, pi: usize) -> Vec<i32> {
        let p = &self.pads[pi];
        let mut nets: Vec<i32> = Vec::new();
        for j in self.tie_group_pads_of(pi) {
            let q = &self.pads[j];
            if q.net == 0 || q.net == p.net || nets.contains(&q.net) {
                continue;
            }
            let fused = p.layers.iter().filter(|l| q.layers.contains(l)).any(|&l| {
                crate::geom::skeleton_gap(&self.skeleton(p, l), &self.skeleton(q, l)) <= 0.0
            });
            if fused {
                nets.push(q.net);
            }
        }
        nets.sort_unstable();
        nets
    }

    /// Drilled pad index by hole position (a PTH hole belongs to its pad).
    pub fn pad_by_hole(&self) -> HashMap<Pt, usize> {
        let mut m = HashMap::new();
        for (i, p) in self.pads.iter().enumerate() {
            if p.drill.is_some() {
                m.insert(p.center, i);
            }
        }
        m
    }
}

fn poly_skeleton(pts: &[Pt], c: Vec2) -> Skeleton {
    let mut v: Vec<Vec2> = pts.iter().map(|p| p.to_vec2()).collect();
    match v.len() {
        0 => Skeleton::Point { p: c, r: 0.0 },
        1 => Skeleton::Point { p: v[0], r: 0.0 },
        2 => Skeleton::Seg {
            s: crate::geom::Seg { a: v[0], b: v[1] },
            r: 0.0,
        },
        n => {
            // The Y flip reverses the winding; `Skeleton::Poly` needs counter-clockwise.
            let area2: f64 = (0..n).map(|i| v[i].cross(v[(i + 1) % n])).sum();
            if area2 < 0.0 {
                v.reverse();
            }
            Skeleton::Poly { pts: v, r: 0.0 }
        }
    }
}

/// `"U1.3"` pad reference.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PadRef {
    pub ref_: String,
    pub number: String,
}

impl TryFrom<String> for PadRef {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        match s.rsplit_once('.') {
            Some((r, n)) if !r.is_empty() && !n.is_empty() => Ok(PadRef {
                ref_: r.to_string(),
                number: n.to_string(),
            }),
            _ => Err(format!("bad pad reference {s:?} (expected REF.NUMBER)")),
        }
    }
}

impl From<PadRef> for String {
    fn from(p: PadRef) -> String {
        format!("{}.{}", p.ref_, p.number)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scope {
    pub nets: Vec<String>,
    pub netclasses: Vec<String>,
    pub pads: Vec<PadRef>,
    /// Via uuids (model vias) selected as terminals.
    pub vias: Vec<String>,
    pub footprints: Vec<String>,
    /// Polygon in the KiCad frame; `None` = no area limit.
    pub area: Option<Vec<Pt>>,
}

impl Scope {
    /// No selector is set (no filter is part of the scope).
    pub fn is_whole_board(&self) -> bool {
        self.nets.is_empty()
            && self.netclasses.is_empty()
            && self.pads.is_empty()
            && self.vias.is_empty()
            && self.footprints.is_empty()
            && self.area.is_none()
    }

    /// Whether the pad is selected by `pads` / `footprints`. Net, netclass and area
    /// selectors need data a `Pad` does not carry and are resolved by the caller.
    pub fn selects_pad(&self, pad: &Pad) -> bool {
        if self.is_whole_board() {
            return true;
        }
        self.footprints.contains(&pad.ref_)
            || self
                .pads
                .iter()
                .any(|p| p.ref_ == pad.ref_ && p.number == pad.number)
    }
}

/// One choice option of [`Options`] (OP-8): a serde enum whose JSON form is the snake_case
/// variant name, so an unknown value fails [`Options::from_json`] loudly (fail fast) instead of
/// picking an arm silently. The variant marked `#[default]` is the engine default.
macro_rules! choice {
    ($(#[$m:meta])* $name:ident { $($(#[$vm:meta])* $v:ident),* $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $($(#[$vm])* $v,)*
        }

        /// The option's JSON value (the `topor.toml` word), for messages.
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                match serde_json::to_value(self) {
                    Ok(serde_json::Value::String(s)) => f.write_str(&s),
                    _ => Err(std::fmt::Error),
                }
            }
        }
    };
}

choice!(
    /// `[run] timeout_mode` ([`Options::timeout_mode`]).
    TimeoutMode { #[default] Soft, Hard });
choice!(
    /// `[run] timeout_scope` ([`Options::timeout_scope`]).
    TimeoutScope { #[default] Optimizing, All });
choice!(
    /// `[search] dangling_ends` ([`Options::dangling_ends`]).
    DanglingEnds { #[default] Continue, Fixed, Drop });
choice!(
    /// `[planes] signals`, `[drawing] any_angle`, `[drawing] acute`: priced or not allowed.
    Permit { #[default] Costly, Forbidden });
choice!(
    /// `[planes] stitch_lattice` ([`Options::stitch_lattice`]).
    StitchLattice { #[default] Staggered, Straight });
choice!(
    /// `[planes] share_vias` ([`Options::plane_share_vias`]).
    ShareVias { #[default] OutsideBga, Never, Always });
choice!(
    /// `[planes] fanout` ([`Options::plane_fanout`]).
    Fanout { #[default] Auto, All, AtRisk, Never });
choice!(
    /// `[search] net_tree` ([`Options::net_tree`]).
    NetTree { #[default] Free, Fixed });
choice!(
    /// `[search] length` ([`Options::search_length`]).
    SearchLength { #[default] Taut, Even });
choice!(
    /// TW3 `[optimize] restart` ([`Options::restart`]; D7; Polubasov 2010 «Многовариантная
    /// оптимизация»: "TopoR periodically stops working on the current variant and picks a variant
    /// from the table at random").
    Restart {
        /// TW3 hybrid (lead 2026-11-18, the default): a stall (`restart_after` cycles without a gain
        /// of the run's own pick, main's trigger, no cycle floor) restarts through the shared table;
        /// the periodic re-lay check stays as the backstop (with its `restart_min_cycles` floor).
        #[default]
        Hybrid,
        /// Periodic on the re-lay work clock: see [`crate::topo::optimise::optimise`].
        Periodic,
        /// After `restart_after` cycles without a gain of the run's own pick (the rule before TW3).
        Stall,
        /// Never.
        Off,
    });
choice!(
    /// `[optimize] loop_judge` ([`Options::loop_judge`]).
    LoopJudge { #[default] Local, Global });
choice!(
    /// `[search] crossing_vias` ([`Options::crossing_vias`]).
    CrossingVias { #[default] Crossing, Via });
choice!(
    /// `[optimize] objective` ([`Options::objective`]).
    ObjectiveKind { #[default] LengthVias, Area });
choice!(
    /// `[optimize] pick` ([`Options::pick`]).
    Pick { #[default] Best, Errors, Shortest, Vias, ErrorsWeighted, ErrorsViasLength });
choice!(
    /// `[vias] site_window` ([`Options::via_site_window`]).
    ViaSiteWindow { #[default] Farthest, Taut });
choice!(
    /// `[drawing] style` ([`Options::draw_style`]).
    DrawStyle { #[default] Octilinear, Smooth });
choice!(
    /// `[drawing] realise` ([`Options::realise`]).
    Realise { #[default] Erbs, Sequential });
choice!(
    /// TW2 (`[drawing] erbs_conflict_keep`, [`Options::erbs_conflict_keep`]): which bands of a
    /// conflict component are kept when the joint check finds two bands of different nets too close.
    /// - `Tier`: the most kept bands of the highest priority tier, then of the next one.
    /// - `Count`: the most kept bands over all tiers.
    ///
    /// Ties go by the yield rank: route order, the user rule "priority tier, then thick to thin, then
    /// short to long". D12: in the ERBS drawing the sort only says who yields.
    KeepMode { #[default] Tier, Count });
choice!(
    /// first-draw-45 P3 (`[drawing] octi_order`, [`Options::octi_order`]): how the drawing orders the
    /// wires of the ERBS.
    OctiOrder {
        /// The bend relation (`topo::erbs::precedes`) plus the sweep relation
        /// (`topo::erbs::sweep_scores`); a cycle is broken at the wire with the fewest unmet
        /// predecessors. Fixes K5-type bundles; with P4 it draws long-chord pin-row bundles (U6) as
        /// one parallel bundle. The default (first-draw-45 r9, lead decision on the r8 ladder).
        #[default]
        Sweep,
        /// The bend relation only, a cycle broken at the earliest wire of the given order.
        Bends,
    });
choice!(
    /// `[vias] relocate_cost` ([`Options::via_relocate_cost`]).
    ViaRelocateCost { #[default] Graded, Maximin });
choice!(
    /// `[drawing] grid_snap` ([`Options::grid_snap`], [`crate::topo::gridsnap`]).
    GridSnap {
        /// No grid price and no grid nodes: the copper is exactly the copper without the feature.
        #[default]
        Off,
        /// Grid nodes only in a second octilinear pass, when the first one leaves an any-angle stretch
        /// or a forced violation (the "last spacing fallback", user 2026-11-17).
        Fallback,
        /// Grid nodes and the grid price in every octilinear pass.
        Prefer,
    });
choice!(
    /// `[capacity] mixed_clearance` ([`Options::mixed_clearance`]).
    MixedClearance { #[default] Conservative, Pairwise });
choice!(
    /// `[vias] site_price` ([`Options::via_site_price`]).
    ViaSitePrice { #[default] Off, Graded });
choice!(
    /// `[vias] size` ([`Options::via_size`]).
    ViaSize { #[default] NetClass, BoardMin });

choice!(
    /// `[run] stop_after` ([`Options::stop_after`]): `""` (default) = the full run, `"plan"` = stop
    /// after the first cycle's plan.
    StopAfter {
        #[default]
        #[serde(rename = "")]
        Full,
        Plan,
    });

/// PL-11 / OP-17: the switches for tests and debugging only, in one place ([`Options::test`];
/// engine only, no `topor.toml` key; JSON `"test": {...}`). All off by default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TestOpts {
    /// `fuzz_items` (`crate::fuzz`) emits its items without the engine's self check (the fuzz
    /// gate's control test); `route()` does not read it.
    pub skip_self_check: bool,
    /// Every refinement runs the serial in-place reference loop the lane executor is tested
    /// against (`LayerParams::cap_reference`).
    pub refine_reference: bool,
    /// Every refinement epoch evaluates at least this many candidates, also past a kept one
    /// ([`crate::topo::refine_par::lanes::with_window`]); 0 = off.
    pub refine_test_window: usize,
    /// The drawing's first units start late ([`crate::topo::par`] reverse hook), so with
    /// several lanes they finish last; the copper must not change.
    pub draw_test_reverse: bool,
    /// Every row of the variant table a run gets is drawn in a draw-only round (TW3), so that
    /// path is compared with the in-round drawing of the same row (was the env hook
    /// `TOPO_TW3_DRAWONLY`).
    pub draw_test_drawonly: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// Extra distance on top of every clearance during search and drawing (nm); 0 (default) =
    /// exactly the design rule, which KiCad's DRC accepts.
    pub margin_nm: i64,
    /// Wall-clock budget of the run in seconds (engine default 600 s = the plugin's `[run] timeout_s`,
    /// user 2026-12-04; test_config_docs pins the two equal); `0.0` disables the timeout (the stop rule
    /// and the iteration cap still end the run).
    pub wall_clock_s: f64,
    /// M2.TL (`[run] timeout_mode`, user 2026-11-13): what the time limit does in the
    /// topological core. `"soft"` (default): when the limit is reached the step that runs (the
    /// initial routing P2-P4, a TopoR loop cycle, or the drawing) finishes, its plan is kept as a variant, no new step starts and the best kept
    /// variant is drawn; the time past the limit is reported (`RouteResult::limit`). Cancel / OK
    /// stops at once. `"hard"`: every step stops at the limit; a step cut there leaves the
    /// connections it had not reached unrouted, a TopoR loop cycle cut there is not kept (close to
    /// the behaviour before M2, not the same: Cancel in P2-P4 and draw once hold in both modes).
    pub timeout_mode: TimeoutMode,
    /// time-limit-fix r2 (`[run] timeout_scope`, user 2026-11-22: "3600 s = 3600 s optimizing, the
    /// drawing afterwards is constant for a board so doesn't count"): what the time limit counts.
    /// `"optimizing"` (default): the optimizing phase only, the initial routing and the TopoR loop
    /// of every run (drawing rounds inside the loop count); the final drawing of the picked
    /// variants after the loop is not counted and the limit no longer applies to it (nothing cut,
    /// `timeout_overrun_s` does not act there; `drawing_grace_s` bounds only its optional passes, at
    /// the run's start + the limit + the grace, draw-bound 2026-12-02). `"all"`: the limit also counts
    /// the final drawing, as before 2026-11-22 (the hard limit, the overrun cap and
    /// `drawing_grace_s` act there).
    pub timeout_scope: TimeoutScope,
    /// F3 `[run] timeout_overrun_s` (user 2026-11-13): seconds past `wall_clock_s` after which the
    /// soft limit acts as the hard one (the step that runs is cut, the kept plan is drawn in full,
    /// a loud warning). JSON: `"auto"` (default) = equal to `wall_clock_s`, so a direct engine
    /// call (`route`, `route_async`, the harness) takes at most twice its limit plus the drawing
    /// of one plan; a number = that many seconds; `0`, a negative number or `"none"` = no cap (the
    /// KiCad dialog passes 0: Cancel stops a run there). In Rust "auto" is [`OVERRUN_AUTO`]; read
    /// the cap through [`Options::overrun_cap_s`]. The engine's wall clock only: the plugin's CPU
    /// clock caps on its own (`RouteJob.harden`). It never changes `wall_clock_s`.
    #[serde(with = "overrun_cap")]
    pub timeout_overrun_s: f64,
    /// `[run] limit_grace_s`: with the soft time limit, seconds past the limit that the TopoR loop
    /// step (its cycle, down to the single move) may still run. Past it the step stops at its next
    /// check, the cycle it was in is not kept, the best variant so far is drawn and the wait is
    /// reported (`TIME_LIMIT_WAIT`). `0` = stop at the next check; negative = no bound. Never
    /// changes the order of the moves (only read once the limit has passed).
    pub limit_grace_s: f64,
    /// `[run] drawing_grace_s`: with the soft time limit, seconds the drawing may run past the later
    /// of the limit and its own start before its optional passes (ERBS, whose
    /// stretches then draw the sequential way) stop. Every wire is drawn whatever the value (never
    /// drop); the pour stitching is never cut by it. `0` = they stop at their first check past the
    /// limit; negative = no bound. Read only once the limit has passed, or (draw-bound, user
    /// 2026-12-02) in the final drawing off the clock (`timeout_scope = "optimizing"`), where its
    /// optional passes stop at the run's start + the limit + this. Default 300 s.
    pub drawing_grace_s: f64,
    /// P2: a path longer than this factor times the straight distance of its connection is a
    /// detour; the connection is searched again with cheaper crossings and layer fixings (the
    /// cheapest last). `<= 0` = off.
    pub detour_factor: f64,
    /// Social factors (`topor.toml [factors]`): weight, scope and report level per factor name,
    /// used by the topological core (`topo::factors`).
    pub factors: crate::topo::factors::FactorConfig,
    /// `[optimize] seed`: seeds the fluctuating coefficients; run k of the best-of-N runs uses a
    /// seed derived from it. Default 0 = the schema default the plugin sends (user D8 2026-12-04).
    pub seed: u64,
    /// What to route ([`Scope`]: pads, nets, area), built per run by the plugin from the KiCad
    /// selection (`plugin/topor/scope.py`); the default (empty) = the whole board.
    pub scope: Scope,
    /// Test and debug switches ([`TestOpts`]); JSON `"test": {...}`.
    pub test: TestOpts,
    /// The warnings of [`Options::from_json`] (a removed key, ignored); [`crate::route::route_with`]
    /// puts them in the result. Not an option (never read from or written to JSON).
    #[serde(skip)]
    pub load_warnings: Vec<String>,
    /// Router (A14, `topor.toml [search] dangling_ends`): what a connection that starts at the free
    /// end of a hand-started track does. `"continue"` (default): the new copper leaves the end
    /// along the hand direction (G1); `"fixed"`: M3 behaviour, the end is
    /// a fixed point and the new copper may leave at any angle; `"drop"`: the plugin rips the
    /// dangling stubs of the nets in scope before the run (the engine then sees none and routes
    /// from the pads; for the engine it behaves like `"fixed"`).
    pub dangling_ends: DanglingEnds,
    /// Topological core (`topor.toml [planes] signals`): `"costly"` (default) lets signal copper
    /// use the plane layers at the `plane_signal` / `plane_cut` prices; `"forbidden"` keeps
    /// signals off them (only the routable layers are signal layers).
    pub plane_signals: Permit,
    /// Router (A10): when non-empty only these drills (nm) are used for the *alternative* via
    /// sizes (the pre-defined vias); the net's own class via is never dropped.
    pub allowed_drills_nm: Vec<i64>,
    /// Router (A10): allow via sites inside the net's own SMD pads (fab must fill and cap).
    pub via_in_pad: bool,
    /// Router (0.4.2): a terminal whose pour has fills only on plane (non-routed) layers is
    /// joined by a through via onto the plane at the nearest via site of its copper (with
    /// `via_in_pad` the pad's own sites are the nearest). False: such a
    /// connection fails with "terminal not on any routable layer".
    pub plane_vias: bool,
    /// Net name -> priority tier `1..=4` (1 routed first and cheapest per length, 4 last; read by
    /// the decomposition, `decompose.rs`). Overrides the inferred tier (wide net 2, else 3).
    /// The plugin builds it from `@N` marker > `topor_pN` netclass > `[nets] priority` (1..3) and
    /// power-by-name (2); its numbers are the engine tiers 1:1. Values outside `1..=4` are
    /// ignored with a warning. Empty = inference.
    pub net_priority: BTreeMap<String, u8>,
    /// Do-not-touch nets (names, already expanded): never decomposed, never routed; their copper
    /// stays a fixed obstacle; `NetRouteReport.status == "excluded"`.
    pub exclude_nets: Vec<String>,
    /// Ignored pads (`REF.NUMBER`): removed from the model before routing (no terminal, no
    /// obstacle); each is reported as a `ConnReport` with `status == "ignored"`,
    /// `reason == "pad outside board"`.
    pub ignore_pads: Vec<PadRef>,
    /// Per-net pour override: `true` = treat the net as pour-served (only pour completion edges
    /// to its pour; pour-less / fill-less nets get no connections), `false` = route it as a
    /// signal net even if it has a pour (the pour is not used to join pads). Absent = automatic.
    pub pour_served: BTreeMap<String, bool>,
    /// Router (NX, `topor.toml [search] neck_to_pad`): an exit stub may be narrower than the net
    /// width (down to the effective minimum track width) when the full width does not fit out of
    /// the pad ("necking"); the rest of the connection keeps the net width.
    pub neck_to_pad: bool,
    /// Topological core (S2c, `topor.toml [vias] offset_sites`): besides the sample points of the
    /// via interval's triangles, also try the via's offset corners of nearby pads and copper.
    pub via_offset_sites: bool,
    /// Topological core (radii-m3-clear, `topor.toml [vias] reach_price`): when the drawing searches a
    /// via site (the plan's own site not free), each candidate in the plan's class also pays the
    /// graded clearance violations of the straight reach from the plan's path to it
    /// ([`crate::topo::draw::Drawer::via_reach`]); the class test itself always applies. Default
    /// false (user 2026-11-17) until the plan's via-site room check (VS-PLAN) is fixed: measured on
    /// qmtech, the price re-picks in-class sites board-wide (+26 DRC seq).
    pub via_reach_price: bool,
    /// M-B2 (`[optimize] crossing_rules`): the planner looks for the crossing patterns that force
    /// vias and over-full passages (a trace wrapped around another net's terminal = ordinary
    /// clinch / half-loop, a crossing that cannot be layered, a pair crossing twice) and re-plans
    /// the two traces locally in the other order (Luzin & Popov 2012; Polubasov 2010), kept when
    /// the plan gets better.
    pub crossing_rules: bool,
    /// TW7 part D (`[factors] detour`): per connection, the length coefficient of its next re-lay
    /// in the TopoR loop is raised by `1 + detour * (r - 1)^2`, `r` = its projected length over
    /// the straight distance at the cycle's start (Polubasov 2010 «Перекладка»: per-wire
    /// coefficients from the quality of its path; graded, no threshold). 0 (default) = off.
    pub detour_k: f64,
    /// Topological core (S3, `topor.toml [search] reroute_rounds`): most rounds of negotiated
    /// rip-up-and-reroute after the first layer assignment (0 = off).
    pub reroute_rounds: usize,
    /// Topological core (D4, `topor.toml [planes] stitch_islands`): after routing, a piece of a
    /// pour net's copper that the routed copper cut off from the rest of its pour (an island of
    /// the estimated refill holding a pad or via of the net, or a pad whose thermal spokes are all
    /// cut) gets a via into the pour on another layer, or a short stub, near its pad.
    pub stitch_islands: bool,
    /// Topological core (`topor.toml [planes] join_islands`, user 2026-11-12, default true): with
    /// `stitch_islands`, a cut-off piece of a pour net's copper that holds no pad (an island the
    /// zone keeps, e.g. remove islands = never) and that no stitch via can reach gets a short
    /// track of the net width from the nearest pad of the net that is connected to the rest of its
    /// net, into the island, so the island is no longer isolated copper; its end stands at least
    /// w/2 + the zone's minimum width deep in the island; priced length x (1 + (d / 3 mm)^2), d
    /// = distance from the pad's edge ([`crate::topo::stitch::join_price`]), no cutoff, a warning
    /// beyond 3 mm. False: such an island is only reported.
    pub plane_join_islands: bool,
    /// stitch-vias (`topor.toml [planes] stitch_min_vias`, default 2, lead 2026-11-21: redundancy):
    /// the vias a cut-off pour piece (class 1), a dropped island (class 2) or a thinly connected
    /// core (class 3) gets at least, where room allows; more by area, one per `stitch_pitch_x_nm` · `stitch_pitch_y_nm`.
    pub stitch_min_vias: usize,
    /// pad-pour-via (`topor.toml [planes] stitch_dogbone`, default true, user 2026-11-22): a pour
    /// pad whose thermal spokes are all cut and that no straight pad stub reaches gets a dog-bone:
    /// a stub out along its axis (straight, or with one 45 or 90 degree leg) to a via of the net
    /// class (or an existing via of its net) standing in solid fill of the net on another layer
    /// ([`crate::topo::stitch`]). False: such a pad is only reported.
    pub stitch_dogbone: bool,
    /// stitch-vias (`[planes] stitch_per_area`, default true): a piece gets one via per
    /// x · y lattice cell of its area on top of `stitch_min_vias`; false = `stitch_min_vias` only.
    pub stitch_per_area: bool,
    /// stitch-vias (`[planes] stitch_pitch_x_mm` / `stitch_pitch_y_mm`, default 5 mm each, about
    /// lambda_g/20 at 1.5 GHz in FR4; user 2026-11-22 "a setting for x space and y space in mm"):
    /// the stitching lattice spacing along x and y (each rounded to 0.05 mm) from the board's grid
    /// origin; one via per x · y of a piece's area; sqrt(x · y) is the value of a via of classes
    /// 2-4 against its site price.
    pub stitch_pitch_x_nm: i64,
    pub stitch_pitch_y_nm: i64,
    /// stitch-vias (`[planes] stitch_lattice`, default `"staggered"`; user 2026-11-22 "straight or
    /// staggered"): `"staggered"` shifts every other lattice row by half the x spacing.
    pub stitch_lattice: StitchLattice,
    /// stitch-vias (`[planes] stitch_on_grid`, default true; user 2026-11-22 "the vias should use
    /// that as well"): the stitching vias stand on the user's KiCad via grid (`grid_via_nm`, else
    /// `grid_track_nm`, from `grid_origin_nm`), the lattice pitch a multiple of it; independent of
    /// `grid_snap`. No grid known = as off (the plugin warns).
    pub stitch_on_grid: bool,
    /// stitch-vias round 5 (`[planes] stitch_nudge_mm`, default 0; user 2026-11-22: "looks like
    /// random placement"): how far a stitching via whose board-lattice point is blocked (no room,
    /// or the checker refuses it) may move along the via grid, nm, priced 2 x the distance on top
    /// of its site cost (graded, cheapest first). 0 = the blocked lattice point is dropped; a via
    /// never moves to an arbitrary raster point. The minimum per piece (`stitch_min_vias`) is kept
    /// at the piece's extremities either way.
    pub stitch_nudge_nm: i64,
    /// stitch-vias class 2 (`[planes] stitch_dropped`, default true, lead 2026-11-21): an island
    /// of a pour that KiCad's island removal would drop (no pad, via or track of its net) and of
    /// at least pitch²/4 gets stitching vias into solid pour of its net on another layer, so its
    /// copper stays.
    pub stitch_dropped: bool,
    /// stitch-vias class 3 (`[planes] stitch_thin_mm`, default 1 mm, 0 = off): a part of a pour
    /// island that a neck narrower than this separates from the rest and that holds no via or
    /// through-hole pad of the net gets stitching vias.
    pub stitch_thin_nm: i64,
    /// stitch-vias class 4 (`[planes] stitch_area`, default false): classic area stitching, a via
    /// on every lattice site of a pour farther than the pitch from every via of its net.
    pub stitch_area: bool,
    /// Topological core (4.4, `topor.toml [planes] terminals`, user rule 2026-11-10): an own-net
    /// pour is a terminal of its net like a pad, which may carry vias. Only fill connected to the
    /// rest of its net before the run (the main component of [`crate::pourcheck`] on the board as
    /// given) counts: a stub never ends in a cut-off island. A plane pad that no stub serves is
    /// wired to its net's connected fill (a far terminal), ending where the path search first
    /// reaches it (user 2026-11-12: routing over a connected pour has no length), instead of to
    /// another pad of its net. False: stubs into any fill, other pads joined pad to pad (before 4.4).
    pub plane_terminals: bool,
    /// Topological core (4.4, `topor.toml [planes] share_vias`, default `"outside_bga"`): whether
    /// a plane pad's stub may end on own-net copper already on the plane (another pad's stub via,
    /// an existing through via in the fill) instead of a via of its own; a stub via that other
    /// stubs share moves to where their stubs are shortest together. `"outside_bga"` (user
    /// 2026-11-13: "no shared vias under bga chips, shared vias are okay outside of BGA
    /// footprints"; 2026-11-13 for the balls: "sharing only when not possible in any other way,
    /// usually there is a good reason multiple balls are assigned for the same net"): a share
    /// where the pad or the via is a ball of a ball-grid footprint
    /// ([`crate::topo::planes::bga_footprints`], by membership) is a last resort priced
    /// [`Options::plane_bga_share_cost`] and warned per via; other pads (also parts under a BGA)
    /// share freely; `"never"` (the 2026-11-12 rule: a shared
    /// via conducts heat worse, makes single-via current paths and adds inductance towards the
    /// power pins); `"always"`.
    pub plane_share_vias: ShareVias,
    /// Topological core (`topor.toml [planes] bga_refs`, default empty): overrides of the BGA
    /// detection behind `plane_share_vias = "outside_bga"` ([`crate::topo::planes::bga_footprints`]):
    /// "REF" counts footprint REF as a BGA (its whole pad box), "-REF" never.
    pub plane_bga_refs: Vec<String>,
    /// Topological core (`topor.toml [planes] bga_share_cost`, default 100): the extra price, in
    /// `via` prices, of a plane stub ending on a shared via where the pad or the via is a BGA
    /// ball's (under `plane_share_vias = "outside_bga"`). High: a ball shares only where no own
    /// via site is within reach; each such via gets a warning.
    pub plane_bga_share_cost: f64,
    /// pour-pads (`topor.toml [planes] fanout`, default `"auto"`, user 2026-12-05/06): which pads of a
    /// pour net get their own fan-out stub + via although the fill already joins them. A *fan-out
    /// pad* has a fill of a same-net pour below it (on a layer the pad has no copper on, covering
    /// the pad's centre), so the via lands in it; pads without one keep the fill's join. `all`:
    /// every fan-out pad; `at_risk`: only pads at risk (a pin row: a 3+ pad footprint with a
    /// foreign-net pad of it closer than one via diameter + 2 clearances; or other parts' foreign-net
    /// pads within that reach on both sides; lead 2026-12-06); `never`: none (only pads the fill does not reach
    /// get a stub, as before); `auto`: `all` with 4+ copper layers, else `never` (user 2026-12-06,
    /// vfy F6: on 2 layers the vias take the bottom layer's signal room, esp and wiccon-2023 got
    /// knock-on DRC; until root-causes action 9 prices fan-out blocking;
    /// [`crate::decompose::fanout_mode`]).
    pub plane_fanout: Fanout,
    /// pour-pads (`topor.toml [planes] fanout_exit_cost`, default 100): price, in `via` prices, of a
    /// plane stub's via or stub reaching fully into a signal pad's exit rectangle (graded by depth).
    pub plane_fanout_exit_cost: f64,
    /// pour-pads (`topor.toml [planes] fanout_side_mm`, default 0.5): price, in mm of stub, of a
    /// fan-out pad's via off a 2-pad part's pad along its long axis instead of off its long side
    /// (graded by angle; fan-out pads only since r6, so not under `fanout = never`).
    pub plane_fanout_side_mm: f64,
    /// pour-pads (`topor.toml [planes] fanout_share_excess`, default 1): price, in `via` prices per
    /// mm, of a fan-out pad's stub to a shared via beyond the length of its own via site's stub.
    pub plane_fanout_share_excess: f64,
    /// pour-pads r3 (`topor.toml [planes] fanout_course_cost`, default 0 = off since r4; action 9 decides on or delete): price, in `via` prices, of a
    /// plane stub's via or stub lying fully on a signal pin's straight fan-out course at its pad
    /// (graded by depth and by distance along the course).
    pub plane_fanout_course_cost: f64,
    /// fanout-via-size (`topor.toml [planes] small_via_mm`, default 2): price, in mm of stub per mm of
    /// via diameter below the net class via, of a plane stub's smaller Board Setup via.
    pub plane_small_via_mm: f64,
    /// `topor.toml [output] cleanup_safe`: the written copper is made stable under KiCad's Edit ->
    /// Cleanup Tracks & Vias ([`crate::topo::tidy`]): no null, duplicate or in-pad segments, T
    /// junctions as exact vertices, collinear segments merged.
    pub cleanup_safe: bool,
    /// Topological core (D5, `topor.toml [search] net_tree`): `"free"` = a connection joins the
    /// two parts of its net's routed copper it connects, at any pad of them or at a branch point
    /// (T-junction) on one of their routed traces, so the net's tree follows the routing;
    /// `"fixed"` = pad to pad as the decomposition planned (no branch points).
    pub net_tree: NetTree,
    /// Topological core (shopping list 4.2, `topor.toml [search] steiner`): free points on a 2 mm
    /// grid in the open areas of the projection (Steiner points: junction candidates for a branch
    /// point on a trace, and extra triangulation vertices). `false` (default) = the projection's
    /// vertices are the fixed items only (pads, vias, keepouts, copper graphics, outline, cuts), as
    /// TopoR builds it (Polubasov 2010); a net's tree then joins pad to pad or through a pad
    /// already on a trace of its net (TopoR 5.0 black-box E3b: pad-to-pad trees, no free Steiner
    /// points).
    pub steiner: bool,
    /// Topological core (shopping list 4.3, `topor.toml [search] length`): how the search prices a
    /// wire's length. `"taut"` = the shortest path through the wire's sleeve that keeps the
    /// clearances (to the pads at the ends of each crossed edge and to the passes already there),
    /// as TopoR's initial routing takes "the shortest path on the triangulation with the clearances
    /// needed" (Polubasov 2010, «Начальная трассировка»; default since M0); `"even"` (the default
    /// before M0) = between evenly spaced points on each crossed edge, a poor estimate on long
    /// edges (the projection without the Steiner grid).
    pub search_length: SearchLength,
    /// `[optimize] loop_restart` (5.5): cycles without a gain of the picked
    /// variant after which the loop goes on from a variant of the archive drawn at random (seeded;
    /// Polubasov 2010 «Многовариантная оптимизация»); 0 = never.
    pub loop_restart: usize,
    /// TW3 `[optimize] restart` (docs/dev/design/tw3-table.md, D7): `"periodic"`
    /// = at every period boundary a run reads the call's one variant table and, when its
    /// descent is free (made no new table row since the last boundary, or its state equals a lower
    /// run's), goes on from a row drawn at random (seeded; worse ones too, never its own state); a
    /// descent that still gains is never cut (Polubasov 2010 «Многовариантная оптимизация»:
    /// "periodically stops working on the current variant and picks one from the table at
    /// random"). `"stall"` = after `loop_restart` cycles without a gain of the run's own pick (the
    /// rule before TW3), `"off"` = never; `"hybrid"` (the default, lead 2026-11-18) = a stall
    /// (`loop_restart` cycles without a gain of the run's own pick, no cycle floor) restarts
    /// through the shared table, the periodic check stays as the backstop.
    pub restart: Restart,
    /// TW3 `[optimize] restart_relays`: the period of `restart = "periodic"` on the work clock =
    /// re-lays tried in the descent (deterministic; TopoR's "time" since a re-lay is the unit of
    /// the loop's time after TW1).
    pub restart_relays: usize,
    /// TW3 `[optimize] restart_min_cycles`: a period is never shorter than this many cycles (D7).
    pub restart_min_cycles: usize,
    /// TW3 `[optimize] loop_relays`: each run's TopoR loop ends after this many re-lays (the work
    /// clock; 0 = no budget, the default). For comparisons at an equal amount of loop work.
    pub loop_relays: usize,
    /// sync-wait `[optimize] table_lag`: a run at loop cycle c reads the variant table as it was
    /// after cycle c - 1 - table_lag (0 = TW3's lock-step: the cycle before its own), so it waits
    /// only for a run more than table_lag cycles behind it. Deterministic for any lag.
    pub table_lag: usize,
    /// TW3 `[optimize] best_penalty` (D5): add the graded violation price to the overall best's
    /// value (`pick = "best"`); off (default) = fewest errors, then length + weight.via x vias.
    pub best_penalty: bool,
    /// `[optimize] loop_stable_window`: the loop's plan is stable when its pick
    /// gained less than `stable_gain_pct` % over this many loop cycles (a loop cycle costs no
    /// drawing).
    pub loop_stable_window: usize,
    /// `[optimize] loop_via_start` / `loop_via_end` (5.3): the weight of the
    /// via-standing factors (via, crossing) at the start and the end of every cycle's reroute sweep,
    /// graded in between (Luzin & Polubasov 2006 p. 75: length first, vias later in each cycle).
    pub loop_via_start: f64,
    pub loop_via_end: f64,
    /// `[optimize] loop_time_share`: the share of the time left when the loop
    /// began that the loop may use at most, an extra stop before the time limit. Default 1.0 = no
    /// extra stop: the loop runs to the time limit (time-limit-fix r2: the final drawing is not
    /// counted, so it needs no share kept for it). Below 1 the loop ends earlier, stop reason
    /// `loop_time_share`.
    pub loop_time_share: f64,
    /// `[run] threads`: the cap on the engine's compute threads. A number builds the route's own
    /// rayon pool of that size (runs, refine and draw lanes, checks all share it; cap on pool threads, brief peaks up to 2n-1 possible);
    /// 0 / `"auto"` = no pool of its own: the calling pool (RAYON_NUM_THREADS / the global pool). The
    /// plugin resolves its own `"auto"` (logical cores - 2) to a number before it gets here.
    #[serde(with = "lanes_opt")]
    pub threads: usize,
    /// `[optimize] refine_lanes` (par-refine, docs/dev/design/par-refine.md): how many lanes
    /// evaluate the layer refinement's candidate moves at once. JSON `"auto"` (default; 0 in Rust)
    /// = one plus the engine's spare compute slots at that moment, a number = that many lanes. Every count keeps the same moves in the same
    /// order (the plans and copper do not depend on it); only the time does.
    #[serde(with = "lanes_opt")]
    pub refine_lanes: usize,
    /// `[optimize] measure_reuse` (par-refine item 3): the plan's measure takes the violations of
    /// the capacity model the layer refinement ended with ([`crate::topo::refine::FinalCap`])
    /// instead of building the model again from the same layers. Default true; false = the measure before par-refine.
    pub measure_reuse: bool,
    /// `[optimize] loop_judge` (loop-local, docs/dev/design/loop-local.md): how the TopoR loop
    /// prices a re-lay's layering. `"local"` (default) = the moved wires and the wires they cross
    /// are laid on the layers again, every other wire keeps its layers, and the predicted
    /// violations change by what changes on the edges they pass (Dayan 1997 pp. 55-57); the whole
    /// board is layered once per cycle (stage 2). `"global"` = every re-lay layers the whole board
    /// (the behaviour before loop-local). The cut capacity model always judges globally.
    pub loop_judge: LoopJudge,
    /// `[optimize] local_depth` (loop-local): the rings of crossing partners round the moved wires
    /// laid again with them (1 = the wires they cross; 2 = also the wires those cross).
    pub local_depth: usize,
    /// `[drawing] draw_lanes` (par-draw, docs/dev/design/par-draw.md): how many lanes compute the
    /// drawing's order-free units at once (the extended rubber band of every stretch, the cut
    /// measurement of every layer; [`crate::topo::par`]). JSON `"auto"` (default; 0 in Rust) = one
    /// plus the run's spare compute slots at that moment (as `refine_lanes`), a number = that many
    /// lanes. The units' results are folded in their own order, so the copper does not depend on
    /// it; only the time does.
    #[serde(with = "lanes_opt")]
    pub draw_lanes: usize,
    /// `[optimize] loop_crossing` (5.2): the share of the `crossing` factor's
    /// weight the loop's layer-aware reroute keeps for a crossing itself. The loop prices the via
    /// a crossing implies against the crossed stretch's present layer as a via (Polubasov 2010
    /// «Оптимизация разводки»: before the optimisation every stretch gets a layer; a crossing of a
    /// stretch with a via is penalised, fig. 4), so a crossing the wire can take on another layer
    /// costs this share only, one that forces a via pair costs two vias on top.
    pub loop_crossing: f64,
    /// Topological core (D6b, `topor.toml [search] crossing_vias`): `"crossing"` (default) = a
    /// crossing of two nets costs the `crossing` factor, which stands for the layer change P3
    /// makes; only a crossing no layer assignment separates (both wires held to one layer in its
    /// triangle) is priced as a violation (`overflow`); `"via"` = also price the via a crossing of
    /// two stretches held to the same layer implies, and keep the wire on the other layer after it.
    pub crossing_vias: CrossingVias,
    /// Topological core (D5, `topor.toml [search] junction_pad_mm`): a branch point on a trace
    /// closer than this (mm) to a pad of the copper it joins is not used; the pad is the junction.
    /// 0 (default) = no such distance: the `junction_angle` factor prices a T next to a pad.
    pub junction_pad_mm: f64,
    /// Topological core (exist-term, `topor.toml [search] dangling_lead_mm`): the length (mm) of
    /// the lead that continues a dangling end along its direction (`dangling_ends = "continue"`),
    /// planned before the topology and shortened to the room ahead; 0 = one pitch (the
    /// connection's width + clearance).
    pub dangling_lead_mm: f64,
    /// Topological core (exist-term r4, `topor.toml [search] dangling_lead_via`): where the plan
    /// changes layer at a continued dangling end's lead end, the lead ends at the via, placed where
    /// it fits on the lead with every clearance, the hole clearance and the edge clearance: the
    /// net class via first, a smaller Board Setup size (pi x drill >= the trace width) only where
    /// the net class via fits nowhere on the lead (`topo::board::KeptEndOut::via_end`). Leads that need no via keep their
    /// track-only length. Default on; off = the via goes to the plan's site, the lead keeps its
    /// track-only length.
    pub dangling_lead_via: bool,
    /// Topological core (tw4 T3, `topor.toml [search] dangling_lead_choice`): the lead of a
    /// continued dangling end is a plan choice: the search may also start at 0, 1/3 or 2/3 of
    /// its length (`topo::board::KeptEndOut::choices`), each leaving along the hand track's
    /// direction; the search prices the length from it and the `dangling_turn` factor of the turn
    /// there (the lead up to it is free, as the fixed lead is), and the drawing draws the lead up
    /// to the chosen point. A lead that points past its target gets shorter. Default off (the
    /// lead's end only). With it on, `dangling_turn` defaults to 4 (unless `[factors] weight` sets
    /// it; `topo::factors::with_lead_choice_turn`). The unused part of the lead still blocks other
    /// nets in the plan.
    pub dangling_lead_choice: bool,
    /// Topological core (D6b, `topor.toml [search] fuse_branches`): after the drawing, a trace
    /// that leaves a junction or a pad beside another trace of its net leaves that trace's copper
    /// where the two part instead (one copper, a T there), when that is cheaper by length and the
    /// `junction_angle` factor and the new track keeps every clearance. Default on.
    pub fuse_branches: bool,
    /// Topological core (TW2, `topor.toml [search] fuse_pour_check`): the fuse and the
    /// octilinear polish after drawing are judged by the pour stitching too. The copper with and
    /// without their moves is stitched; when the moved copper leaves more pour pieces cut off
    /// (each an error: KiCad's DRC lists it as unconnected), the moves nearest the new pieces
    /// are undone, then all of them. Costs two or more stitching passes on a board with pours.
    /// Default on.
    pub fuse_pour_check: bool,
    /// Topological core (TW2, `topor.toml [search] fuse_pour_rounds`): rounds of the fuse pour
    /// check that undo the moves nearest the new cut-off pieces and stitch again, before every
    /// move is undone. Default 2.
    pub fuse_pour_rounds: usize,
    /// Topological core (S3, `topor.toml [optimize] rounds`): most TopoR loop cycles per run (the
    /// first included). Since M-B0 a safety cap: a run ends at "Routes stable" (`stable_*`) or at
    /// the user's OK; the cap ends a run that never settles. A work cap, not a time cap: the same
    /// board and settings give the same result on any machine and with any thread count.
    pub topo_rounds: usize,
    /// Topological core (S3, `topor.toml [optimize] max_ripped`): most wires one whole route may
    /// take out and route again (negotiated rip-up-and-reroute, drawing feedback and the P4 moves
    /// together). A work cap.
    pub max_ripped: usize,
    /// Topological core (S3, `topor.toml [optimize] max_expansions`): search cap (expanded search
    /// nodes) per connection; the one retry of a failed connection uses four times this. A work cap.
    pub max_expansions: usize,
    /// Topological core (S3, `topor.toml [optimize] objective`): `"length_vias"` (Pareto archive
    /// over errors, vias, length and shrinkages; the final pick is set by `pick`) or `"area"` (fewest errors, then the least
    /// occupied area).
    pub objective: ObjectiveKind,
    /// Topological core (`topor.toml [optimize] pick`, TW3 / D5): the order of the final choice
    /// and which of the four bests goes to KiCad, for `objective = "length_vias"`. `"best"`
    /// (default) = the overall best at 100 % drawn: fewest errors (shorts first among equals),
    /// then the least `length + weight.via x vias` (`best_penalty` adds the violation price), then
    /// shrinkages (TopoR 6.3 manual pp. 72-73). `"errors"` / `"shortest"` / `"vias"` = that drawn
    /// best instead (fewest errors with the least violation price; shortest / least vias among the
    /// fewest errors). `"errors_weighted"` = `"best"` with the violation price (the order before
    /// 2026-11-10); `"errors_vias_length"` = errors, shorts, open, vias, length, shrinkages (the
    /// default 2026-11-10 to 2026-11-18). `objective = "area"` ignores it.
    pub pick: Pick,
    /// Topological core (`topor.toml [optimize] pick_shorts`, user 2026-11-12 "shorts should be
    /// in the routing criteria"): connections with a short (copper over another net's copper:
    /// KiCad `shorting_items` / `tracks_crossing`) are a criterion right after the errors, before
    /// the open connections, in every pick (the archive pick, the seeded runs' pick, the TopoR
    /// loop's plan pick with the predicted shorts) and in the P4 round score (per-edge capacity
    /// model), and in the stable meter (so in the reheat schedule and the stable / finish stop:
    /// it changes a run's trajectory, not only ties). Default true; false = shorts counted only as
    /// errors, as before 2026-11-12 (the archive's cap pruning keeps the pick either way).
    pub pick_shorts: bool,
    /// Topological core (`topor.toml [optimize] short_weight`, PS1, user 2026-11-13): k, how many
    /// errors a connection with a short counts in every ranking (`pick_shorts` on): the ranked
    /// count is `errors + (k - 1) x shorts`, the shorts themselves only a tie-break after it.
    /// Default 1 (a short is one error, TopoR 6.3 manual p. 72; the order of 2026-11-12); values
    /// below 1 count as 1. A k above 1 is not chosen yet: it needs a run that checks the
    /// alternative variants in KiCad.
    pub short_weight: f64,
    /// Topological core (`topor.toml [optimize] error_weights`, error-kinds, user 2026-12-01): the
    /// weight per error kind (`short`, `hole`, `clearance`, `edge`, `width`) in the ranked error
    /// count ([`crate::topo::archive::Criteria::ranked`]); a missing key = 1, values below 1 count
    /// as 1. `short` is the same weight as `short_weight` (the table's key wins when both are set).
    pub error_weights: BTreeMap<String, f64>,
    /// Topological core (`topor.toml [optimize] neck_via_mm`, pick-necks, user 2026-11-27): price
    /// of one necked via (smaller than its net class via) in mm of length + vias, added to the
    /// necking term of the `pick = best` value (a guess, 10).
    pub neck_via_mm: f64,
    /// Topological core (`topor.toml [optimize] neck_mm_per_mm2`, pick-necks, user 2026-11-27: "necking
    /// width reduced * length * constant"): K, the price in mm of length + vias per mm2 of
    /// necked copper (`(class width - drawn width) x length`, every drawn segment at its own width).
    pub neck_mm_per_mm2: f64,
    /// Topological core (`topor.toml [optimize] nosite_depth`, graded-nosite-pick,
    /// docs/dev/design/via-sites.md "Graded no-site depth"): k, the weight of a planned via's shortfall when it
    /// has no site: it counts `1 + k x deficit / (via diameter + clearance)` in the TopoR loop's
    /// predicted errors (measure, moves, pick). 0 = each counts 1 (main before 2026-12-03).
    pub nosite_depth: f64,
    /// Topological core (S3, `topor.toml [optimize] variants`): most result variants the archive
    /// keeps besides the champions (fewest errors, shortest, fewest vias, fewest shrinkages,
    /// fewest warnings).
    pub variants: usize,
    /// Topological core (S3, `topor.toml [optimize] moves`): the P4 move descent (reroute,
    /// attachment, merge, channel swap, joint move, double-crossing swap; crossing flip, via
    /// shift, segment lifting) after the negotiated rip-up-and-reroute. Off by default: on the
    /// gate boards it routed more on one board but fewer on two others (bornhack2026 among them).
    pub moves: bool,
    /// Topological core (S3, `topor.toml [optimize] max_moves`): most move evaluations of the
    /// descent per whole route (each label sweep has the same cap). A work cap.
    pub max_moves: usize,
    /// Topological core (S3 / M-B0, `topor.toml [optimize] fluctuation`): start width of the
    /// fluctuation schedule (`topo::schedule`): the factor weights of a run (and of the TopoR loop's cycles) are
    /// multiplied by seeded factors in `[1 - width, 1 + width]` (search, rip-up-and-reroute, descent);
    /// the first cycle of the first run uses the plain weights (0 = fixed weights throughout).
    pub fluctuation: f64,
    /// M-B0 (`[optimize] fluctuation_narrowing`): the width is multiplied by this after every cycle.
    pub fluctuation_narrowing: f64,
    /// M-B0 (`[optimize] fluctuation_stuck`): cycles without a gain of the best result, while it is
    /// still incomplete, after which the width is set back to `fluctuation_reheat` (0 = never).
    pub fluctuation_stuck: usize,
    /// M-B0 (`[optimize] fluctuation_reheat`): width after a reheat (then it narrows again).
    pub fluctuation_reheat: f64,
    /// M-B0 (`[optimize] stable_gain_pct`): gain (%) over `loop_stable_window` cycles below which the
    /// routes count as stable (runs without the progress dialog end there; the dialog's runs never do).
    pub stable_gain_pct: f64,
    /// M-B0: a run ends by itself when its routes are stable (+ `stable_patience` cycles); the
    /// KiCad plugin's dialog sets it false (Accept / Cancel / the time limit end the run). Not in topor.toml.
    pub stop_when_stable: bool,
    /// M-B0 (`[optimize] stable_patience`): cycles a run that stops by itself keeps going after
    /// "stable" before it ends.
    pub stable_patience: usize,
    /// M-B0 (`[optimize] runs`): independent seeded runs; the best by the objective is the result.
    /// They run in parallel on the engine's thread pool (threads are shared, not multiplied).
    pub runs: usize,
    /// M-B1 (`[optimize] allow_violations`): never drop. A connection the drawing cannot make
    /// legal is drawn anyway on its best geometry and written to the board; every rule it breaks
    /// is priced by the `violation` factor and reported with its place, type and cause. false =
    /// legal copper only (such a connection is reported unrouted, as before M-B1).
    pub allow_violations: bool,
    /// Router (NX, `topor.toml [search] neck_max_mm`): longest necked stub, nm; 0 = twice the
    /// pad's long side.
    pub neck_max_nm: i64,
    /// M-C (`topor.toml [search] neck_from_pad`): a necked stretch the plan decides runs from the
    /// wire's nearest pad end to the bottleneck (user rule 2026-11-05: a neck starts at the
    /// footprint and may reach further back to free room for others; never a neck in the middle
    /// of a full-width run). False: only the bottleneck passes themselves are necked.
    pub neck_from_pad: bool,
    /// neck-regrow (`topor.toml [search] exit_taut`, lead 2026-11-27): how the plan judges a pad
    /// exit tight (`State::exit_tight`). false (default) = main's test: the stretch through the
    /// even points of the first two passes. true = the wire's taut path at its nominal width
    /// (own-pad passes skipped, only the passes nearer to this end, relaxed round the clearance
    /// discs, board outline as a wall, an elongated pad's axis exit). Default false until the
    /// plan's via-site truth (via-plan r3) lands: on esp/qmtech the truer exits reshuffle the plan
    /// into unsited vias and crossing-vs-length flips that are priced too low today.
    pub exit_taut: bool,
    /// Shopping list 5.10 (`topor.toml [search] pad_exit_stubs`): a connection's exit from a
    /// fine-pitch pad (another net's copper beside it closer than the wire could pass) is fixed
    /// before the topology as a stub along the pad's long axis out of the tip that faces the
    /// connection's other end, `clearance + width` long past the tip; the planner routes the other
    /// nets round it and prices its clearance cuts, the drawing keeps other copper off it.
    /// False (default until the plan chooses the exit tip; today the straight line to the other end
    /// does, shopping list 5.10): the exit is
    /// left to the plan and the drawing (the behaviour before 5.10). Not the classic router's
    /// removed `[search] exit_stubs`.
    pub pad_exit_stubs: bool,
    /// M-C (`topor.toml [vias] reserve_sites`): a via the plan puts in a triangle takes its site
    /// there; another net's via planned in the same small triangle counts as a via without a site,
    /// so P3/P4 move it or reroute its wire before the drawing (true, default).
    pub reserve_via_sites: bool,
    /// thick-layer M3 (`topor.toml [vias] site_planned`): the site test of a planned via also
    /// counts the other nets' planned lanes (their taut paths, half width plus clearance, on every
    /// layer: a through via blocks them all), and an end-traversal site must lie between the two
    /// crossers that bound its interval on those taut paths; no room there = a via without a site
    /// (a predicted `via_site` item, graded by the deficit). False = the static room alone.
    pub via_site_planned: bool,
    /// thick-layer M3 (`topor.toml [vias] site_lanes`): also a via in a traversal strictly between
    /// its events is tested against the other nets' planned lanes (taut tracks) around its
    /// triangle, not only the static room. False = only the end sites ([`Options::via_site_planned`]).
    pub via_site_lanes: bool,
    /// thick-layer M3 slack (`topor.toml [vias] site_slack`): with `via_site_planned`, the share
    /// (0..1) of a crossing trace's passage (the room between its neighbours on each edge it
    /// crosses near the via) by which it may move aside for the via; 1 (default) = the whole
    /// passage, 0 = the planned tight paths are walls.
    pub via_site_slack: f64,
    /// thick-layer M3 slack, round 4 (`topor.toml [vias] site_window`): where a via's window ends
    /// against the crossers that bound it, in the plan's end site and the drawing's via
    /// relocation alike. `"farthest"` (default, the design addendum r3) = at the crossing farthest
    /// out of the crossers' shifted lanes (a crosser may move past the via's taut position);
    /// `"taut"` = at their taut crossings (a crosser moves away from the via only; the room is
    /// still measured with the slack). An unknown value is an error at load (OP-8).
    pub via_site_window: ViaSiteWindow,
    /// thick-layer M1 (`topor.toml [vias] priority_weight`): `[a_w, a_t]` of the priority weight
    /// of a wide wire's own vias, ω = 1 + a_w · max(0, width / Default width − 1) + a_t when wider
    /// than the Default netclass width ([`crate::topo::layers::Omega`]); multiplies only the
    /// `via_mm` part of that wire's layer changes. `[0, 0]` = ω 1 (every via priced alike).
    pub via_priority_weight: Vec<f64>,
    /// M-45 (`topor.toml [drawing] style`): `"octilinear"` (default; straight and 45 degree
    /// segments, the hand boards' style; a stretch where 45 degrees does not fit stays any-angle
    /// and pays the `any_angle` factor) or `"smooth"` (the taut any-angle drawing).
    pub draw_style: DrawStyle,
    /// TW3 (`[drawing] candidates`): how many of the call's four bests
    /// (overall, fewest errors, shortest, least vias of the one variant table) are drawn; rows that
    /// hold several bests are drawn once. 4 (default) = all of them, compared at 100 % drawn; 1 =
    /// the overall best only. After Cancel / OK only the overall best is drawn.
    pub draw_candidates: usize,
    /// M-45 (`[drawing] any_angle`): `"costly"` (default: a stretch that is not at 0/45/90
    /// degrees pays the `any_angle` factor and is reported) or `"forbidden"` (such a run counts
    /// as a drawing failure; never drop still writes it on the last resort).
    pub any_angle: Permit,
    /// M-45 (`[drawing] acute`): `"costly"` (default: a bend sharper than 90 degrees pays the
    /// `acute_bend` factor and is reported) or `"forbidden"` (the octilinear drawing never makes one).
    pub acute: Permit,
    /// M-45 (`[drawing] bend_mm`): price of one 45 degree bend of the octilinear drawing, in mm of
    /// length (90 degrees: twice); fewer bends where the length allows.
    pub bend_mm: f64,
    /// M-45 (`[drawing] bend_spacing_mm`): preferred least length between two bends (`L_pref`); a
    /// shorter leg pays more the shorter it is (jog penalty), down to `min(L_pref, 2 (w + s))`.
    pub bend_spacing_mm: f64,
    /// first-draw-45 r7 (`[drawing] short_leg_mm`): price weight (mm) of a staircase: a bend after
    /// two consecutive legs shorter than the jog leg (`min(L_pref, 2 (w + s))`) pays the weight
    /// times the geometric mean of their graded shortness `((L - l) / (l + L / 8))^2` (0 at the jog
    /// leg, 0.64 at half of it, at most 64), on top of the jog penalty. A single short leg between
    /// two long ones pays nothing extra. 0 = off.
    pub short_leg_mm: f64,
    /// octi-tighten (`[drawing] via_turn_share`): price of turning a via's leg in the
    /// straightening, as a share of `bend_mm` per 45 degrees of turn against the leg the drawing
    /// made (a via is round: no exit direction to keep). Below 1, a bend saved beside the via pays
    /// for the turn; 0 = the via leg turns for free (ties then go by form order).
    pub via_turn_share: f64,
    /// M-45 (`[drawing] octilinear_room`): with the octilinear style, the planner (P3 / P4) and
    /// the drawing's packing count the room an octilinear wire takes in a passage (the octagon
    /// around a wrapped corner, the 0/45 degree legs of a slanted stretch; `demand::octi_stretch`)
    /// instead of the any-angle room.
    pub octi_room: bool,
    /// P6 (c) (`[drawing] pull_taut`): every drawn run is pulled taut inside its corridor (a
    /// vertex goes where the straight leg keeps every rule and the side of every wire not drawn
    /// yet; `draw::Drawer::pull_taut`).
    pub draw_pull_taut: bool,
    /// draw-via-neck B (`[drawing] neck_trim`): every run the plan necks is necked only where the
    /// room ends: each neck zone shrinks to the stretch the checker needs, and grows back only
    /// where the full width would take a wire's planned room (graded price); where no width is
    /// legal, the widest one that adds no violation (`Drawer::plan_neck_widest`). false = the
    /// plan's zones as they are, at the floor where no width is legal.
    pub neck_trim: bool,
    /// draw-via-neck C (`[drawing] pad_tip_anchor`): a run that ends at its own elongated pad
    /// through the pad's side is drawn into the pad along its axis from the tip (TopoR 6.3 manual
    /// p. 71) where only own copper lies between. false = the run's own end as it is.
    pub pad_tip_anchor: bool,
    /// M3, TW2 (`[drawing] realise`): how the drawing realises the plan's topology. `"erbs"`
    /// (default since TW2; every run as its extended rubber band from the plan's spoke tips and
    /// stack radii, `topo::erbs`; all bands checked together and the kept ones committed before
    /// any wire is drawn, so the draw order decides nothing; the attempt ladder only for the runs
    /// whose band is not kept, against every kept band, counted) or `"sequential"` (the wires one
    /// by one, each against the copper drawn before it, through the attempt ladder of
    /// `draw::Drawer::draw_wire`).
    pub realise: Realise,
    /// TW2 (`[drawing] erbs_conflict_keep`): with realise = "erbs", which of two bands the joint
    /// check finds too close stays ([`crate::topo::erbs::KeepMode`]): `"tier"` (default; the most
    /// kept bands of the highest priority tier first, then of the next) or `"count"` (the most
    /// kept bands). Ties by route order.
    pub erbs_conflict_keep: KeepMode,
    /// first-draw-45 P3 (`[drawing] octi_order`): with realise = "erbs", the order in which the
    /// wires whose band is not kept as is get their octilinear form ([`crate::topo::erbs::OctiOrder`]):
    /// `"sweep"` (default; Staepelaere 1992 OrderSegments, PDF pp. 22, 29: the bend relation plus
    /// one sweep axis per group of cut neighbours, a cycle broken at the fewest unmet predecessors)
    /// or `"bends"` (the bend relation only, a cycle broken at the earliest wire). Sweep fixes
    /// K5-type bundles and draws U6 as one parallel bundle (the user-approved shape); on the r8
    /// ladder (det s0, 4 boards) it has 12 fewer new DRC items than bends with the same
    /// unconnected, vias and routed (first-draw-45 r9, lead decision 2026-11-21).
    pub octi_order: OctiOrder,
    /// first-draw-45 P2 (`[drawing] octi_own_portals`): in the first draw's octilinear form, an
    /// edge the run's own taut path crosses (no portal of its sleeve) opens in the room the plan
    /// left free there (up to an undrawn wire's planned crossing less the spacing); false = the
    /// whole edge stays a wall (the behaviour before). Default true.
    pub octi_own_portals: bool,
    /// first-draw-45 P4 step 2 (`[drawing] octi_straighten`): with style = "octilinear", after the
    /// drawing every wire in the draw (sweep) order, to a fixpoint of at most 4 passes, gets its stretches of two or more bends
    /// redrawn as one straight, elbow or Z form where that is cheaper on the octilinear DP's scale
    /// (length, bends, jog penalty) and legal (StraightenLayer, Staepelaere 1992 ch. 5, p. 15);
    /// an end leg on its pad keeps its pad anchor (r10); false = the staircases of the first draw stay. Default true.
    pub octi_straighten: bool,
    /// bundle-turn (`[drawing] straighten_passes`): most passes of the straightening over the draw
    /// order (a work bound; a pass that changes nothing ends it earlier, at its fixpoint; the
    /// warning line says which). Default 4 (qmtech reached the bound still changing: the line says so).
    pub straighten_passes: usize,
    /// TW2 (`[drawing] erbs_gap_keep_max_mm`): with realise = "erbs", two bands the joint check
    /// finds too close by a model gap of the ERBS (`RunBand::gap`, no over-full cut predicts it)
    /// are both kept when the overlap is at most this: the gap stays as a clearance violation of
    /// the band drawn second, counted (`route.erbs.gap_kept`), instead of a forced run. A larger
    /// overlap goes to the selector (`erbs_conflict_keep`). 0 = every conflict to the selector.
    pub erbs_gap_keep_max_mm: f64,
    /// draw-loss-shorts B+C (`[drawing] via_band_side`, docs/dev/design/via-band-side.md §3 B, C):
    /// a planned via keeps the plan's side of every track in the drawing. The ERBS takes a via
    /// disc its band runs through as an obstacle on the plan's side (no side-less "through"
    /// feature), and the octilinear redraw of a run takes every foreign via in its sleeve as a
    /// wall on its plan side. true (default); false = main's drawing.
    pub via_band_side: bool,
    /// draw-loss-shorts r2 (`[drawing] via_size_room`): at the plan's via site the drawing takes
    /// the first via size that keeps every rule and the planned corridors of the wires not drawn
    /// yet (P6 `via_plan_price` 0), else the legal size that takes the least of them (reserve
    /// planned room; power via rules: the smaller Board Setup via at a narrow site). false =
    /// the first legal size against the copper drawn so far (main).
    pub via_size_room: bool,
    /// draw-loss-shorts r3 (`[drawing] via_search_room`): when the plan's via site is not free,
    /// the drawing's search prices a site that takes another wire's planned room (free room
    /// below 0) at a short price, ramped in the deficit (`draw::search_short_price`), and tries
    /// the smaller via sizes while the best site takes planned room. false = the first size's
    /// best site (main).
    pub via_search_room: bool,
    /// draw-loss-shorts r5 (`[drawing] via_shrink_price`, lead 2026-11-27 power via rule): with
    /// `via_size_room` / `via_search_room`, a via smaller than the net class via pays
    /// `k x planned_room x d_class x (x + x^2)`, `x = (d_class - d) / d_class` (the same price
    /// unit as the planned room it saves, [`crate::topo::draw::via_shrink_price`]): the net class
    /// via stays where it keeps the room, a smaller size wins only by the room it gives back
    /// (graded, never a free choice); a smaller size keeps `pi x drill >= the trace width` in the
    /// legal search; a forced via (never drop) may take a non-carrying drill at the graded
    /// `draw::carry_price` (r8, below any short).
    /// 0 = no price (the r2-r4 free choice).
    pub via_shrink_price: f64,
    /// draw-loss-shorts r4 (`[drawing] via_reach_short`): the via search prices a site whose reach
    /// (the straight runs from the plan's path to the site on the via's layers, [`crate::topo::draw::Drawer::via_reach`])
    /// overlaps another net's drawn copper, though in the plan's class, as a short ramped in the
    /// overlap depth (the same price as a site taking planned room, `via_search_room`; one short
    /// per site), and such a best site waits for the smaller sizes like one taking planned room
    /// (qm HPD_C x HDMI5V: a reach over HPD_C's track was free, HPD_C crossed the via's run).
    /// false = reaches only decide the class (as before).
    pub via_reach_short: bool,
    /// draw-loss-shorts E (`[vias] relocate_cost`, docs/dev/design/via-band-side.md §3 E): how the
    /// plan's via relocation judges a move. "graded" = by the graded price of the site's
    /// clearance deficits (and of the push a neighbour cannot take on its far side), a move kept
    /// only when that price drops; equal prices (every site with room) by the maximin as before.
    /// Beside a coupled diff pair one extra clearance from the pair's envelope (r8).
    /// "maximin" = the largest smallest gap, never to a new violation (main).
    pub via_relocate_cost: ViaRelocateCost,
    /// draw-absorb A3 (`[drawing] band_passes`, docs/dev/design/draw-absorb.md): with realise =
    /// "erbs", passes of the iterated band realise per layer before any copper: the band of each
    /// model gap's yielding wire is realised again with its partner's band as a sided obstacle
    /// (`erbs::band_passes`), kept when cheaper. 0 (default until a verifier) = main's bands.
    pub band_passes: usize,
    /// M3 (`[drawing] erbs_length_weight`): with realise = "erbs", the graded price of an ERBS
    /// longer than its band: the drawing prices a legal ERBS of length `L` over a band of length
    /// `B` at `L (1 + k max(0, L/B - 1)^2)` and keeps it unless a legal sequential run is cheaper
    /// (`draw::erbs_length_price`). 0 = no length price (the ERBS's excess is still reported).
    pub erbs_length_weight: f64,
    /// M3 (`[drawing] erbs_margin`): with realise = "erbs", the share `g` by which a sequential
    /// run's length is priced above its length when it competes with a legal ERBS (the room the
    /// ERBS keeps for the others): the sequential run replaces the ERBS when `L_s (1 + g)` is
    /// below the ERBS's price, and it is drawn only when the ERBS's price passes `B (1 + g)`.
    pub erbs_margin: f64,
    /// M-45 (`[drawing] bundle_pull`): with the octilinear style, the share of a segment's length
    /// taken off its price where it runs beside a drawn trace of another net at the clearance, so
    /// a trace follows its neighbour and a bundle keeps its pitch through its bends (0 = off).
    pub bundle_pull: f64,
    /// first-draw-45 r7 (`[drawing] bundle_pull_range_mm`): how far (mm) a drawn trace of another
    /// net may pull a trace off its own path to run beside it (`bundle_pull`): in the
    /// straightening pass (the tie on depth broken towards the neighbour) and, r9, in the
    /// octilinear DP (a drawn neighbour's corner is a node only within the range of the taut
    /// path, and up to 2 pitches past its clearance as before). 0 = no limit beyond those (the
    /// behaviour before this key).
    pub bundle_pull_range_mm: f64,
    /// grid-snap (`topor.toml [drawing] grid_snap`): `"off"` (default until measured; the copper
    /// without the feature), `"fallback"` (grid nodes only in a second octilinear pass where the
    /// first leaves an any-angle stretch or a forced violation) or `"prefer"` (every octilinear
    /// pass: grid nodes plus the `off_grid` price of every bend; vias prefer the via grid).
    /// [`crate::topo::gridsnap`].
    pub grid_snap: GridSnap,
    /// grid-snap: the track grid step `[x, y]` (nm, KiCad frame; 0 = none), from `[drawing]
    /// grid_mm` or KiCad's wire grid (pcbnew.json, resolved by the plugin).
    pub grid_track_nm: [i64; 2],
    /// grid-snap: the via grid step `[x, y]` (nm; 0 = the track grid), KiCad's via grid override.
    pub grid_via_nm: [i64; 2],
    /// grid-snap: the board's grid origin (nm, KiCad frame: `.kicad_pcb (setup (grid_origin x y))`).
    pub grid_origin_nm: [i64; 2],
    /// Inflated sketch U0 (`topor.toml [capacity] mixed_clearance`): how the per-layer cut test
    /// (`topo::sheet`, `topo::cutflow`) spaces neighbours of different nets on a cut:
    /// `"conservative"` (default; every gap at the largest clearance of the cut's items, the
    /// additive territory model of Maley 1987 p. 29) or `"pairwise"` (KiCad's max of the two).
    /// Read by the measurements: U1 (`topo::cutflow`) and the compass's cut check (`topo::cutmodel`).
    pub mixed_clearance: MixedClearance,
    /// Inflated sketch U0 (`[capacity] cut_radius_mm`): the per-layer cut set keeps only cuts at
    /// most this long (mm); 0 = off, the exact critical-cut set (with it on, the report says
    /// "routability not proven", Maley p. 53). Read by the measurements: U1 (`topo::cutflow`) and
    /// the compass's cut check (`topo::cutmodel`).
    pub cut_radius_mm: f64,
    /// Inflated sketch U1 (`[capacity] cut_report`, debug): a directory; when set, the topological
    /// core builds the per-layer sheets and cut flows after P3, after every P4 round and for the
    /// plan handed to the drawing, and writes them there as JSON (`run<k>/cycle<c>.json`). Empty
    /// (default): off. Never changes the routing.
    pub cut_report: String,
    /// M1 compass (`[capacity] compass_cut_check`): the compass also runs the per-layer cut test on the plan handed to the drawing, read-only and after the
    /// drawing, so the model gap of `docs/dev/inflated-sketch.md` §6.1 (per-edge packer: fits,
    /// cut test: over-full) is measured. Its time goes back to the time limit. Off by default
    /// (user 2026-11-13); `harness.score_runs` turns it on. Never changes the routing.
    pub compass_cut_check: bool,
    /// thick-layer F4 (`[output] plan_report`): keep the plan handed to the drawing of the drawn
    /// row in the result (`RouteResult::plan`, [`crate::topo::plandump`]), so a user's run can be
    /// traced plan vs drawing without a re-route. On by default; measurement only (its time,
    /// well under a second on qmtech, counts as router time), never changes the routing.
    pub plan_report: bool,
    /// stage-snapshots (`[debug] stage_snapshots`, docs/dev/design/copper-trace.md "Stage snapshots"): one picture
    /// per engine stage of every run (`RouteResult::stages`, [`crate::control::RunControl::stage_snap`]).
    /// Off by default: nothing is built; never changes the routing, its time is outside the limit.
    pub stage_snapshots: bool,
    /// `[capacity] cut_vias`: the P4 label moves may add vias where they remove more over-full
    /// price than the vias cost (false: only moves that keep the via price).
    pub cut_vias: bool,
    /// CM1 (`[capacity] via_cuts`): a planned via is a feature of the capacity test in both
    /// capacity models: its gap cuts (from the closest point of each nearby obstacle through the
    /// via to the obstacle across, Maley 1987 pp. 32-33, 40; `topo::viacut`) hold the via and
    /// every other net's wire that crosses them, so a via planned in a pad gap that another wire
    /// passes too is predicted over-full. false = the model before CM1 (a via counted only on the
    /// two edges its own wire crosses / on static cuts within reach). Default true since the tw4
    /// equal-time A/B (2026-11-19: esp 5 seeds + qmtech at wall 300 s, KiCad DRC -23 % / -28 %).
    pub via_cuts: bool,
    /// tw4-r2 (`[capacity] via_best_point`, docs/dev/design/tw4-eval.md r2 (2)): with via_cuts, a
    /// planned via's gap and via-to-via cuts are priced at the least-over of its triangle's site
    /// points with static room (`topo::pack::tri_site_points`), not at the first one: Maley 1987
    /// pp. 32-33 (routable iff no critical cut is over-full) holds for the via at *some*
    /// position, and the drawing relocates vias. Ties keep the first point, so a via with no
    /// over-full cut prices as before. false (default) = the first site point only.
    pub via_best_point: bool,
    /// tw4-r2 (`[capacity] via_over_ramp`, mm): with via_cuts, a via cut over-full by `over`
    /// costs `min(1, over / ramp) x (1 + over / pitch)` instead of `1 + over / pitch` (graded from
    /// 0 at zero overage, no step there) and counts as a predicted violation only from `over >=
    /// ramp`. 0 (default) = the step at zero (every over-full cut a full violation).
    pub via_over_ramp_mm: f64,
    /// bundle-turn (`[capacity] oblique_price`, docs/dev/design/bundle-turn.md item 4): per-edge
    /// model, the price (mm per mm) of the room an edge-layer lacks only because its wires cross
    /// it obliquely along their taut paths. Such an edge-layer is over-full only when its wires do
    /// not fit at the factors they can reach inside their sleeves (`pack::Taut::sq`: the crossing
    /// directions from a point of the pass's previous portal to a point of its next one; the cut
    /// condition, Leiserson & Maley 1985; a wire in a straight oblique sleeve keeps its factor,
    /// Maley 1987 p. 32); the rest is this graded price (the length the wires spend to cross
    /// squarer). 0 (default) = the oblique overage counts as over-full. Opt-in (user 2026-11-28):
    /// the room model under-predicts what the drawing realises (bh26: drawing_loss 21 -> 31, new
    /// detours); a redesign follows, design note first.
    pub oblique_price: f64,
    /// tw4-r2 (2b) (`[capacity] via_disc_height`, docs/dev/design/tw4-eval.md r2 (2b)): with via_cuts,
    /// a planned via's disc packs on the two edges its wire crosses round it at the via point's
    /// height off each edge line, not on the line: against a track crossing at sin θ and leaning
    /// c towards it, `max(0, (R + h c) / sin θ)`; against another disc, `sqrt(max(0, R^2 - Δh^2))`
    /// with signed heights; the end margins at the offset centre (Maley 1987 pp. 32-33, 40: a cut
    /// holds what lies on it). The drawing's packing keeps the disc on the line. false (default) =
    /// the disc on the edge line (as before).
    pub via_disc_height: bool,
    /// TW6 part A (`[vias] site_price`, docs/dev/design/via-sites.md A): "graded" = a planned
    /// via without a site pays, besides its count, the graded deficit of its room at its point
    /// (`(r - room) / (d + s)` at the violation weight, `topo::pack::Packer::site_room`, one
    /// measure for the plan, the drawing and the pad exits' via term, which it then replaces), and
    /// among site-less traversals the plan takes the one with the least deficit. "off" (default)
    /// = the count alone (as before).
    pub via_site_price: ViaSitePrice,
    /// TW6 part D (`[vias] pair_room`, docs/dev/design/via-sites.md D): the via relocation
    /// keeps two consecutive vias of a wire far enough apart for the other nets' wires that cross
    /// between them, and moves a via whose site predicts a violation only for a larger smallest
    /// gap. false (default) = as before.
    pub via_pair_room: bool,
    /// tw4-r2 (1) (`[capacity] pad_exits`, docs/dev/design/tw4-eval.md r2 (1)): with via_cuts, every
    /// wire end at a fine-pitch pad (another net's copper beside it closer than the wire could
    /// pass) holds its planned exit, read from the plan (the leaving pass, the pad side it leaves
    /// by, the widest stub width that keeps the clearance, at worst the neck floor), and the
    /// capacity model prices it: the stub too near a neighbour pin, other nets' wires between the
    /// stub and a neighbour pin (CM1's gap cuts with the stub as the feature), and a planned via of
    /// the wire in the exit zone too near a neighbour pin; each over-full term one graded predicted
    /// violation (TopoR 6.3 manual p. 71, p. 56; Maley 1987 pp. 32-33, 40). false (default) = no
    /// planned exit (the drawing finds it, as before).
    pub pad_exits: bool,
    /// tw4-r2 (1) (`[capacity] pad_exit_static`): with pad_exits, also price term (a), the planned
    /// stub at its width nearer than its clearance to a neighbour pin. Measured 2026-11-19 (rounds=1,
    /// terms split): (a) alone took KiCad DRC 397 -> 821 on esp + qmtech, (b) 400, (c) 504; the
    /// side read from the leaving pass also calls a wire that is pulled taut past a pad corner a
    /// long-side exit, and a real pass through the pin gap is the per-edge model's already. false
    /// (default) = (b) and (c) only.
    pub pad_exit_static: bool,
    /// tw4-r2 (3) (`[capacity] pour_cuts`): the TopoR loop's measure counts a pour terminal (a
    /// pad that reaches its net only through a pour) that the plan's copper cuts off its pour as
    /// a predicted violation, graded by the pads cut off (`topo::pourplan`). false (default) =
    /// not priced in the plan (the stitching after the drawing repairs what it can).
    pub pour_cuts: bool,
    /// tw4-r2 (3) (`[capacity] pour_cut_cells`): raster cells per pour layer of the plan's pour
    /// check (coarser = faster; the check of the drawn copper uses 4 M).
    pub pour_cut_cells: f64,
    /// C0 (`[run] stop_after`, measurement): `"plan"` ends every run of the topological core
    /// after the plan of its first cycle (later cycles need the drawing's feedback), before the
    /// drawing; the result has no copper and its warnings carry the plan metrics line. `""`
    /// (default): the full run.
    pub stop_after: StopAfter,
    /// D7 (`topor.toml [diffpair] enabled`): route the pairs of `rules.diff_pairs` as coupled
    /// pairs (true, default); false leaves their connections unrouted with the reason
    /// "diff pair: not in the rough version" (the behaviour before D7).
    pub diffpair_route: bool,
    /// D7 (`[diffpair] zip_max_mm`): how far from a pad (or via) along the pair's centre line the
    /// two halves may stay apart before they zip at the pair gap (the fan-out zone, TopoR's movable
    /// split; the drawing tries the nearest legal zip point first). nm.
    pub diffpair_zip_max_nm: i64,
    /// D7 (`[diffpair] via_pair_axes`): allowed directions (degrees) of the line through the two
    /// vias of a via pair.
    pub diffpair_via_axes: Vec<f64>,
    /// 5.4 (`topor.toml [vias] size`): which via the router puts at a layer change, in the plan
    /// (room, via sites) and in the drawing. `"net_class"` (default, the behaviour before 5.4) =
    /// the net class via first, then the smaller pre-defined vias for tight spots
    /// ([`crate::vias::via_sizes`]). `"board_min"` = the smallest via the Board Setup minimums
    /// allow (min via diameter, min through-hole drill, min annular ring: the supplier's
    /// capability) that still carries the trace's current: drill = the smallest with
    /// pi x drill >= the track width (a diff pair: its `diff_pair_width`), rounded up to
    /// `via_drill_grid_nm`; diameter = max(min via diameter, drill + 2 x min annular ring)
    /// (user rule 2026-11-10, memory power-via-rules rule 0; [`crate::vias::rule_size`]).
    pub via_size: ViaSize,
    /// 5.4 (`[vias] drill_grid_mm`): with `via_size = "board_min"` the drill is rounded up to a
    /// multiple of this (nm; default 0.01 mm; a fab usually offers 0.05 mm steps). 0 = no rounding.
    pub via_drill_grid_nm: i64,
    /// 5.4 (`[vias] pair_max_mm`): for `via_pair_move` (5.8) the length scale of a graded
    /// stretch price, not a cutoff (Luzin-Popov 2013 p. 2: "shorter than a given length, e.g.
    /// 10 mm") (`topo::viaopt::pair_len_price`: one via at this length,
    /// growing with the square of the length).
    pub via_pair_max_mm: f64,
    /// 5.8 (`[vias] pair_move`): the obstructing-wire half of the local via-pair minimisation in
    /// the TopoR loop (every cycle; Luzin, Popov & Popov 2013 p. 134 step 8.1
    /// and fig. 1; Luzin 2013 p. 104 fig. 21c): for a wire that dives to another layer and comes
    /// back over a stretch (priced by its length on the scale `via_pair_max_mm`), the wires that cross that stretch on the
    /// wire's own layer are laid again together round it (as if the stretch were on that layer),
    /// so the wire needs neither via; kept only when the archive's evaluation of the whole board
    /// drops by more than that stretch price (a priced move, never a gate).
    pub via_pair_move: bool,
    /// thick-layer r3 (`topor.toml [search] free_crossing`): the crossing price of a connection
    /// whose two terminal pads are drilled (it can take either layer with no via) is multiplied
    /// by this where the crossing leaves its path a free layer; 1 = the full price for every
    /// crossing (main).
    pub free_crossing: f64,
    /// 5.4 (`[vias] relocate`): the plan puts every via at the point of its free interval where
    /// the forces of the copper around it balance (Dayan & Dai 1991; TopoR FreeStyle "Shift
    /// vias", 6.3 manual p. 179; Luzin-Popov 2013 p. 3), equal clearance between two neighbours,
    /// and the drawing takes that site first. A move never raises the predicted violations.
    /// Own pads push too (force only, no rule). Needs `search_length == "taut"` (skipped with a
    /// warning otherwise: the "even" corridor is no wire path).
    pub via_relocate: bool,
    /// 5.4 (`[search] branch_relocate`): the plan moves each free junction (T-point) of a net
    /// tree to the point of least length of its three arms (the Fermat / Steiner point, all
    /// angles < 120 degrees), and pulls a junction out of a pad when the two arms at the pad meet
    /// at less than 120 degrees; a junction whose arms meet at >= 120 degrees at a pad goes into
    /// that pad (Popov & Popov EDN 2013; Dayan & Dai 1991 pp. 2-5). Any-angle point; with the
    /// octilinear drawing style the point of least octilinear length (`viaopt::fermat_octi`).
    pub branch_relocate: bool,
    /// 5.4 (`[vias] between_crossings`): a via sits strictly between the two events of its
    /// interval (crossings, tees, one-layer triangles, narrow passes), never in a crossing's own
    /// triangle (Polubasov 2001 p. 4: a layer change lies on the wire piece between two vertices
    /// of the domain graph, the crossings). The plan (layer refinement, via sites, the TopoR
    /// loop's price) counts an interval without a triangle there as a via without a site; the
    /// drawing searches only those triangles. false = the interval includes the triangles of its
    /// events (before 5.4; Q15: wiccon, a via planned in the crossing's triangle cannot be drawn
    /// and the wire is forced across other nets).
    pub via_between: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            margin_nm: 0,
            wall_clock_s: 600.0,
            timeout_mode: TimeoutMode::default(),
            timeout_scope: TimeoutScope::default(),
            timeout_overrun_s: OVERRUN_AUTO,
            limit_grace_s: 30.0,
            drawing_grace_s: 300.0,
            detour_factor: 2.0,
            factors: Default::default(),
            seed: 0,
            scope: Scope::default(),
            test: TestOpts::default(),
            load_warnings: Vec::new(),
            dangling_ends: DanglingEnds::default(),
            plane_signals: Permit::default(),
            allowed_drills_nm: Vec::new(),
            via_in_pad: false,
            plane_vias: true,
            net_priority: BTreeMap::new(),
            exclude_nets: Vec::new(),
            ignore_pads: Vec::new(),
            pour_served: BTreeMap::new(),
            neck_to_pad: true,
            via_offset_sites: true,
            via_reach_price: false,
            crossing_rules: true,
            detour_k: 0.0,
            reroute_rounds: 6,
            stitch_islands: true,
            plane_join_islands: true,
            stitch_min_vias: 2,
            stitch_dogbone: true,
            stitch_per_area: true,
            stitch_pitch_x_nm: 5_000_000,
            stitch_pitch_y_nm: 5_000_000,
            stitch_lattice: StitchLattice::default(),
            stitch_on_grid: true,
            stitch_nudge_nm: 0,
            stitch_dropped: true,
            stitch_thin_nm: 1_000_000,
            stitch_area: false,
            plane_terminals: true,
            plane_share_vias: ShareVias::default(),
            plane_bga_refs: Vec::new(),
            plane_bga_share_cost: 100.0,
            plane_fanout: Fanout::default(),
            plane_fanout_exit_cost: 100.0,
            plane_fanout_side_mm: 0.5,
            plane_fanout_share_excess: 1.0,
            plane_fanout_course_cost: 0.0,
            plane_small_via_mm: 2.0,
            cleanup_safe: true,
            net_tree: NetTree::default(),
            steiner: false,
            search_length: SearchLength::default(),
            loop_restart: 2,
            restart: Restart::default(),
            restart_relays: 800,
            restart_min_cycles: 8,
            loop_relays: 0,
            table_lag: 0,
            best_penalty: false,
            loop_stable_window: 8,
            loop_via_start: 0.5,
            loop_via_end: 1.5,
            loop_time_share: 1.0,
            threads: 0,
            refine_lanes: 0,
            measure_reuse: true,
            loop_judge: LoopJudge::default(),
            local_depth: 1,
            draw_lanes: 0,
            loop_crossing: 0.25,
            crossing_vias: CrossingVias::default(),
            junction_pad_mm: 0.0,
            dangling_lead_mm: 0.0,
            dangling_lead_via: true,
            dangling_lead_choice: false,
            fuse_branches: true,
            fuse_pour_check: true,
            fuse_pour_rounds: 2,
            topo_rounds: 30,
            max_ripped: 5000,
            max_expansions: 2_000_000,
            objective: ObjectiveKind::default(),
            pick: Pick::default(),
            pick_shorts: true,
            short_weight: 1.0,
            error_weights: BTreeMap::new(),
            neck_via_mm: 10.0,
            neck_mm_per_mm2: 10.0,
            nosite_depth: 1.0,
            variants: 8,
            moves: false,
            max_moves: 400,
            fluctuation: 0.2,
            fluctuation_narrowing: 0.7,
            fluctuation_stuck: 2,
            fluctuation_reheat: 0.2,
            stable_gain_pct: 0.5,
            stop_when_stable: true,
            stable_patience: 0,
            runs: 5,
            allow_violations: true,
            neck_max_nm: 0,
            neck_from_pad: true,
            exit_taut: false,
            pad_exit_stubs: false,
            draw_style: DrawStyle::default(),
            draw_candidates: 4,
            any_angle: Permit::default(),
            acute: Permit::default(),
            bend_mm: 0.25,
            bend_spacing_mm: 0.5,
            short_leg_mm: 2.0,
            via_turn_share: 0.5,
            octi_room: true,
            draw_pull_taut: true,
            neck_trim: true,
            pad_tip_anchor: true,
            realise: Realise::default(),
            erbs_conflict_keep: KeepMode::default(),
            octi_order: OctiOrder::default(),
            octi_own_portals: true,
            octi_straighten: true,
            straighten_passes: 4,
            erbs_gap_keep_max_mm: 0.15,
            via_band_side: true,
            via_size_room: true,
            via_search_room: true,
            via_reach_short: true,
            via_shrink_price: 0.25,
            via_relocate_cost: ViaRelocateCost::default(),
            band_passes: 0,
            erbs_length_weight: 1.0,
            erbs_margin: 0.05,
            bundle_pull: 0.3,
            bundle_pull_range_mm: 0.0,
            grid_snap: GridSnap::default(),
            grid_track_nm: [0, 0],
            grid_via_nm: [0, 0],
            grid_origin_nm: [0, 0],
            reserve_via_sites: true,
            // thick-layer A/B tl3/tl4 (det s0): off; reasons in reports/thick-layer-20261123-0215.md.
            via_site_planned: false,
            via_site_lanes: false,
            via_site_slack: 1.0,
            via_site_window: ViaSiteWindow::default(),
            via_priority_weight: vec![0.0, 0.0],
            mixed_clearance: MixedClearance::default(),
            cut_radius_mm: 0.0,
            cut_report: String::new(),
            compass_cut_check: false,
            plan_report: true,
            stage_snapshots: false,
            cut_vias: true,
            via_cuts: true,
            via_best_point: false,
            via_over_ramp_mm: 0.0,
            oblique_price: 0.0,
            via_disc_height: false,
            via_site_price: ViaSitePrice::default(),
            via_pair_room: false,
            pad_exits: false,
            pad_exit_static: false,
            pour_cuts: false,
            pour_cut_cells: 1.0e5,
            stop_after: StopAfter::default(),
            diffpair_route: true,
            diffpair_zip_max_nm: 3_000_000,
            diffpair_via_axes: vec![0.0, 45.0, 90.0, 135.0],
            via_size: ViaSize::default(),
            via_drill_grid_nm: 10_000,
            via_pair_max_mm: 10.0,
            via_pair_move: true,
            free_crossing: 1.0,
            via_relocate: true,
            branch_relocate: false,
            via_between: true,
        }
    }
}

/// `Options::timeout_overrun_s` = `"auto"` (the default): the overrun cap equals `wall_clock_s`.
pub const OVERRUN_AUTO: f64 = -1.0;

/// `Options::timeout_overrun_s` on the wire: `"auto"` ([`OVERRUN_AUTO`]), `"none"` (= 0, no cap)
/// or seconds (`<= 0` = no cap; a negative number reads as 0, never as "auto").
mod overrun_cap {
    use super::OVERRUN_AUTO;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
        if *v == OVERRUN_AUTO {
            s.serialize_str("auto")
        } else {
            s.serialize_f64(*v)
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Seconds(f64),
            Word(String),
        }
        match Raw::deserialize(d)? {
            Raw::Seconds(v) => Ok(if v.is_finite() { v.max(0.0) } else { 0.0 }),
            Raw::Word(w) => match w.trim().to_ascii_lowercase().as_str() {
                "auto" => Ok(OVERRUN_AUTO),
                "none" => Ok(0.0),
                _ => Err(serde::de::Error::custom(format!("timeout_overrun_s: {w:?} is not a number of seconds, \"auto\" or \"none\""))),
            },
        }
    }
}

/// `Options::threads` / `refine_lanes` / `draw_lanes` on the wire: `"auto"` (= 0) or a count (0 reads as auto).
mod lanes_opt {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &usize, s: S) -> Result<S::Ok, S::Error> {
        if *v == 0 {
            s.serialize_str("auto")
        } else {
            s.serialize_u64(*v as u64)
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Count(u64),
            Word(String),
        }
        match Raw::deserialize(d)? {
            Raw::Count(n) => Ok(n.min(1024) as usize),
            Raw::Word(w) if w.trim().eq_ignore_ascii_case("auto") => Ok(0),
            Raw::Word(w) => Err(serde::de::Error::custom(format!("threads / refine_lanes / draw_lanes: {w:?} is not a count or \"auto\""))),
        }
    }
}

impl Options {
    /// The overrun cap in seconds past the limit (`timeout_overrun_s`; `"auto"` = `wall_clock_s`);
    /// `<= 0` = no cap. O(1).
    pub fn overrun_cap_s(&self) -> f64 {
        if self.timeout_overrun_s == OVERRUN_AUTO { self.wall_clock_s.max(0.0) } else { self.timeout_overrun_s.max(0.0) }
    }

    /// The options of an options JSON (fail fast, CH-15b, user 2026-12-04 "spelling should be
    /// corrected"): see [`Options::from_value`]; value errors keep serde's line / column.
    pub fn from_json(s: &str) -> Result<Self, String> {
        if s.trim().is_empty() {
            return Ok(Options::default());
        }
        let v: serde_json::Value = serde_json::from_str(s).map_err(|e| format!("options json: {e}"))?;
        let warnings = check_options_keys(&v)?;
        // parsed again from the text: serde's value errors keep their line / column
        let o: Options = serde_json::from_str(s).map_err(|e| format!("options json: {e}"))?;
        o.checked(warnings)
    }

    /// The options of an options JSON value (the shared load check): an unknown key (top level,
    /// `scope`, `test`, `factors`), value or `[factors]` factor name / value is an error naming the
    /// key and the closest known one; a key of [`REMOVED_KEYS`] is ignored with a warning
    /// ([`Options::load_warnings`]). O(keys x known keys).
    pub fn from_value(v: serde_json::Value) -> Result<Self, String> {
        let warnings = check_options_keys(&v)?;
        let o: Options = serde_json::from_value(v).map_err(|e| format!("options json: {e}"))?;
        o.checked(warnings)
    }

    /// `self` with the load `warnings` after the `[factors]` check (names and values).
    fn checked(mut self, warnings: Vec<String>) -> Result<Self, String> {
        crate::topo::factors::Registry::from_config(crate::topo::factors::standard_factors(), &self.factors).map_err(|e| format!("options json: {e}"))?;
        self.load_warnings = warnings;
        Ok(self)
    }
}

/// The load warnings of the options JSON value `v`, or the error of its first unknown key.
fn check_options_keys(v: &serde_json::Value) -> Result<Vec<String>, String> {
    let known = serde_json::to_value(Options::default()).map_err(|e| format!("options json: {e}"))?;
    let mut warnings = Vec::new();
    check_keys(v, &known, None, &mut warnings)?;
    for t in ["scope", "test", "factors"] {
        check_keys(&v[t], &known[t], Some(t), &mut warnings)?;
    }
    Ok(warnings)
}

/// Options keys removed on purpose (the classic router's in the CL cleanup 2026-11-09, M6
/// 2026-11-18, FF-1 / FF-2 / CH 2026-12-03..04; the test switches CH-15b moved into `test`): an
/// old options JSON (a replayed run) that sets one loads with a warning, the key ignored. A key of
/// a nested table is `table.key`.
pub const REMOVED_KEYS: &[&str] = &[
    "scope.unrouted_only",
    "blame_vias", "capacity_model", "continue_rounds", "crossing_split", "detour_reference",
    "detour_reference_budget_pct", "direction_cost", "draw_test_drawonly", "draw_test_reverse", "drawing_feedback",
    "drc_loop_cap", "drc_spots", "edges_test", "escape", "escape_budget", "escape_kappa", "escape_offer", "escape_share",
    "escape_take", "escape_walk", "existing_copper", "exit_stubs", "expert", "failed_pressure", "feedback_max_rip", "finish_patience", "finish_when_stable",
    "float_wire", "forced_shrink", "free_wire_cross", "history_fade", "initial", "junction_angle_exp",
    "keep_failed_vias", "lane_walls", "layer_direction", "loop_history", "loop_history_fade", "loop_p4",
    "loop_p4_test_fail", "loop_shadow", "max_vias_per_connection", "min_gain_pct", "mm_per_via", "neck_in_drawing",
    "opt_branch_move", "opt_loop", "opt_site_move", "opt_site_move_detour", "osc_amp_max", "osc_amp_min",
    "oscillation", "overflow_softness", "pad_bridge_max_nm", "partial_routes", "pathfinder_iter_cap", "patience",
    "pattern_moves", "pattern_share", "pattern_stuck", "pinned", "plane_via_max_nm", "plane_via_ring",
    "plane_via_share", "plane_via_share_max_nm", "pour_cut_cost_nm", "pour_listed_via_goals", "preloop_p4",
    "profile", "reduction_len_slack_pct", "refine_reference", "refine_test_window", "refit_forced",
    "relax_iter_cap", "relay_count_fade", "reserved_keep_neck", "rip_pass", "ripup_growth", "ripup_max_per_pair",
    "skip_self_check", "soft_cuts", "stable_window", "stitch_pitch_nm", "strict_unfit_edges", "thermal_pad_vias",
    "via_cost_by_code", "via_cost_by_net", "via_cost_nm", "via_pair_hold", "via_pair_min", "via_pair_one_side",
    "via_reduce", "via_reduction", "via_relaxation", "via_shift_mm", "via_shove", "zero_slack_failed",
    "zero_slack_retry",
];

/// The keys of the JSON object `got` checked against those of `known` (one table: the top level
/// or `table`): unknown = `Err` with the closest known key, removed = a warning.
fn check_keys(got: &serde_json::Value, known: &serde_json::Value, table: Option<&str>, warnings: &mut Vec<String>) -> Result<(), String> {
    let (Some(got), Some(known)) = (got.as_object(), known.as_object()) else { return Ok(()) };
    for k in got.keys().filter(|k| !known.contains_key(*k)) {
        let at = table.map_or("at the top level".to_string(), |t| format!("in `{t}`"));
        let full = table.map_or(k.clone(), |t| format!("{t}.{k}"));
        if REMOVED_KEYS.contains(&full.as_str()) {
            let moved = if table.is_none() && known["test"].get(k).is_some() { format!(" (now `test.{k}`)") } else { String::new() };
            warnings.push(format!("options: `{full}` was removed{moved}; ignored"));
            continue;
        }
        let near = known.keys().min_by_key(|c| edit_distance(k, c)).map_or(String::new(), |c| format!("; did you mean `{c}`?"));
        return Err(format!("options json: unknown key `{k}` {at}{near}"));
    }
    Ok(())
}

/// Levenshtein distance of two keys (bytes). O(|a| x |b|).
pub(crate) fn edit_distance(a: &str, b: &str) -> usize {
    let b = b.as_bytes();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.bytes().enumerate() {
        let mut diag = row[0];
        row[0] = i + 1;
        for j in 0..b.len() {
            let up = row[j + 1];
            row[j + 1] = (diag + usize::from(ca != b[j])).min(up + 1).min(row[j] + 1);
            diag = up;
        }
    }
    row[b.len()]
}

/// Engine output / writer input: a track item or a via.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Item {
    Via(ViaItem),
    Track(TrackItem),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackItem {
    pub net: i32,
    pub layer: u32,
    pub width: i64,
    pub prim: TrackPrim,
    #[serde(default)]
    pub group: Option<String>,
    /// Smoother output: id of the wire this item belongs to (`WireReport.id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViaItem {
    /// Always `"via"`.
    pub kind: String,
    pub net: i32,
    pub at: Pt,
    pub d: i64,
    #[serde(default)]
    pub drill: i64,
    #[serde(default)]
    pub layers: Vec<u32>,
    #[serde(default)]
    pub group: Option<String>,
    /// Router output: id of the wire this via belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire: Option<usize>,
}

impl Item {
    /// Parse a JSON array of items (KiCad frame, as on the wire).
    pub fn list_from_json(s: &str) -> Result<Vec<Item>, String> {
        if s.trim().is_empty() {
            return Ok(Vec::new());
        }
        serde_json::from_str(s).map_err(|e| format!("items json: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::Options;

    /// M0 (user 2026-11-12, "change the options to match TopoR"): the defaults are the TopoR method
    /// (Polubasov 2010): initial routing once, taut lengths, TopoR's loop on the topology, no drawing feedback, the vias relocated between their
    /// crossings (the plugin's `auto` with taut), and every capacity judgement priced (the per-edge
    /// capacity model; the cut model was deleted 2026-12-04, user "clean slate"). The plugin's
    /// schema (`plugin/topor/schema.py`) has the same defaults (tests/plugin/test_config.py).
    #[test]
    fn m0_defaults_are_the_topor_method() {
        let o = Options::default();
        assert_eq!(o.search_length, super::SearchLength::Taut);
        assert!(o.via_relocate && o.via_between);
    }

    /// User 2026-11-13: direct engine callers get the overrun cap by default ("auto" =
    /// `wall_clock_s`); the KiCad dialog passes 0 (no cap). JSON says "auto", "none" or seconds.
    #[test]
    fn the_limit_grace_defaults_to_30_s_and_reads_a_number() {
        let o = Options::default();
        assert_eq!(o.limit_grace_s, 30.0);
        assert_eq!(serde_json::to_value(&o).unwrap()["limit_grace_s"], 30.0);
        assert_eq!(Options::from_json(r#"{"limit_grace_s": 0}"#).map(|o| o.limit_grace_s), Ok(0.0));
        assert_eq!(Options::from_json(r#"{"limit_grace_s": -1}"#).map(|o| o.limit_grace_s), Ok(-1.0));
        assert_eq!(Options::from_json("{}").map(|o| o.limit_grace_s), Ok(30.0));
        assert_eq!(Options::from_json(r#"{"limit_grace_s": -5}"#).map(|o| o.limit_grace_s), Ok(-5.0));
        assert_eq!(o.drawing_grace_s, 300.0);
        assert_eq!(Options::from_json("{}").map(|o| o.drawing_grace_s), Ok(300.0));
        assert_eq!(Options::from_json(r#"{"drawing_grace_s": -5}"#).map(|o| o.drawing_grace_s), Ok(-5.0));
        assert_eq!(Options::from_json(r#"{"drawing_grace_s": 0}"#).map(|o| o.drawing_grace_s), Ok(0.0));
    }

    #[test]
    fn the_overrun_cap_is_auto_by_default_and_reads_auto_none_or_seconds() {
        let o = Options::default();
        assert_eq!(o.timeout_overrun_s, super::OVERRUN_AUTO);
        assert_eq!(o.overrun_cap_s(), o.wall_clock_s);
        let v = serde_json::to_value(&o).expect("options serialise");
        assert_eq!(v["timeout_overrun_s"], "auto", "self-documenting on the wire");
        let o2: Options = serde_json::from_value(v).expect("round trip");
        assert_eq!(o2, o);
        let parse = |j: &str| Options::from_json(j).map(|o| (o.timeout_overrun_s, o.overrun_cap_s()));
        assert_eq!(parse(r#"{"wall_clock_s": 120}"#), Ok((super::OVERRUN_AUTO, 120.0)), "auto follows the limit");
        assert_eq!(parse(r#"{"wall_clock_s": 120, "timeout_overrun_s": "auto"}"#), Ok((super::OVERRUN_AUTO, 120.0)));
        assert_eq!(parse(r#"{"wall_clock_s": 120, "timeout_overrun_s": 0.0}"#), Ok((0.0, 0.0)), "the KiCad dialog: no cap");
        assert_eq!(parse(r#"{"wall_clock_s": 120, "timeout_overrun_s": "none"}"#), Ok((0.0, 0.0)));
        assert_eq!(parse(r#"{"wall_clock_s": 120, "timeout_overrun_s": -1}"#), Ok((0.0, 0.0)), "a negative number is no cap, never auto");
        assert_eq!(parse(r#"{"wall_clock_s": 120, "timeout_overrun_s": 30}"#), Ok((30.0, 30.0)));
        assert_eq!(parse(r#"{"wall_clock_s": 0, "timeout_overrun_s": "auto"}"#), Ok((super::OVERRUN_AUTO, 0.0)), "no limit: no cap");
        assert!(parse(r#"{"timeout_overrun_s": "soon"}"#).is_err());
    }
}
