package com.metrolist.desktop.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.metrolist.desktop.player.PlayerSong

@Composable
internal fun StudioBrand(onHome: () -> Unit) {
    Surface(onClick = onHome, shape = RoundedCornerShape(6.dp), color = MaterialTheme.colorScheme.surfaceContainerLow) {
        Row(
            Modifier.padding(start = 4.dp, end = 12.dp, top = 4.dp, bottom = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                Modifier.size(29.dp).clip(RoundedCornerShape(7.dp)).background(MaterialTheme.colorScheme.primary),
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Rounded.MusicNote, null, Modifier.size(18.dp), tint = MaterialTheme.colorScheme.onPrimary)
            }
            Text("Metrolist", fontWeight = FontWeight.Bold, style = MaterialTheme.typography.titleMedium)
        }
    }
}

@Composable
internal fun StudioRail(
    current: NavScreen,
    onNavigate: (NavScreen) -> Unit,
    onExpand: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier.fillMaxHeight().background(MaterialTheme.colorScheme.surfaceContainerLow).padding(vertical = 9.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        RailAction(NavScreen.LIBRARY, current == NavScreen.PLAYLIST, onExpand, label = "Expand library")
        RailAction(NavScreen.HOME, current == NavScreen.HOME, onClick = { onNavigate(NavScreen.HOME) })
        RailAction(NavScreen.SEARCH, current == NavScreen.SEARCH, onClick = { onNavigate(NavScreen.SEARCH) }, label = "Search")
        HorizontalDivider(
            Modifier.padding(horizontal = 12.dp, vertical = 4.dp),
            color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = .4f),
        )
        for (route in listOf(NavScreen.LIKED, NavScreen.DOWNLOADS, NavScreen.CACHE)) {
            RailAction(route, current == route, onClick = { onNavigate(route) })
        }
        Spacer(Modifier.weight(1f))
        for (route in listOf(NavScreen.LISTEN_TOGETHER, NavScreen.SETTINGS)) {
            RailAction(route, current == route, onClick = { onNavigate(route) })
        }
    }
}

@Composable
private fun RailAction(route: NavScreen, active: Boolean, onClick: () -> Unit, label: String = route.label) {
    val colors = MaterialTheme.colorScheme
    val tint by animateColorAsState(if (active) colors.onPrimaryContainer else colors.onSurfaceVariant)
    FilledTonalIconButton(
        onClick = onClick,
        modifier = Modifier.size(42.dp).semantics { selected = active },
        shape = RoundedCornerShape(8.dp),
        colors = IconButtonDefaults.filledTonalIconButtonColors(
            containerColor = if (active) colors.primaryContainer else colors.surfaceContainerLow,
            contentColor = tint,
        ),
    ) {
        Icon(route.icon, label, Modifier.size(20.dp))
    }
}

