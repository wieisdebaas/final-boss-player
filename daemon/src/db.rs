use std::collections::HashSet;
use std::path::Path;

use rusqlite::{ffi, params, params_from_iter, Connection, Result, TransactionBehavior};
use serde::Serialize;

mod genre_families {
    include!("genres.rs");
}

const SUPPORTED_SCHEMA_VERSION: i64 = 2;
const VERSION_ONE_SCHEMA: &str = "
    CREATE TABLE folders (
        id INTEGER PRIMARY KEY,
        path TEXT NOT NULL UNIQUE,
        last_scan_at INTEGER
    );
    CREATE TABLE artists (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE
    );
    CREATE TABLE albums (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        album_artist TEXT NOT NULL DEFAULT '',
        year INTEGER,
        UNIQUE(name, album_artist)
    );
    CREATE TABLE tracks (
        id INTEGER PRIMARY KEY,
        folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
        artist_id INTEGER REFERENCES artists(id),
        album_id INTEGER REFERENCES albums(id),
        path TEXT NOT NULL UNIQUE,
        size INTEGER NOT NULL,
        mtime INTEGER NOT NULL,
        title TEXT NOT NULL,
        artist TEXT,
        album_artist TEXT,
        album TEXT,
        track_no INTEGER,
        disc_no INTEGER,
        year INTEGER,
        genre TEXT,
        duration_ms INTEGER NOT NULL,
        has_art INTEGER NOT NULL DEFAULT 0,
        added_at INTEGER NOT NULL DEFAULT (unixepoch())
    );
    CREATE INDEX tracks_folder_id_idx ON tracks(folder_id);
    CREATE INDEX tracks_artist_id_idx ON tracks(artist_id);
    CREATE INDEX tracks_album_id_idx ON tracks(album_id);
    CREATE INDEX tracks_title_idx ON tracks(title);
    CREATE TABLE plays (
        id INTEGER PRIMARY KEY,
        track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        played_at INTEGER NOT NULL
    );
    CREATE INDEX plays_track_id_idx ON plays(track_id);
    PRAGMA user_version = 1;
";

const VERSION_TWO_SCHEMA: &str = "
    ALTER TABLE albums ADD COLUMN has_cover INTEGER NOT NULL DEFAULT 0;
    CREATE TABLE metadata_lookups (
        album_key TEXT PRIMARY KEY,
        status TEXT NOT NULL,
        release_mbid TEXT,
        genre TEXT,
        looked_up_at INTEGER NOT NULL
    );
    PRAGMA user_version = 2;
";

/// Stable identity for a metadata lookup: trimmed, lowercased artist and album.
pub fn album_key(artist: &str, album: &str) -> String {
    format!(
        "{}\u{0}{}",
        artist.trim().to_lowercase(),
        album.trim().to_lowercase()
    )
}

