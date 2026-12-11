package global.icpc.rms

import android.content.Context
import androidx.room.withTransaction
import com.google.gson.Gson
import com.google.gson.JsonObject
import com.google.gson.JsonParser
import com.google.gson.reflect.TypeToken
import java.time.Instant
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

internal enum class ManualUploadResult { NothingToSend, Received, Incomplete }

/** Server snapshots are cached separately from local projections so refresh cannot erase unsent work. */
internal class LocalStateRepository(context: Context, private val installationStore: InstallationStore) {
    private val appContext = context.applicationContext
    private val database = LocalStateDatabase.get(appContext)
    private val dao = database.localState()
    private val gson = Gson()
    private val sender = LocalOperationDelivery(database)
    private val contestCacheMutex = Mutex()
    private val activationByContest = mutableMapOf<Pair<String, String>, Boolean>()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    init { runCatching { LocalOperationDelivery.schedule(appContext) } }

    fun operations(installationId: String): Flow<List<OutgoingOperation>> = dao.observeOperations(installationId)

    suspend fun operationSnapshot(operationId: String): LocalOperationSnapshot? = dao.operationSnapshot(operationId)

    suspend fun conflict(identity: InstallationIdentity, contestId: String, operationId: String): RegistrationConflict {
        val receipt = withContext(Dispatchers.IO) { RegistrationConflictClient(identity).loadForOperation(contestId, operationId) }
        require(receipt.contestId == contestId && receipt.operationId == operationId) {
            "Backend returned a different conflict"
        }
        return receipt
    }

    suspend fun resolveConflict(identity: InstallationIdentity, conflict: RegistrationConflict,
        chosen: RegistrationDraft): String {
        val operationId = UUID.randomUUID().toString()
        val body = conflictResolutionBody(conflict, operationId, identity.id, chosen)
        database.withTransaction {
            requireRegistration(identity.id, conflict.contestId)
            dao.insertOperation(OutgoingOperation(operationId = operationId, installationId = identity.id,
                serverUrl = identity.serverUrl, contestId = conflict.contestId, badgeSheetId = null,
                targetKind = "team", targetId = conflict.teamId, kind = "conflict.resolve",
                path = "/api/contests/${conflict.contestId}/conflicts/${conflict.id}/resolve", body = body))
        }
        runCatching { LocalOperationDelivery.schedule(appContext) }
        scope.launch { sender.drain(identity) }
        return operationId
    }

    suspend fun retry(identity: InstallationIdentity): ManualUploadResult {
        val candidates = database.withTransaction {
            val access = cachedAccess(identity.id) ?: return@withTransaction emptyList()
            val permitted = dao.uploadCandidates(identity.id, identity.serverUrl).filter(access::canRetry)
            if (permitted.isNotEmpty()) {
                dao.clearPermissionStop(identity.id, identity.serverUrl, "installation", "*")
                for (item in permitted.distinctBy { it.permissionScope to (it.contestId ?: it.badgeSheetId) }) {
                    dao.clearPermissionStop(identity.id, identity.serverUrl, item.permissionScope,
                        item.contestId ?: requireNotNull(item.badgeSheetId))
                }
                // uploadCandidates restricts rejected items to legacy intake route 404s.
                for (item in permitted) {
                    if (item.state == "paused" || item.state == "rejected") {
                        dao.setOperationState(item.operationId, "pending", null)
                    }
                }
            }
            permitted
        }
        if (candidates.isEmpty()) return ManualUploadResult.NothingToSend
        runCatching { LocalOperationDelivery.schedule(appContext) }
        var drain = sender.drain(identity)
        while (drain == DrainOutcome.More) {
            delay(1_000)
            drain = sender.drain(identity)
        }
        sender.pollStatuses(identity)
        val current = candidates.mapNotNull { dao.operation(it.operationId) }
        return if (drain == DrainOutcome.Complete && current.all { it.state in setOf("queued", "accepted") }) {
            ManualUploadResult.Received
        } else ManualUploadResult.Incomplete
    }

    suspend fun lastUploadAt(identity: InstallationIdentity): Long? =
        dao.lastUploadAt(identity.id, identity.serverUrl)

