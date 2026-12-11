package global.icpc.rms

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.graphics.Color
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import java.io.IOException
import java.util.UUID

class TeamSearchScreenTest {
    @get:Rule val composeRule = createComposeRule()

    @Test
    fun disqualificationClosesNewRegistrationAndShowsReason() {
        val team = Team("t", "007", "University", "Lights", "", listOf("Ada", null, null))
        val ban = TeamHistoryEntry("ban", 1, "disqualification.applied", null, "action", "Admin",
            10, 11, "server", "Eligibility", null)
        val original = ContestSnapshot("contest", "Round", listOf(team))
        val banned = original.copy(teams = listOf(team.copy(state = TeamState(1, null, ban, listOf(ban), null, null))))
        val refresh = mutableStateOf(0)
        composeRule.setContent {
            TeamSearchScreen(config = DevContestConfig("http://localhost", "contest", "Round", "token", true, false),
                initialTeamNumber = "007", initialSnapshot = original, loadSnapshot = { original },
                cachedSnapshot = { LocalContestView(banned, 1) }, refreshTick = refresh.value,
                confirmRegistration = { _, _, _, _ -> error("must not submit") })
        }
        composeRule.onNodeWithTag("begin-team-registration").performClick()
        composeRule.runOnIdle { refresh.value++ }
        composeRule.onNodeWithText("Disqualified · Eligibility").assertExists()
        composeRule.onNodeWithTag("begin-team-registration").assertIsNotEnabled()
    }

    @Test
    fun reducingPermissionsClosesAnOpenEditAndKeepsTeamDetails() {
        val writable = mutableStateOf(true)
        val team = Team("t", "007", "University", "Lights", "", listOf("Ada", null, null),
            registrationId = "r", registrationVersion = 1, freeComment = "Keep visible", receivedMaterials = setOf("pack"))
        val snapshot = ContestSnapshot("contest", "Round", listOf(team))
        composeRule.setContent {
            TeamSearchScreen(config = DevContestConfig("http://localhost", "contest", "Round", "token", true, false),
                initialTeamNumber = "007", initialSnapshot = snapshot, loadSnapshot = { snapshot },
                canRegister = writable.value, confirmRegistration = { _, _, _, _ -> error("must not submit") })
        }
        composeRule.onNodeWithTag("edit-team-comment").performClick()
        composeRule.runOnIdle { writable.value = false }
        composeRule.onNodeWithText("Registrar comment: Keep visible").assertExists()
        composeRule.onNodeWithText("Received materials: pack").assertExists()
        for (tag in listOf("edit-team-materials", "edit-team-comment", "edit-team-full")) {
            composeRule.onNodeWithTag(tag).assertIsNotEnabled()
        }
        composeRule.onNodeWithTag("clear-team-result").assertIsEnabled()
    }

    @Test
    fun teamsDirectoryRendersLongMixedScriptTextAndSearchesSyntheticSurname() {
        val longName = "龍と猫 👩🏽‍💻 ${"сверхдлинное название ".repeat(20)}"
        val team = Team("team-007", "007", "Үлгі мектебі + Школа Лунного Моста", longName,
            "", listOf("Айдана Тестова-Нұр", "de la Luna", "O'Феникс"))
        val snapshot = ContestSnapshot("contest-a", "Fictional contest", listOf(team))
        composeRule.setContent {
            TeamsScreen(
                config = DevContestConfig("http://127.0.0.1:8080", "contest-a", "Fictional contest", "token", true, false),
                cachedSnapshot = { LocalContestView(snapshot, 1_000L) },
                loadSnapshot = { snapshot },
                confirmRegistration = { _, _, _, _ -> error("not used") },
                editRegistration = { _, _, _, _ -> error("not used") },
                updateMaterials = { _, _, _, _ -> error("not used") },
                editComment = { _, _, _, _ -> error("not used") },
                onFormStateChange = {},
            )
        }
        composeRule.onNodeWithText("Search teams or participants").performTextInput("Тестова-Нұр")
        composeRule.onNodeWithText("007 · $longName").assertExists()
        composeRule.onNodeWithText("007 · $longName").performClick()
        composeRule.onNodeWithText("Contestant 2: de la Luna").assertExists()
    }

