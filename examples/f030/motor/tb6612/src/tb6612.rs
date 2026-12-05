use crate::motion::{COUNTS_PER_SCREW_REV, LEAD_UM, Profile, SpeedLoop, brake_counts, counts};
use core::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use cortex_m::peripheral::{Peripherals, SYST, syst::SystClkSource};
use embassy_cw32::{
    self as hal,
    gpio::{Input, Level, Output, Pull, Speed},
    pac::{ATIM, GPIOA, GTIM2, gtim::vals::CcMode},
    rcc,
    time::Hertz,
    timer::{
        low_level::CountingMode,
        qei::{Config, Qei},
        simple_pwm::{PwmPin, SimplePwm},
    },
};
const DISTANCES_UM: [u32; 9] = [10, 20, 49, 50, 51, 100, 250, 500, 1_000];
const ROUNDS: u8 = 3;
const _: () = {
    let mut i = 0;
    while i < DISTANCES_UM.len() {
        assert!(brake_counts(DISTANCES_UM[i]) > 0 && counts(DISTANCES_UM[i]) < 32_768);
        i += 1;
    }
};

// Inspect after stopping. Counts are signed relative to the starting position.
#[unsafe(no_mangle)]
static FINAL_COUNTS: AtomicI32 = AtomicI32::new(0);
#[unsafe(no_mangle)]
static MOVE_STATUS: AtomicU32 = AtomicU32::new(0);

fn wait_ms(tick: &mut SYST) {
    while !tick.has_wrapped() {}
}

#[derive(Clone, Copy, PartialEq)]
enum MotionResult {
    Braked,
    BrakeMismatch,
    Timeout,
    NoProgress,
    Reverse,
}

impl MotionResult {
    fn message(self) -> defmt::Str {
        match self {
            Self::Braked => defmt::intern!("已到位，硬件刹车已触发"),
            Self::BrakeMismatch => defmt::intern!("到位计数与硬件刹车标志不一致"),
            Self::Timeout => defmt::intern!("行程超时，180 秒内未到位"),
            Self::NoProgress => defmt::intern!("连续 500 ms 无正向进展"),
            Self::Reverse => defmt::intern!("编码器检测到反向位移超过 2 µm"),
        }
    }

    fn debug_code(self) -> u32 {
        match self {
            Self::Braked => 1,
            Self::BrakeMismatch => 2,
            Self::Timeout => 3,
            Self::NoProgress | Self::Reverse => 4,
        }
    }
}

pub enum Brake {
    Atim,
    ExternalGate,
}

#[derive(Clone, Copy, Default)]
struct Summary {
    completed: u8,
    sum_nm: i64,
    min_nm: i64,
    max_nm: i64,
}

impl Summary {
    fn record(&mut self, error: i64) {
        if self.completed == 0 {
            self.min_nm = error;
            self.max_nm = error;
        } else {
            self.min_nm = self.min_nm.min(error);
            self.max_nm = self.max_nm.max(error);
        }
        self.completed += 1;
        self.sum_nm += error;
    }
}

fn halt() -> ! {
    loop {
        cortex_m::asm::wfi();
    }
}

// Extend the 16-bit hardware count using signed differences at each 1 ms sample.
fn sample(raw: u16, previous: &mut u16, travelled: &mut i64) {
    *travelled += i64::from(raw.wrapping_sub(*previous) as i16);
    *previous = raw;
}

