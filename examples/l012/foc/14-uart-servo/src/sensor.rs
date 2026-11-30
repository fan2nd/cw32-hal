#[path = "../../common/mt6701.rs"]
mod mt6701;
pub use mt6701::*;
use embassy_cw32::spi;

impl Encoder<'_> {
    /// A first-frame timeout leaves the HAL controller flushed and re-enabled.
    /// Start a fresh SSI frame after the encoder has seen CS idle.
    pub fn read_initial_angle(&mut self) -> Result<u16, spi::Error> {
        match self.read_board_angle() {
            Err(spi::Error::PollTimeout) => {
                cortex_m::asm::delay(192);
                self.read_board_angle()
            }
            result => result,
        }
    }
}
