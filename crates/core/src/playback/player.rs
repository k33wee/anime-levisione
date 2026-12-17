//! External player control: mpv is preferred (resume, watched tracking and
//! end-of-stream detection over its IPC socket); VLC is the fallback and gets
//! the same headers, resume position and audio selection on its command line.

use anyhow::{Context, Result, bail};
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use std::time::Duration;
use std::{path::Path, process::Stdio};
use tokio::process::Command;

#[cfg(unix)]
use super::PlayerProgress;
use super::{EventSink, PlaybackEvent};
#[cfg(unix)]
use crate::store::Progress;
use crate::{
    audio::AudioTrack,
    diagnostics::{self, DiagnosticEvent, DiagnosticOperation},
    media_error,
    model::{Anime, Episode},
    provider::{Media, http::USER_AGENT},
    store::Config,
};

pub struct PlayRequest {
    pub id: u64,
    pub media: Media,
    pub anime: Anime,
    pub episode: Episode,
    pub resume: f64,
    pub audio: Option<AudioTrack>,
    pub audio_warning: Option<String>,
}

/// Share of the duration after which an episode counts as watched.
pub const WATCHED_RATIO: f64 = 0.90;

/// Whether a player position counts as having finished the episode.
#[must_use]
pub fn is_completed(position: f64, duration: f64) -> bool {
    duration > 0.0 && position / duration >= WATCHED_RATIO
}

/// Resume position for a new playback: restarts ignore saved progress and
/// completed episodes start over instead of skipping to the credits.
#[must_use]
pub fn resume_position(saved_seconds: Option<f64>, completed: bool, restart: bool) -> f64 {
    match saved_seconds {
        Some(seconds) if !restart && !completed => seconds,
        _ => 0.0,
    }
}

pub fn is_mpv(config: &Config) -> bool {
    Path::new(&config.player)
        .file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("mpv"))
}
pub fn is_vlc(config: &Config) -> bool {
    Path::new(&config.player)
        .file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("vlc"))
}
pub fn supports_audio_choice(config: &Config) -> bool {
    is_mpv(config) || is_vlc(config)
}

/// `source` is what the player loads: the stream URL, a local file, or a
/// loopback copy of a trimmed HLS master (see [`super::hls`]).
fn player_command(config: &Config, request: &PlayRequest, source: &str, socket: &Path) -> Command {
    // Only mpv (Unix IPC socket) uses the socket path.
    #[cfg(not(unix))]
    let _ = socket;
    let PlayRequest {
        media,
        anime,
        episode,
        resume,
        audio,
        ..
    } = request;
    let mut command = Command::new(&config.player);
    command
        .args(&config.player_args)
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if is_mpv(config) {
        command
            .arg("--no-terminal")
            .arg("--keep-open=no")
            .arg(format!(
                "--force-media-title={} · Episode {}",
                anime.title, episode.number
            ));
        #[cfg(unix)]
        command.arg(format!("--input-ipc-server={}", socket.display()));
        if resume.is_finite() && *resume > 3.0 {
            command.arg(format!("--start={resume:.0}"));
        }
        if let Media::Remote(s) = &media {
            command
                .arg(format!("--referrer={}", s.referer))
                .arg(format!("--user-agent={USER_AGENT}"));
        }
        if let Some(track) = audio {
            if let Some(language) = &track.language {
                command.arg("--aid=auto").arg(format!("--alang={language}"));
            } else {
                command
                    .arg("--alang=")
                    .arg(format!("--aid={}", track.index + 1));
            }
        }
        command.arg("--");
    } else if is_vlc(config) {
        command.arg("--play-and-exit");
        if resume.is_finite() && *resume > 3.0 {
            command.arg(format!("--start-time={resume:.0}"));
        }
        if let Media::Remote(s) = &media {
            command
                .arg(format!("--http-referrer={}", s.referer))
                .arg(format!("--http-user-agent={USER_AGENT}"));
        }
        if let Some(track) = audio {
            // A startup language survives VLC's HLS track-ID recreation. Clear
            // numeric overrides in player_args before applying this choice.
            command.arg("--audio-track-id=-1");
            if let Some(language) = &track.language {
                command
                    .arg("--audio-track=-1")
                    .arg(format!("--audio-language={language}"));
            } else {
                command
                    .arg("--audio-language=any")
                    .arg(format!("--audio-track={}", track.index));
            }
        }
        command.arg("--");
    }
    command.arg(source);
    command
}

