use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use fs4::FileExt;
use serde::{Deserialize, Serialize};

use crate::model::{Anime, Episode, ProviderId};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Executable, not a shell command. Use `player_args` for arguments.
    pub player: String,
    pub player_args: Vec<String>,
    /// Preferred audio language code (e.g. `"ita"`, `"jpn"`, `"eng"`).
    /// When `None`, multi-audio episodes prompt before playing or downloading.
    #[serde(default)]
    pub preferred_audio: Option<String>,
    /// Capture mouse events in the TUI: click to select, wheel to scroll.
    /// With it on, hold Shift to select terminal text as usual.
    #[serde(default = "default_true")]
    pub mouse: bool,
    /// Start the next episode automatically when one ends (desktop GUI and
    /// Android; the TUI advances manually).
    #[serde(default)]
    pub autoplay_next: bool,
    /// Release version the user chose not to be reminded about.
    #[serde(default)]
    pub dismissed_update: Option<String>,
    pub download_dir: PathBuf,
    pub animeworld_url: String,
    /// Extra AnimeWorld mirror domains probed when the configured URL stops
    /// answering. Full `https://host` URLs.
    #[serde(default)]
    pub animeworld_domains: Vec<String>,
    pub animeunity_url: String,
    /// Extra AnimeUnity mirror domains probed when the configured URL stops
    /// answering. Full `https://host` URLs.
    #[serde(default)]
    pub animeunity_domains: Vec<String>,
    pub streamingcommunity_url: String,
    /// Extra StreamingCommunity mirror domains probed when the configured URL
    /// stops answering. Full `https://host` URLs.
    #[serde(default)]
    pub streamingcommunity_domains: Vec<String>,
    /// JSON list of provider domains maintained with the app. The apps ship
    /// no domains of their own: this list is downloaded at startup when the
    /// cached copy is older than twelve hours and again when no domain
    /// answers. Empty disables the download, leaving the configured URLs,
    /// the cache and custom mirrors.
    pub domain_list_url: String,
    pub private: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            player: default_player(),
            player_args: vec![],
            preferred_audio: None,
            mouse: true,
            autoplay_next: false,
            dismissed_update: None,
            download_dir: directories::UserDirs::new()
                .and_then(|d| d.video_dir().map(Path::to_path_buf))
                .unwrap_or_else(|| PathBuf::from("."))
                .join("Anime"),
            animeworld_url: "https://www.animeworld.ac".into(),
            animeworld_domains: vec![],
            animeunity_url: "https://animeunity.cx".into(),
            animeunity_domains: vec![],
            streamingcommunity_url: "https://streamingcommunityz.eat".into(),
            streamingcommunity_domains: vec![],
            domain_list_url: crate::provider::domains::DEFAULT_DOMAIN_LIST_URL.into(),
            private: false,
        }
    }
}
impl Config {
    /// Re-detect the player when a persisted fallback (`mpv` or `vlc`) is no
    /// longer installed, repairing configs created before a player was present.
    pub fn refresh_default_player(&mut self) -> bool {
        let is_default_name =
            self.player.eq_ignore_ascii_case("mpv") || self.player.eq_ignore_ascii_case("vlc");
        if !is_default_name || resolve_executable(Path::new(&self.player)).is_some() {
            return false;
        }
        let Some(player) = detect_player() else {
            return false;
        };
        self.player = player;
        true
    }
}
/// `mpv` is preferred when available because it supports automatic resume and
/// watched tracking via IPC; VLC is the fallback. A valid player already stored
/// in `config.toml` always wins.
fn default_true() -> bool {
    true
}
fn default_player() -> String {
    detect_player().unwrap_or_else(|| "mpv".into())
}
fn detect_player() -> Option<String> {
    first_available(player_candidates())
}
/// Absolute path of an installed mpv: the player with resume tracking,
/// autoplay-next and immediate pause/resume on HLS streams.
#[must_use]
pub fn mpv_path() -> Option<String> {
    first_available(
        player_candidates()
            .into_iter()
            .filter(|c| is_player_named(c, "mpv")),
    )
}
/// Replace a bare `mpv`/`vlc` that this process cannot resolve through `PATH`
/// (a GUI launched from the desktop has no shell PATH) with the installed binary.
#[must_use]
pub fn resolve_player_name(player: &str) -> Option<String> {
    let wanted = Path::new(player);
    let name = wanted.file_stem()?.to_str()?;
    if wanted.components().count() != 1 || resolve_executable(wanted).is_some() {
        return None;
    }
    first_available(
        player_candidates()
            .into_iter()
            .filter(|c| is_player_named(c, name)),
    )
}
fn is_player_named(candidate: &Path, name: &str) -> bool {
    candidate
        .file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem.eq_ignore_ascii_case(name))
}
#[cfg(target_os = "macos")]
fn player_candidates() -> Vec<PathBuf> {
    [
        "/opt/homebrew/bin/mpv",
        "/usr/local/bin/mpv",
        "mpv",
        "/Applications/VLC.app/Contents/MacOS/VLC",
        "/opt/homebrew/bin/vlc",
        "/usr/local/bin/vlc",
        "vlc",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect()
}
#[cfg(target_os = "windows")]
fn player_candidates() -> Vec<PathBuf> {
    let mut mpv = Vec::new();
    let mut vlc = Vec::new();
    if let Some(directory) = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
    {
        mpv.push(directory.join("mpv.exe"));
        vlc.push(directory.join("vlc.exe"));
    }
    for variable in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(directory) = std::env::var_os(variable).filter(|value| !value.is_empty()) {
            let directory = PathBuf::from(directory);
            mpv.push(directory.join(r"mpv\mpv.exe"));
            vlc.push(directory.join(r"VideoLAN\VLC\vlc.exe"));
        }
    }
    if let Some(directory) = std::env::var_os("LOCALAPPDATA").filter(|value| !value.is_empty()) {
        let directory = PathBuf::from(directory).join("Programs");
        mpv.push(directory.join(r"mpv\mpv.exe"));
        vlc.push(directory.join(r"VideoLAN\VLC\vlc.exe"));
    }
    mpv.extend([PathBuf::from("mpv.exe"), PathBuf::from("mpv")]);
    vlc.extend([PathBuf::from("vlc.exe"), PathBuf::from("vlc")]);
    mpv.extend(vlc);
    mpv
}
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn player_candidates() -> Vec<PathBuf> {
    ["mpv", "vlc"].into_iter().map(PathBuf::from).collect()
}
fn first_available<I, P>(candidates: I) -> Option<String>
where
    I: IntoIterator<Item = P>,
    P: AsRef<Path>,
{
    candidates.into_iter().find_map(|candidate| {
        resolve_executable(candidate.as_ref())?
            .into_os_string()
            .into_string()
            .ok()
    })
}
fn resolve_executable(candidate: &Path) -> Option<PathBuf> {
    if candidate.components().count() == 1 {
        return find_in_path(candidate);
    }
    candidate.is_file().then(|| candidate.to_path_buf())
}
fn find_in_path(name: &Path) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    find_in_directories(name, std::env::split_paths(&path))
}
fn find_in_directories(
    name: &Path,
    directories: impl IntoIterator<Item = PathBuf>,
) -> Option<PathBuf> {
    let names = executable_names(name);
    directories.into_iter().find_map(|directory| {
        names
            .iter()
            .map(|name| directory.join(name))
            .find(|candidate| candidate.is_file())
    })
}
#[cfg(target_os = "windows")]
fn executable_names(name: &Path) -> Vec<PathBuf> {
    let mut names = vec![name.to_path_buf()];
    if name.extension().is_none() {
        let mut executable = name.as_os_str().to_owned();
        executable.push(".exe");
        names.insert(0, PathBuf::from(executable));
    }
    names
}
#[cfg(not(target_os = "windows"))]
fn executable_names(name: &Path) -> [PathBuf; 1] {
    [name.to_path_buf()]
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub episode: Episode,
    pub seconds: f64,
    pub duration: f64,
    pub completed: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub anime: Anime,
    pub last_episode: String,
    pub updated: u64,
    pub progress: BTreeMap<String, Progress>,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub version: u32,
    pub watchlist: Vec<Anime>,
    pub history: Vec<HistoryEntry>,
    pub recent_searches: Vec<String>,
    /// Non-secret merge baseline; committed atomically with the visible library.
    #[serde(default, deserialize_with = "crate::sync::deserialize_checkpoint")]
    pub sync_checkpoint: Option<crate::sync::Checkpoint>,
}
impl Library {
    pub fn bookmarked(&self, anime: &Anime) -> bool {
        self.watchlist.iter().any(|a| a.key() == anime.key())
    }
    pub fn toggle_bookmark(&mut self, anime: Anime) {
        if let Some(i) = self.watchlist.iter().position(|a| a.key() == anime.key()) {
            self.watchlist.remove(i);
        } else {
            self.watchlist.insert(0, anime);
        }
    }
    pub fn progress(&self, anime: &Anime, episode: &Episode) -> Option<&Progress> {
        self.history
            .iter()
            .find(|h| h.anime.key() == anime.key())?
            .progress
            .get(&episode.number)
    }
    pub fn record(&mut self, anime: Anime, mut progress: Progress) {
        if !progress.seconds.is_finite() || progress.seconds < 0.0 {
            progress.seconds = 0.0;
        }
        if !progress.duration.is_finite() || progress.duration < 0.0 {
            progress.duration = 0.0;
        }
        let key = anime.key();
        let mut entry = self
            .history
            .iter()
            .position(|h| h.anime.key() == key)
            .map(|i| self.history.remove(i))
            .unwrap_or_else(|| HistoryEntry {
                anime: anime.clone(),
                last_episode: String::new(),
                updated: 0,
                progress: BTreeMap::new(),
            });
        entry.anime = anime;
        entry.last_episode = progress.episode.number.clone();
        entry.updated = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        entry
            .progress
            .insert(progress.episode.number.clone(), progress);
        self.history.insert(0, entry);
    }
    /// Titles in the watchlist or history whose artwork is missing or points
    /// at a host that no longer belongs to their provider (every stored
    /// `Anime` is a snapshot; providers rotate CDN domains).
    #[must_use]
    pub fn stale_artwork(&self) -> Vec<Anime> {
        let mut seen = std::collections::HashSet::new();
        self.watchlist
            .iter()
            .chain(self.history.iter().map(|h| &h.anime))
            .filter(|a| !cover_is_plausible(a) && seen.insert(a.key()))
            .cloned()
            .collect()
    }
    /// Replace the stored snapshots of the titles in `fresh` (as returned by
    /// the providers now). Returns the number of entries whose cover changed.
    pub fn refresh_artwork(&mut self, fresh: &[Anime]) -> usize {
        let mut changed = 0;
        let mut targets: Vec<&mut Anime> = self.watchlist.iter_mut().collect();
        targets.extend(self.history.iter_mut().map(|h| &mut h.anime));
        for entry in targets {
            let Some(cover) = fresh
                .iter()
                .find(|a| a.key() == entry.key())
                .map(|a| a.cover_url.as_str())
                .filter(|cover| !cover.is_empty())
            else {
                continue;
            };
            if entry.cover_url != cover {
                entry.cover_url = cover.to_owned();
                changed += 1;
            }
        }
        changed
    }
    /// StreamingCommunity serves posters from a CDN whose domain rotates while
    /// the path stays valid: move every stored cover on a `host_prefix` CDN to
    /// the `origin` seen most recently. Returns the number of covers moved.
    pub fn rehost_artwork(
        &mut self,
        provider: ProviderId,
        host_prefix: &str,
        origin: &str,
    ) -> usize {
        let mut changed = 0;
        let mut targets: Vec<&mut Anime> = self.watchlist.iter_mut().collect();
        targets.extend(self.history.iter_mut().map(|h| &mut h.anime));
        for entry in targets
            .iter_mut()
            .filter(|entry| entry.provider == provider && !entry.cover_url.is_empty())
        {
            let Ok(url) = url::Url::parse(&entry.cover_url) else {
                continue;
            };
            let Some(host) = url.host_str() else {
                continue;
            };
            if !host.starts_with(host_prefix) || entry.cover_url.starts_with(&format!("{origin}/"))
            {
                continue;
            }
            let mut moved = format!("{origin}{}", url.path());
            if let Some(query) = url.query() {
                moved.push('?');
                moved.push_str(query);
            }
            entry.cover_url = moved;
            changed += 1;
        }
        changed
    }
    pub fn remember_search(&mut self, query: &str) {
        if query.trim().is_empty() {
            return;
        }
        self.recent_searches.retain(|q| q != query);
        self.recent_searches.insert(0, query.to_owned());
        self.recent_searches.truncate(12);
    }
}

