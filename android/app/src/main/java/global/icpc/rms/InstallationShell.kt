package global.icpc.rms

import androidx.compose.foundation.clickable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@Composable
internal fun InstallationShell(
    foreground: Boolean,
    store: InstallationStore,
    localState: LocalStateRepository,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val storedIdentity = remember { runCatching { store.load() } }
    var identity by remember { mutableStateOf(storedIdentity.getOrNull()) }
    var status by remember { mutableStateOf<InstallationAccessStatus?>(null) }
    var serverUrl by remember { mutableStateOf("") }
    var displayName by remember { mutableStateOf("") }
    var contestCode by remember { mutableStateOf("") }
    var badgeCode by remember { mutableStateOf("") }
    var addingContest by rememberSaveable { mutableStateOf(false) }
    var addingBadges by rememberSaveable { mutableStateOf(false) }
    var activeContestId by remember { mutableStateOf(store.activeContestId()) }
    var selectedTab by rememberSaveable { mutableStateOf(if (identity == null) AppTab.Settings else AppTab.Registration) }
    var formOpen by remember { mutableStateOf(false) }
    var badgeFormOpen by remember { mutableStateOf(false) }
    var discardPrompt by remember { mutableStateOf(false) }
    var discardTarget by remember { mutableStateOf(AppTab.Settings) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    var message by remember { mutableStateOf("") }
    var accessRefreshFailed by remember { mutableStateOf(false) }
    var contestRefreshTick by remember { mutableIntStateOf(0) }
    var downloadPhase by remember(identity?.id, activeContestId) { mutableStateOf(ManualSyncPhase.Ready) }
    var uploadPhase by remember(identity?.id) { mutableStateOf(ManualSyncPhase.Ready) }
    val snackbarHost = remember { SnackbarHostState() }
    var serverReachable by remember { mutableStateOf<Boolean?>(null) }
    var accessServerReachable by remember { mutableStateOf<Boolean?>(null) }
    var receivingChanges by remember { mutableStateOf(false) }
    var overviewSnapshot by remember(identity?.id, activeContestId) { mutableStateOf<ContestSnapshot?>(null) }
    var admissionSnapshot by remember(identity?.id, activeContestId) { mutableStateOf<ContestSnapshot?>(null) }
    val allOperations by remember(identity?.id) { localState.operations(identity?.id.orEmpty()) }
        .collectAsState(initial = emptyList())

    LaunchedEffect(identity?.id, activeContestId, contestRefreshTick, allOperations) {
        val current = identity ?: return@LaunchedEffect
        val contestId = activeContestId ?: return@LaunchedEffect
        overviewSnapshot = runCatching { localState.cachedContest(current.id, contestId)?.snapshot }.getOrNull()
    }

    if (storedIdentity.isFailure) {
        Column(Modifier.fillMaxSize().padding(20.dp)) {
            Text(stringResource(R.string.installation_identity_unavailable), color = MaterialTheme.colorScheme.error)
        }
        return
    }

    LaunchedEffect(identity?.id) {
        val current = identity ?: return@LaunchedEffect
        if (status == null) {
            val cached = localState.cachedAccess(current.id)
            if (status == null) status = cached
        }
    }

    LaunchedEffect(identity?.id, foreground) {
        if (!foreground) return@LaunchedEffect
        val current = identity ?: return@LaunchedEffect
        accessServerReachable = null
        while (true) {
            try {
                val client = InstallationAccessClient(current.serverUrl, current.secret)
                withContext(Dispatchers.IO) { client.enroll(current) }
                val fresh = withContext(Dispatchers.IO) { client.status() }
                localState.saveAccess(current, fresh)
                status = fresh
                accessRefreshFailed = false
                accessServerReachable = true
                if (!formOpen && activeContestId !in fresh.contests.map { it.id }) {
                    activeContestId = fresh.contests.firstOrNull()?.id
                    activeContestId?.let(store::selectContest)
                }
            } catch (exception: CancellationException) { throw exception }
            catch (_: Exception) { accessRefreshFailed = true; accessServerReachable = false }
            delay(15_000)
        }
    }

    LaunchedEffect(formOpen, status) {
        val fresh = status ?: return@LaunchedEffect
        if (!fresh.canRegister(activeContestId)) formOpen = false
        if (fresh.badgeSheetId == null) badgeFormOpen = false
        if (!formOpen && activeContestId !in fresh.contests.map { it.id }) {
            activeContestId = fresh.contests.firstOrNull()?.id
            activeContestId?.let(store::selectContest)
        }
    }

    LaunchedEffect(identity?.id, activeContestId, foreground) {
        val current = identity ?: return@LaunchedEffect
        val contestId = activeContestId
        if (!foreground) return@LaunchedEffect
        serverReachable = null
        while (true) {
            try {
                if (localState.pollOperationStatuses(current)) contestRefreshTick++
            } catch (exception: CancellationException) { throw exception }
            catch (_: Exception) { /* Keep queued receipts for the next poll. */ }
            if (contestId == null) {
                delay(5_000)
                continue
            }
            try {
                receivingChanges = true
                if (localState.pollContestChanges(current, contestId)) contestRefreshTick++
                serverReachable = true
            } catch (exception: CancellationException) { throw exception }
            catch (_: Exception) { serverReachable = false }
            finally { receivingChanges = false }
            delay(5_000)
        }
    }

    fun refreshRoles() {
        val current = identity ?: return
        scope.launch {
            busy = true; error = ""; message = ""
            try {
                status = withContext(Dispatchers.IO) { InstallationAccessClient(current.serverUrl, current.secret).status() }
                status?.let { localState.saveAccess(current, it) }
                message = context.getString(R.string.roles_updated)
            } catch (exception: Exception) { error = exception.message ?: context.getString(R.string.access_connection_failed) }
            finally { busy = false }
        }
    }

    if (discardPrompt) {
        AlertDialog(
            onDismissRequest = { discardPrompt = false },
            title = { Text(stringResource(R.string.discard_unsaved_form_title)) },
            text = { Text(stringResource(R.string.switch_discards_unsaved_form)) },
            confirmButton = { TextButton(onClick = {
                discardPrompt = false; formOpen = false; badgeFormOpen = false
                selectedTab = discardTarget
            }) { Text(stringResource(R.string.discard_draft)) } },
            dismissButton = { TextButton(onClick = { discardPrompt = false }) { Text(stringResource(R.string.keep_editing)) } },
        )
    }

    val contest = status?.takeUnless { it.revoked }?.contests?.firstOrNull { it.id == activeContestId }
    val showAdmission = contest?.canAdmit == true && overviewSnapshot?.hallAdmissionEnabled == true
    LaunchedEffect(selectedTab, contest, showAdmission, contestRefreshTick, allOperations) {
        if (selectedTab != AppTab.Admission || contest == null) return@LaunchedEffect
        if (!contest.canAdmit || overviewSnapshot?.hallAdmissionEnabled == false) {
            selectedTab = AppTab.Teams
        } else if (showAdmission) {
            admissionSnapshot = localState.cachedServerContest(identity!!.id, contest.id)
        }
    }

    val uploadAvailable = identity?.let { current -> allOperations.any { operation ->
        status?.canRetry(operation) == true && operation.installationId == current.id && operation.serverUrl == current.serverUrl &&
            (operation.state in setOf("pending", "sending") ||
                (operation.state == "paused" && operation.reason == "permission_denied") ||
                (operation.state == "rejected" && operation.reason == "http_404" &&
                    operation.targetKind == "team" && operation.path.endsWith("/operations")))
    } } ?: false
    val startDownload: () -> Unit = {
        val current = identity
        val contestId = activeContestId
        if (current != null && contestId != null && downloadPhase == ManualSyncPhase.Ready) {
            downloadPhase = ManualSyncPhase.Pending
            scope.launch {
                try {
                    localState.downloadContest(current, contestId)
                    if (activeContestId == contestId) contestRefreshTick++
                    downloadPhase = ManualSyncPhase.Success
                } catch (cancelled: CancellationException) { throw cancelled }
                catch (exception: Exception) {
                    downloadPhase = ManualSyncPhase.Error
                    scope.launch { snackbarHost.showSnackbar(context.getString(R.string.download_failed,
                        exception.message ?: context.getString(R.string.access_connection_failed))) }
                }
                delay(7_000)
                downloadPhase = ManualSyncPhase.Ready
            }
        }
    }
    val startUpload: () -> Unit = {
        val current = identity
        if (current != null && uploadAvailable && uploadPhase == ManualSyncPhase.Ready) {
            uploadPhase = ManualSyncPhase.Pending
            scope.launch {
                try {
                    when (localState.retry(current)) {
                        ManualUploadResult.Received -> uploadPhase = ManualSyncPhase.Success
                        ManualUploadResult.NothingToSend -> uploadPhase = ManualSyncPhase.Ready
                        ManualUploadResult.Incomplete -> {
                            uploadPhase = ManualSyncPhase.Error
                            scope.launch { snackbarHost.showSnackbar(context.getString(R.string.upload_incomplete)) }
                        }
                    }
                } catch (cancelled: CancellationException) { throw cancelled }
                catch (exception: Exception) {
                    uploadPhase = ManualSyncPhase.Error
                    scope.launch { snackbarHost.showSnackbar(context.getString(R.string.upload_failed,
                        exception.message ?: context.getString(R.string.access_connection_failed))) }
                }
                if (uploadPhase != ManualSyncPhase.Ready) {
                    delay(7_000)
                    uploadPhase = ManualSyncPhase.Ready
                }
            }
        }
    }

    val openSync: () -> Unit = {
        if (selectedTab != AppTab.Synchronization) {
            if (formOpen || badgeFormOpen) { discardTarget = AppTab.Synchronization; discardPrompt = true }
            else selectedTab = AppTab.Synchronization
        }
    }
    val overview: @Composable () -> Unit = {
        contest?.let {
            ContestOverview(overviewSnapshot, allOperations, it.id)
        }
    }
    val headerSync = if (identity == null) null else if (contest != null && selectedTab in setOf(
            AppTab.Registration, AppTab.Admission, AppTab.Teams, AppTab.Synchronization)) {
        val upload = allOperations.teamUploadActivity(contest.id)
        HeaderSyncState(serverReachable, receivingChanges || downloadPhase == ManualSyncPhase.Pending,
            upload.sending || uploadPhase == ManualSyncPhase.Pending, upload.waiting)
    } else HeaderSyncState(
        if (activeContestId == null) accessServerReachable else serverReachable,
        receiving = false, sending = false, waitingToSend = 0, showTransfers = false)

    Column(Modifier.fillMaxSize()) {
        AppTopBar(selectedTab, headerSync, openSync)
        Box(Modifier.weight(1f)) {
            if (selectedTab == AppTab.Settings) {
                Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())
                    .padding(horizontal = 20.dp, vertical = 10.dp),
                    verticalArrangement = Arrangement.spacedBy(16.dp)) {
                    if (error.isNotBlank()) SettingsNotice(error, true)
                    if (message.isNotBlank()) SettingsNotice(message, false)
                    if (identity == null) {
                        Text(stringResource(R.string.settings_setup_title), style = MaterialTheme.typography.titleLarge)
                        SettingsCard {
                            OutlinedTextField(displayName, { displayName = it },
                                label = { Text(stringResource(R.string.your_name)) },
                                singleLine = true, modifier = Modifier.fillMaxWidth())
                            OutlinedTextField(serverUrl, { serverUrl = it },
                                label = { Text(stringResource(R.string.backend_address)) },
                                singleLine = true, modifier = Modifier.fillMaxWidth())
                            Button(enabled = !busy && displayName.isNotBlank() && serverUrl.isNotBlank(),
                                modifier = Modifier.fillMaxWidth(), onClick = {
                                    scope.launch {
                                        busy = true; error = ""; message = ""
                                        try {
                                            val normalized = normalizeServerUrl(serverUrl)
                                            val acknowledged = withContext(Dispatchers.IO) { InstallationAccessClient(normalized).hello() }
                                            require(acknowledged) { context.getString(R.string.server_not_recognized) }
                                            val saved = store.create(displayName, normalized)
                                            identity = saved
                                            withContext(Dispatchers.IO) { InstallationAccessClient(saved.serverUrl, saved.secret).enroll(saved) }
                                            message = context.getString(R.string.server_connected)
                                        } catch (exception: Exception) { error = exception.message ?: context.getString(R.string.access_connection_failed) }
                                        finally { busy = false }
                                    }
                                }) { Text(stringResource(R.string.connect_server)) }
                        }
                    } else {
                        val current = identity!!
                        if (status?.revoked == true) Text(stringResource(R.string.installation_revoked), color = MaterialTheme.colorScheme.error)
                        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            Text(stringResource(R.string.settings_installation), style = MaterialTheme.typography.titleLarge)
                            SettingsCard {
                                SettingsInfoRow(stringResource(R.string.settings_you),
                                    status?.publicCode?.let { "${current.displayName}#$it" } ?: current.displayName)
                                SettingsInfoRow(stringResource(R.string.settings_backend), current.serverUrl)
                                if (accessRefreshFailed) Text(stringResource(R.string.settings_offline_access),
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.error)
                                OutlinedButton(onClick = ::refreshRoles, enabled = !busy,
                                    modifier = Modifier.fillMaxWidth()) { Text(stringResource(R.string.update_roles)) }
                            }
                        }
                        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                Text(stringResource(R.string.contest_access), modifier = Modifier.weight(1f),
                                    style = MaterialTheme.typography.titleLarge)
                                IconButton(onClick = { addingContest = !addingContest }) {
                                    Icon(painterResource(if (addingContest) R.drawable.ic_registration_close else R.drawable.ic_badge_add),
                                        contentDescription = stringResource(if (addingContest) R.string.settings_close_add else R.string.settings_add_contest))
                                }
                            }
                            if (status == null) Text(stringResource(R.string.settings_access_unavailable),
                                color = MaterialTheme.colorScheme.onSurfaceVariant)
                            if (status?.contests?.isEmpty() == true) Text(stringResource(R.string.settings_no_contests),
                                color = MaterialTheme.colorScheme.onSurfaceVariant)
                            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                status?.contests.orEmpty().forEach { contest ->
                                    SettingsContestRow(contest.name, activeContestId == contest.id) {
                                        store.selectContest(contest.id)
                                        activeContestId = contest.id
                                        selectedTab = AppTab.Registration
                                    }
                                }
                                status?.contestRequests.orEmpty().distinctBy { it.name }
                                    .filter { (it.state == "pending" || it.state == "rejected") &&
                                        status?.contests.orEmpty().none { contest -> contest.name == it.name } }
                                    .forEach { request -> SettingsAccessRequest(request.name, request.state) }
                            }
                            if (addingContest) SettingsCard {
                                OutlinedTextField(contestCode, { contestCode = it },
                                    label = { Text(stringResource(R.string.contest_invitation_code)) },
                                    singleLine = true, modifier = Modifier.fillMaxWidth())
                                Button(enabled = !busy && contestCode.isNotBlank(), modifier = Modifier.fillMaxWidth(), onClick = {
                                    scope.launch {
                                        busy = true; error = ""; message = ""
                                        try {
                                            withContext(Dispatchers.IO) { InstallationAccessClient(current.serverUrl, current.secret).requestContest(contestCode.trim()) }
                                            contestCode = ""; message = context.getString(R.string.access_request_pending)
                                            status = withContext(Dispatchers.IO) { InstallationAccessClient(current.serverUrl, current.secret).status() }
                                            status?.let { localState.saveAccess(current, it) }
                                            addingContest = false
                                        } catch (exception: Exception) { error = exception.message ?: context.getString(R.string.access_request_failed) }
                                        finally { busy = false }
                                    }
                                }) { Text(stringResource(R.string.request_contest_access)) }
                            }
                        }
                        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            Text(stringResource(R.string.badge_access), style = MaterialTheme.typography.titleLarge)
                            SettingsCard {
                                SettingsInfoRow(stringResource(R.string.settings_access_level), stringResource(when (status?.badgeRole) {
                                    "printer" -> R.string.settings_badge_printer
                                    "registrar", "requester" -> R.string.settings_badge_registrar
                                    else -> if (status == null) R.string.settings_access_unavailable else R.string.settings_badge_no_access
                                }))
                                if (status != null && status?.badgeRole == null) {
                                    status?.badgeRequests.orEmpty().firstOrNull()
                                        ?.takeIf { it.state == "pending" || it.state == "rejected" }
                                        ?.let { SettingsAccessRequest(stringResource(R.string.badge_access), it.state) }
                                    if (status?.badgeRequests?.firstOrNull()?.state != "pending") {
                                        if (!addingBadges) OutlinedButton(onClick = { addingBadges = true },
                                            modifier = Modifier.fillMaxWidth()) {
                                            Text(stringResource(R.string.request_badge_access))
                                        }
                                        if (addingBadges) {
                                            OutlinedTextField(badgeCode, { badgeCode = it },
                                                label = { Text(stringResource(R.string.badge_invitation_code)) },
                                                singleLine = true, modifier = Modifier.fillMaxWidth())
                                            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                                OutlinedButton(onClick = { addingBadges = false }, modifier = Modifier.weight(1f)) {
                                                    Text(stringResource(R.string.settings_close_add))
                                                }
                                                Button(enabled = !busy && badgeCode.isNotBlank(), modifier = Modifier.weight(1f), onClick = {
                                                    scope.launch {
                                                        busy = true; error = ""; message = ""
                                                        try {
                                                            withContext(Dispatchers.IO) { InstallationAccessClient(current.serverUrl, current.secret).requestBadges(badgeCode.trim()) }
                                                            badgeCode = ""; message = context.getString(R.string.access_request_pending)
                                                            status = withContext(Dispatchers.IO) { InstallationAccessClient(current.serverUrl, current.secret).status() }
                                                            status?.let { localState.saveAccess(current, it) }
                                                            addingBadges = false
                                                        } catch (exception: Exception) { error = exception.message ?: context.getString(R.string.access_request_failed) }
                                                        finally { busy = false }
                                                    }
                                                }) { Text(stringResource(R.string.settings_send_request)) }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            } else if (selectedTab == AppTab.Badges) {
                val current = identity
                Column(Modifier.fillMaxSize()) {
                    val sheetId = status?.badgeSheetId
                    if (sheetId == null || current == null) {
                        AppEmptyState(
                            title = stringResource(R.string.badges_access_title),
                            body = stringResource(R.string.badges_access_help),
                            action = stringResource(R.string.settings_title),
                            onAction = { selectedTab = AppTab.Settings },
                        )
                    } else {
                        key(sheetId) {
                            BadgeScreen(
                                client = remember(sheetId) { BadgeApiClient(current.serverUrl, current.secret, sheetId) },
                                sheetId = sheetId,
                                displayOffsetMinutes = displayOffset(status?.displayOffsetMinutes),
                                isPrinter = status?.badgeRole == "printer",
                                onFormStateChange = { badgeFormOpen = it },
                                loadCategories = { localState.badgeCategories(current, sheetId, BadgeApiClient(current.serverUrl, current.secret, sheetId)) },
                                loadRequests = { localState.badgeRequests(current, sheetId, BadgeApiClient(current.serverUrl, current.secret, sheetId), false) },
                                loadAllRequests = { localState.badgeRequests(current, sheetId, BadgeApiClient(current.serverUrl, current.secret, sheetId), true) },
                                createRequest = { id, draft -> localState.createBadge(current, sheetId, BadgeApiClient(current.serverUrl, current.secret, sheetId), id, draft) },
                                sendAction = { requestId, actionId, action, version -> localState.badgeAction(current, sheetId, requestId, actionId, action, version) },
                            )
                        }
                    }
                }
            } else if (selectedTab == AppTab.Synchronization && identity != null && contest != null) {
                LocalSyncScreen(identity!!, contest.id, contest.name, contestRefreshTick, localState,
                    displayOffset(status?.displayOffsetMinutes), overview,
                    downloadPhase, uploadPhase, uploadAvailable, startDownload, startUpload, canRegister = contest.canRegister) { formOpen = it }
            } else if (contest == null) {
                AppEmptyState(
                    title = stringResource(R.string.no_contest_title),
                    body = stringResource(R.string.choose_contest_in_settings),
                    action = stringResource(R.string.settings_title),
                    onAction = { selectedTab = AppTab.Settings },
                )
            } else if (selectedTab == AppTab.Admission) {
                val current = identity!!
                val directory = admissionSnapshot
                if (showAdmission && directory != null) key(contest.id) {
                    AdmissionScreen(current, contest, directory, allOperations,
                        displayOffset(status?.displayOffsetMinutes),
                        offline = serverReachable == false || (serverReachable == null && accessServerReachable == false),
                        send = { card, command, offline ->
                            val result = localState.admit(current, card, command, offline)
                            if (result.state == "rejected") scope.launch {
                                try { localState.downloadContest(current, contest.id) }
                                catch (cancelled: CancellationException) { throw cancelled }
                                catch (_: Exception) { /* Retain the last known restriction until sync. */ }
                                if (activeContestId == contest.id) contestRefreshTick++
                            }
                            result
                        })
                } else Text(stringResource(R.string.loading_teams))
            } else if (selectedTab == AppTab.Teams) {
                val current = identity!!
                key(contest.id) {
                    TeamsScreen(
                        config = DevContestConfig(current.serverUrl, contest.id, contest.name, current.secret, true, devRoute = false),
                        canRegister = contest.canRegister,
                        displayOffsetMinutes = displayOffset(status?.displayOffsetMinutes),
                        refreshTick = contestRefreshTick,
                        recentOperations = allOperations,
                        overview = overview,
                        downloadPhase = downloadPhase,
                        onDownload = startDownload,
                        cachedSnapshot = { contestId -> localState.cachedContest(current.id, contestId) },
                        loadSnapshot = { config -> localState.contest(config, current.id) },
                        confirmRegistration = { config, team, operationId, draft -> localState.confirmRegistration(config, team, operationId, current.id, draft, false) },
                        editRegistration = { config, team, operationId, draft -> localState.confirmRegistration(config, team, operationId, current.id, draft, true) },
                        updateMaterials = { config, team, operationId, keys -> localState.updateMaterials(config, team, operationId, current.id, keys) },
                        editComment = { config, team, operationId, comment -> localState.editComment(config, team, operationId, current.id, comment) },
                        onFormStateChange = { formOpen = it },
                    )
                }
            } else {
                val current = identity!!
                key(contest.id) {
                    TeamSearchScreen(
                        config = DevContestConfig(current.serverUrl, contest.id, contest.name, current.secret, true, devRoute = false),
                        canRegister = contest.canRegister,
                        displayOffsetMinutes = displayOffset(status?.displayOffsetMinutes),
                        initialSnapshot = overviewSnapshot,
                        refreshTick = contestRefreshTick,
                        overview = overview,
                        downloadPhase = downloadPhase,
                        onDownload = startDownload,
                        cachedSnapshot = { contestId -> localState.cachedContest(current.id, contestId) },
                        loadSnapshot = { config -> localState.contest(config, current.id) },
                        confirmRegistration = { config, team, operationId, draft -> localState.confirmRegistration(config, team, operationId, current.id, draft, false) },
                        editRegistration = { config, team, operationId, draft -> localState.confirmRegistration(config, team, operationId, current.id, draft, true) },
                        updateMaterials = { config, team, operationId, keys -> localState.updateMaterials(config, team, operationId, current.id, keys) },
                        editComment = { config, team, operationId, comment -> localState.editComment(config, team, operationId, current.id, comment) },
                        onFormStateChange = { formOpen = it },
                    )
                }
            }
            SnackbarHost(snackbarHost, Modifier.align(Alignment.BottomCenter))
        }
        val inputScreen = selectedTab == AppTab.Registration || selectedTab == AppTab.Admission || (selectedTab == AppTab.Teams && !formOpen) ||
            (selectedTab == AppTab.Badges && badgeFormOpen) || selectedTab == AppTab.Settings
        val keyboardOpen = WindowInsets.ime.getBottom(LocalDensity.current) > 0
        if (!inputScreen || !keyboardOpen) {
            AppBottomNavigation(selectedTab, showAdmission) { tab ->
                if (tab != selectedTab) {
                    if (formOpen || badgeFormOpen) {
                        discardTarget = tab
                        discardPrompt = true
                    } else {
                        selectedTab = tab
                    }
                }
            }
        }
    }
}

@Composable
private fun SettingsCard(content: @Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit) {
    Surface(Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.surfaceVariant) {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp), content = content)
    }
}

