use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientMessage {
    pub v: u32,
    pub id: u64,
    #[serde(flatten)]
    pub cmd: Command,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    Hello,
    Ping,
    GetState,
    AddFolder {
        path: String,
    },
    RemoveFolder {
        path: String,
    },
    Rescan {
        full: bool,
    },
    Query {
        kind: String,
        #[serde(default)]
        q: String,
        #[serde(default = "default_query_limit")]
        limit: u32,
        #[serde(default)]
        offset: u32,
        /// all, title, artist, album, or genre. Empty means all.
        #[serde(default)]
        field: String,
        /// Parent genre family, or empty for every genre.
        #[serde(default)]
        genre: String,
    },
    Play {
        track_id: i64,
        /// "album", "artist", "library", "genre", or "search". Omitted means the track's album.
        #[serde(default)]
        scope: String,
        /// Result order when `scope` is "search". Empty for every other scope.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        track_ids: Vec<i64>,
    },
    PlayAlbum {
        album_id: i64,
    },
    PlayArtist {
        artist_id: i64,
    },
    Pause,
    Toggle,
    Next,
    Previous,
    Seek {
        position_ms: u64,
    },
    SetVolume {
        level: f32,
    },
    SetShuffle {
        enabled: bool,
    },
    SetRepeat {
        mode: String,
    },
    SetNormalize {
        enabled: bool,
    },
    SetUpdateMetadata {
        enabled: bool,
    },
    SetForceOverwriteTags {
        enabled: bool,
    },
    GetArt {
        album_id: i64,
    },
    GetArtistArt {
        artist_id: i64,
    },
    GetGenreArt {
        name: String,
    },
    PlayGenre {
        name: String,
    },
    /// Permanently deletes the audio file and its library row.
    DeleteTrack {
        track_id: i64,
    },
    /// Opens the file's parent folder, with the file selected when the file manager supports it.
    RevealTrack {
        track_id: i64,
    },
    /// The device list is open (`active`) or has been closed.
    CastWatch {
        active: bool,
    },
    /// `device_id` empty chooses this computer.
    CastTo {
        device_id: String,
    },
    /// Empty `port` clears the saved Cast port and turns Cast off.
    SetCastPort {
        port: String,
    },
}

/// A Cast device the listener can choose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CastDeviceInfo {
    pub id: String,
    pub name: String,
}

fn default_query_limit() -> u32 {
    100
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    Response {
        id: u64,
        ok: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        result: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<ProtocolError>,
    },
    Event {
        event: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        state: Option<PlayerState>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerState {
    pub lifecycle: String,
    pub playing: bool,
    pub track: Option<Value>,
    pub position_ms: u64,
    pub duration_ms: Option<u64>,
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: String,
    pub scan: Option<Value>,
    pub folders: Vec<String>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub generation: u64,
    /// Queue the current track belongs to: "album", "artist", or "library".
    #[serde(default = "default_scope")]
    pub scope: String,
    /// When set, each track is gained so songs play at a similar loudness.
    #[serde(default)]
    pub normalize: bool,
    /// When set, a scan also fills missing genre and cover art from the network.
    #[serde(default)]
    pub update_metadata: bool,
    /// When set with update_metadata, replace existing file genre/cover tags.
    #[serde(default)]
    pub force_overwrite_tags: bool,
    /// Progress of that lookup: `{looking, looked, total}`.
    #[serde(default)]
    pub metadata: Option<Value>,
    /// `off`, `connecting`, or `active`.
    #[serde(default = "default_cast_status")]
    pub cast_status: String,
    #[serde(default)]
    pub cast_device_id: String,
    #[serde(default)]
    pub cast_device_name: String,
    #[serde(default)]
    pub cast_devices: Vec<CastDeviceInfo>,
    #[serde(default)]
    pub cast_looking: bool,
    /// Saved Cast file-server port. Missing means Cast stays off.
    #[serde(default)]
    pub cast_port: Option<u16>,
}

fn default_cast_status() -> String {
    "off".into()
}

fn default_scope() -> String {
    "album".into()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolError {
    pub code: String,
    pub message: String,
}

impl ProtocolError {
    fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

/// Parses one UTF-8 JSON line and enforces protocol version 1.
pub fn parse_client_message(line: &str) -> Result<ClientMessage, ProtocolError> {
    let message: ClientMessage = serde_json::from_str(line)
        .map_err(|error| ProtocolError::new("invalid_request", error.to_string()))?;

    if message.v != PROTOCOL_VERSION {
        return Err(ProtocolError::new(
            "unsupported_version",
            format!("protocol version {} is unsupported", message.v),
        ));
    }

    Ok(message)
}
