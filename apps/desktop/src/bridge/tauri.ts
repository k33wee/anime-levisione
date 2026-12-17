/** Tauri IPC implementation: one `invoke` per Rust command, events via `listen`. */
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  Anime,
  AppInfo,
  AppSettings,
  Bridge,
  DownloadsView,
  LibrarySnapshot,
  OfflineEpisode,
  PlayArgs,
  Release,
  TitleDetails,
} from './types';

function error(reason: unknown): Error {
  return reason instanceof Error ? reason : new Error(String(reason));
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (reason) {
    throw error(reason);
  }
}

export function tauriBridge(): Bridge {
  return {
    info: () => call<AppInfo>('app_info'),
    openLibrary: () => call<AppInfo>('open_library'),
    search: (query) => call<Anime[]>('search', { query }),
    snapshot: () => call<LibrarySnapshot>('snapshot'),
    title: (anime) => call<TitleDetails>('title', { anime }),
    toggleWatchlist: (anime) => call<boolean>('toggle_watchlist', { anime }),
    markWatched: (anime, episode, watched) =>
      call<string[]>('mark_watched', { anime, episode, watched }),
    settings: () => call<AppSettings>('settings'),
    saveSettings: (settings) => call<AppSettings>('save_settings', { settings }),
    offline: () => call<OfflineEpisode[]>('offline'),
    removeOffline: (path) => call<void>('remove_offline', { path }),
    diagnostics: () => call<string[]>('diagnostics'),
    exportDiagnostics: () => call<string | null>('export_diagnostics'),
    telegramStatus: () => call<string | null>('telegram_status'),
    telegramConnect: (token, chatId) => call<string>('telegram_connect', { token, chatId }),
    telegramDisconnect: () => call<void>('telegram_disconnect'),
    telegramSync: () => call<void>('telegram_sync'),
    checkUpdate: () => call<Release | null>('check_update'),
    dismissUpdate: (version) => call<void>('dismiss_update', { version }),
    openUrl: (url) => call<void>('open_url', { url }),
    play: (args: PlayArgs) =>
      call<number>('play', {
        request: {
          anime: args.anime,
          episode: args.episode,
          sequence: args.sequence,
          local: args.local ?? null,
          restart: args.restart ?? false,
          chooseAudio: args.chooseAudio ?? false,
        },
      }),
    stopPlayback: () => call<void>('stop_playback'),
    answerAudio: (requestId, track) => call<void>('answer_audio', { requestId, track }),
    download: (args) =>
      call<void>('download', {
        anime: args.anime,
        episode: args.episode,
        sequence: args.sequence,
        chooseAudio: args.chooseAudio ?? false,
      }),
    cancelDownload: () => call<void>('cancel_download'),
    downloads: () => call<DownloadsView>('downloads'),
    onEvent: (name, handler) => {
      let unlisten: UnlistenFn | null = null;
      let disposed = false;
      listen(name, (event) => handler(event.payload))
        .then((stop) => {
          if (disposed) stop();
          else unlisten = stop;
        })
        .catch(() => undefined);
      return () => {
        disposed = true;
        unlisten?.();
      };
    },
  };
}

