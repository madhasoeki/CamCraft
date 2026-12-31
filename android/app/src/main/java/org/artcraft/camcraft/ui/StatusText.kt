package org.artcraft.camcraft.ui

import java.util.Locale
import kotlin.math.roundToInt
import org.artcraft.camcraft.network.CamCraftStreamService
import org.artcraft.camcraft.network.StreamConnectionStatus
import org.artcraft.camcraft.network.StreamServiceState
import org.artcraft.camcraft.update.ReleaseUpdateInfo

internal data class StatusText(val title: String, val detail: String)

/** Says in the header what the app is doing. */
internal fun statusText(state: StreamServiceState): StatusText = when (state.status) {
    StreamConnectionStatus.STOPPED -> StatusText("Ready to start", videoText(state))
    StreamConnectionStatus.LISTENING -> StatusText(
        title = "Waiting for your PC",
        // The port is in the settings. It does not fit here.
        detail = if (state.wifiEndpoint != null) {
            "USB or Wi-Fi, ${state.localIpAddress}"
        } else {
            "USB only, Wi-Fi is off"
        },
    )
    StreamConnectionStatus.CONNECTED -> StatusText(
        title = "Live to your PC",
        detail = "${connectionName(state.clientAddress)}, ${videoText(state)}",
    )
    StreamConnectionStatus.ERROR -> if (state.hasActiveSession) {
        StatusText("Video stopped", "Still connected to your PC")
    } else {
        StatusText("Could not start", "Tap Start to try again")
    }
}

/** `adb forward` reaches the phone as a local connection. */
internal fun connectionName(clientAddress: String?): String = when (clientAddress) {
    CamCraftStreamService.USB_CLIENT_LABEL, "127.0.0.1" -> "USB"
    else -> "Wi-Fi"
}

internal fun videoText(state: StreamServiceState): String {
    val active = state.activeState
    val resolution = when (active.height) {
        2160 -> "4K"
        1080 -> "1080p"
        720 -> "720p"
        else -> "${active.width}x${active.height}"
    }
    return "$resolution at ${active.fps} fps"
}

internal enum class NoticeLevel { Warning, Danger }

internal data class Notice(val text: String, val level: NoticeLevel)

private const val WARM_C = 40f
private const val HOT_C = 44f
private const val LOW_BATTERY_PCT = 20

/** Battery and temperature, only while they need attention. */
internal fun deviceNotices(telemetry: DeviceTelemetry?): List<Notice> = buildList {
    val temperature = telemetry?.temperatureC
    if (temperature != null && temperature >= WARM_C) {
        val hot = temperature >= HOT_C
        val word = if (hot) "hot" else "warm"
        val level = if (hot) NoticeLevel.Danger else NoticeLevel.Warning
        add(Notice("Phone is $word, ${temperature.roundToInt()}°C", level))
    }
    val battery = telemetry?.batteryPct
    if (battery != null && battery <= LOW_BATTERY_PCT && !telemetry.isCharging) {
        add(Notice("Battery is low, $battery%", NoticeLevel.Warning))
    }
}

/** The camera delivers clearly fewer frames than chosen, for example in a dark room. */
internal fun isFrameRateLow(state: StreamServiceState): Boolean =
    state.status == StreamConnectionStatus.CONNECTED &&
        state.currentFps > 0f &&
        state.currentFps < state.activeState.fps * 0.85f

internal fun frameRateNotice(state: StreamServiceState): Notice = Notice(
    text = "Sending ${state.currentFps.roundToInt()} of ${state.activeState.fps} fps",
    level = NoticeLevel.Warning,
)

internal fun oneDecimal(value: Float): String = String.format(Locale.US, "%.1f", value)

internal fun formatReadyToInstallDetail(release: ReleaseUpdateInfo): String =
    if (release.checksumsUrl != null) {
        "The download is verified."
    } else {
        "The download is complete."
    }
