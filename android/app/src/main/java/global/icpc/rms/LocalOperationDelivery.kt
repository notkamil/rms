package global.icpc.rms

import android.content.Context
import androidx.room.withTransaction
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import com.google.gson.Gson
import com.google.gson.JsonParser
import com.google.gson.JsonArray
import com.google.gson.JsonObject
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.TimeUnit
import kotlin.random.Random
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

internal data class DeliveryOutcome(val state: String, val reason: String? = null,
    val stopInstallation: Boolean = false, val admissionSequence: Long? = null, val banReason: String? = null)
internal enum class DrainOutcome { Complete, More, Retry }

// An interrupted intake POST may already have a receipt. After a downgrade
// probe its immutable ID with GET instead of resubmitting or forgetting it.
internal fun permissionHold(operation: OutgoingOperation, access: InstallationAccessStatus?): DeliveryOutcome? {
    if (operation.targetKind !in setOf("team", ADMISSION) || operation.state !in setOf("pending", "sending") ||
        access?.canRetry(operation) == true) return null
    val uncertain = operation.state == "sending" && operation.path.endsWith("/operations")
    return DeliveryOutcome("paused", if (uncertain) "receipt_unknown" else "permission_denied")
}

internal suspend fun LocalStateDao.pauseUnauthorizedOperations(installationId: String, access: InstallationAccessStatus) {
    // Include dependents waiting for their predecessor, not just dispatchable rows.
    for (item in unsentTeamOperations(installationId)) {
        val hold = permissionHold(item, access) ?: continue
        setOperationState(item.operationId, hold.state, hold.reason)
    }
}

internal suspend fun LocalStateDao.resumeGrantedAdmissions(identity: InstallationIdentity,
    access: InstallationAccessStatus): Int {
    if (access.revoked) return 0
    clearPermissionStop(identity.id, identity.serverUrl, "installation", "*")
    var resumed = 0
    for (grant in access.contests.filter { it.canAdmit }) {
        clearPermissionStop(identity.id, identity.serverUrl, ADMISSION, grant.id)
        resumed += resumeAdmissions(identity.id, identity.serverUrl, grant.id)
    }
    return resumed
}

internal val OutgoingOperation.permissionScope: String
    get() = when {
        targetKind == ADMISSION -> ADMISSION
        contestId != null -> "contest"
        else -> "badges"
    }

internal fun resolvedConflictReason(detail: RegistrationConflict, localResolutionId: String?): String =
    if (detail.resolutionOperationId != null && detail.resolutionOperationId == localResolutionId)
        "conflict_resolved" else "conflict_resolved_elsewhere"

internal fun batchPrefix(operations: List<OutgoingOperation>): List<OutgoingOperation> {
    val first = operations.firstOrNull() ?: return emptyList()
    if (!first.path.endsWith("/operations") || first.contestId == null) return listOf(first)
    return operations.takeWhile { it.path == first.path && it.serverUrl == first.serverUrl &&
        it.contestId == first.contestId && it.targetKind == "team" }
}

internal fun intakeBatchBody(operations: List<OutgoingOperation>): String = JsonObject().apply {
    add("operations", JsonArray().also { array -> operations.forEach { array.add(JsonParser.parseString(it.body)) } })
}.toString()

internal fun parseBatchReceipt(body: String, sent: List<OutgoingOperation>): Map<String, DeliveryOutcome> {
    val expected = sent.map(OutgoingOperation::operationId).toSet()
    val root = JsonParser.parseString(body).asJsonObject
    val results = root.getAsJsonArray("results") ?: error("Missing batch results")
    val seen = mutableSetOf<String>()
    return results.associate { element ->
        val item = element.asJsonObject
        val id = item.get("operation_id")?.asString ?: error("Missing operation ID")
        check(id in expected && seen.add(id)) { "Unexpected or duplicate batch result" }
        val state = item.get("state")?.asString ?: error("Missing batch state")
        check(state in setOf("queued", "accepted", "conflict", "rejected", "retry")) { "Invalid batch state" }
        val result = item.get("result")?.takeUnless { it.isJsonNull }?.asJsonObject
        if (result != null) {
            check(result.get("operation_id")?.asString == id && result.get("outcome")?.asString == state) {
                "Mismatched batch operation result"
            }
        }
        val reason = item.get("reason")?.takeUnless { it.isJsonNull }?.asString
            ?: result?.get("reason")?.takeUnless { it.isJsonNull }?.asString
        id to DeliveryOutcome(if (state == "retry") "pending" else state, reason)
    }
}

