package org.artcraft.camcraft.ui

import java.net.URLEncoder

/**
 * Rendered square QR code matrix (`modules[y * size + x] == true` means a dark module).
 */
data class QrMatrix(
    val size: Int,
    val modules: BooleanArray,
) {
    fun get(x: Int, y: Int): Boolean {
        if (x !in 0 until size || y !in 0 until size) return false
        return modules[y * size + x]
    }

    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is QrMatrix) return false
        return size == other.size && modules.contentEquals(other.modules)
    }

    override fun hashCode(): Int = 31 * size + modules.contentHashCode()
}

/**
 * Pure-Kotlin ISO/IEC 18004 Byte-mode QR Code encoder (Error Correction Level L, Versions 1..5).
 */
object QrCodeEncoder {

    private data class VersionSpec(
        val version: Int,
        val size: Int,
        val dataCodewords: Int,
        val ecCodewords: Int,
        val maxBytePayload: Int,
    )

    private val VERSIONS = listOf(
        VersionSpec(version = 1, size = 21, dataCodewords = 19, ecCodewords = 7, maxBytePayload = 17),
        VersionSpec(version = 2, size = 25, dataCodewords = 34, ecCodewords = 10, maxBytePayload = 32),
        VersionSpec(version = 3, size = 29, dataCodewords = 55, ecCodewords = 15, maxBytePayload = 53),
        VersionSpec(version = 4, size = 33, dataCodewords = 80, ecCodewords = 20, maxBytePayload = 78),
        VersionSpec(version = 5, size = 37, dataCodewords = 108, ecCodewords = 26, maxBytePayload = 106),
    )

    private val GF_EXP = IntArray(512)
    private val GF_LOG = IntArray(256)

    init {
        var x = 1
        for (i in 0 until 255) {
            GF_EXP[i] = x
            GF_LOG[x] = i
            x = x shl 1
            if (x >= 256) {
                x = x xor 0x11D
            }
        }
        for (i in 255 until 512) {
            GF_EXP[i] = GF_EXP[i - 255]
        }
    }

    /**
     * Builds a `camcraft://<ip>:<port>` pairing URI with optional percent-encoded device name,
     * truncated cleanly to fit Version 5 Byte-mode QR capacity (106 bytes).
     */
    fun buildPairingUri(wifiEndpoint: String, deviceName: String? = null): String {
        val base = "camcraft://${wifiEndpoint.trim().removePrefix("camcraft://")}"
        val cleanedName = deviceName?.trim()?.takeIf { it.isNotEmpty() } ?: return base
        val encodedName = URLEncoder.encode(cleanedName, "UTF-8").replace("+", "%20")
        val full = "$base?name=$encodedName"
        if (full.toByteArray(Charsets.UTF_8).size <= VERSIONS.last().maxBytePayload) {
            return full
        }
        val maxEncodedLen = (VERSIONS.last().maxBytePayload - "$base?name=".toByteArray(Charsets.UTF_8).size)
            .coerceAtLeast(0)
        if (maxEncodedLen <= 0) return base
        var trimmed = encodedName.take(maxEncodedLen)
        val lastPct = trimmed.lastIndexOf('%')
        if (lastPct >= 0 && lastPct > trimmed.length - 3) {
            trimmed = trimmed.substring(0, lastPct)
        }
        return if (trimmed.isEmpty()) base else "$base?name=$trimmed"
    }

    /**
     * Encodes [content] into a square [QrMatrix] using ISO/IEC 18004 Byte mode and EC Level L.
     */
    fun encode(content: String): QrMatrix {
        val payload = content.toByteArray(Charsets.UTF_8)
        val spec = VERSIONS.firstOrNull { payload.size <= it.maxBytePayload }
            ?: throw IllegalArgumentException(
                "QR payload length ${payload.size} exceeds max ${VERSIONS.last().maxBytePayload} bytes",
            )

        val codewords = buildDataAndEcCodewords(payload, spec)
        val size = spec.size
        val baseModules = BooleanArray(size * size)
        val isFunction = BooleanArray(size * size)

        placeFunctionPatterns(size, spec.version, baseModules, isFunction)
        placeDataBits(size, codewords, baseModules, isFunction)

        var bestPenalty = Int.MAX_VALUE
        var bestModules = baseModules
        for (mask in 0..7) {
            val candidate = baseModules.copyOf()
            applyMask(size, candidate, isFunction, mask)
            writeFormatBits(size, candidate, mask)
            val penalty = computePenaltyScore(size, candidate)
            if (penalty < bestPenalty) {
                bestPenalty = penalty
                bestModules = candidate
            }
        }
        // Dark module `(8, size - 8)` stays fixed regardless of mask.
        bestModules[(size - 8) * size + 8] = true
        return QrMatrix(size = size, modules = bestModules)
    }

