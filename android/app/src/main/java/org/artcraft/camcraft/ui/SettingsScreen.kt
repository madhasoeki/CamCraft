package org.artcraft.camcraft.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.os.Build
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import java.util.Locale
import kotlinx.coroutines.delay
import org.artcraft.camcraft.R
import org.artcraft.camcraft.network.PairedDesktop
import org.artcraft.camcraft.network.StreamConnectionStatus
import org.artcraft.camcraft.network.StreamServiceState
import org.artcraft.camcraft.ui.components.ButtonKind
import org.artcraft.camcraft.ui.components.CamCraftIcons
import org.artcraft.camcraft.ui.components.PlainIconButton
import org.artcraft.camcraft.ui.components.Section
import org.artcraft.camcraft.ui.components.SettingRow
import org.artcraft.camcraft.ui.components.SmallButton
import org.artcraft.camcraft.ui.components.ValueRow
import org.artcraft.camcraft.ui.theme.ArtCraftColors
import org.artcraft.camcraft.update.UpdateUiState

/** Everything that is not needed during a call. */
@Composable
internal fun SettingsScreen(
    state: StreamServiceState,
    telemetry: DeviceTelemetry?,
    pairedDesktops: List<PairedDesktop>,
    onForgetDesktop: (PairedDesktop) -> Unit,
    updateState: UpdateUiState,
    appVersionName: String,
    onCheckUpdates: () -> Unit,
    onUpdateAction: () -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    BackHandler(onBack = onBack)

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(ArtCraftColors.Panel),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 64.dp)
                .padding(horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            PlainIconButton(CamCraftIcons.Back, "Back", onClick = onBack)
            Text(
                text = "Settings",
                color = ArtCraftColors.Text,
                style = MaterialTheme.typography.titleLarge,
            )
        }
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f)
                .verticalScroll(rememberScrollState()),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Column(
                modifier = Modifier
                    .widthIn(max = 480.dp)
                    .padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(28.dp),
            ) {
                WifiSection(state)
                ApprovedPcsSection(pairedDesktops, onForgetDesktop)
                if (state.status == StreamConnectionStatus.CONNECTED) {
                    StreamSection(state)
                }
                PhoneSection(telemetry)
                UpdateSection(updateState, appVersionName, onCheckUpdates, onUpdateAction)
                LicenseSection()
            }
        }
    }
}

@Composable
private fun WifiSection(state: StreamServiceState) {
    Section("Connect over Wi-Fi") {
        val endpoint = state.wifiEndpoint
        if (endpoint == null) {
            BodyText("This phone is not on a Wi-Fi network. You can still use the USB cable.")
            return@Section
        }
        BodyText(
            "On the same Wi-Fi, the PC finds this phone by itself. If it does not, choose " +
                "Enter address on the PC and type this address.",
        )
        SettingRow(label = endpoint, detail = "Address of this phone") { CopyButton(endpoint) }
        if (!state.hasActiveSession && state.status != StreamConnectionStatus.CONNECTED) {
            ValueRow(
                label = "Visible to PCs",
                value = when {
                    state.mdnsRegistered -> "Yes"
                    state.isServerActive -> "No, use the address"
                    else -> "After you tap Start"
                },
            )
        }
        PairingQrCode(endpoint)
    }
}

@Composable
private fun CopyButton(text: String) {
    val context = LocalContext.current
    var copies by remember { mutableIntStateOf(0) }
    var copied by remember { mutableStateOf(false) }
    LaunchedEffect(copies) {
        if (copies > 0) {
            copied = true
            delay(1_800L)
            copied = false
        }
    }
    SmallButton(
        text = if (copied) "Copied" else "Copy",
        onClick = {
            context.getSystemService(ClipboardManager::class.java)
                ?.setPrimaryClip(ClipData.newPlainText("CamCraft address", text))
            copies++
        },
    )
}

@Composable
private fun PairingQrCode(endpoint: String) {
    val matrix = remember(endpoint) {
        QrCodeEncoder.encode(QrCodeEncoder.buildPairingUri(endpoint, Build.MODEL))
    }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = 8.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Surface(color = Color.White, shape = RoundedCornerShape(12.dp)) {
            Canvas(
                modifier = Modifier
                    .padding(16.dp)
                    .size(184.dp)
                    .semantics { contentDescription = "QR code with the address of this phone" },
            ) {
                val module = size.minDimension / matrix.size
                for (y in 0 until matrix.size) {
                    for (x in 0 until matrix.size) {
                        if (matrix.get(x, y)) {
                            // Slightly larger, so no light lines show between the squares.
                            drawRect(
                                color = Color.Black,
                                topLeft = Offset(x * module, y * module),
                                size = Size(module + 0.5f, module + 0.5f),
                            )
                        }
                    }
                }
            }
        }
        BodyText("The same address as a QR code")
    }
}

