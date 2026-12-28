//! Actual storage commands against a disposable PostgreSQL world.
//! The sole fixture is the database clock. No artificial resource grants.
use dao_contracts::{
    cultivation::{CultAction,CultCommand},farm::{FarmAction,FarmCommand,FarmView},
    inventory::{InventoryAction,InventoryCommand},land::{LandAction,LandCommand},
    carrier::CarrierCommand,
    market::{MarketAction,MarketCommand},sect::{SectAction,SectCommand},
    titles::EquipTitle,Subject,
};
use dao_engine::{CROPS,cultivation::PROFESSIONS,npc::{self,ITEMS},farm::DAY_SECONDS};
use dao_storage::{Storage,StorageError};
use sqlx::PgPool;
use std::{collections::BTreeMap,io::{Write,BufWriter},time::Instant};

#[path="support/perf.rs"]
mod perf;

const START:i64=22_000*DAY_SECONDS;
const VISIT:i64=6*3600;
const CONCURRENCY:usize=8;
#[derive(Clone)]
struct Player{index:usize,subject:Subject,role:&'static str,primary:&'static str}
fn expected(e:&StorageError)->bool{
    matches!(e,StorageError::InsufficientMoney|StorageError::InsufficientStock|StorageError::NoSeed|
        StorageError::LaborExhausted|StorageError::OrderLimit|StorageError::OrderClosed|
        StorageError::OrderExpired|StorageError::PlotOccupied|StorageError::CropNotReady|
        StorageError::CropSpoiled|StorageError::CropNotSpoiled|StorageError::ProfessionLocked|
        StorageError::CultivationLimit|StorageError::BreakthroughRequired|StorageError::BreakthroughNotReady|
        StorageError::DepositExhausted|StorageError::ExtractionBlocked|StorageError::LeaseLimit|
        StorageError::LeaseExpired|StorageError::LeaseOccupied|StorageError::LandExhausted|
        StorageError::EmergencyUnavailable|StorageError::TitleLocked|StorageError::TitleSlotBusy|
        StorageError::TitleAlreadyEquipped|StorageError::SectLimit|StorageError::SectMembership|
        StorageError::ProjectUnavailable|StorageError::CarrierUnavailable|StorageError::CarrierLimit)
}
#[derive(Default,Debug)]
struct Counts{attempted:u64,accepted:u64,rejected:u64}
impl Counts{
    fn take<T>(&mut self,result:Result<T,StorageError>)->Option<T>{
        self.attempted+=1;
        match result{
            Ok(r)=>{self.accepted+=1;Some(r)}
            Err(e) if expected(&e)=>{self.rejected+=1;None}
            Err(e)=>panic!("unexpected playtest domain failure: {e:?}"),
        }
    }
    fn add(&mut self,other:Self){self.attempted+=other.attempted;self.accepted+=other.accepted;self.rejected+=other.rejected;}
}
struct Visit{index:usize,day:i64,phase:i64,seq:u32,counts:Counts}
impl Visit{
    fn key(&mut self)->String{self.seq+=1;format!("play-{:05}-{:04}-{}-{:04}",self.index,self.day,self.phase,self.seq)}
}
fn stock(v:&FarmView)->BTreeMap<String,i64>{
    v.stock.iter().map(|s|(s.item_code.clone(),s.quantity)).collect()
}
fn qty(s:&BTreeMap<String,i64>,code:&str)->i64{*s.get(code).unwrap_or(&0)}
async fn farm_action(s:&Storage,p:&Player,v:&mut Visit,plot_id:i64,action:FarmAction){
    let cmd=FarmCommand{request_id:v.key(),plot_id,action};
    v.counts.take(s.farm_command(&p.subject,&cmd).await);
}
async fn cult(s:&Storage,p:&Player,v:&mut Visit,action:CultAction){
    let cmd=CultCommand{request_id:v.key(),action};
    v.counts.take(s.cultivation_command(&p.subject,&cmd).await);
}
async fn inv(s:&Storage,p:&Player,v:&mut Visit,action:InventoryAction){
    let cmd=InventoryCommand{request_id:v.key(),action};
    v.counts.take(s.inventory_command(&p.subject,&cmd).await);
}
async fn land(s:&Storage,p:&Player,v:&mut Visit,action:LandAction){
    let cmd=LandCommand{request_id:v.key(),action};
    v.counts.take(s.land_command(&p.subject,&cmd).await);
}
async fn market(s:&Storage,p:&Player,v:&mut Visit,action:MarketAction){
    let cmd=MarketCommand{request_id:v.key(),action};
    v.counts.take(s.market_command(&p.subject,&cmd).await);
}
async fn visit(s:Storage,p:Player,day:i64,phase:i64,demand_aware:bool)->Counts{
    let mut v=Visit{index:p.index,day,phase,seq:0,counts:Counts::default()};
    let a=&p.subject;
    let before=s.farm(a).await.unwrap();
    let mut left=before.labor_limit-before.labor_used;
    for plot in before.plots{
        if let Some(c)=plot.planting{
            if c.state=="spoiled"{
                farm_action(&s,&p,&mut v,plot.plot_id,FarmAction::Clear{planting_id:c.planting_id}).await;
            }else if c.state=="ready"&&left>0{
                farm_action(&s,&p,&mut v,plot.plot_id,FarmAction::Harvest{planting_id:c.planting_id}).await;
                left-=1;
            }
        }
    }
    if phase==0{
        inv(&s,&p,&mut v,InventoryAction::DiscardExpired).await;
        let c=s.cultivation(a).await.unwrap();
        // Humans have no separate ration mechanic. This is voluntary training.
        if let Some(target)=c.next_threshold{
            if c.xp==target{cult(&s,&p,&mut v,CultAction::Breakthrough).await;}
            else{
                let b=stock(&s.farm(a).await.unwrap());
                if qty(&b,"rice")>0&&qty(&b,"wheat")>0{
                    cult(&s,&p,&mut v,CultAction::Train{accelerated:qty(&b,"pill")>0}).await;
                }
            }
        }
        let b=stock(&s.farm(a).await.unwrap());
        if let Some(r)=npc::recipe(p.role){
            if qty(&b,r.output)<8&&r.inputs.iter().all(|(code,n)|qty(&b,code)>=i64::from(*n)){
                cult(&s,&p,&mut v,CultAction::Produce{profession:p.role.into(),runs:1}).await;
            }
        }
        if p.index%4==0{
            let l=s.land(a).await.unwrap();
            if l.can_emergency{land(&s,&p,&mut v,LandAction::Emergency{}).await;}
            if let Some(lease)=l.leases.iter().find(|x|x.can_renew){
                land(&s,&p,&mut v,LandAction::Renew{lease_id:lease.lease_id}).await;
            }else if day>=2&&l.can_rent&&qty(&b,"wood")>=2&&qty(&b,"ore")>=1&&qty(&b,"tool")>=1{
                land(&s,&p,&mut v,LandAction::Rent{}).await;
            }
        }
    }
    let f=s.farm(a).await.unwrap();
    let mut b=stock(&f);
    let mut left=f.labor_limit-f.labor_used;
    for spec in CROPS{
        let keep=if matches!(spec.code,"rice"|"wheat"){8}else{5};
        if left>0&&qty(&b,spec.seed_code)<2&&qty(&b,spec.code)>=keep{
            let cmd=InventoryCommand{request_id:v.key(),action:InventoryAction::MakeSeeds{crop:spec.code.into(),runs:1}};
            if v.counts.take(s.inventory_command(a,&cmd).await).is_some(){
                *b.entry(spec.code.into()).or_default()-=5;
                *b.entry(spec.seed_code.into()).or_default()+=4;left-=1;
            }
        }
    }
    let mut planned:BTreeMap<String,i64>=BTreeMap::new();
    for plot in &f.plots{if let Some(c)=&plot.planting{*planned.entry(c.crop.clone()).or_default()+=i64::from(c.yield_units);}}
    for plot in f.plots.iter().filter(|x|x.planting.is_none()).take(2){
        if left==0{break;}
        let chosen=CROPS.iter().filter(|c|qty(&b,c.seed_code)>0&&plot.lease_ends_at.is_none_or(|end|f.server_unix_seconds+c.growth_seconds<end))
            .map(|c|{let target=if c.code==p.primary{14}else if matches!(c.code,"rice"|"wheat"){8}else{4};
                let need=target-qty(&b,c.code)-qty(&planned,c.code);(c,need)})
            .filter(|(_,need)|*need>0).max_by_key(|(_,need)|*need).map(|(c,_)|c);
        if let Some(c)=chosen{
            let cmd=FarmCommand{request_id:v.key(),plot_id:plot.plot_id,action:FarmAction::Plant{crop:c.code.into()}};
            if v.counts.take(s.farm_command(a,&cmd).await).is_some(){
                *b.entry(c.seed_code.into()).or_default()-=1;
                *planned.entry(c.code.into()).or_default()+=i64::from(c.base_yield);left-=1;
            }
        }
    }
    let title=s.titles(a).await.unwrap();
    for slot in &title.slots{
        if slot.code.is_none()&&slot.switch_at<=title.server_unix_seconds{
            if let Some(t)=title.earned.iter().find(|t|!title.slots.iter().any(|x|x.code.as_deref()==Some(t.code.as_str()))){
                let cmd=EquipTitle{request_id:v.key(),slot:slot.slot,code:Some(t.code.clone())};
                v.counts.take(s.equip_title(a,&cmd).await);
                break;
            }
        }
    }
    // Fixed bounded quotes, one sale and one purchase per visit. This is
    // deliberately a simple policy rather than an optimized trading bot.
    let inv=s.inventory(a,0).await.unwrap();
    let usable=inv.stock.iter().map(|b|(b.item_code.clone(),b.usable_units)).collect::<BTreeMap<_,_>>();
    let pipeline=inv.stock.iter().map(|b|(b.item_code.clone(),b.usable_units+b.transit_units)).collect::<BTreeMap<_,_>>();
    let book=s.market(a,"rice").await.unwrap();
    let mut sales=Vec::new();
    for code in ITEMS{
        if book.own_open.iter().any(|o|o.item_code==code&&o.side=="sell"){continue;}
        let keep=if code.ends_with("_seed"){4}else if matches!(code,"rice"|"wheat"){8}else{3};
        let surplus=qty(&usable,code)-keep;
        if surplus>0{sales.push((code,surplus));}
    }
    sales.sort_by_key(|(code,n)|(std::cmp::Reverse(*n),*code));
    // Keep the original ranking in baseline mode. The alternative favors
    // real visible crossing bids, not fictitious demand or price changes.
    let mut ranked=Vec::new();
    if demand_aware{
        for &(code,surplus) in &sales{
            let view=s.market(a,code).await.unwrap();
            let ask=(npc::base_price(code)*9/10).max(1);
            let crossing=view.bids.iter().filter(|b|!b.mine&&b.effective_limit_minor>=ask)
                .map(|b|i64::from(b.remaining)).sum::<i64>();
            ranked.push((code,surplus,crossing));
        }
        ranked.sort_by_key(|(code,n,crossing)|(std::cmp::Reverse((*n).min(*crossing).min(6)),std::cmp::Reverse(*n),*code));
    }else{
        ranked.extend(sales.iter().map(|(code,n)|(*code,*n,0)));
    }
    if let Some(&(code,surplus,_))=ranked.first(){
        // Aggregated usable stock may span multiple inventory pages.
        // Scan all pages for the actual oldest available lot of this SKU.
        let mut batch=inv.batches.iter().filter(|b|b.item_code==code&&!b.expired&&b.available_at.is_none()&&b.quantity>b.reserved_units)
            .min_by_key(|b|(b.expires_at.unwrap_or(i64::MAX),b.batch_id)).cloned();
        let mut cursor=inv.next_after_id;
        while let Some(after)=cursor{
            let page=s.inventory(a,after).await.unwrap();
            if let Some(candidate)=page.batches.into_iter().filter(|b|b.item_code==code&&!b.expired&&b.available_at.is_none()&&b.quantity>b.reserved_units)
                .min_by_key(|b|(b.expires_at.unwrap_or(i64::MAX),b.batch_id)){
                if batch.as_ref().is_none_or(|b|(candidate.expires_at.unwrap_or(i64::MAX),candidate.batch_id)<(b.expires_at.unwrap_or(i64::MAX),b.batch_id)){
                    batch=Some(candidate);
                }
            }
            cursor=page.next_after_id;
            assert!(cursor.is_none_or(|next|next>after),"non-advancing inventory cursor");
        }
        if let Some(batch)=batch{
            let units=i64::from(batch.quantity-batch.reserved_units).min(surplus).min(6) as i32;
            market(&s,&p,&mut v,MarketAction::Sell{batch_id:batch.batch_id,quantity:units,
                limit_minor:(npc::base_price(code)*9/10).max(1)}).await;
        }
    }
    let mut priorities=vec![("rice",4_i64),("wheat",3),("herb",3),("pill",1)];
    let primary=dao_engine::farm::crop(p.primary).unwrap();
    priorities.insert(2,(primary.seed_code,2));
    if let Some(r)=npc::recipe(p.role){for &(code,n) in r.inputs{priorities.push((code,i64::from(n)*2));}}
    if p.index%4==0{priorities.extend([("wood",2),("ore",1),("tool",1)]);}
    for (code,target) in priorities{
        if book.own_open.iter().any(|o|o.item_code==code&&o.side=="buy"){continue;}
        let need=target-qty(&pipeline,code);
        let price=npc::base_price(code)*12/10+40;
        let units=need.min((book.available_minor-800).max(0)/price).min(4);
        if units>0{
            market(&s,&p,&mut v,MarketAction::Buy{item_code:code.into(),quantity:units as i32,limit_minor:price}).await;
            break;
        }
    }
    v.counts
}