internal fun parseIntakeReceipt(body: String, operationId: String): DeliveryOutcome {
    val root = JsonParser.parseString(body).asJsonObject
    check(root.get("operation_id")?.asString == operationId) { "Unexpected operation receipt" }
    val state = root.get("state")?.asString
    check(state in setOf("queued", "accepted", "conflict", "rejected")) { "Invalid operation state" }
    val result = root.get("result")?.takeUnless { it.isJsonNull }?.asJsonObject
    if (state != "queued") {
        check(result?.get("outcome")?.asString == state && result?.get("operation_id")?.asString == operationId) {
            "Mismatched operation result"
        }
    }
    return DeliveryOutcome(state!!, result?.get("reason")?.takeUnless { it.isJsonNull }?.asString)
}

internal fun classifyOperationResponse(kind: String, code: Int, body: String,
    operationId: String? = null): DeliveryOutcome {
    if (kind == ADMISSION_MARK) return admissionReceipt(code, body, requireNotNull(operationId))
    if (operationId != null) {
        if (code == 409) return DeliveryOutcome("rejected", "operation_id_reused")
        // An older backend can have no intake route yet. The immutable operation
        // remains retryable after that backend is upgraded.
        if (code == 404) return DeliveryOutcome("pending", "intake_route_unavailable")
        if (code == 429 || code >= 500) return DeliveryOutcome("pending")
        if (code == 403) return DeliveryOutcome("rejected", "permission_denied")
        if (code !in 200..299) return DeliveryOutcome("rejected", "http_$code")
        return parseIntakeReceipt(body, operationId)
    }
    if (code == 403) return DeliveryOutcome("rejected", "permission_denied")
    if (code == 409 && kind == "conflict.resolve") {
        val reason = runCatching { JsonParser.parseString(body).asJsonObject.get("reason")?.asString }.getOrNull()
        return DeliveryOutcome("rejected", reason ?: "conflict_already_resolved")
    }
    if (code == 409) return DeliveryOutcome("conflict", "stale_version")
    if (code == 429 || code >= 500) return DeliveryOutcome("pending")
    if (code !in 200..299) return DeliveryOutcome("rejected", "http_$code")
    if (kind.startsWith("badge.")) return DeliveryOutcome("accepted")
    val root = JsonParser.parseString(body).asJsonObject
    return when (root.get("outcome")?.asString) {
        "accepted" -> DeliveryOutcome("accepted")
        "conflict" -> DeliveryOutcome("conflict", root.get("reason")?.takeUnless { it.isJsonNull }?.asString)
        "rejected" -> DeliveryOutcome("rejected", root.get("reason")?.takeUnless { it.isJsonNull }?.asString)
        else -> DeliveryOutcome("pending")
    }
}

internal class LocalOperationDelivery(private val database: LocalStateDatabase) {
    private val dao = database.localState()
    private var queuedStatusCursor = 0L
    private val gson = Gson()

    private suspend fun access(id: String) = dao.access(id)?.let {
        gson.fromJson(it.json, InstallationAccessStatus::class.java)
    }

