//! PipeWire/ALSA client name shown in mixers and Omarchy’s audio panel.

/// Name shown for this player in audio mixers.
pub const CLIENT_NAME: &str = "Final Boss Player";

/// `PIPEWIRE_ALSA` properties that name the playback stream.
pub fn pipewire_alsa_props() -> String {
    format!(
        "{{ application.name=\"{CLIENT_NAME}\" node.description=\"{CLIENT_NAME}\" media.name=\"{CLIENT_NAME}\" }}"
    )
}

/// Properties to apply, or `None` when `PIPEWIRE_ALSA` is already set.
pub fn pipewire_alsa_value(existing: Option<&str>) -> Option<String> {
    existing.is_none().then(pipewire_alsa_props)
}

/// Sets `PIPEWIRE_ALSA` when the process does not already have one.
///
/// Call this at process start, before threads spawn and before audio opens.
pub fn apply_to_process() {
    if std::env::var_os("PIPEWIRE_ALSA").is_some() {
        return;
    }
    // SAFETY: `main` calls this before the Tokio runtime and other threads start.
    unsafe {
        std::env::set_var("PIPEWIRE_ALSA", pipewire_alsa_props());
    }
}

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
        assert_eq!(
            pipewire_alsa_value(None).as_deref(),
            Some(pipewire_alsa_props().as_str())
        );
    }

    #[test]
    fn existing_pipewire_alsa_is_left_alone() {
        assert_eq!(
            pipewire_alsa_value(Some("{ application.name=custom }")),
            None
        );
    }
}
