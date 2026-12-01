use crate::client::RedditClient;
use crate::endpoints as E;
use crate::error::Result;
use axum::{
    extract::{Query, State},
    routing::get,
    Json, Router,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

pub const ENDPOINT_PATHS: &[&str] = &[
    "/posts/comments", "/posts/details", "/posts/comments/export", "/posts/media",
    "/posts/duplicates", "/posts/batch", "/posts/by-url", "/comments/details",
    "/search/autocomplete", "/search/posts", "/search/comments", "/search/media",
    "/search/subreddits", "/search/users",
    "/subreddits/posts", "/subreddits/details", "/subreddits/search", "/subreddits/comments",
    "/subreddits/insights", "/subreddits/rules", "/subreddits/wiki", "/subreddits/similar",
    "/subreddits/sticky", "/subreddits/flairs", "/subreddits/batch", "/subreddits/leaderboard",
    "/subreddits/popular", "/subreddits/new",
    "/users/details", "/users/posts", "/users/comments", "/users/overview",
    "/users/insights", "/users/active-subreddits", "/users/trophies", "/users/moderated",
    "/users/batch",
    "/feeds/popular", "/feeds/all", "/feeds/best",
];

async fn health() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "engine": "reddit-scraper-rust",
        "version": env!("CARGO_PKG_VERSION"),
        "endpoints": ENDPOINT_PATHS,
    }))
}

macro_rules! mount_ep {
    ($router:expr, $path:expr, $handler:path) => {{
        async fn h(
            State(client): State<Arc<RedditClient>>,
            Query(q): Query<HashMap<String, String>>,
        ) -> Result<Json<Value>> {
            Ok(Json($handler(&client, &q).await?))
        }
        $router
            .route($path, get(h))
            .route(concat!("/reddit", $path), get(h))
    }};
}

pub fn build_router(client: Arc<RedditClient>) -> Router {
    let r = Router::new()
        .route("/", get(health))
        .route("/health", get(health));

    let r = mount_ep!(r, "/posts/comments", E::posts_comments);
    let r = mount_ep!(r, "/posts/details", E::posts_details);
    let r = mount_ep!(r, "/posts/comments/export", E::posts_export);
    let r = mount_ep!(r, "/posts/media", E::posts_media);
    let r = mount_ep!(r, "/posts/duplicates", E::posts_duplicates);
    let r = mount_ep!(r, "/posts/batch", E::posts_batch);
    let r = mount_ep!(r, "/posts/by-url", E::posts_by_url);
    let r = mount_ep!(r, "/comments/details", E::comments_details);

    let r = mount_ep!(r, "/search/autocomplete", E::search_autocomplete);
    let r = mount_ep!(r, "/search/posts", E::search_posts);
    let r = mount_ep!(r, "/search/comments", E::search_comments);
    let r = mount_ep!(r, "/search/media", E::search_media);
    let r = mount_ep!(r, "/search/subreddits", E::search_subreddits);
    let r = mount_ep!(r, "/search/users", E::search_users);

    let r = mount_ep!(r, "/subreddits/posts", E::subreddits_posts);
    let r = mount_ep!(r, "/subreddits/details", E::subreddits_details);
    let r = mount_ep!(r, "/subreddits/search", E::subreddits_search);
    let r = mount_ep!(r, "/subreddits/comments", E::subreddits_comments);
    let r = mount_ep!(r, "/subreddits/insights", E::subreddits_insights);
    let r = mount_ep!(r, "/subreddits/rules", E::subreddits_rules);
    let r = mount_ep!(r, "/subreddits/wiki", E::subreddits_wiki);
    let r = mount_ep!(r, "/subreddits/similar", E::subreddits_similar);
    let r = mount_ep!(r, "/subreddits/sticky", E::subreddits_sticky);
    let r = mount_ep!(r, "/subreddits/flairs", E::subreddits_flairs);
    let r = mount_ep!(r, "/subreddits/batch", E::subreddits_batch);
    let r = mount_ep!(r, "/subreddits/leaderboard", E::subreddits_leaderboard);
    let r = mount_ep!(r, "/subreddits/popular", E::subreddits_popular);
    let r = mount_ep!(r, "/subreddits/new", E::subreddits_new);

    let r = mount_ep!(r, "/users/details", E::users_details);
    let r = mount_ep!(r, "/users/posts", E::users_posts);
    let r = mount_ep!(r, "/users/comments", E::users_comments);
    let r = mount_ep!(r, "/users/overview", E::users_overview);
    let r = mount_ep!(r, "/users/insights", E::users_insights);
    let r = mount_ep!(r, "/users/active-subreddits", E::users_active_subreddits);
    let r = mount_ep!(r, "/users/trophies", E::users_trophies);
    let r = mount_ep!(r, "/users/moderated", E::users_moderated);
    let r = mount_ep!(r, "/users/batch", E::users_batch);

    let r = mount_ep!(r, "/feeds/popular", E::feeds_popular);
    let r = mount_ep!(r, "/feeds/all", E::feeds_all);
    let r = mount_ep!(r, "/feeds/best", E::feeds_best);

    r.with_state(client)
}

