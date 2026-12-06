//! One bounded mechanical command arc, measured in MT6701 counts.
pub const TRAVEL: i32 = 12_288;
const TURN: i32 = 16_384;
const WINDOW: i32 = 64;

/// On enable, choose the encoder revolution nearest the commanded travel arc.
/// Subsequent feedback uses accumulated deltas, including excursions past zero.
pub fn initial_position(relative: i32) -> i32 {
    (relative + (TURN - TRAVEL) / 2).rem_euclid(TURN) - (TURN - TRAVEL) / 2
}

// Kp = 1/4 Iq count per encoder count; Kd = 2 Iq counts per rpm.
const ASSIST_MAX: u32 = 64;
const ASSIST_FADE_RPM_X8: u32 = 5 * 8;
#[path = "../../common/current_budget.rs"]
mod current_budget;
const IQ_LIMIT: i32 = current_budget::RUN_CURRENT_COUNTS as i32;

#[derive(Default)]
pub struct PositionControl {
    quiet_since: Option<u32>,
    pub settled: bool,
}

impl PositionControl {
    /// Mechanical Iq demand. D acts on measured velocity to avoid setpoint kick.
    pub fn update(&mut self, error: i32, rpm_x8: i32, now: u32) -> i16 {
        self.settled = if error.unsigned_abs() <= WINDOW as u32 && rpm_x8.unsigned_abs() <= 40 {
            now.wrapping_sub(*self.quiet_since.get_or_insert(now)) >= 200_000
        } else {
            self.quiet_since = None;
            false
        };
        let iq = error / 4 - rpm_x8 / 4;
        // One extra Iq count per encoder count outside the arrival window.
        // Fade the assist with measured speed so it releases as motion resumes.
        let amplitude = error
            .unsigned_abs()
            .saturating_sub(WINDOW as u32)
            .min(ASSIST_MAX);
        let weight = ASSIST_FADE_RPM_X8.saturating_sub(rpm_x8.unsigned_abs());
        let assist = (amplitude * weight / ASSIST_FADE_RPM_X8) as i32;
        (iq + error.signum() * assist).clamp(-IQ_LIMIT, IQ_LIMIT) as i16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drives_and_brakes_on_the_same_tick_in_both_directions() {
        assert_eq!(initial_position(TRAVEL), TRAVEL);
        assert_eq!(initial_position(TURN - 1), -1);
        for sign in [-1, 1] {
            let mut c = PositionControl::default();
            assert_eq!(c.update(sign * 655, 0, 0), (sign * 227) as i16);
            assert_eq!(c.update(sign * 3786, 0, 0), (sign * 410) as i16);
            assert_eq!(c.update(sign * 80, sign * 120, 1000), (-sign * 10) as i16);
        }
    }

    #[test]
    fn assists_the_observed_stall_but_releases_at_speed_and_inside_the_window() {
        for sign in [-1, 1] {
            let mut c = PositionControl::default();
            assert_eq!(c.update(sign * 168, 0, 0), (sign * 106) as i16);
            assert_eq!(c.update(sign * 168, sign * 20, 1000), (sign * 69) as i16);
            assert_eq!(c.update(sign * 168, sign * 40, 2000), (sign * 32) as i16);
            assert_eq!(c.update(sign * 64, 0, 3000), (sign * 16) as i16);
        }
    }

    #[test]
    fn holds_without_integral_and_corrects_a_disturbance() {
        let mut c = PositionControl::default();
        c.update(0, 0, 0);
        assert_eq!(c.update(0, 0, 200000), 0);
        assert!(c.settled);
        assert_eq!(c.update(80, 0, 201000), 36);
        assert!(!c.settled);
    }
}
