//! `AvistaZ` network — `AvistaZ` (Asian films and series) and `CinemaZ`
//! (world and arthouse cinema) run the same codebase and the same API.
//!
//! No Torznab: the sites expose the JSON API they built for Jackett,
//! `/api/v1/jackett`. Contract taken from Prowlarr's `AvistazBase`:
//!
//! - `POST /auth` (form `username`, `password`, `pid`) answers a bearer
//!   token; a `401` / `412` on a later call means it expired.
//! - `GET /torrents?in=1&type=<0|1|2>&limit=50&page=N&search=…` — `type` 1
//!   is movies, 2 series; a `404` is "no result", not an error.
//! - One API call every [`MIN_INTERVAL`], auth included. The network counts
//!   and answers `429` past it, so every call waits its turn in [`Pacer`].
//!
//! There is no detail endpoint: `details()` is the search row (audio and
//! subtitle languages, quality, files, snatches), kept from the last search.
//! Same for `resolve()`: the row's `download` link is signed for the account
//! and cannot be rebuilt from the id.
//!
//! Config (the PID is on the account's profile page):
//! ```toml
//! [[providers]]
//! id = "avistaz"
//! kind = "avistaz"
//! enabled = true
//! base_url = "https://avistaz.to"
//! username_env = "AVISTAZ_USERNAME"
//! password_env = "AVISTAZ_PASSWORD"
//! pid_env = "AVISTAZ_PID"
//! ```

use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use iris_config::ProviderEntry;
use iris_core::Error;
use iris_core::Result;
use iris_core::search::{
    AudioInfo, DescriptionFormat, MediaInfoSummary, MediaKind, ProviderCapabilities, ProviderPage,
    SearchQuery, SearchResult, SubInfo, TorrentDetails, TorrentSource,
};
use reqwest::header::{ACCEPT, HeaderMap, HeaderValue, USER_AGENT};
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use tokio::sync::Mutex;
use tokio::time::Instant;
use url::Url;

use crate::SearchProvider;
use crate::cache::FifoCache;
use crate::login_gate::{LoginFailure, LoginGate, SessionGeneration};
use crate::util::{DEFAULT_USER_AGENT, base_url, extract_year, field_or_env, scene_query};

/// Prowlarr's figure for the network (6.1 s between two requests).
const MIN_INTERVAL: Duration = Duration::from_millis(6100);
const PAGE_SIZE: u32 = 50;

/// Serializes the API calls, [`MIN_INTERVAL`] apart. A caller dropped while
/// it waits (the registry's search deadline) never took its turn.
struct Pacer {
    interval: Duration,
    last: Mutex<Option<Instant>>,
}

impl Pacer {
    fn new(interval: Duration) -> Self {
        Self {
            interval,
            last: Mutex::new(None),
        }
    }

    async fn turn(&self) {
        let mut last = self.last.lock().await;
        if let Some(at) = *last {
            tokio::time::sleep_until(at + self.interval).await;
        }
        *last = Some(Instant::now());
    }
}

pub struct Avistaz {
    id: String,
    base_url: Url,
    username: String,
    password: String,
    pid: String,
    http: Client,
    login_gate: LoginGate,
    token: RwLock<Option<String>>,
    pacer: Pacer,
    /// `external_id` -> the row's signed `.torrent` link.
    link_cache: Mutex<FifoCache<String>>,
    /// `external_id` -> the row as details.
    details_cache: Mutex<FifoCache<TorrentDetails>>,
}

