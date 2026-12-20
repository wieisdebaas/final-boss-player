pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "ink.js" as Ink

// Bottom transport bar. Pure view over Service.playerState.
Rectangle {
  id: root

  property var service: null
  // Sidebar width. Song info starts to the right of it, with the page content.
  property int menuWidth: 0

  property string artPath: ""
  property int artAlbumId: -1

  readonly property var snapshot: service ? service.playerState : null
  readonly property real positionMs: snapshot ? Number(snapshot.position_ms) || 0 : 0
  readonly property real durationMs: snapshot && snapshot.duration_ms ? Number(snapshot.duration_ms) : 0
  readonly property real progress: durationMs > 0
    ? Math.max(0, Math.min(1, positionMs / durationMs)) : 0
  readonly property real volume: snapshot ? Math.max(0, Math.min(1, Number(snapshot.volume))) : 0
  readonly property var trackInfo: service ? service.track : null
  readonly property color titleColor: Ink.title(Commons.Color.foreground, Commons.Color.background)
  readonly property color metaColor: Ink.meta(Commons.Color.foreground, Commons.Color.background)
  readonly property color quietColor: Ink.quiet(Commons.Color.foreground, Commons.Color.background)
  readonly property int albumId: trackInfo && trackInfo.album_id !== undefined && trackInfo.album_id !== null
    ? Number(trackInfo.album_id) : -1
  readonly property bool trackHasArt: !!trackInfo && trackInfo.has_art === true && albumId >= 0
  readonly property bool castReady: !!(root.service && root.service.castReady)
  readonly property bool castOpen: castPopup.opened

  function openCast() {
    if (!castReady) return
    if (!(root.service && root.service.connected && root.service.hasMedia)) return
    if (castPopup.opened) castPopup.close()
    else castPopup.open()
  }

  function closeCast() {
    castPopup.close()
  }

  function moveCast(dy) {
    castMenu.move(dy)
  }

  function activateCast() {
    castMenu.activate()
  }

  function placeCastMenu() {
    var overlay = Overlay.overlay
    if (!overlay) return
    var corner = castButton.mapToItem(overlay, castButton.width, 0)
    var top = castButton.mapToItem(overlay, 0, 0)
    var w = castPopup.width > 0 ? castPopup.width : castPopup.implicitWidth
    var h = castPopup.height > 0 ? castPopup.height : castPopup.implicitHeight
    castPopup.x = Math.round(Math.max(8, Math.min(overlay.width - w - 8, corner.x - w)))
    castPopup.y = Math.round(Math.max(8, top.y - h - 6))
  }

  // Keep the footer height fixed; art fits inside this.
  implicitHeight: 72
  color: Qt.darker(Commons.Color.background, 1.15)

  function formatTime(ms) {
    var total = Math.max(0, Math.floor(ms / 1000))
    var minutes = Math.floor(total / 60)
    var seconds = total % 60
    return minutes + ":" + (seconds < 10 ? "0" : "") + seconds
  }

  function volumeGlyph() {
    if (root.volume <= 0.001) return "\u{1F507}"
    if (root.volume < 0.34) return "\u{1F508}"
    if (root.volume < 0.67) return "\u{1F509}"
    return "\u{1F50A}"
  }

  function refreshArt() {
    if (!root.service || !root.service.connected || !root.trackHasArt) {
      artPath = ""
      artAlbumId = -1
      return
    }
    if (albumId === artAlbumId) return
    var requested = albumId
    artAlbumId = requested
    artPath = ""
    root.service.request("get_art", { album_id: requested }, function(ok, result) {
      if (requested !== root.artAlbumId) return
      root.artPath = ok && result && result.path ? String(result.path) : ""
    })
  }

  onAlbumIdChanged: refreshArt()
  onTrackHasArtChanged: refreshArt()
  onCastReadyChanged: if (!castReady) castPopup.close()
  Connections {
    target: root.service
    function onConnectedChanged() {
      if (!root.service || !root.service.connected) {
        root.artPath = ""
        root.artAlbumId = -1
      } else {
        root.refreshArt()
      }
    }
  }
  Component.onCompleted: refreshArt()

  Rectangle {
    anchors.top: parent.top
    anchors.left: parent.left
    anchors.right: parent.right
    height: 1
    color: Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.12)
  }

  Item {
    id: zones
    anchors.left: parent.left
    anchors.right: parent.right
    anchors.verticalCenter: parent.verticalCenter
    anchors.leftMargin: root.menuWidth + 20
    anchors.rightMargin: 16
    height: 56

    readonly property int volumeWidth: 100
    readonly property int castWidth: root.castReady ? 36 : 0
    readonly property int gap: 16
    readonly property int rightWidth: volumeWidth + (root.castReady ? 8 + castWidth : 0)
    readonly property int leftMin: 168
    readonly property int topRowHeight: 36
    readonly property int bottomRowHeight: 16
    readonly property int centerWidth: {
      var side = Math.max(leftMin, rightWidth)
      var centered = width - 2 * (side + gap)
      return Math.max(transportRow.implicitWidth, centered)
    }
    readonly property bool compactMeta: nowPlaying.width < 220

    Item {
      id: nowPlaying
      anchors.left: parent.left
      anchors.right: transport.left
      anchors.rightMargin: zones.gap
      anchors.top: parent.top
      anchors.bottom: parent.bottom

      Rectangle {
        id: art
        width: 48
        height: 48
        radius: 4
        anchors.left: parent.left
        anchors.verticalCenter: parent.verticalCenter
        color: Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.08)
        clip: true

      SizedImage {
        anchors.fill: parent
        crop: true
        url: root.artPath !== "" ? "file://" + root.artPath : ""
        visible: url != ""
      }

      Text {
        anchors.centerIn: parent
        visible: root.artPath === ""
        color: root.quietColor
        font.pixelSize: 18
        text: "\u266A"
      }
    }

    Item {
      anchors.left: art.right
      anchors.leftMargin: 10
      anchors.right: parent.right
      anchors.top: parent.top
      height: zones.topRowHeight

      Text {
        id: footerTitle
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        elide: Text.ElideRight
        color: footerTitleArea.containsMouse && footerTitleArea.enabled
          ? Commons.Color.accent : root.titleColor
        font.pixelSize: 14
        font.bold: true
        font.underline: footerTitleArea.containsMouse && footerTitleArea.enabled
        textFormat: Text.PlainText
        text: root.service && root.service.hasMedia ? root.service.title : "Nothing playing"
        MouseArea {
          id: footerTitleArea
          anchors.fill: parent
          hoverEnabled: true
          enabled: !!(root.service && root.service.hasMedia)
          cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
          onClicked: if (root.service) root.service.openPlayingContext()
        }
      }
    }

    Row {
        id: footerByline
        anchors.left: art.right
        anchors.leftMargin: 10
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: zones.bottomRowHeight
        spacing: 0
        visible: root.service && root.service.hasMedia && root.service.errorMessage === ""

        readonly property string artistName: root.trackInfo && root.trackInfo.artist
          ? String(root.trackInfo.artist) : ""
        readonly property string albumName: root.trackInfo && root.trackInfo.album
          ? String(root.trackInfo.album) : ""
        readonly property string genreName: root.trackInfo && root.trackInfo.genre
          ? String(root.trackInfo.genre) : ""
        readonly property bool hasArtist: !!(root.trackInfo && root.trackInfo.artist_id !== undefined
          && root.trackInfo.artist_id !== null && artistName !== "")
        readonly property bool hasAlbum: !!(root.trackInfo && root.trackInfo.album_id !== undefined
          && root.trackInfo.album_id !== null && albumName !== "")
        readonly property bool hasGenre: genreName.trim() !== ""
        readonly property int pieceCount: (footerArtist.visible ? 1 : 0)
          + (footerAlbum.visible ? 1 : 0) + (footerGenre.visible ? 1 : 0)
        readonly property int sepBudget: (footerArtistSep.visible ? footerArtistSep.implicitWidth : 0)
          + (footerAlbumSep.visible ? footerAlbumSep.implicitWidth : 0)
        readonly property int pieceWidth: pieceCount > 0
          ? Math.max(0, (width - sepBudget) / pieceCount) : 0

        Text {
          id: footerArtist
          elide: Text.ElideRight
          height: footerByline.height
          verticalAlignment: Text.AlignVCenter
          width: Math.min(implicitWidth, footerByline.pieceWidth)
          color: footerArtistArea.containsMouse ? Commons.Color.accent : root.metaColor
          font.pixelSize: 12
          font.underline: footerArtistArea.containsMouse
          textFormat: Text.PlainText
          text: footerByline.artistName
          visible: text !== ""
          MouseArea {
            id: footerArtistArea
            anchors.fill: parent
            hoverEnabled: true
            cursorShape: footerByline.hasArtist ? Qt.PointingHandCursor : Qt.ArrowCursor
            enabled: footerByline.hasArtist
            onClicked: if (root.service) root.service.openArtistFromTrack(root.trackInfo)
          }
        }
        Text {
          id: footerArtistSep
          height: footerByline.height
          verticalAlignment: Text.AlignVCenter
          color: root.metaColor
          font.pixelSize: 12
          text: " \u00B7 "
          visible: footerArtist.visible && (footerAlbum.visible || footerGenre.visible)
        }
        Text {
          id: footerAlbum
          elide: Text.ElideRight
          height: footerByline.height
          verticalAlignment: Text.AlignVCenter
          width: Math.min(implicitWidth, footerByline.pieceWidth)
          color: footerAlbumArea.containsMouse ? Commons.Color.accent : root.metaColor
          font.pixelSize: 12
          font.underline: footerAlbumArea.containsMouse
          textFormat: Text.PlainText
          text: footerByline.albumName
          visible: text !== "" && !zones.compactMeta
          MouseArea {
            id: footerAlbumArea
            anchors.fill: parent
            hoverEnabled: true
            cursorShape: footerByline.hasAlbum ? Qt.PointingHandCursor : Qt.ArrowCursor
            enabled: footerByline.hasAlbum
            onClicked: if (root.service) root.service.openAlbumFromTrack(root.trackInfo)
          }
        }
        Text {
          id: footerAlbumSep
          height: footerByline.height
          verticalAlignment: Text.AlignVCenter
          color: root.metaColor
          font.pixelSize: 12
          text: " \u00B7 "
          visible: footerAlbum.visible && footerGenre.visible
        }
        Text {
          id: footerGenre
          elide: Text.ElideRight
          height: footerByline.height
          verticalAlignment: Text.AlignVCenter
          width: Math.min(implicitWidth, footerByline.pieceWidth)
          color: footerGenreArea.containsMouse ? Commons.Color.accent : root.metaColor
          font.pixelSize: 12
          font.underline: footerGenreArea.containsMouse
          textFormat: Text.PlainText
          text: footerByline.genreName
          visible: text !== "" && !zones.compactMeta
          MouseArea {
            id: footerGenreArea
            anchors.fill: parent
            hoverEnabled: true
            cursorShape: footerByline.hasGenre ? Qt.PointingHandCursor : Qt.ArrowCursor
            enabled: footerByline.hasGenre
            onClicked: if (root.service) root.service.openGenreFromTrack(root.trackInfo)
          }
        }
      }

    Text {
      anchors.left: art.right
      anchors.leftMargin: 10
      anchors.right: parent.right
      anchors.bottom: parent.bottom
      height: zones.bottomRowHeight
      verticalAlignment: Text.AlignVCenter
      visible: !!(root.service && root.service.errorMessage !== "")
      elide: Text.ElideRight
      color: Commons.Color.urgent
      font.pixelSize: 12
      textFormat: Text.PlainText
      text: root.service ? root.service.errorMessage : ""
    }
  }

    Item {
      id: transport
      width: zones.centerWidth
      anchors.horizontalCenter: parent.horizontalCenter
      anchors.top: parent.top
      anchors.bottom: parent.bottom

      Row {
        id: transportRow
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: parent.top
        height: zones.topRowHeight
        spacing: 10

        Repeater {
          model: [
            { glyph: "\u23EE", action: "previous", primary: false, active: false, offset: 0 },
            {
              glyph: root.service && root.service.playing ? "\u23F8" : "\u25B6",
              action: "toggle",
              primary: true,
              active: false,
              offset: root.service && root.service.playing ? 0 : 1
            },
            { glyph: "\u23ED", action: "next", primary: false, active: false, offset: 0 },
            {
              glyph: "\u21C4",
              action: "toggleShuffle",
              primary: false,
              active: !!(root.service && root.service.shuffle),
              offset: 0
            }
          ]
          delegate: IconButton {
            required property var modelData
            glyph: modelData.glyph
            primary: modelData.primary
            active: modelData.active
            glyphOffset: modelData.offset
            enabled: !!(root.service && root.service.connected)
            onClicked: if (root.service) root.service[modelData.action]()
          }
        }
      }

      Row {
        id: seekRow
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: zones.bottomRowHeight
        spacing: 8

        Text {
          id: positionLabel
          anchors.verticalCenter: parent.verticalCenter
          color: root.metaColor
          font.pixelSize: 11
          text: root.formatTime(root.positionMs)
        }
        Rectangle {
          id: track
          width: Math.max(24, seekRow.width - positionLabel.implicitWidth - durationLabel.implicitWidth - 16)
          height: 4
          radius: 2
          anchors.verticalCenter: parent.verticalCenter
          color: Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.18)
          Rectangle {
            width: parent.width * root.progress
            height: parent.height
            radius: 2
            color: Commons.Color.accent
          }
          MouseArea {
            anchors.fill: parent
            anchors.topMargin: -8
            anchors.bottomMargin: -8
            enabled: root.durationMs > 0
            cursorShape: Qt.PointingHandCursor
            onClicked: function(mouse) {
              if (root.service) root.service.seek(root.durationMs * mouse.x / track.width)
            }
          }
        }
        Text {
          id: durationLabel
          anchors.verticalCenter: parent.verticalCenter
          color: root.metaColor
          font.pixelSize: 11
          text: root.formatTime(root.durationMs)
        }
      }
    }

    Item {
      id: rightColumn
      width: zones.rightWidth
      anchors.right: parent.right
      anchors.top: parent.top
      anchors.bottom: parent.bottom
    }

    Item {
      id: castSlot
      width: zones.castWidth
      height: zones.topRowHeight
      visible: root.castReady
      anchors.right: rightColumn.right
      anchors.top: rightColumn.top

      IconButton {
        id: castButton
        anchors.centerIn: parent
        glyph: ""
        active: !!(root.service && root.service.casting)
        enabled: !!(root.service && root.service.connected && root.service.hasMedia)
        tip: root.service && root.service.casting && root.service.castDeviceName !== ""
          ? root.service.castDeviceName : "Cast"
        onClicked: castPopup.open()

        CastIcon {
          anchors.centerIn: parent
          width: 18
          height: 18
          color: castButton.glyphColor
        }
      }
    }

    Popup {
      id: castPopup
      parent: Overlay.overlay
      padding: 8
      modal: true
      closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside

      background: Rectangle {
        color: Commons.Color.background
        radius: 8
        border.width: 1
        border.color: Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.18)
      }

      CastMenu {
        id: castMenu
        service: root.service
        onChosen: castPopup.close()
        onDismissed: castPopup.close()
      }

      onAboutToShow: root.placeCastMenu()
      onOpened: {
        if (root.service) root.service.setCastWatch(true)
        castMenu.resetHighlight()
        castMenu.forceActiveFocus()
        root.placeCastMenu()
        Qt.callLater(root.placeCastMenu)
      }
      onWidthChanged: if (opened) root.placeCastMenu()
      onHeightChanged: if (opened) root.placeCastMenu()
      onClosed: if (root.service) root.service.setCastWatch(false)
    }

    Item {
      width: zones.volumeWidth
      height: zones.topRowHeight
      anchors.left: rightColumn.left
      anchors.top: rightColumn.top

      IconButton {
        id: volumeButton
        anchors.centerIn: parent
        glyph: root.volumeGlyph()
        enabled: !!(root.service && root.service.connected)
        onClicked: if (root.service) root.service.toggleMute()
      }
    }

    Item {
      width: zones.volumeWidth
      height: zones.bottomRowHeight
      anchors.left: rightColumn.left
      anchors.bottom: rightColumn.bottom

        Rectangle {
          id: volumeTrack
          anchors.left: parent.left
          anchors.right: parent.right
          anchors.verticalCenter: parent.verticalCenter
          height: track.height
          radius: 2
          color: Qt.rgba(Commons.Color.foreground.r, Commons.Color.foreground.g, Commons.Color.foreground.b, 0.18)
          Rectangle {
            width: parent.width * root.volume
            height: parent.height
            radius: 2
            color: Commons.Color.accent
          }
          MouseArea {
            anchors.fill: parent
            anchors.topMargin: -8
            anchors.bottomMargin: -8
            cursorShape: Qt.PointingHandCursor
            onClicked: function(mouse) {
              if (root.service) root.service.setVolume(mouse.x / volumeTrack.width)
            }
          }
        }
      }
    }
  }
