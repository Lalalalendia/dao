use dao_contracts::Subject;
use dao_engine::{world::tile_spec, STARTER_BALANCE_MINOR};
use dao_storage::{Storage, StorageError};
use sqlx::PgPool;
use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

#[tokio::test]
#[ignore = "requires dedicated disposable DAO_TEST_DATABASE_URL (dao_test)"]
async fn finite_map_concurrent_claim_and_rollback() {
    let url = std::env::var("DAO_TEST_DATABASE_URL").unwrap();
    let pool = PgPool::connect(&url).await.unwrap();
    let db: String = sqlx::query_scalar("SELECT current_database()").fetch_one(&pool).await.unwrap();
    assert_eq!(db, "dao_test", "destructive test requires disposable database");
    let store = Storage::connect(&url).await.unwrap();

    let tiles = sqlx::query_as::<_, (i32,i32,String,String)>(
        "SELECT x,y,region,land_kind FROM dao.world_tiles ORDER BY y,x"
    ).fetch_all(&pool).await.unwrap();
    assert_eq!(tiles.len(), 10_000);
    for (x,y,region,kind) in tiles {
        assert_eq!(tile_spec(x,y), Some((region.as_str(),kind.as_str())));
    }
    assert_eq!(store.tiles(80,80,20,20).await.unwrap().len(),400);
    assert!(matches!(store.tiles(81,80,20,20).await,Err(StorageError::InvalidWindow)));
    assert!(matches!(store.tiles(0,0,21,20).await,Err(StorageError::InvalidWindow)));

    let serial=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let before:i64=sqlx::query_scalar("SELECT starter_reserve_minor FROM dao.world WHERE id=1")
        .fetch_one(&pool).await.unwrap();
    let mut tasks=Vec::new();
    for i in 0..8 {
        let s=store.clone();
        let who=Subject::verified_external("maptest",&format!("{serial}-{i}")).unwrap();
        tasks.push(tokio::spawn(async move {
            let first=s.provision(&who).await.unwrap();
            let estate=s.estate(&who).await.unwrap().unwrap();
            assert_eq!(estate.region,first.region);
            assert_eq!(estate.plots,4);
            assert_eq!(s.provision(&who).await.unwrap(),first);
            assert_eq!(s.estate(&who).await.unwrap(),Some(estate.clone()));
            estate
        }));
    }
    let mut coords=BTreeSet::new();
    for t in tasks {
        let estate=t.await.unwrap();
        assert!(coords.insert((estate.x,estate.y)));
        let tile=store.tiles(estate.x,estate.y,1,1).await.unwrap().pop().unwrap();
        assert!(tile.occupied);
        assert_eq!(tile.kind,"starter");
    }
    let after:i64=sqlx::query_scalar("SELECT starter_reserve_minor FROM dao.world WHERE id=1")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(before-after,8*STARTER_BALANCE_MINOR);
    let broken:i64=sqlx::query_scalar(
        "SELECT count(*) FROM dao.characters c WHERE NOT EXISTS
         (SELECT 1 FROM dao.world_tiles t WHERE t.starter_owner_id=c.id AND t.region=c.region)"
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(broken,0);

    // Exhaust only the unclaimed starter parcels in the disposable test DB.
    sqlx::query("UPDATE dao.world_tiles SET land_kind='expansion'
                 WHERE region='plains' AND land_kind='starter' AND starter_owner_id IS NULL")
        .execute(&pool).await.unwrap();
    let blocked=Subject::verified_external("maptest",&format!("{serial}-blocked")).unwrap();
    let result=store.provision(&blocked).await;
    sqlx::query("UPDATE dao.world_tiles SET land_kind='starter'
                 WHERE region='plains' AND x%10<6 AND starter_owner_id IS NULL")
        .execute(&pool).await.unwrap();
    assert!(matches!(result,Err(StorageError::LandExhausted)));
    assert!(store.character(&blocked).await.unwrap().is_none());
    assert!(store.estate(&blocked).await.unwrap().is_none());
    let remaining:i64=sqlx::query_scalar("SELECT starter_reserve_minor FROM dao.world WHERE id=1")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(remaining,after);
    let leftovers:i64=sqlx::query_scalar("SELECT count(*) FROM dao.characters WHERE subject=$1")
        .bind(blocked.as_str()).fetch_one(&pool).await.unwrap();
    assert_eq!(leftovers,0);
}
