package org.artcraft.camcraft.ui

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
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
    fun waitingScreenLeadsToTheAddressOfThisPhone() {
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

        composeRule.onNodeWithText("USB or Wi-Fi, 192.168.1.42").assertIsDisplayed()
        composeRule.onNodeWithText("PC cannot find this phone?").performClick()
        composeRule.onNodeWithText("192.168.1.42:9876").assertIsDisplayed()
        composeRule.onNodeWithText("Copy").performClick()
        composeRule.onNodeWithContentDescription("QR code with the address of this phone")
            .performScrollTo()
            .assertIsDisplayed()
        composeRule.onNodeWithContentDescription("Back").performClick()
        composeRule.onNodeWithText("Waiting for your PC").assertIsDisplayed()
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

        composeRule.onNodeWithContentDescription("Settings").performClick()
        composeRule.onNodeWithText("Remove").performScrollTo().performClick()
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

        composeRule.onNodeWithText("Start").assertIsDisplayed().performClick()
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
