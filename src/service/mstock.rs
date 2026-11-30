//! Read-only m.Stock account API.
//!
//! Type A and Type B use different authentication headers, so they are separate connection
//! kinds even though both are stored in the same OS-backed broker secret store.  This module has
//! no order-create, amend, cancel, or fund-transfer request.  It is safe to use for checking a
//! saved session's funds, positions, holdings, and order book only.

use std::sync::LazyLock;
use std::time::Duration;

use degenview_brokers::{BrokerId, Credentials, SecretStore};
use serde_json::Value;

use crate::service::keychain::broker_secrets::BrokerSecrets;
use crate::service::net::agent::FollowingAgent;

/// Credential-store identities.  Keeping them distinct prevents a Type A token being sent to a
/// Type B endpoint by mistake.
pub const TYPE_A: BrokerId = BrokerId::new("mstock-type-a");
pub const TYPE_B: BrokerId = BrokerId::new("mstock-type-b");
pub const PROFILE: &str = "default";
pub const API_KEY: &str = "api_key";
pub const ACCESS_TOKEN: &str = "access_token";

const API_ROOT: &str = "https://api.mstock.trade/openapi";
const VERSION: &str = "1";

static AGENT: LazyLock<FollowingAgent> = LazyLock::new(|| {
    FollowingAgent::new(|config| {
        config
            .timeout_global(Some(Duration::from_secs(15)))
            .http_status_as_error(false)
    })
});

/// The two m.Stock API authentication families.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConnectionKind {
    TypeA,
    TypeB,
}

impl ConnectionKind {
    pub const fn broker_id(self) -> BrokerId {
        match self {
            Self::TypeA => TYPE_A,
            Self::TypeB => TYPE_B,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::TypeA => "m.Stock Type A",
            Self::TypeB => "m.Stock Type B",
        }
    }

    const fn path_prefix(self) -> &'static str {
        match self {
            Self::TypeA => "typea",
            Self::TypeB => "typeb",
        }
    }
}

/// The read-only resources exposed by the first integration increment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadResource {
    FundSummary,
    OrderBook,
    Positions,
    Holdings,
}

impl ReadResource {
    const fn path(self) -> &'static str {
        match self {
            Self::FundSummary => "user/fundsummary",
            Self::OrderBook => "order/orderbook",
            Self::Positions => "portfolio/positions",
            Self::Holdings => "portfolio/holdings",
        }
    }
}

/// A key and a short-lived session token.  The login password, TOTP and OTP are intentionally
/// not retained by DegenView; generate a session through m.Stock, then save only this pair.
#[derive(Clone, Eq, PartialEq)]
pub struct SessionCredentials {
    pub api_key: String,
    pub access_token: String,
}

impl SessionCredentials {
    pub fn from_credentials(credentials: &Credentials) -> Result<Self, Error> {
        let required = |name| {
            credentials
                .get(name)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .ok_or(Error::MissingCredential(name))
        };
        Ok(Self {
            api_key: required(API_KEY)?,
            access_token: required(ACCESS_TOKEN)?,
        })
    }

    pub fn into_credentials(self) -> Credentials {
        Credentials::new()
            .with(API_KEY, self.api_key)
            .with(ACCESS_TOKEN, self.access_token)
    }
}

impl std::fmt::Debug for SessionCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionCredentials { values: <redacted> }")
    }
}

