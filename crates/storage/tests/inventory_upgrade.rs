use dao_contracts::{inventory::{InventoryAction,InventoryCommand},Subject};
use dao_storage::Storage;
use sqlx::{migrate::Migrator,postgres::PgPoolOptions};
use std::time::{SystemTime,UNIX_EPOCH};

#[tokio::test]
#[ignore = "requires a NEW disposable DAO_UPGRADE_TEST_DATABASE_URL database named dao_upgrade_test"]
async fn upgrade_old_world_and_inventory_without_duplicate_grants() {
    let url=std::env::var("DAO_UPGRADE_TEST_DATABASE_URL").unwrap();
    let pool=PgPoolOptions::new().after_connect(|conn,_|Box::pin(async move{
        sqlx::query("SET search_path TO public").execute(conn).await?;
        Ok(())
    })).connect(&url).await.unwrap();
    let db:String=sqlx::query_scalar("SELECT current_database()").fetch_one(&pool).await.unwrap();
    assert_eq!(db,"dao_upgrade_test");
    let exists:bool=sqlx::query_scalar("SELECT to_regclass('public._sqlx_migrations') IS NOT NULL")
        .fetch_one(&pool).await.unwrap();
    assert!(!exists,"upgrade test requires a new empty database");
    let serial=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir=std::env::temp_dir().join(format!("dao-upgrade-{serial}"));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("0001_foundation.sql"),include_str!("../../../migrations/0001_foundation.sql")).unwrap();
    Migrator::new(dir.as_path()).await.unwrap().run(&pool).await.unwrap();

    // Represent a character from FOUNDATION-01 before the world migration.
    let id:i64=sqlx::query_scalar("INSERT INTO dao.characters(subject,region) VALUES('upgrade:player','plains') RETURNING id")
        .fetch_one(&pool).await.unwrap();
    sqlx::query("UPDATE dao.world SET starter_reserve_minor=starter_reserve_minor-10000 WHERE id=1")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO dao.wallets(character_id,balance_minor) VALUES($1,10000)")
        .bind(id).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO dao.plots(character_id,slot) SELECT $1,generate_series(1,4)")
        .bind(id).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO dao.ledger(character_id,kind,amount_minor,source) VALUES($1,'starter_grant',10000,'starter_reserve')")
        .bind(id).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO dao.events(character_id,kind) VALUES($1,'character_created')")
        .bind(id).execute(&pool).await.unwrap();
    let seed_id:i64=sqlx::query_scalar(
        "INSERT INTO dao.inventory_batches(character_id,item_code,quantity,expires_at,origin)
         VALUES($1,'rice_seed',5,now()+interval '180 days','starter_grant') RETURNING id"
    ).bind(id).fetch_one(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO dao.inventory_batches(character_id,item_code,quantity,created_at,expires_at,origin) VALUES
         ($1,'rice',8,now(),now()+interval '14 days','starter_grant'),
         ($1,'herb',3,now()-interval '2 days',now()-interval '1 day','starter_grant')"
    ).bind(id).execute(&pool).await.unwrap();

    std::fs::write(dir.join("0002_world.sql"),include_str!("../../../migrations/0002_world.sql")).unwrap();
    std::fs::write(dir.join("0003_farm.sql"),include_str!("../../../migrations/0003_farm.sql")).unwrap();
    Migrator::new(dir.as_path()).await.unwrap().run(&pool).await.unwrap();
    let estate:i64=sqlx::query_scalar("SELECT count(*) FROM dao.world_tiles WHERE starter_owner_id=$1")
        .bind(id).fetch_one(&pool).await.unwrap();
    assert_eq!(estate,1,"existing player must be assigned one protected parcel");
    let plot:i64=sqlx::query_scalar("SELECT id FROM dao.plots WHERE character_id=$1 AND slot=1")
        .bind(id).fetch_one(&pool).await.unwrap();
    let now:i64=sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp()))::bigint")
        .fetch_one(&pool).await.unwrap();
    let planting:i64=sqlx::query_scalar(
        "INSERT INTO dao.plantings(plot_id,crop_code,planted_at,mature_at,expires_at,yield_units,shelf_seconds)
         VALUES($1,'rice',$2,$2+1800,$2+88200,10,1209600) RETURNING id"
    ).bind(plot).bind(now).fetch_one(&pool).await.unwrap();
    // The existing 5 seeds already reflect a historical debit of one.
    sqlx::query(
        "INSERT INTO dao.farm_commands(character_id,request_id,plot_id,action_key,planting_id,kind,crop_code,item_code,
           inventory_delta,batch_id,occurred_at)
         VALUES($1,'upgrade-old-plant-0001',$2,'plant:rice',$3,'plant','rice','rice_seed',-1,$4,$5)"
    ).bind(id).bind(plot).bind(planting).bind(seed_id).bind(now).execute(&pool).await.unwrap();

    // Historical harvest receipts from ten previous days. Their produce
    // has already been consumed; the opening stock above is authoritative.
    // These are pre-title database fixtures, not a public grant API.
    for n in 1..=10_i64{
        let at=(now/86400-n)*86400+3600;
        let old:i64=sqlx::query_scalar(
          "INSERT INTO dao.plantings(plot_id,crop_code,planted_at,mature_at,expires_at,yield_units,shelf_seconds,status,closed_at)
           VALUES($1,'rice',$2-1800,$2,$2+86400,10,1209600,'harvested',$2) RETURNING id"
        ).bind(plot).bind(at).fetch_one(&pool).await.unwrap();
        sqlx::query("INSERT INTO dao.farm_commands(character_id,request_id,plot_id,action_key,planting_id,kind,crop_code,item_code,
           inventory_delta,batch_id,occurred_at) VALUES($1,$2,$3,$4,$5,'harvest','rice','rice',10,$6,$7)")
           .bind(id).bind(format!("historical-harvest-{n:04}")).bind(plot).bind(format!("harvest:{old}"))
           .bind(old).bind(1_000_000+n).bind(at).execute(&pool).await.unwrap();
    }

    // Real new storage migrator must apply 0004 through 0015, preserving old rows.
    let store=Storage::connect(&url).await.unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let who=Subject::verified_external("upgrade","player").unwrap();
    assert!(store.npcs().await.unwrap().is_empty());
    let npc:bool=sqlx::query_scalar("SELECT is_npc FROM dao.characters WHERE id=$1")
        .bind(id).fetch_one(&pool).await.unwrap();
    assert!(!npc);
    assert!(store.weather().await.unwrap().events.is_empty());
    assert_eq!(store.ward(&who).await.unwrap().protected_until,None);
    let cult=store.cultivation(&who).await.unwrap();
    assert_eq!((cult.stage,cult.xp,cult.profession),(0,0,None));
    assert_eq!((cult.ore_remaining,cult.wood_remaining),(7200,7200));
    let before=store.inventory(&who,0).await.unwrap();
    assert_eq!(before.batches.len(),3);
    assert!(before.batches.iter().all(|b|b.reserved_units==0));
    let log=store.inventory_ledger(&who,0).await.unwrap();
    assert_eq!(log.movements.len(),3);
    assert!(log.movements.iter().all(|m|m.kind=="opening"));
    assert_eq!(log.movements.iter().map(|m|m.delta).sum::<i32>(),16);
    assert_eq!(before.stock.iter().find(|s|s.item_code=="rice_seed").unwrap().usable_units,5);
    assert_eq!(before.stock.iter().find(|s|s.item_code=="herb").unwrap().expired_units,3);
    let old_count:i64=sqlx::query_scalar("SELECT count(*) FROM dao.farm_commands WHERE character_id=$1")
        .bind(id).fetch_one(&pool).await.unwrap();
    assert_eq!(old_count,11);
    let titles=store.titles(&who).await.unwrap();
    assert_eq!((titles.hidden_count,titles.score),(4,20));
    assert_eq!(titles.earned.len(),1);
    assert_eq!((titles.earned[0].code.as_str(),titles.earned[0].tier,titles.earned[0].progress),("farmer",1,10));
    assert!(titles.slots.iter().all(|s|s.code.is_none()));
    assert_eq!(store.provision(&who).await.unwrap().balance_minor,10_000);
    assert_eq!(store.estate(&who).await.unwrap().unwrap().plots,4);
    let reserve:i64=sqlx::query_scalar("SELECT starter_reserve_minor FROM dao.world WHERE id=1")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(reserve,9_990_000);

    let cmd=InventoryCommand{request_id:"upgrade-new-seeds-0001".into(),
        action:InventoryAction::MakeSeeds{crop:"rice".into(),runs:1}};
    assert_eq!(store.inventory_command(&who,&cmd).await.unwrap().output_units,4);
    let restarted=Storage::connect(&url).await.unwrap();
    let titles=restarted.titles(&who).await.unwrap();
    assert_eq!(titles.earned.len(),1);
    assert_eq!(titles.earned[0].progress,10);
    assert_eq!(titles.score,21);
    assert!(restarted.sects().await.unwrap().is_empty());
    assert!(restarted.sect_rank().await.unwrap().is_empty());
    let land=restarted.land(&who).await.unwrap();
    assert_eq!((land.starter_plots,land.active_plots),(4,4));
    assert!(land.leases.is_empty());
    let carrier=restarted.carrier(&who).await.unwrap();
    assert_eq!((carrier.active,carrier.earned_minor),(0,0));
    assert!(carrier.jobs.is_empty());
    assert!(restarted.sect(&who).await.unwrap().home.is_none());
    let final_view=restarted.inventory(&who,0).await.unwrap();
    assert_eq!(final_view.stock.iter().find(|s|s.item_code=="rice_seed").unwrap().usable_units,9);
    assert_eq!(final_view.stock.iter().find(|s|s.item_code=="rice").unwrap().usable_units,3);
    let history=restarted.inventory_ledger(&who,0).await.unwrap();
    assert_eq!(history.movements.len(),5);
    let versions:Vec<i64>=sqlx::query_scalar("SELECT version FROM public._sqlx_migrations WHERE success ORDER BY version")
        .fetch_all(&pool).await.unwrap();
    assert_eq!(versions,vec![1,2,3,4,5,6,7,8,9,10,11,12,13,14,15]);
    let bad:i64=sqlx::query_scalar(
        "WITH m AS (SELECT batch_id,sum(delta) AS q FROM dao.inventory_movements GROUP BY batch_id)
         SELECT count(*) FROM m FULL JOIN dao.inventory_batches b ON b.id=m.batch_id
         WHERE COALESCE(m.q,0)<>COALESCE(b.quantity,0)"
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(bad,0);
}
