use dao_contracts::{land::{LandAction,LandCommand,LandReceipt},farm::{FarmAction,FarmCommand},
    market::{MarketAction,MarketCommand},Subject};
use dao_storage::{Storage,StorageError};
use dao_engine::land::{DAY,EXPANSION_TERM,EMERGENCY_TERM,RENT_MINOR};
use sqlx::PgPool;

fn command(key:&str,action:LandAction)->LandCommand{LandCommand{request_id:key.into(),action}}
fn rent(key:&str)->LandCommand{command(key,LandAction::Rent{})}
fn emergency(key:&str)->LandCommand{command(key,LandAction::Emergency{})}
fn renew(key:&str,id:i64)->LandCommand{command(key,LandAction::Renew{lease_id:id})}
fn release(key:&str,id:i64)->LandCommand{command(key,LandAction::Return{lease_id:id})}
async fn issue(s:&Storage,a:&Subject,c:LandCommand)->LandReceipt{s.land_command(a,&c).await.unwrap()}
async fn now(p:&PgPool)->i64{
    sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp()))::bigint").fetch_one(p).await.unwrap()
}
async fn wallet(s:&Storage,a:&Subject)->i64{s.character(a).await.unwrap().unwrap().balance_minor}
async fn stock(s:&Storage,a:&Subject,code:&str)->i64{
    s.inventory(a,0).await.unwrap().stock.into_iter().find(|x|x.item_code==code).map(|x|x.usable_units).unwrap_or(0)
}
fn plant(key:&str,plot:i64)->FarmCommand{
    FarmCommand{request_id:key.into(),plot_id:plot,action:FarmAction::Plant{crop:"rice".into()}}
}
fn harvest(key:&str,plot:i64,id:i64)->FarmCommand{
    FarmCommand{request_id:key.into(),plot_id:plot,action:FarmAction::Harvest{planting_id:id}}
}
async fn audit(p:&PgPool){
    let money:i64=sqlx::query_scalar(
      "SELECT (starter_reserve_minor+market_treasury_minor+land_treasury_minor+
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
        UNION ALL SELECT character_id,-fee_minor FROM dao.land_commands
       ), totals AS (SELECT id,sum(delta) AS delta FROM legs GROUP BY id)
       SELECT count(*) FROM dao.wallets w JOIN dao.ledger l ON l.character_id=w.character_id
       LEFT JOIN totals t ON t.id=w.character_id WHERE w.balance_minor<>l.amount_minor+COALESCE(t.delta,0)"
    ).fetch_one(p).await.unwrap();
    assert_eq!(balances,0);
    let treasury:i64=sqlx::query_scalar("SELECT land_treasury_minor FROM dao.world WHERE id=1").fetch_one(p).await.unwrap();
    let fees:i64=sqlx::query_scalar("SELECT COALESCE(sum(fee_minor),0)::bigint FROM dao.land_commands").fetch_one(p).await.unwrap();
    assert_eq!(treasury,fees);
    let stock:i64=sqlx::query_scalar(
      "WITH m AS(SELECT batch_id,character_id,item_code,sum(delta) AS q FROM dao.inventory_movements GROUP BY batch_id,character_id,item_code)
       SELECT count(*) FROM m FULL JOIN dao.inventory_batches b ON b.id=m.batch_id AND b.character_id=m.character_id AND b.item_code=m.item_code
       WHERE COALESCE(m.q,0)<>COALESCE(b.quantity,0)"
    ).fetch_one(p).await.unwrap();
    assert_eq!(stock,0);
    let plot_bad:i64=sqlx::query_scalar("SELECT count(*) FROM dao.land_leases l
      WHERE (SELECT count(*) FROM dao.plots p WHERE p.lease_id=l.id)<>CASE l.kind WHEN 'expansion' THEN 4 ELSE 1 END")
        .fetch_one(p).await.unwrap();
    assert_eq!(plot_bad,0);
    let starter_bad:i64=sqlx::query_scalar("SELECT count(*) FROM dao.characters c
      WHERE (SELECT count(*) FROM dao.plots p WHERE p.character_id=c.id AND p.lease_id IS NULL)<>4")
        .fetch_one(p).await.unwrap();
    assert_eq!(starter_bad,0);
    let loss_bad:i64=sqlx::query_scalar("SELECT count(*) FROM dao.land_forfeitures f JOIN dao.plantings p ON p.id=f.planting_id
      JOIN dao.plots l ON l.id=p.plot_id JOIN dao.land_leases z ON z.id=f.lease_id
      WHERE p.status<>'forfeited' OR p.closed_at<>f.forfeited_at OR f.nominal_yield<>p.yield_units
         OR l.lease_id<>f.lease_id OR z.released_at<>f.forfeited_at OR z.release_reason<>'expired'")
        .fetch_one(p).await.unwrap();
    assert_eq!(loss_bad,0);
    let open_closed:i64=sqlx::query_scalar("SELECT count(*) FROM dao.plantings p JOIN dao.plots l ON l.id=p.plot_id
      JOIN dao.land_leases z ON z.id=l.lease_id WHERE z.released_at IS NOT NULL AND p.status='active'")
        .fetch_one(p).await.unwrap();
    assert_eq!(open_closed,0);
}
#[tokio::test]
#[ignore="requires new disposable dao_land_test"]
async fn finite_land_rent_renewal_emergency_reclamation_and_history(){
    let url=std::env::var("DAO_LAND_TEST_DATABASE_URL").unwrap();
    let p=PgPool::connect(&url).await.unwrap();
    let db:String=sqlx::query_scalar("SELECT current_database()").fetch_one(&p).await.unwrap();
    assert_eq!(db,"dao_land_test");
    let s=Storage::connect(&url).await.unwrap();
    let a=Subject::verified_external("land-test","first").unwrap();
    let b=Subject::verified_external("land-test","second").unwrap();
    let c=Subject::verified_external("land-test","third").unwrap();
    let av=s.provision(&a).await.unwrap();
    let bv=s.provision(&b).await.unwrap();
    s.provision(&c).await.unwrap();
    let initial=s.land(&a).await.unwrap();
    assert_eq!((initial.starter_plots,initial.active_plots,initial.free_expansion,initial.free_emergency),(4,4,500,250));
    assert!(initial.can_rent&&!initial.can_emergency&&initial.leases.is_empty());
    assert!(matches!(s.land_command(&a,&emergency("land-no-event-000001")).await,Err(StorageError::EmergencyUnavailable)));

    let cmd=rent("land-rent-first-0001");
    let mut tasks=Vec::new();
    for _ in 0..8{let s=s.clone();let who=a.clone();let c=cmd.clone();
        tasks.push(tokio::spawn(async move{s.land_command(&who,&c).await.unwrap()}));}
    let first=tasks.remove(0).await.unwrap();
    for t in tasks{assert_eq!(t.await.unwrap(),first);}
    assert_eq!((first.fee_minor,first.labor,first.ends_at-first.occurred_at),(RENT_MINOR,2,EXPANSION_TERM));
    assert_eq!(wallet(&s,&a).await,9860);
    assert_eq!((stock(&s,&a,"wood").await,stock(&s,&a,"ore").await,stock(&s,&a,"tool").await),(1,1,0));
    let v=s.land(&a).await.unwrap();
    assert_eq!((v.active_plots,v.free_expansion),(8,499));
    let tile=(v.leases[0].x,v.leases[0].y);
    assert!(s.tiles(tile.0,tile.1,1,1).await.unwrap()[0].occupied);
    assert_eq!(s.character(&a).await.unwrap().unwrap().plots,8);
    assert_eq!(s.estate(&a).await.unwrap().unwrap().plots,8);
    let farm=s.farm(&a).await.unwrap();
    assert_eq!((farm.plots.len(),farm.labor_used),(8,2));
    assert_eq!(farm.plots.iter().filter(|x|x.lease_ends_at==Some(first.ends_at)).count(),4);
    assert!(matches!(s.land_command(&a,&rent("land-duplicate-rent1")).await,Err(StorageError::LeaseLimit)));
    assert!(matches!(s.land_command(&a,&renew("land-early-renew-01",first.lease_id)).await,Err(StorageError::LeaseLimit)));
    assert!(matches!(s.land_command(&b,&release("land-foreign-return1",first.lease_id)).await,Err(StorageError::LeaseMissing)));
    assert!(matches!(s.land_command(&a,&emergency(&cmd.request_id)).await,Err(StorageError::RequestConflict)));

    // Reserved setup material must cause a complete rollback, including
    // newly allocated plots, rent, wallet and partial material consumption.
    let tool=s.inventory(&b,0).await.unwrap().batches.into_iter().find(|x|x.item_code=="tool").unwrap().batch_id;
    let ask=s.market_command(&b,&MarketCommand{request_id:"land-reserve-tool-01".into(),
      action:MarketAction::Sell{batch_id:tool,quantity:1,limit_minor:100000}}).await.unwrap();
    assert!(matches!(s.land_command(&b,&rent("land-held-tool-00001")).await,Err(StorageError::InsufficientStock)));
    assert_eq!(wallet(&s,&b).await,10000);
    assert_eq!((s.land(&b).await.unwrap().active_plots,s.farm(&b).await.unwrap().labor_used),(4,0));
    assert_eq!((stock(&s,&b,"wood").await,stock(&s,&b,"ore").await),(3,2));
    assert_eq!(s.land(&b).await.unwrap().free_expansion,499);
    s.market_command(&b,&MarketCommand{request_id:"land-cancel-tool-001".into(),
      action:MarketAction::Cancel{order_id:ask.order_id}}).await.unwrap();
    let second=issue(&s,&b,rent("land-rent-second-001")).await;
    let bt=s.land(&b).await.unwrap().leases[0].clone();
    assert_ne!((bt.x,bt.y),tile);
    assert_eq!(s.land(&b).await.unwrap().active_plots,8);
    assert_eq!(wallet(&s,&b).await,9860);

    let rented_plot=farm.plots.iter().find(|x|x.lease_ends_at.is_some()).unwrap().plot_id;
    let original_plant=plant("land-plant-first-001",rented_plot);
    let planted=s.farm_command(&a,&original_plant).await.unwrap();
    assert!(matches!(s.land_command(&a,&release("land-busy-return-01",first.lease_id)).await,Err(StorageError::LeaseOccupied)));
    // Isolated fixture matures the crop without changing its plot owner.
    sqlx::query("UPDATE dao.plantings SET mature_at=planted_at+1,expires_at=planted_at+86401 WHERE id=$1")
        .bind(planted.planting_id).execute(&p).await.unwrap();
    while now(&p).await<=planted.occurred_at{tokio::time::sleep(std::time::Duration::from_millis(100)).await;}
    let harvest_cmd=harvest("land-harvest-first01",rented_plot,planted.planting_id);
    let harvested=s.farm_command(&a,&harvest_cmd).await.unwrap();
    assert_eq!(harvested.inventory_delta,10);

    // Advance only the test lease to the renewal window, leaving immutable
    // rent/harvest receipts intact. A new crop must mature before expiry.
    let near=now(&p).await+300;
    sqlx::query("UPDATE dao.land_leases SET starts_at=$2-$3,ends_at=$2 WHERE id=$1")
        .bind(first.lease_id).bind(near).bind(EXPANSION_TERM).execute(&p).await.unwrap();
    let seeds=stock(&s,&a,"rice_seed").await;
    let labor=s.farm(&a).await.unwrap().labor_used;
    assert!(matches!(s.farm_command(&a,&plant("land-too-late-plant1",rented_plot)).await,Err(StorageError::LeaseExpired)));
    assert_eq!(stock(&s,&a,"rice_seed").await,seeds);
    assert_eq!(s.farm(&a).await.unwrap().labor_used,labor);
    let renewal=renew("land-renew-first-01",first.lease_id);
    let extended=issue(&s,&a,renewal.clone()).await;
    assert_eq!((extended.ends_at,extended.fee_minor,extended.labor),(near+EXPANSION_TERM,140,0));
    assert_eq!(issue(&s,&a,renewal.clone()).await,extended);
    assert_eq!(wallet(&s,&a).await,9720);
    assert!(matches!(s.land_command(&a,&renew("land-renew-again-001",first.lease_id)).await,Err(StorageError::LeaseLimit)));
    let abandoned=s.farm_command(&a,&plant("land-abandoned-crop1",rented_plot)).await.unwrap();

    // Emergency land is separate from starter/regular land, one claim per
    // event even after return. It costs labor but creates no money or goods.
    let t=now(&p).await;
    let _event:i64=sqlx::query_scalar("INSERT INTO dao.disaster_events(cycle,part,region,kind,warning_at,starts_at,ends_at,crop_bps,capacity_loss_bps,delay_seconds,extraction_blocked)
      VALUES(0,0,'plains','flood',$1-93600,$1-7200,$1+172800,-4000,4000,21600,false) RETURNING id")
        .bind(t).fetch_one(&p).await.unwrap();
    assert!(s.land(&a).await.unwrap().can_emergency);
    let crisis=emergency("land-emergency-00001");
    let emergency_lease=issue(&s,&a,crisis.clone()).await;
    assert_eq!((emergency_lease.fee_minor,emergency_lease.labor,emergency_lease.ends_at-emergency_lease.occurred_at),(0,1,EMERGENCY_TERM));
    assert_eq!(s.land(&a).await.unwrap().active_plots,9);
    assert_eq!(wallet(&s,&a).await,9720);
    assert!(matches!(s.land_command(&a,&renew("land-emergency-renew1",emergency_lease.lease_id)).await,Err(StorageError::LeaseLimit)));
    issue(&s,&a,release("land-emergency-return",emergency_lease.lease_id)).await;
    assert!(!s.land(&a).await.unwrap().can_emergency);
    assert!(matches!(s.land_command(&a,&emergency("land-emergency-again1")).await,Err(StorageError::EmergencyUnavailable)));
    assert_eq!(s.land(&a).await.unwrap().active_plots,8);

    // Saturate all unallocated expansion parcels in the disposable fixture.
    // The historical FK protects previously allocated tiles from relabeling.
    sqlx::query("UPDATE dao.world_tiles t SET land_kind='road' WHERE region='plains' AND land_kind='expansion'
      AND NOT EXISTS(SELECT 1 FROM dao.land_leases l WHERE l.x=t.x AND l.y=t.y)")
        .execute(&p).await.unwrap();
    assert_eq!(s.land(&c).await.unwrap().free_expansion,0);
    assert!(matches!(s.land_command(&c,&rent("land-no-parcels-0001")).await,Err(StorageError::LandExhausted)));
    assert_eq!(wallet(&s,&c).await,10000);
    assert_eq!(s.land(&c).await.unwrap().active_plots,4);

    // At exact expiry the farm and estate already hide retired plots. A
    // worker must close the abandoned planting and release the tile once.
    let end=now(&p).await+1;
    sqlx::query("UPDATE dao.land_leases SET ends_at=$2 WHERE id=$1").bind(first.lease_id).bind(end).execute(&p).await.unwrap();
    while now(&p).await<end{tokio::time::sleep(std::time::Duration::from_millis(100)).await;}
    assert_eq!(s.farm(&a).await.unwrap().plots.len(),4);
    assert_eq!(s.character(&a).await.unwrap().unwrap().plots,4);
    assert_eq!(s.estate(&a).await.unwrap().unwrap().plots,4);
    assert!(s.tiles(tile.0,tile.1,1,1).await.unwrap()[0].occupied);
    assert!(matches!(s.farm_command(&a,&harvest("land-expired-harvest",rented_plot,abandoned.planting_id)).await,Err(StorageError::LeaseExpired)));
    assert_eq!(s.farm_command(&a,&harvest_cmd).await.unwrap(),harvested);
    let restart=Storage::connect(&url).await.unwrap();
    let mut workers=Vec::new();
    for _ in 0..8{let s=restart.clone();workers.push(tokio::spawn(async move{s.land_maintenance().await.unwrap()}));}
    let mut reclaimed=0;
    for w in workers{if w.await.unwrap(){reclaimed+=1;}}
    assert_eq!(reclaimed,1);
    assert!(!restart.land_maintenance().await.unwrap());
    assert!(!restart.tiles(tile.0,tile.1,1,1).await.unwrap()[0].occupied);
    let lost=restart.land(&a).await.unwrap().leases.into_iter().find(|x|x.lease_id==first.lease_id).unwrap();
    assert_eq!((lost.released_at,lost.release_reason.as_deref(),lost.lost_plantings),(Some(end),Some("expired"),1));
    let hist=sqlx::query_as::<_,(String,i64)>("SELECT status,closed_at FROM dao.plantings WHERE id=$1")
        .bind(abandoned.planting_id).fetch_one(&p).await.unwrap();
    assert_eq!(hist,("forfeited".into(),end));
    assert_eq!(restart.farm_command(&a,&original_plant).await.unwrap(),planted);
    assert_eq!(restart.land_command(&a,&cmd).await.unwrap(),first);
    assert_eq!(restart.land_command(&a,&renewal).await.unwrap(),extended);
    assert_eq!(restart.land_command(&a,&crisis).await.unwrap(),emergency_lease);

    // Only one parcel remains available. A new holder gets new plot IDs;
    // the previous owner cannot harvest or transfer the old crop.
    let third=issue(&restart,&c,rent("land-reuse-parcel-01")).await;
    let cv=restart.land(&c).await.unwrap();
    let new=&cv.leases[0];
    assert_eq!((new.x,new.y),tile);
    assert_ne!(third.lease_id,first.lease_id);
    assert!(restart.farm(&c).await.unwrap().plots.iter().all(|x|x.plot_id!=rented_plot));
    assert!(matches!(restart.farm_command(&c,&plant("land-old-plot-stolen1",rented_plot)).await,Err(StorageError::PlotMissing)));
    assert_eq!(restart.land(&c).await.unwrap().free_expansion,0);
    // Restore the deterministic map's unused expansion land.
    sqlx::query("UPDATE dao.world_tiles SET land_kind='expansion' WHERE region='plains' AND land_kind='road' AND x%10 IN (6,7)")
        .execute(&p).await.unwrap();
    let before=wallet(&restart,&b).await;
    let back=release("land-empty-return-01",second.lease_id);
    let returned=issue(&restart,&b,back.clone()).await;
    assert_eq!(restart.land_command(&b,&back).await.unwrap(),returned);
    assert_eq!(wallet(&restart,&b).await,before);
    assert_eq!(restart.land(&b).await.unwrap().active_plots,4);
    assert!(!restart.tiles(bt.x,bt.y,1,1).await.unwrap()[0].occupied);
    assert_eq!(restart.character(&a).await.unwrap().unwrap().character_id,av.character_id);
    assert_eq!(restart.character(&b).await.unwrap().unwrap().character_id,bv.character_id);
    assert!(sqlx::query("DELETE FROM dao.land_commands WHERE character_id=$1").bind(av.character_id).execute(&p).await.is_err());
    audit(&p).await;
    println!("Land: 8-way rent/reclaim, finite parcel, atomic setup, emergency eligibility, renewal, exact expiry and preserved plot history verified");
}
