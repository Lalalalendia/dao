//! Regional spot exchange. All matching commands acquire a database-wide
//! market lock BEFORE character locks. No market mutation is done by a read.
use super::{farm::{actor,now}, inventory::{self,Journal}, Storage,StorageError};
use dao_contracts::{market::{MarketAction,MarketCommand,MarketReceipt,MarketView,OrderView,TradeView},Subject};
use dao_engine::{farm::valid_request_id,market::{self,MAX_OPEN_ORDERS,ORDER_LIFETIME,MATCH_LIMIT}};
use sqlx::{Postgres,Transaction};

type Tx<'a> = Transaction<'a,Postgres>;

#[derive(Debug,sqlx::FromRow)]
struct Order {
    id:i64, owner_id:i64, region:String, side:String, item_code:String,
    batch_id:Option<i64>, limit_minor:i64, remaining:i32, reserved_minor:i64,
    expires_at:i64,status:String,
}

impl Order {
    fn view(self,me:i64)->OrderView {
        OrderView{order_id:self.id,side:self.side,item_code:self.item_code,region:self.region,
            limit_minor:self.limit_minor,remaining:self.remaining,expires_at:self.expires_at,mine:self.owner_id==me}
    }
}
const COLS:&str="id,owner_id,region,side,item_code,batch_id,limit_minor,remaining,reserved_minor,expires_at,status";

async fn order(tx:&mut Tx<'_>,id:i64)->Result<Order,StorageError>{
    sqlx::query_as::<_,Order>(&format!("SELECT {COLS} FROM dao.market_orders WHERE id=$1"))
        .bind(id).fetch_optional(&mut **tx).await?.ok_or(StorageError::OrderMissing)
}

fn action_key(action:&MarketAction)->Result<String,StorageError>{
    match action {
        MarketAction::Buy{item_code,quantity,limit_minor} if market::valid_item(item_code)
            && market::value(*limit_minor,*quantity).is_some()=>Ok(format!("buy:{item_code}:{quantity}:{limit_minor}")),
        MarketAction::Sell{batch_id,quantity,limit_minor} if *batch_id>0
            && market::value(*limit_minor,*quantity).is_some()=>Ok(format!("sell:{batch_id}:{quantity}:{limit_minor}")),
        MarketAction::Cancel{order_id} if *order_id>0=>Ok(format!("cancel:{order_id}")),
        MarketAction::Match{order_id} if *order_id>0=>Ok(format!("match:{order_id}")),
        _=>Err(StorageError::InvalidCommand),
    }
}

async fn wallet(tx:&mut Tx<'_>,id:i64,delta:i64)->Result<(),StorageError>{
    let n=sqlx::query("UPDATE dao.wallets SET balance_minor=balance_minor+$2
                      WHERE character_id=$1 AND balance_minor >= GREATEST(-$2::bigint,0)")
        .bind(id).bind(delta).execute(&mut **tx).await?.rows_affected();
    if n==1 {Ok(())} else {Err(StorageError::InsufficientMoney)}
}

struct Cash<'a>{key:&'a str,kind:&'a str,buyer:i64,seller:Option<i64>,order:i64,trade:Option<i64>,
    buyer_delta:i64,seller_delta:i64,escrow_delta:i64,treasury_delta:i64,at:i64}
async fn cash(tx:&mut Tx<'_>,e:Cash<'_>)->Result<(),StorageError>{
    sqlx::query("INSERT INTO dao.market_cash_events(operation_key,kind,buyer_id,seller_id,order_id,trade_id,
                 buyer_wallet_delta,seller_wallet_delta,escrow_delta,treasury_delta,occurred_at)
                 VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)")
        .bind(e.key).bind(e.kind).bind(e.buyer).bind(e.seller).bind(e.order).bind(e.trade)
        .bind(e.buyer_delta).bind(e.seller_delta).bind(e.escrow_delta).bind(e.treasury_delta).bind(e.at)
        .execute(&mut **tx).await?;
    Ok(())
}

