/// Nanometres per millimetre: the engine's unit is the nm (model, geometry); every mm <-> nm
/// conversion in the engine uses this one constant.
pub const MM: f64 = 1e6;
/// Arc sagitta below which an arc is emitted as a segment (23 §4.3), nm.
pub const MIN_SAGITTA_NM: f64 = 5.0;
/// Arc chord below which an arc is emitted as a segment (23 §4.3), nm.
pub const MIN_CHORD_NM: f64 = 10.0;

pub mod dist;
pub mod predicates;
pub mod grid;
pub mod kicad;
pub mod prim;
pub mod quant;
pub mod vec2;

pub use dist::{
    arc_arc, copper_gap, copper_gap_skeleton, dist_prim, dist_prim_skeleton, point_arc,
    point_circle, point_seg, point_skeleton, seg_arc, seg_seg, skeleton_closest_point,
    skeleton_gap, Skeleton, Track,
};
pub use grid::{Grid, GridError};
pub use prim::{Aabb, Arc, Circle, Prim, Seg};
pub use quant::{
    calc_arc_center, dequantise, is_degenerate_arc, outline_prims, quantise, quantise_chain,
    round_nm, IVec2, TrackPrim,
};
pub use vec2::{Orient, Vec2};
