use axum::{
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::get,
    Json, Router,
};
use dao_contracts::Subject;
use dao_engine::{CropSpec, CROPS, NPC_TARGET, REGIONS, STARTER_BALANCE_MINOR, STARTER_PLOTS};
use dao_storage::{Storage, StorageError};
use serde::Serialize;
use std::time::{SystemTime, UNIX_EPOCH};

mod world;
mod farm;
mod inventory;
mod market;
mod npc;
mod cultivation;
mod disaster;
mod titles;
mod sect;
mod land;
mod carrier;

#[derive(Clone)]
struct AppState {
    store: Storage,
    token: String,
}

#[derive(Serialize)]
struct Rules {
    server_unix_seconds: u64,
    regions: [&'static str; 7],
    crops: [CropSpec; 4],
    starter_balance_minor: i64,
    starter_plots: i32,
    planned_npcs: u32,
}

#[tokio::main]
async fn main() {
    let url = std::env::var("DAO_DATABASE_URL").expect("DAO_DATABASE_URL required");
    let token = std::env::var("DAO_DEV_TOKEN").expect("DAO_DEV_TOKEN required");
    assert!(
        token.len() >= 32 && token.bytes().all(|b| b.is_ascii_graphic()),
        "DAO_DEV_TOKEN must be at least 32 non-space ASCII characters"
    );
    let port: u16 = std::env::var("DAO_PORT")
        .unwrap_or_else(|_| "8080".into())
        .parse()
        .expect("invalid DAO_PORT");
    let store = Storage::connect(&url).await.expect("database unavailable or migration failed");
    let disaster_enabled=std::env::var("DAO_DISASTER_ENABLED").as_deref()==Ok("1");
    let npc_enabled=std::env::var("DAO_NPC_ENABLED").as_deref()==Ok("1");
    if npc_enabled {
        store.bootstrap_npcs().await.expect("NPC bootstrap failed");
    }
    let worker=store.clone();
    tokio::spawn(async move {
        let mut interval=tokio::time::interval(std::time::Duration::from_secs(30));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            if disaster_enabled && worker.disaster_schedule().await.is_err(){
                eprintln!("DAO disaster scheduling failed");
            }
            if worker.market_maintenance().await.is_err(){
                eprintln!("DAO market maintenance failed");
            }
            for _ in 0..4 {
                match worker.land_maintenance().await {
                    Ok(true)=>(),Ok(false)=>break,
                    Err(e)=>{eprintln!("DAO land maintenance failed: {e:?}");break;}
                }
            }
            if npc_enabled {
                for _ in 0..2 {
                    match worker.npc_step().await {
                        Ok(true)=>(),
                        Ok(false)=>break,
                        Err(e)=>{eprintln!("DAO NPC turn failed: {e:?}");break;}
                    }
                }
            }
        }
    });
    let app = Router::new()
        .route("/", get(index))
        .route("/world", get(world::page))
        .route("/farm", get(farm::page))
        .route("/storage", get(inventory::page))
        .route("/market", get(market::page))
        .route("/npc", get(npc::page))
        .route("/cultivation", get(cultivation::page))
        .route("/disasters", get(disaster::page))
        .route("/titles", get(titles::page))
        .route("/sects", get(sect::page))
        .route("/land", get(land::page))
        .route("/carrier", get(carrier::page))
        .route("/api/v1/carrier", get(carrier::view).post(carrier::claim))
        .route("/api/v1/land", get(land::view).post(land::command))
        .route("/api/v1/sects", get(sect::list))
        .route("/api/v1/sect-rank", get(sect::rank))
        .route("/api/v1/sect", get(sect::view).post(sect::command))
        .route("/api/v1/titles", get(titles::view).post(titles::equip))
        .route("/api/v1/leaderboard", get(titles::leaderboard))
        .route("/api/v1/disasters", get(disaster::weather))
        .route("/api/v1/ward", get(disaster::ward).post(disaster::install))
        .route("/api/v1/cultivation", get(cultivation::view))
        .route("/api/v1/cultivation/command", axum::routing::post(cultivation::command))
        .route("/api/v1/npcs", get(npc::list))
        .route("/api/v1/market", get(market::view))
        .route("/api/v1/market/overview", get(market::overview))
        .route("/api/v1/market/refresh", get(market::refresh))
        .route("/api/v1/market/trades", get(market::trades))
        .route("/api/v1/market/shipments", get(market::shipments))
        .route("/api/v1/market/command", axum::routing::post(market::command))
        .route("/api/v1/storage", get(inventory::view))
        .route("/api/v1/storage/ledger", get(inventory::ledger))
        .route("/api/v1/storage/command", axum::routing::post(inventory::command))
        .route("/api/v1/farm", get(farm::view))
        .route("/api/v1/farm/command", axum::routing::post(farm::command))
        .route("/api/v1/world/tiles", get(world::tiles))
        .route("/api/v1/estate", get(world::estate))
        .route("/healthz", get(|| async { "ok" }))
        .route("/readyz", get(ready))
        .route("/api/v1/rules", get(rules))
        .route("/api/v1/character", get(character).post(provision))
        .with_state(AppState { store, token });

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    eprintln!("DAO development only: http://127.0.0.1:{port}");
    axum::serve(listener, app).await.unwrap();
}

async fn index() -> Html<&'static str> {
    Html(include_str!("../../../assets/foundation.html"))
}

