package org.artcraft.camcraft.network

import android.os.SystemClock
import org.artcraft.camcraft.protocol.PongTiming

/**
 * Measures how long video frames spend on the phone, for the latency display on the PC.
 *
 * Cameras stamp frames with one of two clocks: `System.nanoTime()`, or `elapsedRealtimeNanos()`,
 * which also counts deep sleep. CameraX does not say which one the encoder receives, so it is
 * detected: a frame cannot be encoded before it was captured, and a timestamp that is ahead of
 * `nanoTime()` must therefore come from the other clock.
 *
 * [onCameraFrame] runs on a camera thread, [onFrameSent] on the video writer thread, and
 * [takeReport] on the packet reader thread.
 */
internal class VideoTiming(
    private val nanoTime: () -> Long = System::nanoTime,
    private val elapsedRealtimeNanos: () -> Long = SystemClock::elapsedRealtimeNanos,
) {
    private var usesElapsedRealtime = false
    private var frames = 0L
    private var encodeSumUs = 0L
    private var sendSumUs = 0L
    private var cameraFrames = 0L
    private var cameraSumUs = 0L

    /** Records that the camera just finished the frame it had stamped with [timestampNs]. */
    @Synchronized
    fun onCameraFrame(timestampNs: Long) {
        var cameraUs = (nanoTime() - timestampNs) / 1_000
        if (cameraUs < 0) cameraUs = (elapsedRealtimeNanos() - timestampNs) / 1_000
        if (cameraUs !in 0..MAX_ENCODE_US) return
        cameraFrames++
        cameraSumUs += cameraUs
    }

    /** Records a frame that was captured at [ptsUs], encoded at [encodedNs] (`nanoTime`), and just sent. */
    @Synchronized
    fun onFrameSent(ptsUs: Long, encodedNs: Long) {
        val now = nanoTime()
        var encodeUs = encodedNs / 1_000 - ptsUs
        val elapsedRealtime = encodeUs < 0
        if (elapsedRealtime) {
            encodeUs += (elapsedRealtimeNanos() - now) / 1_000
        }
        // Neither clock fits: report nothing rather than something wrong.
        if (encodeUs !in 0..MAX_ENCODE_US) return
        usesElapsedRealtime = elapsedRealtime
        frames++
        encodeSumUs += encodeUs
        sendSumUs += (now - encodedNs) / 1_000
    }

    /** Current video clock and averages since the previous report, or `null` if no frame was sent. */
    @Synchronized
    fun takeReport(): PongTiming? {
        if (frames == 0L) return null
        val untilEncodedUs = encodeSumUs / frames
        val cameraUs = if (cameraFrames == 0L) 0 else minOf(cameraSumUs / cameraFrames, untilEncodedUs)
        val report = PongTiming(
            clockUs = (if (usesElapsedRealtime) elapsedRealtimeNanos() else nanoTime()) / 1_000,
            cameraUs = cameraUs.toInt(),
            encodeUs = (untilEncodedUs - cameraUs).toInt(),
            sendUs = (sendSumUs / frames).coerceIn(0, Int.MAX_VALUE.toLong()).toInt(),
        )
        frames = 0
        encodeSumUs = 0
        sendSumUs = 0
        cameraFrames = 0
        cameraSumUs = 0
        return report
    }

    private companion object {
        const val MAX_ENCODE_US = 5_000_000L
    }
}
