package global.icpc.rms

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Typography
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.colorResource

@Composable
internal fun CheckInTheme(content: @Composable () -> Unit) {
    val colors = lightColorScheme(
        primary = colorResource(R.color.md_primary),
        onPrimary = colorResource(R.color.md_on_primary),
        primaryContainer = colorResource(R.color.md_primary_container),
        onPrimaryContainer = colorResource(R.color.md_on_primary_container),
        secondary = colorResource(R.color.md_secondary),
        onSecondary = colorResource(R.color.md_on_secondary),
        secondaryContainer = colorResource(R.color.md_secondary_container),
        onSecondaryContainer = colorResource(R.color.md_on_secondary_container),
        tertiary = colorResource(R.color.md_tertiary),
        onTertiary = colorResource(R.color.md_on_tertiary),
        tertiaryContainer = colorResource(R.color.md_tertiary_container),
        onTertiaryContainer = colorResource(R.color.md_on_tertiary_container),
        background = colorResource(R.color.md_background),
        onBackground = colorResource(R.color.md_on_background),
        surface = colorResource(R.color.md_surface),
        onSurface = colorResource(R.color.md_on_surface),
        surfaceVariant = colorResource(R.color.md_surface_variant),
        onSurfaceVariant = colorResource(R.color.md_on_surface_variant),
        surfaceTint = colorResource(R.color.md_surface_tint),
        surfaceBright = colorResource(R.color.md_surface_bright),
        surfaceDim = colorResource(R.color.md_surface_dim),
        surfaceContainerLowest = colorResource(R.color.md_surface_container_lowest),
        surfaceContainerLow = colorResource(R.color.md_surface_container_low),
        surfaceContainer = colorResource(R.color.md_surface_container),
        surfaceContainerHigh = colorResource(R.color.md_surface_container_high),
        surfaceContainerHighest = colorResource(R.color.md_surface_container_highest),
        outline = colorResource(R.color.md_outline),
        outlineVariant = colorResource(R.color.md_outline_variant),
        error = colorResource(R.color.md_error),
        onError = colorResource(R.color.md_on_error),
        errorContainer = colorResource(R.color.md_error_container),
        onErrorContainer = colorResource(R.color.md_on_error_container),
        inverseSurface = colorResource(R.color.md_inverse_surface),
        inverseOnSurface = colorResource(R.color.md_inverse_on_surface),
        inversePrimary = colorResource(R.color.md_inverse_primary),
        scrim = colorResource(R.color.md_scrim),
    )
    MaterialTheme(colorScheme = colors, typography = Typography()) {
        Surface(modifier = Modifier.fillMaxSize(), color = colors.background) {
            Box(modifier = Modifier.fillMaxSize().safeDrawingPadding()) {
                content()
            }
        }
    }
}
