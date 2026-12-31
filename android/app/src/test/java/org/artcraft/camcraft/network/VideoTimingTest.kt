package org.artcraft.camcraft.network

import org.artcraft.camcraft.protocol.PongTiming
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class VideoTimingTest {
    private var nowUs = 50_000_000L
    private var sleptUs = 0L
    private val timing = VideoTiming(
        nanoTime = { nowUs * 1_000 },
        elapsedRealtimeNanos = { (nowUs + sleptUs) * 1_000 },
    )

    /** Sends a frame whose encoding and sending took the given times and ends now. */
    private fun sendFrame(encodeUs: Long, sendUs: Long, ptsOffsetUs: Long = 0) {
        val encodedUs = nowUs - sendUs
        timing.onFrameSent(ptsUs = encodedUs - encodeUs + ptsOffsetUs, encodedNs = encodedUs * 1_000)
    }

    @Test
    fun `averages frames since the previous report`() {
        sendFrame(encodeUs = 20_000, sendUs = 1_000)
        sendFrame(encodeUs = 30_000, sendUs = 3_000)
        assertEquals(PongTiming(nowUs, 25_000, 2_000), timing.takeReport())
        assertNull(timing.takeReport())
    }

    @Test
    fun `nanoTime timestamps are recognized after the phone has slept`() {
        sleptUs = 3_600_000_000
        sendFrame(encodeUs = 20_000, sendUs = 1_000)
        assertEquals(PongTiming(nowUs, 20_000, 1_000), timing.takeReport())
    }

    @Test
    fun `elapsedRealtime timestamps are recognized after the phone has slept`() {
        sleptUs = 3_600_000_000
        sendFrame(encodeUs = 20_000, sendUs = 1_000, ptsOffsetUs = sleptUs)
        assertEquals(PongTiming(nowUs + sleptUs, 20_000, 1_000), timing.takeReport())
    }

    @Test
    fun `timestamps from an unknown clock are not reported`() {
        sendFrame(encodeUs = 20_000, sendUs = 1_000, ptsOffsetUs = 7_000_000)
        sendFrame(encodeUs = 20_000, sendUs = 1_000, ptsOffsetUs = -7_000_000)
        assertNull(timing.takeReport())
    }
}
