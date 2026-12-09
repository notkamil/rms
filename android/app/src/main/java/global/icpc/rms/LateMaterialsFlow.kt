package global.icpc.rms

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import java.util.UUID

@Composable
internal fun LateMaterialsFlow(
    team: Team,
    materialTypes: List<MaterialType>,
    prefillKeys: Set<String>? = null,
    updateMaterials: suspend (Team, String, Set<String>) -> ConfirmationResult,
    onExit: () -> Unit,
    onFinished: (String) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val baseVersion = remember(team.id) { requireNotNull(team.registrationVersion) }
    val initiallySelected = remember(team.id, materialTypes) {
        team.receivedMaterials.filter { key -> materialTypes.any { it.key == key && it.enabled } }.toSet()
    }
    val availableKeys = materialTypes.filter(MaterialType::enabled).map(MaterialType::key).toSet()
    var selectedKeys by remember(team.id, prefillKeys) {
        mutableStateOf(((prefillKeys ?: initiallySelected) intersect availableKeys).sorted())
    }
    var pendingOperationId by remember(team.id) { mutableStateOf<String?>(null) }
    var pendingKeys by remember(team.id) { mutableStateOf<List<String>?>(null) }
    var saving by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf<String?>(null) }
    var discardPrompt by remember { mutableStateOf(false) }
    fun back() {
        if (pendingOperationId != null || selectedKeys.toSet() != initiallySelected) discardPrompt = true else onExit()
    }
    BackHandler { if (!saving) back() }
    if (discardPrompt) {
        AlertDialog(
            onDismissRequest = { discardPrompt = false },
            title = { Text(stringResource(R.string.discard_unsaved_form_title)) },
            text = { Text(stringResource(R.string.discard_unsaved_form_body)) },
            confirmButton = { TextButton(onClick = { discardPrompt = false; onExit() }) {
                Text(stringResource(R.string.discard_draft))
            } },
            dismissButton = { TextButton(onClick = { discardPrompt = false }) {
                Text(stringResource(R.string.keep_editing))
            } },
        )
    }
    Column(Modifier.fillMaxSize().padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(stringResource(R.string.edit_materials_title, team.number), style = MaterialTheme.typography.headlineSmall)
        Text(stringResource(R.string.team_title, team.number, team.name))
        val available = materialTypes.filter { it.enabled }
        if (available.isEmpty()) Text(stringResource(R.string.no_materials_configured))
        if (prefillKeys != null && (prefillKeys - availableKeys).isNotEmpty()) {
            Text(stringResource(R.string.recovery_unavailable_materials,
                (prefillKeys - availableKeys).sorted().joinToString()), color = MaterialTheme.colorScheme.error)
        }
        available.forEach { material ->
            Row {
                Checkbox(
                    checked = material.key in selectedKeys,
                    onCheckedChange = { checked ->
                        selectedKeys = if (checked) (selectedKeys + material.key).distinct() else selectedKeys - material.key
                    },
                    enabled = pendingOperationId == null,
                    modifier = Modifier.testTag("late-material-${material.key}"),
                )
                Text(material.displayName)
            }
        }
        if (message != null) Text(message!!)
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            OutlinedButton(onClick = ::back, enabled = !saving) { Text(stringResource(R.string.cancel)) }
            Button(
                onClick = {
                    val operationId = pendingOperationId ?: UUID.randomUUID().toString().also {
                        pendingOperationId = it
                        pendingKeys = selectedKeys
                    }
                    saving = true
                    message = null
                    scope.launch {
                        try {
                            val result = updateMaterials(
                                team.copy(registrationVersion = baseVersion),
                                operationId,
                                (pendingKeys ?: selectedKeys).toSet(),
                            )
                            when (result.outcome) {
                                "accepted" -> onFinished(context.getString(R.string.materials_saved))
                                "queued_local" -> onFinished(context.getString(R.string.saved_on_device))
                                "conflict" -> onFinished(context.getString(R.string.material_conflict, operationReasonLabel(context, result.reason)))
                                else -> {
                                    pendingOperationId = null
                                    pendingKeys = null
                                    message = context.getString(R.string.material_rejected, operationReasonLabel(context, result.reason))
                                }
                            }
                        } catch (exception: Exception) {
                            message = context.getString(R.string.retry_unknown_result, exception.message)
                        } finally {
                            saving = false
                        }
                    }
                },
                enabled = !saving && (pendingOperationId != null || selectedKeys.toSet() != initiallySelected),
            ) { Text(stringResource(if (saving) R.string.saving else R.string.save)) }
        }
    }
}
