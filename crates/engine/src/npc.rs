//! Initial NPC policy. Balance values are candidates, not a calibrated economy.
pub const INTERVAL:i64=21_600;
pub const INITIAL_DEPOSIT:i32=720;
pub const MAX_BUYS:usize=3;
pub const MAX_SELLS:usize=3;
pub const ITEMS:[&str;12]=["rice","wheat","herb","bamboo","rice_seed","wheat_seed",
    "herb_seed","bamboo_seed","ore","wood","pill","tool"];

#[derive(Debug,Clone,Copy)]
pub struct Profile {
    pub region:&'static str,
    pub role:&'static str,
    pub primary:&'static str,
}
pub const PROFILES:[Profile;14]=[
    Profile{region:"plains",role:"farmer",primary:"rice"},
    Profile{region:"plains",role:"alchemist",primary:"rice"},
    Profile{region:"spirit_forest",role:"farmer",primary:"bamboo"},
    Profile{region:"spirit_forest",role:"woodcutter",primary:"rice"},
    Profile{region:"mountains",role:"farmer",primary:"wheat"},
    Profile{region:"mountains",role:"miner",primary:"wheat"},
    Profile{region:"marsh",role:"farmer",primary:"herb"},
    Profile{region:"marsh",role:"alchemist",primary:"herb"},
    Profile{region:"wastes",role:"farmer",primary:"wheat"},
    Profile{region:"wastes",role:"miner",primary:"rice"},
    Profile{region:"north",role:"farmer",primary:"wheat"},
    Profile{region:"north",role:"artificer",primary:"wheat"},
    Profile{region:"spirit_valleys",role:"farmer",primary:"herb"},
    Profile{region:"spirit_valleys",role:"artificer",primary:"rice"},
];

#[derive(Debug,Clone,Copy)]
pub struct Recipe{
    pub output:&'static str,
    pub units:i32,
    pub inputs:&'static [(&'static str,i32)],
    pub labor:i32,
    pub shelf:i64,
    pub extraction:bool,
}
pub fn recipe(role:&str)->Option<Recipe>{
    Some(match role{
        "miner"=>Recipe{output:"ore",units:2,inputs:&[],labor:2,shelf:0,extraction:true},
        "woodcutter"=>Recipe{output:"wood",units:2,inputs:&[],labor:2,shelf:0,extraction:true},
        "alchemist"=>Recipe{output:"pill",units:1,inputs:&[("herb",2),("rice",1)],labor:2,shelf:3_888_000,extraction:false},
        "artificer"=>Recipe{output:"tool",units:1,inputs:&[("ore",2),("wood",1)],labor:2,shelf:0,extraction:false},
        _=>return None,
    })
}

