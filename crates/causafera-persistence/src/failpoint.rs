//! Named points at which a test can stop the process or refuse an operation.
//!
//! Without the `failpoints` feature this is nothing. With it,
//! `CAUSAFERA_FAILPOINT=<name>@<n>` aborts the process the `n`th time `name` is
//! reached, and `<name>@<n>!error` returns an I/O error there instead.

/// Marks a point between two writes.
#[cfg(not(feature = "failpoints"))]
#[inline]
pub fn reach(_name: &str) -> std::io::Result<()> {
    Ok(())
}

/// Marks a point between two writes.
#[cfg(feature = "failpoints")]
pub fn reach(name: &str) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};

    static REACHED: AtomicU64 = AtomicU64::new(0);

    let Ok(armed) = std::env::var("CAUSAFERA_FAILPOINT") else {
        return Ok(());
    };
    let (armed, refuse) = match armed.strip_suffix("!error") {
        Some(armed) => (armed, true),
        None => (armed.as_str(), false),
    };
    let Some((point, occurrence)) = armed.split_once('@') else {
        return Ok(());
    };
    // One point is armed per process, so one counter serves.
    if point != name
        || occurrence.parse() != Ok(REACHED.fetch_add(1, Ordering::Relaxed).wrapping_add(1))
    {
        return Ok(());
    }
    if refuse {
        return Err(std::io::Error::other(format!("failpoint {name}")));
    }
    std::process::abort()
}
