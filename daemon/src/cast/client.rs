//! One Cast v2 connection. The device plays a URL this computer is serving.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_rustls::TlsConnector;

use super::session::CastDevice;
use super::wire::{self, CastMessage};
use super::CastNotice;

const NS_CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
const NS_HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
const NS_RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
const NS_MEDIA: &str = "urn:x-cast:com.google.cast.media";
const APP_ID: &str = "CC1AD845";
const SENDER: &str = "sender-0";
const RECEIVER: &str = "receiver-0";

pub struct Offer {
    pub content_url: String,
    pub cover_url: Option<String>,
    pub content_type: String,
    pub position_ms: u64,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
}

pub enum ClientCmd {
    Load(Offer),
    Pause,
    Resume,
    Seek(u64),
    Volume(f32),
}

struct Gate {
    generation: u64,
    current: Arc<AtomicU64>,
    notices: Arc<std::sync::Mutex<Vec<CastNotice>>>,
}

impl Gate {
    fn push(&self, notice: CastNotice) {
        if self.current.load(Ordering::SeqCst) != self.generation {
            return;
        }
        if let Ok(mut notices) = self.notices.lock() {
            notices.push(notice);
        }
    }
}

/// Talks to `device` until the command channel closes or the generation changes.
pub async fn run(
    device: CastDevice,
    offer: Offer,
    mut commands: mpsc::UnboundedReceiver<ClientCmd>,
    generation: u64,
    current: Arc<AtomicU64>,
    notices: Arc<std::sync::Mutex<Vec<CastNotice>>>,
) {
    let gate = Gate {
        generation,
        current,
        notices,
    };
    if gate.current.load(Ordering::SeqCst) != generation {
        return;
    }
    let result = session(&device, offer, &mut commands, &gate).await;
    if let Err(kind) = result {
        gate.push(kind);
    }
}

