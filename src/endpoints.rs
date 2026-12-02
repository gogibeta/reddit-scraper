use crate::client::RedditClient;
use crate::error::{Result, ScraperError};
use crate::parsers::*;
use crate::refs::*;
use futures_util::stream::{self, StreamExt};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

const FANOUT_CONCURRENCY: usize = 6;

fn safe_listing_sort(raw: Option<&str>) -> &'static str {
    match raw.map(|s| s.to_lowercase()).as_deref() {
        Some("hot") => "hot",
        Some("new") => "new",
        Some("top") => "top",
        Some("rising") => "rising",
        Some("controversial") => "controversial",
        _ => "hot",
    }
}

fn validate_wiki_page(page: &str) -> Result<String> {
    if page.is_empty()
        || page.len() > 128
        || page.starts_with('/')
        || page.contains("..")
        || !page
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'/')
    {
        return Err(ScraperError::BadRequest(format!("invalid wiki page: '{}'", page)));
    }
    Ok(page.to_string())
}

fn validate_topic_slug(topic: &str) -> Result<String> {
    if topic.is_empty()
        || topic.len() > 64
        || !topic
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(ScraperError::BadRequest(format!("invalid topic: '{}'", topic)));
    }
    Ok(topic.to_string())
}

fn q_str<'a>(q: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    q.get(key).map(|s| s.trim()).filter(|s| !s.is_empty())
}

fn q_req<'a>(q: &'a HashMap<String, String>, key: &str) -> Result<&'a str> {
    q_str(q, key).ok_or_else(|| ScraperError::BadRequest(format!("missing required parameter: {}", key)))
}

fn q_usize(q: &HashMap<String, String>, key: &str, default: usize, max: usize) -> usize {
    q_str(q, key)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(default)
        .clamp(1, max)
}

fn q_bool(q: &HashMap<String, String>, key: &str, default: bool) -> bool {
    match q_str(q, key).map(|s| s.to_lowercase()).as_deref() {
        Some("1" | "true" | "yes") => true,
        Some("0" | "false" | "no") => false,
        _ => default,
    }
}

fn page_params(q: &HashMap<String, String>, default_limit: usize) -> Vec<(&'static str, String)> {
    let mut p = vec![("limit", q_usize(q, "limit", default_limit, 100).to_string())];
    if let Some(c) = q_str(q, "cursor") {
        p.push(("after", c.to_string()));
    }
    p
}

async fn resolve_post_id(client: &RedditClient, raw: &str) -> Result<String> {
    let pr = resolve_post(raw)?;
    if let Some(id) = pr.id {
        return Ok(id);
    }
    if let Some(share) = pr.share {
        return client.resolve_share_redirect(&share).await;
    }
    Err(ScraperError::BadRequest(format!("invalid post reference: {}", raw)))
}

async fn fetch_post_by_id(client: &RedditClient, id: &str) -> Result<Value> {
    let payload = client.get_json(&format!("/by_id/t3_{}", id), &[]).await?;
    let first = payload["data"]["children"]
        .as_array()
        .and_then(|a| a.first())
        .ok_or_else(|| ScraperError::NotFound(format!("post '{}' not found", id)))?;
    Ok(parse_post(first))
}

async fn resolve_sub_name(client: &RedditClient, raw: &str) -> Result<String> {
    let sr = resolve_subreddit(raw)?;
    if let Some(n) = sr.name {
        return Ok(n);
    }
    if let Some(id) = sr.id {
        let payload = client.get_json(&format!("/by_id/{}", id), &[]).await?;
        if let Some(name) = payload["data"]["children"][0]["data"]["display_name"].as_str() {
            return Ok(name.to_string());
        }
    }
    Err(ScraperError::NotFound(format!("subreddit '{}' not found", raw)))
}

async fn resolve_user_name(client: &RedditClient, raw: &str) -> Result<String> {
    let ur = resolve_user(raw)?;
    if let Some(n) = ur.name {
        return Ok(n);
    }
    if let Some(id) = ur.id {
        let payload = client
            .get_json("/api/user_data_by_account_ids", &[("ids", id.clone())])
            .await?;
        if let Some(name) = payload[&id]["name"].as_str() {
            return Ok(name.to_string());
        }
    }
    Err(ScraperError::NotFound(format!("user '{}' not found", raw)))
}

