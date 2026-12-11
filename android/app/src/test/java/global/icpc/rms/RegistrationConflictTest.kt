package global.icpc.rms

import com.google.gson.JsonParser
import java.net.ServerSocket
import kotlin.concurrent.thread
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.assertThrows
import org.junit.Test

class RegistrationConflictTest {
    private val conflictJson = """{
        "id":"conflict-1","contest_id":"contest-1","team_id":"team-1",
        "team_number":"071","operation_id":"original-op",
        "base_snapshot":{"version":2,"source_revision":4,"participant_changes":[],"free_comment":"","received_materials":[]},
        "current_snapshot":{"version":3,"source_revision":5,"participant_changes":[],"free_comment":"Server note","received_materials":["shirt"]},
        "proposed_snapshot":{"version":2,"source_revision":4,"participant_changes":[{"slot_no":1,"kind":"absent","absence_reason_text":"Ill"}],"free_comment":"Phone note","received_materials":["bag"]},
        "author":{"kind":"installation","id":"phone","name":"Alice#1234"},
        "current_author":{"kind":"installation","id":"other","name":"Bob#5678"},
        "current_accepted_at":"2026-11-29T11:17:22.627Z","resolved_at":null,
        "source_context":{"team_name":"Semicolon Squad","university":"Eastgate Institute","slots":["Ada","Bob",null]}
    }""".trimIndent()

    @Test fun nullableServerAuthorDoesNotHideOtherRegistrarsConflict() {
        val json = conflictJson.replace("""{"kind":"installation","id":"other","name":"Bob#5678"}""", "null")
        val detail = parseRegistrationConflict(json)
        assertEquals("", detail.currentAuthor)
        assertEquals("Alice#1234", detail.author)
    }

    @Test fun conflictReadDoesNotDisplayAnotherContestsResponse() {
        ServerSocket(0).use { server ->
            val worker = thread(isDaemon = true) {
                server.accept().use { socket ->
                    socket.getInputStream().bufferedReader().lineSequence().takeWhile { it.isNotEmpty() }.toList()
                    socket.getOutputStream().write(("HTTP/1.1 200 OK\r\nContent-Length: ${conflictJson.length}\r\n" +
                        "Connection: close\r\n\r\n" + conflictJson).toByteArray())
                }
            }
            val phone = InstallationIdentity("new", "Door", "http://127.0.0.1:${server.localPort}", "hall-token")
            assertThrows(IllegalArgumentException::class.java) {
                RegistrationConflictClient(phone).load("contest-2", "conflict-1")
            }
            worker.join(5000)
        }
    }

    @Test fun parsesCompleteSnapshotsAndRequiresExplicitConflictingChoices() {
        val conflict = parseRegistrationConflict(conflictJson)
        assertEquals(2L, conflict.base.version)
        assertEquals(3L, conflict.current.version)
        assertEquals("Ill", conflict.proposed.draft.changeFor(1)?.absenceReasonText)
        assertEquals("Bob#5678", conflict.currentAuthor)
        assertEquals("Ada", conflict.sourceTeam?.slots?.first())
        assertFalse(allConflictDifferencesReviewed(conflict, null, null, emptyMap()))
        assertTrue(allConflictDifferencesReviewed(conflict, ConflictChoice.Phone,
            ConflictChoice.Server, mapOf(
                ConflictSlotFieldKey(1, ConflictSlotField.Kind) to ConflictChoice.Phone,
                ConflictSlotFieldKey(1, ConflictSlotField.AbsenceReason) to ConflictChoice.Phone)))
    }

    @Test fun buildsChosenSnapshotAndKeepsImmutableResolutionIdentity() {
        val conflict = parseRegistrationConflict(conflictJson)
        val chosen = chosenConflictDraft(conflict, ConflictChoice.Phone, "",
            ConflictChoice.Manual, setOf("shirt", "bag"),
            mapOf(
                ConflictSlotFieldKey(1, ConflictSlotField.Kind) to ConflictChoice.Phone,
                ConflictSlotFieldKey(1, ConflictSlotField.AbsenceReason) to ConflictChoice.Phone), emptyMap())
        assertEquals("Phone note", chosen.freeComment)
        assertEquals(setOf("shirt", "bag"), chosen.receivedMaterials)
        val started = System.currentTimeMillis()
        val body = JsonParser.parseString(conflictResolutionBody(conflict, "new-op", "phone", chosen)).asJsonObject
        assertEquals("new-op", body.get("operation_id").asString)
        assertEquals(true, body.get("occurred_at_ms")?.asLong?.let { it in started..System.currentTimeMillis() })
        assertEquals("original-op", body.get("conflicted_operation_id").asString)
        assertEquals(3L, body.get("expected_current_version").asLong)
        val snapshot = body.getAsJsonObject("chosen_snapshot")
        assertEquals(5L, snapshot.get("source_revision").asLong)
        assertEquals("Phone note", snapshot.get("free_comment").asString)
        assertEquals(1, snapshot.getAsJsonArray("participant_changes").size())
    }

