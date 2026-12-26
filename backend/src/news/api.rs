//! News HTTP routes and refresh orchestration.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use chrono::Utc;
use serde::Deserialize;
use tokio::sync::Mutex;
use tracing::warn;

use super::archive::{NewsArchive, NewsArchiveIndex};
use super::cache::NewsCache;
use super::feed::{build_atom, build_rss};
use super::fetch::NewsFetcher;
use super::types::{NewsFeed, NewsFeeds, NewsResponse};

const DEFAULT_CACHE_TTL_SECS: u64 = 86_400;
/// Minimum gap between live scrape attempts, so failures never relaunch Tor/Chromium per request.
const REFRESH_RETRY_AFTER: Duration = Duration::from_hours(1);

/// Shared news runtime state.
#[derive(Clone)]
pub struct NewsState {
    cache: NewsCache,
    refresh_lock: Arc<Mutex<()>>,
    last_refresh_attempt: Arc<std::sync::Mutex<Option<Instant>>>,
    fetcher: NewsFetcher,
    archive: NewsArchive,
    cache_ttl_secs: u64,
}

impl NewsState {
    /// Build from environment (`NEWS_CACHE_TTL_SECS`, optional `NEWS_DB`).
    pub async fn from_env() -> Self {
        let cache_ttl_secs = std::env::var("NEWS_CACHE_TTL_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(DEFAULT_CACHE_TTL_SECS);
        Self {
            cache: NewsCache::default(),
            refresh_lock: Arc::new(Mutex::new(())),
            last_refresh_attempt: Arc::default(),
            fetcher: NewsFetcher::from_env(),
            archive: NewsArchive::from_env().await,
            cache_ttl_secs,
        }
    }

    /// Test helper: live fetcher/cache only, archive disabled (`pool = None`).
    #[cfg(test)]
    fn without_archive() -> Self {
        Self {
            cache: NewsCache::default(),
            refresh_lock: Arc::new(Mutex::new(())),
            last_refresh_attempt: Arc::default(),
            fetcher: NewsFetcher::from_env(),
            archive: NewsArchive::default(),
            cache_ttl_secs: DEFAULT_CACHE_TTL_SECS,
        }
    }

    /// Mount news routes on the router.
    pub fn router(self) -> Router {
        Router::new()
            .route("/v1/news", get(news_handler))
            .route("/v1/news/rss.xml", get(news_rss_handler))
            .route("/v1/news/atom.xml", get(news_atom_handler))
            .route("/v1/news/archive", get(news_archive_list_handler))
            .route("/v1/news/archive/{week_id}", get(news_archive_week_handler))
            .with_state(self)
    }

    /// Prefetch archive into the fallback slot only. Never launches Chromium/Tor,
    /// and never starts the live TTL.
    pub fn spawn_cache_warmup(self) {
        tokio::spawn(async move {
            if self.seed_fallback_from_archive().await {
                tracing::info!("news archive fallback ready at boot");
            } else {
                tracing::info!("news archive empty at boot");
            }
        });
    }

    async fn seed_fallback_from_archive(&self) -> bool {
        let Some(snapshot) = self
            .archive
            .latest_snapshot(self.fetcher.fetch_limit(), self.cache_ttl_secs)
            .await
        else {
            return false;
        };
        self.cache.put_fallback(snapshot).await;
        true
    }

    /// Never blocks on a live scrape: serve cached/archived data now and refresh
    /// in the background (one at a time, at most once per `REFRESH_RETRY_AFTER`).
    async fn load(&self, locale: &str) -> NewsResponse {
        let ttl = Duration::from_secs(self.cache_ttl_secs);
        if let Some(cached) = self.cache.get_fresh(ttl).await {
            return cached;
        }
        if live_scrape_enabled() {
            self.spawn_refresh_if_due(locale);
            if let Some(stale) = self.cache.get_stale().await {
                return stale;
            }
            return self
                .fallback_or_empty(locale, "news refresh in progress")
                .await;
        }
        self.fallback_or_empty(locale, "news live scrape disabled")
            .await
    }

    fn spawn_refresh_if_due(&self, locale: &str) {
        let Ok(guard) = Arc::clone(&self.refresh_lock).try_lock_owned() else {
            return;
        };
        {
            let mut last = self
                .last_refresh_attempt
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if last.is_some_and(|at| at.elapsed() < REFRESH_RETRY_AFTER) {
                return;
            }
            *last = Some(Instant::now());
        }
        let state = self.clone();
        let locale = locale.to_owned();
        tokio::spawn(async move {
            let _guard = guard;
            if let Err(err) = state.refresh(&locale).await {
                warn!(error = %err, locale, "news background refresh failed");
            }
        });
    }

    async fn fallback_or_empty(&self, locale: &str, reason: &str) -> NewsResponse {
        if let Some(fallback) = self.cache.get_fallback().await {
            return fallback;
        }
        if self.seed_fallback_from_archive().await
            && let Some(fallback) = self.cache.get_fallback().await
        {
            return fallback;
        }
        warn!(locale, reason, "news fallback unavailable");
        empty_response(locale, self.cache_ttl_secs, Some(reason.into()))
    }

    async fn refresh(&self, locale: &str) -> Result<NewsResponse, String> {
        tracing::info!(cache_ttl_secs = self.cache_ttl_secs, "news refresh started");
        let (itc_linkedin, itc_x) = tokio::join!(
            self.fetcher.fetch_itc_linkedin(),
            self.fetcher.fetch_itc_x()
        );
        let linkedin_ok = itc_linkedin.error.is_none();
        let x_ok = itc_x.error.is_none();
        let mut response = NewsResponse {
            fetched_at: Utc::now().to_rfc3339(),
            cache_ttl_secs: self.cache_ttl_secs,
            feeds: NewsFeeds {
                itc_linkedin,
                itc_x,
            },
        };
        self.archive.upsert_week(locale, &response).await;
        // The X API returns more posts than the page shows so the archive can catch up.
        let limit = self.fetcher.fetch_limit();
        response.feeds.itc_linkedin.items.truncate(limit);
        response.feeds.itc_x.items.truncate(limit);
        let cached = self.cache.get_stale().await;
        self.restore_failed_feed(
            "linkedin",
            &mut response.feeds.itc_linkedin,
            cached.as_ref().map(|value| &value.feeds.itc_linkedin),
        )
        .await;
        self.restore_failed_feed(
            "x",
            &mut response.feeds.itc_x,
            cached.as_ref().map(|value| &value.feeds.itc_x),
        )
        .await;
        // Only a successful source starts the live TTL. Total failure stays fallback so
        // the next request can retry instead of waiting out the full cache lifetime.
        if linkedin_ok || x_ok {
            self.cache.put(response.clone()).await;
        } else {
            self.cache.put_fallback(response.clone()).await;
        }
        Ok(response)
    }

    async fn restore_failed_feed(
        &self,
        source: &str,
        feed: &mut NewsFeed,
        cached: Option<&NewsFeed>,
    ) {
        let Some(error) = &feed.error else {
            return;
        };
        warn!(source, error, "news source refresh failed");
        if !feed.items.is_empty() {
            return;
        }
        if let Some(previous) = cached.filter(|value| !value.items.is_empty()) {
            feed.items.clone_from(&previous.items);
            tracing::info!(
                source,
                posts = feed.items.len(),
                "serving cached news after refresh failure"
            );
        } else {
            feed.items = self
                .archive
                .latest_items(source, self.fetcher.fetch_limit())
                .await;
            tracing::info!(
                source,
                posts = feed.items.len(),
                "serving archived news after refresh failure"
            );
        }
    }
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct NewsQuery {
    /// Site locale: `en`, `nl`, or `fr` (default `en`).
    pub locale: Option<String>,
}

/// Cached ITC `LinkedIn` and X posts for the public news page.
#[utoipa::path(
    get,
    path = "/v1/news",
    tag = "public",
    params(NewsQuery),
    responses(
        (status = 200, description = "News feeds payload", body = NewsResponse)
    )
)]
pub async fn news_handler(
    State(state): State<NewsState>,
    Query(q): Query<NewsQuery>,
) -> Json<NewsResponse> {
    let locale = normalize_locale(q.locale.as_deref());
    Json(state.load(&locale).await)
}

