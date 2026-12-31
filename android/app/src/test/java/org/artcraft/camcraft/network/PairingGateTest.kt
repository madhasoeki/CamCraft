package org.artcraft.camcraft.network

import java.io.BufferedInputStream
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.EOFException
import java.io.IOException
import java.io.OutputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketException
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.util.concurrent.ConcurrentLinkedQueue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.artcraft.camcraft.protocol.CcftPacket
import org.artcraft.camcraft.protocol.ControlCmd
import org.artcraft.camcraft.protocol.PacketType
import org.artcraft.camcraft.protocol.PairChallenge
import org.artcraft.camcraft.protocol.PairResponse
import org.artcraft.camcraft.protocol.PairReveal
import org.artcraft.camcraft.protocol.PairState
import org.artcraft.camcraft.protocol.PairStatus
import org.artcraft.camcraft.protocol.Pairing
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Attacks and uses [PairingGate] over real loopback sockets, as a PC on the LAN would. */
class PairingGateTest {

    private var saved: String? = null
    private val store = PairedDesktopStore(load = { saved }, save = { saved = it })
    private val prompt = PairingPrompt()

    /** Keeps every PC reachable: the garbage collector closes the socket of an unreachable one. */
    private val connectedPcs = ConcurrentLinkedQueue<Pc>()

    private class Pc(private val keys: KeyPair, private val socket: Socket) {
        val input = DataInputStream(BufferedInputStream(socket.getInputStream()))
        val clientNonce = ByteArray(Pairing.NONCE_BYTES) { 5 }
        val publicKey: ByteArray = keys.public.encoded.takeLast(Pairing.PUBLIC_KEY_BYTES).toByteArray()
        lateinit var commitment: ByteArray

        fun sendRaw(byte: Byte) = socket.getOutputStream().write(byte.toInt())

        fun close() = socket.close()

        fun send(packet: CcftPacket) = packet.encodeTo(socket.getOutputStream(), flush = true)

        /** Next packet that is not a heartbeat; fails if anything but pairing traffic arrives. */
        fun next(): CcftPacket {
            while (true) {
                val packet = CcftPacket.readPacket(input)
                when (packet.header.packetType) {
                    PacketType.HEARTBEAT_PONG -> Unit
                    PacketType.PAIR_CHALLENGE, PacketType.PAIR_REVEAL, PacketType.PAIR_STATUS -> return packet
                    else -> throw AssertionError("leaked ${packet.header.packetType} before approval")
                }
            }
        }

        fun status(): PairState = next().decodeJson<PairStatus>().state

        fun readChallenge() {
            commitment = Pairing.decodeHex(next().decodeJson<PairChallenge>().commitment)!!
        }

        fun response(signedCommitment: ByteArray = commitment): PairResponse {
            val signature = Signature.getInstance("SHA256withECDSA").run {
                initSign(keys.private)
                update(Pairing.message(signedCommitment, clientNonce, publicKey))
                sign()
            }
            return PairResponse(
                clientName = "desk",
                publicKey = Pairing.encodeHex(publicKey),
                clientNonce = Pairing.encodeHex(clientNonce),
                signature = Pairing.encodeHex(signature),
            )
        }

        fun respond() {
            readChallenge()
            send(response().toPacket(0))
        }

        fun assertClosedWithoutMoreData() {
            try {
                val leaked = next()
                throw AssertionError("unexpected ${leaked.header.packetType}")
            } catch (_: EOFException) {
            } catch (_: SocketException) {
                // Reset by the phone. A read timeout is not caught: the connection is still open then.
            }
        }
    }

    private fun newKeys(): KeyPair = KeyPairGenerator.getInstance("EC").run {
        initialize(ECGenParameterSpec("secp256r1"))
        generateKeyPair()
    }

