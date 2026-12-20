#[allow(dead_code)]
#[path = "../src/art.rs"]
mod art;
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
#[path = "../src/fingerprint.rs"]
mod fingerprint;
#[allow(dead_code)]
#[path = "../src/lookup.rs"]
mod lookup;
#[allow(dead_code)]
#[path = "../src/loudness.rs"]
mod loudness;
#[allow(dead_code)]
#[path = "../src/meta.rs"]
mod meta;
#[allow(dead_code)]
#[path = "../src/mpris.rs"]
mod mpris;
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
#[path = "../src/server.rs"]
mod server;
#[allow(dead_code)]
#[path = "../src/state.rs"]
mod state;

use player::Player;
use serde_json::{json, Value};
use tempfile::tempdir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

#[tokio::test]
async fn no_saved_cast_port_asks_for_settings() {
    let temp = tempdir().unwrap();
    let persist = temp.path().join("playback.json");
    let state = state::AppState::new();
    let player = Player::spawn_audio(
        state.clone(),
        tokio::runtime::Handle::current(),
        Some(persist),
        None,
        None,
    );

    player.cast_watch(true);
    player.report_cast_unavailable().await;

    let snapshot = state.snapshot().await;
    assert_eq!(
        snapshot.error_message.as_deref(),
        Some("Set a Cast port in Settings")
    );
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    port
}

