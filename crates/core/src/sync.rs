//! Personal Telegram bot sync. No application server or shared bot token.
//!
//! Devices authenticate with the same `@BotFather` token (never a separate
//! connection key). Lists and episode progress are stored as a gzipped JSON
//! snapshot pinned in the user's private chat with the bot, and merged via
//! monotonic per-entry timestamps with tombstones.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;

use crate::diagnostics::{self, DiagnosticOperation};
use crate::model::Anime;
use crate::store::{self, HistoryEntry, Library, Progress};

const FILE_NAME: &str = "anime-levisione-v2.json.gz";
const LEGACY_FILE_NAME: &str = "anime-levisione-v1.alib";
const STATE_VERSION: u32 = 2;
const MAX_BYTES: usize = 4 * 1024 * 1024;
const CAPTION: &str = "anime-levisione · synced library\nKeep this document pinned. Connect other devices using the same @BotFather token.";

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

// Never derive Debug: `token` is a BotFather credential.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    token: String,
    chat_id: i64,
    initialized: bool,
}

impl Account {
    fn validate(&self) -> Result<()> {
        let Some((id, secret)) = self.token.split_once(':') else {
            bail!("Invalid Telegram bot token");
        };
        if id.parse::<i64>().is_err()
            || id.len() > 20
            || secret.len() < 20
            || secret.len() > 128
            || !secret
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            || self.chat_id <= 0
        {
            bail!("Invalid Telegram bot credentials");
        }
        Ok(())
    }

    /// Non-secret deterministic account identity stored in `library.json`.
    ///
    /// Derived from `bot_id` and `chat_id` only (never the bot secret), so
    /// checkpoints never leak credentials and survive `/revoke` in BotFather.
    #[must_use]
    pub fn identity(&self) -> String {
        let bot_id = self.token.split(':').next().unwrap_or_default();
        Sha256::digest(format!("tg:{bot_id}:{}", self.chat_id))
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    #[must_use]
    pub fn label(&self) -> String {
        format!("Telegram · chat {}", self.chat_id)
    }

    pub fn load(dir: &Path) -> Result<Option<Self>> {
        match std::fs::read(dir.join("sync-account.json")) {
            Ok(bytes) => {
                let mut value: Value =
                    serde_json::from_slice(&bytes).context("Invalid sync-account.json")?;
                // Migrate legacy v1 accounts that stored a separate encryption `key`:
                // keep the bot token and chat ID, and clear `initialized` so v2 sync
                // establishes its own pinned snapshot cleanly.
                if let Some(map) = value.as_object_mut()
                    && map.remove("key").is_some()
                {
                    map.insert("initialized".into(), Value::Bool(false));
                }
                let account: Self =
                    serde_json::from_value(value).context("Invalid sync-account.json")?;
                account.validate()?;
                Ok(Some(account))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        store::atomic_write(&dir.join("sync-account.json"), &serde_json::to_vec(self)?)
    }

    pub fn remove(dir: &Path) -> Result<()> {
        match std::fs::remove_file(dir.join("sync-account.json")) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn mark_initialized(&mut self) {
        self.initialized = true;
    }
}

fn encode_state(state: &State) -> Result<Vec<u8>> {
    let json = serde_json::to_vec(state)?;
    if json.len() > MAX_BYTES {
        bail!("Library exceeds the 4 MiB sync limit");
    }
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&json)?;
    let compressed = encoder.finish()?;
    if compressed.len() > MAX_BYTES {
        bail!("Library exceeds the 4 MiB sync limit");
    }
    Ok(compressed)
}

fn decode_state(bytes: &[u8]) -> Result<State> {
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        bail!("Invalid remote library snapshot");
    }
    let mut decoder = GzDecoder::new(bytes).take(MAX_BYTES as u64 + 1);
    let mut json = Vec::new();
    decoder
        .read_to_end(&mut json)
        .context("Cannot decompress remote library snapshot")?;
    if json.len() > MAX_BYTES {
        bail!("Remote library exceeds the 4 MiB sync limit");
    }
    let state: State = serde_json::from_slice(&json).context("Invalid remote library snapshot")?;
    state.validate()?;
    Ok(state)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Record<T> {
    updated: u64,
    value: Option<T>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct EpisodeRecord {
    anime: Anime,
    progress: Progress,
    updated: u64,
}

/// Synced snapshot of watchlist and per-episode progress with tombstones.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct State {
    version: u32,
    bookmarks: BTreeMap<String, Record<Anime>>,
    episodes: BTreeMap<String, BTreeMap<String, Record<EpisodeRecord>>>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            version: STATE_VERSION,
            bookmarks: BTreeMap::new(),
            episodes: BTreeMap::new(),
        }
    }
}

/// Non-secret merge baseline stored atomically inside `library.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Checkpoint {
    pub account: String,
    state: State,
}

