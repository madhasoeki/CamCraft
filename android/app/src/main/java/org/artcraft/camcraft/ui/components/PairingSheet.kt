package org.artcraft.camcraft.ui.components

import android.view.View
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import org.artcraft.camcraft.ui.theme.ArtCraftColors

/** Asks the user to approve an unknown PC after comparing the 4-digit code. */
@Composable
internal fun PairingRequestDialog(
    clientName: String,
    address: String,
    code: String,
    onAnswer: (Boolean) -> Unit,
) {
    Dialog(
        onDismissRequest = { onAnswer(false) },
        properties = DialogProperties(
            dismissOnClickOutside = false,
            usePlatformDefaultWidth = false,
            decorFitsSystemWindows = false,
        ),
    ) {
        // Ignore taps while another app draws over this dialog. Set on the parent because Compose's
        // own view overrides the touch dispatch that applies this filter.
        val view = LocalView.current
        SideEffect { (view.parent as? View)?.filterTouchesWhenObscured = true }

        PairingRequestSheet(clientName, address, code, onAnswer)
    }
}

/**
 * Deny is at the bottom, where Start and Stop are on the main screen. A tap meant for them never
 * approves a PC. Only the text scrolls, so the buttons stay in place on short screens.
 */
@Composable
internal fun PairingRequestSheet(
    clientName: String,
    address: String,
    code: String,
    onAnswer: (Boolean) -> Unit,
) {
    Box(
        modifier = Modifier
            .fillMaxSize()
            .safeDrawingPadding()
            .padding(8.dp),
        contentAlignment = Alignment.BottomCenter,
    ) {
        Surface(
            color = ArtCraftColors.Sheet,
            contentColor = ArtCraftColors.Text,
            shape = RoundedCornerShape(20.dp),
            modifier = Modifier.widthIn(max = 480.dp),
        ) {
            Column(
                modifier = Modifier.padding(20.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Column(
                    modifier = Modifier
                        .weight(1f, fill = false)
                        .verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Text(
                        text = "Allow this PC to use your camera?",
                        style = MaterialTheme.typography.titleLarge,
                    )
                    Text(
                        text = "$clientName, $address",
                        color = ArtCraftColors.TextSecondary,
                        style = MaterialTheme.typography.bodyMedium,
                    )
                    Surface(
                        color = ArtCraftColors.Panel,
                        contentColor = ArtCraftColors.Text,
                        shape = RoundedCornerShape(12.dp),
                    ) {
                        Text(
                            text = code,
                            style = MaterialTheme.typography.displaySmall,
                            letterSpacing = 6.sp,
                            textAlign = TextAlign.Center,
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 16.dp),
                        )
                    }
                    Text(
                        text = "Allow only if CamCraft on the PC shows the same code.",
                        color = ArtCraftColors.TextSecondary,
                        style = MaterialTheme.typography.bodyMedium,
                    )
                }
                LargeButton("Allow", ButtonKind.Primary, onClick = { onAnswer(true) })
                LargeButton("Deny", ButtonKind.Danger, onClick = { onAnswer(false) })
            }
        }
    }
}
