//! HTTP fetch helpers for public social profile pages.

use std::{process::Stdio, time::Duration};

use reqwest::Client;
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};

use super::parse_linkedin::{is_linkedin_authwall, parse_linkedin};
use super::tor::Tor;
use super::types::NewsFeed;
use super::x_api::{
    X_API_MAX_RESULTS, X_BEARER_TOKEN_ENV, X_TIMELINE_URL, X_USER_ID, parse_x_api_timeline,
    x_error_feed,
};
use super::xvfb::Xvfb;

const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
const BROWSER_SCRIPT: &str = include_str!("browser.cjs");

/// Outbound fetch client for news sources.
#[derive(Clone)]
pub struct NewsFetcher {
    http: Client,
    fetch_limit: usize,
}

impl Default for NewsFetcher {
    fn default() -> Self {
        Self::from_env()
    }
}

impl NewsFetcher {
    pub const fn fetch_limit(&self) -> usize {
        self.fetch_limit
    }

    /// Build from environment (`NEWS_FETCH_LIMIT`).
    #[must_use]
    pub fn from_env() -> Self {
        let fetch_limit = std::env::var("NEWS_FETCH_LIMIT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(8);
        let http = Client::builder()
            .user_agent(BROWSER_USER_AGENT)
            .timeout(Duration::from_secs(25))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self { http, fetch_limit }
    }

    /// Fetch and parse ITC company `LinkedIn` posts.
    pub async fn fetch_itc_linkedin(&self) -> NewsFeed {
        let profile_url: String =
            "https://www.linkedin.com/company/interchouette-itc/posts/?feedView=all".into();
        let fetch_url = "https://www.linkedin.com/company/interchouette-itc";
        match self.fetch_linkedin_html(fetch_url).await {
            Ok(html) => {
                let feed = linkedin_feed(&html, profile_url, self.fetch_limit);
                if feed.error.is_none() {
                    tracing::info!(posts = feed.items.len(), "LinkedIn refresh succeeded");
                }
                feed
            }
            Err(err) => NewsFeed {
                items: vec![],
                profile_url,
                error: Some(err),
            },
        }
    }

    /// Fetch the ITC X timeline from the X API v2 (bearer token in `X_BEARER_TOKEN`).
    ///
    /// Returns up to [`X_API_MAX_RESULTS`] posts so the archive can catch up;
    /// the live response is trimmed to the fetch limit after the archive merge.
    pub async fn fetch_itc_x(&self) -> NewsFeed {
        let token = std::env::var(X_BEARER_TOKEN_ENV)
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        let Some(token) = token else {
            tracing::warn!(
                env = X_BEARER_TOKEN_ENV,
                "X_BEARER_TOKEN is not set; skipping X API refresh"
            );
            return x_error_feed(format!("{X_BEARER_TOKEN_ENV} is not set"));
        };
        let response = self
            .http
            .get(format!(
                "{X_TIMELINE_URL}?exclude=retweets&tweet.fields=created_at,note_tweet&max_results={X_API_MAX_RESULTS}"
            ))
            .bearer_auth(token)
            .send()
            .await;
        let response = match response {
            Ok(response) => response,
            Err(err) => {
                let err = err.without_url();
                tracing::warn!(user_id = X_USER_ID, error = %err, "X API request failed");
                return x_error_feed(format!("X API request failed: {err}"));
            }
        };
        let status = response.status();
        if !status.is_success() {
            tracing::warn!(user_id = X_USER_ID, status = %status, "X API rejected request");
            return x_error_feed(format!("X API returned HTTP {status}"));
        }
        let body = match response.text().await {
            Ok(body) => body,
            Err(err) => {
                return x_error_feed(format!("X API body read failed: {}", err.without_url()));
            }
        };
        let feed = parse_x_api_timeline(&body);
        if let Some(error) = &feed.error {
            tracing::warn!(user_id = X_USER_ID, error, "X API refresh failed");
        } else {
            tracing::info!(posts = feed.items.len(), "X API refresh succeeded");
        }
        feed
    }

    async fn fetch_linkedin_html(&self, url: &str) -> Result<String, String> {
        tracing::info!("starting fresh Tor for LinkedIn refresh");
        let mut tor = Tor::start().await?;
        tracing::info!("Tor bootstrapped for LinkedIn refresh");
        let result = self.fetch_with_browser(url, tor.socks_addr()).await;
        match (result, tor.stop().await) {
            (result, Ok(())) => result,
            (Ok(_), Err(err)) => Err(err),
            (Err(fetch_err), Err(stop_err)) => Err(format!("{fetch_err}; {stop_err}")),
        }
    }

    async fn fetch_with_browser(
        &self,
        url: &str,
        socks_addr: std::net::SocketAddr,
    ) -> Result<String, String> {
        let headless = browser_headless_enabled();
        let host_display = std::env::var_os("DISPLAY").filter(|value| !value.is_empty());
        let mut xvfb = None;
        let display = if headless {
            None
        } else if let Some(display) = host_display {
            Some(display)
        } else {
            let server = Xvfb::start().await?;
            let display = server.display().to_string().into();
            xvfb = Some(server);
            Some(display)
        };
        tracing::info!(
            headless,
            virtual_display = xvfb.is_some(),
            "starting Puppeteer for LinkedIn through Tor"
        );
        let result = self
            .run_browser_process(url, socks_addr, display.as_deref(), headless)
            .await;
        let stop_result = match xvfb.as_mut() {
            Some(server) => server.stop().await,
            None => Ok(()),
        };
        match (result, stop_result) {
            (result, Ok(())) => result,
            (Ok(_), Err(err)) => Err(err),
            (Err(fetch_err), Err(stop_err)) => Err(format!("{fetch_err}; {stop_err}")),
        }
    }

    async fn run_browser_process(
        &self,
        url: &str,
        socks_addr: std::net::SocketAddr,
        display: Option<&std::ffi::OsStr>,
        headless: bool,
    ) -> Result<String, String> {
        let mut command = Command::new("node");
        command.env_clear();
        for key in [
            "PATH",
            "HOME",
            "XAUTHORITY",
            "XDG_RUNTIME_DIR",
            "WAYLAND_DISPLAY",
            "PUPPETEER_EXECUTABLE_PATH",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        if let Some(display) = display {
            command.env("DISPLAY", display);
        }
        command.env("NEWS_BROWSER_MODULE_DIR", env!("CARGO_MANIFEST_DIR"));
        let input = serde_json::to_vec(&serde_json::json!({
            "url": url,
            "socksAddr": socks_addr.to_string(),
            "headless": headless,
        }))
        .map_err(|err| format!("LinkedIn browser input failed: {err}"))?;
        let mut child = command
            .args(["-e", BROWSER_SCRIPT])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .process_group(0)
            .spawn()
            .map_err(|err| format!("LinkedIn browser start failed: {err}"))?;
        let browser_pgid = child.id();
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "LinkedIn browser stderr unavailable".to_string())?;
        let stderr_task = tokio::spawn(Self::collect_browser_stderr(BufReader::new(stderr)));
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "LinkedIn browser stdin unavailable".to_string())?;
        stdin
            .write_all(&input)
            .await
            .map_err(|err| format!("LinkedIn browser input failed: {err}"))?;
        drop(stdin);
        let output = child.wait_with_output().await;
        // Chromium helpers can outlive node; tear down the process group.
        if let Some(pid) = browser_pgid {
            let _ = Command::new("kill")
                .args(["-KILL", &format!("-{pid}")])
                .status()
                .await;
        }
        let stderr = stderr_task
            .await
            .map_err(|err| format!("LinkedIn browser log task failed: {err}"))??;
        let output = output.map_err(|err| format!("LinkedIn browser process failed: {err}"))?;
        if !output.status.success() {
            return Err(format!(
                "LinkedIn browser exited with {}: {}",
                output.status,
                stderr.trim()
            ));
        }
        String::from_utf8(output.stdout)
            .map_err(|err| format!("LinkedIn browser returned invalid UTF-8: {err}"))
    }

