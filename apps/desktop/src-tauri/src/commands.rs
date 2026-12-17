//! Tauri commands: one thin, typed wrapper per core operation. Errors cross
//! the IPC as redacted strings (`{:#}` of the anyhow chain).

use std::path::PathBuf;

use anime_levisione_core::{
    diagnostics,
    model::{Anime, Episode},
    playback::{self, OfflineEpisode},
    provider::Media,
    service::{App, AppSettings, LibrarySnapshot, TitleDetails},
    update::Release,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use crate::{
    Desktop,
    player::{self, DownloadsView},
};

/// Session facts the frontend needs before anything else.
#[derive(Clone, Serialize, PartialEq)]
pub struct AppInfo {
    pub version: &'static str,
    pub demo: bool,
    pub data_dir: Option<String>,
    pub startup_error: Option<String>,
    /// An installed mpv, offered when another player is configured: it starts
    /// HLS streams faster, pauses instantly and reports progress.
    pub mpv_path: Option<String>,
}

fn info(desktop: &Desktop, core: Option<&App>) -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        demo: desktop.demo,
        data_dir: core
            .and_then(App::directory)
            .map(|dir| dir.display().to_string())
            .or_else(|| {
                desktop
                    .data_dir
                    .as_ref()
                    .map(|dir| dir.display().to_string())
            }),
        startup_error: desktop.startup_error(),
        mpv_path: anime_levisione_core::store::mpv_path(),
    }
}

#[tauri::command]
pub async fn app_info(state: State<'_, Desktop>) -> Result<AppInfo, String> {
    Ok(info(&state, state.core.read().expect("core").as_ref()))
}

/// Retry after a startup failure (another instance held the library lock).
#[tauri::command]
pub async fn open_library(state: State<'_, Desktop>, handle: AppHandle) -> Result<AppInfo, String> {
    let options = crate::Options {
        demo: state.demo,
        data_dir: state.data_dir.clone(),
    };
    let app = crate::open_library(&options)?;
    state.set_core(app.clone());
    state.heal_artwork(&handle);
    Ok(info(&state, Some(&app)))
}

#[tauri::command]
pub async fn search(state: State<'_, Desktop>, query: String) -> Result<Vec<Anime>, String> {
    state.core()?.search(&query).await.map_err(redact)
}

#[tauri::command]
pub async fn snapshot(state: State<'_, Desktop>) -> Result<LibrarySnapshot, String> {
    Ok(state.core()?.snapshot())
}

#[tauri::command]
pub async fn title(state: State<'_, Desktop>, anime: Anime) -> Result<TitleDetails, String> {
    state.core()?.title(&anime).await.map_err(redact)
}

#[tauri::command]
pub async fn toggle_watchlist(state: State<'_, Desktop>, anime: Anime) -> Result<bool, String> {
    let core = state.core()?;
    run_blocking(move || core.toggle_watchlist(&anime).map_err(redact)).await
}

#[tauri::command]
pub async fn mark_watched(
    state: State<'_, Desktop>,
    anime: Anime,
    episode: Episode,
    watched: bool,
) -> Result<Vec<String>, String> {
    let core = state.core()?;
    run_blocking(move || core.mark_watched(&anime, &episode, watched).map_err(redact)).await
}

#[tauri::command]
pub async fn settings(state: State<'_, Desktop>) -> Result<AppSettings, String> {
    Ok(state.core()?.settings())
}

#[tauri::command]
pub async fn save_settings(
    state: State<'_, Desktop>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    state
        .core()?
        .save_settings(settings)
        .await
        .map(|config| AppSettings::from(&config))
        .map_err(redact)
}

/// Episodes already on disk under `download_dir`.
#[tauri::command]
pub async fn offline(state: State<'_, Desktop>) -> Result<Vec<OfflineEpisode>, String> {
    let core = state.core()?;
    run_blocking(move || playback::scan_offline(&core.config().download_dir).map_err(redact)).await
}

/// Delete a downloaded episode and its manifest. Only files under the
/// configured download directory can be removed.
#[tauri::command]
pub async fn remove_offline(state: State<'_, Desktop>, path: String) -> Result<(), String> {
    let core = state.core()?;
    run_blocking(move || {
        let root = core.config().download_dir;
        let path = PathBuf::from(&path);
        let inside = path
            .parent()
            .is_some_and(|parent| parent.starts_with(&root) && parent != root);
        if !inside || path.extension().is_none_or(|extension| extension != "mkv") {
            return Err("Only downloaded episodes can be removed".into());
        }
        std::fs::remove_file(&path).map_err(|error| format!("Cannot remove {path:?}: {error}"))?;
        let _ = std::fs::remove_file(path.with_extension("json"));
        Ok(())
    })
    .await?;
    Ok(())
}

#[tauri::command]
pub async fn diagnostics(state: State<'_, Desktop>) -> Result<Vec<String>, String> {
    Ok(state.core()?.diagnostics().await)
}

/// Ask where to save the diagnostic logs and write them there. `None` when
/// the dialog is dismissed.
#[tauri::command]
pub async fn export_diagnostics(
    state: State<'_, Desktop>,
    handle: AppHandle,
) -> Result<Option<String>, String> {
    if state.demo {
        return Err("Diagnostic logs are not written in demo mode".into());
    }
    let dialog = handle.clone();
    let path = run_blocking(move || {
        Ok::<_, String>(
            dialog
                .dialog()
                .file()
                .set_file_name("anime-levisione-diagnostics.jsonl")
                .blocking_save_file(),
        )
    })
    .await?;
    let Some(path) = path else {
        return Ok(None);
    };
    let path = path.into_path().map_err(|error| error.to_string())?;
    let snapshot = diagnostics::snapshot().map_err(|_| "Diagnostics unavailable".to_string())?;
    tokio::fs::write(&path, snapshot)
        .await
        .map_err(|error| format!("Cannot write {}: {error}", path.display()))?;
    Ok(Some(path.display().to_string()))
}

