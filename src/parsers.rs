use chrono::{DateTime, Timelike, Utc};
use scraper::{Html, Selector};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

pub fn iso_from_utc(ts: Option<f64>) -> Option<String> {
    let t = ts?;
    let secs = t as i64;
    DateTime::<Utc>::from_timestamp(secs, 0).map(|d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

pub fn unwrap_data(v: &Value) -> &Value {
    v.get("data").unwrap_or(v)
}

pub fn parse_post(raw: &Value) -> Value {
    let d = unwrap_data(raw);
    let permalink = d["permalink"].as_str().unwrap_or("");
    let link = if permalink.starts_with('/') {
        format!("https://www.reddit.com{}", permalink)
    } else {
        permalink.to_string()
    };

    let media = extract_post_media(d);

    json!({
        "id": d["id"],
        "fullname": d["name"],
        "title": d["title"],
        "text": d["selftext"],
        "link": link,
        "url": d["url"],
        "domain": d["domain"],
        "created_at": iso_from_utc(d["created_utc"].as_f64()),
        "subreddit": {
            "name": d["subreddit"],
            "id": d["subreddit_id"],
            "subscriber_count": d["subreddit_subscribers"],
        },
        "author": {
            "username": d["author"],
            "id": d["author_fullname"],
            "flair": { "text": d["author_flair_text"] },
        },
        "flair": { "text": d["link_flair_text"] },
        "stats": {
            "score": d["score"],
            "upvote_ratio": d["upvote_ratio"],
            "comment_count": d["num_comments"],
            "crosspost_count": d["num_crossposts"],
        },
        "flags": {
            "is_self": d["is_self"],
            "is_video": d["is_video"],
            "is_gallery": d["is_gallery"],
            "over_18": d["over_18"],
            "spoiler": d["spoiler"],
            "stickied": d["stickied"],
            "locked": d["locked"],
            "archived": d["archived"],
        },
        "media": media,
    })
}

pub fn extract_post_media(d: &Value) -> Vec<Value> {
    let mut items = Vec::new();

    // Reddit-hosted video
    if let Some(rv) = d.get("secure_media").and_then(|m| m.get("reddit_video"))
        .or_else(|| d.get("media").and_then(|m| m.get("reddit_video")))
    {
        items.push(json!({
            "type": "video",
            "url": rv["fallback_url"],
            "hls_url": rv["hls_url"],
            "dash_url": rv["dash_url"],
            "width": rv["width"],
            "height": rv["height"],
            "duration": rv["duration"],
            "has_audio": rv["has_audio"],
        }));
    }

    // Gallery items
    if let Some(meta) = d.get("media_metadata").and_then(|m| m.as_object()) {
        let order: Vec<&str> = d["gallery_data"]["items"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x["media_id"].as_str()).collect())
            .unwrap_or_else(|| meta.keys().map(|k| k.as_str()).collect());
        for mid in order {
            if let Some(entry) = meta.get(mid) {
                let sizes: Vec<Value> = entry["p"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .map(|p| json!({ "url": p["u"], "width": p["x"], "height": p["y"] }))
                            .collect()
                    })
                    .unwrap_or_default();
                items.push(json!({
                    "type": "image",
                    "id": mid,
                    "mime": entry["m"],
                    "url": entry["s"]["u"].as_str().or_else(|| entry["s"]["gif"].as_str()),
                    "width": entry["s"]["x"],
                    "height": entry["s"]["y"],
                    "sizes": sizes,
                }));
            }
        }
    }

    // Preview images (when not gallery)
    if items.is_empty() {
        if let Some(imgs) = d["preview"]["images"].as_array() {
            for img in imgs {
                let sizes: Vec<Value> = img["resolutions"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .map(|r| json!({ "url": r["url"], "width": r["width"], "height": r["height"] }))
                            .collect()
                    })
                    .unwrap_or_default();
                items.push(json!({
                    "type": "image",
                    "url": img["source"]["url"],
                    "width": img["source"]["width"],
                    "height": img["source"]["height"],
                    "sizes": sizes,
                }));
            }
        }
    }

    items
}

pub fn parse_comment(raw: &Value, depth: usize) -> Option<Value> {
    if raw["kind"].as_str() == Some("more") {
        return None;
    }
    let d = unwrap_data(raw);
    let id = d["id"].as_str()?;
    let mut replies = Vec::new();
    if let Some(children) = d["replies"]["data"]["children"].as_array() {
        for child in children {
            if let Some(c) = parse_comment(child, depth + 1) {
                replies.push(c);
            }
        }
    }
    let permalink = d["permalink"].as_str().unwrap_or("");
    Some(json!({
        "id": id,
        "fullname": d["name"],
        "parent_id": d["parent_id"],
        "link_id": d["link_id"],
        "depth": depth,
        "text": d["body"],
        "link": if permalink.starts_with('/') { format!("https://www.reddit.com{}", permalink) } else { permalink.to_string() },
        "created_at": iso_from_utc(d["created_utc"].as_f64()),
        "author": {
            "username": d["author"],
            "id": d["author_fullname"],
            "flair": { "text": d["author_flair_text"] },
            "is_submitter": d["is_submitter"],
        },
        "stats": {
            "score": d["score"],
            "controversiality": d["controversiality"],
        },
        "subreddit": d["subreddit"],
        "replies": replies,
    }))
}