// ---- POSTS & COMMENTS (8) ------------------------------------------------------------------

pub async fn posts_details(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let id = resolve_post_id(client, q_req(q, "post")?).await?;
    fetch_post_by_id(client, &id).await
}

pub async fn posts_comments(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let id = resolve_post_id(client, q_req(q, "post")?).await?;
    let sort = q_str(q, "sort").unwrap_or("best");
    let limit = q_usize(q, "limit", 100, 500);
    let mut params = vec![("sort", sort.to_string()), ("limit", limit.to_string())];
    if let Some(d) = q_str(q, "depth") {
        params.push(("depth", d.to_string()));
    }

    // Try OAuth JSON first; fall back to shreddit HTML partial if walled
    match client.get_json(&format!("/comments/{}", id), &params).await {
        Ok(val) if val.is_array() => {
            let post = val[0]["data"]["children"]
                .as_array()
                .and_then(|a| a.first())
                .map(parse_post)
                .unwrap_or(Value::Null);
            let comments: Vec<Value> = val[1]["data"]["children"]
                .as_array()
                .map(|arr| arr.iter().filter_map(|c| parse_comment(c, 0)).collect())
                .unwrap_or_default();
            Ok(json!({
                "post": post,
                "sort": sort,
                "comment_count": comments.len(),
                "comments": comments,
            }))
        }
        _ => {
            let post = fetch_post_by_id(client, &id).await?;
            let html = client
                .get_www(&format!("/svc/shreddit/comments/t3_{}", id), &[("sort", sort.into())])
                .await
                .unwrap_or_default();
            let comments = parse_shreddit_comments_html(&html);
            Ok(json!({
                "post": post,
                "sort": sort,
                "comment_count": comments.len(),
                "comments": comments,
            }))
        }
    }
}

pub async fn posts_export(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let max_comments = q_usize(q, "max_comments", 500, 2000);
    let tree = posts_comments(client, q).await?;
    let mut flat = Vec::new();
    if let Some(arr) = tree["comments"].as_array() {
        flatten_comments(arr, &mut flat, max_comments);
    }
    Ok(json!({
        "post": tree["post"],
        "sort": tree["sort"],
        "comment_count": flat.len(),
        "comments": flat,
    }))
}

pub async fn posts_media(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let post = posts_details(client, q).await?;
    Ok(json!({
        "post_id": post["id"],
        "title": post["title"],
        "media": post["media"],
    }))
}

pub async fn posts_duplicates(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let id = resolve_post_id(client, q_req(q, "post")?).await?;
    let params = page_params(q, 25);
    let val = client.get_json(&format!("/duplicates/{}", id), &params).await?;
    let listing = if val.is_array() { &val[1] } else { &val };
    Ok(parse_listing(listing, "posts", |c| Some(parse_post(c))))
}

pub async fn posts_batch(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let raw = q_req(q, "posts")?;
    let refs: Vec<String> = raw
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(100)
        .collect();
    let results: Vec<Value> = stream::iter(refs)
        .map(|r| async move {
            let id = resolve_post_id(client, &r).await.ok()?;
            fetch_post_by_id(client, &id).await.ok()
        })
        .buffer_unordered(FANOUT_CONCURRENCY)
        .filter_map(|x| async move { x })
        .collect()
        .await;
    Ok(json!({ "posts": results, "count": results.len() }))
}

pub async fn posts_by_url(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let target_url = q_req(q, "url")?;
    let mut params = page_params(q, 25);
    params.push(("q", format!("url:{}", target_url)));
    params.push(("type", "link".into()));
    let val = client.get_json("/search", &params).await?;
    Ok(parse_listing(&val, "posts", |c| Some(parse_post(c))))
}

