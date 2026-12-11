package global.icpc.rms

import com.google.gson.JsonParser
import org.junit.Assert.assertEquals
import org.junit.Test

class LocalOperationDeliveryTest {
    @Test fun overviewCountsEveryProblematicActionAndSeparatesBusinessStatuses() {
        val plain = Team("a", "001", "Uni", "Plain", "Organizer note", listOf("A", null, null), registrationId = "r1")
        val comment = Team("b", "002", "Uni", "Comment", "", listOf("B", null, null),
            registrationId = "r2", freeComment = "Note", sheetsState = "blocked")
        val remaining = Team("c", "003", "Uni", "Remaining", "", listOf("C", null, null))
        fun operation(sequence: Long, teamId: String, state: String) = OutgoingOperation(
            sequenceNo = sequence, operationId = "operation-$sequence", installationId = "installation-a",
            serverUrl = "http://localhost:8080", contestId = "contest-a", badgeSheetId = null,
            targetKind = "team", targetId = teamId, kind = "registration.edit", path = "/api/test", body = "{}", state = state,
        )
        val counts = overviewCounts(ContestSnapshot("contest-a", "Contest", listOf(plain, comment, remaining)),
            listOf(operation(1, "a", "conflict"), operation(2, "a", "rejected"),
                operation(3, "b", "accepted"), operation(4, "c", "queued")))
        assertEquals(OverviewCounts(3, 2, 1, 1, 3), counts)
    }

    @Test fun recentActionsKeepSeparateOperationsForTheSameTeam() {
        fun operation(sequence: Long, contest: String, team: String, kind: String, state: String) = OutgoingOperation(
            sequenceNo = sequence, operationId = "operation-$sequence", installationId = "installation-a",
            serverUrl = "http://localhost:8080", contestId = contest, badgeSheetId = null,
            targetKind = "team", targetId = team, kind = kind, path = "/api/test", body = "{}", state = state,
        )
        val operations = (1L..6L).map { operation(it, "contest-a", "team-$it", "registration.confirm", "accepted") } +
            operation(7, "contest-a", "team-5", "materials.update", "pending") +
            operation(8, "contest-a", "team-5", "registration.comment", "accepted") +
            operation(9, "contest-b", "team-other", "registration.confirm", "conflict")
        val recent = operations.recentTeamActions("contest-a")
        assertEquals(listOf("operation-8", "operation-7", "operation-6", "operation-5", "operation-4",
            "operation-3", "operation-2", "operation-1"), recent.map { it.operationId })
        assertEquals(listOf("team-5", "team-5", "team-6", "team-5"),
            recent.take(4).map { it.targetId })
        assertEquals("registration.comment", recent[0].kind)
        assertEquals("materials.update", recent[1].kind)
        assertEquals("pending", recent[1].state)
        assertEquals("registration.confirm", recent[3].kind)
    }

    @Test fun operationDetailShowsAllSavedFieldsAndSanitizesDebugCopy() {
        val snapshot = LocalOperationSnapshot("operation-1",
            """{"number":"007","organizerComment":"source","freeComment":"old","receivedMaterials":[],"secret":"hidden"}""",
            """{"number":"007","organizerComment":"source","freeComment":"new","receivedMaterials":["TRD"],"secret":"hidden"}""")
        val fields = operationFields(snapshot, "Not set", "None")
        assertEquals(listOf("number", "organizerComment", "freeComment", "receivedMaterials", "secret"),
            fields.map(OperationField::key))
        assertEquals(false, fields.first { it.key == "organizerComment" }.changed)
        assertEquals(OperationField("freeComment", "old", "new", true), fields.first { it.key == "freeComment" })
        assertEquals("[redacted]", fields.first { it.key == "secret" }.after)
        val operation = OutgoingOperation(operationId = "operation-1", installationId = "installation-a",
            serverUrl = "http://private-host", contestId = "contest-a", badgeSheetId = null,
            targetKind = "team", targetId = "team-a", kind = "registration.comment", path = "/api/test",
            body = """{"payload":{"free_comment":"new","access_token":"private-token"}}""")
        val debug = operationDebugData(operation, snapshot)
        assertEquals("[redacted]", JsonParser.parseString(debug).asJsonObject
            .getAsJsonObject("request_payload").getAsJsonObject("payload").get("access_token").asString)
        assertEquals(false, debug.contains("private-token"))
        assertEquals(false, debug.contains("private-host"))
        assertEquals(false, debug.contains("hidden"))
        assertEquals(R.string.sync_action_comment_edit, operationActionStringId(operation.kind))
    }

