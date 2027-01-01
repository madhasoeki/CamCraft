package org.artcraft.camcraft.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.tooling.preview.Preview
import org.artcraft.camcraft.network.PairedDesktop
import org.artcraft.camcraft.network.StreamConnectionStatus
import org.artcraft.camcraft.network.StreamServiceState
import org.artcraft.camcraft.network.defaultActiveCameraState
import org.artcraft.camcraft.protocol.CameraInfo
import org.artcraft.camcraft.protocol.ResolutionOption
import org.artcraft.camcraft.ui.components.PairingRequestSheet
import org.artcraft.camcraft.ui.theme.ArtCraftColors
import org.artcraft.camcraft.ui.theme.CamCraftTheme
import org.artcraft.camcraft.update.ReleaseUpdateInfo
import org.artcraft.camcraft.update.UpdateUiState

private const val PHONE = "spec:width=412dp,height=892dp"
private const val SMALL_PHONE = "spec:width=360dp,height=640dp"
private const val LANDSCAPE = "spec:width=892dp,height=412dp"

private val coolPhone = DeviceTelemetry(batteryPct = 84, temperatureC = 34f, isCharging = false)
private val hotPhone = DeviceTelemetry(batteryPct = 15, temperatureC = 45f, isCharging = false)

private fun camera(id: String, label: String) = CameraInfo.create(
    id = id,
    facing = if (id == "0") "back" else "front",
    label = label,
    resolutions = listOf(ResolutionOption(1920, 1080, 60)),
    maxZoom = 8f,
    minEv = -2f,
    maxEv = 2f,
    hasFlash = id == "0",
)

private fun state(status: StreamConnectionStatus) = StreamServiceState(
    status = status,
    clientAddress = "192.168.1.10".takeIf { status == StreamConnectionStatus.CONNECTED },
    localIpAddress = "192.168.1.42",
    mdnsRegistered = status == StreamConnectionStatus.LISTENING,
    cameras = listOf(camera("0", "Back Wide"), camera("1", "Front")),
    currentFps = 59.8f,
    framesSent = 14_520L,
)

private val release = ReleaseUpdateInfo(
    tagName = "v0.4.0",
    version = "0.4.0",
    releaseNotes = "Fixes for phones that get warm during long calls.",
    htmlUrl = "",
    assetName = "",
    downloadUrl = "",
    assetSize = 0L,
    checksumsUrl = null,
)

@Composable
private fun Screen(
    state: StreamServiceState,
    telemetry: DeviceTelemetry = coolPhone,
    updateState: UpdateUiState = UpdateUiState.Idle,
) = CamCraftTheme {
    // The camera view needs a real device.
    CamCraftScreen(
        state = state,
        onToggleServer = {},
        showViewfinder = false,
        telemetry = telemetry,
        updateState = updateState,
        appVersionName = "0.3.0",
    )
}

@Preview(device = PHONE)
@Composable
fun StoppedPreview() = Screen(state(StreamConnectionStatus.STOPPED))

@Preview(device = PHONE)
@Composable
fun WaitingPreview() = Screen(state(StreamConnectionStatus.LISTENING))

@Preview(device = PHONE)
@Composable
fun LivePreview() = Screen(
    state(StreamConnectionStatus.CONNECTED).copy(
        activeState = defaultActiveCameraState().copy(torchOn = true, audioMuted = true),
    ),
    telemetry = hotPhone,
)

@Preview(device = SMALL_PHONE, fontScale = 1.5f)
@Composable
fun ErrorSmallPreview() = Screen(
    state(StreamConnectionStatus.ERROR).copy(errorMessage = "The camera is used by another app."),
    updateState = UpdateUiState.Available(release),
)

@Preview(device = LANDSCAPE)
@Composable
fun LiveLandscapePreview() = Screen(
    state(StreamConnectionStatus.CONNECTED),
    updateState = UpdateUiState.Downloading("0.4.0", 0.4f, 19_000_000L, 49_000_000L),
)

@Preview(device = "spec:width=640dp,height=360dp")
@Composable
fun WaitingLandscapePreview() = Screen(state(StreamConnectionStatus.LISTENING))

@Preview(device = "spec:width=412dp,height=1500dp")
@Composable
fun SettingsPreview() = CamCraftTheme {
    SettingsScreen(
        state = state(StreamConnectionStatus.CONNECTED),
        telemetry = coolPhone,
        pairedDesktops = listOf(
            PairedDesktop(publicKey = "04abcdef", name = "Living room PC"),
            PairedDesktop(publicKey = "04abc123", name = "A PC with a very long name that wraps"),
        ),
        onForgetDesktop = {},
        updateState = UpdateUiState.UpToDate,
        appVersionName = "0.3.0",
        onCheckUpdates = {},
        onUpdateAction = {},
        onBack = {},
    )
}

@Preview(device = PHONE)
@Preview(name = "Short landscape", device = "spec:width=640dp,height=320dp")
@Composable
fun PairingPreview() = CamCraftTheme {
    Box(modifier = Modifier.fillMaxSize().background(ArtCraftColors.Stage)) {
        PairingRequestSheet("Living room PC", "192.168.1.20", "6792", onAnswer = {})
    }
}

@Preview(device = PHONE)
@Composable
fun DimmedPreview() = CamCraftTheme {
    OledSaverOverlay(
        state = state(StreamConnectionStatus.CONNECTED),
        onExit = {},
        telemetry = coolPhone,
    )
}
