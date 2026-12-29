//! Opt-in release-mode measurements on the real disposable playtest DB.
//! Each stage completes before the next. No artificial wallets, batches,
//! orders, identities, or mutable runtime clock endpoint.
use dao_contracts::{Subject,market::{MarketAction,MarketCommand,MarketReceipt}};
use dao_storage::{Storage,StorageError};
use sqlx::PgPool;
use std::{io::{BufWriter,Write},path::Path,sync::Arc,time::{Duration,Instant}};

const LEVELS:[usize;3]=[1,8,32];
const READS:[&str;15]=["character","farm","storage","ledger","market_book","market_overview",
    "market_trades","shipments","market_refresh","world_tiles","cultivation","leaderboard",
    "sect","land","carrier"];

fn percentile(sorted:&[u64],n:usize)->u64{
    assert!(!sorted.is_empty()&&(1..=100).contains(&n));
    sorted[(sorted.len()*n).div_ceil(100)-1]
}
fn micros(d:Duration)->u64{d.as_micros().max(1).min(u128::from(u64::MAX)) as u64}
fn report(out:&mut impl Write,actors:usize,phase:&str,clients:usize,mut samples:Vec<u64>,wall:Duration){
    assert!(!samples.is_empty());
    samples.sort_unstable();
    let seconds=wall.as_secs_f64().max(0.000001);
    let count=samples.len();
    let mean=samples.iter().map(|&s|s as f64).sum::<f64>()/count as f64;
    let rate=count as f64/seconds;
    let row=format!("{actors},{phase},{clients},{count},0,{:.3},{rate:.2},{mean:.2},{},{},{},{},{}",
        seconds*1000.0,percentile(&samples,50),percentile(&samples,95),percentile(&samples,99),samples[0],samples[count-1]);
    writeln!(out,"{row}").unwrap();out.flush().unwrap();
    println!("PERF_STORAGE {row}");
}

async fn read(store:&Storage,a:&Subject,phase:&str)->Result<(),StorageError>{
    match phase{
        "character"=>{assert!(store.character(a).await?.is_some());}
        "farm"=>{drop(store.farm(a).await?);}
        "storage"=>{drop(store.inventory(a,0).await?);}
        "ledger"=>{drop(store.inventory_ledger(a,0).await?);}
        "market_book"=>{drop(store.market(a,"rice").await?);}
        "market_overview"=>{assert_eq!(store.market_overview(a).await?.items.len(),12);}
        "market_trades"=>{drop(store.market_trades(a).await?);}
        "shipments"=>{drop(store.shipments(a).await?);}
        "market_refresh"=>{assert_eq!(store.market_refresh(a,"rice").await?.overview.items.len(),12);}
        #[cfg(feature="perf-reference")]
        "market_overview_reference"=>{assert_eq!(store.market_overview_reference(a).await?.items.len(),12);}
        #[cfg(feature="perf-reference")]
        "market_refresh_reference"=>{
            let (book,overview,stock,trades,shipments)=tokio::try_join!(
                store.market(a,"rice"),store.market_overview_reference(a),store.inventory(a,0),
                store.market_trades(a),store.shipments(a))?;
            assert_eq!(overview.items.len(),12);
            drop((book,overview,stock,trades,shipments));
        }
        "world_tiles"=>{assert_eq!(store.tiles(0,25,20,20).await?.len(),400);}
        "cultivation"=>{drop(store.cultivation(a).await?);}
        "leaderboard"=>{drop(store.leaderboard(None).await?);}
        "sect"=>{drop(store.sect(a).await?);}
        "land"=>{drop(store.land(a).await?);}
        "carrier"=>{drop(store.carrier(a).await?);}
        _=>unreachable!(),
    }
    Ok(())
}

