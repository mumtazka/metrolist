package com.metrolist.desktop.ui.wallpaper

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import com.metrolist.desktop.auth.PlaybackWidgetsConfig
import com.metrolist.desktop.player.PlayerState
import kotlinx.serialization.Serializable

@Serializable
internal data class WallpaperWord(val text: String, val start: Long, val end: Long?)

@Serializable
internal data class WallpaperScene(
    val settings: PlaybackWidgetsConfig,
    val levels: List<Float>,
    val position: Long,
    val previous: String,
    val current: String,
    val next: String,
    val words: List<WallpaperWord>,
    val color: String,
) {
    companion object {
        fun capture(settings: PlaybackWidgetsConfig, levels: List<Float>, player: PlayerState, color: Color): WallpaperScene {
            val lines = player.lyrics
            val index = player.currentLyricIndex
            val current = lines.getOrNull(index)
            val next = lines.getOrNull(index + 1)
            return WallpaperScene(
                settings = settings,
                levels = levels,
                position = if (settings.lyrics) player.currentPosition + player.lyricsOffsetMs else 0,
                previous = lines.getOrNull(index - 1)?.text.orEmpty(),
                current = current?.text.orEmpty(),
                next = next?.takeIf { it.timeMs >= 0 }?.text.orEmpty(),
                words = current?.words.orEmpty().mapIndexed { i, word ->
                    WallpaperWord(word.text, word.timeMs, word.endTimeMs ?: current?.words?.getOrNull(i + 1)?.timeMs ?: next?.timeMs)
                },
                color = "#%06X".format(color.toArgb() and 0xffffff),
            )
        }
    }
}