pub async fn comments_details(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let cref = resolve_comment(q_req(q, "comment")?)?;
    let post_id = match q_str(q, "post") {
        Some(p) => Some(resolve_post_id(client, p).await?),
        None => cref.post_id.clone(),
    };
    if let Some(pid) = post_id {
        let html = client
            .get_www(&format!("/comments/{}/comment/{}/", pid, cref.id), &[])
            .await?;
        let comments = parse_shreddit_comments_html(&html);
        if let Some(first) = comments.into_iter().next() {
            return Ok(first);
        }
    }
    let val = client.get_json(&format!("/by_id/t1_{}", cref.id), &[]).await?;
    val["data"]["children"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|c| parse_comment(c, 0))
        .ok_or_else(|| ScraperError::NotFound(format!("comment '{}' not found", cref.id)))
}

// ---- SEARCH (6) ----------------------------------------------------------------------------

pub async fn search_autocomplete(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let query = q_req(q, "query")?;
    let limit = q_usize(q, "limit", 10, 25);
    let nsfw = q_bool(q, "include_nsfw", false);
    let profiles = q_bool(q, "include_profiles", true);
    let val = client
        .get_json(
            "/api/subreddit_autocomplete_v2",
            &[
                ("query", query.into()),
                ("limit", limit.to_string()),
                ("include_over_18", if nsfw { "true" } else { "false" }.into()),
                ("include_profiles", if profiles { "true" } else { "false" }.into()),
            ],
        )
        .await?;
    Ok(parse_listing(&val, "results", |c| Some(parse_subreddit(c))))
}

pub async fn search_posts(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let query = q_req(q, "query")?;
    let mut params = page_params(q, 25);
    params.push(("q", query.into()));
    params.push(("sort", q_str(q, "sort").unwrap_or("relevance").into()));
    params.push(("t", q_str(q, "time").unwrap_or("all").into()));
    params.push(("type", "link".into()));
    if q_bool(q, "include_nsfw", false) {
        params.push(("include_over_18", "on".into()));
    }
    let path = if let Some(sr) = q_str(q, "subreddit") {
        let name = resolve_sub_name(client, sr).await?;
        params.push(("restrict_sr", "on".into()));
        format!("/r/{}/search", name)
    } else {
        "/search".into()
    };
    let val = client.get_json(&path, &params).await?;
    Ok(parse_listing(&val, "posts", |c| Some(parse_post(c))))
}

pub async fn search_comments(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let query = q_req(q, "query")?;
    let html = client
        .get_www(
            "/svc/shreddit/search/",
            &[
                ("q", query.into()),
                ("type", "comments".into()),
                ("sort", q_str(q, "sort").unwrap_or("relevance").into()),
                ("t", q_str(q, "time").unwrap_or("all").into()),
            ],
        )
        .await?;
    let items = parse_www_search_html(&html);
    Ok(json!({ "comments": items, "count": items.len() }))
}

pub async fn search_media(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let query = q_req(q, "query")?;
    let html = client
        .get_www(
            "/svc/shreddit/search/",
            &[
                ("q", query.into()),
                ("type", "media".into()),
                ("sort", q_str(q, "sort").unwrap_or("relevance").into()),
                ("t", q_str(q, "time").unwrap_or("all").into()),
            ],
        )
        .await?;
    let items = parse_www_search_html(&html);
    Ok(json!({ "media": items, "count": items.len() }))
}

pub async fn search_subreddits(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let query = q_req(q, "query")?;
    let mut params = page_params(q, 25);
    params.push(("q", query.into()));
    params.push(("type", "sr".into()));
    let val = client.get_json("/subreddits/search", &params).await?;
    Ok(parse_listing(&val, "subreddits", |c| Some(parse_subreddit(c))))
}

pub async fn search_users(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let query = q_req(q, "query")?;
    let mut params = page_params(q, 25);
    params.push(("q", query.into()));
    params.push(("type", "user".into()));
    let val = client.get_json("/users/search", &params).await?;
    Ok(parse_listing(&val, "users", |c| Some(parse_user(c))))
}

// ---- SUBREDDITS (14) -----------------------------------------------------------------------

