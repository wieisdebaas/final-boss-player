# Tag write-back (genre + cover) design

Date: 2026-11-29  
Status: approved for planning  
Branch context: `update_metadata`

## Problem

**Update metadata while scanning** fills missing genre and album art in Final Boss Player’s SQLite index and art cache. Audio files are never modified. External apps that index the same library from file tags (e.g. Symfonium) do not see those genres or covers.

## Goal

When metadata update is enabled, write MusicBrainz genre and Cover Art Archive images into the audio files so any tag-based scanner can see them. Keep the work inside `finalbossd` (no separate tag-writer service).

## Non-goals

- Broader tag fill (title, artist, album, track numbers, year)
- A second daemon or external sync service
- Symfonium-specific APIs or sidecars
- Changing MusicBrainz / AcoustID matching logic beyond using its existing genre and cover results

## Settings

| Setting | Default | Behavior |
| --- | --- | --- |
| **Update metadata while scanning** | off | Unchanged trigger for online lookup. When on, successful results update SQLite/cache **and** write genre/cover into files (empty-only unless force overwrite). |
| **Force overwrite tags** | off | Separate checkbox under the metadata toggle. Only meaningful when metadata update is on (UI disables it otherwise). When on, write genre/cover even if the file already has them. |

Persisted with other player settings (`force_overwrite_tags` alongside `update_metadata`). Protocol mirrors metadata update: command `set_force_overwrite_tags` with `{ enabled: bool }`, included in the player state snapshot.

Copy in Settings, MANUAL, README, and SECURITY must stop saying files are never modified when metadata update is on.

## Architecture

In-daemon write-back on the existing lookup path:

1. Scan indexes tags → SQLite (unchanged).
2. With metadata update on, `enrich_library` queries MusicBrainz / AcoustID / Cover Art Archive as today.
3. On a successful album hit:
   - Update SQLite genre and art cache as today.
   - For each track in the album, write genre and/or embedded cover into the file via lofty.
4. External scanners and a later Final Boss rescan read the updated tags.

No second process. One file failure is logged and skipped; the album lookup is still remembered so MusicBrainz is not re-hit.

## Components

| Piece | Change |
| --- | --- |
| `daemon/src/meta.rs` | Tag write helpers: set genre and/or embedded picture; empty-only or force; no-op when the value already matches. |
| `daemon/src/lookup.rs` | After DB + cache apply, write each album track. Honor `force_overwrite`. |
| `daemon/src/db.rs` / lookup gap logic | **Backfill:** albums already in `metadata_lookups` with a known genre and/or cached cover still need file writes when files lack tags (or always when force overwrite). Do not re-query MusicBrainz for those. |
| `player` / `protocol` / `state` / QML Settings | Persist and expose force overwrite; nest checkbox under metadata update; update help text. |
| Docs | Document write-back and force overwrite. |

## Write rules

- **Genre:** write if the file’s genre tag is empty/missing, or always if force overwrite.
- **Cover:** embed if the file has no pictures, or replace embedded pictures if force overwrite.
- Prefer not rewriting when the existing tag already equals the lookup value (avoid mtime churn).
- Only mutate tags via lofty save; never delete or rewrite audio frames.
- Permission / read-only / I/O errors: warn, skip that file, continue the album; leave DB/cache updates intact.
- Prefer skipping a path that is currently open for playback when cheap to detect; otherwise accept a brief glitch and rely on a later pass.

## Backfill

Today `albums_missing_metadata` skips albums already remembered in `metadata_lookups`. Libraries that already ran DB-only lookup will not get file tags unless we add a pass that:

- Uses remembered genre and/or cached cover as the source of truth.
- Writes into files that still lack genre/cover (or all tracks when force overwrite is on).
- Does not call MusicBrainz again for those albums.

This pass runs when metadata update is on (same lifecycle as enrich), so enabling the setting after a prior DB-only run still updates files for Symfonium.

## Error handling

- Per-file failures do not fail the album’s `remember_lookup`.
- Force overwrite is ignored when metadata update is off.
- Progress reporting stays album-oriented; optional per-file write warnings in logs only for v1.

## Testing

- `meta` unit tests: empty fill, force overwrite, leave-existing-alone, no-op when already equal.
- Lookup: successful outcome updates DB and file tags; one bad path does not abort the album.
- Settings round-trip for `force_overwrite_tags`.
- Backfill: album already in `metadata_lookups` with genre/cover writes empty files when metadata update is on without a new network fetch.

## Recommendation record

- Scope: genres + covers (not full tag rewrite).
- Placement: in-daemon on lookup (not a separate service; not a deferred queue for v1).
- Policy: empty-only by default; force overwrite checkbox for replacing existing file tags.
