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
    private val clientNonceHex = "202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f"
    private val commitmentHex = "be52416a2112deaafbcd82e76efaabbc29c336f9c930fa0e3b594a75b06e3b1e"
    private val publicKeyHex =
        "04475d39041aa0da681916b0774794be03694c302b0e9252bb850e86b284870aadf67dcdf12032de31cc265655574b71454be7d324e1ad104012a18a692ca14c69"
    private val signatureHex =
        "304402202a010537d05ceee3b3640786b164ff663e1a6a90e34090fb2f136226d435ab2a022013e43087c78427c160207695b8ec367d2e275cf8718f8a1cae009c5f874669b2"
    private val nonce = Pairing.decodeHex(nonceHex)!!
    private val clientNonce = Pairing.decodeHex(clientNonceHex)!!
    private val commitment = Pairing.decodeHex(commitmentHex)!!
    private val publicKey = Pairing.decodeHex(publicKeyHex)!!
    private val response = PairResponse("fedora", publicKeyHex, clientNonceHex, signatureHex)

    private fun CcftPacket.json(): String = payload.toString(Charsets.UTF_8)

    /** Flips the lowest bit of the byte at [index]. */
    private fun String.flipByte(index: Int): String =
        Pairing.encodeHex(Pairing.decodeHex(this)!!.also { it[index] = (it[index].toInt() xor 1).toByte() })

    @Test
    fun packetTypesMatchSpec() {
        assertEquals(PacketType.PAIR_CHALLENGE, PacketType.fromInt(0x20))
        assertEquals(PacketType.PAIR_RESPONSE, PacketType.fromInt(0x21))
        assertEquals(PacketType.PAIR_REVEAL, PacketType.fromInt(0x22))
        assertEquals(PacketType.PAIR_STATUS, PacketType.fromInt(0x23))
    }

    @Test
    fun signedMessageLayoutMatchesSpec() {
        val expected = "CCFT-PAIR-v1".toByteArray() + byteArrayOf(0) + commitment + clientNonce + publicKey
        assertArrayEquals(expected, Pairing.message(commitment, clientNonce, publicKey))
    }

    @Test
    fun commitmentMatchesSharedVectorAndDependsOnNonce() {
        assertArrayEquals(commitment, Pairing.commitment(nonce))
        assertFalse(commitment.contentEquals(Pairing.commitment(Pairing.decodeHex(nonceHex.flipByte(31))!!)))
    }

    @Test
    fun codeMatchesSharedVectorAndDependsOnEveryInput() {
        val code = "6792"
        assertEquals(code, Pairing.code(nonce, clientNonce, publicKey))
        assertNotEquals(code, Pairing.code(Pairing.decodeHex(nonceHex.flipByte(31))!!, clientNonce, publicKey))
        assertNotEquals(code, Pairing.code(nonce, Pairing.decodeHex(clientNonceHex.flipByte(31))!!, publicKey))
        assertNotEquals(code, Pairing.code(nonce, clientNonce, Pairing.decodeHex(publicKeyHex.flipByte(64))!!))
    }

    @Test
    fun messagesMatchSpecJson() {
        assertEquals(
            """{"pairing_version":1,"commitment":"$commitmentHex"}""",
            PairChallenge(Pairing.VERSION, commitmentHex).toPacket(7).json(),
        )
        assertEquals("""{"nonce":"$nonceHex"}""", PairReveal(nonceHex).toPacket(7).json())
        val packet = response.toPacket(7)
        assertEquals(
            """{"client_name":"fedora","public_key":"$publicKeyHex",""" +
                """"client_nonce":"$clientNonceHex","signature":"$signatureHex"}""",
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
        assertTrue(Pairing.verify(commitment, response))
    }

    @Test
    fun rejectsReplayedOrTamperedResponses() {
        val otherCommitment = Pairing.decodeHex(commitmentHex.flipByte(31))!!
        assertFalse("replay on another challenge", Pairing.verify(otherCommitment, response))
        assertFalse(
            "changed client nonce",
            Pairing.verify(commitment, response.copy(clientNonce = clientNonceHex.flipByte(31))),
        )
        assertFalse(
            "tampered signature",
            Pairing.verify(commitment, response.copy(signature = signatureHex.flipByte(signatureHex.length / 2 - 1))),
        )
        assertFalse(
            "key not on curve",
            Pairing.verify(commitment, response.copy(publicKey = publicKeyHex.flipByte(64))),
        )
    }

    @Test
    fun rejectsMalformedResponsesWithoutThrowing() {
        listOf("", "0", "zz", "00", publicKeyHex.drop(2)).forEach { bad ->
            assertFalse("public_key=$bad", Pairing.verify(commitment, response.copy(publicKey = bad)))
            assertFalse("client_nonce=$bad", Pairing.verify(commitment, response.copy(clientNonce = bad)))
            assertFalse("signature=$bad", Pairing.verify(commitment, response.copy(signature = bad)))
        }
        assertFalse(Pairing.verify(ByteArray(0), response))
        assertNull(Pairing.decodeHex("+1"))
    }
}
