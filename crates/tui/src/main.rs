//! Binary entry point, CLI subcommands, and async effect runner for the TUI.

use std::collections::VecDeque;
use std::future::Future;
use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anime_levisione::app::{Action, App, Focus, Modal, Tab};
use anime_levisione::demo;
use anime_levisione::events::{AudioTarget, Message};
use anime_levisione::input::Input;
use anime_levisione::playback::{self, DownloadRequest, Media, PlayRequest};
use anime_levisione::ui;
use anime_levisione_core::audio::{self, AudioTrack, MediaProbe};
use anime_levisione_core::diagnostics::{self, DiagnosticEvent, DiagnosticOperation};
use anime_levisione_core::media_error::MediaError;
use anime_levisione_core::model::{self, Anime, Episode, ProviderId};
use anime_levisione_core::provider::{self, Provider, Registry};
use anime_levisione_core::store::{Config, Store};
use anime_levisione_core::sync::{self, Account};
use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
    EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use crossterm::execute;
use futures_util::StreamExt;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// The player monitor reports progress every ~2 s; writing (and fsync-ing) the
/// whole library on each report is wasteful, so progress saves are debounced
/// and always flushed once more on exit.
const PROGRESS_SAVE_DEBOUNCE: Duration = Duration::from_secs(30);

#[derive(Parser)]
#[command(
    version,
    about,
    long_about = "A keyboard-first anime browser for your terminal. Search AnimeWorld, AnimeUnity and StreamingCommunity, keep a watchlist, and watch with mpv or VLC. GPLv3; no warranty."
)]
struct Cli {
    /// Start with a search query
    query: Option<String>,
    /// Configuration/library directory (also permits isolated instances)
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    /// Offline UI preview; never accesses providers or writes your library
    #[arg(long)]
    demo: bool,
    /// Do not save automatic watch progress or search history
    #[arg(long)]
    private: bool,
    /// Enable mouse click/scroll capture in the TUI (disabled by default)
    #[arg(long)]
    mouse: bool,
    /// Override player executable (arguments belong in config.toml)
    #[arg(long)]
    player: Option<String>,
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Search without opening the TUI (partial provider failures go to stderr)
    Search {
        query: String,
        #[arg(long)]
        json: bool,
        #[arg(long, value_enum)]
        provider: Option<ProviderId>,
    },
    /// Check player, downloader, configuration and live provider connectivity
    Doctor,
    /// Export local diagnostic logs to stdout (no library data or credentials)
    Logs,
    /// Connect a personal Telegram bot or another device's secret connection key (stdin)
    Login {
        /// Optional private Telegram chat ID; otherwise detected after a recent /start
        #[arg(long)]
        chat_id: Option<String>,
    },
    /// Merge the remote Telegram library with local lists and progress
    Sync,
    /// Print the secret connection key for another device (do not share publicly)
    Account,
    /// Disconnect locally, keeping local and Telegram libraries
    Logout,
}

#[tokio::main]
async fn main() -> Result<()> {
    let result = run().await;
    if let Err(error) = &result {
        diagnostics::record(DiagnosticEvent::CoreFailure {
            kind: diagnostics::failure(error),
        });
    }
    diagnostics::record(DiagnosticEvent::SessionEnded);
    result
}