    suspend fun lastDownloadAt(installationId: String, contestId: String): Long? =
        dao.contest(installationId, contestId)?.fetchedAt

    /** Manual download must report a failed GET even when an older cache is available. */
    suspend fun downloadContest(identity: InstallationIdentity, contestId: String): ContestSnapshot = contestCacheMutex.withLock {
        val raw = withContext(Dispatchers.IO) {
            TeamSnapshotClient(identity.serverUrl, identity.secret, false).loadRaw(contestId)
        }
        val parsed = parseContestSnapshot(raw)
        require(parsed.id == contestId) { "Backend returned a different contest" }
        dao.saveContest(CachedContest(identity.id, contestId, raw, System.currentTimeMillis()))
        overlayContest(identity.id, parsed)
    }

    suspend fun pollOperationStatuses(identity: InstallationIdentity): Boolean = sender.pollStatuses(identity)

    suspend fun cachedAccess(installationId: String): InstallationAccessStatus? =
        dao.access(installationId)?.let { gson.fromJson(it.json, InstallationAccessStatus::class.java) }

    suspend fun saveAccess(identity: InstallationIdentity, status: InstallationAccessStatus) {
        val installationId = identity.id
        val resumed = database.withTransaction {
            val prior = cachedAccess(installationId)
            dao.saveAccess(CachedAccess(installationId, gson.toJson(status), System.currentTimeMillis()))
            if (prior != status) dao.pauseUnauthorizedOperations(installationId, status)
            dao.resumeGrantedAdmissions(identity, status)
        }
        if (resumed > 0) {
            runCatching { LocalOperationDelivery.schedule(appContext) }
            scope.launch { sender.drain(identity) }
        }
    }

    private suspend fun requireRegistration(installationId: String, contestId: String) {
        check(cachedAccess(installationId)?.canRegister(contestId) == true) {
            appContext.getString(R.string.reason_permission_denied)
        }
    }

    suspend fun cachedContest(installationId: String, contestId: String): LocalContestView? {
        val cached = dao.contest(installationId, contestId) ?: return null
        val directory = dao.applyReceipts(installationId, parseContestSnapshot(cached.json))
        return LocalContestView(overlayContest(installationId, directory), cached.fetchedAt)
    }

    suspend fun cachedServerContest(installationId: String, contestId: String): ContestSnapshot? =
        dao.contest(installationId, contestId)?.json?.let { dao.applyReceipts(installationId, parseContestSnapshot(it)) }

    suspend fun admit(identity: InstallationIdentity, card: AdmissionCard, request: OutgoingOperation,
        offline: Boolean): DeliveryOutcome {
        val command = database.prepareAdmission(identity, card, request, offline)
            ?: return DeliveryOutcome("rejected",
                if (cachedAccess(identity.id)?.canRetry(request) != true ||
                    dao.permissionStop(identity.id, identity.serverUrl, ADMISSION, card.contestId) != null)
                    "hall_admission_permission_required" else "stale_team_state")
        if (offline) {
            runCatching { LocalOperationDelivery.schedule(appContext) }
            scope.launch { sender.drain(identity) }
            return DeliveryOutcome("queued_local")
        }
        val outcome = withContext(Dispatchers.IO) { sendAdmission(identity, command) }
        if (outcome.state != "pending") database.withTransaction {
            // A later offline confirmation may have promoted this ID during navigation.
            if (dao.operation(command.operationId)?.state == AWAITING_REPLY) {
                dao.setOperationState(command.operationId, outcome.state, outcome.reason)
                dao.recordAdmissionReceipt(identity, command, outcome)
                if (outcome.reason == "hall_admission_permission_required" || outcome.reason == "permission_denied") {
                    sender.stopPermissionScope(command, installationWide = false)
                }
            }
        }
        return outcome
    }