async fn read_phase(s:&Storage,subjects:Arc<Vec<Subject>>,phase:&'static str,clients:usize,n:usize)
    ->(Vec<u64>,Duration){
    // Closed-loop workers: the latency includes waiting for the real
    // eight-connection pool, SQL execution and row decoding. No network.
    let start=Instant::now();
    let mut tasks=Vec::new();
    for worker in 0..clients{
        let s=s.clone();let subjects=subjects.clone();
        tasks.push(tokio::spawn(async move{
            let mut timings=Vec::new();
            for i in (worker..n).step_by(clients){
                let a=&subjects[i*subjects.len()/n];
                let t=Instant::now();
                read(&s,a,phase).await.unwrap_or_else(|e|panic!("read {phase} worker {worker}: {e:?}"));
                timings.push(micros(t.elapsed()));
            }
            timings
        }));
    }
    let mut all=Vec::new();
    for task in tasks{all.extend(task.await.unwrap());}
    assert_eq!(all.len(),n);
    (all,start.elapsed())
}

#[derive(Clone)]
struct Replay{subject:Subject,command:MarketCommand,receipt:MarketReceipt}
struct Writes{create:Vec<u64>,cancel:Vec<u64>,roundtrip:Vec<u64>,replays:Vec<Replay>}

async fn writes(s:&Storage,subjects:Arc<Vec<Subject>>,clients:usize,cycles:usize)->(Writes,Duration){
    // Each actor belongs to exactly one worker per phase. It has at most
    // one additional open order, so the benchmark cannot create an
    // artificial 32-order-limit storm. Real low-price bids and cancellations
    // exercise the market lock, escrow, journal and matcher lookup.
    let start=Instant::now();
    let mut tasks=Vec::new();
    for worker in 0..clients{
        let s=s.clone();let subjects=subjects.clone();
        tasks.push(tokio::spawn(async move{
            let mut out=Writes{create:vec![],cancel:vec![],roundtrip:vec![],replays:vec![]};
            for cycle in 0..cycles{
                for i in (worker..subjects.len()).step_by(clients){
                    let a=&subjects[i];
                    let command=MarketCommand{request_id:format!("perf-buy-{clients:02}-{i:05}-{cycle:05}"),
                        action:MarketAction::Buy{item_code:"rice".into(),quantity:1,limit_minor:1}};
                    let pair_start=Instant::now();
                    let t=Instant::now();
                    let receipt=s.market_command(a,&command).await.expect("fresh benchmark bid");
                    out.create.push(micros(t.elapsed()));
                    assert_eq!((receipt.trades,receipt.filled_units),(0,0),"benchmark bid unexpectedly matched");
                    let cancel=MarketCommand{request_id:format!("perf-cancel-{clients:02}-{i:05}-{cycle:05}"),
                        action:MarketAction::Cancel{order_id:receipt.order_id}};
                    let t=Instant::now();
                    let cancelled=s.market_command(a,&cancel).await.expect("fresh benchmark cancellation");
                    out.cancel.push(micros(t.elapsed()));
                    out.roundtrip.push(micros(pair_start.elapsed()));
                    assert_eq!(cancelled.order_id,receipt.order_id);
                    if cycle==0{out.replays.push(Replay{subject:a.clone(),command,receipt});}
                }
            }
            out
        }));
    }
    let mut out=Writes{create:vec![],cancel:vec![],roundtrip:vec![],replays:vec![]};
    for task in tasks{
        let r=task.await.unwrap();
        out.create.extend(r.create);out.cancel.extend(r.cancel);
        out.roundtrip.extend(r.roundtrip);out.replays.extend(r.replays);
    }
    let n=subjects.len()*cycles;
    assert_eq!((out.create.len(),out.cancel.len(),out.roundtrip.len()),(n,n,n));
    assert_eq!(out.replays.len(),subjects.len());
    (out,start.elapsed())
}

async fn replay(s:&Storage,entries:Arc<Vec<Replay>>,clients:usize,n:usize)->(Vec<u64>,Duration){
    let start=Instant::now();
    let mut tasks=Vec::new();
    for worker in 0..clients{
        let s=s.clone();let entries=entries.clone();
        tasks.push(tokio::spawn(async move{
            let mut timings=Vec::new();
            for i in (worker..n).step_by(clients){
                let r=&entries[i%entries.len()];
                let t=Instant::now();
                let actual=s.market_command(&r.subject,&r.command).await.expect("benchmark replay");
                timings.push(micros(t.elapsed()));
                assert_eq!(actual,r.receipt,"replay must return exact earlier receipt");
            }
            timings
        }));
    }
    let mut all=Vec::new();for task in tasks{all.extend(task.await.unwrap());}
    assert_eq!(all.len(),n);
    (all,start.elapsed())
}

async fn cash_snapshot(p:&PgPool)->(Vec<(i64,i64)>,Vec<(i64,i64)>,i64,i64,i64){
    let wallets=sqlx::query_as("SELECT character_id,balance_minor FROM dao.wallets ORDER BY character_id").fetch_all(p).await.unwrap();
    let open=sqlx::query_as("SELECT id,reserved_minor FROM dao.market_orders WHERE status='open' ORDER BY id").fetch_all(p).await.unwrap();
    let treasury=sqlx::query_scalar("SELECT market_treasury_minor FROM dao.world WHERE id=1").fetch_one(p).await.unwrap();
    let trades=sqlx::query_scalar("SELECT count(*) FROM dao.market_trades").fetch_one(p).await.unwrap();
    let moves=sqlx::query_scalar("SELECT count(*) FROM dao.inventory_movements").fetch_one(p).await.unwrap();
    (wallets,open,treasury,trades,moves)
}


// Mixed traffic is intentionally opt-in via the existing disposable performance
// fixture, and only on its large population. It does not change the game clock,
// production settings, market rules or the connection pool.
const MIX_PHASES:[&str;6]=["market_refresh","farm","storage","character","world_tiles","leaderboard"];
const MIX_PLAN:[usize;10]=[0,0,1,0,2,3,0,1,4,5];

#[derive(Default)]
struct Mixed{
    reads:[Vec<u64>;6],
    create:Vec<u64>,
    cancel:Vec<u64>,
    pair:Vec<u64>,
    create_stages:[Vec<u64>;4],
    cancel_stages:[Vec<u64>;4],
}

// Experimental process-local serialization only; the database-wide lock
// remains inside the exact same profiled transaction. The gate is shared by
// every writer in a scenario, held until COMMIT, and never held by readers.
async fn mixed_command(s:&Storage,a:&Subject,cmd:&MarketCommand,gate:Option<&tokio::sync::Mutex<()>>)
    ->Result<(MarketReceipt,Option<[u64;4]>),StorageError>{
    let t=Instant::now();
    let _guard=match gate{Some(g)=>Some(g.lock().await),None=>None};
    let local=if gate.is_some(){micros(t.elapsed())}else{0};
    #[cfg(feature="perf-reference")]
    {
        let (receipt,[checkout,advisory,work])=s.market_command_profiled(a,cmd).await?;
        Ok((receipt,Some([local,checkout,advisory,work])))
    }
    #[cfg(not(feature="perf-reference"))]
    {
        let _=local;
        Ok((s.market_command(a,cmd).await?,None))
    }
}

fn record_stages(dest:&mut [Vec<u64>;4],stages:Option<[u64;4]>){
    if let Some(stages)=stages{
        for (samples,us) in dest.iter_mut().zip(stages){samples.push(us);}
    }
}

async fn mixed(s:&Storage,p:&PgPool,subjects:Arc<Vec<Subject>>,eligible:Arc<Vec<Subject>>,out:&mut impl Write,at:i64){
    if subjects.len()<900{return;}
    let before=cash_snapshot(p).await;
    let mut total_pairs=0usize;
    for clients in [32usize,64,128]{
        // Two repeats of each variant. Keep the rejected single gate
        // reproducible only when explicitly requested; default to testing
        // pool partitioning with the same total eight active connections.
        // Cancelled-order history grows; log its cardinality.
        let modes:&[&str]=if cfg!(feature="perf-reference"){
            if std::env::var("DAO_PERF_GATE_AB").as_deref()==Ok("1"){
                if clients==64{&["gated","reference","reference","gated"]}
                else{&["reference","gated","gated","reference"]}
            }else if clients==64{
                &["split71","split62","reference","reference","split62","split71"]
            }else{
                &["reference","split62","split71","split71","split62","reference"]
            }
        }else{&["reference"]};
        for (trial,&mode) in modes.iter().enumerate(){
        let gate=if mode=="gated"{Some(Arc::new(tokio::sync::Mutex::new(())))}else{None};
        #[cfg(feature="perf-reference")]
        let (reader,writer,read_capacity,write_capacity)=match mode{
            "split62"=>(s.perf_fixture_pool(6).await.unwrap(),s.perf_fixture_pool(2).await.unwrap(),6,2),
            "split71"=>(s.perf_fixture_pool(7).await.unwrap(),s.perf_fixture_pool(1).await.unwrap(),7,1),
            "reference"|"gated"=>{
                let shared=s.perf_fixture_pool(8).await.unwrap();
                (shared.clone(),shared,8,8)
            }
            _=>unreachable!(),
        };
        #[cfg(not(feature="perf-reference"))]
        let (reader,writer,read_capacity,write_capacity)=(s.clone(),s.clone(),8,8);
        // Same per-window prewarming, outside the measured interval.
        for phase in MIX_PHASES{
            for a in subjects.iter().take(8){read(&reader,a,phase).await.unwrap();}
        }
        drop(writer.market(&eligible[0],"rice").await.unwrap());
        let historical_orders:i64=sqlx::query_scalar("SELECT count(*) FROM dao.market_orders")
            .fetch_one(p).await.unwrap();
        let label=format!("ab_mix_{mode}_trial{trial}");
        let writers=(clients/4).min(eligible.len());
        let readers=clients-writers;
        assert!(writers>0&&readers>0);
        // All workers share one wall-clock window. They finish their in-flight
        // operation (or complete cancellation of their own bid) before exit.
        let start=Instant::now()+Duration::from_millis(200);
        let deadline=start+Duration::from_secs(10);
        let mut tasks=Vec::new();
        for worker in 0..clients{
            let s=if worker<writers{writer.clone()}else{reader.clone()};
            let subjects=subjects.clone();
            let eligible=eligible.clone();
            let gate=gate.clone();
            tasks.push(tokio::spawn(async move{
                let mut m=Mixed::default();
                tokio::time::sleep_until(tokio::time::Instant::from_std(start)).await;
                let mut cycle=0usize;
                loop{
                    if worker<writers{
                        // Each writer owns a distinct character and has at most
                        // one extra live bid. Price one must never match.
                        let a=&eligible[worker];
                        let command=MarketCommand{
                            request_id:format!("mixed-buy-{mode}-{clients}-{trial}-{worker}-{cycle}"),
                            action:MarketAction::Buy{item_code:"rice".into(),quantity:1,limit_minor:1},
                        };
                        let pair_start=Instant::now();
                        let (receipt,stages)=mixed_command(&s,a,&command,gate.as_deref()).await.expect("mixed bid");
                        m.create.push(micros(pair_start.elapsed()));
                        record_stages(&mut m.create_stages,stages);
                        assert_eq!((receipt.trades,receipt.filled_units),(0,0),"mixed bid unexpectedly matched");
                        let command=MarketCommand{
                            request_id:format!("mixed-cancel-{mode}-{clients}-{trial}-{worker}-{cycle}"),
                            action:MarketAction::Cancel{order_id:receipt.order_id},
                        };
                        let t=Instant::now();
                        let (cancelled,stages)=mixed_command(&s,a,&command,gate.as_deref()).await.expect("mixed cancellation");
                        m.cancel.push(micros(t.elapsed()));
                        record_stages(&mut m.cancel_stages,stages);
                        m.pair.push(micros(pair_start.elapsed()));
                        assert_eq!(cancelled.order_id,receipt.order_id);
                    }else{
                        // Independent actors for reads; rotate the operation
                        // mix and actor so no single hot identity dominates.
                        let phase=MIX_PLAN[(worker+cycle)%MIX_PLAN.len()];
                        let a=&subjects[(worker+cycle*clients)%subjects.len()];
                        let t=Instant::now();
                        read(&s,a,MIX_PHASES[phase]).await.expect("mixed read");
                        m.reads[phase].push(micros(t.elapsed()));
                    }
                    cycle+=1;
                    if Instant::now()>=deadline{break;}
                }
                m
            }));
        }
        let mut m=Mixed::default();
        for task in tasks{
            let r=task.await.unwrap();
            for (dest,src) in m.reads.iter_mut().zip(r.reads){dest.extend(src);}
            m.create.extend(r.create);
            m.cancel.extend(r.cancel);
            m.pair.extend(r.pair);
            for (dest,src) in m.create_stages.iter_mut().zip(r.create_stages){dest.extend(src);}
            for (dest,src) in m.cancel_stages.iter_mut().zip(r.cancel_stages){dest.extend(src);}
        }
        let wall=start.elapsed();
        // Close candidate pools before the next window; the original fixture
        // and audit pools are idle during measured foreground traffic.
        #[cfg(feature="perf-reference")]
        {
            reader.perf_fixture_close().await;
            if mode=="split62"||mode=="split71"{writer.perf_fixture_close().await;}
        }
        let reads=m.reads.iter().map(Vec::len).sum::<usize>();
        let pairs=m.pair.len();
        assert_eq!((m.create.len(),m.cancel.len()),(pairs,pairs));
        assert!(pairs>=writers&&reads>=readers);
        for (phase,samples) in MIX_PHASES.iter().zip(m.reads){
            report(out,subjects.len(),&format!("{label}_{phase}"),clients,samples,wall);
        }
        report(out,subjects.len(),&format!("{label}_market_create"),clients,m.create,wall);
        report(out,subjects.len(),&format!("{label}_market_cancel"),clients,m.cancel,wall);
        report(out,subjects.len(),&format!("{label}_market_create_cancel_pair"),clients,m.pair,wall);
        // Profile rows are components of the same commands, not additional
        // operations. Their rates therefore must not be added to throughput.
        for (operation,stages) in [("create",m.create_stages),("cancel",m.cancel_stages)]{
            for (stage,samples) in ["local_gate","checkout_begin","advisory_lock","work_commit"].iter().zip(stages){
                if cfg!(feature="perf-reference"){assert_eq!(samples.len(),pairs);}
                if !samples.is_empty(){
                    report(out,subjects.len(),&format!("{label}_profile_market_{operation}_{stage}"),clients,samples,wall);
                }
            }
        }
        total_pairs+=pairs;
        assert_eq!(cash_snapshot(p).await,before,"mixed traffic changed cash, open orders, trades or inventory movements");
        assert_eq!(sqlx::query_scalar::<_,i64>("SELECT dao.game_second()").fetch_one(p).await.unwrap(),at);
        println!("PERF_MIX mode={mode} trial={trial} clients={clients} readers={readers} writers={writers} read_capacity={read_capacity} write_capacity={write_capacity} reads={reads} pairs={pairs} historical_orders={historical_orders} wall_ms={:.3} errors=0",wall.as_secs_f64()*1000.0);
        }
    }
    let (orders,commands):(i64,i64)=sqlx::query_as(
        "SELECT (SELECT count(*) FROM dao.market_orders o JOIN dao.market_commands c ON c.order_id=o.id
           WHERE c.request_id LIKE 'mixed-buy-%' AND o.status='cancelled'),
         (SELECT count(*) FROM dao.market_commands WHERE request_id LIKE 'mixed-%')"
    ).fetch_one(p).await.unwrap();
    assert_eq!(orders,total_pairs as i64);
    assert_eq!(commands,(2*total_pairs) as i64);
    println!("PERF_MIX_COMPLETE actors={} pairs={total_pairs} errors=0",subjects.len());
}