async fn run() -> Result<()> {
    let cli = Cli::parse();
    if cli.demo && cli.command.is_some() {
        bail!("--demo is a TUI preview; do not combine it with subcommands");
    }
    if matches!(cli.command, Some(Commands::Logs)) {
        let directory = Store::directory(cli.data_dir)?.join("logs");
        print!("{}", diagnostics::read_snapshot(&directory)?);
        return Ok(());
    }
    let mut store = if cli.demo {
        None
    } else {
        Some(Store::open(cli.data_dir)?)
    };
    if let Some(store) = &store
        && diagnostics::initialize(&store.dir.join("logs")).is_err()
    {
        eprintln!("Warning: local diagnostic logging is unavailable.");
    }
    let mut config = store.as_ref().map(|s| s.config.clone()).unwrap_or_default();
    if cli.player.is_none()
        && config.refresh_default_player()
        && let Some(store) = store.as_mut()
    {
        store.save_config(&config)?;
        store.config = config.clone();
    }
    if cli.private {
        config.private = true;
    }
    if cli.mouse {
        config.mouse = true;
    }
    if let Some(player) = cli.player {
        config.player = player;
    }
    if let Some(command) = cli.command {
        return run_subcommand(command, &config, store.as_ref()).await;
    }

    let registry = if cli.demo {
        None
    } else {
        Some(Registry::new(
            &config,
            store.as_ref().map(|s| s.dir.as_path()),
        )?)
    };
    let account = store
        .as_ref()
        .map(|s| Account::load(&s.dir))
        .transpose()?
        .flatten();
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        bail!(
            "The TUI needs an interactive terminal. Use `anime-levisione search \"title\" --json` for scripts."
        );
    }
    let library = store
        .as_ref()
        .map(|s| s.library.clone())
        .unwrap_or_default();
    let path = store
        .as_ref()
        .map(|s| s.dir.display().to_string())
        .unwrap_or_else(|| "Demo (not saved)".into());
    let mut app = App::new(config, library, path, cli.demo);
    if let Some(account) = &account {
        app.sync.identity = Some(account.identity());
        app.sync.label = account.label();
    }
    if cli.demo {
        demo::populate(&mut app);
    }

    let (tx, mut rx) = mpsc::unbounded_channel();
    if let Some(registry) = registry.clone() {
        let tx = tx.clone();
        tokio::spawn(async move {
            for id in ProviderId::ALL {
                registry.ready(id).await;
                let resolution = registry.resolution(id);
                if resolution.moved()
                    && let Some(url) = resolution.live.as_ref().map(ToString::to_string)
                {
                    let _ = tx.send(Message::DomainMoved { provider: id, url });
                }
            }
        });
    }
    if !cli.demo {
        let tx = tx.clone();
        tokio::spawn(async move {
            if let Ok(Some(release)) = anime_levisione_core::update::check().await {
                let _ = tx.send(Message::UpdateAvailable {
                    version: release.version,
                    url: release.url,
                });
            }
        });
    }

    let mut effects = Effects {
        store,
        registry,
        account,
        sync_task: None,
        sync_pending: false,
        tx,
        search: Vec::new(),
        detail: None,
        player: None,
        download: None,
        rescan: None,
        rescan_pending: false,
        demo_catalog: app.search.discovered.clone(),
        progress_dirty: false,
        last_save: Instant::now(),
    };
    let mut initial = if cli.demo {
        Vec::new()
    } else {
        app.start_catalog(None)
    };
    if let Some(query) = cli.query {
        app.search.query = Input::new(query);
        app.tab = Tab::Discover;
        app.focus = Focus::Titles;
        initial = app.start_catalog(Some(app.search.query.value.trim().to_owned()));
    }
    initial.push(Action::Rescan);
    effects.apply(initial, &mut app);

    let mut terminal = ratatui::try_init()?;
    let _restore = TerminalRestore;
    execute!(io::stdout(), EnableBracketedPaste)?;
    if app.config.mouse {
        execute!(io::stdout(), EnableMouseCapture)?;
    }

    let mut input = EventStream::new();
    let mut interval = tokio::time::interval(Duration::from_millis(80));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let result = async {
        let mut dirty = true;
        loop {
            if dirty {
                terminal.draw(|frame| ui::draw(frame, &mut app))?;
                dirty = false;
            }
            let actions = tokio::select! {
                _ = interval.tick() => {
                    let pending = app.needs_tick_redraw();
                    let actions = app.on_tick();
                    dirty = pending || !actions.is_empty();
                    actions
                },
                message = rx.recv() => match message {
                    Some(message) => { dirty = true; app.message(message) },
                    None => break,
                },
                event = input.next() => match event {
                    Some(Ok(Event::Key(key))) if key.kind != KeyEventKind::Release => {
                        dirty = true;
                        app.key(key)
                    },
                    Some(Ok(Event::Paste(text))) => { dirty = true; app.paste(&text); Vec::new() },
                    Some(Ok(Event::Mouse(mouse))) if app.config.mouse && matches!(
                        mouse.kind,
                        MouseEventKind::Down(MouseButton::Left)
                            | MouseEventKind::ScrollUp
                            | MouseEventKind::ScrollDown
                    ) => { dirty = true; app.mouse(mouse) },
                    Some(Ok(Event::Resize(_, _))) => { dirty = true; Vec::new() },
                    Some(Err(e)) => return Err(anyhow::Error::from(e)),
                    None => break,
                    _ => Vec::new(),
                },
                _ = tokio::signal::ctrl_c() => {
                    dirty = true;
                    app.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL))
                },
            };
            if effects.apply(actions, &mut app) {
                break;
            }
            effects.start_pending_rescan(&mut app);
            effects.flush_progress(&mut app);
            effects.start_pending_sync(&mut app);
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;

    effects.abort_all();
    effects.flush_pending(&mut app);
    result
}

async fn run_subcommand(command: Commands, config: &Config, store: Option<&Store>) -> Result<()> {
    match command {
        Commands::Login { chat_id } => {
            login(
                chat_id,
                store.context("No config directory")?,
                config.private,
            )
            .await
        }
        Commands::Sync => sync_library(store.context("No config directory")?, config.private).await,
        Commands::Account => {
            let store = store.context("No config directory")?;
            println!(
                "{}",
                Account::load(&store.dir)?
                    .context("Connect a bot first")?
                    .connection_key()?
            );
            Ok(())
        }
        Commands::Logout => {
            let store = store.context("No config directory")?;
            Account::remove(&store.dir)?;
            println!("Disconnected. Local and Telegram libraries are unchanged.");
            Ok(())
        }
        Commands::Search {
            query,
            json,
            provider,
        } => {
            let registry = Registry::new(config, store.map(|s| s.dir.as_path()))?;
            search_cli(registry, query, json, provider).await
        }
        Commands::Doctor => {
            let store = store.context("No config directory")?;
            let registry = Registry::new(config, Some(store.dir.as_path()))?;
            doctor(config, &registry, store).await
        }
        Commands::Logs => unreachable!("handled before Store::open"),
    }
}

