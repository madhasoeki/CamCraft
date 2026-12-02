package org.artcraft.camcraft.ui.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.artcraft.camcraft.ui.theme.ArtCraftColors

@Composable
internal fun QuickControlDock(
    isRunning: Boolean,
    isConnected: Boolean,
    hasMultiCamera: Boolean,
    hasFlash: Boolean,
    torchOn: Boolean,
    audioEnabled: Boolean,
    audioMuted: Boolean,
    onSwitchCamera: () -> Unit,
    onToggleTorch: () -> Unit,
    onToggleMute: () -> Unit,
    onDimScreen: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        QuickControlTile(
            label = "Lens",
            icon = CamCraftIcons.SwitchCamera,
            enabled = isConnected && hasMultiCamera,
            active = false,
            activeColor = ArtCraftColors.AccentBlue,
            role = Role.Button,
            stateDesc = if (isConnected && hasMultiCamera) "Switch camera lens" else "Unavailable",
            onClick = onSwitchCamera,
            modifier = Modifier.weight(1f),
        )

        QuickControlTile(
            label = if (torchOn) "Torch On" else "Torch",
            icon = if (torchOn) CamCraftIcons.FlashOn else CamCraftIcons.FlashOff,
            enabled = isConnected && hasFlash,
            active = torchOn,
            activeColor = ArtCraftColors.StatusAmber,
            role = Role.Switch,
            stateDesc = if (torchOn) "On" else "Off",
            onClick = onToggleTorch,
            modifier = Modifier.weight(1f),
        )

        val micLabel = when {
            !audioEnabled -> "Mic Off"
            audioMuted -> "Muted"
            else -> "Mic"
        }
        val micStateDesc = when {
            !audioEnabled -> "Disabled"
            audioMuted -> "Muted"
            else -> "Active"
        }
        QuickControlTile(
            label = micLabel,
            icon = if (!audioEnabled || audioMuted) CamCraftIcons.MicOff else CamCraftIcons.MicOn,
            enabled = isRunning && audioEnabled,
            active = audioEnabled && audioMuted,
            activeColor = ArtCraftColors.StatusRose,
            role = Role.Switch,
            stateDesc = micStateDesc,
            onClick = onToggleMute,
            modifier = Modifier.weight(1f),
        )

        QuickControlTile(
            label = "Dim",
            icon = CamCraftIcons.OledDim,
            enabled = true,
            active = false,
            activeColor = ArtCraftColors.AccentBlue,
            role = Role.Button,
            stateDesc = "Activate OLED battery saver",
            onClick = onDimScreen,
            modifier = Modifier.weight(1f),
        )
    }
}

@Composable
internal fun QuickControlTile(
    label: String,
    icon: ImageVector,
    enabled: Boolean,
    active: Boolean,
    activeColor: Color,
    role: Role,
    stateDesc: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val containerColor = when {
        active && enabled -> activeColor.copy(alpha = 0.16f)
        enabled -> ArtCraftColors.SurfaceCardHighlight
        else -> ArtCraftColors.SurfaceCard
    }
    val borderColor = when {
        active && enabled -> activeColor.copy(alpha = 0.7f)
        else -> ArtCraftColors.BorderSubtle
    }
    val iconTint = when {
        active && enabled -> activeColor
        enabled -> ArtCraftColors.TextPrimary
        else -> ArtCraftColors.TextMuted
    }
    val textColor = if (enabled) ArtCraftColors.TextPrimary else ArtCraftColors.TextMuted

    Surface(
        onClick = onClick,
        enabled = enabled,
        color = containerColor,
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(1.dp, borderColor),
        modifier = modifier
            .heightIn(min = 58.dp)
            .semantics(mergeDescendants = true) {
                this.role = role
                this.stateDescription = stateDesc
            },
    ) {
        Column(
            modifier = Modifier.padding(horizontal = 6.dp, vertical = 10.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterVertically),
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = iconTint,
                modifier = Modifier.size(20.dp),
            )
            Text(
                text = label,
                color = textColor,
                style = MaterialTheme.typography.labelMedium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
internal fun PrimaryServerButton(
    isRunning: Boolean,
    onToggleServer: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Button(
        onClick = onToggleServer,
        colors = ButtonDefaults.buttonColors(
            containerColor = if (isRunning) ArtCraftColors.StatusRose else ArtCraftColors.AccentBlue,
            contentColor = ArtCraftColors.TextPrimary,
        ),
        shape = RoundedCornerShape(12.dp),
        contentPadding = PaddingValues(horizontal = 20.dp, vertical = 0.dp),
        modifier = modifier
            .fillMaxWidth()
            .height(52.dp),
    ) {
        Icon(
            imageVector = CamCraftIcons.Power,
            contentDescription = null,
            modifier = Modifier.size(18.dp),
        )
        Spacer(modifier = Modifier.width(8.dp))
        Text(
            text = if (isRunning) "Stop Server" else "Start Server",
            color = ArtCraftColors.TextPrimary,
            fontSize = 15.sp,
            fontWeight = FontWeight.SemiBold,
        )
    }
}