pub async fn subreddits_posts(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let name = resolve_sub_name(client, q_req(q, "subreddit")?).await?;
    let sort = safe_listing_sort(q_str(q, "sort"));
    let mut params = page_params(q, 25);
    if let Some(t) = q_str(q, "time") {
        params.push(("t", t.into()));
    }
    let val = client.get_json(&format!("/r/{}/{}", name, sort), &params).await?;
    Ok(parse_listing(&val, "posts", |c| Some(parse_post(c))))
}

pub async fn subreddits_details(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let name = resolve_sub_name(client, q_req(q, "subreddit")?).await?;
    let about = client.get_json(&format!("/r/{}/about", name), &[]).await?;
    let mut out = parse_subreddit(&about);
    if q_bool(q, "include_rules", true) {
        if let Ok(r) = client.get_json(&format!("/r/{}/about/rules", name), &[]).await {
            if let Some(obj) = out.as_object_mut() {
                obj.insert("rules".into(), parse_rules(&r)["rules"].clone());
            }
        }
    }
    Ok(out)
}

pub async fn subreddits_search(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let name = resolve_sub_name(client, q_req(q, "subreddit")?).await?;
    let query = q_req(q, "query")?;
    let mut params = page_params(q, 25);
    params.push(("q", query.into()));
    params.push(("restrict_sr", "on".into()));
    params.push(("sort", q_str(q, "sort").unwrap_or("relevance").into()));
    params.push(("t", q_str(q, "time").unwrap_or("all").into()));
    let val = client.get_json(&format!("/r/{}/search", name), &params).await?;
    Ok(parse_listing(&val, "posts", |c| Some(parse_post(c))))
}

pub async fn subreddits_comments(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let name = resolve_sub_name(client, q_req(q, "subreddit")?).await?;
    let params = page_params(q, 25);
    match client.get_json(&format!("/r/{}/comments", name), &params).await {
        Ok(val) => Ok(parse_listing(&val, "comments", |c| parse_comment(c, 0))),
        Err(_) => {
            let html = client.get_www(&format!("/r/{}/comments/", name), &[]).await?;
            let items = parse_shreddit_comments_html(&html);
            Ok(json!({ "comments": items, "count": items.len() }))
        }
    }
}

pub async fn subreddits_insights(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let name = resolve_sub_name(client, q_req(q, "subreddit")?).await?;
    let sample = q_usize(q, "sample_size", 100, 100);
    let val = client
        .get_json(&format!("/r/{}/new", name), &[("limit", sample.to_string())])
        .await?;
    let listing = parse_listing(&val, "posts", |c| Some(parse_post(c)));
    let posts = listing["posts"].as_array().cloned().unwrap_or_default();
    Ok(compute_subreddit_insights(&name, &posts))
}

pub async fn subreddits_rules(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let name = resolve_sub_name(client, q_req(q, "subreddit")?).await?;
    let val = client.get_json(&format!("/r/{}/about/rules", name), &[]).await?;
    Ok(parse_rules(&val))
}

pub async fn subreddits_wiki(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let name = resolve_sub_name(client, q_req(q, "subreddit")?).await?;
    if let Some(raw_page) = q_str(q, "page") {
        let page = validate_wiki_page(raw_page)?;
        let val = client.get_json(&format!("/r/{}/wiki/{}", name, page), &[]).await?;
        let d = unwrap_data(&val);
        Ok(json!({
            "subreddit": name,
            "page": page,
            "content_md": d["content_md"],
            "content_html": d["content_html"],
            "revision_date": iso_from_utc(d["revision_date"].as_f64()),
        }))
    } else {
        let val = client.get_json(&format!("/r/{}/wiki/pages", name), &[]).await?;
        Ok(json!({ "subreddit": name, "pages": val["data"] }))
    }
}

pub async fn subreddits_similar(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let name = resolve_sub_name(client, q_req(q, "subreddit")?).await?;
    let about = client.get_json(&format!("/r/{}/about", name), &[]).await?;
    let fullname = about["data"]["name"]
        .as_str()
        .ok_or_else(|| ScraperError::NotFound(format!("r/{} not found", name)))?;
    let val = client
        .get_json("/api/similar_subreddits", &[("sr_fullnames", fullname.into())])
        .await?;
    let items: Vec<Value> = val
        .as_array()
        .map(|a| a.iter().map(parse_subreddit).collect())
        .unwrap_or_default();
    Ok(json!({ "subreddit": name, "similar": items, "count": items.len() }))
}

