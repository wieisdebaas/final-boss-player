#[allow(dead_code)]
#[path = "../src/files.rs"]
mod files;
#[allow(dead_code)]
#[path = "../src/meta.rs"]
mod meta;

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use meta::{write_tags, TagWrite, TagWriteOutcome};
use tempfile::tempdir;

fn tiny_jpeg() -> Vec<u8> {
    // Minimal valid JPEG (1×1).
    vec![
        0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00,
        0x01, 0x00, 0x01, 0x00, 0x00, 0xff, 0xdb, 0x00, 0x43, 0x00, 0x08, 0x06, 0x06, 0x07, 0x06,
        0x05, 0x08, 0x07, 0x07, 0x07, 0x09, 0x09, 0x08, 0x0a, 0x0c, 0x14, 0x0d, 0x0c, 0x0b, 0x0b,
        0x0c, 0x19, 0x12, 0x13, 0x0f, 0x14, 0x1d, 0x1a, 0x1f, 0x1e, 0x1d, 0x1a, 0x1c, 0x1c, 0x20,
        0x24, 0x2e, 0x27, 0x20, 0x22, 0x2c, 0x23, 0x1c, 0x1c, 0x28, 0x37, 0x29, 0x2c, 0x30, 0x31,
        0x34, 0x34, 0x34, 0x1f, 0x27, 0x39, 0x3d, 0x38, 0x32, 0x3c, 0x2e, 0x33, 0x34, 0x32, 0xff,
        0xc0, 0x00, 0x0b, 0x08, 0x00, 0x01, 0x00, 0x01, 0x01, 0x01, 0x11, 0x00, 0xff, 0xc4, 0x00,
        0x14, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x03, 0xff, 0xc4, 0x00, 0x14, 0x10, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xda, 0x00, 0x08,
        0x01, 0x01, 0x00, 0x00, 0x3f, 0x00, 0x7f, 0xff, 0xd9,
    ]
}

fn write_in(root: &Path, path: &Path, write: &TagWrite<'_>) -> anyhow::Result<TagWriteOutcome> {
    let folders = vec![root.to_string_lossy().into_owned()];
    write_tags(&folders, path, write)
}

fn make_mp3(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=0.2",
            "-c:a",
            "libmp3lame",
            "-q:a",
            "9",
        ])
        .arg(&path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("ffmpeg must be installed for meta write tests");
    assert!(status.success(), "ffmpeg failed to create {name}");
    path
}

#[test]
fn write_after_leaf_swap_leaves_the_outside_file() {
    let temp = tempdir().unwrap();
    let library = temp.path().join("music");
    let outside = temp.path().join("outside");
    std::fs::create_dir(&library).unwrap();
    std::fs::create_dir(&outside).unwrap();
    let song = make_mp3(&library, "song.mp3");
    let canary = make_mp3(&outside, "secret.mp3");
    let before = std::fs::read(&canary).unwrap();
    std::fs::remove_file(&song).unwrap();
    symlink(&canary, &song).unwrap();

    let _ = write_in(
        &library,
        &song,
        &TagWrite {
            genre: Some("Jazz"),
            cover_jpeg: None,
            force: true,
        },
    );

    assert_eq!(
        std::fs::read(&canary).ok().as_deref(),
        Some(before.as_slice()),
        "tag write followed a swapped leaf out of the library"
    );
}

#[test]
fn write_after_ancestor_swap_leaves_the_outside_file() {
    let temp = tempdir().unwrap();
    let library = temp.path().join("music");
    let album = library.join("album");
    let outside = temp.path().join("outside");
    std::fs::create_dir_all(&album).unwrap();
    std::fs::create_dir(&outside).unwrap();
    let song = make_mp3(&album, "song.mp3");
    let canary = outside.join("song.mp3");
    std::fs::copy(&song, &canary).unwrap();
    let before = std::fs::read(&canary).unwrap();
    let parked = library.join("album.real");
    std::fs::rename(&album, &parked).unwrap();
    symlink(&outside, &album).unwrap();

    let _ = write_in(
        &library,
        &album.join("song.mp3"),
        &TagWrite {
            genre: Some("Jazz"),
            cover_jpeg: None,
            force: true,
        },
    );

    assert_eq!(
        std::fs::read(&canary).ok().as_deref(),
        Some(before.as_slice()),
        "tag write followed a swapped ancestor out of the library"
    );
}

