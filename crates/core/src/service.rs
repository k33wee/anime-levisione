//! Platform-agnostic application service: one library, config and Telegram
//! account per data directory, driven by the Android app (through the UniFFI
//! facade in `api`) and the desktop GUI. Methods are plain async/sync Rust so
//! each client runs them from its own executor and maps errors to its UI.
//!
//! Nothing here touches a UI toolkit; player processes live in [`crate::playback`].

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    audio,
    model::{self, Anime, Episode, ProviderId},
    playback::{is_completed, resume_position},
    provider::{Registry, http::web_url, is_hls_url},
    store::{Config, Library, Store},
    sync::{self, Account},
    update::{self, Release},
};

/// A playable URL plus the headers a player must send. `hls` tells players
/// that cannot infer it from the extension (see [`crate::provider::is_hls_path`]).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct StreamInfo {
    pub url: String,
    pub referer: String,
    pub hls: bool,
}
impl StreamInfo {
    #[must_use]
    pub fn new(url: impl Into<String>, referer: impl Into<String>) -> Self {
        let url = url.into();
        let hls = url::Url::parse(&url)
            .map(|parsed| is_hls_url(&parsed))
            .unwrap_or(false);
        Self {
            url,
            referer: referer.into(),
            hls,
        }
    }
}

/// An episode in progress: where the user stopped and whether it is finished.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ResumePoint {
    pub anime: Anime,
    pub episode: Episode,
    pub position_seconds: f64,
    pub duration_seconds: f64,
    pub completed: bool,
}

/// Everything the library screens need, in one call.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LibrarySnapshot {
    pub watchlist: Vec<Anime>,
    /// Unfinished episodes with a saved position, most recent first.
    pub resume: Vec<ResumePoint>,
    pub history: Vec<Anime>,
    pub recent_searches: Vec<String>,
}

/// Provider details enriched with the local watched state.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TitleDetails {
    pub anime: Anime,
    /// Sorted numerically and deduplicated.
    pub episodes: Vec<Episode>,
    /// Numbers of the episodes marked watched.
    pub watched: Vec<String>,
    /// The first unwatched episode, or the first one when all are watched.
    pub next: Option<Episode>,
}

/// The first unwatched episode of a title, falling back to its first episode.
#[must_use]
pub fn next_episode(episodes: &[Episode], watched: &[String]) -> Option<Episode> {
    episodes
        .iter()
        .find(|e| !watched.contains(&e.number))
        .or_else(|| episodes.first())
        .cloned()
}

/// Everything a client needs to hand one episode to its player.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PlaybackRequest {
    pub anime: Anime,
    pub episode: Episode,
    /// Play order for previous/next navigation.
    pub sequence: Vec<Episode>,
    pub stream: StreamInfo,
    /// Where to start; `0.0` for restarts and already watched episodes.
    pub resume: f64,
    /// The episode was already marked watched before this playback.
    pub completed: bool,
}

/// The editable part of `config.toml`. Saving applies these fields onto the
/// stored configuration, leaving TUI-only settings (mouse capture, dismissed
/// update) untouched.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct AppSettings {
    /// No automatic search/progress persistence and no Telegram sync.
    pub private_mode: bool,
    pub animeworld_url: String,
    pub animeunity_url: String,
    pub streamingcommunity_url: String,
    /// Extra full `https://host` mirror URLs probed when the configured one fails.
    pub animeworld_domains: Vec<String>,
    pub animeunity_domains: Vec<String>,
    pub streamingcommunity_domains: Vec<String>,
    /// Three-letter code (`ita`, `jpn`, `eng`) auto-selected when available;
    /// `None` prompts before every multi-audio playback or download.
    pub preferred_audio: Option<String>,
    /// Start the next episode when one ends (players that report completion).
    pub autoplay_next: bool,
    /// Player executable; `mpv` is preferred, `vlc` the fallback.
    pub player: String,
    pub player_args: Vec<String>,
    /// Folder of downloaded episodes (desktop only; Android keeps Media3 caches private).
    pub download_dir: String,
}
impl From<&Config> for AppSettings {
    fn from(c: &Config) -> Self {
        Self {
            private_mode: c.private,
            animeworld_url: c.animeworld_url.clone(),
            animeunity_url: c.animeunity_url.clone(),
            streamingcommunity_url: c.streamingcommunity_url.clone(),
            animeworld_domains: c.animeworld_domains.clone(),
            animeunity_domains: c.animeunity_domains.clone(),
            streamingcommunity_domains: c.streamingcommunity_domains.clone(),
            preferred_audio: c.preferred_audio.clone(),
            autoplay_next: c.autoplay_next,
            player: c.player.clone(),
            player_args: c.player_args.clone(),
            download_dir: c.download_dir.display().to_string(),
        }
    }
}

/// Non-secret metadata stored beside a native (Media3) download: the library
/// records to update and the referer the cached stream still needs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DownloadMetadata {
    pub anime: Anime,
    pub episode: Episode,
    pub referer: String,
    /// Preferred audio language code used when the download was requested.
    pub language: String,
}
/// Provider name as the first Android releases wrote it in download ids.
#[must_use]
pub fn wire_provider(id: ProviderId) -> &'static str {
    match id {
        ProviderId::AnimeWorld => "ANIME_WORLD",
        ProviderId::AnimeUnity => "ANIME_UNITY",
        ProviderId::StreamingCommunity => "STREAMING_COMMUNITY",
    }
}

