package org.artcraft.camcraft.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.util.Locale
import org.artcraft.camcraft.ui.formatReadyToInstallDetail
import org.artcraft.camcraft.ui.theme.ArtCraftColors
import org.artcraft.camcraft.update.UpdateUiState

private data class UpdateMessage(val title: String, val detail: String, val action: String?)

private fun updateMessage(state: UpdateUiState): UpdateMessage? = when (state) {
    UpdateUiState.Idle, UpdateUiState.Checking, UpdateUiState.UpToDate -> null
    is UpdateUiState.Available -> UpdateMessage(
        title = "CamCraft ${state.release.version} is available",
        detail = state.release.releaseNotes
            .lineSequence()
            .map { it.trim() }
            .firstOrNull { it.isNotEmpty() && !it.startsWith('#') }
            ?: "You have an older version.",
        action = "Update",
    )
    is UpdateUiState.Downloading -> UpdateMessage(
        title = "Downloading CamCraft ${state.version}",
        detail = String.format(
            Locale.US,
            "%.1f of %.1f MB",
            state.downloadedBytes / (1024f * 1024f),
            state.totalBytes / (1024f * 1024f),
        ),
        action = null,
    )
    is UpdateUiState.ReadyToInstall -> UpdateMessage(
        title = "CamCraft ${state.release.version} is ready",
        detail = formatReadyToInstallDetail(state.release),
        action = "Install",
    )
    is UpdateUiState.NeedsInstallPermission -> UpdateMessage(
        title = "Allow CamCraft to install apps",
        detail = "Android asks for this once.",
        action = "Allow",
    )
    is UpdateUiState.Error -> UpdateMessage(
        title = "The update failed",
        detail = state.message,
        action = if (state.retryRelease != null) "Retry" else null,
    )
}

/** Strip below the header that says what to do about an update. */
@Composable
internal fun UpdateBanner(
    updateState: UpdateUiState,
    onUpdateAction: () -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val message = updateMessage(updateState) ?: return
    val failed = updateState is UpdateUiState.Error

    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(if (failed) ArtCraftColors.DangerSurface else ArtCraftColors.Sheet),
    ) {
        Row(
            modifier = Modifier.padding(start = 16.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Column(modifier = Modifier.weight(1f).padding(vertical = 4.dp)) {
                Text(
                    text = message.title,
                    color = ArtCraftColors.Text,
                    style = MaterialTheme.typography.titleSmall,
                )
                Text(
                    text = message.detail,
                    color = ArtCraftColors.TextSecondary,
                    style = MaterialTheme.typography.bodySmall,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (message.action != null) {
                SmallButton(text = message.action, onClick = onUpdateAction)
            }
            if (updateState !is UpdateUiState.Downloading) {
                PlainIconButton(CamCraftIcons.Close, "Close", onClick = onDismiss)
            }
        }
        if (updateState is UpdateUiState.Downloading) {
            LinearProgressIndicator(
                progress = { updateState.progress.coerceIn(0f, 1f) },
                color = ArtCraftColors.Accent,
                trackColor = ArtCraftColors.Control,
                gapSize = 0.dp,
                drawStopIndicator = {},
                modifier = Modifier
                    .fillMaxWidth()
                    .height(3.dp),
            )
        }
    }
}