pub fn target(p:Profile,item:&str)->i64{
    let base=match item{
        "rice"=>if p.role=="alchemist"{6}else{4},
        "wheat"=>3,
        "herb"=>if p.role=="alchemist"{6}else{2},
        "bamboo"=>2,
        "rice_seed"|"wheat_seed"=>2,
        "herb_seed"|"bamboo_seed"=>1,
        "ore"=>if p.role=="artificer"{4}else{1},
        "wood"=>if p.role=="artificer"{3}else{1},
        "pill"|"tool"=>1,
        _=>0,
    };
    if item==p.primary{base.max(8)}else if item.strip_suffix("_seed")==Some(p.primary){base.max(4)}else{base}
}
/// The original production policy remains the default. Alternative
/// policies are selected only by the feature-gated disposable test runner.
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum Policy{Baseline,Offers,Production,Procurement,Supply,Combined}
impl Policy{
    pub fn parse(name:&str)->Option<Self>{Some(match name{
        "baseline"=>Self::Baseline,"offers"=>Self::Offers,"production"=>Self::Production,
        "procurement"=>Self::Procurement,"supply"=>Self::Supply,"combined"=>Self::Combined,
        _=>return None,
    })}
    pub fn offers(self)->bool{matches!(self,Self::Offers|Self::Supply|Self::Combined)}
    pub fn production(self)->bool{matches!(self,Self::Production|Self::Supply|Self::Combined)}
    pub fn procurement(self)->bool{matches!(self,Self::Procurement|Self::Combined)}
    pub fn stock_target(self,p:Profile,item:&str)->i64{
        if self.procurement()&&matches!(item,"ore"|"wood")&&p.role!="artificer"{0}
        else{target(p,item)}
    }
    pub fn purchase_target(self,p:Profile,item:&str,turn:i64)->i64{
        if self.procurement(){purchase_target(p,item,turn)}else{target(p,item)}
    }
    pub fn profession_goal(self,p:Profile,item:&str,demand:i64)->i64{
        self.stock_target(p,item)+if self.production(){demand.clamp(2,4)}else{demand.clamp(0,4)}
    }
    pub fn purchase_quantity(self,item:&str,need:i64,cash:i64,price:i64,food_stock:i64)->i32{
        if self.procurement(){purchase_quantity(item,need,cash,price,food_stock)}
        else{buy_quantity(need,cash,price,matches!(item,"rice"|"wheat"),food_stock)}
    }
}

/// Optional consumption schedule, also used to bound procurement frequency.
pub fn optional_period(item:&str)->Option<i64>{
    match item{"pill"=>Some(4),"tool"=>Some(8),_=>None}
}

