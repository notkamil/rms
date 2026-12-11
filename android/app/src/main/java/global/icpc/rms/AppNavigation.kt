package global.icpc.rms

import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

internal enum class AppTab(@StringRes val title: Int, @StringRes val heading: Int, val icon: Int, val selectedIcon: Int) {
    Registration(R.string.check_in_title, R.string.check_in_title, R.drawable.ic_tab_how_to_reg, R.drawable.ic_tab_how_to_reg_fill1),
    Admission(R.string.admission_tab, R.string.admission_title, R.drawable.ic_badge_location_home, R.drawable.ic_badge_location_home),
    Teams(R.string.teams_tab, R.string.teams_tab, R.drawable.ic_tab_groups, R.drawable.ic_tab_groups_fill1),
    Synchronization(R.string.synchronization_tab, R.string.synchronization_title, R.drawable.ic_tab_sync, R.drawable.ic_tab_sync_fill1),
    Badges(R.string.badges_tab, R.string.badges_tab, R.drawable.ic_tab_badge, R.drawable.ic_tab_badge_fill1),
    Settings(R.string.settings_title, R.string.settings_title, R.drawable.ic_tab_settings, R.drawable.ic_tab_settings_fill1),
}

internal data class HeaderSyncState(
    val serverReachable: Boolean?,
    val receiving: Boolean,
    val sending: Boolean,
    val waitingToSend: Int,
    val showTransfers: Boolean = true,
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AppTopBar(selected: AppTab, sync: HeaderSyncState?, onOpenSync: () -> Unit) {
    TopAppBar(
        title = { Text(stringResource(selected.heading), maxLines = 1, overflow = TextOverflow.Ellipsis) },
        actions = { sync?.let { HeaderSyncIndicator(it, onOpenSync) } },
        windowInsets = WindowInsets(0),
        colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.surface),
    )
    HorizontalDivider()
}

@Composable
private fun HeaderSyncIndicator(state: HeaderSyncState, onClick: () -> Unit) {
    val label = stringResource(when (state.serverReachable) {
        true -> R.string.network_online
        false -> R.string.network_unavailable
        null -> R.string.network_checking
    })
    val description = if (state.showTransfers) stringResource(R.string.network_header_description, label,
        stringResource(if (state.receiving) R.string.network_active else R.string.network_idle),
        stringResource(if (state.sending) R.string.network_active else R.string.network_idle),
        state.waitingToSend) else stringResource(R.string.network_status_description, label)
    Row(Modifier.width(180.dp).height(48.dp)
        .then(if (state.showTransfers) Modifier.clickable(onClick = onClick) else Modifier)
        .semantics(mergeDescendants = true) { contentDescription = description },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(9.dp)) {
        Row(Modifier.width(100.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(painterResource(R.drawable.ic_overview_circle), contentDescription = null,
                tint = when (state.serverReachable) {
                    true -> colorResource(R.color.overview_registered)
                    false -> MaterialTheme.colorScheme.error
                    null -> colorResource(R.color.overview_comment)
                }, modifier = Modifier.size(10.dp))
            Spacer(Modifier.width(6.dp))
            Text(label, Modifier.width(84.dp), style = MaterialTheme.typography.labelMedium,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        if (state.showTransfers) {
            Icon(painterResource(R.drawable.ic_overview_arrow_downward), contentDescription = null,
                tint = if (state.receiving) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(20.dp))
            Row(Modifier.width(42.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(painterResource(R.drawable.ic_overview_arrow_upward), contentDescription = null,
                    tint = if (state.sending) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(20.dp))
                Text(when {
                        state.waitingToSend == 0 -> ""
                        state.waitingToSend > 99 -> "99+"
                        else -> state.waitingToSend.toString()
                    }, modifier = Modifier.width(22.dp), style = MaterialTheme.typography.labelSmall,
                    maxLines = 1, overflow = TextOverflow.Clip)
            }
        }
    }
}

@Composable
internal fun AppBottomNavigation(selected: AppTab, showAdmission: Boolean = false, onSelect: (AppTab) -> Unit) {
    HorizontalDivider()
    NavigationBar(containerColor = MaterialTheme.colorScheme.surface) {
        AppTab.entries.forEach { tab ->
            if (tab == AppTab.Admission && !showAdmission) return@forEach
            NavigationBarItem(
                selected = selected == tab,
                onClick = { onSelect(tab) },
                icon = {
                    Icon(
                        painter = painterResource(if (selected == tab) tab.selectedIcon else tab.icon),
                        contentDescription = null,
                        modifier = Modifier.size(28.dp),
                    )
                },
                label = { Text(stringResource(tab.title), maxLines = 1, overflow = TextOverflow.Ellipsis) },
                alwaysShowLabel = true,
                colors = NavigationBarItemDefaults.colors(
                    selectedIconColor = MaterialTheme.colorScheme.onPrimaryContainer,
                    selectedTextColor = MaterialTheme.colorScheme.onSurface,
                    indicatorColor = MaterialTheme.colorScheme.primaryContainer,
                    unselectedIconColor = MaterialTheme.colorScheme.onSurfaceVariant,
                    unselectedTextColor = MaterialTheme.colorScheme.onSurfaceVariant,
                ),
            )
        }
    }
}