@Composable
internal fun StudioHomeIntro(
    feature: PlayerSong?,
    current: Boolean,
    playing: Boolean,
    onFeature: () -> Unit,
    onFind: () -> Unit,
    onNavigate: (NavScreen) -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Column(Modifier.fillMaxWidth().padding(horizontal = 24.dp)) {
        Text(
            "Listen now",
            style = MaterialTheme.typography.headlineLarge,
            fontWeight = FontWeight.Bold,
            letterSpacing = (-.8).sp,
            modifier = Modifier.padding(top = 24.dp, bottom = 18.dp),
        )
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            val narrow = maxWidth < 520.dp
            val hasArtwork = maxWidth >= 345.dp
            val cardHeight = if (narrow) 176.dp else 218.dp
            val artworkWidth = minOf(cardHeight, maxWidth * .37f)
            Surface(
                modifier = Modifier.fillMaxWidth().height(cardHeight),
                shape = RoundedCornerShape(12.dp),
                color = colors.surfaceContainerHigh,
                border = BorderStroke(1.dp, colors.outlineVariant.copy(alpha = .4f)),
            ) {
                Row(Modifier.fillMaxSize(), verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.width(3.dp).fillMaxHeight().background(colors.primary))
                    Column(
                        Modifier.weight(1f).padding(horizontal = if (hasArtwork) 18.dp else 15.dp),
                        verticalArrangement = Arrangement.spacedBy(7.dp),
                    ) {
                        StudioEyebrow(
                            when {
                                current -> "ON THE TURNTABLE"
                                feature != null -> "FROM YOUR MIX"
                                else -> "YOUR LISTENING DESK"
                            },
                        )
                        Text(
                            feature?.title ?: "Find your next track",
                            style = if (narrow) MaterialTheme.typography.headlineSmall else MaterialTheme.typography.displaySmall,
                            fontWeight = FontWeight.Bold,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                        if (!feature?.artist.isNullOrBlank()) {
                            Text(
                                feature?.artist.orEmpty(),
                                style = MaterialTheme.typography.bodyMedium,
                                color = colors.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        Button(
                            onClick = if (feature == null) onFind else onFeature,
                            shape = RoundedCornerShape(7.dp),
                            modifier = Modifier.padding(top = 3.dp),
                            contentPadding = PaddingValues(horizontal = 14.dp, vertical = 8.dp),
                        ) {
                            val paused = current && playing
                            Icon(
                                when {
                                    feature == null -> Icons.Rounded.Search
                                    paused -> Icons.Rounded.Pause
                                    else -> Icons.Rounded.PlayArrow
                                }, null, Modifier.size(19.dp),
                            )
                            Spacer(Modifier.width(7.dp))
                            Text(if (feature == null) "Find music" else if (paused) "Pause" else "Play")
                        }
                    }
                    if (hasArtwork) {
                        Box(
                            Modifier.width(artworkWidth).fillMaxHeight().background(colors.primaryContainer),
                            contentAlignment = Alignment.Center,
                        ) {
                            AsyncImage(feature?.albumArt, null, Modifier.fillMaxSize()) { StudioRecord() }
                        }
                    }
                }
            }
        }
        Text(
            "Collection",
            style = MaterialTheme.typography.titleLarge,
            modifier = Modifier.padding(top = 25.dp, bottom = 9.dp),
        )
        HorizontalDivider(color = colors.outlineVariant.copy(alpha = .45f))
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(3.dp)) {
            for ((route, title) in listOf(NavScreen.LIKED to "Liked songs", NavScreen.DOWNLOADS to "Downloads", NavScreen.CACHE to "Cached")) {
                TextButton(
                    onClick = { onNavigate(route) },
                    modifier = Modifier.weight(1f),
                    shape = RoundedCornerShape(6.dp),
                    contentPadding = PaddingValues(horizontal = 6.dp, vertical = 10.dp),
                ) {
                    Icon(route.icon, null, Modifier.size(17.dp))
                    Spacer(Modifier.width(6.dp))
                    Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis, color = colors.onSurface)
                }
            }
        }
        HorizontalDivider(color = colors.outlineVariant.copy(alpha = .45f))
    }
}

@Composable
private fun StudioRecord() {
    val colors = MaterialTheme.colorScheme
    Canvas(Modifier.fillMaxSize().padding(13.dp)) {
        val outer = size.minDimension * .45f
        drawCircle(colors.surfaceContainerLowest, radius = outer)
        for (groove in 1..5) {
            drawCircle(colors.outlineVariant.copy(alpha = .72f), radius = outer * (1f - groove * .115f), style = Stroke(1.dp.toPx()))
        }
        drawCircle(colors.primary, radius = outer * .31f)
        drawCircle(colors.surfaceContainerLowest, radius = outer * .043f)
    }
}

@Composable
internal fun StudioEyebrow(text: String) {
    Text(
        text, style = MaterialTheme.typography.labelSmall,
        color = MaterialTheme.colorScheme.primary, letterSpacing = 1.2.sp,
    )
}

@Composable
internal fun StudioPlaylistHeading(
    label: String,
    title: String,
    detail: String,
    cover: @Composable () -> Unit,
) {
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 20.dp),
        horizontalArrangement = Arrangement.spacedBy(18.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier.size(104.dp).clip(RoundedCornerShape(9.dp)).background(MaterialTheme.colorScheme.surfaceContainerHigh),
            contentAlignment = Alignment.Center,
        ) { cover() }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(5.dp)) {
            StudioEyebrow(label)
            Text(title, style = MaterialTheme.typography.headlineLarge, fontWeight = FontWeight.Bold,
                maxLines = 2, overflow = TextOverflow.Ellipsis)
            if (detail.isNotBlank()) Text(
                detail,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}
