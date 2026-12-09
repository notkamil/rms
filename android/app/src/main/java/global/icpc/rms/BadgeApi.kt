package global.icpc.rms

import android.content.Context
import com.google.gson.JsonArray
import com.google.gson.JsonObject
import com.google.gson.JsonParser
import java.net.HttpURLConnection
import java.net.URL

internal data class BadgeCategory(val id: String, val name: String, val colorHex: String)
internal data class BadgeRequest(
    val id: String,
    val category: BadgeCategory,
    val number: String?,
    val name: String?,
    val surname: String?,
    val univ: String?,
    val team: String?,
    val status: String,
    val delivery: String,
    val createdAt: String,
    val version: Long = 1,
    val intendedStatus: String = status,
    val source: String = "manual",
    val createdBy: String? = null,
    val contestName: String? = null,
    val cancellationQueued: Boolean = false,
    val lastUpdatedAt: String? = null,
    val byWhom: String? = null,
    val deliveryReason: String? = null,
)
internal data class BadgeHistoryEvent(
    val id: String,
    val action: String,
    val status: String?,
    val actor: String?,
    val createdAt: String,
)
internal data class BadgeDetail(val request: BadgeRequest, val history: List<BadgeHistoryEvent>, val raw: JsonObject)
internal data class BadgeDraft(
    val categoryId: String,
    val number: String,
    val name: String,
    val surname: String,
    val univ: String,
    val team: String,
)

internal class BadgePermissionDenied : RuntimeException()
internal class BadgeStaleVersion : RuntimeException()

internal fun BadgeDraft.isValid(): Boolean =
    categoryId.isNotBlank() && (name.isNotBlank() || surname.isNotBlank()) &&
        listOf(number, name, surname, univ, team).all { it.trim().length <= 256 }

private fun JsonObject.optionalText(name: String): String? =
    get(name)?.takeUnless { it.isJsonNull }?.asString

internal fun parseBadgeCategory(value: JsonObject): BadgeCategory =
    BadgeCategory(value.get("id").asString, value.get("name").asString, value.get("color_hex").asString)

internal fun parseBadgeCategories(raw: String): List<BadgeCategory> =
    JsonParser.parseString(raw).asJsonArray.map { parseBadgeCategory(it.asJsonObject) }

internal class BadgeCatalogCache(context: Context) {
    private val preferences = context.getSharedPreferences("badge_catalog", Context.MODE_PRIVATE)

    fun load(sheetId: String): List<BadgeCategory>? =
        preferences.getString(sheetId, null)?.let { raw -> runCatching { parseBadgeCategories(raw) }.getOrNull() }

    fun save(sheetId: String, categories: List<BadgeCategory>) {
        require(categories.isNotEmpty())
        val values = JsonArray()
        categories.forEach { category -> values.add(JsonObject().apply {
            addProperty("id", category.id)
            addProperty("name", category.name)
            addProperty("color_hex", category.colorHex)
        }) }
        check(preferences.edit().putString(sheetId, values.toString()).commit())
    }
}

internal fun parseBadgeRequest(value: JsonObject): BadgeRequest =
    BadgeRequest(
        id = value.get("id").asString,
        category = parseBadgeCategory(value.getAsJsonObject("category")),
        number = value.optionalText("number"),
        name = value.optionalText("name"),
        surname = value.optionalText("surname"),
        univ = value.optionalText("univ"),
        team = value.optionalText("team"),
        status = value.get("status").asString,
        delivery = value.get("delivery").asString,
        createdAt = value.get("created_at").asString,
        version = value.get("version")?.asLong ?: 1,
        intendedStatus = value.get("intended_status")?.asString ?: value.get("status").asString,
        source = value.get("source")?.asString ?: "manual",
        createdBy = value.optionalText("created_by_name"),
        contestName = value.optionalText("contest_name"),
        cancellationQueued = value.get("cancellation_queued")?.asBoolean ?: false,
        lastUpdatedAt = value.optionalText("last_updated_at"),
        byWhom = value.optionalText("by_whom"),
        deliveryReason = value.optionalText("delivery_reason"),
    )

internal fun parseBadgeDetail(value: JsonObject): BadgeDetail = BadgeDetail(
    request = parseBadgeRequest(value),
    history = value.getAsJsonArray("history")?.map { item ->
        val event = item.asJsonObject
        BadgeHistoryEvent(
            id = event.get("id").asString,
            action = event.get("action").asString,
            status = event.optionalText("status"),
            actor = event.optionalText("actor"),
            createdAt = event.get("created_at").asString,
        )
    }.orEmpty(),
    raw = value.deepCopy(),
)

internal fun availableBadgeActions(request: BadgeRequest, isAuthor: Boolean, isPrinter: Boolean): List<String> {
    if (request.delivery != "delivered" || request.cancellationQueued) return emptyList()
    return buildList {
        if (request.status != "Cancelled" && (isPrinter || (isAuthor && request.status in listOf("Pending", "Accepted")))) add("cancel")
        if (isPrinter && request.status == "Pending") add("accept")
        if (isPrinter && request.status in listOf("Pending", "Accepted")) {
            add("reject")
            add("print_confirm")
        }
        if (isPrinter && request.status in listOf("Printed", "Awaiting pickup")) add("send_to_desk")
        if (isPrinter && request.status in listOf("Printed", "Sent to desk")) add("await_pickup")
        if (request.status in listOf("Printed", "Sent to desk", "Awaiting pickup")) add("at_desk")
        if (request.status in listOf("Printed", "Sent to desk", "Awaiting pickup", "At desk")) add("hand_out")
        if (isPrinter) {
            listOf("Pending" to "set_status_pending", "Accepted" to "set_status_accepted",
                "Printed" to "set_status_printed", "Sent to desk" to "set_status_sent_to_desk",
                "Awaiting pickup" to "set_status_awaiting_pickup", "At desk" to "set_status_at_desk",
                "Handed out" to "set_status_handed_out", "Rejected" to "set_status_rejected",
                "Cancelled" to "set_status_cancelled").forEach { (status, action) ->
                if (request.status != status) add(action)
            }
        }
    }
}

