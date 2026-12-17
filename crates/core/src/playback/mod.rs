//! Player-agnostic desktop playback engine shared by the TUI and the desktop
//! GUI: episode resolution with audio-version selection, mpv/VLC process
//! control, ffmpeg downloads and the offline library. UIs receive
//! [`PlaybackEvent`]s through an [`EventSink`] and answer audio prompts
//! through an [`AudioChooser`].

mod download;
mod hls;
mod offline;
mod player;

pub use hls::trim_master;

use std::{future::Future, pin::Pin, sync::Arc};

use anyhow::{Context, Result};
use serde::Serialize;
use tokio::sync::mpsc;

pub use download::{DownloadRequest, download};
pub use offline::{OfflineEpisode, destination, download_directory, safe_name, scan_offline};
pub use player::{
    PlayRequest, WATCHED_RATIO, is_completed, is_mpv, is_vlc, play, resume_position,
    supports_audio_choice,
};

use crate::{
    audio::{self, AudioTrack, MediaProbe},
    diagnostics::{self, DiagnosticOperation},
    media_error::MediaError,
    model::{self, Anime, Episode},
    provider::{Media, Registry, Stream, http::USER_AGENT},
    store::{Config, Progress},
};

/// Which pending job an audio prompt belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioTarget {
    Playback,
    Download,
}

/// Events emitted by the engine; every UI maps them onto its own messages.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PlaybackEvent {
    /// A provider rotated to a new domain mid-run. The triggering request was
    /// already retried on the live domain.
    DomainMoved {
        provider: model::ProviderId,
        url: String,
    },
    Started {
        request_id: u64,
        audio: Option<String>,
        warning: Option<String>,
    },
    /// Position report from the player, throttled to about one every 2 s and
    /// always delivered once more when the player exits.
    Progress(Box<PlayerProgress>),
    /// The player exited; `error` is `None` when the episode played.
    Ended {
        request_id: u64,
        error: Option<String>,
    },
    DownloadStarted {
        request_id: u64,
        path: String,
    },
    /// ffmpeg telemetry: bytes on disk, estimated total size, write speed.
    DownloadProgress {
        request_id: u64,
        bytes: u64,
        total: Option<u64>,
        speed: Option<u64>,
    },
    /// `path` is the saved file on success.
    DownloadEnded {
        request_id: u64,
        path: Option<String>,
        error: Option<String>,
    },
    /// Non-modal status text for background work (e.g. download fallbacks).
    Notice {
        text: String,
        error: bool,
    },
}

/// One player position report ([`PlaybackEvent::Progress`]).
#[derive(Debug, Clone, Serialize)]
pub struct PlayerProgress {
    pub anime: Anime,
    pub progress: Progress,
}

/// Cloneable destination for [`PlaybackEvent`]s.
#[derive(Clone)]
pub struct EventSink(Arc<dyn Fn(PlaybackEvent) + Send + Sync>);

impl EventSink {
    pub fn new(sink: impl Fn(PlaybackEvent) + Send + Sync + 'static) -> Self {
        Self(Arc::new(sink))
    }
    pub fn send(&self, event: PlaybackEvent) {
        (self.0)(event);
    }
}
impl From<mpsc::UnboundedSender<PlaybackEvent>> for EventSink {
    fn from(tx: mpsc::UnboundedSender<PlaybackEvent>) -> Self {
        Self::new(move |event| {
            let _ = tx.send(event);
        })
    }
}
impl std::fmt::Debug for EventSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EventSink")
    }
}

/// What the engine knows about the audio of a stream; a UI asks the user to
/// pick one of `tracks` and answers through the [`AudioChooser`] future.
#[derive(Debug, Clone, Serialize)]
pub struct AudioPrompt {
    pub target: AudioTarget,
    pub request_id: u64,
    pub tracks: Vec<AudioTrack>,
}

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Resolves to `Ok(Some(track))` for an explicit choice, `Ok(None)` to let the
/// player decide, and `Err` when the user cancelled or the UI went away.
pub type AudioChooser<'a> =
    &'a (dyn Fn(AudioPrompt) -> BoxFuture<Result<Option<AudioTrack>>> + Send + Sync);

