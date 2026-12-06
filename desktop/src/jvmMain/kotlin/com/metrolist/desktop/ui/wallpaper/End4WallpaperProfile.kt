package com.metrolist.desktop.ui.wallpaper

import com.metrolist.desktop.auth.PlaybackWidgetsConfig
import com.metrolist.desktop.auth.WidgetPosition
import java.nio.file.Files
import java.nio.file.Path
import kotlin.math.roundToInt
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.jsonPrimitive

internal object End4WallpaperProfile {
    private val home = Path.of(System.getProperty("user.home"))
    private val config = System.getenv("XDG_CONFIG_HOME")?.takeIf(String::isNotBlank)?.let(Path::of) ?: home.resolve(".config")
    private val state = System.getenv("XDG_STATE_HOME")?.takeIf(String::isNotBlank)?.let(Path::of) ?: home.resolve(".local/state")

    val settingsFile = config.resolve("illogical-impulse/config.json")
    val colorsFile = state.resolve("quickshell/user/generated/colors.json")
    val lyricFont = config.resolve("quickshell/ii/assets/fonts/bricolage-grotesque/BricolageGrotesque.ttf")

    fun read(settings: PlaybackWidgetsConfig): PlaybackWidgetsConfig = runCatching {
        val root = Json.parseToJsonElement(Files.readString(settingsFile)) as JsonObject
        val background = root["background"] as JsonObject
        val widgets = background["widgets"] as JsonObject
        val spectrum = widgets["visualizer"] as JsonObject
        val lyrics = widgets["lyrics"] as JsonObject
        fun JsonObject.number(key: String) = this[key]?.jsonPrimitive?.doubleOrNull?.takeIf(Double::isFinite)
        fun JsonObject.flag(key: String) = this[key]?.jsonPrimitive?.booleanOrNull
        val x = lyrics.number("x")
        val y = lyrics.number("y")
        settings.copy(
            spectrum = spectrum.flag("enable") ?: settings.spectrum,
            lyrics = lyrics.flag("enable") ?: settings.lyrics,
            spectrumWave = spectrum["mode"]?.jsonPrimitive?.contentOrNull?.let { it == "wave" } ?: settings.spectrumWave,
            spectrumHeight = spectrum.number("height")?.roundToInt()?.coerceIn(96, 700) ?: settings.spectrumHeight,
            spectrumSpacing = spectrum.number("barSpacing")?.roundToInt()?.coerceIn(0, 12) ?: settings.spectrumSpacing,
            spectrumRounding = spectrum.number("barRounding")?.roundToInt()?.coerceIn(0, 12) ?: settings.spectrumRounding,
            spectrumBarWidth = spectrum.number("targetBarWidth")?.roundToInt()?.coerceIn(6, 36) ?: settings.spectrumBarWidth,
            spectrumOpacity = spectrum.number("opacity")?.times(100)?.roundToInt()?.coerceIn(10, 100) ?: settings.spectrumOpacity,
            spectrumHideFullscreen = spectrum.flag("hideWhenFullscreen") ?: settings.spectrumHideFullscreen,
            wallpaperLyricsPosition = if (x != null && y != null) WidgetPosition(x.roundToInt(), y.roundToInt()) else settings.wallpaperLyricsPosition,
            useCava = true,
        )
    }.getOrDefault(settings)
}
