//! Shared state between the SysTick outer loop and the ADC current-loop ISR.
use crate::foc::{CurrentSampleFilter, FocController, JD4631, MotorParameters};
use core::cell::{Cell, RefCell};
use core::sync::atomic::{AtomicI16, AtomicU16, AtomicU32};
use cortex_m::interrupt::Mutex;

pub static CURRENT_CONTROLLER: Mutex<RefCell<FocController>> = Mutex::new(RefCell::new(
    FocController::new(MotorParameters {
        current_kp_gain: 2_500,
        current_ki_gain: 64,
        ..JD4631
    })
    .with_q_voltage_limit(i16::MAX),
));
pub static CURRENT_SAMPLE_FILTER: Mutex<RefCell<CurrentSampleFilter>> =
    Mutex::new(RefCell::new(CurrentSampleFilter::new()));
pub static CURRENT_OFFSET_A: AtomicU16 = AtomicU16::new(0);
pub static CURRENT_OFFSET_B: AtomicU16 = AtomicU16::new(0);
// Raw samples are retained for hardware bring-up diagnostics. They let the
// log distinguish a bad ADC trigger/analog path from a control-law problem.
pub static CURRENT_ADC_A: AtomicU16 = AtomicU16::new(0);
pub static CURRENT_ADC_B: AtomicU16 = AtomicU16::new(0);
pub static ROTOR: Mutex<Cell<crate::prediction::Rotor>> =
    Mutex::new(Cell::new(crate::prediction::Rotor::ZERO));
pub static CURRENT_IQ_REFERENCE: AtomicI16 = AtomicI16::new(0);
pub static CURRENT_RESET: AtomicU16 = AtomicU16::new(0);
pub static CURRENT_LOOP_COUNT: AtomicU16 = AtomicU16::new(0);
pub static CURRENT_LOOP_TOTAL: AtomicU32 = AtomicU32::new(0);
pub static CURRENT_FAULT: AtomicU16 = AtomicU16::new(0);
pub const OUTPUT_PRIME: u16 = 1;
pub const OUTPUT_ENABLE_NEXT: u16 = 2;
pub const OUTPUT_RUNNING: u16 = 3;
pub static CURRENT_OUTPUT_ENABLE: AtomicU16 = AtomicU16::new(0);
pub static CURRENT_ALIGNMENT_ACTIVE: AtomicU16 = AtomicU16::new(0);

pub static CURRENT_ID_REFERENCE: AtomicI16 = AtomicI16::new(0);
