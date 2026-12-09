package global.icpc.rms

import android.graphics.Color as AndroidColor
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Card
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import kotlinx.coroutines.launch
import java.util.UUID
import com.google.gson.GsonBuilder

private val statuses = listOf("Pending", "Accepted", "Printed", "Sent to desk", "Awaiting pickup", "At desk", "Handed out", "Rejected", "Cancelled")

private fun badgeColor(hex: String): Color =
    runCatching { Color(AndroidColor.parseColor(hex)) }.getOrDefault(Color.Gray)

@Composable
private fun statusLabel(status: String): String {
    val resource = when (status) {
    "Pending" -> R.string.badge_status_pending
    "Accepted" -> R.string.badge_status_accepted
    "Printed" -> R.string.badge_status_printed
    "Sent to desk" -> R.string.badge_status_sent_to_desk
    "Awaiting pickup" -> R.string.badge_status_awaiting_pickup
    "At desk" -> R.string.badge_status_at_desk
    "Handed out" -> R.string.badge_status_handed_out
    "Rejected" -> R.string.badge_status_rejected
    "Cancelled" -> R.string.badge_status_cancelled
    else -> return status
    }
    return stringResource(resource)
}

@Composable
private fun deliveryLabel(request: BadgeRequest): String = stringResource(when {
    request.delivery == "local" -> R.string.badge_delivery_local
    request.delivery == "delivered" -> R.string.badge_delivery_delivered
    request.delivery == "blocked" && request.deliveryReason == "sheet_status_changed" -> R.string.badge_delivery_status_changed
    request.delivery == "blocked" -> R.string.badge_delivery_blocked
    else -> R.string.badge_delivery_pending
})

@Composable
private fun statusColor(status: String): Color {
    val resource = when (status) {
    "Pending" -> R.color.badge_icon_pending
    "Accepted" -> R.color.badge_icon_accepted
    "Printed" -> R.color.badge_icon_printed
    "Sent to desk" -> R.color.badge_icon_sent_to_desk
    "Awaiting pickup" -> R.color.badge_icon_awaiting_pickup
    "At desk" -> R.color.badge_icon_at_desk
    "Handed out" -> R.color.badge_icon_handed_out
    "Rejected" -> R.color.badge_icon_rejected
    "Cancelled" -> R.color.badge_icon_cancelled
    else -> return MaterialTheme.colorScheme.onSurfaceVariant
    }
    return colorResource(resource)
}

private fun statusIcon(status: String): Int = when (status) {
    "Pending" -> R.drawable.ic_badge_schedule
    "Accepted" -> R.drawable.ic_badge_check_circle
    "Printed" -> R.drawable.ic_badge_print
    "Sent to desk" -> R.drawable.ic_badge_delivery_truck_speed
    "Awaiting pickup" -> R.drawable.ic_badge_person_alert
    "At desk" -> R.drawable.ic_badge_location_home
    "Handed out" -> R.drawable.ic_badge_flag_check
    "Rejected" -> R.drawable.ic_badge_block
    "Cancelled" -> R.drawable.ic_badge_cancel
    else -> R.drawable.ic_delivery_warning
}

private fun deliveryIcon(delivery: String): Int = when (delivery) {
    "local" -> R.drawable.ic_delivery_phone
    "delivered" -> R.drawable.ic_delivery_sheets
    "blocked" -> R.drawable.ic_delivery_warning
    else -> R.drawable.ic_delivery_server
}

