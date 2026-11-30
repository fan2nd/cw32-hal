//! Motor and analog front-end parameters.

#[path = "../../common/analog.rs"]
mod analog;
pub use analog::*;
pub use crate::sensor::ENCODER_COUNTS_PER_REV;

pub const CURRENT_BIAS_MV: u32 = 2_500;
pub const ADC_FULL_SCALE_COUNTS: i32 = 2_048;
pub const ALIGNMENT_ELECTRICAL_OFFSET: u16 = 0;
pub const DIRECTION_TEST_IQ_Q15: i16 = 400;
pub const DIRECTION_MIN_DELTA_COUNTS: i32 = 4;
pub const BUS_MIN_MV: u32 = 8_000;
pub const BUS_MAX_MV: u32 = 16_000;
