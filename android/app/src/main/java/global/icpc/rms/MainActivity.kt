package global.icpc.rms

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.background
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.key
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.Alignment
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.util.UUID

class MainActivity : ComponentActivity() {
    private var appForeground by mutableStateOf(false)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        configureAppWindow()
        val store = InstallationStore(this)
        val localState = LocalStateRepository(this, store)
        setContent(content = {
            CheckInTheme {
                InstallationShell(
                    foreground = appForeground,
                    store = store,
                    localState = localState,
                )
            }
        })
    }

    override fun onStart() {
        super.onStart()
        appForeground = true
    }

    override fun onStop() {
        appForeground = false
        super.onStop()
    }
}

internal data class DevContestConfig(
    val backendUrl: String,
    val contestId: String,
    val contestName: String,
    val token: String,
    val enabled: Boolean,
    val devRoute: Boolean = true,
) {
    val configured: Boolean get() = enabled && backendUrl.isNotBlank() && contestId.isNotBlank() && token.isNotBlank()
}

@Composable
internal fun TeamSearchScreen(
    config: DevContestConfig,
    loadSnapshot: suspend (DevContestConfig) -> ContestSnapshot,
    confirmRegistration: suspend (DevContestConfig, Team, String, RegistrationDraft) -> ConfirmationResult,
    editRegistration: suspend (DevContestConfig, Team, String, RegistrationDraft) -> ConfirmationResult = { _, _, _, _ -> error("Edit callback is not configured") },
    updateMaterials: suspend (DevContestConfig, Team, String, Set<String>) -> ConfirmationResult = { _, _, _, _ -> error("Materials callback is not configured") },
    editComment: suspend (DevContestConfig, Team, String, String) -> ConfirmationResult = { _, _, _, _ -> error("Comment callback is not configured") },
    canRegister: Boolean = true,
    displayOffsetMinutes: Int = INITIAL_DISPLAY_OFFSET_MINUTES,
    sheetsPollIntervalMillis: Long = 2_000L,
    onFormStateChange: (Boolean) -> Unit = {},
    initialTeamNumber: String? = null,
    directoryMode: Boolean = false,
    onBackToTeams: () -> Unit = {},
    initialSnapshot: ContestSnapshot? = null,
    refreshTick: Int = 0,
    overview: @Composable () -> Unit = {},
    downloadPhase: ManualSyncPhase = ManualSyncPhase.Ready,
    onDownload: () -> Unit = {},
    cachedSnapshot: (suspend (String) -> LocalContestView?)? = null,
) {
    val context = LocalContext.current
    val focusManager = LocalFocusManager.current
    val keyboardController = LocalSoftwareKeyboardController.current
    val numberFocusRequester = remember { FocusRequester() }
    var selected by rememberSaveable(config.contestId) { mutableStateOf(config.configured && !config.devRoute) }
    var reload by remember { mutableIntStateOf(0) }
    var appliedRefreshTick by remember(config.contestId) { mutableIntStateOf(refreshTick) }
    var snapshot by remember { mutableStateOf(initialSnapshot) }
    var loading by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var number by rememberSaveable(config.contestId, initialTeamNumber) { mutableStateOf(initialTeamNumber.orEmpty()) }
    var searchedNumber by rememberSaveable(config.contestId, initialTeamNumber) { mutableStateOf(initialTeamNumber) }
    var registrationTeamId by remember(canRegister) { mutableStateOf<String?>(null) }
    var registrationEditing by remember(canRegister) { mutableStateOf(false) }
    var lateMaterialsTeamId by remember(canRegister) { mutableStateOf<String?>(null) }
    var shortCommentTeamId by remember(canRegister) { mutableStateOf<String?>(null) }
    var registrationMessage by rememberSaveable { mutableStateOf<String?>(null) }
    val snapshotLoadMutex = remember { Mutex() }
    val keyboardVisible = !directoryMode && WindowInsets.ime.getBottom(LocalDensity.current) > 0

    fun dismissInput() {
        keyboardController?.hide()
        focusManager.clearFocus()
    }

    fun clearSelection() {
        dismissInput()
        registrationMessage = null
        number = ""
        searchedNumber = null
        if (directoryMode) onBackToTeams()
    }

    LaunchedEffect(keyboardVisible) {
        if (!directoryMode && !keyboardVisible) focusManager.clearFocus()
    }

    LaunchedEffect(registrationTeamId, lateMaterialsTeamId, shortCommentTeamId) {
        onFormStateChange(registrationTeamId != null || lateMaterialsTeamId != null || shortCommentTeamId != null)
    }

    LaunchedEffect(selected, reload, refreshTick, canRegister) {
        if (!selected || !config.configured) return@LaunchedEffect
        val cacheOnly = refreshTick != appliedRefreshTick
        appliedRefreshTick = refreshTick
        loading = true
        error = null
        try {
            snapshot = snapshotLoadMutex.withLock {
                if (!canRegister && !cacheOnly) cachedSnapshot?.invoke(config.contestId)?.let { snapshot = it.snapshot }
                if (cacheOnly) cachedSnapshot?.invoke(config.contestId)?.snapshot ?: loadSnapshot(config)
                else loadSnapshot(config)
            }
        } catch (exception: CancellationException) {
            throw exception
        } catch (exception: Exception) {
            error = exception.message ?: context.getString(R.string.snapshot_loading_failed)
        } finally {
            loading = false
        }
    }

    val visibleTeam = searchedNumber?.let { snapshot?.findByNumber(it) }
    LaunchedEffect(selected, searchedNumber, visibleTeam?.registrationId, visibleTeam?.sheetsState, visibleTeam?.localOperationId) {
        if (!selected || !config.configured || (visibleTeam?.needsSheetsRefresh() != true && visibleTeam?.localOperationId == null)) {
            return@LaunchedEffect
        }
        while (true) {
            delay(sheetsPollIntervalMillis)
            try {
                val refreshed = snapshotLoadMutex.withLock { loadSnapshot(config) }
                snapshot = refreshed
                error = null
                val current = searchedNumber?.let { refreshed.findByNumber(it) }
                if (current?.needsSheetsRefresh() != true && current?.localOperationId == null) break
            } catch (exception: CancellationException) {
                throw exception
            } catch (exception: Exception) {
                error = exception.message ?: context.getString(R.string.snapshot_loading_failed)
            }
        }
    }

    val registrationTeam = registrationTeamId?.let { id -> snapshot?.teams?.firstOrNull { it.id == id } }
    val lateMaterialsTeam = lateMaterialsTeamId?.let { id -> snapshot?.teams?.firstOrNull { it.id == id } }
    val shortCommentTeam = shortCommentTeamId?.let { id -> snapshot?.teams?.firstOrNull { it.id == id } }
    LaunchedEffect(registrationTeam?.registrationBan, lateMaterialsTeam?.registrationBan, shortCommentTeam?.registrationBan) {
        if (registrationTeam?.registrationBan != null) registrationTeamId = null
        if (lateMaterialsTeam?.registrationBan != null) lateMaterialsTeamId = null
        if (shortCommentTeam?.registrationBan != null) shortCommentTeamId = null
    }
    androidx.activity.compose.BackHandler(
        enabled = (directoryMode || keyboardVisible || searchedNumber != null) &&
            registrationTeam == null && lateMaterialsTeam == null && shortCommentTeam == null,
        onBack = {
            if (keyboardVisible) dismissInput()
            else if (directoryMode) onBackToTeams()
            else clearSelection()
        },
    )
    if (registrationTeam != null) {
        RegistrationFlow(
            team = registrationTeam,
            checkInInputMode = !directoryMode,
            materialTypes = snapshot?.materialTypes.orEmpty(),
            automaticBadgesConfigured = snapshot?.automaticBadgesConfigured == true,
            editing = registrationEditing,
            confirmRegistration = { team, operationId, draft ->
                confirmRegistration(config, team, operationId, draft)
            },
            saveChanges = { team, operationId, draft ->
                editRegistration(config, team, operationId, draft)
            },
            onExit = { registrationTeamId = null },
            onFinished = { message ->
                registrationMessage = message
                registrationTeamId = null
                registrationEditing = false
                searchedNumber = null
                number = ""
                reload++
                if (directoryMode) { onFormStateChange(false); onBackToTeams() }
            },
        )
        return
    }
    if (lateMaterialsTeam != null) {
        LateMaterialsFlow(
            team = lateMaterialsTeam,
            materialTypes = snapshot?.materialTypes.orEmpty(),
            updateMaterials = { team, operationId, keys -> updateMaterials(config, team, operationId, keys) },
            onExit = { lateMaterialsTeamId = null },
            onFinished = { message ->
                registrationMessage = message
                lateMaterialsTeamId = null
                searchedNumber = null
                number = ""
                reload++
                if (directoryMode) { onFormStateChange(false); onBackToTeams() }
            },
        )
        return
    }
    if (shortCommentTeam != null) {
        ShortCommentFlow(
            team = shortCommentTeam,
            checkInInputMode = !directoryMode,
            saveComment = { team, operationId, comment -> editComment(config, team, operationId, comment) },
            onExit = { shortCommentTeamId = null },
            onFinished = { message ->
                registrationMessage = message
                shortCommentTeamId = null
                searchedNumber = null
                number = ""
                reload++
                if (directoryMode) { onFormStateChange(false); onBackToTeams() }
            },
        )
        return
    }

    Column(modifier = Modifier.fillMaxSize()
        .dismissCheckInInputOnBlankTap(!directoryMode, ::dismissInput)) {
      Column(modifier = Modifier.weight(1f).verticalScroll(rememberScrollState())) {
        if (!directoryMode) overview()
        if (!directoryMode && selected) ContestTitle(config.contestName, downloadPhase, onDownload,
            topPadding = 0.dp)
        Column(Modifier.fillMaxWidth().padding(start = 20.dp, end = 20.dp, top = 4.dp, bottom = 20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (config.devRoute) Text(stringResource(R.string.app_name), style = MaterialTheme.typography.headlineSmall)
            if (!selected) {
                Text(stringResource(R.string.select_test_contest))
                if (config.configured) {
                    Button(onClick = { selected = true }) {
                        Text(config.contestName.ifBlank { stringResource(R.string.test_contest) })
                    }
                } else {
                    Text(stringResource(R.string.dev_snapshot_unconfigured))
                }
            } else {
                if (config.devRoute && snapshot != null) {
                    val counts = snapshot!!.counts()
                    Text(stringResource(R.string.team_counts, counts.total, counts.registered, counts.remaining), style = MaterialTheme.typography.bodyMedium)
                }
                if (error != null) Text(stringResource(R.string.sync_error, error!!), color = MaterialTheme.colorScheme.error)
                if (!directoryMode) {
                    TeamNumberInput(
                        value = number,
                        onValueChange = {
                            if (it != number) {
                                number = it
                                searchedNumber = it.takeIf { value -> value.length == 3 }
                                if (it.length == 3) {
                                    dismissInput()
                                }
                            }
                        },
                        focusRequester = numberFocusRequester,
                    )
                }
                if (registrationMessage != null) Text(registrationMessage!!, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.primary)
                if (searchedNumber != null && snapshot == null && loading) {
                    Text(stringResource(R.string.loading_teams), style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                if (searchedNumber != null && snapshot != null) {
                    val team = snapshot!!.findByNumber(searchedNumber!!)
                    if (team == null) {
                        Text(stringResource(R.string.team_not_found, searchedNumber!!))
                    } else {
                        if (team.isLocallyRegistered()) {
                            RegisteredTeamNotice(team.registrationId == null)
                        }
                        Text(stringResource(R.string.team_title, team.number, team.name), style = MaterialTheme.typography.titleLarge)
                        Text(team.univ, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        if (team.organizerComment.isNotBlank()) {
                            Text(stringResource(R.string.organizer_comment, team.organizerComment))
                        }
                        if (team.localOperationId != null) {
                            Text(
                                stringResource(if (team.localOperationState == "accepted") R.string.accepted_waiting_snapshot else R.string.saved_on_device),
                                color = MaterialTheme.colorScheme.primary,
                            )
                        }
                        if (team.isLocallyRegistered()) {
                            RegisteredTeamSummary(team)
                        } else {
                            team.slots.forEachIndexed { index, slot ->
                                Text(stringResource(R.string.contestant_slot, index + 1, slot ?: stringResource(R.string.empty_value)))
                            }
                        }
                        if (!config.devRoute) TeamStateCard(team, snapshot!!.hallAdmissionEnabled, displayOffsetMinutes) { conflictId ->
                            RegistrationConflictClient(config.backendUrl, config.token).load(config.contestId, conflictId)
                        }
                    }
                }
                if (config.devRoute) {
                    OutlinedButton(onClick = {
                        selected = false
                        searchedNumber = null
                    }) { Text(stringResource(R.string.change_contest)) }
                }
            }
        }
      }
      if (selected) {
          Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp),
              verticalArrangement = Arrangement.spacedBy(8.dp)) {
              if (keyboardVisible) {
                  CheckInInputActions(singleButton = true, dismiss = ::dismissInput)
              } else when {
                  visibleTeam?.isLocallyRegistered() == true -> {
                      val team = visibleTeam
                      Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                          TeamActionIconButton(R.drawable.ic_checkin_arrow_back, R.string.cancel,
                              Modifier.weight(1f).testTag("clear-team-result"), onClick = ::clearSelection)
                          TeamActionIconButton(R.drawable.ic_checkin_edit_document, R.string.edit_materials,
                              Modifier.weight(1f).testTag("edit-team-materials"),
                              filled = true, enabled = canRegister && team.localOperationState != "paused", onClick = {
                                  registrationMessage = null
                                  lateMaterialsTeamId = team.id
                              })
                          TeamActionIconButton(R.drawable.ic_checkin_edit_note, R.string.edit_comment,
                              Modifier.weight(1f).testTag("edit-team-comment"),
                              filled = true, enabled = canRegister && team.localOperationState != "paused", onClick = {
                                  registrationMessage = null
                                  shortCommentTeamId = team.id
                              })
                          TeamActionIconButton(R.drawable.ic_checkin_edit, R.string.full_edit,
                              Modifier.weight(1f).testTag("edit-team-full"),
                              filled = true, enabled = canRegister && team.localOperationState != "paused", onClick = {
                                  registrationMessage = null
                                  registrationEditing = true
                                  registrationTeamId = team.id
                              })
                      }
                  }
                  searchedNumber != null -> {
                      Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                          TeamActionIconButton(R.drawable.ic_checkin_arrow_back, R.string.cancel,
                              Modifier.weight(1f).testTag("clear-team-result"), onClick = ::clearSelection)
                          if (visibleTeam != null) {
                              TeamActionIconButton(R.drawable.ic_checkin_group_add, R.string.begin_registration,
                                  Modifier.weight(1f).testTag("begin-team-registration"),
                                  filled = true, enabled = canRegister && visibleTeam.registrationBan == null &&
                                      visibleTeam.localOperationId == null, onClick = {
                                  registrationMessage = null
                                  registrationEditing = false
                                  registrationTeamId = visibleTeam.id
                              })
                          }
                      }
                  }
                  !directoryMode -> {
                      TeamActionIconButton(R.drawable.ic_checkin_keyboard, R.string.enter_manually,
                          Modifier.fillMaxWidth().testTag("enter-team-number"), filled = true, onClick = {
                          numberFocusRequester.requestFocus()
                          keyboardController?.show()
                      })
                  }
              }
          }
      }
    }
}

