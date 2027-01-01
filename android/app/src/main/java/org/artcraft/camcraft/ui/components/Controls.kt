package org.artcraft.camcraft.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.artcraft.camcraft.ui.theme.ArtCraftColors

internal enum class ButtonKind(val container: Color, val content: Color) {
    /** The main action. At most one per screen. */
    Primary(ArtCraftColors.Accent, ArtCraftColors.OnAccent),
    Secondary(ArtCraftColors.Control, ArtCraftColors.Text),

    /** Stops or refuses something. */
    Danger(ArtCraftColors.DangerSurface, ArtCraftColors.Danger),
}

/** Full-width button at the bottom of a screen or sheet. */
@Composable
internal fun LargeButton(
    text: String,
    kind: ButtonKind,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Button(
        onClick = onClick,
        colors = ButtonDefaults.buttonColors(kind.container, kind.content),
        shape = RoundedCornerShape(12.dp),
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 52.dp),
    ) {
        Text(text = text, style = MaterialTheme.typography.titleMedium)
    }
}

/** Button at the end of a row. The touch target is 48dp even though it looks smaller. */
@Composable
internal fun SmallButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    kind: ButtonKind = ButtonKind.Secondary,
    enabled: Boolean = true,
) {
    Button(
        onClick = onClick,
        enabled = enabled,
        colors = ButtonDefaults.buttonColors(
            containerColor = kind.container,
            contentColor = kind.content,
            disabledContainerColor = kind.container.copy(alpha = 0.5f),
            disabledContentColor = kind.content.copy(alpha = 0.5f),
        ),
        shape = RoundedCornerShape(8.dp),
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp),
        modifier = modifier.heightIn(min = 36.dp),
    ) {
        Text(text = text, style = MaterialTheme.typography.labelLarge, maxLines = 1)
    }
}

@Composable
internal fun PlainIconButton(
    icon: ImageVector,
    description: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    IconButton(onClick = onClick, modifier = modifier.size(48.dp)) {
        Icon(
            imageVector = icon,
            contentDescription = description,
            tint = ArtCraftColors.Text,
            modifier = Modifier.size(22.dp),
        )
    }
}

/** A titled group of settings. */
@Composable
internal fun Section(title: String, content: @Composable () -> Unit) {
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Text(
            text = title,
            color = ArtCraftColors.Text,
            style = MaterialTheme.typography.titleMedium,
            modifier = Modifier.semantics { heading() },
        )
        content()
    }
}

/** A name with its value or button at the end. */
@Composable
internal fun SettingRow(
    label: String,
    detail: String? = null,
    end: @Composable () -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Column(modifier = Modifier.weight(1f).padding(vertical = 4.dp)) {
            Text(
                text = label,
                color = ArtCraftColors.Text,
                style = MaterialTheme.typography.bodyMedium,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            if (detail != null) {
                Text(
                    text = detail,
                    color = ArtCraftColors.TextSecondary,
                    style = MaterialTheme.typography.bodySmall,
                )
            }
        }
        end()
    }
}

@Composable
internal fun ValueRow(label: String, value: String) {
    SettingRow(label = label) {
        Text(
            text = value,
            color = ArtCraftColors.TextSecondary,
            style = MaterialTheme.typography.bodyMedium,
        )
    }
}
