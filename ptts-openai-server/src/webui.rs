//! The built-in web UI: one HTML page served at `/` and `/ui`, exercising the server's API.

use axum::http::header;
use axum::response::{Html, IntoResponse, Response};

const INDEX: &str = include_str!("../webui/index.html");

pub async fn index() -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Html(INDEX)).into_response()
}
