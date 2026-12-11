package global.icpc.rms

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.test.espresso.Espresso.closeSoftKeyboard
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import java.util.UUID
import androidx.test.platform.app.InstrumentationRegistry
import com.google.gson.JsonObject

class BadgeScreenTest {
    @get:Rule val composeRule = createComposeRule()

    @Test fun surnameOnlyRequestShowsBusinessAndDeliveryStates() {
        val category = BadgeCategory(UUID.randomUUID().toString(), "Guest", "#FFB916")
        var saved: BadgeRequest? = null
        composeRule.setContent {
            CheckInTheme {
                BadgeScreen(
                    client = BadgeApiClient("http://127.0.0.1:8080", "unused", "test-sheet"),
                    sheetId = "test-sheet",
                    onFormStateChange = {},
                    loadCategories = { listOf(category) },
                    loadRequests = { listOfNotNull(saved) },
                    createRequest = { id, draft ->
                        assertEquals("007☆", draft.number)
                        assertEquals("", draft.name)
                        assertEquals("Carter", draft.surname)
                        UUID.fromString(id)
                        BadgeRequest(id, category, draft.number, null, draft.surname,
                            null, null, "Pending", "pending", "2026-11-26").also { saved = it }
                    },
                )
            }
        }
        composeRule.onNodeWithTag("add-badge-request").performClick()
        composeRule.onNodeWithTag("create-badge-request").assertIsNotEnabled()
        composeRule.onNodeWithText("Select role").performClick()
        composeRule.onNodeWithText("Guest").performClick()
        composeRule.onNodeWithText("Number").performTextInput("007")
        composeRule.onNodeWithTag("badge-number-star").performClick()
        composeRule.onNodeWithText("Surname").performTextInput("Carter")
        closeSoftKeyboard()
        composeRule.onNodeWithTag("create-badge-request").performClick()
        composeRule.waitUntil(5_000) { saved != null }
        composeRule.onNodeWithText("007☆ · Carter").assertIsDisplayed()
        composeRule.onAllNodesWithText("Pending").assertCountEquals(2)
        composeRule.onNodeWithText("At server · on way to Sheets").assertIsDisplayed()
    }

    @Test fun badgeCatalogSurvivesScreenAndProcessRecreation() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val sheetId = UUID.randomUUID().toString()
        val item = BadgeCategory(UUID.randomUUID().toString(), "Guest", "#FFB916")
        BadgeCatalogCache(context).save(sheetId, listOf(item))
        assertEquals(listOf(item), BadgeCatalogCache(context).load(sheetId))
    }

    @Test fun printerCanOpenAllRequestsAndAcceptWithExpectedVersion() {
        val category = BadgeCategory(UUID.randomUUID().toString(), "Guest", "#FFB916")
        val request = BadgeRequest(UUID.randomUUID().toString(), category, "007", "Avery", "Carter",
            "Northbridge", "Lights", "Pending", "delivered", "2026-11-26", 4)
        var sentAction: String? = null
        composeRule.setContent {
            CheckInTheme {
                BadgeScreen(
                    client = BadgeApiClient("http://127.0.0.1:8080", "unused", "test-sheet"),
                    sheetId = "test-sheet",
                    isPrinter = true,
                    onFormStateChange = {},
                    loadCategories = { listOf(category) },
                    loadRequests = { emptyList() },
                    loadAllRequests = { listOf(request) },
                    loadDetail = { BadgeDetail(request, emptyList(), JsonObject()) },
                    sendAction = { requestId, actionId, action, expectedVersion ->
                        assertEquals(request.id, requestId)
                        UUID.fromString(actionId)
                        assertEquals(4, expectedVersion)
                        sentAction = action
                        request.copy(intendedStatus = "Accepted", delivery = "pending", version = 5)
                    },
                )
            }
        }
        composeRule.onNodeWithTag("badge-request-scope").performClick()
        composeRule.onNodeWithText("All requests").assertIsDisplayed()
        composeRule.waitUntil(5_000) {
            composeRule.onAllNodesWithText("007 · Avery Carter").fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithText("007 · Avery Carter").performClick()
        composeRule.onNodeWithText("Badge details").assertIsDisplayed()
        composeRule.onNodeWithTag("badge-change-status").performClick()
        composeRule.onNodeWithText("Status diagram").assertIsDisplayed()
        composeRule.onNodeWithTag("badge-status-confirm").assertIsNotEnabled()
        composeRule.onNodeWithTag("badge-status-at-desk").assertIsEnabled()
        composeRule.onNodeWithText("Accepted → Printed").assertIsDisplayed()
        composeRule.onNodeWithTag("badge-status-accepted").performClick()
        composeRule.onNodeWithTag("badge-status-confirm").performClick()
        composeRule.waitUntil(5_000) { sentAction == "accept" }
    }
}
