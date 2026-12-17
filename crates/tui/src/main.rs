//! Binary entry point, CLI subcommands, and async effect runner for the TUI.

use std::collections::VecDeque;
use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anime_levisione::app::{Action, App, Focus, Tab};
use anime_levisione::demo;
use anime_levisione::events::{AudioTarget, Message};
use anime_levisione::input::Input;
use anime_levisione::playback;
use anime_levisione::ui;
use anime_levisione_core::diagnostics::{self, DiagnosticEvent};
use anime_levisione_core::model::{self, Anime, ProviderId};
use anime_levisione_core::provider::Registry;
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
    /// Enable mouse click/scroll capture in the TUI (on by default)
    #[arg(long)]
    mouse: bool,
    /// Disable mouse capture, restoring normal terminal text selection
    #[arg(long)]
    no_mouse: bool,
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
    /// Connect a personal Telegram bot using its @BotFather token (stdin)
    Login {
        /// Optional private Telegram chat ID; otherwise detected after a recent /start
        #[arg(long)]
        chat_id: Option<String>,
    },
    /// Merge the remote Telegram library with local lists and progress
    Sync,
    /// Disconnect locally, keeping local and Telegram libraries
    Logout,
}

#[tokio::main]
async fn main() -> Result<()> {
    let result = run().await;
    if let Err(error) = &result {
        diagnostics::record(DiagnosticEvent::Error {
            failure: diagnostics::failure(error),
            detail: diagnostics::safe_detail(error),
        });
    }
    diagnostics::record(DiagnosticEvent::Lifecycle {
        phase: "session_ended".into(),
    });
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
    if cli.no_mouse {
        config.mouse = false;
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

fn report_relocation(
    provider: ProviderId,
    relocated: Option<String>,
    tx: &mpsc::UnboundedSender<Message>,
) {
    if let Some(url) = relocated {
        let _ = tx.send(Message::DomainMoved { provider, url });
    }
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
                                let result = match registry.catalog(id, query.as_deref()).await {
                                    Ok(call) => {
                                        report_relocation(id, call.relocated, &tx);
                                        Ok(call.value)
                                    }
                                    Err(error) => Err(format!("{error:#}")),
                                };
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
                            let provider_id = anime.provider;
                            let result = match registry.episodes(anime).await {
                                Ok(call) => {
                                    report_relocation(provider_id, call.relocated, &tx);
                                    Ok(call.value)
                                }
                                Err(error) => Err(format!("{error:#}")),
                            };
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
                        let choice = playback::AudioChoice {
                            target: AudioTarget::Playback,
                            request_id,
                            preferred: config.preferred_audio.as_deref(),
                            force_pick: force_audio_picker,
                        };
                        playback::play_episode(
                            registry,
                            &config,
                            playback::PlayJob {
                                anime,
                                episode,
                                variants,
                                local,
                                resume,
                            },
                            choice,
                            &playback::audio_chooser(&tx),
                            playback::sink(tx.clone()),
                        )
                        .await;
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
                        let choice = playback::AudioChoice {
                            target: AudioTarget::Download,
                            request_id,
                            preferred: config.preferred_audio.as_deref(),
                            force_pick: force_audio_picker,
                        };
                        playback::download_episode(
                            registry,
                            &config,
                            playback::DownloadJob {
                                anime,
                                episode,
                                variants,
                            },
                            choice,
                            &playback::audio_chooser(&tx),
                            playback::sink(tx.clone()),
                        )
                        .await;
                    }));
                }
                Action::Sync => {
                    if app.sync_enabled() {
                        self.sync_pending = true;
                    }
                }
                Action::Connect { token, chat_id } => {
                    if app.config.private || app.demo || self.account.is_some() {
                        continue;
                    }
                    let tx = self.tx.clone();
                    abort(&mut self.sync_task);
                    self.sync_task = Some(tokio::spawn(async move {
                        let result = sync::Client::connect(&token, &chat_id)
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
                            app.modal = None;
                            app.notify("Connected to Telegram · syncing library…", false);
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
    eprintln!("Create a dedicated bot with @BotFather and send /start to it.");
    eprintln!("Paste the same bot token on every device you want to sync.");
    let token = if io::stdin().is_terminal() {
        rpassword::prompt_password("Bot token: ")?
    } else {
        use std::io::Read;
        let mut value = String::new();
        io::stdin().take(8192).read_to_string(&mut value)?;
        value
    };
    let account = sync::Client::connect(&token, chat_id.as_deref().unwrap_or_default()).await?;
    account.save(&store.dir)?;
    println!("Connected. Paste the same @BotFather token on your other devices to sync.");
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
                (
                    id,
                    registry.catalog(id, Some(&query)).await.map(|c| c.value),
                )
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
            let result = registry.catalog(id, None).await.map(|c| c.value);
            (id, registry.resolution(id), result)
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
