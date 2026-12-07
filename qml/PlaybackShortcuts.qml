pragma ComponentBehavior: Bound
import QtQuick

// Playback chords for whichever window currently has the keyboard.
// The full player and the mini-player both host this, so the same keys
// work after the panel is closed and only the mini-player is up.
// `player` is the service: toggle, previous, next, seekBy, volumeBy,
// toggleMute, toggleShuffle.
Item {
  id: root

  required property var player
  property bool active: true

  Shortcut {
    sequence: "Space"
    enabled: root.active
    context: Qt.WindowShortcut
    onActivated: if (root.player) root.player.toggle()
  }
  Shortcut {
    sequence: "Ctrl+P"
    enabled: root.active
    context: Qt.WindowShortcut
    onActivated: if (root.player) root.player.previous()
  }
  Shortcut {
    sequence: "Ctrl+N"
    enabled: root.active
    context: Qt.WindowShortcut
    onActivated: if (root.player) root.player.next()
  }
  Shortcut {
    sequence: "Ctrl+Left"
    enabled: root.active
    context: Qt.WindowShortcut
    onActivated: if (root.player) root.player.previous()
  }
  Shortcut {
    sequence: "Ctrl+Right"
    enabled: root.active
    context: Qt.WindowShortcut
    onActivated: if (root.player) root.player.next()
  }
  Shortcut {
    sequence: "Shift+Left"
    enabled: root.active
    context: Qt.WindowShortcut
    onActivated: if (root.player) root.player.seekBy(-5000)
  }
  Shortcut {
    sequence: "Shift+Right"
    enabled: root.active
    context: Qt.WindowShortcut
    onActivated: if (root.player) root.player.seekBy(5000)
  }
  Shortcut {
    sequence: "Ctrl+Up"
    enabled: root.active
    context: Qt.WindowShortcut
    onActivated: if (root.player) root.player.volumeBy(0.05)
  }
  Shortcut {
    sequence: "Ctrl+Down"
    enabled: root.active
    context: Qt.WindowShortcut
    onActivated: if (root.player) root.player.volumeBy(-0.05)
  }
  Shortcut {
    sequence: "Ctrl+M"
    enabled: root.active
    context: Qt.WindowShortcut
    onActivated: if (root.player) root.player.toggleMute()
  }
  Shortcut {
    sequence: "Ctrl+S"
    enabled: root.active
    context: Qt.WindowShortcut
    onActivated: if (root.player) root.player.toggleShuffle()
  }
}
