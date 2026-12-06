//! Project mechanical Iq onto a fixed mechanical-angle basis, once per direction.
use super::{TURN, sin_cos_q15_lut};

#[derive(Clone, Copy, PartialEq)]
pub enum Stage {
    Learn,
    Baseline,
    Iq,
    Id,
}

pub const STAGES: [Stage; 4] = [Stage::Learn, Stage::Baseline, Stage::Iq, Stage::Id];

fn basis(raw: u16) -> [i16; 4] {
    let phase = raw.wrapping_mul(4 * 66);
    let (s, c) = sin_cos_q15_lut(phase);
    let (s4, c4) = sin_cos_q15_lut(phase.wrapping_mul(4));
    [s, c, s4, c4]
}

#[derive(Default)]
pub struct Harmonics {
    sums: [i32; 4],
    covered: i32,
    pub coefficients_q8: [i32; 4],
}

impl Harmonics {
    pub fn observe(&mut self, raw: u16, progress: i32, dir: i32, iq: i16) {
        // Only integrate newly traversed arc. Backtracking and pauses add no weight.
        let end = progress.min(TURN);
        let width = end - self.covered;
        if width <= 0 {
            return;
        }
        self.covered = end;
        let mid = raw.wrapping_sub(((progress - end + width / 2) * dir) as u16);
        // Q8 basis * 410 counts * 16384 ticks fits signed 32 bits per lap.
        for (sum, b) in self.sums.iter_mut().zip(basis(mid)) {
            *sum += ((i32::from(b) + 64) >> 7) * i32::from(iq) * width;
        }
        if end == TURN {
            // Fourier factor 2 cancels the two-direction average. The odd
            // friction component cancels only to the extent it is symmetric.
            for (coeff, sum) in self.coefficients_q8.iter_mut().zip(self.sums) {
                *coeff += sum / TURN;
            }
            self.sums = [0; 4];
            self.covered = 0;
        }
    }

    pub fn correction(&self, raw: u16) -> i32 {
        let mut sum = 0;
        for (coeff, b) in self.coefficients_q8.iter().zip(basis(raw)) {
            sum += coeff * ((i32::from(b) + 64) >> 7);
        }
        (sum + 32768) >> 16
    }
}
