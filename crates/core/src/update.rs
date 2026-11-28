//! New-version check against the project's GitHub releases.
//!
//! The release workflow keeps the Cargo, TUI and Android versions in sync, so
//! the compile-time `CARGO_PKG_VERSION` is the installed version on every
//! platform. The check is a single unauthenticated GitHub API call: callers run
//! it once at startup, in the background, and stay quiet on any error (no
//! network, API rate limit, no releases yet) — a failed check must never be
//! more noticeable than the app itself.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

/// Version of this build.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// Human-facing release page.
pub const RELEASES_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Release {
    /// Release version without the `v` prefix of its tag.
    pub version: String,
    /// Page to download it from.
    pub url: String,
    /// Release title, when the maintainer wrote one.
    pub notes: Option<String>,
}

/// GitHub API endpoint of the latest release, derived from the repository URL.
pub fn api_url() -> String {
    let repo = env!("CARGO_PKG_REPOSITORY")
        .trim_start_matches("https://github.com/")
        .trim_end_matches('/');
    format!("https://api.github.com/repos/{repo}/releases/latest")
}

/// `major.minor.patch` of a version tag: a leading `v`, a prerelease or build
/// suffix (`-beta.1`, `+build`) are tolerated and ignored. GitHub's "latest"
/// endpoint never returns prereleases or drafts, so the core version is what
/// matters; anything unparsable is not a version at all.
pub fn parse_version(raw: &str) -> Option<(u64, u64, u64)> {
    let core = raw
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let major = parts.next()??;
    let minor = parts.next().unwrap_or(Some(0))?;
    let patch = parts.next().unwrap_or(Some(0))?;
    parts.next().is_none().then_some((major, minor, patch))
}

/// True when `latest` is strictly newer than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

/// The release described by a GitHub API payload, when it is newer than
/// `current` (this build by default).
pub fn newer_release(raw: &str, current: &str) -> Result<Option<Release>> {
    let value: Value = serde_json::from_str(raw).context("GitHub returned invalid release data")?;
    let tag = value["tag_name"]
        .as_str()
        .context("GitHub release has no tag name")?;
    let url = value["html_url"].as_str().unwrap_or(RELEASES_URL);
    let release = Release {
        version: tag.trim_start_matches('v').to_owned(),
        url: url.to_owned(),
        notes: value["name"]
            .as_str()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned),
    };
    Ok(is_newer(tag, current).then_some(release))
}

/// Fetch the latest release from `api` and keep it only when newer than this
/// build. The plain User-Agent is mandatory for the GitHub API.
pub async fn check_at(api: &str) -> Result<Option<Release>> {
    check_against(api, CURRENT).await
}

/// [`check_at`] against an explicit installed version.
async fn check_against(api: &str, current: &str) -> Result<Option<Release>> {
    let client = reqwest::Client::builder()
        .user_agent(crate::provider::http::USER_AGENT)
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(5))
        .build()?;
    let response = client
        .get(api)
        .header("accept", "application/vnd.github+json")
        .send()
        .await
        .context("Update check failed; check your connection")?;
    let status = response.status();
    if !status.is_success() {
        bail!("Update check failed: HTTP {}", status.as_u16());
    }
    newer_release(&response.text().await?, current)
}

/// Check the project's latest GitHub release against this build.
pub async fn check() -> Result<Option<Release>> {
    check_at(&api_url()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    const RELEASE: &str = r#"{
        "tag_name": "v0.6.0",
        "name": "Faster catalogues",
        "prerelease": false,
        "html_url": "https://github.com/k33wee/anime-levisione/releases/tag/v0.6.0"
    }"#;

    #[test]
    fn versions_compare_numerically_and_ignore_suffixes() {
        assert_eq!(parse_version("v0.6.0"), Some((0, 6, 0)));
        assert_eq!(parse_version(" 1.2 "), Some((1, 2, 0)));
        assert_eq!(parse_version("0.6.0-beta.1+build"), Some((0, 6, 0)));
        assert_eq!(parse_version("nonsense"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        assert!(is_newer("v0.6.0", "0.5.0"));
        assert!(is_newer("v0.5.1", "0.5.0"));
        assert!(is_newer("v1.0.0", "0.99.99"));
        assert!(!is_newer("v0.5.0", "0.5.0"), "same version is not newer");
        assert!(!is_newer("v0.4.9", "0.5.0"), "older is not newer");
        assert!(!is_newer("latest", "0.5.0"), "garbage is never newer");
        assert!(parse_version(CURRENT).is_some(), "crate version parses");
    }

    #[test]
    fn release_payload_is_parsed_and_filtered_by_version() -> Result<()> {
        let release = newer_release(RELEASE, "0.5.0")?.expect("newer");
        assert_eq!(release.version, "0.6.0");
        assert_eq!(release.notes.as_deref(), Some("Faster catalogues"));
        assert!(release.url.ends_with("/tag/v0.6.0"));
        assert!(newer_release(RELEASE, "0.6.0")?.is_none());
        assert!(newer_release(RELEASE, "1.0.0")?.is_none());
        let unnamed = r#"{"tag_name":"v9.0.0"}"#;
        let release = newer_release(unnamed, CURRENT)?.expect("newer");
        assert_eq!(release.notes, None);
        assert_eq!(release.url, RELEASES_URL);
        assert!(newer_release("{}", CURRENT).is_err());
        assert!(newer_release("not json", CURRENT).is_err());
        Ok(())
    }

    #[tokio::test]
    async fn check_hits_the_api_and_only_reports_newer_releases() -> Result<()> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut buf = [0u8; 4096];
                let mut got = Vec::new();
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => got.extend_from_slice(&buf[..n]),
                    }
                }
                let path = String::from_utf8_lossy(&got);
                let (status, body) = match path.lines().next() {
                    Some(line) if line.contains("/newer") => ("200 OK", RELEASE),
                    Some(line) if line.contains("/same") => (
                        "200 OK",
                        r#"{"tag_name":"v0.0.1","html_url":"https://x.example"}"#,
                    ),
                    Some(line) if line.contains("/limited") => ("403 Forbidden", "{}"),
                    _ => ("404 Not Found", "{}"),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body.as_bytes());
            }
        });
        // Pinned installed version: the fixture release must count as newer
        // whatever this build's own version becomes.
        let api = format!("http://{addr}");
        async fn check(api: &str, path: &str) -> Result<Option<Release>> {
            check_against(&format!("{api}{path}"), "0.5.0").await
        }
        assert!(check(&api, "/newer").await?.is_some());
        assert!(check(&api, "/same").await?.is_none());
        assert!(check(&api, "/limited").await.is_err());
        assert!(check(&api, "/missing").await.is_err());
        Ok(())
    }
}