    /** Advance the cursor only after the matching snapshot has been durably cached. */
    suspend fun pollContestChanges(identity: InstallationIdentity, contestId: String): Boolean = contestCacheMutex.withLock {
        val client = ContestChangesClient(identity.serverUrl, identity.secret)
        val saved = dao.syncCursor(identity.id, contestId)
        if (saved == null) return@withLock bootstrapContest(identity, contestId, client)
        val after = saved.position
        val page = withContext(Dispatchers.IO) {
            client.page(contestId, after)
        }
        if (page.resyncRequired) return@withLock bootstrapContest(identity, contestId, client)
        val directory = TeamSnapshotClient(identity.serverUrl, identity.secret, false)
        val key = identity.id to contestId
        if (page.eventCount == 0) {
            // Old caches predate team state. Fetch once on upgrade. Activation
            // is contest-wide, irreversible, and has no team feed position.
            if (key !in activationByContest) {
                val cached = dao.contest(identity.id, contestId)
                cached?.let { JsonParser.parseString(it.json).asJsonObject.get("hall_admission_enabled") }
                    ?.let { activationByContest[key] = it.asBoolean }
            }
            if (activationByContest[key] == true) return@withLock false
            if (activationByContest[key] == false &&
                !withContext(Dispatchers.IO) { directory.hallAdmissionEnabled(contestId) }) return@withLock false
        }
        val raw = withContext(Dispatchers.IO) { directory.loadRaw(contestId) }
        val parsed = parseContestSnapshot(raw)
        require(parsed.id == contestId) { "Backend returned a different contest" }
        database.withTransaction {
            dao.saveContest(CachedContest(identity.id, contestId, raw, System.currentTimeMillis()))
            dao.saveSyncCursor(SyncCursor(identity.id, contestId, page.nextAfter))
        }
        activationByContest[key] = parsed.hallAdmissionEnabled
        true
    }

    private suspend fun bootstrapContest(identity: InstallationIdentity, contestId: String,
        client: ContestChangesClient): Boolean {
        val bootstrap = withContext(Dispatchers.IO) { client.bootstrap(contestId) }
        val parsed = parseContestSnapshot(bootstrap.snapshotJson)
        database.withTransaction {
            dao.saveContest(CachedContest(identity.id, contestId, bootstrap.snapshotJson, System.currentTimeMillis()))
            dao.saveSyncCursor(SyncCursor(identity.id, contestId, bootstrap.cursor))
        }
        activationByContest[identity.id to contestId] = parsed.hallAdmissionEnabled
        return true
    }

    suspend fun contest(config: DevContestConfig, installationId: String): ContestSnapshot = contestCacheMutex.withLock {
        val receivedResult = runCatching {
            withContext(Dispatchers.IO) {
                TeamSnapshotClient(config.backendUrl, config.token, config.devRoute).loadRaw(config.contestId)
            }
        }
        receivedResult.exceptionOrNull()?.let { if (it is CancellationException) throw it }
        val received = receivedResult.getOrNull()
        val base = if (received != null) {
            val parsed = parseContestSnapshot(received)
            require(parsed.id == config.contestId)
            dao.saveContest(CachedContest(installationId, config.contestId, received, System.currentTimeMillis()))
            parsed
        } else {
            dao.contest(installationId, config.contestId)?.json?.let(::parseContestSnapshot)
                ?: error("No cached teams for this contest")
        }
        overlayContest(installationId, dao.applyReceipts(installationId, base))
    }

    private suspend fun overlayContest(installationId: String, base: ContestSnapshot): ContestSnapshot {
        val projections = dao.projections(installationId, "team")
        val projected = mutableMapOf<String, Team>()
        for (projection in projections) {
            val operation = dao.operation(projection.operationId) ?: continue
            if (operation.contestId != base.id) continue
            if (operation.state in setOf("conflict", "rejected", "blocked")) continue
            val remote = base.teams.firstOrNull { it.id == projection.targetId }
            if (operation.state == "accepted" && remote != null && remote.registrationVersion != null &&
                remote.registrationVersion > operationBaseVersion(operation)
            ) {
                dao.deleteProjection(operation.operationId)
                continue
            }
            projected[projection.targetId] = gson.fromJson(projection.json, Team::class.java).copy(
                localOperationId = operation.operationId,
                localOperationState = operation.state,
            )
        }
        return base.withRegistrationDrafts(projected, cachedAccess(installationId)?.canRegister(base.id) == true)
    }

