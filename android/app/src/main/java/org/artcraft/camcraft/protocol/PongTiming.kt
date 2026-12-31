package org.artcraft.camcraft.protocol

import java.nio.ByteBuffer

/**
 * Optional payload of a `HEARTBEAT_PONG`, used by the PC to measure latency
 * (`docs/PROTOCOL.md` §3.1).
 */
data class PongTiming(
    /** Current time of the clock that stamps video frames, in microseconds. */
    val clockUs: Long,
    /** Average time from camera timestamp to encoded frame since the previous report. */
    val encodeUs: Int,
    /** Average time from encoded frame to finished socket write since the previous report. */
    val sendUs: Int,
) {
    /** Encodes the 16 payload bytes in network byte order. */
    fun toPayload(): ByteArray =
        ByteBuffer.allocate(SIZE_BYTES).putLong(clockUs).putInt(encodeUs).putInt(sendUs).array()

    companion object {
        const val SIZE_BYTES = 16
    }
}