    /** Connects a PC; the result completes when the gate decides, after which a refusal is closed. */
    private fun CoroutineScope.connect(
        keys: KeyPair = newKeys(),
        gate: PairingGate = PairingGate(store, prompt),
        sessionActive: Boolean = false,
        output: (Socket) -> OutputStream = Socket::getOutputStream,
        reserveSession: suspend () -> Boolean = { true },
    ): Pair<Pc, Deferred<AuthorizedDesktop?>> {
        val server = ServerSocket(0, 1, InetAddress.getLoopbackAddress())
        val client = Socket(server.inetAddress, server.localPort).apply { soTimeout = 5_000 }
        val socket = server.accept()
        server.close()
        val result = async(Dispatchers.IO) {
            val transport = PairingGate.Transport(
                input = BufferedInputStream(socket.getInputStream()),
                output = output(socket),
                address = "192.168.1.7",
                setReadTimeoutMs = { socket.soTimeout = it },
                shutdownOutput = { socket.shutdownOutput() },
                close = { socket.close() },
            )
            val authorized = try {
                gate.authorize(transport, { sessionActive }, reserveSession)
            } catch (_: IOException) {
                null
            }
            if (authorized == null) socket.close()
            authorized
        }
        return Pc(keys, client).also(connectedPcs::add) to result
    }

    private suspend fun shownRequest(): PairingRequest = prompt.request.first { it != null }!!

    private fun runTest(block: suspend CoroutineScope.() -> Unit) = runBlocking(Dispatchers.IO) {
        withTimeout(20_000, block)
    }

    @Test
    fun unknownPcIsAskedOnceThenAcceptedAutomatically() = runTest {
        val keys = newKeys()
        val (pc, result) = connect(keys)
        pc.respond()
        val nonce = Pairing.decodeHex(pc.next().decodeJson<PairReveal>().nonce)!!
        assertArrayEquals(pc.commitment, Pairing.commitment(nonce))
        val request = shownRequest()
        assertEquals("desk", request.clientName)
        assertEquals("192.168.1.7", request.address)
        assertEquals(Pairing.code(nonce, pc.clientNonce, pc.publicKey), request.code)

        pc.send(CcftPacket.heartbeatPing(1))
        val pong = CcftPacket.readPacket(pc.input)
        assertEquals(PacketType.HEARTBEAT_PONG, pong.header.packetType)
        assertEquals("nothing about the phone before approval", 0, pong.payload.size)
        request.answer(true)
        assertEquals(PairState.APPROVED, pc.status())
        val authorized = result.await()!!
        assertNull(prompt.request.value)

        // The session continues on the same stream without losing bytes.
        pc.send(CcftPacket.controlCmd(2, ControlCmd.RequestKeyframe))
        assertEquals(PacketType.CONTROL_CMD, CcftPacket.readPacket(authorized.input).header.packetType)

        // Survives an app restart, and a saved PC sees no reveal and no prompt.
        val restarted = PairedDesktopStore(load = { saved }, save = { saved = it })
        val (again, second) = connect(keys, PairingGate(restarted, prompt))
        again.respond()
        assertEquals(PairState.APPROVED, again.status())
        assertNotNull(second.await())
        assertNull(prompt.request.value)
    }

    @Test
    fun removedPcMustAskAgain() = runTest {
        val keys = newKeys()
        val key = Pairing.encodeHex(keys.public.encoded.takeLast(65).toByteArray())
        store.add(PairedDesktop(key, "desk"))
        store.remove(key)
        val (pc, result) = connect(keys)
        pc.respond()
        assertEquals(PacketType.PAIR_REVEAL, pc.next().header.packetType)
        shownRequest().answer(false)
        assertEquals(PairState.DENIED, pc.status())
        assertNull(result.await())
        assertFalse(store.isPaired(key))
    }

    @Test
    fun forgedAndReplayedResponsesNeverReachTheUserOrTheSavedList() = runTest {
        val keys = newKeys()
        val key = Pairing.encodeHex(keys.public.encoded.takeLast(65).toByteArray())
        store.add(PairedDesktop(key, "desk"))
        val forgeries = listOf<Pc.() -> PairResponse>(
            { response(signedCommitment = ByteArray(32)) },
            { response().copy(signature = "00") },
            { response().copy(clientNonce = "00") },
            { response().copy(publicKey = "zz") },
        )
        forgeries.forEach { forge ->
            val (pc, result) = connect(keys)
            pc.readChallenge()
            pc.send(pc.forge().toPacket(0))
            assertEquals(PairState.INVALID, pc.status())
            pc.assertClosedWithoutMoreData()
            assertNull(result.await())
            assertNull(prompt.request.value)
        }
    }

