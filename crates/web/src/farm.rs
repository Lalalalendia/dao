use super::{storage_error,AppState};
use axum::{
    extract::State,
    http::{HeaderMap,StatusCode},
    response::{Html,IntoResponse,Response},
    Json,
};
use dao_contracts::farm::FarmCommand;

pub(super) async fn page() -> Html<&'static str> {
    Html(include_str!("../../../assets/farm.html"))
}

pub(super) async fn view(State(s):State<AppState>,headers:HeaderMap)->Response {
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.farm(&subject).await {
        Ok(v)=>Json(v).into_response(),
        Err(e)=>storage_error(e),
    }
}

pub(super) async fn command(State(s):State<AppState>,headers:HeaderMap,Json(cmd):Json<FarmCommand>)->Response {
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.farm_command(&subject,&cmd).await {
        Ok(v)=>Json(v).into_response(),
        Err(e)=>storage_error(e),
    }
}