impl Avistaz {
    pub fn from_config(entry: &ProviderEntry) -> Result<Arc<Self>> {
        let base_url = base_url(entry, "avistaz")?;
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(DEFAULT_USER_AGENT));
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        let http = crate::tls::client_builder()
            .default_headers(headers)
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| Error::Provider(format!("avistaz http client: {e}")))?;

        Ok(Arc::new(Self {
            id: entry.id.clone(),
            base_url,
            username: field_or_env(entry, "username")?,
            password: field_or_env(entry, "password")?,
            pid: field_or_env(entry, "pid")?.trim().to_string(),
            http,
            login_gate: LoginGate::new(),
            token: RwLock::new(None),
            pacer: Pacer::new(MIN_INTERVAL),
            link_cache: Mutex::new(FifoCache::new()),
            details_cache: Mutex::new(FifoCache::new()),
        }))
    }

    fn api_url(&self, route: &str) -> Result<Url> {
        self.base_url
            .join(&format!("/api/v1/jackett/{route}"))
            .map_err(|e| Error::Provider(format!("avistaz `{}` api url: {e}", self.id)))
    }

    fn token(&self) -> Option<String> {
        self.token
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    async fn login(&self) -> std::result::Result<(), LoginFailure> {
        let url = self.api_url("auth").map_err(LoginFailure::Rejected)?;
        self.pacer.turn().await;
        let res = self
            .http
            .post(url)
            .form(&[
                ("username", self.username.as_str()),
                ("password", self.password.as_str()),
                ("pid", self.pid.as_str()),
            ])
            .send()
            .await
            .map_err(|e| LoginFailure::Transient(crate::util::http_error("avistaz login", e)))?;
        let status = res.status();
        let body: AuthRaw = res.json().await.unwrap_or_default();
        if !status.is_success() {
            let said = body.message.unwrap_or_default();
            return Err(LoginFailure::by_status(
                status,
                Error::Provider(format!(
                    "avistaz `{}` login failed: HTTP {status} {said}",
                    self.id
                )),
            ));
        }
        let Some(token) = body.token.filter(|t| !t.is_empty()) else {
            return Err(LoginFailure::Transient(Error::Provider(format!(
                "avistaz `{}` login answered no token",
                self.id
            ))));
        };
        *self.token.write().unwrap_or_else(PoisonError::into_inner) = Some(token);
        Ok(())
    }

    async fn ensure_login(&self) -> Result<(SessionGeneration, String)> {
        let session = self.login_gate.ensure(|| self.login()).await?;
        let token = self.token().ok_or_else(|| {
            Error::Provider(format!("avistaz `{}`: logged in without a token", self.id))
        })?;
        Ok((session, token))
    }

    /// One page of `/torrents`. `None` is the API's `404`: nothing matches.
    async fn list(&self, qs: &[(&'static str, String)]) -> Result<Option<ListRaw>> {
        let url = self.api_url("torrents")?;
        let mut retried = false;
        loop {
            let (session, token) = self.ensure_login().await?;
            self.pacer.turn().await;
            let res = self
                .http
                .get(url.clone())
                .query(qs)
                .bearer_auth(token)
                .send()
                .await
                .map_err(|e| crate::util::http_error("avistaz request", e))?;
            let res = crate::util::check_rate_limit("avistaz", res)?;
            let status = res.status();
            if status == StatusCode::NOT_FOUND {
                return Ok(None);
            }
            if matches!(
                status,
                StatusCode::UNAUTHORIZED | StatusCode::PRECONDITION_FAILED
            ) && !retried
            {
                retried = true;
                self.login_gate.invalidate(session).await;
                continue;
            }
            let body = res
                .bytes()
                .await
                .map_err(|e| crate::util::http_error("avistaz body", e))?;
            if !status.is_success() {
                return Err(Error::Provider(format!(
                    "avistaz `{}`: HTTP {status} — {}",
                    self.id,
                    crate::util::body_preview(&body),
                )));
            }
            return serde_json::from_slice(&body).map(Some).map_err(|e| {
                Error::Provider(format!(
                    "avistaz `{}` decode: {e} — {}",
                    self.id,
                    crate::util::body_preview(&body),
                ))
            });
        }
    }

    async fn page(
        &self,
        kind: Option<MediaKind>,
        search: String,
        page: u32,
    ) -> Result<ProviderPage> {
        let page = page.max(1);
        let qs = [
            ("in", "1".to_string()),
            ("type", type_param(kind).to_string()),
            ("limit", PAGE_SIZE.to_string()),
            ("page", page.to_string()),
            ("search", search),
        ];
        let Some(list) = self.list(&qs).await? else {
            return Ok(ProviderPage {
                results: Vec::new(),
                current_page: page,
                limit: PAGE_SIZE,
                total_count: Some(0),
                total_pages: Some(0),
            });
        };

        let mut results = Vec::with_capacity(list.data.len());
        let mut links = self.link_cache.lock().await;
        let mut details = self.details_cache.lock().await;
        for row in list.data {
            let Some((result, detail)) = row.into_result(&self.id) else {
                continue;
            };
            if let Some(url) = &result.download_url {
                links.put(result.external_id.clone(), url.clone());
            }
            details.put(result.external_id.clone(), detail);
            results.push(result);
        }
        Ok(ProviderPage {
            results,
            current_page: page,
            limit: PAGE_SIZE,
            total_count: list.total,
            total_pages: list.last_page,
        })
    }
}

fn type_param(kind: Option<MediaKind>) -> &'static str {
    match kind {
        Some(MediaKind::Movie) => "1",
        Some(MediaKind::Tv) => "2",
        None => "0",
    }
}

#[async_trait]
impl SearchProvider for Avistaz {
    fn id(&self) -> &str {
        &self.id
    }

    fn http(&self) -> &reqwest::Client {
        &self.http
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            returns_magnet: false,
            returns_torrent_file: true,
            returns_infohash: true,
        }
    }

    async fn search(&self, q: &SearchQuery) -> Result<ProviderPage> {
        let kind = q.kind.or(q.season.map(|_| MediaKind::Tv));
        self.page(kind, scene_query(q).trim().to_string(), q.page.unwrap_or(1))
            .await
    }

    async fn latest(&self, kind: Option<MediaKind>, page: u32) -> Result<ProviderPage> {
        self.page(kind, String::new(), page).await
    }

    async fn resolve(&self, external_id: &str) -> Result<TorrentSource> {
        let url = self
            .link_cache
            .lock()
            .await
            .get(external_id)
            .ok_or_else(|| {
                Error::Provider(format!(
                    "avistaz `{}`: no download URL cached for `{external_id}` — \
                     search this tracker again to refresh the link",
                    self.id
                ))
            })?;
        self.fetch_source(&url).await
    }

    async fn details(&self, external_id: &str) -> Result<Option<TorrentDetails>> {
        Ok(self.details_cache.lock().await.get(external_id))
    }
}

