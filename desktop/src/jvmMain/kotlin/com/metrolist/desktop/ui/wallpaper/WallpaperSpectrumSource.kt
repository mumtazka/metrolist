package com.metrolist.desktop.ui.wallpaper

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import java.nio.file.Files
import java.util.concurrent.atomic.AtomicBoolean
import javax.swing.SwingUtilities

internal data class SpectrumInput(val levels: List<Float>?, val error: String? = null)

@Composable
internal fun rememberWallpaperSpectrum(enabled: Boolean): SpectrumInput {
    var input by remember(enabled) { mutableStateOf(SpectrumInput(null)) }
    DisposableEffect(enabled) {
        if (!enabled) return@DisposableEffect onDispose {}
        val active = AtomicBoolean(true)
        var config: java.nio.file.Path? = null
        val process = runCatching {
            val file = Files.createTempFile("metrolist-cava-", ".conf").also { config = it }
            Files.writeString(file, """
                [general]
                mode = waves
                framerate = 60
                sleep_timer = 3
                autosens = 1
                bars = 50

                [output]
                method = raw
                raw_target = /dev/stdout
                data_format = ascii
                ascii_max_range = 1000
                channels = mono
                mono_option = average

                [smoothing]
                noise_reduction = 20
            """.trimIndent())
            val executable = if (System.getProperty("os.name").startsWith("Windows", ignoreCase = true)) "cava.exe" else "cava"
            ProcessBuilder(executable, "-p", file.toString()).redirectError(ProcessBuilder.Redirect.INHERIT).start()
        }.getOrNull()
        val shutdown = process?.terminateOnShutdown()
        if (process == null) input = SpectrumInput(null, "CAVA could not start. Install CAVA and make sure it is on PATH.")
        val reader = process?.let {
            Thread({
                runCatching {
                    process.inputStream.bufferedReader().useLines { lines ->
                        lines.takeWhile { active.get() }.forEach { line ->
                            val next = line.split(';').mapNotNull { segment ->
                                segment.trim().toIntOrNull()?.takeIf { it in 0..1000 }?.div(1000f)
                            }
                            if (next.size == 50) SwingUtilities.invokeLater {
                                if (active.get()) input = SpectrumInput(next)
                            }
                        }
                    }
                }
                SwingUtilities.invokeLater {
                    if (active.get()) input = SpectrumInput(null, "CAVA stopped. Check your output device or use Metrolist audio.")
                }
            }, "metrolist-cava").apply { isDaemon = true; start() }
        }
        onDispose {
            active.set(false)
            process?.destroyForcibly()
            reader?.interrupt()
            shutdown?.let { runCatching { Runtime.getRuntime().removeShutdownHook(it) } }
            config?.let { runCatching { Files.deleteIfExists(it) } }
        }
    }
    return input
}