/// Deserialize [`Library::sync_checkpoint`], gracefully dropping obsolete
/// pre-v2 checkpoints so upgrading never blocks opening `library.json`.
pub fn deserialize_checkpoint<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<Checkpoint>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<Value>::deserialize(deserializer)?;
    let Some(value) = raw else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    match serde_json::from_value::<Checkpoint>(value) {
        Ok(checkpoint) if checkpoint.state.version == STATE_VERSION => Ok(Some(checkpoint)),
        _ => Ok(None),
    }
}

#[derive(Clone, Default)]
struct View {
    watchlist: Vec<Anime>,
    history: Vec<HistoryEntry>,
}

impl View {
    fn capture(library: &Library) -> Self {
        Self {
            watchlist: library.watchlist.clone(),
            history: library.history.clone(),
        }
    }
}

/// Deterministic ordering between two records so merges are commutative and
/// idempotent even on equal millisecond timestamps.
fn compare_records<T: Serialize>(a: &Record<T>, b: &Record<T>) -> Ordering {
    a.updated
        .cmp(&b.updated)
        .then_with(|| a.value.is_none().cmp(&b.value.is_none()))
        .then_with(|| {
            let a_json = serde_json::to_string(&a.value).unwrap_or_default();
            let b_json = serde_json::to_string(&b.value).unwrap_or_default();
            a_json.cmp(&b_json)
        })
}

fn merge_records<T: Clone + Serialize>(
    local: &mut BTreeMap<String, Record<T>>,
    other: &BTreeMap<String, Record<T>>,
) {
    for (key, record) in other {
        let should_replace = local
            .get(key)
            .is_none_or(|existing| compare_records(existing, record) == Ordering::Less);
        if should_replace {
            local.insert(key.clone(), record.clone());
        }
    }
}

impl State {
    fn merge(&mut self, other: &Self) {
        merge_records(&mut self.bookmarks, &other.bookmarks);
        for (key, episodes) in &other.episodes {
            merge_records(self.episodes.entry(key.clone()).or_default(), episodes);
        }
    }

    fn max_timestamp(&self) -> u64 {
        self.bookmarks
            .values()
            .map(|r| r.updated)
            .chain(
                self.episodes
                    .values()
                    .flat_map(|eps| eps.values().map(|r| r.updated)),
            )
            .max()
            .unwrap_or(0)
    }

    fn view(&self) -> View {
        let mut bookmarks: Vec<_> = self
            .bookmarks
            .values()
            .filter(|r| r.value.is_some())
            .collect();
        bookmarks.sort_by(|a, b| {
            b.updated.cmp(&a.updated).then_with(|| {
                let a_key = a.value.as_ref().map(Anime::key).unwrap_or_default();
                let b_key = b.value.as_ref().map(Anime::key).unwrap_or_default();
                a_key.cmp(&b_key)
            })
        });
        let watchlist = bookmarks
            .into_iter()
            .filter_map(|r| r.value.clone())
            .collect();

        let mut history = Vec::new();
        for episodes in self.episodes.values() {
            let Some(latest) = episodes
                .values()
                .filter(|r| r.value.is_some())
                .max_by_key(|r| r.updated)
            else {
                continue;
            };
            let Some(last) = &latest.value else {
                continue;
            };
            history.push(HistoryEntry {
                anime: last.anime.clone(),
                last_episode: last.progress.episode.number.clone(),
                updated: last.updated,
                progress: episodes
                    .iter()
                    .filter_map(|(n, r)| r.value.as_ref().map(|e| (n.clone(), e.progress.clone())))
                    .collect(),
            });
        }
        history.sort_by(|a, b| {
            b.updated
                .cmp(&a.updated)
                .then_with(|| a.anime.key().cmp(&b.anime.key()))
        });
        View { watchlist, history }
    }

