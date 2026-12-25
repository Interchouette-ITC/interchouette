//! Google Calendar API v3: freebusy query and event creation as Greg.
//!
//! Auth model: offline OAuth 2.0 refresh token stored in env vars. The chat
//! service never asks the visitor to sign in. Greg consents once during setup.
//!
//! Required env vars:
//!   `GCAL_CLIENT_ID`      - OAuth 2.0 Web client id
//!   `GCAL_CLIENT_SECRET`  - OAuth 2.0 client secret
//!   `GCAL_REFRESH_TOKEN`  - Greg's offline refresh token (from one-time consent)
//!   `GCAL_CALENDAR_ID`    - target calendar, usually "primary"
//!
//! Slot config (must match Google Calendar Appointment schedule settings):
//!   `GCAL_SLOT_MINUTES`   - slot duration in minutes (default 45)
//!   `GCAL_TIMEZONE`       - IANA timezone (default "Europe/Amsterdam")

use std::sync::Arc;

use chrono::{DateTime, Duration, FixedOffset, NaiveDateTime, SecondsFormat, Utc};
use jiff::tz::{AmbiguousOffset, TimeZone as JiffTimeZone};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::RwLock;

const TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";
const FREEBUSY_ENDPOINT: &str = "https://www.googleapis.com/calendar/v3/freeBusy";
const EVENTS_ENDPOINT: &str = "https://www.googleapis.com/calendar/v3/calendars/{id}/events";

/// A meeting request extracted from an `ITCy` conversation.
///
/// The visitor confirms only the start time. Duration and timezone are backend
/// constants (`GCAL_SLOT_MINUTES`, `GCAL_TIMEZONE`) that must match the Google
/// Calendar Appointment schedule configuration.
#[derive(Debug, Clone)]
pub struct BookingRequest {
    pub first_name: String,
    pub last_name: String,
    pub email: String,
    /// ISO 8601 start datetime, no UTC offset (e.g. "2026-08-25T14:00:00").
    pub start: String,
}

/// Result of a calendar write.
#[derive(Debug)]
pub struct BookingConfirmation {
    pub event_id: String,
    pub html_link: String,
}

/// Error prefix used when the requested slot overlaps an existing busy interval.
pub const SLOT_TAKEN_ERROR_PREFIX: &str = "slot_taken:";

/// Cached access token with an expiry guard.
#[derive(Clone, Default)]
struct TokenCache {
    access_token: String,
    /// Unix seconds when the token expires.
    expires_at: u64,
}

/// Google Calendar client backed by an OAuth 2.0 refresh token.
#[derive(Clone)]
pub struct CalendarClient {
    inner: Option<Arc<CalendarInner>>,
}

struct CalendarInner {
    client_id: String,
    client_secret: String,
    refresh_token: String,
    calendar_id: String,
    http: reqwest::Client,
    token: Arc<RwLock<TokenCache>>,
}

impl CalendarClient {
    #[cfg(test)]
    pub(super) const fn disabled() -> Self {
        Self { inner: None }
    }

