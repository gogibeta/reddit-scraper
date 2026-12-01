# Reddit Scraper (Rust Edition — Ultra-Fast & Low-RAM)

A ground-up, super-optimized Rust rewrite of **Reddit Scraper** delivering all **40 Reddit API endpoints** (plus a direct CLI mode) in a single **4.5 MB** native binary using **~6 MB RAM** at runtime — zero Python, zero Chromium, zero Xvfb.

---

## Performance & Footprint

| Metric | Previous Python + Browser Stack | Rust Edition (`v2.0.0`) |
| :--- | :--- | :--- |
| **Binary / Runtime Size** | Python 3.12 + Chromium + Xvfb (>1 GB image) | **4.5 MB** single binary (~20 MB distroless Docker image) |
| **Idle Server RAM (RSS)** | ~300–600 MB (with Chromium + Xvfb) | **~6 MB** (`6,212 KB` measured on Linux x86_64) |
| **Concurrency Model** | 16-thread Cheroot WSGI (GIL-bound) | Full async `tokio` + `axum` + bounded 6-way batch fanout |
| **Startup Time** | Seconds | **< 10 ms** |

### Optimizations Applied

- **Tiny release profile (`Cargo.toml`):** `opt-level = "z"`, full link-time optimization (`lto = true`), `codegen-units = 1`, `panic = "abort"`, and symbol stripping (`strip = true`).
- **Minimal crate feature sets:** Disabled default features on `tokio`, `axum`, `reqwest`, `regex`, `chrono`, and `uuid`; omitted heavy CLI parser crates (`clap`) in favor of zero-overhead `std::env::args` routing.
- **Connection & Token Reuse:** Single shared `reqwest::Client` (`rustls-tls`, gzip/brotli/deflate, `pool_max_idle_per_host(8)`) with an `Arc<RwLock<CachedToken>>` caching Reddit's 23-hour anonymous Android OAuth bearer token across all concurrent requests and automatically refreshing on `401` / `403` / `429` / security walls.
- **Bounded Memory Batching:** `/posts/batch`, `/subreddits/batch`, and `/users/batch` stream requests via `futures_util::stream::buffer_unordered(6)` so memory stays flat even on 100-item batches.

---

## Quick Start

### 1. Build & Install

Requires **Rust 1.80+** (`rustup` / `cargo`):

```bash
git clone https://github.com/gogibeta/reddit-scraper.git
cd reddit-scraper
cargo build --release
# Binary: target/release/reddit-scraper (4.5 MB)
```

Or install globally:

```bash
cargo install --path .
```

### 2. Run as HTTP API Server

```bash
./target/release/reddit-scraper
# Listening on http://0.0.0.0:8000/

# Custom port + optional rotating proxy:
PORT=9000 REDDIT_PROXY="http://user:pass@host:port" ./target/release/reddit-scraper
```

Test it:

```bash
curl "http://localhost:8000/health"
curl "http://localhost:8000/posts/details?post=z1c9z"
curl "http://localhost:8000/subreddits/posts?subreddit=rust&sort=top&time=week&limit=10"
curl "http://localhost:8000/search/posts?query=raspberry+pi&sort=top"
```

Every endpoint is served both at `/path` and `/reddit/path` (e.g., `/posts/details` and `/reddit/posts/details`) for drop-in compatibility with existing clients.

### 3. Run Directly from CLI (No Server Needed)

```bash
# List all 40 endpoints
reddit-scraper endpoints

# Call any endpoint directly and print JSON to stdout
reddit-scraper fetch /posts/details post=z1c9z
reddit-scraper fetch /subreddits/posts subreddit=technology sort=top time=week limit=5
reddit-scraper fetch /users/details user=spez
```

### 4. Run with Docker (~20 MB Image)

```bash
docker compose up --build
```

---

## Architecture

```text
src/
├── main.rs        # Zero-overhead CLI + Axum HTTP server + graceful Ctrl-C shutdown
├── lib.rs         # Library crate exports
├── routes.rs      # Mounts all 40 endpoints at /path and /reddit/path + /health
├── endpoints.rs   # Async handlers for posts, search, subreddits, users, feeds & insights
├── client.rs      # Pooled Reqwest/rustls HTTP client, Android OAuth token cache, retries & proxy
├── parsers.rs     # Zero-bloat JSON + shreddit HTML parsers + subreddit/user insights engines
├── refs.rs        # Auto-detecting input resolvers (bare ID, t1_/t2_/t3_/t5_, r/, u/, full URLs, redd.it, share links)
└── error.rs       # Typed error taxonomy mapped cleanly to HTTP 400 / 404 / 502 JSON responses
```

---

## All 40 Endpoints

Every entity parameter (`post`, `subreddit`, `user`, `comment`) automatically accepts a bare name/ID, Reddit fullname (`t3_`, `t5_`, `t2_`, `t1_`), `r/` or `u/` prefix, or a full `reddit.com` / `redd.it` URL.

### Posts & Comments (8)