    @Test
    fun otherPacketsBeforeApprovalCloseTheConnection() = runTest {
        val packets = listOf(
            CcftPacket.controlCmd(0, ControlCmd.RequestKeyframe),
            CcftPacket.fromParts(PacketType.PAIR_RESPONSE, 0, 0, ByteArray(Pairing.MAX_PAYLOAD_BYTES + 1)),
        )
        packets.forEach { packet ->
            val (pc, result) = connect()
            pc.readChallenge()
            pc.send(packet)
            pc.assertClosedWithoutMoreData()
            assertNull(result.await())
        }

        val (pc, result) = connect()
        pc.respond()
        pc.next()
        pc.send(pc.response().toPacket(0))
        assertNull("second response", result.await())
        assertNull(prompt.request.value)
        assertTrue(store.desktops.value.isEmpty())
    }

    @Test
    fun malformedJsonIsInvalid() = runTest {
        val (pc, result) = connect()
        pc.readChallenge()
        pc.send(CcftPacket.fromParts(PacketType.PAIR_RESPONSE, 0, 0, "{".toByteArray()))
        assertEquals(PairState.INVALID, pc.status())
        assertNull(result.await())
    }

    @Test
    fun silentOrTricklingPeersAreClosedOnTime() = runTest {
        val gate = PairingGate(store, prompt, responseTimeoutMs = 300)
        val (_, silent) = connect(gate = gate)
        assertNull(withTimeout(3_000) { silent.await() })

        val (pc, trickling) = connect(gate = gate)
        pc.readChallenge()
        val bytes = CcftPacket.heartbeatPing(0).toByteArray()
        val started = System.nanoTime()
        try {
            while (!trickling.isCompleted && System.nanoTime() - started < 3_000_000_000L) {
                for (byte in bytes) {
                    pc.sendRaw(byte)
                    Thread.sleep(50)
                }
            }
        } catch (_: IOException) {
            // Closed by the gate, as expected.
        }
        assertNull(withTimeout(1_000) { trickling.await() })
        assertTrue(System.nanoTime() - started < 2_500_000_000L)
    }

    @Test
    fun unansweredRequestExpiresAndLateAnswerIsIgnored() = runTest {
        val (pc, result) = connect(gate = PairingGate(store, prompt, approvalTimeoutMs = 400))
        pc.respond()
        pc.next()
        val request = shownRequest()
        assertEquals(PairState.EXPIRED, pc.status())
        assertNull(result.await())
        assertNull(prompt.request.value)
        request.answer(true)
        assertTrue(store.desktops.value.isEmpty())
    }

    /** Answers while the gate is blocked inside a heartbeat that straddles the deadline. */
    private suspend fun CoroutineScope.answerDuringSlowHeartbeat(answerDelayMs: Long): PairState {
        val (pc, result) = connect(gate = PairingGate(store, prompt, approvalTimeoutMs = 600))
        pc.respond()
        pc.next()
        val request = shownRequest()
        val heartbeat = ByteArrayOutputStream().also { CcftPacket.heartbeatPing(1).encodeTo(it) }.toByteArray()
        pc.sendRaw(heartbeat.first())
        delay(answerDelayMs)
        request.answer(true)
        delay(1_000 - answerDelayMs)
        heartbeat.drop(1).forEach(pc::sendRaw)
        val state = pc.status()
        pc.close()
        result.await()
        return state
    }

    @Test
    fun approvalAfterTheDeadlineIsRejectedEvenDuringAHeartbeat() = runTest {
        assertEquals(PairState.EXPIRED, answerDuringSlowHeartbeat(answerDelayMs = 800))
        assertTrue(store.desktops.value.isEmpty())
    }

    @Test
    fun approvalBeforeTheDeadlineCountsEvenIfAHeartbeatFinishesLater() = runTest {
        assertEquals(PairState.APPROVED, answerDuringSlowHeartbeat(answerDelayMs = 100))
        assertEquals(1, store.desktops.value.size)
    }

    /** Once [stalled], writes until the PC, which does not read, has filled every buffer. */
    private class StallingOutput(private val socket: Socket) : OutputStream() {
        @Volatile
        var stalled = false

        override fun write(b: Int) = write(byteArrayOf(b.toByte()))

        override fun write(b: ByteArray, off: Int, len: Int) {
            while (stalled) socket.getOutputStream().write(ByteArray(65_536))
            socket.getOutputStream().write(b, off, len)
        }
    }

