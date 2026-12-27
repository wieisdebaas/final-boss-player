#[allow(dead_code)]
#[path = "../src/cast/mod.rs"]
mod cast;
#[allow(dead_code)]
#[path = "../src/db.rs"]
mod db;
#[allow(dead_code)]
#[path = "../src/files.rs"]
mod files;
#[allow(dead_code)]
#[path = "../src/loudness.rs"]
mod loudness;
#[allow(dead_code)]
#[path = "../src/meta.rs"]
mod meta;
#[allow(dead_code)]
#[path = "../src/player.rs"]
mod player;
#[allow(dead_code)]
#[path = "../src/protocol.rs"]
mod protocol;
#[allow(dead_code)]
#[path = "../src/scan.rs"]
mod scan;
#[allow(dead_code)]
#[path = "../src/state.rs"]
mod state;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use player::{Backend, Engine, PlayError, Queue, QueueItem, Removal, Repeat};
use tempfile::tempdir;

fn item(id: i64, path: &str) -> QueueItem {
    QueueItem {
        id,
        path: PathBuf::from(path),
        duration_ms: 200_000,
        meta: serde_json::json!({ "id": id, "title": format!("track {id}") }),
    }
}

fn items(count: i64) -> Vec<QueueItem> {
    (1..=count)
        .map(|id| item(id, &format!("/t/{id}")))
        .collect()
}

fn current_id(queue: &Queue) -> i64 {
    queue.current().unwrap().id
}

// ---------------------------------------------------------------- queue

#[test]
fn queue_walks_forward_and_stops_at_the_end() {
    let mut queue = Queue::new(7);
    queue.set(items(3), 0);
    assert_eq!(current_id(&queue), 1);
    assert_eq!(queue.next(false).unwrap().id, 2);
    assert_eq!(queue.next(false).unwrap().id, 3);
    assert!(queue.next(false).is_none());
    // Reaching the end leaves the last track selected.
    assert_eq!(current_id(&queue), 3);
}

#[test]
fn queue_starts_at_the_requested_index_and_walks_back() {
    let mut queue = Queue::new(7);
    queue.set(items(4), 2);
    assert_eq!(current_id(&queue), 3);
    assert_eq!(queue.previous().unwrap().id, 2);
    assert_eq!(queue.previous().unwrap().id, 1);
    // At the start without repeat the first track stays selected.
    assert_eq!(queue.previous().unwrap().id, 1);
}

#[test]
fn queue_repeat_all_wraps_in_both_directions() {
    let mut queue = Queue::new(7);
    queue.set(items(3), 2);
    queue.set_repeat(Repeat::All);
    assert_eq!(queue.next(false).unwrap().id, 1);
    assert_eq!(queue.previous().unwrap().id, 3);
}

#[test]
fn queue_repeat_one_only_repeats_on_automatic_advance() {
    let mut queue = Queue::new(7);
    queue.set(items(3), 1);
    queue.set_repeat(Repeat::One);
    assert_eq!(queue.next(true).unwrap().id, 2);
    assert_eq!(queue.next(true).unwrap().id, 2);
    assert_eq!(queue.next(false).unwrap().id, 3);
}

#[test]
fn queue_shuffle_visits_every_track_once_starting_with_current() {
    let mut queue = Queue::new(42);
    queue.set(items(8), 3);
    queue.set_shuffle(true);
    assert_eq!(current_id(&queue), 4);

    let mut seen = vec![current_id(&queue)];
    while let Some(next) = queue.next(true) {
        seen.push(next.id);
    }
    assert_eq!(seen.len(), 8);
    let mut sorted = seen.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, (1..=8).collect::<Vec<_>>());
}

#[test]
fn queue_disabling_shuffle_continues_in_album_order_from_current() {
    let mut queue = Queue::new(42);
    queue.set(items(6), 0);
    queue.set_shuffle(true);
    let landed = queue.next(false).unwrap().id;
    queue.set_shuffle(false);
    assert_eq!(current_id(&queue), landed);
    if landed < 6 {
        assert_eq!(queue.next(false).unwrap().id, landed + 1);
    }
}

