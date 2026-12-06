#![no_std]
#![no_main]

#[path = "../../common/mt6701.rs"]
mod sensor;

pub mod board_resources {
    include!("../../common/board_resources.rs");
}
use board_resources::BoardResources;
use core::sync::atomic::{AtomicBool, Ordering};
use cortex_m::peripheral::{SYST, syst::SystClkSource};
use cw32_l012_foc_algorithms::{
    FocController, JD4631, PhaseCurrent, calibration::Calibration, sin_cos_q15_lut,
};
use defmt_rtt as _;
use embassy_cw32::{
    self as hal,
    adc::{
        Adc, AdcTrigger, Config as AdcConfig, SampleTime, adc_irq_clear, adc_irq_eos,
        adc_irq_result, configure_continuous, configure_timer_triggered,
    },
    gpio::Flex,
    opamp::{Config as OpaConfig, OpAmp},
    peripherals::{ADC1, ADC2, ATIM},
    rcc::HsiDiv,
    time::Hertz,
    timer::{
        Channel,
        complementary_pwm::{
            ComplementaryPwm, ComplementaryPwmPin, Config as PwmConfig, irq_cc4, irq_center,
            irq_moe,
        },
        low_level::CountingMode,
        simple_pwm::PwmPin,
    },
};

const RATE: u32 = 16_000;
mod control;
use cw32_l012_foc_algorithms::{RUN_CURRENT_COUNTS, weakening::FieldWeakening};
mod current;
mod harmonics;
mod measured;
use control::{Pll, SpeedPi, TURN, delta};
use harmonics::{Harmonics, STAGES, Stage};
const DEAD_TIME_NS: u32 = 2000;

static BRIDGE_READY: AtomicBool = AtomicBool::new(false);
defmt::timestamp!("{=u32}", 0u32);

