pub mod domains;
pub mod http;
pub mod parse;

use crate::{
    diagnostics::{self, DiagnosticOperation},
    model::{Anime, Episode, ProviderId, sort_episodes},
    store::Config,
};
use anyhow::{Context, Result, bail};
use domains::{Candidate, DomainCache, Resolution, root_of};
use http::{Http, web_url};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, RwLock},
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use url::Url;

static COOKIE_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r#"document\.cookie\s*=\s*["']([^=;"']+)=([^;"']+)"#).expect("constant regex")
});

/// The cookie AnimeWorld's own page script asks clients to echo back.
fn world_cookie(html: &str) -> Option<String> {
    COOKIE_RE
        .captures(html)
        .map(|c| format!("{}={}; Path=/", &c[1], &c[2]))
}

/// StreamingCommunity's iframe path always identifies the title. Series use
/// the episode's database id as a query parameter; putting it in the path can
/// silently select an unrelated movie whose title happens to have that id.
fn community_player_urls(base: &Url, anime: &Anime, episode: &Episode) -> Result<(Url, Url)> {
    let (title_id, slug) = anime
        .id
        .split_once('-')
        .context("Invalid StreamingCommunity title id")?;
    let numeric = |value: &str| !value.is_empty() && value.chars().all(|c| c.is_ascii_digit());
    if !numeric(title_id) || slug.is_empty() {
        bail!("Invalid StreamingCommunity title id");
    }
    if !numeric(&episode.id) {
        bail!("Invalid StreamingCommunity episode id");
    }
    let series = if anime.kind.trim().eq_ignore_ascii_case("tv") {
        true
    } else if anime.kind.trim().eq_ignore_ascii_case("movie") {
        false
    } else {
        bail!("Invalid StreamingCommunity title type");
    };
    if !series && episode.id != title_id {
        bail!("StreamingCommunity movie id does not match its title");
    }
    let mut watch = base.join(&format!("it/watch/{title_id}"))?;
    let mut iframe = base.join(&format!("it/iframe/{title_id}"))?;
    if series {
        watch
            .query_pairs_mut()
            .append_pair("episode_id", &episode.id);
        iframe
            .query_pairs_mut()
            .append_pair("episode_id", &episode.id)
            .append_pair("next_episode", "1");
    }
    Ok((watch, iframe))
}

#[derive(Debug, Clone)]
pub struct Stream {
    pub url: Url,
    pub referer: String,
}
/// VixCloud (StreamingCommunity) and some AnimeUnity servers use extensionless
/// `/playlist/` URLs; URI-only inference would treat them as progressive files.
#[must_use]
pub fn is_hls_path(path: &str) -> bool {
    path.ends_with(".m3u8") || path.contains("/playlist/")
}
/// Whether a URL points at an HLS playlist rather than a progressive file.
#[must_use]
pub fn is_hls_url(url: &Url) -> bool {
    is_hls_path(&url.path().to_ascii_lowercase())
}
impl Stream {
    /// The headers a player or downloader must send for this stream to answer.
    #[must_use]
    pub fn headers(&self) -> Vec<(String, String)> {
        vec![
            ("Referer".into(), self.referer.clone()),
            ("User-Agent".into(), http::USER_AGENT.into()),
        ]
    }
}

