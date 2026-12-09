package global.icpc.rms

import com.google.gson.JsonParser
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class RegistrationSnapshotTest {
    @Test fun queuedUpdateCarriesCompleteTypedBeforeAndAfter() {
        val team = Team(id = "team-1", number = "071", univ = "Eastgate", name = "Squad",
            organizerComment = "", slots = listOf("Ada", "Bob", null), sourceRevision = 4,
            registrationVersion = 2, freeComment = "Old note", receivedMaterials = setOf("shirt"),
            participantChanges = listOf(ParticipantChangeDraft(1, "absent", absenceReasonText = "Ill")))
        val before = registrationSnapshot(team, 2)
        val after = registrationSnapshot(team.copy(freeComment = "New note", receivedMaterials = setOf("bag")), 3)
        val root = JsonParser.parseString(intakeBody("op-1", "phone-1", team.id,
            "registration.edit", """{"operation_id":"op-1","base_version":2}""", before, after)).asJsonObject
        val payload = root.getAsJsonObject("payload")
        assertEquals(2L, payload.getAsJsonObject("before_snapshot").get("version").asLong)
        assertEquals(3L, payload.getAsJsonObject("after_snapshot").get("version").asLong)
        assertEquals(4L, payload.getAsJsonObject("after_snapshot").get("source_revision").asLong)
        assertEquals("Old note", payload.getAsJsonObject("before_snapshot").get("free_comment").asString)
        assertEquals("New note", payload.getAsJsonObject("after_snapshot").get("free_comment").asString)
        assertEquals(1, payload.getAsJsonObject("before_snapshot").getAsJsonArray("participant_changes").size())
        assertEquals("shirt", payload.getAsJsonObject("before_snapshot").getAsJsonArray("received_materials")[0].asString)
        assertFalse(payload.getAsJsonObject("before_snapshot").has("organizer_comment_ack"))
    }
}