/// Stable id of a Media3 download: `ANIME_WORLD:<title>:<episode>`, the format
/// of the first releases so existing downloads keep matching their episodes.
#[must_use]
pub fn episode_key(anime: &Anime, episode: &Episode) -> String {
    format!(
        "{}:{}:{}",
        wire_provider(anime.provider),
        anime.id,
        episode.id
    )
}

impl DownloadMetadata {
    /// Stable id of the download; also the key of the episode in download lists.
    #[must_use]
    pub fn key(&self) -> String {
        episode_key(&self.anime, &self.episode)
    }
    /// Serialize in the format the first releases wrote with `org.json`
    /// (`ANIME_WORLD` provider names, camelCase fields), so existing downloads
    /// keep resolving after an upgrade.
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut anime = serde_json::to_value(&self.anime)?;
        fix_wire_anime(&mut anime, false);
        Ok(serde_json::to_vec(&json!({
            "anime": anime,
            "episode": {"id": self.episode.id, "number": self.episode.number, "title": self.episode.title},
            "referer": self.referer,
            "language": self.language,
        }))?)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut value: Value =
            serde_json::from_slice(bytes).context("Invalid download metadata")?;
        let object = value.as_object_mut().context("Invalid download metadata")?;
        let mut anime = object
            .remove("anime")
            .context("Download metadata has no title")?;
        fix_wire_anime(&mut anime, true);
        let mut episode = object
            .remove("episode")
            .context("Download metadata has no episode")?;
        let Some(episode) = episode.as_object_mut() else {
            bail!("Invalid download episode");
        };
        for key in ["id", "number"] {
            if episode.get(key).is_none() {
                bail!("Download metadata has no episode {key}");
            }
        }
        if episode.get("title").is_none() {
            episode.insert("title".into(), Value::String(String::new()));
        }
        Ok(Self {
            anime: serde_json::from_value(anime)?,
            episode: serde_json::from_value(Value::Object(std::mem::take(episode)))?,
            referer: string_field(object, "referer"),
            language: string_field(object, "language"),
        })
    }
}
fn string_field(object: &serde_json::Map<String, Value>, key: &str) -> String {
    object
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}
/// `to_legacy` converts core JSON into the first-release format; otherwise back.
fn fix_wire_anime(anime: &mut Value, from_legacy: bool) {
    let Some(map) = anime.as_object_mut() else {
        return;
    };
    if from_legacy {
        for (legacy, current) in [("pageUrl", "page_url"), ("coverUrl", "cover_url")] {
            if let Some(value) = map.remove(legacy) {
                map.entry(current).or_insert(value);
            }
        }
        if let Some(id) = map
            .get("provider")
            .and_then(Value::as_str)
            .and_then(parse_wire_provider)
        {
            map.insert("provider".into(), Value::String(id.into()));
        }
    } else {
        for (current, legacy) in [("page_url", "pageUrl"), ("cover_url", "coverUrl")] {
            if let Some(value) = map.remove(current) {
                map.insert(legacy.into(), value);
            }
        }
        if let Some(provider) = map.get("provider").and_then(Value::as_str) {
            let legacy = match serde_json::from_value::<ProviderId>(Value::String(provider.into()))
            {
                Ok(id) => wire_provider(id),
                Err(_) => provider,
            };
            map.insert("provider".into(), Value::String(legacy.into()));
        }
    }
}
fn parse_wire_provider(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().replace('_', "").as_str() {
        "animeworld" => Some("animeworld"),
        "animeunity" => Some("animeunity"),
        "streamingcommunity" => Some("streamingcommunity"),
        _ => None,
    }
}

/// The shared application state. Cheap to clone; every method is safe to call
/// concurrently and the on-disk library is only replaced by successful saves.
#[derive(Clone)]
pub struct App(Arc<Shared>);

struct Shared {
    /// `None` for the in-memory instance (tests, previews): nothing persists.
    store: Option<Store>,
    dir: Option<PathBuf>,
    registry: RwLock<Registry>,
    library: Mutex<Library>,
    settings: Mutex<Config>,
    /// Serializes account changes, settings saves and sync runs. Async-aware:
    /// a sync holds it across network requests.
    account: tokio::sync::Mutex<()>,
    /// Latest player position not yet written to disk.
    staged: Mutex<Option<StagedProgress>>,
}
type StagedProgress = (Anime, Episode, f64, f64, bool);

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("App").field("dir", &self.0.dir).finish()
    }
}