/// What a playback request points at: a resolved remote stream or a file
/// already on disk. Shared by the TUI player code and the audio prober.
#[derive(Debug, Clone)]
pub enum Media {
    Remote(Stream),
    Local(std::path::PathBuf),
}
impl Media {
    pub fn source(&self) -> String {
        match self {
            Self::Remote(s) => s.url.to_string(),
            Self::Local(p) => p.to_string_lossy().into_owned(),
        }
    }
}
pub struct Provider {
    pub id: ProviderId,
    pub base: Url,
    http: Http,
    token: Mutex<Option<String>>,
}
impl Provider {
    fn new(id: ProviderId, base: &str) -> Result<Self> {
        Self::build(id, web_url(base)?, Http::new()?)
    }
    /// Candidate-domain probe constructor: a provider on a fail-fast client,
    /// because probes run in parallel at startup and must not stall it.
    fn for_probe(id: ProviderId, base: &Url) -> Result<Self> {
        Self::build(
            id,
            base.clone(),
            Http::with_timeouts(Duration::from_secs(8), Duration::from_secs(4))?,
        )
    }
    fn build(id: ProviderId, mut base: Url, http: Http) -> Result<Self> {
        if !base.path().ends_with('/') {
            base.set_path(&format!("{}/", base.path()));
        }
        Ok(Self {
            id,
            base,
            http: http.with_provider(id),
            token: Mutex::new(None),
        })
    }
    /// Promote a probe provider to normal traffic timeouts, keeping the
    /// session (cookies and CSRF token) it already bootstrapped.
    fn promote(self) -> Result<Self> {
        Ok(Self {
            http: Http::sharing(self.http.jar.clone())?.with_provider(self.id),
            ..self
        })
    }
    fn endpoint(&self, path: &str) -> Result<Url> {
        Ok(self.base.join(path)?)
    }
    /// An AnimeUnity title page (`anime/{id}-{slug}`) on the live domain,
    /// optionally for one video; the slug is cosmetic, so a stored URL from
    /// another domain still resolves here.
    fn unity_page(&self, anime: &Anime, video: &str) -> Result<Url> {
        if !anime.id.chars().all(|c| c.is_ascii_digit())
            || !video.chars().all(|c| c.is_ascii_digit())
        {
            bail!("Invalid AnimeUnity id");
        }
        let slug = web_url(&anime.page_url)
            .ok()
            .and_then(|u| {
                u.path_segments()
                    .and_then(|mut p| p.nth(1))
                    .map(str::to_owned)
            })
            .filter(|s| s.contains('-'))
            .and_then(|s| s.split_once('-').map(|(_, slug)| slug.to_owned()))
            .unwrap_or_default();
        let mut path = format!("anime/{}-{slug}", anime.id);
        if !video.is_empty() {
            path.push('/');
            path.push_str(video);
            path.push('/');
        }
        self.endpoint(&path)
    }
    /// GET a JSON endpoint of an Inertia provider.
    async fn json(&self, url: Url, query: &[(&str, &str)]) -> Result<String> {
        self.http
            .text(
                self.http
                    .client
                    .get(url)
                    .query(query)
                    .header("accept", "application/json")
                    .header("referer", self.base.as_str()),
            )
            .await
    }
    /// Fetch a page through the provider's session bootstrap, with the normal
    /// retry policy for transient failures.
    async fn page(&self, url: Url) -> Result<String> {
        let mut html = self.http.text(self.http.client.get(url.clone())).await?;
        if self.id == ProviderId::AnimeWorld
            && let Some(cookie) = world_cookie(&html)
        {
            self.http.jar.add_cookie_str(&cookie, &self.base);
            html = self.http.text(self.http.client.get(url)).await?;
        }
        Ok(html)
    }
    /// Single-shot page fetch that also reports the final URL after redirects,
    /// so domain probes notice provider rotations without retry stacking.
    async fn page_at(&self, url: Url) -> Result<(Url, String)> {
        let (final_url, html) = self.http.text_at(self.http.client.get(url)).await?;
        if self.id == ProviderId::AnimeWorld
            && let Some(cookie) = world_cookie(&html)
        {
            self.http.jar.add_cookie_str(&cookie, &final_url);
            return self.http.text_at(self.http.client.get(final_url)).await;
        }
        Ok((final_url, html))
    }
    /// Confirm a homepage actually belongs to this provider and bootstrap what
    /// its requests need: a CSRF token for AnimeWorld. AnimeUnity and
    /// StreamingCommunity are Inertia apps whose read APIs need no session.
    fn validate_home(&self, html: &str) -> Result<Option<String>> {
        match self.id {
            ProviderId::AnimeWorld => parse::csrf(html).map(Some),
            ProviderId::AnimeUnity => parse::unity_home(html).map(|()| None),
            ProviderId::StreamingCommunity => parse::community_home(html).map(|()| None),
        }
    }
    async fn session(&self, refresh: bool) -> Result<String> {
        if self.id != ProviderId::AnimeWorld {
            bail!("{} needs no session token", self.id);
        }
        let mut token = self.token.lock().await;
        if refresh {
            *token = None;
        }
        if token.is_none() {
            let html = self.page(self.base.clone()).await?;
            *token = Some(parse::csrf(&html)?);
        }
        token.clone().context("Provider session not initialized")
    }
    pub async fn search(&self, query: &str) -> Result<Vec<Anime>> {
        diagnostics::observe(
            DiagnosticOperation::Search,
            Some(self.id),
            self.search_inner(query),
        )
        .await
    }
    async fn search_inner(&self, query: &str) -> Result<Vec<Anime>> {
        if self.id == ProviderId::StreamingCommunity {
            let raw = self
                .http
                .text(
                    self.http
                        .client
                        .get(self.endpoint("it/search")?)
                        .query(&[("q", query)])
                        .header("referer", self.base.as_str()),
                )
                .await?;
            return parse::community_search(&raw, &self.base);
        }
        if self.id == ProviderId::AnimeUnity {
            let raw = self
                .json(self.endpoint("api/search")?, &[("q", query)])
                .await?;
            return parse::unity_search(&raw, &self.base);
        }
        let mut token = self.session(false).await?;
        for attempt in 0..2 {
            let req = self
                .http
                .client
                .post(self.endpoint("api/search/v2")?)
                .query(&[("keyword", query)])
                .header("csrf-token", &token)
                .header("referer", self.base.as_str())
                .header("x-requested-with", "XMLHttpRequest");
            let result = self.http.text(req).await;
            match result {
                Err(e) if attempt == 0 && e.to_string().contains("HTTP 419") => {
                    token = self.session(true).await?;
                }
                Err(e) => return Err(e),
                Ok(raw) => return parse::world_search(&raw, &self.base),
            }
        }
        bail!("Provider session expired after refresh")
    }
    pub async fn latest(&self) -> Result<Vec<Anime>> {
        diagnostics::observe(
            DiagnosticOperation::Catalog,
            Some(self.id),
            self.latest_inner(),
        )
        .await
    }
    async fn latest_inner(&self) -> Result<Vec<Anime>> {
        let raw = self.page(self.base.clone()).await?;
        match self.id {
            ProviderId::AnimeWorld => parse::world_latest(&raw, &self.base),
            ProviderId::AnimeUnity => {
                let raw = self
                    .json(self.endpoint("api/home/latest-episodes")?, &[])
                    .await?;
                parse::unity_latest(&raw, &self.base)
            }
            ProviderId::StreamingCommunity => parse::community_latest(&raw, &self.base),
        }
    }
    pub async fn episodes(&self, anime: Anime) -> Result<(Anime, Vec<Episode>)> {
        diagnostics::observe(
            DiagnosticOperation::Episodes,
            Some(self.id),
            self.episodes_inner(anime),
        )
        .await
    }
    async fn episodes_inner(&self, mut anime: Anime) -> Result<(Anime, Vec<Episode>)> {
        match self.id {
            ProviderId::AnimeWorld => {
                let html = self
                    .page(self.endpoint(&format!("play/{}", anime.id))?)
                    .await?;
                let eps = parse::world_detail(&html, &mut anime)?;
                Ok((anime, eps))
            }
            ProviderId::StreamingCommunity => {
                if !anime.id.contains('-') {
                    bail!("Invalid StreamingCommunity id");
                }
                let html = self
                    .page(self.endpoint(&format!("it/titles/{}", anime.id))?)
                    .await?;
                let seasons = parse::community_detail(&html, &mut anime)?;
                let mut eps = Vec::new();
                if seasons.is_empty() {
                    // Movies play straight from the title page.
                    eps.push(Episode {
                        id: anime.id.split('-').next().unwrap_or_default().to_string(),
                        number: "1".into(),
                        title: String::new(),
                    });
                } else {
                    let multi = seasons.len() > 1;
                    let mut index = 0u32;
                    for season in seasons {
                        if season > 1000 {
                            bail!("Provider returned an unreasonable season number");
                        }
                        let raw = self
                            .page(
                                self.endpoint(&format!("it/titles/{}/season-{season}", anime.id))?,
                            )
                            .await?;
                        for episode in parse::community_season(&raw)? {
                            index += 1;
                            eps.push(Episode {
                                id: episode.id,
                                number: index.to_string(),
                                title: if multi {
                                    format!("S{season}E{} · {}", episode.number, episode.title)
                                        .trim_end_matches('·')
                                        .trim_end()
                                        .to_string()
                                } else {
                                    episode.title
                                },
                            });
                        }
                    }
                }
                anime.episodes = (eps.len() as u32).max(anime.episodes);
                sort_episodes(&mut eps);
                Ok((anime, eps))
            }
            ProviderId::AnimeUnity => {
                if !anime.id.chars().all(|c| c.is_ascii_digit()) {
                    bail!("Invalid AnimeUnity id");
                }
                let html = self.page(self.unity_page(&anime, "")?).await?;
                let mut eps = Vec::new();
                // The title page carries details and the first episode page;
                // the episodes API pages through the rest, 120 at a time.
                let mut page = parse::unity_detail(&html, &mut anime)?;
                let mut start = 0u32;
                loop {
                    if start > 100_000 {
                        bail!("Provider returned an unreasonable episode count");
                    }
                    let batch = match page.take() {
                        Some(first) => parse::unity_episodes(&first)?,
                        None => {
                            let raw = self
                                .json(
                                    self.endpoint(&format!("api/anime/{}/episodes", anime.id))?,
                                    &[("start", &start.to_string())],
                                )
                                .await?;
                            parse::unity_episodes(&serde_json::from_str::<Value>(&raw)?)?
                        }
                    };
                    let count = batch.len();
                    eps.extend(batch);
                    start += 120;
                    if count < 120 || start >= anime.episodes {
                        break;
                    }
                }
                sort_episodes(&mut eps);
                Ok((anime, eps))
            }
        }
    }
    pub async fn resolve(&self, anime: &Anime, episode: &Episode) -> Result<Stream> {
        diagnostics::observe(
            DiagnosticOperation::Resolve,
            Some(self.id),
            self.resolve_inner(anime, episode),
        )
        .await
    }
    async fn resolve_inner(&self, anime: &Anime, episode: &Episode) -> Result<Stream> {
        if anime.provider != self.id {
            bail!("Title belongs to a different provider");
        }
        match self.id {
            ProviderId::AnimeWorld => {
                let token = self.session(false).await?;
                let raw = self
                    .http
                    .text(
                        self.http
                            .client
                            .get(self.endpoint("api/episode/info")?)
                            .query(&[("id", &episode.id), ("alt", &String::from("0"))])
                            .header("csrf-token", &token)
                            .header("x-requested-with", "XMLHttpRequest")
                            .header("referer", self.base.as_str()),
                    )
                    .await?;
                Ok(Stream {
                    url: parse::world_source(&raw)?,
                    referer: self.base.to_string(),
                })
            }
            ProviderId::StreamingCommunity => {
                let (watch, iframe) = community_player_urls(&self.base, anime, episode)?;
                let raw = self
                    .http
                    .text(
                        self.http
                            .client
                            .get(iframe)
                            .header("referer", watch.as_str()),
                    )
                    .await?;
                // The token embedded in this URL is single-use, so the embed
                // page is fetched exactly once, here.
                let embed = parse::community_embed(&raw)?;
                let html = self
                    .http
                    .text(
                        self.http
                            .client
                            .get(embed.clone())
                            .header("referer", watch.as_str()),
                    )
                    .await?;
                Ok(Stream {
                    url: parse::vixcloud_playlist(&html)?,
                    referer: embed.to_string(),
                })
            }
            ProviderId::AnimeUnity => {
                if !episode.id.chars().all(|c| c.is_ascii_digit()) {
                    bail!("Invalid AnimeUnity episode id");
                }
                let watch = self.unity_page(anime, &episode.id)?;
                let html = self.page(watch).await?;
                let embed = parse::unity_embed(&html)?;
                let html = self
                    .http
                    .text(
                        self.http
                            .client
                            .get(embed.clone())
                            .header("referer", self.base.as_str()),
                    )
                    .await?;
                Ok(Stream {
                    url: parse::unity_source(&html)?,
                    referer: embed.to_string(),
                })
            }
        }
    }
}
#[derive(Clone)]
pub struct Registry(Arc<RegistryInner>);
struct RegistryInner {
    providers: RwLock<[Arc<Provider>; 3]>,
    resolutions: RwLock<[Resolution; 3]>,
    /// Candidate domains per provider, ordered by preference. Extended with
    /// the shared domain list as soon as it has been downloaded.
    candidates: RwLock<[Vec<Candidate>; 3]>,
    cache: std::sync::Mutex<DomainCache>,
    cache_path: Option<PathBuf>,
    /// URL of the shared domain list; empty disables the fetch.
    domain_list_url: String,
    /// Set after the shared list has been fetched in this run, successfully
    /// or not, so a dead network cannot trigger a download on every action.
    remote_fetched: std::sync::atomic::AtomicBool,
    /// Per-provider discovery state; the lock also serializes probe rounds so
    /// concurrent failures cannot fan out into a probe storm.
    boot: [Mutex<Boot>; 3],
}
/// How far domain discovery has progressed for a provider in this run.
enum Boot {
    /// Not probed yet.
    Unknown,
    /// A live domain was confirmed.
    Live,
    /// The last probe round failed at this instant; wait before re-probing so
    /// a dead network does not trigger discovery on every action.
    Failed(Instant),
}
/// Cooldown before a failed discovery round is retried.
const RETRY_COOLDOWN: Duration = Duration::from_secs(30);
fn slot(id: ProviderId) -> usize {
    match id {
        ProviderId::AnimeWorld => 0,
        ProviderId::AnimeUnity => 1,
        ProviderId::StreamingCommunity => 2,
    }
}
impl Registry {
    /// Offline construction: providers start on their configured URLs and the
    /// resolution state is unknown until [`Registry::ready`] runs. Never touches
    /// the network, so the TUI can open instantly.
    pub fn new(config: &Config, cache_dir: Option<&Path>) -> Result<Self> {
        let cache_path = cache_dir.map(|dir| dir.join("domains.json"));
        // A corrupt or missing cache is not worth failing over; probe from scratch.
        let cache = cache_path
            .as_deref()
            .and_then(|path| DomainCache::load(path).ok())
            .unwrap_or_default();
        let candidates = [
            domains::candidates(config, &cache, ProviderId::AnimeWorld),
            domains::candidates(config, &cache, ProviderId::AnimeUnity),
            domains::candidates(config, &cache, ProviderId::StreamingCommunity),
        ];
        let providers = [
            Arc::new(Provider::new(
                ProviderId::AnimeWorld,
                &config.animeworld_url,
            )?),
            Arc::new(Provider::new(
                ProviderId::AnimeUnity,
                &config.animeunity_url,
            )?),
            Arc::new(Provider::new(
                ProviderId::StreamingCommunity,
                &config.streamingcommunity_url,
            )?),
        ];
        let resolutions = ProviderId::ALL.map(|id| {
            let index = slot(id);
            Resolution {
                id,
                configured: candidates[index]
                    .first()
                    .map(|c| c.url.clone())
                    .unwrap_or_else(|| root_of(&providers[index].base)),
                live: None,
                provider: None,
                error: None,
            }
        });
        Ok(Self(Arc::new(RegistryInner {
            providers: RwLock::new(providers),
            resolutions: RwLock::new(resolutions),
            candidates: RwLock::new(candidates),
            cache: std::sync::Mutex::new(cache),
            domain_list_url: config.domain_list_url.trim().to_owned(),
            remote_fetched: std::sync::atomic::AtomicBool::new(false),
            cache_path,
            boot: [
                Mutex::new(Boot::Unknown),
                Mutex::new(Boot::Unknown),
                Mutex::new(Boot::Unknown),
            ],
        })))
    }
    pub fn get(&self, id: ProviderId) -> Arc<Provider> {
        self.0.providers.read().expect("provider registry")[slot(id)].clone()
    }
    /// Candidate URLs for a provider in preference order.
    pub fn candidate_urls(&self, id: ProviderId) -> Vec<String> {
        self.0.candidates.read().expect("candidate registry")[slot(id)]
            .iter()
            .map(|c| c.url.to_string())
            .collect()
    }
    /// Outcome of the latest domain probe round for a provider.
    pub fn resolution(&self, id: ProviderId) -> Resolution {
        self.0.resolutions.read().expect("resolution registry")[slot(id)].clone()
    }
    /// Locate a provider's live domain, once per run when it succeeds and with
    /// a cooldown when it fails; concurrent callers share one probe round.
    /// Always returns a provider — on failure it stays on the configured URL
    /// and the first request reports the error as usual.
    pub async fn ready(&self, id: ProviderId) -> Arc<Provider> {
        let index = slot(id);
        let mut boot = self.0.boot[index].lock().await;
        match *boot {
            Boot::Live => {}
            Boot::Failed(at) if at.elapsed() < RETRY_COOLDOWN => {}
            _ => {
                *boot = if self.probe_and_swap(id).await.is_ok() {
                    Boot::Live
                } else {
                    Boot::Failed(Instant::now())
                };
            }
        }
        drop(boot);
        self.get(id)
    }
    /// Probe all candidate domains again (current one first) and swap in
    /// whatever live domain answers. Bypasses the failure cooldown because it
    /// is only called after a real request failed.
    pub async fn revalidate(&self, id: ProviderId) -> std::result::Result<Arc<Provider>, String> {
        let mut boot = self.0.boot[slot(id)].lock().await;
        let result = self.probe_and_swap(id).await;
        *boot = if result.is_ok() {
            Boot::Live
        } else {
            Boot::Failed(Instant::now())
        };
        result
    }
    /// One probe round: current domain first, then every stored candidate.
    async fn probe_and_swap(&self, id: ProviderId) -> std::result::Result<Arc<Provider>, String> {
        let index = slot(id);
        let current = self.get(id);
        let mut cands = vec![Candidate {
            url: root_of(&current.base),
            trusted: true,
        }];
        for candidate in self.0.candidates.read().expect("candidate registry")[index].iter() {
            if candidate.url.as_str() != root_of(&current.base).as_str() {
                cands.push(candidate.clone());
            }
        }
        let mut diagnostic =
            diagnostics::Operation::new(DiagnosticOperation::DomainProbe, Some(id));
        // The shared list is downloaded alongside the first probe round of a
        // run when it is missing or stale; a failed round waits for it and,
        // when the list was fresh, downloads it again in case it just changed.
        let mut pending = self.start_remote_fetch();
        let mut resolution = domains::resolve(id, &cands).await;
        if resolution.live.is_none() {
            let fetched = match pending.take() {
                Some(task) => task.await.unwrap_or(false),
                None => self.fetch_remote_list_now().await,
            };
            if fetched {
                for candidate in self.0.candidates.read().expect("candidate registry")[index].iter()
                {
                    if !cands.iter().any(|c| c.url == candidate.url) {
                        cands.push(candidate.clone());
                    }
                }
                resolution = domains::resolve(id, &cands).await;
            }
        }
        let probe_result = if resolution.live.is_some() {
            Ok(())
        } else {
            Err(anyhow::anyhow!("No live domain"))
        };
        diagnostic.finish(&probe_result);
        let Some(live) = resolution.live.clone() else {
            let error = resolution
                .error
                .clone()
                .unwrap_or_else(|| "no live domain found".into());
            self.0.resolutions.write().expect("resolution registry")[index] = resolution;
            return Err(error);
        };
        let provider = resolution
            .provider
            .clone()
            .expect("a live resolution always carries its provider");
        if let Some(path) = &self.0.cache_path
            && let Ok(mut cache) = self.0.cache.lock()
        {
            cache.record(id, &live);
            let _ = cache.save(path);
        }
        self.0.resolutions.write().expect("resolution registry")[index] = resolution;
        self.0.providers.write().expect("provider registry")[index] = provider.clone();
        Ok(provider)
    }
    /// Start downloading the shared domain list in the background when the
    /// cached copy is missing or stale; at most once per run, and only when
    /// there is a cache to persist it to. The task merges and saves the list
    /// when it arrives and reports whether anything was added.
    fn start_remote_fetch(&self) -> Option<tokio::task::JoinHandle<bool>> {
        self.claim_remote_fetch()?;
        let stale = self
            .0
            .cache
            .lock()
            .map(|cache| cache.remote_is_stale())
            .unwrap_or(true);
        if !stale {
            return None;
        }
        let registry = self.clone();
        let url = self.0.domain_list_url.clone();
        Some(tokio::spawn(async move {
            match domains::fetch_remote_list(&url).await {
                Ok(remote) => registry.merge_remote_list(&remote),
                Err(_) => false,
            }
        }))
    }
    /// Download the shared domain list and wait for it, for a probe round that
    /// failed with a list that looked fresh. Does nothing after the list was
    /// already fetched in this run.
    async fn fetch_remote_list_now(&self) -> bool {
        if self.claim_remote_fetch().is_none() {
            return false;
        }
        match domains::fetch_remote_list(&self.0.domain_list_url).await {
            Ok(remote) => self.merge_remote_list(&remote),
            Err(_) => false,
        }
    }
    /// Mark the shared list as fetched for this run; `None` when it already
    /// was, when the URL is empty or when there is no cache to persist to.
    fn claim_remote_fetch(&self) -> Option<()> {
        use std::sync::atomic::Ordering;
        if self.0.domain_list_url.is_empty()
            || self.0.cache_path.is_none()
            || self
                .0
                .remote_fetched
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
        {
            return None;
        }
        Some(())
    }
    /// Persist the shared list and append its domains to every provider's
    /// candidates (untrusted: each must land on a host naming its provider).
    /// Returns whether any candidate was added.
    fn merge_remote_list(&self, remote: &domains::RemoteDomains) -> bool {
        if let Ok(mut cache) = self.0.cache.lock() {
            cache.remote = Some(remote.clone());
            if let Some(path) = &self.0.cache_path {
                let _ = cache.save(path);
            }
        }
        let mut candidates = self.0.candidates.write().expect("candidate registry");
        let mut added = false;
        for (index, id) in ProviderId::ALL.into_iter().enumerate() {
            for candidate in remote.remote_candidates(id) {
                if !candidates[index].iter().any(|c| c.url == candidate.url) {
                    candidates[index].push(candidate);
                    added = true;
                }
            }
        }
        added
    }
    /// Whether the last probe round found a live domain. Retrying with
    /// relocation is pointless while a provider looks entirely down.
    pub fn healable(&self, id: ProviderId) -> bool {
        self.0.resolutions.read().expect("resolution registry")[slot(id)]
            .live
            .is_some()
    }

