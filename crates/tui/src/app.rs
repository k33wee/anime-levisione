//! Application state machine for the two-pane terminal UI.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::time::{Duration, Instant};

use anime_levisione_core::audio::AudioTrack;
use anime_levisione_core::model::{self, Anime, Episode, ProviderId};
use anime_levisione_core::provider::Media;
use anime_levisione_core::store::{Config, Library, Progress};
use anime_levisione_core::sync::Account;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use ratatui::widgets::ListState;
use tokio::sync::oneshot;

use crate::events::{AudioTarget, Message};
use crate::input::Input;
use crate::playback::{self, OfflineEpisode};

const MAX_NOTICES: usize = 30;
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(350);
const DETAIL_DEBOUNCE: Duration = Duration::from_millis(180);
const SYNC_INTERVAL: Duration = Duration::from_secs(60);

/// Tabs displayed in the left-hand titles pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab {
    Discover,
    Continue,
    Watchlist,
    Offline,
}

impl Tab {
    pub const ALL: [Self; 4] = [
        Self::Discover,
        Self::Continue,
        Self::Watchlist,
        Self::Offline,
    ];

    /// Zero-based slot index into per-tab UI state arrays.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Discover => 0,
            Self::Continue => 1,
            Self::Watchlist => 2,
            Self::Offline => 3,
        }
    }

    /// Number key shortcut (`1`–`4`) for this tab.
    #[must_use]
    pub const fn shortcut(self) -> char {
        match self {
            Self::Discover => '1',
            Self::Continue => '2',
            Self::Watchlist => '3',
            Self::Offline => '4',
        }
    }

    /// Display label; tab 1 switches between "Discover" and "Search".
    #[must_use]
    pub const fn label(self, has_query: bool) -> &'static str {
        match self {
            Self::Discover if has_query => "Search",
            Self::Discover => "Discover",
            Self::Continue => "Continue",
            Self::Watchlist => "Watchlist",
            Self::Offline => "Offline",
        }
    }

    /// Cycle to the next or previous tab.
    #[must_use]
    pub const fn step(self, backwards: bool) -> Self {
        let len = Self::ALL.len();
        let next = (self.index() + if backwards { len - 1 } else { 1 }) % len;
        Self::ALL[next]
    }
}

/// Active keyboard focus across the two-pane layout and inline inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Search,
    Titles,
    Episodes,
    EpisodeFilter,
}

/// Subtitle/dub filter applied to visible title lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFilter {
    All,
    Sub,
    Dub,
}

impl AudioFilter {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All audio",
            Self::Sub => "Sub ITA",
            Self::Dub => "Dub ITA",
        }
    }

    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::All => Self::Sub,
            Self::Sub => Self::Dub,
            Self::Dub => Self::All,
        }
    }
}

/// How an episode playback request should handle resume and audio selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayMode {
    Resume,
    Restart,
    ChooseAudio,
}

/// Interactive rows inside [`Modal::Settings`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingRow {
    Player,
    PreferredAudio,
    PrivateMode,
    Mouse,
    TelegramConnectOrSync,
    TelegramShowKey,
    TelegramDisconnect,
}

/// Active modal dialog, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modal {
    Help,
    Settings,
    Diagnostics,
    Synopsis,
    Audio,
    Login,
    ConnectionKey,
    Quit,
}

/// Pending audio-track choice waiting on a background task's reply channel.
pub struct AudioPrompt {
    pub target: AudioTarget,
    pub tracks: Vec<AudioTrack>,
    pub state: ListState,
    reply: oneshot::Sender<Option<AudioTrack>>,
}

/// Per-provider search or latest-releases status.
#[derive(Debug, Clone)]
pub struct SourceStatus {
    pub provider: ProviderId,
    pub pending: bool,
    pub count: usize,
    pub error: Option<String>,
}

/// Entry stored in the notice ring buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub error: bool,
}

/// Episode waiting to download once the current download finishes.
#[derive(Debug, Clone)]
pub struct QueuedDownload {
    pub anime: Anime,
    pub episode: Episode,
    pub variants: Vec<Episode>,
}

/// Catalog, query, and filter state.
pub struct SearchState {
    pub query: Input,
    pub history_index: Option<usize>,
    pub pending: Option<Instant>,
    pub generation: u64,
    pub catalog_is_search: bool,
    generation_has_results: bool,
    pub discovered: Vec<Anime>,
    pub searched: Vec<Anime>,
    pub statuses: Vec<SourceStatus>,
    pub provider_filter: Option<ProviderId>,
    pub audio_filter: AudioFilter,
}

impl Default for SearchState {
    fn default() -> Self {
        Self {
            query: Input::default(),
            history_index: None,
            pending: None,
            generation: 0,
            catalog_is_search: false,
            generation_has_results: false,
            discovered: Vec::new(),
            searched: Vec::new(),
            statuses: Vec::new(),
            provider_filter: None,
            audio_filter: AudioFilter::All,
        }
    }
}

/// Active player tracking state.
#[derive(Default)]
pub struct PlaybackState {
    pub active: bool,
    pub id: u64,
    pub label: String,
}

/// Active download and queued episodes state.
#[derive(Default)]
pub struct DownloadState {
    pub active: bool,
    pub id: u64,
    pub label: String,
    pub target: String,
    pub progress: String,
    pub queue: VecDeque<QueuedDownload>,
}

/// Personal Telegram sync UI state.
pub struct SyncState {
    pub identity: Option<String>,
    pub label: String,
    pub error: Option<String>,
    pub connection_key: String,
    pub next_sync: Instant,
}

impl Default for SyncState {
    fn default() -> Self {
        Self {
            identity: None,
            label: String::new(),
            error: None,
            connection_key: String::new(),
            next_sync: Instant::now(),
        }
    }
}

/// Inputs for the Telegram login modal.
pub struct LoginForm {
    pub chat_id: Input,
    pub token: Input,
    pub field: u8,
    pub busy: bool,
}

impl Default for LoginForm {
    fn default() -> Self {
        Self {
            chat_id: Input::default(),
            token: Input::with_capacity(4096),
            field: 1,
            busy: false,
        }
    }
}

/// Hit-test geometry recorded during the most recent frame when mouse is enabled.
#[derive(Debug, Default)]
pub struct HitRegions {
    pub search_bar: Rect,
    pub tabs: Vec<(Tab, Rect)>,
    pub titles: Rect,
    pub titles_offset: usize,
    pub episodes: Rect,
    pub episodes_offset: usize,
    pub audio_rows: Vec<(Rect, usize)>,
}

/// Side effects requested by [`App`] and executed by the runtime layer.
#[derive(Clone)]
pub enum Action {
    Catalog {
        generation: u64,
        query: Option<String>,
    },
    Episodes(Anime),
    Play {
        request_id: u64,
        anime: Anime,
        episode: Episode,
        /// The episode plus its alternative audio versions, in preference order.
        variants: Vec<Episode>,
        local: Option<Media>,
        resume: f64,
        force_audio_picker: bool,
    },
    Download {
        request_id: u64,
        anime: Anime,
        episode: Episode,
        variants: Vec<Episode>,
        force_audio_picker: bool,
    },
    Connect {
        credential: String,
        chat_id: String,
    },
    AdoptAccount(Account),
    Sync,
    Disconnect,
    ShowConnectionKey,
    Save,
    SaveConfig,
    /// Library save for high-frequency player progress updates; debounced by the
    /// effects layer instead of fsync-ing on every ~2 s report.
    SaveProgress,
    SetMouse(bool),
    CancelPlayback,
    CancelDownload,
    Rescan,
    Quit,
}

/// Human-readable binary byte size (`1.4 GiB`, `512 MiB`, `42 KiB`).
fn size_label(bytes: u64) -> String {
    const UNIT: f64 = 1024.0;
    let value = bytes as f64;
    if value >= UNIT * UNIT * UNIT {
        format!("{:.1} GiB", value / (UNIT * UNIT * UNIT))
    } else if value >= UNIT * UNIT {
        format!("{:.1} MiB", value / (UNIT * UNIT))
    } else if value >= UNIT {
        format!("{:.0} KiB", value / UNIT)
    } else {
        format!("{bytes} B")
    }
}

/// Cycle the preferred audio setting in Settings.
fn next_preferred_audio(current: Option<&str>) -> Option<String> {
    match current {
        None => Some("ita".into()),
        Some("ita") => Some("jpn".into()),
        Some("jpn") => Some("eng".into()),
        _ => None,
    }
}

/// Human-readable label for a preferred audio code.
#[must_use]
pub fn preferred_audio_label(preferred: Option<&str>) -> String {
    match preferred {
        None => "Ask every time".into(),
        Some("ita") => "Italian (ita)".into(),
        Some("jpn") => "Japanese (jpn)".into(),
        Some("eng") => "English (eng)".into(),
        Some(other) => format!("Custom ({other})"),
    }
}

