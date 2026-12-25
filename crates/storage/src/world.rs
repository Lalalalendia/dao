use super::{Storage, StorageError};
use dao_contracts::{EstateView, Subject, WorldTileView};
use dao_engine::world::valid_window;
use sqlx::{Postgres, Transaction};

impl Storage {
    /// Public map exposes occupancy only, never account IDs or player balances.
    pub async fn tiles(
        &self,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> Result<Vec<WorldTileView>, StorageError> {
        if !valid_window(x, y, width, height) {
            return Err(StorageError::InvalidWindow);
        }
        let rows = sqlx::query_as::<_, (i32, i32, String, String, bool)>(
            "SELECT x,y,region,land_kind,starter_owner_id IS NOT NULL OR EXISTS(
               SELECT 1 FROM dao.land_leases l WHERE l.x=t.x AND l.y=t.y AND l.released_at IS NULL)
             FROM dao.world_tiles t
             WHERE x >= $1 AND x < $2 AND y >= $3 AND y < $4
             ORDER BY y,x",
        )
        .bind(x)
        .bind(x + width)
        .bind(y)
        .bind(y + height)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(x, y, region, kind, occupied)| WorldTileView {
                x,
                y,
                region,
                kind,
                occupied,
            })
            .collect())
    }

    pub async fn estate(&self, subject: &Subject) -> Result<Option<EstateView>, StorageError> {
        let row = sqlx::query_as::<_, (i32, i32, String, i64)>(
            "SELECT t.x,t.y,t.region,
                (SELECT count(*) FROM dao.active_plots p WHERE p.character_id=c.id)
             FROM dao.world_tiles t JOIN dao.characters c ON c.id=t.starter_owner_id
             WHERE c.subject=$1",
        )
        .bind(subject.as_str())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(x, y, region, plots)| EstateView {
            x,
            y,
            region,
            plots,
        }))
    }
}

/// Called in the same transaction as the starter-reserve debit, wallet,
/// seed grant and plot creation. The reserve row serializes grants, and
/// row/unique constraints protect individual parcels.
pub(super) async fn claim_starter(
    tx: &mut Transaction<'_, Postgres>,
    id: i64,
) -> Result<(), StorageError> {
    let count = sqlx::query(
        "WITH candidate AS (
            SELECT t.x,t.y FROM dao.world_tiles t
            JOIN dao.characters c ON c.id=$1 AND c.region=t.region
            WHERE t.land_kind='starter' AND t.starter_owner_id IS NULL
            ORDER BY t.y,t.x LIMIT 1 FOR UPDATE OF t
         )
         UPDATE dao.world_tiles t SET starter_owner_id=$1
         FROM candidate c WHERE t.x=c.x AND t.y=c.y AND t.starter_owner_id IS NULL",
    )
    .bind(id)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if count != 1 {
        return Err(StorageError::LandExhausted);
    }
    Ok(())
}
