# Personal Telegram library sync

No application account, shared bot, backend, or project server is needed. Each
user supplies a **dedicated Telegram bot**. APK and TUI use the same Rust sync
implementation and can synchronize at different times. Telegram is the remote
storage provider: this is not a decentralized or self-hosted network.

## Connecting devices (token-only)

Every device uses the **same `@BotFather` bot token** — there is no separate
connection key to transfer between devices.

1. Open the official **@BotFather** in Telegram, send `/newbot`, and follow its
   instructions. Do not reuse a bot serving other people or another application.
2. Open your new bot's private chat and send `/start` yourself.
3. Connect any device:
   - **Android:** Settings → Personal Telegram sync → Connect Telegram bot.
   - **TUI:** press `,` (Settings) → Telegram sync, or run `anime-levisione login`.
4. Paste the `@BotFather` token into the app (**not into the bot chat**). Leave
   Chat ID blank to auto-detect your private chat from recent updates.
   - If more than 24 hours have passed since your last message to the bot, send
     `/start` (or any message) to the bot before connecting a new device, or
     enter your numeric private Chat ID explicitly.
5. Complete a sync. The bot posts and pins `anime-levisione-v2.json.gz` in your
   private chat. Keep that document pinned without other pinned messages in this
   dedicated chat.

On any additional device (TUI or APK), paste the **same `@BotFather` token**
(already accessible from your `@BotFather` chat in Telegram). The existing
pinned document is verified and merged with local lists and progress.

CLI commands:

```sh
anime-levisione login    # connect with bot token via hidden prompt or stdin
anime-levisione sync     # manual pull + merge + upload
anime-levisione logout   # disconnect only; neither local nor remote data is deleted
```

`login` reads the token from a hidden terminal prompt or stdin, never command
arguments. Bidirectional CLI sync holds the library lock: close the running TUI
or trigger Sync from Settings (`,`) instead of opening a second writer.

## Offline use, conflicts and limitations

- All library edits are saved locally first. Network errors never undo them.
- While running, clients sync on connection/startup, after explicit edits, and
  approximately every minute. Desktop playback uploads are debounced. Android
  does not install an always-on sync service; reopen the app to synchronize.
- Watchlist membership, watched/unwatched flags, and per-episode resume points are
  shared. Downloads, local paths, player/device preferences and search history are
  **not** shared. Automatic progress updates do not clear explicit watched markers.
- Replicas retain per-entry monotonic timestamps and deletion tombstones, merging
  deterministically by provider + ID (never by display title). Explicit unwatched
  markers and watchlist removals propagate cleanly across devices.
- Telegram does **not** provide transactions or compare-and-swap. Avoid editing
  the exact same title simultaneously on two online devices.
- The snapshot limit is **4 MiB** (gzip-compressed JSON).
- Do not delete or unpin `anime-levisione-v2.json.gz`. An unrelated pinned
  message is never overwritten. If an older v1 encrypted `anime-levisione-v1.alib`
  document is pinned, unpin it in Telegram before connecting v2 token-only sync.

## Privacy and storage

- Snapshots are stored as gzipped JSON in your private bot chat. Telegram holds
  the bot token and can observe the chat and document contents; this design
  trades end-to-end encryption against Telegram for zero-friction token-only
  multi-device setup.
- Credentials live in `sync-account.json`, separate from `library.json`; on Unix
  `sync-account.json` is created with mode `0600`. `library.json` stores only a
  non-secret SHA-256 hash of `bot_id:chat_id` as the checkpoint identity, never
  the bot token secret.
- Bot tokens are stripped from HTTP error URLs before reaching the UI or logs.
- **Private mode** disables Telegram sync and automatic progress/search
  recording. Disconnect is local only; to remove the remote copy, delete the
  pinned document or bot chat in Telegram.

## Implementation and validation

- `crates/core/src/sync.rs`: Telegram Bot API client, gzipped JSON snapshot,
  timestamp + tombstone merge engine.
- `crates/core/src/sync/tests.rs`: local Bot API fixture covering token-only
  first/second device setup, offline merges, removals, in-flight edits, legacy
  pin handling, and token-redacted failures.
- `crates/core/src/api.rs`: the same engine exposed to Kotlin through UniFFI.
