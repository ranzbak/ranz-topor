//! TopoR-style topological core: the router behind `route()` ([`core::route_topo`]).
//!
//! Fixed board: the projection ([`board`], [`cdt`](crate::cdt) on the fixed copper) and the plane
//! stubs ([`planes`]). Topology: initial routing in one plane with crossings allowed and net trees
//! ([`init`], [`state`], [`tree`]), layer assignment after Polubasov 2001 with the capacity
//! refinement ([`layers`], [`refine`], [`pack`]) and the plan's via sites ([`viaopt`]), crossing
//! rules ([`xrules`]), priced by the social factors ([`factors`]). Iteration (the default
//! `[optimize]` TopoR loop): [`optimise`] with the shared variant table ([`table`]); the topological
//! moves of [`moves`] / [`descent`] are opt-in. Drawing (once, at the end): [`erbs`] (with
//! [`radii`], [`octi`], [`exact`]) or the sequential [`draw`], then the steps after the drawing
//! (fuse, [`stitch`], [`tidy`]). [`cutflow`] / [`sheet`] (the per-layer cut test) feed the plan's
//! via-room measure ([`pack`], [`refine`], [`viaopt`]) and the drawing ([`erbs`]). Measurement
//! only: [`compass`], [`witness`], [`dwitness`], [`learn`], [`stats`].
pub mod board;
pub mod compass;
pub mod archive;
pub mod core;
pub mod descent;
pub mod cuts;
pub mod cutflow;
pub mod cutmodel;
pub mod demand;
pub mod diffpair;
pub mod draw;
pub mod erbs;
pub mod dwitness;
pub mod exact;
pub mod factors;
pub mod funnel;
pub mod gridsnap;
pub mod init;
pub mod layers;
pub mod learn;
pub mod planes;
pub mod plandump;
pub mod pourplan;
pub mod padexit;
pub mod schedule;
pub mod sheet;
pub mod radii;
pub mod refine;
pub mod par;
pub mod refine_par;
pub mod rtrace;
pub mod moves;
pub mod octi;
pub mod optimise;
pub mod prof;
pub mod pack;
pub mod padend;
pub mod joint;
pub mod state;
pub mod stitch;
pub mod table;
pub mod fusepour;
pub mod netconn;
pub mod tidy;
pub mod trace;
pub mod stats;
pub mod tree;
pub mod viacut;
pub mod viaopt;
pub mod xrules;
pub mod witness;