@Composable
private fun SettingsInfoRow(label: String, value: String) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.Top) {
        Text(label, Modifier.width(104.dp), style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(value, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
    }
}

@Composable
private fun SettingsContestRow(name: String, active: Boolean, onSelect: () -> Unit) {
    Surface(Modifier.fillMaxWidth().clickable(onClick = onSelect), shape = RoundedCornerShape(16.dp),
        color = if (active) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceVariant) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically) {
            RadioButton(selected = active, onClick = null)
            Column(Modifier.weight(1f).padding(start = 8.dp)) {
                Text(name, style = MaterialTheme.typography.titleMedium,
                    maxLines = 2, overflow = TextOverflow.Ellipsis)
                if (active) Text(stringResource(R.string.settings_active),
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.primary)
            }
        }
    }
}

@Composable
private fun SettingsAccessRequest(name: String, state: String) {
    val stateLabel = stringResource(when (state) {
        "pending" -> R.string.settings_request_pending
        "rejected" -> R.string.settings_request_rejected
        else -> R.string.settings_request_unknown
    })
    Surface(Modifier.fillMaxWidth(), shape = RoundedCornerShape(12.dp),
        color = MaterialTheme.colorScheme.surfaceVariant) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically) {
            Text(name, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium,
                maxLines = 2, overflow = TextOverflow.Ellipsis)
            Text(stateLabel, style = MaterialTheme.typography.labelLarge,
                color = if (state == "rejected") MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
private fun SettingsNotice(message: String, error: Boolean) {
    Surface(Modifier.fillMaxWidth(), shape = RoundedCornerShape(12.dp),
        color = if (error) MaterialTheme.colorScheme.errorContainer else MaterialTheme.colorScheme.primaryContainer) {
        Text(message, Modifier.padding(12.dp), style = MaterialTheme.typography.bodyMedium,
            color = if (error) MaterialTheme.colorScheme.onErrorContainer else MaterialTheme.colorScheme.onPrimaryContainer)
    }
}

@Composable
private fun AppEmptyState(title: String, body: String, action: String? = null, onAction: () -> Unit = {}) {
    Column(
        modifier = Modifier.fillMaxSize().padding(24.dp),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(title, style = MaterialTheme.typography.headlineSmall, textAlign = TextAlign.Center)
        Spacer(Modifier.height(8.dp))
        Text(body, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
        if (action != null) {
            Spacer(Modifier.height(20.dp))
            Button(onClick = onAction) { Text(action) }
        }
    }
}
