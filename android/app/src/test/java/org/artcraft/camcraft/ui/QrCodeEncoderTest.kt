package org.artcraft.camcraft.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class QrCodeEncoderTest {

    @Test
    fun buildPairingUriFormatsAndPercentEncodesAndCapsLength() {
        assertEquals(
            "camcraft://192.168.1.42:9876",
            QrCodeEncoder.buildPairingUri("192.168.1.42:9876", null),
        )
        assertEquals(
            "camcraft://192.168.1.42:9876?name=Pixel%208%20Pro",
            QrCodeEncoder.buildPairingUri("192.168.1.42:9876", "Pixel 8 Pro"),
        )

        val longNameUri = QrCodeEncoder.buildPairingUri(
            "192.168.100.250:9876",
            "Very Long Device Name That Exceeds Maximum QR Byte Capacity Easily For Testing",
        )
        assertTrue(longNameUri.startsWith("camcraft://192.168.100.250:9876?name="))
        assertTrue(longNameUri.toByteArray(Charsets.UTF_8).size <= 106)
        assertFalse(longNameUri.endsWith("%"))
    }

    @Test
    fun encodeProducesValidFinderTimingAndDarkModuleGeometry() {
        val uri = QrCodeEncoder.buildPairingUri("192.168.1.42:9876", "Pixel 8")
        val matrix = QrCodeEncoder.encode(uri)
        // Length ~39 bytes -> Version 3 (29x29)
        assertEquals(29, matrix.size)

        // Verify all three 7x7 finder corners (outer ring dark)
        val corners = listOf(0 to 0, (matrix.size - 7) to 0, 0 to (matrix.size - 7))
        for ((ox, oy) in corners) {
            for (i in 0..6) {
                assertTrue(matrix.get(ox + i, oy))
                assertTrue(matrix.get(ox + i, oy + 6))
                assertTrue(matrix.get(ox, oy + i))
                assertTrue(matrix.get(ox + 6, oy + i))
            }
            // Inner 3x3 dark block
            for (dy in 2..4) {
                for (dx in 2..4) {
                    assertTrue(matrix.get(ox + dx, oy + dy))
                }
            }
            // Ring around inner 3x3 is white
            assertFalse(matrix.get(ox + 1, oy + 1))
            assertFalse(matrix.get(ox + 5, oy + 5))
        }

        // Fixed dark module at (8, size - 8)
        assertTrue(matrix.get(8, matrix.size - 8))

        // Alternating timing pattern along row 6 and col 6
        for (i in 8 until matrix.size - 8) {
            val expected = (i % 2) == 0
            assertEquals(expected, matrix.get(i, 6))
            assertEquals(expected, matrix.get(6, i))
        }

        // Deterministic output across repeated encodes
        assertEquals(matrix, QrCodeEncoder.encode(uri))
    }

    @Test(expected = IllegalArgumentException::class)
    fun encodeRejectsPayloadsOverVersion5Capacity() {
        QrCodeEncoder.encode("x".repeat(120))
    }
}
