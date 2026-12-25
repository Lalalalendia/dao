use dao_contracts::{farm::{FarmAction,FarmCommand},inventory::{InventoryAction,InventoryCommand},
    cultivation::{CultAction,CultCommand},titles::EquipTitle,disaster::WardCommand,
    market::{MarketAction,MarketCommand},Subject};
use dao_storage::{Storage,StorageError};
use sqlx::PgPool;
use dao_engine::titles::rank_score;

async fn reset(p:&PgPool,id:i64){
    // Disposable fixture shifts the daily budget history, never game time.
    for table in ["farm_labor","cultivation_training"]{
        let q=format!("UPDATE dao.{table} SET day_number=(SELECT COALESCE(min(day_number),10000)-1 FROM dao.{table} WHERE character_id=$1)
          WHERE character_id=$1 AND day_number=floor(extract(epoch FROM clock_timestamp())/86400)::bigint");
        sqlx::query(&q).bind(id).execute(p).await.unwrap();
    }
}
async fn grant(p:&PgPool,id:i64,code:&str,qty:i32){
    // Journaled isolated test supply, not a production grant API.
    sqlx::query("WITH b AS (INSERT INTO dao.inventory_batches(character_id,item_code,quantity,expires_at,origin)
      VALUES($1,$2,$3,now()+interval '14 days','title_fixture') RETURNING id,character_id,item_code,quantity)
      INSERT INTO dao.inventory_movements(character_id,batch_id,item_code,delta,kind,operation_id,occurred_at)
      SELECT character_id,id,item_code,quantity,'opening','title-fixture',floor(extract(epoch FROM clock_timestamp()))::bigint FROM b")
        .bind(id).bind(code).bind(qty).execute(p).await.unwrap();
}
async fn plant(s:&Storage,a:&Subject,plot:i64,key:&str)->i64{
    s.farm_command(a,&FarmCommand{request_id:key.into(),plot_id:plot,
      action:FarmAction::Plant{crop:"rice".into()}}).await.unwrap().planting_id
}
async fn mature(p:&PgPool,id:i64){
    sqlx::query("UPDATE dao.plantings SET planted_at=floor(extract(epoch FROM clock_timestamp()))::bigint-1860,
      mature_at=floor(extract(epoch FROM clock_timestamp()))::bigint-60,expires_at=floor(extract(epoch FROM clock_timestamp()))::bigint-60+86400 WHERE id=$1")
        .bind(id).execute(p).await.unwrap();
}
fn harvest(plot:i64,id:i64,key:&str)->FarmCommand{
    FarmCommand{request_id:key.into(),plot_id:plot,action:FarmAction::Harvest{planting_id:id}}
}
fn equip(key:&str,slot:i32,code:Option<&str>)->EquipTitle{
    EquipTitle{request_id:key.into(),slot,code:code.map(str::to_owned)}
}
fn cult(key:&str,action:CultAction)->CultCommand{CultCommand{request_id:key.into(),action}}
fn mine(key:&str,runs:i32)->CultCommand{cult(key,CultAction::Produce{profession:"miner".into(),runs})}
async fn seeds(s:&Storage,a:&Subject,key:&str,runs:i32)->i64{
    let r=s.inventory_command(a,&InventoryCommand{request_id:key.into(),
      action:InventoryAction::MakeSeeds{crop:"rice".into(),runs}}).await.unwrap();
    r.output_batch_id.unwrap()
}
async fn audit(p:&PgPool){
    let goods:i64=sqlx::query_scalar("WITH m AS (SELECT batch_id,character_id,item_code,sum(delta) AS q FROM dao.inventory_movements GROUP BY batch_id,character_id,item_code)
      SELECT count(*) FROM m FULL JOIN dao.inventory_batches b ON b.id=m.batch_id AND b.character_id=m.character_id AND b.item_code=m.item_code
      WHERE COALESCE(m.q,0)<>COALESCE(b.quantity,0)").fetch_one(p).await.unwrap();
    assert_eq!(goods,0);
    let money:i64=sqlx::query_scalar("SELECT (starter_reserve_minor+market_treasury_minor+
      (SELECT COALESCE(sum(balance_minor),0) FROM dao.wallets)+(SELECT COALESCE(sum(reserved_minor),0) FROM dao.market_orders))::bigint FROM dao.world WHERE id=1")
        .fetch_one(p).await.unwrap();
    assert_eq!(money,10_000_000);
    let npc_awards:i64=sqlx::query_scalar("SELECT count(*) FROM dao.title_awards a JOIN dao.characters c ON c.id=a.character_id WHERE c.is_npc")
        .fetch_one(p).await.unwrap();
    assert_eq!(npc_awards,0);
    let npc_days:i64=sqlx::query_scalar("SELECT count(*) FROM dao.productive_days d JOIN dao.characters c ON c.id=d.character_id WHERE c.is_npc")
        .fetch_one(p).await.unwrap();
    assert_eq!(npc_days,0);
}
#[tokio::test]
#[ignore="requires new disposable dao_title_test"]
async fn titles_progress_bonuses_replay_slots_and_rank(){
    let url=std::env::var("DAO_TITLE_TEST_DATABASE_URL").unwrap();
    let p=PgPool::connect(&url).await.unwrap();
    let db:String=sqlx::query_scalar("SELECT current_database()").fetch_one(&p).await.unwrap();
    assert_eq!(db,"dao_title_test");
    let s=Storage::connect(&url).await.unwrap();
    let a=Subject::verified_external("title-test","first").unwrap();
    let b=Subject::verified_external("title-test","second").unwrap();
    let av=s.provision(&a).await.unwrap();
    let bv=s.provision(&b).await.unwrap();
    let id=av.character_id;
    let v=s.titles(&a).await.unwrap();
    assert_eq!((v.hidden_count,v.score,v.earned.len(),v.slots.len()),(5,0,0,3));
    assert!(s.leaderboard(None).await.unwrap().is_empty());
    assert!(matches!(s.equip_title(&a,&equip("title-locked-00000001",1,Some("farmer"))).await,Err(StorageError::TitleLocked)));
    assert!(matches!(s.equip_title(&a,&equip("title-slot-four-00001",4,None)).await,Err(StorageError::InvalidCommand)));
    let farm=s.farm(&a).await.unwrap();
    let plot=farm.plots[0].plot_id;
    let second_plot=farm.plots[1].plot_id;
    for n in 0..10{
        if n==5{reset(&p,id).await;seeds(&s,&a,"title-first-seed-0001",2).await;reset(&p,id).await;}
        let crop=plant(&s,&a,plot,&format!("title-plant-{n:08}")).await;
        mature(&p,crop).await;
        let cmd=harvest(plot,crop,&format!("title-harvest-{n:08}"));
        if n==9{
            let mut tasks=Vec::new();
            for _ in 0..8{let s=s.clone();let who=a.clone();let c=cmd.clone();
                tasks.push(tokio::spawn(async move{s.farm_command(&who,&c).await.unwrap()}));}
            let r=tasks.remove(0).await.unwrap();
            assert_eq!(r.inventory_delta,10);
            for t in tasks{assert_eq!(t.await.unwrap(),r);}
        }else{assert_eq!(s.farm_command(&a,&cmd).await.unwrap().inventory_delta,10);}
    }
    let v=s.titles(&a).await.unwrap();
    assert_eq!(v.earned.len(),1);
    assert_eq!((v.earned[0].code.as_str(),v.earned[0].tier,v.earned[0].progress),("farmer",1,10));
    assert_eq!(v.earned[0].next_threshold,Some(50));
    // A crop planted before activation retains its nominal yield.
    reset(&p,id).await;
    let old=plant(&s,&a,second_plot,"title-before-equip-001").await;
    let cmd=equip("title-equip-farmer-001",1,Some("farmer"));
    let mut tasks=Vec::new();
    for _ in 0..8{let s=s.clone();let who=a.clone();let c=cmd.clone();
        tasks.push(tokio::spawn(async move{s.equip_title(&who,&c).await.unwrap()}));}
    let equipped=tasks.remove(0).await.unwrap();
    for t in tasks{assert_eq!(t.await.unwrap(),equipped);}
    assert!(matches!(s.equip_title(&a,&equip("title-repeat-slot-001",2,Some("farmer"))).await,Err(StorageError::TitleAlreadyEquipped)));
    assert!(matches!(s.equip_title(&a,&equip("title-cooldown-000001",1,None)).await,Err(StorageError::TitleSlotBusy)));
    assert!(matches!(s.equip_title(&a,&equip(&cmd.request_id,2,Some("farmer"))).await,Err(StorageError::RequestConflict)));
    let new=plant(&s,&a,plot,"title-after-equip-0001").await;
    let f=s.farm(&a).await.unwrap();
    assert_eq!(f.plots[0].planting.as_ref().unwrap().yield_units,11);
    assert_eq!(f.plots[1].planting.as_ref().unwrap().yield_units,10);
    mature(&p,old).await;mature(&p,new).await;
    assert_eq!(s.farm_command(&a,&harvest(second_plot,old,"title-old-crop-harvest")).await.unwrap().inventory_delta,10);
    assert_eq!(s.farm_command(&a,&harvest(plot,new,"title-new-crop-harvest")).await.unwrap().inventory_delta,11);
    reset(&p,id).await;
    seeds(&s,&a,"title-seed-unlock-0001",8).await;
    let v=s.titles(&a).await.unwrap();
    assert_eq!(v.earned.iter().find(|t|t.code=="seedkeeper").unwrap().progress,10);
    s.equip_title(&a,&equip("title-equip-seeds-0001",2,Some("seedkeeper"))).await.unwrap();
    let lot=seeds(&s,&a,"title-bonus-seeds-0001",1).await;
    let batch=s.inventory(&a,0).await.unwrap().batches.into_iter().find(|b|b.batch_id==lot).unwrap();
    assert_eq!(batch.expires_at.unwrap()-batch.created_at,210*86400);
    // Crafting title counts recipe runs, not splitting commands.
    reset(&p,id).await;
    s.cultivation_command(&a,&cult("title-choose-miner-001",CultAction::Choose{profession:"miner".into()})).await.unwrap();
    for n in 0..4{
        reset(&p,id).await;
        let runs=if n==3{1}else{3};
        let r=s.cultivation_command(&a,&mine(&format!("title-mine-{n:08}"),runs)).await.unwrap();
        assert_eq!((r.output_units,r.labor),(2*runs,2*runs));
    }
    let v=s.titles(&a).await.unwrap();
    assert_eq!(v.earned.iter().find(|t|t.code=="artisan").unwrap().progress,10);
    s.equip_title(&a,&equip("title-equip-artisan-01",3,Some("artisan"))).await.unwrap();
    reset(&p,id).await;
    let r=s.cultivation_command(&a,&mine("title-mining-bonus-001",3)).await.unwrap();
    assert_eq!((r.output_units,r.labor),(6,5));
    assert_eq!(s.cultivation(&a).await.unwrap().artisan_tier,1);
    assert_eq!(s.titles(&a).await.unwrap().slots.iter().filter(|s|s.code.is_some()).count(),3);
    // Genuine stage advancement, not a client-supplied XP value.
    grant(&p,id,"pill",2).await;
    reset(&p,id).await;
    for n in 0..4{
        if n==2{reset(&p,id).await;}
        s.cultivation_command(&a,&cult(&format!("title-train-{n:08}"),CultAction::Train{accelerated:n<2})).await.unwrap();
    }
    s.cultivation_command(&a,&cult("title-breakthrough-001",CultAction::Breakthrough)).await.unwrap();
    assert_eq!(s.cultivation(&a).await.unwrap().stage,1);
    assert!(s.titles(&a).await.unwrap().earned.iter().any(|t|t.code=="cultivator"&&t.tier==1));
    assert!(matches!(s.equip_title(&a,&equip("title-full-slots-0001",1,Some("cultivator"))).await,Err(StorageError::TitleSlotBusy)));
    // A real market fill must not increase either participant's score.
    let before=s.titles(&a).await.unwrap().score;
    let rice=s.inventory(&a,0).await.unwrap().batches.into_iter().find(|b|b.item_code=="rice"&&b.quantity>0).unwrap().batch_id;
    s.market_command(&a,&MarketCommand{request_id:"title-market-sell-0001".into(),action:MarketAction::Sell{batch_id:rice,quantity:1,limit_minor:100}}).await.unwrap();
    let fill=s.market_command(&b,&MarketCommand{request_id:"title-market-buy-00001".into(),action:MarketAction::Buy{item_code:"rice".into(),quantity:1,limit_minor:100}}).await.unwrap();
    assert_eq!(fill.filled_units,1);
    assert_eq!(s.titles(&a).await.unwrap().score,before);
    assert_eq!(s.titles(&b).await.unwrap().score,0);
    assert!(matches!(s.equip_title(&b,&equip("title-other-user-0001",1,Some("farmer"))).await,Err(StorageError::TitleLocked)));
    // Three genuine damage receipts unlock survivor, with no land loss.
    let at:i64=sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp()))::bigint").fetch_one(&p).await.unwrap();
    sqlx::query("INSERT INTO dao.disaster_events(cycle,part,region,kind,warning_at,starts_at,ends_at,crop_bps,capacity_loss_bps,delay_seconds,extraction_blocked)
      VALUES(0,0,'plains','drought',$1-93600,$1-7200,$1+86400,-3000,1000,3600,false)")
        .bind(at).execute(&p).await.unwrap();
    reset(&p,id).await;
    for n in 0..3{
        let crop=plant(&s,&a,plot,&format!("title-storm-plant-{n:04}")).await;
        mature(&p,crop).await;
        assert_eq!(s.farm_command(&a,&harvest(plot,crop,&format!("title-storm-harvest-{n:04}"))).await.unwrap().inventory_delta,7);
    }
    let v=s.titles(&a).await.unwrap();
    assert_eq!(v.hidden_count,0);
    assert_eq!(v.earned.iter().find(|t|t.code=="survivor").unwrap().progress,3);
    // Fixture advances only cooldown. Real equip then installs a stronger
    // ward; a later slot change must not change its recorded strength.
    sqlx::query("UPDATE dao.title_slots SET switch_at=0 WHERE character_id=$1 AND slot=3").bind(id).execute(&p).await.unwrap();
    s.equip_title(&a,&equip("title-equip-survivor-1",3,Some("survivor"))).await.unwrap();
    let ward=s.ward(&a).await.unwrap();
    assert_eq!(ward.next_mitigation_bps,6000);
    s.install_ward(&a,&WardCommand{request_id:"title-strong-ward-001".into()}).await.unwrap();
    assert_eq!(s.ward(&a).await.unwrap().current_mitigation_bps,Some(6000));
    sqlx::query("UPDATE dao.title_slots SET switch_at=0 WHERE character_id=$1 AND slot=3").bind(id).execute(&p).await.unwrap();
    s.equip_title(&a,&equip("title-equip-cultivator",3,Some("cultivator"))).await.unwrap();
    let ward=s.ward(&a).await.unwrap();
    assert_eq!((ward.current_mitigation_bps,ward.next_mitigation_bps),(Some(6000),5000));
    reset(&p,id).await;
    // The remaining pill and wheat are consumed only by real training.
    let r=s.cultivation_command(&a,&cult("title-bonus-training-1",CultAction::Train{accelerated:true})).await.unwrap();
    assert_eq!(r.xp,12);
    let rank=s.leaderboard(None).await.unwrap();
    assert_eq!(rank.len(),1);
    assert_eq!(rank[0].character_id,id);
    assert_eq!(rank[0].earned_tiers,5);
    assert_eq!(rank[0].score,rank_score(rank[0].stage,rank[0].earned_tiers,rank[0].productive_days));
    assert_eq!(s.leaderboard(Some("miner")).await.unwrap(),rank);
    assert!(s.leaderboard(Some("farmer")).await.unwrap().is_empty());
    assert!(!rank.iter().any(|r|r.character_id==bv.character_id));
    let restart=Storage::connect(&url).await.unwrap();
    assert_eq!(restart.equip_title(&a,&cmd).await.unwrap(),equipped);
    assert_eq!(restart.titles(&a).await.unwrap().earned.len(),5);
    assert!(sqlx::query("DELETE FROM dao.title_awards WHERE character_id=$1").bind(id).execute(&p).await.is_err());
    assert_eq!(restart.bootstrap_npcs().await.unwrap(),14);
    // Existing disaster can reduce NPC harvests too; none get rank.
    restart.npc_step().await.unwrap();
    assert_eq!(restart.leaderboard(None).await.unwrap(),rank);
    assert_eq!(restart.farm(&a).await.unwrap().plots.len(),4);
    audit(&p).await;
    println!("Titles: five unlocks, exact bonuses, concurrent replay, rank exclusion, cooldown, immutable awards and accounting verified");
}
