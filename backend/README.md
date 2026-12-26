# Interchouette API (`backend/`)

HTTP API for the public site: visitor chat (WebSocket), news JSON/RSS/Atom, booking proxy.

Public hostname: **`https://api.interchouette.net`**.
The unused `chat.interchouette.net` alias is retired.

**No chat database.** Durable retrieval is the bot↔Greg Slack DM. Away mode must call the remote MCP HTTP API; it does not open `interchouette.db`.

## Public OpenAPI

`GET https://api.interchouette.net/openapi.json` (local: `http://127.0.0.1:8080/openapi.json`) documents the public subset only:

- `GET /health`
- `GET /ready`
- `GET /v1/presence`
- `GET /v1/news`
- `GET /v1/news/rss.xml`
- `GET /v1/news/atom.xml`
- `GET /v1/news/archive`
- `GET /v1/news/archive/{week_id}`

Session, WebSocket, and `/v1/book` stay implemented but are omitted from the public document.

## Env

| Variable                    | Role                                                                                                                                                                                                   |
| --------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `CHAT_ENV`                  | Slack label: `local` / `e2e` / `prod` (default: `prod` if `PORT` set, else `local`). `local` never posts to Slack (avoids agent-restart spam). Non-prod thread headers are wrapped with warning marks. |
| `CHAT_LISTEN`               | Bind address (default `0.0.0.0:8080`)                                                                                                                                                                  |
| `CHAT_FORCE_MODE`           | `live` or `away` (local/tests)                                                                                                                                                                         |
| `SLACK_BOT_TOKEN`           | Bot token (`xoxb-…`): presence, open DM, post to Greg                                                                                                                                                  |
| `SLACK_APP_TOKEN`           | App token (`xapp-…`): Socket Mode so Greg DM replies reach the widget                                                                                                                                  |
| `GREG_SLACK_USER_ID`        | Greg's Slack user id                                                                                                                                                                                   |
| `OPENROUTER_API_KEY`        | Away LLM (required)                                                                                                                                                                                    |
| `OPENROUTER_MODEL`          | Away model id (required), e.g. `google/gemini-3.8-flash`. If that id is delisted, retries `google/gemini-3.8-flash` once                                                                               |
| `LLM_GUARD_ENABLED`         | Away LLM input/output scanners (default on; set `false` to disable)                                                                                                                                    |
| `LLM_GUARD_MODE`            | `log_only` scans and logs without blocking                                                                                                                                                             |
| `BOOKING_SCHEDULE_URL`      | Public appointment page. When set, ITCy sends this link for meetings                                                                                                                                   |
| `CHAT_PLAYLIST_AFTER_TURNS` | Away mode: after N visitor turns (default 3), ITCy may emit `[[PLAYLIST: play]]` once                                                                                                                  |
| `MCP_URL`                   | Interchouette MCP Streamable HTTP URL (default `https://mcp.interchouette.net/`)                                                                                                                       |
| `MCP_CHAT_TOKEN`            | Shared token required by MCP booking/calendar proxies; must match the MCP service                                                                                                                      |
| `GCAL_CLIENT_ID`            | Google Calendar OAuth client id                                                                                                                                                                        |
| `GCAL_CLIENT_SECRET`        | Google Calendar OAuth client secret                                                                                                                                                                    |
| `GCAL_REFRESH_TOKEN`        | Google Calendar offline refresh token; all three OAuth variables are required to enable calendar access                                                                                                |
| `GCAL_CALENDAR_ID`          | Target Google Calendar (default `primary`)                                                                                                                                                             |
| `GCAL_SLOT_MINUTES`         | Booking duration in minutes (default `45`); must match the appointment schedule                                                                                                                        |
| `GCAL_TIMEZONE`             | Booking IANA timezone (default `Europe/Amsterdam`); must match the appointment schedule                                                                                                                |
| `CORS_ORIGIN`               | Browser origin (default `https://interchouette.net`)                                                                                                                                                   |
| `NEWS_CACHE_TTL_SECS`       | News feed cache lifetime in seconds (default `86400`, 24 hours)                                                                                                                                        |
| `NEWS_FETCH_LIMIT`          | Max posts per feed on `/v1/news` (default `8`)                                                                                                                                                         |
| `NEWS_LIVE_SCRAPE`          | Live LinkedIn/X scrape (Tor + Chromium). Set `0`/`false`/`off` to serve the SQLite archive only (news then never updates)                                                                              |
| `NEWS_BROWSER_HEADLESS`     | Chromium headless mode (default on). Set `0` for headful + Xvfb                                                                                                                                        |
| `NEWS_DB`                   | Optional override for archive SQLite path (default `/app/db/news.db` in Docker, else `db/news.db`)                                                                                                     |
| `NEWS_GITHUB_TOKEN`         | PAT for Contents API sync (API service only; not the static www site)                                                                                                                                  |
| `X_BEARER_TOKEN`            | X API v2 bearer token used to read the ITC X timeline for `/v1/news`; when unset, X falls back to archived posts |

