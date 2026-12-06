@file:OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)

package com.metrolist.desktop.ui.component

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.Spacer
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.SliderDefaults
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.draw.blur
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.onPointerEvent
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.window.WindowScope
import androidx.compose.foundation.window.WindowDraggableArea
import com.metrolist.desktop.ui.wallpaper.End4WallpaperProfile
import com.metrolist.desktop.ui.wallpaper.WaylandWallpaper
import com.metrolist.desktop.ui.wallpaper.WindowsWallpaperHost
import com.metrolist.desktop.ui.wallpaper.rememberWallpaperSpectrum
import kotlin.math.sin
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.SkipNext
import androidx.compose.material.icons.rounded.SkipPrevious
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.ApplicationScope
import androidx.compose.ui.window.Window
import androidx.compose.ui.window.WindowPosition
import androidx.compose.ui.window.rememberWindowState
import com.metrolist.desktop.auth.PlaybackWidgetsConfig
import com.metrolist.desktop.auth.WidgetPosition
import com.metrolist.desktop.player.PlayerState
import com.metrolist.desktop.ui.AsyncImage
import com.metrolist.desktop.ui.theme.MetrolistTheme
import java.awt.GraphicsEnvironment
import java.awt.Rectangle
import java.nio.file.Files
import kotlin.math.roundToInt

@Composable
internal fun PlaybackWidgetSettings(
    settings: PlaybackWidgetsConfig,
    status: String?,
    onChange: (PlaybackWidgetsConfig) -> Unit,
) {
    val end4Available = remember { Files.isRegularFile(End4WallpaperProfile.settingsFile) }
    Material3SettingsGroupContainer(title = "Desktop playback widgets") {
        if (end4Available) {
            TextButton(onClick = { onChange(End4WallpaperProfile.read(settings)) }) { Text("Import End-4 wallpaper settings") }
        }
        WidgetToggle(0, "Floating music player", settings.player) { onChange(settings.copy(player = it)) }
        WidgetToggle(1, "Wallpaper lyrics", settings.lyrics) { onChange(settings.copy(lyrics = it)) }
        WidgetToggle(2, "Wallpaper visualizer", settings.spectrum) { onChange(settings.copy(spectrum = it)) }
        WidgetToggle(3, "Visualizer on floating player", settings.spectrumOnPlayer) {
            onChange(settings.copy(spectrumOnPlayer = it))
        }
        WidgetToggle(4, "Draw visualizer as a wave", settings.spectrumWave) { onChange(settings.copy(spectrumWave = it)) }
        WidgetToggle(5, "Hide visualizer in Metrolist fullscreen", settings.spectrumHideFullscreen) {
            onChange(settings.copy(spectrumHideFullscreen = it))
        }
        WidgetSlider(6, "Bar width", settings.spectrumBarWidth, 6..36, "dp") { onChange(settings.copy(spectrumBarWidth = it)) }
        WidgetSlider(7, "Bar spacing", settings.spectrumSpacing, 0..12, "dp") { onChange(settings.copy(spectrumSpacing = it)) }
        WidgetSlider(8, "Bar rounding", settings.spectrumRounding, 0..12, "dp") { onChange(settings.copy(spectrumRounding = it)) }
        WidgetSlider(9, "Visualizer opacity", settings.spectrumOpacity, 10..100, "%") { onChange(settings.copy(spectrumOpacity = it)) }
        WidgetSlider(10, "Visualizer height", settings.spectrumHeight, 96..700, "dp") { onChange(settings.copy(spectrumHeight = it)) }
        WidgetToggle(11, "Use CAVA system audio", settings.useCava) { onChange(settings.copy(useCava = it)) }
        status?.let { Text(it, color = MaterialTheme.colorScheme.error, modifier = Modifier.padding(12.dp)) }
    }
}

@Composable
private fun WidgetToggle(index: Int, title: String, checked: Boolean, onChange: (Boolean) -> Unit) {
    Material3SettingsCard(shape = settingsCardShape(index, 12)) {
        Material3SettingsRow(title = title, trailingContent = { Switch(checked, onChange) })
    }
}

