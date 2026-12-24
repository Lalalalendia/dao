use super::{authorized,storage_error,AppState};
use axum::{
    extract::{Query,State},
    http::{HeaderMap,StatusCode},
    response::{Html,IntoResponse,Response},
    Json,
};
use dao_contracts::{inventory::InventoryCommand,Subject};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Cursor {
    #[serde(default)]
    after_id:i64,
}

pub(super) async fn page()->Html<&'static str>{
    Html(include_str!("../../../assets/storage.html"))
}

pub(super) async fn view(State(s):State<AppState>,headers:HeaderMap,Query(c):Query<Cursor>)->Response{
    if !authorized(&headers,&s.token){return StatusCode::UNAUTHORIZED.into_response();}
    match s.store.inventory(&Subject::local_demo(),c.after_id).await{
        Ok(v)=>Json(v).into_response(),
        Err(e)=>storage_error(e),
    }
}

pub(super) async fn ledger(State(s):State<AppState>,headers:HeaderMap,Query(c):Query<Cursor>)->Response{
    if !authorized(&headers,&s.token){return StatusCode::UNAUTHORIZED.into_response();}
    match s.store.inventory_ledger(&Subject::local_demo(),c.after_id).await{
        Ok(v)=>Json(v).into_response(),
        Err(e)=>storage_error(e),
    }
}

pub(super) async fn command(State(s):State<AppState>,headers:HeaderMap,Json(cmd):Json<InventoryCommand>)->Response{
    if !authorized(&headers,&s.token){return StatusCode::UNAUTHORIZED.into_response();}
    match s.store.inventory_command(&Subject::local_demo(),&cmd).await{
        Ok(v)=>Json(v).into_response(),
        Err(e)=>storage_error(e),
    }
}