    /// Execute a bounded provider call, automatically relocating to a live
    /// mirror and retrying once if the previously healthy domain fails mid-run.
    pub async fn call<T, F, Fut>(&self, id: ProviderId, mut op: F) -> Result<ProviderCall<T>>
    where
        F: FnMut(Arc<Provider>) -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        let provider = self.ready(id).await;
        match bounded(op(provider.clone())).await {
            Ok(value) => Ok(ProviderCall {
                value,
                relocated: None,
            }),
            Err(error) if self.healable(id) => {
                let Ok(fresh) = self.revalidate(id).await else {
                    return Err(error);
                };
                let relocated =
                    (fresh.base.origin() != provider.base.origin()).then(|| fresh.base.to_string());
                let value = bounded(op(fresh)).await?;
                Ok(ProviderCall { value, relocated })
            }
            Err(error) => Err(error),
        }
    }

    /// Fetch latest releases (`query == None`) or search results (`Some`),
    /// relocating automatically if the provider rotated mid-run.
    pub async fn catalog(
        &self,
        id: ProviderId,
        query: Option<&str>,
    ) -> Result<ProviderCall<Vec<Anime>>> {
        let query = query.map(str::to_owned);
        self.call(id, move |provider| {
            let query = query.clone();
            async move {
                match query.as_deref() {
                    Some(q) => provider.search(q).await,
                    None => provider.latest().await,
                }
            }
        })
        .await
    }

    /// Fetch details and episodes for `anime`, relocating automatically if needed.
    pub async fn episodes(&self, anime: Anime) -> Result<ProviderCall<(Anime, Vec<Episode>)>> {
        self.call(anime.provider, move |provider| {
            let anime = anime.clone();
            async move { provider.episodes(anime).await }
        })
        .await
    }

    /// Resolve a playable stream for `episode`, relocating automatically if needed.
    pub async fn resolve(&self, anime: &Anime, episode: &Episode) -> Result<ProviderCall<Stream>> {
        let anime = anime.clone();
        let episode = episode.clone();
        self.call(anime.provider, move |provider| {
            let anime = anime.clone();
            let episode = episode.clone();
            async move { provider.resolve(&anime, &episode).await }
        })
        .await
    }
}

