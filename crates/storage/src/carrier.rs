//! Optional expedition service. Claim, labor, escrow and new ETA are
//! atomic; settlement shares the actual shipment transaction.
//! Lock order: market advisory lock, actor rows, cargo, treasury.
use super::{farm::{actor,now,spend_labor},Storage,StorageError};
use dao_contracts::{carrier::{CarrierCommand,CarrierJob,CarrierOffer,CarrierReceipt,CarrierView},Subject};
use dao_engine::{carrier as rules,farm::{valid_request_id,day_number,DAILY_LABOR}};
use sqlx::{Postgres,Transaction};
type Tx<'a>=Transaction<'a,Postgres>;

async fn region(tx:&mut Tx<'_>,id:i64)->Result<String,StorageError>{
    sqlx::query_scalar("SELECT region FROM dao.characters WHERE id=$1 AND NOT is_npc")
        .bind(id).fetch_optional(&mut **tx).await?.ok_or(StorageError::CharacterMissing)
}
async fn active(tx:&mut Tx<'_>,id:i64)->Result<i64,StorageError>{
    Ok(sqlx::query_scalar("SELECT count(*) FROM dao.carrier_jobs j
       WHERE character_id=$1 AND NOT EXISTS(SELECT 1 FROM dao.carrier_settlements s WHERE s.trade_id=j.trade_id)")
       .bind(id).fetch_one(&mut **tx).await?)
}
impl Storage{
    pub async fn carrier_claim(&self,subject:&Subject,cmd:&CarrierCommand)->Result<CarrierReceipt,StorageError>{
        if !valid_request_id(&cmd.request_id)||cmd.trade_id<=0{return Err(StorageError::InvalidCommand);}
        let mut tx=self.pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(3419325)").execute(&mut *tx).await?;
        let me=actor(&mut tx,subject,true).await?;
        let home=region(&mut tx,me).await?;
        // Replay before eligibility: previous receipt is still valid after
        // delivery, expiration or another claim.
        if let Some((trade_id,claimed_at,original_arrival_at,arrival_at,wage_minor,labor))=
            sqlx::query_as::<_,(i64,i64,i64,i64,i64,i32)>(
            "SELECT trade_id,claimed_at,original_arrival_at,arrival_at,wage_minor,labor FROM dao.carrier_jobs
             WHERE character_id=$1 AND request_id=$2").bind(me).bind(&cmd.request_id).fetch_optional(&mut *tx).await?{
            if trade_id!=cmd.trade_id{return Err(StorageError::RequestConflict);}
            tx.commit().await?;
            return Ok(CarrierReceipt{request_id:cmd.request_id.clone(),trade_id,claimed_at,original_arrival_at,arrival_at,wage_minor,labor});
        }
        let trade_id=cmd.trade_id;
        let (buyer,batch,quantity,original_arrival_at,freight)=sqlx::query_as::<_,(i64,i64,i32,i64,i64)>(
          "SELECT s.buyer_id,s.batch_id,s.quantity,s.arrival_at,t.freight_minor
           FROM dao.shipments s JOIN dao.market_trades t ON t.id=s.trade_id
           WHERE s.trade_id=$1 AND s.from_region=$2 AND s.status='pending'
             AND s.buyer_id<>$3 AND t.seller_id<>$3 AND s.arrival_at=t.arrival_at
             AND NOT EXISTS(SELECT 1 FROM dao.carrier_jobs j WHERE j.trade_id=s.trade_id)")
          .bind(trade_id).bind(&home).bind(me).fetch_optional(&mut *tx).await?.ok_or(StorageError::CarrierUnavailable)?;
        if active(&mut tx,me).await?>=rules::MAX_ACTIVE{return Err(StorageError::CarrierLimit);}
        sqlx::query("SELECT id FROM dao.characters WHERE id=$1 FOR UPDATE")
            .bind(buyer).fetch_one(&mut *tx).await?;
        let claimed_at=now(&mut tx).await?;
        let q=rules::quote(quantity,freight,original_arrival_at,claimed_at).ok_or(StorageError::CarrierUnavailable)?;
        spend_labor(&mut tx,me,claimed_at,q.labor).await?;
        let n=sqlx::query("UPDATE dao.world SET market_treasury_minor=market_treasury_minor-$1,
          carrier_escrow_minor=carrier_escrow_minor+$1 WHERE id=1 AND market_treasury_minor>=$1")
            .bind(q.wage_minor).execute(&mut *tx).await?.rows_affected();
        if n!=1{return Err(StorageError::MarketInvariant);}
        sqlx::query("INSERT INTO dao.carrier_jobs(trade_id,character_id,request_id,claimed_at,original_arrival_at,arrival_at,wage_minor,labor)
          VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(trade_id).bind(me).bind(&cmd.request_id).bind(claimed_at).bind(original_arrival_at)
            .bind(q.arrival_at).bind(q.wage_minor).bind(q.labor).execute(&mut *tx).await?;
        let n=sqlx::query("UPDATE dao.shipments SET arrival_at=$2 WHERE trade_id=$1 AND status='pending' AND arrival_at=$3")
            .bind(trade_id).bind(q.arrival_at).bind(original_arrival_at).execute(&mut *tx).await?.rows_affected();
        if n!=1{return Err(StorageError::MarketInvariant);}
        let n=sqlx::query("UPDATE dao.inventory_batches SET available_at=$2
          WHERE id=$1 AND available_at=$3 AND character_id=$4 AND quantity=$5 AND reserved_units=0")
            .bind(batch).bind(q.arrival_at).bind(original_arrival_at).bind(buyer).bind(quantity)
            .execute(&mut *tx).await?.rows_affected();
        if n!=1{return Err(StorageError::MarketInvariant);}
        tx.commit().await?;
        Ok(CarrierReceipt{request_id:cmd.request_id.clone(),trade_id,claimed_at,original_arrival_at,
            arrival_at:q.arrival_at,wage_minor:q.wage_minor,labor:q.labor})
    }
    pub async fn carrier(&self,subject:&Subject)->Result<CarrierView,StorageError>{
        let mut tx=self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY").execute(&mut *tx).await?;
        let me=actor(&mut tx,subject,false).await?;
        let region=region(&mut tx,me).await?;
        let at=now(&mut tx).await?;
        let active=active(&mut tx,me).await?;
        let used:i32=sqlx::query_scalar("SELECT COALESCE((SELECT used FROM dao.farm_labor WHERE character_id=$1 AND day_number=$2),0)")
            .bind(me).bind(day_number(at)).fetch_one(&mut *tx).await?;
        let earned_minor=sqlx::query_scalar("SELECT COALESCE(sum(j.wage_minor),0)::bigint FROM dao.carrier_jobs j
            JOIN dao.carrier_settlements z ON z.trade_id=j.trade_id WHERE j.character_id=$1 AND z.paid")
            .bind(me).fetch_one(&mut *tx).await?;
        let rows=sqlx::query_as::<_,(i64,String,i32,String,String,i64,i64)>(
          "SELECT s.trade_id,t.item_code,s.quantity,s.from_region,s.to_region,s.arrival_at,t.freight_minor
           FROM dao.shipments s JOIN dao.market_trades t ON t.id=s.trade_id
           WHERE s.from_region=$2 AND s.status='pending' AND s.buyer_id<>$1 AND t.seller_id<>$1
             AND s.arrival_at=t.arrival_at AND s.arrival_at-$3>=14400
             AND NOT EXISTS(SELECT 1 FROM dao.carrier_jobs j WHERE j.trade_id=s.trade_id)
           ORDER BY s.arrival_at,s.trade_id LIMIT 50")
            .bind(me).bind(&region).bind(at).fetch_all(&mut *tx).await?;
        let offers=rows.into_iter().filter_map(|(trade_id,item_code,quantity,from_region,to_region,original_arrival_at,freight)|{
            let q=rules::quote(quantity,freight,original_arrival_at,at)?;
            Some(CarrierOffer{trade_id,item_code,quantity,from_region,to_region,original_arrival_at,
                arrival_at:q.arrival_at,wage_minor:q.wage_minor,labor:q.labor,claim_until:original_arrival_at-rules::MIN_REMAINING})
        }).collect();
        let rows=sqlx::query_as::<_,(i64,String,i32,String,i64,i64,i64,i64,i32,String,Option<i64>)>(
          "SELECT j.trade_id,t.item_code,s.quantity,s.to_region,j.claimed_at,j.original_arrival_at,j.arrival_at,j.wage_minor,j.labor,
           CASE WHEN z.trade_id IS NULL THEN 'pending' WHEN z.paid THEN 'paid' ELSE 'refunded' END,z.settled_at
           FROM dao.carrier_jobs j JOIN dao.shipments s ON s.trade_id=j.trade_id JOIN dao.market_trades t ON t.id=j.trade_id
           LEFT JOIN dao.carrier_settlements z ON z.trade_id=j.trade_id
           WHERE j.character_id=$1 ORDER BY (z.trade_id IS NULL) DESC,j.trade_id DESC LIMIT 50")
            .bind(me).fetch_all(&mut *tx).await?;
        let jobs=rows.into_iter().map(|(trade_id,item_code,quantity,to_region,claimed_at,original_arrival_at,arrival_at,wage_minor,labor,status,settled_at)|
            CarrierJob{trade_id,item_code,quantity,to_region,claimed_at,original_arrival_at,arrival_at,wage_minor,labor,status,settled_at}).collect();
        tx.commit().await?;
        Ok(CarrierView{server_unix_seconds:at,region,labor_remaining:DAILY_LABOR-used,
            active,active_limit:rules::MAX_ACTIVE,earned_minor,offers,jobs})
    }
}
/// Called within market_maintenance after the actual lot has been released
/// or journaled as spoiled. No assigned job means original behavior.
pub(super) async fn settle(tx:&mut Tx<'_>,trade:i64,delivered:bool,at:i64)->Result<(),StorageError>{
    let Some((id,wage,arrival))=sqlx::query_as::<_,(i64,i64,i64)>(
      "SELECT character_id,wage_minor,arrival_at FROM dao.carrier_jobs WHERE trade_id=$1")
        .bind(trade).fetch_optional(&mut **tx).await? else{return Ok(());};
    if at<arrival{return Err(StorageError::MarketInvariant);}
    sqlx::query("SELECT id FROM dao.characters WHERE id=$1 FOR UPDATE").bind(id).fetch_one(&mut **tx).await?;
    let n=sqlx::query("INSERT INTO dao.carrier_settlements(trade_id,paid,settled_at) VALUES($1,$2,$3)
      ON CONFLICT(trade_id) DO NOTHING").bind(trade).bind(delivered).bind(at).execute(&mut **tx).await?.rows_affected();
    if n!=1{return Err(StorageError::MarketInvariant);}
    let n=sqlx::query("UPDATE dao.world SET carrier_escrow_minor=carrier_escrow_minor-$1,
       market_treasury_minor=market_treasury_minor+$2 WHERE id=1 AND carrier_escrow_minor>=$1")
        .bind(wage).bind(if delivered{0}else{wage}).execute(&mut **tx).await?.rows_affected();
    if n!=1{return Err(StorageError::MarketInvariant);}
    if delivered{
        let n=sqlx::query("UPDATE dao.wallets SET balance_minor=balance_minor+$2 WHERE character_id=$1")
            .bind(id).bind(wage).execute(&mut **tx).await?.rows_affected();
        if n!=1{return Err(StorageError::MarketInvariant);}
    }
    Ok(())
}
