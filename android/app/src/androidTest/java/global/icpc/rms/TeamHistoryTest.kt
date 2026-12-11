package global.icpc.rms

import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import org.junit.Rule
import org.junit.Test

class TeamHistoryTest {
    @get:Rule val compose = createComposeRule()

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
