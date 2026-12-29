use dao_contracts::{CharacterView, Subject};
use dao_engine::{DEFAULT_REGION, STARTER_BALANCE_MINOR, STARTER_ITEMS, STARTER_PLOTS};
use sqlx::{postgres::PgPoolOptions, PgPool, Postgres, Transaction};

mod world;
mod farm;
mod inventory;
mod market;
mod npc;
mod cultivation;
mod disaster;
mod titles;
mod sect;
mod sect_projects;
mod land;
mod carrier;
mod background;
pub use background::BackgroundReport;

#[derive(Debug)]
pub enum StorageError {
    Database(sqlx::Error),
    Migration(sqlx::migrate::MigrateError),
    ReserveExhausted,
    LandExhausted,
    InvalidWindow,
    CharacterMissing,
    PlotMissing,
    InvalidCommand,
    RequestConflict,
    PlotOccupied,
    PlantingMismatch,
    CropNotReady,
    CropSpoiled,
    CropNotSpoiled,
    NoSeed,
    LaborExhausted,
    InsufficientStock,
    InventoryInvariant,
    InsufficientMoney,
    OrderMissing,
    OrderClosed,
    OrderExpired,
    OrderLimit,
    MarketInvariant,
    NpcInvariant,
    ProfessionLocked,
    CultivationLimit,
    BreakthroughRequired,
    BreakthroughNotReady,
    DepositExhausted,
    WardActive,
    ExtractionBlocked,
    TitleLocked,
    TitleSlotBusy,
    TitleAlreadyEquipped,
    SectMembership,
    SectPermission,
    SectLimit,
    SectNameTaken,
    SectMissing,
    ProjectUnavailable,
    LeaseLimit,
    LeaseMissing,
    LeaseExpired,
    LeaseOccupied,
    EmergencyUnavailable,
    CarrierUnavailable,
    CarrierLimit,
}

impl From<sqlx::Error> for StorageError {
    fn from(value: sqlx::Error) -> Self {
        Self::Database(value)
    }
}

impl From<sqlx::migrate::MigrateError> for StorageError {
    fn from(value: sqlx::migrate::MigrateError) -> Self {
        Self::Migration(value)
    }
}

#[derive(Clone)]
pub struct Storage {
    pool: PgPool,
}

impl Storage {
    pub async fn connect(url: &str) -> Result<Self, StorageError> {
        // PostgreSQL defaults to "$user", public. With role dao, creating
        // schema dao would change where SQLx resolves _sqlx_migrations
        // on the next connection. Pin the path BEFORE any migration.
        // Application tables remain explicitly schema-qualified.
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .after_connect(|conn, _| {
                Box::pin(async move {
                    sqlx::query("SET search_path TO public")
                        .execute(conn)
                        .await?;
                    Ok(())
                })
            })
            .connect(url)
            .await?;
        sqlx::migrate!("../../migrations").run(&pool).await?;
        Ok(Self { pool })
    }

    /// Disposable-fixture-only pool for controlled contention experiments.
    /// No production constructor, configured pool size or migration changes.
    #[cfg(feature = "perf-reference")]
    pub async fn perf_fixture_pool(&self, connections: u32) -> Result<Self, StorageError> {
        let fixture: bool = sqlx::query_scalar(
            "SELECT current_database()='dao_playtest_test' AND to_regnamespace('playtest_fixture') IS NOT NULL"
        ).fetch_one(&self.pool).await?;
        if !fixture || !(1..=8).contains(&connections) {
            return Err(StorageError::InvalidCommand);
        }
        let pool = PgPoolOptions::new()
            .max_connections(connections)
            .min_connections(connections)
            .after_connect(|conn, _| {
                Box::pin(async move {
                    sqlx::query("SET search_path TO public").execute(conn).await?;
                    Ok(())
                })
            })
            .connect_with(self.pool.connect_options().as_ref().clone())
            .await?;
        Ok(Self { pool })
    }

    #[cfg(feature = "perf-reference")]
    pub async fn perf_fixture_close(&self) {
        self.pool.close().await;
    }

