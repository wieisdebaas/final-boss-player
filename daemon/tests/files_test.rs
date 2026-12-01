#[allow(dead_code)]
#[path = "../src/files.rs"]
mod files;

use std::os::unix::fs::symlink;
use std::path::Path;

use files::{delete_library_file, file_uri, locate, Located};
use tempfile::tempdir;

fn library_with_song(name: &str) -> (tempfile::TempDir, String, std::path::PathBuf) {
    let temp = tempdir().unwrap();
    let library = temp.path().join("music");
    std::fs::create_dir(&library).unwrap();
    let song = library.join(name);
    std::fs::write(&song, b"x").unwrap();
    let folders = vec![library.to_string_lossy().into_owned()];
    (temp, folders[0].clone(), song)
}

#[test]
fn accepts_a_file_inside_a_music_folder() {
    let (_temp, folder, song) = library_with_song("song.flac");
    match locate(&[folder], &song.to_string_lossy()).unwrap() {
        Located::Present(path) => assert_eq!(path, std::fs::canonicalize(&song).unwrap()),
        other => panic!("expected a present file, got {other:?}"),
    }
}

#[test]
fn rejects_a_file_outside_the_music_folders() {
    let temp = tempdir().unwrap();
    let library = temp.path().join("music");
    let outside = temp.path().join("secret.flac");
    std::fs::create_dir(&library).unwrap();
    std::fs::write(&outside, b"nope").unwrap();

    let error = locate(
        &[library.to_string_lossy().into_owned()],
        &outside.to_string_lossy(),
    )
    .unwrap_err();

    assert_eq!(error.code, "outside_library");
    assert!(outside.is_file());
}

#[test]
fn rejects_a_symlink_whose_target_leaves_the_library() {
    let temp = tempdir().unwrap();
    let library = temp.path().join("music");
    let outside = temp.path().join("secret.flac");
    std::fs::create_dir(&library).unwrap();
    std::fs::write(&outside, b"nope").unwrap();
    let link = library.join("linked.flac");
    symlink(&outside, &link).unwrap();

    let error = locate(
        &[library.to_string_lossy().into_owned()],
        &link.to_string_lossy(),
    )
    .unwrap_err();

    assert_eq!(error.code, "outside_library");
    assert!(outside.is_file());
}

#[test]
fn reports_a_missing_file_that_belongs_to_a_music_folder() {
    let temp = tempdir().unwrap();
    let library = temp.path().join("music");
    std::fs::create_dir(&library).unwrap();
    let song = library.join("gone.flac");

    match locate(
        &[library.to_string_lossy().into_owned()],
        song.to_str().unwrap(),
    )
    .unwrap()
    {
        Located::Missing(path) => assert_eq!(path, song),
        other => panic!("expected a missing file, got {other:?}"),
    }
}

#[test]
fn rejects_a_missing_path_that_escapes_with_dotdot() {
    let temp = tempdir().unwrap();
    let library = temp.path().join("music");
    std::fs::create_dir(&library).unwrap();
    let stored = format!("{}/../secret.flac", library.display());

    let error = locate(&[library.to_string_lossy().into_owned()], &stored).unwrap_err();

    assert_eq!(error.code, "outside_library");
}

#[test]
fn rejects_a_directory() {
    let temp = tempdir().unwrap();
    let library = temp.path().join("music");
    std::fs::create_dir_all(library.join("album")).unwrap();

    let error = locate(
        &[library.to_string_lossy().into_owned()],
        &library.join("album").to_string_lossy(),
    )
    .unwrap_err();

    assert_eq!(error.code, "not_a_file");
}

#[test]
fn file_uri_percent_encodes_spaces() {
    assert_eq!(
        file_uri(Path::new("/music/a b.flac")),
        "file:///music/a%20b.flac"
    );
}

#[test]
fn delete_after_ancestor_swap_leaves_the_outside_file() {
    let temp = tempdir().unwrap();
    let library = temp.path().join("music");
    let album = library.join("album");
    std::fs::create_dir_all(&album).unwrap();
    let song = album.join("song.flac");
    std::fs::write(&song, b"audio").unwrap();
    let outside = temp.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    let canary = outside.join("song.flac");
    std::fs::write(&canary, b"SECRET").unwrap();

    let folders = vec![library.to_string_lossy().into_owned()];
    let Located::Present(canonical) = locate(&folders, song.to_str().unwrap()).unwrap() else {
        panic!("expected the song to be inside the library");
    };

    let parked = library.join("album.real");
    std::fs::rename(&album, &parked).unwrap();
    symlink(&outside, &album).unwrap();

    let _ = delete_library_file(&folders, &song, &canonical);

    assert_eq!(
        std::fs::read(&canary).ok().as_deref(),
        Some(b"SECRET".as_slice()),
        "deletion followed a swapped ancestor out of the library"
    );
}

#[test]
fn delete_after_leaf_swap_leaves_the_outside_file() {
    let temp = tempdir().unwrap();
    let library = temp.path().join("music");
    std::fs::create_dir(&library).unwrap();
    let song = library.join("song.flac");
    std::fs::write(&song, b"audio").unwrap();
    let outside = temp.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    let canary = outside.join("secret.flac");
    std::fs::write(&canary, b"SECRET").unwrap();

    let folders = vec![library.to_string_lossy().into_owned()];
    let Located::Present(canonical) = locate(&folders, song.to_str().unwrap()).unwrap() else {
        panic!("expected the song to be inside the library");
    };
    std::fs::remove_file(&song).unwrap();
    symlink(&canary, &song).unwrap();

    let _ = delete_library_file(&folders, &song, &canonical);

    assert_eq!(
        std::fs::read(&canary).ok().as_deref(),
        Some(b"SECRET".as_slice()),
        "deletion followed a swapped leaf out of the library"
    );
}

#[test]
fn deletes_an_inside_symlink_and_the_file_it_points_at() {
    let temp = tempdir().unwrap();
    let library = temp.path().join("music");
    std::fs::create_dir(&library).unwrap();
    let target = library.join("real.flac");
    std::fs::write(&target, b"audio").unwrap();
    let link = library.join("alias.flac");
    symlink(&target, &link).unwrap();
    let canonical = std::fs::canonicalize(&link).unwrap();

    let folders = vec![library.to_string_lossy().into_owned()];
    delete_library_file(&folders, &link, &canonical).unwrap();

    assert!(!link.exists());
    assert!(!target.exists());
}
