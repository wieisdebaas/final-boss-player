//! Where a library track is allowed to live on disk.
//!
//! Delete and "show in folder" both go through [`locate`]. A path is usable
//! only when it sits inside one of the configured music folders. Symlinks are
//! followed by that check, so a link inside the library that points somewhere
//! else is refused. The delete itself reopens the path from the music folder
//! with `openat2` (`RESOLVE_BENEATH` and `RESOLVE_NO_SYMLINKS`) and unlinks
//! through that directory descriptor, so a symlink swapped in afterwards
//! cannot redirect the removal.

use std::ffi::{CString, OsStr, OsString};
use std::fs::File;
use std::io::{self, ErrorKind, Seek};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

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
///
/// `folders` are the configured music folders. Both paths are reopened beneath
/// one of those folders. A symlink that appears in the path after [`locate`]
/// makes this return an error and leaves the file in place.
pub fn delete_library_file(folders: &[String], stored: &Path, canonical: &Path) -> io::Result<()> {
    unlink_regular(folders, canonical)?;
    if stored != canonical {
        unlink_symlink_entry(folders, stored)?;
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

fn unlink_regular(folders: &[String], path: &Path) -> io::Result<()> {
    let opened = open_library_file(folders, path)?;
    let now = fstat_name(opened.parent.as_raw_fd(), &opened.leaf)?;
    if !same_regular_file(&opened, &now) {
        return Err(io::Error::new(
            ErrorKind::Other,
            "library file changed before it could be removed",
        ));
    }
    unlink_name(opened.parent.as_raw_fd(), &opened.leaf)
}

fn unlink_symlink_entry(folders: &[String], path: &Path) -> io::Result<()> {
    let (root, relative) = anchor(folders, path)?;
    let leaf = leaf_name(&relative)?;
    let parent = open_parent(root.as_raw_fd(), &relative)?;
    match fstat_name(parent.as_raw_fd(), &leaf) {
        Ok(stat) if file_type(stat.st_mode) == libc::S_IFLNK => {
            unlink_name(parent.as_raw_fd(), &leaf)
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

struct OpenedFile {
    parent: OwnedFd,
    file: File,
    leaf: OsString,
    dev: u64,
    ino: u64,
}

/// Copies `path` into a temporary file in its own directory, lets `mutate`
/// edit that copy, and renames the copy onto `path` only when `mutate`
/// returns `Ok(true)` and the directory entry is still the same regular file.
///
/// The copy and the rename both use the directory descriptor opened beneath a
/// configured music folder, so a symlink swapped into the path cannot redirect
/// the write.
pub fn replace_library_file<F>(folders: &[String], path: &Path, mutate: F) -> io::Result<bool>
where
    F: FnOnce(&mut File) -> io::Result<bool>,
{
    let mut opened = open_library_file(folders, path)?;
    let mode = fstat(opened.file.as_raw_fd())?.st_mode & 0o777;
    let temp_name = temporary_name();
    let temp_fd = create_exclusive(opened.parent.as_raw_fd(), &temp_name, mode)?;
    let mut temp = File::from(temp_fd);
    io::copy(&mut opened.file, &mut temp)?;
    temp.rewind()?;
    let changed = match mutate(&mut temp) {
        Ok(changed) => changed,
        Err(error) => {
            drop(temp);
            let _ = unlink_name(opened.parent.as_raw_fd(), &temp_name);
            return Err(error);
        }
    };
    drop(temp);
    if !changed {
        let _ = unlink_name(opened.parent.as_raw_fd(), &temp_name);
        return Ok(false);
    }
    let now = fstat_name(opened.parent.as_raw_fd(), &opened.leaf)?;
    if !same_regular_file(&opened, &now) {
        let _ = unlink_name(opened.parent.as_raw_fd(), &temp_name);
        return Err(io::Error::new(
            ErrorKind::Other,
            "library file changed before it could be replaced",
        ));
    }
    if let Err(error) = rename_over(opened.parent.as_raw_fd(), &temp_name, &opened.leaf) {
        let _ = unlink_name(opened.parent.as_raw_fd(), &temp_name);
        return Err(error);
    }
    Ok(true)
}

fn open_library_file(folders: &[String], path: &Path) -> io::Result<OpenedFile> {
    let (root, relative) = anchor(folders, path)?;
    let leaf = leaf_name(&relative)?;
    let parent = open_parent(root.as_raw_fd(), &relative)?;
    let file = open_beneath(
        parent.as_raw_fd(),
        Path::new(&leaf),
        libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
    )?;
    let stat = fstat(file.as_raw_fd())?;
    if file_type(stat.st_mode) != libc::S_IFREG {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "track path is not a file",
        ));
    }
    Ok(OpenedFile {
        parent,
        file: File::from(file),
        leaf,
        dev: stat.st_dev as u64,
        ino: stat.st_ino as u64,
    })
}

fn anchor(folders: &[String], path: &Path) -> io::Result<(OwnedFd, PathBuf)> {
    let path = normalize_lexical(path)
        .map_err(|message| io::Error::new(ErrorKind::InvalidInput, message))?;
    for folder in folders {
        let Ok(root) = std::fs::canonicalize(folder) else {
            continue;
        };
        let Ok(relative) = path.strip_prefix(&root) else {
            continue;
        };
        if relative.as_os_str().is_empty() {
            continue;
        }
        if relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
        {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "library path escapes its folder",
            ));
        }
        let root_fd = open_directory(&root)?;
        return Ok((root_fd, relative.to_path_buf()));
    }
    Err(io::Error::new(
        ErrorKind::PermissionDenied,
        "track is outside the music folders",
    ))
}

fn open_parent(root: RawFd, relative: &Path) -> io::Result<OwnedFd> {
    let parent = relative.parent().unwrap_or(Path::new(""));
    if parent.as_os_str().is_empty() {
        dup_fd(root)
    } else {
        open_beneath(
            root,
            parent,
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    }
}

fn leaf_name(relative: &Path) -> io::Result<OsString> {
    relative
        .file_name()
        .map(OsStr::to_os_string)
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "track path is not a file"))
}