    @Test
    fun recentShowsThreeActionsThenOverflowOnlyWhenMoreExist() {
        val snapshot = ContestSnapshot("contest-a", "Contest A", (1L..4L).map { sequence ->
            Team("team-$sequence", sequence.toString().padStart(3, '0'), "University", "Team $sequence", "",
                listOf(null, null, null))
        })
        val operations = mutableStateOf((1L..4L).map { sequence ->
            OutgoingOperation(sequenceNo = sequence, operationId = "op-$sequence", installationId = "installation-a",
                serverUrl = "http://localhost:8080", contestId = "contest-a", badgeSheetId = null,
                targetKind = "team", targetId = "team-$sequence", kind = "registration.confirm",
                path = "/api/test", body = "{}", state = "accepted")
        })
        composeRule.setContent {
            CheckInTheme { ContestOverview(snapshot, operations.value, "contest-a") }
        }
        composeRule.onNodeWithTag("recent-action-op-4").assertExists()
        composeRule.onNodeWithTag("recent-action-op-3").assertExists()
        composeRule.onNodeWithTag("recent-action-op-2").assertExists()
        composeRule.onNodeWithTag("recent-action-op-1").assertDoesNotExist()
        composeRule.onNodeWithTag("recent-overflow").assertExists()
        composeRule.onNodeWithContentDescription("More actions in Synchronization").assertExists()

        composeRule.runOnIdle { operations.value = operations.value.dropLast(1) }
        composeRule.onNodeWithTag("recent-action-op-1").assertExists()
        composeRule.onNodeWithTag("recent-overflow").assertDoesNotExist()
    }

    @Test
    fun teamsDirectoryShowsRegisteredNoticeWithDetailsAndActions() {
        val snapshot = ContestSnapshot("contest-a", "Contest A", listOf(
            Team("team-007", "007", "Northbridge University", "Northern Lights", "", listOf("Ada", null, null),
                registrationId = "reg-007", registrationVersion = 1, sheetsState = "delivered",
                freeComment = "Needs help", receivedMaterials = setOf("dictionary"),
                participantChanges = listOf(ParticipantChangeDraft(1, "replacement",
                    replacementName = "Avery", replacementReasonText = "Name correction"))),
            Team("team-058", "058", "Hillcrest Academy", "Loop Lanterns", "", listOf("Nina", null, null)),
        ))
        composeRule.setContent {
            TeamsScreen(
                config = DevContestConfig("http://127.0.0.1:8080", "contest-a", "Contest A", "token", true, false),
                cachedSnapshot = { LocalContestView(snapshot, 1_000L) },
                loadSnapshot = { snapshot },
                confirmRegistration = { _, _, _, _ -> error("opening must not mutate") },
                editRegistration = { _, _, _, _ -> error("opening must not mutate") },
                updateMaterials = { _, _, _, _ -> error("opening must not mutate") },
                editComment = { _, _, _, _ -> error("opening must not mutate") },
                onFormStateChange = {},
            )
        }
        composeRule.onNodeWithText("Contest A").assertIsDisplayed()
        composeRule.onNodeWithText("Search teams or participants").performTextInput("Avery")
        composeRule.onNodeWithText("007 · Northern Lights").performClick()
        composeRule.onNodeWithText("Team already registered").assertIsDisplayed()
        composeRule.onNodeWithTag("registered-team-notice").assertIsDisplayed()
        composeRule.onNodeWithTag("registered-team-summary").assertExists()
        composeRule.onNodeWithTag("summary-slot-1-card").assertExists()
        composeRule.onNodeWithText("Replacement: Avery (Name correction)").assertExists()
        composeRule.onNodeWithText("Received materials: dictionary").assertExists()
        composeRule.onNodeWithText("Auto comment: Replacement: Ada → Avery (Name correction)").assertExists()
        composeRule.onNodeWithText("Registrar comment: Needs help").assertExists()
        composeRule.onNodeWithText("Status: Registered with comment").assertExists()
        composeRule.onNodeWithTag("old-badge-warning").assertDoesNotExist()
        composeRule.onNodeWithText("Registered. Registration ID: reg-007").assertDoesNotExist()
        composeRule.onNodeWithText("Sheets: delivered").assertDoesNotExist()
        composeRule.onNodeWithTag("edit-team-materials").assertIsDisplayed()
        composeRule.onNodeWithTag("edit-team-comment").assertIsDisplayed()
        composeRule.onNodeWithTag("edit-team-full").assertIsDisplayed()
        composeRule.onNodeWithContentDescription("Edit materials").assertIsDisplayed()
        composeRule.onNodeWithContentDescription("Edit comment").assertIsDisplayed()
        composeRule.onNodeWithContentDescription("Full edit").assertIsDisplayed()
        composeRule.onNodeWithTag("clear-team-result").performClick()
        composeRule.onNodeWithText("007 · Northern Lights").assertIsDisplayed()
    }