@Composable
internal fun BadgeScreen(
    client: BadgeApiClient,
    sheetId: String,
    displayOffsetMinutes: Int = INITIAL_DISPLAY_OFFSET_MINUTES,
    isPrinter: Boolean = false,
    onFormStateChange: (Boolean) -> Unit,
    loadCategories: suspend () -> List<BadgeCategory> = { withContext(Dispatchers.IO) { client.categories() } },
    loadRequests: suspend () -> List<BadgeRequest> = { withContext(Dispatchers.IO) { client.myRequests() } },
    loadAllRequests: suspend () -> List<BadgeRequest> = { withContext(Dispatchers.IO) { client.allRequests() } },
    loadDetail: suspend (String) -> BadgeDetail = { id -> withContext(Dispatchers.IO) { client.detail(id) } },
    createRequest: suspend (String, BadgeDraft) -> BadgeRequest = { id, draft ->
        withContext(Dispatchers.IO) { client.create(id, draft) }
    },
    sendAction: suspend (String, String, String, Long) -> BadgeRequest = { requestId, actionId, action, version ->
        withContext(Dispatchers.IO) { client.action(requestId, actionId, action, version) }
    },
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val catalogCache = remember(sheetId) { BadgeCatalogCache(context) }
    var categories by remember(sheetId) { mutableStateOf(catalogCache.load(sheetId).orEmpty()) }
    var requests by remember(sheetId) { mutableStateOf<List<BadgeRequest>>(emptyList()) }
    var selectedDetail by remember(sheetId) { mutableStateOf<BadgeDetail?>(null) }
    var detailError by remember(sheetId) { mutableStateOf("") }
    var myRequestIds by remember(sheetId) { mutableStateOf<Set<String>>(emptySet()) }
    var selectedStatus by rememberSaveable(sheetId) { mutableStateOf<String?>(null) }
    var showAll by rememberSaveable(sheetId) { mutableStateOf(false) }
    var selectedRequestId by rememberSaveable(sheetId) { mutableStateOf<String?>(null) }
    var statusDiagramOpen by rememberSaveable(sheetId) { mutableStateOf(false) }
    var chosenStatus by rememberSaveable(sheetId) { mutableStateOf<String?>(null) }
    var pendingActionId by rememberSaveable(sheetId) { mutableStateOf<String?>(null) }
    var pendingActionName by rememberSaveable(sheetId) { mutableStateOf<String?>(null) }
    var pendingActionRequestId by rememberSaveable(sheetId) { mutableStateOf<String?>(null) }
    var pendingActionVersion by rememberSaveable(sheetId) { mutableStateOf(0L) }
    var creating by remember(sheetId) { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var loadError by remember { mutableStateOf("") }
    var error by remember { mutableStateOf("") }
    var message by remember { mutableStateOf("") }
    var reload by remember { mutableStateOf(0) }
    val listScroll = rememberScrollState()
    val detailScroll = rememberScrollState()

    BackHandler(enabled = selectedRequestId != null && !busy && pendingActionId == null) {
        if (statusDiagramOpen) {
            statusDiagramOpen = false
            chosenStatus = null
        } else selectedRequestId = null
    }

    LaunchedEffect(selectedRequestId) {
        if (selectedRequestId != null) detailScroll.scrollTo(0)
        statusDiagramOpen = false
        chosenStatus = null
    }

    LaunchedEffect(creating) { onFormStateChange(creating) }
    LaunchedEffect(sheetId, showAll, isPrinter, reload) {
        while (true) {
            try {
                val fetched = loadCategories()
                if (fetched.isNotEmpty() && fetched != categories) {
                    catalogCache.save(sheetId, fetched)
                    categories = fetched
                }
                val mine = loadRequests()
                myRequestIds = mine.mapTo(mutableSetOf()) { it.id }
                requests = if (showAll) loadAllRequests() else mine
                loadError = ""
            } catch (cancelled: CancellationException) { throw cancelled }
            catch (failed: Exception) { loadError = if (failed is BadgePermissionDenied) context.getString(R.string.reason_permission_denied)
                else failed.message ?: context.getString(R.string.badges_load_failed) }
            delay(15_000)
        }
    }
    val selected = requests.firstOrNull { it.id == selectedRequestId }
    LaunchedEffect(sheetId, selectedRequestId, selected?.version, selected?.delivery, reload) {
        val id = selectedRequestId ?: return@LaunchedEffect
        try {
            selectedDetail = loadDetail(id)
            detailError = ""
        } catch (cancelled: CancellationException) { throw cancelled }
        catch (failed: Exception) {
            detailError = failed.message ?: context.getString(R.string.badges_load_failed)
        }
    }

    if (creating) {
        BadgeCreateForm(categories = categories, busy = busy, onCancel = {
            creating = false; error = ""; message = ""
        }, onSubmit = { id, draft ->
            busy = true; error = ""; message = ""
            try {
                val saved = createRequest(id, draft)
                creating = false
                message = context.getString(if (saved.delivery == "local") R.string.saved_on_device else R.string.badge_request_saved)
                reload++
            } catch (cancelled: CancellationException) { throw cancelled }
            catch (failed: Exception) { error = if (failed is BadgePermissionDenied) context.getString(R.string.reason_permission_denied)
                else failed.message ?: context.getString(R.string.badge_request_failed) }
            finally { busy = false }
        })
        if (error.isNotBlank()) Text(error, color = MaterialTheme.colorScheme.error, modifier = Modifier.padding(12.dp))
        return
    }

    val detail = selectedDetail?.takeIf { detailError.isBlank() && it.request.id == selectedRequestId &&
        (selected == null || it.request.version == selected.version && it.request.delivery == selected.delivery) }
    val submitAction: (String) -> Unit = { action ->
        if (detail != null) {
            if (pendingActionId == null) {
                pendingActionId = UUID.randomUUID().toString()
                pendingActionName = action
                pendingActionRequestId = detail.request.id
                pendingActionVersion = detail.request.version
            }
            val actionId = pendingActionId
            if (actionId != null && pendingActionName == action) {
                busy = true; error = ""; message = ""
                scope.launch {
                    try {
                        val updated = sendAction(detail.request.id, actionId, action, pendingActionVersion)
                        requests = requests.map { if (it.id == updated.id) updated else it }
                        selectedDetail = null
                        pendingActionId = null; pendingActionName = null; pendingActionRequestId = null
                        statusDiagramOpen = false; chosenStatus = null
                        message = context.getString(if (updated.delivery == "local") R.string.saved_on_device else R.string.badge_action_saved)
                        reload++
                    } catch (cancelled: CancellationException) { throw cancelled }
                    catch (failed: Exception) {
                        if (failed is BadgeStaleVersion || failed is BadgePermissionDenied) {
                            pendingActionId = null; pendingActionName = null; pendingActionRequestId = null
                            selectedDetail = null
                            statusDiagramOpen = false; chosenStatus = null
                            reload++
                        }
                        error = when (failed) {
                            is BadgeStaleVersion -> context.getString(R.string.badge_action_stale)
                            is BadgePermissionDenied -> context.getString(R.string.reason_permission_denied)
                            else -> context.getString(R.string.badge_action_retry)
                        }
                    } finally { busy = false }
                }
            }
        }
    }

    if (statusDiagramOpen && detail != null) {
        BadgeStatusDiagram(
            request = detail.request,
            isAuthor = detail.request.id in myRequestIds,
            isPrinter = isPrinter,
            chosenStatus = chosenStatus,
            pendingAction = if (pendingActionRequestId == detail.request.id) pendingActionName else null,
            busy = busy,
            error = error,
            onChoose = { chosenStatus = it },
            onClose = { statusDiagramOpen = false; chosenStatus = null },
            onConfirm = submitAction,
        )
        return
    }

    Column(Modifier.fillMaxSize()) {
      Column(Modifier.weight(1f).verticalScroll(if (selectedRequestId == null) listScroll else detailScroll)
          .padding(start = 16.dp, top = if (selectedRequestId == null) 0.dp else 16.dp,
              end = 16.dp, bottom = 16.dp),
          verticalArrangement = Arrangement.spacedBy(12.dp)) {
        if (selectedRequestId != null) {
            if (detail == null) {
                Text(if (detailError.isBlank()) stringResource(R.string.badge_details_loading) else detailError)
                if (detailError.isNotBlank()) TextButton(onClick = { reload++ }) { Text(stringResource(R.string.retry)) }
                return@Column
            }
            if (error.isNotBlank()) Text(error, color = MaterialTheme.colorScheme.error)
            if (message.isNotBlank()) Text(message)
            BadgeRequestDetail(
                detail = detail,
                displayOffsetMinutes = displayOffsetMinutes,
            )
            return@Column
        }
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(stringResource(if (showAll) R.string.all_badge_requests else R.string.my_badge_requests),
                modifier = Modifier.weight(1f), style = MaterialTheme.typography.titleLarge)
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(stringResource(R.string.badge_scope_my), style = MaterialTheme.typography.labelMedium)
                Switch(checked = showAll, enabled = pendingActionId == null,
                    onCheckedChange = { showAll = it; selectedRequestId = null },
                    modifier = Modifier.testTag("badge-request-scope").semantics {
                        contentDescription = context.getString(R.string.badge_scope_description,
                            context.getString(if (showAll) R.string.badge_scope_all else R.string.badge_scope_my))
                    })
                Text(stringResource(R.string.badge_scope_all), style = MaterialTheme.typography.labelMedium)
            }
        }
        if (loadError.isNotBlank()) Text(loadError, color = MaterialTheme.colorScheme.error)
        if (error.isNotBlank()) Text(error, color = MaterialTheme.colorScheme.error)
        if (message.isNotBlank()) Text(message)
        Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilterChip(selected = selectedStatus == null, onClick = { selectedStatus = null },
                label = { Text(stringResource(R.string.badge_filter_all)) })
            statuses.forEach { status ->
                FilterChip(selected = selectedStatus == status, onClick = { selectedStatus = status },
                    label = { Text(statusLabel(status)) })
            }
        }
        val visible = requests.filter { selectedStatus == null || it.status == selectedStatus }
        if (visible.isEmpty()) Text(stringResource(R.string.no_badge_requests))
        visible.forEach { request ->
            BadgeRequestCard(request, displayOffsetMinutes, enabled = pendingActionId == null || pendingActionRequestId == request.id) {
                selectedDetail = null
                detailError = ""
                selectedRequestId = request.id
            }
        }
      }
      if (selectedRequestId == null) {
          Button(onClick = { creating = true; error = ""; message = "" }, enabled = pendingActionId == null,
              modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp).height(64.dp)
                  .testTag("add-badge-request"), contentPadding = PaddingValues(0.dp)) {
              Icon(painterResource(R.drawable.ic_badge_add),
                  contentDescription = stringResource(R.string.add_badge_request), modifier = Modifier.size(28.dp))
          }
      } else {
          Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
              horizontalArrangement = Arrangement.spacedBy(8.dp)) {
              OutlinedButton(onClick = { selectedRequestId = null }, enabled = !busy && pendingActionId == null,
                  modifier = Modifier.weight(1f).height(64.dp).testTag("badge-detail-back"),
                  contentPadding = PaddingValues(0.dp)) {
                  Icon(painterResource(R.drawable.ic_checkin_arrow_back),
                      contentDescription = stringResource(R.string.back), modifier = Modifier.size(28.dp))
              }
              Button(onClick = {
                  statusDiagramOpen = true
                  chosenStatus = pendingActionName?.let(::badgeStatusForAction)
              }, enabled = detail != null && !busy,
                  modifier = Modifier.weight(1f).height(64.dp).testTag("badge-change-status")) {
                  Text(stringResource(R.string.badge_change_status))
              }
          }
      }
    }
}

