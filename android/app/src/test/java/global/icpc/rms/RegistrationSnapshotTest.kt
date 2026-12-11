package global.icpc.rms

import com.google.gson.JsonParser
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RegistrationSnapshotTest {
    @Test fun queuedUpdateCarriesCompleteTypedBeforeAndAfter() {
        val team = Team(id = "team-1", number = "071", univ = "Eastgate", name = "Squad",
            organizerComment = "", slots = listOf("Ada", "Bob", null), sourceRevision = 4,
            registrationVersion = 2, freeComment = "Old note", receivedMaterials = setOf("shirt"),
            participantChanges = listOf(ParticipantChangeDraft(1, "absent", absenceReasonText = "Ill")))
        val before = registrationSnapshot(team, 2)
        val after = registrationSnapshot(team.copy(freeComment = "New note", receivedMaterials = setOf("bag")), 3)
        val started = System.currentTimeMillis()
        val root = JsonParser.parseString(intakeBody("op-1", "phone-1", team.id,
            "registration.edit", """{"operation_id":"op-1","base_version":2}""", before, after)).asJsonObject
        val payload = root.getAsJsonObject("payload")
        assertEquals(true, payload.get("occurred_at_ms")?.asLong?.let { it in started..System.currentTimeMillis() })
        assertEquals(2L, payload.getAsJsonObject("before_snapshot").get("version").asLong)
        assertEquals(3L, payload.getAsJsonObject("after_snapshot").get("version").asLong)
        assertEquals(4L, payload.getAsJsonObject("after_snapshot").get("source_revision").asLong)
        assertEquals("Old note", payload.getAsJsonObject("before_snapshot").get("free_comment").asString)
        assertEquals("New note", payload.getAsJsonObject("after_snapshot").get("free_comment").asString)
        assertEquals(1, payload.getAsJsonObject("before_snapshot").getAsJsonArray("participant_changes").size())
        assertEquals("shirt", payload.getAsJsonObject("before_snapshot").getAsJsonArray("received_materials")[0].asString)
        assertFalse(payload.getAsJsonObject("before_snapshot").has("organizer_comment_ack"))
    }

    @Test fun batchRetryReusesPersistedActionTimeAndLeavesLegacyPayloadUntouched() {
        fun operation(id: String, body: String) = OutgoingOperation(
            operationId = id, installationId = "phone", serverUrl = "http://localhost:8080",
            contestId = "contest", badgeSheetId = null, targetKind = "team", targetId = "team",
            kind = "registration.edit", path = "/api/contests/contest/operations", body = body)
        val old = operation("old", """{"operation_id":"old","payload":{"base_version":0}}""")
        val current = operation("new", """{"operation_id":"new","payload":{"base_version":1,"occurred_at_ms":1234567}}""")
        val retryWithNewClock = current.copy(body = current.body.replace("1234567", "9999999"))
        assertTrue(current.sameQueuedRequest(retryWithNewClock))
        assertFalse(current.sameQueuedRequest(retryWithNewClock.copy(body = retryWithNewClock.body
            .replace("\"base_version\":1", "\"base_version\":2"))))
        val retryOld = old.copy(body = """{"operation_id":"old","payload":{"base_version":0,"occurred_at_ms":9999999}}""")
        assertTrue(old.sameQueuedRequest(retryOld))
        val first = intakeBatchBody(listOf(old, current))
        val retry = intakeBatchBody(listOf(old.copy(state = "sending"), current.copy(state = "sending")))
        assertEquals(first, retry)
        val sent = JsonParser.parseString(retry).asJsonObject.getAsJsonArray("operations")
        assertEquals(JsonParser.parseString(old.body), sent[0])
        assertEquals(1234567L, sent[1].asJsonObject.getAsJsonObject("payload").get("occurred_at_ms").asLong)
    }
}