impl App {
    /// Open the persistent library in `dir` (or the platform default). Fails
    /// when another instance (TUI or GUI) holds the library lock.
    pub fn open(dir: Option<PathBuf>) -> Result<Self> {
        let store = Store::open(dir)?;
        let dir = store.dir.clone();
        let config = store.config.clone();
        let library = store.library.clone();
        Self::build(Some(store), Some(dir), config, library)
    }
    /// A library that is never written: for previews and tests.
    pub fn ephemeral() -> Result<Self> {
        Self::build(None, None, Config::default(), Library::default())
    }
    fn build(
        store: Option<Store>,
        dir: Option<PathBuf>,
        config: Config,
        library: Library,
    ) -> Result<Self> {
        let registry = Registry::new(&config, dir.as_deref())?;
        Ok(Self(Arc::new(Shared {
            store,
            dir,
            registry: RwLock::new(registry),
            library: Mutex::new(library),
            settings: Mutex::new(config),
            account: tokio::sync::Mutex::new(()),
            staged: Mutex::new(None),
        })))
    }

    /// The data directory, when the library is persistent.
    #[must_use]
    pub fn directory(&self) -> Option<&Path> {
        self.0.dir.as_deref()
    }
    /// Where `anime-levisione logs` and the GUI read the diagnostic logs from.
    #[must_use]
    pub fn diagnostics_directory(&self) -> Option<PathBuf> {
        self.0.dir.as_ref().map(|dir| dir.join("logs"))
    }
    #[must_use]
    pub fn config(&self) -> Config {
        self.0.settings.lock().expect("settings lock").clone()
    }
    #[must_use]
    pub fn registry(&self) -> Registry {
        self.0.registry.read().expect("registry lock").clone()
    }
    #[must_use]
    pub fn is_private(&self) -> bool {
        self.0.settings.lock().map(|s| s.private).unwrap_or(true)
    }
    #[must_use]
    pub fn is_persistent(&self) -> bool {
        self.0.store.is_some()
    }

    /// Latest releases when `query` is empty, otherwise ranked search results.
    /// A failing provider never hides the others; only a total failure errors.
    /// Non-empty queries are remembered as recent searches unless private.
    pub async fn search(&self, query: &str) -> Result<Vec<Anime>> {
        let query = query.trim();
        let registry = self.registry();
        let mut merged = Vec::new();
        let mut failures = Vec::new();
        let requests = ProviderId::ALL.map(|id| {
            let registry = registry.clone();
            let query = (!query.is_empty()).then(|| query.to_owned());
            async move {
                registry
                    .catalog(id, query.as_deref())
                    .await
                    .map(|c| c.value)
            }
        });
        for response in futures_util::future::join_all(requests).await {
            match response {
                Ok(mut rows) => merged.append(&mut rows),
                Err(e) => failures.push(format!("{e:#}")),
            }
        }
        if merged.is_empty() && !failures.is_empty() {
            bail!("Providers unavailable: {}", failures.join("; "));
        }
        if !query.is_empty() {
            model::sort_by_rank(&mut merged, query);
            if !self.is_private() {
                self.mutate(|lib| lib.remember_search(query))?;
            }
        }
        self.refresh_artwork(&merged)?;
        Ok(merged)
    }

    /// Bring the stored snapshots of `fresh` titles up to date (covers only:
    /// the providers rotate CDN domains and older releases stored none).
    /// StreamingCommunity's CDN host is applied to every stored title of that
    /// provider, since the poster path survives the rotation.
    fn refresh_artwork(&self, fresh: &[Anime]) -> Result<()> {
        let mut library = self
            .0
            .library
            .lock()
            .map_err(|_| anyhow::anyhow!("library lock"))?;
        let mut next = library.clone();
        let mut changed = next.refresh_artwork(fresh);
        if let Some(origin) = fresh
            .iter()
            .filter(|a| a.provider == ProviderId::StreamingCommunity)
            .filter_map(|a| url::Url::parse(&a.cover_url).ok())
            .find(|url| {
                url.host_str()
                    .is_some_and(|host| host.starts_with("cdn.streamingcommunity"))
            })
            .map(|url| format!("{}://{}", url.scheme(), url.host_str().unwrap_or_default()))
        {
            changed += next.rehost_artwork(
                ProviderId::StreamingCommunity,
                "cdn.streamingcommunity",
                &origin,
            );
        }
        if changed > 0 {
            if let Some(store) = &self.0.store {
                store.save(&next)?;
            }
            *library = next;
        }
        Ok(())
    }

    /// Titles saved with a missing or foreign cover (older releases, rotated
    /// domains): fetch their details page and store the provider's current
    /// artwork. Bounded per call; a failing provider skips its titles.
    pub async fn heal_artwork(&self) -> usize {
        let stale = self.view(Library::stale_artwork).unwrap_or_default();
        let mut healed = 0;
        for anime in stale.iter().take(12) {
            if let Ok(title) = self
                .registry()
                .episodes(anime.clone())
                .await
                .map(|c| c.value)
                && crate::store::cover_is_plausible(&title.0)
            {
                healed += self.refresh_artwork(std::slice::from_ref(&title.0)).is_ok() as usize;
            }
        }
        healed
    }

    /// Provider details and episodes with the local watched markers.
    pub async fn title(&self, anime: &Anime) -> Result<TitleDetails> {
        let (anime, mut episodes) = self.registry().episodes(anime.clone()).await?.value;
        model::sort_episodes(&mut episodes);
        let watched = self.watched(&anime);
        let next = next_episode(&episodes, &watched);
        // Opening a title is also how entries saved without artwork recover it.
        self.refresh_artwork(std::slice::from_ref(&anime))?;
        Ok(TitleDetails {
            anime,
            episodes,
            watched,
            next,
        })
    }

