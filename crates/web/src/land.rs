use super::{storage_error,AppState};
use axum::{extract::State,http::{HeaderMap,StatusCode},response::{Html,IntoResponse,Response},Json};
use dao_contracts::land::LandCommand;
pub(super) async fn page()->Html<&'static str>{Html(include_str!("../../../assets/land.html"))}
pub(super) async fn view(State(s):State<AppState>,headers:HeaderMap)->Response{
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.land(&subject).await{
        Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e),
    }
}
pub(super) async fn command(State(s):State<AppState>,headers:HeaderMap,Json(cmd):Json<LandCommand>)->Response{
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.land_command(&subject,&cmd).await{
        Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e),
    }
}
