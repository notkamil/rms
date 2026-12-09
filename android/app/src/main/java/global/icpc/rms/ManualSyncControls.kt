package global.icpc.rms

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

internal enum class ManualSyncPhase { Ready, Pending, Success, Error }
internal enum class ManualSyncDirection { Download, Upload }

@Composable
internal fun ManualSyncButton(direction: ManualSyncDirection, phase: ManualSyncPhase,
    enabled: Boolean = true, onClick: () -> Unit) {
    val action = stringResource(if (direction == ManualSyncDirection.Download) R.string.manual_download else R.string.manual_upload)
    val state = stringResource(when (phase) {
        ManualSyncPhase.Ready -> if (enabled) R.string.manual_ready else R.string.manual_nothing_to_send
        ManualSyncPhase.Pending -> R.string.manual_pending
        ManualSyncPhase.Success -> R.string.manual_success
        ManualSyncPhase.Error -> R.string.manual_error
    })
    IconButton(onClick = onClick, enabled = enabled && phase == ManualSyncPhase.Ready,
        modifier = Modifier.size(48.dp).semantics { contentDescription = "$action: $state" }) {
        if (phase == ManualSyncPhase.Pending) {
            CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
        } else {
            val icon = when (phase) {
                ManualSyncPhase.Ready -> if (direction == ManualSyncDirection.Download) R.drawable.ic_manual_cloud_download else R.drawable.ic_manual_cloud_upload
                ManualSyncPhase.Success -> R.drawable.ic_manual_cloud_done
                ManualSyncPhase.Error -> R.drawable.ic_manual_error
                ManualSyncPhase.Pending -> error("Handled above")
            }
            Icon(painterResource(icon), contentDescription = null,
                tint = when (phase) {
                    ManualSyncPhase.Success -> colorResource(R.color.overview_registered)
                    ManualSyncPhase.Error -> MaterialTheme.colorScheme.error
                    ManualSyncPhase.Ready -> if (enabled) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant
                    else -> MaterialTheme.colorScheme.primary
                }, modifier = Modifier.size(24.dp))
        }
    }
}

@Composable
internal fun ContestTitle(name: String, downloadPhase: ManualSyncPhase? = null,
    onDownload: () -> Unit = {}, topPadding: Dp = 0.dp) {
    Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 16.dp, top = topPadding),
        verticalAlignment = Alignment.CenterVertically) {
        Text(name, Modifier.weight(1f), style = MaterialTheme.typography.titleLarge,
            maxLines = 1, overflow = TextOverflow.Ellipsis)
        downloadPhase?.let { ManualSyncButton(ManualSyncDirection.Download, it, onClick = onDownload) }
    }
}

@Composable
internal fun ManualSyncRows(lastDownloadAt: Long?, lastUploadAt: Long?, offsetMinutes: Int,
    downloadPhase: ManualSyncPhase, uploadPhase: ManualSyncPhase, canUpload: Boolean,
    onDownload: () -> Unit, onUpload: () -> Unit) {
    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp)) {
        ManualSyncRow(R.string.last_download, lastDownloadAt, offsetMinutes, ManualSyncDirection.Download,
            downloadPhase, true, onDownload)
        ManualSyncRow(R.string.last_upload, lastUploadAt, offsetMinutes, ManualSyncDirection.Upload,
            uploadPhase, canUpload, onUpload)
    }
}

@Composable
private fun ManualSyncRow(label: Int, at: Long?, offsetMinutes: Int, direction: ManualSyncDirection,
    phase: ManualSyncPhase, enabled: Boolean, onClick: () -> Unit) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(stringResource(label), Modifier.width(108.dp), style = MaterialTheme.typography.bodyMedium,
            maxLines = 1)
        Text(at?.let { displayCompactTime(it, offsetMinutes) } ?: stringResource(R.string.manual_never),
            Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium,
            maxLines = 1, overflow = TextOverflow.Ellipsis)
        ManualSyncButton(direction, phase, enabled, onClick)
    }
}
