package org.artcraft.camcraft.network

import org.artcraft.camcraft.protocol.CcftFlags
import org.artcraft.camcraft.protocol.PacketType
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

class VideoSendQueueTest {

    private var clockNs = 0L
    private var keyframeRequests = 0

    private fun newQueue(capacity: Int = 3) = VideoSendQueue(
        maxQueuedFrames = capacity,
        keyframeRequestCooldownNs = 300_000_000L,
        nanoTime = { clockNs },
        requestKeyframe = { keyframeRequests++ },
    )

    private fun VideoSendQueue.offerFrame(pts: Long, keyframe: Boolean = false): Boolean {
        val flags = if (keyframe) CcftFlags.KEYFRAME else CcftFlags.NONE
        return offer(PacketType.VIDEO_FRAME, flags, pts, byteArrayOf(pts.toByte()), 0, 1)
    }

    private fun VideoSendQueue.drainPts(): List<Long> {
        val out = mutableListOf<Long>()
        while (true) {
            val p = poll() ?: break
            out += p.ptsUs
            recycle(p)
        }
        return out
    }

    @Test
    fun framesPassThroughInOrderWhenNotCongested() {
        val q = newQueue()
        assertTrue(q.offerFrame(1, keyframe = true))
        assertTrue(q.offerFrame(2))
        assertEquals(listOf(1L, 2L), q.drainPts())
        assertTrue(q.offerFrame(3))
        assertEquals(listOf(3L), q.drainPts())
        assertEquals(0L, q.droppedFrames)
        assertEquals(0, keyframeRequests)
    }

    @Test
    fun payloadSliceIsCopiedSoCallerMayReuseItsBuffer() {
        val q = newQueue()
        val scratch = byteArrayOf(9, 9, 1, 2, 3, 9)
        q.offer(PacketType.VIDEO_FRAME, CcftFlags.KEYFRAME, 7, scratch, 2, 3)
        scratch.fill(0)
        val p = q.poll()!!
        assertEquals(3, p.length)
        assertArrayEquals(byteArrayOf(1, 2, 3), p.data.copyOf(p.length))
        assertTrue(p.isKeyframe)
    }

    @Test
    fun overflowingPFrameDropsQueuedPFramesAndWaitsForKeyframe() {
        val q = newQueue(capacity = 3)
        q.offerFrame(1, keyframe = true)
        q.offerFrame(2)
        q.offerFrame(3)

        assertFalse("4th frame overflows", q.offerFrame(4))
        assertEquals(1, keyframeRequests)
        // Keyframe survives; dependent P-frames 2,3 and the new 4 are gone.
        assertEquals(3L, q.droppedFrames)

        // Further P-frames are useless until a keyframe arrives.
        assertFalse(q.offerFrame(5))
        assertEquals("cooldown suppresses repeat request", 1, keyframeRequests)
        clockNs += 300_000_000L
        assertFalse(q.offerFrame(6))
        assertEquals(2, keyframeRequests)

        assertTrue(q.offerFrame(7, keyframe = true))
        assertTrue(q.offerFrame(8))
        assertEquals(listOf(1L, 7L, 8L), q.drainPts())
    }

    @Test
    fun keyframeAtFullQueueReplacesAllQueuedFrames() {
        val q = newQueue(capacity = 2)
        q.offerFrame(1, keyframe = true)
        q.offerFrame(2)
        assertTrue(q.offerFrame(3, keyframe = true))
        assertEquals(listOf(3L), q.drainPts())
        assertEquals(2L, q.droppedFrames)
        assertEquals(0, keyframeRequests)
    }

    @Test
    fun videoConfigIsNeverDroppedAndOnlyLatestIsKept() {
        val q = newQueue(capacity = 1)
        q.offerFrame(1, keyframe = true)
        assertTrue(q.offer(PacketType.VIDEO_CONFIG, CcftFlags.NONE, 10, byteArrayOf(1), 0, 1))
        assertTrue(q.offer(PacketType.VIDEO_CONFIG, CcftFlags.NONE, 11, byteArrayOf(2), 0, 1))
        assertTrue(q.offerFrame(2, keyframe = true))
        assertEquals(listOf(11L, 2L), q.drainPts())
    }

    @Test
    fun staleGenerationCannotEvictNewerConfigAndNewerGenerationPurgesOlderPackets() {
        val q = newQueue()
        val cfg = byteArrayOf(1)
        // Generation 1 queues a config and a frame.
        assertTrue(q.offer(PacketType.VIDEO_CONFIG, CcftFlags.NONE, 10, cfg, 0, 1, encoderGeneration = 1))
        assertTrue(q.offer(PacketType.VIDEO_FRAME, CcftFlags.KEYFRAME, 11, cfg, 0, 1, encoderGeneration = 1))
        // Generation 2 arrives: older-generation packets are discarded.
        assertTrue(q.offer(PacketType.VIDEO_CONFIG, CcftFlags.NONE, 20, cfg, 0, 1, encoderGeneration = 2))
        // A late config and frame from generation 1 are rejected without touching the queue.
        assertFalse(q.offer(PacketType.VIDEO_CONFIG, CcftFlags.NONE, 12, cfg, 0, 1, encoderGeneration = 1))
        assertFalse(q.offer(PacketType.VIDEO_FRAME, CcftFlags.NONE, 13, cfg, 0, 1, encoderGeneration = 1))
        assertTrue(q.offer(PacketType.VIDEO_FRAME, CcftFlags.KEYFRAME, 21, cfg, 0, 1, encoderGeneration = 2))

        val first = q.poll()!!
        assertEquals(PacketType.VIDEO_CONFIG, first.type)
        assertEquals(2L, first.encoderGeneration)
        q.recycle(first)
        assertEquals(listOf(21L), q.drainPts())
        assertEquals(0L, q.droppedFrames)
    }

