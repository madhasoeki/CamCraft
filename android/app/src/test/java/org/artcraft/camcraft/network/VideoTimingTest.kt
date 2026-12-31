package org.artcraft.camcraft.network

import org.artcraft.camcraft.protocol.PongTiming
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class VideoTimingTest {
    private var nowUs = 50_000_000L
    private var sleptUs = 0L
    private var lastPtsUs = 0L
    private val timing = VideoTiming(
        nanoTime = { nowUs * 1_000 },
        elapsedRealtimeNanos = { (nowUs + sleptUs) * 1_000 },
    )

    /** A report that ends with the frame sent last. */
    private fun report(
        cameraUs: Int,
        encodeUs: Int,
        sendUs: Int,
        frames: Int = 1,
        firstPtsUs: Long = lastPtsUs,
        clockUs: Long = nowUs,
    ) = PongTiming(clockUs, firstPtsUs, lastPtsUs, frames, cameraUs, encodeUs, sendUs)

    /** Sends a frame whose encoding and sending took the given times and ends now. */
    private fun sendFrame(encodeUs: Long, sendUs: Long, ptsOffsetUs: Long = 0) {
        val encodedUs = nowUs - sendUs
        lastPtsUs = encodedUs - encodeUs + ptsOffsetUs
        timing.onFrameSent(ptsUs = lastPtsUs, encodedNs = encodedUs * 1_000)
    }

    @Test
    fun `averages frames since the previous report`() {
        sendFrame(encodeUs = 20_000, sendUs = 1_000)
        val first = lastPtsUs
        nowUs += 16_667
        sendFrame(encodeUs = 30_000, sendUs = 3_000)
        assertEquals(report(0, 25_000, 2_000, frames = 2, firstPtsUs = first), timing.takeReport())
        assertNull(timing.takeReport())
    }

    @Test
    fun `nanoTime timestamps are recognized after the phone has slept`() {
        sleptUs = 3_600_000_000
        sendFrame(encodeUs = 20_000, sendUs = 1_000)
        assertEquals(report(0, 20_000, 1_000), timing.takeReport())
    }

    @Test
    fun `elapsedRealtime timestamps are recognized after the phone has slept`() {
        sleptUs = 3_600_000_000
        sendFrame(encodeUs = 20_000, sendUs = 1_000, ptsOffsetUs = sleptUs)
        assertEquals(report(0, 20_000, 1_000, clockUs = nowUs + sleptUs), timing.takeReport())
    }

    @Test
    fun `timestamps from an unknown clock are not reported`() {
        sendFrame(encodeUs = 20_000, sendUs = 1_000, ptsOffsetUs = 7_000_000)
        sendFrame(encodeUs = 20_000, sendUs = 1_000, ptsOffsetUs = -7_000_000)
        assertNull(timing.takeReport())
    }

    /** The camera finishes a frame [cameraUs] after capture; it is sent 31 ms later. */
    private fun captureAndSend(cameraUs: Long, cameraOffsetUs: Long = 0, ptsOffsetUs: Long = 0) {
        timing.onCameraFrame((nowUs - cameraUs + cameraOffsetUs) * 1_000)
        nowUs += 31_000
        sendFrame(encodeUs = cameraUs + 30_000, sendUs = 1_000, ptsOffsetUs = ptsOffsetUs)
    }

    @Test
    fun `camera time is separated from encoding`() {
        captureAndSend(cameraUs = 60_000)
        val first = lastPtsUs
        captureAndSend(cameraUs = 62_000)
        assertEquals(report(61_000, 30_000, 1_000, frames = 2, firstPtsUs = first), timing.takeReport())
    }

    @Test
    fun `camera timestamps that only match after an approximate clock conversion are unknown`() {
        sleptUs = 3_600_000_000
        captureAndSend(cameraUs = 60_000, cameraOffsetUs = sleptUs + 40)
        assertEquals(report(0, 90_000, 1_000), timing.takeReport())
        captureAndSend(cameraUs = 60_000, ptsOffsetUs = sleptUs)
        assertEquals(report(0, 90_000, 1_000, clockUs = nowUs + sleptUs), timing.takeReport())
    }

    @Test
    fun `camera time is separated when the encoder preserves the elapsed realtime timestamp`() {
        sleptUs = 3_600_000_000
        captureAndSend(cameraUs = 60_000, cameraOffsetUs = sleptUs, ptsOffsetUs = sleptUs)
        assertEquals(report(60_000, 30_000, 1_000, clockUs = nowUs + sleptUs), timing.takeReport())
    }

    @Test
    fun `a nearby sensor timestamp does not identify the sent frame`() {
        captureAndSend(cameraUs = 60_000, cameraOffsetUs = 40)
        assertEquals(report(0, 90_000, 1_000), timing.takeReport())
    }

    @Test
    fun `camera frames that were not sent do not count`() {
        timing.onCameraFrame((nowUs - 200_000) * 1_000)
        nowUs += 16_667
        captureAndSend(cameraUs = 60_000)
        timing.onCameraFrame((nowUs - 100_000) * 1_000)
        assertEquals(report(60_000, 30_000, 1_000), timing.takeReport())
    }

    @Test
    fun `camera time is unknown unless every frame has one`() {
        captureAndSend(cameraUs = 60_000)
        val first = lastPtsUs
        nowUs += 16_667
        sendFrame(encodeUs = 90_000, sendUs = 1_000)
        assertEquals(report(0, 90_000, 1_000, frames = 2, firstPtsUs = first), timing.takeReport())
    }

    @Test
    fun `camera time never exceeds the time until the frame was encoded`() {
        sendFrame(encodeUs = 90_000, sendUs = 1_000)
        timing.takeReport()
        val captured = lastPtsUs
        timing.onCameraFrame(captured * 1_000)
        timing.onFrameSent(ptsUs = captured, encodedNs = (captured + 90_000) * 1_000)
        assertEquals(report(90_000, 0, 1_000), timing.takeReport())
    }

    @Test
    fun `a report does not span a frame that was left out`() {
        sleptUs = 3_600_000_000
        sendFrame(encodeUs = 90_000, sendUs = 1_000)
        nowUs += 16_667
        sendFrame(encodeUs = 90_000, sendUs = 1_000, ptsOffsetUs = -9_000_000)
        nowUs += 16_667
        sendFrame(encodeUs = 50_000, sendUs = 1_000)
        assertEquals(report(0, 50_000, 1_000), timing.takeReport())
    }

    @Test
    fun `frames that fit both clocks are left out`() {
        sleptUs = 50_000
        timing.onCameraFrame((nowUs - 10_000) * 1_000)
        sendFrame(encodeUs = 90_000, sendUs = 1_000, ptsOffsetUs = sleptUs)
        sendFrame(encodeUs = 90_000, sendUs = 1_000)
        assertNull(timing.takeReport())
    }

    @Test
    fun `clocks that are effectively equal are still reported`() {
        sleptUs = 400
        sendFrame(encodeUs = 90_000, sendUs = 1_000)
        assertEquals(report(0, 90_000, 1_000), timing.takeReport())
    }

    @Test
    fun `a report never mixes two clocks`() {
        sleptUs = 3_600_000_000
        sendFrame(encodeUs = 90_000, sendUs = 1_000)
        sendFrame(encodeUs = 30_000, sendUs = 1_000, ptsOffsetUs = sleptUs)
        assertEquals(report(0, 30_000, 1_000, clockUs = nowUs + sleptUs), timing.takeReport())
    }
}
