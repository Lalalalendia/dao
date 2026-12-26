use dao_contracts::{
    inventory::{InventoryAction,InventoryCommand},
    market::{MarketAction,MarketCommand,MarketReceipt},
    Subject,
};
use dao_storage::{Storage,StorageError};
use dao_engine::{market,REGIONS};
use sqlx::PgPool;
use std::time::{SystemTime,UNIX_EPOCH};

fn buy(key:&str,code:&str,quantity:i32,limit_minor:i64)->MarketCommand {
    MarketCommand{request_id:key.into(),action:MarketAction::Buy{item_code:code.into(),quantity,limit_minor}}
}
fn sell(key:&str,batch_id:i64,quantity:i32,limit_minor:i64)->MarketCommand {
    MarketCommand{request_id:key.into(),action:MarketAction::Sell{batch_id,quantity,limit_minor}}
}
fn cancel(key:&str,id:i64)->MarketCommand{
    MarketCommand{request_id:key.into(),action:MarketAction::Cancel{order_id:id}}
}
async fn issue(s:&Storage,a:&Subject,c:MarketCommand)->MarketReceipt{
    s.market_command(a,&c).await.unwrap()
}
async fn lot(s:&Storage,a:&Subject,item:&str)->i64 {
    s.inventory(a,0).await.unwrap().batches.into_iter().find(|b|b.item_code==item).unwrap().batch_id
}
async fn stock(s:&Storage,a:&Subject,item:&str)->(i64,i64,i64,i64){
    s.inventory(a,0).await.unwrap().stock.into_iter().find(|x|x.item_code==item)
        .map(|x|(x.usable_units,x.reserved_units,x.transit_units,x.expired_units)).unwrap_or_default()
}
async fn balance(s:&Storage,a:&Subject)->i64{
    s.character(a).await.unwrap().unwrap().balance_minor
}
async fn clock(pool:&PgPool)->i64{
    sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp()))::bigint")
        .fetch_one(pool).await.unwrap()
}
/// Test-only move due times. The trade history remains unchanged; the
/// fixture emulates the clock passing/delays without a client time API.
async fn due(pool:&PgPool,trade:i64,batch:i64){
    let t=clock(pool).await-1;
    let mut tx=pool.begin().await.unwrap();
    sqlx::query("UPDATE dao.shipments SET departed_at=$2-21600,arrival_at=$2 WHERE trade_id=$1")
        .bind(trade).bind(t).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE dao.inventory_batches SET available_at=$2 WHERE id=$1")
        .bind(batch).bind(t).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}
