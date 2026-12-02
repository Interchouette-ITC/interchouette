//! In-memory TTL cache for parsed news feeds.
//!
//! Live scrapes start the normal TTL. Archive seeds are fallback only and never
//! count as a successful refresh.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::RwLock;

use super::types::NewsResponse;

#[derive(Clone, Debug)]
struct LiveEntry {
    response: NewsResponse,
    stored_at: Instant,
}

#[derive(Clone, Debug, Default)]
struct CacheState {
    live: Option<LiveEntry>,
    /// Archive (or other) fallback; served when live data is missing/expired.
    fallback: Option<NewsResponse>,
}

/// Thread-safe cache for locale-independent news feeds.
#[derive(Clone, Default)]
pub struct NewsCache {
    inner: Arc<RwLock<CacheState>>,
}

impl NewsCache {
    /// Return a live scrape still within TTL.
    pub async fn get_fresh(&self, ttl: Duration) -> Option<NewsResponse> {
        let state = self.inner.read().await;
        let fresh = state
            .live
            .as_ref()
            .and_then(|entry| (entry.stored_at.elapsed() <= ttl).then(|| entry.response.clone()));
        drop(state);
        fresh
    }

    /// Return archive/fallback data (never treated as a fresh scrape).
    pub async fn get_fallback(&self) -> Option<NewsResponse> {
        let state = self.inner.read().await;
        let fallback = state.fallback.clone();
        drop(state);
        fallback
    }

    /// Prefer any live response (even expired), else fallback.
    pub async fn get_stale(&self) -> Option<NewsResponse> {
        let guard = self.inner.read().await;
        let response = guard
            .live
            .as_ref()
            .map(|entry| entry.response.clone())
            .or_else(|| guard.fallback.clone());
        drop(guard);
        response
    }

    /// Store a successful live scrape (starts TTL).
    pub async fn put(&self, response: NewsResponse) {
        let mut state = self.inner.write().await;
        state.live = Some(LiveEntry {
            response,
            stored_at: Instant::now(),
        });
    }

    /// Store archive data as fallback only (does not start TTL).
    pub async fn put_fallback(&self, response: NewsResponse) {
        let mut state = self.inner.write().await;
        state.fallback = Some(response);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::news::types::{NewsFeed, NewsFeeds, NewsResponse};

    fn empty_response() -> NewsResponse {
        let empty = NewsFeed {
            items: vec![],
            profile_url: "https://example.com".into(),
            error: None,
        };
        NewsResponse {
            fetched_at: "2026-01-01T00:00:00Z".into(),
            cache_ttl_secs: 14400,
            feeds: NewsFeeds {
                itc_linkedin: empty.clone(),
                itc_x: empty,
            },
        }
    }

    #[tokio::test]
    async fn fresh_entry_is_returned_within_ttl() {
        let cache = NewsCache::default();
        cache.put(empty_response()).await;
        assert!(cache.get_fresh(Duration::from_mins(1)).await.is_some());
    }

    #[tokio::test]
    async fn daily_ttl_expires_after_24_hours() {
        let cache = NewsCache::default();
        {
            let mut state = cache.inner.write().await;
            state.live = Some(LiveEntry {
                response: empty_response(),
                stored_at: Instant::now()
                    .checked_sub(Duration::from_hours(23))
                    .unwrap_or_else(Instant::now),
            });
        }
        assert!(cache.get_fresh(Duration::from_hours(24)).await.is_some());
        {
            let mut state = cache.inner.write().await;
            state.live.as_mut().unwrap().stored_at = Instant::now()
                .checked_sub(Duration::from_hours(25))
                .unwrap_or_else(Instant::now);
        }
        assert!(cache.get_fresh(Duration::from_hours(24)).await.is_none());
        assert!(cache.get_stale().await.is_some());
    }

    #[tokio::test]
    async fn archive_fallback_is_not_fresh() {
        let cache = NewsCache::default();
        cache.put_fallback(empty_response()).await;
        assert!(cache.get_fresh(Duration::from_hours(24)).await.is_none());
        assert!(cache.get_fallback().await.is_some());
        assert!(cache.get_stale().await.is_some());
    }

    #[tokio::test]
    async fn live_put_does_not_clear_fallback() {
        let cache = NewsCache::default();
        let mut fallback = empty_response();
        fallback.fetched_at = "archive".into();
        cache.put_fallback(fallback).await;
        let mut live = empty_response();
        live.fetched_at = "live".into();
        cache.put(live).await;
        assert_eq!(
            cache
                .get_fresh(Duration::from_mins(1))
                .await
                .unwrap()
                .fetched_at,
            "live"
        );
        assert_eq!(cache.get_fallback().await.unwrap().fetched_at, "archive");
    }
}