async fn session(
    device: &CastDevice,
    mut offer: Offer,
    commands: &mut mpsc::UnboundedReceiver<ClientCmd>,
    gate: &Gate,
) -> Result<(), CastNotice> {
    let tcp = tokio::time::timeout(
        Duration::from_secs(5),
        TcpStream::connect((device.host.as_str(), device.port)),
    )
    .await
    .map_err(|_| CastNotice::Unreachable)?
    .map_err(|_| CastNotice::Unreachable)?;
    let _ = tcp.set_nodelay(true);
    let name = rustls::pki_types::ServerName::try_from(device.host.as_str())
        .map_err(|_| CastNotice::Unreachable)?
        .to_owned();
    let connector = TlsConnector::from(Arc::new(client_config()));
    let tls = tokio::time::timeout(Duration::from_secs(5), connector.connect(name, tcp))
        .await
        .map_err(|_| CastNotice::Unreachable)?
        .map_err(|_| CastNotice::Unreachable)?;
    let (mut reader, mut writer) = tokio::io::split(tls);
    let (incoming_tx, mut incoming) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok(message) = read_frame(&mut reader).await {
            if incoming_tx.send(message).is_err() {
                break;
            }
        }
    });

    send(
        &mut writer,
        RECEIVER,
        NS_CONNECTION,
        &json!({"type": "CONNECT", "origin": {}, "userAgent": "Final Boss Player"}),
    )
    .await
    .map_err(|_| CastNotice::Unreachable)?;
    let mut request_id = 1u64;
    send(
        &mut writer,
        RECEIVER,
        NS_RECEIVER,
        &json!({"type": "LAUNCH", "appId": APP_ID, "requestId": request_id}),
    )
    .await
    .map_err(|_| CastNotice::Unreachable)?;
    request_id += 1;

    let mut transport_id = String::new();
    let mut session_id = String::new();
    let mut media_session: Option<i64> = None;
    let mut reported = false;
    let mut launched = false;
    let mut pending: Option<ClientCmd> = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    let mut ping = tokio::time::interval(Duration::from_secs(4));
    ping.tick().await;
    let mut media_poll = tokio::time::interval(Duration::from_secs(1));
    media_poll.tick().await;

    loop {
        if gate.current.load(Ordering::SeqCst) != gate.generation {
            let _ = stop_receiver(&mut writer, &session_id, &mut request_id).await;
            return Ok(());
        }
        tokio::select! {
            incoming_message = incoming.recv() => {
                let Some(message) = incoming_message else {
                    return Err(if launched { CastNotice::Lost } else { CastNotice::Unreachable });
                };
                if message.namespace == NS_HEARTBEAT && message.payload.contains("PING") {
                    send(&mut writer, message.source.as_str(), NS_HEARTBEAT, &json!({"type": "PONG"}))
                        .await
                        .map_err(|_| CastNotice::Lost)?;
                    continue;
                }
                let Ok(payload) = serde_json::from_str::<Value>(&message.payload) else {
                    continue;
                };
                let kind = payload.get("type").and_then(Value::as_str).unwrap_or("");
                if kind == "LAUNCH_ERROR" {
                    return Err(CastNotice::Unreachable);
                }
                if kind == "LOAD_FAILED" || kind == "ERROR" {
                    return Err(CastNotice::Rejected);
                }
                if message.namespace == NS_RECEIVER {
                    if let Some(volume) = receiver_volume(&payload) {
                        if !reported {
                            reported = true;
                            gate.push(CastNotice::Connected { volume });
                        }
                    }
                    if let Some((transport, session)) = receiver_app(&payload) {
                        if transport_id.is_empty() {
                            transport_id = transport;
                            session_id = session;
                            send(&mut writer, &transport_id, NS_CONNECTION, &json!({"type": "CONNECT", "origin": {}}))
                                .await
                                .map_err(|_| CastNotice::Unreachable)?;
                            send_load(&mut writer, &transport_id, &session_id, &offer, request_id)
                                .await
                                .map_err(|_| CastNotice::Unreachable)?;
                            request_id += 1;
                            send_status(&mut writer, &transport_id, request_id)
                                .await
                                .map_err(|_| CastNotice::Unreachable)?;
                            request_id += 1;
                            launched = true;
                        }
                    }
                }
                if message.namespace == NS_MEDIA {
                    if let Some(id) = payload.pointer("/status/0/mediaSessionId").and_then(Value::as_i64) {
                        media_session = Some(id);
                    }
                    match media_notice(&payload) {
                        Some(CastNotice::Rejected) => return Err(CastNotice::Rejected),
                        Some(notice) => gate.push(notice),
                        None => {}
                    }
                    if media_session.is_some() {
                        if let Some(command) = pending.take() {
                            apply_command(
                                &mut writer,
                                &mut offer,
                                &transport_id,
                                &session_id,
                                media_session,
                                &mut request_id,
                                command,
                            )
                            .await
                            .map_err(|_| CastNotice::Lost)?;
                        }
                    }
                }
            }
            command = commands.recv() => {
                let Some(command) = command else {
                    let _ = stop_receiver(&mut writer, &session_id, &mut request_id).await;
                    return Ok(());
                };
                let waits_for_media = matches!(command, ClientCmd::Pause | ClientCmd::Resume | ClientCmd::Seek(_));
                if waits_for_media && media_session.is_none() {
                    match &command {
                        ClientCmd::Pause => offer.playing = false,
                        ClientCmd::Resume => offer.playing = true,
                        ClientCmd::Seek(position_ms) => offer.position_ms = *position_ms,
                        _ => {}
                    }
                    pending = Some(command);
                    continue;
                }
                apply_command(
                    &mut writer,
                    &mut offer,
                    &transport_id,
                    &session_id,
                    media_session,
                    &mut request_id,
                    command,
                )
                .await
                .map_err(|_| if launched { CastNotice::Lost } else { CastNotice::Unreachable })?;
            }
            _ = ping.tick() => {
                send(&mut writer, RECEIVER, NS_HEARTBEAT, &json!({"type": "PING"}))
                    .await
                    .map_err(|_| if launched { CastNotice::Lost } else { CastNotice::Unreachable })?;
            }
            _ = media_poll.tick(), if launched && !transport_id.is_empty() => {
                send_status(&mut writer, &transport_id, request_id)
                    .await
                    .map_err(|_| CastNotice::Lost)?;
                request_id += 1;
            }
            _ = tokio::time::sleep_until(deadline), if !launched => {
                return Err(CastNotice::Unreachable);
            }
        }
    }
}