@Composable
internal fun BadgeRequestCard(request: BadgeRequest, displayOffsetMinutes: Int, enabled: Boolean = true, onClick: (() -> Unit)? = null) {
    val cornerRadius = 12.dp
    val categoryColor = badgeColor(request.category.colorHex)
    Card(modifier = Modifier.fillMaxWidth().then(if (onClick != null) Modifier.clickable(enabled = enabled, onClick = onClick) else Modifier),
        shape = RoundedCornerShape(cornerRadius)) {
        Column(
            Modifier.fillMaxWidth()
                .drawBehind { drawRect(categoryColor, size = Size(cornerRadius.toPx(), size.height)) }
                .padding(start = cornerRadius + 12.dp, top = 12.dp, end = 12.dp, bottom = 12.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Text(request.category.name, style = MaterialTheme.typography.titleMedium)
            val name = listOfNotNull(request.name, request.surname).joinToString(" ")
            Text(request.number?.let { "$it · $name" } ?: name)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Icon(painterResource(statusIcon(request.status)), contentDescription = null,
                    modifier = Modifier.size(20.dp), tint = statusColor(request.status))
                Text(statusLabel(request.status), style = MaterialTheme.typography.bodyMedium)
            }
            val syncIcon = deliveryIcon(request.delivery)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Icon(painterResource(syncIcon), contentDescription = null, modifier = Modifier.size(20.dp),
                    tint = when (syncIcon) {
                        R.drawable.ic_delivery_warning -> MaterialTheme.colorScheme.error
                        R.drawable.ic_delivery_sheets -> colorResource(R.color.delivery_sheets)
                        R.drawable.ic_delivery_server -> MaterialTheme.colorScheme.primary
                        else -> MaterialTheme.colorScheme.onSurfaceVariant
                    })
                Text(deliveryLabel(request), style = MaterialTheme.typography.bodyMedium)
            }
            if (request.cancellationQueued) Text(stringResource(R.string.badge_cancellation_queued))
            Text(stringResource(R.string.badge_created_time, displayIsoTime(request.createdAt, displayOffsetMinutes)),
                style = MaterialTheme.typography.bodySmall)
        }
    }
}

