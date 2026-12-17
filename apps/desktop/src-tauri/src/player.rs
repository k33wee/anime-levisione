//! Player and download jobs: long-running core tasks whose events are
//! forwarded to the webview, plus the pending audio prompts the frontend
//! answers through `answer_audio`.

use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use anime_levisione_core::{
    audio::AudioTrack,
    model::{Anime, Episode},
    playback::{
        self, AudioChoice, AudioPrompt, AudioTarget, BoxFuture, DownloadJob, EventSink, PlayJob,
        PlaybackEvent, PlayerProgress,
    },
    provider::Media,
    service::App,
};
use anyhow::{Result, anyhow};
use serde::Serialize;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter};
use tokio::sync::oneshot;

/// How often staged player progress reaches `library.json`.
const PROGRESS_FLUSH_INTERVAL: Duration = Duration::from_secs(30);

/// Emitted before each episode is handed to the player (also for autoplay-next).
#[derive(Clone, Serialize)]
pub struct PlaybackSession {
    pub request_id: u64,
    pub anime: Anime,
    pub episode: Episode,
    pub sequence: Vec<Episode>,
}

#[derive(Clone, Serialize, PartialEq)]
pub struct ActiveDownload {
    pub request_id: u64,
    pub anime: Anime,
    pub episode: Episode,
    pub path: Option<String>,
    pub bytes: u64,
    pub total: Option<u64>,
    pub speed: Option<u64>,
}

#[derive(Clone, Serialize, PartialEq)]
pub struct QueuedDownload {
    pub anime: Anime,
    pub episode: Episode,
}

/// Snapshot of the download queue for late subscribers.
#[derive(Clone, Serialize, PartialEq, Default)]
pub struct DownloadsView {
    pub active: Option<ActiveDownload>,
    pub queued: Vec<QueuedDownload>,
}

struct PendingPrompt {
    target: AudioTarget,
    tracks: Vec<AudioTrack>,
    answer: oneshot::Sender<Result<Option<AudioTrack>>>,
}

#[derive(Default)]
struct Inner {
    player: Option<(u64, JoinHandle<()>)>,
    download: Option<JoinHandle<()>>,
    queue: VecDeque<(DownloadJob, bool)>,
    active: Option<ActiveDownload>,
    prompts: HashMap<u64, PendingPrompt>,
    next_request_id: u64,
}

/// Shared job bookkeeping; cheap to clone into every task.
#[derive(Clone, Default)]
pub struct Jobs(Arc<Mutex<Inner>>);

impl Jobs {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().expect("jobs")
    }
    pub fn next_id(&self) -> u64 {
        let mut inner = self.lock();
        inner.next_request_id += 1;
        inner.next_request_id
    }
    /// Abort a running player (mpv/VLC exits) and dismiss its pending prompts.
    pub fn stop_player(&self) {
        let mut inner = self.lock();
        if let Some((_, task)) = inner.player.take() {
            task.abort();
        }
        dismiss(&mut inner, AudioTarget::Playback, "Playback stopped");
    }
    pub fn player_started(&self, request_id: u64, task: JoinHandle<()>) {
        self.lock().player = Some((request_id, task));
    }
    pub fn player_finished(&self, request_id: u64) {
        let mut inner = self.lock();
        if inner
            .player
            .as_ref()
            .is_some_and(|(id, _)| *id == request_id)
        {
            inner.player = None;
        }
    }
    /// Resolve the prompt `request_id` with the chosen track ordinal, or
    /// cancel it. Unknown ids (already dismissed) are ignored.
    pub fn answer(&self, request_id: u64, track: Option<usize>) {
        let Some(prompt) = self.lock().prompts.remove(&request_id) else {
            return;
        };
        let answer = match track {
            Some(index) => prompt
                .tracks
                .get(index)
                .cloned()
                .map(Some)
                .ok_or_else(|| anyhow!("Unknown audio track")),
            None => Err(anyhow!("Audio selection cancelled")),
        };
        let _ = prompt.answer.send(answer);
    }
    /// Queue a download; `true` when the caller must launch it now.
    pub fn queue_download(&self, job: DownloadJob, force_pick: bool) -> bool {
        let mut inner = self.lock();
        let idle = inner.download.is_none();
        inner.queue.push_back((job, force_pick));
        idle
    }
    pub fn pop_download(&self) -> Option<(DownloadJob, bool)> {
        self.lock().queue.pop_front()
    }
    pub fn download_started(
        &self,
        task: JoinHandle<()>,
        request_id: u64,
        anime: &Anime,
        episode: &Episode,
    ) {
        let mut inner = self.lock();
        inner.download = Some(task);
        inner.active = Some(ActiveDownload {
            request_id,
            anime: anime.clone(),
            episode: episode.clone(),
            path: None,
            bytes: 0,
            total: None,
            speed: None,
        });
    }
    fn update_active(&self, change: impl FnOnce(&mut ActiveDownload)) {
        let mut inner = self.lock();
        if let Some(active) = inner.active.as_mut() {
            change(active);
        }
    }
    /// Abort ffmpeg and forget the queue; partial files are removed by the task drop.
    pub fn cancel_download(&self) {
        let mut inner = self.lock();
        if let Some(task) = inner.download.take() {
            task.abort();
        }
        inner.active = None;
        inner.queue.clear();
        dismiss(&mut inner, AudioTarget::Download, "Download cancelled");
    }
    pub fn view(&self) -> DownloadsView {
        let inner = self.lock();
        DownloadsView {
            active: inner.active.clone(),
            queued: inner
                .queue
                .iter()
                .map(|(job, _)| QueuedDownload {
                    anime: job.anime.clone(),
                    episode: job.episode.clone(),
                })
                .collect(),
        }
    }
}