@Composable
private fun ApprovedPcsSection(
    desktops: List<PairedDesktop>,
    onForget: (PairedDesktop) -> Unit,
) {
    Section("Approved PCs") {
        BodyText(
            if (desktops.isEmpty()) {
                "None yet. The first time a PC connects over Wi-Fi, this phone asks you."
            } else {
                "These PCs connect over Wi-Fi without asking. A PC that you remove is " +
                    "disconnected and has to ask again."
            },
        )
        desktops.forEach { desktop ->
            // The last digits of the key tell apart PCs that share a name.
            SettingRow(label = desktop.name, detail = "Key ${desktop.publicKey.takeLast(6)}") {
                SmallButton("Remove", onClick = { onForget(desktop) }, kind = ButtonKind.Danger)
            }
        }
    }
}

@Composable
private fun StreamSection(state: StreamServiceState) {
    val active = state.activeState
    val camera = state.cameras.find { it.id == active.cameraId }
    Section("Live video") {
        BodyText("Change these settings in CamCraft on the PC.")
        ValueRow("Lens", camera?.label ?: "Camera ${active.cameraId}")
        ValueRow("Video", videoText(state))
        ValueRow("Frames per second now", oneDecimal(state.currentFps))
        ValueRow("Frames sent", String.format(Locale.US, "%,d", state.framesSent))
        ValueRow("Bitrate", "${state.bitrateKbps / 1_000} Mbps")
        ValueRow("Zoom", "${oneDecimal(active.zoomRatio)}×")
        ValueRow("Exposure", "${String.format(Locale.US, "%+.1f", active.exposureEv)} EV")
    }
}

@Composable
private fun PhoneSection(telemetry: DeviceTelemetry?) {
    val battery = telemetry?.batteryPct
    val temperature = telemetry?.temperatureC
    if (battery == null && temperature == null) return
    Section("This phone") {
        if (battery != null) {
            ValueRow("Battery", if (telemetry.isCharging) "$battery%, charging" else "$battery%")
        }
        if (temperature != null) {
            ValueRow("Battery temperature", "${oneDecimal(temperature)}°C")
        }
    }
}

@Composable
private fun UpdateSection(
    updateState: UpdateUiState,
    versionName: String,
    onCheckUpdates: () -> Unit,
    onUpdateAction: () -> Unit,
) {
    Section("Updates") {
        val detail = when (updateState) {
            UpdateUiState.Idle -> null
            UpdateUiState.Checking -> "Checking for updates"
            UpdateUiState.UpToDate -> "This is the newest version"
            is UpdateUiState.Available -> "Version ${updateState.release.version} is available"
            is UpdateUiState.Downloading -> "Downloading version ${updateState.version}"
            is UpdateUiState.ReadyToInstall ->
                "Version ${updateState.release.version} is ready to install"
            is UpdateUiState.NeedsInstallPermission -> "Allow CamCraft to install apps first"
            is UpdateUiState.Error -> updateState.message
        }
        SettingRow(label = "CamCraft $versionName", detail = detail) {
            when (updateState) {
                is UpdateUiState.Available -> SmallButton("Update", onClick = onUpdateAction)
                is UpdateUiState.ReadyToInstall -> SmallButton("Install", onClick = onUpdateAction)
                is UpdateUiState.NeedsInstallPermission ->
                    SmallButton("Allow", onClick = onUpdateAction)
                else -> SmallButton(
                    text = "Check now",
                    onClick = onCheckUpdates,
                    enabled = updateState !is UpdateUiState.Checking &&
                        updateState !is UpdateUiState.Downloading,
                )
            }
        }
    }
}

@Composable
private fun LicenseSection() {
    var show by rememberSaveable { mutableStateOf(false) }
    Section("Licenses") {
        SettingRow(label = "Inter font", detail = "SIL Open Font License 1.1") {
            SmallButton(if (show) "Hide" else "Show", onClick = { show = !show })
        }
        if (show) {
            val resources = LocalResources.current
            val text = remember(resources) {
                resources.openRawResource(R.raw.ofl_inter).bufferedReader().use { it.readText() }
            }
            BodyText(text)
        }
    }
}

@Composable
private fun BodyText(text: String) {
    Text(
        text = text,
        color = ArtCraftColors.TextSecondary,
        style = MaterialTheme.typography.bodyMedium,
    )
}
