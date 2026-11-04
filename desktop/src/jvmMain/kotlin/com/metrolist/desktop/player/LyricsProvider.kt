/**
 * Desktop lyrics provider — fetches synced/plain lyrics from LrcLib.net API
 */

package com.metrolist.desktop.player

import io.ktor.client.*
import io.ktor.client.call.*
import io.ktor.client.engine.okhttp.*
import io.ktor.client.plugins.contentnegotiation.*
import io.ktor.client.request.*
import io.ktor.serialization.kotlinx.json.*
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import org.yaml.snakeyaml.LoaderOptions
import org.yaml.snakeyaml.Yaml
import org.yaml.snakeyaml.constructor.SafeConstructor

@Serializable
data class LrcLibTrack(
    val id: Long = 0,
    val name: String = "",
    @SerialName("trackName") val trackName: String? = null,
    @SerialName("artistName") val artistName: String? = null,
    @SerialName("albumName") val albumName: String? = null,
    val duration: Double = 0.0,
    val instrumental: Boolean = false,
    @SerialName("plainLyrics") val plainLyrics: String? = null,
    @SerialName("syncedLyrics") val syncedLyrics: String? = null,
    @SerialName("lyricsfile") val lyricsFile: String? = null,
    @SerialName("hasWordSync") val hasWordSync: Boolean = false,
)

/** A single timed line of lyrics */
data class LyricWord(
    val timeMs: Long,
    val text: String,
    val endTimeMs: Long? = null,
)

data class LyricLine(
    val timeMs: Long,
    val text: String,
    val words: List<LyricWord> = emptyList(),
)

object LyricsProvider {
    private val client = HttpClient(OkHttp) {
        install(ContentNegotiation) {
            json(Json {
                isLenient = true
                ignoreUnknownKeys = true
            })
        }
    }

    /**
     * Fetch lyrics from lrclib.net for a given song.
     * Returns synced lyrics lines if available, otherwise plain lyrics split by lines.
     */
    suspend fun fetchLyrics(
        title: String,
        artist: String,
        durationSeconds: Int,
    ): List<LyricLine>? = withContext(Dispatchers.IO) {
        try {
            val tracks: List<LrcLibTrack> = client.get("https://lrclib.net/api/search") {
                parameter("track_name", title)
                parameter("artist_name", artist)
                header("User-Agent", "Metrolist Desktop/1.0.0 (https://github.com/mumtazka/metrolist)")
            }.body()

            // Find best match by duration (within ±5 seconds)
            val match = tracks.firstOrNull { track ->
                !track.instrumental && kotlin.math.abs(track.duration - durationSeconds) <= 5
            } ?: tracks.firstOrNull { track -> !track.instrumental }

            if (match == null) return@withContext null

            // Lyricsfile contains the real word boundaries when the record has
            // word sync. It is preferred over legacy line-based LRC.
            fetchWordSyncedLyrics(match)?.let { wordSynced ->
                if (wordSynced.any { it.words.isNotEmpty() }) return@withContext wordSynced
            }

            // Prefer synced lyrics
            val synced = match.syncedLyrics
            if (!synced.isNullOrBlank()) {
                return@withContext parseSyncedLyrics(synced)
            }

            // Fall back to plain lyrics
            val plain = match.plainLyrics
            if (!plain.isNullOrBlank()) {
                return@withContext plain.lines()
                    .filter { it.isNotBlank() }
                    .mapIndexed { i, text -> LyricLine(timeMs = -1, text = text) }
            }

            null
        } catch (e: Exception) {
            println("[Lyrics] Error fetching: ${e.message}")
            null
        }
    }

