use super::{authorized,storage_error,AppState};
use axum::{extract::State,http::{HeaderMap,StatusCode},response::{Html,IntoResponse,Response},Json};
use dao_contracts::{cultivation::CultCommand,Subject};
pub(super) async fn page()->Html<&'static str>{Html(include_str!("../../../assets/cultivation.html"))}
pub(super) async fn view(State(s):State<AppState>,headers:HeaderMap)->Response{
    if !authorized(&headers,&s.token){return StatusCode::UNAUTHORIZED.into_response();}
    match s.store.cultivation(&Subject::local_demo()).await{
        Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e),
    }
}
pub(super) async fn command(State(s):State<AppState>,headers:HeaderMap,Json(cmd):Json<CultCommand>)->Response{
    if !authorized(&headers,&s.token){return StatusCode::UNAUTHORIZED.into_response();}
    match s.store.cultivation_command(&Subject::local_demo(),&cmd).await{
        Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e),
    }
}