/// Run the player until it exits, reporting start, progress (mpv only) and
/// the final result. `Err` means the media could not be played; the player
/// having been closed by the user is a success.
pub async fn play(config: Config, request: PlayRequest, sink: EventSink) -> Result<()> {
    let temp = tempfile::Builder::new()
        .prefix("anime-levisione-")
        .tempdir()?;
    let socket = temp.path().join("mpv.sock");
    // VLC spends seconds probing every rendition of an HLS master; a trimmed
    // local copy starts it faster. Any failure falls back to the original URL.
    let mut local_master: Option<super::hls::LocalMaster> = None;
    let source = match &request.media {
        Media::Remote(stream) if is_vlc(&config) && crate::provider::is_hls_url(&stream.url) => {
            match super::hls::vlc_master(stream).await {
                Ok(Some(local)) => {
                    let url = local.url.clone();
                    local_master = Some(local);
                    url
                }
                Ok(None) => request.media.source(),
                Err(error) => {
                    diagnostics::record(DiagnosticEvent::Error {
                        failure: diagnostics::failure(&error),
                        detail: diagnostics::safe_detail(&error),
                    });
                    request.media.source()
                }
            }
        }
        _ => request.media.source(),
    };
    let mut command = player_command(&config, &request, &source, &socket);
    let PlayRequest {
        id,
        media: _,
        anime,
        episode,
        resume,
        audio,
        audio_warning,
    } = request;
    let mut child = command.spawn().with_context(|| {
        format!(
            "Cannot start '{}'; install VLC or mpv, or set player in config.toml",
            config.player
        )
    })?;
    diagnostics::record(DiagnosticEvent::Player {
        session: id,
        state: "opened".into(),
        code: None,
        ms: None,
    });
    sink.send(PlaybackEvent::Started {
        request_id: id,
        audio: audio.map(|track| track.label),
        warning: audio_warning,
    });
    let stderr = child.stderr.take().context("Player stderr unavailable")?;
    #[cfg(unix)]
    let monitor = if is_mpv(&config) {
        Some(tokio::spawn(monitor(
            socket,
            anime,
            episode,
            resume,
            sink.clone(),
        )))
    } else {
        None
    };
    #[cfg(not(unix))]
    let _ = (socket, anime, episode, sink, resume);
    let (status, output) = media_error::capture(stderr, child.wait()).await;
    let status = status?;
    diagnostics::record(DiagnosticEvent::Player {
        session: id,
        state: if status.success() {
            "exited_ok"
        } else {
            "exited_err"
        }
        .into(),
        code: status.code(),
        ms: None,
    });
    #[cfg(unix)]
    if let Some(monitor) = monitor {
        // EOF normally reaches the observer first; allow its final buffered update.
        let _ = tokio::time::timeout(Duration::from_millis(400), monitor).await;
    }
    // VLC reports a successful process exit even for an unreadable media URL.
    // Require its explicit fatal-input marker: decoder/HTTP fallback warnings alone
    // do not mean playback failed.
    let failure = if is_vlc(&config) {
        output.vlc_failure()
    } else if !status.success() {
        output.failure
    } else {
        None
    };
    if let Some(error) = failure {
        error.record(DiagnosticOperation::Playback);
        return Err(error.into());
    }
    // The loopback copy of the HLS master is only needed while the player runs.
    drop(local_master);
    let tail = output.tail;
    if !status.success() {
        bail!(
            "Player exited with {status}. {}",
            if tail.is_empty() {
                "Check player installation and retry the episode."
            } else {
                &tail
            }
        );
    }
    Ok(())
}