    @Test
    fun closeWakesBlockedTakerAndRejectsOffers() {
        val q = newQueue()
        val started = CountDownLatch(1)
        var result: VideoSendQueue.Packet? = VideoSendQueue.Packet()
        val taker = thread {
            started.countDown()
            result = q.take()
        }
        started.await()
        Thread.sleep(50)
        q.close()
        taker.join(TimeUnit.SECONDS.toMillis(2))
        assertFalse(taker.isAlive)
        assertNull(result)
        assertFalse(q.offerFrame(1, keyframe = true))
    }

    @Test
    fun takeReturnsPacketOfferedFromAnotherThread() {
        val q = newQueue()
        var taken: Long? = null
        val taker = thread {
            val p = q.take()
            taken = p?.ptsUs
        }
        Thread.sleep(20)
        q.offerFrame(42, keyframe = true)
        taker.join(TimeUnit.SECONDS.toMillis(2))
        assertEquals(42L, taken)
    }

    @Test
    fun configSurvivesPredictiveOverflowAndRecovery() {
        val q = newQueue(capacity = 1)
        assertTrue(q.offer(PacketType.VIDEO_CONFIG, CcftFlags.NONE, 10, byteArrayOf(42), 0, 1))
        assertTrue(q.offerFrame(11))
        assertFalse(q.offerFrame(12))
        assertTrue(q.offerFrame(13, keyframe = true))

        val config = q.poll()!!
        assertEquals(PacketType.VIDEO_CONFIG, config.type)
        assertArrayEquals(byteArrayOf(42), config.data.copyOf(config.length))
        q.recycle(config)
        assertEquals(listOf(13L), q.drainPts())
        assertEquals(2L, q.droppedFrames)
        assertEquals(1, keyframeRequests)
    }

    @Test
    fun keyframeRequestCooldownAllowsRetryExactlyAtDeadline() {
        val q = VideoSendQueue(nanoTime = { clockNs }, requestKeyframe = { keyframeRequests++ })
        for (pts in 1L..3L) assertTrue(q.offerFrame(pts))
        assertFalse(q.offerFrame(4))
        assertEquals(1, keyframeRequests)

        clockNs = 299_999_999L
        assertFalse(q.offerFrame(5))
        assertEquals(1, keyframeRequests)
        clockNs++
        assertFalse(q.offerFrame(6))
        assertEquals(2, keyframeRequests)
    }

    @Test
    fun packetOwnedByWriterIsUnchangedWhenNewGenerationReplacesQueuedPackets() {
        val q = newQueue(capacity = 1)
        val originalFlags = CcftFlags.KEYFRAME or CcftFlags.CODEC_HEVC
        assertTrue(q.offer(PacketType.VIDEO_FRAME, originalFlags, 10, byteArrayOf(1, 2), 0, 2, 101, 1))
        val inFlight = q.poll()!!
        assertTrue(q.offer(PacketType.VIDEO_FRAME, CcftFlags.NONE, 11, byteArrayOf(3), 0, 1, 101, 1))
        assertTrue(q.offer(PacketType.VIDEO_CONFIG, CcftFlags.NONE, 20, byteArrayOf(4), 0, 1, 102, 2))

        assertEquals(PacketType.VIDEO_FRAME, inFlight.type)
        assertEquals(originalFlags, inFlight.flags)
        assertEquals(10L, inFlight.ptsUs)
        assertEquals(101L, inFlight.cameraConfigId)
        assertEquals(1L, inFlight.encoderGeneration)
        assertArrayEquals(byteArrayOf(1, 2), inFlight.data.copyOf(inFlight.length))
        q.recycle(inFlight)

        val current = q.poll()!!
        assertEquals(PacketType.VIDEO_CONFIG, current.type)
        assertEquals(102L, current.cameraConfigId)
        assertEquals(2L, current.encoderGeneration)
        assertArrayEquals(byteArrayOf(4), current.data.copyOf(current.length))
        q.recycle(current)
        assertNull(q.poll())
    }

    @Test
    fun invalidSliceDoesNotAdvanceGenerationOrDiscardQueuedFrame() {
        val q = newQueue()
        assertTrue(q.offerFrame(1, keyframe = true))
        assertThrows(IllegalArgumentException::class.java) {
            q.offer(PacketType.VIDEO_CONFIG, CcftFlags.NONE, 2, byteArrayOf(1), 1, 1, encoderGeneration = 1)
        }
        assertTrue(q.offerFrame(3))
        assertEquals(listOf(1L, 3L), q.drainPts())
        assertEquals(0L, q.droppedFrames)
    }

    @Test(timeout = 2_000)
    fun closeDiscardsPendingPacketsEvenIfWriterStillOwnsOne() {
        val q = newQueue()
        assertTrue(q.offerFrame(1, keyframe = true))
        val inFlight = q.poll()!!
        assertTrue(q.offerFrame(2))

        q.close()
        assertEquals(0, q.size)
        assertNull(q.poll())
        assertNull(q.take())
        assertEquals(1L, inFlight.ptsUs)
        q.recycle(inFlight)
        assertFalse(q.offerFrame(3, keyframe = true))
    }
}
