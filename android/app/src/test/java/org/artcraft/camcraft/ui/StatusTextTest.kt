package org.artcraft.camcraft.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import org.artcraft.camcraft.network.CamCraftStreamService
import org.artcraft.camcraft.network.StreamConnectionStatus
import org.artcraft.camcraft.network.StreamServiceState
import org.artcraft.camcraft.ui.theme.ArtCraftColors
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class StatusTextTest {

    @Test
    fun headerNamesTheConnection() {
        val live = StreamServiceState(status = StreamConnectionStatus.CONNECTED)
        fun detail(address: String) = statusText(live.copy(clientAddress = address)).detail

        assertEquals("USB, 1080p at 60 fps", detail(CamCraftStreamService.USB_CLIENT_LABEL))
        assertEquals("USB, 1080p at 60 fps", detail("127.0.0.1"))
        assertEquals("Wi-Fi, 1080p at 60 fps", detail("192.168.1.55"))
    }

    @Test
    fun headerSaysHowToReachThePhoneWhileWaiting() {
        val waiting = StreamServiceState(status = StreamConnectionStatus.LISTENING)
        assertEquals("USB only, Wi-Fi is off", statusText(waiting).detail)
        assertEquals(
            "USB or Wi-Fi, 192.168.1.42",
            statusText(waiting.copy(localIpAddress = "192.168.1.42")).detail,
        )
    }

    @Test
    fun headerTellsAStartErrorFromAVideoError() {
        val error = StreamServiceState(status = StreamConnectionStatus.ERROR)
        assertEquals("Could not start", statusText(error).title)
        assertEquals("Video stopped", statusText(error.copy(hasActiveSession = true)).title)
    }

    @Test
    fun deviceNoticesAppearOnlyWhenTheyMatter() {
        fun notices(battery: Int?, temperature: Float?, charging: Boolean = false) =
            deviceNotices(DeviceTelemetry(battery, temperature, charging))

        assertEquals(emptyList<Notice>(), deviceNotices(null))
        assertEquals(emptyList<Notice>(), notices(null, null))
        assertEquals(emptyList<Notice>(), notices(21, 39.9f))
        assertEquals(emptyList<Notice>(), notices(5, 30f, charging = true))
        assertEquals(
            listOf(
                Notice("Phone is warm, 40°C", NoticeLevel.Warning),
                Notice("Battery is low, 20%", NoticeLevel.Warning),
            ),
            notices(20, 40f),
        )
        assertEquals(
            listOf(Notice("Phone is hot, 44°C", NoticeLevel.Danger)),
            notices(80, 44f),
        )
    }

    @Test
    fun lowFrameRateIsReportedOnlyWhileLive() {
        val live = StreamServiceState(status = StreamConnectionStatus.CONNECTED, currentFps = 41f)
        assertTrue(isFrameRateLow(live))
        assertEquals("Sending 41 of 60 fps", frameRateNotice(live).text)
        assertFalse(isFrameRateLow(live.copy(currentFps = 52f)))
        // Zero means that nothing was measured yet.
        assertFalse(isFrameRateLow(live.copy(currentFps = 0f)))
        assertFalse(isFrameRateLow(live.copy(status = StreamConnectionStatus.LISTENING)))
    }

    @Test
    fun textIsReadableOnEveryBackground() {
        val c = ArtCraftColors
        val pairs = listOf(
            c.Text to c.Stage, c.Text to c.Panel, c.Text to c.Sheet, c.Text to c.Control,
            c.TextSecondary to c.Stage, c.TextSecondary to c.Panel, c.TextSecondary to c.Sheet,
            c.TextSecondary to c.DangerSurface, c.Text to c.DangerSurface,
            c.OnAccent to c.Accent, c.Accent to c.Control, c.Danger to c.Control,
            c.Danger to c.DangerSurface, c.Danger to c.Stage, c.Warning to c.Stage,
        )
        for ((text, background) in pairs) {
            assertTrue("$text on $background", contrast(text, background) >= 4.5f)
        }
    }

    private fun contrast(a: Color, b: Color): Float {
        val (dark, light) = listOf(a.luminance(), b.luminance()).sorted()
        return (light + 0.05f) / (dark + 0.05f)
    }
}