pub async fn dispatch_cli_endpoint(
    client: &RedditClient,
    path: &str,
    q: &HashMap<String, String>,
) -> Result<Value> {
    let norm = path.strip_prefix("/reddit").unwrap_or(path);
    match norm {
        "/posts/comments" => E::posts_comments(client, q).await,
        "/posts/details" => E::posts_details(client, q).await,
        "/posts/comments/export" => E::posts_export(client, q).await,
        "/posts/media" => E::posts_media(client, q).await,
        "/posts/duplicates" => E::posts_duplicates(client, q).await,
        "/posts/batch" => E::posts_batch(client, q).await,
        "/posts/by-url" => E::posts_by_url(client, q).await,
        "/comments/details" => E::comments_details(client, q).await,
        "/search/autocomplete" => E::search_autocomplete(client, q).await,
        "/search/posts" => E::search_posts(client, q).await,
        "/search/comments" => E::search_comments(client, q).await,
        "/search/media" => E::search_media(client, q).await,
        "/search/subreddits" => E::search_subreddits(client, q).await,
        "/search/users" => E::search_users(client, q).await,
        "/subreddits/posts" => E::subreddits_posts(client, q).await,
        "/subreddits/details" => E::subreddits_details(client, q).await,
        "/subreddits/search" => E::subreddits_search(client, q).await,
        "/subreddits/comments" => E::subreddits_comments(client, q).await,
        "/subreddits/insights" => E::subreddits_insights(client, q).await,
        "/subreddits/rules" => E::subreddits_rules(client, q).await,
        "/subreddits/wiki" => E::subreddits_wiki(client, q).await,
        "/subreddits/similar" => E::subreddits_similar(client, q).await,
        "/subreddits/sticky" => E::subreddits_sticky(client, q).await,
        "/subreddits/flairs" => E::subreddits_flairs(client, q).await,
        "/subreddits/batch" => E::subreddits_batch(client, q).await,
        "/subreddits/leaderboard" => E::subreddits_leaderboard(client, q).await,
        "/subreddits/popular" => E::subreddits_popular(client, q).await,
        "/subreddits/new" => E::subreddits_new(client, q).await,
        "/users/details" => E::users_details(client, q).await,
        "/users/posts" => E::users_posts(client, q).await,
        "/users/comments" => E::users_comments(client, q).await,
        "/users/overview" => E::users_overview(client, q).await,
        "/users/insights" => E::users_insights(client, q).await,
        "/users/active-subreddits" => E::users_active_subreddits(client, q).await,
        "/users/trophies" => E::users_trophies(client, q).await,
        "/users/moderated" => E::users_moderated(client, q).await,
        "/users/batch" => E::users_batch(client, q).await,
        "/feeds/popular" => E::feeds_popular(client, q).await,
        "/feeds/all" => E::feeds_all(client, q).await,
        "/feeds/best" => E::feeds_best(client, q).await,
        other => Err(crate::error::ScraperError::NotFound(format!("unknown endpoint: {}", other))),
    }
}
