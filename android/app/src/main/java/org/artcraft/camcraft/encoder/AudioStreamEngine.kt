package org.artcraft.camcraft.encoder

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaCodec
import android.media.MediaFormat
import android.media.MediaRecorder
import android.os.Process
import android.util.Log
import androidx.core.content.ContextCompat
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.serialization.encodeToString
import org.artcraft.camcraft.protocol.AudioConfigPayload
import org.artcraft.camcraft.protocol.CcftJson
import org.artcraft.camcraft.protocol.PacketType

/**
 * Hardware-backed microphone capture engine emitting 20 ms Mono or Stereo frames at 48 kHz.
 *
 * Reads fixed 1920-byte (Mono) or 3840-byte (Stereo) frames from [AudioRecord], optionally encodes
 * them to Opus via [MediaCodec], emits [PacketType.AUDIO_CONFIG] (`0x03`) once on startup, and
 * streams [PacketType.AUDIO_FRAME] (`0x04`) packets while respecting mute state without allocating
 * per-frame arrays in the hot capture loop.
 */
class AudioStreamEngine(
    private val context: Context,
    private val audioSource: Int = MediaRecorder.AudioSource.MIC,
    private val onAudioPacket: (packetType: PacketType, ptsUs: Long, payload: ByteArray, length: Int) -> Unit,
) {

    private val lifecycleCoordinator = AudioLifecycleCoordinator<AudioCaptureSession>(
        stopResource = { session ->
            try {
                session.record.stop()
            } catch (_: Exception) {}
        },
        releaseResource = { session ->
            session.opusEncoder?.stopAndRelease()
            try {
                session.record.release()
            } catch (_: Exception) {}
        },
    )
    private val isMuted = AtomicBoolean(false)

    @Volatile
    var activeChannels: Int = CHANNEL_COUNT
        private set

    @Volatile
    var activeCodec: String = CODEC_PCM_S16LE
        private set

    @Volatile
    var activeBitrateKbps: Int = DEFAULT_OPUS_BITRATE_KBPS
        private set

    val isActive: Boolean
        get() = lifecycleCoordinator.isActive

    /**
     * Updates mute state in real time without stopping [AudioRecord].
     * When muted, pre-allocated zero bytes are encoded/transmitted instead of microphone samples.
     */
    fun setMuted(muted: Boolean) {
        isMuted.set(muted)
    }

    fun hasRecordAudioPermission(): Boolean =
        ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.RECORD_AUDIO,
        ) == PackageManager.PERMISSION_GRANTED

    /**
     * Initializes [AudioRecord] (and optional [OpusFrameEncoder]) and starts the background
     * capture thread. Serialized against [stop] so a new [AudioRecord] is never opened until
     * the previous instance and capture thread have completely stopped and released.
     *
     * Automatically falls back from Stereo to Mono or Opus to PCM if the device rejects the
     * requested configuration. Returns `false` if `RECORD_AUDIO` permission is missing or the
     * audio device fails to initialize even in Mono PCM mode.
     */
    fun start(
        initiallyMuted: Boolean = false,
        requestedChannels: Int = CHANNEL_COUNT,
        requestedCodec: String = CODEC_PCM_S16LE,
        requestedBitrateKbps: Int = DEFAULT_OPUS_BITRATE_KBPS,
    ): Boolean {
        isMuted.set(initiallyMuted)
        val normChannels = normalizeChannels(requestedChannels)
        val normCodec = normalizeCodec(requestedCodec)
        val normBitrate = normalizeBitrateKbps(requestedBitrateKbps)

        val started = lifecycleCoordinator.start(
            createAndStart = {
                if (!hasRecordAudioPermission()) {
                    Log.w(TAG, "RECORD_AUDIO permission not granted; skipping audio capture start")
                    return@start null
                }

                var actualChannels = normChannels
                var record = if (normChannels == CHANNEL_COUNT_STEREO) {
                    openStartedAudioRecord(CHANNEL_COUNT_STEREO).also { stereoRec ->
                        if (stereoRec == null) {
                            Log.w(TAG, "Stereo AudioRecord unavailable on device; falling back to Mono")
                            actualChannels = CHANNEL_COUNT_MONO
                        }
                    }
                } else {
                    null
                }

                if (record == null) {
                    actualChannels = CHANNEL_COUNT_MONO
                    record = openStartedAudioRecord(CHANNEL_COUNT_MONO)
                }

                if (record == null) {
                    Log.e(TAG, "Failed to initialize AudioRecord even for Mono PCM")
                    return@start null
                }

                val frameSizeBytes = frameSizeBytesForChannels(actualChannels)
                var actualCodec = normCodec
                val opusEncoder = if (normCodec == CODEC_OPUS) {
                    OpusFrameEncoder.createOrNull(actualChannels, normBitrate, frameSizeBytes).also { enc ->
                        if (enc == null) {
                            Log.w(TAG, "MediaCodec Opus encoder unavailable; falling back to $CODEC_PCM_S16LE")
                            actualCodec = CODEC_PCM_S16LE
                        }
                    }
                } else {
                    null
                }

                activeChannels = actualChannels
                activeCodec = actualCodec
                activeBitrateKbps = normBitrate

                AudioCaptureSession(
                    record = record,
                    opusEncoder = opusEncoder,
                    activeChannels = actualChannels,
                    activeCodec = actualCodec,
                    activeBitrateKbps = normBitrate,
                    frameSizeBytes = frameSizeBytes,
                )
            },
            spawnWorker = { session ->
                Thread({
                    captureLoop(session)
                }, "CamCraft-Audio-Capture").apply {
                    isDaemon = true
                    start()
                }
            },
        )
        if (started) {
            Log.i(
                TAG,
                "AudioStreamEngine started (${SAMPLE_RATE_HZ}Hz ${activeChannels}ch $activeCodec" +
                    (if (activeCodec == CODEC_OPUS) " ${activeBitrateKbps}kbps" else "") +
                    ", muted=$initiallyMuted)",
            )
        }
        return started
    }

    @SuppressLint("MissingPermission")
    private fun openStartedAudioRecord(channels: Int): AudioRecord? {
        val channelMask = if (channels == CHANNEL_COUNT_STEREO) {
            AudioFormat.CHANNEL_IN_STEREO
        } else {
            AudioFormat.CHANNEL_IN_MONO
        }
        val minBuf = AudioRecord.getMinBufferSize(
            SAMPLE_RATE_HZ,
            channelMask,
            AudioFormat.ENCODING_PCM_16BIT,
        )
        if (minBuf <= 0) {
            Log.w(TAG, "AudioRecord.getMinBufferSize($channels ch) returned $minBuf")
            return null
        }

        val frameSizeBytes = frameSizeBytesForChannels(channels)
        val bufferSizeBytes = calculateBufferSizeBytes(minBuf, frameSizeBytes)
        val record = buildAudioRecord(bufferSizeBytes, channelMask) ?: return null
        return try {
            record.startRecording()
            record
        } catch (e: Exception) {
            Log.w(TAG, "AudioRecord.startRecording($channels ch) failed: ${e.message}")
            try {
                record.release()
            } catch (_: Exception) {}
            null
        }
    }

    @SuppressLint("MissingPermission")
    private fun buildAudioRecord(bufferSizeBytes: Int, channelMask: Int): AudioRecord? {
        if (!hasRecordAudioPermission()) return null

        return try {
            val format = AudioFormat.Builder()
                .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .setSampleRate(SAMPLE_RATE_HZ)
                .setChannelMask(channelMask)
                .build()

            val record = AudioRecord.Builder()
                .setAudioSource(audioSource)
                .setAudioFormat(format)
                .setBufferSizeInBytes(bufferSizeBytes)
                .build()

            if (record.state != AudioRecord.STATE_INITIALIZED) {
                record.release()
                null
            } else {
                record
            }
        } catch (e: Exception) {
            Log.e(TAG, "Exception creating AudioRecord: ${e.message}", e)
            null
        }
    }

    private fun captureLoop(session: AudioCaptureSession) {
        val record = session.record
        val frameSizeBytes = session.frameSizeBytes
        try {
            try {
                Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
            } catch (_: Throwable) {}

            val configBytes = buildAudioConfigBytes(
                channels = session.activeChannels,
                codec = session.activeCodec,
                bitrateKbps = if (session.activeCodec == CODEC_OPUS) {
                    session.activeBitrateKbps
                } else {
                    null
                },
            )
            onAudioPacket(
                PacketType.AUDIO_CONFIG,
                System.nanoTime() / 1_000L,
                configBytes,
                configBytes.size,
            )

            val pcmBuffer = ByteArray(frameSizeBytes)
            val silentBuffer = ByteArray(frameSizeBytes)
            var abortCapture = false

            while (lifecycleCoordinator.isActive && !abortCapture) {
                var filled = 0
                while (filled < frameSizeBytes && lifecycleCoordinator.isActive) {
                    val read = try {
                        record.read(
                            pcmBuffer,
                            filled,
                            frameSizeBytes - filled,
                            AudioRecord.READ_BLOCKING,
                        )
                    } catch (e: Exception) {
                        if (lifecycleCoordinator.isActive) {
                            Log.w(TAG, "AudioRecord.read exception: ${e.message}")
                        }
                        -1
                    }

                    when (evaluateReadStep(read, filled)) {
                        ReadStepDecision.ADVANCE -> filled += read
                        ReadStepDecision.RETRY_FRAME -> break
                        ReadStepDecision.ABORT_CAPTURE -> {
                            if (read < 0 && lifecycleCoordinator.isActive) {
                                Log.w(TAG, "AudioRecord.read returned error code $read (filled=$filled)")
                            }
                            abortCapture = true
                            break
                        }
                    }
                }

                if (abortCapture || !lifecycleCoordinator.isActive) {
                    break
                }

                if (filled == frameSizeBytes) {
                    val ptsUs = System.nanoTime() / 1_000L
                    val payload = selectFramePayload(pcmBuffer, silentBuffer, isMuted.get())
                    val opusEncoder = session.opusEncoder
                    if (opusEncoder != null) {
                        val ok = opusEncoder.encodeFrame(payload, frameSizeBytes, ptsUs) { encBuf, encLen, encPts ->
                            onAudioPacket(PacketType.AUDIO_FRAME, encPts, encBuf, encLen)
                        }
                        if (!ok) {
                            Log.w(TAG, "Opus encoder failed on audio frame; aborting capture")
                            abortCapture = true
                        }
                    } else {
                        onAudioPacket(PacketType.AUDIO_FRAME, ptsUs, payload, frameSizeBytes)
                    }
                }
            }
        } finally {
            val releasedOrphan = lifecycleCoordinator.onWorkerExit(session)
            if (releasedOrphan) {
                Log.w(TAG, "AudioStreamEngine captureLoop exited unexpectedly; AudioRecord released")
            }
        }
    }

    /**
     * Stops audio recording, joins the capture thread, and releases [AudioRecord] and any encoder.
     */
    fun stop() {
        if (lifecycleCoordinator.stop()) {
            Log.i(TAG, "AudioStreamEngine stopped")
        }
    }

    fun release() {
        stop()
    }

    companion object {
        private const val TAG = "AudioStreamEngine"

        const val SAMPLE_RATE_HZ = 48_000
        const val CHANNEL_COUNT = 1
        const val CHANNEL_COUNT_MONO = 1
        const val CHANNEL_COUNT_STEREO = 2
        const val FRAME_DURATION_MS = 20
        const val SAMPLES_PER_FRAME = 960
        const val BYTES_PER_SAMPLE = 2
        const val FRAME_SIZE_BYTES = SAMPLES_PER_FRAME * BYTES_PER_SAMPLE * CHANNEL_COUNT // 1920 bytes
        const val CODEC_PCM_S16LE = "pcm_s16le"
        const val CODEC_OPUS = "opus"
        const val DEFAULT_OPUS_BITRATE_KBPS = 96
        const val MIN_OPUS_BITRATE_KBPS = 32
        const val MAX_OPUS_BITRATE_KBPS = 256

        fun normalizeChannels(requested: Int): Int =
            if (requested == CHANNEL_COUNT_STEREO) CHANNEL_COUNT_STEREO else CHANNEL_COUNT_MONO

        fun normalizeCodec(requested: String): String =
            if (requested.equals(CODEC_OPUS, ignoreCase = true)) CODEC_OPUS else CODEC_PCM_S16LE

        fun normalizeBitrateKbps(requested: Int): Int =
            requested.coerceIn(MIN_OPUS_BITRATE_KBPS, MAX_OPUS_BITRATE_KBPS)

        fun frameSizeBytesForChannels(channels: Int): Int =
            SAMPLES_PER_FRAME * BYTES_PER_SAMPLE * normalizeChannels(channels)

        /**
         * Builds [AudioConfigPayload] for 48 kHz PCM S16LE or Opus audio.
         */
        fun buildAudioConfig(
            channels: Int = CHANNEL_COUNT,
            codec: String = CODEC_PCM_S16LE,
            bitrateKbps: Int? = null,
        ): AudioConfigPayload {
            val normChannels = normalizeChannels(channels)
            val normCodec = normalizeCodec(codec)
            val normBitrate = if (normCodec == CODEC_OPUS) {
                normalizeBitrateKbps(bitrateKbps ?: DEFAULT_OPUS_BITRATE_KBPS)
            } else {
                null
            }
            return AudioConfigPayload(
                sampleRate = SAMPLE_RATE_HZ,
                channels = normChannels,
                codec = normCodec,
                bitrateKbps = normBitrate,
            )
        }

        /**
         * Serializes [buildAudioConfig] to UTF-8 JSON bytes for `AUDIO_CONFIG (0x03)`.
         */
        fun buildAudioConfigBytes(
            channels: Int = CHANNEL_COUNT,
            codec: String = CODEC_PCM_S16LE,
            bitrateKbps: Int? = null,
        ): ByteArray =
            CcftJson.encodeToString(buildAudioConfig(channels, codec, bitrateKbps))
                .toByteArray(Charsets.UTF_8)

        /**
         * Selects the silence buffer when [muted] is `true`, otherwise returns [capturedPcm]
         * without allocating a new byte array.
         */
        fun selectFramePayload(
            capturedPcm: ByteArray,
            silenceBuffer: ByteArray,
            muted: Boolean,
        ): ByteArray = if (muted) silenceBuffer else capturedPcm

        /**
         * Computes an [AudioRecord] internal buffer size at least 4 frames (80 ms) long
         * and aligned to an exact multiple of [frameSizeBytes].
         */
        fun calculateBufferSizeBytes(
            minBufferBytes: Int,
            frameSizeBytes: Int = FRAME_SIZE_BYTES,
        ): Int {
            val unitBytes = frameSizeBytes.coerceAtLeast(BYTES_PER_SAMPLE)
            val minTarget = unitBytes * 4
            if (minBufferBytes <= 0) return minTarget
            val candidate = maxOf(minBufferBytes, minTarget)
            val remainder = candidate % unitBytes
            return if (remainder == 0) {
                candidate
            } else {
                candidate + (unitBytes - remainder)
            }
        }

        internal enum class ReadStepDecision {
            ADVANCE,
            RETRY_FRAME,
            ABORT_CAPTURE,
        }

        /**
         * Classifies an `AudioRecord.read` return value given how many bytes [filledBefore]
         * have already been accumulated into the current 20 ms frame.
         * Any negative error code aborts capture immediately (discarding partial bytes).
         */
        internal fun evaluateReadStep(read: Int, filledBefore: Int): ReadStepDecision = when {
            read < 0 -> ReadStepDecision.ABORT_CAPTURE
            read == 0 && filledBefore == 0 -> ReadStepDecision.ABORT_CAPTURE
            read == 0 -> ReadStepDecision.RETRY_FRAME
            else -> ReadStepDecision.ADVANCE
        }
    }
}

