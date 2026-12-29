//! Pinned V10 outputs, so that a change made for speed shows if it changed
//! what a tick computes or names (plan P7).
//!
//! The continuation root covers the whole saved state, with every causal
//! reference as an address. A deliberate change of physics, of addressing or of
//! the page format changes these values; nothing else may.

use std::fmt::Write;

use causafera_runtime::{
    ActiveChunkShape, AuditTap, Runtime, RuntimeConfig, hydrology_benchmark_config,
};

/// FNV-1a over the `Debug` rendering, so a large value is never held as text.
struct Digest(u64);

impl Write for Digest {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        for byte in text.bytes() {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
        Ok(())
    }
}

/// The root after `ticks`, and the witnesses of the tick that follows.
fn observed(config: RuntimeConfig, ticks: u64) -> (String, u64) {
    let mut runtime = Runtime::new_continuation(config, AuditTap::None).unwrap();
    for _ in 0..ticks {
        runtime.advance_tick().unwrap();
    }
    let root = runtime.continuation_root().unwrap();
    let mut text = String::new();
    for byte in root {
        write!(text, "{byte:02x}").unwrap();
    }
    let mut digest = Digest(0xcbf2_9ce4_8422_2325);
    write!(digest, "{:?}", runtime.advance_tick_witnessed().unwrap()).unwrap();
    (text, digest.0)
}

#[test]
fn one_wet_chunk() {
    let config = hydrology_benchmark_config(0, ActiveChunkShape::Line, true, true);
    assert_eq!(
        observed(config, 12),
        (
            "78a00e6dfe9c131e27df3db6bf3ad8357d28cf8f87a138b54fe8ce1313b32ec8".to_owned(),
            9297800514868135667,
        )
    );
}

#[test]
fn one_still_chunk() {
    let config = hydrology_benchmark_config(0, ActiveChunkShape::Line, false, false);
    assert_eq!(
        observed(config, 6),
        (
            "603b266dfc601e53df44ba89cdebcaaa4fa27ef599dcfc838fb0ab311bf072bd".to_owned(),
            11063594560404251322,
        )
    );
}

#[test]
fn nine_wet_chunks() {
    let config = hydrology_benchmark_config(1, ActiveChunkShape::Area, true, true);
    assert_eq!(
        observed(config, 3),
        (
            "173091910218cf4742abec59d096e5d59f9e1d9015a00fde279f86b852c9d9a2".to_owned(),
            11414175074507900110,
        )
    );
}

/// Large enough that the stages spread over threads cut their work into more
/// than one part.
#[test]
fn twenty_five_wet_chunks() {
    let config = hydrology_benchmark_config(2, ActiveChunkShape::Area, true, true);
    assert_eq!(
        observed(config, 12),
        (
            "4563abc232c2cff348c980220678de5ab272a42a2dd9ed8351bddc22d4f0f177".to_owned(),
            1255904120963683069,
        )
    );
}
