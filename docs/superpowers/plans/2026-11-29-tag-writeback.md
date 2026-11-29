# Tag Write-Back (Genre + Cover) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** When **Update metadata while scanning** is on, write MusicBrainz genre and Cover Art Archive images into audio files (empty-only, or overwrite if **Force overwrite tags** is on), including a backfill pass for albums already looked up in SQLite only.

**Architecture:** Extend `meta` with lofty tag writers; after lookup DB/cache updates (and on a remembered-lookup backfill), write each album track. Persist `force_overwrite_tags` like `update_metadata`. Store original cover bytes alongside the thumbnail so embedding is not limited to the 300px cache.

**Tech Stack:** Rust, lofty 0.25, rusqlite, tokio, Quickshell QML, ffmpeg (test fixture generation only).

## Global Constraints

- Write genre + cover only (no title/artist/album/year rewrite).
- In-daemon only — no separate tag-writer service.
- Empty-only by default; force overwrite is a separate setting, ignored when metadata update is off.
- Per-file write failures: log and continue; still `remember_lookup`.
- Do not re-query MusicBrainz for backfill of already-found albums.
- Docs must no longer claim files are never modified when metadata update is on.

## File Structure

| File | Responsibility |
| --- | --- |
| `daemon/src/meta.rs` | `write_tags(path, genre?, cover?, force) -> Written \| Unchanged` via lofty |
| `daemon/src/art.rs` | Store/load original cover bytes for embedding; keep thumbnail path |
| `daemon/src/lookup.rs` | Write tags in `apply_outcome`; backfill pass before network loop |
| `daemon/src/db.rs` | List albums/tracks for tag backfill from remembered lookups |
| `daemon/src/player.rs` + `protocol.rs` + `state.rs` + `server.rs` | `force_overwrite_tags` setting end-to-end |
| `qml/SettingsPage.qml` + `Service.qml` | Force overwrite checkbox + copy |
| `docs/MANUAL.md`, `README.md`, `SECURITY.md` | Document write-back |
| `daemon/tests/meta_write_test.rs` | Tag write unit tests on real mp3 fixtures |
| Existing protocol/player/db/lookup tests | Extend for setting + apply/backfill |

---

### Task 1: `meta::write_tags`

**Files:**
- Modify: `daemon/src/meta.rs`
- Create: `daemon/tests/meta_write_test.rs`
- Test helper: generate short MP3 with ffmpeg in the test

**Interfaces:**
- Produces:
  ```rust
  pub struct TagWrite<'a> {
      pub genre: Option<&'a str>,
      pub cover_jpeg: Option<&'a [u8]>,
      pub force: bool,
  }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum TagWriteOutcome { Written, Unchanged }
  pub fn write_tags(path: &Path, write: &TagWrite<'_>) -> Result<TagWriteOutcome>
  ```
- Genre: set if empty/missing, or if `force`; skip save when already equal.
- Cover: embed `PictureType::CoverFront` JPEG if no pictures, or replace all pictures if `force`; skip when not forcing and pictures already present.
- Ensure primary tag exists (`Tag::new(primary_tag_type)` + `insert_tag` if needed).
- Save with `AudioFile::save_to_path(path, WriteOptions::default())`.

- [ ] **Step 1: Write failing tests** in `daemon/tests/meta_write_test.rs` covering empty fill, leave-existing, force overwrite, already-equal no-op, cover embed. Use `#[path = "../src/meta.rs"]` like other unit tests. Create fixture MP3 via ffmpeg (sine, 0.2s).

- [ ] **Step 2: Run tests — expect FAIL** (`write_tags` missing).

- [ ] **Step 3: Implement `write_tags` in `meta.rs`.**

- [ ] **Step 4: Run tests — expect PASS.**

- [ ] **Step 5: Commit** `feat: write genre and cover tags into audio files`

---

### Task 2: Original cover bytes in art cache

**Files:**
- Modify: `daemon/src/art.rs`
- Modify: `daemon/tests/art_test.rs`

**Interfaces:**
- Produces:
  ```rust
  pub fn cover_source_path(art_dir: &Path, album_id: i64) -> PathBuf  // album-{id}.cover
  pub fn store_cover_source(art_dir: &Path, album_id: i64, bytes: &[u8]) -> Result<PathBuf>
  pub fn load_cover_source(art_dir: &Path, album_id: i64) -> Result<Option<Vec<u8>>>
  ```