#[test]
fn queue_remove_keeps_a_different_current_track_and_advances_past_the_current_one() {
    let mut queue = Queue::new(1);
    assert!(queue.set(items(3), 0));

    let other = queue.remove_id(2).unwrap();
    assert_eq!(
        other,
        Removal {
            was_current: false,
            has_next: true
        }
    );
    assert_eq!(current_id(&queue), 1);

    let current = queue.remove_id(1).unwrap();
    assert_eq!(
        current,
        Removal {
            was_current: true,
            has_next: true
        }
    );
    assert_eq!(current_id(&queue), 3);
    assert_eq!(queue.source_ids(), vec![3]);
}

#[test]
fn queue_remove_of_the_last_track_selects_the_previous_one() {
    let mut queue = Queue::new(1);
    assert!(queue.set(items(2), 1));

    let removed = queue.remove_id(2).unwrap();

    assert_eq!(
        removed,
        Removal {
            was_current: true,
            has_next: false
        }
    );
    assert_eq!(current_id(&queue), 1);
}

#[test]
fn queue_remove_of_the_only_track_leaves_the_queue_empty() {
    let mut queue = Queue::new(1);
    assert!(queue.set(items(1), 0));

    let removed = queue.remove_id(1).unwrap();

    assert!(removed.was_current);
    assert!(!removed.has_next);
    assert!(queue.is_empty());
    assert!(queue.current().is_none());
}

#[test]
fn queue_remove_of_an_unknown_id_does_nothing() {
    let mut queue = Queue::new(1);
    assert!(queue.set(items(1), 0));

    assert!(queue.remove_id(9).is_none());
    assert_eq!(current_id(&queue), 1);
}

#[test]
fn queue_remove_keeps_the_current_track_while_shuffled() {
    let mut queue = Queue::new(42);
    assert!(queue.set(items(5), 2));
    queue.set_shuffle(true);
    assert_eq!(current_id(&queue), 3);

    let removed = queue.remove_id(1).unwrap();

    assert!(!removed.was_current);
    assert_eq!(current_id(&queue), 3);
    assert_eq!(queue.len(), 4);
    assert!(!queue.source_ids().contains(&1));
}

#[test]
fn queue_rejects_empty_or_out_of_range_start() {
    let mut queue = Queue::new(1);
    assert!(!queue.set(Vec::new(), 0));
    assert!(!queue.set(items(2), 2));
    assert!(queue.current().is_none());
    assert!(queue.next(false).is_none());
    assert!(queue.previous().is_none());
}

#[test]
fn repeat_modes_parse_and_print() {
    assert_eq!(Repeat::parse("off"), Some(Repeat::Off));
    assert_eq!(Repeat::parse("all"), Some(Repeat::All));
    assert_eq!(Repeat::parse("one"), Some(Repeat::One));
    assert_eq!(Repeat::parse("loop"), None);
    assert_eq!(Repeat::One.as_str(), "one");
}

// --------------------------------------------------------------- engine

#[derive(Default)]
struct Fake {
    played: Vec<(PathBuf, u64)>,
    paused: bool,
    volume: f32,
    position_ms: u64,
    finished: bool,
    stops: usize,
}

struct FakeBackend(Arc<Mutex<Fake>>);

impl Backend for FakeBackend {
    fn play(&mut self, path: &Path, start_ms: u64) -> Result<(), PlayError> {
        if !path.exists() {
            return Err(PlayError::new("file_unavailable", "missing"));
        }
        let mut fake = self.0.lock().unwrap();
        fake.played.push((path.to_path_buf(), start_ms));
        fake.paused = false;
        fake.finished = false;
        fake.position_ms = start_ms;
        Ok(())
    }
    fn pause(&mut self) {
        self.0.lock().unwrap().paused = true;
    }
    fn resume(&mut self) {
        self.0.lock().unwrap().paused = false;
    }
    fn stop(&mut self) {
        self.0.lock().unwrap().stops += 1;
    }
    fn seek(&mut self, position_ms: u64) -> Result<(), PlayError> {
        self.0.lock().unwrap().position_ms = position_ms;
        Ok(())
    }
    fn set_volume(&mut self, level: f32) {
        self.0.lock().unwrap().volume = level;
    }
    fn position_ms(&self) -> u64 {
        self.0.lock().unwrap().position_ms
    }
    fn finished(&self) -> bool {
        self.0.lock().unwrap().finished
    }
}

