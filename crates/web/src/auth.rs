//! Development-only authentication. No user-chosen identity, no TOR adapter,
//! no public listener. Secrets never appear in Debug or error strings.
use axum::http::{header,HeaderMap};
use dao_contracts::Subject;
use std::{collections::{HashMap,HashSet},io::Read,sync::Arc};

const MAX_ROSTER:usize=986;
const MAX_FILE_BYTES:u64=512*1024;

#[derive(Clone)]
pub(super) struct DevAuth{
    subjects:Arc<HashMap<String,Subject>>,
}

fn valid_token(token:&str)->bool{
    token.len()>=32&&token.bytes().all(|b|b.is_ascii_graphic())
}

impl DevAuth{
    fn demo(token:String)->Result<Self,&'static str>{
        if !valid_token(&token){return Err("invalid DAO_DEV_TOKEN");}
        Ok(Self{subjects:Arc::new(HashMap::from([(token,Subject::local_demo())]))})
    }

    fn roster(text:&str)->Result<Self,&'static str>{
        let mut subjects=HashMap::new();
        let mut ids=HashSet::new();
        for line in text.lines(){
            if line.trim().is_empty(){continue;}
            let mut fields=line.split_whitespace();
            let id=fields.next().ok_or("invalid roster row")?;
            let token=fields.next().ok_or("invalid roster row")?;
            if fields.next().is_some()||token.len()>256||!valid_token(token){
                return Err("invalid roster row");
            }
            let subject=Subject::verified_external("local-playtest",id).ok_or("invalid roster identity")?;
            if !ids.insert(id)||subjects.insert(token.to_owned(),subject).is_some(){
                return Err("duplicate roster identity or token");
            }
            if subjects.len()>MAX_ROSTER{return Err("roster exceeds 986 identities");}
        }
        if subjects.is_empty(){return Err("empty roster");}
        Ok(Self{subjects:Arc::new(subjects)})
    }

    pub(super) fn from_env()->Result<Self,&'static str>{
        match (std::env::var_os("DAO_DEV_TOKEN"),std::env::var_os("DAO_DEV_ROSTER_FILE")){
            (Some(token),None)=>Self::demo(token.into_string().map_err(|_|"invalid DAO_DEV_TOKEN")?),
            (None,Some(path))=>{
                let file=std::fs::File::open(path).map_err(|_|"cannot open local roster file")?;
                let metadata=file.metadata().map_err(|_|"cannot inspect local roster file")?;
                if !metadata.is_file(){return Err("local roster must be a regular file");}
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if metadata.permissions().mode()&0o077!=0{return Err("local roster must not be accessible to group or others (chmod 600)");}
                }
                let mut text=String::new();
                file.take(MAX_FILE_BYTES+1).read_to_string(&mut text).map_err(|_|"cannot read local roster file")?;
                if text.len() as u64>MAX_FILE_BYTES{return Err("local roster too large");}
                Self::roster(&text)
            }
            _=>Err("configure exactly one of DAO_DEV_TOKEN or DAO_DEV_ROSTER_FILE"),
        }
    }

    pub(super) fn subject(&self,headers:&HeaderMap)->Option<Subject>{
        let all=headers.get_all(header::AUTHORIZATION);
        let mut values=all.iter();
        let raw=values.next()?.to_str().ok()?;
        if values.next().is_some(){return None;}
        self.subjects.get(raw.strip_prefix("Bearer ")?).cloned()
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    const A:&str="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B:&str="bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    fn headers(token:&str)->HeaderMap{
        let mut h=HeaderMap::new();
        h.insert(header::AUTHORIZATION,format!("Bearer {token}").parse().unwrap());
        h
    }

    #[test]
    fn demo_and_roster_identities_are_verified_and_separate(){
        let demo=DevAuth::demo(A.into()).unwrap();
        assert_eq!(demo.subject(&headers(A)),Some(Subject::local_demo()));
        assert!(demo.subject(&headers(B)).is_none());
        let roster=DevAuth::roster(&format!("alice {A}\nbob {B}\n")).unwrap();
        assert_eq!(roster.subject(&headers(A)),Subject::verified_external("local-playtest","alice"));
        assert_ne!(roster.subject(&headers(A)),roster.subject(&headers(B)));
        assert_ne!(roster.subject(&headers(A)),Some(Subject::local_demo()));
        assert!(roster.subject(&HeaderMap::new()).is_none());
        assert!(roster.subject(&headers("not-authorized")).is_none());
        let mut h=headers(A);
        h.insert("x-subject","local-playtest:bob".parse().unwrap());
        assert_eq!(roster.subject(&h),Subject::verified_external("local-playtest","alice"));
        h.append(header::AUTHORIZATION,format!("Bearer {B}").parse().unwrap());
        assert!(roster.subject(&h).is_none());
    }

    #[test]
    fn invalid_rosters_fail_closed(){
        for text in [String::new(),format!("alice short"),format!("alice {A}\nalice {B}"),
            format!("alice {A}\nbob {A}"),format!("bad:id {A}"),format!("alice {A} extra")]{
            assert!(DevAuth::roster(&text).is_err());
        }
        let text=(0..=MAX_ROSTER).map(|i|format!("user-{i} {i:032x}\n")).collect::<String>();
        assert!(DevAuth::roster(&text).is_err());
    }
}
