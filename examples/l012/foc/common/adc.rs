//! ADC and timer-trigger setup for the motor-control example.
use embassy_cw32::adc::SampleTime;
use embassy_cw32::interrupt::typelevel::{ADC1, Interrupt};
use embassy_cw32::timer::Channel;
use embassy_cw32::{adc, interrupt::Priority, peripherals, timer::complementary_pwm};

pub fn current_loop(period: u32, priority: Option<Priority>) {
    adc::configure_timer_triggered::<peripherals::ADC1>(
        [8, 9],
        SampleTime::Cycles30,
        1,
        adc::AdcTrigger::AtimCc4,
    );
    let compare = period.saturating_sub(5).min(65_535) as u16;
    complementary_pwm::irq_cc4::<peripherals::ATIM>(compare);
    if let Some(priority) = priority {
        ADC1::set_priority(priority);
    }
    unsafe { ADC1::enable() };
    defmt::info!(
        "current loop armed: adc1 timer-triggered scan ccr4={=u16}",
        complementary_pwm::irq_ccr_read::<peripherals::ATIM>(Channel::Ch4)
    );
}

pub fn auxiliary(channels: [u8; 2]) {
    adc::configure_continuous::<peripherals::ADC2>(channels, SampleTime::Cycles518, 3);
    cortex_m::asm::delay(8_000);
}
