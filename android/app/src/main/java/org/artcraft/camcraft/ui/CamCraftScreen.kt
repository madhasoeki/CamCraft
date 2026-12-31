package org.artcraft.camcraft.ui

import androidx.camera.core.MeteringPoint
import androidx.camera.view.PreviewView
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.artcraft.camcraft.BuildConfig
import org.artcraft.camcraft.R
import org.artcraft.camcraft.network.PairedDesktop
import org.artcraft.camcraft.network.StreamConnectionStatus
import org.artcraft.camcraft.network.StreamServiceState
import org.artcraft.camcraft.ui.components.ButtonKind
import org.artcraft.camcraft.ui.components.CamCraftIcons
import org.artcraft.camcraft.ui.components.LargeButton
import org.artcraft.camcraft.ui.components.PlainIconButton
import org.artcraft.camcraft.ui.components.QuickControlDock
import org.artcraft.camcraft.ui.components.UpdateBanner
import org.artcraft.camcraft.ui.theme.ArtCraftColors
import org.artcraft.camcraft.update.UpdateUiState

/**
 * Main screen, with the settings behind the button in its header.
 *
 * All service interactions are callbacks, so the composables stay free of side effects and
 * [PreviewView] detaches whenever it is not on screen: in the settings, while the screen is dimmed
 * and while the activity is in the background.
 */
@Composable
fun CamCraftScreen(
    state: StreamServiceState,
    onToggleServer: () -> Unit,
    onSwitchCamera: () -> Unit = {},
    onToggleTorch: () -> Unit = {},
    onToggleMute: () -> Unit = {},
    onDimScreen: () -> Unit = {},
    onAttachPreview: (PreviewView) -> Unit = {},
    onDetachPreview: () -> Unit = {},
    onTapToFocus: (MeteringPoint) -> Unit = {},
    showViewfinder: Boolean = true,
    telemetry: DeviceTelemetry? = null,
    pairedDesktops: List<PairedDesktop> = emptyList(),
    onForgetDesktop: (PairedDesktop) -> Unit = {},
    updateState: UpdateUiState = UpdateUiState.Idle,
    appVersionName: String = BuildConfig.VERSION_NAME,
    onUpdateAction: () -> Unit = {},
    onDismissUpdate: () -> Unit = {},
    onCheckUpdates: () -> Unit = {},
    modifier: Modifier = Modifier,
) {
    var showSettings by rememberSaveable { mutableStateOf(false) }

    if (showSettings) {
        SettingsScreen(
            state = state,
            telemetry = telemetry,
            pairedDesktops = pairedDesktops,
            onForgetDesktop = onForgetDesktop,
            updateState = updateState,
            appVersionName = appVersionName,
            onCheckUpdates = onCheckUpdates,
            onUpdateAction = onUpdateAction,
            onBack = { showSettings = false },
            modifier = modifier,
        )
        return
    }

    val stage = @Composable { stageModifier: Modifier ->
        CameraStage(
            state = state,
            showViewfinder = showViewfinder,
            telemetry = telemetry,
            onAttachPreview = onAttachPreview,
            onDetachPreview = onDetachPreview,
            onTapToFocus = onTapToFocus,
            onOpenSettings = { showSettings = true },
            modifier = stageModifier,
        )
    }
    val header = @Composable {
        Header(state = state, onOpenSettings = { showSettings = true })
        UpdateBanner(
            updateState = updateState,
            onUpdateAction = onUpdateAction,
            onDismiss = onDismissUpdate,
        )
    }
    val controls = @Composable {
        Column(
            modifier = Modifier.padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            QuickControlDock(
                state = state,
                onSwitchCamera = onSwitchCamera,
                onToggleTorch = onToggleTorch,
                onToggleMute = onToggleMute,
                onDimScreen = onDimScreen,
            )
            if (state.isServerActive) {
                LargeButton("Stop", ButtonKind.Danger, onClick = onToggleServer)
            } else {
                LargeButton("Start", ButtonKind.Primary, onClick = onToggleServer)
            }
        }
    }

    BoxWithConstraints(
        modifier = modifier
            .fillMaxSize()
            .background(ArtCraftColors.Panel),
    ) {
        if (maxWidth > maxHeight) {
            // A phone on a stand is often on its side. Keep the picture as tall as the screen.
            Row(modifier = Modifier.fillMaxSize()) {
                stage(
                    Modifier
                        .weight(1f)
                        .fillMaxHeight(),
                )
                Column(modifier = Modifier.width(300.dp)) {
                    header()
                    Spacer(modifier = Modifier.weight(1f))
                    controls()
                }
            }
        } else {
            Column(modifier = Modifier.fillMaxSize()) {
                header()
                stage(
                    Modifier
                        .weight(1f)
                        .fillMaxWidth(),
                )
                controls()
            }
        }
    }
}

@Composable
private fun Header(state: StreamServiceState, onOpenSettings: () -> Unit) {
    val text = statusText(state)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 64.dp)
            .padding(start = 16.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Image(
            painter = painterResource(id = R.drawable.ic_camcraft_brand_mark),
            contentDescription = null,
            modifier = Modifier.size(36.dp),
        )
        Column(
            modifier = Modifier
                .weight(1f)
                .semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (state.status == StreamConnectionStatus.CONNECTED) {
                    Box(
                        modifier = Modifier
                            .size(8.dp)
                            .background(ArtCraftColors.Live, CircleShape),
                    )
                }
                Text(
                    text = text.title,
                    color = ArtCraftColors.Text,
                    style = MaterialTheme.typography.titleMedium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Text(
                text = text.detail,
                color = ArtCraftColors.TextSecondary,
                style = MaterialTheme.typography.bodySmall,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
        PlainIconButton(CamCraftIcons.Settings, "Settings", onClick = onOpenSettings)
    }
}
