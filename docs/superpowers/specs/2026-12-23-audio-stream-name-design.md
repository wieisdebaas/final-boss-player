# Audio stream name

Date: 2026-12-23
Status: approved
Branch context: `cast-google`

## Problem

Omarchy’s audio panel lists Final Boss Player’s playback stream as `PipeWire ALSA [finalbossd]`. The daemon opens audio through ALSA, and PipeWire’s ALSA plugin fills in that fallback client name. The panel prefers `application.name`, so the fallback is what the person sees.

The daemon’s MPRIS identity is `Final Boss`. Omarchy substitutes a matching MPRIS identity for the stream label, so renaming only the PipeWire stream would still show `Final Boss` in that panel.

## Goal

The audio panel, and other mixers that read the stream name, show `Final Boss Player`.

## Non-goals

- Changing Omarchy’s audio panel
- A settings control for the stream name
- Renaming the `finalbossd` binary, systemd unit, or MPRIS bus name

## Behavior

The playback stream uses these PipeWire properties:

- `application.name`: `Final Boss Player`
- `node.description`: `Final Boss Player`
- `media.name`: `Final Boss Player`

`finalbossd` sets `PIPEWIRE_ALSA` to those properties at process start, before threads start and before audio opens. An existing `PIPEWIRE_ALSA` value stays in place.

The installed user unit sets the same `PIPEWIRE_ALSA` value so the service has the name even before the daemon’s own startup path runs.

MPRIS `Identity` is `Final Boss Player`.

## Verification

- Unit tests cover the PipeWire property string, leaving an existing `PIPEWIRE_ALSA` value alone, and the MPRIS identity.
- After the daemon restarts and playback starts, `pactl list sink-inputs` shows `application.name = "Final Boss Player"`.
