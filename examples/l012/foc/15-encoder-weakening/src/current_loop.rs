//! ADC1 current-loop interrupt and the power-stage output gate.
use crate::config::CURRENT_TRIP_COUNTS;
use crate::global::*;
use crate::hardware::sin_cos_q15_lut;
use crate::telemetry::{Report, publish};
use crate::{
    foc::{FocController, svpwm},
    prediction::Rotor,
    timing::sample_clock,
};
use core::sync::atomic::Ordering;
use embassy_cw32::adc::{adc_irq_clear, adc_irq_enable_eos, adc_irq_eos, adc_irq_result};
use embassy_cw32::interrupt::typelevel::{ADC1, Handler};
use embassy_cw32::{self as hal, pac::ATIM};

/// SysTick owns the PWM handle, while the ADC ISR may asynchronously
/// force MOE low.  Always publish the gate before asserting MOE so the ISR can
/// never immediately undo a legitimate nonzero-pot command with the stale
/// zero state.
pub struct Adc1CurrentLoop;

impl Handler<ADC1> for Adc1CurrentLoop {
    unsafe fn on_interrupt() {
        if !adc_irq_eos::<hal::peripherals::ADC1>() {
            return;
        }
        // EOS is a level request on this ADC. Mask it before touching the
        // current-loop state so a pending/sticky flag cannot immediately
        // re-enter the handler and starve the outer loop.
        adc_irq_enable_eos::<hal::peripherals::ADC1>(false);
        let ia = adc_irq_result::<hal::peripherals::ADC1>(0).unwrap_or(0);
        let ib = adc_irq_result::<hal::peripherals::ADC1>(1).unwrap_or(0);
        CURRENT_ADC_A.store(ia, Ordering::Relaxed);
        CURRENT_ADC_B.store(ib, Ordering::Relaxed);
        adc_irq_clear::<hal::peripherals::ADC1>();

        let count = CURRENT_LOOP_COUNT.load(Ordering::Relaxed);
        CURRENT_LOOP_COUNT.store(count.wrapping_add(1), Ordering::Relaxed);

        // The ADC trigger remains armed while the outer-loop state machine is
        // waiting for a nonzero speed command. Keep the power stage hard-off
        // in that state instead of allowing stale PI output to reach CCRx.
        // During alignment the startup code owns the fixed duty vector; the
        // current ISR must drain EOS without clearing MOE or replacing it.
        if CURRENT_ALIGNMENT_ACTIVE.load(Ordering::Relaxed) != 0 {
            adc_irq_enable_eos::<hal::peripherals::ADC1>(true);
            return;
        }
        let output = CURRENT_OUTPUT_ENABLE.load(Ordering::Acquire);
        if output == 0 || CURRENT_FAULT.load(Ordering::Relaxed) != 0 {
            hal::timer::complementary_pwm::irq_moe::<hal::peripherals::ATIM>(false);
            adc_irq_enable_eos::<hal::peripherals::ADC1>(true);
            return;
        }

        let rotor = cortex_m::interrupt::free(|cs| ROTOR.borrow(cs).get());
        let period = u32::from(ATIM.arr().read().arr());
        let trigger = u32::from(ATIM.ccr4().read().ccr4());
        let (now, phase) = carrier_phase(period);
        // PWM2 OC4REF rises on the up-count compare. ADC1 takes two
        // consecutive samples (30 acquisition + 15 conversion cycles, PCLK/2).
        // Use the mean of the two hold instants for Clarke/Park.
        let elapsed = if phase >= trigger {
            phase - trigger
        } else {
            2 * period + phase - trigger
        };
        let adc_time = now
            .wrapping_sub(clock_ticks(elapsed))
            .wrapping_add(clock_ticks(105));
        let (sin, cos) = sin_cos_q15_lut(rotor.at(adc_time));
        let iq_reference = CURRENT_IQ_REFERENCE.load(Ordering::Relaxed);
        let voltage = cortex_m::interrupt::free(|cs| {
            let mut filter = CURRENT_SAMPLE_FILTER.borrow(cs).borrow_mut();
            let mut controller = CURRENT_CONTROLLER.borrow(cs).borrow_mut();
            if CURRENT_RESET.load(Ordering::Relaxed) != 0 {
                CURRENT_RESET.store(0, Ordering::Relaxed);
                controller.reset();
                filter.reset();
            }
            let currents = filter.sample(
                ia,
                ib,
                CURRENT_OFFSET_A.load(Ordering::Relaxed),
                CURRENT_OFFSET_B.load(Ordering::Relaxed),
            );
            if currents.a.unsigned_abs() > CURRENT_TRIP_COUNTS
                || currents.b.unsigned_abs() > CURRENT_TRIP_COUNTS
            {
                CURRENT_FAULT.store(1, Ordering::Release);
                hal::timer::complementary_pwm::irq_moe::<hal::peripherals::ATIM>(false);
                publish(Report::PhaseCurrent);
                return None;
            }
            controller.id_reference = CURRENT_ID_REFERENCE.load(Ordering::Relaxed);
            controller.iq_reference = iq_reference;
            controller.voltage_limit = 27_000; // Existing d-axis output range.
            let voltage = controller.update_dq_with_vq(currents, sin, cos, None, i16::MAX);
            Some(voltage)
        });
        let Some(voltage) = voltage else {
            adc_irq_enable_eos::<hal::peripherals::ADC1>(true);
            return;
        };
        let total = CURRENT_LOOP_TOTAL.load(Ordering::Relaxed);
        CURRENT_LOOP_TOTAL.store(total.wrapping_add(1), Ordering::Relaxed);
        if !apply_voltage(rotor, voltage, period) {
            publish(Report::PwmDeadline);
            CURRENT_FAULT.store(1, Ordering::Release);
            hal::timer::complementary_pwm::irq_moe::<hal::peripherals::ATIM>(false);
            adc_irq_enable_eos::<hal::peripherals::ADC1>(true);
            return;
        }
        // CCR writes are preloaded. Wait one full ADC trigger interval for
        // this start's duties to latch before connecting the power stage.
        if CURRENT_FAULT.load(Ordering::Relaxed) == 0 {
            if output == OUTPUT_PRIME {
                CURRENT_OUTPUT_ENABLE.store(OUTPUT_ENABLE_NEXT, Ordering::Release);
            } else if output == OUTPUT_ENABLE_NEXT {
                hal::timer::complementary_pwm::irq_moe::<hal::peripherals::ATIM>(true);
                CURRENT_OUTPUT_ENABLE.store(OUTPUT_RUNNING, Ordering::Release);
            }
        }
        adc_irq_enable_eos::<hal::peripherals::ADC1>(true);
    }
}

