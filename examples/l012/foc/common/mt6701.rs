//! MT6701 SSI on the L012 FOC board.
use crate::board_resources::EncoderSpi;
use embassy_cw32::{
    gpio::{Level, Output, Speed},
    mode::Blocking,
    spi::{self, Spi},
    time::Hertz,
};
use embedded_hal::spi::MODE_1;

pub const ENCODER_COUNTS_PER_REV: u16 = 16_384;

pub fn connect(pins: EncoderSpi) -> Encoder<'static> {
    let cs = Output::new(pins.cs, Level::High, Speed::Default);
    let mut config = spi::Config::default();
    config.mode = MODE_1;
    config.frequency = Hertz(4_000_000);
    let spi = Spi::new_blocking(pins.spi, pins.sck, pins.mosi, pins.miso, config).unwrap();
    Encoder::new(spi, cs)
}

pub struct Encoder<'d> {
    spi: Spi<'d, Blocking>,
    cs: Output<'d>,
}

impl<'d> Encoder<'d> {
    pub fn new(spi: Spi<'d, Blocking>, cs: Output<'d>) -> Self {
        Self { spi, cs }
    }

    #[inline]
    pub fn read_raw_angle(&mut self) -> Result<u16, spi::Error> {
        self.read_frame::<true>()
    }

    #[inline]
    pub fn read_board_angle(&mut self) -> Result<u16, spi::Error> {
        self.read_raw_angle().map(board_angle)
    }

    pub fn read_board_angle_blocking(&mut self) -> Result<u16, spi::Error> {
        self.read_frame::<false>().map(board_angle)
    }

    #[inline]
    fn read_frame<const BOUNDED: bool>(&mut self) -> Result<u16, spi::Error> {
        let mut frame = [0u8; 3];
        self.cs.set_low();
        let result = if BOUNDED {
            self.spi.blocking_transfer_in_place_bounded(&mut frame, 256)
        } else {
            self.spi.blocking_transfer_in_place(&mut frame)
        };
        self.cs.set_high();
        result?;
        Ok((u16::from(frame[0]) << 6) | (u16::from(frame[1]) >> 2))
    }
}

#[inline]
fn board_angle(raw: u16) -> u16 {
    (ENCODER_COUNTS_PER_REV - raw) & (ENCODER_COUNTS_PER_REV - 1)
}