/// Automatic selection policy for an audio track, consulted before prompting.
#[derive(Clone, Copy)]
pub struct AudioChoice<'a> {
    pub target: AudioTarget,
    pub request_id: u64,
    /// Language code tried first (`preferred_audio` in config.toml).
    pub preferred: Option<&'a str>,
    /// Always ask, even when the preferred language is available.
    pub force_pick: bool,
}

/// Select an audio track: auto-selects when `preferred` matches (unless
/// `force_pick` is set), bypasses single-track streams, or asks the UI.
pub async fn choose_audio(
    choice: AudioChoice<'_>,
    tracks: Vec<AudioTrack>,
    chooser: AudioChooser<'_>,
) -> Result<Option<AudioTrack>> {
    if tracks.len() <= 1 {
        return Ok(None);
    }
    if !choice.force_pick
        && let Some(preferred) = choice.preferred
        && let Some(matched) = audio::match_preferred(&tracks, preferred)
    {
        return Ok(Some(matched));
    }
    chooser(AudioPrompt {
        target: choice.target,
        request_id: choice.request_id,
        tracks,
    })
    .await
}

fn report_relocation(provider: model::ProviderId, relocated: Option<String>, sink: &EventSink) {
    if let Some(url) = relocated {
        sink.send(PlaybackEvent::DomainMoved { provider, url });
    }
}

async fn resolve_media(
    registry: &Registry,
    anime: &Anime,
    episode: &Episode,
    sink: &EventSink,
) -> Result<Media> {
    let call = registry.resolve(anime, episode).await?;
    report_relocation(anime.provider, call.relocated, sink);
    Ok(Media::Remote(call.value))
}

/// An episode plus its alternative audio versions (AnimeUnity lists one video
/// per language); `episode` itself always comes first.
#[derive(Debug, Clone)]
pub struct EpisodeTarget<'a> {
    pub anime: &'a Anime,
    pub episode: Episode,
    pub variants: &'a [Episode],
    /// A file already on disk; skips the provider when set.
    pub local: Option<Media>,
}

/// Stream plus the audio decisions taken before handing it to a player.
#[derive(Debug, Clone)]
pub struct ResolvedEpisode {
    /// The episode that actually plays: a chosen audio version, if there was a choice.
    pub episode: Episode,
    pub media: Media,
    pub audio: Option<AudioTrack>,
    /// Best-effort container duration (download size estimates).
    pub duration: Option<f64>,
    /// Why the audio prober could not run; playback continues without a picker.
    pub audio_warning: Option<String>,
}

async fn choose_variant(
    registry: &Registry,
    anime: &Anime,
    variants: &[Episode],
    choice: AudioChoice<'_>,
    chooser: AudioChooser<'_>,
    sink: &EventSink,
) -> Result<(Episode, Media)> {
    let resolved: Vec<(Episode, Media)> =
        futures_util::future::join_all(variants.iter().map(|variant| async move {
            resolve_media(registry, anime, variant, sink)
                .await
                .ok()
                .map(|media| (variant.clone(), media))
        }))
        .await
        .into_iter()
        .flatten()
        .collect();
    pick_variant(resolved, choice, chooser).await
}

/// Audio versions are offered as tracks; the first resolved one is the default.
async fn pick_variant(
    mut resolved: Vec<(Episode, Media)>,
    choice: AudioChoice<'_>,
    chooser: AudioChooser<'_>,
) -> Result<(Episode, Media)> {
    if resolved.len() <= 1 {
        return resolved
            .into_iter()
            .next()
            .context("Provider returned no playable version");
    }
    let tracks: Vec<AudioTrack> = resolved
        .iter()
        .enumerate()
        .map(|(index, (variant, _))| AudioTrack {
            language: model::variant_language(variant).map(str::to_owned),
            label: variant.title.clone(),
            index,
            default: index == 0,
        })
        .collect();
    let chosen = choose_audio(choice, tracks, chooser)
        .await?
        .map_or(0, |track| track.index);
    Ok(resolved.swap_remove(chosen.min(resolved.len() - 1)))
}