/// Pure TUI state machine.
pub struct App {
    pub config: Config,
    pub library: Library,
    pub data_path: String,
    pub demo: bool,
    pub tab: Tab,
    pub focus: Focus,
    pub search: SearchState,
    pub titles_states: [ListState; 4],
    pub episodes_state: ListState,
    pub episode_filter: Input,
    pub details: HashMap<String, (Anime, Vec<Episode>)>,
    pub detail_error: Option<String>,
    pub detail_loading: bool,
    pub detail_pending: Option<Instant>,
    pub offline: Vec<OfflineEpisode>,
    pub playback: PlaybackState,
    pub download: DownloadState,
    pub sync: SyncState,
    pub login: LoginForm,
    pub modal: Option<Modal>,
    pub settings_selected: usize,
    pub synopsis_scroll: u16,
    pub audio_prompt: Option<AudioPrompt>,
    pub notices: VecDeque<Notice>,
    pub update: Option<(String, String)>,
    pub tick: usize,
    pub hit_regions: HitRegions,
}

impl App {
    #[must_use]
    pub fn new(config: Config, library: Library, data_path: String, demo: bool) -> Self {
        let mut notices = VecDeque::with_capacity(MAX_NOTICES);
        notices.push_back(Notice {
            text: "Press / to search, 1-4 for tabs, , for settings, ? for help.".into(),
            error: false,
        });
        Self {
            config,
            library,
            data_path,
            demo,
            tab: Tab::Discover,
            focus: Focus::Titles,
            search: SearchState::default(),
            titles_states: std::array::from_fn(|_| ListState::default()),
            episodes_state: ListState::default(),
            episode_filter: Input::default(),
            details: HashMap::new(),
            detail_error: None,
            detail_loading: false,
            detail_pending: None,
            offline: Vec::new(),
            playback: PlaybackState::default(),
            download: DownloadState::default(),
            sync: SyncState::default(),
            login: LoginForm::default(),
            modal: None,
            settings_selected: 0,
            synopsis_scroll: 0,
            audio_prompt: None,
            notices,
            update: None,
            tick: 0,
            hit_regions: HitRegions::default(),
        }
    }

    #[must_use]
    pub fn has_query(&self) -> bool {
        !self.search.query.value.trim().is_empty()
    }

    #[must_use]
    pub fn latest_notice(&self) -> Option<&Notice> {
        self.notices.back()
    }

    #[must_use]
    pub fn titles_state(&self) -> &ListState {
        &self.titles_states[self.tab.index()]
    }

    pub fn titles_state_mut(&mut self) -> &mut ListState {
        &mut self.titles_states[self.tab.index()]
    }

    /// Record a status notice in the ring buffer.
    pub fn notify(&mut self, text: impl Into<String>, error: bool) {
        if self.notices.len() >= MAX_NOTICES {
            self.notices.pop_front();
        }
        self.notices.push_back(Notice {
            text: text.into(),
            error,
        });
    }

    /// Rows currently selectable inside [`Modal::Settings`].
    #[must_use]
    pub fn setting_rows(&self) -> Vec<SettingRow> {
        let mut rows = vec![
            SettingRow::Player,
            SettingRow::PreferredAudio,
            SettingRow::PrivateMode,
            SettingRow::Mouse,
            SettingRow::TelegramConnectOrSync,
        ];
        if self.sync.identity.is_some() {
            rows.push(SettingRow::TelegramShowKey);
            rows.push(SettingRow::TelegramDisconnect);
        }
        rows
    }

    /// Filtered titles for the active tab.
    #[must_use]
    pub fn visible_titles(&self) -> Vec<Anime> {
        let raw: Vec<Anime> = match self.tab {
            Tab::Discover if self.has_query() => self.search.searched.clone(),
            Tab::Discover => self.search.discovered.clone(),
            Tab::Continue => self
                .library
                .history
                .iter()
                .map(|entry| entry.anime.clone())
                .collect(),
            Tab::Watchlist => self.library.watchlist.clone(),
            Tab::Offline => {
                let mut titles = Vec::new();
                for entry in &self.offline {
                    if !titles.iter().any(|a: &Anime| a.key() == entry.anime.key()) {
                        titles.push(entry.anime.clone());
                    }
                }
                titles
            }
        };
        raw.into_iter()
            .filter(|anime| {
                self.search
                    .provider_filter
                    .is_none_or(|provider| anime.provider == provider)
            })
            .filter(|anime| match self.search.audio_filter {
                AudioFilter::All => true,
                AudioFilter::Sub => !anime.dub,
                AudioFilter::Dub => anime.dub,
            })
            .collect()
    }

    #[must_use]
    pub fn selected_anime(&self) -> Option<Anime> {
        let index = self.titles_state().selected()?;
        self.visible_titles().into_iter().nth(index)
    }

    #[must_use]
    pub fn detail(&self) -> Option<&(Anime, Vec<Episode>)> {
        let key = self.selected_anime()?.key();
        self.details.get(&key)
    }

    /// Deduplicated episodes (one row per episode number) matching the filter.
    #[must_use]
    pub fn visible_episodes(&self) -> Vec<Episode> {
        let query = model::normalize(&self.episode_filter.value);
        let Some((_, episodes)) = self.detail() else {
            return Vec::new();
        };
        let mut seen = HashSet::new();
        episodes
            .iter()
            .filter(|episode| {
                query.is_empty() || model::normalize(&episode.label()).contains(&query)
            })
            .filter(|episode| seen.insert(episode.number.as_str()))
            .cloned()
            .collect()
    }

    #[must_use]
    pub fn selected_episode(&self) -> Option<Episode> {
        let index = self.episodes_state.selected()?;
        self.visible_episodes().into_iter().nth(index)
    }

    fn selected_with_variants(&self) -> Option<(Anime, Vec<Episode>)> {
        let (anime, episodes) = self.detail()?;
        let episode = self.selected_episode()?;
        Some((anime.clone(), model::variants(episodes, &episode)))
    }

    #[must_use]
    pub fn sync_enabled(&self) -> bool {
        !self.demo && !self.config.private && self.sync.identity.is_some()
    }

    #[must_use]
    pub fn needs_tick_redraw(&self) -> bool {
        self.download.active
            || self.search.statuses.iter().any(|s| s.pending)
            || self.search.pending.is_some()
            || self.detail_pending.is_some()
    }

    /// Start fetching either latest releases (`None`) or search results (`Some`).
    pub fn start_catalog(&mut self, query: Option<String>) -> Vec<Action> {
        self.search.generation += 1;
        self.search.catalog_is_search = query.is_some();
        self.search.generation_has_results = false;
        self.search.statuses = ProviderId::ALL
            .into_iter()
            .map(|provider| SourceStatus {
                provider,
                pending: true,
                count: 0,
                error: None,
            })
            .collect();
        self.search.pending = None;
        vec![Action::Catalog {
            generation: self.search.generation,
            query,
        }]
    }

    /// Switch the left pane tab while preserving per-tab selection state.
    pub fn switch_tab(&mut self, tab: Tab) -> Vec<Action> {
        let old_tab = self.tab;
        if old_tab != tab && (old_tab == Tab::Offline || tab == Tab::Offline) {
            for entry in &self.offline {
                self.details.remove(&entry.anime.key());
            }
        }
        self.tab = tab;
        self.focus = Focus::Titles;
        self.episode_filter = Input::default();
        self.clamp_title_selection();
        self.selection_changed();
        match tab {
            Tab::Discover if !self.has_query() && self.search.discovered.is_empty() => {
                self.start_catalog(None)
            }
            Tab::Discover if self.has_query() && self.search.searched.is_empty() => {
                self.start_catalog(Some(self.search.query.value.trim().to_owned()))
            }
            Tab::Offline => vec![Action::Rescan],
            _ => vec![],
        }
    }

    /// Re-clamp selection for the active tab and schedule detail loading.
    pub fn refresh_selection(&mut self) {
        self.clamp_title_selection();
        self.selection_changed();
    }

    fn clamp_title_selection(&mut self) {
        let count = self.visible_titles().len();
        let state = self.titles_state_mut();
        state.select(if count == 0 {
            None
        } else {
            Some(state.selected().unwrap_or(0).min(count - 1))
        });
    }

    fn selection_changed(&mut self) {
        self.detail_error = None;
        self.synopsis_scroll = 0;
        self.episodes_state.select(Some(0));
        self.detail_loading = self.selected_anime().is_some() && self.detail().is_none();
        self.detail_pending = self
            .detail_loading
            .then(|| Instant::now() + DETAIL_DEBOUNCE);
        self.select_resume();
    }

    fn select_resume(&mut self) {
        let Some(anime) = self.selected_anime() else {
            return;
        };
        let Some(history) = self
            .library
            .history
            .iter()
            .find(|h| h.anime.key() == anime.key())
        else {
            return;
        };
        let episodes = self.visible_episodes();
        if let Some(index) = episodes
            .iter()
            .position(|e| e.number == history.last_episode)
        {
            let completed = history
                .progress
                .get(&history.last_episode)
                .is_some_and(|p| p.completed);
            self.episodes_state.select(Some(if completed {
                (index + 1).min(episodes.len().saturating_sub(1))
            } else {
                index
            }));
        }
    }