    /// Construct from env vars. Returns a disabled client when any var is missing.
    #[must_use]
    pub fn from_env() -> Self {
        let get = |k: &str| std::env::var(k).ok().filter(|s| !s.is_empty());
        let (Some(client_id), Some(client_secret), Some(refresh_token)) = (
            get("GCAL_CLIENT_ID"),
            get("GCAL_CLIENT_SECRET"),
            get("GCAL_REFRESH_TOKEN"),
        ) else {
            tracing::info!("CalendarClient disabled (GCAL_CLIENT_ID/SECRET/REFRESH_TOKEN missing)");
            return Self { inner: None };
        };
        let calendar_id = get("GCAL_CALENDAR_ID").unwrap_or_else(|| "primary".into());
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(15))
            .build()
            .unwrap_or_default();
        tracing::info!(calendar_id = %calendar_id, "CalendarClient enabled");
        Self {
            inner: Some(Arc::new(CalendarInner {
                client_id,
                client_secret,
                refresh_token,
                calendar_id,
                http,
                token: Arc::default(),
            })),
        }
    }

    /// Returns `true` when the Calendar API is configured.
    #[must_use]
    pub const fn enabled(&self) -> bool {
        self.inner.is_some()
    }

    /// Query free windows around the requested slot.
    ///
    /// Returns a list of busy intervals for the calendar in `[time_min, time_max)`.
    /// An empty list means the slot is free.
    ///
    /// # Errors
    /// Returns an error if the Calendar API call fails or the client is not configured.
    pub async fn busy_intervals(
        &self,
        time_min: &str,
        time_max: &str,
    ) -> anyhow::Result<Vec<BusyInterval>> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("CalendarClient not configured"))?;
        let tz = slot_timezone();
        let time_min_rfc = resolve_slot_rfc3339(time_min, &tz)?;
        let time_max_rfc = resolve_slot_rfc3339(time_max, &tz)?;
        let token = self.access_token().await?;
        let body = freebusy_body(&inner.calendar_id, &time_min_rfc, &time_max_rfc);
        let freebusy_raw = inner
            .http
            .post(FREEBUSY_ENDPOINT)
            .bearer_auth(&token)
            .json(&body)
            .send()
            .await?;
        if !freebusy_raw.status().is_success() {
            let status = freebusy_raw.status();
            let body_text = freebusy_raw.text().await.unwrap_or_default();
            anyhow::bail!("freebusy.query failed {status}: {body_text}");
        }
        let resp = freebusy_raw.json::<FreeBusyResponse>().await?;
        let busy = resp
            .calendars
            .get(&inner.calendar_id)
            .map_or_default(|c| c.busy.clone());
        Ok(busy)
    }

    /// Create a calendar event as Greg with the visitor as the sole attendee.
    ///
    /// # Errors
    /// Returns an error if the Calendar API call fails, the token refresh fails, or the client
    /// is not configured.
    pub async fn insert_event(&self, req: &BookingRequest) -> anyhow::Result<BookingConfirmation> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("CalendarClient not configured"))?;
        let token = self.access_token().await?;
        let url = EVENTS_ENDPOINT.replace("{id}", &inner.calendar_id);
        let tz = slot_timezone();
        let (start_rfc, end_rfc) = slot_window_rfc3339(&req.start, slot_minutes(), &tz)?;
        let busy = self.busy_intervals(&start_rfc, &end_rfc).await?;
        if overlaps_requested_slot(&start_rfc, &end_rfc, &busy) {
            anyhow::bail!("{SLOT_TAKEN_ERROR_PREFIX} requested slot is already occupied");
        }
        let body = event_insert_body(req, &start_rfc, &end_rfc, &tz);
        // Append sendUpdates as a query param in the URL directly.
        let url_with_params = format!("{url}?sendUpdates=all");
        let resp_raw = inner
            .http
            .post(&url_with_params)
            .bearer_auth(&token)
            .json(&body)
            .send()
            .await?;
        if !resp_raw.status().is_success() {
            let status = resp_raw.status();
            let body_text = resp_raw.text().await.unwrap_or_default();
            anyhow::bail!("Calendar events.insert failed {status}: {body_text}");
        }
        let resp = resp_raw.json::<EventInsertResponse>().await?;
        Ok(BookingConfirmation {
            event_id: resp.id,
            html_link: resp.html_link,
        })
    }

    /// Return a fresh (or cached) access token.
    async fn access_token(&self) -> anyhow::Result<String> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("CalendarClient not configured"))?;
        let now = unix_now();
        {
            let cache = inner.token.read().await;
            if !cache.access_token.is_empty() && cache.expires_at > now + 60 {
                return Ok(cache.access_token.clone());
            }
        }
        let token_raw = inner
            .http
            .post(TOKEN_ENDPOINT)
            .form(&[
                ("client_id", inner.client_id.as_str()),
                ("client_secret", inner.client_secret.as_str()),
                ("refresh_token", inner.refresh_token.as_str()),
                ("grant_type", "refresh_token"),
            ])
            .send()
            .await?;
        if !token_raw.status().is_success() {
            let status = token_raw.status();
            let body_text = token_raw.text().await.unwrap_or_default();
            anyhow::bail!("OAuth token refresh failed {status}: {body_text}");
        }
        let resp = token_raw.json::<TokenResponse>().await?;
        let token = resp.access_token.clone();
        let expires_at = now + u64::from(resp.expires_in.saturating_sub(30));
        *inner.token.write().await = TokenCache {
            access_token: resp.access_token,
            expires_at,
        };
        Ok(token)
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn overlaps_requested_slot(start: &str, end: &str, busy: &[BusyInterval]) -> bool {
    busy.iter()
        .any(|it| interval_overlaps(start, end, &it.start, &it.end))
}

