package org.artcraft.camcraft.network

import java.io.DataInputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.io.PushbackInputStream
import java.net.SocketTimeoutException
import java.security.SecureRandom
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.serialization.SerializationException
import org.artcraft.camcraft.protocol.CcftPacket
import org.artcraft.camcraft.protocol.PacketType
import org.artcraft.camcraft.protocol.PairChallenge
import org.artcraft.camcraft.protocol.PairResponse
import org.artcraft.camcraft.protocol.PairReveal
import org.artcraft.camcraft.protocol.PairState
import org.artcraft.camcraft.protocol.PairStatus
import org.artcraft.camcraft.protocol.Pairing

/** An unknown PC waiting for the user's decision, for at most [timeoutMs] from now. */
class PairingRequest(
    val clientName: String,
    val address: String,
    val code: String,
    timeoutMs: Long,
) {
    private val deadlineNs = System.nanoTime() + timeoutMs * 1_000_000L
    private val answer = AtomicReference<PairState?>(null)

    /** [PairState.APPROVED] or [PairState.DENIED]; null until the user answers. */
    internal val decision: PairState?
        get() = answer.get()

    internal val isExpired: Boolean
        get() = System.nanoTime() - deadlineNs >= 0

    /** Records the user's answer; only the first one counts, and none after the deadline. */
    fun answer(allow: Boolean) {
        if (isExpired) return
        answer.compareAndSet(null, if (allow) PairState.APPROVED else PairState.DENIED)
    }
}

/** Holds the single approval request that may be on screen (`docs/PROTOCOL.md` §6.5). */
class PairingPrompt {
    private val _request = MutableStateFlow<PairingRequest?>(null)
    val request: StateFlow<PairingRequest?> = _request.asStateFlow()

    internal fun tryShow(request: PairingRequest): Boolean = _request.compareAndSet(null, request)

    internal fun dismiss(request: PairingRequest) {
        _request.compareAndSet(request, null)
    }
}

/** An approved connection. Continue reading from [input], which may hold bytes already received. */
class AuthorizedDesktop(
    val publicKey: String,
    val input: DataInputStream,
)

/**
 * Server side of Wi-Fi pairing. Nothing about the phone or its camera is sent to a peer until
 * [authorize] returns a result.
 */