/// A deliberately small, UI-friendly funds view.  The raw response is never stored or logged.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FundSummary {
    pub available_cash: Option<f64>,
    pub available_margin: Option<f64>,
    pub used_margin: Option<f64>,
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Error {
    #[error("m.Stock {0} credentials are not configured")]
    MissingCredential(&'static str),
    #[error("m.Stock credentials are not configured")]
    NotConfigured,
    #[error("m.Stock returned HTTP {0}")]
    Http(u16),
    #[error("m.Stock network request failed")]
    Network,
    #[error("m.Stock returned an invalid response")]
    InvalidResponse,
}

/// Save a session pair in the app-only operating-system credential store.  Neither value is put
/// in SQLite, layouts, MCP, Pine, logs, or the process-wide settings store.
pub fn save_session(kind: ConnectionKind, credentials: SessionCredentials) -> Result<(), Error> {
    BrokerSecrets::shared()
        .save(kind.broker_id(), PROFILE, &credentials.into_credentials())
        .map_err(|_| Error::Network)
}

/// Forget the locally stored session.  This does not revoke it at m.Stock.
pub fn remove_session(kind: ConnectionKind) -> Result<(), Error> {
    BrokerSecrets::shared()
        .delete(kind.broker_id(), PROFILE)
        .map_err(|_| Error::Network)
}

pub fn is_configured(kind: ConnectionKind) -> bool {
    BrokerSecrets::shared().is_configured(kind.broker_id(), PROFILE)
}

fn saved_credentials(kind: ConnectionKind) -> Result<SessionCredentials, Error> {
    let stored = BrokerSecrets::shared()
        .load(kind.broker_id(), PROFILE)
        .map_err(|_| Error::NotConfigured)?
        .ok_or(Error::NotConfigured)?;
    SessionCredentials::from_credentials(&stored)
}

/// Read an m.Stock resource using the saved Type A or Type B session.  This makes no state-
/// changing request.  Type B's documented fund-summary endpoint is a PUT; its other read-only
/// resources are requested with GET.
pub fn read(kind: ConnectionKind, resource: ReadResource) -> Result<Value, Error> {
    let credentials = saved_credentials(kind)?;
    read_with(kind, resource, &credentials)
}

pub fn fund_summary(kind: ConnectionKind) -> Result<FundSummary, Error> {
    let credentials = saved_credentials(kind)?;
    fund_summary_with(kind, &credentials)
}

/// Tests a just-entered session before it is written to secure storage.
pub fn fund_summary_with(
    kind: ConnectionKind,
    credentials: &SessionCredentials,
) -> Result<FundSummary, Error> {
    let value = read_with(kind, ReadResource::FundSummary, credentials)?;
    Ok(FundSummary {
        available_cash: number(
            &value,
            &["availablecash", "available_cash", "cashavailable"],
        ),
        available_margin: number(
            &value,
            &["availablemargin", "available_margin", "marginavailable"],
        ),
        used_margin: number(&value, &["usedmargin", "used_margin", "marginused"]),
    })
}

fn read_with(
    kind: ConnectionKind,
    resource: ReadResource,
    credentials: &SessionCredentials,
) -> Result<Value, Error> {
    let url = format!("{API_ROOT}/{}/{}/", kind.path_prefix(), resource.path())
        .trim_end_matches('/')
        .to_owned();
    let authorization = match kind {
        ConnectionKind::TypeA => {
            format!("token {}:{}", credentials.api_key, credentials.access_token)
        }
        ConnectionKind::TypeB => format!("Bearer {}", credentials.access_token),
    };
    let agent = AGENT.get_for(&url);
    let mut response = match kind {
        ConnectionKind::TypeA => agent
            .get(&url)
            .header("X-Mirae-Version", VERSION)
            .header("Authorization", &authorization)
            .call(),
        ConnectionKind::TypeB if resource == ReadResource::FundSummary => agent
            .put(&url)
            .header("X-Mirae-Version", VERSION)
            .header("Authorization", &authorization)
            .header("X-PrivateKey", &credentials.api_key)
            .send_empty(),
        ConnectionKind::TypeB => agent
            .get(&url)
            .header("X-Mirae-Version", VERSION)
            .header("Authorization", &authorization)
            .header("X-PrivateKey", &credentials.api_key)
            .call(),
    }
    .map_err(|_| Error::Network)?;
    if !response.status().is_success() {
        return Err(Error::Http(response.status().as_u16()));
    }
    let text = response
        .body_mut()
        .with_config()
        .limit(2 * 1024 * 1024)
        .read_to_string()
        .map_err(|_| Error::InvalidResponse)?;
    serde_json::from_str(&text).map_err(|_| Error::InvalidResponse)
}

fn number(value: &Value, names: &[&str]) -> Option<f64> {
    let object = value.get("data").unwrap_or(value).as_object()?;
    names.iter().find_map(|name| match object.get(*name)? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.replace(',', "").parse().ok(),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_families_have_separate_ids_and_endpoints() {
        assert_ne!(
            ConnectionKind::TypeA.broker_id(),
            ConnectionKind::TypeB.broker_id()
        );
        assert_eq!(ConnectionKind::TypeA.path_prefix(), "typea");
        assert_eq!(ConnectionKind::TypeB.path_prefix(), "typeb");
    }

    #[test]
    fn session_credentials_require_both_values_and_never_debug_values() {
        let credentials = Credentials::new()
            .with(API_KEY, "key")
            .with(ACCESS_TOKEN, "token");
        let session = SessionCredentials::from_credentials(&credentials).unwrap();
        assert_eq!(session.api_key, "key");
        let shown = format!("{session:?}");
        assert!(!shown.contains("key"));
        assert!(!shown.contains("token"));
        assert_eq!(
            SessionCredentials::from_credentials(&Credentials::new()),
            Err(Error::MissingCredential(API_KEY))
        );
    }

    #[test]
    fn fund_values_allow_number_or_string_and_remain_optional() {
        let parsed: Value =
            serde_json::json!({"data": {"availablecash": "1,250.5", "usedmargin": 12}});
        assert_eq!(number(&parsed, &["availablecash"]), Some(1250.5));
        assert_eq!(number(&parsed, &["usedmargin"]), Some(12.0));
        assert_eq!(number(&parsed, &["missing"]), None);
    }
}
