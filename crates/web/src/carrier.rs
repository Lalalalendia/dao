use super::{storage_error,AppState};
use axum::{extract::State,http::{HeaderMap,StatusCode},response::{Html,IntoResponse,Response},Json};
use dao_contracts::carrier::CarrierCommand;
pub(super) async fn page()->Html<&'static str>{Html(include_str!("../../../assets/carrier.html"))}
pub(super) async fn view(State(s):State<AppState>,headers:HeaderMap)->Response{
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.carrier(&subject).await{
        Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e),
    }
}
pub(super) async fn claim(State(s):State<AppState>,headers:HeaderMap,Json(cmd):Json<CarrierCommand>)->Response{
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.carrier_claim(&subject,&cmd).await{
        Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e),
    }
}
