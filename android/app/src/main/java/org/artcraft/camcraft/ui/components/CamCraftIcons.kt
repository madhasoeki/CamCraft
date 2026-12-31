package org.artcraft.camcraft.ui.components

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.PathBuilder
import androidx.compose.ui.graphics.vector.path
import androidx.compose.ui.unit.dp

/**
 * Lightweight pure Jetpack Compose vector icon set for CamCraft.
 * All icons use a 24dp viewport with 1.7dp rounded-cap strokes.
 */
object CamCraftIcons {

    private val StrokeBrush = SolidColor(Color.White)

    private inline fun strokeIcon(
        name: String,
        block: ImageVector.Builder.() -> Unit,
    ): ImageVector = ImageVector.Builder(
        name = name,
        defaultWidth = 24.dp,
        defaultHeight = 24.dp,
        viewportWidth = 24f,
        viewportHeight = 24f,
    ).apply(block).build()

    private inline fun ImageVector.Builder.strokePath(
        strokeWidth: Float = 1.7f,
        crossinline pathData: PathBuilder.() -> Unit,
    ) {
        path(
            fill = null,
            stroke = StrokeBrush,
            strokeLineWidth = strokeWidth,
            strokeLineCap = StrokeCap.Round,
            strokeLineJoin = StrokeJoin.Round,
            pathBuilder = { pathData() },
        )
    }

    val SwitchCamera: ImageVector by lazy {
        strokeIcon("SwitchCamera") {
            // Outer camera silhouette
            strokePath {
                moveTo(4f, 6f)
                lineTo(7.5f, 6f)
                lineTo(9.2f, 4f)
                lineTo(14.8f, 4f)
                lineTo(16.5f, 6f)
                lineTo(20f, 6f)
                quadTo(22f, 6f, 22f, 8f)
                lineTo(22f, 18f)
                quadTo(22f, 20f, 20f, 20f)
                lineTo(4f, 20f)
                quadTo(2f, 20f, 2f, 18f)
                lineTo(2f, 8f)
                quadTo(2f, 6f, 4f, 6f)
                close()
            }
            // Top curved rotation arrow
            strokePath {
                moveTo(8.5f, 11.5f)
                arcTo(
                    horizontalEllipseRadius = 3.8f,
                    verticalEllipseRadius = 3.8f,
                    theta = 0f,
                    isMoreThanHalf = false,
                    isPositiveArc = true,
                    x1 = 15.5f,
                    y1 = 11.5f,
                )
                moveTo(13.5f, 11.5f)
                lineTo(15.7f, 11.7f)
                lineTo(15.5f, 9.5f)
            }
            // Bottom curved rotation arrow
            strokePath {
                moveTo(15.5f, 14.5f)
                arcTo(
                    horizontalEllipseRadius = 3.8f,
                    verticalEllipseRadius = 3.8f,
                    theta = 0f,
                    isMoreThanHalf = false,
                    isPositiveArc = true,
                    x1 = 8.5f,
                    y1 = 14.5f,
                )
                moveTo(10.5f, 14.5f)
                lineTo(8.3f, 14.3f)
                lineTo(8.5f, 16.5f)
            }
        }
    }

    val Torch: ImageVector by lazy {
        strokeIcon("Torch") {
            strokePath {
                moveTo(13f, 2f)
                lineTo(3f, 14f)
                lineTo(12f, 14f)
                lineTo(11f, 22f)
                lineTo(21f, 10f)
                lineTo(12f, 10f)
                close()
            }
        }
    }

    val MicOn: ImageVector by lazy {
        strokeIcon("MicOn") {
            strokePath {
                moveTo(12f, 2f)
                quadTo(15f, 2f, 15f, 5f)
                lineTo(15f, 10f)
                quadTo(15f, 13f, 12f, 13f)
                quadTo(9f, 13f, 9f, 10f)
                lineTo(9f, 5f)
                quadTo(9f, 2f, 12f, 2f)
                close()
            }
            strokePath {
                moveTo(5f, 10f)
                lineTo(5f, 11f)
                arcTo(
                    horizontalEllipseRadius = 7f,
                    verticalEllipseRadius = 7f,
                    theta = 0f,
                    isMoreThanHalf = false,
                    isPositiveArc = false,
                    x1 = 19f,
                    y1 = 11f,
                )
                lineTo(19f, 10f)
                moveTo(12f, 18f)
                lineTo(12f, 22f)
                moveTo(8f, 22f)
                lineTo(16f, 22f)
            }
        }
    }