@Composable
private fun BadgeRequestDetail(
    detail: BadgeDetail,
    displayOffsetMinutes: Int,
) {
    val request = detail.request
    val empty = stringResource(R.string.badge_empty_field)
    val context = LocalContext.current
    val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
    var copied by remember(request.id) { mutableStateOf(false) }
    fun copy(value: String) {
        clipboard.setPrimaryClip(ClipData.newPlainText(context.getString(R.string.app_name), value))
        copied = true
    }
    BadgeRequestCard(request, displayOffsetMinutes)
    if (request.status != request.intendedStatus) {
        Text(stringResource(R.string.badge_intended_transition, statusLabel(request.status), statusLabel(request.intendedStatus)),
            style = MaterialTheme.typography.bodyMedium)
    }
    Text(stringResource(R.string.badge_details_heading), style = MaterialTheme.typography.titleLarge)
    BadgeDetailField(stringResource(R.string.select_badge_role), request.category.name)
    BadgeDetailField(stringResource(R.string.badge_number), request.number?.ifBlank { empty } ?: empty)
    BadgeDetailField(stringResource(R.string.badge_name), request.name?.ifBlank { empty } ?: empty)
    BadgeDetailField(stringResource(R.string.badge_surname), request.surname?.ifBlank { empty } ?: empty)
    BadgeDetailField(stringResource(R.string.badge_univ), request.univ?.ifBlank { empty } ?: empty)
    BadgeDetailField(stringResource(R.string.badge_team), request.team?.ifBlank { empty } ?: empty)
    Text(stringResource(R.string.badge_history_heading), style = MaterialTheme.typography.titleLarge)
    if (detail.history.isEmpty()) Text(stringResource(R.string.badge_history_unavailable))
    detail.history.forEach { event ->
        val eventName = when (event.action) {
            "created" -> stringResource(R.string.badge_history_created)
            "historical_import" -> stringResource(R.string.badge_history_imported)
            "cancel_queued" -> stringResource(R.string.badge_history_cancel_queued)
            "cancel_skipped" -> stringResource(R.string.badge_history_cancel_skipped)
            else -> if (event.status != null) statusLabel(event.status) else event.action.replace('_', ' ')
        }
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(stringResource(R.string.badge_history_event, eventName, event.actor ?: stringResource(R.string.badge_unknown_actor)),
                style = MaterialTheme.typography.bodyMedium)
            Text(displayIsoTime(event.createdAt, displayOffsetMinutes), style = MaterialTheme.typography.bodySmall)
        }
    }
    Text(stringResource(R.string.badge_request_details), style = MaterialTheme.typography.titleLarge)
    BadgeDetailField(stringResource(R.string.badge_source_heading), stringResource(when (request.source) {
        "replacement" -> R.string.badge_source_replacement
        "manual" -> R.string.badge_source_manual
        else -> R.string.badge_source_unknown
    }))
    BadgeDetailField(stringResource(R.string.badge_created_by_heading), request.createdBy?.ifBlank { empty } ?: empty)
    BadgeDetailField(stringResource(R.string.badge_contest_heading), request.contestName?.ifBlank { empty } ?: empty)
    BadgeDetailField(stringResource(R.string.badge_created_heading), displayIsoTime(request.createdAt, displayOffsetMinutes))
    BadgeDetailField(stringResource(R.string.badge_updated_heading), request.lastUpdatedAt?.let { displayIsoTime(it, displayOffsetMinutes) } ?: empty)
    BadgeDetailField(stringResource(R.string.badge_by_whom_heading), request.byWhom?.ifBlank { empty } ?: empty)
    Text(stringResource(R.string.badge_request_id_heading), style = MaterialTheme.typography.labelLarge)
    Text(request.id, Modifier.fillMaxWidth().clickable { copy(request.id) }, style = MaterialTheme.typography.bodyMedium)
    TextButton(onClick = { copy(badgeDebugData(detail)) }) {
        Text(stringResource(R.string.badge_copy_debug_data))
    }
    if (copied) Text(stringResource(R.string.sync_copied))
}

