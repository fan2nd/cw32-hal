//! Latest outer-loop diagnostic, formatted only by the foreground.
use core::cell::Cell;
use cortex_m::interrupt::{self, Mutex};
pub(crate) enum Report {
    Overrun {
        entry_us: u32,
        exit_us: u32,
        current_updates: u32,
    },
    Stopped,
    BusFault {
        bus_mv: u32,
    },
    TransferFault {
        error: crate::sensor::FrameError,
        elapsed_us: u32,
    },
    IntervalFault {
        elapsed_us: u32,
    },
    Deadband {
        moe: bool,
        pot: u16,
    },
    MotionFault {
        target_rpm: i32,
        feedback_rpm: i32,
        iq: i16,
    },
    Started {
        pot: u16,
        target_rpm: i32,
    },
    Running(i32),
    PhaseCurrent,
    PwmDeadline,
}
static LAST: Mutex<Cell<Option<Report>>> = Mutex::new(Cell::new(None));
pub(crate) fn publish(report: Report) {
    interrupt::free(|cs| LAST.borrow(cs).set(Some(report)));
}
pub fn report() {
    let Some(event) = interrupt::free(|cs| LAST.borrow(cs).take()) else {
        return;
    };
    match event {
        Report::Overrun {
            entry_us,
            exit_us,
            current_updates,
        } => defmt::error!(
            "{=u32} Hz overrun: entry_phase_us={=u32} exit_phase_us={=u32} adc_updates={=u32}; bridge off, return pot to zero",
            crate::config::SPEED_LOOP_HZ,
            entry_us,
            exit_us,
            current_updates
        ),
        Report::Stopped => defmt::info!("run: potentiometer zero, output and faults cleared"),
        Report::BusFault { bus_mv } => defmt::error!("state=fault: bus voltage={=u32}mV", bus_mv),
        Report::TransferFault { error, elapsed_us } => defmt::error!(
            "state=fault: SSI transfer {:?} dt_us={=u32}",
            error,
            elapsed_us
        ),
        Report::IntervalFault { elapsed_us } => {
            defmt::error!("state=fault: SSI sample interval dt_us={=u32}", elapsed_us)
        }
        Report::Deadband { pot, moe } => {
            defmt::info!("run: stopped pot={=u16} moe={=bool}", pot, moe)
        }
        Report::MotionFault {
            target_rpm,
            feedback_rpm,
            iq,
        } => defmt::error!(
            "speed fault: target={=i32} fb={=i32} previous_iqref={=i16}; return pot to zero",
            target_rpm,
            feedback_rpm,
            iq
        ),
        Report::Started { pot, target_rpm } => defmt::info!(
            "run: command active, bridge start requested pot={=u16} target={=i32}",
            pot,
            target_rpm
        ),
        Report::Running(rpm) => defmt::info!("rpm={=i32}", rpm),
        Report::PhaseCurrent => defmt::error!("state=fault: phase overcurrent"),
        Report::PwmDeadline => defmt::error!("state=fault: PWM update deadline"),
    }
}