/// Output of a [`Registry::call`], including the new base URL when the
/// provider relocated to a different mirror during the call.
pub struct ProviderCall<T> {
    pub value: T,
    pub relocated: Option<String>,
}

pub async fn bounded<T>(future: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(Duration::from_secs(30), future)
        .await
        .inspect_err(|_| {
            diagnostics::record(diagnostics::DiagnosticEvent::Error {
                failure: diagnostics::DiagnosticFailure::Timeout,
                detail: Some("provider deadline".into()),
            });
        })
        .context("Provider timed out after 30 seconds; press r to retry or use the other source")?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn community_anime(id: &str, kind: &str) -> Anime {
        Anime {
            provider: ProviderId::StreamingCommunity,
            id: id.into(),
            title: "Test".into(),
            aliases: vec![],
            synopsis: String::new(),
            year: String::new(),
            kind: kind.into(),
            status: String::new(),
            score: String::new(),
            episodes: 0,
            dub: true,
            genres: vec![],
            page_url: String::new(),
            cover_url: String::new(),
        }
    }

    #[test]
    fn community_series_iframe_uses_title_path_and_episode_query() -> Result<()> {
        let base = Url::parse("https://streamingcommunity.example/")?;
        let anime = community_anime("6654-one-piece", "TV");
        let episode = Episode {
            id: "42659".into(),
            number: "1".into(),
            title: String::new(),
        };
        let (watch, iframe) = community_player_urls(&base, &anime, &episode)?;
        assert_eq!(watch.path(), "/it/watch/6654");
        assert_eq!(iframe.path(), "/it/iframe/6654");
        assert!(
            watch
                .query_pairs()
                .any(|(k, v)| k == "episode_id" && v == "42659")
        );
        let query = iframe
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(query.get("episode_id").map(|v| v.as_ref()), Some("42659"));
        assert_eq!(query.get("next_episode").map(|v| v.as_ref()), Some("1"));
        Ok(())
    }

    #[test]
    fn community_movie_iframe_uses_title_id_without_episode_query() -> Result<()> {
        let base = Url::parse("https://streamingcommunity.example/")?;
        let anime = community_anime("42659-buddy-solitaire", "Movie");
        let episode = Episode {
            id: "42659".into(),
            number: "1".into(),
            title: String::new(),
        };
        let (watch, iframe) = community_player_urls(&base, &anime, &episode)?;
        assert_eq!(
            watch.as_str(),
            "https://streamingcommunity.example/it/watch/42659"
        );
        assert_eq!(
            iframe.as_str(),
            "https://streamingcommunity.example/it/iframe/42659"
        );
        Ok(())
    }

    #[test]
    fn community_player_rejects_empty_or_mismatched_ids() -> Result<()> {
        let base = Url::parse("https://streamingcommunity.example/")?;
        let episode = Episode {
            id: "42659".into(),
            number: "1".into(),
            title: String::new(),
        };
        assert!(community_player_urls(&base, &community_anime("-slug", "TV"), &episode).is_err());
        assert!(community_player_urls(&base, &community_anime("1-", "TV"), &episode).is_err());
        assert!(
            community_player_urls(
                &base,
                &community_anime("6654-one-piece", "TV"),
                &Episode {
                    id: String::new(),
                    ..episode.clone()
                },
            )
            .is_err()
        );
        assert!(
            community_player_urls(&base, &community_anime("6654-one-piece", "Movie"), &episode,)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn remote_list_keeps_only_family_https_domains() -> Result<()> {
        use crate::provider::domains::RemoteDomains;
        let remote = RemoteDomains::parse(
            r#"{"version":1,"updated":42,
               "animeworld":["https://www.animeworld.ac/play","http://www.animeworld.tv","https://ads.example","not a url"],
               "animeunity":["https://www.animeunity.co/","https://www.animeunity.co/"],
               "bogus":["https://www.bogus.example"]}"#,
        )?;
        assert_eq!(remote.updated, 42);
        assert_eq!(remote.animeworld, ["https://www.animeworld.ac/"]);
        assert_eq!(remote.animeunity, ["https://www.animeunity.co/"]);
        assert!(remote.streamingcommunity.is_empty());
        assert!(RemoteDomains::parse("<html>").is_err());
        // A list of many entries is capped.
        let many = format!(
            r#"{{"animeworld":[{}]}}"#,
            (0..100)
                .map(|i| format!("\"https://w{i}.animeworld.example\""))
                .collect::<Vec<_>>()
                .join(",")
        );
        assert_eq!(RemoteDomains::parse(&many)?.animeworld.len(), 30);
        assert!(RemoteDomains::parse("<html>").is_err());
        let fresh = RemoteDomains {
            updated: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_secs()
                - 60,
            ..RemoteDomains::default()
        };
        assert!(!fresh.is_stale());
        assert!(RemoteDomains::default().is_stale());
        assert!(DomainCache::default().remote_is_stale());
        Ok(())
    }

    #[tokio::test]
    async fn registry_fetches_the_shared_list_when_no_candidate_answers() -> Result<()> {
        use std::io::{Read, Write};

        let dead = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
            let addr = listener.local_addr().expect("addr");
            drop(listener);
            format!("http://{addr}")
        };
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = hits.clone();
        let list_url = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
            let addr = listener.local_addr().expect("addr");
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
                    counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let body = r#"{"updated":7,"animeworld":["https://mirror.animeworld.example"],
                        "animeunity":["https://mirror.animeunity.example"]}"#;
                    let _ = stream.write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    );
                }
            });
            format!("http://{addr}/domains.json")
        };
        let dir = tempfile::tempdir().expect("dir");
        let config = Config {
            animeworld_url: dead.clone(),
            animeunity_url: dead.clone(),
            streamingcommunity_url: dead.clone(),
            domain_list_url: list_url.clone(),
            ..Config::default()
        };
        // Nothing answers: the configured URLs are dead and the app ships no
        // domains of its own, so only the shared list can help.
        let registry = Registry::new(&config, Some(dir.path()))?;
        assert!(registry.revalidate(ProviderId::AnimeWorld).await.is_err());
        // Exactly one download served the whole run, and it was persisted.
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
        let cache = DomainCache::load(&dir.path().join("domains.json")).expect("cache");
        assert_eq!(
            cache.animeworld_url_list(),
            ["https://mirror.animeworld.example/"]
        );
        assert!(registry.revalidate(ProviderId::AnimeUnity).await.is_err());
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
        // The next run starts with the list already in its candidates.
        let next = Registry::new(&config, Some(dir.path()))?;
        let urls = next.candidate_urls(ProviderId::AnimeWorld);
        assert!(urls.contains(&"https://mirror.animeworld.example/".to_owned()));
        assert_eq!(
            next.candidate_urls(ProviderId::AnimeUnity),
            vec![
                format!("{dead}/"),
                "https://mirror.animeunity.example/".to_owned()
            ]
        );
        assert_eq!(
            next.candidate_urls(ProviderId::StreamingCommunity),
            vec![format!("{dead}/")]
        );
        Ok(())
    }

    #[tokio::test]
    async fn registry_call_relocates_and_retries_once_on_mid_run_failure() -> Result<()> {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicBool, Ordering};

        let primary_alive = Arc::new(AtomicBool::new(true));
        let spawn = |alive: Arc<AtomicBool>, marker: &'static str| -> String {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
            let addr = listener.local_addr().expect("addr");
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
                    let reply = if alive.load(Ordering::SeqCst) {
                        let body = format!(
                            r#"<html><head><meta name="csrf-token" content="{marker}"></head></html>"#
                        );
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    } else {
                        "HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .into()
                    };
                    let _ = stream.write_all(reply.as_bytes());
                }
            });
            format!("http://{addr}")
        };

        let primary_url = spawn(primary_alive.clone(), "primary-token");
        let backup_url = spawn(Arc::new(AtomicBool::new(true)), "backup-token");

        let config = Config {
            animeworld_url: primary_url.clone(),
            animeworld_domains: vec![backup_url.clone()],
            ..Config::default()
        };
        let registry = Registry::new(&config, None)?;

        // Initial call succeeds on primary.
        let initial = registry
            .call(
                ProviderId::AnimeWorld,
                |p| async move { Ok(p.base.to_string()) },
            )
            .await?;
        assert!(initial.value.starts_with(&primary_url));
        assert!(initial.relocated.is_none());

        // Primary goes down mid-run; call automatically relocates to backup and retries once.
        primary_alive.store(false, Ordering::SeqCst);
        let moved = registry
            .call(ProviderId::AnimeWorld, |provider| {
                let dead = primary_url.clone();
                async move {
                    if provider.base.as_str().starts_with(&dead) {
                        bail!("primary died mid-run");
                    }
                    Ok(provider.base.to_string())
                }
            })
            .await?;
        assert!(moved.value.starts_with(&backup_url));
        assert!(
            moved
                .relocated
                .as_deref()
                .is_some_and(|url| url.starts_with(&backup_url))
        );
        Ok(())
    }
}