/// Procurement is distinct from storage and production targets. NPCs do
/// not buy their own output or unrelated raw materials merely to stockpile.
pub fn purchase_target(p:Profile,item:&str,turn:i64)->i64{
    if recipe(p.role).is_some_and(|r|r.output==item){return 0;}
    if let Some(period)=optional_period(item){
        // One opportunity after each actual consumption interval.
        return if turn>0&&turn.rem_euclid(period)==1{1}else{0};
    }
    let input=recipe(p.role).is_some_and(|r|r.inputs.iter().any(|(code,_)|*code==item));
    if input||matches!(item,"rice"|"wheat"|"rice_seed"|"wheat_seed")||
        item.strip_suffix("_seed")==Some(p.primary){
        Policy::Procurement.stock_target(p,item)
    }else{0}
}
/// Optional goods may use at most one fifth of the current available
/// wallet. This is in addition to the existing protected cash floor.
pub fn purchase_quantity(item:&str,need:i64,cash:i64,price:i64,food_stock:i64)->i32{
    let food=matches!(item,"rice"|"wheat");
    let n=buy_quantity(need,cash,price,food,food_stock);
    if optional_period(item).is_some(){
        if price<=0||food_stock<3{return 0;}
        n.min(1).min(((cash.max(0)/5)/price).min(1) as i32)
    }else{n}
}
pub fn base_price(item:&str)->i64{
    match item{
        "rice"=>100,"wheat"|"herb"|"wood"=>200,"bamboo"|"ore"=>300,
        "rice_seed"=>150,"wheat_seed"|"herb_seed"=>250,"bamboo_seed"=>350,
        "pill"=>600,"tool"=>800,_=>100,
    }
}
pub fn price_reference(item:&str,observed:Option<i64>)->i64{
    let base=base_price(item);
    observed.unwrap_or(base).clamp(base/2,base*3)
}
pub fn buy_quantity(need:i64,cash:i64,price:i64,food:bool,food_stock:i64)->i32{
    if price<=0{return 0;}
    let floor=if food||food_stock>=3{800}else{2000};
    need.max(0).min(6).min((cash-floor).max(0)/price) as i32
}
pub fn crop_goal(p:Profile,code:&str,demand:i64)->i64{
    target(p,code)+if code==p.primary{demand.clamp(0,8)}else{0}
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn coverage_and_recipes(){
        for region in crate::REGIONS{
            assert_eq!(PROFILES.iter().filter(|p|p.region==region).count(),2);
            assert_eq!(PROFILES.iter().filter(|p|p.region==region&&p.role=="farmer").count(),1);
        }
        assert_eq!(PROFILES.len(),crate::NPC_TARGET as usize);
        for p in PROFILES{
            assert!(crate::farm::crop(p.primary).is_some());
            if let Some(r)=recipe(p.role){
                assert!(crate::market::valid_item(r.output));
                assert!(r.labor>0&&r.units>0);
                assert!(r.extraction||!r.inputs.is_empty());
            }
        }
    }
    #[test]
    fn specialized_procurement_and_optional_budget(){
        let farmer=PROFILES[0];
        let alchemist=PROFILES[1];
        let miner=PROFILES[5];
        let artificer=PROFILES[11];
        assert_eq!(target(farmer,"ore"),1);
        assert_eq!(Policy::Procurement.stock_target(farmer,"ore"),0);
        assert_eq!(Policy::Procurement.stock_target(artificer,"ore"),4);
        assert_eq!(Policy::Baseline.purchase_target(farmer,"ore",2),1);
        assert_eq!(Policy::Offers.purchase_target(farmer,"ore",2),1);
        assert_eq!(Policy::Production.purchase_target(farmer,"tool",2),1);
        assert_eq!(Policy::Supply.purchase_target(farmer,"tool",2),1);
        assert!(Policy::Supply.offers()&&Policy::Supply.production()&&!Policy::Supply.procurement());
        assert_eq!(Policy::parse("combined"),Some(Policy::Combined));
        assert_eq!(Policy::parse("bad"),None);
        assert_eq!(purchase_target(farmer,"ore",1),0);
        assert_eq!(purchase_target(farmer,"wood",1),0);
        assert_eq!(purchase_target(miner,"ore",1),0);
        assert_eq!(purchase_target(artificer,"ore",2),4);
        assert_eq!(purchase_target(artificer,"wood",2),3);
        assert_eq!(purchase_target(artificer,"tool",1),0);
        assert_eq!(purchase_target(alchemist,"herb",2),6);
        assert_eq!(purchase_target(alchemist,"pill",1),0);
        assert_eq!(purchase_target(farmer,"rice",2),8);
        assert_eq!(purchase_target(farmer,"bamboo",2),0);
        assert_eq!(purchase_target(farmer,"rice_seed",2),4);
        for turn in 1..=16{
            assert_eq!(purchase_target(farmer,"tool",turn),if turn%8==1{1}else{0});
            assert_eq!(purchase_target(farmer,"pill",turn),if turn%4==1{1}else{0});
        }
        assert_eq!(purchase_quantity("tool",1,5000,1000,3),1);
        assert_eq!(purchase_quantity("tool",1,4999,1000,3),0);
        assert_eq!(purchase_quantity("pill",1,10000,500,2),0);
        assert_eq!(purchase_quantity("pill",1,10000,0,3),0);
        assert_eq!(purchase_quantity("rice",20,1000,100,0),2);
        assert_eq!(Policy::Combined.profession_goal(miner,"ore",0),2);
        assert_eq!(Policy::Combined.profession_goal(miner,"ore",99999),4);
        assert_eq!(Policy::Combined.profession_goal(artificer,"tool",0),3);
        assert_eq!(Policy::Baseline.profession_goal(miner,"ore",0),1);
        assert_eq!(Policy::Production.profession_goal(miner,"ore",0),3);
    }
    #[test]
    fn budget_and_bounded_demand(){
        assert_eq!(buy_quantity(20,1000,100,true,0),2);
        assert_eq!(buy_quantity(20,2000,100,false,0),0);
        assert_eq!(buy_quantity(20,100000,100,false,10),6);
        assert_eq!(price_reference("rice",Some(10000)),300);
        assert_eq!(price_reference("rice",Some(1)),50);
        assert_eq!(crop_goal(PROFILES[0],"rice",10000),16);
    }
}
