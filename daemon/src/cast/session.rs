//! Rules for a Cast session. No network and no files: the player and the Cast
//! worker carry out what this decides.

use std::fs::File;
use std::io::Read;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

/// A speaker or screen found on the local network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CastDevice {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
}

/// The file, cover, and metadata the device is asked to play.
#[derive(Debug, Clone, PartialEq)]
pub struct Media {
    pub token: String,
    pub path: PathBuf,
    pub content_type: String,
    pub position_ms: u64,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover: Option<PathBuf>,
    pub duration_ms: u64,
}

/// Devices currently announced, and whether a search is still running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CastDevices {
    pub looking: bool,
    pub devices: Vec<CastDevice>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionFault {
    Rejected,
    Unreachable,
    Lost,
}

impl SessionFault {
    pub fn code(self) -> &'static str {
        match self {
            Self::Rejected => "cast_rejected",
            Self::Unreachable => "cast_unreachable",
            Self::Lost => "cast_lost",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::Rejected => "This Cast device can't play this file",
            Self::Unreachable => "Couldn't reach the Cast device",
            Self::Lost => "The Cast device stopped responding",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SliderTarget {
    /// The level belongs to this computer.
    Local(f32),
    /// The level belongs to the Cast device.
    Device(f32),
}

/// How the device's reported volume was taken.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Adopted {
    pub level: f32,
    /// The listener moved the slider before the device reported, so the device
    /// should be set to `level` rather than left alone.
    pub push: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ended {
    pub volume: f32,
    pub fault: Option<SessionFault>,
}

#[derive(Debug, Clone, PartialEq)]
enum Phase {
    Computer,
    Connecting { device: CastDevice },
    Device { device: CastDevice, volume: f32 },
}

/// One Cast session, or playback on this computer.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    phase: Phase,
    /// Volume to put back on this computer. Unchanged while away.
    local_volume: f32,
    /// Slider level chosen before the device reported its own volume.
    pending: Option<f32>,
    token: String,
}

impl Session {
    pub fn new(local_volume: f32) -> Self {
        Self {
            phase: Phase::Computer,
            local_volume: clamp_unit(local_volume),
            pending: None,
            token: fresh_token(),
        }
    }

    pub fn away(&self) -> bool {
        !matches!(self.phase, Phase::Computer)
    }

    pub fn active(&self) -> bool {
        matches!(self.phase, Phase::Device { .. })
    }

    pub fn status_name(&self) -> &'static str {
        match self.phase {
            Phase::Computer => "off",
            Phase::Connecting { .. } => "connecting",
            Phase::Device { .. } => "active",
        }
    }

    pub fn device(&self) -> Option<&CastDevice> {
        match &self.phase {
            Phase::Computer => None,
            Phase::Connecting { device } | Phase::Device { device, .. } => Some(device),
        }
    }

    pub fn device_id(&self) -> &str {
        self.device().map(|device| device.id.as_str()).unwrap_or("")
    }

    pub fn device_name(&self) -> &str {
        self.device()
            .map(|device| device.name.as_str())
            .unwrap_or("")
    }

    pub fn local_volume(&self) -> f32 {
        self.local_volume
    }