fn engine() -> (Engine, Arc<Mutex<Fake>>) {
    let fake = Arc::new(Mutex::new(Fake::default()));
    (Engine::new(Box::new(FakeBackend(fake.clone())), 9), fake)
}

fn files(dir: &Path, count: i64) -> Vec<QueueItem> {
    (1..=count)
        .map(|id| {
            let path = dir.join(format!("{id}.flac"));
            std::fs::write(&path, b"x").unwrap();
            QueueItem {
                id,
                path,
                duration_ms: 200_000,
                meta: serde_json::json!({ "id": id }),
            }
        })
        .collect()
}

fn played_ids(fake: &Arc<Mutex<Fake>>) -> Vec<String> {
    fake.lock()
        .unwrap()
        .played
        .iter()
        .map(|(path, _)| path.file_stem().unwrap().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn dropping_the_playing_track_starts_the_next_one() {
    let dir = tempdir().unwrap();
    let (mut engine, fake) = engine();
    engine.play_items(files(dir.path(), 3), 0).unwrap();

    engine.drop_track(1).unwrap();

    assert_eq!(engine.view().track.unwrap()["id"], 2);
    assert!(engine.view().playing);
    assert_eq!(played_ids(&fake), vec!["1", "2"]);
}

#[test]
fn dropping_a_later_track_leaves_playback_on_the_current_one() {
    let dir = tempdir().unwrap();
    let (mut engine, fake) = engine();
    engine.play_items(files(dir.path(), 3), 0).unwrap();

    engine.drop_track(3).unwrap();

    assert_eq!(engine.view().track.unwrap()["id"], 1);
    assert!(engine.view().playing);
    assert_eq!(played_ids(&fake), vec!["1"]);
}

#[test]
fn dropping_the_only_playing_track_stops() {
    let dir = tempdir().unwrap();
    let (mut engine, fake) = engine();
    engine.play_items(files(dir.path(), 1), 0).unwrap();

    engine.drop_track(1).unwrap();

    assert!(engine.view().track.is_none());
    assert!(!engine.view().playing);
    assert!(fake.lock().unwrap().stops >= 1);
}

#[test]
fn dropping_the_paused_current_track_selects_the_next_without_playing_it() {
    let dir = tempdir().unwrap();
    let (mut engine, fake) = engine();
    engine.play_items(files(dir.path(), 2), 0).unwrap();
    engine.pause();

    engine.drop_track(1).unwrap();

    assert_eq!(engine.view().track.unwrap()["id"], 2);
    assert!(!engine.view().playing);
    assert_eq!(played_ids(&fake), vec!["1"]);
}

#[test]
fn dropping_the_last_playing_track_stops_on_the_previous_one() {
    let dir = tempdir().unwrap();
    let (mut engine, fake) = engine();
    engine.play_items(files(dir.path(), 2), 1).unwrap();

    engine.drop_track(2).unwrap();

    assert_eq!(engine.view().track.unwrap()["id"], 1);
    assert!(!engine.view().playing);
    assert_eq!(played_ids(&fake), vec!["2"]);
}

#[test]
fn engine_plays_first_item_then_next_and_previous() {
    let dir = tempdir().unwrap();
    let (mut engine, fake) = engine();
    engine.play_items(files(dir.path(), 3), 0).unwrap();
    assert!(engine.view().playing);
    assert_eq!(engine.view().track.unwrap()["id"], 1);

    engine.skip_next().unwrap();
    assert_eq!(engine.view().track.unwrap()["id"], 2);
    engine.skip_previous().unwrap();
    assert_eq!(engine.view().track.unwrap()["id"], 1);
    assert_eq!(played_ids(&fake), vec!["1", "2", "1"]);
}

#[test]
fn engine_previous_after_a_few_seconds_restarts_current_track() {
    let dir = tempdir().unwrap();
    let (mut engine, fake) = engine();
    engine.play_items(files(dir.path(), 3), 1).unwrap();
    fake.lock().unwrap().position_ms = 10_000;
    engine.skip_previous().unwrap();
    assert_eq!(engine.view().track.unwrap()["id"], 2);
    assert_eq!(fake.lock().unwrap().position_ms, 0);
    assert_eq!(played_ids(&fake), vec!["2"]);
}

#[test]
fn engine_advances_automatically_and_stops_after_the_last_track() {
    let dir = tempdir().unwrap();
    let (mut engine, fake) = engine();
    engine.play_items(files(dir.path(), 2), 0).unwrap();

    fake.lock().unwrap().finished = true;
    engine.tick();
    assert_eq!(engine.view().track.unwrap()["id"], 2);
    assert!(engine.view().playing);

    fake.lock().unwrap().finished = true;
    engine.tick();
    let view = engine.view();
    assert!(!view.playing);
    assert_eq!(view.position_ms, 0);
    assert_eq!(view.track.unwrap()["id"], 2);
    assert!(view.error_code.is_none());
}

#[test]
fn engine_repeat_all_loops_back_to_the_first_track() {
    let dir = tempdir().unwrap();
    let (mut engine, fake) = engine();
    engine.set_repeat("all").unwrap();
    engine.play_items(files(dir.path(), 2), 1).unwrap();
    fake.lock().unwrap().finished = true;
    engine.tick();
    assert_eq!(engine.view().track.unwrap()["id"], 1);
    assert_eq!(engine.view().repeat, "all");
}

#[test]
fn engine_missing_file_reports_file_unavailable_and_stops() {
    let dir = tempdir().unwrap();
    let (mut engine, _fake) = engine();
    let mut queue = files(dir.path(), 2);
    std::fs::remove_file(&queue[0].path).unwrap();
    let error = engine
        .play_items(std::mem::take(&mut queue), 0)
        .unwrap_err();
    assert_eq!(error.code, "file_unavailable");
    let view = engine.view();
    assert!(!view.playing);
    assert_eq!(view.error_code.as_deref(), Some("file_unavailable"));
}

#[test]
fn engine_next_skips_missing_files() {
    let dir = tempdir().unwrap();
    let (mut engine, fake) = engine();
    let queue = files(dir.path(), 3);
    std::fs::remove_file(&queue[1].path).unwrap();
    engine.play_items(queue, 0).unwrap();
    engine.skip_next().unwrap();
    assert_eq!(engine.view().track.unwrap()["id"], 3);
    assert!(engine.view().error_code.is_none());
    assert_eq!(played_ids(&fake), vec!["1", "3"]);
}

#[test]
fn engine_next_with_nothing_playable_left_stops_with_error() {
    let dir = tempdir().unwrap();
    let (mut engine, _fake) = engine();
    let queue = files(dir.path(), 3);
    std::fs::remove_file(&queue[1].path).unwrap();
    std::fs::remove_file(&queue[2].path).unwrap();
    engine.play_items(queue, 0).unwrap();
    let error = engine.skip_next().unwrap_err();
    assert_eq!(error.code, "file_unavailable");
    assert!(!engine.view().playing);
    assert_eq!(
        engine.view().error_code.as_deref(),
        Some("file_unavailable")
    );
}

#[test]
fn same_volume_switch_is_reported_and_remembered() {
    let dir = tempdir().unwrap();
    let (mut engine, _) = engine();
    assert!(!engine.view().normalize);
    let path = dir.path().join("settings.json");
    engine.load_settings(&path);
    engine.set_normalize(true);
    assert!(engine.view().normalize);
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("true"));
    engine.set_normalize(false);
    assert!(!engine.view().normalize);
}

#[test]
fn saving_a_cast_port_is_remembered() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let (mut first, _) = engine();
    first.load_settings(&path);

    first.set_cast_port("18001").unwrap();

    assert_eq!(first.view().cast_port, Some(18001));
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("18001"));

    let (mut restored, _) = engine();
    restored.load_settings(&path);
    assert_eq!(restored.view().cast_port, Some(18001));
}

