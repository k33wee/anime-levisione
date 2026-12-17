//! Desktop GUI of anime-levisione (Tauri v2): the shared Rust core behind a
//! native webview. Rust owns the library, sync, player and downloads; the
//! TypeScript frontend only renders state and forwards user actions through
//! the commands in [`commands`].

mod commands;
mod player;

use std::{path::PathBuf, sync::RwLock};

use anime_levisione_core::{
    diagnostics,
    service::{App, AppSettings},
    store::Store,
};
use player::Jobs;
use tauri::{Emitter, Manager};

pub struct Desktop {
    pub demo: bool,
    pub data_dir: Option<PathBuf>,
    core: RwLock<Option<App>>,
    /// Why the library could not be opened at startup (usually the TUI's lock).
    startup_error: RwLock<Option<String>>,
    pub jobs: Jobs,
}

impl Desktop {
    /// The shared core, or the startup failure when the library is not open.
    fn core(&self) -> Result<App, String> {
        self.core
            .read()
            .expect("core")
            .clone()
            .ok_or_else(|| self.not_open_reason())
    }
    /// Why the library is not open, for the UI; empty once it opens.
    fn startup_error(&self) -> Option<String> {
        self.startup_error.read().expect("startup error").clone()
    }
    fn not_open_reason(&self) -> String {
        self.startup_error()
            .unwrap_or_else(|| "The library is not open".into())
    }
    fn set_core(&self, app: App) {
        *self.core.write().expect("core") = Some(app);
        *self.startup_error.write().expect("startup error") = None;
    }
    /// Saved titles may carry a missing or rotated cover: refresh them from the
    /// providers in the background and tell the UI when something changed.
    fn heal_artwork(&self, handle: &tauri::AppHandle) {
        let Ok(core) = self.core() else {
            return;
        };
        let handle = handle.clone();
        tauri::async_runtime::spawn(async move {
            if core.heal_artwork().await > 0 {
                let _ = handle.emit("library-changed", ());
            }
        });
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    demo: bool,
    data_dir: Option<PathBuf>,
}

/// `--demo` previews the UI without providers or writes; `--data-dir DIR`
/// selects the config/library directory (shared with the TUI).
fn options(args: impl IntoIterator<Item = String>) -> Options {
    let mut options = Options::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--demo" => options.demo = true,
            "--data-dir" => options.data_dir = args.next().map(PathBuf::from),
            _ => {}
        }
    }
    options
}

fn open_library(options: &Options) -> Result<App, String> {
    let app = if options.demo {
        App::ephemeral()
    } else {
        App::open(options.data_dir.clone())
    };
    let app = app.map_err(|error| format!("{error:#}"))?;
    // A bare `mpv`/`vlc` from a shell PATH would not launch from the desktop.
    let mut config = app.config();
    if let Some(player) = anime_levisione_core::store::resolve_player_name(&config.player) {
        config.player = player;
        if let Ok(saved) =
            tauri::async_runtime::block_on(app.save_settings(AppSettings::from(&config)))
        {
            let _ = saved;
        }
    }
    Ok(app)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let options = options(std::env::args().skip(1));
    if !options.demo
        && let Ok(dir) = Store::directory(options.data_dir.clone())
    {
        let _ = diagnostics::initialize(&dir.join("logs"));
    }
    let core = open_library(&options);
    let startup_error = core.as_ref().err().cloned();
    let desktop = Desktop {
        demo: options.demo,
        data_dir: options.data_dir.clone(),
        core: RwLock::new(core.ok()),
        startup_error: RwLock::new(startup_error),
        jobs: Jobs::default(),
    };
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(desktop)
        .setup(|app| {
            app.state::<Desktop>().heal_artwork(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::open_library,
            commands::search,
            commands::snapshot,
            commands::title,
            commands::toggle_watchlist,
            commands::mark_watched,
            commands::settings,
            commands::save_settings,
            commands::offline,
            commands::remove_offline,
            commands::diagnostics,
            commands::export_diagnostics,
            commands::telegram_status,
            commands::telegram_connect,
            commands::telegram_disconnect,
            commands::telegram_sync,
            commands::check_update,
            commands::dismiss_update,
            commands::open_url,
            commands::play,
            commands::stop_playback,
            commands::answer_audio,
            commands::download,
            commands::cancel_download,
            commands::downloads,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_flags_are_optional_and_ordered_freely() {
        assert_eq!(options([]), Options::default());
        assert_eq!(
            options(["--data-dir", "/tmp/x", "--demo"].map(String::from)),
            Options {
                demo: true,
                data_dir: Some(PathBuf::from("/tmp/x"))
            }
        );
        assert_eq!(
            options(["--demo", "--data-dir"].map(String::from)),
            Options {
                demo: true,
                data_dir: None
            },
            "a missing value never panics"
        );
        assert_eq!(options(["--ignored"].map(String::from)), Options::default());
    }

    #[test]
    fn demo_opens_an_ephemeral_library_without_a_directory() {
        let app = open_library(&Options {
            demo: true,
            data_dir: None,
        })
        .expect("ephemeral");
        assert!(!app.is_persistent());
        assert!(app.directory().is_none());
    }
}
