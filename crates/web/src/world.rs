use super::{authorized, storage_error, AppState};
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    Json,
};
use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct Window {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

pub(super) async fn page() -> Html<&'static str> {
    Html(include_str!("../../../assets/world.html"))
}

pub(super) async fn tiles(State(s): State<AppState>, Query(w): Query<Window>) -> Response {
    match s.store.tiles(w.x, w.y, w.width, w.height).await {
        Ok(tiles) => Json(tiles).into_response(),
        Err(e) => storage_error(e),
    }
}

pub(super) async fn estate(State(s): State<AppState>, headers: HeaderMap) -> Response {
    if !authorized(&headers, &s.token) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match s.store.estate(&dao_contracts::Subject::local_demo()).await {
        Ok(Some(estate)) => Json(estate).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => storage_error(e),
    }
}
