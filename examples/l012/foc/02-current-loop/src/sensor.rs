#[path = "../../common/mt6701.rs"]
mod mt6701;
pub use mt6701::*;
use embassy_cw32::spi;

impl Encoder<'_> {
    pub fn read_angle(&mut self) -> Result<u16, spi::Error> {
        self.read_board_angle_blocking()
    }
}