pub fn run(brake: Brake) -> ! {
    let p = hal::init(Default::default()).unwrap();
    let mut standby = Output::new(p.PB10, Level::Low, Speed::Low);
    let mut in1 = Output::new(p.PB0, Level::Low, Speed::Low);
    let _in2 = Output::new(p.PB1, Level::Low, Speed::Low);
    let mut pwm = SimplePwm::new3(
        p.ATIM,
        Some(PwmPin::new(p.PA5)),
        None,
        None,
        Hertz(20_000),
        CountingMode::EdgeAlignedUp,
    )
    .unwrap();
    let mut drive = pwm.ch1();
    drive.set_duty_cycle_fully_off();
    drive.enable();
    let encoder = Qei::new(p.GTIM2, p.PA0, p.PA1, Config::default()).unwrap();
    let _compare_pin = Output::new(p.PA2, Level::Low, Speed::High);
    let feedback = Input::new(p.PA6, Pull::Down);
    GTIM2.cmmr().modify(|w| w.set_cc3m(CcMode::ForceLow));
    GPIOA.afrl().modify(|w| w.set_afr2(6));
    if matches!(brake, Brake::Atim) {
        GPIOA.afrl().modify(|w| w.set_afr6(7));
        ATIM.ch1cr().modify(|w| w.set_bksa(2)); // force CH1A low on break
        ATIM.fltr().modify(|w| {
            w.set_bkp(false);
            w.set_fltbk(0);
        });
        ATIM.dtr().modify(|w| {
            w.set_aoe(false);
            w.set_bke(true);
        });
    }
    let mut tick = Peripherals::take().unwrap().SYST;
    tick.set_clock_source(SystClkSource::Core);
    tick.set_reload(rcc::clocks().hclk.0 / 1000 - 1);
    tick.clear_current();
    tick.enable_counter();

    let mut summaries = [Summary::default(); DISTANCES_UM.len()];
    for round in 1..=ROUNDS {
        for (slot, distance_um) in DISTANCES_UM.into_iter().enumerate() {
            let target = counts(distance_um);
            let brake_at = brake_counts(distance_um);
            // Run each interlock check and clear latched events with STBY low.
            let ready = match brake {
                Brake::Atim => {
                    GTIM2.cmmr().modify(|w| w.set_cc3m(CcMode::ForceLow));
                    wait_ms(&mut tick);
                    ATIM.icr().write(|_| {});
                    GTIM2.cmmr().modify(|w| w.set_cc3m(CcMode::ForceHigh));
                    wait_ms(&mut tick);
                    let break_seen = ATIM.isr().read().bif();
                    GTIM2.cmmr().modify(|w| w.set_cc3m(CcMode::ForceLow));
                    wait_ms(&mut tick);
                    ATIM.icr().write(|_| {});
                    ATIM.dtr().modify(|w| w.set_moe(true));
                    wait_ms(&mut tick);
                    break_seen && !ATIM.isr().read().bif() && ATIM.dtr().read().moe()
                }
                Brake::ExternalGate => {
                    let mut gate_ok = true;
                    for permit in [false, true] {
                        let mode = if permit {
                            CcMode::ForceHigh
                        } else {
                            CcMode::ForceLow
                        };
                        GTIM2.cmmr().modify(|w| w.set_cc3m(mode));
                        for pwm_high in [false, true] {
                            if pwm_high {
                                drive.set_duty_cycle_fully_on();
                            } else {
                                drive.set_duty_cycle_fully_off();
                            }
                            wait_ms(&mut tick);
                            gate_ok &= feedback.is_high() == (permit && pwm_high);
                        }
                    }

                    gate_ok
                }
            };
            if !ready {
                MOVE_STATUS.store(2, Ordering::Relaxed);
                drive.set_duty_cycle_fully_off();
                FINAL_COUNTS.store(0, Ordering::Relaxed);
                defmt::error!(
                    "round={=u8} target_um={=u32} 状态=刹车链路自检失败，驱动保持待机，跳过本段",
                    round,
                    distance_um
                );
                continue;
            }
            let origin = encoder.count() as u16;
            GTIM2
                .ccr3()
                .write(|w| w.set_ccr(origin.wrapping_add(brake_at as u16)));
            GTIM2.icr().write(|_| {});
            GTIM2.cmmr().modify(|w| {
                w.set_cc3m(match brake {
                    Brake::Atim => CcMode::CompareHigh,
                    Brake::ExternalGate => CcMode::CompareLow,
                })
            });
            wait_ms(&mut tick);
            let armed = match brake {
                Brake::Atim => !ATIM.isr().read().bif() && ATIM.dtr().read().moe(),
                Brake::ExternalGate => feedback.is_high(),
            };
            if !armed || GTIM2.isr().read().cc3() {
                MOVE_STATUS.store(2, Ordering::Relaxed);
                drive.set_duty_cycle_fully_off();
                FINAL_COUNTS.store(0, Ordering::Relaxed);
                defmt::error!(
                    "round={=u8} target_um={=u32} 状态=刹车链路未就绪或比较标志提前触发，驱动保持待机，跳过本段",
                    round,
                    distance_um
                );
                continue;
            }

            MOVE_STATUS.store(0, Ordering::Relaxed);
            let mut previous = origin;
            let mut travelled = 0;
            let mut best = 0;
            let mut last_progress = 0;
            let profile = Profile::new(target as i32);
            let mut speed = SpeedLoop::default();
            let mut duty = 0;
            let mut status = MotionResult::Timeout;
            in1.set_high();
            drive.set_duty_cycle_percent(duty);
            standby.set_high();
            for ms in 0..180_000 {
                wait_ms(&mut tick);
                sample(encoder.count() as u16, &mut previous, &mut travelled);
                let event = match brake {
                    Brake::Atim => ATIM.isr().read().bif(),
                    Brake::ExternalGate => GTIM2.isr().read().cc3(),
                };
                if event || travelled >= brake_at {
                    status = if event && GTIM2.isr().read().cc3() {
                        MotionResult::Braked
                    } else {
                        MotionResult::BrakeMismatch
                    };
                    break;
                }
                if travelled > best {
                    best = travelled;
                    last_progress = ms;
                }
                if travelled < -counts(2) {
                    status = MotionResult::Reverse;
                    break;
                }
                if ms - last_progress >= 500 {
                    status = MotionResult::NoProgress;
                    break;
                }
                let plan = profile.reference(ms as i32 + 1);
                let (command, actual, next_duty) = speed.update(travelled as i32, plan);
                let log_period = if distance_um <= 50 { 20 } else { 100 };
                if ms % log_period == 0 {
                    defmt::info!(
                        "速度 round={=u8} target_um={=u32} ms={=u32} plan_cps={=i32} cmd_cps={=i32} actual_cps={=i32} pwm_pct={=u8}",
                        round,
                        distance_um,
                        ms + 1,
                        plan.1,
                        command,
                        actual,
                        next_duty
                    );
                }
                if next_duty != duty {
                    duty = next_duty;
                    drive.set_duty_cycle_percent(duty);
                }
            }
            drive.set_duty_cycle_fully_off();
            // Short brake for the first 100 ms of the 2 s pause, then standby.
            for ms in 1..=2000 {
                wait_ms(&mut tick);
                sample(encoder.count() as u16, &mut previous, &mut travelled);
                if ms == 100 {
                    standby.set_low();
                }
            }
            FINAL_COUNTS.store(travelled as i32, Ordering::Relaxed);
            MOVE_STATUS.store(status.debug_code(), Ordering::Relaxed);
            // Round the encoder estimate to the nearest nm before printing.
            let numerator = travelled * LEAD_UM * 1000;
            let measured_nm = (numerator + numerator.signum() * (COUNTS_PER_SCREW_REV / 2))
                / COUNTS_PER_SCREW_REV;
            let error_nm = measured_nm - i64::from(distance_um) * 1000;
            defmt::info!(
                "round={=u8} target_um={=u32} target_counts={=i64} brake_counts={=i64} counts={=i64} measured_nm={=i64} error_nm={=i64} 状态={}",
                round,
                distance_um,
                target,
                brake_at,
                travelled,
                measured_nm,
                error_nm,
                status.message()
            );
            if status == MotionResult::Braked {
                summaries[slot].record(error_nm);
            }
        }
    }
    for (distance_um, s) in DISTANCES_UM.into_iter().zip(summaries) {
        if s.completed == 0 {
            defmt::info!("summary target_um={=u32} ok=0", distance_um);
        } else {
            defmt::info!(
                "summary target_um={=u32} ok={=u8} mean_nm={=i64} min_nm={=i64} max_nm={=i64} max_abs_nm={=u64}",
                distance_um,
                s.completed,
                s.sum_nm / i64::from(s.completed),
                s.min_nm,
                s.max_nm,
                s.min_nm.unsigned_abs().max(s.max_nm.unsigned_abs())
            );
        }
    }
    defmt::info!("test complete: STBY low");
    halt()
}
