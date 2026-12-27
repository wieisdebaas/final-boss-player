pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import Quickshell
import qs.Commons
import qs.Commons as Commons
import "ink.js" as Ink

// Music folders: add (starts a scan), remove, rescan.
Item {
  id: root

  property var service: null

  property string statusText: ""
  property bool statusIsError: false

  readonly property var scan: service ? service.playerState.scan : null
  readonly property string scanText: {
    if (!scan) return ""
    var done = Number(scan.scanned) || 0
    var total = Number(scan.total) || 0
    if (scan.scanning) return "Scanning\u2026 " + done + (total > 0 ? " / " + total : "")
    return "Last scan indexed " + done + " files"
  }
  readonly property string metadataText: {
    var meta = root.service && root.service.playerState ? root.service.playerState.metadata : null
    if (!meta) return ""
    var looked = Number(meta.looked) || 0
    var total = Number(meta.total) || 0
    if (meta.looking) return "Looking up metadata\u2026 " + looked + " / " + total
    if (total > 0) return "Metadata lookup finished (" + total + " albums)"
    return ""
  }

  function editingInput() {
    if (portInput.activeFocus) return portInput
    return pathInput
  }

  readonly property int savedCastPort: root.service ? Number(root.service.castPort) || 0 : 0
  readonly property string firewallCommand: savedCastPort > 0
    ? "sudo ufw allow in proto tcp from 192.168.0.0/16 to any port " + savedCastPort + " comment 'final-boss-cast'"
    : ""

  function syncCastPort() {
    if (portInput.activeFocus) return
    portInput.text = root.savedCastPort > 0 ? String(root.savedCastPort) : ""
  }

  function submitCastPort() {
    if (!service) return
    service.setCastPort(portInput.text.trim(), function(ok, result, error) {
      root.report(ok, error, ok
        ? (portInput.text.trim() === "" ? "Cast turned off" : "Cast port saved")
        : "Request failed")
      if (ok) root.syncCastPort()
    })
  }

  onSavedCastPortChanged: syncCastPort()
  Component.onCompleted: syncCastPort()

  function report(ok, error, success) {
    statusIsError = !ok
    statusText = ok ? success : String(error || "Request failed")
  }

  function scrollBy(delta) {
    var maxY = Math.max(0, flick.contentHeight - flick.height)
    flick.contentY = Math.max(0, Math.min(maxY, flick.contentY + delta))
  }

  function scrollTo(top) {
    flick.contentY = top ? 0 : Math.max(0, flick.contentHeight - flick.height)
  }

  readonly property int scrollPage: Math.max(48, Math.floor(flick.height * 0.9))
  // One width for every settings action, so the pills share a right-hand column.
  // The form stays a fixed column, the same 420 the playback bar uses, plus that
  // button. It does not stretch to the page edge.
  readonly property int actionGap: 12
  readonly property int actionWidth: actionMeasure.implicitWidth + 28
  readonly property int fieldWidth: 420
  readonly property int formWidth: fieldWidth + actionGap + actionWidth

  function submitFolder() {
    var path = pathInput.text.trim()
    if (path === "") return
    // The daemon canonicalizes paths but does not expand "~".
    var home = String(Quickshell.env("HOME") || "")
    if (home !== "" && (path === "~" || path.indexOf("~/") === 0))
      path = home + path.substring(1)
    if (!service) return
    service.addFolder(path, function(ok, result, error) {
      root.report(ok, error, ok && result && result.path
        ? "Added " + result.path : "Folder added")
      if (ok) pathInput.text = ""
    })
  }

  Text {
    id: actionMeasure
    visible: false
    font.pixelSize: 13
    font.bold: true
    text: "Same volume off"
  }

  // Checkbox label on top, quiet hint underneath, matching Playback.
  component SettingCheck: Column {
    id: check
    property string label: ""
    property string hint: ""
    property bool checked: false
    property bool enabled: true
    signal toggled()

    spacing: 4
    opacity: enabled ? 1 : 0.4

    Item {
      width: box.width + labelText.implicitWidth + 8
      height: 22

      Rectangle {
        id: box
        width: 18
        height: 18
        anchors.verticalCenter: parent.verticalCenter
        radius: 3
        border.width: 1
        border.color: Commons.Color.accent
        color: check.checked ? Commons.Color.accent : "transparent"
        Text {
          anchors.centerIn: parent
          visible: check.checked
          text: "\u2713"
          color: Commons.Color.background
          font.pixelSize: 12
        }
      }
      Text {
        id: labelText
        anchors.left: box.right
        anchors.leftMargin: 8
        anchors.verticalCenter: parent.verticalCenter
        color: Ink.title(Commons.Color.foreground, Commons.Color.background)
        font.pixelSize: 13
        text: check.label
      }
      MouseArea {
        anchors.fill: parent
        enabled: check.enabled
        cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
        onClicked: check.toggled()
      }
    }

    Text {
      width: parent.width
      leftPadding: 26
      wrapMode: Text.Wrap
      color: Ink.quiet(Commons.Color.foreground, Commons.Color.background)
      font.pixelSize: 12
      text: check.hint
    }
  }

  Flickable {
    id: flick
    anchors.fill: parent
    clip: true
    contentWidth: width
    contentHeight: column.y + column.implicitHeight + 20
    boundsBehavior: Flickable.StopAtBounds
    ScrollBar.vertical: ScrollBar {
      policy: ScrollBar.AsNeeded
      width: 10
      contentItem: Rectangle {
        implicitWidth: 6
        radius: 3
        color: Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b,
                       parent.hovered || parent.pressed ? 0.45 : 0.28)
      }
    }

    Column {
    id: column
    x: 20
    y: 20
    width: flick.width - 40
    spacing: 16

    Row {
      width: parent.width
      spacing: 12
      Text {
        width: Math.max(0, parent.width - viewToggle.width - 12)
        height: viewToggle.height
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
        color: Ink.title(Commons.Color.foreground, Commons.Color.background)
        font.pixelSize: 20
        font.bold: true
        text: "Settings"
      }
      ViewToggle {
        id: viewToggle
        service: root.service
      }
    }

    Text {
      color: Ink.meta(Commons.Color.foreground, Commons.Color.background)
      font.pixelSize: 12
      text: root.service && root.service.connected
        ? "Connected to finalbossd"
        : "finalbossd is not running \u2014 start it, then reconnect."
    }

    Item {
      visible: !!(root.service && !root.service.connected)
      width: Math.min(root.formWidth, parent.width)
      height: visible ? reconnectButton.height : 0
      PillButton {
        id: reconnectButton
        anchors.right: parent.right
        width: root.actionWidth
        label: "Reconnect"
        onClicked: root.service.reconnect()
      }
    }

    Text {
      color: Ink.title(Commons.Color.foreground, Commons.Color.background)
      font.pixelSize: 14
      font.bold: true
      text: "Playback"
    }

    Row {
      width: Math.min(root.formWidth, parent.width)
      spacing: root.actionGap
      Text {
        width: Math.max(0, parent.width - root.actionWidth - root.actionGap)
        anchors.verticalCenter: parent.verticalCenter
        wrapMode: Text.Wrap
        color: Ink.quiet(Commons.Color.foreground, Commons.Color.background)
        font.pixelSize: 12
        text: "Play each song at a similar loudness. The volume slider still sets the overall level."
      }
      PillButton {
        id: sameVolume
        width: root.actionWidth
        filled: !!(root.service && root.service.normalize)
        label: root.service && root.service.normalize ? "Same volume on" : "Same volume off"
        enabled: !!(root.service && root.service.connected)
        onClicked: if (root.service) root.service.setNormalize(!root.service.normalize)
      }
    }

    Text {
      color: Ink.title(Commons.Color.foreground, Commons.Color.background)
      font.pixelSize: 14
      font.bold: true
      text: "Cast"
    }

    Text {
      width: Math.min(root.formWidth, parent.width)
      wrapMode: Text.Wrap
      color: Ink.quiet(Commons.Color.foreground, Commons.Color.background)
      font.pixelSize: 12
      text: "Cast stays off until you save a port. The speaker downloads the song from this computer on that port."
    }

    Row {
      width: Math.min(root.formWidth, parent.width)
      spacing: root.actionGap
      Rectangle {
        width: Math.max(0, parent.width - root.actionWidth - root.actionGap)
        height: 34
        radius: 6
        color: Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.08)
        border.width: portInput.activeFocus ? 1 : 0
        border.color: Commons.Color.accent
        TextInput {
          id: portInput
          anchors.fill: parent
          anchors.leftMargin: 10
          anchors.rightMargin: 10
          verticalAlignment: TextInput.AlignVCenter
          color: Ink.title(Commons.Color.foreground, Commons.Color.background)
          font.pixelSize: 13
          clip: true
          selectByMouse: true
          inputMethodHints: Qt.ImhDigitsOnly
          onAccepted: root.submitCastPort()
          onActiveFocusChanged: if (root.service) root.service.setTextEditing(activeFocus)
          Text {
            anchors.fill: parent
            verticalAlignment: Text.AlignVCenter
            color: Ink.quiet(Commons.Color.foreground, Commons.Color.background)
            font.pixelSize: 13
            visible: portInput.text === "" && !portInput.activeFocus
            text: "1024–65535"
          }
        }
      }
      PillButton {
        width: root.actionWidth
        label: "Save"
        enabled: !!(root.service && root.service.connected)
        onClicked: root.submitCastPort()
      }
    }

    TextInput {
      visible: root.firewallCommand !== ""
      width: Math.min(root.formWidth, parent.width)
      height: visible ? implicitHeight : 0
      readOnly: true
      selectByMouse: true
      wrapMode: TextInput.Wrap
      color: Ink.meta(Commons.Color.foreground, Commons.Color.background)
      font.pixelSize: 12
      text: root.firewallCommand
    }

    Text {
      color: Ink.title(Commons.Color.foreground, Commons.Color.background)
      font.pixelSize: 14
      font.bold: true
      text: "Music folders"
    }

    Row {
      width: Math.min(root.formWidth, parent.width)
      spacing: root.actionGap
      Rectangle {
        width: Math.max(0, parent.width - root.actionWidth - root.actionGap)
        height: 34
        radius: 6
        color: Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.08)
        border.width: pathInput.activeFocus ? 1 : 0
        border.color: Commons.Color.accent
        TextInput {
          id: pathInput
          anchors.fill: parent
          anchors.leftMargin: 10
          anchors.rightMargin: 10
          verticalAlignment: TextInput.AlignVCenter
          color: Ink.title(Commons.Color.foreground, Commons.Color.background)
          font.pixelSize: 13
          clip: true
          selectByMouse: true
          onAccepted: root.submitFolder()
          onActiveFocusChanged: if (root.service) root.service.setTextEditing(activeFocus)
          Text {
            anchors.fill: parent
            verticalAlignment: Text.AlignVCenter
            color: Ink.quiet(Commons.Color.foreground, Commons.Color.background)
            font.pixelSize: 13
            visible: pathInput.text === "" && !pathInput.activeFocus
            text: "/path/to/Music"
          }
        }
      }
      PillButton {
        width: root.actionWidth
        label: "Add folder"
        enabled: !!(root.service && root.service.connected)
        onClicked: root.submitFolder()
      }
    }

    Repeater {
      model: root.service ? root.service.folders : []
      delegate: Row {
        id: folderRow
        required property var modelData
        width: Math.min(root.formWidth, column.width)
        spacing: root.actionGap
        Text {
          anchors.verticalCenter: parent.verticalCenter
          width: Math.max(0, parent.width - root.actionWidth - root.actionGap)
          elide: Text.ElideMiddle
          color: Ink.title(Commons.Color.foreground, Commons.Color.background)
          font.pixelSize: 13
          textFormat: Text.PlainText
          text: String(folderRow.modelData)
        }
        PillButton {
          width: root.actionWidth
          filled: false
          label: "Remove"
          onClicked: root.service.removeFolder(String(folderRow.modelData),
            function(ok, result, error) {
              root.report(ok, error, "Removed folder")
            })
        }
      }
    }

    SettingCheck {
      width: Math.min(root.formWidth, parent.width)
      label: "Update metadata while scanning"
      hint: "Fill missing genre and album art from MusicBrainz, and write empty tags into your files."
      checked: !!(root.service && root.service.updateMetadata)
      enabled: !!(root.service && root.service.connected)
      onToggled: if (root.service)
        root.service.setUpdateMetadata(!root.service.updateMetadata)
    }

    SettingCheck {
      width: Math.min(root.formWidth, parent.width)
      visible: !!(root.service && root.service.updateMetadata)
      label: "Force overwrite tags"
      hint: "Replace existing genre and cover tags on disk with MusicBrainz results."
      checked: !!(root.service && root.service.forceOverwriteTags)
      enabled: !!(root.service && root.service.connected && root.service.updateMetadata)
      onToggled: if (root.service)
        root.service.setForceOverwriteTags(!root.service.forceOverwriteTags)
    }

    Row {
      id: rescanRow
      width: Math.min(root.formWidth, parent.width)
      spacing: root.actionGap
      Text {
        width: Math.max(0, rescanRow.width - root.actionWidth - root.actionGap)
        anchors.verticalCenter: parent.verticalCenter
        wrapMode: Text.Wrap
        color: Ink.meta(Commons.Color.foreground, Commons.Color.background)
        font.pixelSize: 12
        text: root.metadataText !== ""
          ? root.scanText + "  \u00B7  " + root.metadataText
          : root.scanText
      }
      PillButton {
        width: root.actionWidth
        filled: false
        label: "Rescan"
        enabled: !!(root.service && root.service.connected && !root.service.scanning)
        onClicked: if (root.service) root.service.rescan(false, function(ok, result, error) {
          root.report(ok, error, "Rescan started")
        })
      }
    }

    Text {
      visible: root.statusText !== ""
      width: Math.min(root.formWidth, parent.width)
      wrapMode: Text.Wrap
      color: root.statusIsError ? Commons.Color.urgent : Ink.meta(Commons.Color.foreground, Commons.Color.background)
      font.pixelSize: 12
      textFormat: Text.PlainText
      text: root.statusText
    }

    KeyboardHelp {
      width: parent.width
    }
    }
  }
}
