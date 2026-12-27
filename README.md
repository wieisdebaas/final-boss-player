# Final Boss Player

<p align="center">
  <img src="preview.png" alt="Final Boss Player, with the library panel and the bar mini-player" width="720" />
</p>

<p align="center">
  <strong>Your NAS. Your Music. Always Playing.</strong><br/>
  Lightweight Omarchy / Quickshell music player for local and NAS libraries.
</p>

<p align="center">
  <a href="https://omarchy.org/">Omarchy</a> ·
  <a href="docs/MANUAL.md">User manual</a> ·
  <a href="docs/MARKETPLACE.md">Marketplace listing</a> ·
  <a href="LICENSE">MIT</a>
</p>

Final Boss Player indexes music folders you already have mounted (SMB/NFS/local),
streams audio from disk without copying the library, and keeps a small SQLite
index on your machine. The UI is an Omarchy shell plugin (bar mini-player +
panel); playback runs in a Rust daemon (`finalbossd`) with MPRIS media-key
support.

| | |
| --- | --- |
| **Display name** | Final Boss Player |
| **Plugin id** | `io.github.finalboss.player` |
| **Daemon** | `finalbossd` |
| **License** | MIT |

## Screenshots

The library panel, with the track list and the player bar along the bottom.

<p align="center">
  <img src="images/screenshot-library.jpg" alt="Final Boss Player library with the track list and player bar" width="720" />
</p>

Artists as a cover grid. The same list/tiles switch is on every page.

<p align="center">
  <img src="images/screenshot-artist-tiles.jpg" alt="Final Boss Player artists page in tiles view, with cover art and play buttons" width="720" />
</p>

Albums in the same tiles view, with artwork and a play button on each cover.

<p align="center">
  <img src="images/screenshot-albums-tiles.jpg" alt="Final Boss Player albums page in tiles view" width="720" />
</p>

Settings, where a music folder is added, removed, or rescanned, and where the Cast port is saved.

<p align="center">
  <img src="images/settings.jpg" alt="Final Boss Player settings with Same volume, a Cast port, a music folder, Add folder, Remove, and Rescan" width="720" />
</p>

The bar mini-player, opened from the shell bar while a track is playing.

<p align="center">
  <img src="images/screenshot-bar.jpg" alt="Final Boss Player bar mini-player showing the current track" width="640" />
</p>

## Install (Omarchy)

Requires [Omarchy](https://omarchy.org/) (Quickshell shell), a Rust toolchain
(`rustup` / `cargo`), and a working audio stack (PipeWire/Pulse).

```sh
# 1. Install the shell plugin
omarchy plugin add https://github.com/wieisdebaas/final-boss-player.git --enable

# 2. Build and enable the playback daemon (systemd --user)
cd ~/.config/omarchy/plugins/io.github.finalboss.player
./scripts/install.sh

# 3. Reload the shell and place the widget on the bar if needed
omarchy-restart-shell
```

Open **Final Boss Player** from the bar → **Settings** → add a music folder path
(for example `/mnt/nas/Music`).

### Check status

```sh
systemctl --user status finalbossd
journalctl --user -u finalbossd -f
omarchy plugin list | grep finalboss
```

### Update

```sh
omarchy plugin update io.github.finalboss.player
cd ~/.config/omarchy/plugins/io.github.finalboss.player
./scripts/install.sh          # rebuild daemon after updates
omarchy-restart-shell
```

### Remove

```sh
cd ~/.config/omarchy/plugins/io.github.finalboss.player
./scripts/install.sh --uninstall
omarchy plugin remove io.github.finalboss.player --yes
omarchy-restart-shell
```

`install.sh --uninstall` removes the daemon binary, user unit, and plugin
symlink helpers. The SQLite index and artwork cache under
`~/.local/state/finalboss/` and `~/.cache/finalboss/` are left in place unless you
delete them yourself.

## Features

- Stream FLAC / MP3 / M4A / AAC / WAV / OGG from mounted NAS or local folders
- SQLite library index (artists, albums, tracks, search)
- Full panel: Home, Search, Library, Artists, Albums, Genres, Settings
- Persistent bottom player + bar mini-player
- Shuffle, seek, volume, mute, MPRIS media keys
- Cast to a Google Cast speaker or screen on the local network
- Timed I/O so a stalled share does not freeze the shell
- Omarchy theme colours

See the [user manual](docs/MANUAL.md) for shortcuts and troubleshooting.

## Cast

Cast stays off until you save a port in Settings. The port is a whole number
from 1024 to 65535. After that, the Cast button sits after the volume control
on the player bar and on the bar mini-player. Clearing the port hides the
button. Saving a new port, or clearing it, ends a session that is already
playing on a Cast device.

Play a song first. The Cast button and `Ctrl+R` wait until a track is loaded.
`Ctrl+R` opens the Cast menu, and `Ctrl+R` again closes it. Up and Down choose
a row, and Enter selects it. **This computer** is always the first row; choosing
it ends the session and plays here again.

The Cast device and this computer need to be on the same local network. The
device downloads the current file from this computer on the saved port. The
original file is sent as-is. A device that cannot play that file returns
playback here and shows an error.

During a session this computer stays quiet. Play, pause, next, previous, seek,
and the volume slider control the Cast device. **Same volume** levels songs on
this computer; the Cast device gets the original file.

Omarchy's firewall drops that download by default. Cast still connects, and the
volume slider still works, but the song does not play. Copy the command shown
under the Cast port in Settings and run it in an admin terminal. The player does
not change the firewall. That command allows downloads from `192.168.0.0/16`.

If the saved port is already taken, Cast stays off and this computer keeps
playing. The player then says the Cast port is unavailable.

Blocked attempts show up in the kernel log:

```sh
journalctl -k | grep "UFW BLOCK"
```

## Dependencies

| Component | Needs |
| --- | --- |
| Plugin UI | Omarchy 4+ / Quickshell |
| Daemon | Rust (edition 2021), `cargo`, ALSA/PipeWire for playback |
| Optional | `playerctl` for CLI media control |

Formats: Opus and ALAC-in-M4A are indexed but may not play with the current
decoder (documented in the manual).

## Development

```sh
git clone https://github.com/wieisdebaas/final-boss-player.git
cd final-boss-player

# Link into Omarchy + build daemon
./scripts/dev-link.sh
./scripts/install.sh

# Daemon tests
cd daemon && cargo test && cargo clippy --all-targets -- -D warnings

# Validate plugin layout (required before publishing)
omarchy plugin validate .
```

Design and implementation notes live under `docs/superpowers/` for contributors.

## Discoverability

**Omarchy shell search aliases** (bar / plugin picker): `music`, `player`,
`finalboss`, `final boss`, `nas`, `audio`, `library`, `mpris`, `flac`, `local-music`,
`cast`.

**Marketplace tags** (see [docs/MARKETPLACE.md](docs/MARKETPLACE.md)):

- Category: `Desktop`
- Tags: `media`, `quickshell`, `bar`

**Suggested GitHub topics:** `omarchy`, `quickshell`, `music-player`, `nas`,
`hyprland`, `qml`, `rust`, `linux`, `mpris`, `flac`, `cast`.

## Privacy

No accounts and no cloud library. Music stays on your mounts. During a Cast
session the current song and its cover are served on the local network on the
saved Cast port. Online genre and cover lookup runs only when **Update metadata
while scanning** is checked in Settings. That updates the local index and
artwork cache, and writes empty genre/cover tags into your audio files (or
overwrites them when **Force overwrite tags** is also on).

## License

[MIT](LICENSE) © 2026 Robin Smits