    pub async fn ready(&self) -> Result<(), StorageError> {
        sqlx::query("SELECT id FROM dao.world WHERE id = 1")
            .fetch_one(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn character(&self, subject: &Subject) -> Result<Option<CharacterView>, StorageError> {
        Ok(sqlx::query_as::<_, (i64, String, i64, i64, i64)>(VIEW)
            .bind(subject.as_str())
            .fetch_optional(&self.pool)
            .await?
            .map(view))
    }

    /// The unique subject claim and all grants share one DB transaction.
    /// Concurrent requests for the same subject only fund one character.
    pub async fn provision(&self, subject: &Subject) -> Result<CharacterView, StorageError> {
        let mut tx = self.pool.begin().await?;
        let created: Option<i64> = sqlx::query_scalar(
            "INSERT INTO dao.characters(subject, region) VALUES ($1, $2)
             ON CONFLICT (subject) DO NOTHING RETURNING id",
        )
        .bind(subject.as_str())
        .bind(DEFAULT_REGION)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(id) = created {
            grant(&mut tx, id).await?;
        }
        let row = sqlx::query_as::<_, (i64, String, i64, i64, i64)>(VIEW)
            .bind(subject.as_str())
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(view(row))
    }
}

const VIEW: &str = "SELECT c.id, c.region, w.balance_minor,
    (SELECT count(*) FROM dao.active_plots p WHERE p.character_id = c.id),
    (SELECT COALESCE(sum(b.quantity-b.reserved_units), 0) FROM dao.inventory_batches b
        WHERE b.character_id = c.id AND b.available_at IS NULL AND right(b.item_code, 5) = '_seed'
          AND (b.expires_at IS NULL OR b.expires_at > to_timestamp(dao.game_second())))
    FROM dao.characters c JOIN dao.wallets w ON w.character_id = c.id
    WHERE c.subject = $1";

fn view(row: (i64, String, i64, i64, i64)) -> CharacterView {
    CharacterView {
        character_id: row.0,
        region: row.1,
        balance_minor: row.2,
        plots: row.3,
        fresh_seed_units: row.4,
    }
}

async fn grant(tx: &mut Transaction<'_, Postgres>, id: i64) -> Result<(), StorageError> {
    let n = sqlx::query(
        "UPDATE dao.world SET starter_reserve_minor = starter_reserve_minor - $1
         WHERE id = 1 AND starter_reserve_minor >= $1",
    )
    .bind(STARTER_BALANCE_MINOR)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if n != 1 {
        return Err(StorageError::ReserveExhausted);
    }
    world::claim_starter(tx, id).await?;
    sqlx::query("INSERT INTO dao.wallets(character_id, balance_minor) VALUES ($1, $2)")
        .bind(id)
        .bind(STARTER_BALANCE_MINOR)
        .execute(&mut **tx)
        .await?;
    sqlx::query("INSERT INTO dao.plots(character_id, slot) SELECT $1, generate_series(1, $2)")
        .bind(id)
        .bind(STARTER_PLOTS)
        .execute(&mut **tx)
        .await?;
    let at = farm::now(tx).await?;
    let reference = format!("character:{id}");
    for item in STARTER_ITEMS {
        let expires_at = if item.shelf_seconds == 0 {
            None
        } else {
            Some(at.checked_add(item.shelf_seconds).ok_or(StorageError::InventoryInvariant)?)
        };
        inventory::create_batch(tx, id, item.code, item.quantity, at, expires_at,
            "starter_grant", inventory::Journal { kind: "starter_grant", reference: &reference, at }).await?;
    }
    sqlx::query(
        "INSERT INTO dao.ledger(character_id, kind, amount_minor, source)
         VALUES ($1, 'starter_grant', $2, 'starter_reserve')",
    )
    .bind(id)
    .bind(STARTER_BALANCE_MINOR)
    .execute(&mut **tx)
    .await?;
    sqlx::query("INSERT INTO dao.events(character_id, kind) VALUES ($1, 'character_created')")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