private val checkInActionHeight = 64.dp

@Composable
private fun TeamActionIconButton(icon: Int, label: Int, modifier: Modifier = Modifier,
    filled: Boolean = false, enabled: Boolean = true, onClick: () -> Unit) {
    val content: @Composable () -> Unit = {
        Icon(painterResource(icon), contentDescription = stringResource(label), modifier = Modifier.size(26.dp))
    }
    if (filled) {
        Button(onClick = onClick, enabled = enabled, modifier = modifier.height(checkInActionHeight),
            contentPadding = PaddingValues(0.dp)) { content() }
    } else {
        OutlinedButton(onClick = onClick, enabled = enabled, modifier = modifier.height(checkInActionHeight),
            contentPadding = PaddingValues(0.dp)) { content() }
    }
}

@Composable
private fun RegisteredTeamNotice(savedLocally: Boolean) {
    Row(
        modifier = Modifier.fillMaxWidth()
            .background(colorResource(R.color.registered_team_notice_background), RoundedCornerShape(14.dp))
            .testTag("registered-team-notice")
            .padding(horizontal = 16.dp, vertical = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val contentColor = colorResource(R.color.registered_team_notice_content)
        Icon(painterResource(R.drawable.ic_delivery_warning), contentDescription = null,
            tint = contentColor, modifier = Modifier.size(24.dp))
        Text(stringResource(if (savedLocally) R.string.team_saved_locally else R.string.team_already_registered),
            style = MaterialTheme.typography.bodyLarge, color = contentColor)
    }
}