    /// Turn visible local edits (relative to `base`) into timestamped records.
    fn edit(&mut self, base: &View, local: &View) -> Result<()> {
        let mut cursor = now_millis().max(self.max_timestamp());
        let mut next_ts = || -> Result<u64> {
            cursor = cursor.checked_add(1).context("Sync timestamp exhausted")?;
            Ok(cursor)
        };

        let old: BTreeSet<_> = base.watchlist.iter().map(Anime::key).collect();
        let now: BTreeSet<_> = local.watchlist.iter().map(Anime::key).collect();
        for key in old.difference(&now) {
            self.bookmarks.insert(
                key.clone(),
                Record {
                    updated: next_ts()?,
                    value: None,
                },
            );
        }
        for anime in local
            .watchlist
            .iter()
            .rev()
            .filter(|a| !old.contains(&a.key()))
        {
            self.bookmarks.insert(
                anime.key(),
                Record {
                    updated: next_ts()?,
                    value: Some(anime.clone()),
                },
            );
        }

        let old_history: BTreeMap<_, _> = base.history.iter().map(|h| (h.anime.key(), h)).collect();
        let now_history: BTreeMap<_, _> =
            local.history.iter().map(|h| (h.anime.key(), h)).collect();
        for (key, entry) in &old_history {
            for number in entry.progress.keys() {
                if !now_history
                    .get(key)
                    .is_some_and(|h| h.progress.contains_key(number))
                {
                    self.episodes.entry(key.clone()).or_default().insert(
                        number.clone(),
                        Record {
                            updated: next_ts()?,
                            value: None,
                        },
                    );
                }
            }
        }
        for entry in local.history.iter().rev() {
            let previous = old_history.get(&entry.anime.key()).copied();
            let mut changes: Vec<_> = entry
                .progress
                .iter()
                .filter(|(n, p)| previous.and_then(|h| h.progress.get(*n)) != Some(*p))
                .collect();
            // Ensure the resume episode receives the newest timestamp.
            changes.sort_by_key(|(n, _)| *n == &entry.last_episode);
            for (number, progress) in changes {
                self.episodes.entry(entry.anime.key()).or_default().insert(
                    number.clone(),
                    Record {
                        updated: next_ts()?,
                        value: Some(EpisodeRecord {
                            anime: entry.anime.clone(),
                            progress: progress.clone(),
                            updated: entry.updated,
                        }),
                    },
                );
            }
        }
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        if self.version != STATE_VERSION {
            bail!("Unsupported sync version; update the app");
        }
        for (key, record) in &self.bookmarks {
            if record.value.as_ref().is_some_and(|a| a.key() != *key) {
                bail!("Invalid bookmark identity");
            }
        }
        for (key, episodes) in &self.episodes {
            for (number, record) in episodes {
                if let Some(e) = &record.value
                    && (e.anime.key() != *key
                        || &e.progress.episode.number != number
                        || !e.progress.seconds.is_finite()
                        || e.progress.seconds < 0.0
                        || !e.progress.duration.is_finite()
                        || e.progress.duration < 0.0)
                {
                    bail!("Invalid remote progress");
                }
            }
        }
        let value = serde_json::to_value(self)?;
        fn safe(value: &Value) -> bool {
            match value {
                Value::String(s) => !s.chars().any(|c| c.is_control() && c != '\n' && c != '\t'),
                Value::Array(a) => a.iter().all(safe),
                Value::Object(o) => o
                    .iter()
                    .all(|(k, v)| !k.chars().any(char::is_control) && safe(v)),
                _ => true,
            }
        }
        if !safe(&value) {
            bail!("Invalid library text");
        }
        Ok(())
    }
}

/// Completed sync merge ready to commit into the caller's live [`Library`].
pub struct Outcome {
    pub identity: String,
    captured: View,
    state: State,
}

impl Outcome {
    /// Merge any local edits made while the sync request was in flight and
    /// persist the updated checkpoint into `library`.
    pub fn apply(&self, library: &mut Library) -> Result<()> {
        let mut state = self.state.clone();
        state.edit(&self.captured, &View::capture(library))?;
        let view = state.view();
        library.watchlist = view.watchlist;
        library.history = view.history;
        library.sync_checkpoint = Some(Checkpoint {
            account: self.identity.clone(),
            state,
        });
        Ok(())
    }
}

#[derive(Clone, Deserialize)]
struct Document {
    file_id: String,
    file_name: Option<String>,
}