    /// Resolve the stream of one episode, relocating to a live mirror if needed.
    pub async fn stream(&self, anime: &Anime, episode: &Episode) -> Result<StreamInfo> {
        let stream = self.registry().resolve(anime, episode).await?.value;
        Ok(StreamInfo::new(stream.url.to_string(), stream.referer))
    }

    /// Resolve everything a player needs for `episode`. `offline` replaces the
    /// provider stream (a completed download); `sequence` overrides the episode
    /// list used for previous/next navigation.
    pub async fn playback(
        &self,
        anime: &Anime,
        episode: &Episode,
        offline: Option<StreamInfo>,
        sequence: Option<Vec<Episode>>,
        restart: bool,
    ) -> Result<PlaybackRequest> {
        let stream = match offline {
            Some(stream) => stream,
            None => self.stream(anime, episode).await?,
        };
        let saved = self.progress(anime, episode);
        let sequence = match sequence {
            Some(list) if !list.is_empty() => list,
            _ => match self.title(anime).await {
                Ok(title) => title.episodes,
                Err(_) => vec![episode.clone()],
            },
        };
        let completed = saved.as_ref().is_some_and(|p| p.completed);
        Ok(PlaybackRequest {
            anime: anime.clone(),
            episode: episode.clone(),
            sequence,
            stream,
            resume: resume_position(
                saved.as_ref().map(|p| p.position_seconds),
                completed,
                restart,
            ),
            completed,
        })
    }

    #[must_use]
    pub fn snapshot(&self) -> LibrarySnapshot {
        let library = self.0.library.lock().expect("library lock");
        LibrarySnapshot {
            watchlist: library.watchlist.clone(),
            resume: library
                .history
                .iter()
                .filter_map(|h| {
                    let p = h.progress.get(&h.last_episode)?;
                    (!p.completed && p.seconds > 0.0).then(|| ResumePoint {
                        anime: h.anime.clone(),
                        episode: p.episode.clone(),
                        position_seconds: p.seconds,
                        duration_seconds: p.duration,
                        completed: p.completed,
                    })
                })
                .collect(),
            history: library.history.iter().map(|h| h.anime.clone()).collect(),
            recent_searches: library.recent_searches.clone(),
        }
    }

    #[must_use]
    pub fn is_bookmarked(&self, anime: &Anime) -> bool {
        self.view(|l| l.bookmarked(anime)).unwrap_or(false)
    }
    /// Returns the new state: `true` when added.
    pub fn toggle_watchlist(&self, anime: &Anime) -> Result<bool> {
        self.mutate(|l| {
            l.toggle_bookmark(anime.clone());
            l.bookmarked(anime)
        })
    }
    /// Explicit watched marker; allowed in private mode like other explicit
    /// edits. Returns the updated watched episode numbers of `anime`.
    pub fn mark_watched(
        &self,
        anime: &Anime,
        episode: &Episode,
        watched: bool,
    ) -> Result<Vec<String>> {
        self.mutate(|l| {
            l.record(
                anime.clone(),
                crate::store::Progress {
                    episode: episode.clone(),
                    seconds: 0.0,
                    duration: 0.0,
                    completed: watched,
                },
            );
            l.history
                .iter()
                .find(|h| h.anime.key() == anime.key())
                .map(|h| {
                    h.progress
                        .values()
                        .filter(|p| p.completed)
                        .map(|p| p.episode.number.clone())
                        .collect()
                })
                .unwrap_or_default()
        })
    }
    /// Save a player position. Ignored in private mode; a player stopping at
    /// zero never undoes an explicit watched marker.
    pub fn record_progress(
        &self,
        anime: &Anime,
        episode: &Episode,
        position_seconds: f64,
        duration_seconds: f64,
        completed: bool,
    ) -> Result<()> {
        if self.is_private() {
            return Ok(());
        }
        self.mutate(|l| {
            let completed = completed || l.progress(anime, episode).is_some_and(|p| p.completed);
            l.record(
                anime.clone(),
                crate::store::Progress {
                    episode: episode.clone(),
                    seconds: position_seconds,
                    duration: duration_seconds,
                    completed,
                },
            );
        })
    }
    /// Remember a player position in memory only; [`App::flush_progress`] writes
    /// it. Lets players report every few seconds without a disk write each time.
    pub fn stage_progress(
        &self,
        anime: &Anime,
        episode: &Episode,
        position_seconds: f64,
        duration_seconds: f64,
        completed: bool,
    ) {
        *self.0.staged.lock().expect("staged progress lock") = Some((
            anime.clone(),
            episode.clone(),
            position_seconds,
            duration_seconds,
            completed,
        ));
    }
    /// Persist staged progress, if any.
    pub fn flush_progress(&self) -> Result<()> {
        let staged = self.0.staged.lock().expect("staged progress lock").take();
        if let Some((anime, episode, seconds, duration, completed)) = staged {
            self.record_progress(&anime, &episode, seconds, duration, completed)?;
        }
        Ok(())
    }
    #[must_use]
    pub fn progress(&self, anime: &Anime, episode: &Episode) -> Option<ResumePoint> {
        self.view(|l| l.progress(anime, episode).cloned())
            .ok()
            .flatten()
            .map(|p| ResumePoint {
                anime: anime.clone(),
                episode: p.episode,
                position_seconds: p.seconds,
                duration_seconds: p.duration,
                completed: p.completed,
            })
    }
    /// Numbers of the watched episodes of `anime`.
    #[must_use]
    pub fn watched(&self, anime: &Anime) -> Vec<String> {
        self.view(|l| {
            l.history
                .iter()
                .find(|h| h.anime.key() == anime.key())
                .map(|h| {
                    h.progress
                        .values()
                        .filter(|p| p.completed)
                        .map(|p| p.episode.number.clone())
                        .collect()
                })
                .unwrap_or_default()
        })
        .unwrap_or_default()
    }