internal data class AudioCaptureSession(
    val record: AudioRecord,
    val opusEncoder: OpusFrameEncoder?,
    val activeChannels: Int,
    val activeCodec: String,
    val activeBitrateKbps: Int,
    val frameSizeBytes: Int,
)

internal class OpusFrameEncoder private constructor(
    private val codec: MediaCodec,
) {
    private val bufferInfo = MediaCodec.BufferInfo()
    private var outputScratch = ByteArray(4096)

    fun encodeFrame(
        pcm: ByteArray,
        length: Int,
        ptsUs: Long,
        onEncoded: (ByteArray, Int, Long) -> Unit,
    ): Boolean {
        try {
            val inIndex = codec.dequeueInputBuffer(INPUT_TIMEOUT_US)
            if (inIndex >= 0) {
                val inputBuf = codec.getInputBuffer(inIndex)
                if (inputBuf != null) {
                    inputBuf.clear()
                    inputBuf.put(pcm, 0, length)
                    codec.queueInputBuffer(inIndex, 0, length, ptsUs, 0)
                } else {
                    codec.queueInputBuffer(inIndex, 0, 0, ptsUs, 0)
                }
            }

            while (true) {
                val outIndex = codec.dequeueOutputBuffer(bufferInfo, 0L)
                when {
                    outIndex == MediaCodec.INFO_TRY_AGAIN_LATER -> break
                    outIndex == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> continue
                    outIndex >= 0 -> {
                        try {
                            val isConfig = (bufferInfo.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0
                            if (!isConfig && bufferInfo.size > 0) {
                                val outBuf = codec.getOutputBuffer(outIndex)
                                if (outBuf != null) {
                                    if (outputScratch.size < bufferInfo.size) {
                                        outputScratch = ByteArray(bufferInfo.size)
                                    }
                                    outBuf.position(bufferInfo.offset)
                                    outBuf.limit(bufferInfo.offset + bufferInfo.size)
                                    outBuf.get(outputScratch, 0, bufferInfo.size)
                                    val packetPtsUs = if (bufferInfo.presentationTimeUs > 0L) {
                                        bufferInfo.presentationTimeUs
                                    } else {
                                        ptsUs
                                    }
                                    onEncoded(outputScratch, bufferInfo.size, packetPtsUs)
                                }
                            }
                        } finally {
                            codec.releaseOutputBuffer(outIndex, false)
                        }
                    }
                    else -> break
                }
            }
            return true
        } catch (e: Exception) {
            Log.w(TAG, "OpusFrameEncoder.encodeFrame failed: ${e.message}", e)
            return false
        }
    }

    fun stopAndRelease() {
        try {
            codec.stop()
        } catch (_: Exception) {}
        try {
            codec.release()
        } catch (_: Exception) {}
    }

    companion object {
        private const val TAG = "OpusFrameEncoder"
        private const val INPUT_TIMEOUT_US = 10_000L

        fun createOrNull(
            channels: Int,
            bitrateKbps: Int,
            frameSizeBytes: Int,
        ): OpusFrameEncoder? {
            var codec: MediaCodec? = null
            return try {
                codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_OPUS)
                val format = MediaFormat.createAudioFormat(
                    MediaFormat.MIMETYPE_AUDIO_OPUS,
                    AudioStreamEngine.SAMPLE_RATE_HZ,
                    channels,
                ).apply {
                    setInteger(MediaFormat.KEY_BIT_RATE, bitrateKbps * 1_000)
                    setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, frameSizeBytes * 2)
                }
                codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                codec.start()
                OpusFrameEncoder(codec)
            } catch (e: Exception) {
                Log.w(TAG, "Failed to configure MediaCodec Opus encoder: ${e.message}")
                try {
                    codec?.release()
                } catch (_: Exception) {}
                null
            }
        }
    }
}

