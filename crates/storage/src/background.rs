//! One bounded sweep for the server's 30-second background interval.
//! Each task retains its original transaction and ordering of DB locks.
//! The sweep budget is soft: never cancel an in-flight transaction.
use super::{Storage,StorageError};
use dao_engine::npc::{Policy,PROFILES};
use std::time::{Duration,Instant};

const SOFT_BUDGET:Duration=Duration::from_secs(12);
const MARKET_ATTEMPTS:usize=8;
const LAND_ATTEMPTS:usize=4;
const NPC_ATTEMPTS:usize=PROFILES.len();

#[derive(Debug,Default)]
pub struct BackgroundReport{
    pub disaster_attempts:usize,
    pub market_attempts:usize,
    pub land_attempts:usize,
    pub npc_attempts:usize,
    pub events:usize,
    pub expired:usize,
    pub deliveries:usize,
    pub land_released:usize,
    pub npc_completed_us:Vec<u64>,
    pub lock_timeouts:usize,
    pub budget_exhausted:bool,
    pub elapsed_ms:u64,
    pub errors:Vec<(&'static str,StorageError)>,
}

impl Storage{
    /// Called sequentially by the web worker, not by player requests.
    /// A busy task is retried in a later round, whereas a successful empty
    /// queue stops that class. Other classes continue after an error.
    pub async fn background_tick(&self,npc_enabled:bool,disaster_enabled:bool)->BackgroundReport{
        let start=Instant::now();
        let mut r=BackgroundReport::default();
        if disaster_enabled{
            r.disaster_attempts+=1;
            match self.disaster_schedule_with_lock(true).await{
                Ok(Some(n))=>r.events+=n,
                Ok(None)=>r.lock_timeouts+=1,
                Err(e)=>r.errors.push(("disaster",e)),
            }
        }
        let(mut market_active,mut land_active,mut npc_active)=(true,true,npc_enabled);
        for round in 0..NPC_ATTEMPTS{
            if start.elapsed()>=SOFT_BUDGET{break;}
            if market_active&&round<MARKET_ATTEMPTS{
                r.market_attempts+=1;
                match self.market_maintenance_with_lock(true).await{
                    Ok(Some((e,d)))=>{
                        r.expired+=e;r.deliveries+=d;
                        if e<32&&d<32{market_active=false;}
                    }
                    Ok(None)=>r.lock_timeouts+=1,
                    Err(e)=>{r.errors.push(("market",e));market_active=false;}
                }
            }
            if start.elapsed()>=SOFT_BUDGET{break;}
            if land_active&&round<LAND_ATTEMPTS{
                r.land_attempts+=1;
                match self.land_maintenance().await{
                    Ok(true)=>r.land_released+=1,
                    Ok(false)=>land_active=false,
                    Err(e)=>{r.errors.push(("land",e));land_active=false;}
                }
            }
            if start.elapsed()>=SOFT_BUDGET{break;}
            if npc_active{
                r.npc_attempts+=1;
                match self.npc_step_policy(Policy::Baseline,true).await{
                    Ok(Some(true))=>r.npc_completed_us.push(start.elapsed().as_micros().min(u128::from(u64::MAX)) as u64),
                    Ok(Some(false))=>npc_active=false,
                    Ok(None)=>r.lock_timeouts+=1,
                    Err(e)=>{r.errors.push(("npc",e));npc_active=false;}
                }
            }
            if (!market_active||round+1>=MARKET_ATTEMPTS)&&
                (!land_active||round+1>=LAND_ATTEMPTS)&&!npc_active{break;}
        }
        r.budget_exhausted=start.elapsed()>=SOFT_BUDGET;
        r.elapsed_ms=start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        r
    }
}