/// Whether a stored cover still looks like it comes from the title's provider.
/// Empty covers and hosts of another provider (or of a removed integration)
/// are stale and get refreshed from the provider's details page.
#[must_use]
pub fn cover_is_plausible(anime: &Anime) -> bool {
    if anime.cover_url.is_empty() {
        return false;
    }
    let host = url::Url::parse(&anime.cover_url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
        .unwrap_or_default();
    let expected = match anime.provider {
        ProviderId::AnimeWorld => "animeworld",
        ProviderId::AnimeUnity => "animeunity",
        ProviderId::StreamingCommunity => "cdn.streamingcommunity",
    };
    host.contains(expected)
}

pub struct Store {
    pub dir: PathBuf,
    pub config: Config,
    pub library: Library,
    _lock: Option<File>,
}
impl Store {
    pub fn open(dir: Option<PathBuf>) -> Result<Self> {
        let (dir, config, library) = Self::load(dir)?;
        fs::create_dir_all(&dir).with_context(|| format!("Cannot create {}", dir.display()))?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join(".lock"))?;
        FileExt::try_lock(&lock).context(
            "Another anime-levisione instance is using this library; use a different --data-dir",
        )?;
        Ok(Self {
            dir,
            config,
            library,
            _lock: Some(lock),
        })
    }
    /// Read-only view for tools that do not mutate the library.
    /// Bidirectional sync must use `open` and hold the exclusive lock.
    pub fn open_readonly(dir: Option<PathBuf>) -> Result<Self> {
        let (dir, config, library) = Self::load(dir)?;
        Ok(Self {
            dir,
            config,
            library,
            _lock: None,
        })
    }
    /// Resolve paths without reading library data (also used for log export).
    pub fn directory(dir: Option<PathBuf>) -> Result<PathBuf> {
        dir.or_else(|| {
            directories::ProjectDirs::from("dev", "keewee", "anime-levisione")
                .map(|d| d.config_dir().to_path_buf())
        })
        .context("Cannot locate configuration directory; pass --data-dir")
    }
    fn load(dir: Option<PathBuf>) -> Result<(PathBuf, Config, Library)> {
        let dir = Self::directory(dir)?;
        fs::create_dir_all(&dir).with_context(|| format!("Cannot create {}", dir.display()))?;
        let config_path = dir.join("config.toml");
        let config = match fs::read_to_string(&config_path) {
            Ok(text) => parse_config(&text).with_context(|| {
                format!(
                    "Invalid {}; fix it before starting (file was not changed)",
                    config_path.display()
                )
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let config = Config::default();
                atomic_write(&config_path, toml::to_string_pretty(&config)?.as_bytes())?;
                config
            }
            Err(e) => return Err(e.into()),
        };
        let library_path = dir.join("library.json");
        let library: Library = match fs::read(&library_path) {
            Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| {
                format!(
                    "Invalid {}; preserved without overwriting",
                    library_path.display()
                )
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Library::default(),
            Err(e) => return Err(e.into()),
        };
        if library.version > 2 {
            bail!("This library was written by a newer anime-levisione; update before opening it");
        }
        Ok((dir, config, library))
    }
    pub fn save(&self, library: &Library) -> Result<()> {
        if self._lock.is_none() {
            bail!("This store is read-only; the TUI owns the library right now");
        }
        let mut library = library.clone();
        library.version = 2;
        atomic_write(
            &self.dir.join("library.json"),
            &serde_json::to_vec_pretty(&library)?,
        )
    }
    /// Persist config.toml.
    pub fn save_config(&self, config: &Config) -> Result<()> {
        if self._lock.is_none() {
            bail!("This store is read-only; the TUI owns the library right now");
        }
        atomic_write(
            &self.dir.join("config.toml"),
            toml::to_string_pretty(config)?.as_bytes(),
        )
    }
}
fn parse_config(text: &str) -> Result<Config> {
    let mut value: toml::Value = toml::from_str(text)?;
    // Accept the removed setting when upgrading, but never write it back.
    if let Some(table) = value.as_table_mut() {
        table.remove("anilist_client_id");
    }
    Ok(value.try_into()?)
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("File must have a parent directory")?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)
        .with_context(|| format!("Cannot atomically save {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn store_roundtrip_and_exclusive_lock() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(Some(dir.path().into()))?;
        assert!(Store::open(Some(dir.path().into())).is_err());
        let mut lib = Library::default();
        lib.remember_search("Naruto");
        lib.remember_search("Naruto");
        store.save(&lib)?;
        drop(store);
        let store = Store::open(Some(dir.path().into()))?;
        assert_eq!(store.library.recent_searches, ["Naruto"]);
        Ok(())
    }
    #[test]
    fn player_detection_prefers_mpv_then_falls_back() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mpv = dir.path().join("mpv");
        std::fs::write(&mpv, "")?;
        let vlc = dir.path().join("VLC");
        std::fs::write(&vlc, "")?;
        let candidates = [mpv.as_path(), Path::new("/nonexistent/mpv"), vlc.as_path()];
        assert_eq!(
            first_available(candidates).as_deref(),
            Some(mpv.to_str().expect("path"))
        );
        assert_eq!(
            first_available(["/nonexistent/mpv", "/nonexistent/vlc"]),
            None
        );
        let default_candidates = player_candidates();
        let first_mpv = default_candidates
            .iter()
            .position(|path| path.to_string_lossy().to_ascii_lowercase().contains("mpv"))
            .expect("mpv candidate");
        let first_vlc = default_candidates
            .iter()
            .position(|path| path.to_string_lossy().to_ascii_lowercase().contains("vlc"))
            .expect("vlc candidate");
        assert!(
            first_mpv < first_vlc,
            "mpv should be preferred over vlc for automatic resume tracking"
        );
        Ok(())
    }
    #[test]
    fn config_preferred_audio_and_mouse_default_and_roundtrip() -> Result<()> {
        let parsed = parse_config("preferred_audio = \"ita\"\nmouse = true\n")?;
        assert_eq!(parsed.preferred_audio.as_deref(), Some("ita"));
        assert!(parsed.mouse);
        let disabled = parse_config("preferred_audio = \"jpn\"\nmouse = false\n")?;
        assert!(!disabled.mouse);
        let minimal = parse_config("private = false\n")?;
        assert_eq!(minimal.preferred_audio, None);
        assert!(minimal.mouse, "mouse is on unless opted out");
        assert!(!minimal.autoplay_next);
        assert_eq!(minimal.dismissed_update, None);
        let full = parse_config("autoplay_next = true\ndismissed_update = \"0.7.0\"\n")?;
        assert!(full.autoplay_next);
        assert_eq!(full.dismissed_update.as_deref(), Some("0.7.0"));
        Ok(())
    }
    #[test]
    fn player_detection_searches_path_directories() -> Result<()> {
        let dir = tempfile::tempdir()?;
        #[cfg(target_os = "windows")]
        let executable = dir.path().join("mpv.exe");
        #[cfg(not(target_os = "windows"))]
        let executable = dir.path().join("mpv");
        std::fs::write(&executable, "")?;
        assert_eq!(
            find_in_directories(Path::new("mpv"), [dir.path().to_path_buf()]).as_deref(),
            Some(executable.as_path())
        );
        Ok(())
    }
    #[test]
    fn legacy_config_migrates_without_accepting_other_unknown_settings() -> Result<()> {
        let config = parse_config("anilist_client_id = 123\nprivate = true\n")?;
        assert!(config.private);
        assert!(!toml::to_string(&config)?.contains("anilist"));
        assert!(parse_config("surprise_setting = true").is_err());
        Ok(())
    }
    #[test]
    fn legacy_v1_sync_checkpoint_is_dropped_without_losing_library_data() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let legacy_json = r#"{
            "version": 2,
            "watchlist": [{
                "provider": "animeworld",
                "id": "1",
                "title": "Frieren"
            }],
            "history": [],
            "recent_searches": ["frieren"],
            "sync_checkpoint": {
                "account": "old-v1-hash",
                "state": {
                    "version": 1,
                    "bookmarks": {
                        "AW:1": {
                            "stamp": { "clock": 1, "device": "abc" },
                            "value": { "provider": "animeworld", "id": "1", "title": "Frieren" }
                        }
                    },
                    "episodes": {}
                }
            }
        }"#;
        fs::write(dir.path().join("library.json"), legacy_json)?;
        let store = Store::open(Some(dir.path().into()))?;
        assert_eq!(store.library.watchlist.len(), 1);
        assert_eq!(store.library.watchlist[0].title, "Frieren");
        assert_eq!(store.library.recent_searches, ["frieren"]);
        assert!(store.library.sync_checkpoint.is_none());
        Ok(())
    }

    #[test]
    fn artwork_refresh_replaces_stale_snapshots_and_rehosts_rotating_cdns() -> Result<()> {
        let mut lib = Library::default();
        let stale = anime("AW", "1", "");
        let legacy = anime("AU", "7", "https://img.animeworld.tv/old.jpg");
        let sc = anime(
            "SC",
            "9",
            "https://cdn.streamingcommunityz.day/images/a.webp",
        );
        lib.watchlist = vec![stale.clone(), legacy.clone(), sc.clone()];
        lib.record(
            anime("AU", "7", ""),
            Progress {
                episode: Episode {
                    id: "e".into(),
                    number: "1".into(),
                    title: String::new(),
                },
                seconds: 10.0,
                duration: 100.0,
                completed: false,
            },
        );
        assert_eq!(
            lib.stale_artwork().len(),
            2,
            "empty and foreign-host covers are stale; old CDN hosts still answer"
        );
        assert_eq!(
            lib.refresh_artwork(&[anime("AW", "2", "https://cdn.example/x.jpg")]),
            0,
            "unknown titles are ignored"
        );
        assert_eq!(
            lib.refresh_artwork(&[anime("AW", "1", "")]),
            0,
            "empty covers never overwrite"
        );
        assert_eq!(
            lib.refresh_artwork(&[anime("AU", "7", "https://img.animeunity.cv/new.jpg")]),
            2,
            "watchlist and history snapshots are both refreshed"
        );
        assert_eq!(
            lib.watchlist[1].cover_url,
            "https://img.animeunity.cv/new.jpg"
        );
        assert_eq!(
            lib.history[0].anime.cover_url,
            "https://img.animeunity.cv/new.jpg"
        );
        assert!(cover_is_plausible(&lib.watchlist[1]));
        assert_eq!(
            lib.rehost_artwork(
                ProviderId::StreamingCommunity,
                "cdn.streamingcommunity",
                "https://cdn.streamingcommunityz.eat"
            ),
            1
        );
        assert_eq!(
            lib.watchlist[2].cover_url,
            "https://cdn.streamingcommunityz.eat/images/a.webp"
        );
        assert!(cover_is_plausible(&lib.watchlist[2]));
        assert_eq!(
            lib.rehost_artwork(
                ProviderId::StreamingCommunity,
                "cdn.streamingcommunity",
                "https://cdn.streamingcommunityz.eat"
            ),
            0,
            "already on the current CDN"
        );
        assert!(!cover_is_plausible(&anime(
            "AU",
            "1",
            "https://s4.anilist.co/x.jpg"
        )));
        Ok(())
    }

    fn anime(provider: &str, id: &str, cover: &str) -> Anime {
        let provider = match provider {
            "AW" => "animeworld",
            "AU" => "animeunity",
            "SC" => "streamingcommunity",
            other => other,
        };
        serde_json::from_value(serde_json::json!({
            "provider": provider, "id": id, "title": "T", "cover_url": cover
        }))
        .expect("anime")
    }

    #[test]
    fn bare_player_names_resolve_only_when_missing_from_path() {
        assert_eq!(
            resolve_player_name("/opt/player/bin/mpv"),
            None,
            "paths are kept"
        );
        assert_eq!(
            resolve_player_name("something-else"),
            None,
            "unknown players stay"
        );
        let current_exe = std::env::current_exe().expect("exe");
        if let Some(exe) = current_exe.to_str() {
            assert_eq!(resolve_player_name(exe), None);
        }
        if let Some(resolved) = resolve_player_name("mpv") {
            assert!(Path::new(&resolved).is_file(), "{resolved}");
            assert!(resolved.contains("mpv"));
        }
    }

    #[test]
    fn corrupted_library_is_not_silently_reset() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("library.json");
        fs::write(&path, "{broken")?;
        assert!(Store::open(Some(dir.path().into())).is_err());
        assert_eq!(fs::read_to_string(path)?, "{broken");
        Ok(())
    }
}
