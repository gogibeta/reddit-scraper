use reddit_scraper::client::RedditClient;
use reddit_scraper::routes::{build_router, dispatch_cli_endpoint, ENDPOINT_PATHS};
use std::collections::HashMap;
use std::sync::Arc;

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let proxy = std::env::var("REDDIT_PROXY").ok();
    let client = Arc::new(RedditClient::new(proxy.as_deref()).expect("failed to build HTTP client"));

    // Zero-overhead CLI argument parsing (no clap bloat -> saves ~1.5 MB binary size)
    match args.first().map(|s| s.as_str()) {
        Some("--version" | "-V") => {
            println!("reddit-scraper {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Some("--help" | "-h" | "help") => {
            print_help();
            return;
        }
        Some("endpoints") => {
            for ep in ENDPOINT_PATHS {
                println!("{}", ep);
            }
            return;
        }
        Some("fetch") => {
            let Some(path) = args.get(1) else {
                eprintln!("Usage: reddit-scraper fetch </endpoint> [key=value ...]");
                std::process::exit(1);
            };
            let mut q = HashMap::new();
            for kv in args.iter().skip(2) {
                if let Some((k, v)) = kv.split_once('=') {
                    q.insert(k.to_string(), v.to_string());
                }
            }
            match dispatch_cli_endpoint(&client, path, &q).await {
                Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap()),
                Err(e) => {
                    eprintln!("{}", serde_json::json!({ "error": e.to_string() }));
                    std::process::exit(1);
                }
            }
            return;
        }
        _ => {}
    }

    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8000);
    let addr = format!("0.0.0.0:{}", port);
    let app = build_router(client);

    println!("Reddit Scraper (Rust) listening on http://0.0.0.0:{}/", port);
    println!("Try: curl \"http://localhost:{}/posts/details?post=z1c9z\"", port);

    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .expect("failed to bind TCP listener");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("server error");
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

fn print_help() {
    println!(
        "reddit-scraper {} — Ultra-fast, low-RAM Rust Reddit API server & CLI\n\n\
         USAGE:\n  \
           reddit-scraper                          Start HTTP API server (PORT env, default 8000)\n  \
           reddit-scraper fetch <path> [k=v ...]   Call any of the 40 endpoints directly from CLI\n  \
           reddit-scraper endpoints                List all 40 supported endpoints\n  \
           reddit-scraper --version                Show version\n\n\
         ENVIRONMENT:\n  \
           PORT=8000                               HTTP listen port\n  \
           REDDIT_PROXY=http://user:pass@host:port Optional rotating proxy",
        env!("CARGO_PKG_VERSION")
    );
}
