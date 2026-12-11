package global.icpc.rms

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

internal data class OverviewCounts(val total: Int, val registered: Int, val plain: Int,
    val withComment: Int, val problems: Int)

internal fun overviewCounts(snapshot: ContestSnapshot?, operations: List<OutgoingOperation>): OverviewCounts? {
    snapshot ?: return null
    val registered = snapshot.teams.filter(Team::isLocallyRegistered)
    val withComment = registered.count { it.freeComment.isNotBlank() || it.participantChanges.isNotEmpty() }
    val scoped = operations.filter { it.contestId == snapshot.id && it.targetKind == "team" }
    val problemIds = scoped.filter { it.state in setOf("conflict", "rejected", "blocked", "paused") }
        .map(OutgoingOperation::operationId).toMutableSet()
    snapshot.teams.filter { it.sheetsState == "blocked" }.forEach { team ->
        scoped.filter { it.targetId == team.id && it.state == "accepted" }
            .maxByOrNull(OutgoingOperation::sequenceNo)?.let { problemIds += it.operationId }
    }
    return OverviewCounts(snapshot.teams.size, registered.size, registered.size - withComment,
        withComment, problemIds.size)
}

internal fun List<OutgoingOperation>.recentTeamActions(contestId: String): List<OutgoingOperation> =
    asSequence().filter { it.contestId == contestId && it.targetKind == "team" }
        .sortedByDescending(OutgoingOperation::sequenceNo)
        .toList()

internal data class TeamUploadActivity(val waiting: Int, val sending: Boolean)

internal fun List<OutgoingOperation>.teamUploadActivity(contestId: String): TeamUploadActivity {
    val scoped = filter { it.contestId == contestId && it.targetKind in setOf("team", ADMISSION) }
    return TeamUploadActivity(
        waiting = scoped.count { it.state in setOf("pending", "sending", "paused", AWAITING_REPLY) },
        sending = scoped.any { it.state == "sending" },
    )
}

@Composable
internal fun ContestOverview(snapshot: ContestSnapshot?, operations: List<OutgoingOperation>,
    contestId: String) {
    val context = LocalContext.current
    val counts = overviewCounts(snapshot, operations)
    val recent = operations.recentTeamActions(contestId)
    Surface(Modifier.fillMaxWidth(), color = MaterialTheme.colorScheme.surfaceContainer,
        shape = RoundedCornerShape(bottomStart = 16.dp, bottomEnd = 16.dp)) {
        Column(Modifier.padding(horizontal = 20.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)) {
            if (counts == null) {
                Text(stringResource(R.string.overview_no_snapshot), style = MaterialTheme.typography.labelLarge)
            } else {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(20.dp),
                    verticalAlignment = Alignment.CenterVertically) {
                    @Composable fun dot(color: Color) {
                        Icon(painterResource(R.drawable.ic_overview_circle), contentDescription = null,
                            tint = color, modifier = Modifier.size(14.dp))
                    }
                    @Composable fun group(description: String, number: Int, icon: @Composable () -> Unit) {
                        Row(Modifier.semantics(mergeDescendants = true) { contentDescription = description },
                            verticalAlignment = Alignment.CenterVertically) {
                            icon()
                            Text(" $number", style = MaterialTheme.typography.labelLarge, maxLines = 1)
                        }
                    }
                    val green = colorResource(R.color.overview_registered)
                    val yellow = colorResource(R.color.overview_comment)
                    group(context.getString(R.string.overview_registered_total, counts.registered), counts.registered) {
                        dot(green); dot(yellow)
                    }
                    group(context.getString(R.string.overview_registered_plain, counts.plain), counts.plain) { dot(green) }
                    group(context.getString(R.string.overview_registered_comment, counts.withComment), counts.withComment) { dot(yellow) }
                    group(context.getString(R.string.overview_problems, counts.problems), counts.problems) {
                        Icon(painterResource(R.drawable.ic_delivery_warning), contentDescription = null,
                            tint = MaterialTheme.colorScheme.error, modifier = Modifier.size(18.dp))
                    }
                    group(context.getString(R.string.overview_total, counts.total), counts.total) {
                        Icon(painterResource(R.drawable.ic_overview_functions), contentDescription = null,
                            tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(18.dp))
                    }
                }
            }
            BoxWithConstraints {
                val numberById = snapshot?.teams?.associate { it.id to it.number }.orEmpty()
                val visibleCount = ((maxWidth.value - 64f) / 88f).toInt().coerceIn(1, 3)
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically) {
                    Text(stringResource(R.string.overview_recent), style = MaterialTheme.typography.labelLarge)
                    if (recent.isEmpty()) Text(stringResource(R.string.overview_no_recent_actions),
                        style = MaterialTheme.typography.labelLarge,
                        color = MaterialTheme.colorScheme.onSurfaceVariant)
                    recent.take(visibleCount).forEach { operation ->
                        val team = snapshot?.teams?.firstOrNull { it.id == operation.targetId }
                        val problem = operation.state in setOf("conflict", "rejected", "blocked", "paused") ||
                            team?.sheetsState == "blocked"
                        val level = when {
                            problem -> R.drawable.ic_delivery_warning
                            operation.state == "accepted" && team?.sheetsState == "delivered" -> R.drawable.ic_delivery_sheets
                            operation.state == "accepted" -> R.drawable.ic_delivery_server
                            else -> R.drawable.ic_delivery_phone
                        }
                        val description = context.getString(R.string.overview_recent_description,
                            numberById[operation.targetId] ?: "…",
                            context.getString(if (operation.kind == "registration.confirm") R.string.overview_first_registration
                                else R.string.overview_team_edit),
                            context.getString(when (level) {
                                R.drawable.ic_delivery_warning -> R.string.recent_state_problem
                                R.drawable.ic_delivery_sheets -> R.string.recent_state_sheets
                                R.drawable.ic_delivery_server -> R.string.recent_state_server
                                else -> R.string.recent_state_device
                            }))
                        Surface(modifier = Modifier.testTag("recent-action-${operation.operationId}"),
                            color = MaterialTheme.colorScheme.surfaceContainerHigh,
                            shape = RoundedCornerShape(8.dp)) {
                            Row(Modifier.semantics(mergeDescendants = true) { contentDescription = description }
                                .padding(horizontal = 6.dp, vertical = 5.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                                Icon(painterResource(if (operation.kind == "registration.confirm") R.drawable.ic_overview_person_add
                                    else R.drawable.ic_overview_edit_square), contentDescription = null,
                                    modifier = Modifier.size(17.dp))
                                Text(numberById[operation.targetId] ?: "…", style = MaterialTheme.typography.labelLarge,
                                    maxLines = 1, overflow = TextOverflow.Clip)
                                Icon(painterResource(level), contentDescription = null,
                                    tint = when (level) {
                                        R.drawable.ic_delivery_warning -> MaterialTheme.colorScheme.error
                                        R.drawable.ic_delivery_sheets -> colorResource(R.color.delivery_sheets)
                                        R.drawable.ic_delivery_server -> MaterialTheme.colorScheme.primary
                                        else -> MaterialTheme.colorScheme.onSurfaceVariant
                                    }, modifier = Modifier.size(17.dp))
                            }
                        }
                    }
                    if (recent.size > visibleCount) {
                        Icon(painterResource(R.drawable.ic_overview_more_horiz),
                            contentDescription = stringResource(R.string.overview_more_actions),
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(20.dp).testTag("recent-overflow"))
                    }
                }
            }
        }
    }
}
