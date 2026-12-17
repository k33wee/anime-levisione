/** UI state and the actions that drive the bridge. No React inside: components subscribe. */
import { useSyncExternalStore } from 'react';
import type {
  Anime,
  AppInfo,
  AppSettings,
  AudioPrompt,
  Bridge,
  DownloadsView,
  Episode,
  LibrarySnapshot,
  OfflineEpisode,
  PlaybackEvent,
  PlaybackSession,
  Release,
} from './bridge/types';

export type Screen = 'home' | 'search' | 'library' | 'downloads' | 'settings';

export interface DetailState {
  anime: Anime;
  episodes: Episode[];
  watched: string[];
  next: Episode | null;
  loading: boolean;
  error: string | null;
}

export interface PlaybackState {
  requestId: number;
  anime: Anime;
  episode: Episode;
  sequence: Episode[];
  status: 'resolving' | 'playing' | 'ended';
  seconds: number;
  duration: number;
  completed: boolean;
  audio: string | null;
  error: string | null;
}

export interface State {
  info: AppInfo | null;
  screen: Screen;
  catalogue: Anime[];
  catalogueLoading: boolean;
  catalogueError: string | null;
  query: string;
  results: Anime[];
  searching: boolean;
  searchError: string | null;
  searchFocus: number;
  detail: DetailState | null;
  library: LibrarySnapshot | null;
  settings: AppSettings | null;
  user: string;
  accountBusy: boolean;
  message: { text: string; error: boolean } | null;
  update: Release | null;
  diagnostics: string[] | null;
  diagnosticsBusy: boolean;
  playback: PlaybackState | null;
  prompt: AudioPrompt | null;
  downloads: DownloadsView;
  offline: OfflineEpisode[];
}

const SEARCH_DEBOUNCE_MS = 350;
const SYNC_INTERVAL_MS = 60_000;
const MESSAGE_MS = 5000;

const EMPTY_DOWNLOADS: DownloadsView = { active: null, queued: [] };

const INITIAL: State = {
  info: null,
  screen: 'home',
  catalogue: [],
  catalogueLoading: true,
  catalogueError: null,
  query: '',
  results: [],
  searching: false,
  searchError: null,
  searchFocus: 0,
  detail: null,
  library: null,
  settings: null,
  user: '',
  accountBusy: false,
  message: null,
  update: null,
  diagnostics: null,
  diagnosticsBusy: false,
  playback: null,
  prompt: null,
  downloads: EMPTY_DOWNLOADS,
  offline: [],
};

type Listener = () => void;

function describe(reason: unknown): string {
  return reason instanceof Error ? reason.message : String(reason);
}

export class Store {
  readonly bridge: Bridge;
  private state: State = INITIAL;
  private listeners = new Set<Listener>();
  private unlisten: (() => void)[] = [];
  private searchTimer: ReturnType<typeof setTimeout> | null = null;
  private searchGeneration = 0;
  private detailGeneration = 0;
  private messageTimer: ReturnType<typeof setTimeout> | null = null;
  private syncTimer: ReturnType<typeof setInterval> | null = null;

  constructor(bridge: Bridge) {
    this.bridge = bridge;
  }