    @Test fun oldInvalidOperationPayloadDoesNotCrashDeliveryLabel() {
        val operation = OutgoingOperation(operationId = "operation-old", installationId = "installation-a",
            serverUrl = "http://localhost", contestId = "contest-a", badgeSheetId = null,
            targetKind = "team", targetId = "team-a", kind = "registration.edit", path = "/api/test",
            body = "not json", state = "accepted")
        val team = Team("team-a", "007", "Uni", "Team", "", listOf(null, null, null),
            registrationId = "registration", sheetsState = "delivered", registrationVersion = 3)
        assertEquals(AcceptedDelivery.Server, acceptedDelivery(operation, team))
    }

    @Test fun synchronizationShowsOnlyActiveContestTeamOperationsInNewestFirstOrder() {
        fun operation(sequence: Long, contest: String?, kind: String, state: String) = OutgoingOperation(
            sequenceNo = sequence, operationId = "operation-$sequence", installationId = "installation-a",
            serverUrl = "http://localhost:8080", contestId = contest, badgeSheetId = if (contest == null) "badges" else null,
            targetKind = if (contest == null) "badge" else "team", targetId = "target-$sequence",
            kind = kind, path = "/api/test", body = "{}", state = state,
        )
        val operations = listOf(
            operation(1, "contest-a", "registration.confirm", "accepted"),
            operation(2, "contest-b", "registration.confirm", "pending"),
            operation(3, null, "badge.create", "rejected"),
            operation(4, "contest-a", "materials.update", "conflict"),
            operation(5, "contest-a", "registration.edit", "pending"),
        )
        assertEquals(listOf("operation-5", "operation-4", "operation-1"),
            operations.forContest("contest-a", SyncStateFilter.All).map(OutgoingOperation::operationId))
        assertEquals(listOf("operation-5"), operations.forContest("contest-a", SyncStateFilter.OnDevice).map(OutgoingOperation::operationId))
        assertEquals(listOf("operation-4"), operations.forContest("contest-a", SyncStateFilter.Problems).map(OutgoingOperation::operationId))
        assertEquals(listOf("operation-1"), operations.forContest("contest-a", SyncStateFilter.Accepted).map(OutgoingOperation::operationId))
        assertEquals(listOf("operation-2"), operations.forContest("contest-b", SyncStateFilter.All).map(OutgoingOperation::operationId))
    }

    @Test fun registrationOutcomesPreserveServerDecision() {
        assertEquals(DeliveryOutcome("accepted"), classifyOperationResponse("registration.confirm", 200, """{"outcome":"accepted"}"""))
        assertEquals(DeliveryOutcome("conflict", "stale_registration"),
            classifyOperationResponse("registration.edit", 200, """{"outcome":"conflict","reason":"stale_registration"}"""))
        assertEquals(DeliveryOutcome("rejected", "invalid_material"),
            classifyOperationResponse("materials.update", 200, """{"outcome":"rejected","reason":"invalid_material"}"""))
    }

    @Test fun uncertainAndRejectedHttpResponsesStayDistinct() {
        assertEquals(DeliveryOutcome("pending"), classifyOperationResponse("registration.confirm", 500, ""))
        assertEquals(DeliveryOutcome("pending", "intake_route_unavailable"),
            classifyOperationResponse("registration.confirm", 404, "", "op"))
        assertEquals(DeliveryOutcome("pending"), classifyOperationResponse("badge.create", 429, ""))
        assertEquals(DeliveryOutcome("rejected", "permission_denied"),
            classifyOperationResponse("badge.create", 403, ""))
        assertEquals(DeliveryOutcome("conflict", "stale_version"), classifyOperationResponse("badge.accept", 409, ""))
        assertEquals(DeliveryOutcome("accepted"), classifyOperationResponse("badge.create", 201, ""))
    }