// Test-only settlement variants. No production API, schema migration or
// clock setting enables these rebates. Apply only after regular maintenance
// has committed delivery and all concurrent visits have completed.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Fiscal{Baseline,Freight,ReducedLeak}
impl Fiscal{
    fn parse(value:&str)->Self{match value{
        "baseline"=>Self::Baseline,"freight"=>Self::Freight,"reduced_leak"=>Self::ReducedLeak,
        _=>panic!("invalid fiscal pilot policy"),
    }}
    fn rates(self)->(i64,i64){match self{
        Self::Baseline=>(0,0),Self::Freight=>(90,0),Self::ReducedLeak=>(90,80),
    }}
}
async fn fiscal_settle(p:&PgPool,policy:Fiscal)->i64{
    if policy==Fiscal::Baseline{return 0;}
    let (freight_pct,commission_pct)=policy.rates();
    let mut tx=p.begin().await.unwrap();
    // The test runs this between visit batches. Retain the market's global
    // lock as an additional guard. A local fill qualifies immediately;
    // cross-region fees qualify only for actual successful delivery.
    sqlx::query("SELECT pg_advisory_xact_lock(3419325)").execute(&mut *tx).await.unwrap();
    let rows=sqlx::query_as::<_,(i64,i64,i64)>(
      "WITH eligible AS(
        SELECT t.id,t.seller_id,t.freight_minor*$1::bigint/100 AS freight_return,
          t.commission_minor*$2::bigint/100 AS fee_return
        FROM dao.market_trades t LEFT JOIN dao.shipments s ON s.trade_id=t.id
        WHERE (t.freight_minor=0 OR s.status='delivered')
          AND NOT EXISTS(SELECT 1 FROM playtest_fixture.fiscal_rebates r WHERE r.trade_id=t.id)
      ), recorded AS(
        INSERT INTO playtest_fixture.fiscal_rebates(trade_id,character_id,freight_return,fee_return,occurred_at)
        SELECT id,seller_id,freight_return,fee_return,dao.game_second()
        FROM eligible WHERE freight_return+fee_return>0
        ON CONFLICT(trade_id) DO NOTHING
        RETURNING character_id,freight_return,fee_return
      )
      SELECT character_id,sum(freight_return)::bigint,sum(fee_return)::bigint
      FROM recorded GROUP BY character_id ORDER BY character_id"
    ).bind(freight_pct).bind(commission_pct).fetch_all(&mut *tx).await.unwrap();
    let total=rows.iter().map(|(_,f,c)|f+c).sum::<i64>();
    if total>0{
        let n=sqlx::query("UPDATE dao.world SET market_treasury_minor=market_treasury_minor-$1
          WHERE id=1 AND market_treasury_minor>=$1")
            .bind(total).execute(&mut *tx).await.unwrap().rows_affected();
        assert_eq!(n,1,"fiscal pilot cannot mint funds");
        for (id,freight,commission) in rows{
            let n=sqlx::query("UPDATE dao.wallets SET balance_minor=balance_minor+$2 WHERE character_id=$1")
                .bind(id).bind(freight+commission).execute(&mut *tx).await.unwrap().rows_affected();
            assert_eq!(n,1);
        }
    }
    tx.commit().await.unwrap();
    total
}
async fn fiscal_metrics(p:&PgPool)->(i64,i64,i64){
    sqlx::query_as("SELECT count(*),COALESCE(sum(freight_return),0)::bigint,COALESCE(sum(fee_return),0)::bigint
      FROM playtest_fixture.fiscal_rebates").fetch_one(p).await.unwrap()
}
#[test]
fn fiscal_candidate_rates(){
    assert_eq!(Fiscal::Baseline.rates(),(0,0));
    assert_eq!(Fiscal::Freight.rates(),(90,0));
    assert_eq!(Fiscal::ReducedLeak.rates(),(90,80));
}

// The same human subjects optionally take one real local-origin job per
// ordinary visit, after farm/trade actions. No extra labor or fiscal grant.
async fn carrier_visit(s:&Storage,p:&Player,day:i64,phase:i64)->Counts{
    let mut counts=Counts::default();
    let v=s.carrier(&p.subject).await.unwrap();
    if v.active<v.active_limit{
        if let Some(o)=v.offers.iter().filter(|o|o.labor<=v.labor_remaining)
            .max_by_key(|o|(o.wage_minor/i64::from(o.labor),o.wage_minor,std::cmp::Reverse(o.trade_id))){
            let cmd=CarrierCommand{request_id:format!("play-carrier-{:05}-{:04}-{}",p.index,day,phase),trade_id:o.trade_id};
            counts.take(s.carrier_claim(&p.subject,&cmd).await);
        }
    }
    counts
}
async fn carrier_metrics(p:&PgPool)->(i64,i64,i64,i64,i64,i64,i64,i64,i64){
    sqlx::query_as("SELECT count(*),count(*) FILTER(WHERE z.paid),count(*) FILTER(WHERE z.paid=false),
      count(*) FILTER(WHERE z.trade_id IS NULL),
      COALESCE(sum(j.wage_minor) FILTER(WHERE z.paid),0)::bigint,
      COALESCE(sum(j.wage_minor) FILTER(WHERE z.trade_id IS NULL),0)::bigint,
      COALESCE(sum(j.labor),0)::bigint,COALESCE(sum(j.original_arrival_at-j.arrival_at) FILTER(WHERE z.paid),0)::bigint,
      count(DISTINCT j.character_id) FILTER(WHERE z.paid)
      FROM dao.carrier_jobs j LEFT JOIN dao.carrier_settlements z ON z.trade_id=j.trade_id")
      .fetch_one(p).await.unwrap()
}
async fn settle(s:&Storage){
    for _ in 0..10_000{if s.market_maintenance().await.unwrap()==(0,0){break;}}
    for _ in 0..2_000{if !s.land_maintenance().await.unwrap(){break;}}
}
async fn audit(p:&PgPool){
    let money:i64=sqlx::query_scalar(
      "SELECT (starter_reserve_minor+market_treasury_minor+land_treasury_minor+carrier_escrow_minor+
       (SELECT COALESCE(sum(balance_minor),0) FROM dao.wallets)+
       (SELECT COALESCE(sum(reserved_minor),0) FROM dao.market_orders)+
       (SELECT COALESCE(sum(treasury_minor),0) FROM dao.sects))::bigint FROM dao.world WHERE id=1"
    ).fetch_one(p).await.unwrap();
    assert_eq!(money,10_000_000,"global money conservation");
    let checks=[
      ("wallets","WITH legs AS (
        SELECT buyer_id AS id,buyer_wallet_delta AS delta FROM dao.market_cash_events
        UNION ALL SELECT seller_id,seller_wallet_delta FROM dao.market_cash_events WHERE seller_id IS NOT NULL
        UNION ALL SELECT character_id,wallet_delta FROM dao.sect_cash_events
        UNION ALL SELECT character_id,-fee_minor FROM dao.land_commands
        UNION ALL SELECT character_id,freight_return+fee_return FROM playtest_fixture.fiscal_rebates
        UNION ALL SELECT j.character_id,j.wage_minor FROM dao.carrier_jobs j JOIN dao.carrier_settlements z ON z.trade_id=j.trade_id WHERE z.paid
       ), totals AS (SELECT id,sum(delta) AS delta FROM legs GROUP BY id)
       SELECT count(*) FROM dao.wallets w JOIN dao.ledger l ON l.character_id=w.character_id AND l.kind='starter_grant'
       LEFT JOIN totals t ON t.id=w.character_id WHERE w.balance_minor<>l.amount_minor+COALESCE(t.delta,0)"),
      ("personal stock","WITH m AS(SELECT batch_id,character_id,item_code,sum(delta) AS q FROM dao.inventory_movements GROUP BY batch_id,character_id,item_code)
       SELECT count(*) FROM m FULL JOIN dao.inventory_batches b ON b.id=m.batch_id AND b.character_id=m.character_id AND b.item_code=m.item_code
       WHERE COALESCE(m.q,0)<>COALESCE(b.quantity,0)"),
      ("shared stock","WITH m AS(SELECT batch_id,sum(delta) AS q FROM dao.sect_movements GROUP BY batch_id)
       SELECT count(*) FROM dao.sect_batches b LEFT JOIN m ON m.batch_id=b.id WHERE b.quantity<>COALESCE(m.q,0)"),
      ("escrow","WITH e AS(SELECT order_id,sum(escrow_delta) AS q FROM dao.market_cash_events GROUP BY order_id)
       SELECT count(*) FROM dao.market_orders o LEFT JOIN e ON e.order_id=o.id WHERE reserved_minor<>COALESCE(e.q,0)"),
      ("reserved goods","WITH h AS(SELECT batch_id,owner_id,sum(remaining) AS units FROM dao.market_orders WHERE status='open' AND side='sell' GROUP BY batch_id,owner_id)
       SELECT count(*) FROM h FULL JOIN dao.inventory_batches b ON h.batch_id=b.id AND h.owner_id=b.character_id WHERE COALESCE(h.units,0)<>COALESCE(b.reserved_units,0)"),
      ("land reserve","SELECT count(*) FROM dao.world WHERE land_treasury_minor<>(SELECT COALESCE(sum(fee_minor),0) FROM dao.land_commands)"),
      ("market reserve","SELECT count(*) FROM dao.world WHERE market_treasury_minor+carrier_escrow_minor<>(SELECT COALESCE(sum(treasury_delta),0) FROM dao.market_cash_events)-(SELECT COALESCE(sum(freight_return+fee_return),0) FROM playtest_fixture.fiscal_rebates)-(SELECT COALESCE(sum(j.wage_minor),0) FROM dao.carrier_jobs j JOIN dao.carrier_settlements z ON z.trade_id=j.trade_id WHERE z.paid)"),
      ("carrier escrow","SELECT count(*) FROM dao.world WHERE carrier_escrow_minor<>(SELECT COALESCE(sum(j.wage_minor),0) FROM dao.carrier_jobs j LEFT JOIN dao.carrier_settlements z ON z.trade_id=j.trade_id WHERE z.trade_id IS NULL)"),
      ("carrier jobs","SELECT count(*) FROM dao.carrier_jobs j JOIN dao.market_trades t ON t.id=j.trade_id JOIN dao.shipments s ON s.trade_id=j.trade_id
        JOIN dao.characters c ON c.id=j.character_id LEFT JOIN dao.carrier_settlements z ON z.trade_id=j.trade_id
        WHERE c.is_npc OR c.region<>s.from_region OR c.id IN (t.buyer_id,t.seller_id)
        OR j.original_arrival_at<>t.arrival_at OR j.arrival_at<>s.arrival_at OR j.claimed_at<t.occurred_at
        OR j.wage_minor<>LEAST(t.freight_minor*9/10,j.labor*50)
        OR (s.status='pending')<>(z.trade_id IS NULL)
        OR (z.trade_id IS NOT NULL AND (z.paid<>(s.status='delivered') OR z.settled_at<>s.settled_at))"),
      ("carrier labor","WITH j AS(SELECT character_id,claimed_at/86400 AS day,sum(labor) AS used FROM dao.carrier_jobs GROUP BY 1,2)
       SELECT count(*) FROM j LEFT JOIN dao.farm_labor l ON l.character_id=j.character_id AND l.day_number=j.day WHERE j.used>COALESCE(l.used,0)"),
      ("carrier active cap","SELECT count(*) FROM (SELECT j.character_id FROM dao.carrier_jobs j LEFT JOIN dao.carrier_settlements z ON z.trade_id=j.trade_id WHERE z.trade_id IS NULL GROUP BY j.character_id HAVING count(*)>2) a"),
      ("fiscal eligibility","SELECT count(*) FROM playtest_fixture.fiscal_rebates r JOIN dao.market_trades t ON t.id=r.trade_id
       LEFT JOIN dao.shipments s ON s.trade_id=t.id
       WHERE r.character_id<>t.seller_id OR r.freight_return>t.freight_minor*90/100
         OR r.fee_return>t.commission_minor*80/100
         OR r.occurred_at<t.occurred_at OR (t.freight_minor>0 AND
           (s.status IS DISTINCT FROM 'delivered' OR r.occurred_at<s.settled_at))"),
      ("sect reserve","SELECT count(*) FROM dao.sects s WHERE treasury_minor<>(SELECT COALESCE(sum(treasury_delta),0) FROM dao.sect_cash_events e WHERE e.sect_id=s.id)"),
      ("player deposits","SELECT count(*) FROM dao.profession_deposits d WHERE remaining+COALESCE((SELECT sum(output_units) FROM dao.cultivation_commands c WHERE c.region=d.region AND c.output_item=d.item_code AND c.kind='produce'),0)<>7200"),
      ("NPC deposits","SELECT count(*) FROM dao.npc_agents a WHERE role IN ('miner','woodcutter') AND resource_remaining+COALESCE((SELECT sum(delta) FROM dao.inventory_movements m WHERE m.character_id=a.character_id AND m.kind='npc_production'),0)<>720"),
      ("NPC turns","SELECT count(*) FROM dao.npc_agents a WHERE turns<>(SELECT count(*) FROM dao.npc_turns t WHERE t.slot=a.slot) OR missed_rations<>(SELECT count(*) FROM dao.npc_turns t WHERE t.slot=a.slot AND NOT t.ate)"),
      ("starter plots","SELECT count(*) FROM dao.characters c WHERE (SELECT count(*) FROM dao.plots p WHERE p.character_id=c.id AND p.lease_id IS NULL)<>4"),
      ("closed lease","SELECT count(*) FROM dao.plantings p JOIN dao.plots l ON l.id=p.plot_id JOIN dao.land_leases z ON z.id=l.lease_id WHERE z.released_at IS NOT NULL AND p.status='active'"),
      ("duplicate tiles","SELECT count(*) FROM (SELECT x,y FROM dao.land_leases WHERE released_at IS NULL GROUP BY x,y HAVING count(*)>1) q"),
      ("due queue","SELECT (SELECT count(*) FROM dao.shipments WHERE status='pending' AND arrival_at<=dao.game_second())+(SELECT count(*) FROM dao.market_orders WHERE status='open' AND expires_at<=dao.game_second())+(SELECT count(*) FROM dao.land_leases WHERE released_at IS NULL AND ends_at<=dao.game_second())"),
    ];
    for (name,q) in checks{
        let bad:i64=sqlx::query_scalar(q).fetch_one(p).await.unwrap();
        assert_eq!(bad,0,"{name}");
    }
}
async fn metrics(p:&PgPool)->Vec<i64>{
    let qs=[
      "SELECT count(*) FROM dao.characters WHERE NOT is_npc",
      "SELECT count(*) FROM dao.npc_turns",
      "SELECT count(*) FROM dao.npc_turns WHERE NOT ate",
      "SELECT count(*) FROM dao.characters c WHERE NOT is_npc AND EXISTS(SELECT 1 FROM dao.inventory_batches b WHERE b.character_id=c.id AND b.item_code='rice' AND b.quantity>b.reserved_units AND b.available_at IS NULL AND (b.expires_at IS NULL OR b.expires_at>to_timestamp(dao.game_second()))) AND EXISTS(SELECT 1 FROM dao.inventory_batches b WHERE b.character_id=c.id AND b.item_code='wheat' AND b.quantity>b.reserved_units AND b.available_at IS NULL AND (b.expires_at IS NULL OR b.expires_at>to_timestamp(dao.game_second())))",
      "SELECT count(*) FROM dao.characters c JOIN dao.wallets w ON w.character_id=c.id WHERE NOT c.is_npc AND w.balance_minor<800",
      "SELECT count(*) FROM dao.cultivation WHERE stage>=1",
      "SELECT COALESCE(sum(stage),0)::bigint FROM dao.cultivation",
      "SELECT count(*) FROM dao.market_trades",
      "SELECT COALESCE(sum(quantity),0)::bigint FROM dao.market_trades",
      "SELECT COALESCE(sum(initial_quantity),0)::bigint FROM dao.market_orders WHERE side='buy'",
      "SELECT COALESCE(sum(initial_quantity-remaining),0)::bigint FROM dao.market_orders WHERE side='buy'",
      "SELECT count(*) FROM dao.shipments WHERE status='delivered'",
      "SELECT count(*) FROM dao.shipments WHERE status='spoiled'",
      "SELECT COALESCE(-sum(delta),0)::bigint FROM dao.inventory_movements WHERE kind='spoilage'",
      "SELECT count(*) FROM dao.land_forfeitures",
      "SELECT count(*) FROM dao.land_leases WHERE released_at IS NULL",
      "SELECT count(*) FROM dao.disaster_events WHERE warning_at<=dao.game_second()",
      "SELECT count(*) FROM dao.sect_projects",
      "SELECT market_treasury_minor FROM dao.world WHERE id=1",
      "SELECT land_treasury_minor FROM dao.world WHERE id=1",
      "SELECT starter_reserve_minor FROM dao.world WHERE id=1",
      "SELECT COALESCE(sum(remaining),0)::bigint FROM dao.profession_deposits",
      "SELECT COALESCE(sum(resource_remaining),0)::bigint FROM dao.npc_agents",
      "SELECT count(*) FROM dao.title_awards",
    ];
    let mut result=Vec::new();
    for q in qs{result.push(sqlx::query_scalar::<_,i64>(q).fetch_one(p).await.unwrap());}
    result
}
// Aggregates are cumulative to the checkpoint; order counts represent
// submitted volume, not unique demand. Keep actor type and SKU separate.
#[derive(sqlx::FromRow)]
struct ItemMetrics{
    actor:String,item_code:String,br:i64,bf:i64,bc:i64,bo:i64,sr:i64,sf:i64,sc:i64,so:i64,
    bought:i64,gross:i64,usable:i64,holders:i64,expired:i64,reserved:i64,transit:i64,produced:i64,discarded:i64,
}
async fn diagnostics(p:&PgPool,day:i64,items:&mut impl Write,cohorts:&mut impl Write,flow:&mut impl Write,log:bool){
    let rows=sqlx::query_as::<_,ItemMetrics>(
      "WITH actors AS(SELECT id,CASE WHEN is_npc THEN 'npc' ELSE 'human' END AS actor FROM dao.characters),
       orders AS(SELECT a.actor,o.item_code,
       COALESCE(sum(initial_quantity) FILTER(WHERE side='buy'),0)::bigint AS br,
       COALESCE(sum(initial_quantity-remaining) FILTER(WHERE side='buy'),0)::bigint AS bf,
       COALESCE(sum(remaining) FILTER(WHERE side='buy' AND status='cancelled'),0)::bigint AS bc,
       COALESCE(sum(remaining) FILTER(WHERE side='buy' AND status='open'),0)::bigint AS bo,
       COALESCE(sum(initial_quantity) FILTER(WHERE side='sell'),0)::bigint AS sr,
       COALESCE(sum(initial_quantity-remaining) FILTER(WHERE side='sell'),0)::bigint AS sf,
       COALESCE(sum(remaining) FILTER(WHERE side='sell' AND status='cancelled'),0)::bigint AS sc,
       COALESCE(sum(remaining) FILTER(WHERE side='sell' AND status='open'),0)::bigint AS so
       FROM dao.market_orders o JOIN actors a ON a.id=o.owner_id GROUP BY a.actor,o.item_code),
       trades AS(SELECT a.actor,t.item_code,sum(t.quantity)::bigint AS units,sum(t.quantity*t.price_minor)::bigint AS gross
        FROM dao.market_trades t JOIN actors a ON a.id=t.buyer_id GROUP BY a.actor,t.item_code),
       batches AS(SELECT a.actor,b.item_code,
        COALESCE(sum(b.quantity-b.reserved_units) FILTER(WHERE b.available_at IS NULL AND (b.expires_at IS NULL OR b.expires_at>to_timestamp(dao.game_second()))),0)::bigint AS usable,
        count(DISTINCT b.character_id) FILTER(WHERE b.available_at IS NULL AND b.quantity>b.reserved_units AND (b.expires_at IS NULL OR b.expires_at>to_timestamp(dao.game_second()))) AS holders,
        COALESCE(sum(b.quantity) FILTER(WHERE b.expires_at<=to_timestamp(dao.game_second())),0)::bigint AS expired,
        sum(b.reserved_units)::bigint AS reserved,
        COALESCE(sum(b.quantity) FILTER(WHERE b.available_at IS NOT NULL),0)::bigint AS transit
        FROM dao.inventory_batches b JOIN actors a ON a.id=b.character_id GROUP BY a.actor,b.item_code),
       movements AS(SELECT a.actor,m.item_code,
         COALESCE(sum(delta) FILTER(WHERE kind IN ('harvest','seed_output','npc_production','profession_output')),0)::bigint AS produced,
         COALESCE(-sum(delta) FILTER(WHERE kind='spoilage'),0)::bigint AS discarded
         FROM dao.inventory_movements m JOIN actors a ON a.id=m.character_id GROUP BY a.actor,m.item_code),
       catalog AS(SELECT actor,item_code FROM (VALUES ('npc'),('human')) a(actor)
         CROSS JOIN unnest(ARRAY['rice','wheat','herb','bamboo','rice_seed','wheat_seed','herb_seed','bamboo_seed','ore','wood','pill','tool']) AS i(item_code))
       SELECT k.actor,k.item_code,COALESCE(o.br,0) AS br,COALESCE(o.bf,0) AS bf,COALESCE(o.bc,0) AS bc,COALESCE(o.bo,0) AS bo,
         COALESCE(o.sr,0) AS sr,COALESCE(o.sf,0) AS sf,COALESCE(o.sc,0) AS sc,COALESCE(o.so,0) AS so,COALESCE(t.units,0) AS bought,COALESCE(t.gross,0) AS gross,
         COALESCE(b.usable,0) AS usable,COALESCE(b.holders,0) AS holders,COALESCE(b.expired,0) AS expired,COALESCE(b.reserved,0) AS reserved,COALESCE(b.transit,0) AS transit,
         COALESCE(m.produced,0) AS produced,COALESCE(m.discarded,0) AS discarded
       FROM catalog k LEFT JOIN orders o USING(actor,item_code) LEFT JOIN trades t USING(actor,item_code)
        LEFT JOIN batches b USING(actor,item_code) LEFT JOIN movements m USING(actor,item_code) ORDER BY k.actor,k.item_code"
    ).fetch_all(p).await.unwrap();
    for ItemMetrics{actor,item_code:item,br,bf,bc,bo,sr,sf,sc,so,bought,gross,usable,holders,expired,reserved,transit,produced,discarded} in rows{
        assert_eq!(br,bf+bc+bo);assert_eq!(sr,sf+sc+so);assert_eq!(bf,bought);
        let line=format!("{day},{actor},{item},{br},{bf},{bc},{bo},{sr},{sf},{sc},{so},{bought},{gross},{usable},{holders},{expired},{reserved},{transit},{produced},{discarded}");
        writeln!(items,"{line}").unwrap();if log{println!("PLAYTEST_ITEM {line}");}
    }
    let rows=sqlx::query_as::<_,(String,String,String,i64,i64,i64,i64,i64,i64,i64)>(
      "WITH esc AS(SELECT owner_id,sum(reserved_minor)::bigint AS cash FROM dao.market_orders GROUP BY owner_id),
       food AS(SELECT character_id,count(DISTINCT item_code) AS foods FROM dao.inventory_batches
        WHERE item_code IN ('rice','wheat') AND available_at IS NULL AND quantity>reserved_units
          AND (expires_at IS NULL OR expires_at>to_timestamp(dao.game_second())) GROUP BY character_id)
       SELECT CASE WHEN c.is_npc THEN 'npc' ELSE 'human' END AS actor,c.region,
         COALESCE(n.role,cv.profession,'none') AS profession,count(*),sum(w.balance_minor)::bigint,
         COALESCE(sum(e.cash),0)::bigint,count(*) FILTER(WHERE w.balance_minor<800),
         COALESCE(sum(cv.stage),0)::bigint,count(*) FILTER(WHERE cv.stage>=1),count(*) FILTER(WHERE f.foods=2)
       FROM dao.characters c JOIN dao.wallets w ON w.character_id=c.id LEFT JOIN dao.npc_agents n ON n.character_id=c.id
         LEFT JOIN dao.cultivation cv ON cv.character_id=c.id LEFT JOIN esc e ON e.owner_id=c.id
         LEFT JOIN food f ON f.character_id=c.id GROUP BY 1,2,3 ORDER BY 1,2,3"
    ).fetch_all(p).await.unwrap();
    for (actor,region,role,n,cash,esc,low,stage,advanced,food) in rows{
        let line=format!("{day},{actor},{region},{role},{n},{cash},{esc},{low},{stage},{advanced},{food}");
        writeln!(cohorts,"{line}").unwrap();if log{println!("PLAYTEST_COHORT {line}");}
    }
    let rows=sqlx::query_as::<_,(String,String,String,String,i64,i64,i64,i64,i64)>(
      "SELECT CASE WHEN b.is_npc THEN 'npc' ELSE 'human' END,CASE WHEN s.is_npc THEN 'npc' ELSE 'human' END,
         t.region,t.seller_region,count(*),sum(t.quantity)::bigint,sum(t.quantity*t.price_minor)::bigint,
         sum(t.commission_minor)::bigint,sum(t.freight_minor)::bigint
       FROM dao.market_trades t JOIN dao.characters b ON b.id=t.buyer_id JOIN dao.characters s ON s.id=t.seller_id
       GROUP BY 1,2,3,4 ORDER BY 1,2,3,4"
    ).fetch_all(p).await.unwrap();
    for (buyer,seller,region,src,n,units,gross,fee,freight) in rows{
        let line=format!("{day},{buyer},{seller},{region},{src},{n},{units},{gross},{fee},{freight}");
        writeln!(flow,"{line}").unwrap();if log{println!("PLAYTEST_FLOW {line}");}
    }
    items.flush().unwrap();cohorts.flush().unwrap();flow.flush().unwrap();
}

async fn set_clock(p:&PgPool,at:i64){
    let n=sqlx::query("UPDATE playtest_fixture.clock SET second=$1 WHERE id=1 AND second<=$1")
        .bind(at).execute(p).await.unwrap().rows_affected();
    assert_eq!(n,1);
}
#[tokio::test]
#[ignore="explicit fresh disposable dao_playtest_test only"]
async fn real_economy_playtest(){
    let url=std::env::var("DAO_PLAYTEST_DATABASE_URL").unwrap();
    let requested:usize=std::env::var("DAO_PLAYTEST_PLAYERS").unwrap_or("10".into()).parse().unwrap();
    let days:i64=std::env::var("DAO_PLAYTEST_DAYS").unwrap_or("28".into()).parse().unwrap();
    let crisis=std::env::var("DAO_PLAYTEST_DISASTERS").unwrap_or("1".into())=="1";
    let policy=std::env::var("DAO_PLAYTEST_POLICY").unwrap_or("baseline".into());
    assert!(matches!(policy.as_str(),"baseline"|"demand"));
    let demand_aware=policy=="demand";
    let fiscal_name=std::env::var("DAO_PLAYTEST_FISCAL").unwrap_or("baseline".into());
    let fiscal=Fiscal::parse(&fiscal_name);
    let carrier_enabled=std::env::var("DAO_PLAYTEST_CARRIER").unwrap_or("0".into())=="1";
    assert!(!carrier_enabled||fiscal==Fiscal::Baseline,"cannot combine carrier wages and experimental freight rebates");
    let npc_name=std::env::var("DAO_PLAYTEST_NPC_POLICY").unwrap_or("baseline".into());
    let npc_policy=dao_engine::npc::Policy::parse(&npc_name).expect("known NPC policy");
    #[cfg(not(feature="npc-experiment"))]
    assert_eq!(npc_policy,dao_engine::npc::Policy::Baseline,"experiment feature required");
    println!("POLICY {policy} FISCAL {fiscal_name} NPC {npc_name} CARRIER {carrier_enabled}");
    assert!((1..=1000).contains(&requested)&&(1..=365).contains(&days));
    let p=PgPool::connect(&url).await.unwrap();
    let (db,fresh)=sqlx::query_as::<_,(String,bool)>("SELECT current_database(),to_regnamespace('dao') IS NULL AND to_regnamespace('playtest_fixture') IS NULL")
        .fetch_one(&p).await.unwrap();
    assert_eq!(db,"dao_playtest_test");
    assert!(fresh,"refusing to alter an existing database");
    let s=Storage::connect(&url).await.unwrap();
    sqlx::raw_sql("CREATE SCHEMA playtest_fixture;
      CREATE TABLE playtest_fixture.clock(id integer PRIMARY KEY CHECK(id=1),second bigint NOT NULL);
      CREATE TABLE playtest_fixture.fiscal_rebates(
        trade_id bigint PRIMARY KEY REFERENCES dao.market_trades(id),
        character_id bigint NOT NULL REFERENCES dao.characters(id),
        freight_return bigint NOT NULL CHECK(freight_return>=0),
        fee_return bigint NOT NULL CHECK(fee_return>=0),
        occurred_at bigint NOT NULL CHECK(occurred_at>=0),
        CHECK(freight_return+fee_return>0));
      CREATE TRIGGER fiscal_rebate_immutable BEFORE UPDATE OR DELETE ON playtest_fixture.fiscal_rebates
        FOR EACH ROW EXECUTE FUNCTION dao.reject_inventory_movement_change();
      CREATE OR REPLACE FUNCTION dao.game_second() RETURNS bigint LANGUAGE sql VOLATILE AS
      $$ SELECT second FROM playtest_fixture.clock WHERE id=1 $$;").execute(&p).await.unwrap();
    sqlx::query("INSERT INTO playtest_fixture.clock VALUES(1,$1)").bind(START).execute(&p).await.unwrap();
    assert_eq!(s.bootstrap_npcs().await.unwrap(),14);
    let began=Instant::now();
    let mut players=Vec::new();
    let mut rejected_admission=0;
    for base in (0..requested).step_by(CONCURRENCY){
        let mut tasks=Vec::new();
        for index in base..requested.min(base+CONCURRENCY){
            let s=s.clone();
            tasks.push(tokio::spawn(async move{
                let subject=Subject::verified_external("playtest",&format!("player-{index:04}")).unwrap();
                let role=PROFESSIONS[index%PROFESSIONS.len()];
                let primary=CROPS[index%CROPS.len()].code;
                match s.provision(&subject).await{
                    Ok(_)=>{
                        let cmd=CultCommand{request_id:format!("play-choose-{index:08}"),action:CultAction::Choose{profession:role.into()}};
                        s.cultivation_command(&subject,&cmd).await.unwrap();
                        Some(Player{index,subject,role,primary})
                    },
                    Err(StorageError::ReserveExhausted)=>None,
                    Err(e)=>panic!("unexpected admission failure: {e:?}"),
                }
            }));
        }
        for t in tasks{match t.await.unwrap(){Some(p)=>players.push(p),None=>rejected_admission+=1}}
    }
    let expected=requested.min(986);
    assert_eq!(players.len(),expected);
    assert_eq!(rejected_admission,requested-expected);
    println!("ADMISSION requested={requested} admitted={} rejected_reserve={rejected_admission}",players.len());
    if players.len()>=2{
        let a=&players[0].subject;
        let b=&players[1].subject;
        let r=s.sect_command(a,&SectCommand{request_id:"playtest-sect-found-01".into(),action:SectAction::Create{name:"Playtest Hall".into()}}).await.unwrap();
        s.sect_command(b,&SectCommand{request_id:"playtest-sect-join-001".into(),action:SectAction::Join{sect_id:r.sect_id}}).await.unwrap();
        for who in [a,b]{
            let v=s.inventory(who,0).await.unwrap();
            let rice=v.batches.iter().find(|x|x.item_code=="rice").unwrap();
            s.sect_command(who,&SectCommand{request_id:"playtest-sect-rice-01".into(),action:SectAction::DonateGoods{batch_id:rice.batch_id,quantity:2}}).await.unwrap();
        }
        let home=s.sect(a).await.unwrap().home.unwrap();
        s.sect_command(a,&SectCommand{request_id:"playtest-sect-ration1".into(),action:SectAction::ClaimRation{batch_id:home.batches[0].batch_id,quantity:1}}).await.unwrap();
    }
    let report=std::env::var("DAO_PLAYTEST_REPORT").unwrap_or("target/dao-playtest.csv".into());
    let path=std::path::Path::new(&report);
    if let Some(dir)=path.parent().filter(|x|!x.as_os_str().is_empty()){std::fs::create_dir_all(dir).unwrap();}
    let mut out=BufWriter::new(std::fs::File::create(path).unwrap());
    writeln!(out,"day,requested,admission_rejected,disasters,human_attempted,human_accepted,human_rejected,wall_ms,admitted,npc_turns,npc_missed,human_rice_and_wheat,human_cash_below_8,stage_ge_1,stage_sum,trades,trade_units,buy_requested,buy_filled,delivered,shipment_spoiled,discarded_units,forfeited_crops,held_leases,published_events,sect_projects,market_treasury_minor,land_treasury_minor,starter_reserve_minor,player_deposits,npc_deposits,title_awards").unwrap();
    let mut counts=Counts::default();
    let mut carrier_report=BufWriter::new(std::fs::File::create(path.with_extension("carrier.csv")).unwrap());
    writeln!(carrier_report,"day,enabled,claimed,paid,refunded,pending,earned_minor,escrow_minor,labor,saved_seconds,earners").unwrap();
    let mut fiscal_report=BufWriter::new(std::fs::File::create(path.with_extension("fiscal.csv")).unwrap());
    writeln!(fiscal_report,"day,policy,rebated_trades,freight_return_minor,fee_return_minor,issued_minor,market_treasury_minor,land_treasury_minor,human_cash_minor,human_escrow_minor,npc_cash_minor,npc_escrow_minor").unwrap();
    let mut details=BufWriter::new(std::fs::File::create(path.with_extension("items.csv")).unwrap());
    writeln!(details,"day,actor,item,buy_requested,buy_filled,buy_cancelled_unfilled,buy_open_unfilled,sell_offered,sell_filled,sell_cancelled_unfilled,sell_open_unfilled,trade_units_bought,trade_value_minor,usable_units,holders,expired_units,reserved_units,transit_units,produced_units,discarded_units").unwrap();
    let mut cohorts=BufWriter::new(std::fs::File::create(path.with_extension("cohorts.csv")).unwrap());
    writeln!(cohorts,"day,actor,region,profession,characters,wallet_minor,escrow_minor,low_cash,stage_sum,stage_ge_1,food_ready").unwrap();
    let mut flow=BufWriter::new(std::fs::File::create(path.with_extension("flows.csv")).unwrap());
    writeln!(flow,"day,buyer,seller,region,seller_region,trades,units,gross_minor,fee_minor,freight_minor").unwrap();
    for day in 0..days{
        for phase in 0..4{
            set_clock(&p,START+day*DAY_SECONDS+phase*VISIT).await;
            if crisis{s.disaster_schedule().await.unwrap();}
            settle(&s).await;
            fiscal_settle(&p,fiscal).await;
            let mut turns=0;
            loop{
                let done=if npc_policy==dao_engine::npc::Policy::Baseline{s.npc_step().await.unwrap()}
                else{
                    #[cfg(feature="npc-experiment")]
                    {s.npc_step_experimental(npc_policy).await.unwrap()}
                    #[cfg(not(feature="npc-experiment"))]
                    {unreachable!()}
                };
                if !done{break;}
                turns+=1;assert!(turns<=14);
            }
            if phase==0||phase==2{
                let offset=(day as usize*17+phase as usize*7)%players.len();
                for base in (0..players.len()).step_by(CONCURRENCY){
                    let mut tasks=Vec::new();
                    for i in base..players.len().min(base+CONCURRENCY){
                        let player=players[(i+offset)%players.len()].clone();
                        tasks.push(tokio::spawn(visit(s.clone(),player,day,phase,demand_aware)));
                    }
                    for t in tasks{counts.add(t.await.unwrap());}
                }
                if carrier_enabled{
                    for i in 0..players.len(){
                        counts.add(carrier_visit(&s,&players[(i+offset)%players.len()],day,phase).await);
                    }
                }
            }
            settle(&s).await;
            fiscal_settle(&p,fiscal).await;
            // Replaying the same eligible deliveries cannot pay again.
            assert_eq!(fiscal_settle(&p,fiscal).await,0);
        }
        audit(&p).await;
        let row=metrics(&p).await;
        let line=row.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        writeln!(out,"{},{},{},{},{},{},{},{},{}",day+1,requested,rejected_admission,if crisis{1}else{0},
            counts.attempted,counts.accepted,counts.rejected,began.elapsed().as_millis(),line).unwrap();
        out.flush().unwrap();
        // Full diagnostics in artifacts and checkpoint logs; logs remain
        // useful even if artifact retrieval is unavailable or expired.
        let checkpoint=day==0||day==days-1||(day+1)%7==0;
        diagnostics(&p,day+1,&mut details,&mut cohorts,&mut flow,checkpoint).await;
        let (claimed,paid,refunded,pending,earned,escrow,labor,saved,earners)=carrier_metrics(&p).await;
        assert_eq!(claimed,paid+refunded+pending);
        if !carrier_enabled{assert_eq!(claimed,0);}
        let carrier_line=format!("{},{},{claimed},{paid},{refunded},{pending},{earned},{escrow},{labor},{saved},{earners}",day+1,if carrier_enabled{1}else{0});
        writeln!(carrier_report,"{carrier_line}").unwrap();carrier_report.flush().unwrap();
        if checkpoint{println!("PLAYTEST_CARRIER {carrier_line}");}
        let (rebated,freight,fee)=fiscal_metrics(&p).await;
        if fiscal==Fiscal::Baseline{assert_eq!((rebated,freight,fee),(0,0,0));}
        if fiscal==Fiscal::Freight{assert_eq!(fee,0);}
        let (hc,he,nc,ne)=sqlx::query_as::<_,(i64,i64,i64,i64)>(
          "WITH escrow AS(SELECT owner_id,sum(reserved_minor)::bigint AS cash FROM dao.market_orders GROUP BY owner_id)
           SELECT COALESCE(sum(w.balance_minor) FILTER(WHERE NOT c.is_npc),0)::bigint,
           COALESCE(sum(e.cash) FILTER(WHERE NOT c.is_npc),0)::bigint,
           COALESCE(sum(w.balance_minor) FILTER(WHERE c.is_npc),0)::bigint,
           COALESCE(sum(e.cash) FILTER(WHERE c.is_npc),0)::bigint
           FROM dao.characters c JOIN dao.wallets w ON w.character_id=c.id LEFT JOIN escrow e ON e.owner_id=c.id"
        ).fetch_one(&p).await.unwrap();
        let issued=10_000_000-row[20];
        let fiscal_line=format!("{},{fiscal_name},{rebated},{freight},{fee},{issued},{},{},{hc},{he},{nc},{ne}",day+1,row[18],row[19]);
        writeln!(fiscal_report,"{fiscal_line}").unwrap();fiscal_report.flush().unwrap();
        if checkpoint{println!("PLAYTEST_FISCAL {fiscal_line}");}
        if checkpoint{
            println!("PLAYTEST_CSV {policy},{},{},{},{},{},{},{},{},{}",day+1,requested,rejected_admission,if crisis{1}else{0},
                counts.attempted,counts.accepted,counts.rejected,began.elapsed().as_millis(),line);
            println!("PLAYTEST day={} admitted={} npc_turns={} missed={} food_stock={} low_cash={} trades={} fill={}/{} elapsed_ms={}",
                day+1,row[0],row[1],row[2],row[3],row[4],row[7],row[10],row[9],began.elapsed().as_millis());
        }
    }
    assert!(counts.accepted>0);
    if carrier_enabled{
        let (_,paid,_,_,earned,_,labor,saved,_)=carrier_metrics(&p).await;
        assert!(paid>0&&earned>0&&labor>0&&saved>0,"carrier scenario must exercise real paid delivery");
    }
    assert_eq!(counts.attempted,counts.accepted+counts.rejected);
    assert_eq!(s.npcs().await.unwrap().len(),14);
    let restart=Storage::connect(&url).await.unwrap();
    assert_eq!(restart.bootstrap_npcs().await.unwrap(),0);
    assert_eq!(fiscal_settle(&p,fiscal).await,0,"restart must not replay payouts");
    let (freight_pct,commission_pct)=fiscal.rates();
    let wrong:i64=sqlx::query_scalar(
      "SELECT count(*) FROM dao.market_trades t LEFT JOIN dao.shipments s ON s.trade_id=t.id
       LEFT JOIN playtest_fixture.fiscal_rebates r ON r.trade_id=t.id
       WHERE COALESCE(r.freight_return,0)<>CASE WHEN t.freight_minor=0 OR s.status='delivered'
           THEN t.freight_minor*$1::bigint/100 ELSE 0 END
       OR COALESCE(r.fee_return,0)<>CASE WHEN t.freight_minor=0 OR s.status='delivered'
           THEN t.commission_minor*$2::bigint/100 ELSE 0 END"
    ).bind(freight_pct).bind(commission_pct).fetch_one(&p).await.unwrap();
    assert_eq!(wrong,0,"every eligible charge must return the exact candidate amount once");
    let (count,freight,fee)=fiscal_metrics(&p).await;
    if fiscal!=Fiscal::Baseline{
        assert!(count>0&&freight>0,"pilot must exercise actual delivered freight");
        if fiscal==Fiscal::ReducedLeak{assert!(fee>0);}
    }
    assert!(sqlx::query("UPDATE playtest_fixture.fiscal_rebates SET freight_return=freight_return+1
        WHERE trade_id=(SELECT min(trade_id) FROM playtest_fixture.fiscal_rebates)")
        .execute(&p).await.is_err()||count==0,"rebates must be immutable");
    audit(&p).await;
    // Performance is an opt-in phase AFTER the economic checkpoint and
    // restart audit. Do not mix these measurements with economic outcomes.
    if std::env::var("DAO_PLAYTEST_PERF").as_deref()==Ok("1"){
        assert_eq!(fiscal,Fiscal::Baseline);
        assert_eq!(npc_policy,dao_engine::npc::Policy::Baseline);
        assert!(!carrier_enabled,"performance fixture uses baseline economy");
        let subjects=players.iter().map(|p|p.subject.clone()).collect::<Vec<_>>();
        perf::run(&restart,&p,&subjects,&path.with_extension("perf.csv")).await;
        audit(&p).await;
    }
    println!("PLAYTEST COMPLETE requested={requested} days={days} accepted={} rejected={} report={report}",counts.accepted,counts.rejected);
}