#[tokio::test]
async fn a_saved_cast_port_starts_the_file_server() {
    let temp = tempdir().unwrap();
    let persist = temp.path().join("playback.json");
    let port = free_port();
    std::fs::write(
        temp.path().join("settings.json"),
        format!(r#"{{"cast_port":{port}}}"#),
    )
    .unwrap();
    let state = state::AppState::new();
    let _player = Player::spawn_audio(
        state.clone(),
        tokio::runtime::Handle::current(),
        Some(persist),
        None,
        None,
    );

    let connected = tokio::net::TcpStream::connect(("127.0.0.1", port)).await;
    assert!(connected.is_ok(), "Cast file server did not listen on {port}");
    assert_eq!(state.snapshot().await.cast_port, Some(port));
}

struct Client {
    lines: tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
    writer: tokio::net::unix::OwnedWriteHalf,
    next_id: u64,
}

impl Client {
    async fn call(&mut self, cmd: Value) -> Value {
        self.next_id += 1;
        let mut message = cmd;
        message["v"] = json!(1);
        message["id"] = json!(self.next_id);
        let mut line = serde_json::to_vec(&message).unwrap();
        line.push(b'\n');
        self.writer.write_all(&line).await.unwrap();
        loop {
            let value: Value =
                serde_json::from_str(&self.lines.next_line().await.unwrap().unwrap()).unwrap();
            if value["type"] == "response" && value["id"] == self.next_id {
                return value;
            }
        }
    }
}

#[tokio::test]
async fn saving_a_cast_port_over_the_socket_starts_listening() {
    let temp = tempdir().unwrap();
    let persist = temp.path().join("playback.json");
    let db_path = temp.path().join("library.sqlite");
    db::Db::open(&db_path).unwrap();
    let state = state::AppState::new();
    let player = Player::spawn_audio(
        state.clone(),
        tokio::runtime::Handle::current(),
        Some(persist),
        None,
        None,
    );
    let socket_path = temp.path().join("backend.sock");
    let listener = server::bind(&socket_path).unwrap();
    let task = tokio::spawn(server::serve_with_player(
        listener,
        state,
        db_path,
        player,
    ));

    let stream = UnixStream::connect(&socket_path).await.unwrap();
    let (reader, writer) = stream.into_split();
    let mut client = Client {
        lines: BufReader::new(reader).lines(),
        writer,
        next_id: 0,
    };

    let port = free_port();
    let watch = client
        .call(json!({ "cmd": "cast_watch", "active": true }))
        .await;
    assert_eq!(watch["ok"], true, "{watch}");
    let before = client.call(json!({ "cmd": "get_state" })).await;
    assert_eq!(
        before["result"]["error_message"],
        "Set a Cast port in Settings"
    );

    let saved = client
        .call(json!({ "cmd": "set_cast_port", "port": port.to_string() }))
        .await;
    assert_eq!(saved["ok"], true, "{saved}");

    let snapshot = client.call(json!({ "cmd": "get_state" })).await;
    assert_eq!(snapshot["result"]["cast_port"], port);
    assert!(snapshot["result"]["error_message"].is_null());

    let connected = tokio::net::TcpStream::connect(("127.0.0.1", port)).await;
    assert!(connected.is_ok(), "Cast file server did not listen on {port}");

    task.abort();
}

#[tokio::test]
async fn an_invalid_cast_port_is_refused_over_the_socket() {
    let temp = tempdir().unwrap();
    let persist = temp.path().join("playback.json");
    let db_path = temp.path().join("library.sqlite");
    db::Db::open(&db_path).unwrap();
    let state = state::AppState::new();
    let player = Player::spawn_audio(
        state.clone(),
        tokio::runtime::Handle::current(),
        Some(persist),
        None,
        None,
    );
    let socket_path = temp.path().join("backend.sock");
    let listener = server::bind(&socket_path).unwrap();
    let task = tokio::spawn(server::serve_with_player(
        listener,
        state,
        db_path,
        player,
    ));

    let stream = UnixStream::connect(&socket_path).await.unwrap();
    let (reader, writer) = stream.into_split();
    let mut client = Client {
        lines: BufReader::new(reader).lines(),
        writer,
        next_id: 0,
    };

    let refused = client
        .call(json!({ "cmd": "set_cast_port", "port": "abc" }))
        .await;
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(
        refused["error"]["message"],
        "Cast port must be a whole number from 1024 to 65535"
    );
    let snapshot = client.call(json!({ "cmd": "get_state" })).await;
    assert!(snapshot["result"]["cast_port"].is_null());

    task.abort();
}

#[tokio::test]
async fn clearing_the_cast_port_stops_the_file_server() {
    let temp = tempdir().unwrap();
    let persist = temp.path().join("playback.json");
    let db_path = temp.path().join("library.sqlite");
    db::Db::open(&db_path).unwrap();
    let state = state::AppState::new();
    let player = Player::spawn_audio(
        state.clone(),
        tokio::runtime::Handle::current(),
        Some(persist),
        None,
        None,
    );
    let socket_path = temp.path().join("backend.sock");
    let listener = server::bind(&socket_path).unwrap();
    let task = tokio::spawn(server::serve_with_player(
        listener,
        state,
        db_path,
        player,
    ));

    let stream = UnixStream::connect(&socket_path).await.unwrap();
    let (reader, writer) = stream.into_split();
    let mut client = Client {
        lines: BufReader::new(reader).lines(),
        writer,
        next_id: 0,
    };

    let port = free_port();
    let saved = client
        .call(json!({ "cmd": "set_cast_port", "port": port.to_string() }))
        .await;
    assert_eq!(saved["ok"], true, "{saved}");
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .is_ok());

    let cleared = client
        .call(json!({ "cmd": "set_cast_port", "port": "" }))
        .await;
    assert_eq!(cleared["ok"], true, "{cleared}");
    let snapshot = client.call(json!({ "cmd": "get_state" })).await;
    assert!(snapshot["result"]["cast_port"].is_null());

    let mut stopped = false;
    for _ in 0..50 {
        if tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_err()
        {
            stopped = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(stopped, "Cast file server kept listening on {port}");

    task.abort();
}

#[tokio::test]
async fn a_taken_cast_port_reports_unavailable() {
    let temp = tempdir().unwrap();
    let persist = temp.path().join("playback.json");
    let db_path = temp.path().join("library.sqlite");
    db::Db::open(&db_path).unwrap();
    let port = free_port();
    let _held = std::net::TcpListener::bind(("0.0.0.0", port)).unwrap();
    let state = state::AppState::new();
    let player = Player::spawn_audio(
        state.clone(),
        tokio::runtime::Handle::current(),
        Some(persist),
        None,
        None,
    );
    let socket_path = temp.path().join("backend.sock");
    let listener = server::bind(&socket_path).unwrap();
    let task = tokio::spawn(server::serve_with_player(
        listener,
        state,
        db_path,
        player,
    ));

    let stream = UnixStream::connect(&socket_path).await.unwrap();
    let (reader, writer) = stream.into_split();
    let mut client = Client {
        lines: BufReader::new(reader).lines(),
        writer,
        next_id: 0,
    };

    let saved = client
        .call(json!({ "cmd": "set_cast_port", "port": port.to_string() }))
        .await;
    assert_eq!(saved["ok"], true, "{saved}");
    let snapshot = client.call(json!({ "cmd": "get_state" })).await;
    assert_eq!(snapshot["result"]["cast_port"], port);
    assert_eq!(
        snapshot["result"]["error_message"],
        format!("Cast port {port} is unavailable")
    );

    task.abort();
}

#[tokio::test]
async fn changing_the_cast_port_rebinds_immediately() {
    let temp = tempdir().unwrap();
    let persist = temp.path().join("playback.json");
    let db_path = temp.path().join("library.sqlite");
    db::Db::open(&db_path).unwrap();
    let state = state::AppState::new();
    let player = Player::spawn_audio(
        state.clone(),
        tokio::runtime::Handle::current(),
        Some(persist),
        None,
        None,
    );
    let socket_path = temp.path().join("backend.sock");
    let listener = server::bind(&socket_path).unwrap();
    let task = tokio::spawn(server::serve_with_player(
        listener,
        state,
        db_path,
        player,
    ));

    let stream = UnixStream::connect(&socket_path).await.unwrap();
    let (reader, writer) = stream.into_split();
    let mut client = Client {
        lines: BufReader::new(reader).lines(),
        writer,
        next_id: 0,
    };

    let first = free_port();
    let second = free_port();
    let saved = client
        .call(json!({ "cmd": "set_cast_port", "port": first.to_string() }))
        .await;
    assert_eq!(saved["ok"], true, "{saved}");
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", first))
        .await
        .is_ok());

    let changed = client
        .call(json!({ "cmd": "set_cast_port", "port": second.to_string() }))
        .await;
    assert_eq!(changed["ok"], true, "{changed}");
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", second))
        .await
        .is_ok());

    let mut released = false;
    for _ in 0..50 {
        if tokio::net::TcpStream::connect(("127.0.0.1", first))
            .await
            .is_err()
        {
            released = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(released, "Cast file server kept listening on {first}");

    task.abort();
}
