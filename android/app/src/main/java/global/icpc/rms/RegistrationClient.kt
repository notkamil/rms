package global.icpc.rms

import com.google.gson.JsonParser
import java.net.HttpURLConnection
import java.net.URL

internal data class ConfirmationResult(
    val outcome: String,
    val status: String?,
    val reason: String?,
)

internal fun confirmationBody(
    operationId: String,
    installationId: String,
    sourceRevision: Long,
    draft: RegistrationDraft,
): String = JsonParser.parseString(registrationDraftToJson(draft)).asJsonObject.apply {
    addProperty("operation_id", operationId)
    addProperty("installation_id", installationId)
    addProperty("source_revision", sourceRevision)
    addProperty("base_version", 0)
}.toString()

internal fun editBody(
    operationId: String,
    installationId: String,
    sourceRevision: Long,
    baseVersion: Long,
    draft: RegistrationDraft,
): String = JsonParser.parseString(registrationDraftToJson(draft)).asJsonObject.apply {
    addProperty("operation_id", operationId)
    addProperty("installation_id", installationId)
    addProperty("source_revision", sourceRevision)
    addProperty("base_version", baseVersion)
}.toString()

internal fun lateMaterialsBody(
    operationId: String,
    installationId: String,
    baseVersion: Long,
    keys: Set<String>,
): String = com.google.gson.JsonObject().apply {
    addProperty("operation_id", operationId)
    addProperty("installation_id", installationId)
    addProperty("base_version", baseVersion)
    add("received_materials", com.google.gson.JsonArray().also { array -> keys.sorted().forEach { array.add(it) } })
}.toString()

internal fun commentBody(
    operationId: String,
    installationId: String,
    baseVersion: Long,
    comment: String,
): String = com.google.gson.JsonObject().apply {
    addProperty("operation_id", operationId)
    addProperty("installation_id", installationId)
    addProperty("base_version", baseVersion)
    addProperty("free_comment", comment)
}.toString()

internal class RegistrationClient(
    private val backendUrl: String,
    private val token: String,
    private val devRoute: Boolean = true,
) {
    fun confirm(
        contestId: String,
        team: Team,
        operationId: String,
        installationId: String,
        draft: RegistrationDraft,
    ): ConfirmationResult {
        return post(
            contestId, team.id, "",
            confirmationBody(operationId, installationId, team.sourceRevision, draft),
        )
    }

    fun edit(
        contestId: String,
        team: Team,
        operationId: String,
        installationId: String,
        draft: RegistrationDraft,
    ): ConfirmationResult = post(
        contestId, team.id, "/edit",
        editBody(operationId, installationId, team.sourceRevision, requireNotNull(team.registrationVersion), draft),
    )

    fun receiveMaterials(
        contestId: String,
        team: Team,
        operationId: String,
        installationId: String,
        keys: Set<String>,
    ): ConfirmationResult = post(
        contestId, team.id, "/materials",
        lateMaterialsBody(operationId, installationId, requireNotNull(team.registrationVersion), keys),
    )

    fun updateMaterials(
        contestId: String,
        team: Team,
        operationId: String,
        installationId: String,
        keys: Set<String>,
    ): ConfirmationResult = post(
        contestId, team.id, "/materials/update",
        lateMaterialsBody(operationId, installationId, requireNotNull(team.registrationVersion), keys),
    )

    fun editComment(
        contestId: String,
        team: Team,
        operationId: String,
        installationId: String,
        comment: String,
    ): ConfirmationResult = post(
        contestId, team.id, "/comment",
        commentBody(operationId, installationId, requireNotNull(team.registrationVersion), comment),
    )

    private fun post(contestId: String, teamId: String, suffix: String, body: String): ConfirmationResult {
        require(token.isNotBlank()) { "Installation token is not configured" }
        val prefix = if (devRoute) "/api/dev" else "/api"
        val url = URL("${backendUrl.trimEnd('/')}$prefix/contests/$contestId/teams/$teamId/registrations$suffix")
        require(url.protocol == "http" || url.protocol == "https") { "Unsupported backend URL" }
        val connection = (url.openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            doOutput = true
            connectTimeout = 5_000
            readTimeout = 10_000
            setRequestProperty("Authorization", "Bearer $token")
            setRequestProperty("Content-Type", "application/json")
        }
        try {
            connection.outputStream.use { it.write(body.toByteArray(Charsets.UTF_8)) }
            val responseText = (if (connection.responseCode in 200..299) connection.inputStream else connection.errorStream)
                ?.bufferedReader()?.use { it.readText() }
                ?: throw IllegalStateException("Backend returned HTTP ${connection.responseCode}")
            val result = JsonParser.parseString(responseText).asJsonObject
            return ConfirmationResult(
                outcome = result.requiredString("outcome"),
                status = result.get("status")?.takeUnless { it.isJsonNull }?.asString,
                reason = result.get("reason")?.takeUnless { it.isJsonNull }?.asString,
            )
        } finally {
            connection.disconnect()
        }
    }
}