    suspend fun drain(identity: InstallationIdentity): DrainOutcome = sendMutex.withLock {
        var remaining = MAX_SENDS_PER_DRAIN
        val deferredKinds = mutableListOf<String>()
        while (remaining > 0) {
            val operations = database.withTransaction {
                val rights = access(identity.id)
                val ready = dao.pendingOperations(identity.id, remaining, deferredKinds).filter { item ->
                    val hold = permissionHold(item, rights)
                    if (hold != null) dao.setOperationState(item.operationId, hold.state, hold.reason)
                    hold == null
                }
                batchPrefix(ready).also { batch ->
                    if (batch.firstOrNull()?.serverUrl == identity.serverUrl) {
                        batch.forEach { dao.setOperationState(it.operationId, "sending", null) }
                    }
                }
            }
            if (operations.isEmpty()) {
                if (deferredKinds.isNotEmpty()) {
                    // Permission checks may have paused an entire page.
                    if (dao.pendingOperations(identity.id, 1, deferredKinds).isNotEmpty()) continue
                    return@withLock DrainOutcome.Retry
                }
                return@withLock if (dao.nextOperation(identity.id) == null) DrainOutcome.Complete else DrainOutcome.More
            }
            if (operations.first().serverUrl != identity.serverUrl) {
                dao.setOperationState(operations.first().operationId, "blocked", "backend_changed")
                remaining--
                continue
            }
            val outcomes = try {
                withContext(Dispatchers.IO) {
                    if (operations.size == 1) mapOf(operations.first().operationId to send(identity, operations.first()))
                    else sendBatch(identity, operations)
                }
            } catch (cancelled: CancellationException) { throw cancelled }
            catch (_: Exception) {
                // A lost or partial response leaves unacknowledged immutable IDs retryable.
                emptyMap()
            }
            var retry = false
            database.withTransaction {
                val rights = access(identity.id)
                for (operation in operations) {
                    val result = outcomes[operation.operationId] ?: DeliveryOutcome(
                        if (operation.path.endsWith("/operations")) "sending" else "pending")
                    val outcome = if (result.state in setOf("pending", "sending")) {
                        permissionHold(operation.copy(state = result.state), rights) ?: result
                    } else result
                    dao.setOperationState(operation.operationId, outcome.state, outcome.reason)
                    if (outcome.state in setOf("conflict", "rejected")) dao.deleteProjection(operation.operationId)
                    if (outcome.state == "accepted") releaseResolvedPredecessor(operation)
                    if (operation.targetKind == ADMISSION) dao.recordAdmissionReceipt(identity, operation, outcome)
                    if (outcome.state == "pending" || outcome.state == "sending") retry = true
                }
                for (operation in operations) {
                    val outcome = outcomes[operation.operationId] ?: continue
                    if (outcome.state == "rejected") blockDependents(operation.operationId)
                    if (outcome.reason == "permission_denied" || outcome.reason == "hall_admission_permission_required")
                        stopPermissionScope(operation, outcome.stopInstallation)
                }
            }
            remaining -= operations.size
            if (retry && outcomes.values.none { it.reason == "permission_denied" }) {
                // Skip the failed target kind for this drain only. Even a full
                // failed intake batch must leave a turn for independent work.
                deferredKinds += operations.first().targetKind
                remaining = maxOf(remaining, 1)
            }
        }
        if (deferredKinds.isNotEmpty()) return@withLock DrainOutcome.Retry
        if (dao.nextOperation(identity.id) == null) DrainOutcome.Complete else DrainOutcome.More
    }

    /** The server receipt is durable, but queued is not a business result. */
    suspend fun pollStatuses(identity: InstallationIdentity): Boolean = sendMutex.withLock {
        var changed = false
        val afterCursor = dao.queuedOperationsAfter(identity.id, identity.serverUrl, queuedStatusCursor, 5)
        val batch = if (afterCursor.isEmpty()) {
            queuedStatusCursor = 0
            dao.queuedOperationsAfter(identity.id, identity.serverUrl, 0, 5)
        } else afterCursor
        for (operation in batch) {
            queuedStatusCursor = operation.sequenceNo
            val outcome = try {
                withContext(Dispatchers.IO) { readStatus(identity, operation) }
            } catch (cancelled: CancellationException) { throw cancelled }
            catch (_: Exception) { continue }
            if (outcome.state == "queued") {
                if (operation.reason == "receipt_unknown" && outcome.reason == null) {
                    dao.setOperationState(operation.operationId, "queued", null)
                    changed = true
                }
                if (outcome.reason == "permission_denied" && dao.permissionStop(operation.installationId,
                        operation.serverUrl, if (outcome.stopInstallation) "installation" else operation.permissionScope,
                        operation.contestId.orEmpty()) == null) {
                    database.withTransaction { stopPermissionScope(operation, outcome.stopInstallation) }
                    changed = true
                }
                continue
            }
            database.withTransaction {
                dao.setOperationState(operation.operationId, outcome.state, outcome.reason)
                if (outcome.state in setOf("conflict", "rejected")) dao.deleteProjection(operation.operationId)
                if (outcome.state == "rejected") blockDependents(operation.operationId)
                if (outcome.state == "accepted") releaseResolvedPredecessor(operation)
                if (outcome.state == "rejected" && outcome.reason == "permission_denied") {
                    stopPermissionScope(operation, outcome.stopInstallation)
                }
            }
            changed = true
        }
        for (conflict in dao.conflictedOperations(identity.id, identity.serverUrl)) {
            val contestId = conflict.contestId ?: continue
            val detail = try {
                withContext(Dispatchers.IO) {
                    RegistrationConflictClient(identity).loadForOperation(contestId, conflict.operationId)
                }
            } catch (cancelled: CancellationException) { throw cancelled }
            catch (_: Exception) { null }
            if (detail?.resolvedAt != null) {
                val localResolutionId = detail.resolutionOperationId?.let { id ->
                    dao.operation(id)?.takeIf { it.kind == "conflict.resolve" }?.operationId
                }
                dao.setOperationState(conflict.operationId, "resolved", resolvedConflictReason(detail, localResolutionId))
                changed = true
            }
        }
        changed
    }

