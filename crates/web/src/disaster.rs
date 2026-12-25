use super::{authorized,storage_error,AppState};
use axum::{extract::State,http::{HeaderMap,StatusCode},response::{Html,IntoResponse,Response},Json};
use dao_contracts::{disaster::WardCommand,Subject};
pub(super) async fn page()->Html<&'static str>{Html(include_str!("../../../assets/disasters.html"))}
pub(super) async fn weather(State(s):State<AppState>)->Response{
    match s.store.weather().await{Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e)}
}
pub(super) async fn ward(State(s):State<AppState>,headers:HeaderMap)->Response{
    if !authorized(&headers,&s.token){return StatusCode::UNAUTHORIZED.into_response();}
    match s.store.ward(&Subject::local_demo()).await{Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e)}
}
pub(super) async fn install(State(s):State<AppState>,headers:HeaderMap,Json(cmd):Json<WardCommand>)->Response{
    if !authorized(&headers,&s.token){return StatusCode::UNAUTHORIZED.into_response();}
    match s.store.install_ward(&Subject::local_demo(),&cmd).await{Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e)}
}