    val MicOff: ImageVector by lazy {
        strokeIcon("MicOff") {
            strokePath {
                moveTo(9f, 6f)
                lineTo(9f, 5f)
                quadTo(9f, 2f, 12f, 2f)
                quadTo(15f, 2f, 15f, 5f)
                lineTo(15f, 9.5f)
                moveTo(9.3f, 11.4f)
                quadTo(10f, 13f, 12f, 13f)
                lineTo(12.6f, 12.9f)
                moveTo(5f, 10f)
                lineTo(5f, 11f)
                arcTo(
                    horizontalEllipseRadius = 7f,
                    verticalEllipseRadius = 7f,
                    theta = 0f,
                    isMoreThanHalf = false,
                    isPositiveArc = false,
                    x1 = 15.2f,
                    y1 = 17.2f,
                )
                moveTo(19f, 10f)
                lineTo(19f, 11f)
                arcTo(
                    horizontalEllipseRadius = 7f,
                    verticalEllipseRadius = 7f,
                    theta = 0f,
                    isMoreThanHalf = false,
                    isPositiveArc = true,
                    x1 = 18.5f,
                    y1 = 13.6f,
                )
                moveTo(12f, 18f)
                lineTo(12f, 22f)
                moveTo(8f, 22f)
                lineTo(16f, 22f)
                moveTo(2f, 2f)
                lineTo(22f, 22f)
            }
        }
    }

    val GridOn: ImageVector by lazy {
        strokeIcon("GridOn") {
            strokePath {
                moveTo(5f, 3f)
                lineTo(19f, 3f)
                quadTo(21f, 3f, 21f, 5f)
                lineTo(21f, 19f)
                quadTo(21f, 21f, 19f, 21f)
                lineTo(5f, 21f)
                quadTo(3f, 21f, 3f, 19f)
                lineTo(3f, 5f)
                quadTo(3f, 3f, 5f, 3f)
                close()
                moveTo(9f, 3f)
                lineTo(9f, 21f)
                moveTo(15f, 3f)
                lineTo(15f, 21f)
                moveTo(3f, 9f)
                lineTo(21f, 9f)
                moveTo(3f, 15f)
                lineTo(21f, 15f)
            }
        }
    }

    val OledDim: ImageVector by lazy {
        strokeIcon("OledDim") {
            strokePath {
                moveTo(12f, 3f)
                arcTo(
                    horizontalEllipseRadius = 9f,
                    verticalEllipseRadius = 9f,
                    theta = 0f,
                    isMoreThanHalf = true,
                    isPositiveArc = false,
                    x1 = 21f,
                    y1 = 12f,
                )
                arcTo(
                    horizontalEllipseRadius = 7.28f,
                    verticalEllipseRadius = 7.28f,
                    theta = 0f,
                    isMoreThanHalf = false,
                    isPositiveArc = true,
                    x1 = 12f,
                    y1 = 3f,
                )
                close()
            }
        }
    }

    /** Two sliders. */
    val Settings: ImageVector by lazy {
        strokeIcon("Settings") {
            strokePath {
                moveTo(3f, 7f)
                lineTo(13f, 7f)
                moveTo(19f, 7f)
                lineTo(21f, 7f)
                circle(16f, 7f, 3f)
                moveTo(3f, 17f)
                lineTo(5f, 17f)
                moveTo(11f, 17f)
                lineTo(21f, 17f)
                circle(8f, 17f, 3f)
            }
        }
    }

    val Back: ImageVector by lazy {
        strokeIcon("Back") {
            strokePath {
                moveTo(15f, 5f)
                lineTo(8f, 12f)
                lineTo(15f, 19f)
            }
        }
    }

    val Close: ImageVector by lazy {
        strokeIcon("Close") {
            strokePath {
                moveTo(6f, 6f)
                lineTo(18f, 18f)
                moveTo(18f, 6f)
                lineTo(6f, 18f)
            }
        }
    }

    private fun PathBuilder.circle(x: Float, y: Float, radius: Float) {
        moveTo(x - radius, y)
        arcToRelative(radius, radius, 0f, false, true, 2 * radius, 0f)
        arcToRelative(radius, radius, 0f, false, true, -2 * radius, 0f)
    }
}
