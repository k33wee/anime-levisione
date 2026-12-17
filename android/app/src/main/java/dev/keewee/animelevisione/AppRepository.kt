package dev.keewee.animelevisione

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.media3.common.MediaItem
import androidx.media3.common.MimeTypes
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import uniffi.anime_levisione_core.Anime
import uniffi.anime_levisione_core.AnimeLib
import uniffi.anime_levisione_core.Episode
import uniffi.anime_levisione_core.ProviderId
import uniffi.anime_levisione_core.StreamInfo
import uniffi.anime_levisione_core.episodeKey

// One core/library lock per application, not per Activity or recomposition.
class AppRepository(private val context: Context) {
    private val initialization = Mutex()
    private var library: AnimeLib? = null

    /** Device-only switch. Everything shareable lives in the core's config.toml. */
    val preferences = context.getSharedPreferences("preferences", Context.MODE_PRIVATE)
    var wifiOnly: Boolean
        get() = preferences.getBoolean("wifi", true)
        set(value) = preferences.edit().putBoolean("wifi", value).apply()

    suspend fun <T> call(block: (AnimeLib) -> T): T =
        withContext(Dispatchers.IO) {
            val core =
                initialization.withLock {
                    library
                        ?: AnimeLib.withLibrary(context.filesDir.resolve("library").absolutePath)
                            .also { library = it }
                }
            block(core)
        }

    /** Audio, autoplay and dismissed-update preferences moved into the shared core config. */
    suspend fun migratePreferences() =
        call { core ->
            val moved = listOf("audio", "autoNext", "deferredUpdate")
            if (moved.none(preferences::contains)) return@call
            val settings = core.settings()
            core.saveSettings(
                settings.copy(
                    // The core normalizes two-letter codes ("it") to its three-letter ones.
                    preferredAudio =
                        preferences.getString("audio", null) ?: settings.preferredAudio,
                    autoplayNext =
                        if (preferences.contains("autoNext"))
                            preferences.getBoolean("autoNext", false)
                        else settings.autoplayNext,
                )
            )
            preferences.getString("deferredUpdate", null)?.let { core.dismissUpdate(it) }
            preferences.edit().apply {
                moved.forEach { remove(it) }
            }.apply()
        }
}

/** Version name of the installed APK (`versionName` in the Gradle build). */
fun Context.installedVersion(): String =
    runCatching { packageManager.getPackageInfo(packageName, 0).versionName.orEmpty() }
        .getOrDefault("")

/** Opens a link in the default browser; a device without one just ignores it. */
fun openInBrowser(context: Context, url: String) {
    val intent = Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    runCatching { context.startActivity(intent) }
}

/** The core flags extensionless `/playlist/` URLs that Media3 would treat as files. */
fun StreamInfo.mediaItem(): MediaItem {
    val mime = if (hls) MimeTypes.APPLICATION_M3U8 else null
    return MediaItem.Builder().setUri(url).setMimeType(mime).build()
}

fun Anime.key() = "${provider.name}:$id"

/** Media3 download id; the same key the core writes into download metadata. */
fun Episode.key(anime: Anime) = episodeKey(anime, this)

fun ProviderId.label() =
    when (this) {
        ProviderId.ANIME_WORLD -> "AnimeWorld"
        ProviderId.ANIME_UNITY -> "AnimeUnity"
        ProviderId.STREAMING_COMMUNITY -> "StreamingCommunity"
    }

fun Anime.audioLabel() =
    if (provider == ProviderId.STREAMING_COMMUNITY) "MULTI AUDIO"
    else if (dub) "ITA DUB" else "SUB ITA"
