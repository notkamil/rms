package global.icpc.rms

import com.google.gson.JsonObject
import com.google.gson.JsonParser
import java.net.HttpURLConnection
import java.net.URL

internal data class ConflictVersion(
    val version: Long,
    val sourceRevision: Long,
    val draft: RegistrationDraft,
)

internal data class RegistrationConflict(
    val id: String,
    val contestId: String,
    val teamId: String,
    val teamNumber: String,
    val operationId: String,
    val base: ConflictVersion,
    val current: ConflictVersion,
    val proposed: ConflictVersion,
    val author: String,
    val currentAuthor: String,
    val currentAcceptedAt: String?,
    val resolvedAt: String?,
    val resolutionOperationId: String?,
    val sourceTeam: Team?,
)

internal fun parseRegistrationConflict(json: String): RegistrationConflict {
    val root = JsonParser.parseString(json).asJsonObject
    fun version(key: String): ConflictVersion {
        val value = root.getAsJsonObject(key) ?: error("Missing $key")
        // The backend normalizes legacy absence codes/details into absence_reason_text
        // before storing conflict snapshots. Never silently flatten unexpected typed
        // fields here: a resolution must preserve every field it received.
        val hasLegacyReason = value.getAsJsonArray("participant_changes")?.any { item ->
            val change = item.asJsonObject
            listOf("absence_reason_code", "absence_reason_details").any { field ->
                change.get(field)?.isJsonNull == false
            }
        } ?: false
        require(!hasLegacyReason) {
            "This conflict has a legacy absence reason that this device cannot preserve. Ask an admin to resolve it."
        }
        val draft = registrationDraftFromJson(value.toString())
        return ConflictVersion(value.get("version").asLong,
            value.get("source_revision").asLong, draft)
    }
    fun actor(key: String): String = root.get(key)?.takeUnless { it.isJsonNull }?.asJsonObject?.get("name")
        ?.takeUnless { it.isJsonNull }?.asString.orEmpty()
    return RegistrationConflict(
        id = root.requiredString("id"), contestId = root.requiredString("contest_id"),
        teamId = root.requiredString("team_id"), teamNumber = root.requiredString("team_number"),
        operationId = root.requiredString("operation_id"),
        base = version("base_snapshot"), current = version("current_snapshot"),
        proposed = version("proposed_snapshot"), author = actor("author"),
        currentAuthor = actor("current_author"),
        currentAcceptedAt = root.get("current_accepted_at")?.takeUnless { it.isJsonNull }?.asString,
        resolvedAt = root.get("resolved_at")?.takeUnless { it.isJsonNull }?.asString,
        resolutionOperationId = root.get("resolution_operation_id")?.takeUnless { it.isJsonNull }?.asString,
        sourceTeam = root.getAsJsonObject("source_context")?.let { source ->
            Team(id = root.requiredString("team_id"), number = root.requiredString("team_number"),
                univ = source.get("university")?.takeUnless { it.isJsonNull }?.asString.orEmpty(),
                name = source.get("team_name")?.takeUnless { it.isJsonNull }?.asString.orEmpty(),
                organizerComment = "", sourceRevision = version("current_snapshot").sourceRevision,
                slots = source.getAsJsonArray("slots")?.map { it.takeUnless { value -> value.isJsonNull }?.asString }
                    .orEmpty())
        },
    )
}

internal fun conflictResolutionBody(
    conflict: RegistrationConflict,
    operationId: String,
    installationId: String,
    chosen: RegistrationDraft,
): String = JsonObject().apply {
    addProperty("operation_id", operationId)
    addProperty("installation_id", installationId)
    addProperty("expected_current_version", conflict.current.version)
    addProperty("occurred_at_ms", System.currentTimeMillis())
    // The server ignores this local link. It lets the device release dependent
    // operations only after this resolution has itself been accepted.
    addProperty("conflicted_operation_id", conflict.operationId)
    add("chosen_snapshot", JsonObject().apply {
        addProperty("version", conflict.current.version)
        addProperty("source_revision", conflict.current.sourceRevision)
        val draftJson = JsonParser.parseString(registrationDraftToJson(chosen)).asJsonObject
        add("participant_changes", draftJson.get("participant_changes"))
        add("received_materials", draftJson.get("received_materials"))
        addProperty("free_comment", chosen.freeComment)
    })
}.toString()

internal class RegistrationConflictClient(private val serverUrl: String, private val token: String) {
    constructor(identity: InstallationIdentity) : this(identity.serverUrl, identity.secret)

    fun loadForOperation(contestId: String, operationId: String): RegistrationConflict {
        val connection = (URL("${serverUrl.trimEnd('/')}/api/operations/$operationId")
            .openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 5_000
            readTimeout = 10_000
            setRequestProperty("Authorization", "Bearer $token")
        }
        val conflictId = try {
            check(connection.responseCode == 200) { "Operation HTTP ${connection.responseCode}" }
            val receipt = JsonParser.parseString(connection.inputStream.bufferedReader().use { it.readText() }).asJsonObject
            require(receipt.requiredString("operation_id") == operationId && receipt.get("state")?.asString == "conflict") {
                "Operation has no active conflict"
            }
            receipt.getAsJsonObject("result")?.requiredString("conflict_id")
                ?: error("Conflict ID is unavailable")
        } finally { connection.disconnect() }
        return load(contestId, conflictId)
    }

    fun load(contestId: String, conflictId: String): RegistrationConflict {
        val connection = (URL("${serverUrl.trimEnd('/')}/api/contests/$contestId/conflicts/$conflictId")
            .openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 5_000
            readTimeout = 10_000
            setRequestProperty("Authorization", "Bearer $token")
        }
        try {
            check(connection.responseCode == 200) { "Conflict HTTP ${connection.responseCode}" }
            return parseRegistrationConflict(connection.inputStream.bufferedReader().use { it.readText() }).also {
                require(it.id == conflictId && it.contestId == contestId) { "Unexpected registration conflict" }
            }
        } finally { connection.disconnect() }
    }
}