/// RSS 2.0 from the same news cache as `GET /v1/news`.
#[utoipa::path(
    get,
    path = "/v1/news/rss.xml",
    tag = "public",
    params(NewsQuery),
    responses((status = 200, description = "RSS 2.0 news feed"))
)]
pub async fn news_rss_handler(
    State(state): State<NewsState>,
    Query(q): Query<NewsQuery>,
) -> impl IntoResponse {
    let locale = normalize_locale(q.locale.as_deref());
    let body = build_rss(&state.load(&locale).await);
    xml_response("application/rss+xml; charset=utf-8", body)
}

/// Atom 1.0 from the same news cache as `GET /v1/news`.
#[utoipa::path(
    get,
    path = "/v1/news/atom.xml",
    tag = "public",
    params(NewsQuery),
    responses((status = 200, description = "Atom 1.0 news feed"))
)]
pub async fn news_atom_handler(
    State(state): State<NewsState>,
    Query(q): Query<NewsQuery>,
) -> impl IntoResponse {
    let locale = normalize_locale(q.locale.as_deref());
    let body = build_atom(&state.load(&locale).await);
    xml_response("application/atom+xml; charset=utf-8", body)
}

/// ISO-week news archive index (newest first). Empty when Postgres is unset.
#[utoipa::path(
    get,
    path = "/v1/news/archive",
    tag = "public",
    params(NewsQuery),
    responses(
        (status = 200, description = "News archive week index", body = NewsArchiveIndex)
    )
)]
pub async fn news_archive_list_handler(
    State(state): State<NewsState>,
    Query(q): Query<NewsQuery>,
) -> Json<NewsArchiveIndex> {
    let locale = normalize_locale(q.locale.as_deref());
    Json(state.archive.list_weeks(&locale).await)
}

