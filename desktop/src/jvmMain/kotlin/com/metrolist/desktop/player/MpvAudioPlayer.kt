package com.metrolist.desktop.player

import com.metrolist.innertube.YouTube
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonPrimitive
import java.io.BufferedReader
import java.io.File
import java.io.InputStreamReader

/** Single-track mpv launcher. A failed launch is always reported to PlayerState. */
class MpvAudioPlayer {
    private var mpvProcess: Process? = null
    private var ipcSocket = ""
    private val scope = CoroutineScope(Dispatchers.IO + SupervisorJob())
    private val positionRegex = Regex("""POS:(\d+\.?\d*)""")

    private val mutableSpectrumLevels = MutableStateFlow<List<Float>>(emptyList())
    internal val spectrumLevels = mutableSpectrumLevels.asStateFlow()

    @Volatile
    internal var spectrumEnabled = false
        set(enabled) {
            if (field == enabled) return
            field = enabled
            if (!enabled) mutableSpectrumLevels.value = emptyList()
            if (playbackStartedFired) updateSpectrumFilter()
        }

    private fun updateSpectrumFilter() {
        if (spectrumEnabled) sendCommand("af", "add", spectrumFilter)
        else sendCommand("af", "remove", spectrumFilterLabel)
    }

    /**
     * Called when mpv exits. [detail] retains the last useful mpv line, which
     * makes CDN, expired-URL, and HTTP failures diagnosable in production.
     */
    var onTrackEnd: ((success: Boolean, detail: String?) -> Unit)? = null
    var onPlaybackStarted: (() -> Unit)? = null
    var onPositionUpdate: ((Long) -> Unit)? = null

    @Volatile private var isStopping = false
    @Volatile private var playbackStartedFired = false
    @Volatile private var lastDiagnostic: String? = null

    fun play(url: String, clientName: String = "WEB_REMIX", mediaTitle: String? = null) {
        stop()
        isStopping = false
        playbackStartedFired = false
        lastDiagnostic = null

        val executable = MpvSetupHelper.getMpvExecutable()
        if (executable == null) {
            println("[mpv] ERROR: mpv not found")
            onTrackEnd?.invoke(false, "mpv executable was not found")
            return
        }

        val isWindows = System.getProperty("os.name").lowercase().contains("win")
        val isMac = System.getProperty("os.name").lowercase().contains("mac")
        val socketName = "metrolist-mpv-${System.currentTimeMillis()}"
        ipcSocket = when {
            isWindows -> "\\\\.\\pipe\\$socketName"
            isMac -> "/tmp/$socketName"
            else -> "${System.getProperty("java.io.tmpdir")}/$socketName"
        }

        val userAgent = playbackUserAgent(clientName)
        val headers = mutableListOf("User-Agent: $userAgent")
        if (clientName.contains("WEB")) {
            headers += "Referer: https://music.youtube.com/"
            headers += "Origin: https://music.youtube.com"
        }
        YouTube.cookie?.takeIf { it.isNotBlank() }?.let { headers += "Cookie: ${it.replace(";", "\\;")}" }
        val escapedHeaders = headers.map { it.replace("\\", "\\\\").replace(";", "\\;") }

        val command = mutableListOf(
            executable,
            "--no-video",
            "--ytdl=no",
            "--input-ipc-server=$ipcSocket",
            "--volume=70",
            "--http-header-fields=${escapedHeaders.joinToString(";")}",
            "--cache=yes",
            "--cache-pause=yes",
            "--cache-pause-initial=no",
            "--demuxer-max-bytes=32MiB",
            "--demuxer-readahead-secs=15",
            "--cache-secs=90",
            // Fifteen seconds is too aggressive for CDN hand-offs and Wi-Fi
            // jitter. PlayerState detects an actual lack of progress separately.
            "--network-timeout=45",
            "--stream-buffer-size=1MiB",
            "--term-status-msg=POS:" + "\${=time-pos}",
            url,
        )
        if (isWindows) command.add(5, "--media-controls=yes")
        mediaTitle?.takeIf { it.isNotBlank() }?.let {
            command.add(1, "--title=$it")
            command.add(2, "--force-media-title=$it")
        }

        try {
            println("[mpv] Starting playback (client=$clientName)")
            mpvProcess = ProcessBuilder(command).redirectErrorStream(true).start()
            val process = mpvProcess ?: return
            scope.launch { readOutput(process) }
            scope.launch {
                val exitCode = process.waitFor()
                println("[mpv] Process exited with code $exitCode")
                if (!isStopping && process == mpvProcess) {
                    // mpv uses 0 for normal end-of-file. Code 4 is a signal/default
                    // quit, so it needs stream recovery rather than queue advancement.
                    onTrackEnd?.invoke(exitCode == 0, exitDetail(exitCode))
                }
            }
        } catch (error: Exception) {
            println("[mpv] Failed to start: ${error.message}")
            onTrackEnd?.invoke(false, error.message ?: "mpv failed to start")
        }
    }

