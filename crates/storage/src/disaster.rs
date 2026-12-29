//! Immutable weather calendar; no per-plot background tick.
use super::{farm::{actor,now,spend_labor},inventory::{self,Journal},Storage,StorageError};
use dao_contracts::{disaster::{EventView,WeatherView,WardView,WardCommand,WardReceipt},Subject};
use dao_engine::{disaster as rules,farm::valid_request_id};
use sqlx::{Postgres,Transaction};
type Tx<'a>=Transaction<'a,Postgres>;

pub(super) async fn harvest(tx:&mut Tx<'_>,id:i64,planting:i64,base:i32,planted:i64,mature:i64,at:i64)
    ->Result<i32,StorageError>{
    // Query only intersecting events and ward coverage. Wards cannot overlap
    // because installation is serialized on the actor row.
    let exposures=sqlx::query_as::<_,(i32,i64,i64)>(
        "SELECT d.crop_bps,LEAST(d.ends_at,$3)-GREATEST(d.starts_at,$2),
           dao.ward_coverage($1,c.region,GREATEST(d.starts_at,$2),LEAST(d.ends_at,$3))
         FROM dao.disaster_events d JOIN dao.characters c ON c.id=$1
         WHERE (d.region IS NULL OR d.region=c.region) AND d.starts_at<$3 AND d.ends_at>$2"
    ).bind(id).bind(planted).bind(at).fetch_all(&mut **tx).await?;
    let bps=exposures.into_iter().map(|(effect,seconds,protected)|
        rules::weighted_exposure(effect,seconds,i128::from(protected),mature-planted)).sum::<i64>();
    let units=rules::adjusted_yield(base,bps);
    if bps!=0{
        sqlx::query("INSERT INTO dao.disaster_harvests(planting_id,character_id,base_yield,actual_yield,exposure_bps,harvested_at)
            VALUES($1,$2,$3,$4,$5,$6)")
            .bind(planting).bind(id).bind(base).bind(units).bind(bps).bind(at).execute(&mut **tx).await?;
    }
    Ok(units)
}

impl Storage{
    /// Opt-in, bounded scheduling. A persistent cursor prevents duplicate
    /// events. Skip missed calendar slots after downtime, never backdate a
    /// newly announced catastrophe. Existing events always remain effective.
    pub async fn disaster_schedule(&self)->Result<usize,StorageError>{
        Ok(self.disaster_schedule_with_lock(false).await?.unwrap_or(0))
    }

    #[cfg(feature="perf-reference")]
    pub async fn disaster_schedule_perf_wait(&self)->Result<usize,StorageError>{
        Ok(self.disaster_schedule_with_lock(true).await?.unwrap_or(0))
    }

    pub(super) async fn disaster_schedule_with_lock(&self,wait:bool)->Result<Option<usize>,StorageError>{
        let mut tx=self.pool.begin().await?;
        let locked=super::market::background_lock(&mut tx,wait).await?;
        if !locked{tx.rollback().await?;return Ok(None);}
        let at=now(&mut tx).await?;
        sqlx::query("INSERT INTO dao.disaster_calendar(id,next_cycle,next_warning) VALUES(1,0,$1)
          ON CONFLICT(id) DO NOTHING").bind(at).execute(&mut *tx).await?;
        let (mut cycle,mut warning)=sqlx::query_as::<_,(i64,i64)>(
            "SELECT next_cycle,next_warning FROM dao.disaster_calendar WHERE id=1 FOR UPDATE")
            .fetch_one(&mut *tx).await?;
        if warning<at{
            let skip=(at-warning+rules::WEEK-1)/rules::WEEK;
            cycle+=skip;warning+=skip*rules::WEEK;
        }
        let mut count=0;
        // Pre-create at most two weeks of calendar; publish only warnings due.
        for _ in 0..2{
            if warning>at+rules::WEEK{break;}
            for e in rules::schedule(cycle,warning){
                sqlx::query("INSERT INTO dao.disaster_events(cycle,part,region,kind,warning_at,starts_at,ends_at,
                  crop_bps,capacity_loss_bps,delay_seconds,extraction_blocked) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)")
                    .bind(cycle).bind(e.part).bind(e.region).bind(e.kind.code).bind(e.warning).bind(e.start).bind(e.end)
                    .bind(e.kind.crop_bps).bind(e.kind.capacity_loss).bind(e.kind.delay_seconds).bind(e.kind.extraction_blocked)
                    .execute(&mut *tx).await?;
                count+=1;
            }
            cycle+=1;warning+=rules::WEEK;
        }
        sqlx::query("UPDATE dao.disaster_calendar SET next_cycle=$1,next_warning=$2 WHERE id=1")
            .bind(cycle).bind(warning).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(Some(count))
    }

    pub async fn weather(&self)->Result<WeatherView,StorageError>{
        let mut tx=self.pool.begin().await?;
        let at=now(&mut tx).await?;
        let rows=sqlx::query_as::<_,(i64,Option<String>,String,i64,i64,i64,i32,i32,i64,bool)>(
            "SELECT id,region,kind,warning_at,starts_at,ends_at,crop_bps,capacity_loss_bps,delay_seconds,extraction_blocked
             FROM dao.disaster_events WHERE warning_at<=$1 AND ends_at>$1-604800
             ORDER BY starts_at DESC,id DESC LIMIT 100"
        ).bind(at).fetch_all(&mut *tx).await?;
        tx.commit().await?;
        Ok(WeatherView{server_unix_seconds:at,events:rows.into_iter().map(
          |(event_id,region,kind,warning_at,starts_at,ends_at,crop_bps,capacity_loss_bps,delay_seconds,extraction_blocked)|
          EventView{event_id,region,kind,warning_at,starts_at,ends_at,crop_bps,capacity_loss_bps,delay_seconds,
            extraction_blocked,status:(if at<starts_at{"warning"}else if at<ends_at{"active"}else{"ended"}).into()}).collect()})
    }
    pub async fn ward(&self,subject:&Subject)->Result<WardView,StorageError>{
        let mut tx=self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY").execute(&mut *tx).await?;
        let id=actor(&mut tx,subject,false).await?;
        let at=now(&mut tx).await?;
        let region:String=sqlx::query_scalar("SELECT region FROM dao.characters WHERE id=$1 AND NOT is_npc")
            .bind(id).fetch_optional(&mut *tx).await?.ok_or(StorageError::CharacterMissing)?;
        let current=sqlx::query_as::<_,(i64,i32)>("SELECT ends_at,mitigation_bps FROM dao.estate_wards WHERE character_id=$1 AND region=$2 AND ends_at>$3 ORDER BY ends_at DESC LIMIT 1")
            .bind(id).bind(&region).bind(at).fetch_optional(&mut *tx).await?;
        let tier=super::titles::active_tier(&mut tx,id,"survivor").await?;
        let next_mitigation_bps=dao_engine::titles::ward_strength(tier);
        tx.commit().await?;
        Ok(WardView{region,server_unix_seconds:at,protected_until:current.map(|x|x.0),
          current_mitigation_bps:current.map(|x|x.1),next_mitigation_bps})
    }
    pub async fn install_ward(&self,subject:&Subject,cmd:&WardCommand)->Result<WardReceipt,StorageError>{
        if !valid_request_id(&cmd.request_id){return Err(StorageError::InvalidCommand);}
        let mut tx=self.pool.begin().await?;
        let id=actor(&mut tx,subject,true).await?;
        let region:String=sqlx::query_scalar("SELECT region FROM dao.characters WHERE id=$1 AND NOT is_npc")
            .bind(id).fetch_optional(&mut *tx).await?.ok_or(StorageError::CharacterMissing)?;
        let at=now(&mut tx).await?;
        if let Some((starts_at,ends_at))=sqlx::query_as::<_,(i64,i64)>(
            "SELECT starts_at,ends_at FROM dao.estate_wards WHERE character_id=$1 AND request_id=$2")
            .bind(id).bind(&cmd.request_id).fetch_optional(&mut *tx).await?{
            tx.commit().await?;
            return Ok(WardReceipt{request_id:cmd.request_id.clone(),starts_at,ends_at});
        }
        let active:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dao.estate_wards WHERE character_id=$1 AND ends_at>$2)")
            .bind(id).bind(at).fetch_one(&mut *tx).await?;
        if active{return Err(StorageError::WardActive);}
        spend_labor(&mut tx,id,at,rules::WARD_LABOR).await?;
        for (code,units) in rules::WARD_INPUTS{
            inventory::consume(&mut tx,id,code,units,Journal{kind:"ward_input",reference:&cmd.request_id,at}).await?;
        }
        let ends_at=at+rules::WARD_SECONDS;
        let tier=super::titles::active_tier(&mut tx,id,"survivor").await?;
        let mitigation=dao_engine::titles::ward_strength(tier);
        sqlx::query("INSERT INTO dao.estate_wards(character_id,request_id,region,starts_at,ends_at,mitigation_bps) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(id).bind(&cmd.request_id).bind(region).bind(at).bind(ends_at).bind(mitigation).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(WardReceipt{request_id:cmd.request_id.clone(),starts_at:at,ends_at})
    }
}
