package global.icpc.rms

import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import java.net.ServerSocket
import java.util.concurrent.atomic.AtomicReference
import kotlin.concurrent.thread
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class TeamHistoryTest {
    @get:Rule val compose = createComposeRule()

    @Test fun freshHallOnlyPhoneCanReadAnotherRegistrarsConflictWithoutResolutionControls() {
        val snapshot = parseContestSnapshot("""{"id":"c","name":"Round","hall_admission_enabled":true,
            "teams":[{"id":"t","number":"007","name":"Lights","univ":"U","organizer_comment":"",
              "slots":["Ada",null,null],"source_revision":1,"registration_id":"r","registration_version":2,
              "team_state":{"registration_id":"r","registration_version":2,"last_sequence":2,"history":[
                {"id":"remote-op","source":"service","actor_name":"Registrar","kind":"comment.update",
                 "time_source":"server","occurred_at_ms":10,"received_at_ms":10,"outcome":"conflict",
                 "conflict_id":"conflict-7"}]}}]}""")
        val response = """{"id":"conflict-7","contest_id":"c","team_id":"t","team_number":"007",
            "operation_id":"remote-op","author":{"name":"Alice#1234"},"current_author":{"name":"Bob#5678"},
            "base_snapshot":{"version":1,"source_revision":1,"free_comment":"Initial note"},
            "current_snapshot":{"version":2,"source_revision":1,"free_comment":"Server note","received_materials":["pack"]},
            "proposed_snapshot":{"version":2,"source_revision":1,"free_comment":"Proposed note",
                "participant_changes":[{"slot_no":1,"kind":"absent","absence_reason_text":"Ill"}]}}"""
        val request = AtomicReference<String>()
        ServerSocket(0).use { server ->
            server.soTimeout = 15000
            val device = InstallationIdentity("new", "Door", "http://127.0.0.1:${server.localPort}", "hall-token")
            val grant = AccessContest("c", "Round", setOf("hall_admission"))
            compose.setContent {
                MaterialTheme { AdmissionScreen(device, grant, snapshot, emptyList(), 0,
                    send = { _, _, _ -> error("read only") }) }
            }
            compose.onNodeWithTag("team-number-input").performTextInput("007")
            compose.onNodeWithText("Operations history (1)").performScrollTo().performClick()
            val worker = thread(isDaemon = true) {
                server.accept().use { socket ->
                    request.set(socket.getInputStream().bufferedReader().lineSequence()
                        .takeWhile { it.isNotEmpty() }.joinToString("\n"))
                    socket.getOutputStream().write(("HTTP/1.1 200 OK\r\nContent-Length: ${response.length}\r\n" +
                        "Connection: close\r\n\r\n" + response).toByteArray())
                }
            }
            compose.onNodeWithText("View conflict").performScrollTo().performClick()
            compose.waitUntil(10000) {
                compose.onAllNodesWithText("Proposed note", substring = true).fetchSemanticsNodes().isNotEmpty()
            }
            worker.join(5000)
            assertTrue(request.get().startsWith("GET /api/contests/c/conflicts/conflict-7 "))
            assertTrue(request.get().contains("Authorization: Bearer hall-token", ignoreCase = true))
            for (value in listOf("Alice#1234", "Bob#5678", "Initial note", "Server note", "Ill", "pack")) {
                assertTrue(compose.onAllNodesWithText(value, substring = true).fetchSemanticsNodes().isNotEmpty())
            }
            for (label in listOf("Save resolution", "Edit", "Server", "Phone")) {
                compose.onNodeWithText(label).assertDoesNotExist()
            }
        }
    }

    @Test
    fun teamCardShowsBothTimesAndSeparatesEarlierAuditFromMigrationAndServiceRecords() {
        val old = TeamHistoryEntry("a", null, "registration.confirm", null, "legacy",
            "Registrar", 0L, 0L, "server", null, null)
        val state = TeamState(2, null, null, listOf(
            old,
            old.copy(id = "b", sequence = 1, source = "migration", kind = "registration.initial", actorName = "System"),
            old.copy(id = "c", sequence = 2, source = "action", kind = "registration.changed",
                operationKind = "comment.update", actorName = "Remote volunteer", timeSource = "device", receivedAtMs = 5000L),
            old.copy(id = "d", source = "service", kind = "sheets.delivery", outcome = "blocked"),
        ), registrationId = "reg", registrationVersion = 4)
        val team = Team("t", "007", "University", "Lights", "", listOf("A", null, null),
            registrationId = null, registrationVersion = 5, state = state)
        compose.setContent { MaterialTheme { TeamStateCard(team, true, 180) } }
        compose.onNodeWithText("Registration confirmed").assertExists()
        compose.onNodeWithText("Not admitted").assertExists()
        compose.onNodeWithText("No active disqualification").assertExists()
        compose.onNodeWithText("Operations history (4)").performClick()
        compose.onNodeWithText("Initial transfer · System").assertExists()
        compose.onNodeWithText("Action · Remote volunteer").assertExists()
        compose.onNodeWithText("Received 01.01.70 03:00:05 UTC+3").assertExists()
        compose.onNodeWithText("sheets.delivery · blocked").assertExists()
    }
}
