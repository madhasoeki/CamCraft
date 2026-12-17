package org.artcraft.camcraft.network

import android.Manifest
import android.app.ActivityManager
import android.content.Context
import android.content.Intent
import android.hardware.usb.UsbManager
import androidx.activity.ComponentActivity
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class UsbOnlyStreamServiceInstrumentedTest {
    @get:Rule
    val activityRule = createAndroidComposeRule<ComponentActivity>()

    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context: Context get() = instrumentation.targetContext
    private var serviceStartedByTest = false

    @Before
    fun prepareForegroundService() {
        val usbManager = context.getSystemService(UsbManager::class.java)
        assumeTrue("Run without a USB accessory attached", usbManager?.accessoryList.isNullOrEmpty())
        instrumentation.uiAutomation.grantRuntimePermission(context.packageName, Manifest.permission.CAMERA)
        assertFalse("The stream service should be idle before the test", isServiceStarted())
    }

    @After
    fun stopStreamService() {
        if (!serviceStartedByTest) return
        context.stopService(serviceIntent())
        activityRule.waitUntil(timeoutMillis = 5_000) { !isServiceStarted() }
        instrumentation.waitForIdleSync()
    }

    @Test
    fun usbStartWithoutAccessoryStopsTheIdleService() {
        activityRule.runOnIdle {
            startService(CamCraftStreamService.ACTION_START_USB_ACCESSORY)
        }

        activityRule.waitUntil(timeoutMillis = 5_000) { !isServiceStarted() }
        val state = CamCraftStreamService.serviceState.value
        assertEquals(StreamConnectionStatus.STOPPED, state.status)
        assertFalse(state.mdnsRegistered)
    }

    @Test
    fun pendingWifiStartSurvivesIdleUsbCleanup() {
        activityRule.runOnIdle {
            // Queue both starts before the main thread can handle the USB command.
            startService(CamCraftStreamService.ACTION_START_USB_ACCESSORY)
            startService(CamCraftStreamService.ACTION_START)
        }

        activityRule.waitUntil(timeoutMillis = 5_000) {
            CamCraftStreamService.serviceState.value.status == StreamConnectionStatus.LISTENING
        }
    }

    private fun startService(action: String) {
        assertNotNull(context.startForegroundService(serviceIntent(action)))
        serviceStartedByTest = true
    }

    private fun serviceIntent(action: String? = null) =
        Intent(context, CamCraftStreamService::class.java).setAction(action)

    @Suppress("DEPRECATION") // Android still exposes the calling app's own services.
    private fun isServiceStarted(): Boolean {
        val manager = context.getSystemService(ActivityManager::class.java)!!
        return manager.getRunningServices(Int.MAX_VALUE).any {
            it.service == serviceIntent().component && it.started
        }
    }
}