pub struct Db {
    connection: Connection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub id: i64,
    pub path: String,
    pub last_scan_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackInput {
    pub folder_id: i64,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Track {
    pub id: i64,
    pub folder_id: i64,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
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
    pub added_at: i64,
    pub album_id: Option<i64>,
    pub artist_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Album {
    pub id: i64,
    pub name: String,
    pub album_artist: Option<String>,
    pub year: Option<i64>,
    pub track_count: i64,
    pub has_art: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Artist {
    pub id: i64,
    pub name: String,
    pub album_count: i64,
    pub track_count: i64,
    pub has_art: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Genre {
    pub name: String,
    pub album_count: i64,
    pub track_count: i64,
    pub has_art: bool,
}

/// An album that still needs a genre, a cover, or both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumGap {
    pub id: i64,
    pub name: String,
    pub artist: String,
    pub needs_genre: bool,
    pub needs_art: bool,
    pub sample_path: String,
    pub duration_ms: i64,
}

/// An album already looked up online, ready for file tag write-back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagBackfillAlbum {
    pub id: i64,
    pub genre: Option<String>,
    pub paths: Vec<String>,
}

/// Where a genre or artist tile can find a picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverLead {
    pub album_id: i64,
    pub embedded_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LibraryStats {
    pub folders: i64,
    pub tracks: i64,
    pub albums: i64,
    pub artists: i64,
    pub plays: i64,
}

impl Db {
    /// Opens the database, migrating it if needed.
    ///
    /// Safe to call concurrently on a fresh database: the migration takes the
    /// write lock up front (`BEGIN IMMEDIATE`) and re-reads `user_version`
    /// inside the transaction, so losers of the race see the finished schema
    /// instead of failing with "table already exists".
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let mut connection = Connection::open(path)?;
        connection.busy_timeout(std::time::Duration::from_secs(10))?;
        connection.execute_batch("PRAGMA foreign_keys = ON;")?;
        let version = Self::read_user_version(&connection)?;
        Self::check_supported(version)?;
        if version < SUPPORTED_SCHEMA_VERSION {
            if version == 0 {
                // WAL lets long scans write without blocking UI reads. It is
                // persistent in the file, so this is a no-op after the first open.
                // Not fatal: some filesystems cannot do WAL.
                if let Err(error) = connection.query_row("PRAGMA journal_mode = WAL", [], |row| {
                    row.get::<_, String>(0)
                }) {
                    tracing::warn!(%error, "could not enable WAL journal mode");
                }
            }
            let migration = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let version = Self::read_user_version(&migration)?;
            Self::check_supported(version)?;
            if version == 0 {
                migration.execute_batch(VERSION_ONE_SCHEMA)?;
            }
            let version = Self::read_user_version(&migration)?;
            if version == 1 {
                migration.execute_batch(VERSION_TWO_SCHEMA)?;
            }
            migration.commit()?;
        }
        Ok(Self { connection })
    }

    fn read_user_version(connection: &Connection) -> Result<i64> {
        connection.query_row("PRAGMA user_version", [], |row| row.get(0))
    }

    fn check_supported(version: i64) -> Result<()> {
        if version > SUPPORTED_SCHEMA_VERSION {
            return Err(rusqlite::Error::SqliteFailure(
                ffi::Error::new(ffi::SQLITE_ERROR),
                Some(format!(
                    "database schema version {version} is newer than supported version {SUPPORTED_SCHEMA_VERSION}"
                )),
            ));
        }
        Ok(())
    }

    pub fn user_version(&self) -> Result<i64> {
        self.connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
    }

    pub fn upsert_folder(&self, path: &str, last_scan_at: Option<i64>) -> Result<i64> {
        self.connection.execute(
            "INSERT INTO folders(path, last_scan_at) VALUES (?1, ?2)
             ON CONFLICT(path) DO UPDATE SET last_scan_at = excluded.last_scan_at",
            params![path, last_scan_at],
        )?;
        self.connection
            .query_row("SELECT id FROM folders WHERE path = ?1", [path], |row| {
                row.get(0)
            })
    }

    /// Inserts the folder if it is not indexed yet and returns its id,
    /// leaving an existing row (and its `last_scan_at`) untouched.
    pub fn ensure_folder(&self, path: &str) -> Result<i64> {
        self.connection.execute(
            "INSERT INTO folders(path, last_scan_at) VALUES (?1, NULL)
             ON CONFLICT(path) DO NOTHING",
            [path],
        )?;
        self.connection
            .query_row("SELECT id FROM folders WHERE path = ?1", [path], |row| {
                row.get(0)
            })
    }

    /// Looks a folder up without creating it.
    pub fn folder_id(&self, path: &str) -> Result<Option<i64>> {
        let mut statement = self
            .connection
            .prepare("SELECT id FROM folders WHERE path = ?1")?;
        let mut rows = statement.query([path])?;
        rows.next()?.map(|row| row.get(0)).transpose()
    }

    pub fn list_folders(&self) -> Result<Vec<Folder>> {
        let mut statement = self
            .connection
            .prepare("SELECT id, path, last_scan_at FROM folders ORDER BY path")?;
        let folders = statement
            .query_map([], |row| {
                Ok(Folder {
                    id: row.get(0)?,
                    path: row.get(1)?,
                    last_scan_at: row.get(2)?,
                })
            })?
            .collect();
        folders
    }

    pub fn track(&self, id: i64) -> Result<Option<Track>> {
        let mut statement = self.connection.prepare(
            "SELECT id, folder_id, path, size, mtime, title, artist, album_artist,
                    album, track_no, disc_no, year, genre, duration_ms, has_art, added_at,
                    album_id, artist_id
             FROM tracks WHERE id = ?1",
        )?;
        let mut rows = statement.query([id])?;
        match rows.next()? {
            Some(row) => Ok(Some(map_track(row)?)),
            None => Ok(None),
        }
    }

    /// Removes one track and any album or artist that no longer has tracks.
    /// Returns false when the id is already gone.
    pub fn delete_track(&self, id: i64) -> Result<bool> {
        let transaction = self.connection.unchecked_transaction()?;
        let removed = transaction.execute("DELETE FROM tracks WHERE id = ?1", [id])? != 0;
        Self::cleanup_orphans(&transaction)?;
        transaction.commit()?;
        Ok(removed)
    }

    pub fn remove_folder(&self, path: &str) -> Result<bool> {
        let transaction = self.connection.unchecked_transaction()?;
        let removed = transaction.execute("DELETE FROM folders WHERE path = ?1", [path])? != 0;
        Self::cleanup_orphans(&transaction)?;
        transaction.commit()?;
        Ok(removed)
    }

    pub fn track_stamp(&self, path: &str) -> Result<Option<(i64, i64)>> {
        let mut statement = self
            .connection
            .prepare("SELECT size, mtime FROM tracks WHERE path = ?1")?;
        let mut rows = statement.query([path])?;
        rows.next()?
            .map(|row| Ok((row.get(0)?, row.get(1)?)))
            .transpose()
    }

    pub fn mark_folder_scanned(&self, folder_id: i64, scanned_at: i64) -> Result<()> {
        self.connection.execute(
            "UPDATE folders SET last_scan_at = ?1 WHERE id = ?2",
            params![scanned_at, folder_id],
        )?;
        Ok(())
    }

    pub fn upsert_track(&self, track: &TrackInput) -> Result<i64> {
        let transaction = self.connection.unchecked_transaction()?;
        let artist_id = track
            .artist
            .as_deref()
            .filter(|name| !name.is_empty())
            .map(|name| Self::upsert_artist(&transaction, name))
            .transpose()?;
        let album_id = track
            .album
            .as_deref()
            .filter(|name| !name.is_empty())
            .map(|name| {
                Self::upsert_album(
                    &transaction,
                    name,
                    track.album_artist.as_deref(),
                    track.year,
                )
            })
            .transpose()?;

        transaction.execute(
            "INSERT INTO tracks (
                folder_id, artist_id, album_id, path, size, mtime, title, artist,
                album_artist, album, track_no, disc_no, year, genre, duration_ms, has_art
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16
             )
             ON CONFLICT(path) DO UPDATE SET
                folder_id = excluded.folder_id,
                artist_id = excluded.artist_id,
                album_id = excluded.album_id,
                size = excluded.size,
                mtime = excluded.mtime,
                title = excluded.title,
                artist = excluded.artist,
                album_artist = excluded.album_artist,
                album = excluded.album,
                track_no = excluded.track_no,
                disc_no = excluded.disc_no,
                year = excluded.year,
                genre = excluded.genre,
                duration_ms = excluded.duration_ms,
                has_art = excluded.has_art",
            params![
                track.folder_id,
                artist_id,
                album_id,
                track.path,
                track.size,
                track.mtime,
                track.title,
                track.artist,
                track.album_artist,
                track.album,
                track.track_no,
                track.disc_no,
                track.year,
                track.genre,
                track.duration_ms,
                track.has_art,
            ],
        )?;
        let id = transaction.query_row(
            "SELECT id FROM tracks WHERE path = ?1",
            [&track.path],
            |row| row.get(0),
        )?;
        Self::cleanup_orphans(&transaction)?;
        transaction.commit()?;
        Ok(id)
    }

    /// Rewrites `Artist/Guest` rows using `credit`, then drops artist names
    /// that no longer have tracks. `credit` receives the current title and
    /// artist and returns the replacements. Rows it leaves unchanged are skipped.
    pub fn rewrite_collaborations<F>(&self, mut credit: F) -> Result<usize>
    where
        F: FnMut(&str, &str) -> (String, String),
    {
        let rows: Vec<(i64, String, String)> = {
            let mut statement = self
                .connection
                .prepare("SELECT id, title, artist FROM tracks WHERE artist LIKE '%/%'")?;
            let rows = statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect::<Result<_>>()?;
            rows
        };
        if rows.is_empty() {
            return Ok(0);
        }

        let transaction = self.connection.unchecked_transaction()?;
        let mut changed = 0;
        for (id, title, artist) in rows {
            let (new_title, new_artist) = credit(&title, &artist);
            if new_artist.is_empty() || (new_title == title && new_artist == artist) {
                continue;
            }
            let artist_id = Self::upsert_artist(&transaction, &new_artist)?;
            changed += transaction.execute(
                "UPDATE tracks SET title = ?1, artist = ?2, artist_id = ?3 WHERE id = ?4",
                params![new_title, new_artist, artist_id, id],
            )?;
        }
        Self::cleanup_orphans(&transaction)?;
        transaction.commit()?;
        Ok(changed)
    }

    pub fn remove_missing_under(&self, folder_id: i64, present_paths: &[String]) -> Result<usize> {
        let transaction = self.connection.unchecked_transaction()?;
        let present: HashSet<&str> = present_paths.iter().map(String::as_str).collect();
        let candidates: Vec<(i64, String)> = {
            let mut statement =
                transaction.prepare("SELECT id, path FROM tracks WHERE folder_id = ?1")?;
            let candidates = statement
                .query_map([folder_id], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<Result<_>>()?;
            candidates
        };
        let mut removed = 0;
        for (id, path) in candidates {
            if !present.contains(path.as_str()) {
                removed += transaction.execute("DELETE FROM tracks WHERE id = ?1", [id])?;
            }
        }
        Self::cleanup_orphans(&transaction)?;
        transaction.commit()?;
        Ok(removed)
    }

    pub fn search(&self, query: &str, limit: u32, offset: u32) -> Result<Vec<Track>> {
        self.search_filtered(query, "all", "", limit, offset)
    }

    /// `field` is all, title, artist, album, or genre. `genre` is a parent
    /// family such as "hip hop", or empty. A family name in the words includes
    /// every genre in that family. A specific genre does not.
    pub fn search_filtered(
        &self,
        query: &str,
        field: &str,
        genre: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<Track>> {
        let field = match field {
            "title" | "artist" | "album" | "genre" => field,
            _ => "all",
        };
        let terms: Vec<&str> = query
            .split(',')
            .map(str::trim)
            .filter(|term| !term.is_empty())
            .take(8)
            .collect();
        let mut binds: Vec<String> = Vec::new();
        let mut clauses: Vec<String> = Vec::new();
        for term in terms {
            clauses.push(term_clause(field, term, &mut binds));
        }
        if let Some(members) = genre_families::family_members(genre) {
            clauses.push(genre_equals(members, &mut binds));
        } else if !genre.trim().is_empty() {
            return Ok(Vec::new());
        }
        let mut sql = String::from(
            "SELECT t.id, t.folder_id, t.path, t.size, t.mtime, t.title, t.artist, t.album_artist,
                    t.album, t.track_no, t.disc_no, t.year, t.genre, t.duration_ms,
                    CASE WHEN t.has_art = 1 OR IFNULL(a.has_cover, 0) = 1 THEN 1 ELSE 0 END,
                    t.added_at, t.album_id, t.artist_id
             FROM tracks t
             LEFT JOIN albums a ON a.id = t.album_id",
        );
        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }
        let limit_at = binds.len() + 1;
        let offset_at = binds.len() + 2;
        sql.push_str(&format!(
            " ORDER BY t.title COLLATE NOCASE, t.id LIMIT ?{limit_at} OFFSET ?{offset_at}"
        ));
        let mut statement = self.connection.prepare(&sql)?;
        let mut bound: Vec<&dyn rusqlite::types::ToSql> =
            binds.iter().map(|value| value as _).collect();
        bound.push(&limit);
        bound.push(&offset);
        let tracks = statement
            .query_map(params_from_iter(bound), map_track)?
            .collect();
        tracks
    }

    /// How many tracks Home shows and plays. `HomePage.recentLimit` matches this.
    pub const HOME_TRACK_LIMIT: u32 = 100;

    /// Newest additions first. Tracks that share a timestamp stay in insert
    /// order, latest row first.
    pub fn list_recent_tracks(&self, limit: u32, offset: u32) -> Result<Vec<Track>> {
        let mut statement = self.connection.prepare(
            "SELECT id, folder_id, path, size, mtime, title, artist, album_artist,
                    album, track_no, disc_no, year, genre, duration_ms, has_art, added_at,
                    album_id, artist_id
             FROM tracks
             ORDER BY added_at DESC, id DESC
             LIMIT ?1 OFFSET ?2",
        )?;
        let tracks = statement
            .query_map(params![limit, offset], map_track)?
            .collect();
        tracks
    }

    pub fn list_tracks(&self, limit: u32, offset: u32) -> Result<Vec<Track>> {
        let mut statement = self.connection.prepare(
            "SELECT t.id, t.folder_id, t.path, t.size, t.mtime, t.title, t.artist, t.album_artist,
                    t.album, t.track_no, t.disc_no, t.year, t.genre, t.duration_ms,
                    CASE WHEN t.has_art = 1 OR IFNULL(a.has_cover, 0) = 1 THEN 1 ELSE 0 END,
                    t.added_at, t.album_id, t.artist_id
             FROM tracks t
             LEFT JOIN albums a ON a.id = t.album_id
             ORDER BY t.title COLLATE NOCASE, t.id
             LIMIT ?1 OFFSET ?2",
        )?;
        let tracks = statement
            .query_map(params![limit, offset], map_track)?
            .collect();
        tracks
    }

    pub fn list_albums(&self, limit: u32, offset: u32) -> Result<Vec<Album>> {
        let mut statement = self.connection.prepare(
            "SELECT a.id, a.name, NULLIF(a.album_artist, ''), a.year,
                    COUNT(t.id),
                    CASE WHEN COALESCE(MAX(t.has_art), 0) = 1 OR a.has_cover = 1
                         THEN 1 ELSE 0 END
             FROM albums a
             JOIN tracks t ON t.album_id = a.id
             GROUP BY a.id
             ORDER BY a.name COLLATE NOCASE, a.album_artist COLLATE NOCASE
             LIMIT ?1 OFFSET ?2",
        )?;
        let albums = statement
            .query_map(params![limit, offset], |row| {
                Ok(Album {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    album_artist: row.get(2)?,
                    year: row.get(3)?,
                    track_count: row.get(4)?,
                    has_art: row.get::<_, i64>(5)? != 0,
                })
            })?
            .collect();
        albums
    }

    pub fn list_artists(&self, limit: u32, offset: u32) -> Result<Vec<Artist>> {
        let mut statement = self.connection.prepare(
            "SELECT a.id, a.name, COUNT(DISTINCT t.album_id), COUNT(t.id),
                    COALESCE(MAX(CASE WHEN t.has_art = 1 OR IFNULL(al.has_cover, 0) = 1
                                      THEN 1 ELSE 0 END), 0)
             FROM artists a
             JOIN tracks t ON t.artist_id = a.id
             LEFT JOIN albums al ON al.id = t.album_id
             GROUP BY a.id
             ORDER BY a.name COLLATE NOCASE
             LIMIT ?1 OFFSET ?2",
        )?;
        let artists = statement
            .query_map(params![limit, offset], |row| {
                Ok(Artist {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    album_count: row.get(2)?,
                    track_count: row.get(3)?,
                    has_art: row.get::<_, i64>(4)? != 0,
                })
            })?
            .collect();
        artists
    }

    pub fn list_genres(&self, limit: u32, offset: u32) -> Result<Vec<Genre>> {
        let mut statement = self.connection.prepare(
            "SELECT MIN(t.genre),
                    COUNT(DISTINCT t.album_id),
                    COUNT(t.id),
                    COALESCE(MAX(CASE WHEN t.has_art = 1 OR IFNULL(a.has_cover, 0) = 1
                                      THEN 1 ELSE 0 END), 0)
             FROM tracks t
             LEFT JOIN albums a ON a.id = t.album_id
             WHERE t.genre IS NOT NULL AND TRIM(t.genre) != ''
             GROUP BY t.genre COLLATE NOCASE
             ORDER BY MIN(t.genre) COLLATE NOCASE
             LIMIT ?1 OFFSET ?2",
        )?;
        let genres = statement
            .query_map(params![limit, offset], |row| {
                Ok(Genre {
                    name: row.get(0)?,
                    album_count: row.get(1)?,
                    track_count: row.get(2)?,
                    has_art: row.get::<_, i64>(3)? != 0,
                })
            })?
            .collect();
        genres
    }

    pub fn album_tracks(&self, album_id: i64) -> Result<Vec<Track>> {
        let mut statement = self.connection.prepare(
            "SELECT id, folder_id, path, size, mtime, title, artist, album_artist,
                    album, track_no, disc_no, year, genre, duration_ms, has_art, added_at,
                    album_id, artist_id
             FROM tracks
             WHERE album_id = ?1
             ORDER BY COALESCE(disc_no, 1), COALESCE(track_no, 2147483647),
                      title COLLATE NOCASE, id",
        )?;
        let tracks = statement.query_map([album_id], map_track)?.collect();
        tracks
    }

    pub fn artist_tracks(&self, artist_id: i64, limit: u32, offset: u32) -> Result<Vec<Track>> {
        let mut statement = self.connection.prepare(
            "SELECT id, folder_id, path, size, mtime, title, artist, album_artist,
                    album, track_no, disc_no, year, genre, duration_ms, has_art, added_at,
                    album_id, artist_id
             FROM tracks
             WHERE artist_id = ?1
             ORDER BY album COLLATE NOCASE, COALESCE(disc_no, 1),
                      COALESCE(track_no, 2147483647), title COLLATE NOCASE, id
             LIMIT ?2 OFFSET ?3",
        )?;
        let tracks = statement
            .query_map(params![artist_id, limit, offset], map_track)?
            .collect();
        tracks
    }

    pub fn genre_tracks(&self, genre: &str, limit: u32, offset: u32) -> Result<Vec<Track>> {
        let mut statement = self.connection.prepare(
            "SELECT id, folder_id, path, size, mtime, title, artist, album_artist,
                    album, track_no, disc_no, year, genre, duration_ms, has_art, added_at,
                    album_id, artist_id
             FROM tracks
             WHERE genre = ?1 COLLATE NOCASE
             ORDER BY album COLLATE NOCASE, COALESCE(disc_no, 1),
                      COALESCE(track_no, 2147483647), title COLLATE NOCASE, id
             LIMIT ?2 OFFSET ?3",
        )?;
        let tracks = statement
            .query_map(params![genre, limit, offset], map_track)?
            .collect();
        tracks
    }

    /// One embedded picture for this artist: the first of their tracks that
    /// has artwork, in the same order as the artist page.
    pub fn artist_art_source(&self, artist_id: i64) -> Result<Option<String>> {
        match self.connection.query_row(
            "SELECT path FROM tracks
             WHERE artist_id = ?1 AND has_art = 1
             ORDER BY album COLLATE NOCASE, COALESCE(disc_no, 1),
                      COALESCE(track_no, 2147483647), id
             LIMIT 1",
            [artist_id],
            |row| row.get(0),
        ) {
            Ok(path) => Ok(Some(path)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn album_art_source(&self, album_id: i64) -> Result<Option<String>> {
        match self.connection.query_row(
            "SELECT path FROM tracks
             WHERE album_id = ?1 AND has_art = 1
             ORDER BY COALESCE(disc_no, 1), COALESCE(track_no, 2147483647), id
             LIMIT 1",
            [album_id],
            |row| row.get(0),
        ) {
            Ok(path) => Ok(Some(path)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// A downloaded or embedded cover for this genre, preferring a cached album.
    pub fn genre_cover_lead(&self, genre: &str) -> Result<Option<CoverLead>> {
        self.cover_lead(
            "SELECT a.id, a.has_cover,
                    (SELECT path FROM tracks
                     WHERE album_id = a.id AND has_art = 1
                     ORDER BY COALESCE(disc_no, 1), COALESCE(track_no, 2147483647), id
                     LIMIT 1)
             FROM tracks t
             JOIN albums a ON a.id = t.album_id
             WHERE t.genre = ?1 COLLATE NOCASE
               AND (a.has_cover = 1 OR t.has_art = 1)
             ORDER BY a.has_cover DESC, a.name COLLATE NOCASE
             LIMIT 1",
            genre,
        )
    }

    /// An album whose downloaded cover can stand in for this artist.
    pub fn artist_cached_album(&self, artist_id: i64) -> Result<Option<i64>> {
        match self.connection.query_row(
            "SELECT a.id FROM tracks t
             JOIN albums a ON a.id = t.album_id
             WHERE t.artist_id = ?1 AND a.has_cover = 1
             ORDER BY a.name COLLATE NOCASE
             LIMIT 1",
            [artist_id],
            |row| row.get(0),
        ) {
            Ok(id) => Ok(Some(id)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn cover_lead(&self, sql: &str, key: &str) -> Result<Option<CoverLead>> {
        match self.connection.query_row(sql, [key], |row| {
            Ok(CoverLead {
                album_id: row.get(0)?,
                embedded_path: row.get(2)?,
            })
        }) {
            Ok(lead) => Ok(Some(lead)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Albums still missing a genre or a cover, skipping ones already looked up.
    pub fn albums_missing_metadata(&self) -> Result<Vec<AlbumGap>> {
        let mut statement = self.connection.prepare(
            "SELECT a.id, a.name,
                    CASE
                      WHEN TRIM(a.album_artist) != '' THEN a.album_artist
                      ELSE COALESCE((
                        SELECT t2.artist FROM tracks t2
                        WHERE t2.album_id = a.id
                          AND t2.artist IS NOT NULL AND TRIM(t2.artist) != ''
                        ORDER BY COALESCE(t2.disc_no, 1),
                                 COALESCE(t2.track_no, 2147483647), t2.id
                        LIMIT 1
                      ), '')
                    END,
                    SUM(CASE WHEN t.genre IS NULL OR TRIM(t.genre) = '' THEN 1 ELSE 0 END),
                    CASE WHEN COALESCE(MAX(t.has_art), 0) = 0 AND a.has_cover = 0
                         THEN 1 ELSE 0 END,
                    (SELECT t3.path FROM tracks t3
                     WHERE t3.album_id = a.id
                     ORDER BY COALESCE(t3.disc_no, 1),
                              COALESCE(t3.track_no, 2147483647), t3.id
                     LIMIT 1),
                    (SELECT t4.duration_ms FROM tracks t4
                     WHERE t4.album_id = a.id
                     ORDER BY COALESCE(t4.disc_no, 1),
                              COALESCE(t4.track_no, 2147483647), t4.id
                     LIMIT 1)
             FROM albums a
             JOIN tracks t ON t.album_id = a.id
             GROUP BY a.id
             HAVING SUM(CASE WHEN t.genre IS NULL OR TRIM(t.genre) = '' THEN 1 ELSE 0 END) > 0
                 OR (COALESCE(MAX(t.has_art), 0) = 0 AND a.has_cover = 0)",
        )?;
        let gaps: Vec<AlbumGap> = statement
            .query_map([], |row| {
                Ok(AlbumGap {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    artist: row.get(2)?,
                    needs_genre: row.get::<_, i64>(3)? > 0,
                    needs_art: row.get::<_, i64>(4)? != 0,
                    sample_path: row.get(5)?,
                    duration_ms: row.get(6)?,
                })
            })?
            .collect::<Result<_>>()?;
        let mut missing = Vec::new();
        for gap in gaps {
            if !self.has_lookup(&album_key(&gap.artist, &gap.name))? {
                missing.push(gap);
            }
        }
        Ok(missing)
    }

    pub fn has_lookup(&self, key: &str) -> Result<bool> {
        match self.connection.query_row(
            "SELECT 1 FROM metadata_lookups WHERE album_key = ?1",
            [key],
            |_| Ok(()),
        ) {
            Ok(()) => Ok(true),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub fn remember_lookup(
        &self,
        key: &str,
        found: bool,
        release_mbid: Option<&str>,
        genre: Option<&str>,
    ) -> Result<()> {
        let status = if found { "found" } else { "not_found" };
        self.connection.execute(
            "INSERT INTO metadata_lookups(album_key, status, release_mbid, genre, looked_up_at)
             VALUES (?1, ?2, ?3, ?4, unixepoch())
             ON CONFLICT(album_key) DO UPDATE SET
                status = excluded.status,
                release_mbid = excluded.release_mbid,
                genre = excluded.genre,
                looked_up_at = excluded.looked_up_at",
            params![key, status, release_mbid, genre],
        )?;
        Ok(())
    }

    /// Sets `genre` on tracks in the album whose genre is still empty.
    pub fn fill_empty_genre(&self, album_id: i64, genre: &str) -> Result<usize> {
        let changed = self.connection.execute(
            "UPDATE tracks SET genre = ?1
             WHERE album_id = ?2 AND (genre IS NULL OR TRIM(genre) = '')",
            params![genre, album_id],
        )?;
        Ok(changed)
    }

    pub fn mark_album_cover(&self, album_id: i64) -> Result<()> {
        self.connection
            .execute("UPDATE albums SET has_cover = 1 WHERE id = ?1", [album_id])?;
        Ok(())
    }

    /// Albums with a successful metadata lookup, for writing tags into files.
    pub fn albums_for_tag_backfill(&self) -> Result<Vec<TagBackfillAlbum>> {
        let mut stored = self
            .connection
            .prepare("SELECT album_key, genre FROM metadata_lookups WHERE status = 'found'")?;
        let found: Vec<(String, Option<String>)> = stored
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_>>()?;
        drop(stored);
        if found.is_empty() {
            return Ok(Vec::new());
        }

        let mut albums = self.connection.prepare(
            "SELECT a.id, a.name,
                    CASE
                      WHEN TRIM(a.album_artist) != '' THEN a.album_artist
                      ELSE COALESCE((
                        SELECT t2.artist FROM tracks t2
                        WHERE t2.album_id = a.id
                          AND t2.artist IS NOT NULL AND TRIM(t2.artist) != ''
                        ORDER BY COALESCE(t2.disc_no, 1),
                                 COALESCE(t2.track_no, 2147483647), t2.id
                        LIMIT 1
                      ), '')
                    END
             FROM albums a",
        )?;
        let rows: Vec<(i64, String, String)> = albums
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<_>>()?;
        drop(albums);

        let mut out = Vec::new();
        for (id, name, artist) in rows {
            let key = album_key(&artist, &name);
            let Some((_, lookup_genre)) = found.iter().find(|(stored, _)| stored == &key) else {
                continue;
            };
            let genre = match lookup_genre
                .as_deref()
                .map(str::trim)
                .filter(|genre| !genre.is_empty())
            {
                Some(genre) => Some(genre.to_owned()),
                None => self
                    .connection
                    .query_row(
                        "SELECT genre FROM tracks
                     WHERE album_id = ?1 AND genre IS NOT NULL AND TRIM(genre) != ''
                     ORDER BY id LIMIT 1",
                        [id],
                        |row| row.get::<_, String>(0),
                    )
                    .ok(),
            };
            let tracks = self.album_tracks(id)?;
            let paths = tracks.into_iter().map(|track| track.path).collect();
            out.push(TagBackfillAlbum { id, genre, paths });
        }
        Ok(out)
    }

    /// Writes remembered genres back onto tracks a rescan cleared.
    pub fn refill_cached_genres(&self) -> Result<u32> {
        let mut stored = self.connection.prepare(
            "SELECT album_key, genre FROM metadata_lookups
             WHERE status = 'found' AND genre IS NOT NULL AND TRIM(genre) != ''",
        )?;
        let found: Vec<(String, String)> = stored
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_>>()?;
        drop(stored);
        if found.is_empty() {
            return Ok(0);
        }
        let mut albums = self.connection.prepare(
            "SELECT a.id, a.name,
                    CASE
                      WHEN TRIM(a.album_artist) != '' THEN a.album_artist
                      ELSE COALESCE((
                        SELECT t2.artist FROM tracks t2
                        WHERE t2.album_id = a.id
                          AND t2.artist IS NOT NULL AND TRIM(t2.artist) != ''
                        ORDER BY COALESCE(t2.disc_no, 1),
                                 COALESCE(t2.track_no, 2147483647), t2.id
                        LIMIT 1
                      ), '')
                    END
             FROM albums a",
        )?;
        let rows: Vec<(i64, String, String)> = albums
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<_>>()?;
        drop(albums);
        let mut filled = 0u32;
        for (id, name, artist) in rows {
            let key = album_key(&artist, &name);
            if let Some((_, genre)) = found.iter().find(|(stored, _)| stored == &key) {
                filled += u32::try_from(self.fill_empty_genre(id, genre)?).unwrap_or(0);
            }
        }
        Ok(filled)
    }

    /// Search results, in the order they were shown. Missing ids are skipped.
    /// `None` when `track_id` is not among the tracks that remain.
    pub fn queue_for_ids(&self, ids: &[i64], track_id: i64) -> Result<Option<(Vec<Track>, usize)>> {
        if ids.is_empty() {
            return Ok(None);
        }
        let mut statement = self.connection.prepare(
            "SELECT id, folder_id, path, size, mtime, title, artist, album_artist,
                    album, track_no, disc_no, year, genre, duration_ms, has_art, added_at,
                    album_id, artist_id
             FROM tracks WHERE id = ?1",
        )?;
        let mut tracks = Vec::new();
        for id in ids {
            match statement.query_row([id], map_track) {
                Ok(track) => tracks.push(track),
                Err(rusqlite::Error::QueryReturnedNoRows) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(queue_index(tracks, track_id))
    }

    /// Play queue for `scope`.
    ///
    /// `"library"` is every track in library order. `"artist"` is every track
    /// by the same artist. `"genre"` is every track in that genre. `"home"` is
    /// the Just added list, newest first. `"album"` (and any other value) is
    /// the track's album, or just the track when it has no album.
    pub fn queue_for_scope(
        &self,
        track_id: i64,
        scope: &str,
    ) -> Result<Option<(Vec<Track>, usize)>> {
        match scope {
            "library" => {
                let tracks = self.list_tracks(u32::MAX, 0)?;
                Ok(queue_index(tracks, track_id))
            }
            "artist" => self.queue_for_artist(track_id),
            "genre" => self.queue_for_genre(track_id),
            "home" => {
                let tracks = self.list_recent_tracks(Self::HOME_TRACK_LIMIT, 0)?;
                Ok(queue_index(tracks, track_id))
            }
            _ => self.queue_for_track(track_id),
        }
    }

    /// Play queue for a single track: its album in album order and the
    /// track's index within it, or just the track when it has no album.
    pub fn queue_for_track(&self, track_id: i64) -> Result<Option<(Vec<Track>, usize)>> {
        let album_id = match self.connection.query_row(
            "SELECT album_id FROM tracks WHERE id = ?1",
            [track_id],
            |row| row.get::<_, Option<i64>>(0),
        ) {
            Ok(album_id) => album_id,
            Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
            Err(error) => return Err(error),
        };
        if let Some(album_id) = album_id {
            let tracks = self.album_tracks(album_id)?;
            if let Some(index) = tracks.iter().position(|track| track.id == track_id) {
                return Ok(Some((tracks, index)));
            }
        }
        let mut statement = self.connection.prepare(
            "SELECT id, folder_id, path, size, mtime, title, artist, album_artist,
                    album, track_no, disc_no, year, genre, duration_ms, has_art, added_at,
                    album_id, artist_id
             FROM tracks WHERE id = ?1",
        )?;
        let tracks: Vec<Track> = statement
            .query_map([track_id], map_track)?
            .collect::<Result<_>>()?;
        Ok(Some((tracks, 0)))
    }

    /// Every track by this track's artist, in artist-page order.
    /// A track with no artist falls back to its album queue.
    fn queue_for_artist(&self, track_id: i64) -> Result<Option<(Vec<Track>, usize)>> {
        let artist_id = match self.connection.query_row(
            "SELECT artist_id FROM tracks WHERE id = ?1",
            [track_id],
            |row| row.get::<_, Option<i64>>(0),
        ) {
            Ok(artist_id) => artist_id,
            Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
            Err(error) => return Err(error),
        };
        if let Some(artist_id) = artist_id {
            let tracks = self.artist_tracks(artist_id, u32::MAX, 0)?;
            if let Some(queue) = queue_index(tracks, track_id) {
                return Ok(Some(queue));
            }
        }
        self.queue_for_track(track_id)
    }

    /// Every track in this track's genre. A track with no genre falls back
    /// to its album queue.
    fn queue_for_genre(&self, track_id: i64) -> Result<Option<(Vec<Track>, usize)>> {
        let genre = match self.connection.query_row(
            "SELECT genre FROM tracks WHERE id = ?1",
            [track_id],
            |row| row.get::<_, Option<String>>(0),
        ) {
            Ok(genre) => genre,
            Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
            Err(error) => return Err(error),
        };
        if let Some(genre) = genre.filter(|genre| !genre.trim().is_empty()) {
            let tracks = self.genre_tracks(&genre, u32::MAX, 0)?;
            if let Some(queue) = queue_index(tracks, track_id) {
                return Ok(Some(queue));
            }
        }
        self.queue_for_track(track_id)
    }

    pub fn stats(&self) -> Result<LibraryStats> {
        self.connection.query_row(
            "SELECT
                (SELECT COUNT(*) FROM folders),
                (SELECT COUNT(*) FROM tracks),
                (SELECT COUNT(*) FROM albums),
                (SELECT COUNT(*) FROM artists),
                (SELECT COUNT(*) FROM plays)",
            [],
            |row| {
                Ok(LibraryStats {
                    folders: row.get(0)?,
                    tracks: row.get(1)?,
                    albums: row.get(2)?,
                    artists: row.get(3)?,
                    plays: row.get(4)?,
                })
            },
        )
    }

    pub fn record_play(&self, track_id: i64, played_at: i64) -> Result<i64> {
        self.connection.execute(
            "INSERT INTO plays(track_id, played_at) VALUES (?1, ?2)",
            params![track_id, played_at],
        )?;
        Ok(self.connection.last_insert_rowid())
    }

    fn upsert_artist(connection: &Connection, name: &str) -> Result<i64> {
        connection.execute(
            "INSERT INTO artists(name) VALUES (?1) ON CONFLICT(name) DO NOTHING",
            [name],
        )?;
        connection.query_row("SELECT id FROM artists WHERE name = ?1", [name], |row| {
            row.get(0)
        })
    }

    fn upsert_album(
        connection: &Connection,
        name: &str,
        album_artist: Option<&str>,
        year: Option<i64>,
    ) -> Result<i64> {
        let album_artist = album_artist.unwrap_or("");
        connection.execute(
            "INSERT INTO albums(name, album_artist, year) VALUES (?1, ?2, ?3)
             ON CONFLICT(name, album_artist) DO UPDATE SET year = excluded.year",
            params![name, album_artist, year],
        )?;
        connection.query_row(
            "SELECT id FROM albums WHERE name = ?1 AND album_artist = ?2",
            params![name, album_artist],
            |row| row.get(0),
        )
    }

    fn cleanup_orphans(connection: &Connection) -> Result<()> {
        connection.execute(
            "DELETE FROM albums WHERE NOT EXISTS (
                SELECT 1 FROM tracks WHERE tracks.album_id = albums.id
            )",
            [],
        )?;
        connection.execute(
            "DELETE FROM artists WHERE NOT EXISTS (
                SELECT 1 FROM tracks WHERE tracks.artist_id = artists.id
            )",
            [],
        )?;
        Ok(())
    }
}

fn queue_index(tracks: Vec<Track>, track_id: i64) -> Option<(Vec<Track>, usize)> {
    let index = tracks.iter().position(|track| track.id == track_id)?;
    Some((tracks, index))
}

fn push_bind(binds: &mut Vec<String>, value: String) -> usize {
    binds.push(value);
    binds.len()
}

fn genre_equals(members: &[&str], binds: &mut Vec<String>) -> String {
    let parts: Vec<String> = members
        .iter()
        .map(|member| {
            let index = push_bind(binds, (*member).to_string());
            format!("t.genre = ?{index} COLLATE NOCASE")
        })
        .collect();
    format!("({})", parts.join(" OR "))
}

fn term_clause(field: &str, term: &str, binds: &mut Vec<String>) -> String {
    let like = push_bind(binds, format!("%{term}%"));
    let text = match field {
        "title" => format!("t.title LIKE ?{like}"),
        "artist" => format!("(t.artist LIKE ?{like} OR t.album_artist LIKE ?{like})"),
        "album" => format!("t.album LIKE ?{like}"),
        "genre" => format!("t.genre LIKE ?{like}"),
        _ => format!(
            "(t.title LIKE ?{like} OR t.artist LIKE ?{like} OR t.album_artist LIKE ?{like} OR t.album LIKE ?{like} OR t.genre LIKE ?{like})"
        ),
    };
    if matches!(field, "all" | "genre") {
        if let Some(members) = genre_families::expand_term(term) {
            let family = genre_equals(members, binds);
            return format!("({text} OR {family})");
        }
    }
    text
}

fn map_track(row: &rusqlite::Row<'_>) -> Result<Track> {
    Ok(Track {
        id: row.get(0)?,
        folder_id: row.get(1)?,
        path: row.get(2)?,
        size: row.get(3)?,
        mtime: row.get(4)?,
        title: row.get(5)?,
        artist: row.get(6)?,
        album_artist: row.get(7)?,
        album: row.get(8)?,
        track_no: row.get(9)?,
        disc_no: row.get(10)?,
        year: row.get(11)?,
        genre: row.get(12)?,
        duration_ms: row.get(13)?,
        has_art: row.get::<_, i64>(14)? != 0,
        added_at: row.get(15)?,
        album_id: row.get(16)?,
        artist_id: row.get(17)?,
    })
}
