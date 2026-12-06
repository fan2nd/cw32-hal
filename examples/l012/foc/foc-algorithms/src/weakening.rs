//! JD4631 field weakening at a 1 kHz supervisor rate. Currents use ADC counts.
#[derive(Default)]
pub struct FieldWeakening {
    span: i32,
    id: i16,
}

impl FieldWeakening {
    pub const fn new() -> Self {
        Self { span: 0, id: 0 }
    }

    pub fn update(&mut self, enabled: bool, duty_span: u16) -> (i16, i16) {
        self.update_for::<{ crate::RUN_CURRENT_COUNTS }>(enabled, duty_span)
    }

    pub fn update_for<const CURRENT_RADIUS: i16>(
        &mut self,
        enabled: bool,
        duty_span: u16,
    ) -> (i16, i16) {
        self.regulate::<CURRENT_RADIUS, 81>(enabled, duty_span)
    }

    pub fn update_encoder(&mut self, enabled: bool, duty_span: u16) -> (i16, i16) {
        self.regulate::<{ crate::RUN_CURRENT_COUNTS }, 121>(enabled, duty_span)
    }

    fn regulate<const CURRENT_RADIUS: i16, const LEVELS: usize>(
        &mut self,
        enabled: bool,
        duty_span: u16,
    ) -> (i16, i16) {
        const {
            assert!(LEVELS > 0 && CURRENT_RADIUS as usize >= LEVELS - 1);
        }
        let min_id = -((LEVELS - 1) as i16);
        self.id = self.id.max(min_id);
        self.span += (i32::from(duty_span) - self.span) / 8;
        if enabled && self.span > 25_500 {
            self.id = (self.id - 1).max(min_id);
        } else if !enabled || self.span < 24_000 {
            self.id = (self.id + 1).min(0);
        }
        (self.id, Self::iq_budget::<CURRENT_RADIUS, LEVELS>(self.id))
    }

    pub fn iq_budget<const CURRENT_RADIUS: i16, const LEVELS: usize>(id: i16) -> i16 {
        const {
            assert!(LEVELS > 0 && CURRENT_RADIUS as usize >= LEVELS - 1);
        }
        // One entry per supported Id magnitude, including zero.
        let limits = &const {
            let mut limits = [0i16; LEVELS];
            let mut d = 0;
            while d < limits.len() {
                limits[d] = ((CURRENT_RADIUS as i32).pow(2) - (d as i32).pow(2)).isqrt() as i16;
                d += 1;
            }
            limits
        };
        limits[id.unsigned_abs() as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoder_weakening_reaches_minus_120_inside_one_amp_circle() {
        let mut fw = FieldWeakening::new();
        assert_eq!(fw.update_encoder(false, 0), (0, 410));
        for _ in 0..200 {
            fw.update_encoder(true, 32_768);
        }
        assert_eq!(fw.update_encoder(true, 32_768), (-120, 392));
    }

    #[test]
    fn voltage_demand_and_release_stay_within_current_circle() {
        let mut fw = FieldWeakening::new();
        for _ in 0..200 {
            assert_eq!(fw.update(false, 30_000), (0, 410));
        }
        for n in 1..=100 {
            let (id, iq) = fw.update(true, 30_000);
            assert_eq!(id, -n.min(80));
            assert!(i32::from(id).pow(2) + i32::from(iq).pow(2) <= 410 * 410);
        }
        for _ in 0..200 {
            fw.update(true, 24_750);
        }
        assert_eq!(fw.id, -80);
        for _ in 0..200 {
            fw.update(true, 20_000);
        }
        assert_eq!(fw.update(false, 30_000), (0, 410));
    }
}
