# Android app

A streaming-first Compose UI over the same Rust core as the TUI and the desktop
GUI. Dark, artwork-led Home rails, a hero feature, searchable poster grids, and a
full-screen Media3 player. The Kotlin layer is UI and Media3 glue only: library,
settings, sync, the 90% watched rule, stream/HLS classification and download
metadata all live in `crates/core` behind the UniFFI facade (`AnimeLib`).

<img src="../docs/screenshots/android-home.png" alt="Android Home: featured title, poster rail and bottom navigation" width="300" />

Screenshots show an offline fictional catalogue with original artwork and a
synthetic test clip, not provider imagery. [Sources and regeneration](../docs/screenshots/README.md).

## What works

| TUI feature | Android equivalent |
| --- | --- |
| Three-provider search and latest releases | Home rails and Search, provider and catalogue-audio filters |
| Watchlist | My List, persisted in the shared `library.json` format |
| Resume and watched episodes | Continue watching, per-episode resume, watched/unwatched controls, history |
| Pre-play audio picker | Playback waits for an explicit choice when multiple audio tracks exist; change tracks in-player too |
| Next/restart episode | Player controls, optional autoplay-next, automatic 90% watched threshold |
| Offline downloads | Native Media3 progressive/HLS downloads, quality/audio preference, pause/resume/cancel/remove, offline-only cached playback |
| Provider-native details | Synopsis, genres, score and artwork from the selected provider only |
| Personal Telegram sync | Dedicated per-user bot, encrypted library, secret connection-key pairing, bidirectional/offline merge |
| Private mode | No automatic search/progress persistence or Telegram sync; explicit library edits still work |
| Provider healing/config/doctor | Persistent domain cache, HTTPS mirror settings and connectivity diagnostics |

Desktop executable selection (`mpv`/VLC), subprocess arguments and `ffprobe` are
replaced by Media3's native player/track discovery. What Kotlin keeps: Compose
screens and the `CatalogViewModel` (search debounce, lifecycle sync loop),
`OfflineLibrary` (Media3 `DownloadManager`/`DownloadHelper`), `PlaybackScreen`
(ExoPlayer) and `DiagnosticLogs` (Android exception mapping, share intent).
`AnimeLib.healArtwork()` runs once after opening the library so saved titles
recover covers that are missing or on a retired CDN host. Downloads live in app-private
storage, not the desktop download directory; they do not require ffmpeg. Separate
subtitles can be selected in the player; subtitles burned into a video cannot be
turned off. Streams/available languages depend on the upstream provider.

## Diagnostic logs

