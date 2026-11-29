//! ZXX CLUB — francophone general private tracker.
//!
//! Search & latest go through its Torznab endpoint, delegated to
//! [`TorznabProvider`]: `t=search` / `t=movie` / `t=tvsearch` honor `q`
//! (separator-normalized), tvsearch honors `season` / `ep`, `limit` /
//! `offset` page up to 100.
//!
//! The API key opens `/api/torznab` and nothing else: every other `/api/`
//! route answers 401 to it and the release pages (`/publications/{id}/`)
//! sit behind a site login guarded by a Turnstile challenge, which a
//! headless client cannot pass. So `details()` is the feed snapshot. The
//! feed's `<description>` is the work's TMDB title, not a synopsis, and is
//! left out.
//!
//! The `<guid>` is `zxx:<id>:<infohash>`, so `resolve()` is restart-safe: a
//! grab whose link-cache entry is gone rebuilds `?t=get&id=<id>`.
//!
//! Config:
//! ```toml
//! [[providers]]
//! id = "zxx"
//! kind = "zxx"
//! enabled = true
//! base_url = "https://zxxclub.com"
//! api_path = "/api/torznab"
//! api_key_env = "ZXX_API_KEY"
//! ```

use std::sync::Arc;

use async_trait::async_trait;
use iris_config::ProviderEntry;
use iris_core::Error;
use iris_core::Result;
use iris_core::search::{
    MediaKind, ProviderCapabilities, ProviderPage, SearchQuery, TorrentDetails, TorrentSource,
};
use url::Url;

use crate::SearchProvider;
use crate::torznab::TorznabProvider;
use crate::util::field_or_env;

pub struct Zxx {
    id: String,
    api_key: String,
    torznab: Arc<TorznabProvider>,
}

impl Zxx {
    pub fn from_config(entry: &ProviderEntry) -> Result<Arc<Self>> {
        Ok(Arc::new(Self {
            id: entry.id.clone(),
            api_key: field_or_env(entry, "api_key")?,
            torznab: TorznabProvider::from_config(entry)?,
        }))
    }

    fn download_url(&self, torrent_id: &str) -> Result<Url> {
        let mut url = self.torznab.api_url()?;
        url.query_pairs_mut()
            .append_pair("t", "get")
            .append_pair("id", torrent_id)
            .append_pair("apikey", &self.api_key);
        Ok(url)
    }
}

/// `zxx:<id>:<infohash>` → the numeric id; any other shape is not turned
/// into a download request.
fn torrent_id(external_id: &str) -> Option<&str> {
    let mut parts = external_id.split(':');
    let (Some("zxx"), Some(id), Some(hash), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    let numeric = !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
    let is_hash = hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit());
    (numeric && is_hash).then_some(id)
}

#[async_trait]
impl SearchProvider for Zxx {
    fn id(&self) -> &str {
        &self.id
    }

    fn http(&self) -> &reqwest::Client {
        self.torznab.http()
    }

    fn capabilities(&self) -> ProviderCapabilities {
        self.torznab.capabilities()
    }

    async fn search(&self, q: &SearchQuery) -> Result<ProviderPage> {
        self.torznab.search(q).await
    }

    async fn latest(&self, kind: Option<MediaKind>, page: u32) -> Result<ProviderPage> {
        self.torznab.latest(kind, page).await
    }

    async fn resolve(&self, external_id: &str) -> Result<TorrentSource> {
        let cached = self.torznab.resolve(external_id).await;
        let (Err(Error::Provider(_)), Some(id)) = (&cached, torrent_id(external_id)) else {
            return cached;
        };
        self.torznab
            .cache_download_url(external_id.to_string(), self.download_url(id)?.into())
            .await;
        self.torznab.resolve(external_id).await
    }

    async fn details(&self, external_id: &str) -> Result<Option<TorrentDetails>> {
        Ok(self.torznab.details(external_id).await?.map(|mut d| {
            d.description = None;
            d
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUID: &str = "zxx:22484:6c4f1de6000cb6e3db130f22bbe58c93ad2499d1";

    fn entry(key: &str) -> ProviderEntry {
        toml::from_str(&format!(
            "id = \"zxx\"\nkind = \"zxx\"\nbase_url = \"https://zxxclub.com\"\n\
             api_path = \"/api/torznab\"\n{key}\n"
        ))
        .unwrap()
    }

    #[test]
    fn torrent_id_comes_from_the_guid() {
        assert_eq!(torrent_id(GUID), Some("22484"));
        assert_eq!(torrent_id("22484"), None);
        assert_eq!(torrent_id("zxx:22484"), None);
        assert_eq!(torrent_id("zxx:22484:nothex"), None);
        assert_eq!(torrent_id(&format!("{GUID}:more")), None);
        assert_eq!(
            torrent_id("zxx:1&t=caps:6c4f1de6000cb6e3db130f22bbe58c93ad2499d1"),
            None
        );
        assert_eq!(
            torrent_id("other:22484:6c4f1de6000cb6e3db130f22bbe58c93ad2499d1"),
            None
        );
    }

    #[test]
    fn download_url_is_the_feeds_own_link() {
        let p = Zxx::from_config(&entry("api_key = \"KEY\"")).unwrap();
        assert_eq!(
            p.download_url("22484").unwrap().as_str(),
            "https://zxxclub.com/api/torznab?t=get&id=22484&apikey=KEY"
        );
    }

    /// `ZXX_API_KEY=… cargo test -p iris-providers zxx_live -- --ignored`.
    #[tokio::test]
    #[ignore = "hits the live ZXX CLUB API, needs ZXX_API_KEY"]
    async fn zxx_live_search_details_and_cold_resolve() {
        let entry = entry("api_key_env = \"ZXX_API_KEY\"");
        let p = Zxx::from_config(&entry).expect("provider builds");
        let page = p
            .search(&SearchQuery {
                q: "dune".into(),
                page: Some(1),
                kind: Some(MediaKind::Movie),
                ..SearchQuery::default()
            })
            .await
            .expect("search succeeds");
        let first = page.results.first().expect("dune has results");
        assert!(
            torrent_id(&first.external_id).is_some(),
            "{}",
            first.external_id
        );
        assert_eq!(first.kind, Some(MediaKind::Movie));
        assert!(first.infohash.is_some() && first.tmdb_id.is_some());
        let d = p
            .details(&first.external_id)
            .await
            .unwrap()
            .expect("details");
        assert_eq!(d.title, first.title);
        assert!(d.description.is_none() && d.file_size_bytes.is_some());

        let tv = p
            .search(&SearchQuery {
                q: "star wars rebels S02".into(),
                parsed_title: Some("star wars rebels".into()),
                season: Some(2),
                ..SearchQuery::default()
            })
            .await
            .expect("tv search succeeds");
        assert!(tv.results.iter().all(|r| r.kind == Some(MediaKind::Tv)));
        assert!(!tv.results.is_empty(), "the S02 pack is found");

        // A fresh instance has an empty link cache: resolve must rebuild
        // the download URL from the id alone.
        let cold = Zxx::from_config(&entry).unwrap();
        match cold
            .resolve(&first.external_id)
            .await
            .expect("cold resolve")
        {
            TorrentSource::TorrentFile(b) => assert_eq!(b.first(), Some(&b'd')),
            TorrentSource::Magnet(m) => panic!("expected .torrent, got {m}"),
        }
    }
}
