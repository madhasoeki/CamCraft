package org.artcraft.camcraft.ui.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.util.Locale
import org.artcraft.camcraft.ui.formatReadyToInstallDetail
import org.artcraft.camcraft.ui.theme.ArtCraftColors
import org.artcraft.camcraft.update.UpdateUiState

@Composable
internal fun UpdateBanner(
    updateState: UpdateUiState,
    onUpdateAction: () -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val visible = updateState is UpdateUiState.Available ||
        updateState is UpdateUiState.Downloading ||
        updateState is UpdateUiState.ReadyToInstall ||
        updateState is UpdateUiState.NeedsInstallPermission ||
        updateState is UpdateUiState.Error
    if (!visible) return

    val accent = when (updateState) {
        is UpdateUiState.ReadyToInstall -> ArtCraftColors.StatusEmerald
        is UpdateUiState.NeedsInstallPermission -> ArtCraftColors.StatusAmber
        is UpdateUiState.Error -> ArtCraftColors.StatusRose
        else -> ArtCraftColors.AccentBlue
    }

    Surface(
        color = ArtCraftColors.SurfaceCard,
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(1.dp, accent.copy(alpha = 0.45f)),
        modifier = modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Icon(
                    imageVector = CamCraftIcons.Download,
                    contentDescription = null,
                    tint = accent,
                    modifier = Modifier.size(16.dp),
                )

                Column(modifier = Modifier.weight(1f)) {
                    val title = when (updateState) {
                        is UpdateUiState.Available -> "Update v${updateState.release.version} available"
                        is UpdateUiState.Downloading -> "Downloading v${updateState.version}..."
                        is UpdateUiState.ReadyToInstall -> "v${updateState.release.version} ready to install"
                        is UpdateUiState.NeedsInstallPermission -> "Allow unknown app installs"
                        is UpdateUiState.Error -> "Update failed"
                    }
                    val detail = when (updateState) {
                        is UpdateUiState.Available -> updateState.release.releaseNotes
                            .lineSequence()
                            .map { it.trim() }
                            .firstOrNull { it.isNotEmpty() && !it.startsWith('#') }
                            ?: "Tap Update to install directly without leaving CamCraft."
                        is UpdateUiState.Downloading -> {
                            val dlMb = updateState.downloadedBytes / (1024f * 1024f)
                            val totMb = updateState.totalBytes / (1024f * 1024f)
                            String.format(Locale.US, "%.1f / %.1f MB", dlMb, totMb)
                        }
                        is UpdateUiState.ReadyToInstall -> formatReadyToInstallDetail(updateState.release)
                        is UpdateUiState.NeedsInstallPermission -> "Grant permission in Settings to install APK."
                        is UpdateUiState.Error -> updateState.message
                    }
                    Text(
                        text = title,
                        color = ArtCraftColors.TextPrimary,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = detail,
                        color = ArtCraftColors.TextSecondary,
                        fontSize = 11.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }

                val actionLabel = when (updateState) {
                    is UpdateUiState.Available -> "Update"
                    is UpdateUiState.ReadyToInstall -> "Install"
                    is UpdateUiState.NeedsInstallPermission -> "Allow"
                    is UpdateUiState.Error -> if (updateState.retryRelease != null) "Retry" else null
                    else -> null
                }
                if (actionLabel != null) {
                    Button(
                        onClick = onUpdateAction,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = accent,
                            contentColor = ArtCraftColors.TextPrimary,
                        ),
                        shape = RoundedCornerShape(8.dp),
                        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                        modifier = Modifier.heightIn(min = 32.dp),
                    ) {
                        Text(
                            text = actionLabel,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.SemiBold,
                        )
                    }
                }

                if (updateState !is UpdateUiState.Downloading) {
                    Text(
                        text = "×",
                        color = ArtCraftColors.TextMuted,
                        fontSize = 16.sp,
                        fontWeight = FontWeight.Bold,
                        modifier = Modifier
                            .clip(CircleShape)
                            .clickable(
                                role = Role.Button,
                                onClickLabel = "Dismiss update banner",
                                onClick = onDismiss,
                            )
                            .padding(horizontal = 6.dp, vertical = 2.dp),
                    )
                }
            }

            if (updateState is UpdateUiState.Downloading) {
                LinearProgressIndicator(
                    progress = { updateState.progress.coerceIn(0f, 1f) },
                    color = ArtCraftColors.AccentBlue,
                    trackColor = ArtCraftColors.BgStage,
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(4.dp)
                        .clip(RoundedCornerShape(999.dp)),
                )
            }
        }
    }
}
