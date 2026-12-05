#![no_std]

use defmt_rtt as _;

// A panic stops this firmware; attach a debugger to investigate.
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    defmt::error!("panic");
    cortex_m::interrupt::disable();
    loop {
        cortex_m::asm::wfi();
    }
}

mod motion;
pub mod tb6612;
