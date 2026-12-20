//! Streaming playback engine.
//!
//! Layers, bottom to top:
//! - [`Queue`]: pure logical play order (shuffle / repeat), no I/O.
//! - [`Backend`]: audio output. [`RodioBackend`] decodes straight from the open
//!   file through symphonia and never reads a whole file into memory; tests use
//!   a fake so no audio device is required.
//! - [`Engine`]: queue + backend state machine (play/pause/next/seek/...).
//! - [`Player`]: a dedicated thread that owns the engine (audio streams are not
//!   `Send`), mirrors it into [`AppState`] and persists the last position.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink, Source};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::oneshot;

use crate::cast::{
    self, CastDevice, CastDevices, CastNotice, CastOutlet, Media, Session, SessionFault,
    SliderTarget,
};
use crate::scan::TimedIo;
use crate::state::{AppState, PlaybackUpdate};

/// `previous` restarts the current track when it is further in than this.
const RESTART_THRESHOLD_MS: u64 = 3_000;
const TICK: Duration = Duration::from_millis(100);
const PUBLISH_INTERVAL: Duration = Duration::from_millis(1_000);
const PERSIST_INTERVAL: Duration = Duration::from_secs(5);
/// How long a caller waits for the playback thread to answer a command before
/// reporting `player_busy` (the thread may be stuck on a stalled mount).
pub const REPLY_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest a single open + probe of an audio file may take.
const OPEN_TIMEOUT: Duration = Duration::from_secs(5);
/// Threads that stalled opens may strand; further opens then fail fast.
const OPEN_WORKERS: usize = 2;

// ------------------------------------------------------------------ errors

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayError {
    pub code: String,
    pub message: String,
}

impl PlayError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    fn file_unavailable(path: &Path, detail: impl std::fmt::Display) -> Self {
        Self::new(
            "file_unavailable",
            format!("{} is unavailable: {detail}", path.display()),
        )
    }
}

impl std::fmt::Display for PlayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for PlayError {}

// ------------------------------------------------------------------- queue

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    Off,
    All,
    One,
}

