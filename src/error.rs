use axum::{http::StatusCode, response::IntoResponse, Json};
use serde_json::json;

#[derive(Debug, Clone)]
pub enum ScraperError {
    BadRequest(String),
    NotFound(String),
    Blocked(String),
    RateLimited(String),
    Upstream(String),
}

impl std::fmt::Display for ScraperError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadRequest(m) => write!(f, "{}", m),
            Self::NotFound(m) => write!(f, "{}", m),
            Self::Blocked(m) => write!(f, "blocked: {}", m),
            Self::RateLimited(m) => write!(f, "rate limited: {}", m),
            Self::Upstream(m) => write!(f, "upstream error: {}", m),
        }
    }
}

impl std::error::Error for ScraperError {}

impl ScraperError {
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Blocked(_) | Self::RateLimited(_) | Self::Upstream(_))
    }

    pub fn status_code(&self) -> StatusCode {
        match self {
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Blocked(_) | Self::RateLimited(_) | Self::Upstream(_) => StatusCode::BAD_GATEWAY,
        }
    }
}

impl IntoResponse for ScraperError {
    fn into_response(self) -> axum::response::Response {
        let code = self.status_code();
        let body = Json(json!({ "error": self.to_string() }));
        (code, body).into_response()
    }
}

pub type Result<T> = std::result::Result<T, ScraperError>;
