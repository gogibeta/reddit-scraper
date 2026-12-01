use reddit_scraper::parsers::*;
use reddit_scraper::refs::*;
use reddit_scraper::routes::ENDPOINT_PATHS;
use serde_json::json;

#[test]
fn test_endpoint_count_is_40() {
    assert_eq!(ENDPOINT_PATHS.len(), 40);
}

#[test]
fn test_resolve_refs() {
    assert_eq!(resolve_subreddit("r/rust").unwrap().name.as_deref(), Some("rust"));
    assert_eq!(resolve_subreddit("https://www.reddit.com/r/Technology/top/").unwrap().name.as_deref(), Some("Technology"));
    assert_eq!(resolve_subreddit("t5_2qh0y").unwrap().id.as_deref(), Some("t5_2qh0y"));
    assert!(resolve_subreddit("https://example.com/r/rust").is_err());

    assert_eq!(resolve_post("z1c9z").unwrap().id.as_deref(), Some("z1c9z"));
    assert_eq!(resolve_post("t3_z1c9z").unwrap().id.as_deref(), Some("z1c9z"));
    assert_eq!(resolve_post("https://redd.it/z1c9z").unwrap().id.as_deref(), Some("z1c9z"));
    assert_eq!(resolve_post("https://www.reddit.com/r/IAmA/comments/z1c9z/obama/").unwrap().id.as_deref(), Some("z1c9z"));
    assert_eq!(resolve_post("https://www.reddit.com/r/python/s/AbCd123").unwrap().share.as_deref(), Some("/r/python/s/AbCd123"));

    assert_eq!(resolve_user("u/spez").unwrap().name.as_deref(), Some("spez"));
    assert_eq!(resolve_user("https://www.reddit.com/user/spez/comments/").unwrap().name.as_deref(), Some("spez"));
    assert_eq!(resolve_user("t2_1w72").unwrap().id.as_deref(), Some("t2_1w72"));

    let c = resolve_comment("https://www.reddit.com/r/x/comments/1wjjbga/slug/paj0q5z/").unwrap();
    assert_eq!(c.id, "paj0q5z");
    assert_eq!(c.post_id.as_deref(), Some("1wjjbga"));
}

#[test]
fn test_parsers_and_insights() {
    let raw_post = json!({
        "kind": "t3",
        "data": {
            "id": "z1c9z", "name": "t3_z1c9z", "title": "AMA", "selftext": "Hello",
            "permalink": "/r/IAmA/comments/z1c9z/ama/", "url": "https://reddit.com/r/IAmA/comments/z1c9z/ama/",
            "domain": "self.IAmA", "created_utc": 1346270496.0, "subreddit": "IAmA",
            "subreddit_id": "t5_2qzb6", "subreddit_subscribers": 22000000,
            "author": "PresidentObama", "score": 216179, "upvote_ratio": 0.68,
            "num_comments": 22719, "link_flair_text": "Politics",
            "preview": { "images": [{ "source": { "url": "https://i.redd.it/a.jpg", "width": 1000, "height": 500 }, "resolutions": [{ "url": "https://i.redd.it/a_sm.jpg", "width": 320, "height": 160 }] }] }
        }
    });
    let post = parse_post(&raw_post);
    assert_eq!(post["id"], "z1c9z");
    assert_eq!(post["created_at"], "2012-08-29T20:01:36Z");
    assert_eq!(post["media"][0]["sizes"][0]["width"], 320);

    let insights = compute_subreddit_insights("IAmA", &[post.clone()]);
    assert_eq!(insights["sample_size"], 1);
    assert_eq!(insights["top_flairs"][0]["flair"], "Politics");

    let uins = compute_user_insights("PresidentObama", &[post]);
    assert_eq!(uins["active_subreddits"][0]["subreddit"], "IAmA");

    let html = r#"<shreddit-comment thingid="t1_abc" author="alice" depth="0" score="42">Great post!</shreddit-comment>"#;
    let parsed_c = parse_shreddit_comments_html(html);
    assert_eq!(parsed_c.len(), 1);
    assert_eq!(parsed_c[0]["id"], "abc");
    assert_eq!(parsed_c[0]["stats"]["score"], 42);
}
