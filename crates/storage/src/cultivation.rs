use super::{farm::{actor,now,spend_labor},inventory::{self,Journal},Storage,StorageError};
use dao_contracts::{cultivation::{CultAction,CultCommand,CultReceipt,CultView},Subject};
use dao_engine::{cultivation as rules,farm::{day_number,valid_request_id,DAILY_LABOR},npc::Recipe};
use sqlx::{Postgres,Transaction};
type Tx<'a>=Transaction<'a,Postgres>;

/// Both NPC and player professions use this helper: the caller debits the
/// appropriate finite extraction reserve first, in the same transaction.
pub(super) async fn produce(tx:&mut Tx<'_>,id:i64,r:Recipe,runs:i32,labor:i32,at:i64,key:&str,npc:bool)
    ->Result<i32,StorageError>{
    spend_labor(tx,id,at,labor).await?;
    let input=if npc{"npc_input"}else{"profession_input"};
    let output=if npc{"npc_production"}else{"profession_output"};
    for &(code,n) in r.inputs{
        inventory::consume(tx,id,code,n*runs,Journal{kind:input,reference:key,at}).await?;
    }
    let expires=if r.shelf==0{None}else{Some(at+r.shelf)};
    let units=r.units*runs;
    inventory::create_batch(tx,id,r.output,units,at,expires,&format!("production:{id}:{key}"),
        Journal{kind:output,reference:key,at}).await?;
    Ok(units)
}

type Progress=(Option<String>,i32,i32);
async fn progress(tx:&mut Tx<'_>,id:i64)->Result<Progress,StorageError>{
    Ok(sqlx::query_as::<_,Progress>("SELECT profession,stage,xp FROM dao.cultivation WHERE character_id=$1")
        .bind(id).fetch_optional(&mut **tx).await?.unwrap_or((None,0,0)))
}
async fn human_region(tx:&mut Tx<'_>,id:i64)->Result<String,StorageError>{
    sqlx::query_scalar("SELECT region FROM dao.characters WHERE id=$1 AND NOT is_npc")
        .bind(id).fetch_optional(&mut **tx).await?.ok_or(StorageError::CharacterMissing)
}
fn action_key(a:&CultAction)->Result<String,StorageError>{
    match a{
        CultAction::Choose{profession} if rules::valid_profession(profession)=>Ok(format!("choose:{profession}")),
        CultAction::Train{accelerated}=>Ok(format!("train:{accelerated}")),
        CultAction::Breakthrough=>Ok("breakthrough".into()),
        CultAction::Produce{profession,runs} if dao_engine::npc::recipe(profession).is_some()&&(1..=3).contains(runs)
            =>Ok(format!("produce:{profession}:{runs}")),
        _=>Err(StorageError::InvalidCommand),
    }
}
async fn consume(tx:&mut Tx<'_>,id:i64,code:&str,n:i32,key:&str,at:i64)->Result<(),StorageError>{
    if n>0{
        inventory::consume(tx,id,code,n,Journal{kind:"cultivation_input",reference:key,at}).await?;
    }
    Ok(())
}
impl Storage{
    pub async fn cultivation(&self,subject:&Subject)->Result<CultView,StorageError>{
        let mut tx=self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY").execute(&mut *tx).await?;
        let id=actor(&mut tx,subject,false).await?;
        let region=human_region(&mut tx,id).await?;
        let at=now(&mut tx).await?;
        let (profession,stage,xp)=progress(&mut tx,id).await?;
        let training_used=sqlx::query_scalar("SELECT used FROM dao.cultivation_training WHERE character_id=$1 AND day_number=$2")
            .bind(id).bind(day_number(at)).fetch_optional(&mut *tx).await?.unwrap_or(0);
        let labor_used=sqlx::query_scalar("SELECT used FROM dao.farm_labor WHERE character_id=$1 AND day_number=$2")
            .bind(id).bind(day_number(at)).fetch_optional(&mut *tx).await?.unwrap_or(0);
        let ore_remaining=sqlx::query_scalar("SELECT remaining FROM dao.profession_deposits WHERE region=$1 AND item_code='ore'")
            .bind(&region).fetch_one(&mut *tx).await?;
        let wood_remaining=sqlx::query_scalar("SELECT remaining FROM dao.profession_deposits WHERE region=$1 AND item_code='wood'")
            .bind(&region).fetch_one(&mut *tx).await?;
        let artisan_tier=super::titles::active_tier(&mut tx,id,"artisan").await?;
        let cultivator_tier=super::titles::active_tier(&mut tx,id,"cultivator").await?;
        tx.commit().await?;
        Ok(CultView{region,profession,stage,xp,next_threshold:rules::next_threshold(stage),training_used,
            training_limit:rules::DAILY_TRAINING,labor_used,labor_limit:DAILY_LABOR,ore_remaining,wood_remaining,artisan_tier,cultivator_tier})
    }

    pub async fn cultivation_command(&self,subject:&Subject,cmd:&CultCommand)->Result<CultReceipt,StorageError>{
        if !valid_request_id(&cmd.request_id){return Err(StorageError::InvalidCommand);}
        let key=action_key(&cmd.action)?;
        let mut tx=self.pool.begin().await?;
        let id=actor(&mut tx,subject,true).await?;
        let region=human_region(&mut tx,id).await?;
        let old=sqlx::query_as::<_,(String,String,Option<String>,i32,i32,i32,Option<String>,i32,i64)>(
            "SELECT action_key,kind,profession,stage,xp,labor,output_item,output_units,occurred_at
             FROM dao.cultivation_commands WHERE character_id=$1 AND request_id=$2"
        ).bind(id).bind(&cmd.request_id).fetch_optional(&mut *tx).await?;
        if let Some((old_key,action,profession,stage,xp,labor,output_item,output_units,occurred_at))=old{
            if old_key!=key{return Err(StorageError::RequestConflict);}
            tx.commit().await?;
            return Ok(CultReceipt{request_id:cmd.request_id.clone(),action,profession,stage,xp,labor,output_item,output_units,occurred_at});
        }
        let at=now(&mut tx).await?;
        let (mut profession,mut stage,mut xp)=progress(&mut tx,id).await?;
        let mut output_item=None;
        let mut output_units=0;
        let (kind,labor)=match &cmd.action{
            CultAction::Choose{profession:p}=>{
                if profession.is_some(){return Err(StorageError::ProfessionLocked);}
                profession=Some(p.clone());("choose",0)
            }
            CultAction::Train{accelerated}=>{
                let base=rules::training_gain(stage,xp,*accelerated).ok_or(StorageError::BreakthroughRequired)?;
                let tier=super::titles::active_tier(&mut tx,id,"cultivator").await?;
                let gain=dao_engine::titles::accelerated_xp(base,tier,*accelerated,rules::next_threshold(stage).unwrap()-xp);
                let n=sqlx::query("INSERT INTO dao.cultivation_training AS t(character_id,day_number,used)
                  VALUES($1,$2,1) ON CONFLICT(character_id,day_number) DO UPDATE SET used=t.used+1 WHERE t.used<$3")
                    .bind(id).bind(day_number(at)).bind(rules::DAILY_TRAINING).execute(&mut *tx).await?.rows_affected();
                if n!=1{return Err(StorageError::CultivationLimit);}
                spend_labor(&mut tx,id,at,1).await?;
                consume(&mut tx,id,"rice",1,&cmd.request_id,at).await?;
                consume(&mut tx,id,"wheat",1,&cmd.request_id,at).await?;
                if *accelerated{consume(&mut tx,id,"pill",1,&cmd.request_id,at).await?;}
                xp+=gain;("train",1)
            }
            CultAction::Breakthrough=>{
                let next=rules::next_threshold(stage).ok_or(StorageError::BreakthroughNotReady)?;
                if xp!=next{return Err(StorageError::BreakthroughNotReady);}
                let (herb,pill)=rules::breakthrough_cost(stage).ok_or(StorageError::BreakthroughNotReady)?;
                spend_labor(&mut tx,id,at,2).await?;
                consume(&mut tx,id,"herb",herb,&cmd.request_id,at).await?;
                consume(&mut tx,id,"pill",pill,&cmd.request_id,at).await?;
                stage+=1;("breakthrough",2)
            }
            CultAction::Produce{profession:p,runs}=>{
                let (r,base_labor)=rules::production(profession.as_deref(),stage,p,*runs).ok_or(StorageError::ProfessionLocked)?;
                let tier=super::titles::active_tier(&mut tx,id,"artisan").await?;
                let labor=dao_engine::titles::artisan_labor(base_labor,*runs,tier,profession.as_deref()==Some(p.as_str()));
                if r.extraction{
                    let blocked:bool=sqlx::query_scalar("SELECT dao.disaster_extraction_blocked($1,$2)")
                        .bind(&region).bind(at).fetch_one(&mut *tx).await?;
                    if blocked{return Err(StorageError::ExtractionBlocked);}
                    let n=sqlx::query("UPDATE dao.profession_deposits SET remaining=remaining-$3
                       WHERE region=$1 AND item_code=$2 AND remaining >= $3")
                        .bind(&region).bind(r.output).bind(r.units*runs).execute(&mut *tx).await?.rows_affected();
                    if n!=1{return Err(StorageError::DepositExhausted);}
                }
                output_units=produce(&mut tx,id,r,*runs,labor,at,&cmd.request_id,false).await?;
                output_item=Some(r.output.to_string());("produce",labor)
            }
        };
        sqlx::query("INSERT INTO dao.cultivation(character_id,profession,stage,xp) VALUES($1,$2,$3,$4)
            ON CONFLICT(character_id) DO UPDATE SET profession=EXCLUDED.profession,stage=EXCLUDED.stage,xp=EXCLUDED.xp")
            .bind(id).bind(&profession).bind(stage).bind(xp).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO dao.cultivation_commands(character_id,request_id,action_key,kind,profession,stage,xp,labor,
             output_item,output_units,region,occurred_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)")
            .bind(id).bind(&cmd.request_id).bind(key).bind(kind).bind(&profession).bind(stage).bind(xp)
            .bind(labor).bind(&output_item).bind(output_units).bind(region).bind(at).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(CultReceipt{request_id:cmd.request_id.clone(),action:kind.into(),profession,stage,xp,labor,
            output_item,output_units,occurred_at:at})
    }
}