@Composable
private fun BadgeStatusDiagram(
    request: BadgeRequest,
    isAuthor: Boolean,
    isPrinter: Boolean,
    chosenStatus: String?,
    pendingAction: String?,
    busy: Boolean,
    error: String,
    onChoose: (String) -> Unit,
    onClose: () -> Unit,
    onConfirm: (String) -> Unit,
) {
    val available = pendingAction?.let(::listOf) ?: availableBadgeActions(request, isAuthor, isPrinter)
    val chosenAction = chosenStatus?.let { badgeActionForStatus(it, available) }
    Column(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxWidth().padding(start = 16.dp, top = 16.dp, end = 16.dp, bottom = 8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(stringResource(R.string.badge_status_diagram), style = MaterialTheme.typography.headlineSmall)
            Text(stringResource(R.string.badge_current_status, statusLabel(request.status)),
                style = MaterialTheme.typography.bodyLarge)
            Text(stringResource(R.string.badge_new_status,
                chosenStatus?.let { statusLabel(it) } ?: stringResource(R.string.badge_no_status_selected)),
                style = MaterialTheme.typography.bodyLarge)
            if (request.status != request.intendedStatus) {
                Text(stringResource(R.string.badge_intended_transition, statusLabel(request.status),
                    statusLabel(request.intendedStatus)), style = MaterialTheme.typography.bodySmall)
            }
            if (error.isNotBlank()) Text(error, color = MaterialTheme.colorScheme.error)
        }
        Column(Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState())
            .padding(horizontal = 16.dp, vertical = 8.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Column(Modifier.fillMaxWidth().widthIn(max = 360.dp).padding(top = 8.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(4.dp)) {
                BadgeDiagramNode("Pending", request.status, chosenStatus, available, busy, onChoose)
                BadgeDiagramArrow()
                BadgeDiagramChoice("Accepted", "Rejected", R.string.badge_accepted_to_printed,
                    request.status, chosenStatus, available, busy, onChoose)
                BadgeDiagramArrow()
                BadgeDiagramNode("Printed", request.status, chosenStatus, available, busy, onChoose)
                BadgeDiagramArrow()
                BadgeDiagramChoice("Sent to desk", "Awaiting pickup", R.string.badge_routes_to_desk,
                    request.status, chosenStatus, available, busy, onChoose)
                BadgeDiagramArrow()
                BadgeDiagramNode("At desk", request.status, chosenStatus, available, busy, onChoose)
                BadgeDiagramArrow()
                BadgeDiagramNode("Handed out", request.status, chosenStatus, available, busy, onChoose)
                Surface(Modifier.fillMaxWidth().padding(top = 12.dp, bottom = 4.dp),
                    color = MaterialTheme.colorScheme.outlineVariant, shape = RoundedCornerShape(1.dp)) {
                    Box(Modifier.height(1.dp))
                }
                BadgeDiagramNode("Cancelled", request.status, chosenStatus, available, busy, onChoose)
            }
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(onClick = onClose, enabled = !busy && pendingAction == null,
                modifier = Modifier.weight(1f).height(64.dp).testTag("badge-status-close"),
                contentPadding = PaddingValues(0.dp)) {
                Icon(painterResource(R.drawable.ic_registration_close),
                    contentDescription = stringResource(R.string.close), modifier = Modifier.size(28.dp))
            }
            Button(onClick = { chosenAction?.let(onConfirm) }, enabled = !busy && chosenAction != null,
                modifier = Modifier.weight(1f).height(64.dp).testTag("badge-status-confirm"),
                contentPadding = PaddingValues(0.dp)) {
                Icon(painterResource(R.drawable.ic_registration_check),
                    contentDescription = stringResource(if (pendingAction == chosenAction) R.string.badge_action_retry_button
                        else R.string.badge_status_confirm), modifier = Modifier.size(28.dp))
            }
        }
    }
}

@Composable
private fun BadgeDiagramArrow() {
    Icon(painterResource(R.drawable.ic_overview_arrow_downward), contentDescription = null,
        tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(22.dp))
}

@Composable
private fun BadgeDiagramChoice(
    first: String,
    second: String,
    caption: Int,
    currentStatus: String,
    chosenStatus: String?,
    availableActions: List<String>,
    busy: Boolean,
    onChoose: (String) -> Unit,
) {
    Surface(Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp),
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
        color = MaterialTheme.colorScheme.surfaceContainerLow) {
        Column(Modifier.padding(8.dp), horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(4.dp)) {
            BadgeDiagramNode(first, currentStatus, chosenStatus, availableActions, busy, onChoose)
            Text(stringResource(R.string.badge_status_or),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                style = MaterialTheme.typography.labelMedium)
            BadgeDiagramNode(second, currentStatus, chosenStatus, availableActions, busy, onChoose)
            Surface(Modifier.fillMaxWidth().padding(top = 4.dp),
                color = MaterialTheme.colorScheme.outlineVariant) { Box(Modifier.height(1.dp)) }
            Text(stringResource(caption), color = MaterialTheme.colorScheme.onSurfaceVariant,
                style = MaterialTheme.typography.labelMedium)
        }
    }
}

