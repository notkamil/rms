package global.icpc.rms

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class InstallationAccessTest {
    @Test fun `old and reduced cached grants keep only allowed actions for outstanding work`() {
        val gson = com.google.gson.Gson()
        val legacy = gson.fromJson("""{"id":"round-a","name":"A"}""", AccessContest::class.java)
        assertEquals(true, legacy.canRegister)
        assertEquals(false, legacy.canAdmit)
        val initial = InstallationAccessStatus("1234", revoked = false, contests = listOf(legacy),
            contestRequests = emptyList(), badgeRole = null, badgeSheetId = null, badgeRequests = emptyList())
        val queued = OutgoingOperation(operationId = "op", installationId = "device", serverUrl = "http://localhost",
            contestId = "round-a", badgeSheetId = null, targetKind = "team", targetId = "team", kind = "registration.edit",
            path = "/api/contests/round-a/operations", body = "{}")
        val reduced = initial.copy(contests = listOf(legacy.copy(permissions = setOf("hall_admission"))))
        val restored = gson.fromJson(gson.toJson(reduced), InstallationAccessStatus::class.java)
        assertEquals(true, initial.canRetry(queued))
        assertEquals(false, restored.canRetry(queued))
        assertEquals(false, initial.copy(revoked = true).canRetry(queued))
        assertEquals(false, initial.copy(contests = emptyList()).canRetry(queued))
        assertEquals(false, initial.canRetry(queued.copy(contestId = "round-b")))
        assertEquals(true, restored.contests.single().canAdmit)
    }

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