    suspend fun badgeCategories(identity: InstallationIdentity, sheetId: String, client: BadgeApiClient): List<BadgeCategory> {
        val fetchedResult = runCatching { withContext(Dispatchers.IO) { client.categories() } }
        fetchedResult.exceptionOrNull()?.let { if (it is CancellationException) throw it }
        val fetched = fetchedResult.getOrNull()
        if (fetched != null) {
            database.withTransaction {
                val old = dao.badges(identity.id, sheetId)
                dao.saveBadges(CachedBadges(identity.id, sheetId, gson.toJson(fetched), old?.myRequestsJson,
                    old?.allRequestsJson, System.currentTimeMillis()))
            }
            return fetched
        }
        return dao.badges(identity.id, sheetId)?.categoriesJson?.let { json ->
            gson.fromJson(json, object : TypeToken<List<BadgeCategory>>() {}.type)
        } ?: error("No cached badge categories")
    }

    suspend fun badgeRequests(identity: InstallationIdentity, sheetId: String, client: BadgeApiClient, all: Boolean): List<BadgeRequest> {
        val fetchedResult = runCatching { withContext(Dispatchers.IO) { if (all) client.allRequests() else client.myRequests() } }
        fetchedResult.exceptionOrNull()?.let { if (it is CancellationException) throw it }
        val fetched = fetchedResult.getOrNull()
        if (fetched != null) {
            database.withTransaction {
                val old = dao.badges(identity.id, sheetId)
                dao.saveBadges(CachedBadges(identity.id, sheetId, old?.categoriesJson,
                    if (all) old?.myRequestsJson else gson.toJson(fetched),
                    if (all) gson.toJson(fetched) else old?.allRequestsJson,
                    System.currentTimeMillis()))
            }
        }
        val old = dao.badges(identity.id, sheetId)
        val base = fetched ?: (if (all) old?.allRequestsJson else old?.myRequestsJson)?.let { json ->
            gson.fromJson<List<BadgeRequest>>(json, object : TypeToken<List<BadgeRequest>>() {}.type)
        } ?: error("No cached badge requests")
        val merged = base.associateBy { it.id }.toMutableMap()
        for (projection in dao.projections(identity.id, "badge")) {
            val operation = dao.operation(projection.operationId) ?: continue
            if (operation.badgeSheetId != sheetId) continue
            if (!all && operation.kind != "badge.create" && projection.targetId !in merged) continue
            if (fetched != null && operation.state == "accepted") {
                val remote = merged[projection.targetId]
                if (remote != null && (operation.kind == "badge.create" || remote.version > operationBaseVersion(operation))) {
                    dao.deleteProjection(operation.operationId)
                    continue
                }
            }
            merged[projection.targetId] = gson.fromJson(projection.json, BadgeRequest::class.java)
        }
        return merged.values.sortedByDescending { it.createdAt }
    }

    suspend fun confirmRegistration(config: DevContestConfig, team: Team, id: String, installationId: String,
        draft: RegistrationDraft, editing: Boolean): ConfirmationResult {
        require(draft.canContinue(team))
        val baseVersion = team.registrationVersion ?: 0L
        val body = if (editing) editBody(id, installationId, team.sourceRevision, baseVersion, draft)
            else confirmationBody(id, installationId, team.sourceRevision, draft)
        val kind = if (editing) "registration.edit" else "registration.confirm"
        val path = intakePath(config.contestId)
        val projection = team.copy(
            localOperationId = id,
            localOperationState = "pending",
            registrationVersion = baseVersion + 1,
            freeComment = draft.freeComment,
            participantChanges = draft.participantChanges,
            receivedMaterials = draft.receivedMaterials,
        )
        queue(OutgoingOperation(operationId = id, installationId = installationId, serverUrl = config.backendUrl,
            contestId = config.contestId, badgeSheetId = null, targetKind = "team", targetId = team.id,
            kind = kind, path = path, body = intakeBody(id, installationId, team.id, kind, body,
                registrationSnapshot(team, baseVersion), registrationSnapshot(projection, baseVersion + 1))),
            gson.toJson(projection), gson.toJson(team))
        return ConfirmationResult("queued_local", null, null)
    }

