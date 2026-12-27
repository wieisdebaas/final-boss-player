# Audio Stream Name Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Show `Final Boss Player` as the playback stream name in Omarchy’s audio panel.

**Architecture:** `finalbossd` names its PipeWire ALSA client at process start through `PIPEWIRE_ALSA`. The systemd unit sets the same value. MPRIS identity uses the same display name so Omarchy’s stream matcher does not replace it.

**Tech Stack:** Rust daemon, PipeWire ALSA plugin, systemd user unit

## Global Constraints

- Display name is exactly `Final Boss Player`
- Do not change Omarchy’s audio panel
- Do not rename the `finalbossd` binary, systemd unit, or MPRIS bus name
- Leave an existing `PIPEWIRE_ALSA` value alone
- Set `PIPEWIRE_ALSA` before threads start and before audio opens

---

### Task 1: PipeWire ALSA client name

**Files:**
- Create: `daemon/src/audio_name.rs`
- Modify: `daemon/src/main.rs`
- Test: `daemon/src/audio_name.rs`

**Interfaces:**
- Produces: `audio_name::CLIENT_NAME`, `audio_name::pipewire_alsa_props()`, `audio_name::pipewire_alsa_value(existing)`, `audio_name::apply_to_process()`

- [ ] **Step 1: Write the failing tests**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn props_name_the_player() {
        let props = pipewire_alsa_props();
        assert!(props.contains("application.name=\"Final Boss Player\""));
        assert!(props.contains("node.description=\"Final Boss Player\""));
        assert!(props.contains("media.name=\"Final Boss Player\""));
    }

    #[test]
    fn missing_pipewire_alsa_gets_the_player_name() {
        assert_eq!(pipewire_alsa_value(None).as_deref(), Some(pipewire_alsa_props().as_str()));
    }

    #[test]
    fn existing_pipewire_alsa_is_left_alone() {
        assert_eq!(pipewire_alsa_value(Some("{ application.name=custom }")), None);
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test --manifest-path daemon/Cargo.toml --lib audio_name`
Expected: FAIL because `audio_name` is missing

- [ ] **Step 3: Write minimal implementation**

Create `daemon/src/audio_name.rs` with the property string and apply helper. Call `audio_name::apply_to_process()` at the start of `main`, before the Tokio runtime starts.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --manifest-path daemon/Cargo.toml --lib audio_name`
Expected: PASS

### Task 2: MPRIS identity

**Files:**
- Modify: `daemon/src/mpris.rs`
- Test: `daemon/src/mpris.rs`

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn identity_is_the_player_display_name() {
    assert_eq!(IDENTITY, "Final Boss Player");
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --manifest-path daemon/Cargo.toml --lib identity_is_the_player_display_name`
Expected: FAIL because identity is still `Final Boss`

- [ ] **Step 3: Set identity to `Final Boss Player`**

- [ ] **Step 4: Run test to verify it passes**

### Task 3: systemd unit and live check

**Files:**
- Modify: `systemd/finalbossd.service`
- Modify: `docs/MANUAL.md`

- [ ] **Step 1: Add `PIPEWIRE_ALSA` to the unit**
- [ ] **Step 2: Note the audio-panel name in the manual**
- [ ] **Step 3: Run `cargo test` and `cargo clippy --all-targets -- -D warnings` in `daemon/`**
- [ ] **Step 4: Reinstall/restart the daemon and confirm `application.name` with `pactl`**
