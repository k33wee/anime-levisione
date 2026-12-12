//! Bounded, redacted local diagnostic logs (rotating JSONL).
//!
//! Records technical timings, HTTP statuses, structural error kinds, and crash
//! locations without ever persisting URLs, tokens, paths, search queries, or
//! library titles.

use std::fs::{self, OpenOptions};
use std::future::Future;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::model::ProviderId;

const MAX_BYTES: u64 = 256 * 1024;
const FILE_COUNT: usize = 2;
static LOG: OnceLock<Mutex<RotatingLog>> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DiagnosticOperation {
    Catalog,
    Search,
    Episodes,
    Resolve,
    DomainProbe,
    AudioProbe,
    Playback,
    Download,
    Sync,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DiagnosticFailure {
    Timeout,
    Connect,
    Http,
    Io,
    Data,
    State,
    Other,
}

/// Compact diagnostic events written to `diagnostics.jsonl`.
#[derive(Clone, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DiagnosticEvent {
    Lifecycle {
        phase: String,
    },
    Operation {
        operation: DiagnosticOperation,
        provider: Option<ProviderId>,
        ok: bool,
        cancelled: bool,
        elapsed_ms: u64,
        failure: Option<DiagnosticFailure>,
        detail: Option<String>,
    },
    Http {
        provider: Option<ProviderId>,
        attempt: u32,
        status: Option<u16>,
        failure: Option<DiagnosticFailure>,
        elapsed_ms: u64,
        retry: bool,
    },
    Media {
        operation: DiagnosticOperation,
        failure: DiagnosticFailure,
        status: Option<u16>,
    },
    Player {
        session: u64,
        state: String,
        code: Option<i32>,
        ms: Option<u64>,
    },
    Error {
        failure: DiagnosticFailure,
        detail: Option<String>,
    },
    Crash {
        file: String,
        line: u32,
    },
}

/// Initialize the rotating log once per process and install a redacted panic hook.
pub fn initialize(directory: &Path) -> io::Result<()> {
    let logger = RotatingLog::new(directory.to_path_buf(), MAX_BYTES)?;
    LOG.set(Mutex::new(logger)).map_err(|_| {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Diagnostics already initialized",
        )
    })?;
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let file = info
            .location()
            .and_then(|loc| Path::new(loc.file()).file_name())
            .and_then(|name| name.to_str())
            .unwrap_or("unknown");
        record(DiagnosticEvent::Crash {
            file: safe_basename(file),
            line: info.location().map_or(0, |loc| loc.line()),
        });
        previous(info);
    }));
    record(DiagnosticEvent::Lifecycle {
        phase: "session_started".into(),
    });
    Ok(())
}

fn safe_basename(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown");
    let clean: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(64)
        .collect();
    if clean.is_empty() {
        "unknown".into()
    } else {
        clean
    }
}

/// Write a single event to the active diagnostic log if initialized.
pub fn record(event: DiagnosticEvent) {
    let Some(log) = LOG.get() else {
        return;
    };
    let guard = if matches!(event, DiagnosticEvent::Crash { .. }) {
        log.try_lock().ok()
    } else {
        log.lock().ok()
    };
    if let Some(mut log) = guard {
        let _ = log.append(&event);
    }
}

/// Read the chronological JSONL snapshot from the active logger.
pub fn snapshot() -> io::Result<String> {
    let log = LOG
        .get()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Diagnostics unavailable"))?;
    log.lock()
        .map_err(|_| io::Error::other("Diagnostics unavailable"))?
        .snapshot()
}

/// Read-only snapshot export for CLI commands without acquiring the library lock.
pub fn read_snapshot(directory: &Path) -> io::Result<String> {
    RotatingLog {
        directory: directory.to_path_buf(),
        max_bytes: MAX_BYTES,
    }
    .snapshot()
}

/// Classify an error into a safe technical category.
#[must_use]
pub fn failure(error: &anyhow::Error) -> DiagnosticFailure {
    for cause in error.chain() {
        if let Some(e) = cause.downcast_ref::<crate::media_error::MediaError>() {
            return e.kind;
        }
        if let Some(e) = cause.downcast_ref::<reqwest::Error>() {
            return if e.is_timeout() {
                DiagnosticFailure::Timeout
            } else if e.is_connect() {
                DiagnosticFailure::Connect
            } else if e.is_status() {
                DiagnosticFailure::Http
            } else if e.is_decode() {
                DiagnosticFailure::Data
            } else {
                DiagnosticFailure::Io
            };
        }
        if let Some(e) = cause.downcast_ref::<io::Error>() {
            return if e.kind() == io::ErrorKind::TimedOut {
                DiagnosticFailure::Timeout
            } else {
                DiagnosticFailure::Io
            };
        }
        if cause.is::<serde_json::Error>() {
            return DiagnosticFailure::Data;
        }
    }
    DiagnosticFailure::Other
}

