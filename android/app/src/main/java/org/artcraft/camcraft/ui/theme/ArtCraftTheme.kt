package org.artcraft.camcraft.ui.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
import org.artcraft.camcraft.R

/** Color tokens shared with the desktop app. See `docs/DESIGN.md` §4.1. */
object ArtCraftColors {
    /** Behind the camera picture. */
    val Stage = Color(0xFF121213)

    /** Header, controls and settings. */
    val Panel = Color(0xFF1B1B1D)

    /** Sheets that open above the panel. */
    val Sheet = Color(0xFF232325)
    val Control = Color(0xFF38383D)
    val Divider = Color(0xFF303034)
    val Text = Color(0xFFECECEE)
    val TextSecondary = Color(0xFFA8A8AF)
    val Accent = Color(0xFF62BDF2)
    val OnAccent = Color(0xFF0C1A24)
    val Live = Color(0xFF3ECF8E)
    val Warning = Color(0xFFF2B84B)
    val Danger = Color(0xFFFF9D94)
    val DangerSurface = Color(0xFF3A2626)
}

private val ArtCraftDarkColorScheme = darkColorScheme(
    primary = ArtCraftColors.Accent,
    onPrimary = ArtCraftColors.OnAccent,
    background = ArtCraftColors.Panel,
    onBackground = ArtCraftColors.Text,
    surface = ArtCraftColors.Panel,
    onSurface = ArtCraftColors.Text,
    surfaceVariant = ArtCraftColors.Control,
    onSurfaceVariant = ArtCraftColors.TextSecondary,
    outline = ArtCraftColors.Divider,
    error = ArtCraftColors.Danger,
    onError = ArtCraftColors.DangerSurface,
)

private val Inter = FontFamily(
    Font(R.font.inter_regular, FontWeight.Normal),
    Font(R.font.inter_semibold, FontWeight.SemiBold),
)

/** Digits of equal width, so changing numbers do not move. */
private const val TABULAR_DIGITS = "tnum"

private fun interStyle(size: Int, lineHeight: Int, weight: FontWeight = FontWeight.Normal) =
    TextStyle(
        fontFamily = Inter,
        fontWeight = weight,
        fontSize = size.sp,
        lineHeight = lineHeight.sp,
        fontFeatureSettings = TABULAR_DIGITS,
    )

val ArtCraftTypography = Typography(
    displaySmall = interStyle(44, 52, FontWeight.SemiBold),
    titleLarge = interStyle(20, 26, FontWeight.SemiBold),
    titleMedium = interStyle(16, 22, FontWeight.SemiBold),
    titleSmall = interStyle(14, 20, FontWeight.SemiBold),
    bodyLarge = interStyle(16, 22),
    bodyMedium = interStyle(14, 20),
    bodySmall = interStyle(13, 18),
    labelLarge = interStyle(14, 18, FontWeight.SemiBold),
    labelMedium = interStyle(12, 16),
    labelSmall = interStyle(12, 16),
)

@Composable
fun CamCraftTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = ArtCraftDarkColorScheme,
        typography = ArtCraftTypography,
        content = content,
    )
}