    @Test
    fun replacementSummaryWarnsWhenAutomaticBadgesAreUnavailable() {
        val team = Team("team-007", "007", "Northbridge", "Lights", "", listOf("Ada", null, null),
            registrationId = "reg-1", registrationVersion = 1,
            participantChanges = listOf(ParticipantChangeDraft(1, "replacement", replacementName = "Avery")))
        composeRule.setContent {
            RegistrationFlow(team = team, materialTypes = emptyList(), automaticBadgesConfigured = false,
                editing = true, confirmRegistration = { _, _, _ -> error("not used") },
                saveChanges = { _, _, _ -> error("not used") }, onExit = {}, onFinished = {})
        }
        composeRule.onNodeWithContentDescription("Continue").performClick()
        composeRule.onNodeWithContentDescription("Continue").performClick()
        composeRule.onNodeWithTag("replacement-badge-warning").performScrollTo().assertIsDisplayed()
    }

    @Test
    fun appThemeUsesMaterialLightPalette() {
        var background: Color? = null
        var onBackground: Color? = null
        composeRule.setContent {
            CheckInTheme {
                background = MaterialTheme.colorScheme.background
                onBackground = MaterialTheme.colorScheme.onBackground
                Text("Theme probe")
            }
        }
        composeRule.waitForIdle()
        val resources = InstrumentationRegistry.getInstrumentation().targetContext
        assertEquals(Color(resources.getColor(R.color.md_background)), background)
        assertEquals(Color(resources.getColor(R.color.md_on_background)), onBackground)
    }