/// Extract a non-sensitive structural detail string from typed error causes
/// (HTTP status, JSON line/category, `io::ErrorKind`) without ever copying
/// free-form error text or URLs.
#[must_use]
pub fn safe_detail(error: &anyhow::Error) -> Option<String> {
    for cause in error.chain() {
        if let Some(e) = cause.downcast_ref::<crate::media_error::MediaError>() {
            return Some(match e.status {
                Some(code) => format!("media http {code}"),
                None => format!("media {:?}", e.kind),
            });
        }
        if let Some(e) = cause.downcast_ref::<reqwest::Error>() {
            if let Some(status) = e.status() {
                return Some(format!("http {}", status.as_u16()));
            }
            return Some(
                if e.is_timeout() {
                    "reqwest timeout"
                } else if e.is_connect() {
                    "reqwest connect"
                } else if e.is_decode() {
                    "reqwest decode"
                } else {
                    "reqwest io"
                }
                .into(),
            );
        }
        if let Some(e) = cause.downcast_ref::<serde_json::Error>() {
            return Some(format!(
                "json {:?} line {} col {}",
                e.classify(),
                e.line(),
                e.column()
            ));
        }
        if let Some(e) = cause.downcast_ref::<io::Error>() {
            return Some(format!("io {:?}", e.kind()));
        }
    }
    None
}

/// RAII span that records one `Operation` event on completion or cancellation.
pub struct Operation {
    operation: DiagnosticOperation,
    provider: Option<ProviderId>,
    start: Instant,
    finished: bool,
}

impl Operation {
    #[must_use]
    pub fn new(operation: DiagnosticOperation, provider: Option<ProviderId>) -> Self {
        Self {
            operation,
            provider,
            start: Instant::now(),
            finished: false,
        }
    }

    pub fn finish<T>(&mut self, result: &anyhow::Result<T>) {
        self.finished = true;
        let err = result.as_ref().err();
        record(DiagnosticEvent::Operation {
            operation: self.operation,
            provider: self.provider,
            ok: result.is_ok(),
            cancelled: false,
            elapsed_ms: self.start.elapsed().as_millis() as u64,
            failure: err.map(failure),
            detail: err.and_then(safe_detail),
        });
    }
}

impl Drop for Operation {
    fn drop(&mut self) {
        if !self.finished {
            record(DiagnosticEvent::Operation {
                operation: self.operation,
                provider: self.provider,
                ok: false,
                cancelled: true,
                elapsed_ms: self.start.elapsed().as_millis() as u64,
                failure: None,
                detail: None,
            });
        }
    }
}

/// Run `future` inside a timed [`Operation`] span.
pub async fn observe<T>(
    operation: DiagnosticOperation,
    provider: Option<ProviderId>,
    future: impl Future<Output = anyhow::Result<T>>,
) -> anyhow::Result<T> {
    let mut span = Operation::new(operation, provider);
    let result = future.await;
    span.finish(&result);
    result
}

struct RotatingLog {
    directory: PathBuf,
    max_bytes: u64,
}

