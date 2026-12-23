/**
 * Desktop ViewModel — manages real YouTube Music API calls
 */

package com.metrolist.desktop.viewmodel

import androidx.compose.runtime.*
import com.metrolist.desktop.auth.DesktopPreferences
import com.metrolist.desktop.auth.YouTubeOAuth
import com.metrolist.desktop.auth.YouTubeOAuthException
import com.metrolist.desktop.data.LocalPlaylist
import com.metrolist.desktop.data.LocalPlaylistStore
import com.metrolist.desktop.player.PlayerSong
import com.metrolist.innertube.YouTube
import com.metrolist.innertube.utils.parseCookieString
import com.metrolist.innertube.models.YTItem
import com.metrolist.innertube.models.SongItem
import com.metrolist.innertube.models.AlbumItem
import com.metrolist.innertube.models.ArtistItem
import com.metrolist.innertube.models.PlaylistItem
import com.metrolist.innertube.pages.ArtistPage
import com.metrolist.innertube.pages.HomePage
import com.metrolist.innertube.pages.PlaylistPage
import com.metrolist.innertube.pages.SearchSummary
import com.metrolist.desktop.importer.ExternalPlaylist
import com.metrolist.desktop.importer.MatchedTrack
import com.metrolist.desktop.importer.PlaylistMatcher
import com.metrolist.desktop.importer.SpotifyPlaylistImporter
import kotlinx.coroutines.*

class DesktopViewModel(private val scope: CoroutineScope) {

    // ── Home ──
    var homeSections by mutableStateOf<List<HomePage.Section>>(emptyList())
        private set
    var homeLoading by mutableStateOf(false)
        private set
    var homeError by mutableStateOf<String?>(null)
        private set

    // ── Search ──
    var searchResults by mutableStateOf<List<YTItem>>(emptyList())
        private set
    var searchSummaries by mutableStateOf<List<SearchSummary>>(emptyList())
        private set
    var searchLoading by mutableStateOf(false)
        private set
    private var homeJob: Job? = null
    var searchFailed by mutableStateOf(false)
        private set
    private var searchJob: Job? = null

    // ── Account ──
    var accountName by mutableStateOf<String?>(null)
        private set
    var accountEmail by mutableStateOf<String?>(null)
        private set
    var isLoggedIn by mutableStateOf(false)
        private set
    var loginInProgress by mutableStateOf(false)
        private set
    var loginError by mutableStateOf<String?>(null)
        private set
    private var loginJob: Job? = null
    private val youtubeOAuth by lazy { YouTubeOAuth() }
    private var oauthSession by mutableStateOf<YouTubeOAuth.Session?>(null)
    val hasYouTubeAccount: Boolean get() = isLoggedIn || oauthSession != null
    val usesYouTubeOAuth: Boolean get() = oauthSession != null
    private var playlistJob: Job? = null

    fun signInWithGoogle() {
        if (loginInProgress || hasYouTubeAccount) return
        loginError = null
        loginInProgress = true
        loginJob = scope.launch {
            try {
                val session = youtubeOAuth.connect()
                val channel = youtubeOAuth.channel(session)
                val playlists = youtubeOAuth.playlists(session)
                ensureActive()
                oauthSession = session
                accountName = channel
                userPlaylists = playlists
            } catch (e: CancellationException) {
                throw e
            } catch (e: YouTubeOAuthException) {
                loginError = e.message
            } catch (_: Exception) {
                loginError = "Could not connect to Google or read your YouTube playlists. Try again."
            } finally {
                loginInProgress = false
            }
        }
    }

    fun cancelYouTubeSignIn() {
        loginJob?.cancel()
    }


    // ── Artist info (for now-playing panel) ──
    var artistPage by mutableStateOf<ArtistPage?>(null)
        private set
    var artistLoading by mutableStateOf(false)
        private set
    private var lastArtistId: String? = null

