package com.metrolist.desktop.auth

import com.metrolist.innertube.models.Artist
import com.metrolist.innertube.models.PlaylistItem
import com.metrolist.innertube.models.SongItem
import com.metrolist.innertube.pages.PlaylistPage
import com.sun.net.httpserver.HttpServer
import java.awt.Desktop
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.URI
import java.net.URLDecoder
import java.net.URLEncoder
import java.net.http.HttpClient
import java.net.http.HttpRequest
import java.net.http.HttpResponse
import java.nio.charset.StandardCharsets.UTF_8
import java.nio.file.Files
import java.nio.file.Path
import java.security.MessageDigest
import java.security.SecureRandom
import java.time.Duration
import java.util.Base64
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runInterruptible
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.*

internal class YouTubeOAuthException(message: String) : Exception(message)

internal class YouTubeOAuth {
    private val http = HttpClient.newBuilder().connectTimeout(Duration.ofSeconds(10)).build()
    private val randomness = SecureRandom()

    internal class Session(
        val clientId: String,
        val clientSecret: String?,
        internal var token: Token,
    ) {
        internal val refreshLock = Mutex()
    }

    internal class Token(
        val access: String,
        val refresh: String?,
        val expiresAt: Long,
    )

    suspend fun connect(): Session {
        val path = System.getenv("METROLIST_GOOGLE_OAUTH_CONFIG")?.takeIf(String::isNotBlank)?.let(Path::of)
            ?: Path.of(System.getProperty("user.home"), ".metrolist", "google-oauth-client.json")
        val credentials = try {
            runInterruptible(Dispatchers.IO) { Json.parseToJsonElement(Files.readString(path)).jsonObject.obj("installed") }
        } catch (_: java.io.IOException) {
            null
        } catch (_: IllegalArgumentException) {
            null
        }
        val id = (System.getenv("METROLIST_GOOGLE_OAUTH_CLIENT_ID")?.trim()?.takeIf(String::isNotBlank)
            ?: credentials?.text("client_id"))?.takeIf { it.endsWith(".apps.googleusercontent.com") }
        val secret = credentials?.text("client_secret")?.takeIf { it.isNotBlank() && credentials.text("client_id") == id }
        if (id == null) {
            throw YouTubeOAuthException("Configure a Google Desktop OAuth client in ~/.metrolist/google-oauth-client.json.")
        }
        val verifier = randomValue()
        val state = randomValue()
        val challenge = Base64.getUrlEncoder().withoutPadding().encodeToString(
            MessageDigest.getInstance("SHA-256").digest(verifier.toByteArray(UTF_8)),
        )
        val callback = GoogleLoopbackCallback(state)
        val redirect = callback.redirectUri
        val authorizationUri = URI.create(
            "https://accounts.google.com/o/oauth2/v2/auth?" + parameters(
                "client_id" to id,
                "redirect_uri" to redirect,
                "response_type" to "code",
                "scope" to "https://www.googleapis.com/auth/youtube.readonly",
                "state" to state,
                "code_challenge" to challenge,
                "code_challenge_method" to "S256",
                "prompt" to "select_account",
                "access_type" to "offline",
            ),
        )
        val code = try {
            openAuthorizationBrowser(authorizationUri)
            withTimeoutOrNull(180_000) { callback.code.await() }
                ?: throw YouTubeOAuthException("Google sign-in timed out. Try again.")
        } finally {
            callback.close()
        }
        val credentialsToken = requestToken(
            "client_id" to id, "client_secret" to secret, "code" to code,
            "code_verifier" to verifier, "redirect_uri" to redirect, "grant_type" to "authorization_code",
        )
        return Session(id, secret, credentialsToken)
    }

    suspend fun channel(session: Session): String =
        pages(session, "channels", "part" to "snippet", "mine" to "true")
            .firstOrNull()?.obj("snippet")?.text("title")
            ?: throw YouTubeOAuthException("This account has no YouTube channel.")

