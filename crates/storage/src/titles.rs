//! Titles and ranking derive exclusively from committed receipt triggers.
use super::{farm::{actor,now},Storage,StorageError};
use dao_contracts::{titles::{EarnedTitle,EquipTitle,EquipReceipt,TitleSlot,TitleView,RankEntry},Subject};
use dao_engine::{farm::valid_request_id,titles as rules};
use sqlx::{Postgres,Transaction};
type Tx<'a>=Transaction<'a,Postgres>;

fn valid_code(code:&str)->bool{matches!(code,"farmer"|"seedkeeper"|"artisan"|"survivor"|"cultivator")}
fn title_info(code:&str,tier:i32)->(&'static str,String){
    match code{
        "farmer"=>("Дитя плодородной земли",format!("+{}% урожая при новом посеве, округление вниз",tier*10)),
        "seedkeeper"=>("Хранитель семян",format!("+{} суток хранения новых семян",tier*30)),
        "artisan"=>("Искусные руки",format!("−{}% труда основной профессии, округление вверх, не менее одного за цикл",rules::artisan_discount(tier))),
        "survivor"=>("Переживший бурю",format!("Новая формация гасит {}% вредного воздействия",rules::ward_strength(tier)/100)),
        "cultivator"=>("Идущий по Пути",format!("+{} опыта при тренировке с пилюлей, до порога прорыва",tier)),
        _=>("Неизвестный титул",String::new()),
    }
}
/// Return zero for unearned, unequipped or NPC title. Caller holds the
/// character lock when sampling a bonus for an action.
pub(super) async fn active_tier(tx:&mut Tx<'_>,id:i64,code:&str)->Result<i32,StorageError>{
    Ok(sqlx::query_scalar("SELECT COALESCE(max(a.tier),0) FROM dao.title_awards a
        JOIN dao.title_slots s ON s.character_id=a.character_id AND s.code=a.code
        WHERE a.character_id=$1 AND a.code=$2")
        .bind(id).bind(code).fetch_one(&mut **tx).await?)
}
impl Storage{
    pub async fn titles(&self,subject:&Subject)->Result<TitleView,StorageError>{
        let mut tx=self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY").execute(&mut *tx).await?;
        let id=actor(&mut tx,subject,false).await?;
        let at=now(&mut tx).await?;
        let score:i64=sqlx::query_scalar("SELECT score FROM dao.title_rank WHERE character_id=$1")
            .bind(id).fetch_optional(&mut *tx).await?.ok_or(StorageError::CharacterMissing)?;
        let rows=sqlx::query_as::<_,(String,i32,i64,i64,Option<i64>)>(
            "WITH latest AS (SELECT DISTINCT ON(code) code,tier,earned_at FROM dao.title_awards
              WHERE character_id=$1 ORDER BY code,tier DESC)
             SELECT l.code,l.tier,p.progress,l.earned_at,c.threshold FROM latest l
             JOIN dao.title_progress p ON p.character_id=$1 AND p.code=l.code
             LEFT JOIN dao.title_catalog c ON c.code=l.code AND c.tier=l.tier+1 ORDER BY l.code"
        ).bind(id).fetch_all(&mut *tx).await?;
        let earned=rows.into_iter().map(|(code,tier,progress,earned_at,next_threshold)|{
            let (name,bonus)=title_info(&code,tier);
            EarnedTitle{code,name:name.into(),tier,progress,next_threshold,earned_at,bonus}
        }).collect::<Vec<_>>();
        let slots=sqlx::query_as::<_,(i32,Option<String>,i64)>(
            "SELECT g.slot,s.code,COALESCE(s.switch_at,0) FROM generate_series(1,3) AS g(slot)
             LEFT JOIN dao.title_slots s ON s.slot=g.slot AND s.character_id=$1 ORDER BY g.slot"
        ).bind(id).fetch_all(&mut *tx).await?.into_iter().map(|(slot,code,switch_at)|TitleSlot{slot,code,switch_at}).collect();
        tx.commit().await?;
        Ok(TitleView{server_unix_seconds:at,hidden_count:5-earned.len() as i32,earned,slots,score})
    }
    pub async fn equip_title(&self,subject:&Subject,cmd:&EquipTitle)->Result<EquipReceipt,StorageError>{
        if !valid_request_id(&cmd.request_id)||!(1..=rules::SLOT_COUNT).contains(&cmd.slot)
            ||cmd.code.as_deref().is_some_and(|c|!valid_code(c)){return Err(StorageError::InvalidCommand);}
        let mut tx=self.pool.begin().await?;
        let id=actor(&mut tx,subject,true).await?;
        let human:bool=sqlx::query_scalar("SELECT NOT is_npc FROM dao.characters WHERE id=$1")
            .bind(id).fetch_one(&mut *tx).await?;
        if !human{return Err(StorageError::CharacterMissing);}
        if let Some((slot,code,switch_at))=sqlx::query_as::<_,(i32,Option<String>,i64)>(
            "SELECT slot,code,switch_at FROM dao.title_commands WHERE character_id=$1 AND request_id=$2")
            .bind(id).bind(&cmd.request_id).fetch_optional(&mut *tx).await?{
            if slot!=cmd.slot||code!=cmd.code{return Err(StorageError::RequestConflict);}
            tx.commit().await?;
            return Ok(EquipReceipt{request_id:cmd.request_id.clone(),slot,code,switch_at});
        }
        let at=now(&mut tx).await?;
        let (old,until)=sqlx::query_as::<_,(Option<String>,i64)>(
            "SELECT code,switch_at FROM dao.title_slots WHERE character_id=$1 AND slot=$2")
            .bind(id).bind(cmd.slot).fetch_optional(&mut *tx).await?.unwrap_or((None,0));
        if let Some(code)=&cmd.code{
            let earned:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dao.title_awards WHERE character_id=$1 AND code=$2)")
                .bind(id).bind(code).fetch_one(&mut *tx).await?;
            if !earned{return Err(StorageError::TitleLocked);}
            let duplicate:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dao.title_slots WHERE character_id=$1 AND code=$2 AND slot<>$3)")
                .bind(id).bind(code).bind(cmd.slot).fetch_one(&mut *tx).await?;
            if duplicate{return Err(StorageError::TitleAlreadyEquipped);}
        }
        let switch_at=if old==cmd.code{until}else{
            if at<until{return Err(StorageError::TitleSlotBusy);}
            let next=at+rules::SWITCH_SECONDS;
            sqlx::query("INSERT INTO dao.title_slots(character_id,slot,code,switch_at) VALUES($1,$2,$3,$4)
                ON CONFLICT(character_id,slot) DO UPDATE SET code=EXCLUDED.code,switch_at=EXCLUDED.switch_at")
                .bind(id).bind(cmd.slot).bind(&cmd.code).bind(next).execute(&mut *tx).await?;
            next
        };
        sqlx::query("INSERT INTO dao.title_commands(character_id,request_id,slot,code,switch_at) VALUES($1,$2,$3,$4,$5)")
            .bind(id).bind(&cmd.request_id).bind(cmd.slot).bind(&cmd.code).bind(switch_at).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(EquipReceipt{request_id:cmd.request_id.clone(),slot:cmd.slot,code:cmd.code.clone(),switch_at})
    }
    pub async fn leaderboard(&self,profession:Option<&str>)->Result<Vec<RankEntry>,StorageError>{
        if profession.is_some_and(|p|!dao_engine::cultivation::valid_profession(p)){return Err(StorageError::InvalidCommand);}
        let rows=sqlx::query_as::<_,(i64,i64,String,Option<String>,i32,i64,i64,i64)>(
            "SELECT row_number() OVER(ORDER BY score DESC,stage DESC,character_id),character_id,region,profession,
             stage,earned_tiers,productive_days,score FROM dao.title_rank
             WHERE ($1::text IS NULL OR profession=$1) AND score>0
             ORDER BY score DESC,stage DESC,character_id LIMIT 100"
        ).bind(profession).fetch_all(&self.pool).await?;
        Ok(rows.into_iter().map(|(position,character_id,region,profession,stage,earned_tiers,productive_days,score)|
            RankEntry{position,character_id,region,profession,stage,earned_tiers,productive_days,score}).collect())
    }
}
