//! World spot exchange and durable delivery. All matching commands acquire a database-wide
//! market lock BEFORE character locks. No market mutation is done by a read.
use super::{farm::{actor,now}, inventory::{self,Journal}, Storage,StorageError};
use dao_contracts::{market::{MarketAction,MarketCommand,MarketReceipt,MarketView,OrderView,TradeView,ShipmentView,ItemOverview,MarketOverview,MarketRefresh},Subject};
use dao_engine::{farm::{valid_request_id,day_number},market::{self,MAX_OPEN_ORDERS,ORDER_LIFETIME,MATCH_LIMIT}};
use sqlx::{Postgres,Transaction};

type Tx<'a> = Transaction<'a,Postgres>;

// Explicit single-step calls keep their existing nonblocking behavior.
// The server scheduler waits only for the advisory lock itself.
// A lock timeout aborts the transaction: callers MUST roll back on false.
// Restore the previous transaction setting before doing any business work.
pub(super) async fn background_lock(tx:&mut Tx<'_>,wait:bool)->Result<bool,StorageError>{
    if !wait{
        return Ok(sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(3419325)")
            .fetch_one(&mut **tx).await?);
    }
    let previous:String=sqlx::query_scalar("SELECT current_setting('lock_timeout')")
        .fetch_one(&mut **tx).await?;
    sqlx::query("SELECT set_config('lock_timeout','500ms',true)")
        .execute(&mut **tx).await?;
    match sqlx::query("SELECT pg_advisory_xact_lock(3419325)").execute(&mut **tx).await{
        Ok(_)=>{
            sqlx::query("SELECT set_config('lock_timeout',$1,true)")
                .bind(previous).execute(&mut **tx).await?;
            Ok(true)
        }
        Err(e) if e.as_database_error().and_then(|d|d.code()).as_deref()==Some("55P03")=>Ok(false),
        Err(e)=>Err(e.into()),
    }
}

#[derive(Debug,sqlx::FromRow)]
struct Order {
    id:i64, owner_id:i64, region:String, side:String, item_code:String,
    batch_id:Option<i64>, limit_minor:i64, remaining:i32, reserved_minor:i64,
    expires_at:i64,status:String,worldwide:bool,
}

impl Order {
    fn view(self,me:i64,region:&str,travel_seconds:i64)->OrderView {
        let r=if self.side=="buy"{market::route(region,&self.region)}
            else{market::route(&self.region,region)}.expect("known regions");
        let effective_limit_minor=if self.side=="buy" {self.limit_minor-r.freight_unit_minor}
            else {self.limit_minor+r.freight_unit_minor};
        OrderView{order_id:self.id,side:self.side,item_code:self.item_code,region:self.region,
            limit_minor:self.limit_minor,remaining:self.remaining,expires_at:self.expires_at,mine:self.owner_id==me,worldwide:self.worldwide,
            effective_limit_minor,freight_unit_minor:r.freight_unit_minor,travel_seconds}
    }
}
const COLS:&str="id,owner_id,region,side,item_code,batch_id,limit_minor,remaining,reserved_minor,expires_at,status,worldwide";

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
                 FROM dao.inventory_batches WHERE id=$1 AND character_id=$2 AND available_at IS NULL FOR UPDATE"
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
          remaining,reserved_minor,created_at,expires_at,status,worldwide)
         VALUES($1,$2,$3,$4,$5,$6,$7,$7,$8,$9,$10,'open',true) RETURNING id"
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
    // Adjust both sides to the delivery basis; exclude saturated lanes,
    // old local-only orders, and lots that would expire before arrival.
    let buying=o.side=="buy";
    let side=if buying{"sell"}else{"buy"};
    let q="SELECT o.* FROM dao.market_orders o
      JOIN dao.market_routes r ON
        r.from_region=CASE WHEN $1::bool THEN o.region ELSE $2 END
        AND r.to_region=CASE WHEN $1::bool THEN $2 ELSE o.region END
      CROSS JOIN LATERAL dao.disaster_lane(r.from_region,r.to_region,$8) d
      LEFT JOIN dao.route_usage u ON u.from_region=r.from_region AND u.to_region=r.to_region AND u.day_number=$3
      JOIN dao.inventory_batches b ON b.id=CASE WHEN $1::bool THEN o.batch_id ELSE $4 END
      WHERE o.side=$5 AND o.item_code=$6 AND o.owner_id<>$7 AND o.status='open' AND o.expires_at>$8
        AND (o.region=$2 OR (o.worldwide AND $9::bool))
        AND COALESCE(u.used,0)<d.daily_capacity AND b.available_at IS NULL
        AND (b.expires_at IS NULL OR b.expires_at>to_timestamp($8::bigint+d.travel_seconds))
        AND CASE WHEN $1::bool THEN o.limit_minor+r.freight_unit_minor <= $10
            ELSE o.limit_minor-r.freight_unit_minor >= $10 END
      ORDER BY CASE WHEN $1::bool THEN o.limit_minor+r.freight_unit_minor
                    ELSE -(o.limit_minor-r.freight_unit_minor) END,o.id LIMIT 1";
    Ok(sqlx::query_as::<_,Order>(q).bind(buying).bind(&o.region).bind(day_number(at))
        .bind(o.batch_id).bind(side).bind(&o.item_code).bind(o.owner_id).bind(at)
        .bind(o.worldwide).bind(o.limit_minor).fetch_optional(&mut **tx).await?)
}

