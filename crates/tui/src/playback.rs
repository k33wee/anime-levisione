//! Adapter over the shared player engine in `anime-levisione-core`: the TUI
//! receives [`PlaybackEvent`]s as its own [`Message`]s and answers audio
//! prompts from its modal picker.

use anime_levisione_core::playback::BoxFuture;
use anyhow::{Context, anyhow};
use tokio::sync::mpsc;

use crate::events::{AudioTarget, Message};

pub use anime_levisione_core::playback::{
    AudioChoice, AudioPrompt, DownloadJob, DownloadRequest, EventSink, OfflineEpisode, PlayJob,
    PlayRequest, PlaybackEvent, destination, download, download_directory, download_episode,
    is_mpv, is_vlc, play, play_episode, safe_name, scan_offline, supports_audio_choice,
};
// Kept for player-side call sites that refer to `playback::Media`.
pub use anime_levisione_core::provider::Media;

/// Translate engine events into the TUI's message enum.
impl From<PlaybackEvent> for Message {
    fn from(event: PlaybackEvent) -> Self {
        match event {
            PlaybackEvent::DomainMoved { provider, url } => Message::DomainMoved { provider, url },
            PlaybackEvent::Started {
                request_id,
                audio,
                warning,
            } => Message::PlaybackStarted {
                request_id,
                audio,
                warning,
            },
            PlaybackEvent::Progress(report) => Message::Progress {
                anime: report.anime,
                progress: report.progress,
            },
            PlaybackEvent::Ended { request_id, error } => Message::PlaybackEnded {
                request_id,
                result: error.map_or(Ok(()), Err),
            },
            PlaybackEvent::DownloadStarted { request_id, path } => {
                Message::DownloadStarted { request_id, path }
            }
            PlaybackEvent::DownloadProgress {
                request_id,
                bytes,
                total,
                speed,
            } => Message::DownloadProgress {
                request_id,
                bytes,
                total,
                speed,
            },
            PlaybackEvent::DownloadEnded {
                request_id,
                path,
                error,
            } => Message::DownloadEnded {
                request_id,
                result: error.map_or(Ok(path.unwrap_or_default()), Err),
            },
            PlaybackEvent::Notice { text, error } => Message::Notice { text, error },
        }
    }
}

/// Engine sink that forwards every event to the TUI event loop.
pub fn sink(tx: mpsc::UnboundedSender<Message>) -> EventSink {
    EventSink::new(move |event| {
        let _ = tx.send(event.into());
    })
}

/// Answers the engine's audio prompts with the TUI modal (`Message::ChooseAudio`).
/// `Err` when the loop is gone or the prompt was dismissed.
pub fn audio_chooser(
    tx: &mpsc::UnboundedSender<Message>,
) -> impl Fn(AudioPrompt) -> BoxFuture<anyhow::Result<Option<anime_levisione_core::audio::AudioTrack>>>
+ Send
+ Sync {
    move |prompt| {
        let tx = tx.clone();
        Box::pin(async move {
            let closed_message = match prompt.target {
                AudioTarget::Playback => "Audio selection UI closed",
                AudioTarget::Download => "Download UI closed",
            };
            let cancel_message = match prompt.target {
                AudioTarget::Playback => "Audio selection cancelled",
                AudioTarget::Download => "Download cancelled before choosing an audio language",
            };
            let (reply, receive) = tokio::sync::oneshot::channel();
            tx.send(Message::ChooseAudio {
                target: prompt.target,
                request_id: prompt.request_id,
                tracks: prompt.tracks,
                reply,
            })
            .map_err(|_| anyhow!(closed_message))?;
            let track = receive
                .await
                .context(cancel_message)?
                .context(cancel_message)?;
            Ok(Some(track))
        })
    }
}
