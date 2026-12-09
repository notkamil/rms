package global.icpc.rms

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class RejectedRecoveryTest {
    private fun rejected(kind: String, body: String) = OutgoingOperation(
        operationId = "old-id", installationId = "phone", serverUrl = "http://localhost",
        contestId = "contest", badgeSheetId = null, targetKind = "team", targetId = "team-1",
        kind = kind, path = "/api/contests/contest/operations", body = body,
        state = "rejected", reason = "permission_denied",
    )

    @Test fun readsRegistrationDraftFromRetainedIntakePayload() {
        val operation = rejected("registration.edit", """{
            "operation_id":"old-id", "payload":{
                "base_version":7, "free_comment":"Keep this note",
                "organizer_comment_ack":true,
                "received_materials":["trd"],
                "participant_changes":[{"slot_no":1,"kind":"absent","absence_reason_text":"Ill"}]
            }
        }""")
        val data = rejectedRecoveryData(operation)!!
        assertEquals(7L, data.savedBaseVersion)
        assertEquals("Keep this note", data.registration!!.freeComment)
        assertEquals(setOf("trd"), data.registration.receivedMaterials)
        assertEquals("Ill", data.registration.changeFor(1)?.absenceReasonText)
    }

    @Test fun readsLegacyDirectBodiesAndRestrictsRecoveryToDeniedOrBlockedActions() {
        val comment = rejected("registration.comment", """{"base_version":3,"free_comment":"Again"}""")
        assertEquals("Again", rejectedRecoveryData(comment)?.comment)
        assertEquals("Again", rejectedRecoveryData(comment.copy(state = "blocked", reason = "predecessor_failed"))?.comment)
        assertNull(rejectedRecoveryData(comment.copy(state = "paused")))
        assertEquals(setOf("dictionary"), rejectedRecoveryData(rejected("materials.update",
            """{"base_version":4,"received_materials":["dictionary"]}"""))?.materials)
        assertNull(rejectedRecoveryData(comment.copy(state = "pending")))
        assertNull(rejectedRecoveryData(comment.copy(reason = "stale_version")))
        assertNull(rejectedRecoveryData(comment.copy(body = "{}")))
    }
}
