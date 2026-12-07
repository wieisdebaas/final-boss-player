pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import qs.Commons
import qs.Commons as Commons
import "ink.js" as Ink

// Right-click menu for one track. Play, open its artist / album / genre,
// show the file, copy its path, or permanently delete it from disk.
Item {
  id: root

  property var service: null
  property var menuTrack: null
  property bool deleting: false

  signal playRequested(var track)

  readonly property bool playingThis: !!(service && service.playing && service.track && menuTrack
    && Number(service.track.id) === Number(menuTrack.id))
  readonly property string playLabel: playingThis ? "Pause" : "Play"

  function show(track) {
    menuTrack = track
    menu.popup()
  }

  function pathOf(track) {
    return track && track.path ? String(track.path) : ""
  }

  function hasArtist(track) {
    return !!(track && track.artist && track.artist_id !== undefined && track.artist_id !== null)
  }

  function hasAlbum(track) {
    return !!(track && track.album && track.album_id !== undefined && track.album_id !== null)
  }

  function hasGenre(track) {
    return !!(track && track.genre && String(track.genre).trim() !== "")
  }

  function flash(message) {
    toast.message = message
    toast.open()
    toastTimer.restart()
  }

  function copyPath() {
    var path = pathOf(menuTrack)
    if (path === "") return
    copyBuffer.text = path
    copyBuffer.selectAll()
    copyBuffer.copy()
    flash("Copied the file path")
  }

  function reveal() {
    if (!service || !menuTrack) return
    var track = menuTrack
    service.revealTrack(Number(track.id), function(ok, result, error) {
      if (!ok) root.flash(error || "Could not open the folder")
    })
  }

  function askDelete() {
    if (deleting) return
    confirm.track = menuTrack
    confirm.failure = ""
    confirm.open()
  }

  function commitDelete() {
    if (deleting || !service || !confirm.track) return
    deleting = true
    var track = confirm.track
    var title = String(track.title || "this song")
    service.deleteTrack(Number(track.id), function(ok, result, error) {
      root.deleting = false
      if (!ok) {
        confirm.failure = error || "Could not delete that file"
        return
      }
      confirm.close()
      if (result && result.deleted === false)
        root.flash("That file was already gone. Removed it from the library.")
      else
        root.flash("Deleted " + title)
    })
  }

  component RowAction: MenuItem {
    id: action

    property bool danger: false

    implicitHeight: visible ? 34 : 0
    leftPadding: 14
    rightPadding: 14

    contentItem: Text {
      text: action.text
      color: action.danger ? "#d35b52" : Ink.title(Commons.Color.foreground, Commons.Color.background)
      font.pixelSize: 13
      verticalAlignment: Text.AlignVCenter
      elide: Text.ElideRight
    }

    background: Rectangle {
      color: action.highlighted
        ? Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.1)
        : "transparent"
    }
  }

  Menu {
    id: menu

    implicitWidth: 220
    closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside

    background: Rectangle {
      color: Commons.Color.background
      radius: 8
      border.width: 1
      border.color: Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.18)
    }

    RowAction {
      text: root.playLabel
      onTriggered: if (root.menuTrack) root.playRequested(root.menuTrack)
    }
    RowAction {
      text: "Go to artist"
      visible: root.hasArtist(root.menuTrack)
      onTriggered: if (root.service) root.service.openArtistFromTrack(root.menuTrack)
    }
    RowAction {
      text: "Go to album"
      visible: root.hasAlbum(root.menuTrack)
      onTriggered: if (root.service) root.service.openAlbumFromTrack(root.menuTrack)
    }
    RowAction {
      text: "Go to genre"
      visible: root.hasGenre(root.menuTrack)
      onTriggered: if (root.service) root.service.openGenreFromTrack(root.menuTrack)
    }
    MenuSeparator {
      contentItem: Rectangle {
        implicitHeight: 1
        color: Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.15)
      }
    }
    RowAction {
      text: "Show in folder"
      visible: root.pathOf(root.menuTrack) !== ""
      onTriggered: root.reveal()
    }
    RowAction {
      text: "Copy file path"
      visible: root.pathOf(root.menuTrack) !== ""
      onTriggered: root.copyPath()
    }
    MenuSeparator {
      contentItem: Rectangle {
        implicitHeight: 1
        color: Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.15)
      }
    }
    RowAction {
      text: "Delete from disk"
      danger: true
      onTriggered: root.askDelete()
    }
  }

  Dialog {
    id: confirm

    parent: Overlay.overlay
    modal: true
    anchors.centerIn: parent
    width: 420
    padding: 18
    standardButtons: Dialog.NoButton
    closePolicy: Popup.CloseOnEscape

    property var track: null
    property string failure: ""

    background: Rectangle {
      color: Commons.Color.background
      radius: 12
      border.width: 1
      border.color: Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.18)
    }

    header: Item { height: 0 }

    contentItem: Column {
      spacing: 14

      Text {
        width: confirm.availableWidth
        color: Ink.title(Commons.Color.foreground, Commons.Color.background)
        font.pixelSize: 16
        font.bold: true
        text: confirm.failure !== "" ? "Could not delete" : "Delete from disk"
      }

      Text {
        width: confirm.availableWidth
        wrapMode: Text.Wrap
        color: Ink.meta(Commons.Color.foreground, Commons.Color.background)
        font.pixelSize: 13
        textFormat: Text.PlainText
        text: {
          if (confirm.failure !== "") return confirm.failure
          var title = confirm.track && confirm.track.title
            ? String(confirm.track.title) : "this song"
          var path = root.pathOf(confirm.track)
          return "Permanently delete \u201c" + title + "\u201d? The file is removed from disk. This cannot be undone."
            + (path !== "" ? "\n\n" + path : "")
        }
      }

      Row {
        spacing: 8
        layoutDirection: Qt.RightToLeft

        Rectangle {
          visible: confirm.failure === ""
          width: deleteLabel.implicitWidth + 28
          height: 34
          radius: 17
          opacity: root.deleting ? 0.5 : 1
          color: deleteArea.pressed ? "#9d3b34" : deleteArea.containsMouse ? "#c4564a" : "#b4473e"

          Text {
            id: deleteLabel
            anchors.centerIn: parent
            color: "white"
            font.pixelSize: 13
            font.bold: true
            text: "Delete"
          }

          MouseArea {
            id: deleteArea
            anchors.fill: parent
            hoverEnabled: true
            enabled: !root.deleting
            cursorShape: Qt.PointingHandCursor
            onClicked: root.commitDelete()
          }
        }

        PillButton {
          filled: false
          label: confirm.failure !== "" ? "Close" : "Cancel"
          onClicked: confirm.close()
        }
      }
    }
  }

  Popup {
    id: toast

    parent: Overlay.overlay
    modal: false
    padding: 12
    closePolicy: Popup.NoAutoClose
    property string message: ""

    x: parent ? Math.max(12, (parent.width - width) / 2) : 0
    y: parent ? parent.height - height - 24 : 0

    background: Rectangle {
      color: Commons.Color.background
      radius: 8
      border.width: 1
      border.color: Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.2)
    }

    contentItem: Text {
      textFormat: Text.PlainText
      text: toast.message
      color: Ink.title(Commons.Color.foreground, Commons.Color.background)
      font.pixelSize: 13
    }

    Timer {
      id: toastTimer
      interval: 2800
      onTriggered: toast.close()
    }
  }

  TextEdit {
    id: copyBuffer
    visible: false
  }
}