/**
 * Serializes [start] and [stop] calls across threads without deadlocking against [onWorkerExit],
 * guaranteeing any prior audio resource and worker thread are stopped, joined, and released
 * before a subsequent resource can be constructed.
 */
internal class AudioLifecycleCoordinator<R : Any>(
    private val stopResource: (R) -> Unit,
    private val releaseResource: (R) -> Unit,
) {
    private val startStopLock = Any()
    private val stateLock = Any()
    private val running = AtomicBoolean(false)

    private var activeResource: R? = null
    private var activeThread: Thread? = null

    val isActive: Boolean
        get() = running.get()

    fun start(
        createAndStart: () -> R?,
        spawnWorker: (R) -> Thread,
    ): Boolean {
        synchronized(startStopLock) {
            val staleThread = synchronized(stateLock) {
                if (running.get()) return true
                activeThread.also { activeThread = null }
            }
            joinThread(staleThread)

            val resource = createAndStart() ?: return false
            synchronized(stateLock) {
                activeResource = resource
                running.set(true)
                try {
                    activeThread = spawnWorker(resource)
                } catch (e: Throwable) {
                    running.set(false)
                    activeResource = null
                    activeThread = null
                    try {
                        stopResource(resource)
                    } catch (_: Exception) {}
                    try {
                        releaseResource(resource)
                    } catch (_: Exception) {}
                    throw e
                }
            }
            return true
        }
    }

    fun stop(): Boolean = synchronized(startStopLock) {
        val (resource, thread) = synchronized(stateLock) {
            val wasRunning = running.getAndSet(false)
            val res = activeResource
            val thr = activeThread
            if (!wasRunning && res == null && thr == null) {
                return false
            }
            activeResource = null
            activeThread = null
            res to thr
        }

        if (resource != null) {
            try {
                stopResource(resource)
            } catch (_: Exception) {}
        }

        joinThread(thread)

        if (resource != null) {
            try {
                releaseResource(resource)
            } catch (_: Exception) {}
        }
        true
    }

    fun onWorkerExit(resource: R): Boolean {
        val orphan = synchronized(stateLock) {
            if (activeResource === resource) {
                running.set(false)
                activeResource = null
                resource
            } else {
                null
            }
        }
        if (orphan != null) {
            try {
                stopResource(orphan)
            } catch (_: Exception) {}
            try {
                releaseResource(orphan)
            } catch (_: Exception) {}
        }
        synchronized(stateLock) {
            if (activeThread === Thread.currentThread()) {
                activeThread = null
            }
        }
        return orphan != null
    }

    private fun joinThread(thread: Thread?) {
        if (thread != null && thread !== Thread.currentThread()) {
            try {
                thread.join(500)
                if (thread.isAlive) {
                    thread.interrupt()
                    thread.join(100)
                }
            } catch (_: InterruptedException) {
                Thread.currentThread().interrupt()
            }
        }
    }
}