    suspend fun updateMaterials(config: DevContestConfig, team: Team, id: String, installationId: String,
        keys: Set<String>): ConfirmationResult {
        val body = lateMaterialsBody(id, installationId, requireNotNull(team.registrationVersion), keys)
        queue(OutgoingOperation(operationId = id, installationId = installationId, serverUrl = config.backendUrl,
            contestId = config.contestId, badgeSheetId = null, targetKind = "team", targetId = team.id,
            kind = "materials.update", path = intakePath(config.contestId),
            body = intakeBody(id, installationId, team.id, "materials.update", body,
                registrationSnapshot(team, team.registrationVersion!!),
                registrationSnapshot(team.copy(receivedMaterials = keys), team.registrationVersion!! + 1))),
            gson.toJson(team.copy(receivedMaterials = keys, registrationVersion = team.registrationVersion!! + 1,
                localOperationId = id, localOperationState = "pending")), gson.toJson(team))
        return ConfirmationResult("queued_local", null, null)
    }

    suspend fun editComment(config: DevContestConfig, team: Team, id: String, installationId: String,
        comment: String): ConfirmationResult {
        val body = commentBody(id, installationId, requireNotNull(team.registrationVersion), comment)
        queue(OutgoingOperation(operationId = id, installationId = installationId, serverUrl = config.backendUrl,
            contestId = config.contestId, badgeSheetId = null, targetKind = "team", targetId = team.id,
            kind = "registration.comment", path = intakePath(config.contestId),
            body = intakeBody(id, installationId, team.id, "registration.comment", body,
                registrationSnapshot(team, team.registrationVersion!!),
                registrationSnapshot(team.copy(freeComment = comment), team.registrationVersion!! + 1))),
            gson.toJson(team.copy(freeComment = comment, registrationVersion = team.registrationVersion!! + 1,
                localOperationId = id, localOperationState = "pending")), gson.toJson(team))
        return ConfirmationResult("queued_local", null, null)
    }

    suspend fun createBadge(identity: InstallationIdentity, sheetId: String, client: BadgeApiClient,
        id: String, draft: BadgeDraft): BadgeRequest {
        require(draft.isValid())
        val category = badgeCategories(identity, sheetId, client).first { it.id == draft.categoryId }
        val body = client.createBody(id, draft)
        val projection = BadgeRequest(id, category, draft.number.trim().ifBlank { null }, draft.name.trim().ifBlank { null },
            draft.surname.trim().ifBlank { null }, draft.univ.trim().ifBlank { null }, draft.team.trim().ifBlank { null },
            "Pending", "local", Instant.now().toString())
        queue(OutgoingOperation(operationId = id, installationId = identity.id, serverUrl = identity.serverUrl,
            contestId = null, badgeSheetId = sheetId, targetKind = "badge", targetId = id, kind = "badge.create",
            path = "/api/badges/$sheetId/requests", body = body), gson.toJson(projection))
        return projection
    }

    suspend fun badgeAction(identity: InstallationIdentity, sheetId: String, requestId: String,
        actionId: String, action: String, expectedVersion: Long): BadgeRequest {
        val cached = dao.badges(identity.id, sheetId) ?: error("No cached badge requests")
        val request = listOfNotNull(cached.myRequestsJson, cached.allRequestsJson).flatMap { json ->
            gson.fromJson<List<BadgeRequest>>(json, object : TypeToken<List<BadgeRequest>>() {}.type)
        }.firstOrNull { it.id == requestId && it.version == expectedVersion }
            ?: error("Badge request changed; refresh before acting")
        require(request.delivery == "delivered")
        val intended = requireNotNull(badgeStatusForAction(action)) { "Unknown badge action" }
        val body = BadgeApiClient.actionBody(actionId, action, request.version)
        val projection = request.copy(delivery = "local", intendedStatus = intended)
        queue(OutgoingOperation(operationId = actionId, installationId = identity.id, serverUrl = identity.serverUrl,
            contestId = null, badgeSheetId = sheetId, targetKind = "badge", targetId = request.id,
            kind = "badge.$action", path = "/api/badges/$sheetId/requests/${request.id}/actions", body = body),
            gson.toJson(projection))
        return projection
    }

