package global.icpc.rms

import androidx.room.withTransaction
import com.google.gson.Gson
import com.google.gson.JsonObject
import com.google.gson.JsonParser

internal suspend fun LocalStateDao.applyReceipts(installationId: String, snapshot: ContestSnapshot): ContestSnapshot {
    val prefix = "${snapshot.id}/"
    val gson = Gson()
    var current = snapshot
    for (kind in listOf(ADMISSION, ADMISSION_BAN)) {
        val hints = projections(installationId, kind).filter { it.targetId.startsWith(prefix) }
            .associate { it.targetId.removePrefix(prefix) to gson.fromJson(it.json, AdmissionHint::class.java) }
        current = current.withAdmissionHints(hints)
    }
    return current
}

private fun AdmissionCard.observation(): JsonObject = JsonObject().apply {
    addProperty("number", team.number)
    addProperty("registrationId", team.state?.registrationId)
    addProperty("registrationVersion", team.state?.registrationVersion)
    addProperty("observedSequence", team.state?.lastSequence)
    addProperty("previousAdmissionId", previous?.id)
    addProperty("previousAdmissionBy", previous?.actorName)
    addProperty("previousAdmissionAt", previous?.occurredAtMs)
    addProperty("previousLocalPassage", localPassage?.operationId)
    addProperty("unregisteredWarning", unregistered)
    addProperty("repeatWarning", previous != null || localPassage != null)
}

// Recheck in the same transaction as persistence. An offline choice can only
// promote the exact original operation. An automatic sender never sees a draft.
internal suspend fun LocalStateDatabase.prepareAdmission(identity: InstallationIdentity, card: AdmissionCard,
    request: OutgoingOperation, offline: Boolean): OutgoingOperation? = withTransaction {
    val dao = localState()
    val access = dao.access(identity.id)?.let { Gson().fromJson(it.json, InstallationAccessStatus::class.java) }
    val grant = access?.takeUnless { it.revoked }?.contests?.firstOrNull { it.id == card.contestId && it.canAdmit }
        ?: return@withTransaction null
    if (dao.permissionStop(identity.id, identity.serverUrl, ADMISSION, card.contestId) != null)
        return@withTransaction null
    val cached = dao.contest(identity.id, card.contestId) ?: return@withTransaction null
    val local = dao.lastLocalAdmission(identity.id, card.contestId, card.team.id)
    val current = dao.applyReceipts(identity.id, parseContestSnapshot(cached.json))
        .admissionCard(grant, card.team.number, local) ?: return@withTransaction null
    if (current.team.id != card.team.id || current.ban != null) return@withTransaction null
    val stored = dao.awaitingAdmission(identity.id, card.contestId, card.team.id)
    val command = stored ?: request
    if (command.installationId != identity.id || command.serverUrl != identity.serverUrl ||
        command.targetId != card.team.id || command.contestId != card.contestId ||
        command.targetKind != ADMISSION || command.state != AWAITING_REPLY) return@withTransaction null
    if (stored == null) {
        if (current.team != card.team || current.localPassage?.operationId != card.localPassage?.operationId ||
            dao.operation(command.operationId) != null) return@withTransaction null
        dao.insertOperation(command)
        val known = current.observation()
        val confirmation = known.deepCopy().apply {
            addProperty("confirmedUnregistered", current.unregistered)
            addProperty("confirmedRepeat", current.previous != null || current.localPassage != null)
            addProperty("occurredAtMs", command.createdAt)
        }
        dao.insertOperationSnapshot(LocalOperationSnapshot(command.operationId, known.toString(), confirmation.toString()))
    }
    if (!offline) return@withTransaction command
    val queued = command.offlinePassage()
    val snapshot = requireNotNull(dao.operationSnapshot(command.operationId))
    val evidence = JsonParser.parseString(snapshot.afterJson).asJsonObject.apply {
        addProperty("offlinePassage", true)
        addProperty("offlineConfirmedAtMs", System.currentTimeMillis())
        add("knownAtOfflineConfirmation", current.observation())
    }
    check(dao.queueAdmission(command.operationId, queued.body) == 1)
    check(dao.updateAdmissionSnapshot(command.operationId, evidence.toString()) == 1)
    queued
}
