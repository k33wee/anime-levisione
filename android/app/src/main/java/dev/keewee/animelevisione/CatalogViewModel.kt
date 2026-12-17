@file:androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)

package dev.keewee.animelevisione

import android.app.Application
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import androidx.media3.exoplayer.offline.Download
import androidx.media3.exoplayer.offline.DownloadRequest
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import uniffi.anime_levisione_core.Anime
import uniffi.anime_levisione_core.AppSettings
import uniffi.anime_levisione_core.DiagnosticEvent
import uniffi.anime_levisione_core.DownloadMetadata
import uniffi.anime_levisione_core.Episode
import uniffi.anime_levisione_core.LibrarySnapshot
import uniffi.anime_levisione_core.PlaybackRequest
import uniffi.anime_levisione_core.Release
import uniffi.anime_levisione_core.StreamInfo

/** Empty watchlist, resume points, history and recent searches. */
fun emptyLibrary() =
    LibrarySnapshot(emptyList(), emptyList(), emptyList(), emptyList())

enum class Destination {
    Home,
    Search,
    Library,
    Downloads,
    Settings,
}

data class DetailState(
    val anime: Anime,
    val episodes: List<Episode> = emptyList(),
    val watched: Set<String> = emptySet(),
    val loading: Boolean = true,
    val error: String? = null,
)

/** A core playback request plus the Media3 pieces of the current session. */
class Playback(
    val request: PlaybackRequest,
    val download: DownloadRequest? = null,
    val session: Long = System.nanoTime(),
) {
    val anime get() = request.anime
    val episode get() = request.episode
    val episodes get() = request.sequence
    val stream get() = request.stream
    val resume get() = request.resume
    val wasCompleted get() = request.completed
}

class CatalogViewModel(application: Application) : AndroidViewModel(application) {
    private val app = application as AnimeApplication
    val repository = app.repository
    val offline = app.offline
    var destination by mutableStateOf(Destination.Home)
    var catalogue by mutableStateOf<List<Anime>>(emptyList())
        private set

    var catalogueLoading by mutableStateOf(true)
        private set

    var catalogueError by mutableStateOf<String?>(null)
        private set

    var query by mutableStateOf("")
        private set

    var results by mutableStateOf<List<Anime>>(emptyList())
        private set

    var searching by mutableStateOf(false)
        private set

    var searchError by mutableStateOf<String?>(null)
        private set

    var detail by mutableStateOf<DetailState?>(null)
        private set

    var playback by mutableStateOf<Playback?>(null)
        private set

    var resolving by mutableStateOf(false)
        private set

    var library by mutableStateOf(emptyLibrary())
        private set

    /** `null` until the core has loaded config.toml. */
    var settings by mutableStateOf<AppSettings?>(null)
        private set

    var user by mutableStateOf("")
        private set

    var message by mutableStateOf<String?>(null)
    var accountBusy by mutableStateOf(false)
        private set

    /** A release newer than the installed build, until the user defers it. */
    var update by mutableStateOf<Release?>(null)
        private set

    var diagnostics by mutableStateOf<List<String>>(emptyList())
        private set

    val audioLanguage: String? get() = settings?.preferredAudio
    val autoNext: Boolean get() = settings?.autoplayNext == true

    var preparingDownload by mutableStateOf(false)
        private set

    private var searchJob: Job? = null
    private var detailJob: Job? = null
    private var playJob: Job? = null
    private var detailGeneration = 0
    /** Positions must reach the core in playback order, even across concurrent coroutines. */
    private val progressWrites = Mutex()
    private var syncForeground = false

    fun setSyncForeground(active: Boolean) {
        syncForeground = active
        if (active) sync(automatic = true)
    }

    init {
        offline.wifiOnly(repository.wifiOnly)
        viewModelScope.launch {
            attempt {
                repository.migratePreferences()
                settings = repository.call { it.settings() }
                user = repository.call { it.telegramStatus() }.orEmpty()
                // Saved titles keep the cover they were added with; providers rotate CDN hosts.
                repository.call { it.healArtwork() }
                refreshLibrary()
                sync(automatic = true)
            }
        }
        loadCatalogue()
        checkForUpdate()
        viewModelScope.launch {
            while (true) {
                delay(60_000)
                sync(automatic = true)
            }
        }
        viewModelScope.launch {
            while (true) {
                delay(2000)
                offline.refresh()
            }
        }
    }

