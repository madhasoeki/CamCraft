package org.artcraft.camcraft.ui

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.util.concurrent.atomic.AtomicInteger
import org.artcraft.camcraft.camera.CameraEnumerator
import org.artcraft.camcraft.network.PairedDesktop
import org.artcraft.camcraft.network.StreamConnectionStatus
import org.artcraft.camcraft.network.StreamServiceState
import org.artcraft.camcraft.ui.components.PairingRequestDialog
import org.artcraft.camcraft.ui.theme.CamCraftTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class CamCraftScreenInstrumentedTest {

    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun listeningStateDisplaysWifiEndpointAndOpensPairingQrDialog() {
        composeRule.setContent {
            CamCraftTheme {
                CamCraftScreen(
                    state = StreamServiceState(
                        status = StreamConnectionStatus.LISTENING,
                        localIpAddress = "192.168.1.42",
                    ),
                    onToggleServer = {},
                )
            }
        }

        // Shown both in the header and in the large card.
        val endpoints = composeRule.onAllNodesWithText("192.168.1.42:9876").assertCountEquals(2)
        endpoints[0].assertIsDisplayed()
        endpoints[1].assertIsDisplayed()
        composeRule.onNodeWithText("Show Pairing QR Code").assertIsDisplayed().performClick()
        composeRule.onNodeWithText("Wi-Fi Pairing QR Code").assertIsDisplayed()
        composeRule.onNodeWithText("camcraft://192.168.1.42:9876", substring = true)
            .assertIsDisplayed()
    }

    @Test
    fun pairingDialogShowsCodeAndReportsTheAnswer() {
        val answers = mutableListOf<Boolean>()
        composeRule.setContent {
            CamCraftTheme {
                PairingRequestDialog(
                    clientName = "fedora",
                    address = "192.168.1.7",
                    code = "0427",
                    onAnswer = { answers += it },
                )
            }
        }

        composeRule.onNodeWithText("0427").assertIsDisplayed()
        composeRule.onNodeWithText("fedora", substring = true).assertIsDisplayed()
        composeRule.onNodeWithText("Allow").performClick()
        composeRule.onNodeWithText("Deny").performClick()
        assertEquals(listOf(true, false), answers)
    }

    @Test
    fun approvedPcCanBeRemoved() {
        val desktop = PairedDesktop(publicKey = "04abcdef", name = "fedora")
        val removed = mutableListOf<PairedDesktop>()
        composeRule.setContent {
            CamCraftTheme {
                CamCraftScreen(
                    state = StreamServiceState(status = StreamConnectionStatus.STOPPED),
                    onToggleServer = {},
                    pairedDesktops = listOf(desktop),
                    onForgetDesktop = { removed += it },
                )
            }
        }

        composeRule.onNodeWithText("PCs 1").performClick()
        composeRule.onNodeWithText("Remove").performClick()
        assertEquals(listOf(desktop), removed)
    }

    @Test
    fun serverButtonTogglesLabelAndInvokesCallback() {
        val clicks = AtomicInteger(0)
        composeRule.setContent {
            CamCraftTheme {
                CamCraftScreen(
                    state = StreamServiceState(
                        status = StreamConnectionStatus.STOPPED,
                    ),
                    onToggleServer = { clicks.incrementAndGet() },
                )
            }
        }

        composeRule.onNodeWithText("Start Server").assertIsDisplayed().performClick()
        assertEquals(1, clicks.get())
    }

    @Test
    fun oledSaverOverlayDisplaysEndpointStatus() {
        composeRule.setContent {
            CamCraftTheme {
                OledSaverOverlay(
                    state = StreamServiceState(
                        status = StreamConnectionStatus.LISTENING,
                        localIpAddress = "192.168.1.42",
                    ),
                    onExit = {},
                )
            }
        }

        composeRule.onNodeWithText("192.168.1.42:9876", substring = true).assertIsDisplayed()
    }

    @Test
    fun cameraEnumeratorReturnsValidListOnDeviceContext() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val cameras = CameraEnumerator.enumerateCameras(context)
        assertTrue(cameras.isNotEmpty())
    }
}