/// Estimate executable demand for a specific fresh lot and ask. Uses
/// the same delivery basis, expiry and lane-capacity filters as matching.
/// The caller holds the market lock. This is only an offer ranking signal:
/// actual reservation and settlement still run through market_command_locked.
pub(super) async fn crossing_bid_units(tx:&mut Tx<'_>,seller:i64,region:&str,item:&str,batch:i64,price:i64,at:i64)
    ->Result<i64,StorageError>{
    let units=sqlx::query_scalar(
      "SELECT COALESCE(sum(LEAST(q.demand,q.capacity)),0)::bigint FROM (
        SELECT o.region,sum(o.remaining)::bigint AS demand,
          GREATEST(0,d.daily_capacity-COALESCE(u.used,0))::bigint AS capacity
        FROM dao.market_orders o
        JOIN dao.market_routes r ON r.from_region=$2 AND r.to_region=o.region
        CROSS JOIN LATERAL dao.disaster_lane(r.from_region,r.to_region,$6) d
        LEFT JOIN dao.route_usage u ON u.from_region=r.from_region AND u.to_region=r.to_region AND u.day_number=$7
        JOIN dao.inventory_batches b ON b.id=$4 AND b.character_id=$1 AND b.item_code=$3
        WHERE o.owner_id<>$1 AND o.item_code=$3 AND o.side='buy' AND o.status='open' AND o.expires_at>$6
          AND (o.region=$2 OR o.worldwide) AND o.limit_minor-r.freight_unit_minor >= $5
          AND b.available_at IS NULL AND b.quantity>b.reserved_units
          AND (b.expires_at IS NULL OR b.expires_at>to_timestamp($6::bigint+d.travel_seconds))
          AND COALESCE(u.used,0)<d.daily_capacity
        GROUP BY o.region,d.daily_capacity,u.used
      ) q"
    ).bind(seller).bind(region).bind(item).bind(batch).bind(price).bind(at).bind(day_number(at))
      .fetch_one(&mut **tx).await?;
    Ok(units)
}

#[derive(sqlx::FromRow)]
struct Lane {freight_unit_minor:i64,travel_seconds:i64,available:i32}

async fn lane(tx:&mut Tx<'_>,from:&str,to:&str,at:i64)->Result<Lane,StorageError>{
    Ok(sqlx::query_as::<_,Lane>(
      "SELECT d.freight_unit_minor,d.travel_seconds,d.daily_capacity-COALESCE(u.used,0) AS available
       FROM dao.market_routes r CROSS JOIN LATERAL dao.disaster_lane(r.from_region,r.to_region,$4) d LEFT JOIN dao.route_usage u
         ON u.from_region=r.from_region AND u.to_region=r.to_region AND u.day_number=$3
       WHERE r.from_region=$1 AND r.to_region=$2"
    ).bind(from).bind(to).bind(day_number(at)).bind(at).fetch_one(&mut **tx).await?)
}