    @Test fun intakeEnvelopeKeepsOriginalTypedPayloadAndIdentity() {
        val payload = """{"operation_id":"op","installation_id":"phone","base_version":7}"""
        val body = JsonParser.parseString(intakeBody("op", "phone", "team", "registration.edit", payload)).asJsonObject
        assertEquals("op", body.get("operation_id").asString)
        assertEquals("phone", body.get("installation_id").asString)
        assertEquals("team", body.get("team_id").asString)
        assertEquals("registration.edit", body.get("kind").asString)
        assertEquals(7L, body.getAsJsonObject("payload").get("base_version").asLong)
    }

    @Test fun acceptedHistoryUsesOnlyServerConfirmedSheetsState() {
        val operation = OutgoingOperation(
            operationId = "op", installationId = "phone", serverUrl = "http://localhost:8080",
            contestId = "contest", badgeSheetId = null, targetKind = "team", targetId = "team",
            kind = "registration.edit", path = "/api/contests/contest/operations",
            body = intakeBody("op", "phone", "team", "registration.edit", """{"base_version":2}"""),
            state = "accepted",
        )
        val team = Team("team", "007", "University", "Team", "", listOf(null, null, null),
            sheetsState = "delivered", registrationVersion = 3)
        assertEquals(AcceptedDelivery.Sheets, acceptedDelivery(operation, team))
        assertEquals(AcceptedDelivery.NewerVersionInSheets,
            acceptedDelivery(operation, team.copy(registrationVersion = 4)))
        assertEquals(AcceptedDelivery.Server,
            acceptedDelivery(operation, team.copy(registrationVersion = 4, sheetsState = "pending")))
        assertEquals(AcceptedDelivery.Server, acceptedDelivery(operation.copy(state = "queued"), team))
        val resolution = operation.copy(kind = "conflict.resolve",
            body = """{"expected_current_version":2,"chosen_snapshot":{}}""")
        assertEquals(AcceptedDelivery.Sheets, acceptedDelivery(resolution, team))
    }

    @Test fun queuedReceiptIsNotAcceptedAndTerminalReceiptCarriesServerReason() {
        assertEquals(DeliveryOutcome("queued"), classifyOperationResponse("registration.confirm", 202,
            """{"operation_id":"op","state":"queued","result":null}""", "op"))
        assertEquals(DeliveryOutcome("conflict", "stale_version"), parseIntakeReceipt(
            """{"operation_id":"op","state":"conflict","result":{"operation_id":"op","outcome":"conflict","reason":"stale_version"}}""", "op"))
        assertEquals(DeliveryOutcome("rejected", "permission_denied"), parseIntakeReceipt(
            """{"operation_id":"op","state":"rejected","result":{"operation_id":"op","outcome":"rejected","reason":"permission_denied"}}""", "op"))
        assertEquals(DeliveryOutcome("rejected", "operation_id_reused"),
            classifyOperationResponse("registration.confirm", 409, "", "op"))
        assertEquals(DeliveryOutcome("pending"), classifyOperationResponse("registration.confirm", 503, "", "op"))
    }

    @Test(expected = IllegalStateException::class)
    fun intakeReceiptForDifferentOperationCannotChangeLocalState() {
        parseIntakeReceipt("""{"operation_id":"other","state":"accepted","result":{"outcome":"accepted"}}""", "op")
    }

    private fun pending(sequence: Long, contest: String, path: String = "/api/contests/$contest/operations") = OutgoingOperation(
        sequenceNo = sequence, operationId = "op-$sequence", installationId = "phone", serverUrl = "http://localhost",
        contestId = contest, badgeSheetId = null, targetKind = "team", targetId = "team-$sequence",
        kind = "registration.edit", path = path, body = "{}",
    )

