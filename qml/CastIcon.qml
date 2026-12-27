import QtQuick

// The Cast mark from the linked icon: an open screen and three signal arcs.
Canvas {
  id: root

  property color color: "white"

  onColorChanged: requestPaint()
  onWidthChanged: requestPaint()
  onHeightChanged: requestPaint()
  Component.onCompleted: requestPaint()

  onPaint: {
    var ctx = getContext("2d")
    ctx.reset()
    ctx.clearRect(0, 0, width, height)

    var s = Math.min(width, height)
    var line = Math.max(1.15, s * 0.075)
    var inset = line * 0.7
    var left = (width - s) / 2 + inset
    var top = (height - s) / 2 + inset
    var box = s - inset * 2
    var radius = Math.max(1.4, s * 0.12)
    var right = left + box
    var bottom = top + box

    ctx.strokeStyle = root.color
    ctx.lineWidth = line
    ctx.lineCap = "round"
    ctx.lineJoin = "round"

    // Screen, open at the lower-left corner where the waves sit.
    ctx.beginPath()
    ctx.moveTo(left, top + box * 0.36)
    ctx.lineTo(left, top + radius)
    ctx.arcTo(left, top, left + radius, top, radius)
    ctx.lineTo(right - radius, top)
    ctx.arcTo(right, top, right, top + radius, radius)
    ctx.lineTo(right, bottom - radius)
    ctx.arcTo(right, bottom, right - radius, bottom, radius)
    ctx.lineTo(left + box * 0.64, bottom)
    ctx.stroke()

    var ox = left + line * 0.15
    var oy = bottom - line * 0.15
    ctx.beginPath()
    ctx.arc(ox, oy, box * 0.16, -Math.PI / 2, 0)
    ctx.stroke()
    ctx.beginPath()
    ctx.arc(ox, oy, box * 0.30, -Math.PI / 2, 0)
    ctx.stroke()
    ctx.beginPath()
    ctx.arc(ox, oy, box * 0.44, -Math.PI / 2, 0)
    ctx.stroke()
  }
}
