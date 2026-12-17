//! HLS master playlists with many renditions. StreamingCommunity masters list
//! every audio and subtitle rendition (up to 15 subtitles): VLC probes each
//! one before it starts playing, which took ~10 s on such masters, while the
//! same master without the optional subtitles starts in ~5 s. VLC therefore
//! gets a local copy of the master that keeps the video variants, every audio
//! rendition and the subtitles the source marks as default/autoselect.

use std::time::Duration;

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    task::JoinHandle,
};

use crate::provider::{Stream, http::Http};

/// Drop the optional subtitle renditions of an HLS master playlist. `None`
/// when the playlist has none to drop (it is then played as it is).
#[must_use]
pub fn trim_master(raw: &str) -> Option<String> {
    if !raw.starts_with("#EXTM3U") || !raw.contains("#EXT-X-STREAM-INF") {
        return None;
    }
    let mut dropped_groups: Vec<&str> = Vec::new();
    let mut kept = Vec::new();
    for line in raw.lines() {
        if let Some(group) = optional_subtitle_group(line) {
            dropped_groups.push(group);
            continue;
        }
        kept.push(line);
    }
    if dropped_groups.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(raw.len());
    for line in kept {
        let mut line = line.to_owned();
        if line.starts_with("#EXT-X-STREAM-INF") {
            for group in &dropped_groups {
                line = line.replace(&format!(",SUBTITLES=\"{group}\""), "");
            }
        }
        out.push_str(&line);
        out.push('\n');
    }
    Some(out)
}