    private val reduced = InstallationAccessStatus("1234", revoked = false,
        contests = listOf(AccessContest("a", "A", setOf("hall_admission")), AccessContest("b", "B")),
        contestRequests = emptyList(), badgeRole = null, badgeSheetId = null, badgeRequests = emptyList())

    @Test fun delayedEditStaysPausedAfterConfirmationWhileOtherContestCanRetry() {
        val confirmation = pending(1, "a").copy(state = "queued", kind = "registration.confirm")
        val dependent = pending(2, "a").copy(targetId = confirmation.targetId)
        val other = pending(3, "b")
        assertEquals(null, permissionHold(confirmation, reduced))
        assertEquals(DeliveryOutcome("paused", "permission_denied"), permissionHold(dependent, reduced))
        val readyAfterReceipt = listOf(dependent, other)
        assertEquals(listOf(other), readyAfterReceipt.filter { permissionHold(it, reduced) == null })
        assertEquals(listOf(other), readyAfterReceipt.filter(reduced::canRetry))
    }

    @Test fun uncertainIntakeOnlyPollsForReceiptAfterDowngrade() {
        val sending = pending(1, "a").copy(state = "sending")
        assertEquals(DeliveryOutcome("paused", "receipt_unknown"), permissionHold(sending, reduced))
        assertEquals(DeliveryOutcome("paused", "permission_denied"),
            permissionHold(sending.copy(state = "pending"), reduced))
        assertEquals(null, permissionHold(sending.copy(contestId = "b"), reduced))
        assertEquals(DeliveryOutcome("paused", "receipt_unknown"),
            permissionHold(sending.copy(contestId = "b"), reduced.copy(revoked = true)))
    }

    @Test fun headerUploadCountIncludesOnlyUnsentActionsForTheActiveContest() {
        val operations = listOf(
            pending(1, "a"), pending(2, "a").copy(state = "sending"),
            pending(3, "a").copy(state = "paused"), pending(4, "a").copy(state = "queued"),
            pending(5, "a").copy(state = "accepted"), pending(6, "b"),
            pending(7, "a").copy(targetKind = "badge"),
        )
        assertEquals(TeamUploadActivity(waiting = 3, sending = true), operations.teamUploadActivity("a"))
        assertEquals(TeamUploadActivity(waiting = 1, sending = false), operations.teamUploadActivity("b"))
    }

    @Test fun batchesOnlyContiguousOperationsForOneContestAndKeepsLegacyEndpointSeparate() {
        val operations = listOf(pending(1, "a"), pending(2, "a"), pending(3, "b"), pending(4, "a"))
        assertEquals(listOf("op-1", "op-2"), batchPrefix(operations).map(OutgoingOperation::operationId))
        assertEquals(listOf("op-1"), batchPrefix(listOf(pending(1, "a", "/api/legacy"), pending(2, "a")))
            .map(OutgoingOperation::operationId))
    }

    @Test fun partialBatchResponseOnlyAcknowledgesNamedIds() {
        val sent = listOf(pending(1, "a"), pending(2, "a"), pending(3, "a"))
        val outcomes = parseBatchReceipt("""{"results":[
            {"operation_id":"op-1","state":"queued","result":null,"reason":null},
            {"operation_id":"op-2","state":"retry","result":null,"reason":"overloaded"}
        ]}""", sent)
        assertEquals(DeliveryOutcome("queued"), outcomes["op-1"])
        assertEquals(DeliveryOutcome("pending", "overloaded"), outcomes["op-2"])
        assertEquals(null, outcomes["op-3"])
    }

    @Test(expected = IllegalStateException::class)
    fun duplicateBatchResultCannotChangeLocalState() {
        parseBatchReceipt("""{"results":[{"operation_id":"op-1","state":"queued"},
            {"operation_id":"op-1","state":"queued"}]}""", listOf(pending(1, "a")))
    }
}
