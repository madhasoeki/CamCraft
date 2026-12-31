package org.artcraft.camcraft.ui

import androidx.camera.core.MeteringPoint
import androidx.camera.view.PreviewView
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import kotlinx.coroutines.delay
import org.artcraft.camcraft.R
import org.artcraft.camcraft.network.StreamConnectionStatus
import org.artcraft.camcraft.network.StreamServiceState
import org.artcraft.camcraft.ui.components.CamCraftIcons
import org.artcraft.camcraft.ui.components.SmallButton
import org.artcraft.camcraft.ui.theme.ArtCraftColors

/** The camera picture while live, otherwise what to do next. */
@Composable
internal fun CameraStage(
    state: StreamServiceState,
    showViewfinder: Boolean,
    telemetry: DeviceTelemetry?,
    onAttachPreview: (PreviewView) -> Unit,
    onDetachPreview: () -> Unit,
    onTapToFocus: (MeteringPoint) -> Unit,
    onOpenSettings: () -> Unit,
    modifier: Modifier = Modifier,
) {
    var showGrid by rememberSaveable { mutableStateOf(false) }

    Box(
        modifier = modifier.background(ArtCraftColors.Stage),
        contentAlignment = Alignment.Center,
    ) {
        when (state.status) {
            StreamConnectionStatus.CONNECTED -> {
                if (showViewfinder) {
                    Viewfinder(showGrid, onAttachPreview, onDetachPreview, onTapToFocus)
                    GridButton(
                        checked = showGrid,
                        onToggle = { showGrid = !showGrid },
                        modifier = Modifier
                            .align(Alignment.TopEnd)
                            .padding(8.dp),
                    )
                }
                Notices(
                    state = state,
                    telemetry = telemetry,
                    modifier = Modifier
                        .align(Alignment.TopStart)
                        .padding(start = 12.dp, top = 12.dp, end = 64.dp),
                )
            }
            StreamConnectionStatus.LISTENING -> StageMessage(
                title = "Connect on your PC",
                text = if (state.wifiEndpoint != null) {
                    "Open CamCraft on the PC. Plug in the USB cable, or choose this phone " +
                        "on the same Wi-Fi."
                } else {
                    "Open CamCraft on the PC and plug in the USB cable. To connect without a " +
                        "cable, join a Wi-Fi network first."
                },
            ) {
                if (state.wifiEndpoint != null) {
                    SmallButton("PC cannot find this phone?", onClick = onOpenSettings)
                }
            }
            StreamConnectionStatus.STOPPED -> StageMessage(
                title = "Use this phone as a webcam",
                text = "Tap Start, then connect from CamCraft on your PC.",
                showLogo = true,
            )
            StreamConnectionStatus.ERROR -> StageMessage(
                title = if (state.hasActiveSession) {
                    "The camera is not available"
                } else {
                    "CamCraft could not start"
                },
                text = state.errorMessage ?: "The reason is unknown.",
                titleColor = ArtCraftColors.Danger,
            )
        }
    }
}

@Composable
private fun StageMessage(
    title: String,
    text: String,
    titleColor: Color = ArtCraftColors.Text,
    showLogo: Boolean = false,
    action: @Composable () -> Unit = {},
) {
    Column(
        modifier = Modifier
            .verticalScroll(rememberScrollState())
            .padding(24.dp)
            .widthIn(max = 320.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (showLogo) {
            Image(
                painter = painterResource(id = R.drawable.camcraft_logo),
                contentDescription = null,
                modifier = Modifier
                    .padding(bottom = 8.dp)
                    .size(96.dp),
            )
        }
        Text(
            text = title,
            color = titleColor,
            style = MaterialTheme.typography.titleLarge,
            textAlign = TextAlign.Center,
        )
        Text(
            text = text,
            color = ArtCraftColors.TextSecondary,
            // Lines of similar length, without a single word on the last one.
            style = MaterialTheme.typography.bodyMedium.copy(lineBreak = LineBreak.Heading),
            textAlign = TextAlign.Center,
            modifier = Modifier.padding(bottom = 8.dp),
        )
        action()
    }
}

@Composable
private fun Notices(
    state: StreamServiceState,
    telemetry: DeviceTelemetry?,
    modifier: Modifier = Modifier,
) {
    // Every start and every lens change is slow for a moment.
    val slow = isFrameRateLow(state)
    var slowForLong by remember { mutableStateOf(false) }
    LaunchedEffect(slow) {
        slowForLong = false
        if (slow) {
            delay(3_000L)
            slowForLong = true
        }
    }
    val notices = deviceNotices(telemetry) +
        listOfNotNull(if (slow && slowForLong) frameRateNotice(state) else null)

    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        notices.forEach { notice ->
            Surface(
                color = ArtCraftColors.Stage.copy(alpha = 0.85f),
                contentColor = when (notice.level) {
                    NoticeLevel.Warning -> ArtCraftColors.Warning
                    NoticeLevel.Danger -> ArtCraftColors.Danger
                },
                shape = RoundedCornerShape(8.dp),
            ) {
                Text(
                    text = notice.text,
                    style = MaterialTheme.typography.titleSmall,
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                )
            }
        }
    }
}

