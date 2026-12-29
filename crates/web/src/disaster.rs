use super::{storage_error,AppState};
use axum::{extract::State,http::{HeaderMap,StatusCode},response::{Html,IntoResponse,Response},Json};
use dao_contracts::disaster::WardCommand;
pub(super) async fn page()->Html<&'static str>{Html(include_str!("../../../assets/disasters.html"))}
pub(super) async fn weather(State(s):State<AppState>)->Response{
    match s.store.weather().await{Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e)}
}
pub(super) async fn ward(State(s):State<AppState>,headers:HeaderMap)->Response{
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.ward(&subject).await{Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e)}
}
pub(super) async fn install(State(s):State<AppState>,headers:HeaderMap,Json(cmd):Json<WardCommand>)->Response{
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.install_ward(&subject,&cmd).await{Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e)}
}
