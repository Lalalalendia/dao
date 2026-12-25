//! Local community resources. Global sect lock precedes the actor lock.
//! No player or leader can withdraw cash. Shared lots preserve exact age.
use super::{farm::{actor,now},inventory::{self,Journal},Storage,StorageError};
use dao_contracts::{sect::{SectAction,SectCommand,SectReceipt,SectView,SectSummary,SectHome,SectMember,SectBatch},Subject};
use dao_engine::{sect as rules,farm::{day_number,valid_request_id}};
use sqlx::{Postgres,Transaction};
type Tx<'a>=Transaction<'a,Postgres>;

fn key(a:&SectAction)->Result<String,StorageError>{
    Ok(match a{
        SectAction::Create{name} if rules::valid_name(name)=>format!("create:{name}"),
        SectAction::Join{sect_id} if *sect_id>0=>format!("join:{sect_id}"),
        SectAction::Leave{}=>"leave".into(),
        SectAction::TransferLeader{character_id} if *character_id>0=>format!("leader:{character_id}"),
        SectAction::DonateMoney{amount_minor} if (1..=rules::DONATION_DAY_CAP).contains(amount_minor)=>format!("money:{amount_minor}"),
        SectAction::DonateGoods{batch_id,quantity} if *batch_id>0&&(1..=200).contains(quantity)=>format!("goods:{batch_id}:{quantity}"),
        SectAction::ClaimRation{batch_id,quantity} if *batch_id>0&&(1..=rules::RATION_DAY_CAP).contains(quantity)=>format!("ration:{batch_id}:{quantity}"),
        SectAction::DiscardExpired{}=>"discard".into(),
        SectAction::BuildWard{}=>"build_ward".into(),
        SectAction::RepairRoute{event_id} if *event_id>0=>format!("repair_route:{event_id}"),
        _=>return Err(StorageError::InvalidCommand),
    })
}
async fn human(tx:&mut Tx<'_>,id:i64)->Result<String,StorageError>{
    sqlx::query_scalar("SELECT region FROM dao.characters WHERE id=$1 AND NOT is_npc")
        .bind(id).fetch_optional(&mut **tx).await?.ok_or(StorageError::CharacterMissing)
}
async fn membership(tx:&mut Tx<'_>,id:i64)->Result<Option<i64>,StorageError>{
    Ok(sqlx::query_scalar("SELECT sect_id FROM dao.sect_members WHERE character_id=$1").bind(id).fetch_optional(&mut **tx).await?)
}
async fn cooldown(tx:&mut Tx<'_>,id:i64)->Result<i64,StorageError>{
    Ok(sqlx::query_scalar("SELECT rejoin_at FROM dao.sect_cooldowns WHERE character_id=$1").bind(id).fetch_optional(&mut **tx).await?.unwrap_or(0))
}
async fn daily(tx:&mut Tx<'_>,id:i64,at:i64)->Result<(i64,i32),StorageError>{
    Ok(sqlx::query_as("SELECT donated_minor,ration_units FROM dao.sect_daily WHERE character_id=$1 AND day_number=$2")
        .bind(id).bind(day_number(at)).fetch_optional(&mut **tx).await?.unwrap_or((0,0)))
}
async fn use_daily(tx:&mut Tx<'_>,id:i64,at:i64,cash:i64,units:i32)->Result<(),StorageError>{
    let n=sqlx::query("INSERT INTO dao.sect_daily AS d(character_id,day_number,donated_minor,ration_units)
      VALUES($1,$2,$3,$4) ON CONFLICT(character_id,day_number) DO UPDATE SET
      donated_minor=d.donated_minor+EXCLUDED.donated_minor,ration_units=d.ration_units+EXCLUDED.ration_units
      WHERE d.donated_minor+EXCLUDED.donated_minor<=$5 AND d.ration_units+EXCLUDED.ration_units<=$6")
        .bind(id).bind(day_number(at)).bind(cash).bind(units).bind(rules::DONATION_DAY_CAP).bind(rules::RATION_DAY_CAP)
        .execute(&mut **tx).await?.rows_affected();
    if n==1{Ok(())}else{Err(StorageError::SectLimit)}
}
async fn pay(tx:&mut Tx<'_>,id:i64,sect:i64,n:i64,cmd:&str,at:i64)->Result<(),StorageError>{
    let debit=sqlx::query("UPDATE dao.wallets SET balance_minor=balance_minor-$2 WHERE character_id=$1 AND balance_minor>=$2")
        .bind(id).bind(n).execute(&mut **tx).await?.rows_affected();
    if debit!=1{return Err(StorageError::InsufficientMoney);}
    let credit=sqlx::query("UPDATE dao.sects SET treasury_minor=treasury_minor+$2 WHERE id=$1 AND treasury_minor+$2<=$3")
        .bind(sect).bind(n).bind(rules::TREASURY_CAP).execute(&mut **tx).await?.rows_affected();
    if credit!=1{return Err(StorageError::SectLimit);}
    sqlx::query("INSERT INTO dao.sect_cash_events(character_id,request_id,sect_id,wallet_delta,treasury_delta,occurred_at)
      VALUES($1,$2,$3,$4,$5,$6)").bind(id).bind(cmd).bind(sect).bind(-n).bind(n).bind(at).execute(&mut **tx).await?;
    Ok(())
}
pub(super) async fn move_log(tx:&mut Tx<'_>,id:i64,sect:i64,batch:i64,item:&str,n:i32,kind:&str,personal:Option<i64>,cmd:&str,at:i64)
    ->Result<(),StorageError>{
    sqlx::query("INSERT INTO dao.sect_movements(character_id,request_id,sect_id,batch_id,item_code,delta,kind,personal_batch_id,occurred_at)
      VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)").bind(id).bind(cmd).bind(sect).bind(batch).bind(item).bind(n).bind(kind)
        .bind(personal).bind(at).execute(&mut **tx).await?;
    Ok(())
}
async fn donate(tx:&mut Tx<'_>,id:i64,sect:i64,batch:i64,n:i32,cmd:&str,at:i64)->Result<i64,StorageError>{
    let (code,before,reserved)=sqlx::query_as::<_,(String,i32,i32)>(
        "SELECT item_code,quantity,reserved_units FROM dao.inventory_batches WHERE id=$1 AND character_id=$2
         AND available_at IS NULL AND (expires_at IS NULL OR expires_at>to_timestamp($3::bigint)) FOR UPDATE")
        .bind(batch).bind(id).bind(at).fetch_optional(&mut **tx).await?.ok_or(StorageError::InsufficientStock)?;
    if before-reserved<n||!dao_engine::market::valid_item(&code){return Err(StorageError::InsufficientStock);}
    let (used,lots)=sqlx::query_as::<_,(i64,i64)>("SELECT COALESCE(sum(quantity),0),count(*) FROM dao.sect_batches WHERE sect_id=$1 AND quantity>0")
        .bind(sect).fetch_one(&mut **tx).await?;
    if used+i64::from(n)>rules::WAREHOUSE_CAP||lots>=rules::LOT_CAP{return Err(StorageError::SectLimit);}
    let dest:i64=sqlx::query_scalar("INSERT INTO dao.sect_batches(sect_id,source_batch_id,item_code,quantity,created_at,expires_at,origin)
        SELECT $2,id,item_code,$3,created_at,expires_at,origin FROM dao.inventory_batches WHERE id=$1 RETURNING id")
        .bind(batch).bind(sect).bind(n).fetch_one(&mut **tx).await?;
    inventory::remove(tx,id,batch,&code,before,n,Journal{kind:"sect_out",reference:cmd,at}).await?;
    move_log(tx,id,sect,dest,&code,n,"donation",Some(batch),cmd,at).await?;
    Ok(dest)
}
async fn ration(tx:&mut Tx<'_>,id:i64,sect:i64,batch:i64,n:i32,cmd:&str,at:i64)->Result<i64,StorageError>{
    let (code,before)=sqlx::query_as::<_,(String,i32)>(
        "SELECT item_code,quantity FROM dao.sect_batches WHERE id=$1 AND sect_id=$2
         AND quantity>0 AND (expires_at IS NULL OR expires_at>to_timestamp($3::bigint)) FOR UPDATE")
        .bind(batch).bind(sect).bind(at).fetch_optional(&mut **tx).await?.ok_or(StorageError::InsufficientStock)?;
    if !rules::ration_item(&code)||before<n{return Err(StorageError::InsufficientStock);}
    use_daily(tx,id,at,0,n).await?;
    let dest:i64=sqlx::query_scalar("INSERT INTO dao.inventory_batches(character_id,item_code,quantity,created_at,expires_at,origin,source_batch_id)
        SELECT $2,item_code,$3,created_at,expires_at,origin,source_batch_id FROM dao.sect_batches WHERE id=$1 RETURNING id")
        .bind(batch).bind(id).bind(n).fetch_one(&mut **tx).await?;
    sqlx::query("UPDATE dao.sect_batches SET quantity=quantity-$2 WHERE id=$1").bind(batch).bind(n).execute(&mut **tx).await?;
    inventory::record(tx,id,dest,&code,n,Journal{kind:"sect_in",reference:cmd,at}).await?;
    move_log(tx,id,sect,batch,&code,-n,"ration",Some(dest),cmd,at).await?;
    Ok(dest)
}
async fn discard(tx:&mut Tx<'_>,id:i64,sect:i64,cmd:&str,at:i64)->Result<i32,StorageError>{
    let rows=sqlx::query_as::<_,(i64,String,i32)>("SELECT id,item_code,quantity FROM dao.sect_batches
       WHERE sect_id=$1 AND quantity>0 AND expires_at<=to_timestamp($2::bigint) ORDER BY expires_at,id LIMIT $3 FOR UPDATE")
        .bind(sect).bind(at).bind(rules::DISCARD_LIMIT).fetch_all(&mut **tx).await?;
    let mut total=0;
    for (batch,code,n) in rows{
        sqlx::query("UPDATE dao.sect_batches SET quantity=0 WHERE id=$1").bind(batch).execute(&mut **tx).await?;
        move_log(tx,id,sect,batch,&code,-n,"spoilage",None,cmd,at).await?;
        total+=n;
    }
    Ok(total)
}
async fn join(tx:&mut Tx<'_>,id:i64,sect:i64,region:&str,at:i64)->Result<(),StorageError>{
    let (home,leader)=sqlx::query_as::<_,(String,Option<i64>)>("SELECT region,leader_id FROM dao.sects WHERE id=$1")
        .bind(sect).fetch_optional(&mut **tx).await?.ok_or(StorageError::SectMissing)?;
    if home!=region{return Err(StorageError::SectPermission);}
    let count:i64=sqlx::query_scalar("SELECT count(*) FROM dao.sect_members WHERE sect_id=$1").bind(sect).fetch_one(&mut **tx).await?;
    if count>=rules::MAX_MEMBERS{return Err(StorageError::SectLimit);}
    sqlx::query("INSERT INTO dao.sect_members(character_id,sect_id,joined_at) VALUES($1,$2,$3)")
        .bind(id).bind(sect).bind(at).execute(&mut **tx).await?;
    if leader.is_none(){
        if count!=0{return Err(StorageError::SectPermission);}
        sqlx::query("UPDATE dao.sects SET leader_id=$2 WHERE id=$1").bind(sect).bind(id).execute(&mut **tx).await?;
    }
    Ok(())
}

impl Storage{
    pub async fn sect_command(&self,subject:&Subject,cmd:&SectCommand)->Result<SectReceipt,StorageError>{
        if !valid_request_id(&cmd.request_id){return Err(StorageError::InvalidCommand);}
        let action_key=key(&cmd.action)?;
        let mut tx=self.pool.begin().await?;
        // A project may change route quotes. Always acquire the market
        // lock before the sect lock, never while holding an actor lock.
        if matches!(&cmd.action,SectAction::BuildWard{}|SectAction::RepairRoute{..}){
            sqlx::query("SELECT pg_advisory_xact_lock(3419325)").execute(&mut *tx).await?;
        }
        sqlx::query("SELECT pg_advisory_xact_lock(3419326)").execute(&mut *tx).await?;
        let id=actor(&mut tx,subject,true).await?;
        let region=human(&mut tx,id).await?;
        let at=now(&mut tx).await?;
        let k=&cmd.request_id;
        if let Some((old,kind,sect_id,money_minor,units,shared_batch_id,personal_batch_id,occurred_at))=
            sqlx::query_as::<_,(String,String,i64,i64,i32,Option<i64>,Option<i64>,i64)>(
             "SELECT action_key,kind,sect_id,money_minor,units,shared_batch_id,personal_batch_id,occurred_at FROM dao.sect_commands
              WHERE character_id=$1 AND request_id=$2").bind(id).bind(k).fetch_optional(&mut *tx).await?{
            if old!=action_key{return Err(StorageError::RequestConflict);}
            tx.commit().await?;
            return Ok(SectReceipt{request_id:k.clone(),kind,sect_id,money_minor,units,shared_batch_id,personal_batch_id,occurred_at});
        }
        let current=membership(&mut tx,id).await?;
        let mut money=0;let mut units=0;let mut shared=None;let mut personal=None;
        let (kind,sect)=match &cmd.action{
            SectAction::Create{name}=>{
                if current.is_some(){return Err(StorageError::SectMembership);}
                if cooldown(&mut tx,id).await?>at{return Err(StorageError::SectLimit);}
                let exists:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dao.sects WHERE lower(name)=lower($1))")
                    .bind(name).fetch_one(&mut *tx).await?;
                if exists{return Err(StorageError::SectNameTaken);}
                let s:i64=sqlx::query_scalar("INSERT INTO dao.sects(name,region,leader_id,created_at) VALUES($1,$2,NULL,$3) RETURNING id")
                    .bind(name).bind(&region).bind(at).fetch_one(&mut *tx).await?;
                join(&mut tx,id,s,&region,at).await?;
                money=rules::FOUNDING_MINOR;pay(&mut tx,id,s,money,k,at).await?;
                ("create",s)
            }
            SectAction::Join{sect_id}=>{
                if current.is_some(){return Err(StorageError::SectMembership);}
                if cooldown(&mut tx,id).await?>at{return Err(StorageError::SectLimit);}
                join(&mut tx,id,*sect_id,&region,at).await?;("join",*sect_id)
            }
            a=>{
                let s=current.ok_or(StorageError::SectMembership)?;
                let (home,leader)=sqlx::query_as::<_,(String,Option<i64>)>("SELECT region,leader_id FROM dao.sects WHERE id=$1")
                    .bind(s).fetch_one(&mut *tx).await?;
                if home!=region{return Err(StorageError::SectPermission);}
                let kind=match a{
                    SectAction::Leave{}=>{
                        if leader==Some(id){
                            let count:i64=sqlx::query_scalar("SELECT count(*) FROM dao.sect_members WHERE sect_id=$1")
                                .bind(s).fetch_one(&mut *tx).await?;
                            if count>1{return Err(StorageError::SectPermission);}
                            sqlx::query("UPDATE dao.sects SET leader_id=NULL WHERE id=$1").bind(s).execute(&mut *tx).await?;
                        }
                        sqlx::query("DELETE FROM dao.sect_members WHERE character_id=$1").bind(id).execute(&mut *tx).await?;
                        sqlx::query("INSERT INTO dao.sect_cooldowns(character_id,rejoin_at) VALUES($1,$2)
                            ON CONFLICT(character_id) DO UPDATE SET rejoin_at=EXCLUDED.rejoin_at")
                            .bind(id).bind(at+rules::REJOIN_SECONDS).execute(&mut *tx).await?;
                        "leave"
                    }
                    SectAction::TransferLeader{character_id}=>{
                        if leader!=Some(id)||*character_id==id||membership(&mut tx,*character_id).await?!=Some(s){
                            return Err(StorageError::SectPermission);
                        }
                        sqlx::query("UPDATE dao.sects SET leader_id=$2 WHERE id=$1").bind(s).bind(character_id).execute(&mut *tx).await?;
                        "transfer_leader"
                    }
                    SectAction::DonateMoney{amount_minor}=>{
                        money=*amount_minor;
                        use_daily(&mut tx,id,at,money,0).await?;pay(&mut tx,id,s,money,k,at).await?;"donate_money"
                    }
                    SectAction::DonateGoods{batch_id,quantity}=>{
                        units=*quantity;personal=Some(*batch_id);
                        shared=Some(donate(&mut tx,id,s,*batch_id,units,k,at).await?);"donate_goods"
                    }
                    SectAction::ClaimRation{batch_id,quantity}=>{
                        units=*quantity;shared=Some(*batch_id);
                        personal=Some(ration(&mut tx,id,s,*batch_id,units,k,at).await?);"claim_ration"
                    }
                    SectAction::DiscardExpired{}=>{units=discard(&mut tx,id,s,k,at).await?;"discard_expired"}
                    SectAction::BuildWard{}|SectAction::RepairRoute{..}=>{
                        let (name,event)=match a{
                            SectAction::BuildWard{}=>("build_ward",None),
                            SectAction::RepairRoute{event_id}=>("repair_route",Some(*event_id)),
                            _=>unreachable!(),
                        };
                        let (wage,consumed)=super::sect_projects::complete(&mut tx,id,s,&region,name,event,k,at).await?;
                        money=wage;units=consumed;name
                    }
                    _=>return Err(StorageError::InvalidCommand),
                };
                (kind,s)
            }
        };
        sqlx::query("INSERT INTO dao.sect_commands(character_id,request_id,action_key,kind,sect_id,money_minor,units,shared_batch_id,personal_batch_id,occurred_at)
          VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)").bind(id).bind(k).bind(action_key).bind(kind).bind(sect)
          .bind(money).bind(units).bind(shared).bind(personal).bind(at).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(SectReceipt{request_id:k.clone(),kind:kind.into(),sect_id:sect,money_minor:money,units,
            shared_batch_id:shared,personal_batch_id:personal,occurred_at:at})
    }
    pub async fn sects(&self)->Result<Vec<SectSummary>,StorageError>{
        let rows=sqlx::query_as::<_,(i64,String,String,i64,bool)>(
            "SELECT s.id,s.name,s.region,count(m.character_id),s.leader_id IS NULL FROM dao.sects s
             LEFT JOIN dao.sect_members m ON m.sect_id=s.id GROUP BY s.id ORDER BY s.id LIMIT 100")
            .fetch_all(&self.pool).await?;
        Ok(rows.into_iter().map(|(sect_id,name,region,members,dormant)|SectSummary{sect_id,name,region,members,dormant}).collect())
    }
    pub async fn sect(&self,subject:&Subject)->Result<SectView,StorageError>{
        let mut tx=self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY").execute(&mut *tx).await?;
        let id=actor(&mut tx,subject,false).await?;
        let region=human(&mut tx,id).await?;
        let at=now(&mut tx).await?;
        let rejoin_at=cooldown(&mut tx,id).await?;
        let (cash,rations)=daily(&mut tx,id,at).await?;
        let home=if let Some(s)=membership(&mut tx,id).await?{
            let (name,home_region,leader,treasury_minor)=sqlx::query_as::<_,(String,String,Option<i64>,i64)>(
                "SELECT name,region,leader_id,treasury_minor FROM dao.sects WHERE id=$1").bind(s).fetch_one(&mut *tx).await?;
            let members=sqlx::query_scalar::<_,i64>("SELECT character_id FROM dao.sect_members WHERE sect_id=$1 ORDER BY character_id")
                .bind(s).fetch_all(&mut *tx).await?.into_iter().map(|character_id|SectMember{character_id,leader:leader==Some(character_id)}).collect::<Vec<_>>();
            let batches=sqlx::query_as::<_,(i64,String,i32,i64,Option<i64>,bool)>(
                "SELECT id,item_code,quantity,floor(extract(epoch FROM created_at))::bigint,ceil(extract(epoch FROM expires_at))::bigint,
                 COALESCE(expires_at<=to_timestamp($2::bigint),false) FROM dao.sect_batches WHERE sect_id=$1 AND quantity>0
                 ORDER BY expires_at NULLS LAST,id").bind(s).bind(at).fetch_all(&mut *tx).await?.into_iter()
                .map(|(batch_id,item_code,quantity,created_at,expires_at,expired)|SectBatch{batch_id,item_code,quantity,created_at,expires_at,expired}).collect::<Vec<_>>();
            let stock_units=batches.iter().map(|b|i64::from(b.quantity)).sum();
            let projects=super::sect_projects::view(&mut tx,s,&home_region,at).await?;
            Some(SectHome{summary:SectSummary{sect_id:s,name,region:home_region,members:members.len() as i64,dormant:leader.is_none()},
                treasury_minor,leader:leader==Some(id),members,batches,stock_units,projects})
        }else{None};
        tx.commit().await?;
        Ok(SectView{server_unix_seconds:at,region,rejoin_at,donation_remaining_minor:rules::DONATION_DAY_CAP-cash,
            ration_remaining:rules::RATION_DAY_CAP-rations,home})
    }
}
