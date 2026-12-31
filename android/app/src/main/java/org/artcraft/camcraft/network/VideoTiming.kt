package org.artcraft.camcraft.network

import android.os.SystemClock
import org.artcraft.camcraft.protocol.PongTiming

/**
 * Measures how long video frames spend on the phone, for the latency display on the PC.
 *
 * Cameras stamp frames with one of two clocks: `System.nanoTime()`, or `elapsedRealtimeNanos()`,
 * which also counts deep sleep. CameraX does not say which one the encoder receives, so it is
 * detected from which clock gives a plausible age. If both do, the frame is left out.
 *
 * [onCameraFrame] runs on a camera thread, [onFrameSent] on the video writer thread, and
 * [takeReport] on the packet reader thread.
 */
internal class VideoTiming(
    private val nanoTime: () -> Long = System::nanoTime,
    private val elapsedRealtimeNanos: () -> Long = SystemClock::elapsedRealtimeNanos,
) {
    private var usesElapsedRealtime = false
    private var firstPtsUs = 0L
    private var lastPtsUs = 0L
    private var frames = 0
    private var encodeSumUs = 0L
    private var sendSumUs = 0L
    private var cameraFrames = 0
    private var cameraSumUs = 0L

    // Ring buffer of finished camera frames: capture time by `nanoTime`, and how long they took.
    private val capturedAtUs = LongArray(CAMERA_FRAMES) { Long.MIN_VALUE }
    private val cameraTimeUs = LongArray(CAMERA_FRAMES)
    private var nextCameraFrame = 0

    /** Records that the camera just finished the frame it had stamped with [timestampNs]. */
    @Synchronized
    fun onCameraFrame(timestampNs: Long) {
        val nowNs = nanoTime()
        val nowUs = nowNs / 1_000
        val age = frameAge(nowUs - timestampNs / 1_000, sleptUs(nowNs)) ?: return
        capturedAtUs[nextCameraFrame] = nowUs - age
        cameraTimeUs[nextCameraFrame] = age
        nextCameraFrame = (nextCameraFrame + 1) % CAMERA_FRAMES
    }

    /** Records a frame that was captured at [ptsUs], encoded at [encodedNs] (`nanoTime`), and just sent. */
    @Synchronized
    fun onFrameSent(ptsUs: Long, encodedNs: Long) {
        val now = nanoTime()
        val nanoTimeAge = encodedNs / 1_000 - ptsUs
        val encodeUs = frameAge(nanoTimeAge, sleptUs(now))
        if (encodeUs == null) {
            // A report covers every frame between its first and last, so it must not span this one.
            clear()
            return
        }
        val elapsedRealtime = encodeUs != nanoTimeAge
        if (elapsedRealtime != usesElapsedRealtime) {
            // One report can describe only one clock.
            clear()
            usesElapsedRealtime = elapsedRealtime
        }
        if (frames == 0) firstPtsUs = ptsUs
        lastPtsUs = ptsUs
        frames++
        encodeSumUs += encodeUs
        sendSumUs += (now - encodedNs) / 1_000
        cameraTime(encodedNs / 1_000 - encodeUs)?.let {
            cameraFrames++
            cameraSumUs += minOf(it, encodeUs)
        }
    }

    /**
     * Camera time of the frame captured at [capturedUs] (`nanoTime`), or `null` if unknown.
     *
     * Do not require equal timestamps: Android can convert those of the encoder to another clock,
     * and then none match once the phone has slept. The tolerance is far below the time between
     * two frames, so it still identifies one frame.
     */
    private fun cameraTime(capturedUs: Long): Long? {
        for (i in capturedAtUs.indices) {
            if (capturedAtUs[i] in capturedUs - SAME_FRAME_US..capturedUs + SAME_FRAME_US) return cameraTimeUs[i]
        }
        return null
    }

    /** How far `elapsedRealtimeNanos()` is ahead of `nanoTime()`; 0 if they are effectively equal. */
    private fun sleptUs(nowNs: Long): Long {
        val slept = (elapsedRealtimeNanos() - nowNs) / 1_000
        return if (slept < SAME_CLOCK_US) 0 else slept
    }

    /** Age of a frame by the only clock that fits, or `null` if none or both do. */
    private fun frameAge(nanoTimeAgeUs: Long, sleptUs: Long): Long? {
        val byNanoTime = nanoTimeAgeUs in 0..MAX_AGE_US
        val byElapsedRealtime = nanoTimeAgeUs + sleptUs in 0..MAX_AGE_US
        return when {
            sleptUs == 0L -> nanoTimeAgeUs.takeIf { byNanoTime }
            byNanoTime == byElapsedRealtime -> null
            byNanoTime -> nanoTimeAgeUs
            else -> nanoTimeAgeUs + sleptUs
        }
    }

    /** Current video clock and averages since the previous report, or `null` if no frame was sent. */
    @Synchronized
    fun takeReport(): PongTiming? {
        if (frames == 0) return null
        val untilEncodedUs = encodeSumUs / frames
        // Both averages must describe the same frames.
        val cameraUs = if (cameraFrames == frames) cameraSumUs / frames else 0
        val report = PongTiming(
            clockUs = (if (usesElapsedRealtime) elapsedRealtimeNanos() else nanoTime()) / 1_000,
            firstPtsUs = firstPtsUs,
            lastPtsUs = lastPtsUs,
            frames = frames,
            cameraUs = cameraUs.toInt(),
            encodeUs = (untilEncodedUs - cameraUs).toInt(),
            sendUs = (sendSumUs / frames).coerceIn(0, Int.MAX_VALUE.toLong()).toInt(),
        )
        clear()
        return report
    }

    private fun clear() {
        frames = 0
        encodeSumUs = 0
        sendSumUs = 0
        cameraFrames = 0
        cameraSumUs = 0
    }

    private companion object {
        const val MAX_AGE_US = 5_000_000L

        /** Clocks this close make no visible difference. */
        const val SAME_CLOCK_US = 1_000L

        /** Far below the time between two frames, even at 240 FPS. */
        const val SAME_FRAME_US = 1_000L

        /** Finished camera frames to remember; about half a second at 120 FPS. */
        const val CAMERA_FRAMES = 64
    }
}