- `store_cover` unchanged (thumbnail). Callers that download art store source + thumbnail.

- [ ] **Step 1: Test** store/load round-trip and missing → `None`.

- [ ] **Step 2: Implement** path helpers + write/read raw bytes (create art_dir).

- [ ] **Step 3: Commit** `feat: cache original cover bytes for tag write-back`

---

### Task 3: Force overwrite setting (daemon + protocol)

**Files:**
- Modify: `daemon/src/protocol.rs` (`Command::SetForceOverwriteTags`, `PlayerState.force_overwrite_tags`)
- Modify: `daemon/src/player.rs` (field, load/save, `Cmd`, `view`)
- Modify: `daemon/src/state.rs` (`PlaybackUpdate`, `apply_playback`, `initial_player_state`)
- Modify: `daemon/src/server.rs` (dispatch + allowlist string)
- Modify: `daemon/tests/protocol_test.rs`, `daemon/tests/player_test.rs`

**Interfaces:**
- Produces: `set_force_overwrite_tags` / `{ enabled: bool }`; state field `force_overwrite_tags: bool` (default false).

- [ ] **Step 1: Failing protocol round-trip + settings persistence tests.**

- [ ] **Step 2: Wire field through player/state/protocol/server.**

- [ ] **Step 3: Tests PASS. Commit** `feat: add force_overwrite_tags setting`

---

### Task 4: DB helpers for tag backfill

**Files:**
- Modify: `daemon/src/db.rs`
- Modify: `daemon/tests/db_test.rs`

**Interfaces:**
- Produces:
  ```rust
  pub struct TagBackfillAlbum {
      pub id: i64,
      pub genre: Option<String>,
      pub paths: Vec<String>,
  }
  /// Albums with a successful metadata_lookups row; genre from lookup (fallback: any track genre).
  pub fn albums_for_tag_backfill(&self) -> Result<Vec<TagBackfillAlbum>>
  ```

- [ ] **Step 1: Test** remembered found album returns id, genre, paths; not-found lookup omitted.

- [ ] **Step 2: Implement query** joining `metadata_lookups` (status `found`) to albums via `album_key(artist, name)`.

- [ ] **Step 3: Commit** `feat: list albums for tag write-back backfill`

---

### Task 5: Lookup write-back + backfill

**Files:**
- Modify: `daemon/src/lookup.rs`
- Modify: `daemon/src/server.rs` (pass `force_overwrite` into enrich)
- Add tests in `daemon/src/lookup.rs` `#[cfg(test)]` or `daemon/tests/` using fake HTTP + real mp3 paths in temp DB

**Interfaces:**
- Change `enrich_library` to take `force_overwrite: bool`.
- `apply_outcome(..., force_overwrite)`: after DB/cache, call `write_album_tags`.
- `store_cover_source` when art downloaded; embed via `load_cover_source` or in-memory bytes at apply time.
- Before network loop: `backfill_file_tags(db, art_dir, force_overwrite)`.
- `write_album_tags`: for each path, `meta::write_tags`; on error `tracing::warn` and continue.

- [ ] **Step 1: Unit/integration test** — Found outcome writes genre into empty mp3; one unreadable path does not prevent `remember_lookup`; backfill writes without HTTP when lookup already found.

- [ ] **Step 2: Implement** write helpers + enrich signature + server plumbing (read force from engine state when spawning metadata).

- [ ] **Step 3: Tests PASS. Commit** `feat: write tags during metadata lookup and backfill`

---

### Task 6: Settings UI + docs

**Files:**
- Modify: `qml/SettingsPage.qml`, `Service.qml`
- Modify: `docs/MANUAL.md`, `README.md`, `SECURITY.md`

- [ ] **Step 1: Add** `forceOverwriteTags` property + `setForceOverwriteTags` in Service; checkbox under metadata toggle, disabled when metadata update off; update help text to say empty tags are written, force replaces existing.

- [ ] **Step 2: Update docs** accordingly.

- [ ] **Step 3: Commit** `docs: document tag write-back and force overwrite`

---

### Task 7: Full verification

- [ ] **Step 1: Run** `cargo test` in `daemon/`.
- [ ] **Step 2: Fix any failures.**
- [ ] **Step 3: Confirm** settings copy and docs match behavior.
