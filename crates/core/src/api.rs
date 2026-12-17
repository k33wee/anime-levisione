//! Blocking mobile facade over [`crate::service::App`]. Call on an I/O
//! dispatcher, never the UI thread: every network method blocks until the
//! shared core answers. The same library, providers, sync and rules as the
//! desktop clients; only the player (Media3) and downloads (Media3) stay in
//! Kotlin.

use std::{path::PathBuf, sync::Arc};

use anyhow::Context;
use uniffi::Object;

use crate::{
    diagnostics,
    model::{Anime, Episode},
    service::{
        App, AppSettings, DownloadMetadata, LibrarySnapshot, PlaybackRequest, StreamInfo,
        TitleDetails,
    },
    update::Release,
};

#[derive(uniffi::Error, Debug)]
#[uniffi(flat_error)]
pub enum ApiError {
    Failure { message: String },
}
impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        diagnostics::record(diagnostics::DiagnosticEvent::Error {
            failure: diagnostics::failure(&error),
            detail: diagnostics::safe_detail(&error),
        });
        Self::Failure {
            message: format!("{error:#}"),
        }
    }
}
impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failure { message } => f.write_str(message),
        }
    }
}
impl std::error::Error for ApiError {}
pub type ApiResult<T> = std::result::Result<T, ApiError>;

/// The shared core behind the Android app. One instance per process holds the
/// library lock; `new()` keeps everything in memory.
#[derive(Object)]
pub struct AnimeLib {
    runtime: tokio::runtime::Runtime,
    app: Arc<App>,
}
#[uniffi::export]
impl AnimeLib {
    #[uniffi::constructor]
    pub fn new() -> ApiResult<Self> {
        Self::build(App::ephemeral())
    }
    #[uniffi::constructor]
    pub fn with_library(dir: String) -> ApiResult<Self> {
        Self::build(App::open(Some(PathBuf::from(dir))))
    }

