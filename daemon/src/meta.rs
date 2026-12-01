use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result};
use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::{Accessor, ItemKey};
use lofty::probe::{read_from, read_from_path};
use lofty::tag::Tag;

/// What to write into an audio file's tags.
pub struct TagWrite<'a> {
    pub genre: Option<&'a str>,
    pub cover_jpeg: Option<&'a [u8]>,
    pub force: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagWriteOutcome {
    Written,
    Unchanged,
}

/// Writes genre and/or cover art into `path` when it is a regular file beneath
/// one of `folders`. The new bytes are written to a temporary file in that
/// directory and renamed into place, so a symlink cannot redirect the write.
///
/// Empty-only unless `force` is set. Skips saving when nothing would change.
pub fn write_tags(
    folders: &[String],
    path: &Path,
    write: &TagWrite<'_>,
) -> Result<TagWriteOutcome> {
    let replaced = crate::files::replace_library_file(folders, path, |file| {
        apply_tags(file, write)
            .map(|outcome| outcome == TagWriteOutcome::Written)
            .map_err(|error| std::io::Error::new(ErrorKind::Other, error.to_string()))
    })
    .with_context(|| format!("could not write audio metadata to {}", path.display()))?;
    Ok(if replaced {
        TagWriteOutcome::Written
    } else {
        TagWriteOutcome::Unchanged
    })
}

fn apply_tags(file: &mut File, write: &TagWrite<'_>) -> Result<TagWriteOutcome> {
    let mut tagged = read_from(file).context("could not read audio metadata")?;

    let has_primary = tagged.primary_tag().is_some();
    let has_any = has_primary || tagged.first_tag().is_some();
    if !has_any {
        let tag_type = tagged.primary_tag_type();
        tagged.insert_tag(Tag::new(tag_type));
    }

    let mut dirty = false;
    {
        let tag = if has_primary || !has_any {
            tagged
                .primary_tag_mut()
                .context("audio file has no writable tag")?
        } else {
            tagged
                .first_tag_mut()
                .context("audio file has no writable tag")?
        };

        if let Some(genre) = write.genre.map(str::trim).filter(|g| !g.is_empty()) {
            let current = tag.genre().map(|value| value.into_owned());
            let empty = current
                .as_deref()
                .map(|value| value.trim().is_empty())
                .unwrap_or(true);
            let same = current
                .as_deref()
                .is_some_and(|value| value.eq_ignore_ascii_case(genre));
            if same {
                // nothing
            } else if empty || write.force {
                tag.set_genre(genre.to_owned());
                dirty = true;
            }
        }

        if let Some(bytes) = write.cover_jpeg.filter(|bytes| !bytes.is_empty()) {
            let has_art = !tag.pictures().is_empty();
            let same_cover = tag
                .pictures()
                .first()
                .is_some_and(|existing| existing.data() == bytes);
            if has_art && !write.force {
                // Keep existing embedded art.
            } else if same_cover {
                // Already the cover we want.
            } else {
                while !tag.pictures().is_empty() {
                    tag.remove_picture(0);
                }
                tag.push_picture(
                    Picture::unchecked(bytes.to_vec())
                        .pic_type(PictureType::CoverFront)
                        .mime_type(MimeType::Jpeg)
                        .build(),
                );
                dirty = true;
            }
        }
    }

    if !dirty {
        return Ok(TagWriteOutcome::Unchanged);
    }

    tagged
        .save_to(file, WriteOptions::default())
        .context("could not write audio metadata")?;
    Ok(TagWriteOutcome::Written)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackMeta {
    pub title: String,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
    pub year: Option<i64>,
    pub genre: Option<String>,
    pub duration_ms: i64,
    pub has_art: bool,
}

pub fn read(path: &Path) -> Result<TrackMeta> {
    let tagged = read_from_path(path)
        .with_context(|| format!("could not read audio metadata from {}", path.display()))?;
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag());
    let fallback_title = path
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("Unknown")
        .to_owned();
    let title = tag
        .and_then(Accessor::title)
        .map(|value| value.into_owned())
        .unwrap_or(fallback_title);
    let artist = tag
        .and_then(Accessor::artist)
        .map(|value| value.into_owned());
    let (title, artist) = credit_featured_artists(title, artist);

    Ok(TrackMeta {
        title,
        artist,
        album_artist: tag
            .and_then(|tag| tag.get_string(ItemKey::AlbumArtist))
            .map(str::to_owned),
        album: tag
            .and_then(Accessor::album)
            .map(|value| value.into_owned()),
        track_no: tag.and_then(Accessor::track).map(i64::from),
        disc_no: tag.and_then(Accessor::disk).map(i64::from),
        year: tag
            .and_then(Accessor::date)
            .map(|timestamp| i64::from(timestamp.year)),
        genre: tag
            .and_then(Accessor::genre)
            .map(|value| value.into_owned()),
        duration_ms: i64::try_from(tagged.properties().duration().as_millis()).unwrap_or(i64::MAX),
        has_art: tag.is_some_and(|tag| !tag.pictures().is_empty()),
    })
}

/// Collapses `Artist/Guest` tags onto the first name.
///
/// `50 Cent/Nate Dogg` becomes artist `50 Cent` and the title gains
/// ` - featuring Nate Dogg`. Guests already named in the title are skipped
/// so an existing `(feat. …)` credit is not repeated.
pub fn credit_featured_artists(title: String, artist: Option<String>) -> (String, Option<String>) {
    let Some(raw) = artist else {
        return (title, None);
    };
    if !raw.contains('/') {
        return (title, Some(raw));
    }

    let parts: Vec<&str> = raw
        .split('/')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    let Some((primary, guests)) = parts.split_first() else {
        return (title, Some(raw));
    };
    if guests.is_empty() {
        return (title, Some((*primary).to_owned()));
    }

    let title_lower = title.to_lowercase();
    let missing: Vec<&str> = guests
        .iter()
        .copied()
        .filter(|guest| !title_lower.contains(&guest.to_lowercase()))
        .collect();
    if missing.is_empty() {
        return (title, Some((*primary).to_owned()));
    }

    (
        format!("{title} - featuring {}", join_names(&missing)),
        Some((*primary).to_owned()),
    )
}

fn join_names(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [first, second] => format!("{first} & {second}"),
        _ => {
            let last = names.len() - 1;
            let mut text = names[..last].join(", ");
            text.push_str(" & ");
            text.push_str(names[last]);
            text
        }
    }
}