@Composable
private fun BadgeDiagramNode(
    status: String,
    currentStatus: String,
    chosenStatus: String?,
    availableActions: List<String>,
    busy: Boolean,
    onChoose: (String) -> Unit,
    modifier: Modifier = Modifier.fillMaxWidth(0.75f),
) {
    val label = statusLabel(status)
    val nodeModifier = modifier.height(48.dp).testTag("badge-status-${status.replace(' ', '-').lowercase()}")
    val content: @Composable () -> Unit = {
        Icon(painterResource(statusIcon(status)), contentDescription = null,
            modifier = Modifier.size(20.dp))
        Spacer(Modifier.width(6.dp))
        Text(label, maxLines = 1)
    }
    when {
        currentStatus == status -> Button(onClick = {}, enabled = false, modifier = nodeModifier,
            colors = ButtonDefaults.buttonColors(disabledContainerColor = MaterialTheme.colorScheme.secondaryContainer,
                disabledContentColor = MaterialTheme.colorScheme.onSecondaryContainer)) { content() }
        chosenStatus == status -> Button(onClick = { onChoose(status) }, enabled = !busy,
            modifier = nodeModifier) { content() }
        else -> OutlinedButton(onClick = { onChoose(status) }, enabled = !busy &&
            badgeActionForStatus(status, availableActions) != null, modifier = nodeModifier) { content() }
    }
}