    /// Periodic timer tick for debounced search, detail fetch, and sync.
    pub fn on_tick(&mut self) -> Vec<Action> {
        self.tick = self.tick.wrapping_add(1);
        let mut actions = Vec::new();
        if self.search.pending.is_some_and(|at| Instant::now() >= at) {
            let query = self.search.query.value.trim().to_owned();
            if !query.is_empty() {
                actions.extend(self.start_catalog(Some(query)));
            } else {
                self.search.pending = None;
            }
        }
        if self.detail_pending.is_some_and(|at| Instant::now() >= at) {
            self.detail_pending = None;
            if let Some(anime) = self.selected_anime() {
                if self.tab == Tab::Offline {
                    let episodes = self
                        .offline
                        .iter()
                        .filter(|entry| entry.anime.key() == anime.key())
                        .map(|entry| entry.episode.clone())
                        .collect();
                    self.details.insert(anime.key(), (anime, episodes));
                    self.detail_loading = false;
                    self.select_resume();
                } else {
                    actions.push(Action::Episodes(anime));
                }
            }
        }
        if self.sync_enabled() && Instant::now() >= self.sync.next_sync {
            self.sync.next_sync = Instant::now() + SYNC_INTERVAL;
            actions.push(Action::Sync);
        }
        actions
    }

    /// Mark the search input changed, keeping prior results visible until the
    /// debounced search returns (avoiding blank flicker while typing).
    pub fn search_changed(&mut self, keep_history_index: bool) {
        self.search.generation += 1;
        if !keep_history_index {
            self.search.history_index = None;
        }
        self.tab = Tab::Discover;
        if self.has_query() {
            self.search.pending = Some(Instant::now() + SEARCH_DEBOUNCE);
        } else {
            self.search.pending = None;
            self.search.searched.clear();
            self.search.statuses.clear();
            self.refresh_selection();
        }
    }

    /// Handle an asynchronous message from a background task.
    pub fn message(&mut self, message: Message) -> Vec<Action> {
        match message {
            Message::DomainMoved { provider, url } => {
                match provider {
                    ProviderId::AnimeWorld => self.config.animeworld_url = url.clone(),
                    ProviderId::AnimeUnity => self.config.animeunity_url = url.clone(),
                    ProviderId::StreamingCommunity => {
                        self.config.streamingcommunity_url = url.clone();
                    }
                }
                self.notify(format!("{provider} moved to {url}; retrying"), false);
            }
            Message::UpdateAvailable { version, url } => {
                self.update = Some((version.clone(), url));
                self.notify(format!("Update available: v{version}"), false);
            }
            Message::Synced(result) => {
                if !self.sync_enabled() {
                    return Vec::new();
                }
                match result {
                    Ok(outcome) if self.sync.identity.as_deref() == Some(&outcome.identity) => {
                        let mut next = self.library.clone();
                        match outcome.apply(&mut next) {
                            Ok(()) => {
                                self.library = next;
                                self.sync.error = None;
                                self.refresh_selection();
                                return vec![Action::Save];
                            }
                            Err(error) => self.sync.error = Some(format!("{error:#}")),
                        }
                    }
                    Ok(_) => {}
                    Err(error) => {
                        self.sync.error = Some(error.clone());
                        self.notify(format!("Sync: {error}"), true);
                    }
                }
            }
            Message::Login(result) => {
                self.login.busy = false;
                self.login.token = Input::with_capacity(4096);
                match result {
                    Ok(account) if !self.config.private && !self.demo => {
                        return vec![Action::AdoptAccount(account)];
                    }
                    Ok(_) => self.notify("Sync is disabled in private/demo mode", true),
                    Err(error) => self.notify(format!("Telegram connection failed: {error}"), true),
                }
            }
            Message::Catalog {
                generation,
                provider,
                result,
            } => {
                if generation != self.search.generation {
                    return Vec::new();
                }
                let old_key = self.selected_anime().map(|anime| anime.key());
                if let Some(status) = self
                    .search
                    .statuses
                    .iter_mut()
                    .find(|s| s.provider == provider)
                {
                    status.pending = false;
                    match result {
                        Ok(mut results) => {
                            status.count = results.len();
                            if !self.search.generation_has_results {
                                if self.search.catalog_is_search {
                                    self.search.searched.clear();
                                } else {
                                    self.search.discovered.clear();
                                }
                                self.search.generation_has_results = true;
                            }
                            let target = if self.search.catalog_is_search {
                                &mut self.search.searched
                            } else {
                                &mut self.search.discovered
                            };
                            target.append(&mut results);
                            if self.search.catalog_is_search {
                                model::sort_by_rank(target, &self.search.query.value);
                            }
                            let mut seen = HashSet::new();
                            target.retain(|anime| seen.insert(anime.key()));
                        }
                        Err(error) => status.error = Some(error),
                    }
                }
                let all_done = self.search.statuses.iter().all(|s| !s.pending);
                if all_done && !self.search.generation_has_results {
                    if self.search.catalog_is_search {
                        self.search.searched.clear();
                    } else {
                        self.search.discovered.clear();
                    }
                }
                if self.tab == Tab::Discover && self.has_query() == self.search.catalog_is_search {
                    let visible = self.visible_titles();
                    let selected = old_key
                        .as_deref()
                        .and_then(|key| visible.iter().position(|anime| anime.key() == key));
                    self.titles_state_mut()
                        .select(selected.or_else(|| (!visible.is_empty()).then_some(0)));
                    if self.selected_anime().map(|anime| anime.key()) != old_key {
                        self.selection_changed();
                    }
                }
            }
            Message::Episodes { key, result } => {
                if self.tab == Tab::Offline {
                    return Vec::new();
                }
                let is_selected = self
                    .selected_anime()
                    .is_some_and(|anime| anime.key() == key);
                match result {
                    Ok(detail) => {
                        self.details.insert(key, detail);
                        if is_selected {
                            self.detail_loading = false;
                            self.detail_error = None;
                            self.select_resume();
                        }
                    }
                    Err(error) if is_selected => {
                        self.detail_loading = false;
                        self.detail_error = Some(error);
                    }
                    Err(_) => {}
                }
            }
            Message::Offline(result) => match result {
                Ok(offline) => {
                    let old_key = self.selected_anime().map(|anime| anime.key());
                    if self.tab == Tab::Offline {
                        for entry in self.offline.iter().chain(offline.iter()) {
                            self.details.remove(&entry.anime.key());
                        }
                    }
                    self.offline = offline;
                    if self.tab == Tab::Offline {
                        let visible = self.visible_titles();
                        let selected = old_key
                            .as_deref()
                            .and_then(|key| visible.iter().position(|anime| anime.key() == key));
                        self.titles_state_mut()
                            .select(selected.or_else(|| (!visible.is_empty()).then_some(0)));
                        self.selection_changed();
                    }
                }
                Err(error) => self.notify(format!("Cannot read offline library: {error}"), true),
            },
            Message::ChooseAudio {
                target,
                request_id,
                tracks,
                reply,
            } => {
                let valid = match target {
                    AudioTarget::Playback => request_id == self.playback.id && self.playback.active,
                    AudioTarget::Download => request_id == self.download.id && self.download.active,
                };
                if !valid || reply.is_closed() {
                    return Vec::new();
                }
                let selected = tracks.iter().position(|track| track.default).unwrap_or(0);
                self.audio_prompt = Some(AudioPrompt {
                    target,
                    tracks,
                    state: ListState::default().with_selected(Some(selected)),
                    reply,
                });
                if self.modal != Some(Modal::Quit) {
                    self.modal = Some(Modal::Audio);
                }
                let text = match target {
                    AudioTarget::Playback => "Choose an audio language before starting the player",
                    AudioTarget::Download => "Choose the audio language to save in the download",
                };
                self.notify(text, false);
            }
            Message::PlaybackStarted {
                request_id,
                audio,
                warning,
            } => {
                if request_id != self.playback.id {
                    return Vec::new();
                }
                let mut notice = audio.map_or_else(
                    || "Playing in your player".into(),
                    |label| format!("Playing · {label}"),
                );
                if let Some(warning) = warning {
                    notice.push_str(&format!(
                        " · Audio metadata unavailable ({warning}); using player default"
                    ));
                }
                notice.push_str(" · Ctrl+x to stop");
                self.notify(notice, false);
            }
            Message::Progress { anime, progress } => {
                if !self.config.private {
                    let mut progress = progress;
                    progress.completed |= self
                        .library
                        .progress(&anime, &progress.episode)
                        .is_some_and(|p| p.completed);
                    self.library.record(anime, progress);
                    return vec![Action::SaveProgress];
                }
            }
            Message::PlaybackEnded { request_id, result } => {
                if request_id != self.playback.id {
                    return Vec::new();
                }
                self.playback.active = false;
                if self
                    .audio_prompt
                    .as_ref()
                    .is_some_and(|prompt| prompt.target == AudioTarget::Playback)
                {
                    self.audio_prompt = None;
                    if self.modal == Some(Modal::Audio) {
                        self.modal = None;
                    }
                }
                match result {
                    Ok(()) => self.notify(
                        "Player closed. Enter to watch, n for the next episode.",
                        false,
                    ),
                    Err(error) => self.notify(error, true),
                }
            }
            Message::DownloadStarted { request_id, path } => {
                if request_id != self.download.id || !self.download.active {
                    return Vec::new();
                }
                self.download.target = path.clone();
                self.notify(format!("Downloading to {path} · Ctrl+d to cancel"), false);
            }
            Message::DownloadProgress {
                request_id,
                bytes,
                total,
                speed,
            } => {
                if request_id != self.download.id || !self.download.active {
                    return Vec::new();
                }
                let mut text = size_label(bytes);
                if let Some(total) = total.filter(|total| *total > 0) {
                    text.push_str(&format!(" / ~{}", size_label(total)));
                    let percent = ((bytes as f64 / total as f64) * 100.0).floor() as u64;
                    text.push_str(&format!(" · {}%", percent.min(100)));
                }
                if let Some(speed) = speed {
                    text.push_str(&format!(" · {}/s", size_label(speed)));
                }
                self.download.progress = text;
            }
            Message::DownloadEnded { request_id, result } => {
                if request_id != self.download.id || !self.download.active {
                    return Vec::new();
                }
                self.download.active = false;
                self.download.progress.clear();
                self.download.target.clear();
                if self
                    .audio_prompt
                    .as_ref()
                    .is_some_and(|prompt| prompt.target == AudioTarget::Download)
                {
                    self.audio_prompt = None;
                    if self.modal == Some(Modal::Audio) {
                        self.modal = None;
                    }
                }
                let mut actions = Vec::new();
                match result {
                    Ok(path) => {
                        self.notify(format!("Saved {path}"), false);
                        actions.push(Action::Rescan);
                    }
                    Err(error) => self.notify(error, true),
                }
                if let Some(next) = self.download.queue.pop_front() {
                    actions.extend(self.start_download(next.anime, next.episode, next.variants));
                }
                return actions;
            }
            Message::Notice { text, error } => self.notify(text, error),
        }
        Vec::new()
    }