async fn relocate(
    registry: &Registry,
    id: ProviderId,
    tx: &mpsc::UnboundedSender<Message>,
    stale: &Provider,
) -> std::result::Result<Arc<Provider>, String> {
    let fresh = registry.revalidate(id).await?;
    if fresh.base.origin() != stale.base.origin() {
        let _ = tx.send(Message::DomainMoved {
            provider: id,
            url: fresh.base.to_string(),
        });
    }
    Ok(fresh)
}

async fn catalog(provider: &Provider, query: Option<&str>) -> Result<Vec<Anime>> {
    match query {
        Some(q) => provider::bounded(provider.search(q)).await,
        None => provider::bounded(provider.latest()).await,
    }
}

async fn resolve_media(
    registry: &Registry,
    anime: &Anime,
    episode: &Episode,
    tx: &mpsc::UnboundedSender<Message>,
) -> Result<Media> {
    let provider = registry.ready(anime.provider).await;
    let mut stream = provider::bounded(provider.resolve(anime, episode)).await;
    if stream.is_err()
        && registry.healable(anime.provider)
        && let Ok(fresh) = relocate(registry, anime.provider, tx, &provider).await
    {
        stream = provider::bounded(fresh.resolve(anime, episode)).await;
    }
    Ok(Media::Remote(stream?))
}

struct PreparedMedia {
    media: Media,
    tracks: Vec<AudioTrack>,
    duration: Option<f64>,
    warning: Option<String>,
}

#[derive(Clone, Copy)]
struct AudioChoice<'a> {
    target: AudioTarget,
    request_id: u64,
    preferred: Option<&'a str>,
    force_pick: bool,
}

async fn choose_variant(
    registry: &Registry,
    anime: &Anime,
    variants: &[Episode],
    choice: AudioChoice<'_>,
    tx: &mpsc::UnboundedSender<Message>,
) -> Result<(Episode, Media)> {
    let resolved: Vec<(Episode, Media)> =
        futures_util::future::join_all(variants.iter().map(|variant| async move {
            resolve_media(registry, anime, variant, tx)
                .await
                .ok()
                .map(|media| (variant.clone(), media))
        }))
        .await
        .into_iter()
        .flatten()
        .collect();
    pick_variant(resolved, choice, tx).await
}

async fn pick_variant(
    mut resolved: Vec<(Episode, Media)>,
    choice: AudioChoice<'_>,
    tx: &mpsc::UnboundedSender<Message>,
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
    let chosen = choose_audio(choice, tracks, tx)
        .await?
        .map_or(0, |track| track.index);
    Ok(resolved.swap_remove(chosen.min(resolved.len() - 1)))
}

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
        tokio::time::sleep(Duration::from_millis(500)).await;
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

/// Select an audio track: auto-selects when `preferred` matches (unless
/// `force_pick` is set), bypasses single-track streams, or prompts the TUI.
async fn choose_audio(
    choice: AudioChoice<'_>,
    tracks: Vec<AudioTrack>,
    tx: &mpsc::UnboundedSender<Message>,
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
    let (reply, receive) = tokio::sync::oneshot::channel();
    let closed_message = match choice.target {
        AudioTarget::Playback => "Audio selection UI closed",
        AudioTarget::Download => "Download UI closed",
    };
    let cancel_message = match choice.target {
        AudioTarget::Playback => "Audio selection cancelled",
        AudioTarget::Download => "Download cancelled before choosing an audio language",
    };
    tx.send(Message::ChooseAudio {
        target: choice.target,
        request_id: choice.request_id,
        tracks,
        reply,
    })
    .map_err(|_| anyhow::anyhow!(closed_message))?;
    let track = receive
        .await
        .context(cancel_message)?
        .context(cancel_message)?;
    Ok(Some(track))
}

/// Resolved media plus optional chosen audio track and container duration.
struct ResolvedEpisode {
    episode: Episode,
    media: Media,
    audio: Option<AudioTrack>,
    duration: Option<f64>,
    audio_warning: Option<String>,
}

/// Target episode and optional offline file passed to [`resolve_episode_media`].
struct EpisodeTarget<'a> {
    anime: &'a Anime,
    episode: Episode,
    variants: &'a [Episode],
    local: Option<Media>,
}