    private fun buildDataAndEcCodewords(payload: ByteArray, spec: VersionSpec): IntArray {
        val dataBytes = IntArray(spec.dataCodewords)
        val bits = ArrayList<Boolean>(spec.dataCodewords * 8)

        fun pushBits(value: Int, count: Int) {
            for (shift in count - 1 downTo 0) {
                bits.add(((value shr shift) and 1) != 0)
            }
        }

        // Byte mode = 0100, followed by 8-bit character count and UTF-8 bytes
        pushBits(0b0100, 4)
        pushBits(payload.size, 8)
        for (b in payload) {
            pushBits(b.toInt() and 0xFF, 8)
        }

        val maxDataBits = spec.dataCodewords * 8
        val terminatorBits = minOf(4, maxDataBits - bits.size)
        repeat(terminatorBits) { bits.add(false) }
        while (bits.size % 8 != 0) {
            bits.add(false)
        }

        val byteCount = bits.size / 8
        for (i in 0 until byteCount) {
            var v = 0
            for (b in 0 until 8) {
                if (bits[i * 8 + b]) {
                    v = v or (1 shl (7 - b))
                }
            }
            dataBytes[i] = v
        }

        var padToggle = true
        for (i in byteCount until spec.dataCodewords) {
            dataBytes[i] = if (padToggle) 0xEC else 0x11
            padToggle = !padToggle
        }

        val ecBytes = computeReedSolomonEc(dataBytes, spec.ecCodewords)
        val combined = IntArray(spec.dataCodewords + spec.ecCodewords)
        dataBytes.copyInto(combined, destinationOffset = 0)
        ecBytes.copyInto(combined, destinationOffset = spec.dataCodewords)
        return combined
    }

    private fun gfMul(a: Int, b: Int): Int {
        if (a == 0 || b == 0) return 0
        return GF_EXP[GF_LOG[a] + GF_LOG[b]]
    }

    private fun computeReedSolomonEc(data: IntArray, ecCount: Int): IntArray {
        var gen = IntArray(1) { 1 }
        for (degree in 0 until ecCount) {
            val next = IntArray(gen.size + 1)
            val root = GF_EXP[degree]
            for (k in gen.indices) {
                next[k] = next[k] xor gen[k]
                next[k + 1] = next[k + 1] xor gfMul(gen[k], root)
            }
            gen = next
        }

        val work = IntArray(data.size + ecCount)
        data.copyInto(work, destinationOffset = 0)
        for (i in data.indices) {
            val factor = work[i]
            if (factor != 0) {
                for (j in 1..ecCount) {
                    work[i + j] = work[i + j] xor gfMul(gen[j], factor)
                }
            }
        }
        return work.copyOfRange(data.size, data.size + ecCount)
    }

    private fun placeFunctionPatterns(
        size: Int,
        version: Int,
        modules: BooleanArray,
        isFunction: BooleanArray,
    ) {
        fun setFunc(x: Int, y: Int, dark: Boolean) {
            if (x in 0 until size && y in 0 until size) {
                modules[y * size + x] = dark
                isFunction[y * size + x] = true
            }
        }

        fun drawFinderWithSeparator(topLeftX: Int, topLeftY: Int) {
            for (dy in -1..7) {
                for (dx in -1..7) {
                    val x = topLeftX + dx
                    val y = topLeftY + dy
                    if (x !in 0 until size || y !in 0 until size) continue
                    val dark = if (dx in 0..6 && dy in 0..6) {
                        val dist = maxOf(kotlin.math.abs(dx - 3), kotlin.math.abs(dy - 3))
                        dist != 2
                    } else {
                        false
                    }
                    setFunc(x, y, dark)
                }
            }
        }

        drawFinderWithSeparator(0, 0)
        drawFinderWithSeparator(size - 7, 0)
        drawFinderWithSeparator(0, size - 7)

        // Single alignment pattern for Versions 2..5 centered at (size - 7, size - 7)
        if (version >= 2) {
            val center = size - 7
            for (dy in -2..2) {
                for (dx in -2..2) {
                    val dist = maxOf(kotlin.math.abs(dx), kotlin.math.abs(dy))
                    setFunc(center + dx, center + dy, dist != 1)
                }
            }
        }

        // Timing patterns along row 6 and column 6
        for (i in 8 until size - 8) {
            val dark = (i % 2) == 0
            setFunc(i, 6, dark)
            setFunc(6, i, dark)
        }

        // Always-dark module at (8, size - 8)
        setFunc(8, size - 8, true)

        // Reserve format information strips (filled per mask later)
        for (i in 0..8) {
            if (i != 6) {
                setFunc(8, i, false)
                setFunc(i, 8, false)
            }
        }
        for (i in size - 8 until size) {
            setFunc(i, 8, false)
            if (i != size - 8) {
                setFunc(8, i, false)
            }
        }
    }