    private suspend fun releaseResolvedPredecessor(operation: OutgoingOperation) {
        if (operation.kind != "conflict.resolve") return
        val conflictedId = runCatching {
            JsonParser.parseString(operation.body).asJsonObject.get("conflicted_operation_id")?.asString
        }.getOrNull() ?: return
        val predecessor = dao.operation(conflictedId) ?: return
        if (predecessor.state == "conflict") dao.setOperationState(conflictedId, "resolved", "conflict_resolved")
    }

    private suspend fun blockDependents(predecessorId: String) {
        for (dependent in dao.dependentOperations(predecessorId)) {
            if (dependent.state !in setOf("pending", "sending", "paused", "blocked")) continue
            dao.setOperationState(dependent.operationId, "blocked", "predecessor_failed")
            dao.deleteProjection(dependent.operationId)
            blockDependents(dependent.operationId)
        }
    }

    internal suspend fun stopPermissionScope(operation: OutgoingOperation, installationWide: Boolean) {
        val scopeKind = if (installationWide) "installation" else operation.permissionScope
        val scopeId = when (scopeKind) {
            "installation" -> "*"
            "contest", ADMISSION -> requireNotNull(operation.contestId)
            else -> requireNotNull(operation.badgeSheetId)
        }
        dao.savePermissionStop(PermissionStop(operation.installationId, operation.serverUrl, scopeKind, scopeId))
        dao.pausePermissionScope(operation.installationId, operation.serverUrl, scopeKind, scopeId, operation.operationId)
    }

    private fun readStatus(identity: InstallationIdentity, operation: OutgoingOperation): DeliveryOutcome {
        val operationId = operation.operationId
        val connection = (URL("${identity.serverUrl}/api/operations/$operationId").openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 5_000
            readTimeout = 10_000
            setRequestProperty("Authorization", "Bearer ${identity.secret}")
        }
        try {
            if (operation.reason == "receipt_unknown" && connection.responseCode == 404) {
                return DeliveryOutcome("paused", "permission_denied")
            }
            if (connection.responseCode == 403) {
                // The receipt remains queued; losing read access is not a server rejection of its ID.
                return DeliveryOutcome("queued", "permission_denied", stopInstallation = installationRevoked(identity))
            }
            check(connection.responseCode == 200) { "Operation status HTTP ${connection.responseCode}" }
            return withPermissionScope(identity,
                parseIntakeReceipt(connection.inputStream.bufferedReader().use { it.readText() }, operationId))
        } finally {
            connection.disconnect()
        }
    }

    private fun send(identity: InstallationIdentity, operation: OutgoingOperation): DeliveryOutcome {
        if (operation.targetKind == ADMISSION) return sendAdmission(identity, operation)
        require(operation.path.startsWith("/api/"))
        val connection = (URL(identity.serverUrl + operation.path).openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            doOutput = true
            connectTimeout = 5_000
            readTimeout = 10_000
            setRequestProperty("Authorization", "Bearer ${identity.secret}")
            setRequestProperty("Content-Type", "application/json")
        }
        try {
            connection.outputStream.use { it.write(operation.body.toByteArray(Charsets.UTF_8)) }
            val code = connection.responseCode
            val body = (if (code in 200..299) connection.inputStream else connection.errorStream)
                ?.bufferedReader()?.use { it.readText() }.orEmpty()
            return withPermissionScope(identity, classifyOperationResponse(operation.kind, code, body,
                if (operation.path.endsWith("/operations")) operation.operationId else null))
        } finally {
            connection.disconnect()
        }
    }

