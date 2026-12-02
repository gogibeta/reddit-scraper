use crate::error::{Result, ScraperError};
use regex::Regex;
use std::sync::OnceLock;
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubredditRef {
    pub name: Option<String>,
    pub id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostRef {
    pub id: Option<String>,
    pub share: Option<String>,
    pub subreddit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserRef {
    pub name: Option<String>,
    pub id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentRef {
    pub id: String,
    pub post_id: Option<String>,
}

fn re_host() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?i)(^|\.)(reddit\.com|redd\.it)$").unwrap())
}

fn re_sub() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_-]{1,29}$").unwrap())
}

fn re_user() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[A-Za-z0-9_-]{2,24}$").unwrap())
}

fn re_id36() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[a-z0-9]{1,12}$").unwrap())
}

fn looks_like_link(s: &str) -> bool {
    let low = s.to_lowercase();
    low.starts_with("http://")
        || low.starts_with("https://")
        || low.starts_with("//")
        || low.contains("reddit.com/")
        || low.contains("redd.it/")
}

fn parse_reddit_url(raw: &str, kind: &str) -> Result<(String, Vec<String>)> {
    let normalized = if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else if raw.starts_with("//") {
        format!("https:{}", raw)
    } else {
        format!("https://{}", raw)
    };
    let u = Url::parse(&normalized)
        .map_err(|_| ScraperError::BadRequest(format!("invalid {} link: {}", kind, raw)))?;
    let host = u.host_str().unwrap_or("").to_lowercase();
    if !re_host().is_match(&host) {
        return Err(ScraperError::BadRequest(format!(
            "{} link must be a reddit.com link",
            kind
        )));
    }
    let parts: Vec<String> = u
        .path_segments()
        .map(|it| it.filter(|s| !s.is_empty()).map(|s| s.to_string()).collect())
        .unwrap_or_default();
    Ok((host, parts))
}

pub fn resolve_subreddit(raw: &str) -> Result<SubredditRef> {
    let mut text = raw.trim().to_string();
    if text.is_empty() {
        return Err(ScraperError::BadRequest("subreddit must not be empty".into()));
    }
    if looks_like_link(&text) {
        let (_, parts) = parse_reddit_url(&text, "subreddit")?;
        if parts.len() >= 2 && parts[0].eq_ignore_ascii_case("r") {
            text = parts[1].clone();
        } else if parts.len() >= 2 && (parts[0].eq_ignore_ascii_case("user") || parts[0].eq_ignore_ascii_case("u")) {
            text = format!("u_{}", parts[1]);
        } else {
            return Err(ScraperError::BadRequest(format!("no /r/<subreddit> in link '{}'", raw)));
        }
    }
    let trimmed = text.trim_matches('/');
    let stripped = if trimmed.get(..2).map(|p| p.eq_ignore_ascii_case("r/")).unwrap_or(false) {
        trimmed[2..].trim_matches('/')
    } else {
        trimmed
    };
    let low = stripped.to_lowercase();
    if let Some(id) = low.strip_prefix("t5_") {
        if re_id36().is_match(id) {
            return Ok(SubredditRef { name: None, id: Some(format!("t5_{}", id)) });
        }
    }
    if !re_sub().is_match(stripped) {
        return Err(ScraperError::BadRequest(format!(
            "invalid subreddit reference: '{}'",
            raw
        )));
    }
    Ok(SubredditRef { name: Some(stripped.to_string()), id: None })
}