/// Fail every pending prompt of `target` (its job is going away).
fn dismiss(inner: &mut Inner, target: AudioTarget, reason: &str) {
    let ids: Vec<u64> = inner
        .prompts
        .iter()
        .filter(|(_, prompt)| prompt.target == target)
        .map(|(id, _)| *id)
        .collect();
    for id in ids {
        if let Some(prompt) = inner.prompts.remove(&id) {
            let _ = prompt.answer.send(Err(anyhow!(reason.to_owned())));
        }
    }
}

pub fn emit_downloads(handle: &AppHandle, jobs: &Jobs) {
    let _ = handle.emit("downloads", jobs.view());
}

/// The engine's chooser: forward the prompt to the webview and wait for
/// `answer_audio`. Aborting the job drops the receiver, which cancels.
fn chooser(
    jobs: Jobs,
    handle: AppHandle,
) -> impl Fn(AudioPrompt) -> BoxFuture<Result<Option<AudioTrack>>> + Send + Sync {
    move |prompt| {
        let (answer, receiver) = oneshot::channel();
        jobs.lock().prompts.insert(
            prompt.request_id,
            PendingPrompt {
                target: prompt.target,
                tracks: prompt.tracks.clone(),
                answer,
            },
        );
        let _ = handle.emit("audio-prompt", &prompt);
        Box::pin(async move {
            receiver
                .await
                .map_err(|_| anyhow!("Audio selection cancelled"))?
        })
    }
}

/// Engine sink: stage progress (flushed at most every 30 s), remember natural
/// completion for autoplay-next, and forward every event to the webview.
fn sink(handle: &AppHandle, core: &App, ended: &Arc<AtomicBool>) -> EventSink {
    let handle = handle.clone();
    let core = core.clone();
    let ended = ended.clone();
    let last_flush = Arc::new(Mutex::new(Instant::now()));
    EventSink::new(move |event| {
        if let PlaybackEvent::Progress(report) = &event {
            let PlayerProgress { anime, progress } = &**report;
            core.stage_progress(
                anime,
                &progress.episode,
                progress.seconds,
                progress.duration,
                progress.completed,
            );
            ended.store(progress.completed, Ordering::SeqCst);
            let mut last = last_flush.lock().expect("flush");
            if last.elapsed() >= PROGRESS_FLUSH_INTERVAL {
                let _ = core.flush_progress();
                *last = Instant::now();
            }
        }
        let _ = handle.emit("playback-event", &event);
    })
}

/// The episode after `episode` in `sequence`, when there is one.
#[must_use]
pub fn next_in(sequence: &[Episode], episode: &Episode) -> Option<Episode> {
    let index = sequence.iter().position(|e| e.id == episode.id)?;
    sequence.get(index + 1).cloned()
}

/// Start one episode in the external player; returns the request id events refer to.
pub fn start_player(
    handle: AppHandle,
    core: App,
    jobs: Jobs,
    job: PlayJob,
    sequence: Vec<Episode>,
    force_pick: bool,
) -> u64 {
    jobs.stop_player();
    let request_id = jobs.next_id();
    let task = tauri::async_runtime::spawn(run_player(
        handle,
        core,
        jobs.clone(),
        job,
        sequence,
        force_pick,
        request_id,
    ));
    jobs.player_started(request_id, task);
    request_id
}

