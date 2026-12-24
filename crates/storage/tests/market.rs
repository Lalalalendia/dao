use dao_contracts::{
    inventory::{InventoryAction,InventoryCommand},
    market::{MarketAction,MarketCommand,MarketReceipt},
    Subject,
};
use dao_storage::{Storage,StorageError};
use sqlx::PgPool;
use std::time::{SystemTime,UNIX_EPOCH};

fn command(key:&str,action:MarketAction)->MarketCommand {
    MarketCommand{request_id:key.into(),action}
}
fn buy(key:&str,item:&str,quantity:i32,limit_minor:i64)->MarketCommand{
    command(key,MarketAction::Buy{item_code:item.into(),quantity,limit_minor})
}
fn sell(key:&str,batch_id:i64,quantity:i32,limit_minor:i64)->MarketCommand{
    command(key,MarketAction::Sell{batch_id,quantity,limit_minor})
}
fn cancel(key:&str,order_id:i64)->MarketCommand{
    command(key,MarketAction::Cancel{order_id})
}
async fn issue(s:&Storage,a:&Subject,c:MarketCommand)->MarketReceipt{
    s.market_command(a,&c).await.unwrap()
}
async fn lot(s:&Storage,a:&Subject,item:&str)->i64{
    s.inventory(a,0).await.unwrap().batches.into_iter()
        .find(|b|b.item_code==item).unwrap().batch_id
}
async fn amounts(s:&Storage,a:&Subject,item:&str)->(i64,i64,i64){
    s.inventory(a,0).await.unwrap().stock.into_iter().find(|x|x.item_code==item)
        .map(|x|(x.usable_units,x.reserved_units,x.expired_units)).unwrap_or((0,0,0))
}
async fn balance(s:&Storage,a:&Subject)->i64{
    s.character(a).await.unwrap().unwrap().balance_minor
}
async fn reconcile(pool:&PgPool){
    let money:i64=sqlx::query_scalar(
        "SELECT (starter_reserve_minor+market_treasury_minor+
         (SELECT COALESCE(sum(balance_minor),0) FROM dao.wallets)+
         (SELECT COALESCE(sum(reserved_minor),0) FROM dao.market_orders))::bigint
         FROM dao.world WHERE id=1"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(money,10_000_000);
    let cash_bad:i64=sqlx::query_scalar(
        "WITH legs AS (
          SELECT buyer_id AS id,buyer_wallet_delta AS delta FROM dao.market_cash_events
          UNION ALL SELECT seller_id,seller_wallet_delta FROM dao.market_cash_events WHERE seller_id IS NOT NULL
         ), total AS (SELECT id,sum(delta) AS delta FROM legs GROUP BY id)
         SELECT count(*) FROM dao.wallets w LEFT JOIN total t ON t.id=w.character_id
         JOIN dao.ledger l ON l.character_id=w.character_id AND l.kind='starter_grant'
         WHERE w.balance_minor<>l.amount_minor+COALESCE(t.delta,0)"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(cash_bad,0);
    let escrow_bad:i64=sqlx::query_scalar(
        "SELECT count(*) FROM dao.market_orders o WHERE reserved_minor<>
          (SELECT COALESCE(sum(e.escrow_delta),0) FROM dao.market_cash_events e WHERE e.order_id=o.id)"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(escrow_bad,0);
    let treasury_bad:bool=sqlx::query_scalar(
        "SELECT market_treasury_minor<>(SELECT COALESCE(sum(treasury_delta),0) FROM dao.market_cash_events)
         FROM dao.world WHERE id=1"
    ).fetch_one(pool).await.unwrap();
    assert!(!treasury_bad);
    let goods_bad:i64=sqlx::query_scalar(
        "WITH m AS (SELECT batch_id,character_id,item_code,sum(delta) AS q FROM dao.inventory_movements
          GROUP BY batch_id,character_id,item_code)
         SELECT count(*) FROM m FULL JOIN dao.inventory_batches b
         ON b.id=m.batch_id AND b.character_id=m.character_id AND b.item_code=m.item_code
         WHERE COALESCE(m.q,0)<>COALESCE(b.quantity,0)"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(goods_bad,0);
    let held_bad:i64=sqlx::query_scalar(
        "WITH held AS (SELECT batch_id,owner_id,sum(remaining) AS units FROM dao.market_orders
           WHERE side='sell' AND status='open' GROUP BY batch_id,owner_id)
         SELECT count(*) FROM held h FULL JOIN dao.inventory_batches b
         ON b.id=h.batch_id AND b.character_id=h.owner_id
         WHERE COALESCE(h.units,0)<>COALESCE(b.reserved_units,0)"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(held_bad,0);
    let trade_bad:i64=sqlx::query_scalar(
        "SELECT count(*) FROM dao.market_trades t WHERE t.received_batch_id IS NULL
         OR (SELECT COALESCE(sum(delta),0) FROM dao.inventory_movements
             WHERE operation_id='trade:'||t.id AND kind IN ('market_in','market_out'))<>0
         OR NOT EXISTS (SELECT 1 FROM dao.market_cash_events e WHERE e.trade_id=t.id)"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(trade_bad,0);
}

#[tokio::test]
#[ignore = "requires dedicated disposable DAO_TEST_DATABASE_URL (dao_test)"]
async fn escrow_matching_replay_expiry_and_conservation(){
    let url=std::env::var("DAO_TEST_DATABASE_URL").unwrap();
    let pool=PgPool::connect(&url).await.unwrap();
    let db:String=sqlx::query_scalar("SELECT current_database()").fetch_one(&pool).await.unwrap();
    assert_eq!(db,"dao_test");
    let store=Storage::connect(&url).await.unwrap();
    let serial=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let a=Subject::verified_external("markettest",&format!("{serial}-seller")).unwrap();
    let b=Subject::verified_external("markettest",&format!("{serial}-buyer")).unwrap();
    let c=Subject::verified_external("markettest",&format!("{serial}-third")).unwrap();
    let d=Subject::verified_external("markettest",&format!("{serial}-remote")).unwrap();
    let av=store.provision(&a).await.unwrap();
    let bv=store.provision(&b).await.unwrap();
    store.provision(&c).await.unwrap();
    let dv=store.provision(&d).await.unwrap();
    // Relocate this test fixture only, keeping character/parcel region FK valid.
    let mut tx=pool.begin().await.unwrap();
    sqlx::query("UPDATE dao.world_tiles SET starter_owner_id=NULL WHERE starter_owner_id=$1")
        .bind(dv.character_id).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE dao.characters SET region='north' WHERE id=$1")
        .bind(dv.character_id).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE dao.world_tiles SET starter_owner_id=$1 WHERE x=0 AND y=0")
        .bind(dv.character_id).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(store.market(&d,"rice").await.unwrap().region,"north");
    let src=lot(&store,&a,"rice").await;
    let original=store.inventory(&a,0).await.unwrap().batches.into_iter().find(|x|x.batch_id==src).unwrap();

    // Reserve five units; neither farm nor seed production may spend them.
    let sc=sell("market-sell-rice-000001",src,5,200);
    let mut tasks=Vec::new();
    for _ in 0..8{
        let s=store.clone();let who=a.clone();let cmd=sc.clone();
        tasks.push(tokio::spawn(async move{s.market_command(&who,&cmd).await.unwrap()}));
    }
    let ask=tasks.remove(0).await.unwrap();
    for t in tasks{assert_eq!(t.await.unwrap(),ask);}
    assert_eq!((ask.trades,ask.filled_units),(0,0));
    assert_eq!(amounts(&store,&a,"rice").await,(3,5,0));
    assert_eq!(store.farm(&a).await.unwrap().stock.into_iter().find(|x|x.item_code=="rice").unwrap().quantity,3);
    let craft=InventoryCommand{request_id:"market-reserved-craft-01".into(),
        action:InventoryAction::MakeSeeds{crop:"rice".into(),runs:1}};
    assert!(matches!(store.inventory_command(&a,&craft).await,Err(StorageError::InsufficientStock)));
    assert_eq!(store.farm(&a).await.unwrap().labor_used,0);
    assert!(matches!(store.market_command(&a,&sell("market-overreserve-0001",src,4,200)).await,Err(StorageError::InsufficientStock)));
    assert!(matches!(store.market_command(&b,&sell("market-foreign-lot-0001",src,1,200)).await,Err(StorageError::InsufficientStock)));
    assert!(matches!(store.market_command(&b,&cancel("market-foreign-order-01",ask.order_id)).await,Err(StorageError::OrderMissing)));
    assert!(matches!(store.market_command(&a,&sell(&sc.request_id,src,1,200)).await,Err(StorageError::RequestConflict)));

    // A crossing own bid cannot execute; a remote bid below delivered ask cannot either.
    let own=issue(&store,&a,buy("market-own-bid-00000001","rice",1,300)).await;
    assert_eq!(own.trades,0);
    let remote=issue(&store,&d,buy("market-remote-bid-0001","rice",2,205)).await;
    assert_eq!(remote.trades,0);
    assert_eq!(store.market(&d,"rice").await.unwrap().asks[0].effective_limit_minor,210);
    issue(&store,&a,cancel("market-own-cancel-0001",own.order_id)).await;
    issue(&store,&d,cancel("market-remote-cancel-01",remote.order_id)).await;
    assert_eq!(balance(&store,&a).await,10_000);

    // Price improvement: 3 x 250 reserved; execute at resting ask 200.
    let bc=buy("market-buy-rice-0000001","rice",3,250);
    let got=issue(&store,&b,bc.clone()).await;
    assert_eq!((got.trades,got.filled_units),(1,3));
    assert_eq!(balance(&store,&b).await,9400);
    assert_eq!(balance(&store,&a).await,10570);
    assert_eq!(amounts(&store,&a,"rice").await,(3,2,0));
    assert_eq!(amounts(&store,&b,"rice").await,(11,0,0));
    let trade=store.market_trades(&b).await.unwrap().remove(0);
    assert_eq!((trade.quantity,trade.price_minor,trade.commission_minor),(3,200,30));
    // Compare using the actual trade's destination, not a guessed lot ID.
    let received_id:i64=sqlx::query_scalar("SELECT received_batch_id FROM dao.market_trades WHERE id=$1")
        .bind(trade.trade_id).fetch_one(&pool).await.unwrap();
    let received=store.inventory(&b,0).await.unwrap().batches.into_iter().find(|x|x.batch_id==received_id).unwrap();
    assert_eq!((received.created_at,received.expires_at,received.origin),(original.created_at,original.expires_at,original.origin));
    let source:i64=sqlx::query_scalar("SELECT source_batch_id FROM dao.inventory_batches WHERE id=$1")
        .bind(received_id).fetch_one(&pool).await.unwrap();
    assert_eq!(source,src);
    let exact_age:bool=sqlx::query_scalar(
        "SELECT a.created_at=b.created_at AND a.expires_at IS NOT DISTINCT FROM b.expires_at
         FROM dao.inventory_batches a,dao.inventory_batches b WHERE a.id=$1 AND b.id=$2"
    ).bind(src).bind(received_id).fetch_one(&pool).await.unwrap();
    assert!(exact_age);
    assert_eq!(store.market_command(&b,&bc).await.unwrap(),got);

    // Two remaining units sell at original price, while the buy remainder
    // stays escrowed until cancellation.
    let partial=issue(&store,&c,buy("market-partial-buy-0001","rice",4,220)).await;
    assert_eq!((partial.trades,partial.filled_units),(1,2));
    let cv=store.market(&c,"rice").await.unwrap();
    assert_eq!((cv.available_minor,cv.reserved_minor),(9160,440));
    assert_eq!(amounts(&store,&a,"rice").await,(3,0,0));
    assert_eq!(balance(&store,&a).await,10950);
    issue(&store,&c,cancel("market-partial-cancel-01",partial.order_id)).await;
    assert_eq!(balance(&store,&c).await,9600);
    assert!(matches!(store.market_command(&a,&cancel("market-filled-cancel-001",ask.order_id)).await,Err(StorageError::OrderClosed)));
    assert!(matches!(store.market_command(&b,&buy("market-too-expensive-01","rice",1000,100000)).await,Err(StorageError::InsufficientMoney)));

    // Highest bid then oldest ID; maker is buyer here. Use equal-price
    // bids to prove FIFO and a lower bid to prove price priority.
    let low=issue(&store,&b,buy("market-low-wood-bid-001","wood",1,100)).await;
    let high=issue(&store,&b,buy("market-high-wood-bid-01","wood",1,150)).await;
    let equal=issue(&store,&c,buy("market-equal-wood-bid-1","wood",1,150)).await;
    let wood=lot(&store,&a,"wood").await;
    let first=issue(&store,&a,sell("market-wood-ask-000001",wood,1,80)).await;
    assert_eq!((first.trades,first.filled_units),(1,1));
    let matched:(i64,i64)=sqlx::query_as("SELECT buy_order_id,price_minor FROM dao.market_trades WHERE sell_order_id=$1")
        .bind(first.order_id).fetch_one(&pool).await.unwrap();
    assert_eq!(matched,(high.order_id,150));
    let second=issue(&store,&a,sell("market-wood-ask-000002",wood,1,80)).await;
    let matched:i64=sqlx::query_scalar("SELECT buy_order_id FROM dao.market_trades WHERE sell_order_id=$1")
        .bind(second.order_id).fetch_one(&pool).await.unwrap();
    assert_eq!(matched,equal.order_id);
    issue(&store,&b,cancel("market-low-cancel-00001",low.order_id)).await;

    // Eight concurrent buyers for a single herb cannot duplicate the lot.
    let herb=lot(&store,&a,"herb").await;
    let rare=issue(&store,&a,sell("market-rare-herb-000001",herb,1,100)).await;
    let mut racers=Vec::new();
    for n in 0..8{
        let s=store.clone();let who=b.clone();let cmd=buy(&format!("market-herb-race-{n:04}"),"herb",1,100);
        racers.push(tokio::spawn(async move{s.market_command(&who,&cmd).await.unwrap()}));
    }
    let mut filled=0;
    for r in racers{
        let r=r.await.unwrap();filled+=r.filled_units;
        if r.filled_units==0{
            issue(&store,&b,cancel(&format!("market-race-cancel-{:010}",r.order_id),r.order_id)).await;
        }
    }
    assert_eq!(filled,1);
    let traded:i64=sqlx::query_scalar("SELECT count(*) FROM dao.market_trades WHERE sell_order_id=$1")
        .bind(rare.order_id).fetch_one(&pool).await.unwrap();
    assert_eq!(traded,1);

    // Reserved expired stock stays locked but cannot trade or be discarded.
    // Once cancelled, the existing expiry applies and disposal records the loss.
    let old=issue(&store,&a,sell("market-expiring-herb-01",herb,2,500)).await;
    sqlx::query("UPDATE dao.inventory_batches SET created_at=now()-interval '2 days',expires_at=now()-interval '1 day' WHERE id=$1")
        .bind(herb).execute(&pool).await.unwrap();
    sqlx::query("UPDATE dao.market_orders SET created_at=created_at-172800,expires_at=created_at-86400 WHERE id=$1")
        .bind(old.order_id).execute(&pool).await.unwrap();
    assert_eq!(amounts(&store,&a,"herb").await,(0,2,0));
    assert!(!store.market(&b,"herb").await.unwrap().asks.iter().any(|o|o.order_id==old.order_id));
    let discard=InventoryCommand{request_id:"market-discard-held-0001".into(),action:InventoryAction::DiscardExpired};
    assert_eq!(store.inventory_command(&a,&discard).await.unwrap().discarded_units,0);
    assert!(matches!(store.market_command(&a,&command("market-expired-match-01",MarketAction::Match{order_id:old.order_id})).await,Err(StorageError::OrderExpired)));
    let too_late=issue(&store,&b,buy("market-expired-buy-0001","herb",2,600)).await;
    assert_eq!(too_late.filled_units,0);
    issue(&store,&b,cancel("market-expired-bid-cancel",too_late.order_id)).await;
    let release=cancel("market-expired-cancel-1",old.order_id);
    let receipt=issue(&store,&a,release.clone()).await;
    assert_eq!(amounts(&store,&a,"herb").await,(0,0,2));
    let dispose=InventoryCommand{request_id:"market-discard-free-0001".into(),action:InventoryAction::DiscardExpired};
    assert_eq!(store.inventory_command(&a,&dispose).await.unwrap().discarded_units,2);
    let restarted=Storage::connect(&url).await.unwrap();
    assert_eq!(restarted.market_command(&a,&release).await.unwrap(),receipt);
    assert_eq!(restarted.market_command(&b,&bc).await.unwrap(),got);
    assert_eq!(restarted.market(&a,"rice").await.unwrap().reserved_minor,0);
    assert_eq!(restarted.market(&b,"rice").await.unwrap().reserved_minor,0);
    assert_eq!(restarted.market(&c,"rice").await.unwrap().reserved_minor,0);
    assert_eq!(restarted.market(&d,"rice").await.unwrap().reserved_minor,0);
    assert_eq!(restarted.market(&a,"rice").await.unwrap().own_open.len(),0);
    assert_eq!(restarted.character(&a).await.unwrap().unwrap().character_id,av.character_id);
    assert_eq!(restarted.character(&b).await.unwrap().unwrap().character_id,bv.character_id);
    reconcile(&pool).await;
}