    async fn collect_browser_stderr<R: AsyncBufRead + Unpin>(reader: R) -> Result<String, String> {
        let mut lines = reader.lines();
        let mut errors = String::new();
        while let Some(line) = lines
            .next_line()
            .await
            .map_err(|err| format!("LinkedIn browser log read failed: {err}"))?
        {
            if let Some(message) = line.strip_prefix("Puppeteer: ") {
                tracing::info!(message, "LinkedIn Puppeteer");
            } else {
                if !errors.is_empty() {
                    errors.push('\n');
                }
                errors.push_str(&line);
            }
        }
        Ok(errors)
    }
}

/// Headless Chromium by default (no Xvfb). Set `NEWS_BROWSER_HEADLESS=0` for headful.
fn browser_headless_enabled() -> bool {
    std::env::var("NEWS_BROWSER_HEADLESS").map_or(true, |value| {
        let value = value.trim().to_ascii_lowercase();
        !matches!(value.as_str(), "0" | "false" | "off" | "no")
    })
}

fn linkedin_feed(html: &str, profile_url: String, limit: usize) -> NewsFeed {
    let error = if is_linkedin_authwall(html) {
        Some("LinkedIn session expired or unavailable".into())
    } else {
        None
    };
    let items = if error.is_none() {
        parse_linkedin(html, &profile_url, limit)
    } else {
        Vec::new()
    };
    let error = error.or_else(|| {
        items
            .is_empty()
            .then(|| "LinkedIn posts could not be parsed".into())
    });
    NewsFeed {
        items,
        profile_url,
        error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn browser_progress_is_separate_from_failure_details() {
        let logs = b"Puppeteer: Chromium launched\nPuppeteer: LinkedIn navigation HTTP 403\nLinkedIn browser fetch failed: blocked\n";
        let errors = NewsFetcher::collect_browser_stderr(BufReader::new(&logs[..]))
            .await
            .expect("read browser logs");
        assert_eq!(errors, "LinkedIn browser fetch failed: blocked");
    }

    #[test]
    fn linkedin_empty_or_authwall_page_reports_failure() {
        let profile = "https://www.linkedin.com/company/interchouette-itc".to_string();
        let empty = linkedin_feed("<html></html>", profile.clone(), 8);
        assert_eq!(
            empty.error.as_deref(),
            Some("LinkedIn posts could not be parsed")
        );
        let authwall = linkedin_feed(include_str!("fixtures/linkedin_authwall.html"), profile, 8);
        assert_eq!(
            authwall.error.as_deref(),
            Some("LinkedIn session expired or unavailable")
        );
    }

    #[test]
    fn linkedin_company_page_returns_posts() {
        let feed = linkedin_feed(
            include_str!("fixtures/linkedin_itc_company.html"),
            "https://www.linkedin.com/company/interchouette-itc".into(),
            8,
        );
        assert_eq!(feed.items.len(), 1);
        assert!(feed.error.is_none());
    }
}
