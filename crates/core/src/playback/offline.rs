//! Download destinations and the offline library scanner.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

use crate::model::{Anime, Episode};
use crate::store::Config;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OfflineEpisode {
    pub anime: Anime,
    pub episode: Episode,
    pub path: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct DownloadManifest {
    anime: Anime,
    episode: Episode,
    file: String,
}

/// Filesystem-safe fragment for titles, ids and episode numbers.
pub fn safe_name(value: &str) -> String {
    let value: String = value
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " .-_".contains(c) {
                c
            } else {
                '_'
            }
        })
        .take(100)
        .collect();
    let value = value.trim_matches([' ', '.']);
    if value.is_empty() {
        "anime".into()
    } else {
        value.into()
    }
}

/// Directory every episode of a title is downloaded into, under the configured
/// download directory.
pub fn download_directory(config: &Config, anime: &Anime) -> PathBuf {
    config.download_dir.join(format!(
        "{} [{}-{}]",
        safe_name(&anime.title),
        anime.provider.short(),
        safe_name(&anime.id)
    ))
}

/// Final file an episode download is saved to.
pub fn destination(config: &Config, anime: &Anime, episode: &Episode) -> PathBuf {
    // AnimeUnity lists one entry per audio language; keep the files apart.
    let language = if episode.title.is_empty() {
        String::new()
    } else {
        format!(" - {}", safe_name(&episode.title))
    };
    download_directory(config, anime).join(format!(
        "Episode {}{language}.mkv",
        safe_name(&episode.number)
    ))
}

/// Every downloaded episode under `root`, ordered by title then episode number.
pub fn scan_offline(root: &Path) -> Result<Vec<OfflineEpisode>> {
    let mut result = Vec::new();
    let dirs = match std::fs::read_dir(root) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(result),
        Err(e) => return Err(e.into()),
    };
    for dir in dirs {
        let dir = dir?;
        if !dir.file_type()?.is_dir() {
            continue;
        }
        for file in std::fs::read_dir(dir.path())? {
            let file = file?;
            if file.path().extension().is_none_or(|e| e != "json") {
                continue;
            }
            let bytes = std::fs::read(file.path())?;
            let manifest: DownloadManifest = serde_json::from_slice(&bytes)
                .with_context(|| format!("Invalid download manifest {}", file.path().display()))?;
            // Treat manifests as untrusted: never resolve paths outside their own directory.
            let relative = Path::new(&manifest.file);
            if relative.components().count() != 1
                || !matches!(relative.components().next(), Some(Component::Normal(_)))
            {
                bail!("Unsafe path in download manifest {}", file.path().display());
            }
            let path = dir.path().join(relative);
            if path.is_file() {
                result.push(OfflineEpisode {
                    anime: manifest.anime,
                    episode: manifest.episode,
                    path,
                });
            }
        }
    }
    result.sort_by(|a, b| {
        a.anime.title.cmp(&b.anime.title).then_with(|| {
            a.episode
                .number
                .parse::<f64>()
                .unwrap_or(0.0)
                .total_cmp(&b.episode.number.parse::<f64>().unwrap_or(0.0))
        })
    });
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_cannot_escape_directory() {
        assert_eq!(safe_name("../../evil/name\n"), "_.._evil_name_");
        assert_eq!(safe_name("..."), "anime");
        assert!(!safe_name("a/b\\c").contains('/'));
    }

    #[test]
    fn download_destination_lives_under_the_configured_directory() {
        let config = Config::default();
        let anime = serde_json::from_value(serde_json::json!({
            "provider": "animeworld", "id": "op", "title": "One Piece",
        }))
        .expect("anime");
        let episode = Episode {
            id: "9".into(),
            number: "12.5".into(),
            title: String::new(),
        };
        let target = destination(&config, &anime, &episode);
        assert_eq!(
            target,
            config
                .download_dir
                .join("One Piece [AW-op]")
                .join("Episode 12.5.mkv")
        );
    }

    #[test]
    fn missing_offline_folder_is_empty() -> Result<()> {
        let dir = tempfile::tempdir()?;
        assert!(scan_offline(&dir.path().join("missing"))?.is_empty());
        Ok(())
    }
}
