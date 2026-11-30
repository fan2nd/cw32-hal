//! Hardware peripherals and fixed-point conversions for the L012 FOC example.

#[path = "../../common/hardware.rs"]
mod board;
pub use board::*;


/// Keep sub-degree precision without overflowing a 32-bit product.
pub fn deci_degrees(counts: i32) -> i32 {
    counts / 16384 * 3600 + counts % 16384 * 3600 / 16384
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_turns_cross_encoder_wrap_in_both_directions() {
        let mut previous = 16000;
        let mut counts = 0;
        for (step, expected) in [(128, 7200), (-128, 0), (-128, -7200)] {
            for _ in 0..256 {
                let next = (i32::from(previous) + step).rem_euclid(16384) as u16;
                counts += angle_delta(next, previous);
                previous = next;
            }
            assert_eq!(deci_degrees(counts), expected);
        }
    }
}