fn freebusy_body(calendar_id: &str, time_min: &str, time_max: &str) -> serde_json::Value {
    json!({
        "timeMin": time_min,
        "timeMax": time_max,
        "items": [{ "id": calendar_id }]
    })
}

fn event_insert_body(
    req: &BookingRequest,
    start_rfc3339: &str,
    end_rfc3339: &str,
    time_zone: &str,
) -> serde_json::Value {
    json!({
        "summary": format!("Meeting with {} {}", req.first_name, req.last_name),
        "start": { "dateTime": start_rfc3339, "timeZone": time_zone },
        "end":   { "dateTime": end_rfc3339,   "timeZone": time_zone },
        "attendees": [{
            "email":       req.email,
            "displayName": format!("{} {}", req.first_name, req.last_name),
        }],
        "sendUpdates": "all"
    })
}

fn interval_overlaps(a_start: &str, a_end: &str, b_start: &str, b_end: &str) -> bool {
    if let (Ok(a_s), Ok(a_e), Ok(b_s), Ok(b_e)) = (
        DateTime::parse_from_rfc3339(a_start),
        DateTime::parse_from_rfc3339(a_end),
        DateTime::parse_from_rfc3339(b_start),
        DateTime::parse_from_rfc3339(b_end),
    ) {
        return a_s < b_e && a_e > b_s;
    }
    a_start < b_end && a_end > b_start
}

// ---- API response shapes ----

#[derive(Debug, Deserialize)]
struct FreeBusyResponse {
    calendars: std::collections::HashMap<String, CalendarBusy>,
}

