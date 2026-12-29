use super::{storage_error,AppState};
use axum::{extract::{Query,State},http::{HeaderMap,StatusCode},response::{Html,IntoResponse,Response},Json};
use dao_contracts::market::MarketCommand;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Filter {item_code:String}
pub(super) async fn page()->Html<&'static str>{Html(include_str!("../../../assets/market.html"))}
pub(super) async fn view(State(s):State<AppState>,headers:HeaderMap,Query(f):Query<Filter>)->Response{
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.market(&subject,&f.item_code).await{
        Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e),
    }
}
pub(super) async fn refresh(State(s):State<AppState>,headers:HeaderMap,Query(f):Query<Filter>)->Response{
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.market_refresh(&subject,&f.item_code).await{
        Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e),
    }
}
pub(super) async fn overview(State(s):State<AppState>,headers:HeaderMap)->Response{
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.market_overview(&subject).await{
        Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e),
    }
}
pub(super) async fn trades(State(s):State<AppState>,headers:HeaderMap)->Response{
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.market_trades(&subject).await{
        Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e),
    }
}
pub(super) async fn command(State(s):State<AppState>,headers:HeaderMap,Json(cmd):Json<MarketCommand>)->Response{
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.market_command(&subject,&cmd).await{
        Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e),
    }
}

pub(super) async fn shipments(State(s):State<AppState>,headers:HeaderMap)->Response{
    let Some(subject)=s.auth.subject(&headers) else{return StatusCode::UNAUTHORIZED.into_response();};
    match s.store.shipments(&subject).await{
        Ok(v)=>Json(v).into_response(),Err(e)=>storage_error(e),
    }
}