    #[must_use]
    pub fn settings(&self) -> AppSettings {
        AppSettings::from(&*self.0.settings.lock().expect("settings lock"))
    }
    /// Validate and persist the editable settings, then apply them live (the
    /// provider registry is rebuilt for the new mirrors). Returns the stored config.
    pub async fn save_settings(&self, settings: AppSettings) -> Result<Config> {
        let _account = self.0.account.lock().await;
        for raw in [
            &settings.animeworld_url,
            &settings.animeunity_url,
            &settings.streamingcommunity_url,
        ] {
            if !raw.trim().is_empty() && web_url(raw)?.scheme() != "https" {
                bail!("Provider mirrors must use HTTPS");
            }
        }
        for raw in settings
            .animeworld_domains
            .iter()
            .chain(&settings.animeunity_domains)
            .chain(&settings.streamingcommunity_domains)
        {
            if web_url(raw)?.scheme() != "https" {
                bail!("Provider mirrors must use HTTPS");
            }
        }
        if settings.player.trim().is_empty() {
            bail!("Player executable cannot be empty");
        }
        let mut config = self
            .0
            .settings
            .lock()
            .map_err(|_| anyhow::anyhow!("settings lock"))?;
        let mut next = config.clone();
        next.private = settings.private_mode;
        next.animeworld_url = settings.animeworld_url.trim().to_owned();
        next.animeunity_url = settings.animeunity_url.trim().to_owned();
        next.streamingcommunity_url = settings.streamingcommunity_url.trim().to_owned();
        next.animeworld_domains = settings.animeworld_domains;
        next.animeunity_domains = settings.animeunity_domains;
        next.streamingcommunity_domains = settings.streamingcommunity_domains;
        next.preferred_audio = settings
            .preferred_audio
            .as_deref()
            .and_then(audio::language_code);
        next.autoplay_next = settings.autoplay_next;
        next.player = settings.player.trim().to_owned();
        next.player_args = settings.player_args;
        next.download_dir = PathBuf::from(settings.download_dir);
        let registry = Registry::new(&next, self.0.dir.as_deref())?;
        if let Some(store) = &self.0.store {
            store.save_config(&next)?;
        }
        *self
            .0
            .registry
            .write()
            .map_err(|_| anyhow::anyhow!("registry lock"))? = registry;
        *config = next;
        Ok(config.clone())
    }

    /// Whether a Telegram bot is connected and sync is allowed right now.
    #[must_use]
    pub fn sync_enabled(&self) -> bool {
        self.0.store.is_some() && !self.is_private() && self.telegram_status().is_some()
    }
    /// Label of the connected bot (`Telegram · chat N`), if any.
    #[must_use]
    pub fn telegram_status(&self) -> Option<String> {
        self.0
            .store
            .as_ref()
            .and_then(|store| Account::load(&store.dir).ok().flatten())
            .map(|a| a.label())
    }

    /// Connect any device using the dedicated `@BotFather` bot token.
    pub async fn telegram_connect(&self, token: &str, chat_id: &str) -> Result<String> {
        let _guard = self.0.account.lock().await;
        let store = self.sync_store()?;
        if Account::load(&store.dir)?.is_some() {
            bail!("Disconnect the current bot first");
        }
        let account = sync::Client::connect(token, chat_id).await?;
        account.save(&store.dir)?;
        Ok(account.label())
    }
    /// Disconnect locally; local and Telegram libraries are unchanged.
    pub async fn telegram_disconnect(&self) -> Result<()> {
        let _guard = self.0.account.lock().await;
        if let Some(store) = &self.0.store {
            Account::remove(&store.dir)?;
        }
        Ok(())
    }
    /// Two-way merge with the pinned Telegram document. Edits made during the
    /// request are kept, and the checkpoint is saved with the library.
    pub async fn telegram_sync(&self) -> Result<()> {
        let _guard = self.0.account.lock().await;
        let store = self.sync_store()?;
        let mut account = Account::load(&store.dir)?.context("Connect your Telegram bot first")?;
        let captured = self.0.library.lock().expect("library lock").clone();
        let outcome = sync::Client::new(account.clone())?.sync(&captured).await?;
        let mut library = self
            .0
            .library
            .lock()
            .map_err(|_| anyhow::anyhow!("library lock"))?;
        let mut next = library.clone();
        outcome.apply(&mut next)?;
        store.save(&next)?;
        *library = next;
        account.mark_initialized();
        account.save(&store.dir)?;
        Ok(())
    }

