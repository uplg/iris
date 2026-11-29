//! Configuration loader for Iris.
//!
//! Loads `config.toml` (server / storage / auth) and `providers.toml`
//! (one entry per tracker provider). Environment variables can override
//! values via `IRIS_*` (double-underscore = nesting, e.g. `IRIS_SERVER__BIND`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use figment::Figment;
use figment::providers::{Env, Format, Toml};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("config file not found: {0}")]
    NotFound(PathBuf),
    #[error("failed to parse config: {0}")]
    Parse(#[from] Box<figment::Error>),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub server: ServerConfig,
    pub storage: StorageConfig,
    pub auth: AuthConfig,
    #[serde(default)]
    pub tmdb: Option<TmdbConfig>,
    #[serde(default)]
    pub discovery: DiscoveryConfig,
    #[serde(default)]
    pub transcode: TranscodeConfig,
    #[serde(default)]
    pub providers_file: Option<PathBuf>,
}

/// The transcode `-preset` when `config.toml` sets none — also the remuxer's
/// own default. `superfast` keeps a 2011-era CPU-only Xeon ahead of 1080p
/// real-time playback.
pub const DEFAULT_TRANSCODE_PRESET: &str = "superfast";

/// Server-side encode settings for the "catch-up" transcode path — used when
/// a client only software-decodes the source video codec (e.g. AV1 on a TV
/// box with no AV1 silicon) and the content is heavy (10-bit). The server
/// re-encodes to a codec the client hardware-decodes, capped at 1080p. On a
/// CPU-only server the preset MUST stay ahead of real-time playback.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscodeConfig {
    /// Target codec: `"hevc"` (default — hardware-decoded by most TV chips,
    /// keeps 10-bit, ~2× smaller) or `"h264"` (8-bit, encodes much faster).
    #[serde(default = "default_transcode_codec")]
    pub codec: String,
    /// `libx264` / `libx265` `-preset`. Default [`DEFAULT_TRANSCODE_PRESET`].
    #[serde(default = "default_transcode_preset")]
    pub preset: String,
    /// `-crf` (0..=51). Lower = better quality / larger. Default `26`.
    #[serde(default = "default_transcode_crf")]
    pub crf: u8,
    /// Keep a 10-bit pipeline (HEVC only). `false` (default) = 8-bit, which
    /// encodes faster + smaller and is invisible for SDR sources; `true`
    /// preserves the source's 10-bit precision.
    #[serde(default)]
    pub ten_bit: bool,
}

impl Default for TranscodeConfig {
    fn default() -> Self {
        Self {
            codec: default_transcode_codec(),
            preset: default_transcode_preset(),
            crf: default_transcode_crf(),
            ten_bit: false,
        }
    }
}

fn default_transcode_codec() -> String {
    // H.264 by default: `libx264` encodes several times faster than `libx265`,
    // which a CPU-only server needs to stay AHEAD of real-time playback (the
    // transcode streams into HLS as it encodes). HEVC is ~2× smaller on disk
    // but only viable when the server has the headroom — flip `codec = "hevc"`
    // then.
    "h264".to_string()
}
fn default_transcode_preset() -> String {
    DEFAULT_TRANSCODE_PRESET.to_string()
}
fn default_transcode_crf() -> u8 {
    26
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TmdbConfig {
    pub api_key: String,
}

/// Tuning for the discovery "rolling window" freshness scheduler. The
/// scheduler polls each provider's latest-releases feed one slice at a time
/// (provider × kind) so tracker load stays spread out, keeps a sliding window
/// of recent releases correlated to TMDB, and GCs anything past retention.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryConfig {
    /// How far back (in weeks) a release may be and still enter the window.
    #[serde(default = "default_poll_window_weeks")]
    pub poll_window_weeks: i64,
    /// How long (in weeks) a windowed release is kept before the GC slides it
    /// out. Should be ≤ `poll_window_weeks`.
    #[serde(default = "default_retain_weeks")]
    pub retain_weeks: i64,
    /// Minutes between slices. One (provider × kind) slice runs per tick, so a
    /// full refresh cycle takes `slice_interval_minutes × providers × 2`.
    #[serde(default = "default_slice_interval_minutes")]
    pub slice_interval_minutes: u64,
    /// Max age (in years) of a MOVIE's content to enter the discovery window.
    /// The window is about recent *releases*: a 1972 film freshly re-uploaded
    /// is a fresh upload but not a fresh release, so it's kept out of the
    /// discovery shelves (it can still surface via search, or through the
    /// trending pulse when it's genuinely hot again).
    /// TV is exempt — a long-running series airing a new episode is legit
    /// regardless of its first-air year.
    #[serde(default = "default_max_content_age_years")]
    pub max_content_age_years: i64,
}

fn default_poll_window_weeks() -> i64 {
    8
}
fn default_retain_weeks() -> i64 {
    4
}
fn default_slice_interval_minutes() -> u64 {
    10
}
fn default_max_content_age_years() -> i64 {
    10
}

