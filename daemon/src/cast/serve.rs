//! Short-lived HTTP for the file and cover the Cast device is playing.
//! One token is valid at a time. A new track or the end of the session
//! replaces it, and the old link stops working.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::RwLock;
use tokio::task::AbortHandle;

#[derive(Debug, Clone)]
pub struct Grant {
    pub token: String,
    pub media_path: PathBuf,
    pub media_type: String,
    pub cover_path: Option<PathBuf>,
}

struct Listener {
    task: AbortHandle,
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Clone)]
pub struct MediaServer {
    grant: Arc<RwLock<Option<Grant>>>,
    port: u16,
    _listener: Arc<Listener>,
}

impl MediaServer {
    #[cfg(test)]
    pub async fn start() -> io::Result<Self> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, 0)).await?;
        Self::serve(listener)
    }

    pub(crate) fn serve(listener: TcpListener) -> io::Result<Self> {
        let port = listener.local_addr()?.port();
        let grant = Arc::new(RwLock::new(None));
        let shared = grant.clone();
        let task = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((socket, _)) => {
                        let shared = shared.clone();
                        tokio::spawn(async move {
                            if let Err(error) = handle(socket, shared).await {
                                tracing::debug!(%error, "cast media connection closed");
                            }
                        });
                    }
                    Err(error) => {
                        tracing::warn!(%error, "cast media listener failed");
                        break;
                    }
                }
            }
        })
        .abort_handle();
        Ok(Self {
            grant,
            port,
            _listener: Arc::new(Listener { task }),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub async fn grant(&self, grant: Grant) {
        *self.grant.write().await = Some(grant);
    }

    pub async fn revoke(&self) {
        *self.grant.write().await = None;
    }
}

async fn handle(mut socket: TcpStream, grant: Arc<RwLock<Option<Grant>>>) -> io::Result<()> {
    let header = read_header(&mut socket).await?;
    let Some(request) = parse_request(&header) else {
        return write_status(&mut socket, 400, "text/plain", b"bad request\n").await;
    };
    let Some(grant) = grant.read().await.clone() else {
        return write_status(&mut socket, 404, "text/plain", b"not found\n").await;
    };
    let (path, content_type) = match route(&request.path, &grant) {
        Some(found) => found,
        None => return write_status(&mut socket, 404, "text/plain", b"not found\n").await,
    };
    let file = match tokio::fs::File::open(&path).await {
        Ok(file) => file,
        Err(_) => return write_status(&mut socket, 404, "text/plain", b"not found\n").await,
    };
    let len = file.metadata().await?.len();
    let range = request.range.and_then(|spec| resolve_range(spec, len));
    if request.range.is_some() && range.is_none() {
        let body = format!("bytes */{len}");
        let head = format!(
            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: {body}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        socket.write_all(head.as_bytes()).await?;
        return Ok(());
    }
    let (status, start, count) = match range {
        Some((start, end)) => (206, start, end - start + 1),
        None => (200, 0, len),
    };
    let mut head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {content_type}\r\nAccept-Ranges: bytes\r\nContent-Length: {count}\r\nConnection: close\r\n",
        if status == 206 { "Partial Content" } else { "OK" }
    );
    if status == 206 {
        head.push_str(&format!(
            "Content-Range: bytes {start}-{}/{len}\r\n",
            start + count - 1
        ));
    }
    head.push_str("\r\n");
    socket.write_all(head.as_bytes()).await?;
    if request.method == "HEAD" || count == 0 {
        return Ok(());
    }
    let mut file = file;
    file.seek(std::io::SeekFrom::Start(start)).await?;
    let mut limited = file.take(count);
    tokio::io::copy(&mut limited, &mut socket).await?;
    Ok(())
}

fn route<'a>(path: &str, grant: &'a Grant) -> Option<(&'a Path, &'a str)> {
    let token = grant.token.as_str();
    if path == format!("/m/{token}") {
        return Some((grant.media_path.as_path(), grant.media_type.as_str()));
    }
    if path == format!("/c/{token}") {
        let cover = grant.cover_path.as_deref()?;
        return Some((cover, "image/jpeg"));
    }
    None
}