struct PreparedMedia {
    media: Media,
    tracks: Vec<AudioTrack>,
    duration: Option<f64>,
    warning: Option<String>,
}

/// Probe the audio once, refreshing signed URLs once when the probe hits a
/// known transport failure (expired link, 5xx). A failing probe never blocks
/// playback: it only disables the picker for that stream.
async fn prepare_audio<Refresh, RefreshFuture, Probe, ProbeFuture>(
    mut media: Media,
    refresh: Refresh,
    mut probe: Probe,
) -> PreparedMedia
where
    Refresh: FnOnce() -> RefreshFuture,
    RefreshFuture: Future<Output = Result<Media>>,
    Probe: FnMut(Media) -> ProbeFuture,
    ProbeFuture: Future<Output = Result<MediaProbe>>,
{
    let mut result = probe(media.clone()).await;
    if matches!(media, Media::Remote(_))
        && result
            .as_ref()
            .err()
            .and_then(|e| e.downcast_ref::<MediaError>())
            .is_some_and(MediaError::retryable)
    {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        if let Ok(fresh) = refresh().await {
            media = fresh;
            result = probe(media.clone()).await;
        }
    }
    match result {
        Ok(probe) => PreparedMedia {
            media,
            tracks: probe.tracks,
            duration: probe.duration,
            warning: None,
        },
        Err(error) => PreparedMedia {
            media,
            tracks: Vec::new(),
            duration: None,
            warning: Some(format!("{error:#}")),
        },
    }
}

/// Resolve `target` to a playable stream and settle its audio track, for
/// playback or for downloading (`choice.target`).
pub async fn resolve_episode_media(
    registry: &Registry,
    config: &Config,
    target: EpisodeTarget<'_>,
    choice: AudioChoice<'_>,
    chooser: AudioChooser<'_>,
    sink: &EventSink,
) -> Result<ResolvedEpisode> {
    let EpisodeTarget {
        anime,
        mut episode,
        variants,
        local,
    } = target;
    let offline = local.is_some();
    let picked = match &local {
        Some(_) => None,
        None if variants.len() > 1 => {
            Some(choose_variant(registry, anime, variants, choice, chooser, sink).await?)
        }
        None => None,
    };
    let media = match picked {
        Some((chosen, media)) => {
            episode = chosen;
            media
        }
        None => match local {
            Some(media) => media,
            None => resolve_media(registry, anime, &episode, sink).await?,
        },
    };
    if choice.target == AudioTarget::Download {
        let destination = destination(config, anime, &episode);
        if destination.exists() {
            anyhow::bail!("Already downloaded: {}", destination.display());
        }
        sink.send(PlaybackEvent::DownloadStarted {
            request_id: choice.request_id,
            path: destination.display().to_string(),
        });
    }
    let skip_probe = (!offline && variants.len() > 1)
        || (choice.target == AudioTarget::Playback && !supports_audio_choice(config));
    let prepared = if skip_probe {
        PreparedMedia {
            media,
            tracks: Vec::new(),
            duration: None,
            warning: None,
        }
    } else {
        prepare_audio(
            media,
            || resolve_media(registry, anime, &episode, sink),
            |media| async move {
                diagnostics::observe(
                    DiagnosticOperation::AudioProbe,
                    None,
                    audio::probe_media(&media),
                )
                .await
            },
        )
        .await
    };
    let audio = choose_audio(choice, prepared.tracks, chooser).await?;
    let duration = match (choice.target, prepared.duration) {
        (AudioTarget::Download, None) => audio::duration(&prepared.media).await.ok(),
        (_, existing) => existing,
    };
    Ok(ResolvedEpisode {
        episode,
        media: prepared.media,
        audio,
        duration,
        audio_warning: prepared.warning,
    })
}