async fn run_player(
    handle: AppHandle,
    core: App,
    jobs: Jobs,
    mut job: PlayJob,
    sequence: Vec<Episode>,
    force_pick: bool,
    mut request_id: u64,
) {
    let config = core.config();
    let registry = core.registry();
    let mut first = true;
    loop {
        let _ = handle.emit(
            "playback-session",
            PlaybackSession {
                request_id,
                anime: job.anime.clone(),
                episode: job.episode.clone(),
                sequence: sequence.clone(),
            },
        );
        let ended = Arc::new(AtomicBool::new(false));
        playback::play_episode(
            registry.clone(),
            &config,
            job.clone(),
            AudioChoice {
                target: AudioTarget::Playback,
                request_id,
                preferred: config.preferred_audio.as_deref(),
                force_pick: force_pick && first,
            },
            &chooser(jobs.clone(), handle.clone()),
            sink(&handle, &core, &ended),
        )
        .await;
        let _ = core.flush_progress();
        jobs.player_finished(request_id);
        if !(config.autoplay_next && ended.load(Ordering::SeqCst)) {
            break;
        }
        let Some(next) = next_in(&sequence, &job.episode) else {
            break;
        };
        // Prefer the downloaded file when the next episode is available offline.
        let local = playback::scan_offline(&config.download_dir)
            .ok()
            .and_then(|episodes| {
                episodes
                    .into_iter()
                    .find(|entry| {
                        entry.anime.key() == job.anime.key() && entry.episode.number == next.number
                    })
                    .map(|entry| Media::Local(entry.path))
            });
        job = PlayJob {
            episode: next.clone(),
            variants: vec![next],
            local,
            resume: 0.0,
            anime: job.anime.clone(),
        };
        request_id = jobs.next_id();
        first = false;
    }
    if core.sync_enabled() {
        let _ = core.telegram_sync().await;
    }
    let _ = handle.emit("library-changed", ());
}

/// Queue a download and launch it when the downloader is idle.
pub fn start_download(
    handle: AppHandle,
    core: App,
    jobs: Jobs,
    job: DownloadJob,
    force_pick: bool,
) {
    if jobs.queue_download(job, force_pick) {
        launch_download(handle, core, jobs);
    }
}

fn launch_download(handle: AppHandle, core: App, jobs: Jobs) {
    let Some((job, force_pick)) = jobs.pop_download() else {
        return;
    };
    let request_id = jobs.next_id();
    let task = tauri::async_runtime::spawn(run_download(
        handle.clone(),
        core,
        jobs.clone(),
        job.clone(),
        force_pick,
        request_id,
    ));
    jobs.download_started(task, request_id, &job.anime, &job.episode);
    emit_downloads(&handle, &jobs);
}

async fn run_download(
    handle: AppHandle,
    core: App,
    jobs: Jobs,
    job: DownloadJob,
    force_pick: bool,
    request_id: u64,
) {
    let config = core.config();
    let registry = core.registry();
    let sink = {
        let handle = handle.clone();
        let jobs = jobs.clone();
        EventSink::new(move |event| {
            match &event {
                PlaybackEvent::DownloadStarted { path, .. } => {
                    jobs.update_active(|active| active.path = Some(path.clone()));
                }
                PlaybackEvent::DownloadProgress {
                    bytes,
                    total,
                    speed,
                    ..
                } => jobs.update_active(|active| {
                    active.bytes = *bytes;
                    active.total = *total;
                    active.speed = *speed;
                }),
                _ => {}
            }
            let _ = handle.emit("playback-event", &event);
        })
    };
    playback::download_episode(
        registry,
        &config,
        job,
        AudioChoice {
            target: AudioTarget::Download,
            request_id,
            preferred: config.preferred_audio.as_deref(),
            force_pick,
        },
        &chooser(jobs.clone(), handle.clone()),
        sink,
    )
    .await;
    {
        let mut inner = jobs.lock();
        inner.download = None;
        inner.active = None;
    }
    let _ = handle.emit("offline-changed", ());
    emit_downloads(&handle, &jobs);
    launch_download(handle, core, jobs);
}

#[cfg(test)]
mod tests {
    use super::*;
    use anime_levisione_core::model::ProviderId;

