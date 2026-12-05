//! Time-based reference in encoder counts and counts/s, sampled every millisecond.
const ENCODER_CYCLES_PER_MOTOR_REV: i64 = 7;
pub(crate) const COUNTS_PER_SCREW_REV: i64 = ENCODER_CYCLES_PER_MOTOR_REV * 4 * 50;
pub(crate) const LEAD_UM: i64 = 500;
pub(crate) const fn counts(um: u32) -> i64 {
    (um as i64 * COUNTS_PER_SCREW_REV + LEAD_UM / 2) / LEAD_UM
}
const SHORT_BRAKE_ADVANCE_UM: u32 = 0;

pub(crate) const fn brake_counts(distance_um: u32) -> i64 {
    let advance = if distance_um <= 50 {
        counts(SHORT_BRAKE_ADVANCE_UM)
    } else {
        0
    };
    counts(distance_um) - advance
}

const CRUISE_CPS: i32 = 2800;
const RAMP_MS: i32 = 500;

pub struct Profile {
    distance: i32,
    ramp_ms: i32,
    full_speed_ms: i32,
}

impl Profile {
    pub fn new(distance: i32) -> Self {
        // Total area under two complementary speed ramps is peak * ramp time.
        // For short moves choose the shortest ramp respecting the same jerk bound.
        let mut lo = 1;
        let mut hi = RAMP_MS;
        while lo < hi {
            let mid = (lo + hi) / 2;
            if i64::from(CRUISE_CPS) * i64::from(mid).pow(3)
                >= i64::from(distance) * 1000 * i64::from(RAMP_MS).pow(2)
            {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        let full_speed_ms = ((distance * 1000 + CRUISE_CPS - 1) / CRUISE_CPS - lo).max(0);
        Self {
            distance,
            ramp_ms: lo,
            full_speed_ms,
        }
    }

    pub fn reference(&self, ms: i32) -> (i32, i32) {
        let area_ms = self.ramp_ms + self.full_speed_ms;
        let end = area_ms + self.ramp_ms;
        let peak = self.distance * 1000 / area_ms;
        if ms >= end {
            return (self.distance, 0);
        }
        if ms >= self.ramp_ms && ms <= area_ms {
            return (
                self.distance * (2 * ms - self.ramp_ms) / (2 * area_ms),
                peak,
            );
        }
        let t = ms.min(end - ms);
        let u = i64::from(t * 1024 / self.ramp_ms);
        let speed = (i64::from(peak) * u * u * (3072 - 2 * u) / (1 << 30)) as i32;
        // Integral of 3u² - 2u³ is u³(1 - u/2). Keep precision until
        // the shape is monotonic even at sub-count motion near the endpoints.
        let fraction_q20 = u * u * u * (2048 - u) / (1 << 21);
        let delta = (i64::from(self.distance) * i64::from(self.ramp_ms) * fraction_q20
            / (i64::from(area_ms) << 20)) as i32;
        (
            if ms < self.ramp_ms {
                delta
            } else {
                self.distance - delta
            },
            speed,
        )
    }
}

#[derive(Default)]
pub struct SpeedLoop {
    positions: [i32; 16],
    cursor: usize,
    integral: i32,
}

impl SpeedLoop {
    pub fn update(&mut self, position: i32, plan: (i32, i32)) -> (i32, i32, u8) {
        let previous = core::mem::replace(&mut self.positions[self.cursor], position);
        self.cursor = (self.cursor + 1) % self.positions.len();
        let measured = (position - previous) * 1000 / 16;
        let command = (plan.1 + (plan.0 - position) * 12).max(0);
        let error = command - measured;
        // Percent duty: speed feedforward plus Kp=0.01 and Ki=0.25 per second.
        let base = if command > 0 { 12 + command / 100 } else { 0 };
        let proportional = base + error / 100;
        let output = proportional + self.integral / 4000;
        if (output < 100 || error < 0) && (output > 0 || error > 0) {
            self.integral = (self.integral + error).clamp(-400_000, 400_000);
        }
        (
            command,
            measured,
            (proportional + self.integral / 4000).clamp(0, 100) as u8,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uncompensated_brake_matches_the_nominal_count() {
        for (um, expected) in [
            (10, 28),
            (50, 140),
            (51, 143),
            (5000, 14000),
            (10000, 28000),
        ] {
            assert_eq!(brake_counts(um), expected);
        }
        assert_eq!(counts(10), 28);
    }

    #[test]
    fn profiles_are_monotonic_and_stop_exactly_at_the_target() {
        for d in [28, 56, 137, 140, 143, 280, 700, 1400, 2800, 14000, 28000] {
            let p = Profile::new(d);
            assert_eq!(p.reference(0), (0, 0));
            let end = p.ramp_ms * 2 + p.full_speed_ms;
            let mut last = 0;
            for ms in 0..=end {
                let (x, v) = p.reference(ms);
                assert!((last..=d).contains(&x));
                assert!((0..=CRUISE_CPS).contains(&v));
                last = x;
            }
            assert_eq!(p.reference(end), (d, 0));
        }
    }
}