    @Test fun resolvesIndependentFieldsWithinOneReplacement() {
        val base = parseRegistrationConflict(conflictJson)
        val server = ParticipantChangeDraft(1, "replacement", replacementReasonText = "Approved",
            replacementName = "Ava", replacementSurname = "Quinn")
        val phone = server.copy(replacementReasonText = "Corrected spelling",
            replacementName = "Eva", replacementSurname = "Quin")
        val conflict = base.copy(current = base.current.copy(draft =
            base.current.draft.withChange(1, server)), proposed = base.proposed.copy(draft =
            base.proposed.draft.withChange(1, phone)))
        val reason = ConflictSlotFieldKey(1, ConflictSlotField.ReplacementReason)
        val name = ConflictSlotFieldKey(1, ConflictSlotField.ReplacementName)
        val surname = ConflictSlotFieldKey(1, ConflictSlotField.ReplacementSurname)
        val choices = mapOf(reason to ConflictChoice.Manual, name to ConflictChoice.Phone,
            surname to ConflictChoice.Server)
        assertFalse(allConflictDifferencesReviewed(conflict, ConflictChoice.Server,
            ConflictChoice.Server, choices - surname))
        assertTrue(allConflictDifferencesReviewed(conflict, ConflictChoice.Server,
            ConflictChoice.Server, choices))
        val chosen = chosenConflictDraft(conflict, ConflictChoice.Server, "", ConflictChoice.Server,
            emptySet(), choices, mapOf(reason to "Organizer approved"))
        assertEquals("Eva", chosen.changeFor(1)?.replacementName)
        assertEquals("Quinn", chosen.changeFor(1)?.replacementSurname)
        assertEquals("Organizer approved", chosen.changeFor(1)?.replacementReasonText)
        assertTrue(chosen.canContinue(requireNotNull(conflict.sourceTeam)))
    }

    @Test fun manualKindAndFieldsMustProduceValidDraftBeforeSaving() {
        val conflict = parseRegistrationConflict(conflictJson)
        val kind = ConflictSlotFieldKey(1, ConflictSlotField.Kind)
        val reason = ConflictSlotFieldKey(1, ConflictSlotField.AbsenceReason)
        val choices = mapOf(kind to ConflictChoice.Manual, reason to ConflictChoice.Manual)
        val invalid = chosenConflictDraft(conflict, ConflictChoice.Server, "", ConflictChoice.Server,
            emptySet(), choices, mapOf(kind to "absent", reason to ""))
        assertFalse(invalid.canContinue(requireNotNull(conflict.sourceTeam)))
        val valid = chosenConflictDraft(conflict, ConflictChoice.Server, "", ConflictChoice.Server,
            emptySet(), choices, mapOf(kind to "absent", reason to "Ill"))
        assertTrue(valid.canContinue(requireNotNull(conflict.sourceTeam)))
    }

    @Test fun canonicalAbsenceTextIsPreservedAndUnexpectedLegacyFieldsBlockResolution() {
        val canonical = conflictJson.replace("\"absence_reason_text\":\"Ill\"",
            "\"absence_reason_text\":\"Ill\",\"absence_reason_code\":null,\"absence_reason_details\":null")
        val parsed = parseRegistrationConflict(canonical)
        assertEquals("Ill", parsed.proposed.draft.changeFor(1)?.absenceReasonText)

        val unexpectedLegacy = canonical.replace("\"absence_reason_code\":null",
            "\"absence_reason_code\":\"ill\"")
        val error = runCatching { parseRegistrationConflict(unexpectedLegacy) }.exceptionOrNull()
        assertTrue(error is IllegalArgumentException)
        assertTrue(error?.message.orEmpty().contains("Ask an admin"))
    }

    @Test fun staleResolutionIsTerminalAndDoesNotBecomeAnotherConflict() {
        assertEquals("rejected", classifyOperationResponse("conflict.resolve", 409,
            """{"reason":"conflict_already_resolved"}""").state)
        assertEquals("conflict_already_resolved", classifyOperationResponse("conflict.resolve", 409,
            """{"reason":"conflict_already_resolved"}""").reason)
    }

    @Test fun resolvedConflictIdentifiesAnotherOperationWithoutDiscardingTheOriginal() {
        val resolved = parseRegistrationConflict(conflictJson.replace(
            "\"participant_changes\":[],\"free_comment\":\"Server note\"",
            "\"participant_changes\":[{\"slot_no\":1,\"kind\":\"absent\",\"absence_reason_text\":\"Train\",\"replacement_name\":null,\"replacement_surname\":null}],\"free_comment\":\"Server note\"").replace(
            "\"resolved_at\":null",
            "\"resolved_at\":\"2026-12-09T12:00:00Z\",\"resolution_operation_id\":\"admin-op\""))
        assertEquals("Train", resolved.current.draft.changeFor(1)?.absenceReasonText)
        assertEquals("admin-op", resolved.resolutionOperationId)
        assertEquals("conflict_resolved_elsewhere", resolvedConflictReason(resolved, null))
        assertEquals("conflict_resolved_elsewhere", resolvedConflictReason(resolved, "phone-op"))
        assertEquals("conflict_resolved", resolvedConflictReason(resolved, "admin-op"))
    }
}