/// The group id of a `#EXT-X-MEDIA:TYPE=SUBTITLES` line that is neither the
/// default nor flagged for autoselection.
fn optional_subtitle_group(line: &str) -> Option<&str> {
    if !line.starts_with("#EXT-X-MEDIA:TYPE=SUBTITLES")
        || line.contains("DEFAULT=YES")
        || line.contains("AUTOSELECT=YES")
    {
        return None;
    }
    let start = line.find("GROUP-ID=\"")? + "GROUP-ID=\"".len();
    let rest = &line[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// A trimmed master served from a loopback HTTP server, so the player still
/// treats the stream as network playback (mpv only buffers network input).
/// The server stops when this value is dropped.
pub struct LocalMaster {
    pub url: String,
    task: JoinHandle<()>,
}

impl Drop for LocalMaster {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Fetch the master behind `stream` and serve a trimmed copy from loopback.
/// `Ok(None)` keeps the original URL: the playlist is not a master with
/// optional subtitles, or it could not be fetched in time.
pub async fn vlc_master(stream: &Stream) -> Result<Option<LocalMaster>> {
    let http = Http::with_timeouts(Duration::from_secs(8), Duration::from_secs(4))?;
    let raw = http
        .client
        .get(stream.url.clone())
        .header("referer", &stream.referer)
        .send()
        .await
        .context("Cannot read the HLS master playlist")?
        .error_for_status()
        .context("The HLS master playlist is unavailable")?
        .text()
        .await?;
    let Some(trimmed) = trim_master(&raw) else {
        return Ok(None);
    };
    Ok(Some(serve(trimmed).await?))
}

async fn serve(body: String) -> Result<LocalMaster> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    // Unguessable path: the playlist carries signed segment URLs.
    let token: String = Sha256::default()
        .chain_update(&body)
        .chain_update(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or_default()
                .to_le_bytes(),
        )
        .finalize()
        .iter()
        .take(12)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let path = format!("/{token}.m3u8");
    let url = format!("http://127.0.0.1:{port}{path}");
    let task = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let body = body.clone();
            let path = path.clone();
            tokio::spawn(async move {
                let mut request = [0u8; 2048];
                let _ =
                    tokio::time::timeout(Duration::from_secs(5), socket.read(&mut request)).await;
                let requested = request
                    .split(|b| *b == b' ' || *b == b'\r' || *b == b'\n')
                    .nth(1)
                    .map(|bytes| String::from_utf8_lossy(bytes).into_owned());
                let (status, content) = if requested.as_deref() == Some(path.as_str()) {
                    ("200 OK", Some(body))
                } else {
                    ("404 Not Found", None)
                };
                let mut response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/vnd.apple.mpegurl\r\nConnection: close\r\n"
                );
                if let Some(content) = content {
                    response.push_str(&format!(
                        "Content-Length: {}\r\n\r\n{content}",
                        content.len()
                    ));
                } else {
                    response.push_str("\r\n");
                }
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    Ok(LocalMaster { url, task })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MASTER: &str = "#EXTM3U\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Italian\",DEFAULT=YES,LANGUAGE=\"ita\",URI=\"https://cdn/a/ita.m3u8\"\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"English\",LANGUAGE=\"eng\",URI=\"https://cdn/a/eng.m3u8\"\n\
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"English [CC]\",LANGUAGE=\"eng\",URI=\"https://cdn/s/eng.m3u8\"\n\
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"Italian [Forced]\",DEFAULT=YES,AUTOSELECT=YES,LANGUAGE=\"ita-forced\",URI=\"https://cdn/s/ita.m3u8\"\n\
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"Japanese\",LANGUAGE=\"jpn\",URI=\"https://cdn/s/jpn.m3u8\"\n\
#EXT-X-STREAM-INF:BANDWIDTH=1800000,RESOLUTION=1280x720,AUDIO=\"audio\",SUBTITLES=\"subs\"\n\
https://cdn/v/720.m3u8\n";

    #[test]
    fn optional_subtitles_are_dropped_while_defaults_and_audio_stay() {
        let trimmed = trim_master(MASTER).expect("something to drop");
        assert!(trimmed.contains("TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"English\""));
        assert!(
            trimmed.contains("Italian [Forced]"),
            "default subtitles stay"
        );
        assert!(!trimmed.contains("English [CC]"));
        assert!(!trimmed.contains("Japanese\""));
        assert!(
            trimmed.contains(
                "#EXT-X-STREAM-INF:BANDWIDTH=1800000,RESOLUTION=1280x720,AUDIO=\"audio\"\n"
            ),
            "the dropped group is removed from the variants: {trimmed}"
        );
        assert!(trimmed.ends_with("https://cdn/v/720.m3u8\n"));
        assert_eq!(trimmed.lines().count(), MASTER.lines().count() - 2);
    }

    #[test]
    fn masters_without_optional_subtitles_and_media_playlists_are_left_alone() {
        assert_eq!(
            trim_master("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nhttps://x/v.m3u8\n"),
            None
        );
        let audio_only = MASTER
            .lines()
            .filter(|l| !l.starts_with("#EXT-X-MEDIA:TYPE=SUBTITLES"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(trim_master(&audio_only), None);
        assert_eq!(
            trim_master("#EXTM3U\n#EXT-X-TARGETDURATION:8\n#EXTINF:8,\nseg.ts\n"),
            None
        );
        assert_eq!(trim_master("not a playlist"), None);
    }

    #[tokio::test]
    async fn loopback_server_serves_the_master_and_hides_it_behind_a_token() -> Result<()> {
        let master = serve("#EXTM3U\nhello\n".into()).await?;
        let url = master.url.clone();
        assert!(url.starts_with("http://127.0.0.1:"), "{url}");
        let client = reqwest::Client::builder().no_proxy().build()?;
        let playlist = client
            .get(&url)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        assert_eq!(playlist, "#EXTM3U\nhello\n");
        let other = client
            .get(url.replace(&url[url.rfind('/').unwrap_or_default()..], "/other.m3u8"))
            .send()
            .await?;
        assert_eq!(other.status(), 404);
        drop(master);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            client.get(&url).send().await.is_err(),
            "the server stops with the playback"
        );
        Ok(())
    }
}