#[test]
fn an_invalid_cast_port_leaves_the_saved_port_alone() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let (mut engine, _) = engine();
    engine.load_settings(&path);
    engine.set_cast_port("18001").unwrap();

    let error = engine.set_cast_port("80").unwrap_err();

    assert_eq!(
        error.message,
        "Cast port must be a whole number from 1024 to 65535"
    );
    assert_eq!(engine.view().cast_port, Some(18001));
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("18001"));
    assert!(!saved.contains("\"cast_port\":80"));
}

#[test]
fn an_empty_cast_port_turns_cast_off() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let (mut engine, _) = engine();
    engine.load_settings(&path);
    engine.set_cast_port("18001").unwrap();

    engine.set_cast_port("").unwrap();

    assert_eq!(engine.view().cast_port, None);
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(!saved.contains("cast_port"));
}

#[test]
fn metadata_switch_is_remembered_with_the_volume_switch() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let (mut first, _) = engine();
    first.load_settings(&path);
    first.set_update_metadata(true);
    first.set_force_overwrite_tags(true);
    first.set_normalize(true);
    assert!(first.view().update_metadata);
    assert!(first.view().force_overwrite_tags);
    assert!(first.view().normalize);

    let (mut restored, _) = engine();
    restored.load_settings(&path);
    assert!(restored.view().update_metadata);
    assert!(restored.view().force_overwrite_tags);
    assert!(restored.view().normalize);
}