/// Shared episode resolution and audio selection for both Play and Download.
async fn resolve_episode_media(
    registry: &Registry,
    config: &Config,
    target: EpisodeTarget<'_>,
    choice: AudioChoice<'_>,
    tx: &mpsc::UnboundedSender<Message>,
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
            Some(choose_variant(registry, anime, variants, choice, tx).await?)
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
            None => resolve_media(registry, anime, &episode, tx).await?,
        },
    };
    if choice.target == AudioTarget::Download {
        let destination = playback::destination(config, anime, &episode);
        if destination.exists() {
            bail!("Already downloaded: {}", destination.display());
        }
        let _ = tx.send(Message::DownloadStarted {
            request_id: choice.request_id,
            path: destination.display().to_string(),
        });
    }
    let skip_probe = (!offline && variants.len() > 1)
        || (choice.target == AudioTarget::Playback && !playback::supports_audio_choice(config));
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
            || resolve_media(registry, anime, &episode, tx),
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
    let audio = choose_audio(choice, prepared.tracks, tx).await?;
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

struct TerminalRestore;
impl Drop for TerminalRestore {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), DisableBracketedPaste, DisableMouseCapture);
        ratatui::restore();
    }
}

struct Effects {
    store: Option<Store>,
    registry: Option<Registry>,
    account: Option<Account>,
    sync_task: Option<JoinHandle<()>>,
    sync_pending: bool,
    tx: mpsc::UnboundedSender<Message>,
    search: Vec<JoinHandle<()>>,
    detail: Option<JoinHandle<()>>,
    player: Option<JoinHandle<()>>,
    download: Option<JoinHandle<()>>,
    rescan: Option<std::thread::JoinHandle<()>>,
    rescan_pending: bool,
    demo_catalog: Vec<Anime>,
    progress_dirty: bool,
    last_save: Instant,
}

fn abort(handle: &mut Option<JoinHandle<()>>) {
    if let Some(handle) = handle.take() {
        handle.abort();
    }
}