#[test]
fn fills_empty_genre() {
    let dir = tempdir().unwrap();
    let path = make_mp3(dir.path(), "empty.mp3");
    assert!(meta::read(&path).unwrap().genre.is_none());

    let outcome = write_in(
        dir.path(),
        &path,
        &TagWrite {
            genre: Some("Jazz"),
            cover_jpeg: None,
            force: false,
        },
    )
    .unwrap();
    assert_eq!(outcome, TagWriteOutcome::Written);
    assert_eq!(meta::read(&path).unwrap().genre.as_deref(), Some("Jazz"));
}

#[test]
fn leaves_existing_genre_without_force() {
    let dir = tempdir().unwrap();
    let path = make_mp3(dir.path(), "tagged.mp3");
    write_in(
        dir.path(),
        &path,
        &TagWrite {
            genre: Some("Rock"),
            cover_jpeg: None,
            force: false,
        },
    )
    .unwrap();

    let outcome = write_in(
        dir.path(),
        &path,
        &TagWrite {
            genre: Some("Jazz"),
            cover_jpeg: None,
            force: false,
        },
    )
    .unwrap();
    assert_eq!(outcome, TagWriteOutcome::Unchanged);
    assert_eq!(meta::read(&path).unwrap().genre.as_deref(), Some("Rock"));
}

#[test]
fn force_overwrites_genre() {
    let dir = tempdir().unwrap();
    let path = make_mp3(dir.path(), "force.mp3");
    write_in(
        dir.path(),
        &path,
        &TagWrite {
            genre: Some("Rock"),
            cover_jpeg: None,
            force: false,
        },
    )
    .unwrap();

    let outcome = write_in(
        dir.path(),
        &path,
        &TagWrite {
            genre: Some("Jazz"),
            cover_jpeg: None,
            force: true,
        },
    )
    .unwrap();
    assert_eq!(outcome, TagWriteOutcome::Written);
    assert_eq!(meta::read(&path).unwrap().genre.as_deref(), Some("Jazz"));
}

#[test]
fn already_equal_genre_is_unchanged() {
    let dir = tempdir().unwrap();
    let path = make_mp3(dir.path(), "same.mp3");
    write_in(
        dir.path(),
        &path,
        &TagWrite {
            genre: Some("Jazz"),
            cover_jpeg: None,
            force: false,
        },
    )
    .unwrap();

    let outcome = write_in(
        dir.path(),
        &path,
        &TagWrite {
            genre: Some("Jazz"),
            cover_jpeg: None,
            force: true,
        },
    )
    .unwrap();
    assert_eq!(outcome, TagWriteOutcome::Unchanged);
}

#[test]
fn embeds_cover_when_missing() {
    let dir = tempdir().unwrap();
    let path = make_mp3(dir.path(), "art.mp3");
    assert!(!meta::read(&path).unwrap().has_art);

    let jpeg = tiny_jpeg();
    let outcome = write_in(
        dir.path(),
        &path,
        &TagWrite {
            genre: None,
            cover_jpeg: Some(&jpeg),
            force: false,
        },
    )
    .unwrap();
    assert_eq!(outcome, TagWriteOutcome::Written);
    assert!(meta::read(&path).unwrap().has_art);
}

#[test]
fn leaves_existing_cover_without_force() {
    let dir = tempdir().unwrap();
    let path = make_mp3(dir.path(), "has-art.mp3");
    let jpeg = tiny_jpeg();
    write_in(
        dir.path(),
        &path,
        &TagWrite {
            genre: None,
            cover_jpeg: Some(&jpeg),
            force: false,
        },
    )
    .unwrap();

    let other = vec![0xff, 0xd8, 0xff, 0xd9]; // different bytes; still "has art"
    let outcome = write_in(
        dir.path(),
        &path,
        &TagWrite {
            genre: None,
            cover_jpeg: Some(&other),
            force: false,
        },
    )
    .unwrap();
    assert_eq!(outcome, TagWriteOutcome::Unchanged);
}
