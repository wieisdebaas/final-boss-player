//! Cast sessions. The daemon stays the controller: a Cast device fetches the
//! original file, and this computer's speakers stay quiet until the session ends.

mod client;
mod discover;
mod hub;
mod serve;
mod session;
mod wire;

pub use hub::Hub;
pub use session::{
    cover_file, CastDevice, CastDevices, Media, Session, SessionFault, SliderTarget,
};

use std::path::Path;

/// Notices a Cast device produces while a session is away from this computer.
#[derive(Debug, Clone, PartialEq)]
pub enum CastNotice {
    /// The device answered and reported its own volume.
    Connected { volume: f32 },
    /// Playback position and play/pause, as the device reports them.
    Status { position_ms: u64, playing: bool },
    /// The current file reached its end on the device.
    Finished,
    /// The device refused the file.
    Rejected,
    /// The device never accepted the connection.
    Unreachable,
    /// The device dropped an active session.
    Lost,
}

/// What the player thread asks the Cast worker to do. The worker owns the network.
pub trait CastOutlet: Send {
    fn connect(&mut self, device: &CastDevice, media: &Media);
    fn load(&mut self, media: &Media);
    fn pause(&mut self);
    fn resume(&mut self);
    fn seek(&mut self, position_ms: u64);
    fn set_volume(&mut self, level: f32);
    fn stop(&mut self);
    fn poll(&mut self) -> CastPoll;
}

/// Notices plus a device list, when the list changed since the last poll.
#[derive(Debug, Clone, PartialEq)]
pub struct CastPoll {
    pub notices: Vec<CastNotice>,
    pub devices: Option<CastDevices>,
}

/// MIME type a Cast device is offered for this file. Unknown types are still
/// offered; the device rejects what it cannot play.
pub fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .as_deref()
    {
        Some("mp3") => "audio/mpeg",
        Some("m4a") | Some("mp4") | Some("aac") => "audio/mp4",
        Some("flac") => "audio/flac",
        Some("wav") => "audio/wav",
        Some("ogg") | Some("oga") | Some("opus") => "audio/ogg",
        _ => "application/octet-stream",
    }
}
