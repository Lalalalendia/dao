use super::{authorized,storage_error,AppState};
use axum::{extract::State,http::{HeaderMap,StatusCode},response::{Html,IntoResponse,Response},Json};
use dao_contracts::{sect::SectCommand,Subject};
pub(super) async fn page()->Html<&'static str>{Html(include_str!("../../../assets/sects.html"))}
pub(super) async fn list(State(s):State<AppState>)->Response{
    match s.store.sects().await{Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e)}
}
pub(super) async fn view(State(s):State<AppState>,headers:HeaderMap)->Response{
    if !authorized(&headers,&s.token){return StatusCode::UNAUTHORIZED.into_response();}
    match s.store.sect(&Subject::local_demo()).await{Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e)}
}
pub(super) async fn command(State(s):State<AppState>,headers:HeaderMap,Json(cmd):Json<SectCommand>)->Response{
    if !authorized(&headers,&s.token){return StatusCode::UNAUTHORIZED.into_response();}
    match s.store.sect_command(&Subject::local_demo(),&cmd).await{Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e)}
}

pub(super) async fn rank(State(s):State<AppState>)->Response{
    match s.store.sect_rank().await{
        Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e),
    }
}