pub async fn subreddits_sticky(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let name = resolve_sub_name(client, q_req(q, "subreddit")?).await?;
    let pos = q_usize(q, "position", 1, 2);
    let val = client
        .get_json(&format!("/r/{}/hot", name), &[("limit", "5".into())])
        .await?;
    let stickies: Vec<Value> = val["data"]["children"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|c| c["data"]["stickied"].as_bool() == Some(true))
                .map(parse_post)
                .collect()
        })
        .unwrap_or_default();
    stickies
        .into_iter()
        .nth(pos - 1)
        .ok_or_else(|| ScraperError::NotFound(format!("r/{} has no sticky post at position {}", name, pos)))
}

pub async fn subreddits_flairs(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let name = resolve_sub_name(client, q_req(q, "subreddit")?).await?;
    let sample = q_usize(q, "sample_size", 100, 100);
    let val = client
        .get_json(&format!("/r/{}/new", name), &[("limit", sample.to_string())])
        .await?;
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    if let Some(arr) = val["data"]["children"].as_array() {
        for c in arr {
            if let Some(f) = c["data"]["link_flair_text"].as_str().filter(|s| !s.is_empty()) {
                *counts.entry(f.to_string()).or_insert(0) += 1;
            }
        }
    }
    let mut ranked: Vec<(String, usize)> = counts.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1));
    Ok(json!({
        "subreddit": name,
        "flairs": ranked.into_iter().map(|(f, c)| json!({ "text": f, "count": c })).collect::<Vec<_>>(),
    }))
}

pub async fn subreddits_batch(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let raw = q_req(q, "subreddits")?;
    let refs: Vec<String> = raw
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(100)
        .collect();
    let results: Vec<Value> = stream::iter(refs)
        .map(|r| async move {
            let name = resolve_sub_name(client, &r).await.ok()?;
            let about = client.get_json(&format!("/r/{}/about", name), &[]).await.ok()?;
            Some(parse_subreddit(&about))
        })
        .buffer_unordered(FANOUT_CONCURRENCY)
        .filter_map(|x| async move { x })
        .collect()
        .await;
    Ok(json!({ "subreddits": results, "count": results.len() }))
}

pub async fn subreddits_leaderboard(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let path = match q_str(q, "topic") {
        Some(t) => format!("/explore/{}/", validate_topic_slug(t)?),
        None => "/explore/".into(),
    };
    let html = client.get_www(&path, &[]).await?;
    let items = parse_explore_leaderboard_html(&html);
    Ok(json!({ "subreddits": items, "count": items.len() }))
}

pub async fn subreddits_popular(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let val = client.get_json("/subreddits/popular", &page_params(q, 25)).await?;
    Ok(parse_listing(&val, "subreddits", |c| Some(parse_subreddit(c))))
}

pub async fn subreddits_new(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let val = client.get_json("/subreddits/new", &page_params(q, 25)).await?;
    Ok(parse_listing(&val, "subreddits", |c| Some(parse_subreddit(c))))
}

// ---- USERS (9) -----------------------------------------------------------------------------

pub async fn users_details(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let name = resolve_user_name(client, q_req(q, "user")?).await?;
    let about = client.get_json(&format!("/user/{}/about", name), &[]).await?;
    let mut out = parse_user(&about);
    if q_bool(q, "include_trophies", true) {
        if let Ok(tr) = client.get_json(&format!("/api/v1/user/{}/trophies", name), &[]).await {
            if let Some(obj) = out.as_object_mut() {
                obj.insert("trophies".into(), parse_trophies(&tr)["trophies"].clone());
            }
        }
    }
    Ok(out)
}