async fn fill(tx:&mut Tx<'_>,buy:&Order,sell:&Order,at:i64)->Result<i32,StorageError>{
    if buy.owner_id==sell.owner_id || buy.item_code!=sell.item_code ||
        (buy.region!=sell.region && !(buy.worldwide&&sell.worldwide)) {
        return Err(StorageError::MarketInvariant);
    }
    let route=lane(tx,&sell.region,&buy.region,at).await?;
    let quantity=buy.remaining.min(sell.remaining).min(route.available);
    let arrival=at.checked_add(route.travel_seconds).ok_or(StorageError::MarketInvariant)?;
    let freight=route.freight_unit_minor*i64::from(quantity);
    let price=market::delivered_cross(buy.limit_minor,sell.limit_minor,route.freight_unit_minor,buy.id<sell.id)
        .ok_or(StorageError::MarketInvariant)?;
    let gross=market::value(price,quantity).ok_or(StorageError::MarketInvariant)?;
    let fee=market::commission(gross).ok_or(StorageError::MarketInvariant)?;
    let reserved=market::value(buy.limit_minor,quantity).ok_or(StorageError::MarketInvariant)?;
    let refund=reserved-gross-freight;
    // The global market lock excludes other multi-actor market commands.
    // Farm and storage hold only one character lock, never the market lock.
    sqlx::query("SELECT id FROM dao.characters WHERE id IN ($1,$2) ORDER BY id FOR UPDATE")
        .bind(buy.owner_id).bind(sell.owner_id).fetch_all(&mut **tx).await?;
    let source=sell.batch_id.ok_or(StorageError::MarketInvariant)?;
    let (before,held,fresh)=sqlx::query_as::<_,(i32,i32,bool)>(
        "SELECT quantity,reserved_units,(expires_at IS NULL OR expires_at>to_timestamp($4::bigint))
         FROM dao.inventory_batches WHERE id=$1 AND character_id=$2 AND item_code=$3 AND available_at IS NULL FOR UPDATE"
    ).bind(source).bind(sell.owner_id).bind(&sell.item_code).bind(arrival)
        .fetch_optional(&mut **tx).await?.ok_or(StorageError::MarketInvariant)?;
    if !fresh || held<quantity || before<quantity || buy.reserved_minor<reserved {
        return Err(StorageError::MarketInvariant);
    }
    let trade:i64=sqlx::query_scalar(
        "INSERT INTO dao.market_trades(buy_order_id,sell_order_id,buyer_id,seller_id,region,item_code,
          quantity,price_minor,commission_minor,source_batch_id,occurred_at,seller_region,freight_minor,arrival_at)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14) RETURNING id"
    ).bind(buy.id).bind(sell.id).bind(buy.owner_id).bind(sell.owner_id).bind(&buy.region)
        .bind(&buy.item_code).bind(quantity).bind(price).bind(fee).bind(source).bind(at)
        .bind(&sell.region).bind(freight).bind(arrival)
        .fetch_one(&mut **tx).await?;
    let reference=format!("trade:{trade}");
    // Copy the exact PostgreSQL timestamps and original origin BEFORE
    // removing the source lot. The new ID has explicit historical lineage.
    let received:i64=sqlx::query_scalar(
        "INSERT INTO dao.inventory_batches(character_id,item_code,quantity,created_at,expires_at,origin,source_batch_id,available_at)
         SELECT $2,item_code,$3,created_at,expires_at,origin,id,$4 FROM dao.inventory_batches WHERE id=$1 RETURNING id"
    ).bind(source).bind(buy.owner_id).bind(quantity).bind(if arrival>at{Some(arrival)}else{None}).fetch_one(&mut **tx).await?;
    inventory::record(tx,buy.owner_id,received,&buy.item_code,quantity,
        Journal{kind:"market_in",reference:&reference,at}).await?;
    sqlx::query("UPDATE dao.inventory_batches SET reserved_units=reserved_units-$2 WHERE id=$1")
        .bind(source).bind(quantity).execute(&mut **tx).await?;
    inventory::remove(tx,sell.owner_id,source,&sell.item_code,before,quantity,
        Journal{kind:"market_out",reference:&reference,at}).await?;
    sqlx::query("UPDATE dao.market_trades SET received_batch_id=$2 WHERE id=$1")
        .bind(trade).bind(received).execute(&mut **tx).await?;
    if arrival>at {
        let updated=sqlx::query("INSERT INTO dao.route_usage AS u(from_region,to_region,day_number,used)
             VALUES($1,$2,$3,$4) ON CONFLICT(from_region,to_region,day_number)
             DO UPDATE SET used=u.used+EXCLUDED.used WHERE u.used+EXCLUDED.used <= $5")
            .bind(&sell.region).bind(&buy.region).bind(day_number(at)).bind(quantity)
            .bind(market::ROUTE_DAILY_CAPACITY).execute(&mut **tx).await?.rows_affected();
        if updated!=1{return Err(StorageError::MarketInvariant);}
        sqlx::query("INSERT INTO dao.shipments(trade_id,buyer_id,batch_id,from_region,to_region,quantity,departed_at,arrival_at)
            VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(trade).bind(buy.owner_id).bind(received).bind(&sell.region).bind(&buy.region)
            .bind(quantity).bind(at).bind(arrival).execute(&mut **tx).await?;
    }
    wallet(tx,buy.owner_id,refund).await?;
    wallet(tx,sell.owner_id,gross-fee).await?;
    sqlx::query("UPDATE dao.world SET market_treasury_minor=market_treasury_minor+$1 WHERE id=1")
        .bind(fee+freight).execute(&mut **tx).await?;
    for (o,release) in [(buy,reserved),(sell,0)]{
        sqlx::query("UPDATE dao.market_orders SET remaining=remaining-$2,reserved_minor=reserved_minor-$3,
            status=CASE WHEN remaining=$2 THEN 'filled' ELSE 'open' END WHERE id=$1")
            .bind(o.id).bind(quantity).bind(release).execute(&mut **tx).await?;
    }
    cash(tx,Cash{key:&reference,kind:"fill",buyer:buy.owner_id,seller:Some(sell.owner_id),order:buy.id,
        trade:Some(trade),buyer_delta:refund,seller_delta:gross-fee,escrow_delta:-reserved,treasury_delta:fee+freight,at}).await?;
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
    pub async fn market_command(&self, subject:&Subject, cmd:&MarketCommand)->Result<MarketReceipt,StorageError> {
        let mut tx=self.pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(3419325)").execute(&mut *tx).await?;
        let me=actor(&mut tx,subject,true).await?;
        let at=now(&mut tx).await?;
        let receipt=market_command_locked(&mut tx,me,cmd,at).await?;
        tx.commit().await?;
        Ok(receipt)
    }

    /// Test-only timing of the existing command sequence. No alternate lock
    /// order, pool configuration, or market semantics. Checkout includes
    /// BEGIN; lock includes its SQL round trip; work includes COMMIT.
    #[cfg(feature="perf-reference")]
    pub async fn market_command_profiled(&self,subject:&Subject,cmd:&MarketCommand)
        ->Result<(MarketReceipt,[u64;3]),StorageError>{
        fn us(t:std::time::Instant)->u64{
            t.elapsed().as_micros().max(1).min(u128::from(u64::MAX)) as u64
        }
        let t=std::time::Instant::now();
        let mut tx=self.pool.begin().await?;
        let checkout=us(t);
        let t=std::time::Instant::now();
        sqlx::query("SELECT pg_advisory_xact_lock(3419325)").execute(&mut *tx).await?;
        let advisory=us(t);
        let t=std::time::Instant::now();
        let me=actor(&mut tx,subject,true).await?;
        let at=now(&mut tx).await?;
        let receipt=market_command_locked(&mut tx,me,cmd,at).await?;
        tx.commit().await?;
        Ok((receipt,[checkout,advisory,us(t)]))
    }

    pub async fn market(&self,subject:&Subject,item:&str)->Result<MarketView,StorageError>{
        if !market::valid_item(item){return Err(StorageError::InvalidCommand);}
        let mut tx=self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY").execute(&mut *tx).await?;
        let (me,at,region,available)=market_account(&mut tx,subject).await?;
        let view=market_book_tx(&mut tx,me,at,&region,available,item).await?;
        tx.commit().await?;
        Ok(view)
    }

    pub async fn market_overview(&self,subject:&Subject)->Result<MarketOverview,StorageError>{
        self.market_overview_with(subject,OVERVIEW_SQL).await
    }

    async fn market_overview_with(&self,subject:&Subject,sql:&str)->Result<MarketOverview,StorageError>{
        let mut tx=self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY").execute(&mut *tx).await?;
        let me=actor(&mut tx,subject,false).await?;
        let at=now(&mut tx).await?;
        let region:String=sqlx::query_scalar("SELECT region FROM dao.characters WHERE id=$1")
            .bind(me).fetch_one(&mut *tx).await?;
        let view=market_overview_tx(&mut tx,me,at,&region,sql).await?;
        tx.commit().await?;
        Ok(view)
    }

    /// Exact pre-optimization SQL, compiled only for controlled A/B.
    #[cfg(feature="perf-reference")]
    pub async fn market_overview_reference(&self,subject:&Subject)->Result<MarketOverview,StorageError>{
        self.market_overview_with(subject,OVERVIEW_REFERENCE).await
    }

    /// One checkout, one repeatable-read snapshot and one clock sample.
    pub async fn market_refresh(&self,subject:&Subject,item:&str)->Result<MarketRefresh,StorageError>{
        if !market::valid_item(item){return Err(StorageError::InvalidCommand);}
        let mut tx=self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY").execute(&mut *tx).await?;
        let (me,at,region,available)=market_account(&mut tx,subject).await?;
        let book=market_book_tx(&mut tx,me,at,&region,available,item).await?;
        let overview=market_overview_tx(&mut tx,me,at,&region,OVERVIEW_SQL).await?;
        let warehouse=inventory::inventory_view_tx(&mut tx,me,at,0).await?;
        let trades=market_trades_tx(&mut tx,me).await?;
        let delivery=shipments_tx(&mut tx,me).await?;
        tx.commit().await?;
        Ok(MarketRefresh{book,warehouse,overview,trades,delivery})
    }

    pub async fn market_trades(&self,subject:&Subject)->Result<Vec<TradeView>,StorageError>{
        let mut tx=self.pool.begin().await?;
        let me=actor(&mut tx,subject,false).await?;
        let view=market_trades_tx(&mut tx,me).await?;
        tx.commit().await?;
        Ok(view)
    }
}

impl Storage {
    /// Bounded, restart-safe maintenance. All instances use the same lock;
    /// a busy market is skipped, rather than queued behind another worker.
    pub async fn market_maintenance(&self)->Result<(usize,usize),StorageError>{
        Ok(self.market_maintenance_with_lock(false).await?.unwrap_or((0,0)))
    }

    #[cfg(feature="perf-reference")]
    pub async fn market_maintenance_perf_wait(&self)->Result<(usize,usize),StorageError>{
        Ok(self.market_maintenance_with_lock(true).await?.unwrap_or((0,0)))
    }

    // None means lock not acquired, distinct from an empty successful batch.
    pub(super) async fn market_maintenance_with_lock(&self,wait:bool)->Result<Option<(usize,usize)>,StorageError>{
        let mut tx=self.pool.begin().await?;
        let locked=background_lock(&mut tx,wait).await?;
        if !locked{tx.rollback().await?;return Ok(None);}
        let at=now(&mut tx).await?;
        let expired=sqlx::query_as::<_,Order>(&format!(
            "SELECT {COLS} FROM dao.market_orders WHERE status='open' AND expires_at<=$1 ORDER BY expires_at,id LIMIT 32"))
            .bind(at).fetch_all(&mut *tx).await?;
        for o in &expired{
            sqlx::query("SELECT id FROM dao.characters WHERE id=$1 FOR UPDATE")
                .bind(o.owner_id).fetch_one(&mut *tx).await?;
            cancel(&mut tx,o,at).await?;
        }
        let due=sqlx::query_as::<_,(i64,i64,i64,i32,i64)>(
            "SELECT trade_id,buyer_id,batch_id,quantity,arrival_at FROM dao.shipments
             WHERE status='pending' AND arrival_at<=$1 ORDER BY arrival_at,trade_id LIMIT 32"
        ).bind(at).fetch_all(&mut *tx).await?;
        for &(trade,buyer,batch,quantity,arrival) in &due{
            sqlx::query("SELECT id FROM dao.characters WHERE id=$1 FOR UPDATE")
                .bind(buyer).fetch_one(&mut *tx).await?;
            let (item,units,spoiled)=sqlx::query_as::<_,(String,i32,bool)>(
                "SELECT item_code,quantity,COALESCE(expires_at<=to_timestamp($3::bigint),false)
                 FROM dao.inventory_batches WHERE id=$1 AND character_id=$2 AND available_at=$3 FOR UPDATE"
            ).bind(batch).bind(buyer).bind(arrival).fetch_optional(&mut *tx).await?.ok_or(StorageError::MarketInvariant)?;
            if units!=quantity{return Err(StorageError::MarketInvariant);}
            if spoiled{
                inventory::remove(&mut tx,buyer,batch,&item,units,units,
                    Journal{kind:"spoilage",reference:&format!("shipment:{trade}"),at}).await?;
            }else{
                sqlx::query("UPDATE dao.inventory_batches SET available_at=NULL WHERE id=$1")
                    .bind(batch).execute(&mut *tx).await?;
            }
            sqlx::query("UPDATE dao.shipments SET status=$2,settled_at=$3 WHERE trade_id=$1")
                .bind(trade).bind(if spoiled{"spoiled"}else{"delivered"}).bind(at).execute(&mut *tx).await?;
            super::carrier::settle(&mut tx,trade,!spoiled,at).await?;
        }
        tx.commit().await?;
        Ok(Some((expired.len(),due.len())))
    }

    pub async fn shipments(&self,subject:&Subject)->Result<Vec<ShipmentView>,StorageError>{
        let mut tx=self.pool.begin().await?;
        let me=actor(&mut tx,subject,false).await?;
        let view=shipments_tx(&mut tx,me).await?;
        tx.commit().await?;
        Ok(view)
    }
}

async fn market_account(tx:&mut Tx<'_>,subject:&Subject)->Result<(i64,i64,String,i64),StorageError>{
    let me=actor(tx,subject,false).await?;
    let at=now(tx).await?;
    let (region,available_minor)=sqlx::query_as::<_,(String,i64)>(
        "SELECT c.region,w.balance_minor FROM dao.characters c JOIN dao.wallets w ON w.character_id=c.id WHERE c.id=$1"
    ).bind(me).fetch_one(&mut **tx).await?;
    Ok((me,at,region,available_minor))
}

async fn market_book_tx(tx:&mut Tx<'_>,me:i64,at:i64,region:&str,available_minor:i64,item:&str)->Result<MarketView,StorageError>{
    let reserved_minor:i64=sqlx::query_scalar("SELECT COALESCE(sum(reserved_minor),0)::bigint FROM dao.market_orders WHERE owner_id=$1")
        .bind(me).fetch_one(&mut **tx).await?;
    // Seven lanes in either direction; a fixed-size snapshot per view.
    let quotes=sqlx::query_as::<_,(String,String,i64)>(
        "SELECT r.from_region,r.to_region,d.travel_seconds FROM dao.market_routes r
         CROSS JOIN LATERAL dao.disaster_lane(r.from_region,r.to_region,$2) d
         WHERE r.from_region=$1 OR r.to_region=$1"
    ).bind(region).bind(at).fetch_all(&mut **tx).await?;
    let travel=|o:&Order|{
        let (src,dst)=if o.side=="buy"{(region,o.region.as_str())}else{(o.region.as_str(),region)};
        quotes.iter().find(|(a,b,_)|a.as_str()==src&&b.as_str()==dst).map(|(_,_,t)|*t).unwrap_or(0)
    };
    let mut sides=Vec::new();
    for side in ["buy","sell"]{
        // The displayed world book shows indicative delivery-adjusted
        // limits; the matcher additionally checks lane capacity and lot age.
        let rows=sqlx::query_as::<_,Order>("SELECT o.* FROM dao.market_orders o
          JOIN dao.market_routes r ON
            r.from_region=CASE WHEN o.side='buy' THEN $1 ELSE o.region END
            AND r.to_region=CASE WHEN o.side='buy' THEN o.region ELSE $1 END
          WHERE o.item_code=$2 AND o.side=$3 AND o.status='open' AND o.expires_at>$4
            AND (o.region=$1 OR o.worldwide)
            AND (o.side<>'buy' OR o.limit_minor>r.freight_unit_minor)
          ORDER BY CASE WHEN o.side='buy' THEN -(o.limit_minor-r.freight_unit_minor)
                        ELSE o.limit_minor+r.freight_unit_minor END,o.id LIMIT 100")
            .bind(region).bind(item).bind(side).bind(at).fetch_all(&mut **tx).await?;
        sides.push(rows.into_iter().map(|o|{let t=travel(&o);o.view(me,region,t)}).collect::<Vec<_>>());
    }
    let own=sqlx::query_as::<_,Order>(&format!("SELECT {COLS} FROM dao.market_orders WHERE owner_id=$1 AND status='open' ORDER BY id LIMIT 32"))
        .bind(me).fetch_all(&mut **tx).await?;
    let asks=sides.pop().unwrap_or_default();
    let bids=sides.pop().unwrap_or_default();
    let own_open=own.into_iter().map(|o|{let t=travel(&o);o.view(me,region,t)}).collect();
    Ok(MarketView{server_unix_seconds:at,region:region.into(),available_minor,reserved_minor,bids,asks,own_open})
}

const OVERVIEW_SQL:&str="WITH lanes AS MATERIALIZED(
             SELECT r.from_region,r.to_region,d.freight_unit_minor,d.travel_seconds,
                    GREATEST(0,d.daily_capacity-COALESCE(u.used,0)) AS capacity
             FROM dao.market_routes r CROSS JOIN LATERAL dao.disaster_lane(r.from_region,r.to_region,$3) d
             LEFT JOIN dao.route_usage u ON u.from_region=r.from_region AND u.to_region=r.to_region AND u.day_number=$4
             WHERE r.from_region=$2 OR r.to_region=$2
           ), eligible AS(
             SELECT o.item_code,o.side,o.region,l.capacity,o.remaining,
                    o.limit_minor-l.freight_unit_minor AS price
             FROM dao.market_orders o JOIN lanes l ON l.from_region=$2 AND l.to_region=o.region
             WHERE o.side='buy' AND o.owner_id<>$1 AND o.status='open' AND o.expires_at>$3
               AND (o.region=$2 OR o.worldwide) AND l.capacity>0 AND o.remaining>0
               AND o.limit_minor>l.freight_unit_minor
             UNION ALL
             SELECT o.item_code,o.side,o.region,l.capacity,o.remaining,
                    o.limit_minor+l.freight_unit_minor AS price
             FROM dao.market_orders o JOIN lanes l ON l.from_region=o.region AND l.to_region=$2
             JOIN dao.inventory_batches b ON b.id=o.batch_id AND b.character_id=o.owner_id
             WHERE o.side='sell' AND o.owner_id<>$1 AND o.status='open' AND o.expires_at>$3
               AND (o.region=$2 OR o.worldwide) AND l.capacity>0 AND o.remaining>0
               AND b.available_at IS NULL AND b.reserved_units>=o.remaining
               AND (b.expires_at IS NULL OR b.expires_at>to_timestamp($3::bigint+l.travel_seconds))
           ), per_lane AS(
             SELECT item_code,side,region,LEAST(sum(remaining),capacity)::bigint AS units,
               max(price) AS highest,min(price) AS lowest FROM eligible
             GROUP BY item_code,side,region,capacity
           ), book AS(
             SELECT item_code,
               COALESCE(sum(units) FILTER(WHERE side='buy'),0)::bigint AS bids,
               max(highest) FILTER(WHERE side='buy') AS bid,
               COALESCE(sum(units) FILTER(WHERE side='sell'),0)::bigint AS asks,
               min(lowest) FILTER(WHERE side='sell') AS ask
             FROM per_lane GROUP BY item_code
           ), stock AS(
             SELECT item_code,sum(quantity-reserved_units)::bigint AS units
             FROM dao.inventory_batches WHERE character_id=$1 AND available_at IS NULL
               AND quantity>reserved_units AND (expires_at IS NULL OR expires_at>to_timestamp($3::bigint))
             GROUP BY item_code
           )
           SELECT k.item_code,COALESCE(s.units,0),COALESCE(b.bids,0),b.bid,COALESCE(b.asks,0),b.ask
           FROM unnest($5::text[]) WITH ORDINALITY AS k(item_code,position)
           LEFT JOIN stock s ON s.item_code=k.item_code LEFT JOIN book b ON b.item_code=k.item_code
           ORDER BY k.position";
#[cfg(feature="perf-reference")]
const OVERVIEW_REFERENCE:&str="WITH lanes AS MATERIALIZED(
             SELECT r.from_region,r.to_region,d.freight_unit_minor,d.travel_seconds,
                    GREATEST(0,d.daily_capacity-COALESCE(u.used,0)) AS capacity
             FROM dao.market_routes r CROSS JOIN LATERAL dao.disaster_lane(r.from_region,r.to_region,$3) d
             LEFT JOIN dao.route_usage u ON u.from_region=r.from_region AND u.to_region=r.to_region AND u.day_number=$4
             WHERE r.from_region=$2 OR r.to_region=$2
           ), eligible AS(
             SELECT o.item_code,o.side,o.region,l.capacity,o.remaining,
                    CASE WHEN o.side='buy' THEN o.limit_minor-l.freight_unit_minor
                         ELSE o.limit_minor+l.freight_unit_minor END AS price
             FROM dao.market_orders o JOIN lanes l ON
                l.from_region=CASE WHEN o.side='buy' THEN $2 ELSE o.region END
                AND l.to_region=CASE WHEN o.side='buy' THEN o.region ELSE $2 END
             LEFT JOIN dao.inventory_batches b ON b.id=o.batch_id AND b.character_id=o.owner_id
             WHERE o.owner_id<>$1 AND o.status='open' AND o.expires_at>$3
               AND (o.region=$2 OR o.worldwide) AND l.capacity>0 AND o.remaining>0
               AND ((o.side='buy' AND o.limit_minor>l.freight_unit_minor) OR
                 (o.side='sell' AND b.id IS NOT NULL AND b.available_at IS NULL
                    AND b.reserved_units>=o.remaining AND
                    (b.expires_at IS NULL OR b.expires_at>to_timestamp($3::bigint+l.travel_seconds))))
           ), per_lane AS(
             SELECT item_code,side,region,LEAST(sum(remaining),capacity)::bigint AS units,
               max(price) AS highest,min(price) AS lowest FROM eligible
             GROUP BY item_code,side,region,capacity
           ), book AS(
             SELECT item_code,
               COALESCE(sum(units) FILTER(WHERE side='buy'),0)::bigint AS bids,
               max(highest) FILTER(WHERE side='buy') AS bid,
               COALESCE(sum(units) FILTER(WHERE side='sell'),0)::bigint AS asks,
               min(lowest) FILTER(WHERE side='sell') AS ask
             FROM per_lane GROUP BY item_code
           ), stock AS(
             SELECT item_code,sum(quantity-reserved_units)::bigint AS units
             FROM dao.inventory_batches WHERE character_id=$1 AND available_at IS NULL
               AND quantity>reserved_units AND (expires_at IS NULL OR expires_at>to_timestamp($3::bigint))
             GROUP BY item_code
           )
           SELECT k.item_code,COALESCE(s.units,0),COALESCE(b.bids,0),b.bid,COALESCE(b.asks,0),b.ask
           FROM unnest($5::text[]) WITH ORDINALITY AS k(item_code,position)
           LEFT JOIN stock s ON s.item_code=k.item_code LEFT JOIN book b ON b.item_code=k.item_code
           ORDER BY k.position";

async fn market_overview_tx(tx:&mut Tx<'_>,me:i64,at:i64,region:&str,sql:&str)->Result<MarketOverview,StorageError>{
    let items:Vec<String>=dao_engine::npc::ITEMS.iter().map(|x|x.to_string()).collect();
    let rows=sqlx::query_as::<_,(String,i64,i64,Option<i64>,i64,Option<i64>)>(
      sql
    ).bind(me).bind(region).bind(at).bind(day_number(at)).bind(&items).fetch_all(&mut **tx).await?;
    Ok(MarketOverview{server_unix_seconds:at,region:region.into(),items:rows.into_iter().map(
        |(item_code,stock_units,bid_units,best_bid_minor,ask_units,best_ask_minor)|
         ItemOverview{item_code,stock_units,bid_units,best_bid_minor,ask_units,best_ask_minor}).collect()})
}

async fn market_trades_tx(tx:&mut Tx<'_>,me:i64)->Result<Vec<TradeView>,StorageError>{
    let rows=sqlx::query_as::<_,(i64,String,i32,i64,i64,String,i64,i64,String,String,i64)>(
        "SELECT id,item_code,quantity,price_minor,commission_minor,
         CASE WHEN buyer_id=$1 THEN 'buy' ELSE 'sell' END,occurred_at,freight_minor,seller_region,region,arrival_at
         FROM dao.market_trades WHERE buyer_id=$1 OR seller_id=$1 ORDER BY id DESC LIMIT 100"
    ).bind(me).fetch_all(&mut **tx).await?;
    Ok(rows.into_iter().map(|(trade_id,item_code,quantity,price_minor,commission_minor,side,occurred_at,freight_minor,seller_region,buyer_region,arrival_at)|
        TradeView{trade_id,item_code,quantity,price_minor,commission_minor,side,occurred_at,freight_minor,seller_region,buyer_region,arrival_at}).collect())
}

async fn shipments_tx(tx:&mut Tx<'_>,me:i64)->Result<Vec<ShipmentView>,StorageError>{
    let rows=sqlx::query_as::<_,(i64,String,String,String,i32,i64,String)>(
        "SELECT s.trade_id,t.item_code,s.from_region,s.to_region,s.quantity,s.arrival_at,s.status
         FROM dao.shipments s JOIN dao.market_trades t ON t.id=s.trade_id
         WHERE s.buyer_id=$1 ORDER BY (s.status='pending') DESC,s.trade_id DESC LIMIT 100"
    ).bind(me).fetch_all(&mut **tx).await?;
    Ok(rows.into_iter().map(|(trade_id,item_code,from_region,to_region,quantity,arrival_at,status)|
        ShipmentView{trade_id,item_code,from_region,to_region,quantity,arrival_at,status}).collect())
}

/// Caller owns the character lock; market calls also own the market advisory lock.
pub(super) async fn market_command_locked(tx:&mut Tx<'_>,me:i64,cmd:&MarketCommand,at:i64)->Result<MarketReceipt,StorageError>{
        if !valid_request_id(&cmd.request_id){return Err(StorageError::InvalidCommand);}
        let key=action_key(&cmd.action)?;
        let previous=sqlx::query_as::<_,(String,i64,String,i32,i32,i64)>(
            "SELECT action_key,order_id,action,trades,filled_units,occurred_at FROM dao.market_commands
             WHERE owner_id=$1 AND request_id=$2"
        ).bind(me).bind(&cmd.request_id).fetch_optional(&mut **tx).await?;
        if let Some((old,id,action,trades,filled_units,occurred_at))=previous{
            if old!=key{return Err(StorageError::RequestConflict);}
            return Ok(MarketReceipt{request_id:cmd.request_id.clone(),order_id:id,action,trades,filled_units,occurred_at});
        }
        let (id,action,trades,filled_units)=match &cmd.action{
            MarketAction::Buy{..}|MarketAction::Sell{..}=>{
                let region:String=sqlx::query_scalar("SELECT region FROM dao.characters WHERE id=$1")
                    .bind(me).fetch_one(&mut **tx).await?;
                let id=create_order(tx,me,&region,&cmd.action,at).await?;
                let (trades,units)=execute_book(tx,id,at).await?;
                (id,if matches!(&cmd.action,MarketAction::Buy{..}){"buy"}else{"sell"},trades,units)
            }
            MarketAction::Cancel{order_id}|MarketAction::Match{order_id}=>{
                let o=order(tx,*order_id).await?;
                if o.owner_id!=me{return Err(StorageError::OrderMissing);}
                if o.status!="open"{return Err(StorageError::OrderClosed);}
                if matches!(&cmd.action,MarketAction::Cancel{..}){
                    cancel(tx,&o,at).await?;
                    (o.id,"cancel",0,0)
                }else{
                    if o.expires_at<=at{return Err(StorageError::OrderExpired);}
                    let (trades,units)=execute_book(tx,o.id,at).await?;
                    (o.id,"match",trades,units)
                }
            }
        };
        sqlx::query("INSERT INTO dao.market_commands(owner_id,request_id,action_key,order_id,action,trades,filled_units,occurred_at)
                     VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(me).bind(&cmd.request_id).bind(key).bind(id).bind(action).bind(trades).bind(filled_units).bind(at)
            .execute(&mut **tx).await?;
        Ok(MarketReceipt{request_id:cmd.request_id.clone(),order_id:id,action:action.into(),
            trades,filled_units,occurred_at:at})
}


#[cfg(all(test,feature="perf-reference"))]
mod background_lock_tests{
    use super::*;
    use sqlx::postgres::PgPoolOptions;
    use std::time::{Duration,Instant};

    #[tokio::test]
    #[ignore="explicit disposable PostgreSQL performance fixture only"]
    async fn bounded_background_lock_timeout_and_reuse(){
        let url=std::env::var("DAO_PLAYTEST_DATABASE_URL").unwrap();
        let pool=PgPoolOptions::new().max_connections(1).connect(&url).await.unwrap();
        let holder=PgPoolOptions::new().max_connections(1).connect(&url).await.unwrap();
        let db:String=sqlx::query_scalar("SELECT current_database()").fetch_one(&pool).await.unwrap();
        assert_eq!(db,"dao_playtest_test");
        let initial:String=sqlx::query_scalar("SHOW lock_timeout").fetch_one(&pool).await.unwrap();
        let mut held=holder.begin().await.unwrap();
        sqlx::query("SELECT pg_advisory_xact_lock(3419325)").execute(&mut *held).await.unwrap();
        let mut tx=pool.begin().await.unwrap();
        let started=Instant::now();
        let acquired=tokio::time::timeout(Duration::from_secs(5),background_lock(&mut tx,true))
            .await.expect("advisory lock wait must be bounded").unwrap();
        assert!(!acquired);
        println!("BACKGROUND_LOCK_TIMEOUT elapsed_ms={}",started.elapsed().as_millis());
        tx.rollback().await.unwrap();
        assert_eq!(sqlx::query_scalar::<_,i32>("SELECT 1").fetch_one(&pool).await.unwrap(),1);
        assert_eq!(sqlx::query_scalar::<_,String>("SHOW lock_timeout").fetch_one(&pool).await.unwrap(),initial);
        held.rollback().await.unwrap();
        let mut tx=pool.begin().await.unwrap();
        sqlx::query("SET LOCAL lock_timeout = '2s'").execute(&mut *tx).await.unwrap();
        let previous:String=sqlx::query_scalar("SHOW lock_timeout").fetch_one(&mut *tx).await.unwrap();
        assert!(background_lock(&mut tx,true).await.unwrap());
        assert_eq!(sqlx::query_scalar::<_,String>("SHOW lock_timeout").fetch_one(&mut *tx).await.unwrap(),previous);
        let mut probe=holder.begin().await.unwrap();
        assert!(!sqlx::query_scalar::<_,bool>("SELECT pg_try_advisory_xact_lock(3419325)")
            .fetch_one(&mut *probe).await.unwrap());
        tx.commit().await.unwrap();
        assert!(sqlx::query_scalar::<_,bool>("SELECT pg_try_advisory_xact_lock(3419325)")
            .fetch_one(&mut *probe).await.unwrap());
        probe.rollback().await.unwrap();
        assert_eq!(sqlx::query_scalar::<_,String>("SHOW lock_timeout").fetch_one(&pool).await.unwrap(),initial);
        println!("BACKGROUND_LOCK_COMPLETE timeout_rollback=ok setting_restore=ok reuse=ok transaction_scope=ok");
    }
}