    /// Empty query lists latest releases; failures in one provider don't hide the others.
    pub fn search(&self, query: String) -> ApiResult<Vec<Anime>> {
        Ok(self.runtime.block_on(self.app.search(&query))?)
    }
    /// Watchlist, resume points, history and recent searches in one call.
    pub fn snapshot(&self) -> ApiResult<LibrarySnapshot> {
        Ok(self.app.snapshot())
    }
    /// Details and episodes with the watched markers.
    pub fn title(&self, anime: &Anime) -> ApiResult<TitleDetails> {
        Ok(self.runtime.block_on(self.app.title(anime))?)
    }
    /// Resolve the playable stream of one episode.
    pub fn stream(&self, anime: &Anime, episode: &Episode) -> ApiResult<StreamInfo> {
        Ok(self.runtime.block_on(self.app.stream(anime, episode))?)
    }
    /// Everything Media3 needs for `episode`: stream (or the completed download
    /// in `offline`), resume position and the episode sequence.
    pub fn playback(
        &self,
        anime: &Anime,
        episode: &Episode,
        offline: Option<StreamInfo>,
        sequence: Option<Vec<Episode>>,
        restart: bool,
    ) -> ApiResult<PlaybackRequest> {
        Ok(self.runtime.block_on(
            self.app
                .playback(anime, episode, offline, sequence, restart),
        )?)
    }
    /// Returns the new state: `true` when added.
    pub fn toggle_watchlist(&self, anime: &Anime) -> ApiResult<bool> {
        Ok(self.app.toggle_watchlist(anime)?)
    }
    /// Numbers of the watched episodes of `anime` (local, no network).
    pub fn watched(&self, anime: &Anime) -> ApiResult<Vec<String>> {
        Ok(self.app.watched(anime))
    }
    /// Returns the updated watched episode numbers of the title.
    pub fn mark_watched(
        &self,
        anime: &Anime,
        episode: &Episode,
        watched: bool,
    ) -> ApiResult<Vec<String>> {
        Ok(self.app.mark_watched(anime, episode, watched)?)
    }
    pub fn record_progress(
        &self,
        anime: &Anime,
        episode: &Episode,
        position_seconds: f64,
        duration_seconds: f64,
        completed: bool,
    ) -> ApiResult<()> {
        Ok(self.app.record_progress(
            anime,
            episode,
            position_seconds,
            duration_seconds,
            completed,
        )?)
    }
    pub fn settings(&self) -> ApiResult<AppSettings> {
        Ok(self.app.settings())
    }
    pub fn save_settings(&self, settings: AppSettings) -> ApiResult<()> {
        Ok(self
            .runtime
            .block_on(self.app.save_settings(settings))
            .map(|_| ())?)
    }
    /// Refresh covers of saved titles that have none or one from a dead host
    /// (a few provider requests; call once after opening the library).
    pub fn heal_artwork(&self) -> ApiResult<u32> {
        Ok(u32::try_from(self.runtime.block_on(self.app.heal_artwork())).unwrap_or(u32::MAX))
    }
    /// Whether a resolved URL is an HLS playlist rather than a progressive
    /// file (`.m3u8` or a `/playlist/` path, case-insensitive).
    pub fn is_hls_url(&self, url: String) -> ApiResult<bool> {
        let parsed = url::Url::parse(&url).context("Invalid stream URL")?;
        Ok(crate::provider::is_hls_url(&parsed))
    }
    /// One readiness line per provider.
    pub fn diagnostics(&self) -> ApiResult<Vec<String>> {
        Ok(self.runtime.block_on(self.app.diagnostics()))
    }
    /// `None` until a bot is connected.
    pub fn telegram_status(&self) -> ApiResult<Option<String>> {
        Ok(self.app.telegram_status())
    }
    /// Whether automatic and manual syncs may run right now.
    pub fn sync_enabled(&self) -> ApiResult<bool> {
        Ok(self.app.sync_enabled())
    }
    /// Connect any device using the dedicated `@BotFather` bot token.
    pub fn telegram_connect(&self, token: String, chat_id: String) -> ApiResult<String> {
        Ok(self
            .runtime
            .block_on(self.app.telegram_connect(&token, &chat_id))?)
    }
    /// Disconnect locally; local and Telegram libraries are unchanged.
    pub fn telegram_disconnect(&self) -> ApiResult<()> {
        Ok(self.runtime.block_on(self.app.telegram_disconnect())?)
    }
    /// Two-way merge with the pinned Telegram document.
    pub fn telegram_sync(&self) -> ApiResult<()> {
        Ok(self.runtime.block_on(self.app.telegram_sync())?)
    }
    /// The latest GitHub release when newer than this build and not dismissed.
    pub fn latest_release(&self) -> ApiResult<Option<Release>> {
        Ok(self.runtime.block_on(self.app.check_update())?)
    }
    pub fn dismiss_update(&self, version: String) -> ApiResult<()> {
        Ok(self.app.dismiss_update(&version)?)
    }
}

impl AnimeLib {
    fn build(app: anyhow::Result<App>) -> ApiResult<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(anyhow::Error::from)?;
        Ok(Self {
            runtime,
            app: Arc::new(app?),
        })
    }
}

