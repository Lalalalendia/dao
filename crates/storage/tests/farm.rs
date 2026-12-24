use dao_contracts::{farm::{FarmAction,FarmCommand,FarmView},Subject};
use dao_storage::{Storage,StorageError};
use sqlx::PgPool;
use std::time::{SystemTime,UNIX_EPOCH};

fn command(key:&str,plot_id:i64,action:FarmAction)->FarmCommand {
    FarmCommand {request_id:key.into(),plot_id,action}
}

fn plant(key:&str,plot:i64,crop:&str)->FarmCommand {
    command(key,plot,FarmAction::Plant{crop:crop.into()})
}

fn stock(v:&FarmView,code:&str)->i64 {
    v.stock.iter().find(|i|i.item_code==code).map(|i|i.quantity).unwrap_or(0)
}

async fn clock(pool:&PgPool)->i64 {
    sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp()))::bigint")
        .fetch_one(pool).await.unwrap()
}

/// Test-only aging through SQL in a disposable database. No time-travel API.
async fn age(pool:&PgPool,id:i64,mature:i64) {
    sqlx::query("UPDATE dao.plantings SET planted_at=$2-1800,mature_at=$2,expires_at=$2+86400 WHERE id=$1")
        .bind(id).bind(mature).execute(pool).await.unwrap();
}

