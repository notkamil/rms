package global.icpc.rms

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.google.gson.GsonBuilder
import com.google.gson.JsonArray
import com.google.gson.JsonElement
import com.google.gson.JsonNull
import com.google.gson.JsonObject
import com.google.gson.JsonParser
import com.google.gson.JsonPrimitive
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context

internal data class OperationField(val key: String, val before: String, val after: String, val changed: Boolean)

private val fieldOrder = listOf("number", "name", "univ", "organizerComment", "slots",
    "registrationId", "registrationVersion", "sourceRevision", "freeComment", "participantChanges",
    "receivedMaterials", "sheetsState", "id", "localOperationId", "localOperationState")
private val sensitiveKey = Regex("secret|token|password|authorization|credential", RegexOption.IGNORE_CASE)

internal fun readableJson(value: JsonElement?, notSet: String, none: String): String = when {
    value == null || value.isJsonNull -> notSet
    value.isJsonPrimitive -> value.asJsonPrimitive.let { if (it.isString) it.asString.ifBlank { notSet } else it.asString }
    value.isJsonArray -> value.asJsonArray.let { array -> if (array.isEmpty) none else array.mapIndexed { index, item ->
        "${index + 1}. ${readableJson(item, notSet, none)}" }.joinToString("\n") }
    else -> value.asJsonObject.entrySet().joinToString("\n") { (key, item) ->
        "${key.replace(Regex("([a-z])([A-Z])"), "$1 $2")}: ${readableJson(item, notSet, none)}" }
}

internal fun operationFields(snapshot: LocalOperationSnapshot, notSet: String, none: String): List<OperationField> {
    val before = JsonParser.parseString(snapshot.beforeJson).asJsonObject
    val after = JsonParser.parseString(snapshot.afterJson).asJsonObject
    val keys = (before.keySet() + after.keySet()).distinct()
    return keys.sortedWith(compareBy<String> { fieldOrder.indexOf(it).takeIf { order -> order >= 0 } ?: Int.MAX_VALUE }
        .thenBy { it }).map { key ->
        val old = before.get(key)
        val new = after.get(key)
        val shownBefore = if (sensitiveKey.containsMatchIn(key)) JsonPrimitive("[redacted]") else old?.let(::sanitized)
        val shownAfter = if (sensitiveKey.containsMatchIn(key)) JsonPrimitive("[redacted]") else new?.let(::sanitized)
        OperationField(key, readableJson(shownBefore, notSet, none),
            readableJson(shownAfter, notSet, none), old != new)
    }
}

internal fun sanitized(value: JsonElement): JsonElement = when {
    value.isJsonArray -> JsonArray().also { target -> value.asJsonArray.forEach { target.add(sanitized(it)) } }
    value.isJsonObject -> JsonObject().also { target -> value.asJsonObject.entrySet().forEach { (key, item) ->
        target.add(key, if (sensitiveKey.containsMatchIn(key))
            JsonPrimitive("[redacted]") else sanitized(item))
    } }
    else -> value.deepCopy()
}

internal fun operationDebugData(operation: OutgoingOperation, snapshot: LocalOperationSnapshot?): String {
    val root = JsonObject()
    root.addProperty("operation_id", operation.operationId)
    root.addProperty("contest_id", operation.contestId)
    root.addProperty("team_id", operation.targetId)
    root.addProperty("kind", operation.kind)
    root.addProperty("state", operation.state)
    root.addProperty("reason", operation.reason)
    root.addProperty("created_at_utc_ms", operation.createdAt)
    root.add("request_payload", runCatching { sanitized(JsonParser.parseString(operation.body)) }.getOrElse { JsonNull.INSTANCE })
    snapshot?.let {
        root.add("saved_before", runCatching { sanitized(JsonParser.parseString(it.beforeJson)) }.getOrElse { JsonNull.INSTANCE })
        root.add("saved_after", runCatching { sanitized(JsonParser.parseString(it.afterJson)) }.getOrElse { JsonNull.INSTANCE })
    }
    return GsonBuilder().setPrettyPrinting().create().toJson(root)
}

internal fun operationActionStringId(kind: String): Int? = when (kind) {
    ADMISSION_MARK -> R.string.admission_title
    "registration.confirm" -> R.string.sync_action_registration
    "registration.edit" -> R.string.sync_action_registration_edit
    "materials.update", "materials.receive" -> R.string.sync_action_materials_update
    "registration.comment" -> R.string.sync_action_comment_edit
    "conflict.resolve" -> R.string.sync_action_conflict_resolution
    else -> null
}

