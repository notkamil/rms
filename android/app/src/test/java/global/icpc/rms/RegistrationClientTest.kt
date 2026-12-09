package global.icpc.rms

import com.google.gson.JsonParser
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.ServerSocket
import java.util.concurrent.atomic.AtomicReference

class RegistrationClientTest {
    @Test
    fun requestKeepsOperationIdSourceRevisionAndAcknowledgment() {
        val body = JsonParser.parseString(
            confirmationBody("operation-1", "installation-1", 4, RegistrationDraft(organizerCommentAcknowledged = true)),
        ).asJsonObject
        assertEquals("operation-1", body.get("operation_id").asString)
        assertEquals("installation-1", body.get("installation_id").asString)
        assertEquals(4, body.get("source_revision").asInt)
        assertEquals(0, body.get("base_version").asInt)
        assertTrue(body.get("organizer_comment_ack").asBoolean)
    }

    @Test
    fun requestCarriesStructuredParticipantChangesAndFreeComment() {
        val draft = RegistrationDraft(
            participantChanges = listOf(ParticipantChangeDraft(2, "replacement", replacementSurname = "Park", replacementReasonText = "Approved")),
            freeComment = "Volunteer note",
        )
        val body = JsonParser.parseString(confirmationBody("operation-2", "installation-1", 4, draft)).asJsonObject
        assertEquals("Volunteer note", body.get("free_comment").asString)
        val change = body.getAsJsonArray("participant_changes")[0].asJsonObject
        assertEquals(2, change.get("slot_no").asInt)
        assertEquals("replacement", change.get("kind").asString)
        assertEquals("Park", change.get("replacement_surname").asString)
        assertEquals("Approved", change.get("replacement_reason_text").asString)
    }

    @Test
    fun editAndLateMaterialBodiesKeepVersionsAndSeparatePayloads() {
        val draft = RegistrationDraft(freeComment = "Revised", receivedMaterials = setOf("TRD"))
        val edit = JsonParser.parseString(editBody("edit-1", "device-1", 4, 2, draft)).asJsonObject
        assertEquals(4, edit.get("source_revision").asInt)
        assertEquals(2, edit.get("base_version").asInt)
        assertEquals("Revised", edit.get("free_comment").asString)
        assertEquals("TRD", edit.getAsJsonArray("received_materials")[0].asString)
        val late = JsonParser.parseString(lateMaterialsBody("late-1", "device-1", 3, setOf("DICT"))).asJsonObject
        assertEquals(3, late.get("base_version").asInt)
        assertEquals("DICT", late.getAsJsonArray("received_materials")[0].asString)
        assertTrue(!late.has("participant_changes"))
        assertTrue(!late.has("free_comment"))
        val comment = JsonParser.parseString(commentBody("comment-1", "device-1", 5, "Only general text")).asJsonObject
        assertEquals(5, comment.get("base_version").asInt)
        assertEquals("Only general text", comment.get("free_comment").asString)
        assertTrue(!comment.has("participant_changes"))
        assertTrue(!comment.has("received_materials"))
    }

    @Test
    fun sendsAuthenticatedConfirmationToSelectedTeam() {
        val request = AtomicReference<String>()
        ServerSocket(0).use { server ->
            server.soTimeout = 5_000
            val worker = Thread {
                server.accept().use { socket ->
                    socket.soTimeout = 5_000
                    val reader = socket.getInputStream().bufferedReader()
                    val headers = reader.lineSequence().takeWhile { it.isNotEmpty() }.toList()
                    val length = headers.first { it.startsWith("Content-Length:", true) }
                        .substringAfter(':').trim().toInt()
                    val body = CharArray(length)
                    var read = 0
                    while (read < length) {
                        val count = reader.read(body, read, length - read)
                        check(count > 0)
                        read += count
                    }
                    request.set(headers.joinToString("\n") + "\n" + String(body))
                    val response = """{"operation_id":"operation-1","outcome":"accepted","registration_id":"registration-1","version":1,"status":"REGISTRED","reason":null}"""
                    val bytes = response.toByteArray(Charsets.UTF_8)
                    val header = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${bytes.size}\r\nConnection: close\r\n\r\n"
                    socket.getOutputStream().write(header.toByteArray(Charsets.UTF_8) + bytes)
                }
            }
            worker.start()
            val result = RegistrationClient("http://127.0.0.1:${server.localPort}", "test-token")
                .confirm("contest-1", Team("team-007", "007", "Northbridge", "Northern Lights", "Bring consent", listOf("A", null, null), 4), "operation-1", "installation-1", RegistrationDraft(organizerCommentAcknowledged = true))
            worker.join(5_000)
            assertEquals("accepted", result.outcome)
            assertEquals("REGISTRED", result.status)
            assertTrue(request.get().contains("POST /api/dev/contests/contest-1/teams/team-007/registrations HTTP/1.1"))
            assertTrue(request.get().contains("Authorization: Bearer test-token", true))
            assertTrue(request.get().contains("\"source_revision\":4"))
        }
    }
}
