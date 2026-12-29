use super::{storage_error,AppState};
use axum::{extract::State,http::{HeaderMap,StatusCode},response::{Html,IntoResponse,Response},Json};
use dao_contracts::sect::SectCommand;
pub(super) async fn page()->Html<&'static str>{Html(include_str!("../../../assets/sects.html"))}
pub(super) async fn list(State(s):State<AppState>)->Response{
    match s.store.sects().await{Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e)}
}
pub(super) async fn view(State(s):State<AppState>,headers:HeaderMap)->Response{
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.sect(&subject).await{Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e)}
}
pub(super) async fn command(State(s):State<AppState>,headers:HeaderMap,Json(cmd):Json<SectCommand>)->Response{
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.sect_command(&subject,&cmd).await{Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e)}
}

pub(super) async fn rank(State(s):State<AppState>)->Response{
    match s.store.sect_rank().await{
        Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e),
    }
}