impl RotatingLog {
    fn new(directory: PathBuf, max_bytes: u64) -> io::Result<Self> {
        fs::create_dir_all(&directory)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))?;
        }
        let log = Self {
            directory,
            max_bytes,
        };
        log.open()?.flush()?;
        Ok(log)
    }

    fn path(&self, index: usize) -> PathBuf {
        self.directory.join(if index == 0 {
            "diagnostics.jsonl".into()
        } else {
            format!("diagnostics.{index}.jsonl")
        })
    }

    fn open(&self) -> io::Result<fs::File> {
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(self.path(0))
    }

    fn append(&mut self, event: &DiagnosticEvent) -> io::Result<()> {
        #[derive(Serialize)]
        struct Entry<'a> {
            schema: u32,
            timestamp_ms: u64,
            version: &'static str,
            os: &'static str,
            #[serde(flatten)]
            event: &'a DiagnosticEvent,
        }
        let mut line = serde_json::to_vec(&Entry {
            schema: 2,
            timestamp_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            version: env!("CARGO_PKG_VERSION"),
            os: std::env::consts::OS,
            event,
        })?;
        line.push(b'\n');
        if line.len() as u64 > self.max_bytes {
            return Err(io::Error::other("Diagnostic entry too large"));
        }
        let size = match fs::metadata(self.path(0)) {
            Ok(metadata) => metadata.len(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
            Err(error) => return Err(error),
        };
        if size + line.len() as u64 > self.max_bytes {
            for index in (1..FILE_COUNT).rev() {
                let destination = self.path(index);
                let _ = fs::remove_file(&destination);
                let _ = fs::rename(self.path(index - 1), destination);
            }
        }
        self.open()?.write_all(&line)
    }

    fn snapshot(&self) -> io::Result<String> {
        let mut bytes = Vec::new();
        for index in (0..FILE_COUNT).rev() {
            match fs::File::open(self.path(index)) {
                Ok(file) => {
                    file.take(self.max_bytes).read_to_end(&mut bytes)?;
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        String::from_utf8(bytes).map_err(|_| io::Error::other("Invalid diagnostics"))
    }
}

#[cfg(feature = "uniffi")]
#[uniffi::export]
pub fn diagnostics_initialize(directory: String) -> crate::api::ApiResult<()> {
    initialize(Path::new(&directory)).map_err(|_| anyhow::anyhow!("Diagnostics unavailable").into())
}

#[cfg(feature = "uniffi")]
#[uniffi::export]
pub fn diagnostics_record(event: DiagnosticEvent) {
    record(event);
}

#[cfg(feature = "uniffi")]
#[uniffi::export]
pub fn diagnostics_snapshot() -> crate::api::ApiResult<String> {
    snapshot().map_err(|_| anyhow::anyhow!("Diagnostics unavailable").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_is_bounded_chronological_and_survives_reopen() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let mut log = RotatingLog::new(temp.path().to_path_buf(), 500)?;
        for session in 0..80 {
            log.append(&DiagnosticEvent::Player {
                session,
                state: "opened".into(),
                code: None,
                ms: None,
            })?;
        }
        let snapshot = log.snapshot()?;
        let entries: Vec<serde_json::Value> = snapshot
            .lines()
            .map(serde_json::from_str)
            .collect::<Result<_, _>>()?;
        assert_eq!(entries.last().and_then(|v| v["session"].as_u64()), Some(79));
        assert!(
            entries
                .windows(2)
                .all(|pair| pair[0]["session"].as_u64() < pair[1]["session"].as_u64())
        );
        assert_eq!(fs::read_dir(temp.path())?.count(), FILE_COUNT);
        for file in fs::read_dir(temp.path())? {
            assert!(file?.metadata()?.len() <= 500);
        }
        let reopened = RotatingLog::new(temp.path().to_path_buf(), 500)?;
        assert_eq!(snapshot, reopened.snapshot()?);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(temp.path())?.permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(log.path(0))?.permissions().mode() & 0o777,
                0o600
            );
        }
        Ok(())
    }

    #[test]
    fn safe_detail_captures_structural_causes_without_leaking_secrets() -> anyhow::Result<()> {
        let secret = "https://secret.example/film?token=123 /Users/person library title";
        let plain_error = anyhow::anyhow!(secret);
        assert_eq!(safe_detail(&plain_error), None);

        let json_err: anyhow::Error = serde_json::from_str::<serde_json::Value>("{broken")
            .expect_err("invalid json")
            .into();
        let detail = safe_detail(&json_err).expect("json detail");
        assert!(detail.contains("json") && detail.contains("line 1"));
        assert!(!detail.contains("broken"));

        let io_err: anyhow::Error = io::Error::new(io::ErrorKind::ConnectionRefused, secret).into();
        let detail = safe_detail(&io_err).expect("io detail");
        assert!(detail.contains("ConnectionRefused"));
        assert!(!detail.contains("secret.example"));

        let temp = tempfile::tempdir()?;
        let mut log = RotatingLog::new(temp.path().to_path_buf(), MAX_BYTES)?;
        log.append(&DiagnosticEvent::Error {
            failure: failure(&plain_error),
            detail: safe_detail(&plain_error),
        })?;
        let snapshot = log.snapshot()?;
        assert!(!snapshot.contains("secret.example"));
        assert!(!snapshot.contains("/Users/"));
        assert!(!snapshot.contains("library title"));
        Ok(())
    }

    #[test]
    fn unavailable_storage_is_nonfatal_and_ignores_unrelated_files() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let blocked = temp.path().join("file");
        fs::write(&blocked, b"not a directory")?;
        assert!(RotatingLog::new(blocked, MAX_BYTES).is_err());

        let mut log = RotatingLog::new(temp.path().join("logs"), MAX_BYTES)?;
        fs::write(log.directory.join("credentials.json"), b"secret")?;
        log.append(&DiagnosticEvent::Lifecycle {
            phase: "session_started".into(),
        })?;
        assert!(!log.snapshot()?.contains("secret"));
        Ok(())
    }
}