@Composable
private fun BadgeDetailField(label: String, value: String) {
    Text(label, style = MaterialTheme.typography.labelLarge)
    Text(value, style = MaterialTheme.typography.bodyMedium)
}

internal fun badgeDebugData(detail: BadgeDetail): String =
    GsonBuilder().setPrettyPrinting().create().toJson(sanitized(detail.raw))

@Composable
private fun BadgeCreateForm(
    categories: List<BadgeCategory>,
    busy: Boolean,
    onCancel: () -> Unit,
    onSubmit: suspend (String, BadgeDraft) -> Unit,
) {
    val context = LocalContext.current
    var categoryId by remember { mutableStateOf("") }
    var number by remember { mutableStateOf("") }
    var name by remember { mutableStateOf("") }
    var surname by remember { mutableStateOf("") }
    var univ by remember { mutableStateOf("") }
    var team by remember { mutableStateOf("") }
    var pendingId by remember { mutableStateOf<String?>(null) }
    var menuOpen by remember { mutableStateOf(false) }
    var discardPrompt by remember { mutableStateOf(false) }
    var focusedField by remember { mutableStateOf<Int?>(null) }
    val focusRequesters = remember { List(5) { FocusRequester() } }
    val focusManager = LocalFocusManager.current
    val keyboardController = LocalSoftwareKeyboardController.current
    val keyboardVisible = WindowInsets.ime.getBottom(LocalDensity.current) > 0
    val scope = rememberCoroutineScope()
    val category = categories.firstOrNull { it.id == categoryId }
    val draft = BadgeDraft(categoryId, number, name, surname, univ, team)
    val canEdit = !busy && pendingId == null
    val hasInput = listOf(categoryId, number, name, surname, univ, team).any { it.isNotBlank() }
    val requestCancel = { if (hasInput) discardPrompt = true else onCancel() }
    fun dismissInput() {
        keyboardController?.hide()
        focusManager.clearFocus(force = true)
        focusedField = null
    }
    fun nextField() {
        focusedField?.takeIf { it < 4 }?.let { focusRequesters[it + 1].requestFocus() }
    }
    LaunchedEffect(keyboardVisible) {
        if (!keyboardVisible) {
            focusManager.clearFocus()
            focusedField = null
        }
    }
    BackHandler(enabled = !busy && pendingId == null) {
        if (keyboardVisible && focusedField != null) dismissInput() else requestCancel()
    }
    if (discardPrompt) {
        AlertDialog(
            onDismissRequest = { discardPrompt = false },
            title = { Text(stringResource(R.string.discard_unsaved_form_title)) },
            text = { Text(stringResource(R.string.discard_unsaved_form_body)) },
            confirmButton = { TextButton(onClick = { discardPrompt = false; onCancel() }) {
                Text(stringResource(R.string.discard_draft))
            } },
            dismissButton = { TextButton(onClick = { discardPrompt = false }) {
                Text(stringResource(R.string.keep_editing))
            } },
        )
    }

    Column(Modifier.fillMaxSize().dismissCheckInInputOnBlankTap(keyboardVisible && focusedField != null, ::dismissInput)) {
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(stringResource(R.string.add_badge_request), style = MaterialTheme.typography.headlineSmall)
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Box(Modifier.size(48.dp).background(category?.let { badgeColor(it.colorHex) } ?: Color.Transparent,
                    RoundedCornerShape(8.dp)))
                Box {
                    OutlinedButton(onClick = { menuOpen = true }, enabled = canEdit,
                        modifier = Modifier.height(48.dp)) {
                        Text(category?.name ?: stringResource(R.string.select_badge_role))
                    }
                    DropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                        categories.forEach { option ->
                            DropdownMenuItem(text = { Text(option.name) }, onClick = {
                                categoryId = option.id; menuOpen = false
                            })
                        }
                    }
                }
            }
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(number, { number = it }, enabled = canEdit,
                    label = { Text(stringResource(R.string.badge_number)) }, singleLine = true,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
                    keyboardActions = KeyboardActions(onNext = { nextField() }),
                    modifier = Modifier.weight(1f).focusRequester(focusRequesters[0])
                        .onFocusChanged { if (it.isFocused) focusedField = 0 else if (focusedField == 0) focusedField = null }
                        .testTag("badge-number"))
                OutlinedButton(onClick = { number += "☆" }, enabled = canEdit,
                    modifier = Modifier.size(56.dp).align(Alignment.Bottom).testTag("badge-number-star").semantics {
                        contentDescription = context.getString(R.string.badge_number_add_star)
                    }, shape = CircleShape, contentPadding = PaddingValues(0.dp)) {
                    Icon(painterResource(R.drawable.ic_badge_star_outline), contentDescription = null,
                        modifier = Modifier.size(28.dp))
                }
            }
            OutlinedTextField(name, { name = it }, enabled = canEdit,
                label = { Text(stringResource(R.string.badge_name)) }, singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
                keyboardActions = KeyboardActions(onNext = { nextField() }),
                modifier = Modifier.fillMaxWidth().focusRequester(focusRequesters[1])
                    .onFocusChanged { if (it.isFocused) focusedField = 1 else if (focusedField == 1) focusedField = null })
            OutlinedTextField(surname, { surname = it }, enabled = canEdit,
                label = { Text(stringResource(R.string.badge_surname)) }, singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
                keyboardActions = KeyboardActions(onNext = { nextField() }),
                modifier = Modifier.fillMaxWidth().focusRequester(focusRequesters[2])
                    .onFocusChanged { if (it.isFocused) focusedField = 2 else if (focusedField == 2) focusedField = null })
            OutlinedTextField(univ, { univ = it }, enabled = canEdit,
                label = { Text(stringResource(R.string.badge_univ)) }, singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
                keyboardActions = KeyboardActions(onNext = { nextField() }),
                modifier = Modifier.fillMaxWidth().focusRequester(focusRequesters[3])
                    .onFocusChanged { if (it.isFocused) focusedField = 3 else if (focusedField == 3) focusedField = null })
            OutlinedTextField(team, { team = it }, enabled = canEdit,
                label = { Text(stringResource(R.string.badge_team)) }, singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { dismissInput() }),
                modifier = Modifier.fillMaxWidth().focusRequester(focusRequesters[4])
                    .onFocusChanged { if (it.isFocused) focusedField = 4 else if (focusedField == 4) focusedField = null })
            Text(stringResource(R.string.badge_name_or_surname_required), style = MaterialTheme.typography.bodySmall)
            if (pendingId != null) Text(stringResource(R.string.badge_retry_same_request))
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (keyboardVisible && focusedField != null) {
                OutlinedButton(onClick = ::dismissInput, modifier = Modifier.weight(1f).height(64.dp)
                    .testTag("hide-badge-keyboard"), contentPadding = PaddingValues(0.dp)) {
                    Icon(painterResource(R.drawable.ic_checkin_keyboard_hide),
                        contentDescription = stringResource(R.string.hide_keyboard), modifier = Modifier.size(26.dp))
                }
                if (focusedField != 4) {
                    Button(onClick = ::nextField, modifier = Modifier.weight(1f).height(64.dp)
                        .testTag("next-badge-field"), contentPadding = PaddingValues(0.dp)) {
                        Icon(painterResource(R.drawable.ic_registration_arrow_forward),
                            contentDescription = stringResource(R.string.next_badge_field), modifier = Modifier.size(26.dp))
                    }
                }
            } else {
                OutlinedButton(onClick = requestCancel, enabled = !busy && pendingId == null,
                    modifier = Modifier.weight(1f).height(64.dp).testTag("close-badge-form"),
                    contentPadding = PaddingValues(0.dp)) {
                    Icon(painterResource(R.drawable.ic_registration_close),
                        contentDescription = stringResource(R.string.close), modifier = Modifier.size(26.dp))
                }
                Button(enabled = !busy && draft.isValid(), modifier = Modifier.weight(1f).height(64.dp)
                    .testTag("create-badge-request"), contentPadding = PaddingValues(0.dp), onClick = {
                    val id = pendingId ?: UUID.randomUUID().toString().also { pendingId = it }
                    scope.launch { onSubmit(id, draft) }
                }) {
                    Icon(painterResource(R.drawable.ic_registration_check),
                        contentDescription = stringResource(if (pendingId == null) R.string.create_badge_request
                            else R.string.retry_badge_request), modifier = Modifier.size(26.dp))
                }
            }
        }
    }
}
