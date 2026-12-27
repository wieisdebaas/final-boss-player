pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import qs.Commons
import qs.Commons as Commons
import "ink.js" as Ink

// Round transport control. `primary` is the filled play disc; `active` is the
// same fill used when shuffle is on.
Item {
  id: root

  property string glyph: ""
  property bool primary: false
  property bool active: false
  property bool enabled: true
  property int diameter: 36
  property int glyphOffset: 0
  property string tip: ""

  readonly property color glyphColor: (root.primary || root.active)
    ? Commons.Color.background
    : (area.containsMouse
      ? Commons.Color.accent
      : Ink.title(Commons.Color.foreground, Commons.Color.background))

  signal clicked()

  width: diameter
  height: diameter
  implicitWidth: diameter
  implicitHeight: diameter
  opacity: enabled ? 1 : 0.4

  Rectangle {
    id: disc
    anchors.fill: parent
    radius: width / 2
    color: {
      var filled = root.primary || root.active
      if (filled) {
        if (area.pressed) return Qt.darker(Commons.Color.accent, 1.25)
        if (area.containsMouse) return Qt.lighter(Commons.Color.accent, 1.12)
        return Commons.Color.accent
      }
      if (area.pressed)
        return Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.16)
      if (area.containsMouse)
        return Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.1)
      return Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.06)
    }
    border.width: root.primary || root.active ? 0 : 1
    border.color: area.containsMouse
      ? Commons.Color.accent
      : Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.28)

    Behavior on color {
      ColorAnimation { duration: 120 }
    }

    Text {
      anchors.fill: parent
      anchors.leftMargin: root.glyphOffset
      horizontalAlignment: Text.AlignHCenter
      verticalAlignment: Text.AlignVCenter
      color: root.glyphColor
      font.pixelSize: 14
      text: root.glyph
    }
  }

  ToolTip.visible: root.tip !== "" && area.containsMouse
  ToolTip.text: root.tip
  ToolTip.delay: 300

  MouseArea {
    id: area
    z: 1
    anchors.fill: parent
    hoverEnabled: true
    enabled: root.enabled
    cursorShape: Qt.PointingHandCursor
    onClicked: root.clicked()
  }
}
