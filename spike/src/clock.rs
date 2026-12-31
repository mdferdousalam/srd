//! One monotonic clock for every measurement.

#[allow(deprecated)]
/// Microseconds on the clock that ScreenCaptureKit's `displayTime` also uses.
pub fn now_us() -> u64 {
    // SAFETY: takes no arguments and cannot fail.
    mach_ticks_to_us(unsafe { libc::mach_absolute_time() })
}

/// Converts Mach absolute ticks to microseconds.
#[allow(deprecated)]
pub fn mach_ticks_to_us(ticks: u64) -> u64 {
    let mut tb = libc::mach_timebase_info { numer: 0, denom: 0 };
    // SAFETY: `tb` is a valid out-pointer for the duration of the call.
    unsafe { libc::mach_timebase_info(&raw mut tb) };
    (u128::from(ticks) * u128::from(tb.numer) / u128::from(tb.denom) / 1000) as u64
}