async fn stop_receiver(
    writer: &mut WriteHalf<tokio_rustls::client::TlsStream<TcpStream>>,
    session_id: &str,
    request_id: &mut u64,
) -> std::io::Result<()> {
    if session_id.is_empty() {
        return Ok(());
    }
    send(
        writer,
        RECEIVER,
        NS_RECEIVER,
        &json!({
            "type": "STOP",
            "requestId": *request_id,
            "sessionId": session_id
        }),
    )
    .await?;
    *request_id += 1;
    Ok(())
}

async fn apply_command(
    writer: &mut WriteHalf<tokio_rustls::client::TlsStream<TcpStream>>,
    offer: &mut Offer,
    transport_id: &str,
    session_id: &str,
    media_session: Option<i64>,
    request_id: &mut u64,
    command: ClientCmd,
) -> std::io::Result<()> {
    match command {
        ClientCmd::Load(next) => {
            *offer = next;
            if !transport_id.is_empty() {
                send_load(writer, transport_id, session_id, offer, *request_id).await?;
                *request_id += 1;
                send_status(writer, transport_id, *request_id).await?;
                *request_id += 1;
            }
        }
        ClientCmd::Volume(level) => {
            send(
                writer,
                RECEIVER,
                NS_RECEIVER,
                &json!({
                    "type": "SET_VOLUME",
                    "requestId": *request_id,
                    "volume": { "level": level, "muted": false }
                }),
            )
            .await?;
            *request_id += 1;
        }
        ClientCmd::Pause | ClientCmd::Resume | ClientCmd::Seek(_) => {
            let Some(media_session) = media_session else {
                if let ClientCmd::Pause = command {
                    offer.playing = false;
                }
                if let ClientCmd::Resume = command {
                    offer.playing = true;
                }
                return Ok(());
            };
            let body = match command {
                ClientCmd::Pause => json!({
                    "type": "PAUSE",
                    "requestId": *request_id,
                    "mediaSessionId": media_session
                }),
                ClientCmd::Resume => json!({
                    "type": "PLAY",
                    "requestId": *request_id,
                    "mediaSessionId": media_session
                }),
                ClientCmd::Seek(position_ms) => json!({
                    "type": "SEEK",
                    "requestId": *request_id,
                    "mediaSessionId": media_session,
                    "currentTime": position_ms as f64 / 1000.0
                }),
                ClientCmd::Load(_) | ClientCmd::Volume(_) => unreachable!(),
            };
            if transport_id.is_empty() {
                return Ok(());
            }
            send(writer, transport_id, NS_MEDIA, &body).await?;
            *request_id += 1;
        }
    }
    Ok(())
}

async fn send_status(
    writer: &mut WriteHalf<tokio_rustls::client::TlsStream<TcpStream>>,
    transport_id: &str,
    request_id: u64,
) -> std::io::Result<()> {
    send(
        writer,
        transport_id,
        NS_MEDIA,
        &json!({
            "type": "GET_STATUS",
            "requestId": request_id
        }),
    )
    .await
}

async fn send_load(
    writer: &mut WriteHalf<tokio_rustls::client::TlsStream<TcpStream>>,
    transport_id: &str,
    session_id: &str,
    offer: &Offer,
    request_id: u64,
) -> std::io::Result<()> {
    let mut metadata = json!({
        "metadataType": 3,
        "title": offer.title,
        "artist": offer.artist,
        "albumName": offer.album
    });
    if let Some(cover) = &offer.cover_url {
        metadata["images"] = json!([{ "url": cover }]);
    }
    send(
        writer,
        transport_id,
        NS_MEDIA,
        &json!({
            "type": "LOAD",
            "requestId": request_id,
            "sessionId": session_id,
            "autoplay": offer.playing,
            "currentTime": offer.position_ms as f64 / 1000.0,
            "media": {
                "contentId": offer.content_url,
                "contentType": offer.content_type,
                "streamType": "BUFFERED",
                "duration": offer.duration_ms as f64 / 1000.0,
                "metadata": metadata
            }
        }),
    )
    .await
}

fn receiver_volume(payload: &Value) -> Option<f32> {
    let volume = payload.pointer("/status/volume")?;
    if volume.get("muted").and_then(Value::as_bool) == Some(true) {
        return Some(0.0);
    }
    let level = volume.get("level").and_then(Value::as_f64)? as f32;
    Some(level.clamp(0.0, 1.0))
}

