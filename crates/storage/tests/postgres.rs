use dao_contracts::Subject;
use dao_engine::STARTER_BALANCE_MINOR;
use dao_storage::{Storage, StorageError};
use sqlx::PgPool;
use std::time::{SystemTime, UNIX_EPOCH};

#[tokio::test]
#[ignore = "requires a dedicated DAO_TEST_DATABASE_URL"]
async fn concurrent_grant_restart_and_exhaustion() {
    let url = std::env::var("DAO_TEST_DATABASE_URL").expect("dedicated test database required");
    let store = Storage::connect(&url).await.unwrap();
    let pool = PgPool::connect(&url).await.unwrap();
    let serial = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let subject = Subject::verified_external("test", &serial.to_string()).unwrap();
    let before: i64 = sqlx::query_scalar("SELECT starter_reserve_minor FROM dao.world WHERE id=1")
        .fetch_one(&pool).await.unwrap();
    assert!(store.character(&subject).await.unwrap().is_none());

    let mut tasks = Vec::new();
    for _ in 0..8 {
        let s = store.clone();
        let who = subject.clone();
        tasks.push(tokio::spawn(async move { s.provision(&who).await.unwrap() }));
    }
    let first = tasks.remove(0).await.unwrap();
    for task in tasks {
        assert_eq!(task.await.unwrap(), first);
    }
    assert_eq!(first.balance_minor, 10_000);
    assert_eq!(first.plots, 4);
    assert_eq!(first.fresh_seed_units, 17);

    let after: i64 = sqlx::query_scalar("SELECT starter_reserve_minor FROM dao.world WHERE id=1")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(before - after, STARTER_BALANCE_MINOR);
    let grants: i64 = sqlx::query_scalar("SELECT count(*) FROM dao.ledger WHERE character_id=$1")
        .bind(first.character_id).fetch_one(&pool).await.unwrap();
    assert_eq!(grants, 1);
    let batches: i64 = sqlx::query_scalar("SELECT count(*) FROM dao.inventory_batches WHERE character_id=$1")
        .bind(first.character_id).fetch_one(&pool).await.unwrap();
    assert_eq!(batches, 12);
    drop(store);
    let restarted = Storage::connect(&url).await.unwrap();
    assert_eq!(restarted.character(&subject).await.unwrap(), Some(first.clone()));
    assert_eq!(restarted.provision(&subject).await.unwrap(), first);

    // This test must never run against a real world.
    sqlx::query("UPDATE dao.world SET starter_reserve_minor=0 WHERE id=1")
        .execute(&pool).await.unwrap();
    let other = Subject::verified_external("test", &format!("{serial}-empty")).unwrap();
    let result = restarted.provision(&other).await;
    sqlx::query("UPDATE dao.world SET starter_reserve_minor=$1 WHERE id=1")
        .bind(after).execute(&pool).await.unwrap();
    assert!(matches!(result, Err(StorageError::ReserveExhausted)));
    assert!(restarted.character(&other).await.unwrap().is_none());
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM dao.characters WHERE subject=$1")
        .bind(other.as_str()).fetch_one(&pool).await.unwrap();
    assert_eq!(count, 0);
}