    /// Handle bracketed paste events.
    pub fn paste(&mut self, text: &str) {
        if self.modal == Some(Modal::Login) {
            if self.login.busy {
                return;
            }
            let input = if self.login.field == 0 {
                &mut self.login.chat_id
            } else {
                &mut self.login.token
            };
            input.insert(text);
            return;
        }
        if self.modal.is_some() {
            return;
        }
        if self.focus == Focus::Search {
            self.search.query.insert(text);
            self.search_changed(false);
        } else if self.focus == Focus::EpisodeFilter {
            self.episode_filter.insert(text);
            self.episodes_state.select(Some(0));
        }
    }

    /// Handle mouse click and scroll events when mouse capture is enabled.
    pub fn mouse(&mut self, event: MouseEvent) -> Vec<Action> {
        if self.modal == Some(Modal::Audio) {
            match event.kind {
                MouseEventKind::ScrollUp => self.move_audio(-1),
                MouseEventKind::ScrollDown => self.move_audio(1),
                MouseEventKind::Down(MouseButton::Left) => {
                    let pos = Position::new(event.column, event.row);
                    if let Some((_, index)) = self
                        .hit_regions
                        .audio_rows
                        .iter()
                        .find(|(rect, _)| rect.contains(pos))
                        && let Some(prompt) = self.audio_prompt.as_mut()
                    {
                        prompt.state.select(Some(*index));
                    }
                }
                _ => {}
            }
            return Vec::new();
        }
        if self.modal.is_some() {
            return Vec::new();
        }
        let position = Position::new(event.column, event.row);
        if event.kind == MouseEventKind::Down(MouseButton::Left) {
            if self.hit_regions.search_bar.contains(position) {
                self.focus = Focus::Search;
                return Vec::new();
            }
            if let Some((tab, _)) = self
                .hit_regions
                .tabs
                .iter()
                .find(|(_, rect)| rect.contains(position))
                .copied()
            {
                return self.switch_tab(tab);
            }
        }
        if self.hit_regions.titles.contains(position) {
            self.focus = Focus::Titles;
            match event.kind {
                MouseEventKind::ScrollUp => self.move_selection(-3),
                MouseEventKind::ScrollDown => self.move_selection(3),
                MouseEventKind::Down(MouseButton::Left) => {
                    let index = self.hit_regions.titles_offset
                        + usize::from(event.row - self.hit_regions.titles.y);
                    if index < self.visible_titles().len()
                        && self.titles_state().selected() != Some(index)
                    {
                        self.titles_state_mut().select(Some(index));
                        self.selection_changed();
                    }
                }
                _ => {}
            }
        } else if self.hit_regions.episodes.contains(position) {
            self.focus = Focus::Episodes;
            match event.kind {
                MouseEventKind::ScrollUp => self.move_selection(-3),
                MouseEventKind::ScrollDown => self.move_selection(3),
                MouseEventKind::Down(MouseButton::Left) => {
                    let index = self.hit_regions.episodes_offset
                        + usize::from(event.row - self.hit_regions.episodes.y);
                    if index < self.visible_episodes().len() {
                        self.episodes_state.select(Some(index));
                    }
                }
                _ => {}
            }
        }
        Vec::new()
    }