async fn ready(State(s): State<AppState>) -> StatusCode {
    if s.store.ready().await.is_ok() {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}

async fn rules() -> Json<Rules> {
    Json(Rules {
        server_unix_seconds: SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs(),
        regions: REGIONS,
        crops: CROPS,
        starter_balance_minor: STARTER_BALANCE_MINOR,
        starter_plots: STARTER_PLOTS,
        planned_npcs: NPC_TARGET,
    })
}

fn authorized(headers: &HeaderMap, token: &str) -> bool {
    let expected = format!("Bearer {token}");
    headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) == Some(expected.as_str())
}

fn storage_error(error: StorageError) -> Response {
    match error {
        StorageError::ReserveExhausted => (StatusCode::CONFLICT, "starter reserve exhausted").into_response(),
        StorageError::LandExhausted => (StatusCode::CONFLICT, "eligible land exhausted").into_response(),
        StorageError::CarrierUnavailable | StorageError::CarrierLimit => (StatusCode::CONFLICT, "carrier work unavailable or active limit reached").into_response(),
        StorageError::LeaseMissing => (StatusCode::NOT_FOUND, "lease not found").into_response(),
        StorageError::LeaseLimit | StorageError::LeaseExpired | StorageError::LeaseOccupied | StorageError::EmergencyUnavailable => (StatusCode::CONFLICT, "land lease unavailable or occupied").into_response(),
        StorageError::InvalidWindow => (StatusCode::BAD_REQUEST, "invalid map window").into_response(),
        StorageError::CharacterMissing | StorageError::PlotMissing => (StatusCode::NOT_FOUND, "not found").into_response(),
        StorageError::InvalidCommand => (StatusCode::BAD_REQUEST, "invalid command").into_response(),
        StorageError::RequestConflict => (StatusCode::CONFLICT, "request_id reused with different command").into_response(),
        StorageError::PlotOccupied => (StatusCode::CONFLICT, "plot occupied").into_response(),
        StorageError::PlantingMismatch => (StatusCode::CONFLICT, "planting no longer active").into_response(),
        StorageError::CropNotReady => (StatusCode::CONFLICT, "crop not ready").into_response(),
        StorageError::CropSpoiled => (StatusCode::CONFLICT, "crop spoiled").into_response(),
        StorageError::CropNotSpoiled => (StatusCode::CONFLICT, "crop not spoiled").into_response(),
        StorageError::NoSeed => (StatusCode::CONFLICT, "no usable seed").into_response(),
        StorageError::ProfessionLocked => (StatusCode::CONFLICT, "profession locked or secondary skill unavailable").into_response(),
        StorageError::CultivationLimit => (StatusCode::CONFLICT, "daily training limit reached").into_response(),
        StorageError::BreakthroughRequired => (StatusCode::CONFLICT, "breakthrough required or maximum stage").into_response(),
        StorageError::BreakthroughNotReady => (StatusCode::CONFLICT, "breakthrough not available").into_response(),
        StorageError::ProjectUnavailable => (StatusCode::CONFLICT, "no eligible collective work").into_response(),
        StorageError::SectMissing => (StatusCode::NOT_FOUND, "sect not found").into_response(),
        StorageError::SectPermission => (StatusCode::FORBIDDEN, "sect permission denied").into_response(),
        StorageError::SectMembership | StorageError::SectLimit | StorageError::SectNameTaken => (StatusCode::CONFLICT, "sect membership or limit conflict").into_response(),
        StorageError::TitleLocked => (StatusCode::CONFLICT, "title not earned").into_response(),
        StorageError::TitleSlotBusy => (StatusCode::CONFLICT, "title slot cooling down").into_response(),
        StorageError::TitleAlreadyEquipped => (StatusCode::CONFLICT, "title already equipped").into_response(),
        StorageError::WardActive => (StatusCode::CONFLICT, "ward already active").into_response(),
        StorageError::ExtractionBlocked => (StatusCode::CONFLICT, "extraction suspended by disaster").into_response(),
        StorageError::DepositExhausted => (StatusCode::CONFLICT, "regional deposit exhausted").into_response(),
        StorageError::LaborExhausted => (StatusCode::CONFLICT, "daily labor exhausted").into_response(),
        StorageError::InsufficientStock => (StatusCode::CONFLICT, "insufficient fresh stock").into_response(),
        StorageError::InsufficientMoney => (StatusCode::CONFLICT, "insufficient available money").into_response(),
        StorageError::OrderMissing => (StatusCode::NOT_FOUND, "order not found").into_response(),
        StorageError::OrderClosed => (StatusCode::CONFLICT, "order closed").into_response(),
        StorageError::OrderExpired => (StatusCode::CONFLICT, "order expired; cancel to release reserve").into_response(),
        StorageError::OrderLimit => (StatusCode::CONFLICT, "open order limit reached").into_response(),
        _ => (StatusCode::SERVICE_UNAVAILABLE, "storage unavailable").into_response(),
    }
}

async fn character(State(s): State<AppState>, headers: HeaderMap) -> Response {
    if !authorized(&headers, &s.token) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match s.store.character(&Subject::local_demo()).await {
        Ok(Some(c)) => Json(c).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => storage_error(e),
    }
}

async fn provision(State(s): State<AppState>, headers: HeaderMap) -> Response {
    if !authorized(&headers, &s.token) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    // Ignore any client identity or timestamps. This is a fixed local subject.
    match s.store.provision(&Subject::local_demo()).await {
        Ok(c) => Json(c).into_response(),
        Err(e) => storage_error(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bearer_is_required() {
        let mut headers = HeaderMap::new();
        assert!(!authorized(&headers, "secret"));
        headers.insert(header::AUTHORIZATION, "Bearer other".parse().unwrap());
        assert!(!authorized(&headers, "secret"));
        headers.insert(header::AUTHORIZATION, "Bearer secret".parse().unwrap());
        assert!(authorized(&headers, "secret"));
    }
}
