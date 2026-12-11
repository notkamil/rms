package global.icpc.rms

import com.google.gson.JsonObject
import com.google.gson.JsonParser
import java.net.HttpURLConnection
import java.net.URL

internal data class Team(
    val id: String,
    val number: String,
    val univ: String,
    val name: String,
    val organizerComment: String,
    val slots: List<String?>,
    val sourceRevision: Long = 1,
    val registrationId: String? = null,
    val sheetsState: String? = null,
    val registrationVersion: Long? = null,
    val freeComment: String = "",
    val participantChanges: List<ParticipantChangeDraft> = emptyList(),
    val receivedMaterials: Set<String> = emptySet(),
    val localOperationId: String? = null,
    val localOperationState: String? = null,
    val state: TeamState? = null,
) {
    fun needsSheetsRefresh(): Boolean =
        registrationId != null && sheetsState in setOf("pending", "inflight")
}

internal data class TeamState(
    val lastSequence: Long,
    val latestAdmission: TeamHistoryEntry?,
    val activeDisqualification: TeamHistoryEntry?,
    val history: List<TeamHistoryEntry>,
    val registrationId: String?,
    val registrationVersion: Long?,
    val hasViolation: Boolean = false,
)

internal data class TeamHistoryEntry(
    val id: String,
    val sequence: Long?,
    val kind: String,
    val operationKind: String?,
    val source: String,
    val actorName: String,
    val occurredAtMs: Long,
    val receivedAtMs: Long,
    val timeSource: String,
    val reason: String?,
    val outcome: String?,
    val conflictId: String? = null,
)

private fun JsonObject.optionalString(key: String) = get(key)?.takeUnless { it.isJsonNull }?.asString

private fun parseTeamState(json: JsonObject): TeamState {
    fun event(item: JsonObject) = TeamHistoryEntry(
        id = item.requiredString("id"),
        sequence = item.get("sequence")?.takeUnless { it.isJsonNull }?.asLong,
        kind = item.requiredString("kind"),
        operationKind = item.optionalString("operation_kind"),
        source = item.requiredString("source"),
        actorName = item.requiredString("actor_name"),
        occurredAtMs = item.get("occurred_at_ms").asLong,
        receivedAtMs = item.get("received_at_ms").asLong,
        timeSource = item.requiredString("time_source"),
        reason = item.optionalString("reason"),
        outcome = item.optionalString("outcome"),
        conflictId = item.optionalString("conflict_id"),
    )
    fun current(key: String) = json.get(key)?.takeUnless { it.isJsonNull }?.let { event(it.asJsonObject) }
    return TeamState(
        hasViolation = json.get("has_violation")?.asBoolean == true,
        registrationId = json.optionalString("registration_id"),
        registrationVersion = json.get("registration_version")?.takeUnless { it.isJsonNull }?.asLong,
        lastSequence = json.get("last_sequence").asLong,
        latestAdmission = current("latest_admission"),
        activeDisqualification = current("active_disqualification"),
        history = json.getAsJsonArray("history").map { event(it.asJsonObject) },
    )
}

internal data class MaterialType(
    val key: String,
    val displayName: String,
    val enabled: Boolean = true,
)

internal data class ContestSnapshot(
    val id: String,
    val name: String,
    val teams: List<Team>,
    val materialTypes: List<MaterialType> = emptyList(),
    val automaticBadgesConfigured: Boolean = false,
    val hallAdmissionEnabled: Boolean = false,
) {
    fun findByNumber(number: String): Team? =
        if (number.length == 3 && number.all { it in '0'..'9' }) {
            teams.firstOrNull { it.number == number }
        } else {
            null
        }
}

// A dependent edit can predate the server accepting its confirmation. Keep
// its optimistic version for subsequent edits, but never reuse stale server facts.
internal fun ContestSnapshot.withRegistrationDrafts(drafts: Map<String, Team>, canRegister: Boolean): ContestSnapshot {
    if (!canRegister || drafts.isEmpty()) return this
    return copy(teams = teams.map { remote ->
        if (remote.registrationBan != null) return@map remote
        val draft = drafts[remote.id] ?: return@map remote
        remote.copy(
            registrationVersion = draft.registrationVersion,
            participantChanges = draft.participantChanges,
            receivedMaterials = draft.receivedMaterials,
            freeComment = draft.freeComment,
            localOperationId = draft.localOperationId,
            localOperationState = draft.localOperationState,
        )
    })
}