/// One archived ISO-week snapshot (`YYYY-Www`).
#[utoipa::path(
    get,
    path = "/v1/news/archive/{week_id}",
    tag = "public",
    params(
        ("week_id" = String, Path, description = "ISO week id, e.g. 2026-W34"),
        NewsQuery
    ),
    responses(
        (status = 200, description = "Archived news feeds payload", body = NewsResponse),
        (status = 404, description = "Week not found")
    )
)]
pub async fn news_archive_week_handler(
    State(state): State<NewsState>,
    Path(week_id): Path<String>,
    Query(q): Query<NewsQuery>,
) -> impl IntoResponse {
    let locale = normalize_locale(q.locale.as_deref());
    state.archive.get_week(&locale, &week_id).await.map_or_else(
        || StatusCode::NOT_FOUND.into_response(),
        |body| (StatusCode::OK, Json(body)).into_response(),
    )
}

fn xml_response(content_type: &'static str, body: String) -> impl IntoResponse {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, HeaderValue::from_static(content_type))],
        body,
    )
}

fn normalize_locale(raw: Option<&str>) -> String {
    match raw.unwrap_or("en").trim().to_ascii_lowercase().as_str() {
        "nl" => "nl".into(),
        "fr" => "fr".into(),
        _ => "en".into(),
    }
}

/// Live LinkedIn/X scrape (Chromium/Tor). Off when `NEWS_LIVE_SCRAPE` is `0`/`false`/`off`.
fn live_scrape_enabled() -> bool {
    std::env::var("NEWS_LIVE_SCRAPE").map_or(true, |value| {
        let value = value.trim().to_ascii_lowercase();
        !matches!(value.as_str(), "0" | "false" | "off" | "no")
    })
}

