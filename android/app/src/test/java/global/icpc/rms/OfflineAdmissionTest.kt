package global.icpc.rms

import com.google.gson.Gson
import com.google.gson.JsonParser
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class OfflineAdmissionTest {
    private val identity = InstallationIdentity("phone", "Volunteer", "http://localhost", "token")
    private val admit = AccessContest("c", "Round", setOf("hall_admission"))
    private val register = admit.copy(permissions = setOf("registration"))
    private fun status(grant: AccessContest) = InstallationAccessStatus("1234", revoked = false,
        contests = listOf(grant), contestRequests = emptyList(), badgeRole = null,
        badgeSheetId = null, badgeRequests = emptyList())
    private val state = TeamState(5, null, null, emptyList(), null, null)
    private val team = Team("t", "007", "University", "Lights", "", listOf("Ada", null, null), state = state)
    private val directory = ContestSnapshot("c", "Round", listOf(team), hallAdmissionEnabled = true)
    private val original = directory.admissionCard(admit, "007")!!.request(identity)

    @Test fun restartAndOfflineSwitchKeepOneIdAndPreserveTheObservedStateAndWarnings() {
        val restored = Gson().fromJson(Gson().toJson(original), OutgoingOperation::class.java)
        val queued = restored.offlinePassage()
        assertEquals("pending", queued.state)
        assertEquals(original.operationId, queued.operationId)
        assertEquals(original.createdAt, queued.createdAt)
        val body = JsonParser.parseString(queued.body).asJsonObject
        assertTrue(body["offline_passage"].asBoolean)
        body.addProperty("offline_passage", false)
        assertEquals(JsonParser.parseString(original.body), body)
        val repeat = directory.admissionCard(admit, "007", queued)!!
        assertEquals(queued.createdAt, repeat.localPassage?.createdAt)
        assertTrue(JsonParser.parseString(repeat.request(identity).body).asJsonObject["confirm_repeat"].asBoolean)
        assertNull(directory.admissionCard(admit, "007", queued.copy(state = "rejected"))!!.localPassage)
        assertNull(directory.admissionCard(admit, "007", queued.copy(contestId = "different"))!!.localPassage)
        assertNull(directory.admissionCard(admit, "007", original)!!.localPassage)
    }

    @Test fun rejectedDisqualificationUsesCurrentSequenceUntilANewerSyncLiftsTheBan() {
        val response = admissionReceipt(422, """{"operation_id":"op","outcome":"rejected",
            "reason":"team_disqualified","disqualification_reason":"Eligibility","sequence":9}""", "op")
        val hint = response.admissionHint(identity, original)!!
        assertEquals(9L, hint.sequence)
        val stale = directory.copy(teams = listOf(team.copy(state = state.copy(lastSequence = 8))))
        assertEquals("Eligibility", stale.withAdmissionHints(mapOf("t" to hint)).admissionCard(admit, "007")!!.ban?.reason)
        val fresh = directory.copy(teams = listOf(team.copy(state = state.copy(lastSequence = 10))))
        assertNull(fresh.withAdmissionHints(mapOf("t" to hint)).admissionCard(admit, "007")!!.ban)
    }

    @Test fun unseenBanAndOfflinePassageFollowSynchronizedViolationThroughBothWaysOfClearingIt() {
        val saved = original.offlinePassage()
        assertEquals(5, JsonParser.parseString(saved.body).asJsonObject["observed_sequence"].asInt)
        val base = """{"id":"c","name":"Round","teams":[{"id":"t","number":"007","univ":"University",
            "name":"Lights","organizer_comment":"","source_revision":1,"slots":["Ada",null,null]}]}"""
        fun event(id: String, kind: String, seq: Int) = """{"id":"$id","sequence":$seq,"kind":"$kind",
            "source":"action","actor_name":"Volunteer","occurred_at_ms":21,"received_at_ms":30,
            "time_source":"device","reason":"Eligibility"}"""
        val ban = event("ban", "disqualification.applied", 6)
        val mark = event("mark", "admission.marked", 7)
        fun sync(sequence: Int, activeBan: String?, admission: String?, violation: Boolean): TeamState {
            val fresh = """{"contest_id":"c","hall_admission_enabled":true,"teams":[{"team_id":"t",
                "registration_id":null,"registration_version":null,"last_sequence":$sequence,
                "has_violation":$violation,"latest_admission":$admission,"active_disqualification":$activeBan,
                "history":[$ban,$mark]}]}"""
            return parseContestSnapshot(mergeTeamStates("c", base, fresh)!!).findByNumber("007")!!.state!!
        }
        val violation = sync(7, ban, mark, true)
        assertTrue(violation.hasViolation)
        assertEquals("ban", violation.activeDisqualification?.id)
        assertEquals("mark", violation.latestAdmission?.id)
        val lifted = sync(8, null, mark, false)
        val cancelled = sync(8, ban, null, false)
        val bannedAgain = sync(9, event("another-ban", "disqualification.applied", 9), mark, false)
        for (current in listOf(lifted, cancelled, bannedAgain)) {
            assertFalse(current.hasViolation)
            assertEquals(violation.history, current.history)
        }
    }

    @Test fun retryAndPermissionReductionAreIndependentOfRegistrationInTheSameContest() {
        val mark = original.copy(state = "pending")
        val registration = mark.copy(targetKind = "team", kind = "registration.confirm")
        assertTrue(status(admit).canRetry(mark))
        assertFalse(status(admit).canRetry(registration))
        assertFalse(status(register).canRetry(mark))
        assertTrue(status(register).canRetry(registration))
        assertEquals(DeliveryOutcome("paused", "permission_denied"), permissionHold(mark, status(register)))
        assertNull(permissionHold(mark, status(admit)))
        assertNull(permissionHold(original, status(register)))
    }

    @Test fun synchronizationIncludesUncertainRequestsPendingPassagesAndTerminalReasons() {
        val items = listOf(original, original.copy(operationId = "queued", state = "pending"),
            original.copy(operationId = "rejected", state = "rejected", reason = "hall_admission_permission_required"),
            original.copy(operationId = "unrelated", contestId = "other"))
        assertEquals(listOf(original.operationId, "queued"),
            items.forContest("c", SyncStateFilter.OnDevice).map { it.operationId })
        assertEquals("hall_admission_permission_required",
            items.forContest("c", SyncStateFilter.Problems).single { it.state == "rejected" }.reason)
        assertEquals(2, items.teamUploadActivity("c").waiting)
    }
}
