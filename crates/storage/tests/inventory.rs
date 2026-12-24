use dao_contracts::{
    farm::{FarmAction,FarmCommand},
    inventory::{InventoryAction,InventoryCommand,InventoryView},
    Subject,
};
use dao_storage::{Storage,StorageError};
use sqlx::PgPool;
use std::collections::BTreeSet;
use std::time::{SystemTime,UNIX_EPOCH};

fn seeds(key:&str,crop:&str,runs:i32)->InventoryCommand {
    InventoryCommand{request_id:key.into(),action:InventoryAction::MakeSeeds{crop:crop.into(),runs}}
}
fn discard(key:&str)->InventoryCommand {
    InventoryCommand{request_id:key.into(),action:InventoryAction::DiscardExpired}
}
fn balance(v:&InventoryView,code:&str)->(i64,i64) {
    v.stock.iter().find(|x|x.item_code==code)
        .map(|x|(x.usable_units,x.expired_units)).unwrap_or((0,0))
}
async fn reconcile(pool:&PgPool) {
    let bad:i64=sqlx::query_scalar(
        "WITH movements AS (
           SELECT batch_id,character_id,item_code,sum(delta) AS quantity
           FROM dao.inventory_movements GROUP BY batch_id,character_id,item_code
         )
         SELECT count(*) FROM movements m FULL OUTER JOIN dao.inventory_batches b
           ON b.id=m.batch_id AND b.character_id=m.character_id AND b.item_code=m.item_code
         WHERE COALESCE(m.quantity,0)<>COALESCE(b.quantity,0)"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(bad,0,"inventory journal must reconcile for every batch and owner");
}

