//! A project is completed atomically, never a promise of future wages.
use super::{farm::spend_labor,sect::move_log,Storage,StorageError};
use dao_contracts::sect::{ProjectView,RepairTarget,SectRank};
use dao_engine::projects as rules;
use sqlx::{Postgres,Transaction};
type Tx<'a>=Transaction<'a,Postgres>;

async fn ward_possible(tx:&mut Tx<'_>,sect:i64,region:&str,at:i64)->Result<bool,StorageError>{
    Ok(sqlx::query_scalar(
      "SELECT (SELECT count(*) FROM dao.sect_members WHERE sect_id=$1)>=$4
       AND NOT EXISTS(SELECT 1 FROM dao.sect_projects WHERE sect_id=$1 AND kind='build_ward' AND ends_at>$3)
       AND EXISTS(SELECT 1 FROM dao.disaster_events WHERE (region IS NULL OR region=$2)
         AND warning_at<=$3 AND ends_at>$3 AND starts_at<$3+604800 AND crop_bps<0)"
    ).bind(sect).bind(region).bind(at).bind(rules::MIN_WARD_MEMBERS).fetch_one(&mut **tx).await?)
}
async fn repair_targets(tx:&mut Tx<'_>,region:&str,at:i64)->Result<Vec<RepairTarget>,StorageError>{
    let rows=sqlx::query_as::<_,(i64,String,i64)>(
      "SELECT d.id,d.kind,d.ends_at FROM dao.disaster_events d
       WHERE d.region=$1 AND d.starts_at<=$2 AND d.ends_at>$2
         AND (d.capacity_loss_bps>0 OR d.delay_seconds>0)
         AND NOT EXISTS(SELECT 1 FROM dao.sect_projects p WHERE p.event_id=d.id AND p.kind='repair_route')
       ORDER BY d.ends_at,d.id LIMIT 20"
    ).bind(region).bind(at).fetch_all(&mut **tx).await?;
    Ok(rows.into_iter().map(|(event_id,kind,ends_at)|RepairTarget{event_id,kind,ends_at}).collect())
}
pub(super) async fn view(tx:&mut Tx<'_>,sect:i64,region:&str,at:i64)->Result<ProjectView,StorageError>{
    let ward_until=sqlx::query_scalar("SELECT max(ends_at) FROM dao.sect_projects WHERE sect_id=$1 AND kind='build_ward' AND ends_at>$2")
        .bind(sect).bind(at).fetch_one(&mut **tx).await?;
    let ward_possible=ward_possible(tx,sect,region,at).await?;
    let repairable=repair_targets(tx,region,at).await?;
    let (completed,labor)=sqlx::query_as::<_,(i64,i64)>("SELECT count(*),COALESCE(sum(labor),0) FROM dao.sect_projects WHERE sect_id=$1")
        .bind(sect).fetch_one(&mut **tx).await?;
    Ok(ProjectView{ward_until,ward_possible,repairable,completed,score:rules::score(labor)})
}
async fn consume(tx:&mut Tx<'_>,id:i64,sect:i64,code:&str,n:i32,key:&str,at:i64)->Result<(),StorageError>{
    let rows=sqlx::query_as::<_,(i64,i32)>(
      "SELECT id,quantity FROM dao.sect_batches WHERE sect_id=$1 AND item_code=$2 AND quantity>0
       AND (expires_at IS NULL OR expires_at>to_timestamp($3::bigint))
       ORDER BY expires_at NULLS LAST,id LIMIT $4 FOR UPDATE"
    ).bind(sect).bind(code).bind(at).bind(i64::from(n)).fetch_all(&mut **tx).await?;
    if rows.iter().map(|(_,q)|*q).sum::<i32>()<n{return Err(StorageError::InsufficientStock);}
    let mut left=n;
    for (batch,q) in rows{
        if left==0{break;}
        let take=left.min(q);
        sqlx::query("UPDATE dao.sect_batches SET quantity=quantity-$2 WHERE id=$1")
            .bind(batch).bind(take).execute(&mut **tx).await?;
        move_log(tx,id,sect,batch,code,-take,"project_input",None,key,at).await?;
        left-=take;
    }
    Ok(())
}
/// Caller holds market, sect and acting character locks, in that order.
/// All debits, wage, effects and receipt commit together or roll back.
pub(super) async fn complete(tx:&mut Tx<'_>,id:i64,sect:i64,region:&str,kind:&str,event:Option<i64>,key:&str,at:i64)
    ->Result<(i64,i32),StorageError>{
    let (work,end)=match (kind,event){
        ("build_ward",None)=>{
            if !ward_possible(tx,sect,region,at).await?{return Err(StorageError::ProjectUnavailable);}
            (rules::WARD,at+rules::WARD_SECONDS)
        }
        ("repair_route",Some(event))=>{
            let end=sqlx::query_scalar::<_,i64>(
              "SELECT d.ends_at FROM dao.disaster_events d WHERE d.id=$1 AND d.region=$2
               AND d.starts_at<=$3 AND d.ends_at>$3 AND (d.capacity_loss_bps>0 OR d.delay_seconds>0)
               AND NOT EXISTS(SELECT 1 FROM dao.sect_projects p WHERE p.event_id=d.id AND p.kind='repair_route')"
            ).bind(event).bind(region).bind(at).fetch_optional(&mut **tx).await?.ok_or(StorageError::ProjectUnavailable)?;
            (rules::REPAIR,end)
        }
        _=>return Err(StorageError::InvalidCommand),
    };
    let wage=work.wage();
    let debited=sqlx::query("UPDATE dao.sects SET treasury_minor=treasury_minor-$2 WHERE id=$1 AND treasury_minor>=$2")
        .bind(sect).bind(wage).execute(&mut **tx).await?.rows_affected();
    if debited!=1{return Err(StorageError::InsufficientMoney);}
    spend_labor(tx,id,at,work.labor).await?;
    for (code,n) in work.inputs{consume(tx,id,sect,code,*n,key,at).await?;}
    let project:i64=sqlx::query_scalar("INSERT INTO dao.sect_projects(sect_id,character_id,request_id,kind,region,event_id,started_at,ends_at,labor,wage_minor)
      VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) RETURNING id")
        .bind(sect).bind(id).bind(key).bind(kind).bind(region).bind(event).bind(at).bind(end)
        .bind(work.labor).bind(wage).fetch_one(&mut **tx).await?;
    if kind=="build_ward"{
        sqlx::query("INSERT INTO dao.sect_ward_beneficiaries(project_id,character_id)
          SELECT $1,character_id FROM dao.sect_members WHERE sect_id=$2")
            .bind(project).bind(sect).execute(&mut **tx).await?;
    }
    let credited=sqlx::query("UPDATE dao.wallets SET balance_minor=balance_minor+$2 WHERE character_id=$1")
        .bind(id).bind(wage).execute(&mut **tx).await?.rows_affected();
    if credited!=1{return Err(StorageError::CharacterMissing);}
    sqlx::query("INSERT INTO dao.sect_cash_events(character_id,request_id,sect_id,wallet_delta,treasury_delta,occurred_at)
      VALUES($1,$2,$3,$4,$5,$6)").bind(id).bind(key).bind(sect).bind(wage).bind(-wage).bind(at).execute(&mut **tx).await?;
    Ok((wage,work.units()))
}
impl Storage{
    pub async fn sect_rank(&self)->Result<Vec<SectRank>,StorageError>{
        let rows=sqlx::query_as::<_,(i64,i64,String,String,i64,i64)>(
          "SELECT row_number() OVER(ORDER BY score DESC,sect_id),sect_id,name,region,completed,score
           FROM dao.sect_rank ORDER BY score DESC,sect_id LIMIT 100"
        ).fetch_all(&self.pool).await?;
        Ok(rows.into_iter().map(|(position,sect_id,name,region,completed,score)|
            SectRank{position,sect_id,name,region,completed,score}).collect())
    }
}