impl Default for DiscoveryConfig {
    fn default() -> Self {
        Self {
            poll_window_weeks: default_poll_window_weeks(),
            retain_weeks: default_retain_weeks(),
            slice_interval_minutes: default_slice_interval_minutes(),
            max_content_age_years: default_max_content_age_years(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    #[serde(default = "default_bind")]
    pub bind: String,
    #[serde(default = "default_public_url")]
    pub public_url: String,
    #[serde(default)]
    pub web_dist: Option<PathBuf>,
}

fn default_bind() -> String {
    "0.0.0.0:8080".into()
}
fn default_public_url() -> String {
    "http://localhost:8080".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageConfig {
    pub data_dir: PathBuf,
    pub download_dir: PathBuf,
    #[serde(default = "default_max_storage")]
    pub max_storage_gb: u64,
    #[serde(default = "default_cleanup_threshold")]
    pub cleanup_threshold_pct: u8,
    #[serde(default = "default_cleanup_target")]
    pub cleanup_target_pct: u8,
    /// Pinned `BitTorrent` listen port (TCP + UDP). Forward this in your
    /// firewall / docker for inbound peer connections.
    #[serde(default = "default_torrent_port")]
    pub torrent_port: u16,
    /// Free space (GiB) the filesystem holding `download_dir` must keep,
    /// whatever the budget says: below it the GC evicts until 1.5× this is
    /// free. 0 turns the floor off.
    #[serde(default = "default_min_free_gb")]
    pub min_free_gb: u64,
    /// Files in `download_dir` no torrent references (and untouched for
    /// `orphan_min_age_hours`) are only logged unless this is on.
    #[serde(default)]
    pub delete_orphan_files: bool,
    #[serde(default = "default_orphan_min_age_hours")]
    pub orphan_min_age_hours: u64,
    /// Chunk requests kept outstanding per peer (librqbit's default, 128,
    /// when unset). A piece needed after a seek is requested only behind
    /// those, so a smaller window answers seeks sooner, at some throughput
    /// cost on fast peers.
    #[serde(default)]
    pub peer_request_window: Option<usize>,
}

impl StorageConfig {
    /// `max_storage_gb` in bytes (GiB).
    #[must_use]
    pub fn max_storage_bytes(&self) -> u64 {
        self.max_storage_gb.saturating_mul(1 << 30)
    }

    /// `min_free_gb` in bytes (GiB).
    #[must_use]
    pub fn min_free_bytes(&self) -> u64 {
        self.min_free_gb.saturating_mul(1 << 30)
    }
}

fn default_max_storage() -> u64 {
    500
}
fn default_cleanup_threshold() -> u8 {
    90
}
fn default_cleanup_target() -> u8 {
    75
}
fn default_torrent_port() -> u16 {
    45100
}
fn default_min_free_gb() -> u64 {
    10
}
fn default_orphan_min_age_hours() -> u64 {
    24
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthConfig {
    pub jwt_secret: String,
    #[serde(default = "default_access_ttl")]
    pub access_ttl_secs: i64,
    #[serde(default = "default_refresh_ttl")]
    pub refresh_ttl_secs: i64,
    /// Refresh-token lifetime for device-paired sessions (Android TV).
    /// Much longer than the browser default: a TV is a trusted appliance on
    /// the household LAN, the token is revocable from the account UI, and a
    /// living-room device that 401s with a useless "Retry" is a terrible UX.
    /// The window is SLIDING — every refresh re-issues the full TTL — so a
    /// TV in regular use never expires; only one left off longer than this
    /// whole window needs re-pairing.
    #[serde(default = "default_device_refresh_ttl")]
    pub device_refresh_ttl_secs: i64,
    #[serde(default = "default_invite_ttl")]
    pub invitation_ttl_secs: i64,
    /// `Secure` attribute on session cookies (cookie withheld over plain HTTP).
    /// `None` (default) derives it from `server.public_url`: behind TLS (https)
    /// → secure, plain-http dev (localhost) → not, so dev login keeps working.
    /// Set explicitly to force either way. See [`AppConfig::cookie_secure`].
    #[serde(default)]
    pub cookie_secure: Option<bool>,
    #[serde(default)]
    pub bootstrap_admin: Option<BootstrapAdmin>,
}

fn default_access_ttl() -> i64 {
    // Streaming sessions routinely exceed the old 15 min default — the
    // player would suddenly 401 mid-movie. 1 hour is a sane compromise:
    // long enough for a typical viewing session, short enough that a
    // stolen cookie has limited reach.
    3600 // 1 hour
}
fn default_refresh_ttl() -> i64 {
    7 * 24 * 3600
}
fn default_device_refresh_ttl() -> i64 {
    365 * 24 * 3600 // 1 year, sliding
}
fn default_invite_ttl() -> i64 {
    7 * 24 * 3600
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootstrapAdmin {
    pub email: String,
    pub password: String,
}

/// Raw provider config: `kind` selects the implementation factory,
/// remaining fields are forwarded to it as a free-form map.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderEntry {
    pub id: String,
    pub kind: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(flatten)]
    pub fields: HashMap<String, toml::Value>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProvidersConfig {
    #[serde(default, rename = "providers")]
    pub providers: Vec<ProviderEntry>,
}

/// Bytes of HMAC key below which `auth.jwt_secret` is flagged at boot.
pub const MIN_JWT_SECRET_BYTES: usize = 32;
/// The `jwt_secret` of `config/config.toml.example`.
const EXAMPLE_JWT_SECRET: &str = "change-me-in-production";

impl AppConfig {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        if !path.exists() {
            return Err(ConfigError::NotFound(path.to_path_buf()));
        }
        let cfg: Self = Figment::new()
            .merge(Toml::file(path))
            .merge(Env::prefixed("IRIS_").split("__"))
            .extract()
            .map_err(Box::new)?;
        Ok(cfg)
    }

    /// What's wrong with `auth.jwt_secret`, if anything: anyone who knows or
    /// guesses it mints sessions for every account. `Err` refuses to start:
    /// empty (nothing can sign with it), or the placeholder from the example
    /// config on a server that isn't local. `Ok(Some(_))` is a warning: shorter than
    /// [`MIN_JWT_SECRET_BYTES`], or the placeholder on a local dev server.
    pub fn jwt_secret_problem(&self) -> Result<Option<String>, String> {
        let secret = self.auth.jwt_secret.trim();
        let url = self.server.public_url.trim();
        let local = ["http://localhost", "http://127.0.0.1", "http://[::1]"]
            .iter()
            .any(|p| url.starts_with(p));
        let placeholder = secret.is_empty() || secret == EXAMPLE_JWT_SECRET;
        if secret.is_empty() || (placeholder && !local) {
            return Err(format!(
                "auth.jwt_secret is {}: set a random secret of at least {MIN_JWT_SECRET_BYTES} bytes \
                 (e.g. `openssl rand -base64 48`); changing it signs every session out",
                if secret.is_empty() {
                    "empty"
                } else {
                    "the example placeholder"
                }
            ));
        }
        Ok((placeholder || secret.len() < MIN_JWT_SECRET_BYTES).then(|| {
            format!(
                "auth.jwt_secret is {} bytes; use a random one of at least {MIN_JWT_SECRET_BYTES} \
                 (e.g. `openssl rand -base64 48`); changing it signs every session out",
                secret.len()
            )
        }))
    }

    /// Whether session cookies get the `Secure` attribute. Explicit
    /// `auth.cookie_secure` wins; otherwise inferred from the public URL scheme
    /// (`https://` → secure). Keeps dev (`http://localhost`) working with no
    /// config, and turns Secure on automatically once deployed behind TLS.
    pub fn cookie_secure(&self) -> bool {
        self.auth
            .cookie_secure
            .unwrap_or_else(|| self.server.public_url.trim_start().starts_with("https://"))
    }

    pub fn load_providers(&self, fallback: Option<&Path>) -> Result<ProvidersConfig, ConfigError> {
        let path = self
            .providers_file
            .clone()
            .or_else(|| fallback.map(Path::to_path_buf));
        let Some(path) = path else {
            return Ok(ProvidersConfig::default());
        };
        if !path.exists() {
            return Ok(ProvidersConfig::default());
        }
        let raw = std::fs::read_to_string(&path)?;
        let parsed: ProvidersConfig = toml::from_str(&raw)
            .map_err(|e| ConfigError::Parse(Box::new(figment::Error::from(e.to_string()))))?;
        Ok(parsed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_secret(public_url: &str, secret: &str) -> AppConfig {
        toml::from_str(&format!(
            "[server]\npublic_url = \"{public_url}\"\n[storage]\ndata_dir = \"d\"\ndownload_dir = \"d/dl\"\n[auth]\njwt_secret = \"{secret}\"\n"
        ))
        .unwrap()
    }

    #[test]
    fn a_weak_jwt_secret_warns_a_placeholder_refuses_outside_dev_and_an_empty_one_always() {
        let strong = "k".repeat(48);
        assert_eq!(
            with_secret("https://iris.example", &strong).jwt_secret_problem(),
            Ok(None)
        );
        assert!(matches!(
            with_secret("https://iris.example", "short").jwt_secret_problem(),
            Ok(Some(w)) if w.contains("5 bytes")
        ));
        for refused in ["", "change-me-in-production"] {
            assert!(
                with_secret("https://iris.example", refused)
                    .jwt_secret_problem()
                    .is_err(),
                "{refused:?}"
            );
        }
        assert!(matches!(
            with_secret("http://localhost:8080", "change-me-in-production").jwt_secret_problem(),
            Ok(Some(_))
        ));
        assert!(
            with_secret("http://localhost:8080", "  ")
                .jwt_secret_problem()
                .is_err()
        );
    }
}