    fun pause() = sendCommand("cycle", "pause")
    fun resume() = sendCommand("set_property", "pause", "false")
    fun togglePause() = sendCommand("cycle", "pause")
    fun seekTo(seconds: Double) = sendCommand("seek", seconds.toString(), "absolute")
    fun setVolume(volume: Int) = sendCommand("set_property", "volume", volume.coerceIn(0, 100).toString())

    fun stop() {
        isStopping = true
        mutableSpectrumLevels.value = emptyList()
        try {
            mpvProcess?.destroyForcibly()
            mpvProcess = null
            if (ipcSocket.isNotBlank()) File(ipcSocket).delete()
        } catch (_: Exception) {}
    }

    val isRunning: Boolean get() = mpvProcess?.isAlive == true

    private fun readOutput(process: Process) {
        val spectrumReader = MpvSpectrumReader()
        try {
            BufferedReader(InputStreamReader(process.inputStream)).useLines { lines ->
                lines.forEach { line ->
                    if (process != mpvProcess) return@forEach
                    if (spectrumReader.consume(line) { if (spectrumEnabled) mutableSpectrumLevels.value = it }) {
                        return@forEach
                    }
                    val match = positionRegex.find(line)
                    if (match != null) {
                        val positionMs = ((match.groupValues[1].toDoubleOrNull() ?: 0.0) * 1000).toLong()
                        if (!playbackStartedFired) {
                            playbackStartedFired = true
                            if (spectrumEnabled) updateSpectrumFilter()
                            onPlaybackStarted?.invoke()
                        }
                        onPositionUpdate?.invoke(positionMs)
                    } else if (line.isNotBlank()) {
                        lastDiagnostic = line
                        println("[mpv/out] $line")
                    }
                }
            }
        } catch (_: Exception) {}
    }

    private fun sendCommand(vararg args: String) {
        val socket = ipcSocket
        if (socket.isBlank()) return
        scope.launch {
            try {
                val json = "{\"command\":${JsonArray(args.map(::JsonPrimitive))}}\n"
                if (System.getProperty("os.name").lowercase().contains("win")) {
                    java.io.RandomAccessFile(socket, "rw").use { it.writeBytes(json) }
                } else {
                    val socketFile = File(socket)
                    if (!socketFile.exists()) return@launch
                    val channel = java.nio.channels.SocketChannel.open(java.net.StandardProtocolFamily.UNIX)
                    channel.connect(java.net.UnixDomainSocketAddress.of(socket))
                    channel.write(java.nio.ByteBuffer.wrap(json.toByteArray()))
                    channel.close()
                }
            } catch (error: Exception) {
                println("[mpv] IPC error: ${error.message}")
            }
        }
    }

    private fun playbackUserAgent(clientName: String) = when {
        clientName.contains("ANDROID") || clientName.contains("VR") -> "com.google.android.youtube/21.03.38 (Linux; U; Android 14) gzip"
        clientName.contains("IOS") || clientName.contains("IPAD") -> "com.google.ios.youtube/21.03.1 (iPhone16,2; U; CPU iOS 18_2 like Mac OS X;)"
        else -> "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0"
    }

    private fun exitDetail(exitCode: Int): String {
        val diagnostic = lastDiagnostic?.takeIf { it.isNotBlank() }?.let { ": $it" }.orEmpty()
        return "mpv exited with code $exitCode$diagnostic"
    }
}
