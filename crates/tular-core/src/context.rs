use crate::models::{Account, ApiKeyInfo, KeyKind, Site};

#[derive(Debug, Clone)]
pub enum Principal {
    /// Dashboard session.
    User { account: Account },
    /// Any API key.
    Key { account: Account, key: ApiKeyInfo },
}

impl Principal {
    pub fn account(&self) -> &Account {
        match self {
            Principal::User { account } | Principal::Key { account, .. } => account,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    User(String),
    Key(String),
    Mcp(String),
    Affiliate(String),
    Admin(String),
    System,
}

impl Actor {
    pub fn as_str(&self) -> String {
        match self {
            Actor::User(id) => format!("user:{id}"),
            Actor::Key(id) => format!("key:{id}"),
            Actor::Mcp(id) => format!("mcp:{id}"),
            Actor::Affiliate(id) => format!("affiliate:{id}"),
            Actor::Admin(id) => format!("admin:{id}"),
            Actor::System => "system".to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SiteCtx {
    pub site: Site,
    pub account: Account,
    pub actor: Actor,
    pub key_kind: Option<KeyKind>,
}

#[derive(Debug, Clone)]
pub struct AccountCtx {
    pub account: Account,
    pub actor: Actor,
}

#[cfg(test)]
mod tests {
    use super::Actor;

    #[test]
    fn actor_strings() {
        assert_eq!(Actor::User("acc_1".into()).as_str(), "user:acc_1");
        assert_eq!(Actor::Mcp("key_1".into()).as_str(), "mcp:key_1");
        assert_eq!(Actor::System.as_str(), "system");
    }
}
