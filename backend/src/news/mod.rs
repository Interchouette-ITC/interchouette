//! Public news feeds (`LinkedIn` + X) for interchouette.net/news.

pub(crate) mod api;
mod archive;
mod cache;
mod feed;
mod fetch;
mod github_sync;
mod parse_linkedin;
mod parse_x;
mod tor;
pub(crate) mod types;
mod xvfb;

pub use api::{NewsState, news_handler};
pub use archive::{NewsArchiveIndex, NewsArchiveWeek};
pub use types::{NewsFeed, NewsFeeds, NewsItem, NewsResponse};
