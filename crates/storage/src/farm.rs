use super::{inventory::{self, Journal}, Storage, StorageError};
use dao_contracts::{
    farm::{FarmAction, FarmCommand, FarmReceipt, FarmView, PlantingView, PlotView, StockView},
    Subject,
};
use dao_engine::{
    farm::{crop, day_number, state_at, state_name, valid_request_id, ACTION_LABOR, DAILY_LABOR, DAY_SECONDS},
    CropState, Planting,
};
use sqlx::{Postgres, Transaction};
use std::collections::BTreeMap;

type Tx<'a> = Transaction<'a, Postgres>;

struct Active {
    id: i64,
    crop: String,
    planted_at: i64,
    mature_at: i64,
    expires_at: i64,
    yield_units: i32,
    shelf_seconds: i64,
}

impl Active {
    fn state(&self, now: i64) -> CropState {
        state_at(self.planted_at, self.mature_at, self.expires_at, now)
    }

    fn view(self, now: i64) -> PlantingView {
        let state = state_name(self.state(now)).into();
        PlantingView {
            planting_id: self.id, crop: self.crop, planted_at: self.planted_at,
            mature_at: self.mature_at, expires_at: self.expires_at,
            yield_units: self.yield_units, state,
        }
    }
}

pub(super) async fn now(tx: &mut Tx<'_>) -> Result<i64, StorageError> {
    Ok(sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp()))::bigint")
        .fetch_one(&mut **tx).await?)
}

pub(super) async fn actor(tx: &mut Tx<'_>, subject: &Subject, lock: bool) -> Result<i64, StorageError> {
    let query = if lock {
        "SELECT id FROM dao.characters WHERE subject=$1 FOR UPDATE"
    } else {
        "SELECT id FROM dao.characters WHERE subject=$1"
    };
    sqlx::query_scalar(query).bind(subject.as_str()).fetch_optional(&mut **tx).await?
        .ok_or(StorageError::CharacterMissing)
}

impl Storage {
    pub async fn farm(&self, subject: &Subject) -> Result<FarmView, StorageError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx).await?;
        let id = actor(&mut tx, subject, false).await?;
        let now = now(&mut tx).await?;
        let labor_used: i32 = sqlx::query_scalar(
            "SELECT used FROM dao.farm_labor WHERE character_id=$1 AND day_number=$2"
        ).bind(id).bind(day_number(now)).fetch_optional(&mut *tx).await?.unwrap_or(0);
        let rows = sqlx::query_as::<_, (i64,i64,String,i64,i64,i64,i32,i64)>(
            "SELECT p.plot_id,p.id,p.crop_code,p.planted_at,p.mature_at,p.expires_at,p.yield_units,p.shelf_seconds
             FROM dao.plantings p JOIN dao.plots l ON l.id=p.plot_id
             LEFT JOIN dao.land_leases z ON z.id=l.lease_id
             WHERE l.character_id=$1 AND p.status='active'
             AND (l.lease_id IS NULL OR (z.released_at IS NULL AND z.ends_at>$2))"
        ).bind(id).bind(now).fetch_all(&mut *tx).await?;
        let mut active = rows.into_iter().map(|(plot,id,crop,planted_at,mature_at,expires_at,yield_units,shelf_seconds)| {
            (plot, Active { id,crop,planted_at,mature_at,expires_at,yield_units,shelf_seconds }.view(now))
        }).collect::<BTreeMap<_,_>>();
        let plots = sqlx::query_as::<_, (i64,i32,Option<i64>)>(
            "SELECT p.id,p.slot,l.ends_at FROM dao.plots p LEFT JOIN dao.land_leases l ON l.id=p.lease_id
             WHERE p.character_id=$1 AND (p.lease_id IS NULL OR (l.released_at IS NULL AND l.ends_at>$2)) ORDER BY p.slot"
        ).bind(id).bind(now).fetch_all(&mut *tx).await?.into_iter().map(|(plot_id,slot,lease_ends_at)| {
            PlotView { plot_id, slot, lease_ends_at, planting: active.remove(&plot_id) }
        }).collect();
        let stock = sqlx::query_as::<_, (String,i64)>(
            "SELECT item_code,sum(quantity-reserved_units) FROM dao.inventory_batches
             WHERE character_id=$1 AND available_at IS NULL AND quantity>reserved_units AND (expires_at IS NULL OR expires_at>to_timestamp($2::bigint))
             GROUP BY item_code ORDER BY item_code"
        ).bind(id).bind(now).fetch_all(&mut *tx).await?.into_iter()
            .map(|(item_code,quantity)| StockView {item_code,quantity}).collect();
        tx.commit().await?;
        Ok(FarmView { server_unix_seconds:now, labor_used, labor_limit:DAILY_LABOR,
            next_labor_reset_at:(day_number(now)+1)*DAY_SECONDS, plots, stock })
    }

    /// All mutations for a character serialize on the same actor row. Replays
    /// return the original receipt even after the crop is harvested/replanted.
    pub async fn farm_command(&self, subject:&Subject, cmd:&FarmCommand)->Result<FarmReceipt,StorageError> {
        let mut tx=self.pool.begin().await?;

        let id=actor(&mut tx,subject,true).await?;
        let at=now(&mut tx).await?;
        let receipt=farm_command_locked(&mut tx,id,cmd,at).await?;
        tx.commit().await?;
        Ok(receipt)
    }

}

