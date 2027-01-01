package org.artcraft.camcraft.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.artcraft.camcraft.network.StreamConnectionStatus
import org.artcraft.camcraft.network.StreamServiceState
import org.artcraft.camcraft.ui.theme.ArtCraftColors

/** Actions that are needed while the camera is in use. */
@Composable
internal fun QuickControlDock(
    state: StreamServiceState,
    onSwitchCamera: () -> Unit,
    onToggleTorch: () -> Unit,
    onToggleMute: () -> Unit,
    onDimScreen: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val isConnected = state.status == StreamConnectionStatus.CONNECTED
    val canSwitchLens = isConnected && state.cameras.size > 1
    val hasFlash = state.cameras.find { it.id == state.activeState.cameraId }?.hasFlash ?: true
    val torchOn = state.activeState.torchOn
    val audioEnabled = state.activeState.audioEnabled
    val micOff = !audioEnabled || state.activeState.audioMuted

    Row(
        modifier = modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        QuickControl(
            label = "Lens",
            icon = CamCraftIcons.SwitchCamera,
            enabled = canSwitchLens,
            stateDesc = if (canSwitchLens) "Switches the camera lens" else "Unavailable",
            onClick = onSwitchCamera,
            modifier = Modifier.weight(1f),
        )
        QuickControl(
            label = "Torch",
            icon = CamCraftIcons.Torch,
            enabled = isConnected && hasFlash,
            active = torchOn,
            role = Role.Switch,
            stateDesc = if (torchOn) "On" else "Off",
            onClick = onToggleTorch,
            modifier = Modifier.weight(1f),
        )
        QuickControl(
            label = when {
                !audioEnabled -> "Mic off"
                state.activeState.audioMuted -> "Muted"
                else -> "Mic"
            },
            icon = if (micOff) CamCraftIcons.MicOff else CamCraftIcons.MicOn,
            enabled = state.isMicControlAvailable,
            active = audioEnabled && state.activeState.audioMuted,
            activeColor = ArtCraftColors.Danger,
            role = Role.Switch,
            stateDesc = when {
                !audioEnabled -> "Turned off on the PC"
                state.activeState.audioMuted -> "Muted"
                else -> "On"
            },
            onClick = onToggleMute,
            modifier = Modifier.weight(1f),
        )
        QuickControl(
            label = "Dim",
            icon = CamCraftIcons.OledDim,
            enabled = true,
            stateDesc = "Turns the screen black to save battery",
            onClick = onDimScreen,
            modifier = Modifier.weight(1f),
        )
    }
}

@Composable
private fun QuickControl(
    label: String,
    icon: ImageVector,
    enabled: Boolean,
    stateDesc: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    active: Boolean = false,
    activeColor: Color = ArtCraftColors.Accent,
    role: Role = Role.Button,
) {
    val showActive = active && enabled
    val tint = when {
        showActive -> activeColor
        enabled -> ArtCraftColors.Text
        else -> ArtCraftColors.Text.copy(alpha = 0.38f)
    }
    Surface(
        onClick = onClick,
        enabled = enabled,
        color = if (showActive) ArtCraftColors.Control else Color.Transparent,
        contentColor = tint,
        shape = RoundedCornerShape(12.dp),
        modifier = modifier
            .heightIn(min = 60.dp)
            .semantics(mergeDescendants = true) {
                this.role = role
                this.stateDescription = stateDesc
            },
    ) {
        Column(
            modifier = Modifier.padding(horizontal = 4.dp, vertical = 8.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterVertically),
        ) {
            Icon(imageVector = icon, contentDescription = null, modifier = Modifier.size(22.dp))
            Text(
                text = label,
                style = MaterialTheme.typography.labelMedium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}
