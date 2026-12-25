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
    fn budget_and_bounded_demand(){
        assert_eq!(buy_quantity(20,1000,100,true,0),2);
        assert_eq!(buy_quantity(20,2000,100,false,0),0);
        assert_eq!(buy_quantity(20,100000,100,false,10),6);
        assert_eq!(price_reference("rice",Some(10000)),300);
        assert_eq!(price_reference("rice",Some(1)),50);
        assert_eq!(crop_goal(PROFILES[0],"rice",10000),16);
    }
}