pub fn flatten_comments(tree: &[Value], out: &mut Vec<Value>, max: usize) {
    for node in tree {
        if out.len() >= max {
            return;
        }
        let mut flat = node.clone();
        if let Some(obj) = flat.as_object_mut() {
            obj.remove("replies");
        }
        out.push(flat);
        if let Some(replies) = node["replies"].as_array() {
            flatten_comments(replies, out, max);
        }
    }
}

pub fn parse_subreddit(raw: &Value) -> Value {
    let d = unwrap_data(raw);
    let name = d["display_name"].as_str().unwrap_or("");
    json!({
        "id": d["id"],
        "fullname": d["name"],
        "name": name,
        "title": d["title"],
        "link": format!("https://www.reddit.com/r/{}/", name),
        "description": d["public_description"],
        "sidebar": d["description"],
        "created_at": iso_from_utc(d["created_utc"].as_f64()),
        "stats": {
            "subscriber_count": d["subscribers"],
            "active_users": d["accounts_active"],
        },
        "flags": {
            "over_18": d["over18"],
            "subreddit_type": d["subreddit_type"],
            "allow_images": d["allow_images"],
            "allow_videos": d["allow_videos"],
        },
        "icon_url": d["community_icon"].as_str().filter(|s| !s.is_empty()).or_else(|| d["icon_img"].as_str()),
        "banner_url": d["banner_background_image"].as_str().filter(|s| !s.is_empty()).or_else(|| d["banner_img"].as_str()),
    })
}

pub fn parse_user(raw: &Value) -> Value {
    let d = unwrap_data(raw);
    let name = d["name"].as_str().unwrap_or("");
    json!({
        "id": d["id"],
        "username": name,
        "link": format!("https://www.reddit.com/user/{}/", name),
        "created_at": iso_from_utc(d["created_utc"].as_f64()),
        "karma": {
            "total": d["total_karma"],
            "post": d["link_karma"],
            "comment": d["comment_karma"],
            "awardee": d["awardee_karma"],
            "awarder": d["awarder_karma"],
        },
        "flags": {
            "is_mod": d["is_mod"],
            "is_gold": d["is_gold"],
            "is_suspended": d["is_suspended"],
            "verified": d["verified"],
        },
        "bio": d["subreddit"]["public_description"],
        "icon_url": d["icon_img"],
    })
}

pub fn parse_listing<F>(payload: &Value, key: &str, f: F) -> Value
where
    F: Fn(&Value) -> Option<Value>,
{
    let data = unwrap_data(payload);
    let items: Vec<Value> = data["children"]
        .as_array()
        .map(|arr| arr.iter().filter_map(f).collect())
        .unwrap_or_default();
    let count = items.len();
    json!({
        key: items,
        "count": count,
        "next_cursor": data["after"],
    })
}

