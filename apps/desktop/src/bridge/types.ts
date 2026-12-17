/** Wire types of the Rust core (`anime-levisione-core`), all snake_case. */

export type ProviderId = 'animeworld' | 'animeunity' | 'streamingcommunity';

export interface Anime {
  provider: ProviderId;
  id: string;
  title: string;
  aliases: string[];
  synopsis: string;
  year: string;
  kind: string;
  status: string;
  score: string;
  episodes: number;
  dub: boolean;
  genres: string[];
  page_url: string;
  cover_url: string;
}

export interface Episode {
  id: string;
  number: string;
  title: string;
}

export interface ResumePoint {
  anime: Anime;
  episode: Episode;
  position_seconds: number;
  duration_seconds: number;
  completed: boolean;
}

export interface LibrarySnapshot {
  watchlist: Anime[];
  resume: ResumePoint[];
  history: Anime[];
  recent_searches: string[];
}

export interface TitleDetails {
  anime: Anime;
  episodes: Episode[];
  watched: string[];
  next: Episode | null;
}

export interface AppSettings {
  private_mode: boolean;
  animeworld_url: string;
  animeunity_url: string;
  streamingcommunity_url: string;
  animeworld_domains: string[];
  animeunity_domains: string[];
  streamingcommunity_domains: string[];
  preferred_audio: string | null;
  autoplay_next: boolean;
  player: string;
  player_args: string[];
  download_dir: string;
}

export interface Release {
  version: string;
  url: string;
  notes: string | null;
}

export interface OfflineEpisode {
  anime: Anime;
  episode: Episode;
  path: string;
}

export interface AppInfo {
  version: string;
  demo: boolean;
  data_dir: string | null;
  startup_error: string | null;
  /** Installed mpv, offered in Settings when another player is configured. */
  mpv_path: string | null;
}

export interface AudioTrack {
  language: string | null;
  label: string;
  index: number;
  default: boolean;
}

/** Emitted when the engine needs the user to pick an audio language. */
export interface AudioPrompt {
  target: 'playback' | 'download';
  request_id: number;
  tracks: AudioTrack[];
}

export interface Progress {
  episode: Episode;
  seconds: number;
  duration: number;
  completed: boolean;
}

export type PlaybackEvent =
  | { type: 'domain_moved'; provider: ProviderId; url: string }
  | { type: 'started'; request_id: number; audio: string | null; warning: string | null }
  | { type: 'progress'; anime: Anime; progress: Progress }
  | { type: 'ended'; request_id: number; error: string | null }
  | { type: 'download_started'; request_id: number; path: string }
  | {
      type: 'download_progress';
      request_id: number;
      bytes: number;
      total: number | null;
      speed: number | null;
    }
  | { type: 'download_ended'; request_id: number; path: string | null; error: string | null }
  | { type: 'notice'; text: string; error: boolean };

/** Emitted right before an episode is handed to the player. */
export interface PlaybackSession {
  request_id: number;
  anime: Anime;
  episode: Episode;
  sequence: Episode[];
}

export interface ActiveDownload {
  request_id: number;
  anime: Anime;
  episode: Episode;
  path: string | null;
  bytes: number;
  total: number | null;
  speed: number | null;
}

export interface DownloadsView {
  active: ActiveDownload | null;
  queued: { anime: Anime; episode: Episode }[];
}

export interface PlayArgs {
  anime: Anime;
  episode: Episode;
  sequence: Episode[];
  local?: string | null;
  restart?: boolean;
  chooseAudio?: boolean;
}

export interface DownloadArgs {
  anime: Anime;
  episode: Episode;
  sequence: Episode[];
  chooseAudio?: boolean;
}

export type EventHandler = (payload: unknown) => void;

/** Everything the UI can ask the backend. Implemented by Tauri IPC and by the browser demo. */
export interface Bridge {
  info(): Promise<AppInfo>;
  openLibrary(): Promise<AppInfo>;
  search(query: string): Promise<Anime[]>;
  snapshot(): Promise<LibrarySnapshot>;
  title(anime: Anime): Promise<TitleDetails>;
  toggleWatchlist(anime: Anime): Promise<boolean>;
  markWatched(anime: Anime, episode: Episode, watched: boolean): Promise<string[]>;
  settings(): Promise<AppSettings>;
  saveSettings(settings: AppSettings): Promise<AppSettings>;
  offline(): Promise<OfflineEpisode[]>;
  removeOffline(path: string): Promise<void>;
  diagnostics(): Promise<string[]>;
  exportDiagnostics(): Promise<string | null>;
  telegramStatus(): Promise<string | null>;
  telegramConnect(token: string, chatId: string): Promise<string>;
  telegramDisconnect(): Promise<void>;
  telegramSync(): Promise<void>;
  checkUpdate(): Promise<Release | null>;
  dismissUpdate(version: string): Promise<void>;
  openUrl(url: string): Promise<void>;
  play(args: PlayArgs): Promise<number>;
  stopPlayback(): Promise<void>;
  answerAudio(requestId: number, track: number | null): Promise<void>;
  download(args: DownloadArgs): Promise<void>;
  cancelDownload(): Promise<void>;
  downloads(): Promise<DownloadsView>;
  onEvent(name: string, handler: EventHandler): () => void;
}

export const PROVIDERS: { id: ProviderId; label: string }[] = [
  { id: 'animeworld', label: 'AnimeWorld' },
  { id: 'animeunity', label: 'AnimeUnity' },
  { id: 'streamingcommunity', label: 'StreamingCommunity' },
];

export function providerLabel(id: ProviderId): string {
  return PROVIDERS.find((provider) => provider.id === id)?.label ?? id;
}

export function audioLabel(anime: Anime): string {
  if (anime.provider === 'streamingcommunity') return 'MULTI AUDIO';
  return anime.dub ? 'ITA DUB' : 'SUB ITA';
}

export function animeKey(anime: Anime): string {
  return `${anime.provider}:${anime.id}`;
}

export function episodeLabel(episode: Episode): string {
  return episode.title || `Episode ${episode.number}`;
}

export function formatTime(seconds: number): string {
  const total = Math.max(0, Math.floor(seconds));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const rest = total % 60;
  return hours > 0
    ? `${hours}:${String(minutes).padStart(2, '0')}:${String(rest).padStart(2, '0')}`
    : `${minutes}:${String(rest).padStart(2, '0')}`;
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  const units = ['B', 'KiB', 'MiB', 'GiB'];
  const index = Math.min(units.length - 1, Math.floor(Math.log(bytes) / Math.log(1024)));
  const value = bytes / 1024 ** index;
  return `${value >= 100 || index === 0 ? value.toFixed(0) : value.toFixed(1)} ${units[index]}`;
}

/** Languages the settings offer; codes are the ones stored in config.toml. */
export const AUDIO_LANGUAGES: { code: string; label: string }[] = [
  { code: 'ita', label: 'Italian' },
  { code: 'eng', label: 'English' },
  { code: 'jpn', label: 'Japanese' },
];

export function languageLabel(code: string | null | undefined): string {
  if (!code) return 'Ask every time';
  return AUDIO_LANGUAGES.find((language) => language.code === code)?.label ?? code.toUpperCase();
}
