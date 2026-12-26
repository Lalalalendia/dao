use serde::Serialize;

pub mod farm;
pub mod inventory;
pub mod market;
pub mod npc;
pub mod cultivation;
pub mod disaster;
pub mod titles;
pub mod sect;
pub mod land;
pub mod carrier;

/// Authentication adapter creates this value after verifying an identity.
/// No HTTP request may deserialize or choose its own subject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject(String);

impl Subject {
    pub fn local_demo() -> Self {
        Self("local:demo".into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Test/host adapter seam; the caller must authenticate the issuer first.
    /// TOR itself is not connected in this release.
    pub fn verified_external(issuer: &str, id: &str) -> Option<Self> {
        if issuer.eq_ignore_ascii_case("local") || issuer.eq_ignore_ascii_case("npc")
            || issuer.is_empty()
            || issuer.len() > 32
            || id.is_empty()
            || id.len() > 96
            || !issuer.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        {
            return None;
        }
        Some(Self(format!("{issuer}:{id}")))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CharacterView {
    pub character_id: i64,
    pub region: String,
    /// Integer hundredths of one spiritual stone.
    pub balance_minor: i64,
    pub plots: i64,
    pub fresh_seed_units: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorldTileView {
    pub x: i32,
    pub y: i32,
    pub region: String,
    pub kind: String,
    pub occupied: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EstateView {
    pub x: i32,
    pub y: i32,
    pub region: String,
    pub plots: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identities_are_namespaced() {
        assert_ne!(
            Subject::local_demo(),
            Subject::verified_external("tor", "demo").unwrap()
        );
        assert!(Subject::verified_external("local", "demo").is_none());
        assert!(Subject::verified_external("npc", "0").is_none());
        assert!(Subject::verified_external("NPC", "0").is_none());
        assert!(Subject::verified_external("tor:other", "demo").is_none());
        assert!(Subject::verified_external("tor", "").is_none());
    }
}