pub fn parse_rules(payload: &Value) -> Value {
    let rules: Vec<Value> = payload["rules"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|r| {
                    json!({
                        "priority": r["priority"],
                        "short_name": r["short_name"],
                        "description": r["description"],
                        "kind": r["kind"],
                        "violation_reason": r["violation_reason"],
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    json!({ "rules": rules, "count": rules.len() })
}

pub fn parse_trophies(payload: &Value) -> Value {
    let items: Vec<Value> = payload["data"]["trophies"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|t| {
                    let d = unwrap_data(t);
                    json!({
                        "name": d["name"],
                        "description": d["description"],
                        "icon_url": d["icon_70"],
                        "granted_at": iso_from_utc(d["granted_at"].as_f64()),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    json!({ "trophies": items, "count": items.len() })
}

/// Parse shreddit HTML comments / search cards with minimal allocations.
pub fn parse_shreddit_comments_html(html: &str) -> Vec<Value> {
    let doc = Html::parse_document(html);
    let sel = Selector::parse("shreddit-comment").unwrap();
    let mut out = Vec::new();
    for el in doc.select(&sel) {
        let a = el.value();
        let text: String = el
            .text()
            .collect::<Vec<_>>()
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        out.push(json!({
            "id": a.attr("thingid").map(|s| s.trim_start_matches("t1_")),
            "author": { "username": a.attr("author") },
            "depth": a.attr("depth").and_then(|d| d.parse::<usize>().ok()).unwrap_or(0),
            "stats": { "score": a.attr("score").and_then(|s| s.parse::<i64>().ok()) },
            "permalink": a.attr("permalink"),
            "text": text,
        }));
    }
    out
}

pub fn parse_www_search_html(html: &str) -> Vec<Value> {
    let doc = Html::parse_document(html);
    let sel = Selector::parse("a[href*='/comments/']").unwrap();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for el in doc.select(&sel) {
        let Some(href) = el.value().attr("href") else { continue };
        if !seen.insert(href.to_string()) {
            continue;
        }
        let text: String = el
            .text()
            .collect::<Vec<_>>()
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if text.is_empty() {
            continue;
        }
        let link = if href.starts_with("http") {
            href.to_string()
        } else {
            format!("https://www.reddit.com{}", href)
        };
        out.push(json!({ "title": text, "link": link }));
    }
    out
}

pub fn parse_explore_leaderboard_html(html: &str) -> Vec<Value> {
    let doc = Html::parse_document(html);
    let sel = Selector::parse("a[href^='/r/']").unwrap();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for el in doc.select(&sel) {
        let Some(href) = el.value().attr("href") else { continue };
        let name = href.trim_start_matches("/r/").trim_matches('/');
        if name.is_empty() || name.contains('/') || !seen.insert(name.to_lowercase()) {
            continue;
        }
        out.push(json!({
            "rank": out.len() + 1,
            "name": name,
            "link": format!("https://www.reddit.com/r/{}/", name),
        }));
    }
    out
}

pub fn compute_subreddit_insights(subreddit: &str, posts: &[Value]) -> Value {
    let mut by_hour = [0usize; 24];
    let mut score_by_hour = [0i64; 24];
    let mut flairs: HashMap<String, usize> = HashMap::new();
    let mut authors: HashMap<String, usize> = HashMap::new();
    let mut min_ts = i64::MAX;
    let mut max_ts = i64::MIN;

    for p in posts {
        if let Some(iso) = p["created_at"].as_str() {
            if let Ok(dt) = DateTime::parse_from_rfc3339(iso) {
                let h = dt.hour() as usize;
                by_hour[h] += 1;
                score_by_hour[h] += p["stats"]["score"].as_i64().unwrap_or(0);
                let ts = dt.timestamp();
                min_ts = min_ts.min(ts);
                max_ts = max_ts.max(ts);
            }
        }
        if let Some(f) = p["flair"]["text"].as_str().filter(|s| !s.is_empty()) {
            *flairs.entry(f.to_string()).or_insert(0) += 1;
        }
        if let Some(a) = p["author"]["username"].as_str().filter(|s| *s != "[deleted]") {
            *authors.entry(a.to_string()).or_insert(0) += 1;
        }
    }

    let days = if max_ts > min_ts {
        ((max_ts - min_ts) as f64 / 86400.0).max(0.01)
    } else {
        1.0
    };
    let mut best_hours: Vec<Value> = (0..24)
        .filter(|&h| by_hour[h] > 0)
        .map(|h| {
            json!({
                "hour_utc": h,
                "post_count": by_hour[h],
                "avg_score": (score_by_hour[h] as f64 / by_hour[h] as f64).round(),
            })
        })
        .collect();
    best_hours.sort_by(|a, b| {
        b["avg_score"]
            .as_f64()
            .unwrap_or(0.0)
            .partial_cmp(&a["avg_score"].as_f64().unwrap_or(0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut top_flairs: Vec<(String, usize)> = flairs.into_iter().collect();
    top_flairs.sort_by(|a, b| b.1.cmp(&a.1));
    top_flairs.truncate(10);

    let mut top_authors: Vec<(String, usize)> = authors.into_iter().collect();
    top_authors.sort_by(|a, b| b.1.cmp(&a.1));
    top_authors.truncate(10);

    json!({
        "subreddit": subreddit,
        "sample_size": posts.len(),
        "posts_per_day": ((posts.len() as f64 / days) * 100.0).round() / 100.0,
        "best_posting_hours_utc": best_hours.into_iter().take(6).collect::<Vec<_>>(),
        "top_flairs": top_flairs.into_iter().map(|(k, v)| json!({ "flair": k, "count": v })).collect::<Vec<_>>(),
        "top_authors": top_authors.into_iter().map(|(k, v)| json!({ "username": k, "post_count": v })).collect::<Vec<_>>(),
    })
}

pub fn compute_user_insights(username: &str, items: &[Value]) -> Value {
    let mut by_sub: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_hour = [0usize; 24];
    for it in items {
        let sub = it["subreddit"]["name"]
            .as_str()
            .or_else(|| it["subreddit"].as_str())
            .unwrap_or("unknown");
        *by_sub.entry(sub.to_string()).or_insert(0) += 1;
        if let Some(iso) = it["created_at"].as_str() {
            if let Ok(dt) = DateTime::parse_from_rfc3339(iso) {
                by_hour[dt.hour() as usize] += 1;
            }
        }
    }
    let mut subs: Vec<(String, usize)> = by_sub.into_iter().collect();
    subs.sort_by(|a, b| b.1.cmp(&a.1));
    let mut peak_hour = 0usize;
    for h in 1..24 {
        if by_hour[h] > by_hour[peak_hour] {
            peak_hour = h;
        }
    }
    json!({
        "username": username,
        "sample_size": items.len(),
        "peak_hour_utc": peak_hour,
        "active_subreddits": subs.into_iter().take(15).map(|(s, c)| json!({
            "subreddit": s,
            "link": format!("https://www.reddit.com/r/{}/", s),
            "item_count": c,
        })).collect::<Vec<_>>(),
    })
}
