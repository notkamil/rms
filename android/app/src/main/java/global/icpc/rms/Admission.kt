package global.icpc.rms

import com.google.gson.Gson
import com.google.gson.JsonObject
import com.google.gson.JsonParser
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.util.UUID

internal const val ADMISSION = "admission"
internal const val ADMISSION_MARK = "admission.mark"
// Direct requests are durable but never picked up by the background sender.
internal const val AWAITING_REPLY = "awaiting_reply"

internal data class AdmissionCard(val contestId: String, val team: Team, val localPassage: OutgoingOperation? = null) {
    private val state = requireNotNull(team.state)
    val ban = state.activeDisqualification
    val unregistered = state.registrationId == null
    val previous = state.latestAdmission
    val exception = unregistered || previous != null || localPassage != null

    fun request(identity: InstallationIdentity): OutgoingOperation {
        check(ban == null)
        val id = UUID.randomUUID().toString()
        val now = System.currentTimeMillis()
        val body = JsonObject().apply {
            addProperty("operation_id", id)
            addProperty("kind", ADMISSION_MARK)
            addProperty("observed_sequence", state.lastSequence)
            addProperty("occurred_at_ms", now)
            addProperty("confirm_unregistered", unregistered)
            addProperty("confirm_repeat", previous != null || localPassage != null)
            addProperty("offline_passage", false)
        }
        return OutgoingOperation(operationId = id, installationId = identity.id, serverUrl = identity.serverUrl,
            contestId = contestId, badgeSheetId = null, targetKind = ADMISSION, targetId = team.id,
            kind = ADMISSION_MARK, path = "/api/contests/$contestId/teams/${team.id}/actions",
            body = body.toString(), state = AWAITING_REPLY, createdAt = now)
    }
}

internal fun ContestSnapshot.admissionCard(grant: AccessContest, number: String,
    pending: OutgoingOperation? = null): AdmissionCard? {
    if (!hallAdmissionEnabled || !grant.canAdmit || grant.id != id) return null
    val team = findByNumber(number) ?: return null
    if (team.state == null || team.localOperationId != null) return null
    return AdmissionCard(id, team, pending?.takeIf { it.targetKind == ADMISSION && it.targetId == team.id &&
        it.contestId == id && it.state in setOf("pending", "sending", "paused") })
}

// Receipts can arrive before the next change page. Do not advance the directory
// sequence or append history locally. The next authoritative snapshot supersedes them.
internal data class AdmissionHint(val sequence: Long, val actorName: String, val occurredAt: Long,
    val banReason: String? = null)

internal fun ContestSnapshot.withAdmissionHints(hints: Map<String, AdmissionHint>): ContestSnapshot {
    if (hints.isEmpty()) return this
    return copy(teams = teams.map { team ->
        val state = team.state ?: return@map team
        val hint = hints[team.id]?.takeIf { it.sequence > state.lastSequence } ?: return@map team
        val entry = TeamHistoryEntry("receipt", hint.sequence,
            if (hint.banReason == null) "admission.marked" else "disqualification.applied",
            null, "action", hint.actorName, hint.occurredAt, hint.occurredAt, "device", hint.banReason, null)
        team.copy(state = if (hint.banReason != null) state.copy(activeDisqualification = entry)
            else state.copy(latestAdmission = entry))
    })
}

internal fun OutgoingOperation.offlinePassage(): OutgoingOperation {
    check(targetKind == ADMISSION && state == AWAITING_REPLY)
    val payload = JsonParser.parseString(body).asJsonObject
    payload.addProperty("offline_passage", true)
    return copy(state = "pending", body = payload.toString())
}

internal fun DeliveryOutcome.admissionHint(identity: InstallationIdentity, command: OutgoingOperation): AdmissionHint? {
    if (state != "accepted" && (reason != "team_disqualified" || banReason == null)) return null
    return AdmissionHint(admissionSequence ?: return null, identity.displayName, command.createdAt, banReason)
}

internal const val ADMISSION_BAN = "admission_ban"

internal suspend fun LocalStateDao.recordAdmissionReceipt(identity: InstallationIdentity,
    operation: OutgoingOperation, outcome: DeliveryOutcome) {
    val hint = outcome.admissionHint(identity, operation) ?: return
    val kind = if (hint.banReason == null) ADMISSION else ADMISSION_BAN
    val key = "${operation.contestId}/${operation.targetId}"
    val gson = Gson()
    val previous = projection(identity.id, kind, key)?.let { gson.fromJson(it.json, AdmissionHint::class.java) }
    if (previous != null && previous.sequence > hint.sequence) return
    insertProjection(LocalProjection(identity.id, kind, key, operation.operationId, gson.toJson(hint)))
}

internal fun admissionReceipt(code: Int, body: String, id: String): DeliveryOutcome {
    val unknown = DeliveryOutcome("pending")
    if (code == 408 || code == 429 || code >= 500) return unknown
    val receipt = runCatching { JsonParser.parseString(body).asJsonObject }.getOrNull()
    if (receipt == null) return when (code) {
        401, 403 -> DeliveryOutcome("rejected", "permission_denied")
        in 400..499 -> DeliveryOutcome("rejected", "http_$code")
        else -> unknown
    }
    return runCatching {
        if (receipt["operation_id"]?.asString != id) return unknown
        when {
            code == 200 && receipt["outcome"].asString == "accepted" && receipt["sequence"].asLong > 0 ->
                DeliveryOutcome("accepted", admissionSequence =
                    receipt["sequence"].asLong.takeUnless { receipt["late"]?.asBoolean == true })
            code in 400..499 && receipt["outcome"].asString == "rejected" ->
                DeliveryOutcome("rejected", receipt["reason"].asString,
                    admissionSequence = receipt["sequence"]?.takeUnless { it.isJsonNull }?.asLong, banReason =
                    receipt["disqualification_reason"]?.takeUnless { it.isJsonNull }?.asString)
            else -> unknown
        }
    }.getOrDefault(unknown)
}

internal fun sendAdmission(identity: InstallationIdentity, command: OutgoingOperation): DeliveryOutcome {
    require(command.installationId == identity.id && command.serverUrl == identity.serverUrl &&
        command.kind == ADMISSION_MARK && command.path == "/api/contests/${command.contestId}/teams/${command.targetId}/actions")
    val connection = (URL(identity.serverUrl + command.path).openConnection() as HttpURLConnection).apply {
        requestMethod = "POST"
        doOutput = true
        instanceFollowRedirects = false
        connectTimeout = 5_000
        readTimeout = 10_000
        setRequestProperty("Authorization", "Bearer ${identity.secret}")
        setRequestProperty("Content-Type", "application/json")
    }
    return try {
        val bytes = command.body.toByteArray(Charsets.UTF_8)
        connection.setFixedLengthStreamingMode(bytes.size)
        connection.outputStream.use { it.write(bytes) }
        val code = connection.responseCode
        val body = (if (code in 200..299) connection.inputStream else connection.errorStream)
            ?.bufferedReader()?.use { it.readText() }.orEmpty()
        classifyOperationResponse(command.kind, code, body, command.operationId)
    } catch (_: IOException) {
        DeliveryOutcome("pending")
    } finally {
        connection.disconnect()
    }
}
