//! Shared test support for engine/tests (code-health D2): `mod common;` in a test file. Each test
//! binary compiles this module on its own, so a helper one binary does not use is no warning.
#![allow(dead_code)]

use topor_engine::model::BoardModel;

/// Nanometres per millimetre (the engine's unit).
pub const MM: f64 = 1e6;

/// The eprom-to-kernal crop: the small default-CI board.
pub fn eprom() -> BoardModel {
    BoardModel::from_json(include_str!("../fixtures/eprom-to-kernal-ripped.json")).expect("fixture parses")
}

/// The model JSON at `tests/fixtures/<rel>`.
pub fn fixture(rel: &str) -> BoardModel {
    let path = format!("{}/tests/fixtures/{rel}", env!("CARGO_MANIFEST_DIR"));
    BoardModel::from_json(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))).expect("fixture parses")
}
