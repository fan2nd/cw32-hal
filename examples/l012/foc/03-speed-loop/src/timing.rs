//! SysTick owns the outer controller; the higher-priority ADC1 owns the current PI.
use crate::{
    config::{POT_ZERO_COUNTS, PWM_HZ, READY_ZERO_SAMPLES, SPEED_LOOP_HZ, SPEED_PERIOD_US},
    control::ArmingGate,
    global::{CURRENT_FAULT, CURRENT_IQ_REFERENCE, CURRENT_LOOP_TOTAL, CURRENT_OUTPUT_ENABLE},
};
use core::cell::Cell;
use cortex_m::interrupt::{self, Mutex};
use embassy_cw32::{
    adc::adc_irq_result,
    peripherals::{ADC2, ATIM, BTIM1},
    Peri, timer::low_level::{Timer, Prescaler},
    timer::complementary_pwm::irq_moe,
};

use crate::speed::SpeedLoop;
use core::sync::atomic::{AtomicU32, Ordering};
use cortex_m::peripheral::{SCB, SYST, scb::SystemHandler, syst::SystClkSource};
use cortex_m_rt::exception;
use embassy_cw32::gpio::Output;

static HANDOFF: Mutex<Cell<Option<&'static mut SpeedLoop>>> = Mutex::new(Cell::new(None));

pub(crate) fn install(controller: &'static mut SpeedLoop) {
    interrupt::free(|cs| HANDOFF.borrow(cs).set(Some(controller)));
}
static TICKS: AtomicU32 = AtomicU32::new(0);

#[exception]
fn SysTick() {
    static mut CONTROL: Option<&'static mut SpeedLoop> = None;
    static mut ARM: ArmingGate = ArmingGate::new(READY_ZERO_SAMPLES / (PWM_HZ / SPEED_LOOP_HZ));
    static mut ARMED: bool = false;
    let ticks = TICKS.load(Ordering::Relaxed);
    TICKS.store(ticks.wrapping_add(1), Ordering::Release);
    if CONTROL.is_none() {
        *CONTROL = interrupt::free(|cs| HANDOFF.borrow(cs).take());
    }
    if let Some(control) = CONTROL.as_deref_mut() {
        if !*ARMED {
            // A missing ADC result cannot count toward the zero gesture.
            *ARMED = ARM.observe(
                adc_irq_result::<ADC2>(1).unwrap_or(u16::MAX),
                POT_ZERO_COUNTS,
            );
            return;
        }
        let start_us = Timing::micros();
        let current_updates = CURRENT_LOOP_TOTAL.load(Ordering::Relaxed);
        control.tick(start_us);
        // SysTick coalesces missed periods. Never continue driving with a stale tick.
        if SCB::is_pendst_pending() {
            CURRENT_OUTPUT_ENABLE.store(0, Ordering::Release);
            irq_moe::<ATIM>(false);
            CURRENT_IQ_REFERENCE.store(0, Ordering::Relaxed);
            CURRENT_FAULT.store(1, Ordering::Release);
            crate::telemetry::publish(crate::telemetry::Report::Overrun {
                // Both phases are relative to one SysTick period, even if multiple ticks coalesced.
                entry_us: start_us
                    .wrapping_sub(ticks.wrapping_add(1).wrapping_mul(SPEED_PERIOD_US)),
                exit_us: Timing::micros()
                    .wrapping_sub(ticks.wrapping_add(1).wrapping_mul(SPEED_PERIOD_US)),
                current_updates: CURRENT_LOOP_TOTAL
                    .load(Ordering::Relaxed)
                    .wrapping_sub(current_updates),
            });
        }
    }
}

pub struct Timing {
    _sample_clock: Timer<'static, BTIM1>,
    last_led: u32,
    led: Output<'static>,
}

impl Timing {
    pub fn new(led: Output<'static>, hclk: u32, clock: Peri<'static, BTIM1>) -> Self {
        let mut clock = Timer::new(clock).unwrap();
        clock.set_period(Prescaler::Div64, 65536).unwrap();
        clock.start();
        let mut core = cortex_m::Peripherals::take().unwrap();
        let syst = &mut core.SYST;
        syst.set_clock_source(SystClkSource::Core);
        syst.set_reload(hclk / SPEED_LOOP_HZ - 1);
        syst.clear_current();
        // SysTick runs below ADC1.
        unsafe { core.SCB.set_priority(SystemHandler::SysTick, 0xff) };
        SCB::clear_pendst();
        syst.enable_interrupt();
        syst.enable_counter();
        Self { _sample_clock: clock, last_led: 0, led }
    }

    pub fn micros() -> u32 {
        loop {
            let ticks = TICKS.load(Ordering::Acquire);
            let remaining = SYST::get_current();
            if TICKS.load(Ordering::Acquire) == ticks {
                let sub = if remaining == 0 {
                    0
                } else {
                    let period = SYST::get_reload() + 1;
                    (period - remaining) / (period / SPEED_PERIOD_US)
                };
                return ticks.wrapping_mul(SPEED_PERIOD_US).wrapping_add(sub);
            }
        }
    }

    pub fn delay_us(&mut self, us: u32) {
        let start = Self::micros();
        while Self::micros().wrapping_sub(start) < us {
            core::hint::spin_loop();
        }
        self.heartbeat();
    }

    pub fn heartbeat(&mut self) {
        let now = TICKS.load(Ordering::Acquire);
        if now.wrapping_sub(self.last_led) >= SPEED_LOOP_HZ / 4 {
            self.led.toggle();
            self.last_led = now;
        }
    }
}

/// Unlike SysTick bookkeeping this counter keeps time when ADC preempts SysTick.
pub(crate) fn sample_clock() -> u16 {
    embassy_cw32::pac::BTIM1.cnt().read().cnt()
}