fn receiver_app(payload: &Value) -> Option<(String, String)> {
    let apps = payload.pointer("/status/applications")?.as_array()?;
    for app in apps {
        if app.get("appId").and_then(Value::as_str) == Some(APP_ID) {
            let transport = app.get("transportId").and_then(Value::as_str)?.to_string();
            let session = app.get("sessionId").and_then(Value::as_str)?.to_string();
            return Some((transport, session));
        }
    }
    None
}

fn media_notice(payload: &Value) -> Option<CastNotice> {
    if payload.get("type").and_then(Value::as_str) != Some("MEDIA_STATUS") {
        return None;
    }
    let status = payload.pointer("/status/0")?;
    let state = status
        .get("playerState")
        .and_then(Value::as_str)
        .unwrap_or("");
    let idle = status
        .get("idleReason")
        .and_then(Value::as_str)
        .unwrap_or("");
    let position_ms = (status
        .get("currentTime")
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
        * 1000.0)
        .max(0.0) as u64;
    match (state, idle) {
        ("IDLE", "FINISHED") => Some(CastNotice::Finished),
        ("IDLE", "ERROR") => Some(CastNotice::Rejected),
        ("IDLE", _) => None,
        ("PAUSED", _) => Some(CastNotice::Status {
            position_ms,
            playing: false,
        }),
        ("PLAYING" | "BUFFERING", _) => Some(CastNotice::Status {
            position_ms,
            playing: true,
        }),
        _ => None,
    }
}

async fn send(
    writer: &mut WriteHalf<tokio_rustls::client::TlsStream<TcpStream>>,
    destination: &str,
    namespace: &str,
    payload: &Value,
) -> std::io::Result<()> {
    let body = wire::encode(&CastMessage {
        source: SENDER.into(),
        destination: destination.into(),
        namespace: namespace.into(),
        payload: payload.to_string(),
    });
    let len = u32::try_from(body.len()).unwrap_or(u32::MAX).to_be_bytes();
    writer.write_all(&len).await?;
    writer.write_all(&body).await?;
    writer.flush().await?;
    Ok(())
}

async fn read_frame(
    reader: &mut ReadHalf<tokio_rustls::client::TlsStream<TcpStream>>,
) -> std::io::Result<CastMessage> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > 1_048_576 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "cast frame has an unexpected length",
        ));
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).await?;
    wire::decode(&body)
}

fn client_config() -> rustls::ClientConfig {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS12, &rustls::version::TLS13])
        .expect("tls versions are valid")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAny))
        .with_no_client_auth()
}

#[derive(Debug)]
struct AcceptAny;

