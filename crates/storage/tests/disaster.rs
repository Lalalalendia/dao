use dao_contracts::{disaster::WardCommand,farm::{FarmAction,FarmCommand},market::{MarketAction,MarketCommand},cultivation::{CultAction,CultCommand},Subject};
use dao_storage::{Storage,StorageError};
use dao_engine::disaster::{DAY,HAZARDS};
use sqlx::PgPool;

async fn clock(p:&PgPool)->i64{
    sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp()))::bigint").fetch_one(p).await.unwrap()
}
async fn event(p:&PgPool,cycle:i64,region:Option<&str>,code:&str,starts:i64,ends:i64)->i64{
    let h=HAZARDS.iter().find(|h|h.code==code).unwrap();
    // Only the isolated fixture can insert historical/forced events.
    sqlx::query_scalar(
      "INSERT INTO dao.disaster_events(cycle,part,region,kind,warning_at,starts_at,ends_at,crop_bps,
        capacity_loss_bps,delay_seconds,extraction_blocked) VALUES($1,0,$2,$3,$4,$5,$6,$7,$8,$9,$10) RETURNING id"
    ).bind(cycle).bind(region).bind(code).bind(starts-DAY).bind(starts).bind(ends)
    .bind(h.crop_bps).bind(h.capacity_loss).bind(h.delay_seconds).bind(h.extraction_blocked)
    .fetch_one(p).await.unwrap()
}
async fn route(p:&PgPool,src:&str,dst:&str,at:i64)->(i64,i64,i32){
    sqlx::query_as("SELECT freight_unit_minor,travel_seconds,daily_capacity FROM dao.disaster_lane($1,$2,$3)")
        .bind(src).bind(dst).bind(at).fetch_one(p).await.unwrap()
}
async fn age(p:&PgPool,id:i64,planted:i64,mature:i64){
    sqlx::query("UPDATE dao.plantings SET planted_at=$2,mature_at=$3,expires_at=$3+86400 WHERE id=$1")
        .bind(id).bind(planted).bind(mature).execute(p).await.unwrap();
}
async fn plant(s:&Storage,a:&Subject,key:&str)->(i64,i64){
    let plot=s.farm(a).await.unwrap().plots[0].plot_id;
    let r=s.farm_command(a,&FarmCommand{request_id:key.into(),plot_id:plot,
        action:FarmAction::Plant{crop:"rice".into()}}).await.unwrap();
    (plot,r.planting_id)
}
async fn harvest(s:&Storage,a:&Subject,key:&str,plot:i64,id:i64)->i32{
    s.farm_command(a,&FarmCommand{request_id:key.into(),plot_id:plot,
        action:FarmAction::Harvest{planting_id:id}}).await.unwrap().inventory_delta
}
async fn stock(s:&Storage,a:&Subject,item:&str)->i64{
    s.inventory(a,0).await.unwrap().stock.into_iter().find(|x|x.item_code==item).map(|x|x.usable_units).unwrap_or(0)
}
async fn relocate(p:&PgPool,id:i64,region:&str){
    let mut tx=p.begin().await.unwrap();
    sqlx::query("UPDATE dao.world_tiles SET starter_owner_id=NULL WHERE starter_owner_id=$1")
        .bind(id).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE dao.characters SET region=$2 WHERE id=$1").bind(id).bind(region).execute(&mut *tx).await.unwrap();
    let n=sqlx::query("UPDATE dao.world_tiles SET starter_owner_id=$1 WHERE (x,y)=
      (SELECT x,y FROM dao.world_tiles WHERE region=$2 AND land_kind='starter' AND starter_owner_id IS NULL ORDER BY y,x LIMIT 1)")
        .bind(id).bind(region).execute(&mut *tx).await.unwrap().rows_affected();
    assert_eq!(n,1);
    tx.commit().await.unwrap();
}
async fn audit(p:&PgPool){
    let goods:i64=sqlx::query_scalar(
        "WITH m AS (SELECT batch_id,character_id,item_code,sum(delta) AS q FROM dao.inventory_movements GROUP BY batch_id,character_id,item_code)
         SELECT count(*) FROM m FULL JOIN dao.inventory_batches b ON b.id=m.batch_id AND b.character_id=m.character_id AND b.item_code=m.item_code
         WHERE COALESCE(m.q,0)<>COALESCE(b.quantity,0)"
    ).fetch_one(p).await.unwrap();
    assert_eq!(goods,0);
    let money:i64=sqlx::query_scalar(
        "SELECT (starter_reserve_minor+market_treasury_minor+
         (SELECT COALESCE(sum(balance_minor),0) FROM dao.wallets)+
         (SELECT COALESCE(sum(reserved_minor),0) FROM dao.market_orders))::bigint FROM dao.world WHERE id=1"
    ).fetch_one(p).await.unwrap();
    assert_eq!(money,10_000_000);
    let loss:i64=sqlx::query_scalar(
        "SELECT count(*) FROM dao.disaster_harvests h LEFT JOIN dao.farm_commands f
          ON f.planting_id=h.planting_id AND f.kind='harvest'
         WHERE f.planting_id IS NULL OR f.inventory_delta<>h.actual_yield"
    ).fetch_one(p).await.unwrap();
    assert_eq!(loss,0);
}
#[tokio::test]
#[ignore="requires new disposable dao_disaster_test"]
async fn combined_events_protection_transport_and_recovery(){
    let url=std::env::var("DAO_DISASTER_TEST_DATABASE_URL").unwrap();
    let p=PgPool::connect(&url).await.unwrap();
    let db:String=sqlx::query_scalar("SELECT current_database()").fetch_one(&p).await.unwrap();
    assert_eq!(db,"dao_disaster_test");
    let s=Storage::connect(&url).await.unwrap();
    assert!(s.weather().await.unwrap().events.is_empty());
    let mut jobs=Vec::new();
    for _ in 0..8{let s=s.clone();jobs.push(tokio::spawn(async move{s.disaster_schedule().await.unwrap()}));}
    let mut scheduled=0;
    for j in jobs{scheduled+=j.await.unwrap();}
    assert_eq!(scheduled,2);
    assert_eq!(s.disaster_schedule().await.unwrap(),0);
    let initial=s.weather().await.unwrap();
    assert_eq!(initial.events.len(),1);
    assert_eq!(initial.events[0].status,"warning");
    assert_eq!(initial.events[0].starts_at-initial.events[0].warning_at,DAY);

    let now=clock(&p).await;
    let e=event(&p,1000,Some("plains"),"drought",now-7200,now+DAY).await;
    event(&p,1001,Some("plains"),"flood",now-7200,now+DAY).await;
    event(&p,1002,Some("north"),"beasts",now-7200,now+DAY).await;
    // A global storm counts once on a lane, not once per endpoint.
    // The future fixture is not published yet.
    let global_at=now+3*DAY;
    event(&p,1003,None,"spiritual_storm",global_at,global_at+DAY).await;
    assert!(!s.weather().await.unwrap().events.iter().any(|e|e.region.is_none()));
    assert_eq!(route(&p,"north","plains",now).await,(10,57600,40));
    assert_eq!(route(&p,"plains","plains",now).await,(0,0,1000000000));
    // Scheduled cycle 0 is plains drought from now+1d to now+4d;
    // use an unaffected pair of endpoints to isolate the world effect.
    assert_eq!(route(&p,"north","mountains",global_at).await,(10,64800,100));
    assert_eq!(route(&p,"north","mountains",global_at+DAY).await,(10,21600,200));
    assert!(sqlx::query("UPDATE dao.disaster_events SET crop_bps=0 WHERE id=$1").bind(e).execute(&p).await.is_err());

    let a=Subject::verified_external("disaster-test","plain").unwrap();
    let b=Subject::verified_external("disaster-test","warded").unwrap();
    let c=Subject::verified_external("disaster-test","late").unwrap();
    let d=Subject::verified_external("disaster-test","north").unwrap();
    s.provision(&a).await.unwrap();s.provision(&b).await.unwrap();s.provision(&c).await.unwrap();
    let dv=s.provision(&d).await.unwrap();relocate(&p,dv.character_id,"north").await;

    // Unprotected crop experiences two overlapping events: -70%.
    let (plot,id)=plant(&s,&a,"disaster-plant-plain-01").await;
    age(&p,id,now-3600,now-1800).await;
    assert_eq!(harvest(&s,&a,"disaster-harvest-plain1",plot,id).await,3);
    assert_eq!(stock(&s,&a,"rice").await,11);
    // Harvest retry after the event must not recalculate or add goods.
    assert_eq!(harvest(&s,&a,"disaster-harvest-plain1",plot,id).await,3);
    assert_eq!(stock(&s,&a,"rice").await,11);

    // Eight identical installations consume just one set of materials.
    let ward=WardCommand{request_id:"disaster-ward-000001".into()};
    let mut jobs=Vec::new();
    for _ in 0..8{let s=s.clone();let who=b.clone();let cmd=ward.clone();
        jobs.push(tokio::spawn(async move{s.install_ward(&who,&cmd).await.unwrap()}));}
    let installed=jobs.remove(0).await.unwrap();
    for j in jobs{assert_eq!(j.await.unwrap(),installed);}
    assert_eq!(installed.ends_at-installed.starts_at,7*DAY);
    assert_eq!((stock(&s,&b,"wood").await,stock(&s,&b,"ore").await,stock(&s,&b,"tool").await),(1,1,0));
    assert_eq!(s.farm(&b).await.unwrap().labor_used,2);
    assert!(matches!(s.install_ward(&b,&WardCommand{request_id:"disaster-ward-duplicate".into()}).await,Err(StorageError::WardActive)));
    assert_eq!(s.ward(&b).await.unwrap().protected_until,Some(installed.ends_at));

    // The fixture uses a one-second crop entirely inside actual ward time.
    // Only the crop timestamps are changed, not the immutable ward/events.
    let (plot,id)=plant(&s,&b,"disaster-plant-ward-001").await;
    age(&p,id,installed.starts_at,installed.starts_at+1).await;
    while clock(&p).await<installed.starts_at+1{tokio::time::sleep(std::time::Duration::from_millis(100)).await;}
    assert_eq!(harvest(&s,&b,"disaster-harvest-ward01",plot,id).await,6);
    let effect:i64=sqlx::query_scalar("SELECT exposure_bps FROM dao.disaster_harvests WHERE planting_id=$1")
        .bind(id).fetch_one(&p).await.unwrap();
    assert_eq!(effect,-3500);

    // Late ward: old damage remains; a few seconds of new protection
    // do not undo hours of exposure.
    let (plot,id)=plant(&s,&c,"disaster-plant-late-001").await;
    age(&p,id,now-3600,now-1800).await;
    s.install_ward(&c,&WardCommand{request_id:"disaster-late-ward-001".into()}).await.unwrap();
    assert_eq!(harvest(&s,&c,"disaster-harvest-late01",plot,id).await,3);

    // Actual extraction blocks without labor or deposit debit.
    s.cultivation_command(&d,&CultCommand{request_id:"disaster-miner-choose1".into(),
      action:CultAction::Choose{profession:"miner".into()}}).await.unwrap();
    let before=s.cultivation(&d).await.unwrap();
    assert!(matches!(s.cultivation_command(&d,&CultCommand{request_id:"disaster-block-mine-01".into(),
      action:CultAction::Produce{profession:"miner".into(),runs:1}}).await,Err(StorageError::ExtractionBlocked)));
    let after=s.cultivation(&d).await.unwrap();
    assert_eq!((after.labor_used,after.ore_remaining),(before.labor_used,before.ore_remaining));
    let blocked:bool=sqlx::query_scalar("SELECT dao.disaster_extraction_blocked('north',$1)").bind(now+DAY).fetch_one(&p).await.unwrap();
    assert!(!blocked);
    // The ward operation also rolls back if the needed tool is reserved.
    let tool=s.inventory(&a,0).await.unwrap().batches.into_iter().find(|b|b.item_code=="tool").unwrap().batch_id;
    let ask=s.market_command(&a,&MarketCommand{request_id:"disaster-reserve-tool01".into(),
      action:MarketAction::Sell{batch_id:tool,quantity:1,limit_minor:100000}}).await.unwrap();
    let before=s.farm(&a).await.unwrap().labor_used;
    assert!(matches!(s.install_ward(&a,&WardCommand{request_id:"disaster-no-tool-0001".into()}).await,Err(StorageError::InsufficientStock)));
    assert_eq!(s.farm(&a).await.unwrap().labor_used,before);
    assert_eq!((stock(&s,&a,"wood").await,stock(&s,&a,"ore").await),(3,2));
    s.market_command(&a,&MarketCommand{request_id:"disaster-cancel-tool01".into(),
      action:MarketAction::Cancel{order_id:ask.order_id}}).await.unwrap();

    // Journaled large fixture lot for actual dispatch under compound events.
    let lot:i64=sqlx::query_scalar(
      "WITH b AS (INSERT INTO dao.inventory_batches(character_id,item_code,quantity,expires_at,origin)
       VALUES($1,'rice',45,now()+interval '14 days','disaster_fixture') RETURNING id,character_id,item_code,quantity),
       m AS (INSERT INTO dao.inventory_movements(character_id,batch_id,item_code,delta,kind,operation_id,occurred_at)
       SELECT character_id,id,item_code,quantity,'opening','disaster-fixture',floor(extract(epoch FROM clock_timestamp()))::bigint FROM b RETURNING batch_id)
       SELECT batch_id FROM m"
    ).bind(dv.character_id).fetch_one(&p).await.unwrap();
    let sell=s.market_command(&d,&MarketCommand{request_id:"disaster-sell-rice-001".into(),
      action:MarketAction::Sell{batch_id:lot,quantity:45,limit_minor:20}}).await.unwrap();
    let view=s.market(&a,"rice").await.unwrap();
    assert_eq!(view.asks.iter().find(|o|o.order_id==sell.order_id).unwrap().travel_seconds,57600);
    let buy=s.market_command(&a,&MarketCommand{request_id:"disaster-buy-rice-0001".into(),
      action:MarketAction::Buy{item_code:"rice".into(),quantity:45,limit_minor:50}}).await.unwrap();
    assert_eq!(buy.filled_units,40);
    let trade=s.market_trades(&a).await.unwrap().remove(0);
    assert_eq!(trade.arrival_at-trade.occurred_at,57600);
    assert_eq!(trade.freight_minor,400);
    assert_eq!(s.market(&a,"rice").await.unwrap().reserved_minor,250);
    assert_eq!(s.shipments(&a).await.unwrap()[0].quantity,40);
    assert_eq!(stock(&s,&a,"rice").await,11);
    let rematch=s.market_command(&a,&MarketCommand{request_id:"disaster-match-cap-001".into(),
      action:MarketAction::Match{order_id:buy.order_id}}).await.unwrap();
    assert_eq!(rematch.filled_units,0);
    let used:i32=sqlx::query_scalar("SELECT used FROM dao.route_usage WHERE from_region='north' AND to_region='plains' AND day_number=$1")
        .bind(now/86400).fetch_one(&p).await.unwrap();
    assert_eq!(used,40);
    let restart=Storage::connect(&url).await.unwrap();
    assert_eq!(restart.install_ward(&b,&ward).await.unwrap(),installed);
    assert_eq!(restart.disaster_schedule().await.unwrap(),0);
    assert_eq!(restart.shipments(&a).await.unwrap()[0].status,"pending");
    assert_eq!(restart.farm(&a).await.unwrap().plots.len(),4);
    audit(&p).await;
    println!("Disaster: compound crop -70%, protected -35%, route 40/200, blocked extraction, immutable history, replay and balance verified");
}