/// Bytes Media3 stores with a download: the library records and the referer.
#[uniffi::export]
pub fn encode_download_metadata(metadata: &DownloadMetadata) -> ApiResult<Vec<u8>> {
    Ok(metadata.encode()?)
}
#[uniffi::export]
pub fn parse_download_metadata(bytes: Vec<u8>) -> ApiResult<DownloadMetadata> {
    Ok(DownloadMetadata::decode(&bytes)?)
}
/// Stable Media3 download id of an episode (`ANIME_WORLD:<title>:<episode>`).
#[uniffi::export]
pub fn episode_key(anime: &Anime, episode: &Episode) -> String {
    crate::service::episode_key(anime, episode)
}
/// The watched rule shared with the desktop players: the stream ended or 90% played.
#[uniffi::export]
pub fn playback_completed(position_seconds: f64, duration_seconds: f64, already: bool) -> bool {
    crate::service::playback_completed(position_seconds, duration_seconds, already)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use serde_json::json;

    fn anime() -> Anime {
        serde_json::from_value(json!({"provider": "animeworld", "id": "1", "title": "Frieren"}))
            .expect("anime")
    }
    fn episode(n: &str) -> Episode {
        Episode {
            id: format!("ep-{n}"),
            number: n.into(),
            title: String::new(),
        }
    }

    #[test]
    fn library_survives_reopen_and_uses_one_lock_per_directory() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().to_string_lossy().to_string();
        let lib = AnimeLib::with_library(path.clone())?;
        assert!(AnimeLib::with_library(path.clone()).is_err());
        assert!(lib.toggle_watchlist(&anime())?);
        assert!(!lib.toggle_watchlist(&anime())?);
        assert!(lib.toggle_watchlist(&anime())?);
        lib.record_progress(&anime(), &episode("1"), 120.0, 1400.0, false)?;
        drop(lib);
        let lib = AnimeLib::with_library(path)?;
        let snapshot = lib.snapshot()?;
        assert_eq!(snapshot.watchlist, vec![anime()]);
        assert_eq!(snapshot.resume[0].position_seconds, 120.0);
        Ok(())
    }

    #[test]
    fn completed_and_private_progress_are_not_resume_points() -> Result<()> {
        let lib = AnimeLib::new()?;
        lib.record_progress(&anime(), &episode("1"), 120.0, 1400.0, false)?;
        assert_eq!(lib.snapshot()?.resume.len(), 1);
        lib.record_progress(&anime(), &episode("1"), 1400.0, 1400.0, true)?;
        lib.record_progress(&anime(), &episode("1"), 0.0, 0.0, false)?;
        assert!(lib.snapshot()?.resume.is_empty());
        let mut settings = lib.settings()?;
        settings.private_mode = true;
        lib.save_settings(settings)?;
        lib.record_progress(&anime(), &episode("2"), 30.0, 100.0, false)?;
        assert!(!lib.sync_enabled()?);
        assert!(lib.telegram_sync().is_err());
        Ok(())
    }

    #[test]
    fn stream_info_flags_extensionless_hls_playlists() {
        assert!(StreamInfo::new("https://vixcloud.example/playlist/123?token=x", "").hls);
        assert!(StreamInfo::new("https://cdn.example/MASTER.M3U8?x=1", "").hls);
        assert!(!StreamInfo::new("https://cdn.example/video.mp4", "").hls);
        assert!(!StreamInfo::new("file:///tmp/clip.mp4", "").hls);
    }

    #[tokio::test]
    async fn offline_playback_request_keeps_sequence_and_resume_rules() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let app = App::open(Some(dir.path().to_path_buf()))?;
        let offline = StreamInfo::new("https://cache.example/playlist/1", "https://r");
        let request = app
            .playback(
                &anime(),
                &episode("1"),
                Some(offline.clone()),
                Some(vec![episode("1"), episode("2")]),
                false,
            )
            .await?;
        assert_eq!(request.stream, offline);
        assert_eq!(request.sequence.len(), 2);
        assert_eq!(request.resume, 0.0);
        Ok(())
    }

    #[test]
    fn download_metadata_round_trips_through_ffi() -> Result<()> {
        let metadata = DownloadMetadata {
            anime: anime(),
            episode: episode("1"),
            referer: "https://r".into(),
            language: "it".into(),
        };
        let bytes = encode_download_metadata(&metadata)?;
        assert_eq!(parse_download_metadata(bytes)?, metadata);
        assert_eq!(episode_key(&anime(), &episode("1")), "ANIME_WORLD:1:ep-1");
        assert!(playback_completed(1260.0, 1400.0, false));
        assert!(playback_completed(0.0, 0.0, true));
        assert!(!playback_completed(10.0, 0.0, false));
        Ok(())
    }
}