@Composable
internal fun operationActionLabel(kind: String): String = operationActionStringId(kind)?.let { stringResource(it) }
    ?: kind.replace('.', ' ').replace('_', ' ')

@Composable
private fun fieldLabel(key: String): String = when (key) {
    "number" -> stringResource(R.string.sync_field_team_number)
    "name" -> stringResource(R.string.sync_field_team_name)
    "univ" -> stringResource(R.string.sync_field_university)
    "organizerComment" -> stringResource(R.string.sync_field_organizer_comment)
    "slots" -> stringResource(R.string.sync_field_contestants)
    "registrationId" -> stringResource(R.string.sync_field_registration_id)
    "registrationVersion" -> stringResource(R.string.sync_field_registration_version)
    "sourceRevision" -> stringResource(R.string.sync_field_source_revision)
    "freeComment" -> stringResource(R.string.sync_field_comment)
    "participantChanges" -> stringResource(R.string.sync_field_participants)
    "receivedMaterials" -> stringResource(R.string.sync_field_materials)
    "sheetsState" -> stringResource(R.string.sync_field_sheets_state)
    "id" -> stringResource(R.string.sync_field_team_id)
    "localOperationId" -> stringResource(R.string.sync_field_local_operation_id)
    "localOperationState" -> stringResource(R.string.sync_field_local_operation_state)
    else -> key.replace(Regex("([a-z])([A-Z])"), "$1 $2")
}

@Composable
internal fun OperationStateLine(operation: OutgoingOperation, team: Team?) {
    val sheetsBlocked = operation.targetKind == "team" && team?.sheetsState == "blocked"
    val problem = operation.state in setOf("conflict", "rejected", "blocked", "paused", AWAITING_REPLY) ||
        (operation.state == "accepted" && sheetsBlocked)
    val delivery = if (operation.state == "accepted") acceptedDelivery(operation, team) else null
    val icon = when {
        problem -> R.drawable.ic_delivery_warning
        operation.state == "resolved" -> R.drawable.ic_delivery_server
        delivery == AcceptedDelivery.Sheets || delivery == AcceptedDelivery.NewerVersionInSheets -> R.drawable.ic_delivery_sheets
        delivery == AcceptedDelivery.Server || operation.state == "queued" -> R.drawable.ic_delivery_server
        else -> R.drawable.ic_delivery_phone
    }
    val label = stringResource(when {
        operation.state == AWAITING_REPLY -> R.string.admission_awaiting
        operation.state == "conflict" -> R.string.sync_state_conflict
        operation.state == "resolved" && operation.reason == "conflict_resolved_elsewhere" ->
            R.string.sync_state_resolved_elsewhere
        operation.state == "resolved" -> R.string.sync_state_resolved
        operation.state == "rejected" -> R.string.sync_state_rejected
        operation.state == "blocked" -> R.string.sync_state_blocked
        operation.state == "paused" -> R.string.sync_state_paused
        sheetsBlocked && operation.state == "accepted" -> R.string.sync_state_blocked_sheets
        delivery == AcceptedDelivery.Sheets -> R.string.sync_delivered_to_sheets
        delivery == AcceptedDelivery.NewerVersionInSheets -> R.string.sync_delivered_newer_version
        delivery == AcceptedDelivery.Server -> R.string.sync_accepted_by_server
        operation.state == "queued" -> R.string.recent_state_queued
        else -> R.string.recent_state_device
    })
    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Icon(painterResource(icon), contentDescription = null, tint = when (icon) {
            R.drawable.ic_delivery_warning -> MaterialTheme.colorScheme.error
            R.drawable.ic_delivery_sheets -> colorResource(R.color.delivery_sheets)
            R.drawable.ic_delivery_server -> MaterialTheme.colorScheme.primary
            else -> MaterialTheme.colorScheme.onSurfaceVariant
        })
        Text(label, style = MaterialTheme.typography.bodyMedium)
    }
    if (operation.targetKind == ADMISSION && operation.reason != null) {
        Text(operationReasonLabel(LocalContext.current, operation.reason), color = MaterialTheme.colorScheme.error)
    }
}