    /// One readiness line per provider (`AnimeWorld: live domain …`).
    pub async fn diagnostics(&self) -> Vec<String> {
        let registry = self.registry();
        futures_util::future::join_all(ProviderId::ALL.map(|id| {
            let registry = registry.clone();
            async move {
                registry.ready(id).await;
                format!("{id}: {}", registry.resolution(id).describe())
            }
        }))
        .await
    }

    /// The latest GitHub release when newer than this build and not dismissed
    /// with [`App::dismiss_update`]. Errors mean "nothing to announce".
    pub async fn check_update(&self) -> Result<Option<Release>> {
        let release = update::check().await?;
        let dismissed = self.config().dismissed_update;
        Ok(release.filter(|r| Some(&r.version) != dismissed.as_ref()))
    }
    /// Stop announcing one release version.
    pub fn dismiss_update(&self, version: &str) -> Result<()> {
        let mut config = self
            .0
            .settings
            .lock()
            .map_err(|_| anyhow::anyhow!("settings lock"))?;
        let mut next = config.clone();
        next.dismissed_update = Some(version.to_owned());
        if let Some(store) = &self.0.store {
            store.save_config(&next)?;
        }
        *config = next;
        Ok(())
    }

    fn sync_store(&self) -> Result<&Store> {
        if self.is_private() {
            bail!("Sync is disabled in private mode");
        }
        self.0
            .store
            .as_ref()
            .context("A persistent library is required for sync")
    }
    fn view<T>(&self, query: impl FnOnce(&Library) -> T) -> Result<T> {
        let library = self
            .0
            .library
            .lock()
            .map_err(|_| anyhow::anyhow!("library lock"))?;
        Ok(query(&library))
    }
    fn mutate<T>(&self, change: impl FnOnce(&mut Library) -> T) -> Result<T> {
        let mut library = self
            .0
            .library
            .lock()
            .map_err(|_| anyhow::anyhow!("library lock"))?;
        let mut next = library.clone();
        let result = change(&mut next);
        if let Some(store) = &self.0.store {
            store.save(&next)?;
        }
        *library = next;
        Ok(result)
    }
}