class PairingGate(
    private val store: PairedDesktopStore,
    private val prompt: PairingPrompt,
    private val responseTimeoutMs: Long = 10_000L,
    private val approvalTimeoutMs: Long = 60_000L,
    private val random: SecureRandom = SecureRandom(),
) {
    /** Transport hooks for one connection. */
    class Transport(
        val input: InputStream,
        val output: OutputStream,
        val address: String,
        val setReadTimeoutMs: (Int) -> Unit,
        val shutdownOutput: () -> Unit,
        val close: () -> Unit,
    )

    /**
     * Runs the handshake with blocking I/O; call it on an I/O dispatcher. Returns null when the peer
     * was refused, after which the caller closes the connection.
     *
     * [reserveSession] claims the single streaming session just before the peer is told it is approved,
     * so an approved PC never waits in silence. The caller releases it, also when this method throws.
     *
     * @throws IOException if the connection fails or the peer breaks the framing rules.
     */
    suspend fun authorize(
        transport: Transport,
        isSessionActive: () -> Boolean,
        reserveSession: suspend () -> Boolean,
    ): AuthorizedDesktop? =
        runHandshake(transport, isSessionActive, reserveSession) ?: run {
            drainRefusedPeer(transport)
            null
        }

    /**
     * Reads what the refused peer still sends until it hangs up. Closing with unread data resets the
     * connection, and Windows then discards the PAIR_STATUS that explains the refusal.
     */
    private suspend fun drainRefusedPeer(transport: Transport) {
        try {
            transport.shutdownOutput()
            transport.setReadTimeoutMs(DRAIN_TIMEOUT_MS)
            closingAfter(DRAIN_TIMEOUT_MS.toLong(), transport) {
                val discarded = ByteArray(1024)
                while (transport.input.read(discarded) >= 0) { /* discard */ }
            }
        } catch (_: IOException) {
            // The peer is gone or took too long; the caller closes the connection either way.
        }
    }

    private suspend fun runHandshake(
        transport: Transport,
        isSessionActive: () -> Boolean,
        reserveSession: suspend () -> Boolean,
    ): AuthorizedDesktop? {
        if (isSessionActive()) {
            sendInTime(transport, PairStatus(PairState.BUSY).toPacket(nowUs()))
            return null
        }
        val input = PushbackInputStream(transport.input)
        val packets = DataInputStream(input)

        val nonce = ByteArray(Pairing.NONCE_BYTES).also(random::nextBytes)
        val commitment = Pairing.commitment(nonce)
        sendInTime(
            transport,
            PairChallenge(Pairing.VERSION, Pairing.encodeHex(commitment)).toPacket(nowUs()),
        )

        val response = closingAfter(responseTimeoutMs, transport) {
            transport.setReadTimeoutMs(responseTimeoutMs.toInt())
            readResponse(transport, packets)
        } ?: return null

        val publicKeyBytes = Pairing.decodeHex(response.publicKey)
        val clientNonce = Pairing.decodeHex(response.clientNonce)
        if (publicKeyBytes == null || clientNonce == null || !Pairing.verify(commitment, response)) {
            sendInTime(transport, PairStatus(PairState.INVALID).toPacket(nowUs()))
            return null
        }
        // Re-encoded so that upper- and lowercase hex name the same PC.
        val publicKey = Pairing.encodeHex(publicKeyBytes)

        if (!store.isPaired(publicKey)) {
            val request = PairingRequest(
                clientName = sanitizeClientName(response.clientName),
                address = transport.address,
                code = Pairing.code(nonce, clientNonce, publicKeyBytes),
                timeoutMs = approvalTimeoutMs,
            )
            if (!prompt.tryShow(request)) {
                sendInTime(transport, PairStatus(PairState.BUSY).toPacket(nowUs()))
                return null
            }
            val outcome = try {
                sendInTime(transport, PairReveal(Pairing.encodeHex(nonce)).toPacket(nowUs()))
                closingAfter(approvalTimeoutMs + CLOSE_GRACE_MS, transport) {
                    awaitDecision(transport, input, packets, request)
                }
            } finally {
                prompt.dismiss(request)
            }
            if (outcome != PairState.APPROVED) {
                outcome?.let { sendInTime(transport, PairStatus(it).toPacket(nowUs())) }
                return null
            }
            store.add(PairedDesktop(publicKey, request.clientName))
        }

        // Another PC may have started streaming while the user was deciding.
        if (!reserveSession()) {
            sendInTime(transport, PairStatus(PairState.BUSY).toPacket(nowUs()))
            return null
        }
        sendInTime(transport, PairStatus(PairState.APPROVED).toPacket(nowUs()))
        return AuthorizedDesktop(publicKey, packets)
    }

    /** Returns null if the peer sent anything other than one response and heartbeats. */
    private fun readResponse(transport: Transport, packets: DataInputStream): PairResponse? {
        while (true) {
            val packet = CcftPacket.readPacket(packets, Pairing.MAX_PAYLOAD_BYTES)
            when (packet.header.packetType) {
                PacketType.PAIR_RESPONSE -> return try {
                    packet.decodeJson<PairResponse>()
                } catch (_: SerializationException) {
                    transport.sendStatus(PairState.INVALID)
                    null
                } catch (_: IllegalArgumentException) {
                    transport.sendStatus(PairState.INVALID)
                    null
                }
                else -> if (!answerHeartbeat(transport, packet)) return null
            }
        }
    }

    /** Waits for the user while answering heartbeats; null means the peer broke the rules or left. */
    private fun awaitDecision(
        transport: Transport,
        input: PushbackInputStream,
        packets: DataInputStream,
        request: PairingRequest,
    ): PairState? {
        while (true) {
            // Read before the decision, so an answer given just in time is never missed.
            val expired = request.isExpired
            request.decision?.let { return it }
            if (expired) return PairState.EXPIRED

            // Poll one byte only: a timeout inside a packet would lose the bytes already read.
            transport.setReadTimeoutMs(DECISION_POLL_MS)
            val first = try {
                input.read()
            } catch (_: SocketTimeoutException) {
                continue
            }
            if (first < 0) return null
            input.unread(first)
            transport.setReadTimeoutMs(responseTimeoutMs.toInt())
            if (!answerHeartbeat(transport, CcftPacket.readPacket(packets, Pairing.MAX_PAYLOAD_BYTES))) {
                return null
            }
        }
    }

    private fun answerHeartbeat(transport: Transport, packet: CcftPacket): Boolean =
        when (packet.header.packetType) {
            PacketType.HEARTBEAT_PING -> {
                transport.send(CcftPacket.heartbeatPong(packet.header.ptsUs))
                true
            }
            PacketType.HEARTBEAT_PONG -> true
            else -> false
        }

    /** Closes the transport if [block] is still blocked after [timeoutMs], even if bytes trickle in. */
    private suspend fun <T> closingAfter(
        timeoutMs: Long,
        transport: Transport,
        block: () -> T,
    ): T = coroutineScope {
        val watchdog = launch {
            delay(timeoutMs)
            transport.close()
        }
        try {
            block()
        } finally {
            watchdog.cancel()
        }
    }

    /** Sends [packet], closing the transport if a peer that stopped reading blocks the write. */
    private suspend fun sendInTime(transport: Transport, packet: CcftPacket) =
        closingAfter(responseTimeoutMs, transport) { transport.send(packet) }

    private fun Transport.send(packet: CcftPacket) = packet.encodeTo(output, flush = true)

    private fun Transport.sendStatus(state: PairState) = send(PairStatus(state).toPacket(nowUs()))

    private fun nowUs(): Long = System.nanoTime() / 1_000L

    companion object {
        private const val DECISION_POLL_MS = 200
        private const val DRAIN_TIMEOUT_MS = 1_000
        private const val CLOSE_GRACE_MS = 2_000L
        private const val MAX_CLIENT_NAME_CHARS = 64

        /**
         * Makes a peer-supplied name safe to display: no control or invisible formatting characters
         * (which could reorder the dialog text), at most 64 characters.
         */
        internal fun sanitizeClientName(raw: String): String {
            val name = StringBuilder()
            var count = 0
            for (codePoint in raw.codePoints()) {
                if (count == MAX_CLIENT_NAME_CHARS) break
                when (Character.getType(codePoint).toByte()) {
                    Character.CONTROL,
                    Character.FORMAT,
                    Character.SURROGATE,
                    Character.UNASSIGNED,
                    Character.PRIVATE_USE,
                    Character.LINE_SEPARATOR,
                    Character.PARAGRAPH_SEPARATOR,
                    -> Unit
                    else -> {
                        name.appendCodePoint(codePoint)
                        count++
                    }
                }
            }
            return name.toString().trim().ifEmpty { "Unknown PC" }
        }
    }
}
