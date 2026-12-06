use crate::{
    Analog, Bridge,
    calibration::Calibration,
    config::*,
    foc::SpeedController,
    global::*,
    hardware::{MAX_SAMPLE_DELTA_COUNTS, angle_delta, bus_voltage_mv},
    link::{self, Feedback},
    sensor::Encoder,
    timing::{self, Timing},
};
use core::sync::atomic::Ordering;
use embassy_cw32::{
    adc::adc_irq_result,
    peripherals::{ADC2, ATIM},
    timer::complementary_pwm::irq_moe,
};

pub struct Servo {
    _analog: Analog,
    pwm: Bridge,
    encoder: Encoder<'static>,
    calibration: Calibration,
    speed: SpeedController,
    previous: u16,
    counts: i32,
    rpm_x64: i32,
    last: u32,
    mode: u8,
    position_lost: bool,
    zero: ZeroWindow,
}
// At 2 kHz allow 64 ms for the released motor to settle, then average
// 128 distinct ADC scans. Compare displacement to a fixed anchor so slow
// rotation cannot pass merely because successive encoder deltas are small.
#[derive(Default)]
struct ZeroWindow {
    anchor: u16,
    ticks: u16,
    last_scan: u16,
    sums: [u32; 2],
}

impl ZeroWindow {
    fn sample(&mut self, angle: u16, scan: u16, raw: [u16; 2]) -> Option<[u16; 2]> {
        if self.ticks == 0 || angle_delta(angle, self.anchor).abs() > 3 {
            *self = Self {
                anchor: angle,
                ..Self::default()
            };
        }
        if self.ticks != 0 && self.last_scan == scan {
            *self = Self::default();
            return None;
        }
        self.last_scan = scan;
        self.ticks += 1;
        if self.ticks <= 128 {
            return None;
        }
        for (sum, sample) in self.sums.iter_mut().zip(raw) {
            *sum += u32::from(sample);
        }
        if self.ticks < 256 {
            return None;
        }
        let offsets = self.sums.map(|sum| ((sum + 64) / 128) as u16);
        *self = Self::default();
        offsets
            .iter()
            .all(|v| (512..=3584).contains(v))
            .then_some(offsets)
    }
}

