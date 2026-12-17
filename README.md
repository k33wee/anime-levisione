<div align="center">

<img src="docs/branding/icon.svg" width="88" alt="anime-levisione logo">

# anime-levisione

[![CI](https://github.com/k33wee/anime-levisione/actions/workflows/ci.yml/badge.svg)](https://github.com/k33wee/anime-levisione/actions/workflows/ci.yml)
![Version](https://img.shields.io/badge/version-0.9.0-73e2a7)
[![GPL-3.0-only](https://img.shields.io/badge/license-GPL--3.0--only-73e2a7)](https://www.gnu.org/licenses/gpl-3.0.html)

English · [Italiano](README.it.md)

</div>

A keyboard-first anime browser for **desktop terminals**, a **desktop GUI** and **Android**, all on one Rust core.

Search AnimeWorld, AnimeUnity, and StreamingCommunity (Italian subtitles and dubs), track your watchlist and watch progress, download episodes for offline playback, and optionally sync across devices with your own Telegram bot.

<img src="docs/screenshots/library.png" alt="anime-levisione 2-pane TUI showing tabs, search bar, title metadata, and episode list" width="760">

*Screenshots use [synthetic sample titles](docs/screenshots/README.md), not provider artwork or footage.*

## Usage

**Desktop TUI** — download a binary for Linux, macOS, or Windows from the [latest release](https://github.com/k33wee/anime-levisione/releases/latest) (or install with Cargo: `cargo install --path crates/tui --locked`). Install **mpv** (recommended for automatic resume/watched tracking) or **VLC** for playback, and optionally `ffmpeg` for downloads.

```sh
anime-levisione              # open latest releases
anime-levisione "frieren"    # open directly on a search
anime-levisione --demo       # offline UI preview (no network or writes)
```

**Desktop GUI** — grab the installer from the [latest release](https://github.com/k33wee/anime-levisione/releases/latest): `…-desktop-x86_64-unknown-linux-gnu.AppImage` (or `.deb`/`.rpm`), `…-desktop-aarch64-apple-darwin.dmg` (Intel: `x86_64-apple-darwin`), `…-desktop-x86_64-pc-windows-msvc.exe` (or `.msi`). It plays through the same **mpv**/VLC as the TUI and shares `library.json`, `config.toml` and the Telegram account with it, so run one of the two at a time.

**Android** — download `anime-levisione-<version>-android.apk` from the [latest release](https://github.com/k33wee/anime-levisione/releases/latest) and install it on Android 8.0+. No external player or `ffmpeg` needed.

## Guides

<details>
<summary>Desktop GUI (Tauri)</summary>

A native window (Tauri v2, React) over the same core as the TUI and the APK: Home rails and hero, search with provider/audio filters and recent searches, title pages with watched markers, My List and continue-watching, ffmpeg downloads with a queue, and every setting (private mode, preferred audio, autoplay next, mirrors, Telegram sync, diagnostics export, update check).

- **Player:** episodes open in **mpv** (recommended: resume, watched tracking, autoplay-next) or **VLC** from Settings → Player executable. When a stream offers several languages the GUI asks before playing; the choice becomes your preferred audio. VLC takes several seconds to start StreamingCommunity streams because it probes every subtitle track, so the app hands VLC a copy of the playlist without the optional subtitles (about half the time; mpv keeps them all). Settings offers a one-click switch when mpv is installed but another player is selected.
- **Covers:** saved titles keep the cover they were added with. Missing covers and covers on hosts a provider no longer uses are refreshed from the provider in the background, whenever a title shows up in results, and when you open it.
- **Downloads:** the download icon beside an episode queues an `ffmpeg` job; the Downloads screen shows progress, speed and the queue (one download runs at a time). Downloaded episodes are listed there and play without network.
- **Shortcuts:** `1`–`5` switch Home · Search · My List · Downloads · Settings, `/` focuses the search field, `Esc` closes a title or dialog.
- **Flags:** `anime-levisione-desktop --data-dir DIR` opens another library; `--demo` previews the UI with the offline sample catalogue (no providers, no writes). The same catalogue powers `bun run dev` inside a plain browser.

Build and development: [apps/desktop/README.md](apps/desktop/README.md).

</details>

<details>
<summary>TUI controls and features</summary>

The TUI uses a 2-pane layout: **Titles** on the left (`Discover/Search`, `Continue`, `Watchlist`, `Offline`) and **Details + Episodes** on the right, with a 1-line search/filter bar at the top and a status bar at the bottom. Narrow terminals automatically focus the active pane.

| Key | Action |
| --- | --- |
| `/` | Search (`↑` / `↓` cycles recent searches) |
| `1`–`4`, `[` / `]` | Switch tabs: Discover · Continue · Watchlist · Offline |
| `h` / `l`, `Tab` | Switch focus between Titles ↔ Episodes |
| `j` / `k`, arrows | Move selection (`g` / `G` jump to first / last) |
| `Enter` | Open episodes (in Continue: resume directly) / play |
| `A`, `s`, `n`, `N` | Pick audio / restart / next / previous episode |
| `w`, `m`, `d` | Toggle watchlist / mark watched / download (queues if busy) |
| `i`, `f`, `p`, `a` | Full synopsis / filter episodes / provider filter / sub-dub filter |
| `P` | Toggle and save private mode |
| `Ctrl+x`, `Ctrl+d` | Stop playback / cancel active download and queue |
| `,`, `!`, `?`, `q` | Interactive Settings / diagnostics & notices / help / quit |

- **Preferred audio:** Set `preferred_audio` in `,` Settings (`ita`, `jpn`, `eng`, or `Ask every time`) to auto-select your preferred language; press `A` on any episode to override and open the picker.
- **Mouse:** Click to select tabs, titles and episodes, wheel to scroll (on by default; hold Shift to select terminal text). Disable with `--no-mouse` or `,` Settings.

</details>

<details>
<summary>More screenshots</summary>

| TUI audio picker | Android home |
| --- | --- |
| <img src="docs/screenshots/audio-picker.png" alt="TUI audio language picker" width="460" loading="lazy"> | <img src="docs/screenshots/android-home.png" alt="Android home screen" width="210" loading="lazy"> |

| Android details | Android audio picker |
| --- | --- |
| <img src="docs/screenshots/android-detail.png" alt="Android title details and episodes" width="210" loading="lazy"> | <img src="docs/screenshots/android-player-audio.png" alt="Android player audio selection" width="210" loading="lazy"> |

<img src="docs/screenshots/android-fullscreen.png" alt="Android landscape fullscreen player" width="640" loading="lazy">

</details>

<details>
<summary>Downloads and offline playback</summary>

Press `d` on an episode in the TUI to download it via `ffmpeg`. Pressing `d` on more episodes adds them to a download queue.

- **Audio track:** Uses your `preferred_audio` setting or prompts when multiple languages are available; `Esc` cancels.
- **Destination:** Saved under `download_dir` (default: your system Videos folder, shown in `,` Settings) as `Title [provider-id]/Episode N.mkv`.
- **Progress & cancel:** The status bar shows size, estimated total, percentage, speed, and queue count. Press `Ctrl+d` to abort `ffmpeg`, remove partial files, and clear the queue.
- **Offline tab (`4`):** Lists downloaded episodes with their local manifests so they play without network access.

On **Android**, downloads are managed inside the app (Wi-Fi only by default) with pause, resume, remove, and offline playback even after source links expire.

</details>

<details>
<summary>Personal Telegram sync (token-only)</summary>

Sync your watchlist, watched episodes, and resume points across **TUI ↔ TUI**, **TUI ↔ Android**, and **Android ↔ Android** using your own dedicated Telegram bot — no app account or project server required.

1. Open **@BotFather** in Telegram, run `/newbot`, and copy the bot token.
2. Open your new bot's private chat and send `/start`.
3. Connect from `,` Settings in the TUI (or **Settings → Personal Telegram sync** on Android), or via CLI:

```sh
anime-levisione login     # paste your @BotFather token into the hidden prompt
anime-levisione sync      # manual two-way sync
anime-levisione logout    # disconnect locally (keeps local & remote data)
```

4. On any other device, paste the **same `@BotFather` token** (send `/start` to your bot first if more than 24 hours have passed, or supply your numeric Chat ID).

Lists and progress are stored in a pinned gzipped JSON document (`anime-levisione-v2.json.gz`) in your bot chat. See [docs/telegram-sync.md](docs/telegram-sync.md) for full details, privacy trade-offs, and v1 migration notes.

</details>

<details>
<summary>Settings, provider mirrors, and CLI options</summary>

Press `,` in the TUI to toggle **Player** (`mpv` / `vlc`), **Preferred audio**, **Private mode**, **Mouse capture**, and **Telegram sync** — changes persist automatically to `config.toml`.

Useful CLI flags and subcommands:

```sh
anime-levisione --player mpv     # override player executable
anime-levisione --no-mouse       # disable mouse capture, use terminal text selection
anime-levisione --private        # disable sync and automatic history writes
anime-levisione --data-dir DIR   # use a separate config & library directory
anime-levisione search "title" --json
anime-levisione doctor           # check player, ffmpeg, and provider health
```

Providers rotate domains frequently. The shared Rust core probes your configured URL, cached live domains (`domains.json`), custom mirrors, and the shared domain list (downloaded from the project repository, kept in cache and refreshed at least every twelve hours), and automatically relocates if a domain fails mid-run. To work around ISP blocks, add custom mirrors in `config.toml` (e.g. `streamingcommunity_domains = ["https://mirror.example"]`) or **Settings → Provider mirrors** on Android. As a last resort the app fetches the shared [`domains.json`](https://github.com/k33wee/anime-levisione/blob/main/domains.json) (refreshed daily by a scheduled job), validates it like any other candidate and caches it; set `domain_list_url` in `config.toml` to another list, or to an empty string to disable it.

</details>

<details>
<summary>Android APK installation and troubleshooting</summary>

Download `anime-levisione-<version>-android.apk` from [Releases](https://github.com/k33wee/anime-levisione/releases/latest) (verify with `SHA256SUMS`) and open it on your device, or install via ADB:

```sh
adb install anime-levisione-<version>-android.apk
```

- **"App not installed" over an existing copy:** Release and debug APKs use different signing keys. Uninstall the old copy first (sync to Telegram beforehand if you want to keep your library).
- **"Not compatible" / parse error:** Requires Android 8.0 (API 26) or newer. All four ABIs (`arm64-v8a`, `armeabi-v7a`, `x86_64`, `x86`) are bundled.
- **"Downgrade" error:** Use `adb install -d` or uninstall first.
- **Play Protect prompt:** Choose *More details → Install anyway* for sideloaded releases.

See [android/README.md](android/README.md) for Android build instructions, storage layout, and tests.

</details>

<details>
<summary>Diagnostic logs</summary>

All clients keep local rotating JSONL diagnostics (2 files × 256 KiB). Nothing is sent automatically. Logs record versions, timestamps, provider names, HTTP status codes, structural error kinds, and sanitized crash file/line locations — never titles, search queries, URLs, paths, or Telegram tokens.

- **TUI:** Run `anime-levisione logs > diagnostics.jsonl` (works even if `library.json` is locked or corrupt; `--demo` writes nothing). Press `!` in the TUI to view live provider status and recent notices.
- **Desktop GUI:** **Settings → Providers & support → Export logs** saves a snapshot where you choose (`--demo` writes nothing).
- **Android:** Go to **Settings → Providers & support → Export diagnostic logs**.

</details>

<details>
<summary>Build from source and development</summary>

Requires **Rust 1.88+**; the desktop GUI also needs [bun](https://bun.sh) (Linux: `libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf`).

```sh
git clone https://github.com/k33wee/anime-levisione
cd anime-levisione
cargo install --path crates/tui --locked
```

Development targets:

```sh
make help          # list targets
make ci            # fmt, clippy, tests, and commitlint
make desktop       # desktop GUI with hot reload (ARGS=--demo for the offline preview)
make desktop-build # desktop installers into target/release/bundle
make bindings      # regenerate Kotlin UniFFI bindings after core API changes
make hooks         # install git commit-msg and pre-push hooks
make act           # replay CI locally with Docker
```

| Path | Contents |
| --- | --- |
| `crates/core` | Providers, domain discovery, library store, player engine (mpv/VLC, ffmpeg), the platform-agnostic `service` and Telegram sync |
| `crates/tui` | Terminal user interface and CLI |
| `crates/bindgen` | Kotlin UniFFI bindings generator |
| `apps/desktop` | Tauri v2 desktop GUI: Rust commands/events over the core, React frontend |
| `android` | Jetpack Compose + Media3 Android app (UI and player glue over the core's UniFFI facade) |
| `docs/branding` | [Editable icon and branding generator](docs/branding/README.md) |

Commits follow [Conventional Commits](https://www.conventionalcommits.org).

</details>

## License

GPL-3.0-only. No media content is bundled. This project is not affiliated with its providers, Telegram, or Rai/Melevisione. Use upstream services in accordance with applicable rights and terms.
