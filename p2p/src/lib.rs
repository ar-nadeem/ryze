//! Talks to Wyze cameras over their peer-to-peer protocol, without the
//! vendor's SDK. `tutk` moves bytes; `wyze` gives them meaning;
//! `station` keeps a camera connected.
//!
//! Much of `tutk` and `wyze` is a Rust version of the packages `pkg/tutk` and
//! `pkg/wyze` of go2rtc (<https://github.com/AlexxIT/go2rtc>, MIT), which in turn
//! learned from wyzecam (<https://github.com/kroo/wyzecam>, MIT). Their notices
//! are in THIRD-PARTY-NOTICES.md. Where comments speak of the reference, they
//! mean go2rtc.
//!
//! go2rtc only plays live video and sound. The camera settings in
//! `wyze::control` follow the list of commands in docker-wyze-bridge
//! (<https://github.com/mrlt8/docker-wyze-bridge>, AGPL-3.0). Playing the SD card
//! in `wyze::playback` was worked out from the Wyze app.

pub mod station;
pub mod transport;
pub mod tutk;
pub mod wyze;