  get = (): State => this.state;
  subscribe = (listener: Listener): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };
  private set(patch: Partial<State>) {
    this.state = { ...this.state, ...patch };
    this.listeners.forEach((listener) => listener());
  }

  /** Load everything the first screens need and wire backend events. */
  async start() {
    let info: AppInfo;
    try {
      info = await this.bridge.info();
    } catch (reason) {
      info = { version: '', demo: false, data_dir: null, startup_error: describe(reason), mpv_path: null };
    }
    this.set({ info, catalogueLoading: false });
    this.subscribeEvents();
    if (!info.startup_error) {
      await this.loadEverything();
      void this.checkUpdate();
    }
    this.syncTimer = setInterval(() => void this.sync(true), SYNC_INTERVAL_MS);
    document.addEventListener('visibilitychange', this.onVisible);
  }

  private onVisible = () => {
    if (document.visibilityState === 'visible') void this.sync(true);
  };

  private subscribeEvents() {
    this.unlisten.push(
      this.bridge.onEvent('playback-session', (payload) => this.onSession(payload as PlaybackSession)),
      this.bridge.onEvent('playback-event', (payload) => this.onPlaybackEvent(payload as PlaybackEvent)),
      this.bridge.onEvent('audio-prompt', (payload) => this.set({ prompt: payload as AudioPrompt })),
      this.bridge.onEvent('downloads', (payload) => this.set({ downloads: payload as DownloadsView })),
      this.bridge.onEvent('library-changed', () => void this.refreshLibrary()),
      this.bridge.onEvent('offline-changed', () => void this.refreshOffline()),
    );
  }

  private async loadEverything() {
    await Promise.all([
      this.refreshSettings(),
      this.refreshAccount(),
      this.refreshLibrary(),
      this.loadCatalogue(),
      this.refreshOffline(),
    ]);
    this.bridge
      .downloads()
      .then((downloads) => this.set({ downloads }))
      .catch(() => undefined);
  }

  /** Retry after the library lock was held at startup. */
  async retryOpen() {
    try {
      const info = await this.bridge.openLibrary();
      this.set({ info });
      await this.loadEverything();
    } catch (reason) {
      this.set({ info: { ...(this.state.info as AppInfo), startup_error: describe(reason) } });
    }
  }

  // ---- navigation -------------------------------------------------------------------

  /** Show a top-level screen; an open title detail closes, an active search is kept only for Search. */
  setScreen(screen: Screen) {
    ++this.detailGeneration;
    this.set({
      screen,
      detail: null,
      ...(screen === 'search' ? { searchFocus: this.state.searchFocus + 1 } : { query: '', results: [], searching: false, searchError: null }),
    });
  }

  focusSearch() {
    this.set({ screen: 'search', searchFocus: this.state.searchFocus + 1 });
  }

  setQuery(value: string, immediate = false) {
    this.set({ query: value });
    const generation = ++this.searchGeneration;
    if (this.searchTimer) clearTimeout(this.searchTimer);
    if (value.trim() === '') {
      this.set({ results: [], searching: false, searchError: null });
      return;
    }
    this.set({ screen: 'search', searching: true, searchError: null });
    const run = async () => {
      try {
        const results = await this.bridge.search(value);
        if (generation !== this.searchGeneration) return;
        this.set({ results });
        await this.refreshLibrary();
      } catch (reason) {
        if (generation === this.searchGeneration) this.set({ searchError: describe(reason) });
      } finally {
        if (generation === this.searchGeneration) this.set({ searching: false });
      }
    };
    if (immediate) void run();
    else this.searchTimer = setTimeout(run, SEARCH_DEBOUNCE_MS);
  }

  // ---- catalogue and details ----------------------------------------------------------

  async loadCatalogue() {
    this.set({ catalogueLoading: true, catalogueError: null });
    try {
      const catalogue = await this.bridge.search('');
      this.set({ catalogue, catalogueLoading: false });
    } catch (reason) {
      this.set({ catalogueError: describe(reason), catalogueLoading: false });
    }
  }

  async open(anime: Anime) {
    const generation = ++this.detailGeneration;
    this.set({ detail: { anime, episodes: [], watched: [], next: null, loading: true, error: null } });
    try {
      const title = await this.bridge.title(anime);
      if (generation !== this.detailGeneration) return;
      this.set({
        detail: {
          anime: title.anime,
          episodes: title.episodes,
          watched: title.watched,
          next: title.next,
          loading: false,
          error: null,
        },
      });
    } catch (reason) {
      if (!sameAnime(this.state.detail?.anime, anime)) return;
      this.set({ detail: { ...(this.state.detail as DetailState), loading: false, error: describe(reason) } });
    }
  }

  closeDetail() {
    ++this.detailGeneration;
    this.set({ detail: null });
  }

  async toggleWatchlist(anime: Anime) {
    try {
      const added = await this.bridge.toggleWatchlist(anime);
      this.notify(added ? 'Added to My List' : 'Removed from My List');
      await this.refreshLibrary();
      void this.sync(true);
    } catch (reason) {
      this.notify(describe(reason), true);
    }
  }

  async markWatched(anime: Anime, episode: Episode, watched: boolean) {
    try {
      const watchedNumbers = await this.bridge.markWatched(anime, episode, watched);
      await this.refreshLibrary();
      const detail = this.state.detail;
      if (detail && sameAnime(detail.anime, anime)) {
        this.set({
          detail: {
            ...detail,
            watched: watchedNumbers,
            next: detail.episodes.find((item) => !watchedNumbers.includes(item.number)) ?? detail.episodes[0] ?? null,
          },
        });
      }
      void this.sync(true);
    } catch (reason) {
      this.notify(describe(reason), true);
    }
  }

  // ---- playback ------------------------------------------------------------------------

  async play(anime: Anime, episode: Episode, options: { restart?: boolean; chooseAudio?: boolean; local?: string | null; sequence?: Episode[] } = {}) {
    const sequence = options.sequence?.length ? options.sequence : this.sequenceFor(anime);
    // A stale prompt belongs to the playback being replaced; a new one may arrive while the backend starts.
    this.set({ prompt: null });
    const requestId = await this.bridge
      .play({ anime, episode, sequence, local: options.local ?? null, restart: options.restart ?? false, chooseAudio: options.chooseAudio ?? false })
      .catch((reason: unknown) => {
        this.notify(describe(reason), true);
        return null;
      });
    if (requestId === null) return;
    if (this.state.playback?.requestId !== requestId && this.state.prompt === null) {
      this.set({
        playback: {
          requestId,
          anime,
          episode,
          sequence,
          status: 'resolving',
          seconds: 0,
          duration: 0,
          completed: false,
          audio: null,
          error: null,
        },
      });
    }
  }

  /** Episodes of the open title, or just the episode when nothing is open. */
  sequenceFor(anime: Anime): Episode[] {
    const detail = this.state.detail;
    return detail && sameAnime(detail.anime, anime) && detail.episodes.length ? detail.episodes : [];
  }

  async stopPlayback() {
    this.set({ playback: null, prompt: null });
    try {
      await this.bridge.stopPlayback();
    } catch (reason) {
      this.notify(describe(reason), true);
    }
    await this.refreshLibrary();
  }

  async answerAudio(track: number | null) {
    const prompt = this.state.prompt;
    if (!prompt) return;
    this.set({ prompt: null });
    try {
      await this.bridge.answerAudio(prompt.request_id, track);
    } catch (reason) {
      this.notify(describe(reason), true);
    }
  }

  private onSession(session: PlaybackSession) {
    this.set({
      playback: {
        requestId: session.request_id,
        anime: session.anime,
        episode: session.episode,
        sequence: session.sequence,
        status: 'resolving',
        seconds: 0,
        duration: 0,
        completed: false,
        audio: null,
        error: null,
      },
    });
  }

  private onPlaybackEvent(event: PlaybackEvent) {
    const playback = this.state.playback;
    switch (event.type) {
      case 'started':
        if (playback && playback.requestId === event.request_id) this.set({ playback: { ...playback, status: 'playing', audio: event.audio } });
        if (event.warning) this.notify(event.warning, true);
        break;
      case 'progress':
        if (playback && sameAnime(playback.anime, event.anime) && playback.episode.number === event.progress.episode.number) {
          this.set({
            playback: {
              ...playback,
              status: playback.status === 'ended' ? 'ended' : 'playing',
              seconds: event.progress.seconds,
              duration: event.progress.duration,
              completed: event.progress.completed,
            },
          });
        }
        break;
      case 'ended':
        if (playback && playback.requestId === event.request_id) {
          if (event.error) this.set({ playback: { ...playback, status: 'ended', error: event.error } });
          // A clean end with autoplay-next is followed by a new session event; otherwise the card closes.
          else if (!(this.state.settings?.autoplay_next && playback.completed))
            this.set({ playback: { ...playback, status: 'ended', error: null } });
        }
        break;
      case 'download_ended':
        this.notify(
          event.error
            ? `Download failed: ${event.error}`
            : `Saved ${event.path?.split(/[\\/]/).pop() ?? 'episode'}`,
          !!event.error,
        );
        break;
      case 'notice':
        this.notify(event.text, event.error);
        break;
      case 'domain_moved':
        this.notify(`${event.provider} moved to ${new URL(event.url).host}`);
        break;
      default:
        break;
    }
  }

  dismissPlayback() {
    this.set({ playback: null });
  }

  // ---- downloads -------------------------------------------------------------------------

  async download(anime: Anime, episode: Episode, chooseAudio = false) {
    try {
      await this.bridge.download({ anime, episode, sequence: this.sequenceFor(anime), chooseAudio });
      this.notify('Episode queued for download');
      this.set({ downloads: await this.bridge.downloads() });
    } catch (reason) {
      this.notify(describe(reason), true);
    }
  }

  async cancelDownload() {
    try {
      await this.bridge.cancelDownload();
      this.set({ downloads: await this.bridge.downloads() });
    } catch (reason) {
      this.notify(describe(reason), true);
    }
  }

  async refreshOffline() {
    try {
      this.set({ offline: await this.bridge.offline() });
    } catch (reason) {
      this.notify(describe(reason), true);
    }
  }

  async removeOffline(entry: OfflineEpisode) {
    try {
      await this.bridge.removeOffline(entry.path);
      await this.refreshOffline();
    } catch (reason) {
      this.notify(describe(reason), true);
    }
  }

  // ---- settings, sync, support ---------------------------------------------------------

  async refreshSettings() {
    try {
      this.set({ settings: await this.bridge.settings() });
    } catch (reason) {
      this.notify(describe(reason), true);
    }
  }

  async refreshLibrary() {
    try {
      this.set({ library: await this.bridge.snapshot() });
    } catch (reason) {
      this.notify(describe(reason), true);
    }
  }

  async saveSettings(patch: Partial<AppSettings>) {
    const current = this.state.settings;
    if (!current) return;
    try {
      const settings = await this.bridge.saveSettings({ ...current, ...patch });
      this.set({ settings });
      this.notify('Settings saved');
    } catch (reason) {
      this.notify(describe(reason), true);
    }
  }

  /** A bot is connected, private mode is off and no sync is running. */
  get canSync(): boolean {
    const { settings, user, accountBusy } = this.state;
    return !!settings && !settings.private_mode && !!user && !accountBusy;
  }

  async sync(automatic: boolean) {
    if (!this.canSync) return;
    this.set({ accountBusy: true });
    try {
      await this.bridge.telegramSync();
      await this.refreshLibrary();
      if (!automatic) this.notify('Library synchronized with your Telegram bot');
    } catch (reason) {
      if (!automatic) this.notify(describe(reason), true);
    } finally {
      this.set({ accountBusy: false });
    }
  }

  async login(token: string, chatId: string) {
    this.set({ accountBusy: true });
    try {
      this.set({ user: await this.bridge.telegramConnect(token, chatId) });
      this.notify('Connected to your personal Telegram bot.');
      void this.sync(true);
    } catch (reason) {
      this.notify(describe(reason), true);
    } finally {
      this.set({ accountBusy: false });
    }
  }

  async logout() {
    this.set({ accountBusy: true });
    try {
      await this.bridge.telegramDisconnect();
      this.set({ user: '' });
      this.notify('Disconnected. Local and Telegram libraries are unchanged.');
    } catch (reason) {
      this.notify(describe(reason), true);
    } finally {
      this.set({ accountBusy: false });
    }
  }

  async checkProviders() {
    this.set({ diagnosticsBusy: true, diagnostics: ['Checking providers…'] });
    try {
      this.set({ diagnostics: await this.bridge.diagnostics() });
    } catch (reason) {
      this.set({ diagnostics: [describe(reason)] });
    } finally {
      this.set({ diagnosticsBusy: false });
    }
  }

  async exportDiagnostics() {
    try {
      const path = await this.bridge.exportDiagnostics();
      if (path) this.notify(`Diagnostic logs saved to ${path}`);
    } catch (reason) {
      this.notify(describe(reason), true);
    }
  }

  async checkUpdate() {
    try {
      this.set({ update: await this.bridge.checkUpdate() });
    } catch {
      /* silent: offline or rate limited */
    }
  }

  async dismissUpdate() {
    const update = this.state.update;
    this.set({ update: null });
    if (!update) return;
    try {
      await this.bridge.dismissUpdate(update.version);
    } catch (reason) {
      this.notify(describe(reason), true);
    }
  }

  async openRelease() {
    const update = this.state.update;
    await this.dismissUpdate();
    if (update) await this.bridge.openUrl(update.url).catch((reason: unknown) => this.notify(describe(reason), true));
  }

  /** Stop background syncs and detach backend events (tests, hot reload). */
  dispose() {
    if (this.syncTimer) clearInterval(this.syncTimer);
    this.unlisten.forEach((stop) => stop());
    document.removeEventListener('visibilitychange', this.onVisible);
  }

  notify(text: string, error = false) {
    if (this.messageTimer) clearTimeout(this.messageTimer);
    this.set({ message: { text: text.slice(0, 500), error } });
    this.messageTimer = setTimeout(() => this.set({ message: null }), MESSAGE_MS);
  }

  // ---- Telegram status --------------------------------------------------------------------

  async refreshAccount() {
    try {
      this.set({ user: (await this.bridge.telegramStatus()) ?? '' });
    } catch (reason) {
      this.notify(describe(reason), true);
    }
  }
}

function sameAnime(a: Anime | null | undefined, b: Anime | null | undefined): boolean {
  return !!a && !!b && a.provider === b.provider && a.id === b.id;
}

export function useStore(store: Store): State {
  return useSyncExternalStore(store.subscribe, store.get, store.get);
}