#[cfg(feature="perf-reference")]
async fn pending_background(p:&PgPool,at:i64)->(i64,i64,i64){
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM dao.npc_agents WHERE next_due<=$1),
                (SELECT count(*) FROM dao.market_orders WHERE status='open' AND expires_at<=$1),
                (SELECT count(*) FROM dao.shipments WHERE status='pending' AND arrival_at<=$1)"
    ).bind(at).fetch_one(p).await.unwrap()
}

// Deliberately separate from the frozen A/B: NPC turns and settlements
// mutate real state. Measure progress during contention, then drain and
// require correctness. This is not a controlled comparison of gate modes.
#[cfg(feature="perf-reference")]
fn background_request_id(action:&str,worker:usize,cycle:usize)->String{
    let id=format!("bg-{action}-{worker:03}-{cycle:012}");
    assert!(dao_engine::farm::valid_request_id(&id));
    id
}

#[cfg(feature="perf-reference")]
async fn background_progress(s:&Storage,p:&PgPool,subjects:Arc<Vec<Subject>>,eligible:Arc<Vec<Subject>>,out:&mut impl Write,at:i64){
    if subjects.len()<900{return;}
    let due_at:i64=sqlx::query_scalar("SELECT max(next_due) FROM dao.npc_agents")
        .fetch_one(p).await.unwrap();
    let next=due_at.max(at);
    assert_eq!(sqlx::query("UPDATE playtest_fixture.clock SET second=$1 WHERE id=1 AND second=$2")
        .bind(next).bind(at).execute(p).await.unwrap().rows_affected(),1);
    let initial=pending_background(p,next).await;
    assert_eq!(initial.0,14,"all NPCs must be due");
    let mut funded=Vec::new();
    for a in eligible.iter(){
        let v=s.market(a,"rice").await.unwrap();
        if v.available_minor>=64&&v.own_open.len()<32{funded.push(a.clone());}
        if funded.len()==32{break;}
    }
    assert_eq!(funded.len(),32);
    let funded=Arc::new(funded);
    // Keep foreground commands, shared eight-connection pool and
    // supervisor sequence fixed; change only background lock acquisition.
    // The old try-lock scenario remains reproducible on a fresh fixture.
    let wait=std::env::var("DAO_PERF_BACKGROUND_TRY").as_deref()!=Ok("1");
    let scheduled=wait&&std::env::var("DAO_PERF_BACKGROUND_SUPERVISOR").as_deref()!=Ok("1");
    let mode=if scheduled{"scheduled"}else if wait{"bounded_wait"}else{"reference"};
    if wait{
        // Intentionally hold the actual market lock before starting traffic.
        // Each candidate API must return normally after timeout, roll back,
        // leave all pending work unchanged and allow the same pool to be reused.
        let before=cash_snapshot(p).await;
        let mut held=p.begin().await.unwrap();
        sqlx::query("SELECT pg_advisory_xact_lock(3419325)").execute(&mut *held).await.unwrap();
        assert!(!s.npc_step_perf_wait().await.unwrap());
        assert_eq!(s.market_maintenance_perf_wait().await.unwrap(),(0,0));
        assert_eq!(s.disaster_schedule_perf_wait().await.unwrap(),0);
        held.rollback().await.unwrap();
        assert_eq!(pending_background(p,next).await,initial);
        assert_eq!(cash_snapshot(p).await,before);
        println!("PERF_BACKGROUND_TIMEOUT_ROLLBACK all_three_workers=ok pending_unchanged=ok cash_unchanged=ok");
    }
    let start=Instant::now()+Duration::from_millis(200);
    let deadline=start+Duration::from_secs(20);
    let mut tasks=Vec::new();
    for worker in 0..128usize{
        let s=s.clone();let subjects=subjects.clone();let funded=funded.clone();
        tasks.push(tokio::spawn(async move{
            let(mut reads,mut buys,mut cancels,mut closed,mut rejected)=(0usize,0usize,0usize,0usize,0usize);
            let mut timings=[Vec::new(),Vec::new()];
            tokio::time::sleep_until(tokio::time::Instant::from_std(start)).await;
            let mut cycle=0usize;
            while Instant::now()<deadline{
                if worker<32{
                    let a=&funded[worker];
                    let cmd=MarketCommand{request_id:background_request_id("buy",worker,cycle),
                        action:MarketAction::Buy{item_code:"rice".into(),quantity:1,limit_minor:1}};
                    let t=Instant::now();
                    match s.market_command(a,&cmd).await{
                        Ok(r)=>{
                            buys+=1;
                            if r.filled_units==1{closed+=1;}
                            else{
                                assert_eq!(r.filled_units,0);
                                let cmd=MarketCommand{request_id:background_request_id("cancel",worker,cycle),
                                    action:MarketAction::Cancel{order_id:r.order_id}};
                                match s.market_command(a,&cmd).await{
                                    Ok(_)=>cancels+=1,
                                    Err(StorageError::OrderClosed)=>closed+=1,
                                    Err(e)=>panic!("background cancel: {e:?}"),
                                }
                            }
                            timings[1].push(micros(t.elapsed()));
                        }
                        Err(StorageError::InsufficientMoney|StorageError::OrderLimit)=>rejected+=1,
                        Err(e)=>panic!("background buy: {e:?}"),
                    }
                }else{
                    let a=&subjects[(worker+cycle*128)%subjects.len()];
                    let t=Instant::now();
                    read(&s,a,MIX_PHASES[MIX_PLAN[(worker+cycle)%MIX_PLAN.len()]]).await.unwrap();
                    timings[0].push(micros(t.elapsed()));reads+=1;
                }
                cycle+=1;
            }
            (reads,buys,cancels,closed,rejected,timings)
        }));
    }
    let bg={
        let s=s.clone();
        tokio::spawn(async move{
            let(mut attempts,mut turns,mut expired,mut deliveries,mut events)=(0usize,0usize,0usize,0usize,0usize);
            let mut turns_in_window=0usize;
            let mut first_turn=None;let mut last_turn=None;
            let mut bg_timings=[Vec::new(),Vec::new(),Vec::new()];
            tokio::time::sleep_until(tokio::time::Instant::from_std(start)).await;
            if scheduled{
                // Exactly one server sweep: the next real tick is at 30 s,
                // outside this 20 s foreground workload.
                let offset=micros(start.elapsed());
                let t=Instant::now();
                let r=s.background_tick(true,true).await;
                let elapsed=micros(t.elapsed());
                assert!(r.errors.is_empty(),"{:?}",r.errors);
                assert!(r.npc_attempts<=14&&r.market_attempts<=8&&r.land_attempts<=4&&r.disaster_attempts<=1);
                let turns=r.npc_completed_us.len();
                let in_window=r.npc_completed_us.iter().filter(|&&us|offset+us<=20_000_000).count();
                assert!(turns>0,"server scheduler made no NPC progress");
                println!("PERF_SCHEDULER elapsed_ms={} npc={turns} npc_attempts={} npc_in_window={in_window} market_attempts={} land_attempts={} disaster_attempts={} expired={} deliveries={} lock_timeouts={} budget_exhausted={}",
                    r.elapsed_ms,r.npc_attempts,r.market_attempts,r.land_attempts,r.disaster_attempts,r.expired,r.deliveries,r.lock_timeouts,r.budget_exhausted);
                let first=r.npc_completed_us.first().map(|&v|offset+v);
                let last=r.npc_completed_us.last().map(|&v|offset+v);
                return (1,turns,in_window,r.expired,r.deliveries,r.events,first,last,[vec![elapsed],Vec::new(),Vec::new()]);
            }
            while Instant::now()<deadline{
                attempts+=1;
                let t=Instant::now();
                let done=if wait{s.npc_step_perf_wait().await}else{s.npc_step().await}.unwrap();
                bg_timings[0].push(micros(t.elapsed()));
                if done{
                    turns+=1;
                    if Instant::now()<=deadline{turns_in_window+=1;}
                    let elapsed=micros(start.elapsed());
                    first_turn.get_or_insert(elapsed);last_turn=Some(elapsed);
                }
                let t=Instant::now();
                let(e,d)=if wait{s.market_maintenance_perf_wait().await}else{s.market_maintenance().await}.unwrap();
                bg_timings[1].push(micros(t.elapsed()));
                expired+=e;deliveries+=d;
                let t=Instant::now();
                events+=if wait{s.disaster_schedule_perf_wait().await}else{s.disaster_schedule().await}.unwrap();
                bg_timings[2].push(micros(t.elapsed()));
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            (attempts,turns,turns_in_window,expired,deliveries,events,first_turn,last_turn,bg_timings)
        })
    };
    let(mut reads,mut buys,mut cancels,mut closed,mut rejected)=(0usize,0usize,0usize,0usize,0usize);
    let mut timings=[Vec::new(),Vec::new()];
    for task in tasks{
        let(r,b,c,f,e,t)=task.await.unwrap();
        reads+=r;buys+=b;cancels+=c;closed+=f;rejected+=e;
        for (dest,src) in timings.iter_mut().zip(t){dest.extend(src);}
    }
    let(attempts,turns,turns_in_window,expired,deliveries,events,first,last,bg_timings)=bg.await.unwrap();
    let wall=start.elapsed();
    assert!(reads>0&&buys>0&&attempts>0);
    assert_eq!(buys,cancels+closed);
    let [read_samples,write_samples]=timings;
    report(out,subjects.len(),&format!("background_{mode}_read"),128,read_samples,wall);
    report(out,subjects.len(),&format!("background_{mode}_bid_cycle"),128,write_samples,wall);
    if scheduled{
        let [samples,_,_]=bg_timings;
        assert_eq!(samples.len(),1);
        report(out,subjects.len(),"background_scheduled_tick",128,samples,wall);
    }else{
        for (phase,samples) in ["npc_step","maintenance","disaster"].iter().zip(bg_timings){
            assert_eq!(samples.len(),attempts);
            report(out,subjects.len(),&format!("background_{mode}_{phase}"),128,samples,wall);
        }
    }
    let during=pending_background(p,next).await;
    assert_eq!(initial.0-during.0,turns as i64);
    println!("PERF_BACKGROUND mode={mode} clients=128 reads={reads} buys={buys} cancels={cancels} filled_or_closed={closed} business_rejected={rejected} attempts={attempts} npc_due_before={} npc_turns={turns} npc_turns_in_window={turns_in_window} npc_due_after={} expired={expired} deliveries={deliveries} scheduled_events={events} expired_before={} expired_after={} shipments_before={} shipments_after={} first_npc_us={} last_npc_us={} wall_ms={:.3}",
        initial.0,during.0,initial.1,during.1,initial.2,during.2,first.unwrap_or(0),last.unwrap_or(0),wall.as_secs_f64()*1000.0);
    // Business changes are permitted here. Verify the disposition of every
    // foreground bid and the full ledger using the caller's existing audit.
    let(orders,filled,cancelled):(i64,i64,i64)=sqlx::query_as(
        "SELECT count(*),count(*) FILTER(WHERE o.status='filled'),count(*) FILTER(WHERE o.status='cancelled')
         FROM dao.market_orders o JOIN dao.market_commands c ON c.order_id=o.id
         WHERE c.request_id LIKE 'bg-buy-%'"
    ).fetch_one(p).await.unwrap();
    assert_eq!((orders,filled,cancelled),(buys as i64,closed as i64,cancels as i64));
    let mut drained=0usize;
    for _ in 0..14{if !s.npc_step().await.unwrap(){break;}drained+=1;}
    super::settle(s).await;
    s.disaster_schedule().await.unwrap();
    assert_eq!(pending_background(p,next).await,(0,0,0),"background work failed to drain");
    assert_eq!(drained as i64,during.0);
    if scheduled{
        // A second sweep on an already drained, frozen fixture must not
        // replay NPC turns, deliveries, expirations or money movements.
        let before=cash_snapshot(p).await;
        let r=s.background_tick(true,true).await;
        assert!(r.errors.is_empty()&&r.npc_completed_us.is_empty());
        assert_eq!((r.expired,r.deliveries,r.lock_timeouts),(0,0,0));
        assert_eq!(cash_snapshot(p).await,before);
        assert_eq!(pending_background(p,next).await,(0,0,0));
        println!("PERF_SCHEDULER_REPLAY no_duplicate_work=ok");
    }
    println!("PERF_BACKGROUND_COMPLETE mode={mode} npc_drained_after_load={drained} remaining=0 unexpected_errors=0");
}

pub(super) async fn run(s:&Storage,p:&PgPool,subjects:&[Subject],path:&Path){
    assert!(!subjects.is_empty());
    let fixture:bool=sqlx::query_scalar("SELECT current_database()='dao_playtest_test' AND to_regnamespace('playtest_fixture') IS NOT NULL")
        .fetch_one(p).await.unwrap();
    assert!(fixture,"performance phase requires disposable playtest world");
    // Make planner statistics representative of this populated fixture,
    // not the initial empty migration. No production query changes.
    sqlx::query("ANALYZE").execute(p).await.unwrap();
    let (orders,open,trades,batches,plantings): (i64,i64,i64,i64,i64)=sqlx::query_as(
        "SELECT (SELECT count(*) FROM dao.market_orders),
          (SELECT count(*) FROM dao.market_orders WHERE status='open'),
          (SELECT count(*) FROM dao.market_trades),
          (SELECT count(*) FROM dao.inventory_batches),
          (SELECT count(*) FROM dao.plantings)"
    ).fetch_one(p).await.unwrap();
    let at:i64=sqlx::query_scalar("SELECT dao.game_second()").fetch_one(p).await.unwrap();
    println!("PERF_DATASET humans={} orders={orders} open={open} trades={trades} batches={batches} plantings={plantings} game_second={at} pool=8",subjects.len());
    let mut out=BufWriter::new(std::fs::File::create(path).unwrap());
    writeln!(out,"actors,phase,clients,samples,errors,wall_ms,ops_per_second,mean_us,p50_us,p95_us,p99_us,min_us,max_us").unwrap();
    let actors=subjects.len();
    let subjects=Arc::new(subjects.to_vec());
    let n=actors.max(256);
    // Warm up each query shape before measuring. Distinct actors, real
    // historical lots/orders, no cache of responses in the application.
    for phase in READS{for a in subjects.iter().take(8){read(s,a,phase).await.unwrap();}}
    for phase in READS{for clients in LEVELS{
        let (samples,wall)=read_phase(s,subjects.clone(),phase,clients,n).await;
        report(&mut out,actors,phase,clients,samples,wall);
    }}
    // Frozen clock, no concurrent writers: assert full value equality.
    #[cfg(feature="perf-reference")]
    {
        for a in subjects.iter(){
            let v=s.market_refresh(a,"rice").await.unwrap();
            assert_eq!(v.book,s.market(a,"rice").await.unwrap());
            assert_eq!(v.overview,s.market_overview_reference(a).await.unwrap());
            assert_eq!(v.warehouse,s.inventory(a,0).await.unwrap());
            assert_eq!(v.trades,s.market_trades(a).await.unwrap());
            assert_eq!(v.delivery,s.shipments(a).await.unwrap());
        }
        println!("PERF_EQUIVALENCE actors={actors} full_refresh=exact");
        // Same runner, dataset and pool. Alternate ordering per concurrency.
        for clients in LEVELS{
            for phase in ["market_overview_reference","market_overview","market_refresh_reference","market_refresh"]{
                for a in subjects.iter().take(8){read(s,a,phase).await.unwrap();}
            }
            let phases=if clients==8{
                ["market_overview","market_overview_reference","market_refresh","market_refresh_reference"]
            }else{
                ["market_overview_reference","market_overview","market_refresh_reference","market_refresh"]
            };
            for phase in phases{
                let (samples,wall)=read_phase(s,subjects.clone(),phase,clients,n).await;
                let label=format!("ab_{phase}");
                report(&mut out,actors,&label,clients,samples,wall);
            }
        }
    }
    let mut eligible=Vec::new();
    for a in subjects.iter(){
        let v=s.market(a,"rice").await.unwrap();
        if v.available_minor>=1&&v.own_open.len()<32{eligible.push(a.clone());}
    }
    assert!(!eligible.is_empty(),"no eligible benchmark writers");
    println!("PERF_WRITERS eligible={} excluded={}",eligible.len(),actors-eligible.len());
    let eligible=Arc::new(eligible);
    let before=cash_snapshot(p).await;
    let mut levels=LEVELS.map(|n|n.min(eligible.len())).to_vec();
    levels.dedup();
    let mut entries=Vec::new();
    let mut pairs=0usize;
    for clients in levels{
        let cycles=128usize.div_ceil(eligible.len()).max(1);
        let (r,wall)=writes(s,eligible.clone(),clients,cycles).await;
        pairs+=r.roundtrip.len();
        // Create/cancel share the same phase wall. Their individual rates
        // are counts/whole-phase duration, not isolated single-call rates.
        report(&mut out,eligible.len(),"market_create",clients,r.create,wall);
        report(&mut out,eligible.len(),"market_cancel",clients,r.cancel,wall);
        report(&mut out,eligible.len(),"market_create_cancel_pair",clients,r.roundtrip,wall);
        entries.extend(r.replays);
        assert_eq!(cash_snapshot(p).await,before,"create/cancel must conserve exact participant cash and open orders");
    }
    let entries=Arc::new(entries);
    for clients in LEVELS{
        let (samples,wall)=replay(s,entries.clone(),clients,n).await;
        report(&mut out,eligible.len(),"market_exact_replay",clients,samples,wall);
    }
    assert_eq!(cash_snapshot(p).await,before,"replay must not change cash, orders, trades or lots");
    let (orders,commands):(i64,i64)=sqlx::query_as(
       "SELECT (SELECT count(*) FROM dao.market_orders o JOIN dao.market_commands c ON c.order_id=o.id
         WHERE c.request_id LIKE 'perf-buy-%' AND o.status='cancelled'),
        (SELECT count(*) FROM dao.market_commands WHERE request_id LIKE 'perf-%')")
       .fetch_one(p).await.unwrap();
    assert_eq!(orders,pairs as i64);assert_eq!(commands,(2*pairs) as i64);
    assert_eq!(sqlx::query_scalar::<_,i64>("SELECT dao.game_second()").fetch_one(p).await.unwrap(),at);
    println!("PERF_COMPLETE storage actors={actors} writers={} read_samples_per_phase={n} pairs={pairs} replay_samples={} errors=0",
        eligible.len(),n*LEVELS.len());
    mixed(s,p,subjects.clone(),eligible.clone(),&mut out,at).await;
    #[cfg(feature="perf-reference")]
    background_progress(s,p,subjects,eligible,&mut out,at).await;
}

#[cfg(test)]
mod tests{
    use super::*;
    #[cfg(feature="perf-reference")]
    #[test]
    fn background_ids_are_valid_and_unique(){
        let mut ids=std::collections::HashSet::new();
        for action in ["buy","cancel"]{
            for worker in [0,31,127]{
                for cycle in [0,1,100,usize::MAX]{
                    assert!(ids.insert(background_request_id(action,worker,cycle)));
                }
            }
        }
    }

    #[test]fn nearest_rank(){
        let values=(1..=100).collect::<Vec<_>>();
        assert_eq!((percentile(&values,50),percentile(&values,95),percentile(&values,99)),(50,95,99));
        assert_eq!(percentile(&[1,2,3],95),3);
        assert_eq!(percentile(&[7],99),7);
    }
}