fn action_key(cmd: &FarmCommand) -> Result<String, StorageError> {
    if cmd.plot_id <= 0 || !valid_request_id(&cmd.request_id) { return Err(StorageError::InvalidCommand); }
    match &cmd.action {
        FarmAction::Plant { crop: code } if crop(code).is_some() => Ok(format!("plant:{code}")),
        FarmAction::Harvest { planting_id } if *planting_id > 0 => Ok(format!("harvest:{planting_id}")),
        FarmAction::Clear { planting_id } if *planting_id > 0 => Ok(format!("clear:{planting_id}")),
        _ => Err(StorageError::InvalidCommand),
    }
}

async fn previous(tx: &mut Tx<'_>, id: i64, request_id: &str) -> Result<Option<(String,FarmReceipt)>, StorageError> {
    let row = sqlx::query_as::<_, (String,i64,i64,String,String,String,i32,i64)>(
        "SELECT action_key,plot_id,planting_id,kind,crop_code,item_code,inventory_delta,occurred_at
         FROM dao.farm_commands WHERE character_id=$1 AND request_id=$2"
    ).bind(id).bind(request_id).fetch_optional(&mut **tx).await?;
    Ok(row.map(|(key,plot_id,planting_id,kind,crop,item_code,inventory_delta,occurred_at)| {
        (key,FarmReceipt {request_id:request_id.into(),plot_id,planting_id,kind,crop,item_code,inventory_delta,occurred_at})
    }))
}

async fn active_planting(tx: &mut Tx<'_>, plot: i64) -> Result<Option<Active>,StorageError> {
    let row = sqlx::query_as::<_, (i64,String,i64,i64,i64,i32,i64)>(
        "SELECT id,crop_code,planted_at,mature_at,expires_at,yield_units,shelf_seconds
         FROM dao.plantings WHERE plot_id=$1 AND status='active'"
    ).bind(plot).fetch_optional(&mut **tx).await?;
    Ok(row.map(|(id,crop,planted_at,mature_at,expires_at,yield_units,shelf_seconds)| {
        Active{id,crop,planted_at,mature_at,expires_at,yield_units,shelf_seconds}
    }))
}

fn matching(active: Option<Active>, planting_id: i64) -> Result<Active,StorageError> {
    active.filter(|p|p.id==planting_id).ok_or(StorageError::PlantingMismatch)
}

pub(super) async fn spend_labor(tx:&mut Tx<'_>, id:i64, now:i64, cost:i32)->Result<(),StorageError> {
    if !(1..=DAILY_LABOR).contains(&cost) { return Err(StorageError::InvalidCommand); }
    let n=sqlx::query(
        "INSERT INTO dao.farm_labor AS l(character_id,day_number,used) VALUES ($1,$2,$3)
         ON CONFLICT(character_id,day_number) DO UPDATE SET used=l.used+$3
         WHERE l.used <= $4-$3"
    ).bind(id).bind(day_number(now)).bind(cost).bind(DAILY_LABOR)
        .execute(&mut **tx).await?.rows_affected();
    if n==1 {Ok(())} else {Err(StorageError::LaborExhausted)}
}

async fn close(tx:&mut Tx<'_>, id:i64, status:&str, now:i64)->Result<(),StorageError> {
    let n=sqlx::query("UPDATE dao.plantings SET status=$2,closed_at=$3 WHERE id=$1 AND status='active'")
        .bind(id).bind(status).bind(now).execute(&mut **tx).await?.rows_affected();
    if n==1 {Ok(())} else {Err(StorageError::PlantingMismatch)}
}

