use dao_contracts::{sect::{SectCommand,SectAction,SectReceipt},disaster::WardCommand,
    farm::{FarmCommand,FarmAction},market::{MarketCommand,MarketAction},Subject};
use dao_storage::{Storage,StorageError};
use sqlx::PgPool;
use dao_engine::disaster::DAY;

fn command(key:&str,action:SectAction)->SectCommand{SectCommand{request_id:key.into(),action}}
fn create(key:&str,name:&str)->SectCommand{command(key,SectAction::Create{name:name.into()})}
fn join(key:&str,id:i64)->SectCommand{command(key,SectAction::Join{sect_id:id})}
fn build(key:&str)->SectCommand{command(key,SectAction::BuildWard{})}
fn repair(key:&str,event_id:i64)->SectCommand{command(key,SectAction::RepairRoute{event_id})}
async fn issue(s:&Storage,a:&Subject,c:SectCommand)->SectReceipt{
    s.sect_command(a,&c).await.unwrap()
}
async fn now(p:&PgPool)->i64{
    sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp()))::bigint").fetch_one(p).await.unwrap()
}
async fn route(p:&PgPool,at:i64)->(i64,i64,i32){
    sqlx::query_as("SELECT freight_unit_minor,travel_seconds,daily_capacity FROM dao.disaster_lane('north','plains',$1)")
        .bind(at).fetch_one(p).await.unwrap()
}
async fn coverage(p:&PgPool,id:i64,lo:i64,hi:i64)->i64{
    sqlx::query_scalar("SELECT dao.ward_coverage($1,'plains',$2,$3)").bind(id).bind(lo).bind(hi).fetch_one(p).await.unwrap()
}
async fn lot(p:&PgPool,id:i64,code:&str,n:i32)->i64{
    // Test-only stock with a real opening journal, not a game grant API.
    sqlx::query_scalar("WITH b AS (
        INSERT INTO dao.inventory_batches(character_id,item_code,quantity,expires_at,origin)
        VALUES($1,$2,$3,now()+interval '14 days','sect_project_fixture') RETURNING id,character_id,item_code,quantity
      ), m AS (
        INSERT INTO dao.inventory_movements(character_id,batch_id,item_code,delta,kind,operation_id,occurred_at)
        SELECT character_id,id,item_code,quantity,'opening','project-fixture',floor(extract(epoch FROM clock_timestamp()))::bigint FROM b
        RETURNING batch_id
      ) SELECT batch_id FROM m")
        .bind(id).bind(code).bind(n).fetch_one(p).await.unwrap()
}
async fn donate(s:&Storage,p:&PgPool,a:&Subject,id:i64,code:&str,n:i32,key:&str){
    let batch=lot(p,id,code,n).await;
    issue(s,a,command(key,SectAction::DonateGoods{batch_id:batch,quantity:n})).await;
}
async fn wallet(s:&Storage,a:&Subject)->i64{s.character(a).await.unwrap().unwrap().balance_minor}
async fn harvest(s:&Storage,p:&PgPool,a:&Subject,at:i64,prefix:&str)->i32{
    let plot=s.farm(a).await.unwrap().plots[0].plot_id;
    let r=s.farm_command(a,&FarmCommand{request_id:format!("{prefix}-plant-000001"),plot_id:plot,
      action:FarmAction::Plant{crop:"rice".into()}}).await.unwrap();
    // Age a fixture crop to one second of growth within the chosen event.
    sqlx::query("UPDATE dao.plantings SET planted_at=$2,mature_at=$2+1,expires_at=$2+86401 WHERE id=$1")
        .bind(r.planting_id).bind(at).execute(p).await.unwrap();
    while now(p).await<at+1{tokio::time::sleep(std::time::Duration::from_millis(100)).await;}
    s.farm_command(a,&FarmCommand{request_id:format!("{prefix}-harvest-000001"),plot_id:plot,
        action:FarmAction::Harvest{planting_id:r.planting_id}}).await.unwrap().inventory_delta
}
async fn audit(p:&PgPool){
    let money:i64=sqlx::query_scalar(
      "SELECT (starter_reserve_minor+market_treasury_minor+
       (SELECT COALESCE(sum(balance_minor),0) FROM dao.wallets)+
       (SELECT COALESCE(sum(reserved_minor),0) FROM dao.market_orders)+
       (SELECT COALESCE(sum(treasury_minor),0) FROM dao.sects))::bigint FROM dao.world WHERE id=1"
    ).fetch_one(p).await.unwrap();
    assert_eq!(money,10_000_000);
    let balances:i64=sqlx::query_scalar(
      "WITH legs AS (
        SELECT buyer_id AS id,buyer_wallet_delta AS delta FROM dao.market_cash_events
        UNION ALL SELECT seller_id,seller_wallet_delta FROM dao.market_cash_events WHERE seller_id IS NOT NULL
        UNION ALL SELECT character_id,wallet_delta FROM dao.sect_cash_events
       ), totals AS (SELECT id,sum(delta) AS delta FROM legs GROUP BY id)
       SELECT count(*) FROM dao.wallets w JOIN dao.ledger l ON l.character_id=w.character_id
       LEFT JOIN totals t ON t.id=w.character_id WHERE w.balance_minor<>l.amount_minor+COALESCE(t.delta,0)"
    ).fetch_one(p).await.unwrap();
    assert_eq!(balances,0);
    let treasury:i64=sqlx::query_scalar("SELECT count(*) FROM dao.sects s WHERE treasury_minor<>
      (SELECT COALESCE(sum(treasury_delta),0) FROM dao.sect_cash_events e WHERE e.sect_id=s.id)").fetch_one(p).await.unwrap();
    assert_eq!(treasury,0);
    let stock:i64=sqlx::query_scalar("WITH m AS(SELECT batch_id,character_id,item_code,sum(delta) AS q FROM dao.inventory_movements GROUP BY batch_id,character_id,item_code)
      SELECT count(*) FROM m FULL JOIN dao.inventory_batches b ON b.id=m.batch_id AND b.character_id=m.character_id AND b.item_code=m.item_code
      WHERE COALESCE(m.q,0)<>COALESCE(b.quantity,0)").fetch_one(p).await.unwrap();
    assert_eq!(stock,0);
    let shared:i64=sqlx::query_scalar("SELECT count(*) FROM dao.sect_batches b WHERE b.quantity<>
      (SELECT COALESCE(sum(delta),0) FROM dao.sect_movements m WHERE m.batch_id=b.id)").fetch_one(p).await.unwrap();
    assert_eq!(shared,0);
    let work:i64=sqlx::query_scalar("SELECT count(*) FROM dao.sect_projects p
      JOIN dao.sect_commands c ON c.character_id=p.character_id AND c.request_id=p.request_id
      LEFT JOIN dao.sect_cash_events e ON e.character_id=p.character_id AND e.request_id=p.request_id
      WHERE e.wallet_delta IS DISTINCT FROM p.wage_minor OR e.treasury_delta IS DISTINCT FROM -p.wage_minor
      OR c.money_minor<>p.wage_minor OR c.kind<>p.kind OR c.units<>
      (SELECT COALESCE(-sum(delta),0) FROM dao.sect_movements m
        WHERE m.character_id=p.character_id AND m.request_id=p.request_id AND m.kind='project_input')")
        .fetch_one(p).await.unwrap();
    assert_eq!(work,0);
}
#[tokio::test]
#[ignore="requires new disposable dao_project_test"]
async fn paid_collective_work_wards_repair_races_and_conservation(){
    let url=std::env::var("DAO_PROJECT_TEST_DATABASE_URL").unwrap();
    let p=PgPool::connect(&url).await.unwrap();
    let db:String=sqlx::query_scalar("SELECT current_database()").fetch_one(&p).await.unwrap();
    assert_eq!(db,"dao_project_test");
    let s=Storage::connect(&url).await.unwrap();
    let a=Subject::verified_external("project-test","founder").unwrap();
    let b=Subject::verified_external("project-test","member").unwrap();
    let c=Subject::verified_external("project-test","late").unwrap();
    let d=Subject::verified_external("project-test","rival").unwrap();
    let e=Subject::verified_external("project-test","merchant").unwrap();
    let av=s.provision(&a).await.unwrap();
    let bv=s.provision(&b).await.unwrap();
    let cv=s.provision(&c).await.unwrap();
    s.provision(&d).await.unwrap();
    let ev=s.provision(&e).await.unwrap();
    let id=issue(&s,&a,create("project-found-000001","Cloud Hall")).await.sect_id;
    assert!(matches!(s.sect_command(&a,&build("project-alone-000001")).await,Err(StorageError::ProjectUnavailable)));
    issue(&s,&b,join("project-join-0000001",id)).await;
    assert!(!s.sect(&a).await.unwrap().home.unwrap().projects.ward_possible);
    assert!(matches!(s.sect_command(&a,&build("project-no-event-001")).await,Err(StorageError::ProjectUnavailable)));
    assert!(matches!(s.sect_command(&c,&build("project-outsider-001")).await,Err(StorageError::SectMembership)));
    let rival=issue(&s,&d,create("project-rival-000001","Jade Hall")).await.sect_id;

    let at=now(&p).await;
    let event:i64=sqlx::query_scalar("INSERT INTO dao.disaster_events(cycle,part,region,kind,warning_at,starts_at,ends_at,crop_bps,capacity_loss_bps,delay_seconds,extraction_blocked)
      VALUES(0,0,'plains','flood',$1-93600,$1-7200,$1+172800,-4000,4000,21600,false) RETURNING id")
        .bind(at).fetch_one(&p).await.unwrap();
    let future:i64=sqlx::query_scalar("INSERT INTO dao.disaster_events(cycle,part,region,kind,warning_at,starts_at,ends_at,crop_bps,capacity_loss_bps,delay_seconds,extraction_blocked)
      VALUES(1,0,NULL,'spiritual_storm',$1+172800,$1+259200,$1+345600,-4000,5000,43200,true) RETURNING id")
        .bind(at).fetch_one(&p).await.unwrap();
    assert_eq!(route(&p,at).await,(10,43200,120));
    assert!(matches!(s.sect_command(&a,&repair("project-future-00001",future)).await,Err(StorageError::ProjectUnavailable)));
    let v=s.sect(&a).await.unwrap().home.unwrap();
    assert!(v.projects.ward_possible);
    assert_eq!(v.projects.repairable.len(),1);
    assert_eq!(v.projects.repairable[0].event_id,event);
    // B has a real personal ward. Shared protection must not stack.
    s.install_ward(&b,&WardCommand{request_id:"project-personal-ward".into()}).await.unwrap();
    donate(&s,&p,&a,av.character_id,"wood",6,"project-donate-wood01").await;
    donate(&s,&p,&a,av.character_id,"ore",3,"project-donate-ore001").await;
    donate(&s,&p,&a,av.character_id,"tool",1,"project-donate-tool01").await;
    // The failed project rolls back even if wood and ore were removed first.
    assert!(matches!(s.sect_command(&a,&build("project-no-material1")).await,Err(StorageError::InsufficientStock)));
    let home=s.sect(&a).await.unwrap().home.unwrap();
    assert_eq!((home.treasury_minor,home.stock_units,home.projects.completed),(1000,10,0));
    assert_eq!(s.farm(&a).await.unwrap().labor_used,0);
    assert_eq!(wallet(&s,&a).await,9000);
    donate(&s,&p,&b,bv.character_id,"tool",1,"project-donate-tool02").await;
    let ward=build("project-build-ward-01");
    let mut tasks=Vec::new();
    for _ in 0..8{let s=s.clone();let who=a.clone();let cmd=ward.clone();
        tasks.push(tokio::spawn(async move{s.sect_command(&who,&cmd).await.unwrap()}));}
    let completed=tasks.remove(0).await.unwrap();
    for t in tasks{assert_eq!(t.await.unwrap(),completed);}
    assert_eq!((completed.money_minor,completed.units),(100,11));
    assert_eq!(wallet(&s,&a).await,9100);
    assert_eq!(s.farm(&a).await.unwrap().labor_used,4);
    let home=s.sect(&a).await.unwrap().home.unwrap();
    assert_eq!((home.treasury_minor,home.stock_units,home.projects.completed,home.projects.score),(900,0,1,4));
    let start=completed.occurred_at;
    assert_eq!(home.projects.ward_until,Some(start+7*DAY));
    assert!(!home.projects.ward_possible);
    assert!(matches!(s.sect_command(&a,&build("project-duplicate-01")).await,Err(StorageError::ProjectUnavailable)));
    assert_eq!(coverage(&p,av.character_id,start-60,start).await,0);
    assert_eq!(coverage(&p,av.character_id,start-60,start+60).await,300000);
    assert_eq!(coverage(&p,bv.character_id,start,start+60).await,300000);
    assert_eq!(coverage(&p,av.character_id,start+7*DAY,start+7*DAY+60).await,0);
    assert!(s.leaderboard(None).await.unwrap().is_empty(),"work and donations are not individual title points");
    issue(&s,&c,join("project-late-join-001",id)).await;
    assert_eq!(coverage(&p,cv.character_id,start,start+60).await,0);
    issue(&s,&b,command("project-member-exit1",SectAction::Leave{})).await;
    assert_eq!(coverage(&p,bv.character_id,start,start+60).await,300000);
    assert_eq!(harvest(&s,&p,&a,start,"project-protected").await,8);
    assert_eq!(harvest(&s,&p,&c,start,"project-unprotected").await,6);

    // One actual regional repair globally, despite multiple different
    // request IDs/characters racing for the same project.
    donate(&s,&p,&a,av.character_id,"wood",4,"project-repair-wood1").await;
    donate(&s,&p,&a,av.character_id,"ore",2,"project-repair-ore01").await;
    donate(&s,&p,&a,av.character_id,"tool",1,"project-repair-tool1").await;
    let wallets=wallet(&s,&a).await+wallet(&s,&c).await;
    let mut tasks=Vec::new();
    for n in 0..8{
        let s=s.clone();let who=if n%2==0{a.clone()}else{c.clone()};
        let cmd=repair(&format!("project-repair-race-{n:04}"),event);
        tasks.push(tokio::spawn(async move{let result=s.sect_command(&who,&cmd).await;(who,cmd,result)}));
    }
    let mut winner=None;
    for t in tasks{
        let (who,cmd,result)=t.await.unwrap();
        match result{
            Ok(r)=>{assert!(winner.is_none());winner=Some((who,cmd,r));},
            Err(StorageError::ProjectUnavailable)=>(),
            Err(err)=>panic!("unexpected repair result {err:?}"),
        }
    }
    let (worker,repair_cmd,repaired)=winner.unwrap();
    assert_eq!((repaired.money_minor,repaired.units),(75,7));
    assert_eq!(wallet(&s,&a).await+wallet(&s,&c).await,wallets+75);
    let home=s.sect(&a).await.unwrap().home.unwrap();
    assert_eq!((home.treasury_minor,home.stock_units,home.projects.completed,home.projects.score),(825,0,2,7));
    assert!(home.projects.repairable.is_empty());
    assert!(matches!(s.sect_command(&d,&repair("project-rival-repair1",event)).await,Err(StorageError::ProjectUnavailable)));
    assert_eq!(s.sect(&d).await.unwrap().home.unwrap().summary.sect_id,rival);
    assert_eq!(s.sect(&d).await.unwrap().home.unwrap().treasury_minor,1000);
    assert_eq!(route(&p,repaired.occurred_at).await,(10,32400,160));
    assert_eq!(route(&p,at+2*DAY).await,(10,21600,200));
    assert_eq!(route(&p,at+3*DAY).await,(10,64800,100));
    let rank=s.sect_rank().await.unwrap();
    assert_eq!(rank.len(),1);
    assert_eq!((rank[0].sect_id,rank[0].score,rank[0].completed),(id,7,2));

    // Verify actual market matching reads the repaired lane, not just
    // its display quote. Move a test merchant to a free northern parcel.
    let mut tx=p.begin().await.unwrap();
    sqlx::query("UPDATE dao.world_tiles SET starter_owner_id=NULL WHERE starter_owner_id=$1")
        .bind(ev.character_id).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE dao.characters SET region='north' WHERE id=$1")
        .bind(ev.character_id).execute(&mut *tx).await.unwrap();
    let n=sqlx::query("UPDATE dao.world_tiles SET starter_owner_id=$1 WHERE (x,y)=
      (SELECT x,y FROM dao.world_tiles WHERE region='north' AND land_kind='starter' AND starter_owner_id IS NULL ORDER BY y,x LIMIT 1)")
        .bind(ev.character_id).execute(&mut *tx).await.unwrap().rows_affected();
    assert_eq!(n,1);
    tx.commit().await.unwrap();
    let rice=lot(&p,ev.character_id,"rice",200).await;
    let ask=s.market_command(&e,&MarketCommand{request_id:"project-market-ask001".into(),
      action:MarketAction::Sell{batch_id:rice,quantity:200,limit_minor:20}}).await.unwrap();
    let view=s.market(&c,"rice").await.unwrap();
    assert_eq!(view.asks.iter().find(|o|o.order_id==ask.order_id).unwrap().travel_seconds,32400);
    let bid=s.market_command(&c,&MarketCommand{request_id:"project-market-bid001".into(),
      action:MarketAction::Buy{item_code:"rice".into(),quantity:200,limit_minor:40}}).await.unwrap();
    assert_eq!(bid.filled_units,160);
    let trade=s.market_trades(&c).await.unwrap().remove(0);
    assert_eq!(trade.arrival_at-trade.occurred_at,32400);
    assert_eq!(trade.freight_minor,1600);
    assert_eq!(s.market(&c,"rice").await.unwrap().reserved_minor,1600);
    let restart=Storage::connect(&url).await.unwrap();
    assert_eq!(restart.sect_command(&a,&ward).await.unwrap(),completed);
    assert_eq!(restart.sect_command(&worker,&repair_cmd).await.unwrap(),repaired);
    assert_eq!(restart.sect_rank().await.unwrap(),rank);
    assert!(sqlx::query("DELETE FROM dao.sect_projects WHERE sect_id=$1").bind(id).execute(&p).await.is_err());
    audit(&p).await;
    println!("Collective projects: material rollback, 8-way ward replay, one-world repair, nonstacking protection, actual repaired dispatch and all balances verified");
}
