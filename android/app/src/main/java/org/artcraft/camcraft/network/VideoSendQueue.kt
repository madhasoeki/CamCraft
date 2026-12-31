package org.artcraft.camcraft.network

import org.artcraft.camcraft.protocol.CcftFlags
import org.artcraft.camcraft.protocol.PacketType

/**
 * Small bounded hand-off between the `MediaCodec` drain thread and the socket writer thread.
 *
 * The encoder never blocks on the network: when the link cannot keep up, the queue throws away
 * stale frames instead of letting them pile up (which would add latency the PC can never recover):
 *
 * - `VIDEO_CONFIG` is always kept (an older queued config is replaced by the newer one).
 * - A keyframe arriving at a full queue replaces every queued frame: it does not depend on them.
 * - A P-frame arriving at a full queue is dropped together with every queued P-frame, because
 *   later P-frames cannot be decoded once one is missing. The queue then drops P-frames until the
 *   next keyframe and asks the encoder for one through [requestKeyframe] (rate-limited).
 *
 * Payloads are copied into pooled buffers, so steady-state streaming does not allocate.
 * [offer] runs on the encoder thread, [take] on the writer thread, [close] on any thread.
 */
class VideoSendQueue(
    private val maxQueuedFrames: Int = DEFAULT_MAX_QUEUED_FRAMES,
    private val keyframeRequestCooldownNs: Long = DEFAULT_KEYFRAME_REQUEST_COOLDOWN_NS,
    private val nanoTime: () -> Long = System::nanoTime,
    private val requestKeyframe: () -> Unit,
) {
    init {
        require(maxQueuedFrames >= 1) { "maxQueuedFrames must be >= 1, was $maxQueuedFrames" }
    }

    /** One queued packet. Valid only between [take] and [recycle]. */
    class Packet internal constructor() {
        var type: PacketType = PacketType.VIDEO_FRAME
            internal set
        var flags: Int = CcftFlags.NONE
            internal set
        var ptsUs: Long = 0
            internal set
        var data: ByteArray = EMPTY
            internal set
        var length: Int = 0
            internal set

        /** Caller-defined camera configuration the packet belongs to (opaque to the queue). */
        var cameraConfigId: Long = 0
            internal set

        /** Caller-defined encoder generation the packet came from (opaque to the queue). */
        var encoderGeneration: Long = 0
            internal set

        /** When the encoder delivered the packet (`System.nanoTime()`). */
        var queuedAtNs: Long = 0
            internal set

        val isKeyframe: Boolean
            get() = type == PacketType.VIDEO_FRAME && (flags and CcftFlags.KEYFRAME) != 0

        internal fun fill(
            type: PacketType,
            flags: Int,
            ptsUs: Long,
            src: ByteArray,
            offset: Int,
            length: Int,
            cameraConfigId: Long,
            encoderGeneration: Long,
        ) {
            if (data.size < length) {
                data = ByteArray(maxOf(length, data.size * 2, MIN_BUFFER_BYTES))
            }
            System.arraycopy(src, offset, data, 0, length)
            this.type = type
            this.flags = flags
            this.ptsUs = ptsUs
            this.length = length
            this.cameraConfigId = cameraConfigId
            this.encoderGeneration = encoderGeneration
        }
    }

    private val lock = Object()
    private val queue = ArrayDeque<Packet>()
    private val pool = ArrayDeque<Packet>()
    private var closed = false
    private var awaitingKeyframe = false
    private var lastKeyframeRequestNs: Long? = null
    private var newestGeneration = Long.MIN_VALUE

    /** Video frames discarded because the link was congested (since creation). */
    @Volatile
    var droppedFrames: Long = 0
        private set

    /** Number of packets currently waiting to be written. */
    val size: Int
        get() = synchronized(lock) { queue.size }

    /**
     * Queues a copy of `payload[offset, offset + length)`.
     *
     * [cameraConfigId] and [encoderGeneration] are carried through to [Packet] so the writer can
     * check, at send time, that the packet still belongs to the current pipeline. Generations only
     * grow: a packet older than the newest generation seen is rejected before it can touch the
     * queue (so a late callback from a retired encoder cannot evict the new encoder's
     * `VIDEO_CONFIG`), and the first packet of a newer generation discards queued packets of older
     * generations, which the writer would reject anyway.
     *
     * @return `true` if the packet was queued, `false` if it was dropped or the queue is closed.
     */
    fun offer(
        type: PacketType,
        flags: Int,
        ptsUs: Long,
        payload: ByteArray,
        offset: Int,
        length: Int,
        cameraConfigId: Long = 0L,
        encoderGeneration: Long = 0L,
    ): Boolean {
        require(offset >= 0 && length >= 0 && offset + length <= payload.size) {
            "Invalid payload slice: offset=$offset, length=$length, size=${payload.size}"
        }

        val queuedAtNs = nanoTime()
        var askForKeyframe = false
        val accepted = synchronized(lock) {
            if (closed) return false
            if (encoderGeneration < newestGeneration) return false
            if (encoderGeneration > newestGeneration) {
                newestGeneration = encoderGeneration
                removeWhere { it.encoderGeneration < encoderGeneration }
            }

            when (type) {
                PacketType.VIDEO_CONFIG -> {
                    removeWhere { it.type == PacketType.VIDEO_CONFIG }
                    enqueue(type, flags, ptsUs, payload, offset, length, cameraConfigId, encoderGeneration, queuedAtNs)
                    true
                }
                PacketType.VIDEO_FRAME -> {
                    val isKeyframe = (flags and CcftFlags.KEYFRAME) != 0
                    if (isKeyframe) {
                        if (queuedFrameCount() >= maxQueuedFrames) {
                            droppedFrames += removeWhere { it.type == PacketType.VIDEO_FRAME }
                        }
                        awaitingKeyframe = false
                        enqueue(type, flags, ptsUs, payload, offset, length, cameraConfigId, encoderGeneration, queuedAtNs)
                        true
                    } else if (awaitingKeyframe) {
                        droppedFrames++
                        askForKeyframe = shouldRequestKeyframe()
                        false
                    } else if (queuedFrameCount() >= maxQueuedFrames) {
                        droppedFrames += removeWhere { it.type == PacketType.VIDEO_FRAME && !it.isKeyframe } + 1
                        awaitingKeyframe = true
                        askForKeyframe = shouldRequestKeyframe()
                        false
                    } else {
                        enqueue(type, flags, ptsUs, payload, offset, length, cameraConfigId, encoderGeneration, queuedAtNs)
                        true
                    }
                }
                else -> {
                    enqueue(type, flags, ptsUs, payload, offset, length, cameraConfigId, encoderGeneration, queuedAtNs)
                    true
                }
            }
        }

        // Outside the lock: the callback talks to MediaCodec.
        if (askForKeyframe) requestKeyframe()
        return accepted
    }

    /** Blocks until a packet is available. Returns `null` once the queue is closed. */
    fun take(): Packet? = synchronized(lock) {
        while (queue.isEmpty() && !closed) {
            lock.wait()
        }
        if (closed) null else queue.removeFirst()
    }

    /** Non-blocking variant of [take]. */
    fun poll(): Packet? = synchronized(lock) {
        if (closed) null else queue.removeFirstOrNull()
    }

    /** Returns a packet obtained from [take]/[poll] to the buffer pool. */
    fun recycle(packet: Packet) {
        synchronized(lock) {
            if (!closed && pool.size < POOL_LIMIT) pool.addLast(packet)
        }
    }

    /** Wakes the writer, discards queued packets, and rejects further [offer] calls. */
    fun close() {
        synchronized(lock) {
            closed = true
            queue.clear()
            pool.clear()
            lock.notifyAll()
        }
    }

    private fun enqueue(
        type: PacketType,
        flags: Int,
        ptsUs: Long,
        payload: ByteArray,
        offset: Int,
        length: Int,
        cameraConfigId: Long,
        encoderGeneration: Long,
        queuedAtNs: Long,
    ) {
        val packet = pool.removeLastOrNull() ?: Packet()
        packet.fill(type, flags, ptsUs, payload, offset, length, cameraConfigId, encoderGeneration)
        packet.queuedAtNs = queuedAtNs
        queue.addLast(packet)
        lock.notifyAll()
    }

    private fun queuedFrameCount(): Int = queue.count { it.type == PacketType.VIDEO_FRAME }

    /** Removes matching packets, returns them to the pool, and reports how many were removed. */
    private inline fun removeWhere(predicate: (Packet) -> Boolean): Int {
        var removed = 0
        val iterator = queue.iterator()
        while (iterator.hasNext()) {
            val packet = iterator.next()
            if (predicate(packet)) {
                iterator.remove()
                if (pool.size < POOL_LIMIT) pool.addLast(packet)
                removed++
            }
        }
        return removed
    }

    private fun shouldRequestKeyframe(): Boolean {
        val now = nanoTime()
        val last = lastKeyframeRequestNs
        if (last != null && now - last < keyframeRequestCooldownNs) return false
        lastKeyframeRequestNs = now
        return true
    }

    companion object {
        /** 3 frames = 50 ms at 60 FPS before frames start being dropped. */
        const val DEFAULT_MAX_QUEUED_FRAMES = 3

        /** Re-ask the encoder for an IDR at most every 300 ms while waiting for one. */
        const val DEFAULT_KEYFRAME_REQUEST_COOLDOWN_NS = 300_000_000L

        private const val POOL_LIMIT = 8
        private const val MIN_BUFFER_BYTES = 64 * 1024
        private val EMPTY = ByteArray(0)
    }
}
