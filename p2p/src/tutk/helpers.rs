//! Clock values and session IDs.

use std::time::{SystemTime, UNIX_EPOCH};

fn since_epoch() -> std::time::Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

pub(crate) fn unix_seconds() -> u32 {
    since_epoch().as_secs() as u32
}

pub(crate) fn unix_millis() -> u32 {
    since_epoch().as_millis() as u32
}

/// Session IDs are the clock in nanoseconds, as in the reference client.
pub(crate) fn gen_session_id() -> [u8; 8] {
    (since_epoch().as_nanos() as u64).to_le_bytes()
}