internal data class LocalContestView(val snapshot: ContestSnapshot, val fetchedAt: Long)

internal enum class TeamFilter { All, Registered, Remaining }

internal data class TeamCounts(val total: Int, val registered: Int) {
    val remaining: Int get() = total - registered
}

internal val Team.registrationBan: TeamHistoryEntry?
    get() = if (registrationId == null) state?.activeDisqualification else null

internal fun Team.isLocallyRegistered(): Boolean = registrationId != null ||
    (registrationBan == null && localOperationId != null &&
        localOperationState in setOf("pending", "sending", "queued", "accepted", "paused"))

internal enum class TeamDeliveryLevel { OnDevice, OnServer, InSheets }

internal fun Team.deliveryLevel(): TeamDeliveryLevel? = when {
    localOperationState in setOf("pending", "sending", "queued", "paused") -> TeamDeliveryLevel.OnDevice
    localOperationState == "accepted" -> TeamDeliveryLevel.OnServer
    registrationId == null -> null
    sheetsState == "delivered" -> TeamDeliveryLevel.InSheets
    else -> TeamDeliveryLevel.OnServer
}

internal fun ContestSnapshot.counts(): TeamCounts = TeamCounts(teams.size, teams.count(Team::isLocallyRegistered))

internal fun ContestSnapshot.searchTeams(query: String, filter: TeamFilter): List<Team> {
    val needle = query.trim()
    return teams.asSequence()
        .filter { team -> when (filter) {
            TeamFilter.All -> true
            TeamFilter.Registered -> team.isLocallyRegistered()
            TeamFilter.Remaining -> !team.isLocallyRegistered()
        } }
        .filter { team -> needle.isEmpty() || team.number.contains(needle, true) ||
            team.name.contains(needle, true) || team.univ.contains(needle, true) ||
            team.slots.any { it?.contains(needle, true) == true } ||
            team.participantChanges.any { change ->
                change.kind == "replacement" &&
                    (change.replacementName.contains(needle, true) || change.replacementSurname.contains(needle, true))
            } }
        .sortedBy(Team::number)
        .toList()
}

internal fun parseContestSnapshot(json: String): ContestSnapshot {
    val root = JsonParser.parseString(json).asJsonObject
    val teams = root.getAsJsonArray("teams").map { element ->
        val item = element.asJsonObject
        val slots = item.getAsJsonArray("slots").map { slot ->
            if (slot.isJsonNull) null else slot.asString
        }
        require(slots.size == 3) { "Team must have exactly three slots" }
        val number = item.requiredString("number")
        require(number.length == 3 && number.all { it in '0'..'9' }) {
            "Invalid team number in snapshot"
        }
        Team(
            id = item.requiredString("id"),
            state = item.getAsJsonObject("team_state")?.let(::parseTeamState),
            number = number,
            univ = item.requiredString("univ"),
            name = item.requiredString("name"),
            organizerComment = item.requiredString("organizer_comment"),
            slots = slots,
            sourceRevision = item.get("source_revision")?.asLong
                ?: throw IllegalArgumentException("Missing source_revision in snapshot"),
            registrationId = item.get("registration_id")?.takeUnless { it.isJsonNull }?.asString,
            sheetsState = item.get("sheets_state")?.takeUnless { it.isJsonNull }?.asString,
            registrationVersion = item.get("registration_version")?.takeUnless { it.isJsonNull }?.asLong,
            freeComment = item.get("free_comment")?.takeUnless { it.isJsonNull }?.asString.orEmpty(),
            participantChanges = item.getAsJsonArray("participant_changes")?.map { element ->
                val change = element.asJsonObject
                ParticipantChangeDraft(
                    slotNo = change.get("slot_no").asInt,
                    kind = change.get("kind").asString,
                    absenceReasonText = change.get("absence_reason_text")?.takeUnless { it.isJsonNull }?.asString
                        ?: legacyAbsenceReason(
                            change.get("absence_reason_code")?.takeUnless { it.isJsonNull }?.asString,
                            change.get("absence_reason_details")?.takeUnless { it.isJsonNull }?.asString,
                        ),
                    replacementReasonText = change.get("replacement_reason_text")?.takeUnless { it.isJsonNull }?.asString.orEmpty(),
                    replacementName = change.get("replacement_name")?.takeUnless { it.isJsonNull }?.asString.orEmpty(),
                    replacementSurname = change.get("replacement_surname")?.takeUnless { it.isJsonNull }?.asString.orEmpty(),
                )
            }.orEmpty(),
            receivedMaterials = item.getAsJsonArray("received_materials")?.map { it.asString }?.toSet().orEmpty(),
        )
    }
    require(teams.map { it.number }.distinct().size == teams.size) {
        "Duplicate team number in snapshot"
    }
    return ContestSnapshot(
        id = root.requiredString("id"),
        hallAdmissionEnabled = root.get("hall_admission_enabled")?.asBoolean ?: false,
        name = root.requiredString("name"),
        teams = teams,
        automaticBadgesConfigured = root.get("automatic_badges_configured")?.asBoolean ?: false,
        materialTypes = root.getAsJsonArray("material_types")?.map { element ->
            val material = element.asJsonObject
            MaterialType(material.requiredString("key"), material.requiredString("display_name"), material.get("is_enabled")?.asBoolean ?: true)
        }.orEmpty(),
    )
}