@Composable
internal fun OperationDetailScreen(operation: OutgoingOperation, contestId: String,
    teamNumber: String, serverTeam: Team?, localState: LocalStateRepository,
    displayOffsetMinutes: Int, onBack: () -> Unit, onRecover: (() -> Unit)?, onResolve: () -> Unit) {
    BackHandler(onBack = onBack)
    val context = LocalContext.current
    val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
    fun copy(value: String) { clipboard.setPrimaryClip(ClipData.newPlainText(context.getString(R.string.app_name), value)) }
    var snapshot by remember(operation.operationId) { mutableStateOf<LocalOperationSnapshot?>(null) }
    var loaded by remember(operation.operationId) { mutableStateOf(false) }
    var copied by remember(operation.operationId) { mutableStateOf(false) }
    LaunchedEffect(operation.operationId) {
        snapshot = localState.operationSnapshot(operation.operationId)
        loaded = true
    }
    Column(Modifier.fillMaxSize()) {
      Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp),
          verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text("$teamNumber · ${operationActionLabel(operation.kind)}", style = MaterialTheme.typography.headlineSmall)
        OperationStateLine(operation, serverTeam)
        Text(displayTime(operation.createdAt, displayOffsetMinutes), style = MaterialTheme.typography.bodyMedium)
        if (acceptedDelivery(operation, serverTeam) == AcceptedDelivery.NewerVersionInSheets) {
            Text(stringResource(R.string.sync_newer_version_explanation), style = MaterialTheme.typography.bodyMedium)
        }
        operation.reason?.takeUnless { operation.state == "resolved" }?.let {
            Text(it, color = MaterialTheme.colorScheme.error)
        }
        if (onRecover != null && rejectedRecoveryData(operation) != null) {
            Button(onClick = onRecover) { Text(stringResource(R.string.recovery_open)) }
        }
        if (operation.state == "conflict") {
            Button(onClick = onResolve) { Text(stringResource(R.string.conflict_review_title)) }
        }
        when {
            !loaded -> Text(stringResource(R.string.sync_before_after_loading))
            snapshot == null -> Text(stringResource(R.string.sync_before_after_unavailable))
            else -> operationFields(snapshot!!, stringResource(R.string.sync_not_set), stringResource(R.string.sync_none)).forEach { field ->
                Text(fieldLabel(field.key), style = MaterialTheme.typography.labelLarge)
                if (field.changed) {
                    Surface(color = colorResource(R.color.sync_old_value), shape = RoundedCornerShape(8.dp)) {
                        Text(field.before, Modifier.fillMaxWidth().padding(8.dp), color = colorResource(R.color.sync_old_text))
                    }
                    Icon(painterResource(R.drawable.ic_operation_arrow_forward), contentDescription = stringResource(R.string.sync_changed_to))
                    Surface(color = colorResource(R.color.sync_new_value), shape = RoundedCornerShape(8.dp)) {
                        Text(field.after, Modifier.fillMaxWidth().padding(8.dp), color = colorResource(R.color.sync_new_text))
                    }
                } else Text(field.after, style = MaterialTheme.typography.bodyMedium)
            }
        }
        Text(stringResource(R.string.sync_full_operation_id), style = MaterialTheme.typography.labelLarge)
        Text(operation.operationId, Modifier.fillMaxWidth().clickable {
            copy(operation.operationId); copied = true
        }, style = MaterialTheme.typography.bodyMedium)
        Text(stringResource(R.string.sync_full_contest_id), style = MaterialTheme.typography.labelLarge)
        Text(contestId, Modifier.fillMaxWidth().clickable {
            copy(contestId); copied = true
        }, style = MaterialTheme.typography.bodyMedium)
        TextButton(onClick = { copy(operationDebugData(operation, snapshot)); copied = true }) {
            Text(stringResource(R.string.sync_copy_debug_data))
        }
        if (copied) Text(stringResource(R.string.sync_copied))
      }
      SyncBackButton(onBack, Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp))
    }
}

@Composable
internal fun SyncBackButton(onBack: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true) {
    OutlinedButton(onClick = onBack, enabled = enabled, modifier = modifier.height(64.dp)) {
        Icon(painterResource(R.drawable.ic_checkin_arrow_back),
            contentDescription = stringResource(R.string.back), modifier = Modifier.size(26.dp))
    }
}
