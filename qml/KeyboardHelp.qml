pragma ComponentBehavior: Bound
import QtQuick
import qs.Commons
import qs.Commons as Commons
import "ink.js" as Ink

// Keyboard reference shown at the bottom of Settings.
Column {
  id: root

  spacing: 14
  readonly property int columnGap: 28

  readonly property var groups: [
    {
      title: "Playback",
      rows: [
        { keys: "Space", action: "Play or pause" },
        { keys: "Ctrl+Left, Ctrl+P", action: "Previous track" },
        { keys: "Ctrl+Right, Ctrl+N", action: "Next track" },
        { keys: "Shift+Left", action: "Seek back 5 seconds" },
        { keys: "Shift+Right", action: "Seek forward 5 seconds" },
        { keys: "Ctrl+Up", action: "Volume up" },
        { keys: "Ctrl+Down", action: "Volume down" },
        { keys: "Ctrl+M", action: "Mute" },
        { keys: "Ctrl+S", action: "Toggle shuffle" },
        { keys: "Ctrl+R", action: "Toggle Cast. Up / Down choose a device, Enter selects it" },
        { keys: "Ctrl+F", action: "Open Search and select the query" },
        { keys: "Ctrl+L", action: "List view" },
        { keys: "Ctrl+T", action: "Tiles view" },
        { keys: "Ctrl+C", action: "Center the playing song in its list" },
        { keys: "Escape", action: "Close the player" }
      ]
    },
    {
      title: "Sidebar and lists",
      rows: [
        { keys: "Tab", action: "Switch the highlight between the sidebar and the list" },
        { keys: "Shift+Tab", action: "Switch the highlight the other way" },
        { keys: "Up / Down", action: "Previous or next row" },
        { keys: "Left / Right", action: "Previous or next cover, while tile view is on" },
        { keys: "Page Up", action: "Jump up one screen" },
        { keys: "Page Down", action: "Jump down one screen" },
        { keys: "Ctrl+Home", action: "First item in the highlighted menu or list" },
        { keys: "Ctrl+End", action: "Last item in the highlighted menu or list" },
        { keys: "Enter", action: "In Search, highlight the first result. On a result, play it. Otherwise open the menu page, album, or artist" }
      ]
    }
  ]

  Text {
    width: root.width
    color: Ink.title(Commons.Color.foreground, Commons.Color.background)
    font.pixelSize: 14
    font.bold: true
    text: "Keyboard shortcuts"
  }

  Text {
    width: root.width
    wrapMode: Text.Wrap
    color: Ink.meta(Commons.Color.foreground, Commons.Color.background)
    font.pixelSize: 12
    text: "Volume, seek, previous, next, play, mute, shuffle, and Cast also work in the mini-player while it is open. Ctrl+O opens the full player."
  }

  Row {
    width: root.width
    spacing: root.columnGap

    Repeater {
      model: root.groups
      delegate: Column {
        id: group
        required property var modelData
        readonly property int columnWidth: Math.floor((root.width - root.columnGap) / 2)
        width: columnWidth
        spacing: 8

        // Longest key in this list, so the action text shares one left edge.
        readonly property int keyNatural: Math.ceil(keyMeasure.implicitWidth + 14)
        readonly property bool inlineActions: keyNatural + 12 + 72 <= columnWidth
        readonly property int keyColumn: inlineActions ? keyNatural : columnWidth

        Text {
          id: keyMeasure
          visible: false
          font.pixelSize: 12
          font.family: "monospace"
          text: {
            var rows = group.modelData.rows
            var longest = ""
            for (var i = 0; i < rows.length; ++i) {
              var keys = String(rows[i].keys)
              if (keys.length > longest.length) longest = keys
            }
            return longest
          }
        }

        Text {
          color: Ink.title(Commons.Color.foreground, Commons.Color.background)
          font.pixelSize: 13
          font.bold: true
          text: group.modelData.title
        }

        Repeater {
          model: group.modelData.rows
          delegate: Item {
            id: line
            required property var modelData
            width: group.width
            height: group.inlineActions
                    ? Math.max(24, actionText.implicitHeight)
                    : keyChip.height + 4 + actionText.implicitHeight

            Rectangle {
              id: keyChip
              width: Math.max(28, keyText.implicitWidth + 14)
              height: 24
              radius: 4
              color: Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.08)
              border.width: 1
              border.color: Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.2)

              Text {
                id: keyText
                anchors.centerIn: parent
                color: Ink.title(Commons.Color.foreground, Commons.Color.background)
                font.pixelSize: 12
                font.family: "monospace"
                text: line.modelData.keys
              }
            }

            Text {
              id: actionText
              x: group.inlineActions ? group.keyColumn + 12 : 0
              y: group.inlineActions
                 ? Math.max(0, (parent.height - implicitHeight) / 2)
                 : keyChip.height + 4
              width: group.inlineActions ? Math.max(0, parent.width - x) : parent.width
              wrapMode: Text.Wrap
              color: Ink.title(Commons.Color.foreground, Commons.Color.background)
              font.pixelSize: 13
              text: line.modelData.action
            }
          }
        }
      }
    }
  }
}