#[derive(Debug, Deserialize)]
struct CalendarBusy {
    busy: Vec<BusyInterval>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct BusyInterval {
    pub start: String,
    pub end: String,
}

/// Keywords that suggest the visitor wants to schedule a meeting.
const SCHEDULING_NEEDLES: &[&str] = &[
    "meet",
    "meeting",
    "book",
    "booking",
    "appointment",
    "schedule",
    "calend",
    "call with",
    "slot",
    "afspraak",
    "rendez-vous",
    "rendezvous",
    "disponib",
    "availability",
    "available",
];

/// True when the visitor message looks like a scheduling / booking request.
#[must_use]
pub fn looks_like_scheduling_intent(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    SCHEDULING_NEEDLES.iter().any(|n| lower.contains(n))
}

/// Format busy intervals for LLM / MCP text (capped).
#[must_use]
pub fn format_busy_snippet(busy: &[BusyInterval], time_min: &str, time_max: &str) -> String {
    use std::fmt::Write as _;
    let tz = slot_timezone();
    let mins = slot_minutes();
    let mut out = format!(
        "Calendar busy intervals ({tz}, slots {mins} min) from {time_min} to {time_max}:\n"
    );
    if busy.is_empty() {
        out.push_str("(none listed - treat as mostly free; still confirm before booking)\n");
        return out;
    }
    for it in busy.iter().take(40) {
        let _ = writeln!(out, "- {} -> {}", it.start, it.end);
    }
    if busy.len() > 40 {
        let _ = writeln!(out, "... and {} more busy blocks", busy.len() - 40);
    }
    out.push_str(
        "Do not invent free slots that conflict with these busy blocks. \
         Prefer proposing times outside them.\n",
    );
    out
}

/// RFC3339 UTC window covering the next `days` days from now (for away-mode hints).
#[must_use]
pub fn upcoming_freebusy_window(days: i64) -> (String, String) {
    let start = Utc::now();
    let end = start + Duration::days(days.max(1));
    (
        start.to_rfc3339_opts(SecondsFormat::Secs, true),
        end.to_rfc3339_opts(SecondsFormat::Secs, true),
    )
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: u32,
}

#[derive(Debug, Deserialize)]
struct EventInsertResponse {
    id: String,
    #[serde(rename = "htmlLink")]
    html_link: String,
}

// ---- Slot config ----

/// Slot duration in minutes from `GCAL_SLOT_MINUTES` (default 45 to match the
/// Google Calendar Appointment schedule configuration).
#[must_use]
pub fn slot_minutes() -> u32 {
    std::env::var("GCAL_SLOT_MINUTES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(45)
}

/// IANA timezone from `GCAL_TIMEZONE` (default "Europe/Amsterdam").
#[must_use]
pub fn slot_timezone() -> String {
    std::env::var("GCAL_TIMEZONE")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Europe/Amsterdam".into())
}

fn parse_timezone(tz_name: &str) -> anyhow::Result<JiffTimeZone> {
    JiffTimeZone::get(tz_name.trim())
        .map_err(|_| anyhow::anyhow!("invalid IANA timezone: {tz_name}"))
}

fn parse_naive_datetime(input: &str) -> anyhow::Result<NaiveDateTime> {
    let trimmed = input.trim();
    NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M"))
        .map_err(|e| anyhow::anyhow!("invalid start datetime '{input}': {e}"))
}

fn format_fixed_rfc3339(dt: DateTime<FixedOffset>) -> String {
    let use_z = dt.offset().local_minus_utc() == 0;
    dt.to_rfc3339_opts(SecondsFormat::Secs, use_z)
}

fn resolve_datetime_in_tz(input: &str, tz_name: &str) -> anyhow::Result<ParsedSlot> {
    let trimmed = input.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Ok(ParsedSlot::Fixed(dt));
    }
    let tz = parse_timezone(tz_name)?;
    let naive = parse_naive_datetime(trimmed)?;
    let civil: jiff::civil::DateTime = naive
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string()
        .parse()
        .map_err(|e| anyhow::anyhow!("invalid start datetime '{input}': {e}"))?;
    let offset = match tz.to_ambiguous_zoned_datetime(civil).offset() {
        AmbiguousOffset::Unambiguous { offset } => offset,
        AmbiguousOffset::Fold { before, .. } => before,
        AmbiguousOffset::Gap { .. } => {
            anyhow::bail!("non-existent local time '{input}' in timezone '{tz_name}'")
        }
    };
    let zoned = offset
        .to_timestamp(civil)
        .map_err(|e| anyhow::anyhow!("invalid start datetime '{input}': {e}"))?
        .to_zoned_datetime(tz);
    Ok(ParsedSlot::Zoned(zoned))
}

enum ParsedSlot {
    Fixed(DateTime<FixedOffset>),
    Zoned(jiff::ZonedDateTime),
}

impl ParsedSlot {
    fn to_rfc3339(&self) -> String {
        match self {
            Self::Fixed(dt) => format_fixed_rfc3339(*dt),
            Self::Zoned(zdt) => zdt.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string(),
        }
    }

