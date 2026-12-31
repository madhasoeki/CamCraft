package org.artcraft.camcraft.ui

import org.artcraft.camcraft.update.ReleaseUpdateInfo
import org.junit.Assert.assertEquals
import org.junit.Test

class CamCraftScreenTest {

    @Test
    fun formatReadyToInstallDetailReflectsChecksumsPresence() {
        val verifiedRelease = ReleaseUpdateInfo(
            tagName = "v0.2.0",
            version = "0.2.0",
            releaseNotes = "",
            htmlUrl = "https://example.invalid/release",
            assetName = "camcraft.apk",
            downloadUrl = "https://example.invalid/camcraft.apk",
            assetSize = 1024L,
            checksumsUrl = "https://example.invalid/SHA256SUMS.txt",
        )
        assertEquals(
            "The download is verified.",
            formatReadyToInstallDetail(verifiedRelease),
        )

        val unverifiedRelease = verifiedRelease.copy(checksumsUrl = null)
        assertEquals(
            "The download is complete.",
            formatReadyToInstallDetail(unverifiedRelease),
        )
    }
}