/// Everything needed to start one episode in the external player.
#[derive(Debug, Clone)]
pub struct PlayJob {
    pub anime: Anime,
    pub episode: Episode,
    /// The episode plus its alternative audio versions, in preference order.
    pub variants: Vec<Episode>,
    /// A downloaded file, when the episode is available offline.
    pub local: Option<Media>,
    /// Where to start, from [`resume_position`].
    pub resume: f64,
}

/// Everything needed to download one episode.
#[derive(Debug, Clone)]
pub struct DownloadJob {
    pub anime: Anime,
    pub episode: Episode,
    pub variants: Vec<Episode>,
}

/// Resolve, pick the audio and run the player. Always reports one
/// [`PlaybackEvent::Ended`]; aborting the future kills the player.
pub async fn play_episode(
    registry: Registry,
    config: &Config,
    job: PlayJob,
    choice: AudioChoice<'_>,
    chooser: AudioChooser<'_>,
    sink: EventSink,
) {
    let request_id = choice.request_id;
    let mut diagnostic =
        diagnostics::Operation::new(DiagnosticOperation::Playback, Some(job.anime.provider));
    let result = async {
        let PlayJob {
            anime,
            episode,
            variants,
            local,
            resume,
        } = &job;
        let target = EpisodeTarget {
            anime,
            episode: episode.clone(),
            variants,
            local: local.clone(),
        };
        let resolved =
            resolve_episode_media(&registry, config, target, choice, chooser, &sink).await?;
        play(
            config.clone(),
            PlayRequest {
                id: request_id,
                media: resolved.media,
                anime: job.anime.clone(),
                episode: resolved.episode,
                resume: *resume,
                audio: resolved.audio,
                audio_warning: resolved.audio_warning,
            },
            sink.clone(),
        )
        .await
    }
    .await;
    diagnostic.finish(&result);
    sink.send(PlaybackEvent::Ended {
        request_id,
        error: result.err().map(|e| format!("{e:#}")),
    });
}

/// Resolve, pick the audio and download with ffmpeg. Always reports one
/// [`PlaybackEvent::DownloadEnded`]; aborting the future kills ffmpeg.
pub async fn download_episode(
    registry: Registry,
    config: &Config,
    job: DownloadJob,
    choice: AudioChoice<'_>,
    chooser: AudioChooser<'_>,
    sink: EventSink,
) {
    let request_id = choice.request_id;
    let mut diagnostic =
        diagnostics::Operation::new(DiagnosticOperation::Download, Some(job.anime.provider));
    let result = async {
        let DownloadJob {
            anime,
            episode,
            variants,
        } = &job;
        let target = EpisodeTarget {
            anime,
            episode: episode.clone(),
            variants,
            local: None,
        };
        let resolved =
            resolve_episode_media(&registry, config, target, choice, chooser, &sink).await?;
        let Media::Remote(stream) = resolved.media else {
            anyhow::bail!("Download needs a remote stream");
        };
        download::download(
            config.clone(),
            DownloadRequest {
                id: request_id,
                stream,
                anime: job.anime.clone(),
                episode: resolved.episode,
                audio: resolved.audio,
                duration: resolved.duration,
            },
            sink.clone(),
        )
        .await
    }
    .await;
    diagnostic.finish(&result);
    let path = result.as_ref().ok().cloned();
    sink.send(PlaybackEvent::DownloadEnded {
        request_id,
        path,
        error: result.err().map(|e| format!("{e:#}")),
    });
}