    suspend fun playlists(session: Session): List<PlaylistItem> =
        pages(session, "playlists", "part" to "snippet,contentDetails", "mine" to "true").mapNotNull { item ->
            val id = item.text("id") ?: return@mapNotNull null
            val snippet = item.obj("snippet") ?: return@mapNotNull null
            PlaylistItem(
                id = id,
                title = snippet.text("title") ?: return@mapNotNull null,
                author = snippet.text("channelTitle")?.let { Artist(it, null) },
                songCountText = item.obj("contentDetails")?.text("itemCount")?.let { "$it items" },
                thumbnail = thumbnail(snippet),
                playEndpoint = null,
                shuffleEndpoint = null,
                radioEndpoint = null,
            )
        }

    suspend fun playlist(session: Session, playlist: PlaylistItem): PlaylistPage {
        val songs = pages(session, "playlistItems", "part" to "snippet", "playlistId" to playlist.id).mapNotNull { item ->
            val snippet = item.obj("snippet") ?: return@mapNotNull null
            val videoId = snippet.obj("resourceId")?.text("videoId") ?: return@mapNotNull null
            val image = thumbnail(snippet) ?: return@mapNotNull null
            SongItem(
                id = videoId,
                title = snippet.text("title") ?: return@mapNotNull null,
                artists = snippet.text("videoOwnerChannelTitle")?.let { listOf(Artist(it, null)) }.orEmpty(),
                thumbnail = image,
            )
        }
        return PlaylistPage(playlist, songs, null, null)
    }

    private suspend fun pages(session: Session, resource: String, vararg arguments: Pair<String, String>): List<JsonObject> {
        val result = mutableListOf<JsonObject>()
        val seen = mutableSetOf<String>()
        var next: String? = null
        do {
            val query = arguments.toList() + ("maxResults" to "50") + listOfNotNull(next?.let { "pageToken" to it })
            val url = URI.create("https://www.googleapis.com/youtube/v3/$resource?" + parameters(*query.toTypedArray()))
            val token = accessToken(session)
            fun request(access: String) = HttpRequest.newBuilder(url).timeout(Duration.ofSeconds(20))
                .header("Authorization", "Bearer $access").build()
            var response = send(request(token))
            if (response.statusCode() == 401) response = send(request(accessToken(session, rejected = token)))
            if (response.statusCode() != 200) {
                throw YouTubeOAuthException("YouTube could not load the library (HTTP ${response.statusCode()}).")
            }
            val page = Json.parseToJsonElement(response.body()).jsonObject
            result += (page["items"] as? JsonArray).orEmpty().filterIsInstance<JsonObject>()
            next = page.text("nextPageToken")?.takeIf(seen::add)
        } while (next != null)
        return result
    }

    private suspend fun accessToken(session: Session, rejected: String? = null): String = session.refreshLock.withLock {
        val token = session.token
        if (token.expiresAt > System.currentTimeMillis() + 30_000 && token.access != rejected) return@withLock token.access
        val refresh = token.refresh ?: throw YouTubeOAuthException("YouTube access expired. Disconnect and sign in again.")
        val updated = requestToken(
            "client_id" to session.clientId, "client_secret" to session.clientSecret,
            "grant_type" to "refresh_token", "refresh_token" to refresh,
        )
        session.token = Token(updated.access, updated.refresh ?: refresh, updated.expiresAt)
        updated.access
    }

    private suspend fun requestToken(vararg form: Pair<String, String?>): Token {
        val request = HttpRequest.newBuilder(URI.create("https://oauth2.googleapis.com/token"))
            .timeout(Duration.ofSeconds(20))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .POST(HttpRequest.BodyPublishers.ofString(parameters(*form))).build()
        val response = send(request)
        if (response.statusCode() != 200) {
            throw YouTubeOAuthException("Google could not authorize this session (HTTP ${response.statusCode()}).")
        }
        val body = Json.parseToJsonElement(response.body()).jsonObject
        val access = body.text("access_token")?.takeIf(String::isNotBlank)
            ?: throw YouTubeOAuthException("Google did not return an access token.")
        val expires = body.text("expires_in")?.toLongOrNull()?.coerceIn(0, 86_400) ?: 0
        return Token(access, body.text("refresh_token"), System.currentTimeMillis() + expires * 1000)
    }