    fn plus_minutes(&self, minutes: u32) -> anyhow::Result<Self> {
        let mins = i64::from(minutes);
        match self {
            Self::Fixed(dt) => Ok(Self::Fixed(*dt + Duration::minutes(mins))),
            Self::Zoned(zdt) => {
                let next_ts = zdt
                    .timestamp()
                    .checked_add(jiff::SignedDuration::from_mins(mins))
                    .map_err(|e| anyhow::anyhow!("end time overflow: {e}"))?;
                Ok(Self::Zoned(
                    next_ts.to_zoned_datetime(zdt.time_zone().clone()),
                ))
            }
        }
    }
}

/// Normalize a slot datetime to RFC 3339 with an explicit UTC offset.
///
/// Strings that already carry an offset (e.g. `Z` or `+01:00`) keep their instant and offset.
/// Naive strings (`YYYY-MM-DDTHH:MM:SS` or `YYYY-MM-DDTHH:MM`) are interpreted in `tz_name`.
/// On fall-back DST ambiguity, the earliest offset is chosen; spring-forward gaps return an error.
///
/// # Errors
/// Returns an error if `tz_name` is unknown, `input` cannot be parsed, or the local time does
/// not exist because of a DST spring-forward transition.
pub fn resolve_slot_rfc3339(input: &str, tz_name: &str) -> anyhow::Result<String> {
    Ok(resolve_datetime_in_tz(input, tz_name)?.to_rfc3339())
}

/// Build an RFC 3339 `(start, end)` window by adding `duration_minutes` to start.
///
/// Naive datetimes are interpreted in `tz_name`; adding minutes uses timezone-aware instants so
/// DST transitions and midnight crossings produce accurate offsets and dates.
///
/// # Errors
/// Returns an error when `tz_name` is invalid, `start` cannot be parsed, or the local time falls
/// inside a DST spring-forward gap.
pub fn slot_window_rfc3339(
    start: &str,
    duration_minutes: u32,
    tz_name: &str,
) -> anyhow::Result<(String, String)> {
    let start_dt = resolve_datetime_in_tz(start, tz_name)?;
    let end_dt = start_dt.plus_minutes(duration_minutes)?;
    Ok((start_dt.to_rfc3339(), end_dt.to_rfc3339()))
}

/// Current date instruction line for the chat system prompt, evaluated in `GCAL_TIMEZONE`
/// (default "Europe/Amsterdam").
#[must_use]
pub fn current_date_line() -> String {
    let tz_name = slot_timezone();
    format_current_date_line(Utc::now(), &tz_name)
}

pub fn format_current_date_line(now_utc: DateTime<Utc>, tz_name: &str) -> String {
    let (tz, resolved_name) = parse_timezone(tz_name).map_or_else(
        |_| {
            (
                JiffTimeZone::get("Europe/Amsterdam").unwrap_or(JiffTimeZone::UTC),
                "Europe/Amsterdam",
            )
        },
        |tz| (tz, tz_name.trim()),
    );
    let ts =
        jiff::Timestamp::from_second(now_utc.timestamp()).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    let local = ts.to_zoned_datetime(tz);
    let label = local.time_zone().iana_name().unwrap_or(resolved_name);
    format!(
        "Today is {} ({label}). Resolve relative dates (today, tomorrow, next week) and          missing years from this date; if a month/day has already passed this year,          use next year.",
        local.strftime("%A, %Y-%m-%d"),
    )
}

/// Compute end datetime by adding `duration_minutes` to a naive ISO 8601 start.
///
/// Accepts `"YYYY-MM-DDTHH:MM:SS"` or `"YYYY-MM-DDTHH:MM"`. Returns the same format.
///
/// # Errors
/// Returns an error when the start string is malformed or the end overflows midnight.
#[cfg(test)]
fn end_time(start: &str, duration_minutes: u32) -> anyhow::Result<String> {
    let (date_part, time_part) = start
        .split_once('T')
        .ok_or_else(|| anyhow::anyhow!("invalid start datetime: {start}"))?;
    let parts: Vec<u32> = time_part
        .split(':')
        .map(str::parse::<u32>)
        .collect::<Result<_, _>>()
        .map_err(|e| anyhow::anyhow!("invalid time: {e}"))?;
    let (h, m, s) = match parts.as_slice() {
        [h, m] => (*h, *m, 0u32),
        [h, m, s] => (*h, *m, *s),
        _ => anyhow::bail!("unexpected time parts in: {start}"),
    };
    let total_mins = h * 60 + m + duration_minutes;
    let nh = total_mins / 60;
    let nm = total_mins % 60;
    if nh >= 24 {
        anyhow::bail!("end time overflows midnight for start {start}");
    }
    Ok(format!("{date_part}T{nh:02}:{nm:02}:{s:02}"))
}

// ---- Booking intent extraction ----

/// Signal emitted by the LLM inside its reply when booking details are complete.
///
/// Format: `[[BOOKING: first=...|last=...|email=...|start=...]]`
///
/// The visitor confirms only the start time. The backend derives end time and
/// timezone from `GCAL_SLOT_MINUTES` and `GCAL_TIMEZONE` env vars.
/// The backend strips this tag from the visible reply before sending to the visitor.
const BOOKING_TAG_PREFIX: &str = "[[BOOKING:";
const BOOKING_TAG_SUFFIX: &str = "]]";

/// Extract a `BookingRequest` from the LLM reply if it contains a booking tag.
/// Returns `None` if the tag is absent or any required field is missing.
#[must_use]
pub fn extract_booking_tag(reply: &str) -> Option<BookingRequest> {
    let tag_start = reply.find(BOOKING_TAG_PREFIX)?;
    let inner_start = tag_start + BOOKING_TAG_PREFIX.len();
    let inner_end = reply[inner_start..].find(BOOKING_TAG_SUFFIX)? + inner_start;
    let inner = reply[inner_start..inner_end].trim();
    let mut first = None::<String>;
    let mut last = None::<String>;
    let mut email = None::<String>;
    let mut start = None::<String>;
    for part in inner.split('|') {
        let part = part.trim();
        if let Some(v) = part.strip_prefix("first=") {
            first = Some(v.trim().to_string());
        } else if let Some(v) = part.strip_prefix("last=") {
            last = Some(v.trim().to_string());
        } else if let Some(v) = part.strip_prefix("email=") {
            email = Some(v.trim().to_string());
        } else if let Some(v) = part.strip_prefix("start=") {
            start = Some(v.trim().to_string());
        }
    }
    Some(BookingRequest {
        first_name: first.filter(|s| !s.is_empty())?,
        last_name: last.filter(|s| !s.is_empty())?,
        email: email.filter(|s| !s.is_empty())?,
        start: start.filter(|s| !s.is_empty())?,
    })
}

/// Strip the booking tag from the LLM reply so the visitor never sees the raw tag.
#[must_use]
pub fn strip_booking_tag(reply: &str) -> String {
    let Some(start) = reply.find(BOOKING_TAG_PREFIX) else {
        return reply.to_string();
    };
    let inner_start = start + BOOKING_TAG_PREFIX.len();
    let Some(rel_end) = reply[inner_start..].find(BOOKING_TAG_SUFFIX) else {
        return reply.to_string();
    };
    let end = inner_start + rel_end + BOOKING_TAG_SUFFIX.len();
    let before = reply[..start].trim_end();
    let after = reply[end..].trim_start();
    if before.is_empty() {
        after.to_string()
    } else if after.is_empty() {
        before.to_string()
    } else {
        format!("{before} {after}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_end_time_basic() {
        assert_eq!(
            end_time("2026-08-25T14:00:00", 90).unwrap(),
            "2026-08-25T15:30:00"
        );
        assert_eq!(
            end_time("2026-08-25T10:00:00", 90).unwrap(),
            "2026-08-25T11:30:00"
        );
    }

    #[test]
    fn test_end_time_overflow() {
        assert!(end_time("2026-08-25T23:00:00", 90).is_err());
    }

    #[test]
    fn test_extract_booking_tag_full() {
        let reply = "Great, let me book that.\n\
            [[BOOKING: first=Alice|last=Smith|email=alice@example.com|start=2026-08-25T14:00:00]]\n\
            I will confirm once done.";
        let req = extract_booking_tag(reply).unwrap();
        assert_eq!(req.first_name, "Alice");
        assert_eq!(req.last_name, "Smith");
        assert_eq!(req.email, "alice@example.com");
        assert_eq!(req.start, "2026-08-25T14:00:00");
    }

    #[test]
    fn test_extract_booking_tag_missing_field() {
        assert!(extract_booking_tag("[[BOOKING: first=Alice|last=Smith|email=a@b.com]]").is_none());
    }

    #[test]
    fn test_extract_booking_tag_missing() {
        assert!(extract_booking_tag("no tag here").is_none());
    }

    #[test]
    fn test_strip_booking_tag_middle() {
        let reply = "Great. [[BOOKING: first=A|last=B|email=c@d.com|start=2026-01-01T10:00:00]] I will confirm.";
        assert_eq!(strip_booking_tag(reply), "Great. I will confirm.");
    }

    #[test]
    fn test_strip_booking_tag_none() {
        assert_eq!(strip_booking_tag("hello"), "hello");
    }

    #[test]
    fn overlap_detection_flags_busy_slot() {
        let busy = vec![BusyInterval {
            start: "2026-08-21T16:30:00".to_string(),
            end: "2026-08-21T17:30:00".to_string(),
        }];
        assert!(overlaps_requested_slot(
            "2026-08-21T17:00:00",
            "2026-08-21T18:30:00",
            &busy,
        ));
    }

    #[test]
    fn overlap_detection_accepts_free_slot() {
        let busy = vec![BusyInterval {
            start: "2026-08-21T16:30:00".to_string(),
            end: "2026-08-21T17:30:00".to_string(),
        }];
        assert!(!overlaps_requested_slot(
            "2026-08-21T17:30:00",
            "2026-08-21T19:00:00",
            &busy,
        ));
    }

    #[test]
    fn scheduling_intent_detects_booking_words() {
        assert!(looks_like_scheduling_intent(
            "Can we book a call next week?"
        ));
        assert!(looks_like_scheduling_intent("Ik wil een afspraak"));
        assert!(!looks_like_scheduling_intent("Tell me about Rust Wasm"));
    }

    #[test]
    fn busy_snippet_lists_intervals() {
        let text = format_busy_snippet(
            &[BusyInterval {
                start: "2026-08-21T10:00:00Z".into(),
                end: "2026-08-21T11:00:00Z".into(),
            }],
            "2026-08-21T00:00:00Z",
            "2026-08-28T00:00:00Z",
        );
        assert!(text.contains("2026-08-21T10:00:00Z"));
        assert!(text.contains("busy intervals"));
    }

    #[test]
    fn resolve_slot_rfc3339_winter_and_summer_amsterdam() {
        assert_eq!(
            resolve_slot_rfc3339("2027-01-06T11:00:00", "Europe/Amsterdam").unwrap(),
            "2027-01-06T11:00:00+01:00"
        );
        assert_eq!(
            resolve_slot_rfc3339("2026-07-06T11:00:00", "Europe/Amsterdam").unwrap(),
            "2026-07-06T11:00:00+02:00"
        );
        assert_eq!(
            resolve_slot_rfc3339("2027-01-06T11:00", "Europe/Amsterdam").unwrap(),
            "2027-01-06T11:00:00+01:00"
        );
    }

    #[test]
    fn resolve_slot_rfc3339_preserves_offsets_and_utc() {
        assert_eq!(
            resolve_slot_rfc3339("2027-01-06T10:00:00Z", "Europe/Amsterdam").unwrap(),
            "2027-01-06T10:00:00Z"
        );
        assert_eq!(
            resolve_slot_rfc3339("2027-01-06T11:00:00+01:00", "Europe/Amsterdam").unwrap(),
            "2027-01-06T11:00:00+01:00"
        );
    }

    #[test]
    fn resolve_slot_rfc3339_dst_and_validation() {
        // Spring-forward gap in Europe/Amsterdam (2026-03-29 02:00 -> 03:00).
        assert!(resolve_slot_rfc3339("2026-03-29T02:30:00", "Europe/Amsterdam").is_err());
        // Fall-back ambiguous hour picks the earliest (+02:00).
        assert_eq!(
            resolve_slot_rfc3339("2026-10-25T02:30:00", "Europe/Amsterdam").unwrap(),
            "2026-10-25T02:30:00+02:00"
        );
        assert!(resolve_slot_rfc3339("2027-01-06T11:00:00", "Mars/Olympus").is_err());
        assert!(resolve_slot_rfc3339("not-a-date", "Europe/Amsterdam").is_err());
    }

    #[test]
    fn slot_window_rfc3339_handles_normal_dst_and_midnight() {
        assert_eq!(
            slot_window_rfc3339("2027-01-06T11:00:00", 45, "Europe/Amsterdam").unwrap(),
            (
                "2027-01-06T11:00:00+01:00".to_string(),
                "2027-01-06T11:45:00+01:00".to_string(),
            )
        );
        // 45 minutes across the spring-forward jump lands at 03:30+02:00.
        assert_eq!(
            slot_window_rfc3339("2026-03-29T01:45:00", 45, "Europe/Amsterdam").unwrap(),
            (
                "2026-03-29T01:45:00+01:00".to_string(),
                "2026-03-29T03:30:00+02:00".to_string(),
            )
        );
        // Crosses midnight cleanly instead of failing.
        assert_eq!(
            slot_window_rfc3339("2027-01-06T23:30:00", 45, "Europe/Amsterdam").unwrap(),
            (
                "2027-01-06T23:30:00+01:00".to_string(),
                "2027-01-07T00:15:00+01:00".to_string(),
            )
        );
    }

    #[test]
    fn overlap_detection_compares_mixed_offsets_and_utc() {
        // 11:00+01:00 == 10:00Z; 11:45+01:00 == 10:45Z.
        let busy_same = vec![BusyInterval {
            start: "2027-01-06T10:30:00Z".into(),
            end: "2027-01-06T11:00:00Z".into(),
        }];
        assert!(overlaps_requested_slot(
            "2027-01-06T11:00:00+01:00",
            "2027-01-06T11:45:00+01:00",
            &busy_same,
        ));

        // 11:00Z == 12:00+01:00, after the slot ends (lexicographic comparison would be wrong).
        let busy_after = vec![BusyInterval {
            start: "2027-01-06T11:00:00Z".into(),
            end: "2027-01-06T12:00:00Z".into(),
        }];
        assert!(!overlaps_requested_slot(
            "2027-01-06T11:00:00+01:00",
            "2027-01-06T11:45:00+01:00",
            &busy_after,
        ));
    }

    #[test]
    fn request_bodies_carry_rfc3339_offsets() {
        let (start, end) =
            slot_window_rfc3339("2027-01-06T11:00:00", 45, "Europe/Amsterdam").unwrap();
        let fb = freebusy_body("primary", &start, &end);
        assert_eq!(fb["timeMin"], "2027-01-06T11:00:00+01:00");
        assert_eq!(fb["timeMax"], "2027-01-06T11:45:00+01:00");

        let req = BookingRequest {
            first_name: "Ada".into(),
            last_name: "Lovelace".into(),
            email: "ada@example.com".into(),
            start: "2027-01-06T11:00:00".into(),
        };
        let ev = event_insert_body(&req, &start, &end, "Europe/Amsterdam");
        assert_eq!(ev["start"]["dateTime"], "2027-01-06T11:00:00+01:00");
        assert_eq!(ev["start"]["timeZone"], "Europe/Amsterdam");
        assert_eq!(ev["end"]["dateTime"], "2027-01-06T11:45:00+01:00");
        assert_eq!(ev["end"]["timeZone"], "Europe/Amsterdam");
    }

    #[test]
    fn format_current_date_line_rolls_over_in_amsterdam() {
        let utc_late = DateTime::parse_from_rfc3339("2026-12-24T23:30:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let line = format_current_date_line(utc_late, "Europe/Amsterdam");
        assert!(line.contains("Today is Friday, 2026-12-25 (Europe/Amsterdam)."));
        assert!(line.contains("Resolve relative dates"));
        assert!(line.contains("already passed"));

        let utc_summer = DateTime::parse_from_rfc3339("2026-07-06T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let summer = format_current_date_line(utc_summer, "Europe/Amsterdam");
        assert!(summer.contains("Today is Monday, 2026-07-06 (Europe/Amsterdam)."));
    }
}
