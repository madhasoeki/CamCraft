package org.artcraft.camcraft.protocol

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Mirrors `desktop/crates/camcraft-protocol/src/pairing.rs::tests` using the same OpenSSL vector. */
class PairingProtocolTest {

    private val nonceHex = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"
    private val publicKeyHex =
        "04f1ab5ac52b70e764b826117283721ffaa069ab943e6d06f488781535da97e1f36285c97358b90d797d8d6f22e012886cef956deee031fcd2a27b2f0b1a4bc056"
    private val signatureHex =
        "304402204e01de72422068942c66e58e90cadd5ff97a75aa2bbb53a1f0605782a264bcd702203044f20394e364d3cc1cbf52891c627fa3997af1df4d5bbe4d6a2495ac49de88"
    private val nonce = Pairing.decodeHex(nonceHex)!!
    private val publicKey = Pairing.decodeHex(publicKeyHex)!!
    private val response = PairResponse("fedora", publicKeyHex, signatureHex)

    private fun CcftPacket.json(): String = payload.toString(Charsets.UTF_8)

    /** Flips the lowest bit of the byte at [index]. */
    private fun String.flipByte(index: Int): String =
        Pairing.encodeHex(Pairing.decodeHex(this)!!.also { it[index] = (it[index].toInt() xor 1).toByte() })

    @Test
    fun packetTypesMatchSpec() {
        assertEquals(PacketType.PAIR_CHALLENGE, PacketType.fromInt(0x20))
        assertEquals(PacketType.PAIR_RESPONSE, PacketType.fromInt(0x21))
        assertEquals(PacketType.PAIR_STATUS, PacketType.fromInt(0x22))
    }

    @Test
    fun signedMessageLayoutMatchesSpec() {
        val expected = "CCFT-PAIR-v1".toByteArray() + byteArrayOf(0) + nonce + publicKey
        assertArrayEquals(expected, Pairing.message(nonce, publicKey))
    }

    @Test
    fun codeMatchesSharedVectorAndDependsOnBothInputs() {
        assertEquals("8718", Pairing.code(nonce, publicKey))
        assertNotEquals("8718", Pairing.code(Pairing.decodeHex(nonceHex.flipByte(0))!!, publicKey))
        assertNotEquals("8718", Pairing.code(nonce, Pairing.decodeHex(publicKeyHex.flipByte(64))!!))
    }

    @Test
    fun messagesMatchSpecJson() {
        assertEquals(
            """{"pairing_version":1,"nonce":"$nonceHex"}""",
            PairChallenge(Pairing.VERSION, nonceHex).toPacket(7).json(),
        )
        val packet = response.toPacket(7)
        assertEquals(
            """{"client_name":"fedora","public_key":"$publicKeyHex","signature":"$signatureHex"}""",
            packet.json(),
        )
        assertEquals(response, packet.decodeJson<PairResponse>())
        PairState.entries.forEach { state ->
            val status = PairStatus(state).toPacket(7)
            assertEquals("""{"state":"${state.name.lowercase()}"}""", status.json())
        }
    }

    @Test
    fun verifiesOpenSslSignature() {
        assertTrue(Pairing.verify(nonce, response))
    }

    @Test
    fun rejectsReplayedOrTamperedResponses() {
        val otherNonce = Pairing.decodeHex(nonceHex.flipByte(31))!!
        assertFalse("replay on another nonce", Pairing.verify(otherNonce, response))
        assertFalse(
            "tampered signature",
            Pairing.verify(nonce, response.copy(signature = signatureHex.flipByte(signatureHex.length / 2 - 1))),
        )
        assertFalse(
            "key not on curve",
            Pairing.verify(nonce, response.copy(publicKey = publicKeyHex.flipByte(64))),
        )
    }

    @Test
    fun rejectsMalformedResponsesWithoutThrowing() {
        listOf("", "0", "zz", "00", publicKeyHex.drop(2)).forEach { bad ->
            assertFalse("public_key=$bad", Pairing.verify(nonce, response.copy(publicKey = bad)))
            assertFalse("signature=$bad", Pairing.verify(nonce, response.copy(signature = bad)))
        }
        assertFalse(Pairing.verify(ByteArray(0), response))
        assertNull(Pairing.decodeHex("+1"))
    }
}