impl Effects {
    fn apply(&mut self, actions: Vec<Action>, app: &mut App) -> bool {
        let mut actions: VecDeque<Action> = actions.into();
        while let Some(action) = actions.pop_front() {
            match action {
                Action::Quit => return true,
                Action::Save => self.save(app),
                Action::SaveConfig => {
                    if let Some(store) = &self.store
                        && let Err(error) = store.save_config(&app.config)
                    {
                        app.notify(format!("Could not save config.toml: {error:#}"), true);
                    }
                }
                Action::SaveProgress => self.progress_dirty = true,
                Action::SetMouse(enabled) => {
                    let result = if enabled {
                        execute!(io::stdout(), EnableMouseCapture)
                    } else {
                        execute!(io::stdout(), DisableMouseCapture)
                    };
                    if let Err(error) = result {
                        app.notify(format!("Cannot toggle mouse capture: {error}"), true);
                    }
                }
                Action::Rescan => {
                    if !app.demo {
                        self.rescan_pending = true;
                        self.start_pending_rescan(app);
                    }
                }
                Action::CancelPlayback => abort(&mut self.player),
                Action::CancelDownload => abort(&mut self.download),
                Action::Catalog { generation, query } => {
                    for handle in self.search.drain(..) {
                        handle.abort();
                    }
                    for id in ProviderId::ALL {
                        let tx = self.tx.clone();
                        if let Some(registry) = &self.registry {
                            let registry = registry.clone();
                            let query = query.clone();
                            self.search.push(tokio::spawn(async move {
                                let provider = registry.ready(id).await;
                                let mut result = catalog(&provider, query.as_deref())
                                    .await
                                    .map_err(|e| format!("{e:#}"));
                                if result.is_err()
                                    && registry.healable(id)
                                    && let Ok(fresh) = relocate(&registry, id, &tx, &provider).await
                                {
                                    result = catalog(&fresh, query.as_deref())
                                        .await
                                        .map_err(|e| format!("{e:#}"));
                                }
                                let _ = tx.send(Message::Catalog {
                                    generation,
                                    provider: id,
                                    result,
                                });
                            }));
                        } else {
                            let results = self
                                .demo_catalog
                                .iter()
                                .filter(|a| a.provider == id)
                                .filter(|a| {
                                    query.as_ref().is_none_or(|q| model::rank(a, q) >= 2000)
                                })
                                .cloned()
                                .collect();
                            let _ = tx.send(Message::Catalog {
                                generation,
                                provider: id,
                                result: Ok(results),
                            });
                        }
                    }
                }
                Action::Episodes(anime) => {
                    abort(&mut self.detail);
                    if let Some(registry) = &self.registry {
                        let registry = registry.clone();
                        let tx = self.tx.clone();
                        let key = anime.key();
                        self.detail = Some(tokio::spawn(async move {
                            let provider = registry.ready(anime.provider).await;
                            let mut result = provider::bounded(provider.episodes(anime.clone()))
                                .await
                                .map_err(|e| format!("{e:#}"));
                            if result.is_err()
                                && registry.healable(anime.provider)
                                && let Ok(fresh) =
                                    relocate(&registry, anime.provider, &tx, &provider).await
                            {
                                result = provider::bounded(fresh.episodes(anime.clone()))
                                    .await
                                    .map_err(|e| format!("{e:#}"));
                            }
                            let _ = tx.send(Message::Episodes { key, result });
                        }));
                    } else {
                        app.detail_loading = false;
                    }
                }
                Action::Play {
                    request_id,
                    anime,
                    episode,
                    variants,
                    local,
                    resume,
                    force_audio_picker,
                } => {
                    abort(&mut self.player);
                    let Some(registry) = self.registry.clone() else {
                        continue;
                    };
                    let config = app.config.clone();
                    let tx = self.tx.clone();
                    self.player = Some(tokio::spawn(async move {
                        let mut diagnostic = diagnostics::Operation::new(
                            DiagnosticOperation::Playback,
                            Some(anime.provider),
                        );
                        let result = async {
                            let target = EpisodeTarget {
                                anime: &anime,
                                episode,
                                variants: &variants,
                                local,
                            };
                            let choice = AudioChoice {
                                target: AudioTarget::Playback,
                                request_id,
                                preferred: config.preferred_audio.as_deref(),
                                force_pick: force_audio_picker,
                            };
                            let resolved =
                                resolve_episode_media(&registry, &config, target, choice, &tx)
                                    .await?;
                            playback::play(
                                config,
                                PlayRequest {
                                    id: request_id,
                                    media: resolved.media,
                                    anime,
                                    episode: resolved.episode,
                                    resume,
                                    audio: resolved.audio,
                                    audio_warning: resolved.audio_warning,
                                },
                                tx.clone(),
                            )
                            .await
                        }
                        .await;
                        diagnostic.finish(&result);
                        let result = result.map_err(|e| format!("{e:#}"));
                        let _ = tx.send(Message::PlaybackEnded { request_id, result });
                    }));
                }
                Action::Download {
                    request_id,
                    anime,
                    episode,
                    variants,
                    force_audio_picker,
                } => {
                    abort(&mut self.download);
                    let Some(registry) = self.registry.clone() else {
                        continue;
                    };
                    let config = app.config.clone();
                    let tx = self.tx.clone();
                    self.download = Some(tokio::spawn(async move {
                        let mut diagnostic = diagnostics::Operation::new(
                            DiagnosticOperation::Download,
                            Some(anime.provider),
                        );
                        let result = async {
                            let target = EpisodeTarget {
                                anime: &anime,
                                episode,
                                variants: &variants,
                                local: None,
                            };
                            let choice = AudioChoice {
                                target: AudioTarget::Download,
                                request_id,
                                preferred: config.preferred_audio.as_deref(),
                                force_pick: force_audio_picker,
                            };
                            let resolved =
                                resolve_episode_media(&registry, &config, target, choice, &tx)
                                    .await?;
                            let Media::Remote(stream) = resolved.media else {
                                bail!("Download needs a remote stream");
                            };
                            playback::download(
                                config,
                                DownloadRequest {
                                    id: request_id,
                                    stream,
                                    anime,
                                    episode: resolved.episode,
                                    audio: resolved.audio,
                                    duration: resolved.duration,
                                },
                                tx.clone(),
                            )
                            .await
                        }
                        .await;
                        diagnostic.finish(&result);
                        let result = result.map_err(|e| format!("{e:#}"));
                        let _ = tx.send(Message::DownloadEnded { request_id, result });
                    }));
                }
                Action::Sync => {
                    if app.sync_enabled() {
                        self.sync_pending = true;
                    }
                }
                Action::Connect {
                    credential,
                    chat_id,
                } => {
                    if app.config.private || app.demo || self.account.is_some() {
                        continue;
                    }
                    let tx = self.tx.clone();
                    abort(&mut self.sync_task);
                    self.sync_task = Some(tokio::spawn(async move {
                        let result = sync::Client::connect(&credential, &chat_id)
                            .await
                            .map_err(|e| format!("{e:#}"));
                        let _ = tx.send(Message::Login(result));
                    }));
                }
                Action::AdoptAccount(account) => {
                    if app.config.private || app.demo || self.account.is_some() {
                        continue;
                    }
                    let result = self
                        .store
                        .as_ref()
                        .context("No persistent library")
                        .and_then(|s| account.save(&s.dir));
                    match result {
                        Ok(()) => {
                            app.sync.identity = Some(account.identity());
                            app.sync.label = account.label();
                            app.sync.connection_key = account.connection_key().unwrap_or_default();
                            app.modal = Some(Modal::ConnectionKey);
                            self.account = Some(account);
                            self.sync_pending = true;
                        }
                        Err(error) => {
                            app.notify(
                                format!("Cannot save Telegram credentials: {error:#}"),
                                true,
                            );
                        }
                    }
                }
                Action::ShowConnectionKey => {
                    if let Some(account) = &self.account {
                        match account.connection_key() {
                            Ok(key) => {
                                app.sync.connection_key = key;
                                app.modal = Some(Modal::ConnectionKey);
                            }
                            Err(error) => app.notify(format!("{error:#}"), true),
                        }
                    } else {
                        app.notify("Connect a Telegram bot first", true);
                    }
                }
                Action::Disconnect => {
                    abort(&mut self.sync_task);
                    self.sync_pending = false;
                    if let Some(store) = &self.store
                        && let Err(error) = Account::remove(&store.dir)
                    {
                        app.notify(format!("Cannot disconnect: {error:#}"), true);
                        continue;
                    }
                    self.account = None;
                    app.sync.identity = None;
                    app.sync.label.clear();
                    app.sync.connection_key.clear();
                    app.sync.error = None;
                    app.notify(
                        "Disconnected; local and Telegram libraries are unchanged",
                        false,
                    );
                }
            }
        }
        false
    }

