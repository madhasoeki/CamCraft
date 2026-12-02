package org.artcraft.camcraft.encoder

import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import org.artcraft.camcraft.protocol.AudioConfigPayload
import org.artcraft.camcraft.protocol.CcftJson
import org.artcraft.camcraft.protocol.CcftPacket
import org.artcraft.camcraft.protocol.PacketType
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class AudioStreamEngineTest {

    @Test
    fun audioStreamConstantsMatchProtocolSpec() {
        assertEquals(48_000, AudioStreamEngine.SAMPLE_RATE_HZ)
        assertEquals(1, AudioStreamEngine.CHANNEL_COUNT)
        assertEquals(1, AudioStreamEngine.CHANNEL_COUNT_MONO)
        assertEquals(2, AudioStreamEngine.CHANNEL_COUNT_STEREO)
        assertEquals(20, AudioStreamEngine.FRAME_DURATION_MS)
        assertEquals(960, AudioStreamEngine.SAMPLES_PER_FRAME)
        assertEquals(1_920, AudioStreamEngine.FRAME_SIZE_BYTES)
        assertEquals(3_840, AudioStreamEngine.frameSizeBytesForChannels(2))
        assertEquals("pcm_s16le", AudioStreamEngine.CODEC_PCM_S16LE)
        assertEquals("opus", AudioStreamEngine.CODEC_OPUS)
    }

    @Test
    fun buildAudioConfigBytesMatchesProtocolJsonAndPacketType() {
        val bytes = AudioStreamEngine.buildAudioConfigBytes()
        val parsed = CcftJson.decodeFromString<AudioConfigPayload>(bytes.toString(Charsets.UTF_8))
        assertEquals(48_000, parsed.sampleRate)
        assertEquals(1, parsed.channels)
        assertEquals("pcm_s16le", parsed.codec)
        assertNull(parsed.bitrateKbps)

        val packet = CcftPacket.audioConfig(1_234L, AudioStreamEngine.buildAudioConfig())
        assertEquals(PacketType.AUDIO_CONFIG, packet.header.packetType)
        assertEquals(0x03.toByte(), packet.header.packetType.id)
        assertArrayEquals(bytes, packet.payload)

        val stereoOpusBytes = AudioStreamEngine.buildAudioConfigBytes(
            channels = 2,
            codec = AudioStreamEngine.CODEC_OPUS,
            bitrateKbps = 128,
        )
        val stereoOpusParsed =
            CcftJson.decodeFromString<AudioConfigPayload>(stereoOpusBytes.toString(Charsets.UTF_8))
        assertEquals(48_000, stereoOpusParsed.sampleRate)
        assertEquals(2, stereoOpusParsed.channels)
        assertEquals("opus", stereoOpusParsed.codec)
        assertEquals(128, stereoOpusParsed.bitrateKbps)

        val clamped = AudioStreamEngine.buildAudioConfig(channels = 5, codec = "unknown", bitrateKbps = 999)
        assertEquals(1, clamped.channels)
        assertEquals("pcm_s16le", clamped.codec)
        assertNull(clamped.bitrateKbps)
        assertEquals(256, AudioStreamEngine.normalizeBitrateKbps(512))
        assertEquals(32, AudioStreamEngine.normalizeBitrateKbps(8))
    }

    @Test
    fun selectFramePayloadSwitchesZeroAllocationBetweenLiveAndSilence() {
        val captured = ByteArray(AudioStreamEngine.FRAME_SIZE_BYTES) { 0x42 }
        val silence = ByteArray(AudioStreamEngine.FRAME_SIZE_BYTES)

        val unmutedPayload = AudioStreamEngine.selectFramePayload(captured, silence, muted = false)
        assertSame(captured, unmutedPayload)

        val mutedPayload = AudioStreamEngine.selectFramePayload(captured, silence, muted = true)
        assertSame(silence, mutedPayload)
        assertTrue(mutedPayload.all { it == 0.toByte() })
    }

    @Test
    fun calculateBufferSizeBytesAlignsToFrameMultiple() {
        val minSmall = AudioStreamEngine.calculateBufferSizeBytes(512)
        assertEquals(AudioStreamEngine.FRAME_SIZE_BYTES * 4, minSmall)
        assertEquals(0, minSmall % AudioStreamEngine.FRAME_SIZE_BYTES)

        val minLarge = AudioStreamEngine.calculateBufferSizeBytes(10_000)
        assertTrue(minLarge >= 10_000)
        assertEquals(0, minLarge % AudioStreamEngine.FRAME_SIZE_BYTES)

        val invalidMin = AudioStreamEngine.calculateBufferSizeBytes(-1)
        assertEquals(AudioStreamEngine.FRAME_SIZE_BYTES * 4, invalidMin)

        val stereoFrameBytes = AudioStreamEngine.frameSizeBytesForChannels(2)
        val stereoBuf = AudioStreamEngine.calculateBufferSizeBytes(7_000, stereoFrameBytes)
        assertEquals(stereoFrameBytes * 4, stereoBuf)
        assertEquals(0, stereoBuf % stereoFrameBytes)
    }

    @Test
    fun evaluateReadStepAbortsImmediatelyOnNegativeReadAfterPartialBytes() {
        // read < 0 after partial read (0 < filled < FRAME_SIZE_BYTES) must abort capture loop.
        assertEquals(
            AudioStreamEngine.Companion.ReadStepDecision.ABORT_CAPTURE,
            AudioStreamEngine.evaluateReadStep(read = -3, filledBefore = 640),
        )
        assertEquals(
            AudioStreamEngine.Companion.ReadStepDecision.ABORT_CAPTURE,
            AudioStreamEngine.evaluateReadStep(read = -1, filledBefore = 0),
        )
        assertEquals(
            AudioStreamEngine.Companion.ReadStepDecision.ABORT_CAPTURE,
            AudioStreamEngine.evaluateReadStep(read = 0, filledBefore = 0),
        )
        assertEquals(
            AudioStreamEngine.Companion.ReadStepDecision.RETRY_FRAME,
            AudioStreamEngine.evaluateReadStep(read = 0, filledBefore = 640),
        )
        assertEquals(
            AudioStreamEngine.Companion.ReadStepDecision.ADVANCE,
            AudioStreamEngine.evaluateReadStep(read = 960, filledBefore = 0),
        )
    }

    @Test
    fun lifecycleCoordinatorSerializesRapidStopStartWithoutResourceOverlap() {
        val activeCount = AtomicInteger(0)
        val maxConcurrent = AtomicInteger(0)
        val createdCount = AtomicInteger(0)
        val releaseEvents = ArrayList<String>()

        class FakeRecord(val id: Int) {
            @Volatile
            var stopped = false
            @Volatile
            var released = false
            val allowExit = CountDownLatch(1)
        }

        val stopStarted = CountDownLatch(1)
        val coordinator = AudioLifecycleCoordinator<FakeRecord>(
            stopResource = {
                it.stopped = true
                stopStarted.countDown()
                it.allowExit.countDown()
            },
            releaseResource = {
                Thread.sleep(25)
                it.released = true
                synchronized(releaseEvents) {
                    releaseEvents.add("release-${it.id}")
                }
                activeCount.decrementAndGet()
            },
        )

        lateinit var firstRecord: FakeRecord
        val firstWorkerStarted = CountDownLatch(1)
        assertTrue(
            coordinator.start(
                createAndStart = {
                    val concurrent = activeCount.incrementAndGet()
                    maxConcurrent.updateAndGet { prev -> maxOf(prev, concurrent) }
                    FakeRecord(createdCount.incrementAndGet()).also { firstRecord = it }
                },
                spawnWorker = { rec ->
                    Thread {
                        firstWorkerStarted.countDown()
                        rec.allowExit.await(1, TimeUnit.SECONDS)
                        coordinator.onWorkerExit(rec)
                    }.apply { start() }
                },
            ),
        )
        assertTrue(firstWorkerStarted.await(1, TimeUnit.SECONDS))

        // Rapid stop() + concurrent start() must wait until record 1 is stopped, joined, and released.
        val startDone = CountDownLatch(1)
        val stopThread = Thread {
            coordinator.stop()
        }
        val startThread = Thread {
            stopStarted.await(1, TimeUnit.SECONDS)
            assertTrue(
                coordinator.start(
                    createAndStart = {
                        assertTrue("Prior resource must be released before creating next", firstRecord.released)
                        synchronized(releaseEvents) {
                            releaseEvents.add("create-2")
                        }
                        val concurrent = activeCount.incrementAndGet()
                        maxConcurrent.updateAndGet { prev -> maxOf(prev, concurrent) }
                        FakeRecord(createdCount.incrementAndGet())
                    },
                    spawnWorker = { rec ->
                        Thread {
                            rec.allowExit.await(1, TimeUnit.SECONDS)
                            coordinator.onWorkerExit(rec)
                        }.apply { start() }
                    },
                ),
            )
            startDone.countDown()
        }

        stopThread.start()
        startThread.start()
        stopThread.join(2_000)
        startThread.join(2_000)
        assertTrue(startDone.await(1, TimeUnit.SECONDS))
        assertEquals(1, maxConcurrent.get())
        assertEquals(listOf("release-1", "create-2"), synchronized(releaseEvents) { releaseEvents.toList() })

        assertTrue(coordinator.stop())
        assertFalse(coordinator.stop())
        assertFalse(coordinator.isActive)
    }

    @Test
    fun lifecycleCoordinatorStopReturnsTrueWhenActiveAndFalseWhenIdle() {
        val stopCalls = AtomicInteger(0)
        val releaseCalls = AtomicInteger(0)
        val allowExit = CountDownLatch(1)
        val workerStarted = CountDownLatch(1)

        val coordinator = AudioLifecycleCoordinator<String>(
            stopResource = {
                stopCalls.incrementAndGet()
                allowExit.countDown()
            },
            releaseResource = {
                releaseCalls.incrementAndGet()
            },
        )

        // Idle before ever starting.
        assertFalse(coordinator.stop())
        assertEquals(0, stopCalls.get())
        assertEquals(0, releaseCalls.get())

        // Active engine tears down cleanly and returns true once.
        assertTrue(
            coordinator.start(
                createAndStart = { "record-1" },
                spawnWorker = { rec ->
                    Thread {
                        workerStarted.countDown()
                        allowExit.await(1, TimeUnit.SECONDS)
                        coordinator.onWorkerExit(rec)
                    }.apply { start() }
                },
            ),
        )
        assertTrue(workerStarted.await(1, TimeUnit.SECONDS))

        assertTrue(coordinator.stop())
        assertEquals(1, stopCalls.get())
        assertEquals(1, releaseCalls.get())
        assertFalse(coordinator.isActive)

        // Redundant idle calls return false without re-invoking resource teardown.
        assertFalse(coordinator.stop())
        assertFalse(coordinator.stop())
        assertEquals(1, stopCalls.get())
        assertEquals(1, releaseCalls.get())
    }

    @Test
    fun lifecycleCoordinatorCleansUpOnUnexpectedWorkerExitAndAllowsRestart() {
        val stopCalls = AtomicInteger(0)
        val releaseCalls = AtomicInteger(0)
        val createdCount = AtomicInteger(0)
        val firstWorkerExited = CountDownLatch(1)
        val secondWorkerStarted = CountDownLatch(1)
        val secondAllowExit = CountDownLatch(1)

        val coordinator = AudioLifecycleCoordinator<Int>(
            stopResource = {
                stopCalls.incrementAndGet()
                if (it == 2) secondAllowExit.countDown()
            },
            releaseResource = { releaseCalls.incrementAndGet() },
        )

        // Worker 1 aborts spontaneously (e.g., AudioRecord.read < 0) without stop() being called.
        assertTrue(
            coordinator.start(
                createAndStart = { createdCount.incrementAndGet() },
                spawnWorker = { rec ->
                    Thread {
                        coordinator.onWorkerExit(rec)
                        firstWorkerExited.countDown()
                    }.apply { start() }
                },
            ),
        )
        assertTrue(firstWorkerExited.await(1, TimeUnit.SECONDS))
        assertFalse(coordinator.isActive)
        assertEquals(1, stopCalls.get())
        assertEquals(1, releaseCalls.get())

        // Subsequent start() must succeed cleanly and start worker 2.
        assertTrue(
            coordinator.start(
                createAndStart = { createdCount.incrementAndGet() },
                spawnWorker = { rec ->
                    Thread {
                        secondWorkerStarted.countDown()
                        secondAllowExit.await(1, TimeUnit.SECONDS)
                        coordinator.onWorkerExit(rec)
                    }.apply { start() }
                },
            ),
        )
        assertTrue(secondWorkerStarted.await(1, TimeUnit.SECONDS))
        assertTrue(coordinator.stop())
        assertFalse(coordinator.isActive)
        assertEquals(2, stopCalls.get())
        assertEquals(2, releaseCalls.get())
    }
}