    fn episode(id: &str) -> Episode {
        Episode {
            id: id.into(),
            number: id.into(),
            title: String::new(),
        }
    }
    fn anime() -> Anime {
        serde_json::from_value(
            serde_json::json!({"provider": "animeworld", "id": "1", "title": "T"}),
        )
        .expect("anime")
    }
    fn job(id: &str) -> DownloadJob {
        DownloadJob {
            anime: anime(),
            episode: episode(id),
            variants: vec![],
        }
    }

    #[test]
    fn next_episode_follows_the_sequence_order() {
        let sequence = vec![episode("1"), episode("2"), episode("3")];
        assert_eq!(next_in(&sequence, &episode("1")).expect("next").id, "2");
        assert!(next_in(&sequence, &episode("3")).is_none());
        assert!(next_in(&sequence, &episode("9")).is_none());
        assert!(next_in(&[], &episode("1")).is_none());
        assert_eq!(anime().provider, ProviderId::AnimeWorld);
    }

    #[tokio::test]
    async fn prompts_are_answered_by_ordinal_or_cancelled() {
        let jobs = Jobs::default();
        let id = jobs.next_id();
        assert_eq!(id, 1);
        assert_eq!(jobs.next_id(), 2, "ids never repeat");
        let (answer, receiver) = oneshot::channel();
        jobs.lock().prompts.insert(
            id,
            PendingPrompt {
                target: AudioTarget::Playback,
                tracks: vec![AudioTrack {
                    language: Some("ita".into()),
                    label: "Italian".into(),
                    index: 0,
                    default: true,
                }],
                answer,
            },
        );
        jobs.answer(id, Some(0));
        let answer = receiver.await.expect("answer").expect("track");
        assert_eq!(
            answer.expect("a track was chosen").language.as_deref(),
            Some("ita")
        );
        // Cancelling resolves to an error; unknown ids are ignored.
        let id = jobs.next_id();
        let (answer, receiver) = oneshot::channel();
        jobs.lock().prompts.insert(
            id,
            PendingPrompt {
                target: AudioTarget::Playback,
                tracks: Vec::new(),
                answer,
            },
        );
        jobs.answer(id, None);
        assert!(receiver.await.expect("answered").is_err());
        jobs.answer(999, Some(0));
        // Stopping the player dismisses playback prompts only.
        let download_prompt = jobs.next_id();
        let (answer, download_receiver) = oneshot::channel();
        jobs.lock().prompts.insert(
            download_prompt,
            PendingPrompt {
                target: AudioTarget::Download,
                tracks: Vec::new(),
                answer,
            },
        );
        let playback_prompt = jobs.next_id();
        let (answer, playback_receiver) = oneshot::channel();
        jobs.lock().prompts.insert(
            playback_prompt,
            PendingPrompt {
                target: AudioTarget::Playback,
                tracks: Vec::new(),
                answer,
            },
        );
        jobs.stop_player();
        assert!(playback_receiver.await.expect("dismissed").is_err());
        assert_eq!(jobs.lock().prompts.len(), 1, "download prompt survives");
        jobs.cancel_download();
        assert!(download_receiver.await.expect("dismissed").is_err());
        assert!(jobs.lock().prompts.is_empty());
    }

    #[test]
    fn download_queue_runs_one_at_a_time_and_can_be_cleared() {
        let jobs = Jobs::default();
        assert!(
            jobs.queue_download(job("1"), false),
            "idle downloader starts now"
        );
        // What launch_download does: pop the job and register the running task.
        assert_eq!(jobs.pop_download().expect("first").0.episode.id, "1");
        jobs.download_started(
            tauri::async_runtime::spawn(async {}),
            1,
            &anime(),
            &episode("1"),
        );
        assert!(
            !jobs.queue_download(job("2"), true),
            "busy downloader queues"
        );
        assert!(!jobs.queue_download(job("3"), false));
        let view = jobs.view();
        assert_eq!(view.active.expect("active").request_id, 1);
        assert_eq!(
            view.queued
                .iter()
                .map(|q| q.episode.id.as_str())
                .collect::<Vec<_>>(),
            ["2", "3"]
        );
        jobs.cancel_download();
        let view = jobs.view();
        assert!(view.active.is_none());
        assert!(view.queued.is_empty());
        assert!(
            jobs.queue_download(job("4"), false),
            "idle again after cancel"
        );
    }
}