#[tokio::test]
#[ignore = "requires dedicated disposable DAO_TEST_DATABASE_URL (dao_test)"]
async fn seed_conversion_concurrency_expiry_and_ledger() {
    let url=std::env::var("DAO_TEST_DATABASE_URL").unwrap();
    let pool=PgPool::connect(&url).await.unwrap();
    let db:String=sqlx::query_scalar("SELECT current_database()").fetch_one(&pool).await.unwrap();
    assert_eq!(db,"dao_test");
    let store=Storage::connect(&url).await.unwrap();
    let serial=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let who=Subject::verified_external("invtest",&format!("{serial}-owner")).unwrap();
    let other=Subject::verified_external("invtest",&format!("{serial}-other")).unwrap();
    assert!(matches!(store.inventory(&who,0).await,Err(StorageError::CharacterMissing)));
    let owner=store.provision(&who).await.unwrap();
    store.provision(&other).await.unwrap();
    let initial=store.inventory(&who,0).await.unwrap();
    assert_eq!(initial.batches.len(),12);
    assert_eq!(balance(&initial,"rice"),(8,0));
    assert_eq!(balance(&initial,"rice_seed"),(6,0));
    assert_eq!(initial.labor_used,0);
    let initial_log=store.inventory_ledger(&who,0).await.unwrap();
    assert_eq!(initial_log.movements.len(),12);
    assert!(initial_log.movements.iter().all(|m|m.kind=="starter_grant" && m.delta>0));
    let starter_rice=initial.batches.iter().find(|b|b.item_code=="rice").unwrap().batch_id;
    assert!(matches!(store.inventory(&who,-1).await,Err(StorageError::InvalidCommand)));
    assert!(matches!(store.inventory_command(&who,&seeds("inventory-invalid-runs", "rice",11)).await,Err(StorageError::InvalidCommand)));
    assert!(matches!(store.inventory_command(&who,&seeds("inventory-too-few-herbs", "herb",1)).await,Err(StorageError::InsufficientStock)));
    assert_eq!(store.inventory(&who,0).await.unwrap().labor_used,0);

    // Create a second rice lot through the real farm commands. It matures
    // earlier than the starter lot was granted, solely to test FEFO.
    let p=store.farm(&who).await.unwrap().plots[0].plot_id;
    let planted=store.farm_command(&who,&FarmCommand {
        request_id:"inventory-plant-rice-0001".into(),plot_id:p,
        action:FarmAction::Plant{crop:"rice".into()},
    }).await.unwrap();
    let at:i64=sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp()))::bigint")
        .fetch_one(&pool).await.unwrap();
    let mature=at-3600;
    sqlx::query("UPDATE dao.plantings SET planted_at=$2-1800,mature_at=$2,expires_at=$2+86400 WHERE id=$1")
        .bind(planted.planting_id).bind(mature).execute(&pool).await.unwrap();
    let harvested=store.farm_command(&who,&FarmCommand{
        request_id:"inventory-harvest-rice-01".into(),plot_id:p,
        action:FarmAction::Harvest{planting_id:planted.planting_id},
    }).await.unwrap();
    assert_eq!(harvested.inventory_delta,10);
    let before=store.inventory(&who,0).await.unwrap();
    assert_eq!(balance(&before,"rice"),(18,0));
    let harvest_rice=before.batches.iter().find(|b|b.origin==format!("harvest:{}",planted.planting_id)).unwrap().batch_id;

    // Eight identical commands consume only fifteen rice, crossing two lots.
    let cmd=seeds("inventory-make-rice-0001","rice",3);
    let mut tasks=Vec::new();
    for _ in 0..8 {
        let s=store.clone();let a=who.clone();let c=cmd.clone();
        tasks.push(tokio::spawn(async move{s.inventory_command(&a,&c).await.unwrap()}));
    }
    let made=tasks.remove(0).await.unwrap();
    for t in tasks {assert_eq!(t.await.unwrap(),made);}
    assert_eq!((made.input_units,made.output_units,made.runs),(15,12,3));
    let after=store.inventory(&who,0).await.unwrap();
    assert_eq!(balance(&after,"rice"),(3,0));
    assert_eq!(balance(&after,"rice_seed"),(17,0));
    assert_eq!(after.labor_used,5);
    assert!(!after.batches.iter().any(|b|b.batch_id==harvest_rice));
    assert_eq!(after.batches.iter().find(|b|b.batch_id==starter_rice).unwrap().quantity,3);
    let output=after.batches.iter().find(|b|Some(b.batch_id)==made.output_batch_id).unwrap();
    assert_eq!(output.quantity,12);
    assert_eq!(output.expires_at,Some(made.occurred_at+15_552_000));
    let log=store.inventory_ledger(&who,0).await.unwrap();
    let input=log.movements.iter().filter(|m|m.operation_id==cmd.request_id&&m.kind=="seed_input")
        .map(|m|(m.batch_id,m.delta)).collect::<Vec<_>>();
    assert_eq!(input,vec![(harvest_rice,-10),(starter_rice,-5)]);
    assert!(matches!(store.inventory_command(&who,&seeds(&cmd.request_id,"rice",2)).await,Err(StorageError::RequestConflict)));
    assert!(matches!(store.inventory_command(&who,&discard(&cmd.request_id)).await,Err(StorageError::RequestConflict)));
    assert!(matches!(store.inventory_command(&who,&seeds("inventory-rice-empty-001","rice",1)).await,Err(StorageError::InsufficientStock)));
    assert_eq!(store.inventory(&who,0).await.unwrap().labor_used,5);

    // Eight different request IDs compete for the same five wheat.
    let mut racers=Vec::new();
    for n in 0..8 {
        let s=store.clone();let a=who.clone();
        let c=seeds(&format!("inventory-wheat-race-{n:04}"),"wheat",1);
        racers.push(tokio::spawn(async move{s.inventory_command(&a,&c).await}));
    }
    let mut successes=0;
    for r in racers {
        match r.await.unwrap() {
            Ok(x)=>{assert_eq!(x.output_units,4);successes+=1;}
            Err(StorageError::InsufficientStock)=>(),
            Err(e)=>panic!("unexpected seed race result: {e:?}"),
        }
    }
    assert_eq!(successes,1);
    let after=store.inventory(&who,0).await.unwrap();
    assert_eq!(balance(&after,"wheat"),(0,0));
    assert_eq!(balance(&after,"wheat_seed"),(8,0));
    assert_eq!(after.labor_used,6);
    // Even when sufficient input is available, a command cannot exceed the daily cap.
    assert!(matches!(store.inventory_command(&who,&seeds("inventory-labor-limit-1","rice",7)).await,Err(StorageError::LaborExhausted)));

    // Expiration alone changes usability, not physical quantities or journal.
    sqlx::query("UPDATE dao.inventory_batches SET created_at=now()-interval '2 days',expires_at=now()-interval '1 day'
                 WHERE character_id=$1 AND item_code='herb'")
        .bind(owner.character_id).execute(&pool).await.unwrap();
    let v=store.inventory(&who,0).await.unwrap();
    assert_eq!(balance(&v,"herb"),(0,3));
    assert!(v.batches.iter().any(|b|b.item_code=="herb"&&b.expired));
    assert!(matches!(store.inventory_command(&who,&seeds("inventory-expired-herb-1","herb",1)).await,Err(StorageError::InsufficientStock)));
    reconcile(&pool).await;

    // Add 101 explicitly journaled expired fixture lots to test batch bounds.
    // These are isolated test data, not a production grant API.
    sqlx::query(
        "WITH fixture AS (
           INSERT INTO dao.inventory_batches(character_id,item_code,quantity,created_at,expires_at,origin)
           SELECT $1,'herb',1,now()-interval '2 days',now()-interval '1 day','test_fixture'
           FROM generate_series(1,101) RETURNING id,character_id,item_code,quantity
         )
         INSERT INTO dao.inventory_movements(character_id,batch_id,item_code,delta,kind,operation_id,occurred_at)
         SELECT character_id,id,item_code,quantity,'opening','test-fixture',
           floor(extract(epoch FROM clock_timestamp()))::bigint FROM fixture"
    ).bind(owner.character_id).execute(&pool).await.unwrap();
    let page1=store.inventory(&who,0).await.unwrap();
    assert_eq!(page1.batches.len(),100);
    assert_eq!(balance(&page1,"herb"),(0,104));
    let page2=store.inventory(&who,page1.next_after_id.unwrap()).await.unwrap();
    assert!(page2.next_after_id.is_none());
    let mut ids=BTreeSet::new();
    for b in page1.batches.iter().chain(page2.batches.iter()) {assert!(ids.insert(b.batch_id));}
    let journal1=store.inventory_ledger(&who,0).await.unwrap();
    assert_eq!(journal1.movements.len(),100);
    let journal2=store.inventory_ledger(&who,journal1.next_after_id.unwrap()).await.unwrap();
    assert!(journal2.movements.first().unwrap().movement_id>journal1.movements.last().unwrap().movement_id);

    let clean=discard("inventory-discard-expired-1");
    let mut tasks=Vec::new();
    for _ in 0..8 {
        let s=store.clone();let a=who.clone();let c=clean.clone();
        tasks.push(tokio::spawn(async move{s.inventory_command(&a,&c).await.unwrap()}));
    }
    let first=tasks.remove(0).await.unwrap();
    for t in tasks {assert_eq!(t.await.unwrap(),first);}
    assert_eq!(first.discarded_batches,100);
    // The starter herb and 99 one-unit lots are the oldest; no fresh lots removed.
    assert_eq!(first.discarded_units,102);
    assert_eq!(balance(&store.inventory(&who,0).await.unwrap(),"herb"),(0,2));
    let second=store.inventory_command(&who,&discard("inventory-discard-expired-2")).await.unwrap();
    assert_eq!((second.discarded_batches,second.discarded_units),(2,2));
    let empty=store.inventory_command(&who,&discard("inventory-discard-expired-3")).await.unwrap();
    assert_eq!((empty.discarded_batches,empty.discarded_units),(0,0));
    let restarted=Storage::connect(&url).await.unwrap();
    assert_eq!(restarted.inventory_command(&who,&clean).await.unwrap(),first);
    assert_eq!(restarted.inventory_command(&who,&cmd).await.unwrap(),made);
    let final_view=restarted.inventory(&who,0).await.unwrap();
    assert_eq!(balance(&final_view,"rice"),(3,0));
    assert_eq!(balance(&final_view,"rice_seed"),(17,0));
    assert_eq!(balance(&final_view,"herb"),(0,0));
    assert_eq!(final_view.labor_used,6);
    assert_eq!(balance(&restarted.inventory(&other,0).await.unwrap(),"herb"),(3,0));
    assert_eq!(restarted.character(&who).await.unwrap().unwrap().balance_minor,10_000);
    assert!(sqlx::query("UPDATE dao.inventory_movements SET delta=delta+1 WHERE id=$1")
        .bind(initial_log.movements[0].movement_id).execute(&pool).await.is_err());
    assert!(sqlx::query("DELETE FROM dao.inventory_movements WHERE id=$1")
        .bind(initial_log.movements[0].movement_id).execute(&pool).await.is_err());
    reconcile(&pool).await;
}