impl Repeat {
    pub fn parse(mode: &str) -> Option<Self> {
        match mode {
            "off" => Some(Self::Off),
            "all" => Some(Self::All),
            "one" => Some(Self::One),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::All => "all",
            Self::One => "one",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Removal {
    pub was_current: bool,
    /// Another track follows the removed one in play order.
    pub has_next: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QueueItem {
    pub id: i64,
    pub path: PathBuf,
    pub duration_ms: u64,
    /// Track JSON exposed to clients as `PlayerState.track`.
    pub meta: Value,
}

/// Logical play order. `order` maps play position to an index in `items`.
pub struct Queue {
    items: Vec<QueueItem>,
    order: Vec<usize>,
    pos: usize,
    shuffle: bool,
    repeat: Repeat,
    rng: u64,
}

impl Queue {
    pub fn new(seed: u64) -> Self {
        Self {
            items: Vec::new(),
            order: Vec::new(),
            pos: 0,
            shuffle: false,
            repeat: Repeat::Off,
            rng: seed | 1,
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Replaces the queue. Returns false (leaving it untouched) for an empty
    /// list or an out-of-range start index.
    pub fn set(&mut self, items: Vec<QueueItem>, start: usize) -> bool {
        if start >= items.len() {
            return false;
        }
        self.items = items;
        if self.shuffle {
            self.reshuffle(Some(start));
            self.pos = 0;
        } else {
            self.order = (0..self.items.len()).collect();
            self.pos = start;
        }
        true
    }

    /// Drops one id from the queue. The current track stays put when a
    /// different id is removed. Removing the current track selects the next
    /// one, or the previous one when it was last.
    pub fn remove_id(&mut self, id: i64) -> Option<Removal> {
        let item_index = self.items.iter().position(|item| item.id == id)?;
        let order_pos = self.order.iter().position(|&index| index == item_index)?;
        let was_current = order_pos == self.pos;
        let has_next = order_pos + 1 < self.order.len();
        self.items.remove(item_index);
        self.order = self
            .order
            .iter()
            .copied()
            .filter(|index| *index != item_index)
            .map(|index| if index > item_index { index - 1 } else { index })
            .collect();
        if self.order.is_empty() {
            self.pos = 0;
        } else if order_pos < self.pos {
            self.pos -= 1;
        } else if order_pos == self.pos && self.pos >= self.order.len() {
            self.pos = self.order.len() - 1;
        }
        Some(Removal {
            was_current,
            has_next,
        })
    }

    /// Original insert order, not the shuffled play order.
    pub fn source_ids(&self) -> Vec<i64> {
        self.items.iter().map(|item| item.id).collect()
    }

    pub fn current(&self) -> Option<&QueueItem> {
        self.order.get(self.pos).map(|&index| &self.items[index])
    }

    /// Advances. `auto` marks end-of-track advancement (repeat-one repeats).
    /// Returns `None` at the end of the queue, leaving the last track selected.
    pub fn next(&mut self, auto: bool) -> Option<&QueueItem> {
        if self.items.is_empty() {
            return None;
        }
        if auto && self.repeat == Repeat::One {
            return self.current();
        }
        if self.pos + 1 < self.order.len() {
            self.pos += 1;
        } else if self.repeat == Repeat::All {
            if self.shuffle {
                self.reshuffle(None);
            }
            self.pos = 0;
        } else {
            return None;
        }
        self.current()
    }

    /// Steps back; stays on the first track unless repeat-all wraps.
    pub fn previous(&mut self) -> Option<&QueueItem> {
        if self.items.is_empty() {
            return None;
        }
        if self.pos > 0 {
            self.pos -= 1;
        } else if self.repeat == Repeat::All {
            self.pos = self.order.len() - 1;
        }
        self.current()
    }

    pub fn set_repeat(&mut self, repeat: Repeat) {
        self.repeat = repeat;
    }

    pub fn repeat(&self) -> Repeat {
        self.repeat
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    pub fn set_shuffle(&mut self, enabled: bool) {
        if enabled == self.shuffle {
            return;
        }
        self.shuffle = enabled;
        let current = self.order.get(self.pos).copied();
        if enabled {
            self.reshuffle(current);
            self.pos = 0;
        } else {
            self.order = (0..self.items.len()).collect();
            self.pos = current.unwrap_or(0);
        }
    }

    /// New random order, optionally pinning `first` to the front.
    fn reshuffle(&mut self, first: Option<usize>) {
        let mut order: Vec<usize> = (0..self.items.len())
            .filter(|index| Some(*index) != first)
            .collect();
        for i in (1..order.len()).rev() {
            let j = (self.next_random() % (i as u64 + 1)) as usize;
            order.swap(i, j);
        }
        if let Some(first) = first {
            order.insert(0, first);
        }
        self.order = order;
    }

    fn next_random(&mut self) -> u64 {
        // xorshift64*: plenty for shuffling a play queue.
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

// ----------------------------------------------------------------- backend

/// Audio output. `play` must stream from `path`, not read it whole.
pub trait Backend {
    fn play(&mut self, path: &Path, start_ms: u64) -> Result<(), PlayError>;
    fn pause(&mut self);
    fn resume(&mut self);
    fn stop(&mut self);
    fn seek(&mut self, position_ms: u64) -> Result<(), PlayError>;
    fn set_volume(&mut self, level: f32);
    fn position_ms(&self) -> u64;
    /// The loaded track has played to its end.
    fn finished(&self) -> bool;
}

/// rodio/cpal output with symphonia decoding (FLAC, MP3, Vorbis, AAC, WAV).
///
/// The output device is opened lazily on first play, so a daemon on a machine
/// without audio still serves the library and reports `audio_unavailable`
/// only when playback is actually requested.
pub struct RodioBackend {
    output: Option<(OutputStream, OutputStreamHandle)>,
    sink: Option<Sink>,
    volume: f32,
    base_ms: u64,
    /// Bounded worker pool for the file open / probe / initial seek, which can
    /// block indefinitely on a dead network mount.
    io: TimedIo,
}

impl RodioBackend {
    pub fn new() -> Self {
        Self::with_open_timeout(OPEN_TIMEOUT)
    }

    pub fn with_open_timeout(timeout: Duration) -> Self {
        Self {
            output: None,
            sink: None,
            volume: 1.0,
            base_ms: 0,
            io: TimedIo::new(OPEN_WORKERS, timeout),
        }
    }
}

type OpenedTrack = (Decoder<BufReader<File>>, u64);

/// Opens, probes and (optionally) seeks a file. Runs on a timed I/O worker.
fn open_decoder(path: &Path, start_ms: u64) -> Result<OpenedTrack, PlayError> {
    let file = File::open(path).map_err(|error| PlayError::file_unavailable(path, error))?;
    let mut decoder = Decoder::new(BufReader::new(file)).map_err(|error| {
        PlayError::new(
            "decode_failed",
            format!("could not decode {}: {error}", path.display()),
        )
    })?;
    let mut base_ms = 0;
    if start_ms > 0 {
        match decoder.try_seek(Duration::from_millis(start_ms)) {
            Ok(()) => base_ms = start_ms,
            Err(error) => tracing::warn!(%error, "could not seek to start position"),
        }
    }
    Ok((decoder, base_ms))
}

impl Default for RodioBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl Backend for RodioBackend {
    fn play(&mut self, path: &Path, start_ms: u64) -> Result<(), PlayError> {
        // Open and probe before touching the current sink, so a bad file does
        // not interrupt whatever is playing.
        // The open runs on a timed worker: a stalled mount maps to
        // `file_unavailable` (so auto-advance can skip it) instead of wedging
        // the playback thread.
        let owned = path.to_path_buf();
        let (decoder, base_ms) = self
            .io
            .call(move || Ok(open_decoder(&owned, start_ms)))
            .map_err(|error| PlayError::file_unavailable(path, error))??;

        self.stop();
        if self.output.is_none() {
            self.output = Some(OutputStream::try_default().map_err(|error| {
                PlayError::new(
                    "audio_unavailable",
                    format!("no audio output device: {error}"),
                )
            })?);
        }
        let handle = &self.output.as_ref().expect("output was just opened").1;
        let sink = Sink::try_new(handle).map_err(|error| {
            PlayError::new("audio_unavailable", format!("audio output failed: {error}"))
        })?;
        sink.set_volume(self.volume);
        sink.append(decoder);
        self.sink = Some(sink);
        self.base_ms = base_ms;
        Ok(())
    }

    fn pause(&mut self) {
        if let Some(sink) = &self.sink {
            sink.pause();
        }
    }

    fn resume(&mut self) {
        if let Some(sink) = &self.sink {
            sink.play();
        }
    }

    fn stop(&mut self) {
        if let Some(sink) = self.sink.take() {
            sink.stop();
        }
        self.base_ms = 0;
    }

    fn seek(&mut self, position_ms: u64) -> Result<(), PlayError> {
        let sink = self
            .sink
            .as_ref()
            .ok_or_else(|| PlayError::new("not_playing", "nothing is loaded"))?;
        sink.try_seek(Duration::from_millis(position_ms))
            .map_err(|error| PlayError::new("seek_failed", error.to_string()))?;
        // Sink position is absolute again after an explicit seek.
        self.base_ms = 0;
        Ok(())
    }

    fn set_volume(&mut self, level: f32) {
        self.volume = level;
        if let Some(sink) = &self.sink {
            sink.set_volume(level);
        }
    }

    fn position_ms(&self) -> u64 {
        self.sink.as_ref().map_or(0, |sink| {
            self.base_ms + u64::try_from(sink.get_pos().as_millis()).unwrap_or(u64::MAX)
        })
    }

    fn finished(&self) -> bool {
        self.sink.as_ref().is_some_and(Sink::empty)
    }
}

// ------------------------------------------------------------------ engine

pub struct Engine {
    backend: Box<dyn Backend>,
    queue: Queue,
    /// A track is loaded in the backend (playing or paused).
    loaded: bool,
    playing: bool,
    /// Position to report/resume from while nothing is loaded.
    resume_ms: u64,
    volume: f32,
    error: Option<PlayError>,
    /// Where the current queue came from: "album", "artist", or "library".
    queue_scope: String,
    /// Level each track toward the same loudness.
    normalize: bool,
    /// Fill missing genre and cover art from the network during a scan.
    update_metadata: bool,
    /// Replace existing file genre/cover tags when writing metadata.
    force_overwrite_tags: bool,
    /// Gain for the loaded track. `1.0` when normalization is off.
    track_gain: f32,
    gains: HashMap<String, f32>,
    settings_path: Option<PathBuf>,
    /// Saved Cast file-server port. `None` keeps Cast off.
    cast_port: Option<u16>,
    cast: Session,
    outlet: Option<Box<dyn CastOutlet>>,
    cast_position_ms: u64,
    art_dir: Option<PathBuf>,
}

impl Engine {
    pub fn new(backend: Box<dyn Backend>, seed: u64) -> Self {
        Self {
            backend,
            queue: Queue::new(seed),
            loaded: false,
            playing: false,
            resume_ms: 0,
            volume: 1.0,
            error: None,
            queue_scope: "album".into(),
            normalize: false,
            update_metadata: false,
            force_overwrite_tags: false,
            track_gain: 1.0,
            gains: HashMap::new(),
            settings_path: None,
            cast_port: None,
            cast: Session::new(1.0),
            outlet: None,
            cast_position_ms: 0,
            art_dir: None,
        }
    }

    pub fn set_cast(&mut self, outlet: Box<dyn CastOutlet>, art_dir: Option<PathBuf>) {
        self.outlet = Some(outlet);
        self.art_dir = art_dir;
    }

    pub fn queue_scope(&self) -> &str {
        &self.queue_scope
    }

    pub fn set_queue_scope(&mut self, scope: &str) {
        self.queue_scope = if scope.is_empty() {
            "album".into()
        } else {
            scope.into()
        };
    }

    pub fn current_id(&self) -> Option<i64> {
        self.queue.current().map(|item| item.id)
    }

    /// Ids to restore a search queue. Empty for album, artist, genre, and library.
    pub fn queue_ids(&self) -> Vec<i64> {
        if self.queue_scope == "search" {
            self.queue.source_ids()
        } else {
            Vec::new()
        }
    }

    pub fn view(&self) -> PlaybackUpdate {
        let current = self.queue.current();
        let position_ms = self.current_position();
        let duration_ms = current.map(|item| item.duration_ms).filter(|ms| *ms > 0);
        PlaybackUpdate {
            track: current.map(|item| item.meta.clone()),
            playing: self.playing,
            position_ms: duration_ms.map_or(position_ms, |duration| position_ms.min(duration)),
            duration_ms,
            volume: self.cast.slider_volume(),
            shuffle: self.queue.shuffle(),
            repeat: self.queue.repeat().as_str().into(),
            error_code: self.error.as_ref().map(|error| error.code.clone()),
            error_message: self.error.as_ref().map(|error| error.message.clone()),
            scope: self.queue_scope.clone(),
            normalize: self.normalize,
            update_metadata: self.update_metadata,
            force_overwrite_tags: self.force_overwrite_tags,
            cast_status: self.cast.status_name().into(),
            cast_device_id: self.cast.device_id().into(),
            cast_device_name: self.cast.device_name().into(),
            cast_port: self.cast_port,
        }
    }

    /// Replaces the queue and starts playing `items[start]`.
    pub fn play_items(&mut self, items: Vec<QueueItem>, start: usize) -> Result<(), PlayError> {
        if !self.queue.set(items, start) {
            return Err(PlayError::new("not_found", "nothing to play"));
        }
        self.start_current(0, Direction::Forward, false)
    }

    /// Loads a saved queue paused at `position_ms` without opening audio.
    pub fn restore(&mut self, items: Vec<QueueItem>, start: usize, position_ms: u64) {
        if self.queue.set(items, start) {
            self.backend.stop();
            self.loaded = false;
            self.playing = false;
            self.resume_ms = position_ms;
        }
    }

    pub fn pause(&mut self) {
        if self.cast.away() {
            if self.playing {
                self.playing = false;
                if let Some(outlet) = self.outlet.as_mut() {
                    outlet.pause();
                }
            }
            return;
        }
        if self.loaded && self.playing {
            self.resume_ms = self.backend.position_ms();
            self.backend.pause();
            self.playing = false;
        }
    }

    pub fn toggle(&mut self) -> Result<(), PlayError> {
        if self.playing {
            self.pause();
            Ok(())
        } else if self.cast.away() {
            self.playing = true;
            if let Some(outlet) = self.outlet.as_mut() {
                outlet.resume();
            }
            Ok(())
        } else if self.loaded {
            self.backend.resume();
            self.playing = true;
            Ok(())
        } else if self.queue.current().is_some() {
            let start = self.resume_ms;
            self.start_current(start, Direction::Forward, false)
        } else {
            Err(PlayError::new("not_found", "nothing to play"))
        }
    }

    pub fn skip_next(&mut self) -> Result<(), PlayError> {
        if self.queue.next(false).is_none() {
            // Past the last track: stop at the end rather than erroring.
            self.stop_at_end();
            return Ok(());
        }
        self.start_current(0, Direction::Forward, true)
    }

    /// Drops `id` from the queue. Playback of a different track is left alone.
    /// The playing track moves on to the next one. A paused current track, or
    /// the last track in the queue, stays paused on whatever remains.
    pub fn drop_track(&mut self, id: i64) -> Result<(), PlayError> {
        let was_playing = self.playing;
        let Some(removed) = self.queue.remove_id(id) else {
            return Ok(());
        };
        if !removed.was_current {
            return Ok(());
        }
        if removed.has_next && was_playing && !self.queue.is_empty() {
            return self.start_current(0, Direction::Forward, true);
        }
        self.backend.stop();
        self.loaded = false;
        self.playing = false;
        self.resume_ms = 0;
        if self.cast.away() {
            if self.queue.is_empty() {
                self.stop_at_end();
            } else if let Some(item) = self.queue.current().cloned() {
                self.cast.rotate_token();
                let media = self.media_for(&item, 0, false);
                if let Some(outlet) = self.outlet.as_mut() {
                    outlet.load(&media);
                }
                self.cast_position_ms = 0;
            }
        }
        Ok(())
    }

    pub fn skip_previous(&mut self) -> Result<(), PlayError> {
        if self.queue.current().is_none() {
            return Err(PlayError::new("not_found", "nothing to play"));
        }
        if self.loaded && self.backend.position_ms() > RESTART_THRESHOLD_MS {
            return self.seek(0);
        }
        self.queue.previous();
        self.start_current(0, Direction::Backward, true)
    }

    pub fn seek(&mut self, position_ms: u64) -> Result<(), PlayError> {
        let duration = self.queue.current().map_or(0, |item| item.duration_ms);
        let position_ms = if duration > 0 {
            position_ms.min(duration)
        } else {
            position_ms
        };
        if self.cast.away() {
            self.cast_position_ms = position_ms;
            self.resume_ms = position_ms;
            if let Some(outlet) = self.outlet.as_mut() {
                outlet.seek(position_ms);
            }
            return Ok(());
        }
        if self.loaded {
            self.backend.seek(position_ms)?;
        }
        self.resume_ms = position_ms;
        Ok(())
    }

    pub fn set_volume(&mut self, level: f32) -> Result<(), PlayError> {
        if !level.is_finite() {
            return Err(PlayError::new(
                "invalid_argument",
                "volume must be a number",
            ));
        }
        match self.cast.set_slider(level) {
            SliderTarget::Local(level) => {
                self.volume = level;
                self.backend.set_volume(self.output_volume());
            }
            SliderTarget::Device(level) => {
                if let Some(outlet) = self.outlet.as_mut() {
                    outlet.set_volume(level);
                }
            }
        }
        Ok(())
    }

    pub fn set_normalize(&mut self, enabled: bool) {
        self.normalize = enabled;
        self.track_gain = self.current_track_gain();
        if !self.cast.away() {
            self.backend.set_volume(self.output_volume());
        }
        self.save_settings();
    }

    pub fn set_update_metadata(&mut self, enabled: bool) {
        self.update_metadata = enabled;
        if !enabled {
            self.force_overwrite_tags = false;
        }
        self.save_settings();
    }

    pub fn set_force_overwrite_tags(&mut self, enabled: bool) {
        self.force_overwrite_tags = enabled && self.update_metadata;
        self.save_settings();
    }

    /// Saves a Cast port, or clears it when `raw` is empty.
    pub fn set_cast_port(&mut self, raw: &str) -> Result<(), PlayError> {
        let next = parse_cast_port(raw)?;
        if next != self.cast_port && self.cast.away() {
            self.cast_home();
        }
        self.cast_port = next;
        if self
            .error
            .as_ref()
            .is_some_and(|error| error.code == "unavailable")
        {
            self.error = None;
        }
        self.save_settings();
        Ok(())
    }

    pub fn replace_cast_outlet(&mut self, outlet: Option<Box<dyn CastOutlet>>) {
        self.outlet = outlet;
    }

    /// Reads the saved Same volume and metadata switches. Missing files leave
    /// both off.
    pub fn load_settings(&mut self, path: &Path) {
        self.settings_path = Some(path.to_path_buf());
        let Ok(bytes) = fs::read(path) else {
            return;
        };
        #[derive(Deserialize)]
        struct Saved {
            #[serde(default)]
            normalize: bool,
            #[serde(default)]
            update_metadata: bool,
            #[serde(default)]
            force_overwrite_tags: bool,
            #[serde(default)]
            cast_port: Option<u16>,
        }
        if let Ok(saved) = serde_json::from_slice::<Saved>(&bytes) {
            self.normalize = saved.normalize;
            self.update_metadata = saved.update_metadata;
            self.force_overwrite_tags = saved.force_overwrite_tags && saved.update_metadata;
            self.cast_port = saved.cast_port.filter(|port| *port >= 1024);
        }
    }

    fn save_settings(&self) {
        let Some(path) = &self.settings_path else {
            return;
        };
        let mut body = serde_json::json!({
            "normalize": self.normalize,
            "update_metadata": self.update_metadata,
            "force_overwrite_tags": self.force_overwrite_tags,
        });
        if let Some(port) = self.cast_port {
            body["cast_port"] = port.into();
        }
        let Ok(bytes) = serde_json::to_vec(&body) else {
            return;
        };
        let temporary = path.with_extension("json.tmp");
        if fs::write(&temporary, bytes).is_ok() {
            let _ = fs::rename(temporary, path);
        }
    }

    fn output_volume(&self) -> f32 {
        (self.volume * self.track_gain).clamp(0.0, 4.0)
    }

    fn current_track_gain(&mut self) -> f32 {
        if !self.normalize {
            return 1.0;
        }
        let Some(path) = self.queue.current().map(|item| item.path.clone()) else {
            return 1.0;
        };
        self.gain_for(&path)
    }

    fn gain_for(&mut self, path: &Path) -> f32 {
        let key = match std::fs::metadata(path) {
            Ok(meta) => {
                let modified = meta
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|elapsed| elapsed.as_secs())
                    .unwrap_or(0);
                format!("{}:{}:{modified}", path.display(), meta.len())
            }
            Err(_) => return crate::loudness::playback_gain(path),
        };
        if let Some(gain) = self.gains.get(&key) {
            return *gain;
        }
        let gain = crate::loudness::playback_gain(path);
        self.gains.insert(key, gain);
        gain
    }

    pub fn set_shuffle(&mut self, enabled: bool) {
        self.queue.set_shuffle(enabled);
    }

    pub fn set_repeat(&mut self, mode: &str) -> Result<(), PlayError> {
        let repeat = Repeat::parse(mode).ok_or_else(|| {
            PlayError::new("invalid_argument", "repeat mode must be off, all or one")
        })?;
        self.queue.set_repeat(repeat);
        Ok(())
    }

    /// Call periodically: moves on when the current track has finished.
    pub fn tick(&mut self) -> Option<CastDevices> {
        let devices = self.poll_cast();
        if self.cast.away() || !(self.loaded && self.playing && self.backend.finished()) {
            return devices;
        }
        if self.queue.next(true).is_some() {
            // A failure here is already recorded in `self.error`.
            let _ = self.start_current(0, Direction::Forward, true);
        } else {
            self.stop_at_end();
        }
        devices
    }

    fn stop_at_end(&mut self) {
        self.playing = false;
        self.backend.stop();
        self.loaded = false;
        self.resume_ms = 0;
        self.cast_position_ms = 0;
        if self.cast.away() {
            if let Some(outlet) = self.outlet.as_mut() {
                outlet.stop();
            }
            let ended = self.cast.finish(None);
            self.volume = ended.volume;
            self.backend.set_volume(self.output_volume());
        }
    }

    /// Reads Cast notices and a fresh device list, if the worker has one.
    pub fn poll_cast(&mut self) -> Option<CastDevices> {
        let polled = self.outlet.as_mut().map(|outlet| outlet.poll())?;
        for notice in polled.notices {
            self.on_notice(notice);
        }
        polled.devices
    }

    pub fn note_cast_unavailable(&mut self) {
        self.error = Some(self.cast_unavailable_error());
    }

    fn cast_unavailable_error(&self) -> PlayError {
        match self.cast_port {
            Some(port) => PlayError::new(
                "unavailable",
                format!("Cast port {port} is unavailable"),
            ),
            None => PlayError::new("unavailable", "Set a Cast port in Settings"),
        }
    }

    pub fn cast_to(&mut self, device: CastDevice) -> Result<(), PlayError> {
        if self.outlet.is_none() {
            let error = self.cast_unavailable_error();
            self.error = Some(error.clone());
            return Err(error);
        }
        let Some(item) = self.queue.current().cloned() else {
            return Err(PlayError::new("not_found", "nothing to play"));
        };
        let position = self.current_position();
        let playing = self.playing;
        self.backend.stop();
        self.loaded = false;
        self.cast_position_ms = position;
        self.resume_ms = position;
        self.error = None;
        self.cast.begin(device.clone(), self.volume);
        let media = self.media_for(&item, position, playing);
        if let Some(outlet) = self.outlet.as_mut() {
            outlet.connect(&device, &media);
        }
        Ok(())
    }

    pub fn cast_home(&mut self) {
        if self.cast.away() {
            self.return_home(None);
        }
    }

    fn current_position(&self) -> u64 {
        if self.cast.away() {
            self.cast_position_ms
        } else if self.loaded {
            self.backend.position_ms()
        } else {
            self.resume_ms
        }
    }

    fn on_notice(&mut self, notice: CastNotice) {
        if !self.cast.away() {
            return;
        }
        match notice {
            CastNotice::Connected { volume } => {
                let adopted = self.cast.connected(volume);
                if adopted.push {
                    if let Some(outlet) = self.outlet.as_mut() {
                        outlet.set_volume(adopted.level);
                    }
                }
            }
            CastNotice::Status {
                position_ms,
                playing,
            } => {
                if self.cast.active() {
                    self.cast_position_ms = position_ms;
                    self.playing = playing;
                }
            }
            CastNotice::Finished => {
                if self.queue.next(true).is_some() {
                    let _ = self.start_cast(0);
                } else {
                    self.stop_at_end();
                }
            }
            CastNotice::Rejected => self.return_home(Some(SessionFault::Rejected)),
            CastNotice::Unreachable => self.return_home(Some(SessionFault::Unreachable)),
            CastNotice::Lost => self.return_home(Some(SessionFault::Lost)),
        }
    }

    fn return_home(&mut self, fault: Option<SessionFault>) {
        let position = self.cast_position_ms;
        let playing = self.playing;
        if let Some(outlet) = self.outlet.as_mut() {
            outlet.stop();
        }
        let ended = self.cast.finish(fault);
        self.volume = ended.volume;
        let cast_error = ended
            .fault
            .map(|fault| PlayError::new(fault.code(), fault.message()));
        if playing && self.queue.current().is_some() {
            match self.start_current(position, Direction::Forward, false) {
                Ok(()) => self.error = cast_error,
                Err(_) if cast_error.is_some() => self.error = cast_error,
                Err(_) => {}
            }
        } else {
            self.backend.stop();
            self.backend.set_volume(self.output_volume());
            self.loaded = false;
            self.playing = false;
            self.resume_ms = position;
            if cast_error.is_some() {
                self.error = cast_error;
            }
        }
    }

    fn start_cast(&mut self, start_ms: u64) -> Result<(), PlayError> {
        let Some(item) = self.queue.current().cloned() else {
            return Err(PlayError::new("not_found", "nothing to play"));
        };
        self.track_gain = if self.normalize {
            self.gain_for(&item.path)
        } else {
            1.0
        };
        self.cast.rotate_token();
        let media = self.media_for(&item, start_ms, true);
        if let Some(outlet) = self.outlet.as_mut() {
            outlet.load(&media);
        }
        self.playing = true;
        self.loaded = false;
        self.cast_position_ms = start_ms;
        self.resume_ms = start_ms;
        self.error = None;
        Ok(())
    }

    fn media_for(&self, item: &QueueItem, position_ms: u64, playing: bool) -> Media {
        let cover = self
            .art_dir
            .as_ref()
            .and_then(|dir| cast::cover_file(dir, &item.meta));
        Media {
            token: self.cast.token().to_string(),
            path: item.path.clone(),
            content_type: cast::content_type(&item.path).to_string(),
            position_ms,
            playing,
            title: json_text(&item.meta, "title"),
            artist: json_text(&item.meta, "artist"),
            album: json_text(&item.meta, "album"),
            cover,
            duration_ms: item.duration_ms,
        }
    }

    /// Starts the selected track. With `skip_missing`, unavailable files are
    /// skipped in `direction`; otherwise the first failure stops playback.
    fn start_current(
        &mut self,
        start_ms: u64,
        direction: Direction,
        skip_missing: bool,
    ) -> Result<(), PlayError> {
        if self.cast.away() {
            return self.start_cast(start_ms);
        }
        let mut start_ms = start_ms;
        let mut failure = None;
        for _ in 0..self.queue.len() {
            let Some(item) = self.queue.current() else {
                break;
            };
            let path = item.path.clone();
            self.track_gain = if self.normalize {
                self.gain_for(&path)
            } else {
                1.0
            };
            self.backend.set_volume(self.output_volume());
            match self.backend.play(&path, start_ms) {
                Ok(()) => {
                    self.loaded = true;
                    self.playing = true;
                    self.resume_ms = 0;
                    self.error = None;
                    return Ok(());
                }
                Err(error) if skip_missing && error.code == "file_unavailable" => {
                    tracing::warn!(%error, "skipping unavailable track");
                    failure = Some(error);
                    start_ms = 0;
                    let moved = match direction {
                        Direction::Forward => self.queue.next(false).is_some(),
                        Direction::Backward => {
                            let before = self.queue.current().map(|item| item.id);
                            self.queue.previous();
                            self.queue.current().map(|item| item.id) != before
                        }
                    };
                    if !moved {
                        break;
                    }
                }
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            }
        }

        let error = failure.unwrap_or_else(|| PlayError::new("not_found", "nothing to play"));
        self.backend.stop();
        self.loaded = false;
        self.playing = false;
        self.resume_ms = 0;
        self.error = Some(error.clone());
        Err(error)
    }
}

#[derive(Clone, Copy)]
enum Direction {
    Forward,
    Backward,
}

// ------------------------------------------------------------- persistence

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedPlayback {
    pub track_id: i64,
    pub position_ms: u64,
    /// "album", "artist", "library", "genre", or "search". Missing means album.
    #[serde(default)]
    pub scope: String,
    /// Search-result order. Empty unless `scope` is "search".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queue_ids: Vec<i64>,
}

/// Atomically writes the last track and position.
pub fn save_playback(path: &Path, saved: &SavedPlayback) -> std::io::Result<()> {
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, serde_json::to_vec(saved)?)?;
    fs::rename(temporary, path)
}

/// Missing or corrupt files simply mean "nothing to restore".
pub fn load_playback(path: &Path) -> Option<SavedPlayback> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// Empty clears the port. Otherwise the value must be a whole number from 1024 to 65535.
pub fn parse_cast_port(raw: &str) -> Result<Option<u16>, PlayError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let port: u16 = raw.parse().map_err(|_| {
        PlayError::new(
            "invalid_argument",
            "Cast port must be a whole number from 1024 to 65535",
        )
    })?;
    if port < 1024 {
        return Err(PlayError::new(
            "invalid_argument",
            "Cast port must be a whole number from 1024 to 65535",
        ));
    }
    Ok(Some(port))
}

/// Saved Cast port, when settings name one the daemon can bind.
pub fn saved_cast_port(path: &Path) -> Option<u16> {
    #[derive(Deserialize)]
    struct Saved {
        #[serde(default)]
        cast_port: Option<u16>,
    }
    let saved: Saved = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    saved.cast_port.filter(|port| *port >= 1024)
}

// ------------------------------------------------------------------ player

#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    PlayItems {
        items: Vec<QueueItem>,
        start: usize,
        scope: String,
    },
    Pause,
    Toggle,
    Next,
    Previous,
    Seek(u64),
    SetVolume(f32),
    SetShuffle(bool),
    SetRepeat(String),
    SetNormalize(bool),
    SetUpdateMetadata(bool),
    SetForceOverwriteTags(bool),
    SetCastPort(String),
    DropTrack {
        track_id: i64,
    },
    CastTo(CastDevice),
    CastHome,
    CastUnavailable,
}

pub struct Restore {
    pub items: Vec<QueueItem>,
    pub start: usize,
    pub position_ms: u64,
    pub scope: String,
}

enum Request {
    Cmd(Cmd, oneshot::Sender<Result<(), PlayError>>),
    ReplaceCast(
        Option<Box<dyn CastOutlet>>,
        oneshot::Sender<()>,
    ),
}

#[derive(Default)]
struct CastParts {
    outlet: Option<Box<dyn CastOutlet>>,
    art_dir: Option<PathBuf>,
    cast: Option<cast::Hub>,
}

/// Cheap, cloneable handle to the playback thread.
#[derive(Clone)]
pub struct Player {
    requests: mpsc::Sender<Request>,
    cast: std::sync::Arc<std::sync::Mutex<Option<cast::Hub>>>,
}

impl Player {
    /// Spawns the playback thread. `make_backend` runs on that thread because
    /// audio output handles are not `Send`. The thread exits once every
    /// `Player` handle is dropped.
    pub fn spawn<F>(
        make_backend: F,
        state: AppState,
        runtime: tokio::runtime::Handle,
        persist_path: Option<PathBuf>,
        restore: Option<Restore>,
    ) -> Self
    where
        F: FnOnce() -> Box<dyn Backend> + Send + 'static,
    {
        Self::spawn_with(
            make_backend,
            state,
            runtime,
            persist_path,
            restore,
            CastParts::default(),
        )
    }

    fn spawn_with<F>(
        make_backend: F,
        state: AppState,
        runtime: tokio::runtime::Handle,
        persist_path: Option<PathBuf>,
        restore: Option<Restore>,
        cast_parts: CastParts,
    ) -> Self
    where
        F: FnOnce() -> Box<dyn Backend> + Send + 'static,
    {
        let CastParts {
            outlet,
            art_dir,
            cast,
        } = cast_parts;
        let (requests, receiver) = mpsc::channel();
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x9E37_79B9, |elapsed| elapsed.as_nanos() as u64);
        let spawned = std::thread::Builder::new()
            .name("finalboss-player".into())
            .spawn(move || {
                let mut engine = Engine::new(make_backend(), seed);
                if let Some(outlet) = outlet {
                    engine.set_cast(outlet, art_dir);
                }
                if let Some(path) = &persist_path {
                    engine.load_settings(&path.with_file_name("settings.json"));
                }
                if let Some(restore) = restore {
                    engine.set_queue_scope(&restore.scope);
                    engine.restore(restore.items, restore.start, restore.position_ms);
                }
                let mut sync = Mirror::new(state, runtime, persist_path);
                sync.publish(&engine, true);
                loop {
                    match receiver.recv_timeout(TICK) {
                        Ok(Request::Cmd(cmd, reply)) => {
                            let devices = engine.poll_cast();
                            sync.publish_devices(devices);
                            let result = apply(&mut engine, cmd);
                            sync.publish(&engine, true);
                            let _ = reply.send(result);
                        }
                        Ok(Request::ReplaceCast(outlet, reply)) => {
                            engine.replace_cast_outlet(outlet);
                            sync.publish(&engine, true);
                            let _ = reply.send(());
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            let devices = engine.tick();
                            sync.publish_devices(devices);
                            sync.publish(&engine, false);
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
                engine.pause();
                sync.persist(&engine, true);
            });
        if let Err(error) = spawned {
            tracing::error!(%error, "could not start playback thread");
        }
        Self {
            requests,
            cast: std::sync::Arc::new(std::sync::Mutex::new(cast)),
        }
    }

    /// Spawns the real audio engine and, when the runtime is available, Cast.
    pub fn spawn_audio(
        state: AppState,
        runtime: tokio::runtime::Handle,
        persist_path: Option<PathBuf>,
        restore: Option<Restore>,
        art_dir: Option<PathBuf>,
    ) -> Self {
        let cast = persist_path
            .as_ref()
            .and_then(|path| saved_cast_port(&path.with_file_name("settings.json")))
            .and_then(cast::Hub::spawn);
        let outlet = cast
            .as_ref()
            .map(|hub| Box::new(hub.outlet()) as Box<dyn CastOutlet>);
        Self::spawn_with(
            || Box::new(RodioBackend::new()),
            state,
            runtime,
            persist_path,
            restore,
            CastParts {
                outlet,
                art_dir,
                cast,
            },
        )
    }

    pub fn cast_watch(&self, active: bool) {
        if let Ok(cast) = self.cast.lock() {
            if let Some(cast) = cast.as_ref() {
                cast.watch(active);
            }
        }
    }

    pub async fn report_cast_unavailable(&self) {
        let missing = self
            .cast
            .lock()
            .map(|cast| cast.is_none())
            .unwrap_or(true);
        if missing {
            let _ = self.send_timed(Cmd::CastUnavailable).await;
        }
    }

    pub fn cast_device(&self, id: &str) -> Option<CastDevice> {
        self.cast.lock().ok()?.as_ref()?.device(id)
    }

    /// Saves the Cast port and rebinds the file server immediately.
    pub async fn set_cast_port(&self, port: String) -> Result<(), PlayError> {
        self.send_timed(Cmd::SetCastPort(port.clone())).await?;
        let next = parse_cast_port(&port)?;
        self.rebind_cast(next).await;
        if next.is_some()
            && self
                .cast
                .lock()
                .map(|cast| cast.is_none())
                .unwrap_or(true)
        {
            self.report_cast_unavailable().await;
        }
        Ok(())
    }

    async fn rebind_cast(&self, port: Option<u16>) {
        let current = self.cast.lock().ok().and_then(|cast| {
            cast.as_ref().map(|hub| hub.port())
        });
        if current == port {
            return;
        }
        if let Ok(mut cast) = self.cast.lock() {
            *cast = None;
        }
        let _ = self.replace_cast_outlet(None).await;
        let hub = port.and_then(cast::Hub::spawn);
        let outlet = hub
            .as_ref()
            .map(|hub| Box::new(hub.outlet()) as Box<dyn CastOutlet>);
        if let Ok(mut cast) = self.cast.lock() {
            *cast = hub;
        }
        let _ = self.replace_cast_outlet(outlet).await;
    }

    async fn replace_cast_outlet(&self, outlet: Option<Box<dyn CastOutlet>>) {
        let (reply, response) = oneshot::channel();
        if self
            .requests
            .send(Request::ReplaceCast(outlet, reply))
            .is_ok()
        {
            let _ = response.await;
        }
    }

    /// Like [`Player::send`], but gives up with `player_busy` when the playback
    /// thread does not answer within [`REPLY_TIMEOUT`]. The command stays queued
    /// and still runs if the thread recovers.
    pub async fn send_timed(&self, cmd: Cmd) -> Result<(), PlayError> {
        self.send_timeout(cmd, REPLY_TIMEOUT).await
    }

    pub async fn send_timeout(&self, cmd: Cmd, timeout: Duration) -> Result<(), PlayError> {
        match tokio::time::timeout(timeout, self.send(cmd)).await {
            Ok(result) => result,
            Err(_) => Err(PlayError::new(
                "player_busy",
                "the player did not respond in time (is the music share unreachable?)",
            )),
        }
    }

    pub async fn send(&self, cmd: Cmd) -> Result<(), PlayError> {
        let (reply, response) = oneshot::channel();
        self.requests
            .send(Request::Cmd(cmd, reply))
            .map_err(|_| PlayError::new("internal_error", "playback thread is not running"))?;
        response
            .await
            .map_err(|_| PlayError::new("internal_error", "playback thread stopped"))?
    }
}

fn json_text(meta: &Value, key: &str) -> String {
    meta.get(key)
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string()
}

fn apply(engine: &mut Engine, cmd: Cmd) -> Result<(), PlayError> {
    match cmd {
        Cmd::PlayItems {
            items,
            start,
            scope,
        } => {
            engine.set_queue_scope(&scope);
            engine.play_items(items, start)
        }
        Cmd::Pause => {
            engine.pause();
            Ok(())
        }
        Cmd::Toggle => engine.toggle(),
        Cmd::Next => engine.skip_next(),
        Cmd::Previous => engine.skip_previous(),
        Cmd::Seek(position_ms) => engine.seek(position_ms),
        Cmd::SetVolume(level) => engine.set_volume(level),
        Cmd::SetShuffle(enabled) => {
            engine.set_shuffle(enabled);
            Ok(())
        }
        Cmd::SetRepeat(mode) => engine.set_repeat(&mode),
        Cmd::SetNormalize(enabled) => {
            engine.set_normalize(enabled);
            Ok(())
        }
        Cmd::SetUpdateMetadata(enabled) => {
            engine.set_update_metadata(enabled);
            Ok(())
        }
        Cmd::SetForceOverwriteTags(enabled) => {
            engine.set_force_overwrite_tags(enabled);
            Ok(())
        }
        Cmd::SetCastPort(port) => engine.set_cast_port(&port),
        Cmd::DropTrack { track_id } => engine.drop_track(track_id),
        Cmd::CastTo(device) => engine.cast_to(device),
        Cmd::CastHome => {
            engine.cast_home();
            Ok(())
        }
        Cmd::CastUnavailable => {
            engine.note_cast_unavailable();
            Ok(())
        }
    }
}

/// Mirrors engine state into `AppState` and the on-disk playback file.
struct Mirror {
    state: AppState,
    runtime: tokio::runtime::Handle,
    persist_path: Option<PathBuf>,
    published: Option<PlaybackUpdate>,
    published_at: Instant,
    saved: Option<(i64, bool)>,
    saved_at: Instant,
}

impl Mirror {
    fn new(
        state: AppState,
        runtime: tokio::runtime::Handle,
        persist_path: Option<PathBuf>,
    ) -> Self {
        Self {
            state,
            runtime,
            persist_path,
            published: None,
            published_at: Instant::now(),
            saved: None,
            saved_at: Instant::now(),
        }
    }

    fn publish(&mut self, engine: &Engine, forced: bool) {
        let view = engine.view();
        let changed = self
            .published
            .as_ref()
            .is_none_or(|last| !last.same_except_position(&view));
        let position_due = view.playing && self.published_at.elapsed() >= PUBLISH_INTERVAL;
        if forced || changed || position_due {
            self.published = Some(view.clone());
            self.published_at = Instant::now();
            self.runtime.block_on(self.state.apply_playback(view));
        }
        self.persist(engine, false);
    }

    fn publish_devices(&self, devices: Option<CastDevices>) {
        let Some(devices) = devices else {
            return;
        };
        let list = devices
            .devices
            .into_iter()
            .map(|device| crate::protocol::CastDeviceInfo {
                id: device.id,
                name: device.name,
            })
            .collect();
        self.runtime
            .block_on(self.state.set_cast_devices(devices.looking, list));
    }

    /// Persists on track/play-state changes, then every few seconds.
    fn persist(&mut self, engine: &Engine, force: bool) {
        let (Some(path), Some(track_id)) = (&self.persist_path, engine.current_id()) else {
            return;
        };
        let playing = engine.view().playing;
        let transition = self.saved != Some((track_id, playing));
        if !(force || transition || self.saved_at.elapsed() >= PERSIST_INTERVAL) {
            return;
        }
        let saved = SavedPlayback {
            track_id,
            position_ms: engine.view().position_ms,
            scope: engine.queue_scope().to_string(),
            queue_ids: engine.queue_ids(),
        };
        if let Err(error) = save_playback(path, &saved) {
            tracing::warn!(%error, "could not persist playback position");
        }
        self.saved = Some((track_id, playing));
        self.saved_at = Instant::now();
    }
}