    fn start_pending_sync(&mut self, app: &mut App) {
        if !app.sync_enabled() {
            if app.config.private {
                abort(&mut self.sync_task);
            }
            self.sync_pending = false;
            return;
        }
        if !self.sync_pending
            || self
                .sync_task
                .as_ref()
                .is_some_and(|task| !task.is_finished())
        {
            return;
        }
        self.sync_pending = false;
        self.save(app);
        if self.progress_dirty {
            return;
        }
        let Some(account) = self.account.clone() else {
            return;
        };
        let library = app.library.clone();
        let tx = self.tx.clone();
        self.sync_task = Some(tokio::spawn(async move {
            let result = match sync::Client::new(account) {
                Ok(client) => client.sync(&library).await,
                Err(error) => Err(error),
            }
            .map_err(|e| format!("{e:#}"));
            let _ = tx.send(Message::Synced(result));
        }));
    }

    fn save(&mut self, app: &mut App) {
        self.last_save = Instant::now();
        if let Some(store) = &self.store
            && let Err(error) = store.save(&app.library)
        {
            self.progress_dirty = true;
            app.notify(format!("Could not save your library: {error:#}"), true);
            return;
        }
        self.progress_dirty = false;
    }

    fn flush_progress(&mut self, app: &mut App) {
        if self.progress_dirty && self.last_save.elapsed() >= PROGRESS_SAVE_DEBOUNCE {
            self.save(app);
            if app.sync_enabled() {
                self.sync_pending = true;
            }
        }
    }

    fn flush_pending(&mut self, app: &mut App) {
        if self.progress_dirty {
            self.save(app);
        }
    }

    fn start_pending_rescan(&mut self, app: &mut App) {
        if !self.rescan_pending || self.rescan.as_ref().is_some_and(|task| !task.is_finished()) {
            return;
        }
        self.rescan_pending = false;
        let root = app.config.download_dir.clone();
        let tx = self.tx.clone();
        match std::thread::Builder::new()
            .name("offline-scan".into())
            .spawn(move || {
                let result = playback::scan_offline(&root).map_err(|e| format!("{e:#}"));
                let _ = tx.send(Message::Offline(result));
            }) {
            Ok(task) => self.rescan = Some(task),
            Err(error) => app.notify(format!("Cannot scan offline library: {error}"), true),
        }
    }

    fn abort_all(&mut self) {
        for handle in self.search.drain(..) {
            handle.abort();
        }
        abort(&mut self.detail);
        abort(&mut self.sync_task);
        abort(&mut self.player);
        abort(&mut self.download);
        self.rescan.take();
    }
}

async fn login(chat_id: Option<String>, store: &Store, private: bool) -> Result<()> {
    if private {
        bail!("Disable private mode before connecting");
    }
    if Account::load(&store.dir)?.is_some() {
        bail!("Disconnect the current bot first");
    }
    eprintln!("First device: create a dedicated bot with @BotFather and send /start to it.");
    eprintln!(
        "Other devices: paste the secret alib1 connection key from Settings / `anime-levisione account`."
    );
    let credential = if io::stdin().is_terminal() {
        rpassword::prompt_password("Bot token or connection key: ")?
    } else {
        use std::io::Read;
        let mut value = String::new();
        io::stdin().take(8192).read_to_string(&mut value)?;
        value
    };
    let account =
        sync::Client::connect(&credential, chat_id.as_deref().unwrap_or_default()).await?;
    account.save(&store.dir)?;
    println!(
        "Connected. Save the secret key with `anime-levisione account` before syncing other devices."
    );
    sync_library(store, private).await
}

async fn sync_library(store: &Store, private: bool) -> Result<()> {
    if private {
        bail!("Sync is disabled in private mode");
    }
    let mut account = Account::load(&store.dir)?.context("Connect your Telegram bot first")?;
    let outcome = sync::Client::new(account.clone())?
        .sync(&store.library)
        .await?;
    let mut library = store.library.clone();
    outcome.apply(&mut library)?;
    store.save(&library)?;
    account.mark_initialized();
    account.save(&store.dir)?;
    println!("Library synchronized with your Telegram bot.");
    Ok(())
}