#[tokio::test]
#[ignore = "requires dedicated disposable DAO_TEST_DATABASE_URL (dao_test)"]
async fn farm_concurrency_expiry_labor_restart_and_replay() {
    let url=std::env::var("DAO_TEST_DATABASE_URL").unwrap();
    let pool=PgPool::connect(&url).await.unwrap();
    let db:String=sqlx::query_scalar("SELECT current_database()").fetch_one(&pool).await.unwrap();
    assert_eq!(db,"dao_test","test modifies crop timestamps; dedicated DB required");
    let store=Storage::connect(&url).await.unwrap();
    let serial=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let who=Subject::verified_external("farmtest",&format!("{serial}-owner")).unwrap();
    let other=Subject::verified_external("farmtest",&format!("{serial}-other")).unwrap();
    assert!(matches!(store.farm(&who).await,Err(StorageError::CharacterMissing)));
    let owner=store.provision(&who).await.unwrap();
    store.provision(&other).await.unwrap();
    let initial=store.farm(&who).await.unwrap();
    assert_eq!((initial.plots.len(),initial.labor_used,initial.labor_limit),(4,0,12));
    assert_eq!(stock(&initial,"rice_seed"),6);
    let p=initial.plots[0].plot_id;
    let q=initial.plots[1].plot_id;
    let cmd=plant("farm-plant-replay-0001",p,"rice");
    assert!(matches!(store.farm_command(&other,&cmd).await,Err(StorageError::PlotMissing)));
    assert!(matches!(store.farm_command(&who,&plant("farm-invalid-crop-0001",p,"unknown")).await,Err(StorageError::InvalidCommand)));
    assert!(matches!(store.farm_command(&who,&plant("short",p,"rice")).await,Err(StorageError::InvalidCommand)));

    // Eight simultaneous identical deliveries must return one receipt.
    let mut tasks=Vec::new();
    for _ in 0..8 {
        let s=store.clone(); let a=who.clone(); let c=cmd.clone();
        tasks.push(tokio::spawn(async move{s.farm_command(&a,&c).await.unwrap()}));
    }
    let planted=tasks.remove(0).await.unwrap();
    for t in tasks {assert_eq!(t.await.unwrap(),planted);}
    assert_eq!(planted.inventory_delta,-1);
    let v=store.farm(&who).await.unwrap();
    assert_eq!(v.labor_used,1);
    assert_eq!(stock(&v,"rice_seed"),5);
    assert_eq!(v.plots[0].planting.as_ref().unwrap().state,"growing");
    assert!(matches!(store.farm_command(&who,&plant("farm-plant-another-0001",p,"rice")).await,Err(StorageError::PlotOccupied)));
    assert!(matches!(store.farm_command(&who,&plant(&cmd.request_id,q,"rice")).await,Err(StorageError::RequestConflict)));
    let early=command("farm-harvest-early-0001",p,FarmAction::Harvest{planting_id:planted.planting_id});
    let premature_clear=command("farm-clear-early-000001",p,FarmAction::Clear{planting_id:planted.planting_id});
    assert!(matches!(store.farm_command(&who,&early).await,Err(StorageError::CropNotReady)));
    assert!(matches!(store.farm_command(&who,&premature_clear).await,Err(StorageError::CropNotSpoiled)));
    assert_eq!(store.farm(&who).await.unwrap().labor_used,1);

    // Advance the stored timestamps only; production API always uses DB time.
    let mature=clock(&pool).await-3600;
    age(&pool,planted.planting_id,mature).await;
    assert_eq!(store.farm(&who).await.unwrap().plots[0].planting.as_ref().unwrap().state,"ready");
    // Different request IDs race for the same crop: exactly one harvest.
    let mut harvests=Vec::new();
    for i in 0..8 {
        let s=store.clone();let a=who.clone();
        let c=command(&format!("farm-harvest-race-{i:04}"),p,FarmAction::Harvest{planting_id:planted.planting_id});
        harvests.push(tokio::spawn(async move{(c.clone(),s.farm_command(&a,&c).await)}));
    }
    let mut winner=None;
    for t in harvests {
        let (c,r)=t.await.unwrap();
        match r {
            Ok(receipt)=>{assert!(winner.is_none());winner=Some((c,receipt));}
            Err(StorageError::PlantingMismatch)=>(),
            Err(e)=>panic!("unexpected harvest result: {e:?}"),
        }
    }
    let (harvest_cmd,harvested)=winner.unwrap();
    assert_eq!(harvested.inventory_delta,10);
    let after=store.farm(&who).await.unwrap();
    assert_eq!(after.labor_used,2);
    assert_eq!(stock(&after,"rice"),18);
    assert!(after.plots[0].planting.is_none());
    let batches:Vec<(i32,i64,i64)>=sqlx::query_as(
        "SELECT quantity,extract(epoch FROM created_at)::bigint,extract(epoch FROM expires_at)::bigint
         FROM dao.inventory_batches WHERE origin=$1"
    ).bind(format!("harvest:{}",planted.planting_id)).fetch_all(&pool).await.unwrap();
    assert_eq!(batches,vec![(10,mature,mature+1_209_600)]);
    assert_eq!(store.farm_command(&who,&harvest_cmd).await.unwrap(),harvested);

    // Replant, then replay an old successful action: it must not affect the new crop.
    let next=store.farm_command(&who,&plant("farm-next-planting-0001",p,"rice")).await.unwrap();
    assert_ne!(next.planting_id,planted.planting_id);
    assert_eq!(store.farm_command(&who,&harvest_cmd).await.unwrap(),harvested);
    assert_eq!(store.farm_command(&who,&cmd).await.unwrap(),planted);
    assert!(matches!(store.farm_command(&who,&early).await,Err(StorageError::PlantingMismatch)));
    let restart=Storage::connect(&url).await.unwrap();
    let v=restart.farm(&who).await.unwrap();
    assert_eq!(v.plots[0].planting.as_ref().unwrap().planting_id,next.planting_id);
    assert_eq!(v.labor_used,3);
    assert_eq!(stock(&v,"rice_seed"),4);

    // Spoiled crop cannot produce goods. Clearing it costs no labor.
    age(&pool,next.planting_id,clock(&pool).await-86_401).await;
    let spoil=restart.farm(&who).await.unwrap();
    assert_eq!(spoil.plots[0].planting.as_ref().unwrap().state,"spoiled");
    let late=command("farm-harvest-late-00001",p,FarmAction::Harvest{planting_id:next.planting_id});
    assert!(matches!(restart.farm_command(&who,&late).await,Err(StorageError::CropSpoiled)));
    let clear=command("farm-clear-spoiled-0001",p,FarmAction::Clear{planting_id:next.planting_id});
    let cleared=restart.farm_command(&who,&clear).await.unwrap();
    assert_eq!(cleared.inventory_delta,0);
    assert_eq!(restart.farm_command(&who,&clear).await.unwrap(),cleared);
    let v=restart.farm(&who).await.unwrap();
    assert_eq!(v.labor_used,3);
    assert_eq!(stock(&v,"rice"),18);
    assert!(v.plots[0].planting.is_none());

    // Expired seed lots remain in audit storage but cannot be used.
    sqlx::query("UPDATE dao.inventory_batches SET created_at=now()-interval '2 days',expires_at=now()-interval '1 day'
                 WHERE character_id=$1 AND item_code='wheat_seed'")
        .bind(owner.character_id).execute(&pool).await.unwrap();
    assert_eq!(stock(&restart.farm(&who).await.unwrap(),"wheat_seed"),0);
    assert!(matches!(restart.farm_command(&who,&plant("farm-expired-seed-0001",q,"wheat")).await,Err(StorageError::NoSeed)));
    assert_eq!(restart.farm(&who).await.unwrap().labor_used,3);

    // Spend the remaining nine labor points using real farm operations.
    for i in 0..4 {
        let planted=restart.farm_command(&who,&plant(&format!("farm-herb-plant-{i:04}"),q,"herb")).await.unwrap();
        let t=clock(&pool).await-1;
        age(&pool,planted.planting_id,t).await;
        let h=command(&format!("farm-herb-harvest-{i:04}"),q,FarmAction::Harvest{planting_id:planted.planting_id});
        restart.farm_command(&who,&h).await.unwrap();
    }
    let bamboo=restart.farm_command(&who,&plant("farm-bamboo-final-0001",p,"bamboo")).await.unwrap();
    let v=restart.farm(&who).await.unwrap();
    assert_eq!(v.labor_used,12);
    assert_eq!(stock(&v,"herb"),27);
    assert_eq!(stock(&v,"herb_seed"),0);
    let bamboo_stock=stock(&v,"bamboo_seed");
    assert!(matches!(restart.farm_command(&who,&plant("farm-bamboo-block-0001",q,"bamboo")).await,Err(StorageError::LaborExhausted)));
    age(&pool,bamboo.planting_id,clock(&pool).await-1).await;
    let bh=command("farm-bamboo-harvest-0001",p,FarmAction::Harvest{planting_id:bamboo.planting_id});
    assert!(matches!(restart.farm_command(&who,&bh).await,Err(StorageError::LaborExhausted)));
    let v=restart.farm(&who).await.unwrap();
    assert_eq!(stock(&v,"bamboo_seed"),bamboo_stock);
    assert_eq!(stock(&v,"bamboo"),2);
    assert_eq!(v.labor_used,12);
    // Model a preceding UTC day's spent budget in the isolated DB.
    sqlx::query("UPDATE dao.farm_labor SET day_number=day_number-1 WHERE character_id=$1")
        .bind(owner.character_id).execute(&pool).await.unwrap();
    assert_eq!(restart.farm(&who).await.unwrap().labor_used,0);
    let last=restart.farm_command(&who,&bh).await.unwrap();
    assert_eq!(last.inventory_delta,8);
    assert_eq!(restart.farm(&who).await.unwrap().labor_used,1);
    assert_eq!(stock(&restart.farm(&who).await.unwrap(),"bamboo"),10);

    let (plants,harvests,clears,seed_delta): (i64,i64,i64,i64)=sqlx::query_as(
        "SELECT count(*) FILTER(WHERE kind='plant'),count(*) FILTER(WHERE kind='harvest'),
         count(*) FILTER(WHERE kind='clear'),COALESCE(sum(inventory_delta) FILTER(WHERE kind='plant'),0)
         FROM dao.farm_commands WHERE character_id=$1"
    ).bind(owner.character_id).fetch_one(&pool).await.unwrap();
    assert_eq!((plants,harvests,clears,seed_delta),(7,6,1,-7));
    assert_eq!(restart.character(&who).await.unwrap().unwrap().balance_minor,10_000);
    let other_view=restart.farm(&other).await.unwrap();
    assert_eq!(other_view.labor_used,0);
    assert_eq!(stock(&other_view,"rice_seed"),6);
}
