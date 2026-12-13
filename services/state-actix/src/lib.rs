#![allow(clippy::option_if_let_else)]
#![allow(clippy::option_option)]
#![allow(clippy::significant_drop_tightening)]
mod api_keys;
mod at_rest;
mod console_logs;
mod internal;
mod migrate;
mod pricing;
mod provider_nodes;
mod responses;
mod routes;
mod store;
mod usage;
mod users;

// `AtRestError` is re-exported because `StoreError` wraps it: without this a caller outside the crate
// could receive the variant but not name the type inside it.
pub use at_rest::AtRestError;
pub use store::{CustomModel, FLUSH_INTERVAL, ProviderConnection, StateStore, StoreError};

pub const SERVICE_NAME: &str = "nullrouter-state";
pub const DEFAULT_HOST: &str = "127.0.0.1";
pub const DEFAULT_PORT: u16 = 20134;

pub fn configure(config: &mut actix_web::web::ServiceConfig) {
    api_keys::configure(config);
    routes::configure(config);
    provider_nodes::configure(config);
    internal::configure(config);
    pricing::configure(config);
    console_logs::configure(config);
    users::configure(config);
}
