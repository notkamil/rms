package global.icpc.rms

import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test

class AdmissionScreenTest {
    @get:Rule val compose = createComposeRule()

    private val identity = InstallationIdentity("phone", "Door", "http://localhost", "token")
    private val grant = AccessContest("round", "Round", setOf("hall_admission"))
    private val previous = TeamHistoryEntry("mark", 1, "admission.marked", null, "action", "Volunteer A",
        1000, 3000, "device", null, null)
    private val state = TeamState(1, previous, null, listOf(previous), null, null)
    private val team = Team("t", "007", "University", "Lights", "See desk", listOf("Ada", null, null), state = state)
    private val directory = ContestSnapshot("round", "Round", listOf(team), hallAdmissionEnabled = true)

    @Test fun offlineAtStartupSavesBeforeReturningToNumberEntry() {
        val choices = mutableListOf<Boolean>()
        compose.setContent {
            AdmissionScreen(identity, grant, directory, emptyList(), 0, offline = true,
                send = { _, _, offline -> choices.add(offline); DeliveryOutcome("queued_local") })
        }
        compose.onNodeWithTag("team-number-input").performTextInput("007")
        compose.onNodeWithText("Admit anyway offline").performClick()
        compose.onNodeWithText("Team 007 saved on this device.", substring = true).assertExists()
        compose.onNodeWithTag("team-number-input").assertTextEquals("")
        assertEquals(listOf(true), choices)
    }

    @Test fun offlineAtStartupShowsAllWarningsIncludingTheLocalPassAndAHigherPriorityBan() {
        val local = directory.admissionCard(grant, "007")!!.request(identity).offlinePassage()
        val banned = state.copy(activeDisqualification = previous.copy(reason = "Eligibility"))
        val snapshot = directory.copy(teams = listOf(team.copy(state = banned)))
        compose.setContent {
            AdmissionScreen(identity, grant, snapshot, listOf(local), 0, offline = true,
                send = { _, _, _ -> error("must not admit") })
        }
        compose.onNodeWithTag("team-number-input").performTextInput("007")
        compose.onNodeWithText("Offline. Team details may be out of date.").assertExists()
        compose.onNodeWithText("No confirmed registration").assertExists()
        compose.onNodeWithText("Admission on this device by Door", substring = true).assertExists()
        compose.onNodeWithText("Admitted by Volunteer A · 01.01.70 00:00:01 UTC+0").assertExists()
        compose.onNodeWithText("Disqualified · Eligibility").assertExists()
        compose.onNodeWithTag("admit").assertDoesNotExist()
        compose.onNodeWithText("Continue offline and keep trying to send").assertDoesNotExist()
    }

    @Test fun offlineChoiceAfterTimeoutSurvivesStorageFailureAndRefreshWithoutChangingIdentity() {
        val requests = mutableListOf<Pair<OutgoingOperation, Boolean>>()
        val snapshot = mutableStateOf(directory)
        compose.setContent {
            AdmissionScreen(identity, grant, snapshot.value, emptyList(), 0, send = { _, command, offline ->
                requests.add(command to offline)
                when (requests.size) {
                    1 -> DeliveryOutcome("pending")
                    2 -> error("storage unavailable")
                    else -> DeliveryOutcome("queued_local")
                }
            })
        }
        compose.onNodeWithTag("team-number-input").performTextInput("007")
        compose.onNodeWithText("Admit anyway").performClick()
        compose.onNodeWithText("Retry request").assertExists()
        compose.runOnIdle {
            snapshot.value = directory.copy(teams = listOf(team.copy(state = state.copy(lastSequence = 2))))
        }
        compose.onNodeWithText("Continue offline and keep trying to send").performClick()
        compose.onNodeWithText("Could not save the request.", substring = true).assertExists()
        compose.onNodeWithText("007 · Lights").assertExists()
        compose.onNodeWithText("Continue offline and keep trying to send").performClick()
        compose.onNodeWithTag("team-number-input").assertExists()
        assertEquals(listOf(false, true, true), requests.map { it.second })
        assertEquals(1, requests.map { it.first }.distinct().size)
    }


    @Test fun timeoutKeepsBothWarningsAndTheOriginalRequestUntilSuccessfulRetry() {
        val requests = mutableListOf<OutgoingOperation>()
        compose.setContent {
            AdmissionScreen(identity, grant, directory, emptyList(), 0, send = { _, command, _ ->
                requests.add(command)
                if (requests.size == 1) DeliveryOutcome("pending") else DeliveryOutcome("accepted", admissionSequence = 2)
            })
        }
        compose.onNodeWithTag("team-number-input").performTextInput("007")
        compose.onNodeWithText("007 · Lights").assertExists()
        compose.onNodeWithText("University").assertExists()
        compose.onNodeWithText("No confirmed registration").assertExists()
        compose.onNodeWithText("Admitted by Volunteer A · 01.01.70 00:00:01 UTC+0").assertExists()
        compose.onNodeWithText("Admit anyway").performClick()
        compose.onNodeWithText("Retry request").performClick()
        compose.onNodeWithText("007 · Lights").assertDoesNotExist()
        compose.onNodeWithTag("team-number-input").assertTextEquals("")
        assertEquals(2, requests.size)
        assertEquals(requests.first(), requests.last())
    }

    @Test fun refreshedBanDisablesMarkUntilLiftAndCancellationLeaveAnOrdinaryPass() {
        val snapshot = mutableStateOf(directory)
        compose.setContent {
            AdmissionScreen(identity, grant, snapshot.value, emptyList(), 0,
                send = { _, _, _ -> error("must not send") })
        }
        compose.onNodeWithTag("team-number-input").performTextInput("007")
        compose.runOnIdle {
            val banned = state.copy(activeDisqualification = previous.copy(reason = "Eligibility"))
            snapshot.value = directory.copy(teams = listOf(team.copy(state = banned)))
        }
        compose.onNodeWithText("Disqualified · Eligibility").assertExists()
        compose.onNodeWithTag("admit").assertDoesNotExist()
        compose.runOnIdle {
            val lifted = state.copy(registrationId = "r", latestAdmission = null)
            snapshot.value = directory.copy(teams = listOf(team.copy(registrationId = "r", state = lifted)))
        }
        compose.onNodeWithText("Admit team").assertExists()
        compose.onNodeWithText("Disqualified · Eligibility").assertDoesNotExist()
    }
}