internal fun JsonObject.requiredString(name: String): String =
    get(name)?.takeUnless { it.isJsonNull }?.asString
        ?: throw IllegalArgumentException("Missing $name in snapshot")

internal class TeamSnapshotClient(
    private val backendUrl: String,
    private val token: String,
    private val devRoute: Boolean = true,
) {
    fun load(contestId: String): ContestSnapshot {
        val snapshot = parseContestSnapshot(loadRaw(contestId))
        require(snapshot.id == contestId) { "Backend returned a different contest" }
        return snapshot
    }

    fun loadRaw(contestId: String): String {
        val snapshot = get(contestId, "snapshot")
        return if (devRoute) snapshot else withTeamStates(contestId, snapshot)
    }

    fun withTeamStates(contestId: String, snapshot: String): String {
        val states = get(contestId, "team-states")
        // A remote write may land between the snapshot and state reads. Retry
        // a torn pair once. If still inconsistent, keep the old cache and cursor.
        return mergeTeamStates(contestId, snapshot, states) ?: requireNotNull(
            mergeTeamStates(contestId, get(contestId, "snapshot"), get(contestId, "team-states"))
        ) { "Team states changed during synchronization" }
    }

    fun hallAdmissionEnabled(contestId: String): Boolean {
        val connection = open(contestId, "team-states", "HEAD")
        try {
            check(connection.responseCode == HttpURLConnection.HTTP_OK) { "Backend returned HTTP ${connection.responseCode}" }
            return connection.getHeaderField("X-Hall-Admission-Enabled").toBooleanStrict()
        } finally {
            connection.disconnect()
        }
    }

    private fun open(contestId: String, resource: String, method: String): HttpURLConnection {
        require(token.isNotBlank()) { "Installation token is not configured" }
        val prefix = if (devRoute) "/api/dev" else "/api"
        val url = URL("${backendUrl.trimEnd('/')}$prefix/contests/$contestId/$resource")
        require(url.protocol == "http" || url.protocol == "https") { "Unsupported backend URL" }
        return (url.openConnection() as HttpURLConnection).apply {
            requestMethod = method
            connectTimeout = 5_000
            readTimeout = 10_000
            setRequestProperty("Authorization", "Bearer $token")
        }
    }

    private fun get(contestId: String, resource: String): String {
        val connection = open(contestId, resource, "GET")
        try {
            check(connection.responseCode == HttpURLConnection.HTTP_OK) { "Backend returned HTTP ${connection.responseCode}" }
            return connection.inputStream.bufferedReader().use { it.readText() }
        } finally {
            connection.disconnect()
        }
    }
}

// Only the private cache is enriched. Older server snapshots remain readable.
internal fun mergeTeamStates(contestId: String, snapshot: String, response: String): String? {
    val root = JsonParser.parseString(snapshot).asJsonObject
    val states = JsonParser.parseString(response).asJsonObject
    require(root.requiredString("id") == contestId && states.requiredString("contest_id") == contestId) {
        "Team states belong to another contest"
    }
    val rows = states.getAsJsonArray("teams")
    val byTeam = rows.associate { it.asJsonObject.requiredString("team_id") to it.asJsonObject }
    require(byTeam.size == rows.size()) { "Duplicate team states" }
    val teams = root.getAsJsonArray("teams")
    if (teams.size() != byTeam.size) return null
    for (element in teams) {
        val team = element.asJsonObject
        val state = byTeam[team.requiredString("id")] ?: return null
        if (team.optionalString("registration_id") != state.optionalString("registration_id") ||
            team.optionalString("registration_version") != state.optionalString("registration_version")) return null
        team.add("team_state", state)
    }
    root.addProperty("hall_admission_enabled", states.get("hall_admission_enabled").asBoolean)
    return root.toString()
}

