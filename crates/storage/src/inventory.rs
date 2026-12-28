//! All inventory quantity mutations share these journaled transaction helpers.
//! Callers must acquire the character row lock (or own the new character).
use super::{farm::{actor,now,spend_labor}, Storage,StorageError};
use dao_contracts::{
    inventory::{BatchView,InventoryAction,InventoryCommand,InventoryReceipt,InventoryView,
        ItemBalance,MovementPage,MovementView}, Subject,
};
use dao_engine::{
    farm::{day_number,valid_request_id,DAILY_LABOR},
    inventory::{seed_recipe,DISCARD_BATCH_LIMIT,PAGE_SIZE,SEED_SHELF_SECONDS},
};
use sqlx::{Postgres,Transaction};

type Tx<'a> = Transaction<'a,Postgres>;

#[derive(Clone,Copy)]
pub(super) struct Journal<'a> {
    pub kind: &'a str,
    pub reference: &'a str,
    pub at: i64,
}

pub(super) async fn record(tx:&mut Tx<'_>,id:i64,batch:i64,code:&str,delta:i32,j:Journal<'_>)->Result<(),StorageError> {
    sqlx::query("INSERT INTO dao.inventory_movements(character_id,batch_id,item_code,delta,kind,operation_id,occurred_at)
                 VALUES($1,$2,$3,$4,$5,$6,$7)")
        .bind(id).bind(batch).bind(code).bind(delta).bind(j.kind).bind(j.reference).bind(j.at)
        .execute(&mut **tx).await?;
    Ok(())
}

pub(super) async fn create_batch(tx:&mut Tx<'_>,id:i64,code:&str,quantity:i32,created_at:i64,
    expires_at:Option<i64>,origin:&str,j:Journal<'_>)->Result<i64,StorageError> {
    if quantity<=0 || created_at<0 || created_at>j.at || expires_at.is_some_and(|e| e<=created_at) {
        return Err(StorageError::InventoryInvariant);
    }
    let batch:i64=sqlx::query_scalar(
        "INSERT INTO dao.inventory_batches(character_id,item_code,quantity,created_at,expires_at,origin)
         VALUES($1,$2,$3,to_timestamp($4::bigint),to_timestamp($5::bigint),$6) RETURNING id"
    ).bind(id).bind(code).bind(quantity).bind(created_at).bind(expires_at).bind(origin)
        .fetch_one(&mut **tx).await?;
    record(tx,id,batch,code,quantity,j).await?;
    Ok(batch)
}

/// First-expiring-first-out, with nonperishables last. Since each batch has
/// >=1 item, at most units rows need to be locked to fulfill a request.
pub(super) async fn consume(tx:&mut Tx<'_>,id:i64,code:&str,units:i32,j:Journal<'_>)
    ->Result<Vec<(i64,i32)>,StorageError> {
    if !(1..=1000).contains(&units) {return Err(StorageError::InvalidCommand);}
    let rows=sqlx::query_as::<_,(i64,i32,i32)>(
        "SELECT id,quantity,reserved_units FROM dao.inventory_batches WHERE character_id=$1 AND item_code=$2 AND available_at IS NULL AND quantity>reserved_units
         AND (expires_at IS NULL OR expires_at>to_timestamp($3::bigint))
         ORDER BY expires_at NULLS LAST,id LIMIT $4 FOR UPDATE"
    ).bind(id).bind(code).bind(j.at).bind(i64::from(units)).fetch_all(&mut **tx).await?;
    if rows.iter().map(|(_,q,r)|i64::from(*q-*r)).sum::<i64>()<i64::from(units) {
        return Err(StorageError::InsufficientStock);
    }
    let mut left=units;
    let mut consumed=Vec::new();
    for (batch,quantity,reserved) in rows {
        if left==0 {break;}
        let take=left.min(quantity-reserved);
        remove(tx,id,batch,code,quantity,take,j).await?;
        consumed.push((batch,take));
        left-=take;
    }
    Ok(consumed)
}

pub(super) async fn remove(tx:&mut Tx<'_>,id:i64,batch:i64,code:&str,before:i32,take:i32,j:Journal<'_>)->Result<(),StorageError> {
    if take<=0 || take>before {return Err(StorageError::InventoryInvariant);}
    let result=if take==before {
        sqlx::query("DELETE FROM dao.inventory_batches WHERE id=$1 AND character_id=$2 AND item_code=$3 AND quantity=$4")
            .bind(batch).bind(id).bind(code).bind(before).execute(&mut **tx).await?
    } else {
        sqlx::query("UPDATE dao.inventory_batches SET quantity=quantity-$5
                     WHERE id=$1 AND character_id=$2 AND item_code=$3 AND quantity=$4")
            .bind(batch).bind(id).bind(code).bind(before).bind(take).execute(&mut **tx).await?
    };
    if result.rows_affected()!=1 {return Err(StorageError::InventoryInvariant);}
    record(tx,id,batch,code,-take,j).await
}

async fn discard(tx:&mut Tx<'_>,id:i64,j:Journal<'_>)->Result<(i32,i64),StorageError> {
    let rows=sqlx::query_as::<_,(i64,String,i32,i32)>(
        "SELECT id,item_code,quantity,reserved_units FROM dao.inventory_batches
         WHERE character_id=$1 AND available_at IS NULL AND quantity>reserved_units AND expires_at<=to_timestamp($2::bigint)
         ORDER BY expires_at,id LIMIT $3 FOR UPDATE"
    ).bind(id).bind(j.at).bind(DISCARD_BATCH_LIMIT).fetch_all(&mut **tx).await?;
    let count=rows.len() as i32;
    let mut total=0_i64;
    for (batch,code,quantity,reserved) in rows {
        let free=quantity-reserved;
        remove(tx,id,batch,&code,quantity,free,j).await?;
        total+=i64::from(free);
    }
    Ok((count,total))
}

type ReceiptRow=(String,Option<String>,i32,i32,i32,i32,i64,Option<i64>,i64);
async fn prior(tx:&mut Tx<'_>,id:i64,key:&str)->Result<Option<InventoryReceipt>,StorageError> {
    let row=sqlx::query_as::<_,ReceiptRow>(
        "SELECT kind,crop_code,runs,input_units,output_units,discarded_batches,discarded_units,output_batch_id,occurred_at
         FROM dao.inventory_commands WHERE character_id=$1 AND request_id=$2"
    ).bind(id).bind(key).fetch_optional(&mut **tx).await?;
    Ok(row.map(|(kind,crop,runs,input_units,output_units,discarded_batches,discarded_units,output_batch_id,occurred_at)|
        InventoryReceipt{request_id:key.into(),kind,crop,runs,input_units,output_units,discarded_batches,
            discarded_units,output_batch_id,occurred_at}))
}

impl Storage {
    pub async fn inventory_command(&self, subject:&Subject, cmd:&InventoryCommand)->Result<InventoryReceipt,StorageError> {
        let mut tx=self.pool.begin().await?;

        let id=actor(&mut tx,subject,true).await?;
        let at=now(&mut tx).await?;
        let receipt=inventory_command_locked(&mut tx,id,cmd,at).await?;
        tx.commit().await?;
        Ok(receipt)
    }

    pub async fn inventory(&self,subject:&Subject,after_id:i64)->Result<InventoryView,StorageError> {
        if after_id<0 {return Err(StorageError::InvalidCommand);}
        let mut tx=self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY").execute(&mut *tx).await?;
        let id=actor(&mut tx,subject,false).await?;
        let at=now(&mut tx).await?;
        let view=inventory_view_tx(&mut tx,id,at,after_id).await?;
        tx.commit().await?;
        Ok(view)
    }

    pub async fn inventory_ledger(&self,subject:&Subject,after_id:i64)->Result<MovementPage,StorageError> {
        if after_id<0 {return Err(StorageError::InvalidCommand);}
        let mut tx=self.pool.begin().await?;
        let id=actor(&mut tx,subject,false).await?;
        let mut movements=sqlx::query_as::<_,(i64,i64,String,i32,String,String,i64)>(
            "SELECT id,batch_id,item_code,delta,kind,operation_id,occurred_at FROM dao.inventory_movements
             WHERE character_id=$1 AND id>$2 ORDER BY id LIMIT $3"
        ).bind(id).bind(after_id).bind(PAGE_SIZE+1).fetch_all(&mut *tx).await?.into_iter()
            .map(|(movement_id,batch_id,item_code,delta,kind,operation_id,occurred_at)|
                MovementView{movement_id,batch_id,item_code,delta,kind,operation_id,occurred_at}).collect::<Vec<_>>();
        let has_next=movements.len()>PAGE_SIZE as usize;
        movements.truncate(PAGE_SIZE as usize);
        let next_after_id=if has_next {movements.last().map(|x|x.movement_id)} else {None};
        tx.commit().await?;
        Ok(MovementPage{movements,next_after_id})
    }
}

/// Read-only inventory view; caller supplies the authorized actor and snapshot time.
pub(super) async fn inventory_view_tx(tx:&mut Tx<'_>,id:i64,at:i64,after_id:i64)->Result<InventoryView,StorageError>{
    let labor_used:i32=sqlx::query_scalar("SELECT used FROM dao.farm_labor WHERE character_id=$1 AND day_number=$2")
        .bind(id).bind(day_number(at)).fetch_optional(&mut **tx).await?.unwrap_or(0);
    let stock=sqlx::query_as::<_,(String,i64,i64,i64,i64)>(
        "SELECT item_code,
         COALESCE(sum(quantity-reserved_units) FILTER(WHERE available_at IS NULL AND (expires_at IS NULL OR expires_at>to_timestamp($2::bigint))),0),
         COALESCE(sum(quantity-reserved_units) FILTER(WHERE available_at IS NULL AND expires_at<=to_timestamp($2::bigint)),0),
         COALESCE(sum(reserved_units),0),
         COALESCE(sum(quantity) FILTER(WHERE available_at IS NOT NULL),0)
         FROM dao.inventory_batches WHERE character_id=$1 GROUP BY item_code ORDER BY item_code"
    ).bind(id).bind(at).fetch_all(&mut **tx).await?.into_iter()
        .map(|(item_code,usable_units,expired_units,reserved_units,transit_units)|ItemBalance{item_code,usable_units,expired_units,reserved_units,transit_units}).collect();
    let mut batches=sqlx::query_as::<_,(i64,String,i32,i64,Option<i64>,String,bool,i32,Option<i64>)>(
        "SELECT id,item_code,quantity,floor(extract(epoch FROM created_at))::bigint,
         ceil(extract(epoch FROM expires_at))::bigint,origin,
         COALESCE(expires_at<=to_timestamp($2::bigint),false),reserved_units,available_at
         FROM dao.inventory_batches WHERE character_id=$1 AND id>$3 ORDER BY id LIMIT $4"
    ).bind(id).bind(at).bind(after_id).bind(PAGE_SIZE+1).fetch_all(&mut **tx).await?.into_iter()
        .map(|(batch_id,item_code,quantity,created_at,expires_at,origin,expired,reserved_units,available_at)|
            BatchView{batch_id,item_code,quantity,created_at,expires_at,origin,expired,reserved_units,available_at})
        .collect::<Vec<_>>();
    let has_next=batches.len()>PAGE_SIZE as usize;
    batches.truncate(PAGE_SIZE as usize);
    let next_after_id=if has_next {batches.last().map(|x|x.batch_id)} else {None};
    Ok(InventoryView{server_unix_seconds:at,labor_used,labor_limit:DAILY_LABOR,stock,batches,next_after_id})
}

/// Caller owns the character lock; market calls also own the market advisory lock.
pub(super) async fn inventory_command_locked(tx:&mut Tx<'_>,id:i64,cmd:&InventoryCommand,at:i64)->Result<InventoryReceipt,StorageError>{
        if !valid_request_id(&cmd.request_id) {return Err(StorageError::InvalidCommand);}
        let (kind,code,runs,recipe)=match &cmd.action {
            InventoryAction::MakeSeeds{crop,runs}=>{
                let recipe=seed_recipe(crop,*runs).ok_or(StorageError::InvalidCommand)?;
                ("make_seeds",Some(crop.clone()),*runs,Some(recipe))
            }
            InventoryAction::DiscardExpired=>("discard_expired",None,0,None),
        };
        if let Some(old)=prior(tx,id,&cmd.request_id).await? {
            if old.kind!=kind || old.crop!=code || old.runs!=runs {
                return Err(StorageError::RequestConflict);
            }
            return Ok(old);
        }
        let mut receipt=InventoryReceipt {request_id:cmd.request_id.clone(),kind:kind.into(),crop:code,runs,
            input_units:0,output_units:0,discarded_batches:0,discarded_units:0,output_batch_id:None,occurred_at:at};
        if let Some(recipe)=recipe {
            spend_labor(tx,id,at,recipe.labor).await?;
            consume(tx,id,recipe.input,recipe.input_units,
                Journal{kind:"seed_input",reference:&cmd.request_id,at}).await?;
            let tier=super::titles::active_tier(tx,id,"seedkeeper").await?;
            let shelf=dao_engine::titles::seed_shelf(SEED_SHELF_SECONDS,tier);
            let expiry=at.checked_add(shelf).ok_or(StorageError::InventoryInvariant)?;
            let origin=format!("seed:{id}:{}",cmd.request_id);
            let batch=create_batch(tx,id,recipe.output,recipe.output_units,at,Some(expiry),&origin,
                Journal{kind:"seed_output",reference:&cmd.request_id,at}).await?;
            receipt.input_units=recipe.input_units;
            receipt.output_units=recipe.output_units;
            receipt.output_batch_id=Some(batch);
        } else {
            let (count,units)=discard(tx,id,Journal{kind:"spoilage",reference:&cmd.request_id,at}).await?;
            receipt.discarded_batches=count;
            receipt.discarded_units=units;
        }
        sqlx::query("INSERT INTO dao.inventory_commands(character_id,request_id,kind,crop_code,runs,input_units,
                     output_units,discarded_batches,discarded_units,output_batch_id,occurred_at)
                     VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)")
            .bind(id).bind(&receipt.request_id).bind(kind).bind(&receipt.crop).bind(runs)
            .bind(receipt.input_units).bind(receipt.output_units).bind(receipt.discarded_batches)
            .bind(receipt.discarded_units).bind(receipt.output_batch_id).bind(at)
            .execute(&mut **tx).await?;
        Ok(receipt)
}