    private suspend fun fetchWordSyncedLyrics(track: LrcLibTrack): List<LyricLine>? = runCatching {
        // /api/get returns lyricsfile as a YAML string. Do not request an
        // unofficial JSON format here: when it is ignored by a server, the old
        // implementation silently decoded an empty document and lost all word
        // timings.
        val resolvedTrack = client.get("https://lrclib.net/api/get/${track.id}") {
            header("User-Agent", "Metrolist Desktop/1.0.0 (https://github.com/mumtazka/metrolist)")
        }.body<LrcLibTrack>()
        parseLyricsFile(resolvedTrack.lyricsFile ?: track.lyricsFile.orEmpty())
    }.onFailure { error ->
        println("[Lyrics] Word-sync unavailable, using standard LRC: ${error.message}")
    }.getOrNull()

    /** Parse LRCLIB's Lyricsfile YAML with a safe, bounded YAML loader. */
    private fun parseLyricsFile(source: String): List<LyricLine>? {
        if (source.isBlank()) return null
        val options = LoaderOptions().apply {
            maxAliasesForCollections = 50
            nestingDepthLimit = 20
            codePointLimit = 1_000_000
        }
        val document = Yaml(SafeConstructor(options)).load<Any?>(source) as? Map<*, *> ?: return null
        if (document["version"]?.toString() != "1.0") return null
        val rawLines = document["lines"] as? List<*> ?: return null

        return rawLines.mapNotNull { rawLine ->
            val line = rawLine as? Map<*, *> ?: return@mapNotNull null
            val rawWords = line["words"] as? List<*> ?: emptyList<Any?>()
            val words = rawWords.mapNotNull { rawWord ->
                val word = rawWord as? Map<*, *> ?: return@mapNotNull null
                val start = word["start_ms"].asTimestamp() ?: return@mapNotNull null
                val text = word["text"]?.toString().orEmpty()
                if (text.isBlank()) null else LyricWord(start, text, word["end_ms"].asTimestamp())
            }
            val lineStart = line["start_ms"].asTimestamp() ?: words.firstOrNull()?.timeMs ?: -1L
            val text = line["text"]?.toString().orEmpty().ifBlank { words.joinToString("") { it.text }.trim() }
            if (lineStart < 0 || (text.isBlank() && words.isEmpty())) null
            else LyricLine(lineStart, text, words)
        }.sortedBy { it.timeMs }
    }

    private fun Any?.asTimestamp(): Long? = when (this) {
        is Number -> toLong().takeIf { it >= 0L }
        is String -> toLongOrNull()?.takeIf { it >= 0L }
        else -> null
    }

    /**
     * Parse standard LRC ([mm:ss.xx] line) and enhanced LRC
     * ([mm:ss.xx]<mm:ss.xx>word <mm:ss.xx>word) when word timestamps exist.
     */
    private fun parseSyncedLyrics(lrc: String): List<LyricLine> {
        val lineRegex = Regex("""\[(\d+):(\d+)\.(\d+)](.*)""")
        val wordRegex = Regex("""<(\d+):(\d+)\.(\d+)>""")
        return lrc.lines().mapNotNull { line ->
            lineRegex.find(line)?.let { lineMatch ->
                fun timestamp(match: MatchResult): Long {
                    val min = match.groupValues[1].toLongOrNull() ?: 0
                    val sec = match.groupValues[2].toLongOrNull() ?: 0
                    val fraction = match.groupValues[3].toLongOrNull() ?: 0
                    return min * 60_000 + sec * 1000 + if (match.groupValues[3].length == 2) fraction * 10 else fraction
                }

                val lineTimeMs = timestamp(lineMatch)
                val body = lineMatch.groupValues[4]
                val markers = wordRegex.findAll(body).toList()
                val words = markers.mapIndexedNotNull { index, marker ->
                    val word = body.substring(
                        marker.range.last + 1,
                        markers.getOrNull(index + 1)?.range?.first ?: body.length,
                    ).trim()
                    if (word.isBlank()) null else LyricWord(timestamp(marker), word)
                }
                val text = if (markers.isEmpty()) body.trim() else words.joinToString(" ") { it.text }
                LyricLine(timeMs = lineTimeMs, text = text, words = words)
            }
        }.sortedBy { it.timeMs }
    }
}