#[test]
fn force_overwrite_requires_metadata_update() {
    let (mut engine, _) = engine();
    engine.set_force_overwrite_tags(true);
    assert!(!engine.view().force_overwrite_tags);

    engine.set_update_metadata(true);
    engine.set_force_overwrite_tags(true);
    assert!(engine.view().force_overwrite_tags);

    engine.set_update_metadata(false);
    assert!(!engine.view().force_overwrite_tags);
}

#[test]
fn engine_pause_toggle_seek_and_volume() {
    let dir = tempdir().unwrap();
    let (mut engine, fake) = engine();
    engine.play_items(files(dir.path(), 1), 0).unwrap();

    fake.lock().unwrap().position_ms = 5_000;
    engine.pause();
    assert!(!engine.view().playing);
    assert!(fake.lock().unwrap().paused);
    assert_eq!(engine.view().position_ms, 5_000);

    engine.toggle().unwrap();
    assert!(engine.view().playing);
    assert!(!fake.lock().unwrap().paused);

    engine.seek(42_000).unwrap();
    assert_eq!(engine.view().position_ms, 42_000);

    engine.set_volume(3.0).unwrap();
    assert_eq!(engine.view().volume, 1.0);
    assert_eq!(fake.lock().unwrap().volume, 1.0);
    engine.set_volume(0.25).unwrap();
    assert_eq!(fake.lock().unwrap().volume, 0.25);
    assert!(engine.set_volume(f32::NAN).is_err());
    assert!(engine.set_repeat("sometimes").is_err());
}

#[test]
fn engine_restores_paused_track_and_resumes_from_saved_position() {
    let dir = tempdir().unwrap();
    let (mut engine, fake) = engine();
    engine.restore(files(dir.path(), 3), 1, 61_000);
    let view = engine.view();
    assert!(!view.playing);
    assert_eq!(view.position_ms, 61_000);
    assert_eq!(view.track.unwrap()["id"], 2);
    assert!(fake.lock().unwrap().played.is_empty());

    engine.toggle().unwrap();
    assert!(engine.view().playing);
    assert_eq!(fake.lock().unwrap().played[0].1, 61_000);
}

#[test]
fn playback_persistence_round_trips_and_ignores_garbage() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("playback.json");
    assert_eq!(player::load_playback(&path), None);

    let saved = player::SavedPlayback {
        track_id: 12,
        position_ms: 34_500,
        scope: String::new(),
        queue_ids: Vec::new(),
    };
    player::save_playback(&path, &saved).unwrap();
    assert_eq!(player::load_playback(&path), Some(saved));

    std::fs::write(&path, b"not json").unwrap();
    assert_eq!(player::load_playback(&path), None);
}

// ------------------------------------------------- stalled-mount timeouts

/// A backend whose `play` hangs until released, like `open` on a dead NFS mount.
struct HangingBackend(Arc<Mutex<std::sync::mpsc::Receiver<()>>>);

