//! Full throttle selects the Id sweep. Keep formatting out of both control interrupts.
use crate::config::{IQ_LIMIT_COUNTS, POT_MAX_RPM};
use crate::foc::weakening::FieldWeakening;
use crate::global::CURRENT_CONTROLLER;
use crate::sweep::{MAX_DEPTH, Point, Sweep};
use core::cell::Cell;
use cortex_m::interrupt::{Mutex, free};
use embassy_cw32::pac::ATIM;

pub(crate) use crate::sweep::Sample;
impl Sample {
    pub fn read(rpm: i32, bus_mv: u32) -> Self {
        let (a, b, c, id, iq) = free(|cs| {
            let ctrl = CURRENT_CONTROLLER.borrow(cs).borrow();
            (
                ATIM.ccr1().read().ccr1(),
                ATIM.ccr2().read().ccr2(),
                ATIM.ccr3().read().ccr3(),
                ctrl.measured_id,
                ctrl.measured_iq,
            )
        });
        let range = a.max(b).max(c) - a.min(b).min(c);
        let span = ((u32::from(range) << 15) / (1 + u32::from(ATIM.arr().read().arr()))) as u16;
        Self {
            rpm,
            bus_mv,
            id: id.into(),
            iq: iq.into(),
            span,
        }
    }
}

#[derive(Default)]
pub(crate) struct Comparison {
    sweep: Option<Sweep>,
    applied: i16,
}

static RESULT: Mutex<Cell<Option<Point>>> = Mutex::new(Cell::new(None));

impl Comparison {
    pub fn command(
        &mut self,
        target: i32,
        sample: Sample,
        regulator: &mut FieldWeakening,
    ) -> (i16, i16) {
        let desired = if target == POT_MAX_RPM {
            let sweep = self.sweep.get_or_insert_with(Sweep::default);
            if let Some(row) = sweep.observe(self.applied, sample) {
                free(|cs| RESULT.borrow(cs).set(Some(row)));
            }
            sweep.command()
        } else {
            self.sweep = None;
            regulator.update_encoder(target > 0, sample.span).0
        };
        self.applied += (desired - self.applied).signum();
        let limit =
            FieldWeakening::iq_budget::<IQ_LIMIT_COUNTS, { MAX_DEPTH as usize + 1 }>(self.applied);
        (self.applied, limit)
    }
}

pub fn report() {
    if let Some(row) = free(|cs| RESULT.borrow(cs).take()) {
        let s = row.mean;
        defmt::info!(
            "sweep fine={} ref={} rpm={} peak={} id={} iq={} bus_mv={} pwm_permille={} done={} best_id={}",
            row.fine,
            row.id,
            s.rpm,
            row.peak,
            s.id,
            s.iq,
            s.bus_mv,
            u32::from(s.span) * 1000 / 32768,
            row.done,
            row.best_id
        );
    }
}
