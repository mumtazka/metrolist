import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Wayland

ShellRoot {
    id: root
    property var scene: ({ settings: {}, levels: [], words: [] })
    property string wallpaperAccent: ""
    readonly property string accent: wallpaperAccent || scene.color || "#d6e1f9"

    FileView {
        path: Quickshell.env("METROLIST_END4_COLORS") || ""
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: {
            try { root.wallpaperAccent = JSON.parse(text()).primary || ""; } catch (_) {}
        }
    }
    FontLoader { id: lyricFont; source: Quickshell.env("METROLIST_END4_LYRIC_FONT") || "" }

    FileView {
        id: snapshots
        path: Qt.resolvedUrl("scene.json")
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: {
            try { root.scene = JSON.parse(text()); } catch (_) {}
        }
    }

    Variants {
        model: Quickshell.screens
        PanelWindow {
            required property var modelData
            screen: modelData
            anchors { top: true; left: true; bottom: true; right: true }
            exclusionMode: ExclusionMode.Ignore
            color: "transparent"
            WlrLayershell.layer: WlrLayer.Bottom
            WlrLayershell.namespace: "metrolist-wallpaper"
            WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
            mask: Region { item: lyricCard }

            Canvas {
                id: spectrum
                anchors { left: parent.left; right: parent.right; bottom: parent.bottom }
                height: Math.min(parent.height, root.scene.settings.spectrumHeight || 320)
                opacity: (root.scene.settings.spectrumOpacity ?? 100) / 100
                property var scene: root.scene
                onSceneChanged: requestPaint()
                property string accent: root.accent
                onAccentChanged: requestPaint()
                onWidthChanged: requestPaint()
                onHeightChanged: requestPaint()

                onPaint: {
                    const ctx = getContext("2d");
                    ctx.reset();
                    const cfg = scene.settings, levels = scene.levels;
                    if (!cfg.spectrum || levels.length < 2 || !levels.some(v => v > 0)) return;
                    const gap = cfg.spectrumSpacing ?? 3;
                    const count = Math.max(2, Math.floor(width / ((cfg.spectrumBarWidth ?? 17) + gap)));
                    const step = (width + gap) / count;
                    const raw = Array.from({length: count}, (_, i) => {
                        const band = Math.abs(i / (count - 1) - .5) * 2 * (levels.length - 1);
                        const lo = Math.floor(band);
                        return levels[lo] + (levels[Math.ceil(band)] - levels[lo]) * (band - lo);
                    });
                    const heights = raw.map((v, i) =>
                        height * (v * .753 + (raw[Math.max(0, i - 1)] + raw[Math.min(count - 1, i + 1)]) * .1235));
                    ctx.fillStyle = accent;
                    ctx.strokeStyle = ctx.fillStyle;
                    if (cfg.spectrumWave) {
                        const dx = width / (count - 1);
                        function wave() {
                            ctx.beginPath();
                            ctx.moveTo(0, height - heights[0]);
                            for (let i = 1; i < count; i++) {
                                const mid = (i - .5) * dx;
                                ctx.bezierCurveTo(mid, height - heights[i - 1], mid, height - heights[i], i * dx, height - heights[i]);
                            }
                        }
                        wave();
                        ctx.lineTo(width, height);
                        ctx.lineTo(0, height);
                        ctx.closePath();
                        ctx.globalAlpha = .5;
                        ctx.fill();
                        ctx.globalAlpha = 1;
                        wave();
                        ctx.lineWidth = 3;
                        ctx.lineJoin = "round";
                        ctx.stroke();
                    } else {
                        for (let i = 0; i < count; i++) {
                            if ((cfg.spectrumRounding ?? 0) > 0) {
                                ctx.beginPath();
                                ctx.roundedRect(i * step, height - heights[i], step - gap, heights[i], cfg.spectrumRounding, cfg.spectrumRounding);
                                ctx.fill();
                            } else {
                                ctx.fillRect(i * step, height - heights[i], step - gap, heights[i]);
                            }
                        }
                    }
                }
            }

            Column {
                id: lyricCard
                readonly property var saved: root.scene.settings.wallpaperLyricsPosition
                property point dragged: Qt.point(-1, -1)
                x: Math.max(0, Math.min(parent.width - width, dragged.x < 0 ? (saved?.x ?? 41) : dragged.x))
                y: Math.max(0, Math.min(parent.height - height, dragged.y < 0 ? (saved?.y ?? 258) : dragged.y))
                width: visible ? Math.min(parent.width, 520) : 0
                spacing: 9
                visible: !!root.scene.settings.lyrics && !!(root.scene.current || root.scene.next)

                function escapeMarkup(value) {
                    return (value || "").replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
                }

                component ContextLine: Text {
                    width: lyricCard.width
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    maximumLineCount: 2
                    elide: Text.ElideRight
                    textFormat: Text.PlainText
                    font.family: lyricFont.name || Qt.application.font.family
                    font.pixelSize: 21
                    font.weight: Font.Medium
                    color: "#f0f4f1"
                    style: Text.Outline
                    styleColor: "#66000000"
                }
                ContextLine { text: root.scene.previous || ""; opacity: .68 }
                Text {
                    width: lyricCard.width
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    maximumLineCount: 3
                    font.family: lyricFont.name || Qt.application.font.family
                    font.pixelSize: 29
                    font.weight: Font.Bold
                    textFormat: Text.RichText
                    style: Text.Outline
                    styleColor: "#99000000"
                    color: root.accent
                    text: {
                        if (!root.scene.words.length) return lyricCard.escapeMarkup(root.scene.current);
                        return root.scene.words.map(word => {
                            const played = root.scene.position >= word.start;
                            const active = played && (word.end == null || root.scene.position < word.end);
                            const color = active ? "#fffaf0" : played ? root.accent : "#f0f4f1";
                            return '<span style="color:' + color + '">' + lyricCard.escapeMarkup(word.text) + '</span>';
                        }).join(" ");
                    }
                }
                ContextLine { text: root.scene.next || ""; opacity: .82 }

            }

            MouseArea {
                anchors.fill: lyricCard
                enabled: lyricCard.visible
                cursorShape: pressed ? Qt.ClosedHandCursor : Qt.OpenHandCursor
                property point grab
                onPressed: mouse => { grab = Qt.point(mouse.x, mouse.y); }
                onPositionChanged: mouse => {
                    if (!pressed) return;
                    const point = mapToItem(lyricCard.parent, mouse.x, mouse.y);
                    lyricCard.dragged = Qt.point(Math.max(0, point.x - grab.x), Math.max(0, point.y - grab.y));
                }
                onReleased: console.log("metrolist-lyrics-position:" + Math.round(lyricCard.x) + "," + Math.round(lyricCard.y))
            }
        }
    }
}
