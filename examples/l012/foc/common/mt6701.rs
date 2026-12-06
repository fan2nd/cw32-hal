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
        self.cs.set_low();
        self.finish_frame::<BOUNDED>().map(|bits| (bits >> 10) as u16)
    }

    /// Timestamp the SSI frame at CS assertion, before clocks or ISR delays.
    pub fn read_timed_board_angle(&mut self, clock: impl FnOnce() -> u16)
        -> Result<(u16, u16), FrameError>
    {
        let stamp = cortex_m::interrupt::free(|_| {
            self.cs.set_low();
            clock()
        });
        let bits = self.finish_frame::<true>().map_err(FrameError::Transfer)?;
        // MSB-first CRC-6, x^6 + x + 1, over the 14 angle and four status bits.
        let mut remainder = bits;
        for bit in (6..24).rev() {
            if remainder & (1 << bit) != 0 {
                remainder ^= 0x43 << (bit - 6);
            }
        }
        if remainder != 0 { return Err(FrameError::Crc); }
        Ok((board_angle((bits >> 10) as u16), stamp))
    }

    fn finish_frame<const BOUNDED: bool>(&mut self) -> Result<u32, spi::Error> {
        let mut frame = [0u8; 3];
        let result = if BOUNDED {
            self.spi.blocking_transfer_in_place_bounded(&mut frame, 256)
        } else {
            self.spi.blocking_transfer_in_place(&mut frame)
        };
        self.cs.set_high();
        result?;
        Ok(u32::from_be_bytes([0, frame[0], frame[1], frame[2]]))
    }
}

#[derive(Clone, Copy, Debug, defmt::Format)]
pub enum FrameError { Transfer(spi::Error), Crc }

#[inline]
fn board_angle(raw: u16) -> u16 {
    (ENCODER_COUNTS_PER_REV - raw) & (ENCODER_COUNTS_PER_REV - 1)
}