pub(crate) fn install(
    pwm: Bridge,
    encoder: Encoder<'static>,
    calibration: Calibration,
    angle: u16,
    analog: Analog,
) {
    let state = Servo {
        _analog: analog,
        pwm,
        encoder,
        calibration,
        speed: SpeedController::new(600),
        previous: angle,
        counts: 0,
        rpm_x64: 0,
        last: Timing::micros(),
        mode: 0,
        position_lost: false,
        zero: ZeroWindow::default(),
    };
    timing::install(cortex_m::singleton!(: Servo=state).unwrap());
}
pub fn off() {
    CURRENT_OUTPUT_ENABLE.store(0, Ordering::Release);
    irq_moe::<ATIM>(false);
    CURRENT_IQ_REFERENCE.store(0, Ordering::Relaxed);
    CURRENT_RESET.store(1, Ordering::Release);
}
impl Servo {
    pub fn tick(&mut self, now: u32) {
        let cmd = link::demand(now);
        let elapsed = now.wrapping_sub(self.last);
        // Once a gap can conceal motion the boot-relative position needs a fresh origin.
        if elapsed > 10_000 {
            self.position_lost = true;
        }
        let sample = self.encoder.read_board_angle();
        let mut valid = false;
        if let Ok(angle) = sample {
            let delta = angle_delta(angle, self.previous);
            let max_delta =
                MAX_SAMPLE_DELTA_COUNTS.max((elapsed.min(10_000) * 181 / 1000) as i32 + 2);
            if !self.position_lost && elapsed != 0 && delta.abs() <= max_delta {
                self.previous = angle;
                self.last = now;
                self.counts = self.counts.saturating_add(delta);
                let raw = delta * 234375 / elapsed as i32;
                self.rpm_x64 += (raw - self.rpm_x64) / 16;
                CURRENT_ELECTRICAL_ANGLE
                    .store(self.calibration.angle(angle).into(), Ordering::Relaxed);
                valid = true;
            }
        }
        let rpm = (self.rpm_x64 / 64).clamp(-32767, 32767) as i16;
        CURRENT_ANGLE_STEP.store(
            self.calibration.step_for_rpm(i32::from(rpm), PWM_HZ),
            Ordering::Relaxed,
        );
        let angle = crate::hardware::deci_degrees(self.counts);
        if let Some(c) = cmd {
            let bus = adc_irq_result::<ADC2>(0).map(bus_voltage_mv);
            let stop = if !valid {
                Some(StopReason::Encoder)
            } else if !bus.is_some_and(|v| (BUS_MIN_MV..=BUS_MAX_MV).contains(&v)) {
                Some(StopReason::BusVoltage)
            } else {
                None
            };
            if let Some(reason) = stop {
                record_stop(reason);
                CURRENT_FAULT.store(1, Ordering::Release);
            }
            if CURRENT_FAULT.load(Ordering::Acquire) == 0 {
                if self.mode != c.mode || CURRENT_OUTPUT_ENABLE.load(Ordering::Acquire) == 0 {
                    self.speed.reset();
                    CURRENT_RESET.store(1, Ordering::Release);
                }
                self.mode = c.mode;
                let error = i64::from(c.angle) - i64::from(angle);
                let velocity = if c.mode == 1 {
                    (error * i64::from(c.pos_gain) / 10)
                        .clamp(-i64::from(c.max_rpm), c.max_rpm.into()) as i32
                } else {
                    i32::from(c.rpm)
                };
                let limit = i32::from(c.max_iq);
                let iq = match c.mode {
                    1 | 2 => {
                        self.speed = self.speed.with_gains(c.speed_kp.into(), c.speed_ki.into());
                        if velocity == 0 {
                            self.speed.reset();
                            (-i64::from(self.rpm_x64) * i64::from(limit) / (5 * 64))
                                .clamp(-i64::from(limit), i64::from(limit))
                                as i32
                        } else {
                            i32::from(self.speed.update_relative(
                                velocity,
                                self.rpm_x64,
                                2,
                                c.max_iq,
                                |n, d| n / d,
                            ))
                        }
                    }
                    3 => i32::from(c.iq),
                    _ => crate::protocol::mit_iq(c, error, self.rpm_x64),
                }
                .clamp(-limit, limit);
                let iq = if c.mode >= 3
                    && rpm.unsigned_abs() >= c.max_rpm as u16
                    && (rpm == 0 || iq.signum() == i32::from(rpm.signum()))
                {
                    0
                } else {
                    iq as i16
                };
                CURRENT_IQ_REFERENCE.store(self.calibration.electrical_iq(iq), Ordering::Relaxed);
                cortex_m::interrupt::free(|_| {
                    if CURRENT_FAULT.load(Ordering::Relaxed) == 0
                        && CURRENT_OUTPUT_ENABLE.load(Ordering::Relaxed) == 0
                    {
                        CURRENT_OUTPUT_ENABLE.store(OUTPUT_PRIME, Ordering::Release);
                    }
                });
            } else {
                off();
                self.mode = 0;
            }
        } else {
            off();
            self.mode = 0;
        }
        let moe = self.pwm.get_master_output_enable();
        if cmd.is_none()
            && !moe
            && valid
            && elapsed < 2 * SPEED_PERIOD_US
            && CURRENT_FAULT.load(Ordering::Relaxed) == 0
            && CURRENT_ALIGNMENT_ACTIVE.load(Ordering::Relaxed) == 0
        {
            let (scan, raw) = cortex_m::interrupt::free(|_| {
                (
                    CURRENT_LOOP_COUNT.load(Ordering::Relaxed),
                    [
                        CURRENT_ADC_A.load(Ordering::Relaxed),
                        CURRENT_ADC_B.load(Ordering::Relaxed),
                    ],
                )
            });
            if let Some([a, b]) = self.zero.sample(self.previous, scan, raw) {
                CURRENT_OFFSET_A.store(a, Ordering::Relaxed);
                CURRENT_OFFSET_B.store(b, Ordering::Relaxed);
            }
        } else {
            self.zero = ZeroWindow::default();
        }
        link::publish(Feedback {
            angle,
            rpm,
            iq: if moe {
                self.calibration
                    .electrical_iq(CURRENT_IQ.load(Ordering::Relaxed))
            } else {
                0
            },
            moe,
        });
    }
}
