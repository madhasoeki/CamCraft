package org.artcraft.camcraft.ui.components

import android.view.View
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import org.artcraft.camcraft.network.PairedDesktop
import org.artcraft.camcraft.ui.theme.ArtCraftColors
import org.artcraft.camcraft.ui.theme.TabularMonoStyle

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
        properties = DialogProperties(dismissOnClickOutside = false),
    ) {
        // Ignore taps while another app draws over this dialog. Set on the parent because Compose's
        // own view overrides the touch dispatch that applies this filter.
        val view = LocalView.current
        SideEffect { (view.parent as? View)?.filterTouchesWhenObscured = true }

        PairingCard {
            Text(
                text = "Allow this PC to use your camera?",
                color = ArtCraftColors.TextPrimary,
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
                textAlign = TextAlign.Center,
            )
            Text(
                text = "$clientName\n$address",
                color = ArtCraftColors.TextSecondary,
                style = MaterialTheme.typography.bodyMedium,
                textAlign = TextAlign.Center,
            )
            Text(
                text = code,
                color = ArtCraftColors.TextPrimary,
                style = TabularMonoStyle,
                fontSize = 40.sp,
                fontWeight = FontWeight.Bold,
            )
            Text(
                text = "Tap Allow only if CamCraft on the PC shows the same code.",
                color = ArtCraftColors.TextSecondary,
                style = MaterialTheme.typography.bodySmall,
                textAlign = TextAlign.Center,
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                OutlinedButton(onClick = { onAnswer(false) }, modifier = Modifier.weight(1f)) {
                    Text(text = "Deny", color = ArtCraftColors.TextPrimary)
                }
                Button(
                    onClick = { onAnswer(true) },
                    colors = ButtonDefaults.buttonColors(
                        containerColor = ArtCraftColors.AccentBlue,
                        contentColor = ArtCraftColors.TextPrimary,
                    ),
                    modifier = Modifier.weight(1f),
                ) {
                    Text(text = "Allow")
                }
            }
        }
    }
}

/** Lists approved PCs and lets the user revoke them. */
@Composable
internal fun PairedDesktopsDialog(
    desktops: List<PairedDesktop>,
    onForget: (PairedDesktop) -> Unit,
    onDismiss: () -> Unit,
) {
    Dialog(onDismissRequest = onDismiss) {
        PairingCard {
            Text(
                text = "Approved PCs",
                color = ArtCraftColors.TextPrimary,
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
            )
            Text(
                text = "These PCs can connect over Wi-Fi without asking. A removed PC is disconnected " +
                    "and must be approved again.",
                color = ArtCraftColors.TextSecondary,
                style = MaterialTheme.typography.bodySmall,
                textAlign = TextAlign.Center,
            )
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = 280.dp)
                    .verticalScroll(rememberScrollState()),
            ) {
                if (desktops.isEmpty()) {
                    Text(
                        text = "No approved PCs",
                        color = ArtCraftColors.TextMuted,
                        style = MaterialTheme.typography.bodyMedium,
                    )
                }
                desktops.forEach { desktop ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = desktop.name,
                            color = ArtCraftColors.TextPrimary,
                            style = MaterialTheme.typography.bodyMedium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        // The last digits of the key tell apart PCs that share a name.
                        Text(
                            text = desktop.publicKey.takeLast(6),
                            color = ArtCraftColors.TextMuted,
                            style = TabularMonoStyle,
                            fontSize = 11.sp,
                        )
                        TextButton(onClick = { onForget(desktop) }) {
                            Text(text = "Remove", color = ArtCraftColors.StatusRose)
                        }
                    }
                }
            }
            OutlinedButton(onClick = onDismiss, modifier = Modifier.fillMaxWidth()) {
                Text(text = "Close", color = ArtCraftColors.TextPrimary)
            }
        }
    }
}

@Composable
private fun PairingCard(content: @Composable () -> Unit) {
    Surface(
        color = ArtCraftColors.SurfaceCard,
        shape = RoundedCornerShape(16.dp),
        border = BorderStroke(1.dp, ArtCraftColors.BorderSubtle),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier
                .verticalScroll(rememberScrollState())
                .padding(20.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            content()
        }
    }
}