In **Settings → Providers & support → Export diagnostic logs**, confirm and
choose a recipient app. Both Rust network diagnostics and Media3 buffering/load
errors are included in the same bounded JSONL snapshot. No ADB is needed.
Logs stay in app-private storage (four × 256 KiB); only explicitly exported cache
snapshots are exposed via a non-exported FileProvider with temporary read grants.
No credentials, URLs, media metadata, viewing history/positions or raw exception
messages are recorded. See [diagnostic logs](../README.md#diagnostic-logs).

## Build

Prerequisites: Rust 1.88+, JDK 17+, Android SDK command-line tools or Android Studio,
SDK platform 35 and NDK 27.2.12479018. The committed Gradle wrapper needs no system
Gradle installation.

```sh
sdkmanager "platforms;android-35" "ndk;27.2.12479018"
export ANDROID_HOME="$HOME/Android/Sdk"  # adjust for your machine
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/27.2.12479018"

# From the repository root:
make bindings                    # after changing the Rust FFI API
./android/build-rust-android.sh   # installs cargo-ndk/targets if missing
./android/gradlew -p android :app:assembleDebug :app:bundleDebug
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
adb shell am start -n dev.keewee.animelevisione/.MainActivity
```

For several attached devices, use `adb -s SERIAL …`. A running emulator works too;
list available definitions with `"$ANDROID_HOME/emulator/emulator" -list-avds`.

The APK is `app/build/outputs/apk/debug/app-debug.apk`, and the AAB is
`app/build/outputs/bundle/debug/app-debug.aab` (relative to `android/`). Gradle
rejects missing Rust ABI libraries; rebuild the native core after changing Rust
sources.

### Release signing

Tag pushes build a **signed** release APK/AAB and TUI binaries, published to
GitHub Releases by `.github/workflows/release.yml`. The signing key never enters
the repository: CI restores it from the `ANDROID_KEYSTORE_BASE64`,
`ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS` and `ANDROID_KEY_PASSWORD`
secrets, and the APK certificate must match the `ANDROID_SIGNING_CERT_SHA256`
repository variable before anything is published.

To sign locally, export the same variables and run
`./android/gradlew -p android :app:assembleRelease -PrequireReleaseSigning=true`.

## Test

With a device/emulator connected (CI covers API 26 and 35):

```sh
./android/gradlew -p android :app:lintDebug :app:connectedDebugAndroidTest
# Opt-in live providers, including real StreamingCommunity English-audio playback:
./android/gradlew -p android :app:connectedDebugAndroidTest -PliveProviders=true
```

The default tests exercise navigation/activity recreation, real UniFFI/JNA calls,
pre-play language selection with a synthetic bilingual clip, extensionless HLS MIME
inference, and progressive/HLS downloads that still play after their source files
are deleted. They do not depend on provider availability (Home may request the
latest catalogue in the background). The live tests need internet and can fail
when a provider/CDN is unavailable. Use a test device/emulator: tests create their
own small fixture downloads and watchlist record. `connectedDebugAndroidTest`
runs on attached devices; disconnect personal phones or filter with
`ANDROID_SERIAL=emulator-5554` when testing locally.

## Account, privacy and storage

- Settings → Personal Telegram sync: create a dedicated bot with @BotFather,
  send `/start` to it, and paste its token. Other devices use the secret `alib1.…`
  connection key. No app account, shared bot, or project server is involved.
  [Setup, recovery, encryption and race limitations](../docs/telegram-sync.md).
- Local edits are saved first; a network failure never undoes them. Sync runs
  while the app is open. Use **Sync library** to retry manually. Explicit
  watched/unwatched changes are synchronized, as are per-episode resume points.
- Private viewing disables new automatic history/search writes and Telegram
  sync. It does not erase existing history or explicit My List/watched edits.
- Library, bot credentials, download database, and offline media are app-private.
  Cloud backup/device transfer are disabled to avoid copying credentials/media.
  Uninstalling the app removes them. Removing a download asks for confirmation and
  never removes progress, installed apps, or personal photos/files.
- Downloads require Wi-Fi by default. Android's notification permission enables
  foreground-download notifications. If a signed URL expires, use Retry to resolve
  a fresh one; completed downloads are played strictly from cache without network
  fallback. Quality/language preferences use the best available source rendition.
- ExoPlayer sends the provider's referer on manifests **and segments**. Extensionless
  VixCloud `/playlist/` URLs are explicitly identified as HLS, rather than MP4.
- JNA uses its Android **AAR**, not the desktop JAR. Rustls' companion Kotlin AAR
  version is read from `Cargo.lock`; `AnimeApplication` initializes its JVM context
  before HTTPS. Certificate validation remains enabled.

## Branding

The launcher and in-app header use the original TV/anime mark from
[`docs/branding/icon.svg`](../docs/branding/icon.svg). The full display name is
`anime-levisione`. Adaptive launcher masks are supported from Android 8, with a
monochrome variant for Android 13+ themed icons. See the
[branding source and generator](../docs/branding/README.md) when editing the art.

## Layout

- `crates/core/src/api.rs` — blocking mobile API over providers, atomic Store and personal Telegram sync
- `crates/core/uniffi.toml` — Android-specific Kotlin generation
- `app/src/main/java/uniffi/` — committed generated bindings; `make bindings` regenerates them
- `AppRepository.kt` / `CatalogViewModel.kt` — application-scoped core, cancellation/state/persistence
- `BrowseScreen.kt` / `Theme.kt` — Home, Search, Library, Details, Downloads, Settings
- `PlaybackScreen.kt` — lifecycle-aware Media3 player, audio/subtitle/quality controls
- `OfflineLibrary.kt` — native download manager/service, private non-evicting offline cache

Not a Google Play distribution; side-load the APK. Provider access and media
availability remain subject to upstream services and applicable rights.