async fn audit(pool:&PgPool){
    let total:i64=sqlx::query_scalar(
        "SELECT (starter_reserve_minor+market_treasury_minor+
        (SELECT COALESCE(sum(balance_minor),0) FROM dao.wallets)+
        (SELECT COALESCE(sum(reserved_minor),0) FROM dao.market_orders))::bigint FROM dao.world WHERE id=1"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(total,10_000_000);
    let cash_bad:i64=sqlx::query_scalar(
        "SELECT count(*) FROM dao.market_trades t JOIN dao.market_cash_events e ON e.trade_id=t.id
         WHERE e.treasury_delta<>t.commission_minor+t.freight_minor OR
         e.seller_wallet_delta<>t.price_minor*t.quantity-t.commission_minor"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(cash_bad,0);
    let goods_bad:i64=sqlx::query_scalar(
        "WITH m AS (SELECT batch_id,character_id,item_code,sum(delta) AS q FROM dao.inventory_movements
        GROUP BY batch_id,character_id,item_code)
        SELECT count(*) FROM m FULL JOIN dao.inventory_batches b
        ON b.id=m.batch_id AND b.character_id=m.character_id AND b.item_code=m.item_code
        WHERE COALESCE(m.q,0)<>COALESCE(b.quantity,0)"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(goods_bad,0);
    let pending_bad:i64=sqlx::query_scalar(
        "SELECT count(*) FROM dao.shipments s FULL JOIN dao.inventory_batches b
        ON s.batch_id=b.id AND s.status='pending' AND b.available_at IS NOT NULL
        WHERE (s.status='pending' OR b.available_at IS NOT NULL) AND
        (s.trade_id IS NULL OR b.id IS NULL OR s.arrival_at<>b.available_at OR s.buyer_id<>b.character_id OR s.quantity<>b.quantity)"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(pending_bad,0);
    let held_bad:i64=sqlx::query_scalar(
        "WITH h AS (SELECT batch_id,owner_id,sum(remaining) AS units FROM dao.market_orders
        WHERE status='open' AND side='sell' GROUP BY batch_id,owner_id)
        SELECT count(*) FROM h FULL JOIN dao.inventory_batches b ON h.batch_id=b.id AND h.owner_id=b.character_id
        WHERE COALESCE(h.units,0)<>COALESCE(b.reserved_units,0)"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(held_bad,0);
}

#[tokio::test]
#[ignore = "requires dedicated disposable DAO_TEST_DATABASE_URL (dao_test)"]
async fn global_market_transport_capacity_and_restart(){
    let url=std::env::var("DAO_TEST_DATABASE_URL").unwrap();
    let pool=PgPool::connect(&url).await.unwrap();
    let db:String=sqlx::query_scalar("SELECT current_database()").fetch_one(&pool).await.unwrap();
    assert_eq!(db,"dao_test");
    let store=Storage::connect(&url).await.unwrap();
    let routes=sqlx::query_as::<_,(String,String,i64,i64,i32)>(
        "SELECT from_region,to_region,freight_unit_minor,travel_seconds,daily_capacity FROM dao.market_routes"
    ).fetch_all(&pool).await.unwrap();
    assert_eq!(routes.len(),REGIONS.len()*REGIONS.len());
    for (from,to,fee,time,cap) in routes{
        let r=market::route(&from,&to).unwrap();
        assert_eq!((fee,time,cap),(r.freight_unit_minor,r.travel_seconds,r.daily_capacity));
    }
    let serial=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let a=Subject::verified_external("logtest",&format!("{serial}-north")).unwrap();
    let b=Subject::verified_external("logtest",&format!("{serial}-plains")).unwrap();
    let av=store.provision(&a).await.unwrap();
    let bv=store.provision(&b).await.unwrap();
    // Fixture-only relocation to an unoccupied north starter estate.
    let mut tx=pool.begin().await.unwrap();
    sqlx::query("UPDATE dao.world_tiles SET starter_owner_id=NULL WHERE starter_owner_id=$1")
        .bind(av.character_id).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE dao.characters SET region='north' WHERE id=$1")
        .bind(av.character_id).execute(&mut *tx).await.unwrap();
    let n=sqlx::query("UPDATE dao.world_tiles SET starter_owner_id=$1 WHERE (x,y)=
        (SELECT x,y FROM dao.world_tiles WHERE region='north' AND land_kind='starter'
         AND starter_owner_id IS NULL ORDER BY y,x LIMIT 1)")
        .bind(av.character_id).execute(&mut *tx).await.unwrap().rows_affected();
    assert_eq!(n,1);
    tx.commit().await.unwrap();

    let rice=lot(&store,&a,"rice").await;
    let ask=issue(&store,&a,sell("logistics-rice-ask-0001",rice,3,200)).await;
    let view=store.market(&b,"rice").await.unwrap();
    let quote=view.asks.iter().find(|o|o.order_id==ask.order_id).unwrap();
    assert_eq!((quote.effective_limit_minor,quote.freight_unit_minor,quote.travel_seconds),(210,10,21600));
    let overview=store.market_overview(&b).await.unwrap();
    assert_eq!(overview.items.len(),12);
    let r=overview.items.iter().find(|x|x.item_code=="rice").unwrap();
    assert_eq!((r.stock_units,r.bid_units,r.ask_units,r.best_ask_minor),(8,0,3,Some(210)));
    let own=store.market_overview(&a).await.unwrap().items.into_iter().find(|x|x.item_code=="rice").unwrap();
    assert_eq!((own.stock_units,own.ask_units,own.best_ask_minor),(5,0,None));

    let low=issue(&store,&b,buy("logistics-low-bid-0001","rice",3,209)).await;
    assert_eq!(low.filled_units,0);
    let bid=store.market_overview(&a).await.unwrap().items.into_iter().find(|x|x.item_code=="rice").unwrap();
    assert_eq!((bid.bid_units,bid.best_bid_minor),(3,Some(199)));
    let own=store.market_overview(&b).await.unwrap().items.into_iter().find(|x|x.item_code=="rice").unwrap();
    assert_eq!((own.bid_units,own.best_bid_minor),(0,None));
    issue(&store,&b,cancel("logistics-low-cancel-01",low.order_id)).await;
    let cmd=buy("logistics-rice-buy-0001","rice",3,250);
    let receipt=issue(&store,&b,cmd.clone()).await;
    assert_eq!((receipt.trades,receipt.filled_units),(1,3));
    assert_eq!(balance(&store,&b).await,9370);
    assert_eq!(balance(&store,&a).await,10570);
    assert_eq!(stock(&store,&b,"rice").await,(8,0,3,0));
    let trade=store.market_trades(&b).await.unwrap().remove(0);
    assert_eq!((trade.price_minor,trade.commission_minor,trade.freight_minor),(200,30,30));
    assert_eq!(trade.arrival_at-trade.occurred_at,21600);
    let shipment=store.shipments(&b).await.unwrap().remove(0);
    assert_eq!((shipment.trade_id,shipment.quantity,shipment.status.as_str()),(trade.trade_id,3,"pending"));
    assert!(store.shipments(&a).await.unwrap().is_empty());
    let batch:i64=sqlx::query_scalar("SELECT batch_id FROM dao.shipments WHERE trade_id=$1")
        .bind(trade.trade_id).fetch_one(&pool).await.unwrap();
    let exact_age:bool=sqlx::query_scalar(
        "SELECT a.created_at=b.created_at AND a.expires_at IS NOT DISTINCT FROM b.expires_at AND a.origin=b.origin
        FROM dao.inventory_batches a,dao.inventory_batches b WHERE a.id=$1 AND b.id=$2"
    ).bind(rice).bind(batch).fetch_one(&pool).await.unwrap();
    assert!(exact_age);
    assert!(matches!(store.market_command(&b,&sell("logistics-transit-sale-1",batch,1,100)).await,
        Err(StorageError::InsufficientStock)));
    let craft=InventoryCommand{request_id:"logistics-transit-craft".into(),action:InventoryAction::MakeSeeds{crop:"rice".into(),runs:2}};
    assert!(matches!(store.inventory_command(&b,&craft).await,Err(StorageError::InsufficientStock)));
    assert_eq!(store.farm(&b).await.unwrap().stock.iter().find(|x|x.item_code=="rice").unwrap().quantity,8);
    assert_eq!(store.farm(&b).await.unwrap().labor_used,0);
    store.market_maintenance().await.unwrap();
    assert_eq!(stock(&store,&b,"rice").await,(8,0,3,0));
    audit(&pool).await;

    // Run multiple workers after a restart. Only one can release the lot.
    due(&pool,trade.trade_id,batch).await;
    let restart=Storage::connect(&url).await.unwrap();
    let mut tasks=Vec::new();
    for _ in 0..8{
        let s=restart.clone();
        tasks.push(tokio::spawn(async move{s.market_maintenance().await.unwrap()}));
    }
    let mut delivered=0;
    for t in tasks{delivered+=t.await.unwrap().1;}
    assert_eq!(delivered,1);
    assert_eq!(stock(&restart,&b,"rice").await,(11,0,0,0));
    assert_eq!(restart.shipments(&b).await.unwrap()[0].status,"delivered");
    assert_eq!(restart.market_command(&b,&cmd).await.unwrap(),receipt);

    // Explicit, journaled stock fixture for the route saturation test.
    let large:i64=sqlx::query_scalar(
        "WITH b AS (
          INSERT INTO dao.inventory_batches(character_id,item_code,quantity,expires_at,origin)
          VALUES($1,'rice',210,now()+interval '14 days','logistics_fixture') RETURNING id,character_id,item_code,quantity
        ), m AS (
          INSERT INTO dao.inventory_movements(character_id,batch_id,item_code,delta,kind,operation_id,occurred_at)
          SELECT character_id,id,item_code,quantity,'opening','logistics-fixture',
           floor(extract(epoch FROM clock_timestamp()))::bigint FROM b RETURNING batch_id
        ) SELECT batch_id FROM m"
    ).bind(av.character_id).fetch_one(&pool).await.unwrap();
    let big=issue(&restart,&a,sell("logistics-cap-ask-0001",large,205,20)).await;
    let demand=issue(&restart,&b,buy("logistics-cap-buy-0001","rice",205,30)).await;
    assert_eq!(demand.filled_units,197);
    let active=restart.market(&b,"rice").await.unwrap();
    assert_eq!(active.reserved_minor,240);
    let no_capacity=issue(&restart,&b,MarketCommand{
        request_id:"logistics-cap-match-001".into(),action:MarketAction::Match{order_id:demand.order_id}
    }).await;
    assert_eq!(no_capacity.filled_units,0);
    let used:i32=sqlx::query_scalar("SELECT used FROM dao.route_usage WHERE from_region='north' AND to_region='plains' AND day_number=$1")
        .bind(clock(&pool).await/86400).fetch_one(&pool).await.unwrap();
    assert_eq!(used,200);
    let a_book=restart.market_overview(&a).await.unwrap().items.into_iter().find(|x|x.item_code=="rice").unwrap();
    let b_book=restart.market_overview(&b).await.unwrap().items.into_iter().find(|x|x.item_code=="rice").unwrap();
    assert_eq!((a_book.bid_units,a_book.best_bid_minor,b_book.ask_units,b_book.best_ask_minor),(0,None,0,None));
    issue(&restart,&b,cancel("logistics-cap-buy-cancel",demand.order_id)).await;
    issue(&restart,&a,cancel("logistics-cap-ask-cancel",big.order_id)).await;
    audit(&pool).await;

    // The opposite lane is independent. A lot that cannot survive even
    // the six-hour trip must never be sold remotely.
    let herb=lot(&restart,&b,"herb").await;
    sqlx::query("UPDATE dao.inventory_batches SET expires_at=now()+interval '1 hour' WHERE id=$1")
        .bind(herb).execute(&pool).await.unwrap();
    let old=issue(&restart,&b,sell("logistics-shortlife-ask1",herb,1,100)).await;
    let r=restart.market_overview(&a).await.unwrap().items.into_iter().find(|x|x.item_code=="herb").unwrap();
    assert_eq!((r.ask_units,r.best_ask_minor),(0,None));
    let buyer=issue(&restart,&a,buy("logistics-shortlife-bid1","herb",1,150)).await;
    assert_eq!(buyer.filled_units,0);
    issue(&restart,&a,cancel("logistics-shortlife-bcan",buyer.order_id)).await;
    issue(&restart,&b,cancel("logistics-shortlife-scan",old.order_id)).await;

    // A later disruption can spoil an already dispatched lot. Here it is
    // simulated by shortening the lot expiry in the disposable fixture.
    let wheat=lot(&restart,&b,"wheat").await;
    issue(&restart,&b,sell("logistics-wheat-ask-001",wheat,1,100)).await;
    let r=issue(&restart,&a,buy("logistics-wheat-buy-001","wheat",1,150)).await;
    assert_eq!(r.filled_units,1);
    let t=restart.market_trades(&a).await.unwrap().remove(0);
    let lost:i64=sqlx::query_scalar("SELECT batch_id FROM dao.shipments WHERE trade_id=$1")
        .bind(t.trade_id).fetch_one(&pool).await.unwrap();
    sqlx::query("UPDATE dao.inventory_batches SET created_at=now()-interval '2 days',expires_at=now()-interval '1 day' WHERE id=$1")
        .bind(lost).execute(&pool).await.unwrap();
    let discard=InventoryCommand{request_id:"logistics-transit-discard".into(),action:InventoryAction::DiscardExpired};
    assert_eq!(restart.inventory_command(&a,&discard).await.unwrap().discarded_units,0);
    due(&pool,t.trade_id,lost).await;
    assert_eq!(restart.market_maintenance().await.unwrap().1,1);
    assert_eq!(restart.shipments(&a).await.unwrap()[0].status,"spoiled");
    let loss:i64=sqlx::query_scalar("SELECT COALESCE(sum(delta),0) FROM dao.inventory_movements
        WHERE operation_id=$1 AND kind='spoilage'")
        .bind(format!("shipment:{}",t.trade_id)).fetch_one(&pool).await.unwrap();
    assert_eq!(loss,-1);

    // Background cancellation releases an expired bid and sale exactly once.
    let before=balance(&restart,&a).await;
    let exp_bid=issue(&restart,&a,buy("logistics-expired-bid-01","wood",1,50)).await;
    let exp_ask=issue(&restart,&b,sell("logistics-expired-ask-01",lot(&restart,&b,"wood").await,1,100)).await;
    sqlx::query("UPDATE dao.market_orders SET created_at=created_at-172800,expires_at=created_at-86400 WHERE id IN ($1,$2)")
        .bind(exp_bid.order_id).bind(exp_ask.order_id).execute(&pool).await.unwrap();
    let a_book=restart.market_overview(&a).await.unwrap().items.into_iter().find(|x|x.item_code=="wood").unwrap();
    let b_book=restart.market_overview(&b).await.unwrap().items.into_iter().find(|x|x.item_code=="wood").unwrap();
    assert_eq!((a_book.ask_units,b_book.bid_units),(0,0));
    assert_eq!(restart.market_maintenance().await.unwrap().0,2);
    assert_eq!(restart.market_maintenance().await.unwrap().0,0);
    assert_eq!(balance(&restart,&a).await,before);
    assert_eq!(stock(&restart,&b,"wood").await,(3,0,0,0));
    audit(&pool).await;
    assert_eq!(restart.character(&b).await.unwrap().unwrap().character_id,bv.character_id);
}
