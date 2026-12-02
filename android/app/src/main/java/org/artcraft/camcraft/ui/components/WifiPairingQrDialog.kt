package org.artcraft.camcraft.ui.components

import android.content.ClipData
import android.content.ClipboardManager
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import org.artcraft.camcraft.ui.QrCodeEncoder
import org.artcraft.camcraft.ui.theme.ArtCraftColors
import org.artcraft.camcraft.ui.theme.TabularMonoStyle

@Composable
internal fun WifiPairingQrDialog(
    wifiEndpoint: String,
    deviceName: String?,
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    val pairingUri = remember(wifiEndpoint, deviceName) {
        QrCodeEncoder.buildPairingUri(wifiEndpoint, deviceName)
    }
    val qrMatrix = remember(pairingUri) { QrCodeEncoder.encode(pairingUri) }

    Dialog(onDismissRequest = onDismiss) {
        Surface(
            color = ArtCraftColors.SurfaceCard,
            shape = RoundedCornerShape(16.dp),
            border = BorderStroke(1.dp, ArtCraftColors.BorderSubtle),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(
                modifier = Modifier.padding(20.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text(
                    text = "Wi-Fi Pairing QR Code",
                    color = ArtCraftColors.TextPrimary,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                )
                Surface(
                    color = Color.White,
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier.size(220.dp),
                ) {
                    Canvas(
                        modifier = Modifier
                            .fillMaxSize()
                            .padding(14.dp),
                    ) {
                        val moduleSize = size.minDimension / qrMatrix.size.toFloat()
                        for (y in 0 until qrMatrix.size) {
                            for (x in 0 until qrMatrix.size) {
                                if (qrMatrix.get(x, y)) {
                                    drawRect(
                                        color = Color.Black,
                                        topLeft = Offset(x * moduleSize, y * moduleSize),
                                        size = Size(moduleSize + 0.5f, moduleSize + 0.5f),
                                    )
                                }
                            }
                        }
                    }
                }
                Text(
                    text = pairingUri,
                    color = ArtCraftColors.TextSecondary,
                    style = TabularMonoStyle,
                    fontSize = 11.sp,
                    textAlign = TextAlign.Center,
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    OutlinedButton(
                        onClick = {
                            val clipboard = context.getSystemService(ClipboardManager::class.java)
                            clipboard?.setPrimaryClip(
                                ClipData.newPlainText("CamCraft Pairing URI", pairingUri),
                            )
                        },
                        modifier = Modifier.weight(1f),
                    ) {
                        Text(text = "Copy URI", color = ArtCraftColors.TextPrimary)
                    }
                    Button(
                        onClick = onDismiss,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = ArtCraftColors.AccentBlue,
                            contentColor = ArtCraftColors.TextPrimary,
                        ),
                        modifier = Modifier.weight(1f),
                    ) {
                        Text(text = "Close")
                    }
                }
            }
        }
    }
}
