use super::*;
use core::cell::RefCell;
use cortex_m::interrupt::{Mutex, free};
use hal::adc::adc_irq_enable_eos;
use hal::interrupt::typelevel::{ADC1 as Irq, Handler, Interrupt};
use hal::timer::complementary_pwm::irq_ccr;

struct Loop {
    controller: FocController,
    offset: (i32, i32),
    period: u32,
    trig: (i16, i16),
}

static STATE: Mutex<RefCell<Option<Loop>>> = Mutex::new(RefCell::new(None));
pub static UPDATES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

pub fn install(offset: (i32, i32), period: u32, angle: u16) {
    free(|cs| {
        STATE.borrow(cs).replace(Some(Loop {
            controller: FocController::new(JD4631),
            offset,
            period,
            trig: sin_cos_q15_lut(angle),
        }))
    });
    adc_irq_clear::<ADC1>();
    adc_irq_enable_eos::<ADC1>(true);
    unsafe { Irq::enable() };
}

pub fn command(angle: u16, id: i16, iq: i16) -> (i16, i16) {
    let trig = sin_cos_q15_lut(angle);
    free(|cs| {
        let mut state = STATE.borrow(cs).borrow_mut();
        let s = state.as_mut().unwrap();
        s.trig = trig;
        s.controller.id_reference = id;
        s.controller.iq_reference = iq;
        (s.controller.measured_id, s.controller.measured_iq)
    })
}

pub struct Current;
impl Handler<Irq> for Current {
    unsafe fn on_interrupt() {
        if !adc_irq_eos::<ADC1>() {
            return;
        }
        let a = adc_irq_result::<ADC1>(0).unwrap();
        let b = adc_irq_result::<ADC1>(1).unwrap();
        adc_irq_clear::<ADC1>();
        free(|cs| {
            let mut state = STATE.borrow(cs).borrow_mut();
            let s = state.as_mut().unwrap();
            let ia = s.offset.0 - i32::from(a);
            let ib = s.offset.1 - i32::from(b);
            if ia.abs().max(ib.abs()).max((ia + ib).abs()) >= 2000 {
                irq_moe::<ATIM>(false);
                defmt::error!("phase current trip: ia={} ib={}", ia, ib);
                stop();
            }
            let duty = s.controller.update(
                PhaseCurrent {
                    a: ia as i16,
                    b: ib as i16,
                },
                s.trig.0,
                s.trig.1,
            );
            for (ch, d) in [
                (Channel::Ch1, duty.a),
                (Channel::Ch2, duty.b),
                (Channel::Ch3, duty.c),
            ] {
                irq_ccr::<ATIM>(
                    ch,
                    ((u32::from(d) * s.period >> 15).clamp(1, s.period - 1)) as u16,
                );
            }
        });
        UPDATES.store(
            UPDATES.load(Ordering::Relaxed).wrapping_add(1),
            Ordering::Relaxed,
        );
    }
}
hal::bind_interrupts!(pub struct Irqs { ADC1 => Current; });
