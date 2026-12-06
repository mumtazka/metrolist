package com.metrolist.desktop.ui.wallpaper

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.graphics.Color
import com.metrolist.desktop.auth.PlaybackWidgetsConfig
import com.metrolist.desktop.auth.WidgetPosition
import com.metrolist.desktop.player.PlayerState
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.runInterruptible
import kotlinx.coroutines.withContext
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

private val sceneJson = Json { encodeDefaults = true }

@Composable
internal fun WaylandWallpaper(
    settings: PlaybackWidgetsConfig,
    levels: List<Float>,
    player: PlayerState,
    color: Color,
    savePosition: (WidgetPosition) -> Unit,
    onError: (String?) -> Unit,
) {
    val currentSettings = rememberUpdatedState(settings)
    val currentLevels = rememberUpdatedState(levels)
    val currentColor = rememberUpdatedState(color)
    val save = rememberUpdatedState(savePosition)
    val report = rememberUpdatedState(onError)
    LaunchedEffect(player) {
        report.value(null)
        val directory = withContext(Dispatchers.IO) { Files.createTempDirectory("metrolist-wallpaper-") }
        var process: Process? = null
        var shutdown: Thread? = null
        try {
            val scene = directory.resolve("scene.json")
            val next = directory.resolve("scene.tmp")
            val shell = directory.resolve("wallpaper.qml")
            withContext(Dispatchers.IO) {
                val resource = checkNotNull(WallpaperScene::class.java.getResourceAsStream("/wallpaper/wallpaper.qml"))
                resource.use { Files.copy(it, shell) }
                process = ProcessBuilder("quickshell", "--path", shell.toString(), "--no-color")
                    .redirectErrorStream(true).apply {
                        environment()["QT_QPA_PLATFORM"] = "wayland"
                        environment()["METROLIST_END4_COLORS"] = End4WallpaperProfile.colorsFile.toString()
                        environment()["METROLIST_END4_LYRIC_FONT"] =
                            End4WallpaperProfile.lyricFont.takeIf(Files::isRegularFile)?.toUri()?.toString().orEmpty()
                    }.start()
            }
            val host = checkNotNull(process)
            shutdown = host.terminateOnShutdown()
            coroutineScope {
                val frames = launch {
                    snapshotFlow {
                        WallpaperScene.capture(currentSettings.value, currentLevels.value, player, currentColor.value)
                    }.collect { value ->
                        withContext(Dispatchers.IO) {
                            Files.writeString(next, sceneJson.encodeToString(value))
                            Files.move(next, scene, StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE)
                        }
                    }
                }
                val output = launch(Dispatchers.IO) {
                    host.inputStream.bufferedReader().useLines { lines ->
                        lines.forEach { line ->
                            val marker = "metrolist-lyrics-position:"
                            if (marker in line) {
                                val coordinates = line.substringAfter(marker).trim().split(',')
                                val x = coordinates.getOrNull(0)?.toIntOrNull()
                                val y = coordinates.getOrNull(1)?.toIntOrNull()
                                if (x != null && y != null) withContext(Dispatchers.Main) { save.value(WidgetPosition(x, y)) }
                            } else {
                                println("[Wallpaper] $line")
                            }
                        }
                    }
                }
                try {
                    runInterruptible(Dispatchers.IO) { host.waitFor() }
                } finally {
                    host.destroyForcibly()
                    frames.cancel()
                    output.cancel()
                }
                report.value("Wallpaper layer stopped. Check Quickshell and the Wayland session.")
            }
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (e: Exception) {
            report.value("Wallpaper layer could not start. Check that Quickshell is installed and Wayland is running.")
            println("[Wallpaper] ${e::class.simpleName}: ${e.message}")
        } finally {
            process?.destroyForcibly()
            shutdown?.let { runCatching { Runtime.getRuntime().removeShutdownHook(it) } }
            directory.toFile().deleteRecursively()
        }
    }
}