    private suspend fun assertGivesUp(pc: Pc, result: Deferred<AuthorizedDesktop?>) {
        try {
            assertNull(withTimeout(5_000) { result.await() })
        } finally {
            pc.close() // Unblocks the gate if it is still writing.
        }
    }

    @Test
    fun pcThatStopsReadingCannotKeepTheDialogOpen() = runTest {
        lateinit var output: StallingOutput
        val (pc, result) = connect(
            gate = PairingGate(store, prompt, responseTimeoutMs = 700),
            output = { socket -> StallingOutput(socket).also { output = it } },
        )
        pc.readChallenge()
        output.stalled = true
        pc.send(pc.response().toPacket(0))
        shownRequest()
        assertGivesUp(pc, result)
        assertNull(prompt.request.value)
    }

    @Test
    fun pcThatStopsReadingCannotKeepTheSessionReserved() = runTest {
        lateinit var output: StallingOutput
        val (pc, result) = connect(
            gate = PairingGate(store, prompt, responseTimeoutMs = 700),
            output = { socket -> StallingOutput(socket).also { output = it } },
            reserveSession = {
                output.stalled = true
                true
            },
        )
        pc.respond()
        shownRequest().answer(true)
        assertGivesUp(pc, result)
    }

    @Test
    fun leavingPcRemovesTheDialog() = runTest {
        val (pc, result) = connect()
        pc.respond()
        pc.next()
        shownRequest()
        pc.close()
        assertNull(result.await())
        assertNull(prompt.request.value)
    }

    @Test
    fun onlyOneRequestIsShownButSavedPcsStillConnect() = runTest {
        val saved = newKeys()
        store.add(PairedDesktop(Pairing.encodeHex(saved.public.encoded.takeLast(65).toByteArray()), "saved"))
        val (first, firstResult) = connect()
        first.respond()
        first.next()
        val request = shownRequest()

        val (stranger, strangerResult) = connect()
        stranger.respond()
        assertEquals(PairState.BUSY, stranger.status())
        assertNull(strangerResult.await())

        val (known, knownResult) = connect(saved)
        known.respond()
        assertEquals(PairState.APPROVED, known.status())
        assertNotNull(knownResult.await())

        assertTrue(prompt.request.value === request)
        request.answer(true)
        assertNotNull(firstResult.await())
    }

    @Test
    fun approvedPcIsToldWhenAnotherPcTookTheSession() = runTest {
        val keys = newKeys()
        val (pc, result) = connect(keys, reserveSession = { false })
        pc.respond()
        pc.next()
        shownRequest().answer(true)
        assertEquals(PairState.BUSY, pc.status())
        assertNull(result.await())

        // The approval still counts, so the next attempt needs no prompt.
        val (again, second) = connect(keys)
        again.respond()
        assertEquals(PairState.APPROVED, again.status())
        assertNotNull(second.await())
    }

    @Test
    fun activeSessionIsReportedBeforeAnyChallenge() = runTest {
        val (pc, result) = connect(sessionActive = true)
        assertEquals(PairState.BUSY, pc.status())
        assertNull(result.await())
    }

    @Test
    fun refusalIsNotLostWhenThePcIsStillSending() = runTest {
        val (pc, result) = connect(sessionActive = true)
        repeat(20) { pc.send(CcftPacket.heartbeatPing(it.toLong())) }
        assertEquals(PairState.BUSY, pc.status())
        // A clean end of stream, not a reset, which would throw here.
        assertEquals(-1, pc.input.read())
        pc.close()
        assertNull(result.await())
    }

    @Test
    fun clientNameIsSafeToDisplay() {
        assertEquals("ab", PairingGate.sanitizeClientName(" a\n\u0000\u202Eb\u200B "))
        assertEquals("Unknown PC", PairingGate.sanitizeClientName("\n\u2028 "))
        assertEquals(64, PairingGate.sanitizeClientName("x".repeat(500)).length)
        assertEquals("PC 💻", PairingGate.sanitizeClientName("PC 💻"))
    }

    @Test
    fun damagedStoreTrustsNobody() {
        listOf("", "{", "[1]", "null").forEach { json ->
            assertTrue(PairedDesktopStore(load = { json }, save = {}).desktops.value.isEmpty())
        }
    }
}
