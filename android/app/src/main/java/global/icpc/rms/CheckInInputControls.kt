package global.icpc.rms

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp

// Only an unconsumed tap on the page dismisses input. Text fields and buttons handle their own taps.
internal fun Modifier.dismissCheckInInputOnBlankTap(enabled: Boolean, dismiss: () -> Unit): Modifier =
    if (!enabled) this else pointerInput(dismiss) {
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Final)
            val up = waitForUpOrCancellation(pass = PointerEventPass.Final)
            if (!down.isConsumed && up != null && !up.isConsumed) dismiss()
        }
    }

@Composable
internal fun CheckInInputActions(singleButton: Boolean, dismiss: () -> Unit) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlinedButton(onClick = dismiss,
            modifier = Modifier.weight(1f).height(64.dp).testTag("hide-check-in-keyboard"),
            contentPadding = PaddingValues(0.dp)) {
            Icon(painterResource(R.drawable.ic_checkin_keyboard_hide),
                contentDescription = stringResource(R.string.hide_keyboard), modifier = Modifier.size(26.dp))
        }
        if (!singleButton) {
            Button(onClick = dismiss,
                modifier = Modifier.weight(1f).height(64.dp).testTag("finish-check-in-input"),
                contentPadding = PaddingValues(0.dp)) {
                Icon(painterResource(R.drawable.ic_registration_check),
                    contentDescription = stringResource(R.string.done_editing), modifier = Modifier.size(26.dp))
            }
        }
    }
}