fn stop() -> ! {
    if BRIDGE_READY.load(Ordering::Acquire) {
        irq_moe::<ATIM>(false);
    }
    loop {
        cortex_m::asm::wfi();
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    stop()
}

#[cortex_m_rt::exception]
unsafe fn HardFault(_: &cortex_m_rt::ExceptionFrame) -> ! {
    stop()
}

// Each EOS is one complete timer-triggered pair. SysTick counts down at HCLK.
fn sample(timeout_cycles: u32) -> Option<(i32, i32)> {
    let start = SYST::get_current();
    while !adc_irq_eos::<ADC1>() {
        if start.wrapping_sub(SYST::get_current()) & 0xff_ffff >= timeout_cycles {
            return None;
        }
    }
    let a = i32::from(adc_irq_result::<ADC1>(0)?);
    let b = i32::from(adc_irq_result::<ADC1>(1)?);
    adc_irq_clear::<ADC1>();
    Some((a, b))
}

#[cortex_m_rt::entry]
fn main() -> ! {
    let mut sys = hal::Config::default();
    sys.rcc.operating_conditions.supply_mv = 5000;
    sys.rcc.hsi.div = HsiDiv::Div1;
    sys.rcc.allow_nominal_bus_overclock = true;
    unsafe extern "C" {
        static __foc_calibration: [u8; 12];
    }
    let addr = core::ptr::addr_of!(__foc_calibration).cast::<u8>();
    let record = core::array::from_fn(|i| unsafe { addr.add(i).read_volatile() });
    let Some(cal) = Calibration::decode(record) else {
        defmt::error!("missing calibration: run 01-open-loop");
        stop();
    };
    let board = BoardResources::from(hal::init_hsi(sys).unwrap());
    let mut encoder = sensor::connect(board.encoder);
    let mut syst = cortex_m::Peripherals::take().unwrap().SYST;
    syst.set_clock_source(SystClkSource::Core);
    syst.set_reload(0xff_ffff);
    syst.clear_current();
    syst.enable_counter();
    let timeout = hal::rcc::clocks().hclk.0 / (RATE / 4);

    let mut opa_cfg = OpaConfig::default();
    opa_cfg.supply_mv = 5000;
    let mut opa1 = OpAmp::new(board.current_sense.opa_a, opa_cfg)
        .unwrap()
        .standalone_ext_adc(
            board.current_sense.positive_a,
            board.current_sense.negative_a,
        )
        .unwrap();
    let mut opa2 = OpAmp::new(board.current_sense.opa_b, opa_cfg)
        .unwrap()
        .standalone_ext_adc(
            board.current_sense.positive_b,
            board.current_sense.negative_b,
        )
        .unwrap();
    cortex_m::asm::delay(800);
    opa1.calibrate(100);
    opa2.calibrate(100);
    let mut bus = Flex::new(board.aux_adc.bus_voltage);
    bus.set_as_analog();
    let mut cfg = AdcConfig::default();
    cfg.vdda_mv = 5000;
    cfg.frequency = Hertz(24_000_000);
    let _adc1 = Adc::new(board.current_adc.adc, cfg).unwrap();
    let _adc2 = Adc::new(board.aux_adc.adc, cfg).unwrap();
    configure_continuous::<ADC2>([5, 5], SampleTime::Cycles518, 3);
    let mut pwm = ComplementaryPwm::new(
        board.bridge.timer,
        Some(PwmPin::new(board.bridge.ch1)),
        Some(ComplementaryPwmPin::new(board.bridge.ch1n)),
        Some(PwmPin::new(board.bridge.ch2)),
        Some(ComplementaryPwmPin::new(board.bridge.ch2n)),
        Some(PwmPin::new(board.bridge.ch3)),
        Some(ComplementaryPwmPin::new(board.bridge.ch3n)),
        None,
        None,
        None,
        Hertz(RATE * 2),
        CountingMode::EdgeAlignedUp,
        PwmConfig {
            dead_time_ns: DEAD_TIME_NS,
        },
    )
    .unwrap();
    pwm.set_master_output_enable(false);
    BRIDGE_READY.store(true, Ordering::Release);
    let period = pwm.get_max_duty();
    irq_center::<ATIM>();
    for ch in [Channel::Ch1, Channel::Ch2, Channel::Ch3] {
        pwm.set_duty_cycle(ch, period / 2);
        pwm.enable(ch);
    }
    configure_timer_triggered::<ADC1>([8, 9], SampleTime::Cycles30, 1, AdcTrigger::AtimCc4);
    irq_cc4::<ATIM>((period - 5) as u16);
    let (mut za, mut zb) = (0, 0);
    for _ in 0..512 {
        let Some((a, b)) = sample(timeout) else {
            defmt::error!("ADC startup timeout");
            stop()
        };
        za += a;
        zb += b;
    }
    za /= 512;
    zb /= 512;
    if !(512..=3584).contains(&za) || !(512..=3584).contains(&zb) {
        defmt::error!("invalid offsets");
        stop();
    }
    let hz = hal::rcc::clocks().hclk.0;
    let cycles_per_us = hz / 1_000_000;
    let first = encoder.read_initial_angle().unwrap();
    current::install((za, zb), period, cal.angle(first));
    // Verify the current loop is serviced at carrier rate before connecting the bridge.
    let count = current::UPDATES.load(Ordering::Relaxed);
    let start = SYST::get_current();
    while start.wrapping_sub(SYST::get_current()) & 0xff_ffff < hz / 100 {}
    let updates = current::UPDATES.load(Ordering::Relaxed).wrapping_sub(count);
    defmt::info!("current loop: updates per 10 ms={}", updates);
    if !(152..=168).contains(&updates) {
        stop();
    }
    let mut pll = Pll::new(first);
    let mut last = first;
    let mut position = 0i32;
    let mut previous = SYST::get_current();
    const KP: i32 = 8;
    const KI: i32 = 900;
    const ID: i16 = -80;
    const KI_STEPS: [i32; 9] = [360, 450, 540, 720, 900, 1080, 1260, 1440, 1800];
    const ID_STEPS: [i16; 9] = [0, -40, -80, -120, -160, -200, -240, -280, -320];
    const LEVELS: usize = RUN_CURRENT_COUNTS as usize + 1;
    #[derive(Clone, Copy)]
    #[allow(dead_code)]
    enum Test {
        Harmonics,
        IdSweep,
        KiSweep,
        Continuous,
    }
    const TEST: Test = Test::Continuous;
    const CONTINUOUS: bool = matches!(TEST, Test::Continuous);
    const RPM: i32 = if CONTINUOUS { 1 } else { 5 };
    const GROUPS: usize = match TEST {
        Test::Harmonics => STAGES.len(),
        Test::IdSweep => ID_STEPS.len(),
        Test::KiSweep => KI_STEPS.len(),
        Test::Continuous => 1,
    };
    let mut model = Harmonics::default();
    let mut results = [measured::ResultRow::default(); GROUPS * 2];
    let mut block = [0u32; 32];
    let mut id = 0i16;
    match TEST {
        Test::Harmonics => defmt::info!(
            "learn/base/iq/id kp={} ki={} id_ref={} rpm={}",
            KP,
            KI,
            ID,
            RPM
        ),
        Test::IdSweep => defmt::info!("Id sweep groups={} kp={} ki={} rpm={}", GROUPS, KP, KI, RPM),
        Test::KiSweep => defmt::info!("PI sweep groups={} id_ref={} rpm={}", GROUPS, ID, RPM),
        Test::Continuous => defmt::info!("continuous id_ref={} rpm={}", ID, RPM),
    }
    for group in 0..GROUPS {
        let stage = if matches!(TEST, Test::Harmonics) {
            STAGES[group]
        } else {
            Stage::Baseline
        };
        let (target_id, ki) = match TEST {
            Test::IdSweep => (ID_STEPS[group], KI),
            Test::KiSweep => (ID, KI_STEPS[group]),
            Test::Continuous | Test::Harmonics => (ID, KI),
        };
        for (index, dir) in [1, -1].into_iter().enumerate() {
            let mut pi = SpeedPi::new(KP, ki);
            let mut started = false;
            let mut moving_us = 0;
            let mut extreme = position;
            let mut last_progress = position;
            let mut quiet_us = 0u32;

            let mut elapsed = 0u32;
            let mut lap_origin = None;
            let mut used = 0;
            let mut measurement = measured::Measure::new(position);
            let mut previous_iq = 0;

            let mut tick_budget = 0;
            defmt::info!("leg group={} dir={} kp={} ki={}", group, dir, KP, ki);
            loop {
                let now = SYST::get_current();
                let cycles = previous.wrapping_sub(now) & 0xff_ffff;
                if cycles < hz / 1000 - tick_budget {
                    continue;
                }
                tick_budget = (tick_budget + cycles - hz / 1000).min(hz / 1000 - 1);
                previous = now;
                let dt = cycles / cycles_per_us;
                if !(500..=1500).contains(&dt) {
                    irq_moe::<ATIM>(false);
                    defmt::error!("speed loop interval us={}", dt);
                    stop();
                }
                let Ok(raw) = encoder.read_board_angle() else {
                    irq_moe::<ATIM>(false);
                    defmt::error!("encoder transfer failed");
                    stop();
                };
                let bus = u32::from(adc_irq_result::<ADC2>(0).unwrap()) * 55000 / 4095;
                if !(8000..=16000).contains(&bus) {
                    irq_moe::<ATIM>(false);
                    defmt::error!("bus fault mV={}", bus);
                    stop();
                }
                elapsed = elapsed.saturating_add(dt);
                position += delta(raw, last);
                last = raw;
                pll.observe(raw, dt as i32);
                // Track fresh forward progress, immune to one-count chatter at rest.
                let advanced = (position - extreme) * dir;
                if advanced < 0 && !started {
                    extreme = position;
                }
                if advanced >= 8 && !started && pll.velocity * dir > 0 {
                    started = true;
                    moving_us = elapsed;
                    defmt::info!("start us={} iq={}", elapsed, previous_iq);
                }
                if (position - last_progress) * dir >= 3 {
                    last_progress = position;
                    quiet_us = 0;
                } else {
                    quiet_us += dt;
                }
                if quiet_us > 5_000_000 || (!CONTINUOUS && elapsed > 200_000_000) {
                    irq_moe::<ATIM>(false);
                    defmt::error!(
                        "motion timeout group={} dir={} iq={} pos={}",
                        group,
                        dir,
                        previous_iq,
                        position
                    );
                    stop();
                }
                id += (target_id - id).signum();
                let (d_ff, q_ff) = match stage {
                    Stage::Id => (model.correction(raw), 0),
                    Stage::Iq => (0, model.correction(raw)),
                    _ => (0, 0),
                };
                let radius = i32::from(RUN_CURRENT_COUNTS);
                let d_ref = (i32::from(id) + d_ff).clamp(-radius, radius) as i16;
                let limit = FieldWeakening::iq_budget::<RUN_CURRENT_COUNTS, LEVELS>(d_ref);
                let iq = pi.update(dir * RPM, pll.velocity, dt as i32, i32::from(limit), q_ff);
                let currents = current::command(cal.angle(raw), d_ref, cal.electrical_iq(iq));
                irq_moe::<ATIM>(true);
                if CONTINUOUS {
                    measurement.sample(dt, position, currents);
                    previous_iq = iq;
                    let row = measurement.result();
                    if row.samples == 1000 {
                        let rpm_milli = i64::from(row.travel) * 60_000_000_000
                            / (i64::from(TURN) * i64::from(row.duration));
                        defmt::info!(
                            "load mrpm={} id={} iq={} pause_us={} bus_mv={}",
                            rpm_milli as i32,
                            row.id_sum / 1000,
                            row.iq_sum / 1000,
                            row.pause,
                            bus
                        );
                        // Rebase only the measurement window. Keep PI, PLL and stall detection live.
                        last_progress -= position;
                        if !started {
                            extreme -= position;
                        }
                        position = 0;
                        measurement = measured::Measure::new(0);
                    }
                    continue;
                }
                if started
                    && elapsed - moving_us >= 1_000_000
                    && lap_origin.is_none()
                    && id == target_id
                {
                    measurement = measured::Measure::new(position);
                    lap_origin = Some(position);
                    defmt::info!(
                        "lap group={} dir={} lap=0 angle={} id_ref={}",
                        group,
                        dir,
                        raw,
                        id
                    );
                } else if let Some(origin) = lap_origin {
                    let progress = (position - origin) * dir;
                    if stage == Stage::Learn {
                        model.observe(raw, progress, dir, iq);
                    }
                    block[used] = (dt << 16) | u32::from(raw);
                    used += 1;
                    measurement.sample(dt, position, currents);
                    if used == block.len() || progress >= TURN {
                        defmt::info!("raw={=?}", &block[..used]);
                        used = 0;
                    }
                    if progress >= TURN {
                        let row = measurement.result();
                        results[group * 2 + index] = row;
                        if stage == Stage::Learn {
                            defmt::info!(
                                "learn dir={} cumulative_q8={=?}",
                                dir,
                                model.coefficients_q8
                            );
                        }
                        defmt::info!(
                            "lap done samples={} id_ref={} dir={} us={} pause_us={} id_sum={} iq_sum={}",
                            row.samples,
                            id,
                            dir,
                            row.duration,
                            row.pause,
                            row.id_sum,
                            row.iq_sum
                        );
                        break;
                    }
                }
                previous_iq = iq;
            }
        }
    }
    irq_moe::<ATIM>(false);
    cortex_m::asm::delay(hz / 20);
    defmt::info!("test complete: bridge off");
    loop {
        for (i, row) in results.iter().enumerate() {
            defmt::info!(
                "result row={} samples={} us={} travel={} pause_us={} windows={} sum_q10={} sum_sq_q20={} id_sum={} iq_sum={}",
                i as u16,
                row.samples,
                row.duration,
                row.travel,
                row.pause,
                row.windows,
                row.speed_sum,
                row.speed_square_sum,
                row.id_sum,
                row.iq_sum
            );
            cortex_m::asm::delay(hz / 100);
        }
        cortex_m::asm::delay(hz * 2);
    }
}
