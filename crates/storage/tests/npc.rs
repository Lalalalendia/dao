use dao_contracts::{market::{MarketAction,MarketCommand},Subject};
use dao_engine::npc::{Policy,PROFILES,INITIAL_DEPOSIT,INTERVAL};
use dao_storage::Storage;
use sqlx::PgPool;
use std::collections::BTreeMap;

async fn audit(pool:&PgPool){
    let total:i64=sqlx::query_scalar(
        "SELECT (starter_reserve_minor+market_treasury_minor+
         (SELECT COALESCE(sum(balance_minor),0) FROM dao.wallets)+
         (SELECT COALESCE(sum(reserved_minor),0) FROM dao.market_orders))::bigint
         FROM dao.world WHERE id=1"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(total,10_000_000);
    let bad:i64=sqlx::query_scalar(
        "WITH m AS (SELECT batch_id,character_id,item_code,sum(delta) AS q FROM dao.inventory_movements
         GROUP BY batch_id,character_id,item_code)
         SELECT count(*) FROM m FULL JOIN dao.inventory_batches b
         ON b.id=m.batch_id AND b.character_id=m.character_id AND b.item_code=m.item_code
         WHERE COALESCE(m.q,0)<>COALESCE(b.quantity,0)"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(bad,0);
    let held_bad:i64=sqlx::query_scalar(
        "WITH h AS (SELECT batch_id,owner_id,sum(remaining) AS units FROM dao.market_orders
         WHERE status='open' AND side='sell' GROUP BY batch_id,owner_id)
         SELECT count(*) FROM h FULL JOIN dao.inventory_batches b ON h.batch_id=b.id AND h.owner_id=b.character_id
         WHERE COALESCE(h.units,0)<>COALESCE(b.reserved_units,0)"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(held_bad,0);
    let cash_bad:i64=sqlx::query_scalar(
        "WITH legs AS (
          SELECT buyer_id AS id,buyer_wallet_delta AS delta FROM dao.market_cash_events
          UNION ALL SELECT seller_id,seller_wallet_delta FROM dao.market_cash_events WHERE seller_id IS NOT NULL
         ), total AS (SELECT id,sum(delta) AS delta FROM legs GROUP BY id)
         SELECT count(*) FROM dao.wallets w LEFT JOIN total t ON t.id=w.character_id
         JOIN dao.ledger l ON l.character_id=w.character_id AND l.kind='starter_grant'
         WHERE w.balance_minor<>l.amount_minor+COALESCE(t.delta,0)"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(cash_bad,0);
    let escrow_bad:i64=sqlx::query_scalar(
        "SELECT count(*) FROM dao.market_orders o WHERE reserved_minor<>
          (SELECT COALESCE(sum(e.escrow_delta),0) FROM dao.market_cash_events e WHERE e.order_id=o.id)"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(escrow_bad,0);
    let deposits_bad:i64=sqlx::query_scalar(
        "SELECT count(*) FROM dao.npc_agents a WHERE role IN ('miner','woodcutter') AND
         resource_remaining + (SELECT COALESCE(sum(delta),0) FROM dao.inventory_movements m
           WHERE m.character_id=a.character_id AND m.kind='npc_production') <> 720"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(deposits_bad,0);
    let turns_bad:i64=sqlx::query_scalar(
        "SELECT count(*) FROM dao.npc_agents a WHERE turns<>(SELECT count(*) FROM dao.npc_turns t WHERE t.slot=a.slot)
        OR missed_rations<>(SELECT count(*) FROM dao.npc_turns t WHERE t.slot=a.slot AND NOT t.ate)"
    ).fetch_one(pool).await.unwrap();
    assert_eq!(turns_bad,0);
}
async fn all_due(pool:&PgPool){
    // Isolated fixture only: bring schedules forward, not a public time API.
    sqlx::query("UPDATE dao.npc_agents SET
        last_turn_at=CASE WHEN turns=0 THEN NULL ELSE floor(extract(epoch FROM clock_timestamp()))::bigint-21600 END,
        next_due=floor(extract(epoch FROM clock_timestamp()))::bigint-1")
        .execute(pool).await.unwrap();
}
async fn step(s:&Storage,policy:Policy)->bool{
    if policy==Policy::Baseline{return s.npc_step().await.unwrap();}
    #[cfg(feature="npc-experiment")]
    {return s.npc_step_experimental(policy).await.unwrap();}
    #[cfg(not(feature="npc-experiment"))]
    panic!("experiment feature required");
}
async fn wave(s:&Storage,policy:Policy)->usize{
    let mut tasks=Vec::new();
    for _ in 0..8{
        let clone=s.clone();
        tasks.push(tokio::spawn(async move{step(&clone,policy).await}));
    }
    let mut done=0;
    for t in tasks{if t.await.unwrap(){done+=1;}}
    while step(s,policy).await{done+=1;}
    done
}
async fn player_bid(s:&Storage,a:&Subject,key:&str,item:&str,n:i32,price:i64){
    let receipt=s.market_command(a,&MarketCommand{request_id:key.into(),
        action:MarketAction::Buy{item_code:item.into(),quantity:n,limit_minor:price}}).await.unwrap();
    assert_eq!(receipt.filled_units,0);
}

#[tokio::test]
#[ignore = "requires new disposable dao_npc_test"]
async fn npc_bootstrap_turns_shared_market_and_accounting(){
    let url=std::env::var("DAO_NPC_TEST_DATABASE_URL").unwrap();
    let pool=PgPool::connect(&url).await.unwrap();
    let db:String=sqlx::query_scalar("SELECT current_database()").fetch_one(&pool).await.unwrap();
    assert_eq!(db,"dao_npc_test");
    let policy=Policy::parse(&std::env::var("DAO_NPC_TEST_POLICY").unwrap_or("baseline".into())).unwrap();
    let store=Storage::connect(&url).await.unwrap();
    assert!(store.npcs().await.unwrap().is_empty());
    assert!(Subject::verified_external("npc","0").is_none());
    assert!(!store.npc_step().await.unwrap());
    let mut tasks=Vec::new();
    for _ in 0..4{
        let s=store.clone();
        tasks.push(tokio::spawn(async move{s.bootstrap_npcs().await.unwrap()}));
    }
    let mut grants=0;
    for t in tasks{grants+=t.await.unwrap();}
    assert_eq!(grants,14);
    let agents=store.npcs().await.unwrap();
    assert_eq!(agents.len(),14);
    for (a,p) in agents.iter().zip(PROFILES){
        assert_eq!((a.region.as_str(),a.role.as_str(),a.primary_crop.as_str()),(p.region,p.role,p.primary));
        assert_eq!(a.turns,0);
        assert_eq!(a.resource_remaining,if dao_engine::npc::recipe(p.role).is_some_and(|r|r.extraction){INITIAL_DEPOSIT}else{0});
    }
    let reserve:i64=sqlx::query_scalar("SELECT starter_reserve_minor FROM dao.world WHERE id=1")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(reserve,9_860_000);
    let npc_plots:i64=sqlx::query_scalar("SELECT count(*) FROM dao.plots p JOIN dao.characters c ON c.id=p.character_id WHERE c.is_npc")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(npc_plots,56);
    let npc_estates:i64=sqlx::query_scalar("SELECT count(*) FROM dao.world_tiles t JOIN dao.characters c ON c.id=t.starter_owner_id WHERE c.is_npc")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(npc_estates,14);
    audit(&pool).await;

    let player=Subject::verified_external("npc-test","human").unwrap();
    let human=store.provision(&player).await.unwrap();
    player_bid(&store,&player,"npc-test-buy-rice-0001","rice",2,350).await;
    player_bid(&store,&player,"npc-test-buy-ore-00001","ore",4,500).await;
    player_bid(&store,&player,"npc-test-buy-pill-0001","pill",1,1200).await;
    player_bid(&store,&player,"npc-test-buy-tool-0001","tool",1,1400).await;
    all_due(&pool).await;
    assert_eq!(wave(&store,policy).await,14);
    assert!(!store.npc_step().await.unwrap());
    let first=store.npcs().await.unwrap();
    assert!(first.iter().all(|n|n.turns==1&&n.last_turn_at.is_some_and(|t|n.next_due-t==INTERVAL)));
    let consumed:i64=sqlx::query_scalar("SELECT COALESCE(-sum(delta),0) FROM dao.inventory_movements WHERE kind='npc_consumption'")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(consumed,14);
    let plant_count:i64=sqlx::query_scalar(
        "SELECT count(*) FROM dao.farm_commands f JOIN dao.characters c ON c.id=f.character_id WHERE c.is_npc AND f.kind='plant'"
    ).fetch_one(&pool).await.unwrap();
    assert!(plant_count>0);
    let trades:i64=sqlx::query_scalar(
        "SELECT count(*) FROM dao.market_trades t JOIN dao.characters c ON c.id=t.seller_id
         WHERE t.buyer_id=$1 AND c.is_npc"
    ).bind(human.character_id).fetch_one(&pool).await.unwrap();
    assert!(trades>0,"player bids must interact with actual NPC offers");
    // A real high bid for a crafted good must be considered ahead of
    // unrelated crop surplus. This also covers role output buffers.
    if policy==Policy::Combined{for item in ["tool","pill"]{
        let filled:i64=sqlx::query_scalar("SELECT COALESCE(sum(quantity),0)::bigint FROM dao.market_trades
            WHERE buyer_id=$1 AND item_code=$2")
            .bind(human.character_id).bind(item).fetch_one(&pool).await.unwrap();
        assert_eq!(filled,1,"specialist must offer its fresh output when a crossing buyer exists: {item}");
    }
    }
    let npc_to_npc:i64=sqlx::query_scalar(
        "SELECT count(*) FROM dao.market_trades t JOIN dao.characters a ON a.id=t.buyer_id
         JOIN dao.characters b ON b.id=t.seller_id WHERE a.is_npc AND b.is_npc"
    ).fetch_one(&pool).await.unwrap();
    println!("NPC first wave: {plant_count} plantings, {trades} player purchases, {npc_to_npc} NPC-to-NPC trades");
    audit(&pool).await;

    // Age existing active crops and schedules (test fixture only) so a
    // second real turn can harvest; no new starter grants on reconnect.
    sqlx::query("UPDATE dao.plantings p SET
        planted_at=floor(extract(epoch FROM clock_timestamp()))::bigint-60-(mature_at-planted_at),
        mature_at=floor(extract(epoch FROM clock_timestamp()))::bigint-60,
        expires_at=floor(extract(epoch FROM clock_timestamp()))::bigint-60+86400
        FROM dao.plots l,dao.characters c WHERE p.plot_id=l.id AND l.character_id=c.id
         AND c.is_npc AND p.status='active'")
        .execute(&pool).await.unwrap();
    all_due(&pool).await;
    let restarted=Storage::connect(&url).await.unwrap();
    assert_eq!(restarted.bootstrap_npcs().await.unwrap(),0);
    assert_eq!(wave(&restarted,policy).await,14);
    assert!(restarted.npcs().await.unwrap().iter().all(|n|n.turns==2));
    let harvests:i64=sqlx::query_scalar(
        "SELECT count(*) FROM dao.farm_commands f JOIN dao.characters c ON c.id=f.character_id WHERE c.is_npc AND f.kind='harvest'"
    ).fetch_one(&pool).await.unwrap();
    assert!(harvests>0);
    let mut role_counts=BTreeMap::new();
    for a in restarted.npcs().await.unwrap(){*role_counts.entry(a.role).or_insert(0)+=1;}
    assert_eq!(role_counts["farmer"],7);
    assert_eq!(role_counts["miner"],2);
    assert_eq!(role_counts["woodcutter"],1);
    assert_eq!(role_counts["alchemist"],2);
    assert_eq!(role_counts["artificer"],2);
    audit(&pool).await;
    let reserve:i64=sqlx::query_scalar("SELECT starter_reserve_minor FROM dao.world WHERE id=1")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(reserve,9_850_000);
    let count:i64=sqlx::query_scalar("SELECT count(*) FROM dao.npc_turns").fetch_one(&pool).await.unwrap();
    assert_eq!(count,28);
    if policy.procurement(){
    let bad_procurement:i64=sqlx::query_scalar(
       "SELECT count(*) FROM dao.market_orders o JOIN dao.npc_agents n ON n.character_id=o.owner_id
        WHERE o.side='buy' AND (
          (o.item_code IN ('ore','wood') AND n.role<>'artificer')
          OR (o.item_code='tool' AND n.role='artificer')
          OR (o.item_code='pill' AND n.role='alchemist')
          OR (o.item_code='bamboo')
          OR (o.item_code='herb' AND n.role<>'alchemist')
        )"
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(bad_procurement,0,"no speculative raw material or own-output purchases");
    let mistimed:i64=sqlx::query_scalar(
       "SELECT count(*) FROM dao.market_orders o JOIN dao.market_commands k ON k.order_id=o.id AND k.owner_id=o.owner_id
        JOIN dao.npc_agents n ON n.character_id=o.owner_id
        WHERE o.side='buy' AND k.action='buy' AND o.item_code IN ('pill','tool')
         AND CASE WHEN k.request_id ~ '^npc-[0-9]+-[0-9]+-[0-9]+"
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(mistimed,0,"optional orders obey real consumption intervals");
    }
    let bad:i64=sqlx::query_scalar("SELECT count(*) FROM dao.market_trades WHERE buyer_id=seller_id")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(bad,0);
    assert!(sqlx::query("UPDATE dao.npc_turns SET ate=false WHERE slot=0 AND turn_number=1")
        .execute(&pool).await.is_err());
    println!("NPC second wave: {harvests} harvests, 28 committed turns; cash, stock, escrow, deposits and turn ledger reconcile");
}

           THEN mod(split_part(k.request_id,'-',3)::bigint,
             CASE WHEN o.item_code='pill' THEN 4 ELSE 8 END)<>1
           ELSE true END"
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(mistimed,0,"optional orders obey real consumption intervals");
    let bad:i64=sqlx::query_scalar("SELECT count(*) FROM dao.market_trades WHERE buyer_id=seller_id")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(bad,0);
    assert!(sqlx::query("UPDATE dao.npc_turns SET ate=false WHERE slot=0 AND turn_number=1")
        .execute(&pool).await.is_err());
    println!("NPC second wave: {harvests} harvests, 28 committed turns; cash, stock, escrow, deposits and turn ledger reconcile");
}