    private suspend fun queue(operation: OutgoingOperation, projectionJson: String, beforeJson: String? = null) {
        database.withTransaction {
            val previous = dao.operation(operation.operationId)
            if (previous != null) {
                require(previous.sameQueuedRequest(operation)) {
                    "Operation ID reused with different content"
                }
                return@withTransaction
            }
            if (operation.targetKind == "team") {
                requireRegistration(operation.installationId, requireNotNull(operation.contestId))
                val current = cachedServerContest(operation.installationId, operation.contestId)
                    ?.teams?.firstOrNull { it.id == operation.targetId }
                val ban = current?.registrationBan
                    ?: if (current == null) gson.fromJson(beforeJson, Team::class.java)?.registrationBan else null
                check(ban == null) {
                    appContext.getString(R.string.team_state_disqualified, ban?.reason.orEmpty())
                }
            }
            val priorProjection = dao.projection(operation.installationId, operation.targetKind, operation.targetId)
            val prior = priorProjection?.let { dao.operation(it.operationId) }
            if (prior != null) {
                check(operation.targetKind == "team" && prior.contestId == operation.contestId &&
                    prior.serverUrl == operation.serverUrl && prior.state !in setOf("conflict", "rejected", "blocked", "paused")) {
                    "This item has an unresolved change"
                }
            }
            val scopeKind = operation.permissionScope
            val scopeId = operation.contestId ?: requireNotNull(operation.badgeSheetId)
            val stopped = dao.permissionStop(operation.installationId, operation.serverUrl, scopeKind, scopeId) != null
            dao.insertOperation(if (stopped) operation.copy(state = "paused", reason = "permission_denied") else operation)
            if (prior != null && prior.state != "accepted") {
                dao.insertDependency(OperationDependency(operation.operationId, prior.operationId))
            }
            dao.insertProjection(LocalProjection(operation.installationId, operation.targetKind, operation.targetId,
                operation.operationId, projectionJson))
            if (beforeJson != null) {
                dao.insertOperationSnapshot(LocalOperationSnapshot(operation.operationId, beforeJson, projectionJson))
            }
        }
        runCatching { LocalOperationDelivery.schedule(appContext) }
        scope.launch {
            val identity = runCatching { installationStore.load() }.getOrNull() ?: return@launch
            sender.drain(identity)
        }
    }

    private fun intakePath(contestId: String): String = "/api/contests/$contestId/operations"

    private fun operationBaseVersion(operation: OutgoingOperation): Long {
        val root = JsonParser.parseString(operation.body).asJsonObject
        val payload = root.getAsJsonObject("payload") ?: root
        return payload.get("base_version")?.asLong ?: payload.get("expected_version")?.asLong ?: 0L
    }
}

internal fun registrationSnapshot(team: Team, version: Long): JsonObject =
    JsonParser.parseString(registrationDraftToJson(RegistrationDraft(
        participantChanges = team.participantChanges,
        freeComment = team.freeComment,
        receivedMaterials = team.receivedMaterials,
    ))).asJsonObject.apply {
        remove("organizer_comment_ack")
        addProperty("version", version)
        addProperty("source_revision", team.sourceRevision)
    }

internal fun intakeBody(operationId: String, installationId: String, teamId: String, kind: String, body: String,
    before: JsonObject? = null, after: JsonObject? = null): String =
    JsonObject().apply {
        addProperty("operation_id", operationId)
        addProperty("installation_id", installationId)
        addProperty("team_id", teamId)
        addProperty("kind", kind)
        add("payload", JsonParser.parseString(body).asJsonObject.apply {
            // Persist the device clock once, before any direct or batch delivery.
            addProperty("occurred_at_ms", System.currentTimeMillis())
            if (before != null) add("before_snapshot", before)
            if (after != null) add("after_snapshot", after)
        })
    }.toString()

// A UI retry can rebuild the envelope after the first transaction committed.
// Keep that first body (including its time, or lack of one on legacy rows).
internal fun OutgoingOperation.sameQueuedRequest(retry: OutgoingOperation): Boolean {
    if (operationId != retry.operationId || kind != retry.kind || path != retry.path ||
        installationId != retry.installationId || serverUrl != retry.serverUrl || targetId != retry.targetId) return false
    if (body == retry.body) return true
    if (targetKind != "team" || !path.endsWith("/operations")) return false
    fun command(json: String) = JsonParser.parseString(json).asJsonObject.apply {
        getAsJsonObject("payload")?.remove("occurred_at_ms")
    }
    return command(body) == command(retry.body)
}
