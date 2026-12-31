//! The app's settings for the shared camera connections.

use crate::settings;
use std::time::Duration;
pub use wyze_p2p::station::*;

/// Longest replay on offer, plus room for the group of pictures it starts in.
const REPLAY: Duration = Duration::from_secs(60 + 15);

pub fn tuning() -> Tuning {
    Box::new(|| {
        let settings = settings::current();
        Limits {
            longest_pause: Duration::from_secs(settings.network.max_backoff_seconds.into()),
            stall: Duration::from_secs(settings.network.stall_seconds.into()),
            keep: if settings.recording.replay { REPLAY } else { RECENT },
        }
    })
}
