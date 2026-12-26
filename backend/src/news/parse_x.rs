//! Parse X (Twitter) profile timeline HTML into news items.

use html_escape::decode_html_entities;
use scraper::{Html, Selector};

use super::types::NewsItem;

const STATUS_PATH_RE: &str = r"/Interchouette/status/(\d+)";

/// Extract timeline posts from a rendered X profile page. Skips a pinned entry.
#[must_use]
pub fn parse_x(html: &str, _profile_url: &str, limit: usize) -> Vec<NewsItem> {
    let document = Html::parse_document(html);
    let mut items = parse_x_articles(&document);
    items.retain(|item| !item.text.trim().is_empty());
    for item in &mut items {
        item.ensure_published_at_from_id("x");
    }
    super::types::sort_news_items_newest_first(&mut items);
    items.truncate(limit);
    items
}

fn parse_x_articles(document: &Html) -> Vec<NewsItem> {
    let Ok(article_sel) = Selector::parse("[role=\"article\"][data-href*=\"/status/\"]") else {
        return vec![];
    };
    let mut seen = std::collections::HashSet::new();
    let mut items = Vec::new();
    for article in document.select(&article_sel) {
        let href = article.value().attr("data-href").unwrap_or("");
        let Some(id) = extract_status_id(href) else {
            continue;
        };
        if !seen.insert(id.clone()) {
            continue;
        }
        if article_is_pinned(article) {
            continue;
        }
        let text = article_text(article);
        if text.is_empty() {
            continue;
        }
        items.push(NewsItem {
            id: id.clone(),
            text,
            url: format!("https://x.com/Interchouette/status/{id}"),
            published_at: None,
        });
    }
    items
}

fn article_is_pinned(article: scraper::ElementRef<'_>) -> bool {
    labelled_node(article, "-social").is_some_and(|node| {
        node.text()
            .collect::<String>()
            .to_ascii_lowercase()
            .contains("pinned")
    })
}

fn article_text(article: scraper::ElementRef<'_>) -> String {
    let Some(node) = labelled_node(article, "-text") else {
        return String::new();
    };
    decode_html_entities(&node.text().collect::<String>())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn labelled_node<'a>(
    article: scraper::ElementRef<'a>,
    suffix: &str,
) -> Option<scraper::ElementRef<'a>> {
    let labelled = article.value().attr("aria-labelledby")?;
    let id = labelled
        .split_whitespace()
        .find(|token| token.ends_with(suffix))?;
    let selector = Selector::parse(&format!("[id=\"{id}\"]")).ok()?;
    article.select(&selector).next()
}

fn extract_status_id(href: &str) -> Option<String> {
    let re = regex::Regex::new(STATUS_PATH_RE).ok()?;
    re.captures(href).map(|cap| cap[1].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rendered_timeline_and_skips_pinned() {
        let html = include_str!("fixtures/x_interchouette_timeline.html");
        let items = parse_x(html, "https://x.com/interchouette", 8);
        assert_eq!(items.len(), 4);
        assert!(
            items
                .iter()
                .all(|item| !item.text.contains("I’m ITCy, a Linux owl"))
        );
        assert_eq!(items[0].id, "2136875874171625818");
        assert!(items[0].text.contains("Rust 1.101.0"));
        assert_eq!(
            items[0].url,
            "https://x.com/Interchouette/status/2136875874171625818"
        );
        assert!(
            items[0]
                .published_at
                .as_deref()
                .is_some_and(|at| at.starts_with("2026-12-26"))
        );
        assert!(items.iter().any(|item| item.text.contains("Mold 3.1")));
        assert!(items.iter().any(|item| item.text.contains("VectorWare")));
        assert!(items.iter().any(|item| item.text.contains("Binance")));
        assert!(
            items
                .iter()
                .all(|item| !item.text.contains("Phoronix") && !item.text.contains("phoronix.com"))
        );
    }

    #[test]
    fn ignores_javascript_shell_without_articles() {
        let html = "<html><body><h1>JavaScript is not available.</h1></body></html>";
        assert_eq!(parse_x(html, "https://x.com/interchouette", 8), []);
    }
}
