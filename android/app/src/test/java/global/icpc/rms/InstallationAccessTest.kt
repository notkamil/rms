package global.icpc.rms

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class InstallationAccessTest {
    @Test fun `manual server address is normalized`() {
        assertEquals("https://checkin.example.org:8443", normalizeServerUrl("https://checkin.example.org:8443/"))
        assertEquals("http://192.168.1.50:8080", normalizeServerUrl("http://192.168.1.50:8080"))
    }

    @Test fun `manual server address rejects credentials and unsupported paths`() {
        assertThrows(IllegalArgumentException::class.java) { normalizeServerUrl("https://user:password@example.org") }
        assertThrows(IllegalArgumentException::class.java) { normalizeServerUrl("https://example.org/other-path") }
        assertThrows(IllegalArgumentException::class.java) { normalizeServerUrl("https://example.org/?code=desk-123") }
    }
}
