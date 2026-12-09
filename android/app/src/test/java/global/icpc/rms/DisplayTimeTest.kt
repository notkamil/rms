package global.icpc.rms

import org.junit.Assert.assertEquals
import org.junit.Test
import java.time.Instant
import java.util.TimeZone

class DisplayTimeTest {
    @Test fun oneInstantUsesConfiguredOffsetRegardlessOfDeviceZone() {
        val original = TimeZone.getDefault()
        try {
            TimeZone.setDefault(TimeZone.getTimeZone("America/Los_Angeles"))
            val instant = Instant.parse("2026-11-29T11:17:22.627Z").toEpochMilli()
            assertEquals("29.11.26 14:17:22 UTC+3", displayTime(instant, 180))
            assertEquals("29.11.26 07:47:22 UTC-3:30", displayTime(instant, -210))
            assertEquals("29.11.26 17:02:22 UTC+5:45", displayTime(instant, 345))
            assertEquals("29.11.26 11:17:22 UTC+0", displayTime(instant, 0))
            assertEquals("14:17:22 UTC+3", displayCompactTime(instant, 180))
            assertEquals("07:47:22 UTC-3:30", displayCompactTime(instant, -210))
            assertEquals(180, displayOffset(null))
            assertEquals(180, displayOffset(841))
            assertEquals(180, displayOffset(31))
            assertEquals("29.11.26 14:17:22 UTC+3", displayIsoTime("2026-11-29T11:17:22.627Z", 180))
        } finally { TimeZone.setDefault(original) }
    }
}
