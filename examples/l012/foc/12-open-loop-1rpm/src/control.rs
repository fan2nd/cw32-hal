//! Mechanical angle is Q14 turns. PLL velocity is encoder counts/ms in Q16.

pub const TURN: i32 = 16384;
const ONE_RPM: i32 = (TURN * 65536 + 30000) / 60000;
pub fn delta(angle: u16, previous: u16) -> i32 {
    (i32::from(angle) - i32::from(previous) + TURN / 2).rem_euclid(TURN) - TURN / 2
}

pub struct Pll {
    phase: i32,
    pub velocity: i32,
}

impl Pll {
    pub fn new(raw: u16) -> Self {
        Self {
            phase: i32::from(raw) << 16,
            velocity: 0,
        }
    }

    pub fn observe(&mut self, raw: u16, dt_us: i32) {
        const MASK: i32 = (TURN << 16) - 1;
        let advance = (i64::from(self.velocity) * i64::from(dt_us) / 1000) as i32;
        let prediction = self.phase.wrapping_add(advance) & MASK;
        let half = 1 << 29;
        let residual = (((i32::from(raw) << 16) - prediction + half) & MASK) - half;
        // Double observer pole at 0.5 for nominal 1 ms samples.
        self.phase = (prediction + residual - residual / 4) & MASK;
        self.velocity += residual / 4;
    }
}

pub struct SpeedPi {
    kp: i32,
    ki: i32,
    integral: i32, // Q16 current counts
}

impl SpeedPi {
    /// Gains are Iq counts per rpm and Iq counts per rpm per second.
    pub fn new(kp: i32, ki: i32) -> Self {
        Self {
            kp,
            ki,
            integral: 0,
        }
    }

    pub fn update(
        &mut self,
        target_rpm: i32,
        velocity: i32,
        dt_us: i32,
        limit: i32,
        feedforward: i32,
    ) -> i16 {
        let error = target_rpm * ONE_RPM - velocity;
        let p = (i64::from(error) * i64::from(self.kp) / i64::from(ONE_RPM)) as i32;
        let increment = (i64::from(error) * i64::from(dt_us) * i64::from(self.ki) * 65536
            / (i64::from(ONE_RPM) * 1_000_000)) as i32;
        let output = feedforward + p + (self.integral >> 16);
        if output.abs() < limit || output.signum() != increment.signum() {
            self.integral = self
                .integral
                .saturating_add(increment)
                .clamp(-limit << 16, limit << 16);
        }
        (feedforward + p + (self.integral >> 16)).clamp(-limit, limit) as i16
    }
}
