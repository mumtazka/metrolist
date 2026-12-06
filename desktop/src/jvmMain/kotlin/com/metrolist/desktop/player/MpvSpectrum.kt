package com.metrolist.desktop.player

private val frequencies = intArrayOf(63, 125, 250, 500, 1000, 2000, 4000, 8000)
internal const val spectrumFilterLabel = "@metrolist-spectrum"

internal val spectrumFilter = buildString {
    append("$spectrumFilterLabel:lavfi=[asplit[out][meter];")
    append("[meter]aformat=channel_layouts=mono,asetnsamples=n=2048:p=0,asplit=${frequencies.size}")
    frequencies.indices.forEach { append("[band$it]") }
    append(';')
    frequencies.forEachIndexed { index, frequency ->
        append("[band$index]bandpass=f=$frequency:t=o:w=1[level$index];")
    }
    frequencies.indices.forEach { append("[level$it]") }
    append("amerge=inputs=${frequencies.size},astats=metadata=1:reset=1:")
    append("measure_perchannel=RMS_level:measure_overall=none,ametadata=print:file='-':direct=1,anullsink]")
}

internal class MpvSpectrumReader {
    private val levels = FloatArray(frequencies.size)

    fun consume(line: String, publish: (List<Float>) -> Unit): Boolean {
        if (line.startsWith("frame:")) return true
        if (!line.startsWith("lavfi.astats.")) return false
        val channel = line.removePrefix("lavfi.astats.").substringBefore('.').toIntOrNull()?.minus(1) ?: return true
        if (channel !in levels.indices) return true
        val db = line.substringAfter('=').toFloatOrNull()?.takeIf(Float::isFinite) ?: -60f
        val level = ((db + 60f) / 60f).coerceIn(0f, 1f)
        levels[channel] += (level - levels[channel]) * 0.5f
        if (channel == levels.lastIndex) publish(levels.toList())
        return true
    }
}