    /** Once per start; offline or rate-limited checks stay silent. */
    private fun checkForUpdate() {
        viewModelScope.launch {
            val release =
                try {
                    repository.call { it.latestRelease() }
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Exception) {
                    null
                }
            update = release
        }
    }

    fun deferUpdate() {
        val release = update ?: return
        update = null
        viewModelScope.launch { attempt { repository.call { it.dismissUpdate(release.version) } } }
    }

    private suspend fun attempt(block: suspend () -> Unit) {
        try {
            block()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            DiagnosticLogs.record(DiagnosticEvent.Error(DiagnosticLogs.failure(e), null))
            message = e.message ?: "Something went wrong. Please retry."
        }
    }

    suspend fun refreshLibrary() {
        library = repository.call { it.snapshot() }
    }

    fun loadCatalogue() {
        if (!catalogueLoading) catalogueLoading = true
        viewModelScope.launch {
            catalogueError = null
            try {
                catalogue = repository.call { it.search("") }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                catalogueError = e.message
            } finally {
                catalogueLoading = false
            }
        }
    }

    fun setQuery(value: String, immediate: Boolean = false) {
        query = value
        searchJob?.cancel()
        if (value.isBlank()) {
            results = emptyList()
            searching = false
            searchError = null
            return
        }
        searchJob =
            viewModelScope.launch {
                searching = true
                searchError = null
                try {
                    if (!immediate) delay(350)
                    results = repository.call { it.search(value) }
                    refreshLibrary()
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    searchError = e.message
                } finally {
                    searching = false
                }
            }
    }

    fun open(anime: Anime) {
        detailJob?.cancel()
        val generation = ++detailGeneration
        val cachedEpisodes = offline.downloads.value.cachedEpisodes(anime)
        detail = DetailState(anime, cachedEpisodes)
        detailJob =
            viewModelScope.launch {
                try {
                    val title = repository.call { it.title(anime) }
                    if (generation == detailGeneration)
                        detail = DetailState(title.anime, title.episodes, title.watched.toSet(), false)
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    if (generation == detailGeneration)
                        detail = detail?.copy(loading = false, error = e.message)
                }
            }
    }

    fun closeDetail() {
        ++detailGeneration
        detailJob?.cancel()
        cancelResolve()
        detail = null
    }

    fun toggleWatchlist(anime: Anime) =
        viewModelScope.launch {
            attempt {
                val added = repository.call { it.toggleWatchlist(anime) }
                refreshLibrary()
                message = if (added) "Added to My List" else "Removed from My List"
                sync(automatic = true)
            }
        }

    fun markWatched(anime: Anime, episode: Episode, watched: Boolean) =
        viewModelScope.launch {
            attempt {
                val watchedNumbers = repository.call { it.markWatched(anime, episode, watched) }
                refreshLibrary()
                if (detail?.anime?.key() == anime.key())
                    detail = detail?.copy(watched = watchedNumbers.toSet())
                sync(automatic = true)
            }
        }

    fun play(
        anime: Anime,
        episode: Episode,
        episodes: List<Episode> = detail?.episodes.orEmpty(),
        restart: Boolean = false,
    ) {
        playJob?.cancel()
        resolving = true
        playJob =
            viewModelScope.launch {
                try {
                    val saved =
                        offline.downloads.value.firstOrNull {
                            it.download.state == Download.STATE_COMPLETED &&
                                it.download.request.id == episode.key(anime)
                        }
                    // The core picks the stream (or the completed download), the resume
                    // position and the episode sequence; Media3 only needs the result.
                    val request =
                        repository.call {
                            it.playback(
                                anime,
                                episode,
                                saved?.let {
                                    StreamInfo(it.download.request.uri.toString(), it.metadata.referer, false)
                                },
                                episodes.ifEmpty { offline.downloads.value.cachedEpisodes(anime) },
                                restart,
                            )
                        }
                    playback = Playback(request, saved?.download?.request)
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    message = e.message
                } finally {
                    resolving = false
                }
            }
    }