@Composable
private fun WidgetSlider(index: Int, title: String, value: Int, range: IntRange, unit: String, onChange: (Int) -> Unit) {
    Material3SettingsCard(shape = settingsCardShape(index, 12)) {
        Material3SettingsRow(
            title = title,
            subtitle = "$value $unit",
            bottomContent = {
                Slider(
                    value = value.coerceIn(range).toFloat(),
                    onValueChange = { onChange(it.roundToInt()) },
                    valueRange = range.first.toFloat()..range.last.toFloat(),
                    modifier = Modifier.fillMaxWidth(),
                )
            },
        )
    }
}

@Composable
internal fun ApplicationScope.PlaybackWidgetWindows(
    player: PlayerState,
    settings: PlaybackWidgetsConfig,
    pureBlack: Boolean,
    themeColor: Color,
    fullscreen: Boolean,
    reportStatus: (String?) -> Unit,
    update: ((PlaybackWidgetsConfig) -> PlaybackWidgetsConfig) -> Unit,
) {
    val osName = remember { System.getProperty("os.name").lowercase() }
    val windows = osName.startsWith("windows")
    val wayland = osName.startsWith("linux") && !System.getenv("WAYLAND_DISPLAY").isNullOrBlank()
    val wallpaper = settings.lyrics || settings.spectrum
    val spectrum = settings.spectrum && !(fullscreen && settings.spectrumHideFullscreen)
    val input = rememberWallpaperSpectrum(settings.useCava && (spectrum || settings.player && settings.spectrumOnPlayer))
    val mpv by player.spectrumLevels.collectAsState()
    val levels = input.levels ?: if (player.isPlaying && !player.isLoadingStream) mpv else emptyList()
    var hostError by remember(wallpaper) { mutableStateOf<String?>(null) }
    val status = if (wallpaper && !windows && !wayland) {
        "Wallpaper widgets require a Wayland layer-shell compositor or Windows Explorer."
    } else {
        hostError ?: input.error
    }
    LaunchedEffect(status) { reportStatus(status) }
    val needsMpv = input.levels == null && (spectrum || settings.player && settings.spectrumOnPlayer)
    LaunchedEffect(needsMpv) { player.enableSpectrum(needsMpv) }

    if (settings.player) {
        WidgetWindow(
            title = "Floating music player",
            size = DpSize(440.dp, 160.dp),
            alignment = Alignment.BottomEnd,
            position = settings.playerPosition,
            pureBlack = false,
            themeColor = themeColor,
            onClose = { update { it.copy(player = false) } },
            savePosition = { position -> update { it.copy(playerPosition = position) } },
            alwaysOnTop = true,
            transparent = true,
        ) { FloatingPlayer(player, settings, levels) { update { it.copy(player = false) } } }
    }
    if (wallpaper) {
        val sceneSettings = settings.copy(spectrum = spectrum)
        if (wayland) {
            WaylandWallpaper(
                sceneSettings, levels, player, themeColor,
                savePosition = { position -> update { it.copy(wallpaperLyricsPosition = position) } },
                onError = { hostError = it },
            )
        } else if (windows) {
            WindowsWallpaper(sceneSettings, levels, player, themeColor) { hostError = it }
        }
    }
}

