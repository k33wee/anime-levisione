/**
 * Preview of the UI: the fixture catalogue from `docs/screenshots/fixtures`
 * stands in for the providers, the player and downloads are simulated, and
 * nothing is written anywhere. Selected automatically outside Tauri or with
 * `tauri dev -- --demo`. The catalogue is bundled (like the TUI's `--demo`);
 * the poster images only exist on the Vite dev server, so an installed build
 * shows the gradient placeholders instead.
 */
import catalog from '../../../../docs/screenshots/fixtures/catalog.json';
import type {
  Anime,
  AppInfo,
  AppSettings,
  AudioPrompt,
  Bridge,
  DownloadsView,
  Episode,
  EventHandler,
  LibrarySnapshot,
  OfflineEpisode,
  PlaybackEvent,
  PlaybackSession,
  ProviderId,
  Release,
  ResumePoint,
  TitleDetails,
} from './types';
import { animeKey, providerLabel } from './types';

interface Fixture {
  id: string;
  title: string;
  year: string;
  score: string;
  episodes: number;
  dub: boolean;
  genres: string[];
  synopsis: string;
}

const PROVIDER_CYCLE: ProviderId[] = ['animeworld', 'animeunity', 'streamingcommunity'];
const DEMO_DURATION = 1440;

function delay(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function toAnime(fixture: Fixture, index: number): Anime {
  return {
    provider: PROVIDER_CYCLE[index % PROVIDER_CYCLE.length],
    id: fixture.id,
    title: fixture.title,
    aliases: [],
    synopsis: fixture.synopsis,
    year: fixture.year,
    kind: 'TV',
    status: 'Finished',
    score: fixture.score,
    episodes: fixture.episodes,
    dub: fixture.dub,
    genres: fixture.genres,
    page_url: '',
    cover_url: import.meta.env.DEV ? `/demo/${fixture.id}.png` : '',
  };
}

function episodesOf(anime: Anime): Episode[] {
  return Array.from({ length: anime.episodes }, (_, index) => ({
    id: `${anime.id}-${index + 1}`,
    number: String(index + 1),
    title: index === 4 && anime.id === 'cowboy' ? 'Ballad of Fallen Angels' : '',
  }));
}

export function demoBridge(): Bridge {
  const listeners = new Map<string, Set<EventHandler>>();
  let catalogue: Anime[] = [];
  let watchlist: Anime[] = [];
  let history: { anime: Anime; progress: Map<string, ResumePoint & { episode: Episode }> }[] = [];
  let recent: string[] = [];
  let settings: AppSettings = {
    private_mode: false,
    animeworld_url: 'https://www.animeworld.ac',
    animeunity_url: 'https://animeunity.cx',
    streamingcommunity_url: 'https://streamingcommunityz.eat',
    animeworld_domains: [],
    animeunity_domains: [],
    streamingcommunity_domains: [],
    preferred_audio: null,
    autoplay_next: false,
    player: 'mpv',
    player_args: [],
    download_dir: 'Demo (not saved)',
  };
  let user: string | null = null;
  let offline: OfflineEpisode[] = [];
  let downloads: DownloadsView = { active: null, queued: [] };
  let playerTimer: ReturnType<typeof setInterval> | null = null;
  let downloadTimer: ReturnType<typeof setInterval> | null = null;
  let requestIds = 0;

  const emit = (name: string, payload: unknown) => {
    listeners.get(name)?.forEach((handler) => handler(payload));
  };
  const playbackEvent = (event: PlaybackEvent) => emit('playback-event', event);
  const libraryChanged = () => emit('library-changed', null);

  const snapshot = (): LibrarySnapshot => ({
    watchlist,
    resume: history
      .map((entry) => [...entry.progress.values()].at(-1))
      .filter((point): point is ResumePoint => !!point && !point.completed && point.position_seconds > 0),
    history: history.map((entry) => entry.anime),
    recent_searches: recent,
  });

  const record = (anime: Anime, episode: Episode, seconds: number, completed: boolean) => {
    if (settings.private_mode) return;
    let entry = history.find((candidate) => animeKey(candidate.anime) === animeKey(anime));
    if (!entry) {
      entry = { anime, progress: new Map() };
      history.unshift(entry);
    }
    entry.progress.set(episode.number, {
      anime,
      episode,
      position_seconds: seconds,
      duration_seconds: DEMO_DURATION,
      completed,
    });
    libraryChanged();
  };

  let seeding: Promise<void> | null = null;
  /** Seeds the library once; every call waits for it. */
  const ready = () => (seeding ??= seed());
  const seed = async () => {
    catalogue = (catalog as Fixture[]).map(toAnime);
    watchlist = [catalogue[0], catalogue[5], catalogue[6]];
    record(catalogue[1], episodesOf(catalogue[1])[4], 462, false);
    record(catalogue[2], episodesOf(catalogue[2])[2], DEMO_DURATION, true);
    recent = ['orbit', 'tram'];
  };

  return {
    async info(): Promise<AppInfo> {
      await ready();
      return { version: '0.0.0-demo', demo: true, data_dir: null, startup_error: null, mpv_path: null };
    },
    async openLibrary(): Promise<AppInfo> {
      throw new Error('Not available in the demo');
    },
    async search(query) {
      await ready();
      await delay(250);
      const needle = query.trim().toLowerCase();
      if (!needle) return catalogue;
      recent = [query.trim(), ...recent.filter((item) => item !== query.trim())].slice(0, 12);
      if (!settings.private_mode) libraryChanged();
      return catalogue.filter(
        (anime) =>
          anime.title.toLowerCase().includes(needle) || anime.id.includes(needle.replaceAll(' ', '-')),
      );
    },
    async snapshot() {
      await ready();
      return snapshot();
    },
    async title(anime): Promise<TitleDetails> {
      await ready();
      await delay(200);
      const episodes = episodesOf(anime);
      const entry = history.find((candidate) => animeKey(candidate.anime) === animeKey(anime));
      const watched = entry
        ? [...entry.progress.values()].filter((point) => point.completed).map((point) => point.episode.number)
        : [];
      return { anime, episodes, watched, next: episodes.find((episode) => !watched.includes(episode.number)) ?? episodes[0] };
    },
    async toggleWatchlist(anime) {
      await ready();
      const exists = watchlist.some((item) => animeKey(item) === animeKey(anime));
      watchlist = exists
        ? watchlist.filter((item) => animeKey(item) !== animeKey(anime))
        : [anime, ...watchlist];
      libraryChanged();
      return !exists;
    },
    async markWatched(anime, episode, watched) {
      record(anime, episode, 0, watched);
      const entry = history.find((candidate) => animeKey(candidate.anime) === animeKey(anime));
      return [...(entry?.progress.values() ?? [])]
        .filter((point) => point.completed)
        .map((point) => point.episode.number);
    },
    async settings() {
      return settings;
    },
    async saveSettings(next) {
      if (next.animeworld_url && !next.animeworld_url.startsWith('https://'))
        throw new Error('Provider mirrors must use HTTPS');
      settings = { ...next };
      return settings;
    },
    async offline() {
      return offline;
    },
    async removeOffline(path) {
      offline = offline.filter((entry) => entry.path !== path);
      emit('offline-changed', null);
    },
    diagnostics: async () => {
      await delay(400);
      return PROVIDER_CYCLE.map(
        (provider) => `${providerLabel(provider)}: live domain https://demo.example (demo)`,
      );
    },
    exportDiagnostics: async () => null,
    async telegramStatus() {
      return user;
    },
    async telegramConnect() {
      await delay(600);
      user = 'Telegram · chat 424242 (demo)';
      return user;
    },
    async telegramDisconnect() {
      user = null;
    },
    async telegramSync() {
      await delay(500);
      libraryChanged();
    },
    checkUpdate: async () => null as Release | null,
    dismissUpdate: async () => undefined,
    openUrl: async (url) => {
      window.open(url, '_blank', 'noopener');
    },
    async play({ anime, episode, sequence, restart, chooseAudio }) {
      if (playerTimer) clearInterval(playerTimer);
      const request_id = ++requestIds;
      const session: PlaybackSession = { request_id, anime, episode, sequence };
      emit('playback-session', session);
      await delay(300);
      if (chooseAudio) {
        pendingPrompt = {
          target: 'playback',
          request_id,
          tracks: [
            { language: 'ita', label: 'Italian', index: 0, default: true },
            { language: 'eng', label: 'English', index: 1, default: false },
          ],
        };
        emit('audio-prompt', pendingPrompt);
      }
      playbackEvent({ type: 'started', request_id, audio: 'Italian', warning: null });
      const entry = history.find((candidate) => animeKey(candidate.anime) === animeKey(anime));
      const saved = restart ? 0 : entry?.progress.get(episode.number)?.position_seconds ?? 0;
      let seconds = saved >= DEMO_DURATION * 0.9 ? 0 : saved;
      playerTimer = setInterval(() => {
        seconds = Math.min(DEMO_DURATION, seconds + 90);
        const completed = seconds >= DEMO_DURATION;
        playbackEvent({
          type: 'progress',
          anime,
          progress: { episode, seconds, duration: DEMO_DURATION, completed },
        });
        if (completed) {
          if (playerTimer) clearInterval(playerTimer);
          playerTimer = null;
          record(anime, episode, seconds, true);
          playbackEvent({ type: 'ended', request_id, error: null });
        }
      }, 1000);
      return request_id;
    },
    async stopPlayback() {
      if (playerTimer) clearInterval(playerTimer);
      playerTimer = null;
    },
    async answerAudio(_requestId: number, track: number | null) {
      const prompt = pendingPrompt;
      pendingPrompt = null;
      if (prompt && track === null)
        playbackEvent({ type: 'ended', request_id: prompt.request_id, error: 'Audio selection cancelled' });
    },
    async download({ anime, episode, chooseAudio }) {
      const request_id = ++requestIds;
      const path = `/demo/downloads/${anime.id}/Episode ${episode.number}.mkv`;
      if (chooseAudio) {
        pendingPrompt = {
          target: 'download',
          request_id,
          tracks: [
            { language: 'ita', label: 'Italian', index: 0, default: true },
            { language: 'eng', label: 'English', index: 1, default: false },
          ],
        };
        emit('audio-prompt', pendingPrompt);
      }
      downloads = { ...downloads, active: { request_id, anime, episode, path, bytes: 0, total: 48_000_000, speed: 4_000_000 } };
      emit('downloads', downloads);
      playbackEvent({ type: 'download_started', request_id, path });
      let bytes = 0;
      downloadTimer = setInterval(() => {
        bytes = Math.min(48_000_000, bytes + 8_000_000);
        downloads = { ...downloads, active: { request_id, anime, episode, path, bytes, total: 48_000_000, speed: 4_000_000 } };
        emit('downloads', downloads);
        playbackEvent({ type: 'download_progress', request_id, bytes, total: 48_000_000, speed: 4_000_000 });
        if (bytes >= 48_000_000) {
          if (downloadTimer) clearInterval(downloadTimer);
          downloadTimer = null;
          downloads = { active: null, queued: [] };
          offline = [...offline, { anime, episode, path }];
          playbackEvent({ type: 'download_ended', request_id, path, error: null });
          emit('downloads', downloads);
          emit('offline-changed', null);
        }
      }, 700);
    },
    async cancelDownload() {
      if (downloadTimer) clearInterval(downloadTimer);
      downloadTimer = null;
      downloads = { active: null, queued: [] };
      emit('downloads', downloads);
    },
    async downloads() {
      return downloads;
    },
    onEvent(name, handler) {
      const set = listeners.get(name) ?? new Set<EventHandler>();
      set.add(handler);
      listeners.set(name, set);
      return () => {
        set.delete(handler);
      };
    },
  };
}

let pendingPrompt: AudioPrompt | null = null;
