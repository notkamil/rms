package global.icpc.rms

import com.google.gson.JsonParser
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BadgeApiTest {
    @Test fun `a name or surname is required and a leading zero number stays text`() {
        assertFalse(BadgeDraft("category", "007", " ", "", "", "").isValid())
        assertTrue(BadgeDraft("category", "007", "", "Carter", "", "").isValid())
        assertTrue(BadgeDraft("category", "007", "Avery", "", "", "").isValid())
        assertFalse(BadgeDraft("", "007", "Avery", "", "", "").isValid())
    }

    @Test fun `business status and delivery are parsed separately`() {
        val request = parseBadgeRequest(JsonParser.parseString("""
            {"id":"request-id","category":{"id":"category-id","name":"Guest","color_hex":"#FFB916"},
             "number":"007","name":"Talia","surname":null,"univ":null,"team":null,
             "status":"Pending","delivery":"delivered","created_at":"2026-11-26"}
        """.trimIndent()).asJsonObject)
        assertEquals("007", request.number)
        assertEquals("Pending", request.status)
        assertEquals("delivered", request.delivery)
        assertEquals("manual", request.source)
        assertEquals("#FFB916", request.category.colorHex)
    }

    @Test fun `badge actions obey role status and delivery`() {
        val category = BadgeCategory("id", "Guest", "#FFB916")
        val pending = BadgeRequest("request", category, null, "Avery", null, null, null,
            "Pending", "delivered", "now", 3)
        assertEquals(listOf("cancel"), availableBadgeActions(pending, true, false))
        assertEquals("accept", badgeActionForStatus("Accepted", availableBadgeActions(pending, false, true)))
        assertEquals("hand_out", badgeActionForStatus("Handed out",
            availableBadgeActions(pending.copy(status = "Printed"), false, false)))
        assertTrue(availableBadgeActions(pending.copy(delivery = "pending"), true, true).isEmpty())
        assertTrue(availableBadgeActions(pending.copy(cancellationQueued = true), true, true).isEmpty())
        assertEquals(listOf("at_desk", "hand_out"),
            availableBadgeActions(pending.copy(status = "Printed"), false, false))
        assertEquals(listOf("at_desk", "hand_out"),
            availableBadgeActions(pending.copy(status = "Sent to desk"), false, false))
        assertEquals(listOf("at_desk", "hand_out"),
            availableBadgeActions(pending.copy(status = "Awaiting pickup"), false, false))
        assertEquals(listOf("hand_out"),
            availableBadgeActions(pending.copy(status = "At desk"), false, false))
        assertEquals("set_status_pending", badgeActionForStatus("Pending",
            availableBadgeActions(pending.copy(status = "Handed out"), false, true)))
        assertTrue(availableBadgeActions(pending.copy(status = "Cancelled"), false, false).isEmpty())
    }

    @Test fun `diagram destinations are limited to available actions`() {
        val category = BadgeCategory("id", "Guest", "#FFB916")
        val pending = BadgeRequest("request", category, null, "Avery", null, null, null,
            "Pending", "delivered", "now", 3)
        val authorActions = availableBadgeActions(pending, true, false)
        assertEquals("cancel", badgeActionForStatus("Cancelled", authorActions))
        assertEquals(null, badgeActionForStatus("Accepted", authorActions))
        val printerActions = availableBadgeActions(pending, false, true)
        assertEquals("print_confirm", badgeActionForStatus("Printed", printerActions))
        assertEquals("reject", badgeActionForStatus("Rejected", printerActions))
        assertEquals("set_status_at_desk", badgeActionForStatus("At desk", printerActions))
        assertEquals("Cancelled", badgeStatusForAction("cancel"))
        val cancelledActions = availableBadgeActions(pending.copy(status = "Cancelled"), false, true)
        assertEquals("set_status_pending", badgeActionForStatus("Pending", cancelledActions))
        assertEquals(null, badgeActionForStatus("Cancelled", cancelledActions))
        assertEquals("Pending", badgeStatusForAction("set_status_pending"))
    }

    @Test fun `printer status choices map to local projected statuses`() {
        val printer = BadgeRequest("request", BadgeCategory("id", "Guest", "#FFB916"), null,
            "Avery", null, null, null, "Printed", "delivered", "now", 3)
        val available = availableBadgeActions(printer, false, true)
        for (target in listOf("Pending", "Accepted", "Sent to desk", "Awaiting pickup", "At desk",
            "Handed out", "Rejected", "Cancelled")) {
            val action = badgeActionForStatus(target, available)
            assertTrue("Missing action for $target", action != null)
            assertEquals(target, badgeStatusForAction(action!!))
        }
        assertEquals("Sent to desk", badgeStatusForAction("send_to_desk"))
        assertEquals("At desk", badgeStatusForAction("at_desk"))
        assertEquals("Handed out", badgeStatusForAction("hand_out"))
        assertEquals(null, badgeStatusForAction("unknown"))
    }

    @Test fun `detail keeps observed status history and redacts debug credentials`() {
        val detail = parseBadgeDetail(JsonParser.parseString("""
            {"id":"request-id","category":{"id":"category-id","name":"Staff","color_hex":"#3DBB6B"},
             "number":null,"name":"Petr","surname":"Marshall","univ":"Hall","team":null,
             "status":"Printed","intended_status":"Sent to desk","delivery":"pending",
             "created_at":"2026-11-29T11:40:00.000Z","last_updated_at":"2026-11-29T11:45:00.000Z",
             "by_whom":"volunteer#5963","history":[
               {"id":"event-1","action":"created","status":"Pending","actor":"volunteer#5963",
                "created_at":"2026-11-29T11:40:00.000Z","before_state":null,"after_state":{"status":"Pending"}},
               {"id":"event-2","action":"sheet_observed","status":"Printed","actor":"sheets",
                "created_at":"2026-11-29T11:44:00.000Z","before_state":{"status":"Pending"},
                "after_state":{"status":"Printed","installation_token":"must-not-copy"}}
             ]}
        """.trimIndent()).asJsonObject)
        assertEquals("Printed", detail.request.status)
        assertEquals("Sent to desk", detail.request.intendedStatus)
        assertEquals("sheets", detail.history[1].actor)
        assertEquals("Printed", detail.history[1].status)
        assertEquals("volunteer#5963", detail.request.byWhom)
        val debug = badgeDebugData(detail)
        assertTrue(debug.contains("event-2"))
        assertTrue(debug.contains("[redacted]"))
        assertFalse(debug.contains("must-not-copy"))
    }
}
