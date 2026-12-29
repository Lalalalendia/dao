//! NPC turns are transactions over the same locked command handlers as players.
//! No hidden mint, stock refill, artificial buyback or client-provided clock.
use super::{farm::{self,now},inventory::{self,Journal},market,grant,Storage,StorageError};
use dao_contracts::{
    farm::{FarmAction,FarmCommand},
    inventory::{InventoryAction,InventoryCommand},
    market::{MarketAction,MarketCommand},
    npc::NpcView,
};
use dao_engine::{farm::day_number,npc::{self,Policy,Profile,PROFILES,ITEMS},CROPS};
use sqlx::{Acquire,Postgres,Transaction};
use std::collections::BTreeMap;

type Tx<'a>=Transaction<'a,Postgres>;
type Stock=BTreeMap<String,i64>;

#[derive(Debug,sqlx::FromRow)]
struct Agent{
    slot:i32,character_id:i64,turns:i64,resource_remaining:i32,
}
struct Turn{
    id:i64, number:i64, at:i64, sequence:u32,
}
impl Turn{
    fn key(&mut self)->String{
        self.sequence+=1;
        format!("npc-{:010}-{:010}-{:04}",self.id,self.number,self.sequence)
    }
}
fn quantity(s:&Stock,code:&str)->i64{*s.get(code).unwrap_or(&0)}
async fn stocks(tx:&mut Tx<'_>,id:i64,at:i64,pending:bool)->Result<Stock,StorageError>{
    Ok(sqlx::query_as::<_,(String,i64)>(
        "SELECT item_code,sum(quantity-reserved_units) FROM dao.inventory_batches
        WHERE character_id=$1 AND quantity>reserved_units
        AND ($3::bool OR available_at IS NULL)
        AND (expires_at IS NULL OR expires_at>to_timestamp(GREATEST($2::bigint,COALESCE(available_at,$2::bigint))))
        GROUP BY item_code"
    ).bind(id).bind(at).bind(pending).fetch_all(&mut **tx).await?.into_iter().collect())
}
async fn labor(tx:&mut Tx<'_>,t:&Turn)->Result<i32,StorageError>{
    let used:i32=sqlx::query_scalar("SELECT used FROM dao.farm_labor WHERE character_id=$1 AND day_number=$2")
        .bind(t.id).bind(day_number(t.at)).fetch_optional(&mut **tx).await?.unwrap_or(0);
    Ok(dao_engine::farm::DAILY_LABOR-used)
}
async fn demand(tx:&mut Tx<'_>,t:&Turn,item:&str)->Result<i64,StorageError>{
    Ok(sqlx::query_scalar(
        "SELECT COALESCE(sum(remaining),0) FROM dao.market_orders
        WHERE item_code=$1 AND owner_id<>$2 AND side='buy' AND status='open' AND expires_at>$3"
    ).bind(item).bind(t.id).bind(t.at).fetch_one(&mut **tx).await?)
}
async fn reference(tx:&mut Tx<'_>,t:&Turn,item:&str)->Result<i64,StorageError>{
    let price:Option<i64>=sqlx::query_scalar(
        "SELECT avg(price_minor)::bigint FROM
         (SELECT price_minor FROM dao.market_trades WHERE item_code=$1 AND occurred_at>=$2
          ORDER BY id DESC LIMIT 20) q"
    ).bind(item).bind(t.at-604800).fetch_one(&mut **tx).await?;
    Ok(npc::price_reference(item,price))
}
fn expected(e:&StorageError)->bool{
    matches!(e,StorageError::InsufficientMoney|StorageError::InsufficientStock|StorageError::NoSeed|
        StorageError::LaborExhausted|StorageError::OrderLimit|StorageError::OrderExpired|
        StorageError::PlotOccupied|StorageError::CropNotReady|StorageError::CropSpoiled)
}
// A rejected sub-command can have performed a partial write before failing.
// Savepoints roll back these expected conflicts; unexpected errors abort the turn.
async fn farm_action(tx:&mut Tx<'_>,t:&mut Turn,plot:i64,action:FarmAction)->Result<bool,StorageError>{
    let cmd=FarmCommand{request_id:t.key(),plot_id:plot,action};
    let mut sub=tx.begin().await?;
    match farm::farm_command_locked(&mut sub,t.id,&cmd,t.at).await{
        Ok(_)=>{sub.commit().await?;Ok(true)}
        Err(e) if expected(&e)=>{sub.rollback().await?;Ok(false)}
        Err(e)=>Err(e),
    }
}
async fn inventory_action(tx:&mut Tx<'_>,t:&mut Turn,action:InventoryAction)->Result<bool,StorageError>{
    let cmd=InventoryCommand{request_id:t.key(),action};
    let mut sub=tx.begin().await?;
    match inventory::inventory_command_locked(&mut sub,t.id,&cmd,t.at).await{
        Ok(_)=>{sub.commit().await?;Ok(true)}
        Err(e) if expected(&e)=>{sub.rollback().await?;Ok(false)}
        Err(e)=>Err(e),
    }
}
async fn order_action(tx:&mut Tx<'_>,t:&mut Turn,action:MarketAction)->Result<bool,StorageError>{
    let cmd=MarketCommand{request_id:t.key(),action};
    let mut sub=tx.begin().await?;
    match market::market_command_locked(&mut sub,t.id,&cmd,t.at).await{
        Ok(_)=>{sub.commit().await?;Ok(true)}
        Err(e) if expected(&e)=>{sub.rollback().await?;Ok(false)}
        Err(e)=>Err(e),
    }
}
async fn eat(tx:&mut Tx<'_>,t:&mut Turn)->Result<bool,StorageError>{
    let s=stocks(tx,t.id,t.at,false).await?;
    let foods=if t.number%2==0{["rice","wheat"]}else{["wheat","rice"]};
    let mut ate=false;
    for code in foods{
        if quantity(&s,code)>0{
            let key=t.key();
            inventory::consume(tx,t.id,code,1,Journal{kind:"npc_consumption",reference:&key,at:t.at}).await?;
            ate=true;break;
        }
    }
    // Genuine final consumption. Missing optional goods do not create debt.
    for code in ["pill","tool"]{
        if npc::optional_period(code).is_some_and(|period|t.number%period==0)&&quantity(&s,code)>0{
            let key=t.key();
            inventory::consume(tx,t.id,code,1,Journal{kind:"npc_consumption",reference:&key,at:t.at}).await?;
        }
    }
    Ok(ate)
}
async fn profession(tx:&mut Tx<'_>,t:&mut Turn,p:Profile,deposit:&mut i32,policy:Policy)->Result<i32,StorageError>{
    let Some(r)=npc::recipe(p.role)else{return Ok(0);};
    if r.extraction{
        let blocked:bool=sqlx::query_scalar("SELECT dao.disaster_extraction_blocked($1,$2)")
            .bind(p.region).bind(t.at).fetch_one(&mut **tx).await?;
        if blocked{return Ok(0);}
    }
    let stock=stocks(tx,t.id,t.at,false).await?;
    let pipeline=stocks(tx,t.id,t.at,true).await?;
    let goal=policy.profession_goal(p,r.output,demand(tx,t,r.output).await?);
    if quantity(&pipeline,r.output)>=goal||labor(tx,t).await?<r.labor||
        (r.extraction&&*deposit<r.units)||
        r.inputs.iter().any(|(code,n)|quantity(&stock,code)<i64::from(*n)){
        return Ok(0);
    }
    // Keep at least one unit of the staple used by alchemy.
    if p.role=="alchemist"&&quantity(&stock,"rice")<2{return Ok(0);}
    let key=t.key();
    super::cultivation::produce(tx,t.id,r,1,r.labor,t.at,&key,true).await?;
    if r.extraction{*deposit-=r.units;}
    Ok(r.units)
}
async fn cultivate_farm(tx:&mut Tx<'_>,t:&mut Turn,p:Profile,deposit:&mut i32,policy:Policy)->Result<(i32,i32,i32,i32),StorageError>{
    let rows=sqlx::query_as::<_,(i64,Option<i64>,Option<i64>,Option<i64>)>(
        "SELECT l.id,p.id,p.mature_at,p.expires_at FROM dao.plots l
         LEFT JOIN dao.plantings p ON p.plot_id=l.id AND p.status='active'
         WHERE l.character_id=$1 ORDER BY l.slot"
    ).bind(t.id).fetch_all(&mut **tx).await?;
    let mut harvested=0;
    for &(plot,id,maturity,expiry) in &rows{
        if let (Some(planting_id),Some(m),Some(e))=(id,maturity,expiry){
            if t.at>=e{farm_action(tx,t,plot,FarmAction::Clear{planting_id}).await?;}
            else if t.at>=m&&farm_action(tx,t,plot,FarmAction::Harvest{planting_id}).await?{harvested+=1;}
        }
    }
    let mut seed_runs=0;
    for spec in CROPS{
        let s=stocks(tx,t.id,t.at,false).await?;
        let food=spec.code=="rice"||spec.code=="wheat";
        if quantity(&s,spec.seed_code)<2&&quantity(&s,spec.code)>=(if food{7}else{5}){
            if inventory_action(tx,t,InventoryAction::MakeSeeds{crop:spec.code.into(),runs:1}).await?{seed_runs+=1;}
        }
    }
    // Harvest and seed recovery stay first. With a usable food buffer,
    // execute specialist production before planting more surplus crops.
    // In a food shortage, defer specialist work until after planting.
    let food=stocks(tx,t.id,t.at,false).await?;
    let prioritize_recipe=policy.production()&&quantity(&food,"rice")+quantity(&food,"wheat")>=3;
    let mut produced=if prioritize_recipe{profession(tx,t,p,deposit,policy).await?}else{0};
    let mut planted=0;
    let limit=if p.role=="farmer"{2}else{1};
    let empty=sqlx::query_scalar::<_,i64>(
        "SELECT l.id FROM dao.plots l WHERE l.character_id=$1 AND NOT EXISTS
         (SELECT 1 FROM dao.plantings p WHERE p.plot_id=l.id AND p.status='active') ORDER BY l.slot"
    ).bind(t.id).fetch_all(&mut **tx).await?;
    for plot in empty{
        if planted>=limit||labor(tx,t).await?<=0{break;}
        let s=stocks(tx,t.id,t.at,true).await?;
        let available=stocks(tx,t.id,t.at,false).await?;
        let active:Stock=sqlx::query_as::<_,(String,i64)>(
            "SELECT p.crop_code,sum(p.yield_units) FROM dao.plantings p JOIN dao.plots l ON l.id=p.plot_id
             WHERE l.character_id=$1 AND p.status='active' AND p.expires_at>$2 GROUP BY p.crop_code"
        ).bind(t.id).bind(t.at).fetch_all(&mut **tx).await?.into_iter().collect();
        let mut chosen=None;
        let mut best=0;
        for spec in CROPS{
            if quantity(&available,spec.seed_code)==0{continue;}
            let interested=if spec.code==p.primary{demand(tx,t,spec.code).await?}else{0};
            let goal=npc::crop_goal(p,spec.code,interested);
            let missing=goal-quantity(&s,spec.code)-quantity(&active,spec.code);
            let score=missing*(if spec.code==p.primary{2}else{1});
            if missing>0&&score>best{chosen=Some(spec.code);best=score;}
        }
        if let Some(code)=chosen{
            if farm_action(tx,t,plot,FarmAction::Plant{crop:code.into()}).await?{planted+=1;}
        }else{break;}
    }
    if !prioritize_recipe{produced=profession(tx,t,p,deposit,policy).await?;}
    Ok((harvested,planted,seed_runs,produced))
}
async fn trade(tx:&mut Tx<'_>,t:&mut Turn,p:Profile,policy:Policy)->Result<(i32,i32),StorageError>{
    let mut sold=0;
    let mut bought=0;
    // Sell only usable surplus. Rank by executable opposing volume at
    // the unchanged quote, then specialist output, then surplus size.
    let mut candidates=Vec::new();
    let s=stocks(tx,t.id,t.at,false).await?;
    let output=npc::recipe(p.role).map(|r|r.output);
    let mut surplus_items=ITEMS.into_iter().filter_map(|code|{
        let surplus=quantity(&s,code)-policy.stock_target(p,code);
        (surplus>0).then_some((code,surplus))
    }).collect::<Vec<_>>();
    surplus_items.sort_by_key(|(code,n)|(std::cmp::Reverse(*n),*code));
    if !policy.offers(){surplus_items.truncate(npc::MAX_SELLS);}
    for (code,surplus) in surplus_items{
        let lot=sqlx::query_as::<_,(i64,i32)>(
            "SELECT id,quantity-reserved_units FROM dao.inventory_batches
             WHERE character_id=$1 AND item_code=$2 AND available_at IS NULL AND quantity>reserved_units
             AND (expires_at IS NULL OR expires_at>to_timestamp($3::bigint))
             ORDER BY expires_at NULLS LAST,id LIMIT 1"
        ).bind(t.id).bind(code).bind(t.at).fetch_optional(&mut **tx).await?;
        if let Some((batch_id,free))=lot{
            let n=i64::from(free).min(surplus).min(10) as i32;
            let price=(reference(tx,t,code).await?*9/10).max(1);
            let crossing=if policy.offers(){
                market::crossing_bid_units(tx,t.id,p.region,code,batch_id,price,t.at).await?
            }else{0};
            candidates.push((code,surplus,batch_id,n,price,crossing.min(i64::from(n))));
        }
    }
    if policy.offers(){
        candidates.sort_by_key(|(code,surplus,_,_,_,crossing)|(
            std::cmp::Reverse(*crossing),std::cmp::Reverse(output==Some(*code)),std::cmp::Reverse(*surplus),*code));
    }
    for (_,_,batch_id,n,price,_) in candidates.into_iter().take(npc::MAX_SELLS){
        if order_action(tx,t,MarketAction::Sell{batch_id,quantity:n,limit_minor:price}).await?{sold+=1;}
    }
    // Staples, primary seeds and actual recipe inputs come first.
    let primary=dao_engine::farm::crop(p.primary).ok_or(StorageError::NpcInvariant)?;
    let mut priority=vec!["rice","wheat",primary.seed_code];
    if let Some(r)=npc::recipe(p.role){for &(code,_) in r.inputs{priority.push(code);}}
    priority.extend(ITEMS);
    let mut visited=std::collections::BTreeSet::new();
    for code in priority{
        if bought>=npc::MAX_BUYS as i32{break;}
        if !visited.insert(code){continue;}
        let goal=policy.purchase_target(p,code,t.number);
        if goal<=0{continue;}
        // Don't buy the same good we are actively offering.
        let selling:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dao.market_orders WHERE owner_id=$1 AND item_code=$2 AND side='sell' AND status='open')")
            .bind(t.id).bind(code).fetch_one(&mut **tx).await?;
        if selling{continue;}
        let s=stocks(tx,t.id,t.at,true).await?;
        let need=goal-quantity(&s,code);
        if need<=0{continue;}
        let balance:i64=sqlx::query_scalar("SELECT balance_minor FROM dao.wallets WHERE character_id=$1")
            .bind(t.id).fetch_one(&mut **tx).await?;
        let price=reference(tx,t,code).await?*11/10+20;
        let n=policy.purchase_quantity(code,need,balance,price,quantity(&s,"rice")+quantity(&s,"wheat"));
        if n>0&&order_action(tx,t,MarketAction::Buy{item_code:code.into(),quantity:n,limit_minor:price}).await?{bought+=1;}
    }
    Ok((bought,sold))
}

