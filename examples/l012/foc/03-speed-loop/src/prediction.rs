//! Electrical angle in Q16 turns, referenced to a free-running PCLK/64 clock.
#[derive(Clone, Copy)]
pub struct Rotor {
    angle: u16,
    stamp: u16,
    rate_q16: i32,
}

impl Rotor {
    pub const ZERO: Self = Self { angle: 0, stamp: 0, rate_q16: 0 };

    pub fn new(angle: u16, cs: u16, rpm_x64: i32, signed_pairs: i32, hz: u32) -> Self {
        // 5 us typical MT6701 propagation delay at constant speed.
        let delay = (hz * 5 + 500_000) / 1_000_000;
        let rate = i64::from(rpm_x64) * i64::from(signed_pairs) * (1 << 24)
            / (15 * i64::from(hz));
        Self { angle, stamp: cs.wrapping_sub(delay as u16), rate_q16: rate as i32 }
    }

    pub fn at(self, time: u16) -> u16 {
        // Only the low 16 angle bits survive. The modular product is exact
        // even on multi-turn motion; signed time also permits back-projection.
        let dt = i32::from(time.wrapping_sub(self.stamp) as i16);
        self.angle.wrapping_add((dt.wrapping_mul(self.rate_q16) >> 16) as u16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wrap_and_project_both_events_from_one_frame() {
        for dir in [-1, 0, 1] {
            let s = Rotor::new(65530, 3, 900*64, dir*11, 1_500_000);
            for dt in [-8i32, 0, 8, 47, 94, 750] {
                let t = (3u16).wrapping_sub(8).wrapping_add(dt as u16);
                let expected = (65530.0 + dir as f64 * 165.0 * dt as f64 * 65536.0 / 1_500_000.0).floor() as i32 as u16;
                assert!((s.at(t).wrapping_sub(expected) as i16).abs() <= 1);
            }
        }
    }
}