@Composable
private fun GridButton(checked: Boolean, onToggle: () -> Unit, modifier: Modifier = Modifier) {
    Surface(
        onClick = onToggle,
        color = ArtCraftColors.Stage.copy(alpha = 0.75f),
        contentColor = if (checked) ArtCraftColors.Accent else ArtCraftColors.Text,
        shape = RoundedCornerShape(12.dp),
        modifier = modifier
            .size(48.dp)
            .semantics {
                role = Role.Switch
                contentDescription = "Grid"
                stateDescription = if (checked) "On" else "Off"
            },
    ) {
        Box(contentAlignment = Alignment.Center) {
            Icon(CamCraftIcons.GridOn, contentDescription = null, modifier = Modifier.size(22.dp))
        }
    }
}

@Composable
private fun Viewfinder(
    showGrid: Boolean,
    onAttachPreview: (PreviewView) -> Unit,
    onDetachPreview: () -> Unit,
    onTapToFocus: (MeteringPoint) -> Unit,
) {
    var previewViewRef by remember { mutableStateOf<PreviewView?>(null) }
    var focusRingOffset by remember { mutableStateOf<Offset?>(null) }
    var focusRingSequence by remember { mutableIntStateOf(0) }

    LaunchedEffect(focusRingSequence) {
        if (focusRingSequence > 0) {
            delay(1_100L)
            focusRingOffset = null
        }
    }

    DisposableEffect(Unit) {
        onDispose {
            previewViewRef = null
            onDetachPreview()
        }
    }

    // FILL_CENTER makes the picture larger than this box. Unclipped, it covers the header and controls.
    Box(
        modifier = Modifier
            .fillMaxSize()
            .clipToBounds(),
    ) {
        AndroidView(
            factory = { context ->
                PreviewView(context).apply {
                    scaleType = PreviewView.ScaleType.FILL_CENTER
                    implementationMode = PreviewView.ImplementationMode.PERFORMANCE
                    previewViewRef = this
                    onAttachPreview(this)
                }
            },
            modifier = Modifier
                .fillMaxSize()
                .pointerInput(onTapToFocus) {
                    detectTapGestures { offset ->
                        val view = previewViewRef ?: return@detectTapGestures
                        val point = view.meteringPointFactory.createPoint(offset.x, offset.y)
                        focusRingOffset = offset
                        focusRingSequence++
                        onTapToFocus(point)
                    }
                },
        )

        if (showGrid) {
            GridLines(modifier = Modifier.fillMaxSize())
        }

        focusRingOffset?.let { center ->
            Canvas(modifier = Modifier.fillMaxSize()) {
                val side = 56.dp.toPx()
                drawRoundRect(
                    color = ArtCraftColors.Accent,
                    topLeft = center - Offset(side / 2f, side / 2f),
                    size = Size(side, side),
                    cornerRadius = CornerRadius(8.dp.toPx()),
                    style = Stroke(width = 2.dp.toPx()),
                )
            }
        }
    }
}

@Composable
private fun GridLines(modifier: Modifier = Modifier) {
    Canvas(modifier = modifier) {
        val stroke = 1.dp.toPx()
        val color = Color.White.copy(alpha = 0.3f)
        for (i in 1..2) {
            val x = size.width * i / 3f
            drawLine(color, Offset(x, 0f), Offset(x, size.height), stroke)
            val y = size.height * i / 3f
            drawLine(color, Offset(0f, y), Offset(size.width, y), stroke)
        }
    }
}