    // ── Playlist info ──
    var currentPlaylistId by mutableStateOf<String?>(null)
        private set
    var currentLocalPlaylistId by mutableStateOf<String?>(null)
        private set
    var currentPlaylistPage by mutableStateOf<com.metrolist.innertube.pages.PlaylistPage?>(null)
        private set
    var playlistLoading by mutableStateOf(false)
        private set
    var playlistError by mutableStateOf<String?>(null)
        private set

    var externalPlaylist by mutableStateOf<ExternalPlaylist?>(null)
        private set
    var externalMatches by mutableStateOf<List<MatchedTrack>>(emptyList())
        private set
    var externalImportLoading by mutableStateOf(false)
        private set
    var externalImportError by mutableStateOf<String?>(null)
        private set

    val localPlaylistsRevision: Long
        get() = LocalPlaylistStore.revision

    val localPlaylists: List<LocalPlaylist>
        get() {
            val rev = LocalPlaylistStore.revision
            return LocalPlaylistStore.playlists.toList()
        }

    val currentLocalPlaylist: LocalPlaylist?
        get() = currentLocalPlaylistId?.let(LocalPlaylistStore::getPlaylist)

    // ── User playlists (for left sidebar) ──
    var userPlaylists by mutableStateOf<List<PlaylistItem>>(emptyList())
        private set

    // ── Liked songs (YTMusic library playlist "LM") ──
    var likedSongsPage by mutableStateOf<PlaylistPage?>(null)
        private set
    var likedSongsLoading by mutableStateOf(false)
        private set
    var likedSongsError by mutableStateOf<String?>(null)
        private set

    // ── Liked song IDs (local — used for search boost + heart icon) ──
    var likedSongIds by mutableStateOf<Set<String>>(emptySet())
        private set

    // ── Sidebar playlist reorder order ──
    var sidebarPlaylistOrder by mutableStateOf<List<String>>(DesktopPreferences.load().sidebarPlaylistOrder)
        private set

    // ── Text input focus tracking (for global spacebar play/pause shortcut) ──
    var isTextInputActive by mutableStateOf(false)

    // ── Recent searches (persisted, newest-first, max 10) ──
    var recentSearches by mutableStateOf<List<com.metrolist.desktop.auth.RecentSearchEntry>>(
        DesktopPreferences.load().recentSearches
    )
        private set

    /**
     * Record a played search result so it appears in the recent-searches dropdown.
     * Deduplicates by [videoId] and caps the list at 10 entries.
     */
    fun addRecentSearch(entry: com.metrolist.desktop.auth.RecentSearchEntry) {
        val updated = (listOf(entry) + recentSearches.filter { it.videoId != entry.videoId })
            .take(10)
        recentSearches = updated
        DesktopPreferences.save(DesktopPreferences.load().copy(recentSearches = updated))
    }

    /** Remove a single entry from recent searches by video ID. */
    fun removeRecentSearch(videoId: String) {
        val updated = recentSearches.filter { it.videoId != videoId }
        recentSearches = updated
        DesktopPreferences.save(DesktopPreferences.load().copy(recentSearches = updated))
    }

    /** Clear all recent searches. */
    fun clearRecentSearches() {
        recentSearches = emptyList()
        DesktopPreferences.save(DesktopPreferences.load().copy(recentSearches = emptyList()))
    }

    fun updateSidebarPlaylistOrder(newOrder: List<String>) {
        sidebarPlaylistOrder = newOrder
        DesktopPreferences.save(
            DesktopPreferences.load().copy(sidebarPlaylistOrder = newOrder)
        )
    }

    init {
        initYouTube()
    }

    private fun initYouTube() {
        val config = DesktopPreferences.load()
        if (!parseCookieString(config.cookie)["SAPISID"].isNullOrBlank()) {
            YouTube.cookie = config.cookie
            YouTube.visitorData = config.visitorData.ifBlank { null }
            YouTube.dataSyncId = config.dataSyncId.ifBlank { null }
            isLoggedIn = true
            accountName = config.accountName.ifBlank { null }
            accountEmail = config.accountEmail.ifBlank { null }
            if (isLoggedIn) {
                loadUserPlaylists()
                loadLikedSongs()
            }
        }
    }