pub fn resolve_post(raw: &str) -> Result<PostRef> {
    let text = raw.trim();
    if text.is_empty() {
        return Err(ScraperError::BadRequest("post must not be empty".into()));
    }
    if looks_like_link(text) {
        let (host, parts) = parse_reddit_url(text, "post")?;
        if host.ends_with("redd.it") && !parts.is_empty() {
            let id = parts[0].to_lowercase();
            if re_id36().is_match(&id) {
                return Ok(PostRef { id: Some(id), share: None, subreddit: None });
            }
        }
        let sub = if parts.len() >= 2 && parts[0].eq_ignore_ascii_case("r") {
            Some(parts[1].clone())
        } else if parts.len() >= 2 && (parts[0].eq_ignore_ascii_case("user") || parts[0].eq_ignore_ascii_case("u")) {
            Some(format!("u_{}", parts[1]))
        } else {
            None
        };
        // Share link: /r/<sub>/s/<token>
        if parts.len() >= 4 && parts[0].eq_ignore_ascii_case("r") && parts[2].eq_ignore_ascii_case("s") {
            let sub_seg = &parts[1];
            let tok_seg = &parts[3];
            if re_sub().is_match(sub_seg)
                && !tok_seg.is_empty()
                && tok_seg.len() <= 32
                && tok_seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                return Ok(PostRef {
                    id: None,
                    share: Some(format!("/r/{}/s/{}", sub_seg, tok_seg)),
                    subreddit: sub,
                });
            }
            return Err(ScraperError::BadRequest(format!("invalid share link '{}'", raw)));
        }
        // /comments/<id> or /r/<sub>/comments/<id> or /gallery/<id>
        for (i, seg) in parts.iter().enumerate() {
            if (seg.eq_ignore_ascii_case("comments") || seg.eq_ignore_ascii_case("gallery")) && i + 1 < parts.len() {
                let id = parts[i + 1].to_lowercase();
                if re_id36().is_match(&id) {
                    return Ok(PostRef { id: Some(id), share: None, subreddit: sub });
                }
            }
        }
        return Err(ScraperError::BadRequest(format!("no post id in link '{}'", raw)));
    }

    let low = text.to_lowercase();
    let id = low.strip_prefix("t3_").unwrap_or(&low);
    if !re_id36().is_match(id) {
        return Err(ScraperError::BadRequest(format!("invalid post id: '{}'", raw)));
    }
    Ok(PostRef { id: Some(id.to_string()), share: None, subreddit: None })
}

pub fn resolve_user(raw: &str) -> Result<UserRef> {
    let mut text = raw.trim().to_string();
    if text.is_empty() {
        return Err(ScraperError::BadRequest("user must not be empty".into()));
    }
    if looks_like_link(&text) {
        let (_, parts) = parse_reddit_url(&text, "user")?;
        if parts.len() >= 2 && (parts[0].eq_ignore_ascii_case("user") || parts[0].eq_ignore_ascii_case("u")) {
            text = parts[1].clone();
        } else {
            return Err(ScraperError::BadRequest(format!("no /u/<user> in link '{}'", raw)));
        }
    }
    let trimmed = text.trim_matches('/');
    let stripped = if trimmed.get(..2).map(|p| p.eq_ignore_ascii_case("u/")).unwrap_or(false) {
        trimmed[2..].trim_matches('/')
    } else if trimmed.get(..5).map(|p| p.eq_ignore_ascii_case("user/")).unwrap_or(false) {
        trimmed[5..].trim_matches('/')
    } else {
        trimmed
    };
    let low = stripped.to_lowercase();
    if let Some(id) = low.strip_prefix("t2_") {
        if re_id36().is_match(id) {
            return Ok(UserRef { name: None, id: Some(format!("t2_{}", id)) });
        }
    }
    if !re_user().is_match(stripped) {
        return Err(ScraperError::BadRequest(format!("invalid user reference: '{}'", raw)));
    }
    Ok(UserRef { name: Some(stripped.to_string()), id: None })
}

pub fn resolve_comment(raw: &str) -> Result<CommentRef> {
    let text = raw.trim();
    if text.is_empty() {
        return Err(ScraperError::BadRequest("comment must not be empty".into()));
    }
    if looks_like_link(text) {
        let (_, parts) = parse_reddit_url(text, "comment")?;
        for (i, seg) in parts.iter().enumerate() {
            if seg.eq_ignore_ascii_case("comments") && i + 1 < parts.len() {
                let post_id = parts[i + 1].to_lowercase();
                if re_id36().is_match(&post_id) && i + 3 < parts.len() {
                    let cid = parts[i + 3].to_lowercase();
                    if re_id36().is_match(&cid) {
                        return Ok(CommentRef { id: cid, post_id: Some(post_id) });
                    }
                }
            }
        }
        return Err(ScraperError::BadRequest(format!("no comment id in link '{}'", raw)));
    }
    let low = text.to_lowercase();
    let id = low.strip_prefix("t1_").unwrap_or(&low);
    if !re_id36().is_match(id) {
        return Err(ScraperError::BadRequest(format!("invalid comment id: '{}'", raw)));
    }
    Ok(CommentRef { id: id.to_string(), post_id: None })
}
