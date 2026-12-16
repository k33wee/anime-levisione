<div align="center">

<img src="docs/branding/icon.svg" width="88" alt="anime-levisione logo">

# anime-levisione

[![CI](https://github.com/k33wee/anime-levisione/actions/workflows/ci.yml/badge.svg)](https://github.com/k33wee/anime-levisione/actions/workflows/ci.yml)
![Version](https://img.shields.io/badge/version-0.7.1-73e2a7)
[![GPL-3.0-only](https://img.shields.io/badge/license-GPL--3.0--only-73e2a7)](https://www.gnu.org/licenses/gpl-3.0.html)

English · [Italiano](README.it.md)

</div>

A keyboard-first anime browser for **desktop terminals** and **Android**.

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

**Android** — download `anime-levisione-<version>-android.apk` from the [latest release](https://github.com/k33wee/anime-levisione/releases/latest) and install it on Android 8.0+. No external player or `ffmpeg` needed.

## Guides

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

Providers rotate domains frequently. The shared Rust core probes your configured URL, cached live domains (`domains.json`), custom mirrors, and built-in domains, and automatically relocates if a domain fails mid-run. To work around ISP blocks, add custom mirrors in `config.toml` (e.g. `streamingcommunity_domains = ["https://mirror.example"]`) or **Settings → Provider mirrors** on Android.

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

Both clients keep local rotating JSONL diagnostics (2 files × 256 KiB). Nothing is sent automatically. Logs record versions, timestamps, provider names, HTTP status codes, structural error kinds, and sanitized crash file/line locations — never titles, search queries, URLs, paths, or Telegram tokens.

- **TUI:** Run `anime-levisione logs > diagnostics.jsonl` (works even if `library.json` is locked or corrupt; `--demo` writes nothing). Press `!` in the TUI to view live provider status and recent notices.
- **Android:** Go to **Settings → Providers & support → Export diagnostic logs**.

</details>

<details>
<summary>Build from source and development</summary>

Requires **Rust 1.88+**.

```sh
git clone https://github.com/k33wee/anime-levisione
cd anime-levisione
cargo install --path crates/tui --locked
```

Development targets:

```sh
make help        # list targets
make ci          # fmt, clippy, tests, and commitlint
make bindings    # regenerate Kotlin UniFFI bindings after core API changes
make hooks       # install git commit-msg and pre-push hooks
make act         # replay CI locally with Docker
```

| Path | Contents |
| --- | --- |
| `crates/core` | Providers, domain discovery, library store, diagnostics, and Telegram sync (UniFFI) |
| `crates/tui` | Terminal user interface and CLI |
| `crates/bindgen` | Kotlin UniFFI bindings generator |
| `android` | Jetpack Compose + Media3 Android app |
| `docs/branding` | [Editable icon and branding generator](docs/branding/README.md) |

Commits follow [Conventional Commits](https://www.conventionalcommits.org).

</details>

## License

GPL-3.0-only. No media content is bundled. This project is not affiliated with its providers, Telegram, or Rai/Melevisione. Use upstream services in accordance with applicable rights and terms.
