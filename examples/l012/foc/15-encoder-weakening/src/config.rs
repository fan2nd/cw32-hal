//! FOC runtime configuration.

pub use crate::param::*;

pub const PWM_HZ: u32 = 16_000;
pub const SPEED_LOOP_HZ: u32 = 1_000;
pub const SPEED_PERIOD_US: u32 = 1_000_000 / SPEED_LOOP_HZ;
pub const READY_ZERO_SAMPLES: u32 = 1_600;
pub const POT_ZERO_COUNTS: u16 = 150;
pub const POT_MIN_COUNTS: u16 = 200;
pub const POT_MAX_COUNTS: u16 = 3523;
pub const POT_MAX_RPM: i32 = 1200;

pub use cw32_l012_foc_algorithms::RUN_CURRENT_COUNTS as IQ_LIMIT_COUNTS;
pub const CURRENT_TRIP_COUNTS: u16 = 2_000;