@Composable
private fun ApplicationScope.WindowsWallpaper(
    settings: PlaybackWidgetsConfig,
    levels: List<Float>,
    player: PlayerState,
    themeColor: Color,
    onError: (String?) -> Unit,
) {
    val bounds = remember {
        GraphicsEnvironment.getLocalGraphicsEnvironment().screenDevices
            .map { it.defaultConfiguration.bounds }
            .reduce(Rectangle::union)
    }
    val state = rememberWindowState(size = DpSize(bounds.width.dp, bounds.height.dp))
    var attached by remember { mutableStateOf(false) }
    Window(
        onCloseRequest = {},
        visible = attached,
        state = state,
        title = "Metrolist wallpaper",
        undecorated = true,
        transparent = true,
    ) {
        LaunchedEffect(window) {
            window.focusableWindowState = false
            attached = runCatching { WindowsWallpaperHost.attach(window) }.getOrDefault(false)
            onError(if (attached) null else "Windows Explorer did not provide a wallpaper layer.")
        }
        if (attached) {
            MetrolistTheme(pureBlack = false, themeColor = themeColor) {
                Box(Modifier.fillMaxSize()) {
                    if (settings.spectrum) {
                        Spectrum(
                            levels, settings,
                            modifier = Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(settings.spectrumHeight.coerceIn(96, 700).dp),
                        )
                    }
                    if (settings.lyrics) {
                        val position = settings.wallpaperLyricsPosition ?: WidgetPosition(41, 258)
                        FloatingLyrics(
                            player,
                            Modifier.padding(start = position.x.coerceAtLeast(0).dp, top = position.y.coerceAtLeast(0).dp).width(520.dp),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ApplicationScope.WidgetWindow(
    title: String,
    size: DpSize,
    alignment: Alignment,
    position: WidgetPosition?,
    pureBlack: Boolean,
    themeColor: Color,
    onClose: () -> Unit,
    savePosition: (WidgetPosition) -> Unit,
    alwaysOnTop: Boolean = false,
    visible: Boolean = true,
    transparent: Boolean = false,
    content: @Composable WindowScope.() -> Unit,
) {
    val initialPosition = remember {
        val visiblePosition = position?.takeIf { saved ->
            GraphicsEnvironment.getLocalGraphicsEnvironment().screenDevices.any {
                it.defaultConfiguration.bounds.contains(Rectangle(saved.x, saved.y, 64, 32))
            }
        }
        visiblePosition?.let { WindowPosition.Absolute(it.x.dp, it.y.dp) } ?: WindowPosition.Aligned(alignment)
    }
    val state = rememberWindowState(position = initialPosition, size = size)
    val save by rememberUpdatedState(savePosition)
    DisposableEffect(state) {
        onDispose {
            (state.position as? WindowPosition.Absolute)?.let {
                save(WidgetPosition(it.x.value.roundToInt(), it.y.value.roundToInt()))
            }
        }
    }
    Window(
        onCloseRequest = onClose,
        title = title,
        state = state,
        alwaysOnTop = alwaysOnTop,
        visible = visible,
        resizable = false,
        undecorated = transparent,
        transparent = transparent,
    ) {
        MetrolistTheme(pureBlack = pureBlack, themeColor = themeColor) {
            Surface(Modifier.fillMaxSize(), color = if (transparent) Color.Transparent else MaterialTheme.colorScheme.surface) {
                if (visible && !state.isMinimized) content()
            }
        }
    }
}

@Composable
private fun WindowScope.FloatingPlayer(
    player: PlayerState,
    settings: PlaybackWidgetsConfig,
    levels: List<Float>,
    onClose: () -> Unit,
) {
    val song = player.currentSong
    var hovered by remember { mutableStateOf(false) }
    val palette = MaterialTheme.colorScheme
    val duration = player.duration
    var dragProgress by remember(song?.id) { mutableStateOf<Float?>(null) }
    val progress = dragProgress ?: if (duration > 0) (player.currentPosition.toFloat() / duration).coerceIn(0f, 1f) else 0f
    Box(
        Modifier.fillMaxSize().clip(RoundedCornerShape(20.dp))
            .background(palette.surfaceContainerHigh)
            .onPointerEvent(PointerEventType.Enter) { hovered = true }
            .onPointerEvent(PointerEventType.Exit) { hovered = false },
    ) {
        AsyncImage(song?.albumArt, null, Modifier.fillMaxSize().blur(24.dp))
        Box(Modifier.fillMaxSize().background(palette.surface.copy(alpha = .72f)))
        if (settings.spectrumOnPlayer) Spectrum(levels, settings, background = true)
        Row(
            Modifier.fillMaxSize().padding(start = 13.dp, end = 13.dp, top = 17.dp, bottom = 11.dp),
            horizontalArrangement = Arrangement.spacedBy(14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.size(126.dp).clip(RoundedCornerShape(10.dp))) {
                AsyncImage(song?.albumArt, null, Modifier.fillMaxSize())
            }
            Column(Modifier.weight(1f).fillMaxSize(), verticalArrangement = Arrangement.Center) {
                Text(
                    song?.title ?: "Not playing", fontWeight = FontWeight.SemiBold,
                    maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(end = 34.dp),
                )
                song?.artist?.let {
                    Text(it, color = palette.onSurfaceVariant, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        "${formatWidgetTime(player.currentPosition)} / ${formatWidgetTime(duration)}",
                        modifier = Modifier.weight(1f),
                        color = palette.onSurfaceVariant, style = MaterialTheme.typography.labelSmall,
                    )
                    FilledIconButton(
                        onClick = player::togglePlayPause,
                        enabled = song != null,
                        shape = RoundedCornerShape(if (player.isPlaying) 13.dp else 50.dp),
                        modifier = Modifier.size(44.dp),
                    ) {
                        Icon(
                            if (player.isPlaying) Icons.Rounded.Pause else Icons.Rounded.PlayArrow,
                            if (player.isPlaying) "Pause" else "Play",
                        )
                    }
                }
                Row(Modifier.fillMaxWidth().height(30.dp), verticalAlignment = Alignment.CenterVertically) {
                    IconButton(onClick = player::skipPrevious, enabled = song != null, modifier = Modifier.size(30.dp)) {
                        Icon(Icons.Rounded.SkipPrevious, "Previous")
                    }
                    Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                        Canvas(Modifier.fillMaxWidth().height(14.dp).padding(horizontal = 9.dp)) {
                            val end = progress * size.width
                            drawLine(palette.secondaryContainer, Offset(0f, center.y), Offset(size.width, center.y), 4.dp.toPx())
                            val wave = Path().apply {
                                moveTo(0f, center.y)
                                for (x in 1..end.toInt()) {
                                    val y = if (player.isPlaying) sin(x / 8f) * 3.dp.toPx() else 0f
                                    lineTo(x.toFloat(), center.y + y)
                                }
                            }
                            drawPath(wave, palette.primary, style = Stroke(2.dp.toPx()))
                        }
                        Slider(
                            value = progress,
                            onValueChange = { dragProgress = it },
                            onValueChangeFinished = {
                                dragProgress?.let { player.seekTo((duration * it).toLong()) }
                                dragProgress = null
                            },
                            enabled = duration > 0,
                            colors = SliderDefaults.colors(activeTrackColor = Color.Transparent, inactiveTrackColor = Color.Transparent),
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                    IconButton(onClick = player::skipNext, enabled = song != null, modifier = Modifier.size(30.dp)) {
                        Icon(Icons.Rounded.SkipNext, "Next")
                    }
                }
            }
        }
        WindowDraggableArea(Modifier.align(Alignment.TopStart).fillMaxWidth().padding(end = 42.dp).height(18.dp)) {
            Spacer(Modifier.fillMaxSize())
        }
        if (hovered) {
            IconButton(onClick = onClose, modifier = Modifier.align(Alignment.TopEnd).size(32.dp)) {
                Icon(Icons.Rounded.Close, "Close floating player", modifier = Modifier.size(16.dp))
            }
        }
    }
}

private fun formatWidgetTime(milliseconds: Long): String {
    val seconds = milliseconds.coerceAtLeast(0) / 1000
    return "${seconds / 60}:" + (seconds % 60).toString().padStart(2, '0')
}

@Composable
private fun FloatingLyrics(player: PlayerState, modifier: Modifier) {
    val lyrics = player.lyrics
    val index = player.currentLyricIndex
    val current = lyrics.getOrNull(index)
    val next = lyrics.getOrNull(index + 1)
    val position = player.currentPosition + player.lyricsOffsetMs
    val accent = MaterialTheme.colorScheme.primary
    val contextColor = Color(0xfff0f4f1)
    val contextStyle = MaterialTheme.typography.titleMedium.copy(
        shadow = Shadow(Color.Black, Offset(0f, 1f), 5f),
    )
    Column(
        modifier.padding(16.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterVertically),
    ) {
        lyrics.getOrNull(index - 1)?.let { Text(it.text, color = contextColor, style = contextStyle, textAlign = TextAlign.Center, maxLines = 2) }
        if (current != null) {
            val line = buildAnnotatedString {
                if (current.words.isEmpty()) append(current.text)
                current.words.forEachIndexed { i, word ->
                    val end = word.endTimeMs ?: current.words.getOrNull(i + 1)?.timeMs ?: next?.timeMs
                    val active = position >= word.timeMs && (end == null || position < end)
                    if (i > 0 && word.text.firstOrNull()?.isWhitespace() != true &&
                        current.words[i - 1].text.lastOrNull()?.isWhitespace() != true
                    ) append(' ')
                    withStyle(SpanStyle(color = if (active) Color(0xfffffaf0) else if (position >= word.timeMs) accent else contextColor)) { append(word.text) }
                }
            }
            Text(
                line,
                style = MaterialTheme.typography.headlineSmall.copy(fontWeight = FontWeight.Bold, shadow = contextStyle.shadow),
                color = if (current.words.isEmpty()) accent else contextColor,
                textAlign = TextAlign.Center,
                maxLines = 3,
            )
        }
        if (next != null && next.timeMs >= 0) Text(next.text, color = contextColor, style = contextStyle, textAlign = TextAlign.Center, maxLines = 2)

    }
}

@Composable
private fun Spectrum(
    levels: List<Float>,
    settings: PlaybackWidgetsConfig,
    background: Boolean = false,
    modifier: Modifier = Modifier.fillMaxSize(),
) {
    val opacity = settings.spectrumOpacity.coerceIn(10, 100) / 100f
    val color = MaterialTheme.colorScheme.primary.copy(alpha = if (background) opacity * 0.22f else opacity)
    Canvas(modifier) {
        if (levels.size < 2 || size.width <= 0f) return@Canvas
        val spacing = settings.spectrumSpacing.coerceIn(0, 12).dp.toPx().coerceAtMost(size.width / 3)
        val count = (size.width / (settings.spectrumBarWidth.coerceIn(6, 36).dp.toPx() + spacing)).toInt().coerceAtLeast(2)
        val step = (size.width + spacing) / count
        fun height(index: Int): Float {
            val progress = index.toFloat() / (count - 1)
            val band = (if (background) progress else kotlin.math.abs(progress - 0.5f) * 2f) * levels.lastIndex
            val left = band.toInt()
            val right = (left + 1).coerceAtMost(levels.lastIndex)
            return (levels[left] + (levels[right] - levels[left]) * (band - left)) * size.height
        }
        if (background || settings.spectrumWave) {
            val dx = size.width / (count - 1)
            val line = Path().apply {
                var previous = size.height - height(0)
                moveTo(0f, previous)
                for (i in 1 until count) {
                    val y = size.height - height(i)
                    val middle = (i - .5f) * dx
                    cubicTo(middle, previous, middle, y, i * dx, y)
                    previous = y
                }
            }
            val fill = Path().apply {
                addPath(line)
                lineTo(size.width, size.height)
                lineTo(0f, size.height)
                close()
            }
            drawPath(fill, color.copy(alpha = color.alpha * .5f))
            drawPath(line, color, style = Stroke(3.dp.toPx()))
        } else {
            for (i in 0 until count) {
                val height = height(i)
                drawRoundRect(
                    color,
                    topLeft = Offset(i * step, size.height - height),
                    size = Size(step - spacing, height),
                    cornerRadius = CornerRadius(settings.spectrumRounding.coerceIn(0, 12).dp.toPx()),
                )
            }
        }
    }
}