internal fun badgeActionForStatus(status: String, availableActions: List<String>): String? =
    mapOf(
        "Accepted" to "accept",
        "Rejected" to "reject",
        "Printed" to "print_confirm",
        "Sent to desk" to "send_to_desk",
        "Awaiting pickup" to "await_pickup",
        "At desk" to "at_desk",
        "Handed out" to "hand_out",
        "Cancelled" to "cancel",
    )[status]?.takeIf { it in availableActions }
        ?: mapOf("Pending" to "set_status_pending", "Accepted" to "set_status_accepted",
            "Printed" to "set_status_printed", "Sent to desk" to "set_status_sent_to_desk",
            "Awaiting pickup" to "set_status_awaiting_pickup", "At desk" to "set_status_at_desk",
            "Handed out" to "set_status_handed_out", "Rejected" to "set_status_rejected",
            "Cancelled" to "set_status_cancelled")[status]?.takeIf { it in availableActions }

internal fun badgeStatusForAction(action: String): String? = when (action) {
    "accept" -> "Accepted"
    "reject" -> "Rejected"
    "print_confirm" -> "Printed"
    "send_to_desk" -> "Sent to desk"
    "await_pickup" -> "Awaiting pickup"
    "at_desk" -> "At desk"
    "hand_out" -> "Handed out"
    "cancel" -> "Cancelled"
    "set_status_pending" -> "Pending"
    "set_status_accepted" -> "Accepted"
    "set_status_printed" -> "Printed"
    "set_status_sent_to_desk" -> "Sent to desk"
    "set_status_awaiting_pickup" -> "Awaiting pickup"
    "set_status_at_desk" -> "At desk"
    "set_status_handed_out" -> "Handed out"
    "set_status_rejected" -> "Rejected"
    "set_status_cancelled" -> "Cancelled"
    else -> null
}

internal class BadgeApiClient(
    private val serverUrl: String,
    private val secret: String,
    private val sheetId: String,
) {
    private val base: String get() = "/api/badges/$sheetId"

    fun categories(): List<BadgeCategory> =
        request("GET", "$base/categories").asJsonArray.map { parseBadgeCategory(it.asJsonObject) }

    fun myRequests(status: String? = null): List<BadgeRequest> =
        request("GET", "$base/requests" + if (status == null) "" else "?status=$status")
            .asJsonArray.map { parseBadgeRequest(it.asJsonObject) }

    fun allRequests(status: String? = null): List<BadgeRequest> =
        request("GET", "$base/requests/all" + if (status == null) "" else "?status=$status")
            .asJsonArray.map { parseBadgeRequest(it.asJsonObject) }

    fun detail(requestId: String): BadgeDetail =
        parseBadgeDetail(request("GET", "$base/requests/$requestId").asJsonObject)

    fun action(requestId: String, actionId: String, action: String, expectedVersion: Long): BadgeRequest {
        val body = JsonParser.parseString(actionBody(actionId, action, expectedVersion)).asJsonObject
        return parseBadgeRequest(request("POST", "$base/requests/$requestId/actions", body).asJsonObject)
    }

    fun create(id: String, draft: BadgeDraft): BadgeRequest {
        require(draft.isValid())
        val body = JsonParser.parseString(createBody(id, draft)).asJsonObject
        return parseBadgeRequest(request("POST", "$base/requests", body).asJsonObject)
    }

    fun createBody(id: String, draft: BadgeDraft): String = JsonObject().apply {
        addProperty("id", id)
        addProperty("category_id", draft.categoryId)
        addProperty("number", draft.number.trim())
        addProperty("name", draft.name.trim())
        addProperty("surname", draft.surname.trim())
        addProperty("univ", draft.univ.trim())
        addProperty("team", draft.team.trim())
    }.toString()

    companion object {
        fun actionBody(actionId: String, action: String, expectedVersion: Long): String = JsonObject().apply {
            addProperty("id", actionId)
            addProperty("action", action)
            addProperty("expected_version", expectedVersion)
        }.toString()
    }

    private fun request(method: String, path: String, body: JsonObject? = null): com.google.gson.JsonElement {
        val connection = (URL(normalizeServerUrl(serverUrl) + path).openConnection() as HttpURLConnection).apply {
            requestMethod = method
            connectTimeout = 5_000
            readTimeout = 10_000
            setRequestProperty("Authorization", "Bearer $secret")
            if (body != null) {
                doOutput = true
                setRequestProperty("Content-Type", "application/json")
            }
        }
        try {
            if (body != null) connection.outputStream.use { it.write(body.toString().toByteArray(Charsets.UTF_8)) }
            val code = connection.responseCode
            if (code == 403) throw BadgePermissionDenied()
            if (code == 409) throw BadgeStaleVersion()
            if (code !in 200..299) error("Backend returned HTTP $code")
            return JsonParser.parseString(connection.inputStream.bufferedReader().use { it.readText() })
        } finally { connection.disconnect() }
    }
}