    private fun sendBatch(identity: InstallationIdentity, operations: List<OutgoingOperation>): Map<String, DeliveryOutcome> {
        val path = operations.first().path + "/batch"
        val request = intakeBatchBody(operations)
        val connection = (URL(identity.serverUrl + path).openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            doOutput = true
            connectTimeout = 5_000
            readTimeout = 10_000
            setRequestProperty("Authorization", "Bearer ${identity.secret}")
            setRequestProperty("Content-Type", "application/json")
        }
        try {
            connection.outputStream.use { it.write(request.toByteArray(Charsets.UTF_8)) }
            val code = connection.responseCode
            if (code == 429 || code >= 500 || code == 401) return emptyMap()
            if (code == 403) return operations.mapIndexed { index, operation ->
                operation.operationId to if (index == 0) DeliveryOutcome("rejected", "permission_denied",
                    stopInstallation = installationRevoked(identity))
                else DeliveryOutcome("pending")
            }.toMap()
            check(code in 200..299) { "Batch intake HTTP $code" }
            val results = parseBatchReceipt(connection.inputStream.bufferedReader().use { it.readText() }, operations)
            val revoked = if (results.values.any { it.reason == "permission_denied" })
                installationRevoked(identity) else false
            return results.mapValues { (_, outcome) ->
                if (outcome.reason == "permission_denied") outcome.copy(stopInstallation = revoked) else outcome
            }
        } finally {
            connection.disconnect()
        }
    }

    private fun withPermissionScope(identity: InstallationIdentity, outcome: DeliveryOutcome): DeliveryOutcome =
        if (outcome.reason == "permission_denied") outcome.copy(stopInstallation = installationRevoked(identity)) else outcome

    /** Fail closed when the access endpoint cannot distinguish a revoked installation from a revoked grant. */
    private fun installationRevoked(identity: InstallationIdentity): Boolean = runCatching {
        val connection = (URL("${identity.serverUrl}/api/installations/me").openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 5_000
            readTimeout = 10_000
            setRequestProperty("Authorization", "Bearer ${identity.secret}")
        }
        try {
            if (connection.responseCode != 200) true else
                JsonParser.parseString(connection.inputStream.bufferedReader().use { it.readText() })
                    .asJsonObject.get("revoked")?.asBoolean != false
        } finally { connection.disconnect() }
    }.getOrDefault(true)

    companion object {
        private const val MAX_SENDS_PER_DRAIN = 10
        private val sendMutex = Mutex()

        fun schedule(context: Context) {
            val constraints = Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build()
            val manager = WorkManager.getInstance(context.applicationContext)
            manager.enqueueUniqueWork(
                "deliver-local-operations", ExistingWorkPolicy.KEEP,
                OneTimeWorkRequestBuilder<LocalOperationWorker>()
                    .setConstraints(constraints)
                    .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 10, TimeUnit.SECONDS)
                    .build(),
            )
            manager.enqueueUniquePeriodicWork(
                "sweep-local-operations", ExistingPeriodicWorkPolicy.KEEP,
                PeriodicWorkRequestBuilder<LocalOperationWorker>(15, TimeUnit.MINUTES)
                    .setConstraints(constraints).build(),
            )
        }
    }
}

internal class LocalOperationWorker(context: Context, parameters: WorkerParameters) : CoroutineWorker(context, parameters) {
    override suspend fun doWork(): Result {
        val identity = runCatching { InstallationStore(applicationContext).load() }.getOrNull() ?: return Result.success()
        val database = LocalStateDatabase.get(applicationContext)
        val delivery = LocalOperationDelivery(database)
        while (true) {
            when (delivery.drain(identity)) {
                DrainOutcome.Complete -> {
                    if (!delivery.pollStatuses(identity)) return Result.success()
                }
                DrainOutcome.Retry -> {
                    delivery.pollStatuses(identity)
                    return Result.retry()
                }
                DrainOutcome.More -> delay(Random.nextLong(300, 800))
            }
        }
    }
}