internal data class ContestChangePage(val nextAfter: Long, val hasMore: Boolean, val eventCount: Int,
    val resyncRequired: Boolean = false)

internal data class ContestBootstrap(val cursor: Long, val snapshotJson: String)

internal fun parseContestBootstrap(json: String, contestId: String): ContestBootstrap {
    val root = JsonParser.parseString(json).asJsonObject
    val cursor = root.get("cursor")?.asLong ?: error("Missing bootstrap cursor")
    require(cursor >= 0) { "Invalid bootstrap cursor" }
    val snapshotJson = root.getAsJsonObject("snapshot")?.toString() ?: error("Missing bootstrap snapshot")
    require(parseContestSnapshot(snapshotJson).id == contestId) { "Bootstrap belongs to another contest" }
    return ContestBootstrap(cursor, snapshotJson)
}

internal fun parseContestChangePage(json: String, contestId: String, after: Long): ContestChangePage {
    val root = JsonParser.parseString(json).asJsonObject
    val events = root.getAsJsonArray("events") ?: error("Missing change events")
    var previous = after
    events.forEach { element ->
        val event = element.asJsonObject
        require(event.requiredString("contest_id") == contestId) { "Change belongs to another contest" }
        val position = event.get("position")?.asLong ?: error("Missing change position")
        require(position > previous) { "Change positions are not increasing" }
        previous = position
    }
    require(events.size() <= 100) { "Change page is too large" }
    val next = root.get("next_after")?.asLong ?: error("Missing change cursor")
    val more = root.get("has_more")?.asBoolean ?: error("Missing has_more")
    val resync = root.get("resync_required")?.asBoolean ?: false
    if (resync) {
        require(events.size() == 0 && !more && next >= 0 && next < after) { "Invalid rebootstrap signal" }
        return ContestChangePage(next, false, 0, true)
    }
    require(next == previous) { "Change cursor does not match events" }
    require(!more || events.size() > 0) { "Empty page cannot have more changes" }
    return ContestChangePage(next, more, events.size())
}

internal class ContestChangesClient(private val backendUrl: String, private val token: String) {
    fun bootstrap(contestId: String): ContestBootstrap {
        require(token.isNotBlank()) { "Installation token is not configured" }
        val url = URL("${backendUrl.trimEnd('/')}/api/contests/$contestId/bootstrap")
        require(url.protocol == "http" || url.protocol == "https") { "Unsupported backend URL" }
        val connection = (url.openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 5_000
            readTimeout = 10_000
            setRequestProperty("Authorization", "Bearer $token")
        }
        try {
            check(connection.responseCode == HttpURLConnection.HTTP_OK) {
                "Backend returned HTTP ${connection.responseCode}"
            }
            val bootstrap = parseContestBootstrap(connection.inputStream.bufferedReader().use { it.readText() }, contestId)
            val client = TeamSnapshotClient(backendUrl, token, false)
            return bootstrap.copy(snapshotJson = client.withTeamStates(contestId, bootstrap.snapshotJson))
        } finally {
            connection.disconnect()
        }
    }

    fun page(contestId: String, after: Long): ContestChangePage {
        require(token.isNotBlank()) { "Installation token is not configured" }
        require(after >= 0) { "Invalid change cursor" }
        val url = URL("${backendUrl.trimEnd('/')}/api/contests/$contestId/changes?after=$after&limit=100")
        require(url.protocol == "http" || url.protocol == "https") { "Unsupported backend URL" }
        val connection = (url.openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 5_000
            readTimeout = 10_000
            setRequestProperty("Authorization", "Bearer $token")
        }
        try {
            if (connection.responseCode != HttpURLConnection.HTTP_OK) {
                throw IllegalStateException("Backend returned HTTP ${connection.responseCode}")
            }
            return parseContestChangePage(connection.inputStream.bufferedReader().use { it.readText() }, contestId, after)
        } finally {
            connection.disconnect()
        }
    }
}