fn open_directory(path: &Path) -> io::Result<OwnedFd> {
    let c_path = c_path(path)?;
    let fd = unsafe {
        libc::open(
            c_path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    owned_fd(fd.into())
}

fn open_beneath(dirfd: RawFd, path: &Path, flags: libc::c_int) -> io::Result<OwnedFd> {
    let c_path = c_path(path)?;
    let how = OpenHow {
        flags: flags as u64,
        mode: 0,
        resolve: libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS,
    };
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            dirfd,
            c_path.as_ptr(),
            &how as *const OpenHow,
            std::mem::size_of::<OpenHow>(),
        )
    };
    owned_fd(fd)
}

fn dup_fd(fd: RawFd) -> io::Result<OwnedFd> {
    owned_fd(unsafe { libc::dup(fd) }.into())
}

fn owned_fd(fd: libc::c_long) -> io::Result<OwnedFd> {
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedFd::from_raw_fd(fd as RawFd) })
    }
}

fn create_exclusive(dirfd: RawFd, name: &OsStr, mode: libc::mode_t) -> io::Result<OwnedFd> {
    let c_name = c_os(name)?;
    let how = OpenHow {
        flags: (libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC | libc::O_NOFOLLOW)
            as u64,
        mode: u64::from(mode),
        resolve: libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS,
    };
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            dirfd,
            c_name.as_ptr(),
            &how as *const OpenHow,
            std::mem::size_of::<OpenHow>(),
        )
    };
    owned_fd(fd)
}

fn rename_over(dirfd: RawFd, from: &OsStr, to: &OsStr) -> io::Result<()> {
    let from = c_os(from)?;
    let to = c_os(to)?;
    if unsafe { libc::renameat(dirfd, from.as_ptr(), dirfd, to.as_ptr()) } < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn temporary_name() -> OsString {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    OsString::from(format!(".fb-{}-{n}.tmp", std::process::id()))
}

fn unlink_name(dirfd: RawFd, name: &OsStr) -> io::Result<()> {
    let c_name = c_os(name)?;
    if unsafe { libc::unlinkat(dirfd, c_name.as_ptr(), 0) } < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn fstat(fd: RawFd) -> io::Result<libc::stat> {
    let mut stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut stat) } < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(stat)
    }
}

fn fstat_name(dirfd: RawFd, name: &OsStr) -> io::Result<libc::stat> {
    let c_name = c_os(name)?;
    let mut stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstatat(dirfd, c_name.as_ptr(), &mut stat, libc::AT_SYMLINK_NOFOLLOW) } < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(stat)
    }
}

fn same_regular_file(opened: &OpenedFile, stat: &libc::stat) -> bool {
    file_type(stat.st_mode) == libc::S_IFREG
        && stat.st_dev as u64 == opened.dev
        && stat.st_ino as u64 == opened.ino
}

fn file_type(mode: libc::mode_t) -> libc::mode_t {
    mode & libc::S_IFMT
}

fn c_path(path: &Path) -> io::Result<CString> {
    c_os(path.as_os_str())
}

fn c_os(value: &OsStr) -> io::Result<CString> {
    CString::new(value.as_bytes())
        .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "path contains an interior nul"))
}

#[repr(C)]
struct OpenHow {
    flags: u64,
    mode: u64,
    resolve: u64,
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
