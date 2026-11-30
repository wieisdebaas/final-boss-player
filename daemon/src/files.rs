//! Where a library track is allowed to live on disk.
//!
//! Delete and "show in folder" both go through [`locate`]. A path is usable
//! only when it sits inside one of the configured music folders. Symlinks are
//! followed, so a link inside the library that points somewhere else is refused.

use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Located {
    /// Canonical regular file inside a music folder.
    Present(PathBuf),
    /// The stored path is inside a music folder, and the file is already gone.
    Missing(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocateError {
    pub code: &'static str,
    pub message: String,
}

impl LocateError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// `folders` are the music folders from the library. `stored` is the path
/// recorded for the track.
pub fn locate(folders: &[String], stored: &str) -> Result<Located, LocateError> {
    let stored_path = Path::new(stored);
    if !stored_path.is_absolute() {
        return Err(LocateError::new(
            "outside_library",
            "track is outside the music folders",
        ));
    }
    let roots = library_roots(folders);
    if stored_path.exists() {
        let canonical = std::fs::canonicalize(stored_path)
            .map_err(|error| LocateError::new("file_error", error.to_string()))?;
        if !canonical.is_file() {
            return Err(LocateError::new("not_a_file", "track path is not a file"));
        }
        if !roots.iter().any(|root| inside(root, &canonical)) {
            return Err(LocateError::new(
                "outside_library",
                "track is outside the music folders",
            ));
        }
        return Ok(Located::Present(canonical));
    }

    let normalized = normalize_lexical(stored_path)
        .map_err(|message| LocateError::new("outside_library", message))?;
    if !roots.iter().any(|root| inside(root, &normalized)) {
        return Err(LocateError::new(
            "outside_library",
            "track is outside the music folders",
        ));
    }
    Ok(Located::Missing(normalized))
}

/// Removes the audio file. When `stored` is a symlink to `canonical` and both
/// are inside the library, the link is removed too.
pub fn delete_library_file(stored: &Path, canonical: &Path) -> std::io::Result<()> {
    std::fs::remove_file(canonical)?;
    if stored != canonical {
        if let Ok(metadata) = std::fs::symlink_metadata(stored) {
            if metadata.file_type().is_symlink() {
                let _ = std::fs::remove_file(stored);
            }
        }
    }
    Ok(())
}

/// `file://` URI for a file manager. Spaces and other reserved bytes are escaped.
pub fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for component in path.components() {
        if let Component::Normal(part) = component {
            uri.push('/');
            #[cfg(unix)]
            {
                use std::os::unix::ffi::OsStrExt;
                for &byte in part.as_bytes() {
                    push_percent(&mut uri, byte);
                }
            }
            #[cfg(not(unix))]
            {
                for byte in part.to_string_lossy().bytes() {
                    push_percent(&mut uri, byte);
                }
            }
        }
    }
    uri
}

/// Asks the file manager to select `path` when it is a file. Falls back to
/// opening the parent folder. A directory is opened directly.
pub async fn reveal(path: &Path, file: bool) -> Result<(), String> {
    if file && show_items(path).await.is_ok() {
        return Ok(());
    }
    let folder = if file {
        path.parent()
            .filter(|parent| parent.is_dir())
            .unwrap_or(path)
    } else if path.is_dir() {
        path
    } else {
        path.parent()
            .filter(|parent| parent.is_dir())
            .unwrap_or(path)
    };
    std::process::Command::new("xdg-open")
        .arg(folder)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("could not open the folder: {error}"))
}

fn library_roots(folders: &[String]) -> Vec<PathBuf> {
    folders
        .iter()
        .filter_map(|folder| std::fs::canonicalize(folder).ok())
        .collect()
}

fn inside(root: &Path, path: &Path) -> bool {
    path.starts_with(root) && path != root
}

fn normalize_lexical(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err("track is outside the music folders".into());
    }
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::RootDir => out.push("/"),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return Err("track is outside the music folders".into());
                }
            }
            Component::Normal(part) => out.push(part),
            Component::Prefix(_) => {
                return Err("track is outside the music folders".into());
            }
        }
    }
    Ok(out)
}

fn push_percent(uri: &mut String, byte: u8) {
    match byte {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
            uri.push(byte as char);
        }
        _ => uri.push_str(&format!("%{byte:02X}")),
    }
}

async fn show_items(path: &Path) -> Result<(), ()> {
    let uri = file_uri(path);
    let connection = match tokio::time::timeout(
        std::time::Duration::from_secs(2),
        zbus::Connection::session(),
    )
    .await
    {
        Ok(Ok(connection)) => connection,
        _ => return Err(()),
    };
    let proxy = zbus::Proxy::new(
        &connection,
        "org.freedesktop.FileManager1",
        "/org/freedesktop/FileManager1",
        "org.freedesktop.FileManager1",
    )
    .await
    .map_err(|_| ())?;
    let uris = vec![uri.as_str()];
    proxy
        .call_method("ShowItems", &(uris, ""))
        .await
        .map(|_| ())
        .map_err(|_| ())
}