#[derive(Clone, Deserialize)]
struct Remote {
    message_id: i64,
    document: Document,
}

/// Telegram Bot API client for personal library sync.
pub struct Client {
    account: Account,
    http: reqwest::Client,
    base: Url,
}

impl Client {
    pub fn new(account: Account) -> Result<Self> {
        account.validate()?;
        Ok(Self {
            account,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            base: Url::parse("https://api.telegram.org/")?,
        })
    }

    fn endpoint(&self, method: &str) -> Result<Url> {
        // The bot token contains ':'; force a relative path, not a URL scheme.
        Ok(self
            .base
            .join(&format!("./bot{}/{method}", self.account.token))?)
    }

    async fn bytes(&self, mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>> {
        if !response.status().is_success() {
            bail!(
                "Telegram returned HTTP {}; local changes are preserved",
                response.status().as_u16()
            );
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(reqwest::Error::without_url)?
        {
            if bytes.len() + chunk.len() > limit {
                bail!("Telegram response exceeds the size limit");
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    async fn response(&self, response: reqwest::Response) -> Result<Value> {
        let value: Value = serde_json::from_slice(&self.bytes(response, 1024 * 1024).await?)
            .context("Invalid Telegram response")?;
        if value.get("ok").and_then(Value::as_bool) != Some(true) {
            bail!(
                "Telegram rejected the request; verify the bot token, /start and chat permissions"
            );
        }
        value
            .get("result")
            .cloned()
            .context("Telegram response has no result")
    }

    async fn call(&self, method: &str, body: Value) -> Result<Value> {
        let response = self
            .http
            .post(self.endpoint(method)?)
            .json(&body)
            .send()
            .await
            .map_err(reqwest::Error::without_url)
            .context("Telegram connection failed")?;
        self.response(response).await
    }

    async fn remote(&self) -> Result<Option<Remote>> {
        let chat = self
            .call("getChat", json!({"chat_id": self.account.chat_id}))
            .await?;
        if chat.get("type").and_then(Value::as_str) != Some("private")
            || chat.get("id").and_then(Value::as_i64) != Some(self.account.chat_id)
        {
            bail!("Sync requires your private chat with a dedicated bot");
        }
        let Some(pin) = chat.get("pinned_message").filter(|p| !p.is_null()) else {
            return Ok(None);
        };
        let bot = self
            .account
            .token
            .split(':')
            .next()
            .and_then(|s| s.parse::<i64>().ok());
        if pin.pointer("/from/id").and_then(Value::as_i64) != bot {
            bail!("The pinned message is not this bot's library; nothing was changed");
        }
        let remote: Remote = serde_json::from_value(pin.clone()).map_err(|_| {
            anyhow::anyhow!("Keep only the library document pinned in the dedicated bot chat")
        })?;
        match remote.document.file_name.as_deref() {
            Some(FILE_NAME) => Ok(Some(remote)),
            Some(LEGACY_FILE_NAME) => {
                bail!(
                    "An older v1 library file is pinned; unpin it in Telegram and reconnect to start token-only v2 sync"
                )
            }
            _ => bail!("An unrelated message is pinned; nothing was changed"),
        }
    }

    async fn download(&self, remote: &Remote) -> Result<State> {
        let file = self
            .call("getFile", json!({"file_id": remote.document.file_id}))
            .await?;
        if file
            .get("file_size")
            .and_then(Value::as_u64)
            .is_some_and(|s| s > MAX_BYTES as u64)
        {
            bail!("Remote library is too large");
        }
        let path = file
            .get("file_path")
            .and_then(Value::as_str)
            .context("Telegram file is unavailable")?;
        if path.is_empty()
            || path.starts_with('/')
            || path.split('/').any(|p| p == ".." || p == ".")
            || !path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_-.".contains(&b))
        {
            bail!("Invalid Telegram file path");
        }
        let url = self
            .base
            .join(&format!("file/bot{}/{path}", self.account.token))?;
        let response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(reqwest::Error::without_url)?;
        decode_state(&self.bytes(response, MAX_BYTES).await?)
    }

    async fn upload(&self, state: &State, remote: Option<&Remote>) -> Result<Remote> {
        use reqwest::multipart::{Form, Part};
        let part = Part::bytes(encode_state(state)?)
            .file_name(FILE_NAME)
            .mime_str("application/gzip")?;
        let form = Form::new().text("chat_id", self.account.chat_id.to_string());
        let (method, form) = if let Some(remote) = remote {
            (
                "editMessageMedia",
                form.text("message_id", remote.message_id.to_string())
                    .text(
                        "media",
                        json!({"type":"document", "media":"attach://library", "caption":CAPTION})
                            .to_string(),
                    )
                    .part("library", part),
            )
        } else {
            (
                "sendDocument",
                form.text("caption", CAPTION).part("document", part),
            )
        };
        let response = self
            .http
            .post(self.endpoint(method)?)
            .multipart(form)
            .send()
            .await
            .map_err(reqwest::Error::without_url)?;
        let uploaded: Remote = serde_json::from_value(self.response(response).await?)
            .context("Invalid Telegram upload response")?;
        if remote.is_none() {
            self.call(
                "pinChatMessage",
                json!({
                    "chat_id": self.account.chat_id,
                    "message_id": uploaded.message_id,
                    "disable_notification": true
                }),
            )
            .await?;
        }
        Ok(uploaded)
    }

    /// Connect any device (first or subsequent) using the BotFather token.
    ///
    /// When `chat_id` is empty, the private chat is auto-detected from recent
    /// bot updates (send `/start` or any message to the bot first).
    pub async fn connect(token: &str, chat_id: &str) -> Result<Account> {
        Self::connect_using(token, chat_id, Self::new).await
    }

    async fn connect_using(
        token: &str,
        chat_id: &str,
        make_client: impl Fn(Account) -> Result<Self>,
    ) -> Result<Account> {
        let token = token.trim();
        if token.starts_with("alib1.") {
            bail!("Connection keys are no longer needed: paste your @BotFather token directly");
        }
        let explicit = if chat_id.trim().is_empty() {
            None
        } else {
            Some(chat_id.trim().parse::<i64>().context("Invalid chat ID")?)
        };
        let mut account = Account {
            token: token.into(),
            chat_id: explicit.unwrap_or(1),
            initialized: false,
        };
        let client = make_client(account.clone())?;
        client.call("getMe", json!({})).await?;
        if let Some(id) = explicit {
            account.chat_id = id;
        } else {
            let updates = client
                .call(
                    "getUpdates",
                    json!({"limit":100, "timeout":0, "allowed_updates":["message"]}),
                )
                .await?;
            let mut chats = BTreeSet::new();
            for update in updates.as_array().context("Invalid Telegram updates")? {
                if update.pointer("/message/chat/type").and_then(Value::as_str) == Some("private")
                    && let Some(id) = update.pointer("/message/chat/id").and_then(Value::as_i64)
                {
                    chats.insert(id);
                }
            }
            if chats.len() != 1 {
                bail!(
                    "Send /start (or any message) to your bot in Telegram, then try again — or enter your numeric Chat ID"
                );
            }
            account.chat_id = *chats.first().context("No bot chat")?;
        }
        account.validate()?;
        let client = make_client(account.clone())?;
        if let Some(remote) = client.remote().await? {
            // Joining an existing library: verify we can download and decode it.
            client.download(&remote).await?;
            account.initialized = true;
        }
        Ok(account)
    }

    pub async fn sync(&self, library: &Library) -> Result<Outcome> {
        diagnostics::observe(DiagnosticOperation::Sync, None, self.sync_inner(library)).await
    }

    async fn sync_inner(&self, library: &Library) -> Result<Outcome> {
        let identity = self.account.identity();
        let checkpoint = library
            .sync_checkpoint
            .as_ref()
            .filter(|c| c.account == identity);
        let mut state = checkpoint.map_or_else(State::default, |c| c.state.clone());
        let baseline = state.view();
        let captured = View::capture(library);

        let remote = self.remote().await?;
        if remote.is_none() && (self.account.initialized || checkpoint.is_some()) {
            bail!("Library document is missing: re-pin it in Telegram before syncing");
        }
        let remote_state = match &remote {
            Some(r) => self.download(r).await?,
            None => State::default(),
        };
        state.merge(&remote_state);
        state.edit(&baseline, &captured)?;
        state.validate()?;
        if remote.is_none() || state != remote_state {
            self.upload(&state, remote.as_ref()).await?;
        }
        Ok(Outcome {
            identity,
            captured,
            state,
        })
    }
}

#[cfg(test)]
mod tests;
