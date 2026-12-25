use super::{storage_error,AppState};
use axum::{extract::State,response::{Html,IntoResponse,Response},Json};

pub(super) async fn page()->Html<&'static str>{
    Html(include_str!("../../../assets/npc.html"))
}
pub(super) async fn list(State(s):State<AppState>)->Response{
    match s.store.npcs().await{
        Ok(v)=>Json(v).into_response(),
        Err(e)=>storage_error(e),
    }
}
