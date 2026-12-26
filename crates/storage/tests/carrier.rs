use dao_contracts::{carrier::{CarrierCommand,CarrierReceipt},market::{MarketAction,MarketCommand},Subject};
use dao_storage::{Storage,StorageError};
use sqlx::PgPool;
const START:i64=22_000*86400;
fn claim(key:&str,trade_id:i64)->CarrierCommand{CarrierCommand{request_id:key.into(),trade_id}}
async fn clock(p:&PgPool,at:i64){
    let n=sqlx::query("UPDATE carrier_fixture.clock SET second=$1 WHERE second<=$1").bind(at).execute(p).await.unwrap().rows_affected();
    assert_eq!(n,1);
}
async fn balance(s:&Storage,a:&Subject)->i64{s.character(a).await.unwrap().unwrap().balance_minor}
async fn reserve(p:&PgPool)->(i64,i64){
    sqlx::query_as("SELECT market_treasury_minor,carrier_escrow_minor FROM dao.world WHERE id=1").fetch_one(p).await.unwrap()
}
async fn issue(s:&Storage,a:&Subject,c:CarrierCommand)->CarrierReceipt{s.carrier_claim(a,&c).await.unwrap()}
async fn sale(s:&Storage,seller:&Subject,buyer:&Subject,code:&str,n:i32,key:&str)->i64{
    let b=s.inventory(seller,0).await.unwrap().batches.into_iter().find(|x|x.item_code==code&&x.quantity-x.reserved_units>=n).unwrap();
    s.market_command(seller,&MarketCommand{request_id:format!("carrier-{key}-sell-0001"),
        action:MarketAction::Sell{batch_id:b.batch_id,quantity:n,limit_minor:100}}).await.unwrap();
    let r=s.market_command(buyer,&MarketCommand{request_id:format!("carrier-{key}-buy-0001"),
        action:MarketAction::Buy{item_code:code.into(),quantity:n,limit_minor:110}}).await.unwrap();
    assert_eq!((r.trades,r.filled_units),(1,n));
    s.market_trades(buyer).await.unwrap().into_iter().find(|t|t.item_code==code).unwrap().trade_id
}
async fn audit(p:&PgPool){
    let total:i64=sqlx::query_scalar("SELECT (starter_reserve_minor+market_treasury_minor+carrier_escrow_minor+land_treasury_minor+
      (SELECT COALESCE(sum(balance_minor),0) FROM dao.wallets)+(SELECT COALESCE(sum(reserved_minor),0) FROM dao.market_orders)+
      (SELECT COALESCE(sum(treasury_minor),0) FROM dao.sects))::bigint FROM dao.world WHERE id=1").fetch_one(p).await.unwrap();
    assert_eq!(total,10_000_000);
    let checks=[
      ("wallets","WITH legs AS(SELECT buyer_id AS id,buyer_wallet_delta AS delta FROM dao.market_cash_events
        UNION ALL SELECT seller_id,seller_wallet_delta FROM dao.market_cash_events WHERE seller_id IS NOT NULL
        UNION ALL SELECT j.character_id,j.wage_minor FROM dao.carrier_jobs j JOIN dao.carrier_settlements z ON z.trade_id=j.trade_id WHERE z.paid
       ), totals AS(SELECT id,sum(delta) AS delta FROM legs GROUP BY id)
       SELECT count(*) FROM dao.wallets w JOIN dao.ledger l ON l.character_id=w.character_id AND l.kind='starter_grant'
       LEFT JOIN totals t ON t.id=w.character_id WHERE w.balance_minor<>l.amount_minor+COALESCE(t.delta,0)"),
      ("escrow","SELECT count(*) FROM dao.world WHERE carrier_escrow_minor<>(
       SELECT COALESCE(sum(j.wage_minor),0) FROM dao.carrier_jobs j LEFT JOIN dao.carrier_settlements z ON z.trade_id=j.trade_id WHERE z.trade_id IS NULL)"),
      ("treasury","SELECT count(*) FROM dao.world WHERE market_treasury_minor+carrier_escrow_minor<>(
       SELECT COALESCE(sum(treasury_delta),0) FROM dao.market_cash_events)-(
       SELECT COALESCE(sum(j.wage_minor),0) FROM dao.carrier_jobs j JOIN dao.carrier_settlements z ON z.trade_id=j.trade_id WHERE z.paid)"),
      ("goods","WITH m AS(SELECT batch_id,character_id,item_code,sum(delta) AS q FROM dao.inventory_movements GROUP BY batch_id,character_id,item_code)
       SELECT count(*) FROM m FULL JOIN dao.inventory_batches b ON b.id=m.batch_id AND b.character_id=m.character_id AND b.item_code=m.item_code
       WHERE COALESCE(m.q,0)<>COALESCE(b.quantity,0)"),
      ("jobs","SELECT count(*) FROM dao.carrier_jobs j JOIN dao.market_trades t ON t.id=j.trade_id
       JOIN dao.shipments s ON s.trade_id=j.trade_id JOIN dao.characters c ON c.id=j.character_id
       LEFT JOIN dao.carrier_settlements z ON z.trade_id=j.trade_id
       WHERE c.is_npc OR c.id IN (t.buyer_id,t.seller_id) OR c.region<>s.from_region OR j.original_arrival_at<>t.arrival_at
       OR j.arrival_at<>s.arrival_at OR j.claimed_at<t.occurred_at OR j.wage_minor<>LEAST(t.freight_minor*9/10,j.labor*50)
       OR j.labor<>CASE WHEN t.quantity<=10 THEN 1 WHEN t.quantity<=40 THEN 2 ELSE 3 END
       OR (s.status='pending')<>(z.trade_id IS NULL)
       OR (z.trade_id IS NOT NULL AND (z.paid<>(s.status='delivered') OR z.settled_at<>s.settled_at))"),
      ("pending cargo","SELECT count(*) FROM dao.shipments s LEFT JOIN dao.inventory_batches b ON b.id=s.batch_id
       WHERE s.status='pending' AND (b.id IS NULL OR b.available_at IS DISTINCT FROM s.arrival_at OR b.character_id<>s.buyer_id OR b.quantity<>s.quantity)"),
    ];
    for (name,q) in checks{let bad:i64=sqlx::query_scalar(q).fetch_one(p).await.unwrap();assert_eq!(bad,0,"{name}");}
}
#[tokio::test]
#[ignore="new disposable dao_carrier_test only"]
async fn paid_expedition_claim_races_and_settlement(){
    let url=std::env::var("DAO_CARRIER_TEST_DATABASE_URL").unwrap();
    let p=PgPool::connect(&url).await.unwrap();
    let (db,fresh)=sqlx::query_as::<_,(String,bool)>("SELECT current_database(),to_regnamespace('dao') IS NULL").fetch_one(&p).await.unwrap();
    assert_eq!(db,"dao_carrier_test");assert!(fresh);
    let s=Storage::connect(&url).await.unwrap();
    // Only the isolated fixture clock is accelerated. No runtime override.
    sqlx::raw_sql("CREATE SCHEMA carrier_fixture;
       CREATE TABLE carrier_fixture.clock(second bigint NOT NULL);
       CREATE OR REPLACE FUNCTION dao.game_second() RETURNS bigint LANGUAGE sql VOLATILE AS
       $$ SELECT second FROM carrier_fixture.clock $$;").execute(&p).await.unwrap();
    sqlx::query("INSERT INTO carrier_fixture.clock VALUES($1)").bind(START).execute(&p).await.unwrap();
    let seller=Subject::verified_external("carrier-test","seller").unwrap();
    let buyer=Subject::verified_external("carrier-test","buyer").unwrap();
    let c=Subject::verified_external("carrier-test","first").unwrap();
    let d=Subject::verified_external("carrier-test","second").unwrap();
    let e=Subject::verified_external("carrier-test","third").unwrap();
    let f=Subject::verified_external("carrier-test","remote").unwrap();
    s.provision(&seller).await.unwrap();
    let bv=s.provision(&buyer).await.unwrap();
    let cv=s.provision(&c).await.unwrap();
    s.provision(&d).await.unwrap();s.provision(&e).await.unwrap();
    let fv=s.provision(&f).await.unwrap();
    for id in [bv.character_id,fv.character_id]{
        let mut tx=p.begin().await.unwrap();
        sqlx::query("UPDATE dao.world_tiles SET starter_owner_id=NULL WHERE starter_owner_id=$1").bind(id).execute(&mut *tx).await.unwrap();
        sqlx::query("UPDATE dao.characters SET region='north' WHERE id=$1").bind(id).execute(&mut *tx).await.unwrap();
        let n=sqlx::query("UPDATE dao.world_tiles SET starter_owner_id=$1 WHERE (x,y)=
          (SELECT x,y FROM dao.world_tiles WHERE region='north' AND land_kind='starter' AND starter_owner_id IS NULL ORDER BY y,x LIMIT 1)")
          .bind(id).execute(&mut *tx).await.unwrap().rows_affected();assert_eq!(n,1);
        tx.commit().await.unwrap();
    }
    assert!(s.carrier(&c).await.unwrap().offers.is_empty());
    let first=sale(&s,&seller,&buyer,"rice",3,"rice").await;
    let second=sale(&s,&seller,&buyer,"wheat",2,"wheat").await;
    let third=sale(&s,&seller,&buyer,"herb",1,"herb").await;
    let fourth=sale(&s,&seller,&buyer,"bamboo",1,"bamboo").await;
    assert_eq!(reserve(&p).await,(105,0));
    assert_eq!(s.carrier(&c).await.unwrap().offers.len(),4);
    for who in [&seller,&buyer,&f]{
        assert!(s.carrier(who).await.unwrap().offers.is_empty());
        assert!(matches!(s.carrier_claim(who,&claim("carrier-not-allowed-1",first)).await,Err(StorageError::CarrierUnavailable)));
    }
    let cmd=claim("carrier-first-claim01",first);
    let mut tasks=Vec::new();
    for _ in 0..8{let s=s.clone();let who=c.clone();let cmd=cmd.clone();
        tasks.push(tokio::spawn(async move{s.carrier_claim(&who,&cmd).await.unwrap()}));}
    let r=tasks.remove(0).await.unwrap();
    for t in tasks{assert_eq!(t.await.unwrap(),r);}
    assert_eq!((r.original_arrival_at,r.arrival_at,r.wage_minor,r.labor),(START+21600,START+16200,27,1));
    assert_eq!(reserve(&p).await,(78,27));
    assert_eq!(balance(&s,&c).await,10000);
    assert_eq!(s.farm(&c).await.unwrap().labor_used,1);
    assert!(matches!(s.carrier_claim(&c,&claim(&cmd.request_id,second)).await,Err(StorageError::RequestConflict)));
    assert!(matches!(s.carrier_claim(&d,&claim("carrier-duplicate-001",first)).await,Err(StorageError::CarrierUnavailable)));
    assert_eq!(s.shipments(&buyer).await.unwrap().into_iter().find(|x|x.trade_id==first).unwrap().arrival_at,r.arrival_at);
    assert_eq!(s.market_trades(&buyer).await.unwrap().into_iter().find(|x|x.trade_id==first).unwrap().arrival_at,r.original_arrival_at);
    let age:bool=sqlx::query_scalar("SELECT a.created_at=b.created_at AND a.expires_at IS NOT DISTINCT FROM b.expires_at
       AND a.origin=b.origin AND b.available_at=$2 FROM dao.shipments s JOIN dao.inventory_batches b ON b.id=s.batch_id
       JOIN dao.inventory_batches a ON a.id=b.source_batch_id WHERE s.trade_id=$1").bind(first).bind(r.arrival_at).fetch_one(&p).await.unwrap();
    assert!(age);
    assert_eq!(s.inventory(&buyer,0).await.unwrap().stock.into_iter().find(|x|x.item_code=="rice").unwrap().transit_units,3);
    let r2=issue(&s,&c,claim("carrier-second-claim1",second)).await;
    assert_eq!(r2.wage_minor,18);
    assert_eq!(s.carrier(&c).await.unwrap().active,2);
    assert!(matches!(s.carrier_claim(&c,&claim("carrier-over-limit001",third)).await,Err(StorageError::CarrierLimit)));
    let mut tasks=Vec::new();
    for i in 0..8{let s=s.clone();let who=if i%2==0{d.clone()}else{e.clone()};let cmd=claim(&format!("carrier-race-{i:08}"),third);
        tasks.push(tokio::spawn(async move{let result=s.carrier_claim(&who,&cmd).await;(who,cmd,result)}));}
    let mut winner=None;
    for t in tasks{let (who,cmd,result)=t.await.unwrap();match result{
        Ok(r)=>{assert!(winner.is_none());winner=Some((who,cmd,r));},
        Err(StorageError::CarrierUnavailable)=>(),Err(x)=>panic!("unexpected claim: {x:?}"),
    }}
    let (worker,wcmd,r3)=winner.unwrap();
    assert_eq!(r3.wage_minor,9);
    assert_eq!(reserve(&p).await,(51,54));
    audit(&p).await;
    // Defensive spoilage path: normal matching guarantees freshness at
    // the original ETA; inject expiry only into this disposable test lot.
    sqlx::query("UPDATE dao.inventory_batches SET expires_at=to_timestamp($2::bigint)
      WHERE id=(SELECT batch_id FROM dao.shipments WHERE trade_id=$1)")
      .bind(second).bind(r2.arrival_at).execute(&p).await.unwrap();
    clock(&p,START+7201).await;
    assert!(matches!(s.carrier_claim(&d,&claim("carrier-too-late-001",fourth)).await,Err(StorageError::CarrierUnavailable)));
    clock(&p,START+16199).await;
    assert_eq!(s.market_maintenance().await.unwrap().1,0);
    assert_eq!(balance(&s,&c).await,10000);
    clock(&p,START+16200).await;
    let restart=Storage::connect(&url).await.unwrap();
    let mut workers=Vec::new();
    for _ in 0..8{let s=restart.clone();workers.push(tokio::spawn(async move{s.market_maintenance().await.unwrap().1}));}
    let mut done=0;for w in workers{done+=w.await.unwrap();}
    assert_eq!(done,3);
    assert_eq!(balance(&restart,&c).await,10027);
    assert_eq!(balance(&restart,&worker).await,10009);
    assert_eq!(reserve(&p).await,(69,0));
    assert_eq!(restart.carrier(&c).await.unwrap().earned_minor,27);
    assert_eq!(restart.carrier(&c).await.unwrap().active,0);
    let statuses=restart.carrier(&c).await.unwrap().jobs;
    assert_eq!(statuses.iter().find(|x|x.trade_id==second).unwrap().status,"refunded");
    assert_eq!(statuses.iter().find(|x|x.trade_id==first).unwrap().status,"paid");
    assert_eq!(restart.carrier_claim(&c,&cmd).await.unwrap(),r);
    assert_eq!(restart.carrier_claim(&worker,&wcmd).await.unwrap(),r3);
    assert_eq!(restart.market_maintenance().await.unwrap().1,0);
    assert_eq!(restart.shipments(&buyer).await.unwrap().into_iter().find(|x|x.trade_id==fourth).unwrap().status,"pending");
    clock(&p,START+21600).await;
    assert_eq!(restart.market_maintenance().await.unwrap().1,1);
    assert_eq!(reserve(&p).await,(69,0));
    assert_eq!(restart.inventory(&buyer,0).await.unwrap().stock.into_iter().find(|x|x.item_code=="rice").unwrap().usable_units,11);
    audit(&p).await;
    // Exhaust shared labor in the fixture, then prove a failed claim
    // leaves funds, job and both arrival timestamps untouched.
    sqlx::query("UPDATE dao.farm_labor SET used=12 WHERE character_id=$1 AND day_number=$2")
        .bind(cv.character_id).bind(START/86400).execute(&p).await.unwrap();
    let fifth=sale(&restart,&seller,&buyer,"rice",1,"extra-rice").await;
    let before=reserve(&p).await;
    assert!(matches!(restart.carrier_claim(&c,&claim("carrier-no-labor-001",fifth)).await,Err(StorageError::LaborExhausted)));
    assert_eq!(reserve(&p).await,before);
    assert_eq!(restart.carrier(&c).await.unwrap().active,0);
    assert_eq!(restart.shipments(&buyer).await.unwrap().into_iter().find(|x|x.trade_id==fifth).unwrap().arrival_at,START+43200);
    assert!(sqlx::query("UPDATE dao.carrier_jobs SET wage_minor=1 WHERE trade_id=$1").bind(first).execute(&p).await.is_err());
    assert!(sqlx::query("DELETE FROM dao.carrier_settlements WHERE trade_id=$1").bind(first).execute(&p).await.is_err());
    audit(&p).await;
    println!("Carrier: concurrent replay and claim races, genuine ETA, labor rollback, exact freight escrow, delivery/refund and restart verified");
}