`NEWS_GITHUB_REPO`, `NEWS_GITHUB_PATH`, and `NEWS_GITHUB_BRANCH` default in code to `Interchouette-ITC/interchouette`, `db/news.db`, and `dev` (same branch Render builds from). Override only for forks or experiments. Do **not** point sync at another branch: the image bakes `db/news.db` from the deploy branch on each build.

`DATABASE_URL` and `KNOWLEDGE_MCP_URL` are not used by this backend.
The news archive uses `NEWS_DB` (SQLite), and the knowledge client uses `MCP_URL`.

`GET /v1/news` (and RSS/Atom siblings) share one in-memory cache across locales (default 24 hours). Boot loads SQLite into a **fallback** slot only (no Chromium, no TTL). A successful live scrape starts the normal TTL; archive data never counts as fresh. On the VPS, a daily root cron (`make refresh-news` in itc-vps, 01:30) requests `/v1/news` after the 23-hour TTL so one scrape runs every day. When live data is missing/expired (for example after a restart), requests return cached/archived data immediately and start one background scrape (never more than one at a time, and at most one attempt per hour), so a slow or blocked LinkedIn never stalls the API or relaunches Chromium per request. Successful scrapes **merge** into SQLite (by stable post id; ISO week from `published_at`; keep 52 weeks). When `NEWS_GITHUB_TOKEN` is set on the API, it **pulls** `db/news.db` on boot and **pushes** after a merge that changed rows. The `/news` page and `/archive` call this API. LinkedIn is scraped anonymously over Tor (no session cookie).

Each live LinkedIn scrape starts a fresh Tor process and uses Puppeteer through
its local SOCKS proxy (headless by default; set `NEWS_BROWSER_HEADLESS=0` for
headful + Xvfb). X posts come from the X API v2 user timeline
(`GET /2/users/:id/tweets`, retweets excluded, full text from `note_tweet`),
authenticated with `X_BEARER_TOKEN`. Each refresh asks for up to 100 posts and
merges them into the archive before the live response is trimmed to
`NEWS_FETCH_LIMIT`, so missed days are caught up. If `X_BEARER_TOKEN` is unset or
the API fails, X falls back to archived posts and the log names the problem
without the token. The Docker image
includes Tor, Chromium, and Xvfb. For local runs, install Node.js 22.12 or newer,
run `npm ci` in `backend`, and provide `tor` on `PATH` and Chromium at
`/usr/bin/chromium`. Set `PUPPETEER_EXECUTABLE_PATH` to use another Chromium
executable. If the browser or Tor fails, LinkedIn falls back to archive rows.
Cloudflare may still block browser requests.
The API logs the start of each refresh, Tor bootstrap, Puppeteer launch and
navigation status, and the number of successfully parsed LinkedIn posts.
Failed refreshes log the error and whether cached or archived posts were used.
Chromium's sandbox requires user namespaces. A local Docker test succeeded
with `--security-opt seccomp=unconfined`, which disables Docker's seccomp
filter for the whole container; the default Docker profile blocked the browser.
Render support for this setting has not been verified.

When a source fails, the API keeps its most recent cached posts or restores its
latest archived posts, retaining the source error so clients can identify stale
content. A successful refresh of the other source remains independent. This
fallback does not restore live access to LinkedIn or X.