async fn create_order(tx:&mut Tx<'_>,me:i64,region:&str,action:&MarketAction,at:i64)->Result<i64,StorageError>{
    let open:i64=sqlx::query_scalar("SELECT count(*) FROM dao.market_orders WHERE owner_id=$1 AND status='open'")
        .bind(me).fetch_one(&mut **tx).await?;
    if open>=MAX_OPEN_ORDERS{return Err(StorageError::OrderLimit);}
    let deadline=at.checked_add(ORDER_LIFETIME).ok_or(StorageError::MarketInvariant)?;
    let (side,item,batch,quantity,price,expires,reserve)=match action{
        MarketAction::Buy{item_code,quantity,limit_minor}=>{
            let money=market::value(*limit_minor,*quantity).ok_or(StorageError::InvalidCommand)?;
            wallet(tx,me,-money).await?;
            ("buy",item_code.clone(),None,*quantity,*limit_minor,deadline,money)
        }
        MarketAction::Sell{batch_id,quantity,limit_minor}=>{
            let (item,free,expiry)=sqlx::query_as::<_,(String,i32,Option<i64>)>(
                "SELECT item_code,quantity-reserved_units,ceil(extract(epoch FROM expires_at))::bigint
                 FROM dao.inventory_batches WHERE id=$1 AND character_id=$2 FOR UPDATE"
            ).bind(batch_id).bind(me).fetch_optional(&mut **tx).await?.ok_or(StorageError::InsufficientStock)?;
            if !market::valid_item(&item)||free<*quantity{return Err(StorageError::InsufficientStock);}
            let expires=deadline.min(expiry.unwrap_or(deadline));
            if expires<=at{return Err(StorageError::OrderExpired);}
            sqlx::query("UPDATE dao.inventory_batches SET reserved_units=reserved_units+$2 WHERE id=$1")
                .bind(batch_id).bind(quantity).execute(&mut **tx).await?;
            ("sell",item,Some(*batch_id),*quantity,*limit_minor,expires,0)
        }
        _=>return Err(StorageError::InvalidCommand),
    };
    let id:i64=sqlx::query_scalar(
        "INSERT INTO dao.market_orders(owner_id,region,side,item_code,batch_id,limit_minor,initial_quantity,
          remaining,reserved_minor,created_at,expires_at,status)
         VALUES($1,$2,$3,$4,$5,$6,$7,$7,$8,$9,$10,'open') RETURNING id"
    ).bind(me).bind(region).bind(side).bind(item).bind(batch).bind(price).bind(quantity)
        .bind(reserve).bind(at).bind(expires).fetch_one(&mut **tx).await?;
    if reserve>0{
        cash(tx,Cash{key:&format!("reserve:{id}"),kind:"reserve",buyer:me,seller:None,order:id,
            trade:None,buyer_delta:-reserve,seller_delta:0,escrow_delta:reserve,treasury_delta:0,at}).await?;
    }
    Ok(id)
}

