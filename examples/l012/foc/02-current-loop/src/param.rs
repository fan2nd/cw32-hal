//! Motor and analog front-end parameters.

#[path = "../../common/analog.rs"]
mod analog;
pub use analog::*;
pub use crate::sensor::ENCODER_COUNTS_PER_REV;

pub const BUS_MIN_MV: u32 = 8_000;
pub const BUS_MAX_MV: u32 = 16_000;