#[derive(Debug, Default, Deserialize)]
struct AuthRaw {
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

/// Laravel paginator around the rows.
#[derive(Debug, Deserialize)]
struct ListRaw {
    #[serde(default)]
    data: Vec<RowRaw>,
    #[serde(default)]
    total: Option<u64>,
    #[serde(default)]
    last_page: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct RowRaw {
    #[serde(default)]
    id: Option<u64>,
    #[serde(default)]
    download: Option<String>,
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    info_hash: Option<String>,
    #[serde(default)]
    file_name: Option<String>,
    #[serde(default)]
    file_size: Option<u64>,
    #[serde(default)]
    file_count: Option<u32>,
    #[serde(default)]
    seed: Option<u32>,
    #[serde(default)]
    leech: Option<u32>,
    #[serde(default)]
    completed: Option<u64>,
    #[serde(default)]
    download_multiply: Option<f64>,
    #[serde(default)]
    video_quality: Option<String>,
    #[serde(default)]
    rip_type: Option<String>,
    #[serde(default)]
    movie_tv: Option<MovieTvRaw>,
    #[serde(default)]
    audio: Option<Vec<LanguageRaw>>,
    #[serde(default)]
    subtitle: Option<Vec<LanguageRaw>>,
    #[serde(default)]
    created_at_iso: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MovieTvRaw {
    /// A string in the captures; a number is read too.
    #[serde(default)]
    tmdb: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct LanguageRaw {
    #[serde(default)]
    language: Option<String>,
}

fn languages(list: Option<Vec<LanguageRaw>>) -> Vec<String> {
    list.unwrap_or_default()
        .into_iter()
        .filter_map(|l| l.language)
        .filter(|l| !l.trim().is_empty())
        .collect()
}

/// The row's audio and subtitle languages, the only media facts it has.
fn media_info(audio: Vec<String>, subtitles: Vec<String>) -> Option<MediaInfoSummary> {
    (!audio.is_empty() || !subtitles.is_empty()).then(|| MediaInfoSummary {
        video: None,
        audio: audio
            .into_iter()
            .map(|lang| AudioInfo {
                lang: Some(lang),
                codec: None,
                channels: None,
                bitrate_kbps: None,
                title: None,
                default: false,
                commercial_name: None,
            })
            .collect(),
        subtitles: subtitles
            .into_iter()
            .map(|lang| SubInfo {
                lang: Some(lang),
                format: None,
                title: None,
                default: false,
                forced: false,
            })
            .collect(),
    })
}

impl RowRaw {
    /// The row as a search result and as the details served for it. A row
    /// with no id or no name cannot be shown, let alone grabbed.
    fn into_result(self, provider_id: &str) -> Option<(SearchResult, TorrentDetails)> {
        let external_id = self.id?.to_string();
        let title = self.file_name.filter(|t| !t.trim().is_empty())?;
        let kind = match self.kind.as_deref().map(str::to_ascii_uppercase).as_deref() {
            Some("MOVIE") => Some(MediaKind::Movie),
            Some("TV-SHOW") => Some(MediaKind::Tv),
            _ => None,
        };
        let tmdb_id = self.movie_tv.and_then(|m| match m.tmdb {
            serde_json::Value::String(s) => s.trim().parse().ok(),
            serde_json::Value::Number(n) => n.as_u64(),
            _ => None,
        });
        let uploaded_at = self
            .created_at_iso
            .as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.with_timezone(&chrono::Utc));
        let freeleech = self.download_multiply == Some(0.0);
        let tags: Vec<String> = [self.video_quality, self.rip_type]
            .into_iter()
            .flatten()
            .filter(|t| !t.trim().is_empty())
            .collect();
        let audio = languages(self.audio);
        let subtitles = languages(self.subtitle);
        let spoken: Vec<String> = audio.iter().map(|l| l.to_ascii_lowercase()).collect();
        let language = crate::torznab::language_hint(&spoken).map(str::to_string);

        let media_info = media_info(audio, subtitles);

        let details = TorrentDetails {
            provider_id: provider_id.to_string(),
            external_id: external_id.clone(),
            title: title.clone(),
            description: None,
            description_format: DescriptionFormat::Plain,
            nfo: None,
            media_info,
            tags: tags.clone(),
            category: self.kind.clone(),
            uploader: None,
            uploaded_at,
            age: None,
            seeders: self.seed,
            leechers: self.leech,
            times_completed: self.completed,
            views: None,
            freeleech,
            exclusive: false,
            file_count: self.file_count,
            file_size_bytes: self.file_size,
        };
        let result = SearchResult {
            provider_id: provider_id.to_string(),
            external_id,
            year: extract_year(&title),
            title,
            size_bytes: self.file_size,
            seeders: self.seed,
            leechers: self.leech,
            infohash: self
                .info_hash
                .as_deref()
                .and_then(crate::util::normalize_infohash),
            magnet: None,
            category: self.kind,
            tags,
            freeleech,
            uploader: None,
            uploaded_at,
            tmdb_id,
            kind,
            poster_url: None,
            title_match: None,
            already_in_library: false,
            library_infohash: None,
            library_file_idx: None,
            language,
            language_tag: None,
            codec: None,
            download_url: self.download.filter(|u| !u.is_empty()),
            parsed_season: None,
            parsed_episode: None,
        };
        Some((result, details))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One row of Prowlarr's `Avistaz/recentfeed.json` capture (subtitle
    /// list trimmed, the redacted download link given a shape), plus rows
    /// that exercise the edges.
    const PAGE: &str = r#"{
        "current_page": 1,
        "data": [
            {
                "id": 187240,
                "url": "https://avistaz.to/torrent/187240-japan-sinks-people-of-hope-2021-s01e05-720p-nf-web-dl-ddp20-x264-seikel",
                "download": "https://avistaz.to/rss/download/SLUG/KEY.torrent",
                "type_id": 2,
                "type": "TV-Show",
                "info_hash": "a879261d35b574c3ea5ff7afff55042d70d51bf2",
                "file_name": "JAPAN SINKS: People of Hope 2021 S01E05 720p NF WEB-DL DDP2.0 x264-SEIKEL",
                "file_size": 935127615,
                "file_count": 1,
                "seed": 20,
                "leech": 0,
                "completed": 23,
                "downloaded": 33,
                "upload_multiply": 1,
                "download_multiply": 1,
                "adult": false,
                "video_quality_id": 2,
                "video_quality": "720p",
                "rip_type_id": 12,
                "rip_type": "WEB-DL",
                "movie_tv": {"imdb": "tt15569106", "tmdb": "135144", "tvdb": "410548", "title": "JAPAN SINKS: People of Hope", "tv_season": 1, "tv_episode": 5},
                "audio": [{"id": 79, "language": "Japanese"}],
                "subtitle": [{"id": 45, "language": "English"}, {"id": 52, "language": "French"}],
                "music_type": null,
                "created_at": "2021-11-14 23:26:21",
                "created_at_iso": "2021-11-14T23:26:21+02:00"
            },
            {
                "id": 2,
                "download": "https://avistaz.to/rss/download/SLUG2/KEY.torrent",
                "type": "Movie",
                "file_name": "Some Film 2019 1080p BluRay x264-GRP",
                "download_multiply": 0,
                "movie_tv": {"tmdb": 496243},
                "audio": [{"id": 1, "language": "Korean"}, {"id": 45, "language": "English"}]
            },
            {"id": 3, "type": "Music", "file_name": "An Album 2020 FLAC", "movie_tv": null, "audio": null},
            {"id": 4, "type": "Movie"}
        ],
        "last_page": 314,
        "per_page": 50,
        "total": 31393
    }"#;

    fn rows() -> Vec<(SearchResult, TorrentDetails)> {
        let list: ListRaw = serde_json::from_str(PAGE).expect("parse");
        assert_eq!((list.total, list.last_page), (Some(31393), Some(314)));
        list.data
            .into_iter()
            .filter_map(|r| r.into_result("avistaz"))
            .collect()
    }

    #[test]
    fn a_row_becomes_a_result_and_its_details() {
        let rows = rows();
        assert_eq!(rows.len(), 3, "the nameless row is dropped");
        let (r, d) = &rows[0];
        assert_eq!(r.external_id, "187240");
        assert!(r.title.starts_with("JAPAN SINKS"));
        assert_eq!(r.kind, Some(MediaKind::Tv));
        assert_eq!(r.year, Some(2021));
        assert_eq!(r.tmdb_id, Some(135_144));
        assert_eq!(r.size_bytes, Some(935_127_615));
        assert_eq!((r.seeders, r.leechers), (Some(20), Some(0)));
        assert_eq!(
            r.infohash.as_deref(),
            Some("a879261d35b574c3ea5ff7afff55042d70d51bf2")
        );
        assert_eq!(
            r.download_url.as_deref(),
            Some("https://avistaz.to/rss/download/SLUG/KEY.torrent")
        );
        assert!(!r.freeleech);
        assert_eq!(r.language, None, "one audio track that is neither");
        assert_eq!(r.tags, ["720p", "WEB-DL"]);
        assert_eq!(
            r.uploaded_at.unwrap().to_rfc3339(),
            "2021-11-14T21:26:21+00:00"
        );

        assert_eq!(d.external_id, "187240");
        assert_eq!(d.times_completed, Some(23));
        assert_eq!(d.file_count, Some(1));
        assert_eq!(d.category.as_deref(), Some("TV-Show"));
        let info = d.media_info.as_ref().expect("languages");
        assert_eq!(info.audio[0].lang.as_deref(), Some("Japanese"));
        let subs: Vec<_> = info
            .subtitles
            .iter()
            .filter_map(|s| s.lang.as_deref())
            .collect();
        assert_eq!(subs, ["English", "French"]);
    }

    #[test]
    fn sparse_rows_still_read() {
        let rows = rows();
        let (film, _) = &rows[1];
        assert_eq!(film.kind, Some(MediaKind::Movie));
        assert_eq!(film.tmdb_id, Some(496_243), "a numeric tmdb id is read");
        assert!(film.freeleech);
        assert_eq!(film.language.as_deref(), Some("multi"));
        assert_eq!(film.infohash, None);

        let (music, details) = &rows[2];
        assert_eq!(music.kind, None);
        assert_eq!(music.download_url, None);
        assert!(details.media_info.is_none());
    }

    #[test]
    fn kind_maps_to_the_type_param() {
        assert_eq!(type_param(Some(MediaKind::Movie)), "1");
        assert_eq!(type_param(Some(MediaKind::Tv)), "2");
        assert_eq!(type_param(None), "0");
    }

    #[tokio::test(start_paused = true)]
    async fn calls_are_spaced_by_the_interval() {
        let pacer = Pacer::new(MIN_INTERVAL);
        let start = Instant::now();
        pacer.turn().await;
        assert_eq!(
            start.elapsed(),
            Duration::ZERO,
            "the first call goes at once"
        );
        pacer.turn().await;
        assert_eq!(start.elapsed(), MIN_INTERVAL);
        tokio::time::advance(MIN_INTERVAL * 2).await;
        let idle = Instant::now();
        pacer.turn().await;
        assert_eq!(
            idle.elapsed(),
            Duration::ZERO,
            "an idle pacer does not wait"
        );
    }

    #[tokio::test]
    async fn an_unknown_id_is_not_resolved() {
        let entry: ProviderEntry = toml::from_str(
            "id = \"avistaz\"\nkind = \"avistaz\"\nbase_url = \"http://127.0.0.1:1\"\n\
             username = \"u\"\npassword = \"p\"\npid = \" abc \"\n",
        )
        .unwrap();
        let p = Avistaz::from_config(&entry).unwrap();
        assert_eq!(p.pid, "abc");
        assert!(p.resolve("187240").await.is_err());
        assert!(p.details("187240").await.unwrap().is_none());
    }

    /// Three paced API calls and one `.torrent` download against a live site.
    async fn live(base_url: &str, env: &str) {
        let entry: ProviderEntry = toml::from_str(&format!(
            "id = \"live\"\nkind = \"avistaz\"\nbase_url = \"{base_url}\"\n\
             username_env = \"{env}_USERNAME\"\npassword_env = \"{env}_PASSWORD\"\n\
             pid_env = \"{env}_PID\"\n"
        ))
        .unwrap();
        let p = Avistaz::from_config(&entry).expect("provider builds");
        let page = p
            .search(&SearchQuery {
                q: "parasite".into(),
                kind: Some(MediaKind::Movie),
                ..SearchQuery::default()
            })
            .await
            .expect("search succeeds");
        let first = page.results.first().expect("parasite has results");
        assert_eq!(first.kind, Some(MediaKind::Movie));
        let d = p
            .details(&first.external_id)
            .await
            .unwrap()
            .expect("details");
        assert_eq!(d.title, first.title);
        let latest = p.latest(Some(MediaKind::Tv), 1).await.expect("latest");
        assert!(!latest.results.is_empty());
        match p.resolve(&first.external_id).await.expect("resolve") {
            TorrentSource::TorrentFile(b) => assert_eq!(b.first(), Some(&b'd')),
            TorrentSource::Magnet(m) => panic!("expected .torrent, got {m}"),
        }
    }

    /// `AVISTAZ_USERNAME=… AVISTAZ_PASSWORD=… AVISTAZ_PID=… cargo test -p
    /// iris-providers avistaz_live -- --ignored`.
    #[tokio::test]
    #[ignore = "hits the live AvistaZ API, needs AVISTAZ_USERNAME / _PASSWORD / _PID"]
    async fn avistaz_live() {
        live("https://avistaz.to", "AVISTAZ").await;
    }

    #[tokio::test]
    #[ignore = "hits the live CinemaZ API, needs CINEMAZ_USERNAME / _PASSWORD / _PID"]
    async fn cinemaz_live() {
        live("https://cinemaz.to", "CINEMAZ").await;
    }
}
