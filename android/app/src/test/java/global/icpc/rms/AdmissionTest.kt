package global.icpc.rms

import com.google.gson.JsonParser
import java.net.ServerSocket
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.concurrent.thread
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.assertThrows
import org.junit.Test

class AdmissionTest {
    private val identity = InstallationIdentity("phone", "Door", "http://localhost", "private-token")
    private val grant = AccessContest("round", "Round", setOf("hall_admission"))
    private val mark = TeamHistoryEntry("mark", 3, "admission.marked", null, "action", "Sam",
        100, 200, "device", null, null)
    private val ban = mark.copy(id = "ban", sequence = 4, kind = "disqualification.applied", reason = "Eligibility")
    private val state = TeamState(4, mark, null, listOf(mark), null, null)
    private fun directory(current: TeamState = state) = ContestSnapshot("round", "Round",
        listOf(Team("t7", "007", "University", "Lights", "Call desk", listOf("A", "B", "C"),
            registrationId = current.registrationId, state = current)), hallAdmissionEnabled = true)

    @Test fun accessAndLeadingZerosAreCheckedBeforePreparingAnyAction() {
        val directory = directory()
        assertNull(directory.admissionCard(grant, "7"))
        assertNull(directory.admissionCard(grant.copy(id = "other"), "007"))
        assertNull(directory.admissionCard(grant.copy(permissions = setOf("registration")), "007"))
        assertNull(directory.copy(hallAdmissionEnabled = false).admissionCard(grant, "007"))
        val draft = directory.teams.single().copy(localOperationId = "pending")
        assertNull(directory.copy(teams = listOf(draft)).admissionCard(grant, "007"))
        val team = directory.admissionCard(grant, "007")!!.team
        assertEquals(listOf("007", "Lights", "University"), listOf(team.number, team.name, team.univ))
    }

    @Test fun everyWarningIsVisibleTogetherButAKnownBanOverridesConfirmation() {
        for (registered in listOf(true, false)) for (repeat in listOf(true, false)) {
            val status = state.copy(registrationId = if (registered) "r" else null,
                latestAdmission = mark.takeIf { repeat })
            val card = directory(status).admissionCard(grant, "007")!!
            assertEquals(!registered, card.unregistered)
            assertEquals(mark.takeIf { repeat }, card.previous)
            assertEquals(!registered || repeat, card.exception)
            val command = card.request(identity)
            val json = JsonParser.parseString(command.body).asJsonObject
            assertEquals(!registered, json["confirm_unregistered"].asBoolean)
            assertEquals(repeat, json["confirm_repeat"].asBoolean)
            assertEquals(4L, json["observed_sequence"].asLong)
            assertFalse(json["offline_passage"].asBoolean)
            assertEquals(command.createdAt, json["occurred_at_ms"].asLong)
            assertFalse(json.has("installation_id"))
            val forbidden = directory(status.copy(activeDisqualification = ban)).admissionCard(grant, "007")!!
            assertEquals("Eligibility", forbidden.ban?.reason)
            assertThrows(IllegalStateException::class.java) { forbidden.request(identity) }
        }
    }

    @Test fun acceptedReceiptWarnsImmediatelyUntilServerSyncIncludesCancellationOrAnotherPhone() {
        val command = directory().admissionCard(grant, "007")!!.request(identity)
        val receipt = AdmissionHint(5, identity.displayName, command.createdAt)
        val remote = state.copy(lastSequence = 6, latestAdmission = mark.copy(actorName = "Another phone"))
        fun current(status: TeamState) = directory(status).withAdmissionHints(mapOf("t7" to receipt))
            .admissionCard(grant, "007")!!
        assertEquals("Door", current(state).previous?.actorName)
        assertEquals("Another phone", current(remote).previous?.actorName)
        assertNull(current(remote.copy(latestAdmission = null)).previous)
        assertNull(current(remote.copy(activeDisqualification = null)).ban)
        assertEquals("Eligibility", current(remote.copy(activeDisqualification = ban)).ban?.reason)
    }

    @Test fun retryBeforeAndAfterServerAcceptancePreservesTheExactOperationAcrossLossOfResponse() {
        retryAfterLostResponses(offline = false)
    }

    @Test fun offlineDeliveryAfterLostResponsesOnlyChangesTheDeliveryFlag() {
        retryAfterLostResponses(offline = true)
    }

    private fun retryAfterLostResponses(offline: Boolean) {
        ServerSocket(0).use { server ->
            server.soTimeout = 5000
            val device = identity.copy(serverUrl = "http://127.0.0.1:${server.localPort}")
            val command = directory().admissionCard(grant, "007")!!.request(device)
            val requests = CopyOnWriteArrayList<String>()
            val accepted = mutableSetOf<String>()
            val worker = thread(isDaemon = true) {
                repeat(3) { attempt ->
                    server.accept().use { socket ->
                        val reader = socket.getInputStream().bufferedReader()
                        val headers = generateSequence { reader.readLine() }.takeWhile { it.isNotEmpty() }.toList()
                        val length = headers.first { it.startsWith("Content-Length:", true) }.substringAfter(':').trim().toInt()
                        val body = buildString { repeat(length) { append(reader.read().toChar()) } }
                        requests.add(headers.joinToString("\n") + "\n" + body)
                        val id = JsonParser.parseString(body).asJsonObject["operation_id"].asString
                        if (attempt > 0) accepted.add(id)
                        if (attempt == 2) {
                            val response = """{"operation_id":"$id","outcome":"accepted","sequence":5}"""
                            socket.getOutputStream().write(("HTTP/1.1 200 OK\r\nContent-Length: ${response.length}\r\n" +
                                "Connection: close\r\n\r\n" + response).toByteArray())
                        }
                    }
                }
            }
            repeat(2) { assertEquals("pending", sendAdmission(device, command).state) }
            val delivery = if (offline) command.offlinePassage() else command
            assertEquals("accepted", sendAdmission(device, delivery).state)
            worker.join(5000)
            assertEquals(setOf(command.operationId), accepted)
            assertEquals(3, requests.size)
            assertTrue(requests.all { it.startsWith("POST /api/contests/round/teams/t7/actions ") &&
                it.contains("Authorization: Bearer private-token", true) })
            assertEquals(listOf(command.body, command.body, delivery.body), requests.map { it.substringAfterLast('\n') })
        }
    }

    @Test fun admissionReceiptCannotBeMistakenForRegistrationIntakeOrConflict() {
        assertNull(classifyOperationResponse("admission.mark", 200,
            """{"operation_id":"op","outcome":"accepted","sequence":42,"late":true}""", "op").admissionSequence)
        assertEquals("accepted", classifyOperationResponse("admission.mark", 200,
            """{"operation_id":"op","outcome":"accepted","sequence":42}""", "op").state)
        assertEquals(DeliveryOutcome("rejected", "stale_team_state"),
            classifyOperationResponse("admission.mark", 409,
                """{"operation_id":"op","outcome":"rejected","reason":"stale_team_state"}""", "op"))
        assertEquals("pending", classifyOperationResponse("admission.mark", 200,
            """{"operation_id":"other","outcome":"accepted","sequence":42}""", "op").state)
        assertEquals(DeliveryOutcome("rejected", "hall_admission_permission_required"),
            classifyOperationResponse("admission.mark", 403,
                """{"operation_id":"op","outcome":"rejected","reason":"hall_admission_permission_required"}""", "op"))
        assertEquals("pending", classifyOperationResponse("admission.mark", 503, "", "op").state)
    }
}
