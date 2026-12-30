package org.artcraft.camcraft.protocol

import java.nio.ByteBuffer
import java.security.GeneralSecurityException
import java.security.KeyFactory
import java.security.MessageDigest
import java.security.Signature
import java.security.spec.X509EncodedKeySpec
import java.util.Locale
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString

/**
 * Commitment to a fresh phone nonce, sent by Android as the first packet of a LAN session (`0x20`).
 * The nonce itself stays secret until [PairReveal].
 */
@Serializable
data class PairChallenge(
    @SerialName("pairing_version")
    val pairingVersion: Int,
    val commitment: String,
) {
    fun toPacket(ptsUs: Long): CcftPacket =
        pairingPacket(PacketType.PAIR_CHALLENGE, ptsUs, CcftJson.encodeToString(this))
}

/** Desktop identity and proof of key ownership (`0x21`). Binary fields are hex strings. */
@Serializable
data class PairResponse(
    @SerialName("client_name")
    val clientName: String,
    @SerialName("public_key")
    val publicKey: String,
    @SerialName("client_nonce")
    val clientNonce: String,
    val signature: String,
) {
    fun toPacket(ptsUs: Long): CcftPacket =
        pairingPacket(PacketType.PAIR_RESPONSE, ptsUs, CcftJson.encodeToString(this))
}

/**
 * Opens the commitment once a valid [PairResponse] has fixed the desktop key (`0x22`). It also tells
 * the desktop that the phone is waiting for the user's approval.
 */
@Serializable
data class PairReveal(val nonce: String) {
    fun toPacket(ptsUs: Long): CcftPacket =
        pairingPacket(PacketType.PAIR_REVEAL, ptsUs, CcftJson.encodeToString(this))
}

/** Outcome of a pairing request. */
@Serializable
enum class PairState {
    @SerialName("approved")
    APPROVED,

    @SerialName("denied")
    DENIED,

    @SerialName("expired")
    EXPIRED,

    @SerialName("busy")
    BUSY,

    @SerialName("invalid")
    INVALID,
}

/** Pairing outcome reported by Android (`0x23`). */
@Serializable
data class PairStatus(val state: PairState) {
    fun toPacket(ptsUs: Long): CcftPacket =
        pairingPacket(PacketType.PAIR_STATUS, ptsUs, CcftJson.encodeToString(this))
}

private fun pairingPacket(type: PacketType, ptsUs: Long, json: String): CcftPacket =
    CcftPacket.fromParts(type, CcftFlags.NONE, ptsUs, json.toByteArray(Charsets.UTF_8))

/** Wi-Fi pairing helpers matching `docs/PROTOCOL.md` §6 and the Rust `pairing` module. */
object Pairing {
    const val VERSION: Int = 1
    const val NONCE_BYTES: Int = 32
    const val COMMITMENT_BYTES: Int = 32
    const val PUBLIC_KEY_BYTES: Int = 65

    /** Maximum payload accepted from a peer that has not been approved yet. */
    const val MAX_PAYLOAD_BYTES: Int = 4096

    private val COMMITMENT_DOMAIN = "CCFT-PAIR-COMMIT-v1\u0000".toByteArray(Charsets.US_ASCII)
    private val SIGNATURE_DOMAIN = "CCFT-PAIR-v1\u0000".toByteArray(Charsets.US_ASCII)
    private val CODE_DOMAIN = "CCFT-PAIR-CODE-v1\u0000".toByteArray(Charsets.US_ASCII)

    /** DER SubjectPublicKeyInfo header that precedes an uncompressed P-256 point. */
    private val P256_SPKI_PREFIX = requireNotNull(
        decodeHex("3059301306072a8648ce3d020106082a8648ce3d030107034200"),
    )

    /** Returns the commitment sent before [nonce] is revealed. */
    fun commitment(nonce: ByteArray): ByteArray {
        require(nonce.size == NONCE_BYTES) { "Nonce must be $NONCE_BYTES bytes" }
        return MessageDigest.getInstance("SHA-256").digest(COMMITMENT_DOMAIN + nonce)
    }

    /** Returns the exact bytes the desktop signs for a challenge. */
    fun message(commitment: ByteArray, clientNonce: ByteArray, publicKey: ByteArray): ByteArray {
        require(commitment.size == COMMITMENT_BYTES) { "Commitment must be $COMMITMENT_BYTES bytes" }
        requireLengths(clientNonce, publicKey)
        return SIGNATURE_DOMAIN + commitment + clientNonce + publicKey
    }

    /** Returns the 4-digit code shown on both devices so the user can match them. */
    fun code(nonce: ByteArray, clientNonce: ByteArray, publicKey: ByteArray): String {
        require(nonce.size == NONCE_BYTES) { "Nonce must be $NONCE_BYTES bytes" }
        requireLengths(clientNonce, publicKey)
        val digest = MessageDigest.getInstance("SHA-256")
            .digest(CODE_DOMAIN + nonce + clientNonce + publicKey)
        val value = ByteBuffer.wrap(digest).int.toLong() and 0xFFFFFFFFL
        return String.format(Locale.ROOT, "%04d", value % 10_000)
    }

    /** Returns true only if [response] proves ownership of its public key for [commitment]. */
    fun verify(commitment: ByteArray, response: PairResponse): Boolean {
        val clientNonce = decodeHex(response.clientNonce) ?: return false
        val publicKey = decodeHex(response.publicKey) ?: return false
        val signature = decodeHex(response.signature) ?: return false
        if (commitment.size != COMMITMENT_BYTES ||
            clientNonce.size != NONCE_BYTES ||
            publicKey.size != PUBLIC_KEY_BYTES
        ) {
            return false
        }
        return try {
            val key = KeyFactory.getInstance("EC")
                .generatePublic(X509EncodedKeySpec(P256_SPKI_PREFIX + publicKey))
            Signature.getInstance("SHA256withECDSA").run {
                initVerify(key)
                update(message(commitment, clientNonce, publicKey))
                verify(signature)
            }
        } catch (_: GeneralSecurityException) {
            false
        }
    }

    fun encodeHex(bytes: ByteArray): String =
        bytes.joinToString("") { String.format(Locale.ROOT, "%02x", it) }

    /** Decodes a hex string, or returns null if it is malformed. */
    fun decodeHex(hex: String): ByteArray? {
        if (hex.length % 2 != 0) return null
        return ByteArray(hex.length / 2) { i ->
            val high = hexDigit(hex[2 * i])
            val low = hexDigit(hex[2 * i + 1])
            if (high < 0 || low < 0) return null
            ((high shl 4) or low).toByte()
        }
    }

    private fun hexDigit(char: Char): Int = when (char) {
        in '0'..'9' -> char - '0'
        in 'a'..'f' -> char - 'a' + 10
        in 'A'..'F' -> char - 'A' + 10
        else -> -1
    }

    private fun requireLengths(clientNonce: ByteArray, publicKey: ByteArray) {
        require(clientNonce.size == NONCE_BYTES) { "Client nonce must be $NONCE_BYTES bytes" }
        require(publicKey.size == PUBLIC_KEY_BYTES) { "Public key must be $PUBLIC_KEY_BYTES bytes" }
    }
}