    /// Volume the slider shows. This computer's level until the device reports,
    /// then the device's level.
    pub fn slider_volume(&self) -> f32 {
        match &self.phase {
            Phase::Computer => self.local_volume,
            Phase::Connecting { .. } => self.pending.unwrap_or(self.local_volume),
            Phase::Device { volume, .. } => *volume,
        }
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// Leaves this computer. A session already underway keeps the original
    /// computer volume, so a device level is never saved as the local level.
    pub fn begin(&mut self, device: CastDevice, local_volume: f32) {
        if !self.away() {
            self.local_volume = clamp_unit(local_volume);
        }
        self.phase = Phase::Connecting { device };
        self.pending = None;
        self.rotate_token();
    }

    /// The device reported `device_volume`. A slider move made beforehand wins.
    pub fn connected(&mut self, device_volume: f32) -> Adopted {
        let Some(device) = self.device().cloned() else {
            return Adopted {
                level: self.local_volume,
                push: false,
            };
        };
        let push = self.pending.is_some();
        let level = clamp_unit(self.pending.unwrap_or(device_volume));
        self.pending = None;
        self.phase = Phase::Device {
            device,
            volume: level,
        };
        Adopted { level, push }
    }

    pub fn set_device_volume(&mut self, level: f32) {
        if let Phase::Device { volume, .. } = &mut self.phase {
            *volume = clamp_unit(level);
        }
    }

    pub fn set_slider(&mut self, level: f32) -> SliderTarget {
        let level = clamp_unit(level);
        match &mut self.phase {
            Phase::Computer => {
                self.local_volume = level;
                SliderTarget::Local(level)
            }
            Phase::Connecting { .. } => {
                self.pending = Some(level);
                SliderTarget::Device(level)
            }
            Phase::Device { volume, .. } => {
                *volume = level;
                SliderTarget::Device(level)
            }
        }
    }

    pub fn rotate_token(&mut self) -> &str {
        self.token = fresh_token();
        &self.token
    }

    /// Ends the session. The returned volume is this computer's saved level.
    pub fn finish(&mut self, fault: Option<SessionFault>) -> Ended {
        let volume = self.local_volume;
        self.phase = Phase::Computer;
        self.pending = None;
        self.rotate_token();
        Ended { volume, fault }
    }
}

/// Cached album cover for a track, when the track has one on disk.
pub fn cover_file(art_dir: &Path, meta: &serde_json::Value) -> Option<PathBuf> {
    if meta.get("has_art").and_then(|value| value.as_bool()) != Some(true) {
        return None;
    }
    let album_id = meta.get("album_id").and_then(|value| value.as_i64())?;
    let path = art_dir.join(format!("album-{album_id}.jpg"));
    path.is_file().then_some(path)
}

/// Address of this computer on the path used to reach `peer`.
pub fn source_ip(peer: IpAddr) -> std::io::Result<IpAddr> {
    let bind = match peer {
        IpAddr::V4(_) => std::net::SocketAddr::from((std::net::Ipv4Addr::UNSPECIFIED, 0)),
        IpAddr::V6(_) => std::net::SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, 0)),
    };
    let socket = std::net::UdpSocket::bind(bind)?;
    socket.connect(std::net::SocketAddr::new(peer, 9))?;
    Ok(socket.local_addr()?.ip())
}

pub fn http_base(ip: IpAddr, port: u16) -> String {
    match ip {
        IpAddr::V4(ip) => format!("http://{ip}:{port}"),
        IpAddr::V6(ip) => format!("http://[{ip}]:{port}"),
    }
}

fn clamp_unit(level: f32) -> f32 {
    if level.is_finite() {
        level.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn fresh_token() -> String {
    let mut bytes = [0u8; 16];
    if let Ok(mut file) = File::open("/dev/urandom") {
        let _ = file.read_exact(&mut bytes);
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str) -> CastDevice {
        CastDevice {
            id: id.into(),
            name: id.into(),
            host: "10.0.0.8".into(),
            port: 8009,
        }
    }

    #[test]
    fn a_session_adopts_the_device_volume_and_restores_this_computer() {
        let mut session = Session::new(0.4);
        session.begin(device("nest"), 0.4);
        assert!(session.away());
        assert!((session.slider_volume() - 0.4).abs() < f32::EPSILON);
        let adopted = session.connected(0.2);
        assert!(!adopted.push);
        assert!((session.slider_volume() - 0.2).abs() < f32::EPSILON);
        assert_eq!(session.set_slider(0.8), SliderTarget::Device(0.8));
        assert!((session.local_volume() - 0.4).abs() < f32::EPSILON);

        let ended = session.finish(None);
        assert!((ended.volume - 0.4).abs() < f32::EPSILON);
        assert!(ended.fault.is_none());
        assert!(!session.away());
        assert!((session.slider_volume() - 0.4).abs() < f32::EPSILON);
    }

    #[test]
    fn a_slider_move_before_connect_overrides_the_device_volume() {
        let mut session = Session::new(1.0);
        session.begin(device("nest"), 1.0);
        assert_eq!(session.set_slider(0.3), SliderTarget::Device(0.3));
        let adopted = session.connected(0.9);
        assert!(adopted.push);
        assert!((adopted.level - 0.3).abs() < f32::EPSILON);
        assert!((session.local_volume() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_lost_device_names_the_error_and_keeps_the_computer_volume() {
        let mut session = Session::new(0.5);
        session.begin(device("nest"), 0.5);
        session.connected(0.2);
        let ended = session.finish(Some(SessionFault::Lost));
        assert!((ended.volume - 0.5).abs() < f32::EPSILON);
        assert_eq!(
            ended.fault.unwrap().message(),
            "The Cast device stopped responding"
        );
    }

    #[test]
    fn moving_to_another_device_keeps_the_original_computer_volume() {
        let mut session = Session::new(0.5);
        session.begin(device("nest"), 0.5);
        session.connected(0.2);
        session.begin(device("kitchen"), 0.2);
        assert!((session.local_volume() - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn a_new_token_replaces_the_previous_link() {
        let mut session = Session::new(1.0);
        let first = session.token().to_string();
        session.begin(device("nest"), 1.0);
        let second = session.token().to_string();
        assert_ne!(first, second);
        session.rotate_token();
        assert_ne!(session.token(), second);
    }
}
