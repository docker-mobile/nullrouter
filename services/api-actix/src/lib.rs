#![allow(clippy::future_not_send)]
#![allow(clippy::option_if_let_else)]
#![allow(clippy::format_push_string)]
#![allow(clippy::cast_possible_truncation)]
#![allow(clippy::cast_sign_loss)]

use actix_web::web;

mod catalog;
mod cli_tools;
mod combos;
mod errors;
mod handlers;
mod headroom;
mod http_client;
mod json_body;
mod keys;
mod lifecycle;
mod locale;
mod media_providers;
mod migrate;
mod model_tools;
mod models;
mod oauth;
mod plugin_manifest;
mod provider_nodes;
mod provider_probe;
mod provider_tools;
mod providers;
mod proxy_pool_tools;
mod proxy_pools;
mod proxy_test;
mod pxpipe;
mod relay_deploy;
mod responses;
mod routes;
mod settings_defaults;
mod state_client;
mod translator;
mod tunnel;
mod usage;

pub use lifecycle::ShutdownHandle;
pub use state_client::{RuntimeClient, StateClient};
pub use tunnel::Manager as TunnelManager;

/// The whole service route table.
///
/// The provider-plugin manifest is registered first, then every route
/// family's aggregate (`routes::configure`), which closes with the
/// `/{tail:.*}` 404 catch-all: Actix matches top-down, so the manifest
/// resource must precede the catch-all to stay reachable.
pub fn configure(config: &mut web::ServiceConfig) {
    plugin_manifest::configure(config);
    routes::configure(config);
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub version: &'static str,
}

impl AppConfig {
    #[must_use]
    pub const fn new(version: &'static str) -> Self {
        Self { version }
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self::new(env!("CARGO_PKG_VERSION"))
    }
}
