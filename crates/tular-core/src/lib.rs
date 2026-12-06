//! Tular core: configuration, database, models and shared services.

pub mod accounts;
pub mod audit;
pub mod auth;
pub mod config;
pub mod context;
pub mod crypto;
pub mod db;
pub mod error;
pub mod i18n;
pub mod ids;
pub mod jobs;
pub mod limits;
pub mod mail;
pub mod models;
pub mod money;
pub mod netguard;
pub mod page;
pub mod phone;
pub mod pricing;
pub mod products;
pub mod serde_util;
pub mod sites;
pub mod time;

#[cfg(any(test, feature = "testing"))]
pub mod testing;

pub use config::Config;
pub use context::{AccountCtx, Actor, Principal, SiteCtx};
pub use crypto::Secrets;
pub use db::Db;
pub use error::{Error, Result, invalid};
pub use i18n::{Locale, Tr};
pub use models::{Account, ApiKeyInfo, KeyKind, Plan, Product, Site};
pub use page::Page;
pub use serde_util::double_option;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_i18n_smtp;