/// User-Agent and headers the players and ffmpeg must send.
pub fn stream_headers(stream: &Stream) -> Vec<(String, String)> {
    vec![
        ("Referer".into(), stream.referer.clone()),
        ("User-Agent".into(), USER_AGENT.into()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn remote_media(path: &str) -> Media {
        Media::Remote(Stream {
            url: format!("https://media.example/{path}")
                .parse()
                .expect("test URL"),
            referer: "https://player.example/".into(),
        })
    }

    /// A chooser that records prompts and answers from a script.
    fn scripted(
        script: Vec<Result<Option<AudioTrack>>>,
    ) -> (
        Arc<AtomicUsize>,
        impl Fn(AudioPrompt) -> BoxFuture<Result<Option<AudioTrack>>>,
    ) {
        let prompts = Arc::new(AtomicUsize::new(0));
        let counter = prompts.clone();
        let script = Arc::new(std::sync::Mutex::new(script));
        (prompts, move |prompt| {
            let script = script.clone();
            let counter = counter.clone();
            Box::pin(async move {
                assert_eq!(prompt.tracks.len(), 2);
                counter.fetch_add(1, Ordering::SeqCst);
                let mut script = script.lock().expect("script");
                assert!(!script.is_empty(), "unexpected prompt");
                script.remove(0)
            })
        })
    }

    #[tokio::test]
    async fn preferred_audio_auto_picks_unless_forced_or_absent() -> Result<()> {
        let tracks = audio::hls_tracks(
            "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,LANGUAGE=\"ita\",NAME=\"Italian\"\n#EXT-X-MEDIA:TYPE=AUDIO,LANGUAGE=\"eng\",NAME=\"English\"",
        )?;
        let (prompts, chooser) = scripted(vec![
            Ok(Some(tracks[0].clone())),
            Ok(Some(tracks[1].clone())),
        ]);

        // Matching preference auto-selects without prompting.
        let picked = choose_audio(
            AudioChoice {
                target: AudioTarget::Playback,
                request_id: 7,
                preferred: Some("eng"),
                force_pick: false,
            },
            tracks.clone(),
            &chooser,
        )
        .await?
        .expect("preferred track");
        assert_eq!(picked.language.as_deref(), Some("eng"));
        assert_eq!(
            prompts.load(Ordering::SeqCst),
            0,
            "no prompt when preferred matches"
        );

        // force_pick overrides preferred_audio and opens the picker.
        let picked = choose_audio(
            AudioChoice {
                target: AudioTarget::Playback,
                request_id: 8,
                preferred: Some("eng"),
                force_pick: true,
            },
            tracks.clone(),
            &chooser,
        )
        .await?
        .expect("track");
        assert_eq!(picked.language.as_deref(), Some("ita"));

        // Missing preferred language falls back to prompting.
        let picked = choose_audio(
            AudioChoice {
                target: AudioTarget::Download,
                request_id: 9,
                preferred: Some("fra"),
                force_pick: false,
            },
            tracks,
            &chooser,
        )
        .await?
        .expect("track");
        assert_eq!(picked.language.as_deref(), Some("eng"));
        assert_eq!(prompts.load(Ordering::SeqCst), 2);
        Ok(())
    }

    #[tokio::test]
    async fn single_track_and_cancellation_paths() -> Result<()> {
        let track = AudioTrack {
            language: Some("ita".into()),
            label: "Italian".into(),
            index: 0,
            default: true,
        };
        let (prompts, chooser) = scripted(vec![Err(anyhow::anyhow!("cancelled"))]);
        assert!(
            choose_audio(
                AudioChoice {
                    target: AudioTarget::Playback,
                    request_id: 1,
                    preferred: Some("eng"),
                    force_pick: false,
                },
                vec![track],
                &chooser,
            )
            .await?
            .is_none(),
            "single-track streams never prompt"
        );
        let error = choose_audio(
            AudioChoice {
                target: AudioTarget::Playback,
                request_id: 2,
                preferred: None,
                force_pick: false,
            },
            vec![
                AudioTrack {
                    language: Some("ita".into()),
                    label: "Italian".into(),
                    index: 0,
                    default: true,
                },
                AudioTrack {
                    language: Some("eng".into()),
                    label: "English".into(),
                    index: 1,
                    default: false,
                },
            ],
            &chooser,
        )
        .await
        .expect_err("a cancelled prompt is an error");
        assert_eq!(error.to_string(), "cancelled");
        assert_eq!(prompts.load(Ordering::SeqCst), 1);
        Ok(())
    }

    #[tokio::test]
    async fn preferred_audio_auto_picks_animeunity_variant() -> Result<()> {
        let dub = Episode {
            id: "1".into(),
            number: "1".into(),
            title: "ITA DUB".into(),
        };
        let sub = Episode {
            id: "2".into(),
            number: "1".into(),
            title: "SUB ITA".into(),
        };
        let resolved = vec![
            (dub, remote_media("dub.mp4")),
            (sub, remote_media("sub.mp4")),
        ];
        let (prompts, chooser) = scripted(vec![]);
        let (episode, _) = pick_variant(
            resolved,
            AudioChoice {
                target: AudioTarget::Playback,
                request_id: 7,
                preferred: Some("jpn"),
                force_pick: false,
            },
            &chooser,
        )
        .await?;
        assert_eq!(episode.id, "2");
        assert_eq!(
            prompts.load(Ordering::SeqCst),
            0,
            "no prompt when variant matches"
        );
        Ok(())
    }

    #[tokio::test]
    async fn known_transport_failure_refreshes_media_once_before_picker() {
        let mut probes = 0;
        let prepared = prepare_audio(
            remote_media("old.mp4"),
            || async { Ok(remote_media("fresh.mp4")) },
            |media| {
                probes += 1;
                std::future::ready(if media.source().ends_with("old.mp4") {
                    Err(MediaError {
                        kind: diagnostics::DiagnosticFailure::Http,
                        status: Some(503),
                    }
                    .into())
                } else {
                    Ok(MediaProbe {
                        tracks: Vec::new(),
                        duration: Some(1440.0),
                    })
                })
            },
        )
        .await;
        assert_eq!(probes, 2);
        assert!(prepared.media.source().ends_with("fresh.mp4"));
        assert_eq!(prepared.duration, Some(1440.0));
        assert!(prepared.warning.is_none());
    }

    #[tokio::test]
    async fn cancellation_during_recovery_never_refreshes() {
        let refreshed = Arc::new(AtomicUsize::new(0));
        let flag = refreshed.clone();
        let task = tokio::spawn(async move {
            prepare_audio(
                remote_media("old.mp4"),
                || {
                    flag.fetch_add(1, Ordering::SeqCst);
                    async { Ok(remote_media("fresh.mp4")) }
                },
                |_| {
                    std::future::ready(Err(MediaError {
                        kind: diagnostics::DiagnosticFailure::Http,
                        status: Some(503),
                    }
                    .into()))
                },
            )
            .await
        });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        task.abort();
        assert!(matches!(task.await, Err(error) if error.is_cancelled()));
        tokio::time::sleep(std::time::Duration::from_millis(550)).await;
        assert_eq!(refreshed.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn events_reach_every_sink_clone_and_closed_receivers_are_ignored() -> Result<()> {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let sink = EventSink::from(tx);
        sink.clone().send(PlaybackEvent::Notice {
            text: "hello".into(),
            error: false,
        });
        assert!(matches!(
            rx.recv().await,
            Some(PlaybackEvent::Notice { text, error: false }) if text == "hello"
        ));
        rx.close();
        sink.send(PlaybackEvent::Notice {
            text: "dropped".into(),
            error: false,
        });
        let json = serde_json::to_string(&PlaybackEvent::Ended {
            request_id: 3,
            error: Some("boom".into()),
        })?;
        assert_eq!(json, r#"{"type":"ended","request_id":3,"error":"boom"}"#);
        Ok(())
    }
}