/// Observe mpv's time-pos/duration/eof-reached properties over its IPC socket
/// and forward throttled progress reports. The final report is always sent.
#[cfg(unix)]
async fn monitor(socket: PathBuf, anime: Anime, episode: Episode, resume: f64, sink: EventSink) {
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::UnixStream,
    };
    let mut stream = None;
    for _ in 0..80 {
        if let Ok(s) = UnixStream::connect(&socket).await {
            stream = Some(s);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let Some(mut stream) = stream else {
        return;
    };
    for (id, name) in [(1, "time-pos"), (2, "duration"), (3, "eof-reached")] {
        let cmd = serde_json::json!({"command": ["observe_property", id, name]}).to_string() + "\n";
        if stream.write_all(cmd.as_bytes()).await.is_err() {
            return;
        }
    }
    let mut progress = Progress {
        episode,
        seconds: resume,
        duration: 0.0,
        completed: false,
    };
    let mut lines = BufReader::new(stream).lines();
    let mut last_sent: Option<tokio::time::Instant> = None;
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if v["event"] != "property-change" {
            continue;
        }
        match v["name"].as_str() {
            Some("time-pos") => {
                if let Some(seconds) = v["data"].as_f64() {
                    progress.seconds = seconds;
                }
            }
            Some("duration") => {
                if let Some(duration) = v["data"].as_f64() {
                    progress.duration = duration;
                }
            }
            Some("eof-reached") if v["data"] == true => progress.completed = true,
            _ => {}
        }
        progress.completed |= is_completed(progress.seconds, progress.duration);
        if last_sent.is_none_or(|t| t.elapsed() >= Duration::from_secs(2)) || progress.completed {
            sink.send(PlaybackEvent::Progress(Box::new(PlayerProgress {
                anime: anime.clone(),
                progress: progress.clone(),
            })));
            last_sent = Some(tokio::time::Instant::now());
        }
    }
    sink.send(PlaybackEvent::Progress(Box::new(PlayerProgress {
        anime,
        progress,
    })));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::Stream;
    #[cfg(unix)]
    use tokio::sync::mpsc;

    fn request(audio: Option<AudioTrack>) -> PlayRequest {
        PlayRequest {
            id: 7,
            media: Media::Remote(Stream {
                url: "https://cdn.example/playlist/42?token=signed"
                    .parse()
                    .expect("url"),
                referer: "https://player.example/embed/42".into(),
            }),
            anime: serde_json::from_value(serde_json::json!({
                "provider": "streamingcommunity", "id": "42-test", "title": "Test",
            }))
            .expect("anime"),
            episode: Episode {
                id: "9".into(),
                number: "3".into(),
                title: String::new(),
            },
            resume: 42.0,
            audio,
            audio_warning: None,
        }
    }
    fn args(config: Config, request: &PlayRequest) -> Vec<String> {
        player_command(
            &config,
            request,
            &request.media.source(),
            Path::new("/tmp/test.sock"),
        )
        .as_std()
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
    }
    fn english() -> AudioTrack {
        AudioTrack {
            language: Some("eng".into()),
            label: "English".into(),
            index: 1,
            default: false,
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn vlc_exit_zero_with_a_fatal_input_error_is_reported_as_failure() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir()?;
        let executable = directory.path().join("vlc");
        std::fs::write(
            &executable,
            "#!/bin/sh\nprintf '%s\\n' 'HTTP 503 error' \"main input error: VLC is unable to open the MRL https://private.example/?token=SECRET\" >&2\nexit 0\n",
        )?;
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700))?;
        let config = Config {
            player: executable.to_string_lossy().into_owned(),
            ..Config::default()
        };
        let (tx, _rx) = mpsc::unbounded_channel();
        let error = play(config.clone(), request(None), EventSink::from(tx))
            .await
            .expect_err("VLC lied about success");
        assert_eq!(
            error
                .downcast_ref::<media_error::MediaError>()
                .expect("typed error")
                .status,
            Some(503)
        );
        assert!(!format!("{error:#}").contains("SECRET"));
        std::fs::write(
            &executable,
            "#!/bin/sh\necho 'main decoder error: buffer deadlock prevented' >&2\nexit 0\n",
        )?;
        let (tx, _rx) = mpsc::unbounded_channel();
        play(config, request(None), EventSink::from(tx)).await?;
        Ok(())
    }

    #[test]
    fn selected_vlc_language_overrides_preferences_without_losing_resume_or_headers() {
        let request = request(Some(english()));
        let args = args(
            Config {
                player: "vlc".into(),
                player_args: vec!["--audio-language=ita".into(), "--audio-track=0".into()],
                ..Config::default()
            },
            &request,
        );
        assert!(args.contains(&"--audio-track-id=-1".into()));
        assert_eq!(
            args.iter()
                .rfind(|arg| arg.starts_with("--audio-language=")),
            Some(&"--audio-language=eng".into())
        );
        assert_eq!(
            args.iter().rfind(|arg| arg.starts_with("--audio-track=")),
            Some(&"--audio-track=-1".into())
        );
        assert!(args.contains(&"--start-time=42".into()));
        assert!(args.contains(&"--http-referrer=https://player.example/embed/42".into()));
        assert_eq!(args.last(), Some(&request.media.source()));
        assert_eq!(args[args.len() - 2], "--");
    }

    #[test]
    fn mpv_uses_language_and_unknown_file_tracks_use_audio_ordinals() {
        let config = Config {
            player: "mpv".into(),
            ..Config::default()
        };
        let selected = args(config.clone(), &request(Some(english())));
        assert!(selected.contains(&"--aid=auto".into()));
        assert!(selected.contains(&"--alang=eng".into()));
        assert!(selected.contains(&"--start=42".into()));
        let unknown = AudioTrack {
            language: None,
            ..english()
        };
        assert!(args(config, &request(Some(unknown.clone()))).contains(&"--aid=2".into()));
        let vlc = args(
            Config {
                player: "vlc".into(),
                ..Config::default()
            },
            &request(Some(unknown)),
        );
        assert!(vlc.contains(&"--audio-track=1".into()));
    }

    #[test]
    fn no_choice_preserves_the_configured_player_audio_defaults() {
        let config = Config {
            player: "vlc".into(),
            player_args: vec!["--audio-language=ita".into()],
            ..Config::default()
        };
        let args = args(config, &request(None));
        assert_eq!(
            args.iter()
                .filter(|arg| arg.starts_with("--audio-"))
                .count(),
            1
        );
        assert!(args.contains(&"--audio-language=ita".into()));
    }

    #[test]
    fn watched_threshold_and_resume_rules_are_shared() {
        assert!(is_completed(1260.0, 1400.0));
        assert!(!is_completed(1259.0, 1400.0));
        assert!(!is_completed(10.0, 0.0), "unknown duration never completes");
        assert_eq!(resume_position(Some(120.0), false, false), 120.0);
        assert_eq!(resume_position(Some(120.0), false, true), 0.0);
        assert_eq!(resume_position(None, false, false), 0.0);
        assert_eq!(resume_position(Some(120.0), true, false), 0.0);
    }
}
