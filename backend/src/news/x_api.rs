//! ITC X posts from the official X API v2 user timeline.

use serde::Deserialize;

use super::types::{NewsFeed, NewsItem, sort_news_items_newest_first};

/// Numeric user id of `@Interchouette`.
pub const X_USER_ID: &str = "154716820";
/// Timeline endpoint for [`X_USER_ID`].
pub const X_TIMELINE_URL: &str = "https://api.x.com/2/users/154716820/tweets";
/// Environment variable holding the X API bearer token.
pub const X_BEARER_TOKEN_ENV: &str = "X_BEARER_TOKEN";
/// Posts requested per refresh (API maximum), so a run also catches up missed days.
pub const X_API_MAX_RESULTS: usize = 100;

const PROFILE_URL: &str = "https://x.com/interchouette";

#[derive(Debug, Deserialize)]
struct TimelineResponse {
    #[serde(default)]
    data: Vec<ApiPost>,
    #[serde(default)]
    errors: Vec<ApiError>,
}

#[derive(Debug, Deserialize)]
struct ApiPost {
    id: String,
    #[serde(default)]
    text: String,
    created_at: Option<String>,
    note_tweet: Option<NoteTweet>,
}

#[derive(Debug, Deserialize)]
struct NoteTweet {
    #[serde(default)]
    text: String,
}

#[derive(Debug, Deserialize)]
struct ApiError {
    title: Option<String>,
}

/// Empty X feed carrying `error`.
#[must_use]
pub fn x_error_feed(error: String) -> NewsFeed {
    NewsFeed {
        items: Vec::new(),
        profile_url: PROFILE_URL.to_owned(),
        error: Some(error),
    }
}

/// Parse an X API v2 timeline response into a news feed, newest first.
///
/// Uses `note_tweet.text` for posts longer than 280 characters.
#[must_use]
pub fn parse_x_api_timeline(body: &str) -> NewsFeed {
    let parsed: TimelineResponse = match serde_json::from_str(body) {
        Ok(parsed) => parsed,
        Err(err) => return x_error_feed(format!("X API response could not be parsed: {err}")),
    };
    let mut items: Vec<NewsItem> = parsed
        .data
        .into_iter()
        .filter(|post| !post.id.is_empty() && post.id.bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|post| {
            let text = post
                .note_tweet
                .map(|note| note.text)
                .filter(|text| !text.trim().is_empty())
                .unwrap_or(post.text);
            let text = text.trim().to_owned();
            if text.is_empty() {
                return None;
            }
            Some(NewsItem {
                url: format!("https://x.com/Interchouette/status/{}", post.id),
                id: post.id,
                text,
                published_at: post.created_at,
            })
        })
        .collect();
    if items.is_empty() {
        let detail = parsed
            .errors
            .iter()
            .find_map(|error| error.title.clone())
            .unwrap_or_else(|| "no posts returned".into());
        return x_error_feed(format!("X API returned no posts: {detail}"));
    }
    sort_news_items_newest_first(&mut items);
    items.truncate(X_API_MAX_RESULTS);
    NewsFeed {
        items,
        profile_url: PROFILE_URL.to_owned(),
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("fixtures/x_api_timeline.json");

    #[test]
    fn maps_posts_newest_first_with_dates_and_urls() {
        let feed = parse_x_api_timeline(FIXTURE);
        assert!(feed.error.is_none(), "{:?}", feed.error);
        assert_eq!(feed.profile_url, "https://x.com/interchouette");
        let ids: Vec<&str> = feed.items.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "2136875874171625818",
                "2136546945980149784",
                "2136164055039578605"
            ]
        );
        let first = &feed.items[0];
        assert_eq!(
            first.url,
            "https://x.com/Interchouette/status/2136875874171625818"
        );
        assert_eq!(
            first.published_at.as_deref(),
            Some("2026-12-26T17:24:44.000Z")
        );
    }

    #[test]
    fn prefers_note_tweet_full_text() {
        let feed = parse_x_api_timeline(FIXTURE);
        let long = feed
            .items
            .iter()
            .find(|item| item.id == "2136546945980149784")
            .expect("long post");
        assert!(long.text.starts_with("Mold 3.1, the high-speed linker"));
        assert!(long.text.ends_with("Full note text kept."));
        let short = &feed.items[0];
        assert!(short.text.starts_with("Rust 1.101.0 is out."));
    }

    #[test]
    fn skips_posts_without_text_or_with_invalid_id() {
        let feed = parse_x_api_timeline(FIXTURE);
        assert!(feed.items.iter().all(|item| !item.text.trim().is_empty()));
        assert!(feed.items.iter().all(|item| item.id != "not-a-post"));
        assert_eq!(feed.items.len(), 3);
    }

    #[test]
    fn error_payload_without_data_is_an_error_feed() {
        let feed = parse_x_api_timeline(
            r#"{"errors":[{"title":"Unauthorized","detail":"Unauthorized"}]}"#,
        );
        assert!(feed.items.is_empty(), "expected no posts");
        assert_eq!(
            feed.error.as_deref(),
            Some("X API returned no posts: Unauthorized")
        );
    }

    #[test]
    fn invalid_json_is_an_error_feed() {
        let feed = parse_x_api_timeline("<html></html>");
        assert!(feed.items.is_empty(), "expected no posts");
        assert!(
            feed.error
                .as_deref()
                .is_some_and(|e| e.starts_with("X API response could not be parsed"))
        );
    }
}