    private fun placeDataBits(
        size: Int,
        codewords: IntArray,
        modules: BooleanArray,
        isFunction: BooleanArray,
    ) {
        val totalBits = codewords.size * 8
        var bitIndex = 0
        var upward = true
        var right = size - 1

        while (right >= 1) {
            if (right == 6) {
                right--
            }
            for (step in 0 until size) {
                val y = if (upward) size - 1 - step else step
                for (colOffset in 0..1) {
                    val x = right - colOffset
                    val idx = y * size + x
                    if (!isFunction[idx]) {
                        val bit = if (bitIndex < totalBits) {
                            val word = codewords[bitIndex ushr 3]
                            ((word ushr (7 - (bitIndex and 7))) and 1) != 0
                        } else {
                            false
                        }
                        modules[idx] = bit
                        bitIndex++
                    }
                }
            }
            upward = !upward
            right -= 2
        }
    }

    private fun applyMask(
        size: Int,
        modules: BooleanArray,
        isFunction: BooleanArray,
        mask: Int,
    ) {
        for (y in 0 until size) {
            for (x in 0 until size) {
                val idx = y * size + x
                if (isFunction[idx]) continue
                val invert = when (mask) {
                    0 -> (y + x) % 2 == 0
                    1 -> y % 2 == 0
                    2 -> x % 3 == 0
                    3 -> (y + x) % 3 == 0
                    4 -> ((y / 2) + (x / 3)) % 2 == 0
                    5 -> ((y * x) % 2) + ((y * x) % 3) == 0
                    6 -> (((y * x) % 2) + ((y * x) % 3)) % 2 == 0
                    else -> (((y + x) % 2) + ((y * x) % 3)) % 2 == 0
                }
                if (invert) {
                    modules[idx] = !modules[idx]
                }
            }
        }
    }

    private fun writeFormatBits(size: Int, modules: BooleanArray, mask: Int) {
        // EC Level L indicator is 01
        val data = (0b01 shl 3) or (mask and 0b111)
        var rem = data shl 10
        val poly = 0b10100110111
        for (shift in 4 downTo 0) {
            if ((rem and (1 shl (shift + 10))) != 0) {
                rem = rem xor (poly shl shift)
            }
        }
        val bits = ((data shl 10) or rem) xor 0x5412

        fun bitAt(k: Int): Boolean = ((bits ushr k) and 1) != 0

        // Top-left strip (MSB bit 14 -> LSB bit 0)
        for (i in 0..5) {
            modules[8 * size + i] = bitAt(14 - i)
        }
        modules[8 * size + 7] = bitAt(8)
        modules[8 * size + 8] = bitAt(7)
        modules[7 * size + 8] = bitAt(6)
        for (i in 0..5) {
            modules[(5 - i) * size + 8] = bitAt(5 - i)
        }

        // Bottom-left vertical (bits 14..8) and top-right horizontal (bits 7..0)
        for (i in 0..6) {
            modules[(size - 1 - i) * size + 8] = bitAt(14 - i)
        }
        for (i in 0..7) {
            modules[8 * size + (size - 8 + i)] = bitAt(7 - i)
        }
    }

    private fun computePenaltyScore(size: Int, modules: BooleanArray): Int {
        var score = 0

        // Rule 1: 5+ consecutive same-color modules in rows/columns
        for (y in 0 until size) {
            var runColor = modules[y * size]
            var runLen = 1
            for (x in 1 until size) {
                val c = modules[y * size + x]
                if (c == runColor) {
                    runLen++
                } else {
                    if (runLen >= 5) score += 3 + (runLen - 5)
                    runColor = c
                    runLen = 1
                }
            }
            if (runLen >= 5) score += 3 + (runLen - 5)
        }
        for (x in 0 until size) {
            var runColor = modules[x]
            var runLen = 1
            for (y in 1 until size) {
                val c = modules[y * size + x]
                if (c == runColor) {
                    runLen++
                } else {
                    if (runLen >= 5) score += 3 + (runLen - 5)
                    runColor = c
                    runLen = 1
                }
            }
            if (runLen >= 5) score += 3 + (runLen - 5)
        }

        // Rule 2: 2x2 same-color blocks
        for (y in 0 until size - 1) {
            for (x in 0 until size - 1) {
                val c = modules[y * size + x]
                if (c == modules[y * size + x + 1] &&
                    c == modules[(y + 1) * size + x] &&
                    c == modules[(y + 1) * size + x + 1]
                ) {
                    score += 3
                }
            }
        }

        // Rule 4: Balance of dark modules (~50%)
        var darkCount = 0
        for (m in modules) {
            if (m) darkCount++
        }
        val pct = (darkCount * 100) / modules.size
        val deviation = kotlin.math.abs(pct - 50) / 5
        score += deviation * 10

        return score
    }
}
