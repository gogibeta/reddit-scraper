use crate::error::{Result, ScraperError};
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::Client;
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

const WWW: &str = "https://www.reddit.com";
const OAUTH: &str = "https://oauth.reddit.com";
const TOKEN_URL: &str = "https://www.reddit.com/api/v1/access_token";
const REDDIT_CLIENT_ID: &str = "ohXpoqrZYub1kg";
const REDDIT_APP_UA: &str = "Reddit/Version 2025.20.0/Build 2352930/Android 14";
const TOKEN_TTL_SECS: u64 = 82_800; // 23h
const MAX_RETRIES: usize = 3;
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

async fn read_text_capped(mut resp: reqwest::Response, max_bytes: usize) -> Result<String> {
    let mut buf: Vec<u8> = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| ScraperError::Upstream(e.to_string()))?
    {
        let remaining = max_bytes.saturating_sub(buf.len());
        if remaining == 0 {
            break;
        }
        let take = chunk.len().min(remaining);
        buf.extend_from_slice(&chunk[..take]);
        if buf.len() >= max_bytes {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

struct CachedToken {
    token: String,
    expires_at: Instant,
}

#[derive(Clone)]
pub struct RedditClient {
    http: Client,
    token: Arc<RwLock<Option<CachedToken>>>,
}

impl RedditClient {
    pub fn new(proxy_url: Option<&str>) -> std::result::Result<Self, reqwest::Error> {
        let mut builder = Client::builder()
            .pool_max_idle_per_host(8)
            .pool_idle_timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(35))
            .user_agent(REDDIT_APP_UA);
        if let Some(p) = proxy_url.filter(|s| !s.trim().is_empty()) {
            builder = builder.proxy(reqwest::Proxy::all(p)?);
        }
        Ok(Self {
            http: builder.build()?,
            token: Arc::new(RwLock::new(None)),
        })
    }

    async fn get_token(&self, force_refresh: bool) -> Result<String> {
        if !force_refresh {
            let guard = self.token.read().await;
            if let Some(ref c) = *guard {
                if Instant::now() < c.expires_at {
                    return Ok(c.token.clone());
                }
            }
        }

        let mut guard = self.token.write().await;
        if !force_refresh {
            if let Some(ref c) = *guard {
                if Instant::now() < c.expires_at {
                    return Ok(c.token.clone());
                }
            }
        }

        let auth = STANDARD.encode(format!("{}:", REDDIT_CLIENT_ID));
        let device_id = uuid::Uuid::new_v4().to_string();
        let form = [
            ("grant_type", "https://oauth.reddit.com/grants/installed_client"),
            ("device_id", device_id.as_str()),
        ];

        let resp = self
            .http
            .post(TOKEN_URL)
            .header("Authorization", format!("Basic {}", auth))
            .header("User-Agent", REDDIT_APP_UA)
            .form(&form)
            .send()
            .await
            .map_err(|e| ScraperError::Upstream(format!("token request failed: {}", e)))?;

        if !resp.status().is_success() {
            return Err(ScraperError::Blocked(format!(
                "token endpoint returned HTTP {}",
                resp.status()
            )));
        }

        let v: Value = resp
            .json()
            .await
            .map_err(|e| ScraperError::Upstream(format!("invalid token json: {}", e)))?;
        let tok = v["access_token"]
            .as_str()
            .ok_or_else(|| ScraperError::Upstream("missing access_token in OAuth response".into()))?
            .to_string();

        *guard = Some(CachedToken {
            token: tok.clone(),
            expires_at: Instant::now() + Duration::from_secs(TOKEN_TTL_SECS),
        });
        Ok(tok)
    }

    async fn invalidate_token(&self) {
        let mut guard = self.token.write().await;
        *guard = None;
    }

    pub async fn get_json(&self, path: &str, params: &[(&str, String)]) -> Result<Value> {
        let mut last_err = ScraperError::Upstream("exhausted retries".into());
        for attempt in 0..MAX_RETRIES {
            let token = self.get_token(attempt > 0).await?;
            let url = format!("{}{}", OAUTH, path);
            let mut query: Vec<(&str, String)> = params.to_vec();
            query.push(("raw_json", "1".into()));

            let resp = match self
                .http
                .get(&url)
                .bearer_auth(&token)
                .header("User-Agent", REDDIT_APP_UA)
                .query(&query)
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    last_err = ScraperError::Upstream(e.to_string());
                    tokio::time::sleep(Duration::from_secs((attempt as u64 + 1) * 2)).await;
                    continue;
                }
            };

            let status = resp.status().as_u16();
            if status == 404 {
                return Err(ScraperError::NotFound(format!("not found: {}", path)));
            }
            if status == 400 {
                return Err(ScraperError::BadRequest(format!("reddit rejected {}", path)));
            }
            if status == 401 || status == 403 || status == 429 {
                self.invalidate_token().await;
                last_err = if status == 429 {
                    ScraperError::RateLimited(format!("HTTP 429 on {}", path))
                } else {
                    ScraperError::Blocked(format!("HTTP {} on {}", status, path))
                };
                tokio::time::sleep(Duration::from_secs((attempt as u64 + 1) * 2)).await;
                continue;
            }
            if status >= 500 {
                last_err = ScraperError::Upstream(format!("HTTP {} on {}", status, path));
                tokio::time::sleep(Duration::from_secs((attempt as u64 + 1) * 2)).await;
                continue;
            }

            let text = read_text_capped(resp, MAX_RESPONSE_BYTES).await?;
            if text.contains("blocked by network security") || text.contains("Prove your humanity") {
                self.invalidate_token().await;
                last_err = ScraperError::Blocked(format!("network security wall on {}", path));
                tokio::time::sleep(Duration::from_secs((attempt as u64 + 1) * 2)).await;
                continue;
            }

            return serde_json::from_str::<Value>(&text)
                .map_err(|e| ScraperError::Upstream(format!("invalid JSON from {}: {}", path, e)));
        }
        Err(last_err)
    }

    pub async fn get_www(&self, path: &str, params: &[(&str, String)]) -> Result<String> {
        let mut last_err = ScraperError::Upstream("exhausted retries".into());
        for attempt in 0..MAX_RETRIES {
            let token = self.get_token(attempt > 0).await?;
            let url = format!("{}{}", WWW, path);
            let resp = match self
                .http
                .get(&url)
                .bearer_auth(&token)
                .header("User-Agent", REDDIT_APP_UA)
                .header("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
                .query(params)
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    last_err = ScraperError::Upstream(e.to_string());
                    tokio::time::sleep(Duration::from_secs((attempt as u64 + 1) * 2)).await;
                    continue;
                }
            };
            let status = resp.status().as_u16();
            if status == 404 {
                return Err(ScraperError::NotFound(format!("page not found: {}", path)));
            }
            if status == 401 || status == 403 || status == 429 {
                self.invalidate_token().await;
                last_err = ScraperError::Blocked(format!("HTTP {} on {}", status, path));
                tokio::time::sleep(Duration::from_secs((attempt as u64 + 1) * 2)).await;
                continue;
            }
            let html = read_text_capped(resp, MAX_RESPONSE_BYTES).await?;
            if html.contains("blocked by network security") || html.contains("Prove your humanity") {
                self.invalidate_token().await;
                last_err = ScraperError::Blocked(format!("wall on {}", path));
                tokio::time::sleep(Duration::from_secs((attempt as u64 + 1) * 2)).await;
                continue;
            }
            return Ok(html);
        }
        Err(last_err)
    }

    pub async fn resolve_share_redirect(&self, share_path: &str) -> Result<String> {
        if !share_path.starts_with("/r/") || share_path.contains("..") {
            return Err(ScraperError::BadRequest(format!("invalid share path {}", share_path)));
        }
        let no_redir = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(REDDIT_APP_UA)
            .build()
            .map_err(|e| ScraperError::Upstream(e.to_string()))?;
        let mut current = format!("{}{}", WWW, share_path);
        for _ in 0..5 {
            let resp = no_redir
                .get(&current)
                .header("User-Agent", REDDIT_APP_UA)
                .send()
                .await
                .map_err(|e| ScraperError::Upstream(e.to_string()))?;
            let status = resp.status().as_u16();
            if [301, 302, 303, 307, 308].contains(&status) {
                let Some(loc) = resp.headers().get("location").and_then(|v| v.to_str().ok()) else {
                    break;
                };
                let base = url::Url::parse(&current).map_err(|e| ScraperError::Upstream(e.to_string()))?;
                let next = base.join(loc).map_err(|e| ScraperError::Upstream(e.to_string()))?;
                let host = next.host_str().unwrap_or("").to_lowercase();
                if !(host == "reddit.com"
                    || host.ends_with(".reddit.com")
                    || host == "redd.it"
                    || host.ends_with(".redd.it"))
                {
                    return Err(ScraperError::BadRequest("share redirect left reddit.com".into()));
                }
                current = next.to_string();
                continue;
            }
            break;
        }
        let pr = crate::refs::resolve_post(&current)?;
        pr.id.ok_or_else(|| ScraperError::NotFound(format!("could not resolve share link {}", share_path)))
    }
}
