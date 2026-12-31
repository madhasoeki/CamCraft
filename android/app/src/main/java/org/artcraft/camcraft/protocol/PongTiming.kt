package org.artcraft.camcraft.protocol

import java.nio.ByteBuffer

/**
 * Optional payload of a `HEARTBEAT_PONG`, used by the PC to measure latency
 * (`docs/PROTOCOL.md` §3.1).
 */
data class PongTiming(
    /** Current time of the clock that stamps video frames, in microseconds. */
    val clockUs: Long,
    /** Timestamp of the oldest frame in the averages below. */
    val firstPtsUs: Long,
    /** Timestamp of the newest frame in the averages below. */
    val lastPtsUs: Long,
    /** Number of frames in the averages: every frame sent from [firstPtsUs] to [lastPtsUs]. */
    val frames: Int,
    /** Average time from camera timestamp until the camera finished the frame, or 0 if unknown. */
    val cameraUs: Int,
    /** Average time from there to the encoded frame. */
    val encodeUs: Int,
    /** Average time from encoded frame to finished socket write. */
    val sendUs: Int,
) {
    /** Encodes the 40 payload bytes in network byte order. */
    fun toPayload(): ByteArray =
        ByteBuffer.allocate(SIZE_BYTES)
            .putLong(clockUs).putLong(firstPtsUs).putLong(lastPtsUs)
            .putInt(frames).putInt(cameraUs).putInt(encodeUs).putInt(sendUs).array()

    companion object {
        const val SIZE_BYTES = 40
    }
}