#[derive(Debug)]
struct Request {
    method: String,
    path: String,
    range: Option<RangeSpec>,
}

#[derive(Debug, Clone, Copy)]
struct RangeSpec {
    start: u64,
    end: Option<u64>,
}

fn parse_request(header: &str) -> Option<Request> {
    let mut lines = header.split("\r\n");
    let mut parts = lines.next()?.split_whitespace();
    let method = parts.next()?.to_string();
    if method != "GET" && method != "HEAD" {
        return None;
    }
    let path = parts.next()?.split('?').next()?.to_string();
    let mut range = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("range") {
            range = parse_range(value.trim());
        }
    }
    Some(Request {
        method,
        path,
        range,
    })
}

fn parse_range(value: &str) -> Option<RangeSpec> {
    let value = value.strip_prefix("bytes=")?;
    let (start, end) = value.split_once('-')?;
    let start = start.parse().ok()?;
    let end = if end.is_empty() {
        None
    } else {
        Some(end.parse().ok()?)
    };
    Some(RangeSpec { start, end })
}

/// `end` is inclusive. `None` when the range starts past the file.
fn resolve_range(spec: RangeSpec, len: u64) -> Option<(u64, u64)> {
    if len == 0 || spec.start >= len {
        return None;
    }
    let end = spec.end.unwrap_or(len - 1).min(len - 1);
    if end < spec.start {
        return None;
    }
    Some((spec.start, end))
}

async fn read_header(socket: &mut TcpStream) -> io::Result<String> {
    let mut received = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        let read = tokio::time::timeout(Duration::from_secs(5), socket.read(&mut buf))
            .await
            .map_err(|_| {
                io::Error::new(io::ErrorKind::TimedOut, "cast media header timed out")
            })??;
        if read == 0 {
            break;
        }
        received.extend_from_slice(&buf[..read]);
        if received.windows(4).any(|window| window == b"\r\n\r\n") || received.len() > 8192 {
            break;
        }
    }
    String::from_utf8(received).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

async fn write_status(
    socket: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> io::Result<()> {
    let reason = if status == 404 {
        "Not Found"
    } else {
        "Bad Request"
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    socket.write_all(head.as_bytes()).await?;
    socket.write_all(body).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_taken_cast_port_does_not_start_the_file_server() {
        let held = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = held.local_addr().unwrap().port();
        match TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, port)).await {
            Ok(listener) => match MediaServer::serve(listener) {
                Ok(_) => panic!("Cast file server started on a taken port"),
                Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::AddrInUse),
            },
            Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::AddrInUse),
        }
    }

    #[tokio::test]
    async fn the_current_token_serves_one_range_and_then_stops() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.flac");
        std::fs::write(&path, b"abcdefghijklmnopqrstuvwxyz").unwrap();
        let server = MediaServer::start().await.unwrap();
        server
            .grant(Grant {
                token: "abc".into(),
                media_path: path,
                media_type: "audio/flac".into(),
                cover_path: None,
            })
            .await;

        let body = fetch(
            server.port(),
            "GET /m/abc HTTP/1.1\r\nRange: bytes=0-3\r\n\r\n",
        )
        .await;
        assert!(body.starts_with("HTTP/1.1 206"));
        assert!(body.contains("Content-Range: bytes 0-3/26"));
        assert!(body.ends_with("abcd"));

        let missing = fetch(server.port(), "GET /m/nope HTTP/1.1\r\n\r\n").await;
        assert!(missing.starts_with("HTTP/1.1 404"));

        server.revoke().await;
        let revoked = fetch(server.port(), "GET /m/abc HTTP/1.1\r\n\r\n").await;
        assert!(revoked.starts_with("HTTP/1.1 404"));
    }

    async fn fetch(port: u16, request: &str) -> String {
        let mut socket = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        socket.write_all(request.as_bytes()).await.unwrap();
        let mut body = Vec::new();
        socket.read_to_end(&mut body).await.unwrap();
        String::from_utf8(body).unwrap()
    }
}