async fn search_cli(
    registry: Registry,
    query: String,
    json: bool,
    only: Option<ProviderId>,
) -> Result<()> {
    if query.trim().is_empty() {
        bail!("Search query cannot be empty");
    }
    let requests = ProviderId::ALL
        .into_iter()
        .filter(|&id| only.is_none_or(|p| p == id))
        .map(|id| {
            let registry = registry.clone();
            let query = query.clone();
            async move {
                let provider = registry.ready(id).await;
                (id, provider::bounded(provider.search(&query)).await)
            }
        });
    let mut results = Vec::new();
    let mut successes = 0;
    for (id, result) in futures_util::future::join_all(requests).await {
        match result {
            Ok(mut animes) => {
                successes += 1;
                results.append(&mut animes);
            }
            Err(error) => eprintln!("{id}: {error:#}"),
        }
    }
    if successes == 0 {
        bail!(
            "All selected providers failed. Run `anime-levisione doctor` or check URLs in config.toml."
        );
    }
    model::sort_by_rank(&mut results, &query);
    if json {
        println!("{}", serde_json::to_string_pretty(&results)?);
    } else if results.is_empty() {
        println!("No results. Try a shorter title or another spelling.");
    } else {
        for anime in results {
            println!(
                "{}  {}  {}  {}",
                anime.provider.short(),
                anime.audio(),
                anime.title,
                anime.id
            );
        }
    }
    Ok(())
}

