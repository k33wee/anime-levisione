//! Messages emitted by background tasks into the TUI event loop.

use anime_levisione_core::audio::AudioTrack;
use anime_levisione_core::model::{Anime, Episode, ProviderId};
use anime_levisione_core::store::Progress;
use anime_levisione_core::sync::{Account, Outcome};
use tokio::sync::oneshot;

use crate::playback::OfflineEpisode;

/// Which background job is waiting for an audio-language choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioTarget {
    Playback,
    Download,
}

/// Asynchronous messages delivered from background tasks to [`crate::app::App`].
pub enum Message {
    /// A provider rotated to a new domain mid-run; the UI refreshes the shown
    /// URL and the triggering request is retried on the live domain.
    DomainMoved {
        provider: ProviderId,
        url: String,
    },
    /// The background release check found a version newer than this build.
    UpdateAvailable {
        version: String,
        url: String,
    },
    Synced(Result<Outcome, String>),
    Login(Result<Account, String>),
    Catalog {
        generation: u64,
        provider: ProviderId,
        result: Result<Vec<Anime>, String>,
    },
    Episodes {
        key: String,
        result: Result<(Anime, Vec<Episode>), String>,
    },
    Offline(Result<Vec<OfflineEpisode>, String>),
    /// Ask the user to pick an audio track before starting playback or a download.
    ChooseAudio {
        target: AudioTarget,
        request_id: u64,
        tracks: Vec<AudioTrack>,
        reply: oneshot::Sender<Option<AudioTrack>>,
    },
    PlaybackStarted {
        request_id: u64,
        audio: Option<String>,
        warning: Option<String>,
    },
    Progress {
        anime: Anime,
        progress: Progress,
    },
    PlaybackEnded {
        request_id: u64,
        result: Result<(), String>,
    },
    DownloadStarted {
        request_id: u64,
        path: String,
    },
    /// Periodic ffmpeg download telemetry: bytes on disk, an estimated total
    /// size, and the current write speed in bytes per second.
    DownloadProgress {
        request_id: u64,
        bytes: u64,
        total: Option<u64>,
        speed: Option<u64>,
    },
    DownloadEnded {
        request_id: u64,
        result: Result<String, String>,
    },
    /// Non-modal status text for background tasks (e.g. download fallbacks).
    Notice {
        text: String,
        error: bool,
    },
}
