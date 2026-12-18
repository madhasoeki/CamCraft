package org.artcraft.camcraft.network

import android.content.Context
import android.net.wifi.WifiManager
import android.util.Log

/**
 * Keeps the Wi-Fi radio out of power-save while a PC receiver is streaming over the LAN.
 *
 * Holds two locks together:
 * - [WifiManager.WIFI_MODE_FULL_LOW_LATENCY]: lowest latency, but Android only honours it while
 *   the app is in the foreground and the screen is on (e.g. with OLED Saver showing).
 * - [WifiManager.WIFI_MODE_FULL_HIGH_PERF]: disables Wi-Fi power save, covering the case where the
 *   low-latency lock is not effective.
 *
 * Every LAN connection calls [acquire] once and [release] once; the radio locks are held while
 * at least one connection holds them, so an old connection closing cannot drop the locks of a
 * newer one. [releaseAll] drops them unconditionally (service teardown). Requires the
 * `android.permission.WAKE_LOCK` manifest permission.
 */
class WifiStreamingLock(context: Context) {

    private val wifiManager =
        context.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager

    private val locks: List<WifiManager.WifiLock> = buildLocks()

    private var holders = 0

    private fun buildLocks(): List<WifiManager.WifiLock> {
        val manager = wifiManager ?: return emptyList()
        return listOfNotNull(
            createLock(manager, WifiManager.WIFI_MODE_FULL_LOW_LATENCY, "$TAG:low-latency"),
            @Suppress("DEPRECATION")
            createLock(manager, WifiManager.WIFI_MODE_FULL_HIGH_PERF, "$TAG:high-perf"),
        )
    }

    private fun createLock(manager: WifiManager, mode: Int, tag: String): WifiManager.WifiLock? =
        try {
            manager.createWifiLock(mode, tag).apply { setReferenceCounted(false) }
        } catch (e: RuntimeException) {
            Log.w(TAG, "Could not create Wi-Fi lock $tag: ${e.message}")
            null
        }

    /** Registers one holder; the radio locks are acquired when the first holder arrives. */
    @Synchronized
    fun acquire() {
        holders++
        if (holders == 1) acquireLocks()
    }

    /** Unregisters one holder; the radio locks are released when the last holder leaves. */
    @Synchronized
    fun release() {
        if (holders == 0) return
        holders--
        if (holders == 0) releaseLocks()
    }

    /** Drops every holder and releases the radio locks. Safe to call when nothing is held. */
    @Synchronized
    fun releaseAll() {
        holders = 0
        releaseLocks()
    }

    private fun acquireLocks() {
        for (lock in locks) {
            try {
                if (!lock.isHeld) lock.acquire()
            } catch (e: RuntimeException) {
                Log.w(TAG, "Failed to acquire Wi-Fi lock: ${e.message}")
            }
        }
        Log.i(TAG, "Wi-Fi streaming locks acquired (${locks.count { it.isHeld }}/${locks.size})")
    }

    private fun releaseLocks() {
        var released = 0
        for (lock in locks) {
            try {
                if (lock.isHeld) {
                    lock.release()
                    released++
                }
            } catch (e: RuntimeException) {
                Log.w(TAG, "Failed to release Wi-Fi lock: ${e.message}")
            }
        }
        if (released > 0) Log.i(TAG, "Wi-Fi streaming locks released")
    }

    private companion object {
        const val TAG = "CamCraftWifiLock"
    }
}