async fn doctor(config: &Config, registry: &Registry, store: &Store) -> Result<()> {
    println!(
        "anime-levisione {}\nConfig: {}\nDownloads: {}",
        env!("CARGO_PKG_VERSION"),
        store.dir.display(),
        config.download_dir.display()
    );
    for (label, exe, args, unavailable) in [
        (
            "Player",
            &*config.player,
            vec!["--version"],
            "install mpv or VLC, or set player in config.toml",
        ),
        (
            "Downloader",
            "ffmpeg",
            vec!["-version"],
            "optional unless downloading",
        ),
    ] {
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            tokio::process::Command::new(exe)
                .args(args)
                .kill_on_drop(true)
                .output(),
        )
        .await;
        let ok = matches!(result, Ok(Ok(ref o)) if o.status.success());
        if ok {
            println!("OK {label}: {exe}");
        } else {
            println!("!! {label}: {exe} not available — {unavailable}");
        }
    }
    let checks = ProviderId::ALL.map(|id| {
        let registry = registry.clone();
        async move {
            let provider = registry.ready(id).await;
            (
                id,
                registry.resolution(id),
                provider::bounded(provider.latest()).await,
            )
        }
    });
    let mut healthy = 0;
    for (id, resolution, result) in futures_util::future::join_all(checks).await {
        println!("Domain {id}: {}", resolution.describe());
        match result {
            Ok(items) => {
                healthy += 1;
                println!("OK {id}: {} latest titles", items.len());
            }
            Err(error) => println!("!! {id}: {error:#}"),
        }
    }
    if healthy == 0 {
        bail!("No provider is reachable");
    }
    match Account::load(&store.dir)? {
        Some(account) => println!(
            "-- {} · use `anime-levisione sync` to check remote sync",
            account.label()
        ),
        None => {
            println!("-- Telegram: local only; `anime-levisione login` to connect a personal bot")
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote_media(path: &str) -> Media {
        Media::Remote(provider::Stream {
            url: format!("https://media.example/{path}")
                .parse()
                .expect("test URL"),
            referer: "https://player.example/".into(),
        })
    }

    #[test]
    fn sync_and_mouse_flags_parse_cleanly_without_token_args() {
        assert!(matches!(
            Cli::try_parse_from(["anime-levisione", "sync"])
                .expect("CLI")
                .command,
            Some(Commands::Sync)
        ));
        assert!(
            Cli::try_parse_from(["anime-levisione", "--mouse"])
                .expect("CLI")
                .mouse
        );
        assert!(
            Cli::try_parse_from(["anime-levisione", "login", "--token", "secret"]).is_err(),
            "credentials never belong in process arguments"
        );
    }

    #[tokio::test]
    async fn preferred_audio_auto_picks_unless_forced_or_absent() -> Result<()> {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let tracks = audio::hls_tracks(
            "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,LANGUAGE=\"ita\",NAME=\"Italian\"\n#EXT-X-MEDIA:TYPE=AUDIO,LANGUAGE=\"eng\",NAME=\"English\"",
        )?;

        // Matching preference auto-selects without prompting.
        let picked = choose_audio(
            AudioChoice {
                target: AudioTarget::Playback,
                request_id: 7,
                preferred: Some("eng"),
                force_pick: false,
            },
            tracks.clone(),
            &tx,
        )
        .await?
        .expect("preferred track");
        assert_eq!(picked.language.as_deref(), Some("eng"));
        assert!(
            rx.try_recv().is_err(),
            "no modal prompt when preferred matches"
        );

        // force_pick overrides preferred_audio and opens the picker.
        let task = tokio::spawn({
            let tracks = tracks.clone();
            let tx = tx.clone();
            async move {
                choose_audio(
                    AudioChoice {
                        target: AudioTarget::Playback,
                        request_id: 8,
                        preferred: Some("eng"),
                        force_pick: true,
                    },
                    tracks,
                    &tx,
                )
                .await
            }
        });
        match rx.recv().await.expect("forced prompt") {
            Message::ChooseAudio {
                target: AudioTarget::Playback,
                request_id: 8,
                tracks,
                reply,
            } => {
                reply.send(Some(tracks[0].clone())).expect("reply");
            }
            _ => panic!("expected playback audio prompt"),
        }
        assert_eq!(
            task.await??.expect("track").language.as_deref(),
            Some("ita")
        );

        // Missing preferred language falls back to prompting.
        let task = tokio::spawn({
            let tx = tx.clone();
            async move {
                choose_audio(
                    AudioChoice {
                        target: AudioTarget::Download,
                        request_id: 9,
                        preferred: Some("fra"),
                        force_pick: false,
                    },
                    tracks,
                    &tx,
                )
                .await
            }
        });
        match rx.recv().await.expect("fallback prompt") {
            Message::ChooseAudio {
                target: AudioTarget::Download,
                request_id: 9,
                tracks,
                reply,
            } => {
                reply.send(Some(tracks[1].clone())).expect("reply");
            }
            _ => panic!("expected download audio prompt"),
        }
        assert_eq!(
            task.await??.expect("track").language.as_deref(),
            Some("eng")
        );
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
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (episode, _) = pick_variant(
            resolved,
            AudioChoice {
                target: AudioTarget::Playback,
                request_id: 7,
                preferred: Some("jpn"),
                force_pick: false,
            },
            &tx,
        )
        .await?;
        assert_eq!(episode.id, "2");
        assert!(
            rx.try_recv().is_err(),
            "no prompt when variant matches preference"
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
        use std::sync::atomic::{AtomicBool, Ordering};
        let refreshed = Arc::new(AtomicBool::new(false));
        let flag = refreshed.clone();
        let task = tokio::spawn(async move {
            prepare_audio(
                remote_media("old.mp4"),
                || async move {
                    flag.store(true, Ordering::SeqCst);
                    Ok(remote_media("fresh.mp4"))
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
        tokio::time::sleep(Duration::from_millis(20)).await;
        task.abort();
        assert!(matches!(task.await, Err(error) if error.is_cancelled()));
        tokio::time::sleep(Duration::from_millis(550)).await;
        assert!(!refreshed.load(Ordering::SeqCst));
    }

    #[test]
    fn failed_sync_save_waits_for_debounce_and_rescans_coalesce() -> Result<()> {
        use anime_levisione_core::store::Library;
        let dir = tempfile::tempdir()?;
        let store = Store::open(Some(dir.path().into()))?;
        std::fs::create_dir(dir.path().join("library.json"))?;
        let mut app = App::new(
            store.config.clone(),
            Library::default(),
            "test".into(),
            false,
        );
        app.sync.identity = Some("account".into());
        let (tx, _) = mpsc::unbounded_channel();
        let mut effects = Effects {
            store: Some(store),
            registry: None,
            account: None,
            sync_task: None,
            sync_pending: true,
            tx,
            search: Vec::new(),
            detail: None,
            player: None,
            download: None,
            rescan: None,
            rescan_pending: false,
            demo_catalog: Vec::new(),
            progress_dirty: false,
            last_save: Instant::now(),
        };
        effects.start_pending_sync(&mut app);
        assert!(effects.progress_dirty);
        assert!(!effects.sync_pending);
        assert!(effects.sync_task.is_none());
        Ok(())
    }

    #[test]
    fn save_config_action_persists_updated_settings() -> Result<()> {
        use anime_levisione_core::store::Library;
        let dir = tempfile::tempdir()?;
        let store = Store::open(Some(dir.path().into()))?;
        let mut app = App::new(
            store.config.clone(),
            Library::default(),
            "test".into(),
            false,
        );
        let (tx, _) = mpsc::unbounded_channel();
        let mut effects = Effects {
            store: Some(store),
            registry: None,
            account: None,
            sync_task: None,
            sync_pending: false,
            tx,
            search: Vec::new(),
            detail: None,
            player: None,
            download: None,
            rescan: None,
            rescan_pending: false,
            demo_catalog: Vec::new(),
            progress_dirty: false,
            last_save: Instant::now(),
        };
        app.config.private = true;
        app.config.preferred_audio = Some("ita".into());
        app.config.mouse = true;
        effects.apply(vec![Action::SaveConfig], &mut app);
        drop(effects);
        let reopened = Store::open(Some(dir.path().into()))?;
        assert!(reopened.config.private);
        assert_eq!(reopened.config.preferred_audio.as_deref(), Some("ita"));
        assert!(reopened.config.mouse);
        Ok(())
    }
}