fn empty_response(_locale: &str, cache_ttl_secs: u64, error: Option<String>) -> NewsResponse {
    let msg = error.unwrap_or_else(|| "news unavailable".into());
    let itc_linkedin_profile =
        "https://www.linkedin.com/company/interchouette-itc/posts/?feedView=all".into();
    let itc_x_profile = "https://x.com/interchouette".into();
    let empty_feed = |profile_url: String| super::types::NewsFeed {
        items: vec![],
        profile_url,
        error: Some(msg.clone()),
    };
    NewsResponse {
        fetched_at: Utc::now().to_rfc3339(),
        cache_ttl_secs,
        feeds: NewsFeeds {
            itc_linkedin: empty_feed(itc_linkedin_profile),
            itc_x: empty_feed(itc_x_profile),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    #[tokio::test]
    async fn failed_source_restores_cached_or_archived_posts_without_hiding_error() {
        let path = std::env::temp_dir().join(format!(
            "news-fallback-{}-{}.db",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        let mut state = NewsState::without_archive();
        state.archive = NewsArchive::from_path(&path).await;
        let post = super::super::types::NewsItem {
            id: "123".into(),
            text: "Archived post".into(),
            url: "https://example.com/post".into(),
            published_at: Some(Utc::now().to_rfc3339()),
        };
        let archived = NewsFeed {
            items: vec![post.clone()],
            profile_url: "https://example.com".into(),
            error: None,
        };
        let mut response = empty_response("en", 14400, None);
        response.feeds.itc_linkedin = archived.clone();
        state.archive.upsert_week("en", &response).await;

        let mut failed = NewsFeed {
            items: vec![],
            profile_url: archived.profile_url.clone(),
            error: Some("HTTP 403".into()),
        };
        state
            .restore_failed_feed("linkedin", &mut failed, None)
            .await;
        assert_eq!(failed.items, vec![post.clone()]);
        assert_eq!(failed.error.as_deref(), Some("HTTP 403"));

        let mut other = NewsFeed {
            items: vec![],
            profile_url: archived.profile_url.clone(),
            error: Some("unavailable".into()),
        };
        state.restore_failed_feed("x", &mut other, None).await;
        assert_eq!(other.items, []);
        state
            .restore_failed_feed("x", &mut other, Some(&archived))
            .await;
        assert_eq!(other.items, vec![post.clone()]);
        assert_eq!(other.error.as_deref(), Some("unavailable"));

        let mut successful = NewsFeed {
            items: vec![],
            profile_url: archived.profile_url.clone(),
            error: None,
        };
        state
            .restore_failed_feed("linkedin", &mut successful, Some(&archived))
            .await;
        assert_eq!(successful.items, []);
        drop(state);
        tokio::fs::remove_file(path).await.expect("remove archive");
    }

    #[tokio::test]
    async fn total_live_failure_serves_archive_without_starting_live_ttl() {
        let path = std::env::temp_dir().join(format!(
            "news-total-fail-{}-{}.db",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        let mut state = NewsState::without_archive();
        state.archive = NewsArchive::from_path(&path).await;
        let archived = NewsFeed {
            items: vec![super::super::types::NewsItem {
                id: "7001".into(),
                text: "From archive".into(),
                url: "https://example.com/a".into(),
                published_at: Some("2026-08-25T12:00:00Z".into()),
            }],
            profile_url: "https://example.com/li".into(),
            error: None,
        };
        let mut seeded = empty_response("en", DEFAULT_CACHE_TTL_SECS, None);
        seeded.feeds.itc_linkedin = archived.clone();
        seeded.feeds.itc_x = NewsFeed {
            items: vec![super::super::types::NewsItem {
                id: "7002".into(),
                text: "X archive".into(),
                url: "https://example.com/x".into(),
                published_at: Some("2026-08-25T13:00:00Z".into()),
            }],
            profile_url: "https://example.com/x".into(),
            error: None,
        };
        state.archive.upsert_week("en", &seeded).await;
        state.cache.put_fallback(seeded.clone()).await;

        // Simulate refresh() after both live sources failed: restore then cache.
        let mut response = NewsResponse {
            fetched_at: Utc::now().to_rfc3339(),
            cache_ttl_secs: DEFAULT_CACHE_TTL_SECS,
            feeds: NewsFeeds {
                itc_linkedin: NewsFeed {
                    items: vec![],
                    profile_url: archived.profile_url.clone(),
                    error: Some("linkedin down".into()),
                },
                itc_x: NewsFeed {
                    items: vec![],
                    profile_url: "https://example.com/x".into(),
                    error: Some("x down".into()),
                },
            },
        };
        let cached = state.cache.get_stale().await;
        state
            .restore_failed_feed(
                "linkedin",
                &mut response.feeds.itc_linkedin,
                cached.as_ref().map(|value| &value.feeds.itc_linkedin),
            )
            .await;
        state
            .restore_failed_feed(
                "x",
                &mut response.feeds.itc_x,
                cached.as_ref().map(|value| &value.feeds.itc_x),
            )
            .await;
        let linkedin_ok = response.feeds.itc_linkedin.error.is_none();
        let x_ok = response.feeds.itc_x.error.is_none();
        assert!(!linkedin_ok && !x_ok);
        if linkedin_ok || x_ok {
            state.cache.put(response.clone()).await;
        } else {
            state.cache.put_fallback(response.clone()).await;
        }

        assert!(
            state
                .cache
                .get_fresh(Duration::from_secs(DEFAULT_CACHE_TTL_SECS))
                .await
                .is_none(),
            "total live failure must not start the live TTL"
        );
        let fallback = state.cache.get_fallback().await.expect("fallback");
        assert_eq!(fallback.feeds.itc_linkedin.items.len(), 1);
        assert_eq!(fallback.feeds.itc_x.items.len(), 1);
        assert!(fallback.feeds.itc_linkedin.error.is_some());
        assert!(fallback.feeds.itc_x.error.is_some());

        drop(state);
        tokio::fs::remove_file(path).await.expect("remove archive");
    }

    #[tokio::test]
    async fn archive_boot_seed_is_fallback_and_does_not_start_live_ttl() {
        let path = std::env::temp_dir().join(format!(
            "news-archive-seed-{}-{}.db",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        let mut state = NewsState::without_archive();
        state.archive = NewsArchive::from_path(&path).await;
        let mut response = empty_response("en", DEFAULT_CACHE_TTL_SECS, None);
        response.feeds.itc_linkedin = NewsFeed {
            items: vec![super::super::types::NewsItem {
                id: "9001".into(),
                text: "Archived".into(),
                url: "https://example.com/a".into(),
                published_at: Some("2026-08-25T12:00:00Z".into()),
            }],
            profile_url: "https://example.com".into(),
            error: None,
        };
        state.archive.upsert_week("en", &response).await;

        assert!(state.seed_fallback_from_archive().await);
        assert!(
            state
                .cache
                .get_fresh(Duration::from_secs(DEFAULT_CACHE_TTL_SECS))
                .await
                .is_none(),
            "archive seed must not count as a fresh live scrape"
        );
        let fallback = state.cache.get_fallback().await.expect("fallback");
        assert_eq!(fallback.feeds.itc_linkedin.items.len(), 1);

        drop(state);
        tokio::fs::remove_file(path).await.expect("remove archive");
    }

    #[test]
    fn normalize_locale_accepts_known_values() {
        assert_eq!(normalize_locale(Some("nl")), "nl");
        assert_eq!(normalize_locale(Some("FR")), "fr");
        assert_eq!(normalize_locale(None), "en");
    }

    #[tokio::test]
    async fn load_does_not_wait_for_an_in_progress_refresh() {
        let state = NewsState::without_archive();
        let fallback = empty_response("en", DEFAULT_CACHE_TTL_SECS, None);
        state.cache.put_fallback(fallback.clone()).await;
        let _guard = state.refresh_lock.lock().await;
        let served = tokio::time::timeout(Duration::from_secs(2), state.load("en"))
            .await
            .expect("requests must not block on a live scrape");
        assert_eq!(served, fallback);
    }

    #[tokio::test]
    async fn recent_attempt_does_not_relaunch_scrape() {
        let state = NewsState::without_archive();
        *state.last_refresh_attempt.lock().unwrap() = Some(Instant::now());
        state
            .cache
            .put_fallback(empty_response("en", DEFAULT_CACHE_TTL_SECS, None))
            .await;
        let _ = state.load("en").await;
        assert!(
            state.refresh_lock.try_lock().is_ok(),
            "no background refresh may start inside the retry window"
        );
    }

    #[tokio::test]
    async fn news_endpoint_returns_json_shape() {
        let state = NewsState::without_archive();
        state
            .cache
            .put(empty_response("en", DEFAULT_CACHE_TTL_SECS, None))
            .await;
        let app = state.router();
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/v1/news?locale=en")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn news_rss_endpoint_returns_xml() {
        let state = NewsState::without_archive();
        state
            .cache
            .put(empty_response("en", DEFAULT_CACHE_TTL_SECS, None))
            .await;
        let app = state.router();
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/v1/news/rss.xml")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let ctype = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(ctype.contains("rss+xml"));
    }

    #[tokio::test]
    async fn archive_list_returns_empty_without_database() {
        let app = NewsState::without_archive().router();
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/v1/news/archive?locale=en")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let index: NewsArchiveIndex = serde_json::from_slice(&body).unwrap();
        assert_eq!(index.weeks.len(), 0);
    }

    #[tokio::test]
    async fn archive_week_returns_404_without_database() {
        let app = NewsState::without_archive().router();
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/v1/news/archive/2026-W34?locale=en")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}
