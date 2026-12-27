pragma ComponentBehavior: Bound
import QtQuick
import qs.Commons
import qs.Commons as Commons
import "ink.js" as Ink

// Device list for a Cast session. "This computer" is always present.
Column {
  id: root

  property var service: null
  property int keyboardIndex: 0
  signal chosen()
  signal dismissed()

  spacing: 2
  width: 220
  focus: true

  readonly property bool casting: !!(service && service.casting)
  readonly property string currentId: service && service.castDeviceId ? String(service.castDeviceId) : ""
  readonly property var devices: service && service.castDevices ? service.castDevices : []
  readonly property int rowCount: 1 + devices.length

  function choose(id) {
    if (root.service) root.service.castTo(id)
    root.chosen()
  }

  function clampIndex() {
    keyboardIndex = Math.max(0, Math.min(rowCount - 1, keyboardIndex))
  }

  function resetHighlight() {
    keyboardIndex = 0
    if (casting && currentId !== "") {
      for (var i = 0; i < devices.length; ++i) {
        if (String(devices[i].id || "") === currentId) {
          keyboardIndex = i + 1
          break
        }
      }
    }
    clampIndex()
  }

  function move(dy) {
    keyboardIndex = Math.max(0, Math.min(rowCount - 1, keyboardIndex + dy))
  }

  function activate() {
    if (keyboardIndex <= 0) {
      choose("")
      return
    }
    var device = devices[keyboardIndex - 1]
    if (device) choose(String(device.id || ""))
  }

  onDevicesChanged: clampIndex()
  onVisibleChanged: if (visible) {
    resetHighlight()
    forceActiveFocus()
  }

  Keys.onPressed: function(event) {
    if ((event.modifiers & Qt.ControlModifier) && event.key === Qt.Key_R) {
      root.dismissed()
      event.accepted = true
      return
    }
    if (event.key === Qt.Key_Up) {
      move(-1)
      event.accepted = true
      return
    }
    if (event.key === Qt.Key_Down) {
      move(1)
      event.accepted = true
      return
    }
    if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
      activate()
      event.accepted = true
    }
  }

  CastRow {
    width: root.width
    text: "This computer"
    marked: !root.casting
    highlighted: root.keyboardIndex === 0
    onClicked: root.choose("")
  }

  Text {
    width: root.width
    visible: !!(root.service && root.service.castLooking)
    leftPadding: 10
    rightPadding: 10
    topPadding: 6
    bottomPadding: 6
    color: Ink.meta(Commons.Color.foreground, Commons.Color.background)
    font.pixelSize: 12
    text: "Looking for Cast devices…"
  }

  Repeater {
    model: root.devices
    delegate: CastRow {
      required property var modelData
      required property int index
      width: root.width
      text: modelData.name ? String(modelData.name) : "Cast device"
      marked: root.casting && String(modelData.id || "") === root.currentId
      highlighted: root.keyboardIndex === index + 1
      onClicked: root.choose(String(modelData.id || ""))
    }
  }

  Text {
    width: root.width
    visible: !!root.service && root.service.errorMessage !== ""
    leftPadding: 10
    rightPadding: 10
    topPadding: 6
    bottomPadding: 6
    color: Commons.Color.urgent
    font.pixelSize: 12
    wrapMode: Text.WordWrap
    textFormat: Text.PlainText
    text: root.service ? root.service.errorMessage : ""
  }

  Text {
    width: root.width
    visible: !!root.service && !root.service.castLooking
      && root.service.errorMessage === ""
      && root.devices.length === 0
    leftPadding: 10
    rightPadding: 10
    topPadding: 6
    bottomPadding: 6
    color: Ink.meta(Commons.Color.foreground, Commons.Color.background)
    font.pixelSize: 12
    wrapMode: Text.WordWrap
    text: "No Cast device found"
  }

  component CastRow: Item {
    id: row
    property string text: ""
    property bool marked: false
    property bool highlighted: false
    signal clicked()
    height: label.implicitHeight + 12
    width: 220

    Rectangle {
      anchors.fill: parent
      radius: 6
      color: area.containsMouse || row.marked || row.highlighted
        ? Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.1)
        : "transparent"
      border.width: row.highlighted ? 1 : 0
      border.color: Commons.Color.accent
    }

    Text {
      id: label
      anchors.left: parent.left
      anchors.right: parent.right
      anchors.verticalCenter: parent.verticalCenter
      anchors.leftMargin: 10
      anchors.rightMargin: 10
      elide: Text.ElideRight
      color: row.marked
        ? Commons.Color.accent
        : Ink.title(Commons.Color.foreground, Commons.Color.background)
      font.pixelSize: 13
      textFormat: Text.PlainText
      text: row.text
    }

    MouseArea {
      id: area
      anchors.fill: parent
      hoverEnabled: true
      cursorShape: Qt.PointingHandCursor
      onClicked: row.clicked()
    }
  }
}