impl Storage{
    /// Explicit local-development bootstrap, all-or-nothing. The existing
    /// finite starter reserve funds every NPC; repeated starts grant nothing.
    pub async fn bootstrap_npcs(&self)->Result<usize,StorageError>{
        let mut tx=self.pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(3419325)").execute(&mut *tx).await?;
        let at=now(&mut tx).await?;
        let count:i64=sqlx::query_scalar("SELECT count(*) FROM dao.npc_agents").fetch_one(&mut *tx).await?;
        if count==PROFILES.len() as i64{tx.commit().await?;return Ok(0);}
        if count!=0{return Err(StorageError::NpcInvariant);}
        for (slot,p) in PROFILES.iter().enumerate(){
            let id:i64=sqlx::query_scalar("INSERT INTO dao.characters(subject,region,is_npc)
                VALUES($1,$2,true) RETURNING id")
                .bind(format!("npc:{slot}")).bind(p.region).fetch_one(&mut *tx).await?;
            grant(&mut tx,id).await?;
            let resource=if npc::recipe(p.role).is_some_and(|r|r.extraction){npc::INITIAL_DEPOSIT}else{0};
            sqlx::query("INSERT INTO dao.npc_agents(slot,character_id,role,primary_crop,resource_remaining,next_due)
                VALUES($1,$2,$3,$4,$5,$6)")
                .bind(slot as i32).bind(id).bind(p.role).bind(p.primary).bind(resource)
                .bind(at+slot as i64*60).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(PROFILES.len())
    }
    /// At most one due agent per transaction. Missed intervals are not
    /// replayed as free production after a shutdown.
    pub async fn npc_step(&self)->Result<bool,StorageError>{
        Ok(self.npc_step_policy(Policy::Baseline,false).await?.unwrap_or(false))
    }
    #[cfg(feature="perf-reference")]
    pub async fn npc_step_perf_wait(&self)->Result<bool,StorageError>{
        Ok(self.npc_step_policy(Policy::Baseline,true).await?.unwrap_or(false))
    }
    /// Compiled only when an integration test explicitly requests the
    /// feature. No server flag, route or configuration enables this.
    #[cfg(feature="npc-experiment")]
    pub async fn npc_step_experimental(&self,policy:Policy)->Result<bool,StorageError>{
        let allowed:bool=sqlx::query_scalar(
          "SELECT current_database()='dao_npc_test' OR
            (current_database()='dao_playtest_test' AND to_regnamespace('playtest_fixture') IS NOT NULL)")
            .fetch_one(&self.pool).await?;
        if !allowed{return Err(StorageError::NpcInvariant);}
        Ok(self.npc_step_policy(policy,false).await?.unwrap_or(false))
    }
    // None is contention, Some(false) means the due queue is empty.
    pub(super) async fn npc_step_policy(&self,policy:Policy,wait:bool)->Result<Option<bool>,StorageError>{
        let mut tx=self.pool.begin().await?;
        let locked=market::background_lock(&mut tx,wait).await?;
        if !locked{tx.rollback().await?;return Ok(None);}
        let at=now(&mut tx).await?;
        let agent=sqlx::query_as::<_,Agent>(
            "SELECT slot,character_id,turns,resource_remaining FROM dao.npc_agents
             WHERE next_due<=$1 ORDER BY next_due,slot LIMIT 1 FOR UPDATE"
        ).bind(at).fetch_optional(&mut *tx).await?;
        let Some(mut agent)=agent else{tx.commit().await?;return Ok(Some(false));};
        let profile=*PROFILES.get(agent.slot as usize).ok_or(StorageError::NpcInvariant)?;
        let is_npc:bool=sqlx::query_scalar("SELECT is_npc FROM dao.characters WHERE id=$1 FOR UPDATE")
            .bind(agent.character_id).fetch_one(&mut *tx).await?;
        if !is_npc{return Err(StorageError::NpcInvariant);}
        let at=now(&mut tx).await?;
        let mut t=Turn{id:agent.character_id,number:agent.turns+1,at,sequence:0};
        // Reprice every turn, releasing previous unfilled reserves.
        let open=sqlx::query_scalar::<_,i64>("SELECT id FROM dao.market_orders WHERE owner_id=$1 AND status='open' ORDER BY id")
            .bind(t.id).fetch_all(&mut *tx).await?;
        for order_id in open{order_action(&mut tx,&mut t,MarketAction::Cancel{order_id}).await?;}
        inventory_action(&mut tx,&mut t,InventoryAction::DiscardExpired).await?;
        let ate=eat(&mut tx,&mut t).await?;
        let (harvested,planted,seed_runs,produced)=cultivate_farm(&mut tx,&mut t,profile,&mut agent.resource_remaining,policy).await?;
        let (buy_orders,sell_orders)=trade(&mut tx,&mut t,profile,policy).await?;
        sqlx::query("INSERT INTO dao.npc_turns(slot,turn_number,occurred_at,ate,harvested,planted,seed_runs,produced,buy_orders,sell_orders)
            VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)")
            .bind(agent.slot).bind(t.number).bind(t.at).bind(ate).bind(harvested).bind(planted)
            .bind(seed_runs).bind(produced).bind(buy_orders).bind(sell_orders).execute(&mut *tx).await?;
        sqlx::query("UPDATE dao.npc_agents SET turns=$2,last_turn_at=$3,next_due=$4,resource_remaining=$5,
                     missed_rations=missed_rations+$6 WHERE slot=$1")
            .bind(agent.slot).bind(t.number).bind(t.at).bind(t.at+npc::INTERVAL).bind(agent.resource_remaining)
            .bind(if ate{0_i64}else{1}).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(Some(true))
    }
    pub async fn npcs(&self)->Result<Vec<NpcView>,StorageError>{
        let rows=sqlx::query_as::<_,(i32,String,String,String,i64,i64,Option<i64>,i64,i32)>(
            "SELECT n.slot,c.region,n.role,n.primary_crop,n.turns,n.next_due,n.last_turn_at,n.missed_rations,n.resource_remaining
             FROM dao.npc_agents n JOIN dao.characters c ON c.id=n.character_id ORDER BY n.slot"
        ).fetch_all(&self.pool).await?;
        Ok(rows.into_iter().map(|(slot,region,role,primary_crop,turns,next_due,last_turn_at,missed_rations,resource_remaining)|
            NpcView{slot,region,role,primary_crop,turns,next_due,last_turn_at,missed_rations,resource_remaining}).collect())
    }
}
