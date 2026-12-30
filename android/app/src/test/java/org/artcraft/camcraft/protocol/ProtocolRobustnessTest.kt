package org.artcraft.camcraft.protocol

import java.io.ByteArrayInputStream
import java.io.IOException
import kotlin.random.Random
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

/**
 * Feeds hostile bytes to the packet reader and JSON decoder. The session loop only handles
 * [IOException] from the reader and [Exception] from the decoder; anything else would crash the app.
 */
class ProtocolRobustnessTest {

    private val random = Random(seed = 1)

    private val validPackets = listOf(
        CcftPacket.controlCmd(1, ControlCmd.ConfigureStream("0", 1920, 1080, 60, 12_000)),
        CcftPacket.controlCmd(2, ControlCmd.SetCameraParams(zoomRatio = 1.5f)),
        CcftPacket.controlCmd(3, ControlCmd.SetAudioState(enabled = true, muted = false)),
        PairResponse("pc", "04", "00", "00").toPacket(4),
        CcftPacket.heartbeatPing(5),
    ).map { it.toByteArray() }

    private fun readAndDecode(bytes: ByteArray) {
        val input = ByteArrayInputStream(bytes)
        try {
            while (true) {
                val packet = CcftPacket.readPacket(input)
                decodeQuietly { packet.decodeJson<ControlCmd>() }
                decodeQuietly { packet.decodeJson<PairResponse>() }
            }
        } catch (_: IOException) {
            // Expected end of every stream: EOF or a protocol error.
        }
    }

    private fun decodeQuietly(decode: () -> Unit) {
        try {
            decode()
        } catch (_: Exception) {
            // Reported to the peer as a failed CONTROL_ACK.
        }
    }

    @Test
    fun randomAndMutatedStreamsOnlyRaiseHandledExceptions() {
        repeat(20_000) {
            readAndDecode(random.nextBytes(random.nextInt(64)))
            val stream = validPackets.random(random) + validPackets.random(random)
            repeat(random.nextInt(1, 4)) {
                stream[random.nextInt(stream.size)] = random.nextInt().toByte()
            }
            readAndDecode(stream)
        }
    }

    @Test
    fun everyTruncationOfAPacketIsAnIoError() {
        validPackets.forEach { bytes ->
            for (length in 0 until bytes.size) {
                assertThrows(IOException::class.java) {
                    CcftPacket.readPacket(ByteArrayInputStream(bytes, 0, length))
                }
            }
        }
    }

    @Test
    fun payloadLengthLimitIsExact() {
        fun header(length: Int) = CcftHeader(PacketType.CONTROL_CMD, payloadLen = length).toByteArray()
        val max = CcftProtocolConstants.MAX_PAYLOAD_BYTES
        assertEquals(max, CcftHeader.fromByteArray(header(max)).payloadLen)
        listOf(max + 1, Int.MAX_VALUE, Int.MIN_VALUE, -1).forEach { length ->
            assertThrows(CcftProtocolException.PayloadTooLarge::class.java) {
                CcftHeader.fromByteArray(header(length))
            }
        }
    }

    @Test
    fun deeplyNestedOrNonFiniteJsonDoesNotEscapeAsAnError() {
        val depth = 100_000
        val nested = "[".repeat(depth) + "]".repeat(depth)
        val nestedObjects = "{\"a\":".repeat(depth) + "1" + "}".repeat(depth)
        listOf(
            """{"cmd":"RequestKeyframe","x":$nested}""",
            """{"x":$nested,"cmd":"RequestKeyframe"}""",
            """{"x":$nestedObjects,"cmd":"RequestKeyframe"}""",
            nested,
        ).forEach { json ->
            val packet = CcftPacket.fromParts(PacketType.CONTROL_CMD, 0, 0, json.toByteArray())
            decodeQuietly { packet.decodeJson<ControlCmd>() }
        }
        listOf("1e999", "-1e999", "NaN", "\"NaN\"", "\"Infinity\"").forEach { number ->
            val json = """{"cmd":"SetCameraParams","zoom_ratio":$number}"""
            val packet = CcftPacket.fromParts(PacketType.CONTROL_CMD, 0, 0, json.toByteArray())
            assertThrows(number, Exception::class.java) { packet.decodeJson<ControlCmd>() }
        }
    }
}
