//! L012 FOC analog front-end values and ADC conversions.

pub const ADC_REFERENCE_MV: u32 = 5_000;
pub const ADC_FULL_SCALE: u32 = 4_095;
pub const BUS_DIVIDER_RATIO: u32 = 11; // C project: RV1=1, RV2=10.

pub const CURRENT_SHUNT_MOHM: u32 = 50;
pub const CURRENT_AMPLIFIER_GAIN: u32 = 10;

pub fn q15_from_adc(sample: u16, offset: u16) -> i16 {
    let signed = i32::from(offset) - i32::from(sample);
    // The C project feeds the calibrated ADC difference directly to Clarke /
    // Park and tunes both PI loops in ADC-count units (M1_IQ_MAX_COUNTS=2000).
    // Do not normalize by 2048 here: that multiplies the measured current by
    // sixteen and makes a normal speed command saturate the power stage.
    signed.clamp(-32_767, 32_767) as i16
}

/// Convert a calibrated ADC difference to mA using the board's 2.5 V bias,
/// 50 mOhm shunt and 10x current amplifier. The bias itself is removed by the
/// runtime offset sample before this function is called; no floating point or
/// 64-bit intermediate is needed.
pub fn current_ma_from_counts(counts: i16) -> i32 {
    let output_mv =
        i32::from(counts).saturating_mul(ADC_REFERENCE_MV as i32) / ADC_FULL_SCALE as i32;
    output_mv.saturating_mul(1_000) / (CURRENT_SHUNT_MOHM * CURRENT_AMPLIFIER_GAIN) as i32
}
