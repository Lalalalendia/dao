//! Prepaid, bounded individual leases. Historical plot identity is never reused.
//! Lock order: market -> land -> actor. Cleanup never modifies another
//! character's farm without its row lock.
use super::{farm::{actor,now,spend_labor},inventory::{self,Journal},Storage,StorageError};
use dao_contracts::{land::{LandAction,LandCommand,LandReceipt,LandView,LeaseView},Subject};
use dao_engine::{farm::valid_request_id,land as rules};
use sqlx::{Postgres,Transaction};
type Tx<'a>=Transaction<'a,Postgres>;

fn key(a:&LandAction)->Result<String,StorageError>{
    match a{
        LandAction::Rent{}=>Ok("rent".into()),
        LandAction::Emergency{}=>Ok("emergency".into()),
        LandAction::Renew{lease_id} if *lease_id>0=>Ok(format!("renew:{lease_id}")),
        LandAction::Return{lease_id} if *lease_id>0=>Ok(format!("return:{lease_id}")),
        _=>Err(StorageError::InvalidCommand),
    }
}
async fn human(tx:&mut Tx<'_>,id:i64)->Result<String,StorageError>{
    sqlx::query_scalar("SELECT region FROM dao.characters WHERE id=$1 AND NOT is_npc")
        .bind(id).fetch_optional(&mut **tx).await?.ok_or(StorageError::CharacterMissing)
}
async fn pay(tx:&mut Tx<'_>,id:i64)->Result<(),StorageError>{
    let n=sqlx::query("UPDATE dao.wallets SET balance_minor=balance_minor-$2 WHERE character_id=$1 AND balance_minor>=$2")
        .bind(id).bind(rules::RENT_MINOR).execute(&mut **tx).await?.rows_affected();
    if n!=1{return Err(StorageError::InsufficientMoney);}
    sqlx::query("UPDATE dao.world SET land_treasury_minor=land_treasury_minor+$1 WHERE id=1")
        .bind(rules::RENT_MINOR).execute(&mut **tx).await?;
    Ok(())
}
async fn expire(tx:&mut Tx<'_>,lease:i64,id:i64,end:i64)->Result<(),StorageError>{
    // Active crops can have matured but not yet been collected. No
    // harvested inventory ever existed; record forfeited nominal yield.
    sqlx::query("WITH lost AS (
      UPDATE dao.plantings p SET status='forfeited',closed_at=$3
      FROM dao.plots l WHERE l.id=p.plot_id AND l.lease_id=$1 AND l.character_id=$2
      AND p.status='active' RETURNING p.id,p.yield_units
      ) INSERT INTO dao.land_forfeitures(planting_id,lease_id,forfeited_at,nominal_yield)
      SELECT id,$1,$3,yield_units FROM lost")
        .bind(lease).bind(id).bind(end).execute(&mut **tx).await?;
    sqlx::query("UPDATE dao.land_leases SET released_at=ends_at,release_reason='expired' WHERE id=$1 AND released_at IS NULL")
        .bind(lease).execute(&mut **tx).await?;
    Ok(())
}
async fn own_expired(tx:&mut Tx<'_>,id:i64,at:i64)->Result<(),StorageError>{
    let due=sqlx::query_as::<_,(i64,i64)>("SELECT id,ends_at FROM dao.land_leases
      WHERE character_id=$1 AND released_at IS NULL AND ends_at<=$2 ORDER BY id")
        .bind(id).bind(at).fetch_all(&mut **tx).await?;
    for (lease,end) in due{expire(tx,lease,id,end).await?;}
    Ok(())
}
async fn emergency_event(tx:&mut Tx<'_>,id:i64,region:&str,at:i64)->Result<Option<i64>,StorageError>{
    Ok(sqlx::query_scalar("SELECT d.id FROM dao.disaster_events d
      WHERE (d.region=$2 OR d.region IS NULL) AND d.warning_at<=$3 AND d.starts_at<=$3 AND d.ends_at>$3
      AND d.crop_bps<=-1500 AND NOT EXISTS(SELECT 1 FROM dao.land_leases l WHERE l.character_id=$1 AND l.event_id=d.id)
      ORDER BY d.ends_at,d.id LIMIT 1").bind(id).bind(region).bind(at).fetch_optional(&mut **tx).await?)
}
async fn held(tx:&mut Tx<'_>,id:i64,kind:&str)->Result<bool,StorageError>{
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dao.land_leases WHERE character_id=$1 AND kind=$2 AND released_at IS NULL)")
        .bind(id).bind(kind).fetch_one(&mut **tx).await?)
}
async fn free(tx:&mut Tx<'_>,region:&str,kind:&str)->Result<i64,StorageError>{
    Ok(sqlx::query_scalar("SELECT count(*) FROM dao.world_tiles t WHERE region=$1 AND land_kind=$2
      AND NOT EXISTS(SELECT 1 FROM dao.land_leases l WHERE l.x=t.x AND l.y=t.y AND l.released_at IS NULL)")
        .bind(region).bind(kind).fetch_one(&mut **tx).await?)
}
async fn allocate(tx:&mut Tx<'_>,id:i64,region:&str,kind:&str,event:Option<i64>,at:i64)->Result<(i64,i64),StorageError>{
    if held(tx,id,kind).await?{return Err(StorageError::LeaseLimit);}
    let (x,y)=sqlx::query_as::<_,(i32,i32)>(
      "SELECT t.x,t.y FROM dao.world_tiles t WHERE region=$1 AND land_kind=$2
       AND NOT EXISTS(SELECT 1 FROM dao.land_leases l WHERE l.x=t.x AND l.y=t.y AND l.released_at IS NULL)
       ORDER BY t.y,t.x LIMIT 1 FOR UPDATE OF t")
        .bind(region).bind(kind).fetch_optional(&mut **tx).await?.ok_or(StorageError::LandExhausted)?;
    let (term,plots)=if kind=="expansion"{(rules::EXPANSION_TERM,rules::EXPANSION_PLOTS)}
        else{(rules::EMERGENCY_TERM,rules::EMERGENCY_PLOTS)};
    let end=at+term;
    let lease:i64=sqlx::query_scalar("INSERT INTO dao.land_leases(character_id,region,kind,x,y,event_id,starts_at,ends_at)
      VALUES($1,$2,$3,$4,$5,$6,$7,$8) RETURNING id")
        .bind(id).bind(region).bind(kind).bind(x).bind(y).bind(event).bind(at).bind(end).fetch_one(&mut **tx).await?;
    // Each lease gets new durable plot IDs; never reassign historic plots.
    sqlx::query("INSERT INTO dao.plots(character_id,slot,lease_id)
      SELECT $1,b.last_slot+g.n,$2 FROM
        (SELECT COALESCE(max(slot),0) AS last_slot FROM dao.plots WHERE character_id=$1) b
        CROSS JOIN generate_series(1,$3::integer) g(n)")
        .bind(id).bind(lease).bind(plots).execute(&mut **tx).await?;
    Ok((lease,end))
}
async fn owns(tx:&mut Tx<'_>,id:i64,lease:i64,at:i64)->Result<(String,i64),StorageError>{
    let (kind,end,released)=sqlx::query_as::<_,(String,i64,Option<i64>)>(
      "SELECT kind,ends_at,released_at FROM dao.land_leases WHERE id=$1 AND character_id=$2")
        .bind(lease).bind(id).fetch_optional(&mut **tx).await?.ok_or(StorageError::LeaseMissing)?;
    if released.is_some()||at>=end{return Err(StorageError::LeaseExpired);}
    Ok((kind,end))
}
async fn occupied(tx:&mut Tx<'_>,lease:i64)->Result<bool,StorageError>{
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dao.plantings p JOIN dao.plots l ON l.id=p.plot_id
        WHERE l.lease_id=$1 AND p.status='active')").bind(lease).fetch_one(&mut **tx).await?)
}
impl Storage{
    pub async fn land_command(&self,subject:&Subject,cmd:&LandCommand)->Result<LandReceipt,StorageError>{
        if !valid_request_id(&cmd.request_id){return Err(StorageError::InvalidCommand);}
        let action_key=key(&cmd.action)?;
        let mut tx=self.pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(3419325)").execute(&mut *tx).await?;
        sqlx::query("SELECT pg_advisory_xact_lock(3419327)").execute(&mut *tx).await?;
        let id=actor(&mut tx,subject,true).await?;
        let region=human(&mut tx,id).await?;
        let k=&cmd.request_id;
        if let Some((old,kind,lease_id,fee_minor,labor,ends_at,occurred_at))=
            sqlx::query_as::<_,(String,String,i64,i64,i32,i64,i64)>(
             "SELECT action_key,kind,lease_id,fee_minor,labor,ends_at,occurred_at FROM dao.land_commands
              WHERE character_id=$1 AND request_id=$2").bind(id).bind(k).fetch_optional(&mut *tx).await?{
            if old!=action_key{return Err(StorageError::RequestConflict);}
            tx.commit().await?;
            return Ok(LandReceipt{request_id:k.clone(),kind,lease_id,fee_minor,labor,ends_at,occurred_at});
        }
        let at=now(&mut tx).await?;
        own_expired(&mut tx,id,at).await?;
        let (kind,lease_id,ends_at,fee_minor,labor)=match &cmd.action{
            LandAction::Rent{}=>{
                let (lease,end)=allocate(&mut tx,id,&region,"expansion",None,at).await?;
                pay(&mut tx,id).await?;
                spend_labor(&mut tx,id,at,rules::SETUP_LABOR).await?;
                for (code,n) in rules::SETUP_INPUTS{
                    inventory::consume(&mut tx,id,code,n,Journal{kind:"land_input",reference:k,at}).await?;
                }
                ("rent",lease,end,rules::RENT_MINOR,rules::SETUP_LABOR)
            }
            LandAction::Emergency{}=>{
                let event=emergency_event(&mut tx,id,&region,at).await?.ok_or(StorageError::EmergencyUnavailable)?;
                let (lease,end)=allocate(&mut tx,id,&region,"emergency",Some(event),at).await?;
                spend_labor(&mut tx,id,at,rules::EMERGENCY_LABOR).await?;
                ("emergency",lease,end,0,rules::EMERGENCY_LABOR)
            }
            LandAction::Renew{lease_id}=>{
                let (kind,end)=owns(&mut tx,id,*lease_id,at).await?;
                if kind!="expansion"||!rules::renew_at(end,at){return Err(StorageError::LeaseLimit);}
                pay(&mut tx,id).await?;
                let end=end+rules::EXPANSION_TERM;
                sqlx::query("UPDATE dao.land_leases SET ends_at=$2 WHERE id=$1").bind(lease_id).bind(end).execute(&mut *tx).await?;
                ("renew",*lease_id,end,rules::RENT_MINOR,0)
            }
            LandAction::Return{lease_id}=>{
                let (_,end)=owns(&mut tx,id,*lease_id,at).await?;
                if occupied(&mut tx,*lease_id).await?{return Err(StorageError::LeaseOccupied);}
                sqlx::query("UPDATE dao.land_leases SET released_at=$2,release_reason='returned' WHERE id=$1")
                    .bind(lease_id).bind(at).execute(&mut *tx).await?;
                ("return",*lease_id,end,0,0)
            }
        };
        sqlx::query("INSERT INTO dao.land_commands(character_id,request_id,action_key,kind,lease_id,fee_minor,labor,ends_at,occurred_at)
          VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)").bind(id).bind(k).bind(action_key).bind(kind).bind(lease_id)
          .bind(fee_minor).bind(labor).bind(ends_at).bind(at).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(LandReceipt{request_id:k.clone(),kind:kind.into(),lease_id,fee_minor,labor,ends_at,occurred_at:at})
    }
    /// One due lease per transaction, at most four calls per worker tick.
    /// No lock is held across ticks; authoritative expiry works without it.
    pub async fn land_maintenance(&self)->Result<bool,StorageError>{
        let mut tx=self.pool.begin().await?;
        let locked:bool=sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(3419327)").fetch_one(&mut *tx).await?;
        if !locked{return Ok(false);}
        let at=now(&mut tx).await?;
        let row=sqlx::query_as::<_,(i64,i64,i64)>("SELECT id,character_id,ends_at FROM dao.land_leases
          WHERE released_at IS NULL AND ends_at<=$1 ORDER BY ends_at,id LIMIT 1")
            .bind(at).fetch_optional(&mut *tx).await?;
        let Some((lease,id,end))=row else{tx.commit().await?;return Ok(false);};
        // Skip a busy owner rather than blocking market or player activity.
        let locked:Option<i64>=sqlx::query_scalar("SELECT id FROM dao.characters WHERE id=$1 FOR UPDATE SKIP LOCKED")
            .bind(id).fetch_optional(&mut *tx).await?;
        if locked.is_none(){return Ok(false);}
        expire(&mut tx,lease,id,end).await?;
        tx.commit().await?;
        Ok(true)
    }
    pub async fn land(&self,subject:&Subject)->Result<LandView,StorageError>{
        let mut tx=self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY").execute(&mut *tx).await?;
        let id=actor(&mut tx,subject,false).await?;
        let region=human(&mut tx,id).await?;
        let at=now(&mut tx).await?;
        let (starter_plots,active_plots)=sqlx::query_as::<_,(i64,i64)>(
          "SELECT count(*) FILTER(WHERE p.lease_id IS NULL),
           count(*) FILTER(WHERE p.lease_id IS NULL OR (l.released_at IS NULL AND l.ends_at>$2))
           FROM dao.plots p LEFT JOIN dao.land_leases l ON l.id=p.lease_id WHERE p.character_id=$1")
            .bind(id).bind(at).fetch_one(&mut *tx).await?;
        let rows=sqlx::query_as::<_,(i64,String,i32,i32,i64,i64,Option<i64>,Option<String>,i64,i64,bool)>(
          "SELECT l.id,l.kind,l.x,l.y,l.starts_at,l.ends_at,l.released_at,l.release_reason,
            (SELECT count(*) FROM dao.plots p WHERE p.lease_id=l.id),
            (SELECT count(*) FROM dao.land_forfeitures z WHERE z.lease_id=l.id),
            EXISTS(SELECT 1 FROM dao.plantings a JOIN dao.plots p ON p.id=a.plot_id WHERE p.lease_id=l.id AND a.status='active')
           FROM dao.land_leases l WHERE character_id=$1 ORDER BY (released_at IS NULL) DESC,id DESC LIMIT 20")
            .bind(id).fetch_all(&mut *tx).await?;
        let leases=rows.into_iter().map(|(lease_id,kind,x,y,starts_at,ends_at,released_at,release_reason,plots,lost_plantings,busy)|{
            let active=released_at.is_none()&&rules::active(ends_at,at);
            LeaseView{lease_id,can_return:active&&!busy,can_renew:active&&kind=="expansion"&&rules::renew_at(ends_at,at),
              kind,x,y,starts_at,ends_at,released_at,release_reason,plots,active,lost_plantings}
        }).collect::<Vec<_>>();
        let free_expansion=free(&mut tx,&region,"expansion").await?;
        let free_emergency=free(&mut tx,&region,"emergency").await?;
        let can_rent=free_expansion>0&&!leases.iter().any(|l|l.kind=="expansion"&&l.active);
        let can_emergency=free_emergency>0&&!leases.iter().any(|l|l.kind=="emergency"&&l.active)
            &&emergency_event(&mut tx,id,&region,at).await?.is_some();
        tx.commit().await?;
        Ok(LandView{server_unix_seconds:at,region,starter_plots,active_plots,free_expansion,free_emergency,can_rent,can_emergency,leases})
    }
}
