use super::{storage_error,AppState};
use axum::{extract::{State,Query},http::{HeaderMap,StatusCode},response::{Html,IntoResponse,Response},Json};
use dao_contracts::titles::EquipTitle;
use serde::Deserialize;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Filter{profession:Option<String>}
pub(super) async fn page()->Html<&'static str>{Html(include_str!("../../../assets/titles.html"))}
pub(super) async fn view(State(s):State<AppState>,headers:HeaderMap)->Response{
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.titles(&subject).await{
        Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e),
    }
}
pub(super) async fn equip(State(s):State<AppState>,headers:HeaderMap,Json(cmd):Json<EquipTitle>)->Response{
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.equip_title(&subject,&cmd).await{
        Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e),
    }
}
pub(super) async fn leaderboard(State(s):State<AppState>,Query(f):Query<Filter>)->Response{
    match s.store.leaderboard(f.profession.as_deref()).await{
        Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e),
    }
}