    /// Handle a keyboard event and return any side effects to run.
    pub fn key(&mut self, key: KeyEvent) -> Vec<Action> {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('c') => return self.quit(),
                KeyCode::Char('x') => return self.cancel_playback(),
                KeyCode::Char('d') => return self.cancel_download(),
                _ => {}
            }
        }
        if let Some(modal) = self.modal {
            return self.modal_key(modal, key);
        }
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
            self.focus = match self.focus {
                Focus::Search => Focus::Titles,
                Focus::Titles => Focus::Episodes,
                Focus::Episodes | Focus::EpisodeFilter => Focus::Titles,
            };
            return Vec::new();
        }
        if self.focus == Focus::Search {
            return self.search_key(key);
        }
        if self.focus == Focus::EpisodeFilter {
            return self.episode_filter_key(key);
        }
        self.browse_key(key)
    }

    fn modal_key(&mut self, modal: Modal, key: KeyEvent) -> Vec<Action> {
        match modal {
            Modal::Audio => {
                let target = self
                    .audio_prompt
                    .as_ref()
                    .map_or(AudioTarget::Playback, |p| p.target);
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => {
                        return match target {
                            AudioTarget::Download => self.cancel_download(),
                            AudioTarget::Playback => self.cancel_playback(),
                        };
                    }
                    KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => self.move_audio(1),
                    KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => self.move_audio(-1),
                    KeyCode::Home | KeyCode::Char('g') => self.move_audio(-1000),
                    KeyCode::End | KeyCode::Char('G') => self.move_audio(1000),
                    KeyCode::Enter => self.confirm_audio(),
                    _ => {}
                }
                Vec::new()
            }
            Modal::Login => {
                if self.login.busy {
                    return Vec::new();
                }
                match key.code {
                    KeyCode::Esc => self.close_modal(),
                    KeyCode::Tab | KeyCode::Down | KeyCode::BackTab | KeyCode::Up => {
                        self.login.field = 1 - self.login.field;
                    }
                    KeyCode::Enter if self.login.field == 0 => {
                        self.login.field = 1;
                    }
                    KeyCode::Enter => {
                        if self.login.token.value.trim().is_empty() {
                            self.notify("Paste your bot token or connection key first", true);
                            return Vec::new();
                        }
                        self.login.busy = true;
                        return vec![Action::Connect {
                            chat_id: self.login.chat_id.value.clone(),
                            credential: self.login.token.value.clone(),
                        }];
                    }
                    _ => {
                        let input = if self.login.field == 0 {
                            &mut self.login.chat_id
                        } else {
                            &mut self.login.token
                        };
                        input.key(key);
                    }
                }
                Vec::new()
            }
            Modal::Settings => self.settings_key(key),
            Modal::Synopsis => {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('i') => self.close_modal(),
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.synopsis_scroll = self.synopsis_scroll.saturating_add(1);
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.synopsis_scroll = self.synopsis_scroll.saturating_sub(1);
                    }
                    _ => {}
                }
                Vec::new()
            }
            Modal::Quit => {
                match key.code {
                    KeyCode::Char('y') | KeyCode::Char('Y') => return vec![Action::Quit],
                    KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc | KeyCode::Char('q') => {
                        self.close_modal();
                    }
                    _ => {}
                }
                Vec::new()
            }
            Modal::Help | Modal::Diagnostics | Modal::ConnectionKey => {
                if matches!(
                    key.code,
                    KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?')
                ) {
                    self.close_modal();
                }
                Vec::new()
            }
        }
    }

    fn settings_key(&mut self, key: KeyEvent) -> Vec<Action> {
        let rows = self.setting_rows();
        if rows.is_empty() {
            self.close_modal();
            return Vec::new();
        }
        self.settings_selected = self.settings_selected.min(rows.len() - 1);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char(',') => self.close_modal(),
            KeyCode::Down | KeyCode::Char('j') => {
                self.settings_selected = (self.settings_selected + 1) % rows.len();
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.settings_selected = (self.settings_selected + rows.len() - 1) % rows.len();
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                let row = rows[self.settings_selected];
                return self.activate_setting(row);
            }
            _ => {}
        }
        Vec::new()
    }

    fn activate_setting(&mut self, row: SettingRow) -> Vec<Action> {
        match row {
            SettingRow::Player => {
                let is_mpv = Path::new(&self.config.player)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("mpv"));
                self.config.player = if is_mpv { "vlc".into() } else { "mpv".into() };
                self.notify(format!("Player set to {}", self.config.player), false);
                vec![Action::SaveConfig]
            }
            SettingRow::PreferredAudio => {
                self.config.preferred_audio =
                    next_preferred_audio(self.config.preferred_audio.as_deref());
                self.notify(
                    format!(
                        "Preferred audio: {}",
                        preferred_audio_label(self.config.preferred_audio.as_deref())
                    ),
                    false,
                );
                vec![Action::SaveConfig]
            }
            SettingRow::PrivateMode => self.toggle_private_mode(),
            SettingRow::Mouse => {
                self.config.mouse = !self.config.mouse;
                self.notify(
                    if self.config.mouse {
                        "Mouse capture enabled (hold Shift to select text)"
                    } else {
                        "Mouse capture disabled (normal terminal copy/paste)"
                    },
                    false,
                );
                vec![Action::SaveConfig, Action::SetMouse(self.config.mouse)]
            }
            SettingRow::TelegramConnectOrSync => {
                if self.sync.identity.is_some() {
                    self.close_modal();
                    vec![Action::Sync]
                } else if self.demo || self.config.private {
                    self.notify("Disable demo/private mode before connecting Telegram", true);
                    Vec::new()
                } else {
                    self.login.field = 1;
                    self.modal = Some(Modal::Login);
                    Vec::new()
                }
            }
            SettingRow::TelegramShowKey => vec![Action::ShowConnectionKey],
            SettingRow::TelegramDisconnect => {
                self.settings_selected = 0;
                vec![Action::Disconnect]
            }
        }
    }

    fn search_key(&mut self, key: KeyEvent) -> Vec<Action> {
        match key.code {
            KeyCode::Esc => {
                self.focus = Focus::Titles;
                Vec::new()
            }
            KeyCode::Enter => {
                self.focus = Focus::Titles;
                let query = self.search.query.value.trim().to_owned();
                if query.is_empty() {
                    return Vec::new();
                }
                self.tab = Tab::Discover;
                let mut actions = if self.search.pending.is_none()
                    && self.search.catalog_is_search
                    && !self.search.statuses.is_empty()
                {
                    Vec::new()
                } else {
                    self.start_catalog(Some(query.clone()))
                };
                if !self.config.private {
                    self.library.remember_search(&query);
                    actions.push(Action::Save);
                }
                actions
            }
            KeyCode::Up => {
                if self.library.recent_searches.is_empty() {
                    return Vec::new();
                }
                let next = match self.search.history_index {
                    None => 0,
                    Some(index) => (index + 1).min(self.library.recent_searches.len() - 1),
                };
                self.search.history_index = Some(next);
                self.search.query = Input::new(self.library.recent_searches[next].clone());
                self.search_changed(true);
                Vec::new()
            }
            KeyCode::Down => {
                match self.search.history_index {
                    Some(index) if index > 0 => {
                        let next = index - 1;
                        self.search.history_index = Some(next);
                        self.search.query = Input::new(self.library.recent_searches[next].clone());
                        self.search_changed(true);
                    }
                    Some(0) => {
                        self.search.history_index = None;
                        self.search.query = Input::default();
                        self.search_changed(false);
                    }
                    _ => {
                        self.focus = Focus::Titles;
                    }
                }
                Vec::new()
            }
            _ => {
                if self.search.query.key(key) {
                    self.search_changed(false);
                }
                Vec::new()
            }
        }
    }

    fn episode_filter_key(&mut self, key: KeyEvent) -> Vec<Action> {
        match key.code {
            KeyCode::Esc | KeyCode::Enter => self.focus = Focus::Episodes,
            _ => {
                if self.episode_filter.key(key) {
                    self.episodes_state.select(Some(0));
                }
            }
        }
        Vec::new()
    }

    fn browse_key(&mut self, key: KeyEvent) -> Vec<Action> {
        match key.code {
            KeyCode::Char('/') => {
                self.focus = Focus::Search;
            }
            KeyCode::Char('q') => return self.quit(),
            KeyCode::Char('?') => self.modal = Some(Modal::Help),
            KeyCode::Char(',') => {
                self.settings_selected = 0;
                self.modal = Some(Modal::Settings);
            }
            KeyCode::Char('!') => self.modal = Some(Modal::Diagnostics),
            KeyCode::Char('i') => {
                if self.selected_anime().is_some() {
                    self.synopsis_scroll = 0;
                    self.modal = Some(Modal::Synopsis);
                }
            }
            KeyCode::Char('1') => return self.switch_tab(Tab::Discover),
            KeyCode::Char('2') => return self.switch_tab(Tab::Continue),
            KeyCode::Char('3') => return self.switch_tab(Tab::Watchlist),
            KeyCode::Char('4') => return self.switch_tab(Tab::Offline),
            KeyCode::Char('[') => return self.switch_tab(self.tab.step(true)),
            KeyCode::Char(']') => return self.switch_tab(self.tab.step(false)),
            KeyCode::Char('h') | KeyCode::Left => self.focus = Focus::Titles,
            KeyCode::Char('l') | KeyCode::Right => self.focus = Focus::Episodes,
            KeyCode::Esc => {
                if !self.episode_filter.value.is_empty() {
                    self.episode_filter = Input::default();
                    self.episodes_state.select(Some(0));
                } else if self.focus == Focus::Episodes {
                    self.focus = Focus::Titles;
                } else if self.tab == Tab::Discover && self.has_query() {
                    self.search.query = Input::default();
                    self.search_changed(false);
                }
            }
            KeyCode::Char('j') | KeyCode::Down => self.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_selection(-1),
            KeyCode::PageDown => self.move_selection(10),
            KeyCode::PageUp => self.move_selection(-10),
            KeyCode::Char('g') | KeyCode::Home => self.move_selection(-100_000),
            KeyCode::Char('G') | KeyCode::End => self.move_selection(100_000),
            KeyCode::Enter => {
                if self.focus == Focus::Titles {
                    if self.tab == Tab::Continue {
                        return self.quick_resume();
                    }
                    self.focus = Focus::Episodes;
                } else if self.focus == Focus::Episodes {
                    return self.play(PlayMode::Resume);
                }
            }
            KeyCode::Char('A') => return self.play(PlayMode::ChooseAudio),
            KeyCode::Char('s') => return self.play(PlayMode::Restart),
            KeyCode::Char('n') => return self.step_episode(1),
            KeyCode::Char('N') => return self.step_episode(-1),
            KeyCode::Char('f') => self.focus = Focus::EpisodeFilter,
            KeyCode::Char('w') => {
                if let Some(anime) = self.selected_anime() {
                    let removed = self.library.bookmarked(&anime);
                    self.library.toggle_bookmark(anime);
                    self.notify(
                        if removed {
                            "Removed from watchlist"
                        } else {
                            "Added to watchlist"
                        },
                        false,
                    );
                    if self.tab == Tab::Watchlist {
                        self.refresh_selection();
                    }
                    return vec![Action::Save, Action::Sync];
                }
            }
            KeyCode::Char('m') => {
                if let (Some(anime), Some(episode)) =
                    (self.selected_anime(), self.selected_episode())
                {
                    let completed = !self
                        .library
                        .progress(&anime, &episode)
                        .is_some_and(|p| p.completed);
                    self.library.record(
                        anime,
                        Progress {
                            episode,
                            seconds: 0.0,
                            duration: 0.0,
                            completed,
                        },
                    );
                    self.notify(
                        if completed {
                            "Episode marked watched"
                        } else {
                            "Episode marked unwatched"
                        },
                        false,
                    );
                    return vec![Action::Save, Action::Sync];
                }
            }
            KeyCode::Char('d') => return self.request_download(),
            KeyCode::Char('r') => return self.refresh(),
            KeyCode::Char('p') => {
                self.search.provider_filter = match self.search.provider_filter {
                    None => Some(ProviderId::AnimeWorld),
                    Some(ProviderId::AnimeWorld) => Some(ProviderId::AnimeUnity),
                    Some(ProviderId::AnimeUnity) => Some(ProviderId::StreamingCommunity),
                    Some(ProviderId::StreamingCommunity) => None,
                };
                self.titles_state_mut().select(Some(0));
                self.refresh_selection();
            }
            KeyCode::Char('a') => {
                self.search.audio_filter = self.search.audio_filter.next();
                self.titles_state_mut().select(Some(0));
                self.refresh_selection();
            }
            KeyCode::Char('P') => return self.toggle_private_mode(),
            _ => {}
        }
        Vec::new()
    }

    fn toggle_private_mode(&mut self) -> Vec<Action> {
        self.config.private = !self.config.private;
        if self.config.private {
            self.sync.error = None;
        }
        self.notify(
            if self.config.private {
                "Private mode on · playback and searches will not be saved"
            } else {
                "Private mode off"
            },
            false,
        );
        vec![Action::SaveConfig]
    }

    /// Resume the selected Continue title immediately on `Enter`.
    fn quick_resume(&mut self) -> Vec<Action> {
        if self.detail().is_some() {
            return self.play(PlayMode::Resume);
        }
        let Some(anime) = self.selected_anime() else {
            return Vec::new();
        };
        let history = self
            .library
            .history
            .iter()
            .find(|entry| entry.anime.key() == anime.key());
        if let Some(entry) = history
            && let Some(progress) = entry.progress.get(&entry.last_episode)
            && !progress.completed
        {
            return self.start_playback(
                anime,
                progress.episode.clone(),
                vec![progress.episode.clone()],
                progress.seconds,
                false,
            );
        }
        self.focus = Focus::Episodes;
        self.detail_pending = None;
        self.detail_loading = true;
        vec![Action::Episodes(anime)]
    }

    fn request_download(&mut self) -> Vec<Action> {
        if self.demo {
            self.notify("Demo mode: downloads disabled", false);
            return Vec::new();
        }
        let Some((anime, variants)) = self.selected_with_variants() else {
            self.notify("Select an episode first", true);
            return Vec::new();
        };
        let episode = variants[0].clone();
        if self.download.active {
            let label = format!("{} · Ep {}", anime.title, episode.number);
            let already_active = self.download.label == label;
            let already_queued = self.download.queue.iter().any(|item| {
                item.anime.key() == anime.key() && item.episode.number == episode.number
            });
            if already_active || already_queued {
                self.notify(format!("Already queued or downloading: {label}"), false);
                return Vec::new();
            }
            self.download.queue.push_back(QueuedDownload {
                anime,
                episode,
                variants,
            });
            self.notify(
                format!("Queued {label} ({} in queue)", self.download.queue.len()),
                false,
            );
            return Vec::new();
        }
        self.start_download(anime, episode, variants)
    }

    fn start_download(
        &mut self,
        anime: Anime,
        episode: Episode,
        variants: Vec<Episode>,
    ) -> Vec<Action> {
        self.download.active = true;
        self.download.id = self.download.id.wrapping_add(1);
        self.download.label = format!("{} · Ep {}", anime.title, episode.number);
        self.download.target = playback::destination(&self.config, &anime, &episode)
            .display()
            .to_string();
        self.download.progress.clear();
        self.notify(
            format!("Resolving download → {}", self.download.target),
            false,
        );
        vec![Action::Download {
            request_id: self.download.id,
            anime,
            episode,
            variants,
            force_audio_picker: false,
        }]
    }

    fn step_episode(&mut self, direction: i32) -> Vec<Action> {
        let episodes = self.visible_episodes();
        let current = self.episodes_state.selected().unwrap_or(0);
        let number = episodes.get(current).map(|e| e.number.as_str());
        let target = (1..=episodes.len()).find_map(|step| {
            let index = current as i64 + i64::from(direction) * step as i64;
            let episode = episodes.get(usize::try_from(index).ok()?)?;
            (episode.number.as_str() != number.unwrap_or("")).then_some(index as usize)
        });
        match target {
            Some(index) => {
                self.focus = Focus::Episodes;
                self.episodes_state.select(Some(index));
                self.play(PlayMode::Resume)
            }
            None => {
                self.notify(
                    if direction > 0 {
                        "You are at the last available episode"
                    } else {
                        "You are at the first available episode"
                    },
                    false,
                );
                Vec::new()
            }
        }
    }

    fn close_modal(&mut self) {
        self.sync.connection_key.clear();
        self.login.token = Input::with_capacity(4096);
        self.modal = self.audio_prompt.as_ref().map(|_| Modal::Audio);
    }

    fn move_audio(&mut self, delta: i32) {
        if let Some(prompt) = self.audio_prompt.as_mut() {
            let index = (prompt.state.selected().unwrap_or(0) as i32 + delta)
                .clamp(0, prompt.tracks.len().saturating_sub(1) as i32)
                as usize;
            prompt
                .state
                .select((!prompt.tracks.is_empty()).then_some(index));
        }
    }

    fn confirm_audio(&mut self) {
        if let Some(prompt) = self.audio_prompt.take() {
            let target = prompt.target;
            let track = prompt
                .state
                .selected()
                .and_then(|index| prompt.tracks.get(index))
                .cloned();
            if prompt.reply.send(track).is_err() {
                match target {
                    AudioTarget::Download => {
                        self.download.active = false;
                        self.notify("Audio selection expired; retry the download", true);
                    }
                    AudioTarget::Playback => {
                        self.playback.active = false;
                        self.notify("Audio selection expired; retry the episode", true);
                    }
                }
            } else {
                let text = match target {
                    AudioTarget::Download => "Starting the download with the selected audio…",
                    AudioTarget::Playback => "Starting player with the selected audio…",
                };
                self.notify(text, false);
            }
        }
        self.modal = None;
    }

    fn cancel_download(&mut self) -> Vec<Action> {
        if self
            .audio_prompt
            .as_ref()
            .is_some_and(|prompt| prompt.target == AudioTarget::Download)
        {
            self.audio_prompt = None;
            if self.modal == Some(Modal::Audio) {
                self.modal = None;
            }
        }
        let cleared = self.download.queue.len();
        self.download.queue.clear();
        self.download.id = self.download.id.wrapping_add(1);
        self.download.active = false;
        self.download.progress.clear();
        self.download.target.clear();
        let text = if cleared > 0 {
            format!("Download cancelled and {cleared} queued item(s) cleared")
        } else {
            "Download cancelled; partial file removed".into()
        };
        self.notify(text, false);
        vec![Action::CancelDownload]
    }

    fn cancel_playback(&mut self) -> Vec<Action> {
        if self
            .audio_prompt
            .as_ref()
            .is_some_and(|prompt| prompt.target == AudioTarget::Download)
        {
            return self.cancel_download();
        }
        self.playback.id = self.playback.id.wrapping_add(1);
        self.playback.active = false;
        self.audio_prompt = None;
        if self.modal == Some(Modal::Audio) {
            self.modal = None;
        }
        self.notify("Playback cancelled / stopped", false);
        vec![Action::CancelPlayback]
    }

    fn quit(&mut self) -> Vec<Action> {
        if self.playback.active || self.download.active || !self.download.queue.is_empty() {
            self.modal = Some(Modal::Quit);
            Vec::new()
        } else {
            vec![Action::Quit]
        }
    }

    fn refresh(&mut self) -> Vec<Action> {
        if self.tab == Tab::Offline {
            return vec![Action::Rescan];
        }
        if self.focus == Focus::Episodes
            && let Some(anime) = self.selected_anime()
        {
            self.details.remove(&anime.key());
            self.detail_loading = true;
            self.detail_error = None;
            return vec![Action::Episodes(anime)];
        }
        if self.tab == Tab::Discover {
            return if self.has_query() {
                self.start_catalog(Some(self.search.query.value.trim().to_owned()))
            } else {
                self.start_catalog(None)
            };
        }
        Vec::new()
    }

    pub fn move_selection(&mut self, delta: i32) {
        if self.focus == Focus::Episodes {
            let count = self.visible_episodes().len();
            let old = self.episodes_state.selected();
            let index =
                (old.unwrap_or(0) as i32 + delta).clamp(0, count.saturating_sub(1) as i32) as usize;
            self.episodes_state.select((count > 0).then_some(index));
        } else if self.focus == Focus::Titles {
            let count = self.visible_titles().len();
            let old = self.titles_state().selected();
            let index =
                (old.unwrap_or(0) as i32 + delta).clamp(0, count.saturating_sub(1) as i32) as usize;
            self.titles_state_mut().select((count > 0).then_some(index));
            if old != self.titles_state().selected() {
                self.selection_changed();
            }
        }
    }

    fn play(&mut self, mode: PlayMode) -> Vec<Action> {
        if self.demo {
            self.notify("Demo mode: use real providers to play an episode", false);
            return Vec::new();
        }
        if let Some((anime, variants)) = self.selected_with_variants() {
            let episode = variants[0].clone();
            let resume = match mode {
                PlayMode::Restart => 0.0,
                PlayMode::Resume | PlayMode::ChooseAudio => self
                    .library
                    .progress(&anime, &episode)
                    .filter(|p| !p.completed)
                    .map_or(0.0, |p| p.seconds),
            };
            return self.start_playback(
                anime,
                episode,
                variants,
                resume,
                mode == PlayMode::ChooseAudio,
            );
        }
        self.notify(
            "Select an available episode first · r retries a failed episode list",
            true,
        );
        Vec::new()
    }

    fn start_playback(
        &mut self,
        anime: Anime,
        episode: Episode,
        variants: Vec<Episode>,
        resume: f64,
        force_audio_picker: bool,
    ) -> Vec<Action> {
        if self.demo {
            self.notify("Demo mode: use real providers to play an episode", false);
            return Vec::new();
        }
        if self
            .audio_prompt
            .as_ref()
            .is_some_and(|p| p.target == AudioTarget::Playback)
        {
            self.audio_prompt = None;
            if self.modal == Some(Modal::Audio) {
                self.modal = None;
            }
        }
        let local = self
            .offline
            .iter()
            .find(|e| e.anime.key() == anime.key() && e.episode.number == episode.number)
            .map(|e| Media::Local(e.path.clone()));
        self.playback.id = self.playback.id.wrapping_add(1);
        self.playback.active = true;
        self.playback.label = format!("{} · Ep {}", anime.title, episode.number);
        self.notify("Resolving stream…", false);
        vec![Action::Play {
            request_id: self.playback.id,
            anime,
            episode,
            variants,
            local,
            resume,
            force_audio_picker,
        }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(provider: ProviderId, id: &str) -> Anime {
        Anime {
            provider,
            id: id.into(),
            title: format!("Title {id}"),
            aliases: vec![],
            synopsis: "A long synopsis for testing.".into(),
            year: "2024".into(),
            kind: "TV".into(),
            status: "Finished".into(),
            score: "8.5".into(),
            episodes: 2,
            dub: false,
            genres: vec!["Action".into()],
            page_url: String::new(),
            cover_url: String::new(),
        }
    }

    fn show_audio(
        app: &mut App,
        target: AudioTarget,
        request_id: u64,
    ) -> oneshot::Receiver<Option<AudioTrack>> {
        let (reply, receive) = oneshot::channel();
        let tracks = anime_levisione_core::audio::hls_tracks(
            "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,NAME=\"Italian\",LANGUAGE=\"ita\",DEFAULT=YES\n#EXT-X-MEDIA:TYPE=AUDIO,NAME=\"English\",LANGUAGE=\"eng\"",
        )
        .expect("tracks");
        app.message(Message::ChooseAudio {
            target,
            request_id,
            tracks,
            reply,
        });
        receive
    }

    #[test]
    fn size_label_formats_bytes_down_to_binary_units() {
        assert_eq!(size_label(0), "0 B");
        assert_eq!(size_label(512), "512 B");
        assert_eq!(size_label(2 * 1024), "2 KiB");
        assert_eq!(size_label(3 * 1024 * 1024), "3.0 MiB");
        assert_eq!(
            size_label((2.5 * 1024.0 * 1024.0 * 1024.0) as u64),
            "2.5 GiB"
        );
    }

    #[test]
    fn two_pane_navigation_moves_left_right_and_preserves_tab_selection() {
        let mut app = App::new(Config::default(), Library::default(), "test".into(), true);
        crate::demo::populate(&mut app);
        assert_eq!(app.tab, Tab::Discover);
        assert_eq!(app.focus, Focus::Titles);

        app.key(KeyCode::Char('j').into());
        assert_eq!(app.titles_state().selected(), Some(1));

        // l moves right to Episodes, h moves back left to Titles.
        app.key(KeyCode::Char('l').into());
        assert_eq!(app.focus, Focus::Episodes);
        app.key(KeyCode::Char('h').into());
        assert_eq!(app.focus, Focus::Titles);

        // Switching tabs preserves each tab's independent selection.
        app.key(KeyCode::Char('3').into());
        assert_eq!(app.tab, Tab::Watchlist);
        assert_eq!(app.titles_state().selected(), Some(0));
        app.key(KeyCode::Char('j').into());
        assert_eq!(app.titles_state().selected(), Some(1));

        app.key(KeyCode::Char('1').into());
        assert_eq!(app.tab, Tab::Discover);
        assert_eq!(app.titles_state().selected(), Some(1));

        // Tab toggles between Titles and Episodes cleanly.
        app.key(KeyCode::Tab.into());
        assert_eq!(app.focus, Focus::Episodes);
        app.key(KeyCode::Tab.into());
        assert_eq!(app.focus, Focus::Titles);
    }

    #[test]
    fn continue_tab_enter_resumes_immediately() {
        let mut app = App::new(Config::default(), Library::default(), "test".into(), false);
        let anime = sample(ProviderId::AnimeWorld, "7");
        let ep = Episode {
            id: "e5".into(),
            number: "5".into(),
            title: String::new(),
        };
        app.library.record(
            anime,
            Progress {
                episode: ep,
                seconds: 320.0,
                duration: 1400.0,
                completed: false,
            },
        );
        app.switch_tab(Tab::Continue);
        let actions = app.key(KeyCode::Enter.into());
        assert!(matches!(
            actions.as_slice(),
            [Action::Play { episode, resume, .. }]
                if episode.number == "5" && (*resume - 320.0).abs() < 0.1
        ));
    }

    #[test]
    fn force_audio_picker_shortcut_sets_flag() {
        let mut app = App::new(Config::default(), Library::default(), "test".into(), false);
        let anime = sample(ProviderId::AnimeUnity, "12");
        let episodes = vec![Episode {
            id: "1".into(),
            number: "1".into(),
            title: String::new(),
        }];
        app.details.insert(anime.key(), (anime.clone(), episodes));
        app.search.discovered = vec![anime];
        app.refresh_selection();
        app.focus = Focus::Episodes;
        let actions = app.key(KeyCode::Char('A').into());
        assert!(matches!(
            actions.as_slice(),
            [Action::Play {
                force_audio_picker: true,
                ..
            }]
        ));
    }

    #[test]
    fn search_history_cycles_up_and_down_through_all_recent_queries() {
        let mut app = App::new(Config::default(), Library::default(), "test".into(), true);
        app.library.remember_search("naruto");
        app.library.remember_search("frieren");
        app.library.remember_search("bebop");
        app.focus = Focus::Search;

        app.key(KeyCode::Up.into());
        assert_eq!(app.search.query.value, "bebop");
        app.key(KeyCode::Up.into());
        assert_eq!(app.search.query.value, "frieren");
        app.key(KeyCode::Up.into());
        assert_eq!(app.search.query.value, "naruto");
        app.key(KeyCode::Down.into());
        assert_eq!(app.search.query.value, "frieren");
        app.key(KeyCode::Down.into());
        assert_eq!(app.search.query.value, "bebop");
        app.key(KeyCode::Down.into());
        assert!(app.search.query.value.is_empty());
        // Pressing Down once more exits Search to Titles.
        app.key(KeyCode::Down.into());
        assert_eq!(app.focus, Focus::Titles);
    }

    #[test]
    fn typing_in_search_keeps_previous_results_until_new_results_arrive() {
        let mut app = App::new(Config::default(), Library::default(), "test".into(), true);
        app.search.searched = vec![sample(ProviderId::AnimeWorld, "1")];
        app.search.query = Input::new("old");
        app.focus = Focus::Search;

        app.key(KeyCode::Char('x').into());
        assert!(app.search.pending.is_some());
        assert_eq!(app.search.searched.len(), 1, "no blank flash while typing");

        let actions = app.start_catalog(Some("oldx".into()));
        let generation = match actions.first() {
            Some(Action::Catalog { generation, .. }) => *generation,
            _ => panic!("expected catalog action"),
        };
        app.message(Message::Catalog {
            generation,
            provider: ProviderId::AnimeWorld,
            result: Ok(vec![sample(ProviderId::AnimeWorld, "2")]),
        });
        assert_eq!(app.search.searched.len(), 1);
        assert_eq!(app.search.searched[0].id, "2");
    }

    #[test]
    fn download_queue_enqueues_and_starts_next_when_current_finishes() {
        let mut app = App::new(Config::default(), Library::default(), "test".into(), false);
        let anime = sample(ProviderId::AnimeUnity, "7");
        let episodes = (1..=3)
            .map(|n| Episode {
                id: format!("e{n}"),
                number: n.to_string(),
                title: String::new(),
            })
            .collect::<Vec<_>>();
        app.details.insert(anime.key(), (anime.clone(), episodes));
        app.search.discovered = vec![anime];
        app.refresh_selection();
        app.focus = Focus::Episodes;

        // First download starts immediately.
        let actions = app.key(KeyCode::Char('d').into());
        assert!(matches!(
            actions.as_slice(),
            [Action::Download {
                request_id: 1,
                episode,
                ..
            }] if episode.number == "1"
        ));
        assert!(app.download.active);
        assert!(app.download.queue.is_empty());

        // Second episode queues cleanly.
        app.key(KeyCode::Char('j').into());
        assert!(app.key(KeyCode::Char('d').into()).is_empty());
        assert_eq!(app.download.queue.len(), 1);
        // Duplicate queue request is ignored.
        assert!(app.key(KeyCode::Char('d').into()).is_empty());
        assert_eq!(app.download.queue.len(), 1);

        // Finishing #1 starts #2 automatically and rescans offline.
        let actions = app.message(Message::DownloadEnded {
            request_id: 1,
            result: Ok("/tmp/ep1.mkv".into()),
        });
        assert!(matches!(
            actions.as_slice(),
            [
                Action::Rescan,
                Action::Download {
                    request_id: 2,
                    episode,
                    ..
                }
            ] if episode.number == "2"
        ));
        assert!(app.download.active);
        assert!(app.download.queue.is_empty());
    }

    #[test]
    fn interactive_settings_toggle_and_persist_config() {
        let mut app = App::new(Config::default(), Library::default(), "test".into(), false);
        app.config.player = "mpv".into();
        app.key(KeyCode::Char(',').into());
        assert_eq!(app.modal, Some(Modal::Settings));

        // Row 0: Player (mpv -> vlc).
        let actions = app.key(KeyCode::Enter.into());
        assert_eq!(app.config.player, "vlc");
        assert!(actions.iter().any(|a| matches!(a, Action::SaveConfig)));

        // Row 1: Preferred audio (None -> ita).
        app.key(KeyCode::Char('j').into());
        let actions = app.key(KeyCode::Enter.into());
        assert_eq!(app.config.preferred_audio.as_deref(), Some("ita"));
        assert!(actions.iter().any(|a| matches!(a, Action::SaveConfig)));

        // Row 2: Private mode (false -> true).
        app.key(KeyCode::Char('j').into());
        let actions = app.key(KeyCode::Enter.into());
        assert!(app.config.private);
        assert!(actions.iter().any(|a| matches!(a, Action::SaveConfig)));

        // Row 3: Mouse (false -> true).
        app.key(KeyCode::Char('j').into());
        let actions = app.key(KeyCode::Enter.into());
        assert!(app.config.mouse);
        assert!(actions.iter().any(|a| matches!(a, Action::SetMouse(true))));
    }

    #[test]
    fn private_shortcut_persists_config_and_notices_keep_history() {
        let mut app = App::new(Config::default(), Library::default(), "test".into(), false);
        let actions = app.key(KeyCode::Char('P').into());
        assert!(app.config.private);
        assert!(matches!(actions.as_slice(), [Action::SaveConfig]));

        for i in 0..40 {
            app.notify(format!("notice-{i}"), false);
        }
        assert_eq!(app.notices.len(), MAX_NOTICES);
        assert_eq!(
            app.latest_notice().map(|n| n.text.as_str()),
            Some("notice-39")
        );
    }

    #[test]
    fn update_available_stays_non_blocking_as_notice_and_badge() {
        let mut app = App::new(Config::default(), Library::default(), "test".into(), false);
        app.message(Message::UpdateAvailable {
            version: "0.7.0".into(),
            url: "https://example.invalid/v0.7.0".into(),
        });
        assert_eq!(app.modal, None, "update must never interrupt with a popup");
        assert_eq!(app.update.as_ref().map(|(v, _)| v.as_str()), Some("0.7.0"));
        assert!(app.latest_notice().expect("notice").text.contains("0.7.0"));
    }

    #[test]
    fn audio_picker_confirms_and_cancels_for_playback_and_download() {
        let mut app = App::new(Config::default(), Library::default(), "test".into(), false);
        app.playback.active = true;
        app.playback.id = 7;
        let mut receive = show_audio(&mut app, AudioTarget::Playback, 7);
        assert_eq!(app.modal, Some(Modal::Audio));
        app.key(KeyCode::Down.into());
        app.key(KeyCode::Enter.into());
        let track = receive.try_recv().expect("choice").expect("track");
        assert_eq!(track.language.as_deref(), Some("eng"));
        assert_eq!(app.modal, None);

        app.download.active = true;
        app.download.id = 4;
        let mut receive = show_audio(&mut app, AudioTarget::Download, 4);
        assert_eq!(app.modal, Some(Modal::Audio));
        assert!(matches!(
            app.key(KeyCode::Esc.into()).as_slice(),
            [Action::CancelDownload]
        ));
        assert!(!app.download.active);
        assert!(receive.try_recv().is_err());
    }

    #[test]
    fn player_closed_keeps_pending_download_prompt() {
        let mut app = App::new(Config::default(), Library::default(), "test".into(), false);
        app.download.active = true;
        app.download.id = 4;
        let _receive = show_audio(&mut app, AudioTarget::Download, 4);
        app.message(Message::PlaybackEnded {
            request_id: app.playback.id,
            result: Ok(()),
        });
        assert_eq!(app.modal, Some(Modal::Audio));
        assert!(app.audio_prompt.is_some());
    }

    #[test]
    fn audio_versions_share_one_row_and_step_skips_siblings() {
        let mut app = App::new(Config::default(), Library::default(), "test".into(), false);
        let anime = sample(ProviderId::AnimeUnity, "12");
        let episodes = (1..=2)
            .flat_map(|n| {
                [("ita", "ITA DUB"), ("jpn", "SUB ITA")].map(|(lang, label)| Episode {
                    id: format!("{n}{lang}"),
                    number: n.to_string(),
                    title: label.into(),
                })
            })
            .collect::<Vec<_>>();
        app.details.insert(anime.key(), (anime.clone(), episodes));
        app.search.discovered = vec![anime];
        app.refresh_selection();
        app.focus = Focus::Episodes;

        let visible = app.visible_episodes();
        assert_eq!(visible.len(), 2);
        app.key(KeyCode::Enter.into());
        let actions = app.key(KeyCode::Char('n').into());
        assert!(matches!(
            actions.as_slice(),
            [Action::Play { episode, variants, .. }]
                if episode.id == "2ita"
                    && variants.iter().map(|v| v.id.as_str()).collect::<Vec<_>>()
                        == ["2ita", "2jpn"]
        ));
    }

    #[test]
    fn offline_episode_list_survives_stale_online_response() {
        let mut app = App::new(Config::default(), Library::default(), "test".into(), true);
        let anime = sample(ProviderId::AnimeUnity, "42");
        let local = Episode {
            id: "local".into(),
            number: "1".into(),
            title: String::new(),
        };
        app.offline = vec![OfflineEpisode {
            anime: anime.clone(),
            episode: local.clone(),
            path: "/tmp/demo.mkv".into(),
        }];
        app.tab = Tab::Offline;
        app.details
            .insert(anime.key(), (anime.clone(), vec![local]));
        app.refresh_selection();
        app.message(Message::Episodes {
            key: anime.key(),
            result: Ok((
                anime,
                vec![Episode {
                    id: "web".into(),
                    number: "9".into(),
                    title: String::new(),
                }],
            )),
        });
        let (_, episodes) = app
            .details
            .get(&app.offline[0].anime.key())
            .expect("offline detail");
        assert_eq!(episodes.len(), 1);
        assert_eq!(episodes[0].id, "local");
    }

    #[test]
    fn telegram_form_submits_and_clears_secrets_on_close_or_error() {
        let mut app = App::new(Config::default(), Library::default(), "test".into(), false);
        app.modal = Some(Modal::Login);
        app.paste("alib1.private-key");
        let actions = app.key(KeyCode::Enter.into());
        assert!(matches!(
            actions.first(),
            Some(Action::Connect { credential, chat_id })
                if credential == "alib1.private-key" && chat_id.is_empty()
        ));
        assert!(app.login.busy);
        app.message(Message::Login(Err("rejected".into())));
        assert!(!app.login.busy);
        assert!(app.login.token.value.is_empty());
        app.sync.connection_key = "private".into();
        app.modal = Some(Modal::ConnectionKey);
        app.key(KeyCode::Esc.into());
        assert!(app.sync.connection_key.is_empty());
    }

    #[test]
    fn periodic_sync_requires_connection_and_respects_private_and_demo() {
        let mut app = App::new(Config::default(), Library::default(), "test".into(), false);
        assert!(!app.sync_enabled());
        app.sync.identity = Some("account".into());
        assert!(app.on_tick().iter().any(|a| matches!(a, Action::Sync)));
        assert!(!app.on_tick().iter().any(|a| matches!(a, Action::Sync)));
        app.config.private = true;
        assert!(!app.sync_enabled());
        app.config.private = false;
        app.demo = true;
        assert!(!app.sync_enabled());
    }

    #[test]
    fn playback_progress_is_saved_without_immediate_sync_upload() {
        let mut app = App::new(Config::default(), Library::default(), "test".into(), false);
        let anime = sample(ProviderId::AnimeUnity, "7");
        app.sync.identity = Some("account".into());
        let episode = Episode {
            id: "e1".into(),
            number: "1".into(),
            title: String::new(),
        };
        let actions = app.message(Message::Progress {
            anime,
            progress: Progress {
                episode,
                seconds: 100.0,
                duration: 100.0,
                completed: true,
            },
        });
        assert!(actions.iter().any(|a| matches!(a, Action::SaveProgress)));
        assert!(!actions.iter().any(|a| matches!(a, Action::Sync)));
    }
}