    /** Load user's liked songs from YTMusic library ("LM") — requires login. */
    fun loadLikedSongs(force: Boolean = false) {
        if (!isLoggedIn) return
        if (likedSongsPage != null && !force && !likedSongsLoading) return
        likedSongsLoading = true
        likedSongsError = null
        scope.launch(Dispatchers.IO) {
            YouTube.playlist("LM").onSuccess { page ->
                likedSongsPage = page
                likedSongsLoading = false
                val ids = page.songs.map { it.id }.toSet()
                if (ids.isNotEmpty()) {
                    likedSongIds = likedSongIds + ids
                }
            }.onFailure { err ->
                likedSongsError = err.message ?: "Failed to load liked songs"
                likedSongsLoading = false
            }
        }
    }

    fun loadHome(force: Boolean = false) {
        if (homeLoading && !force) return
        homeJob?.cancel()
        homeLoading = true
        homeError = null
        homeJob = scope.launch {
            withContext(Dispatchers.IO) { YouTube.home() }.onSuccess { page ->
                homeSections = page.sections
                homeLoading = false
            }.onFailure { e ->
                homeError = e.message ?: "Failed to load"
                homeLoading = false
            }
        }
    }

    fun search(query: String) {
        searchJob?.cancel()
        searchFailed = false
        if (query.isBlank()) {
            searchResults = emptyList()
            searchSummaries = emptyList()
            searchLoading = false
            return
        }
        searchLoading = true
        searchResults = emptyList()
        searchSummaries = emptyList()
        searchJob = scope.launch {
            try {
                val summaries = withContext(Dispatchers.IO) { YouTube.searchSummary(query).getOrThrow() }.summaries
                searchSummaries = summaries
                searchResults = summaries.flatMap { it.items }.distinctBy { it.id }
                searchLoading = false

                // The mobile All tab normally receives a Songs section from the
                // summary endpoint. Some queries only return Top result, while
                // the same query's Songs filter still contains the remaining
                // tracks. Keep Top result first and use that filtered response
                // as a fallback so desktop does not hide valid matches.
                if (summaries.size == 1) {
                    val summaryIds = summaries.flatMap { it.items }.map { it.id }.toSet()
                    val fallbackSongs = withContext(Dispatchers.IO) { YouTube.search(query, YouTube.SearchFilter.FILTER_SONG) }
                        .getOrNull()
                        ?.items
                        ?.filterNot { it.id in summaryIds }
                        .orEmpty()
                    if (fallbackSongs.isNotEmpty()) {
                        searchSummaries = summaries + SearchSummary("Songs", fallbackSongs)
                        searchResults = (searchResults + fallbackSongs).distinctBy { it.id }
                    }
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                searchFailed = true
                searchResults = emptyList()
                searchSummaries = emptyList()
            }
            searchLoading = false
        }
    }

    /**
     * Fetch artist page for the now-playing panel.
     * Only fetches if the artistId has actually changed (avoids re-fetching on every seek).
     */
    fun loadArtist(artistId: String) {
        if (artistId == lastArtistId) return
        lastArtistId = artistId
        artistPage = null
        artistLoading = true
        scope.launch(Dispatchers.IO) {
            YouTube.artist(artistId).onSuccess { page ->
                artistPage = page
                artistLoading = false
            }.onFailure {
                artistLoading = false
            }
        }
    }

    /** Clear artist panel (call when song changes to a different artist) */
    fun clearArtist() {
        lastArtistId = null
        artistPage = null
        artistLoading = false
    }

    /** Load user's playlists from YTMusic library — requires login. */
    fun loadUserPlaylists() {
        if (!isLoggedIn) return
        scope.launch(Dispatchers.IO) {
            YouTube.library("FEmusic_liked_playlists").onSuccess { result ->
                userPlaylists = result.items.filterIsInstance<PlaylistItem>()
            }.onFailure {
                userPlaylists = emptyList()
            }
        }
    }

    fun openPlaylist(playlistId: String) {
        playlistJob?.cancel()
        currentPlaylistId = playlistId
        currentLocalPlaylistId = null
        playlistLoading = true
        playlistError = null
        currentPlaylistPage = null
        val session = oauthSession
        val privatePlaylist = userPlaylists.firstOrNull { it.id == playlistId }
        playlistJob = scope.launch {
            try {
                val page = if (session != null && privatePlaylist != null) {
                    youtubeOAuth.playlist(session, privatePlaylist)
                } else {
                    YouTube.playlist(playlistId).getOrThrow()
                }
                ensureActive()
                if (currentPlaylistId == playlistId) currentPlaylistPage = page
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (currentPlaylistId == playlistId) playlistError =
                    if (e is YouTubeOAuthException) e.message else "Failed to load playlist."
            } finally {
                if (isActive && currentPlaylistId == playlistId) playlistLoading = false
            }
        }
    }

    fun retryCurrentPlaylist() {
        currentPlaylistId?.let(::openPlaylist)
    }

    fun openLocalPlaylist(playlistId: String) {
        currentLocalPlaylistId = playlistId
        currentPlaylistId = null
        currentPlaylistPage = null
        playlistLoading = false
        playlistError = null
    }

    fun clearPlaylistSelection() {
        currentLocalPlaylistId = null
        currentPlaylistId = null
        currentPlaylistPage = null
        playlistLoading = false
        playlistError = null
    }

    fun createLocalPlaylist(name: String): LocalPlaylist? {
        val normalized = name.trim()
        if (normalized.isBlank()) return null
        val playlist = LocalPlaylistStore.createPlaylist(normalized)
        openLocalPlaylist(playlist.id)
        return playlist
    }

    fun renameLocalPlaylist(playlistId: String, newName: String) {
        val normalized = newName.trim()
        if (normalized.isBlank()) return
        LocalPlaylistStore.renamePlaylist(playlistId, normalized)
    }

    fun deleteLocalPlaylist(playlistId: String) {
        LocalPlaylistStore.deletePlaylist(playlistId)
        if (currentLocalPlaylistId == playlistId) {
            clearPlaylistSelection()
        }
    }

    fun addSongToLocalPlaylist(playlistId: String, song: PlayerSong): Boolean {
        return LocalPlaylistStore.addSongToPlaylist(playlistId, song)
    }

    fun importSpotifyPlaylist(url: String) {
        if (externalImportLoading) return
        externalImportLoading = true
        externalImportError = null
        externalPlaylist = null
        externalMatches = emptyList()
        scope.launch(Dispatchers.IO) {
            runCatching {
                val playlist = SpotifyPlaylistImporter().import(url)
                val matches = PlaylistMatcher().match(playlist.tracks)
                playlist to matches
            }.onSuccess { (playlist, matches) ->
                externalPlaylist = playlist
                externalMatches = matches
                externalImportLoading = false
            }.onFailure { error ->
                externalImportError = error.message ?: "Gagal membaca playlist Spotify."
                externalImportLoading = false
            }
        }
    }

    fun clearExternalImport() {
        externalPlaylist = null
        externalMatches = emptyList()
        externalImportError = null
        externalImportLoading = false
    }

    fun createLocalPlaylistFromMatches(name: String, matches: List<MatchedTrack>): LocalPlaylist? {
        val playlist = createLocalPlaylist(name) ?: return null
        val songs = matches.mapNotNull { match ->
            match.youtubeId?.let { id ->
                PlayerSong(id, match.youtubeTitle ?: match.source.title, match.youtubeArtist ?: match.source.artist, match.albumArt, match.durationMs)
            }
        }
        LocalPlaylistStore.addSongsToPlaylist(playlist.id, songs)
        return LocalPlaylistStore.getPlaylist(playlist.id)
    }

    fun removeSongFromLocalPlaylist(playlistId: String, songId: String) {
        LocalPlaylistStore.removeSongFromPlaylist(playlistId, songId)
    }

    /**
     * Toggle like on a song by its video ID. Tracks liked IDs locally so the
     * heart icon and search ranking react immediately.
     */
    fun toggleLike(songId: String) {
        val nowLiked = songId !in likedSongIds
        likedSongIds = if (nowLiked) likedSongIds + songId else likedSongIds - songId
        // Persist to YouTube best-effort (fire and forget)
        scope.launch(Dispatchers.IO) {
            runCatching { YouTube.likeVideo(songId, nowLiked) }
        }
    }

    fun isLiked(songId: String): Boolean = songId in likedSongIds

    /** Search for an artist by name and load their page for the now-playing panel. */
    fun searchArtistForPanel(artistName: String) {
        artistLoading = true
        scope.launch(Dispatchers.IO) {
            YouTube.searchSummary(artistName).onSuccess { page ->
                val artistItem = page.summaries
                    .flatMap { it.items }
                    .filterIsInstance<ArtistItem>()
                    .firstOrNull()
                if (artistItem != null) {
                    loadArtist(artistItem.id)
                } else {
                    artistLoading = false
                }
            }.onFailure {
                artistLoading = false
            }
        }
    }

    fun clearLoginError() {
        loginError = null
    }

    fun loginWithCookie(
        cookie: String,
        visitorData: String = "",
        dataSyncId: String = "",
        onSuccess: () -> Unit = {},
        onFailure: (String) -> Unit = {},
    ) {
        if (loginInProgress) return

        val normalizedCookie = cookie.trim()
        val normalizedVisitorData = visitorData.trim()
        val normalizedDataSyncId = dataSyncId.trim().substringBefore("||")

        if (parseCookieString(normalizedCookie)["SAPISID"].isNullOrBlank()) {
            val message = "The sign-in session is missing SAPISID. Try signing in again."
            loginError = message
            onFailure(message)
            return
        }

        loginInProgress = true
        loginError = null
        loginJob = scope.launch {
            val account = try {
                withTimeoutOrNull(20_000) {
                    YouTube.accountInfo(
                        cookie = normalizedCookie,
                        visitorData = normalizedVisitorData.ifBlank { null },
                        dataSyncId = normalizedDataSyncId.ifBlank { null },
                    )
                }
            } finally {
                loginInProgress = false
            }
            ensureActive()
            val info = account?.getOrNull()
            if (info == null) {
                val message = if (account == null) {
                    "Checking the Google session timed out. Try again."
                } else {
                    "YouTube Music could not verify the Google session. Sign in again and retry."
                }
                loginError = message
                onFailure(message)
                return@launch
            }

            YouTube.cookie = normalizedCookie
            YouTube.visitorData = normalizedVisitorData.ifBlank { null }
            YouTube.dataSyncId = normalizedDataSyncId.ifBlank { null }
            isLoggedIn = true
            accountName = info.name
            accountEmail = info.email
            DesktopPreferences.save(
                DesktopPreferences.load().copy(
                    cookie = normalizedCookie,
                    visitorData = normalizedVisitorData,
                    dataSyncId = normalizedDataSyncId,
                    accountName = info.name,
                    accountEmail = info.email.orEmpty(),
                )
            )
            loadHome(force = true)
            loadUserPlaylists()
            loadLikedSongs(force = true)
            onSuccess()
        }
    }

    fun logout() {
        loginJob?.cancel()
        if (oauthSession != null) {
            playlistJob?.cancel()
            oauthSession = null
            userPlaylists = emptyList()
            currentPlaylistPage = null
            currentPlaylistId = null
            playlistLoading = false
            playlistError = null
            loginError = null
            accountName = null
            return
        }
        loginError = null
        YouTube.cookie = null
        YouTube.visitorData = null
        YouTube.dataSyncId = null
        isLoggedIn = false
        accountName = null
        accountEmail = null
        userPlaylists = emptyList()
        likedSongsPage = null
        likedSongIds = emptySet()
        val config = DesktopPreferences.load().copy(
            cookie = "", visitorData = "", dataSyncId = "",
            accountName = "", accountEmail = "",
        )
        DesktopPreferences.save(config)
        loadHome(force = true)
    }
}