| Path | Key Query Params | Returns |
| :--- | :--- | :--- |
| `GET /posts/comments` | `post`, `sort`, `limit`, `depth` | Post details + nested comment tree (OAuth JSON with shreddit HTML fallback) |
| `GET /posts/details` | `post` | Post title, body, author, score, flags, and media |
| `GET /posts/comments/export` | `post`, `sort`, `max_comments` (up to 2,000) | Flattened list of thread comments |
| `GET /posts/media` | `post` | Original images, downsized `sizes`, gallery items, and videos |
| `GET /posts/duplicates` | `post`, `cursor`, `limit` | Crossposts and reposts of the same link |
| `GET /posts/batch` | `posts` (comma-separated, up to 100) | Hydrated posts fetched concurrently |
| `GET /posts/by-url` | `url`, `cursor`, `limit` | Reddit posts linking to an external URL |
| `GET /comments/details` | `comment`, `post` | Single comment with author, score, and body |

### Search (6)

| Path | Key Query Params | Returns |
| :--- | :--- | :--- |
| `GET /search/autocomplete` | `query`, `limit`, `include_nsfw`, `include_profiles` | Subreddit & profile typeahead suggestions |
| `GET /search/posts` | `query`, `sort`, `time`, `subreddit`, `cursor`, `limit`, `include_nsfw` | Posts across Reddit or inside one subreddit |
| `GET /search/comments` | `query`, `sort`, `time` | Matching comments via `www.reddit.com` shreddit search |
| `GET /search/media` | `query`, `sort`, `time` | Matching image/video/gallery posts |
| `GET /search/subreddits` | `query`, `cursor`, `limit` | Matching communities |
| `GET /search/users` | `query`, `cursor`, `limit` | Matching user accounts |

### Subreddits (14)

| Path | Key Query Params | Returns |
| :--- | :--- | :--- |
| `GET /subreddits/posts` | `subreddit`, `sort`, `time`, `cursor`, `limit` | `hot`, `new`, `top`, `rising`, or `controversial` posts |
| `GET /subreddits/details` | `subreddit`, `include_rules` | Subscribers, active users, description, sidebar, icons, rules |
| `GET /subreddits/search` | `subreddit`, `query`, `sort`, `time`, `cursor`, `limit` | Scoped post search within a subreddit |
| `GET /subreddits/comments` | `subreddit`, `cursor`, `limit` | Newest comments in a subreddit |
| `GET /subreddits/insights` | `subreddit`, `sample_size` | Posts/day, best UTC posting hours, top flairs & authors |
| `GET /subreddits/rules` | `subreddit` | Subreddit rules list |
| `GET /subreddits/wiki` | `subreddit`, `page` (optional) | Wiki page list or Markdown + HTML content of a page |
| `GET /subreddits/similar` | `subreddit` | Recommended similar communities |
| `GET /subreddits/sticky` | `subreddit`, `position` (`1` or `2`) | Pinned sticky post |
| `GET /subreddits/flairs` | `subreddit`, `sample_size` | Active link flairs ranked by frequency |
| `GET /subreddits/batch` | `subreddits` (comma-separated, up to 100) | Concurrent subreddit metadata lookup |
| `GET /subreddits/leaderboard` | `topic` (optional) | `/explore/` communities leaderboard |
| `GET /subreddits/popular` | `cursor`, `limit` | Popular communities directory |
| `GET /subreddits/new` | `cursor`, `limit` | Newly created communities directory |

### Users (9)

| Path | Key Query Params | Returns |
| :--- | :--- | :--- |
| `GET /users/details` | `user`, `include_trophies` | Karma breakdown, cake day, bio, flags, trophies |
| `GET /users/posts` | `user`, `sort`, `time`, `cursor`, `limit` | Submitted posts history |
| `GET /users/comments` | `user`, `sort`, `time`, `cursor`, `limit` | Comment history |
| `GET /users/overview` | `user`, `sort`, `time`, `cursor`, `limit` | Combined posts + comments timeline |
| `GET /users/insights` | `user`, `sample_size` | Peak UTC activity hour + most active subreddits |
| `GET /users/active-subreddits` | `user`, `sample_size` | Ranked list of subreddits a user posts/comments in |
| `GET /users/trophies` | `user` | User trophy case |
| `GET /users/moderated` | `user` | Subreddits moderated by the user |
| `GET /users/batch` | `users` (comma-separated, up to 100) | Concurrent user metadata lookup |

### Feeds (3)

| Path | Key Query Params | Returns |
| :--- | :--- | :--- |
| `GET /feeds/popular` | `country` (`GLOBAL`, `US`, `GB`, `IN`, ...), `sort`, `time`, `cursor`, `limit` | Country-scoped `r/popular` feed |
| `GET /feeds/all` | `sort`, `time`, `cursor`, `limit` | `r/all` feed |
| `GET /feeds/best` | `cursor`, `limit` | Anonymous front page (`/best`) |

---

## Environment Variables

| Variable | Default | Description |
| :--- | :--- | :--- |
| `PORT` | `8000` | HTTP server listen port |
| `REDDIT_PROXY` | *(none)* | Optional HTTP/SOCKS5 rotating proxy URL (`http://user:pass@host:port`) |

---

## Testing

```bash
cargo check --all-targets
cargo test --all-targets
```

## License

MIT — see [LICENSE](LICENSE).