    private suspend fun send(request: HttpRequest): HttpResponse<String> =
        runInterruptible(Dispatchers.IO) { http.send(request, HttpResponse.BodyHandlers.ofString()) }

    private fun randomValue(): String = Base64.getUrlEncoder().withoutPadding().encodeToString(
        ByteArray(32).also(randomness::nextBytes),
    )

    private fun thumbnail(snippet: JsonObject): String? = snippet.obj("thumbnails")?.let { images ->
        listOf("medium", "default", "high").firstNotNullOfOrNull { images.obj(it)?.text("url") }
    }
}

internal class GoogleLoopbackCallback(private val state: String) : AutoCloseable {
    val code = CompletableDeferred<String>()
    private val server = HttpServer.create(InetSocketAddress(InetAddress.getByName("127.0.0.1"), 0), 0)
    val redirectUri = "http://127.0.0.1:${server.address.port}/oauth/callback"

    init {
        server.createContext("/oauth/callback") { exchange ->
            exchange.use {
                val query = runCatching {
                    exchange.requestURI.rawQuery.orEmpty().split('&').mapNotNull { pair ->
                        val parts = pair.split('=', limit = 2)
                        if (parts.size == 2) URLDecoder.decode(parts[0], UTF_8) to URLDecoder.decode(parts[1], UTF_8) else null
                    }.groupBy({ it.first }, { it.second })
                }.getOrDefault(emptyMap())
                val matches = exchange.requestMethod == "GET" && exchange.requestURI.path == "/oauth/callback" &&
                    query["state"]?.singleOrNull() == state && !code.isCompleted
                val value = query["code"]?.singleOrNull()?.takeIf(String::isNotBlank)
                val accepted = matches && value != null && "error" !in query
                val text = when {
                    accepted -> "Google authorization received. Return to Metrolist to finish connecting."
                    matches -> "Google authorization was canceled. Return to Metrolist."
                    else -> "Invalid or expired Metrolist authorization request."
                }
                exchange.responseHeaders.set("Content-Type", "text/plain; charset=utf-8")
                exchange.responseHeaders.set("Cache-Control", "no-store")
                exchange.responseHeaders.set("Referrer-Policy", "no-referrer")
                try {
                    val bytes = text.toByteArray(UTF_8)
                    exchange.sendResponseHeaders(if (matches) 200 else 400, bytes.size.toLong())
                    exchange.responseBody.write(bytes)
                } finally {
                    if (accepted) code.complete(value)
                    else if (matches) code.completeExceptionally(YouTubeOAuthException("Google authorization was canceled."))
                }
            }
        }
        server.start()
    }

    override fun close() {
        server.stop(0)
    }
}

private suspend fun openAuthorizationBrowser(uri: URI) = runInterruptible(Dispatchers.IO) {
    val linux = System.getProperty("os.name").startsWith("Linux", ignoreCase = true)
    val launched = if (linux) {
        runCatching {
            val launcher = ProcessBuilder("xdg-open", uri.toASCIIString())
                .redirectOutput(ProcessBuilder.Redirect.DISCARD).redirectError(ProcessBuilder.Redirect.DISCARD).start()
            !launcher.waitFor(3, java.util.concurrent.TimeUnit.SECONDS) || launcher.exitValue() == 0
        }.getOrDefault(false)
    } else {
        runCatching { Desktop.getDesktop().browse(uri) }.isSuccess
    }
    if (!launched) throw YouTubeOAuthException("Could not open the default browser.")
}

private fun parameters(vararg values: Pair<String, String?>): String =
    values.mapNotNull { (key, value) ->
        value?.let { "${URLEncoder.encode(key, UTF_8)}=${URLEncoder.encode(it, UTF_8)}" }
    }.joinToString("&")

private fun JsonObject.obj(key: String): JsonObject? = this[key] as? JsonObject
private fun JsonObject.text(key: String): String? = (this[key] as? JsonPrimitive)?.contentOrNull
