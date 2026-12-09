package global.icpc.rms

import java.time.Instant
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import java.util.Locale

internal const val INITIAL_DISPLAY_OFFSET_MINUTES = 180

private val displayPattern = DateTimeFormatter.ofPattern("dd.MM.yy HH:mm:ss", Locale.ROOT)
private val compactTimePattern = DateTimeFormatter.ofPattern("HH:mm:ss", Locale.ROOT)

internal fun displayOffset(minutes: Int?): Int =
    minutes?.takeIf { it in -720..840 && it % 15 == 0 } ?: INITIAL_DISPLAY_OFFSET_MINUTES

internal fun displayTime(epochMillis: Long, offsetMinutes: Int): String {
    val checked = displayOffset(offsetMinutes)
    val offset = ZoneOffset.ofTotalSeconds(checked * 60)
    val local = displayPattern.format(Instant.ofEpochMilli(epochMillis).atOffset(offset))
    val sign = if (checked < 0) "-" else "+"
    val absolute = kotlin.math.abs(checked)
    val suffix = if (absolute % 60 == 0) "${absolute / 60}" else "${absolute / 60}:${(absolute % 60).toString().padStart(2, '0')}"
    return "$local UTC$sign$suffix"
}

internal fun displayCompactTime(epochMillis: Long, offsetMinutes: Int): String {
    val checked = displayOffset(offsetMinutes)
    val local = compactTimePattern.format(Instant.ofEpochMilli(epochMillis).atOffset(ZoneOffset.ofTotalSeconds(checked * 60)))
    val sign = if (checked < 0) "-" else "+"
    val absolute = kotlin.math.abs(checked)
    val suffix = if (absolute % 60 == 0) "${absolute / 60}" else "${absolute / 60}:${(absolute % 60).toString().padStart(2, '0')}"
    return "$local UTC$sign$suffix"
}

internal fun displayIsoTime(utc: String, offsetMinutes: Int): String =
    runCatching { displayTime(Instant.parse(utc).toEpochMilli(), offsetMinutes) }.getOrDefault(utc)