/// Caller owns the character lock; market calls also own the market advisory lock.
pub(super) async fn farm_command_locked(tx:&mut Tx<'_>,id:i64,cmd:&FarmCommand,at:i64)->Result<FarmReceipt,StorageError>{
        let key = action_key(cmd)?;
        if let Some((old_key, receipt)) = previous(tx, id, &cmd.request_id).await? {
            if old_key != key || receipt.plot_id != cmd.plot_id {
                return Err(StorageError::RequestConflict);
            }
            return Ok(receipt);
        }
        let (lease_ends,released)=sqlx::query_as::<_,(Option<i64>,Option<i64>)>(
            "SELECT l.ends_at,l.released_at FROM dao.plots p LEFT JOIN dao.land_leases l ON l.id=p.lease_id
             WHERE p.id=$1 AND p.character_id=$2"
        ).bind(cmd.plot_id).bind(id).fetch_optional(&mut **tx).await?.ok_or(StorageError::PlotMissing)?;
        if released.is_some()||lease_ends.is_some_and(|end|at>=end){return Err(StorageError::LeaseExpired);}

        // Database clock sampled only after acquiring the character lock.
        let now = at;
        let active = active_planting(tx, cmd.plot_id).await?;
        let (planting_id, kind, crop_code, item_code, delta, batch) = match &cmd.action {
            FarmAction::Plant { crop: code } => {
                if active.is_some() { return Err(StorageError::PlotOccupied); }
                let spec = crop(code).ok_or(StorageError::InvalidCommand)?;
                let profession:Option<String>=sqlx::query_scalar("SELECT profession FROM dao.cultivation WHERE character_id=$1")
                    .bind(id).fetch_optional(&mut **tx).await?.flatten();
                let base_yield=dao_engine::cultivation::crop_yield(spec.base_yield,profession.as_deref());
                let tier=super::titles::active_tier(tx,id,"farmer").await?;
                let yield_units=dao_engine::titles::farmer_yield(base_yield,tier);
                let schedule = Planting::new(spec, now).ok_or(StorageError::InvalidCommand)?;
                if !dao_engine::land::can_plant(schedule.mature_at(),lease_ends){return Err(StorageError::LeaseExpired);}
                spend_labor(tx, id, now, ACTION_LABOR).await?;
                let used = inventory::consume(tx, id, spec.seed_code, 1,
                    Journal { kind: "plant_seed", reference: &cmd.request_id, at: now })
                    .await.map_err(|e| match e {
                        StorageError::InsufficientStock => StorageError::NoSeed,
                        other => other,
                    })?;
                let batch = used.first().ok_or(StorageError::InventoryInvariant)?.0;
                let planting_id: i64 = sqlx::query_scalar(
                    "INSERT INTO dao.plantings(plot_id,crop_code,planted_at,mature_at,expires_at,yield_units,shelf_seconds)
                     VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING id"
                ).bind(cmd.plot_id).bind(spec.code).bind(now)
                    .bind(schedule.mature_at()).bind(schedule.expires_at())
                    .bind(yield_units).bind(spec.shelf_seconds).fetch_one(&mut **tx).await?;
                (planting_id,"plant",spec.code.to_owned(),spec.seed_code.to_owned(),-1,Some(batch))
            }
            FarmAction::Harvest { planting_id } => {
                let p = matching(active, *planting_id)?;
                match p.state(now) {
                    CropState::Ready => (),
                    CropState::Spoiled => return Err(StorageError::CropSpoiled),
                    _ => return Err(StorageError::CropNotReady),
                }
                spend_labor(tx,id,now,ACTION_LABOR).await?;
                let expires_at = p.mature_at.checked_add(p.shelf_seconds).ok_or(StorageError::InvalidCommand)?;
                // Age begins at maturity, not at the delayed harvest.
                let origin = format!("harvest:{}", p.id);
                let actual=super::disaster::harvest(tx,id,p.id,p.yield_units,p.planted_at,p.mature_at,now).await?;
                let batch = inventory::create_batch(tx, id, &p.crop, actual,
                    p.mature_at, Some(expires_at), &origin,
                    Journal { kind: "harvest", reference: &cmd.request_id, at: now }).await?;
                close(tx,p.id,"harvested",now).await?;
                (p.id,"harvest",p.crop.clone(),p.crop,actual,Some(batch))
            }
            FarmAction::Clear { planting_id } => {
                let p = matching(active, *planting_id)?;
                if p.state(now) != CropState::Spoiled { return Err(StorageError::CropNotSpoiled); }
                close(tx,p.id,"spoiled",now).await?;
                (p.id,"clear",p.crop.clone(),p.crop,0,None)
            }
        };
        let receipt = FarmReceipt {
            request_id:cmd.request_id.clone(), plot_id:cmd.plot_id, planting_id,
            kind:kind.into(), crop:crop_code, item_code, inventory_delta:delta, occurred_at:now,
        };
        sqlx::query(
            "INSERT INTO dao.farm_commands(character_id,request_id,plot_id,action_key,planting_id,kind,
             crop_code,item_code,inventory_delta,batch_id,occurred_at)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)"
        ).bind(id).bind(&receipt.request_id).bind(receipt.plot_id).bind(key).bind(planting_id)
            .bind(kind).bind(&receipt.crop).bind(&receipt.item_code).bind(delta).bind(batch).bind(now)
            .execute(&mut **tx).await?;
        Ok(receipt)
}