async fn user_history(client: &RedditClient, q: &HashMap<String, String>, kind: &str, key: &str) -> Result<Value> {
    let name = resolve_user_name(client, q_req(q, "user")?).await?;
    let mut params = page_params(q, 25);
    params.push(("sort", q_str(q, "sort").unwrap_or("new").into()));
    if let Some(t) = q_str(q, "time") {
        params.push(("t", t.into()));
    }
    let val = client.get_json(&format!("/user/{}/{}", name, kind), &params).await?;
    Ok(parse_listing(&val, key, |c| {
        if c["kind"].as_str() == Some("t1") {
            parse_comment(c, 0)
        } else {
            Some(parse_post(c))
        }
    }))
}

pub async fn users_posts(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    user_history(client, q, "submitted", "posts").await
}

pub async fn users_comments(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    user_history(client, q, "comments", "comments").await
}

pub async fn users_overview(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    user_history(client, q, "overview", "items").await
}

pub async fn users_insights(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let name = resolve_user_name(client, q_req(q, "user")?).await?;
    let sample = q_usize(q, "sample_size", 100, 100);
    let val = client
        .get_json(&format!("/user/{}/overview", name), &[("limit", sample.to_string()), ("sort", "new".into())])
        .await?;
    let listing = parse_listing(&val, "items", |c| {
        if c["kind"].as_str() == Some("t1") { parse_comment(c, 0) } else { Some(parse_post(c)) }
    });
    let items = listing["items"].as_array().cloned().unwrap_or_default();
    Ok(compute_user_insights(&name, &items))
}

pub async fn users_active_subreddits(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let ins = users_insights(client, q).await?;
    Ok(json!({
        "username": ins["username"],
        "active_subreddits": ins["active_subreddits"],
    }))
}

pub async fn users_trophies(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let name = resolve_user_name(client, q_req(q, "user")?).await?;
    let val = client.get_json(&format!("/api/v1/user/{}/trophies", name), &[]).await?;
    Ok(parse_trophies(&val))
}

pub async fn users_moderated(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let name = resolve_user_name(client, q_req(q, "user")?).await?;
    let val = client.get_json(&format!("/user/{}/moderated_subreddits", name), &[]).await?;
    let subs: Vec<Value> = val["data"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|s| {
                    let sr = s["sr"].as_str().unwrap_or("");
                    json!({
                        "name": sr,
                        "title": s["title"],
                        "subscribers": s["subscribers"],
                        "link": format!("https://www.reddit.com/r/{}/", sr),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(json!({ "username": name, "subreddits": subs, "count": subs.len() }))
}

pub async fn users_batch(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let raw = q_req(q, "users")?;
    let refs: Vec<String> = raw
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(100)
        .collect();
    let results: Vec<Value> = stream::iter(refs)
        .map(|r| async move {
            let name = resolve_user_name(client, &r).await.ok()?;
            let about = client.get_json(&format!("/user/{}/about", name), &[]).await.ok()?;
            Some(parse_user(&about))
        })
        .buffer_unordered(FANOUT_CONCURRENCY)
        .filter_map(|x| async move { x })
        .collect()
        .await;
    Ok(json!({ "users": results, "count": results.len() }))
}

// ---- FEEDS (3) -----------------------------------------------------------------------------

pub async fn feeds_popular(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let sort = safe_listing_sort(q_str(q, "sort"));
    let mut params = page_params(q, 25);
    params.push(("geo_filter", q_str(q, "country").unwrap_or("GLOBAL").to_uppercase()));
    if let Some(t) = q_str(q, "time") {
        params.push(("t", t.into()));
    }
    let val = client.get_json(&format!("/r/popular/{}", sort), &params).await?;
    Ok(parse_listing(&val, "posts", |c| Some(parse_post(c))))
}

pub async fn feeds_all(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let sort = safe_listing_sort(q_str(q, "sort"));
    let mut params = page_params(q, 25);
    if let Some(t) = q_str(q, "time") {
        params.push(("t", t.into()));
    }
    let val = client.get_json(&format!("/r/all/{}", sort), &params).await?;
    Ok(parse_listing(&val, "posts", |c| Some(parse_post(c))))
}

pub async fn feeds_best(client: &RedditClient, q: &HashMap<String, String>) -> Result<Value> {
    let val = client.get_json("/best", &page_params(q, 25)).await?;
    Ok(parse_listing(&val, "posts", |c| Some(parse_post(c))))
}