async fn cancel(tx:&mut Tx<'_>,o:&Order,at:i64)->Result<(),StorageError>{
    if o.status!="open"{return Err(StorageError::OrderClosed);}
    if o.side=="buy"{
        wallet(tx,o.owner_id,o.reserved_minor).await?;
        cash(tx,Cash{key:&format!("cancel:{}",o.id),kind:"cancel",buyer:o.owner_id,seller:None,order:o.id,
            trade:None,buyer_delta:o.reserved_minor,seller_delta:0,escrow_delta:-o.reserved_minor,treasury_delta:0,at}).await?;
    }else{
        let n=sqlx::query("UPDATE dao.inventory_batches SET reserved_units=reserved_units-$3
            WHERE id=$1 AND character_id=$2 AND reserved_units >= $3")
            .bind(o.batch_id).bind(o.owner_id).bind(o.remaining).execute(&mut **tx).await?.rows_affected();
        if n!=1{return Err(StorageError::MarketInvariant);}
    }
    sqlx::query("UPDATE dao.market_orders SET status='cancelled',reserved_minor=0 WHERE id=$1")
        .bind(o.id).execute(&mut **tx).await?;
    Ok(())
}

async fn counterparty(tx:&mut Tx<'_>,o:&Order,at:i64)->Result<Option<Order>,StorageError>{
    // Query only one executable candidate. Same owner is excluded. Price-time
    // priority applies within each regional book and item.
    let (side,cmp,sort)=if o.side=="buy"{("sell","<=","ASC")}else{("buy",">=","DESC")};
    let q=format!("SELECT {COLS} FROM dao.market_orders
        WHERE region=$1 AND item_code=$2 AND side=$3 AND owner_id<>$4
          AND status='open' AND expires_at>$5 AND limit_minor {cmp} $6
        ORDER BY limit_minor {sort},id ASC LIMIT 1");
    Ok(sqlx::query_as::<_,Order>(&q).bind(&o.region).bind(&o.item_code).bind(side)
        .bind(o.owner_id).bind(at).bind(o.limit_minor).fetch_optional(&mut **tx).await?)
}

async fn fill(tx:&mut Tx<'_>,buy:&Order,sell:&Order,at:i64)->Result<i32,StorageError>{
    if buy.owner_id==sell.owner_id || buy.region!=sell.region || buy.item_code!=sell.item_code {
        return Err(StorageError::MarketInvariant);
    }
    let quantity=buy.remaining.min(sell.remaining);
    let price=market::cross(buy.limit_minor,sell.limit_minor,buy.id<sell.id)
        .ok_or(StorageError::MarketInvariant)?;
    let gross=market::value(price,quantity).ok_or(StorageError::MarketInvariant)?;
    let fee=market::commission(gross).ok_or(StorageError::MarketInvariant)?;
    let reserved=market::value(buy.limit_minor,quantity).ok_or(StorageError::MarketInvariant)?;
    let refund=reserved-gross;
    // The global market lock excludes other multi-actor market commands.
    // Farm and storage hold only one character lock, never the market lock.
    sqlx::query("SELECT id FROM dao.characters WHERE id IN ($1,$2) ORDER BY id FOR UPDATE")
        .bind(buy.owner_id).bind(sell.owner_id).fetch_all(&mut **tx).await?;
    let source=sell.batch_id.ok_or(StorageError::MarketInvariant)?;
    let (before,held,fresh)=sqlx::query_as::<_,(i32,i32,bool)>(
        "SELECT quantity,reserved_units,(expires_at IS NULL OR expires_at>to_timestamp($4::bigint))
         FROM dao.inventory_batches WHERE id=$1 AND character_id=$2 AND item_code=$3 FOR UPDATE"
    ).bind(source).bind(sell.owner_id).bind(&sell.item_code).bind(at)
        .fetch_optional(&mut **tx).await?.ok_or(StorageError::MarketInvariant)?;
    if !fresh || held<quantity || before<quantity || buy.reserved_minor<reserved {
        return Err(StorageError::MarketInvariant);
    }
    let trade:i64=sqlx::query_scalar(
        "INSERT INTO dao.market_trades(buy_order_id,sell_order_id,buyer_id,seller_id,region,item_code,
          quantity,price_minor,commission_minor,source_batch_id,occurred_at)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) RETURNING id"
    ).bind(buy.id).bind(sell.id).bind(buy.owner_id).bind(sell.owner_id).bind(&buy.region)
        .bind(&buy.item_code).bind(quantity).bind(price).bind(fee).bind(source).bind(at)
        .fetch_one(&mut **tx).await?;
    let reference=format!("trade:{trade}");
    // Copy the exact PostgreSQL timestamps and original origin BEFORE
    // removing the source lot. The new ID has explicit historical lineage.
    let received:i64=sqlx::query_scalar(
        "INSERT INTO dao.inventory_batches(character_id,item_code,quantity,created_at,expires_at,origin,source_batch_id)
         SELECT $2,item_code,$3,created_at,expires_at,origin,id FROM dao.inventory_batches WHERE id=$1 RETURNING id"
    ).bind(source).bind(buy.owner_id).bind(quantity).fetch_one(&mut **tx).await?;
    inventory::record(tx,buy.owner_id,received,&buy.item_code,quantity,
        Journal{kind:"market_in",reference:&reference,at}).await?;
    sqlx::query("UPDATE dao.inventory_batches SET reserved_units=reserved_units-$2 WHERE id=$1")
        .bind(source).bind(quantity).execute(&mut **tx).await?;
    inventory::remove(tx,sell.owner_id,source,&sell.item_code,before,quantity,
        Journal{kind:"market_out",reference:&reference,at}).await?;
    sqlx::query("UPDATE dao.market_trades SET received_batch_id=$2 WHERE id=$1")
        .bind(trade).bind(received).execute(&mut **tx).await?;
    wallet(tx,buy.owner_id,refund).await?;
    wallet(tx,sell.owner_id,gross-fee).await?;
    sqlx::query("UPDATE dao.world SET market_treasury_minor=market_treasury_minor+$1 WHERE id=1")
        .bind(fee).execute(&mut **tx).await?;
    for (o,release) in [(buy,reserved),(sell,0)]{
        sqlx::query("UPDATE dao.market_orders SET remaining=remaining-$2,reserved_minor=reserved_minor-$3,
            status=CASE WHEN remaining=$2 THEN 'filled' ELSE 'open' END WHERE id=$1")
            .bind(o.id).bind(quantity).bind(release).execute(&mut **tx).await?;
    }
    cash(tx,Cash{key:&reference,kind:"fill",buyer:buy.owner_id,seller:Some(sell.owner_id),order:buy.id,
        trade:Some(trade),buyer_delta:refund,seller_delta:gross-fee,escrow_delta:-reserved,treasury_delta:fee,at}).await?;
    Ok(quantity)
}

async fn execute_book(tx:&mut Tx<'_>,id:i64,at:i64)->Result<(i32,i32),StorageError>{
    let mut trades=0;
    let mut units=0;
    for _ in 0..MATCH_LIMIT{
        let o=order(tx,id).await?;
        if o.status!="open"||o.expires_at<=at{break;}
        let Some(other)=counterparty(tx,&o,at).await? else{break;};
        let (buy,sell)=if o.side=="buy"{(&o,&other)}else{(&other,&o)};
        units+=fill(tx,buy,sell,at).await?;
        trades+=1;
    }
    Ok((trades,units))
}

impl Storage {
    pub async fn market_command(&self,subject:&Subject,cmd:&MarketCommand)->Result<MarketReceipt,StorageError>{
        if !valid_request_id(&cmd.request_id){return Err(StorageError::InvalidCommand);}
        let key=action_key(&cmd.action)?;
        let mut tx=self.pool.begin().await?;
        // Serialize regional exchange mutations with a single bounded lock in
        // this first low-online version. Never hold it during network IO.
        sqlx::query("SELECT pg_advisory_xact_lock(3419325)").execute(&mut *tx).await?;
        let me=actor(&mut tx,subject,true).await?;
        let previous=sqlx::query_as::<_,(String,i64,String,i32,i32,i64)>(
            "SELECT action_key,order_id,action,trades,filled_units,occurred_at FROM dao.market_commands
             WHERE owner_id=$1 AND request_id=$2"
        ).bind(me).bind(&cmd.request_id).fetch_optional(&mut *tx).await?;
        if let Some((old,id,action,trades,filled_units,occurred_at))=previous{
            if old!=key{return Err(StorageError::RequestConflict);}
            tx.commit().await?;
            return Ok(MarketReceipt{request_id:cmd.request_id.clone(),order_id:id,action,trades,filled_units,occurred_at});
        }
        let at=now(&mut tx).await?;
        let (id,action,trades,filled_units)=match &cmd.action{
            MarketAction::Buy{..}|MarketAction::Sell{..}=>{
                let region:String=sqlx::query_scalar("SELECT region FROM dao.characters WHERE id=$1")
                    .bind(me).fetch_one(&mut *tx).await?;
                let id=create_order(&mut tx,me,&region,&cmd.action,at).await?;
                let (trades,units)=execute_book(&mut tx,id,at).await?;
                (id,if matches!(&cmd.action,MarketAction::Buy{..}){"buy"}else{"sell"},trades,units)
            }
            MarketAction::Cancel{order_id}|MarketAction::Match{order_id}=>{
                let o=order(&mut tx,*order_id).await?;
                if o.owner_id!=me{return Err(StorageError::OrderMissing);}
                if o.status!="open"{return Err(StorageError::OrderClosed);}
                if matches!(&cmd.action,MarketAction::Cancel{..}){
                    cancel(&mut tx,&o,at).await?;
                    (o.id,"cancel",0,0)
                }else{
                    if o.expires_at<=at{return Err(StorageError::OrderExpired);}
                    let (trades,units)=execute_book(&mut tx,o.id,at).await?;
                    (o.id,"match",trades,units)
                }
            }
        };
        sqlx::query("INSERT INTO dao.market_commands(owner_id,request_id,action_key,order_id,action,trades,filled_units,occurred_at)
                     VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(me).bind(&cmd.request_id).bind(key).bind(id).bind(action).bind(trades).bind(filled_units).bind(at)
            .execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(MarketReceipt{request_id:cmd.request_id.clone(),order_id:id,action:action.into(),
            trades,filled_units,occurred_at:at})
    }

    pub async fn market(&self,subject:&Subject,item:&str)->Result<MarketView,StorageError>{
        if !market::valid_item(item){return Err(StorageError::InvalidCommand);}
        let mut tx=self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY").execute(&mut *tx).await?;
        let me=actor(&mut tx,subject,false).await?;
        let at=now(&mut tx).await?;
        let (region,available_minor)=sqlx::query_as::<_,(String,i64)>(
            "SELECT c.region,w.balance_minor FROM dao.characters c JOIN dao.wallets w ON w.character_id=c.id WHERE c.id=$1"
        ).bind(me).fetch_one(&mut *tx).await?;
        let reserved_minor:i64=sqlx::query_scalar("SELECT COALESCE(sum(reserved_minor),0)::bigint FROM dao.market_orders WHERE owner_id=$1")
            .bind(me).fetch_one(&mut *tx).await?;
        let mut sides=Vec::new();
        for (side,direction) in [("buy","DESC"),("sell","ASC")]{
            let q=format!("SELECT {COLS} FROM dao.market_orders WHERE region=$1 AND item_code=$2
                AND side=$3 AND status='open' AND expires_at>$4 ORDER BY limit_minor {direction},id LIMIT 100");
            let rows=sqlx::query_as::<_,Order>(&q).bind(&region).bind(item).bind(side).bind(at)
                .fetch_all(&mut *tx).await?;
            sides.push(rows.into_iter().map(|o|o.view(me)).collect::<Vec<_>>());
        }
        let own=sqlx::query_as::<_,Order>(&format!("SELECT {COLS} FROM dao.market_orders WHERE owner_id=$1 AND status='open' ORDER BY id LIMIT 32"))
            .bind(me).fetch_all(&mut *tx).await?;
        tx.commit().await?;
        let asks=sides.pop().unwrap_or_default();
        let bids=sides.pop().unwrap_or_default();
        Ok(MarketView{server_unix_seconds:at,region,available_minor,reserved_minor,bids,asks,
            own_open:own.into_iter().map(|o|o.view(me)).collect()})
    }

    pub async fn market_trades(&self,subject:&Subject)->Result<Vec<TradeView>,StorageError>{
        let mut tx=self.pool.begin().await?;
        let me=actor(&mut tx,subject,false).await?;
        let rows=sqlx::query_as::<_,(i64,String,i32,i64,i64,String,i64)>(
            "SELECT id,item_code,quantity,price_minor,commission_minor,
             CASE WHEN buyer_id=$1 THEN 'buy' ELSE 'sell' END,occurred_at
             FROM dao.market_trades WHERE buyer_id=$1 OR seller_id=$1 ORDER BY id DESC LIMIT 100"
        ).bind(me).fetch_all(&mut *tx).await?;
        tx.commit().await?;
        Ok(rows.into_iter().map(|(trade_id,item_code,quantity,price_minor,commission_minor,side,occurred_at)|
            TradeView{trade_id,item_code,quantity,price_minor,commission_minor,side,occurred_at}).collect())
    }
}