impl rustls::client::danger::ServerCertVerifier for AcceptAny {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        vec![
            rustls::SignatureScheme::RSA_PKCS1_SHA1,
            rustls::SignatureScheme::ECDSA_SHA1_Legacy,
            rustls::SignatureScheme::RSA_PKCS1_SHA256,
            rustls::SignatureScheme::ECDSA_NISTP256_SHA256,
            rustls::SignatureScheme::RSA_PKCS1_SHA384,
            rustls::SignatureScheme::ECDSA_NISTP384_SHA384,
            rustls::SignatureScheme::RSA_PKCS1_SHA512,
            rustls::SignatureScheme::ECDSA_NISTP521_SHA512,
            rustls::SignatureScheme::RSA_PSS_SHA256,
            rustls::SignatureScheme::RSA_PSS_SHA384,
            rustls::SignatureScheme::RSA_PSS_SHA512,
            rustls::SignatureScheme::ED25519,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::sync::atomic::AtomicBool;
    use tokio::io::{AsyncRead, AsyncWrite};
    use tokio::net::TcpListener;
    use tokio_rustls::TlsAcceptor;

    const SESSION_ID: &str = "session-1";
    const TRANSPORT_ID: &str = "transport-1";

    #[tokio::test]
    async fn ending_the_session_stops_playback_on_the_device() {
        let device = FakeDevice::start().await;
        let (tx, rx) = mpsc::unbounded_channel();
        let generation = Arc::new(AtomicU64::new(1));
        let notices = Arc::new(std::sync::Mutex::new(Vec::new()));
        tokio::spawn(run(
            CastDevice {
                id: "fake".into(),
                name: "Fake".into(),
                host: "127.0.0.1".into(),
                port: device.port,
            },
            Offer {
                content_url: "http://127.0.0.1:9/m/tok".into(),
                cover_url: None,
                content_type: "audio/mpeg".into(),
                position_ms: 0,
                playing: true,
                title: "Song".into(),
                artist: "Artist".into(),
                album: "Album".into(),
                duration_ms: 1_000,
            },
            rx,
            1,
            Arc::clone(&generation),
            notices,
        ));

        device.wait_until_loaded().await;
        generation.fetch_add(1, Ordering::SeqCst);
        drop(tx);

        assert!(
            device.wait_until_stopped().await,
            "Cast device kept playing after the session ended"
        );
    }

    #[tokio::test]
    async fn playback_position_follows_the_cast_device() {
        let device = FakeDevice::start_reporting_only_when_asked().await;
        let (_tx, rx) = mpsc::unbounded_channel();
        let generation = Arc::new(AtomicU64::new(1));
        let notices = Arc::new(std::sync::Mutex::new(Vec::new()));
        tokio::spawn(run(
            CastDevice {
                id: "fake".into(),
                name: "Fake".into(),
                host: "127.0.0.1".into(),
                port: device.port,
            },
            Offer {
                content_url: "http://127.0.0.1:9/m/tok".into(),
                cover_url: None,
                content_type: "audio/mpeg".into(),
                position_ms: 0,
                playing: true,
                title: "Song".into(),
                artist: "Artist".into(),
                album: "Album".into(),
                duration_ms: 1_000,
            },
            rx,
            1,
            Arc::clone(&generation),
            Arc::clone(&notices),
        ));

        device.wait_until_loaded().await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            let seen = notices.lock().unwrap().clone();
            if seen.iter().any(|notice| {
                matches!(
                    notice,
                    CastNotice::Status {
                        position_ms: 12_500,
                        playing: true
                    }
                )
            }) {
                return;
            }
            if tokio::time::Instant::now() >= deadline {
                panic!("Cast playback position stayed unknown: {seen:?}");
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    struct FakeDevice {
        port: u16,
        loaded: Arc<AtomicBool>,
        stopped: Arc<AtomicBool>,
    }

    impl FakeDevice {
        async fn start() -> Self {
            Self::start_with(true).await
        }

        async fn start_reporting_only_when_asked() -> Self {
            Self::start_with(false).await
        }

        async fn start_with(report_on_load: bool) -> Self {
            let acceptor = TlsAcceptor::from(Arc::new(server_config()));
            let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let loaded = Arc::new(AtomicBool::new(false));
            let stopped = Arc::new(AtomicBool::new(false));
            let loaded_flag = Arc::clone(&loaded);
            let stopped_flag = Arc::clone(&stopped);
            tokio::spawn(async move {
                let (tcp, _) = listener.accept().await.unwrap();
                let tls = acceptor.accept(tcp).await.unwrap();
                let (mut reader, mut writer) = tokio::io::split(tls);
                loop {
                    let Ok(message) = read_any(&mut reader).await else {
                        break;
                    };
                    if message.namespace == NS_HEARTBEAT && message.payload.contains("PING") {
                        let _ = send_any(
                            &mut writer,
                            &message.source,
                            NS_HEARTBEAT,
                            &json!({"type": "PONG"}),
                        )
                        .await;
                        continue;
                    }
                    let Ok(payload) = serde_json::from_str::<Value>(&message.payload) else {
                        continue;
                    };
                    match payload.get("type").and_then(Value::as_str) {
                        Some("LAUNCH") => {
                            let _ = send_any(
                                &mut writer,
                                RECEIVER,
                                NS_RECEIVER,
                                &json!({
                                    "type": "RECEIVER_STATUS",
                                    "requestId": payload.get("requestId").cloned().unwrap_or(json!(1)),
                                    "status": {
                                        "volume": { "level": 0.4, "muted": false },
                                        "applications": [{
                                            "appId": APP_ID,
                                            "transportId": TRANSPORT_ID,
                                            "sessionId": SESSION_ID,
                                            "displayName": "Default Media Receiver"
                                        }]
                                    }
                                }),
                            )
                            .await;
                        }
                        Some("LOAD") => {
                            loaded_flag.store(true, Ordering::SeqCst);
                            if report_on_load {
                                let _ = send_any(
                                    &mut writer,
                                    TRANSPORT_ID,
                                    NS_MEDIA,
                                    &json!({
                                        "type": "MEDIA_STATUS",
                                        "requestId": payload.get("requestId").cloned().unwrap_or(json!(2)),
                                        "status": [{
                                            "mediaSessionId": 1,
                                            "playerState": "PLAYING",
                                            "currentTime": 0
                                        }]
                                    }),
                                )
                                .await;
                            } else {
                                let _ = send_any(
                                    &mut writer,
                                    TRANSPORT_ID,
                                    NS_MEDIA,
                                    &json!({
                                        "type": "MEDIA_STATUS",
                                        "requestId": payload.get("requestId").cloned().unwrap_or(json!(2)),
                                        "status": [{
                                            "mediaSessionId": 1,
                                            "playerState": "IDLE",
                                            "currentTime": 0
                                        }]
                                    }),
                                )
                                .await;
                            }
                        }
                        Some("GET_STATUS") => {
                            let _ = send_any(
                                &mut writer,
                                TRANSPORT_ID,
                                NS_MEDIA,
                                &json!({
                                    "type": "MEDIA_STATUS",
                                    "requestId": payload.get("requestId").cloned().unwrap_or(json!(3)),
                                    "status": [{
                                        "mediaSessionId": 1,
                                        "playerState": "PLAYING",
                                        "currentTime": 12.5
                                    }]
                                }),
                            )
                            .await;
                        }
                        Some("STOP") => {
                            stopped_flag.store(true, Ordering::SeqCst);
                        }
                        _ => {}
                    }
                }
            });
            Self {
                port,
                loaded,
                stopped,
            }
        }

        async fn wait_until_loaded(&self) {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
            while tokio::time::Instant::now() < deadline {
                if self.loaded.load(Ordering::SeqCst) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            panic!("Cast device never received LOAD");
        }

        async fn wait_until_stopped(&self) -> bool {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
            while tokio::time::Instant::now() < deadline {
                if self.stopped.load(Ordering::SeqCst) {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            self.stopped.load(Ordering::SeqCst)
        }
    }

    fn server_config() -> rustls::ServerConfig {
        let dir = tempfile::tempdir().unwrap();
        let cert = dir.path().join("cert.pem");
        let key = dir.path().join("key.pem");
        let status = Command::new("openssl")
            .args([
                "req",
                "-quiet",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-keyout",
                key.to_str().unwrap(),
                "-out",
                cert.to_str().unwrap(),
                "-days",
                "1",
                "-nodes",
                "-subj",
                "/CN=127.0.0.1",
            ])
            .status()
            .unwrap();
        assert!(
            status.success(),
            "openssl could not make a test certificate"
        );
        let cert_der = pem_body(&std::fs::read_to_string(&cert).unwrap());
        let key_der = pem_body(&std::fs::read_to_string(&key).unwrap());
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS12, &rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![rustls::pki_types::CertificateDer::from(cert_der)],
                rustls::pki_types::PrivateKeyDer::Pkcs8(key_der.into()),
            )
            .unwrap()
    }

    fn pem_body(pem: &str) -> Vec<u8> {
        let body: String = pem
            .lines()
            .filter(|line| !line.starts_with("-----"))
            .collect();
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, body).unwrap()
    }

    async fn send_any<W: AsyncWrite + Unpin>(
        writer: &mut W,
        destination: &str,
        namespace: &str,
        payload: &Value,
    ) -> std::io::Result<()> {
        let body = wire::encode(&CastMessage {
            source: RECEIVER.into(),
            destination: destination.into(),
            namespace: namespace.into(),
            payload: payload.to_string(),
        });
        let len = u32::try_from(body.len()).unwrap_or(u32::MAX).to_be_bytes();
        writer.write_all(&len).await?;
        writer.write_all(&body).await?;
        writer.flush().await
    }

    async fn read_any<R: AsyncRead + Unpin>(reader: &mut R) -> std::io::Result<CastMessage> {
        let mut len_buf = [0u8; 4];
        reader.read_exact(&mut len_buf).await?;
        let len = u32::from_be_bytes(len_buf) as usize;
        let mut body = vec![0u8; len];
        reader.read_exact(&mut body).await?;
        wire::decode(&body)
    }
}
