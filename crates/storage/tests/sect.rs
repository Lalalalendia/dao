use dao_contracts::{sect::{SectAction,SectCommand,SectReceipt},market::{MarketAction,MarketCommand},Subject};
use dao_storage::{Storage,StorageError};
use sqlx::PgPool;

fn cmd(key:&str,action:SectAction)->SectCommand{SectCommand{request_id:key.into(),action}}
fn create(key:&str,name:&str)->SectCommand{cmd(key,SectAction::Create{name:name.into()})}
fn join(key:&str,id:i64)->SectCommand{cmd(key,SectAction::Join{sect_id:id})}
fn cash(key:&str,n:i64)->SectCommand{cmd(key,SectAction::DonateMoney{amount_minor:n})}
fn goods(key:&str,id:i64,n:i32)->SectCommand{cmd(key,SectAction::DonateGoods{batch_id:id,quantity:n})}
fn ration(key:&str,id:i64,n:i32)->SectCommand{cmd(key,SectAction::ClaimRation{batch_id:id,quantity:n})}
fn leave(key:&str)->SectCommand{cmd(key,SectAction::Leave{})}
async fn issue(s:&Storage,a:&Subject,c:SectCommand)->SectReceipt{s.sect_command(a,&c).await.unwrap()}
async fn wallet(s:&Storage,a:&Subject)->i64{s.character(a).await.unwrap().unwrap().balance_minor}
async fn personal(s:&Storage,a:&Subject,item:&str)->i64{
    s.inventory(a,0).await.unwrap().batches.into_iter().find(|b|b.item_code==item).unwrap().batch_id
}
async fn stock(s:&Storage,a:&Subject,item:&str)->i64{
    s.inventory(a,0).await.unwrap().stock.into_iter().find(|b|b.item_code==item).map(|b|b.usable_units).unwrap_or(0)
}
async fn grant(p:&PgPool,id:i64,item:&str,n:i32)->i64{
    // Test-only journaled stock supply, not a game API.
    sqlx::query_scalar("WITH b AS(
      INSERT INTO dao.inventory_batches(character_id,item_code,quantity,origin)
      VALUES($1,$2,$3,'sect_fixture') RETURNING id,character_id,item_code,quantity
      ), m AS(INSERT INTO dao.inventory_movements(character_id,batch_id,item_code,delta,kind,operation_id,occurred_at)
      SELECT character_id,id,item_code,quantity,'opening','sect-fixture',floor(extract(epoch FROM clock_timestamp()))::bigint FROM b
      RETURNING batch_id) SELECT batch_id FROM m")
      .bind(id).bind(item).bind(n).fetch_one(p).await.unwrap()
}
async fn audit(p:&PgPool){
    let money:i64=sqlx::query_scalar(
      "SELECT (starter_reserve_minor+market_treasury_minor+
       (SELECT COALESCE(sum(balance_minor),0) FROM dao.wallets)+
       (SELECT COALESCE(sum(reserved_minor),0) FROM dao.market_orders)+
       (SELECT COALESCE(sum(treasury_minor),0) FROM dao.sects))::bigint FROM dao.world WHERE id=1"
    ).fetch_one(p).await.unwrap();
    assert_eq!(money,10_000_000);
    let cash_bad:i64=sqlx::query_scalar(
      "WITH legs AS (
        SELECT buyer_id AS id,buyer_wallet_delta AS delta FROM dao.market_cash_events
        UNION ALL SELECT seller_id,seller_wallet_delta FROM dao.market_cash_events WHERE seller_id IS NOT NULL
        UNION ALL SELECT character_id,wallet_delta FROM dao.sect_cash_events
       ), totals AS (SELECT id,sum(delta) AS delta FROM legs GROUP BY id)
       SELECT count(*) FROM dao.wallets w JOIN dao.ledger l ON l.character_id=w.character_id AND l.kind='starter_grant'
       LEFT JOIN totals t ON t.id=w.character_id WHERE w.balance_minor<>l.amount_minor+COALESCE(t.delta,0)"
    ).fetch_one(p).await.unwrap();
    assert_eq!(cash_bad,0);
    let treasury_bad:i64=sqlx::query_scalar(
      "SELECT count(*) FROM dao.sects s WHERE treasury_minor<>(SELECT COALESCE(sum(treasury_delta),0) FROM dao.sect_cash_events e WHERE e.sect_id=s.id)"
    ).fetch_one(p).await.unwrap();
    assert_eq!(treasury_bad,0);
    let goods_bad:i64=sqlx::query_scalar(
      "WITH m AS (SELECT batch_id,character_id,item_code,sum(delta) AS q FROM dao.inventory_movements GROUP BY batch_id,character_id,item_code)
       SELECT count(*) FROM m FULL JOIN dao.inventory_batches b ON b.id=m.batch_id AND b.character_id=m.character_id AND b.item_code=m.item_code
       WHERE COALESCE(m.q,0)<>COALESCE(b.quantity,0)"
    ).fetch_one(p).await.unwrap();
    assert_eq!(goods_bad,0);
    let pool_bad:i64=sqlx::query_scalar(
      "SELECT count(*) FROM dao.sect_batches b WHERE b.quantity<>(SELECT COALESCE(sum(delta),0) FROM dao.sect_movements m WHERE m.batch_id=b.id)"
    ).fetch_one(p).await.unwrap();
    assert_eq!(pool_bad,0);
    let transfers_bad:i64=sqlx::query_scalar(
      "SELECT count(*) FROM dao.sect_movements m WHERE m.kind IN ('donation','ration') AND NOT EXISTS
       (SELECT 1 FROM dao.inventory_movements i WHERE i.character_id=m.character_id AND i.operation_id=m.request_id
        AND i.batch_id=m.personal_batch_id AND i.item_code=m.item_code AND i.delta=-m.delta
        AND i.kind=CASE WHEN m.kind='donation' THEN 'sect_out' ELSE 'sect_in' END)"
    ).fetch_one(p).await.unwrap();
    assert_eq!(transfers_bad,0);
    let members_bad:i64=sqlx::query_scalar(
      "SELECT count(*) FROM dao.sects s WHERE
       (s.leader_id IS NULL)<>(NOT EXISTS(SELECT 1 FROM dao.sect_members WHERE sect_id=s.id))
       OR (s.leader_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM dao.sect_members WHERE sect_id=s.id AND character_id=s.leader_id))
       OR (SELECT count(*) FROM dao.sect_members WHERE sect_id=s.id)>20"
    ).fetch_one(p).await.unwrap();
    assert_eq!(members_bad,0);
}
async fn reset_donation_day(p:&PgPool,id:i64){
    // Isolated fixture: shift history, not a client time command.
    sqlx::query("UPDATE dao.sect_daily SET day_number=(SELECT min(day_number)-1 FROM dao.sect_daily WHERE character_id=$1)
      WHERE character_id=$1 AND day_number=floor(extract(epoch FROM clock_timestamp())/86400)::bigint")
      .bind(id).execute(p).await.unwrap();
}
#[tokio::test]
#[ignore="requires new disposable dao_sect_test"]
async fn sect_membership_cash_goods_concurrency_and_restart(){
    let url=std::env::var("DAO_SECT_TEST_DATABASE_URL").unwrap();
    let p=PgPool::connect(&url).await.unwrap();
    let db:String=sqlx::query_scalar("SELECT current_database()").fetch_one(&p).await.unwrap();
    assert_eq!(db,"dao_sect_test");
    let s=Storage::connect(&url).await.unwrap();
    let a=Subject::verified_external("sect-test","founder").unwrap();
    let b=Subject::verified_external("sect-test","member").unwrap();
    let c=Subject::verified_external("sect-test","outsider").unwrap();
    let d=Subject::verified_external("sect-test","remote").unwrap();
    let e=Subject::verified_external("sect-test","new-leader").unwrap();
    let av=s.provision(&a).await.unwrap();
    let bv=s.provision(&b).await.unwrap();
    let cv=s.provision(&c).await.unwrap();
    let dv=s.provision(&d).await.unwrap();
    let ev=s.provision(&e).await.unwrap();
    let mut tx=p.begin().await.unwrap();
    sqlx::query("UPDATE dao.world_tiles SET starter_owner_id=NULL WHERE starter_owner_id=$1")
        .bind(dv.character_id).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE dao.characters SET region='north' WHERE id=$1")
        .bind(dv.character_id).execute(&mut *tx).await.unwrap();
    let n=sqlx::query("UPDATE dao.world_tiles SET starter_owner_id=$1 WHERE (x,y)=
      (SELECT x,y FROM dao.world_tiles WHERE region='north' AND land_kind='starter' AND starter_owner_id IS NULL ORDER BY y,x LIMIT 1)")
        .bind(dv.character_id).execute(&mut *tx).await.unwrap().rows_affected();
    assert_eq!(n,1);
    tx.commit().await.unwrap();

    assert!(s.sects().await.unwrap().is_empty());
    assert!(s.sect(&a).await.unwrap().home.is_none());
    assert!(matches!(s.sect_command(&a,&create("sect-bad-name-000001","<script>")).await,Err(StorageError::InvalidCommand)));
    let founding=create("sect-create-00000001","Cloud Valley");
    let mut jobs=Vec::new();
    for _ in 0..8{let s=s.clone();let who=a.clone();let c=founding.clone();jobs.push(tokio::spawn(async move{s.sect_command(&who,&c).await.unwrap()}));}
    let founded=jobs.remove(0).await.unwrap();
    for j in jobs{assert_eq!(j.await.unwrap(),founded);}
    let id=founded.sect_id;
    assert_eq!(founded.money_minor,1000);
    assert_eq!(wallet(&s,&a).await,9000);
    assert!(s.sect(&a).await.unwrap().home.unwrap().leader);
    assert!(matches!(s.sect_command(&c,&create("sect-name-taken-0001","cloud valley")).await,Err(StorageError::SectNameTaken)));
    assert!(matches!(s.sect_command(&d,&join("sect-remote-join-0001",id)).await,Err(StorageError::SectPermission)));
    assert!(matches!(s.sect_command(&c,&cash("sect-no-member-0001",100)).await,Err(StorageError::SectMembership)));
    let joining=join("sect-join-member-001",id);
    let mut jobs=Vec::new();
    for _ in 0..8{let s=s.clone();let who=b.clone();let c=joining.clone();jobs.push(tokio::spawn(async move{s.sect_command(&who,&c).await.unwrap()}));}
    for j in jobs{assert_eq!(j.await.unwrap().sect_id,id);}
    assert_eq!(s.sects().await.unwrap()[0].members,2);
    assert!(matches!(s.sect_command(&b,&join("sect-double-join-001",id)).await,Err(StorageError::SectMembership)));
    assert!(matches!(s.sect_command(&a,&leave("sect-leader-leave-01")).await,Err(StorageError::SectPermission)));
    assert!(matches!(s.sect_command(&b,&cmd("sect-steal-leader-01",SectAction::TransferLeader{character_id:bv.character_id})).await,Err(StorageError::SectPermission)));
    assert!(matches!(s.sect_command(&a,&cmd("sect-foreign-leader1",SectAction::TransferLeader{character_id:cv.character_id})).await,Err(StorageError::SectPermission)));

    let payment=cash("sect-money-replay-01",400);
    let mut jobs=Vec::new();
    for _ in 0..8{let s=s.clone();let who=a.clone();let c=payment.clone();jobs.push(tokio::spawn(async move{s.sect_command(&who,&c).await.unwrap()}));}
    let paid=jobs.remove(0).await.unwrap();
    for j in jobs{assert_eq!(j.await.unwrap(),paid);}
    assert_eq!(wallet(&s,&a).await,8600);
    assert!(matches!(s.sect_command(&a,&cash(&payment.request_id,200)).await,Err(StorageError::RequestConflict)));
    issue(&s,&a,cash("sect-money-cap-00001",100)).await;
    assert!(matches!(s.sect_command(&a,&cash("sect-over-day-cap-01",1)).await,Err(StorageError::SectLimit)));
    issue(&s,&b,cash("sect-member-money-01",500)).await;
    assert_eq!(s.sect(&a).await.unwrap().home.unwrap().treasury_minor,2000);
    // Fill the finite communal treasury with real debits across test days.
    for n in 0..10{
        reset_donation_day(&p,av.character_id).await;reset_donation_day(&p,bv.character_id).await;
        issue(&s,&a,cash(&format!("sect-fund-a-{n:08}"),500)).await;
        issue(&s,&b,cash(&format!("sect-fund-b-{n:08}"),500)).await;
    }
    assert_eq!(s.sect(&a).await.unwrap().home.unwrap().treasury_minor,12000);
    reset_donation_day(&p,av.character_id).await;
    let before=wallet(&s,&a).await;
    assert!(matches!(s.sect_command(&a,&cash("sect-full-treasury-01",100)).await,Err(StorageError::SectLimit)));
    assert_eq!(wallet(&s,&a).await,before);
    assert_eq!(s.sect(&a).await.unwrap().donation_remaining_minor,500);

    let rice=personal(&s,&a,"rice").await;
    assert!(matches!(s.sect_command(&b,&goods("sect-foreign-goods-1",rice,1)).await,Err(StorageError::InsufficientStock)));
    let sale=s.market_command(&a,&MarketCommand{request_id:"sect-reserve-rice-01".into(),
      action:MarketAction::Sell{batch_id:rice,quantity:6,limit_minor:100000}}).await.unwrap();
    assert!(matches!(s.sect_command(&a,&goods("sect-held-goods-0001",rice,3)).await,Err(StorageError::InsufficientStock)));
    s.market_command(&a,&MarketCommand{request_id:"sect-cancel-rice-001".into(),action:MarketAction::Cancel{order_id:sale.order_id}}).await.unwrap();
    let gift=goods("sect-rice-donation-01",rice,5);
    let r=issue(&s,&a,gift.clone()).await;
    assert_eq!(r,issue(&s,&a,gift.clone()).await);
    assert_eq!(stock(&s,&a,"rice").await,3);
    let shared=r.shared_batch_id.unwrap();
    assert_eq!(s.sect(&b).await.unwrap().home.unwrap().stock_units,5);
    assert!(s.sect(&c).await.unwrap().home.is_none());
    assert!(matches!(s.sect_command(&c,&ration("sect-steal-ration-01",shared,1)).await,Err(StorageError::SectMembership)));
    let exact:bool=sqlx::query_scalar("SELECT a.created_at=b.created_at AND a.expires_at IS NOT DISTINCT FROM b.expires_at AND a.origin=b.origin
      FROM dao.inventory_batches a,dao.sect_batches b WHERE a.id=$1 AND b.id=$2").bind(rice).bind(shared).fetch_one(&p).await.unwrap();
    assert!(exact);
    let mut jobs=Vec::new();
    for n in 0..8{
        let s=s.clone();let who=b.clone();let c=ration(&format!("sect-ration-race-{n:04}"),shared,1);
        jobs.push(tokio::spawn(async move{s.sect_command(&who,&c).await}));
    }
    let mut claimed=0;
    for j in jobs{
        match j.await.unwrap(){
            Ok(r)=>{
                claimed+=r.units;
                let exact:bool=sqlx::query_scalar("SELECT a.created_at=b.created_at AND a.expires_at IS NOT DISTINCT FROM b.expires_at
                  AND a.origin=b.origin AND a.source_batch_id=b.source_batch_id
                  FROM dao.inventory_batches a,dao.sect_batches b WHERE a.id=$1 AND b.id=$2")
                  .bind(r.personal_batch_id.unwrap()).bind(shared).fetch_one(&p).await.unwrap();
                assert!(exact);
            },
            Err(StorageError::SectLimit)=>(),
            Err(err)=>panic!("unexpected ration error: {err:?}"),
        }
    }
    assert_eq!(claimed,3);
    assert_eq!(stock(&s,&b,"rice").await,11);
    assert_eq!(s.sect(&b).await.unwrap().ration_remaining,0);
    assert_eq!(s.sect(&a).await.unwrap().home.unwrap().stock_units,2);
    // Remote shipment is still unavailable and cannot enter the sect warehouse.
    let remote=personal(&s,&d,"wheat").await;
    s.market_command(&d,&MarketCommand{request_id:"sect-remote-wheat-01".into(),
      action:MarketAction::Sell{batch_id:remote,quantity:1,limit_minor:100}}).await.unwrap();
    let trade=s.market_command(&b,&MarketCommand{request_id:"sect-buy-transit-001".into(),
      action:MarketAction::Buy{item_code:"wheat".into(),quantity:1,limit_minor:150}}).await.unwrap();
    assert_eq!(trade.filled_units,1);
    let transit=s.inventory(&b,0).await.unwrap().batches.into_iter().find(|b|b.available_at.is_some()).unwrap().batch_id;
    assert!(matches!(s.sect_command(&b,&goods("sect-transit-goods-1",transit,1)).await,Err(StorageError::InsufficientStock)));
    // Expired goods are unavailable and only recorded disposal can remove them.
    let herb=personal(&s,&a,"herb").await;
    let donation=issue(&s,&a,goods("sect-herb-donation-1",herb,2)).await;
    let expired=donation.shared_batch_id.unwrap();
    sqlx::query("UPDATE dao.sect_batches SET created_at=now()-interval '2 days',expires_at=now()-interval '1 day' WHERE id=$1")
        .bind(expired).execute(&p).await.unwrap();
    assert!(matches!(s.sect_command(&a,&ration("sect-expired-claim-1",expired,1)).await,Err(StorageError::InsufficientStock)));
    let disposal=cmd("sect-discard-expired1",SectAction::DiscardExpired{});
    assert_eq!(issue(&s,&a,disposal.clone()).await.units,2);
    assert_eq!(issue(&s,&a,disposal).await.units,2);
    assert_eq!(issue(&s,&a,cmd("sect-discard-again-01",SectAction::DiscardExpired{})).await.units,0);
    let wood=grant(&p,av.character_id,"wood",199).await;
    let large=issue(&s,&a,goods("sect-fill-warehouse-1",wood,198)).await;
    assert_eq!(s.sect(&b).await.unwrap().home.unwrap().stock_units,200);
    assert!(matches!(s.sect_command(&a,&goods("sect-over-warehouse1",wood,1)).await,Err(StorageError::SectLimit)));
    assert!(matches!(s.sect_command(&a,&ration("sect-no-wood-ration1",large.shared_batch_id.unwrap(),1)).await,Err(StorageError::InsufficientStock)));
    let transfer=cmd("sect-leader-transfer1",SectAction::TransferLeader{character_id:bv.character_id});
    issue(&s,&a,transfer.clone()).await;
    assert!(!s.sect(&a).await.unwrap().home.unwrap().leader);
    assert!(s.sect(&b).await.unwrap().home.unwrap().leader);
    let before=wallet(&s,&a).await;
    issue(&s,&a,leave("sect-founder-exit-01")).await;
    assert_eq!(wallet(&s,&a).await,before);
    assert!(s.sect(&a).await.unwrap().home.is_none());
    assert!(matches!(s.sect_command(&a,&join("sect-rejoin-early-01",id)).await,Err(StorageError::SectLimit)));
    assert!(matches!(s.sect_command(&a,&ration("sect-ex-member-0001",shared,1)).await,Err(StorageError::SectMembership)));
    // A sole remaining member may leave without locking the character forever.
    issue(&s,&b,leave("sect-last-exit-00001")).await;
    assert!(s.sects().await.unwrap()[0].dormant);
    assert_eq!(s.sects().await.unwrap()[0].members,0);
    let second=issue(&s,&c,create("sect-second-create01","Jade Pavilion")).await.sect_id;
    // Ration budget is character-wide even when an isolated fixture clears
    // the rejoin cooldown: joining another group cannot reset today's cap.
    sqlx::query("UPDATE dao.sect_cooldowns SET rejoin_at=0 WHERE character_id=$1").bind(bv.character_id).execute(&p).await.unwrap();
    issue(&s,&b,join("sect-join-second-001",second)).await;
    assert_eq!(s.sect(&b).await.unwrap().ration_remaining,0);
    let rice2=personal(&s,&c,"rice").await;
    let other=issue(&s,&c,goods("sect-second-rice-001",rice2,3)).await.shared_batch_id.unwrap();
    assert!(matches!(s.sect_command(&b,&ration("sect-hopping-ration1",other,1)).await,Err(StorageError::SectLimit)));
    issue(&s,&e,join("sect-reactivate-0001",id)).await;
    let home=s.sect(&e).await.unwrap().home.unwrap();
    assert!(home.leader);
    assert_eq!((home.treasury_minor,home.stock_units),(12000,200));
    assert_eq!(home.members[0].character_id,ev.character_id);
    assert_eq!(issue(&s,&e,ration("sect-reactivate-food1",shared,2)).await.units,2);
    let restarted=Storage::connect(&url).await.unwrap();
    assert_eq!(restarted.sect_command(&a,&founding).await.unwrap(),founded);
    assert_eq!(restarted.sect_command(&a,&gift).await.unwrap(),r);
    assert!(restarted.sect(&a).await.unwrap().home.is_none());
    assert_eq!(restarted.sect(&e).await.unwrap().home.unwrap().stock_units,198);
    assert!(restarted.leaderboard(None).await.unwrap().is_empty());
    assert!(sqlx::query("UPDATE dao.sect_cash_events SET wallet_delta=0 WHERE character_id=$1").bind(av.character_id).execute(&p).await.is_err());
    audit(&p).await;
    println!("Sect: concurrent creation, admission, cash/stock transfers, limits, age, regional access, dormant recovery and full accounting verified");
}
