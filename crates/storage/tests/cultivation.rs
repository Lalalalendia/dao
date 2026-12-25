use dao_contracts::{cultivation::{CultAction,CultCommand,CultReceipt},farm::{FarmAction,FarmCommand},
    market::{MarketAction,MarketCommand},Subject};
use dao_storage::{Storage,StorageError};
use sqlx::PgPool;
use std::time::{SystemTime,UNIX_EPOCH};

fn cmd(key:&str,action:CultAction)->CultCommand{
    CultCommand{request_id:key.into(),action}
}
fn choose(key:&str,p:&str)->CultCommand{cmd(key,CultAction::Choose{profession:p.into()})}
fn train(key:&str,accelerated:bool)->CultCommand{cmd(key,CultAction::Train{accelerated})}
fn make(key:&str,p:&str,runs:i32)->CultCommand{cmd(key,CultAction::Produce{profession:p.into(),runs})}
async fn issue(s:&Storage,a:&Subject,c:CultCommand)->CultReceipt{s.cultivation_command(a,&c).await.unwrap()}
async fn stock(s:&Storage,a:&Subject,code:&str)->i64{
    s.inventory(a,0).await.unwrap().stock.into_iter().find(|x|x.item_code==code)
        .map(|x|x.usable_units).unwrap_or(0)
}
async fn audit(pool:&PgPool){
    let bad:i64=sqlx::query_scalar(
        "WITH m AS (SELECT batch_id,character_id,item_code,sum(delta) AS q FROM dao.inventory_movements
         GROUP BY batch_id,character_id,item_code)
         SELECT count(*) FROM m FULL JOIN dao.inventory_batches b
         ON b.id=m.batch_id AND b.character_id=m.character_id AND b.item_code=m.item_code
         WHERE COALESCE(m.q,0)<>COALESCE(b.quantity,0)"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(bad,0);
    let extraction:i64=sqlx::query_scalar(
        "SELECT count(*) FROM dao.profession_deposits d WHERE d.remaining+
          (SELECT COALESCE(sum(c.output_units),0) FROM dao.cultivation_commands c
           WHERE c.kind='produce' AND c.output_item=d.item_code AND c.region=d.region)<>7200"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(extraction,0);
    let money:i64=sqlx::query_scalar(
        "SELECT (starter_reserve_minor+market_treasury_minor+
         (SELECT COALESCE(sum(balance_minor),0) FROM dao.wallets)+
         (SELECT COALESCE(sum(reserved_minor),0) FROM dao.market_orders))::bigint FROM dao.world WHERE id=1"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(money,10_000_000);
}
async fn reset_day(pool:&PgPool,id:i64){
    // Isolated fixture: move used labor/training to an earlier unused day.
    // No production endpoint modifies time or resets budgets.
    for table in ["farm_labor","cultivation_training"]{
        let q=format!("UPDATE dao.{table} SET day_number=(SELECT COALESCE(min(day_number),10000)-1 FROM dao.{table} WHERE character_id=$1)
          WHERE character_id=$1 AND day_number=floor(extract(epoch FROM clock_timestamp())/86400)::bigint");
        sqlx::query(&q).bind(id).execute(pool).await.unwrap();
    }
}
async fn grant_fixture(pool:&PgPool,id:i64,code:&str,n:i32){
    // Journaled test stock, never a game command.
    sqlx::query(
        "WITH b AS (INSERT INTO dao.inventory_batches(character_id,item_code,quantity,expires_at,origin)
        VALUES($1,$2,$3,now()+interval '14 days','cult_fixture') RETURNING id,character_id,item_code,quantity)
        INSERT INTO dao.inventory_movements(character_id,batch_id,item_code,delta,kind,operation_id,occurred_at)
        SELECT character_id,id,item_code,quantity,'opening','cult-fixture',
           floor(extract(epoch FROM clock_timestamp()))::bigint FROM b"
    ).bind(id).bind(code).bind(n).execute(pool).await.unwrap();
}

#[tokio::test]
#[ignore="requires disposable dao_test"]
async fn cultivation_progression_professions_concurrent_commands_and_rollback(){
    let url=std::env::var("DAO_TEST_DATABASE_URL").unwrap();
    let pool=PgPool::connect(&url).await.unwrap();
    let db:String=sqlx::query_scalar("SELECT current_database()").fetch_one(&pool).await.unwrap();
    assert_eq!(db,"dao_test");
    let s=Storage::connect(&url).await.unwrap();
    let serial=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let a=Subject::verified_external("culttest",&format!("{serial}-farmer")).unwrap();
    let b=Subject::verified_external("culttest",&format!("{serial}-miner")).unwrap();
    let c=Subject::verified_external("culttest",&format!("{serial}-alchemist")).unwrap();
    let d=Subject::verified_external("culttest",&format!("{serial}-tool")).unwrap();
    let av=s.provision(&a).await.unwrap();
    let bv=s.provision(&b).await.unwrap();
    let cv=s.provision(&c).await.unwrap();
    let dv=s.provision(&d).await.unwrap();
    let initial=s.cultivation(&a).await.unwrap();
    assert_eq!((initial.stage,initial.xp,initial.profession,initial.training_used),(0,0,None,0));
    assert_eq!(initial.next_threshold,Some(8));
    assert!(matches!(s.cultivation_command(&a,&make("cult-no-profession-0001","miner",1)).await,Err(StorageError::ProfessionLocked)));
    assert!(matches!(s.cultivation_command(&a,&cmd("cult-early-break-0001",CultAction::Breakthrough)).await,Err(StorageError::BreakthroughNotReady)));
    let choice=choose("cult-choose-farmer-0001","farmer");
    assert_eq!(issue(&s,&a,choice.clone()).await.profession.as_deref(),Some("farmer"));
    assert_eq!(issue(&s,&a,choice).await.labor,0);
    assert!(matches!(s.cultivation_command(&a,&choose("cult-change-prof-00001","miner")).await,Err(StorageError::ProfessionLocked)));
    assert!(matches!(s.cultivation_command(&a,&make("cult-secondary-early-1","miner",3)).await,Err(StorageError::ProfessionLocked)));

    // Eight identical training requests consume exactly one food ration and pill.
    let fast=train("cult-fast-training-0001",true);
    let mut tasks=Vec::new();
    for _ in 0..8{
        let s=s.clone();let who=a.clone();let t=fast.clone();
        tasks.push(tokio::spawn(async move{s.cultivation_command(&who,&t).await.unwrap()}));
    }
    let first=tasks.remove(0).await.unwrap();
    for t in tasks{assert_eq!(t.await.unwrap(),first);}
    assert_eq!((first.stage,first.xp,first.labor),(0,3,1));
    assert_eq!((stock(&s,&a,"rice").await,stock(&s,&a,"wheat").await,stock(&s,&a,"pill").await),(7,4,0));
    // Missing acceleration pill rolls back training count, labor and food.
    assert!(matches!(s.cultivation_command(&a,&train("cult-no-pill-train-001",true)).await,Err(StorageError::InsufficientStock)));
    assert_eq!((stock(&s,&a,"rice").await,stock(&s,&a,"wheat").await),(7,4));
    let v=s.cultivation(&a).await.unwrap();
    assert_eq!((v.xp,v.training_used,v.labor_used),(3,1,1));
    assert_eq!(issue(&s,&a,train("cult-normal-train-001",false)).await.xp,4);
    assert!(matches!(s.cultivation_command(&a,&train("cult-training-cap-001",false)).await,Err(StorageError::CultivationLimit)));
    grant_fixture(&pool,av.character_id,"wheat",5).await;
    for day in 0..2{
        reset_day(&pool,av.character_id).await;
        for i in 0..2{
            issue(&s,&a,train(&format!("cult-next-day-{day}-{i:04}"),false)).await;
        }
    }
    let v=s.cultivation(&a).await.unwrap();
    assert_eq!((v.stage,v.xp),(0,8));
    assert!(matches!(s.cultivation_command(&a,&train("cult-break-needed-0001",false)).await,Err(StorageError::BreakthroughRequired)));
    let break_cmd=cmd("cult-first-break-00001",CultAction::Breakthrough);
    let mut tasks=Vec::new();
    for _ in 0..8{
        let s=s.clone();let who=a.clone();let c=break_cmd.clone();
        tasks.push(tokio::spawn(async move{s.cultivation_command(&who,&c).await.unwrap()}));
    }
    let broken=tasks.remove(0).await.unwrap();
    for t in tasks{assert_eq!(t.await.unwrap(),broken);}
    assert_eq!((broken.stage,broken.xp,broken.labor),(1,8,2));
    assert_eq!(stock(&s,&a,"herb").await,1);
    assert_eq!(s.cultivation(&a).await.unwrap().next_threshold,Some(25));
    assert!(matches!(s.cultivation_command(&a,&make("cult-side-labor-fail-1","miner",3)).await,Err(StorageError::LaborExhausted)));
    assert_eq!(s.cultivation(&a).await.unwrap().ore_remaining,7200);
    reset_day(&pool,av.character_id).await;
    let secondary=issue(&s,&a,make("cult-side-mining-00001","miner",3)).await;
    assert_eq!((secondary.output_units,secondary.labor),(6,10));
    assert_eq!(stock(&s,&a,"ore").await,8);

    // Farmer yield snapshot and common labor budget; no free XP for farming.
    let plot=s.farm(&a).await.unwrap().plots[0].plot_id;
    s.farm_command(&a,&FarmCommand{request_id:"cult-farmer-plant-0001".into(),plot_id:plot,
        action:FarmAction::Plant{crop:"rice".into()}}).await.unwrap();
    let fv=s.farm(&a).await.unwrap();
    assert_eq!(fv.plots[0].planting.as_ref().unwrap().yield_units,12);
    assert_eq!(s.cultivation(&a).await.unwrap().labor_used,11);
    assert_eq!(s.cultivation(&a).await.unwrap().xp,8);

    // Same output at 6 vs 10 labor. Shared regional deposits debit once,
    // also when competing requests arrive concurrently.
    issue(&s,&b,choose("cult-miner-choice-0001","miner")).await;
    let mining=make("cult-main-mining-00001","miner",3);
    let mut tasks=Vec::new();
    for _ in 0..8{
        let s=s.clone();let who=b.clone();let m=mining.clone();
        tasks.push(tokio::spawn(async move{s.cultivation_command(&who,&m).await.unwrap()}));
    }
    let main=tasks.remove(0).await.unwrap();
    for t in tasks{assert_eq!(t.await.unwrap(),main);}
    assert_eq!((main.output_units,main.labor),(6,6));
    assert_eq!(s.cultivation(&b).await.unwrap().ore_remaining,7188);
    assert_eq!(stock(&s,&b,"ore").await,8);
    // Material recipes, including reserved goods denial and atomic rollback.
    issue(&s,&c,choose("cult-alchemy-choice-01","alchemist")).await;
    let herb=s.inventory(&c,0).await.unwrap().batches.into_iter().find(|x|x.item_code=="herb").unwrap();
    let ask=s.market_command(&c,&MarketCommand{request_id:"cult-reserve-herb-0001".into(),
      action:MarketAction::Sell{batch_id:herb.batch_id,quantity:2,limit_minor:100000}}).await.unwrap();
    assert!(matches!(s.cultivation_command(&c,&make("cult-reserved-herb-001","alchemist",1)).await,Err(StorageError::InsufficientStock)));
    assert_eq!(s.cultivation(&c).await.unwrap().labor_used,0);
    s.market_command(&c,&MarketCommand{request_id:"cult-cancel-herb-0001".into(),action:MarketAction::Cancel{order_id:ask.order_id}}).await.unwrap();
    let pill=issue(&s,&c,make("cult-alchemy-produce-1","alchemist",1)).await;
    assert_eq!((pill.output_units,pill.labor),(1,2));
    assert_eq!((stock(&s,&c,"herb").await,stock(&s,&c,"rice").await,stock(&s,&c,"pill").await),(1,7,2));
    issue(&s,&d,choose("cult-tool-choice-00001","artificer")).await;
    let tool=issue(&s,&d,make("cult-tool-produce-0001","artificer",1)).await;
    assert_eq!((tool.output_units,tool.labor),(1,2));
    assert_eq!((stock(&s,&d,"ore").await,stock(&s,&d,"wood").await,stock(&s,&d,"tool").await),(0,2,2));
    assert!(matches!(s.cultivation_command(&d,&make("cult-tool-missing-0001","artificer",1)).await,Err(StorageError::InsufficientStock)));
    assert_eq!(s.cultivation(&d).await.unwrap().labor_used,2);
    // Test exhausted reserve without falsifying final conservation.
    sqlx::query("UPDATE dao.profession_deposits SET remaining=0 WHERE region='plains' AND item_code='ore'")
        .execute(&pool).await.unwrap();
    assert!(matches!(s.cultivation_command(&b,&make("cult-deposit-empty-001","miner",1)).await,Err(StorageError::DepositExhausted)));
    assert_eq!(s.cultivation(&b).await.unwrap().labor_used,6);
    sqlx::query("UPDATE dao.profession_deposits SET remaining=7188 WHERE region='plains' AND item_code='ore'")
        .execute(&pool).await.unwrap();
    let restart=Storage::connect(&url).await.unwrap();
    assert_eq!(restart.cultivation_command(&a,&break_cmd).await.unwrap(),broken);
    assert_eq!(restart.cultivation_command(&b,&mining).await.unwrap(),main);
    assert_eq!(restart.cultivation(&a).await.unwrap().stage,1);
    assert!(matches!(restart.cultivation_command(&b,&make(&mining.request_id,"miner",1)).await,Err(StorageError::RequestConflict)));
    assert!(sqlx::query("UPDATE dao.cultivation_commands SET xp=0 WHERE character_id=$1").bind(av.character_id).execute(&pool).await.is_err());
    assert_eq!(restart.character(&a).await.unwrap().unwrap().balance_minor,10000);
    assert_eq!(restart.character(&b).await.unwrap().unwrap().character_id,bv.character_id);
    assert_eq!(restart.character(&c).await.unwrap().unwrap().character_id,cv.character_id);
    assert_eq!(restart.character(&d).await.unwrap().unwrap().character_id,dv.character_id);
    audit(&pool).await;
    println!("Cultivation: 8-way train/breakthrough/mine replay, exact 60% skill efficiency, finite deposits, shared labor, real inputs and journal reconciled");
}