/// Completion rule shared by every player: the end of the stream, or 90% of it.
#[must_use]
pub fn playback_completed(position_seconds: f64, duration_seconds: f64, already: bool) -> bool {
    already || is_completed(position_seconds, duration_seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anime() -> Anime {
        serde_json::from_value(json!({
            "provider": "animeworld", "id": "1", "title": "Frieren",
            "page_url": "https://animeworld.ac/anime/1", "cover_url": "https://cdn/x.jpg",
            "aliases": ["Sousou no Frieren"], "genres": ["Adventure"], "episodes": 28,
        }))
        .expect("anime")
    }
    fn episode(n: &str) -> Episode {
        Episode {
            id: format!("ep-{n}"),
            number: n.into(),
            title: String::new(),
        }
    }
    fn open() -> (tempfile::TempDir, App) {
        let dir = tempfile::tempdir().expect("tempdir");
        let app = App::open(Some(dir.path().to_path_buf())).expect("app");
        (dir, app)
    }

    #[tokio::test]
    async fn library_survives_reopen_and_uses_one_lock_per_directory() {
        let (dir, app) = open();
        assert!(App::open(Some(dir.path().to_path_buf())).is_err());
        assert!(app.toggle_watchlist(&anime()).expect("toggle"));
        assert!(!app.toggle_watchlist(&anime()).expect("toggle"));
        assert!(app.toggle_watchlist(&anime()).expect("toggle"));
        app.record_progress(&anime(), &episode("1"), 120.0, 1400.0, false)
            .expect("progress");
        let snapshot = app.snapshot();
        assert_eq!(snapshot.watchlist, vec![anime()]);
        assert_eq!(snapshot.resume.len(), 1);
        assert_eq!(snapshot.resume[0].position_seconds, 120.0);
        assert_eq!(snapshot.history, vec![anime()]);
        app.mark_watched(&anime(), &episode("2"), true)
            .expect("watched");
        // Only the most recently touched episode can be a resume point.
        assert!(app.snapshot().resume.is_empty());
        drop(app);
        let app = App::open(Some(dir.path().to_path_buf())).expect("reopen");
        let snapshot = app.snapshot();
        assert_eq!(snapshot.watchlist, vec![anime()]);
        assert!(
            snapshot.resume.is_empty(),
            "the watched episode stays the latest one"
        );
        assert_eq!(app.watched(&anime()), ["2"]);
        assert_eq!(
            app.progress(&anime(), &episode("1"))
                .expect("progress")
                .position_seconds,
            120.0
        );
        assert!(!app.sync_enabled());
        assert!(app.telegram_sync().await.is_err());
    }

    #[tokio::test]
    async fn playback_request_resumes_unless_completed_or_restarted() {
        let (_dir, app) = open();
        let episodes = vec![episode("2"), episode("1")];
        let first = episode("1");
        // An offline stream keeps the provider (and the network) out of the test.
        let offline = Some(StreamInfo::new(
            "https://cache.example/ep1.mp4",
            "https://r",
        ));
        let saved = app
            .playback(
                &anime(),
                &first,
                offline.clone(),
                Some(episodes.clone()),
                false,
            )
            .await
            .expect("playback");
        assert_eq!(saved.resume, 0.0);
        assert!(!saved.completed);
        assert_eq!(saved.sequence.len(), 2);
        app.record_progress(&anime(), &episodes[1], 300.0, 1400.0, false)
            .expect("progress");
        let saved = app
            .playback(
                &anime(),
                &first,
                offline.clone(),
                Some(episodes.clone()),
                false,
            )
            .await
            .expect("playback");
        assert_eq!(saved.resume, 300.0);
        let restart = app
            .playback(&anime(), &first, offline.clone(), Some(episodes), true)
            .await
            .expect("playback");
        assert_eq!(restart.resume, 0.0);
        app.record_progress(&anime(), &episode("1"), 1400.0, 1400.0, true)
            .expect("progress");
        app.record_progress(&anime(), &episode("1"), 0.0, 0.0, false)
            .expect("progress");
        let watched_again = app
            .playback(&anime(), &first, offline, Some(vec![episode("1")]), false)
            .await
            .expect("playback");
        assert!(watched_again.completed);
        assert_eq!(watched_again.resume, 0.0, "watched episodes start over");
    }

    #[tokio::test]
    async fn offline_playback_skips_the_provider_and_hls_is_inferred() {
        let (_dir, app) = open();
        let offline = StreamInfo::new(
            "https://vixcloud.example/playlist/123?token=fixture",
            String::new(),
        );
        assert!(offline.hls);
        assert!(StreamInfo::new("https://cdn.example/MASTER.M3U8?x=1", "").hls);
        assert!(!StreamInfo::new("https://cdn.example/video.mp4", "").hls);
        let request = app
            .playback(
                &anime(),
                &episode("1"),
                Some(offline),
                Some(vec![episode("1")]),
                false,
            )
            .await
            .expect("offline playback");
        assert_eq!(request.sequence, vec![episode("1")]);
        assert_eq!(
            request.stream.url,
            "https://vixcloud.example/playlist/123?token=fixture"
        );
        assert_eq!(request.stream.referer, "");
    }

    #[tokio::test]
    async fn completed_and_private_progress_are_not_resume_points() {
        let (_dir, app) = open();
        app.record_progress(&anime(), &episode("1"), 120.0, 1400.0, false)
            .expect("progress");
        assert_eq!(app.snapshot().resume.len(), 1);
        app.record_progress(&anime(), &episode("1"), 1400.0, 1400.0, true)
            .expect("progress");
        app.record_progress(&anime(), &episode("1"), 0.0, 0.0, false)
            .expect("progress");
        assert!(app.snapshot().resume.is_empty());
        assert_eq!(app.watched(&anime()), ["1"]);
        let mut settings = app.settings();
        settings.private_mode = true;
        app.save_settings(settings).await.expect("private");
        app.record_progress(&anime(), &episode("2"), 30.0, 100.0, false)
            .expect("ignored");
        assert!(app.progress(&anime(), &episode("2")).is_none());
        app.stage_progress(&anime(), &episode("3"), 30.0, 100.0, false);
        app.flush_progress().expect("flush");
        assert!(
            app.progress(&anime(), &episode("3")).is_none(),
            "staged progress respects private mode"
        );
        app.mark_watched(&anime(), &episode("1"), false)
            .expect("unwatch");
        assert!(app.watched(&anime()).is_empty());
        assert!(
            app.telegram_connect("not-a-token", "")
                .await
                .expect_err("private mode")
                .to_string()
                .contains("private mode")
        );
    }

    #[test]
    fn staged_progress_is_written_once_on_flush() {
        let (dir, app) = open();
        app.stage_progress(&anime(), &episode("4"), 10.0, 100.0, false);
        app.stage_progress(&anime(), &episode("4"), 20.0, 100.0, false);
        assert!(
            app.progress(&anime(), &episode("4")).is_none(),
            "nothing written yet"
        );
        app.flush_progress().expect("flush");
        app.flush_progress().expect("second flush is a no-op");
        let saved = app.progress(&anime(), &episode("4")).expect("staged");
        assert_eq!(saved.position_seconds, 20.0);
        let on_disk: Library = serde_json::from_slice(
            &std::fs::read(dir.path().join("library.json")).expect("library.json"),
        )
        .expect("json");
        assert_eq!(on_disk.history.len(), 1);
        assert_eq!(on_disk.history[0].last_episode, "4");
    }

    #[test]
    fn failed_save_does_not_change_in_memory_library() {
        let (dir, app) = open();
        std::fs::create_dir(dir.path().join("library.json")).expect("block library.json");
        assert!(app.toggle_watchlist(&anime()).is_err());
        assert!(app.snapshot().watchlist.is_empty());
    }

    #[tokio::test]
    async fn settings_validate_mirrors_and_keep_tui_only_fields() {
        let (dir, app) = open();
        let mut settings = app.settings();
        settings.animeworld_url = "file:///etc/passwd".into();
        assert!(app.save_settings(settings).await.is_err());
        let mut settings = app.settings();
        settings.animeworld_domains = vec!["http://insecure.example".into()];
        assert!(app.save_settings(settings).await.is_err());
        let mut settings = app.settings();
        settings.player = "  ".into();
        assert!(app.save_settings(settings.clone()).await.is_err());
        settings.player = " vlc ".into();
        settings.preferred_audio = Some("it-IT".into());
        settings.autoplay_next = true;
        settings.animeworld_url = " https://mirror.example/ ".into();
        app.save_settings(settings).await.expect("valid settings");
        let stored = app.config();
        assert_eq!(stored.player, "vlc");
        assert_eq!(stored.preferred_audio.as_deref(), Some("ita"));
        assert!(stored.autoplay_next);
        assert_eq!(stored.animeworld_url, "https://mirror.example/");
        assert!(stored.mouse, "TUI-only settings survive GUI saves");
        let text = std::fs::read_to_string(dir.path().join("config.toml")).expect("config.toml");
        assert!(text.contains("autoplay_next = true"));
        // An older config.toml without the new keys still loads.
        let legacy = dir.path().join("legacy");
        std::fs::create_dir(&legacy).expect("legacy dir");
        std::fs::write(
            legacy.join("config.toml"),
            "private = false\npreferred_audio = \"eng\"\n",
        )
        .expect("legacy config");
        let legacy = App::open(Some(legacy)).expect("legacy app");
        assert_eq!(legacy.config().preferred_audio.as_deref(), Some("eng"));
        assert!(!legacy.config().autoplay_next);
        assert_eq!(
            legacy.settings().download_dir,
            Config::default().download_dir
        );
    }

    #[tokio::test]
    async fn telegram_requires_persistence_and_dismissed_updates_stay_quiet() {
        let app = App::ephemeral().expect("ephemeral");
        assert!(app.telegram_status().is_none());
        assert!(app.telegram_sync().await.is_err());
        assert!(app.telegram_connect("not-a-token", "").await.is_err());
        assert!(!app.is_persistent());
        app.dismiss_update("9.9.9").expect("dismiss");
        assert_eq!(app.config().dismissed_update.as_deref(), Some("9.9.9"));
        let (_dir, app) = open();
        app.dismiss_update("9.9.9").expect("dismiss");
        let text = std::fs::read_to_string(app.directory().expect("dir").join("config.toml"))
            .expect("config.toml");
        assert!(text.contains("dismissed_update = \"9.9.9\""));
    }

    #[test]
    fn next_episode_skips_watched_ones() {
        let episodes = vec![episode("1"), episode("2"), episode("3")];
        assert_eq!(next_episode(&episodes, &[]).expect("first").number, "1");
        assert_eq!(
            next_episode(&episodes, &["1".into(), "2".into()])
                .expect("third")
                .number,
            "3"
        );
        assert_eq!(
            next_episode(&episodes, &["1".into(), "2".into(), "3".into()])
                .expect("fallback")
                .number,
            "1"
        );
        assert!(next_episode(&[], &[]).is_none());
    }

    #[test]
    fn download_metadata_round_trips_through_the_legacy_format() {
        let metadata = DownloadMetadata {
            anime: anime(),
            episode: Episode {
                id: "ep-1".into(),
                number: "1".into(),
                title: "Departure".into(),
            },
            referer: "https://player.example/embed/1".into(),
            language: "en".into(),
        };
        let bytes = metadata.encode().expect("encode");
        let text = String::from_utf8(bytes.clone()).expect("utf8");
        assert!(text.contains(r#""provider":"ANIME_WORLD""#), "{text}");
        assert!(text.contains(r#""pageUrl":"https://animeworld.ac/anime/1""#));
        assert_eq!(DownloadMetadata::decode(&bytes).expect("decode"), metadata);
        assert_eq!(metadata.key(), "ANIME_WORLD:1:ep-1");
        // Written by the first releases: uppercase provider, camelCase, missing title.
        let legacy = br#"{"anime":{"provider":"ANIME_UNITY","id":"42","title":"Legacy","aliases":[],"synopsis":"","year":"","kind":"TV","status":"","score":"","episodes":12,"dub":false,"genres":[],"pageUrl":"","coverUrl":""},"episode":{"id":"e","number":"3"},"referer":"https://r","language":"it"}"#;
        let decoded = DownloadMetadata::decode(legacy).expect("legacy decode");
        assert_eq!(decoded.anime.provider, ProviderId::AnimeUnity);
        assert_eq!(decoded.anime.cover_url, "");
        assert_eq!(decoded.episode.title, "");
        assert_eq!(decoded.referer, "https://r");
        assert!(DownloadMetadata::decode(b"{}").is_err());
        assert!(DownloadMetadata::decode(b"not json").is_err());
        assert!(
            DownloadMetadata::decode(
                br#"{"anime":{"provider":"unknown"},"episode":{"id":"e","number":"1"}}"#
            )
            .is_err(),
            "unknown providers are rejected instead of guessed"
        );
    }
}
