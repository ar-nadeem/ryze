//! Wyze commands, authentication, live video, playback and controls.
//!
//! [`Camera`] is a signed-in session on top of a [`Transport`]. It returns
//! [`Frame`]s, which [`Muxer`] and [`Recorder`] turn into MP4.
//!
//! [`Transport`]: crate::transport::Transport

pub mod audio;
mod auth;
mod camera;
mod control;
mod frame;
mod hl;
mod mp4;
mod mux;
mod nal;
mod playback;
mod speaker;
#[cfg(test)]
mod tests;

pub use auth::BaseStation;
pub use camera::{Camera, Options, Quality};
pub use control::{
    Control, CruisePoint, Direction, NightTrigger, NightVision, Position, Support,
    VideoParam, cmd, param,
};
pub use frame::{Codec, Frame, Kind};
pub use mux::{Muxer, Recorded, Recorder, Segment};
pub use playback::{NO_RECORDING, NO_SD_CARD, PLAYBACK_BUSY, Recording};
pub use speaker::SpeakerFormat;