#[tauri::command]
pub async fn telegram_status(state: State<'_, Desktop>) -> Result<Option<String>, String> {
    Ok(state.core()?.telegram_status())
}

#[tauri::command]
pub async fn telegram_connect(
    state: State<'_, Desktop>,
    token: String,
    chat_id: String,
) -> Result<String, String> {
    state
        .core()?
        .telegram_connect(&token, &chat_id)
        .await
        .map_err(redact)
}

#[tauri::command]
pub async fn telegram_disconnect(state: State<'_, Desktop>) -> Result<(), String> {
    state.core()?.telegram_disconnect().await.map_err(redact)
}

#[tauri::command]
pub async fn telegram_sync(state: State<'_, Desktop>, handle: AppHandle) -> Result<(), String> {
    state.core()?.telegram_sync().await.map_err(redact)?;
    let _ = handle.emit("library-changed", ());
    Ok(())
}

#[tauri::command]
pub async fn check_update(state: State<'_, Desktop>) -> Result<Option<Release>, String> {
    Ok(state.core()?.check_update().await.unwrap_or_default())
}

#[tauri::command]
pub async fn dismiss_update(state: State<'_, Desktop>, version: String) -> Result<(), String> {
    let core = state.core()?;
    run_blocking(move || core.dismiss_update(&version).map_err(redact)).await
}

/// Release pages open in the default browser, never inside the webview.
#[tauri::command]
pub async fn open_url(handle: AppHandle, url: String) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Only web links can be opened".into());
    }
    handle
        .opener()
        .open_url(url, None::<&str>)
        .map_err(|error| error.to_string())
}

/// One episode to hand to mpv/VLC.
#[derive(Deserialize)]
pub struct PlayArgs {
    anime: Anime,
    episode: Episode,
    /// Play order for previous/next and autoplay; defaults to the episode alone.
    #[serde(default)]
    sequence: Vec<Episode>,
    /// Path of a downloaded file to play instead of the provider stream.
    local: Option<String>,
    #[serde(default)]
    restart: bool,
    /// Ask for the audio language even when the preferred one is available.
    #[serde(default)]
    choose_audio: bool,
}

/// Start playback; events flow back as `playback-session`, `audio-prompt`
/// and `playback-event`. Returns the request id they refer to.
#[tauri::command]
pub async fn play(
    state: State<'_, Desktop>,
    handle: AppHandle,
    request: PlayArgs,
) -> Result<u64, String> {
    let core = state.core()?;
    let sequence = if request.sequence.is_empty() {
        vec![request.episode.clone()]
    } else {
        request.sequence
    };
    let saved = core.progress(&request.anime, &request.episode);
    let job = playback::PlayJob {
        variants: anime_variants(&sequence, &request.episode),
        anime: request.anime,
        episode: request.episode,
        local: request.local.map(PathBuf::from).map(Media::Local),
        resume: playback::resume_position(
            saved.as_ref().map(|point| point.position_seconds),
            saved.is_some_and(|point| point.completed),
            request.restart,
        ),
    };
    Ok(player::start_player(
        handle,
        core,
        state.jobs.clone(),
        job,
        sequence,
        request.choose_audio,
    ))
}

/// Alternative audio versions of `episode` within its sequence.
fn anime_variants(sequence: &[Episode], episode: &Episode) -> Vec<Episode> {
    anime_levisione_core::model::variants(sequence, episode)
}

#[tauri::command]
pub async fn stop_playback(state: State<'_, Desktop>) -> Result<(), String> {
    state.jobs.stop_player();
    let _ = state.core()?.flush_progress();
    Ok(())
}

/// Answer an `audio-prompt` event: the track ordinal, or `None` to cancel.
#[tauri::command]
pub async fn answer_audio(
    state: State<'_, Desktop>,
    request_id: u64,
    track: Option<usize>,
) -> Result<(), String> {
    state.jobs.answer(request_id, track);
    Ok(())
}

/// Queue an ffmpeg download (one runs at a time).
#[tauri::command]
pub async fn download(
    state: State<'_, Desktop>,
    handle: AppHandle,
    anime: Anime,
    episode: Episode,
    sequence: Vec<Episode>,
    choose_audio: bool,
) -> Result<(), String> {
    let core = state.core()?;
    let job = playback::DownloadJob {
        variants: anime_variants(&sequence, &episode),
        anime,
        episode,
    };
    player::start_download(handle, core, state.jobs.clone(), job, choose_audio);
    Ok(())
}

#[tauri::command]
pub async fn cancel_download(state: State<'_, Desktop>, handle: AppHandle) -> Result<(), String> {
    state.jobs.cancel_download();
    player::emit_downloads(&handle, &state.jobs);
    Ok(())
}

#[tauri::command]
pub async fn downloads(state: State<'_, Desktop>) -> Result<DownloadsView, String> {
    Ok(state.jobs.view())
}

fn redact(error: anyhow::Error) -> String {
    format!("{error:#}")
}

/// Run a short blocking core call (file writes under the library lock) off
/// the async workers, with the same error redaction as the async ones.
async fn run_blocking<T, F>(work: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| error.to_string())?
}