impl Backend for HangingBackend {
    fn play(&mut self, _path: &Path, _start_ms: u64) -> Result<(), PlayError> {
        let _ = self.0.lock().unwrap().recv();
        Ok(())
    }
    fn pause(&mut self) {}
    fn resume(&mut self) {}
    fn stop(&mut self) {}
    fn seek(&mut self, _position_ms: u64) -> Result<(), PlayError> {
        Ok(())
    }
    fn set_volume(&mut self, _level: f32) {}
    fn position_ms(&self) -> u64 {
        0
    }
    fn finished(&self) -> bool {
        false
    }
}

#[tokio::test]
async fn player_send_times_out_with_player_busy_when_the_thread_is_stuck() {
    let (release, blocked) = std::sync::mpsc::channel::<()>();
    let blocked = Arc::new(Mutex::new(blocked));
    let player = player::Player::spawn(
        move || Box::new(HangingBackend(blocked)),
        state::AppState::new(),
        tokio::runtime::Handle::current(),
        None,
        None,
    );

    let started = std::time::Instant::now();
    let error = player
        .send_timeout(
            player::Cmd::PlayItems {
                items: items(1),
                start: 0,
                scope: "album".into(),
            },
            std::time::Duration::from_millis(150),
        )
        .await
        .unwrap_err();

    assert_eq!(error.code, "player_busy");
    assert!(started.elapsed() < std::time::Duration::from_secs(3));

    // Once the mount "comes back" the player answers again.
    drop(release);
    player
        .send_timeout(player::Cmd::Pause, std::time::Duration::from_secs(3))
        .await
        .unwrap();
}

#[test]
fn rodio_open_of_a_stalled_file_maps_to_file_unavailable() {
    // Opening a FIFO with no writer blocks forever, like a hard-mounted dead share.
    let temp = tempdir().unwrap();
    let fifo = temp.path().join("stalled.flac");
    let c_path = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);

    let mut backend =
        player::RodioBackend::with_open_timeout(std::time::Duration::from_millis(150));
    let started = std::time::Instant::now();
    let error = backend.play(&fifo, 0).unwrap_err();

    assert_eq!(error.code, "file_unavailable");
    assert!(started.elapsed() < std::time::Duration::from_secs(3));

    // Release the stranded worker so the test process exits cleanly.
    let _kept = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&fifo)
        .unwrap();
}

struct CastLog {
    loads: Vec<String>,
    volumes: Vec<f32>,
    notices: std::collections::VecDeque<cast::CastNotice>,
}

struct FakeCast(Arc<Mutex<CastLog>>);

impl cast::CastOutlet for FakeCast {
    fn connect(&mut self, _device: &cast::CastDevice, media: &cast::Media) {
        self.0.lock().unwrap().loads.push(media.token.clone());
    }
    fn load(&mut self, media: &cast::Media) {
        self.0.lock().unwrap().loads.push(media.token.clone());
    }
    fn pause(&mut self) {}
    fn resume(&mut self) {}
    fn seek(&mut self, _position_ms: u64) {}
    fn set_volume(&mut self, level: f32) {
        self.0.lock().unwrap().volumes.push(level);
    }
    fn stop(&mut self) {}
    fn poll(&mut self) -> cast::CastPoll {
        let mut log = self.0.lock().unwrap();
        cast::CastPoll {
            notices: log.notices.drain(..).collect(),
            devices: None,
        }
    }
}

fn cast_engine() -> (Engine, Arc<Mutex<Fake>>, Arc<Mutex<CastLog>>) {
    let (mut engine, audio) = engine();
    let log = Arc::new(Mutex::new(CastLog {
        loads: Vec::new(),
        volumes: Vec::new(),
        notices: std::collections::VecDeque::new(),
    }));
    engine.set_cast(Box::new(FakeCast(log.clone())), None);
    (engine, audio, log)
}

fn sample_device() -> cast::CastDevice {
    cast::CastDevice {
        id: "living-room".into(),
        name: "Living room".into(),
        host: "10.0.0.8".into(),
        port: 8009,
    }
}