    fun cancelResolve() {
        playJob?.cancel()
        resolving = false
    }

    fun stopPlayback() {
        cancelResolve()
        playback = null
        viewModelScope.launch { attempt { refreshLibrary() } }
    }

    fun persist(playback: Playback, seconds: Double, duration: Double, completed: Boolean, syncNow: Boolean) {
        // Retain the live position for Activity recreation, including private sessions.
        if (this.playback?.session == playback.session)
            this.playback =
                Playback(
                    playback.request.copy(resume = seconds, completed = completed),
                    playback.download,
                    playback.session,
                )
        if (settings?.privateMode == true) return
        viewModelScope.launch {
            attempt {
                progressWrites.withLock {
                    repository.call {
                        it.recordProgress(
                            playback.anime,
                            playback.episode,
                            seconds,
                            duration,
                            completed,
                        )
                    }
                }
                refreshLibrary()
                if (syncNow) sync(automatic = true)
            }
        }
    }

    fun saveSettings(value: AppSettings) =
        viewModelScope.launch {
            attempt {
                repository.call { it.saveSettings(value) }
                settings = value
                message = "Settings saved"
            }
        }

    fun savePreferredAudio(code: String?) =
        settings?.let { current -> saveSettings(current.copy(preferredAudio = code)) }

    fun setAutoplayNext(enabled: Boolean) =
        settings?.let { current -> saveSettings(current.copy(autoplayNext = enabled)) }

    fun setWifiOnly(enabled: Boolean) {
        repository.wifiOnly = enabled
        offline.wifiOnly(enabled)
    }

    fun checkProviders() =
        viewModelScope.launch {
            attempt {
                diagnostics = listOf("Checking providers…")
                diagnostics = repository.call { it.diagnostics() }
            }
        }

    fun login(token: String, chatId: String) =
        viewModelScope.launch {
            if (accountBusy) return@launch
            accountBusy = true
            try {
                attempt {
                    user = repository.call { it.telegramConnect(token, chatId) }
                    message = "Connected to your personal Telegram bot."
                }
            } finally {
                accountBusy = false
            }
            sync(automatic = true)
        }

    fun logout() =
        viewModelScope.launch {
            if (accountBusy) return@launch
            accountBusy = true
            try {
                attempt {
                    repository.call { it.telegramDisconnect() }
                    user = ""
                    message = "Disconnected. Local and Telegram libraries are unchanged."
                }
            } finally { accountBusy = false }
        }

    fun sync(automatic: Boolean = false) =
        viewModelScope.launch {
            if (accountBusy || user.isBlank() || settings?.privateMode != false || (automatic && !syncForeground)) return@launch
            accountBusy = true
            try {
                attempt {
                    repository.call { it.telegramSync() }
                    refreshLibrary()
                    val current = detail ?: return@attempt
                    val watched = repository.call { it.watched(current.anime).toSet() }
                    if (detail?.anime?.key() == current.anime.key()) detail = detail?.copy(watched = watched)
                    if (!automatic) message = "Library synchronized with your Telegram bot"
                }
            } finally { accountBusy = false }
        }

    fun download(anime: Anime, episode: Episode, language: String, height: Int) =
        viewModelScope.launch {
            if (preparingDownload) return@launch
            preparingDownload = true
            try {
                attempt {
                    val stream = repository.call { it.stream(anime, episode) }
                    val metadata = DownloadMetadata(anime, episode, stream.referer, language)
                    offline.add(offline.prepare(metadata, stream, height))
                    message = "Episode queued for download"
                }
            } finally {
                preparingDownload = false
            }
        }
}

/** Episodes of `anime` that are in the download index, in playback order. */
private fun List<SavedEpisode>.cachedEpisodes(anime: Anime): List<Episode> =
    asSequence()
        .filter { it.metadata.anime.key() == anime.key() }
        .map { it.metadata.episode }
        .distinctBy { it.id }
        .sortedBy { it.number.toDoubleOrNull() ?: Double.MAX_VALUE }
        .toList()