    @Test
    fun serverOperationCodesHaveEnglishLabels() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        assertEquals(context.getString(R.string.reason_version_mismatch),
            operationReasonLabel(context, "base_version_mismatch"))
        assertEquals(context.getString(R.string.reason_unknown_response, "future_code"),
            operationReasonLabel(context, "future_code"))
    }

    @Test
    fun searchesCachedTeamsThroughManualNumberInput() {
        val snapshot = ContestSnapshot(
            id = "test-contest",
            name = "Test contest",
            teams = listOf(
                Team("team-007", "007", "Northbridge", "Northern Lights", "", listOf("Ada", "Leo", "Mira")),
                Team("team-058", "058", "Hillcrest", "Loop Lanterns", "", listOf("Nina", null, null)),
            ),
        )
        composeRule.setContent {
            TeamSearchScreen(
                config = DevContestConfig("http://127.0.0.1:8080", "test-contest", "Test contest", "test-token", true),
                loadSnapshot = { snapshot },
                confirmRegistration = { _, _, _, _ -> ConfirmationResult("accepted", "REGISTRED", null) },
            )
        }
        composeRule.onNodeWithText("Test contest").performClick()
        composeRule.onNodeWithTag("team-number-input").performTextInput("00")
        composeRule.onNodeWithTag("hide-check-in-keyboard").assertIsDisplayed()
        composeRule.onNodeWithTag("enter-team-number").assertDoesNotExist()
        composeRule.onNodeWithTag("finish-check-in-input").assertDoesNotExist()
        assertTrue(composeRule.onAllNodesWithText("007 · Northern Lights").fetchSemanticsNodes().isEmpty())
        composeRule.onNodeWithTag("team-number-input").performTextInput("7")
        composeRule.onNodeWithText("007 · Northern Lights").assertIsDisplayed()
        composeRule.onNodeWithTag("hide-check-in-keyboard").assertDoesNotExist()
        composeRule.onNodeWithTag("team-number-input").performTextReplacement("058")
        composeRule.onNodeWithText("Contestant 2: [EMPTY]").assertIsDisplayed()
        composeRule.onNodeWithTag("team-number-input").performTextReplacement("999")
        composeRule.onNodeWithText("Team 999 not found in the cached snapshot").assertIsDisplayed()
        composeRule.onNodeWithTag("clear-team-result").performClick()
        composeRule.onNodeWithTag("enter-team-number").assertIsDisplayed()
    }

    @Test
    fun organizerCommentMustBeAcknowledgedBeforeRegistration() {
        var confirmed = 0
        val team = Team("team-007", "007", "Northbridge", "Northern Lights", "Bring consent", listOf("Ada", null, null))
        composeRule.setContent {
            TeamSearchScreen(
                config = DevContestConfig("http://127.0.0.1:8080", "test-contest", "Test contest", "test-token", true),
                loadSnapshot = { ContestSnapshot("test-contest", "Test contest", listOf(team)) },
                confirmRegistration = { _, selected, operationId, draft ->
                    assertEquals(team.id, selected.id)
                    UUID.fromString(operationId)
                    assertEquals(true, draft.organizerCommentAcknowledged)
                    confirmed++
                    ConfirmationResult("accepted", "REGISTRED", null)
                },
            )
        }
        composeRule.onNodeWithText("Test contest").performClick()
        composeRule.onNodeWithTag("team-number-input").performTextInput("007")
        composeRule.onNodeWithContentDescription("Begin registration").assertIsDisplayed()
        composeRule.onNodeWithTag("begin-team-registration").performClick()
        composeRule.onNodeWithContentDescription("Continue").assertIsNotEnabled()
        composeRule.onNodeWithTag("organizer-ack").performClick()
        composeRule.onNodeWithContentDescription("Continue").assertIsEnabled().performClick()
        composeRule.onNodeWithContentDescription("Back").performClick()
        composeRule.onNodeWithTag("organizer-ack").assertIsOn()
        composeRule.onNodeWithContentDescription("Continue").performClick()
        composeRule.onNodeWithText("No materials configured for this contest.").assertIsDisplayed()
        composeRule.onNodeWithContentDescription("Continue").performClick()
        composeRule.onNodeWithText("Auto comment: none").assertExists()
        composeRule.onNodeWithText("Registrar comment").assertExists()
        composeRule.onNodeWithText("Status: Registered").assertIsDisplayed()
        composeRule.onNodeWithTag("old-badge-warning").assertDoesNotExist()
        composeRule.onNodeWithContentDescription("Confirm registration").performClick()
        composeRule.waitUntil(5_000) { confirmed == 1 }
        composeRule.onNodeWithText("Registration saved on server.").assertIsDisplayed()
        composeRule.onNodeWithText("Three-digit team number").assertIsDisplayed()
    }

    @Test
    fun firstRegistrationShowsNeutralStatusAndAutomaticallyRefreshesSheetsDelivery() {
        val team = Team("team-007", "007", "Northbridge", "Northern Lights", "", listOf("Ada", null, null))
        var registered = false
        var deliveryLoads = 0
        composeRule.setContent {
            TeamSearchScreen(
                config = DevContestConfig("http://127.0.0.1:8080", "test-contest", "Test contest", "test-token", true),
                loadSnapshot = {
                    val currentTeam = if (registered) {
                        deliveryLoads++
                        team.copy(
                            registrationId = "registration-1",
                            sheetsState = if (deliveryLoads == 1) "pending" else "delivered",
                        )
                    } else team
                    ContestSnapshot("test-contest", "Test contest", listOf(currentTeam))
                },
                confirmRegistration = { _, _, _, _ ->
                    registered = true
                    ConfirmationResult("accepted", "REGISTRED", null)
                },
                sheetsPollIntervalMillis = 50L,
            )
        }
        composeRule.onNodeWithText("Test contest").performClick()
        composeRule.onNodeWithTag("team-number-input").performTextInput("007")
        composeRule.onNodeWithTag("begin-team-registration").performClick()
        composeRule.onNodeWithContentDescription("Continue").performClick()
        composeRule.onNodeWithContentDescription("Continue").performClick()
        composeRule.onNodeWithContentDescription("Confirm registration").performClick()
        composeRule.waitUntil(5_000) { deliveryLoads >= 1 }
        composeRule.onNodeWithText("Registration saved on server.").assertIsDisplayed()
        composeRule.onNodeWithTag("team-number-input").performTextInput("007")
        composeRule.onNodeWithText("Team already registered").assertIsDisplayed()
        composeRule.onNodeWithTag("edit-team-materials").assertIsDisplayed()
        composeRule.waitUntil(5_000) { deliveryLoads >= 2 }
        composeRule.onNodeWithTag("registered-team-summary").assertExists()
        composeRule.onNodeWithText("Received materials: none").assertExists()
        composeRule.onNodeWithText("Auto comment: none").assertExists()
        composeRule.onNodeWithText("Registrar comment: none").assertExists()
        composeRule.onNodeWithText("Status: Registered").assertExists()
        composeRule.onNodeWithText("Sheets: delivered").assertDoesNotExist()
        composeRule.onNodeWithText("Registered. Registration ID: registration-1").assertDoesNotExist()
        assertTrue(deliveryLoads >= 2)
    }

    @Test
    fun retryKeepsOriginalOperationPayloadAfterUnknownServerResult() {
        var firstOperationId: String? = null
        var attempts = 0
        val team = Team("team-007", "007", "Northbridge", "Northern Lights", "Bring consent", listOf("Ada", null, null))
        composeRule.setContent {
            TeamSearchScreen(
                config = DevContestConfig("http://127.0.0.1:8080", "test-contest", "Test contest", "test-token", true),
                loadSnapshot = { ContestSnapshot("test-contest", "Test contest", listOf(team)) },
                confirmRegistration = { _, selected, operationId, draft ->
                    attempts++
                    if (attempts == 1) {
                        firstOperationId = operationId
                        throw IOException("Connection closed after commit")
                    }
                    assertEquals(firstOperationId, operationId)
                    assertEquals(1L, selected.sourceRevision)
                    assertEquals(true, draft.organizerCommentAcknowledged)
                    ConfirmationResult("accepted", "REGISTRED", null)
                },
            )
        }
        composeRule.onNodeWithText("Test contest").performClick()
        composeRule.onNodeWithTag("team-number-input").performTextInput("007")
        composeRule.onNodeWithTag("begin-team-registration").performClick()
        composeRule.onNodeWithTag("organizer-ack").performClick()
        composeRule.onNodeWithContentDescription("Continue").performClick()
        composeRule.onNodeWithContentDescription("Continue").performClick()
        composeRule.onNodeWithContentDescription("Confirm registration").performClick()
        composeRule.waitUntil(5_000) {
            composeRule.onAllNodesWithText("Server result unknown.", substring = true)
                .fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithContentDescription("Back").performClick()
        composeRule.onNodeWithContentDescription("Back").performClick()
        composeRule.onNodeWithTag("organizer-ack").assertIsOn()
        composeRule.onNodeWithTag("organizer-ack").assertIsNotEnabled()
        composeRule.onNodeWithContentDescription("Close").performClick()
        composeRule.onNodeWithText("Server result unknown. Retry the same operation:", substring = true)
            .performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithContentDescription("Continue").performClick()
        composeRule.onNodeWithContentDescription("Continue").performClick()
        composeRule.onNodeWithContentDescription("Confirm registration").assertIsEnabled().performClick()
        composeRule.waitUntil(5_000) { attempts == 2 }
        // The retry uses the source revision and acknowledgment from the first operation.
    }

    @Test
    fun changedDraftRequiresExplicitDiscardBeforeReturningToSearch() {
        val team = Team("team-007", "007", "Northbridge", "Northern Lights", "Bring consent", listOf("Ada", null, null))
        composeRule.setContent {
            TeamSearchScreen(
                config = DevContestConfig("http://127.0.0.1:8080", "test-contest", "Test contest", "test-token", true),
                loadSnapshot = { ContestSnapshot("test-contest", "Test contest", listOf(team)) },
                confirmRegistration = { _, _, _, _ -> error("Confirmation must not run") },
            )
        }
        composeRule.onNodeWithText("Test contest").performClick()
        composeRule.onNodeWithTag("team-number-input").performTextInput("007")
        composeRule.onNodeWithTag("begin-team-registration").performClick()
        composeRule.onNodeWithTag("organizer-ack").performClick()
        composeRule.onNodeWithContentDescription("Close").performClick()
        composeRule.onNodeWithText("Discard registration draft?").assertIsDisplayed()
        composeRule.onNodeWithText("Keep editing").performClick()
        composeRule.onNodeWithTag("organizer-ack").assertIsOn()
        composeRule.onNodeWithContentDescription("Close").performClick()
        composeRule.onNodeWithText("Discard draft").performClick()
        composeRule.onNodeWithText("Three-digit team number").assertIsDisplayed()
    }

    @Test
    fun twoParticipantChangesAndFreeCommentReachConfirmationIndependently() {
        val team = Team("team-007", "007", "Northbridge", "Northern Lights", "", listOf("Ada Mercer", "Leo Voss", null))
        var confirmedDraft: RegistrationDraft? = null
        composeRule.setContent {
            TeamSearchScreen(
                config = DevContestConfig("http://127.0.0.1:8080", "test-contest", "Test contest", "test-token", true),
                loadSnapshot = { ContestSnapshot("test-contest", "Test contest", listOf(team)) },
                confirmRegistration = { _, _, _, draft ->
                    confirmedDraft = draft
                    ConfirmationResult("accepted", "REG WITH COMM", null)
                },
            )
        }
        composeRule.onNodeWithText("Test contest").performClick()
        composeRule.onNodeWithTag("team-number-input").performTextInput("007")
        composeRule.onNodeWithTag("begin-team-registration").performClick()
        composeRule.onNodeWithTag("slot-1-absent").performClick()
        composeRule.onNodeWithContentDescription("Save").assertIsNotEnabled()
        composeRule.onNodeWithText("Ill").performClick()
        composeRule.onNodeWithContentDescription("Save").performClick()
        composeRule.onNodeWithTag("slot-1-absent").assertDoesNotExist()
        composeRule.onNodeWithTag("slot-1-replacement").assertDoesNotExist()
        composeRule.onNodeWithTag("slot-1-delete").assertIsDisplayed()
        composeRule.onNodeWithTag("slot-1-edit").assertIsDisplayed()
        composeRule.onNodeWithTag("slot-2-replacement").performScrollTo().performClick()
        composeRule.onNodeWithText("Surname").performScrollTo().performTextInput("Park")
        composeRule.onNodeWithTag("finish-check-in-input").assertIsDisplayed().performClick()
        composeRule.waitUntil(5_000) {
            composeRule.onAllNodesWithContentDescription("Save").fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithContentDescription("Save").performClick()
        composeRule.onNodeWithTag("slot-2-absent").assertDoesNotExist()
        composeRule.onNodeWithTag("slot-2-replacement").assertDoesNotExist()
        composeRule.onNodeWithContentDescription("Continue").performClick()
        composeRule.onNodeWithContentDescription("Continue").performClick()
        composeRule.onNodeWithText("Registrar comment").performTextInput("Volunteer note")
        composeRule.onNodeWithTag("finish-check-in-input").assertIsDisplayed().performClick()
        assertEquals(null, confirmedDraft)
        composeRule.onNodeWithText("Take the old badges out").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("Status: Registered with comment").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText(
            "Auto comment: Not competing: Ada Mercer (Ill)\nReplacement: Leo Voss → Park",
        ).performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithContentDescription("Confirm registration").performClick()
        composeRule.waitUntil(5_000) { confirmedDraft != null }
        assertEquals(2, confirmedDraft!!.participantChanges.size)
        assertEquals("Volunteer note", confirmedDraft!!.freeComment)
    }

    @Test
    fun participantChoicesDisableTogetherAndReturnAfterCancelChange() {
        val team = Team("team-007", "007", "Northbridge", "Northern Lights", "", listOf("Ada Mercer", null, null))
        composeRule.setContent {
            TeamSearchScreen(
                config = DevContestConfig("http://127.0.0.1:8080", "test-contest", "Test contest", "test-token", true),
                loadSnapshot = { ContestSnapshot("test-contest", "Test contest", listOf(team)) },
                confirmRegistration = { _, _, _, _ -> error("Confirmation must not run") },
            )
        }
        composeRule.onNodeWithText("Test contest").performClick()
        composeRule.onNodeWithTag("team-number-input").performTextInput("007")
        composeRule.onNodeWithTag("begin-team-registration").performClick()
        composeRule.onNodeWithTag("slot-1-card").assertIsDisplayed()
        composeRule.onNodeWithContentDescription("Will not compete").assertIsDisplayed()
        composeRule.onNodeWithContentDescription("Replace").assertIsDisplayed()
        composeRule.onNodeWithTag("slot-1-absent").performClick()
        composeRule.onNodeWithText("Ill").performClick()
        composeRule.onNodeWithContentDescription("Save").performClick()
        composeRule.onNodeWithTag("slot-1-absent").assertDoesNotExist()
        composeRule.onNodeWithTag("slot-1-replacement").assertDoesNotExist()
        composeRule.onNodeWithTag("slot-1-delete").assertIsDisplayed().performClick()
        composeRule.onNodeWithTag("slot-1-absent").assertIsEnabled()
        composeRule.onNodeWithTag("slot-1-replacement").assertIsEnabled()
        composeRule.onNodeWithTag("slot-1-replacement").performClick()
        composeRule.onNodeWithText("Surname").performTextInput("Park")
        composeRule.onNodeWithTag("hide-check-in-keyboard").assertIsDisplayed().performClick()
        composeRule.waitUntil(5_000) {
            composeRule.onAllNodesWithContentDescription("Save").fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithContentDescription("Save").performClick()
        composeRule.onNodeWithTag("slot-1-absent").assertDoesNotExist()
        composeRule.onNodeWithTag("slot-1-replacement").assertDoesNotExist()
        composeRule.onNodeWithTag("slot-1-delete").assertIsDisplayed()
        composeRule.onNodeWithTag("slot-1-edit").assertIsDisplayed()
    }

    @Test
    fun registeredTeamInlineNoticeLeadsToQuickLateMaterialReceipt() {
        val team = Team(
            "team-071", "071", "Northbridge", "Northern Lights", "", listOf("Ada", null, null),
            registrationId = "reg-1", sheetsState = "delivered", registrationVersion = 1,
        )
        var received: Set<String>? = null
        composeRule.setContent {
            TeamSearchScreen(
                config = DevContestConfig("http://127.0.0.1:8080", "test-contest", "Test contest", "test-token", true),
                loadSnapshot = { ContestSnapshot("test-contest", "Test contest", listOf(team), listOf(MaterialType("TRD", "TRD"))) },
                confirmRegistration = { _, _, _, _ -> error("First registration must not run") },
                updateMaterials = { _, selected, _, keys ->
                    assertEquals(1L, selected.registrationVersion)
                    received = keys
                    ConfirmationResult("accepted", "REGISTRED", null)
                },
            )
        }
        composeRule.onNodeWithText("Test contest").performClick()
        composeRule.onNodeWithTag("team-number-input").performTextInput("071")
        composeRule.onNodeWithText("Team already registered").assertIsDisplayed()
        composeRule.onNodeWithTag("registered-team-notice").assertIsDisplayed()
        composeRule.onNodeWithText("071 · Northern Lights").assertIsDisplayed()
        composeRule.onNodeWithTag("enter-team-number").assertDoesNotExist()
        composeRule.onNodeWithTag("clear-team-result").performClick()
        assertTrue(composeRule.onAllNodesWithText("071 · Northern Lights").fetchSemanticsNodes().isEmpty())
        composeRule.onNodeWithTag("enter-team-number").assertIsDisplayed()
        composeRule.onNodeWithContentDescription("Enter manually").assertIsDisplayed()
        composeRule.onNodeWithTag("team-number-input").performTextInput("071")
        composeRule.onNodeWithTag("edit-team-materials").performClick()
        composeRule.onNodeWithText("Save").assertIsNotEnabled()
        composeRule.onNodeWithTag("late-material-TRD").performClick()
        composeRule.onNodeWithText("Save").assertIsEnabled().performClick()
        composeRule.waitUntil(5_000) { received != null }
        assertEquals(setOf("TRD"), received)
        composeRule.onNodeWithText("Materials saved on server.").assertIsDisplayed()
    }

    @Test
    fun shortMaterialsEditorCanClearPreviouslyReceivedMaterial() {
        val team = Team(
            "team-071", "071", "Northbridge", "Northern Lights", "", listOf("Ada", null, null),
            registrationId = "reg-1", registrationVersion = 3, receivedMaterials = setOf("TRD"),
        )
        var saved: Set<String>? = null
        composeRule.setContent {
            TeamSearchScreen(
                config = DevContestConfig("http://127.0.0.1:8080", "test-contest", "Test contest", "test-token", true),
                loadSnapshot = { ContestSnapshot("test-contest", "Test contest", listOf(team), listOf(MaterialType("TRD", "TRD"))) },
                confirmRegistration = { _, _, _, _ -> error("First registration must not run") },
                updateMaterials = { _, selected, _, keys ->
                    assertEquals(3L, selected.registrationVersion)
                    saved = keys
                    ConfirmationResult("accepted", "REGISTRED", null)
                },
            )
        }
        composeRule.onNodeWithText("Test contest").performClick()
        composeRule.onNodeWithTag("team-number-input").performTextInput("071")
        composeRule.onNodeWithTag("edit-team-materials").performClick()
        composeRule.onNodeWithTag("late-material-TRD").assertIsOn().performClick()
        composeRule.onNodeWithText("Save").performClick()
        composeRule.waitUntil(5_000) { saved != null }
        assertEquals(emptySet<String>(), saved)
    }

    @Test
    fun shortCommentEditorSendsOnlyGeneralComment() {
        val team = Team(
            "team-071", "071", "Northbridge", "Northern Lights", "", listOf("Ada", null, null),
            registrationId = "reg-1", registrationVersion = 4, freeComment = "Old note",
            participantChanges = listOf(ParticipantChangeDraft(1, "absent", absenceReasonText = "Ill")),
        )
        var saved: String? = null
        composeRule.setContent {
            TeamSearchScreen(
                config = DevContestConfig("http://127.0.0.1:8080", "test-contest", "Test contest", "test-token", true),
                loadSnapshot = { ContestSnapshot("test-contest", "Test contest", listOf(team)) },
                confirmRegistration = { _, _, _, _ -> error("First registration must not run") },
                editComment = { _, selected, _, comment ->
                    assertEquals(4L, selected.registrationVersion)
                    saved = comment
                    ConfirmationResult("accepted", "REG WITH COMM", null)
                },
            )
        }
        composeRule.onNodeWithText("Test contest").performClick()
        composeRule.onNodeWithTag("team-number-input").performTextInput("071")
        composeRule.onNodeWithTag("edit-team-comment").performClick()
        composeRule.onNodeWithText("Registrar comment").performTextReplacement("Updated note")
        composeRule.onNodeWithTag("finish-check-in-input").assertIsDisplayed().performClick()
        assertEquals(null, saved)
        composeRule.waitUntil(5_000) {
            composeRule.onAllNodesWithText("Save").fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithText("Save").performClick()
        composeRule.waitUntil(5_000) { saved != null }
        assertEquals("Updated note", saved)
    }

    @Test
    fun editingRegisteredTeamStartsWithStoredValuesAndRequiresExplicitSave() {
        val team = Team(
            "team-071", "071", "Northbridge", "Northern Lights", "", listOf("Ada", null, null),
            registrationId = "reg-1", sheetsState = "delivered", registrationVersion = 2,
            freeComment = "Old note",
            participantChanges = listOf(ParticipantChangeDraft(1, "absent", absenceReasonText = "Ill")),
            receivedMaterials = setOf("TRD"),
        )
        var saved: RegistrationDraft? = null
        composeRule.setContent {
            TeamSearchScreen(
                config = DevContestConfig("http://127.0.0.1:8080", "test-contest", "Test contest", "test-token", true),
                loadSnapshot = { ContestSnapshot("test-contest", "Test contest", listOf(team), listOf(MaterialType("TRD", "TRD"))) },
                confirmRegistration = { _, _, _, _ -> error("First registration must not run") },
                editRegistration = { _, selected, _, draft ->
                    assertEquals(2L, selected.registrationVersion)
                    saved = draft
                    ConfirmationResult("accepted", "REG WITH COMM", null)
                },
            )
        }
        composeRule.onNodeWithText("Test contest").performClick()
        composeRule.onNodeWithTag("team-number-input").performTextInput("071")
        composeRule.onNodeWithTag("edit-team-full").performClick()
        composeRule.onNodeWithTag("slot-1-delete").performClick()
        composeRule.onNodeWithContentDescription("Continue").performClick()
        composeRule.onNodeWithTag("material-TRD").performClick()
        composeRule.onNodeWithContentDescription("Continue").performClick()
        composeRule.onNodeWithText("Registrar comment").performTextReplacement("Revised note")
        composeRule.onNodeWithTag("finish-check-in-input").assertIsDisplayed().performClick()
        composeRule.waitUntil(5_000) {
            composeRule.onAllNodesWithContentDescription("Save registration changes").fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithText("Status: Registered with comment").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithContentDescription("Save registration changes").performClick()
        composeRule.waitUntil(5_000) { saved != null }
        assertTrue(saved!!.participantChanges.isEmpty())
        assertTrue(saved!!.receivedMaterials.isEmpty())
        assertEquals("Revised note", saved!!.freeComment)
    }
}
