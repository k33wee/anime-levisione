# Desktop app (Tauri v2)

A native desktop window for Linux, macOS and Windows over the same Rust core
as the TUI and the Android app. Rust owns the library, Telegram sync, the
mpv/VLC player and ffmpeg downloads; the TypeScript frontend (React + Vite)
renders state and forwards clicks through typed commands.

```
apps/desktop
├── src/                 React frontend
│   ├── bridge/          types.ts (wire types), tauri.ts (IPC), demo.ts (browser preview)
│   ├── store.ts         UI state + actions (no React inside)
│   ├── screens/         Home, Search, Library, Detail, Downloads, Settings
│   └── components/      NowPlaying bar, dialogs, icons
└── src-tauri/           Rust crate `anime-levisione-desktop` (workspace member)
    ├── src/lib.rs       CLI flags (--data-dir, --demo), Tauri setup
    ├── src/commands.rs  one thin command per core operation
    └── src/player.rs    player/download jobs, audio prompts, autoplay-next
```

## Data flow

- The frontend calls commands (`search`, `title`, `play`, `save_settings`, …) with
  `invoke`; every error arrives as a redacted string.
- Startup resolves a bare `mpv`/`vlc` to the installed binary (no shell PATH
  outside a terminal) and runs `App::heal_artwork` in the background: saved
  titles whose cover is missing or on a retired host are refreshed from the
  provider, then `library-changed` tells the UI. `AppInfo.mpv_path` lets
  Settings offer mpv when another player is configured.
- With VLC, the core serves a trimmed copy of an HLS master from loopback
  (`playback::hls`): VLC probes every rendition before starting, and
  StreamingCommunity masters list up to 15 subtitles.
- Rust pushes events: `playback-session` (episode handed to the player, also for
  autoplay-next), `playback-event` (core `PlaybackEvent`: progress, download
  progress, notices…), `audio-prompt` (answer with `answer_audio`), `downloads`,
  `library-changed`, `offline-changed`.
- The GUI shares `library.json`, `config.toml`, the Telegram account and the
  diagnostic logs with the TUI (`--data-dir` selects another directory). The
  library lock means only one of the two can be open at a time; the GUI shows
  why and offers **Try again**.

## Build

Prerequisites: Rust 1.88+, [bun](https://bun.sh), and on Linux
`libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf`. Playback needs
mpv (recommended) or VLC; downloads need ffmpeg.

```sh
bun install                 # in this directory
bun run tauri dev           # hot reload; add `-- --demo` for the offline preview
bun run tauri build -- --locked   # installers in ../../target/release/bundle
```

`tauri build` produces an AppImage, `.deb` and `.rpm` on Linux, a `.dmg` on
macOS and an NSIS `.exe` plus `.msi` on Windows; release workflows rename them
through `tools/release.py collect-desktop`. The version comes from
`package.json` (`tauri.conf.json` reads it), and `tools/release.py check`
verifies it against the tag.

## Demo and browser preview

- `bun run dev` in a plain browser (no Tauri) runs the demo bridge: the fixture
  catalogue from `docs/screenshots/fixtures`, a simulated player and downloads.
  The Vite dev server serves `/icon.svg` and `/demo/*` from the repository; the
  production bundle only embeds the icon.
- `tauri dev -- --demo` (or `make desktop ARGS=--demo`) shows the same preview
  in the real window without opening the library.

## Tests

```sh
cargo test -p anime-levisione-desktop --all-targets   # CLI flags, job queue, prompts
bun run typecheck && bun run build                     # frontend
```

The desktop crate is excluded from `--all-features` runs (that flag would enable
Tauri's own optional features); CI lints and tests it separately.