#[test]
fn casting_quiets_this_computer_and_restores_its_volume() {
    let dir = tempdir().unwrap();
    let (mut engine, audio, cast_log) = cast_engine();
    engine.set_volume(0.4).unwrap();
    engine.play_items(files(dir.path(), 1), 0).unwrap();
    audio.lock().unwrap().position_ms = 12_000;

    engine.cast_to(sample_device()).unwrap();

    assert!(audio.lock().unwrap().stops >= 1);
    assert_eq!(engine.view().cast_status, "connecting");
    assert!((engine.view().volume - 0.4).abs() < 0.001);
    assert!(engine.view().playing);

    cast_log
        .lock()
        .unwrap()
        .notices
        .push_back(cast::CastNotice::Connected { volume: 0.25 });
    engine.tick();
    assert_eq!(engine.view().cast_status, "active");
    assert!((engine.view().volume - 0.25).abs() < 0.001);

    engine.set_volume(0.7).unwrap();
    assert!((audio.lock().unwrap().volume - 0.4).abs() < 0.001);
    assert_eq!(cast_log.lock().unwrap().volumes.last().copied(), Some(0.7));

    engine.cast_home();

    assert_eq!(engine.view().cast_status, "off");
    assert!((engine.view().volume - 0.4).abs() < 0.001);
    assert!((audio.lock().unwrap().volume - 0.4).abs() < 0.001);
    assert!(engine.view().playing);
    assert_eq!(audio.lock().unwrap().played.last().unwrap().1, 12_000);
}

#[test]
fn a_lost_cast_device_resumes_here_and_shows_an_error() {
    let dir = tempdir().unwrap();
    let (mut engine, _, cast_log) = cast_engine();
    engine.play_items(files(dir.path(), 1), 0).unwrap();
    engine.cast_to(sample_device()).unwrap();
    cast_log
        .lock()
        .unwrap()
        .notices
        .push_back(cast::CastNotice::Connected { volume: 0.5 });
    engine.tick();
    cast_log
        .lock()
        .unwrap()
        .notices
        .push_back(cast::CastNotice::Lost);
    engine.tick();

    assert_eq!(engine.view().cast_status, "off");
    assert_eq!(
        engine.view().error_message.as_deref(),
        Some("The Cast device stopped responding")
    );
    assert!(engine.view().playing);
}

#[test]
fn the_queue_keeps_moving_on_the_cast_device_until_it_ends() {
    let dir = tempdir().unwrap();
    let (mut engine, audio, cast_log) = cast_engine();
    engine.play_items(files(dir.path(), 2), 0).unwrap();
    engine.cast_to(sample_device()).unwrap();
    let first = cast_log.lock().unwrap().loads[0].clone();
    cast_log
        .lock()
        .unwrap()
        .notices
        .push_back(cast::CastNotice::Connected { volume: 0.5 });
    engine.tick();
    cast_log
        .lock()
        .unwrap()
        .notices
        .push_back(cast::CastNotice::Finished);
    engine.tick();

    let second = cast_log.lock().unwrap().loads.last().unwrap().clone();
    assert_ne!(first, second);
    assert_eq!(engine.view().cast_status, "active");
    assert_eq!(engine.view().track.unwrap()["id"], 2);

    cast_log
        .lock()
        .unwrap()
        .notices
        .push_back(cast::CastNotice::Finished);
    engine.tick();

    assert_eq!(engine.view().cast_status, "off");
    assert!(!engine.view().playing);
    assert_eq!(played_ids(&audio), vec!["1".to_string()]);
}

#[test]
fn cast_without_a_saved_port_asks_for_settings_and_keeps_playing() {
    let dir = tempdir().unwrap();
    let (mut engine, fake) = engine();
    engine.play_items(files(dir.path(), 1), 0).unwrap();

    let error = engine.cast_to(sample_device()).unwrap_err();

    assert_eq!(error.message, "Set a Cast port in Settings");
    assert_eq!(
        engine.view().error_message.as_deref(),
        Some("Set a Cast port in Settings")
    );
    assert!(engine.view().playing);
    assert_eq!(engine.view().cast_status, "off");
    assert_eq!(fake.lock().unwrap().played.len(), 1);
}