### Local news archive

```bash
NEWS_DB=db/news.db   # optional; this is already the local default
```

GitHub sync needs only `NEWS_GITHUB_TOKEN` on the deployed API service.

Bot OAuth scopes for DM + presence: `im:write`, `chat:write`, `users:read`, `dnd:read`, plus `im:history` for Socket Mode inbound.

Chat live when Slack presence is `active` and DND is not in effect now (inside `next_dnd_*` window and/or snooze). Bare `dnd_enabled` outside that window is ignored.

Live replies: Greg answers in the bot DM thread (Socket Mode). No visitor-facing “message sent” system line.

## VPS deployment

Chat CI publishes `ghcr.io/interchouette-itc/interchouette-api:dev` and
`:latest` from `backend/Dockerfile` after Rust checks pass on `dev`. The
workflow can also be dispatched manually on `dev`. Browser packages are built
in a separate image job, not installed by the Rust lint/test job. The workflow
uses `GITHUB_TOKEN` with package write permission and no longer calls the API
Render deploy hook. Make the package public after first publication for
unauthenticated VPS pulls.

The `itc-vps` deployment uses `/srv/api.interchouette/.env`, a persistent news
volume, and an Apache HTTP/WebSocket proxy for the API hostname. Keep
`CHAT_BACKEND_URL=https://api.interchouette.net` on MCP; no website URL change
is needed. Preserve the existing Slack, OpenRouter, calendar, and news sync
settings. Only one production backend may run with the Slack credentials;
stop Render before starting the VPS backend. Existing sessions are in memory
and must reconnect. Verify the latest news archive was synced or backed up.
With `NEWS_GITHUB_TOKEN`, startup still replaces the local news database with
the GitHub copy; persistent storage does not change that behavior.

The VPS Compose configuration uses `seccomp=unconfined` only for this API
container to support the tested Chromium sandbox. This reduces container
isolation and does not guarantee LinkedIn access.

## Previous Render deployment

Website static site stays separate. This API needs its **own** web service (WebSockets; free tier sleep breaks them).

1. Build `backend/Dockerfile` (context = repo root) → Docker web service from Git.
2. Custom domain **`api.interchouette.net`** → that service. The former **`chat.interchouette.net`** alias is retired.
3. Env on the service (all required): `CHAT_ENV=prod`, `SLACK_BOT_TOKEN`, `SLACK_APP_TOKEN`, `GREG_SLACK_USER_ID`, `OPENROUTER_API_KEY`, `OPENROUTER_MODEL=google/gemini-3.8-flash`, `MCP_URL=https://mcp.interchouette.net/`, `CORS_ORIGIN=https://interchouette.net`. Set `BOOKING_SCHEDULE_URL` to the public appointment page so ITCy can send that link. Prefer `PORT` from the host (binary picks it up when `CHAT_LISTEN` is unset). Slack thread headers include `env=prod|local|e2e`.
4. Slack app: Socket Mode on; scopes include `dnd:read`.
5. Static site: CI on `dev` posts the Render deploy hook after checks (`RENDER_DEPLOY_HOOK_URL`). Keep Render Auto-Deploy **Off**. Widget and news call `https://api.interchouette.net`.
6. Chat API: Render Auto-Deploy **Off**. The former `RENDER_DEPLOY_HOOK_URL_API` step has been replaced by GHCR publication; the workflow does not redeploy Render or the VPS. Database-only bot commits do not trigger the chat image workflow.
7. MCP env `CHAT_BACKEND_URL` (booking / `get_news`) should be `https://api.interchouette.net`.

## Local

Create a repo-root `.env` with the variables above (Slack, `OPENROUTER_API_KEY`, `OPENROUTER_MODEL`, `MCP_URL`, optional `BOOKING_SCHEDULE_URL`). The binary loads repo-root `.env` on start (does not override vars already in the shell).

`CHAT_ENV=local` does not open Slack Socket Mode (that connection stays on prod). It also does **not** post visitor threads to Slack (agent restarts must not spam Greg). Greg replies on local are only useful when Slack is enabled for another env.

```bash
cargo run --manifest-path backend/Cargo.toml
```