// Both timers use PCLK; ATIM has PSC=0, BTIM1 has divisor 64.
fn clock_ticks(counts: u32) -> u16 {
    ((counts + 32) >> 6) as u16
}

fn carrier_phase(top: u32) -> (u16, u32) {
    loop {
        let down = ATIM.cr1().read().dir();
        let now = sample_clock();
        let count = u32::from(ATIM.cnt().read().cnt());
        if ATIM.cr1().read().dir() == down {
            return (now, if down { 2 * top - count } else { count });
        }
    }
}

fn apply_voltage(rotor: Rotor, voltage: (i32, i32), top: u32) -> bool {
    // REP=0: preloads transfer at the next counter reversal. If inverse
    // Park/SVPWM straddles that event, retarget the following reversal
    // without integrating the current PI a second time.
    for _ in 0..2 {
        let (now, phase) = carrier_phase(top);
        let remaining = if phase < top {
            top - phase
        } else {
            2 * top - phase
        };
        let latch = now.wrapping_add(clock_ticks(remaining));
        let angle = rotor.at(latch);
        let (sin, cos) = sin_cos_q15_lut(angle);
        let (alpha, beta) = FocController::stationary_voltage(voltage, sin, cos);
        let duty = svpwm(alpha, beta);
        let compare = |d: u16| ((u32::from(d) * (top + 1)) >> 15) as u16;
        let (a, b, c) = (compare(duty.a), compare(duty.b), compare(duty.c));
        // Leave two BTIM ticks (128 peripheral clocks) for the three writes.
        if (latch.wrapping_sub(sample_clock()) as i16) > 2 {
            ATIM.ccr1().write(|v| v.set_ccr1(a));
            ATIM.ccr2().write(|v| v.set_ccr2(b));
            ATIM.ccr3().write(|v| v.set_ccr3(c));
            return true;
        }
        while (latch.wrapping_sub(sample_clock()) as i16) >= 0 {
            core::hint::spin_loop();
        }
    }
    false
}

hal::bind_interrupts!(pub struct Irqs {
    ADC1 => Adc1CurrentLoop;
});
